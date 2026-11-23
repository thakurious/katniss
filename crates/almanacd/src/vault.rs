//! The `vault` job kind (PLAN A4): one permanent job that writes the notes the database implies into
//! the Obsidian vault (`almanac-vault`). It exists only when `vault.enabled` is on and runs on the I/O
//! lane every two minutes; with nothing changed it reads the files and writes none.

use std::sync::Arc;

use almanac_core::jobs::{self, Lane, Needs, NewJob};
use almanac_vault::notes::Ctx;
use rusqlite::Connection;
use serde_json::json;

use crate::runner::{Handler, Outcome, RunCtx};
use crate::state::{now, Daemon};

pub const KIND: &str = "vault";
pub const KEY: &str = "vault:sync";
const EVERY_SECS: i64 = 120;

pub struct VaultHandler {
    pub d: Arc<Daemon>,
}

impl Handler for VaultHandler {
    fn handles(&self, kind: &str) -> bool {
        kind == KIND
    }

    fn run(&self, _job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        let cfg = &self.d.config.vault;
        if !cfg.enabled {
            return Ok(Outcome::Done);
        }
        let vault = almanac_vault::Vault::new(self.d.paths.expand(&cfg.path));
        if !vault.available() {
            // The vault folder isn't there (not mounted, renamed): try again later, writing nothing.
            return Ok(Outcome::Again(now() + 10 * EVERY_SECS));
        }
        let conn = almanac_core::db::open(&self.d.paths.db_file()).map_err(|e| e.to_string())?;
        let c = Ctx {
            conn: &conn,
            clock: &self.d.clock,
            root: &cfg.root,
            daybook_dir: &cfg.daybook_dir,
        };
        let stats =
            almanac_vault::sync::run(&c, &vault, now(), ctx.stop).map_err(|e| e.to_string())?;
        for e in stats.errors.iter().take(5) {
            eprintln!("almanacd: vault: {e}");
        }
        if ctx.stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(Outcome::Interrupted);
        }
        Ok(Outcome::Again(now() + EVERY_SECS))
    }
}

/// Queues the permanent job when the vault is enabled; parks it when it isn't. Safe on every start.
pub fn ensure(
    conn: &Connection,
    config: &almanac_core::config::Config,
    now: i64,
) -> rusqlite::Result<()> {
    if !config.vault.enabled {
        conn.execute(
            "UPDATE jobs SET state='cancelled', updated_at=?2 WHERE key=?1 AND state='queued'",
            rusqlite::params![KEY, now],
        )?;
        return Ok(());
    }
    jobs::enqueue(
        conn,
        &NewJob {
            kind: KIND.into(),
            key: KEY.into(),
            payload: json!({}),
            lane: Lane::Io,
            priority: 0,
            needs: Needs::default(),
            run_at: now,
        },
        now,
    )?;
    conn.execute(
        "UPDATE jobs SET state='queued', attempts=0, next_at=?2, error=NULL, updated_at=?2
         WHERE key=?1 AND state IN ('done','cancelled','dead')",
        rusqlite::params![KEY, now],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_only_when_enabled_and_revived_when_dead() {
        let conn = almanac_core::db::open_in_memory().unwrap();
        let mut cfg = almanac_core::config::Config::default();
        cfg.vault.enabled = false;
        ensure(&conn, &cfg, 1).unwrap();
        let n = |c: &Connection| -> i64 {
            c.query_row("SELECT count(*) FROM jobs WHERE key=?1", [KEY], |r| {
                r.get(0)
            })
            .unwrap()
        };
        assert_eq!(n(&conn), 0);
        cfg.vault.enabled = true;
        ensure(&conn, &cfg, 2).unwrap();
        ensure(&conn, &cfg, 3).unwrap();
        assert_eq!(n(&conn), 1);
        conn.execute("UPDATE jobs SET state='dead'", []).unwrap();
        ensure(&conn, &cfg, 4).unwrap();
        let state: String = conn
            .query_row("SELECT state FROM jobs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(state, "queued");
        cfg.vault.enabled = false;
        ensure(&conn, &cfg, 5).unwrap();
        let state: String = conn
            .query_row("SELECT state FROM jobs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(state, "cancelled");
    }
}
