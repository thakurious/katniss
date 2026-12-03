//! Her ears (PLAN A17.4, D39): the talk key's recording in the daemon, replacing the demo script's.
//!
//! `listen_start` (the key down) tells the conversation the person is talking (`assistant_begin`: her process starts
//! while they speak, a reply still playing stops), opens the default mic with `pw-record` (16 kHz mono, raw to a pipe:
//! the audio never touches the disk) and loads the warm ears, `katniss-hear` (whisper large-v3-turbo, `-l en`, the
//! window cut to the clip, Silero VAD first). The mic's level goes to the Island 30 times a second.
//! `listen_stop` (the key up) keeps the last quarter second, hands the audio to the ears and the words to her as a
//! turn (`assistant_turn`, source `voice`), with what whisper was least sure of. No speech → "I didn't catch that"
//! and nothing runs. A hold stops by itself at 120 s. `listen_cancel` drops it. While a call is recorded, the span
//! is noted in the recording's folder so the meeting's transcript leaves the request out.
//! The ears exit after five minutes without a request (the memory is returned).

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use katniss_core::proto::{self, Code};
use serde_json::{json, Map, Value};

use crate::state::Daemon;

pub const RATE: u32 = 16_000;
/// The longest a hold may be (A17.4; 60 s until the human asked for long prompts, 2026-12-03): both speech helpers
/// refuse more than 120 s, so `stop` trims the last block that overshoots the setting (`assistant.hold_max_secs`).
const MAX_HOLD: Duration = Duration::from_secs(120);
/// The last word isn't cut: the recording runs this much past the key.
const TAIL: Duration = Duration::from_millis(250);
/// The ears go after this long without a request.
const IDLE: Duration = Duration::from_secs(300);

struct Hold {
    conv: i64,
    recorder: Child,
    samples: Arc<Mutex<Vec<i16>>>,
    reader: Option<std::thread::JoinHandle<()>>,
    started: Instant,
    started_unix_ms: i64,
    /// The call being recorded when the key went down, for its spans.
    call_dir: Option<std::path::PathBuf>,
    /// The console was open to type when the key went down: a tap closes it (A24: a second tap toggles it).
    console_was_open: bool,
    /// Started by her name: what is heard begins with the name, which is not part of the request.
    auto: bool,
    /// Started by the follow-up window: noise that isn't a request is let go without a word.
    follow: bool,
    /// How long this hold may run (`assistant.hold_max_secs`).
    max_hold: Duration,
}

/// A mic that is already open, handed over by the name listener ([`crate::wake`]) so no audio is lost between hearing
/// her name and recording the request: the stream itself, the audio of the phrase so far, and where the phrase stands.
pub struct Handover {
    pub recorder: Child,
    pub out: ChildStdout,
    pub preroll: Vec<i16>,
    /// The person is mid-request (the phrase after her name has begun, or ended), not only said the name.
    pub spoke: bool,
    /// 33 ms blocks of quiet already at the end of `preroll`.
    pub quiet: u32,
    /// Started by the follow-up window after she spoke (D79), not by her name: a miss is not answered aloud.
    pub follow: bool,
}

struct Hear {
    /// `parakeet` or `whisper`: a change of the setting starts the other one at the next request.
    engine: &'static str,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    last: Instant,
}

static HOLD: LazyLock<Mutex<Option<Hold>>> = LazyLock::new(|| Mutex::new(None));
static HEAR: LazyLock<Mutex<Option<Hear>>> = LazyLock::new(|| Mutex::new(None));
static REAPER: std::sync::Once = std::sync::Once::new();

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Which ears to run: the setting, except that Parakeet which isn't installed (its helper or models missing) is
/// whisper, so the talk key always works.
fn pick_engine(setting: &str, parakeet_installed: bool) -> &'static str {
    if setting == "parakeet" && parakeet_installed {
        "parakeet"
    } else {
        "whisper"
    }
}

/// Parakeet's phrase boosting is a +3 logit bonus per listed word, so the list stays short: 227 names and terms changed
/// 4 of the 36 recorded clips against 23 (three for the better, none for the worse, D77), and 150 left her command
/// words (listed last) off it, so those now come first.
const MAX_BOOST_WORDS: usize = 250;
/// Everyday words in her command vocabulary: right already, and boosting them invents them.
const NOT_BOOSTED: &[&str] = &[
    "todo",
    "night light",
    "do not disturb",
    "keep awake",
    "timer",
    "recording",
    "meeting",
];
/// Words her ears say they are least sure of: Parakeet's probabilities sit closer together than whisper's (D77).
const PARAKEET_DOUBT_BELOW: &str = "0.85";

/// The words Parakeet's boosting gets, in priority order: the person's own (the setting), her name, then what she
/// knows (glossary, people, projects, Jira keys, her command words).
fn boost_words(extra: &str, known: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let own = extra.split([',', '\n']).map(str::to_string);
    for w in own.chain(["Katniss".to_string()]).chain(known) {
        let w = w.split_whitespace().collect::<Vec<_>>().join(" ");
        let lower = w.to_lowercase();
        if w.is_empty()
            || w.chars().count() > 40
            || NOT_BOOSTED.contains(&lower.as_str())
            || out.iter().any(|o| o.to_lowercase() == lower)
        {
            continue;
        }
        out.push(w);
        if out.len() >= MAX_BOOST_WORDS {
            break;
        }
    }
    out
}

fn words_file(d: &Daemon) -> std::path::PathBuf {
    d.paths.data_dir.join("hear-words.txt")
}

