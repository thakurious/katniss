//! `katniss heal …` (docs/SELF-CARE.md, D65): backups, restore, the change gate, the apply protocol and the watchdog.
//! Everything here works with the daemon down: it is the way back when the daemon is what broke. The daemon's `heal_*`
//! ops preview and then start these same commands, detached, so restarting the daemon never stops them halfway.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use katniss_core::paths::Paths;
use katniss_core::selfcare;
use katniss_safe::apply::{self, Config, Ctx};
use katniss_safe::change::{Change, State};
use katniss_safe::gate::{Gate, Shell};
use katniss_safe::host::{Host, SystemdHost};
use katniss_safe::land;
use katniss_safe::snapshot::{self, Keep, NewSnapshot};
use serde_json::json;

use crate::client::Client;

#[derive(Subcommand)]
pub enum HealCmd {
    /// The backups, which is last good, what differs from it, and the changes.
    Status,
    /// Back up what runs now (binaries, units, config, the QML); `--everything` adds the database.
    Snapshot {
        #[arg(long, default_value = "manual")]
        label: String,
        #[arg(long)]
        everything: bool,
    },
    /// Check that a backup's stored copies are whole.
    Check { id: String },
    /// How what runs now differs from a backup (default: last good).
    Drift { id: Option<String> },
    /// Put a backup back (an id, or last-good); takes a backup of what is there first, so this can be undone.
    Restore {
        id: String,
        /// Also put the database back: this throws away everything that happened since.
        #[arg(long)]
        with_data: bool,
        /// Who asked, for the journal.
        #[arg(long, default_value = "person")]
        who: String,
    },
    /// Run a change's checks in its worktree and stage what passed (notifies at the end). Brings today's main into the
    /// branch first, covers the crates the change touched, and can be run again on a failed or stale change.
    Verify {
        change: String,
        /// The change's worktree (kept in its record after the first time).
        #[arg(long)]
        worktree: Option<PathBuf>,
        #[arg(long, default_value = "main")]
        base: String,
    },
    /// Apply a verified change: back up, swap, start, check, watch for three minutes, roll back if it isn't healthy;
    /// once it is trusted it is merged into main (local only).
    Apply {
        change: String,
        /// Probation in seconds (default 180).
        #[arg(long)]
        probation: Option<u64>,
        #[arg(long, default_value = "person")]
        who: String,
    },
    /// Merge a trusted change into main now (the watchdog also retries this every two minutes).
    Land { change: String },
    /// Free a change stuck "applying" because its process died (nothing is running it); it is marked abandoned.
    Recover { change: String },
    /// One pass of the watchdog (from the timer): restores last good only if she is down and the files differ.
    Watch,
    /// Remove old backups by the retention rules.
    Prune,
    /// Show one change.
    Change { id: String },
    /// The units for the watchdog timer; `--yes` writes and starts them.
    InstallWatchdog {
        #[arg(long)]
        yes: bool,
    },
}

pub fn host(paths: &Paths) -> SystemdHost {
    let sock = paths.socket();
    SystemdHost {
        probe: Box::new(move || {
            Client::connect(&sock)
                .and_then(|mut c| c.call("status", json!({})))
                .map(|_| ())
                .map_err(|e| e.to_string())
        }),
        must_run: vec!["katnissd.service".into()],
    }
}

