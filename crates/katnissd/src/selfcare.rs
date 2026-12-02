//! Self-care ops (PLAN A31, `docs/SELF-CARE.md`, D65): what she can read about her own backups and changes, back up,
//! repair, and (behind a preview the person confirms) restart, roll back, build and apply. The protocol runs in the
//! `katniss` CLI as its own process (`katniss heal …`): this module only previews, records and starts it, because the
//! daemon is among the things the protocol restarts.

use std::process::{Command, Stdio};

use katniss_core::integrations as integ;
use katniss_core::proto::Code;
use katniss_core::redact::redact;
use katniss_core::selfcare as core;
use katniss_safe::change::{self, Change, State};
use katniss_safe::snapshot::{self, Manifest, NewSnapshot};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::{now, Daemon};
use crate::t3_ops::{bad, failed, propose_as, str_of};

fn io(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Io, e.to_string())
}

fn safe_err(e: katniss_safe::Error) -> (Code, String) {
    let code = match &e {
        katniss_safe::Error::SnapshotMissing(_) | katniss_safe::Error::Invalid(_) => {
            Code::BadRequest
        }
        _ => Code::Io,
    };
    // The closed set of words (docs §7) leads, so the model can say which kind of failure it was.
    (code, format!("{}: {e}", e.code()))
}

fn cli_bin() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("katniss")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| "katniss".into())
}

#[cfg(test)]
thread_local! {
    pub(crate) static SPAWNED: std::cell::RefCell<Option<Vec<Vec<String>>>> = const { std::cell::RefCell::new(None) };
}

/// Starts `katniss heal …` (or another command) detached from the daemon: it must outlive the restart it causes.
fn detached(d: &Daemon, program: Option<&str>, args: &[&str], log: &str) -> Result<(), String> {
    #[cfg(test)]
    {
        let recorded = SPAWNED.with(|s| {
            s.borrow_mut().as_mut().map(|v| {
                v.push(
                    program
                        .into_iter()
                        .chain(args.iter().copied())
                        .map(String::from)
                        .collect(),
                );
            })
        });
        if recorded.is_some() {
            return Ok(());
        }
    }
    let dir = d.paths.data_dir.join("safe");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{log}.log")))
        .map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let bin = cli_bin();
    // Its own scope, not just its own session: `setsid` leaves the process in this daemon's service, and systemd kills
    // everything in the service when it is stopped, so an apply (which stops the daemon) killed itself half way.
    let mut c = Command::new("setsid");
    c.arg("-f").args([
        "systemd-run",
        "--user",
        "--scope",
        "--quiet",
        &format!("--unit=katniss-{log}-{}", unit_suffix()),
        "--",
    ]);
    match program {
        Some(p) => c.arg(p).args(args),
        None => c.arg(&bin).args(args),
    };
    c.stdin(Stdio::null()).stdout(out).stderr(err);
    c.spawn().map(|_| ()).map_err(|e| format!("setsid: {e}"))
}

/// A name that two starts in the same second don't share.
fn unit_suffix() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{t:x}")
}

/// What the apply or rollback that holds the lock is doing, when its process is alive.
fn busy_with(d: &Daemon) -> Option<String> {
    katniss_safe::apply::Lock::what(&store(d), now())
}

fn store(d: &Daemon) -> katniss_safe::store::Store {
    core::store(&d.paths)
}

/// `heal {action, …}`: one op for her self-care, by action (the tool list's budget): status, diagnose, backup, rollback,
/// restart, build, check, drop, apply. Each action's class is the registry's, and the daemon's gate holds.
pub fn op(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let on = katniss_core::settings::load(&d.paths)
        .map_or(d.config.assistant.self_care, |c| c.assistant.self_care);
    if !on {
        return Err((
            Code::NotReady,
            "self-care is off: the person turns it on in Settings (assistant.self_care)".into(),
        ));
    }
    match str_of(p, "action").ok_or_else(|| bad("\"action\" is status, diagnose, backup, rollback, restart, build, check, drop or apply"))? {
        "status" => status(d, p),
        "diagnose" => diagnose(d, p),
        "backup" => snapshot(d, p),
        "rollback" => rollback(d, p),
        "restart" => restart_self(d, p),
        "build" => change_start(d, p),
        "check" => change_verify(d, p),
        "drop" => change_abandon(d, p),
        "apply" => apply(d, p),
        other => Err(bad(format!("{other:?} isn't a heal action: status, diagnose, backup, rollback, restart, build, check, drop or apply"))),
    }
}

