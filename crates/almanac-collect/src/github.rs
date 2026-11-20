//! GitHub through the `gh` CLI (PLAN A2.2): pull requests you authored, reviewed, or were asked to
//! review, with your reviews and comments as events. One GraphQL `search` per query, paginated, and
//! `gh pr view --json commits` once when a PR is first seen merged. `gh` missing or not logged in is a
//! note (`doctor` says how to fix it), not an error, so the job doesn't back off and die.
//!
//! The rate limit is read from every response; under 200 requests left the collector waits for the
//! reset. While you've been idle for over 30 minutes it polls every 30 instead of every 5.

use std::process::{Command, Stdio};

use almanac_core::redact::redact;
use almanac_core::store::{self, clip, NewEvent, Resolution, Resolver, RunReport};
use chrono::TimeZone;
use rusqlite::params;
use serde_json::{json, Value};

use crate::{parse_iso, Ctx};

const SOURCE: &str = "github";
const IDLE_SLOWDOWN_SECS: i64 = 30 * 60;
const MIN_REMAINING: i64 = 200;
const MAX_PAGES: usize = 5;

const QUERY: &str = "query($q: String!, $after: String) {
  rateLimit { remaining resetAt }
  search(query: $q, type: ISSUE, first: 50, after: $after) {
    pageInfo { hasNextPage endCursor }
    nodes { ... on PullRequest {
      number title body state isDraft createdAt mergedAt closedAt updatedAt url additions deletions
      headRefName baseRefName reviewDecision
      author { login }
      repository { nameWithOwner }
      reviews(first: 50) { nodes { id state submittedAt url author { login } } }
      comments(first: 50) { nodes { id createdAt url author { login } } }
    } }
  }
}";

#[derive(Debug)]
enum GhError {
    Missing,
    NotAuthed,
    Failed(String),
}

fn gh(ctx: &Ctx<'_>, args: &[&str]) -> Result<String, GhError> {
    let out = Command::new(ctx.gh)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                GhError::Missing
            } else {
                GhError::Failed(format!("can't run gh: {e}"))
            }
        })?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(text);
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let low = err.to_ascii_lowercase();
    if low.contains("gh auth login")
        || low.contains("not logged in")
        || low.contains("authentication")
    {
        Err(GhError::NotAuthed)
    } else {
        Err(GhError::Failed(clip(&err, 300).to_string()))
    }
}

