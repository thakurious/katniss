//! Only the person's voice (PLAN A17.11 part 2): a voiceprint, the mean CAM++ embedding (D21's model, the same as the
//! meetings' diarization) of the person's own requests, kept in `<data>/voiceprint.json` (theirs, local, 0600; no audio).
//! With `assistant.voice_check` on, each talk-key request is scored against it before it runs:
//!
//! | score | what happens |
//! |---|---|
//! | ≥ 0.58 (`ACT`) | it runs; ≥ 0.70 also refines the voiceprint |
//! | 0.50 – 0.58 (`ASK`) | "That didn't sound quite like you. Say it again?"; nothing runs |
//! | < 0.50 | "That didn't sound like you."; nothing runs |
//! | a spoken yes to a preview | it confirms only at ≥ 0.50 (a short word scores lower); below, nothing is sent |
//!
//! Measured offline on the person's 35 recorded requests (leave one out) and 474 far-side stretches of 9 calls
//! (`scripts/a17-voice-zones.py`): at 0.58, 94 % of requests act at once and the rest are asked again, no other voice
//! acts; a short answer passes 0.50 in 100 %. The gate (≥ 98 % / ≤ 1 %) isn't met: the two distributions overlap
//! (lowest request 0.526, highest other 0.574). Enrolling from the headphone mic the person uses is the next step.
//! A voice match is not a password: outside and system actions keep their previews (D31).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::state::Daemon;

pub const ACT: f64 = 0.58;
pub const ASK: f64 = 0.50;
/// A request this close teaches the voiceprint (running mean, at most this many requests' weight).
const LEARN: f64 = 0.70;
const MAX_WEIGHT: f64 = 50.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Zone {
    Act,
    Ask,
    Drop,
}

pub fn zone(score: f64) -> Zone {
    if score >= ACT {
        Zone::Act
    } else if score >= ASK {
        Zone::Ask
    } else {
        Zone::Drop
    }
}

/// A spoken yes to something waiting for the person counts only in their voice (the middle zone: a short word).
pub fn yes_counts(score: f64) -> bool {
    score >= ASK
}

pub fn file(d: &Daemon) -> PathBuf {
    d.paths.data_dir.join("voiceprint.json")
}

pub fn load(d: &Daemon) -> Option<(Vec<f32>, f64)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file(d)).ok()?).ok()?;
    let e: Vec<f32> = v["embedding"]
        .as_array()?
        .iter()
        .filter_map(|x| x.as_f64().map(|f| f as f32))
        .collect();
    (!e.is_empty()).then(|| (e, v["weight"].as_f64().unwrap_or(1.0)))
}

fn save(d: &Daemon, e: &[f32], weight: f64) -> std::io::Result<()> {
    let p = file(d);
    let body =
        json!({"embedding": e, "weight": weight, "updated_at": crate::state::now()}).to_string();
    std::fs::write(&p, body)?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))
}

pub fn norm(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-9);
    v.iter().map(|x| x / n).collect()
}

pub fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let (a, b) = (norm(a), norm(b));
    a.iter().zip(&b).map(|(x, y)| f64::from(x * y)).sum()
}

struct Helper {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    last: Instant,
}

static HELPER: LazyLock<Mutex<Option<Helper>>> = LazyLock::new(|| Mutex::new(None));

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The embedder (`native/katniss-voiceprint`, installed by `native/build.sh` beside D21's models), or
/// `KATNISS_VOICEPRINT_BIN` (tests).
fn command(d: &Daemon) -> (PathBuf, PathBuf) {
    let sherpa = d.paths.data_dir.join("sherpa");
    let bin = std::env::var_os("KATNISS_VOICEPRINT_BIN")
        .map_or_else(|| sherpa.join("katniss-voiceprint"), PathBuf::from);
    (bin, sherpa.join("embedding.onnx"))
}

/// Embeds `[start, end]` seconds of a 16 kHz mono WAV with the warm helper (loaded on first use, gone after 5 idle
/// minutes with the ears).
fn embed(d: &Daemon, wav: &Path, start: f64, end: f64) -> Result<Vec<f32>, String> {
    let mut slot = lock(&HELPER);
    if slot.as_mut().is_some_and(|h| {
        h.child.try_wait().ok().flatten().is_some() || h.last.elapsed() > Duration::from_secs(300)
    }) {
        if let Some(mut h) = slot.take() {
            let _ = h.child.kill();
            let _ = h.child.wait();
        }
    }
    if slot.is_none() {
        let (bin, model) = command(d);
        if !bin.exists() {
            return Err(format!(
                "the voice check isn't installed ({}): run native/build.sh",
                bin.display()
            ));
        }
        let mut child = Command::new(&bin)
            .arg(&model)
            .arg("2")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("can't start the voice check: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        *slot = Some(Helper {
            child,
            stdin,
            stdout,
            last: Instant::now(),
        });
    }
    let h = slot.as_mut().ok_or("no helper")?;
    let sent =
        writeln!(h.stdin, "{} {start:.2} {end:.2}", wav.display()).and_then(|()| h.stdin.flush());
    let mut line = String::new();
    if sent.is_err() || h.stdout.read_line(&mut line).unwrap_or(0) == 0 {
        if let Some(mut h) = slot.take() {
            let _ = h.child.kill();
        }
        return Err("the voice check stopped".into());
    }
    h.last = Instant::now();
    let v: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    let e: Vec<f32> = v["embedding"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_f64().map(|f| f as f32))
        .collect();
    if e.is_empty() {
        return Err("too little speech to tell".into());
    }
    Ok(e)
}