// ---- reads -------------------------------------------------------------------------------------------------------

/// `heal_status {}`: her backups (newest first, which is last good), how what runs differs from last good, the changes
/// she has made or is making, and what the last few things that happened were.
pub fn status(d: &Daemon, _p: &Map<String, Value>) -> OpResult {
    Ok(core::overview(&d.paths, now()))
}

fn active(unit: &str) -> String {
    Command::new("systemctl")
        .args(["--user", "is-active", unit])
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "unknown".into())
}

/// `heal_diagnose {}`: is each of her parts running, how much disk is left, the warnings her daemon logged lately, and
/// whether an update is being watched. Read-only.
pub fn diagnose(d: &Daemon, _p: &Map<String, Value>) -> OpResult {
    let layout = core::layout(&d.paths);
    let units: Vec<Value> = layout
        .units
        .iter()
        .chain(["katniss-heal.timer".to_string()].iter())
        .map(|u| json!({"unit": u, "state": active(u)}))
        .collect();
    let free = Command::new("df")
        .args(["--output=avail", "-B1"])
        .arg(&d.paths.home)
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .nth(1)
                .and_then(|l| l.trim().parse::<u64>().ok())
        });
    let log = Command::new("journalctl")
        .args([
            "--user",
            "-u",
            "katnissd",
            "-p",
            "warning",
            "-n",
            "15",
            "--no-pager",
            "-o",
            "cat",
        ])
        .stderr(Stdio::null())
        .output()
        .map(|o| redact(&String::from_utf8_lossy(&o.stdout)).text)
        .unwrap_or_default();
    let o = core::overview(&d.paths, now());
    let down: Vec<&str> = units
        .iter()
        .filter(|u| u["unit"] != "katniss-heal.timer" && u["state"] != "active")
        .filter_map(|u| u["unit"].as_str())
        .collect();
    let said = if down.is_empty() {
        format!(
            "Everything of mine is running{}.",
            free.map_or(String::new(), |f| format!(
                ", and there's {} GB of disk free",
                f / 1_000_000_000
            ))
        )
    } else {
        format!("{} isn't running.", down.join(" and "))
    };
    Ok(
        json!({"said": said, "units": units, "disk_free_bytes": free, "warnings": log.lines().collect::<Vec<_>>(),
              "last_good": o["last_good"], "busy": o["busy"], "drift": o["drift"]}),
    )
}

// ---- backups -----------------------------------------------------------------------------------------------------

/// `heal_snapshot {label?, everything?}`: back up what runs now (binaries, her units, her config, the screen's QML; with
/// `everything`, the database too). Nothing changes by it; the oldest are pruned by the rules.
pub fn snapshot(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let label = str_of(p, "label").unwrap_or("asked for");
    let everything = p
        .get("everything")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let copy = core::db_copy(&d.paths);
    let m = snapshot::create(
        &store(d),
        &core::layout(&d.paths),
        &NewSnapshot {
            label,
            why: "she was asked to back up",
            who: "assistant",
            with_data: everything,
            commit: core::source_commit(&d.paths),
            db_schema: None,
            at: now(),
        },
        &copy,
    )
    .map_err(safe_err)?;
    Ok(json!({
        "snapshot": core::snapshot_json(&m, now(), None),
        "said": format!("Backed up {} files{}. I can go back to it any time.", m.files.len(), if everything { ", the database too" } else { "" }),
    }))
}

