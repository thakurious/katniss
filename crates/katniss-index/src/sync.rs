//! Keeps `chunks` in step with the entities it covers. An entity's text is hashed; only an entity
//! whose hash changed is re-chunked, so a run with nothing new reads and writes almost nothing, and
//! running twice gives the same rows. Entities of excluded projects get no chunks (§1.5), and chunks
//! of entities that no longer exist are removed.

use katniss_core::redact::redact;
use katniss_core::store::clip;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::chunk::chunks;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    /// Entities indexed for the first time.
    pub added: usize,
    /// Entities whose text changed.
    pub updated: usize,
    pub unchanged: usize,
    /// Entities whose chunks were dropped (deleted, or their project was excluded).
    pub removed: usize,
}

struct Entity {
    kind: &'static str,
    id: String,
    project_id: Option<i64>,
    ts: i64,
    title: String,
    text: String,
}

pub fn sync(conn: &Connection) -> rusqlite::Result<Stats> {
    sync_with(conn, None)
}

/// [`sync`] and, when `files` is the folder of files downloaded from Slack (`katniss_core::slackfiles`), those too: each
/// one with a text found in it becomes a `file` entity. Without the folder the `file` chunks are left alone (a sync that
/// can't see the folder must not forget them).
pub fn sync_with(conn: &Connection, files: Option<&std::path::Path>) -> rusqlite::Result<Stats> {
    let mut stats = Stats::default();
    // Immediate, not deferred: it reads, then writes, and a deferred transaction fails at once with "database is locked"
    // (the busy wait does not apply) when another connection commits in between.
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let mut live: Vec<(&'static str, String)> = Vec::new();
    for e in sessions(&tx)?
        .into_iter()
        .chain(commits(&tx)?)
        .chain(prs(&tx)?)
        .chain(todos(&tx)?)
        .chain(meetings(&tx)?)
        .chain(files.map(slack_files).unwrap_or_default())
    {
        live.push((e.kind, e.id.clone()));
        apply(&tx, &e, &mut stats)?;
    }
    // Whatever has chunks but is no longer live (deleted, excluded, superseded) loses them.
    let known: Vec<(String, String)> = {
        let mut s = tx.prepare("SELECT DISTINCT entity_type, entity_id FROM chunks")?;
        let rows = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        rows
    };
    let live: std::collections::HashSet<(&str, &str)> =
        live.iter().map(|(k, i)| (*k, i.as_str())).collect();
    for (kind, id) in known {
        if kind == "file" && files.is_none() {
            continue;
        }
        if !live.contains(&(kind.as_str(), id.as_str())) {
            tx.execute(
                "DELETE FROM chunks WHERE entity_type=?1 AND entity_id=?2",
                params![kind, id],
            )?;
            stats.removed += 1;
        }
    }
    tx.commit()?;
    Ok(stats)
}

fn apply(conn: &Connection, e: &Entity, stats: &mut Stats) -> rusqlite::Result<()> {
    let text = redact(&e.text).text;
    let title = redact(&e.title).text;
    let hash = hex(&Sha256::digest(
        format!("{}\u{1}{}\u{1}{:?}\u{1}{}", title, text, e.project_id, e.ts).as_bytes(),
    ));
    let old: Option<String> = conn
        .query_row(
            "SELECT hash FROM chunks WHERE entity_type=?1 AND entity_id=?2 LIMIT 1",
            params![e.kind, e.id],
            |r| r.get(0),
        )
        .optional()?;
    if old.as_deref() == Some(hash.as_str()) {
        stats.unchanged += 1;
        return Ok(());
    }
    if old.is_some() {
        conn.execute(
            "DELETE FROM chunks WHERE entity_type=?1 AND entity_id=?2",
            params![e.kind, e.id],
        )?;
        stats.updated += 1;
    } else {
        stats.added += 1;
    }
    // Every chunk carries the entity hash, so "has this entity changed" is one lookup.
    for piece in chunks(&text) {
        conn.execute(
            "INSERT INTO chunks(entity_type, entity_id, project_id, ts, title, text, hash)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![e.kind, e.id, e.project_id, e.ts, title, piece, hash],
        )?;
    }
    Ok(())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn list(v: &Value) -> Vec<&str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn section(out: &mut String, label: &str, items: &[&str]) {
    if !items.is_empty() {
        out.push_str(&format!("{label}:\n"));
        for i in items {
            out.push_str(&format!("- {i}\n"));
        }
    }
}

fn sessions(conn: &Connection) -> rusqlite::Result<Vec<Entity>> {
    let mut s = conn.prepare(
        "SELECT s.id, s.project_id, COALESCE(s.last_at, s.started_at, 0), s.title, s.tool, s.branch,
                s.summary, p.name
         FROM sessions s LEFT JOIN projects p ON p.id = s.project_id
         WHERE COALESCE(p.excluded, 0) = 0 AND (s.summary IS NOT NULL OR s.turns > 0)",
    )?;
    let rows: Vec<_> = s
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let mut prompts = conn.prepare(
        "SELECT text FROM session_turns WHERE session_id=?1 AND role='user' ORDER BY ts, uid LIMIT 5",
    )?;
    let mut finals = conn.prepare(
        "SELECT text FROM session_turns WHERE session_id=?1 AND role='assistant' AND final=1
         ORDER BY ts DESC, uid DESC LIMIT 1",
    )?;
    let mut out = Vec::new();
    for (id, project_id, ts, title, tool, branch, summary, project) in rows {
        let sum: Value = summary
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Value::Null);
        let title = sum["title"]
            .as_str()
            .or(title.as_deref())
            .unwrap_or("(untitled session)")
            .to_string();
        let mut t = format!("{title}\n");
        t.push_str(&format!(
            "{} session in {}{}\n",
            tool.as_deref().unwrap_or("agent"),
            project.as_deref().unwrap_or("no project"),
            branch
                .as_deref()
                .map_or(String::new(), |b| format!(", branch {b}")),
        ));
        if let Some(g) = sum["goal"].as_str().filter(|g| !g.is_empty()) {
            t.push_str(&format!("Goal: {g}\n"));
        }
        if let Some(o) = sum["outcome"].as_str() {
            t.push_str(&format!("Outcome: {o}\n"));
        }
        section(&mut t, "Changed", &list(&sum["what_changed"]));
        section(&mut t, "Decisions", &list(&sum["decisions"]));
        section(&mut t, "Follow-ups", &list(&sum["follow_ups"]));
        section(&mut t, "Files", &list(&sum["files"]));
        section(&mut t, "Tickets", &list(&sum["tickets"]));
        let asked: Vec<String> = prompts
            .query_map([&id], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        if !asked.is_empty() {
            t.push_str("Asked:\n");
            for p in asked {
                let line = p.split_whitespace().collect::<Vec<_>>().join(" ");
                t.push_str(&format!("- {}\n", clip(&line, 300)));
            }
        }
        if let Some(f) = finals
            .query_row([&id], |r| r.get::<_, String>(0))
            .optional()?
        {
            t.push_str(&format!("Final answer: {}\n", clip(&f, 1500)));
        }
        out.push(Entity {
            kind: "session",
            id,
            project_id,
            ts,
            title,
            text: t,
        });
    }
    Ok(out)
}

/// Todos that matter (open, waiting, done; not suggestions, drops or duplicates). The Jira alias is in
/// the text, so a search for the ticket number finds the todo that is not named after it.
fn todos(conn: &Connection) -> rusqlite::Result<Vec<Entity>> {
    let mut s = conn.prepare(
        "SELECT t.id, t.project_id, COALESCE(t.updated_at, t.created_at, 0), t.text, t.status, COALESCE(t.owner,'me'),
                t.due, t.jira, t.source_label, t.notes
         FROM todos t LEFT JOIN projects p ON p.id = t.project_id
         WHERE t.status IN ('open','waiting','done') AND t.dedupe_of IS NULL AND COALESCE(p.excluded, 0) = 0",
    )?;
    let rows = s
        .query_map([], |r| {
            let id: i64 = r.get(0)?;
            let project_id: Option<i64> = r.get(1)?;
            let ts: i64 = r.get(2)?;
            let text: String = r.get(3)?;
            let status: String = r.get(4)?;
            let owner: String = r.get(5)?;
            let due: Option<String> = r.get(6)?;
            let jira: Option<String> = r.get(7)?;
            let from: Option<String> = r.get(8)?;
            let notes: Option<String> = r.get(9)?;
            let mut t = format!("{text}\nTodo, {status}, owner {owner}");
            if let Some(d) = due {
                t.push_str(&format!(", due {d}"));
            }
            t.push('\n');
            if let Some(j) = jira {
                t.push_str(&format!("Jira: {j}\n"));
            }
            if let Some(f) = from {
                t.push_str(&format!("{f}\n"));
            }
            if let Some(n) = notes {
                t.push_str(&format!("{n}\n"));
            }
            Ok(Entity {
                kind: "todo",
                id: id.to_string(),
                project_id,
                ts,
                title: text,
                text: t,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// A finished meeting: its notes first (so a summary chunk is what a question about the meeting finds),
/// then what was said, in the cleaned words.
fn meetings(conn: &Connection) -> rusqlite::Result<Vec<Entity>> {
    let mut s = conn.prepare(
        "SELECT id, COALESCE(title,'Meeting'), COALESCE(started_at,0), notes, attendees, description
         FROM meetings WHERE state='done' AND notes IS NOT NULL",
    )?;
    type Row = (String, String, i64, String, Option<String>, Option<String>);
    let rows: Vec<Row> = s
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    let mut lines = conn.prepare(
        "SELECT start_ms, COALESCE(speaker, track), COALESCE(NULLIF(clean,''), raw) FROM segments
         WHERE meeting_id=?1 ORDER BY start_ms, id",
    )?;
    let mut out = Vec::new();
    for (id, title, ts, notes, attendees, description) in rows {
        let n: Value = serde_json::from_str(&notes).unwrap_or(Value::Null);
        let strs = |k: &str| -> Vec<String> {
            n[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        };
        let mut t = format!("Meeting: {title}\n");
        if let Some(a) = attendees.and_then(|a| serde_json::from_str::<Vec<String>>(&a).ok()) {
            if !a.is_empty() {
                t.push_str(&format!("Meeting with {}\n", a.join(", ")));
            }
        }
        // What the person wrote about the meeting comes right after the names: both are searchable.
        if let Some(d) = description.filter(|d| !d.trim().is_empty()) {
            t.push_str(&format!("Description: {}\n", d.trim()));
        }
        for line in strs("summary") {
            t.push_str(&format!("{line}\n"));
        }
        for d in n["decisions"].as_array().into_iter().flatten() {
            if let Some(x) = d["text"].as_str() {
                t.push_str(&format!("Decision: {x}\n"));
            }
        }
        for a in n["action_items"].as_array().into_iter().flatten() {
            if let Some(x) = a["text"].as_str() {
                t.push_str(&format!("Task for me: {x}\n"));
            }
        }
        for q in strs("open_questions") {
            t.push_str(&format!("Open question: {q}\n"));
        }
        t.push('\n');
        let said: Vec<(i64, String, String)> = lines
            .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        for (ms, who, text) in said {
            t.push_str(&format!(
                "[{}] {who}: {text}\n",
                katniss_core::meetings::mmss(ms)
            ));
        }
        out.push(Entity {
            kind: "meeting",
            id,
            project_id: None,
            ts,
            title,
            text: t,
        });
    }
    Ok(out)
}

/// The most text of one downloaded file that is indexed, in characters (about 70 chunks).
const MAX_FILE_CHARS: usize = 80_000;

/// Files downloaded from Slack on request: the text found in each, with where it came from. Read from the folder, so the
/// index needs no table of them, and a deleted file drops out at the next sync.
fn slack_files(root: &std::path::Path) -> Vec<Entity> {
    katniss_core::slackfiles::all_with_text(root)
        .into_iter()
        .map(|f| {
            let m = &f.meta;
            let body = f.pages.join("\n\n");
            let body: String = body.chars().take(MAX_FILE_CHARS).collect();
            let title = if m.title.trim().is_empty() || m.title == m.name {
                m.name.clone()
            } else {
                format!("{} ({})", m.title, m.name)
            };
            Entity {
                kind: "file",
                id: format!("{}/{}/{}", m.channel, m.ts, m.id),
                project_id: None,
                ts: m.secs(),
                title: title.clone(),
                text: format!(
                    "{title}\nA file from Slack ({}), sent in conversation {} (message {}). Saved at {}.\n\n{body}\n",
                    if m.mimetype.is_empty() { "unknown type" } else { &m.mimetype },
                    m.channel,
                    m.ts,
                    f.path.display(),
                ),
            }
        })
        .collect()
}

fn commits(conn: &Connection) -> rusqlite::Result<Vec<Entity>> {
    let mut s = conn.prepare(
        "SELECT c.sha, c.project_id, COALESCE(c.committed_at, c.ts, 0), c.subject, c.body, c.files,
                c.insertions, c.deletions, p.name
         FROM commits c LEFT JOIN projects p ON p.id = c.project_id
         WHERE c.superseded_by IS NULL AND COALESCE(p.excluded, 0) = 0 AND c.subject IS NOT NULL",
    )?;
    let rows = s
        .query_map([], |r| {
            let subject: String = r.get(3)?;
            let body: Option<String> = r.get(4)?;
            let (files, ins, del): (Option<i64>, Option<i64>, Option<i64>) =
                (r.get(5)?, r.get(6)?, r.get(7)?);
            let project: Option<String> = r.get(8)?;
            let mut t = format!("{subject}\n");
            if let Some(b) = body.as_deref().filter(|b| !b.trim().is_empty()) {
                t.push_str(&format!("{}\n", clip(b, 4000)));
            }
            t.push_str(&format!(
                "Commit in {}: {} files, +{} -{}\n",
                project.as_deref().unwrap_or("no project"),
                files.unwrap_or(0),
                ins.unwrap_or(0),
                del.unwrap_or(0)
            ));
            Ok(Entity {
                kind: "commit",
                id: r.get(0)?,
                project_id: r.get(1)?,
                ts: r.get(2)?,
                title: subject,
                text: t,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

fn prs(conn: &Connection) -> rusqlite::Result<Vec<Entity>> {
    let mut s = conn.prepare(
        "SELECT r.id, r.project_id, COALESCE(r.merged_at, r.updated_at, r.created_at, 0), r.number,
                r.title, r.body, r.branch, r.state, p.name
         FROM prs r LEFT JOIN projects p ON p.id = r.project_id
         WHERE COALESCE(p.excluded, 0) = 0 AND r.title IS NOT NULL",
    )?;
    let rows = s
        .query_map([], |r| {
            let title: String = r.get(4)?;
            let number: Option<i64> = r.get(3)?;
            let body: Option<String> = r.get(5)?;
            let branch: Option<String> = r.get(6)?;
            let state: Option<String> = r.get(7)?;
            let project: Option<String> = r.get(8)?;
            let mut t = format!("PR #{} {title}\n", number.unwrap_or(0));
            t.push_str(&format!(
                "{} pull request in {}{}\n",
                state.as_deref().unwrap_or("open"),
                project.as_deref().unwrap_or("no project"),
                branch.map_or(String::new(), |b| format!(", branch {b}"))
            ));
            if let Some(b) = body.as_deref().filter(|b| !b.trim().is_empty()) {
                t.push_str(&format!("{}\n", clip(b, 6000)));
            }
            Ok(Entity {
                kind: "pr",
                id: r.get(0)?,
                project_id: r.get(1)?,
                ts: r.get(2)?,
                title,
                text: t,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}
