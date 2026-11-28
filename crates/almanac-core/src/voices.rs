//! Katniss's voices (PLAN A17.11, D45): the catalog the `assistant.voice` setting chooses from, and how each one is
//! rendered. Only the clearest of spike S6 are here (whisper heard the five test lines back at ≥ 89 %), all female,
//! all local, all through one sherpa-onnx binary (D21's library, the TTS build) with no new dependency:
//! Supertonic 3 (Supertone, MIT; fixed styles) and Pocket TTS (Kyutai, CC-BY-4.0; the voice comes from a stock
//! reference clip: VCTK CC-BY-4.0, LibriVox public domain). The model files live in `<data>/tts/` (`native/tts.sh`).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// A Supertonic 3 voice style (`--sid`).
    Supertonic(u32),
    /// A Pocket TTS stock voice: the reference clip `<tts>/pocket-voices/<name>.wav`.
    Pocket(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub struct Voice {
    pub id: &'static str,
    /// How Settings and the assistant name it.
    pub label: &'static str,
    pub engine: Engine,
    /// Median pitch of the test lines, Hz (lower is deeper).
    pub pitch_hz: u16,
    /// How much of the five test lines whisper heard back right, %.
    pub clarity: u8,
    /// Warm time to the first sound of a short line, ms (spike S6).
    pub first_sound_ms: u16,
}

const fn v(
    id: &'static str,
    label: &'static str,
    engine: Engine,
    pitch_hz: u16,
    clarity: u8,
    first_sound_ms: u16,
) -> Voice {
    Voice {
        id,
        label,
        engine,
        pitch_hz,
        clarity,
        first_sound_ms,
    }
}

/// The catalog, deepest first within each engine.
pub const VOICES: &[Voice] = &[
    v(
        "supertonic-4",
        "Supertonic, low and even",
        Engine::Supertonic(4),
        163,
        94,
        380,
    ),
    v(
        "supertonic-2",
        "Supertonic, low",
        Engine::Supertonic(2),
        170,
        93,
        400,
    ),
    v(
        "supertonic-0",
        "Supertonic, mid",
        Engine::Supertonic(0),
        190,
        96,
        460,
    ),
    v(
        "supertonic-3",
        "Supertonic, mid and steady",
        Engine::Supertonic(3),
        200,
        94,
        470,
    ),
    v(
        "supertonic-1",
        "Supertonic, bright",
        Engine::Supertonic(1),
        211,
        96,
        400,
    ),
    v(
        "pocket-vera",
        "Pocket, Vera",
        Engine::Pocket("vera"),
        174,
        93,
        800,
    ),
    v(
        "pocket-caro_davy",
        "Pocket, Caro",
        Engine::Pocket("caro_davy"),
        180,
        89,
        280,
    ),
    v(
        "pocket-anna",
        "Pocket, Anna",
        Engine::Pocket("anna"),
        186,
        89,
        1570,
    ),
    v(
        "pocket-eve",
        "Pocket, Eve",
        Engine::Pocket("eve"),
        192,
        89,
        1590,
    ),
    v(
        "pocket-azelma",
        "Pocket, Azelma",
        Engine::Pocket("azelma"),
        194,
        91,
        1230,
    ),
];

/// The ids, in catalog order: the setting's choices (kept equal to [`VOICES`] by a test).
pub const IDS: &[&str] = &[
    "supertonic-4",
    "supertonic-2",
    "supertonic-0",
    "supertonic-3",
    "supertonic-1",
    "pocket-vera",
    "pocket-caro_davy",
    "pocket-anna",
    "pocket-eve",
    "pocket-azelma",
];

/// The labels, in the same order (the setting's choice labels).
pub const LABELS: &[&str] = &[
    "Supertonic, low and even",
    "Supertonic, low",
    "Supertonic, mid",
    "Supertonic, mid and steady",
    "Supertonic, bright",
    "Pocket, Vera",
    "Pocket, Caro",
    "Pocket, Anna",
    "Pocket, Eve",
    "Pocket, Azelma",
];

pub const DEFAULT: &str = "supertonic-4";

/// What a preview says when no text is given: one line of each kind Katniss speaks.
pub const SAMPLE: &str =
    "On it. Robin flagged three things today, and I've drafted the ticket. Send it?";

pub fn find(id: &str) -> Option<&'static Voice> {
    VOICES.iter().find(|v| v.id == id)
}

/// A voice named the way a person would say it: its id, its label, or a word of it ("vera", "low and even").
pub fn by_name(said: &str) -> Option<&'static Voice> {
    let s = said.trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    find(&s)
        .or_else(|| VOICES.iter().find(|v| v.label.to_lowercase() == s))
        .or_else(|| {
            let hits: Vec<&Voice> = VOICES
                .iter()
                .filter(|v| v.label.to_lowercase().contains(&s) || v.id.contains(&s))
                .collect();
            (hits.len() == 1).then(|| hits[0])
        })
}

/// Where the TTS files are: `<data>/tts`.
pub fn tts_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("tts")
}

pub const SUPERTONIC: &str = "supertonic-3-int8";
pub const POCKET: &str = "pocket-int8";