fn choice(snaps: &[Manifest], now_: i64) -> Value {
    let choices: Vec<String> = snaps
        .iter()
        .map(|m| format!("{} ({}, {})", m.label, core::ago(m.created_at, now_), m.id))
        .collect();
    json!({"ambiguous": true, "choices": choices,
           "threads": snaps.iter().map(|m| json!({"snapshot": m.id, "label": m.label, "when": core::ago(m.created_at, now_)})).collect::<Vec<_>>(),
           "said": format!("Which backup? {}", choices.iter().enumerate().map(|(i, c)| format!("{}. {c}", i + 1)).collect::<Vec<_>>().join("; "))})
}

/// A backup by what was said: nothing (last good, else the newest), `last-good`, `latest`, `before the update` (the
/// one the newest change was made under), an id, or words of its label.
fn pick_snapshot(d: &Daemon, said: Option<&str>) -> Result<Manifest, Value> {
    let st = store(d);
    let all = snapshot::list(&st);
    let load = |id: &str| {
        snapshot::load(&st, id)
            .map_err(|e| json!({"found": false, "said": format!("I can't open that backup: {e}")}))
    };
    let s = said.unwrap_or("").trim().to_lowercase();
    let by_change = || {
        Change::list(&st)
            .into_iter()
            .find(|c| c.snapshot.is_some() && c.state != State::Proposed)
            .and_then(|c| c.snapshot)
    };
    match s.as_str() {
        "" | "last-good" | "last good" | "good" | "the last good one" => {
            return match st.last_good().or_else(|| all.first().map(|m| m.id.clone())) {
                Some(id) => load(&id),
                None => Err(json!({"found": false, "said": "I haven't backed anything up yet."})),
            }
        }
        "latest" | "newest" | "the newest" | "the latest" => {
            return all
                .first()
                .cloned()
                .ok_or(json!({"found": false, "said": "I haven't backed anything up yet."}))
        }
        w if w.contains("before")
            && (w.contains("update") || w.contains("change") || w.contains("apply")) =>
        {
            return match by_change() {
                Some(id) => load(&id),
                None => Err(
                    json!({"found": false, "said": "I haven't made a change yet, so there's no \u{201c}before\u{201d}."}),
                ),
            }
        }
        _ => {}
    }
    if let Some(m) = all.iter().find(|m| m.id == said.unwrap_or("").trim()) {
        return Ok(m.clone());
    }
    let hits: Vec<Manifest> = all
        .iter()
        .filter(|m| m.id.to_lowercase().contains(&s) || m.label.to_lowercase().contains(&s))
        .cloned()
        .collect();
    match hits.len() {
        0 => Err(
            json!({"found": false, "said": format!("I don't have a backup like \u{201c}{}\u{201d}.", said.unwrap_or(""))}),
        ),
        1 => Ok(hits[0].clone()),
        _ => Err(choice(&hits[..hits.len().min(4)], now())),
    }
}

/// `heal_rollback {snapshot?, with_data?}`: a preview of going back to a backup (default: last good). The restore takes a
/// backup of what is there first, so it can itself be undone; the database comes back only with `with_data`.
pub fn rollback(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let m = match pick_snapshot(d, str_of(p, "snapshot")) {
        Ok(m) => m,
        Err(reply) => return Ok(reply),
    };
    let with_data = p.get("with_data").and_then(Value::as_bool).unwrap_or(false);
    if with_data && !m.with_data {
        return Ok(
            json!({"found": false, "said": format!("That backup (\u{201c}{}\u{201d}) was taken without the database, so I can only put back the program and screen.", m.label)}),
        );
    }
    let layout = core::layout(&d.paths);
    let drift = snapshot::drift(&layout, &m).map_err(safe_err)?;
    let parts: Vec<&str> = m
        .parts()
        .iter()
        .filter(|p| **p != katniss_safe::layout::Part::Data)
        .map(|p| p.word())
        .collect();
    let preview = format!(
        "**Go back to {}** ({}, {})\n\nPuts back: {}{}.\n{}\n\nI back up what's there first, so you can undo this. I restart myself, which ends this conversation for a minute.{}",
        m.label,
        core::ago(m.created_at, now()),
        m.id,
        parts.join(", "),
        if with_data { " and the database" } else { "" },
        if drift.none() { "Nothing differs from it right now.".to_string() } else { format!("{} file(s) differ from it now.", drift.changed.len() + drift.missing.len() + drift.extra.len()) },
        if with_data { "\n\n**The database goes back too: everything recorded since is lost.**" } else { "\nThe database stays as it is." },
    );
    let mut r = propose_as(
        d,
        "self",
        "rollback",
        &format!("Go back to {}", m.label),
        &preview,
        json!({"snapshot": m.id, "with_data": with_data}),
        Some(format!("self_rollback:{}:{with_data}", m.id)),
    )?;
    r["said"] = json!(format!(
        "I'll go back to {}, from {}{}. It restarts me. Go ahead?",
        m.label,
        core::ago(m.created_at, now()),
        if with_data {
            ", and the database goes back too, so you lose what's been recorded since"
        } else {
            ""
        }
    ));
    Ok(r)
}

