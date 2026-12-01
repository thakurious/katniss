//! How loud the person and Katniss are, for the Island's light (PLAN A17.12). The mic's level comes from the talk
//! key's recording ([`crate::ears`]); hers from the audio handed to the player, stamped with when it will be heard
//! (the time it is written plus the player's latency), so the light moves with the sound, not with the generation.
//! Levels are sent to the panel by [`crate::face`] at ≤ 30 a second and only while a turn is open.

use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// One level frame: 33 ms of audio (30 a second).
pub const FRAME: Duration = Duration::from_millis(33);
/// `pw-play`'s start-up and buffer, measured at ≈ 85 ms p50 (A17.13); the speech light waits that long, plus what
/// the output device adds ([`output_latency`]).
pub const PLAYER_LATENCY: Duration = Duration::from_millis(90);

/// A frame at least this loud is her voice; below it, silence (a lead-in, a pause between sentences, the tail). Her
/// words follow only the voiced frames, so silence never moves the text on (A29: the text ran ahead at a line's start
/// and at every pause).
pub const VOICED: f64 = 0.1;

/// What the output device adds after the player, from PipeWire (Bluetooth earbuds: ≈ 170 ms with SBC, measured
/// 2026-12-01), read again at most every 30 s, off the voice's path; 0 until first read or when it can't be read.
static OUTPUT: Mutex<(Option<Instant>, Duration)> = Mutex::new((None, Duration::ZERO));

/// The latency of the default output after the player.
pub fn output_latency() -> Duration {
    let mut o = lock(&OUTPUT);
    if o.0.is_none_or(|at| at.elapsed() > Duration::from_secs(30)) {
        o.0 = Some(Instant::now());
        std::thread::spawn(|| {
            let d = read_output_latency().unwrap_or(Duration::ZERO);
            lock(&OUTPUT).1 = d;
        });
    }
    o.1
}

fn read_output_latency() -> Option<Duration> {
    if cfg!(test) {
        return None;
    }
    let out = std::process::Command::new("pw-dump").output().ok()?;
    let all: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    sink_latency(&all)
}

/// The default sink's own latency in a `pw-dump`: its `Latency` params (the largest, capped at half a second).
fn sink_latency(all: &serde_json::Value) -> Option<Duration> {
    let objs = all.as_array()?;
    let name = objs.iter().find_map(|o| {
        o["metadata"].as_array()?.iter().find_map(|m| {
            (m["key"] == "default.audio.sink")
                .then(|| m["value"]["name"].as_str().map(str::to_string))
                .flatten()
        })
    })?;
    let node = objs
        .iter()
        .find(|o| o["info"]["props"]["node.name"].as_str() == Some(name.as_str()))?;
    let ns = node["info"]["params"]["Latency"]
        .as_array()?
        .iter()
        .filter_map(|l| l["minNs"].as_f64())
        .fold(0.0f64, f64::max);
    Some(Duration::from_nanos(ns.min(5e8) as u64))
}

/// Her pace in characters a second of voiced audio (pauses left out), learned from the lines she finishes: a line
/// still being made is followed by it until its length is known (a fixed 14 a second of all audio ran ahead or behind
/// by seconds on long lines, 2026-12-01).
static PACE: Mutex<f64> = Mutex::new(17.0);

fn pace() -> f64 {
    *lock(&PACE)
}

fn learn_pace(chars: usize, voiced_s: f64) {
    if voiced_s < 1.5 {
        return;
    }
    let x = (chars as f64 / voiced_s).clamp(6.0, 30.0);
    let mut p = lock(&PACE);
    *p = *p * 0.7 + x * 0.3;
}

/// A level from 0 to 1 for a block of samples in −1…1: −50 dBFS and below is 0, −10 dBFS and above is 1.
pub fn level_of(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let ms = samples
        .iter()
        .map(|s| f64::from(*s) * f64::from(*s))
        .sum::<f64>()
        / samples.len() as f64;
    let db = 10.0 * ms.max(1e-12).log10();
    ((db + 50.0) / 40.0).clamp(0.0, 1.0)
}

