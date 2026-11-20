//! `almanac backfill --dry-run` (PLAN A2.8): what importing the last N days would cost, counted from
//! the sources themselves and never stored. No LLM calls happen here, and the real backfill (which
//! needs the human's yes with this call count) is A3 work: it will queue the summary jobs this
//! estimate counts.

use std::collections::BTreeSet;

use crate::{claude, codex, cursor, git, opencode, screenshots, t3, Ctx};

/// Session summaries per `claude -p` call (PLAN §1.7: up to 10 per batched call).
pub const SESSIONS_PER_CALL: usize = 10;
/// Commits and PRs per grouped summary call (PLAN §1.7 sizes 1 600 commits + 400 sessions ≈ 80 calls).
pub const COMMITS_PER_CALL: usize = 40;
/// Seconds one Haiku call takes, and how many run at once (PLAN §1.4), for the duration estimate.
const HAIKU_SECS: usize = 8;
const HAIKU_PARALLEL: usize = 3;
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
    /// Haiku calls (session summaries + commit/PR groups): the figure the human approves.
    pub calls: usize,
    /// Days with any activity: a Sonnet Daybook call each, if Daybooks are written for them (A4).
    pub active_days: usize,
    pub haiku_minutes: usize,
    pub sonnet_minutes: usize,
    pub notes: Vec<String>,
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
            "no repos are known yet: almanacd finds them on its first run, so commits count as 0"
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

    e.session_calls = e.session_total.div_ceil(SESSIONS_PER_CALL);
    e.commit_calls = (e.commits + e.prs).div_ceil(COMMITS_PER_CALL);
    e.calls = e.session_calls + e.commit_calls;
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
        assert_eq!(e.commit_calls, 1);
        assert_eq!(e.calls, 3);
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
}
