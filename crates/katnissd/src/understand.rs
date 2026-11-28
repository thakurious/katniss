//! The `understand` job kind (PLAN A3): one permanent job that turns settled sessions into summaries,
//! one batch per run. It only exists while `llm.enabled` is true, so a fresh install makes no LLM
//! calls until the human says so (CLAUDE.md). Under usage pressure it sleeps until the window resets
//! (re-checked at least every 30 minutes) instead of failing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use katniss_core::config::Config;
use katniss_core::jobs::{self, Lane, Needs, NewJob};
use katniss_llm::group;
use katniss_llm::summarize::{self, Step};
use katniss_llm::{Client, Error};
use rusqlite::Connection;
use serde_json::json;

use crate::runner::{Handler, Outcome, RunCtx};
use crate::state::{now, Daemon};

pub const KIND: &str = "understand";
pub const KEY: &str = "understand:sessions";
/// Between batches while sessions remain.
const NEXT_BATCH_SECS: i64 = 2;
/// With nothing to do.
const IDLE_SECS: i64 = 120;
/// A wait for the window to reset is re-checked at least this often, so freed-up budget is used.
const MAX_WAIT_SECS: i64 = 1800;

pub struct UnderstandHandler {
    pub d: Arc<Daemon>,
    pub client: Client,
}

impl UnderstandHandler {
    pub fn new(d: Arc<Daemon>) -> Self {
        let client = Client::new(&d.llm(), &d.paths);
        Self { d, client }
    }
}

impl Handler for UnderstandHandler {
    fn handles(&self, kind: &str) -> bool {
        kind == KIND
    }

    fn run(&self, _job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        if !self.d.llm().enabled {
            // Switched off since the job was queued: park it; enabling it and restarting re-queues it.
            return Ok(Outcome::Done);
        }
        // Its own connection: a minutes-long `claude` run must not hold the daemon's lock.
        let conn = katniss_core::db::open(&self.d.paths.db_file()).map_err(|e| e.to_string())?;
        let client = self.client.with_cfg(&self.d.llm());
        run_once(&client, &conn, ctx.stop, now())
    }
}

/// One batch, as a job outcome.
pub fn run_once(
    client: &Client,
    conn: &Connection,
    stop: &AtomicBool,
    now: i64,
) -> Result<Outcome, String> {
    if stop.load(Ordering::Relaxed) {
        return Ok(Outcome::Interrupted);
    }
    // Summaries first; once none are pending, file the sessions that branches and tickets didn't place.
    let step = match summarize::step(client, conn, stop, now) {
        Ok(Step::Idle) => group::step(client, conn, stop, now).map(|g| match g {
            group::Step::Idle => false,
            group::Step::Done { more, .. } => more,
        }),
        Ok(Step::Done { more, .. }) => Ok(more || group::count_pending(conn).unwrap_or(0) > 0),
        Err(e) => Err(e),
    };
    match step {
        Ok(true) => Ok(Outcome::Again(now + NEXT_BATCH_SECS)),
        Ok(false) => Ok(Outcome::Again(now + IDLE_SECS)),
        Err(Error::Wait { until, .. }) => {
            Ok(Outcome::Again(until.clamp(now + 30, now + MAX_WAIT_SECS)))
        }
        Err(Error::Interrupted) => Ok(Outcome::Interrupted),
        Err(Error::Failed(e)) => Err(e),
    }
}

