//! Running whisper.cpp's `whisper-cli` on one window (PLAN A6.5, D13). It is a child process so that the
//! model's memory is returned when it exits: that exit is the "offload".

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Config {
    pub bin: PathBuf,
    pub model: PathBuf,
    /// Empty = no voice-activity detection.
    pub vad_model: PathBuf,
    /// `auto` or a two-letter code.
    pub language: String,
    pub threads: usize,
    /// Names the speakers are likely to say (A6.5 "glossary as the initial prompt").
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// The command line for one window. `out` is the prefix of the JSON file whisper writes (`<out>.json`).
pub fn args(c: &Config, wav: &Path, out: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-m".into(),
        c.model.display().to_string(),
        "-f".into(),
        wav.display().to_string(),
        "-l".into(),
        c.language.clone(),
        "-t".into(),
        c.threads.max(1).to_string(),
        "-oj".into(),
        "-of".into(),
        out.display().to_string(),
        "-pp".into(),
        "-np".into(),
    ];
    if !c.vad_model.as_os_str().is_empty() {
        a.push("--vad".into());
        a.push("--vad-model".into());
        a.push(c.vad_model.display().to_string());
    }
    if !c.prompt.trim().is_empty() {
        a.push("--prompt".into());
        a.push(c.prompt.trim().to_string());
    }
    a
}

/// A `whisper-cli -oj` file → pieces (window-relative times) and the language it detected.
pub fn parse_json(text: &str) -> Result<(Vec<Piece>, Option<String>), String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("whisper output: {e}"))?;
    let lang = v["result"]["language"].as_str().map(str::to_string);
    let items = v["transcription"]
        .as_array()
        .ok_or("whisper output has no transcription")?;
    let pieces = items
        .iter()
        .filter_map(|it| {
            let from = it["offsets"]["from"].as_i64()?;
            let to = it["offsets"]["to"].as_i64()?;
            let text = it["text"].as_str()?.trim().to_string();
            Some(Piece {
                start_ms: from,
                end_ms: to.max(from),
                text,
            })
        })
        .collect();
    Ok((tidy(pieces), lang))
}

