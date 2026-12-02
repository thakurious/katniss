//! A restart must not eat what the person said (audit of 2026-12-01: 19 restarts in one evening, and five requests, among
//! them a "Yes." and "apply it …", were left in the `heard` state with no reply, each a few seconds before a restart).
//!
//! Three parts, none of which decides what anything means:
//! - **Drain** (`drain`, at SIGTERM): no new turn starts, the one running gets `DRAIN` to finish and say its reply. Her own
//!   `restart_self` and `heal apply` end in a restart while she is still answering; this lets the answer finish first.
//! - **Record**: what is still open after that (the running turn, what the person said while it ended, still in line) is
//!   closed as an error with the code `interrupted`, so the log says what happened instead of leaving `heard` behind.
//! - **Tell** (`recover`, at start, also after a crash): every open request of the person is closed the same way, and the
//!   recent ones become news she says: what was lost, in the person's words, and that they should say it again. A request
//!   is never run again by itself: it may have done half of what it asked (a message sent, a thread started).

use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::director;
use crate::state::{now, Daemon};

/// How long the running turn may take to finish when the daemon is asked to stop (systemd waits 90 s).
pub const DRAIN: Duration = Duration::from_secs(25);
/// A request lost this recently is told to the person; an older one is only closed in the log.
const RECENT: i64 = 20 * 60;
/// At most this many lost requests are told one by one; the rest are told together.
const TOLD: usize = 3;

/// One request of the person that never got its answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Lost {
    pub id: i64,
    pub source: String,
    pub heard: String,
    pub at: i64,
}

/// At SIGTERM: lets the running turn finish, then records what did not. Blocks up to `DRAIN`.
pub fn drain(d: &Arc<Daemon>) {
    director::begin_drain();
    let end = Instant::now() + DRAIN;
    while director::turn_running() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    let db = d.db();
    // What was said while it ended never reached a turn: it gets its row here.
    if let Some(conv) = director::session_conv() {
        for (source, heard) in director::take_waiting() {
            let _ = insert_open(&db, conv, &source, &heard, now());
        }
    }
    let lost = close_open(&db);
    if !lost.is_empty() {
        eprintln!(
            "katnissd: {} request(s) of the person could not be answered before the stop",
            lost.len()
        );
        tell(&db, &lost, now());
    }
}

/// At start: closes what an earlier run left open and tells the person about the recent ones.
pub fn recover(d: &Arc<Daemon>) {
    let db = d.db();
    let lost = close_open(&db);
    if !lost.is_empty() {
        eprintln!(
            "katnissd: closed {} request(s) the last run left unanswered",
            lost.len()
        );
        tell(&db, &lost, now());
    }
}

/// A row for a request that never got to run, in the conversation `conv`, still open.
fn insert_open(
    db: &Connection,
    conv: i64,
    source: &str,
    heard: &str,
    at: i64,
) -> rusqlite::Result<()> {
    let n: i64 = db.query_row(
        "SELECT COALESCE(MAX(n), 0) + 1 FROM assistant_turns WHERE conversation = ?1",
        [conv],
        |r| r.get(0),
    )?;
    db.execute(
        "INSERT INTO assistant_turns(conversation, n, at, source, heard, understood, state)
         VALUES(?1, ?2, ?3, ?4, ?5, ?5, 'heard')",
        params![conv, n, at, source, heard],
    )?;
    Ok(())
}

