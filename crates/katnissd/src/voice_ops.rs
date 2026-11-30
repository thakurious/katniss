//! Katniss's voice (PLAN A17.11, D45): `voice_list`, the catalog with the chosen one marked, and `voice_preview`, which
//! says a line in any voice so the person can hear it before choosing (the setting itself is `assistant.voice`, changed
//! through `settings_set`). The voice is read from the saved settings on every call, so a change applies at once.
//! A preview is rendered by the sherpa-onnx TTS binary in `<data>/tts` and played with `pw-play`, or, for a Qwen persona,
//! streamed by the warm helper (`voice_warm`); one plays at a time,
//! and none while a call is being recorded (the sound would be in the recording and in the room, A17.5).

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use katniss_core::proto::Code;
use katniss_core::settings;
use katniss_core::voices::{self, Voice};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::Daemon;

static PLAYING: Mutex<Option<Child>> = Mutex::new(None);

pub fn chosen(d: &Daemon) -> &'static Voice {
    settings::load(&d.paths)
        .ok()
        .and_then(|c| voices::find(&c.assistant.voice))
        .or_else(|| voices::find(voices::DEFAULT))
        .expect("the default voice is in the catalog")
}

fn row(v: &Voice, current: &str) -> Value {
    let engine = match v.engine {
        voices::Engine::Supertonic(_) => "supertonic",
        voices::Engine::Qwen(_) => "qwen",
        voices::Engine::Phonon { .. } => "phonon",
    };
    json!({"id": v.id, "label": v.label, "engine": engine, "pitch_hz": v.pitch_hz, "clarity": v.clarity,
           "first_sound_ms": v.first_sound_ms, "current": v.id == current})
}

/// `voice_list {}`: `{voices, current, count, warm (the Qwen persona loaded now, if any), said}`.
pub fn list(d: &Daemon) -> OpResult {
    let current = chosen(d);
    let rows: Vec<Value> = voices::VOICES.iter().map(|v| row(v, current.id)).collect();
    Ok(
        json!({"voices": rows, "current": current.id, "count": rows.len(), "warm": crate::voice_warm::loaded(),
              "said": format!("{} voices. Katniss speaks as {} now.", rows.len(), current.label)}),
    )
}

/// Stops the preview that is playing, if any.
/// Whether a voice is still playing (a preview, or a line of the warm voice).
pub fn playing() -> bool {
    let rendered = PLAYING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
    rendered || crate::voice_warm::playing()
}

