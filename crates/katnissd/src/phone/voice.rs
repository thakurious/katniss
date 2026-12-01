//! Voice in from the phone (PLAN A33.8, D44): the hold-to-talk audio the gateway collected arrives as one `phone_voice` op.
//! Her ears hear it (the same whisper helper and the same clean-up of its loops as the talk key's: `ears::transcribe`,
//! `ears::collapse_repeats`, `ears::is_noise`) and the words become a turn exactly as a typed one does, `source:
//! "phone_voice"`, so the director's vocabulary snapping (A17.4: names, Jira keys, command words) reads them like any other.
//!
//! What is *not* here, on purpose: no talk key, no wake word, no speaker check (the voiceprint was learned from this laptop's
//! microphone and would turn the person away on the phone's; a phone turn is a typed-equivalent request under the phone's gate,
//! A33.8), no chime and no Island face (nothing happens in the room), no `assistant_begin` (that would chime). The audio lives
//! in this function's memory and nowhere else: it is not written to a file, not traced, not sent to a model. Only the words
//! (redacted by the engine like any request) go on.
//!
//! Errors are words from the closed set: too short, too long, nothing heard, the ears not installed.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;

use base64::Engine;
use katniss_core::phone as core;
use katniss_core::proto::{self, Code, Request};
use serde_json::{json, Map, Value};

use super::{fail, Tx};
use crate::ears;
use crate::state::Daemon;

/// The phone's hold is 60 s; its timer can run a chunk past it.
const MAX_SECONDS: usize = 62;
/// Less than this much sound (0.2 s) is a tap on the mic, not a request.
const MIN_SAMPLES: usize = ears::RATE as usize / 5;

/// The words a person is told, one per way it can go wrong (`reason` is the closed set the app can branch on).
pub const NOTHING_HEARD: &str = "I didn't catch that. Hold the mic and try again.";
pub const TOO_SHORT: &str = "That was too short. Hold the mic while you talk.";
pub const TOO_LONG: &str = "That was longer than a minute. Hold the mic for less and try again.";

/// Whether this call is a finished recording (it counts as one of the six requests to her a minute, like a typed one).
pub fn is_final(req: &Request) -> bool {
    req.op == "phone_voice" && req.params.get("stage").and_then(Value::as_str) != Some("begin")
}

/// `phone_voice {stage: "begin"}` warms the ears while the person is still talking; `phone_voice {turn, mime, audio}` is
/// the whole recording (base64) and answers `{turn, heard, said}` as a typed request does.
pub fn handle(d: &Arc<Daemon>, req: &Request, tx: &Tx, dev: &core::Device) -> Value {
    let id = req.id;
    if req.params.get("stage").and_then(Value::as_str) == Some("begin") {
        ears::warm(d);
        return proto::ok(id, json!({"warming": true}));
    }
    let Some(b64) = req.params.get("audio").and_then(Value::as_str) else {
        return fail(id, Code::BadRequest, "", "I didn't get any audio.");
    };
    let mime = req
        .params
        .get("mime")
        .and_then(Value::as_str)
        .unwrap_or("pcm");
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        return fail(id, Code::BadRequest, "", "That recording wasn't readable.");
    };
    let samples = match samples_of(mime, &bytes) {
        Ok(s) => s,
        Err(words) => return fail(id, Code::BadRequest, "unsupported", &words),
    };
    drop(bytes);
    if samples.len() < MIN_SAMPLES {
        return fail(id, Code::BadRequest, "too_short", TOO_SHORT);
    }
    if samples.len() > MAX_SECONDS * ears::RATE as usize {
        return fail(id, Code::BadRequest, "too_long", TOO_LONG);
    }
    let t = std::time::Instant::now();
    let mut heard = match ears::transcribe(d, &samples) {
        Ok(h) => h,
        // The ears aren't installed, or stopped: her own words say so.
        Err(e) => return fail(id, Code::NotReady, "ears", &e),
    };
    heard.text = ears::collapse_repeats(&heard.text);
    // How long it took and how much there was: never what was said (that is the request's, and goes to her only).
    crate::trace::ev(
        "ears",
        "phone_heard",
        json!({"ms": t.elapsed().as_millis() as u64, "whisper_ms": heard.ms, "speech_ms": heard.speech_ms,
               "audio_ms": samples.len() as u64 / 16, "device": dev.id}),
    );
    drop(samples);
    if heard.speech_ms <= 0.0 || ears::is_noise(&heard.text) {
        return fail(id, Code::BadRequest, "nothing_heard", NOTHING_HEARD);
    }
    let mut p = Map::new();
    p.insert("text".into(), json!(heard.text));
    p.insert("source".into(), json!("phone_voice"));
    if !heard.doubt.is_empty() {
        p.insert(
            "doubt".into(),
            json!(heard
                .doubt
                .iter()
                .map(|(w, p)| json!({"w": w, "p": p}))
                .collect::<Vec<_>>()),
        );
    }
    let mut r = super::turn(
        d,
        &Request {
            id,
            op: "assistant_turn".into(),
            params: p,
        },
        tx,
        dev,
    );
    if r["ok"] == json!(true) {
        r["heard"] = json!(heard.text);
        r["hear_ms"] = json!(heard.ms);
    }
    r
}

/// 16 kHz mono samples from what the phone sent: raw s16 little-endian (the worklet), or a container (`mp4`, `webm`) that
/// the installed `ffmpeg` decodes (the phone's MediaRecorder fallback).
fn samples_of(mime: &str, bytes: &[u8]) -> Result<Vec<i16>, String> {
    if mime == "pcm" {
        return Ok(bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect());
    }
    if !matches!(mime, "mp4" | "webm") {
        return Err("I can't hear that kind of recording.".into());
    }
    let mut child = Command::new("ffmpeg")
        .args([
            "-v", "error", "-nostdin", "-i", "pipe:0", "-t", "62", "-f", "s16le", "-ar", "16000",
            "-ac", "1", "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| {
            "I can't decode that recording here. Type your request instead.".to_string()
        })?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let data = bytes.to_vec();
    // Written from a thread: ffmpeg reads and writes at once and a big recording would fill the pipe.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let mut out = Vec::new();
    if let Some(mut so) = child.stdout.take() {
        let _ = so.read_to_end(&mut out);
    }
    let _ = writer.join();
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    if !ok || out.is_empty() {
        return Err("I couldn't make out that recording. Hold the mic and try again.".into());
    }
    Ok(out
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| i16::from_le_bytes(*c))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_pcm_is_little_endian_s16_and_an_odd_byte_is_dropped() {
        let s = samples_of("pcm", &[0x01, 0x00, 0xff, 0xff, 0x00, 0x80, 0x7f]).unwrap();
        assert_eq!(s, vec![1, -1, i16::MIN]);
    }

    #[test]
    fn an_unknown_container_is_refused_in_words() {
        assert!(samples_of("ogg", &[0; 10]).is_err());
    }
}
