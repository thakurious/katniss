//! Meetings (PLAN A6): three job kinds.
//!
//! * `meeting_scan`, permanent: takes the folders the recorder (D18) has finished as meetings and queues
//!   the next step of any meeting that has none.
//! * `transcribe:<id>` (CPU lane, on AC or battery ≥ 50 % unless "transcribe now"): cuts each track into
//!   10-minute windows, skips silent ones, runs whisper.cpp on the rest (a child process, so its memory is
//!   returned when it exits), stores the segments, and removes the remote voice the microphone heard.
//! * `meeting_notes:<id>` (LLM lane): Haiku cleans the transcript (skipped for English), Sonnet writes the
//!   notes, which become a vault note, todos, an event and search chunks.
//!
//! A step that fails leaves the meeting in `failed` with the step named; Katniss's "Retry" queues it again.
//! Running a step twice gives the same result.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::Datelike;
use katniss_audio::{diarize, echo, wav, whisper, window};
use katniss_core::config::Config;
use katniss_core::day::DayClock;
use katniss_core::jobs::{self, Lane, Needs, NewJob};
use katniss_core::meetings::{self as store, Adopted, Meeting};
use katniss_core::todos::{self, NewTodo};
use katniss_llm::meeting as prompt;
use katniss_llm::usage::Class;
use katniss_llm::{Call, Client};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::dayclose::AskError;
use crate::runner::{Handler, Outcome, RunCtx};
use crate::state::{now, Daemon};

pub const SCAN: &str = "meeting_scan";
pub const SCAN_KEY: &str = "meetings:scan";
pub const TRANSCRIBE: &str = "transcribe";
pub const NOTES: &str = "meeting_notes";
pub const DIARIZE: &str = "diarize";
const SCAN_EVERY_SECS: i64 = 30;
/// Audio quieter than this, over a whole window, is not worth a speech run (PLAN A6.3 uses −50 dBFS).
const SILENT_DBFS: f64 = -50.0;
/// Most Haiku calls one meeting may spend on cleanup.
const MAX_CLEAN_CALLS: usize = 30;

pub struct MeetingHandler {
    pub d: Arc<Daemon>,
    client: Client,
}

impl MeetingHandler {
    pub fn new(d: Arc<Daemon>) -> Self {
        let client = Client::new(&d.llm(), &d.paths);
        Self { d, client }
    }
}

pub fn meetings_dir(d: &Daemon) -> PathBuf {
    d.paths.data_dir.join("meetings")
}

// ---- queueing

fn queue(
    conn: &Connection,
    kind: &str,
    id: &str,
    lane: Lane,
    needs: Needs,
    t: i64,
    revive: bool,
) -> rusqlite::Result<()> {
    let key = format!("{kind}:{id}");
    let payload = json!({"meeting": id});
    jobs::enqueue(
        conn,
        &NewJob {
            kind: kind.into(),
            key: key.clone(),
            payload: payload.clone(),
            lane,
            priority: 5,
            needs: needs.clone(),
            run_at: t,
        },
        t,
    )?;
    if revive {
        conn.execute(
            "UPDATE jobs SET state='queued', attempts=0, next_at=?2, error=NULL, payload=?3, needs=?4, updated_at=?2
             WHERE key=?1 AND state IN ('queued','done','cancelled','dead')",
            params![
                key,
                t,
                payload.to_string(),
                serde_json::to_string(&needs).unwrap_or_default()
            ],
        )?;
    }
    Ok(())
}

pub fn queue_transcribe(
    conn: &Connection,
    id: &str,
    now_flag: bool,
    t: i64,
    revive: bool,
) -> rusqlite::Result<()> {
    let needs = Needs {
        ac_or_battery_pct: (!now_flag).then_some(50),
        ..Needs::default()
    };
    queue(conn, TRANSCRIBE, id, Lane::Cpu, needs, t, revive)
}

pub fn queue_notes(conn: &Connection, id: &str, t: i64, revive: bool) -> rusqlite::Result<()> {
    let needs = Needs {
        network: true,
        ..Needs::default()
    };
    queue(conn, NOTES, id, Lane::Llm, needs, t, revive)
}

/// Queues the permanent scan job. Safe on every start.
pub fn ensure(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    jobs::enqueue(
        conn,
        &NewJob {
            kind: SCAN.into(),
            key: SCAN_KEY.into(),
            payload: json!({}),
            lane: Lane::Io,
            priority: 1,
            needs: Needs::default(),
            run_at: now,
        },
        now,
    )?;
    conn.execute(
        "UPDATE jobs SET state='queued', attempts=0, next_at=?2, error=NULL, updated_at=?2
         WHERE key=?1 AND state IN ('done','cancelled','dead')",
        params![SCAN_KEY, now],
    )?;
    Ok(())
}

/// The scan: adopt finished recordings, and give any meeting waiting for a step its job.
pub fn scan(conn: &Connection, dir: &Path, t: i64) -> rusqlite::Result<usize> {
    let mut adopted = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.path().is_dir() && store::adopt(conn, &e.path(), t)? == Adopted::New {
                adopted += 1;
            }
        }
    }
    for id in store::open_ids(conn, &["queued", "transcribing"])? {
        queue_transcribe(conn, &id, false, t, false)?;
    }
    for id in store::open_ids(conn, &["cleaning", "summarizing"])? {
        queue_notes(conn, &id, t, false)?;
    }
    Ok(adopted)
}

// ---- transcription

#[derive(Debug, PartialEq, Eq)]
pub enum Transcribed {
    Done,
    Interrupted,
}

/// Names the speakers are likely to say: attendees, people, the glossary and the projects worked on lately.
pub fn glossary(conn: &Connection, attendees: &[String]) -> Vec<String> {
    let mut out: Vec<String> = attendees.to_vec();
    let mut add = |sql: &str| {
        if let Ok(mut s) = conn.prepare(sql) {
            if let Ok(rows) = s.query_map([], |r| r.get::<_, String>(0)) {
                out.extend(rows.flatten());
            }
        }
    };
    add("SELECT term FROM glossary ORDER BY term LIMIT 60");
    add("SELECT name FROM people ORDER BY name LIMIT 60");
    add("SELECT name FROM projects WHERE excluded=0 ORDER BY last_ts DESC LIMIT 25");
    let mut seen = std::collections::HashSet::new();
    out.retain(|t| {
        let t = t.trim();
        !t.is_empty() && t.len() < 40 && seen.insert(t.to_lowercase())
    });
    out
}

/// "Names and terms: A, B, C." cut at about 700 characters (whisper keeps the last 224 tokens of a prompt).
pub fn whisper_prompt(terms: &[String]) -> String {
    let mut s = String::new();
    for t in terms {
        if s.len() + t.len() + 2 > 700 {
            break;
        }
        if !s.is_empty() {
            s.push_str(", ");
        }
        s.push_str(t);
    }
    if s.is_empty() {
        s
    } else {
        format!("Names and terms: {s}.")
    }
}

pub fn whisper_config(
    d: &Config,
    paths: &katniss_core::paths::Paths,
    prompt: String,
) -> whisper::Config {
    let m = &d.meetings;
    let vad = paths.expand(&m.vad_model);
    whisper::Config {
        bin: paths.expand(&m.whisper_bin),
        model: paths.expand(&m.model),
        vad_model: if vad.exists() { vad } else { PathBuf::new() },
        language: m.language.clone(),
        threads: 4,
        prompt,
    }
}

/// Transcribes both tracks of a meeting into `segments`. Resumable: windows whose speech is already stored
/// are skipped, so a run cut short by sleep continues where it was.
#[cfg(test)]
pub fn transcribe_meeting(
    conn: &Connection,
    id: &str,
    wc: &whisper::Config,
    stop: &AtomicBool,
    t: i64,
) -> Result<Transcribed, String> {
    transcribe_with(conn, id, wc, None, stop, t)
}

