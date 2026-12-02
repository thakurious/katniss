//! Editing a Jira task from Katniss (A12.2b). A change to any field Jira holds (summary, description, priority, labels,
//! due date, estimates, story points) or a move to another status becomes a *pending action* with a before/after
//! preview; edits to the same issue merge into one. Sending checks that Jira still has the "before" (nothing was changed
//! there meanwhile), applies the change, and reads the issue back so the snapshot is Jira's own.

use katniss_core::integrations::{self as integ, Confirmed, NewPending};
use katniss_core::redact::redact;
use katniss_core::worklog::parse_duration;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::http::Error;
use crate::jira::{text_to_adf, Issue, Jira};
use crate::jira_sync::upsert_issue;

const INTEGRATION: &str = "jira";

/// The fields an edit may touch, in the order a preview lists them.
pub const EDITABLE: &[&str] = &[
    "summary",
    "description",
    "priority",
    "labels",
    "story_points",
    "original_estimate",
    "remaining_estimate",
    "due",
];

fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

pub fn label_of(field: &str) -> &'static str {
    match field {
        "summary" => "Summary",
        "description" => "Description",
        "priority" => "Priority",
        "labels" => "Labels",
        "story_points" => "Story points",
        "original_estimate" => "Original estimate",
        "remaining_estimate" => "Remaining estimate",
        _ => "Due date",
    }
}

