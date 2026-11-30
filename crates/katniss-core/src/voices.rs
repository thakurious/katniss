//! Katniss's voices (PLAN A17.11, D45, D63): the catalog the `assistant.voice` setting chooses from, and how each one
//! is rendered. All local and clear (whisper heard the five test lines back at ≥ 89 %):
//! - Gradium's Phonon voices (D63, the default: Delia): the 31m English model on the CPU through `katniss-phonon`
//!   (`native/phonon-tts.sh`, `<data>/tts/phonon`; Apache-2.0 model and voices, MIT/Apache runtime), first audio in tens
//!   of ms and ~12 x faster than real time on two cores, so she starts at once and never runs dry. "Delia, with
//!   emotion" adds sounds ([sigh], [laugh], … from a bank rendered once) and styled sentences (Chatterbox, cloned from
//!   a clip of Delia);
//! - twenty Qwen3-TTS personalities (spike S7): each designed from a description in words with the 1.7B VoiceDesign
//!   model (never cloned from a real person), spoken live by the 0.6B model in qwen3-tts.cpp on the Arc GPU
//!   (Apache-2.0 model, MIT runtime; `native/qwen-tts.sh` installs `<data>/tts/qwen`);
//! - one Supertonic 3 voice (Supertone, MIT) as the backup that needs no GPU (D54: the human chose Qwen's personalities
//!   only, with one basic Supertonic backup), through sherpa-onnx, D21's library (`native/tts.sh`, `<data>/tts`). It also
//!   speaks when a Qwen voice can't start (the GPU busy or its files missing), so she is never silent.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// A Supertonic 3 voice style (`--sid`).
    Supertonic(u32),
    /// A Qwen3-TTS persona: the reference clip `<tts>/qwen/voices/<id>.wav`, spoken by the warm 0.6B model
    /// (`native/qwen-tts.sh`: qwen3-tts.cpp on the Arc GPU, D45).
    Qwen(&'static str),
    /// A Phonon voice: `<tts>/phonon/voices/<voice>.safetensors`, spoken by `katniss-phonon` on the CPU (D63). With
    /// `emotion`, her sounds and styled sentences are spoken too (a sound bank, and Chatterbox cloned from
    /// `<voice>.wav`).
    Phonon { voice: &'static str, emotion: bool },
}

impl Engine {
    /// It runs on the GPU with one warm helper (rendering ahead would make a live line wait for it).
    pub fn gpu(self) -> bool {
        matches!(self, Engine::Qwen(_))
    }

    /// How much longer than real time its warm helper takes to make speech (the cushion a streamed line is given
    /// before it plays), and the margin on top. Qwen: 1.03-1.05 x on the Arc GPU, 1.2 s (A17.11); Phonon: ~0.08 x
    /// on two cores, no cushion (D63: a cushion would only be silence before her first word).
    pub fn pace(self) -> (f64, f64) {
        match self {
            Engine::Phonon { .. } => (0.3, 0.0),
            _ => (1.05, 1.2),
        }
    }
}

/// The speech styles she may give a sentence when it truly fits (Chatterbox Turbo's own style tags, the ones that suit a
/// calm work assistant; the human, 2026-11-29: "speech styles … when needed, only tastefully"). A styled sentence is
/// spoken by a Chatterbox clone of her own voice, rendered while the sentences before it play; her chosen voice
/// speaks everything else, so a style never makes her slower.
pub const STYLES: &[&str] = &[
    "sarcastic",
    "happy",
    "whispering",
    "surprised",
    "angry",
    "fear",
    "dramatic",
    "concerned",
];

/// The styles the Chatterbox style voice knows (its own tags); `concerned` is spoken only by a mood voice (D63 (5)).
pub const STYLER_TAGS: &[&str] = &[
    "sarcastic",
    "happy",
    "whispering",
    "surprised",
    "angry",
    "fear",
    "dramatic",
];

/// The folder of a voice's mood voices (`<mood>.safetensors`, D63 (5)): the same person in a mood, made once from a
/// clip the person approved, spoken by the warm helper at once. For the voices "with emotion".
pub fn mood_dir(voice: &Voice, tts: &Path) -> Option<PathBuf> {
    match voice.engine {
        Engine::Phonon {
            voice,
            emotion: true,
        } => Some(tts.join("phonon/moods").join(voice)),
        _ => None,
    }
}

/// Whether `style` is spoken at once by a mood voice of `voice` (no rendering ahead, any sentence).
pub fn instant_style(voice: &Voice, tts: &Path, style: &str) -> bool {
    is_style(style)
        && mood_dir(voice, tts).is_some_and(|d| d.join(format!("{style}.safetensors")).is_file())
}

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

/// The clip a voice's styled sentences are cloned from: a Qwen persona's own reference, or a Phonon voice's own clip
/// for the voice "with emotion" (D63). The plain Phonon voices and the Supertonic backup have none.
pub fn style_reference(voice: &Voice, tts: &Path) -> Option<PathBuf> {
    match voice.engine {
        Engine::Qwen(id) => Some(tts.join("qwen/voices").join(format!("{id}.wav"))),
        Engine::Phonon {
            voice,
            emotion: true,
        } => Some(tts.join("phonon/voices").join(format!("{voice}.wav"))),
        Engine::Phonon { .. } | Engine::Supertonic(_) => None,
    }
}

/// Non-verbal sound tags (Chatterbox Turbo's own). A voice "with emotion" plays them from its sound bank, at once
/// (D63); every other voice never says them (the human, D54: not worth the speed), they are stripped.
pub const SOUNDS: &[&str] = &["sigh", "chuckle", "laugh", "gasp", "groan", "clear throat"];

/// The folder of ready-made sound clips a voice plays (`<sound>-<n>.wav`, made once by `scripts/a27-sound-bank.py`
/// with Chatterbox cloned from the voice's own clip), for the voices "with emotion" that have one.
pub fn sound_bank(voice: &Voice, tts: &Path) -> Option<PathBuf> {
    match voice.engine {
        Engine::Phonon {
            voice,
            emotion: true,
        } => Some(tts.join("phonon/sounds").join(voice)),
        _ => None,
    }
}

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

/// The catalog: Gradium's English Phonon voices first (D63; measured by `scripts/a27-phonon-voices.py`: first audio
/// 21-41 ms on two cores, whisper clarity 95-100 %), Delia and Delia "with emotion" leading, then the women, the men and
/// Gradium's character voices; then Qwen's twenty personas (spike S7: designed in words with Qwen3-TTS VoiceDesign,
/// spoken live by the 0.6B model on the GPU; first sound ≈ 0.75–1.0 s warm), then the one Supertonic backup (D54).
pub const VOICES: &[Voice] = &[
    v(
        "phonon-delia",
        "Delia (low, grounded, American)",
        Engine::Phonon {
            voice: "delia",
            emotion: false,
        },
        163,
        100,
        23,
    ),
    v(
        "phonon-delia-emotion",
        "Delia, with emotion (sounds and moods)",
        Engine::Phonon {
            voice: "delia",
            emotion: true,
        },
        163,
        100,
        23,
    ),
    v(
        "phonon-juniper",
        "Juniper (cheerful, resonant, American)",
        Engine::Phonon {
            voice: "juniper",
            emotion: false,
        },
        154,
        100,
        25,
    ),
    v(
        "phonon-everly",
        "Everly (soft, relaxed, American)",
        Engine::Phonon {
            voice: "everly",
            emotion: false,
        },
        167,
        100,
        28,
    ),
    v(
        "phonon-hadley",
        "Hadley (even, kind, American)",
        Engine::Phonon {
            voice: "hadley",
            emotion: false,
        },
        170,
        100,
        23,
    ),
    v(
        "phonon-harper",
        "Harper (confident, friendly, American)",
        Engine::Phonon {
            voice: "harper",
            emotion: false,
        },
        178,
        98,
        26,
    ),
    v(
        "phonon-zoey",
        "Zoey (playful, upbeat, American)",
        Engine::Phonon {
            voice: "zoey",
            emotion: false,
        },
        174,
        95,
        33,
    ),
    v(
        "phonon-maeve",
        "Maeve (attentive, to the point, British)",
        Engine::Phonon {
            voice: "maeve",
            emotion: false,
        },
        170,
        95,
        30,
    ),
    v(
        "phonon-bryony",
        "Bryony (rich, relaxed, British)",
        Engine::Phonon {
            voice: "bryony",
            emotion: false,
        },
        174,
        97,
        23,
    ),
    v(
        "phonon-lottie",
        "Lottie (sparky, forward, British)",
        Engine::Phonon {
            voice: "lottie",
            emotion: false,
        },
        195,
        98,
        23,
    ),
    v(
        "phonon-pippa",
        "Pippa (upbeat, energetic, British)",
        Engine::Phonon {
            voice: "pippa",
            emotion: false,
        },
        211,
        97,
        27,
    ),
    v(
        "phonon-elodie-rose",
        "Elodie-Rose (young, crisp, British)",
        Engine::Phonon {
            voice: "elodie-rose",
            emotion: false,
        },
        182,
        97,
        24,
    ),
    v(
        "phonon-freya",
        "Freya (young, bubbly, British)",
        Engine::Phonon {
            voice: "freya",
            emotion: false,
        },
        182,
        95,
        25,
    ),
    v(
        "phonon-imogen",
        "Imogen (bubbly, friendly, British)",
        Engine::Phonon {
            voice: "imogen",
            emotion: false,
        },
        178,
        95,
        24,
    ),
    v(
        "phonon-preston",
        "Preston (focused, low, American, male)",
        Engine::Phonon {
            voice: "preston",
            emotion: false,
        },
        101,
        100,
        26,
    ),
    v(
        "phonon-micah",
        "Micah (buoyant, playful, American, male)",
        Engine::Phonon {
            voice: "micah",
            emotion: false,
        },
        116,
        100,
        26,
    ),
    v(
        "phonon-easton",
        "Easton (punchy, close, American, male)",
        Engine::Phonon {
            voice: "easton",
            emotion: false,
        },
        127,
        98,
        22,
    ),
    v(
        "phonon-russell",
        "Russell (high-energy, American, male)",
        Engine::Phonon {
            voice: "russell",
            emotion: false,
        },
        110,
        98,
        26,
    ),
    v(
        "phonon-trevor",
        "Trevor (buoyant, mid-low, American, male)",
        Engine::Phonon {
            voice: "trevor",
            emotion: false,
        },
        114,
        95,
        37,
    ),
    v(
        "phonon-miles",
        "Miles (resonant, decisive, American, male)",
        Engine::Phonon {
            voice: "miles",
            emotion: false,
        },
        129,
        95,
        27,
    ),
    v(
        "phonon-hugh",
        "Hugh (soft, airy, British, male)",
        Engine::Phonon {
            voice: "hugh",
            emotion: false,
        },
        119,
        98,
        25,
    ),
    v(
        "phonon-spencer",
        "Spencer (light, patient, British, male)",
        Engine::Phonon {
            voice: "spencer",
            emotion: false,
        },
        114,
        98,
        23,
    ),
    v(
        "phonon-teddy",
        "Teddy (sparky, quick, British, male)",
        Engine::Phonon {
            voice: "teddy",
            emotion: false,
        },
        140,
        98,
        21,
    ),
    v(
        "phonon-alfie",
        "Alfie (punchy, forward, British, male)",
        Engine::Phonon {
            voice: "alfie",
            emotion: false,
        },
        127,
        97,
        23,
    ),
    v(
        "phonon-edwin",
        "Edwin (efficient, firm, British, male)",
        Engine::Phonon {
            voice: "edwin",
            emotion: false,
        },
        131,
        97,
        21,
    ),
    v(
        "phonon-toby",
        "Toby (attentive, smiling, British, male)",
        Engine::Phonon {
            voice: "toby",
            emotion: false,
        },
        127,
        97,
        25,
    ),
    v(
        "phonon-fairy-godmother",
        "Fairy Godmother (character: warm alto)",
        Engine::Phonon {
            voice: "fairy-godmother",
            emotion: false,
        },
        151,
        98,
        25,
    ),
    v(
        "phonon-the-snow-queen",
        "The Snow Queen (character: icy mezzo)",
        Engine::Phonon {
            voice: "the-snow-queen",
            emotion: false,
        },
        174,
        97,
        27,
    ),
    v(
        "phonon-morwenna-of-the-deep",
        "Morwenna of the Deep (character: husky alto)",
        Engine::Phonon {
            voice: "morwenna-of-the-deep",
            emotion: false,
        },
        140,
        98,
        23,
    ),
    v(
        "phonon-master-aldric",
        "Master Aldric (character: old wizard)",
        Engine::Phonon {
            voice: "master-aldric",
            emotion: false,
        },
        127,
        100,
        22,
    ),
    v(
        "phonon-fennick-the-young-elf",
        "Fennick (character: young elf)",
        Engine::Phonon {
            voice: "fennick-the-young-elf",
            emotion: false,
        },
        131,
        100,
        39,
    ),
    v(
        "phonon-sir-bramwell",
        "Sir Bramwell (character: pompous knight)",
        Engine::Phonon {
            voice: "sir-bramwell",
            emotion: false,
        },
        116,
        97,
        23,
    ),
    v(
        "phonon-captain-silas-blackwater",
        "Captain Silas Blackwater (character: pirate)",
        Engine::Phonon {
            voice: "captain-silas-blackwater",
            emotion: false,
        },
        94,
        95,
        24,
    ),
    v(
        "phonon-grub-the-ogre",
        "Grub the Ogre (character: ogre)",
        Engine::Phonon {
            voice: "grub-the-ogre",
            emotion: false,
        },
        143,
        98,
        22,
    ),
    v(
        "phonon-old-mortlake",
        "Old Mortlake (character: gravedigger)",
        Engine::Phonon {
            voice: "old-mortlake",
            emotion: false,
        },
        82,
        98,
        24,
    ),
    v(
        "phonon-the-thing-under-the-stairs",
        "The Thing Under the Stairs (character: monster)",
        Engine::Phonon {
            voice: "the-thing-under-the-stairs",
            emotion: false,
        },
        80,
        100,
        26,
    ),
    v(
        "phonon-vyrmathrax-the-ancient",
        "Vyrmathrax the Ancient (character: dragon)",
        Engine::Phonon {
            voice: "vyrmathrax-the-ancient",
            emotion: false,
        },
        87,
        95,
        34,
    ),
    v(
        "phonon-azgorath",
        "Azgorath (character: ancient demon)",
        Engine::Phonon {
            voice: "azgorath",
            emotion: false,
        },
        83,
        100,
        41,
    ),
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
        "Supertonic (backup, works without the GPU)",
        Engine::Supertonic(4),
        163,
        94,
        380,
    ),
];

