//! What Trowel draws for time on todos (D22): the capsule and actions on a todo's row, the time block in its
//! preview, the Work log view (rows by day, an entry's preview and form), the "log time" form and the Island's
//! timer. Pure functions over the JSON the daemon's `todo_*` and `time_*` ops return.

use almanac_core::worklog::short;
use serde_json::{json, Value};

use crate::trowel_ext::day_label;

fn clock(secs: i64) -> String {
    let secs = secs.max(0);
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

/// The capsule on a todo's row: "Timing" (accent) while its timer runs, else what it has taken so far.
pub fn row_capsule(t: &Value) -> Option<Value> {
    if t["time"]["running_since"].is_i64() {
        return Some(json!({"text": "● Timing", "tone": "accent"}));
    }
    let total = t["time"]["total"].as_i64().unwrap_or(0);
    (total >= 60).then(|| json!({"text": short(total), "tone": "muted"}))
}

/// The two actions a todo you can work on gets: the timer and "log time".
pub fn row_actions(t: &Value) -> Vec<Value> {
    if !matches!(t["status"].as_str(), Some("open" | "waiting")) {
        return Vec::new();
    }
    let timing = t["time"]["running_since"].is_i64();
    let mut timer = json!({"id": "timer", "label": if timing { "Stop the timer…" } else { "Start the timer" }, "keys": "ctrl+t"});
    // Stopping asks what was done first: a form.
    if timing {
        timer["opens"] = json!("form");
    }
    vec![
        timer,
        json!({"id": "log-time", "label": "Log time…", "keys": "ctrl+l", "opens": "form"}),
    ]
}

/// The properties a todo's preview gets: how long it has taken, and today's share.
pub fn preview_props(t: &Value) -> Vec<Value> {
    let (total, today) = (
        t["time"]["total"].as_i64().unwrap_or(0),
        t["time"]["today"].as_i64().unwrap_or(0),
    );
    if t["time"]["running_since"].is_i64() {
        let mut p = json!({"label": "Time", "value": format!("Timing now · {} in all", short(total)), "tone": "accent"});
        if today > 0 {
            p["note"] = json!(format!("{} today", short(today)));
        }
        return vec![p];
    }
    if total < 60 {
        return Vec::new();
    }
    let mut p = json!({"label": "Time", "value": format!("{} in all", short(total))});
    if today >= 60 {
        p["note"] = json!(format!("{} today", short(today)));
    }
    vec![p]
}

/// The form to log time by hand on a todo (or, with `stop`, the note that goes with stopping the timer).
pub fn log_form(todo_text: &str, today: &str, stop: bool) -> Value {
    let mut fields = Vec::new();
    if !stop {
        fields.push(json!({"id": "duration", "label": "How long (1h 30m, 45m)", "kind": "text", "required": true, "value": ""}));
        fields.push(json!({"id": "day", "label": "Day", "kind": "date", "value": today}));
    }
    fields.push(json!({"id": "note", "label": if stop { "What did you do? (optional)" } else { "What did you do?" },
                       "kind": "multiline", "value": ""}));
    json!({"type": "form", "title": todo_text, "fields": fields,
           "submit": {"id": if stop { "stop-save" } else { "log-save" },
                      "label": if stop { "Stop and save" } else { "Log time" }, "keys": "ctrl+enter"}})
}

/// The form for an entry that is already logged.
pub fn entry_form(e: &Value) -> Value {
    let secs = e["seconds"].as_i64().unwrap_or(0);
    // `1h 30m`, the way it is typed back.
    let typed = {
        let (h, m) = (secs / 3600, secs / 60 % 60);
        match (h, m) {
            (0, m) => format!("{m}m"),
            (h, 0) => format!("{h}h"),
            (h, m) => format!("{h}h {m}m"),
        }
    };
    json!({"type": "form", "title": e["todo_text"].as_str().unwrap_or(""), "fields": [
        {"id": "duration", "label": "How long (1h 30m, 45m)", "kind": "text", "required": true, "value": typed},
        {"id": "day", "label": "Day", "kind": "date", "value": e["day"].as_str().unwrap_or("")},
        {"id": "note", "label": "What did you do?", "kind": "multiline", "value": e["note"].as_str().unwrap_or("")}
    ], "submit": {"id": "entry-save", "label": "Save", "keys": "ctrl+enter"}})
}

fn when(e: &Value) -> Option<String> {
    use chrono::TimeZone;
    let t = |ts: i64| {
        chrono::Local
            .timestamp_opt(ts, 0)
            .single()
            .map(|d| d.format("%H:%M").to_string())
    };
    match (
        e["started_at"].as_i64().and_then(t),
        e["ended_at"].as_i64().and_then(t),
    ) {
        (Some(a), Some(b)) => Some(format!("{a}–{b}")),
        (Some(a), None) => Some(format!("since {a}")),
        _ => None,
    }
}

fn why_stopped(e: &Value) -> Option<&'static str> {
    match e["auto_stopped"].as_str() {
        Some("idle") => Some("stopped when you went away"),
        Some("sleep") => Some("stopped when the laptop slept"),
        _ => None,
    }
}

