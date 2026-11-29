//! Katniss's voices (PLAN A17.11, D45): the catalog the `assistant.voice` setting chooses from, and how each one is
//! rendered. All local, all female, all clear (whisper heard the five test lines back at ≥ 89 %):
//! - twenty Qwen3-TTS personalities (spike S7): each designed from a description in words with the 1.7B VoiceDesign
//!   model (never cloned from a real person), spoken live by the 0.6B model in qwen3-tts.cpp on the Arc GPU
//!   (Apache-2.0 model, MIT runtime; `native/qwen-tts.sh` installs `<data>/tts/qwen`);
//! - Supertonic 3 (Supertone, MIT; fixed styles) and Pocket TTS (Kyutai, CC-BY-4.0; stock reference clips: VCTK
//!   CC-BY-4.0, a LibriVox reading) through one sherpa-onnx binary, D21's library (`native/tts.sh`, `<data>/tts`).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// A Supertonic 3 voice style (`--sid`).
    Supertonic(u32),
    /// A Pocket TTS stock voice: the reference clip `<tts>/pocket-voices/<name>.wav`.
    Pocket(&'static str),
    /// A Qwen3-TTS persona: the reference clip `<tts>/qwen/voices/<id>.wav`, spoken by the warm 0.6B model
    /// (`native/qwen-tts.sh`: qwen3-tts.cpp on the Arc GPU, D45).
    Qwen(&'static str),
    /// The same persona's reference clip, cloned by Chatterbox Turbo (`native/chatterbox-tts.sh`: chatterbox.cpp on
    /// the Arc GPU), which can also make a few non-verbal sounds written in the text ([`SOUNDS`]).
    Chatterbox(&'static str),
}

impl Engine {
    /// It runs on the GPU with one warm helper (rendering ahead would make a live line wait for it).
    pub fn gpu(self) -> bool {
        matches!(self, Engine::Qwen(_) | Engine::Chatterbox(_))
    }

    /// It can make the sounds of [`SOUNDS`] when they are written in the text.
    pub fn expressive(self) -> bool {
        matches!(self, Engine::Chatterbox(_))
    }
}

/// The speech styles she may give a sentence when it truly fits (Chatterbox Turbo's own style tags, the ones that suit a
/// calm work assistant; the human, 2026-11-29: "speech styles … when needed, only tastefully"). A styled sentence is
/// spoken by a Chatterbox clone of her own voice, rendered while the sentences before it play; her chosen voice
/// speaks everything else, so a style never makes her slower.
pub const STYLES: &[&str] = &["sarcastic", "happy", "whispering", "surprised"];

pub fn is_style(tag: &str) -> bool {
    STYLES.contains(&tag)
}

/// Chatterbox is installed (`native/chatterbox-tts.sh`): her styled sentences can be spoken.
pub fn styles_installed(tts: &Path) -> bool {
    let c = tts.join("chatterbox");
    c.join("bin/katniss-chatter").exists()
        && c.join("models/chatterbox-t3-turbo-q4_0.gguf").exists()
        && c.join("models/chatterbox-s3gen.gguf").exists()
}

/// The warm Chatterbox helper that speaks her styled sentences in the voice of `reference` (a clip of her own voice).
pub fn styler(tts: &Path, reference: &Path) -> Render {
    let c = tts.join("chatterbox");
    Render {
        bin: c.join("bin/katniss-chatter"),
        args: vec![
            c.join("models").display().to_string(),
            reference.display().to_string(),
            "-".into(),
            "4".into(),
        ],
        env: vec![(
            "LD_LIBRARY_PATH".into(),
            c.join("lib").display().to_string(),
        )],
        stdin: None,
        out: PathBuf::new(),
        needs: vec![c.join("bin/katniss-chatter"), reference.to_path_buf()],
    }
}

/// The clip a voice's styled sentences are cloned from: a Qwen persona's own reference, else `fallback` (a clip the
/// daemon renders once in the voice itself).
pub fn style_reference(voice: &Voice, tts: &Path, fallback: &Path) -> PathBuf {
    match voice.engine {
        Engine::Qwen(id) | Engine::Chatterbox(id) => {
            tts.join("qwen/voices").join(format!("{id}.wav"))
        }
        _ => fallback.to_path_buf(),
    }
}

/// The non-verbal sounds an expressive voice makes from a tag in the text (Chatterbox Turbo's own tags; a closed set
/// she may use sparingly, checked by the daemon, stripped for the other voices).
pub const SOUNDS: &[&str] = &["sigh", "chuckle", "laugh", "gasp", "clear throat"];

pub fn is_sound(tag: &str) -> bool {
    SOUNDS.contains(&tag)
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

/// The catalog: Qwen's twenty personas first (spike S7: designed in words with Qwen3-TTS VoiceDesign, spoken live by
/// the 0.6B model; first sound ≈ 0.75–1.0 s warm), then Supertonic and Pocket, deepest first within each.
pub const VOICES: &[Voice] = &[
    v(
        "qwen-stoic",
        "Katniss (stoic, steady)",
        Engine::Qwen("stoic"),
        211,
        93,
        968,
    ),
    v(
        "qwen-serious",
        "Mara (serious)",
        Engine::Qwen("serious"),
        155,
        93,
        766,
    ),
    v(
        "qwen-determined",
        "Freya (determined, fierce)",
        Engine::Qwen("determined"),
        252,
        93,
        956,
    ),
    v(
        "qwen-confident",
        "Rhea (confident, commanding)",
        Engine::Qwen("confident"),
        205,
        93,
        971,
    ),
    v(
        "qwen-calm",
        "Iris (calm, soothing)",
        Engine::Qwen("calm"),
        168,
        93,
        976,
    ),
    v(
        "qwen-warm",
        "Clara (warm, caring)",
        Engine::Qwen("warm"),
        190,
        93,
        968,
    ),
    v(
        "qwen-gentle",
        "Mei (gentle, soft-spoken)",
        Engine::Qwen("gentle"),
        281,
        93,
        948,
    ),
    v(
        "qwen-nurturing",
        "Asha (nurturing, Indian English)",
        Engine::Qwen("nurturing"),
        195,
        93,
        943,
    ),
    v(
        "qwen-emotional",
        "Lena (emotional, heartfelt)",
        Engine::Qwen("emotional"),
        235,
        93,
        771,
    ),
    v(
        "qwen-wistful",
        "Nora (wistful, melancholic)",
        Engine::Qwen("wistful"),
        203,
        93,
        970,
    ),
    v(
        "qwen-wise",
        "Eleanor (wise, older)",
        Engine::Qwen("wise"),
        122,
        93,
        958,
    ),
    v(
        "qwen-newsreader",
        "Grace (professional, crisp)",
        Engine::Qwen("newsreader"),
        246,
        96,
        949,
    ),
    v(
        "qwen-brisk",
        "Pia (brisk, efficient, Indian English)",
        Engine::Qwen("brisk"),
        281,
        96,
        958,
    ),
    v(
        "qwen-dry",
        "Tess (dry, sarcastic)",
        Engine::Qwen("dry"),
        246,
        91,
        971,
    ),
    v(
        "qwen-mysterious",
        "Raven (mysterious, husky)",
        Engine::Qwen("mysterious"),
        114,
        92,
        954,
    ),
    v(
        "qwen-cheerful",
        "Sunny (cheerful)",
        Engine::Qwen("cheerful"),
        291,
        93,
        752,
    ),
    v(
        "qwen-enthusiastic",
        "Zoe (enthusiastic)",
        Engine::Qwen("enthusiastic"),
        276,
        93,
        960,
    ),
    v(
        "qwen-bubbly",
        "Bella (bubbly)",
        Engine::Qwen("bubbly"),
        262,
        93,
        963,
    ),
    v(
        "qwen-playful",
        "Kiki (playful, teasing)",
        Engine::Qwen("playful"),
        242,
        93,
        956,
    ),
    v(
        "qwen-quirky",
        "Pip (quirky)",
        Engine::Qwen("quirky"),
        296,
        93,
        981,
    ),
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
    "qwen-stoic",
    "qwen-serious",
    "qwen-determined",
    "qwen-confident",
    "qwen-calm",
    "qwen-warm",
    "qwen-gentle",
    "qwen-nurturing",
    "qwen-emotional",
    "qwen-wistful",
    "qwen-wise",
    "qwen-newsreader",
    "qwen-brisk",
    "qwen-dry",
    "qwen-mysterious",
    "qwen-cheerful",
    "qwen-enthusiastic",
    "qwen-bubbly",
    "qwen-playful",
    "qwen-quirky",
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
    "Katniss (stoic, steady)",
    "Mara (serious)",
    "Freya (determined, fierce)",
    "Rhea (confident, commanding)",
    "Iris (calm, soothing)",
    "Clara (warm, caring)",
    "Mei (gentle, soft-spoken)",
    "Asha (nurturing, Indian English)",
    "Lena (emotional, heartfelt)",
    "Nora (wistful, melancholic)",
    "Eleanor (wise, older)",
    "Grace (professional, crisp)",
    "Pia (brisk, efficient, Indian English)",
    "Tess (dry, sarcastic)",
    "Raven (mysterious, husky)",
    "Sunny (cheerful)",
    "Zoe (enthusiastic)",
    "Bella (bubbly)",
    "Kiki (playful, teasing)",
    "Pip (quirky)",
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

/// The closed set of moods she may put on a spoken part (stage 2 of `docs/research/making-katniss-sound-human`):
/// the daemon checks and strips them, and a Qwen persona's emotion bank has a take for each it was rendered with.
pub const MOODS: &[&str] = &[
    "calm",
    "pleased",
    "concerned",
    "apologetic",
    "brisk",
    "warm",
];

pub fn is_mood(m: &str) -> bool {
    MOODS.contains(&m)
}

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
            // "Katniss" means the plain voice; "Katniss expressive" (or "expressive") the clone that can sigh.
            let plain: Vec<&Voice> = hits
                .iter()
                .copied()
                .filter(|v| !v.engine.expressive())
                .collect();
            if hits.len() == 1 {
                Some(hits[0])
            } else if plain.len() == 1 && !s.contains("expressive") {
                Some(plain[0])
            } else {
                None
            }
        })
}

/// Where the TTS files are: `<data>/tts`.
pub fn tts_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("tts")
}