/// The ids, in catalog order: the setting's choices (kept equal to [`VOICES`] by a test).
pub const IDS: &[&str] = &[
    "phonon-delia",
    "phonon-delia-emotion",
    "phonon-juniper",
    "phonon-everly",
    "phonon-hadley",
    "phonon-harper",
    "phonon-zoey",
    "phonon-maeve",
    "phonon-bryony",
    "phonon-lottie",
    "phonon-pippa",
    "phonon-elodie-rose",
    "phonon-freya",
    "phonon-imogen",
    "phonon-preston",
    "phonon-micah",
    "phonon-easton",
    "phonon-russell",
    "phonon-trevor",
    "phonon-miles",
    "phonon-hugh",
    "phonon-spencer",
    "phonon-teddy",
    "phonon-alfie",
    "phonon-edwin",
    "phonon-toby",
    "phonon-fairy-godmother",
    "phonon-the-snow-queen",
    "phonon-morwenna-of-the-deep",
    "phonon-master-aldric",
    "phonon-fennick-the-young-elf",
    "phonon-sir-bramwell",
    "phonon-captain-silas-blackwater",
    "phonon-grub-the-ogre",
    "phonon-old-mortlake",
    "phonon-the-thing-under-the-stairs",
    "phonon-vyrmathrax-the-ancient",
    "phonon-azgorath",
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
];