/// One work-log entry's row. `group` is the day's heading with its total.
pub fn entry_row(e: &Value, group: &str) -> Value {
    let running = e["running"] == json!(true);
    let secs = e["seconds"].as_i64().unwrap_or(0);
    let capsule = if running {
        json!({"text": format!("● {}", clock(secs)), "tone": "accent"})
    } else {
        json!({"text": short(secs), "tone": "muted"})
    };
    let mut sub: Vec<String> = Vec::new();
    match e["note"].as_str() {
        Some(n) => sub.push(n.lines().next().unwrap_or("").to_string()),
        None => sub.push("no note yet".into()),
    }
    if let Some(w) = why_stopped(e) {
        sub.push(w.into());
    }
    let actions = if running {
        json!([{"id": "stop", "label": "Stop the timer", "keys": "enter"}])
    } else {
        json!([{"id": "edit", "label": "Edit", "keys": "enter", "opens": "form"},
               {"id": "delete", "label": "Delete", "keys": "ctrl+delete", "style": "destructive"}])
    };
    json!({"id": format!("w|{}", e["entry"]), "title": e["todo_text"].as_str().unwrap_or(""),
           "subtitle": sub.join(" · "), "icon": "timer",
           "group": group, "accessories": [capsule], "actions": actions})
}

/// The Work log's rows for `entries` (newest day first), each day headed by its total.
pub fn log_rows(entries: &[Value], today: &str) -> Vec<Value> {
    let mut totals: Vec<(String, i64)> = Vec::new();
    for e in entries {
        let d = e["day"].as_str().unwrap_or("").to_string();
        let s = e["seconds"].as_i64().unwrap_or(0);
        match totals.iter_mut().find(|(k, _)| *k == d) {
            Some((_, t)) => *t += s,
            None => totals.push((d, s)),
        }
    }
    entries
        .iter()
        .map(|e| {
            let d = e["day"].as_str().unwrap_or("");
            let total = totals.iter().find(|(k, _)| k == d).map_or(0, |(_, t)| *t);
            entry_row(e, &format!("{} · {}", day_label(d, today), short(total)))
        })
        .collect()
}

/// An entry's preview: the todo as the title, then when, how long, and the note.
pub fn entry_preview(e: &Value, today: &str) -> Value {
    let secs = e["seconds"].as_i64().unwrap_or(0);
    let mut props = vec![
        json!({"label": "Day", "value": day_label(e["day"].as_str().unwrap_or(""), today)}),
        json!({"label": "Time", "value": if e["running"] == json!(true) { format!("Timing now · {}", short(secs)) } else { short(secs) },
               "tone": if e["running"] == json!(true) { "accent" } else { "muted" }}),
    ];
    if let Some(w) = when(e) {
        props.push(json!({"label": "Between", "value": w}));
    }
    if let Some(w) = why_stopped(e) {
        props.push(json!({"label": "Ended", "value": w, "tone": "warn"}));
    }
    props.push(json!({"label": "How", "value": match e["source"].as_str() {
        Some("timer") => "Timer", Some("jira") => "From Jira", _ => "Typed" }}));
    json!({"type": "markdown", "title": e["todo_text"].as_str().unwrap_or(""), "properties": props,
           "markdown": e["note"].as_str().unwrap_or("*No note. Press ↵ to say what you did.*")})
}

