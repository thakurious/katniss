//! Claude Code sessions (PLAN A2.3), which are also T3 Code's Claude threads. One file = one session:
//! `projects/<cwd-slug>/<session-uuid>.jsonl`, with subagents under `<uuid>/subagents/agent-*.jsonl`
//! folded into their parent. Files are read line by line from a byte offset (the biggest is 60 MB) and
//! only complete lines are consumed. Record shapes are in `docs/SOURCES.md`; unknown record types are
//! ignored because they change between versions.
//!
//! The omarchy account directories' `projects` is a symlink to `~/.claude/projects`: directories are
//! deduplicated by real path. The directory does not identify the account (two accounts write into
//! it), so the account comes from the `session-owner` record.

use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use almanac_core::config::DirList;
use almanac_core::redact::redact;
use almanac_core::store::{self, clip, Resolution, Resolver, RunReport};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::sessions::{self, SessionRow};
use crate::{parse_iso, t3, Ctx};

const SOURCE: &str = "claude";
/// Bytes read from one file per run, so a 400 MB backlog doesn't stall the I/O lane; the rest comes
/// on the next run.
const CHUNK: u64 = 48 * 1024 * 1024;

pub fn run(ctx: &Ctx<'_>) -> Result<RunReport, String> {
    let mut report = RunReport::default();
    let db = |e: rusqlite::Error| format!("database: {e}");
    let mut resolver = Resolver::new(&ctx.config.projects.exclude, ctx.now);
    let dirs = projects_dirs(ctx);
    let mut files = 0usize;
    for (label, projects) in &dirs {
        let Ok(rd) = std::fs::read_dir(projects) else {
            continue;
        };
        let mut slugs: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
        slugs.sort();
        for slug in slugs.into_iter().filter(|p| p.is_dir()) {
            for file in session_files(&slug) {
                if ctx.stopping() {
                    return Ok(report);
                }
                files += 1;
                match read_file(ctx, &mut resolver, label, &file, &mut report) {
                    Ok(()) => {}
                    Err(e) => report.error(format!("{}: {e}", file.display())),
                }
            }
        }
    }
    sessions::settle(ctx.conn, ctx.now).map_err(db)?;
    let t3_note = t3::run(ctx, &mut resolver, &mut report).map_err(db)?;
    report.note = Some(match (files, t3_note) {
        (0, Some(t)) => format!("no Claude Code session files; {t}"),
        (0, None) => "no Claude Code session files".into(),
        (n, Some(t)) => format!("{n} session files; {t}"),
        (n, None) => format!("{n} session files"),
    });
    Ok(report)
}