pub const SUPERTONIC: &str = "supertonic-3-int8";
pub const POCKET: &str = "pocket-int8";

/// How to render one line: the program, its arguments and environment, what goes to its stdin, the WAV it
/// writes, and the files it needs (so a preview can say what to install instead of failing).
#[derive(Debug, Clone)]
pub struct Render {
    pub bin: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub stdin: Option<String>,
    pub out: PathBuf,
    pub needs: Vec<PathBuf>,
}

/// Qwen's sampling temperature: lower keeps a persona's character steady from line to line (S6).
pub const QWEN_TEMPERATURE: &str = "0.6";

/// The warm helper for `voice`, when it is installed: the models load once and lines stream out (stdin lines in,
/// length-prefixed f32 PCM out, a zero length after each line). Qwen personas: `qwen/bin/katniss-tts`; Supertonic and
/// Pocket: `bin/katniss-say` (native/katniss-say.c), else `None` (they render line by line, cold).
pub fn warm(voice: &Voice, tts: &Path) -> Option<Render> {
    if let Engine::Chatterbox(_) = voice.engine {
        let mut r = render(voice, tts, "", Path::new("/"));
        r.args[2] = "-".into();
        return Some(r);
    }
    if let Engine::Qwen(id) = voice.engine {
        let mut r = render(voice, tts, "", Path::new("/"));
        r.args[2] = "-".into();
        // The persona's emotion bank, when it has one (stage 2): `@<mood>\t<text>` picks a take per line.
        let bank = tts.join("qwen/voices").join(id);
        if bank.is_dir() {
            r.args.push(bank.display().to_string());
        }
        return Some(r);
    }
    let bin = tts.join("bin/katniss-say");
    if !bin.exists() {
        return None;
    }
    let (engine, dir, v) = match voice.engine {
        Engine::Supertonic(sid) => ("supertonic", tts.join(SUPERTONIC), sid.to_string()),
        Engine::Pocket(name) => (
            "pocket",
            tts.join(POCKET),
            tts.join("pocket-voices")
                .join(format!("{name}.wav"))
                .display()
                .to_string(),
        ),
        Engine::Qwen(_) | Engine::Chatterbox(_) => unreachable!("handled above"),
    };
    Some(Render {
        bin: bin.clone(),
        args: vec![
            engine.into(),
            dir.display().to_string(),
            v,
            "-".into(),
            "4".into(),
        ],
        env: vec![(
            "LD_LIBRARY_PATH".into(),
            tts.join("lib").display().to_string(),
        )],
        stdin: None,
        out: PathBuf::new(),
        needs: vec![bin],
    })
}