/// Writes the list Parakeet boosts (the helper reads the file again whenever it changes). At most every 30 s, and the
/// file is only rewritten when the list changed. Stays on this laptop: the names are the person's people and projects.
fn refresh_words(d: &Daemon, extra: &str) {
    static LAST: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));
    {
        let mut last = lock(&LAST);
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let mut known: Vec<String> = katniss_core::heard::COMMAND_WORDS
        .iter()
        .map(|w| (*w).to_string())
        .collect();
    {
        let conn = d.db();
        known.extend(crate::meetings::glossary(&conn, &[]));
        known.extend(katniss_core::heard::vocabulary(&conn));
    }
    known.retain(|w| !w.is_empty());
    let text = boost_words(extra, known).join("\n");
    let path = words_file(d);
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return;
    }
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut f| f.write_all(text.as_bytes()));
}

/// Where the ears and their models are: the Parakeet helper or whisper's, both beside the meetings' whisper (D13), or
/// `KATNISS_HEAR_BIN` (tests: a fake, which is whichever engine is set).
fn hear_cmd(d: &Daemon) -> (std::path::PathBuf, Vec<String>, &'static str) {
    let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
    let (m, a) = (&cfg.meetings, &cfg.assistant);
    let dir = d.paths.expand(&m.whisper_bin);
    let helper = |name: &str| dir.with_file_name(name);
    let (pk_bin, pk_model, pk_vad) = (
        helper("katniss-hear-parakeet"),
        d.paths.expand(&a.parakeet_model),
        d.paths.expand(&a.parakeet_vad),
    );
    let fake = std::env::var_os("KATNISS_HEAR_BIN").map(std::path::PathBuf::from);
    let installed = fake.is_some() || (pk_bin.exists() && pk_model.exists() && pk_vad.exists());
    let engine = pick_engine(&a.ears, installed);
    if engine == "whisper" && a.ears == "parakeet" {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            eprintln!("katnissd: Parakeet isn't installed (native/hear-parakeet.sh): her ears use whisper");
        });
    }
    if engine == "parakeet" {
        let args = vec![
            pk_model.display().to_string(),
            pk_vad.display().to_string(),
            "4".into(),
            words_file(d).display().to_string(),
            PARAKEET_DOUBT_BELOW.into(),
        ];
        return (fake.unwrap_or(pk_bin), args, engine);
    }
    let args = vec![
        d.paths.expand(&m.model).display().to_string(),
        d.paths.expand(&m.vad_model).display().to_string(),
        "4".into(),
    ];
    (fake.unwrap_or_else(|| helper("katniss-hear")), args, engine)
}

/// Loads the ears if they aren't loaded (in the background: called when the key goes down).
pub fn warm(d: &Arc<Daemon>) {
    reaper();
    if lock(&HEAR).is_some() {
        return;
    }
    let d = d.clone();
    std::thread::spawn(move || {
        let _ = ensure(&d);
    });
}

fn ensure(d: &Daemon) -> Result<(), String> {
    let (bin, args, engine) = hear_cmd(d);
    if engine == "parakeet" {
        let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
        refresh_words(d, &cfg.assistant.ears_words);
    }
    let mut slot = lock(&HEAR);
    if let Some(h) = slot.as_mut() {
        if h.engine == engine && h.child.try_wait().ok().flatten().is_none() {
            return Ok(());
        }
        // The setting changed (or the helper died): the old ears go, the right ones start.
        if let Some(mut old) = slot.take() {
            let _ = old.child.kill();
            let _ = old.child.wait();
        }
    }
    if !bin.exists() {
        return Err(format!(
            "My ears aren't installed ({}): run native/hear.sh.",
            bin.display()
        ));
    }
    let mut child = Command::new(&bin)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("can't start my ears: {e}"))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let mut stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
    let mut line = String::new();
    stdout
        .read_line(&mut line)
        .map_err(|e| format!("my ears didn't start: {e}"))?;
    if !line.starts_with("ready") {
        let _ = child.kill();
        return Err("my ears didn't load the speech model".into());
    }
    *slot = Some(Hear {
        engine,
        child,
        stdin,
        stdout,
        last: Instant::now(),
    });
    Ok(())
}

fn reaper() {
    REAPER.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(30));
            let mut slot = lock(&HEAR);
            if slot.as_ref().is_some_and(|h| h.last.elapsed() > IDLE) {
                if let Some(mut h) = slot.take() {
                    let _ = h.stdin.write_all(&0u32.to_le_bytes());
                    let _ = h.stdin.flush();
                    std::thread::sleep(Duration::from_millis(200));
                    let _ = h.child.kill();
                    let _ = h.child.wait();
                }
            }
        });
    });
}

/// What the ears made of a recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    pub text: String,
    pub speech_ms: f64,
    pub ms: f64,
    /// Words whisper was least sure of, with its probability.
    pub doubt: Vec<(String, f64)>,
    /// The speech VAD kept, in seconds of the recording (for the voice check).
    pub segments: Vec<(f64, f64)>,
}

/// Runs the ears on 16 kHz mono samples.
pub fn transcribe(d: &Daemon, samples: &[i16]) -> Result<Heard, String> {
    let v = ask(d, samples, false)?;
    Ok(heard_of(&v))
}

