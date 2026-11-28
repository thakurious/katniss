//! Meetings in the database (PLAN A6.1): the state machine, the recorder's finished folders adopted as
//! meetings, and the segments of what was said. Capture and speech live in `katniss-audio`; the steps
//! that run them are jobs in `katnissd`.
//!
//! States: `recording → stopping → queued → transcribing → cleaning → summarizing → done`, plus `failed`
//! (with `failed_step`, retryable) and `discarded`.

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::redact::redact;
use serde::Serialize;
use serde_json::Value;

/// `mm:ss` (or `h:mm:ss`) of a time in milliseconds, the way a player shows it.
pub fn mmss(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// A recording shorter than this is not adopted as a meeting.
pub const MIN_SECS: i64 = 45;

pub const STATES: [&str; 9] = [
    "recording",
    "stopping",
    "queued",
    "transcribing",
    "cleaning",
    "summarizing",
    "done",
    "failed",
    "discarded",
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Meeting {
    pub id: String,
    pub title: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub state: String,
    pub failed_step: Option<String>,
    pub error: Option<String>,
    pub progress: Option<f64>,
    pub audio_dir: Option<String>,
    pub audio_deleted: bool,
    pub language: Option<String>,
    pub note_path: Option<String>,
    /// Who was there, as the person typed it (Katniss never guesses names).
    pub attendees: Vec<String>,
    /// Anything the person added about the meeting; searchable.
    pub description: Option<String>,
    /// The person has been through the notes and the proposed tasks.
    pub reviewed: bool,
    /// The person has saved who was there and a note (the form was submitted, even if left empty).
    pub details_saved: bool,
    /// The notes JSON (A6.7 schema) once summarised.
    pub notes: Option<Value>,
}

const COLS: &str =
    "id, COALESCE(title,''), started_at, ended_at, state, failed_step, error, progress, \
                    audio_dir, audio_deleted_at, language, note_path, attendees, notes, description, reviewed_at, details_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Meeting> {
    let attendees: Option<String> = r.get(12)?;
    let notes: Option<String> = r.get(13)?;
    Ok(Meeting {
        id: r.get(0)?,
        title: r.get(1)?,
        started_at: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
        ended_at: r.get(3)?,
        state: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
        failed_step: r.get(5)?,
        error: r.get(6)?,
        progress: r.get(7)?,
        audio_dir: r.get(8)?,
        audio_deleted: r.get::<_, Option<i64>>(9)?.is_some(),
        language: r.get(10)?,
        note_path: r.get(11)?,
        attendees: attendees
            .and_then(|a| serde_json::from_str(&a).ok())
            .unwrap_or_default(),
        description: r
            .get::<_, Option<String>>(14)?
            .filter(|d| !d.trim().is_empty()),
        reviewed: r.get::<_, Option<i64>>(15)?.is_some(),
        details_saved: r.get::<_, Option<i64>>(16)?.is_some(),
        notes: notes.and_then(|n| serde_json::from_str(&n).ok()),
    })
}

pub fn get(conn: &Connection, id: &str) -> rusqlite::Result<Option<Meeting>> {
    conn.query_row(
        &format!("SELECT {COLS} FROM meetings WHERE id=?1"),
        [id],
        row,
    )
    .optional()
}

/// Newest first; discarded meetings are left out.
pub fn list(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<Meeting>> {
    let mut s = conn.prepare(&format!(
        "SELECT {COLS} FROM meetings WHERE state<>'discarded' ORDER BY started_at DESC, id DESC LIMIT ?1"
    ))?;
    let rows = s.query_map([limit], row)?.collect();
    rows
}

/// Meetings in these states are still to be worked on.
pub fn open_ids(conn: &Connection, states: &[&str]) -> rusqlite::Result<Vec<String>> {
    let mut out = Vec::new();
    for st in states {
        let mut s = conn.prepare("SELECT id FROM meetings WHERE state=?1 ORDER BY started_at")?;
        out.extend(s.query_map([st], |r| r.get::<_, String>(0))?.flatten());
    }
    Ok(out)
}

pub fn set_state(conn: &Connection, id: &str, state: &str, now: i64) -> rusqlite::Result<()> {
    debug_assert!(STATES.contains(&state));
    conn.execute(
        "UPDATE meetings SET state=?2, error=NULL, failed_step=NULL, progress=NULL, updated_at=?3 WHERE id=?1",
        params![id, state, now],
    )?;
    Ok(())
}

pub fn set_progress(conn: &Connection, id: &str, p: f64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE meetings SET progress=?2 WHERE id=?1",
        params![id, p.clamp(0.0, 1.0)],
    )?;
    Ok(())
}

/// A step failed: the meeting waits in `failed` until someone retries that step.
pub fn fail(
    conn: &Connection,
    id: &str,
    step: &str,
    error: &str,
    now: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE meetings SET state='failed', failed_step=?2, error=?3, progress=NULL, updated_at=?4 WHERE id=?1",
        params![id, step, error, now],
    )?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Adopted {
    /// A new meeting, queued for transcription.
    New,
    /// Already known: nothing changed.
    Known,
    /// The recorder is still running (no `stopped_at`), or the folder is not a meeting.
    NotYet,
    /// A finished folder with no audio in it, or under `MIN_SECS` long: recorded as discarded.
    Empty,
}

/// Takes a folder the stopgap recorder (D18) finished as a meeting: `meeting.json` with `stopped_at`.
/// Safe to run again.
pub fn adopt(conn: &Connection, dir: &Path, now: i64) -> rusqlite::Result<Adopted> {
    let Ok(text) = std::fs::read_to_string(dir.join("meeting.json")) else {
        return Ok(Adopted::NotYet);
    };
    let Ok(m) = serde_json::from_str::<Value>(&text) else {
        return Ok(Adopted::NotYet);
    };
    let (Some(id), Some(started), Some(stopped)) = (
        m["id"].as_str(),
        m["started_at"].as_i64(),
        m["stopped_at"].as_i64(),
    ) else {
        return Ok(Adopted::NotYet);
    };
    if get(conn, id)?.is_some() {
        return Ok(Adopted::Known);
    }
    let title = m["name"].as_str().unwrap_or("Meeting");
    let have_audio = ["me", "them"].iter().any(|t| {
        std::fs::read_dir(dir.join(t))
            .map(|mut d| {
                d.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "wav")))
            })
            .unwrap_or(false)
    });
    // Under 45 s is a blip (a dictation, a test), not a meeting.
    let have_audio = have_audio && stopped - started >= MIN_SECS;
    let state = if have_audio { "queued" } else { "discarded" };
    conn.execute(
        "INSERT INTO meetings(id, title, started_at, ended_at, platform, state, audio_dir, updated_at)
         VALUES(?1, ?2, ?3, ?4, 'recorder', ?5, ?6, ?7)",
        params![id, title, started, stopped, state, dir.display().to_string(), now],
    )?;
    Ok(if have_audio {
        Adopted::New
    } else {
        Adopted::Empty
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub id: i64,
    pub track: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub speaker: Option<String>,
    pub raw: String,
    pub clean: Option<String>,
}

/// Replaces the segments of one track (a retry of transcription starts over).
pub fn replace_segments(
    conn: &Connection,
    id: &str,
    track: &str,
    speaker: &str,
    segs: &[(i64, i64, String)],
) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM segments WHERE meeting_id=?1 AND track=?2",
        params![id, track],
    )?;
    {
        let mut ins = tx.prepare(
            "INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw) VALUES(?1,?2,?3,?4,?5,?6)",
        )?;
        for (a, b, text) in segs {
            ins.execute(params![id, track, a, b, speaker, text])?;
        }
    }
    tx.commit()
}

