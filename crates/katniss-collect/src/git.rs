//! Git activity from reflogs, not hooks (PLAN A2.1, D7). A global `core.hooksPath` would disable
//! every repo's own hooks, and husky-style repos override it; reflogs see everything.
//!
//! Per repo (grouped by shared git dir, so worktrees count once): read new reflog lines by byte offset
//! (`logs/HEAD`, each worktree's `logs/HEAD`, `logs/refs/heads/**`, `logs/refs/remotes/**`), turn them
//! into commit / push / branch-create events, fetch the details of new commits in one `git log` call,
//! and resolve rewrites by `patch-id`. A periodic `git log --all` sweep catches what the reflogs
//! missed (a repo cloned while the daemon was down). Only commits whose author e-mail is yours count.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use katniss_core::project::{self, Repo};
use katniss_core::redact::redact;
use katniss_core::store::{self, clip, NewEvent, Resolver, RunReport};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;

use crate::Ctx;

const SOURCE: &str = "git";
const DISCOVER_EVERY: i64 = 6 * 3600;
const SWEEP_EVERY: i64 = 15 * 60;
const MAX_DEPTH: usize = 4;
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    ".venv",
    "vendor",
    ".git",
    ".cache",
];
const AGENTS: &[&str] = &[
    "claude", "codex", "cursor", "opencode", "copilot", "aider", "gemini",
];

pub fn run(ctx: &Ctx<'_>) -> Result<RunReport, String> {
    let mut report = RunReport::default();
    let mut resolver = Resolver::new(&ctx.config.projects.exclude, ctx.now);
    let conn = ctx.conn;
    let db = |e: rusqlite::Error| format!("database: {e}");

    let last = store::watermark(conn, SOURCE, "discover")
        .map_err(db)?
        .and_then(|v| v.parse::<i64>().ok());
    if last.is_none_or(|t| ctx.now - t >= DISCOVER_EVERY) {
        let n = discover(ctx, &mut resolver, &mut report).map_err(db)?;
        store::set_watermark(conn, SOURCE, "discover", &ctx.now.to_string(), ctx.now)
            .map_err(db)?;
        report.note = Some(format!("{n} repos under the code roots"));
    }

    let emails = my_emails(ctx).map_err(db)?;
    for gitdir in known_gitdirs(conn).map_err(db)? {
        if ctx.stopping() {
            break;
        }
        match repo_run(ctx, &gitdir, &emails, &mut report) {
            Ok(()) => {}
            Err(e) => report.error(format!("{}: {e}", gitdir.display())),
        }
    }
    Ok(report)
}

// ---- discovery

/// Walks the code roots for repos, resolves each (and its worktrees) to a project, and remembers the
/// author e-mails configured in them. Returns the number of repos found.
fn discover(
    ctx: &Ctx<'_>,
    resolver: &mut Resolver,
    report: &mut RunReport,
) -> rusqlite::Result<usize> {
    let mut found: Vec<PathBuf> = Vec::new();
    for root in &ctx.config.projects.code_roots {
        walk(&ctx.paths.expand(root), 0, &mut found);
    }
    // Worktrees outside the roots (e.g. `~/.t3/worktrees`) are listed by their main repo.
    let mut emails: BTreeSet<String> = BTreeSet::new();
    if let Some(e) = git_out(None, &["config", "--global", "user.email"]) {
        emails.insert(e.trim().to_ascii_lowercase());
    }
    let mut seen_common: HashSet<PathBuf> = HashSet::new();
    for dir in &found {
        let Some(repo) = project::resolve_repo(dir) else {
            report.error(format!("{} isn't a readable repo", dir.display()));
            continue;
        };
        resolver.for_repo(ctx.conn, &repo)?;
        if let Some(e) = git_out(Some(&repo.root), &["config", "--get", "user.email"]) {
            let e = e.trim().to_ascii_lowercase();
            if !e.is_empty() {
                emails.insert(e);
            }
        }
        if seen_common.insert(repo.common_dir.clone()) {
            for wt in worktrees(&repo) {
                if wt != repo.root {
                    if let Some(r) = project::resolve_repo(&wt) {
                        resolver.for_repo(ctx.conn, &r)?;
                    }
                }
            }
        }
    }
    let list: Vec<String> = emails.into_iter().filter(|e| !e.is_empty()).collect();
    ctx.conn.execute(
        "INSERT INTO meta(key, value) VALUES('git.discovered_emails', ?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [json!(list).to_string()],
    )?;
    Ok(found.len())
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    if has_git(dir) {
        out.push(dir.to_path_buf());
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| !SKIP_DIRS.contains(&e.file_name().to_string_lossy().as_ref()))
        .map(|e| e.path())
        .collect();
    subdirs.sort();
    for d in subdirs {
        walk(&d, depth + 1, out);
    }
}

/// A work tree has `.git` as a file (linked worktree) or a directory with a `HEAD`. An empty `.git`
/// folder (there is one in `~/Work` here) is not a repo and not worth an error.
fn has_git(dir: &Path) -> bool {
    let g = dir.join(".git");
    g.is_file() || g.join("HEAD").is_file()
}