fn config(probation: Option<u64>) -> Config {
    let mut c = Config::default();
    if let Some(p) = probation {
        c.probation = Duration::from_secs(p);
    }
    c
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn resolve_id(store: &katniss_safe::store::Store, id: &str) -> anyhow::Result<String> {
    if id == "last-good" {
        return store
            .last_good()
            .ok_or_else(|| anyhow::anyhow!("there is no last-good backup yet"));
    }
    if id == "latest" {
        return snapshot::list(store)
            .first()
            .map(|m| m.id.clone())
            .ok_or_else(|| anyhow::anyhow!("there is no backup yet"));
    }
    Ok(id.to_string())
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &HealCmd) -> anyhow::Result<ExitCode> {
    let store = selfcare::store(paths);
    let layout = selfcare::layout(paths);
    let copy = selfcare::db_copy(paths);
    match cmd {
        HealCmd::Status => {
            let v = selfcare::overview(paths, now());
            crate::print(cli.json, &v, || {
                let mut out = format!("{}\n", v["said"].as_str().unwrap_or(""));
                for s in v["snapshots"].as_array().into_iter().flatten() {
                    out.push_str(&format!(
                        "  {}{}  {}  {} files, {} MB{}\n",
                        s["id"].as_str().unwrap_or(""),
                        if s["last_good"] == true {
                            "  (last good)"
                        } else {
                            ""
                        },
                        s["when"].as_str().unwrap_or(""),
                        s["files"],
                        s["bytes"].as_u64().unwrap_or(0) / 1_000_000,
                        if s["with_data"] == true {
                            ", with the database"
                        } else {
                            ""
                        }
                    ));
                }
                for c in v["changes"].as_array().into_iter().flatten() {
                    out.push_str(&format!(
                        "  change {}  {}  {}\n",
                        c["id"].as_str().unwrap_or(""),
                        c["state_words"].as_str().unwrap_or(""),
                        c["goal"].as_str().unwrap_or("")
                    ));
                }
                out
            });
        }
        HealCmd::Snapshot { label, everything } => {
            let m = snapshot::create(
                &store,
                &layout,
                &NewSnapshot {
                    label,
                    why: "asked for",
                    who: "person",
                    with_data: *everything,
                    commit: selfcare::source_commit(paths),
                    db_schema: None,
                    at: now(),
                },
                &copy,
            )?;
            let v = selfcare::snapshot_json(&m, now(), store.last_good().as_deref());
            crate::print(cli.json, &v, || {
                format!(
                    "Backed up {} files ({} MB) as {}.\n",
                    m.files.len(),
                    m.bytes() / 1_000_000,
                    m.id
                )
            });
        }
        HealCmd::Check { id } => {
            let id = resolve_id(&store, id)?;
            let m = snapshot::load(&store, &id)?;
            snapshot::verify(&store, &m)?;
            crate::print(cli.json, &json!({"id": id, "ok": true}), || {
                format!("{id}: every stored copy is whole.\n")
            });
        }
        HealCmd::Drift { id } => {
            let id = match id {
                Some(i) => resolve_id(&store, i)?,
                None => resolve_id(&store, "last-good")?,
            };
            let d = snapshot::drift(&layout, &snapshot::load(&store, &id)?)?;
            crate::print(cli.json, &serde_json::to_value(&d)?, || {
                if d.none() {
                    format!("What runs is exactly {id}.\n")
                } else {
                    let mut out = format!("Compared with {id}:\n");
                    for (w, l) in [
                        ("changed", &d.changed),
                        ("missing", &d.missing),
                        ("added", &d.extra),
                    ] {
                        for p in l {
                            out.push_str(&format!("  {w}: {p}\n"));
                        }
                    }
                    out
                }
            });
        }
        HealCmd::Restore { id, with_data, who } => {
            let id = resolve_id(&store, id)?;
            let h = host(paths);
            let ctx = Ctx {
                store: &store,
                layout: &layout,
                host: &h,
                db: &copy,
                runner: &Shell,
                cfg: Config::default(),
                who,
            };
            let r = apply::rollback(&ctx, &id, *with_data)?;
            crate::print(cli.json, &serde_json::to_value(&r)?, || {
                if r.undone {
                    format!("{id} wouldn't start, so everything is as it was.\n")
                } else {
                    format!(
                        "Back to {id}: {} files put back, {} added ones removed{}. To undo this: katniss heal restore {}\n",
                        r.written,
                        r.removed,
                        if r.data_restored { ", the database too" } else { "" },
                        r.undo_snapshot
                    )
                }
            });
        }
        HealCmd::Verify {
            change,
            worktree,
            base,
        } => {
            let mut c = Change::load(&store, change)?;
            if let Some(w) = worktree {
                c.worktree = Some(w.to_string_lossy().into_owned());
            }
            let wt =
                PathBuf::from(c.worktree.clone().ok_or_else(|| {
                    anyhow::anyhow!("the change has no worktree; pass --worktree")
                })?);
            let build = std::env::var_os("KATNISS_BUILD_TARGET")
                .map(PathBuf::from)
                .unwrap_or_else(|| paths.home.join(".cache/katniss-build/safe-target"));
            let tmp = paths.home.join(".cache/katniss-build/test-tmp");
            std::fs::create_dir_all(&tmp)?;
            let g = Gate {
                store: &store,
                layout: &layout,
                runner: &Shell,
                worktree: &wt,
                base,
                target_dir: &build,
                tmp_dir: &tmp,
                at: now(),
            };
            let mut say = |s: &katniss_safe::change::GateStep| {
                eprintln!(
                    "{} {} ({}s)",
                    if s.ok { "ok  " } else { "FAIL" },
                    s.name,
                    s.secs
                )
            };
            katniss_safe::gate::verify(&g, &mut c, &mut say)?;
            let h = host(paths);
            let words = match c.state {
                State::Verified => format!("Ready to apply: {}", c.goal),
                _ => format!(
                    "The change \u{201c}{}\u{201d} failed its checks at {}",
                    c.goal,
                    c.gate
                        .iter()
                        .find(|g| !g.ok)
                        .map_or("a step", |g| g.name.as_str())
                ),
            };
            h.notify("Katniss", &words);
            crate::print(cli.json, &selfcare::change_json(&c, now()), || {
                format!("{words}.\n")
            });
            if c.state != State::Verified {
                return Ok(ExitCode::from(2));
            }
        }
        HealCmd::Apply {
            change,
            probation,
            who,
        } => {
            let mut c = Change::load(&store, change)?;
            let h = host(paths);
            let ctx = Ctx {
                store: &store,
                layout: &layout,
                host: &h,
                db: &copy,
                runner: &Shell,
                cfg: config(*probation),
                who,
            };
            // This runs detached, so nobody reads its output: say a failure out loud instead of dying silently.
            let out = match apply::apply(&ctx, &mut c) {
                Ok(out) => out,
                Err(e) => {
                    h.notify(
                        "Katniss could not apply the update",
                        &format!("{e}: {}", c.goal),
                    );
                    return Err(e.into());
                }
            };
            crate::print(cli.json, &serde_json::to_value(&out)?, || {
                format!("{out:?}\n")
            });
            if !matches!(out, apply::Outcome::Confirmed { .. }) {
                return Ok(ExitCode::from(3));
            }
        }
        HealCmd::Land { change } => {
            let mut c = Change::load(&store, change)?;
            if c.state != State::Confirmed {
                anyhow::bail!(
                    "this change is {}; only a trusted change is merged into main",
                    c.state.word()
                );
            }
            let l = land::land(
                &Shell,
                &mut c,
                layout.ui_dirs.first().map(|p| p.as_path()),
                now(),
            )?;
            c.save(&store)?;
            crate::print(cli.json, &selfcare::change_json(&c, now()), || {
                if l.already {
                    format!("{} is in main already.\n", c.id)
                } else {
                    format!(
                        "{} is merged into main ({}).\n",
                        c.id,
                        &l.head[..l.head.len().min(10)]
                    )
                }
            });
        }
        HealCmd::Recover { change } => {
            let mut c = Change::load(&store, change)?;
            let swapped = apply::recover(&store, now(), &mut c)?;
            crate::print(cli.json, &selfcare::change_json(&c, now()), || {
                format!(
                    "{} is abandoned: its apply had stopped before it finished ({swapped} of {} files were already in place).\n",
                    c.id,
                    c.staged.len()
                )
            });
        }
        HealCmd::Watch => {
            let h = host(paths);
            let ctx = Ctx {
                store: &store,
                layout: &layout,
                host: &h,
                db: &copy,
                runner: &Shell,
                cfg: Config::default(),
                who: "watchdog",
            };
            let w = apply::watch(&ctx)?;
            crate::print(cli.json, &serde_json::to_value(&w)?, || format!("{w:?}\n"));
        }
        HealCmd::Prune => {
            let protect: Vec<String> = store
                .last_good()
                .into_iter()
                .chain(
                    Change::list(&store)
                        .into_iter()
                        .filter(|c| c.created_at > now() - 7 * 86_400)
                        .filter_map(|c| c.snapshot),
                )
                .collect();
            let r = snapshot::prune(
                &store,
                now(),
                &Keep {
                    newest: 8,
                    protect,
                    min_age: 86_400,
                },
            )?;
            crate::print(cli.json, &serde_json::to_value(&r)?, || {
                format!(
                    "Removed {} backups and {} stored files ({} MB).\n",
                    r.snapshots.len(),
                    r.blobs,
                    r.bytes / 1_000_000
                )
            });
        }
        HealCmd::Change { id } => {
            let c = Change::load(&store, id)?;
            let v = selfcare::change_json(&c, now());
            crate::print(cli.json, &v, || {
                format!("{} — {}: {}\n", c.id, c.state.word(), c.goal)
            });
        }
        HealCmd::InstallWatchdog { yes } => install_watchdog(cli, paths, *yes)?,
    }
    Ok(ExitCode::SUCCESS)
}

const WATCHDOG_SERVICE: &str = "[Unit]\nDescription=Katniss watchdog: one pass (docs/SELF-CARE.md)\n\n[Service]\nType=oneshot\nExecStart=%h/.local/bin/katniss heal watch\n";
const WATCHDOG_TIMER: &str = "[Unit]\nDescription=Katniss watchdog, every two minutes\n\n[Timer]\nOnBootSec=3min\nOnUnitActiveSec=2min\nAccuracySec=15s\n\n[Install]\nWantedBy=timers.target\n";

fn install_watchdog(cli: &crate::Cli, paths: &Paths, yes: bool) -> anyhow::Result<()> {
    let dir = paths.home.join(".config/systemd/user");
    let (svc, timer) = (
        dir.join("katniss-heal.service"),
        dir.join("katniss-heal.timer"),
    );
    if !yes {
        let v = json!({"would_write": [svc, timer], "service": WATCHDOG_SERVICE, "timer": WATCHDOG_TIMER});
        crate::print(cli.json, &v, || {
            format!("Would write {} and {}:\n\n{WATCHDOG_SERVICE}\n{WATCHDOG_TIMER}\nRun again with --yes to write them and start the timer.\n", svc.display(), timer.display())
        });
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&svc, WATCHDOG_SERVICE)?;
    std::fs::write(&timer, WATCHDOG_TIMER)?;
    let ok = std::process::Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status()?
        .success()
        && std::process::Command::new("systemctl")
            .args(["--user", "enable", "--now", "katniss-heal.timer"])
            .status()?
            .success();
    crate::print(cli.json, &json!({"installed": ok}), || {
        if ok {
            "The watchdog timer is on (every two minutes). Turn it off: systemctl --user disable --now katniss-heal.timer\n".into()
        } else {
            "The units are written but systemctl failed; see `systemctl --user status katniss-heal.timer`.\n".to_string()
        }
    });
    Ok(())
}
