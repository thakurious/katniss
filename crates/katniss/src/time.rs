//! `katniss time …` (D22): the timer, typed time and the day's work log. Every command is a daemon op, so it is
//! the same log Katniss's Work log view shows.

use std::process::ExitCode;

use clap::Subcommand;
use katniss_core::paths::Paths;
use katniss_core::worklog::short;
use serde_json::{json, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum TimeCmd {
    /// Start the timer on a todo (a timer running on another todo is stopped first).
    Start { todo: i64 },
    /// Stop the timer, with a note about what was done.
    Stop {
        #[arg(long)]
        note: Option<String>,
    },
    /// Is a timer running?
    Status,
    /// Add time by hand: `katniss time add 12 1h 30m --note "reviewed the PR"`.
    Add {
        todo: i64,
        /// How long: 1h 30m, 90m, 45.
        #[arg(required = true)]
        duration: Vec<String>,
        /// Which day: yesterday, fri, 2026-11-24 (default today).
        #[arg(long)]
        day: Option<String>,
        #[arg(long)]
        note: Option<String>,
    },
    /// The work log of a day (or of the days from one to another).
    Log {
        /// Default today.
        day: Option<String>,
        #[arg(long)]
        to: Option<String>,
    },
    /// Change an entry.
    Edit {
        entry: i64,
        #[arg(long)]
        duration: Option<String>,
        #[arg(long)]
        day: Option<String>,
        /// "" clears it.
        #[arg(long)]
        note: Option<String>,
    },
    /// Delete an entry.
    Rm { entry: i64 },
}

fn clock(secs: i64) -> String {
    let secs = secs.max(0);
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

fn entry_line(e: &Value) -> String {
    let secs = e["seconds"].as_i64().unwrap_or(0);
    let what = if e["running"] == json!(true) {
        format!("running {}", clock(secs))
    } else {
        short(secs)
    };
    let mut s = format!(
        "{:>4}  {:>9}  {}",
        e["entry"],
        what,
        e["todo_text"].as_str().unwrap_or("")
    );
    if let Some(n) = e["note"].as_str() {
        s.push_str(&format!("  — {n}"));
    }
    match e["auto_stopped"].as_str() {
        Some("idle") => s.push_str("  (stopped: you were away)"),
        Some("sleep") => s.push_str("  (stopped: the laptop slept)"),
        _ => {}
    }
    s.push('\n');
    s
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &TimeCmd) -> anyhow::Result<ExitCode> {
    let mut c = Client::connect(&paths.socket())?;
    match cmd {
        TimeCmd::Start { todo } => {
            let r = c.call("time_start", json!({"todo": todo}))?;
            crate::print(cli.json, &r, || {
                let mut s = String::new();
                if r["stopped"].is_object() {
                    s.push_str(&format!("Stopped:\n{}", entry_line(&r["stopped"])));
                }
                s.push_str(&format!(
                    "Timing: {}\n",
                    r["entry"]["todo_text"].as_str().unwrap_or("")
                ));
                s
            });
        }
        TimeCmd::Stop { note } => {
            let mut p = json!({});
            if let Some(n) = note {
                p["note"] = json!(n);
            }
            let r = c.call("time_stop", p)?;
            crate::print(cli.json, &r, || {
                if r["entry"].is_object() {
                    format!("Logged:\n{}", entry_line(&r["entry"]))
                } else {
                    "Nothing was running, or it was under 30 seconds and is not kept.\n".into()
                }
            });
        }
        TimeCmd::Status => {
            let r = c.call("time_running", json!({}))?;
            crate::print(cli.json, &r, || {
                if r["entry"].is_object() {
                    entry_line(&r["entry"])
                } else {
                    "No timer is running.\n".into()
                }
            });
        }
        TimeCmd::Add {
            todo,
            duration,
            day,
            note,
        } => {
            let mut p = json!({"todo": todo, "duration": duration.join(" ")});
            if let Some(d) = day {
                p["day"] = json!(d);
            }
            if let Some(n) = note {
                p["note"] = json!(n);
            }
            let r = c.call("time_add", p)?;
            crate::print(cli.json, &r, || {
                format!("Logged:\n{}", entry_line(&r["entry"]))
            });
        }
        TimeCmd::Log { day, to } => {
            let mut p = json!({});
            if let Some(d) = day {
                p["day"] = json!(d);
            }
            if let Some(t) = to {
                p["to"] = json!(t);
            }
            let r = c.call("time_day", p)?;
            crate::print(cli.json, &r, || {
                let entries = r["entries"].as_array().cloned().unwrap_or_default();
                if entries.is_empty() {
                    return format!("Nothing logged for {}.\n", r["from"].as_str().unwrap_or(""));
                }
                let mut s = String::new();
                let mut day = "";
                for e in &entries {
                    let d = e["day"].as_str().unwrap_or("");
                    if d != day {
                        s.push_str(&format!("{d}\n"));
                        day = d;
                    }
                    s.push_str(&entry_line(e));
                }
                s.push_str(&format!(
                    "Total {}\n",
                    short(r["total"].as_i64().unwrap_or(0))
                ));
                s
            });
        }
        TimeCmd::Edit {
            entry,
            duration,
            day,
            note,
        } => {
            let mut p = json!({"entry": entry});
            for (k, v) in [("duration", duration), ("day", day), ("note", note)] {
                if let Some(v) = v {
                    p[k] = json!(v);
                }
            }
            let r = c.call("time_update", p)?;
            crate::print(cli.json, &r, || entry_line(&r["entry"]));
        }
        TimeCmd::Rm { entry } => {
            let r = c.call("time_delete", json!({"entry": entry}))?;
            crate::print(cli.json, &r, || "Deleted.\n".into());
        }
    }
    Ok(ExitCode::SUCCESS)
}
