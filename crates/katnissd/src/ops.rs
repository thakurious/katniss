//! Socket ops that read or change what the user manages from Katniss (PLAN A5): search, the Memory
//! timeline, one entity's text, and the Inbox. Each takes the request's parameters and returns the result
//! object or a protocol error; `server.rs` only routes.

use katniss_core::jobs;
use katniss_core::proto::Code;
use katniss_index::{hybrid, Filters};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::ask::{note_id, note_path_in};
use crate::state::{now, Daemon};

pub type OpResult = Result<Value, (Code, String)>;

/// An inbox row: kind, key, title, body, actions, state.
type InboxRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
);

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

fn str_of<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The vault id of an entity that has a note.
pub fn vault_id(kind: &str, id: &str) -> Option<String> {
    match kind {
        "feature" => Some(format!("feature:{id}")),
        "day" => Some(format!("day:{id}")),
        _ => note_id(kind, id),
    }
}

/// `search {query, project?, since?, until?, kinds?, limit?}`: keyword and meaning, as `katniss search`.
/// `resolve {text, kinds?, limit?}` (A17.2, V3): what was named, as ranked candidates across todos (every state), Jira
/// issues, people, followed Slack channels and people, projects, features and meetings, each with why it matched.
pub fn resolve(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let text = str_of(p, "text")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| bad("\"text\" (what the person named) is required"))?;
    let kinds: Vec<String> = p
        .get("kinds")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|k| k.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if let Some(k) = kinds
        .iter()
        .find(|k| !katniss_core::resolve::KINDS.contains(&k.as_str()))
    {
        return Err(bad(format!(
            "{k:?} isn't a kind: {}",
            katniss_core::resolve::KINDS.join(", ")
        )));
    }
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(8, |n| n.clamp(1, 50)) as usize;
    let conn = d.db();
    let found = katniss_core::resolve::resolve(&conn, text, &kinds, limit).map_err(internal)?;
    let said = match found.as_slice() {
        [] => format!("I don't know anything called \u{201c}{text}\u{201d}."),
        [one] => format!("That's \u{201c}{}\u{201d}.", one.label),
        [a, b, ..] if a.score - b.score >= 0.25 => format!("That's \u{201c}{}\u{201d}.", a.label),
        [a, b, ..] => format!(
            "Did you mean \u{201c}{}\u{201d} or \u{201c}{}\u{201d}?",
            a.label, b.label
        ),
    };
    Ok(
        json!({"candidates": found.iter().map(|c| c.to_json()).collect::<Vec<_>>(),
              "count": found.len(), "said": said}),
    )
}

pub fn search(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let query = str_of(p, "query").ok_or_else(|| bad("\"query\" is required"))?;
    // Before taking the shared connection: this may wait on the embedder for up to its deadline.
    // `semantic: false` is for typing in Katniss's main list, where a vector would miss its deadline.
    let semantic = p.get("semantic").and_then(Value::as_bool).unwrap_or(true);
    let qvec = semantic
        .then(|| katniss_index::embed::query_vector(query, std::time::Duration::from_millis(800)))
        .flatten();
    let (since_day, until_day) = crate::agent_ops::range(d, p)?;
    let conn = d.db();
    let mut f = Filters {
        limit: p
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(20, |n| n.clamp(1, 100) as usize),
        // Unix seconds (Katniss) or day words (agents): `2026-11-01`, `yesterday`.
        since: p.get("since").and_then(Value::as_i64).or(since_day),
        until: p.get("until").and_then(Value::as_i64).or(until_day),
        kinds: p
            .get("kinds")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|k| k.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        ..Filters::default()
    };
    if let Some(sel) = str_of(p, "project") {
        f.project_id = match katniss_core::store::find_project(&conn, sel).map_err(internal)? {
            Ok(id) => Some(id),
            Err(_) => return Err((Code::NotFound, format!("no project matches {sel:?}"))),
        };
    }
    let t = now();
    let hits = hybrid(
        &conn,
        query,
        &f,
        qvec.as_ref().map(|(m, v)| (m.as_str(), v.as_slice())),
        t,
    )
    .map_err(internal)?;
    let rows: Vec<Value> = hits
        .iter()
        .map(|h| {
            json!({
                "kind": h.kind, "id": h.id, "project": h.project, "ts": h.ts,
                "day": d.clock.day_key(h.ts), "title": h.title, "snippet": h.snippet,
                "score": h.score,
                "note": vault_id(&h.kind, &h.id).and_then(|i| note_path_in(&conn, &i)),
            })
        })
        .collect();
    Ok(json!({"hits": rows, "mode": if qvec.is_some() { "hybrid" } else { "keyword" }}))
}

/// What Memory lists, newest first: features, sessions, PRs, Daybooks (`day`) and recorded meetings.
const MEMORY: &str = "SELECT kind, id, title, project, ts, status FROM (
       SELECT 'feature' AS kind, CAST(f.id AS TEXT) AS id, COALESCE(f.title, f.slug) AS title,
              p.name AS project, COALESCE(f.last_ts, 0) AS ts, f.status AS status
         FROM features f JOIN projects p ON p.id = f.project_id WHERE p.excluded = 0
       UNION ALL
       SELECT 'session', s.id,
              COALESCE(json_extract(s.summary, '$.title'), s.title, '(untitled session)'),
              p.name, COALESCE(s.last_at, s.started_at, 0), s.tool
         FROM sessions s LEFT JOIN projects p ON p.id = s.project_id
        WHERE COALESCE(p.excluded, 0) = 0 AND (s.summary IS NOT NULL OR s.turns > 0)
       UNION ALL
       SELECT 'pr', r.id, COALESCE(r.title, r.id), p.name,
              COALESCE(r.merged_at, r.updated_at, r.created_at, 0), r.state
         FROM prs r LEFT JOIN projects p ON p.id = r.project_id WHERE COALESCE(p.excluded, 0) = 0
       UNION ALL
       SELECT 'day', d.day, 'Daybook', NULL, CAST(strftime('%s', d.day, '+1 day') AS INTEGER) - 1, d.state
         FROM days d WHERE COALESCE(d.state, '') <> ''
       UNION ALL
       SELECT 'meeting', m.id, COALESCE(NULLIF(m.title, ''), 'Meeting'), NULL, COALESCE(m.started_at, 0), m.state
         FROM meetings m
     )
     WHERE (?1 = 'all' OR kind = ?1)
       AND (?2 IS NULL OR title LIKE ?2 ESCAPE '\\' OR COALESCE(project, '') LIKE ?2 ESCAPE '\\'
            OR (kind = 'day' AND id LIKE ?2 ESCAPE '\\'))";

/// The kinds `memory_list` takes besides `all`.
pub const MEMORY_KINDS: [&str; 5] = ["day", "feature", "session", "pr", "meeting"];

/// `memory_list {kind?, text?, limit?, offset?}`: features, sessions, PRs, Daybooks and meetings, newest first, a page
/// of at most 200 from `offset`; `more` says whether older ones follow, `counts` how many of each kind match `text`.
pub fn memory_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let kind = str_of(p, "kind").unwrap_or("all");
    if kind != "all" && !MEMORY_KINDS.contains(&kind) {
        return Err(bad("\"kind\" is all, day, feature, session, pr or meeting"));
    }
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(100, |n| n.clamp(1, 200)) as i64;
    let offset = p.get("offset").and_then(Value::as_u64).unwrap_or(0) as i64;
    let like = str_of(p, "text").map(|t| {
        format!(
            "%{}%",
            t.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )
    });
    let conn = d.db();
    let mut s = conn
        .prepare(&format!(
            "{MEMORY} ORDER BY ts DESC, id DESC LIMIT ?3 OFFSET ?4"
        ))
        .map_err(internal)?;
    // One more than asked: whether a next page exists.
    let rows = s
        .query_map(params![kind, like, limit + 1, offset], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })
        .map_err(internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal)?;
    let more = rows.len() as i64 > limit;
    let items: Vec<Value> = rows
        .into_iter()
        .take(limit as usize)
        .map(|(kind, id, title, project, ts, status)| {
            let note = vault_id(&kind, &id).and_then(|i| note_path_in(&conn, &i));
            // A Daybook is the day it is about, not the moment it was written.
            let day = if kind == "day" {
                id.clone()
            } else {
                d.clock.day_key(ts)
            };
            let mut it = json!({"kind": kind, "id": id, "title": title, "project": project, "ts": ts,
                   "day": day, "status": status, "note": note});
            // A Daybook says what its day was: the first sentence of its summary.
            if kind == "day" {
                if let Some(gist) = note.as_ref().and_then(|rel| daybook_gist_of(d, rel)) {
                    it["summary"] = json!(gist);
                }
            }
            it
        })
        .collect();
    let mut counts = serde_json::Map::new();
    let mut c = conn
        .prepare(&format!(
            "SELECT kind, count(*) FROM ({MEMORY}) GROUP BY kind"
        ))
        .map_err(internal)?;
    let per_kind = c
        .query_map(params!["all", like], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal)?;
    for k in MEMORY_KINDS {
        counts.insert(k.into(), json!(0));
    }
    let mut all = 0;
    for (k, n) in per_kind {
        all += n;
        counts.insert(k, json!(n));
    }
    counts.insert("all".into(), json!(all));
    Ok(
        json!({"items": items, "today": d.clock.day_key(now()), "more": more, "offset": offset,
              "counts": counts}),
    )
}

fn daybook_gist_of(d: &Daemon, rel: &str) -> Option<String> {
    let root = d.paths.expand(&d.config.vault.path);
    let text = std::fs::read_to_string(root.join(rel)).ok()?;
    daybook_gist(&readable(&text))
}

/// The first sentence of a Daybook's `## Summary` (its first bullet), as plain text without its citations, at most
/// 140 characters (cut at a word), and redacted again: it is shown on a row. `None` without a summary.
pub(crate) fn daybook_gist(note: &str) -> Option<String> {
    let mut lines = note
        .lines()
        .skip_while(|l| l.trim() != "## Summary")
        .skip(1);
    let first = lines
        .by_ref()
        .take_while(|l| !l.starts_with("## "))
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    let mut text = first
        .strip_prefix("- ")
        .or_else(|| first.strip_prefix("* "))
        .unwrap_or(first)
        .trim()
        .to_string();
    // The bullet ends with its citations in brackets: ` (`abc123` · [[Feature]])`.
    if text.ends_with(')') {
        if let Some(at) = text
            .rfind(" (")
            .filter(|at| text[*at..].contains(['[', '`']))
        {
            text.truncate(at);
        }
    }
    // The first sentence: up to a full stop, question or exclamation mark followed by a space.
    let chars: Vec<char> = text.chars().collect();
    if let Some(i) = (0..chars.len().saturating_sub(1))
        .find(|&i| matches!(chars[i], '.' | '!' | '?') && chars[i + 1] == ' ')
    {
        text = chars[..=i].iter().collect();
    }
    // Plain text: wiki links read as their label, no emphasis or code marks.
    let mut plain = String::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find("[[") {
        plain.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        match after.find("]]") {
            Some(end) => {
                let link = &after[..end];
                plain.push_str(link.rsplit('|').next().unwrap_or(link));
                rest = &after[end + 2..];
            }
            None => {
                rest = after;
            }
        }
    }
    plain.push_str(rest);
    let plain = plain.replace("**", "").replace('`', "");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if plain.is_empty() {
        return None;
    }
    let mut out = katniss_core::redact::redact(&plain).text;
    if out.chars().count() > 140 {
        let cut: String = out.chars().take(140).collect();
        let at = cut.rfind(' ').filter(|i| *i > 80).unwrap_or(cut.len());
        out = format!("{}…", cut[..at].trim_end_matches([' ', ',', ';', ':']));
    }
    Some(out)
}