/// The levels of `samples` at `rate`, one per [`FRAME`].
#[cfg(test)]
pub fn frames(samples: &[f32], rate: u32) -> Vec<f64> {
    let n = (rate as usize * FRAME.as_millis() as usize / 1000).max(1);
    samples.chunks(n).map(level_of).collect()
}

/// One frame of her audio waiting to be heard: when, how loud, and which line it belongs to and how far into its voice
/// it is, so the words heard can follow the sound exactly.
struct Frame {
    at: Instant,
    level: f64,
    line: u64,
    /// Seconds of the line's voiced audio (silence left out) at the end of this frame.
    voiced_end: f64,
}

/// A line of hers being played: its words, how much of its audio has been handed to the player, and whether all of
/// it has (then its length is known; before, it is estimated from her pace).
struct Line {
    id: u64,
    text: String,
    given_s: f64,
    /// Of `given_s`, the voiced seconds (silence left out).
    voiced_s: f64,
    done: bool,
    /// Stopped before its end (barge-in, Stop): never reported whole.
    cut: bool,
    /// The characters already reported heard.
    heard: usize,
}

/// Her speech levels waiting to be heard, oldest first.
struct Speech {
    queue: VecDeque<Frame>,
    /// Where the next block of the line being streamed is heard.
    next: Option<Instant>,
    /// The words of the next line to start (set by the mouth just before it plays it).
    next_text: Option<String>,
    lines: Vec<Line>,
    seq: u64,
}

static SPEECH: LazyLock<Mutex<Speech>> = LazyLock::new(|| {
    Mutex::new(Speech {
        queue: VecDeque::new(),
        next: None,
        next_text: None,
        lines: Vec::new(),
        seq: 0,
    })
});
static TICKER: Once = Once::new();

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Unix seconds of an `Instant` (for the panel, which stamps nothing itself).
pub fn unix(t: Instant) -> f64 {
    let now = Instant::now();
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    if t >= now {
        wall + (t - now).as_secs_f64()
    } else {
        wall - (now - t).as_secs_f64()
    }
}

/// The words of the line about to play (the mouth knows them; the player only has audio).
pub fn line_text(text: &str) {
    lock(&SPEECH).next_text = Some(text.to_string());
}

/// A new line of hers starts playing: its blocks are heard from now plus the player's latency.
pub fn speech_start() {
    let mut s = lock(&SPEECH);
    s.next = Some(Instant::now() + PLAYER_LATENCY + output_latency());
    s.seq += 1;
    let id = s.seq;
    let text = s.next_text.take().unwrap_or_default();
    s.lines.push(Line {
        id,
        text,
        given_s: 0.0,
        voiced_s: 0.0,
        done: false,
        cut: false,
        heard: 0,
    });
    // Lines long heard are forgotten.
    if s.lines.len() > 8 {
        s.lines.remove(0);
    }
}

/// The line the player follows now (the last one started), for the mouth to tie her sentences to it.
pub fn current_line() -> Option<u64> {
    lock(&SPEECH).lines.last().map(|l| l.id)
}

/// How many characters of line `id` have been heard so far (out to the end of the word being said), and whether all
/// of it has; `None` once it is forgotten.
pub fn heard_of(id: u64) -> Option<(usize, bool)> {
    let s = lock(&SPEECH);
    let l = s.lines.iter().find(|l| l.id == id)?;
    let len = l.text.chars().count();
    Some((l.heard.min(len), l.heard >= len && len > 0))
}

/// All of the current line's audio has been handed to the player: its length is known.
pub fn line_done() {
    if let Some(l) = lock(&SPEECH).lines.last_mut() {
        l.done = true;
    }
}

/// A block of her audio (f32 samples at `rate`) was handed to the player: its levels are queued for when it is heard.
pub fn speech_block(samples: &[f32], rate: u32) {
    ticker();
    let lag = PLAYER_LATENCY + output_latency();
    push_block(&mut lock(&SPEECH), samples, rate, Instant::now(), lag);
}

