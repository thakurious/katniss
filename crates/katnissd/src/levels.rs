//! How loud the person and Katniss are, for the Island's light (PLAN A17.12). The mic's level comes from the talk
//! key's recording ([`crate::ears`]); hers from the audio handed to the player, stamped with when it will be heard
//! (the time it is written plus the player's latency), so the light moves with the sound, not with the generation.
//! Levels are sent to the panel by [`crate::face`] at ≤ 30 a second and only while a turn is open.

use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// One level frame: 33 ms of audio (30 a second).
pub const FRAME: Duration = Duration::from_millis(33);
/// `pw-play`'s start-up and buffer, measured at ≈ 85 ms p50 (A17.13); the speech light waits that long.
pub const PLAYER_LATENCY: Duration = Duration::from_millis(90);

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

/// One frame of her audio waiting to be heard: when, how loud, and which line it belongs to and how far into it
/// (seconds of the line's audio at the end of this frame), so the words heard can follow the sound exactly.
struct Frame {
    at: Instant,
    level: f64,
    line: u64,
    end_s: f64,
}

/// A line of hers being played: its words, how much of its audio has been handed to the player, and whether all of
/// it has (then its length is known; before, it is estimated from her pace).
struct Line {
    id: u64,
    text: String,
    given_s: f64,
    done: bool,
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
    /// The words already reported heard, per line, so only changes go out.
    reported: (u64, usize),
}

static SPEECH: LazyLock<Mutex<Speech>> = LazyLock::new(|| {
    Mutex::new(Speech {
        queue: VecDeque::new(),
        next: None,
        next_text: None,
        lines: Vec::new(),
        seq: 0,
        reported: (0, 0),
    })
});
static TICKER: Once = Once::new();

/// Her pace when a streamed line's length isn't known yet (characters a second, A17.13).
const CHARS_PER_SEC: f64 = 14.0;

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
    s.next = Some(Instant::now() + PLAYER_LATENCY);
    s.seq += 1;
    let id = s.seq;
    let text = s.next_text.take().unwrap_or_default();
    s.lines.push(Line {
        id,
        text,
        given_s: 0.0,
        done: false,
    });
    // Lines long heard are forgotten.
    if s.lines.len() > 8 {
        s.lines.remove(0);
    }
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
    let mut s = lock(&SPEECH);
    let now = Instant::now();
    let mut at = match s.next {
        // The player can't play ahead of real time, nor behind what was already handed to it.
        Some(t) if t > now => t,
        _ => now + PLAYER_LATENCY,
    };
    let (line, mut given) = s.lines.last().map_or((0, 0.0), |l| (l.id, l.given_s));
    let n = (rate as usize * FRAME.as_millis() as usize / 1000).max(1);
    for chunk in samples.chunks(n) {
        given += chunk.len() as f64 / f64::from(rate);
        s.queue.push_back(Frame {
            at,
            level: level_of(chunk),
            line,
            end_s: given,
        });
        at += FRAME;
    }
    if let Some(l) = s.lines.last_mut() {
        l.given_s = given;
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

/// Sends each queued speech level when it is heard, and the words of her line heard so far (`face::spoken`).
fn ticker() {
    TICKER.call_once(|| {
        std::thread::Builder::new()
            .name("speech-levels".into())
            .spawn(|| loop {
                std::thread::sleep(FRAME);
                let (due, words) = {
                    let mut s = lock(&SPEECH);
                    let now = Instant::now();
                    let mut last = None;
                    while s.queue.front().is_some_and(|f| f.at <= now) {
                        last = s.queue.pop_front();
                    }
                    let mut words = None;
                    if let Some(f) = &last {
                        if let Some(l) = s
                            .lines
                            .iter()
                            .find(|l| l.id == f.line && !l.text.is_empty())
                        {
                            let total = if l.done {
                                l.given_s
                            } else {
                                l.given_s.max(l.text.chars().count() as f64 / CHARS_PER_SEC)
                            };
                            // The last frame of a finished line: all of it was heard.
                            let last_of_line = l.done && !s.queue.iter().any(|q| q.line == l.id);
                            let n = if last_of_line {
                                l.text.chars().count()
                            } else {
                                chars_heard(&l.text, f.end_s, total)
                            };
                            if s.reported != (l.id, n) {
                                words = Some((l.id, l.text.clone(), n));
                            }
                        }
                    }
                    if let Some((id, _, n)) = &words {
                        s.reported = (*id, *n);
                    }
                    (last, words)
                };
                if let Some(f) = due {
                    crate::face::level("speech", f.level, Some(unix(f.at)));
                }
                if let Some((id, text, n)) = words {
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
            last - first >= Duration::from_millis(900),
            "a second of audio spans a second"
        );
        drop(s);
        speech_stop();
        assert!(!speaking());
    }
}