/// The Markdown of a note file without its frontmatter and region markers.
pub(crate) fn readable(text: &str) -> String {
    let body = match text.strip_prefix("---\n") {
        Some(rest) => rest.split_once("\n---\n").map_or(rest, |(_, b)| b),
        None => text,
    };
    body.lines()
        .filter(|l| !l.trim_start().starts_with("<!-- katniss:"))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// `entity_get {kind, entity}`: the text to preview. The vault note when there is one, otherwise what the
/// index holds for the entity.
pub fn entity_get(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let kind = str_of(p, "kind").ok_or_else(|| bad("\"kind\" is required"))?;
    // Not "id": that is the request envelope's own field.
    let id =
        str_of(p, "entity").ok_or_else(|| bad("\"entity\" (the id of the thing) is required"))?;
    let conn = d.db();
    let note = vault_id(kind, id).and_then(|i| note_path_in(&conn, &i));
    let from_note = note.as_ref().and_then(|rel| {
        let root = d.paths.expand(&d.config.vault.path);
        std::fs::read_to_string(root.join(rel))
            .ok()
            .map(|t| readable(&t))
    });
    // What the database holds about it (title, project, status, its sessions and PRs): a preview always has these,
    // and they are the whole text of something without a note or index chunks yet (a fresh feature).
    let facts = entity_facts(d, &conn, kind, id).map_err(internal)?;
    let markdown = match from_note.filter(|t| !t.is_empty()) {
        Some(t) => t,
        None => {
            let parts: Vec<String> = conn
                .prepare(
                    "SELECT text FROM chunks WHERE entity_type=?1 AND entity_id=?2 ORDER BY id",
                )
                .and_then(|mut s| {
                    s.query_map(params![kind, id], |r| r.get(0))?
                        .collect::<Result<_, _>>()
                })
                .map_err(internal)?;
            match (parts.is_empty(), &facts) {
                (false, _) => parts.join("\n"),
                (true, Some(f)) => f["markdown"].as_str().unwrap_or("").to_string(),
                (true, None) => {
                    return Err((Code::NotFound, format!("nothing is stored for {kind} {id}")))
                }
            }
        }
    };
    let url: Option<String> = match kind {
        "pr" => conn
            .query_row("SELECT url FROM prs WHERE id=?1", [id], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
            .flatten(),
        // A commit's page when its project is a GitHub repository.
        "commit" => conn
            .query_row(
                "SELECT p.key FROM commits c JOIN projects p ON p.id = c.project_id WHERE c.sha=?1",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .filter(|k| k.starts_with("github.com/"))
            .map(|k| format!("https://{k}/commit/{id}")),
        _ => None,
    };
    let vault = d.config.vault.path.clone();
    let obsidian_url = note
        .as_deref()
        .map(|n| katniss_core::paths::obsidian_url(&vault, n));
    let mut out = json!({"kind": kind, "id": id, "markdown": markdown, "note": note, "vault": vault, "url": url,
                         "obsidian_url": obsidian_url});
    if let Some(f) = facts {
        out["title"] = f["title"].clone();
        out["properties"] = f["properties"].clone();
    }
    Ok(out)
}

fn prop(label: &str, value: impl Into<String>) -> Value {
    json!({"label": label, "value": value.into()})
}

/// `{title, properties, markdown}` from the database rows of a feature, session or PR; `None` for anything else or
/// an id that isn't there.
fn entity_facts(
    d: &Daemon,
    conn: &Connection,
    kind: &str,
    id: &str,
) -> rusqlite::Result<Option<Value>> {
    let day = |ts: Option<i64>| ts.map(|t| d.clock.day_key(t));
    let span = |a: Option<String>, b: Option<String>| match (a, b) {
        (Some(a), Some(b)) if a != b => Some(format!("{a} \u{2013} {b}")),
        (Some(a), _) | (None, Some(a)) => Some(a),
        _ => None,
    };
    match kind {
        "feature" => {
            let Ok(fid) = id.parse::<i64>() else {
                return Ok(None);
            };
            type Row = (
                String,
                String,
                Option<String>,
                Option<String>,
                Option<i64>,
                Option<i64>,
            );
            let row: Option<Row> = conn
                .query_row(
                    "SELECT COALESCE(f.title, f.slug), p.name, f.status, f.summary, f.first_ts, f.last_ts
                     FROM features f JOIN projects p ON p.id = f.project_id WHERE f.id = ?1",
                    [fid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .optional()?;
            let Some((title, project, status, summary, first, last)) = row else {
                return Ok(None);
            };
            let sessions: Vec<(String, Option<i64>)> = conn
                .prepare(
                    "SELECT COALESCE(json_extract(summary, '$.title'), title, '(untitled session)'),
                            COALESCE(last_at, started_at)
                     FROM sessions WHERE feature_id = ?1 ORDER BY COALESCE(last_at, started_at) DESC",
                )?
                .query_map([fid], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let prs: Vec<(String, Option<String>)> = conn
                .prepare(
                    "SELECT COALESCE(title, id), state FROM prs WHERE id IN (
                       SELECT json_extract(payload, '$.pr') FROM events
                        WHERE feature_id = ?1 AND kind LIKE 'pr\\_%' ESCAPE '\\')
                     ORDER BY COALESCE(merged_at, updated_at, created_at) DESC",
                )?
                .query_map([fid], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let mut props = vec![
                json!({"label": "Kind", "value": "Feature", "tone": "muted"}),
                prop("Project", project),
            ];
            if let Some(s) = &status {
                props.push(json!({"label": "Status", "value": s,
                    "tone": match s.as_str() { "merged" => "ok", "active" => "accent", _ => "muted" }}));
            }
            if let Some(w) = span(day(first), day(last)) {
                props.push(prop("Worked on", w));
            }
            props.push(prop("Sessions", sessions.len().to_string()));
            if !prs.is_empty() {
                props.push(prop("Pull requests", prs.len().to_string()));
            }
            let mut md = summary.filter(|s| !s.trim().is_empty()).unwrap_or_default();
            if !sessions.is_empty() {
                md.push_str("\n\n**Sessions**\n");
                for (t, ts) in sessions.iter().take(15) {
                    md.push_str(&format!(
                        "- {t}{}\n",
                        day(*ts).map_or(String::new(), |d| format!(" \u{b7} {d}"))
                    ));
                }
                if sessions.len() > 15 {
                    md.push_str(&format!("- and {} more\n", sessions.len() - 15));
                }
            }
            if !prs.is_empty() {
                md.push_str("\n\n**Pull requests**\n");
                for (t, st) in prs.iter().take(15) {
                    md.push_str(&format!(
                        "- {t}{}\n",
                        st.as_deref()
                            .map_or(String::new(), |s| format!(" \u{b7} {s}"))
                    ));
                }
            }
            if md.trim().is_empty() {
                md = "Katniss grouped this work as one feature. Its note appears in Obsidian once a session of it is summarised.".into();
            }
            Ok(Some(
                json!({"title": title, "properties": props, "markdown": md.trim()}),
            ))
        }
        "session" => {
            type Row = (
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<i64>,
                Option<i64>,
                Option<i64>,
                Option<String>,
            );
            let row: Option<Row> = conn
                .query_row(
                    "SELECT COALESCE(json_extract(s.summary, '$.title'), s.title, '(untitled session)'), s.tool, p.name,
                            s.branch, s.started_at, s.last_at, s.turns, json_extract(s.summary, '$.outcome')
                     FROM sessions s LEFT JOIN projects p ON p.id = s.project_id WHERE s.id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
                )
                .optional()?;
            let Some((title, tool, project, branch, start, last, turns, outcome)) = row else {
                return Ok(None);
            };
            let mut props = vec![json!({"label": "Kind", "value": "Session", "tone": "muted"})];
            if let Some(p) = project {
                props.push(prop("Project", p));
            }
            if let Some(t) = tool {
                props.push(prop("Agent", t));
            }
            if let Some(b) = branch {
                props.push(prop("Branch", b));
            }
            // `2026-11-25 16:42 – 2026-11-26 22:37`, or `2026-11-25 16:42 – 18:10` within a day.
            let at = |ts: Option<i64>| {
                use chrono::TimeZone;
                let t = ts?;
                let hm = d.clock.tz.timestamp_opt(t, 0).single()?.format("%H:%M");
                Some((d.clock.day_key(t), hm.to_string()))
            };
            let when = match (at(start), at(last)) {
                (Some((d1, t1)), Some((d2, t2))) if d1 == d2 && t1 == t2 => {
                    Some(format!("{d1} {t1}"))
                }
                (Some((d1, t1)), Some((d2, t2))) if d1 == d2 => {
                    Some(format!("{d1} {t1} \u{2013} {t2}"))
                }
                (Some((d1, t1)), Some((d2, t2))) => Some(format!("{d1} {t1} \u{2013} {d2} {t2}")),
                (Some((d1, t1)), None) | (None, Some((d1, t1))) => Some(format!("{d1} {t1}")),
                (None, None) => None,
            };
            if let Some(w) = when {
                props.push(prop("When", w));
            }
            if let Some(n) = turns.filter(|n| *n > 0) {
                props.push(prop("Turns", n.to_string()));
            }
            let md = outcome.filter(|o| !o.trim().is_empty()).unwrap_or_else(|| {
                "Not summarised yet: its summary appears here once Katniss has read it.".into()
            });
            Ok(Some(
                json!({"title": title, "properties": props, "markdown": md}),
            ))
        }
        "pr" => {
            type Row = (
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
            );
            let row: Option<Row> = conn
                .query_row(
                    "SELECT COALESCE(r.title, r.id), r.state, p.name, r.branch, r.base, r.body
                     FROM prs r LEFT JOIN projects p ON p.id = r.project_id WHERE r.id = ?1",
                    [id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((title, state, project, branch, base, body)) = row else {
                return Ok(None);
            };
            let mut props =
                vec![json!({"label": "Kind", "value": "Pull request", "tone": "muted"})];
            if let Some(p) = project {
                props.push(prop("Project", p));
            }
            if let Some(s) = state {
                props.push(json!({"label": "State", "value": s,
                    "tone": match s.as_str() { "merged" => "ok", "open" => "accent", _ => "muted" }}));
            }
            match (branch, base) {
                (Some(b), Some(t)) => props.push(prop("Branch", format!("{b} \u{2192} {t}"))),
                (Some(b), None) => props.push(prop("Branch", b)),
                _ => {}
            }
            let md = body
                .filter(|b| !b.trim().is_empty())
                .unwrap_or_else(|| "No description.".into());
            Ok(Some(
                json!({"title": title, "properties": props, "markdown": md}),
            ))
        }
        "day" => {
            let row: Option<(Option<String>, Option<String>)> = conn
                .query_row(
                    "SELECT state, standup FROM days WHERE day = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((state, standup)) = row else {
                return Ok(None);
            };
            let mut props = vec![json!({"label": "Kind", "value": "Daybook", "tone": "muted"})];
            if let Some(s) = state.filter(|s| !s.is_empty()) {
                props.push(prop(
                    "State",
                    if s == "closed" {
                        "Closed".to_string()
                    } else {
                        s
                    },
                ));
            }
            let md = standup.filter(|s| !s.trim().is_empty()).map_or_else(
                || "This day has no Daybook yet.".to_string(),
                |s| format!("## Standup\n\n{s}"),
            );
            Ok(Some(
                json!({"title": "Daybook", "properties": props, "markdown": md}),
            ))
        }
        _ => Ok(None),
    }
}

/// `inbox_list {state?}`: open items first (default), newest first.
pub fn inbox_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let state = str_of(p, "state").unwrap_or("open");
    let conn = d.db();
    let mut s = conn
        .prepare(
            "SELECT id, kind, title, body, actions, state, created_at, resolved_at FROM inbox
             WHERE state = ?1 ORDER BY created_at DESC, id DESC LIMIT 200",
        )
        .map_err(internal)?;
    let items = s
        .query_map([state], |r| {
            let actions: Option<String> = r.get(4)?;
            let kind: Option<String> = r.get(1)?;
            let body: Option<String> = r.get(3)?;
            // A question about a session names the session, not just the feature it might belong to.
            let session_title: Option<String> = if kind.as_deref() == Some("feature_guess") {
                let sid = body
                    .as_deref()
                    .and_then(|b| serde_json::from_str::<Value>(b).ok())
                    .and_then(|b| b["session"].as_str().map(str::to_string))
                    .or_else(|| body.clone());
                sid.and_then(|sid| {
                    conn.query_row(
                        "SELECT COALESCE(json_extract(summary, '$.title'), title) FROM sessions WHERE id = ?1",
                        [sid],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .ok()
                    .flatten()
                })
            } else {
                None
            };
            Ok(json!({
                "session_title": session_title,
                "id": r.get::<_, i64>(0)?, "kind": r.get::<_, Option<String>>(1)?,
                "title": r.get::<_, Option<String>>(2)?, "body": r.get::<_, Option<String>>(3)?,
                "actions": actions.and_then(|a| serde_json::from_str::<Value>(&a).ok()).unwrap_or(json!([])),
                "state": r.get::<_, Option<String>>(5)?, "created_at": r.get::<_, Option<i64>>(6)?,
                "resolved_at": r.get::<_, Option<i64>>(7)?,
            }))
        })
        .map_err(internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal)?;
    let needle = str_of(p, "text").unwrap_or("").trim().to_lowercase();
    let items: Vec<Value> = items
        .into_iter()
        .filter(|it| {
            needle.is_empty()
                || ["title", "body", "session_title"]
                    .iter()
                    .any(|k| contains_words(it[*k].as_str().unwrap_or(""), &needle))
        })
        .collect();
    Ok(json!({"items": items, "count": items.len()}))
}

/// `ask_history {limit?}`: earlier questions with their answers and sources, newest first.
pub fn ask_history(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(30, |n| n.clamp(1, 200)) as i64;
    let conn = d.db();
    let mut s = conn
        .prepare("SELECT id, ts, question, answer, citations, mode FROM asks ORDER BY ts DESC, id DESC LIMIT ?1")
        .map_err(internal)?;
    let items = s
        .query_map([limit], |r| {
            let ts: i64 = r.get(1)?;
            let cites: String = r.get(4)?;
            Ok(json!({
                "ask": r.get::<_, i64>(0)?, "ts": ts, "day": d.clock.day_key(ts),
                "question": r.get::<_, String>(2)?, "answer": r.get::<_, String>(3)?,
                "citations": serde_json::from_str::<Value>(&cites).unwrap_or(json!([])),
                "mode": r.get::<_, Option<String>>(5)?,
            }))
        })
        .map_err(internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal)?;
    Ok(json!({"items": items, "today": d.clock.day_key(now())}))
}

// ---- todos (A7)

fn todo_id(p: &Map<String, Value>) -> Result<i64, (Code, String)> {
    p.get("todo")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("\"todo\" (the todo's id) is required"))
}

fn todo_err(e: katniss_core::todos::Error) -> (Code, String) {
    use katniss_core::todos::Error as E;
    match e {
        E::Invalid(m) => (Code::BadRequest, m),
        E::NotFound(id) => (Code::NotFound, format!("no todo {id}")),
        E::Db(e) => internal(e),
    }
}

/// A project given as id, key or name; `None` for no project.
fn project_of(
    conn: &Connection,
    p: &Map<String, Value>,
) -> Result<Option<Option<i64>>, (Code, String)> {
    match p.get("project") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(v) => {
            let sel = v
                .as_str()
                .map(str::to_string)
                .or_else(|| v.as_i64().map(|n| n.to_string()));
            let Some(sel) = sel.filter(|s| !s.is_empty()) else {
                return Ok(Some(None));
            };
            match katniss_core::store::find_project(conn, &sel).map_err(internal)? {
                Ok(id) => Ok(Some(Some(id))),
                Err(katniss_core::store::FindError::NotFound) => {
                    Err((Code::NotFound, format!("no project matches {sel:?}")))
                }
                Err(katniss_core::store::FindError::Ambiguous(k)) => Err(bad(format!(
                    "{sel:?} matches several projects ({})",
                    k.join(", ")
                ))),
            }
        }
    }
}

fn todo_json(conn: &Connection, d: &Daemon, t: &katniss_core::todos::Todo) -> Value {
    let today = d.clock.day_of(now());
    let mut v = t.to_json();
    v["bucket"] = json!(katniss_core::todos::bucket(t.due.as_deref(), today).label());
    v["also_in"] = json!(katniss_core::todos::also_mentioned_in(conn, t.id).unwrap_or_default());
    // Commits and PRs linked to it (Change with AI).
    v["links"] = json!(katniss_core::links::for_todo(conn, t.id)
        .unwrap_or_default()
        .iter()
        .map(|l| {
            let mut x = l.to_json();
            x["day"] = json!(l.ts.map(|ts| d.clock.day_key(ts)));
            x
        })
        .collect::<Vec<_>>());
    let day = d.clock.day_key(now());
    if let Ok(w) = katniss_core::worklog::totals(conn, t.id, &day, now()) {
        v["time"] = json!({"total": w.total, "today": w.today, "running_since": w.running_since});
    }
    // A Jira todo carries what Jira holds on its issue, so every view can show Jira's own status and sprint.
    if let Some(key) = t.jira.as_deref() {
        let row = conn
            .query_row(
                "SELECT status, status_category, sprint_name, story_points, estimate_secs, remaining_secs, spent_secs, priority, labels, due,
                        (SELECT count(*) FROM pending_actions a WHERE a.state='pending' AND a.integration='jira' AND json_extract(a.payload,'$.key')=j.key)
                 FROM jira_issues j WHERE key=?1",
                [key],
                |r| {
                    Ok(json!({"key": key, "status": r.get::<_, Option<String>>(0)?, "status_category": r.get::<_, Option<String>>(1)?,
                        "sprint": r.get::<_, Option<String>>(2)?, "story_points": r.get::<_, Option<f64>>(3)?,
                        "estimate_secs": r.get::<_, Option<i64>>(4)?, "remaining_secs": r.get::<_, Option<i64>>(5)?,
                        "spent_secs": r.get::<_, Option<i64>>(6)?, "priority": r.get::<_, Option<String>>(7)?,
                        "labels": r.get::<_, Option<String>>(8)?.and_then(|l| serde_json::from_str::<Value>(&l).ok()).unwrap_or(json!([])),
                        "due": r.get::<_, Option<String>>(9)?, "waiting_to_send": r.get::<_, i64>(10)?}))
                },
            )
            .optional();
        if let Ok(Some(j)) = row {
            v["jira_issue"] = j;
        }
    }
    v
}

/// `todo_list {status?, project?, text?, limit?}`: open and waiting by default; `suggested`, `done`, `all`.
pub fn todo_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    use katniss_core::todos as T;
    let conn = d.db();
    let project_id = project_of(&conn, p)?.flatten();
    let f = T::Filter {
        status: str_of(p, "status").map(str::to_string),
        project_id,
        text: str_of(p, "text").map(str::to_string),
        limit: p
            .get("limit")
            .and_then(Value::as_i64)
            .map(|n| n.clamp(1, 500)),
    };
    let list = T::list(&conn, &f).map_err(todo_err)?;
    let items: Vec<Value> = list.iter().map(|t| todo_json(&conn, d, t)).collect();
    let (open, waiting, done, suggested) = T::counts(&conn, now()).map_err(todo_err)?;
    Ok(json!({"todos": items, "today": d.clock.day_key(now()),
              "counts": {"open": open, "waiting": waiting, "done": done, "suggested": suggested}}))
}

pub fn todo_get(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let t = katniss_core::todos::get(&conn, todo_id(p)?).map_err(todo_err)?;
    Ok(json!({"todo": todo_json(&conn, d, &t)}))
}

fn meeting_json(conn: &Connection, d: &Daemon, m: &katniss_core::meetings::Meeting) -> Value {
    let note = note_path_in(conn, &katniss_vault::meeting::note_id(&m.id));
    let count = |status: &str| -> i64 {
        conn.query_row(
            "SELECT count(*) FROM todos WHERE source_kind='meeting' AND source_id LIKE ?1 || ':%' AND status IN (?2)",
            params![m.id, status],
            |r| r.get(0),
        )
        .unwrap_or(0)
    };
    // On the list: open, waiting or done; waiting for the person's yes: suggested.
    let todos = count("open") + count("waiting") + count("done");
    let pending_tasks = count("suggested");
    json!({"id": m.id, "title": m.title, "started_at": m.started_at, "day": d.clock.day_key(m.started_at),
           "minutes": m.ended_at.map_or(0, |e| (e - m.started_at) / 60), "state": m.state,
           "failed_step": m.failed_step, "error": m.error, "progress": m.progress, "language": m.language,
           "attendees": m.attendees, "description": m.description, "reviewed": m.reviewed,
           "details_saved": m.details_saved,
           "todos": todos, "pending_tasks": pending_tasks, "audio_deleted": m.audio_deleted,
           "note": note, "obsidian_url": note.as_deref().map(|n| katniss_core::paths::obsidian_url(&d.config.vault.path, n))})
}

/// `meeting_start {title?}`: begins recording now (the same as the detector does for a call).
pub fn meeting_start(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let title = str_of(p, "title");
    tokio::task::block_in_place(|| crate::capture::get().start(d, title, false)).map_err(bad)
}

/// `meeting_stop {discard?}`: ends the recording and queues it (or throws it away).
pub fn meeting_stop(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let discard = p.get("discard").and_then(Value::as_bool).unwrap_or(false);
    tokio::task::block_in_place(|| crate::capture::get().stop(d, discard, None)).map_err(bad)
}

/// `meeting_mark`: a moment to remember, stored as ms since the start.
pub fn meeting_mark(_d: &Daemon, _p: &Map<String, Value>) -> OpResult {
    crate::capture::get().mark().map_err(bad)
}

/// `meeting_resume`: undo a stop for silence, within five minutes.
pub fn meeting_resume(d: &Daemon, _p: &Map<String, Value>) -> OpResult {
    tokio::task::block_in_place(|| crate::capture::get().resume_last(d)).map_err(bad)
}

/// `meeting_list {limit?}`: newest first.
pub fn meeting_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let limit = p
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(100)
        .clamp(1, 500);
    let conn = d.db();
    let all: Vec<Value> = katniss_core::meetings::list(&conn, limit)
        .map_err(internal)?
        .iter()
        .map(|m| meeting_json(&conn, d, m))
        .collect();
    let state = str_of(p, "state").unwrap_or("all");
    let in_state = |m: &Value| {
        let s = m["state"].as_str().unwrap_or("");
        match state {
            "processing" => meeting_processing(s),
            "all" => true,
            other => s == other,
        }
    };
    let needle = str_of(p, "text").unwrap_or("").trim().to_lowercase();
    let counts = json!({"all": all.len(),
                        "processing": all.iter().filter(|m| meeting_processing(m["state"].as_str().unwrap_or(""))).count(),
                        "failed": all.iter().filter(|m| m["state"] == "failed").count()});
    let items: Vec<Value> = all
        .into_iter()
        .filter(|m| in_state(m))
        .filter(|m| {
            needle.is_empty()
                || contains_words(m["title"].as_str().unwrap_or(""), &needle)
                || m["attendees"].to_string().to_lowercase().contains(&needle)
        })
        .collect();
    Ok(
        json!({"items": items, "count": items.len(), "counts": counts, "today": d.clock.day_key(now())}),
    )
}

/// A meeting the pipeline is still working on (recording to summarizing): the "In progress" chip.
fn meeting_processing(state: &str) -> bool {
    matches!(
        state,
        "queued" | "transcribing" | "cleaning" | "summarizing" | "stopping" | "recording"
    )
}

/// `needle` (already lowercase) is in `hay`, ignoring case.
fn contains_words(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(needle)
}

fn meeting_id(p: &Map<String, Value>) -> Result<&str, (Code, String)> {
    str_of(p, "meeting").ok_or_else(|| bad("\"meeting\" (the meeting id) is required"))
}

/// `people_list`: the names the person has saved, the ones used most first.
pub fn people_list(d: &Daemon, _p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let names = katniss_core::meetings::people_names(&conn).map_err(internal)?;
    Ok(json!({"names": names}))
}

/// `meeting_get {meeting}`: the meeting and the Markdown to preview (notes and transcript, or where it is).
pub fn meeting_get(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = meeting_id(p)?;
    let conn = d.db();
    let m = katniss_core::meetings::get(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| (Code::NotFound, format!("no meeting {id}")))?;
    let segs = katniss_core::meetings::segments(&conn, id).map_err(internal)?;
    // Plain Markdown (no Obsidian callouts or quotes): Katniss's preview and agents draw it themselves.
    let md = match (&m.notes, m.state.as_str()) {
        (Some(n), "done") => katniss_vault::meeting::preview_markdown(n, &segs, 300),
        (_, "failed") => format!(
            "**This meeting stopped at {}.**\n\n{}\n\nRetry it from the actions.",
            m.failed_step.as_deref().unwrap_or("a step"),
            m.error.as_deref().unwrap_or("")
        ),
        (_, s) => {
            let mut md = format!(
                "Katniss is working on this meeting ({s}{}).",
                m.progress
                    .map(|p| format!(", {:.0} %", p * 100.0))
                    .unwrap_or_default()
            );
            if !segs.is_empty() {
                md.push_str("\n\n");
                md.push_str(&katniss_vault::meeting::preview_markdown(
                    &Value::Null,
                    &segs,
                    300,
                ));
            }
            md
        }
    };
    // The voices told apart on the other side: who the person named, how long each spoke, a few of its words.
    let speakers: Vec<Value> = katniss_core::meetings::speakers(&conn, id)
        .map_err(internal)?
        .iter()
        .map(|s| {
            let words: String = segs
                .iter()
                .filter(|g| g.speaker.as_deref() == Some(s.label.as_str()))
                .map(|g| {
                    g.clean
                        .as_deref()
                        .filter(|c| !c.is_empty())
                        .unwrap_or(&g.raw)
                })
                .take(2)
                .collect::<Vec<_>>()
                .join(" ");
            json!({"idx": s.idx, "name": s.name, "label": s.label, "seconds": s.seconds,
                   "words": words.chars().take(120).collect::<String>()})
        })
        .collect();
    // Every line said, for a reader that draws the transcript itself (Katniss's meeting view filters it).
    let transcript: Vec<Value> = segs
        .iter()
        .map(|g| {
            json!({"t_ms": g.start_ms, "speaker": g.speaker.as_deref().unwrap_or(&g.track),
                   "text": g.clean.as_deref().filter(|c| !c.is_empty()).unwrap_or(&g.raw)})
        })
        .collect();
    // What a reader needs to name the voices and start the note (Katniss's review, the assistant): worked out here (V1).
    let speakers: Vec<Value> = speakers
        .into_iter()
        .map(|mut sp| {
            let label = sp["label"].as_str().unwrap_or("").to_string();
            sp["excerpt"] = json!(katniss_core::meeting_text::voice_excerpt(
                &transcript,
                &label
            ));
            sp
        })
        .collect();
    let note_suggestion = m
        .description
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .map_or_else(
            || katniss_core::meeting_text::summary_gist(m.notes.as_ref().unwrap_or(&Value::Null)),
            str::to_string,
        );
    Ok(
        json!({"meeting": meeting_json(&conn, d, &m), "markdown": md.trim(), "segments": segs.len(),
              "speakers": speakers, "notes": m.notes, "transcript": transcript,
              "note_suggestion": note_suggestion}),
    )
}

/// `meeting_do {meeting, action}`: `retry`, `retry_now` (skip the power condition), `resummarize`,
/// `delete_audio` or `forget`.
pub fn meeting_do(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = meeting_id(p)?;
    let action = str_of(p, "action").ok_or_else(|| bad("\"action\" is required"))?;
    let conn = d.db();
    let t = now();
    match action {
        "retry" | "retry_now" => {
            let step = crate::meetings::retry(&conn, id, action == "retry_now", t).map_err(bad)?;
            Ok(json!({"queued": step}))
        }
        "details" => {
            // Names and a description from the person: the only source of who was there.
            let names = match p.get("attendees") {
                Some(Value::Array(a)) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .flat_map(katniss_core::meetings::parse_names)
                    .collect(),
                Some(Value::String(s)) => katniss_core::meetings::parse_names(s),
                _ => Vec::new(),
            };
            let desc = p.get("description").and_then(Value::as_str).unwrap_or("");
            let title = p.get("title").and_then(Value::as_str);
            let found = katniss_core::meetings::set_details(&conn, id, &names, desc, title, t)
                .map_err(internal)?;
            if !found {
                return Err((Code::NotFound, format!("no meeting {id}")));
            }
            // The vault note and the search index carry the names and the description: update them now.
            let _ = conn.execute(
                "UPDATE jobs SET next_at=?1 WHERE key IN (?2, ?3) AND state='queued'",
                params![t, crate::vault::KEY, crate::indexing::KEY],
            );
            let reviewed = katniss_core::meetings::finish_review_if_complete(&conn, id, t)
                .map_err(internal)?;
            Ok(json!({"attendees": names, "reviewed": reviewed}))
        }
        "speaker" => {
            // The person says who a voice is: its lines take the name and the voice is remembered.
            let idx = p
                .get("idx")
                .and_then(Value::as_i64)
                .ok_or_else(|| bad("\"idx\" is required"))?;
            let name = match p.get("name") {
                Some(Value::Array(a)) => a.iter().find_map(Value::as_str).map(str::to_string),
                Some(Value::String(s)) => Some(s.clone()),
                _ => None,
            };
            if !katniss_core::meetings::name_speaker(&conn, id, idx, name.as_deref(), t)
                .map_err(internal)?
            {
                return Err((Code::NotFound, format!("no voice {idx} in {id}")));
            }
            let _ = conn.execute(
                "UPDATE jobs SET next_at=?1 WHERE key IN (?2, ?3) AND state='queued'",
                params![t, crate::vault::KEY, crate::indexing::KEY],
            );
            let label = katniss_core::meetings::speakers(&conn, id)
                .map_err(internal)?
                .into_iter()
                .find(|s| s.idx == idx)
                .map(|s| s.label);
            Ok(json!({"label": label}))
        }
        "diarize" => {
            crate::meetings::queue_diarize(&conn, id, t).map_err(internal)?;
            Ok(json!({"queued": "diarize"}))
        }
        "finish_review" => {
            let done = katniss_core::meetings::mark_reviewed(&conn, id, t).map_err(internal)?;
            Ok(json!({"reviewed": done}))
        }
        "add_all" | "drop_all" => {
            let to = if action == "add_all" {
                "open"
            } else {
                "dropped"
            };
            let ids: Vec<i64> = conn
                .prepare(
                    "SELECT id FROM todos WHERE source_kind='meeting' AND source_id LIKE ?1 || ':%' AND status='suggested'",
                )
                .and_then(|mut s| s.query_map([id], |r| r.get(0))?.collect())
                .map_err(internal)?;
            for todo in &ids {
                katniss_core::todos::set_status(&conn, *todo, to, t).map_err(internal)?;
            }
            let reviewed = katniss_core::meetings::finish_review_if_complete(&conn, id, t)
                .map_err(internal)?;
            Ok(json!({"changed": ids.len(), "reviewed": reviewed}))
        }
        "resummarize" => {
            crate::meetings::resummarize(&conn, id, t).map_err(bad)?;
            Ok(json!({"queued": "summarizing"}))
        }
        "delete_audio" => {
            let freed = crate::meetings::delete_audio(&conn, id, t).map_err(bad)?;
            Ok(json!({"freed_bytes": freed}))
        }
        "forget" => {
            let m = katniss_core::meetings::get(&conn, id).map_err(internal)?;
            if let Some(dir) = m.as_ref().and_then(|m| m.audio_dir.clone()) {
                if m.is_some_and(|m| {
                    ["transcribing", "queued", "recording", "stopping"].contains(&m.state.as_str())
                }) {
                    return Err(bad("it is being recorded or transcribed; stop it first"));
                }
                let _ = std::fs::remove_dir_all(dir);
            }
            let gone = katniss_core::meetings::forget(&conn, id).map_err(internal)?;
            Ok(json!({"forgotten": gone}))
        }
        other => Err(bad(format!("unknown action {other:?}"))),
    }
}

fn project_names(conn: &Connection) -> Vec<(i64, String)> {
    katniss_core::store::list_projects(conn)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| !p.excluded)
        .map(|p| (p.id, p.name))
        .collect()
}

/// `todo_parse {text}`: what a line of quick-add words means (project `#x`, person `@x`, a trailing date, a
/// ticket key), for Katniss to show before ↵.
pub fn todo_parse(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let text = p.get("text").and_then(Value::as_str).unwrap_or("");
    let conn = d.db();
    let q = katniss_core::todos::parse_quick(text, &project_names(&conn), d.clock.day_of(now()));
    Ok(
        json!({"text": q.text, "due": q.due.map(|d| d.format("%Y-%m-%d").to_string()),
              "project_id": q.project_id, "project": q.project, "owner": q.owner, "jira": q.jira}),
    )
}

/// `todo_add {text, due?, project?, owner?, jira?, notes?, parse_date?, quick?}`. With `parse_date`, a trailing date
/// word in the text ("send invoice fri") becomes the due date.
pub fn todo_add(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    use katniss_core::todos as T;
    let text = str_of(p, "text").ok_or_else(|| bad("\"text\" is required"))?;
    let conn = d.db();
    let today = d.clock.day_of(now());
    if p.get("quick").and_then(Value::as_bool).unwrap_or(false) {
        // Words as typed in Katniss: `#project`, `@person`, a trailing date, a ticket key.
        let q = T::parse_quick(text, &project_names(&conn), today);
        let new = T::NewTodo {
            text: q.text,
            owner: q.owner.clone(),
            due: q.due.map(|d| d.format("%Y-%m-%d").to_string()),
            project_id: q.project_id,
            jira: q.jira,
            ..T::NewTodo::default()
        };
        let added = T::add(&conn, &new, now()).map_err(todo_err)?;
        // Someone else's todo is one you are waiting on.
        if added.created && q.owner.is_some() {
            T::set_status(&conn, added.id, "waiting", now()).map_err(todo_err)?;
        }
        let t = T::get(&conn, added.id).map_err(todo_err)?;
        return Ok(
            json!({"todo": todo_json(&conn, d, &t), "created": added.created, "duplicate_of": added.duplicate_of}),
        );
    }
    let (text, parsed) = if p
        .get("parse_date")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        katniss_core::dates::split_trailing(text, today)
    } else {
        (text.to_string(), None)
    };
    let due = match str_of(p, "due") {
        Some(w) => Some(
            katniss_core::dates::parse_phrase(w, today)
                .ok_or_else(|| {
                    bad(format!(
                        "{w:?} isn't a date (try fri, tomorrow, +3d, 2026-12-01)"
                    ))
                })?
                .format("%Y-%m-%d")
                .to_string(),
        ),
        None => parsed.map(|d| d.format("%Y-%m-%d").to_string()),
    };
    let new = T::NewTodo {
        text,
        owner: str_of(p, "owner").map(str::to_string),
        due,
        project_id: project_of(&conn, p)?.flatten(),
        jira: str_of(p, "jira").map(str::to_string),
        notes: str_of(p, "notes").map(str::to_string),
        ..T::NewTodo::default()
    };
    let added = T::add(&conn, &new, now()).map_err(todo_err)?;
    let t = T::get(&conn, added.id).map_err(todo_err)?;
    Ok(
        json!({"todo": todo_json(&conn, d, &t), "created": added.created, "duplicate_of": added.duplicate_of}),
    )
}

/// `todo_update {todo, text?, owner?, due?, project?, jira?, notes?}`; `due` is a date word or "" to clear.
pub fn todo_update(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    use katniss_core::todos as T;
    let id = todo_id(p)?;
    let conn = d.db();
    let today = d.clock.day_of(now());
    let due = match p.get("due").and_then(Value::as_str) {
        Some("") => Some(String::new()),
        Some(w) => Some(
            katniss_core::dates::parse_phrase(w, today)
                .ok_or_else(|| bad(format!("{w:?} isn't a date")))?
                .format("%Y-%m-%d")
                .to_string(),
        ),
        None => None,
    };
    let patch = T::Patch {
        text: str_of(p, "text").map(str::to_string),
        owner: p.get("owner").and_then(Value::as_str).map(str::to_string),
        due,
        project_id: project_of(&conn, p)?,
        jira: p.get("jira").and_then(Value::as_str).map(str::to_string),
        notes: p.get("notes").and_then(Value::as_str).map(str::to_string),
    };
    let t = T::update(&conn, id, &patch, now()).map_err(todo_err)?;
    Ok(json!({"todo": todo_json(&conn, d, &t)}))
}

/// `todo_status {todo, status}`: open, waiting, done, dropped. `suggested` todos are accepted with `open`.
pub fn todo_status(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = todo_id(p)?;
    let status = str_of(p, "status").ok_or_else(|| bad("\"status\" is required"))?;
    let conn = d.db();
    let was = katniss_core::todos::get(&conn, id).ok();
    let t = katniss_core::todos::set_status(&conn, id, status, now()).map_err(todo_err)?;
    // A task she proposed (from a meeting or the day's work) was added or thrown away by the person: what she learns
    // about what counts as a todo (D73). Only a suggestion's first verdict counts; undoing it back to `suggested` is none.
    if let Some(w) = was.filter(|w| w.status == "suggested") {
        let verdict = match status {
            "open" | "waiting" | "done" => Some("accepted"),
            "dropped" => Some("dismissed"),
            _ => None,
        };
        if let Some(v) = verdict {
            let _ = katniss_core::learn::record(
                &conn,
                &katniss_core::learn::NewEvent::person(
                    "todo_verdict",
                    &format!("todo:{id}"),
                    now(),
                )
                .capability("todo_extraction")
                .outcome(v)
                .context(json!({"source": w.source_kind}))
                .detail(&w.text),
            );
        }
    }
    // A task proposed from a meeting was just added or dismissed: that may finish the review.
    if t.source_kind.as_deref() == Some("meeting") {
        if let Some(meeting) = t.source_id.as_deref().and_then(|s| s.split(':').next()) {
            let _ = katniss_core::meetings::finish_review_if_complete(&conn, meeting, now());
        }
    }
    Ok(json!({"todo": todo_json(&conn, d, &t)}))
}

/// `todo_snooze {todo, until}`: a date word (tomorrow, next week, fri, 2026-12-01).
pub fn todo_snooze(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = todo_id(p)?;
    let w = str_of(p, "until").ok_or_else(|| bad("\"until\" is required"))?;
    let today = d.clock.day_of(now());
    let day = katniss_core::dates::parse_phrase(w, today)
        .ok_or_else(|| bad(format!("{w:?} isn't a date")))?;
    let conn = d.db();
    let t = katniss_core::todos::snooze_to(&conn, id, day, &d.clock, now()).map_err(todo_err)?;
    Ok(json!({"todo": todo_json(&conn, d, &t)}))
}

// ---- time on todos (D22)

fn time_err(e: katniss_core::worklog::Error) -> (Code, String) {
    use katniss_core::worklog::Error as E;
    match e {
        E::Invalid(m) => (Code::BadRequest, m),
        E::NoTodo(id) => (Code::NotFound, format!("no todo {id}")),
        E::NotFound(id) => (Code::NotFound, format!("no time entry {id}")),
        E::Db(e) => internal(e),
    }
}

fn entry_id(p: &Map<String, Value>) -> Result<i64, (Code, String)> {
    p.get("entry")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("\"entry\" (the time entry's id) is required"))
}

/// A length given as seconds, or as words (`1h 30m`, `90`).
fn duration_of(p: &Map<String, Value>) -> Result<Option<i64>, (Code, String)> {
    match p.get("duration") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_i64()),
        Some(v) => {
            let w = v.as_str().unwrap_or("");
            katniss_core::worklog::parse_duration(w)
                .map(Some)
                .ok_or_else(|| bad(format!("{w:?} isn't a length of time (try 1h 30m or 45m)")))
        }
    }
}

