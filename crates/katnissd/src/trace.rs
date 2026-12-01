//! Her trace: a timeline of every voice turn, for finding what made her stutter, stall or redraw (asked for by the
//! human after "the voice keeps pausing for a split second and the text reveal restarts"). One JSON line per event in
//! `~/.cache/katniss/trace/<day>.jsonl` (local only, kept 3 days): the talk key, the ears, every engine event, each
//! spoken line (queued, first audio, every chunk of the voice with how far ahead of the player it was, starvation, the
//! speed it was made at), what else was using the GPU when a line started, background renders, and the Island's
//! states. The panel's side (shape changes, the word reveal) is logged by `VoiceIsland.qml` to the shell's journal
//! as `katniss-face …` lines; `katniss voice trace` merges both into one timeline with a diagnosis.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

struct Trace {
    dir: Option<PathBuf>,
    /// The turn being traced: its conversation, number and when its key went down (`t` is measured from there).
    conv: i64,
    turn: i64,
    t0: Instant,
}

static TRACE: LazyLock<Mutex<Trace>> = LazyLock::new(|| {
    Mutex::new(Trace {
        dir: None,
        conv: 0,
        turn: 0,
        t0: Instant::now(),
    })
});

fn lock() -> std::sync::MutexGuard<'static, Trace> {
    TRACE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn wall_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Where the trace goes; files older than three days are removed.
pub fn init(cache_dir: &std::path::Path) {
    let dir = cache_dir.join("trace");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let cut = SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if f.metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|m| m < cut)
        {
            let _ = std::fs::remove_file(f.path());
        }
    }
    lock().dir = Some(dir);
}

/// A new turn starts (the key went down, her name was heard, or a typed request): `t` restarts at 0.
pub fn turn(conv: i64, turn: i64) {
    let mut t = lock();
    t.conv = conv;
    t.turn = turn;
    t.t0 = Instant::now();
}

/// The turn the trace is following.
pub fn current() -> (i64, i64) {
    let t = lock();
    (t.conv, t.turn)
}

/// One event: `src` is who saw it (ears, engine, voice, gpu, clips, face), `kind` what happened.
pub fn ev(src: &str, kind: &str, fields: Value) {
    let t = lock();
    let Some(dir) = t.dir.clone() else { return };
    let mut v = json!({"wall": wall_ms(), "t": t.t0.elapsed().as_millis() as i64, "conv": t.conv, "turn": t.turn,
                       "src": src, "kind": kind});
    if let Value::Object(o) = fields {
        for (k, x) in o {
            v[k] = x;
        }
    }
    drop(t);
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{day}.jsonl")))
    {
        // One write a line: `writeln!` writes its pieces separately, and events from two threads interleaved into
        // garbled lines (seen 2026-12-01).
        let _ = f.write_all(format!("{v}\n").as_bytes());
    }
}

/// Whether the laptop is on mains power.
pub fn on_ac() -> bool {
    std::fs::read_dir("/sys/class/power_supply")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            std::fs::read_to_string(e.path().join("type")).is_ok_and(|t| t.trim() == "Mains")
        })
        .any(|e| std::fs::read_to_string(e.path().join("online")).is_ok_and(|o| o.trim() == "1"))
}

/// What else is using the GPU or the CPU's voice time right now: the helpers that are running and how busy each was
/// over the last moment, the power state. Read when a line starts, so a slow line can be told from a busy machine.
pub fn machine() -> Value {
    let names = [
        "katniss-tts",
        "katniss-chatter",
        "katniss-hear",
        "katniss-worker",
        "katniss-say",
        "whisper-cli",
        "katniss-wake",
        "katniss-voiceprint",
        "katniss-diarize",
        "quickshell",
    ];
    let ticks = |pid: &str| -> Option<u64> {
        let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let after = s.rsplit_once(')')?.1;
        let f: Vec<&str> = after.split_whitespace().collect();
        Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
    };
    let mut procs: Vec<(String, String, u64)> = Vec::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = e.file_name().to_string_lossy().to_string();
        if !pid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        let comm = comm.trim();
        if names
            .iter()
            .any(|n| comm.starts_with(&n[..n.len().min(15)]))
        {
            if let Some(t) = ticks(&pid) {
                procs.push((pid, comm.to_string(), t));
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let busy: Vec<Value> = procs
        .iter()
        .map(|(pid, comm, t)| {
            let now = ticks(pid).unwrap_or(*t);
            // clock ticks are 100 a second: % of one core over the 200 ms
            json!({"name": comm, "cpu": (now.saturating_sub(*t)) as f64 / 0.2})
        })
        .collect();
    let profile =
        std::fs::read_to_string("/sys/firmware/acpi/platform_profile").unwrap_or_default();
    let battery =
        std::fs::read_to_string("/sys/class/power_supply/BAT1/capacity").unwrap_or_default();
    json!({"helpers": busy, "profile": profile.trim(), "on_ac": on_ac(), "battery": battery.trim()})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_go_to_the_days_file_with_the_turn_and_its_clock() {
        let dir = std::env::temp_dir().join(format!("katniss-trace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        init(&dir);
        turn(7, 2);
        ev("ears", "key_down", json!({"auto": false}));
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        let text = std::fs::read_to_string(dir.join("trace").join(format!("{day}.jsonl"))).unwrap();
        let v: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        assert_eq!(
            (
                v["conv"].as_i64(),
                v["turn"].as_i64(),
                v["src"].as_str(),
                v["kind"].as_str()
            ),
            (Some(7), Some(2), Some("ears"), Some("key_down"))
        );
        assert!(v["t"].as_i64().unwrap() < 1000);
        assert!(machine()["helpers"].is_array());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
