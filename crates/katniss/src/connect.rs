//! `katniss integrations|pending|mail|gmail|jira …` (A12): what Katniss's integration views do, from the shell. An
//! agent can use `mail compose` and `jira comment` to put a preview in front of you; only a person at a terminal can
//! `pending confirm`, which asks for a typed yes (it refuses without a terminal), or press ↵ in Katniss.

use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use katniss_core::paths::Paths;
use serde_json::json;

use crate::client::Client;

#[derive(Subcommand)]
pub enum IntegrationsCmd {
    /// Jira, Slack and Gmail: on or off, last read, problems, what is followed.
    Status,
    /// Read one now (jira, slack, gmail) or all of them.
    Sync {
        #[arg(default_value = "all")]
        which: String,
    },
    /// Forget everything read from one (todos made from it stay).
    Purge { which: String },
}

#[derive(Subcommand)]
pub enum PendingCmd {
    /// Everything waiting for your ↵.
    List,
    /// Show exactly what would be sent, ask, and send it. Needs a terminal.
    Confirm { id: i64 },
    /// Throw one away.
    Discard { id: i64 },
}

#[derive(Subcommand)]
pub enum MailCmd {
    /// Write a mail: it becomes a preview that waits for your ↵ (in Katniss: Compose mail, or `katniss pending confirm`).
    Compose {
        #[arg(long)]
        to: String,
        #[arg(long)]
        cc: Option<String>,
        #[arg(long)]
        subject: String,
        /// The message; `-` reads it from standard input.
        #[arg(long)]
        body: String,
        /// The id of the mail this answers (it is threaded under it).
        #[arg(long)]
        reply_to: Option<String>,
        /// Only save it as a draft in Gmail when confirmed.
        #[arg(long)]
        draft: bool,
        /// Who is asking: `cli` (default) or `agent:<name>`.
        #[arg(long, default_value = "cli")]
        by: String,
    },
}

#[derive(Subcommand)]
pub enum GmailCmd {
    /// Sign in to Google in your browser (read-only; `--compose` also allows writing mail).
    Connect {
        #[arg(long)]
        compose: bool,
    },
}

#[derive(Subcommand)]
pub enum T3Cmd {
    /// Sign in to T3 Code in your browser (approve Katniss there and pick Full access).
    Connect,
    /// Whether Katniss is signed in to T3, and for how many more days.
    Status,
    /// Compare T3's live tools with the ones Katniss has placed (new, gone, changed).
    Tools,
    /// Sign out: T3 ends the session and the token is forgotten.
    Disconnect,
}

#[derive(Subcommand)]
pub enum JiraCmd {
    /// Propose a comment on an issue: a preview that waits for your ↵.
    Comment {
        key: String,
        text: String,
        #[arg(long, default_value = "cli")]
        by: String,
    },
}

fn daemon(paths: &Paths) -> anyhow::Result<Client> {
    Client::connect(&paths.socket())
}