fn day_param(
    d: &Daemon,
    p: &Map<String, Value>,
    key: &str,
) -> Result<Option<chrono::NaiveDate>, (Code, String)> {
    match str_of(p, key).filter(|w| !w.is_empty()) {
        None => Ok(None),
        Some(w) => katniss_core::dates::parse_phrase(w, d.clock.day_of(now()))
            .map(Some)
            .or_else(|| match w {
                "today" => Some(Some(d.clock.day_of(now()))),
                "yesterday" => Some(Some(d.clock.day_of(now()) - chrono::Duration::days(1))),
                _ => None,
            })
            .ok_or_else(|| bad(format!("{w:?} isn't a day"))),
    }
}

fn entry_json(conn: &Connection, e: &katniss_core::worklog::Entry) -> Value {
    let mut v = e.to_json(now());
    v["todo_text"] = conn
        .query_row("SELECT text FROM todos WHERE id=?1", [e.todo_id], |r| {
            r.get::<_, String>(0)
        })
        .map_or(Value::Null, Value::from);
    v
}

/// `time_start {todo}`: starts the timer on a todo; a timer already running on another one is stopped first.
pub fn time_start(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let (e, stopped) =
        katniss_core::worklog::start(&conn, &d.clock, todo_id(p)?, now()).map_err(time_err)?;
    Ok(json!({"entry": entry_json(&conn, &e), "stopped": stopped.map(|s| entry_json(&conn, &s))}))
}

