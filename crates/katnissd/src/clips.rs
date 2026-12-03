//! Lines rendered ahead (stage 1 of `docs/research/making-katniss-sound-human`): a live line pays the voice's start
//! (the warm Qwen persona ≈ 0.8–1 s, a sherpa voice ≈ 2–3 s to load and render), which is past the ≈ 600–700 ms where
//! silence starts to read as trouble. So her acknowledgements are rendered once per voice and kept on disk
//! (`~/.cache/katniss/voice-clips/<voice>/`), and the lines the engine knows a little before it needs them (a host
//! line when a tool starts, her own sentence while she waits for room) are rendered as soon as they are known. The
//! earcons (a short rising sound on key-down, a falling one on key-up) are made here too, from sine tones: no
//! downloaded sounds.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use katniss_core::voices::{self, Engine, Voice};

use crate::state::Daemon;

/// A render-ahead pass is running.
static WARMING: AtomicBool = AtomicBool::new(false);
static INFLIGHT: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
/// Sherpa renders run beside each other, two at most (each is a process of its own).
static RUNNING: AtomicUsize = AtomicUsize::new(0);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// FNV-1a: a stable file name for a line.
fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Where the clip of `text` in `voice` (and `mood`, for a voice with an emotion bank) is kept.
pub fn path(d: &Daemon, voice: &Voice, text: &str, mood: Option<&str>) -> PathBuf {
    let take = crate::voice_warm::take_for(voice, &voices::tts_dir(&d.paths.data_dir), mood);
    d.paths
        .cache_dir
        .join("voice-clips")
        .join(voice.id)
        .join(format!("{:016x}-{take}.wav", fnv(text.trim())))
}

fn usable(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.len() > 44)
}

