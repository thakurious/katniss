//! `katniss keep` (D83): the secrets keeper, for the person only. These commands are not tools and not socket ops: a
//! password is never said to her model, so adding, importing and removing happen here, in the terminal. Nothing below prints a
//! stored value (`copy` puts one on the clipboard and clears it again).

use std::io::{BufRead, Write};
use std::process::{Command, ExitCode, Stdio};

use clap::Subcommand;
use katniss_core::paths::Paths;
use katniss_keep::{chrome, Keep, Keyring};
use serde_json::json;

#[derive(Subcommand)]
pub enum KeepCmd {
    /// How many logins are kept, and whether the key is in the keyring.
    Status,
    /// The logins that match some words (site and user only, never a password).
    List { query: Vec<String> },
    /// Import the saved logins of a browser (chrome, chromium or brave): reads each profile's `Login Data`, decrypts with the
    /// key in the keyring and keeps them in the encrypted file. Importing twice changes nothing. `--dry-run` counts only.
    Import {
        #[arg(default_value = "chrome")]
        browser: String,
        #[arg(long)]
        dry_run: bool,
        /// Only this profile ("Default", "Profile 1").
        #[arg(long)]
        profile: Option<String>,
    },
    /// Keep a login by hand: the password is asked for here, without echo.
    Add { site: String, username: String },
    /// Forget a login (its id from `list`).
    Remove { id: String },
    /// Put a login's password on the clipboard (marked sensitive) and clear it after 30 seconds.
    Copy { query: Vec<String> },
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn keep(paths: &Paths) -> Keep {
    Keep::new(paths.keep_file(), Box::new(Keyring))
}

fn ask_secret(prompt: &str) -> anyhow::Result<String> {
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let tty = std::io::IsTerminal::is_terminal(&std::io::stdin());
    if tty {
        let _ = Command::new("stty").arg("-echo").status();
    }
    let mut line = String::new();
    let r = std::io::stdin().lock().read_line(&mut line);
    if tty {
        let _ = Command::new("stty").arg("echo").status();
        eprintln!();
    }
    r?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &KeepCmd) -> anyhow::Result<ExitCode> {
    let k = keep(paths);
    match cmd {
        KeepCmd::Status => {
            let n = k.load().map(|v| v.entries.len());
            let key = katniss_keep::KeyStore::get(&Keyring).map(|o| o.is_some());
            crate::print(
                cli.json,
                &json!({"file": k.path(), "kept": n.as_ref().ok(), "key_in_keyring": key.as_ref().ok(),
                        "problem": n.as_ref().err().map(ToString::to_string)}),
                || match &n {
                    Ok(n) => format!("{n} logins kept in {}\n", k.path().display()),
                    Err(e) => format!("can't open the keeper: {e}\n"),
                },
            );
        }
        KeepCmd::List { query } => {
            let v = k.load()?;
            let q = query.join(" ");
            let rows: Vec<_> = if q.trim().is_empty() {
                v.entries.iter().collect()
            } else {
                v.find(&q, 50)
            };
            crate::print(
                cli.json,
                &json!({"logins": rows.iter().map(|e| e.public()).collect::<Vec<_>>()}),
                || {
                    rows.iter()
                        .map(|e| format!("{}  {}  {}\n", e.id, e.site, e.username))
                        .collect()
                },
            );
        }
        KeepCmd::Import {
            browser,
            dry_run,
            profile,
        } => {
            let profiles = chrome::profiles(&paths.home.join(".config"), browser)?;
            let profiles: Vec<_> = profiles
                .into_iter()
                .filter(|p| profile.as_ref().is_none_or(|w| &p.name == w))
                .collect();
            if profiles.is_empty() {
                anyhow::bail!("no {browser} profile with saved logins found");
            }
            let pw = chrome::safe_storage_password(browser);
            let v11 = pw.as_ref().map(|p| chrome::derive_key(p));
            let v10 = chrome::derive_key("peanuts");
            let mut vault = k.load()?;
            let mut total = chrome::Report::default();
            let mut lines = Vec::new();
            for p in &profiles {
                let (logins, mut rep) = chrome::read_logins(&p.login_data, v11.as_deref(), &v10)?;
                chrome::merge(
                    &mut vault,
                    &logins,
                    &format!("{browser}:{}", p.name),
                    now(),
                    &mut rep,
                );
                lines.push(format!(
                    "{}: {} saved, {} new, {} changed, {} already kept, {} without a login or password, {} I couldn't decrypt",
                    p.name, rep.rows, rep.added, rep.updated, rep.same, rep.skipped, rep.undecryptable
                ));
                total.rows += rep.rows;
                total.added += rep.added;
                total.updated += rep.updated;
                total.same += rep.same;
                total.skipped += rep.skipped;
                total.undecryptable += rep.undecryptable;
            }
            if !*dry_run {
                k.save(&vault)?;
            }
            crate::print(
                cli.json,
                &json!({"dry_run": dry_run, "saved_in_browser": total.rows, "added": total.added, "updated": total.updated,
                        "already_kept": total.same, "skipped": total.skipped, "undecryptable": total.undecryptable,
                        "kept_now": vault.entries.len(), "keyring_password_found": pw.is_some()}),
                || {
                    let mut s = lines.join("\n");
                    s.push_str(&format!(
                        "\n{} kept now{}\n",
                        vault.entries.len(),
                        if *dry_run {
                            " (dry run: nothing was written)"
                        } else {
                            ""
                        }
                    ));
                    s
                },
            );
        }
        KeepCmd::Add { site, username } => {
            let pw = ask_secret("Password: ")?;
            if pw.is_empty() {
                anyhow::bail!("no password given");
            }
            let mut v = k.load()?;
            let o = v.upsert(site, username, &pw, "", "added by hand", now());
            k.save(&v)?;
            crate::print(cli.json, &json!({"result": format!("{o:?}")}), || {
                format!("{o:?}: {site} ({username})\n")
            });
        }
        KeepCmd::Remove { id } => {
            let mut v = k.load()?;
            let gone = v.remove(id);
            if gone {
                k.save(&v)?;
            }
            crate::print(cli.json, &json!({"removed": gone}), || {
                if gone {
                    "Forgotten.\n".into()
                } else {
                    "No login has that id.\n".into()
                }
            });
        }
        KeepCmd::Copy { query } => {
            let v = k.load()?;
            let hits = v.find(&query.join(" "), 5);
            let [e] = hits.as_slice() else {
                if hits.is_empty() {
                    anyhow::bail!("nothing matches");
                }
                anyhow::bail!(
                    "{} logins match: {}",
                    hits.len(),
                    hits.iter()
                        .map(|e| format!("{} ({})", e.site, e.username))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            };
            let mut c = Command::new("wl-copy")
                .arg("--sensitive")
                .stdin(Stdio::piped())
                .spawn()?;
            c.stdin
                .take()
                .ok_or_else(|| anyhow::anyhow!("no stdin"))?
                .write_all(e.password.as_bytes())?;
            c.wait()?;
            eprintln!(
                "Copied the password for {} ({}). Clearing in 30 s.",
                e.site, e.username
            );
            std::thread::sleep(std::time::Duration::from_secs(30));
            let held = Command::new("wl-paste").arg("--no-newline").output().ok();
            if held.is_some_and(|o| o.stdout == e.password.as_bytes()) {
                let _ = Command::new("wl-copy").arg("--clear").status();
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
