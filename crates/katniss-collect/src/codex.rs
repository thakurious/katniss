//! Codex (PLAN A2.4), **built from the schema only and unverified**: `~/.codex/state_5.sqlite` has a
//! `threads` table with the expected columns but 0 rows on this machine and there is no `sessions/`
//! directory, so there is no real rollout file to test against. The rollout JSONL shape used below
//! (`session_meta` / `response_item` / `event_msg` lines; `message`, `function_call` and
//! `custom_tool_call apply_patch` payloads) is written from Codex's documented behaviour and tested
//! against a synthetic fixture. When a real session exists, check it and drop the "unverified" note.
//!
//! The database is opened read-only. Schema drift: columns are checked with `PRAGMA table_info`, a
//! renamed file (`state_6.sqlite`) is found by globbing `state_*.sqlite` for the highest number.

use std::path::{Path, PathBuf};

use katniss_core::project::normalize_remote;
use katniss_core::store::{self, Resolution, Resolver, RunReport};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::sessions::{self, SessionRow};
use crate::{open_ro, parse_iso, Ctx};

const SOURCE: &str = "codex";
const REQUIRED: &[&str] = &["id", "rollout_path", "cwd", "title"];

pub fn run(ctx: &Ctx<'_>) -> Result<RunReport, String> {
    let mut report = RunReport::default();
    let Some(path) = state_db(&ctx.paths.home.join(".codex")) else {
        report.note = Some("Codex: no sessions (no database); format unverified".into());
        return Ok(report);
    };
    let src = open_ro(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let cols = match columns(&src) {
        Ok(c) => c,
        Err(e) => {
            report.seen = 1;
            report.error(format!("threads table not readable: {e}"));
            return Ok(report);
        }
    };
    if let Some(missing) = REQUIRED.iter().find(|c| !cols.iter().any(|x| x == *c)) {
        report.seen = 1;
        report.error(format!(
            "threads has no column {missing:?} (schema changed)"
        ));
        return Ok(report);
    }
    let has = |c: &str| cols.iter().any(|x| x == c);
    let updated_col = ["updated_at_ms", "updated_at"]
        .into_iter()
        .find(|c| has(c))
        .ok_or("threads has no updated_at column")?;
    let ms = updated_col.ends_with("_ms");
    let wm_scope = "threads:updated";
    let since = store::watermark(ctx.conn, SOURCE, wm_scope)
        .map_err(|e| e.to_string())?
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or_else(|| ctx.since() * if ms { 1000 } else { 1 });
    let opt = |c: &str| if has(c) { c.to_string() } else { "NULL".into() };
    let sql = format!(
        "SELECT id, rollout_path, cwd, title, {updated_col}, {created}, {origin}, {branch}, {tokens}, {model}, {first}
         FROM threads WHERE {updated_col} > ?1 ORDER BY {updated_col}",
        created = if has("created_at_ms") { "created_at_ms" } else { "created_at" },
        origin = opt("git_origin_url"),
        branch = opt("git_branch"),
        tokens = opt("tokens_used"),
        model = opt("model"),
        first = opt("first_user_message"),
    );
    let mut stmt = src.prepare(&sql).map_err(|e| e.to_string())?;
    let rows: Vec<Thread> = stmt
        .query_map([since], |r| {
            Ok(Thread {
                id: r.get(0)?,
                rollout: r.get(1)?,
                cwd: r.get(2)?,
                title: r.get(3)?,
                updated: r.get(4)?,
                created: r.get(5)?,
                origin: r.get(6)?,
                branch: r.get(7)?,
                tokens: r.get(8)?,
                model: r.get(9)?,
                first_user: r.get(10)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let mut resolver = Resolver::new(&ctx.config.projects.exclude, ctx.now);
    let mut newest = since;
    for t in &rows {
        if ctx.stopping() {
            break;
        }
        report.seen += 1;
        match thread(ctx, &mut resolver, t, ms, &mut report) {
            Ok(()) => newest = newest.max(t.updated.unwrap_or(0)),
            Err(e) => report.error(format!("thread {}: {e}", t.id)),
        }
    }
    if newest > since {
        store::set_watermark(ctx.conn, SOURCE, wm_scope, &newest.to_string(), ctx.now)
            .map_err(|e| e.to_string())?;
    }
    sessions::settle(ctx.conn, ctx.now).map_err(|e| e.to_string())?;
    report.note = Some(if rows.is_empty() && report.records == 0 {
        "Codex: no sessions; rollout format unverified (no real data to check against)".into()
    } else {
        format!("{} threads; rollout format unverified", rows.len())
    });
    Ok(report)
}

/// Update times of threads in the window, for the backfill dry run (0 rows on this machine).
pub fn thread_times(ctx: &Ctx<'_>, since: i64) -> Vec<i64> {
    let Some(path) = state_db(&ctx.paths.home.join(".codex")) else {
        return Vec::new();
    };
    let Ok(src) = open_ro(&path) else {
        return Vec::new();
    };
    let Ok(cols) = columns(&src) else {
        return Vec::new();
    };
    let Some(col) = ["updated_at_ms", "updated_at"]
        .into_iter()
        .find(|c| cols.iter().any(|x| x == c))
    else {
        return Vec::new();
    };
    let ms = col.ends_with("_ms");
    let Ok(mut s) = src.prepare(&format!("SELECT {col} FROM threads WHERE {col} >= ?1")) else {
        return Vec::new();
    };
    let floor = if ms { since * 1000 } else { since };
    s.query_map([floor], |r| r.get::<_, i64>(0))
        .map(|rows| {
            rows.filter_map(Result::ok)
                .map(|t| to_secs(t, ms))
                .collect()
        })
        .unwrap_or_default()
}

struct Thread {
    id: String,
    rollout: Option<String>,
    cwd: Option<String>,
    title: Option<String>,
    updated: Option<i64>,
    created: Option<i64>,
    origin: Option<String>,
    branch: Option<String>,
    tokens: Option<i64>,
    model: Option<String>,
    first_user: Option<String>,
}

fn columns(src: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut s = src.prepare("SELECT name FROM pragma_table_info('threads')")?;
    let rows = s
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    if rows.is_empty() {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(rows)
}

/// The highest-numbered `state_N.sqlite`.
fn state_db(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<(u32, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name
                .strip_prefix("state_")?
                .strip_suffix(".sqlite")?
                .parse()
                .ok()?;
            Some((n, e.path()))
        })
        .collect();
    found.sort();
    found.pop().map(|f| f.1)
}

fn to_secs(v: i64, ms: bool) -> i64 {
    if ms {
        v / 1000
    } else {
        v
    }
}

fn thread(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    t: &Thread,
    ms: bool,
    report: &mut RunReport,
) -> Result<(), String> {
    let conn = ctx.conn;
    let db = |e: rusqlite::Error| format!("database: {e}");
    // The thread's own git origin names the project directly (PLAN A2.4); otherwise its cwd does.
    let resolution = match t.origin.as_deref().and_then(normalize_remote) {
        Some(key) => resolver.for_key(conn, &key).map_err(db)?,
        None => match t.cwd.as_deref() {
            Some(c) => resolver.for_dir(conn, Path::new(c)).map_err(db)?,
            None => Resolution::Unfiled,
        },
    };
    let project_id = match resolution {
        Resolution::Excluded => return Ok(()),
        Resolution::Project { id, .. } => Some(id),
        Resolution::Unfiled => None,
    };
    let id = format!("codex:{}", t.id);
    let mut files: Vec<String> = Vec::new();
    let mut commands: Vec<Value> = Vec::new();
    let mut turns: Vec<(String, Option<i64>, &'static str, bool, String)> = Vec::new();
    if let Some(p) = t.rollout.as_deref().filter(|p| Path::new(p).is_file()) {
        let text = std::fs::read_to_string(p).map_err(|e| format!("rollout: {e}"))?;
        for (n, line) in text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            report.seen += 1;
            match serde_json::from_str::<Value>(line) {
                Ok(v) => rollout_line(&v, n, &mut turns, &mut files, &mut commands),
                Err(e) => report.error(format!("rollout line {n}: {e}")),
            }
        }
    } else if let Some(first) = t.first_user.as_deref().filter(|s| !s.is_empty()) {
        // No rollout on disk: the thread row still has the first prompt.
        turns.push(("first".into(), None, "user", false, first.to_string()));
    }
    conn.execute_batch("BEGIN IMMEDIATE").map_err(db)?;
    let result = (|| -> rusqlite::Result<u64> {
        let mut n = 0;
        sessions::upsert(
            conn,
            ctx.clock,
            &SessionRow {
                id: &id,
                tool: "codex",
                cwd: t.cwd.as_deref(),
                project_id,
                branch: t.branch.as_deref(),
                title: t.title.as_deref().filter(|s| !s.is_empty()),
                started_at: t.created.map(|c| to_secs(c, ms)),
                last_at: t.updated.map(|u| to_secs(u, ms)),
                tokens: t.tokens,
                transcript_ref: t.rollout.as_deref(),
                meta: json!({"model": t.model, "files_edited": files, "commands": commands,
                             "unverified": "built from the schema; no real Codex session was available"}),
                ..SessionRow::default()
            },
        )?;
        for (uid, ts, role, fin, text) in &turns {
            if sessions::add_turn(conn, &id, uid, *ts, role, *fin, text)? {
                n += 1;
            }
        }
        conn.execute(
            "UPDATE sessions SET turns=(SELECT count(*) FROM session_turns WHERE session_id=?1 AND role='user')
             WHERE id=?1",
            [&id],
        )?;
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

/// One rollout line: `{"timestamp", "type", "payload"}`.
fn rollout_line(
    v: &Value,
    n: usize,
    turns: &mut Vec<(String, Option<i64>, &'static str, bool, String)>,
    files: &mut Vec<String>,
    commands: &mut Vec<Value>,
) {
    let ts = v["timestamp"].as_str().and_then(parse_iso);
    let p = &v["payload"];
    if v["type"] != "response_item" {
        return;
    }
    match p["type"].as_str() {
        Some("message") => {
            let role = match p["role"].as_str() {
                Some("user") => "user",
                Some("assistant") => "assistant",
                _ => return,
            };
            let text: String = p["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| {
                    matches!(
                        c["type"].as_str(),
                        Some("input_text" | "output_text" | "text")
                    )
                })
                .filter_map(|c| c["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            // Environment context blocks Codex injects as user messages aren't prompts.
            if text.trim().is_empty() || text.trim_start().starts_with("<environment_context>") {
                return;
            }
            turns.push((format!("l{n}"), ts, role, role == "assistant", text));
        }
        Some("function_call") => {
            // `shell` takes {"command": ["bash", "-lc", "…"]}.
            let args: Value = p["arguments"]
                .as_str()
                .and_then(|a| serde_json::from_str(a).ok())
                .unwrap_or(Value::Null);
            let cmd = match &args["command"] {
                Value::Array(a) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" "),
                Value::String(s) => s.clone(),
                _ => String::new(),
            };
            if let Some(e) = sessions::command_entry(&cmd) {
                if !commands.contains(&e) {
                    commands.push(e);
                }
            }
        }
        Some("custom_tool_call") if p["name"] == "apply_patch" => {
            for line in p["input"].as_str().unwrap_or("").lines() {
                for prefix in ["*** Update File: ", "*** Add File: ", "*** Delete File: "] {
                    if let Some(path) = line.strip_prefix(prefix) {
                        if !files.iter().any(|f| f == path.trim()) {
                            files.push(path.trim().to_string());
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Env};

    const NOW: i64 = 1_795_089_600;

    fn db(env: &Env, name: &str, drift: bool) -> Connection {
        let path = env.home().join(format!(".codex/{name}"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = Connection::open(&path).unwrap();
        let cwd = if drift { "workdir" } else { "cwd" };
        c.execute_batch(&format!(
            "CREATE TABLE threads(id TEXT, rollout_path TEXT, created_at_ms INTEGER, updated_at_ms INTEGER, {cwd} TEXT,
               title TEXT, git_origin_url TEXT, git_branch TEXT, tokens_used INTEGER, model TEXT, first_user_message TEXT);"
        ))
        .unwrap();
        c
    }

    fn rollout(env: &Env) -> String {
        let p = env.home().join(".codex/sessions/rollout-1.jsonl");
        let l = |v: Value| format!("{v}\n");
        write(
            &p,
            &(l(
                json!({"timestamp": "2026-11-19T10:00:00Z", "type": "session_meta", "payload": {"id": "x"}}),
            ) + &l(
                json!({"timestamp": "2026-11-19T10:00:01Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>cwd</environment_context>"}]}}),
            ) + &l(
                json!({"timestamp": "2026-11-19T10:00:02Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "fix the parser"}]}}),
            ) + &l(
                json!({"timestamp": "2026-11-19T10:00:03Z", "type": "response_item", "payload": {"type": "function_call", "name": "shell", "arguments": "{\"command\":[\"bash\",\"-lc\",\"cargo test\"]}"}}),
            ) + &l(
                json!({"timestamp": "2026-11-19T10:00:04Z", "type": "response_item", "payload": {"type": "custom_tool_call", "name": "apply_patch", "input": "*** Begin Patch\n*** Update File: src/parser.rs\n@@\n-SECRETOLD\n+SECRETNEW\n*** End Patch"}}),
            ) + &l(
                json!({"timestamp": "2026-11-19T10:00:05Z", "type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Parser fixed."}]}}),
            )),
        );
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn no_database_is_a_note_that_says_unverified() {
        let env = Env::new("codex-none");
        let r = run(&env.ctx(NOW)).unwrap();
        assert!(r.note.unwrap().contains("unverified"));
        assert_eq!(r.errors, 0);
    }

    #[test]
    fn an_empty_threads_table_is_no_sessions() {
        let env = Env::new("codex-empty");
        db(&env, "state_5.sqlite", false);
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!((r.errors, env.count("sessions")), (0, 0));
        assert!(r.note.unwrap().contains("no sessions"));
    }

    #[test]
    fn parses_a_synthetic_thread_and_rollout_and_is_idempotent() {
        let env = Env::new("codex");
        let c = db(&env, "state_5.sqlite", false);
        let path = rollout(&env);
        c.execute(
            "INSERT INTO threads VALUES('th1', ?1, ?2, ?3, '/nonexistent/app', 'Parser work', 'git@github.com:Me/App.git', 'main', 1234, 'gpt-5', 'fix the parser')",
            rusqlite::params![path, (NOW - 3600) * 1000, (NOW - 60) * 1000],
        )
        .unwrap();
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 0, "{:?}", r.samples);
        let (title, turns, tokens, project): (String, i64, i64, String) = env
            .conn
            .query_row(
                "SELECT s.title, s.turns, s.tokens, p.key FROM sessions s JOIN projects p ON p.id=s.project_id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            (title.as_str(), turns, tokens, project.as_str()),
            ("Parser work", 1, 1234, "github.com/me/app")
        );
        let meta: Value = serde_json::from_str(
            &env.conn
                .query_row("SELECT meta FROM sessions", [], |r| r.get::<_, String>(0))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(meta["files_edited"], json!(["src/parser.rs"]));
        assert_eq!(meta["commands"][0]["kind"], json!("test"));
        assert!(!meta.to_string().contains("SECRET"));
        assert!(meta["unverified"].as_str().is_some());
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
            e.conn.query_row("SELECT (SELECT count(*) FROM session_turns)||'/'||(SELECT count(*) FROM events)||'/'||(SELECT meta FROM sessions)", [], |r| r.get(0)).unwrap()
        };
        let before = snap(&env);
        run(&env.ctx(NOW + 60)).unwrap();
        run(&env.ctx(NOW + 120)).unwrap();
        assert_eq!(snap(&env), before);
    }

    #[test]
    fn the_highest_numbered_state_db_wins() {
        let env = Env::new("codex-glob");
        db(&env, "state_5.sqlite", false);
        let c6 = db(&env, "state_6.sqlite", false);
        c6.execute(
            "INSERT INTO threads VALUES('th6', NULL, ?1, ?2, '/nonexistent/x', 'From six', NULL, NULL, NULL, NULL, 'hello')",
            rusqlite::params![(NOW - 3600) * 1000, (NOW - 60) * 1000],
        )
        .unwrap();
        run(&env.ctx(NOW)).unwrap();
        let ids: Vec<String> = env
            .conn
            .prepare("SELECT id FROM sessions")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(ids, ["codex:th6"]);
        let prompt: String = env
            .conn
            .query_row("SELECT text FROM session_turns", [], |r| r.get(0))
            .unwrap();
        assert_eq!(prompt, "hello", "no rollout: the first prompt from the row");
    }

    #[test]
    fn schema_drift_is_a_counted_error_not_a_crash() {
        let env = Env::new("codex-drift");
        db(&env, "state_5.sqlite", true);
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 1);
        assert!(r.samples[0].contains("cwd"), "{:?}", r.samples);
    }
}
