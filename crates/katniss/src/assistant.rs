//! `katniss assistant "…"` (PLAN A17.3): talk to Katniss by typing. Each turn streams from `katnissd` (what she heard,
//! her steps, her answer, a question or a preview); a question is answered and a preview confirmed right here when the
//! terminal is interactive, else she says how to answer (`katniss assistant --conversation N yes`). With no words, a
//! conversation in the terminal until an empty line, `quit` or end of input. The CLI is the person, so it may say yes;
//! her own connection never can (D31).

use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::time::Duration;

use serde_json::{json, Value};

use crate::client::Client;
use crate::Cli;

pub struct Opts {
    pub words: Vec<String>,
    pub conversation: Option<i64>,
    pub speak: bool,
    pub dry_run: bool,
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq)]
enum End {
    Done,
    Asking(Vec<String>),
    Confirm,
    Error(String),
}

fn final_state(ev: &Value) -> Option<End> {
    let s = &ev["state"];
    match s["state"].as_str()? {
        "done" => Some(End::Done),
        "asking" => Some(End::Asking(
            s["choices"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        )),
        "confirm" if ev["kind"] != "proposal" || ev.get("say").is_some() => Some(End::Confirm),
        "error" => Some(End::Error(
            s["text"].as_str().unwrap_or("it failed").to_string(),
        )),
        _ => None,
    }
}

/// Prints one event as she goes; `Some` when the turn is over.
fn show(cli: &Cli, ev: &Value, out: &mut dyn Write) -> Option<End> {
    if cli.json {
        let _ = writeln!(out, "{ev}");
        let _ = out.flush();
        return final_state(ev);
    }
    match ev["kind"].as_str().unwrap_or("") {
        "heard" => {
            let (h, u) = (
                ev["heard"].as_str().unwrap_or(""),
                ev["understood"].as_str().unwrap_or(""),
            );
            if h != u {
                let _ = writeln!(out, "  (understood: {u})");
            }
        }
        "step" => {
            if let Some(s) = ev["say"].as_str().filter(|s| !s.is_empty()) {
                let _ = writeln!(out, "  Katniss: {s}");
            }
            let tools: Vec<&str> = ev["tools"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if !tools.is_empty() {
                let _ = writeln!(out, "    → {}", tools.join(", "));
            }
        }
        _ => {}
    }
    let end = final_state(ev)?;
    let say = ev["say"]
        .as_str()
        .or_else(|| ev["state"]["text"].as_str())
        .unwrap_or("");
    if !say.is_empty() {
        let _ = writeln!(out, "Katniss: {say}");
    }
    if let Some(screen) = ev["screen"].as_str().filter(|s| !s.trim().is_empty()) {
        for l in screen.lines() {
            let _ = writeln!(out, "  {l}");
        }
    }
    match &end {
        End::Asking(choices) => {
            for (i, c) in choices.iter().enumerate() {
                let _ = writeln!(out, "  {}. {c}", i + 1);
            }
        }
        End::Confirm => {
            for p in ev["proposals"].as_array().into_iter().flatten() {
                let _ = writeln!(out, "  ▸ {}", p["title"].as_str().unwrap_or(""));
                if let Some(pre) = p["preview"].as_str().filter(|s| !s.is_empty()) {
                    for l in pre.lines() {
                        let _ = writeln!(out, "    {l}");
                    }
                }
            }
        }
        End::Done => {
            for d in ev["did"].as_array().into_iter().flatten() {
                if let Some(u) = d["undo"].as_str() {
                    let _ = writeln!(
                        out,
                        "  (Undo for 30 s: `katniss assistant --conversation {} undo` puts {u})",
                        ev["conversation"]
                    );
                }
            }
        }
        End::Error(_) => {}
    }
    let _ = out.flush();
    Some(end)
}

/// Sends one op that starts or continues a turn and prints it until it ends.
fn run_turn(cli: &Cli, c: &mut Client, op: &str, params: Value) -> anyhow::Result<(i64, End)> {
    let mut out = std::io::stdout();
    let mut end = None;
    let mut conv = params["conversation"].as_i64().unwrap_or(0);
    let reply = c.stream(op, params, Duration::from_secs(300), &mut |ev| {
        if let Some(n) = ev["conversation"].as_i64() {
            conv = n;
        }
        match show(cli, ev, &mut out) {
            Some(e) => {
                end = Some(e);
                false
            }
            None => true,
        }
    })?;
    if let Some(n) = reply["conversation"].as_i64() {
        conv = n;
    }
    Ok((conv, end.unwrap_or(End::Done)))
}

fn read_line(prompt: &str) -> Option<String> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    match std::io::stdin().lock().read_line(&mut s) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(s.trim().to_string()),
    }
}