pub fn run(ctx: &Ctx<'_>) -> Result<RunReport, String> {
    let mut report = RunReport::default();
    let conn = ctx.conn;
    let db = |e: rusqlite::Error| format!("database: {e}");
    let wm = |scope: &str| store::watermark(conn, SOURCE, scope).ok().flatten();

    if let Some(until) = wm("backoff_until").and_then(|v| v.parse::<i64>().ok()) {
        if ctx.now < until {
            report.note = Some(format!("rate limit low; waiting for the reset at {until}"));
            return Ok(report);
        }
    }
    let last_run = wm("last_run").and_then(|v| v.parse::<i64>().ok());
    if let (Some(idle), Some(last)) = (ctx.idle_secs, last_run) {
        if idle > IDLE_SLOWDOWN_SECS && ctx.now - last < IDLE_SLOWDOWN_SECS {
            report.note = Some("idle for over 30 min: polling every 30 min".into());
            return Ok(report);
        }
    }

    let login = match gh(
        ctx,
        &["api", "user", "-q", ".login + \" \" + (.id | tostring)"],
    ) {
        Ok(t) => t.trim().to_string(),
        Err(GhError::Missing) => {
            report.note = Some("gh isn't installed: install GitHub CLI to collect PRs".into());
            return Ok(report);
        }
        Err(GhError::NotAuthed) => {
            report.note = Some("gh isn't authenticated: run `gh auth login`".into());
            return Ok(report);
        }
        Err(GhError::Failed(e)) => return Err(format!("gh api user: {e}")),
    };
    let (login, user_id) = login.split_once(' ').unwrap_or((login.as_str(), ""));
    learn_emails(ctx, login, user_id).map_err(db)?;

    let mut resolver = Resolver::new(&ctx.config.projects.exclude, ctx.now);
    // A day of overlap: an update that landed between two runs can't be missed.
    let since = wm("since")
        .and_then(|v| v.parse::<i64>().ok())
        .map_or(ctx.since(), |t| t - 86_400);
    let date = ctx.clock.tz.timestamp_opt(since, 0).single().map_or_else(
        || "1970-01-01".to_string(),
        |d| d.format("%Y-%m-%d").to_string(),
    );
    let queries = [
        format!("is:pr author:@me updated:>={date}"),
        format!("is:pr reviewed-by:@me updated:>={date}"),
        "is:pr review-requested:@me state:open".to_string(),
    ];
    for q in &queries {
        if ctx.stopping() {
            return Ok(report);
        }
        let mut after: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut args = vec!["api", "graphql", "-f", "query=", "-f", "q="];
            let (query_arg, q_arg) = (format!("query={QUERY}"), format!("q={q}"));
            args[3] = &query_arg;
            args[5] = &q_arg;
            let after_arg = after.as_ref().map(|a| format!("after={a}"));
            if let Some(a) = &after_arg {
                args.extend(["-f", a]);
            }
            let text = match gh(ctx, &args) {
                Ok(t) => t,
                Err(GhError::NotAuthed) => {
                    report.note = Some("gh isn't authenticated: run `gh auth login`".into());
                    return Ok(report);
                }
                Err(GhError::Missing) => return Ok(report),
                Err(GhError::Failed(e)) => return Err(format!("gh graphql: {e}")),
            };
            let v: Value =
                serde_json::from_str(&text).map_err(|e| format!("gh graphql: not JSON ({e})"))?;
            if let Some(errs) = v["errors"].as_array().filter(|e| !e.is_empty()) {
                return Err(format!(
                    "gh graphql: {}",
                    clip(&errs[0]["message"].to_string(), 200)
                ));
            }
            let remaining = v["data"]["rateLimit"]["remaining"].as_i64();
            let nodes = v["data"]["search"]["nodes"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for n in &nodes {
                if n["number"].is_null() {
                    continue; // an issue, not a PR
                }
                report.seen += 1;
                match pr(ctx, &mut resolver, login, n, &mut report) {
                    Ok(()) => {}
                    Err(e) => report.error(format!("PR: {e}")),
                }
            }
            if let (Some(r), Some(at)) = (remaining, v["data"]["rateLimit"]["resetAt"].as_str()) {
                if r < MIN_REMAINING {
                    let until = parse_iso(at).unwrap_or(ctx.now + 900);
                    store::set_watermark(
                        conn,
                        SOURCE,
                        "backoff_until",
                        &until.to_string(),
                        ctx.now,
                    )
                    .map_err(db)?;
                    report.note =
                        Some(format!("only {r} API requests left; waiting for the reset"));
                    return Ok(report);
                }
            }
            let page = &v["data"]["search"]["pageInfo"];
            if page["hasNextPage"] == json!(true) {
                after = page["endCursor"].as_str().map(str::to_string);
            } else {
                break;
            }
        }
    }
    fill_merge_commits(ctx, &mut report).map_err(db)?;
    store::set_watermark(conn, SOURCE, "since", &ctx.now.to_string(), ctx.now).map_err(db)?;
    store::set_watermark(conn, SOURCE, "last_run", &ctx.now.to_string(), ctx.now).map_err(db)?;
    report.note = Some(format!("signed in as {login}"));
    Ok(report)
}

/// GitHub's private-email forms count as yours when matching commit authors (A2.1); `user/emails`
/// adds the verified ones when the token allows it. Done once.
fn learn_emails(ctx: &Ctx<'_>, login: &str, id: &str) -> rusqlite::Result<()> {
    let have = ctx
        .conn
        .query_row("SELECT 1 FROM meta WHERE key='github.emails'", [], |_| {
            Ok(())
        })
        .is_ok();
    if have || login.is_empty() {
        return Ok(());
    }
    let mut emails = vec![format!(
        "{}@users.noreply.github.com",
        login.to_ascii_lowercase()
    )];
    if !id.is_empty() {
        emails.push(format!(
            "{id}+{}@users.noreply.github.com",
            login.to_ascii_lowercase()
        ));
    }
    if let Ok(t) = gh(ctx, &["api", "user/emails", "-q", ".[].email"]) {
        emails.extend(
            t.lines()
                .map(|l| l.trim().to_ascii_lowercase())
                .filter(|l| l.contains('@')),
        );
    }
    ctx.conn.execute(
        "INSERT INTO meta(key, value) VALUES('github.emails', ?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [json!(emails).to_string()],
    )?;
    Ok(())
}

