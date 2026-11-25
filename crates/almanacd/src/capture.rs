//! Recording meetings inside the daemon (PLAN A6.3). `almanac_audio::capture::Recorder` does the audio; this
//! owns the one recording that may run, its database row and folder, the guards (disk, silence), sleep and
//! wake, and crash recovery. A recording is a folder under `meetings/<id>/{me,them}/` plus a `meetings` row
//! that goes `recording → stopping → queued`; the transcription job takes it from there.
//!
//! * The folder format is the one the old bar script wrote (D18), so transcription didn't change.
//! * Auto-stop: both tracks silent for 10 minutes, or less than 300 MB free. A silence stop can be undone for
//!   5 minutes (`resume_last`): the meeting waits in `stopping` before it is queued.
//! * Sleep: `PrepareForSleep` pauses (segments closed). On wake the same meeting continues if it was under
//!   15 minutes, otherwise it ends with a notice.
//! * Crash: a `recording` row with no recorder behind it (the daemon was killed) is finished from the audio on disk.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use almanac_audio::capture::{self, Params, Recorder, Tools};
use almanac_core::meetings as store;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::state::{now, Daemon};

/// Refuse to start below this many KB free (1 GB); stop below `STOP_FREE_KB` (300 MB).
const MIN_FREE_KB: u64 = 1024 * 1024;
const STOP_FREE_KB: u64 = 300 * 1024;
/// Both tracks quiet this long ends the recording (A6.3).
pub const SILENCE_STOP_SECS: i64 = 10 * 60;
/// A silence stop can be undone for this long.
const UNDO_SECS: i64 = 5 * 60;
/// A sleep shorter than this continues the same meeting.
const SLEEP_RESUME_SECS: i64 = 15 * 60;
const SEGMENT_SECS: u32 = 30;
/// How long a new recording may take to show audio on both tracks.
const FIRST_AUDIO_SECS: u64 = 8;

struct Active {
    recorder: Recorder,
    id: String,
    dir: PathBuf,
    title: String,
    started_at: i64,
    auto: bool,
    paused_at: Option<i64>,
    mic: bool,
}

/// A silence stop waiting out its undo window.
struct Pending {
    id: String,
    dir: PathBuf,
    at: i64,
    title: String,
    started_at: i64,
    mic: bool,
    auto: bool,
}

#[derive(Default)]
struct State {
    active: Option<Active>,
    pending: Option<Pending>,
    /// Something to tell the person (shown in the Island), with the time it happened.
    notice: Option<(i64, String)>,
}

pub struct Capture {
    state: Mutex<State>,
    tools: Tools,
    /// Both tracks quiet this long ends the recording.
    silence_secs: i64,
}

impl Capture {
    pub fn new() -> Self {
        Self::with_tools(Tools::default())
    }