/// Where the speech is in `samples` (seconds, from the start), by the speech detector alone: no words, and the model
/// isn't kept loaded for it (D78: her name listener probes a few seconds of the mic twice a second).
pub fn speech_in(d: &Daemon, samples: &[i16]) -> Result<Vec<(f64, f64)>, String> {
    let v = ask(d, samples, true)?;
    Ok(v["segments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| Some((x[0].as_f64()?, x[1].as_f64()?)))
        .collect())
}

/// Whether her name can be listened for: it needs the Parakeet helper, which has the detector-only mode.
pub fn can_hear_her_name(d: &Daemon) -> bool {
    let (bin, _, engine) = hear_cmd(d);
    engine == "parakeet" && bin.exists()
}

/// One request to the helper: the samples (the top bit of the count asks for the detector only), one JSON line back.
fn ask(d: &Daemon, samples: &[i16], vad_only: bool) -> Result<Value, String> {
    ensure(d)?;
    let mut slot = lock(&HEAR);
    let h = slot.as_mut().ok_or("my ears aren't loaded")?;
    let mut buf = Vec::with_capacity(4 + samples.len() * 2);
    let count = samples.len() as u32 | if vad_only { 0x8000_0000 } else { 0 };
    buf.extend_from_slice(&count.to_le_bytes());
    for s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    let sent = h.stdin.write_all(&buf).and_then(|()| h.stdin.flush());
    let mut line = String::new();
    let read = sent.and_then(|()| h.stdout.read_line(&mut line));
    if read.is_err() || line.is_empty() {
        let _ = h.child.kill();
        let _ = h.child.wait();
        *slot = None;
        return Err("my ears stopped; try again".into());
    }
    // A probe doesn't count as use: the ears go after the idle time as usual when only the name is listened for.
    if !vad_only {
        h.last = Instant::now();
    }
    serde_json::from_str(&line).map_err(|e| format!("my ears said something odd: {e}"))
}

fn heard_of(v: &Value) -> Heard {
    Heard {
        text: katniss_core::heard::remove_fillers(v["text"].as_str().unwrap_or("").trim()),
        speech_ms: v["speech_ms"].as_f64().unwrap_or(0.0),
        ms: v["ms"].as_f64().unwrap_or(0.0),
        doubt: v["doubt"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| {
                let w = x["w"]
                    .as_str()?
                    .trim_matches(|c: char| !c.is_alphanumeric());
                (!w.is_empty()).then(|| (w.to_string(), x["p"].as_f64().unwrap_or(1.0)))
            })
            .collect(),
        segments: v["segments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| Some((x[0].as_f64()?, x[1].as_f64()?)))
            .collect(),
    }
}

/// whisper, its window cut to the clip, sometimes loops: "Can you open Chrome? Can you open Chrome? Can you open".
/// A sentence said again right after itself is kept once, and a trailing fragment that only restarts an earlier
/// sentence is dropped (the A17.4 cleanup's step 1, done here before anything else reads the words).
pub fn collapse_repeats(text: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        cur.push(c);
        if matches!(c, '.' | '?' | '!') {
            parts.push(std::mem::take(&mut cur));
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur);
    }
    let key = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let mut kept: Vec<String> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let k = key(p);
        if k.is_empty() {
            continue;
        }
        if kept.last().is_some_and(|l| key(l) == k) {
            continue;
        }
        let last = i == parts.len() - 1 && !p.trim_end().ends_with(['.', '?', '!']);
        if last && kept.iter().any(|s| key(s).starts_with(&k)) {
            continue;
        }
        kept.push(p.trim().to_string());
    }
    collapse_phrase_runs(&kept.join(" "))
}

/// A phrase whisper repeats back to back without stops ("close Google Chrome, Google Chrome, Google Chrome", "tell me
/// my tasks tell me my tasks", 2026-11-29) is kept once: any phrase said three times running, or one of three words
/// or more said twice. "Very very" stays.
fn collapse_phrase_runs(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let norm = |w: &str| {
        w.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let keys: Vec<String> = words.iter().map(|w| norm(w)).collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let mut skipped = false;
        for n in 1..=8 {
            if i + 2 * n > words.len() {
                continue;
            }
            let same = |a: usize, b: usize| {
                (0..n).all(|k| keys[a + k] == keys[b + k] && !keys[a + k].is_empty())
            };
            let mut reps = 1;
            while i + (reps + 1) * n <= words.len() && same(i, i + reps * n) {
                reps += 1;
            }
            if reps >= 3 || (reps >= 2 && n >= 3) {
                // Keep the phrase once (its last copy's punctuation dropped), then go on after the run.
                for k in 0..n {
                    out.push(words[i + k]);
                }
                i += reps * n;
                skipped = true;
                break;
            }
        }
        if !skipped {
            out.push(words[i]);
            i += 1;
        }
    }
    let mut t = out.join(" ");
    while t.ends_with(',') {
        t.pop();
    }
    t
}

/// Nothing but dots, spaces and nothing at all: what Parakeet answers for a short word it can't place ("..." was 25 of the
/// 38 clips that came back empty in the trace of 2026-12-03, nearly all a one-word "yes" of about a second).
fn is_blank(text: &str) -> bool {
    !text.chars().any(char::is_alphanumeric)
}

