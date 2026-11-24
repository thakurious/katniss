//! Calls found by themselves (PLAN A9.3, A6.3). Every few seconds `pw-dump` is read for a running microphone
//! stream of a calling app; `almanac_audio::detect::Detector` decides when that means "start recording" and
//! "stop recording". Recording itself is still the bar script (D18, D20): this starts and stops it, and the
//! meeting appears in Almanac when the script finishes the folder.
//!
//! `meetings.auto_detect`: `auto` records by itself, `ask` and `auto-calendar` only say a call looks to be on
//! (the Island notice), `off` never looks. A recording the person started themselves is never stopped for them.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use almanac_audio::detect::{calling_apps, Action, Detector};
use serde_json::{json, Value};

use crate::state::{now, Daemon};

const LOOK_EVERY: Duration = Duration::from_secs(4);

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Live {
    /// The calling app seen on the last look.
    pub app: Option<String>,
    pub in_call: bool,
    /// The recording running now was started by Almanac.
    pub auto_started: bool,
    /// A call looks to be on and nothing is recording (`ask` mode).
    pub announced: bool,
    pub error: Option<String>,
}

fn live_cell() -> &'static Mutex<Live> {
    static L: OnceLock<Mutex<Live>> = OnceLock::new();
    L.get_or_init(Mutex::default)
}

pub trait Recorder {
    fn recording(&self) -> bool;
    fn start(&mut self) -> Result<(), String>;
    fn stop(&mut self) -> Result<(), String>;
}

/// One look: what the detector decides and what is done about it.
pub fn step(
    det: &mut Detector,
    t: i64,
    mode: &str,
    apps: &[String],
    rec: &mut dyn Recorder,
    live: &mut Live,
) {
    let recording = rec.recording();
    live.app = apps.first().cloned();
    match det.tick(t, !apps.is_empty(), recording) {
        Action::Start if mode == "auto" => match rec.start() {
            Ok(()) => {
                live.auto_started = true;
                live.error = None;
            }
            Err(e) => {
                det.start_failed(t);
                live.error = Some(e);
            }
        },
        Action::Start => {
            det.disown();
            live.announced = true;
        }
        Action::Stop => {
            if let Err(e) = rec.stop() {
                live.error = Some(e);
            }
        }
        Action::None => {}
    }
    live.in_call = det.in_call();
    if !live.in_call {
        live.auto_started = false;
        live.announced = false;
    }
    if rec.recording() {
        live.announced = false;
    }
}

/// The bar script's recorder (`almanac-rec`).
pub struct Script {
    pub bin: PathBuf,
    pub run: PathBuf,
}

impl Script {
    pub fn new(home: &Path) -> Self {
        let run = std::env::var_os("ALMANAC_RUN")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into()))
                    .join("almanac/rec")
            });
        let local = home.join(".local/bin/almanac-rec");
        Self {
            bin: if local.exists() {
                local
            } else {
                PathBuf::from("almanac-rec")
            },
            run,
        }
    }

    /// The running recording's folder, as the script tells it: its supervisor is alive.
    fn current(&self) -> Option<PathBuf> {
        let pid = std::fs::read_to_string(self.run.join("supervisor.pid")).ok()?;
        let cmd = std::fs::read(format!("/proc/{}/cmdline", pid.trim())).ok()?;
        if !String::from_utf8_lossy(&cmd).contains("almanac-rec") {
            return None;
        }
        Some(PathBuf::from(
            std::fs::read_to_string(self.run.join("current"))
                .ok()?
                .trim(),
        ))
    }

    /// `(name, started_at)` of the running recording.
    pub fn info(&self) -> Option<(String, i64)> {
        let dir = self.current()?;
        let m: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("meeting.json")).ok()?).ok()?;
        Some((
            m["name"].as_str().unwrap_or("Call").to_string(),
            m["started_at"].as_i64()?,
        ))
    }

    fn run_cmd(&self, arg: &str) -> Result<(), String> {
        let out = Command::new(&self.bin)
            .arg(arg)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("{}: {e}", self.bin.display()))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "almanac-rec {arg}: {}",
                String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .last()
                    .unwrap_or("failed")
            ))
        }
    }
}

impl Recorder for Script {
    fn recording(&self) -> bool {
        self.current().is_some()
    }
    fn start(&mut self) -> Result<(), String> {
        self.run_cmd("start")
    }
    fn stop(&mut self) -> Result<(), String> {
        self.run_cmd("stop")
    }
}

fn look(apps: &[String]) -> Result<Vec<String>, String> {
    let out = Command::new("pw-dump")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("pw-dump: {e}"))?;
    calling_apps(&String::from_utf8_lossy(&out.stdout), apps)
}