fn stop_playing() {
    crate::levels::speech_stop();
    if let Some(mut c) = PLAYING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// `voice_preview {voice?, text?}`: renders `text` (default: a Katniss sample) in `voice` (an id or a name as said;
/// default: the chosen one) and starts playing it; answers once it plays.
pub fn preview(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let named = p
        .get("voice")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    let voice = match p
        .get("voice")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        Some(said) => voices::by_name(said).ok_or_else(|| {
            (
                Code::BadRequest,
                format!(
                    "I don't have a voice called \u{201c}{said}\u{201d}. The voices are: {}.",
                    voices::LABELS.join(", ")
                ),
            )
        })?,
        None => chosen(d),
    };
    let text = p
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or(voices::SAMPLE);
    if text.chars().count() > 400 {
        return Err((
            Code::BadRequest,
            "A preview is at most 400 characters.".into(),
        ));
    }
    if crate::capture::get().recording() {
        return Err((
            Code::Busy,
            "A call is being recorded, so I won't play sound now.".into(),
        ));
    }
    let tts = voices::tts_dir(&d.paths.data_dir);
    let backup = voices::find(voices::BACKUP)
        .filter(|b| b.id != voice.id && voices::missing(b, &tts).is_empty());
    let mut voice = voice;
    let missing = voices::missing(voice, &tts);
    // Her own voice can't start (its files missing): the backup speaks (D54), unless a voice was asked for by name.
    if !missing.is_empty() && !named {
        if let Some(b) = backup {
            eprintln!(
                "katnissd: {} isn't installed; the backup voice speaks",
                voice.id
            );
            voice = b;
        }
    }
    let missing = voices::missing(voice, &tts);
    if !missing.is_empty() {
        return Err((
            Code::NotReady,
            format!(
                "The voice files aren't installed ({} missing, e.g. {}). Run {}.",
                missing.len(),
                missing[0].display(),
                match voice.engine {
                    voices::Engine::Qwen(_) => "native/qwen-tts.sh",
                    voices::Engine::Phonon { .. } => "native/phonon-tts.sh",
                    _ => "native/tts.sh",
                }
            ),
        ));
    }
    if voice.engine.gpu() || voices::warm(voice, &tts).is_some() {
        // A warm voice (a Phonon voice, a Qwen persona, or a sherpa voice with katniss-say): it answers once the first
        // audio plays.
        stop_playing();
        let mood = p.get("mood").and_then(Value::as_str);
        let spoken = crate::voice_warm::speak(voice, &tts, text, mood);
        let (voice, first_ms) = match (spoken, backup) {
            (Ok(ms), _) => (voice, ms),
            // Her voice failed (the GPU busy, a driver problem, its helper gone): the backup says it, so she is never
            // silent (D54).
            (Err(e), Some(b)) if !named => {
                eprintln!(
                    "katnissd: {} couldn't speak ({e}); the backup voice speaks",
                    voice.id
                );
                let ms = crate::voice_warm::speak(b, &tts, text, None)
                    .map_err(|e| (Code::Internal, format!("The voice couldn't speak: {e}")))?;
                (b, ms)
            }
            (Err(e), _) => return Err((Code::Internal, format!("The voice couldn't speak: {e}"))),
        };
        return Ok(
            json!({"voice": voice.id, "label": voice.label, "first_audio_ms": first_ms,
                         "said": format!("This is {}.", voice.label)}),
        );
    }
    stop_playing();
    crate::voice_warm::stop();
    let (out, rendered_ms) = render_file(d, voice, text, &d.paths.runtime_dir.join("voice"))?;
    play_file(&out)?;
    Ok(
        json!({"voice": voice.id, "label": voice.label, "rendered_ms": rendered_ms,
              "said": format!("This is {}.", voice.label)}),
    )
}

/// Renders `text` in a sherpa voice into a WAV in `dir` (written fresh); the file and the ms it took.
pub fn render_file(
    _d: &Daemon,
    voice: &Voice,
    text: &str,
    dir: &std::path::Path,
) -> Result<(std::path::PathBuf, u64), (Code, String)> {
    katniss_core::paths::ensure_private_dir(dir).map_err(|e| (Code::Internal, e.to_string()))?;
    let tts = voices::tts_dir(&_d.paths.data_dir);
    let r = voices::render(voice, &tts, text, dir);
    let _ = std::fs::remove_file(&r.out);
    let started = std::time::Instant::now();
    let mut cmd = Command::new(&r.bin);
    cmd.args(&r.args)
        .envs(r.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(if r.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        (
            Code::Internal,
            format!("can't run {}: {e}", r.bin.display()),
        )
    })?;
    if let (Some(input), Some(mut pipe)) = (r.stdin.as_deref(), child.stdin.take()) {
        use std::io::Write;
        let _ = pipe.write_all(input.as_bytes());
    }
    let done = child
        .wait_with_output()
        .map_err(|e| (Code::Internal, e.to_string()))?;
    if !done.status.success() || !r.out.exists() {
        let err = String::from_utf8_lossy(&done.stderr);
        return Err((
            Code::Internal,
            format!(
                "The voice couldn't render: {}",
                err.lines().last().unwrap_or("no output")
            ),
        ));
    }
    Ok((r.out, started.elapsed().as_millis() as u64))
}

/// Plays a WAV as her voice (one at a time: it replaces what was playing). In the live evaluation the "player" only
/// lasts as long as the audio would (`KATNISS_VOICE_SINK=discard`).
pub fn play_file(path: &std::path::Path) -> Result<(), (Code, String)> {
    stop_playing();
    crate::voice_warm::stop();
    let mut player = if crate::voice_warm::discard() {
        let mut c = Command::new("sleep");
        c.arg(format!("{:.3}", wav_secs(path).unwrap_or(1.0)));
        c
    } else {
        let mut c = Command::new("pw-play");
        c.arg(path);
        c
    };
    let child = player
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| (Code::Internal, format!("can't play: {e}")))?;
    *PLAYING.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
    crate::trace::ev(
        "voice",
        "clip",
        serde_json::json!({"file": path.file_name().map(|f| f.to_string_lossy().to_string()), "secs": wav_secs(path)}),
    );
    // Her light follows the clip as it is heard (A17.12).
    if let Some((samples, rate)) = std::fs::read(path)
        .ok()
        .and_then(|b| crate::levels::wav_samples(&b))
    {
        crate::levels::speech_clip(&samples, rate);
    }
    Ok(())
}