// ---- restarts ----------------------------------------------------------------------------------------------------

/// `heal_restart_self {}`: a preview of restarting her own daemon: it ends this conversation's turn.
pub fn restart_self(d: &Daemon, _p: &Map<String, Value>) -> OpResult {
    let mut r = propose_as(
        d,
        "self",
        "restart_self",
        "Restart myself",
        "**Restart myself**\n\nMy daemon restarts (a few seconds). This conversation's turn ends; anything running in the background is picked up again.",
        json!({}),
        Some(format!("self_restart:{}", now() / 60)),
    )?;
    r["said"] = json!("I'll restart myself; it takes a few seconds and ends this turn. Go ahead?");
    Ok(r)
}

// ---- changes -----------------------------------------------------------------------------------------------------

const PREAMBLE: &str = "You are changing Katniss's own source, for Katniss herself, in this worktree only (branch {branch}).\n\
Rules: do not touch crates/katniss-safe, docs/SELF-CARE.md, crates/katnissd/src/selfcare*, crates/katniss/src/heal*, scripts/rollback* \
or .github/ (a check refuses the whole change if you do). Do not push, merge, or edit anything outside this worktree or the \
person's own config. Follow CLAUDE.md (the design system, tests with each task, no new dependencies, no LLM calls in tests). \
Run cargo fmt, cargo clippy -D warnings and the tests, commit your work on this branch, and finish with a short summary of \
what you changed and why. Your result is checked by a gate before the person is even asked to apply it.\n\n\
What is wanted: {goal}";

fn newest_open(st: &katniss_safe::store::Store, states: &[State]) -> Option<Change> {
    Change::list(st)
        .into_iter()
        .find(|c| states.contains(&c.state))
}

fn pick_change(d: &Daemon, p: &Map<String, Value>, states: &[State]) -> Result<Change, Value> {
    let st = store(d);
    match str_of(p, "change") {
        Some(said) => {
            let all = Change::list(&st);
            let s = said.to_lowercase();
            all.iter()
                .find(|c| c.id == said)
                .or_else(|| all.iter().find(|c| c.id.to_lowercase().contains(&s) || c.goal.to_lowercase().contains(&s)))
                .cloned()
                .ok_or(json!({"found": false, "said": format!("I don't have a change like \u{201c}{said}\u{201d}.")}))
        }
        None => newest_open(&st, states)
            .ok_or(json!({"found": false, "said": "There's no change waiting for that."})),
    }
}

/// `heal_change_start {goal, project?}`: a preview of starting a coding thread that builds `goal` on its own branch
/// (`self/…`) in its own worktree off the local main, never in the person's checkout. Her change is recorded; the backup
/// is taken when the person says yes.
pub fn change_start(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = crate::t3_ops::tools(d)?;
    change_start_with(d, t.as_ref(), p)
}