/// A transcript that says the same words twice in a row ("Yes. Yes.") once: what a doubled clip comes back as.
fn halve(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let key = |w: &str| {
        w.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let n = words.len();
    if n >= 2 && n.is_multiple_of(2) && (0..n / 2).all(|i| key(words[i]) == key(words[i + n / 2])) {
        let mut t = words[..n / 2].join(" ");
        while t.ends_with(',') {
            t.pop();
        }
        return t;
    }
    text.to_string()
}

/// A second try for a short clip the ears couldn't place: the model needs more speech than one word gives it, so the
/// clip is heard said twice with a pause between (the person's "yes" came back as "..." and had to be said again;
/// doubled, the same clips were heard). Only audio already in memory; nothing is written. `None` if it fails again.
fn retry_doubled(d: &Daemon, samples: &[i16], first: &Heard) -> Option<Heard> {
    if !is_blank(&first.text) || !(300.0..=3000.0).contains(&first.speech_ms) {
        return None;
    }
    let mut twice = Vec::with_capacity(samples.len() * 2 + 6400);
    twice.extend_from_slice(samples);
    twice.extend(std::iter::repeat_n(0i16, 6400)); // 0.4 s of quiet between the two
    twice.extend_from_slice(samples);
    let mut h = transcribe(d, &twice).ok()?;
    h.text = halve(&collapse_repeats(&h.text));
    h.speech_ms = first.speech_ms;
    (!is_blank(&h.text) && h.text.split_whitespace().count() <= 6).then_some(h)
}

/// Whether the transcript is one of whisper's known hallucinations on near-silence.
pub fn is_noise(text: &str) -> bool {
    let t = text
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    t.is_empty()
        || matches!(
            t.as_str(),
            "thank you"
                | "thanks for watching"
                | "you"
                | "bye"
                | "thank you for watching"
                | "blank_audio"
        )
}

fn drop_handover(h: Option<Handover>) {
    if let Some(mut h) = h {
        let _ = h.recorder.kill();
        let _ = h.recorder.wait();
    }
}

/// `listen_start {conversation?}`: the talk key went down.
pub fn start(d: &Arc<Daemon>, id: u64, p: &Map<String, Value>) -> Value {
    start_with(d, id, p, None)
}

/// [`start`], recording from a mic stream that is already open when her name started it.
pub fn start_with(
    d: &Arc<Daemon>,
    id: u64,
    p: &Map<String, Value>,
    handover: Option<Handover>,
) -> Value {
    let console_was_open = crate::assistant::engine::console_open_to_type();
    if let Some(h) = lock(&HOLD).as_ref() {
        drop_handover(handover);
        return proto::ok(
            id,
            json!({"conversation": h.conv, "said": "Listening.", "already": true}),
        );
    }
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut bp = p.clone();
    bp.insert("source".into(), json!("voice"));
    let r = crate::assistant::engine::begin(d, id, &bp, &tx);
    let Some(conv) = r["conversation"].as_i64() else {
        drop_handover(handover);
        return r;
    };
    crate::trace::ev(
        "ears",
        "key_down",
        json!({"auto": p.get("auto") == Some(&json!(true))}),
    );
    warm(d);
    let (mut preroll, mut seed, mut follow) = (Vec::new(), (false, 0), false);
    let mut handed = None;
    if let Some(mut h) = handover {
        h.recorder.stdout = Some(h.out);
        preroll = h.preroll;
        seed = (h.spoke, h.quiet);
        follow = h.follow;
        handed = Some(h.recorder);
    }
    // Tests stand a file in for the mic (`KATNISS_MIC_FILE`): no real device is opened.
    let mut mic = match std::env::var_os("KATNISS_MIC_FILE") {
        Some(f) => {
            let mut c = Command::new("sh");
            c.args(["-c", "cat \"$0\"; exec sleep 120"]).arg(f);
            c
        }
        None => {
            let mut c = Command::new("pw-record");
            c.args([
                "--raw",
                "--rate",
                "16000",
                "--channels",
                "1",
                "--format",
                "s16",
                "--latency",
                "30ms",
                "-",
            ]);
            c
        }
    };
    let spawned = match handed {
        Some(c) => Ok(c),
        None => mic
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn(),
    };
    let mut recorder = match spawned {
        Ok(c) => c,
        Err(e) => {
            return proto::err(
                Some(id),
                Code::Internal,
                format!("I can't open the mic: {e}"),
            )
        }
    };
    let Some(mut out) = recorder.stdout.take() else {
        let _ = recorder.kill();
        return proto::err(Some(id), Code::Internal, "I can't read the mic");
    };
    let mut first = Vec::<i16>::with_capacity(RATE as usize * 10);
    first.extend_from_slice(&preroll);
    let samples = Arc::new(Mutex::new(first));
    let got = samples.clone();
    let started = Instant::now();
    let d2 = d.clone();
    // Started by her name (A17.9), not the key: the request ends when the person stops speaking, or after 4 s of
    // nothing (no model call).
    let auto = p.get("auto") == Some(&json!(true));
    let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
    let max_hold = Duration::from_secs(cfg.assistant.hold_max_secs.clamp(10, MAX_HOLD.as_secs()));
    let timing = Timing::from_secs(
        cfg.assistant.name_grace_secs,
        cfg.assistant.sentence_pause_secs,
        cfg.assistant.think_secs,
    );
    let reader = std::thread::Builder::new()
        .name("ears".into())
        .spawn(move || {
            // 33 ms blocks: one level each.
            let mut block = vec![0u8; (RATE as usize / 30) * 2];
            // The loudness rule is only for when the detector can't be asked (the helper stopped).
            let mut end = Endpoint::seeded(seed.0, seed.1);
            let mut level_only = false;
            let mut pause = Pause::default();
            let mut ticks = 0u32;
            loop {
                if out.read_exact(&mut block).is_err() {
                    return;
                }
                let s: Vec<i16> = block
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| i16::from_le_bytes(*c))
                    .collect();
                let f: Vec<f32> = s.iter().map(|x| f32::from(*x) / 32768.0).collect();
                let level = crate::levels::level_of(&f);
                crate::face::level("mic", level, None);
                let len = {
                    let mut g = lock(&got);
                    g.extend_from_slice(&s);
                    g.len()
                };
                if auto {
                    let verdict = if level_only {
                        match end.step(level) {
                            Some(true) => Verdict::End,
                            Some(false) => Verdict::Cancel,
                            None => Verdict::Wait,
                        }
                    } else {
                        ticks += 1;
                        if ticks >= PAUSE_TICK {
                            ticks = 0;
                            pause.tick(&d2, &got, timing).unwrap_or_else(|_| {
                                level_only = true;
                                Verdict::Wait
                            })
                        } else {
                            Verdict::Wait
                        }
                    };
                    match verdict {
                        Verdict::End => {
                            let d = d2.clone();
                            std::thread::spawn(move || {
                                let _ = stop(&d, 0, &Map::new());
                            });
                            return;
                        }
                        Verdict::Cancel => {
                            let d = d2.clone();
                            std::thread::spawn(move || {
                                let _ = cancel(&d, 0, &Map::new());
                            });
                            return;
                        }
                        Verdict::Wait => {}
                    }
                }
                if len >= RATE as usize * max_hold.as_secs() as usize {
                    let d = d2.clone();
                    std::thread::spawn(move || {
                        let _ = stop(&d, 0, &Map::new());
                    });
                    return;
                }
            }
        })
        .ok();
    *lock(&HOLD) = Some(Hold {
        conv,
        recorder,
        samples,
        reader,
        started,
        started_unix_ms: unix_ms(),
        call_dir: crate::capture::get().active_dir(),
        console_was_open,
        auto,
        follow,
        max_hold,
    });
    proto::ok(id, json!({"conversation": conv, "said": "Listening."}))
}

