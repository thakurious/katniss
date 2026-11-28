//! `Katniss/Todos.md` (PLAN A7.3): the task list as checkboxes, with checkbox state read back.
//!
//! The generated part is one region (`todos`); every line ends with `<!--t:ID-->`. When the human ticks a box
//! in Obsidian, `read_back` reads the state by id and updates the database; text edits inside the region are
//! ignored and reverted at the next regeneration. Lines the human writes *outside* the region
//! (`- [ ] send the invoice fri`) become new todos, once each. Nothing outside the region is ever changed.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use chrono::NaiveDate;
use katniss_core::dates::split_trailing;
use katniss_core::redact::redact;
use katniss_core::todos::{self, Bucket, Filter, NewTodo, Todo};
use rusqlite::params;
use sha2::{Digest, Sha256};

use crate::notes::Ctx;
use crate::{Error, Note, Vault};

pub const NOTE_ID: &str = "todos";
const REGION: &str = "todos";
/// `meta` key: hashes of the outside lines already turned into todos.
const SEEN_KEY: &str = "todos.obsidian_seen";
/// `meta` key: the box state (`id` → ticked) as last written, to tell the human's tick from a stale file.
const WRITTEN_KEY: &str = "todos.written";

fn written(conn: &rusqlite::Connection) -> std::collections::BTreeMap<i64, bool> {
    conn.query_row("SELECT value FROM meta WHERE key=?1", [WRITTEN_KEY], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| serde_json::from_str(&v).ok())
    .unwrap_or_default()
}

/// Box states of a rendered list.
fn states(body: &str) -> std::collections::BTreeMap<i64, bool> {
    body.lines()
        .filter_map(|l| Some((marker_id(l)?, checkbox(l)?.0)))
        .collect()
}

fn clean(text: &str) -> String {
    text.replace("<!--", "").replace("-->", "")
}

fn line(t: &Todo, today: NaiveDate) -> String {
    let mut meta: Vec<String> = Vec::new();
    if let Some(d) = t
        .due
        .as_deref()
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    {
        meta.push(format!(
            "due {}",
            if d == today {
                "today".to_string()
            } else {
                d.format("%a %-d %b").to_string()
            }
        ));
    }
    if t.owner != "me" {
        meta.push(format!("for {}", t.owner));
    }
    if let Some(p) = &t.project {
        meta.push(p.clone());
    }
    if let Some(j) = &t.jira {
        meta.push(j.clone());
    }
    if let Some(s) = &t.source_label {
        meta.push(s.clone());
    }
    let tail = if meta.is_empty() {
        String::new()
    } else {
        format!(" — *{}*", clean(&meta.join(" · ")))
    };
    format!(
        "- [{}] {}{} <!--t:{}-->",
        if t.status == "done" { "x" } else { " " },
        clean(&t.text),
        tail,
        t.id
    )
}

/// The note: open todos by due group, then waiting, then what was done in the last week.
pub fn render(c: &Ctx<'_>, now: i64) -> rusqlite::Result<Note> {
    let today = c.clock.day_of(now);
    let open = todos::list(
        c.conn,
        &Filter {
            status: Some("open".into()),
            ..Filter::default()
        },
    )
    .map_err(to_sql)?;
    let waiting = todos::list(
        c.conn,
        &Filter {
            status: Some("waiting".into()),
            ..Filter::default()
        },
    )
    .map_err(to_sql)?;
    let done: Vec<Todo> = todos::list(
        c.conn,
        &Filter {
            status: Some("done".into()),
            limit: Some(100),
            ..Filter::default()
        },
    )
    .map_err(to_sql)?
    .into_iter()
    .filter(|t| t.done_at.is_some_and(|d| d >= now - 7 * 86_400))
    .collect();
    let mut body = String::from("Tick a box to finish a todo. To add one, write `- [ ] what to do (and a date like fri)` anywhere below the generated list.\n");
    for b in [
        Bucket::Overdue,
        Bucket::Today,
        Bucket::ThisWeek,
        Bucket::Later,
        Bucket::NoDate,
    ] {
        let rows: Vec<&Todo> = open
            .iter()
            .filter(|t| todos::bucket(t.due.as_deref(), today) == b)
            .collect();
        if rows.is_empty() {
            continue;
        }
        let _ = writeln!(body, "\n## {}", b.label());
        for t in rows {
            let _ = writeln!(body, "{}", line(t, today));
        }
    }
    if !waiting.is_empty() {
        let _ = writeln!(body, "\n## Waiting on others");
        for t in &waiting {
            let _ = writeln!(body, "{}", line(t, today));
        }
    }
    if !done.is_empty() {
        let _ = writeln!(body, "\n## Done this week");
        for t in &done {
            let _ = writeln!(body, "{}", line(t, today));
        }
    }
    if open.is_empty() && waiting.is_empty() && done.is_empty() {
        body.push_str("\nNothing on the list.\n");
    }
    Ok(Note {
        id: NOTE_ID.into(),
        path: format!("{}/Todos.md", c.root).into(),
        title: "Todos".into(),
        frontmatter: vec![("type".into(), "todos".into())],
        regions: vec![(REGION.into(), body)],
    })
}