/// The clip, waiting up to `wait` for one being rendered right now; `None` when there is none (say it live).
pub fn ready_or_wait(
    d: &Daemon,
    text: &str,
    mood: Option<&str>,
    wait: Duration,
) -> Option<PathBuf> {
    let p = path(d, crate::voice_ops::chosen(d), text, mood);
    let end = Instant::now() + wait;
    loop {
        if usable(&p) {
            return Some(p);
        }
        let rendering = lock(&INFLIGHT).as_ref().is_some_and(|s| s.contains(&p));
        if !rendering || Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Renders one line into `out` (a fresh file).
fn render(
    d: &Daemon,
    voice: &'static Voice,
    text: &str,
    mood: Option<&str>,
    out: &Path,
) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tts = voices::tts_dir(&d.paths.data_dir);
    if !voices::missing(voice, &tts).is_empty() {
        return Err("the voice isn't installed".into());
    }
    if voice.engine.gpu() || voices::warm(voice, &tts).is_some() {
        return crate::voice_warm::render_wav(voice, &tts, text, mood, out);
    }
    match voice.engine {
        Engine::Qwen(_) => unreachable!("rendered warm above"),
        _ => {
            let dir = d.paths.runtime_dir.join("voice-render").join(format!(
                "{:016x}",
                fnv(&format!("{text}{:?}", std::thread::current().id()))
            ));
            let r = crate::voice_ops::render_file(d, voice, text, &dir).map_err(|(_, m)| m);
            let r = r.and_then(|(wav, _)| {
                std::fs::copy(&wav, out.with_extension("part"))
                    .and_then(|_| std::fs::rename(out.with_extension("part"), out))
                    .map_err(|e| e.to_string())
            });
            let _ = std::fs::remove_dir_all(&dir);
            r
        }
    }
}

/// Starts rendering `text` in the chosen voice, unless it is ready or on its way.
pub fn prepare(d: &Arc<Daemon>, text: &str, mood: Option<&str>) {
    let voice = crate::voice_ops::chosen(d);
    // A GPU voice (a Qwen persona, a Chatterbox clone) has one helper: rendering ahead would make her live lines wait for it (measured: a
    // reply 5-9 s late). It streams its first audio in about a second anyway.
    if voice.engine.gpu() {
        return;
    }
    let p = path(d, voice, text, mood);
    if usable(&p) {
        return;
    }
    {
        let mut g = lock(&INFLIGHT);
        let set = g.get_or_insert_with(HashSet::new);
        if set.contains(&p) {
            return;
        }
        if !voice.engine.gpu() && RUNNING.load(Ordering::SeqCst) >= 2 {
            return;
        }
        set.insert(p.clone());
    }
    RUNNING.fetch_add(1, Ordering::SeqCst);
    let (d, text, mood) = (d.clone(), text.to_string(), mood.map(str::to_string));
    std::thread::spawn(move || {
        let r = render(&d, voice, &text, mood.as_deref(), &p);
        if let Err(e) = r {
            if e != "busy speaking" {
                eprintln!("katnissd: couldn't render ahead ({e}): {text}");
            }
        }
        RUNNING.fetch_sub(1, Ordering::SeqCst);
        if let Some(s) = lock(&INFLIGHT).as_mut() {
            s.remove(&p);
        }
    });
}

/// A short tone: notes (Hz, ms) one after another, each with a soft attack and release, 24 kHz mono f32.
pub fn tones(notes: &[(f32, u32)], gain: f32) -> Vec<f32> {
    let rate = 24_000.0f32;
    let mut out = Vec::new();
    for &(hz, ms) in notes {
        let n = (rate * ms as f32 / 1000.0) as usize;
        for i in 0..n {
            let t = i as f32 / rate;
            let attack = (i as f32 / (rate * 0.008)).min(1.0);
            let release = ((n - i) as f32 / (rate * 0.04)).min(1.0);
            // A sine with a quiet octave above: soft, not a beep.
            let s = (std::f32::consts::TAU * hz * t).sin()
                + 0.25 * (std::f32::consts::TAU * 2.0 * hz * t).sin();
            out.push(s * gain * attack * release / 1.25);
        }
    }
    out
}

/// The earcon files: key-down (rising) and key-up (falling), written once.
pub fn earcon(d: &Daemon, up: bool) -> Option<PathBuf> {
    let p = d.paths.cache_dir.join("voice-clips").join(if up {
        "earcon-up-1.wav"
    } else {
        "earcon-down-1.wav"
    });
    if usable(&p) {
        return Some(p);
    }
    let pcm = if up {
        tones(&[(784.0, 70), (587.0, 90)], 0.18)
    } else {
        tones(&[(587.0, 70), (784.0, 90)], 0.18)
    };
    let mut bytes = crate::voice_warm::wav_f32_header((pcm.len() * 4) as u32);
    for s in pcm {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::create_dir_all(p.parent()?).ok()?;
    std::fs::write(&p, bytes).ok()?;
    Some(p)
}

/// The news earcon (A18.5): three short rising tones, brighter than the key's two, so an announcement she makes unasked
/// never sounds like the start of a reply. Made once, kept beside the other clips.
pub fn news_earcon(d: &Daemon) -> Option<PathBuf> {
    let p = d
        .paths
        .cache_dir
        .join("voice-clips")
        .join("earcon-news-1.wav");
    if usable(&p) {
        return Some(p);
    }
    let pcm = tones(&[(659.0, 55), (880.0, 55), (1175.0, 110)], 0.14);
    let mut bytes = crate::voice_warm::wav_f32_header((pcm.len() * 4) as u32);
    for s in pcm {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::create_dir_all(p.parent()?).ok()?;
    std::fs::write(&p, bytes).ok()?;
    Some(p)
}

/// The clip her styled sentences are cloned from: her Qwen persona's own reference, or her Phonon voice's own clip
/// for the voice "with emotion" (none for the plain Phonon voices and the Supertonic backup).
pub fn style_reference(d: &Daemon) -> Option<PathBuf> {
    let r = voices::style_reference(
        crate::voice_ops::chosen(d),
        &voices::tts_dir(&d.paths.data_dir),
    )?;
    usable(&r).then_some(r)
}

/// Whether her styled sentences can be spoken now (her voice has a clip to clone and Chatterbox is installed, or
/// the tests' stand-in).
pub fn styles_available(d: &Daemon) -> bool {
    std::env::var("KATNISS_FAKE_STYLES").is_ok_and(|v| v == "1")
        || (style_reference(d).is_some()
            && voices::styles_installed(&voices::tts_dir(&d.paths.data_dir)))
}

/// The clips of `name` (`voices::SOUNDS`) in her voice's sound bank: `<bank>/<name>-<n>.wav` ("clear throat" is
/// `clear-throat-1.wav`), or the tests' stand-in folder (`KATNISS_FAKE_SOUNDS`).
fn sound_clips(d: &Daemon, name: &str) -> Vec<PathBuf> {
    let bank = std::env::var_os("KATNISS_FAKE_SOUNDS")
        .map(PathBuf::from)
        .or_else(|| {
            voices::sound_bank(
                crate::voice_ops::chosen(d),
                &voices::tts_dir(&d.paths.data_dir),
            )
        });
    let Some(bank) = bank else {
        return Vec::new();
    };
    let stem = format!("{}-", name.replace(' ', "-"));
    let mut out: Vec<PathBuf> = std::fs::read_dir(&bank)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "wav")
                && p.file_name()
                    .and_then(|f| f.to_str())
                    .is_some_and(|f| f.starts_with(&stem))
                && usable(p)
        })
        .collect();
    out.sort();
    out
}

/// Whether `style` is spoken at once by a mood voice of her chosen voice (D63 (5)).
pub fn instant_style(d: &Daemon, style: &str) -> bool {
    voices::instant_style(
        crate::voice_ops::chosen(d),
        &voices::tts_dir(&d.paths.data_dir),
        style,
    )
}

/// Whether her voice plays sounds: it has a sound bank with at least one clip (D63).
pub fn sounds_available(d: &Daemon) -> bool {
    voices::SOUNDS.iter().any(|s| !sound_clips(d, s).is_empty())
}

