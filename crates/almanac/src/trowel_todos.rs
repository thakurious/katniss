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

fn accessory(t: &Value, today: &str) -> Value {
    let status = t["status"].as_str().unwrap_or("open");
    if status == "done" {
        return json!({"text": "Done", "tone": "ok"});
    }
    match t["due"].as_str() {
        Some(due) => {
            let overdue = day(due).zip(day(today)).is_some_and(|(d, t)| d < t);
            json!({"text": due_label(due, today), "tone": if overdue { "warn" } else { "muted" }})
        }
        None => Value::Null,
    }
}

fn subtitle(t: &Value) -> String {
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
    if let Some(j) = t["jira"].as_str() {
        s.push(j.to_string());
    }
    let also: Vec<&str> = t["also_in"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !also.is_empty() {
        s.push(format!("also mentioned in {}", also.join(", ")));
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
            a.push(json!({"id": "edit", "label": "Edit first", "keys": "ctrl+e"}));
            a.push(json!({"id": "drop", "label": "Not a todo: dismiss", "keys": "ctrl+delete"}));
        }
        status => {
            a.push(json!({"id": "done", "label": "Mark done", "keys": "enter"}));
            if has_source {
                a.push(
                    json!({"id": "open-source", "label": "Open the source", "keys": "ctrl+enter"}),
                );
            }
            a.push(json!({"id": "edit", "label": "Edit", "keys": "ctrl+e"}));
            a.push(json!({"id": "snooze-tomorrow", "label": "Snooze to tomorrow"}));
            a.push(json!({"id": "snooze-week", "label": "Snooze to next week"}));
            if status == "waiting" {
                a.push(json!({"id": "reopen", "label": "Back to open"}));
            } else {
                a.push(json!({"id": "waiting", "label": "Waiting on someone else"}));
            }
            a.push(json!({"id": "copy", "label": "Copy the text"}));
            a.push(json!({"id": "drop", "label": "Drop it", "keys": "ctrl+delete"}));
        }
    }
    a
}

/// A todo's row. `group` is chosen by the caller (due group, or the status for Done and Suggested).
pub fn todo_row(t: &Value, today: &str, group: &str) -> Value {
    let mut r = json!({
        "id": format!("t|{}", t["todo"]),
        "title": t["text"].as_str().unwrap_or(""),
        "subtitle": subtitle(t),
        "icon": if t["status"] == "done" { "doc" } else { "pin" },
        "group": group,
        "actions": actions(t),
    });
    let acc = accessory(t, today);
    if !acc.is_null() {
        r["accessory"] = acc;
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

/// `+ send invoice fri` typed in the field: a row that adds it, showing the date it understood.
pub fn add_row(text: &str, due: Option<NaiveDate>, today: &str) -> Value {
    let (words, parsed) = (text.trim().to_string(), due);
    let sub = match parsed {
        Some(d) => format!(
            "↵ adds it · due {}",
            due_label(&d.format("%Y-%m-%d").to_string(), today)
        ),
        None => "↵ adds it · no date".to_string(),
    };
    json!({"id": format!("add|{text}"), "title": words, "subtitle": sub, "icon": "pin", "group": "Add",
           "actions": [{"id": "add", "label": "Add todo", "keys": "enter"}]})
}

pub fn new_row() -> Value {
    json!({"id": "new", "title": "New todo", "subtitle": "Fill the form on the right, or type + and the todo here",
           "icon": "pin", "group": "Add", "actions": [{"id": "form", "label": "New todo", "keys": "enter"}]})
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

/// The preview of a todo row: its words, then where it stands and where it came from.
pub fn todo_markdown(t: &Value, today: &str) -> String {
    let mut s = format!("## {}\n\n", t["text"].as_str().unwrap_or(""));
    let mut facts: Vec<String> = Vec::new();
    facts.push(
        match t["status"].as_str().unwrap_or("open") {
            "done" => "Done",
            "waiting" => "Waiting on someone",
            "suggested" => "Suggested: not on your list yet",
            _ => "Open",
        }
        .to_string(),
    );
    if let Some(d) = t["due"].as_str() {
        facts.push(format!("due {}", due_label(d, today)));
    }
    if let Some(p) = t["project"].as_str() {
        facts.push(p.to_string());
    }
    if t["owner"].as_str().is_some_and(|o| o != "me") {
        facts.push(format!("for {}", t["owner"].as_str().unwrap_or("")));
    }
    s.push_str(&facts.join(" · "));
    s.push_str("\n\n");
    if let Some(l) = t["source_label"].as_str() {
        s.push_str(&format!("Came from: {l}\n\n"));
    }
    if let Some(j) = t["jira"].as_str() {
        s.push_str(&format!(
            "Jira: **{j}** (an alias: search finds the todo by it)\n\n"
        ));
    }
    let also: Vec<&str> = t["also_in"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !also.is_empty() {
        s.push_str(&format!("Also mentioned in: {}\n\n", also.join(", ")));
    }
    if let Some(n) = t["notes"].as_str() {
        s.push_str(&format!("{n}\n"));
    }
    s.trim_end().to_string()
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
    fn a_row_says_where_the_todo_came_from_and_marks_overdue_in_warn() {
        let r = todo_row(&todo(json!({"due": "2026-11-20"})), "2026-11-23", "Overdue");
        assert_eq!(r["id"], "t|4");
        assert_eq!(r["subtitle"], "ledger · from Weekly sync · AD-2404");
        assert_eq!(
            r["accessory"],
            json!({"text": "Fri 20 Nov", "tone": "warn"})
        );
        assert_eq!(
            r["actions"][0],
            json!({"id": "done", "label": "Mark done", "keys": "enter"})
        );
        let later = todo_row(&todo(json!({})), "2026-11-23", "This week");
        assert_eq!(later["accessory"]["tone"], "muted");
        let nodate = todo_row(&todo(json!({"due": null})), "2026-11-23", "No date");
        assert!(nodate.get("accessory").is_none());
    }

    #[test]
    fn each_status_offers_its_own_enter_action() {
        let first = |s: &str| {
            todo_row(&todo(json!({"status": s})), "2026-11-23", "g")["actions"][0]["id"].clone()
        };
        assert_eq!(first("open"), "done");
        assert_eq!(first("waiting"), "done");
        assert_eq!(first("done"), "reopen");
        assert_eq!(first("suggested"), "accept");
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
            .ends_with("also mentioned in Weekly sync, the session “Fix”"));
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
    fn the_add_row_shows_the_date_it_understood() {
        let d = NaiveDate::from_ymd_opt(2026, 11, 27);
        assert_eq!(
            add_row("send invoice", d, "2026-11-23")["subtitle"],
            "↵ adds it · due Fri 27 Nov"
        );
        assert_eq!(
            add_row("think", None, "2026-11-23")["subtitle"],
            "↵ adds it · no date"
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
        // "me" is the default owner, so the field stays empty.
        assert_eq!(
            fields.iter().find(|x| x["id"] == "owner").unwrap()["value"],
            ""
        );
    }

    #[test]
    fn the_preview_names_the_jira_key_as_an_alias() {
        let m = todo_markdown(&todo(json!({"notes": "ask finance first"})), "2026-11-23");
        assert!(
            m.starts_with("## Send invoice to Ronan\n\nOpen · due Fri 27 Nov · ledger"),
            "{m}"
        );
        assert!(m.contains("Came from: from Weekly sync"));
        assert!(m.contains("Jira: **AD-2404** (an alias"));
        assert!(m.ends_with("ask finance first"));
    }
}