fn to_sql(e: todos::Error) -> rusqlite::Error {
    match e {
        todos::Error::Db(e) => e,
        other => rusqlite::Error::ToSqlConversionFailure(Box::new(other)),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReadBack {
    pub done: usize,
    pub reopened: usize,
    pub added: usize,
}

fn line_hash(text: &str) -> String {
    let d = Sha256::digest(todos::normalize(text).as_bytes());
    d.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The id in a trailing `<!--t:12-->`.
fn marker_id(line: &str) -> Option<i64> {
    let i = line.rfind("<!--t:")?;
    line[i + 6..].split("-->").next()?.trim().parse().ok()
}

/// `(checked, text)` of a checkbox line (`- [ ] text`, `* [x] text`).
fn checkbox(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start();
    let t = t.strip_prefix("- ").or_else(|| t.strip_prefix("* "))?;
    let (state, rest) = t.split_at(t.find(']')? + 1);
    match state {
        "[ ]" => Some((false, rest.trim())),
        "[x]" | "[X]" => Some((true, rest.trim())),
        _ => None,
    }
}

/// Reads `Todos.md` and applies what the human did there: ticks and unticks by id, new lines outside the
/// region as new todos. Returns what changed. A missing file changes nothing.
pub fn read_back(c: &Ctx<'_>, vault: &Vault, now: i64) -> Result<ReadBack, Error> {
    let Some(path) = vault.find_by_id(NOTE_ID) else {
        return Ok(ReadBack::default());
    };
    let text = std::fs::read_to_string(&path).map_err(|e| Error::Io(path.clone(), e))?;
    let today = c.clock.day_of(now);
    let mut out = ReadBack::default();
    let mut in_region = false;
    let mut seen: BTreeSet<String> = c
        .conn
        .query_row("SELECT value FROM meta WHERE key=?1", [SEEN_KEY], |r| {
            r.get::<_, String>(0)
        })
        .ok()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default();
    let mut seen_changed = false;
    let last = written(c.conn);
    for l in text.lines() {
        if l.contains("<!-- katniss:begin todos -->") {
            in_region = true;
            continue;
        }
        if l.contains("<!-- katniss:end todos -->") {
            in_region = false;
            continue;
        }
        let Some((checked, body)) = checkbox(l) else {
            continue;
        };
        if in_region {
            let Some(id) = marker_id(l) else { continue };
            let Ok(t) = todos::get(c.conn, id) else {
                continue;
            };
            // A box that still shows what was last written is not the human's doing (the list may be
            // older than the database); only a box that differs from it is.
            if last.get(&id) == Some(&checked) {
                continue;
            }
            if checked && matches!(t.status.as_str(), "open" | "waiting") {
                todos::set_status(c.conn, id, "done", now).map_err(|e| Error::Db(to_sql(e)))?;
                out.done += 1;
            } else if !checked && t.status == "done" {
                todos::set_status(c.conn, id, "open", now).map_err(|e| Error::Db(to_sql(e)))?;
                out.reopened += 1;
            }
        } else if !checked && !body.is_empty() {
            let h = line_hash(body);
            if !seen.insert(h) {
                continue;
            }
            seen_changed = true;
            let (words, due) = split_trailing(&redact(body).text, today);
            let added = todos::add(
                c.conn,
                &NewTodo {
                    text: words,
                    due: due.map(|d| d.format("%Y-%m-%d").to_string()),
                    source_kind: Some("obsidian".into()),
                    source_label: Some("written in Todos.md".into()),
                    ..NewTodo::default()
                },
                now,
            );
            if matches!(added, Ok(a) if a.created) {
                out.added += 1;
            }
        }
    }
    if seen_changed {
        let list: Vec<&String> = seen.iter().collect();
        c.conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![SEEN_KEY, serde_json::to_string(&list).unwrap_or_default()],
        )?;
    }
    Ok(out)
}

/// One cycle: apply what the human did in the file, then write the list again. The recorded region hash is set
/// to the file's current text first, so a tick is not mistaken for an edit of generated text (which would
/// stop the write and ask in the Inbox); text edits inside the region are replaced, as the plan says.
pub fn cycle(c: &Ctx<'_>, vault: &Vault, now: i64) -> Result<(ReadBack, crate::Outcome), Error> {
    let rb = read_back(c, vault, now)?;
    if vault.find_by_id(NOTE_ID).is_some() {
        vault.resolve(c.conn, NOTE_ID, REGION, false)?;
    }
    let note = render(c, now)?;
    let outcome = vault.write(c.conn, &note, now)?;
    let now_written = states(&note.regions[0].1);
    if now_written != written(c.conn) {
        c.conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![WRITTEN_KEY, serde_json::to_string(&now_written).unwrap_or_default()],
        )?;
    }
    Ok((rb, outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkbox_lines_and_markers_are_read_exactly() {
        assert_eq!(checkbox("- [ ] send it"), Some((false, "send it")));
        assert_eq!(
            checkbox("  * [X] done thing <!--t:4-->"),
            Some((true, "done thing <!--t:4-->"))
        );
        assert_eq!(checkbox("- [-] nope"), None);
        assert_eq!(checkbox("plain"), None);
        assert_eq!(marker_id("- [ ] x — *p* <!--t:12-->"), Some(12));
        assert_eq!(marker_id("- [ ] no marker"), None);
    }
}