/// `(label, real path of projects/)`, deduplicated.
pub fn projects_dirs(ctx: &Ctx<'_>) -> Vec<(String, PathBuf)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    match &ctx.config.sources.claude_code_dirs {
        DirList::List(l) => candidates.extend(l.iter().map(|d| ctx.paths.expand(d))),
        DirList::Keyword(_) => {
            candidates.push(ctx.paths.home.join(".claude"));
            if let Ok(rd) = std::fs::read_dir(&ctx.paths.home) {
                candidates.extend(
                    rd.filter_map(Result::ok)
                        .filter(|e| e.file_name().to_string_lossy().starts_with(".claude_"))
                        .map(|e| e.path()),
                );
            }
            let accounts = ctx.paths.home.join(".local/state/omarchy/agents/accounts");
            if let Ok(rd) = std::fs::read_dir(accounts) {
                for provider in rd.filter_map(Result::ok) {
                    if let Ok(rd2) = std::fs::read_dir(provider.path()) {
                        candidates.extend(rd2.filter_map(Result::ok).map(|e| e.path()));
                    }
                }
            }
            // Only a directory inside this home counts: a test's temporary home must not pick up the
            // account of the Claude Code session that runs it.
            if let Some(d) = std::env::var_os("CLAUDE_CONFIG_DIR")
                .map(PathBuf::from)
                .filter(|d| d.starts_with(&ctx.paths.home))
            {
                candidates.push(d);
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for c in candidates {
        let projects = c.join("projects");
        let Ok(real) = projects.canonicalize() else {
            continue;
        };
        if real.is_dir() && seen.insert(real.clone()) {
            let label = c
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            out.push((label, real));
        }
    }
    out
}

/// Session files in one `projects/<slug>/` dir: `<uuid>.jsonl` and `<uuid>/subagents/agent-*.jsonl`.
fn session_files(slug: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(slug) else {
        return out;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_file() && p.extension().is_some_and(|e| e == "jsonl") {
            out.push(p);
        } else if p.is_dir() {
            if let Ok(rd) = std::fs::read_dir(p.join("subagents")) {
                let mut subs: Vec<PathBuf> = rd
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|f| f.extension().is_some_and(|e| e == "jsonl"))
                    .collect();
                subs.sort();
                out.extend(subs);
            }
        }
    }
    out
}

/// The session a file belongs to, and whether it is a subagent file.
fn session_of(file: &Path) -> Option<(String, bool)> {
    let stem = file.file_stem()?.to_string_lossy().into_owned();
    if file.parent()?.file_name()? == "subagents" {
        let parent = file
            .parent()?
            .parent()?
            .file_name()?
            .to_string_lossy()
            .into_owned();
        Some((parent, true))
    } else {
        Some((stem, false))
    }
}

/// Everything learned from the new lines of one file.
#[derive(Default)]
struct Acc {
    cwd: Option<String>,
    branch: Option<String>,
    account: Option<String>,
    first_ts: Option<i64>,
    last_ts: Option<i64>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    last_prompt: Option<String>,
    entrypoint: Option<String>,
    model: Option<String>,
    version: Option<String>,
    tokens: i64,
    files_edited: Vec<String>,
    files_read: i64,
    commands: Vec<Value>,
    bash_calls: i64,
    pr_links: Vec<Value>,
    pr_repo: Option<String>,
    turns: Vec<(String, Option<i64>, &'static str, bool, String)>,
    seen_messages: BTreeSet<String>,
}

fn read_file(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    label: &str,
    file: &Path,
    report: &mut RunReport,
) -> Result<(), String> {
    let conn = ctx.conn;
    let db = |e: rusqlite::Error| format!("database: {e}");
    let meta = std::fs::metadata(file).map_err(|e| e.to_string())?;
    let scope = file.to_string_lossy().into_owned();
    let mark = store::watermark(conn, SOURCE, &scope)
        .map_err(db)?
        .and_then(|v| {
            let (a, b) = v.split_once(':')?;
            Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?))
        });
    let start = match mark {
        Some((ino, off)) if ino == meta.ino() && off <= meta.len() => off,
        // Shrunk or replaced: read from 0; turns and events deduplicate by uuid.
        _ => 0,
    };
    if start == meta.len() {
        return Ok(());
    }
    let (session, subagent) = session_of(file).ok_or("unexpected file name")?;
    let mut f = std::fs::File::open(file).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.take(CHUNK)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    let end = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    if end == 0 {
        return Ok(()); // a line still being written
    }
    let mut acc = Acc::default();
    for line in String::from_utf8_lossy(&buf[..end]).lines() {
        if line.trim().is_empty() {
            continue;
        }
        report.seen += 1;
        match serde_json::from_str::<Value>(line) {
            Ok(v) => record(&v, subagent, &mut acc),
            Err(e) => report.error(format!("bad JSON line in {} ({e})", file.display())),
        }
    }

    // Only the main file creates the session; subagent files add their tokens and an agent id.
    let id = format!("claude:{session}");
    let existing: Option<(Option<String>, Option<i64>)> = conn
        .query_row(
            "SELECT cwd, project_id FROM sessions WHERE id=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db)?;
    let cwd = acc
        .cwd
        .clone()
        .or_else(|| existing.as_ref().and_then(|e| e.0.clone()));
    let resolution =
        resolve(conn, resolver, ctx, cwd.as_deref(), acc.pr_repo.as_deref()).map_err(db)?;
    let new_mark = format!("{}:{}", meta.ino(), start + end as u64);
    let project_id = match resolution {
        Resolution::Excluded => {
            // Never collected: nothing stored, and the file isn't read again.
            return store::set_watermark(conn, SOURCE, &scope, &new_mark, ctx.now).map_err(db);
        }
        Resolution::Project { id, .. } => Some(id),
        Resolution::Unfiled => None,
    };
    if cwd
        .as_deref()
        .is_some_and(|c| Path::new(c).starts_with(ctx.paths.llm_runs_dir()))
    {
        // Almanac's own `claude -p` runs (§1.7) are never sessions.
        return store::set_watermark(conn, SOURCE, &scope, &new_mark, ctx.now).map_err(db);
    }
    let title = acc.custom_title.clone().or_else(|| acc.ai_title.clone());
    let meta_json = json!({
        "entrypoint": acc.entrypoint, "model": acc.model, "version": acc.version,
        "custom_title": acc.custom_title, "ai_title": acc.ai_title,
        "last_prompt": acc.last_prompt.as_deref().map(|p| clip(p, 200)),
        "files_edited": acc.files_edited, "files_read": acc.files_read,
        "commands": acc.commands, "bash_calls": acc.bash_calls, "pr_links": acc.pr_links,
        "subagent_files": if subagent { json!([file.file_stem().map(|s| s.to_string_lossy())]) } else { Value::Null },
    });
    conn.execute_batch("BEGIN IMMEDIATE").map_err(db)?;
    let stored = (|| -> rusqlite::Result<u64> {
        let mut n = 0;
        // Tokens are kept per file (the main transcript and each subagent) and summed, so the order
        // the files are read in, and re-reading one from 0, can't double-count.
        let stored_meta: Option<String> = conn
            .query_row("SELECT meta FROM sessions WHERE id=?1", [&id], |r| r.get(0))
            .optional()?
            .flatten();
        let stored_meta: Value = stored_meta
            .and_then(|m| serde_json::from_str(&m).ok())
            .unwrap_or_else(|| json!({}));
        let file_key = file
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let prev_file = if start == 0 {
            0
        } else {
            stored_meta["tokens_by_file"][&file_key]
                .as_i64()
                .unwrap_or(0)
        };
        let mut by_file = stored_meta["tokens_by_file"].clone();
        if !by_file.is_object() {
            by_file = json!({});
        }
        by_file[&file_key] = json!(prev_file + acc.tokens);
        let tokens = Some(
            by_file
                .as_object()
                .map_or(0, |m| m.values().filter_map(Value::as_i64).sum()),
        );
        let mut meta_json = meta_json;
        meta_json["tokens_by_file"] = by_file;
        sessions::upsert(
            conn,
            ctx.clock,
            &SessionRow {
                id: &id,
                tool: "claude",
                account: acc.account.as_deref().or(Some(label)),
                cwd: cwd.as_deref(),
                project_id,
                branch: acc.branch.as_deref(),
                title: title.as_deref(),
                started_at: acc.first_ts,
                last_at: acc.last_ts,
                tokens,
                transcript_ref: (!subagent).then_some(scope.as_str()),
                partial: false,
                meta: meta_json,
            },
        )?;
        if !subagent {
            for (uid, ts, role, fin, text) in &acc.turns {
                if sessions::add_turn(conn, &id, uid, *ts, role, *fin, text)? {
                    n += 1;
                }
            }
            conn.execute(
                "UPDATE sessions SET turns=(SELECT count(*) FROM session_turns WHERE session_id=?1 AND role='user')
                 WHERE id=?1",
                [&id],
            )?;
        }
        store::set_watermark(conn, SOURCE, &scope, &new_mark, ctx.now)?;
        Ok(n)
    })();
    match stored {
        Ok(n) => {
            conn.execute_batch("COMMIT").map_err(db)?;
            report.records += n + u64::from(start == 0 && existing.is_none());
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(db(e))
        }
    }
}

fn resolve(
    conn: &Connection,
    resolver: &mut Resolver,
    ctx: &Ctx<'_>,
    cwd: Option<&str>,
    pr_repo: Option<&str>,
) -> rusqlite::Result<Resolution> {
    if let Some(cwd) = cwd {
        let r = resolver.for_dir(conn, Path::new(cwd))?;
        if r != Resolution::Unfiled {
            return Ok(r);
        }
    }
    // A deleted worktree that was never seen: the session's own PR links name the repo.
    if let Some(repo) = pr_repo {
        let key = format!("github.com/{}", repo.to_ascii_lowercase());
        return resolver.for_key(conn, &key);
    }
    let _ = ctx;
    Ok(Resolution::Unfiled)
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn record(v: &Value, subagent: bool, acc: &mut Acc) {
    let ts = v["timestamp"].as_str().and_then(parse_iso);
    let kind = v["type"].as_str().unwrap_or("");
    let is_message = kind == "user" || kind == "assistant";
    if is_message {
        if let Some(t) = ts {
            acc.first_ts = Some(acc.first_ts.map_or(t, |f| f.min(t)));
            acc.last_ts = Some(acc.last_ts.map_or(t, |l| l.max(t)));
        }
        if !subagent {
            if let Some(c) = v["cwd"].as_str() {
                acc.cwd.get_or_insert_with(|| c.to_string());
            }
            if let Some(b) = v["gitBranch"]
                .as_str()
                .filter(|b| !b.is_empty() && *b != "HEAD")
            {
                acc.branch = Some(b.to_string());
            }
            if let Some(e) = v["entrypoint"].as_str() {
                acc.entrypoint = Some(e.to_string());
            }
            if let Some(e) = v["version"].as_str() {
                acc.version = Some(e.to_string());
            }
        }
    }
    match kind {
        "user" if !subagent && v["isSidechain"] != json!(true) => user(v, ts, acc),
        "assistant" => assistant(v, ts, subagent, acc),
        "custom-title" => {
            acc.custom_title = v["customTitle"].as_str().map(|t| clip(t, 200).to_string());
        }
        "ai-title" => {
            acc.ai_title = v["aiTitle"].as_str().map(|t| clip(t, 200).to_string());
        }
        "last-prompt" => {
            acc.last_prompt = v["lastPrompt"].as_str().map(|p| redact(clip(p, 400)).text);
        }
        "session-owner" => {
            acc.account = v["accountUuid"].as_str().map(str::to_string);
        }
        "pr-link" => {
            let (n, url, repo) = (
                &v["prNumber"],
                v["prUrl"].as_str(),
                v["prRepository"].as_str(),
            );
            if !n.is_null() {
                acc.pr_links
                    .push(json!({"number": n, "url": url, "repo": repo}));
            }
            if let Some(r) = repo {
                acc.pr_repo.get_or_insert_with(|| r.to_string());
            }
        }
        _ => {}
    }
}

fn user(v: &Value, ts: Option<i64>, acc: &mut Acc) {
    // Tool results and injected context are `user` records too.
    if !v["toolUseResult"].is_null()
        || v["isMeta"] == json!(true)
        || v["isCompactSummary"] == json!(true)
    {
        return;
    }
    let content = &v["message"]["content"];
    if let Value::Array(blocks) = content {
        if blocks.iter().any(|b| b["type"] == "tool_result") {
            return;
        }
    }
    let text = text_of(content);
    let t = text.trim();
    if t.is_empty() || t.starts_with("<system-reminder>") || t.starts_with("<local-command-") {
        return;
    }
    if let Some(uid) = v["uuid"].as_str() {
        acc.turns.push((uid.to_string(), ts, "user", false, text));
    }
}

fn assistant(v: &Value, ts: Option<i64>, subagent: bool, acc: &mut Acc) {
    let msg = &v["message"];
    // Usage repeats on every block of one message; count it once.
    let mid = msg["id"].as_str().unwrap_or_default();
    if mid.is_empty() || acc.seen_messages.insert(mid.to_string()) {
        let u = &msg["usage"];
        acc.tokens +=
            u["input_tokens"].as_i64().unwrap_or(0) + u["output_tokens"].as_i64().unwrap_or(0);
    }
    if subagent || v["isSidechain"] == json!(true) {
        return;
    }
    if let Some(m) = msg["model"].as_str().filter(|m| !m.starts_with('<')) {
        acc.model = Some(m.to_string());
    }
    let Some(blocks) = msg["content"].as_array() else {
        return;
    };
    for b in blocks {
        match b["type"].as_str() {
            Some("tool_use") => tool_use(b, acc),
            Some("text") => {}
            _ => {}
        }
    }
    let text = text_of(&msg["content"]);
    if text.trim().is_empty() {
        return;
    }
    let stop = msg["stop_reason"].as_str();
    let fin = matches!(stop, Some("end_turn" | "stop_sequence"));
    if let Some(uid) = v["uuid"].as_str() {
        acc.turns
            .push((uid.to_string(), ts, "assistant", fin, text));
    }
}

fn tool_use(b: &Value, acc: &mut Acc) {
    let input = &b["input"];
    match b["name"].as_str().unwrap_or("") {
        // Only the path: the content written is never stored.
        "Edit" | "Write" | "MultiEdit" => {
            if let Some(p) = input["file_path"].as_str() {
                push_unique(&mut acc.files_edited, p);
            }
        }
        "NotebookEdit" => {
            if let Some(p) = input["notebook_path"].as_str() {
                push_unique(&mut acc.files_edited, p);
            }
        }
        "Read" => acc.files_read += 1,
        "Bash" => {
            acc.bash_calls += 1;
            if let Some(e) = input["command"].as_str().and_then(sessions::command_entry) {
                if !acc.commands.contains(&e) {
                    acc.commands.push(e);
                }
            }
        }
        _ => {}
    }
}

fn push_unique(list: &mut Vec<String>, p: &str) {
    if !list.iter().any(|x| x == p) {
        list.push(p.to_string());
    }
}

/// Last-write times of session files in the window (and the oldest file's), for the backfill dry run.
pub fn session_times(ctx: &Ctx<'_>, since: i64) -> (Vec<i64>, Option<i64>) {
    let mut times = Vec::new();
    let mut oldest: Option<i64> = None;
    for (_, projects) in projects_dirs(ctx) {
        let Ok(rd) = std::fs::read_dir(&projects) else {
            continue;
        };
        for slug in rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_dir())
        {
            let Ok(files) = std::fs::read_dir(&slug) else {
                continue;
            };
            for f in files.filter_map(Result::ok).map(|e| e.path()) {
                if f.extension().is_some_and(|e| e == "jsonl") {
                    if let Ok(m) = std::fs::metadata(&f) {
                        let t = m.mtime();
                        oldest = Some(oldest.map_or(t, |o| o.min(t)));
                        if t >= since {
                            times.push(t);
                        }
                    }
                }
            }
        }
    }
    (times, oldest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Env};
    use almanac_core::config::DirList;

    const NOW: i64 = 1_795_089_600; // 2026-11-19 ~12:00 UTC
    const SID: &str = "11111111-2222-3333-4444-555555555555";

    fn setup(name: &str) -> (Env, PathBuf) {
        let mut env = Env::new(name);
        let dir = env.home().join(".claude");
        env.config.sources.claude_code_dirs =
            DirList::List(vec![dir.to_string_lossy().into_owned()]);
        let slug = dir.join("projects/-home-x-app");
        (env, slug)
    }

    fn ln(v: Value) -> String {
        format!("{v}\n")
    }

    fn fixture(cwd: &str) -> String {
        let ts = |m: u32| format!("2026-11-19T10:{m:02}:00.000Z");
        let mut s = String::new();
        // The first lines are not messages (SOURCES.md): title, mode.
        s += &ln(json!({"type":"custom-title","customTitle":"Fix the login","sessionId":SID}));
        s += &ln(json!({"type":"mode","mode":"default"}));
        s += &ln(json!({"type":"session-owner","accountUuid":"acct-1","organizationUuid":"org-1"}));
        s += &ln(
            json!({"type":"user","uuid":"u1","timestamp":ts(0),"cwd":cwd,"gitBranch":"feature/login","entrypoint":"t3-code","version":"2.1.311","isSidechain":false,
            "message":{"role":"user","content":"please fix login; token ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"}}),
        );
        s += &ln(
            json!({"type":"assistant","uuid":"a1","timestamp":ts(1),"cwd":cwd,"isSidechain":false,
            "message":{"id":"m1","model":"claude-sonnet-5-5","stop_reason":"tool_use","usage":{"input_tokens":10,"output_tokens":5},
              "content":[{"type":"thinking","thinking":"hmm"},{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"/home/x/app/src/login.rs","old_string":"SECRETOLD","new_string":"SECRETNEW"}}]}}),
        );
        s += &ln(
            json!({"type":"user","uuid":"u2","timestamp":ts(2),"cwd":cwd,"toolUseResult":{"ok":true},
            "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"done"}]}}),
        );
        s += &ln(
            json!({"type":"assistant","uuid":"a2","timestamp":ts(3),"cwd":cwd,"isSidechain":false,
            "message":{"id":"m2","model":"claude-sonnet-5-5","stop_reason":"tool_use","usage":{"input_tokens":20,"output_tokens":7},
              "content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cargo test -p login"}},
                         {"type":"tool_use","id":"t3","name":"Bash","input":{"command":"git commit -m login"}},
                         {"type":"tool_use","id":"t4","name":"Read","input":{"file_path":"/home/x/app/.env"}}]}}),
        );
        s += &ln(
            json!({"type":"assistant","uuid":"a3","timestamp":ts(4),"cwd":cwd,"isSidechain":false,
            "message":{"id":"m3","model":"claude-sonnet-5-5","stop_reason":"end_turn","usage":{"input_tokens":3,"output_tokens":4},
              "content":[{"type":"text","text":"Fixed it: the redirect was wrong."}]}}),
        );
        s += &ln(
            json!({"type":"user","uuid":"u3","timestamp":ts(5),"cwd":cwd,"isMeta":true,"message":{"role":"user","content":"<system-reminder>x</system-reminder>"}}),
        );
        s += &ln(
            json!({"type":"pr-link","prNumber":7,"prUrl":"https://github.com/Owner/Repo/pull/7","prRepository":"Owner/Repo"}),
        );
        s += &ln(json!({"type":"ai-title","aiTitle":"Login fix"}));
        s += &ln(json!({"type":"future-record-kind","x":1}));
        s
    }

    #[test]
    fn parses_a_session_end_to_end_and_a_second_run_changes_nothing() {
        let (env, slug) = setup("parse");
        let cwd = env.home().join("app");
        std::fs::create_dir_all(&cwd).unwrap(); // not a repo: Unfiled
        write(
            &slug.join(format!("{SID}.jsonl")),
            &fixture(cwd.to_str().unwrap()),
        );
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 0, "{:?}", r.samples);
        let (id, title, branch, turns, tokens, settled, account, project): (String, String, String, i64, i64, i64, String, Option<i64>) = env
            .conn
            .query_row(
                "SELECT id, title, branch, turns, tokens, settled, account, project_id FROM sessions",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
            )
            .unwrap();
        assert_eq!(id, format!("claude:{SID}"));
        assert_eq!(title, "Fix the login", "custom title beats the AI title");
        assert_eq!(
            (branch.as_str(), turns, tokens),
            ("feature/login", 1, 10 + 5 + 20 + 7 + 3 + 4)
        );
        assert_eq!(settled, 1);
        assert_eq!(account, "acct-1");
        // The cwd isn't a repo, but the session's own PR link names one.
        assert!(project.is_some());
        let prompt: String = env
            .conn
            .query_row(
                "SELECT text FROM session_turns WHERE role='user'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            prompt.contains("please fix login") && !prompt.contains("ghp_"),
            "{prompt}"
        );
        let finals: i64 = env
            .conn
            .query_row(
                "SELECT count(*) FROM session_turns WHERE role='assistant' AND final=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(finals, 1);
        let meta: Value = serde_json::from_str(
            &env.conn
                .query_row("SELECT meta FROM sessions", [], |r| r.get::<_, String>(0))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(meta["files_edited"], json!(["/home/x/app/src/login.rs"]));
        assert_eq!(meta["entrypoint"], json!("t3-code"));
        assert_eq!(meta["files_read"], json!(1));
        let kinds: Vec<&str> = meta["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["test", "commit"]);
        assert_eq!(meta["pr_links"][0]["repo"], json!("Owner/Repo"));
        assert!(
            !meta.to_string().contains("SECRET"),
            "edited text is never stored"
        );
        let events: i64 = env
            .conn
            .query_row(
                "SELECT count(*) FROM events WHERE kind='session'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(events, 1);

        // Idempotence.
        let snapshot = |e: &Env| -> String {
            e.conn.query_row(
                "SELECT (SELECT count(*) FROM session_turns)||'/'||(SELECT tokens FROM sessions)||'/'||(SELECT count(*) FROM events)||'/'||(SELECT meta FROM sessions)",
                [], |r| r.get(0)).unwrap()
        };
        let before = snapshot(&env);
        let r2 = run(&env.ctx(NOW + 60)).unwrap();
        assert_eq!(snapshot(&env), before);
        assert_eq!(r2.records, 0);
    }

    #[test]
    fn appended_lines_are_read_incrementally_and_a_half_line_waits() {
        let (env, slug) = setup("incr");
        let cwd = env.home().join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        let file = slug.join(format!("{SID}.jsonl"));
        let full = fixture(cwd.to_str().unwrap());
        let cut = full.len() - 20;
        write(&file, &full[..cut]); // ends mid-line
        run(&env.ctx(NOW)).unwrap();
        let mark1 = store::watermark(&env.conn, SOURCE, &file.to_string_lossy())
            .unwrap()
            .unwrap();
        assert!(
            mark1.ends_with(&format!(":{}", full[..cut].rfind('\n').unwrap() + 1)),
            "{mark1}"
        );
        write(&file, &full);
        run(&env.ctx(NOW + 30)).unwrap();
        let mark2 = store::watermark(&env.conn, SOURCE, &file.to_string_lossy())
            .unwrap()
            .unwrap();
        assert!(mark2.ends_with(&format!(":{}", full.len())));
        assert_eq!(
            env.count("session_turns"),
            2,
            "the prompt and the final answer"
        );
    }

    #[test]
    fn a_shrunk_file_resets_the_watermark_without_duplicates() {
        let (env, slug) = setup("shrink");
        let cwd = env.home().join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        let file = slug.join(format!("{SID}.jsonl"));
        let full = fixture(cwd.to_str().unwrap());
        write(&file, &full);
        run(&env.ctx(NOW)).unwrap();
        let turns = env.count("session_turns");
        // Rewritten shorter (first 5 lines only): offset > size, so it restarts from 0.
        let short: String = full.lines().take(5).map(|l| format!("{l}\n")).collect();
        write(&file, &short);
        run(&env.ctx(NOW + 30)).unwrap();
        assert_eq!(
            env.count("session_turns"),
            turns,
            "nothing doubled, nothing deleted"
        );
        assert_eq!(env.count("sessions"), 1);
        let tokens: i64 = env
            .conn
            .query_row("SELECT tokens FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tokens, 15, "the re-read main transcript sets the total");
    }

    #[test]
    fn garbage_lines_are_skipped_counted_and_over_20_percent_posts_the_inbox_item() {
        let (env, slug) = setup("garbage");
        let cwd = env.home().join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        let mut text = String::new();
        for i in 0..4 {
            text += &ln(
                json!({"type":"user","uuid":format!("u{i}"),"timestamp":"2026-11-19T10:00:00Z","cwd":cwd,"message":{"content":"hello"}}),
            );
        }
        for _ in 0..3 {
            text += "{this is not json\n";
        }
        write(&slug.join(format!("{SID}.jsonl")), &text);
        let src = crate::source("claude").unwrap();
        let r = crate::run_recorded(src, &env.ctx(NOW)).unwrap();
        assert_eq!((r.seen, r.errors), (7, 3));
        assert_eq!(env.count("session_turns"), 4, "the good lines are kept");
        let title: String = env
            .conn
            .query_row(
                "SELECT title FROM inbox WHERE key='collector-format:claude'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(title.contains("claude"), "{title}");
    }

    #[test]
    fn subagent_files_fold_into_the_parent_and_add_no_turns() {
        let (env, slug) = setup("sub");
        let cwd = env.home().join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        write(
            &slug.join(format!("{SID}.jsonl")),
            &fixture(cwd.to_str().unwrap()),
        );
        let sub = ln(
            json!({"type":"assistant","uuid":"s1","timestamp":"2026-11-19T10:02:30Z","isSidechain":true,
            "message":{"id":"sm1","usage":{"input_tokens":100,"output_tokens":50},"content":[{"type":"text","text":"sub answer"}]}}),
        );
        write(&slug.join(format!("{SID}/subagents/agent-abc.jsonl")), &sub);
        run(&env.ctx(NOW)).unwrap();
        assert_eq!(env.count("sessions"), 1);
        let (tokens, turns): (i64, i64) = env
            .conn
            .query_row("SELECT tokens, turns FROM sessions", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(tokens, 49 + 150, "subagent tokens count toward the parent");
        assert_eq!(turns, 1);
        let meta: Value = serde_json::from_str(
            &env.conn
                .query_row("SELECT meta FROM sessions", [], |r| r.get::<_, String>(0))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(meta["subagent_files"], json!(["agent-abc"]));
    }

    #[test]
    fn symlinked_projects_dirs_are_read_once_and_llm_runs_are_ignored() {
        let mut env = Env::new("links");
        env.config.sources.claude_code_dirs = DirList::Keyword("auto".into());
        let real = env.home().join(".claude/projects/-home-x-app");
        let cwd = env.home().join("app");
        std::fs::create_dir_all(&cwd).unwrap();
        write(
            &real.join(format!("{SID}.jsonl")),
            &fixture(cwd.to_str().unwrap()),
        );
        let account = env
            .home()
            .join(".local/state/omarchy/agents/accounts/claude/personal");
        std::fs::create_dir_all(&account).unwrap();
        std::os::unix::fs::symlink(
            env.home().join(".claude/projects"),
            account.join("projects"),
        )
        .unwrap();
        let dirs = projects_dirs(&env.ctx(NOW));
        assert_eq!(dirs.len(), 1, "{dirs:?}");
        // Almanac's own runs.
        let runs = env.paths.llm_runs_dir();
        std::fs::create_dir_all(&runs).unwrap();
        write(
            &real.join("-llm/22222222-2222-2222-2222-222222222222.jsonl"),
            &ln(
                json!({"type":"user","uuid":"x","timestamp":"2026-11-19T10:00:00Z","cwd":runs,"message":{"content":"summarize"}}),
            ),
        );
        run(&env.ctx(NOW)).unwrap();
        assert_eq!(env.count("sessions"), 1);
    }

    fn init_repo(dir: &Path, origin: &str) {
        std::fs::create_dir_all(dir).unwrap();
        for args in [vec!["init", "-q"], vec!["remote", "add", "origin", origin]] {
            assert!(std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap()
                .success());
        }
    }

    #[test]
    fn excluded_sessions_are_never_stored_and_not_read_again() {
        let (mut env, slug) = setup("excl");
        let repo = env.home().join("Projects/secret");
        init_repo(&repo, "https://github.com/Me/Secret.git");
        let file = slug.join(format!("{SID}.jsonl"));
        write(&file, &fixture(repo.to_str().unwrap()));
        env.config.projects.exclude = vec!["github.com/me/secret".into()];
        run(&env.ctx(NOW)).unwrap();
        assert_eq!(env.count("sessions"), 0);
        assert_eq!(env.count("session_turns"), 0);
        assert_eq!(env.count("events"), 0);
        assert!(store::watermark(&env.conn, SOURCE, &file.to_string_lossy())
            .unwrap()
            .is_some());
    }

    #[test]
    fn a_session_in_a_repo_gets_that_projects_key() {
        let (env, slug) = setup("incl");
        let repo = env.home().join("Projects/open");
        init_repo(&repo, "https://github.com/Me/Open.git");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        write(
            &slug.join(format!("{SID}.jsonl")),
            &fixture(repo.join("src").to_str().unwrap()),
        );
        run(&env.ctx(NOW)).unwrap();
        let key: String = env
            .conn
            .query_row(
                "SELECT p.key FROM sessions s JOIN projects p ON p.id=s.project_id",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(key, "github.com/me/open");
    }

    #[test]
    fn a_deleted_worktree_session_falls_back_to_its_pr_link_repo() {
        let (env, slug) = setup("prlink");
        write(
            &slug.join(format!("{SID}.jsonl")),
            &fixture("/gone/worktrees/app/feature"),
        );
        run(&env.ctx(NOW)).unwrap();
        let key: String = env
            .conn
            .query_row(
                "SELECT p.key FROM sessions s JOIN projects p ON p.id=s.project_id",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(key, "github.com/owner/repo");
    }

    #[test]
    fn no_session_files_is_a_note_not_an_error() {
        let (env, _) = setup("none");
        let r = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r.errors, 0);
        assert_eq!(r.note.as_deref(), Some("no Claude Code session files"));
    }
}
