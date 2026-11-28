//! Change with AI on a todo: its own fields, its time, the commits and PRs linked to it and, for a todo linked to a
//! Jira issue that Katniss holds (with write-back on), the issue's status, fields, comments and worklogs.

use chrono::NaiveDate;
use katniss_connect::jira_edit;
use katniss_core::dates::parse_phrase;
use katniss_core::links;
use katniss_core::proto::Code;
use katniss_core::todos::{self, Todo as Row};
use katniss_core::worklog;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::{day_text, day_words, minutes_words, Adapter, Change, Checked, Context, Made};
use crate::state::Daemon;

pub struct Todo;
pub static TODO: Todo = Todo;

/// The todo's own operations, with the fields each one uses (the prompt's OPERATIONS).
const LOCAL: &[(&str, &str)] = &[
    ("set_text", "value: the todo's new words, one line. Not on a todo from Jira (its words follow Jira: use jira_summary)."),
    ("set_due", "day: the new due date; or value \"none\" to clear it. Not on a todo from Jira (use jira_due)."),
    ("set_notes", "value: the whole new notes text (replaces the notes)."),
    ("add_note", "value: one line added at the end of the notes."),
    ("set_status", "value: open, waiting, done or dropped."),
    ("set_waiting_on", "value: who the person is waiting on (a name). The todo becomes waiting."),
    ("snooze", "day: hide the todo until this day (it becomes the due date)."),
    ("log_time", "minutes, day (null = today), note (what was done, optional). On a Jira-linked todo with jira.writes true the same time is also logged to Jira, unless the person says not to (then use log_time_katniss_only)."),
    ("log_time_katniss_only", "minutes, day, note: like log_time, never sent to Jira."),
    ("edit_time", "ref: a time entry id from CONTEXT.time.entries; minutes, day and note: the new values (null keeps one)."),
    ("delete_time", "ref: a time entry id from CONTEXT.time.entries."),
    ("link", "ref: a commit ref from CONTEXT.commits or a PR ref from CONTEXT.prs, linked to the todo as work done for it."),
    ("unlink", "ref: a ref from CONTEXT.linked."),
];

/// Jira's, offered only for a linked issue with write-back on.
const JIRA: &[(&str, &str)] = &[
    (
        "jira_status",
        "value: a status from CONTEXT.jira.can_move_to.",
    ),
    ("jira_comment", "value: the comment text."),
    ("jira_summary", "value: the issue's new summary, one line."),
    ("jira_description", "value: the whole new description."),
    (
        "jira_priority",
        "value: Highest, High, Medium, Low or Lowest.",
    ),
    (
        "jira_labels",
        "value: the whole new label list, comma separated, single words.",
    ),
    ("jira_story_points", "value: a number such as 3 or 0.5."),
    (
        "jira_original_estimate",
        "value: a length of time such as 2h 30m.",
    ),
    (
        "jira_remaining_estimate",
        "value: a length of time such as 4h.",
    ),
    (
        "jira_due",
        "day: the issue's new due date; or value \"none\" to clear it.",
    ),
];

/// Commits of the todo's project from this many days are offered (3 days of every project without one).
const COMMIT_DAYS: i64 = 14;

fn todo_id(id: &str) -> Result<i64, (Code, String)> {
    id.parse()
        .map_err(|_| (Code::BadRequest, format!("{id:?} isn't a todo id")))
}

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn get(conn: &Connection, id: i64) -> Result<Row, (Code, String)> {
    todos::get(conn, id).map_err(|e| match e {
        todos::Error::NotFound(_) => (Code::NotFound, "this todo is gone".to_string()),
        e => internal(e),
    })
}

/// The Jira issue a todo is linked to, when Katniss holds it.
struct Issue {
    key: String,
    summary: String,
    status: String,
    fields: Value,
}

fn issue_of(conn: &Connection, t: &Row) -> Option<Issue> {
    let key = t.jira.clone()?;
    conn.query_row(
        "SELECT key, summary, COALESCE(status,''), priority, labels, story_points, estimate_secs, remaining_secs,
                spent_secs, due, description, sprint_name
         FROM jira_issues WHERE key=?1",
        [&key],
        |r| {
            let est = |v: Option<i64>| v.map(jira_edit::estimate_text);
            let labels: Option<String> = r.get(4)?;
            Ok(Issue {
                key: r.get(0)?,
                summary: r.get(1)?,
                status: r.get(2)?,
                fields: json!({
                    "priority": r.get::<_, Option<String>>(3)?,
                    "labels": labels.and_then(|l| serde_json::from_str::<Value>(&l).ok()),
                    "story_points": r.get::<_, Option<f64>>(5)?,
                    "original_estimate": est(r.get(6)?),
                    "remaining_estimate": est(r.get(7)?),
                    "logged": est(r.get(8)?),
                    "due": r.get::<_, Option<String>>(9)?,
                    "description": r.get::<_, Option<String>>(10)?
                        .map(|d| d.chars().take(1500).collect::<String>()),
                    "sprint": r.get::<_, Option<String>>(11)?,
                }),
            })
        },
    )
    .optional()
    .ok()
    .flatten()
}

/// Jira write-back is on and the issue is held: the Jira operations are offered.
fn jira_writes(d: &Daemon) -> bool {
    let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.live_config());
    cfg.jira.enabled && cfg.jira.write_back
}

/// Hex words of 7 or more characters in the request (a commit the person names).
fn shas_in(request: &str) -> Vec<String> {
    request
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 7 && w.len() <= 40 && w.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_lowercase)
        .collect()
}