/// `time_stop {note?}`: stops the running timer. Nothing running, or under 30 s: `entry` is null.
pub fn time_stop(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let t = now();
    let e = katniss_core::worklog::stop(&conn, t, str_of(p, "note"), None, t).map_err(time_err)?;
    Ok(json!({"entry": e.map(|e| entry_json(&conn, &e))}))
}

/// `time_running`: the running timer (or null) and, once, the notice for a stop the person didn't click.
/// `time_running {peek?}`: the running timer. `peek` (agents, the assistant) leaves the idle-stop notice for the person's UI.
pub fn time_running(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let e = katniss_core::worklog::running(&conn).map_err(time_err)?;
    // A stop nobody clicked is told once, when the person is at the keyboard again.
    let notice = if d.idle().idle == Some(true) || p.get("peek") == Some(&json!(true)) {
        None
    } else {
        crate::worklog::take_notice()
    };
    Ok(json!({"entry": e.map(|e| entry_json(&conn, &e)), "notice": notice}))
}

/// `time_add {todo, duration, day?, note?}`: a typed entry (`duration` is `1h 30m`, `90`, or seconds).
pub fn time_add(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let secs = duration_of(p)?.ok_or_else(|| bad("\"duration\" is required (1h 30m, 45m)"))?;
    let day = day_param(d, p, "day")?;
    let conn = d.db();
    let e = katniss_core::worklog::add(
        &conn,
        &d.clock,
        todo_id(p)?,
        secs,
        day,
        str_of(p, "note"),
        now(),
    )
    .map_err(time_err)?;
    Ok(json!({"entry": entry_json(&conn, &e)}))
}

