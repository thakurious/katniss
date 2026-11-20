//! What every agent-session collector writes: the `sessions` row, its redacted turns, and the
//! `session` event. Prompts and answers are redacted and capped here, once, so no collector can
//! forget (PLAN §1.6); file contents of any kind are never stored, only paths and commands.

use almanac_core::day::DayClock;
use almanac_core::redact::redact;
use almanac_core::store::{self, clip, NewEvent};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

/// A user prompt is kept to 2 000 characters of text, an answer to 3 000 (PLAN A3.2 input limits).
pub const PROMPT_MAX: usize = 2000;
pub const ANSWER_MAX: usize = 3000;
/// A session with no activity for this long is `settled` (PLAN A2.3).
pub const SETTLE_SECS: i64 = 30 * 60;
const LIST_CAP: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct SessionRow<'a> {
    /// `tool:native-id`.
    pub id: &'a str,
    pub tool: &'a str,
    pub account: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub project_id: Option<i64>,
    pub branch: Option<&'a str>,
    pub title: Option<&'a str>,
    pub started_at: Option<i64>,
    pub last_at: Option<i64>,
    pub tokens: Option<i64>,
    pub transcript_ref: Option<&'a str>,
    pub partial: bool,
    /// Merged into the stored digest: arrays are unioned, objects merged, scalars replaced.
    pub meta: Value,
}

/// `(title, cwd, branch, started_at, last_at, turns, project_id)` as stored.
type SessionFacts = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    i64,
    Option<i64>,
);

/// Creates or updates the session and its `session` event. Times only widen (earliest start, latest
/// activity); a given title replaces the stored one.
pub fn upsert(conn: &Connection, clock: &DayClock, s: &SessionRow<'_>) -> rusqlite::Result<()> {
    let old: Option<(Option<String>, Option<i64>)> = conn
        .query_row(
            "SELECT meta, tokens FROM sessions WHERE id=?1",
            [s.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let old_meta: Value = old
        .as_ref()
        .and_then(|o| o.0.as_deref())
        .and_then(|m| serde_json::from_str(m).ok())
        .unwrap_or_else(|| json!({}));
    let meta = merge_meta(old_meta, s.meta.clone());
    let tokens = s.tokens.or(old.and_then(|o| o.1));
    conn.execute(
        "INSERT INTO sessions(id, tool, account, cwd, project_id, branch, title, started_at, last_at, turns,
           tokens, transcript_ref, partial, meta)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, ?11, ?12, ?13)
         ON CONFLICT(id) DO UPDATE SET
           account=COALESCE(excluded.account, account), cwd=COALESCE(excluded.cwd, cwd),
           project_id=COALESCE(excluded.project_id, project_id), branch=COALESCE(excluded.branch, branch),
           title=COALESCE(excluded.title, title),
           started_at=min(COALESCE(started_at, excluded.started_at), COALESCE(excluded.started_at, started_at)),
           last_at=max(COALESCE(last_at, excluded.last_at), COALESCE(excluded.last_at, last_at)),
           tokens=COALESCE(excluded.tokens, tokens),
           transcript_ref=COALESCE(excluded.transcript_ref, transcript_ref),
           partial=excluded.partial, meta=excluded.meta",
        params![
            s.id,
            s.tool,
            s.account,
            s.cwd,
            s.project_id,
            s.branch,
            s.title,
            s.started_at,
            s.last_at,
            tokens,
            s.transcript_ref,
            s.partial,
            meta.to_string()
        ],
    )?;
    // Turn count = user prompts stored.
    conn.execute(
        "UPDATE sessions SET turns=(SELECT count(*) FROM session_turns WHERE session_id=?1 AND role='user')
         WHERE id=?1",
        [s.id],
    )?;
    let (title, cwd, branch, started, last, turns, project): SessionFacts = conn.query_row(
        "SELECT title, cwd, branch, started_at, last_at, turns, project_id FROM sessions WHERE id=?1",
        [s.id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        },
    )?;
    let ts = started.or(last).unwrap_or(0);
    let payload = json!({"id": s.id, "tool": s.tool, "title": title, "cwd": cwd, "branch": branch,
                         "started_at": started, "last_at": last, "turns": turns, "partial": s.partial});
    let (source, reference) = s.id.split_once(':').unwrap_or((s.tool, s.id));
    store::upsert_event(
        conn,
        clock,
        &NewEvent {
            ts,
            kind: "session",
            source,
            source_ref: reference,
            project_id: project,
            payload: &payload,
        },
    )?;
    Ok(())
}

