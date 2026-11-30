//! `katniss voice trace`: one conversation's timeline, from the daemon's trace (`~/.cache/katniss/trace/*.jsonl`,
//! written by `katnissd`'s `trace.rs`) and the Island's own lines in the shell's journal (`katniss-face …`, from
//! `VoiceIsland.qml`), merged by wall-clock time, with a diagnosis of what made her slow, silent or jumpy.

use std::process::ExitCode;

use katniss_core::paths::Paths;
use serde_json::{json, Value};

/// Every trace record, oldest first.
fn records(paths: &Paths) -> Vec<Value> {
    let dir = paths.cache_dir.join("trace");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for f in files {
        for line in std::fs::read_to_string(&f).unwrap_or_default().lines() {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                out.push(v);
            }
        }
    }
    out.sort_by_key(|v| v["wall"].as_i64().unwrap_or(0));
    out
}

/// The Island's lines from the shell's journal between two wall times (ms).
fn face_lines(from: i64, to: i64) -> Vec<Value> {
    let out = std::process::Command::new("journalctl")
        .args([
            "--user",
            "-o",
            "cat",
            "--no-pager",
            "--since",
            &format!("@{}", from / 1000 - 1),
            "--until",
            &format!("@{}", to / 1000 + 2),
        ])
        .output();
    let Ok(out) = out else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_once("katniss-face ").map(|(_, j)| j))
        .filter_map(|j| serde_json::from_str::<Value>(j.trim()).ok())
        .filter(|v| {
            v["wall"]
                .as_i64()
                .is_some_and(|w| w >= from && w <= to + 2000)
        })
        .map(|mut v| {
            v["src"] = json!("island");
            v
        })
        .collect()
}

fn s(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        x => x.to_string(),
    }
}

/// One line of the timeline for a record, or `None` to leave it out (a chunk that didn't starve, unless `all`).
fn describe(v: &Value, all: bool) -> Option<String> {
    let kind = v["kind"].as_str().unwrap_or("");
    let src = v["src"].as_str().unwrap_or("");
    Some(match (src, kind) {
        ("ears", "key_down") => {
            if v["auto"] == json!(true) { "her name heard: listening".into() } else { "key down: listening".into() }
        }
        ("ears", "key_up") => format!("key up after {:.1} s", v["held_ms"].as_f64().unwrap_or(0.0) / 1000.0),
        ("ears", "heard") => {
            let mut t = format!(
                "heard in {} ms (whisper {} ms, {:.1} s of speech): \"{}\"",
                s(v, "ms"),
                s(v, "whisper_ms"),
                v["speech_ms"].as_f64().unwrap_or(0.0) / 1000.0,
                s(v, "text")
            );
            if v["raw"].is_string() {
                t.push_str(&format!("  [whisper looped: \"{}\"]", s(v, "raw")));
            }
            t
        }
        ("engine", k) => format!("{k} → {}{}", s(v, "state"), {
            let t = s(v, "text");
            if t.is_empty() { String::new() } else { format!(": {t}") }
        }),
        ("voice", "line") => format!(
            "line ({} chars){}{}: \"{}\"",
            s(v, "chars"),
            if v["helper_was_loaded"] == json!(false) {
                format!(", voice loaded in {} ms", s(v, "load_ms"))
            } else {
                String::new()
            },
            match v["waited_for_helper_ms"].as_u64() {
                Some(w) if w > 150 => format!(", waited {w} ms for the voice to be free"),
                _ => String::new(),
            },
            s(v, "text")
        ),
        ("voice", "chunk") => {
            let lead = v["lead_ms"].as_f64().unwrap_or(0.0);
            if lead < -20.0 {
                format!("RAN DRY {:.0} ms before chunk {} (made {} s of audio so far)", -lead, s(v, "i"), s(v, "made_s"))
            } else if all {
                format!("chunk {}: {} s, {:.0} ms ahead of the player", s(v, "i"), s(v, "audio_s"), lead)
            } else {
                return None;
            }
        }
        ("voice", "line_done") => format!(
            "line done: {} s of audio took {} s to make ({}× real time); ran dry {} time(s), {} ms in all",
            s(v, "audio_s"),
            s(v, "took_s"),
            s(v, "made_x_real_time"),
            s(v, "gaps"),
            s(v, "starved_ms")
        ),
        ("voice", "pace") => format!(
            "the voice ran at {}× real time mid-line; the next line buffers for {}×",
            s(v, "measured"),
            s(v, "next_cushion_pace")
        ),
        ("gpu", "indexer_paused") => format!("file indexer paused for {} s so her voice has the GPU", s(v, "for_secs")),
        ("voice", "clip") => format!("played a ready-made clip ({} s)", s(v, "secs")),
        ("voice", "render_preempted") => "a line being rendered ahead was cut short for her".into(),
        ("clips", "render") => format!("rendered ahead in {} ms ({}): \"{}\"", s(v, "ms"),
            if v["ok"] == json!(true) { "kept" } else { "dropped" }, s(v, "text")),
        ("gpu", "machine") => {
            let busy: Vec<String> = v["helpers"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|h| format!("{} {:.0} %", s(h, "name"), h["cpu"].as_f64().unwrap_or(0.0)))
                .collect();
            format!(
                "also running: {}; {}, {}",
                if busy.is_empty() { "nothing".to_string() } else { busy.join(", ") },
                if v["on_ac"] == json!(true) { "on AC".to_string() } else { format!("on battery {} %", s(v, "battery")) },
                s(v, "profile")
            )
        }
        ("face", "island") => format!(
            "Island → {}{}",
            s(v, "state"),
            if v["folded"] == json!(true) { " (folded)" } else { "" }
        ),
        ("island", "shape") => format!("face shape → {}", s(v, "shape")),
        ("island", "text") => format!("face text changed ({} chars): reveal starts over", s(v, "chars")),
        ("island", "gap") => format!("face: her voice paused at {} of {} chars", s(v, "lit"), s(v, "chars")),
        ("island", "audible") => format!("face: her voice resumed at {} of {} chars", s(v, "lit"), s(v, "chars")),
        ("island", "voice_heard") => "face: her voice reached the Island".into(),
        (src, kind) => format!("{src} {kind}"),
    })
}