fn end_hold(h: &mut Hold, tail: bool) -> Vec<i16> {
    if tail {
        std::thread::sleep(TAIL);
    }
    let _ = h.recorder.kill();
    let _ = h.recorder.wait();
    if let Some(r) = h.reader.take() {
        let _ = r.join();
    }
    std::mem::take(&mut *lock(&h.samples))
}

/// What a request started by her name does next (D79).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Verdict {
    Wait,
    /// The person has finished.
    End,
    /// Nothing was said.
    Cancel,
}

/// The detector is asked this often (15 blocks of 33 ms: half a second) while a request started by her name is heard.
const PAUSE_TICK: u32 = 15;

/// The three waits of a request started by her name, in samples (`assistant.name_grace_secs`,
/// `assistant.sentence_pause_secs`, `assistant.think_secs`): nothing said after her name closes it without a model call;
/// a finished sentence ends it after the sentence pause; an unfinished one waits for the think time.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub grace: usize,
    pub sentence: usize,
    pub think: usize,
}

impl Timing {
    pub fn from_secs(grace: u64, sentence: u64, think: u64) -> Self {
        let s = |secs: u64| RATE as usize * secs as usize;
        // The think time is never shorter than the sentence pause.
        Timing {
            grace: s(grace.max(1)),
            sentence: s(sentence.max(1)),
            think: s(think.max(sentence).max(1)),
        }
    }
}

/// What to do now, from where the speech stands (all in samples): `seen` the person has spoken; `total` the length so
/// far; `silence` the quiet since the last speech; `finished` whether what was said ends like a sentence (`None`: not
/// read yet, which is asked for by `Err`). A thinking pause inside a sentence doesn't end the request.
pub fn judge(
    seen: bool,
    total: usize,
    silence: usize,
    finished: Option<bool>,
    t: Timing,
) -> Result<Verdict, ()> {
    if !seen {
        return Ok(if total >= t.grace {
            Verdict::Cancel
        } else {
            Verdict::Wait
        });
    }
    if silence >= t.think {
        return Ok(Verdict::End);
    }
    if silence < t.sentence {
        return Ok(Verdict::Wait);
    }
    match finished {
        Some(true) => Ok(Verdict::End),
        Some(false) => Ok(Verdict::Wait),
        None => Err(()),
    }
}

/// Whether the words end like a finished sentence (Parakeet writes the full stop or question mark).
fn ends_sentence(text: &str) -> bool {
    text.trim_end_matches(['"', '\'', ')', ' '])
        .ends_with(['.', '?', '!'])
}

/// The state of [`judge`] for a recording: the speech detector asked about the last four seconds every half second.
#[derive(Default)]
struct Pause {
    seen: bool,
    last_end: usize,
    finished: Option<bool>,
}

impl Pause {
    fn tick(
        &mut self,
        d: &Arc<Daemon>,
        got: &Mutex<Vec<i16>>,
        timing: Timing,
    ) -> Result<Verdict, String> {
        let (window, from, total) = {
            let g = lock(got);
            let from = g.len().saturating_sub(RATE as usize * 4);
            (g[from..].to_vec(), from, g.len())
        };
        let segments = speech_in(d, &window)?;
        if let Some(e) = segments.iter().map(|s| s.1).reduce(f64::max) {
            let end = from + (e * f64::from(RATE)) as usize;
            if end > self.last_end + RATE as usize / 10 {
                self.finished = None; // the person went on: read it again at the next pause
            }
            self.last_end = self.last_end.max(end);
            self.seen = true;
        }
        let silence = total.saturating_sub(self.last_end);
        match judge(self.seen, total, silence, self.finished, timing) {
            Ok(v) => Ok(v),
            Err(()) => {
                let all = lock(got).clone();
                // Nothing readable, or a finished sentence: done. A trailing "and" or no full stop: wait.
                let done = transcribe(d, &all)
                    .map(|h| h.text.trim().is_empty() || ends_sentence(&h.text))
                    .unwrap_or(true);
                self.finished = Some(done);
                Ok(
                    judge(self.seen, total, silence, self.finished, timing)
                        .unwrap_or(Verdict::Wait),
                )
            }
        }
    }
}