/// Stores one prompt or answer (redacted, capped). Returns whether it was new.
pub fn add_turn(
    conn: &Connection,
    session_id: &str,
    uid: &str,
    ts: Option<i64>,
    role: &str,
    final_answer: bool,
    text: &str,
) -> rusqlite::Result<bool> {
    let max = if role == "user" {
        PROMPT_MAX
    } else {
        ANSWER_MAX
    };
    let text = redact(clip(text.trim(), max * 2)).text;
    let text = clip(&text, max);
    if text.is_empty() {
        return Ok(false);
    }
    let n = conn.execute(
        "INSERT INTO session_turns(session_id, uid, ts, role, final, text) VALUES(?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(session_id, uid) DO NOTHING",
        params![session_id, uid, ts, role, final_answer, text],
    )?;
    Ok(n == 1)
}

/// A command worth remembering (commit, push, test), redacted and cut to 200 characters.
pub fn command_entry(cmd: &str) -> Option<Value> {
    let kind = command_kind(cmd)?;
    let text = redact(clip(cmd.trim(), 600)).text;
    Some(json!({"kind": kind, "cmd": clip(&text, 200)}))
}

pub fn command_kind(cmd: &str) -> Option<&'static str> {
    let c = cmd;
    if c.contains("git commit") {
        Some("commit")
    } else if c.contains("git push") {
        Some("push")
    } else if [
        "cargo test",
        "cargo nextest",
        "npm test",
        "npm run test",
        "pnpm test",
        "pnpm run test",
        "yarn test",
        "pytest",
        "go test",
        "vitest",
        "jest",
        "make test",
        "bun test",
    ]
    .iter()
    .any(|t| c.contains(t))
    {
        Some("test")
    } else {
        None
    }
}

/// Union arrays (keeping order, capped), merge objects, replace scalars; `null` never replaces.
pub fn merge_meta(old: Value, new: Value) -> Value {
    match (old, new) {
        (Value::Object(mut o), Value::Object(n)) => {
            for (k, v) in n {
                let merged = match o.remove(&k) {
                    Some(prev) => merge_meta(prev, v),
                    None => v,
                };
                o.insert(k, merged);
            }
            Value::Object(o)
        }
        (Value::Array(mut o), Value::Array(n)) => {
            for v in n {
                if !o.contains(&v) && o.len() < LIST_CAP {
                    o.push(v);
                }
            }
            Value::Array(o)
        }
        (old, Value::Null) => old,
        (_, new) => new,
    }
}

