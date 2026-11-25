//! What Trowel's Todos view draws (PLAN A7.2): rows, the add row, forms and the preview text. Pure functions
//! over the JSON the daemon's `todo_*` ops return, so every layout rule is tested without a socket.

use chrono::NaiveDate;
use serde_json::{json, Value};

fn day(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

/// `Today`, `Tomorrow`, `Fri 28 Nov` (and `Fri 28 Nov 2027` for another year).
pub fn due_label(due: &str, today: &str) -> String {
    let (Some(d), Some(t)) = (day(due), day(today)) else {
        return due.to_string();
    };
    if d == t {
        "Today".into()
    } else if d == t + chrono::Duration::days(1) {
        "Tomorrow".into()
    } else if chrono::Datelike::year(&d) != chrono::Datelike::year(&t) {
        d.format("%a %-d %b %Y").to_string()
    } else {
        d.format("%a %-d %b").to_string()
    }
}

/// The capsules on a row, left to right: the Jira alias (blue), then the due date (warn when it has passed,
/// accent when it is today, muted otherwise; "Done" in ok once finished).
fn accessories(t: &Value, today: &str) -> Vec<Value> {
    let mut out = Vec::new();
    if t["jira_issue"].is_object() {
        // A Jira task shows Jira's own status, points and estimates (its done state is the status badge).
        out.extend(crate::trowel_jira::accessories(t));
    } else if let Some(j) = t["jira"].as_str() {
        out.push(json!({"text": j, "tone": "blue"}));
    }
    // A Jira row says its time in the subtitle; only a running timer is worth a capsule there.
    if let Some(c) = crate::trowel_worklog::row_capsule(t)
        .filter(|_| !t["jira_issue"].is_object() || t["time"]["running_since"].is_i64())
    {
        out.push(c);
    }
    if t["status"] == "done" && !t["jira_issue"].is_object() {
        out.push(json!({"text": "Done", "tone": "ok"}));
    } else if let Some(due) = t["due"].as_str() {
        let (d, t0) = (day(due), day(today));
        let tone = match (d, t0) {
            (Some(d), Some(t)) if d < t => "warn",
            (Some(d), Some(t)) if d == t => "accent",
            _ => "muted",
        };
        out.push(json!({"text": due_label(due, today), "tone": tone}));
    }
    out
}

fn subtitle(t: &Value) -> String {
    // A Jira task's own line: its status is already a capsule, so the time and labels fill it.
    if t["jira_issue"].is_object() && t["owner"].as_str().is_none_or(|o| o == "me") {
        return crate::trowel_jira::detail(t);
    }
    let mut s: Vec<String> = Vec::new();
    if let Some(p) = t["project"].as_str() {
        s.push(p.to_string());
    }
    if let Some(l) = t["source_label"].as_str() {
        s.push(l.to_string());
    }
    if t["owner"].as_str().is_some_and(|o| o != "me") {
        let w = if t["status"] == "waiting" {
            "waiting on"
        } else {
            "for"
        };
        s.push(format!("{w} {}", t["owner"].as_str().unwrap_or("")));
    }
    let also: Vec<&str> = t["also_in"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !also.is_empty() {
        s.push(format!("also in {}", also.join(", ")));
    }
    s.join(" · ")
}

fn actions(t: &Value) -> Vec<Value> {
    let has_source = matches!(t["source_kind"].as_str(), Some("session" | "meeting"));
    let mut a = Vec::new();
    match t["status"].as_str().unwrap_or("open") {
        "done" => {
            a.push(json!({"id": "reopen", "label": "Reopen", "keys": "enter"}));
            a.push(json!({"id": "copy", "label": "Copy the text"}));
        }
        "suggested" => {
            a.push(json!({"id": "accept", "label": "Add to my todos", "keys": "enter"}));
            if has_source {
                a.push(
                    json!({"id": "open-source", "label": "Open the session", "keys": "ctrl+enter"}),
                );
            }
            a.push(json!({"id": "edit", "label": "Edit first", "keys": "ctrl+e", "opens": "form"}));
            // Undoable from the toast: red, but no question first.
            a.push(json!({"id": "drop", "label": "Not a todo: dismiss", "keys": "ctrl+delete", "style": "destructive"}));
        }
        status => {
            a.push(json!({"id": "done", "label": "Mark done", "keys": "enter"}));
            if has_source {
                a.push(
                    json!({"id": "open-source", "label": "Open the source", "keys": "ctrl+enter"}),
                );
            }
            a.push(json!({"id": "edit", "label": "Edit", "keys": "ctrl+e", "opens": "form"}));
            a.extend(crate::trowel_worklog::row_actions(t));
            a.push(
                json!({"id": "snooze-tomorrow", "label": "Snooze to tomorrow", "keys": "ctrl+1"}),
            );
            a.push(json!({"id": "snooze-week", "label": "Snooze to next week", "keys": "ctrl+2"}));
            if status == "waiting" {
                a.push(json!({"id": "reopen", "label": "Back to open", "keys": "ctrl+3"}));
            } else {
                a.push(
                    json!({"id": "waiting", "label": "Waiting on someone else", "keys": "ctrl+3"}),
                );
            }
            a.push(json!({"id": "copy", "label": "Copy the text"}));
            a.push(json!({"id": "drop", "label": "Drop it", "keys": "ctrl+delete", "style": "destructive"}));
        }
    }
    a
}

/// A todo's row. `group` is chosen by the caller (due group, or the status for Done and Suggested).
pub fn todo_row(t: &Value, today: &str, group: &str) -> Value {
    let mut acts = actions(t);
    acts.extend(crate::trowel_jira::actions(t));
    let mut r = json!({
        "id": format!("t|{}", t["todo"]),
        "title": t["text"].as_str().unwrap_or(""),
        "subtitle": subtitle(t),
        "icon": if t["status"] == "done" { "checkcircle" } else { "circle" },
        "group": group,
        "accessories": accessories(t, today),
        "actions": acts,
    });
    if group == "Overdue" {
        r["group_tone"] = json!("warn");
    }
    r
}

/// The group a row sits in for a chip.
pub fn group_for(t: &Value, chip: &str) -> String {
    match (chip, t["status"].as_str().unwrap_or("")) {
        (_, "done") => "Done".into(),
        (_, "suggested") => "Suggested from your sessions".into(),
        (_, "waiting") if chip == "all" => "Waiting on others".into(),
        _ => t["bucket"].as_str().unwrap_or("No date").to_string(),
    }
}

/// `+ send invoice fri #ledger @ronan` typed in the field: a row that adds it, with capsules for what was understood
/// (`q` is the daemon's `todo_parse` answer).
pub fn add_row(typed: &str, q: &Value, today: &str) -> Value {
    let mut chips = Vec::new();
    if let Some(j) = q["jira"].as_str() {
        chips.push(json!({"text": j, "tone": "blue"}));
    }
    if let Some(p) = q["project"].as_str() {
        chips.push(json!({"text": p, "tone": "muted"}));
    }
    if let Some(o) = q["owner"].as_str() {
        chips.push(json!({"text": format!("for {o}"), "tone": "ok"}));
    }
    if let Some(d) = q["due"].as_str() {
        chips.push(json!({"text": due_label(d, today), "tone": "accent"}));
    }
    let words = q["text"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or(typed);
    json!({"id": format!("add|{typed}"), "title": words, "subtitle": "↵ adds it and clears the field for the next one",
           "icon": "circle", "group": "", "accessories": chips,
           "actions": [{"id": "add", "label": "Add todo", "keys": "enter"}]})
}

/// The preview of an add row: what was understood, in the same block a todo's own preview uses.
pub fn add_preview(typed: &str, q: &Value, today: &str) -> Value {
    let mut props = vec![
        json!({"label": "Due", "value": q["due"].as_str().map_or("No date".to_string(), |d| due_label(d, today)),
                                "tone": if q["due"].is_null() { "muted" } else { "accent" }}),
    ];
    props.push(json!({"label": "Project", "value": q["project"].as_str().unwrap_or("None")}));
    props.push(json!({"label": "Whose", "value": q["owner"].as_str().map_or("Mine".to_string(), |o| format!("{o}, waiting on them"))}));
    if let Some(j) = q["jira"].as_str() {
        props.push(json!({"label": "Jira", "value": j, "tone": "blue", "note": "alias"}));
    }
    json!({"type": "markdown", "title": q["text"].as_str().filter(|t| !t.is_empty()).unwrap_or(typed), "properties": props,
           "markdown": "Press **↵** to add it. Say it the way you would: a date at the end (`fri`, `tomorrow`, `+3d`, `next week`, `12 dec`), `#project`, `@person` (a todo you wait on), a ticket like `AD-77` (kept as an alias, never the name)."})
}

pub fn new_row() -> Value {
    json!({"id": "new", "title": "New todo", "subtitle": "Fill the form on the right, or type + and the todo here",
           "icon": "pin", "group": "", "actions": [{"id": "form", "label": "New todo", "keys": "enter", "opens": "form"}]})
}

/// The form for a new todo (`todo` = `None`) or an existing one; `projects` are `(id, name)`.
pub fn todo_form(todo: Option<&Value>, projects: &[(i64, String)]) -> Value {
    let get = |k: &str| todo.and_then(|t| t[k].as_str()).unwrap_or("").to_string();
    let project = todo
        .and_then(|t| t["project_id"].as_i64())
        .map(|p| p.to_string())
        .unwrap_or_default();
    let mut options = vec![json!({"id": "", "label": "No project"})];
    options.extend(
        projects
            .iter()
            .map(|(id, n)| json!({"id": id.to_string(), "label": n})),
    );
    json!({"type": "form", "fields": [
        {"id": "text", "label": "Todo", "kind": "text", "required": true, "value": get("text")},
        {"id": "due", "label": "Due", "kind": "date", "value": get("due")},
        {"id": "owner", "label": "Whose (blank = mine)", "kind": "text", "value": if get("owner") == "me" { String::new() } else { get("owner") }},
        {"id": "project", "label": "Project", "kind": "choice", "value": project, "options": options},
        {"id": "jira", "label": "Jira key (alias)", "kind": "text", "value": get("jira")},
        {"id": "notes", "label": "Notes", "kind": "multiline", "value": get("notes")}
    ], "submit": {"id": "save", "label": if todo.is_some() { "Save" } else { "Add todo" }, "keys": "ctrl+enter"}})
}

/// The preview of a todo row: its words as the title, a properties block (status, due, project, owner, Jira alias,
/// where it came from), then its notes.
pub fn todo_preview(t: &Value, today: &str) -> Value {
    let status = t["status"].as_str().unwrap_or("open");
    let mut props = vec![json!({"label": "Status", "value": match status {
        "done" => "Done", "waiting" => "Waiting on someone", "suggested" => "Suggested", _ => "Open"},
        "tone": if status == "done" { "ok" } else { "muted" }})];
    if let Some(due) = t["due"].as_str() {
        let parsed = day(due);
        let overdue = parsed.zip(day(today)).is_some_and(|(a, b)| a < b) && status != "done";
        let tone = if overdue {
            "warn"
        } else if due == today {
            "accent"
        } else {
            "muted"
        };
        let label = due_label(due, today);
        let mut p = json!({"label": "Due", "value": label, "tone": tone});
        // The full date beside a relative word ("Today · Mon 23 Nov").
        if let Some(full) = parsed
            .map(|x| x.format("%a %-d %b").to_string())
            .filter(|f| *f != label)
        {
            p["note"] = json!(full);
        }
        props.push(p);
    }
    if let Some(p) = t["project"].as_str() {
        props.push(json!({"label": "Project", "value": p}));
    }
    props.push(json!({"label": "Owner", "value": match t["owner"].as_str() { Some(o) if o != "me" => o, _ => "You" }}));
    if t["jira_issue"].is_object() {
        props.extend(crate::trowel_jira::preview_props(t));
    } else if let Some(j) = t["jira"].as_str() {
        props.push(json!({"label": "Jira", "value": j, "tone": "blue", "note": "alias"}));
    }
    props.extend(crate::trowel_worklog::preview_props(t));
    if let Some(l) = t["source_label"].as_str() {
        props.push(json!({"label": "From", "value": l}));
    }
    let mut body = String::new();
    if let Some(n) = t["notes"].as_str() {
        body.push_str(n);
    }
    let also: Vec<&str> = t["also_in"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !also.is_empty() {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&format!("Also mentioned in {}.", also.join(", ")));
    }
    json!({"type": "markdown", "title": t["text"].as_str().unwrap_or(""), "properties": props, "markdown": body})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(extra: Value) -> Value {
        let mut t = json!({"todo": 4, "text": "Send invoice to Ronan", "status": "open", "owner": "me", "due": "2026-11-27",
            "project": "ledger", "project_id": 1, "source_kind": "meeting", "source_label": "from Weekly sync",
            "jira": "AD-2404", "also_in": [], "bucket": "This week"});
        for (k, v) in extra.as_object().unwrap() {
            t[k] = v.clone();
        }
        t
    }

    #[test]
    fn due_dates_read_like_a_person_says_them() {
        assert_eq!(due_label("2026-11-23", "2026-11-23"), "Today");
        assert_eq!(due_label("2026-11-24", "2026-11-23"), "Tomorrow");
        assert_eq!(due_label("2026-11-27", "2026-11-23"), "Fri 27 Nov");
        assert_eq!(due_label("2027-01-04", "2026-11-23"), "Mon 4 Jan 2027");
    }

    #[test]
    fn a_row_has_a_ring_two_capsules_and_says_where_it_came_from() {
        let r = todo_row(&todo(json!({"due": "2026-11-20"})), "2026-11-23", "Overdue");
        assert_eq!(r["id"], "t|4");
        assert_eq!(r["icon"], "circle");
        assert_eq!(r["subtitle"], "ledger · from Weekly sync");
        assert_eq!(
            r["accessories"],
            json!([{"text": "AD-2404", "tone": "blue"}, {"text": "Fri 20 Nov", "tone": "warn"}])
        );
        assert_eq!(r["group_tone"], "warn");
        assert_eq!(
            r["actions"][0],
            json!({"id": "done", "label": "Mark done", "keys": "enter"})
        );
        let today = todo_row(
            &todo(json!({"due": "2026-11-23", "jira": null})),
            "2026-11-23",
            "Today",
        );
        assert_eq!(
            today["accessories"],
            json!([{"text": "Today", "tone": "accent"}])
        );
        assert!(today.get("group_tone").is_none());
        let later = todo_row(&todo(json!({})), "2026-11-23", "This week");
        assert_eq!(later["accessories"][1]["tone"], "muted");
        let nodate = todo_row(
            &todo(json!({"due": null, "jira": null})),
            "2026-11-23",
            "No date",
        );
        assert_eq!(nodate["accessories"], json!([]));
        let done = todo_row(&todo(json!({"status": "done"})), "2026-11-23", "Done");
        assert_eq!(done["icon"], "checkcircle");
        assert_eq!(
            done["accessories"][1],
            json!({"text": "Done", "tone": "ok"})
        );
    }

    #[test]
    fn each_status_offers_its_own_enter_action_and_the_number_keys_are_the_snoozes() {
        let first = |s: &str| {
            todo_row(&todo(json!({"status": s})), "2026-11-23", "g")["actions"][0]["id"].clone()
        };
        assert_eq!(first("open"), "done");
        assert_eq!(first("waiting"), "done");
        assert_eq!(first("done"), "reopen");
        assert_eq!(first("suggested"), "accept");
        let keys: Vec<(String, String)> = todo_row(&todo(json!({})), "2026-11-23", "g")["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| {
                Some((
                    a["id"].as_str()?.to_string(),
                    a["keys"].as_str()?.to_string(),
                ))
            })
            .collect();
        assert!(keys.contains(&("snooze-tomorrow".into(), "ctrl+1".into())));
        assert!(keys.contains(&("snooze-week".into(), "ctrl+2".into())));
        assert!(keys.contains(&("waiting".into(), "ctrl+3".into())));
        let waiting = todo_row(
            &todo(json!({"status": "waiting", "owner": "Ronan"})),
            "2026-11-23",
            "g",
        );
        assert!(waiting["subtitle"]
            .as_str()
            .unwrap()
            .contains("waiting on Ronan"));
        let manual = todo_row(&todo(json!({"source_kind": "manual"})), "2026-11-23", "g");
        assert!(!manual["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "open-source"));
    }

    #[test]
    fn duplicates_are_one_row_that_says_where_else_it_was_mentioned() {
        let r = todo_row(
            &todo(json!({"also_in": ["Weekly sync", "the session “Fix”"]})),
            "2026-11-23",
            "g",
        );
        assert!(r["subtitle"]
            .as_str()
            .unwrap()
            .ends_with("also in Weekly sync, the session “Fix”"));
    }

    #[test]
    fn groups_follow_status_then_due() {
        assert_eq!(group_for(&todo(json!({"status": "done"})), "done"), "Done");
        assert_eq!(
            group_for(&todo(json!({"status": "suggested"})), "suggested"),
            "Suggested from your sessions"
        );
        assert_eq!(
            group_for(&todo(json!({"bucket": "Overdue"})), "open"),
            "Overdue"
        );
        assert_eq!(
            group_for(&todo(json!({"status": "waiting"})), "all"),
            "Waiting on others"
        );
    }

    #[test]
    fn the_add_row_shows_every_word_it_understood_as_a_capsule() {
        let q = json!({"text": "call the accountant AD-77", "due": "2026-11-27", "project": "ledger", "owner": "Ronan", "jira": "AD-77"});
        let r = add_row(
            "call the accountant fri #ledger @ronan AD-77",
            &q,
            "2026-11-23",
        );
        assert_eq!(r["title"], "call the accountant AD-77");
        assert_eq!(
            r["accessories"],
            json!([{"text": "AD-77", "tone": "blue"}, {"text": "ledger", "tone": "muted"}, {"text": "for Ronan", "tone": "ok"}, {"text": "Fri 27 Nov", "tone": "accent"}])
        );
        let p = add_preview("x", &q, "2026-11-23");
        assert_eq!(p["title"], "call the accountant AD-77");
        assert!(p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["label"] == "Whose" && x["value"] == "Ronan, waiting on them"));
        let plain = add_row(
            "think",
            &json!({"text": "think", "due": null}),
            "2026-11-23",
        );
        assert_eq!(plain["accessories"], json!([]));
        assert!(
            add_preview(
                "think",
                &json!({"text": "think", "due": null}),
                "2026-11-23"
            )["properties"][0]["value"]
                == "No date"
        );
    }

    #[test]
    fn the_form_carries_the_todos_values_and_a_project_choice() {
        let f = todo_form(
            Some(&todo(json!({}))),
            &[(1, "ledger".into()), (2, "zoe".into())],
        );
        let fields = f["fields"].as_array().unwrap();
        assert_eq!(fields[0]["value"], "Send invoice to Ronan");
        assert_eq!(fields[1]["kind"], "date");
        let project = fields.iter().find(|x| x["id"] == "project").unwrap();
        assert_eq!(project["value"], "1");
        assert_eq!(project["options"].as_array().unwrap().len(), 3);
        assert_eq!(f["submit"]["id"], "save");
        let blank = todo_form(None, &[]);
        assert_eq!(blank["fields"][0]["value"], "");
        assert_eq!(blank["submit"]["label"], "Add todo");
        assert_eq!(
            fields.iter().find(|x| x["id"] == "owner").unwrap()["value"],
            ""
        );
    }

    #[test]
    fn the_preview_is_a_title_and_a_properties_block_with_jira_as_an_alias() {
        let p = todo_preview(
            &todo(json!({"notes": "ask finance first", "also_in": ["Weekly sync"]})),
            "2026-11-23",
        );
        assert_eq!(p["type"], "markdown");
        assert_eq!(p["title"], "Send invoice to Ronan");
        let props: Vec<(String, String)> = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                (
                    x["label"].as_str().unwrap().to_string(),
                    x["value"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(props[0], ("Status".into(), "Open".into()));
        assert!(props.contains(&("Due".into(), "Fri 27 Nov".into())));
        assert!(props.contains(&("Jira".into(), "AD-2404".into())));
        let jira = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["label"] == "Jira")
            .unwrap();
        assert_eq!(
            (jira["tone"].as_str(), jira["note"].as_str()),
            (Some("blue"), Some("alias"))
        );
        assert_eq!(
            p["markdown"],
            "ask finance first\n\nAlso mentioned in Weekly sync."
        );
        // Today and overdue say so in their capsule's tone.
        let today = todo_preview(&todo(json!({"due": "2026-11-23"})), "2026-11-23");
        assert_eq!(today["properties"][1]["tone"], "accent");
        let late = todo_preview(&todo(json!({"due": "2026-11-20"})), "2026-11-23");
        assert_eq!(late["properties"][1]["tone"], "warn");
    }
}