/// Adds segments to a track without touching the ones already there (one window at a time).
pub fn add_segments(
    conn: &Connection,
    id: &str,
    track: &str,
    speaker: &str,
    segs: &[(i64, i64, String)],
) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    {
        let mut ins = tx.prepare(
            "INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw) VALUES(?1,?2,?3,?4,?5,?6)",
        )?;
        for (a, b, text) in segs {
            ins.execute(params![id, track, a, b, speaker, text])?;
        }
    }
    tx.commit()
}

/// Whether the track already has speech starting inside `[from_ms, to_ms)` (a window done before a restart).
pub fn has_segments_between(
    conn: &Connection,
    id: &str,
    track: &str,
    from_ms: i64,
    to_ms: i64,
) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM segments WHERE meeting_id=?1 AND track=?2 AND start_ms>=?3 AND start_ms<?4)",
        params![id, track, from_ms, to_ms],
        |r| r.get(0),
    )
}

pub fn delete_segments(conn: &Connection, ids: &[i64]) -> rusqlite::Result<()> {
    for id in ids {
        conn.execute("DELETE FROM segments WHERE id=?1", [id])?;
    }
    Ok(())
}

pub fn clear_segments(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM segments WHERE meeting_id=?1", [id])?;
    Ok(())
}

/// Both tracks in time order.
pub fn segments(conn: &Connection, id: &str) -> rusqlite::Result<Vec<Segment>> {
    let mut s = conn.prepare(
        "SELECT id, track, start_ms, end_ms, speaker, raw, clean FROM segments
         WHERE meeting_id=?1 ORDER BY start_ms, id",
    )?;
    let rows = s
        .query_map([id], |r| {
            Ok(Segment {
                id: r.get(0)?,
                track: r.get(1)?,
                start_ms: r.get(2)?,
                end_ms: r.get(3)?,
                speaker: r.get(4)?,
                raw: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                clean: r.get(6)?,
            })
        })?
        .collect();
    rows
}

