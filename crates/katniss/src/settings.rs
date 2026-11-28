//! `katniss settings …` (A12.1): the same settings the "Agents and integrations" view shows. `set` and `reset` go
//! through the daemon so they apply at once; with the daemon down they write `settings.toml` directly and say it
//! is read at the next start. `config.toml` is never rewritten.

use std::process::ExitCode;

use clap::Subcommand;
use katniss_core::paths::Paths;
use katniss_core::settings;
use serde_json::{json, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum SettingsCmd {
    /// Every setting with its value and where the value comes from.
    List,
    /// Change one: `katniss settings set llm.primary opencode`.
    Set { key: String, value: String },
    /// Go back to what config.toml (or the default) says.
    Reset { key: String },
    /// One tiny real model call to the primary or the backup agent, to see which answers (costs one call).
    Test {
        #[arg(default_value = "primary")]
        agent: String,
    },
}

fn shown(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &SettingsCmd) -> anyhow::Result<ExitCode> {
    match cmd {
        SettingsCmd::List => {
            let items = serde_json::to_value(settings::items(paths)?)?;
            crate::print(cli.json, &json!({"items": items}), || {
                let mut out = String::new();
                for i in items.as_array().into_iter().flatten() {
                    out.push_str(&format!(
                        "{:<34} {:<28} {}{}\n",
                        i["key"].as_str().unwrap_or(""),
                        shown(&i["value"]),
                        i["source"].as_str().unwrap_or(""),
                        if i["applies"] == "restart" {
                            "  (after a restart)"
                        } else {
                            ""
                        }
                    ));
                }
                out
            });
        }
        SettingsCmd::Set { key, value } => change(cli, paths, key, Some(value))?,
        SettingsCmd::Reset { key } => change(cli, paths, key, None)?,
        SettingsCmd::Test { agent } => {
            let mut c = Client::connect(&paths.socket())?;
            let r = c.call_slow(
                "agent_test",
                json!({"agent": agent}),
                std::time::Duration::from_secs(90),
            )?;
            crate::print(cli.json, &r, || {
                if r["passed"] == true {
                    format!(
                        "{} answered in {:.1} s ({}).\n",
                        r["agent"].as_str().unwrap_or("?"),
                        r["ms"].as_f64().unwrap_or(0.0) / 1000.0,
                        r["model"].as_str().unwrap_or("?")
                    )
                } else {
                    format!(
                        "{} didn't answer: {}\n",
                        r["agent"].as_str().unwrap_or("?"),
                        r["error"].as_str().unwrap_or("unknown error")
                    )
                }
            });
            if r["passed"] != true {
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn change(
    cli: &crate::Cli,
    paths: &Paths,
    key: &str,
    value: Option<&String>,
) -> anyhow::Result<()> {
    let changes = json!({key: value});
    let via_daemon = Client::connect(&paths.socket())
        .and_then(|mut c| c.call("settings_set", json!({"changes": changes})));
    let applied = match via_daemon {
        Ok(_) => "applied now",
        Err(e) if e.to_string().contains("isn't running") => {
            settings::set_many(paths, &[(key, value.map(String::as_str))])?;
            "saved; katnissd isn't running and reads it at its next start"
        }
        Err(e) => return Err(e),
    };
    crate::print(cli.json, &json!({"key": key, "applied": applied}), || {
        format!("{key}: {applied}\n")
    });
    Ok(())
}
