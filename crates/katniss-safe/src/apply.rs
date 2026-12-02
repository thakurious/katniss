//! The apply protocol (`docs/SELF-CARE.md` §5), the person-asked rollback, and the watchdog's single pass. Each runs in
//! the `katniss` CLI as its own process, so restarting the daemon never stops it halfway.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::json;

use crate::change::{Change, State};
use crate::gate::Runner;
use crate::host::Host;
use crate::land;
use crate::layout::{Layout, Part};
use crate::snapshot::{self, NewSnapshot, RestoreOpts};
use crate::store::{hash_file, Store};
use crate::{Error, Result};

pub type DbCopy<'a> = &'a dyn Fn(&Path) -> Result<()>;

#[derive(Debug, Clone)]
pub struct Config {
    /// How long the daemon has to answer after a start.
    pub health_within: Duration,
    /// How long a change stays on probation.
    pub probation: Duration,
    /// How often probation checks.
    pub poll: Duration,
    /// Consecutive failed checks that end probation in a rollback.
    pub fail_limit: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            health_within: Duration::from_secs(30),
            probation: Duration::from_secs(180),
            poll: Duration::from_secs(5),
            fail_limit: 3,
        }
    }
}

/// What every protocol needs: the store, the places, the machine, how to copy the database, the timings, who asked.
pub struct Ctx<'a> {
    pub store: &'a Store,
    pub layout: &'a Layout,
    pub host: &'a dyn Host,
    pub db: DbCopy<'a>,
    /// Runs `git` for landing and the stale-main check.
    pub runner: &'a dyn Runner,
    pub cfg: Config,
    pub who: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// Healthy for the whole probation: `trusted` is the snapshot of the new state, now last-good.
    Confirmed { snapshot: String, trusted: String },
    /// Something else put different files over the change while it was watched; nothing was rolled back.
    Superseded { reason: String },
    /// The new build wasn't healthy; the snapshot is back.
    RolledBack {
        snapshot: String,
        reason: String,
        data_restored: bool,
    },
    /// The new build wasn't healthy and putting the snapshot back failed too: `rollback.sh` is the way.
    RestoreFailed { snapshot: String, reason: String },
}

/// One apply or rollback at a time (and the watchdog stays out of it): a lock file that names its owner, as
/// `<unix time> pid=<pid> <what>`. A lock whose process is gone is stale at once; one without a pid (an older build wrote
/// those) or whose pid can't be told apart from a reused one is stale after two hours.
pub struct Lock {
    path: PathBuf,
}

/// What a lock file says: when it was taken, by which process (if it says), and for what.
struct Held {
    at: i64,
    pid: Option<u32>,
    what: String,
}

impl Held {
    fn parse(text: &str) -> Held {
        let mut words = text.split_whitespace();
        let at = words.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let rest: Vec<&str> = words.collect();
        let pid = rest
            .first()
            .and_then(|w| w.strip_prefix("pid="))
            .and_then(|p| p.parse().ok());
        let skip = usize::from(pid.is_some());
        Held {
            at,
            pid,
            what: rest[skip.min(rest.len())..].join(" "),
        }
    }

    /// The owner is still going: its process exists, or (no pid recorded) the lock is young.
    fn live(&self, now: i64) -> bool {
        if now - self.at >= 7200 {
            return false;
        }
        match self.pid {
            Some(pid) => Path::new(&format!("/proc/{pid}")).exists(),
            None => true,
        }
    }
}

fn holder(store: &Store, now: i64) -> Option<Held> {
    let text = std::fs::read_to_string(store.root.join("busy")).ok()?;
    Some(Held::parse(&text)).filter(|h| h.live(now))
}

impl Lock {
    pub fn take(store: &Store, now: i64, what: &str) -> Result<Lock> {
        store.open()?;
        let path = store.root.join("busy");
        if let Some(h) = holder(store, now) {
            return Err(Error::Invalid(format!(
                "another change is in progress ({})",
                h.what
            )));
        }
        store.write_atomic(
            &path,
            format!("{now} pid={} {what}", std::process::id()).as_bytes(),
            0o600,
        )?;
        Ok(Lock { path })
    }

