//! Katniss's voice (PLAN A17.11, D45): `voice_list`, the catalog with the chosen one marked, and `voice_preview`, which
//! says a line in any voice so the person can hear it before choosing (the setting itself is `assistant.voice`, changed
//! through `settings_set`). The voice is read from the saved settings on every call, so a change applies at once.
//! A preview is rendered by the sherpa-onnx TTS binary in `<data>/tts` and played with `pw-play`; one plays at a time,
//! and none while a call is being recorded (the sound would be in the recording and in the room, A17.5).

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use almanac_core::proto::Code;
use almanac_core::settings;
use almanac_core::voices::{self, Voice};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::Daemon;

static PLAYING: Mutex<Option<Child>> = Mutex::new(None);

fn chosen(d: &Daemon) -> &'static Voice {
    settings::load(&d.paths)
        .ok()
        .and_then(|c| voices::find(&c.assistant.voice))
        .or_else(|| voices::find(voices::DEFAULT))
        .expect("the default voice is in the catalog")
}

fn row(v: &Voice, current: &str) -> Value {
    let engine = match v.engine {
        voices::Engine::Supertonic(_) => "supertonic",
        voices::Engine::Pocket(_) => "pocket",
    };
    json!({"id": v.id, "label": v.label, "engine": engine, "pitch_hz": v.pitch_hz, "clarity": v.clarity,
           "first_sound_ms": v.first_sound_ms, "current": v.id == current})
}

/// `voice_list {}`: `{voices, current, count, said}`.
pub fn list(d: &Daemon) -> OpResult {
    let current = chosen(d);
    let rows: Vec<Value> = voices::VOICES.iter().map(|v| row(v, current.id)).collect();
    Ok(
        json!({"voices": rows, "current": current.id, "count": rows.len(),
              "said": format!("{} voices. Katniss speaks as {} now.", rows.len(), current.label)}),
    )
}

/// Stops the preview that is playing, if any.
fn stop_playing() {
    if let Some(mut c) = PLAYING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// `voice_preview {voice?, text?}`: renders `text` (default: a Katniss sample) in `voice` (an id or a name as said;
/// default: the chosen one) and starts playing it; answers once it plays.
pub fn preview(d: &Daemon, p: &Map<String, Value>) -> OpResult {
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
    let missing = voices::missing(voice, &tts);
    if !missing.is_empty() {
        return Err((
            Code::NotReady,
            format!(
                "The voice files aren't installed ({} missing, e.g. {}). Run native/tts.sh.",
                missing.len(),
                missing[0].display()
            ),
        ));
    }
    let dir = d.paths.runtime_dir.join("voice");
    almanac_core::paths::ensure_private_dir(&dir).map_err(|e| (Code::Internal, e.to_string()))?;
    let out = dir.join("preview.wav");
    stop_playing();
    let (bin, args) = voices::command(voice, &tts, text, &out);
    let started = std::time::Instant::now();
    let r = Command::new(&bin)
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| (Code::Internal, format!("can't run {}: {e}", bin.display())))?;
    if !r.status.success() || !out.exists() {
        let err = String::from_utf8_lossy(&r.stderr);
        return Err((
            Code::Internal,
            format!(
                "The voice couldn't render: {}",
                err.lines().last().unwrap_or("no output")
            ),
        ));
    }
    let rendered_ms = started.elapsed().as_millis() as u64;
    let child = Command::new("pw-play")
        .arg(&out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| (Code::Internal, format!("can't play the preview: {e}")))?;
    *PLAYING.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);
    Ok(
        json!({"voice": voice.id, "label": voice.label, "rendered_ms": rendered_ms,
              "said": format!("This is {}.", voice.label)}),
    )
}

/// `voice_stop {}`: stops a preview that is playing.
pub fn stop() -> OpResult {
    stop_playing();
    Ok(json!({"said": "Stopped."}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use almanac_core::config::Config;
    use almanac_core::paths::Paths;
    use chrono::NaiveTime;

    fn daemon(name: &str, config_toml: &str) -> Daemon {
        let root =
            std::env::temp_dir().join(format!("almanacd-voice-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::under(&root);
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(paths.config_file(), config_toml).unwrap();
        let conn = almanac_core::db::open(&paths.db_file()).unwrap();
        Daemon::new(
            paths,
            Config::default(),
            almanac_core::day::DayClock::new(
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
            .contains("Supertonic, low and even"));
        // Saved through Settings, read again on the next call: no restart.
        almanac_core::settings::set(&d.paths, "assistant.voice", "pocket-vera").unwrap();
        let r = list(&d).unwrap();
        assert_eq!(r["current"], "pocket-vera");
        let current: Vec<&Value> = r["voices"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["current"] == json!(true))
            .collect();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0]["label"], "Pocket, Vera");
    }

    #[test]
    fn a_preview_says_in_words_what_is_wrong() {
        let d = daemon("preview", "");
        let (code, msg) = preview(&d, &obj(json!({"voice": "nobody"}))).unwrap_err();
        assert_eq!(code, Code::BadRequest);
        assert!(msg.contains("Pocket, Vera"), "{msg}");
        let (code, msg) =
            preview(&d, &obj(json!({"voice": "vera", "text": "x".repeat(401)}))).unwrap_err();
        assert_eq!(code, Code::BadRequest);
        assert!(msg.contains("400"), "{msg}");
        // No voice files under this test's data dir: it says what to install instead of failing to run.
        let (code, msg) = preview(&d, &obj(json!({"voice": "vera"}))).unwrap_err();
        assert_eq!(code, Code::NotReady);
        assert!(msg.contains("native/tts.sh"), "{msg}");
        assert_eq!(stop().unwrap()["said"], "Stopped.");
    }
}