pub fn run(cli: &Cli, paths: &katniss_core::paths::Paths, o: &Opts) -> anyhow::Result<ExitCode> {
    let mut c = Client::connect(&paths.socket())?;
    let interactive = std::io::stdin().is_terminal() && !cli.json;
    let mut conv = o.conversation;
    let mut next: Option<String> = Some(o.words.join(" ")).filter(|s| !s.trim().is_empty());
    let repl = next.is_none();
    let mut failed = false;
    loop {
        let text = match next.take() {
            Some(t) => t,
            None if repl => match read_line("You: ") {
                Some(t) if !t.is_empty() && !matches!(t.as_str(), "quit" | "exit" | "bye") => t,
                _ => break,
            },
            None => break,
        };
        let mut p = json!({"text": text, "source": "cli", "speak": o.speak, "dry_run": o.dry_run});
        if let Some(n) = conv {
            p["conversation"] = json!(n);
        }
        let (n, mut end) = run_turn(cli, &mut c, "assistant_turn", p)?;
        conv = Some(n);
        // Answer her here while she waits, when someone is at the terminal.
        loop {
            match &end {
                End::Asking(choices) if interactive => {
                    let Some(a) = read_line("> ") else { break };
                    if a.is_empty() {
                        break;
                    }
                    let p = match a.parse::<u64>() {
                        Ok(k) if (k as usize) <= choices.len() && k > 0 => {
                            json!({"conversation": n, "choice": k, "source": "cli", "speak": o.speak})
                        }
                        _ => {
                            json!({"conversation": n, "text": a, "source": "cli", "speak": o.speak})
                        }
                    };
                    end = run_turn(cli, &mut c, "assistant_answer", p)?.1;
                }
                End::Confirm if interactive => {
                    let a = read_line("Send it? [y/N] ").unwrap_or_default();
                    let p = match a.to_lowercase().as_str() {
                        "y" | "yes" => json!({"conversation": n, "confirm": true}),
                        "" | "n" | "no" => json!({"conversation": n, "cancel": true}),
                        _ => {
                            json!({"conversation": n, "text": a, "source": "cli", "speak": o.speak})
                        }
                    };
                    end = run_turn(cli, &mut c, "assistant_answer", p)?.1;
                }
                End::Asking(_) | End::Confirm => {
                    if !cli.json {
                        eprintln!(
                            "(answer with: katniss assistant --conversation {n} \"…\"; yes or no for a preview)"
                        );
                    }
                    break;
                }
                End::Error(_) => {
                    failed = true;
                    break;
                }
                End::Done => break,
            }
        }
        if !repl {
            break;
        }
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// `katniss assistant stats`: the numbers `assistant_stats` computes, as text (or JSON with --json).
pub fn stats(
    cli: &Cli,
    paths: &katniss_core::paths::Paths,
    days: u32,
    conversations: &[i64],
) -> anyhow::Result<ExitCode> {
    let mut c = Client::connect(&paths.socket())?;
    let r = c.call(
        "assistant_stats",
        json!({"days": days, "conversations": conversations}),
    )?;
    crate::print(cli.json, &r, || stats_text(&r));
    Ok(ExitCode::SUCCESS)
}

fn stats_text(r: &Value) -> String {
    let f = |v: &Value| match v.as_f64() {
        Some(x) if x.fract() == 0.0 => format!("{x:.0}"),
        Some(x) => format!("{x:.2}"),
        None => "—".into(),
    };
    let s = |v: &Value| {
        v.as_f64()
            .map_or("—".into(), |ms| format!("{:.2} s", ms / 1000.0))
    };
    let ms = &r["ms"];
    let mut o = format!("{}\n\n", r["said"].as_str().unwrap_or(""));
    for (k, v) in [
        (
            "turns (to the model)",
            format!("{} ({})", r["turns"], r["model_turns"]),
        ),
        (
            "openings distinct-1 / -2",
            format!(
                "{} / {}",
                f(&r["openings"]["distinct_1"]),
                f(&r["openings"]["distinct_2"])
            ),
        ),
        (
            "opening like one of the last ten",
            f(&r["openings"]["repeat_share_last10"]),
        ),
        ("top-5 opening share", f(&r["openings"]["top5_share"])),
        ("ack rate", f(&r["ack_rate"])),
        (
            "mean spoken line",
            format!("{} characters", f(&r["lines"]["mean_chars"])),
        ),
        ("key-up → first sound p50", s(&ms["first_sound"]["p50"])),
        ("key-up → first word p50", s(&ms["first_word"]["p50"])),
        ("key-up → first content p50", s(&ms["first_content"]["p50"])),
        (
            "longest silence working (p50 / max)",
            format!(
                "{} / {}",
                s(&ms["longest_silence"]["p50"]),
                s(&ms["longest_silence"]["max"])
            ),
        ),
        (
            "model requests per turn (mean)",
            f(&r["model"]["requests_per_turn"]["mean"]),
        ),
        (
            "seconds per turn (mean)",
            f(&r["model"]["turn_secs"]["mean"]),
        ),
    ] {
        o.push_str(&format!("  {k:<38} {v}\n"));
    }
    o
}