/// The Island's timer while one runs: "● 12:34 Write the royalty scope" with Stop. `running` is `time_running`'s entry.
pub fn timer_activity(running: &Value, now: i64) -> Option<Value> {
    let e = running.as_object()?;
    let secs = (now - e["started_at"].as_i64().unwrap_or(now)).max(0);
    Some(json!({
        "id": "almanac-timer", "icon": "timer", "priority": 70,
        "title": format!("● {} {}", clock(secs), e["todo_text"].as_str().unwrap_or("")),
        "subtitle": "timer · Stop logs it to the day's work log",
        "actions": [{"id": "stop", "label": "Stop"}],
        "ttl": 15
    }))
}

/// What the Island says after a stop: what was logged, and a button to add the note (the daily log's "what did you do").
pub fn logged_notice(entry: &Value, why: Option<&str>) -> Value {
    let secs = entry["seconds"].as_i64().unwrap_or(0);
    let title = match why {
        Some(w) => format!("{w}: {} logged", short(secs)),
        None => format!("{} logged", short(secs)),
    };
    json!({
        "id": "almanac-timer-logged", "icon": "timer", "priority": 60, "title": title,
        "subtitle": entry["todo_text"].as_str().unwrap_or(""), "ttl": 20,
        "actions": [{"id": "note", "label": "Add a note",
                     "opens": {"ext": crate::trowel_ext::EXT_ID, "view_id": "worklog",
                               "params": {"entry": entry["entry"].clone()}}}]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(extra: Value) -> Value {
        let mut t = json!({"todo": 4, "text": "Write the scope", "status": "open",
                           "time": {"total": 0, "today": 0, "running_since": null}});
        for (k, v) in extra.as_object().unwrap() {
            t[k] = v.clone();
        }
        t
    }

    #[test]
    fn a_row_says_it_is_being_timed_or_what_it_has_taken() {
        assert_eq!(row_capsule(&todo(json!({}))), None);
        assert_eq!(
            row_capsule(&todo(
                json!({"time": {"total": 30, "today": 30, "running_since": null}})
            )),
            None
        );
        assert_eq!(
            row_capsule(&todo(
                json!({"time": {"total": 7800, "today": 600, "running_since": null}})
            )),
            Some(json!({"text": "2 h 10 m", "tone": "muted"}))
        );
        assert_eq!(
            row_capsule(&todo(
                json!({"time": {"total": 100, "today": 100, "running_since": 5}})
            )),
            Some(json!({"text": "● Timing", "tone": "accent"}))
        );
    }

    #[test]
    fn only_work_in_progress_can_be_timed_and_the_action_follows_the_timer() {
        let open = row_actions(&todo(json!({})));
        assert_eq!(open[0]["label"], "Start the timer");
        assert_eq!(open[1]["id"], "log-time");
        let on = row_actions(&todo(
            json!({"time": {"total": 0, "today": 0, "running_since": 1}}),
        ));
        assert_eq!(on[0]["label"], "Stop the timer…");
        for status in ["done", "suggested", "dropped"] {
            assert!(
                row_actions(&todo(json!({"status": status}))).is_empty(),
                "{status}"
            );
        }
    }

    #[test]
    fn the_preview_adds_a_time_line_only_when_there_is_time() {
        assert!(preview_props(&todo(json!({}))).is_empty());
        let p = preview_props(&todo(
            json!({"time": {"total": 9000, "today": 1800, "running_since": null}}),
        ));
        assert_eq!(
            (p[0]["value"].clone(), p[0]["note"].clone()),
            (json!("2 h 30 m in all"), json!("30 m today"))
        );
        let p = preview_props(&todo(
            json!({"time": {"total": 9000, "today": 0, "running_since": 3}}),
        ));
        assert_eq!(p[0]["tone"], "accent");
    }

    #[test]
    fn the_forms_ask_for_a_length_a_day_and_what_was_done() {
        let f = log_form("Write the scope", "2026-11-25", false);
        let ids: Vec<&str> = f["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["duration", "day", "note"]);
        assert_eq!(f["fields"][1]["value"], "2026-11-25");
        assert_eq!(f["submit"]["id"], "log-save");
        let stop = log_form("Write the scope", "2026-11-25", true);
        assert_eq!(stop["fields"].as_array().unwrap().len(), 1);
        assert_eq!(stop["submit"]["id"], "stop-save");
        let e = entry_form(
            &json!({"seconds": 5400, "day": "2026-11-24", "note": "scoping", "todo_text": "x"}),
        );
        assert_eq!(
            (
                e["fields"][0]["value"].clone(),
                e["fields"][2]["value"].clone()
            ),
            (json!("1h 30m"), json!("scoping"))
        );
        assert_eq!(
            entry_form(&json!({"seconds": 2700}))["fields"][0]["value"],
            "45m"
        );
        assert_eq!(
            entry_form(&json!({"seconds": 7200}))["fields"][0]["value"],
            "2h"
        );
    }

    #[test]
    fn the_log_groups_by_day_with_totals_and_says_when_it_was_cut_short() {
        let e = |id: i64, day: &str, secs: i64, extra: Value| {
            let mut v = json!({"entry": id, "todo": 1, "todo_text": "Write the scope", "day": day, "seconds": secs,
                               "running": false, "source": "manual", "note": null, "auto_stopped": null});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let rows = log_rows(
            &[
                e(1, "2026-11-25", 5400, json!({"note": "scoping\nmore"})),
                e(2, "2026-11-25", 1800, json!({"auto_stopped": "idle"})),
                e(3, "2026-11-24", 600, json!({})),
            ],
            "2026-11-25",
        );
        assert_eq!(rows[0]["group"], "Today · 2 h");
        assert_eq!(rows[2]["group"], "Yesterday · 10 m");
        assert_eq!(rows[0]["subtitle"], "scoping");
        assert_eq!(
            rows[1]["subtitle"],
            "no note yet · stopped when you went away"
        );
        assert_eq!(rows[0]["accessories"][0]["text"], "1 h 30 m");
        assert_eq!(rows[0]["actions"][1]["id"], "delete");
        let running = entry_row(
            &e(
                4,
                "2026-11-25",
                754,
                json!({"running": true, "source": "timer"}),
            ),
            "Today",
        );
        assert_eq!(running["accessories"][0]["text"], "● 12:34");
        assert_eq!(running["actions"][0]["id"], "stop");
    }

    #[test]
    fn the_island_shows_the_timer_and_offers_a_note_after_a_stop() {
        assert!(timer_activity(&Value::Null, 100).is_none());
        let a = timer_activity(
            &json!({"started_at": 100, "todo_text": "Write the scope"}),
            100 + 3725,
        )
        .unwrap();
        assert_eq!(a["title"], "● 1:02:05 Write the scope");
        assert_eq!(a["actions"][0]["id"], "stop");
        let n = logged_notice(
            &json!({"entry": 9, "seconds": 1500, "todo_text": "Write the scope"}),
            None,
        );
        assert_eq!(n["title"], "25 m logged");
        assert_eq!(n["actions"][0]["opens"]["view_id"], "worklog");
        assert_eq!(n["actions"][0]["opens"]["params"]["entry"], 9);
        let n = logged_notice(
            &json!({"entry": 9, "seconds": 1200, "todo_text": "x"}),
            Some("Timer stopped because you were away"),
        );
        assert_eq!(
            n["title"],
            "Timer stopped because you were away: 20 m logged"
        );
    }
}