fn pr(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    me: &str,
    n: &Value,
    report: &mut RunReport,
) -> Result<(), String> {
    let conn = ctx.conn;
    let db = |e: rusqlite::Error| format!("database: {e}");
    let repo = n["repository"]["nameWithOwner"]
        .as_str()
        .ok_or("PR without a repository")?
        .to_ascii_lowercase();
    let number = n["number"].as_i64().ok_or("PR without a number")?;
    let project_id = match resolver
        .for_key(conn, &format!("github.com/{repo}"))
        .map_err(db)?
    {
        Resolution::Excluded => return Ok(()),
        Resolution::Project { id, .. } => Some(id),
        Resolution::Unfiled => None,
    };
    let id = format!("github.com/{repo}#{number}");
    let state = n["state"].as_str().unwrap_or("OPEN").to_ascii_lowercase();
    let t = |k: &str| n[k].as_str().and_then(parse_iso);
    let author = n["author"]["login"].as_str().unwrap_or("");
    let title = redact(n["title"].as_str().unwrap_or("")).text;
    let body = redact(clip(n["body"].as_str().unwrap_or(""), 6000)).text;
    let existing: Option<String> = conn
        .query_row("SELECT state FROM prs WHERE id=?1", [&id], |r| r.get(0))
        .ok();
    conn.execute(
        "INSERT INTO prs(id, project_id, number, title, body, state, author, branch, base, created_at, merged_at,
           closed_at, url, additions, deletions, review_state, updated_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
         ON CONFLICT(id) DO UPDATE SET project_id=excluded.project_id, title=excluded.title, body=excluded.body,
           state=excluded.state, author=excluded.author, branch=excluded.branch, base=excluded.base,
           created_at=excluded.created_at, merged_at=excluded.merged_at, closed_at=excluded.closed_at,
           url=excluded.url, additions=excluded.additions, deletions=excluded.deletions,
           review_state=excluded.review_state, updated_at=excluded.updated_at",
        params![
            id,
            project_id,
            number,
            title,
            body,
            state,
            author,
            n["headRefName"].as_str(),
            n["baseRefName"].as_str(),
            t("createdAt"),
            t("mergedAt"),
            t("closedAt"),
            n["url"].as_str(),
            n["additions"].as_i64(),
            n["deletions"].as_i64(),
            n["reviewDecision"].as_str(),
            t("updatedAt"),
        ],
    )
    .map_err(db)?;
    if existing.as_deref() != Some(state.as_str()) {
        report.records += 1;
    }

    let mine = author.eq_ignore_ascii_case(me);
    let base = json!({"pr": id, "repo": repo, "number": number, "title": title, "url": n["url"]});
    let emit = |kind: &str,
                ts: Option<i64>,
                reference: String,
                extra: Value,
                report: &mut RunReport|
     -> Result<(), String> {
        let Some(ts) = ts else { return Ok(()) };
        let mut p = base.clone();
        if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        let e = NewEvent {
            ts,
            kind,
            source: SOURCE,
            source_ref: &reference,
            project_id,
            payload: &p,
        };
        if store::insert_event(conn, ctx.clock, &e).map_err(db)? {
            report.records += 1;
        }
        Ok(())
    };
    if mine {
        emit(
            "pr_open",
            t("createdAt"),
            format!("pr_open:{id}"),
            json!({}),
            report,
        )?;
        match state.as_str() {
            // The commit list is filled in afterwards, a few per run (`fill_merge_commits`), so a
            // first run with dozens of merged PRs doesn't hold the I/O lane for a minute.
            "merged" => emit(
                "pr_merge",
                t("mergedAt"),
                format!("pr_merge:{id}"),
                json!({"commits": null}),
                report,
            )?,
            "closed" => emit(
                "pr_close",
                t("closedAt"),
                format!("pr_close:{id}"),
                json!({}),
                report,
            )?,
            _ => {}
        }
    }
    for r in n["reviews"]["nodes"].as_array().into_iter().flatten() {
        if r["author"]["login"]
            .as_str()
            .is_some_and(|l| l.eq_ignore_ascii_case(me))
        {
            let rid = r["id"].as_str().unwrap_or_default();
            emit(
                "pr_review",
                r["submittedAt"].as_str().and_then(parse_iso),
                format!("review:{rid}"),
                json!({"state": r["state"], "review_url": r["url"]}),
                report,
            )?;
        }
    }
    for c in n["comments"]["nodes"].as_array().into_iter().flatten() {
        if c["author"]["login"]
            .as_str()
            .is_some_and(|l| l.eq_ignore_ascii_case(me))
        {
            let cid = c["id"].as_str().unwrap_or_default();
            emit(
                "pr_comment",
                c["createdAt"].as_str().and_then(parse_iso),
                format!("comment:{cid}"),
                json!({"comment_url": c["url"]}),
                report,
            )?;
        }
    }
    Ok(())
}

