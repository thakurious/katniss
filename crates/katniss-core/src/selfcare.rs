//! Self-care glue (`docs/SELF-CARE.md`, D65): where this machine's store and layout are, how the database is copied,
//! and what `heal_status` says. The protocol itself is `katniss-safe`; the daemon and the `katniss` CLI both use this.

use std::path::{Path, PathBuf};

use katniss_safe::change::Change;
use katniss_safe::layout::Layout;
use katniss_safe::snapshot::{self, Manifest};
use katniss_safe::store::Store;
use serde_json::{json, Value};

use crate::paths::Paths;

/// The checkout the QML is live from: `$KATNISS_REPO`, else `~/Projects/katniss` when it has a `ui/qml`.
pub fn repo_dir(paths: &Paths) -> Option<PathBuf> {
    let env = std::env::var_os("KATNISS_REPO").map(PathBuf::from);
    let usual = paths.home.join("Projects/katniss");
    env.into_iter()
        .chain([usual])
        .find(|r| r.join("ui/qml").is_dir())
}

pub fn layout(paths: &Paths) -> Layout {
    let mut l = Layout::standard(&paths.home, repo_dir(paths).as_deref());
    // XDG overrides move these; the defaults above are for the usual home.
    l.config_dir = paths.config_dir.clone();
    l.db_file = paths.db_file();
    l.safe_dir = paths.data_dir.join("safe");
    l
}

pub fn store(paths: &Paths) -> Store {
    Store::new(paths.data_dir.join("safe"))
}

/// A consistent copy of the database to `to`, by SQLite itself (`VACUUM INTO`), never a copy of the live file.
pub fn db_copy(paths: &Paths) -> impl Fn(&Path) -> katniss_safe::Result<()> + '_ {
    move |to| {
        let _ = std::fs::remove_file(to);
        let conn = rusqlite::Connection::open_with_flags(
            paths.db_file(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(|e| katniss_safe::Error::Io(format!("the database: {e}")))?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(10));
        conn.execute("VACUUM INTO ?1", [to.to_string_lossy().as_ref()])
            .map(|_| ())
            .map_err(|e| katniss_safe::Error::Io(format!("copying the database: {e}")))
    }
}

/// The source commit the checkout is at, if it is a git checkout.
pub fn source_commit(paths: &Paths) -> Option<String> {
    let repo = repo_dir(paths)?;
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// "3 min ago", "2 h ago", "yesterday", "5 days ago".
pub fn ago(at: i64, now: i64) -> String {
    let s = (now - at).max(0);
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", s / 86_400),
    }
}

pub fn snapshot_json(m: &Manifest, now: i64, last_good: Option<&str>) -> Value {
    json!({
        "id": m.id, "label": m.label, "why": m.why, "who": m.who, "at": m.created_at,
        "when": ago(m.created_at, now), "files": m.files.len(), "bytes": m.bytes(),
        "with_data": m.with_data, "last_good": last_good == Some(m.id.as_str()),
        "parts": m.parts().iter().map(|p| p.word()).collect::<Vec<_>>(),
    })
}

/// Trusted, not yet in main, and still mergeable (a change whose worktree was removed can't be merged from here).
fn waiting_to_land(c: &Change) -> bool {
    c.state == katniss_safe::change::State::Confirmed
        && c.landed.is_none()
        && c.worktree.as_deref().is_some_and(|w| Path::new(w).is_dir())
}

pub fn change_json(c: &Change, now: i64) -> Value {
    use katniss_safe::change::State;
    // What the record says is not always what runs: say when another install replaced the files of a change that is
    // still being watched (a trusted one is later replaced by newer changes, which is normal).
    let replaced = c.state == State::OnProbation && !c.in_place();
    let words = if replaced {
        State::Superseded.word()
    } else if waiting_to_land(c) {
        "applied and good, not yet merged into main"
    } else {
        c.state.word()
    };
    json!({
        "id": c.id, "goal": c.goal, "state": c.state, "state_words": words,
        "landed": c.landed, "replaced": replaced,
        "when": ago(c.updated_at, now), "snapshot": c.snapshot, "thread": c.thread, "branch": c.branch,
        "steps": c.gate.iter().map(|g| json!({"name": g.name, "ok": g.ok})).collect::<Vec<_>>(),
        "failed": c.gate.iter().find(|g| !g.ok).map(|g| json!({"name": g.name, "output": g.output})),
        "staged": c.staged.iter().map(|f| f.target.to_string_lossy()).collect::<Vec<_>>(),
        "notices": c.notices, "diffstat": c.diffstat,
        "can_apply": c.can_apply().is_ok(),
    })
}

/// `heal_status`: the snapshots, which is last-good and how the machine differs from it, the changes and what is happening.
pub fn overview(paths: &Paths, now: i64) -> Value {
    let store = store(paths);
    let layout = layout(paths);
    let last_good = store.last_good();
    let snaps = snapshot::list(&store);
    let drift = last_good
        .as_deref()
        .and_then(|id| snapshot::load(&store, id).ok())
        .and_then(|m| snapshot::drift(&layout, &m).ok().map(|d| (m.id, d)));
    let changes = Change::list(&store);
    let busy = katniss_safe::apply::Lock::held(&store, now);
    let on_probation = changes.iter().find(|c| {
        (c.state == katniss_safe::change::State::OnProbation && c.in_place())
            || c.state == katniss_safe::change::State::Applying
    });
    let unmerged = changes
        .iter()
        .filter(|c| {
            c.state == katniss_safe::change::State::Confirmed
                && c.landed.is_none()
                && c.worktree.is_some()
        })
        .count();
    let said = match (snaps.len(), &drift, on_probation) {
        (_, _, Some(c)) => format!("The change \u{201c}{}\u{201d} is {}.", c.goal, c.state.word()),
        _ if unmerged > 0 => format!(
            "{unmerged} applied change{} not merged into main yet; I'll keep trying (katniss heal land <change> does it now).",
            if unmerged == 1 { " is" } else { "s are" }
        ),
        (0, _, _) => "I haven't backed anything up yet.".to_string(),
        (n, Some((_, d)), _) if !d.none() => format!(
            "{n} backup{}; the newest is {}. What runs now differs from the last good one in {} file{}.",
            if n == 1 { "" } else { "s" },
            ago(snaps[0].created_at, now),
            d.changed.len() + d.missing.len() + d.extra.len(),
            if d.changed.len() + d.missing.len() + d.extra.len() == 1 { "" } else { "s" },
        ),
        (n, _, _) => format!(
            "{n} backup{}; the newest is {}.",
            if n == 1 { "" } else { "s" },
            ago(snaps[0].created_at, now)
        ),
    };
    json!({
        "said": said,
        "busy": busy,
        "last_good": last_good,
        "snapshots": snaps.iter().take(20).map(|m| snapshot_json(m, now, last_good.as_deref())).collect::<Vec<_>>(),
        "drift": drift.map(|(id, d)| json!({"since": id, "changed": d.changed, "missing": d.missing, "extra": d.extra})),
        "changes": changes.iter().take(10).map(|c| change_json(c, now)).collect::<Vec<_>>(),
        "journal": store.journal_tail(8),
    })
}