pub fn set_clean(conn: &Connection, segment: i64, clean: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE segments SET clean=?2 WHERE id=?1",
        params![segment, clean],
    )?;
    Ok(())
}

pub fn clear_clean(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("UPDATE segments SET clean=NULL WHERE meeting_id=?1", [id])?;
    Ok(())
}

pub fn set_language(conn: &Connection, id: &str, language: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE meetings SET language=?2 WHERE id=?1",
        params![id, language],
    )?;
    Ok(())
}

/// Stores the summary and what was written from it, and marks the meeting done.
pub fn finish(
    conn: &Connection,
    id: &str,
    title: &str,
    notes: &Value,
    note_path: Option<&str>,
    now: i64,
) -> rusqlite::Result<()> {
    // Notes written (again) are to be looked at again: the proposed tasks are new.
    conn.execute(
        "UPDATE meetings SET title=?2, notes=?3, note_path=COALESCE(?4, note_path), state='done', reviewed_at=NULL, details_at=NULL,
           error=NULL, failed_step=NULL, progress=NULL, updated_at=?5 WHERE id=?1",
        params![id, title, notes.to_string(), note_path, now],
    )?;
    Ok(())
}

/// Names typed by the person are split on commas, `;`, " and " and newlines, trimmed, and kept once each.
pub fn parse_names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.replace(" and ", ",").split([',', ';', '\n']) {
        let n = part.trim();
        if !n.is_empty() && n.len() <= 60 && !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.to_string());
        }
    }
    out
}

/// What the person says about the meeting: who was there, a description, optionally a better title. The
/// names also join `people`, so later transcripts and notes spell them the way the person did.
pub fn set_details(
    conn: &Connection,
    id: &str,
    attendees: &[String],
    description: &str,
    title: Option<&str>,
    now: i64,
) -> rusqlite::Result<bool> {
    let desc = redact(description.trim()).text;
    let n = conn.execute(
        "UPDATE meetings SET attendees=?2, description=?3, title=COALESCE(NULLIF(?4,''), title), details_at=?5, updated_at=?5 WHERE id=?1",
        params![
            id,
            serde_json::to_string(attendees).unwrap_or_else(|_| "[]".into()),
            desc,
            title.map(str::trim),
            now
        ],
    )?;
    for name in attendees {
        conn.execute(
            "INSERT INTO people(name) SELECT ?1 WHERE NOT EXISTS (SELECT 1 FROM people WHERE lower(name)=lower(?1))",
            [name],
        )?;
    }
    Ok(n > 0)
}