/// `transcribe_meeting`, and (with `dc`) the voices on the other side told apart before the notes are queued.
pub fn transcribe_with(
    conn: &Connection,
    id: &str,
    wc: &whisper::Config,
    dc: Option<&diarize::Config>,
    stop: &AtomicBool,
    t: i64,
) -> Result<Transcribed, String> {
    let m = store::get(conn, id)
        .map_err(|e| e.to_string())?
        .ok_or("unknown meeting")?;
    let dir = PathBuf::from(
        m.audio_dir
            .clone()
            .ok_or("this meeting has no audio folder")?,
    );
    if m.audio_deleted {
        return Err("the audio was deleted".into());
    }
    if !wc.bin.exists() {
        return Err(format!("whisper-cli not found at {}", wc.bin.display()));
    }
    if !wc.model.exists() {
        return Err(format!("speech model not found at {}", wc.model.display()));
    }
    if m.state == "queued" || m.state == "failed" {
        store::clear_segments(conn, id).map_err(|e| e.to_string())?;
    }
    store::set_state(conn, id, "transcribing", t).map_err(|e| e.to_string())?;
    let work = dir.join(".work");
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let start_ms = m.started_at * 1000;

    struct Track {
        name: &'static str,
        speaker: &'static str,
        segs: Vec<wav::Seg>,
        windows: Vec<window::Window>,
    }
    let mut tracks = Vec::new();
    for (name, speaker) in [("them", "Them"), ("me", "Me")] {
        let segs = wav::scan_track(&dir.join(name)).map_err(|e| e.to_string())?;
        let windows = window::plan(&segs, window::WINDOW_MS);
        tracks.push(Track {
            name,
            speaker,
            segs,
            windows,
        });
    }
    let total: usize = tracks.iter().map(|t| t.windows.len()).sum();
    let mut done = 0usize;
    let mut langs: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for tr in &tracks {
        for (i, w) in tr.windows.iter().enumerate() {
            let rel = w.start_ms - start_ms;
            if store::has_segments_between(conn, id, tr.name, rel.max(0), rel + w.len_ms)
                .map_err(|e| e.to_string())?
            {
                done += 1;
                continue;
            }
            if stop.load(Ordering::Relaxed) {
                return Ok(Transcribed::Interrupted);
            }
            let wav_path = work.join(format!("{}-{i}.wav", tr.name));
            window::render(w, &tr.segs, &wav_path)?;
            let loud = wav::peak_dbfs(&wav_path).unwrap_or(-120.0) > SILENT_DBFS;
            if loud {
                match whisper::run(wc, &wav_path, &work, stop) {
                    Ok((pieces, lang)) => {
                        let rows: Vec<(i64, i64, String)> = pieces
                            .into_iter()
                            .map(|p| {
                                (
                                    (w.start_ms + p.start_ms - start_ms).max(0),
                                    (w.start_ms + p.end_ms - start_ms).max(0),
                                    p.text,
                                )
                            })
                            .collect();
                        store::add_segments(conn, id, tr.name, tr.speaker, &rows)
                            .map_err(|e| e.to_string())?;
                        if let Some(l) = lang {
                            *langs.entry(l).or_default() += 1;
                        }
                    }
                    Err(whisper::RunError::Interrupted) => return Ok(Transcribed::Interrupted),
                    Err(whisper::RunError::Failed(e)) => return Err(e),
                }
            }
            let _ = std::fs::remove_file(&wav_path);
            done += 1;
            let _ = store::set_progress(conn, id, done as f64 / total.max(1) as f64);
        }
    }
    let _ = std::fs::remove_dir_all(&work);

    filter_segments(conn, id)?;
    drop_spoken_requests(conn, id, &dir, start_ms)?;

    if store::segments(conn, id)
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Err("no speech was heard in this recording".into());
    }
    if let Some((lang, _)) = langs.into_iter().max_by_key(|(_, n)| *n) {
        let _ = store::set_language(conn, id, &lang);
    }
    // Voices are told apart before the notes are written, so they can say who said what. A failure here is not the
    // meeting's failure: the other side stays "Them".
    if let Some(dc) = dc {
        match diarize_meeting(conn, id, dc, stop) {
            Ok(None) => return Ok(Transcribed::Interrupted),
            Ok(Some(n)) => eprintln!("katnissd: {id}: {n} voice(s) on the other side"),
            Err(e) => eprintln!("katnissd: {id}: couldn't tell the voices apart: {e}"),
        }
    }
    store::set_state(conn, id, "cleaning", t).map_err(|e| e.to_string())?;
    queue_notes(conn, id, t, true).map_err(|e| e.to_string())?;
    Ok(Transcribed::Done)
}

/// Removes what is not speech from the stored transcript: lines that loop on a noisy track, and the remote voice the
/// microphone heard through the speakers (A6.5). Only ever deletes, so running it again changes nothing.
pub fn filter_segments(conn: &Connection, id: &str) -> Result<usize, String> {
    let segs = store::segments(conn, id).map_err(|e| e.to_string())?;
    let piece = |s: &store::Segment| whisper::Piece {
        start_ms: s.start_ms,
        end_ms: s.end_ms,
        text: s.raw.clone(),
    };
    let tidied = |track: &str| {
        let of: Vec<&store::Segment> = segs.iter().filter(|s| s.track == track).collect();
        let kept = whisper::tidy(of.iter().map(|s| piece(s)).collect());
        (of, kept)
    };
    let alive = |kept: &[whisper::Piece], s: &store::Segment| {
        kept.iter()
            .any(|k| k.start_ms == s.start_ms && k.text == s.raw.trim())
    };
    let (them_all, them) = tidied("them");
    let (me_all, me) = tidied("me");
    let after_echo = echo::drop_echo(me.clone(), &them);
    let mut drop: Vec<i64> = them_all
        .iter()
        .filter(|s| !alive(&them, s))
        .map(|s| s.id)
        .collect();
    drop.extend(
        me_all
            .iter()
            .filter(|s| !alive(&after_echo, s))
            .map(|s| s.id),
    );
    store::delete_segments(conn, &drop).map_err(|e| e.to_string())?;
    Ok(drop.len())
}

/// The file in a recording's folder where the talk key leaves its spans (A17.4): `[[start_ms, end_ms], …]` in Unix ms.
pub const SPOKEN_REQUESTS: &str = "assistant-spans.json";

/// Removes from the `me` track what the person said to Katniss while the call was recorded (the talk key's spans,
/// with half a second around them): a command is not part of the meeting (A17.4). Only ever deletes.
pub fn drop_spoken_requests(
    conn: &Connection,
    id: &str,
    dir: &std::path::Path,
    start_ms: i64,
) -> Result<usize, String> {
    let Ok(raw) = std::fs::read_to_string(dir.join(SPOKEN_REQUESTS)) else {
        return Ok(0);
    };
    let spans: Vec<(i64, i64)> = serde_json::from_str::<Vec<[i64; 2]>>(&raw)
        .unwrap_or_default()
        .into_iter()
        .map(|[a, b]| (a - start_ms - 500, b - start_ms + 500))
        .collect();
    let drop: Vec<i64> = store::segments(conn, id)
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|s| s.track == "me" && spans.iter().any(|(a, b)| s.start_ms < *b && s.end_ms > *a))
        .map(|s| s.id)
        .collect();
    store::delete_segments(conn, &drop).map_err(|e| e.to_string())?;
    Ok(drop.len())
}

/// Adds one span to a recording's file of spoken requests (idempotent: the same span twice is kept once).
pub fn add_spoken_request(
    dir: &std::path::Path,
    start_ms: i64,
    end_ms: i64,
) -> std::io::Result<()> {
    let path = dir.join(SPOKEN_REQUESTS);
    let mut spans: Vec<[i64; 2]> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|r| serde_json::from_str(&r).ok())
        .unwrap_or_default();
    if !spans.contains(&[start_ms, end_ms]) {
        spans.push([start_ms, end_ms]);
    }
    std::fs::write(
        &path,
        serde_json::to_string(&spans).unwrap_or_else(|_| "[]".into()),
    )
}

// ---- who spoke

/// Voices that spoke less than this in the whole meeting are not offered for naming.
const MIN_VOICE_SECS: f64 = 20.0;

pub fn diarize_config(cfg: &Config, paths: &katniss_core::paths::Paths) -> Option<diarize::Config> {
    let m = &cfg.meetings;
    if !m.diarize {
        return None;
    }
    let c = diarize::Config {
        bin: paths.expand(&m.diarize_bin),
        segmentation: paths.expand(&m.diarize_segmentation),
        embedding: paths.expand(&m.diarize_embedding),
        threshold: m.diarize_threshold,
        threads: 4,
    };
    (c.bin.exists() && c.segmentation.exists() && c.embedding.exists()).then_some(c)
}