/// The sherpa-onnx binary and its arguments to render `text` in `voice` into `out` (a WAV).
pub fn command(voice: &Voice, tts: &Path, text: &str, out: &Path) -> (PathBuf, Vec<String>) {
    let bin = tts.join("bin/sherpa-onnx-offline-tts");
    let p = |sub: &str, f: &str| tts.join(sub).join(f).display().to_string();
    let mut args: Vec<String> = match voice.engine {
        Engine::Supertonic(sid) => vec![
            format!(
                "--supertonic-duration-predictor={}",
                p(SUPERTONIC, "duration_predictor.int8.onnx")
            ),
            format!(
                "--supertonic-text-encoder={}",
                p(SUPERTONIC, "text_encoder.int8.onnx")
            ),
            format!(
                "--supertonic-vector-estimator={}",
                p(SUPERTONIC, "vector_estimator.int8.onnx")
            ),
            format!(
                "--supertonic-vocoder={}",
                p(SUPERTONIC, "vocoder.int8.onnx")
            ),
            format!("--supertonic-tts-json={}", p(SUPERTONIC, "tts.json")),
            format!(
                "--supertonic-unicode-indexer={}",
                p(SUPERTONIC, "unicode_indexer.bin")
            ),
            format!("--supertonic-voice-style={}", p(SUPERTONIC, "voice.bin")),
            "--lang=en".into(),
            format!("--sid={sid}"),
        ],
        Engine::Pocket(name) => vec![
            format!("--pocket-lm-flow={}", p(POCKET, "lm_flow.int8.onnx")),
            format!("--pocket-lm-main={}", p(POCKET, "lm_main.int8.onnx")),
            format!("--pocket-encoder={}", p(POCKET, "encoder.onnx")),
            format!("--pocket-decoder={}", p(POCKET, "decoder.int8.onnx")),
            format!(
                "--pocket-text-conditioner={}",
                p(POCKET, "text_conditioner.onnx")
            ),
            format!("--pocket-vocab-json={}", p(POCKET, "vocab.json")),
            format!(
                "--pocket-token-scores-json={}",
                p(POCKET, "token_scores.json")
            ),
            format!(
                "--reference-audio={}",
                p("pocket-voices", &format!("{name}.wav"))
            ),
        ],
    };
    args.push("--num-threads=4".into());
    args.push(format!("--output-filename={}", out.display()));
    args.push(text.to_string());
    (bin, args)
}

/// The files a voice needs that are missing, so a preview can say what to install instead of failing.
pub fn missing(voice: &Voice, tts: &Path) -> Vec<PathBuf> {
    let (bin, args) = command(voice, tts, "x", Path::new("/dev/null"));
    std::iter::once(bin)
        .chain(
            args.iter()
                .filter_map(|a| a.split_once('=').map(|(_, v)| PathBuf::from(v)))
                .filter(|p| p.is_absolute() && p.extension().is_some()),
        )
        .filter(|p| p != Path::new("/dev/null") && !p.exists())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_labels_follow_the_catalog() {
        let ids: Vec<&str> = VOICES.iter().map(|v| v.id).collect();
        let labels: Vec<&str> = VOICES.iter().map(|v| v.label).collect();
        assert_eq!(ids, IDS);
        assert_eq!(labels, LABELS);
        assert!(find(DEFAULT).is_some());
        let mut seen = std::collections::HashSet::new();
        assert!(VOICES.iter().all(|v| seen.insert(v.id)), "ids are unique");
        assert!(
            VOICES.iter().all(|v| v.clarity >= 89),
            "only the clearest are offered"
        );
    }

    #[test]
    fn a_voice_is_found_by_how_it_is_said() {
        assert_eq!(by_name("vera").map(|v| v.id), Some("pocket-vera"));
        assert_eq!(by_name("Low and even").map(|v| v.id), Some("supertonic-4"));
        assert_eq!(by_name("supertonic-1").map(|v| v.id), Some("supertonic-1"));
        assert_eq!(
            by_name("supertonic").map(|v| v.id),
            None,
            "five match: ambiguous"
        );
        assert!(by_name("nobody").is_none());
    }

    #[test]
    fn each_engine_gets_its_own_arguments() {
        let tts = Path::new("/t");
        let (bin, a) = command(
            find("supertonic-2").unwrap(),
            tts,
            "Hi.",
            Path::new("/o.wav"),
        );
        assert_eq!(bin, Path::new("/t/bin/sherpa-onnx-offline-tts"));
        assert!(a.contains(&"--sid=2".to_string()));
        assert!(a
            .iter()
            .any(|x| x == "--supertonic-voice-style=/t/supertonic-3-int8/voice.bin"));
        assert_eq!(a.last().unwrap(), "Hi.");
        let (_, a) = command(
            find("pocket-vera").unwrap(),
            tts,
            "Hi.",
            Path::new("/o.wav"),
        );
        assert!(a
            .iter()
            .any(|x| x == "--reference-audio=/t/pocket-voices/vera.wav"));
        assert!(a.iter().any(|x| x == "--output-filename=/o.wav"));
        assert!(!missing(find("pocket-vera").unwrap(), tts).is_empty());
    }
}