/// `#12` or `PR 12` in the request.
fn pr_numbers_in(request: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let words: Vec<&str> = request.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        let w = w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '#');
        if let Some(n) = w.strip_prefix('#').and_then(|n| n.parse().ok()) {
            out.push(n);
        } else if w.eq_ignore_ascii_case("pr") || w.eq_ignore_ascii_case("pull") {
            if let Some(n) = words
                .get(i + 1)
                .and_then(|n| n.trim_matches(|c: char| !c.is_ascii_digit()).parse().ok())
            {
                out.push(n);
            }
        }
    }
    out
}

/// sha, project, time, subject, branches.
type CommitRow = (String, String, i64, Option<String>, Option<String>);

/// A commit's ref for the model: its first 12 characters.
fn commit_ref(sha: &str) -> String {
    sha.chars().take(12).collect()
}

fn commits(conn: &Connection, d: &Daemon, t: &Row, request: &str, now: i64) -> Vec<Value> {
    let since = now
        - if t.project_id.is_some() {
            COMMIT_DAYS
        } else {
            3
        } * 86_400;
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let row = |r: &rusqlite::Row| -> rusqlite::Result<CommitRow> {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    };
    let mut push = |(sha, project, ts, subject, branches): (
        String,
        String,
        i64,
        Option<String>,
        Option<String>,
    )| {
        if seen.insert(sha.clone()) {
            let today = d.clock.day_of(now);
            let when = format!(
                "{} {}",
                day_words(d.clock.day_of(ts), today),
                chrono::DateTime::from_timestamp(ts, 0)
                    .map(|x| x.with_timezone(&d.clock.tz).format("%H:%M").to_string())
                    .unwrap_or_default()
            );
            out.push(
                json!({"ref": commit_ref(&sha), "project": project, "when": when,
                            "subject": subject.unwrap_or_default(), "branches": branches}),
            );
        }
    };
    let base = "SELECT c.sha, p.name, c.ts, c.subject, c.branches FROM commits c JOIN projects p ON p.id=c.project_id
                WHERE p.excluded=0 AND c.superseded_by IS NULL";
    if let Ok(mut s) = conn.prepare(&format!(
        "{base} AND c.ts >= ?1 AND (?2 IS NULL OR c.project_id=?2) ORDER BY c.ts DESC LIMIT 40"
    )) {
        if let Ok(rows) = s.query_map(params![since, t.project_id], row) {
            rows.flatten().for_each(&mut push);
        }
    }
    // A commit the person names by its hash is offered whatever its age.
    for h in shas_in(request) {
        if let Ok(mut s) = conn.prepare(&format!(
            "{base} AND c.sha LIKE ?1 ORDER BY c.ts DESC LIMIT 2"
        )) {
            if let Ok(rows) = s.query_map([format!("{h}%")], row) {
                rows.flatten().for_each(&mut push);
            }
        }
    }
    out
}

fn prs(conn: &Connection, t: &Row, request: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let row = |r: &rusqlite::Row| -> rusqlite::Result<Value> {
        Ok(
            json!({"ref": r.get::<_, String>(0)?, "number": r.get::<_, i64>(1)?,
                  "title": r.get::<_, Option<String>>(2)?, "state": r.get::<_, Option<String>>(3)?,
                  "project": r.get::<_, String>(4)?}),
        )
    };
    let base = "SELECT r.id, r.number, r.title, r.state, p.name FROM prs r JOIN projects p ON p.id=r.project_id WHERE p.excluded=0";
    let mut push = |v: Value| {
        if seen.insert(v["ref"].as_str().unwrap_or("").to_string()) {
            out.push(v);
        }
    };
    if let Some(pid) = t.project_id {
        if let Ok(mut s) = conn.prepare(&format!(
            "{base} AND r.project_id=?1 ORDER BY COALESCE(r.updated_at, r.created_at) DESC LIMIT 15"
        )) {
            if let Ok(rows) = s.query_map([pid], row) {
                rows.flatten().for_each(&mut push);
            }
        }
    }
    for n in pr_numbers_in(request) {
        if let Ok(mut s) = conn.prepare(&format!(
            "{base} AND r.number=?1 AND (?2 IS NULL OR r.project_id=?2) ORDER BY COALESCE(r.updated_at, r.created_at) DESC LIMIT 3"
        )) {
            if let Ok(rows) = s.query_map(params![n, t.project_id], row) {
                rows.flatten().for_each(&mut push);
            }
        }
    }
    out
}

fn entries(conn: &Connection, todo: i64) -> Vec<worklog::Entry> {
    let mut out = Vec::new();
    if let Ok(mut s) = conn
        .prepare("SELECT id FROM time_entries WHERE todo_id=?1 ORDER BY day DESC, id DESC LIMIT 30")
    {
        if let Ok(ids) = s.query_map([todo], |r| r.get::<_, i64>(0)) {
            for id in ids.flatten() {
                if let Ok(e) = worklog::get(conn, id) {
                    out.push(e);
                }
            }
        }
    }
    out
}

fn external_id(conn: &Connection, entry: i64) -> Option<String> {
    conn.query_row(
        "SELECT external_id FROM time_entries WHERE id=?1",
        [entry],
        |r| r.get(0),
    )
    .ok()
    .flatten()
}

fn status_word(s: &str) -> String {
    match s {
        "open" => "Open",
        "waiting" => "Waiting",
        "done" => "Done",
        "dropped" => "Dropped",
        "suggested" => "Suggested",
        other => other,
    }
    .to_string()
}

fn entry_words(e: &worklog::Entry) -> String {
    match e.note.as_deref().filter(|n| !n.is_empty()) {
        Some(n) => format!("{} · {}", minutes_words(e.seconds), first_line(n, 80)),
        None => minutes_words(e.seconds),
    }
}

