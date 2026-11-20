//! opencode (PLAN A2.5): `~/.local/share/opencode/opencode.db`, v2 tables `session_v2` +
//! `session_message` (the v1 `session`/`message`/`part` tables are a subset and ignored). Opened
//! read-only. Sessions are picked up by `time_updated` (epoch ms); messages by per-session `seq`.
//! A renamed table or column makes the run count errors and post the Inbox item, never crash.

use std::path::Path;

use almanac_core::store::{self, Resolution, Resolver, RunReport};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::sessions::{self, SessionRow};
use crate::{open_ro, Ctx};

const SOURCE: &str = "opencode";

struct Row {
    id: String,
    parent_id: Option<String>,
    directory: Option<String>,
    title: Option<String>,
    additions: Option<i64>,
    deletions: Option<i64>,
    files: Option<i64>,
    cost: Option<f64>,
    tokens: i64,
    agent: Option<String>,
    model: Option<String>,
    created_ms: i64,
    updated_ms: i64,
    archived_ms: Option<i64>,
}

pub fn run(ctx: &Ctx<'_>) -> Result<RunReport, String> {
    let mut report = RunReport::default();
    let path = ctx.paths.home.join(".local/share/opencode/opencode.db");
    if !path.is_file() {
        report.note = Some("opencode isn't installed (no database)".into());
        return Ok(report);
    }
    let src = open_ro(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut resolver = Resolver::new(&ctx.config.projects.exclude, ctx.now);
    let db = |e: rusqlite::Error| format!("database: {e}");
    let since_ms = store::watermark(ctx.conn, SOURCE, "session_v2:time_updated")
        .map_err(db)?
        .and_then(|v| v.parse::<i64>().ok())
        // First run: the recent window only.
        .unwrap_or_else(|| ctx.since() * 1000);
    let rows = match sessions(&src, since_ms) {
        Ok(r) => r,
        Err(e) => {
            // Schema drift: one counted error so the format-change Inbox item can fire.
            report.seen = 1;
            report.error(format!("session_v2 not readable: {e}"));
            return Ok(report);
        }
    };
    let mut newest = since_ms;
    for row in &rows {
        if ctx.stopping() {
            break;
        }
        report.seen += 1;
        match one(ctx, &mut resolver, &src, row, &mut report) {
            Ok(()) => newest = newest.max(row.updated_ms),
            Err(e) => report.error(format!("session {}: {e}", row.id)),
        }
    }
    if newest > since_ms {
        store::set_watermark(
            ctx.conn,
            SOURCE,
            "session_v2:time_updated",
            &newest.to_string(),
            ctx.now,
        )
        .map_err(db)?;
    }
    sessions::settle(ctx.conn, ctx.now).map_err(db)?;
    report.note = Some(format!("{} sessions changed", rows.len()));
    Ok(report)
}

fn sessions(src: &Connection, since_ms: i64) -> rusqlite::Result<Vec<Row>> {
    let mut s = src.prepare(
        "SELECT id, parent_id, directory, title, summary_additions, summary_deletions, summary_files, cost,
                COALESCE(tokens_input, 0) + COALESCE(tokens_output, 0) + COALESCE(tokens_reasoning, 0),
                agent, model, time_created, time_updated, time_archived
         FROM session_v2 WHERE time_updated > ?1 ORDER BY time_updated, id",
    )?;
    let rows = s
        .query_map([since_ms], |r| {
            Ok(Row {
                id: r.get(0)?,
                parent_id: r.get(1)?,
                directory: r.get(2)?,
                title: r.get::<_, Option<String>>(3)?.filter(|t| !t.is_empty()),
                additions: r.get(4)?,
                deletions: r.get(5)?,
                files: r.get(6)?,
                cost: r.get(7)?,
                tokens: r.get(8)?,
                agent: r.get(9)?,
                model: r
                    .get::<_, Option<rusqlite::types::Value>>(10)?
                    .map(|v| match v {
                        rusqlite::types::Value::Text(t) => t,
                        other => format!("{other:?}"),
                    }),
                created_ms: r.get(11)?,
                updated_ms: r.get(12)?,
                archived_ms: r.get(13)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

fn one(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    src: &Connection,
    row: &Row,
    report: &mut RunReport,
) -> Result<(), String> {
    let conn = ctx.conn;
    let db = |e: rusqlite::Error| format!("database: {e}");
    let project_id = match row.directory.as_deref() {
        Some(d) => match resolver.for_dir(conn, Path::new(d)).map_err(db)? {
            Resolution::Excluded => {
                return Ok(());
            }
            Resolution::Project { id, .. } => Some(id),
            Resolution::Unfiled => None,
        },
        None => None,
    };
    let id = format!("opencode:{}", row.id);
    let scope = format!("msg:{}", row.id);
    let after: i64 = store::watermark(conn, SOURCE, &scope)
        .map_err(db)?
        .and_then(|v| v.parse().ok())
        .unwrap_or(-1);
    let mut stmt = src
        .prepare("SELECT id, type, seq, time_created, data FROM session_message WHERE session_id=?1 AND seq>?2 ORDER BY seq")
        .map_err(db)?;
    let msgs: Vec<(String, String, i64, i64, String)> = stmt
        .query_map(params![row.id, after], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(db)?
        .collect::<Result<_, _>>()
        .map_err(db)?;

    let mut files: Vec<String> = Vec::new();
    let mut commands: Vec<Value> = Vec::new();
    let mut turns: Vec<(String, i64, &'static str, bool, String)> = Vec::new();
    let mut reads = 0i64;
    let mut top = after;
    let mut compactions = 0i64;
    for (mid, kind, seq, ms, data) in &msgs {
        top = top.max(*seq);
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => {
                report.seen += 1;
                report.error(format!("message {mid}: bad JSON ({e})"));
                continue;
            }
        };
        match kind.as_str() {
            "user" => {
                if let Some(t) = v["text"].as_str() {
                    turns.push((mid.clone(), ms / 1000, "user", false, t.to_string()));
                }
            }
            "assistant" => {
                let mut text = String::new();
                for c in v["content"].as_array().into_iter().flatten() {
                    match c["type"].as_str() {
                        Some("text") => {
                            if let Some(t) = c["text"].as_str() {
                                text.push_str(t);
                                text.push('\n');
                            }
                        }
                        Some("tool") => tool(c, &mut files, &mut commands, &mut reads),
                        _ => {}
                    }
                }
                if !text.trim().is_empty() {
                    let fin = v["finish"].as_str() == Some("stop");
                    turns.push((mid.clone(), ms / 1000, "assistant", fin, text));
                }
            }
            "compaction" => compactions += 1,
            _ => {}
        }
    }

    conn.execute_batch("BEGIN IMMEDIATE").map_err(db)?;
    let result = (|| -> rusqlite::Result<u64> {
        let mut n = 0;
        sessions::upsert(
            conn,
            ctx.clock,
            &SessionRow {
                id: &id,
                tool: "opencode",
                cwd: row.directory.as_deref(),
                project_id,
                title: row.title.as_deref(),
                started_at: Some(row.created_ms / 1000),
                last_at: Some(row.updated_ms / 1000),
                tokens: Some(row.tokens),
                transcript_ref: Some("opencode.db:session_v2"),
                meta: json!({
                    "model": row.model, "agent": row.agent, "cost": row.cost,
                    "parent_id": row.parent_id, "subagent": row.parent_id.is_some(),
                    "summary": {"additions": row.additions, "deletions": row.deletions, "files": row.files},
                    "archived": row.archived_ms.is_some(),
                    "files_edited": files, "commands": commands, "files_read": reads,
                    "compactions": compactions,
                }),
                ..SessionRow::default()
            },
        )?;
        for (uid, ts, role, fin, text) in &turns {
            if sessions::add_turn(conn, &id, uid, Some(*ts), role, *fin, text)? {
                n += 1;
            }
        }
        conn.execute(
            "UPDATE sessions SET turns=(SELECT count(*) FROM session_turns WHERE session_id=?1 AND role='user')
             WHERE id=?1",
            [&id],
        )?;
        store::set_watermark(conn, SOURCE, &scope, &top.to_string(), ctx.now)?;
        Ok(n)
    })();
    match result {
        Ok(n) => {
            conn.execute_batch("COMMIT").map_err(db)?;
            report.records += n.max(1);
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(db(e))
        }
    }
}

/// Paths of edited files and flagged commands from a `tool` content item. Inputs are never stored
/// beyond that: no file content, no outputs.
fn tool(c: &Value, files: &mut Vec<String>, commands: &mut Vec<Value>, reads: &mut i64) {
    let input = &c["state"]["input"];
    match c["name"].as_str().unwrap_or("") {
        "edit" | "write" => {
            if let Some(p) = input["filePath"]
                .as_str()
                .or_else(|| input["path"].as_str())
            {
                if !files.iter().any(|f| f == p) {
                    files.push(p.to_string());
                }
            }
        }
        "read" => *reads += 1,
        "bash" | "shell" => {
            if let Some(e) = input["command"].as_str().and_then(sessions::command_entry) {
                if !commands.contains(&e) {
                    commands.push(e);
                }
            }
        }
        "execute" => {
            if let Some(e) = input["code"].as_str().and_then(sessions::command_entry) {
                if !commands.contains(&e) {
                    commands.push(e);
                }
            }
        }
        _ => {}
    }
}

/// Update times of sessions in the window, for the backfill dry run.
pub fn session_times(ctx: &Ctx<'_>, since: i64) -> Option<Vec<i64>> {
    let path = ctx.paths.home.join(".local/share/opencode/opencode.db");
    let src = open_ro(&path).ok()?;
    let mut s = src
        .prepare(
            "SELECT time_updated FROM session_v2 WHERE time_updated >= ?1 AND parent_id IS NULL",
        )
        .ok()?;
    let rows = s.query_map([since * 1000], |r| r.get::<_, i64>(0)).ok()?;
    Some(rows.filter_map(Result::ok).map(|ms| ms / 1000).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Env;

    const NOW: i64 = 1_795_089_600;
    const MS: i64 = NOW * 1000;

    fn db(env: &Env, rename: bool) -> Connection {
        let path = env.home().join(".local/share/opencode/opencode.db");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = Connection::open(&path).unwrap();
        let updated = if rename {
            "time_changed"
        } else {
            "time_updated"
        };
        c.execute_batch(&format!(
            "CREATE TABLE session_v2(id TEXT, project_id TEXT, parent_id TEXT, directory TEXT, title TEXT,
               summary_additions INTEGER, summary_deletions INTEGER, summary_files INTEGER, cost REAL,
               tokens_input INTEGER, tokens_output INTEGER, tokens_reasoning INTEGER, agent TEXT, model TEXT,
               time_created INTEGER, {updated} INTEGER, time_archived INTEGER);
             CREATE TABLE session_message(id TEXT, session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER,
               time_updated INTEGER, data TEXT);"
        ))
        .unwrap();
        c
    }

    fn msg(c: &Connection, id: &str, sid: &str, kind: &str, seq: i64, ms: i64, data: Value) {
        c.execute(
            "INSERT INTO session_message VALUES(?1, ?2, ?3, ?4, ?5, ?5, ?6)",
            params![id, sid, kind, seq, ms, data.to_string()],
        )
        .unwrap();
    }

    fn seed(c: &Connection) {
        c.execute(
            "INSERT INTO session_v2 VALUES('ses_1', 'p', NULL, '/nonexistent/app', 'Build the thing', 12, 3, 2, 0.5, 100, 50, 10, 'build', 'grok-4.7', ?1, ?2, NULL)",
            params![MS - 3_600_000, MS - 60_000],
        )
        .unwrap();
        c.execute(
            "INSERT INTO session_v2 VALUES('ses_sub', 'p', 'ses_1', '/nonexistent/app', 'sub', 0, 0, 0, 0, 1, 1, 0, 'explore', 'm', ?1, ?2, NULL)",
            params![MS - 3_000_000, MS - 120_000],
        )
        .unwrap();
        msg(
            c,
            "m1",
            "ses_1",
            "user",
            1,
            MS - 3_500_000,
            json!({"text": "make it work; key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789", "time": {}}),
        );
        msg(
            c,
            "m2",
            "ses_1",
            "assistant",
            2,
            MS - 3_400_000,
            json!({"finish": "tool-calls", "content": [
            {"type": "reasoning", "text": "thinking"},
            {"type": "tool", "id": "t1", "name": "edit", "state": {"status": "completed", "input": {"filePath": "/nonexistent/app/a.rs", "oldString": "OLD", "newString": "NEW"}}},
            {"type": "tool", "id": "t2", "name": "bash", "state": {"input": {"command": "cargo test"}}},
            {"type": "tool", "id": "t3", "name": "read", "state": {"input": {"filePath": "/nonexistent/app/.env"}}}]}),
        );
        msg(
            c,
            "m3",
            "ses_1",
            "assistant",
            3,
            MS - 3_300_000,
            json!({"finish": "stop", "content": [{"type": "text", "text": "All done."}]}),
        );
        msg(
            c,
            "m4",
            "ses_1",
            "compaction",
            4,
            MS - 3_200_000,
            json!({"summary": "x"}),
        );
    }

    #[test]
    fn collects_sessions_messages_tools_and_is_idempotent() {
        let env = Env::new("oc");
        let c = db(&env, false);
        seed(&c);
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 0, "{:?}", r.samples);
        assert_eq!(env.count("sessions"), 2);
        let (title, turns, tokens, meta): (String, i64, i64, String) = env
            .conn
            .query_row(
                "SELECT title, turns, tokens, meta FROM sessions WHERE id='opencode:ses_1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        let meta: Value = serde_json::from_str(&meta).unwrap();
        assert_eq!((title.as_str(), turns, tokens), ("Build the thing", 1, 160));
        assert_eq!(meta["files_edited"], json!(["/nonexistent/app/a.rs"]));
        assert_eq!(meta["commands"][0]["kind"], json!("test"));
        assert_eq!(meta["files_read"], json!(1));
        assert_eq!(meta["compactions"], json!(1));
        assert_eq!(meta["summary"]["additions"], json!(12));
        assert!(!meta.to_string().contains("OLD") && !meta.to_string().contains("NEW"));
        let sub: bool = env
            .conn
            .query_row(
                "SELECT json_extract(meta,'$.subagent') FROM sessions WHERE id='opencode:ses_sub'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(sub);
        let prompt: String = env
            .conn
            .query_row(
                "SELECT text FROM session_turns WHERE role='user'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!prompt.contains("sk-ant"), "{prompt}");
        let finals: i64 = env
            .conn
            .query_row(
                "SELECT count(*) FROM session_turns WHERE final=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(finals, 1);

        let snap = |e: &Env| -> String {
            e.conn.query_row(
                "SELECT (SELECT count(*) FROM session_turns)||'/'||(SELECT count(*) FROM events)||'/'||(SELECT group_concat(meta) FROM sessions)||'/'||(SELECT group_concat(tokens) FROM sessions)",
                [], |r| r.get(0)).unwrap()
        };
        let before = snap(&env);
        run(&env.ctx(NOW + 60)).unwrap();
        assert_eq!(snap(&env), before);

        // New activity in the session is picked up incrementally.
        c.execute(
            "UPDATE session_v2 SET time_updated=?1 WHERE id='ses_1'",
            [MS],
        )
        .unwrap();
        msg(
            &c,
            "m5",
            "ses_1",
            "user",
            5,
            MS,
            json!({"text": "one more thing"}),
        );
        run(&env.ctx(NOW + 120)).unwrap();
        let turns: i64 = env
            .conn
            .query_row(
                "SELECT turns FROM sessions WHERE id='opencode:ses_1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(turns, 2);
        assert_eq!(env.count("sessions"), 2);
    }

    #[test]
    fn opens_read_only_and_a_missing_database_is_a_note() {
        let env = Env::new("oc-none");
        let r = run(&env.ctx(NOW)).unwrap();
        assert!(r.note.unwrap().contains("isn't installed"));
        let _ = db(&env, false);
        let c = open_ro(&env.home().join(".local/share/opencode/opencode.db")).unwrap();
        assert!(c.execute("DELETE FROM session_v2", []).is_err());
    }

    #[test]
    fn schema_drift_is_one_counted_error_and_posts_the_inbox_item() {
        let env = Env::new("oc-drift");
        let c = db(&env, true);
        seed_drifted(&c);
        let src = crate::source("opencode").unwrap();
        let r = crate::run_recorded(src, &env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 1);
        assert_eq!(env.count("sessions"), 0);
        // Few records can't be a verdict (min 5); drift on one table is reported in `last_error` via the sample.
        assert!(r.samples[0].contains("no such column"), "{:?}", r.samples);
    }

    fn seed_drifted(c: &Connection) {
        c.execute("INSERT INTO session_v2(id, directory, time_created, time_changed) VALUES('s', '/x', 1, 2)", []).unwrap();
    }

    #[test]
    fn a_bad_message_is_skipped_and_counted_but_the_rest_is_kept() {
        let env = Env::new("oc-bad");
        let c = db(&env, false);
        seed(&c);
        c.execute(
            "INSERT INTO session_message VALUES('bad', 'ses_1', 'user', 9, ?1, ?1, '{not json')",
            [MS - 1000],
        )
        .unwrap();
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 1);
        assert_eq!(env.count("sessions"), 2);
        let n: i64 = env
            .conn
            .query_row("SELECT count(*) FROM session_turns", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn excluded_directories_are_never_collected() {
        let mut env = Env::new("oc-excl");
        env.config.projects.exclude = vec!["github.com/me/secret".into()];
        let c = db(&env, false);
        seed(&c);
        // Teach the resolver that the directory belongs to the excluded project.
        env.conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1, 'github.com/me/secret', 'secret', 1, 0)", []).unwrap();
        env.conn.execute("INSERT INTO repos(path, common_dir, project_id) VALUES('/nonexistent/app', '/nonexistent/app/.git', 1)", []).unwrap();
        run(&env.ctx(NOW)).unwrap();
        assert_eq!(env.count("sessions"), 0);
        assert_eq!(env.count("session_turns"), 0);
    }
}
