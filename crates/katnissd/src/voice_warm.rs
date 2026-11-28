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
/// line starts (held audio plus a lead-in of silence) covers (RATE - 1) x the rest of the line plus MARGIN_SECS; at most
/// LEAD_MAX_SECS of silence goes before her first word, past that it waits for another chunk.
const RATE: f64 = 1.05;
const CHARS_PER_SEC: f64 = 14.0;
const MARGIN_SECS: f64 = 1.2;
const LEAD_MAX_SECS: f64 = 0.6;

/// How long the helper stays loaded without a line.
pub const IDLE: Duration = Duration::from_secs(300);

struct Helper {
    voice: &'static str,
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    events: Receiver<String>,
    last: Instant,
}

/// The idle helper (`None` while a line is playing: the copying thread holds it).
static HELPER: Mutex<Option<Helper>> = Mutex::new(None);
/// The pid of the helper while it speaks a line.
static BUSY: Mutex<Option<u32>> = Mutex::new(None);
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
    },
}

impl Player {
    fn alive(&mut self) -> bool {
        match self {
            Player::Proc(p) => matches!(p.try_wait(), Ok(None)),
            Player::Pace { start, secs, open } => {
                *open || start.is_some_and(|t| t.elapsed().as_secs_f64() < *secs)
            }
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
            Some(Player::Pace { start, secs, .. }) => {
                start.get_or_insert_with(Instant::now);
                *secs += buf.len() as f64 / 4.0 / 24_000.0;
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
    let r = voices::render(voice, tts, "", Path::new("/"));
    let mut args = r.args.clone();
    args[2] = "-".into(); // audio to stdout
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
                return Err("the voice didn't load".into());
            }
        }
    }
    Ok(Helper {
        voice: voice.id,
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
            let mut h = lock(&HELPER);
            if h.as_ref().is_some_and(|x| x.last.elapsed() > IDLE) {
                if let Some(mut x) = h.take() {
                    let _ = x.child.kill();
                    let _ = x.child.wait();
                }
            }
        });
    });
}

/// Stops what is playing: the player, and the rest of the line the helper is making.
pub fn stop() {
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

/// Says `text` in the Qwen persona `voice`; returns once the first audio is playing, with the ms it took.
pub fn speak(
    voice: &'static Voice,
    tts: &Path,
    text: &str,
    mood: Option<&str>,
) -> Result<u64, String> {
    reaper();
    stop();
    // Wait for a line still finishing (it was told to stop) to hand the helper back.
    let deadline = Instant::now() + Duration::from_secs(15);
    while lock(&BUSY).is_some() {
        if Instant::now() > deadline {
            return Err("the voice is still busy".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let started = Instant::now();
    let mut helper = {
        let mut slot = lock(&HELPER);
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
    while helper.events.try_recv().is_ok() {}
    let line = line_for(voice, tts, text, mood);
    if writeln!(helper.stdin, "{line}")
        .and_then(|_| helper.stdin.flush())
        .is_err()
    {
        let _ = helper.child.kill();
        return Err("the voice stopped; try again".into());
    }
    let mut sink: Option<Box<dyn Write + Send>> = if discard() {
        *lock(&PLAYER) = Some(Player::Pace {
            start: None,
            secs: 0.0,
            open: true,
        });
        Some(Box::new(PaceWriter))
    } else {
        let mut player = Command::new("pw-play")
            .args([
                "--raw",
                "--format",
                "f32",
                "--rate",
                "24000",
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
            made += n as f64 / 4.0 / 24_000.0;
            if !streaming {
                held.extend_from_slice(&buf);
                let need = (RATE - 1.0) * (est_secs - made).max(0.0) + MARGIN_SECS;
                if made + LEAD_MAX_SECS < need {
                    continue;
                }
                streaming = true;
                // a lead-in of silence makes up the rest, so her first word needn't wait for another chunk
                let lead = ((need - made).max(0.0) * 24_000.0) as usize * 4;
                buf = vec![0u8; lead];
                buf.append(&mut held);
            }
            if first {
                let _ = first_tx.send(started.elapsed().as_millis() as u64);
                first = false;
            }
            if let Some(s) = sink.as_mut() {
                if s.write_all(&buf).is_err() {
                    sink = None; // stopped: keep reading to the end of the line
                }
            }
        }
        if !held.is_empty() {
            // a short line that ended before the cushion was reached
            if first {
                let _ = first_tx.send(started.elapsed().as_millis() as u64);
            }
            if let Some(s) = sink.as_mut() {
                let _ = s.write_all(&held);
            }
        }
        drop(sink);
        helper.last = Instant::now();
        let alive = matches!(helper.child.try_wait(), Ok(None));
        if alive {
            *lock(&HELPER) = Some(helper);
        }
        *lock(&BUSY) = None;
    });
    first_rx
        .recv_timeout(Duration::from_secs(30))
        .map_err(|_| "the voice made no sound".to_string())
}

/// A WAV header for 24 kHz mono 32-bit float audio of `bytes` bytes.
pub fn wav_f32_header(bytes: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + bytes).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&24_000u32.to_le_bytes());
    h.extend_from_slice(&(24_000u32 * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&32u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&bytes.to_le_bytes());
    h
}

/// Renders `text` in the Qwen persona `voice` into a WAV at `out` without playing it (lines said ahead: the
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
    if playing() {
        return Err("busy speaking".into());
    }
    let mut helper = {
        let mut slot = lock(&HELPER);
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
    *lock(&BUSY) = Some(helper.child.id());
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
        let tmp = out.with_extension("part");
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(&wav_f32_header(pcm.len() as u32))
            .and_then(|_| f.write_all(&pcm))
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, out).map_err(|e| e.to_string())
    })();
    helper.last = Instant::now();
    if matches!(helper.child.try_wait(), Ok(None)) {
        *lock(&HELPER) = Some(helper);
    }
    *lock(&BUSY) = None;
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