/// One take of the sound `name` in her voice, a different one each time (a sigh heard twice the same is a recording).
pub fn sound_clip(d: &Daemon, name: &str) -> Option<PathBuf> {
    let clips = sound_clips(d, name);
    if clips.is_empty() {
        return None;
    }
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let i = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Some(clips[i % clips.len()].clone())
}

fn styled_path(d: &Daemon, text: &str, style: &str) -> PathBuf {
    d.paths
        .cache_dir
        .join("voice-clips")
        .join(crate::voice_ops::chosen(d).id)
        .join(format!("{:016x}-style-{style}.wav", fnv(text.trim())))
}

/// The styled render of `text`, waiting up to `wait` for one on its way; `None`: say it plainly.
pub fn styled_ready_or_wait(
    d: &Daemon,
    text: &str,
    style: &str,
    wait: Duration,
) -> Option<PathBuf> {
    let p = styled_path(d, text, style);
    let end = Instant::now() + wait;
    loop {
        if usable(&p) {
            return Some(p);
        }
        let rendering = lock(&INFLIGHT).as_ref().is_some_and(|s| s.contains(&p));
        if !rendering || Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Starts rendering `text` in `style` with the style voice (its own helper on the GPU: her chosen voice keeps
/// speaking meanwhile), unless it is ready or on its way.
pub fn prepare_styled(d: &Arc<Daemon>, text: &str, style: &str) {
    // A mood voice says it at once (nothing to render), and the style voice knows only its own tags (D63 (5)).
    if !voices::STYLER_TAGS.contains(&style) || !styles_available(d) || instant_style(d, style) {
        return;
    }
    let p = styled_path(d, text, style);
    if usable(&p) {
        return;
    }
    {
        let mut g = lock(&INFLIGHT);
        let set = g.get_or_insert_with(HashSet::new);
        if !set.insert(p.clone()) {
            return;
        }
    }
    let (d, line) = (d.clone(), format!("[{style}] {text}"));
    std::thread::spawn(move || {
        let tts = voices::tts_dir(&d.paths.data_dir);
        let r = style_reference(&d)
            .ok_or_else(|| "no reference clip".to_string())
            .and_then(|reference| {
                if let Some(dir) = p.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                }
                crate::voice_warm::render_styled(&tts, &reference, &line, &p)
            });
        if let Err(e) = r {
            eprintln!("katnissd: couldn't render a styled line ({e}): {line}");
        }
        if let Some(s) = lock(&INFLIGHT).as_mut() {
            s.remove(&p);
        }
    });
}

/// Renders the lines not yet on disk for the chosen voice, one after another, in the background (once at a time).
/// For the Qwen voice it only renders while she is quiet, so a live line never waits for it.
pub fn warm(d: &Arc<Daemon>, lines: Vec<String>) {
    if WARMING.swap(true, Ordering::SeqCst) {
        return;
    }
    let d = d.clone();
    std::thread::spawn(move || {
        let voice = crate::voice_ops::chosen(&d);
        let mut made = 0;
        for text in lines {
            let p = path(&d, voice, &text, None);
            if usable(&p) {
                continue;
            }
            // A live line goes first; for a Qwen persona (one helper on the GPU), only while she has been quiet a while.
            let qwen = voice.engine.gpu();
            loop {
                let quiet = !crate::voice_ops::playing()
                    && (!qwen || crate::assistant::engine::quiet_for() > Duration::from_secs(20));
                if quiet {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            {
                let mut g = lock(&INFLIGHT);
                let set = g.get_or_insert_with(HashSet::new);
                if !set.insert(p.clone()) {
                    continue;
                }
            }
            if render(&d, voice, &text, None, &p).is_ok() {
                made += 1;
            }
            if let Some(s) = lock(&INFLIGHT).as_mut() {
                s.remove(&p);
            }
        }
        if made > 0 {
            eprintln!("katnissd: {made} lines rendered ahead for {}", voice.id);
        }
        WARMING.store(false, Ordering::SeqCst);
    });
}

/// Loads the style voice now (the talk key went down), so a styled sentence later in the turn is ready in time.
pub fn warm_styles(d: &Arc<Daemon>) {
    if !styles_available(d) || std::env::var("KATNISS_FAKE_STYLES").is_ok() {
        return;
    }
    let d = d.clone();
    std::thread::spawn(move || {
        if let Some(reference) = style_reference(&d) {
            crate::voice_warm::warm_up_styler(&voices::tts_dir(&d.paths.data_dir), &reference);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earcons_are_short_soft_tones() {
        let t = tones(&[(587.0, 70), (784.0, 90)], 0.18);
        assert_eq!(t.len(), 24_000 * 160 / 1000);
        assert!(t.iter().all(|s| s.abs() <= 0.19), "soft");
        assert!(
            t[0].abs() < 0.01 && t[t.len() - 1].abs() < 0.01,
            "no click at either end"
        );
        assert_ne!(fnv("On it."), fnv("On it"));
    }
}