/// How to say `text` in `voice`, writing into `dir`.
pub fn render(voice: &Voice, tts: &Path, text: &str, dir: &Path) -> Render {
    if let Engine::Chatterbox(id) = voice.engine {
        let c = tts.join("chatterbox");
        let models = c.join("models");
        let reference = tts.join("qwen/voices").join(format!("{id}.wav"));
        let line = text.replace(['\n', '\r'], " ");
        return Render {
            bin: c.join("bin/katniss-chatter"),
            args: vec![
                models.display().to_string(),
                reference.display().to_string(),
                dir.join("preview-").display().to_string(),
                "4".into(),
            ],
            env: vec![(
                "LD_LIBRARY_PATH".into(),
                c.join("lib").display().to_string(),
            )],
            stdin: Some(format!("{line}\nexit\n")),
            out: dir.join("preview-0.wav"),
            needs: vec![
                c.join("bin/katniss-chatter"),
                models.join("chatterbox-t3-turbo-q4_0.gguf"),
                models.join("chatterbox-s3gen.gguf"),
                reference,
            ],
        };
    }
    if let Engine::Qwen(id) = voice.engine {
        let q = tts.join("qwen");
        let models = q.join("models");
        let reference = q.join("voices").join(format!("{id}.wav"));
        let line = text.replace(['\n', '\r'], " ");
        return Render {
            bin: q.join("bin/katniss-tts"),
            args: vec![
                models.display().to_string(),
                reference.display().to_string(),
                dir.join("preview-").display().to_string(),
                "8".into(),
                QWEN_TEMPERATURE.into(),
            ],
            env: vec![
                (
                    "LD_LIBRARY_PATH".into(),
                    q.join("lib").display().to_string(),
                ),
                // A 1 s first chunk: first audio ≈ 0.75 s warm and never behind real time (S6).
                ("QWEN3_TTS_STREAM_CHUNK_FRAMES".into(), "12".into()),
                // The library's floor (default 48): streaming at ≈ 1.0 x real time instead of ≈ 1.15 x (S7).
                ("QWEN3_TTS_STREAM_CONTEXT_FRAMES".into(), "12".into()),
            ],
            stdin: Some(format!("{line}\nexit\n")),
            out: dir.join("preview-0.wav"),
            needs: vec![
                q.join("bin/katniss-tts"),
                models.join("qwen3-tts-0.6b-q8_0.gguf"),
                models.join("qwen3-tts-tokenizer-f16.gguf"),
                reference,
            ],
        };
    }
    let bin = tts.join("bin/sherpa-onnx-offline-tts");
    let file = |sub: &str, f: &str| tts.join(sub).join(f);
    let (files, mut args): (Vec<(&str, PathBuf)>, Vec<String>) = match voice.engine {
        Engine::Supertonic(sid) => (
            vec![
                (
                    "supertonic-duration-predictor",
                    file(SUPERTONIC, "duration_predictor.int8.onnx"),
                ),
                (
                    "supertonic-text-encoder",
                    file(SUPERTONIC, "text_encoder.int8.onnx"),
                ),
                (
                    "supertonic-vector-estimator",
                    file(SUPERTONIC, "vector_estimator.int8.onnx"),
                ),
                ("supertonic-vocoder", file(SUPERTONIC, "vocoder.int8.onnx")),
                ("supertonic-tts-json", file(SUPERTONIC, "tts.json")),
                (
                    "supertonic-unicode-indexer",
                    file(SUPERTONIC, "unicode_indexer.bin"),
                ),
                ("supertonic-voice-style", file(SUPERTONIC, "voice.bin")),
            ],
            vec!["--lang=en".into(), format!("--sid={sid}")],
        ),
        Engine::Pocket(name) => (
            vec![
                ("pocket-lm-flow", file(POCKET, "lm_flow.int8.onnx")),
                ("pocket-lm-main", file(POCKET, "lm_main.int8.onnx")),
                ("pocket-encoder", file(POCKET, "encoder.onnx")),
                ("pocket-decoder", file(POCKET, "decoder.int8.onnx")),
                (
                    "pocket-text-conditioner",
                    file(POCKET, "text_conditioner.onnx"),
                ),
                ("pocket-vocab-json", file(POCKET, "vocab.json")),
                (
                    "pocket-token-scores-json",
                    file(POCKET, "token_scores.json"),
                ),
                (
                    "reference-audio",
                    file("pocket-voices", &format!("{name}.wav")),
                ),
            ],
            vec![],
        ),
        Engine::Qwen(_) | Engine::Chatterbox(_) => unreachable!("handled above"),
    };
    let out = dir.join("preview.wav");
    let mut all: Vec<String> = files
        .iter()
        .map(|(k, f)| format!("--{k}={}", f.display()))
        .collect();
    all.append(&mut args);
    all.push("--num-threads=4".into());
    all.push(format!("--output-filename={}", out.display()));
    all.push(text.to_string());
    let needs = std::iter::once(bin.clone())
        .chain(files.into_iter().map(|(_, f)| f))
        .collect();
    Render {
        bin,
        args: all,
        env: vec![],
        stdin: None,
        out,
        needs,
    }
}

