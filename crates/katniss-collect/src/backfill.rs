//! `katniss backfill` (PLAN A2.8). The dry run says what importing the last N days would cost, counted
//! from the sources themselves and never stored. The real run (`start`) widens the window of every
//! collector: it clears the watermarks that only a first run honours and sets a per-source flag
//! `backfill.days.<source>` in `meta`; the daemon's collect job reads the flag, runs with that many days
//! and clears the flag after a complete run. Everything stored is deduplicated by its source
//! reference, so a repeated or interrupted backfill changes nothing twice. The summaries and grouping
//! that follow are the A3 jobs, paced by the usage guard.

use std::collections::BTreeSet;

use katniss_core::config::Config;
use rusqlite::{params, Connection};

use crate::{claude, codex, cursor, git, opencode, screenshots, t3, Ctx, SOURCES};

/// Session summaries per `claude -p` call (PLAN §1.7: up to 10 per batched call).
pub const SESSIONS_PER_CALL: usize = 10;
/// Seconds one Haiku call takes, and how many run at once (PLAN §1.4), for the duration estimate.
const HAIKU_SECS: usize = 38; // measured in A3: a 10-session summary call
const HAIKU_PARALLEL: usize = 1;
const SONNET_SECS: usize = 30;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Estimate {
    pub days: u32,
    pub since: i64,
    pub repos: usize,
    pub commits: usize,
    pub prs: usize,
    /// `(source, count)`, in a stable order.
    pub sessions: Vec<(&'static str, usize)>,
    pub session_total: usize,
    pub screenshots: usize,
    pub history_prompts: Option<usize>,
    /// Oldest Claude Code session file on disk (they are pruned after 30 days).
    pub claude_oldest: Option<i64>,
    pub session_calls: usize,
    pub commit_calls: usize,
    /// Haiku calls that file the new sessions under features (an upper bound).
    pub group_calls: usize,
    /// Sessions of the window that are stored already.
    pub stored_sessions: usize,
    /// Haiku calls (session summaries + commit/PR groups): the figure the human approves.
    pub calls: usize,
    /// Days with any activity: a Sonnet Daybook call each, if Daybooks are written for them (A4).
    pub active_days: usize,
    pub haiku_minutes: usize,
    pub sonnet_minutes: usize,
    pub notes: Vec<String>,
}

const FLAG: &str = "backfill.days.";

/// The window a collector must use because a backfill is pending for it, if any.
pub fn days_for(conn: &Connection, source: &str) -> Option<u32> {
    conn.query_row(
        "SELECT value FROM meta WHERE key=?1",
        [format!("{FLAG}{source}")],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|v| v.parse().ok())
}

/// Called after a complete run that used `days`: the backfill for this source is done, unless a
/// bigger one was requested meanwhile.
pub fn finish(conn: &Connection, source: &str, days: u32) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM meta WHERE key=?1 AND CAST(value AS INTEGER) <= ?2",
        params![format!("{FLAG}{source}"), days],
    )?;
    Ok(())
}

/// Sources with a backfill still pending, with their window.
pub fn pending(conn: &Connection) -> rusqlite::Result<Vec<(String, u32)>> {
    let mut s =
        conn.prepare("SELECT key, value FROM meta WHERE key LIKE 'backfill.days.%' ORDER BY key")?;
    let rows = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows
        .filter_map(Result::ok)
        .filter_map(|(k, v)| Some((k.strip_prefix(FLAG)?.to_string(), v.parse().ok()?)))
        .collect())
}

/// Widens the window of every enabled collector to `days`: forgets the watermarks that keep a source
/// from looking further back, and sets the flag the collect job reads. Returns the sources.
pub fn start(conn: &Connection, config: &Config, days: u32) -> rusqlite::Result<Vec<&'static str>> {
    let mut started = Vec::new();
    for src in SOURCES.iter().filter(|s| (s.enabled)(config)) {
        let tx = conn.unchecked_transaction()?;
        reset(&tx, src.name)?;
        tx.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value=MAX(CAST(value AS INTEGER), CAST(?2 AS INTEGER))",
            params![format!("{FLAG}{}", src.name), days.to_string()],
        )?;
        tx.commit()?;
        started.push(src.name);
    }
    Ok(started)
}