    pub fn with_tools(tools: Tools) -> Self {
        Self {
            state: Mutex::new(State::default()),
            tools,
            silence_secs: SILENCE_STOP_SECS,
        }
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn recording(&self) -> bool {
        self.st().active.is_some()
    }

    fn set_notice(&self, text: impl Into<String>) {
        self.st().notice = Some((now(), text.into()));
    }
}

impl Default for Capture {
    fn default() -> Self {
        Self::new()
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn free_kb(dir: &Path) -> Option<u64> {
    let probe = if dir.exists() { dir } else { dir.parent()? };
    let out = Command::new("df")
        .args(["--output=avail", "-k"])
        .arg(probe)
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .nth(1)?
        .trim()
        .parse()
        .ok()
}

fn write_meeting_json(
    dir: &Path,
    id: &str,
    name: &str,
    started: i64,
    stopped: Option<i64>,
    segs: Option<(u64, u64)>,
) {
    let mut v = json!({"id": id, "name": name, "started_at": started,
                       "format": "s16le 16000 Hz mono WAV segments"});
    if let Some(s) = stopped {
        v["stopped_at"] = json!(s);
    }
    if let Some((me, them)) = segs {
        v["segments"] = json!({"me": me, "them": them});
    }
    let tmp = dir.join("meeting.json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(&v).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join("meeting.json"));
    }
}

fn open(d: &Daemon) -> Result<Connection, String> {
    almanac_core::db::open(&d.paths.db_file()).map_err(|e| e.to_string())
}

impl Capture {
    /// Starts a recording. Fails, leaving nothing behind, when one is running, the disk is nearly full, or no audio
    /// arrives on both tracks within 8 s (a silent "recording" is the worst failure).
    pub fn start(&self, d: &Daemon, title: Option<&str>, auto: bool) -> Result<Value, String> {
        {
            let st = self.st();
            if let Some(a) = &st.active {
                return Err(format!("already recording: {}", a.title));
            }
        }
        // A silence stop still waiting out its undo window is finished first.
        self.finalize_pending(d, true);
        let meetings = crate::meetings::meetings_dir(d);
        std::fs::create_dir_all(&meetings).map_err(|e| format!("{}: {e}", meetings.display()))?;
        if free_kb(&meetings).is_some_and(|kb| kb < MIN_FREE_KB) {
            return Err("less than 1 GB free: not starting".into());
        }
        let started_at = now();
        let t = chrono::DateTime::from_timestamp(started_at, 0)
            .map(|t| t.with_timezone(&chrono::Local))
            .unwrap_or_default();
        let id = t.format("%Y%m%d-%H%M%S").to_string();
        let dir = meetings.join(&id);
        // A calendar event running now names the meeting (A6.4); otherwise "Call HH:MM".
        let event = open(d).ok().and_then(|c| {
            almanac_collect::calendar::matching(&c, started_at)
                .ok()
                .flatten()
        });
        let title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| event.as_ref().map(|e| e.title.clone()))
            .unwrap_or_else(|| format!("Call {}", t.format("%H:%M")));
        let mic = d.config.meetings.record_mic;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write_meeting_json(&dir, &id, &title, started_at, None, None);
        let conn = open(d)?;
        conn.execute(
            "INSERT INTO meetings(id, title, started_at, platform, state, audio_dir, calendar_event_id, updated_at)
             VALUES(?1, ?2, ?3, 'daemon', 'recording', ?4, ?5, ?3)",
            params![id, title, started_at, dir.display().to_string(), event.as_ref().map(|e| e.id.clone())],
        )
        .map_err(|e| e.to_string())?;
        let recorder = Recorder::start(
            &self.tools,
            &Params {
                dir: dir.clone(),
                meeting_id: id.clone(),
                record_mic: mic,
                segment_secs: SEGMENT_SECS,
            },
        )
        .map_err(|e| e.to_string())?;
        let end = std::time::Instant::now() + Duration::from_secs(FIRST_AUDIO_SECS);
        while recorder.audio_seen() != (true, true) {
            if std::time::Instant::now() >= end {
                let why = recorder
                    .degraded()
                    .unwrap_or_else(|| "no audio from PipeWire".to_string());
                let _ = recorder.stop();
                let _ = std::fs::remove_dir_all(&dir);
                let _ = conn.execute("DELETE FROM meetings WHERE id=?1", [&id]);
                return Err(format!(
                    "no audio after {FIRST_AUDIO_SECS} s ({why}); not recording"
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.st().active = Some(Active {
            recorder,
            id: id.clone(),
            dir,
            title: title.clone(),
            started_at,
            auto,
            paused_at: None,
            mic,
        });
        self.st().notice = None;
        Ok(json!({"id": id, "title": title, "started_at": started_at, "auto": auto}))
    }

    /// Ends the recording and queues it, or throws it away (`discard`). `why` becomes a notice.
    pub fn stop(&self, d: &Daemon, discard: bool, why: Option<&str>) -> Result<Value, String> {
        let Some(a) = self.st().active.take() else {
            return Err("not recording".into());
        };
        let Active {
            recorder,
            id,
            dir,
            title,
            started_at,
            mic,
            ..
        } = a;
        let summary = recorder.stop();
        let t = now();
        let conn = open(d)?;
        if discard {
            let _ = std::fs::remove_dir_all(&dir);
            let _ = conn.execute("DELETE FROM meetings WHERE id=?1", [&id]);
            self.set_notice("Recording discarded");
            return Ok(json!({"discarded": id}));
        }
        write_meeting_json(
            &dir,
            &id,
            &title,
            started_at,
            Some(t),
            Some((summary.me, summary.them)),
        );
        finish_folder(&conn, &id, &dir, started_at, t, mic).map_err(|e| e.to_string())?;
        if let Some(w) = why {
            self.set_notice(w);
        }
        Ok(json!({"id": id, "stopped_at": t, "segments": {"me": summary.me, "them": summary.them}}))
    }

    /// A silence stop: the meeting waits in `stopping` for the undo window before it is queued.
    fn stop_for_silence(&self, d: &Daemon, silent_since: i64) {
        let Some(a) = self.st().active.take() else {
            return;
        };
        let Active {
            recorder,
            id,
            dir,
            title,
            started_at,
            auto,
            mic,
            ..
        } = a;
        let summary = recorder.stop();
        let t = now();
        write_meeting_json(
            &dir,
            &id,
            &title,
            started_at,
            Some(t),
            Some((summary.me, summary.them)),
        );
        if let Ok(conn) = open(d) {
            let _ = conn.execute(
                "UPDATE meetings SET state='stopping', ended_at=?2, updated_at=?2 WHERE id=?1",
                params![id, t],
            );
        }
        let hm = chrono::DateTime::from_timestamp(silent_since, 0)
            .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
            .unwrap_or_default();
        let mut st = self.st();
        st.pending = Some(Pending {
            id,
            dir,
            at: t,
            title,
            started_at,
            mic,
            auto,
        });
        st.notice = Some((t, format!("Stopped: silence since {hm}")));
    }

    /// Undo a silence stop within 5 minutes: the same meeting records on.
    pub fn resume_last(&self, d: &Daemon) -> Result<Value, String> {
        let p = {
            let mut st = self.st();
            if st.active.is_some() {
                return Err("already recording".into());
            }
            st.pending.take().ok_or("nothing to resume")?
        };
        if now() - p.at > UNDO_SECS {
            self.finalize(d, p);
            return Err("too late: the meeting was already saved".into());
        }
        let recorder = Recorder::start(
            &self.tools,
            &Params {
                dir: p.dir.clone(),
                meeting_id: p.id.clone(),
                record_mic: p.mic,
                segment_secs: SEGMENT_SECS,
            },
        )
        .map_err(|e| e.to_string())?;
        if let Ok(conn) = open(d) {
            let _ = conn.execute(
                "UPDATE meetings SET state='recording', ended_at=NULL, updated_at=?2 WHERE id=?1",
                params![p.id, now()],
            );
        }
        let mut st = self.st();
        st.notice = None;
        st.active = Some(Active {
            recorder,
            id: p.id.clone(),
            dir: p.dir,
            title: p.title,
            started_at: p.started_at,
            auto: p.auto,
            paused_at: None,
            mic: p.mic,
        });
        Ok(json!({"resumed": p.id}))
    }

    fn finalize(&self, d: &Daemon, p: Pending) {
        if let Ok(conn) = open(d) {
            let _ = finish_folder(&conn, &p.id, &p.dir, p.started_at, p.at, p.mic);
        }
    }

    /// Queues a silence stop whose undo window has passed (or at once with `force`).
    fn finalize_pending(&self, d: &Daemon, force: bool) {
        let p = {
            let mut st = self.st();
            match &st.pending {
                Some(p) if force || now() - p.at > UNDO_SECS => st.pending.take(),
                _ => None,
            }
        };
        if let Some(p) = p {
            self.finalize(d, p);
        }
    }

    pub fn mark(&self) -> Result<Value, String> {
        let st = self.st();
        let a = st.active.as_ref().ok_or("not recording")?;
        let at = a.recorder.mark().map_err(|e| e.to_string())?;
        Ok(json!({"marked_ms": at}))
    }

    /// One look every couple of seconds: the guards.
    pub fn tick(&self, d: &Daemon) {
        self.finalize_pending(d, false);
        let (dir, silent) = {
            let st = self.st();
            let Some(a) = st.active.as_ref() else {
                return;
            };
            if a.paused_at.is_some() {
                return;
            }
            (a.dir.clone(), a.recorder.silent_for_ms(now_ms()))
        };
        if free_kb(&dir).is_some_and(|kb| kb < STOP_FREE_KB) {
            let _ = self.stop(d, false, Some("Recording stopped: the disk is almost full"));
            return;
        }
        if silent >= self.silence_secs * 1000 {
            // `silent` is measured from the last loud moment: that is when the quiet began.
            self.stop_for_silence(d, now() - silent / 1000);
        }
    }

    /// The laptop is going to sleep: close the segments and wait.
    pub fn sleeping(&self) {
        let mut st = self.st();
        if let Some(a) = st.active.as_mut() {
            a.recorder.pause();
            a.paused_at.get_or_insert(now());
        }
    }

    /// The laptop woke: continue a short sleep, end a long one.
    pub fn woke(&self, d: &Daemon) {
        let long = {
            let mut st = self.st();
            let Some(a) = st.active.as_mut() else {
                return;
            };
            let Some(at) = a.paused_at.take() else {
                return;
            };
            if now() - at <= SLEEP_RESUME_SECS {
                a.recorder.resume();
                false
            } else {
                true
            }
        };
        if long {
            let _ = self.stop(d, false, Some("Recording stopped when the laptop slept"));
        }
    }

    /// What the widget and the Island show.
    pub fn status(&self) -> Value {
        let st = self.st();
        let recording = st.active.as_ref().map(|a| {
            let (me, them) = a.recorder.levels();
            json!({"id": a.id, "name": a.title, "started_at": a.started_at, "auto": a.auto,
                   "paused": a.paused_at.is_some(), "me": me, "them": them, "mic": a.mic,
                   "warning": a.recorder.degraded(), "moments": capture::read_moments(&a.dir).len()})
        });
        let undo = st
            .pending
            .as_ref()
            .map(|p| json!({"id": p.id, "until": p.at + UNDO_SECS}));
        json!({"recording": recording, "undo": undo, "notice": st.notice.as_ref().map(|(at, t)| json!({"at": at, "text": t}))})
    }
}

/// A finished folder becomes a meeting waiting for transcription (or a discarded blip).
fn finish_folder(
    conn: &Connection,
    id: &str,
    dir: &Path,
    started: i64,
    ended: i64,
    _mic: bool,
) -> rusqlite::Result<()> {
    let have_audio = capture::last_audio_ms(dir).is_some();
    let long_enough = ended - started >= store::MIN_SECS;
    if have_audio && long_enough {
        conn.execute(
            "UPDATE meetings SET state='queued', ended_at=?2, updated_at=?2 WHERE id=?1",
            params![id, ended],
        )?;
        crate::meetings::queue_transcribe(conn, id, false, ended, false)?;
    } else {
        conn.execute(
            "UPDATE meetings SET state='discarded', ended_at=?2, updated_at=?2 WHERE id=?1",
            params![id, ended],
        )?;
    }
    Ok(())
}

/// At daemon start: a `recording` or `stopping` row has nothing behind it (the daemon was killed, or it stopped
/// while the undo window was open). Finish it from the audio on disk.
pub fn recover(d: &Daemon) -> Result<usize, String> {
    let conn = open(d)?;
    recover_in(&conn).map_err(|e| e.to_string())
}

fn recover_in(conn: &Connection) -> rusqlite::Result<usize> {
    let rows: Vec<(String, Option<String>, i64)> = {
        let mut s = conn.prepare(
            "SELECT id, audio_dir, COALESCE(started_at,0) FROM meetings WHERE state IN ('recording','stopping')",
        )?;
        let rows = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        rows
    };
    let mut n = 0;
    for (id, dir, started) in rows {
        let dir = dir.map(PathBuf::from).unwrap_or_default();
        let ended = capture::last_audio_ms(&dir).map_or(started, |ms| (ms / 1000).max(started));
        write_meeting_json(&dir, &id, "Recovered recording", started, Some(ended), None);
        // The row's own title stays; only meeting.json says it was recovered.
        finish_folder(conn, &id, &dir, started, ended, true)?;
        n += 1;
    }
    Ok(n)
}

/// The daemon's one capture.
pub fn get() -> &'static Capture {
    static C: OnceLock<Capture> = OnceLock::new();
    C.get_or_init(Capture::new)
}

/// A thread that looks at the guards every 2 s and follows the machine's sleep and wake.
pub fn spawn(d: std::sync::Arc<Daemon>) {
    let n = recover(&d).unwrap_or(0);
    if n > 0 {
        eprintln!("almanacd: {n} recording(s) found unfinished and saved from the audio on disk");
        get().set_notice(format!("{n} unfinished recording(s) were saved"));
    }
    {
        let d = d.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(2));
            get().tick(&d);
        });
    }
    let mut events = d.events.subscribe();
    tokio::spawn(async move {
        use crate::state::SysEvent;
        loop {
            match events.recv().await {
                Ok(SysEvent::Sleeping) => get().sleeping(),
                Ok(SysEvent::Woke) => {
                    let d = d.clone();
                    let _ = tokio::task::spawn_blocking(move || get().woke(&d)).await;
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use almanac_core::config::Config;
    use almanac_core::paths::Paths;
    use std::os::unix::fs::PermissionsExt;

    struct Env {
        root: PathBuf,
        d: Daemon,
        tools: Tools,
    }

    fn script(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A daemon on a private folder, with a fake PipeWire whose recorder writes a tone (or silence, or nothing).
    fn env(name: &str, mode: &str) -> Env {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("almanacd-cap-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::under(&root);
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        let conn = almanac_core::db::open(&paths.db_file()).unwrap();
        let d = Daemon::new(
            paths,
            Config::default(),
            almanac_core::day::DayClock::new(
                chrono_tz::Asia::Kolkata,
                chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
            conn,
        );
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let mut tone = Vec::new();
        for i in 0..16_000 {
            let v = if mode == "tone" {
                (8000.0 * (f64::from(i) * 440.0 * std::f64::consts::TAU / 16_000.0).sin()) as i16
            } else {
                0
            };
            tone.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(bin.join("tone.raw"), tone).unwrap();
        let rec = if mode == "none" {
            "exec sleep 60\n".to_string()
        } else {
            format!(
                "while true; do cat {}; sleep 1; done\n",
                bin.join("tone.raw").display()
            )
        };
        script(&bin.join("pw-record"), &rec);
        script(&bin.join("pactl"), "echo default\n");
        Env {
            root,
            d,
            tools: Tools {
                pw_record: bin.join("pw-record"),
                pactl: bin.join("pactl"),
            },
        }
    }

    fn row(d: &Daemon, id: &str) -> (String, Option<i64>) {
        let c = open(d).unwrap();
        c.query_row(
            "SELECT state, ended_at FROM meetings WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    #[test]
    fn a_recording_runs_reports_levels_and_stops_into_the_transcription_queue() {
        let e = env("run", "tone");
        let cap = Capture::with_tools(e.tools.clone());
        let started = cap.start(&e.d, Some("Weekly sync"), false).unwrap();
        let id = started["id"].as_str().unwrap().to_string();
        assert!(cap.recording());
        assert!(cap
            .start(&e.d, None, false)
            .unwrap_err()
            .contains("already recording"));
        assert_eq!(row(&e.d, &id).0, "recording");
        let st = cap.status();
        assert_eq!(st["recording"]["name"], "Weekly sync");
        assert!(
            st["recording"]["me"].as_f64().unwrap() > 0.2
                && st["recording"]["them"].as_f64().unwrap() > 0.2,
            "{st}"
        );
        std::thread::sleep(Duration::from_millis(1500));
        assert!(cap.mark().unwrap()["marked_ms"].as_i64().unwrap() >= 0);
        // A recording this short is a blip: it is not kept.
        let r = cap.stop(&e.d, false, None).unwrap();
        assert_eq!(r["id"], id);
        assert!(!cap.recording());
        assert_eq!(row(&e.d, &id).0, "discarded", "under 45 s is not a meeting");
        assert!(cap.stop(&e.d, false, None).is_err());
        let _ = std::fs::remove_dir_all(&e.root);
    }

    #[test]
    fn a_long_enough_recording_is_queued_for_transcription_with_its_folder_complete() {
        let e = env("queue", "tone");
        let cap = Capture::with_tools(e.tools.clone());
        let id = cap.start(&e.d, None, true).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        // Pretend it began a minute ago.
        open(&e.d)
            .unwrap()
            .execute(
                "UPDATE meetings SET started_at = started_at - 120 WHERE id=?1",
                [&id],
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(1200));
        let started: i64 = open(&e.d)
            .unwrap()
            .query_row("SELECT started_at FROM meetings WHERE id=?1", [&id], |r| {
                r.get(0)
            })
            .unwrap();
        // finish_folder takes the times from the active recording; shift it the same way.
        cap.st().active.as_mut().unwrap().started_at = started;
        cap.stop(&e.d, false, Some("Recording stopped: the call ended"))
            .unwrap();
        assert_eq!(row(&e.d, &id).0, "queued");
        let jobs = almanac_core::jobs::list(&open(&e.d).unwrap(), &["queued"], 10).unwrap();
        assert!(jobs.iter().any(|j| j.key == format!("transcribe:{id}")));
        let dir = crate::meetings::meetings_dir(&e.d).join(&id);
        let m: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("meeting.json")).unwrap())
                .unwrap();
        assert!(
            m["stopped_at"].as_i64().is_some() && m["segments"]["them"].as_u64().unwrap() >= 1,
            "{m}"
        );
        assert_eq!(
            cap.status()["notice"]["text"],
            "Recording stopped: the call ended"
        );
        let _ = std::fs::remove_dir_all(&e.root);
    }

    #[test]
    fn no_audio_means_no_recording_and_nothing_left_behind() {
        let e = env("noaudio", "none");
        let cap = Capture::with_tools(e.tools.clone());
        let err = cap.start(&e.d, None, false).unwrap_err();
        assert!(err.contains("no audio"), "{err}");
        assert!(!cap.recording());
        let n: i64 = open(&e.d)
            .unwrap()
            .query_row("SELECT count(*) FROM meetings", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        assert_eq!(
            std::fs::read_dir(crate::meetings::meetings_dir(&e.d))
                .unwrap()
                .count(),
            0
        );
        let _ = std::fs::remove_dir_all(&e.root);
    }

    #[test]
    fn discarding_removes_the_folder_and_the_row() {
        let e = env("discard", "tone");
        let cap = Capture::with_tools(e.tools.clone());
        let id = cap.start(&e.d, None, false).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        cap.stop(&e.d, true, None).unwrap();
        assert!(!crate::meetings::meetings_dir(&e.d).join(&id).exists());
        let n: i64 = open(&e.d)
            .unwrap()
            .query_row("SELECT count(*) FROM meetings", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        let _ = std::fs::remove_dir_all(&e.root);
    }

    #[test]
    fn a_short_sleep_continues_the_meeting_and_a_long_one_ends_it() {
        let e = env("sleep", "tone");
        let cap = Capture::with_tools(e.tools.clone());
        let id = cap.start(&e.d, None, false).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        cap.sleeping();
        assert_eq!(cap.status()["recording"]["paused"], true);
        cap.woke(&e.d);
        assert!(
            cap.recording() && cap.status()["recording"]["paused"] == false,
            "a short sleep continues"
        );
        cap.sleeping();
        cap.st().active.as_mut().unwrap().paused_at = Some(now() - 16 * 60);
        cap.woke(&e.d);
        assert!(!cap.recording(), "a sleep over 15 minutes ends it");
        assert_eq!(
            cap.status()["notice"]["text"],
            "Recording stopped when the laptop slept"
        );
        assert_ne!(row(&e.d, &id).0, "recording");
        let _ = std::fs::remove_dir_all(&e.root);
    }

    #[test]
    fn silence_stops_the_recording_and_the_stop_can_be_undone() {
        let e = env("silence", "silent");
        let mut cap = Capture::with_tools(e.tools.clone());
        cap.silence_secs = 2;
        let id = cap.start(&e.d, None, true).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        std::thread::sleep(Duration::from_millis(2600));
        cap.tick(&e.d);
        assert!(!cap.recording(), "both tracks were silent");
        assert_eq!(
            row(&e.d, &id).0,
            "stopping",
            "it waits out the undo window before it is queued"
        );
        assert!(cap.status()["notice"]["text"]
            .as_str()
            .unwrap()
            .starts_with("Stopped: silence since"));
        assert_eq!(cap.status()["undo"]["id"], id);
        cap.resume_last(&e.d).unwrap();
        assert!(cap.recording());
        assert_eq!(row(&e.d, &id).0, "recording");
        assert!(cap.status()["undo"].is_null());
        // Stopped again and left alone past the window: it is saved.
        std::thread::sleep(Duration::from_millis(2600));
        cap.tick(&e.d);
        assert!(!cap.recording());
        cap.st().pending.as_mut().unwrap().at -= UNDO_SECS + 1;
        cap.tick(&e.d);
        assert_ne!(row(&e.d, &id).0, "stopping");
        assert!(cap.resume_last(&e.d).is_err(), "too late");
        let _ = std::fs::remove_dir_all(&e.root);
    }

    #[test]
    fn a_killed_daemon_leaves_a_recording_that_the_next_start_saves_from_the_audio() {
        let e = env("recover", "tone");
        let dir = crate::meetings::meetings_dir(&e.d).join("20261124-100000");
        std::fs::create_dir_all(dir.join("them")).unwrap();
        std::fs::create_dir_all(dir.join("me")).unwrap();
        let started = almanac_audio::wav::parse_name("20261124-100000.wav").unwrap() / 1000;
        for (i, track) in ["them", "me"].iter().enumerate() {
            for k in 0..4 {
                let at = started + k * 30;
                let t = chrono::DateTime::from_timestamp(at, 0)
                    .unwrap()
                    .with_timezone(&chrono::Local);
                let spec = hound::WavSpec {
                    channels: 1,
                    sample_rate: 16_000,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                };
                let mut w = hound::WavWriter::create(
                    dir.join(track)
                        .join(format!("{}.wav", t.format("%Y%m%d-%H%M%S"))),
                    spec,
                )
                .unwrap();
                for s in 0..16_000 * 30 {
                    w.write_sample((s % 100) as i16 * (i as i16 + 1)).unwrap();
                }
                w.finalize().unwrap();
            }
        }
        let c = open(&e.d).unwrap();
        c.execute(
            "INSERT INTO meetings(id, title, started_at, state, audio_dir) VALUES('20261124-100000','Call 10:00',?1,'recording',?2)",
            params![started, dir.display().to_string()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO meetings(id, title, started_at, state, audio_dir) VALUES('empty','Call',?1,'recording',?2)",
            params![started, e.root.join("nothing").display().to_string()],
        )
        .unwrap();
        assert_eq!(recover(&e.d).unwrap(), 2);
        let (state, ended) = row(&e.d, "20261124-100000");
        assert_eq!(state, "queued");
        assert!(
            ended.unwrap() >= started + 100,
            "the end is where the audio ends: {ended:?}"
        );
        assert_eq!(row(&e.d, "empty").0, "discarded");
        assert_eq!(recover(&e.d).unwrap(), 0, "nothing to do the second time");
        let _ = std::fs::remove_dir_all(&e.root);
    }

    #[test]
    fn a_calendar_event_running_now_names_the_meeting() {
        let e = env("calendar", "tone");
        let c = open(&e.d).unwrap();
        let t = now();
        c.execute(
            "INSERT INTO calendar_events(id, title, start_at, end_at, attendees, updated_at) VALUES('ev1','Sprint planning',?1,?2,?3,1)",
            params![t - 120, t + 1700, r#"[{"name":"Sasha Kane","self":false},{"name":"Me","self":true}]"#],
        )
        .unwrap();
        let cap = Capture::with_tools(e.tools.clone());
        let id = cap.start(&e.d, None, true).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (title, ev): (String, Option<String>) = c
            .query_row(
                "SELECT title, calendar_event_id FROM meetings WHERE id=?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (title.as_str(), ev.as_deref()),
            ("Sprint planning", Some("ev1"))
        );
        cap.stop(&e.d, true, None).unwrap();
        // A title the person gave wins over the calendar.
        let id = cap.start(&e.d, Some("Mine"), false).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let title: String = c
            .query_row("SELECT title FROM meetings WHERE id=?1", [&id], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(title, "Mine");
        cap.stop(&e.d, true, None).unwrap();
        let _ = std::fs::remove_dir_all(&e.root);
    }
}