/// When a request started by her name is over, from the mic's level (33 ms blocks): `Some(true)` the person spoke
/// and has been quiet 0.9 s; `Some(false)` nothing was said within 4 s.
#[derive(Default)]
pub struct Endpoint {
    blocks: u32,
    spoke: bool,
    quiet: u32,
}

impl Endpoint {
    /// An endpoint that starts mid-phrase, from audio already heard ([`Handover`]).
    pub fn seeded(spoke: bool, quiet: u32) -> Self {
        Endpoint {
            blocks: 0,
            spoke,
            quiet,
        }
    }

    /// Speech is above −34 dBFS (0.4), quiet below −40 dBFS (0.25), on `levels::level_of`'s scale.
    pub fn step(&mut self, level: f64) -> Option<bool> {
        self.blocks += 1;
        if level >= 0.4 {
            self.spoke = true;
            self.quiet = 0;
        } else if level < 0.25 {
            self.quiet += 1;
        }
        if self.spoke && self.quiet >= 27 {
            return Some(true);
        }
        if !self.spoke && self.blocks >= 120 {
            return Some(false);
        }
        None
    }
}

/// Whether the talk key (or her name) holds the mic now.
pub fn holding() -> bool {
    lock(&HOLD).is_some()
}

/// `listen_stop`: the talk key went up. The words go to her as a turn; replies `{conversation, heard, turn?}`.
/// A press of the talk key shorter than this is a tap: the console opens to type (A23, D58), nothing is heard.
pub const TAP: Duration = Duration::from_millis(300);

