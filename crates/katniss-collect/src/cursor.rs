//! Cursor agent chats (PLAN A2.6): `~/.cursor/chats/<hash>/<uuid>/{meta.json, store.db}`.
//! `store.db` holds JSON message blobs `{role, content}` plus a binary tree that isn't decoded, so
//! every Cursor session is marked `partial`: prompts, answers and tool paths are real, but ordering
//! follows storage order and there are no per-message times (the chat's own start/update times are
//! used). The `meta` row carries a blob encryption key: only `name`, `lastUsedModel` and `mode` are
//! ever extracted from it (a typed parse that drops every other field), and it is never logged.
//! Nothing has been written to these folders since 2026-09-28, so this is mostly history.

use std::path::{Path, PathBuf};

use katniss_core::store::{self, Resolution, Resolver, RunReport};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::sessions::{self, SessionRow};
use crate::{open_ro, Ctx};

const SOURCE: &str = "cursor";

#[derive(Deserialize)]
struct ChatMeta {
    #[serde(rename = "createdAtMs")]
    created_ms: Option<i64>,
    #[serde(rename = "updatedAtMs")]
    updated_ms: Option<i64>,
    #[serde(rename = "hasConversation")]
    has_conversation: Option<bool>,
    cwd: Option<String>,
}

/// The only fields read from the hex-encoded `meta` JSON; serde skips (and never keeps) the rest,
/// including `blobEncryptionKey`.
#[derive(Deserialize, Default)]
struct StoreMeta {
    name: Option<String>,
    #[serde(rename = "lastUsedModel")]
    last_used_model: Option<String>,
    mode: Option<String>,
}

pub fn run(ctx: &Ctx<'_>) -> Result<RunReport, String> {
    let mut report = RunReport::default();
    let root = ctx.paths.home.join(".cursor/chats");
    if !root.is_dir() {
        report.note = Some("no Cursor chats".into());
        return Ok(report);
    }
    let mut resolver = Resolver::new(&ctx.config.projects.exclude, ctx.now);
    let mut chats = 0;
    for dir in chat_dirs(&root) {
        if ctx.stopping() {
            break;
        }
        chats += 1;
        match chat(ctx, &mut resolver, &dir, &mut report) {
            Ok(()) => {}
            Err(e) => report.error(format!("{}: {e}", dir.display())),
        }
    }
    sessions::settle(ctx.conn, ctx.now).map_err(|e| e.to_string())?;
    report.note = Some(format!(
        "{chats} chats, sessions marked partial (binary tree not decoded)"
    ));
    Ok(report)
}

fn chat_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(hashes) = std::fs::read_dir(root) else {
        return out;
    };
    for h in hashes
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
    {
        if let Ok(chats) = std::fs::read_dir(&h) {
            out.extend(
                chats
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.is_dir()),
            );
        }
    }
    out.sort();
    out
}