fn first_line(s: &str, max: usize) -> String {
    let l = s.lines().next().unwrap_or("").trim();
    if l.chars().count() > max {
        format!(
            "{}…",
            l.chars().take(max - 1).collect::<String>().trim_end()
        )
    } else {
        l.to_string()
    }
}

fn text(v: &Value, k: &str) -> Option<String> {
    v[k].as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl Adapter for Todo {
    fn kind(&self) -> &'static str {
        "todo"
    }

    fn context(
        &self,
        d: &Daemon,
        conn: &Connection,
        id: &str,
        request: &str,
        live: bool,
    ) -> Result<Context, (Code, String)> {
        let t = get(conn, todo_id(id)?)?;
        let now = super::now();
        let today = d.clock.day_of(now);
        let time = entries(conn, t.id);
        let linked = links::for_todo(conn, t.id).map_err(internal)?;
        let commits = commits(conn, d, &t, request, now);
        let prs = prs(conn, &t, request);
        let issue = issue_of(conn, &t);
        let writes = issue.is_some() && jira_writes(d);
        let mut notes = Vec::new();
        let mut extra = json!({});
        let mut can_move_to: Option<Vec<String>> = None;
        if let (Some(i), true) = (&issue, writes) {
            if live {
                let cfg =
                    katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.live_config());
                match crate::connectors::jira_client(d, &cfg) {
                    Ok(j) => {
                        extra["daily_limit_secs"] = json!(j.daily_limit_secs);
                        match j.transitions(&i.key) {
                            Ok(ts) => {
                                can_move_to = Some(ts.into_iter().map(|t| t.to_name).collect())
                            }
                            Err(e) => notes.push(format!(
                                "Jira's statuses couldn't be read ({e}), so no move is proposed"
                            )),
                        }
                    }
                    Err(e) => notes.push(format!("Jira couldn't be reached ({e})")),
                }
            }
        } else if issue.is_some() {
            notes.push(
                "Jira write-back is off in Settings, so only Katniss changes are proposed"
                    .to_string(),
            );
        } else if let Some(k) = &t.jira {
            notes.push(format!("Katniss doesn't hold {k} (it reads issues of your active sprints), so only Katniss changes are proposed"));
        }
        extra["can_move_to"] = json!(can_move_to);

        let mut ops: Vec<&'static str> = LOCAL.iter().map(|(o, _)| *o).collect();
        let mut guide: String = LOCAL.iter().map(|(o, g)| format!("- {o}: {g}\n")).collect();
        if writes {
            for (o, g) in JIRA {
                if *o == "jira_status" && can_move_to.as_ref().is_none_or(Vec::is_empty) {
                    continue;
                }
                ops.push(o);
                guide.push_str(&format!("- {o}: {g}\n"));
            }
        }
        let from_jira = t.source_kind.as_deref() == Some("jira");
        let value = json!({
            "todo": {
                "text": t.text, "status": t.status, "due": t.due, "notes": t.notes,
                "waiting_on": (t.owner != "me").then_some(&t.owner), "project": t.project,
                "from": t.source_label.clone().or(t.source_kind.clone()), "from_jira": from_jira, "jira": t.jira,
            },
            "time": {
                "total_minutes": time.iter().map(|e| e.seconds_at(now)).sum::<i64>() / 60,
                "entries": time.iter().map(|e| json!({
                    "id": e.id.to_string(), "day": e.day, "minutes": e.seconds_at(now) / 60, "note": e.note,
                    "how": if e.running() { "timer running" } else { e.source.as_str() },
                    "in_jira": external_id(conn, e.id).is_some(),
                })).collect::<Vec<_>>(),
            },
            "linked": linked.iter().map(|l| json!({"ref": if l.kind == "commit" { commit_ref(&l.reference) } else { l.reference.clone() },
                                                   "kind": l.kind, "title": l.title})).collect::<Vec<_>>(),
            "commits": commits,
            "prs": prs,
            "jira": issue.as_ref().map(|i| {
                let mut v = json!({"key": i.key, "summary": i.summary, "status": i.status, "writes": writes,
                                   "can_move_to": can_move_to});
                if let (Some(o), Some(f)) = (v.as_object_mut(), i.fields.as_object()) {
                    for (k, x) in f {
                        o.insert(k.clone(), x.clone());
                    }
                }
                v
            }),
        });
        let mut can = vec![
            "Words, due date, notes, status, who you wait on, snooze".to_string(),
            "Time entries: log, change, delete".to_string(),
            "Link commits and PRs to it".to_string(),
        ];
        if writes {
            can.push("In Jira: move it, comment, log time, edit its fields".to_string());
        }
        let mut reads = vec!["This todo and its time".to_string()];
        reads.push(match &t.project {
            Some(p) => format!("{p}'s commits from the last {COMMIT_DAYS} days and its latest PRs"),
            None => "Your commits from the last 3 days (this todo has no project)".to_string(),
        });
        if let Some(i) = &issue {
            reads.push(format!(
                "{} as Katniss holds it{}",
                i.key,
                if writes && live {
                    ", and the statuses Jira offers from here"
                } else {
                    ""
                }
            ));
        }
        let reading = format!(
            "Reading the todo, {} {}, {} {}",
            time.len(),
            if time.len() == 1 {
                "time entry"
            } else {
                "time entries"
            },
            value["commits"].as_array().map_or(0, Vec::len),
            if value["commits"].as_array().map_or(0, Vec::len) == 1 {
                "commit"
            } else {
                "commits"
            }
        );
        let _ = today;
        Ok(Context {
            title: t.text.clone(),
            value,
            ops,
            guide,
            reading,
            can,
            reads,
            notes,
            extra,
        })
    }

    fn fingerprint(&self, conn: &Connection, id: &str) -> Result<String, (Code, String)> {
        let t = get(conn, todo_id(id)?)?;
        use std::fmt::Write as _;
        // Kept in memory for two hours only, so std's (fixed-key) hasher is enough.
        let mut h = String::new();
        let _ = writeln!(
            h,
            "{:?}|{}|{:?}|{:?}|{}|{:?}|{:?}",
            t.text, t.status, t.due, t.notes, t.owner, t.snoozed_until, t.jira
        );
        for e in entries(conn, t.id) {
            let _ = writeln!(
                h,
                "{}:{}:{}:{:?}:{:?}",
                e.id, e.seconds, e.day, e.note, e.ended_at
            );
        }
        for l in links::for_todo(conn, t.id).map_err(internal)? {
            let _ = writeln!(h, "{}:{}", l.kind, l.reference);
        }
        if let Some(i) = issue_of(conn, &t) {
            let _ = writeln!(h, "{}|{}|{}|{}", i.key, i.summary, i.status, i.fields);
        }
        let pending: i64 = t.jira.as_deref().map_or(0, |k| {
            conn.query_row(
                "SELECT count(*) FROM pending_actions WHERE integration='jira' AND state='pending' AND json_extract(payload,'$.key')=?1",
                [k],
                |r| r.get(0),
            )
            .unwrap_or(0)
        });
        let _ = writeln!(h, "pending:{pending}");
        use std::hash::{Hash, Hasher};
        let mut x = std::collections::hash_map::DefaultHasher::new();
        h.hash(&mut x);
        Ok(format!("{:016x}", x.finish()))
    }

    fn check(
        &self,
        d: &Daemon,
        conn: &Connection,
        id: &str,
        cx: &Context,
        proposed: &[Value],
    ) -> Checked {
        let mut out = Checked {
            changes: Vec::new(),
            refused: Vec::new(),
        };
        let Ok(t) = todo_id(id).and_then(|n| get(conn, n)) else {
            out.refused.push("this todo is gone".into());
            return out;
        };
        let now = super::now();
        let today = d.clock.day_of(now);
        let from_jira = t.source_kind.as_deref() == Some("jira");
        let issue = issue_of(conn, &t);
        let allowed = |op: &str| cx.ops.contains(&op);
        let mut status = t.status.clone();
        let mut notes = t.notes.clone().unwrap_or_default();
        let mut fields: Map<String, Value> = Map::new();
        let refuse =
            |out: &mut Checked, what: &str, why: String| out.refused.push(format!("{what}: {why}"));
        let day_of = |c: &Value, past: bool| -> Result<Option<NaiveDate>, String> {
            match text(c, "day")
                .or_else(|| text(c, "value").filter(|v| !v.eq_ignore_ascii_case("none")))
            {
                None => Ok(None),
                Some(w) => {
                    let day =
                        parse_phrase(&w, today).ok_or_else(|| format!("{w:?} isn't a day"))?;
                    if past && day > today {
                        return Err(format!(
                            "{} is still to come: time is logged on today or a day before",
                            day_words(day, today)
                        ));
                    }
                    Ok(Some(day))
                }
            }
        };
        for c in proposed {
            let op = c["op"].as_str().unwrap_or("");
            if !allowed(op) {
                refuse(
                    &mut out,
                    "A change",
                    format!("{op:?} isn't something this todo allows"),
                );
                continue;
            }
            let push = |out: &mut Checked,
                        label: &str,
                        old: Option<String>,
                        new: String,
                        outside: bool,
                        norm: Value| {
                out.changes.push(Change {
                    label: label.into(),
                    old,
                    new,
                    outside,
                    op: norm,
                });
            };
            match op {
                "set_text" => {
                    if from_jira {
                        refuse(
                            &mut out,
                            "Words",
                            "this todo's words follow Jira: ask to change the Jira summary".into(),
                        );
                        continue;
                    }
                    match text(c, "value").filter(|v| !v.contains('\n') && v.chars().count() <= 400)
                    {
                        Some(v) if v != t.text => push(
                            &mut out,
                            "Todo",
                            Some(t.text.clone()),
                            v.clone(),
                            false,
                            json!({"op": op, "value": v}),
                        ),
                        Some(_) => {}
                        None => refuse(
                            &mut out,
                            "Words",
                            "the new words are one line of at most 400 characters".into(),
                        ),
                    }
                }
                "set_due" => {
                    if from_jira {
                        refuse(
                            &mut out,
                            "Due",
                            "this todo's due date follows Jira: ask to change the Jira due date"
                                .into(),
                        );
                        continue;
                    }
                    let clear = text(c, "value").is_some_and(|v| v.eq_ignore_ascii_case("none"))
                        && text(c, "day").is_none();
                    let old = t.due.as_deref().map(|x| day_text(x, today));
                    match (clear, day_of(c, false)) {
                        (true, _) if t.due.is_some() => push(
                            &mut out,
                            "Due",
                            old,
                            "No date".into(),
                            false,
                            json!({"op": op, "value": ""}),
                        ),
                        (true, _) => {}
                        (false, Ok(Some(day)))
                            if Some(day.format("%Y-%m-%d").to_string()) != t.due =>
                        {
                            push(
                                &mut out,
                                "Due",
                                old,
                                day_words(day, today),
                                false,
                                json!({"op": op, "value": day.format("%Y-%m-%d").to_string()}),
                            )
                        }
                        (false, Ok(_)) => {}
                        (false, Err(e)) => refuse(&mut out, "Due", e),
                    }
                }
                "set_notes" | "add_note" => {
                    let Some(v) = text(c, "value").filter(|v| v.chars().count() <= 4000) else {
                        refuse(&mut out, "Notes", "there is no text to write".into());
                        continue;
                    };
                    let after = if op == "add_note" && !notes.is_empty() {
                        format!("{}\n{v}", notes.trim_end())
                    } else {
                        v.clone()
                    };
                    if after == notes {
                        continue;
                    }
                    let old = (!notes.is_empty()).then(|| first_line(&notes, 120));
                    if op == "add_note" {
                        push(
                            &mut out,
                            "Notes",
                            None,
                            format!("+ {}", first_line(&v, 200)),
                            false,
                            json!({"op": "set_notes", "value": after}),
                        );
                    } else {
                        push(
                            &mut out,
                            "Notes",
                            old,
                            first_line(&v, 200),
                            false,
                            json!({"op": "set_notes", "value": after}),
                        );
                    }
                    notes = after;
                }
                "set_status" => match text(c, "value").map(|v| v.to_lowercase()) {
                    Some(v) if ["open", "waiting", "done", "dropped"].contains(&v.as_str()) => {
                        if v != status {
                            push(
                                &mut out,
                                "Status",
                                Some(status_word(&status)),
                                status_word(&v),
                                false,
                                json!({"op": op, "value": v}),
                            );
                            status = v;
                        }
                    }
                    other => refuse(
                        &mut out,
                        "Status",
                        format!(
                            "{:?} isn't open, waiting, done or dropped",
                            other.unwrap_or_default()
                        ),
                    ),
                },
                "set_waiting_on" => match text(c, "value").filter(|v| v.chars().count() <= 80) {
                    Some(who) => {
                        let old = (t.owner != "me").then(|| t.owner.clone());
                        if old.as_deref() != Some(who.as_str()) {
                            push(
                                &mut out,
                                "Waiting on",
                                old,
                                who.clone(),
                                false,
                                json!({"op": op, "value": who}),
                            );
                        }
                        if status != "waiting" {
                            push(
                                &mut out,
                                "Status",
                                Some(status_word(&status)),
                                "Waiting".into(),
                                false,
                                json!({"op": "set_status", "value": "waiting"}),
                            );
                            status = "waiting".into();
                        }
                    }
                    None => refuse(&mut out, "Waiting on", "say who the todo waits on".into()),
                },
                "snooze" => match day_of(c, false) {
                    Ok(Some(day)) if day > today => push(
                        &mut out,
                        "Snoozed until",
                        None,
                        day_words(day, today),
                        false,
                        json!({"op": op, "value": day.format("%Y-%m-%d").to_string()}),
                    ),
                    Ok(_) => refuse(
                        &mut out,
                        "Snooze",
                        "a snooze is until a day after today".into(),
                    ),
                    Err(e) => refuse(&mut out, "Snooze", e),
                },
                "log_time" | "log_time_katniss_only" => {
                    let Some(mins) = c["minutes"].as_i64().filter(|m| (1..=960).contains(m)) else {
                        refuse(
                            &mut out,
                            "Time",
                            "say how long, from a minute to 16 hours".into(),
                        );
                        continue;
                    };
                    if !matches!(status.as_str(), "open" | "waiting") {
                        refuse(
                            &mut out,
                            "Time",
                            format!(
                                "time goes on open todos, and this one is {}",
                                status_word(&status).to_lowercase()
                            ),
                        );
                        continue;
                    }
                    let day = match day_of(c, true) {
                        Ok(d) => d.unwrap_or(today),
                        Err(e) => {
                            refuse(&mut out, "Time", e);
                            continue;
                        }
                    };
                    let note = text(c, "note").map(|n| first_line(&n, 500));
                    let secs = mins * 60;
                    let words = match &note {
                        Some(n) => format!("+ {} · {n}", minutes_words(secs)),
                        None => format!("+ {}", minutes_words(secs)),
                    };
                    let key = format!("{}", out.changes.len());
                    push(
                        &mut out,
                        &format!("Time · {}", day_words(day, today)),
                        None,
                        words,
                        false,
                        json!({"op": "log_time", "seconds": secs, "day": day.format("%Y-%m-%d").to_string(), "note": note, "key": key}),
                    );
                    if op == "log_time" && allowed("jira_comment") {
                        let issue_key = issue.as_ref().map(|i| i.key.clone()).unwrap_or_default();
                        let day_key = day.format("%Y-%m-%d").to_string();
                        if let Some(limit) = cx.extra["daily_limit_secs"].as_i64() {
                            let sent =
                                katniss_connect::jira_sync::sent_on(conn, &day_key).unwrap_or(0);
                            if sent + secs > limit {
                                refuse(&mut out, "Jira worklog", format!(
                                    "{} would pass your daily Jira limit of {} ({} is in Jira for {}); the time is logged in Katniss only",
                                    minutes_words(secs), minutes_words(limit), minutes_words(sent), day_words(day, today)));
                                continue;
                            }
                        }
                        push(
                            &mut out,
                            "Jira · Worklog",
                            None,
                            format!("+ {} on {issue_key}", minutes_words(secs)),
                            true,
                            json!({"op": "jira_worklog", "for": key}),
                        );
                    }
                }
                "edit_time" | "delete_time" => {
                    let entry = c["ref"].as_str().and_then(|r| r.trim().parse::<i64>().ok());
                    let Some(e) = entry
                        .and_then(|n| worklog::get(conn, n).ok())
                        .filter(|e| e.todo_id == t.id)
                    else {
                        refuse(
                            &mut out,
                            "Time",
                            "that time entry isn't on this todo".into(),
                        );
                        continue;
                    };
                    if e.running() {
                        refuse(
                            &mut out,
                            "Time",
                            "the timer is running: stop it first".into(),
                        );
                        continue;
                    }
                    if e.source == "jira" || external_id(conn, e.id).is_some() {
                        refuse(
                            &mut out,
                            "Time",
                            format!(
                                "the entry of {} is in Jira: change it there",
                                day_text(&e.day, today)
                            ),
                        );
                        continue;
                    }
                    let label = format!("Time · {}", day_text(&e.day, today));
                    if op == "delete_time" {
                        push(
                            &mut out,
                            &label,
                            Some(entry_words(&e)),
                            "Removed".into(),
                            false,
                            json!({"op": op, "entry": e.id}),
                        );
                        continue;
                    }
                    let secs = match c["minutes"].as_i64() {
                        Some(m) if (1..=960).contains(&m) => Some(m * 60),
                        Some(_) => {
                            refuse(&mut out, "Time", "an entry is a minute to 16 hours".into());
                            continue;
                        }
                        None => None,
                    };
                    let day = match day_of(c, true) {
                        Ok(d) => d,
                        Err(e) => {
                            refuse(&mut out, "Time", e);
                            continue;
                        }
                    };
                    let note = text(c, "note").map(|n| first_line(&n, 500));
                    let after = worklog::Entry {
                        seconds: secs.unwrap_or(e.seconds),
                        note: note.clone().or(e.note.clone()),
                        ..e.clone()
                    };
                    let moved = day.filter(|x| x.format("%Y-%m-%d").to_string() != e.day);
                    if after == e && moved.is_none() {
                        continue;
                    }
                    let mut new = entry_words(&after);
                    if let Some(x) = moved {
                        new = format!("{new} · on {}", day_words(x, today));
                    }
                    push(
                        &mut out,
                        &label,
                        Some(entry_words(&e)),
                        new,
                        false,
                        json!({"op": op, "entry": e.id, "seconds": secs, "day": moved.map(|x| x.format("%Y-%m-%d").to_string()), "note": note}),
                    );
                }
                "link" | "unlink" => {
                    let r = text(c, "ref").unwrap_or_default();
                    match resolve_ref(conn, &cx.value, &r, op == "unlink") {
                        Ok((kind, full)) => {
                            let l = links::resolve(conn, &kind, &full).ok();
                            let is_linked = links::for_todo(conn, t.id)
                                .unwrap_or_default()
                                .iter()
                                .any(|x| x.kind == kind && x.reference == full);
                            let label = if kind == "commit" {
                                "Linked commit"
                            } else {
                                "Linked PR"
                            };
                            let words = l.as_ref().map_or(full.clone(), |l| {
                                format!("{} {}", l.short(), l.title.clone().unwrap_or_default())
                                    .trim()
                                    .to_string()
                            });
                            match (op, is_linked) {
                                ("link", false) => push(
                                    &mut out,
                                    label,
                                    None,
                                    words,
                                    false,
                                    json!({"op": op, "kind": kind, "ref": full}),
                                ),
                                ("unlink", true) => push(
                                    &mut out,
                                    label,
                                    Some(words),
                                    "Removed".into(),
                                    false,
                                    json!({"op": op, "kind": kind, "ref": full}),
                                ),
                                _ => {}
                            }
                        }
                        Err(e) => refuse(&mut out, "Link", e),
                    }
                }
                "jira_status" => {
                    let Some(i) = &issue else { continue };
                    let to = text(c, "value").unwrap_or_default();
                    let offered: Vec<String> = cx.extra["can_move_to"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    match offered.iter().find(|s| s.eq_ignore_ascii_case(&to)) {
                        Some(s) if !s.eq_ignore_ascii_case(&i.status) => push(
                            &mut out,
                            "Jira · Status",
                            Some(i.status.clone()),
                            s.clone(),
                            true,
                            json!({"op": op, "key": i.key, "to": s}),
                        ),
                        Some(_) => {}
                        None => refuse(
                            &mut out,
                            "Jira status",
                            format!(
                                "Jira doesn't offer {to:?} from {} (it offers {})",
                                i.status,
                                if offered.is_empty() {
                                    "nothing".to_string()
                                } else {
                                    offered.join(", ")
                                }
                            ),
                        ),
                    }
                }
                "jira_comment" => {
                    let Some(i) = &issue else { continue };
                    match text(c, "value").filter(|v| v.chars().count() <= 4000) {
                        Some(v) => push(
                            &mut out,
                            "Jira · Comment",
                            None,
                            first_line(&v, 300),
                            true,
                            json!({"op": op, "key": i.key, "text": v}),
                        ),
                        None => refuse(&mut out, "Jira comment", "there is no text to post".into()),
                    }
                }
                o if o.starts_with("jira_") => {
                    let Some(i) = &issue else { continue };
                    let field = &o["jira_".len()..];
                    if !jira_edit::EDITABLE.contains(&field) {
                        refuse(
                            &mut out,
                            "Jira",
                            format!("{field} can't be edited from here"),
                        );
                        continue;
                    }
                    if jira_edit::existing_update(conn, &i.key)
                        .ok()
                        .flatten()
                        .is_some()
                    {
                        refuse(&mut out, &format!("Jira {}", jira_edit::label_of(field).to_lowercase()),
                            format!("an edit of {} already waits in Jira › Waiting to send: send or discard it first", i.key));
                        continue;
                    }
                    let raw = if field == "due" {
                        match (
                            text(c, "value").filter(|v| v.eq_ignore_ascii_case("none")),
                            day_of(c, false),
                        ) {
                            (Some(_), _) => Value::Null,
                            (None, Ok(Some(day))) => json!(day.format("%Y-%m-%d").to_string()),
                            (None, Ok(None)) => Value::Null,
                            (None, Err(e)) => {
                                refuse(&mut out, "Jira due date", e);
                                continue;
                            }
                        }
                    } else {
                        c["value"].clone()
                    };
                    let after = match jira_edit::normalize(field, &raw) {
                        Ok(v) => v,
                        Err(e) => {
                            refuse(
                                &mut out,
                                &format!("Jira {}", jira_edit::label_of(field).to_lowercase()),
                                e,
                            );
                            continue;
                        }
                    };
                    let was = jira_edit::snapshot_value(conn, &i.key, field).unwrap_or(Value::Null);
                    if jira_edit::same(field, &was, &after) {
                        continue;
                    }
                    let show = |v: &Value| {
                        if field == "due" {
                            v.as_str()
                                .map_or("No date".to_string(), |s| day_text(s, today))
                        } else {
                            first_line(&jira_edit::show(field, v), 200)
                        }
                    };
                    let old = (!was.is_null()).then(|| show(&was));
                    fields.insert(field.to_string(), after.clone());
                    push(
                        &mut out,
                        &format!("Jira · {}", jira_edit::label_of(field)),
                        old,
                        show(&after),
                        true,
                        json!({"op": "jira_field", "key": i.key, "field": field, "value": after}),
                    );
                }
                _ => refuse(
                    &mut out,
                    "A change",
                    format!("{op:?} isn't something this todo allows"),
                ),
            }
        }
        // The todo's own changes first, then what goes to Jira (in the order proposed).
        out.changes.sort_by_key(|c| c.outside);
        let _ = fields;
        out
    }

    fn apply(
        &self,
        d: &Daemon,
        conn: &Connection,
        id: &str,
        changes: &[Change],
    ) -> Result<Made, String> {
        let todo = id.parse::<i64>().map_err(|_| "no todo".to_string())?;
        let now = super::now();
        let mut made = Made::default();
        let mut entry_of: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        let te = |e: todos::Error| e.to_string();
        let we = |e: worklog::Error| e.to_string();
        {
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            for c in changes.iter().filter(|c| !c.outside) {
                let o = &c.op;
                let s = |k: &str| o[k].as_str().map(str::to_string);
                match o["op"].as_str().unwrap_or("") {
                    "set_text" => {
                        todos::update(
                            &tx,
                            todo,
                            &todos::Patch {
                                text: s("value"),
                                ..Default::default()
                            },
                            now,
                        )
                        .map_err(te)?;
                    }
                    "set_due" => {
                        todos::update(
                            &tx,
                            todo,
                            &todos::Patch {
                                due: s("value"),
                                ..Default::default()
                            },
                            now,
                        )
                        .map_err(te)?;
                    }
                    "set_notes" => {
                        todos::update(
                            &tx,
                            todo,
                            &todos::Patch {
                                notes: s("value"),
                                ..Default::default()
                            },
                            now,
                        )
                        .map_err(te)?;
                    }
                    "set_status" => {
                        todos::set_status(&tx, todo, &s("value").unwrap_or_default(), now)
                            .map_err(te)?;
                    }
                    "set_waiting_on" => {
                        todos::update(
                            &tx,
                            todo,
                            &todos::Patch {
                                owner: s("value"),
                                ..Default::default()
                            },
                            now,
                        )
                        .map_err(te)?;
                    }
                    "snooze" => {
                        let day =
                            NaiveDate::parse_from_str(&s("value").unwrap_or_default(), "%Y-%m-%d")
                                .map_err(|e| e.to_string())?;
                        todos::snooze_to(&tx, todo, day, &d.clock, now).map_err(te)?;
                    }
                    "log_time" => {
                        let day =
                            s("day").and_then(|x| NaiveDate::parse_from_str(&x, "%Y-%m-%d").ok());
                        let e = worklog::add(
                            &tx,
                            &d.clock,
                            todo,
                            o["seconds"].as_i64().unwrap_or(0),
                            day,
                            s("note").as_deref(),
                            now,
                        )
                        .map_err(we)?;
                        entry_of.insert(s("key").unwrap_or_default(), e.id);
                    }
                    "edit_time" => {
                        let p = worklog::Patch {
                            seconds: o["seconds"].as_i64(),
                            day: s("day")
                                .and_then(|x| NaiveDate::parse_from_str(&x, "%Y-%m-%d").ok()),
                            note: s("note"),
                        };
                        worklog::update(&tx, o["entry"].as_i64().unwrap_or(0), &p, now)
                            .map_err(we)?;
                    }
                    "delete_time" => {
                        worklog::delete(&tx, o["entry"].as_i64().unwrap_or(0)).map_err(we)?
                    }
                    "link" => {
                        links::link(
                            &tx,
                            todo,
                            &s("kind").unwrap_or_default(),
                            &s("ref").unwrap_or_default(),
                            now,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    "unlink" => {
                        links::unlink(
                            &tx,
                            todo,
                            &s("kind").unwrap_or_default(),
                            &s("ref").unwrap_or_default(),
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    other => return Err(format!("unknown change {other:?}")),
                }
                made.made.push(match &c.old {
                    Some(old) => format!("{}: {old} → {}", c.label, c.new),
                    None => format!("{}: {}", c.label, c.new),
                });
            }
            tx.commit().map_err(|e| e.to_string())?;
        }

        // Jira: each change as a pending action, sent at once. One that fails waits in Jira › Waiting to send.
        let outside: Vec<&Change> = changes.iter().filter(|c| c.outside).collect();
        if outside.is_empty() {
            return Ok(made);
        }
        let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.live_config());
        let limit = crate::connectors::jira_client(d, &cfg)
            .ok()
            .and_then(|j| j.daily_limit_secs);
        let by = "change-with-ai";
        let mut pending: Vec<(String, Result<i64, String>)> = Vec::new();
        let mut fields: Map<String, Value> = Map::new();
        let mut fields_key = String::new();
        let mut fields_label = Vec::new();
        for c in &outside {
            let o = &c.op;
            let key = o["key"].as_str().unwrap_or("").to_string();
            let r = match o["op"].as_str().unwrap_or("") {
                "jira_worklog" => match entry_of.get(o["for"].as_str().unwrap_or("")) {
                    Some(e) => katniss_connect::jira_sync::propose_entry_worklog(
                        conn, limit, d.clock.tz, *e, by, now,
                    )
                    .map_err(|e| e.to_string()),
                    None => Err("its time entry wasn't made".into()),
                },
                "jira_status" => jira_edit::propose_transition(
                    conn,
                    &key,
                    o["to"].as_str().unwrap_or(""),
                    by,
                    now,
                )
                .map_err(|e| e.to_string()),
                "jira_comment" => katniss_connect::jira_sync::propose_comment(
                    conn,
                    &key,
                    o["text"].as_str().unwrap_or(""),
                    by,
                    now,
                )
                .map_err(|e| e.to_string()),
                "jira_field" => {
                    fields.insert(
                        o["field"].as_str().unwrap_or("").to_string(),
                        o["value"].clone(),
                    );
                    fields_key = key;
                    fields_label.push(c.label.clone());
                    continue;
                }
                other => Err(format!("unknown change {other:?}")),
            };
            pending.push((c.label.clone(), r));
        }
        if !fields.is_empty() {
            let r = jira_edit::propose_update(conn, &fields_key, &fields, by, now)
                .map_err(|e| e.to_string())
                .and_then(|id| id.ok_or_else(|| "that is already what Jira has".to_string()));
            pending.push((fields_label.join(", "), r));
        }
        for (label, r) in pending {
            let sent = r.and_then(|id| {
                let v = crate::connectors::confirm(d, id).map_err(|(_, m)| m)?;
                match v["error"].as_str() {
                    Some(e) => Err(e.to_string()),
                    None => Ok(()),
                }
            });
            match sent {
                Ok(()) => {
                    made.sent += 1;
                    made.made.push(label);
                }
                Err(e) => made.failed.push(format!("{label}: {e}")),
            }
        }
        Ok(made)
    }
}

/// A commit ref (a prefix of 7+ hex characters that names one commit offered or linked) or a PR ref (its id, or `#n`
/// among the PRs offered). `linked_only`: only refs already linked.
fn resolve_ref(
    conn: &Connection,
    cx: &Value,
    r: &str,
    linked_only: bool,
) -> Result<(String, String), String> {
    let r = r.trim();
    if r.is_empty() {
        return Err("no commit or PR was named".into());
    }
    let offered = |list: &str| -> Vec<String> {
        cx[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x["ref"].as_str().map(str::to_string))
            .collect()
    };
    let mut pool = offered("linked");
    if !linked_only {
        pool.extend(offered("commits"));
        pool.extend(offered("prs"));
    }
    // A PR: its id, or #n among those offered.
    if r.contains('#') {
        let hit = pool
            .iter()
            .find(|p| p.eq_ignore_ascii_case(r) || (r.starts_with('#') && p.ends_with(r)));
        return match hit {
            Some(p) => Ok(("pr".into(), p.clone())),
            None => Err(format!("{r} isn't among the PRs Katniss offered")),
        };
    }
    let h = r.to_lowercase();
    if h.len() < 7 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("{r:?} isn't a commit or PR ref"));
    }
    if !pool
        .iter()
        .any(|p| p.starts_with(&h) || h.starts_with(p.as_str()))
    {
        return Err(format!("{r} isn't among the commits Katniss offered"));
    }
    let mut s = conn
        .prepare("SELECT sha FROM commits WHERE sha LIKE ?1 LIMIT 2")
        .map_err(|e| e.to_string())?;
    let shas: Vec<String> = s
        .query_map([format!("{h}%")], |row| row.get(0))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    match shas.as_slice() {
        [one] => Ok(("commit".into(), one.clone())),
        [] if linked_only => {
            // A linked commit that is no longer in Katniss: its full sha is the link itself.
            let full: Option<String> = conn
                .query_row(
                    "SELECT ref FROM todo_links WHERE kind='commit' AND ref LIKE ?1 LIMIT 1",
                    [format!("{h}%")],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            full.map(|f| ("commit".to_string(), f))
                .ok_or_else(|| format!("{r} isn't linked"))
        }
        [] => Err(format!("no commit {r} in Katniss")),
        _ => Err(format!(
            "{r} names more than one commit: give more of the hash"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_names_commits_and_prs() {
        assert_eq!(
            shas_in("link a1b2c3d and deadbeefcafe, not abc12"),
            vec!["a1b2c3d", "deadbeefcafe"]
        );
        assert!(shas_in("log 1h30 today").is_empty());
        assert_eq!(
            pr_numbers_in("link #1482 and PR 12, then pull 7"),
            vec![1482, 12, 7]
        );
    }
}