pub fn stop(d: &Arc<Daemon>, id: u64, _p: &Map<String, Value>) -> Value {
    let Some(mut h) = lock(&HOLD).take() else {
        return proto::err(Some(id), Code::NotFound, "I wasn't listening.");
    };
    // A tap: short, and nothing said in it (a recording that already holds speech is a request).
    let tapped = h.started.elapsed() < TAP;
    let early = tapped.then(|| end_hold(&mut h, false));
    let quiet = early.as_ref().is_some_and(|s| {
        let f: Vec<f32> = s.iter().map(|x| f32::from(*x) / 32768.0).collect();
        crate::levels::level_of(&f) < 0.2
    });
    if tapped && quiet {
        crate::trace::ev(
            "ears",
            "tap",
            json!({"held_ms": h.started.elapsed().as_millis() as u64}),
        );
        crate::face::level("mic", 0.0, None);
        // A tap with the console open to type closes it; otherwise it opens it, the typing line focused. Her listening
        // face never showed (it waits for a hold), so nothing is taken down and put back (A24: it flickered).
        if h.console_was_open {
            let _ = crate::assistant::engine::console_op(d, "console_close", &Map::new());
            crate::assistant::engine::attention_changed();
            return proto::ok(
                id,
                json!({"conversation": h.conv, "tap": true, "closed": true, "said": "Okay."}),
            );
        }
        let mut q = Map::new();
        q.insert("focus".into(), json!(true));
        let _ = crate::assistant::engine::console_op(d, "console_open", &q);
        crate::assistant::engine::attention_changed();
        return proto::ok(
            id,
            json!({"conversation": h.conv, "tap": true, "said": "Type to me."}),
        );
    }
    let tail = h.started.elapsed() < h.max_hold;
    crate::trace::ev(
        "ears",
        "key_up",
        json!({"held_ms": h.started.elapsed().as_millis() as u64}),
    );
    let mut samples = match early {
        Some(s) => s,
        None => end_hold(&mut h, tail),
    };
    samples.truncate(RATE as usize * MAX_HOLD.as_secs() as usize); // the helpers' own limit, whatever the setting
    let conv = h.conv;
    let by_name = h.auto;
    let follow = h.follow;
    if let Some(dir) = &h.call_dir {
        let _ = crate::meetings::add_spoken_request(dir, h.started_unix_ms, unix_ms());
    }
    let mut rp = Map::new();
    rp.insert("conversation".into(), json!(conv));
    let _ = crate::assistant::engine::released(d, id, &rp);
    crate::face::level("mic", 0.0, None);
    let hear_t = Instant::now();
    let heard = match transcribe(d, &samples) {
        Ok(mut h) => {
            let raw = h.text.clone();
            h.text = collapse_repeats(&h.text);
            if let Some(r) = retry_doubled(d, &samples, &h) {
                crate::trace::ev("ears", "heard_retry", json!({"text": r.text}));
                h = r;
            }
            // Started by her name: the words begin with it, and it isn't part of the request.
            if by_name {
                if let Some(rest) = katniss_core::heard::after_her_name(&h.text) {
                    h.text = rest.to_string();
                }
            }
            crate::trace::ev(
                "ears",
                "heard",
                json!({"ms": hear_t.elapsed().as_millis() as u64, "whisper_ms": h.ms, "speech_ms": h.speech_ms,
                       "audio_ms": samples.len() as u64 / 16, "text": h.text, "raw": if raw != h.text { json!(raw) } else { Value::Null },
                       "doubt": h.doubt.len()}),
            );
            h
        }
        Err(e) => {
            crate::assistant::engine::not_heard(conv, "", &e);
            return proto::err(Some(id), Code::Internal, e);
        }
    };
    if heard.speech_ms <= 0.0 || is_noise(&heard.text) {
        let why = "I didn't catch that.";
        crate::assistant::engine::not_heard(conv, &heard.text, why);
        // Started by the follow-up window: a cough or a word to someone else, not a request she must answer aloud.
        if !follow {
            crate::assistant::engine::say_host(d, conv, why);
        }
        return proto::ok(
            id,
            json!({"conversation": conv, "heard": heard.text, "said": why}),
        );
    }
    // Only the person's voice (A17.11 part 2), when they turned it on and she knows their voice.
    if let Some(why) = voice_check(d, conv, &samples, &heard) {
        crate::assistant::engine::not_heard(conv, &heard.text, why);
        // In the follow-up window it may be someone else's speech nearby: nothing is said back.
        if !follow {
            crate::assistant::engine::say_host(d, conv, why);
        }
        return proto::ok(
            id,
            json!({"conversation": conv, "heard": heard.text, "said": why, "voice_check": false}),
        );
    }
    let mut tp = Map::new();
    tp.insert("text".into(), json!(heard.text));
    tp.insert("conversation".into(), json!(conv));
    // Spoken words go where the orchestrator says, as typed ones do: the stream opened at key-down is only the warm
    // one a new request takes (2026-11-29: without this every spoken request skipped routing, the floor's yes and no,
    // and the console and card words; only typed requests were ever routed, and only those were tested).
    tp.insert("route".into(), json!(true));
    tp.insert("source".into(), json!("voice"));
    if !heard.doubt.is_empty() {
        tp.insert(
            "doubt".into(),
            json!(heard
                .doubt
                .iter()
                .map(|(w, p)| json!({"w": w, "p": p}))
                .collect::<Vec<_>>()),
        );
    }
    if crate::wake::opens_follow_up(by_name, follow, {
        let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
        cfg.assistant.follow_up_after_key
    }) {
        crate::wake::note_voice_request();
    } else {
        crate::wake::forget_voice_request();
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let r = crate::assistant::engine::turn(d, id, &tp, &tx);
    // Some answers (the floor's yes or no) reply on the channel instead of returning: read it, don't drop it.
    let r = if r.is_null() {
        rx.try_recv().unwrap_or(Value::Null)
    } else {
        r
    };
    // Answered by the host, not by her (no turn of hers will speak it): said aloud, a refusal too.
    if r.get("turn").is_none() {
        let words = r["said"]
            .as_str()
            .or_else(|| r["error"]["message"].as_str())
            .unwrap_or("");
        let to = r["stream"].as_i64().unwrap_or(conv);
        if !words.is_empty() && r.get("results").is_none() && r["spoken"] != json!(true) {
            crate::assistant::engine::say_host(d, to, words);
        }
    }
    let mut out = json!({"conversation": conv, "heard": heard.text, "hear_ms": heard.ms});
    if let Some(t) = r.get("turn") {
        out["turn"] = t.clone();
    }
    // Answered by the host (the floor's yes or no, a tab, the console): what it said, and where.
    if let Some(v) = r.get("said").filter(|v| !v.is_null()) {
        out["said"] = v.clone();
    }
    // The stream the words went to (routed: not always the one opened at key-down).
    if let Some(v) = r
        .get("stream")
        .or_else(|| r.get("conversation"))
        .filter(|v| v.is_i64())
    {
        out["stream"] = v.clone();
    }
    if r["ok"] == json!(false) {
        return r;
    }
    proto::ok(id, out)
}

/// The voice check's verdict: `None` runs the request; `Some(words)` says why it doesn't.
fn voice_check(d: &Arc<Daemon>, conv: i64, samples: &[i16], heard: &Heard) -> Option<&'static str> {
    let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
    if !cfg.assistant.voice_check {
        return None;
    }
    // While a preview waits, whatever is said may be her reading of a yes: it is checked as harder than other speech.
    let yes = crate::assistant::engine::waits_for_yes(conv);
    match crate::voiceprint::score(d, samples, &heard.segments) {
        // No voiceprint yet: nothing to compare with (Settings says to enrol).
        None => None,
        Some(Err(e)) => {
            eprintln!("katnissd: voice check: {e}");
            // A yes that would send something never goes through unchecked.
            yes.then_some("I couldn't check that it was you, so nothing was sent.")
        }
        Some(Ok((score, emb))) => {
            if yes {
                return (!crate::voiceprint::yes_counts(score))
                    .then_some("That didn't sound like you, so nothing was sent.");
            }
            match crate::voiceprint::zone(score) {
                crate::voiceprint::Zone::Act => {
                    crate::voiceprint::learn(d, score, &emb);
                    None
                }
                crate::voiceprint::Zone::Ask => {
                    Some("That didn't sound quite like you. Say it again?")
                }
                crate::voiceprint::Zone::Drop => Some("That didn't sound like you."),
            }
        }
    }
}