pub(crate) fn change_start_with(
    d: &Daemon,
    t: &dyn crate::t3_ops::Tools,
    p: &Map<String, Value>,
) -> OpResult {
    let goal =
        str_of(p, "goal").ok_or_else(|| bad("\"goal\" (what to build or fix) is required"))?;
    let goal = redact(goal).text;
    let at = now();
    let id = change::new_id(&goal, at);
    let branch = format!(
        "self/{}",
        id.trim_start_matches("c-")
            .split_once('-')
            .map_or(id.as_str(), |x| x.1)
    );
    let st = store(d);
    let mut c = Change::new(&id, &goal, at);
    c.branch = Some(branch.clone());
    c.save(&st).map_err(safe_err)?;
    let text = PREAMBLE
        .replace("{branch}", &branch)
        .replace("{goal}", &goal);
    let mut args = Map::new();
    args.insert(
        "project".into(),
        json!(str_of(p, "project").unwrap_or("katniss")),
    );
    args.insert("text".into(), json!(text));
    args.insert(
        "title".into(),
        json!(format!(
            "Self-change: {}",
            goal.chars().take(48).collect::<String>()
        )),
    );
    args.insert("branch".into(), json!(branch));
    args.insert("base".into(), json!("main"));
    args.insert("worktree".into(), json!(true));
    if let Some(v) = p.get("conversation") {
        args.insert("conversation".into(), v.clone());
    }
    let mut r = crate::t3_ops::start_as(
        d,
        t,
        &args,
        "self",
        "change_start",
        json!({"change": id, "local_base": true}),
    )?;
    if r.get("action").is_none() {
        // The project wasn't found or the model was unclear: nothing is started, so nothing stays recorded.
        let mut gone = Change::load(&st, &id).map_err(safe_err)?;
        let _ = gone.advance(State::Abandoned, now(), "not started");
        let _ = gone.save(&st);
        return Ok(r);
    }
    r["change"] = json!(id);
    r["said"] = json!(format!(
        "I'll back myself up and start a coding thread on its own branch, {branch}, for: {}. Nothing of mine changes until it's checked and you say so. Start it?",
        goal.trim_end_matches('.')
    ));
    Ok(r)
}

/// `heal_change_verify {change?}`: run the gate on a change's worktree (format, lint, tests, a release build, QML lint;
/// the path guard first) and stage what passed. Slow: it runs in the background and tells the person when it's done;
/// `heal_status` shows the steps so far.
pub fn change_verify(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = crate::t3_ops::tools(d).ok();
    change_verify_with(d, t.as_deref(), p)
}

pub(crate) fn change_verify_with(
    d: &Daemon,
    t: Option<&dyn crate::t3_ops::Tools>,
    p: &Map<String, Value>,
) -> OpResult {
    let mut c = match pick_change(
        d,
        p,
        &[
            State::Snapshotted,
            State::Building,
            State::Built,
            State::Verified,
            State::Failed,
        ],
    ) {
        Ok(c) => c,
        Err(r) => return Ok(r),
    };
    let st = store(d);
    if c.worktree.is_none() {
        let thread = c
            .thread
            .clone()
            .ok_or_else(|| bad("the change has no coding thread yet"))?;
        let t = t.ok_or_else(|| {
            (
                Code::NotReady,
                "I can't reach the coding threads to find its worktree".to_string(),
            )
        })?;
        let r = t
            .call("t3_thread_read", json!({"threadId": thread, "limit": 1}))
            .map_err(failed)?;
        match r["thread"]["worktreePath"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            Some(w) => c.worktree = Some(w.to_string()),
            None => {
                return Ok(
                    json!({"found": false, "said": "Its thread hasn't made a worktree yet."}),
                )
            }
        }
        c.save(&st).map_err(safe_err)?;
    }
    let wt = c.worktree.clone().unwrap_or_default();
    detached(
        d,
        None,
        &["heal", "verify", &c.id, "--worktree", &wt],
        "verify",
    )
    .map_err(io)?;
    st.journal(now(), "verify_started", json!({"change": c.id}));
    Ok(json!({"started": true, "change": c.id,
              "said": "I'm checking it now: today's main merged in, then formatting, lint, the tests and a build of what changed. I'll tell you when it's done."}))
}

