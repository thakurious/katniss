//! Note contents (PLAN A4.2): Markdown built from the database by plain Rust functions, one per note
//! type. Nothing here calls a model; the wording comes from the session summaries A3 already stored.
//! A note's id is `<type>:<key>`; its path is decided once (see `Vault::write`) and links use whatever
//! path the note really has, so a note the user moved is still linked correctly.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use almanac_core::day::DayClock;
use chrono::TimeZone;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as Json;

use crate::names::sanitize;
use crate::{Note, Value};

/// What every renderer needs.
pub struct Ctx<'a> {
    pub conn: &'a Connection,
    pub clock: &'a DayClock,
    /// `vault.root`, `Almanac` by default.
    pub root: &'a str,
    /// `vault.daybook_dir`, `Daybook` by default.
    pub daybook_dir: &'a str,
}

impl Ctx<'_> {
    /// `[[path|label]]` for a note, using its real path when it exists.
    pub fn link(&self, id: &str, default_rel: &str, label: &str) -> String {
        let rel: String = self
            .conn
            .query_row(
                "SELECT path FROM vault_files WHERE almanac_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or_else(|| default_rel.to_string());
        let rel = rel.strip_suffix(".md").unwrap_or(&rel);
        format!("[[{rel}|{}]]", label.replace(['|', '[', ']'], " "))
    }

    pub(crate) fn local(&self, ts: i64) -> chrono::DateTime<chrono_tz::Tz> {
        self.clock
            .tz
            .timestamp_opt(ts, 0)
            .single()
            .unwrap_or_else(|| self.clock.tz.timestamp_opt(0, 0).unwrap())
    }

    pub(crate) fn hm(&self, ts: i64) -> String {
        self.local(ts).format("%H:%M").to_string()
    }

    pub(crate) fn date(&self, ts: i64) -> String {
        self.clock.day_key(ts)
    }

    pub fn daybook_rel(&self, day: &str) -> String {
        format!("{}/{}/{day}.md", self.daybook_dir, &day[..4.min(day.len())])
    }

    /// The name a project goes by in paths: its own name, plus the repo when another project (an older
    /// local checkout of the same repo, say) has the same name.
    pub fn project_label(&self, key: &str, name: &str) -> String {
        let clash: i64 = self
            .conn
            .query_row(
                "SELECT count(*) FROM projects WHERE name=?1 AND id < (SELECT id FROM projects WHERE key=?2)",
                params![name, key],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if clash == 0 {
            name.to_string()
        } else {
            let tail = key
                .trim_start_matches("local:")
                .trim_start_matches("github.com/");
            format!("{name} ({tail})")
        }
    }

    pub fn project_rel(&self, key: &str, name: &str) -> String {
        format!(
            "{}/Projects/{}.md",
            self.root,
            sanitize(&self.project_label(key, name))
        )
    }

    /// A feature's note is named by its title; the slug (often a ticket key) is only the fallback,
    /// because a Jira number is an alias for a feature, not its name (D19).
    pub fn feature_rel(&self, project_label: &str, slug: &str, title: &str) -> String {
        let name = if title_is_a_key(title) { slug } else { title };
        format!(
            "{}/Features/{}/{}.md",
            self.root,
            sanitize(project_label),
            sanitize(name)
        )
    }

    pub fn pr_rel(&self, repo: &str, number: i64, title: &str) -> String {
        // `#` can't appear in a wikilink target (it starts a heading reference), so "PR 7 title".
        let name = sanitize(&format!("PR {number} {title}"));
        let repo = repo
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(repo);
        format!("{}/PRs/{}/{name}.md", self.root, sanitize(repo))
    }

    pub fn meeting_rel(&self, started: i64, title: &str) -> String {
        let l = self.local(started);
        let name = sanitize(&format!(
            "{} {} {title}",
            l.format("%Y-%m-%d"),
            l.format("%H%M")
        ));
        format!("{}/Meetings/{}/{name}.md", self.root, l.format("%Y"))
    }

    pub fn session_rel(&self, started: i64, tool: &str, title: &str) -> String {
        let l = self.local(started);
        let name = sanitize(&format!(
            "{} {} {tool} · {title}",
            l.format("%Y-%m-%d"),
            l.format("%H%M")
        ));
        format!("{}/Sessions/{}/{name}.md", self.root, l.format("%Y/%m"))
    }
}

pub(crate) fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

pub(crate) fn strings(v: &Json, key: &str) -> Vec<String> {
    v[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub(crate) fn bullets(out: &mut String, heading: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n## {heading}");
    for i in items {
        let _ = writeln!(out, "- {i}");
    }
}

/// A GitHub URL for a commit or PR when the project key says it lives there.
fn commit_link(project_key: &str, sha: &str) -> String {
    let short = &sha[..8.min(sha.len())];
    match project_key.strip_prefix("github.com/") {
        Some(repo) => format!("[`{short}`](https://github.com/{repo}/commit/{sha})"),
        None => format!("`{short}`"),
    }
}

struct SessionRow {
    id: String,
    tool: String,
    title: String,
    branch: Option<String>,
    started: i64,
    last: i64,
    turns: i64,
    project_id: i64,
    feature_id: Option<i64>,
    summary: Json,
}

fn load_session(conn: &Connection, id: &str) -> rusqlite::Result<Option<SessionRow>> {
    conn.query_row(
        "SELECT s.id, s.tool, s.title, s.branch, COALESCE(s.started_at, s.last_at, 0), COALESCE(s.last_at, 0),
                COALESCE(s.turns, 0), s.project_id, s.feature_id, s.summary
         FROM sessions s LEFT JOIN projects p ON p.id = s.project_id
         WHERE s.id=?1 AND s.project_id IS NOT NULL AND COALESCE(p.excluded, 0) = 0 AND s.summary IS NOT NULL",
        [id],
        |r| {
            let summary: String = r.get(9)?;
            Ok(SessionRow {
                id: r.get(0)?,
                tool: r.get(1)?,
                title: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                branch: r.get(3)?,
                started: r.get(4)?,
                last: r.get(5)?,
                turns: r.get(6)?,
                project_id: r.get(7)?,
                feature_id: r.get(8)?,
                summary: serde_json::from_str(&summary).unwrap_or(Json::Null),
            })
        },
    )
    .optional()
}

struct ProjectRow {
    key: String,
    name: String,
}

fn project_of(conn: &Connection, id: i64) -> rusqlite::Result<ProjectRow> {
    conn.query_row("SELECT key, name FROM projects WHERE id=?1", [id], |r| {
        Ok(ProjectRow {
            key: r.get(0)?,
            name: r.get(1)?,
        })
    })
}

struct FeatureRow {
    id: i64,
    slug: String,
    title: String,
    status: String,
    first: i64,
    last: i64,
    project_id: i64,
}

fn load_feature(conn: &Connection, id: i64) -> rusqlite::Result<Option<FeatureRow>> {
    conn.query_row(
        "SELECT f.id, f.slug, COALESCE(f.title, f.slug), COALESCE(f.status, 'active'), COALESCE(f.first_ts, 0),
                COALESCE(f.last_ts, 0), f.project_id
         FROM features f JOIN projects p ON p.id = f.project_id WHERE f.id=?1 AND p.excluded = 0",
        [id],
        |r| {
            Ok(FeatureRow {
                id: r.get(0)?,
                slug: r.get(1)?,
                title: r.get(2)?,
                status: r.get(3)?,
                first: r.get(4)?,
                last: r.get(5)?,
                project_id: r.get(6)?,
            })
        },
    )
    .optional()
}

pub fn session_id(id: &str) -> String {
    format!("session:{id}")
}

pub fn feature_note_id(id: i64) -> String {
    format!("feature:{id}")
}

pub fn pr_note_id(id: &str) -> String {
    format!("pr:{id}")
}

pub fn project_note_id(key: &str) -> String {
    format!("project:{key}")
}

/// The note for one session, or `None` if it has no summary yet or its project is excluded.
pub fn session(c: &Ctx<'_>, id: &str) -> rusqlite::Result<Option<Note>> {
    let Some(s) = load_session(c.conn, id)? else {
        return Ok(None);
    };
    let project = project_of(c.conn, s.project_id)?;
    let feature = match s.feature_id {
        Some(f) => load_feature(c.conn, f)?,
        None => None,
    };
    let title = s.summary["title"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or(&s.title)
        .to_string();
    let outcome = s.summary["outcome"].as_str().unwrap_or("exploration");
    let day = c.date(s.started);

    let span = if c.date(s.last) == day {
        format!("{} to {}", c.hm(s.started), c.hm(s.last))
    } else {
        format!(
            "{} {} to {} {}",
            day,
            c.hm(s.started),
            c.date(s.last),
            c.hm(s.last)
        )
    };
    let mut body = format!(
        "> {outcome} · {} · {} · {span}\n",
        plural(s.turns.max(0) as usize, "prompt"),
        s.tool,
    );
    if let Some(goal) = s.summary["goal"].as_str().filter(|g| !g.is_empty()) {
        let _ = write!(body, "\n## Goal\n{goal}\n");
    }
    bullets(
        &mut body,
        "What changed",
        &strings(&s.summary, "what_changed"),
    );
    bullets(&mut body, "Decisions", &strings(&s.summary, "decisions"));
    bullets(&mut body, "Follow-ups", &strings(&s.summary, "follow_ups"));
    let files: Vec<String> = strings(&s.summary, "files")
        .into_iter()
        .filter(|f| !f.starts_with("/tmp/"))
        .take(20)
        .map(|f| format!("`{f}`"))
        .collect();
    bullets(&mut body, "Files", &files);

    let mut links = String::new();
    let _ = writeln!(
        links,
        "- Project: {}",
        c.link(
            &project_note_id(&project.key),
            &c.project_rel(&project.key, &project.name),
            &project.name
        )
    );
    if let Some(f) = &feature {
        let _ = writeln!(
            links,
            "- Feature: {}",
            c.link(
                &feature_note_id(f.id),
                &c.feature_rel(
                    &c.project_label(&project.key, &project.name),
                    &f.slug,
                    &f.title
                ),
                &f.title
            )
        );
    }
    let _ = writeln!(
        links,
        "- Day: {}",
        c.link(&format!("day:{day}"), &c.daybook_rel(&day), &day)
    );
    if let Some(b) = s.branch.as_deref().filter(|b| !b.is_empty()) {
        let _ = writeln!(links, "- Branch: `{b}`");
    }
    // Commits made while the session ran (the feature's commits near it in time).
    if let Some(fid) = s.feature_id {
        let mut q = c.conn.prepare(
            "SELECT json_extract(payload, '$.sha'), json_extract(payload, '$.subject'), ts FROM events
             WHERE kind='commit' AND feature_id=?1 AND ts BETWEEN ?2 AND ?3 AND NOT EXISTS (SELECT 1 FROM commits c WHERE c.sha=json_extract(events.payload, '$.sha') AND c.superseded_by IS NOT NULL) ORDER BY ts",
        )?;
        let rows: Vec<(String, String, i64)> = q
            .query_map(params![fid, s.started - 600, s.last + 3600], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        if !rows.is_empty() {
            let _ = writeln!(links, "\n## Commits");
            for (sha, subject, _) in rows.iter().take(30) {
                let _ = writeln!(links, "- {} {subject}", commit_link(&project.key, sha));
            }
        }
    }
    // Screenshots taken during the session: a file link (the vault doesn't hold them).
    let mut q = c.conn.prepare(
        "SELECT json_extract(payload, '$.path'), json_extract(payload, '$.name') FROM events
         WHERE kind='screenshot' AND ts BETWEEN ?1 AND ?2 ORDER BY ts LIMIT 8",
    )?;
    let shots: Vec<(String, String)> = q
        .query_map(params![s.started, s.last], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    if !shots.is_empty() {
        let _ = writeln!(links, "\n## Screenshots");
        for (path, name) in shots {
            let _ = writeln!(links, "- [{name}](file://{})", path.replace(' ', "%20"));
        }
    }

    let tickets = strings(&s.summary, "tickets");
    let mut fm: Vec<(String, Value)> = vec![
        ("type".into(), "session".into()),
        ("project".into(), project.name.clone().into()),
        ("date".into(), day.clone().into()),
        ("tools".into(), Value::List(vec![s.tool.clone()])),
        ("status".into(), outcome.into()),
    ];
    if let Some(f) = &feature {
        fm.push(("feature".into(), f.slug.clone().into()));
    }
    if !tickets.is_empty() {
        fm.push((
            "tags".into(),
            Value::List(tickets.iter().map(|t| t.to_lowercase()).collect()),
        ));
    }
    Ok(Some(Note {
        id: session_id(&s.id),
        path: c.session_rel(s.started, &s.tool, &title).into(),
        title,
        frontmatter: fm,
        regions: vec![("summary".into(), body), ("links".into(), links)],
    }))
}

/// The note for one feature: status, what was done (from its sessions), a day-by-day timeline.
pub fn feature(c: &Ctx<'_>, id: i64) -> rusqlite::Result<Option<Note>> {
    let Some(f) = load_feature(c.conn, id)? else {
        return Ok(None);
    };
    let project = project_of(c.conn, f.project_id)?;

    let mut q = c.conn.prepare(
        "SELECT id FROM sessions WHERE feature_id=?1 AND summary IS NOT NULL ORDER BY COALESCE(started_at, last_at), id",
    )?;
    let session_ids: Vec<String> = q.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut sessions = Vec::new();
    for sid in &session_ids {
        if let Some(s) = load_session(c.conn, sid)? {
            sessions.push(s);
        }
    }
    let mut q = c.conn.prepare(
        "SELECT ts, json_extract(payload, '$.sha'), json_extract(payload, '$.subject') FROM events
         WHERE kind='commit' AND feature_id=?1 AND NOT EXISTS (SELECT 1 FROM commits c WHERE c.sha=json_extract(events.payload, '$.sha') AND c.superseded_by IS NOT NULL) ORDER BY ts",
    )?;
    let commits: Vec<(i64, String, String)> = q
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let mut q = c.conn.prepare(
        "SELECT DISTINCT json_extract(payload, '$.pr') FROM events
         WHERE kind IN ('pr_open','pr_merge','pr_close','pr_update','pr_review') AND feature_id=?1",
    )?;
    let pr_ids: Vec<String> = q
        .query_map([id], |r| r.get::<_, Option<String>>(0))?
        .filter_map(|r| r.ok().flatten())
        .collect();
    let mut prs = Vec::new();
    for pid in &pr_ids {
        if let Some(p) = load_pr(c.conn, pid)? {
            prs.push(p);
        }
    }
    prs.sort_by_key(|p| p.created);

    let mut summary = format!(
        "**Status:** {} · {} to {} · {} · {} · {}\n",
        f.status,
        c.date(f.first),
        c.date(f.last),
        plural(sessions.len(), "session"),
        plural(commits.len(), "commit"),
        plural(prs.len(), "PR")
    );
    if !prs.is_empty() {
        let _ = writeln!(summary, "\n## Pull requests");
        for p in &prs {
            let _ = writeln!(
                summary,
                "- {} · {}",
                c.link(
                    &pr_note_id(&p.id),
                    &c.pr_rel(&p.repo, p.number, &p.title),
                    &format!("#{} {}", p.number, p.title)
                ),
                p.state
            );
        }
    }
    if !sessions.is_empty() {
        let _ = writeln!(summary, "\n## What was done");
        for s in &sessions {
            let title = s.summary["title"].as_str().unwrap_or(&s.title);
            let goal = s.summary["goal"].as_str().unwrap_or("");
            let outcome = s.summary["outcome"].as_str().unwrap_or("exploration");
            let link = c.link(
                &session_id(&s.id),
                &c.session_rel(s.started, &s.tool, title),
                title,
            );
            let _ = writeln!(summary, "- {} {link} ({outcome}) {goal}", c.date(s.started));
        }
        let mut seen = BTreeSet::new();
        let follow: Vec<String> = sessions
            .iter()
            .rev()
            .take(5)
            .flat_map(|s| strings(&s.summary, "follow_ups"))
            .filter(|f| seen.insert(f.clone()))
            .take(12)
            .collect();
        bullets(
            &mut summary,
            "Follow-ups from the latest sessions (may be done)",
            &follow,
        );
    }

    // Timeline: everything on one axis, grouped by day.
    let mut events: Vec<(i64, String)> = Vec::new();
    for s in &sessions {
        let title = s.summary["title"].as_str().unwrap_or(&s.title);
        events.push((
            s.started,
            format!(
                "{} session {}",
                c.hm(s.started),
                c.link(
                    &session_id(&s.id),
                    &c.session_rel(s.started, &s.tool, title),
                    title
                )
            ),
        ));
    }
    for (ts, sha, subject) in &commits {
        events.push((
            *ts,
            format!("{} {} {subject}", c.hm(*ts), commit_link(&project.key, sha)),
        ));
    }
    for p in &prs {
        events.push((
            p.created,
            format!("{} opened PR #{} {}", c.hm(p.created), p.number, p.title),
        ));
        if p.merged > 0 {
            events.push((
                p.merged,
                format!("{} merged PR #{}", c.hm(p.merged), p.number),
            ));
        }
    }
    events.sort();
    let dropped = events.len().saturating_sub(300);
    events.truncate(300);
    let mut timeline = String::new();
    let mut day = String::new();
    for (ts, line) in events {
        let d = c.date(ts);
        if d != day {
            if !day.is_empty() {
                timeline.push('\n');
            }
            let _ = writeln!(timeline, "### {d}");
            day = d;
        }
        let _ = writeln!(timeline, "- {line}");
    }
    if dropped > 0 {
        let _ = writeln!(timeline, "\n_{dropped} later items not shown._");
    }

    let tools: BTreeSet<String> = sessions.iter().map(|s| s.tool.clone()).collect();
    let fm: Vec<(String, Value)> = vec![
        ("type".into(), "feature".into()),
        ("project".into(), project.name.clone().into()),
        ("feature".into(), f.slug.clone().into()),
        ("date".into(), c.date(f.first).into()),
        ("tools".into(), Value::List(tools.into_iter().collect())),
        ("status".into(), f.status.clone().into()),
    ];
    Ok(Some(Note {
        id: feature_note_id(f.id),
        path: c
            .feature_rel(
                &c.project_label(&project.key, &project.name),
                &f.slug,
                &f.title,
            )
            .into(),
        title: f.title.clone(),
        frontmatter: fm,
        regions: vec![("summary".into(), summary), ("timeline".into(), timeline)],
    }))
}

struct PrRow {
    id: String,
    repo: String,
    number: i64,
    title: String,
    state: String,
    branch: String,
    base: String,
    url: String,
    body: String,
    additions: i64,
    deletions: i64,
    review: String,
    created: i64,
    merged: i64,
    project_id: Option<i64>,
}

fn load_pr(conn: &Connection, id: &str) -> rusqlite::Result<Option<PrRow>> {
    conn.query_row(
        "SELECT r.id, r.number, COALESCE(r.title, ''), COALESCE(r.state, ''), COALESCE(r.branch, ''), COALESCE(r.base, ''),
                COALESCE(r.url, ''), COALESCE(r.body, ''), COALESCE(r.additions, 0), COALESCE(r.deletions, 0),
                COALESCE(r.review_state, ''), COALESCE(r.created_at, r.updated_at, 0), COALESCE(r.merged_at, 0), r.project_id
         FROM prs r LEFT JOIN projects p ON p.id = r.project_id
         WHERE lower(r.id)=lower(?1) AND COALESCE(p.excluded, 0) = 0",
        [id],
        |r| {
            let id: String = r.get(0)?;
            Ok(PrRow {
                repo: id.split('#').next().unwrap_or("").to_string(),
                id,
                number: r.get(1)?,
                title: r.get(2)?,
                state: r.get(3)?,
                branch: r.get(4)?,
                base: r.get(5)?,
                url: r.get(6)?,
                body: r.get(7)?,
                additions: r.get(8)?,
                deletions: r.get(9)?,
                review: r.get(10)?,
                created: r.get(11)?,
                merged: r.get(12)?,
                project_id: r.get(13)?,
            })
        },
    )
    .optional()
}

pub fn pr(c: &Ctx<'_>, id: &str) -> rusqlite::Result<Option<Note>> {
    let Some(p) = load_pr(c.conn, id)? else {
        return Ok(None);
    };
    let project = match p.project_id {
        Some(pid) => Some(project_of(c.conn, pid)?),
        None => None,
    };
    let mut body = format!(
        "**{}** · `{}` → `{}` · +{} −{}",
        if p.merged > 0 { "merged" } else { &p.state },
        p.branch,
        p.base,
        p.additions,
        p.deletions
    );
    if !p.review.is_empty() {
        let _ = write!(body, " · review: {}", p.review);
    }
    if !p.url.is_empty() {
        let _ = write!(body, "\n\n[Open on GitHub]({})", p.url);
    }
    let text: String = p.body.chars().take(2000).collect();
    if !text.trim().is_empty() {
        let _ = write!(body, "\n\n## Description\n{}", text.trim());
    }
    let mut links = String::new();
    let feature_id: Option<i64> = c
        .conn
        .query_row(
            "SELECT feature_id FROM events WHERE kind IN ('pr_open','pr_merge') AND lower(json_extract(payload, '$.pr'))=lower(?1)
               AND feature_id IS NOT NULL LIMIT 1",
            [&p.id],
            |r| r.get(0),
        )
        .optional()?;
    if let (Some(fid), Some(pr)) = (feature_id, &project) {
        if let Some(f) = load_feature(c.conn, fid)? {
            let _ = writeln!(
                links,
                "- Feature: {}",
                c.link(
                    &feature_note_id(f.id),
                    &c.feature_rel(&c.project_label(&pr.key, &pr.name), &f.slug, &f.title),
                    &f.title
                )
            );
        }
    }
    if let Some(pr) = &project {
        let _ = writeln!(
            links,
            "- Project: {}",
            c.link(
                &project_note_id(&pr.key),
                &c.project_rel(&pr.key, &pr.name),
                &pr.name
            )
        );
    }
    let mut fm: Vec<(String, Value)> = vec![
        ("type".into(), "pr".into()),
        ("date".into(), c.date(p.created).into()),
        (
            "status".into(),
            if p.merged > 0 {
                "merged".into()
            } else {
                p.state.clone().into()
            },
        ),
    ];
    if let Some(pr) = &project {
        fm.insert(1, ("project".into(), pr.name.clone().into()));
    }
    Ok(Some(Note {
        id: pr_note_id(&p.id),
        path: c.pr_rel(&p.repo, p.number, &p.title).into(),
        title: format!("#{} {}", p.number, p.title),
        frontmatter: fm,
        regions: vec![("summary".into(), body), ("links".into(), links)],
    }))
}

pub fn project(c: &Ctx<'_>, id: i64, now: i64) -> rusqlite::Result<Option<Note>> {
    let Some((key, name)) = c
        .conn
        .query_row(
            "SELECT key, name FROM projects WHERE id=?1 AND excluded=0",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let week = now - 7 * 86_400;
    let count = |sql: &str| -> rusqlite::Result<i64> {
        c.conn.query_row(sql, params![id, week], |r| r.get(0))
    };
    let commits =
        count("SELECT count(*) FROM events WHERE kind='commit' AND project_id=?1 AND ts>=?2")?;
    let sessions =
        count("SELECT count(*) FROM sessions WHERE project_id=?1 AND COALESCE(last_at, 0)>=?2")?;
    let mut body = format!("**This week:** {commits} commits · {sessions} sessions\n");
    let mut q = c.conn.prepare(
        "SELECT id FROM features WHERE project_id=?1 AND COALESCE(status, 'active') IN ('active', 'merged')
         ORDER BY COALESCE(last_ts, 0) DESC LIMIT 40",
    )?;
    let ids: Vec<i64> = q.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let mut feats = String::new();
    for fid in ids {
        if let Some(f) = load_feature(c.conn, fid)? {
            let _ = writeln!(
                feats,
                "- {} · {} · {}",
                c.link(
                    &feature_note_id(f.id),
                    &c.feature_rel(&c.project_label(&key, &name), &f.slug, &f.title),
                    &f.title
                ),
                f.status,
                c.date(f.last)
            );
        }
    }
    if !feats.is_empty() {
        let _ = write!(body, "\n## Features (newest first)\n{feats}");
    }
    let mut q = c.conn.prepare(
        "SELECT day, count(*) FROM events WHERE project_id=?1 AND kind IN ('commit','session') AND ts>=?2
         GROUP BY day ORDER BY day DESC LIMIT 14",
    )?;
    let days: Vec<(String, i64)> = q
        .query_map(params![id, now - 30 * 86_400], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<Result<_, _>>()?;
    if !days.is_empty() {
        let _ = writeln!(body, "\n## Recent days");
        for (d, n) in days {
            let _ = writeln!(
                body,
                "- {} · {n} items",
                c.link(&format!("day:{d}"), &c.daybook_rel(&d), &d)
            );
        }
    }
    Ok(Some(Note {
        id: project_note_id(&key),
        path: c.project_rel(&key, &name).into(),
        title: name.clone(),
        frontmatter: vec![
            ("type".into(), "project".into()),
            ("project".into(), name.clone().into()),
            ("tags".into(), Value::List(vec!["project".into()])),
        ],
        regions: vec![("summary".into(), body)],
    }))
}

/// The dashboard: where to start. Bases embeds carry the live lists.
pub fn home(c: &Ctx<'_>, now: i64) -> rusqlite::Result<Note> {
    let today = c.date(now);
    let mut body = format!(
        "**Today:** {} · {}\n\n## Active features\n![[{}/Bases/Features.base]]\n\n## Recent sessions\n![[{}/Bases/Sessions.base]]\n\n## Pull requests\n![[{}/Bases/PRs.base]]\n",
        c.link(&format!("day:{today}"), &c.daybook_rel(&today), &today),
        c.link("todos", &format!("{}/Todos.md", c.root), "Todos"),
        c.root,
        c.root,
        c.root
    );
    let mut q = c.conn.prepare(
        "SELECT name, key FROM projects WHERE excluded=0 AND EXISTS (SELECT 1 FROM events e WHERE e.project_id=projects.id AND e.ts>=?1)
         ORDER BY name",
    )?;
    let projects: Vec<(String, String)> = q
        .query_map([now - 30 * 86_400], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    if !projects.is_empty() {
        let _ = writeln!(body, "\n## Projects (active in the last 30 days)");
        for (name, key) in projects {
            let _ = writeln!(
                body,
                "- {}",
                c.link(&project_note_id(&key), &c.project_rel(&key, &name), &name)
            );
        }
    }
    Ok(Note {
        id: "home".into(),
        path: format!("{}/Home.md", c.root).into(),
        title: "Almanac".into(),
        frontmatter: vec![("type".into(), "home".into())],
        regions: vec![("dashboard".into(), body)],
    })
}

/// True when a title is only a ticket key such as `AD-1613` or `AD 2089`, which names nothing.
fn title_is_a_key(title: &str) -> bool {
    let t = title.trim();
    let Some((prefix, number)) = t.split_once(['-', ' ']) else {
        return t.is_empty();
    };
    !prefix.is_empty()
        && prefix.len() <= 6
        && prefix.chars().all(|c| c.is_ascii_alphabetic())
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod name_tests {
    use super::title_is_a_key;

    #[test]
    fn a_bare_ticket_key_is_not_a_name() {
        for t in ["AD-1613", "ad 2089", "", " AS-7 "] {
            assert!(title_is_a_key(t), "{t:?}");
        }
        for t in [
            "AD-307: auto-reject",
            "Ad hoc support fixes",
            "Zoe zellij IDE",
        ] {
            assert!(!title_is_a_key(t), "{t:?}");
        }
    }
}
