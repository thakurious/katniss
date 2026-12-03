//! Her name starts listening (PLAN A17.9, D36, changed by D78): with `assistant.wake_word` on, the default mic is read
//! here, short phrases are found by loudness, and her ears (the same ones that hear a request) read the start of each. If
//! a phrase begins with her name ("Katniss", "hey Katniss", and as a person really says it: "Kadnes", "Cadness"), the open
//! mic is handed to [`crate::ears`] with the phrase so far, so nothing is lost: "Katniss, start a timer" in one breath is
//! a request, and "Katniss" alone starts listening and the request ends when the person stops speaking (a name with no
//! speech after it closes after 4 s with no model call). The audio lives in memory only, goes to the local ears only, and
//! is dropped when it is not her name. The voice check (A17.11 part 2) judges what follows.
//!
//! D36's keyword spotter (a 3.3 MB model) never fired on the person's voice: it heard "Kadnes" (0 of 7 at any threshold).
//!
//! Never on by default: an always-open mic is the person's switch. Off while a call is recorded (the meeting's words
//! must not trigger it), on the lock screen, while the laptop sleeps, on battery when `assistant.wake_ac_only`, while
//! she is speaking (her own voice saying her name) and while the talk key holds the mic.

use std::collections::VecDeque;
use std::io::Read;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::ears::{Handover, RATE};
use crate::state::Daemon;

struct Listener {
    mic: Child,
}

static LISTENER: LazyLock<Mutex<Option<Listener>>> = LazyLock::new(|| Mutex::new(None));
static WHY: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new("off".into()));
/// While this is in the future, the next speech is a request without her name (the follow-up window, D79).
static FOLLOW: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));
/// When the last spoken request was made, by the key or her name: a window opens only after an answer to one.
static LAST_VOICE: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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
    if crate::ears::holding() {
        return Some("the mic is in use for a request");
    }
    if !crate::ears::can_hear_her_name(d) {
        return Some("it needs the Parakeet ears (assistant.ears)");
    }
    None
}

fn stop_listening() {
    if let Some(mut l) = lock(&LISTENER).take() {
        let _ = l.mic.kill();
        let _ = l.mic.wait();
    }
}