/// `time_update {entry, duration?, day?, note?}`.
pub fn time_update(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let patch = katniss_core::worklog::Patch {
        seconds: duration_of(p)?,
        day: day_param(d, p, "day")?,
        note: str_of(p, "note").map(str::to_string),
    };
    let conn = d.db();
    let e = katniss_core::worklog::update(&conn, entry_id(p)?, &patch, now()).map_err(time_err)?;
    Ok(json!({"entry": entry_json(&conn, &e)}))
}

/// `time_delete {entry}`.
pub fn time_delete(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    katniss_core::worklog::delete(&conn, entry_id(p)?).map_err(time_err)?;
    Ok(json!({"deleted": true}))
}

/// `time_day {day?, to?}`: the entries of a day (default today), or of the days from `day` to `to`, with the totals.
pub fn time_day(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let today = d.clock.day_of(now());
    let from = day_param(d, p, "day")?.unwrap_or(today);
    let to = day_param(d, p, "to")?.unwrap_or(from);
    let (from, to) = (from.min(to), from.max(to));
    let key = |x: chrono::NaiveDate| x.format("%Y-%m-%d").to_string();
    let conn = d.db();
    let rows = katniss_core::worklog::for_days(&conn, &key(from), &key(to)).map_err(time_err)?;
    // `text`: only entries whose todo or note has it (the Work log's filter, "time on reviews this week").
    let needle = str_of(p, "text").unwrap_or("").trim().to_lowercase();
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|(e, text)| {
            needle.is_empty()
                || contains_words(text, &needle)
                || contains_words(e.note.as_deref().unwrap_or(""), &needle)
        })
        .collect();
    let total: i64 = rows.iter().map(|(e, _)| e.seconds_at(now())).sum();
    let entries: Vec<Value> = rows
        .iter()
        .map(|(e, text)| {
            let mut v = e.to_json(now());
            v["todo_text"] = json!(text);
            v
        })
        .collect();
    Ok(
        json!({"from": key(from), "to": key(to), "today": key(today), "entries": entries, "total": total}),
    )
}

fn resolved(conn: &Connection, id: i64, state: &str, at: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE inbox SET state=?2, resolved_at=?3 WHERE id=?1",
        params![id, state, at],
    )?;
    Ok(())
}

