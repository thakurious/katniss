//! Calls found by themselves (PLAN A9.3, A6.3). Every few seconds `pw-dump` is read for a running microphone
//! stream of a calling app; `almanac_audio::detect::Detector` decides when that means "start recording" and
//! "stop recording". Recording itself is still the bar script (D18, D20): this starts and stops it, and the
//! meeting appears in Almanac when the script finishes the folder.
//!
//! `meetings.auto_detect`: `auto` records by itself, `ask` and `auto-calendar` only say a call looks to be on
//! (the Island notice), `off` never looks. A recording the person started themselves is never stopped for them.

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
    calendar_on: bool,
) {
    let recording = rec.recording();
    live.app = apps.first().cloned();
    match det.tick(t, !apps.is_empty(), recording) {
        // `auto-calendar` records only while a calendar event is on (PLAN A9.3: never without a match).
        Action::Start if mode == "auto" || (mode == "auto-calendar" && calendar_on) => {
            match rec.start() {
                Ok(()) => {
                    live.auto_started = true;
                    live.error = None;
                }
                Err(e) => {
                    det.start_failed(t);
                    live.error = Some(e);
                }
            }
        }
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

/// The daemon's own capture (`capture.rs`) as the detector's recorder.
pub struct Own(pub Arc<Daemon>);

impl Recorder for Own {
    fn recording(&self) -> bool {
        crate::capture::get().recording()
    }
    fn start(&mut self) -> Result<(), String> {
        crate::capture::get().start(&self.0, None, true).map(|_| ())
    }
    fn stop(&mut self) -> Result<(), String> {
        crate::capture::get()
            .stop(&self.0, false, Some("Recording stopped: the call ended"))
            .map(|_| ())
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
        let mut rec = Own(d.clone());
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
            let calendar_on = mode == "auto-calendar"
                && almanac_collect::calendar::matching(&d.db(), now())
                    .ok()
                    .flatten()
                    .is_some();
            let mut live = live_cell().lock().unwrap_or_else(|e| e.into_inner());
            let before = (live.in_call, live.auto_started);
            step(
                &mut det,
                now(),
                &mode,
                &apps,
                &mut rec,
                &mut live,
                calendar_on,
            );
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

/// The meeting being worked on (transcribing, cleaning, writing notes), refreshed at most once a second.
fn processing(d: &Daemon) -> Value {
    static CACHE: Mutex<(i64, Value)> = Mutex::new((0, Value::Null));
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let t = now();
    if t - c.0 >= 1 {
        c.0 = t;
        c.1 = d
            .db()
            .query_row(
                "SELECT id, COALESCE(title,''), state, progress FROM meetings
                 WHERE state IN ('queued','transcribing','cleaning','summarizing') ORDER BY started_at LIMIT 1",
                [],
                |r| {
                    Ok(json!({"id": r.get::<_, String>(0)?, "title": r.get::<_, String>(1)?,
                              "state": r.get::<_, String>(2)?, "progress": r.get::<_, Option<f64>>(3)?}))
                },
            )
            .unwrap_or(Value::Null);
    }
    c.1.clone()
}

/// `meeting_live`: what the Island and the widget show: the recording (levels, elapsed), an undo window, a
/// notice, and the detector's view of a call.
pub fn live(d: &Daemon) -> Value {
    let l = live_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let mut v = crate::capture::get().status();
    v["processing"] = processing(d);
    v["mode"] = json!(d.config.meetings.auto_detect);
    v["app"] = json!(l.app);
    v["in_call"] = json!(l.in_call);
    v["auto_started"] = json!(l.auto_started);
    v["announced"] = json!(l.announced);
    v["error"] = json!(l.error);
    v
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
            step(&mut det, t, "auto", &meet(), &mut rec, &mut live, false);
        }
        assert_eq!(
            (rec.starts, rec.on, live.auto_started, live.in_call),
            (1, true, true, true)
        );
        assert_eq!(live.app.as_deref(), Some("chrome"));
        for t in (12..=130).step_by(4) {
            step(&mut det, t, "auto", &[], &mut rec, &mut live, false);
        }
        assert_eq!(rec.stops, 0, "the call may only be paused");
        step(&mut det, 140, "auto", &[], &mut rec, &mut live, false);
        assert_eq!(
            (rec.stops, rec.on, live.auto_started, live.in_call),
            (1, false, false, false)
        );
    }

    #[test]
    fn ask_mode_only_announces_and_never_stops_a_recording_it_did_not_start() {
        let (mut det, mut rec, mut live) = (Detector::default(), Fake::default(), Live::default());
        for t in [0, 4, 8] {
            step(&mut det, t, "ask", &meet(), &mut rec, &mut live, false);
        }
        assert_eq!((rec.starts, live.announced), (0, true));
        rec.on = true; // the person pressed record in the bar
        step(&mut det, 12, "ask", &meet(), &mut rec, &mut live, false);
        assert!(!live.announced);
        for t in [20, 200, 400] {
            step(&mut det, t, "ask", &[], &mut rec, &mut live, false);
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
            step(&mut det, t, "auto", &meet(), &mut rec, &mut live, false);
        }
        assert_eq!(live.error.as_deref(), Some("no space"));
        assert!(!live.in_call);
        rec.fail = false;
        step(&mut det, 40, "auto", &meet(), &mut rec, &mut live, false);
        assert_eq!(rec.starts, 0, "a minute's cooldown");
        step(&mut det, 70, "auto", &meet(), &mut rec, &mut live, false);
        assert_eq!((rec.starts, live.error), (1, None));
    }

    #[test]
    fn auto_calendar_records_only_while_an_event_is_on() {
        let (mut det, mut rec, mut live) = (Detector::default(), Fake::default(), Live::default());
        for t in [0, 4, 8] {
            step(
                &mut det,
                t,
                "auto-calendar",
                &meet(),
                &mut rec,
                &mut live,
                false,
            );
        }
        assert_eq!(
            (rec.starts, live.announced),
            (0, true),
            "no event: only announced"
        );
        let (mut det, mut rec, mut live) = (Detector::default(), Fake::default(), Live::default());
        for t in [0, 4, 8] {
            step(
                &mut det,
                t,
                "auto-calendar",
                &meet(),
                &mut rec,
                &mut live,
                true,
            );
        }
        assert_eq!((rec.starts, live.auto_started), (1, true));
    }
}