/// What went wrong, in words, from the turn's records.
fn diagnose(recs: &[&Value]) -> Vec<String> {
    let mut out = Vec::new();
    for v in recs.iter().filter(|v| v["kind"] == "line_done") {
        let x = v["made_x_real_time"].as_f64().unwrap_or(0.0);
        let starved = v["starved_ms"].as_f64().unwrap_or(0.0);
        if starved > 0.0 {
            out.push(format!(
                "Her voice was made at {x}× real time (slower than it plays when above 1): the player ran dry {} time(s), {starved:.0} ms in all. That is the pausing you hear.",
                s(v, "gaps")
            ));
        }
    }
    if let Some(m) = recs.iter().find(|v| v["kind"] == "machine") {
        let busy: Vec<String> = m["helpers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|h| h["cpu"].as_f64().unwrap_or(0.0) > 15.0 && h["name"] != "katniss-tts")
            .map(|h| {
                format!(
                    "{} ({:.0} %)",
                    s(h, "name"),
                    h["cpu"].as_f64().unwrap_or(0.0)
                )
            })
            .collect();
        if !busy.is_empty() {
            out.push(format!(
                "Busy at the same time (sharing the GPU or CPU with her voice): {}.",
                busy.join(", ")
            ));
        }
        if m["on_ac"] == json!(false) {
            out.push(format!(
                "On battery ({} %, {}): the GPU runs slower.",
                s(m, "battery"),
                s(m, "profile")
            ));
        }
    }
    for v in recs.iter().filter(|v| v["kind"] == "line") {
        if v["waited_for_helper_ms"].as_u64().unwrap_or(0) > 300 {
            out.push(format!("A line waited {} ms for her voice to be free (a line being rendered ahead, or the one before).", s(v, "waited_for_helper_ms")));
        }
    }
    let restarts = recs
        .iter()
        .filter(|v| v["src"] == "island" && v["kind"] == "text")
        .count();
    if restarts > 2 {
        out.push(format!("The Island's text changed {restarts} times in this turn (each starts its reveal again)."));
    }
    if recs
        .iter()
        .any(|v| v["kind"] == "heard" && v["raw"].is_string())
    {
        out.push("Whisper looped on the request; the repeats were dropped.".into());
    }
    out
}

pub fn show(
    cli: &crate::Cli,
    paths: &Paths,
    conversation: Option<i64>,
    turns: usize,
    all: bool,
) -> anyhow::Result<ExitCode> {
    let recs = records(paths);
    let conv = conversation.or_else(|| recs.iter().rev().find_map(|v| v["conv"].as_i64()));
    let Some(conv) = conv else {
        println!("No trace yet: talk to her (hold the Copilot key), then run this again.");
        return Ok(ExitCode::SUCCESS);
    };
    let mine: Vec<&Value> = recs
        .iter()
        .filter(|v| v["conv"].as_i64() == Some(conv))
        .collect();
    let mut nums: Vec<i64> = mine.iter().filter_map(|v| v["turn"].as_i64()).collect();
    nums.sort_unstable();
    nums.dedup();
    let wanted: Vec<i64> = nums
        .iter()
        .rev()
        .take(turns.max(1))
        .rev()
        .copied()
        .collect();
    let mut report = Vec::new();
    for n in wanted {
        let mut tr: Vec<Value> = mine
            .iter()
            .filter(|v| v["turn"].as_i64() == Some(n))
            .map(|v| (*v).clone())
            .collect();
        let (Some(from), Some(to)) = (
            tr.iter().filter_map(|v| v["wall"].as_i64()).min(),
            tr.iter().filter_map(|v| v["wall"].as_i64()).max(),
        ) else {
            continue;
        };
        tr.extend(face_lines(from, to + 15_000));
        tr.sort_by_key(|v| v["wall"].as_i64().unwrap_or(0));
        let refs: Vec<&Value> = tr.iter().collect();
        report.push(json!({"conversation": conv, "turn": n, "start": from, "events": tr, "diagnosis": diagnose(&refs)}));
    }
    crate::print(cli.json, &json!({"turns": report}), || {
        let mut out = String::new();
        for t in &report {
            let from = t["start"].as_i64().unwrap_or(0);
            let when = chrono::DateTime::from_timestamp_millis(from)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%H:%M:%S")
                        .to_string()
                })
                .unwrap_or_default();
            if conv == 0 {
                out.push_str(&format!(
                    "Her voice outside a conversation, a preview ({when})\n"
                ));
            } else {
                out.push_str(&format!(
                    "Conversation {conv}, turn {} ({when})\n",
                    t["turn"]
                ));
            }
            for v in t["events"].as_array().into_iter().flatten() {
                if let Some(d) = describe(v, all) {
                    let ms = v["wall"].as_i64().unwrap_or(from) - from;
                    out.push_str(&format!(
                        "{:>8.2} s  {:<7} {d}\n",
                        ms as f64 / 1000.0,
                        v["src"].as_str().unwrap_or("")
                    ));
                }
            }
            let dx: Vec<&str> = t["diagnosis"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if dx.is_empty() {
                out.push_str("Nothing looks wrong in this turn.\n\n");
            } else {
                out.push_str("What went wrong:\n");
                for d in dx {
                    out.push_str(&format!("  - {d}\n"));
                }
                out.push('\n');
            }
        }
        out
    });
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_starved_slow_line_on_battery_is_diagnosed() {
        let recs = [
            json!({"src": "voice", "kind": "line", "chars": 91, "waited_for_helper_ms": 3500, "helper_was_loaded": true, "text": "x"}),
            json!({"src": "gpu", "kind": "machine", "helpers": [{"name": "katniss-tts", "cpu": 60.0}, {"name": "katniss-chatter", "cpu": 45.0}],
                   "on_ac": false, "battery": "16", "profile": "balanced"}),
            json!({"src": "voice", "kind": "chunk", "i": 3, "lead_ms": -320.0, "made_s": 2.1}),
            json!({"src": "voice", "kind": "line_done", "audio_s": 6.5, "took_s": 17.9, "made_x_real_time": 2.75, "gaps": 4, "starved_ms": 9100}),
        ];
        let refs: Vec<&Value> = recs.iter().collect();
        let d = diagnose(&refs).join("\n");
        assert!(
            d.contains("2.75× real time") && d.contains("ran dry 4 time(s)"),
            "{d}"
        );
        assert!(
            d.contains("katniss-chatter (45 %)") && !d.contains("katniss-tts ("),
            "{d}"
        );
        assert!(d.contains("On battery (16 %"), "{d}");
        assert!(d.contains("waited 3500 ms"), "{d}");
        assert!(describe(&recs[2], false)
            .unwrap()
            .starts_with("RAN DRY 320 ms"));
        assert!(describe(
            &json!({"src": "voice", "kind": "chunk", "lead_ms": 400.0}),
            false
        )
        .is_none());
    }
}