/// Merged PRs looked up per run.
const COMMIT_LOOKUPS_PER_RUN: usize = 8;
/// Failed lookups are retried this many times, then left.
const COMMIT_LOOKUP_TRIES: i64 = 3;

/// Adds `commits` (shas) to `pr_merge` events that don't have them yet: PR ↔ commits on merge only,
/// to save calls (PLAN A2.2).
fn fill_merge_commits(ctx: &Ctx<'_>, report: &mut RunReport) -> rusqlite::Result<()> {
    let mut stmt = ctx.conn.prepare(
        "SELECT id, json_extract(payload, '$.repo'), json_extract(payload, '$.number')
         FROM events WHERE source='github' AND kind='pr_merge' AND json_extract(payload, '$.commits') IS NULL
           AND COALESCE(json_extract(payload, '$.commits_tries'), 0) < ?1
         ORDER BY ts DESC LIMIT ?2",
    )?;
    let todo: Vec<(i64, String, i64)> = stmt
        .query_map(
            params![COMMIT_LOOKUP_TRIES, COMMIT_LOOKUPS_PER_RUN as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?
        .collect::<Result<_, _>>()?;
    for (id, repo, number) in todo {
        if ctx.stopping() {
            break;
        }
        let commits = merge_commits(ctx, &repo, number);
        ctx.conn.execute(
            "UPDATE events SET payload=json_set(payload, '$.commits', json(?2),
               '$.commits_tries', COALESCE(json_extract(payload, '$.commits_tries'), 0) + 1) WHERE id=?1",
            params![id, commits.to_string()],
        )?;
        if !commits.is_null() {
            report.records += 1;
        }
    }
    Ok(())
}

/// The commits of a PR that was just seen merged (`gh pr view --json commits`), `null` on failure.
fn merge_commits(ctx: &Ctx<'_>, repo: &str, number: i64) -> Value {
    let n = number.to_string();
    let Ok(t) = gh(
        ctx,
        &[
            "pr",
            "view",
            &n,
            "-R",
            repo,
            "--json",
            "commits",
            "-q",
            "[.commits[].oid]",
        ],
    ) else {
        return Value::Null;
    };
    serde_json::from_str(&t).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Env};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    const NOW: i64 = 1_795_089_600; // 2026-11-19 12:00 UTC

    /// A fake `gh`: answers from files in `<root>/gh/`, `fail` makes every call exit non-zero with
    /// the message in it, and each call is logged to `calls`.
    fn fake_gh(env: &Env) -> String {
        let dir = env.root.join("gh");
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("gh");
        write(
            &script,
            &format!(
                r#"#!/bin/bash
D="{}"
echo "$*" >> "$D/calls"
if [ -f "$D/fail" ]; then cat "$D/fail" >&2; exit 1; fi
case "$*" in
  *"user/emails"*) cat "$D/emails" 2>/dev/null || exit 1 ;;
  "api user"*) echo "me 4242" ;;
  *"pr view"*) echo '["aaa111","bbb222"]' ;;
  *"review-requested"*) cat "$D/requested.json" ;;
  *"reviewed-by"*) cat "$D/reviewed.json" ;;
  *"author:@me"*) cat "$D/authored.json" ;;
  *) echo "unexpected: $*" >&2; exit 2 ;;
