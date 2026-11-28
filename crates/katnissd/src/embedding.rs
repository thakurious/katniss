//! The `embed` job kind (PLAN §1.8, D10): one permanent job that gives every search chunk a vector from
//! Katniss's `embed_texts`. It runs on the I/O lane, needs Katniss's socket, and sends nothing when no
//! chunk is waiting. Without Katniss search stays keyword-only; nothing breaks.

use std::sync::Arc;
use std::time::Duration;

use katniss_core::jobs::{self, Lane, Needs, NewJob};
use katniss_index::embed::{self, EmbedError};
use katniss_panel_link::{Error, Link};
use rusqlite::Connection;
use serde_json::json;

use crate::runner::{Handler, Outcome, RunCtx};
use crate::state::{now, Daemon};

pub const KIND: &str = "embed";
pub const KEY: &str = "embed:sync";
const IDLE_SECS: i64 = 120;
/// More to do: come back soon, after at most this many batches of 64 per run.
const MORE_SECS: i64 = 5;
const BATCHES_PER_RUN: usize = 8;
/// Katniss is not running or not ready: try again in a while, quietly.
const AWAY_SECS: i64 = 120;

pub struct EmbedHandler {
    pub d: Arc<Daemon>,
}

impl Handler for EmbedHandler {
    fn handles(&self, kind: &str) -> bool {
        kind == KIND
    }

    fn run(&self, _job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        let conn = katniss_core::db::open(&self.d.paths.db_file()).map_err(|e| e.to_string())?;
        if embed::pending(&conn).map_err(|e| e.to_string())? == 0 {
            return Ok(Outcome::Again(now() + IDLE_SECS));
        }
        let mut link =
            match Link::connect(&katniss_panel_link::socket_path(), Duration::from_secs(60)) {
                Ok(l) => l,
                Err(Error::Unreachable(_)) => return Ok(Outcome::Again(now() + AWAY_SECS)),
                Err(e) => return Err(e.to_string()),
            };
        let stats = embed::sync(&conn, &mut link, BATCHES_PER_RUN, || {
            ctx.stop.load(std::sync::atomic::Ordering::Relaxed)
        });
        match stats {
            Ok(s) if ctx.stop.load(std::sync::atomic::Ordering::Relaxed) && s.pending > 0 => {
                Ok(Outcome::Interrupted)
            }
            Ok(s) if s.pending > 0 => Ok(Outcome::Again(now() + MORE_SECS)),
            Ok(_) => Ok(Outcome::Again(now() + IDLE_SECS)),
            Err(EmbedError::Katniss(Error::NotReady { retry_ms })) => {
                Ok(Outcome::Again(now() + (retry_ms / 1000).max(30) as i64))
            }
            Err(EmbedError::Katniss(Error::Unreachable(_) | Error::Closed | Error::Timeout)) => {
                Ok(Outcome::Again(now() + AWAY_SECS))
            }
            Err(EmbedError::Katniss(e)) => Err(e.to_string()),
            Err(EmbedError::Db(e)) => Err(e.to_string()),
        }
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
            needs: Needs {
                panel: true,
                ..Needs::default()
            },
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
    fn the_job_is_queued_once_waits_for_panel_and_is_revived_when_dead() {
        let conn = katniss_core::db::open_in_memory().unwrap();
        ensure(&conn, 1).unwrap();
        ensure(&conn, 2).unwrap();
        conn.execute("UPDATE jobs SET state='dead'", []).unwrap();
        ensure(&conn, 3).unwrap();
        let (n, state, needs): (i64, String, String) = conn
            .query_row(
                "SELECT count(*), state, needs FROM jobs WHERE key=?1",
                [KEY],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((n, state.as_str()), (1, "queued"));
        assert!(needs.contains("\"panel\":true"), "{needs}");
    }
}
