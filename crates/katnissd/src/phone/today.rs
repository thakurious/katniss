//! Today on the phone (A33.1 scenario 9, A33.15 step 4, canvas board "Today"): the brief as one card, four tiles, what comes
//! next, and what is due. Everything is what Katniss holds on this laptop; there is **no calendar** (D23), so "Next" is not
//! meetings but what is going on or waits for the person now: a recording or a call in progress, the running timer, her
//! questions and what a coding thread finished since they last looked, a countdown timer, drafts a routine is holding.
//! Nothing here is invented: a tile whose data isn't there (no Jira rows, no routines) is not drawn, and a number is a count of
//! rows. The strings go through the redaction of every phone reply (`phone::call`).
//!
//! Wire (`design/system/08-views-phone.md`): `{headline, ts, tiles:[{value, label, note?:{text, tone}}],
//! next:[{id, kind, title, icon, at?|note?, open?}], due:[{id, title, status, key?}], more_due?}`; a row is one line with at most
//! its icon or glyph and one accessory (the time, or a few words), a status glyph instead of a status word.

use std::sync::Arc;
use std::time::Duration;

use rusqlite::params;
use serde_json::{json, Map, Value};

use super::view;
use crate::state::{now, Daemon};

/// Rows of "Due today" and "Next" the card shows (the rest are a count: the screen is a brief, not a list).
const DUE_ROWS: usize = 8;
const NEXT_ROWS: usize = 6;

/// `2 h 05`, `35 min`, `0 min`: the canvas's way of saying a stretch of work.
pub fn worked(secs: i64) -> String {
    let m = secs.max(0) / 60;
    if m < 60 {
        format!("{m} min")
    } else {
        format!("{} h {:02}", m / 60, m % 60)
    }
}

fn word(n: i64) -> String {
    match n {
        0 => "no".into(),
        1 => "one".into(),
        2 => "two".into(),
        3 => "three".into(),
        4 => "four".into(),
        5 => "five".into(),
        6 => "six".into(),
        7 => "seven".into(),
        8 => "eight".into(),
        9 => "nine".into(),
        n => n.to_string(),
    }
}

fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{} {}", word(n), if n == 1 { one } else { many })
}

/// The brief in one sentence, from counts (sentence case, ends with a full stop).
pub struct Counts {
    pub due: i64,
    pub overdue: i64,
    pub jira_open: Option<i64>,
    pub jira_overdue: i64,
    pub needs_you: i64,
    pub recording: bool,
}

pub fn headline(c: &Counts) -> String {
    let mut parts: Vec<String> = Vec::new();
    if c.recording {
        parts.push("a recording is running".into());
    }
    match (c.due, c.overdue) {
        (0, _) => {}
        (n, 0) => parts.push(format!("{} due today", plural(n, "todo", "todos"))),
        (n, o) => parts.push(format!(
            "{} due or late, {} overdue",
            plural(n, "todo", "todos"),
            word(o)
        )),
    }
    if let Some(n) = c.jira_open.filter(|n| *n > 0) {
        let late = if c.jira_overdue > 0 {
            format!(", {} overdue", word(c.jira_overdue))
        } else {
            String::new()
        };
        parts.push(format!(
            "{} open{late}",
            plural(n, "Jira task", "Jira tasks")
        ));
    }
    if c.needs_you > 0 {
        parts.push(format!(
            "{} {} you",
            word(c.needs_you),
            if c.needs_you == 1 { "needs" } else { "need" }
        ));
    }
    if parts.is_empty() {
        return "Nothing is due and nothing needs you.".into();
    }
    let last = parts.pop().unwrap_or_default();
    let mut s = if parts.is_empty() {
        last
    } else {
        format!("{} and {last}", parts.join(", "))
    };
    if let Some(f) = s.get(..1) {
        s = f.to_uppercase() + &s[1..];
    }
    s.push('.');
    s
}

/// One line: a row never runs past 80 characters.
fn clip(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= 80 {
        return one;
    }
    format!("{}…", one.chars().take(79).collect::<String>().trim_end())
}

fn count(d: &Daemon, sql: &str, args: impl rusqlite::Params) -> i64 {
    d.db()
        .query_row(sql, args, |r| r.get::<_, Option<i64>>(0))
        .ok()
        .flatten()
        .unwrap_or(0)
}