/// The review is complete when the person has saved the details and no proposed task is waiting for a yes or a no.
/// Marks the meeting reviewed and says so. Safe to call after any step of the review.
pub fn finish_review_if_complete(conn: &Connection, id: &str, now: i64) -> rusqlite::Result<bool> {
    let waiting: i64 = conn.query_row(
        "SELECT count(*) FROM todos WHERE source_kind='meeting' AND source_id LIKE ?1 || ':%' AND status='suggested'",
        [id],
        |r| r.get(0),
    )?;
    if waiting > 0 {
        return Ok(false);
    }
    Ok(conn.execute(
        "UPDATE meetings SET reviewed_at=?2, updated_at=?2
         WHERE id=?1 AND state='done' AND reviewed_at IS NULL AND details_at IS NOT NULL",
        params![id, now],
    )? > 0)
}

/// The names the person has saved, the ones used most first (then the most recent, then A to Z).
pub fn people_names(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut s = conn.prepare(
        "SELECT p.name,
                (SELECT count(*) FROM meetings m, json_each(m.attendees) j WHERE lower(j.value)=lower(p.name)) AS used,
                (SELECT max(m.started_at) FROM meetings m, json_each(m.attendees) j WHERE lower(j.value)=lower(p.name)) AS last
         FROM people p WHERE p.name IS NOT NULL AND trim(p.name) <> ''
         ORDER BY used DESC, COALESCE(last, 0) DESC, lower(p.name)",
    )?;
    let rows = s.query_map([], |r| r.get::<_, String>(0))?.collect();
    rows
}

// ---- who spoke

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Speaker {
    pub idx: i64,
    /// The name the person gave (or a remembered voice recognised).
    pub name: Option<String>,
    pub seconds: f64,
    /// What the transcript says: the name, or "Speaker N".
    pub label: String,
    #[serde(skip)]
    pub embedding: Vec<f32>,
}

pub fn speaker_label(idx: i64, name: Option<&str>) -> String {
    name.filter(|n| !n.trim().is_empty())
        .map_or_else(|| format!("Speaker {}", idx + 1), str::to_string)
}

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn unblob(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

pub fn speakers(conn: &Connection, id: &str) -> rusqlite::Result<Vec<Speaker>> {
    let mut s = conn.prepare(
        "SELECT idx, name, seconds, embedding FROM meeting_speakers WHERE meeting_id=?1 ORDER BY idx",
    )?;
    let rows = s
        .query_map([id], |r| {
            let name: Option<String> = r.get(1)?;
            let idx: i64 = r.get(0)?;
            Ok(Speaker {
                idx,
                label: speaker_label(idx, name.as_deref()),
                name,
                seconds: r.get(2)?,
                embedding: r
                    .get::<_, Option<Vec<u8>>>(3)?
                    .map(|b| unblob(&b))
                    .unwrap_or_default(),
            })
        })?
        .collect();
    rows
}

/// Stores the voices found in a meeting (a second run replaces them) and labels the other side's transcript lines.
/// `voices` is `(idx, seconds, embedding, name)`; `lines` is `(segment id, idx)`.
pub fn save_speakers(
    conn: &Connection,
    id: &str,
    voices: &[(i64, f64, Vec<f32>, Option<String>)],
    lines: &[(i64, i64)],
) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM meeting_speakers WHERE meeting_id=?1", [id])?;
    for (idx, secs, e, name) in voices {
        tx.execute(
            "INSERT INTO meeting_speakers(meeting_id, idx, name, seconds, embedding) VALUES(?1,?2,?3,?4,?5)",
            params![id, idx, name, secs, blob(e)],
        )?;
    }
    for (seg, idx) in lines {
        let name = voices
            .iter()
            .find(|v| v.0 == *idx)
            .and_then(|v| v.3.clone());
        tx.execute(
            "UPDATE segments SET speaker=?2 WHERE id=?1",
            params![seg, speaker_label(*idx, name.as_deref())],
        )?;
    }
    tx.commit()
}