/// Tells the voices on the `them` track apart, window by window, joins them across windows by voice, recognises
/// people whose voice was named before, and labels the transcript lines ("Speaker N", or the name). Idempotent: a
/// second run replaces the first (a name the person already gave a voice is not kept: run it before they review).
pub fn diarize_meeting(
    conn: &Connection,
    id: &str,
    dc: &diarize::Config,
    stop: &AtomicBool,
) -> Result<Option<usize>, String> {
    let m = store::get(conn, id)
        .map_err(|e| e.to_string())?
        .ok_or("unknown meeting")?;
    let dir = PathBuf::from(m.audio_dir.ok_or("this meeting has no audio folder")?);
    let start_ms = m.started_at * 1000;
    let segs = wav::scan_track(&dir.join("them")).map_err(|e| e.to_string())?;
    let work = dir.join(".work-diarize");
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let mut clusterer = diarize::Clusterer::default();
    for (i, w) in window::plan(&segs, window::WINDOW_MS).iter().enumerate() {
        let rel = w.start_ms - start_ms;
        if !store::has_segments_between(conn, id, "them", rel.max(0), rel + w.len_ms)
            .map_err(|e| e.to_string())?
        {
            continue;
        }
        let wav_path = work.join(format!("them-{i}.wav"));
        window::render(w, &segs, &wav_path)?;
        match diarize::run(dc, &wav_path, stop) {
            Ok(d) => clusterer.add(rel, &d),
            Err(diarize::RunError::Interrupted) => {
                let _ = std::fs::remove_dir_all(&work);
                return Ok(None);
            }
            Err(diarize::RunError::Failed(e)) => {
                let _ = std::fs::remove_dir_all(&work);
                return Err(e);
            }
        }
        let _ = std::fs::remove_file(&wav_path);
    }
    let _ = std::fs::remove_dir_all(&work);
    // A voice that spoke for a few seconds in a whole meeting is a clustering artefact (a laugh, a cough), not a person
    // to name: its lines stay "Them".
    clusterer.drop_short(MIN_VOICE_SECS);
    if clusterer.globals.is_empty() {
        let _ = store::save_speakers(conn, id, &[], &[]);
        return Ok(Some(0));
    }
    let rank = clusterer.ranks();
    // A voice the person named before gets that name (each name once, the closest voice wins).
    let known = store::voiceprints(conn).map_err(|e| e.to_string())?;
    let mut names: Vec<Option<String>> = vec![None; clusterer.globals.len()];
    let mut pairs: Vec<(f32, usize, &String)> = Vec::new();
    for (g, voice) in clusterer.globals.iter().enumerate() {
        for (name, vp) in &known {
            let c = diarize::cosine(&voice.embedding, vp);
            if c >= diarize::KNOWN_VOICE {
                pairs.push((c, g, name));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, g, name) in pairs {
        if names[g].is_none() && !names.iter().flatten().any(|n| n.eq_ignore_ascii_case(name)) {
            names[g] = Some(name.clone());
        }
    }
    let mut voices: Vec<(i64, f64, Vec<f32>, Option<String>)> = clusterer
        .globals
        .iter()
        .enumerate()
        .map(|(g, v)| {
            (
                rank[g] as i64,
                v.seconds,
                v.embedding.clone(),
                names[g].clone(),
            )
        })
        .collect();
    voices.sort_by_key(|v| v.0);
    let lines: Vec<(i64, i64)> = store::segments(conn, id)
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|s| s.track == "them")
        .filter_map(|s| {
            clusterer
                .speaker_at(s.start_ms, s.end_ms)
                .map(|g| (s.id, rank[g] as i64))
        })
        .collect();
    store::save_speakers(conn, id, &voices, &lines).map_err(|e| e.to_string())?;
    Ok(Some(voices.len()))
}

pub fn queue_diarize(conn: &Connection, id: &str, t: i64) -> rusqlite::Result<()> {
    queue(conn, DIARIZE, id, Lane::Cpu, Needs::default(), t, true)
}

// ---- notes

pub struct Req<'a> {
    pub purpose: &'static str,
    pub class: Class,
    pub system: &'a str,
    pub input: &'a str,
    pub schema: &'a Value,
    pub effort: &'a str,
}

pub type Ask<'a> = dyn FnMut(&Req<'_>) -> Result<Value, AskError> + 'a;

fn lines_of(segs: &[store::Segment]) -> Vec<prompt::Line> {
    segs.iter()
        .map(|s| prompt::Line {
            id: s.id,
            start_ms: s.start_ms,
            speaker: if s.track == "me" {
                "Me".into()
            } else {
                // A voice told apart (a name or "Speaker N"), else just "Them".
                s.speaker
                    .clone()
                    .filter(|n| !n.is_empty() && n != "Them")
                    .unwrap_or_else(|| "Them".into())
            },
            text: s
                .clean
                .as_deref()
                .filter(|c| !c.is_empty())
                .unwrap_or(&s.raw)
                .to_string(),
        })
        .collect()
}

/// Haiku cleanup of the lines that have no clean text yet. A batch whose answer doesn't match its ids is
/// asked once more, then kept as spoken. Returns how many calls it made.
fn clean_transcript(
    conn: &Connection,
    cfg: &Config,
    id: &str,
    segs: &[store::Segment],
    terms: &[String],
    ask: &mut Ask<'_>,
) -> Result<usize, AskError> {
    let lines = lines_of(segs);
    let pending: std::collections::HashSet<i64> = segs
        .iter()
        .filter(|s| s.clean.is_none())
        .map(|s| s.id)
        .collect();
    let system = prompt::clean_system(&cfg.meetings.output_script);
    let strict = format!("{system}\n\nYour last answer did not match the lines. Return exactly the lines marked edit, once each, with their ids.");
    let schema = prompt::clean_schema();
    let mut calls = 0;
    for b in prompt::clean_batches(&lines) {
        if !b.edit.iter().any(|l| pending.contains(&l.id)) {
            continue;
        }
        if calls >= MAX_CLEAN_CALLS {
            break;
        }
        let input = prompt::clean_input(&b, terms);
        let mut result = None;
        for sys in [&system, &strict] {
            calls += 1;
            let v = ask(&Req {
                purpose: prompt::CLEAN_PURPOSE,
                class: Class::Bulk,
                system: sys,
                input: &input,
                schema: &schema,
                effort: "low",
            })?;
            if let Ok(ok) = prompt::check_clean(&b, &v) {
                result = Some(ok);
                break;
            }
        }
        match result {
            Some(ok) => {
                for (sid, clean) in ok {
                    store::set_clean(conn, sid, &clean)
                        .map_err(|e| AskError::Failed(e.to_string()))?;
                }
            }
            None => {
                for l in &b.edit {
                    store::set_clean(conn, l.id, &l.text)
                        .map_err(|e| AskError::Failed(e.to_string()))?;
                }
            }
        }
    }
    let _ = id;
    Ok(calls)
}

/// What is already on the list, for the model not to repeat. This meeting's own todos are left out: notes
/// written again start from the transcript, not from what an earlier pass made of it.
fn open_todo_texts(conn: &Connection, meeting: &str) -> Vec<String> {
    let Ok(mut s) = conn.prepare(
        "SELECT text FROM todos WHERE status IN ('open','waiting') AND dedupe_of IS NULL
           AND NOT (source_kind='meeting' AND source_id LIKE ?1 || ':%')
         ORDER BY COALESCE(updated_at, created_at) DESC LIMIT 25",
    ) else {
        return Vec::new();
    };
    s.query_map([meeting], |r| r.get::<_, String>(0))
        .map(|r| r.flatten().collect())
        .unwrap_or_default()
}

fn generic_title(t: &str) -> bool {
    let t = t.trim();
    t.is_empty()
        || t.starts_with("Call ")
        || t.starts_with("Meeting ")
        || t == "Meeting"
        || t == "Call"
}

fn project_id(conn: &Connection, hint: Option<&str>) -> Option<i64> {
    let h = hint?.trim().to_lowercase();
    if h.is_empty() {
        return None;
    }
    conn.query_row(
        "SELECT id FROM projects WHERE excluded=0 AND lower(name)=?1 LIMIT 1",
        [h],
        |r| r.get(0),
    )
    .ok()
}

fn clock_ms(s: &str) -> Option<i64> {
    let parts: Vec<i64> = s
        .trim()
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [m, s] => Some((m * 60 + s) * 1000),
        [h, m, s] => Some((h * 3600 + m * 60 + s) * 1000),
        _ => None,
    }
}

