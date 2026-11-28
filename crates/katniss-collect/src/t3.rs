//! T3 Code (PLAN A2.3): `~/.t3/userdata/statev2.sqlite`, opened read-only. Its Claude threads are the
//! Claude Code JSONL files the Claude collector already read, so this adds what only T3 knows (title,
//! branch, linked PRs, deleted/archived) and joins on `nativeThreadRef.nativeId`. Threads whose native
//! transcript is not on disk (T3's Cursor threads, pruned Claude sessions) become sessions of their
//! own (`t3:<thread-id>`) built from T3's message projection, the only record of them.
//!
//! Deleted threads are still collected and marked `t3.deleted` (deleting in T3 doesn't delete the
//! transcript). `~/.t3/userdata/{secrets,clerk}` are never opened.

use std::path::Path;

use katniss_core::store::{self, clip, Resolution, Resolver, RunReport};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::sessions::{self, SessionRow};
use crate::{open_ro, parse_iso, Ctx};

const SOURCE: &str = "t3";

struct Thread {
    id: String,
    title: Option<String>,
    provider: Option<String>,
    created_at: Option<i64>,
    updated_at: Option<String>,
    deleted: bool,
    archived: bool,
    branch: Option<String>,
    cwd: Option<String>,
    project_title: Option<String>,
}

/// Reads T3's database. Returns the note to show ("T3: 151 threads"), `None` when T3 isn't installed.
pub fn run(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    report: &mut RunReport,
) -> rusqlite::Result<Option<String>> {
    let path = ctx.paths.home.join(".t3/userdata/statev2.sqlite");
    if !path.is_file() {
        return Ok(None);
    }
    let t3 = match open_ro(&path) {
        Ok(c) => c,
        Err(e) => {
            report.error(format!("T3 database: {e}"));
            return Ok(Some("T3 database unreadable".into()));
        }
    };
    match read_all(ctx, resolver, report, &t3, &path) {
        Ok(n) => Ok(Some(format!("T3: {n} threads"))),
        Err(e) => {
            // A renamed table or column: one error for the run, never a crash.
            report.seen += 1;
            report.error(format!("T3 schema changed? {e}"));
            Ok(Some("T3 schema not understood".into()))
        }
    }
}

fn read_all(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    report: &mut RunReport,
    t3: &Connection,
    _path: &Path,
) -> rusqlite::Result<usize> {
    let threads = threads(t3)?;
    let natives = natives(t3)?;
    let prs = prs(t3)?;
    for t in &threads {
        if ctx.stopping() {
            break;
        }
        report.seen += 1;
        let native: Vec<&(String, String, String)> =
            natives.iter().filter(|n| n.0 == t.id).collect();
        let tool_native = native.iter().find_map(|(_, provider, native_id)| {
            let tool = tool_for(provider);
            let id = format!("{tool}:{native_id}");
            session_exists(ctx.conn, &id).then_some((tool, id))
        });
        let t3_meta = json!({"t3": {
            "thread_id": t.id, "title": t.title, "deleted": t.deleted, "archived": t.archived,
            "branch": t.branch, "project": t.project_title, "provider": t.provider,
            "prs": prs.iter().filter(|p| p.0 == t.id).map(|p| json!({"repo": p.1, "number": p.2, "url": p.3})).collect::<Vec<_>>(),
        }});
        match tool_native {
            Some((tool, id)) => {
                // Enrich the session the native collector already stored.
                let custom: bool = ctx
                    .conn
                    .query_row("SELECT meta FROM sessions WHERE id=?1", [&id], |r| {
                        r.get::<_, Option<String>>(0)
                    })?
                    .and_then(|m| serde_json::from_str::<Value>(&m).ok())
                    .is_some_and(|m| m["custom_title"].is_string());
                let title = t.title.as_deref().filter(|_| !custom);
                sessions::upsert(
                    ctx.conn,
                    ctx.clock,
                    &SessionRow {
                        id: &id,
                        tool,
                        title,
                        branch: t.branch.as_deref(),
                        meta: t3_meta,
                        ..SessionRow::default()
                    },
                )?;
                // Only a changed title/PR set counts as a new record.
                report.records += 0;
            }
            None => {
                // The native store has it, just not collected yet (outside the first-run window):
                // the native collector will, so a `t3:` copy would double it later.
                if native.iter().any(|(_, p, n)| native_exists(ctx, p, n)) {
                    continue;
                }
                if t3_only(ctx, resolver, report, t3, t, &t3_meta)? {
                    report.records += 1;
                }
            }
        }
    }
    Ok(threads.len())
}