/// Panel countdown timers that are running, soonest first: `(label, ends_at in seconds)`. The panel may not be there
/// (or slow): then there are none, and nothing waits for it for more than a moment.
fn countdowns() -> Vec<(String, f64)> {
    let Ok(mut link) = katniss_panel_link::Link::connect(
        &katniss_panel_link::socket_path(),
        Duration::from_millis(400),
    ) else {
        return Vec::new();
    };
    let Ok(r) = link.call("timer_list", json!({})) else {
        return Vec::new();
    };
    let mut v: Vec<(String, f64)> = r["timers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["state"] == json!("running"))
        .filter_map(|t| {
            Some((
                t["label"].as_str().unwrap_or("").trim().to_string(),
                t["ends_at"].as_f64()?,
            ))
        })
        .collect();
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    v
}

pub fn today(d: &Arc<Daemon>) -> Value {
    let t = now();
    let day = d.clock.day_key(t);

    // Todos due today or late, overdue first (oldest due first), then today's, in the order they were made.
    let mut p = Map::new();
    p.insert("status".into(), json!("open"));
    p.insert("limit".into(), json!(500));
    let all = crate::ops::todo_list(d, &p).unwrap_or_else(|_| json!({}));
    let mut due: Vec<&Value> = all["todos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| {
            x["due"]
                .as_str()
                .is_some_and(|due| !due.is_empty() && due <= day.as_str())
        })
        .collect();
    due.sort_by(|a, b| {
        (a["due"].as_str(), a["todo"].as_i64()).cmp(&(b["due"].as_str(), b["todo"].as_i64()))
    });
    let overdue = due
        .iter()
        .filter(|x| x["due"].as_str().is_some_and(|due| due < day.as_str()))
        .count() as i64;

    let (running, logged) = {
        let conn = d.db();
        let running = katniss_core::worklog::running(&conn).ok().flatten();
        let logged: i64 = katniss_core::worklog::for_days(&conn, &day, &day)
            .map(|rows| rows.iter().map(|(e, _)| e.seconds_at(t)).sum())
            .unwrap_or(0);
        (running, logged)
    };
    let running_todo = running.as_ref().map(|e| e.todo_id);
    let due_rows: Vec<Value> = due
        .iter()
        .take(DUE_ROWS)
        .map(|x| {
            let id = x["todo"].as_i64().unwrap_or(0);
            let mut r = json!({"id": format!("t{id}"), "title": clip(x["text"].as_str().unwrap_or("")),
                "status": if running_todo == Some(id) { "running" } else if x["due"].as_str().is_some_and(|due| due < day.as_str()) { "overdue" } else { "todo" }});
            if let Some(k) = x["jira"].as_str().filter(|k| !k.is_empty()) {
                r["key"] = json!(k);
            }
            r
        })
        .collect();

    let jira_rows = count(d, "SELECT COUNT(*) FROM jira_issues", []);
    let (jira_open, jira_overdue) = if jira_rows > 0 {
        (
            Some(count(
                d,
                "SELECT COUNT(*) FROM jira_issues WHERE assignee_me = 1 AND COALESCE(status_category, '') <> 'done'",
                [],
            )),
            count(
                d,
                "SELECT COUNT(*) FROM jira_issues WHERE assignee_me = 1 AND COALESCE(status_category, '') <> 'done' AND due IS NOT NULL AND due <> '' AND due < ?1",
                params![day],
            ),
        )
    } else {
        (None, 0)
    };
    let routines_known = count(
        d,
        "SELECT COUNT(*) FROM routines WHERE state <> 'removed'",
        [],
    );
    let routines_live = count(d, "SELECT COUNT(*) FROM routines WHERE state = 'live'", []);

    let attention = view::attention(d);
    let recording = crate::capture::get().status()["recording"].clone();
    let recording = recording.is_object().then_some(recording);

    // ---- Next: what is going on or waiting now (no calendar, D23), at most NEXT_ROWS rows.
    let mut next: Vec<Value> = Vec::new();
    if let Some(r) = &recording {
        let name = r["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .unwrap_or("a call");
        next.push(json!({"id": "recording", "kind": "recording", "icon": "mic",
            "title": clip(&format!("Recording: {name}")), "at": r["started_at"].as_i64().unwrap_or(t) * 1000}));
    }
    if let Some(e) = &running {
        let text: String = d
            .db()
            .query_row("SELECT text FROM todos WHERE id = ?1", [e.todo_id], |r| {
                r.get(0)
            })
            .unwrap_or_default();
        next.push(json!({"id": "timer", "kind": "timer", "icon": "clock",
            "title": clip(&format!("Timer on {text}")), "note": format!("{} so far", worked(e.seconds_at(t)))}));
    }
    // Her questions (a routine's, one a thread asked) first, then what a coding thread finished and not yet looked at.
    for kind in ["question", "attention", "done"] {
        for it in attention.iter().filter(|i| i["kind"] == json!(kind)) {
            // A question reads as her question (the routine's name is the accessory); a finish as the thread's name.
            let title = if kind == "done" {
                &it["title"]
            } else {
                &it["headline"]
            };
            next.push(json!({"id": it["id"], "kind": kind, "icon": "inbox", "title": clip(title.as_str().unwrap_or("")),
                "note": if kind == "done" { Value::from("finished") } else { it["source"].clone() }, "open": it["id"]}));
        }
    }
    for (label, ends) in countdowns() {
        let left = ends - t as f64;
        if left > -60.0 {
            next.push(json!({"id": "countdown", "kind": "countdown", "icon": "clock",
                "title": if label.is_empty() { "Timer".to_string() } else { label }, "at": (ends * 1000.0) as i64}));
        }
    }
    // Drafts a routine holds for the person's yes.
    let held: Vec<(String, i64)> = d
        .db()
        .prepare("SELECT r.name, COUNT(*) FROM routine_events e JOIN routines r ON r.id = e.routine WHERE e.kind = 'drafted' AND e.state = 'open' AND e.rehearsal = 0 GROUP BY r.id ORDER BY MAX(e.at) DESC")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    for (name, n) in held {
        next.push(
            json!({"id": format!("drafts:{name}"), "kind": "drafts", "icon": "archive",
            "title": clip(&format!("{name} has {} to look at", plural(n, "draft", "drafts")))}),
        );
    }
    next.truncate(NEXT_ROWS);

    // ---- the tiles of the canvas (a tile with no data behind it is not drawn).
    let mut tiles = vec![json!({"value": worked(logged), "label": "logged today"})];
    if let Some(n) = jira_open {
        let mut x = json!({"value": n.to_string(), "label": "Jira, open"});
        if jira_overdue > 0 {
            x["note"] = json!({"text": format!("{jira_overdue} overdue"), "tone": "warning"});
        }
        tiles.push(x);
    }
    let mut x = json!({"value": due.len().to_string(), "label": "todos due"});
    if overdue > 0 {
        x["note"] = json!({"text": format!("{overdue} overdue"), "tone": "warning"});
    }
    tiles.push(x);
    if routines_known > 0 {
        tiles.push(json!({"value": routines_live.to_string(), "label": "routines running"}));
    }

    let mut out = json!({
        "headline": headline(&Counts {
            due: due.len() as i64, overdue, jira_open, jira_overdue,
            needs_you: attention
                .iter()
                .filter(|i| matches!(i["kind"].as_str(), Some("question" | "attention")))
                .count() as i64, recording: recording.is_some(),
        }),
        "ts": t * 1000, "tiles": tiles, "next": next, "due": due_rows,
    });
    if due.len() > DUE_ROWS {
        out["more_due"] = json!(due.len() - DUE_ROWS);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_said_like_the_canvas() {
        assert_eq!(worked(0), "0 min");
        assert_eq!(worked(35 * 60), "35 min");
        assert_eq!(worked(4 * 3600 + 20 * 60), "4 h 20");
        assert_eq!(worked(3600 + 5 * 60), "1 h 05");
        assert_eq!(worked(-5), "0 min");
    }

    #[test]
    fn the_headline_is_one_sentence_of_what_is_so() {
        let c = |due, overdue, jira: Option<i64>, jo, needs, rec| Counts {
            due,
            overdue,
            jira_open: jira,
            jira_overdue: jo,
            needs_you: needs,
            recording: rec,
        };
        assert_eq!(
            headline(&c(0, 0, None, 0, 0, false)),
            "Nothing is due and nothing needs you."
        );
        assert_eq!(
            headline(&c(3, 0, Some(5), 1, 2, false)),
            "Three todos due today, five Jira tasks open, one overdue and two need you."
        );
        assert_eq!(
            headline(&c(1, 1, None, 0, 1, true)),
            "A recording is running, one todo due or late, one overdue and one needs you."
        );
        assert_eq!(
            headline(&c(0, 0, Some(0), 0, 0, false)),
            "Nothing is due and nothing needs you."
        );
    }
}