/// The tasks the notes found for the person, offered as *suggested* todos (A6.8, and the human's rule: nothing
/// reaches the todo list until they have looked at it). The quote that showed the task goes in the todo's notes.
/// Notes written again replace the suggestions the first pass made, unless the person already acted on them.
pub fn todos_from_notes(
    conn: &Connection,
    m: &Meeting,
    title: &str,
    notes: &Value,
    t: i64,
) -> usize {
    let _ = conn.execute(
        "DELETE FROM todos WHERE source_kind='meeting' AND source_id LIKE ?1 || ':%'
           AND status IN ('suggested','open','waiting') AND updated_at = created_at",
        [&m.id],
    );
    let mut made = 0;
    for (n, a) in notes["action_items"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Some(text) = a["text"].as_str() else {
            continue;
        };
        let new = NewTodo {
            text: text.to_string(),
            owner: Some("me".into()),
            due: a["due"].as_str().map(str::to_string),
            project_id: project_id(conn, a["project_hint"].as_str()),
            source_kind: Some("meeting".into()),
            source_id: Some(format!("{}:{n}", m.id)),
            source_ms: a["at"].as_str().and_then(clock_ms),
            source_label: Some(format!("from {title}")),
            // Whoever said it (the person may have been asked to do it), so no "you said".
            notes: a["quote"].as_str().map(|q| match a["at"].as_str() {
                Some(at) => format!("In the meeting at {at}: “{}”", q.trim()),
                None => format!("In the meeting: “{}”", q.trim()),
            }),
            status: Some("suggested".into()),
            ..NewTodo::default()
        };
        if todos::add(conn, &new, t).is_ok_and(|added| added.created) {
            made += 1;
        }
    }
    made
}

/// Cleanup, notes, and everything made from them. `ask` is the model; tests pass a fake.
pub fn notes_step(
    conn: &Connection,
    cfg: &Config,
    clock: &DayClock,
    id: &str,
    ask: &mut Ask<'_>,
    t: i64,
) -> Result<(), AskError> {
    let fail = |e: rusqlite::Error| AskError::Failed(e.to_string());
    let m = store::get(conn, id)
        .map_err(fail)?
        .ok_or_else(|| AskError::Failed("unknown meeting".into()))?;
    let terms = glossary(conn, &m.attendees);
    let mut segs = store::segments(conn, id).map_err(fail)?;
    if segs.is_empty() {
        return Err(AskError::Failed(
            "there is no transcript to summarise".into(),
        ));
    }
    // English needs no script clean-up; the glossary reaches the notes call instead.
    if m.language.as_deref() != Some("en") {
        store::set_state(conn, id, "cleaning", t).map_err(fail)?;
        clean_transcript(conn, cfg, id, &segs, &terms, ask)?;
        segs = store::segments(conn, id).map_err(fail)?;
    }
    store::set_state(conn, id, "summarizing", t).map_err(fail)?;
    let lines = lines_of(&segs);
    let date = clock.day_of(m.started_at);
    let weekday = date.weekday().to_string();
    let weekday = match weekday.as_str() {
        "Mon" => "Monday",
        "Tue" => "Tuesday",
        "Wed" => "Wednesday",
        "Thu" => "Thursday",
        "Fri" => "Friday",
        "Sat" => "Saturday",
        _ => "Sunday",
    };
    let open = open_todo_texts(conn, id);
    let input = prompt::notes_input(&prompt::NotesInput {
        title: &m.title,
        date,
        weekday,
        attendees: &m.attendees,
        moments_ms: &[],
        open_todos: &open,
        glossary: &terms,
        lines: &lines,
    });
    let schema = prompt::notes_schema();
    let reply = ask(&Req {
        purpose: prompt::NOTES_PURPOSE,
        class: Class::Synth,
        system: prompt::NOTES_SYSTEM,
        input: &input,
        schema: &schema,
        effort: "medium",
    })?;
    let notes = prompt::sanitize_notes(reply, date);
    let title = if generic_title(&m.title) {
        notes["title"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&m.title)
            .to_string()
    } else {
        m.title.clone()
    };
    let made = todos_from_notes(conn, &m, &title, &notes, t);
    let day = clock.day_key(m.started_at);
    conn.execute(
        "INSERT INTO events(ts, day, kind, source, source_ref, payload) VALUES(?1, ?2, 'meeting', 'meeting', ?3, ?4)
         ON CONFLICT(source, source_ref) DO UPDATE SET ts=?1, day=?2, payload=?4",
        params![
            m.started_at,
            day,
            id,
            json!({"title": title, "minutes": m.ended_at.map_or(0, |e| (e - m.started_at) / 60),
                   "attendees": m.attendees, "decisions": notes["decisions"].as_array().map_or(0, Vec::len),
                   "action_items": notes["action_items"].as_array().map_or(0, Vec::len), "tasks_proposed": made})
            .to_string()
        ],
    )
    .map_err(fail)?;
    store::finish(conn, id, &title, &notes, None, t).map_err(fail)?;
    // Let the vault and the index pick it up now rather than at their next turn.
    let _ = conn.execute(
        "UPDATE jobs SET next_at=?1 WHERE key IN (?2, ?3) AND state='queued'",
        params![t, crate::vault::KEY, crate::indexing::KEY],
    );
    Ok(())
}

// ---- what Katniss and the CLI ask for

/// Queues the failed step again. `now` skips the power condition for transcription.
pub fn retry(conn: &Connection, id: &str, now_flag: bool, t: i64) -> Result<String, String> {
    let m = store::get(conn, id)
        .map_err(|e| e.to_string())?
        .ok_or("no such meeting")?;
    let step = match (m.state.as_str(), m.failed_step.as_deref()) {
        ("failed", Some(s)) => s.to_string(),
        ("queued" | "transcribing", _) => "transcribing".into(),
        ("cleaning" | "summarizing", _) => "cleaning".into(),
        ("done", _) => return Err("this meeting is already done; use re-summarize".into()),
        (s, _) => return Err(format!("nothing to retry in state {s}")),
    };
    match step.as_str() {
        "transcribing" => {
            store::set_state(conn, id, "queued", t).map_err(|e| e.to_string())?;
            queue_transcribe(conn, id, now_flag, t, true).map_err(|e| e.to_string())?;
        }
        _ => {
            store::set_state(conn, id, "cleaning", t).map_err(|e| e.to_string())?;
            queue_notes(conn, id, t, true).map_err(|e| e.to_string())?;
        }
    }
    Ok(step)
}

/// Writes the notes again from the stored transcript (after fixing speaker names or text).
pub fn resummarize(conn: &Connection, id: &str, t: i64) -> Result<(), String> {
    let m = store::get(conn, id)
        .map_err(|e| e.to_string())?
        .ok_or("no such meeting")?;
    if !["done", "failed"].contains(&m.state.as_str()) {
        return Err(format!("the meeting is {}; wait for it to finish", m.state));
    }
    if store::segments(conn, id)
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Err("there is no transcript to summarise".into());
    }
    // The filters may have improved since the transcript was made; cleaned text no longer fits what is left.
    if filter_segments(conn, id)? > 0 {
        store::clear_clean(conn, id).map_err(|e| e.to_string())?;
    }
    store::set_state(conn, id, "summarizing", t).map_err(|e| e.to_string())?;
    queue_notes(conn, id, t, true).map_err(|e| e.to_string())
}

/// Deletes the recordings of meetings that are done, reviewed and older than `keep_days` (config
/// `meetings.delete_old_audio`, off by default). Returns how many meetings lost their audio.
pub fn expire_audio(conn: &Connection, keep_days: u32, t: i64) -> rusqlite::Result<usize> {
    let cutoff = t - i64::from(keep_days) * 86_400;
    let ids: Vec<String> = {
        let mut s = conn.prepare(
            "SELECT id FROM meetings WHERE state='done' AND reviewed_at IS NOT NULL AND audio_deleted_at IS NULL
               AND audio_dir IS NOT NULL AND COALESCE(ended_at, started_at) < ?1",
        )?;
        let rows = s
            .query_map([cutoff], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        rows
    };
    let mut n = 0;
    for id in ids {
        if delete_audio(conn, &id, t).is_ok() {
            n += 1;
        }
    }
    Ok(n)
}

/// Removes the recording from disk, keeping transcript and notes. Returns bytes freed.
pub fn delete_audio(conn: &Connection, id: &str, t: i64) -> Result<u64, String> {
    let m = store::get(conn, id)
        .map_err(|e| e.to_string())?
        .ok_or("no such meeting")?;
    if ["transcribing", "queued", "recording"].contains(&m.state.as_str()) {
        return Err("the recording is still being used".into());
    }
    let dir = PathBuf::from(m.audio_dir.ok_or("no audio folder")?);
    let mut freed = 0u64;
    for track in ["me", "them"] {
        if let Ok(rd) = std::fs::read_dir(dir.join(track)) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "wav") {
                    freed += e.metadata().map(|m| m.len()).unwrap_or(0);
                    std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                }
            }
        }
    }
    store::mark_audio_deleted(conn, id, t).map_err(|e| e.to_string())?;
    Ok(freed)
}