fn worktrees(repo: &Repo) -> Vec<PathBuf> {
    git_out(Some(&repo.root), &["worktree", "list", "--porcelain"])
        .map(|t| {
            t.lines()
                .filter_map(|l| l.strip_prefix("worktree "))
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

/// Every author e-mail that counts as the user: config, the global and per-repo `user.email` found at
/// discovery, and the addresses the GitHub collector learned.
pub fn my_emails(ctx: &Ctx<'_>) -> rusqlite::Result<HashSet<String>> {
    let mut set: HashSet<String> = ctx
        .config
        .git
        .my_emails
        .iter()
        .map(|e| e.trim().to_ascii_lowercase())
        .collect();
    for key in ["git.discovered_emails", "github.emails"] {
        let v: Option<String> = ctx
            .conn
            .query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
            .optional()?;
        if let Some(Ok(list)) = v.map(|v| serde_json::from_str::<Vec<String>>(&v)) {
            set.extend(list.into_iter().map(|e| e.to_ascii_lowercase()));
        }
    }
    Ok(set)
}

/// The shared git dirs of every known, not excluded repo, with one usable work tree each.
fn known_gitdirs(conn: &Connection) -> rusqlite::Result<Vec<PathBuf>> {
    let mut s = conn.prepare(
        "SELECT DISTINCT r.common_dir FROM repos r JOIN projects p ON p.id=r.project_id
         WHERE p.excluded=0 ORDER BY r.common_dir",
    )?;
    let rows: Vec<String> = s.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(rows
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .collect())
}

// ---- reflogs

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflogLine {
    pub old: String,
    pub new: String,
    pub name: String,
    pub email: String,
    pub ts: i64,
    pub message: String,
}

/// `<old> <new> <name> <<email>> <ts> <tz>\t<message>`.
pub fn parse_reflog_line(line: &str) -> Option<ReflogLine> {
    // A reflog entry may have no message at all (`git worktree add` writes such a first line).
    let (head, message) = line.split_once('\t').unwrap_or((line, ""));
    let (old, rest) = head.split_once(' ')?;
    let (new, rest) = rest.split_once(' ')?;
    let hex =
        |s: &str| (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex(old) || !hex(new) {
        return None;
    }
    let lt = rest.find('<')?;
    let gt = rest.rfind('>')?;
    let ident = rest.get(gt + 1..)?.trim();
    let ts: i64 = ident.split_whitespace().next()?.parse().ok()?;
    Some(ReflogLine {
        old: old.to_string(),
        new: new.to_string(),
        name: rest[..lt].trim().to_string(),
        email: rest[lt + 1..gt].to_ascii_lowercase(),
        ts,
        message: message.trim_end().to_string(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Commit,
    Amend,
    Rewrite,
    Other,
}

/// What a HEAD / branch reflog message says about the new tip.
fn commit_origin(message: &str) -> Origin {
    let m = message;
    if m.starts_with("commit (amend):") {
        Origin::Amend
    } else if m.starts_with("commit:")
        || m.starts_with("commit (initial):")
        || m.starts_with("commit (merge):")
        || m.starts_with("cherry-pick:")
        || m.starts_with("revert:")
        || m.starts_with("am:")
    {
        Origin::Commit
    } else if ["pick", "squash", "fixup", "reword", "continue", "edit"]
        .iter()
        .any(|k| m.starts_with(&format!("rebase ({k}):")))
    {
        Origin::Rewrite
    } else {
        Origin::Other
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Head,
    Branch,
    Remote,
}

struct LogFile {
    path: PathBuf,
    kind: Kind,
    /// `main`, `origin/feature`: the ref the file belongs to (`None` for HEAD).
    refname: Option<String>,
}

fn log_files(gitdir: &Path) -> Vec<LogFile> {
    let mut out = vec![LogFile {
        path: gitdir.join("logs/HEAD"),
        kind: Kind::Head,
        refname: None,
    }];
    if let Ok(rd) = std::fs::read_dir(gitdir.join("worktrees")) {
        let mut names: Vec<PathBuf> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
        names.sort();
        for w in names {
            out.push(LogFile {
                path: w.join("logs/HEAD"),
                kind: Kind::Head,
                refname: None,
            });
        }
    }
    for (sub, kind) in [
        ("logs/refs/heads", Kind::Branch),
        ("logs/refs/remotes", Kind::Remote),
    ] {
        let base = gitdir.join(sub);
        let mut files = Vec::new();
        collect_files(&base, &mut files);
        files.sort();
        for f in files {
            let name = f
                .strip_prefix(&base)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push(LogFile {
                path: f,
                kind,
                refname: Some(name),
            });
        }
    }
    out.retain(|l| l.path.is_file());
    out
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.filter_map(Result::ok) {
        match e.file_type() {
            Ok(t) if t.is_dir() => collect_files(&e.path(), out),
            Ok(t) if t.is_file() => out.push(e.path()),
            _ => {}
        }
    }
}

/// `inode:offset` of the next unread byte.
fn parse_mark(v: &str) -> Option<(u64, u64)> {
    let (a, b) = v.split_once(':')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// New complete lines of a reflog file since its watermark, plus the new mark. A smaller file or a new
/// inode (the reflog was expired or the repo recreated) restarts from 0; commits are deduplicated by
/// sha so the re-read is harmless.
fn read_new_lines(
    conn: &Connection,
    path: &Path,
    ctx: &Ctx<'_>,
) -> std::io::Result<(Vec<String>, String, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let scope = path.to_string_lossy();
    let meta = std::fs::metadata(path)?;
    let mark = store::watermark(conn, SOURCE, &scope)
        .ok()
        .flatten()
        .and_then(|v| parse_mark(&v));
    let first = mark.is_none();
    let start = match mark {
        Some((ino, off)) if ino == meta.ino() && off <= meta.len() => off,
        _ => 0,
    };
    let mut f = std::fs::File::open(path)?;
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.take(64 * 1024 * 1024).read_to_end(&mut buf)?;
    // Only complete lines: a writer may be mid-append.
    let end = buf.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let text = String::from_utf8_lossy(&buf[..end]);
    let lines = text.lines().map(str::to_string).collect();
    let _ = ctx;
    Ok((
        lines,
        format!("{}:{}", meta.ino(), start + end as u64),
        first,
    ))
}

#[derive(Default)]
struct Pending {
    /// sha → (reflog time, branches, origin)
    commits: BTreeMap<String, (i64, BTreeSet<String>, Origin)>,
    /// amended old sha → new sha
    amended: Vec<(String, String)>,
    branches: Vec<(i64, String, String)>,
    pushes: Vec<(i64, String, String, String)>,
}

fn repo_run(
    ctx: &Ctx<'_>,
    gitdir: &Path,
    emails: &HashSet<String>,
    report: &mut RunReport,
) -> Result<(), String> {
    let conn = ctx.conn;
    let db = |e: rusqlite::Error| format!("database: {e}");
    // The project and a work tree to name in events: any repo row of this git dir.
    let (root, project_id): (String, Option<i64>) = conn
        .query_row(
            "SELECT r.path, r.project_id FROM repos r WHERE r.common_dir=?1 ORDER BY r.last_seen DESC LIMIT 1",
            [gitdir.to_string_lossy()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(db)?;

    let mut pending = Pending::default();
    let mut marks: Vec<(String, String)> = Vec::new();
    let window = ctx.since();
    for lf in log_files(gitdir) {
        report.seen += 1;
        let (lines, mark, first) = match read_new_lines(conn, &lf.path, ctx) {
            Ok(x) => x,
            Err(e) => {
                report.error(format!("{}: {e}", lf.path.display()));
                continue;
            }
        };
        for l in &lines {
            let Some(line) = parse_reflog_line(l) else {
                report.error(format!("unreadable reflog line in {}", lf.path.display()));
                continue;
            };
            // A reflog first seen reaches back months; only the recent window is imported.
            if first && line.ts < window {
                continue;
            }
            match lf.kind {
                Kind::Head | Kind::Branch => {
                    let origin = commit_origin(&line.message);
                    if origin != Origin::Other {
                        let e = pending.commits.entry(line.new.clone()).or_insert((
                            line.ts,
                            BTreeSet::new(),
                            origin,
                        ));
                        if let (Kind::Branch, Some(b)) = (lf.kind, &lf.refname) {
                            e.1.insert(b.clone());
                        }
                        if origin == Origin::Amend && !is_zero(&line.old) {
                            pending.amended.push((line.old.clone(), line.new.clone()));
                        }
                    }
                    if lf.kind == Kind::Branch && line.message.starts_with("branch: Created from") {
                        if let Some(b) = &lf.refname {
                            let from = line.message.trim_start_matches("branch: Created from ");
                            pending
                                .branches
                                .push((line.ts, b.clone(), from.to_string()));
                        }
                    }
                }
                Kind::Remote => {
                    if line.message.starts_with("update by push") {
                        if let Some(r) = &lf.refname {
                            pending.pushes.push((
                                line.ts,
                                r.clone(),
                                line.old.clone(),
                                line.new.clone(),
                            ));
                        }
                    }
                }
            }
        }
        marks.push((lf.path.to_string_lossy().into_owned(), mark));
    }

    // The periodic sweep: anything authored by you that the reflogs didn't show.
    let sweep_key = format!("sweep:{}", gitdir.display());
    let last_sweep = store::watermark(conn, SOURCE, &sweep_key)
        .map_err(db)?
        .and_then(|v| v.parse::<i64>().ok());
    let sweep_due = last_sweep.is_none_or(|t| ctx.now - t >= SWEEP_EVERY);
    if sweep_due && !emails.is_empty() {
        let since = last_sweep.map_or(window, |t| t - 3600);
        for sha in sweep(gitdir, since, emails) {
            pending
                .commits
                .entry(sha)
                .or_insert((ctx.now, BTreeSet::new(), Origin::Commit));
        }
    }

    // Details for commits not stored yet (branches of known ones are merged below).
    let new_shas: Vec<String> = pending
        .commits
        .keys()
        .filter(|s| !commit_known(conn, s))
        .cloned()
        .collect();
    let details = commit_details(gitdir, &new_shas);
    let patch_ids = patch_ids(gitdir, &new_shas);
    let rootp = PathBuf::from(&root);
    // One transaction per repo: events and watermarks land together or not at all.
    conn.execute_batch("BEGIN IMMEDIATE").map_err(db)?;
    let result = (|| -> rusqlite::Result<()> {
        for (sha, (rts, branches, origin)) in &pending.commits {
            if let Some(d) = details.get(sha) {
                report.seen += 1;
                if !emails.contains(&d.author_email) {
                    continue;
                }
                let pid = patch_ids.get(sha).map(String::as_str);
                if store_commit(ctx, &rootp, project_id, d, pid, branches, *origin, *rts)? {
                    report.records += 1;
                }
            } else if branches.is_empty() {
                continue;
            }
            merge_branches(conn, sha, branches)?;
        }
        for (old, new) in &pending.amended {
            conn.execute(
                "UPDATE commits SET superseded_by=?2 WHERE sha=?1 AND sha<>?2 AND superseded_by IS NULL",
                params![old, new],
            )?;
        }
        for (ts, branch, from) in &pending.branches {
            let p = json!({"repo": root, "branch": branch, "from": from});
            let reference = format!("{}:{branch}:{ts}", gitdir.display());
            let e = NewEvent {
                ts: *ts,
                kind: "branch_create",
                source: SOURCE,
                source_ref: &reference,
                project_id,
                payload: &p,
            };
            if store::insert_event(conn, ctx.clock, &e)? {
                report.records += 1;
            }
        }
        for (ts, rref, old, new) in &pending.pushes {
            let (remote, branch) = rref.split_once('/').unwrap_or(("", rref));
            let commits = if is_zero(old) {
                None
            } else {
                rev_count(gitdir, old, new)
            };
            let p = json!({"repo": root, "remote": remote, "branch": branch, "old": old, "new": new,
                           "commits": commits, "new_branch": is_zero(old)});
            let reference = format!("{}:{rref}:{new}", gitdir.display());
            let e = NewEvent {
                ts: *ts,
                kind: "push",
                source: SOURCE,
                source_ref: &reference,
                project_id,
                payload: &p,
            };
            if store::insert_event(conn, ctx.clock, &e)? {
                report.records += 1;
            }
        }
        for (path, mark) in &marks {
            store::set_watermark(conn, SOURCE, path, mark, ctx.now)?;
        }
        if sweep_due {
            store::set_watermark(conn, SOURCE, &sweep_key, &ctx.now.to_string(), ctx.now)?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => conn.execute_batch("COMMIT").map_err(db),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(db(e))
        }
    }
}

fn is_zero(sha: &str) -> bool {
    sha.bytes().all(|b| b == b'0')
}

fn commit_known(conn: &Connection, sha: &str) -> bool {
    conn.query_row("SELECT 1 FROM commits WHERE sha=?1", [sha], |_| Ok(()))
        .is_ok()
}

fn merge_branches(conn: &Connection, sha: &str, add: &BTreeSet<String>) -> rusqlite::Result<()> {
    if add.is_empty() {
        return Ok(());
    }
    let cur: Option<Option<String>> = conn
        .query_row("SELECT branches FROM commits WHERE sha=?1", [sha], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(cur) = cur else {
        return Ok(());
    };
    let mut set: BTreeSet<String> = cur
        .and_then(|c| serde_json::from_str(&c).ok())
        .unwrap_or_default();
    let before = set.len();
    set.extend(add.iter().cloned());
    if set.len() != before {
        conn.execute(
            "UPDATE commits SET branches=?2 WHERE sha=?1",
            params![sha, json!(set).to_string()],
        )?;
    }
    Ok(())
}

// ---- commit details

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitInfo {
    pub sha: String,
    pub author_email: String,
    pub authored_at: i64,
    pub committed_at: i64,
    pub subject: String,
    pub body: String,
    pub coauthors: Vec<String>,
    pub files: i64,
    pub insertions: i64,
    pub deletions: i64,
}

const FORMAT: &str = "%x1e%H%x00%ae%x00%at%x00%ct%x00%s%x00%b%x00%(trailers:key=Co-authored-by,valueonly,separator=%x1f)%x00";

/// Metadata and stats for `shas` in one `git log` call (missing objects are skipped).
fn commit_details(gitdir: &Path, shas: &[String]) -> BTreeMap<String, CommitInfo> {
    let mut out = BTreeMap::new();
    let shas = existing(gitdir, shas);
    if shas.is_empty() {
        return out;
    }
    let text = git_stdin(
        gitdir,
        &[
            "log",
            "--no-walk=unsorted",
            "--stdin",
            "--numstat",
            "--no-renames",
            &format!("--format={FORMAT}"),
        ],
        &shas.join("\n"),
    )
    .unwrap_or_default();
    for rec in text.split('\u{1e}').skip(1) {
        let mut parts = rec.splitn(8, '\0');
        let (
            Some(sha),
            Some(email),
            Some(at),
            Some(ct),
            Some(subject),
            Some(body),
            Some(co),
            Some(stats),
        ) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        )
        else {
            continue;
        };
        let (mut files, mut ins, mut del) = (0, 0, 0);
        for l in stats.lines().filter(|l| !l.trim().is_empty()) {
            let mut c = l.splitn(3, '\t');
            if let (Some(a), Some(d), Some(_)) = (c.next(), c.next(), c.next()) {
                files += 1;
                ins += a.parse::<i64>().unwrap_or(0);
                del += d.parse::<i64>().unwrap_or(0);
            }
        }
        out.insert(
            sha.to_string(),
            CommitInfo {
                sha: sha.to_string(),
                author_email: email.to_ascii_lowercase(),
                authored_at: at.parse().unwrap_or(0),
                committed_at: ct.parse().unwrap_or(0),
                subject: subject.to_string(),
                body: body.trim().to_string(),
                coauthors: co
                    .split('\u{1f}')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect(),
                files,
                insertions: ins,
                deletions: del,
            },
        );
    }
    out
}

/// The subset of `shas` that exist in the repo.
fn existing(gitdir: &Path, shas: &[String]) -> Vec<String> {
    if shas.is_empty() {
        return Vec::new();
    }
    let input: String = shas.iter().map(|s| format!("{s}\n")).collect();
    let out = git_stdin(gitdir, &["cat-file", "--batch-check"], &input).unwrap_or_default();
    out.lines()
        .zip(shas)
        .filter(|(l, _)| !l.ends_with("missing"))
        .map(|(_, s)| s.clone())
        .collect()
}

/// `patch-id --stable` for each sha (merges and empty commits have none).
fn patch_ids(gitdir: &Path, shas: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let shas = existing(gitdir, shas);
    if shas.is_empty() {
        return out;
    }
    let Ok(mut diff) = Command::new("git")
        .arg("--git-dir")
        .arg(gitdir)
        .args(["diff-tree", "--stdin", "-p", "--root", "-r"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return out;
    };
    let Some(diff_out) = diff.stdout.take() else {
        return out;
    };
    let Ok(pid) = Command::new("git")
        .arg("--git-dir")
        .arg(gitdir)
        .args(["patch-id", "--stable"])
        .stdin(Stdio::from(diff_out))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        let _ = diff.kill();
        return out;
    };
    if let Some(mut stdin) = diff.stdin.take() {
        let _ = stdin.write_all(format!("{}\n", shas.join("\n")).as_bytes());
    }
    let result = pid.wait_with_output();
    let _ = diff.wait();
    if let Ok(o) = result {
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            if let Some((p, c)) = l.split_once(' ') {
                out.insert(c.trim().to_string(), p.to_string());
            }
        }
    }
    out
}

fn sweep(gitdir: &Path, since: i64, emails: &HashSet<String>) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "log".into(),
        "--all".into(),
        format!("--since={since}"),
        "--format=%H%x09%ae".into(),
    ];
    args.push("--no-merges".into());
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let text = git_out_dir(gitdir, &a).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, e)| emails.contains(&e.to_ascii_lowercase()))
        .map(|(s, _)| s.to_string())
        .collect()
}

fn rev_count(gitdir: &Path, old: &str, new: &str) -> Option<i64> {
    git_out_dir(gitdir, &["rev-list", "--count", &format!("{old}..{new}")])?
        .trim()
        .parse()
        .ok()
}

#[allow(clippy::too_many_arguments)]
fn store_commit(
    ctx: &Ctx<'_>,
    root: &Path,
    project_id: Option<i64>,
    d: &CommitInfo,
    patch_id: Option<&str>,
    branches: &BTreeSet<String>,
    origin: Origin,
    reflog_ts: i64,
) -> rusqlite::Result<bool> {
    let conn = ctx.conn;
    let subject = redact(&d.subject).text;
    let body = redact(clip(&d.body, 4000)).text;
    let by_agent = d.coauthors.iter().any(|c| {
        let c = c.to_ascii_lowercase();
        AGENTS.iter().any(|a| c.contains(a))
    }) || {
        let b = d.body.to_ascii_lowercase();
        AGENTS
            .iter()
            .any(|a| b.contains(&format!("generated with [{a}")))
    };
    let coauthors = json!(d.coauthors).to_string();
    let n = conn.execute(
        "INSERT INTO commits(sha, patch_id, project_id, repo_path, author_email, ts, subject, body, files,
           insertions, deletions, branches, coauthors, by_agent, committed_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT(sha) DO NOTHING",
        params![
            d.sha,
            patch_id,
            project_id,
            root.to_string_lossy(),
            d.author_email,
            d.authored_at,
            subject,
            body,
            d.files,
            d.insertions,
            d.deletions,
            json!(branches).to_string(),
            coauthors,
            by_agent,
            d.committed_at,
        ],
    )?;
    if n == 0 {
        return Ok(false);
    }
    // Same patch-id = same change rewritten (rebase, cherry-pick): only the newest copy counts.
    if let Some(p) = patch_id {
        let copies: Vec<String> = {
            let mut s = conn.prepare(
                "SELECT sha FROM commits WHERE patch_id=?1 AND project_id IS ?2
                 ORDER BY committed_at DESC, sha DESC",
            )?;
            let rows = s
                .query_map(params![p, project_id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            rows
        };
        if let Some((head, rest)) = copies.split_first() {
            for old in rest {
                conn.execute(
                    "UPDATE commits SET superseded_by=?2 WHERE sha=?1 AND superseded_by IS NOT ?2",
                    params![old, head],
                )?;
            }
        }
    }
    let payload = json!({
        "sha": d.sha, "repo": root, "subject": subject, "branches": branches,
        "files": d.files, "insertions": d.insertions, "deletions": d.deletions,
        "by_agent": by_agent, "rewrite": origin == Origin::Rewrite, "reflog_ts": reflog_ts,
    });
    let e = NewEvent {
        ts: d.authored_at,
        kind: "commit",
        source: SOURCE,
        source_ref: &d.sha,
        project_id,
        payload: &payload,
    };
    store::insert_event(conn, ctx.clock, &e)?;
    Ok(true)
}

// ---- running git

fn git_out(dir: Option<&Path>, args: &[&str]) -> Option<String> {
    let mut c = Command::new("git");
    if let Some(d) = dir {
        c.arg("-C").arg(d);
    }
    let o = c.args(args).stderr(Stdio::null()).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn git_out_dir(gitdir: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git")
        .arg("--git-dir")
        .arg(gitdir)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn git_stdin(gitdir: &Path, args: &[&str], input: &str) -> Option<String> {
    let mut child = Command::new("git")
        .arg("--git-dir")
        .arg(gitdir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Write on a thread: a big batch must not deadlock against a full stdout pipe.
    let mut stdin = child.stdin.take()?;
    let data = input.to_string();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(data.as_bytes());
        let _ = stdin.write_all(b"\n");
    });
    let out = child.wait_with_output().ok()?;
    let _ = writer.join();
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Author times of your commits across all branches in the last `days`, and how many repos were
/// looked at, for the backfill dry run (read-only: nothing is stored).
pub fn commit_times(ctx: &Ctx<'_>, days: u32) -> Result<(Vec<i64>, usize), String> {
    let emails = my_emails(ctx).map_err(|e| e.to_string())?;
    let since = ctx.now - i64::from(days) * 86_400;
    let gitdirs = known_gitdirs(ctx.conn).map_err(|e| e.to_string())?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut times = Vec::new();
    for g in &gitdirs {
        let text = git_out_dir(
            g,
            &[
                "log",
                "--all",
                "--no-merges",
                &format!("--since={since}"),
                "--format=%H%x09%ae%x09%at",
            ],
        )
        .unwrap_or_default();
        for l in text.lines() {
            let mut p = l.split('\t');
            if let (Some(sha), Some(e), Some(at)) = (p.next(), p.next(), p.next()) {
                if emails.contains(&e.to_ascii_lowercase()) && seen.insert(sha.to_string()) {
                    times.push(at.parse().unwrap_or(0));
                }
            }
        }
    }
    Ok((times, gitdirs.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{write, Env};
    use katniss_core::store::Resolution;

    const ME: &str = "me@example.com";

    fn git(dir: &Path, args: &[&str], date: &str) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// A repo at `<home>/Projects/<name>` with identity set, one root commit on `main`.
    fn repo(env: &Env, name: &str, date: &str) -> PathBuf {
        let dir = env.home().join("Projects").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"], date);
        git(&dir, &["config", "user.email", ME], date);
        git(&dir, &["config", "user.name", "Me"], date);
        git(
            &dir,
            &[
                "remote",
                "add",
                "origin",
                &format!("https://github.com/Me/{name}.git"),
            ],
            date,
        );
        commit(&dir, "README.md", "hello\n", "first", date);
        dir
    }

    fn commit(dir: &Path, file: &str, text: &str, msg: &str, date: &str) -> String {
        write(&dir.join(file), text);
        git(dir, &["add", "."], date);
        git(dir, &["commit", "-q", "-m", msg], date);
        git(dir, &["rev-parse", "HEAD"], date)
    }

    fn env_with_roots(name: &str) -> Env {
        let mut env = Env::new(name);
        env.config.projects.code_roots = vec!["~/Projects".into()];
        env
    }

    // 2026-11-19 12:00 UTC-ish; every date below is within the 7-day window of NOW.
    const NOW: i64 = 1_795_089_600;
    const D1: &str = "2026-11-18T10:00:00+0530";
    const D2: &str = "2026-11-18T11:00:00+0530";
    const D3: &str = "2026-11-18T12:00:00+0530";

    fn counts(env: &Env) -> (i64, i64, i64, i64) {
        let n = |k: &str| -> i64 {
            env.conn
                .query_row("SELECT count(*) FROM events WHERE kind=?1", [k], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        (
            n("commit"),
            n("push"),
            n("branch_create"),
            env.count("commits"),
        )
    }

    #[test]
    fn a_reflog_line_without_a_message_parses_and_an_empty_git_dir_is_not_a_repo() {
        let l = "0000000000000000000000000000000000000000 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa Jane <j@x> 1700000000 +0530";
        let p = parse_reflog_line(l).unwrap();
        assert_eq!((p.message.as_str(), p.ts), ("", 1_700_000_000));
        let env = Env::new("emptygit");
        let d = env.home().join("Work");
        std::fs::create_dir_all(d.join(".git")).unwrap();
        assert!(!has_git(&d));
        let mut found = Vec::new();
        walk(&d, 0, &mut found);
        assert!(found.is_empty());
    }

    #[test]
    fn parses_reflog_lines_and_refuses_garbage() {
        let l = "0000000000000000000000000000000000000000 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa Jane Q. Doe <Jane@Example.com> 1700000000 +0530\tcommit (initial): first";
        let p = parse_reflog_line(l).unwrap();
        assert_eq!(p.name, "Jane Q. Doe");
        assert_eq!(p.email, "jane@example.com");
        assert_eq!(
            (p.ts, p.message.as_str()),
            (1_700_000_000, "commit (initial): first")
        );
        assert!(parse_reflog_line("not a reflog line").is_none());
        assert!(parse_reflog_line("zz zz x <a@b> 1 +0\tm").is_none());
        assert_eq!(commit_origin("commit (amend): x"), Origin::Amend);
        assert_eq!(commit_origin("rebase (pick): x"), Origin::Rewrite);
        assert_eq!(commit_origin("checkout: moving from a to b"), Origin::Other);
        assert_eq!(commit_origin("pull: Fast-forward"), Origin::Other);
    }

    #[test]
    fn commits_and_branches_are_collected_once_and_a_second_run_changes_nothing() {
        let env = env_with_roots("basic");
        let dir = repo(&env, "app", D1);
        git(&dir, &["checkout", "-q", "-b", "feature/x"], D2);
        commit(
            &dir,
            "a.txt",
            "one\ntwo\n",
            "add a (Co-authored-by test)",
            D2,
        );
        git(
            &dir,
            &[
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "with agent\n\nCo-Authored-By: Claude <noreply@anthropic.com>",
            ],
            D3,
        );

        let r1 = run(&env.ctx(NOW)).unwrap();
        assert_eq!(r1.errors, 0, "{:?}", r1.samples);
        let c1 = counts(&env);
        assert_eq!(c1.0, 3, "three commits: {c1:?}");
        assert!(c1.2 >= 1, "feature/x creation: {c1:?}");
        let by_agent: i64 = env
            .conn
            .query_row("SELECT count(*) FROM commits WHERE by_agent=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(by_agent, 1);
        let (files, ins, project): (i64, i64, String) = env
            .conn
            .query_row(
                "SELECT c.files, c.insertions, p.key FROM commits c JOIN projects p ON p.id=c.project_id
                 WHERE c.subject LIKE 'add a%'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((files, ins, project.as_str()), (1, 2, "github.com/me/app"));
        let branches: String = env
            .conn
            .query_row(
                "SELECT branches FROM commits WHERE subject LIKE 'add a%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(branches.contains("feature/x"), "{branches}");

        // Idempotence: the same run again, and again after a "restart" (new connection state is the DB).
        let r2 = run(&env.ctx(NOW + 30)).unwrap();
        assert_eq!(counts(&env), c1);
        assert_eq!(r2.records, 0, "nothing new: {r2:?}");
        let r3 = run(&env.ctx(NOW + 60 * 20)).unwrap(); // a sweep is due again
        assert_eq!(counts(&env), c1);
        assert_eq!(r3.records, 0);
    }

    #[test]
    fn other_peoples_commits_do_not_count() {
        let env = env_with_roots("others");
        let dir = repo(&env, "app", D1);
        write(&dir.join("o.txt"), "theirs\n");
        git(&dir, &["add", "."], D2);
        git(
            &dir,
            &[
                "-c",
                "user.email=other@example.com",
                "commit",
                "-q",
                "-m",
                "theirs",
                "--author=Other <other@example.com>",
            ],
            D2,
        );
        run(&env.ctx(NOW)).unwrap();
        let subjects: Vec<String> = env
            .conn
            .prepare("SELECT subject FROM commits ORDER BY subject")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(subjects, ["first"]);
    }

    #[test]
    fn a_rebase_counts_the_change_once() {
        let env = env_with_roots("rebase");
        let dir = repo(&env, "app", D1);
        git(&dir, &["checkout", "-q", "-b", "topic"], D1);
        let old = commit(&dir, "t.txt", "topic work\n", "topic change", D2);
        git(&dir, &["checkout", "-q", "main"], D2);
        commit(&dir, "m.txt", "main moves\n", "main change", D3);
        run(&env.ctx(NOW)).unwrap();
        assert_eq!(counts(&env).3, 3);

        git(&dir, &["checkout", "-q", "topic"], D3);
        git(&dir, &["rebase", "-q", "main"], "2026-11-18T13:00:00+0530");
        let new = git(&dir, &["rev-parse", "HEAD"], D3);
        assert_ne!(old, new, "rebase rewrote the commit");
        run(&env.ctx(NOW + 40)).unwrap();

        let sup: Option<String> = env
            .conn
            .query_row(
                "SELECT superseded_by FROM commits WHERE sha=?1",
                [&old],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            sup.as_deref(),
            Some(new.as_str()),
            "the old copy points at the new"
        );
        let live: i64 = env
            .conn
            .query_row(
                "SELECT count(*) FROM commits WHERE subject='topic change' AND superseded_by IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(live, 1, "one logical change");
        let before = counts(&env);
        run(&env.ctx(NOW + 80)).unwrap();
        assert_eq!(counts(&env), before);
    }

    #[test]
    fn amend_supersedes_the_amended_commit() {
        let env = env_with_roots("amend");
        let dir = repo(&env, "app", D1);
        let first = commit(&dir, "a.txt", "v1\n", "wip", D2);
        run(&env.ctx(NOW)).unwrap();
        write(&dir.join("a.txt"), "v2\n");
        git(&dir, &["add", "."], D3);
        git(&dir, &["commit", "-q", "--amend", "-m", "final"], D3);
        let second = git(&dir, &["rev-parse", "HEAD"], D3);
        run(&env.ctx(NOW + 40)).unwrap();
        let sup: Option<String> = env
            .conn
            .query_row(
                "SELECT superseded_by FROM commits WHERE sha=?1",
                [&first],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sup.as_deref(), Some(second.as_str()));
    }

    #[test]
    fn pushes_are_events_with_the_commit_count() {
        let env = env_with_roots("push");
        let dir = repo(&env, "app", D1);
        let bare = env.root.join("remote.git");
        git(
            &env.root,
            &["init", "-q", "--bare", bare.to_str().unwrap()],
            D1,
        );
        git(
            &dir,
            &["remote", "set-url", "origin", bare.to_str().unwrap()],
            D1,
        );
        git(&dir, &["push", "-q", "-u", "origin", "main"], D1);
        run(&env.ctx(NOW)).unwrap();
        commit(&dir, "b.txt", "b\n", "second", D2);
        commit(&dir, "c.txt", "c\n", "third", D3);
        git(&dir, &["push", "-q", "origin", "main"], D3);
        run(&env.ctx(NOW + 40)).unwrap();
        let pushes: Vec<(bool, Option<i64>)> = env
            .conn
            .prepare("SELECT json_extract(payload,'$.new_branch'), json_extract(payload,'$.commits') FROM events WHERE kind='push' ORDER BY ts")
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, i64>(0)? == 1, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(pushes, [(true, None), (false, Some(2))]);
        let before = counts(&env);
        run(&env.ctx(NOW + 80)).unwrap();
        assert_eq!(counts(&env), before, "idempotent");
    }

    #[test]
    fn a_shrunk_reflog_restarts_without_duplicates() {
        let env = env_with_roots("shrink");
        let dir = repo(&env, "app", D1);
        commit(&dir, "a.txt", "a\n", "second", D2);
        run(&env.ctx(NOW)).unwrap();
        let before = counts(&env);
        // Expire the reflog: the file shrinks (or is recreated with a new inode).
        git(&dir, &["reflog", "expire", "--expire=now", "--all"], D3);
        commit(&dir, "b.txt", "b\n", "third", D3);
        run(&env.ctx(NOW + 40)).unwrap();
        let after = counts(&env);
        assert_eq!(
            after.0,
            before.0 + 1,
            "only the new commit: {before:?} → {after:?}"
        );
        run(&env.ctx(NOW + 80)).unwrap();
        assert_eq!(counts(&env), after);
    }

    #[test]
    fn worktrees_share_one_project_and_commits_are_not_doubled() {
        let env = env_with_roots("wt");
        let dir = repo(&env, "app", D1);
        let wt = env.home().join("Projects/app.worktrees/feat");
        std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
        git(
            &dir,
            &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()],
            D1,
        );
        commit(&wt, "w.txt", "w\n", "in worktree", D2);
        run(&env.ctx(NOW)).unwrap();
        let (n, projects): (i64, i64) = env
            .conn
            .query_row(
                "SELECT count(*), count(distinct project_id) FROM commits WHERE subject='in worktree'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((n, projects), (1, 1));
        let repos = env.count("repos");
        assert_eq!(repos, 2, "main tree and the worktree are both known");
        assert_eq!(env.count("projects"), 1);
    }

    #[test]
    fn excluded_projects_are_never_collected() {
        let mut env = env_with_roots("excl");
        env.config.projects.exclude = vec!["github.com/me/secret".into()];
        let dir = repo(&env, "secret", D1);
        commit(&dir, "s.txt", "s\n", "secret work", D2);
        let ign = repo(&env, "ignored", D1);
        write(&ign.join(".katnissignore"), "");
        commit(&ign, "s.txt", "s\n", "ignored work", D2);
        let ok = repo(&env, "open", D1);
        commit(&ok, "s.txt", "s\n", "open work", D2);
        run(&env.ctx(NOW)).unwrap();
        let subjects: Vec<String> = env
            .conn
            .prepare("SELECT subject FROM commits ORDER BY subject")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(subjects, ["first", "open work"]);
        let excluded: i64 = env
            .conn
            .query_row("SELECT count(*) FROM projects WHERE excluded=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(excluded, 2);
    }

    #[test]
    fn commit_text_is_redacted_before_it_is_stored() {
        let env = env_with_roots("redact");
        let dir = repo(&env, "app", D1);
        let secret = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        commit(
            &dir,
            "a.txt",
            "a\n",
            &format!("use token {secret} here"),
            D2,
        );
        run(&env.ctx(NOW)).unwrap();
        let subject: String = env
            .conn
            .query_row(
                "SELECT subject FROM commits WHERE subject LIKE 'use token%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!subject.contains("ghp_"), "{subject}");
        assert!(subject.contains("redacted"));
    }

    #[test]
    fn a_missing_repo_dir_is_skipped_not_fatal() {
        let env = env_with_roots("gone");
        let dir = repo(&env, "app", D1);
        run(&env.ctx(NOW)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let r = run(&env.ctx(NOW + 40)).unwrap();
        assert_eq!(r.errors, 0);
    }

    #[test]
    fn resolve_repo_still_names_the_project_for_deleted_worktree_dirs() {
        // The persisted repos table (written at discovery) is what a later session collector uses.
        let env = env_with_roots("deleted");
        let dir = repo(&env, "app", D1);
        run(&env.ctx(NOW)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let mut r = Resolver::new(&[], NOW);
        let got = r.for_dir(&env.conn, &dir.join("src")).unwrap();
        assert!(
            matches!(got, Resolution::Project { ref key, .. } if key == "github.com/me/app"),
            "{got:?}"
        );
    }
}