/// The voices of people the person has named, for recognising them in a later meeting.
pub fn voiceprints(conn: &Connection) -> rusqlite::Result<Vec<(String, Vec<f32>)>> {
    let mut s = conn.prepare(
        "SELECT name, voiceprint FROM speakers WHERE name IS NOT NULL AND voiceprint IS NOT NULL",
    )?;
    let rows = s
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, unblob(&r.get::<_, Vec<u8>>(1)?)))
        })?
        .collect();
    rows
}

/// The person says who a voice is (`None` takes the name off). The transcript lines of that voice take the name, the
/// name joins `people`, and its voice joins that person's remembered voiceprint (averaged over the meetings it was
/// named in), so the next meeting can recognise it.
pub fn name_speaker(
    conn: &Connection,
    id: &str,
    idx: i64,
    name: Option<&str>,
    now: i64,
) -> rusqlite::Result<bool> {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let Some(sp) = speakers(conn, id)?.into_iter().find(|s| s.idx == idx) else {
        return Ok(false);
    };
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE segments SET speaker=?3 WHERE meeting_id=?1 AND track='them' AND speaker=?2",
        params![id, sp.label, speaker_label(idx, name)],
    )?;
    tx.execute(
        "UPDATE meeting_speakers SET name=?3 WHERE meeting_id=?1 AND idx=?2",
        params![id, idx, name],
    )?;
    if let Some(n) = name {
        tx.execute(
            "INSERT INTO people(name) SELECT ?1 WHERE NOT EXISTS (SELECT 1 FROM people WHERE lower(name)=lower(?1))",
            [n],
        )?;
        if !sp.embedding.is_empty() {
            let old: Option<(Vec<u8>, i64)> = tx
                .query_row(
                    "SELECT voiceprint, COALESCE(samples,0) FROM speakers WHERE lower(name)=lower(?1)",
                    [n],
                    |r| Ok((r.get::<_, Option<Vec<u8>>>(0)?.unwrap_or_default(), r.get(1)?)),
                )
                .ok();
            match old {
                Some((vp, k)) if !vp.is_empty() && unblob(&vp).len() == sp.embedding.len() => {
                    let o = unblob(&vp);
                    let mean: Vec<f32> = o
                        .iter()
                        .zip(&sp.embedding)
                        .map(|(a, b)| (a * k as f32 + b) / (k as f32 + 1.0))
                        .collect();
                    tx.execute(
                        "UPDATE speakers SET voiceprint=?2, samples=?3, updated_at=?4 WHERE lower(name)=lower(?1)",
                        params![n, blob(&mean), k + 1, now],
                    )?;
                }
                Some(_) => {
                    tx.execute(
                        "UPDATE speakers SET voiceprint=?2, samples=1, updated_at=?3 WHERE lower(name)=lower(?1)",
                        params![n, blob(&sp.embedding), now],
                    )?;
                }
                None => {
                    tx.execute(
                        "INSERT INTO speakers(name, voiceprint, samples, updated_at) VALUES(?1, ?2, 1, ?3)",
                        params![n, blob(&sp.embedding), now],
                    )?;
                }
            }
        }
    }
    tx.commit()?;
    Ok(true)
}

pub fn mark_reviewed(conn: &Connection, id: &str, now: i64) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE meetings SET reviewed_at=?2, updated_at=?2 WHERE id=?1 AND state='done'",
        params![id, now],
    )? > 0)
}

pub fn mark_audio_deleted(conn: &Connection, id: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE meetings SET audio_deleted_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    Ok(())
}