esac
"#,
                dir.display()
            ),
        );
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script.to_string_lossy().into_owned()
    }

    fn page(nodes: Value, remaining: i64) -> String {
        json!({"data": {"rateLimit": {"remaining": remaining, "resetAt": "2026-11-19T13:00:00Z"},
                        "search": {"pageInfo": {"hasNextPage": false, "endCursor": null}, "nodes": nodes}}})
        .to_string()
    }

    fn pr_node(n: i64, state: &str, author: &str) -> Value {
        json!({"number": n, "title": format!("Change {n} token ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"), "body": "body", "state": state, "isDraft": false,
               "createdAt": "2026-11-17T08:00:00Z", "mergedAt": if state == "MERGED" { json!("2026-11-18T09:00:00Z") } else { Value::Null },
               "closedAt": if state == "CLOSED" { json!("2026-11-18T10:00:00Z") } else { Value::Null },
               "updatedAt": "2026-11-18T10:00:00Z", "url": format!("https://github.com/Owner/Repo/pull/{n}"),
               "additions": 10, "deletions": 2, "headRefName": format!("feat-{n}"), "baseRefName": "main", "reviewDecision": "APPROVED",
               "author": {"login": author}, "repository": {"nameWithOwner": "Owner/Repo"},
               "reviews": {"nodes": [{"id": format!("r{n}"), "state": "APPROVED", "submittedAt": "2026-11-18T08:00:00Z", "url": "u", "author": {"login": "me"}},
                                     {"id": format!("rx{n}"), "state": "COMMENTED", "submittedAt": "2026-11-18T08:30:00Z", "url": "u", "author": {"login": "someone"}}]},
               "comments": {"nodes": [{"id": format!("c{n}"), "createdAt": "2026-11-18T08:10:00Z", "url": "u", "author": {"login": "me"}},
                                      {"id": format!("cx{n}"), "createdAt": "2026-11-18T08:11:00Z", "url": "u", "author": {"login": "other"}}]}})
    }

    fn setup(name: &str) -> (Env, String, PathBuf) {
        let env = Env::new(name);
        let gh = fake_gh(&env);
        let d = env.root.join("gh");
        write(
            &d.join("authored.json"),
            &page(
                json!([
                    pr_node(1, "MERGED", "me"),
                    pr_node(2, "OPEN", "me"),
                    pr_node(3, "CLOSED", "me")
                ]),
                4000,
            ),
        );
        write(
            &d.join("reviewed.json"),
            &page(
                json!([pr_node(9, "OPEN", "teammate"), {"title": "an issue, no number"}]),
                4000,
            ),
        );
        write(&d.join("requested.json"), &page(json!([]), 4000));
        write(&d.join("emails"), "Me@Example.com\n");
        (env, gh, d)
    }

    fn ctx<'a>(env: &'a Env, gh: &'a str, now: i64) -> Ctx<'a> {
        let mut c = env.ctx(now);
        c.gh = gh;
        c
    }

    fn kinds(env: &Env) -> Vec<(String, i64)> {
        env.conn
            .prepare("SELECT kind, count(*) FROM events WHERE source='github' GROUP BY kind ORDER BY kind")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn collects_prs_and_my_events_once_and_a_second_run_changes_nothing() {
        let (env, gh, _) = setup("gh");
        let r = run(&ctx(&env, &gh, NOW)).unwrap();
        assert_eq!(r.errors, 0, "{:?}", r.samples);
        assert_eq!(env.count("prs"), 4, "PRs 1,2,3 and the reviewed 9");
        let k = kinds(&env);
        let get = |n: &str| k.iter().find(|x| x.0 == n).map_or(0, |x| x.1);
        assert_eq!(get("pr_open"), 3);
        assert_eq!(get("pr_merge"), 1);
        assert_eq!(get("pr_close"), 1);
        assert_eq!(get("pr_review"), 4, "mine only, on all four PRs");
        assert_eq!(get("pr_comment"), 4);
        let (title, state, project): (String, String, String) = env
            .conn
            .query_row(
                "SELECT p.title, p.state, j.key FROM prs p JOIN projects j ON j.id=p.project_id WHERE p.number=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert!(!title.contains("ghp_"), "{title}");
        assert_eq!(
            (state.as_str(), project.as_str()),
            ("merged", "github.com/owner/repo")
        );
        let commits: String = env
            .conn
            .query_row(
                "SELECT json_extract(payload,'$.commits') FROM events WHERE kind='pr_merge'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(commits, r#"["aaa111","bbb222"]"#);
        // Emails learned for the git collector.
        let emails: String = env
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key='github.emails'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            emails.contains("me@example.com")
                && emails.contains("4242+me@users.noreply.github.com"),
            "{emails}"
        );

        let before = (kinds(&env), env.count("prs"), env.count("events"));
        let r2 = run(&ctx(&env, &gh, NOW + 300)).unwrap();
        assert_eq!((kinds(&env), env.count("prs"), env.count("events")), before);
        assert_eq!(r2.records, 0, "{r2:?}");
        // pr view runs once per merged PR, not every poll.
        let calls = std::fs::read_to_string(env.root.join("gh/calls")).unwrap();
        assert_eq!(calls.matches("pr view").count(), 1);
    }

    #[test]
    fn merge_commit_lookups_are_spread_over_runs_and_failures_stop_after_three_tries() {
        let (env, gh, d) = setup("gh-spread");
        let merged: Vec<Value> = (1..=20).map(|n| pr_node(n, "MERGED", "me")).collect();
        write(&d.join("authored.json"), &page(json!(merged), 4000));
        run(&ctx(&env, &gh, NOW)).unwrap();
        let filled = |e: &Env| -> i64 {
            e.conn.query_row("SELECT count(*) FROM events WHERE kind='pr_merge' AND json_extract(payload,'$.commits') IS NOT NULL", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(filled(&env), 8, "eight per run");
        run(&ctx(&env, &gh, NOW + 300)).unwrap();
        run(&ctx(&env, &gh, NOW + 600)).unwrap();
        assert_eq!(filled(&env), 20);
        let calls = std::fs::read_to_string(d.join("calls")).unwrap();
        assert_eq!(calls.matches("pr view").count(), 20, "once per PR");

        // A PR whose lookup keeps failing is tried three times, not forever.
        let (env, gh, d) = setup("gh-tries");
        write(
            &d.join("authored.json"),
            &page(json!([pr_node(1, "MERGED", "me")]), 4000),
        );
        let script = std::fs::read_to_string(&gh).unwrap().replace(
            "*\"pr view\"*) echo '[\"aaa111\",\"bbb222\"]' ;;",
            "*\"pr view\"*) exit 1 ;;",
        );
        write(std::path::Path::new(&gh), &script);
        for i in 0..5 {
            run(&ctx(&env, &gh, NOW + i * 300)).unwrap();
        }
        let calls = std::fs::read_to_string(d.join("calls")).unwrap();
        assert_eq!(calls.matches("pr view").count(), 3);
    }

    #[test]
    fn a_state_change_updates_the_pr_and_adds_the_merge_event() {
        let (env, gh, d) = setup("gh-change");
        run(&ctx(&env, &gh, NOW)).unwrap();
        write(
            &d.join("authored.json"),
            &page(
                json!([
                    pr_node(1, "MERGED", "me"),
                    pr_node(2, "MERGED", "me"),
                    pr_node(3, "CLOSED", "me")
                ]),
                4000,
            ),
        );
        let r = run(&ctx(&env, &gh, NOW + 300)).unwrap();
        assert!(r.records >= 2, "state change + merge event: {r:?}");
        let st: String = env
            .conn
            .query_row("SELECT state FROM prs WHERE number=2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(st, "merged");
        assert_eq!(kinds(&env).iter().find(|k| k.0 == "pr_merge").unwrap().1, 2);
    }

    #[test]
    fn gh_missing_or_logged_out_is_a_note_with_the_fix_not_an_error() {
        let env = Env::new("gh-missing");
        let r = run(&ctx(&env, "/nonexistent/gh", NOW)).unwrap();
        assert!(r.note.unwrap().contains("isn't installed"));
        let (env, gh, d) = setup("gh-out");
        write(
            &d.join("fail"),
            "To get started with GitHub CLI, please run:  gh auth login",
        );
        let r = run(&ctx(&env, &gh, NOW)).unwrap();
        assert!(r.note.unwrap().contains("gh auth login"));
        assert_eq!((r.errors, env.count("prs")), (0, 0));
    }

    #[test]
    fn a_network_failure_is_an_error_so_the_job_backs_off() {
        let (env, gh, d) = setup("gh-net");
        write(&d.join("fail"), "error connecting to api.github.com");
        let e = run(&ctx(&env, &gh, NOW)).unwrap_err();
        assert!(e.contains("gh api user"), "{e}");
    }

    #[test]
    fn a_low_rate_limit_waits_for_the_reset() {
        let (env, gh, d) = setup("gh-rate");
        write(
            &d.join("authored.json"),
            &page(json!([pr_node(1, "OPEN", "me")]), 150),
        );
        let r = run(&ctx(&env, &gh, NOW)).unwrap();
        assert!(r.note.unwrap().contains("150"));
        let n_calls = std::fs::read_to_string(d.join("calls"))
            .unwrap()
            .lines()
            .count();
        let r2 = run(&ctx(&env, &gh, NOW + 300)).unwrap();
        assert!(r2.note.unwrap().contains("rate limit"));
        assert_eq!(
            std::fs::read_to_string(d.join("calls"))
                .unwrap()
                .lines()
                .count(),
            n_calls,
            "no calls while waiting"
        );
        // After the reset time it polls again.
        write(
            &d.join("authored.json"),
            &page(json!([pr_node(1, "OPEN", "me")]), 4000),
        );
        let r3 = run(&ctx(&env, &gh, NOW + 3601)).unwrap();
        assert!(r3.note.unwrap().contains("signed in"));
    }

    #[test]
    fn polling_slows_down_when_idle_for_over_30_minutes() {
        let (env, gh, d) = setup("gh-idle");
        run(&ctx(&env, &gh, NOW)).unwrap();
        let n = std::fs::read_to_string(d.join("calls"))
            .unwrap()
            .lines()
            .count();
        let mut c = ctx(&env, &gh, NOW + 300);
        c.idle_secs = Some(40 * 60);
        let r = run(&c).unwrap();
        assert!(r.note.unwrap().contains("30 min"));
        assert_eq!(
            std::fs::read_to_string(d.join("calls"))
                .unwrap()
                .lines()
                .count(),
            n
        );
        let mut c = ctx(&env, &gh, NOW + 31 * 60);
        c.idle_secs = Some(70 * 60);
        run(&c).unwrap();
        assert!(
            std::fs::read_to_string(d.join("calls"))
                .unwrap()
                .lines()
                .count()
                > n,
            "polls again after 30 min"
        );
    }

    #[test]
    fn excluded_repositories_are_skipped() {
        let (mut env, gh, _) = setup("gh-excl");
        env.config.projects.exclude = vec!["github.com/owner/repo".into()];
        run(&ctx(&env, &gh, NOW)).unwrap();
        assert_eq!((env.count("prs"), env.count("events")), (0, 0));
    }

    #[test]
    fn graphql_errors_are_failures_with_the_message() {
        let (env, gh, d) = setup("gh-gqlerr");
        write(
            &d.join("authored.json"),
            r#"{"errors":[{"message":"Something went wrong"}]}"#,
        );
        let e = run(&ctx(&env, &gh, NOW)).unwrap_err();
        assert!(e.contains("Something went wrong"), "{e}");
    }
}
