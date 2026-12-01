//! `katniss actions` (docs/SELF-CARE.md §10.7): what her hands did, from `actions.jsonl`. Works with the daemon down.

use std::process::ExitCode;

use clap::Subcommand;
use katniss_core::paths::Paths;
use katniss_core::selfcare::ago;
use katniss_hands::log::ActionLog;

#[derive(Subcommand)]
pub enum ActionsCmd {
    /// One action in full.
    Show { id: u64 },
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn run(
    cli: &crate::Cli,
    paths: &Paths,
    cmd: Option<&ActionsCmd>,
    limit: usize,
    of: Option<&str>,
) -> anyhow::Result<ExitCode> {
    let log = ActionLog::new(&paths.data_dir);
    match cmd {
        Some(ActionsCmd::Show { id }) => {
            let e = log
                .get(*id)
                .ok_or_else(|| anyhow::anyhow!("there is no action {id}"))?;
            crate::print(cli.json, &e, || {
                format!("{}\n", serde_json::to_string_pretty(&e).unwrap_or_default())
            });
        }
        None => {
            let v = log.read(limit, None, of);
            crate::print(cli.json, &serde_json::json!({"actions": v}), || {
                let mut out = String::new();
                for e in &v {
                    out.push_str(&format!(
                        "{:>5}  {:<10} {:<8} {:<13} {}\n",
                        e["id"],
                        ago(e["at"].as_i64().unwrap_or(0), now()),
                        e["action"].as_str().unwrap_or(""),
                        e["tier"].as_str().unwrap_or(""),
                        e["what"].as_str().unwrap_or("")
                    ));
                }
                if out.is_empty() {
                    out.push_str("She hasn't done anything with her hands yet.\n");
                }
                out
            });
        }
    }
    Ok(ExitCode::SUCCESS)
}
