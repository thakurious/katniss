//! `almanac meeting …` (PLAN A6): recorded calls, their transcripts and notes. Every command is a daemon op,
//! so the list is the one Trowel's Meetings view shows.

use std::process::ExitCode;

use almanac_core::paths::Paths;
use clap::Subcommand;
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

// ---- the calendar

#[derive(Subcommand)]
pub enum CalendarCmd {
    /// Sign in to Google Calendar (read only) in the browser.
    Login,
    /// Whether it is signed in and what is coming up.
    Status,
    /// Forget the sign-in (removes the token from the keyring).
    Logout,
    /// Read the calendar again now.
    Sync,
}

pub fn calendar(cli: &crate::Cli, paths: &Paths, cmd: &CalendarCmd) -> anyhow::Result<ExitCode> {
    use almanac_collect::calendar as cal;
    use cal::Vault as _;
    match cmd {
        CalendarCmd::Login => {
            let file = cal::client_file(&paths.config_dir);
            if !file.exists() {
                // Meetnotes' desktop client is the one this was planned with (A6.10): copy it once, privately.
                let from = paths
                    .home
                    .join("Projects/meetnotes/src/meetnotes/google/client_secret.json");
                if from.exists() {
                    std::fs::create_dir_all(&paths.config_dir)?;
                    std::fs::copy(&from, &file)?;
                    std::fs::set_permissions(
                        &file,
                        std::os::unix::fs::PermissionsExt::from_mode(0o600),
                    )?;
                    println!(
                        "Copied the Google client from {} to {}.",
                        from.display(),
                        file.display()
                    );
                } else {
                    anyhow::bail!(
                        "{} is missing: put a Google OAuth desktop client file there (calendar.readonly scope)",
                        file.display()
                    );
                }
            }
            let client =
                cal::parse_client(&std::fs::read_to_string(&file)?).map_err(anyhow::Error::msg)?;
            println!("Opening your browser to sign in. Allow read-only access to your calendar.");
            let open = |url: &str| {
                println!("If it doesn't open, go to:\n{url}");
                let _ = std::process::Command::new("xdg-open")
                    .arg(url)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
            };
            cal::login(
                &client,
                &cal::Keyring,
                &open,
                std::time::Duration::from_secs(300),
            )
            .map_err(anyhow::Error::msg)?;
            println!("Signed in. The token is in your keyring.");
            if let Ok(mut c) = Client::connect(&paths.socket()) {
                let _ = c.call("calendar_sync", json!({}));
                println!("Almanac will read the calendar within a minute.");
            }
        }
        CalendarCmd::Status => {
            let mut c = Client::connect(&paths.socket())?;
            let r = c.call("calendar_list", json!({}))?;
            crate::print(cli.json, &r, || {
                let mut out = format!(
                    "Client file: {}. Signed in: {}.\\n",
                    if r["client"] == json!(true) {
                        "yes"
                    } else {
                        "no"
                    },
                    if r["signed_in"] == json!(true) {
                        "yes"
                    } else {
                        "no (run `almanac calendar login`)"
                    }
                );
                for e in r["events"].as_array().into_iter().flatten() {
                    let at = |k: &str| {
                        chrono::DateTime::from_timestamp(e[k].as_i64().unwrap_or(0), 0)
                            .map(|t| {
                                t.with_timezone(&chrono::Local)
                                    .format("%a %H:%M")
                                    .to_string()
                            })
                            .unwrap_or_default()
                    };
                    out.push_str(&format!(
                        "{} – {}  {}\\n",
                        at("start"),
                        at("end"),
                        e["title"].as_str().unwrap_or("")
                    ));
                }
                out
            });
        }
        CalendarCmd::Logout => {
            cal::Keyring.clear();
            println!("Signed out: the token is removed from the keyring.");
        }
        CalendarCmd::Sync => {
            let mut c = Client::connect(&paths.socket())?;
            c.call("calendar_sync", json!({}))?;
            println!("Queued: the calendar is read within a minute.");
        }
    }
    Ok(ExitCode::SUCCESS)
}