fn start_listening(d: &Arc<Daemon>) -> Result<(), String> {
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
                "30ms",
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
    let out = mic.stdout.take().ok_or("no mic stream")?;
    *lock(&LISTENER) = Some(Listener { mic });
    let d = d.clone();
    std::thread::Builder::new()
        .name("wake".into())
        .spawn(move || listen(&d, out))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 33 ms of audio.
const BLOCK: usize = RATE as usize / 30;
/// The mic is probed this often (15 blocks, half a second) ...
const TICK: u32 = 15;
/// ... on its last four seconds, by the speech detector alone.
const WINDOW: usize = RATE as usize * 4;
/// A phrase is over when the detector has had this long of quiet after it, in samples.
const QUIET_AFTER: usize = RATE as usize / 4;
/// A phrase still going is read for her name once it is this long (samples), from its start.
const READ_AT: usize = RATE as usize * 18 / 10;
/// The start of a word is quiet: this much goes in before the detector's start.
const LEAD: usize = RATE as usize / 4;
/// Nothing older than this is kept.
const RING: usize = RATE as usize * 8;

/// Reads the mic until it is handed to a request or stops. The room's noise is about as loud as speech here (measured on
/// this laptop: the median block of speech 0.38, of the room 0.32), so the loudness of the mic says nothing; the speech
/// detector (Silero, in her ears' helper) finds the phrases, and her ears read only those.
fn listen(d: &Arc<Daemon>, mut out: ChildStdout) {
    let mut block = vec![0u8; BLOCK * 2];
    // The last RING samples, and the stream position (in samples) of the first of them.
    let mut ring: VecDeque<i16> = VecDeque::new();
    let mut base: u64 = 0;
    let mut blocks = 0u32;
    // Phrases that start before this position were read already (or are the rest of one that was).
    let mut seen_until: u64 = 0;
    // The follow-up window this reader last saw open (so its start is only noted once).
    let mut window_seen: Option<Instant> = None;
    loop {
        if out.read_exact(&mut block).is_err() {
            return;
        }
        ring.extend(
            block
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes(*c)),
        );
        while ring.len() > RING {
            ring.pop_front();
            base += 1;
        }
        // Not while she speaks (her own voice may say her name) or while the talk key has the mic.
        if crate::levels::speaking() || crate::voice_ops::playing() || crate::ears::holding() {
            seen_until = base + ring.len() as u64;
            blocks = 0;
            continue;
        }
        blocks += 1;
        if blocks < TICK {
            continue;
        }
        blocks = 0;
        let end = base + ring.len() as u64;
        // The follow-up window: speech in it is a request, without her name. Her own voice's tail is let go.
        let follow = lock(&FOLLOW).filter(|t| Instant::now() < *t);
        if follow.is_some() && window_seen != follow {
            window_seen = follow;
            seen_until = seen_until.max(end + RATE as u64 * 4 / 10);
        }
        let from = end.saturating_sub(WINDOW as u64).max(base);
        let window: Vec<i16> = ring.iter().skip((from - base) as usize).copied().collect();
        // Quiet room, nothing to ask: digital silence has no speech.
        if window.iter().all(|s| s.unsigned_abs() < 40) {
            continue;
        }
        let Ok(segments) = crate::ears::speech_in(d, &window) else {
            continue;
        };
        for (a, b) in segments {
            let (a, b) = (
                from + (a * f64::from(RATE)) as u64,
                from + (b * f64::from(RATE)) as u64,
            );
            if a < seen_until || b <= a || b - a < RATE as u64 / 4 {
                continue;
            }
            if follow.is_some() {
                // Half a second of speech is enough to be a request; a cough or a click is not.
                if b - a < RATE as u64 / 2 {
                    continue;
                }
                let start = a.saturating_sub(LEAD as u64).max(base);
                let preroll: Vec<i16> =
                    ring.iter().skip((start - base) as usize).copied().collect();
                *lock(&FOLLOW) = None;
                let Some(l) = lock(&LISTENER).take() else {
                    return;
                };
                let mut p = serde_json::Map::new();
                p.insert("auto".into(), json!(true));
                let _ = crate::ears::start_with(
                    d,
                    0,
                    &p,
                    Some(Handover {
                        recorder: l.mic,
                        out,
                        preroll,
                        spoke: true,
                        quiet: 0,
                        follow: true,
                    }),
                );
                return;
            }
            let over = end.saturating_sub(b) >= QUIET_AFTER as u64;
            if !over && end - a < READ_AT as u64 {
                continue; // still going, too short to read yet
            }
            let start = a.saturating_sub(LEAD as u64).max(base);
            // Read the phrase (to its end, or its first 1.8 s if it goes on).
            let upto = if over { b } else { a + READ_AT as u64 }.min(end);
            let clip: Vec<i16> = ring
                .iter()
                .skip((start - base) as usize)
                .take((upto - start) as usize)
                .copied()
                .collect();
            seen_until = if over { b } else { end };
            let Some(only_the_name) = reads_her_name(d, &clip) else {
                continue;
            };
            // Her name. The audio since the phrase began goes with the stream, so the person's words are whole.
            let tail_from = if only_the_name { b.min(end) } else { start };
            let preroll: Vec<i16> = ring
                .iter()
                .skip((tail_from - base) as usize)
                .copied()
                .collect();
            let quiet = (end.saturating_sub(b) / BLOCK as u64).min(u64::from(u32::MAX)) as u32;
            let (spoke, quiet) = if only_the_name && over {
                (false, 0)
            } else {
                (true, if over { quiet } else { 0 })
            };
            let Some(l) = lock(&LISTENER).take() else {
                return;
            };
            let mut p = serde_json::Map::new();
            p.insert("auto".into(), json!(true));
            let _ = crate::ears::start_with(
                d,
                0,
                &p,
                Some(Handover {
                    recorder: l.mic,
                    out,
                    preroll,
                    spoke,
                    quiet,
                    follow: false,
                }),
            );
            return;
        }
    }
}