/// Drops what whisper writes for silence and noise: empty text, `[BLANK_AUDIO]`, `(music)`, and a line
/// repeated more than twice in a row (a decoding loop).
pub fn tidy(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut run = 0;
    for p in pieces {
        // The same line again and again, not only back to back (a loop on a noisy track): the third time
        // within the last eight lines is dropped.
        let key = |t: &str| {
            t.replace(['\'', '’'], "")
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        let k = key(&p.text);
        if !k.is_empty()
            && out
                .iter()
                .rev()
                .take(8)
                .filter(|o| key(&o.text) == k)
                .count()
                >= 2
        {
            continue;
        }
        let t = p.text.trim();
        let bare = t.trim_matches(|c: char| "[]()*♪ .".contains(c));
        let annotation = (t.starts_with('[') && t.ends_with(']'))
            || (t.starts_with('(') && t.ends_with(')'))
            || (t.starts_with('♪'));
        if bare.is_empty() || annotation {
            continue;
        }
        if out.last().is_some_and(|l| l.text.eq_ignore_ascii_case(t)) {
            run += 1;
            if run >= 2 {
                continue;
            }
        } else {
            run = 0;
        }
        out.push(Piece {
            text: t.to_string(),
            ..p
        });
    }
    out
}

/// The last `progress = NN%` in whisper's stderr, 0..=100.
pub fn progress(stderr: &str) -> Option<u8> {
    stderr
        .lines()
        .rev()
        .find_map(|l| l.split("progress =").nth(1))
        .and_then(|r| r.trim().trim_end_matches('%').trim().parse().ok())
}

#[derive(Debug)]
pub enum RunError {
    /// `stop` was set; the child was killed.
    Interrupted,
    Failed(String),
}

/// Transcribes `wav`, writing `<scratch>/out.json`. The child is killed when `stop` is set.
pub fn run(
    c: &Config,
    wav: &Path,
    scratch: &Path,
    stop: &AtomicBool,
) -> Result<(Vec<Piece>, Option<String>), RunError> {
    let out = scratch.join("out");
    let json = scratch.join("out.json");
    let _ = std::fs::remove_file(&json);
    let err_path = scratch.join("out.err");
    let err = std::fs::File::create(&err_path).map_err(|e| RunError::Failed(e.to_string()))?;
    // The libraries are installed beside the binary (their build-time rpath may be gone).
    let libs = c.bin.parent().map(Path::to_path_buf).unwrap_or_default();
    let ld = match std::env::var("LD_LIBRARY_PATH") {
        Ok(old) if !old.is_empty() => format!("{}:{old}", libs.display()),
        _ => libs.display().to_string(),
    };
    let mut child = Command::new(&c.bin)
        .env("LD_LIBRARY_PATH", ld)
        .args(args(c, wav, &out))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(err))
        .spawn()
        .map_err(|e| RunError::Failed(format!("{}: {e}", c.bin.display())))?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => return Err(RunError::Failed(e.to_string())),
        }
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RunError::Interrupted);
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    // Killed by a signal: the daemon is shutting down (systemd stops the whole group) or someone ended the
    // process. That is an interruption to resume, not a failure of the audio.
    if status.code().is_none() {
        return Err(RunError::Interrupted);
    }
    if !status.success() {
        let tail = std::fs::read_to_string(&err_path).unwrap_or_default();
        let tail: String = tail.lines().rev().take(4).collect::<Vec<_>>().join(" | ");
        return Err(RunError::Failed(format!("whisper exited {status}: {tail}")));
    }
    // Read as bytes: whisper can cut a multi-byte character between two tokens (Hindi, an emoji), and a call's whole
    // transcript was refused for one such byte (2026-11-30: "stream did not contain valid UTF-8"). The cut character
    // becomes U+FFFD; everything else is kept.
    let bytes =
        std::fs::read(&json).map_err(|e| RunError::Failed(format!("{}: {e}", json.display())))?;
    let text = String::from_utf8_lossy(&bytes);
    parse_json(&text).map_err(RunError::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"result":{"language":"en"},"transcription":[
      {"timestamps":{"from":"00:00:00,000","to":"00:00:03,520"},"offsets":{"from":0,"to":3520},"text":" Hello everyone."},
      {"timestamps":{"from":"00:00:03,520","to":"00:00:05,000"},"offsets":{"from":3520,"to":5000},"text":" [BLANK_AUDIO]"},
      {"timestamps":{"from":"00:00:05,000","to":"00:00:06,000"},"offsets":{"from":5000,"to":6000},"text":" (music)"},
      {"timestamps":{"from":"00:00:06,000","to":"00:00:08,000"},"offsets":{"from":6000,"to":8000},"text":" Let's start with the mandate retry."}]}"#;

    #[test]
    fn output_is_parsed_and_silence_markers_dropped() {
        let (p, lang) = parse_json(SAMPLE).unwrap();
        assert_eq!(lang.as_deref(), Some("en"));
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].text, "Hello everyone.");
        assert_eq!(p[1].start_ms, 6000);
        assert!(parse_json("not json").is_err());
        // A character cut between two tokens doesn't lose the transcript.
        let mut bad = SAMPLE.as_bytes().to_vec();
        let i = bad
            .windows(6)
            .position(|w| w == b"\"text\"")
            .expect("a text field");
        bad.insert(i + 9, 0xE0);
        assert!(std::str::from_utf8(&bad).is_err(), "the sample is cut");
        assert!(parse_json(&String::from_utf8_lossy(&bad)).is_ok());
        assert!(parse_json("{}").is_err());
    }

    #[test]
    fn a_line_that_keeps_coming_back_is_kept_twice() {
        let mk = |i: i64, t: &str| Piece {
            start_ms: i * 1000,
            end_ms: i * 1000 + 900,
            text: t.into(),
        };
        let out = tidy(vec![
            mk(0, "It's a lot of color."),
            mk(1, "I don't know."),
            mk(2, "It's a lot of color."),
            mk(3, "And so on."),
            mk(4, "it's a lot of color"),
            mk(5, "Fine."),
        ]);
        let t: Vec<&str> = out.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(
            t,
            [
                "It's a lot of color.",
                "I don't know.",
                "It's a lot of color.",
                "And so on.",
                "Fine."
            ]
        );
    }

    #[test]
    fn a_decoding_loop_is_cut_to_two() {
        let mk = |i: i64| Piece {
            start_ms: i * 1000,
            end_ms: i * 1000 + 900,
            text: "Thank you.".into(),
        };
        let out = tidy((0..6).map(mk).collect());
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn command_line_carries_vad_language_and_glossary() {
        let c = Config {
            bin: "whisper-cli".into(),
            model: "m.bin".into(),
            vad_model: "v.bin".into(),
            language: "auto".into(),
            threads: 4,
            prompt: "Ronan, Ledger".into(),
        };
        let a = args(&c, Path::new("w.wav"), Path::new("/tmp/o"));
        let joined = a.join(" ");
        assert!(joined.contains("-l auto") && joined.contains("--vad --vad-model v.bin"));
        assert!(joined.contains("--prompt Ronan, Ledger") && joined.contains("-oj -of /tmp/o"));
        let none = Config {
            vad_model: PathBuf::new(),
            prompt: String::new(),
            ..c
        };
        let j = args(&none, Path::new("w.wav"), Path::new("o")).join(" ");
        assert!(!j.contains("--vad") && !j.contains("--prompt"));
    }

    #[test]
    fn progress_is_read_from_stderr() {
        let s = "x\nwhisper_print_progress_callback: progress =  10%\nwhisper_print_progress_callback: progress =  35%\n";
        assert_eq!(progress(s), Some(35));
        assert_eq!(progress("nothing"), None);
    }
}
