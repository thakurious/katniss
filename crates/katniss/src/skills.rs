//! `katniss skills …` (D68): her skills, the person's own ways of doing things, from the terminal. The same ops she
//! uses (`skill_list`, `skill_get`, `skill_save`, `skill_remove`), through the daemon. The files are
//! `~/.local/share/katniss/skills/<name>.md` and can be edited by hand.

use std::io::Read;
use std::process::ExitCode;

use clap::Subcommand;
use katniss_core::paths::Paths;
use serde_json::{json, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum SkillsCmd {
    /// The skills she knows, with when to use each.
    List {
        /// A word of its name or when to use it.
        query: Option<String>,
    },
    /// One skill's steps.
    Show { name: String },
    /// Teach her one (or change it; the old steps are kept): `katniss skills add "cut a release" --when "when I say
    /// ship it" --steps "1. Check main. 2. Tag it."`. `--steps -` reads them from the terminal's input.
    Add {
        name: String,
        /// One line: when to use it.
        #[arg(long)]
        when: String,
        /// The steps in plain words, or `-` for standard input.
        #[arg(long)]
        steps: String,
    },
    /// Take one away (it is kept aside and can be added back).
    Remove { name: String },
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &SkillsCmd) -> anyhow::Result<ExitCode> {
    let mut c = Client::connect(&paths.socket())?;
    let r: Value = match cmd {
        SkillsCmd::List { query } => c.call("skill_list", json!({"query": query}))?,
        SkillsCmd::Show { name } => c.call("skill_get", json!({"name": name}))?,
        SkillsCmd::Add { name, when, steps } => {
            let steps = if steps == "-" {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s)?;
                s
            } else {
                steps.clone()
            };
            c.call(
                "skill_save",
                json!({"name": name, "description": when, "steps": steps}),
            )?
        }
        SkillsCmd::Remove { name } => c.call("skill_remove", json!({"name": name}))?,
    };
    crate::print(cli.json, &r, || match cmd {
        SkillsCmd::List { .. } => {
            let mut out = String::new();
            for s in r["skills"].as_array().into_iter().flatten() {
                out.push_str(&format!(
                    "{:<28} {}\n",
                    s["name"].as_str().unwrap_or(""),
                    s["description"].as_str().unwrap_or("")
                ));
            }
            if out.is_empty() {
                out.push_str("No skills yet. `katniss skills add --help`, or tell her how you do something.\n");
            }
            out
        }
        SkillsCmd::Show { .. } => format!(
            "{}: {}\n\n{}\n",
            r["skill"]["name"].as_str().unwrap_or(""),
            r["skill"]["description"].as_str().unwrap_or(""),
            r["skill"]["steps"].as_str().unwrap_or("")
        ),
        _ => format!("{}\n", r["said"].as_str().unwrap_or("Done.")),
    });
    Ok(ExitCode::SUCCESS)
}