/// Whether the phrase starts with her name: `Some(true)` if nothing but the name was said, `Some(false)` if more
/// followed, `None` if it isn't her name. Read by her ears, the same ones that hear a request.
fn reads_her_name(d: &Arc<Daemon>, phrase: &[i16]) -> Option<bool> {
    let t0 = Instant::now();
    let heard = crate::ears::transcribe(d, phrase).ok()?;
    if heard.speech_ms < 150.0 {
        return None;
    }
    let text = katniss_core::heard::remove_fillers(&crate::ears::collapse_repeats(&heard.text));
    let rest = katniss_core::heard::after_her_name(&text)?;
    crate::trace::ev(
        "ears",
        "her_name",
        json!({"ms": t0.elapsed().as_millis() as u64, "audio_ms": phrase.len() as u64 / 16, "more": !rest.is_empty()}),
    );
    Some(rest.is_empty())
}

/// Keeps the listener in step with the setting and the machine, every two seconds.
pub fn spawn(d: Arc<Daemon>) {
    spawn_follow(d.clone());
    std::thread::Builder::new()
        .name("wake-watch".into())
        .spawn(move || {
            let mut since = Instant::now();
            loop {
                let why = why_not(&d);
                let running = lock(&LISTENER)
                    .as_mut()
                    .is_some_and(|l| l.mic.try_wait().ok().flatten().is_none());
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

/// A spoken request was made (the key or her name): the answer she speaks to it opens the follow-up window.
pub fn note_voice_request() {
    *lock(&LAST_VOICE) = Some(Instant::now());
}

/// A request that must not open the follow-up window (held by the key, with `assistant.follow_up_after_key` off).
pub fn forget_voice_request() {
    *lock(&LAST_VOICE) = None;
}

/// Whether the answer to a spoken request opens the follow-up window: when it began with her name or inside the window,
/// or the person turned it on for the talk key too.
pub fn opens_follow_up(by_name: bool, in_window: bool, after_key: bool) -> bool {
    by_name || in_window || after_key
}

/// How long the follow-up window stays open when she has just stopped speaking (`None`: not at all): only after an answer
/// to a spoken request, a minute or two at most, and `follow_up_secs` is not 0.
pub fn follow_window(since_voice_request: Option<Duration>, secs: u64) -> Option<Duration> {
    let recent = since_voice_request.is_some_and(|t| t < Duration::from_secs(120));
    (recent && secs > 0).then(|| Duration::from_secs(secs))
}

/// Watches her voice: the moment she stops speaking after a spoken request, the follow-up window opens; when she
/// speaks again, it closes.
fn spawn_follow(d: Arc<Daemon>) {
    std::thread::Builder::new()
        .name("wake-follow".into())
        .spawn(move || {
            let mut was = false;
            loop {
                std::thread::sleep(Duration::from_millis(100));
                let speaking = crate::levels::speaking() || crate::voice_ops::playing();
                if speaking {
                    *lock(&FOLLOW) = None;
                    was = true;
                } else if was {
                    was = false;
                    let cfg =
                        katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
                    let since = lock(&LAST_VOICE).map(|t| t.elapsed());
                    if cfg.assistant.wake_word {
                        if let Some(w) = follow_window(since, cfg.assistant.follow_up_secs) {
                            *lock(&FOLLOW) = Some(Instant::now() + w);
                        }
                    }
                }
            }
        })
        .expect("wake follow thread");
}

/// `wake_status`: whether she is listening for her name, and if not, why (for the bar widget and Settings).
pub fn status() -> Value {
    let listening = lock(&LISTENER).is_some();
    let why = lock(&WHY).clone();
    json!({"listening": listening, "why_not": if listening { Value::Null } else { json!(why) },
           "said": if listening { "I'm listening for my name.".to_string() } else { format!("I'm not listening for my name: {why}.") }})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_follow_up_window_opens_only_after_a_spoken_request_and_can_be_off() {
        let s = |n| Some(Duration::from_secs(n));
        assert_eq!(follow_window(s(20), 8), Some(Duration::from_secs(8)));
        assert_eq!(follow_window(s(500), 8), None, "an old request");
        assert_eq!(follow_window(None, 8), None, "no spoken request");
        assert_eq!(follow_window(s(20), 0), None, "turned off");
        assert!(opens_follow_up(true, false, false), "her name");
        assert!(opens_follow_up(false, true, false), "inside the window");
        assert!(!opens_follow_up(false, false, false), "the talk key alone");
        assert!(
            opens_follow_up(false, false, true),
            "the talk key, switched on"
        );
    }
}