/// Removes the meeting and what hangs off it (segments cascade). Todos made from it stay.
pub fn forget(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    conn.execute(
        "DELETE FROM chunks WHERE entity_type='meeting' AND entity_id=?1",
        [id],
    )?;
    Ok(conn.execute("DELETE FROM meetings WHERE id=?1", [id])? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&mut c).unwrap();
        c
    }

    fn folder(name: &str, stopped: bool, wav: bool) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("katniss-meet-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("them")).unwrap();
        std::fs::create_dir_all(d.join("me")).unwrap();
        if wav {
            std::fs::write(d.join("them/20261119-151020.wav"), b"x").unwrap();
        }
        let stop = if stopped {
            r#","stopped_at":1795086140"#
        } else {
            ""
        };
        std::fs::write(
            d.join("meeting.json"),
            format!(
                r#"{{"id":"20261119-151020","name":"Call 15:10","started_at":1795081220{stop}}}"#
            ),
        )
        .unwrap();
        d
    }

    #[test]
    fn a_finished_folder_is_adopted_once() {
        let c = db();
        let d = folder("adopt", true, true);
        assert_eq!(adopt(&c, &d, 10).unwrap(), Adopted::New);
        assert_eq!(adopt(&c, &d, 11).unwrap(), Adopted::Known);
        let m = get(&c, "20261119-151020").unwrap().unwrap();
        assert_eq!(
            (m.state.as_str(), m.title.as_str()),
            ("queued", "Call 15:10")
        );
        assert_eq!(m.ended_at, Some(1795086140));
    }

    #[test]
    fn a_running_or_silent_folder_is_not_a_meeting_yet() {
        let c = db();
        assert_eq!(
            adopt(&c, &folder("run", false, true), 1).unwrap(),
            Adopted::NotYet
        );
        assert_eq!(
            adopt(&c, &folder("empty", true, false), 1).unwrap(),
            Adopted::Empty
        );
        assert!(list(&c, 10).unwrap().is_empty(), "discarded is not listed");
        assert_eq!(
            adopt(&c, Path::new("/nonexistent"), 1).unwrap(),
            Adopted::NotYet
        );
    }

    #[test]
    fn a_recording_under_45_seconds_is_not_a_meeting() {
        let c = db();
        let d = folder("blip", true, true);
        let text = std::fs::read_to_string(d.join("meeting.json"))
            .unwrap()
            .replace("1795086140", "1795081240");
        std::fs::write(d.join("meeting.json"), text).unwrap();
        assert_eq!(adopt(&c, &d, 1).unwrap(), Adopted::Empty);
        assert!(list(&c, 10).unwrap().is_empty());
    }

    #[test]
    fn segments_are_replaced_per_track_and_listed_in_time_order() {
        let c = db();
        adopt(&c, &folder("seg", true, true), 1).unwrap();
        let id = "20261119-151020";
        replace_segments(
            &c,
            id,
            "them",
            "Them",
            &[(5000, 7000, "b".into()), (0, 2000, "a".into())],
        )
        .unwrap();
        replace_segments(&c, id, "me", "me", &[(3000, 4000, "m".into())]).unwrap();
        replace_segments(&c, id, "them", "Them", &[(0, 2000, "a2".into())]).unwrap();
        let s = segments(&c, id).unwrap();
        let raw: Vec<&str> = s.iter().map(|s| s.raw.as_str()).collect();
        assert_eq!(raw, ["a2", "m"]);
        set_clean(&c, s[0].id, "A two").unwrap();
        assert_eq!(segments(&c, id).unwrap()[0].clean.as_deref(), Some("A two"));
    }

    #[test]
    fn failure_is_remembered_and_cleared_by_the_next_state() {
        let c = db();
        adopt(&c, &folder("fail", true, true), 1).unwrap();
        let id = "20261119-151020";
        fail(&c, id, "transcribing", "model missing", 5).unwrap();
        let m = get(&c, id).unwrap().unwrap();
        assert_eq!(
            (m.state.as_str(), m.failed_step.as_deref()),
            ("failed", Some("transcribing"))
        );
        set_state(&c, id, "queued", 6).unwrap();
        let m = get(&c, id).unwrap().unwrap();
        assert!(m.error.is_none() && m.failed_step.is_none());
        finish(
            &c,
            id,
            "Weekly sync",
            &serde_json::json!({"summary":["x"]}),
            Some("a/b.md"),
            9,
        )
        .unwrap();
        let m = get(&c, id).unwrap().unwrap();
        assert_eq!(
            (m.state.as_str(), m.title.as_str()),
            ("done", "Weekly sync")
        );
        assert!(m.attendees.is_empty() && !m.reviewed);
        assert_eq!(m.notes.unwrap()["summary"][0], "x");
        assert!(forget(&c, id).unwrap());
        assert!(get(&c, id).unwrap().is_none());
    }

    #[test]
    fn names_are_what_the_person_typed_split_and_kept_once() {
        assert_eq!(
            parse_names("Sasha, Mara and  Ronan; sasha\n"),
            ["Sasha", "Mara", "Ronan"]
        );
        assert!(parse_names("  , ").is_empty());
    }

    #[test]
    fn details_are_saved_remembered_as_people_and_reset_by_new_notes() {
        let c = db();
        adopt(&c, &folder("details", true, true), 1).unwrap();
        let id = "20261119-151020";
        assert!(
            !mark_reviewed(&c, id, 3).unwrap(),
            "only a finished meeting is reviewed"
        );
        finish(
            &c,
            id,
            "Call 15:10",
            &serde_json::json!({"summary":[]}),
            None,
            4,
        )
        .unwrap();
        assert!(set_details(
            &c,
            id,
            &["Sasha".into(), "Mara".into()],
            " Sprint planning for Ledger ",
            Some("Sprint planning"),
            5
        )
        .unwrap());
        let m = get(&c, id).unwrap().unwrap();
        assert_eq!(
            (m.title.as_str(), m.description.as_deref()),
            ("Sprint planning", Some("Sprint planning for Ledger"))
        );
        assert_eq!(m.attendees, ["Sasha", "Mara"]);
        let n: i64 = c
            .query_row("SELECT count(*) FROM people", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
        set_details(&c, id, &["Sasha".into()], "", None, 6).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM people", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2, "a name is remembered once");
        assert_eq!(
            get(&c, id).unwrap().unwrap().title,
            "Sprint planning",
            "an empty title keeps the old one"
        );
        assert!(mark_reviewed(&c, id, 7).unwrap());
        assert!(get(&c, id).unwrap().unwrap().reviewed);
        finish(
            &c,
            id,
            "Sprint planning",
            &serde_json::json!({"summary":["y"]}),
            None,
            8,
        )
        .unwrap();
        let m = get(&c, id).unwrap().unwrap();
        assert!(!m.reviewed, "new notes are to be reviewed again");
        assert_eq!(m.attendees, ["Sasha"], "and the names stay");
    }

    #[test]
    fn the_review_completes_itself_when_details_are_saved_and_no_task_waits() {
        let c = db();
        adopt(&c, &folder("complete", true, true), 1).unwrap();
        let id = "20261119-151020";
        finish(&c, id, "Call", &serde_json::json!({"summary":[]}), None, 2).unwrap();
        c.execute(
            "INSERT INTO todos(text, owner, status, source_kind, source_id, created_at, updated_at) VALUES('t','me','suggested','meeting',?1,1,1)",
            [format!("{id}:0")],
        )
        .unwrap();
        assert!(
            !finish_review_if_complete(&c, id, 3).unwrap(),
            "nothing saved yet"
        );
        set_details(&c, id, &[], "", None, 4).unwrap();
        assert!(
            get(&c, id).unwrap().unwrap().details_saved,
            "saving an empty form still counts as having looked"
        );
        assert!(
            !finish_review_if_complete(&c, id, 5).unwrap(),
            "a task still waits"
        );
        c.execute("UPDATE todos SET status='open'", []).unwrap();
        assert!(finish_review_if_complete(&c, id, 6).unwrap());
        assert!(get(&c, id).unwrap().unwrap().reviewed);
        assert!(
            !finish_review_if_complete(&c, id, 7).unwrap(),
            "already done"
        );
        finish(
            &c,
            id,
            "Call",
            &serde_json::json!({"summary":["new"]}),
            None,
            8,
        )
        .unwrap();
        let m = get(&c, id).unwrap().unwrap();
        assert!(
            !m.reviewed && !m.details_saved,
            "new notes start a new review"
        );
    }

    #[test]
    fn saved_names_come_most_used_first() {
        let c = db();
        for (id, who) in [
            ("a", r#"["Sasha","Mara"]"#),
            ("b", r#"["mara"]"#),
            ("c", "[]"),
        ] {
            c.execute(
                "INSERT INTO meetings(id, started_at, state, attendees) VALUES(?1, 10, 'done', ?2)",
                params![id, who],
            )
            .unwrap();
        }
        for n in ["Ronan", "Sasha", "Mara"] {
            c.execute("INSERT INTO people(name) VALUES(?1)", [n])
                .unwrap();
        }
        assert_eq!(people_names(&c).unwrap(), ["Mara", "Sasha", "Ronan"]);
    }

    #[test]
    fn a_named_voice_labels_its_lines_and_is_remembered_for_the_next_meeting() {
        let c = db();
        adopt(&c, &folder("spk", true, true), 1).unwrap();
        let id = "20261119-151020";
        replace_segments(
            &c,
            id,
            "them",
            "Them",
            &[
                (0, 1000, "a".into()),
                (2000, 3000, "b".into()),
                (4000, 5000, "c".into()),
            ],
        )
        .unwrap();
        let ids: Vec<i64> = segments(&c, id).unwrap().iter().map(|s| s.id).collect();
        save_speakers(
            &c,
            id,
            &[
                (0, 20.0, vec![1.0, 0.0], None),
                (1, 5.0, vec![0.0, 1.0], None),
            ],
            &[(ids[0], 0), (ids[1], 1), (ids[2], 0)],
        )
        .unwrap();
        let labels: Vec<String> = segments(&c, id)
            .unwrap()
            .into_iter()
            .filter_map(|s| s.speaker)
            .collect();
        assert_eq!(labels, ["Speaker 1", "Speaker 2", "Speaker 1"]);
        assert!(name_speaker(&c, id, 0, Some(" Sasha "), 9).unwrap());
        let labels: Vec<String> = segments(&c, id)
            .unwrap()
            .into_iter()
            .filter_map(|s| s.speaker)
            .collect();
        assert_eq!(labels, ["Sasha", "Speaker 2", "Sasha"]);
        assert_eq!(speakers(&c, id).unwrap()[0].label, "Sasha");
        let vp = voiceprints(&c).unwrap();
        assert_eq!(vp, vec![("Sasha".to_string(), vec![1.0, 0.0])]);
        let n: i64 = c
            .query_row("SELECT count(*) FROM people WHERE name='Sasha'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 1);
        // Named again in another meeting: the voiceprint is the mean of the two.
        adopt(&c, &folder("spk2", true, true), 1).ok();
        c.execute(
            "INSERT INTO meetings(id, started_at, state) VALUES('m2', 5, 'done')",
            [],
        )
        .unwrap();
        save_speakers(&c, "m2", &[(0, 9.0, vec![0.0, 1.0], None)], &[]).unwrap();
        name_speaker(&c, "m2", 0, Some("sasha"), 10).unwrap();
        assert_eq!(
            voiceprints(&c).unwrap(),
            vec![("Sasha".to_string(), vec![0.5, 0.5])]
        );
        // Taking the name off goes back to "Speaker N" and keeps the voiceprint.
        name_speaker(&c, id, 0, None, 11).unwrap();
        assert_eq!(speakers(&c, id).unwrap()[0].label, "Speaker 1");
        assert!(
            !name_speaker(&c, id, 7, Some("x"), 12).unwrap(),
            "no such voice"
        );
    }
}
