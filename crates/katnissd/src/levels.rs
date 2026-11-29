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
pub fn frames(samples: &[f32], rate: u32) -> Vec<f64> {
    let n = (rate as usize * FRAME.as_millis() as usize / 1000).max(1);
    samples.chunks(n).map(level_of).collect()
}

/// Her speech levels waiting to be heard, oldest first.
struct Speech {
    queue: VecDeque<(Instant, f64)>,
    /// Where the next block of the line being streamed is heard.
    next: Option<Instant>,
}

static SPEECH: LazyLock<Mutex<Speech>> = LazyLock::new(|| {
    Mutex::new(Speech {
        queue: VecDeque::new(),
        next: None,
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

/// A new line of hers starts playing: its blocks are heard from now plus the player's latency.
pub fn speech_start() {
    let mut s = lock(&SPEECH);
    s.next = Some(Instant::now() + PLAYER_LATENCY);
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
    for l in frames(samples, rate) {
        s.queue.push_back((at, l));
        at += FRAME;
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
        .is_some_and(|(t, _)| *t > Instant::now())
}

/// Sends each queued speech level when it is heard.
fn ticker() {
    TICKER.call_once(|| {
        std::thread::Builder::new()
            .name("speech-levels".into())
            .spawn(|| loop {
                std::thread::sleep(FRAME);
                let due = {
                    let mut s = lock(&SPEECH);
                    let now = Instant::now();
                    let mut last = None;
                    while s.queue.front().is_some_and(|(t, _)| *t <= now) {
                        last = s.queue.pop_front();
                    }
                    last
                };
                if let Some((t, l)) = due {
                    crate::face::level("speech", l, Some(unix(t)));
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
    fn her_levels_are_stamped_for_when_they_are_heard() {
        speech_start();
        let t = Instant::now();
        speech_block(&vec![0.2; 24_000], 24_000); // one second
        let s = lock(&SPEECH);
        let first = s.queue.front().unwrap().0;
        let last = s.queue.back().unwrap().0;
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
