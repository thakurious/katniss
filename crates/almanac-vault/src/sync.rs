//! Writes every note the database implies into the vault (A4.1/A4.2): home, bases, projects, features,
//! sessions, PRs and the project canvases. Idempotent: a second run with unchanged data writes nothing.
//! What needs the human (an edited region, a sync-conflict copy) becomes an Inbox item instead of an
//! overwrite.

use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{params, Connection};

use crate::canvas::{self, FeatureNode};
use crate::notes::{self, Ctx};
use crate::{bases, Error, Note, Outcome, Vault};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Stats {
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub user_edited: usize,
    pub conflicts: usize,
    pub canvases: usize,
    /// Notes that could not be written (a broken marker, a read-only folder), with the reason.
    pub errors: Vec<String>,
}

fn inbox(
    conn: &Connection,
    kind: &str,
    key: &str,
    title: &str,
    body: &str,
    actions: &str,
    now: i64,
) {
    let r = conn.execute(
        "INSERT INTO inbox(kind, key, title, body, actions, state, created_at) VALUES(?1, ?2, ?3, ?4, ?5, 'open', ?6)
         ON CONFLICT(key) DO NOTHING",
        params![kind, key, title, body, actions, now],
    );
    if let Err(e) = r {
        eprintln!("almanac-vault: inbox insert failed: {e}");
    }
}

fn put(vault: &Vault, conn: &Connection, note: &Note, now: i64, stats: &mut Stats) {
    match vault.write(conn, note, now) {
        Ok(Outcome::Created) => stats.created += 1,
        Ok(Outcome::Updated) => stats.updated += 1,
        Ok(Outcome::Unchanged) => stats.unchanged += 1,
        Ok(Outcome::UserEdited(regions)) => {
            stats.user_edited += 1;
            for r in regions {
                inbox(
                    conn,
                    "vault_edit",
                    &format!("vault_edit:{}:{r}", note.id),
                    &format!("You edited the generated part of “{}”", note.title),
                    &format!("{}\u{1}{r}", note.id),
                    "[\"keep\",\"regenerate\"]",
                    now,
                );
            }
        }
        Ok(Outcome::SyncConflict(copy)) => {
            stats.conflicts += 1;
            inbox(
                conn,
                "vault_conflict",
                &format!("vault_conflict:{}", note.id),
                &format!("A sync conflict copy sits next to “{}”", note.title),
                &copy.to_string_lossy(),
                "[\"dismiss\"]",
                now,
            );
        }
        Err(e) => stats.errors.push(format!("{}: {e}", note.title)),
    }
}

/// Writes the whole vault. `stop` is checked between notes so a suspend isn't held up.
pub fn run(c: &Ctx<'_>, vault: &Vault, now: i64, stop: &AtomicBool) -> Result<Stats, Error> {
    let mut stats = Stats::default();
    let conn = c.conn;
    if let Err(e) = bases::write(&vault.root, c.root) {
        stats.errors.push(format!("bases: {e}"));
    }
    put(vault, conn, &notes::home(c, now)?, now, &mut stats);

    let projects: Vec<(i64, String)> = {
        let mut q = conn.prepare(
            "SELECT id, name FROM projects WHERE excluded=0 AND (
               EXISTS (SELECT 1 FROM sessions s WHERE s.project_id=projects.id AND s.summary IS NOT NULL)
               OR EXISTS (SELECT 1 FROM prs r WHERE r.project_id=projects.id)
               OR (SELECT count(*) FROM events e WHERE e.project_id=projects.id AND e.kind='commit') >= 3)
             ORDER BY id",
        )?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    for (id, _) in &projects {
        if stop.load(Ordering::Relaxed) {
            return Ok(stats);
        }
        if let Some(n) = notes::project(c, *id, now)? {
            put(vault, conn, &n, now, &mut stats);
        }
    }

    // A feature gets a note once there is something to read: a session summary, a PR, or three commits.
    let features: Vec<i64> = {
        let mut q = conn.prepare(
            "SELECT f.id FROM features f JOIN projects p ON p.id=f.project_id WHERE p.excluded=0 AND (
               EXISTS (SELECT 1 FROM sessions s WHERE s.feature_id=f.id AND s.summary IS NOT NULL)
               OR EXISTS (SELECT 1 FROM events e WHERE e.feature_id=f.id AND e.kind IN ('pr_open','pr_merge'))
               OR (SELECT count(*) FROM events e WHERE e.feature_id=f.id AND e.kind='commit') >= 3)
             ORDER BY f.id",
        )?;
        let rows = q.query_map([], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for id in &features {
        if stop.load(Ordering::Relaxed) {
            return Ok(stats);
        }
        if let Some(n) = notes::feature(c, *id)? {
            put(vault, conn, &n, now, &mut stats);
        }
    }

    let sessions: Vec<String> = {
        let mut q = conn.prepare(
            "SELECT s.id FROM sessions s JOIN projects p ON p.id=s.project_id
             WHERE p.excluded=0 AND s.summary IS NOT NULL AND s.settled=1 ORDER BY s.id",
        )?;
        let rows = q.query_map([], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for id in &sessions {
        if stop.load(Ordering::Relaxed) {
            return Ok(stats);
        }
        if let Some(n) = notes::session(c, id)? {
            put(vault, conn, &n, now, &mut stats);
        }
    }

    let prs: Vec<String> = {
        let mut q = conn.prepare(
            "SELECT r.id FROM prs r JOIN projects p ON p.id=r.project_id WHERE p.excluded=0 ORDER BY r.id",
        )?;
        let rows = q.query_map([], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for id in &prs {
        if stop.load(Ordering::Relaxed) {
            return Ok(stats);
        }
        if let Some(n) = notes::pr(c, id)? {
            put(vault, conn, &n, now, &mut stats);
        }
    }

    let meetings: Vec<String> = {
        let mut q = conn.prepare(
            "SELECT id FROM meetings WHERE state='done' AND notes IS NOT NULL ORDER BY started_at",
        )?;
        let rows = q.query_map([], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for id in &meetings {
        if stop.load(Ordering::Relaxed) {
            return Ok(stats);
        }
        if let Some(n) = crate::meeting::note(c, conn, id)? {
            put(vault, conn, &n, now, &mut stats);
        }
    }

    // The mind maps last, so their file nodes point at notes that exist.
    for (id, name) in &projects {
        let mut q = conn.prepare(
            "SELECT f.id, COALESCE(f.title, f.slug), COALESCE(f.status, 'active'), v.path
             FROM features f JOIN vault_files v ON v.almanac_id = 'feature:' || f.id
             WHERE f.project_id=?1 ORDER BY f.last_ts DESC LIMIT 60",
        )?;
        let nodes: Vec<FeatureNode> = q
            .query_map([id], |r| {
                Ok(FeatureNode {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    status: r.get(2)?,
                    file: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        if nodes.is_empty() {
            continue;
        }
        match canvas::write(conn, &vault.root, c.root, *id, name, &nodes) {
            Ok(true) => stats.canvases += 1,
            Ok(false) => {}
            Err(e) => stats.errors.push(format!("canvas {name}: {e}")),
        }
    }
    Ok(stats)
}
