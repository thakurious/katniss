//! The warm Qwen voice (PLAN A17.11, D45): one `katniss-tts` (native/qwen-tts.sh) kept running for the chosen persona,
//! so a line starts playing about 0.75 s after it is sent instead of after a cold load (S7). Its audio comes out as it
//! is made (length-prefixed f32 chunks, a zero length ending each line) and goes straight into `pw-play`. It loads on
//! first use, switches when the persona changes, and exits after five minutes without a line, so the ~2.5 GB of
//! shared GPU memory goes back (D4's rule for models). `stop` ends the player and tells the helper (SIGUSR1) to drop
//! the rest of the line.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use katniss_core::voices::{self, Voice};

/// Measured on the Arc GPU (8 threads, chunk 12, context 12): ~1 s to the first 1 s chunk, then 1.03-1.05 s of work per
/// second of speech with ~0.25 s of jitter; she speaks 13-15 characters a second. What is ahead of the player when a
/// line starts (held audio plus a lead-in of silence) covers (pace - 1) x the rest of the line plus the margin
/// (`Engine::pace`: Qwen 1.05 and 1.2 s; Phonon, far faster than real time, none: D63); at most
/// LEAD_MAX_SECS of silence goes before her first word, past that it waits for another chunk.
const CHARS_PER_SEC: f64 = 14.0;
const LEAD_MAX_SECS: f64 = 0.6;

/// How long the helper stays loaded without a line.
pub const IDLE: Duration = Duration::from_secs(300);

struct Helper {
    voice: &'static str,
    /// Its audio's sample rate (from its READY line: Qwen 24 kHz, Supertonic 44.1 kHz).
    rate: u32,
    /// How much longer than real time it takes to make speech (the cushion before a line plays is sized from it).
    pace: f64,
    /// The least it is ever taken to be (its engine's measured pace), and the seconds of audio held on top.
    floor: f64,
    margin: f64,
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    events: Receiver<String>,
    last: Instant,
}