/// Plays a short sound beside her voice (an earcon): it doesn't stop or wait for what is playing. Nothing in the live
/// evaluation's discard mode.
pub fn chime(path: &std::path::Path) -> Result<(), String> {
    if crate::voice_warm::discard() {
        return Ok(());
    }
    Command::new("pw-play")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|mut c| {
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        })
        .map_err(|e| format!("can't play: {e}"))
}

/// How long a WAV file plays: its data size over its byte rate (the header's fields; sherpa writes plain PCM WAVs).
pub fn wav_secs(path: &std::path::Path) -> Option<f64> {
    let b = std::fs::read(path).ok()?;
    if b.len() < 44 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12;
    let mut byte_rate = 0u32;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let size = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        if id == b"fmt " && i + 20 <= b.len() {
            byte_rate = u32::from_le_bytes([b[i + 16], b[i + 17], b[i + 18], b[i + 19]]);
        }
        if id == b"data" {
            let n = size.min(b.len() - (i + 8));
            return (byte_rate > 0).then(|| n as f64 / f64::from(byte_rate));
        }
        i += 8 + size + (size & 1);
    }
    None
}

/// `voice_stop {}`: stops a preview that is playing.
pub fn stop() -> OpResult {
    stop_playing();
    crate::voice_warm::stop();
    Ok(json!({"said": "Stopped."}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;
    use katniss_core::config::Config;
    use katniss_core::paths::Paths;

    fn daemon(name: &str, config_toml: &str) -> Daemon {
        let root =
            std::env::temp_dir().join(format!("katnissd-voice-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::under(&root);
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(paths.config_file(), config_toml).unwrap();
        let conn = katniss_core::db::open(&paths.db_file()).unwrap();
        Daemon::new(
            paths,
            Config::default(),
            katniss_core::day::DayClock::new(
                chrono_tz::Asia::Kolkata,
                NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
            conn,
        )
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn the_list_marks_the_saved_voice_and_a_change_applies_at_once() {
        let d = daemon("list", "");
        let r = list(&d).unwrap();
        assert_eq!(r["current"], voices::DEFAULT);
        assert_eq!(r["count"], voices::VOICES.len());
        assert!(r["said"]
            .as_str()
            .unwrap()
            .contains("Delia (low, grounded, American)"));
        // Saved through Settings, read again on the next call: no restart.
        katniss_core::settings::set(&d.paths, "assistant.voice", "supertonic-4").unwrap();
        let r = list(&d).unwrap();
        assert_eq!(r["current"], "supertonic-4");
        let current: Vec<&Value> = r["voices"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["current"] == json!(true))
            .collect();
        assert_eq!(current.len(), 1);
        assert_eq!(
            current[0]["label"],
            "Supertonic (backup, works without the GPU)"
        );
    }

    #[test]
    fn a_preview_says_in_words_what_is_wrong() {
        let d = daemon("preview", "");
        let (code, msg) = preview(&d, &obj(json!({"voice": "nobody"}))).unwrap_err();
        assert_eq!(code, Code::BadRequest);
        assert!(msg.contains("Katniss (stoic, steady)"), "{msg}");
        let (code, msg) = preview(
            &d,
            &obj(json!({"voice": "supertonic", "text": "x".repeat(401)})),
        )
        .unwrap_err();
        assert_eq!(code, Code::BadRequest);
        assert!(msg.contains("400"), "{msg}");
        // No voice files under this test's data dir: it says what to install instead of failing to run.
        let (code, msg) = preview(&d, &obj(json!({"voice": "supertonic"}))).unwrap_err();
        assert_eq!(code, Code::NotReady);
        assert!(msg.contains("native/tts.sh"), "{msg}");
        assert_eq!(stop().unwrap()["said"], "Stopped.");
    }
}