/// `heal_change_abandon {change?}`: drop a change that isn't applied. Its backup stays.
pub fn change_abandon(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let mut c = match pick_change(
        d,
        p,
        &[
            State::Proposed,
            State::Snapshotted,
            State::Building,
            State::Built,
            State::Verified,
        ],
    ) {
        Ok(c) => c,
        Err(r) => return Ok(r),
    };
    c.advance(State::Abandoned, now(), "dropped on request")
        .map_err(safe_err)?;
    c.save(&store(d)).map_err(safe_err)?;
    let _ = std::fs::remove_dir_all(store(d).staging_dir(&c.id));
    Ok(
        json!({"change": c.id, "said": format!("Dropped \u{201c}{}\u{201d}. Nothing of mine had changed.", c.goal)}),
    )
}

/// `heal_apply {change?}`: a preview of putting a checked change in place. Only a change whose checks all passed can be
/// offered. The protocol backs up first, restarts me, watches it for a few minutes and goes back by itself if it isn't healthy.
pub fn apply(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let c = match pick_change(
        d,
        p,
        &[
            State::Verified,
            State::Built,
            State::Building,
            State::Snapshotted,
        ],
    ) {
        Ok(c) => c,
        Err(r) => return Ok(r),
    };
    if let Some(what) = busy_with(d) {
        return Ok(json!({"found": false, "code": "busy",
                         "said": format!("I can't apply \u{201c}{}\u{201d} yet: another change is in progress ({what}).", c.goal)}));
    }
    if let Err(e) = c.can_apply() {
        return Ok(json!({"found": false, "code": "not_verified",
                         "said": format!("I can't apply \u{201c}{}\u{201d} yet: {e}. Ask me to check it first.", c.goal)}));
    }
    // Checked against an older main (or the branch grew): applying it would take newer work off the machine. Check it
    // again by myself, which brings main in, rather than leave that to be asked.
    if let Err(e) = katniss_safe::apply::check_fresh(&katniss_safe::gate::Shell, &c) {
        let wt = c.worktree.clone().unwrap_or_default();
        detached(
            d,
            None,
            &["heal", "verify", &c.id, "--worktree", &wt],
            "verify",
        )
        .map_err(io)?;
        store(d).journal(
            now(),
            "verify_started",
            json!({"change": c.id, "why": "stale"}),
        );
        return Ok(
            json!({"found": false, "code": "not_verified", "started": true,
                         "said": format!("\u{201c}{}\u{201d} was checked before the latest changes to main ({e}). I'm checking it again with them merged in; ask me to apply it when I say it's done.", c.goal)}),
        );
    }
    let files: Vec<String> = c
        .staged
        .iter()
        .map(|f| {
            format!(
                "- {} ({})",
                f.target
                    .file_name()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned()),
                f.part.word()
            )
        })
        .collect();
    let notices: String = c
        .notices
        .iter()
        .map(|n| format!("\n- **Note:** {n}"))
        .collect();
    let preview = format!(
        "**Apply: {}**\n\n{}\n\nReplaces:\n{}\n\nChecks passed: {}.{}\n\nI back up everything first (the database too), restart myself, and watch it for {} minutes; if it isn't healthy I go back by myself. Once it's trusted I merge it into main (here only, nothing is pushed). You can also say \u{201c}roll back\u{201d} for the next week.",
        c.goal,
        c.diffstat,
        files.join("\n"),
        c.gate.iter().map(|g| g.name.as_str()).collect::<Vec<_>>().join(", "),
        notices,
        katniss_safe::apply::Config::default().probation.as_secs().div_ceil(60)
    );
    let mut r = propose_as(
        d,
        "self",
        "apply",
        &format!("Apply: {}", c.goal),
        &preview,
        json!({"change": c.id}),
        Some(format!("self_apply:{}", c.id)),
    )?;
    r["said"] = json!(format!(
        "{} passed its checks and changes {} file{}. I'll back up first, restart myself, and go back if it isn't healthy. Apply it?",
        c.goal,
        c.staged.len(),
        if c.staged.len() == 1 { "" } else { "s" }
    ));
    Ok(r)
}

