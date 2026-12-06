//! Katniss's own task list (PLAN A7, D19 amendment). Every todo has a Katniss id and words of its own;
//! a Jira key is an alias (`jira`) that search finds, never the identity. A todo records its source
//! (`manual`, `session`, `meeting`, `obsidian`, later `jira`/`slack`/`gmail`) so Katniss can say where it came from.
//!
//! Status: `suggested` (offered from a session's follow-ups, waiting for a yes), `open`, `waiting` (on
//! someone else), `done`, `dropped`. A duplicate found by an automatic source is stored with `dedupe_of`
//! and shown as "also mentioned in …" on the original; a manual add that repeats an open todo just returns it.

use std::collections::BTreeSet;

use chrono::{Datelike, Duration, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::day::DayClock;
use crate::redact::redact;

/// Longest todo text kept.
const MAX_TEXT: usize = 400;

#[derive(Debug, Clone, Default)]
pub struct NewTodo {
    pub text: String,
    /// `me` (default) or a person's name.
    pub owner: Option<String>,
    /// `YYYY-MM-DD`.
    pub due: Option<String>,
    pub project_id: Option<i64>,
    pub source_kind: Option<String>,
    pub source_id: Option<String>,
    pub source_ms: Option<i64>,
    pub source_label: Option<String>,
    pub jira: Option<String>,
    pub notes: Option<String>,
    /// `open` (default) or `suggested`.
    pub status: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Added {
    pub id: i64,
    /// The open todo this one repeats.
    pub duplicate_of: Option<i64>,
    /// False when a manual add found the same todo already open and made no new row.
    pub created: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Patch {
    pub text: Option<String>,
    pub owner: Option<String>,
    /// `Some("")` clears the due date.
    pub due: Option<String>,
    pub project_id: Option<Option<i64>>,
    pub jira: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Todo {
    pub id: i64,
    pub text: String,
    pub owner: String,
    pub status: String,
    pub due: Option<String>,
    pub project_id: Option<i64>,
    pub project: Option<String>,
    pub source_kind: Option<String>,
    pub source_id: Option<String>,
    pub source_label: Option<String>,
    pub jira: Option<String>,
    pub notes: Option<String>,
    pub snoozed_until: Option<i64>,
    pub created_at: i64,
    pub done_at: Option<i64>,
    /// How many duplicates point at this todo.
    pub also: i64,
}

impl Todo {
    pub fn to_json(&self) -> Value {
        json!({
            "todo": self.id, "text": self.text, "owner": self.owner, "status": self.status, "due": self.due,
            "project_id": self.project_id, "project": self.project, "source_kind": self.source_kind,
            "source_id": self.source_id, "source_label": self.source_label, "jira": self.jira,
            "notes": self.notes, "snoozed_until": self.snoozed_until, "created_at": self.created_at,
            "done_at": self.done_at, "also": self.also,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("no todo {0}")]
    NotFound(i64),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

/// Lowercase words only, so "Send the invoice to Ronan!" and "send invoice to ronan" compare equal.
pub fn normalize(text: &str) -> String {
    const FILLER: &[&str] = &["the", "a", "an", "to", "please", "and"];
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !FILLER.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Same todo said twice: equal after `normalize`, or at least 85 % of the words shared (three words or more).
pub fn similar(a: &str, b: &str) -> bool {
    let (na, nb) = (normalize(a), normalize(b));
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    let (wa, wb): (BTreeSet<&str>, BTreeSet<&str>) =
        (na.split(' ').collect(), nb.split(' ').collect());
    if wa.len().min(wb.len()) < 3 {
        return false;
    }
    let both = wa.intersection(&wb).count() as f64;
    let any = wa.union(&wb).count() as f64;
    both / any >= 0.85
}

/// Jira-looking keys in `text` (`AD-2404`, `ad-2404`), upper-cased, first first. Only a prefix of two to
/// six letters and up to five digits counts, so `utf-8` and `phase-11` don't.
pub fn jira_keys(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in text.split(|c: char| !(c.is_alphanumeric() || c == '-')) {
        let Some((prefix, num)) = w.split_once('-') else {
            continue;
        };
        if (2..=6).contains(&prefix.len())
            && prefix.chars().all(|c| c.is_ascii_alphabetic())
            && !num.is_empty()
            && num.len() <= 5
            && num.chars().all(|c| c.is_ascii_digit())
            && !matches!(
                prefix.to_lowercase().as_str(),
                "utf" | "iso" | "sha" | "phase" | "step" | "gpt"
            )
        {
            let k = format!("{}-{}", prefix.to_uppercase(), num);
            if !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out
}

fn valid_day(s: &str) -> bool {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

fn clean_text(text: &str) -> Result<String, Error> {
    let t = redact(text)
        .text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if t.is_empty() {
        return Err(Error::Invalid("a todo needs some text".into()));
    }
    Ok(t.chars().take(MAX_TEXT).collect())
}

const COLS: &str = "t.id, t.text, COALESCE(t.owner,'me'), COALESCE(t.status,'open'), t.due, t.project_id, p.name,
    t.source_kind, t.source_id, t.source_label, t.jira, t.notes, t.snoozed_until, COALESCE(t.created_at,0), t.done_at,
    (SELECT count(*) FROM todos d WHERE d.dedupe_of = t.id)";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Todo> {
    Ok(Todo {
        id: r.get(0)?,
        text: r.get(1)?,
        owner: r.get(2)?,
        status: r.get(3)?,
        due: r.get(4)?,
        project_id: r.get(5)?,
        project: r.get(6)?,
        source_kind: r.get(7)?,
        source_id: r.get(8)?,
        source_label: r.get(9)?,
        jira: r.get(10)?,
        notes: r.get(11)?,
        snoozed_until: r.get(12)?,
        created_at: r.get(13)?,
        done_at: r.get(14)?,
        also: r.get(15)?,
    })
}

pub fn get(conn: &Connection, id: i64) -> Result<Todo, Error> {
    conn.query_row(
        &format!("SELECT {COLS} FROM todos t LEFT JOIN projects p ON p.id = t.project_id WHERE t.id = ?1"),
        [id],
        row,
    )
    .optional()?
    .ok_or(Error::NotFound(id))
}

/// Adds a todo. A Jira key in the text becomes the alias (and stays in the text, which is what the human wrote).
pub fn add(conn: &Connection, new: &NewTodo, now: i64) -> Result<Added, Error> {
    let text = clean_text(&new.text)?;
    if let Some(d) = &new.due {
        if !valid_day(d) {
            return Err(Error::Invalid(format!("{d:?} isn't a date (YYYY-MM-DD)")));
        }
    }
    let kind = new.source_kind.clone().unwrap_or_else(|| "manual".into());
    let status = new.status.clone().unwrap_or_else(|| "open".into());
    if !["open", "suggested"].contains(&status.as_str()) {
        return Err(Error::Invalid("a new todo is open or suggested".into()));
    }
    let owner = new
        .owner
        .clone()
        .filter(|o| !o.trim().is_empty())
        .unwrap_or_else(|| "me".into());
    // The same source item twice is the same todo (a session's follow-up seen again).
    if let Some(sid) = &new.source_id {
        if let Some(id) = conn
            .query_row(
                "SELECT id FROM todos WHERE source_kind = ?1 AND source_id = ?2",
                params![kind, sid],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(Added {
                id,
                duplicate_of: None,
                created: false,
            });
        }
    }
    let duplicate_of: Option<i64> = {
        let mut s = conn.prepare(
            "SELECT id, text FROM todos WHERE status IN ('open','waiting') AND dedupe_of IS NULL
               AND COALESCE(owner,'me') = ?1 AND COALESCE(project_id, 0) = COALESCE(?2, 0)",
        )?;
        let rows = s.query_map(params![owner, new.project_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut found = None;
        for r in rows {
            let (id, t) = r?;
            if similar(&t, &text) {
                found = Some(id);
                break;
            }
        }
        found
    };
    if let (Some(id), "manual") = (duplicate_of, kind.as_str()) {
        return Ok(Added {
            id,
            duplicate_of: Some(id),
            created: false,
        });
    }
    let jira = new
        .jira
        .clone()
        .filter(|j| !j.trim().is_empty())
        .map(|j| j.trim().to_uppercase())
        .or_else(|| jira_keys(&text).into_iter().next());
    conn.execute(
        "INSERT INTO todos(text, owner, status, due, project_id, source_kind, source_id, source_ms, source_label,
                           jira, notes, created_at, updated_at, dedupe_of)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13)",
        params![
            text,
            owner,
            status,
            new.due,
            new.project_id,
            kind,
            new.source_id,
            new.source_ms,
            new.source_label,
            jira,
            new.notes.as_deref().map(|n| redact(n).text),
            now,
            duplicate_of
        ],
    )?;
    Ok(Added {
        id: conn.last_insert_rowid(),
        duplicate_of,
        created: true,
    })
}

pub fn update(conn: &Connection, id: i64, p: &Patch, now: i64) -> Result<Todo, Error> {
    get(conn, id)?;
    if let Some(t) = &p.text {
        let t = clean_text(t)?;
        conn.execute("UPDATE todos SET text=?2 WHERE id=?1", params![id, t])?;
    }
    if let Some(o) = &p.owner {
        let o = if o.trim().is_empty() { "me" } else { o.trim() };
        conn.execute("UPDATE todos SET owner=?2 WHERE id=?1", params![id, o])?;
    }
    if let Some(d) = &p.due {
        if !d.is_empty() && !valid_day(d) {
            return Err(Error::Invalid(format!("{d:?} isn't a date (YYYY-MM-DD)")));
        }
        conn.execute(
            "UPDATE todos SET due=NULLIF(?2,'') WHERE id=?1",
            params![id, d],
        )?;
    }
    if let Some(pid) = &p.project_id {
        conn.execute(
            "UPDATE todos SET project_id=?2 WHERE id=?1",
            params![id, pid],
        )?;
    }
    if let Some(j) = &p.jira {
        conn.execute(
            "UPDATE todos SET jira=NULLIF(?2,'') WHERE id=?1",
            params![id, j.trim().to_uppercase()],
        )?;
    }
    if let Some(n) = &p.notes {
        conn.execute(
            "UPDATE todos SET notes=NULLIF(?2,'') WHERE id=?1",
            params![id, redact(n).text],
        )?;
    }
    conn.execute(
        "UPDATE todos SET updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    get(conn, id)
}

/// `open`, `waiting`, `done`, `dropped`. Done sets `done_at`; anything else clears it; reopening also clears a snooze.
pub fn set_status(conn: &Connection, id: i64, status: &str, now: i64) -> Result<Todo, Error> {
    if !["open", "waiting", "done", "dropped", "suggested"].contains(&status) {
        return Err(Error::Invalid(format!("{status:?} isn't a status")));
    }
    get(conn, id)?;
    conn.execute(
        "UPDATE todos SET status=?2, updated_at=?3, done_at=CASE WHEN ?2='done' THEN ?3 ELSE NULL END,
                snoozed_until=CASE WHEN ?2='open' THEN NULL ELSE snoozed_until END WHERE id=?1",
        params![id, status, now],
    )?;
    if matches!(status, "done" | "dropped") {
        // A finished todo can't keep a timer running (D22).
        let _ = crate::worklog::stop_for_todo(conn, id, now);
    }
    get(conn, id)
}

/// Pushes a todo's due date to `until` (a day) and hides it from "today" views until then.
pub fn snooze_to(
    conn: &Connection,
    id: i64,
    until: NaiveDate,
    clock: &DayClock,
    now: i64,
) -> Result<Todo, Error> {
    get(conn, id)?;
    conn.execute(
        "UPDATE todos SET due=?2, snoozed_until=?3, updated_at=?4 WHERE id=?1",
        params![
            id,
            until.format("%Y-%m-%d").to_string(),
            clock.bounds(until).0,
            now
        ],
    )?;
    get(conn, id)
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// `open`, `waiting`, `done`, `suggested`, `all` (everything but dropped and duplicates), or empty = open + waiting.
    pub status: Option<String>,
    pub project_id: Option<i64>,
    /// Matches the text, the Jira alias, the owner or the project.
    pub text: Option<String>,
    pub limit: Option<i64>,
}

/// Todos for a list. Duplicates (`dedupe_of`) are never rows of their own.
pub fn list(conn: &Connection, f: &Filter) -> Result<Vec<Todo>, Error> {
    let status = f.status.as_deref().unwrap_or("");
    let status_sql = match status {
        "" | "active" => "t.status IN ('open','waiting')",
        "all" => "t.status IN ('open','waiting','done','suggested')",
        "open" => "t.status = 'open'",
        "waiting" => "t.status = 'waiting'",
        "done" => "t.status = 'done'",
        "suggested" => "t.status = 'suggested'",
        other => return Err(Error::Invalid(format!("{other:?} isn't a status filter"))),
    };
    let like = f.text.as_deref().filter(|t| !t.trim().is_empty()).map(|t| {
        format!(
            "%{}%",
            t.trim()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )
    });
    let sql = format!(
        "SELECT {COLS} FROM todos t LEFT JOIN projects p ON p.id = t.project_id
         WHERE {status_sql} AND t.dedupe_of IS NULL AND COALESCE(p.excluded, 0) = 0
           AND (?1 IS NULL OR t.project_id = ?1)
           AND (?2 IS NULL OR t.text LIKE ?2 ESCAPE '\\' OR COALESCE(t.jira,'') LIKE ?2 ESCAPE '\\'
                OR COALESCE(t.owner,'') LIKE ?2 ESCAPE '\\' OR COALESCE(p.name,'') LIKE ?2 ESCAPE '\\')
         ORDER BY CASE WHEN t.status='done' THEN 1 ELSE 0 END, COALESCE(t.due, '9999-12-31'), t.created_at DESC, t.id DESC
         LIMIT ?3"
    );
    let mut s = conn.prepare(&sql)?;
    let rows = s
        .query_map(params![f.project_id, like, f.limit.unwrap_or(500)], row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Where a due date puts a todo, for Katniss's groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Overdue,
    Today,
    ThisWeek,
    Later,
    NoDate,
}

impl Bucket {
    pub fn label(self) -> &'static str {
        match self {
            Self::Overdue => "Overdue",
            Self::Today => "Today",
            Self::ThisWeek => "This week",
            Self::Later => "Later",
            Self::NoDate => "No date",
        }
    }
}

pub fn bucket(due: Option<&str>, today: NaiveDate) -> Bucket {
    let Some(d) = due.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else {
        return Bucket::NoDate;
    };
    if d < today {
        Bucket::Overdue
    } else if d == today {
        Bucket::Today
    } else if d <= today + Duration::days(6 - i64::from(today.weekday().num_days_from_monday())) {
        Bucket::ThisWeek
    } else {
        Bucket::Later
    }
}

/// The sources of the duplicates of `id`, as words: "Weekly sync, session Fix retries".
pub fn also_mentioned_in(conn: &Connection, id: i64) -> Result<Vec<String>, Error> {
    let mut s = conn.prepare(
        "SELECT COALESCE(source_label, source_kind, 'somewhere') FROM todos WHERE dedupe_of = ?1 ORDER BY id",
    )?;
    let rows = s
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Follow-ups that are the summariser's own caveats ("not captured here", "no recorded output"), not things to do.
fn is_a_note_not_a_task(f: &str) -> bool {
    let l = f.to_lowercase();
    [
        "not captured",
        "no recorded",
        "not recorded",
        "wasn't recorded",
        "was cut off",
        "report was cut",
        "beyond the opening",
        "cannot be determined",
        "can't be determined",
        "no output was",
    ]
    .iter()
    .any(|m| l.contains(m))
}

/// How many todos each Katniss chip holds: `(open, waiting, done, suggested)`; duplicates are not counted, and
/// `done` only counts the last 30 days (older ones are history, not a list).
pub fn counts(conn: &Connection, now: i64) -> Result<(i64, i64, i64, i64), Error> {
    let n = |status: &str, since: i64| -> Result<i64, Error> {
        Ok(conn.query_row(
            "SELECT count(*) FROM todos t LEFT JOIN projects p ON p.id = t.project_id
             WHERE t.status = ?1 AND t.dedupe_of IS NULL AND COALESCE(p.excluded, 0) = 0
               AND COALESCE(t.done_at, t.updated_at, 0) >= ?2",
            params![status, since],
            |r| r.get(0),
        )?)
    };
    Ok((
        n("open", 0)?,
        n("waiting", 0)?,
        n("done", now - 30 * 86_400)?,
        n("suggested", 0)?,
    ))
}

/// What one line of quick-add words means (Katniss's `+ call the accountant fri #ledger @ronan AD-77`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quick {
    pub text: String,
    pub due: Option<NaiveDate>,
    pub project_id: Option<i64>,
    pub project: Option<String>,
    pub owner: Option<String>,
    pub jira: Option<String>,
}

/// `#project` (its name or a unique start of it), `@person` (someone else's todo, so it is waiting on them),
/// a trailing date word, and a Jira key left in the text. A `#word` that names no single project stays in the text.
pub fn parse_quick(line: &str, projects: &[(i64, String)], today: NaiveDate) -> Quick {
    let mut q = Quick::default();
    let mut words: Vec<&str> = Vec::new();
    // A `#word` that names no single project stays in the text, but behind the date, so it can't hide it.
    let mut left_over: Vec<&str> = Vec::new();
    for w in line.split_whitespace() {
        if let Some(name) = w.strip_prefix('#').filter(|n| n.chars().count() >= 2) {
            let name = name.to_lowercase();
            let exact: Vec<&(i64, String)> = projects
                .iter()
                .filter(|p| p.1.to_lowercase() == name)
                .collect();
            let starts: Vec<&(i64, String)> = projects
                .iter()
                .filter(|p| p.1.to_lowercase().starts_with(&name))
                .collect();
            let pick = if exact.len() == 1 {
                Some(exact[0])
            } else if starts.len() == 1 {
                Some(starts[0])
            } else {
                None
            };
            if let (Some(p), None) = (pick, q.project_id) {
                q.project_id = Some(p.0);
                q.project = Some(p.1.clone());
                continue;
            }
            left_over.push(w);
            continue;
        } else if let Some(who) = w
            .strip_prefix('@')
            .filter(|n| n.chars().count() >= 2 && q.owner.is_none())
        {
            let mut c = who.chars();
            let first = c
                .next()
                .map(|f| f.to_uppercase().collect::<String>())
                .unwrap_or_default();
            q.owner = Some(first + c.as_str());
            continue;
        }
        words.push(w);
    }
    // A ticket key at the end ("… fri AD-77") must not hide the date before it: take it out, read the date,
    // put it back.
    let tail = words
        .last()
        .filter(|w| words.len() > 1 && !jira_keys(w).is_empty())
        .map(|w| (*w).to_string());
    if tail.is_some() {
        words.pop();
    }
    let (mut text, due) = crate::dates::split_trailing(&words.join(" "), today);
    for w in left_over {
        text = format!("{text} {w}");
    }
    if let Some(t) = tail {
        text = format!("{text} {t}");
    }
    q.jira = jira_keys(&text).into_iter().next();
    q.text = text;
    q.due = due;
    q
}

/// Offers each recent session's follow-ups as `suggested` todos (the human says yes or no in Katniss). Only
/// sessions of the last `days` days, newest first, at most `max_sessions` of them and three follow-ups each;
/// excluded projects are skipped. Safe to run again: a follow-up already offered, accepted or dismissed
/// is found by its source id and left alone.
pub fn suggest_from_sessions(
    conn: &Connection,
    now: i64,
    days: i64,
    max_sessions: i64,
) -> Result<usize, Error> {
    let mut s = conn.prepare(
        "SELECT s.id, s.project_id, COALESCE(json_extract(s.summary,'$.title'), s.title, 'a session'), s.summary,
                COALESCE(s.last_at, s.started_at, 0)
         FROM sessions s LEFT JOIN projects p ON p.id = s.project_id
         WHERE s.summary IS NOT NULL AND COALESCE(p.excluded, 0) = 0 AND COALESCE(s.last_at, s.started_at, 0) >= ?1
           AND json_array_length(json_extract(s.summary, '$.follow_ups')) > 0
         ORDER BY COALESCE(s.last_at, s.started_at, 0) DESC LIMIT ?2",
    )?;
    let rows = s
        .query_map(params![now - days * 86_400, max_sessions], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut added = 0;
    for (sid, project, title, summary, ts) in rows {
        let v: Value = serde_json::from_str(&summary).unwrap_or(Value::Null);
        for (i, f) in v["follow_ups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .enumerate()
            .filter(|(_, f)| f.trim().chars().count() >= 15 && !is_a_note_not_a_task(f))
            .take(3)
        {
            let r = add(
                conn,
                &NewTodo {
                    text: f.to_string(),
                    project_id: project,
                    source_kind: Some("session".into()),
                    source_id: Some(format!("{sid}#{i}")),
                    source_ms: Some(ts),
                    source_label: Some(format!("from the session “{title}”")),
                    status: Some("suggested".into()),
                    ..NewTodo::default()
                },
                now,
            )?;
            added += usize::from(r.created);
        }
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = crate::db::open_in_memory().unwrap();
        c.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
        c
    }

    fn new(text: &str) -> NewTodo {
        NewTodo {
            text: text.into(),
            ..NewTodo::default()
        }
    }

    #[test]
    fn the_same_todo_said_differently_is_the_same_todo() {
        assert!(similar(
            "Send the invoice to Ronan!",
            "send invoice to ronan"
        ));
        assert!(similar(
            "Confirm the midnight daily schedule is on",
            "confirm midnight daily schedule is on today"
        ));
        assert!(!similar("Send invoice to Ronan", "Send invoice to Mara"));
        assert!(
            !similar("fix bug", "fix bug now"),
            "two-word texts only match when equal"
        );
    }

    #[test]
    fn jira_keys_are_found_as_aliases_and_look_alikes_are_not() {
        assert_eq!(
            jira_keys("fix ad-2404 and AD-1854, again AD-2404"),
            vec!["AD-2404", "AD-1854"]
        );
        assert!(jira_keys("use utf-8 and phase-11 and sha-256 then step-3").is_empty());
    }

    #[test]
    fn a_manual_todo_takes_its_jira_key_as_an_alias_and_keeps_its_own_words_and_id() {
        let c = db();
        let a = add(&c, &new("Fix split income net (AD-2404)"), 10).unwrap();
        let t = get(&c, a.id).unwrap();
        assert_eq!(
            (t.text.as_str(), t.jira.as_deref(), t.source_kind.as_deref()),
            (
                "Fix split income net (AD-2404)",
                Some("AD-2404"),
                Some("manual")
            )
        );
        // Searching by the ticket number finds it; the number is not what the todo is called.
        let f = Filter {
            text: Some("ad-2404".into()),
            ..Filter::default()
        };
        assert_eq!(list(&c, &f).unwrap().len(), 1);
        // An explicit alias overrides what the text says.
        let b = add(
            &c,
            &NewTodo {
                jira: Some("as-9".into()),
                ..new("Ship the export")
            },
            11,
        )
        .unwrap();
        assert_eq!(get(&c, b.id).unwrap().jira.as_deref(), Some("AS-9"));
    }

    #[test]
    fn a_manual_repeat_returns_the_open_todo_and_an_automatic_one_is_filed_under_it() {
        let c = db();
        let a = add(&c, &new("Send invoice to ronan"), 1).unwrap();
        let again = add(&c, &new("send the invoice to Ronan"), 2).unwrap();
        assert_eq!(
            (again.created, again.duplicate_of, again.id),
            (false, Some(a.id), a.id)
        );
        let auto = add(
            &c,
            &NewTodo {
                source_kind: Some("meeting".into()),
                source_id: Some("m1#3".into()),
                source_label: Some("Weekly sync".into()),
                ..new("Send the invoice to Ronan")
            },
            3,
        )
        .unwrap();
        assert!(auto.created);
        assert_eq!(auto.duplicate_of, Some(a.id));
        // One row in the list, which knows where else it was mentioned.
        let rows = list(&c, &Filter::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].also, 1);
        assert_eq!(also_mentioned_in(&c, a.id).unwrap(), vec!["Weekly sync"]);
        // The same source item again changes nothing.
        let same = add(
            &c,
            &NewTodo {
                source_kind: Some("meeting".into()),
                source_id: Some("m1#3".into()),
                ..new("whatever")
            },
            4,
        )
        .unwrap();
        assert!(!same.created);
    }

    #[test]
    fn status_changes_set_and_clear_done_and_snooze_moves_the_date() {
        let c = db();
        let a = add(
            &c,
            &NewTodo {
                due: Some("2026-11-23".into()),
                ..new("Write the report")
            },
            1,
        )
        .unwrap()
        .id;
        let t = set_status(&c, a, "done", 50).unwrap();
        assert_eq!((t.status.as_str(), t.done_at), ("done", Some(50)));
        assert!(list(&c, &Filter::default()).unwrap().is_empty());
        assert_eq!(
            list(
                &c,
                &Filter {
                    status: Some("done".into()),
                    ..Filter::default()
                }
            )
            .unwrap()
            .len(),
            1
        );
        let t = set_status(&c, a, "open", 60).unwrap();
        assert_eq!((t.status.as_str(), t.done_at), ("open", None));
        let clock = DayClock::new(
            chrono_tz::Asia::Kolkata,
            chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        );
        let t = snooze_to(
            &c,
            a,
            NaiveDate::from_ymd_opt(2026, 11, 24).unwrap(),
            &clock,
            70,
        )
        .unwrap();
        assert_eq!(t.due.as_deref(), Some("2026-11-24"));
        assert!(set_status(&c, a, "bogus", 1).is_err());
        assert!(matches!(
            set_status(&c, 999, "done", 1),
            Err(Error::NotFound(999))
        ));
    }

    #[test]
    fn edits_apply_field_by_field_and_a_bad_date_is_refused() {
        let c = db();
        let a = add(&c, &new("Old words"), 1).unwrap().id;
        let t = update(
            &c,
            a,
            &Patch {
                text: Some("New words AD-77".into()),
                owner: Some("Ronan".into()),
                due: Some("2026-12-01".into()),
                project_id: Some(Some(1)),
                jira: Some("ad-77".into()),
                ..Patch::default()
            },
            2,
        )
        .unwrap();
        assert_eq!(
            (
                t.text.as_str(),
                t.owner.as_str(),
                t.due.as_deref(),
                t.project.as_deref(),
                t.jira.as_deref()
            ),
            (
                "New words AD-77",
                "Ronan",
                Some("2026-12-01"),
                Some("ledger"),
                Some("AD-77")
            )
        );
        let t = update(
            &c,
            a,
            &Patch {
                due: Some(String::new()),
                ..Patch::default()
            },
            3,
        )
        .unwrap();
        assert_eq!(t.due, None);
        assert!(update(
            &c,
            a,
            &Patch {
                due: Some("friday".into()),
                ..Patch::default()
            },
            4
        )
        .is_err());
        assert!(add(&c, &new("   "), 5).is_err());
    }

    #[test]
    fn quick_add_reads_project_person_date_and_ticket_from_one_line() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        let projects = vec![
            (1, "ledger".to_string()),
            (2, "acme-platform".to_string()),
            (3, "acme-docs".to_string()),
        ];
        let q = parse_quick(
            "call the accountant about tax fri #ledger @ronan AD-77",
            &projects,
            today,
        );
        assert_eq!(q.text, "call the accountant about tax AD-77");
        assert_eq!(
            (q.due, q.project_id, q.owner.as_deref(), q.jira.as_deref()),
            (
                NaiveDate::from_ymd_opt(2026, 11, 27),
                Some(1),
                Some("Ronan"),
                Some("AD-77")
            )
        );
        // A start of a name that is unique names the project; an ambiguous one stays text.
        assert_eq!(parse_quick("x #led", &projects, today).project_id, Some(1));
        let amb = parse_quick("fix #acm now", &projects, today);
        assert_eq!((amb.project_id, amb.text.as_str()), (None, "fix now #acm"));
        // An unclear #word does not hide the date before it.
        let hidden = parse_quick("call tax fri #acm AD-77", &projects, today);
        assert_eq!(
            (hidden.due, hidden.text.as_str()),
            (NaiveDate::from_ymd_opt(2026, 11, 27), "call tax #acm AD-77")
        );
        assert_eq!(
            parse_quick("fix #acme-d", &projects, today).project_id,
            Some(3)
        );
        // Nothing special: the words are the todo.
        let plain = parse_quick("think about pricing", &projects, today);
        assert_eq!(
            (
                plain.text.as_str(),
                plain.due,
                plain.project_id,
                plain.owner
            ),
            ("think about pricing", None, None, None)
        );
        // Only the first @person counts.
        assert_eq!(
            parse_quick("ask @mara and @ronan", &projects, today).text,
            "ask and @ronan"
        );
    }

    #[test]
    fn chip_counts_skip_duplicates_and_old_done_work() {
        let c = db();
        let a = add(&c, &new("One thing to do today"), 1).unwrap().id;
        add(&c, &new("Another entirely different thing"), 2).unwrap();
        let d = add(&c, &new("Finished long ago"), 3).unwrap().id;
        set_status(&c, d, "done", 100).unwrap();
        let e = add(&c, &new("Finished lately"), 4).unwrap().id;
        let now = 100 + 40 * 86_400;
        set_status(&c, e, "done", now - 86_400).unwrap();
        set_status(&c, a, "waiting", now).unwrap();
        assert_eq!(counts(&c, now).unwrap(), (1, 1, 1, 0));
    }

    #[test]
    fn secrets_never_reach_a_todo() {
        let c = db();
        let a = add(
            &c,
            &new("rotate sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789 today"),
            1,
        )
        .unwrap()
        .id;
        assert!(!get(&c, a).unwrap().text.contains("abcdefghijkl"));
    }

    #[test]
    fn due_dates_fall_in_groups() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap(); // Wednesday
        assert_eq!(bucket(Some("2026-11-24"), today), Bucket::Overdue);
        assert_eq!(bucket(Some("2026-11-25"), today), Bucket::Today);
        assert_eq!(bucket(Some("2026-11-29"), today), Bucket::ThisWeek);
        assert_eq!(bucket(Some("2026-11-30"), today), Bucket::Later);
        assert_eq!(bucket(None, today), Bucket::NoDate);
    }

    #[test]
    fn a_sessions_follow_ups_are_offered_once_and_a_dismissal_sticks() {
        let c = db();
        let summary = json!({"title": "Fix retries", "follow_ups": ["Confirm the midnight schedule is really on", "tiny", "Session content beyond the opening instruction is not captured here", "Decide how late rows are reconciled"]}).to_string();
        c.execute(
            "INSERT INTO sessions(id, tool, project_id, title, started_at, last_at, turns, settled, summary)
             VALUES('claude:s', 'claude', 1, 't', 100, 200, 3, 1, ?1)",
            [summary],
        )
        .unwrap();
        assert_eq!(suggest_from_sessions(&c, 300, 14, 40).unwrap(), 2);
        assert_eq!(suggest_from_sessions(&c, 301, 14, 40).unwrap(), 0);
        let sug = list(
            &c,
            &Filter {
                status: Some("suggested".into()),
                ..Filter::default()
            },
        )
        .unwrap();
        assert_eq!(sug.len(), 2);
        assert_eq!(
            sug[0].source_label.as_deref(),
            Some("from the session “Fix retries”")
        );
        // Suggestions are not on the open list until accepted.
        assert!(list(&c, &Filter::default()).unwrap().is_empty());
        conn_drop(&c, sug[0].id);
        assert_eq!(
            suggest_from_sessions(&c, 302, 14, 40).unwrap(),
            0,
            "a dismissed follow-up isn't offered again"
        );
        // Too old: not offered.
        assert_eq!(
            suggest_from_sessions(&c, 200 + 15 * 86_400, 14, 40).unwrap(),
            0
        );
    }

    fn conn_drop(c: &Connection, id: i64) {
        c.execute("UPDATE todos SET status='dropped' WHERE id=?1", [id])
            .unwrap();
    }
}
