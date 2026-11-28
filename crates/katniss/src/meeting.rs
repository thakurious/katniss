//! `katniss meeting …` (PLAN A6): recorded calls, their transcripts and notes. Every command is a daemon op,
//! so the list is the one Katniss's Meetings view shows.

use std::process::ExitCode;

use clap::Subcommand;
use katniss_core::paths::Paths;
use serde_json::{json, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum MeetingCmd {
    /// Start recording a call now.
    Start {
        /// A title (default "Call HH:MM"; the notes may give it a better one).
        title: Vec<String>,
    },
    /// Stop recording; the meeting goes to transcription.
    Stop,
    /// Stop recording and throw the recording away.
    Discard,
    /// Mark this moment of the recording as important.
    Mark,
    /// Undo a stop for silence (within 5 minutes).
    Resume,
    /// What is recording now.
    Status,
    /// List meetings, newest first, with what step each is in.
    List,
    /// Show one meeting: its notes and transcript.
    Show { meeting: String },
    /// Try the failed step again.
    Retry {
        meeting: String,
        /// Don't wait for AC power or a charged battery.
        #[arg(long)]
        now: bool,
    },
    /// Tell the voices on the other side apart again (needs the audio and `native/build.sh`).
    Diarize { meeting: String },
    /// Write the notes again from the stored transcript.
    Resummarize { meeting: String },
    /// Delete the recording from disk, keeping transcript and notes.
    DeleteAudio { meeting: String },
    /// Forget a meeting: removes it, its transcript and its recording. Todos made from it stay.
    Forget {
        meeting: String,
        /// Don't ask.
        #[arg(long)]
        yes: bool,
    },
}

fn step(m: &Value) -> String {
    match m["state"].as_str().unwrap_or("") {
        "failed" => format!(
            "failed at {}: {}",
            m["failed_step"].as_str().unwrap_or("?"),
            m["error"].as_str().unwrap_or("")
        ),
        s => match m["progress"].as_f64() {
            Some(p) => format!("{s} {:.0} %", p * 100.0),
            None => s.to_string(),
        },
    }
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &MeetingCmd) -> anyhow::Result<ExitCode> {
    let mut c = Client::connect(&paths.socket())?;
    match cmd {
        MeetingCmd::Start { title } => {
            let r = c.call("meeting_start", json!({"title": title.join(" ")}))?;
            crate::print(cli.json, &r, || {
                format!("Recording: {}\n", r["title"].as_str().unwrap_or(""))
            });
        }
        MeetingCmd::Stop => {
            let r = c.call("meeting_stop", json!({}))?;
            crate::print(cli.json, &r, || {
                "Stopped: it goes to transcription.\n".to_string()
            });
        }
        MeetingCmd::Discard => {
            let r = c.call("meeting_stop", json!({"discard": true}))?;
            crate::print(cli.json, &r, || "Discarded.\n".to_string());
        }
        MeetingCmd::Mark => {
            let r = c.call("meeting_mark", json!({}))?;
            crate::print(cli.json, &r, || {
                format!(
                    "Marked at {} s.\n",
                    r["marked_ms"].as_i64().unwrap_or(0) / 1000
                )
            });
        }
        MeetingCmd::Resume => {
            let r = c.call("meeting_resume", json!({}))?;
            crate::print(cli.json, &r, || "Recording again.\n".to_string());
        }
        MeetingCmd::Status => {
            let r = c.call("meeting_live", json!({}))?;
            crate::print(cli.json, &r, || match r["recording"].as_object() {
                Some(m) => format!(
                    "Recording \"{}\" for {} s (mic {:.0} %, call {:.0} %){}\n",
                    m["name"].as_str().unwrap_or(""),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs() as i64)
                        - m["started_at"].as_i64().unwrap_or(0),
                    m["me"].as_f64().unwrap_or(0.0) * 100.0,
                    m["them"].as_f64().unwrap_or(0.0) * 100.0,
                    m["warning"]
                        .as_str()
                        .map(|w| format!(" WARNING: {w}"))
                        .unwrap_or_default()
                ),
                None => "Not recording.\n".to_string(),
            });
        }
        MeetingCmd::List => {
            let r = c.call("meeting_list", json!({}))?;
            crate::print(cli.json, &r, || {
                let items = r["items"].as_array().cloned().unwrap_or_default();
                if items.is_empty() {
                    return "No meetings yet. Record one from the bar.\n".to_string();
                }
                items
                    .iter()
                    .map(|m| {
                        format!(
                            "{}  {:>3} min  {}  [{}]{}\n",
                            m["id"].as_str().unwrap_or(""),
                            m["minutes"],
                            m["title"].as_str().unwrap_or(""),
                            step(m),
                            match m["todos"].as_i64().unwrap_or(0) {
                                0 => String::new(),
                                n => format!(" · {n} todos"),
                            }
                        )
                    })
                    .collect()
            });
        }
        MeetingCmd::Show { meeting } => {
            let r = c.call("meeting_get", json!({"meeting": meeting}))?;
            crate::print(cli.json, &r, || {
                format!(
                    "{} ({})\n\n{}\n",
                    r["meeting"]["title"].as_str().unwrap_or(""),
                    step(&r["meeting"]),
                    r["markdown"].as_str().unwrap_or("")
                )
            });
        }
        MeetingCmd::Retry { meeting, now } => {
            let action = if *now { "retry_now" } else { "retry" };
            let r = c.call("meeting_do", json!({"meeting": meeting, "action": action}))?;
            crate::print(cli.json, &r, || {
                format!("Queued again: {}.\n", r["queued"].as_str().unwrap_or("?"))
            });
        }
        MeetingCmd::Diarize { meeting } => {
            let r = c.call(
                "meeting_do",
                json!({"meeting": meeting, "action": "diarize"}),
            )?;
            crate::print(cli.json, &r, || {
                "Queued: the voices will be told apart.\n".to_string()
            });
        }
        MeetingCmd::Resummarize { meeting } => {
            let r = c.call(
                "meeting_do",
                json!({"meeting": meeting, "action": "resummarize"}),
            )?;
            crate::print(cli.json, &r, || {
                "Queued: the notes will be written again.\n".to_string()
            });
        }
        MeetingCmd::DeleteAudio { meeting } => {
            let r = c.call(
                "meeting_do",
                json!({"meeting": meeting, "action": "delete_audio"}),
            )?;
            crate::print(cli.json, &r, || {
                format!(
                    "Deleted {:.0} MB of audio.\n",
                    r["freed_bytes"].as_f64().unwrap_or(0.0) / 1e6
                )
            });
        }
        MeetingCmd::Forget { meeting, yes } => {
            if !yes {
                eprintln!("This removes the meeting, its transcript and its recording. Run again with --yes.");
                return Ok(ExitCode::from(2));
            }
            let r = c.call(
                "meeting_do",
                json!({"meeting": meeting, "action": "forget"}),
            )?;
            crate::print(cli.json, &r, || "Forgotten.\n".to_string());
        }
    }
    Ok(ExitCode::SUCCESS)
}
