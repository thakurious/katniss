//! The `index` job kind (PLAN A3.4, A3.5): one permanent job that groups sessions, commits and PRs into
//! features and keeps the search index in step with them. No LLM, no network: it runs on the I/O lane every 30 s and
//! does almost nothing when nothing changed.

use std::sync::Arc;

use katniss_core::jobs::{self, Lane, Needs, NewJob};
use rusqlite::Connection;
use serde_json::json;

use crate::runner::{Handler, Outcome, RunCtx};
use crate::state::{now, Daemon};

pub const KIND: &str = "index";
pub const KEY: &str = "index:sync";
const EVERY_SECS: i64 = 30;

pub struct IndexHandler {
    pub d: Arc<Daemon>,
}

impl Handler for IndexHandler {
    fn handles(&self, kind: &str) -> bool {
        kind == KIND
    }

    fn run(&self, _job: &jobs::Job, _ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        // Its own connection: the daemon's lock stays free for the socket.
        let conn = katniss_core::db::open(&self.d.paths.db_file()).map_err(|e| e.to_string())?;
        // Features first (A3.4: branches and tickets, no LLM), so the index sees the final state.
        katniss_llm::features::assign(&conn, now()).map_err(|e| e.to_string())?;
        // Follow-ups of recent sessions are offered as suggested todos (the human says yes in Katniss).
        katniss_core::todos::suggest_from_sessions(&conn, now(), 10, 40)
            .map_err(|e| e.to_string())?;
        // Files downloaded from Slack on request are found by meaning too.
        katniss_index::sync_with(&conn, Some(&katniss_core::slackfiles::root(&self.d.paths)))
            .map_err(|e| e.to_string())?;
        Ok(Outcome::Again(now() + EVERY_SECS))
    }
}

/// Queues the permanent job (and revives it if it was done or dead). Safe on every start.
pub fn ensure(conn: &Connection, now: i64) -> rusqlite::Result<()> {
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
    fn the_job_is_queued_once_and_revived_when_dead() {
        let conn = katniss_core::db::open_in_memory().unwrap();
        ensure(&conn, 1).unwrap();
        ensure(&conn, 2).unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM jobs WHERE key=?1", [KEY], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 1);
        conn.execute("UPDATE jobs SET state='dead'", []).unwrap();
        ensure(&conn, 3).unwrap();
        let (state, lane): (String, String) = conn
            .query_row("SELECT state, lane FROM jobs", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((state.as_str(), lane.as_str()), ("queued", "io"));
    }
}