/// `2h 30m` for a number of seconds (Jira's own estimate syntax, with no days: a day's length differs by site).
pub fn estimate_text(secs: i64) -> String {
    let (h, m) = (secs / 3600, (secs % 3600) / 60);
    match (h, m) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// How a value reads in a preview.
pub fn show(field: &str, v: &Value) -> String {
    match (field, v) {
        (_, Value::Null) => "(none)".into(),
        ("labels", Value::Array(a)) => {
            if a.is_empty() {
                "(none)".into()
            } else {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
        ("original_estimate" | "remaining_estimate", v) => {
            v.as_i64().map_or("(none)".into(), estimate_text)
        }
        ("description", Value::String(s)) => {
            let t: String = s.chars().take(120).collect();
            if s.chars().count() > 120 {
                format!("{t}\u{2026}")
            } else {
                t
            }
        }
        ("story_points", Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 {
                format!("{}", f as i64)
            } else {
                format!("{f}")
            }
        }
        (_, Value::String(s)) if s.is_empty() => "(none)".into(),
        (_, Value::String(s)) => s.clone(),
        (_, other) => other.to_string(),
    }
}

/// The value of a field in the snapshot of an issue, in the one shape edits and conflict checks compare.
pub fn snapshot_value(conn: &Connection, key: &str, field: &str) -> Result<Value, Error> {
    let col = match field {
        "original_estimate" => "estimate_secs",
        "remaining_estimate" => "remaining_secs",
        "due" => "due",
        f => f,
    };
    let v: rusqlite::types::Value = conn
        .query_row(
            &format!("SELECT {col} FROM jira_issues WHERE key=?1"),
            [key],
            |r| r.get(0),
        )
        .optional()
        .map_err(other)?
        .ok_or_else(|| {
            Error::Other(format!(
                "Katniss holds no issue {key}: it is read once it is in an active sprint of yours"
            ))
        })?;
    use rusqlite::types::Value as S;
    Ok(match (field, v) {
        (_, S::Null) => Value::Null,
        ("labels", S::Text(t)) => serde_json::from_str(&t).unwrap_or(json!([])),
        (_, S::Text(t)) if t.is_empty() && field != "summary" => Value::Null,
        (_, S::Text(t)) => json!(t),
        (_, S::Integer(i)) => json!(i),
        (_, S::Real(f)) => json!(f),
        (_, S::Blob(_)) => Value::Null,
    })
}

/// The same shape from an issue read from Jira just now.
pub fn issue_value(i: &Issue, field: &str) -> Value {
    match field {
        "summary" => json!(i.summary),
        "description" => {
            if i.description.is_empty() {
                Value::Null
            } else {
                json!(i.description)
            }
        }
        "priority" => json!(i.priority),
        "labels" => json!(i.labels),
        "story_points" => json!(i.story_points),
        "original_estimate" => json!(i.estimate_secs),
        "remaining_estimate" => json!(i.remaining_secs),
        _ => json!(i.due),
    }
}

/// Checks and converts what a person or an agent typed into the one shape of a field.
pub fn normalize(field: &str, v: &Value) -> Result<Value, String> {
    let blank = |v: &Value| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty());
    Ok(match field {
        "summary" => {
            let s = v
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("the summary can't be empty")?;
            if s.chars().count() > 255 || s.contains('\n') {
                return Err("the summary is one line of at most 255 characters".into());
            }
            json!(s)
        }
        "description" => {
            if blank(v) {
                Value::Null
            } else {
                json!(v.as_str().ok_or("the description is text")?.trim())
            }
        }
        "priority" => json!(v
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("name a priority (Highest, High, Medium, Low, Lowest)")?),
        "labels" => {
            let list: Vec<String> = match v {
                Value::Array(a) => a
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .collect(),
                Value::String(s) => s.split(',').map(|x| x.trim().to_string()).collect(),
                Value::Null => vec![],
                _ => return Err("labels are a list of words".into()),
            };
            let mut out: Vec<String> = Vec::new();
            for l in list.into_iter().filter(|l| !l.is_empty()) {
                if l.contains(char::is_whitespace) {
                    return Err(format!(
                        "the label {l:?} has a space: labels are single words (use - or _)"
                    ));
                }
                if !out.contains(&l) {
                    out.push(l);
                }
            }
            json!(out)
        }
        "story_points" => {
            if blank(v) {
                Value::Null
            } else {
                let n = match v {
                    Value::Number(n) => n.as_f64(),
                    Value::String(s) => s.trim().parse::<f64>().ok(),
                    _ => None,
                }
                .filter(|n| (0.0..=1000.0).contains(n))
                .ok_or("story points are a number such as 3 or 0.5")?;
                json!(n)
            }
        }
        "original_estimate" | "remaining_estimate" => match v {
            Value::Number(n) => json!(n
                .as_i64()
                .filter(|s| *s >= 60)
                .ok_or("an estimate is at least a minute")?),
            Value::String(s) if !s.trim().is_empty() => {
                json!(parse_duration(s)
                    .filter(|s| *s >= 60)
                    .ok_or_else(|| format!("{s:?} isn't a length of time (try 2h 30m or 45m)"))?)
            }
            _ => return Err(
                "an estimate is a length of time such as 2h 30m (Jira can't clear one from here)"
                    .into(),
            ),
        },
        "due" => {
            if blank(v) {
                Value::Null
            } else {
                let s = v.as_str().ok_or("a due date is YYYY-MM-DD")?.trim();
                chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                    .map_err(|_| format!("{s:?} isn't a date (YYYY-MM-DD)"))?;
                json!(s)
            }
        }
        other => {
            return Err(format!(
                "{other:?} can't be edited from here (editable: {})",
                EDITABLE.join(", ")
            ))
        }
    })
}

/// Whether two values of a field are the same for Jira.
pub fn same(field: &str, a: &Value, b: &Value) -> bool {
    match (field, a, b) {
        ("labels", Value::Array(x), Value::Array(y)) => {
            let (mut x, mut y): (Vec<&str>, Vec<&str>) = (
                x.iter().filter_map(Value::as_str).collect(),
                y.iter().filter_map(Value::as_str).collect(),
            );
            x.sort_unstable();
            y.sort_unstable();
            x == y
        }
        ("story_points", Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(0.0)).abs() < 1e-9
        }
        _ => a == b,
    }
}

/// The edit of `key` already waiting to be sent, if any.
pub fn existing_update(conn: &Connection, key: &str) -> Result<Option<i64>, Error> {
    conn.query_row(
        "SELECT id FROM pending_actions WHERE integration='jira' AND kind='jira_update' AND state='pending'
         AND json_extract(payload,'$.key')=?1",
        [key],
        |r| r.get(0),
    )
    .optional()
    .map_err(other)
}

fn todo_of(conn: &Connection, key: &str) -> Option<i64> {
    conn.query_row("SELECT todo_id FROM jira_issues WHERE key=?1", [key], |r| {
        r.get::<_, Option<i64>>(0)
    })
    .ok()
    .flatten()
}

fn preview_of(
    key: &str,
    summary: &str,
    changes: &Map<String, Value>,
    before: &Map<String, Value>,
) -> String {
    let mut out = format!("**Change {key}** \u{2014} {summary}\n\n");
    for f in EDITABLE {
        if let Some(after) = changes.get(*f) {
            out.push_str(&format!(
                "- **{}**: {} \u{2192} {}\n",
                label_of(f),
                show(f, before.get(*f).unwrap_or(&Value::Null)),
                show(f, after)
            ));
        }
    }
    out
}

/// Proposes changes to an issue. Edits already waiting for the same issue are merged with these; a field set back to
/// what Jira has leaves the change, and when nothing is left the proposal goes away (`Ok(None)`).
pub fn propose_update(
    conn: &Connection,
    key: &str,
    raw: &Map<String, Value>,
    created_by: &str,
    now: i64,
) -> Result<Option<i64>, Error> {
    let key = key.trim().to_uppercase();
    let summary: String = conn
        .query_row(
            "SELECT summary FROM jira_issues WHERE key=?1",
            [&key],
            |r| r.get(0),
        )
        .optional()
        .map_err(other)?
        .ok_or_else(|| {
            Error::Other(format!(
                "Katniss holds no issue {key}: it is read once it is in an active sprint of yours"
            ))
        })?;
    let (mut changes, mut before): (Map<String, Value>, Map<String, Value>) =
        (Map::new(), Map::new());
    let prior = existing_update(conn, &key)?;
    if let Some(id) = prior {
        let a = integ::get(conn, id).map_err(other)?;
        changes = a.payload["changes"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        before = a.payload["before"].as_object().cloned().unwrap_or_default();
    }
    for (field, v) in raw {
        let after = normalize(field, v).map_err(Error::Other)?;
        let was = before
            .get(field)
            .cloned()
            .map_or_else(|| snapshot_value(conn, &key, field), Ok)?;
        if same(field, &was, &after) {
            changes.remove(field);
            before.remove(field);
        } else {
            before.insert(field.clone(), was);
            changes.insert(field.clone(), after);
        }
    }
    if changes.is_empty() {
        if let Some(id) = prior {
            integ::discard_quiet(conn, id, now).map_err(other)?;
            conn.execute(
                "UPDATE inbox SET state='dismissed', resolved_at=?2 WHERE key=?1",
                params![format!("action:{id}"), now],
            )
            .map_err(other)?;
        } else if !raw.is_empty() {
            return Err(Error::Other(
                "that is already what Jira has: nothing to send".into(),
            ));
        }
        return Ok(None);
    }
    let preview = preview_of(&key, &summary, &changes, &before);
    let title = format!(
        "Change {key}: {}",
        EDITABLE
            .iter()
            .filter(|f| changes.contains_key(**f))
            .map(|f| label_of(f).to_lowercase())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let payload = json!({"key": key, "changes": changes, "before": before});
    if let Some(id) = prior {
        integ::replace_pending(conn, id, &title, &preview, &payload).map_err(other)?;
        return Ok(Some(id));
    }
    let (id, _) = integ::propose(
        conn,
        &NewPending {
            integration: INTEGRATION,
            kind: "jira_update",
            title: &title,
            preview: &preview,
            payload,
            created_by,
            todo_id: todo_of(conn, &key),
            dedupe: None,
        },
        now,
    )
    .map_err(other)?;
    let a = integ::get(conn, id).map_err(other)?;
    integ::mirror_to_inbox(conn, &a, now).map_err(other)?;
    Ok(Some(id))
}

/// Proposes moving an issue to a status (by its name, as Jira shows it). Whether Jira allows it from where the issue is
/// is checked when it is sent; the status list is `Jira::transitions`.
pub fn propose_transition(
    conn: &Connection,
    key: &str,
    to: &str,
    created_by: &str,
    now: i64,
) -> Result<i64, Error> {
    let key = key.trim().to_uppercase();
    let (summary, status): (String, String) = conn
        .query_row(
            "SELECT summary, COALESCE(status,'') FROM jira_issues WHERE key=?1",
            [&key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(other)?
        .ok_or_else(|| Error::Other(format!("Katniss holds no issue {key}")))?;
    let to = to.trim();
    if to.is_empty() {
        return Err(Error::Other("name the status to move it to".into()));
    }
    if to.eq_ignore_ascii_case(&status) {
        return Err(Error::Other(format!("{key} is already {status}")));
    }
    let (id, _) = integ::propose(
        conn,
        &NewPending {
            integration: INTEGRATION,
            kind: "transition",
            title: &format!("Move {key} to {to}"),
            preview: &format!(
                "**Move {key}** \u{2014} {summary}\n\n- **Status**: {status} \u{2192} {to}\n"
            ),
            payload: json!({"key": key, "to_name": to, "from": status}),
            created_by,
            todo_id: todo_of(conn, &key),
            dedupe: None,
        },
        now,
    )
    .map_err(other)?;
    let a = integ::get(conn, id).map_err(other)?;
    integ::mirror_to_inbox(conn, &a, now).map_err(other)?;
    Ok(id)
}

/// Jira's own field shapes for the changes.
pub fn field_payload(jira: &Jira, changes: &Map<String, Value>) -> Value {
    let mut f = Map::new();
    let mut tracking = Map::new();
    for (field, v) in changes {
        match field.as_str() {
            "summary" => {
                f.insert("summary".into(), v.clone());
            }
            "description" => {
                f.insert(
                    "description".into(),
                    v.as_str().map_or(Value::Null, text_to_adf),
                );
            }
            "priority" => {
                f.insert("priority".into(), json!({"name": v}));
            }
            "labels" => {
                f.insert("labels".into(), v.clone());
            }
            "story_points" => {
                f.insert(jira.story_points_field().to_string(), v.clone());
            }
            "original_estimate" => {
                tracking.insert(
                    "originalEstimate".into(),
                    json!(estimate_text(v.as_i64().unwrap_or(0))),
                );
            }
            "remaining_estimate" => {
                tracking.insert(
                    "remainingEstimate".into(),
                    json!(estimate_text(v.as_i64().unwrap_or(0))),
                );
            }
            _ => {
                f.insert("duedate".into(), v.clone());
            }
        }
    }
    if !tracking.is_empty() {
        f.insert("timetracking".into(), Value::Object(tracking));
    }
    Value::Object(f)
}

fn refresh(conn: &Connection, jira: &Jira, key: &str, now: i64) -> Result<(), String> {
    let fresh = jira.issue(key).map_err(|e| e.to_string())?;
    let in_queue: i64 = conn
        .query_row(
            "SELECT in_queue FROM jira_issues WHERE key=?1",
            [key],
            |r| r.get(0),
        )
        .unwrap_or(1);
    upsert_issue(conn, &fresh, in_queue == 1, None, now).map_err(|e| e.to_string())?;
    if let Some(todo) = todo_of(conn, key) {
        conn.execute(
            "UPDATE todos SET text=?2, due=?3, source_label=?4 WHERE id=?1",
            params![
                todo,
                redact(&format!("{key} {}", fresh.summary))
                    .text
                    .chars()
                    .take(400)
                    .collect::<String>(),
                fresh.due,
                format!("Jira \u{b7} {}", fresh.status)
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Sends a confirmed `jira_update`. Refuses (the action stays pending, with the reason) when Jira no longer has the
/// values the edit started from.
pub fn send_update(
    conn: &Connection,
    jira: &Jira,
    c: &Confirmed,
    now: i64,
) -> Result<Value, String> {
    let a = &c.action;
    let key = a.payload["key"].as_str().unwrap_or_default();
    let changes = a.payload["changes"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let before = a.payload["before"].as_object().cloned().unwrap_or_default();
    let current = jira.issue(key).map_err(|e| e.to_string())?;
    for (field, was) in &before {
        let now_v = issue_value(&current, field);
        if !same(field, &now_v, was) {
            return Err(format!(
                "{} was changed in Jira meanwhile (it is now {}, you started from {}): discard this and edit again",
                label_of(field),
                show(field, &now_v),
                show(field, was)
            ));
        }
    }
    jira.update_fields(c, key, &field_payload(jira, &changes))
        .map_err(|e| e.to_string())?;
    refresh(conn, jira, key, now)?;
    Ok(json!({"changed": changes.keys().collect::<Vec<_>>()}))
}

/// Sends a confirmed `transition` by status name (or, for the older "done" kind, to whichever Done status Jira offers).
pub fn send_transition(
    conn: &Connection,
    jira: &Jira,
    c: &Confirmed,
    now: i64,
) -> Result<Value, String> {
    let a = &c.action;
    let key = a.payload["key"].as_str().unwrap_or_default();
    let ts = jira.transitions(key).map_err(|e| e.to_string())?;
    let pick = if let Some(name) = a.payload["to_name"].as_str() {
        ts.iter()
            .find(|t| t.to_name.eq_ignore_ascii_case(name) || t.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                format!(
                    "Jira doesn't offer {name:?} from where {key} is now (it offers: {})",
                    ts.iter()
                        .map(|t| t.to_name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?
    } else {
        let done: Vec<_> = ts.iter().filter(|t| t.to_category == "done").collect();
        done.iter()
            .find(|t| {
                ["done", "closed", "resolved", "complete", "completed"]
                    .contains(&t.to_name.to_lowercase().as_str())
            })
            .or(done.first())
            .copied()
            .ok_or_else(|| format!("{key} has no move to a Done status from where it is"))?
    };
    jira.transition(c, key, &pick.id)
        .map_err(|e| e.to_string())?;
    refresh(conn, jira, key, now)?;
    Ok(json!({"moved_to": pick.to_name}))
}
