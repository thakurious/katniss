//! Jira ↔ Katniss (A12.2). In: the issues assigned to me in an active sprint become todos by rule (no model) and every
//! field Jira holds on them is kept (`jira_issues`); an issue that leaves the sprint drops its todo (done if Jira says
//! done) and one that comes back reopens it; my worklogs become time entries (`source = 'jira'`). Out: worklogs of
//! finished entries, field edits, moves between statuses and comments are *proposed* as pending actions with the exact
//! text (`jira_edit`); [`send`] runs one only after the human's confirmation.

use std::collections::{BTreeMap, HashSet};

use chrono::{NaiveDate, TimeZone};
use katniss_core::day::DayClock;
use katniss_core::integrations::{self as integ, Confirmed, NewPending};
use katniss_core::redact::redact;
use katniss_core::todos::{self, NewTodo};
use katniss_core::worklog::short;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::http::Error;
use crate::jira::{self, Issue, Jira};

const INTEGRATION: &str = "jira";

pub struct Opts<'a> {
    pub jql: &'a str,
    /// Only issues in an active sprint (`sprint in openSprints()`), whatever the JQL says.
    pub active_sprint_only: bool,
    pub worklog_days: u32,
    pub write_back: bool,
    pub clock: &'a DayClock,
}

#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub issues: usize,
    pub todos_added: usize,
    pub left_queue: usize,
    pub dropped: usize,
    pub reopened: usize,
    pub worklogs_in: usize,
    pub proposed: usize,
}

fn db(e: rusqlite::Error) -> Error {
    Error::Other(e.to_string())
}

fn integ_err(e: integ::Error) -> Error {
    Error::Other(e.to_string())
}

/// One full pass. Nothing is read unless the caller got here because the human enabled Jira.
pub fn sync(conn: &Connection, jira: &Jira, o: &Opts<'_>, now: i64) -> Result<Report, Error> {
    let result = pass(conn, jira, o, now);
    match &result {
        Ok(_) => {
            integ::set_mark(conn, INTEGRATION, "sync", &now.to_string(), now).map_err(integ_err)?
        }
        Err(e) => {
            integ::set_error(conn, INTEGRATION, "sync", &e.to_string()).map_err(integ_err)?;
            if e.is_auth() {
                integ::warn(
                    conn,
                    "jira:auth",
                    "Jira refused the sign-in",
                    "Create a new API token and put it in ~/.config/jira-mcp/credentials.json. Katniss stops reading Jira until it works.",
                    now,
                )
                .map_err(integ_err)?;
            }
        }
    }
    result
}

fn pass(conn: &Connection, jira: &Jira, o: &Opts<'_>, now: i64) -> Result<Report, Error> {
    let mut rep = Report::default();
    let (me, _) = jira.myself()?;
    let jql = effective_jql(o);
    let issues = jira.search(&jql, 200)?;
    rep.issues = issues.len();
    let seen: HashSet<&str> = issues.iter().map(|i| i.key.as_str()).collect();

    let before: Vec<String> = {
        let mut s = conn
            .prepare("SELECT key FROM jira_issues WHERE in_queue=1")
            .map_err(db)?;
        let rows = s.query_map([], |r| r.get(0)).map_err(db)?;
        rows.collect::<Result<_, _>>().map_err(db)?
    };

    for i in &issues {
        let (todo_id, created) = ensure_todo(conn, i, now)?;
        rep.todos_added += usize::from(created);
        upsert_issue(conn, i, true, Some(todo_id), now)?;
        rep.reopened += usize::from(follow_status(conn, todo_id, i, now)?);
    }

    // Issues that left my sprint: look at each once more (Done? moved on?) and settle its todo, never deleting it:
    // done when Jira says done, dropped otherwise (it comes back if the issue does).
    let left: Vec<&String> = before
        .iter()
        .filter(|k| !seen.contains(k.as_str()))
        .collect();
    if !left.is_empty() {
        let keys = left
            .iter()
            .map(|k| format!("\"{k}\""))
            .collect::<Vec<_>>()
            .join(",");
        let found = jira.search(&format!("key in ({keys})"), left.len().max(1))?;
        for k in &left {
            let now_issue = found.iter().find(|i| &i.key == *k);
            match now_issue {
                Some(i) => upsert_issue(conn, i, false, None, now)?,
                None => {
                    conn.execute("UPDATE jira_issues SET in_queue=0 WHERE key=?1", [k])
                        .map_err(db)?;
                }
            }
            rep.left_queue += 1;
            if let Some((todo, _)) = open_todo_of(conn, k)? {
                let done = now_issue.is_some_and(|i| i.status_category == "done");
                todos::set_status(conn, todo, if done { "done" } else { "dropped" }, now)
                    .map_err(|e| Error::Other(e.to_string()))?;
                conn.execute("UPDATE jira_issues SET closed_by_sync=1 WHERE key=?1", [k])
                    .map_err(db)?;
                rep.dropped += 1;
            }
        }
    }

    rep.worklogs_in = read_worklogs(conn, jira, &me, o, now)?;
    if o.write_back {
        rep.proposed += propose_worklogs(conn, jira, o, now)?;
        rep.proposed += propose_transitions(conn, now)?;
    }
    Ok(rep)
}