/// Claude Code, opencode and Codex sessions are collected natively under these tool names.
fn tool_for(provider: &str) -> &'static str {
    if provider.starts_with("claude") {
        "claude"
    } else if provider.starts_with("opencode") {
        "opencode"
    } else if provider.starts_with("codex") {
        "codex"
    } else if provider.starts_with("cursor") {
        "cursor"
    } else {
        "t3"
    }
}

/// Whether the provider's own store holds this native session (collected or not). Claude Code is
/// always collected in full, so for it "not collected" means the file was pruned.
fn native_exists(ctx: &Ctx<'_>, provider: &str, native_id: &str) -> bool {
    match tool_for(provider) {
        "opencode" => open_ro(&ctx.paths.home.join(".local/share/opencode/opencode.db"))
            .ok()
            .is_some_and(|c| {
                c.query_row("SELECT 1 FROM session_v2 WHERE id=?1", [native_id], |_| {
                    Ok(())
                })
                .is_ok()
            }),
        "cursor" => std::fs::read_dir(ctx.paths.home.join(".cursor/chats"))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .any(|h| h.path().join(native_id).join("store.db").is_file()),
        _ => false,
    }
}

fn session_exists(conn: &Connection, id: &str) -> bool {
    conn.query_row("SELECT 1 FROM sessions WHERE id=?1", [id], |_| Ok(()))
        .is_ok()
}

