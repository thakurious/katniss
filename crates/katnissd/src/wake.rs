//! Her name starts listening (PLAN A17.9, D36): with `assistant.wake_word` on, the default mic is piped into
//! `katniss-wake` (sherpa-onnx's open-vocabulary keyword spotter, D21's library, one CPU thread; "Katniss" and "hey
//! Katniss"). The audio lives only in the spotter's stream and is never written or sent. Hearing her name does what the
//! talk key does (`listen_start`), and the request ends by itself when the person stops speaking; a trigger with no
//! speech after it closes after 4 s with no model call. The voice check (A17.11 part 2) judges what follows.
//!
//! Never on by default: an always-open mic is the person's switch. Off while a call is recorded (the meeting's words
//! must not trigger it), on the lock screen, while the laptop sleeps, on battery when `assistant.wake_ac_only`, and
//! while she is speaking (her own voice saying her name).
//!
//! Measured on 8.52 h of the person's recorded calls, both tracks (`scripts/a17-wake-check.py`): no false trigger
//! (gate ≤ 1 per 8 hours) at 1.66 % of one core (gate ≤ 3 %). Misses on the person's own voice (gate ≥ 45 of 50) need
//! their recordings.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::state::Daemon;

struct Listener {
    mic: Child,
    spotter: Child,
}

static LISTENER: LazyLock<Mutex<Option<Listener>>> = LazyLock::new(|| Mutex::new(None));
static WHY: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new("off".into()));

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The spotter and its model: `<data>/kws/` (`native/wake.sh`), or `KATNISS_WAKE_BIN` / `KATNISS_WAKE_MODEL` (tests).
fn paths(d: &Daemon) -> (PathBuf, PathBuf) {
    let dir = d.paths.data_dir.join("kws");
    let bin = std::env::var_os("KATNISS_WAKE_BIN")
        .map_or_else(|| dir.join("katniss-wake"), PathBuf::from);
    let model =
        std::env::var_os("KATNISS_WAKE_MODEL").map_or_else(|| dir.join("model"), PathBuf::from);
    (bin, model)
}

/// Why it may not listen now (`None`: it may).
fn why_not(d: &Daemon) -> Option<&'static str> {
    let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
    if !cfg.assistant.wake_word {
        return Some("off");
    }
    if crate::capture::get().recording() {
        return Some("a call is being recorded");
    }
    let sys = d.sys.lock().map(|s| s.clone()).unwrap_or_default();
    if sys.locked == Some(true) {
        return Some("the screen is locked");
    }
    if sys.sleeping {
        return Some("the laptop is going to sleep");
    }
    if cfg.assistant.wake_ac_only && sys.on_battery == Some(true) {
        return Some("on battery (only on AC power, as set)");
    }
    if !paths(d).0.exists() {
        return Some("not installed (native/wake.sh)");
    }
    None
}

fn stop_listening() {
    if let Some(mut l) = lock(&LISTENER).take() {
        let _ = l.mic.kill();
        let _ = l.spotter.kill();
        let _ = l.mic.wait();
        let _ = l.spotter.wait();
    }
}

fn start_listening(d: &Arc<Daemon>) -> Result<(), String> {
    let (bin, model) = paths(d);
    let mut mic = match std::env::var_os("KATNISS_WAKE_MIC_FILE") {
        Some(f) => {
            let mut c = Command::new("sh");
            c.args(["-c", "cat \"$0\"; exec sleep 600"]).arg(f);
            c
        }
        None => {
            let mut c = Command::new("pw-record");
            c.args([
                "--raw",
                "--rate",
                "16000",
                "--channels",
                "1",
                "--format",
                "s16",
                "--latency",
                "100ms",
                "-",
            ]);
            c
        }
    }
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .spawn()
    .map_err(|e| format!("can't open the mic: {e}"))?;
    let audio = mic.stdout.take().ok_or("no mic stream")?;
    let mut spotter = Command::new(&bin)
        .arg(&model)
        .arg(model.join("katniss-keywords.txt"))
        .stdin(Stdio::from(audio))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            let _ = mic.kill();
            format!("can't start the spotter: {e}")
        })?;
    let out = spotter.stdout.take().ok_or("no spotter output")?;
    *lock(&LISTENER) = Some(Listener { mic, spotter });
    let d = d.clone();
    std::thread::Builder::new()
        .name("wake".into())
        .spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if line.starts_with("wake\t") {
                    heard_her_name(&d);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Her name was heard: as the talk key going down, ending by itself when the person stops speaking.
fn heard_her_name(d: &Arc<Daemon>) {
    // Not while she speaks (her own voice may say her name) or while the talk key is already held.
    if crate::levels::speaking() || crate::voice_ops::playing() || crate::ears::holding() {
        return;
    }
    let mut p = serde_json::Map::new();
    p.insert("auto".into(), json!(true));
    let _ = crate::ears::start(d, 0, &p);
}

/// Keeps the listener in step with the setting and the machine, every two seconds.
pub fn spawn(d: Arc<Daemon>) {
    std::thread::Builder::new()
        .name("wake-watch".into())
        .spawn(move || {
            let mut since = Instant::now();
            loop {
                let why = why_not(&d);
                let running = lock(&LISTENER)
                    .as_mut()
                    .is_some_and(|l| l.spotter.try_wait().ok().flatten().is_none());
                match (why, running) {
                    (Some(w), true) => {
                        stop_listening();
                        *lock(&WHY) = w.into();
                    }
                    (Some(w), false) => *lock(&WHY) = w.into(),
                    (None, false) if since.elapsed() > Duration::from_secs(2) => {
                        since = Instant::now();
                        match start_listening(&d) {
                            Ok(()) => *lock(&WHY) = String::new(),
                            Err(e) => {
                                eprintln!("katnissd: wake word: {e}");
                                *lock(&WHY) = "couldn't start".into();
                            }
                        }
                    }
                    _ => {}
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .expect("wake watch thread");
}

/// `wake_status`: whether she is listening for her name, and if not, why (for the bar widget and Settings).
pub fn status() -> Value {
    let listening = lock(&LISTENER).is_some();
    let why = lock(&WHY).clone();
    json!({"listening": listening, "why_not": if listening { Value::Null } else { json!(why) },
           "said": if listening { "I'm listening for my name.".to_string() } else { format!("I'm not listening for my name: {why}.") }})
}