impl Handler for MeetingHandler {
    fn handles(&self, kind: &str) -> bool {
        matches!(kind, SCAN | TRANSCRIBE | NOTES | DIARIZE)
    }

    fn run(&self, job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        let d = &self.d;
        let conn = katniss_core::db::open(&d.paths.db_file()).map_err(|e| e.to_string())?;
        let t = now();
        if job.kind == SCAN {
            scan(&conn, &meetings_dir(d), t).map_err(|e| e.to_string())?;
            if d.config.meetings.delete_old_audio {
                static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
                if t - LAST.load(Ordering::Relaxed) >= 3600 {
                    LAST.store(t, Ordering::Relaxed);
                    match expire_audio(&conn, d.config.meetings.keep_audio_days, t) {
                        Ok(n) if n > 0 => {
                            eprintln!("katnissd: deleted the recordings of {n} old meeting(s)")
                        }
                        Ok(_) => {}
                        Err(e) => eprintln!("katnissd: expiring audio: {e}"),
                    }
                }
            }
            return Ok(Outcome::Again(t + SCAN_EVERY_SECS));
        }
        let id = job.payload["meeting"]
            .as_str()
            .ok_or("job without a meeting")?
            .to_string();
        if job.kind == DIARIZE {
            // Tell the voices of an already transcribed meeting apart (the audio must still be on disk).
            let Some(dc) = diarize_config(&d.config, &d.paths) else {
                eprintln!("katnissd: diarize: not set up (native/build.sh)");
                return Ok(Outcome::Done);
            };
            let id = job.payload["meeting"]
                .as_str()
                .ok_or("job without a meeting")?
                .to_string();
            return match diarize_meeting(&conn, &id, &dc, ctx.stop) {
                Ok(None) => Ok(Outcome::Interrupted),
                Ok(Some(n)) => {
                    eprintln!("katnissd: {id}: {n} voice(s) on the other side");
                    Ok(Outcome::Done)
                }
                Err(e) => {
                    eprintln!("katnissd: diarize {id}: {e}");
                    Ok(Outcome::Done)
                }
            };
        }
        if job.kind == TRANSCRIBE {
            let m = store::get(&conn, &id).map_err(|e| e.to_string())?;
            if !m.is_some_and(|m| ["queued", "transcribing"].contains(&m.state.as_str())) {
                return Ok(Outcome::Done);
            }
            let terms = glossary(&conn, &[]);
            let wc = whisper_config(&d.config, &d.paths, whisper_prompt(&terms));
            let dc = diarize_config(&d.config, &d.paths);
            return match transcribe_with(&conn, &id, &wc, dc.as_ref(), ctx.stop, t) {
                Ok(Transcribed::Done) => Ok(Outcome::Done),
                Ok(Transcribed::Interrupted) => Ok(Outcome::Interrupted),
                Err(e) => {
                    eprintln!("katnissd: transcribing {id}: {e}");
                    store::fail(&conn, &id, "transcribing", &e, t).map_err(|e| e.to_string())?;
                    Ok(Outcome::Done)
                }
            };
        }
        // meeting_notes
        let m = store::get(&conn, &id).map_err(|e| e.to_string())?;
        if !m.is_some_and(|m| ["cleaning", "summarizing"].contains(&m.state.as_str())) {
            return Ok(Outcome::Done);
        }
        if !d.llm().enabled {
            return Ok(Outcome::Again(t + 600));
        }
        let client = self.client.with_cfg(&d.llm());
        let mut ask = |r: &Req<'_>| -> Result<Value, AskError> {
            let reply = client.call(
                &conn,
                &Call {
                    purpose: r.purpose,
                    class: r.class,
                    system: r.system,
                    input: r.input,
                    schema: r.schema,
                    effort: r.effort,
                    age_secs: 0,
                },
                ctx.stop,
                t,
            )?;
            Ok(reply.value)
        };
        match notes_step(&conn, &d.config, &d.clock, &id, &mut ask, t) {
            Ok(()) => Ok(Outcome::Done),
            Err(AskError::Wait(until)) => Ok(Outcome::Again(until.clamp(t + 30, t + 3600))),
            Err(AskError::Interrupted) => Ok(Outcome::Interrupted),
            Err(AskError::Failed(e)) => {
                eprintln!("katnissd: notes for {id}: {e}");
                let step = store::get(&conn, &id)
                    .ok()
                    .flatten()
                    .map_or("summarizing".to_string(), |m| m.state);
                store::fail(&conn, &id, &step, &e, t).map_err(|e| e.to_string())?;
                Ok(Outcome::Done)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use katniss_core::day::DayClock;

    fn tmp(name: &str) -> PathBuf {
        // Tests run in parallel and several use the same name: every call gets a folder of its own.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d =
            std::env::temp_dir().join(format!("katniss-meet-d-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wav_file(path: &Path, secs: u32, amp: i16) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..secs * 16_000 {
            let v =
                f64::from(amp) * (f64::from(i) * 440.0 * std::f64::consts::TAU / 16_000.0).sin();
            w.write_sample(v as i16).unwrap();
        }
        w.finalize().unwrap();
    }

    /// A recorder folder: `them` with `n` loud 30 s segments, `me` with `m`; `amp` 0 makes them silent.
    fn recording(name: &str, n: u32, m: u32, amp: i16) -> (PathBuf, String) {
        let dir = tmp(name);
        let id = "20261119-151020".to_string();
        let started = wav::parse_name(&format!("{id}.wav")).unwrap() / 1000;
        for (track, count) in [("them", n), ("me", m)] {
            std::fs::create_dir_all(dir.join(track)).unwrap();
            for i in 0..count {
                let at = started + i64::from(i) * 30;
                let t = chrono::DateTime::from_timestamp(at, 0)
                    .unwrap()
                    .with_timezone(&chrono::Local);
                wav_file(
                    &dir.join(track)
                        .join(format!("{}.wav", t.format("%Y%m%d-%H%M%S"))),
                    30,
                    amp,
                );
            }
        }
        std::fs::write(
            dir.join("meeting.json"),
            json!({"id": id, "name": "Call 15:10", "started_at": started, "stopped_at": started + 90}).to_string(),
        )
        .unwrap();
        (dir, id)
    }

    /// A stand-in for whisper-cli that answers by track name in the window file.
    fn fake_whisper(dir: &Path, fail: bool) -> whisper::Config {
        let script = dir.join("whisper-cli");
        let body = if fail {
            "#!/bin/sh\necho boom >&2\nexit 3\n".to_string()
        } else {
            r#"#!/bin/sh
while [ $# -gt 0 ]; do case "$1" in -f) f="$2";; -of) of="$2";; esac; shift; done
case "$f" in
  *them*) printf '%s' '{"result":{"language":"en"},"transcription":[
     {"offsets":{"from":1000,"to":4000},"text":" We will ship the fix on Friday."},
     {"offsets":{"from":40000,"to":44000},"text":" Can you send the mapping to Ronan?"}]}' > "$of.json";;
  *) printf '%s' '{"result":{"language":"en"},"transcription":[
     {"offsets":{"from":1200,"to":4100},"text":" we will ship the fix on friday"},
     {"offsets":{"from":50000,"to":52000},"text":" Sure, I will send it today."}]}' > "$of.json";;
esac
"#
            .to_string()
        };
        std::fs::write(&script, body).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let model = dir.join("model.bin");
        std::fs::write(&model, b"x").unwrap();
        whisper::Config {
            bin: script,
            model,
            vad_model: PathBuf::new(),
            language: "auto".into(),
            threads: 1,
            prompt: String::new(),
        }
    }

    fn db() -> Connection {
        katniss_core::db::open_in_memory().unwrap()
    }

    fn needs_of(conn: &Connection, key: &str) -> Needs {
        let s: String = conn
            .query_row("SELECT needs FROM jobs WHERE key=?1", [key], |r| r.get(0))
            .unwrap();
        serde_json::from_str(&s).unwrap()
    }

    #[test]
    fn both_tracks_are_transcribed_and_the_echo_on_the_microphone_is_dropped() {
        let conn = db();
        let (dir, id) = recording("tr", 3, 3, 8000);
        assert_eq!(store::adopt(&conn, &dir, 1).unwrap(), Adopted::New);
        let wc = fake_whisper(&tmp("tr-bin"), false);
        let stop = AtomicBool::new(false);
        assert_eq!(
            transcribe_meeting(&conn, &id, &wc, &stop, 5).unwrap(),
            Transcribed::Done
        );
        let segs = store::segments(&conn, &id).unwrap();
        let texts: Vec<(&str, &str)> = segs
            .iter()
            .map(|s| (s.track.as_str(), s.raw.as_str()))
            .collect();
        assert_eq!(
            texts,
            [
                ("them", "We will ship the fix on Friday."),
                ("them", "Can you send the mapping to Ronan?"),
                ("me", "Sure, I will send it today."),
            ],
            "my copy of their sentence is gone: {texts:?}"
        );
        let m = store::get(&conn, &id).unwrap().unwrap();
        assert_eq!(
            (m.state.as_str(), m.language.as_deref()),
            ("cleaning", Some("en"))
        );
        let job = jobs::list(&conn, &["queued"], 10).unwrap();
        assert!(job.iter().any(|j| j.key == format!("meeting_notes:{id}")));
        assert!(!dir.join(".work").exists(), "scratch is removed");
        // Running the step again gives the same transcript.
        store::set_state(&conn, &id, "transcribing", 6).unwrap();
        transcribe_meeting(&conn, &id, &wc, &stop, 7).unwrap();
        assert_eq!(store::segments(&conn, &id).unwrap().len(), 3);
    }

    #[test]
    fn a_silent_recording_never_starts_whisper_and_says_so() {
        let conn = db();
        let (dir, id) = recording("silent", 2, 2, 0);
        store::adopt(&conn, &dir, 1).unwrap();
        let wc = fake_whisper(&tmp("silent-bin"), true);
        let err = transcribe_meeting(&conn, &id, &wc, &AtomicBool::new(false), 5).unwrap_err();
        assert!(err.contains("no speech"), "{err}");
    }

    #[test]
    fn a_failing_whisper_is_an_error_with_its_message_and_stop_is_honoured() {
        let conn = db();
        let (dir, id) = recording("fail", 2, 0, 8000);
        store::adopt(&conn, &dir, 1).unwrap();
        let wc = fake_whisper(&tmp("fail-bin"), true);
        let err = transcribe_meeting(&conn, &id, &wc, &AtomicBool::new(false), 5).unwrap_err();
        assert!(
            err.contains("whisper exited") && err.contains("boom"),
            "{err}"
        );
        let missing = whisper::Config {
            bin: "/nonexistent/whisper-cli".into(),
            ..wc.clone()
        };
        assert!(
            transcribe_meeting(&conn, &id, &missing, &AtomicBool::new(false), 5)
                .unwrap_err()
                .contains("not found")
        );
        let ok = fake_whisper(&tmp("stop-bin"), false);
        assert_eq!(
            transcribe_meeting(&conn, &id, &ok, &AtomicBool::new(true), 6).unwrap(),
            Transcribed::Interrupted
        );
    }

    #[test]
    fn a_whisper_killed_by_a_signal_is_an_interruption_not_a_failure() {
        let conn = db();
        let (dir, id) = recording("sigterm", 2, 0, 8000);
        store::adopt(&conn, &dir, 1).unwrap();
        let wc = fake_whisper(&tmp("sigterm-bin"), false);
        std::fs::write(&wc.bin, "#!/bin/sh\nkill -TERM $$\n").unwrap();
        assert_eq!(
            transcribe_meeting(&conn, &id, &wc, &AtomicBool::new(false), 5).unwrap(),
            Transcribed::Interrupted
        );
        assert_eq!(
            store::get(&conn, &id).unwrap().unwrap().state,
            "transcribing"
        );
    }

    #[test]
    fn the_scan_adopts_finished_folders_and_queues_their_first_step() {
        let conn = db();
        let root = tmp("scan");
        let (done, _) = recording("scan-a", 1, 1, 8000);
        std::fs::rename(&done, root.join("a")).unwrap();
        let (running, _) = recording("scan-b", 1, 1, 8000);
        let mut j: Value =
            serde_json::from_str(&std::fs::read_to_string(running.join("meeting.json")).unwrap())
                .unwrap();
        j["id"] = json!("20261119-160000");
        j.as_object_mut().unwrap().remove("stopped_at");
        std::fs::write(running.join("meeting.json"), j.to_string()).unwrap();
        std::fs::rename(&running, root.join("b")).unwrap();
        assert_eq!(scan(&conn, &root, 10).unwrap(), 1);
        assert_eq!(
            scan(&conn, &root, 11).unwrap(),
            0,
            "second scan finds nothing new"
        );
        let q = jobs::list(&conn, &["queued"], 10).unwrap();
        let t: Vec<&str> = q.iter().map(|j| j.key.as_str()).collect();
        assert_eq!(t, ["transcribe:20261119-151020"]);
        assert_eq!(
            needs_of(&conn, "transcribe:20261119-151020").ac_or_battery_pct,
            Some(50)
        );
        assert_eq!(q[0].lane, "cpu");
    }

    fn seeded(lang: &str) -> (Connection, String) {
        let conn = db();
        let (dir, id) = recording("notes", 1, 1, 8000);
        store::adopt(&conn, &dir, 1).unwrap();
        store::add_segments(
            &conn,
            &id,
            "them",
            "Them",
            &[
                (1000, 4000, "we ship fraiday".into()),
                (40_000, 44_000, "send mapping to Ronan".into()),
            ],
        )
        .unwrap();
        store::add_segments(
            &conn,
            &id,
            "me",
            "Me",
            &[(50_000, 52_000, "sure i will send it".into())],
        )
        .unwrap();
        store::set_language(&conn, &id, lang).unwrap();
        store::set_state(&conn, &id, "cleaning", 2).unwrap();
        (conn, id)
    }

    fn notes_json() -> Value {
        json!({"title":"Weekly sync","summary":["Ship Friday."],
          "decisions":[{"text":"Ship on Friday","at":"00:01"}],
          "action_items":[
            {"text":"Send the mapping to Ronan","quote":"I will send it today","due":"2099-01-01","due_phrase":"today","at":"00:50","project_hint":null},
            {"text":"Check the logs","quote":"I'll check the logs","due":null,"due_phrase":null,"at":"01:20","project_hint":null}],
          "open_questions":[],"topics":[],"features_mentioned":[],"language_mix":"en"})
    }

    fn clock() -> DayClock {
        DayClock::new(
            chrono_tz::Asia::Kolkata,
            chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        )
    }

    #[test]
    fn notes_become_a_title_todos_an_event_and_a_finished_meeting() {
        let (conn, id) = seeded("hi");
        let cfg = Config::default();
        let calls = std::cell::RefCell::new(Vec::<&'static str>::new());
        let mut ask = |r: &Req<'_>| -> Result<Value, AskError> {
            calls.borrow_mut().push(r.purpose);
            if r.purpose == prompt::CLEAN_PURPOSE {
                let v: Value = serde_json::from_str(r.input).unwrap();
                let segs: Vec<Value> = v["lines"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|l| l["mode"] == "edit")
                    .map(|l| json!({"id": l["id"], "clean": format!("{}.", l["text"].as_str().unwrap())}))
                    .collect();
                Ok(json!({"segments": segs}))
            } else {
                assert!(r.input.contains("Terms likely spoken"));
                assert!(
                    r.input.contains("[00:01] Them: we ship fraiday."),
                    "the cleaned text reaches the notes call"
                );
                assert!(
                    !r.input.contains("- Send the mapping to Ronan"),
                    "this meeting's own todos are not 'already tracked'"
                );
                Ok(notes_json())
            }
        };
        notes_step(&conn, &cfg, &clock(), &id, &mut ask, 100).unwrap();
        assert_eq!(
            *calls.borrow(),
            [prompt::CLEAN_PURPOSE, prompt::NOTES_PURPOSE]
        );
        let m = store::get(&conn, &id).unwrap().unwrap();
        assert_eq!(
            (m.state.as_str(), m.title.as_str()),
            ("done", "Weekly sync")
        );
        assert!(
            m.attendees.is_empty(),
            "names are only what the person types"
        );
        assert!(!m.reviewed, "the person has not been through it yet");
        type TodoRow = (String, String, String, Option<String>, Option<String>);
        let rows: Vec<TodoRow> = conn
            .prepare("SELECT text, owner, status, due, notes FROM todos WHERE source_kind='meeting' ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(rows.len(), 2, "tasks for the person only");
        assert!(
            rows.iter().all(|r| r.1 == "me" && r.2 == "suggested"),
            "nothing is on the list before the review: {rows:?}"
        );
        assert_eq!(rows[0].3.as_deref(), Some("2099-01-01"));
        assert_eq!(
            rows[0].4.as_deref(),
            Some("In the meeting at 00:50: “I will send it today”")
        );
        let label: String = conn
            .query_row("SELECT source_label FROM todos WHERE id=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(label, "from Weekly sync");
        let ev: i64 = conn
            .query_row(
                "SELECT count(*) FROM events WHERE kind='meeting'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ev, 1);
        // Writing the notes again changes nothing: no second set of todos or events. A todo the person touched stays.
        conn.execute(
            "UPDATE todos SET status='done', updated_at=500 WHERE id=1",
            [],
        )
        .unwrap();
        store::set_state(&conn, &id, "summarizing", 101).unwrap();
        notes_step(&conn, &cfg, &clock(), &id, &mut ask, 102).unwrap();
        let st: String = conn
            .query_row("SELECT status FROM todos WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(st, "done");
        let n: i64 = conn
            .query_row("SELECT count(*) FROM todos", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
        let ev: i64 = conn
            .query_row(
                "SELECT count(*) FROM events WHERE kind='meeting'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ev, 1);
        assert_eq!(
            calls.borrow().len(),
            3,
            "the cleaned lines are not cleaned again: only the notes call ran"
        );
    }

    #[test]
    fn english_meetings_skip_the_cleanup_calls() {
        let (conn, id) = seeded("en");
        let mut ask = |r: &Req<'_>| -> Result<Value, AskError> {
            assert_eq!(
                r.purpose,
                prompt::NOTES_PURPOSE,
                "no Haiku call for English"
            );
            Ok(notes_json())
        };
        notes_step(&conn, &Config::default(), &clock(), &id, &mut ask, 100).unwrap();
        assert_eq!(store::get(&conn, &id).unwrap().unwrap().state, "done");
    }

    #[test]
    fn an_answer_that_does_not_match_is_asked_twice_then_the_spoken_words_are_kept() {
        let (conn, id) = seeded("hi");
        let mut clean_calls = 0;
        let mut ask = |r: &Req<'_>| -> Result<Value, AskError> {
            if r.purpose == prompt::CLEAN_PURPOSE {
                clean_calls += 1;
                Ok(json!({"segments": []}))
            } else {
                Ok(notes_json())
            }
        };
        notes_step(&conn, &Config::default(), &clock(), &id, &mut ask, 100).unwrap();
        assert_eq!(clean_calls, 2);
        let segs = store::segments(&conn, &id).unwrap();
        assert!(segs
            .iter()
            .all(|s| s.clean.as_deref() == Some(s.raw.as_str())));
    }

    #[test]
    fn waiting_for_the_model_leaves_the_meeting_where_it_is() {
        let (conn, id) = seeded("hi");
        let mut ask = |_: &Req<'_>| -> Result<Value, AskError> { Err(AskError::Wait(999)) };
        let e = notes_step(&conn, &Config::default(), &clock(), &id, &mut ask, 100).unwrap_err();
        assert_eq!(e, AskError::Wait(999));
        assert_eq!(store::get(&conn, &id).unwrap().unwrap().state, "cleaning");
    }

    #[test]
    fn retry_requeues_the_failed_step_and_resummarize_needs_a_transcript() {
        let (conn, id) = seeded("en");
        store::fail(&conn, &id, "summarizing", "model error", 5).unwrap();
        assert_eq!(retry(&conn, &id, false, 6).unwrap(), "summarizing");
        assert_eq!(store::get(&conn, &id).unwrap().unwrap().state, "cleaning");
        store::fail(&conn, &id, "transcribing", "x", 7).unwrap();
        assert_eq!(retry(&conn, &id, true, 8).unwrap(), "transcribing");
        assert_eq!(
            needs_of(&conn, &format!("transcribe:{id}")).ac_or_battery_pct,
            None,
            "transcribe now skips the power condition"
        );
        assert!(
            resummarize(&conn, &id, 9).is_err(),
            "still queued for transcription"
        );
        // "Transcribe now" also loosens a job that is already waiting for power.
        queue_transcribe(&conn, &id, false, 10, false).unwrap();
        retry(&conn, &id, true, 11).unwrap();
        assert_eq!(
            needs_of(&conn, &format!("transcribe:{id}")).ac_or_battery_pct,
            None
        );
    }

    #[test]
    fn looping_noise_and_echo_are_filtered_out_of_a_stored_transcript_and_only_once() {
        let (conn, id) = seeded("en");
        store::add_segments(
            &conn,
            &id,
            "me",
            "Me",
            &[
                (41_000, 42_000, "Send mapping to Ronan".into()),
                (60_000, 61_000, "It's a lot of color.".into()),
                (62_000, 63_000, "It's a lot of color.".into()),
                (64_000, 65_000, "It's a lot of color.".into()),
                (66_000, 67_000, "its a lot of color".into()),
            ],
        )
        .unwrap();
        let dropped = filter_segments(&conn, &id).unwrap();
        let texts: Vec<String> = store::segments(&conn, &id)
            .unwrap()
            .into_iter()
            .map(|s| s.raw)
            .collect();
        assert_eq!(dropped, 3, "{texts:?}");
        assert!(
            !texts
                .iter()
                .any(|t| t.starts_with("Send mapping to Ronan")),
            "an echo of what Them said at the same time"
        );
        assert_eq!(
            texts
                .iter()
                .filter(|t| t.to_lowercase().contains("color"))
                .count(),
            2
        );
        assert_eq!(filter_segments(&conn, &id).unwrap(), 0);
    }

    #[test]
    fn a_request_to_katniss_during_a_call_is_left_out_of_its_transcript_once() {
        let (conn, id) = seeded("en");
        let started_ms = store::get(&conn, &id).unwrap().unwrap().started_at * 1000;
        store::add_segments(
            &conn,
            &id,
            "me",
            "Me",
            &[
                (10_000, 12_000, "Let's ship it on Friday.".into()),
                (
                    30_000,
                    32_000,
                    "Katniss, set a timer for ten minutes.".into(),
                ),
                (50_000, 52_000, "Okay, talk soon.".into()),
            ],
        )
        .unwrap();
        let dir = std::env::temp_dir().join(format!("katniss-spans-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The talk key was held from 29.8 s to 32.4 s; twice the same span is kept once.
        add_spoken_request(&dir, started_ms + 29_800, started_ms + 32_400).unwrap();
        add_spoken_request(&dir, started_ms + 29_800, started_ms + 32_400).unwrap();
        assert_eq!(
            drop_spoken_requests(&conn, &id, &dir, started_ms).unwrap(),
            1
        );
        let texts: Vec<String> = store::segments(&conn, &id)
            .unwrap()
            .into_iter()
            .map(|s| s.raw)
            .collect();
        assert!(!texts.iter().any(|t| t.contains("timer")), "{texts:?}");
        assert!(
            texts.iter().any(|t| t.contains("Friday"))
                && texts.iter().any(|t| t.contains("talk soon"))
        );
        assert_eq!(
            drop_spoken_requests(&conn, &id, &dir, started_ms).unwrap(),
            0,
            "only once"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_glossary_and_whisper_prompt_are_short_and_deduplicated() {
        let conn = db();
        conn.execute("INSERT INTO people(name) VALUES('Ronan')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO glossary(term, kind) VALUES('Ledger','project')",
            [],
        )
        .unwrap();
        let g = glossary(&conn, &["ronan".into(), "Mara".into()]);
        assert_eq!(g, ["ronan", "Mara", "Ledger"]);
        assert_eq!(
            whisper_prompt(&g),
            "Names and terms: ronan, Mara, Ledger."
        );
        assert_eq!(whisper_prompt(&[]), "");
        let many: Vec<String> = (0..300).map(|i| format!("Name{i}")).collect();
        assert!(whisper_prompt(&many).len() < 720);
    }

    #[test]
    fn audio_can_be_deleted_but_not_while_it_is_being_used() {
        let conn = db();
        let (dir, id) = recording("del", 1, 1, 8000);
        store::adopt(&conn, &dir, 1).unwrap();
        assert!(
            delete_audio(&conn, &id, 2).is_err(),
            "queued for transcription"
        );
        store::set_state(&conn, &id, "done", 3).unwrap();
        assert!(delete_audio(&conn, &id, 4).unwrap() > 0);
        assert!(std::fs::read_dir(dir.join("them"))
            .unwrap()
            .next()
            .is_none());
        assert!(store::get(&conn, &id).unwrap().unwrap().audio_deleted);
    }

    fn fake_diarizer(dir: &Path) -> diarize::Config {
        let bin = dir.join("katniss-diarize");
        std::fs::write(
            &bin,
            r#"#!/bin/sh
printf '%s' '{"seconds":90.0,"segments":[{"start":0.5,"end":9.5,"speaker":0},{"start":40.0,"end":44.0,"speaker":1},{"start":50.0,"end":52.0,"speaker":0}],
  "speakers":[{"id":0,"seconds":61.0,"embedding":[1.0,0.0,0.0]},{"id":1,"seconds":31.0,"embedding":[0.0,1.0,0.0]}]}'
"#,
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        std::fs::write(dir.join("s.onnx"), b"x").unwrap();
        std::fs::write(dir.join("e.onnx"), b"x").unwrap();
        diarize::Config {
            bin,
            segmentation: dir.join("s.onnx"),
            embedding: dir.join("e.onnx"),
            threshold: 0.5,
            threads: 1,
        }
    }

    fn with_transcript(name: &str) -> (Connection, String) {
        let conn = db();
        let (dir, id) = recording(name, 3, 0, 8000);
        store::adopt(&conn, &dir, 1).unwrap();
        store::add_segments(
            &conn,
            &id,
            "them",
            "Them",
            &[
                (1000, 5000, "hello everyone".into()),
                (40_000, 43_000, "send the mapping".into()),
                (50_500, 51_500, "okay".into()),
            ],
        )
        .unwrap();
        (conn, id)
    }

    #[test]
    fn voices_are_told_apart_labelled_and_a_named_voice_is_recognised_next_time() {
        let bin = tmp("diar-bin");
        let dc = fake_diarizer(&bin);
        let (conn, id) = with_transcript("diar1");
        assert_eq!(
            diarize_meeting(&conn, &id, &dc, &AtomicBool::new(false)).unwrap(),
            Some(2)
        );
        let labels: Vec<Option<String>> = store::segments(&conn, &id)
            .unwrap()
            .into_iter()
            .map(|s| s.speaker)
            .collect();
        assert_eq!(
            labels,
            [
                Some("Speaker 1".into()),
                Some("Speaker 2".into()),
                Some("Speaker 1".into())
            ]
        );
        let sp = store::speakers(&conn, &id).unwrap();
        assert_eq!(
            (sp[0].idx, sp[0].seconds as i64, sp[1].idx),
            (0, 61, 1),
            "0 is who spoke most"
        );
        // The lines the model sees carry the voices; a name the person gives is used from then on.
        let lines = lines_of(&store::segments(&conn, &id).unwrap());
        assert_eq!(lines[0].speaker, "Speaker 1");
        store::name_speaker(&conn, &id, 0, Some("Sasha"), 9).unwrap();
        assert_eq!(
            lines_of(&store::segments(&conn, &id).unwrap())[0].speaker,
            "Sasha"
        );
        // A second run replaces the first.
        assert_eq!(
            diarize_meeting(&conn, &id, &dc, &AtomicBool::new(false)).unwrap(),
            Some(2)
        );
        // Another meeting: the same voice is recognised by name, the other stays "Speaker 2".
        let (c2, id2) = {
            let (d2, i2) = recording("diar2", 3, 0, 8000);
            conn.execute("DELETE FROM meetings WHERE id=?1", [&i2]).ok();
            let c = db();
            c.execute("INSERT INTO people(name) VALUES('Sasha')", [])
                .unwrap();
            let vp: Vec<u8> = [1.0f32, 0.0, 0.0]
                .iter()
                .flat_map(|f| f.to_le_bytes())
                .collect();
            c.execute("INSERT INTO speakers(name, voiceprint, samples, updated_at) VALUES('Sasha', ?1, 1, 1)", [vp]).unwrap();
            store::adopt(&c, &d2, 1).unwrap();
            store::add_segments(
                &c,
                &i2,
                "them",
                "Them",
                &[(1000, 5000, "hi".into()), (40_000, 43_000, "yes".into())],
            )
            .unwrap();
            (c, i2)
        };
        diarize_meeting(&c2, &id2, &dc, &AtomicBool::new(false)).unwrap();
        let l: Vec<String> = store::segments(&c2, &id2)
            .unwrap()
            .into_iter()
            .filter_map(|s| s.speaker)
            .collect();
        assert_eq!(l, ["Sasha", "Speaker 2"]);
    }

    #[test]
    fn a_failing_diarizer_does_not_fail_the_meeting_and_stop_is_honoured() {
        let bin = tmp("diar-bin2");
        let mut dc = fake_diarizer(&bin);
        let (conn, id) = with_transcript("diar3");
        std::fs::write(&dc.bin, "#!/bin/sh\necho 'models missing' >&2\nexit 4\n").unwrap();
        let e = diarize_meeting(&conn, &id, &dc, &AtomicBool::new(false)).unwrap_err();
        assert!(e.contains("models missing"), "{e}");
        assert!(store::speakers(&conn, &id).unwrap().is_empty());
        dc.bin = bin.join("katniss-diarize");
        std::fs::write(&dc.bin, "#!/bin/sh\nexec sleep 30\n").unwrap();
        assert_eq!(
            diarize_meeting(&conn, &id, &dc, &AtomicBool::new(true)).unwrap(),
            None
        );
        assert!(!recording_dir_has_work(&conn, &id), "scratch is removed");
    }

    fn recording_dir_has_work(conn: &Connection, id: &str) -> bool {
        let m = store::get(conn, id).unwrap().unwrap();
        PathBuf::from(m.audio_dir.unwrap())
            .join(".work-diarize")
            .exists()
    }

    #[test]
    fn old_reviewed_recordings_expire_only_when_asked_and_nothing_else_does() {
        let conn = db();
        let mk = |name: &str, state: &str, reviewed: bool, ended: i64| {
            let (dir, id) = recording(name, 1, 1, 8000);
            store::adopt(&conn, &dir, 1).unwrap();
            let id2 = format!("{id}-{name}");
            conn.execute(
                "UPDATE meetings SET id=?2, state=?3, ended_at=?4, reviewed_at=?5 WHERE id=?1",
                params![id, id2, state, ended, reviewed.then_some(5)],
            )
            .unwrap();
            (id2, dir)
        };
        let (old_done, d1) = mk("exp1", "done", true, 1000);
        let (unreviewed, d2) = mk("exp2", "done", false, 1000);
        let (recent, d3) = mk("exp3", "done", true, 100 * 86_400);
        let (failed, d4) = mk("exp4", "failed", true, 1000);
        assert_eq!(expire_audio(&conn, 14, 100 * 86_400 + 10).unwrap(), 1);
        assert!(std::fs::read_dir(d1.join("them")).unwrap().next().is_none());
        for d in [&d2, &d3, &d4] {
            assert!(
                std::fs::read_dir(d.join("them")).unwrap().next().is_some(),
                "{}",
                d.display()
            );
        }
        assert!(store::get(&conn, &old_done).unwrap().unwrap().audio_deleted);
        for id in [&unreviewed, &recent, &failed] {
            assert!(!store::get(&conn, id).unwrap().unwrap().audio_deleted);
        }
        assert_eq!(
            expire_audio(&conn, 14, 100 * 86_400 + 10).unwrap(),
            0,
            "a second run does nothing"
        );
    }
}