/// `listen_cancel`: the person let go without wanting a turn; the recording is dropped and nothing runs.
pub fn cancel(d: &Arc<Daemon>, id: u64, _p: &Map<String, Value>) -> Value {
    let Some(mut h) = lock(&HOLD).take() else {
        return proto::ok(id, json!({"said": "Okay."}));
    };
    drop(end_hold(&mut h, false));
    let mut sp = Map::new();
    sp.insert("conversation".into(), json!(h.conv));
    crate::assistant::engine::stop(d, &sp);
    crate::face::level("mic", 0.0, None);
    // No turn began, so no turn event folds her face: take it off the Island now; the console's fresh card goes too.
    crate::face::dismiss();
    crate::assistant::engine::console_listening(None);
    proto::ok(id, json!({"said": "Okay."}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_started_by_her_name_ends_when_the_person_stops() {
        let mut e = Endpoint::default();
        // Nothing said: closed after 4 s, no turn.
        let silent: Vec<Option<bool>> = (0..120).map(|_| e.step(0.05)).collect();
        assert_eq!(silent.last(), Some(&Some(false)));
        assert!(silent[..119].iter().all(Option::is_none));
        // Speech, a short pause inside it, then 0.9 s of quiet: done.
        let mut e = Endpoint::default();
        for _ in 0..30 {
            assert_eq!(e.step(0.6), None);
        }
        for _ in 0..10 {
            assert_eq!(e.step(0.1), None, "a breath is not the end");
        }
        for _ in 0..30 {
            assert_eq!(e.step(0.6), None);
        }
        let ends: Vec<Option<bool>> = (0..27).map(|_| e.step(0.1)).collect();
        assert_eq!(ends.last(), Some(&Some(true)));
    }

    #[test]
    fn a_pause_to_think_does_not_end_a_request_but_a_finished_sentence_does() {
        let sec = RATE as usize;
        let think = Timing::from_secs(4, 1, 3);
        // Said nothing yet: 4 s of grace, then no model call.
        assert_eq!(
            judge(false, 3 * sec, 3 * sec, None, think),
            Ok(Verdict::Wait)
        );
        assert_eq!(
            judge(false, 4 * sec, 4 * sec, None, think),
            Ok(Verdict::Cancel)
        );
        // Spoke, quiet for half a second: wait.
        assert_eq!(
            judge(true, 5 * sec, sec / 2, None, think),
            Ok(Verdict::Wait)
        );
        // A second of quiet: the words are read (`Err`), and a finished sentence ends it, an unfinished one waits ...
        assert_eq!(judge(true, 5 * sec, sec, None, think), Err(()));
        assert_eq!(
            judge(true, 5 * sec, sec, Some(true), think),
            Ok(Verdict::End)
        );
        assert_eq!(
            judge(true, 5 * sec, 2 * sec, Some(false), think),
            Ok(Verdict::Wait)
        );
        // ... until the person has been quiet for think_secs.
        assert_eq!(
            judge(true, 6 * sec, 3 * sec, Some(false), think),
            Ok(Verdict::End)
        );
        assert!(ends_sentence("Open the sprint view.") && ends_sentence("Is it ready?"));
        assert!(!ends_sentence("Open the sprint view and") && !ends_sentence("so,"));
    }

    #[test]
    fn parakeet_is_chosen_only_when_it_is_installed() {
        assert_eq!(pick_engine("parakeet", true), "parakeet");
        assert_eq!(pick_engine("parakeet", false), "whisper");
        assert_eq!(pick_engine("whisper", true), "whisper");
    }

    #[test]
    fn a_blank_short_clip_is_heard_said_twice_and_kept_once() {
        assert!(is_blank("") && is_blank("... ...") && is_blank("…"));
        assert!(!is_blank("Yes."));
        assert_eq!(halve("Yes. Yes."), "Yes.");
        assert_eq!(halve("Right, right"), "Right");
        assert_eq!(halve("send it send it"), "send it");
        assert_eq!(halve("Yes."), "Yes.");
        assert_eq!(halve("yes to the first"), "yes to the first");
    }

    #[test]
    fn the_boost_list_has_her_names_first_without_duplicates_or_everyday_words() {
        let known = [
            "Jazer",
            "jazer",
            "Jira",
            "timer",
            "todo",
            "BUGS-93",
            "Robin Stone",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            boost_words("PayCo, Keycloak\nPaygate,  ", known),
            [
                "PayCo",
                "Keycloak",
                "Paygate",
                "Katniss",
                "Jazer",
                "Jira",
                "BUGS-93",
                "Robin Stone"
            ]
        );
        let many: Vec<String> = (0..400).map(|i| format!("Name{i}")).collect();
        assert_eq!(boost_words("", many).len(), MAX_BOOST_WORDS);
    }

    #[test]
    fn whispers_loops_are_kept_once() {
        assert_eq!(
            collapse_repeats("Can you open Google Chrome? Can you open Google Chrome? Can you open Google Chrome?"),
            "Can you open Google Chrome?"
        );
        assert_eq!(
            collapse_repeats("What are my open Jira tickets for today? What are my open Jira tickets for today? What are my open Jira"),
            "What are my open Jira tickets for today?"
        );
        assert_eq!(
            collapse_repeats("Send it. Then check Slack."),
            "Send it. Then check Slack."
        );
        assert_eq!(collapse_repeats("very very good"), "very very good");
        // Without stops (real use, 2026-11-29).
        assert_eq!(
            collapse_repeats(
                "close Google Chrome, Google Chrome, Google Chrome, Google Chrome, Google Chrome"
            ),
            "close Google Chrome"
        );
        assert_eq!(
            collapse_repeats(
                "tell me my remaining tasks tell me my remaining tasks tell me my remaining tasks"
            ),
            "tell me my remaining tasks"
        );
        assert_eq!(
            collapse_repeats("move it to done done done"),
            "move it to done"
        );
        assert_eq!(collapse_repeats("no no"), "no no");
    }

    #[test]
    fn whispers_silence_words_are_not_a_request() {
        for t in [
            "",
            " Thank you. ",
            "you",
            "[BLANK_AUDIO]",
            "Thanks for watching!",
        ] {
            assert!(is_noise(t), "{t:?}");
        }
        assert!(!is_noise("start a timer for tea"));
    }
}