fn mirror(conn: &Connection, id: i64, now: i64) -> Result<(), Error> {
    let a = integ::get(conn, id).map_err(integ_err)?;
    integ::mirror_to_inbox(conn, &a, now).map_err(integ_err)
}

fn open_todo_of(conn: &Connection, key: &str) -> Result<Option<(i64, String)>, Error> {
    conn.query_row(
        "SELECT id, text FROM todos WHERE source_kind='jira' AND source_id=?1 AND status IN ('open','waiting')",
        [key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(db)
}

/// The JQL that is actually run: the person's own, narrowed to active sprints when that is on.
pub fn effective_jql(o: &Opts<'_>) -> String {
    if o.active_sprint_only {
        format!("({}) AND sprint in openSprints()", o.jql.trim())
    } else {
        o.jql.trim().to_string()
    }
}

/// Keeps a todo in step with Jira's status: done when Jira is done, and reopened when Jira reopens an issue that the
/// sync (not the person) had closed or dropped. Returns whether it reopened.
fn follow_status(conn: &Connection, todo: i64, i: &Issue, now: i64) -> Result<bool, Error> {
    let (status, by_sync): (String, i64) = conn
        .query_row(
            "SELECT t.status, COALESCE(j.closed_by_sync, 0) FROM todos t LEFT JOIN jira_issues j ON j.key=?2 WHERE t.id=?1",
            params![todo, i.key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(db)?;
    let fe = |e: todos::Error| Error::Other(e.to_string());
    if i.status_category == "done" {
        if matches!(status.as_str(), "open" | "waiting") {
            todos::set_status(conn, todo, "done", now).map_err(fe)?;
            conn.execute(
                "UPDATE jira_issues SET closed_by_sync=1 WHERE key=?1",
                [&i.key],
            )
            .map_err(db)?;
        }
        return Ok(false);
    }
    if by_sync == 1 && matches!(status.as_str(), "done" | "dropped") {
        todos::set_status(conn, todo, "open", now).map_err(fe)?;
        conn.execute(
            "UPDATE jira_issues SET closed_by_sync=0 WHERE key=?1",
            [&i.key],
        )
        .map_err(db)?;
        return Ok(true);
    }
    Ok(false)
}

/// The todo for an issue, made once (`source_kind = jira`, `source_id = key`).
fn ensure_todo(conn: &Connection, i: &Issue, now: i64) -> Result<(i64, bool), Error> {
    let added = todos::add(
        conn,
        &NewTodo {
            text: format!("{} {}", i.key, i.summary),
            source_kind: Some("jira".into()),
            source_id: Some(i.key.clone()),
            source_label: Some(format!("Jira \u{b7} {}", i.status)),
            jira: Some(i.key.clone()),
            due: i.due.clone().filter(|d| d.len() == 10),
            notes: i.estimate_secs.map(|s| format!("Estimate {}", short(s))),
            ..NewTodo::default()
        },
        now,
    )
    .map_err(|e| Error::Other(e.to_string()))?;
    if !added.created {
        // A Jira todo mirrors the issue: its words, label and due date follow Jira.
        conn.execute(
            "UPDATE todos SET source_label=?2, text=?3, due=?4 WHERE id=?1",
            params![
                added.id,
                format!("Jira \u{b7} {}", i.status),
                redact(&format!("{} {}", i.key, i.summary))
                    .text
                    .chars()
                    .take(400)
                    .collect::<String>(),
                i.due.as_ref().filter(|d| d.len() == 10)
            ],
        )
        .map_err(db)?;
    }
    Ok((added.id, added.created))
}

pub(crate) fn upsert_issue(
    conn: &Connection,
    i: &Issue,
    in_queue: bool,
    todo: Option<i64>,
    now: i64,
) -> Result<(), Error> {
    let sp = i.sprint.as_ref();
    conn.execute(
        "INSERT INTO jira_issues(key, summary, status, status_category, issue_type, project, assignee_me, in_queue, due,
                                 estimate_secs, spent_secs, url, updated_ts, seen_at, todo_id, status_id, sprint_id,
                                 sprint_name, sprint_state, sprint_start, sprint_end, story_points, remaining_secs, labels,
                                 priority, description, assignee, reporter, parent_key, parent_summary, components, fix_versions)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32)
         ON CONFLICT(key) DO UPDATE SET summary=?2, status=?3, status_category=?4, issue_type=?5, project=?6,
           assignee_me=?7, in_queue=?8, due=?9, estimate_secs=?10, spent_secs=?11, url=?12, updated_ts=?13, seen_at=?14,
           todo_id=COALESCE(?15, todo_id), status_id=?16, sprint_id=?17, sprint_name=?18, sprint_state=?19, sprint_start=?20,
           sprint_end=?21, story_points=?22, remaining_secs=?23, labels=?24, priority=?25, description=?26, assignee=?27,
           reporter=?28, parent_key=?29, parent_summary=?30, components=?31, fix_versions=?32",
        params![
            i.key,
            redact(&i.summary).text,
            i.status,
            i.status_category,
            i.issue_type,
            i.project,
            i64::from(in_queue),
            i64::from(in_queue),
            i.due,
            i.estimate_secs,
            i.spent_secs,
            i.url,
            i.updated.as_deref().and_then(jira::parse_started),
            now,
            todo,
            i.status_id,
            sp.map(|s| s.id),
            sp.map(|s| s.name.clone()),
            sp.map(|s| s.state.clone()),
            sp.and_then(|s| s.start),
            sp.and_then(|s| s.end),
            i.story_points,
            i.remaining_secs,
            serde_json::to_string(&i.labels).unwrap_or_default(),
            i.priority,
            redact(&i.description).text,
            i.assignee,
            i.reporter,
            i.parent.as_ref().map(|p| p.0.clone()),
            i.parent.as_ref().map(|p| redact(&p.1).text),
            serde_json::to_string(&i.components).unwrap_or_default(),
            serde_json::to_string(&i.fix_versions).unwrap_or_default(),
        ],
    )
    .map_err(db)?;
    Ok(())
}

// ---- worklogs in ------------------------------------------------------------------------------------------

fn read_worklogs(
    conn: &Connection,
    jira: &Jira,
    me: &str,
    o: &Opts<'_>,
    now: i64,
) -> Result<usize, Error> {
    let jql = format!(
        "worklogAuthor = currentUser() AND worklogDate >= -{}d",
        o.worklog_days
    );
    let since = now - i64::from(o.worklog_days) * 86_400;
    let mut added = 0;
    for issue in jira.search(&jql, 100)? {
        let (todo_id, _) = match todo_for_issue(conn, &issue)? {
            Some(t) => t,
            None => continue,
        };
        for w in jira.worklogs(&issue.key, me)? {
            let Some(ts) = jira::parse_started(&w.started) else {
                continue;
            };
            if !w.mine || ts < since || w.seconds < 60 {
                continue;
            }
            // The same worklog is the same row, whoever wrote it first: Katniss's own sent entries carry the id too.
            let known: Option<i64> = conn
                .query_row(
                    "SELECT id FROM time_entries WHERE external_id=?1",
                    [&w.id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db)?;
            if known.is_some() {
                continue;
            }
            conn.execute(
                "INSERT INTO time_entries(todo_id, day, started_at, ended_at, seconds, note, source, external_id, created_at, updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6,'jira',?7,?8,?8)",
                params![
                    todo_id,
                    o.clock.day_key(ts),
                    ts,
                    ts + w.seconds,
                    w.seconds,
                    Some(redact(&w.comment).text).filter(|t| !t.is_empty()),
                    w.id,
                    now
                ],
            )
            .map_err(db)?;
            added += 1;
        }
    }
    Ok(added)
}

/// The todo a worklog belongs to: the issue's existing todo. A worklog on an issue that was never assigned to me makes no
/// todo (only assigned issues become todos), so its time stays in Jira.
fn todo_for_issue(conn: &Connection, i: &Issue) -> Result<Option<(i64, bool)>, Error> {
    Ok(conn
        .query_row(
            "SELECT id FROM todos WHERE jira=?1 AND dedupe_of IS NULL ORDER BY (source_kind='jira') DESC, id LIMIT 1",
            [&i.key],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(db)?
        .map(|id| (id, false)))
}

// ---- proposals out ----------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Item {
    entry: i64,
    key: String,
    seconds: i64,
    started: i64,
    note: String,
    text: String,
}

fn local_nine(day: &str, tz: chrono_tz::Tz) -> i64 {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(9, 0, 0))
        .and_then(|d| tz.from_local_datetime(&d).single())
        .map_or(0, |d| d.timestamp())
}

/// Per day, the finished entries not yet in Jira as one pending worklog action, capped by the daily limit.
fn propose_worklogs(
    conn: &Connection,
    jira: &Jira,
    o: &Opts<'_>,
    now: i64,
) -> Result<usize, Error> {
    let today = o.clock.day_key(now);
    let mut by_day: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    {
        let mut s = conn
            .prepare(
                "SELECT e.id, t.jira, e.seconds, e.started_at, COALESCE(e.note,''), t.text, e.day
                 FROM time_entries e JOIN todos t ON t.id=e.todo_id
                 WHERE e.source IN ('timer','manual') AND e.external_id IS NULL AND t.jira IS NOT NULL
                   AND e.seconds >= 60 AND (e.ended_at IS NOT NULL OR e.source='manual') AND e.day <= ?1
                 ORDER BY e.day, e.started_at, e.id",
            )
            .map_err(db)?;
        let rows = s
            .query_map([&today], |r| {
                Ok((
                    r.get::<_, String>(6)?,
                    Item {
                        entry: r.get(0)?,
                        key: r.get(1)?,
                        seconds: r.get(2)?,
                        started: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                        note: r.get(4)?,
                        text: r.get(5)?,
                    },
                ))
            })
            .map_err(db)?;
        for r in rows {
            let (day, item) = r.map_err(db)?;
            by_day.entry(day).or_default().push(item);
        }
    }
    let tz = o.clock.tz;
    let mut made = 0;
    for (day, mut items) in by_day {
        // Entries typed by hand have no start: place them one after another from nine in the morning.
        let mut cursor = local_nine(&day, tz);
        for it in &mut items {
            if it.started == 0 {
                it.started = cursor;
            }
            cursor = it.started + it.seconds;
        }
        let sent: i64 = conn
            .query_row(
                "SELECT COALESCE(sum(seconds),0) FROM time_entries WHERE day=?1 AND external_id IS NOT NULL",
                [&day],
                |r| r.get(0),
            )
            .map_err(db)?;
        let mut capped = 0;
        if let Some(limit) = jira.daily_limit_secs {
            let mut room = (limit - sent).max(0);
            let mut kept = Vec::new();
            for mut it in items {
                if it.seconds <= room {
                    room -= it.seconds;
                    kept.push(it);
                } else {
                    capped += it.seconds - room;
                    if room >= 60 {
                        it.seconds = room;
                        room = 0;
                        kept.push(it);
                    }
                }
            }
            items = kept;
        }
        if items.is_empty() {
            continue;
        }
        let digest = {
            let mut h = Sha256::new();
            for it in &items {
                h.update(format!("{}:{};", it.entry, it.seconds));
            }
            h.finalize()
                .iter()
                .take(6)
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let dedupe = format!("jira-wl:{day}:{digest}");
        // A changed day replaces the older proposal that was never sent.
        conn.execute(
            "UPDATE pending_actions SET state='discarded', resolved_at=?3 WHERE integration='jira' AND kind='worklog'
             AND state='pending' AND dedupe LIKE ?1 AND dedupe <> ?2",
            params![format!("jira-wl:{day}:%"), dedupe, now],
        )
        .map_err(db)?;
        let total: i64 = items.iter().map(|i| i.seconds).sum();
        let mut preview = format!("**Log {} to Jira for {day}**\n\n", short(total));
        for it in &items {
            preview.push_str(&format!("- **{}** {}", it.key, short(it.seconds)));
            if !it.note.is_empty() {
                preview.push_str(&format!(" \u{2014} {}", redact(&it.note).text));
            }
            preview.push('\n');
        }
        if capped > 0 {
            preview.push_str(&format!(
                "\n{} is left out: your daily limit is {}.\n",
                short(capped),
                short(jira.daily_limit_secs.unwrap_or(0))
            ));
        }
        let payload = json!({"day": day, "items": items.iter().map(|it| json!({
            "entry": it.entry, "key": it.key, "seconds": it.seconds,
            "started": jira::started_at(it.started, tz), "comment": redact(&it.note).text, "todo": it.text,
        })).collect::<Vec<_>>()});
        let (id, fresh) = integ::propose(
            conn,
            &NewPending {
                integration: INTEGRATION,
                kind: "worklog",
                title: &format!("Log {} to Jira for {day}", short(total)),
                preview: &preview,
                payload,
                created_by: "katniss",
                todo_id: None,
                dedupe: Some(&dedupe),
            },
            now,
        )
        .map_err(integ_err)?;
        if fresh {
            made += 1;
            mirror(conn, id, now)?;
        }
    }
    Ok(made)
}

/// Seconds in a Jira duration as said (`1h 1m`, `45m`, `2d`; a day is 8 hours, a week 5 days).
fn duration_secs(s: &str) -> Option<i64> {
    let mut total = 0i64;
    let mut any = false;
    for tok in s.split_whitespace() {
        let (n, unit) = tok.split_at(tok.find(|c: char| c.is_ascii_alphabetic())?);
        let n: f64 = n.parse().ok()?;
        let per = match unit {
            "w" => 5 * 8 * 3600,
            "d" => 8 * 3600,
            "h" => 3600,
            "m" => 60,
            "s" => 1,
            _ => return None,
        };
        total += (n * per as f64).round() as i64;
        any = true;
    }
    any.then_some(total)
}

/// A worklog sent to Jira directly (her `jira_add_worklog`, confirmed by the person) stands for the local time entries
/// it covers: the entries of todos linked to that issue, on that day, of about the same length, take its id, and a
/// waiting sync proposal holding any of them is dropped, so the same time is never sent twice (2026-11-30: her own
/// worklog and the sync's proposal for her time entry waited side by side). Returns the entries linked.
pub fn claim_entries(
    conn: &Connection,
    args: &Value,
    result: &Value,
    now: i64,
) -> Result<Vec<i64>, Error> {
    let key = args["issue_key"].as_str().or_else(|| args["key"].as_str());
    let started = args["started"].as_str();
    let secs = args["time_spent"]
        .as_str()
        .and_then(duration_secs)
        .or_else(|| args["time_spent_seconds"].as_i64());
    let (Some(key), Some(started), Some(secs)) = (key, started, secs) else {
        return Ok(Vec::new());
    };
    let day = started.get(..10).unwrap_or("");
    // The worklog's own id: the import of Jira's worklogs then knows this entry as that worklog (never a second one).
    let Some(id) = result["id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| result["id"].as_i64().map(|n| n.to_string()))
    else {
        return Ok(Vec::new());
    };
    let entries: Vec<i64> = {
        let mut st = conn
            .prepare(
                "SELECT e.id FROM time_entries e JOIN todos t ON t.id = e.todo_id
                 WHERE t.jira = ?1 AND e.day = ?2 AND e.external_id IS NULL AND abs(e.seconds - ?3) <= 120",
            )
            .map_err(db)?;
        let rows = st
            .query_map(params![key, day, secs], |r| r.get(0))
            .map_err(db)?;
        rows.collect::<Result<_, _>>().map_err(db)?
    };
    for e in &entries {
        conn.execute(
            "UPDATE time_entries SET external_id = ?2 WHERE id = ?1",
            params![e, id],
        )
        .map_err(db)?;
    }
    if !entries.is_empty() {
        let waiting: Vec<(i64, String)> = {
            let mut st = conn
                .prepare("SELECT id, payload FROM pending_actions WHERE integration = 'jira' AND kind = 'worklog' AND state = 'pending'")
                .map_err(db)?;
            let rows = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(db)?;
            rows.collect::<Result<_, _>>().map_err(db)?
        };
        for (pid, payload) in waiting {
            let holds = serde_json::from_str::<Value>(&payload)
                .ok()
                .and_then(|v| v["items"].as_array().cloned())
                .is_some_and(|items| {
                    items
                        .iter()
                        .any(|i| i["entry"].as_i64().is_some_and(|e| entries.contains(&e)))
                });
            if holds {
                conn.execute(
                    "UPDATE pending_actions SET state = 'discarded', resolved_at = ?2 WHERE id = ?1",
                    params![pid, now],
                )
                .map_err(db)?;
                conn.execute(
                    "UPDATE inbox SET state = 'dismissed', resolved_at = ?2 WHERE key = ?1",
                    params![format!("action:{pid}"), now],
                )
                .map_err(db)?;
            }
        }
    }
    Ok(entries)
}

/// Seconds of a day's work already in Jira (for the daily limit).
pub fn sent_on(conn: &Connection, day: &str) -> Result<i64, Error> {
    conn.query_row(
        "SELECT COALESCE(sum(seconds),0) FROM time_entries WHERE day=?1 AND external_id IS NOT NULL",
        [day],
        |r| r.get(0),
    )
    .map_err(db)
}

/// One time entry as its own pending worklog: Change with AI logs time on a Jira-linked todo and sends it with the
/// person's ↵. Refused when the entry is in Jira already, its todo has no Jira key, or the day would pass
/// `daily_limit_secs`. A later sync pass never sends the entry twice: sending sets its `external_id`.
pub fn propose_entry_worklog(
    conn: &Connection,
    daily_limit_secs: Option<i64>,
    tz: chrono_tz::Tz,
    entry: i64,
    created_by: &str,
    now: i64,
) -> Result<i64, Error> {
    let (key, seconds, started, note, text, day, sent): (Option<String>, i64, Option<i64>, String, String, String, Option<String>) = conn
        .query_row(
            "SELECT t.jira, e.seconds, e.started_at, COALESCE(e.note,''), t.text, e.day, e.external_id
             FROM time_entries e JOIN todos t ON t.id=e.todo_id WHERE e.id=?1",
            [entry],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )
        .optional()
        .map_err(db)?
        .ok_or_else(|| Error::Other(format!("no time entry {entry}")))?;
    let key = key.ok_or_else(|| Error::Other("this todo has no Jira issue".into()))?;
    if sent.is_some() {
        return Err(Error::Other("this time is in Jira already".into()));
    }
    if let Some(limit) = daily_limit_secs {
        let room = limit - sent_on(conn, &day)?;
        if seconds > room {
            return Err(Error::Other(format!(
                "{} would pass your daily Jira limit of {} ({} is sent for {day})",
                short(seconds),
                short(limit),
                short(limit - room)
            )));
        }
    }
    let started = started
        .filter(|s| *s > 0)
        .unwrap_or_else(|| local_nine(&day, tz));
    let comment = redact(&note).text;
    let mut preview = format!(
        "**Log {} to Jira for {day}**\n\n- **{key}** {}",
        short(seconds),
        short(seconds)
    );
    if !comment.is_empty() {
        preview.push_str(&format!(" \u{2014} {comment}"));
    }
    preview.push('\n');
    let payload = json!({"day": day, "items": [{"entry": entry, "key": key, "seconds": seconds,
        "started": jira::started_at(started, tz), "comment": comment, "todo": text}]});
    let (id, _) = integ::propose(
        conn,
        &NewPending {
            integration: INTEGRATION,
            kind: "worklog",
            title: &format!("Log {} to Jira for {day}", short(seconds)),
            preview: &preview,
            payload,
            created_by,
            todo_id: todo_of_key(conn, &key)?,
            dedupe: Some(&format!("jira-wl-entry:{entry}")),
        },
        now,
    )
    .map_err(integ_err)?;
    mirror(conn, id, now)?;
    Ok(id)
}

fn todo_of_key(conn: &Connection, key: &str) -> Result<Option<i64>, Error> {
    conn.query_row("SELECT todo_id FROM jira_issues WHERE key=?1", [key], |r| {
        r.get(0)
    })
    .optional()
    .map(Option::flatten)
    .map_err(db)
}

/// A todo marked done whose issue is still open in Jira proposes the move to Done.
pub fn propose_transitions(conn: &Connection, now: i64) -> Result<usize, Error> {
    let rows: Vec<(i64, String, String, i64)> = {
        let mut s = conn
            .prepare(
                "SELECT t.id, t.jira, t.text, COALESCE(t.done_at,0) FROM todos t JOIN jira_issues j ON j.key=t.jira
                 WHERE t.source_kind='jira' AND t.status='done' AND j.status_category <> 'done'",
            )
            .map_err(db)?;
        let r = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(db)?;
        r.collect::<Result<_, _>>().map_err(db)?
    };
    let mut made = 0;
    for (todo, key, text, done_at) in rows {
        let (id, fresh) = integ::propose(
            conn,
            &NewPending {
                integration: INTEGRATION,
                kind: "transition",
                title: &format!("Move {key} to Done in Jira"),
                preview: &format!("**Move {key} to Done**\n\nYou finished \"{text}\". Katniss will use Jira's own transition to a Done status."),
                payload: json!({"key": key, "to_category": "done"}),
                created_by: "katniss",
                todo_id: Some(todo),
                dedupe: Some(&format!("jira-done:{key}:{done_at}")),
            },
            now,
        )
        .map_err(integ_err)?;
        if fresh {
            made += 1;
            mirror(conn, id, now)?;
        }
    }
    Ok(made)
}

/// A comment someone (the human in Katniss, or an agent through Katniss's MCP) wants on an issue: a preview, not a post.
pub fn propose_comment(
    conn: &Connection,
    key: &str,
    text: &str,
    created_by: &str,
    now: i64,
) -> Result<i64, Error> {
    let key = key.trim().to_uppercase();
    if text.trim().is_empty() || !katniss_core::todos::jira_keys(&key).contains(&key) {
        return Err(Error::Other(
            "a comment needs an issue key and some text".into(),
        ));
    }
    let text = redact(text).text;
    let (id, _) = integ::propose(
        conn,
        &NewPending {
            integration: INTEGRATION,
            kind: "comment",
            title: &format!("Comment on {key}"),
            preview: &format!("**Comment on {key}**\n\n{text}"),
            payload: json!({"key": key, "text": text}),
            created_by,
            todo_id: None,
            dedupe: None,
        },
        now,
    )
    .map_err(integ_err)?;
    mirror(conn, id, now)?;
    Ok(id)
}

// ---- sending (only a confirmed action gets here) --------------------------------------------------------------

/// Does what the confirmed action says and returns the result for `integrations::finish`. `Err` leaves the action
/// pending with the reason, so ↵ can be pressed again (entries already in Jira are skipped the second time).
pub fn send(conn: &Connection, jira: &Jira, c: &Confirmed, now: i64) -> Result<Value, String> {
    let a = &c.action;
    match a.kind.as_str() {
        "worklog" => {
            let mut sent = Vec::new();
            for it in a.payload["items"].as_array().cloned().unwrap_or_default() {
                let entry = it["entry"].as_i64().unwrap_or(0);
                let already: Option<String> = conn
                    .query_row(
                        "SELECT external_id FROM time_entries WHERE id=?1",
                        [entry],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?
                    .flatten();
                if already.is_some() {
                    continue;
                }
                let id = jira
                    .add_worklog(
                        c,
                        it["key"].as_str().unwrap_or_default(),
                        it["seconds"].as_i64().unwrap_or(0),
                        it["started"].as_str().unwrap_or_default(),
                        it["comment"].as_str().unwrap_or_default(),
                    )
                    .map_err(|e| {
                        format!("{e} (worklogs sent before this are kept: {})", sent.len())
                    })?;
                conn.execute(
                    "UPDATE time_entries SET external_id=?2, updated_at=?3 WHERE id=?1",
                    params![entry, id, now],
                )
                .map_err(|e| e.to_string())?;
                sent.push(id);
            }
            Ok(json!({"worklogs": sent}))
        }
        "transition" => crate::jira_edit::send_transition(conn, jira, c, now),
        "jira_update" => crate::jira_edit::send_update(conn, jira, c, now),
        "comment" => {
            let id = jira
                .comment(
                    c,
                    a.payload["key"].as_str().unwrap_or_default(),
                    a.payload["text"].as_str().unwrap_or_default(),
                )
                .map_err(|e| e.to_string())?;
            Ok(json!({"comment": id}))
        }
        "close_todo" => {
            let todo = a.payload["todo"].as_i64().ok_or("no todo")?;
            todos::set_status(conn, todo, "done", now).map_err(|e| e.to_string())?;
            Ok(json!({"todo": todo}))
        }
        other => Err(format!("Jira doesn't know the action {other:?}")),
    }
}

#[cfg(test)]
mod claim_tests {
    use super::*;

    #[test]
    fn a_worklog_sent_directly_stands_for_her_time_entry_and_its_sync_proposal_goes() {
        let c = katniss_core::db::open_in_memory().unwrap();
        c.execute_batch(
            "INSERT INTO todos(id, text, owner, status, source_kind, source_id, jira, created_at, updated_at)
               VALUES(1, 'Meetings and Discussions', 'me', 'open', 'jira', 'AD-2556', 'AD-2556', 0, 0);
             INSERT INTO time_entries(id, todo_id, day, started_at, ended_at, seconds, note, source, created_at, updated_at)
               VALUES(7, 1, '2026-11-30', 1796016720, 1796020380, 3660, 'call', 'manual', 0, 0);
             INSERT INTO time_entries(id, todo_id, day, started_at, ended_at, seconds, note, source, created_at, updated_at)
               VALUES(8, 1, '2026-11-29', 1795930320, 1795933980, 3660, 'yesterday', 'manual', 0, 0);",
        )
        .unwrap();
        let (pid, _) = integ::propose(
            &c,
            &NewPending {
                integration: "jira",
                kind: "worklog",
                title: "Log 1 h 1 m to Jira for 2026-11-30",
                preview: "p",
                payload: json!({"day": "2026-11-30", "items": [{"entry": 7, "key": "AD-2556", "seconds": 3660}]}),
                created_by: "katniss",
                todo_id: None,
                dedupe: Some("jira-wl:2026-11-30:x"),
            },
            10,
        )
        .unwrap();
        let args = json!({"issue_key": "AD-2556", "time_spent": "1h 1m", "started": "2026-11-30T11:02:00.000+0530"});
        let linked = claim_entries(&c, &args, &json!({"id": "23689"}), 20).unwrap();
        assert_eq!(
            linked,
            vec![7],
            "only that day's entry of about that length"
        );
        let ext: Option<String> = c
            .query_row(
                "SELECT external_id FROM time_entries WHERE id = 7",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            ext.as_deref(),
            Some("23689"),
            "known by the worklog's own id"
        );
        assert_eq!(
            integ::get(&c, pid).unwrap().state,
            "discarded",
            "the sync's proposal for it is dropped"
        );
        // Sent again (a retry): nothing left to link.
        assert!(claim_entries(&c, &args, &json!({"id": "23689"}), 30)
            .unwrap()
            .is_empty());
        assert_eq!(duration_secs("1h 1m"), Some(3660));
        assert_eq!(duration_secs("2d"), Some(57600));
        assert_eq!(duration_secs("soon"), None);
    }
}