/// The watermarks a first run honours (a window, not a position): without them the source starts
/// again from the window's edge. Position marks that make a re-read cheap (`msg:` per session, the
/// per-thread stamps of T3) stay; Cursor, Claude Code, T3 and the screenshots look at their whole
/// window on every run already.
fn reset(conn: &Connection, source: &str) -> rusqlite::Result<()> {
    let scopes: &[&str] = match source {
        "opencode" => &["session_v2:time_updated"],
        "codex" => &["threads:updated"],
        "github" => &["since"],
        _ => &[],
    };
    for scope in scopes {
        conn.execute(
            "DELETE FROM watermarks WHERE source=?1 AND scope=?2",
            params![source, scope],
        )?;
    }
    if source == "git" {
        // Reflog positions (so older lines are read again, within the window) and sweep times;
        // `discover` only paces the repo scan. Commits are deduplicated by sha.
        conn.execute(
            "DELETE FROM watermarks WHERE source='git' AND scope != 'discover'",
            [],
        )?;
    }
    Ok(())
}

pub fn estimate(ctx: &Ctx<'_>, days: u32) -> Result<Estimate, String> {
    let since = ctx.now - i64::from(days) * 86_400;
    let mut e = Estimate {
        days,
        since,
        ..Estimate::default()
    };
    let mut active: BTreeSet<String> = BTreeSet::new();
    let mut note_day = |ts: i64| {
        active.insert(ctx.clock.day_key(ts));
    };

    let (commit_times, repos) = git::commit_times(ctx, days)?;
    e.repos = repos;
    e.commits = commit_times.len();
    commit_times.iter().copied().for_each(&mut note_day);
    if repos == 0 {
        e.notes.push(
            "no repos are known yet: katnissd finds them on its first run, so commits count as 0"
                .into(),
        );
    }

    // PRs: only what the GitHub collector has stored so far (the dry run makes no network calls).
    let mut stmt = ctx
        .conn
        .prepare("SELECT COALESCE(created_at, updated_at) FROM prs WHERE COALESCE(created_at, updated_at) >= ?1")
        .map_err(|e| e.to_string())?;
    let pr_times: Vec<i64> = stmt
        .query_map([since], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();
    e.prs = pr_times.len();
    pr_times.iter().copied().for_each(&mut note_day);
    e.notes.push("PRs are counted from what the GitHub collector has stored; the dry run makes no network calls".into());

    let (claude_times, oldest) = claude::session_times(ctx, since);
    e.claude_oldest = oldest;
    let mut sessions: Vec<(&'static str, Vec<i64>)> = vec![("claude", claude_times)];
    if let Some(t) = opencode::session_times(ctx, since) {
        sessions.push(("opencode", t));
    }
    sessions.push(("cursor", cursor::session_times(ctx, since)));
    if let Some(t) = t3::thread_times(ctx, since) {
        sessions.push(("t3", t));
    }
    sessions.push(("codex", codex::thread_times(ctx, since)));
    for (name, times) in &sessions {
        times.iter().copied().for_each(&mut note_day);
        e.sessions.push((name, times.len()));
    }
    e.session_total = e.sessions.iter().map(|s| s.1).sum();
    let shots = screenshots::times(ctx, since);
    e.screenshots = shots.len();

    e.history_prompts = history_prompts(ctx, since);
    if let (Some(o), true) = (oldest, days > 30) {
        let age = (ctx.now - o) / 86_400;
        e.notes.push(format!(
            "Claude Code deletes session files after 30 days: the oldest on disk is {age} days old, so earlier \
             days come from git, history.jsonl prompts, T3, opencode and Cursor"
        ));
    }
    e.notes.push("sessions are counted before project exclusions; T3 threads overlap Claude Code and opencode sessions, so the session total is an upper bound".into());

    // Sessions already stored need no new summary; the source counts overlap (T3 threads are also
    // Claude Code or opencode sessions), so this is still an upper bound.
    e.stored_sessions = ctx
        .conn
        .query_row(
            "SELECT count(*) FROM sessions WHERE COALESCE(last_at, started_at, 0) >= ?1",
            [since],
            |r| r.get::<_, i64>(0),
        )
        .map_err(|e| e.to_string())? as usize;
    let new_sessions = e.session_total.saturating_sub(e.stored_sessions);
    e.session_calls = new_sessions.div_ceil(SESSIONS_PER_CALL);
    // Commits and PRs are grouped by branch and ticket without a model (A3.4); only the sessions
    // left over are filed by Haiku, at most one call per ten of them.
    e.commit_calls = 0;
    e.group_calls = new_sessions.div_ceil(SESSIONS_PER_CALL);
    e.calls = e.session_calls + e.group_calls;
    e.active_days = active.len();
    e.haiku_minutes = (e.calls * HAIKU_SECS).div_ceil(HAIKU_PARALLEL).div_ceil(60);
    e.sonnet_minutes = (e.active_days * SONNET_SECS).div_ceil(60);
    Ok(e)
}

/// Prompts in `~/.claude/history.jsonl` since `since` (timestamps are epoch ms). It outlives the
/// 30-day session pruning, so it is the only record of what was asked before that.
fn history_prompts(ctx: &Ctx<'_>, since: i64) -> Option<usize> {
    let text = std::fs::read_to_string(ctx.paths.home.join(".claude/history.jsonl")).ok()?;
    Some(
        text.lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|v| v["timestamp"].as_i64().is_some_and(|t| t / 1000 >= since))
            .count(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Env};
    use rusqlite::Connection;
    use std::process::Command;

    const NOW: i64 = 1_795_089_600;

    fn git(dir: &std::path::Path, args: &[&str], date: &str) {
        assert!(Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .status()
            .unwrap()
            .success());
    }

    #[test]
    fn counts_commits_sessions_and_estimates_calls_without_storing_anything() {
        let mut env = Env::new("backfill");
        env.config.projects.code_roots = vec!["~/Projects".into()];
        let repo = env.home().join("Projects/app");
        std::fs::create_dir_all(&repo).unwrap();
        git(
            &repo,
            &["init", "-q", "-b", "main"],
            "2026-11-01T10:00:00+0530",
        );
        git(
            &repo,
            &["config", "user.email", "me@example.com"],
            "2026-11-01T10:00:00+0530",
        );
        git(
            &repo,
            &["config", "user.name", "Me"],
            "2026-11-01T10:00:00+0530",
        );
        for (i, d) in [
            "2026-06-01T10:00:00+0530",
            "2026-11-10T10:00:00+0530",
            "2026-11-11T10:00:00+0530",
        ]
        .iter()
        .enumerate()
        {
            write(&repo.join(format!("f{i}")), "x");
            git(&repo, &["add", "."], d);
            git(&repo, &["commit", "-q", "-m", &format!("c{i}")], d);
        }
        // Make the repo known (discovery is the git collector's job).
        crate::git::run(&env.ctx(NOW)).unwrap();
        let events_before = env.count("events");

        // 12 opencode sessions in the window → 2 summary calls.
        let path = env.home().join(".local/share/opencode/opencode.db");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE session_v2(id TEXT, parent_id TEXT, time_updated INTEGER);")
            .unwrap();
        for i in 0..12 {
            c.execute(
                "INSERT INTO session_v2 VALUES(?1, NULL, ?2)",
                rusqlite::params![format!("s{i}"), (NOW - 86_400 * (i + 1)) * 1000],
            )
            .unwrap();
        }
        write(
            &env.home().join(".claude/history.jsonl"),
            &format!(
                "{}\n{}\n",
                serde_json::json!({"timestamp": (NOW - 86_400) * 1000, "display": "x"}),
                serde_json::json!({"timestamp": 1_000_000, "display": "old"})
            ),
        );

        let e = estimate(&env.ctx(NOW), 120).unwrap();
        assert_eq!(e.repos, 1);
        assert_eq!(e.commits, 2, "the June commit is 171 days back");
        assert_eq!(estimate(&env.ctx(NOW), 365).unwrap().commits, 3);
        assert_eq!(estimate(&env.ctx(NOW), 5).unwrap().commits, 0);
        assert_eq!(e.sessions.iter().find(|s| s.0 == "opencode").unwrap().1, 12);
        assert_eq!(e.session_calls, 2);
        assert_eq!(e.commit_calls, 0, "commits are grouped without a model");
        assert_eq!((e.stored_sessions, e.group_calls, e.calls), (0, 2, 4));
        assert_eq!(e.history_prompts, Some(1));
        assert!(e.active_days >= 12, "{}", e.active_days);
        assert_eq!(
            env.count("events"),
            events_before,
            "a dry run stores nothing"
        );
        assert!(e.notes.iter().any(|n| n.contains("no network calls")));
    }

    #[test]
    fn no_repos_known_is_said_not_hidden() {
        let env = Env::new("backfill-empty");
        let e = estimate(&env.ctx(NOW), 120).unwrap();
        assert_eq!((e.commits, e.calls), (0, 0));
        assert!(e.notes.iter().any(|n| n.contains("no repos are known")));
    }

    #[test]
    fn sessions_already_stored_need_no_new_summary_call() {
        let env = Env::new("backfill-stored");
        let path = env.home().join(".local/share/opencode/opencode.db");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE session_v2(id TEXT, parent_id TEXT, time_updated INTEGER);")
            .unwrap();
        for i in 0..25 {
            c.execute(
                "INSERT INTO session_v2 VALUES(?1, NULL, ?2)",
                rusqlite::params![format!("s{i}"), (NOW - 86_400 * (i + 1)) * 1000],
            )
            .unwrap();
        }
        for i in 0..15 {
            env.conn
                .execute(
                    "INSERT INTO sessions(id, tool, last_at) VALUES(?1, 'opencode', ?2)",
                    rusqlite::params![format!("opencode:s{i}"), NOW - 86_400],
                )
                .unwrap();
        }
        let e = estimate(&env.ctx(NOW), 120).unwrap();
        assert_eq!((e.session_total, e.stored_sessions), (25, 15));
        assert_eq!((e.session_calls, e.group_calls), (1, 1));
    }

    #[test]
    fn start_widens_the_window_forgets_only_window_watermarks_and_finish_clears_the_flag() {
        let env = Env::new("backfill-start");
        let c = &env.conn;
        for (source, scope) in [
            ("opencode", "session_v2:time_updated"),
            ("opencode", "msg:ses_1"),
            ("git", "/repo/.git/logs/HEAD"),
            ("git", "sweep:/repo/.git"),
            ("git", "discover"),
            ("github", "since"),
            ("github", "last_run"),
            ("claude", "/x.jsonl"),
        ] {
            katniss_core::store::set_watermark(c, source, scope, "1", 5).unwrap();
        }
        let started = start(c, &env.config, 120).unwrap();
        assert!(started.contains(&"git") && started.contains(&"opencode"));
        let left: Vec<(String, String)> = c
            .prepare("SELECT source, scope FROM watermarks ORDER BY 1, 2")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            left,
            [
                ("claude", "/x.jsonl"),
                ("git", "discover"),
                ("github", "last_run"),
                ("opencode", "msg:ses_1"),
            ]
            .map(|(a, b)| (a.to_string(), b.to_string()))
        );
        assert_eq!(days_for(c, "git"), Some(120));
        assert_eq!(days_for(c, "nope"), None);
        // Asking again, even for fewer days, never shrinks a pending window.
        start(c, &env.config, 30).unwrap();
        assert_eq!(days_for(c, "git"), Some(120));
        // A run that used fewer days doesn't finish it; one that used all of it does.
        finish(c, "git", 7).unwrap();
        assert_eq!(days_for(c, "git"), Some(120));
        finish(c, "git", 120).unwrap();
        assert_eq!(days_for(c, "git"), None);
        assert!(pending(c).unwrap().iter().all(|(s, _)| s != "git"));
        assert!(!pending(c).unwrap().is_empty());
    }

    #[test]
    fn a_backfill_finds_older_commits_once_and_a_repeat_changes_nothing() {
        let mut env = Env::new("backfill-git");
        env.config.projects.code_roots = vec!["~/Projects".into()];
        let repo = env.home().join("Projects/app");
        std::fs::create_dir_all(&repo).unwrap();
        // NOW is 2026-11-23-ish; these are 20 and 40 days back.
        let (d1, d2) = ("2026-10-14T10:00:00+0530", "2026-11-03T10:00:00+0530");
        git(&repo, &["init", "-q", "-b", "main"], d1);
        git(&repo, &["config", "user.email", "me@example.com"], d1);
        git(&repo, &["config", "user.name", "Me"], d1);
        env.config.git.my_emails = vec!["me@example.com".into()];
        for (i, d) in [d1, d2].iter().enumerate() {
            write(&repo.join(format!("f{i}")), "x");
            git(&repo, &["add", "."], d);
            git(&repo, &["commit", "-q", "-m", &format!("c{i}")], d);
        }
        let commits = |env: &Env| {
            env.conn
                .query_row("SELECT count(*) FROM events WHERE kind='commit'", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap()
        };
        let now = 1_795_089_600; // 2026-11-23: d1 is 40 days back, d2 20 days back
                                 // The first run looks back 7 days only.
        crate::git::run(&env.ctx(now)).unwrap();
        assert_eq!(commits(&env), 0);
        start(&env.conn, &env.config, 120).unwrap();
        let mut ctx = env.ctx(now);
        ctx.days = days_for(&env.conn, "git").unwrap();
        crate::git::run(&ctx).unwrap();
        assert_eq!(commits(&env), 2);
        finish(&env.conn, "git", ctx.days).unwrap();
        // Running the same backfill again stores nothing new.
        start(&env.conn, &env.config, 120).unwrap();
        crate::git::run(&ctx).unwrap();
        assert_eq!(commits(&env), 2);
    }
}