    pub fn held(store: &Store, now: i64) -> bool {
        holder(store, now).is_some()
    }

    /// What the live holder is doing, if someone holds the lock.
    pub fn what(store: &Store, now: i64) -> Option<String> {
        holder(store, now).map(|h| h.what)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn snap(
    ctx: &Ctx<'_>,
    label: &str,
    why: &str,
    with_data: bool,
    commit: Option<String>,
) -> Result<String> {
    let m = snapshot::create(
        ctx.store,
        ctx.layout,
        &NewSnapshot {
            label,
            why,
            who: ctx.who,
            with_data,
            commit,
            db_schema: None,
            at: ctx.host.now(),
        },
        ctx.db,
    )?;
    Ok(m.id)
}

/// Puts the staged files in place: stop, swap, start, health. Returns why it failed, if it did.
fn swap_and_start(
    layout: &Layout,
    host: &dyn Host,
    change: &Change,
    cfg: &Config,
) -> std::result::Result<(), String> {
    let tmp = |t: &Path| PathBuf::from(format!("{}.katniss-new", t.display()));
    for f in &change.staged {
        if let Some(d) = f.target.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let mode = std::fs::metadata(&f.stage)
            .map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o7777)
            .map_err(|e| format!("{}: {e}", f.stage.display()))?;
        Store::copy_mode(&f.stage, &tmp(&f.target), mode).map_err(|e| e.to_string())?;
    }
    host.stop(&layout.units)?;
    for f in &change.staged {
        std::fs::rename(tmp(&f.target), &f.target)
            .map_err(|e| format!("{}: {e}", f.target.display()))?;
    }
    host.start(&layout.units)?;
    host.healthy(cfg.health_within)
}

/// Puts `snapshot` back, restarts and checks; if the code alone doesn't bring her back and the snapshot holds the
/// database, puts that back too (a build that migrated forward leaves a database an old binary can't open).
fn roll_back(
    store: &Store,
    layout: &Layout,
    host: &dyn Host,
    snapshot_id: &str,
    cfg: &Config,
) -> std::result::Result<bool, String> {
    let m = snapshot::load(store, snapshot_id).map_err(|e| e.to_string())?;
    let attempt = |with_data: bool| -> std::result::Result<(), String> {
        host.stop(&layout.units)?;
        snapshot::restore(
            store,
            layout,
            snapshot_id,
            &RestoreOpts {
                with_data,
                parts: vec![],
            },
        )
        .map_err(|e| e.to_string())?;
        host.start(&layout.units)?;
        host.healthy(cfg.health_within)
    };
    match attempt(false) {
        Ok(()) => Ok(false),
        Err(first) if m.with_data => attempt(true)
            .map(|()| true)
            .map_err(|second| format!("{first}; with the database back too: {second}")),
        Err(first) => Err(first),
    }
}

/// Applies a verified change: snapshot, swap, start, health, probation (docs §5). Every path ends in a final state, a
/// journal line and a notification.
pub fn apply(ctx: &Ctx<'_>, change: &mut Change) -> Result<Outcome> {
    let Ctx {
        store,
        layout,
        host,
        who,
        ..
    } = *ctx;
    let cfg = &ctx.cfg;
    change.can_apply()?;
    check_fresh(ctx.runner, change)?;
    let _lock = Lock::take(store, host.now(), &format!("applying {}", change.id))?;
    // Nothing is touched until every staged file is a place we may write and is what the gate saw.
    for f in &change.staged {
        match layout.allows(&f.target) {
            Some(p) if p == f.part && p != Part::Data => {}
            _ => return Err(Error::Forbidden(f.target.display().to_string())),
        }
        if hash_file(&f.stage)
            .map_err(|_| Error::NotVerified(format!("{} is no longer staged", f.stage.display())))?
            != f.sha256
        {
            return Err(Error::NotVerified(format!(
                "{} changed after it was checked",
                f.stage.display()
            )));
        }
    }
    let pre = snap(
        ctx,
        &format!("before-{}", change.id),
        &format!("before applying: {}", change.goal),
        true,
        change.commit.clone(),
    )?;
    change.snapshot = Some(pre.clone());
    change.advance(
        State::Applying,
        host.now(),
        &format!("snapshot {pre} taken"),
    )?;
    change.save(store)?;
    store.journal(
        host.now(),
        "apply",
        json!({"change": change.id, "snapshot": pre, "who": who}),
    );

    let fail = |change: &mut Change, reason: String| -> Result<Outcome> {
        let at = host.now();
        match roll_back(store, layout, host, &pre, cfg) {
            Ok(data_restored) => {
                change.advance(State::RolledBack, at, &reason)?;
                change.save(store)?;
                store.journal(at, "rolled_back", json!({"change": change.id, "snapshot": pre, "reason": reason, "data_restored": data_restored}));
                host.notify(
                    "Katniss rolled the update back",
                    &format!("{reason}. Everything is as it was before: {}.", change.goal),
                );
                Ok(Outcome::RolledBack {
                    snapshot: pre.clone(),
                    reason,
                    data_restored,
                })
            }
            Err(why) => {
                change.advance(State::RestoreFailed, at, &why)?;
                change.save(store)?;
                store.journal(
                    at,
                    "restore_failed",
                    json!({"change": change.id, "snapshot": pre, "reason": reason, "why": why}),
                );
                host.notify(
                    "Katniss could not roll back by itself",
                    &format!("{reason}. Run {}/rollback.sh {pre}", store.root.display()),
                );
                Ok(Outcome::RestoreFailed {
                    snapshot: pre.clone(),
                    reason: format!("{reason}; {why}"),
                })
            }
        }
    };

    if let Err(reason) = swap_and_start(layout, host, change, cfg) {
        return fail(
            change,
            format!("the new build didn't come up healthy ({reason})"),
        );
    }
    change.advance(State::OnProbation, host.now(), "started and healthy")?;
    change.probation_until = Some(host.now() + cfg.probation.as_secs() as i64);
    change.save(store)?;

    let mut waited = Duration::ZERO;
    let mut bad = 0u32;
    let mut polls = 0u32;
    while waited < cfg.probation {
        host.sleep(cfg.poll);
        waited += cfg.poll;
        polls += 1;
        // Every half minute: are the files still ours? A different install over them ends the watch honestly instead
        // of leaving it "being watched" for ever.
        if polls.is_multiple_of(6) && !change.in_place() {
            return supersede(ctx, change);
        }
        match host.healthy(cfg.poll) {
            Ok(()) => bad = 0,
            Err(why) => {
                bad += 1;
                if bad >= cfg.fail_limit {
                    return fail(
                        change,
                        format!("it stopped being healthy while being watched ({why})"),
                    );
                }
            }
        }
    }
    confirm(ctx, change, pre)
}

/// Healthy for the whole probation: trust this state, make it last-good, and merge the change into `main`.
fn confirm(ctx: &Ctx<'_>, change: &mut Change, pre: String) -> Result<Outcome> {
    let Ctx { store, host, .. } = *ctx;
    let trusted = snap(
        ctx,
        &format!("good-{}", change.id),
        &format!("trusted after {}", change.goal),
        false,
        change.commit.clone(),
    )?;
    store.set_last_good(&trusted)?;
    change.advance(
        State::Confirmed,
        host.now(),
        &format!(
            "healthy for {}s; last-good is {trusted}",
            ctx.cfg.probation.as_secs()
        ),
    )?;
    change.save(store)?;
    store.journal(
        host.now(),
        "confirmed",
        json!({"change": change.id, "trusted": trusted}),
    );
    match try_land(ctx, change) {
        Ok(true) => host.notify(
            "Katniss: the update is good and merged",
            &format!("{} (now in main).", change.goal),
        ),
        Ok(false) => host.notify("Katniss: the update is good", &change.goal),
        Err(why) => host.notify(
            "Katniss: the update is good, but not in main yet",
            &format!("{}: {why}. I'll retry on my own.", change.goal),
        ),
    }
    Ok(Outcome::Confirmed {
        snapshot: pre,
        trusted,
    })
}

/// Merges a confirmed change into `main` (local only) and records it. Ok(true) when it moved `main` now.
fn try_land(ctx: &Ctx<'_>, change: &mut Change) -> std::result::Result<bool, String> {
    let Ctx { store, host, .. } = *ctx;
    if change.landed.is_some() || change.worktree.is_none() {
        return Ok(false);
    }
    match land::land(
        ctx.runner,
        change,
        ctx.layout.ui_dirs.first().map(|p| p.as_path()),
        host.now(),
    ) {
        Ok(l) => {
            change.save(store).map_err(|e| e.to_string())?;
            store.journal(
                host.now(),
                "landed",
                json!({"change": change.id, "head": l.head, "merged_main": l.merged_main, "already": l.already}),
            );
            Ok(!l.already)
        }
        Err(e) => {
            // Said once per reason, not every two minutes.
            let why = e.to_string();
            let note = format!("not in main yet: {why}");
            if change.history.last().map(|h| h.2.as_str()) != Some(note.as_str()) {
                change.note(host.now(), &note);
                let _ = change.save(store);
                store.journal(
                    host.now(),
                    "land_blocked",
                    json!({"change": change.id, "why": why}),
                );
            }
            Err(why)
        }
    }
}

/// The apply was checked against a `main` and a commit: if `main` has moved since, installing it would take main's
/// newer work off the machine, and if the branch has moved, the staged files aren't what would be merged.
pub fn check_fresh(runner: &dyn Runner, change: &Change) -> Result<()> {
    let (Some(wt), Some(commit)) = (change.worktree.as_deref(), change.commit.as_deref()) else {
        return Ok(());
    };
    let wt = Path::new(wt);
    if !wt.is_dir() {
        return Ok(());
    }
    let (ok, head) = runner.run(wt, &[], &["git", "rev-parse", "HEAD"]);
    if ok && head.trim() != commit {
        return Err(Error::NotVerified(
            "its branch has new commits since the checks".into(),
        ));
    }
    if land::main_moved(runner, wt, commit) {
        return Err(Error::NotVerified(
            "main has moved on since the checks, and installing this would drop that newer work"
                .into(),
        ));
    }
    Ok(())
}

/// The change's files are no longer what is installed: another install replaced them. Nothing to roll back (that would
/// undo the other install too); the change ends as superseded and the person is told what to do.
fn supersede(ctx: &Ctx<'_>, change: &mut Change) -> Result<Outcome> {
    let Ctx { store, host, .. } = *ctx;
    let reason = "another install put different files over it before it was trusted".to_string();
    change.advance(State::Superseded, host.now(), &reason)?;
    change.save(store)?;
    store.journal(
        host.now(),
        "superseded",
        json!({"change": change.id, "why": reason}),
    );
    host.notify(
        "Katniss: your update was replaced by another install",
        &format!(
            "{}. Check it again (katniss heal verify {}), which brings today's main in, then apply.",
            change.goal, change.id
        ),
    );
    Ok(Outcome::Superseded { reason })
}

/// A change stuck in "applying" because its process died (killed, the machine went down): nothing is running it, so the
/// protocol can never finish it. Marks it abandoned and says how many staged files had already been swapped in; the
/// snapshot it took first is still there for `katniss heal restore`. Refuses while the apply's process is alive.
pub fn recover(store: &Store, now: i64, change: &mut Change) -> Result<usize> {
    if change.state != State::Applying {
        return Err(Error::Invalid(format!(
            "this change is {}, not stuck applying",
            change.state.word()
        )));
    }
    if let Some(what) = Lock::what(store, now) {
        if what.contains(&change.id) {
            return Err(Error::Invalid(format!("it is still running ({what})")));
        }
    }
    let swapped = change
        .staged
        .iter()
        .filter(|f| hash_file(&f.target).is_ok_and(|h| h == f.sha256))
        .count();
    change.interrupt(
        now,
        &format!(
            "the apply stopped before it finished; {swapped} of {} files were already in place{}",
            change.staged.len(),
            change
                .snapshot
                .as_deref()
                .map_or(String::new(), |s| format!("; backup {s}"))
        ),
    )?;
    change.save(store)?;
    // The dead apply's lock, if it is still there and names this change.
    let busy = store.root.join("busy");
    if std::fs::read_to_string(&busy).is_ok_and(|t| t.contains(&change.id)) {
        let _ = std::fs::remove_file(&busy);
    }
    store.journal(
        now,
        "apply_interrupted",
        json!({"change": change.id, "swapped": swapped}),
    );
    Ok(swapped)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RolledBack {
    pub restored: String,
    /// What was there before, kept so a rollback can be rolled back.
    pub undo_snapshot: String,
    pub written: usize,
    pub removed: usize,
    pub data_restored: bool,
    /// The restore didn't come up healthy, so what was there before was put back.
    pub undone: bool,
}

/// The person asked to go back to `id`. Takes a snapshot of what is there (so this too can be undone), stops, restores,
/// starts, checks; if she doesn't come up, puts the snapshot of "now" back and says so.
pub fn rollback(ctx: &Ctx<'_>, id: &str, with_data: bool) -> Result<RolledBack> {
    let Ctx {
        store,
        layout,
        host,
        who,
        ..
    } = *ctx;
    let cfg = &ctx.cfg;
    let target = snapshot::load(store, id)?;
    snapshot::verify(store, &target)?;
    let _lock = Lock::take(store, host.now(), &format!("rolling back to {id}"))?;
    let undo = snap(
        ctx,
        &format!("before-rollback-to-{id}"),
        &format!("before going back to {id}"),
        with_data,
        None,
    )?;
    store.journal(
        host.now(),
        "rollback",
        json!({"to": id, "undo": undo, "with_data": with_data, "who": who}),
    );
    host.stop(&layout.units).map_err(Error::Io)?;
    let restored = snapshot::restore(
        store,
        layout,
        id,
        &RestoreOpts {
            with_data,
            parts: vec![],
        },
    );
    let restored = match restored {
        Ok(r) => r,
        Err(e) => {
            let _ = host.start(&layout.units);
            return Err(e);
        }
    };
    let up = host
        .start(&layout.units)
        .and_then(|()| host.healthy(cfg.health_within));
    let mut undone = false;
    if let Err(why) = up {
        // The old state didn't come up: put "now" back, as it was a minute ago.
        host.stop(&layout.units).map_err(Error::Io)?;
        snapshot::restore(
            store,
            layout,
            &undo,
            &RestoreOpts {
                with_data,
                parts: vec![],
            },
        )?;
        host.start(&layout.units).map_err(Error::Io)?;
        undone = true;
        store.journal(host.now(), "rollback_undone", json!({"to": id, "why": why}));
        host.notify(
            "Katniss: that rollback didn't take",
            &format!("{id} wouldn't start ({why}); everything is as it was."),
        );
    }
    Ok(RolledBack {
        restored: id.to_string(),
        undo_snapshot: undo,
        written: restored.written.len(),
        removed: restored.removed.len(),
        data_restored: with_data && !undone,
        undone,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "watch", rename_all = "snake_case")]
pub enum Watch {
    Healthy,
    /// An apply or rollback is running; the watchdog stays out of it.
    Busy,
    /// The watchdog finished what a dead process had left: probations ended, changes merged into main.
    Settled {
        changes: Vec<String>,
    },
    /// Not healthy yet; this many passes in a row.
    Waiting {
        failures: u32,
    },
    /// Down, and what is on disk is last-good: only restarted.
    Restarted,
    /// Down, and what is on disk differs from last-good: last-good is back.
    Restored {
        snapshot: String,
        changed: Vec<String>,
    },
    RestoreFailed {
        snapshot: String,
        reason: String,
    },
    /// Down, and there is no last-good to go back to.
    NothingToRestore,
}

const WATCH_AFTER: u32 = 3;

/// What the watch of a change leaves undone when its process dies (a reboot, the machine sleeping, a kill): the
/// probation is finished from the record (`probation_until`), a change whose files were replaced is ended as such, and a
/// confirmed change that couldn't be merged into main is tried again. Says what it did, one line per change.
fn settle(ctx: &Ctx<'_>) -> Vec<String> {
    let Ctx { store, host, .. } = *ctx;
    let now = host.now();
    let mut done = Vec::new();
    for mut c in Change::list(store) {
        match c.state {
            State::OnProbation => {
                if !c.in_place() {
                    if supersede(ctx, &mut c).is_ok() {
                        done.push(format!("{}: replaced by another install", c.id));
                    }
                    continue;
                }
                let until = c
                    .probation_until
                    .unwrap_or(c.updated_at + ctx.cfg.probation.as_secs() as i64);
                if now < until || host.healthy(ctx.cfg.health_within).is_err() {
                    continue;
                }
                let Ok(_lock) = Lock::take(store, now, &format!("the watchdog finishing {}", c.id))
                else {
                    continue;
                };
                let pre = c.snapshot.clone().unwrap_or_default();
                if confirm(ctx, &mut c, pre).is_ok() {
                    done.push(format!("{}: trusted after its watch", c.id));
                }
            }
            State::Confirmed if c.landed.is_none() && now - c.updated_at < 7 * 86_400 => {
                if try_land(ctx, &mut c) == Ok(true) {
                    host.notify(
                        "Katniss: the update is merged into main",
                        &format!("{} is now in main.", c.goal),
                    );
                    done.push(format!("{}: merged into main", c.id));
                }
            }
            State::Superseded if c.landed.is_none() && now - c.updated_at < 7 * 86_400 => {
                // Only the bookkeeping: if the person merged its branch themselves, say so; never merge it from here.
                if let (Some(wt), Some(commit)) = (c.worktree.as_deref(), c.commit.as_deref()) {
                    if Path::new(wt).is_dir()
                        && land::is_ancestor(ctx.runner, Path::new(wt), commit, land::MAIN)
                    {
                        let _ = try_land(ctx, &mut c);
                    }
                }
            }
            _ => {}
        }
    }
    done
}

/// One pass of the watchdog (from a timer every two minutes): idempotent, and the only thing that restores unasked.
pub fn watch(ctx: &Ctx<'_>) -> Result<Watch> {
    let Ctx {
        store,
        layout,
        host,
        ..
    } = *ctx;
    let cfg = &ctx.cfg;
    if Lock::held(store, host.now()) {
        return Ok(Watch::Busy);
    }
    let settled = settle(ctx);
    if !settled.is_empty() {
        return Ok(Watch::Settled { changes: settled });
    }
    let state = store.root.join("watch.json");
    let fails: u32 = std::fs::read_to_string(&state)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["failures"].as_u64())
        .map_or(0, |n| n as u32);
    let save = |n: u32| {
        let _ = store.write_atomic(&state, json!({"failures": n}).to_string().as_bytes(), 0o600);
    };
    if host.healthy(Duration::from_secs(5)).is_ok() {
        save(0);
        return Ok(Watch::Healthy);
    }
    if fails + 1 < WATCH_AFTER {
        save(fails + 1);
        return Ok(Watch::Waiting {
            failures: fails + 1,
        });
    }
    save(0);
    let Some(good) = store.last_good() else {
        host.notify(
            "Katniss is down",
            "and there is no snapshot to go back to; `katniss doctor` says why.",
        );
        return Ok(Watch::NothingToRestore);
    };
    let m = snapshot::load(store, &good)?;
    let drift = snapshot::drift(layout, &m)?;
    if drift.none() {
        host.start(&layout.units).map_err(Error::Io)?;
        let _ = host.healthy(cfg.health_within);
        store.journal(host.now(), "watch_restart", json!({}));
        host.notify(
            "Katniss was down and is back",
            "restarted; nothing had changed on disk.",
        );
        return Ok(Watch::Restarted);
    }
    let _lock = Lock::take(store, host.now(), "the watchdog restoring last-good")?;
    let mut changed = drift.changed.clone();
    changed.extend(drift.missing.clone());
    changed.extend(drift.extra.clone());
    store.journal(
        host.now(),
        "watch_restore",
        json!({"snapshot": good, "changed": changed}),
    );
    match roll_back(store, layout, host, &good, cfg) {
        Ok(_) => {
            host.notify(
                "Katniss was down; the last good version is back",
                &format!("{} file(s) had changed. Snapshot {good}.", changed.len()),
            );
            Ok(Watch::Restored {
                snapshot: good,
                changed,
            })
        }
        Err(reason) => {
            host.notify(
                "Katniss is down and could not restore itself",
                &format!("Run {}/rollback.sh {good}", store.root.display()),
            );
            Ok(Watch::RestoreFailed {
                snapshot: good,
                reason,
            })
        }
    }
}