/// The files a voice needs that are missing.
pub fn missing(voice: &Voice, tts: &Path) -> Vec<PathBuf> {
    render(voice, tts, "x", Path::new("/tmp"))
        .needs
        .into_iter()
        .filter(|p| !p.exists())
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
        assert_eq!(by_name("katniss").map(|v| v.id), Some("qwen-stoic"));
        assert_eq!(
            by_name("Tess (dry, sarcastic)").map(|v| v.id),
            Some("qwen-dry")
        );
        assert_eq!(
            VOICES
                .iter()
                .filter(|v| matches!(v.engine, Engine::Qwen(_)))
                .count(),
            20
        );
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
        let r = render(find("supertonic-2").unwrap(), tts, "Hi.", Path::new("/o"));
        assert_eq!(r.bin, Path::new("/t/bin/sherpa-onnx-offline-tts"));
        assert!(r.args.contains(&"--sid=2".to_string()));
        assert!(r
            .args
            .iter()
            .any(|x| x == "--supertonic-voice-style=/t/supertonic-3-int8/voice.bin"));
        assert_eq!(r.args.last().unwrap(), "Hi.");
        assert_eq!(r.out, Path::new("/o/preview.wav"));
        assert!(r.stdin.is_none());
        let r = render(find("pocket-vera").unwrap(), tts, "Hi.", Path::new("/o"));
        assert!(r
            .args
            .iter()
            .any(|x| x == "--reference-audio=/t/pocket-voices/vera.wav"));
        assert!(r
            .needs
            .contains(&PathBuf::from("/t/pocket-voices/vera.wav")));
        assert!(!missing(find("pocket-vera").unwrap(), tts).is_empty());
        let q = Voice {
            engine: Engine::Qwen("stoic"),
            ..*find("pocket-vera").unwrap()
        };
        let r = render(&q, tts, "Hi.\nThere.", Path::new("/o"));
        assert_eq!(r.bin, Path::new("/t/qwen/bin/katniss-tts"));
        assert_eq!(r.args[1], "/t/qwen/voices/stoic.wav");
        assert_eq!(
            r.stdin.as_deref(),
            Some("Hi. There.\nexit\n"),
            "one line, then exit"
        );
        assert_eq!(r.out, Path::new("/o/preview-0.wav"));
        assert!(r
            .env
            .iter()
            .any(|(k, v)| k == "LD_LIBRARY_PATH" && v == "/t/qwen/lib"));
    }
}