/// The idle helper (`None` while a line is playing: the copying thread holds it).
static HELPER: Mutex<Option<Helper>> = Mutex::new(None);
/// A second helper that only renders lines ahead, for the sherpa voices (small and on the CPU: a second copy costs
/// little, and rendering ahead then never waits for her to finish a line). Qwen keeps one helper: its GPU memory is
/// too large to double.
static RENDERER: Mutex<Option<Helper>> = Mutex::new(None);
/// Renders on the render helper go one at a time.
static RENDERING: Mutex<()> = Mutex::new(());
/// The pid of the helper while it speaks a line.
static BUSY: Mutex<Option<u32>> = Mutex::new(None);
/// A background render (a line said ahead) holds the GPU helper; a live line pre-empts it (`preempt_render`).
static RENDER_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RENDER_ABORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A live line or the talk key wins over a line being rendered ahead: the render is cut short and thrown away (it
/// is rendered again later), so her reply never waits for it. Measured before: replies 3.5 s late, 2026-11-29.
pub fn preempt_render() {
    use std::sync::atomic::Ordering;
    if !RENDER_ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    RENDER_ABORTED.store(true, Ordering::SeqCst);
    if let Some(pid) = *lock(&BUSY) {
        let _ = Command::new("kill")
            .args(["-USR1", &pid.to_string()])
            .status();
    }
    crate::trace::ev("voice", "render_preempted", serde_json::json!({}));
}
static PLAYER: Mutex<Option<Player>> = Mutex::new(None);
static REAPER: Once = Once::new();

/// Where her audio goes: `pw-play`, or (`KATNISS_VOICE_SINK=discard`, the live evaluation) nowhere, at the pace it
/// would play, so the timings are the real voice's without a sound in the room.
enum Player {
    Proc(Child),
    Pace {
        start: Option<Instant>,
        secs: f64,
        open: bool,
        rate: f64,
    },
}

impl Player {
    fn alive(&mut self) -> bool {
        match self {
            Player::Proc(p) => matches!(p.try_wait(), Ok(None)),
            Player::Pace {
                start, secs, open, ..
            } => *open || start.is_some_and(|t| t.elapsed().as_secs_f64() < *secs),
        }
    }
    fn kill(self) {
        if let Player::Proc(mut p) = self {
            let _ = p.kill();
            let _ = p.wait();
        }
    }
}

/// Whether audio is thrown away at playing pace instead of played (`KATNISS_VOICE_SINK=discard`).
pub fn discard() -> bool {
    std::env::var("KATNISS_VOICE_SINK").is_ok_and(|v| v == "discard")
}

/// Writes 24 kHz mono f32 into the paced nothing of [`Player::Pace`].
struct PaceWriter;

impl Write for PaceWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match lock(&PLAYER).as_mut() {
            Some(Player::Pace {
                start, secs, rate, ..
            }) => {
                start.get_or_insert_with(Instant::now);
                *secs += buf.len() as f64 / 4.0 / *rate;
                Ok(buf.len())
            }
            _ => Err(std::io::ErrorKind::BrokenPipe.into()),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for PaceWriter {
    fn drop(&mut self) {
        if let Some(Player::Pace { open, .. }) = lock(&PLAYER).as_mut() {
            *open = false;
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn spawn(voice: &'static Voice, tts: &Path) -> Result<Helper, String> {
    let r = voices::warm(voice, tts).ok_or("this voice has no warm helper installed")?;
    let args = r.args.clone();
    let mut child = Command::new(&r.bin)
        .args(&args)
        .envs(r.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't start {}: {e}", r.bin.display()))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let (tx, events) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if ["READY", "FIRST", "DONE", "ERROR"]
                .iter()
                .any(|k| line.starts_with(k))
                && tx.send(line).is_err()
            {
                break;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(90);
    let rate: u32 = loop {
        match events.recv_timeout(Duration::from_millis(200)) {
            Ok(l) if l.starts_with("READY") => {
                break l
                    .split_whitespace()
                    .nth(2)
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(24_000);
            }
            Ok(l) if l.starts_with("ERROR") => {
                let _ = child.kill();
                return Err(l.trim_start_matches("ERROR ").to_string());
            }
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
            Err(_) => {
                let _ = child.kill();
                return Err("the voice didn't load".into());
            }
        }
    };
    Ok(Helper {
        voice: voice.id,
        rate,
        // Qwen streams at ~1.05 x real time here, Phonon at ~0.08 x (`Engine::pace`).
        pace: voice.engine.pace().0,
        floor: voice.engine.pace().0,
        margin: voice.engine.pace().1,
        child,
        stdin,
        stdout,
        events,
        last: Instant::now(),
    })
}

fn reaper() {
    REAPER.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(30));
            reap_styler();
            // Either helper in use keeps both: she is in a conversation.
            let busy_render = lock(&RENDERER)
                .as_ref()
                .is_some_and(|x| x.last.elapsed() < IDLE);
            let busy_live = lock(&HELPER)
                .as_ref()
                .is_some_and(|x| x.last.elapsed() < IDLE);
            for slot in [&HELPER, &RENDERER] {
                let mut h = lock(slot);
                if !busy_render && !busy_live && h.as_ref().is_some_and(|x| x.last.elapsed() > IDLE)
                {
                    if let Some(mut x) = h.take() {
                        let _ = x.child.kill();
                        let _ = x.child.wait();
                    }
                }
            }
        });
    });
}

/// Puts a helper back in its slot; if another took the slot meanwhile (two lines raced to load one), this one stops.
fn give_back(slot: &Mutex<Option<Helper>>, mut helper: Helper) {
    if !matches!(helper.child.try_wait(), Ok(None)) {
        return;
    }
    let mut s = lock(slot);
    if s.is_some() {
        let _ = helper.child.kill();
        let _ = helper.child.wait();
    } else {
        *s = Some(helper);
    }
}

/// Stops what is playing: the player, and the rest of the line the helper is making.
pub fn stop() {
    crate::levels::speech_stop();
    if let Some(p) = lock(&PLAYER).take() {
        p.kill();
    }
    if let Some(pid) = *lock(&BUSY) {
        let _ = Command::new("kill")
            .args(["-USR1", &pid.to_string()])
            .status();
    }
}

/// Whether a line is still being made or played.
pub fn playing() -> bool {
    lock(&BUSY).is_some() || lock(&PLAYER).as_mut().is_some_and(Player::alive)
}

/// Whether the helper is loaded (for the doctor and tests).
pub fn loaded() -> Option<&'static str> {
    lock(&HELPER).as_ref().map(|h| h.voice)
}

/// Says `text` in `voice` through its warm helper (a Qwen persona, or a sherpa voice with `katniss-say`); returns once
/// the first audio is playing, with the ms it took.
pub fn speak(
    voice: &'static Voice,
    tts: &Path,
    text: &str,
    mood: Option<&str>,
) -> Result<u64, String> {
    reaper();
    stop();
    preempt_render();
    // The GPU's other work (the indexer) waits while a GPU voice speaks; a CPU voice needs no room there (D63).
    if voice.engine.gpu() {
        crate::gpu::claim();
    }
    let asked = Instant::now();
    // Wait for a line still finishing (it was told to stop) to hand the helper back.
    let deadline = Instant::now() + Duration::from_secs(15);
    while lock(&BUSY).is_some() {
        if Instant::now() > deadline {
            return Err("the voice is still busy".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let started = Instant::now();
    let waited_ms = (started - asked).as_millis() as u64;
    let mut loaded = true;
    let mut helper = {
        let mut slot = lock(&HELPER);
        match slot.take() {
            Some(h) if h.voice == voice.id => h,
            other => {
                if let Some(mut old) = other {
                    let _ = old.child.kill();
                    let _ = old.child.wait();
                }
                loaded = false;
                spawn(voice, tts)?
            }
        }
    };
    crate::trace::ev(
        "voice",
        "line",
        serde_json::json!({"voice": voice.id, "chars": text.chars().count(), "text": text.chars().take(80).collect::<String>(),
                           "waited_for_helper_ms": waited_ms, "helper_was_loaded": loaded,
                           "load_ms": if loaded { 0 } else { started.elapsed().as_millis() as u64 }}),
    );
    // What else is busy while she speaks (read off the voice's thread: it takes 200 ms).
    std::thread::spawn(|| crate::trace::ev("gpu", "machine", crate::trace::machine()));
    while helper.events.try_recv().is_ok() {}
    let line = line_for(voice, tts, text, mood);
    if writeln!(helper.stdin, "{line}")
        .and_then(|_| helper.stdin.flush())
        .is_err()
    {
        let _ = helper.child.kill();
        return Err("the voice stopped; try again".into());
    }
    let rate_arg = helper.rate.to_string();
    let (pace, margin) = (helper.pace, helper.margin);
    let rate = f64::from(helper.rate);
    let mut sink: Option<Box<dyn Write + Send>> = if discard() {
        *lock(&PLAYER) = Some(Player::Pace {
            start: None,
            secs: 0.0,
            open: true,
            rate: f64::from(helper.rate),
        });
        Some(Box::new(PaceWriter))
    } else {
        let mut player = Command::new("pw-play")
            .args([
                "--raw",
                "--format",
                "f32",
                "--rate",
                &rate_arg,
                "--channels",
                "1",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("can't play: {e}"))?;
        let stdin = player.stdin.take();
        *lock(&PLAYER) = Some(Player::Proc(player));
        stdin.map(|s| Box::new(s) as Box<dyn Write + Send>)
    };
    *lock(&BUSY) = Some(helper.child.id());
    let (first_tx, first_rx) = mpsc::channel();
    // Qwen makes speech at ~1.03-1.05 x real time here, so streaming straight out would starve the player between
    // chunks (cuts every second). The shortfall is paid once, before the line plays (PLAN A17.11, live use).
    let est_secs = text.chars().count() as f64 / CHARS_PER_SEC;
    std::thread::spawn(move || {
        let mut len = [0u8; 4];
        let mut first = true;
        let mut buf = Vec::new();
        let mut held: Vec<u8> = Vec::new();
        let (mut made, mut streaming) = (0.0f64, false);
        // The trace: when the player started, how much audio it has been given, and how often it ran dry.
        let mut play_from: Option<Instant> = None;
        let (mut given, mut starved_ms, mut gaps, mut chunk) = (0.0f64, 0.0f64, 0u32, 0u32);
        // Its real speed, from the first chunk to the last (the first carries start-up): the next line's cushion.
        let mut first_chunk: Option<(Instant, f64)> = None;
        loop {
            if helper.stdout.read_exact(&mut len).is_err() {
                break;
            }
            let n = u32::from_le_bytes(len) as usize;
            if n == 0 {
                break;
            }
            buf.resize(n, 0);
            if helper.stdout.read_exact(&mut buf).is_err() {
                break;
            }
            made += n as f64 / 4.0 / rate;
            if first_chunk.is_none() {
                first_chunk = Some((Instant::now(), made));
            }
            if !streaming {
                held.extend_from_slice(&buf);
                let need = (pace - 1.0) * (est_secs - made).max(0.0) + margin;
                if made + LEAD_MAX_SECS < need {
                    continue;
                }
                streaming = true;
                // a lead-in of silence makes up the rest, so her first word needn't wait for another chunk
                let lead = ((need - made).max(0.0) * rate) as usize * 4;
                buf = vec![0u8; lead];
                buf.append(&mut held);
            }
            if first {
                let _ = first_tx.send(started.elapsed().as_millis() as u64);
                first = false;
                crate::levels::speech_start();
            }
            let audio = buf.len() as f64 / 4.0 / rate;
            let at = play_from
                .get_or_insert_with(Instant::now)
                .elapsed()
                .as_secs_f64();
            // Audio still queued ahead of the player when this block came; below zero it had run dry that long.
            let lead = given - at;
            if lead < -0.02 {
                starved_ms += -lead * 1000.0;
                gaps += 1;
                given = at;
            }
            given += audio;
            chunk += 1;
            crate::trace::ev(
                "voice",
                "chunk",
                serde_json::json!({"i": chunk, "audio_s": (audio * 1000.0).round() / 1000.0, "made_s": (made * 100.0).round() / 100.0,
                                   "since_line_s": (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
                                   "lead_ms": (lead * 1000.0).round()}),
            );
            if let Some(s) = sink.as_mut() {
                if s.write_all(&buf).is_err() {
                    sink = None; // stopped: keep reading to the end of the line
                } else {
                    // Her light follows this block when it is heard (A17.12).
                    crate::levels::speech_block(&f32s(&buf), rate as u32);
                }
            }
        }
        if !held.is_empty() {
            // a short line that ended before the cushion was reached
            if first {
                let _ = first_tx.send(started.elapsed().as_millis() as u64);
            }
            if let Some(s) = sink.as_mut() {
                if s.write_all(&held).is_ok() {
                    crate::levels::speech_clip(&f32s(&held), rate as u32);
                }
            }
        }
        drop(sink);
        crate::levels::line_done();
        let took = started.elapsed().as_secs_f64();
        if let Some((t1, m1)) = first_chunk {
            let span = made - m1;
            // A voice far faster than real time is held back by the player (its pipe fills), so what it seems to take
            // is the playing time, not its speed: nothing to learn (D63, measured 0.88 x on a 12 x voice).
            if span > 1.5 && helper.floor >= 1.0 {
                let measured = (t1.elapsed().as_secs_f64() / span).clamp(0.8, 4.0);
                // Learn quickly when slower (a pause is worse than a moment's wait), slowly when faster.
                let w = if measured > helper.pace { 0.6 } else { 0.25 };
                helper.pace = (helper.pace * (1.0 - w) + measured * w).clamp(helper.floor, 4.0);
                crate::trace::ev(
                    "voice",
                    "pace",
                    serde_json::json!({"measured": (measured * 100.0).round() / 100.0,
                                                                      "next_cushion_pace": (helper.pace * 100.0).round() / 100.0}),
                );
            }
        }
        crate::trace::ev(
            "voice",
            "line_done",
            serde_json::json!({"audio_s": (made * 100.0).round() / 100.0, "took_s": (took * 100.0).round() / 100.0,
                               "made_x_real_time": if made > 0.0 { ((took / made) * 100.0).round() / 100.0 } else { 0.0 },
                               "starved_ms": starved_ms.round(), "gaps": gaps, "chunks": chunk}),
        );
        helper.last = Instant::now();
        give_back(&HELPER, helper);
        *lock(&BUSY) = None;
    });
    first_rx
        .recv_timeout(Duration::from_secs(30))
        .map_err(|_| "the voice made no sound".to_string())
}

/// Little-endian f32 samples from the helper's bytes.
fn f32s(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// A WAV header for 24 kHz mono 32-bit float audio of `bytes` bytes.
pub fn wav_f32_header(bytes: u32) -> Vec<u8> {
    wav_f32_header_at(bytes, 24_000)
}

/// A WAV header for mono 32-bit float audio at `rate` Hz.
pub fn wav_f32_header_at(bytes: u32, rate: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + bytes).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&rate.to_le_bytes());
    h.extend_from_slice(&(rate * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&32u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&bytes.to_le_bytes());
    h
}

/// Renders `text` in `voice` (a Qwen persona, or a sherpa voice with its warm helper) into a WAV at `out` without playing it (lines said ahead: the
/// acknowledgements, a host line prepared while she is quiet). Only while nothing is being said: it gives up rather
/// than wait for a line, since a live line matters more than a line for later.
pub fn render_wav(
    voice: &'static Voice,
    tts: &Path,
    text: &str,
    mood: Option<&str>,
    out: &Path,
) -> Result<(), String> {
    reaper();
    let qwen = voice.engine.gpu();
    if qwen && playing() {
        return Err("busy speaking".into());
    }
    let slot_ref = if qwen { &HELPER } else { &RENDERER };
    let _one_at_a_time = (!qwen).then(|| lock(&RENDERING));
    let mut helper = {
        let mut slot = lock(slot_ref);
        match slot.take() {
            Some(h) if h.voice == voice.id => h,
            other => {
                if let Some(mut old) = other {
                    let _ = old.child.kill();
                    let _ = old.child.wait();
                }
                spawn(voice, tts)?
            }
        }
    };
    if qwen {
        *lock(&BUSY) = Some(helper.child.id());
        RENDER_ABORTED.store(false, std::sync::atomic::Ordering::SeqCst);
        RENDER_ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let render_start = Instant::now();
    let result = (|| {
        while helper.events.try_recv().is_ok() {}
        let line = line_for(voice, tts, text, mood);
        writeln!(helper.stdin, "{line}")
            .and_then(|_| helper.stdin.flush())
            .map_err(|_| "the voice stopped".to_string())?;
        let mut pcm = Vec::new();
        let mut len = [0u8; 4];
        let mut buf = Vec::new();
        loop {
            helper
                .stdout
                .read_exact(&mut len)
                .map_err(|e| e.to_string())?;
            let n = u32::from_le_bytes(len) as usize;
            if n == 0 {
                break;
            }
            buf.resize(n, 0);
            helper
                .stdout
                .read_exact(&mut buf)
                .map_err(|e| e.to_string())?;
            pcm.extend_from_slice(&buf);
        }
        if pcm.is_empty() {
            return Err("no audio".to_string());
        }
        if RENDER_ABORTED.swap(false, std::sync::atomic::Ordering::SeqCst) {
            return Err("pre-empted by a live line".to_string());
        }
        let tmp = out.with_extension("part");
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(&wav_f32_header_at(pcm.len() as u32, helper.rate))
            .and_then(|_| f.write_all(&pcm))
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, out).map_err(|e| e.to_string())
    })();
    helper.last = Instant::now();
    give_back(slot_ref, helper);
    if qwen {
        *lock(&BUSY) = None;
        RENDER_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    crate::trace::ev(
        "clips",
        "render",
        serde_json::json!({"ms": render_start.elapsed().as_millis() as u64, "ok": result.is_ok(),
                           "text": text.chars().take(60).collect::<String>(), "error": result.as_ref().err()}),
    );
    result
}

/// The take of a persona's emotion bank a mood picks (`<tts>/qwen/voices/<persona>/<mood>.wav`), or `base` (the
/// persona's own reference) when the mood is none or the bank has no such take.
pub fn take_for(voice: &Voice, tts: &Path, mood: Option<&str>) -> String {
    match (voice.engine, mood) {
        (voices::Engine::Qwen(id), Some(m)) if voices::is_mood(m) => {
            let p = tts.join("qwen/voices").join(id).join(format!("{m}.wav"));
            if p.exists() {
                m.to_string()
            } else {
                "base".into()
            }
        }
        // A Phonon voice with emotion: a style that has a mood voice is that take (D63 (5)).
        (voices::Engine::Phonon { .. }, Some(m)) if voices::instant_style(voice, tts, m) => {
            m.to_string()
        }
        _ => "base".into(),
    }
}

/// The line as the helper reads it: `@<take>\t<text>` picks a take of the emotion bank for that line (stage 2's
/// native change), plain text speaks in the base voice.
pub fn line_for(voice: &Voice, tts: &Path, text: &str, mood: Option<&str>) -> String {
    let text = text.replace(['\n', '\r', '\t'], " ");
    match take_for(voice, tts, mood).as_str() {
        "base" => text,
        take => format!("@{take}\t{text}"),
    }
}

/// Loads `voice`'s warm helper in the background if it isn't loaded (the talk key went down: by the time her first
/// live line comes, the model is loaded; the first line of a session otherwise waited ≈ 6 s for a Qwen persona).
pub fn warm_up(voice: &'static Voice, tts: &Path) {
    if voices::warm(voice, tts).is_none()
        || lock(&HELPER).as_ref().is_some_and(|h| h.voice == voice.id)
    {
        return;
    }
    let tts = tts.to_path_buf();
    std::thread::spawn(move || {
        reaper();
        let mut slot = lock(&HELPER);
        if slot.as_ref().is_some_and(|h| h.voice == voice.id) || lock(&BUSY).is_some() {
            return;
        }
        if let Some(mut old) = slot.take() {
            let _ = old.child.kill();
            let _ = old.child.wait();
        }
        if let Ok(h) = spawn(voice, &tts) {
            *slot = Some(h);
        }
    });
}

/// The style voice: a Chatterbox helper cloned from a clip of her own voice, which renders her styled sentences ahead
/// (stage 4, the human: speech styles "when needed, only tastefully", without giving up speed). Its own slot: her
/// chosen voice keeps speaking while it works. Keyed by the reference clip.
static STYLER: Mutex<Option<(std::path::PathBuf, Helper)>> = Mutex::new(None);
static STYLING: Mutex<()> = Mutex::new(());

fn styler_helper(tts: &Path, reference: &Path) -> Result<Helper, String> {
    let r = voices::styler(tts, reference);
    let mut child = Command::new(&r.bin)
        .args(&r.args)
        .envs(r.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't start {}: {e}", r.bin.display()))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let (tx, events) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if ["READY", "FIRST", "DONE", "ERROR"]
                .iter()
                .any(|k| line.starts_with(k))
                && tx.send(line).is_err()
            {
                break;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match events.recv_timeout(Duration::from_millis(200)) {
            Ok(l) if l.starts_with("READY") => break,
            Ok(l) if l.starts_with("ERROR") => {
                let _ = child.kill();
                return Err(l.trim_start_matches("ERROR ").to_string());
            }
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
            Err(_) => {
                let _ = child.kill();
                return Err("the style voice didn't load".into());
            }
        }
    }
    Ok(Helper {
        voice: "style",
        rate: 24_000,
        pace: 1.3,
        floor: 1.3,
        margin: 1.2,
        child,
        stdin,
        stdout,
        events,
        last: Instant::now(),
    })
}

/// Loads the style voice for `reference` in the background if it isn't loaded.
pub fn warm_up_styler(tts: &Path, reference: &Path) {
    let mut slot = lock(&STYLER);
    if slot.as_ref().is_some_and(|(r, _)| r == reference) {
        return;
    }
    if let Some((_, mut old)) = slot.take() {
        let _ = old.child.kill();
        let _ = old.child.wait();
    }
    if let Ok(h) = styler_helper(tts, reference) {
        *slot = Some((reference.to_path_buf(), h));
    }
}

/// Renders a styled line (`[style] text`) with the style voice into a WAV at `out`, one at a time.
pub fn render_styled(tts: &Path, reference: &Path, line: &str, out: &Path) -> Result<(), String> {
    reaper();
    let _one = lock(&STYLING);
    let mut slot = lock(&STYLER);
    if !slot.as_ref().is_some_and(|(r, _)| r == reference) {
        if let Some((_, mut old)) = slot.take() {
            let _ = old.child.kill();
            let _ = old.child.wait();
        }
        *slot = Some((reference.to_path_buf(), styler_helper(tts, reference)?));
    }
    let (_, helper) = slot.as_mut().ok_or("no style voice")?;
    while helper.events.try_recv().is_ok() {}
    writeln!(helper.stdin, "{}", line.replace(['\n', '\r'], " "))
        .and_then(|_| helper.stdin.flush())
        .map_err(|_| "the style voice stopped".to_string())?;
    let mut pcm = Vec::new();
    let mut len = [0u8; 4];
    let mut buf = Vec::new();
    loop {
        helper
            .stdout
            .read_exact(&mut len)
            .map_err(|e| e.to_string())?;
        let n = u32::from_le_bytes(len) as usize;
        if n == 0 {
            break;
        }
        buf.resize(n, 0);
        helper
            .stdout
            .read_exact(&mut buf)
            .map_err(|e| e.to_string())?;
        pcm.extend_from_slice(&buf);
    }
    helper.last = Instant::now();
    if pcm.is_empty() {
        return Err("no audio".into());
    }
    let tmp = out.with_extension("part");
    let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    f.write_all(&wav_f32_header_at(pcm.len() as u32, 24_000))
        .and_then(|_| f.write_all(&pcm))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, out).map_err(|e| e.to_string())
}

/// Stops the style voice after five idle minutes (its GPU memory goes back).
fn reap_styler() {
    let mut slot = lock(&STYLER);
    if slot.as_ref().is_some_and(|(_, h)| h.last.elapsed() > IDLE) {
        if let Some((_, mut h)) = slot.take() {
            let _ = h.child.kill();
            let _ = h.child.wait();
        }
    }
}