/// The labels, in the same order (the setting's choice labels).
pub const LABELS: &[&str] = &[
    "Delia (low, grounded, American)",
    "Delia, with emotion (sounds and moods)",
    "Juniper (cheerful, resonant, American)",
    "Everly (soft, relaxed, American)",
    "Hadley (even, kind, American)",
    "Harper (confident, friendly, American)",
    "Zoey (playful, upbeat, American)",
    "Maeve (attentive, to the point, British)",
    "Bryony (rich, relaxed, British)",
    "Lottie (sparky, forward, British)",
    "Pippa (upbeat, energetic, British)",
    "Elodie-Rose (young, crisp, British)",
    "Freya (young, bubbly, British)",
    "Imogen (bubbly, friendly, British)",
    "Preston (focused, low, American, male)",
    "Micah (buoyant, playful, American, male)",
    "Easton (punchy, close, American, male)",
    "Russell (high-energy, American, male)",
    "Trevor (buoyant, mid-low, American, male)",
    "Miles (resonant, decisive, American, male)",
    "Hugh (soft, airy, British, male)",
    "Spencer (light, patient, British, male)",
    "Teddy (sparky, quick, British, male)",
    "Alfie (punchy, forward, British, male)",
    "Edwin (efficient, firm, British, male)",
    "Toby (attentive, smiling, British, male)",
    "Fairy Godmother (character: warm alto)",
    "The Snow Queen (character: icy mezzo)",
    "Morwenna of the Deep (character: husky alto)",
    "Master Aldric (character: old wizard)",
    "Fennick (character: young elf)",
    "Sir Bramwell (character: pompous knight)",
    "Captain Silas Blackwater (character: pirate)",
    "Grub the Ogre (character: ogre)",
    "Old Mortlake (character: gravedigger)",
    "The Thing Under the Stairs (character: monster)",
    "Vyrmathrax the Ancient (character: dragon)",
    "Azgorath (character: ancient demon)",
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
    "Supertonic (backup, works without the GPU)",
];