// ---- the person's yes -----------------------------------------------------------------------------------------------

pub fn confirmed(d: &Daemon, a: &integ::Confirmed) -> Result<Value, String> {
    let t = crate::t3_ops::tools(d).ok();
    confirmed_with(d, t.as_deref(), a)
}

pub(crate) fn confirmed_with(
    d: &Daemon,
    t: Option<&dyn crate::t3_ops::Tools>,
    a: &integ::Confirmed,
) -> Result<Value, String> {
    let pl = &a.action.payload;
    match a.action.kind.as_str() {
        "rollback" => {
            let id = pl["snapshot"].as_str().ok_or("no snapshot")?;
            let mut args = vec!["heal", "restore", id, "--who", "assistant"];
            if pl["with_data"] == json!(true) {
                args.push("--with-data");
            }
            detached(d, None, &args, "restore")?;
            Ok(json!({"said": "Going back now. I'll restart; give me a minute."}))
        }
        "restart_self" => {
            detached(
                d,
                Some("systemctl"),
                &["--user", "restart", "katnissd.service"],
                "restart",
            )?;
            Ok(json!({"said": "Restarting now."}))
        }
        "apply" => {
            let id = pl["change"].as_str().ok_or("no change")?;
            // Checked again here: the preview may be old.
            Change::load(&store(d), id)
                .map_err(|e| e.to_string())?
                .can_apply()
                .map_err(|e| format!("not_verified: {e}"))?;
            // The process would refuse and nobody would see it: say so at the yes.
            if let Some(what) = busy_with(d) {
                return Err(format!("busy: another change is in progress ({what})"));
            }
            detached(
                d,
                None,
                &["heal", "apply", id, "--who", "assistant"],
                "apply",
            )?;
            Ok(
                json!({"said": "Applying it now. I'll restart, and I'll tell you if I had to go back."}),
            )
        }
        "change_start" => {
            let id = pl["change"].as_str().ok_or("no change")?;
            let st = store(d);
            let mut c = Change::load(&st, id).map_err(|e| e.to_string())?;
            let copy = core::db_copy(&d.paths);
            let m = snapshot::create(
                &st,
                &core::layout(&d.paths),
                &NewSnapshot {
                    label: &format!("before-{id}"),
                    why: &format!("before building: {}", c.goal),
                    who: "assistant",
                    with_data: false,
                    commit: core::source_commit(&d.paths),
                    db_schema: None,
                    at: now(),
                },
                &copy,
            )
            .map_err(|e| e.to_string())?;
            c.snapshot = Some(m.id.clone());
            c.advance(State::Snapshotted, now(), &format!("backed up as {}", m.id))
                .map_err(|e| e.to_string())?;
            let t = t.ok_or("I can't reach the coding threads")?;
            let mut launch = pl["launch"].clone();
            launch["clientRequestId"] = json!(format!("katniss-action-{}", a.action.id));
            let r = t.call("t3_thread_launch", launch)?;
            let thread = r["threadId"]
                .as_str()
                .or_else(|| r["thread"]["threadId"].as_str())
                .unwrap_or("")
                .to_string();
            c.thread = Some(thread.clone()).filter(|s| !s.is_empty());
            c.save(&st).map_err(|e| e.to_string())?;
            let title = pl["title"].as_str().unwrap_or("the change");
            crate::t3::follow(
                d,
                &thread,
                title,
                pl["conversation"].as_i64(),
                a.action.id,
                r["runId"].as_str(),
            );
            Ok(json!({"change": id, "snapshot": m.id, "thread": thread,
                      "said": format!("Backed up, and started {title}. I'm following it; when it's done I'll check it before anything is applied.")}))
        }
        other => Err(format!("self has no {other} action")),
    }
}

#[cfg(test)]
mod tests;