pub fn spawn(d: Arc<Daemon>) {
    let mode = d.config.meetings.auto_detect.clone();
    if mode == "off" {
        return;
    }
    std::thread::spawn(move || {
        let mut det = Detector::default();
        let mut rec = Script::new(&d.paths.home);
        let mut warned = false;
        loop {
            std::thread::sleep(LOOK_EVERY);
            if d.sys().sleeping {
                continue;
            }
            let apps = match look(&d.config.meetings.detect_apps) {
                Ok(a) => a,
                Err(e) => {
                    if !warned {
                        eprintln!("almanacd: call detection can't look: {e}");
                        warned = true;
                    }
                    std::thread::sleep(Duration::from_secs(60));
                    continue;
                }
            };
            let mut live = live_cell().lock().unwrap_or_else(|e| e.into_inner());
            let before = (live.in_call, live.auto_started);
            step(&mut det, now(), &mode, &apps, &mut rec, &mut live);
            if (live.in_call, live.auto_started) != before {
                eprintln!(
                    "almanacd: call detection: in_call={} app={:?} auto_started={}{}",
                    live.in_call,
                    live.app,
                    live.auto_started,
                    live.error
                        .as_ref()
                        .map_or(String::new(), |e| format!(" error={e}"))
                );
            }
        }
    });
}

/// `meeting_live`: what the Island shows (a recording in progress, or a call that looks to be on).
pub fn live(d: &Daemon) -> Value {
    let l = live_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let rec = Script::new(&d.paths.home).info();
    json!({"mode": d.config.meetings.auto_detect, "app": l.app, "in_call": l.in_call,
           "auto_started": l.auto_started, "announced": l.announced, "error": l.error,
           "recording": rec.as_ref().map(|(name, started)| json!({"name": name, "started_at": started}))})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        on: bool,
        starts: usize,
        stops: usize,
        fail: bool,
    }

    impl Recorder for Fake {
        fn recording(&self) -> bool {
            self.on
        }
        fn start(&mut self) -> Result<(), String> {
            if self.fail {
                return Err("no space".into());
            }
            self.on = true;
            self.starts += 1;
            Ok(())
        }
        fn stop(&mut self) -> Result<(), String> {
            self.on = false;
            self.stops += 1;
            Ok(())
        }
    }

    fn meet() -> Vec<String> {
        vec!["chrome".into()]
    }

    #[test]
    fn auto_mode_records_a_call_and_stops_after_it() {
        let (mut det, mut rec, mut live) = (Detector::default(), Fake::default(), Live::default());
        for t in [0, 4, 8] {
            step(&mut det, t, "auto", &meet(), &mut rec, &mut live);
        }
        assert_eq!(
            (rec.starts, rec.on, live.auto_started, live.in_call),
            (1, true, true, true)
        );
        assert_eq!(live.app.as_deref(), Some("chrome"));
        for t in (12..=130).step_by(4) {
            step(&mut det, t, "auto", &[], &mut rec, &mut live);
        }
        assert_eq!(rec.stops, 0, "the call may only be paused");
        step(&mut det, 140, "auto", &[], &mut rec, &mut live);
        assert_eq!(
            (rec.stops, rec.on, live.auto_started, live.in_call),
            (1, false, false, false)
        );
    }

    #[test]
    fn ask_mode_only_announces_and_never_stops_a_recording_it_did_not_start() {
        let (mut det, mut rec, mut live) = (Detector::default(), Fake::default(), Live::default());
        for t in [0, 4, 8] {
            step(&mut det, t, "ask", &meet(), &mut rec, &mut live);
        }
        assert_eq!((rec.starts, live.announced), (0, true));
        rec.on = true; // the person pressed record in the bar
        step(&mut det, 12, "ask", &meet(), &mut rec, &mut live);
        assert!(!live.announced);
        for t in [20, 200, 400] {
            step(&mut det, t, "ask", &[], &mut rec, &mut live);
        }
        assert_eq!(rec.stops, 0);
    }

    #[test]
    fn a_failing_start_is_reported_and_retried_later() {
        let (mut det, mut rec, mut live) = (
            Detector::default(),
            Fake {
                fail: true,
                ..Fake::default()
            },
            Live::default(),
        );
        for t in [0, 4, 8] {
            step(&mut det, t, "auto", &meet(), &mut rec, &mut live);
        }
        assert_eq!(live.error.as_deref(), Some("no space"));
        assert!(!live.in_call);
        rec.fail = false;
        step(&mut det, 40, "auto", &meet(), &mut rec, &mut live);
        assert_eq!(rec.starts, 0, "a minute's cooldown");
        step(&mut det, 70, "auto", &meet(), &mut rec, &mut live);
        assert_eq!((rec.starts, live.error), (1, None));
    }
}