/// `inbox_resolve {id, action}`: does what the action means for the item's kind, then closes the item.
pub fn inbox_resolve(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = p
        .get("item")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("\"item\" (the inbox id) is required"))?;
    let action = str_of(p, "action").ok_or_else(|| bad("\"action\" is required"))?;
    // A pending write (a mail, a worklog) is sent or discarded here, away from the shared connection's lock.
    if let Some(r) = crate::connectors::try_resolve(d, id, action) {
        return r;
    }
    let conn = d.db();
    let row: Option<InboxRow> = conn
        .query_row(
            "SELECT COALESCE(kind,''), COALESCE(key,''), title, body, actions, COALESCE(state,'') FROM inbox WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()
        .map_err(internal)?;
    let Some((kind, key, title, body, actions, state)) = row else {
        return Err((Code::NotFound, format!("no inbox item {id}")));
    };
    if state != "open" {
        return Err((Code::BadRequest, format!("item {id} is already {state}")));
    }
    let allowed: Vec<String> = actions
        .and_then(|a| serde_json::from_str(&a).ok())
        .unwrap_or_default();
    if !allowed.iter().any(|a| a == action) {
        return Err(bad(format!(
            "{action:?} isn't an action of this item ({})",
            allowed.join(", ")
        )));
    }
    let t = now();
    let body = body.unwrap_or_default();
    let said = match (kind.as_str(), action) {
        (k, a) if k.starts_with("social_") && a != "dismiss" => {
            match crate::social::resolve_inbox(d, k, &key, a) {
                Some(r) => r?,
                None => return Err(bad(format!("{a:?} isn't supported for {k:?} items"))),
            }
        }
        ("feature_guess", a) => {
            katniss_llm::group::resolve_guess(&conn, &body, title.as_deref().unwrap_or(""), a, t)
                .map_err(|e| (Code::BadRequest, e))?
        }
        ("vault_edit", a @ ("keep" | "regenerate")) => {
            let (note, region) = body
                .split_once('\u{1}')
                .ok_or_else(|| internal("malformed vault_edit item"))?;
            let vault = katniss_vault::Vault::new(d.paths.expand(&d.config.vault.path));
            vault
                .resolve(&conn, note, region, a == "keep")
                .map_err(internal)?;
            if a == "keep" {
                "Katniss will leave that part of the note alone".to_string()
            } else {
                "Katniss will rewrite that part at the next sync".to_string()
            }
        }
        ("job_dead", "retry") => {
            let job_key = key.strip_prefix("job:").unwrap_or(&key);
            let job: Option<i64> = conn
                .query_row("SELECT id FROM jobs WHERE key=?1", [job_key], |r| r.get(0))
                .optional()
                .map_err(internal)?;
            match job {
                Some(j) => {
                    jobs::retry(&conn, j, t).map_err(internal)?;
                    "the job is queued again".to_string()
                }
                None => "the job no longer exists".to_string(),
            }
        }
        (_, "dismiss") => "dismissed".to_string(),
        (k, a) => return Err(bad(format!("{a:?} isn't supported for {k:?} items"))),
    };
    let new_state = if action == "dismiss" || action == "skip" {
        "dismissed"
    } else {
        "done"
    };
    resolved(&conn, id, new_state, t).map_err(internal)?;
    Ok(json!({"item": id, "state": new_state, "said": said}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;
    use katniss_core::config::Config;
    use katniss_core::paths::Paths;

    fn daemon(name: &str) -> Daemon {
        let root = std::env::temp_dir().join(format!("katnissd-ops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = Config::default();
        cfg.vault.path = root.join("vault").display().to_string();
        let conn = katniss_core::db::open_in_memory().unwrap();
        conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
        conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(2,'github.com/o/secret','secret',1,0)", []).unwrap();
        Daemon::new(
            Paths::under(&root),
            cfg,
            katniss_core::day::DayClock::new(
                chrono_tz::Asia::Kolkata,
                NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
            conn,
        )
    }

    fn params_of(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    /// The filters the views used to apply themselves are the ops' (V1, V9): the assistant asks the same thing.
    #[test]
    fn lists_filter_by_words_and_state_in_the_op() {
        let d = daemon("filters");
        {
            let c = d.db();
            c.execute("INSERT INTO meetings(id, title, started_at, state, attendees) VALUES('m1','Weekly sync',4000,'done','[\"Asha\"]')", []).unwrap();
            c.execute("INSERT INTO meetings(id, title, started_at, state) VALUES('m2','Planning',5000,'failed')", []).unwrap();
            c.execute("INSERT INTO meetings(id, title, started_at, state) VALUES('m3','Standup',6000,'transcribing')", []).unwrap();
        }
        let ids = |v: &Value| -> Vec<String> {
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["id"].as_str().unwrap().to_string())
                .collect()
        };
        let all = meeting_list(&d, &params_of(json!({}))).unwrap();
        assert_eq!(
            all["counts"],
            json!({"all": 3, "processing": 1, "failed": 1})
        );
        assert_eq!(
            ids(&meeting_list(&d, &params_of(json!({"state": "failed"}))).unwrap()),
            ["m2"]
        );
        assert_eq!(
            ids(&meeting_list(&d, &params_of(json!({"state": "processing"}))).unwrap()),
            ["m3"]
        );
        assert_eq!(
            ids(&meeting_list(&d, &params_of(json!({"text": "asha"}))).unwrap()),
            ["m1"]
        );
        let w = meeting_list(&d, &params_of(json!({"text": "SYNC"}))).unwrap();
        assert_eq!(
            (ids(&w), w["count"].clone()),
            (vec!["m1".to_string()], json!(1))
        );

        inbox(
            &d,
            "vault_edit",
            "k1",
            "You edited the Daybook",
            "kept",
            "[]",
        );
        inbox(&d, "job_dead", "k2", "A summary failed", "timeout", "[]");
        let r = inbox_list(&d, &params_of(json!({"text": "daybook"}))).unwrap();
        assert_eq!(r["count"], 1);
        assert_eq!(r["items"][0]["kind"], "vault_edit");

        let a = todo_add(&d, &params_of(json!({"text": "Review the PR"}))).unwrap()["todo"]["todo"]
            .as_i64()
            .unwrap();
        let b = todo_add(&d, &params_of(json!({"text": "Send invoice"}))).unwrap()["todo"]["todo"]
            .as_i64()
            .unwrap();
        time_add(&d, &params_of(json!({"todo": a, "duration": "1h"}))).unwrap();
        time_add(
            &d,
            &params_of(json!({"todo": b, "duration": "30m", "note": "with the review notes"})),
        )
        .unwrap();
        time_add(&d, &params_of(json!({"todo": b, "duration": "15m"}))).unwrap();
        let t = time_day(&d, &params_of(json!({"text": "review"}))).unwrap();
        assert_eq!(t["entries"].as_array().unwrap().len(), 2, "{t}");
        assert_eq!(t["total"], 5400);
    }

    fn inbox(d: &Daemon, kind: &str, key: &str, title: &str, body: &str, actions: &str) -> i64 {
        let c = d.db();
        c.execute(
            "INSERT INTO inbox(kind, key, title, body, actions, state, created_at) VALUES(?1,?2,?3,?4,?5,'open',1)",
            params![kind, key, title, body, actions],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    fn session(d: &Daemon, id: &str, project: i64) {
        d.db().execute(
            "INSERT INTO sessions(id, tool, project_id, title, started_at, last_at, turns, settled) VALUES(?1,'claude',?2,'Fix retries',100,200,3,1)",
            params![id, project],
        ).unwrap();
    }

    #[test]
    fn a_feature_guess_can_be_accepted_made_new_or_skipped_and_each_closes_the_item() {
        let d = daemon("guess");
        d.db().execute("INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts) VALUES(7,1,'mandates','PayCo mandates','active',1,1)", []).unwrap();
        for s in ["claude:a", "claude:b", "claude:c"] {
            session(&d, s, 1);
        }
        let body = |s: &str| {
            json!({"session": s, "feature_id": 7, "slug": "mandates", "title": "PayCo mandates"})
                .to_string()
        };
        let actions = "[\"yes\",\"new_feature\",\"skip\"]";
        let yes = inbox(
            &d,
            "feature_guess",
            "g:a",
            "Is this part of “PayCo mandates”?",
            &body("claude:a"),
            actions,
        );
        let new = inbox(
            &d,
            "feature_guess",
            "g:b",
            "Is this part of “PayCo mandates”?",
            &body("claude:b"),
            actions,
        );
        let skip = inbox(
            &d,
            "feature_guess",
            "g:c",
            "Is this part of “PayCo mandates”?",
            &body("claude:c"),
            actions,
        );
        inbox_resolve(&d, &params_of(json!({"item": yes, "action": "yes"}))).unwrap();
        inbox_resolve(
            &d,
            &params_of(json!({"item": new, "action": "new_feature"})),
        )
        .unwrap();
        let r = inbox_resolve(&d, &params_of(json!({"item": skip, "action": "skip"}))).unwrap();
        assert_eq!(r["state"], "dismissed");
        let fid = |s: &str| -> Option<i64> {
            d.db()
                .query_row("SELECT feature_id FROM sessions WHERE id=?1", [s], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        assert_eq!(fid("claude:a"), Some(7));
        let own = fid("claude:b").expect("a feature of its own");
        assert_ne!(own, 7);
        assert_eq!(fid("claude:c"), None);
        let open: i64 = d
            .db()
            .query_row("SELECT count(*) FROM inbox WHERE state='open'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(open, 0);
    }

    #[test]
    fn an_item_made_before_answers_were_stored_still_resolves_by_its_title() {
        let d = daemon("legacy");
        d.db().execute("INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts) VALUES(7,1,'mandates','PayCo mandates','active',1,1)", []).unwrap();
        session(&d, "claude:old", 1);
        let id = inbox(
            &d,
            "feature_guess",
            "g:old",
            "Is this part of “PayCo mandates”?",
            "claude:old",
            "[\"yes\",\"skip\"]",
        );
        inbox_resolve(&d, &params_of(json!({"item": id, "action": "yes"}))).unwrap();
        let fid: Option<i64> = d
            .db()
            .query_row(
                "SELECT feature_id FROM sessions WHERE id='claude:old'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(fid, Some(7));
    }

    #[test]
    fn actions_the_item_doesnt_offer_and_second_answers_are_refused() {
        let d = daemon("refuse");
        let id = inbox(&d, "collector_format", "c:x", "x", "", "[\"dismiss\"]");
        let e = inbox_resolve(&d, &params_of(json!({"item": id, "action": "retry"}))).unwrap_err();
        assert_eq!(e.0, Code::BadRequest);
        inbox_resolve(&d, &params_of(json!({"item": id, "action": "dismiss"}))).unwrap();
        let e =
            inbox_resolve(&d, &params_of(json!({"item": id, "action": "dismiss"}))).unwrap_err();
        assert!(e.1.contains("already"), "{}", e.1);
        assert_eq!(
            inbox_resolve(&d, &params_of(json!({"item": 999, "action": "dismiss"})))
                .unwrap_err()
                .0,
            Code::NotFound
        );
    }

    #[test]
    fn earlier_asks_come_back_newest_first_with_their_sources() {
        let d = daemon("history");
        crate::ask::save(
            &d.db(),
            100,
            "first?",
            "one [1]",
            &[json!({"n": 1, "title": "T"})],
            "hybrid",
        );
        crate::ask::save(&d.db(), 200, "second?", "two", &[], "keyword");
        let r = ask_history(&d, &params_of(json!({}))).unwrap();
        let items = r["items"].as_array().unwrap();
        assert_eq!(items[0]["question"], "second?");
        assert_eq!(items[1]["citations"][0]["title"], "T");
        assert_eq!(
            ask_history(&d, &params_of(json!({"limit": 1}))).unwrap()["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn todos_are_added_with_a_parsed_date_listed_in_groups_and_changed() {
        let d = daemon("todos");
        let r = todo_add(&d, &params_of(json!({"text": "send invoice to ronan tomorrow", "parse_date": true, "project": "ledger"}))).unwrap();
        assert_eq!(r["created"], true);
        let t = &r["todo"];
        assert_eq!(
            (t["text"].as_str().unwrap(), t["project"].as_str().unwrap()),
            ("send invoice to ronan", "ledger")
        );
        assert!(t["due"].as_str().is_some());
        let id = t["todo"].as_i64().unwrap();
        // The same words again: the open todo comes back, nothing new.
        let again = todo_add(
            &d,
            &params_of(json!({"text": "Send the invoice to Ronan", "project": "ledger"})),
        )
        .unwrap();
        assert_eq!(
            (
                again["created"].clone(),
                again["todo"]["todo"].as_i64().unwrap()
            ),
            (json!(false), id)
        );
        let jira = todo_add(&d, &params_of(json!({"text": "Fix split income AD-2404"}))).unwrap();
        assert_eq!(jira["todo"]["jira"], "AD-2404");
        let listed = todo_list(&d, &params_of(json!({"text": "ad-2404"}))).unwrap();
        assert_eq!(listed["todos"].as_array().unwrap().len(), 1);
        let done = todo_status(&d, &params_of(json!({"todo": id, "status": "done"}))).unwrap();
        assert_eq!(done["todo"]["status"], "done");
        assert_eq!(
            todo_list(&d, &params_of(json!({}))).unwrap()["todos"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let up = todo_update(
            &d,
            &params_of(json!({"todo": id, "due": "", "owner": "Ronan"})),
        )
        .unwrap();
        assert_eq!(
            (up["todo"]["due"].clone(), up["todo"]["owner"].clone()),
            (Value::Null, json!("Ronan"))
        );
        let sn = todo_snooze(&d, &params_of(json!({"todo": id, "until": "next week"}))).unwrap();
        assert!(sn["todo"]["due"].as_str().is_some());
        assert_eq!(
            todo_add(&d, &params_of(json!({"text": "x", "due": "someday"})))
                .unwrap_err()
                .0,
            Code::BadRequest
        );
        assert_eq!(
            todo_get(&d, &params_of(json!({"todo": 999})))
                .unwrap_err()
                .0,
            Code::NotFound
        );
        assert_eq!(
            todo_add(&d, &params_of(json!({"text": "x", "project": "nope"})))
                .unwrap_err()
                .0,
            Code::NotFound
        );
    }

    #[test]
    fn quick_add_files_the_project_the_person_the_date_and_the_ticket() {
        let d = daemon("quick");
        let r = todo_add(
            &d,
            &params_of(
                json!({"text": "call accountant fri #ledger @ronan AD-77", "quick": true}),
            ),
        )
        .unwrap();
        let t = &r["todo"];
        assert_eq!(t["text"], "call accountant AD-77");
        assert_eq!(
            (
                t["project"].as_str(),
                t["owner"].as_str(),
                t["status"].as_str(),
                t["jira"].as_str()
            ),
            (
                Some("ledger"),
                Some("Ronan"),
                Some("waiting"),
                Some("AD-77")
            )
        );
        assert!(t["due"].as_str().is_some());
        let seen = todo_parse(&d, &params_of(json!({"text": "x #key tomorrow"}))).unwrap();
        assert_eq!(seen["project"], "ledger");
        assert!(seen["due"].as_str().is_some());
        let listed = todo_list(&d, &params_of(json!({"status": "waiting"}))).unwrap();
        assert_eq!(listed["counts"]["waiting"], 1);
        assert_eq!(listed["counts"]["open"], 0);
    }

    #[test]
    fn a_dead_job_is_retried_from_the_inbox() {
        let d = daemon("retry");
        d.db().execute("INSERT INTO jobs(kind, key, payload, lane, state, next_at, created_at, updated_at, attempts) VALUES('collect','collect:git','{}','io','dead',0,0,0,5)", []).unwrap();
        let id = inbox(
            &d,
            "job_dead",
            "job:collect:git",
            "Job failed 5 times: collect",
            "boom",
            "[\"retry\",\"dismiss\"]",
        );
        inbox_resolve(&d, &params_of(json!({"item": id, "action": "retry"}))).unwrap();
        let state: String = d
            .db()
            .query_row("SELECT state FROM jobs WHERE key='collect:git'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(state, "queued");
    }

    #[test]
    fn memory_lists_newest_first_filters_by_kind_and_text_and_hides_excluded_projects() {
        let d = daemon("memory");
        {
            let c = d.db();
            c.execute("INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts) VALUES(1,1,'a','Mandates','active',1,500)", []).unwrap();
            c.execute("INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts) VALUES(2,2,'b','Hidden','active',1,900)", []).unwrap();
            c.execute("INSERT INTO prs(id, project_id, number, title, state, created_at, updated_at) VALUES('h/o/r#1',1,1,'Fix 100% billing','open',1,700)", []).unwrap();
        }
        session(&d, "claude:s", 1);
        let all = memory_list(&d, &params_of(json!({}))).unwrap();
        let titles: Vec<&str> = all["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["Fix 100% billing", "Mandates", "Fix retries"]);
        let prs = memory_list(&d, &params_of(json!({"kind": "pr"}))).unwrap();
        assert_eq!(prs["items"].as_array().unwrap().len(), 1);
        // `%` in the filter is a character, not a wildcard.
        let pct = memory_list(&d, &params_of(json!({"text": "100%"}))).unwrap();
        assert_eq!(pct["items"].as_array().unwrap().len(), 1);
        let none = memory_list(&d, &params_of(json!({"text": "%"}))).unwrap();
        assert_eq!(none["items"].as_array().unwrap().len(), 1);
        assert!(memory_list(&d, &params_of(json!({"kind": "bogus"}))).is_err());
    }

    #[test]
    fn memory_has_daybooks_and_meetings_pages_past_two_hundred_and_counts_each_kind() {
        let d = daemon("memory-pages");
        {
            let c = d.db();
            c.execute("INSERT INTO days(day, state, closed_at, standup) VALUES('2026-11-24','closed',5000,'Did x')", []).unwrap();
            c.execute("INSERT INTO days(day, state) VALUES('2026-11-25','')", [])
                .unwrap();
            c.execute("INSERT INTO meetings(id, title, started_at, state) VALUES('m1','Weekly sync',4000,'done')", []).unwrap();
            for n in 0..250 {
                c.execute(
                    "INSERT INTO prs(id, project_id, number, title, state, created_at, updated_at) VALUES(?1,1,?2,?3,'merged',1,?2)",
                    params![format!("o/r#{n}"), n, format!("PR {n}")],
                )
                .unwrap();
            }
        }
        let all = memory_list(&d, &params_of(json!({"limit": 200}))).unwrap();
        let items = all["items"].as_array().unwrap();
        assert_eq!(items.len(), 200);
        assert_eq!(all["more"], true);
        // Newest first: the Daybook (at the end of its day), then the meeting, then PRs.
        assert_eq!(
            (
                items[0]["kind"].clone(),
                items[0]["id"].clone(),
                items[0]["day"].clone()
            ),
            (json!("day"), json!("2026-11-24"), json!("2026-11-24")),
            "a Daybook's day is the day it is about"
        );
        assert_eq!(items[1]["title"], "Weekly sync");
        // A day without a Daybook (no state) isn't listed.
        assert_eq!(
            all["counts"],
            json!({"all": 252, "day": 1, "feature": 0, "session": 0, "pr": 250, "meeting": 1})
        );
        let next = memory_list(&d, &params_of(json!({"limit": 200, "offset": 200}))).unwrap();
        assert_eq!(next["items"].as_array().unwrap().len(), 52);
        assert_eq!(next["more"], false);
        assert_ne!(next["items"][0]["id"], items[199]["id"], "no row twice");
        for kind in ["day", "meeting"] {
            let only = memory_list(&d, &params_of(json!({"kind": kind}))).unwrap();
            assert_eq!(only["items"].as_array().unwrap().len(), 1, "{kind}");
        }
        // A Daybook is found by its day.
        let by_day = memory_list(&d, &params_of(json!({"text": "11-24"}))).unwrap();
        assert_eq!(by_day["items"][0]["kind"], "day");
        assert_eq!(by_day["counts"]["all"], 1);
        // Its detail: the facts, then the standup until the note is in the vault.
        let e = entity_get(
            &d,
            &params_of(json!({"kind": "day", "entity": "2026-11-24"})),
        )
        .unwrap();
        assert_eq!(e["title"], "Daybook");
        assert!(e["markdown"].as_str().unwrap().contains("Did x"));
    }

    #[test]
    fn a_daybook_row_says_the_first_sentence_of_its_summary_without_citations_or_secrets() {
        let note = "# 2026-11-24\n\n_Updated 15:23_\n\n## Summary\n- Katniss: shipped the **A6** meetings pipeline in [[Meetings|the morning]]. Then the recorder landed. (`e6c713d1` \u{b7} [[Katniss A6]])\n- Second bullet.\n\n## What moved\n";
        assert_eq!(
            daybook_gist(note).as_deref(),
            Some("Katniss: shipped the A6 meetings pipeline in the morning.")
        );
        // One sentence: its citations go, a bracket of its own stays.
        assert_eq!(
            daybook_gist("## Summary\n\n- Fixed the retry flow (finally) ([`abc12345`](https://github.com/o/r/commit/abc))\n").as_deref(),
            Some("Fixed the retry flow (finally)")
        );
        assert_eq!(
            daybook_gist("## Summary\n- Rotated ghp_abcdefghijklmnopqrstuvwxyz0123456789 today.\n")
                .as_deref(),
            Some("Rotated \u{2039}redacted:secret\u{203a} today.")
        );
        let long = format!("## Summary\n- {}\n", "word ".repeat(60));
        let g = daybook_gist(&long).unwrap();
        assert!(g.ends_with('\u{2026}') && g.chars().count() <= 141, "{g}");
        assert_eq!(daybook_gist("# 2026-11-24\n\n## Standup\nx\n"), None);
        assert_eq!(daybook_gist("## Summary\n\n## What moved\n- x\n"), None);

        // memory_list carries it for a Daybook with a note, and nothing for one without.
        let d = daemon("daybook-gist");
        {
            let c = d.db();
            c.execute(
                "INSERT INTO days(day, state) VALUES('2026-11-24','closed')",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO days(day, state) VALUES('2026-11-23','closed')",
                [],
            )
            .unwrap();
            c.execute("INSERT INTO vault_files(katniss_id, path) VALUES('day:2026-11-24','Daybook/2026-11-24.md')", []).unwrap();
        }
        let root = d.paths.expand(&d.config.vault.path);
        std::fs::create_dir_all(root.join("Daybook")).unwrap();
        std::fs::write(
            root.join("Daybook/2026-11-24.md"),
            format!("---\nkind: daybook\n---\n{note}"),
        )
        .unwrap();
        let days = memory_list(&d, &params_of(json!({"kind": "day"}))).unwrap();
        let items = days["items"].as_array().unwrap();
        assert_eq!(items[0]["id"], "2026-11-24");
        assert_eq!(
            items[0]["summary"],
            "Katniss: shipped the A6 meetings pipeline in the morning."
        );
        assert!(items[1].get("summary").is_none(), "{}", items[1]);
    }

    #[test]
    fn a_commit_of_a_github_project_has_its_page() {
        let d = daemon("commit-url");
        d.db()
            .execute(
                "INSERT INTO commits(sha, project_id, ts, subject) VALUES('abc123',1,5,'Fix it')",
                [],
            )
            .unwrap();
        d.db().execute("INSERT INTO chunks(entity_type, entity_id, ts, title, text, hash) VALUES('commit','abc123',5,'Fix it','Fix it','h')", []).unwrap();
        let e = entity_get(
            &d,
            &params_of(json!({"kind": "commit", "entity": "abc123"})),
        )
        .unwrap();
        assert_eq!(e["url"], "https://github.com/o/ledger/commit/abc123");
    }

    #[test]
    fn a_meeting_comes_with_its_notes_and_every_line_said() {
        let d = daemon("meeting-transcript");
        {
            let c = d.db();
            c.execute(
                "INSERT INTO meetings(id, title, started_at, ended_at, state, notes) VALUES('m1','Sync',1000,2800,'done','{\"summary\":[\"x\"]}')",
                [],
            )
            .unwrap();
            for (n, who, text) in [(0, "Me", "hello"), (1, "Jazer", "the mandate flow")] {
                c.execute(
                    "INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw) VALUES('m1','mic',?1,?2,?3,?4)",
                    params![n * 192_000, n * 192_000 + 1000, who, text],
                )
                .unwrap();
            }
        }
        d.db()
            .execute("INSERT INTO meeting_speakers(meeting_id, idx, name, seconds) VALUES('m1',0,NULL,4.0)", [])
            .unwrap();
        d.db()
            .execute(
                "INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw) VALUES('m1','sys',400000,401000,'Speaker 1','we ship it on friday then')",
                [],
            )
            .unwrap();
        let v = meeting_get(&d, &params_of(json!({"meeting": "m1"}))).unwrap();
        // What the review shows, worked out here for every client (V1).
        assert_eq!(v["note_suggestion"], "x.");
        assert!(
            v["speakers"][0]["excerpt"]
                .as_str()
                .unwrap()
                .contains("Speaker 1: we ship it on friday then"),
            "{}",
            v["speakers"]
        );
        assert_eq!(v["notes"]["summary"], json!(["x"]));
        assert_eq!(
            v["transcript"],
            json!([{"t_ms": 0, "speaker": "Me", "text": "hello"},
                   {"t_ms": 192_000, "speaker": "Jazer", "text": "the mandate flow"},
                   {"t_ms": 400_000, "speaker": "Speaker 1", "text": "we ship it on friday then"}])
        );
    }

    #[test]
    fn an_entity_previews_from_its_vault_note_without_frontmatter_else_from_the_index() {
        let d = daemon("entity");
        d.db().execute("INSERT INTO chunks(entity_type, entity_id, ts, title, text, hash) VALUES('session','claude:s',1,'t','From the index','h')", []).unwrap();
        let r = entity_get(
            &d,
            &params_of(json!({"kind": "session", "entity": "claude:s"})),
        )
        .unwrap();
        assert_eq!(r["markdown"], "From the index");
        // Now a note exists in the vault.
        let vault = d.paths.expand(&d.config.vault.path);
        std::fs::create_dir_all(vault.join("Katniss")).unwrap();
        std::fs::write(
            vault.join("Katniss/s.md"),
            "---\nkatniss_id: x\n---\n# Note\nFrom the note\n",
        )
        .unwrap();
        d.db().execute("INSERT INTO vault_files(katniss_id, path, written_at) VALUES('session:claude:s','Katniss/s.md',1)", []).unwrap();
        let r = entity_get(
            &d,
            &params_of(json!({"kind": "session", "entity": "claude:s"})),
        )
        .unwrap();
        assert_eq!(r["markdown"], "# Note\nFrom the note");
        assert_eq!(r["note"], "Katniss/s.md");
        assert_eq!(
            r["obsidian_url"],
            "obsidian://open?vault=vault&file=Katniss%2Fs"
        );
        // A session's "When" has its times: within a day, and across two (Kolkata, days start at 04:00).
        let ist = |s: &str| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M")
                .unwrap()
                .and_utc()
                .timestamp()
                - 19_800
        };
        let when = |start: &str, last: &str| {
            d.db()
                .execute("DELETE FROM sessions WHERE id='claude:w'", [])
                .unwrap();
            d.db().execute(
                "INSERT INTO sessions(id, tool, project_id, title, started_at, last_at, turns, settled) VALUES('claude:w','claude',1,'W',?1,?2,3,1)",
                params![ist(start), ist(last)],
            ).unwrap();
            let r = entity_get(
                &d,
                &params_of(json!({"kind": "session", "entity": "claude:w"})),
            )
            .unwrap();
            r["properties"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["label"] == "When")
                .unwrap()["value"]
                .clone()
        };
        assert_eq!(
            when("2026-11-25 16:42", "2026-11-25 18:10"),
            "2026-11-25 16:42 \u{2013} 18:10"
        );
        assert_eq!(
            when("2026-11-25 16:42", "2026-11-26 22:37"),
            "2026-11-25 16:42 \u{2013} 2026-11-26 22:37"
        );
        assert_eq!(
            when("2026-11-25 23:00", "2026-11-26 01:30"),
            "2026-11-25 23:00 \u{2013} 01:30",
            "before 04:00 is still that day"
        );
        assert_eq!(
            entity_get(&d, &params_of(json!({"kind": "session", "entity": "nope"})))
                .unwrap_err()
                .0,
            Code::NotFound
        );
    }

    #[test]
    fn a_feature_without_a_note_or_chunks_previews_from_its_rows() {
        let d = daemon("feature-facts");
        {
            let c = d.db();
            c.execute("INSERT INTO features(id, project_id, slug, title, status, first_ts, last_ts) VALUES(592,1,'mandates','PayCo mandates','active',100000,400000)", []).unwrap();
            c.execute("INSERT INTO prs(id, project_id, number, title, state, created_at, updated_at) VALUES('h/o/r#4',1,4,'Retry mandates','merged',1,2)", []).unwrap();
            c.execute("INSERT INTO events(ts, day, kind, source, source_ref, project_id, feature_id, payload) VALUES(1,'2026-11-01','pr_open','github','x',1,592,'{\"pr\":\"h/o/r#4\"}')", []).unwrap();
        }
        session(&d, "claude:s", 1);
        d.db()
            .execute("UPDATE sessions SET feature_id=592 WHERE id='claude:s'", [])
            .unwrap();
        let r = entity_get(&d, &params_of(json!({"kind": "feature", "entity": "592"}))).unwrap();
        assert_eq!(r["title"], "PayCo mandates");
        let props = r["properties"].as_array().unwrap();
        let get = |l: &str| {
            props
                .iter()
                .find(|p| p["label"] == l)
                .map(|p| p["value"].clone())
        };
        assert_eq!(get("Project"), Some(json!("ledger")));
        assert_eq!(get("Status"), Some(json!("active")));
        assert_eq!(get("Sessions"), Some(json!("1")));
        let md = r["markdown"].as_str().unwrap();
        assert!(
            md.contains("- Fix retries") && md.contains("- Retry mandates · merged"),
            "{md}"
        );
        // A feature with nothing linked yet still reads as something, not an error.
        d.db().execute("INSERT INTO features(id, project_id, slug, title, status) VALUES(593,1,'new','Fresh work','active')", []).unwrap();
        let fresh =
            entity_get(&d, &params_of(json!({"kind": "feature", "entity": "593"}))).unwrap();
        assert_eq!(fresh["title"], "Fresh work");
        assert!(!fresh["markdown"].as_str().unwrap().is_empty());
        // Something that isn't there at all is still not_found.
        assert_eq!(
            entity_get(&d, &params_of(json!({"kind": "feature", "entity": "9999"})))
                .unwrap_err()
                .0,
            Code::NotFound
        );
    }

    #[test]
    fn a_note_reads_without_frontmatter_or_markers() {
        let t = "---\nkatniss_id: x\n---\n# Title\n<!-- katniss:begin summary -->\nBody\n<!-- katniss:end summary -->\n";
        assert_eq!(readable(t), "# Title\nBody");
        assert_eq!(readable("plain"), "plain");
    }

    #[test]
    fn only_sessions_prs_and_features_have_notes() {
        assert_eq!(vault_id("feature", "12").as_deref(), Some("feature:12"));
        assert_eq!(
            vault_id("session", "claude:a").as_deref(),
            Some("session:claude:a")
        );
        assert_eq!(vault_id("commit", "abc"), None);
    }

    #[test]
    fn a_meeting_is_reviewed_names_description_and_tasks() {
        let d = daemon("review");
        {
            let c = d.db();
            c.execute(
                "INSERT INTO meetings(id, title, started_at, ended_at, state, notes) VALUES('m1','Call 10:00',1000,2800,'done','{\"summary\":[\"x\"]}')",
                [],
            )
            .unwrap();
            for n in 0..2 {
                c.execute(
                    "INSERT INTO todos(text, owner, status, source_kind, source_id, created_at, updated_at)
                     VALUES(?1,'me','suggested','meeting',?2,5,5)",
                    params![format!("task {n}"), format!("m1:{n}")],
                )
                .unwrap();
            }
        }
        let got = |d: &Daemon| {
            meeting_get(d, &params_of(json!({"meeting": "m1"}))).unwrap()["meeting"].clone()
        };
        let m = got(&d);
        assert_eq!(
            (
                m["reviewed"].clone(),
                m["pending_tasks"].clone(),
                m["todos"].clone()
            ),
            (json!(false), json!(2), json!(0))
        );
        let r = meeting_do(&d, &params_of(json!({"meeting": "m1", "action": "details",
            "attendees": "Sasha, Mara", "description": "Release planning", "title": "Release sync"}))).unwrap();
        assert_eq!(r["attendees"], json!(["Sasha", "Mara"]));
        let m = got(&d);
        assert_eq!(
            (
                m["title"].clone(),
                m["description"].clone(),
                m["attendees"].clone()
            ),
            (
                json!("Release sync"),
                json!("Release planning"),
                json!(["Sasha", "Mara"])
            )
        );
        assert_eq!(got(&d)["details_saved"], true);
        assert_eq!(got(&d)["reviewed"], false, "two tasks still wait");
        assert_eq!(
            people_list(&d, &params_of(json!({}))).unwrap()["names"],
            json!(["Mara", "Sasha"])
        );
        let r = meeting_do(
            &d,
            &params_of(json!({"meeting": "m1", "action": "add_all"})),
        )
        .unwrap();
        assert_eq!(
            (r["changed"].clone(), r["reviewed"].clone()),
            (json!(2), json!(true)),
            "names saved and no task left: the review is complete"
        );
        let m = got(&d);
        assert_eq!(
            (m["pending_tasks"].clone(), m["todos"].clone()),
            (json!(0), json!(2))
        );
        assert_eq!(
            meeting_do(
                &d,
                &params_of(json!({"meeting": "m1", "action": "finish_review"}))
            )
            .unwrap()["reviewed"],
            true
        );
        assert_eq!(got(&d)["reviewed"], true);
        assert_eq!(
            meeting_do(
                &d,
                &params_of(json!({"meeting": "nope", "action": "details"}))
            )
            .unwrap_err()
            .0,
            Code::NotFound
        );
        assert_eq!(
            meeting_do(&d, &params_of(json!({"meeting": "m1", "action": "wat"})))
                .unwrap_err()
                .0,
            Code::BadRequest
        );
    }
    #[test]
    fn time_on_a_todo_runs_from_the_timer_to_the_day_log() {
        let d = daemon("time");
        let todo = |text: &str| {
            todo_add(&d, &params_of(json!({"text": text}))).unwrap()["todo"]["todo"]
                .as_i64()
                .unwrap()
        };
        let (a, b) = (
            todo("Write the royalty scope"),
            todo("Review the webhook fix"),
        );
        let t = time_start(&d, &params_of(json!({"todo": a}))).unwrap();
        assert_eq!(t["entry"]["running"], true);
        assert_eq!(t["entry"]["todo_text"], "Write the royalty scope");
        assert_eq!(
            time_running(&d, &params_of(json!({}))).unwrap()["entry"]["todo"],
            a
        );
        // Starting another stops the first; under 30 s that leaves nothing (a mis-click).
        let t = time_start(&d, &params_of(json!({"todo": b}))).unwrap();
        assert!(t["stopped"].is_null());
        // Typed time, in words, on today and on a named day.
        let e = time_add(
            &d,
            &params_of(json!({"todo": a, "duration": "1h 30m", "note": "scoping"})),
        )
        .unwrap();
        assert_eq!(e["entry"]["seconds"], 5400);
        let old = time_add(
            &d,
            &params_of(json!({"todo": a, "duration": "45m", "day": "yesterday"})),
        )
        .unwrap();
        assert_eq!(
            time_add(&d, &params_of(json!({"todo": a, "duration": "soon"})))
                .unwrap_err()
                .0,
            Code::BadRequest
        );
        let today = time_day(&d, &params_of(json!({}))).unwrap();
        let rows = today["entries"].as_array().unwrap();
        assert_eq!(
            rows.len(),
            2,
            "today: the typed hour and a half, and the running timer"
        );
        assert!(rows.iter().any(|r| r["note"] == "scoping"));
        let both = time_day(&d, &params_of(json!({"day": "yesterday", "to": "today"}))).unwrap();
        assert_eq!(both["entries"].as_array().unwrap().len(), 3);
        // The todo shows what it has taken.
        let got = todo_get(&d, &params_of(json!({"todo": a}))).unwrap();
        assert_eq!(got["todo"]["time"]["total"], 5400 + 2700);
        assert_eq!(got["todo"]["time"]["today"], 5400);
        // Editing and deleting.
        let id = old["entry"]["entry"].as_i64().unwrap();
        let up = time_update(
            &d,
            &params_of(json!({"entry": id, "duration": "1h", "note": "call"})),
        )
        .unwrap();
        assert_eq!(
            (up["entry"]["seconds"].clone(), up["entry"]["note"].clone()),
            (json!(3600), json!("call"))
        );
        time_delete(&d, &params_of(json!({"entry": id}))).unwrap();
        assert_eq!(
            time_delete(&d, &params_of(json!({"entry": id})))
                .unwrap_err()
                .0,
            Code::NotFound
        );
        // Finishing the todo that is being timed stops the timer.
        todo_status(&d, &params_of(json!({"todo": b, "status": "done"}))).unwrap();
        assert!(time_running(&d, &params_of(json!({}))).unwrap()["entry"].is_null());
        // A done todo can't be timed.
        assert_eq!(
            time_start(&d, &params_of(json!({"todo": b})))
                .unwrap_err()
                .0,
            Code::BadRequest
        );
    }

    #[test]
    fn a_suggested_todo_the_person_adds_or_drops_is_a_verdict_and_nothing_else_is() {
        let d = daemon("verdict");
        let conn = d.db();
        for (id, text) in [(1, "Review the contract"), (2, "Thanks everyone")] {
            conn.execute(
                "INSERT INTO todos(id, text, owner, status, source_kind, created_at, updated_at)
                 VALUES(?1, ?2, 'me', 'suggested', 'meeting', 0, 0)",
                rusqlite::params![id, text],
            )
            .unwrap();
        }
        drop(conn);
        todo_status(&d, &params_of(json!({"todo": 1, "status": "open"}))).unwrap();
        todo_status(&d, &params_of(json!({"todo": 2, "status": "dropped"}))).unwrap();
        // A later change of an ordinary todo, and undoing back to suggested, say nothing.
        todo_status(&d, &params_of(json!({"todo": 1, "status": "done"}))).unwrap();
        todo_status(&d, &params_of(json!({"todo": 2, "status": "suggested"}))).unwrap();
        let rows: Vec<(String, String, String)> = d
            .db()
            .prepare("SELECT subject, outcome, detail FROM learn_events WHERE kind='todo_verdict' ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                (
                    "todo:1".into(),
                    "accepted".into(),
                    "Review the contract".into()
                ),
                (
                    "todo:2".into(),
                    "dismissed".into(),
                    "Thanks everyone".into()
                ),
            ]
        );
    }
}