fn push_block(s: &mut Speech, samples: &[f32], rate: u32, now: Instant, lag: Duration) {
    let mut at = match s.next {
        // The player can't play ahead of real time, nor behind what was already handed to it.
        Some(t) if t > now => t,
        _ => now + lag,
    };
    let (line, mut given, mut voiced) = s
        .lines
        .last()
        .map_or((0, 0.0, 0.0), |l| (l.id, l.given_s, l.voiced_s));
    let n = (rate as usize * FRAME.as_millis() as usize / 1000).max(1);
    for chunk in samples.chunks(n) {
        let secs = chunk.len() as f64 / f64::from(rate);
        let level = level_of(chunk);
        given += secs;
        if level >= VOICED {
            voiced += secs;
        }
        s.queue.push_back(Frame {
            at,
            level,
            line,
            voiced_end: voiced,
        });
        at += FRAME;
    }
    if let Some(l) = s.lines.last_mut() {
        l.given_s = given;
        l.voiced_s = voiced;
    }
    s.next = Some(at);
    // Never more than a minute ahead.
    while s.queue.len() > 1800 {
        s.queue.pop_front();
    }
}

/// A whole clip (an acknowledgement rendered ahead, played as a file) starts now.
pub fn speech_clip(samples: &[f32], rate: u32) {
    speech_start();
    speech_block(samples, rate);
    line_done();
}

/// She was stopped (barge-in, Stop): her light goes out with the sound.
pub fn speech_stop() {
    let mut s = lock(&SPEECH);
    s.queue.clear();
    s.next = None;
    for l in &mut s.lines {
        l.cut = true;
    }
    drop(s);
    crate::face::level("speech", 0.0, None);
}

/// Whether some of her audio is still to be heard.
pub fn speaking() -> bool {
    lock(&SPEECH)
        .queue
        .back()
        .is_some_and(|f| f.at > Instant::now())
}

/// How many characters of `text` have been heard once `heard_s` of `total_s` seconds of its audio has played: the
/// words already begun (a word shows as she starts saying it), all of it at the end.
pub fn chars_heard(text: &str, heard_s: f64, total_s: f64) -> usize {
    let n = text.chars().count();
    if total_s <= 0.0 || heard_s >= total_s - 0.05 {
        return n;
    }
    let want = ((heard_s / total_s).clamp(0.0, 1.0) * n as f64).ceil() as usize;
    if want == 0 {
        return 0;
    }
    // Out to the end of the word being said.
    let chars: Vec<char> = text.chars().collect();
    let mut end = want.min(n);
    while end < n && !chars[end].is_whitespace() {
        end += 1;
    }
    end
}

/// What became heard by `now`: the latest level frame due, and the words heard so far of every line that moved. Every
/// frame due counts, not only the last (a line's last frame and the next line's first can fall due on one tick, and the
/// first line then never reached its end, 2026-11-29); a finished line whose audio has all been heard is whole, even
/// when it was marked finished after its last frame played.
fn heard_now(s: &mut Speech, now: Instant) -> (Option<Frame>, Vec<(u64, String, usize)>) {
    let mut last = None;
    // How far into each line's voiced audio the player has got.
    let mut ends: Vec<(u64, f64)> = Vec::new();
    while s.queue.front().is_some_and(|f| f.at <= now) {
        let f = s.queue.pop_front().expect("front");
        match ends.iter_mut().find(|e| e.0 == f.line) {
            Some(e) => e.1 = e.1.max(f.voiced_end),
            None => ends.push((f.line, f.voiced_end)),
        }
        last = Some(f);
    }
    let queued: Vec<u64> = s.queue.iter().map(|f| f.line).collect();
    let mut words = Vec::new();
    for l in s.lines.iter_mut().filter(|l| !l.text.is_empty()) {
        let len = l.text.chars().count();
        let end = ends.iter().find(|e| e.0 == l.id).map(|e| e.1);
        let whole = l.done && !l.cut && l.given_s > 0.0 && !queued.contains(&l.id);
        let n = if whole {
            len
        } else if let Some(end) = end {
            // Her words follow her voiced audio: silence moves nothing on. Until a line is all made, its length is
            // her learned pace's guess, never shorter than what was made.
            let total = if l.done {
                l.voiced_s
            } else {
                l.voiced_s.max(len as f64 / pace())
            };
            chars_heard(&l.text, end, total)
        } else {
            continue;
        };
        if whole && l.heard < len && l.done {
            learn_pace(len, l.voiced_s);
        }
        if n > l.heard {
            l.heard = n;
            words.push((l.id, l.text.clone(), n));
        }
    }
    (last, words)
}