/// A session built from T3's own message projection. Returns whether anything new was stored.
fn t3_only(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    report: &mut RunReport,
    t3: &Connection,
    t: &Thread,
    meta: &Value,
) -> rusqlite::Result<bool> {
    let conn = ctx.conn;
    let scope = format!("thread:{}", t.id);
    let stamp = t.updated_at.clone().unwrap_or_default();
    if store::watermark(conn, SOURCE, &scope)?.as_deref() == Some(stamp.as_str()) {
        return Ok(false);
    }
    let mut stmt = t3.prepare(
        "SELECT message_id, role, created_at, json_extract(payload_json, '$.text')
         FROM orchestration_v2_projection_messages
         WHERE thread_id=?1 AND role IN ('user','assistant') AND COALESCE(streaming, 0)=0
         ORDER BY created_at, message_id",
    )?;
    let msgs: Vec<(String, String, Option<String>, Option<String>)> = stmt
        .query_map([&t.id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    if msgs.is_empty() {
        return Ok(false);
    }
    let cwd = t.cwd.clone();
    let resolution = match &cwd {
        Some(c) => resolver.for_dir(conn, Path::new(c))?,
        None => Resolution::Unfiled,
    };
    let project_id = match resolution {
        Resolution::Excluded => {
            store::set_watermark(conn, SOURCE, &scope, &stamp, ctx.now)?;
            return Ok(false);
        }
        Resolution::Project { id, .. } => Some(id),
        Resolution::Unfiled => None,
    };
    let tool = tool_for(t.provider.as_deref().unwrap_or(""));
    let id = format!("t3:{}", t.id);
    let first = msgs
        .first()
        .and_then(|m| m.2.as_deref())
        .and_then(parse_iso);
    let last = msgs.last().and_then(|m| m.2.as_deref()).and_then(parse_iso);
    let mut meta = meta.clone();
    meta["via"] = json!("t3");
    meta["tool"] = json!(tool);
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let result = (|| -> rusqlite::Result<bool> {
        sessions::upsert(
            conn,
            ctx.clock,
            &SessionRow {
                id: &id,
                tool,
                cwd: cwd.as_deref(),
                project_id,
                branch: t.branch.as_deref(),
                title: t.title.as_deref(),
                started_at: t.created_at.or(first),
                last_at: last.or_else(|| t.updated_at.as_deref().and_then(parse_iso)),
                transcript_ref: Some("t3:statev2"),
                meta,
                ..SessionRow::default()
            },
        )?;
        let mut new = false;
        for (i, (uid, role, at, text)) in msgs.iter().enumerate() {
            let Some(text) = text.as_deref() else {
                continue;
            };
            let next_is_user = msgs.get(i + 1).is_none_or(|n| n.1 == "user");
            let fin = role == "assistant" && next_is_user;
            let ts = at.as_deref().and_then(parse_iso);
            new |= sessions::add_turn(conn, &id, uid, ts, role, fin, clip(text, 8000))?;
        }
        conn.execute(
            "UPDATE sessions SET turns=(SELECT count(*) FROM session_turns WHERE session_id=?1 AND role='user')
             WHERE id=?1",
            [&id],
        )?;
        store::set_watermark(conn, SOURCE, &scope, &stamp, ctx.now)?;
        Ok(new)
    })();
    match result {
        Ok(new) => {
            conn.execute_batch("COMMIT")?;
            Ok(new)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            report.error(format!("T3 thread {}: {e}", t.id));
            Ok(false)
        }
    }
}

fn threads(t3: &Connection) -> rusqlite::Result<Vec<Thread>> {
    let mut s = t3.prepare(
        "SELECT t.thread_id, t.title, t.default_provider, t.created_at, t.updated_at, t.deleted_at, t.archived_at,
                json_extract(t.payload_json, '$.branch'), json_extract(t.payload_json, '$.worktreePath'),
                p.title, p.workspace_root
         FROM orchestration_v2_projection_threads t
         LEFT JOIN projection_projects p ON p.project_id = t.project_id
         ORDER BY t.created_at",
    )?;
    let rows = s
        .query_map([], |r| {
            let worktree: Option<String> = r.get(8)?;
            let root: Option<String> = r.get(10)?;
            Ok(Thread {
                id: r.get(0)?,
                title: r.get::<_, Option<String>>(1)?.filter(|t| !t.is_empty()),
                provider: r.get(2)?,
                created_at: r
                    .get::<_, Option<String>>(3)?
                    .as_deref()
                    .and_then(parse_iso),
                updated_at: r.get(4)?,
                deleted: r.get::<_, Option<String>>(5)?.is_some(),
                archived: r.get::<_, Option<String>>(6)?.is_some(),
                branch: r.get(7)?,
                cwd: worktree.or(root),
                project_title: r.get(9)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// `(thread_id, provider, native session id)`.
fn natives(t3: &Connection) -> rusqlite::Result<Vec<(String, String, String)>> {
    let mut s = t3.prepare(
        "SELECT thread_id, provider, json_extract(payload_json, '$.nativeThreadRef.nativeId')
         FROM orchestration_v2_projection_provider_threads",
    )?;
    let rows = s
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<String>>(2)?,
            ))
        })?
        .filter_map(|r| match r {
            Ok((t, p, Some(n))) => Some(Ok((t, p, n))),
            Ok(_) => None,
            Err(e) => Some(Err(e)),
        })
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// `(thread_id, repository, number, url)`.
fn prs(t3: &Connection) -> rusqlite::Result<Vec<(String, String, i64, String)>> {
    let mut s = t3.prepare(
        "SELECT thread_id, repository, number, url FROM projection_thread_pull_requests",
    )?;
    let rows = s
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Update times of threads in the window, for the backfill dry run.
pub fn thread_times(ctx: &Ctx<'_>, since: i64) -> Option<Vec<i64>> {
    let path = ctx.paths.home.join(".t3/userdata/statev2.sqlite");
    let t3 = open_ro(&path).ok()?;
    let ts = threads(&t3).ok()?;
    Some(
        ts.iter()
            .filter_map(|t| t.updated_at.as_deref().and_then(parse_iso))
            .filter(|t| *t >= since)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Env};
    use katniss_core::config::DirList;

    const NOW: i64 = 1_795_089_600;
    const SID: &str = "11111111-2222-3333-4444-555555555555";

    fn t3_db(env: &Env, rename_column: bool) {
        let path = env.home().join(".t3/userdata/statev2.sqlite");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = Connection::open(&path).unwrap();
        let updated = if rename_column {
            "updated_when"
        } else {
            "updated_at"
        };
        c.execute_batch(&format!(
            "CREATE TABLE orchestration_v2_projection_threads(thread_id TEXT, project_id TEXT, title TEXT, default_provider TEXT,
               created_at TEXT, {updated} TEXT, archived_at TEXT, deleted_at TEXT, payload_json TEXT);
             CREATE TABLE orchestration_v2_projection_provider_threads(thread_id TEXT, provider TEXT, payload_json TEXT);
             CREATE TABLE orchestration_v2_projection_messages(message_id TEXT, thread_id TEXT, role TEXT, streaming INTEGER,
               created_at TEXT, payload_json TEXT);
             CREATE TABLE projection_projects(project_id TEXT, title TEXT, workspace_root TEXT);
             CREATE TABLE projection_thread_pull_requests(thread_id TEXT, host TEXT, repository TEXT, number INTEGER, url TEXT);
             INSERT INTO projection_projects VALUES('p1','katniss','/nonexistent/katniss');
             INSERT INTO orchestration_v2_projection_threads VALUES
               ('t-claude','p1','Login work (T3 title)','claudeAgent','2026-11-19T09:00:00.000Z','2026-11-19T10:30:00.000Z',NULL,NULL,'{{\"branch\":\"feature/login\"}}'),
               ('t-cursor','p1','Cursor thread','cursor','2026-11-19T08:00:00.000Z','2026-11-19T08:30:00.000Z',NULL,'2026-11-19T09:00:00.000Z','{{}}');
             INSERT INTO orchestration_v2_projection_provider_threads VALUES
               ('t-claude','claudeAgent','{{\"nativeThreadRef\":{{\"nativeId\":\"{SID}\"}}}}'),
               ('t-cursor','cursor','{{\"nativeThreadRef\":{{\"nativeId\":\"cursor-native\"}}}}');
             INSERT INTO orchestration_v2_projection_messages VALUES
               ('m1','t-cursor','user',0,'2026-11-19T08:01:00.000Z','{{\"text\":\"add a spinner\"}}'),
               ('m2','t-cursor','assistant',0,'2026-11-19T08:02:00.000Z','{{\"text\":\"done, spinner added\"}}'),
               ('m3','t-cursor','assistant',1,'2026-11-19T08:03:00.000Z','{{\"text\":\"streaming, ignored\"}}');
             INSERT INTO projection_thread_pull_requests VALUES('t-claude','github.com','owner/repo',7,'https://github.com/owner/repo/pull/7');"
        ))
        .unwrap();
    }

    fn claude_session(env: &Env) {
        let slug = env.home().join(".claude/projects/-x");
        let line = |v: Value| format!("{v}\n");
        write(
            &slug.join(format!("{SID}.jsonl")),
            &(line(
                json!({"type":"user","uuid":"u1","timestamp":"2026-11-19T09:05:00Z","cwd":"/nonexistent/katniss","message":{"content":"hi"}}),
            ) + &line(json!({"type":"ai-title","aiTitle":"AI title"}))),
        );
    }

    fn env(name: &str) -> Env {
        let mut e = Env::new(name);
        let dir = e.home().join(".claude");
        e.config.sources.claude_code_dirs = DirList::List(vec![dir.to_string_lossy().into_owned()]);
        e
    }

    #[test]
    fn enriches_claude_sessions_and_builds_t3_only_sessions_and_is_idempotent() {
        let env = env("t3");
        claude_session(&env);
        t3_db(&env, false);
        let r = crate::claude::run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 0, "{:?}", r.samples);
        assert!(r.note.unwrap().contains("T3: 2 threads"));
        // The Claude session got T3's title, branch, PR and thread id.
        let (title, branch, meta): (String, String, String) = env
            .conn
            .query_row(
                "SELECT title, branch, meta FROM sessions WHERE id=?1",
                [format!("claude:{SID}")],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        let meta: Value = serde_json::from_str(&meta).unwrap();
        assert_eq!(title, "Login work (T3 title)");
        assert_eq!(branch, "feature/login");
        assert_eq!(meta["t3"]["thread_id"], json!("t-claude"));
        assert_eq!(meta["t3"]["prs"][0]["number"], json!(7));
        assert_eq!(meta["t3"]["deleted"], json!(false));
        // The Cursor thread exists only in T3: its own session, deleted flag kept, streaming row skipped.
        let (tool, turns, deleted): (String, i64, bool) = env
            .conn
            .query_row(
                "SELECT tool, turns, json_extract(meta,'$.t3.deleted') FROM sessions WHERE id='t3:t-cursor'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((tool.as_str(), turns, deleted), ("cursor", 1, true));
        let texts: i64 = env
            .conn
            .query_row(
                "SELECT count(*) FROM session_turns WHERE session_id='t3:t-cursor'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(texts, 2);
        let finals: i64 = env
            .conn
            .query_row(
                "SELECT count(*) FROM session_turns WHERE session_id='t3:t-cursor' AND final=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(finals, 1);

        let snap = |e: &Env| -> String {
            e.conn
                .query_row(
                    "SELECT (SELECT count(*) FROM sessions)||'/'||(SELECT count(*) FROM session_turns)||'/'||(SELECT count(*) FROM events)||'/'||(SELECT group_concat(meta) FROM sessions)",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let before = snap(&env);
        crate::claude::run(&env.ctx(NOW + 30)).unwrap();
        crate::claude::run(&env.ctx(NOW + 60)).unwrap();
        assert_eq!(snap(&env), before);
    }

    #[test]
    fn a_thread_whose_native_session_exists_but_is_uncollected_gets_no_t3_copy() {
        let env = env("t3native");
        t3_db(&env, false);
        // The Cursor thread's native chat is on disk (outside the window, so not collected yet).
        write(
            &env.home().join(".cursor/chats/h/cursor-native/store.db"),
            "",
        );
        crate::claude::run(&env.ctx(NOW)).unwrap();
        let t3_sessions: i64 = env
            .conn
            .query_row(
                "SELECT count(*) FROM sessions WHERE id='t3:t-cursor'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(t3_sessions, 0, "left to the Cursor collector");
    }

    #[test]
    fn a_renamed_column_is_one_counted_error_not_a_crash() {
        let env = env("t3drift");
        claude_session(&env);
        t3_db(&env, true);
        let r = crate::claude::run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 1, "{:?}", r.samples);
        assert!(r.samples[0].contains("T3 schema"), "{:?}", r.samples);
        assert_eq!(
            env.count("sessions"),
            1,
            "the Claude session is still collected"
        );
    }

    #[test]
    fn the_t3_database_is_opened_read_only() {
        let env = env("t3ro");
        t3_db(&env, false);
        let c = open_ro(&env.home().join(".t3/userdata/statev2.sqlite")).unwrap();
        assert!(c.execute("DELETE FROM projection_projects", []).is_err());
    }

    #[test]
    fn without_t3_the_note_is_absent() {
        let env = env("not3");
        let r = crate::claude::run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.note.as_deref(), Some("no Claude Code session files"));
    }
}