fn chat(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    dir: &Path,
    report: &mut RunReport,
) -> Result<(), String> {
    let conn = ctx.conn;
    let db = |e: rusqlite::Error| format!("database: {e}");
    let uuid = dir
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    report.seen += 1;
    // Some chats have a `store.db` but no `meta.json`: no cwd and no times, so the store's own file
    // time stands in and the session stays Unfiled.
    let meta: ChatMeta = match std::fs::read_to_string(dir.join("meta.json")) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("meta.json: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let ms = std::fs::metadata(dir.join("store.db"))
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
            ChatMeta {
                created_ms: Some(ms),
                updated_ms: Some(ms),
                has_conversation: None,
                cwd: None,
            }
        }
        Err(e) => return Err(format!("meta.json: {e}")),
    };
    if meta.has_conversation == Some(false) || !dir.join("store.db").is_file() {
        return Ok(());
    }
    let updated = meta.updated_ms.or(meta.created_ms).unwrap_or(0);
    let scope = format!("chat:{uuid}");
    let stamp = updated.to_string();
    if store::watermark(conn, SOURCE, &scope)
        .map_err(db)?
        .as_deref()
        == Some(stamp.as_str())
    {
        return Ok(());
    }
    // Older than the window and never collected: leave it for a backfill with a wider window.
    if updated / 1000 < ctx.since()
        && store::watermark(conn, SOURCE, &scope)
            .map_err(db)?
            .is_none()
    {
        return Ok(());
    }
    let project_id = match meta.cwd.as_deref() {
        Some(c) => match resolver.for_dir(conn, Path::new(c)).map_err(db)? {
            Resolution::Excluded => {
                return store::set_watermark(conn, SOURCE, &scope, &stamp, ctx.now).map_err(db);
            }
            Resolution::Project { id, .. } => Some(id),
            Resolution::Unfiled => None,
        },
        None => None,
    };
    let src = open_ro(&dir.join("store.db")).map_err(|e| format!("store.db: {e}"))?;
    let store_meta = store_meta(&src).unwrap_or_default();
    let blobs = messages(&src).map_err(|e| format!("blobs: {e}"))?;
    let id = format!("cursor:{uuid}");
    let mut files: Vec<String> = Vec::new();
    let mut commands: Vec<Value> = Vec::new();
    let mut turns: Vec<(String, &'static str, bool, String)> = Vec::new();
    for (i, (bid, v)) in blobs.iter().enumerate() {
        let role = v["role"].as_str().unwrap_or("");
        match role {
            "user" => {
                let text = user_text(&v["content"]);
                if !text.trim().is_empty() {
                    turns.push((bid.clone(), "user", false, text));
                }
            }
            "assistant" => {
                let mut text = String::new();
                for c in v["content"].as_array().into_iter().flatten() {
                    match c["type"].as_str() {
                        Some("text") => {
                            text.push_str(c["text"].as_str().unwrap_or(""));
                            text.push('\n');
                        }
                        Some("tool-call") => tool(c, &mut files, &mut commands),
                        _ => {}
                    }
                }
                if let Value::String(s) = &v["content"] {
                    text.push_str(s);
                }
                if !text.trim().is_empty() {
                    let next_is_user = blobs.get(i + 1).is_none_or(|n| n.1["role"] == "user");
                    turns.push((bid.clone(), "assistant", next_is_user, text));
                }
            }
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
                tool: "cursor",
                cwd: meta.cwd.as_deref(),
                project_id,
                title: store_meta.name.as_deref().filter(|t| !t.is_empty()),
                started_at: meta.created_ms.map(|m| m / 1000),
                last_at: Some(updated / 1000),
                transcript_ref: Some("cursor store.db (JSON blobs)"),
                partial: true,
                meta: json!({
                    "model": store_meta.last_used_model, "mode": store_meta.mode,
                    "files_edited": files, "commands": commands, "partial_reason": "binary conversation tree not decoded",
                }),
                ..SessionRow::default()
            },
        )?;
        for (uid, role, fin, text) in &turns {
            if sessions::add_turn(conn, &id, uid, Some(updated / 1000), role, *fin, text)? {
                n += 1;
            }
        }
        conn.execute(
            "UPDATE sessions SET turns=(SELECT count(*) FROM session_turns WHERE session_id=?1 AND role='user')
             WHERE id=?1",
            [&id],
        )?;
        store::set_watermark(conn, SOURCE, &scope, &stamp, ctx.now)?;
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

/// `name`, `lastUsedModel`, `mode` from the hex-encoded JSON in `meta`. Nothing else is kept.
fn store_meta(src: &Connection) -> Option<StoreMeta> {
    let hex: String = src
        .query_row("SELECT value FROM meta LIMIT 1", [], |r| r.get(0))
        .ok()?;
    let bytes = unhex(hex.trim())?;
    serde_json::from_slice(&bytes).ok()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// JSON blobs that look like messages, in storage order. Binary blobs (the tree) are skipped.
fn messages(src: &Connection) -> rusqlite::Result<Vec<(String, Value)>> {
    let mut s = src.prepare("SELECT id, data FROM blobs ORDER BY rowid")?;
    let rows = s.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    let mut out = Vec::new();
    for r in rows {
        let (id, data) = r?;
        if data.first() != Some(&b'{') {
            continue;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&data) {
            if v["role"].is_string() {
                out.push((id, v));
            }
        }
    }
    Ok(out)
}

/// The user's own words: Cursor wraps them in `<user_query>…</user_query>` after injected context.
fn user_text(content: &Value) -> String {
    let raw = match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    match (raw.find("<user_query>"), raw.rfind("</user_query>")) {
        (Some(a), Some(b)) if b > a => raw[a + "<user_query>".len()..b].trim().to_string(),
        _ => {
            // Injected context with no query (system-ish): not a prompt.
            if raw.trim_start().starts_with('<') {
                String::new()
            } else {
                raw
            }
        }
    }
}

fn tool(c: &Value, files: &mut Vec<String>, commands: &mut Vec<Value>) {
    let name = c["toolName"].as_str().unwrap_or("");
    let args = &c["args"];
    match name {
        "StrReplace" | "Write" | "Edit" | "EditFile" | "MultiEdit" => {
            if let Some(p) = args["path"].as_str().or_else(|| args["file_path"].as_str()) {
                if !files.iter().any(|f| f == p) {
                    files.push(p.to_string());
                }
            }
        }
        "Shell" => {
            if let Some(e) = args["command"].as_str().and_then(sessions::command_entry) {
                if !commands.contains(&e) {
                    commands.push(e);
                }
            }
        }
        _ => {}
    }
}

/// Update times of chats in the window, for the backfill dry run.
pub fn session_times(ctx: &Ctx<'_>, since: i64) -> Vec<i64> {
    let root = ctx.paths.home.join(".cursor/chats");
    chat_dirs(&root)
        .iter()
        .filter_map(|d| {
            let m: ChatMeta =
                serde_json::from_str(&std::fs::read_to_string(d.join("meta.json")).ok()?).ok()?;
            (m.has_conversation != Some(false))
                .then(|| m.updated_ms.or(m.created_ms).unwrap_or(0) / 1000)
        })
        .filter(|t| *t >= since)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Env};

    const NOW: i64 = 1_795_089_600;

    fn hex(s: &str) -> String {
        s.bytes().map(|b| format!("{b:02x}")).collect()
    }

    fn chat_fixture(env: &Env, uuid: &str, updated_ms: i64) -> PathBuf {
        let dir = env.home().join(format!(".cursor/chats/hash1/{uuid}"));
        write(
            &dir.join("meta.json"),
            &json!({"schemaVersion": 1, "createdAtMs": updated_ms - 600_000, "updatedAtMs": updated_ms, "hasConversation": true, "cwd": "/nonexistent/app"}).to_string(),
        );
        let c = Connection::open(dir.join("store.db")).unwrap();
        c.execute_batch("CREATE TABLE blobs(id TEXT PRIMARY KEY, data BLOB); CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);").unwrap();
        let meta = json!({"agentId": "a", "latestRootBlobId": "root", "name": "Add spinner", "mode": "agent",
                          "lastUsedModel": "composer-1", "createdAt": 1, "blobEncryptionKey": "TOPSECRETKEYMATERIAL"});
        c.execute("INSERT INTO meta VALUES('0', ?1)", [hex(&meta.to_string())])
            .unwrap();
        let put = |id: &str, v: Value| {
            c.execute(
                "INSERT INTO blobs VALUES(?1, ?2)",
                rusqlite::params![id, v.to_string().into_bytes()],
            )
            .unwrap();
        };
        put("b1", json!({"role": "system", "content": "you are cursor"}));
        put(
            "b2",
            json!({"role": "user", "content": [{"type": "text", "text": "<user_info>os</user_info>\n<user_query>\nadd a spinner, token ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8\n</user_query>"}]}),
        );
        put(
            "b3",
            json!({"role": "assistant", "content": [{"type": "reasoning", "text": "hm"},
            {"type": "tool-call", "toolName": "StrReplace", "args": {"path": "/nonexistent/app/spin.rs", "old_string": "SECRETOLD"}},
            {"type": "tool-call", "toolName": "Shell", "args": {"command": "cargo test"}}]}),
        );
        put(
            "b4",
            json!({"role": "tool", "content": [{"type": "tool-result", "result": "ok"}]}),
        );
        put(
            "b5",
            json!({"role": "assistant", "content": [{"type": "text", "text": "Added the spinner."}]}),
        );
        // The binary tree: not JSON.
        c.execute(
            "INSERT INTO blobs VALUES('root', ?1)",
            [vec![0x0au8, 0x20, 0xff, 0x00, 0x7b]],
        )
        .unwrap();
        dir
    }

    #[test]
    fn reads_json_blobs_marks_partial_and_never_keeps_the_key() {
        let env = Env::new("cursor");
        chat_fixture(&env, "chat-1", (NOW - 3600) * 1000);
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 0, "{:?}", r.samples);
        let (title, partial, turns, model, meta): (String, bool, i64, String, String) = env
            .conn
            .query_row(
                "SELECT title, partial, turns, json_extract(meta,'$.model'), meta FROM sessions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            (title.as_str(), partial, turns, model.as_str()),
            ("Add spinner", true, 1, "composer-1")
        );
        assert!(
            !meta.contains("TOPSECRET") && !meta.contains("SECRETOLD"),
            "{meta}"
        );
        let prompt: String = env
            .conn
            .query_row(
                "SELECT text FROM session_turns WHERE role='user'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            prompt.starts_with("add a spinner")
                && !prompt.contains("user_info")
                && !prompt.contains("ghp_"),
            "{prompt}"
        );
        let all: String = env
            .conn
            .query_row("SELECT group_concat(text) FROM session_turns", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(!all.contains("TOPSECRET"));
        let files: Value = env
            .conn
            .query_row(
                "SELECT json_extract(meta,'$.files_edited') FROM sessions",
                [],
                |r| r.get::<_, String>(0),
            )
            .map(|s| serde_json::from_str(&s).unwrap())
            .unwrap();
        assert_eq!(files, json!(["/nonexistent/app/spin.rs"]));
        assert!(r.note.unwrap().contains("partial"));

        let snap = |e: &Env| -> String {
            e.conn.query_row("SELECT (SELECT count(*) FROM session_turns)||'/'||(SELECT count(*) FROM events)||'/'||(SELECT meta FROM sessions)", [], |r| r.get(0)).unwrap()
        };
        let before = snap(&env);
        run(&env.ctx(NOW + 60)).unwrap();
        run(&env.ctx(NOW + 120)).unwrap();
        assert_eq!(snap(&env), before);
    }

    #[test]
    fn old_chats_outside_the_window_and_empty_ones_are_skipped() {
        let env = Env::new("cursor-old");
        chat_fixture(&env, "old", (NOW - 100 * 86_400) * 1000);
        let dir = chat_fixture(&env, "empty", (NOW - 60) * 1000);
        write(
            &dir.join("meta.json"),
            &json!({"createdAtMs": 1, "updatedAtMs": (NOW - 60) * 1000, "hasConversation": false, "cwd": "/x"}).to_string(),
        );
        run(&env.ctx(NOW)).unwrap();
        assert_eq!(env.count("sessions"), 0);
        // The backfill (a larger window) does take the old one.
        let mut c = env.ctx(NOW);
        c.days = 365;
        run(&c).unwrap();
        assert_eq!(env.count("sessions"), 1);
    }

    #[test]
    fn a_broken_meta_file_is_one_error_and_the_others_still_load() {
        let env = Env::new("cursor-bad");
        chat_fixture(&env, "good", (NOW - 60) * 1000);
        write(
            &env.home().join(".cursor/chats/hash1/bad/meta.json"),
            "{nope",
        );
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 1);
        assert_eq!(env.count("sessions"), 1);
    }

    #[test]
    fn a_chat_without_meta_json_is_collected_unfiled() {
        let env = Env::new("cursor-nometa");
        let dir = chat_fixture(&env, "nometa", (NOW - 60) * 1000);
        std::fs::remove_file(dir.join("meta.json")).unwrap();
        // The store.db file time (now) is outside the fixed NOW; widen the window to take it.
        let mut c = env.ctx(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64,
        );
        c.days = 7;
        let r = run(&c).unwrap();
        assert_eq!(r.errors, 0, "{:?}", r.samples);
        let (n, project): (i64, Option<i64>) = env
            .conn
            .query_row("SELECT count(*), max(project_id) FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((n, project), (1, None));
    }

    #[test]
    fn missing_chats_dir_is_a_note() {
        let env = Env::new("cursor-none");
        assert_eq!(
            run(&env.ctx(NOW)).unwrap().note.as_deref(),
            Some("no Cursor chats")
        );
    }

    #[test]
    fn hex_decoding() {
        assert_eq!(unhex("7b7d"), Some(b"{}".to_vec()));
        assert_eq!(unhex("7b7"), None);
        assert_eq!(unhex("zz"), None);
    }
}