/// Sends each queued speech level when it is heard, and the words of her line heard so far (`face::spoken`).
fn ticker() {
    TICKER.call_once(|| {
        std::thread::Builder::new()
            .name("speech-levels".into())
            .spawn(|| loop {
                std::thread::sleep(FRAME);
                let (due, words) = heard_now(&mut lock(&SPEECH), Instant::now());
                if let Some(f) = due {
                    crate::face::level("speech", f.level, Some(unix(f.at)));
                }
                for (id, text, n) in words {
                    crate::face::spoken(id, &text, n);
                }
            })
            .expect("speech levels thread");
    });
}

/// Reads the samples of a WAV this daemon wrote (16-bit PCM or 32-bit float, mono), for a clip's levels.
pub fn wav_samples(bytes: &[u8]) -> Option<(Vec<f32>, u32)> {
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let (mut fmt, mut rate, mut bits, mut i) = (0u16, 0u32, 0u16, 12usize);
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let len = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &bytes[i + 8..(i + 8 + len).min(bytes.len())];
        if id == b"fmt " && body.len() >= 16 {
            fmt = u16::from_le_bytes([body[0], body[1]]);
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            let samples = match (fmt, bits) {
                (1, 16) => body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0)
                    .collect(),
                (3, 32) => body
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect(),
                _ => return None,
            };
            return Some((samples, rate));
        }
        i += 8 + len + (len & 1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_is_zero_loud_is_one_and_frames_are_thirty_a_second() {
        assert_eq!(level_of(&[0.0; 100]), 0.0);
        assert_eq!(level_of(&[0.9; 100]), 1.0);
        let mid = level_of(&[0.03; 100]); // ≈ −30 dBFS
        assert!((0.4..0.6).contains(&mid), "{mid}");
        // A second at 16 kHz is 30 frames of 33 ms (the last one short).
        let f = frames(&vec![0.1; 16_000], 16_000);
        assert_eq!(f.len(), 31);
    }

    #[test]
    fn a_wav_written_here_reads_back() {
        let samples: Vec<f32> = (0..2400).map(|i| (i as f32 / 10.0).sin() * 0.5).collect();
        let mut wav = crate::voice_warm::wav_f32_header_at(samples.len() as u32 * 4, 24_000);
        for s in &samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }
        let (got, rate) = wav_samples(&wav).unwrap();
        assert_eq!(rate, 24_000);
        assert_eq!(got.len(), samples.len());
        assert!(wav_samples(b"not a wav").is_none());
    }

    fn speech() -> Speech {
        Speech {
            queue: VecDeque::new(),
            next: None,
            next_text: None,
            lines: Vec::new(),
            seq: 0,
        }
    }

    fn line(s: &mut Speech, id: u64, text: &str, frames: &[(Instant, f64)], done: bool) {
        s.lines.push(Line {
            id,
            text: text.into(),
            given_s: frames.last().map_or(0.0, |f| f.1),
            voiced_s: frames.last().map_or(0.0, |f| f.1),
            done,
            cut: false,
            heard: 0,
        });
        for &(at, end_s) in frames {
            s.queue.push_back(Frame {
                at,
                level: 0.5,
                line: id,
                voiced_end: end_s,
            });
        }
    }

    #[test]
    fn no_line_loses_its_end_words() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        // Line 1's last frame and line 2's first are due on the same tick: line 1 still ends whole.
        let mut s = speech();
        line(
            &mut s,
            1,
            "I couldn't open DataGrip.",
            &[(ms(0), 0.9), (ms(33), 1.7)],
            true,
        );
        line(
            &mut s,
            2,
            "You could open it yourself.",
            &[(ms(40), 0.1), (ms(900), 1.9)],
            true,
        );
        let (_, w) = heard_now(&mut s, ms(10));
        assert_eq!(w.len(), 1);
        let (_, w) = heard_now(&mut s, ms(50));
        assert_eq!(w[0], (1, "I couldn't open DataGrip.".into(), 25), "{w:?}");
        assert_eq!(w[1].0, 2);
        // Marked finished after its last frame was heard (it ran dry): whole on the next tick.
        let mut s = speech();
        line(
            &mut s,
            3,
            "My app search keeps failing.",
            &[(ms(0), 0.5)],
            false,
        );
        let (_, w) = heard_now(&mut s, ms(10));
        assert!(w[0].2 < 28);
        s.lines[0].done = true;
        let (_, w) = heard_now(&mut s, ms(20));
        assert_eq!(w, vec![(3, "My app search keeps failing.".into(), 28)]);
        // Nothing changed: nothing goes out.
        assert!(heard_now(&mut s, ms(30)).1.is_empty());
        // Stopped mid-line: what was heard stays, the rest never shows.
        let mut s = speech();
        line(
            &mut s,
            4,
            "Here is a long answer that she never finished saying.",
            &[(ms(0), 0.5), (ms(500), 4.0)],
            true,
        );
        let (_, w) = heard_now(&mut s, ms(10));
        let part = w[0].2;
        s.queue.clear();
        s.lines[0].cut = true;
        assert!(heard_now(&mut s, ms(600)).1.is_empty());
        assert!(part < 53);
    }

    #[test]
    fn silence_never_moves_her_words_on() {
        // Half a second of lead-in silence, then a second of voice: at the end of the silence nothing shows yet;
        // halfway through the voice, half of the words.
        let mut s = speech();
        line(&mut s, 1, "Seven are open in this sprint.", &[], true);
        let mut all = vec![0.0f32; 12_000];
        all.extend(vec![0.2f32; 24_000]);
        let t0 = Instant::now();
        push_block(&mut s, &all, 24_000, t0, Duration::ZERO);
        let (_, w) = heard_now(&mut s, t0 + Duration::from_millis(480));
        assert!(w.is_empty(), "silence heard, no words: {w:?}");
        let (_, w) = heard_now(&mut s, t0 + Duration::from_millis(1000));
        let n = w[0].2;
        assert!((12..=22).contains(&n), "about half: {n} {w:?}");
    }

    #[test]
    fn the_default_sinks_latency_is_read_from_pipewire() {
        let dump = serde_json::json!([
            {"type": "PipeWire:Interface:Metadata", "metadata": [
                {"subject": 0, "key": "default.audio.sink", "type": "Spa:String:JSON", "value": {"name": "bluez_output.x.1"}}]},
            {"info": {"props": {"node.name": "alsa_output.speaker"}, "params": {"Latency": [{"minNs": 1000000}]}}},
            {"info": {"props": {"node.name": "bluez_output.x.1"},
                      "params": {"Latency": [{"direction": "Input", "minNs": 171972788.0, "maxNs": 171972788.0}]}}}
        ]);
        assert_eq!(sink_latency(&dump), Some(Duration::from_nanos(171_972_788)));
        assert_eq!(sink_latency(&serde_json::json!([])), None);
    }

    #[test]
    fn a_word_shows_as_she_starts_saying_it_and_the_line_ends_whole() {
        let t = "Nothing from Jazer today.";
        assert_eq!(chars_heard(t, 0.0, 2.0), 0);
        assert_eq!(&t[..chars_heard(t, 0.1, 2.0)], "Nothing");
        assert_eq!(&t[..chars_heard(t, 0.9, 2.0)], "Nothing from");
        assert_eq!(&t[..chars_heard(t, 1.2, 2.0)], "Nothing from Jazer");
        assert_eq!(chars_heard(t, 1.97, 2.0), t.len());
        assert_eq!(
            chars_heard(t, 1.0, 0.0),
            t.len(),
            "unknown length: all of it"
        );
    }

    #[test]
    fn her_levels_are_stamped_for_when_they_are_heard() {
        speech_start();
        let t = Instant::now();
        speech_block(&vec![0.2; 24_000], 24_000); // one second
        let s = lock(&SPEECH);
        let first = s.queue.front().unwrap().at;
        let last = s.queue.back().unwrap().at;
        assert!(first >= t + PLAYER_LATENCY - Duration::from_millis(5));
        assert!(
            s.lines
                .last()
                .is_some_and(|l| (l.voiced_s - 1.0).abs() < 0.05),
            "a second of voice is a second voiced"
        );
        assert!(
            last - first >= Duration::from_millis(900),
            "a second of audio spans a second"
        );
        drop(s);
        speech_stop();
        assert!(!speaking());
    }
}