/// A 16 kHz mono 16-bit WAV of `samples` in the runtime folder (0600), for the embedder; deleted by the caller.
fn temp_wav(samples: &[i16]) -> std::io::Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("katniss");
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(format!(
        "voice-{}-{}.wav",
        std::process::id(),
        crate::state::now()
    ));
    let mut b = Vec::with_capacity(44 + samples.len() * 2);
    let bytes = (samples.len() * 2) as u32;
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + bytes).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&16_000u32.to_le_bytes());
    b.extend_from_slice(&32_000u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&bytes.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&p)?;
    f.write_all(&b)?;
    Ok(p)
}

/// How much the request sounds like the person (the speech stretches VAD kept, as one span); the embedding too, to
/// learn from. `None` without a voiceprint.
pub fn score(
    d: &Daemon,
    samples: &[i16],
    segments: &[(f64, f64)],
) -> Option<Result<(f64, Vec<f32>), String>> {
    let (print, _) = load(d)?;
    let (start, end) = match (segments.first(), segments.last()) {
        (Some(a), Some(b)) => (a.0, b.1),
        _ => (0.0, samples.len() as f64 / 16_000.0),
    };
    let wav = match temp_wav(samples) {
        Ok(p) => p,
        Err(e) => return Some(Err(e.to_string())),
    };
    let r = embed(d, &wav, start, end).map(|e| (cosine(&e, &print), e));
    let _ = std::fs::remove_file(&wav);
    Some(r)
}

/// A request that was clearly the person refines the voiceprint (the plan's "grows from each request that passed").
pub fn learn(d: &Daemon, score: f64, e: &[f32]) {
    if score < LEARN {
        return;
    }
    if let Some((print, w)) = load(d) {
        let (p, e) = (norm(&print), norm(e));
        let w2 = (w + 1.0).min(MAX_WEIGHT);
        let mixed: Vec<f32> = p
            .iter()
            .zip(&e)
            .map(|(a, b)| (a * (w2 - 1.0) as f32 + b) / w2 as f32)
            .collect();
        let _ = save(d, &norm(&mixed), w2);
    }
}

/// `voiceprint_enroll {paths?}`: the person's voiceprint from recordings of their own voice (16 kHz mono WAVs; default:
/// the requests they recorded for the speech benchmark, `voice-bench/2026*/`). Replaces any voiceprint.
pub fn enroll(
    d: &Daemon,
    p: &serde_json::Map<String, Value>,
) -> Result<Value, (katniss_core::proto::Code, String)> {
    use katniss_core::proto::Code;
    let mut wavs: Vec<PathBuf> = p
        .get("paths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| d.paths.expand(s))
        .collect();
    if wavs.is_empty() {
        let bench = d.paths.data_dir.join("voice-bench");
        for dir in std::fs::read_dir(&bench).into_iter().flatten().flatten() {
            if dir.file_name().to_string_lossy().starts_with("2026") {
                for f in std::fs::read_dir(dir.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    if f.path().extension().is_some_and(|x| x == "wav") {
                        wavs.push(f.path());
                    }
                }
            }
        }
    }
    wavs.sort();
    if wavs.is_empty() {
        return Err((
            Code::NotFound,
            "I have no recordings of your voice to learn it from.".into(),
        ));
    }
    let mut sum: Vec<f32> = Vec::new();
    let mut n = 0.0;
    for w in &wavs {
        let secs =
            std::fs::metadata(w).map_or(0.0, |m| (m.len().saturating_sub(44)) as f64 / 32_000.0);
        if let Ok(e) = embed(d, w, 0.0, secs) {
            let e = norm(&e);
            if sum.is_empty() {
                sum = vec![0.0; e.len()];
            }
            for (s, x) in sum.iter_mut().zip(&e) {
                *s += x;
            }
            n += 1.0;
        }
    }
    if n < 3.0 {
        return Err((
            Code::Internal,
            format!(
                "Only {n} of {} recordings could be read; I need three.",
                wavs.len()
            ),
        ));
    }
    save(d, &norm(&sum), n).map_err(|e| (Code::Internal, e.to_string()))?;
    Ok(
        json!({"recordings": n, "said": format!("I know your voice now, from {n} of your recordings.")}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zones_are_the_measured_thresholds() {
        assert_eq!(zone(0.75), Zone::Act);
        assert_eq!(zone(0.58), Zone::Act);
        assert_eq!(zone(0.55), Zone::Ask);
        assert_eq!(zone(0.49), Zone::Drop);
        assert!(yes_counts(0.52) && !yes_counts(0.45));
        assert!((cosine(&[1.0, 0.0], &[2.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
    }
}