/// Closes every open (`heard`/`working`) turn of the person as an error `interrupted`; the ones that were theirs.
fn close_open(db: &Connection) -> Vec<Lost> {
    let rows: Vec<(i64, String, String, i64, String)> = db
        .prepare(
            "SELECT id, source, heard, at, detail FROM assistant_turns
             WHERE state IN ('heard', 'working') AND source != 'news'",
        )
        .and_then(|mut st| {
            st.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for (id, source, heard, at, detail) in rows {
        let mut v: Value = serde_json::from_str(&detail).unwrap_or_else(|_| json!({}));
        if !v.is_object() {
            v = json!({});
        }
        v["error"] = json!({
            "code": "interrupted",
            "message": "The daemon stopped before this was answered; the person was told to say it again."
        });
        let done = db
            .execute(
                "UPDATE assistant_turns SET state = 'error', detail = ?2 WHERE id = ?1",
                params![id, v.to_string()],
            )
            .unwrap_or(0);
        if done > 0 && !heard.trim().is_empty() {
            out.push(Lost {
                id,
                source,
                heard,
                at,
            });
        }
    }
    out
}

fn short(heard: &str) -> String {
    let h: String = heard.split_whitespace().collect::<Vec<_>>().join(" ");
    if h.chars().count() > 120 {
        format!("{}…", h.chars().take(120).collect::<String>())
    } else {
        h
    }
}

/// The recent lost requests as news she says (at most `TOLD`, the rest in one line); older ones are not told.
fn tell(db: &Connection, lost: &[Lost], at: i64) {
    let recent: Vec<&Lost> = lost.iter().filter(|l| at - l.at <= RECENT).collect();
    for l in recent.iter().take(TOLD) {
        let said = format!(
            "I restarted before I could answer you, and lost this: \"{}\". Please say it again.",
            short(&l.heard)
        );
        super::tasks::news(
            db,
            None,
            "needs_you",
            "lost_request",
            "",
            &said,
            None,
            &format!("lost:{}", l.id),
        );
    }
    if recent.len() > TOLD {
        let first = recent[TOLD].id;
        let said = format!(
            "I also lost {} more things you said before the restart; they are marked in the log. Say again what still matters.",
            recent.len() - TOLD
        );
        super::tasks::news(
            db,
            None,
            "needs_you",
            "lost_request",
            "",
            &said,
            None,
            &format!("lost:{first}"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let db = katniss_core::db::open_in_memory().unwrap();
        db.execute(
            "INSERT INTO assistant_conversations(id, started_at, updated_at, source) VALUES(1, 1, 1, 'voice')",
            [],
        )
        .unwrap();
        db
    }

    fn turn(db: &Connection, n: i64, source: &str, heard: &str, state: &str, at: i64) {
        db.execute(
            "INSERT INTO assistant_turns(conversation, n, at, source, heard, understood, state)
             VALUES(1, ?1, ?2, ?3, ?4, ?4, ?5)",
            params![n, at, source, heard, state],
        )
        .unwrap();
    }

    fn news_said(db: &Connection) -> Vec<String> {
        db.prepare("SELECT said FROM assistant_news ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn an_open_request_is_closed_and_told_once_but_news_and_done_turns_are_left() {
        let db = db();
        let t = now();
        turn(&db, 1, "voice", "Yes.", "heard", t - 5);
        turn(&db, 2, "voice", "all good", "done", t - 60);
        turn(&db, 3, "news", "", "heard", t - 5);
        turn(
            &db,
            4,
            "voice",
            "apply it, and keep the lock file",
            "working",
            t - 3,
        );

        let lost = close_open(&db);
        assert_eq!(lost.len(), 2);
        tell(&db, &lost, t);

        let state: String = db
            .query_row("SELECT state FROM assistant_turns WHERE n = 3", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            state, "heard",
            "the host's own news turn is not the person's"
        );
        let code: String = db
            .query_row(
                "SELECT json_extract(detail, '$.error.code') FROM assistant_turns WHERE n = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(code, "interrupted");
        let said = news_said(&db);
        assert_eq!(said.len(), 2);
        assert!(said[0].contains("\"Yes.\"") && said[0].contains("say it again"));
        assert!(said[1].contains("keep the lock file"));

        // Run twice: nothing is closed or told again (idempotent).
        let again = close_open(&db);
        assert!(again.is_empty());
        tell(&db, &lost, t);
        assert_eq!(
            news_said(&db).len(),
            2,
            "one news per lost request, however often it runs"
        );
    }

    #[test]
    fn an_old_request_is_closed_quietly_and_a_crowd_is_told_in_one_line() {
        let db = db();
        let t = now();
        turn(&db, 1, "voice", "from this morning", "heard", t - 3 * 3600);
        for i in 2..=7 {
            turn(&db, i, "voice", &format!("request {i}"), "heard", t - 10);
        }
        let lost = close_open(&db);
        assert_eq!(lost.len(), 7);
        tell(&db, &lost, t);
        let said = news_said(&db);
        assert_eq!(said.len(), TOLD + 1, "three one by one, the rest together");
        assert!(said.iter().all(|s| !s.contains("this morning")));
        assert!(said.last().unwrap().contains("3 more"));
    }

    #[test]
    fn a_request_that_never_got_to_run_gets_a_row_the_next_start_can_close() {
        let db = db();
        insert_open(&db, 1, "voice", "start the pie eight", now()).unwrap();
        insert_open(&db, 1, "voice", "and tell him", now()).unwrap();
        let n: i64 = db
            .query_row("SELECT MAX(n) FROM assistant_turns", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
        assert_eq!(close_open(&db).len(), 2);
    }
}