/// Marks sessions with no activity for 30 minutes as settled (A3 summarizes settled sessions).
pub fn settle(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE sessions SET settled=1 WHERE settled=0 AND last_at IS NOT NULL AND last_at<=?1",
        [now - SETTLE_SECS],
    )?;
    conn.execute(
        "UPDATE sessions SET settled=0 WHERE settled=1 AND last_at>?1",
        [now - SETTLE_SECS],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use almanac_core::db;
    use chrono::NaiveTime;

    fn clock() -> DayClock {
        DayClock::new(
            chrono_tz::Asia::Kolkata,
            NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        )
    }

    #[test]
    fn merge_unions_lists_and_keeps_what_null_does_not_replace() {
        let m = merge_meta(
            json!({"files": ["a", "b"], "model": "x", "n": {"a": 1}, "keep": 1}),
            json!({"files": ["b", "c"], "model": "y", "n": {"b": 2}, "keep": null}),
        );
        assert_eq!(
            m,
            json!({"files": ["a", "b", "c"], "model": "y", "n": {"a": 1, "b": 2}, "keep": 1})
        );
    }

    #[test]
    fn upsert_widens_times_and_counts_user_turns_and_is_idempotent() {
        let conn = db::open_in_memory().unwrap();
        let c = clock();
        let row = |start, last, title: Option<&'static str>| SessionRow {
            id: "claude:abc",
            tool: "claude",
            started_at: Some(start),
            last_at: Some(last),
            title,
            meta: json!({"files_edited": ["/a.rs"]}),
            ..SessionRow::default()
        };
        assert!(
            add_turn(&conn, "claude:abc", "u1", Some(100), "user", false, "hi").is_err(),
            "FK: session first"
        );
        upsert(&conn, &c, &row(100, 200, None)).unwrap();
        assert!(add_turn(&conn, "claude:abc", "u1", Some(100), "user", false, "hello").unwrap());
        assert!(!add_turn(&conn, "claude:abc", "u1", Some(100), "user", false, "hello").unwrap());
        assert!(add_turn(
            &conn,
            "claude:abc",
            "a1",
            Some(150),
            "assistant",
            true,
            "done"
        )
        .unwrap());
        upsert(&conn, &c, &row(50, 150, Some("Title"))).unwrap();
        upsert(&conn, &c, &row(50, 150, None)).unwrap();
        let (start, last, turns, title, meta): (i64, i64, i64, String, String) = conn
            .query_row(
                "SELECT started_at, last_at, turns, title, meta FROM sessions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!((start, last, turns, title.as_str()), (50, 200, 1, "Title"));
        assert_eq!(meta, r#"{"files_edited":["/a.rs"]}"#);
        let events: i64 = conn
            .query_row(
                "SELECT count(*) FROM events WHERE kind='session'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(events, 1);
    }

    #[test]
    fn turns_are_redacted_and_capped() {
        let conn = db::open_in_memory().unwrap();
        upsert(
            &conn,
            &clock(),
            &SessionRow {
                id: "t:1",
                tool: "t",
                ..SessionRow::default()
            },
        )
        .unwrap();
        let secret = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        add_turn(
            &conn,
            "t:1",
            "1",
            None,
            "user",
            false,
            &format!("token {secret} {}", "x".repeat(5000)),
        )
        .unwrap();
        let text: String = conn
            .query_row("SELECT text FROM session_turns", [], |r| r.get(0))
            .unwrap();
        assert!(
            !text.contains("ghp_") && text.contains("redacted"),
            "{}",
            &text[..60]
        );
        assert!(text.len() <= PROMPT_MAX);
    }

    #[test]
    fn commands_are_flagged_clipped_and_redacted() {
        assert_eq!(command_kind("cd x && git commit -m hi"), Some("commit"));
        assert_eq!(command_kind("git push origin main"), Some("push"));
        assert_eq!(command_kind("cargo test -p x"), Some("test"));
        assert_eq!(command_kind("ls -la"), None);
        let e = command_entry(&format!("git commit -m {}", "y".repeat(500))).unwrap();
        assert!(e["cmd"].as_str().unwrap().len() <= 200);
    }

    #[test]
    fn settle_follows_activity() {
        let conn = db::open_in_memory().unwrap();
        upsert(
            &conn,
            &clock(),
            &SessionRow {
                id: "t:1",
                tool: "t",
                last_at: Some(1000),
                ..SessionRow::default()
            },
        )
        .unwrap();
        settle(&conn, 1000 + SETTLE_SECS - 1).unwrap();
        let s = |c: &Connection| -> i64 {
            c.query_row("SELECT settled FROM sessions", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(s(&conn), 0);
        settle(&conn, 1000 + SETTLE_SECS).unwrap();
        assert_eq!(s(&conn), 1);
        upsert(
            &conn,
            &clock(),
            &SessionRow {
                id: "t:1",
                tool: "t",
                last_at: Some(1000 + SETTLE_SECS + 5),
                ..SessionRow::default()
            },
        )
        .unwrap();
        settle(&conn, 1000 + SETTLE_SECS + 6).unwrap();
        assert_eq!(s(&conn), 0, "new activity unsettles it");
    }
}