pub fn integrations(
    cli: &crate::Cli,
    paths: &Paths,
    cmd: &IntegrationsCmd,
) -> anyhow::Result<ExitCode> {
    let mut c = daemon(paths)?;
    match cmd {
        IntegrationsCmd::Status => {
            let r = c.call("integrations_status", json!({}))?;
            crate::print(cli.json, &r, || {
                let mut out = String::new();
                for i in r["integrations"].as_array().into_iter().flatten() {
                    out.push_str(&format!(
                        "{:<6} {:<4} followed {:<3} waiting-to-send {} {}\n",
                        i["integration"].as_str().unwrap_or(""),
                        if i["enabled"] == true { "on" } else { "off" },
                        i["selected"].as_array().map_or(0, Vec::len),
                        i["pending"],
                        i["error"]
                            .as_str()
                            .map_or(String::new(), |e| format!("PROBLEM: {e}"))
                    ));
                }
                out
            });
        }
        IntegrationsCmd::Sync { which } => {
            c.call("integration_sync", json!({"integration": which}))?;
            crate::print(cli.json, &json!({"queued": which}), || {
                format!("{which}: will be read within seconds\n")
            });
        }
        IntegrationsCmd::Purge { which } => {
            let r = c.call("integration_purge", json!({"integration": which}))?;
            crate::print(cli.json, &r, || {
                format!("{which}: removed {} stored items\n", r["removed"])
            });
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn pending(cli: &crate::Cli, paths: &Paths, cmd: &PendingCmd) -> anyhow::Result<ExitCode> {
    let mut c = daemon(paths)?;
    match cmd {
        PendingCmd::List => {
            let r = c.call("pending_list", json!({}))?;
            crate::print(cli.json, &r, || {
                let mut out = String::new();
                for a in r["actions"].as_array().into_iter().flatten() {
                    out.push_str(&format!(
                        "#{:<4} {:<6} {} (by {})\n",
                        a["action"],
                        a["integration"].as_str().unwrap_or(""),
                        a["title"].as_str().unwrap_or(""),
                        a["created_by"].as_str().unwrap_or("")
                    ));
                }
                if out.is_empty() {
                    out.push_str("nothing is waiting\n");
                }
                out
            });
        }
        PendingCmd::Confirm { id } => {
            if !std::io::stdin().is_terminal() {
                anyhow::bail!(
                    "confirming needs a person at a terminal: press ↵ in Katniss instead"
                );
            }
            let list = c.call("pending_list", json!({}))?;
            let Some(a) = list["actions"]
                .as_array()
                .and_then(|l| l.iter().find(|a| a["action"] == *id))
            else {
                anyhow::bail!("nothing is waiting under #{id}");
            };
            println!(
                "{}\n\n{}\n",
                a["title"].as_str().unwrap_or(""),
                a["preview"].as_str().unwrap_or("")
            );
            print!("Send exactly this? Type yes: ");
            std::io::stdout().flush()?;
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line)?;
            if line.trim() != "yes" {
                println!("Not sent.");
                return Ok(ExitCode::FAILURE);
            }
            let r = Client::connect(&paths.socket())?.call_slow(
                "pending_confirm",
                json!({"action": id}),
                Duration::from_secs(60),
            )?;
            if let Some(e) = r["error"].as_str() {
                anyhow::bail!("not sent: {e}");
            }
            crate::print(cli.json, &r, || "Done.\n".to_string());
        }
        PendingCmd::Discard { id } => {
            c.call("pending_discard", json!({"action": id}))?;
            crate::print(cli.json, &json!({"discarded": id}), || {
                format!("#{id} thrown away\n")
            });
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn mail(cli: &crate::Cli, paths: &Paths, cmd: &MailCmd) -> anyhow::Result<ExitCode> {
    let MailCmd::Compose {
        to,
        cc,
        subject,
        body,
        reply_to,
        draft,
        by,
    } = cmd;
    let body = if body == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
        s
    } else {
        body.clone()
    };
    let r = daemon(paths)?.call(
        "mail_compose",
        json!({"to": to, "cc": cc, "subject": subject, "body": body, "reply_to": reply_to,
               "mode": if *draft { "draft" } else { "send" }, "created_by": by}),
    )?;
    crate::print(cli.json, &r, || {
        format!(
            "Preview #{} is waiting for your ↵ (Katniss: Compose mail → Waiting to send, or `katniss pending confirm {}`). Nothing has been sent.\n",
            r["action"], r["action"]
        )
    });
    Ok(ExitCode::SUCCESS)
}

pub fn jira(cli: &crate::Cli, paths: &Paths, cmd: &JiraCmd) -> anyhow::Result<ExitCode> {
    let JiraCmd::Comment { key, text, by } = cmd;
    let r = daemon(paths)?.call(
        "jira_comment",
        json!({"key": key, "text": text, "created_by": by}),
    )?;
    crate::print(cli.json, &r, || {
        format!(
            "Comment #{} is waiting for your ↵. Nothing has been sent.\n",
            r["action"]
        )
    });
    Ok(ExitCode::SUCCESS)
}

/// Signs in to Google in this process (the daemon isn't needed): prints the URL as well as opening the browser.
pub fn gmail(cli: &crate::Cli, paths: &Paths, cmd: &GmailCmd) -> anyhow::Result<ExitCode> {
    let GmailCmd::Connect { compose } = cmd;
    let config = katniss_core::settings::load(paths)?;
    let client = katniss_connect::google::load_client(&paths.expand(&config.gmail.client_file))?;
    let vault = katniss_connect::google::default_vault(&paths.config_dir);
    let scopes: Vec<&str> = if *compose {
        vec![
            katniss_connect::google::READONLY,
            katniss_connect::google::COMPOSE,
        ]
    } else {
        vec![katniss_connect::google::READONLY]
    };
    let open = |url: &str| {
        eprintln!("Opening your browser. If nothing opens, visit:\n{url}");
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    };
    let granted = katniss_connect::google::login(
        &client,
        vault.as_ref(),
        &scopes,
        &open,
        Duration::from_secs(300),
    )?;
    let _ = Client::connect(&paths.socket())
        .and_then(|mut c| c.call("integration_sync", json!({"integration": "gmail"})));
    crate::print(
        cli.json,
        &json!({"signed_in": true, "scope": granted}),
        || {
            "Signed in. Turn Gmail on and pick labels under Agents and integrations → Follow.\n"
                .to_string()
        },
    );
    Ok(ExitCode::SUCCESS)
}

pub fn t3(cli: &crate::Cli, paths: &Paths, cmd: &T3Cmd) -> anyhow::Result<ExitCode> {
    use katniss_connect::t3_signin::{self as signin, SignIn};
    let config = katniss_core::settings::load(paths)?;
    let secrets = katniss_connect::secrets::from_config(&config.social.secrets, &paths.config_dir);
    let url = katniss_connect::t3::endpoint(&config.t3.url, &paths.home).ok_or_else(|| {
        anyhow::anyhow!(
            "T3 isn't running: no server in ~/.t3/userdata/server-runtime.json and no t3.url"
        )
    })?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    match cmd {
        T3Cmd::Connect => {
            let open = |u: &str| {
                eprintln!("Opening your browser: approve Katniss and pick Full access. If nothing opens, visit:\n{u}");
                let _ = std::process::Command::new("xdg-open")
                    .arg(u)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
            };
            let t = signin::login(&url, secrets.as_ref(), &open, Duration::from_secs(600), now)?;
            katniss_core::settings::set(paths, "t3.enabled", "true")?;
            let days = (t.expires_at - now) / 86_400;
            crate::print(
                cli.json,
                &json!({"signed_in": true, "days": days, "scope": t.scope}),
                || format!("Signed in to T3 for {days} days ({}).\n", t.scope),
            );
        }
        T3Cmd::Status => {
            let st = signin::status(secrets.as_ref(), now);
            let (state, days) = match st {
                SignIn::Missing => ("not signed in", None),
                SignIn::Expired => ("expired", None),
                SignIn::Valid { days_left } => ("signed in", Some(days_left)),
            };
            crate::print(
                cli.json,
                &json!({"state": state, "days_left": days, "server": url, "enabled": config.t3.enabled}),
                || {
                    format!(
                        "{state}{} · {url}\n",
                        days.map(|d| format!(" ({d} days left)"))
                            .unwrap_or_default()
                    )
                },
            );
        }
        T3Cmd::Tools => {
            let token = secrets
                .get(katniss_connect::t3::TOKEN)
                .ok_or_else(|| anyhow::anyhow!("not signed in: katniss t3 connect"))?;
            let list = katniss_connect::t3::T3::new(&url, &token)
                .list_tools()
                .map_err(|e| anyhow::anyhow!(e))?;
            let r = katniss_connect::t3_tools::review(&list);
            let n = list["tools"].as_array().map_or(0, Vec::len);
            crate::print(
                cli.json,
                &json!({"tools": n, "new": r.new, "gone": r.gone, "changed": r.changed}),
                || {
                    format!(
                        "{n} tools. New: {:?}. Gone: {:?}. Changed: {:?}\n",
                        r.new, r.gone, r.changed
                    )
                },
            );
        }
        T3Cmd::Disconnect => {
            signin::sign_out(&url, secrets.as_ref());
            katniss_core::settings::set(paths, "t3.enabled", "false")?;
            crate::print(cli.json, &json!({"signed_in": false}), || {
                "Signed out of T3.\n".to_string()
            });
        }
    }
    Ok(ExitCode::SUCCESS)
}