/// Queues the permanent job when `llm.enabled`, parks it otherwise. Safe to run on every start; a job
/// that died (five failures) gets a fresh start with the daemon.
pub fn ensure(conn: &Connection, config: &Config, now: i64) -> rusqlite::Result<()> {
    if config.llm.enabled {
        jobs::enqueue(
            conn,
            &NewJob {
                kind: KIND.into(),
                key: KEY.into(),
                payload: json!({}),
                lane: Lane::Llm,
                priority: 0,
                needs: Needs {
                    network: true,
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
    } else {
        conn.execute(
            "UPDATE jobs SET state='cancelled', updated_at=?2 WHERE key=?1 AND state='queued'",
            rusqlite::params![KEY, now],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use katniss_core::paths::Paths;

    fn client() -> (Client, std::path::PathBuf) {
        // One directory per test: they run in parallel and each writes its own `claude`.
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("katnissd-understand-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let paths = Paths::under(&root);
        let mut c = Client::new(&Config::default().llm, &paths);
        // `false` exits 1 without output: a failing `claude`; only used where no call is made.
        c.claude_bin = "false".into();
        (c, root)
    }

    #[test]
    fn nothing_pending_is_idle_and_never_calls_claude() {
        let (c, _root) = client();
        let conn = katniss_core::db::open_in_memory().unwrap();
        let out = run_once(&c, &conn, &AtomicBool::new(false), 1000).unwrap();
        assert_eq!(out, Outcome::Again(1000 + IDLE_SECS));
        let n: i64 = conn
            .query_row("SELECT count(*) FROM llm_usage", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn a_stop_request_interrupts_before_any_work() {
        let (c, _root) = client();
        let conn = katniss_core::db::open_in_memory().unwrap();
        assert_eq!(
            run_once(&c, &conn, &AtomicBool::new(true), 1).unwrap(),
            Outcome::Interrupted
        );
    }

    #[test]
    fn a_failing_claude_is_a_job_error_not_a_panic() {
        let (c, _root) = client();
        let conn = katniss_core::db::open_in_memory().unwrap();
        conn.execute("INSERT INTO sessions(id, tool, last_at, turns, settled) VALUES('claude:a','claude',1,1,1)", []).unwrap();
        conn.execute("INSERT INTO session_turns(session_id, uid, ts, role, text) VALUES('claude:a','u',1,'user','hi')", []).unwrap();
        let e = run_once(&c, &conn, &AtomicBool::new(false), 1000).unwrap_err();
        assert!(e.contains("without a result"), "{e}");
        let ok: i64 = conn
            .query_row("SELECT ok FROM llm_usage", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, 0);
    }

    #[test]
    fn the_job_exists_only_while_llm_is_enabled() {
        let conn = katniss_core::db::open_in_memory().unwrap();
        let mut cfg = Config::default();
        assert!(!cfg.llm.enabled);
        ensure(&conn, &cfg, 100).unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "no job, so no LLM call, on a fresh install");

        cfg.llm.enabled = true;
        ensure(&conn, &cfg, 200).unwrap();
        ensure(&conn, &cfg, 300).unwrap();
        let (n, state, lane): (i64, String, String) = conn
            .query_row(
                "SELECT count(*), state, lane FROM jobs WHERE key=?1",
                [KEY],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((n, state.as_str(), lane.as_str()), (1, "queued", "llm"));

        // A dead job is revived by the next start; turning the switch off parks a queued one.
        conn.execute("UPDATE jobs SET state='dead' WHERE key=?1", [KEY])
            .unwrap();
        ensure(&conn, &cfg, 400).unwrap();
        let state: String = conn
            .query_row("SELECT state FROM jobs WHERE key=?1", [KEY], |r| r.get(0))
            .unwrap();
        assert_eq!(state, "queued");
        cfg.llm.enabled = false;
        ensure(&conn, &cfg, 500).unwrap();
        let state: String = conn
            .query_row("SELECT state FROM jobs WHERE key=?1", [KEY], |r| r.get(0))
            .unwrap();
        assert_eq!(state, "cancelled");
    }

    /// A `claude` that answers the two kinds of question: summaries, then feature grouping.
    const FAKE: &str = r#"#!/bin/bash
in="$(cat)"
ok() { echo '{"type":"result","is_error":false,"duration_ms":10,"structured_output":'"$1"',"usage":{"input_tokens":5,"output_tokens":5}}'; }
if echo "$in" | grep -q 'Sessions to file'; then
  ok '{"assignments":[{"ref":"s1","feature_id":null,"new_feature":{"slug":"retries","title":"Retries"},"confidence":0.9}]}'
else
  ok '{"summaries":[{"ref":"s1","title":"T","goal":"g","outcome":"done","what_changed":[],"decisions":[],"follow_ups":[],"files":[],"feature_hint":"","project_hint":null,"people":[],"tickets":[]}]}'
fi
"#;

    #[test]
    fn a_session_is_summarised_then_filed_and_then_the_job_goes_quiet() {
        let (mut c, root) = client();
        let bin = root.join("claude");
        std::fs::write(&bin, FAKE).unwrap();
        std::process::Command::new("chmod")
            .arg("755")
            .arg(&bin)
            .status()
            .unwrap();
        c.claude_bin = bin.display().to_string();
        // Deterministic answers must not depend on the real subscription's usage.
        c.usage_url = "http://127.0.0.1:9/usage".into();
        let conn = katniss_core::db::open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO projects(id, key, name, created_at) VALUES(1,'github.com/o/p','p',0)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO sessions(id, tool, project_id, branch, last_at, turns, settled) VALUES('claude:a','claude',1,'main',1,1,1)", []).unwrap();
        conn.execute("INSERT INTO session_turns(session_id, uid, ts, role, text) VALUES('claude:a','u',1,'user','retry the call')", []).unwrap();
        let stop = AtomicBool::new(false);

        // 1: summary stored; the session still needs filing, so the next run comes soon.
        assert_eq!(
            run_once(&c, &conn, &stop, 1000).unwrap(),
            Outcome::Again(1000 + NEXT_BATCH_SECS)
        );
        assert!(conn
            .query_row("SELECT summary FROM sessions", [], |r| r
                .get::<_, Option<String>>(0))
            .unwrap()
            .is_some());
        // 2: filed under a new feature; nothing remains.
        assert_eq!(
            run_once(&c, &conn, &stop, 1010).unwrap(),
            Outcome::Again(1010 + IDLE_SECS)
        );
        let slug: String = conn
            .query_row(
                "SELECT f.slug FROM features f JOIN sessions s ON s.feature_id=f.id",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(slug, "retries");
        // 3: idle, no further call.
        let calls = || {
            conn.query_row("SELECT count(*) FROM llm_usage", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(calls(), 2);
        assert_eq!(
            run_once(&c, &conn, &stop, 1020).unwrap(),
            Outcome::Again(1020 + IDLE_SECS)
        );
        assert_eq!(calls(), 2);
    }
}