/// Her voice unless the person picks another: Delia (D63; was Katniss/`qwen-stoic` under D54, Supertonic under D46).
pub const DEFAULT: &str = "phonon-delia";

/// The voice that speaks when her chosen voice can't start (its files missing, its helper failing): CPU only, no
/// model beyond its own (D54).
pub const BACKUP: &str = "supertonic-4";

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
    // A Phonon voice by its bare name ("delia") is the plain one, not the one "with emotion" (D63).
    find(&s)
        .or_else(|| find(&format!("phonon-{}", s.replace(' ', "-"))))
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
/// length-prefixed f32 PCM out, a zero length after each line). Qwen personas: `qwen/bin/katniss-tts`; the Supertonic
/// backup: `bin/katniss-say` (native/katniss-say.c), else `None` (it renders line by line, cold).
pub fn warm(voice: &Voice, tts: &Path) -> Option<Render> {
    if let Engine::Phonon { .. } = voice.engine {
        let mut r = render(voice, tts, "", Path::new("/"));
        r.args[2] = "-".into();
        // Its mood voices, when it has some: `@<mood>\t<text>` speaks a line in one (D63 (5)).
        if let Some(d) = mood_dir(voice, tts).filter(|d| d.is_dir()) {
            r.args.push("-".into());
            r.args.push(d.display().to_string());
        }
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
        Engine::Qwen(_) | Engine::Phonon { .. } => unreachable!("handled above"),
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
    if let Engine::Phonon { voice, .. } = voice.engine {
        let p = tts.join("phonon");
        let file = p.join("voices").join(format!("{voice}.safetensors"));
        return Render {
            bin: p.join("bin/katniss-phonon"),
            args: vec![
                p.join("models").display().to_string(),
                file.display().to_string(),
                dir.join("preview-").display().to_string(),
                // Two cores: 20-30 ms to first audio, ~12 x real time; more threads were slower here (D63).
                "2".into(),
            ],
            env: vec![],
            stdin: Some(format!("{}\nexit\n", text.replace(['\n', '\r'], " "))),
            out: dir.join("preview-0.wav"),
            needs: vec![
                p.join("bin/katniss-phonon"),
                p.join("models/model.q8.gguf"),
                file,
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
        Engine::Qwen(_) | Engine::Phonon { .. } => unreachable!("handled above"),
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
        assert_eq!(by_name("katniss").map(|v| v.id), Some("qwen-stoic"));
        assert_eq!(by_name("backup").map(|v| v.id), Some(BACKUP));
        assert_eq!(DEFAULT, "phonon-delia", "D63: Delia is the default");
        assert_eq!(
            by_name("delia").map(|v| v.id),
            Some("phonon-delia"),
            "the plain one by her name"
        );
        assert_eq!(
            by_name("with emotion").map(|v| v.id),
            Some("phonon-delia-emotion")
        );
        assert_eq!(
            by_name("Freya").map(|v| v.id),
            Some("phonon-freya"),
            "a Phonon name wins over a Qwen label that shares it"
        );
        assert_eq!(
            by_name("the snow queen").map(|v| v.id),
            Some("phonon-the-snow-queen")
        );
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
        assert_eq!(by_name("supertonic").map(|v| v.id), Some("supertonic-4"));
        let phonon = VOICES
            .iter()
            .filter(|v| matches!(v.engine, Engine::Phonon { .. }))
            .count();
        assert_eq!(
            (phonon, VOICES.len()),
            (38, 59),
            "37 Phonon voices and Delia with emotion (D63), twenty Qwen personalities, one Supertonic backup"
        );
        let emotion: Vec<&str> = VOICES
            .iter()
            .filter(|v| matches!(v.engine, Engine::Phonon { emotion: true, .. }))
            .map(|v| v.id)
            .collect();
        assert_eq!(emotion, ["phonon-delia-emotion"]);
        assert!(by_name("vera").is_none(), "the Pocket voices are gone");
        assert!(by_name("nobody").is_none());
    }

    #[test]
    fn each_engine_gets_its_own_arguments() {
        let tts = Path::new("/t");
        let r = render(find("supertonic-4").unwrap(), tts, "Hi.", Path::new("/o"));
        assert_eq!(r.bin, Path::new("/t/bin/sherpa-onnx-offline-tts"));
        assert!(r.args.contains(&"--sid=4".to_string()));
        assert!(r
            .args
            .iter()
            .any(|x| x == "--supertonic-voice-style=/t/supertonic-3-int8/voice.bin"));
        assert_eq!(r.args.last().unwrap(), "Hi.");
        assert_eq!(r.out, Path::new("/o/preview.wav"));
        assert!(r.stdin.is_none());
        assert!(!missing(find("supertonic-4").unwrap(), tts).is_empty());
        let q = Voice {
            engine: Engine::Qwen("stoic"),
            ..*find("supertonic-4").unwrap()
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
        let r = render(
            find("phonon-delia").unwrap(),
            tts,
            "Hi.\nThere.",
            Path::new("/o"),
        );
        assert_eq!(r.bin, Path::new("/t/phonon/bin/katniss-phonon"));
        assert_eq!(
            r.args[..2],
            ["/t/phonon/models", "/t/phonon/voices/delia.safetensors"]
        );
        assert_eq!(r.args[3], "2", "two cores");
        assert_eq!(r.stdin.as_deref(), Some("Hi. There.\nexit\n"));
        let w = warm(find("phonon-delia").unwrap(), tts).unwrap();
        assert_eq!(w.args[2], "-", "the warm helper streams to stdout");
        assert_eq!(
            find("phonon-delia").unwrap().engine.pace().1,
            0.0,
            "no cushion"
        );
    }

    #[test]
    fn a_mood_voice_makes_its_style_instant_and_the_helper_loads_it() {
        let tts = std::env::temp_dir().join(format!("katniss-moods-{}", std::process::id()));
        let moods = tts.join("phonon/moods/delia");
        std::fs::create_dir_all(&moods).unwrap();
        std::fs::write(moods.join("happy.safetensors"), b"x").unwrap();
        let emo = find("phonon-delia-emotion").unwrap();
        assert!(instant_style(emo, &tts, "happy"));
        assert!(
            !instant_style(emo, &tts, "sarcastic"),
            "no file, not instant"
        );
        assert!(
            !instant_style(find("phonon-delia").unwrap(), &tts, "happy"),
            "the plain voice has no moods"
        );
        let w = warm(emo, &tts).unwrap();
        assert_eq!(
            w.args[4..],
            ["-".to_string(), moods.display().to_string()],
            "default temperature, then the moods"
        );
        assert_eq!(
            warm(find("phonon-delia").unwrap(), &tts)
                .unwrap()
                .args
                .len(),
            4
        );
        let _ = std::fs::remove_dir_all(&tts);
    }

    #[test]
    fn only_the_voice_with_emotion_has_sounds_and_styles() {
        let tts = Path::new("/t");
        let plain = find("phonon-delia").unwrap();
        let emo = find("phonon-delia-emotion").unwrap();
        assert!(style_reference(plain, tts).is_none());
        assert!(sound_bank(plain, tts).is_none());
        assert_eq!(
            style_reference(emo, tts).unwrap(),
            Path::new("/t/phonon/voices/delia.wav")
        );
        assert_eq!(
            sound_bank(emo, tts).unwrap(),
            Path::new("/t/phonon/sounds/delia")
        );
        assert!(style_reference(find("qwen-stoic").unwrap(), tts).is_some());
        assert_eq!(
            mood_dir(emo, tts).unwrap(),
            Path::new("/t/phonon/moods/delia")
        );
        assert!(mood_dir(plain, tts).is_none());
        assert!(
            !instant_style(emo, tts, "happy"),
            "no mood voice installed here"
        );
        assert!(STYLES.contains(&"concerned") && !STYLER_TAGS.contains(&"concerned"));
        assert!(style_reference(find(BACKUP).unwrap(), tts).is_none());
    }
}
