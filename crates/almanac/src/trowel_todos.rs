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

/// The Jira key a todo carries: its issue's, else the alias typed with it.
pub fn jira_key(t: &Value) -> Option<&str> {
    t["jira_issue"]["key"]
        .as_str()
        .or_else(|| t["jira"].as_str())
        .filter(|k| !k.is_empty())
}

/// The todo's words without a leading Jira key ("AD-2335 Metrix API" is "Metrix API"): the key is a tag and a
/// keyword, never the first words of a title.
pub fn title_of(t: &Value) -> String {
    let text = t["text"].as_str().unwrap_or("").trim();
    let Some(key) = jira_key(t) else {
        return text.to_string();
    };
    let starts = text
        .get(..key.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(key))
        && !text[key.len()..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric);
    if !starts {
        return text.to_string();
    }
    let rest = text[key.len()..].trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, ':' | '-' | '–' | '—' | '·' | '|' | ']' | ')')
    });
    if rest.is_empty() {
        text.to_string()
    } else {
        rest.to_string()
    }
}

fn overdue(t: &Value, today: &str) -> bool {
    t["status"] != "done"
        && t["due"]
            .as_str()
            .and_then(day)
            .zip(day(today))
            .is_some_and(|(d, t)| d < t)
}

/// The row's status glyph: an empty ring to do, a half ring in progress (Jira's "in progress", or its timer runs), a
/// dashed ring suggested, a green tick done, a warning ring overdue. A Jira todo takes Jira's status category.
pub fn status_glyph(t: &Value, today: &str) -> Value {
    use crate::trowel_ext::glyph;
    match t["status"].as_str().unwrap_or("open") {
        "done" => return glyph("tick", "success"),
        "suggested" => return glyph("dashed", ""),
        _ => {}
    }
    match t["jira_issue"]["status_category"].as_str() {
        Some("done") => return glyph("tick", "success"),
        Some("indeterminate") if !overdue(t, today) => return glyph("half", "info"),
        _ => {}
    }
    if overdue(t, today) {
        glyph("ring", "warning")
    } else if t["time"]["running_since"].is_i64() {
        glyph("half", "info")
    } else {
        glyph("ring", "")
    }
}

/// The due date as a row's tag: warn once it has passed, accent today, neutral otherwise.
pub fn due_tag(due: &str, today: &str) -> Value {
    let tone = match (day(due), day(today)) {
        (Some(d), Some(t)) if d < t => "warn",
        (Some(d), Some(t)) if d == t => "accent",
        _ => "muted",
    };
    json!({"text": crate::trowel_ext::short_day(due, today), "tone": tone})
}

/// A Jira status that blocks the work, said by its name ("Blocked", warn): the one state the glyph can't show.
pub fn blocked_tag(t: &Value) -> Option<Value> {
    let s = t["jira_issue"]["status"].as_str()?;
    let l = s.to_lowercase();
    (l.contains("block") || l.contains("on hold") || l.contains("impediment"))
        .then(|| json!({"text": s, "tone": "warn"}))
}

/// The one tag on a todo's row, the most important first: the running timer, else the due date, else a state the
/// glyph can't say (a blocking Jira status, waiting on someone). Points, estimates, time, labels: the preview only.
fn tag(t: &Value, today: &str, now: i64) -> Option<Value> {
    if let Some(c) = crate::trowel_worklog::timer_tag(t, now) {
        return Some(c);
    }
    if t["status"] == "done" {
        return None;
    }
    if let Some(due) = t["due"].as_str() {
        return Some(due_tag(due, today));
    }
    if let Some(b) = blocked_tag(t) {
        return Some(b);
    }
    (t["status"] == "waiting").then(|| json!({"text": "Waiting", "tone": "muted"}))
}

/// What the filter matches on a row without showing it: the Jira key and status, labels, who it waits on, where it came
/// from, where else it was mentioned.
pub fn keywords(t: &Value) -> Vec<String> {
    let mut k: Vec<String> = Vec::new();
    k.extend(jira_key(t).map(str::to_string));
    let j = &t["jira_issue"];
    for f in ["status", "sprint", "priority"] {
        k.extend(j[f].as_str().map(str::to_string));
    }
    for list in [&j["labels"], &t["also_in"]] {
        k.extend(
            list.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string),
        );
    }
    k.extend(
        t["owner"]
            .as_str()
            .filter(|o| *o != "me")
            .map(str::to_string),
    );
    k.extend(t["source_label"].as_str().map(str::to_string));
    k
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

/// Adds **Change with AI…** (`Shift ↵`) to an open or waiting todo's row, after its secondary action: Trowel's action
/// panel lists ↵, Ctrl ↵, Shift ↵, then the numbered ones.
pub fn add_change_action(row: &mut Value, id: &str) {
    if let Some(a) = row["actions"].as_array_mut() {
        let at = a
            .iter()
            .position(|x| x["keys"] != "enter" && x["keys"] != "ctrl+enter")
            .unwrap_or(a.len());
        a.insert(at, crate::trowel_ext::change_row_action("todo", id));
    }
}

/// A todo's row. `group` is chosen by the caller (due group, or the status for Done and Suggested).
pub fn todo_row(t: &Value, today: &str, group: &str) -> Value {
    todo_row_at(t, today, group, chrono::Utc::now().timestamp())
}

/// A todo's row at `now`: the status glyph, its words (without a Jira key), the project inline, and one tag.
pub fn todo_row_at(t: &Value, today: &str, group: &str, now: i64) -> Value {
    let mut acts = actions(t);
    acts.extend(crate::trowel_jira::actions(t));
    let mut r = json!({
        "id": format!("t|{}", t["todo"]),
        "title": title_of(t),
        "subtitle": t["project"].as_str().unwrap_or(""),
        "icon": if t["status"] == "done" { "checkcircle" } else { "circle" },
        "glyph": status_glyph(t, today),
        "group": group,
        "accessories": tag(t, today, now).into_iter().collect::<Vec<_>>(),
        "keywords": keywords(t),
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

/// `+ send invoice fri #ledger @ronan` typed in the field: a row that adds it (`q` is the daemon's `todo_parse`
/// answer). The words that became fields leave the title; the date is the tag, the rest is inline and in the preview.
pub fn add_row(typed: &str, q: &Value, today: &str) -> Value {
    let mut sub: Vec<String> = Vec::new();
    if let Some(p) = q["project"].as_str() {
        sub.push(p.to_string());
    }
    if let Some(o) = q["owner"].as_str() {
        sub.push(format!("for {o}"));
    }
    if let Some(j) = q["jira"].as_str() {
        sub.push(j.to_string());
    }
    let chips: Vec<Value> = q["due"]
        .as_str()
        .map(|d| json!({"text": crate::trowel_ext::short_day(d, today), "tone": "accent"}))
        .into_iter()
        .collect();
    let words = q["text"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or(typed);
    let title = title_of(&json!({"text": words, "jira": q["jira"]}));
    json!({"id": format!("add|{typed}"), "title": title,
           "subtitle": if sub.is_empty() { "↵ adds it".to_string() } else { sub.join(" · ") },
           "icon": "circle", "glyph": crate::trowel_ext::glyph("dashed", ""), "group": "", "accessories": chips,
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

/// The commits and PRs linked to a todo, newest first: `- [a1b2c3d fix: pacing](url) · ledger · Today`.
fn linked_work(links: &[Value], today: &str) -> String {
    links
        .iter()
        .map(|l| {
            let short = l["short"].as_str().unwrap_or("");
            let title = crate::trowel_blocks::escape_md(
                l["title"].as_str().unwrap_or("(no longer in Almanac)"),
            );
            let head = match l["url"].as_str() {
                Some(u) => format!("[{short} {title}]({u})"),
                None => format!("{short} {title}"),
            };
            let mut meta: Vec<String> = Vec::new();
            if let Some(p) = l["project"].as_str() {
                meta.push(p.to_string());
            }
            if let Some(d) = l["day"].as_str() {
                meta.push(crate::trowel_ext::short_day(d, today));
            }
            if meta.is_empty() {
                format!("- {head}")
            } else {
                format!("- {head} · {}", meta.join(" · "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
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
    json!({"type": "form", "title": if todo.is_some() { "Edit todo" } else { "New todo" },
           "description": "Due takes fri, tomorrow, +3d or 12 dec; leave Whose blank for your own.", "fields": [
        {"id": "text", "label": "Todo", "kind": "text", "required": true, "value": get("text")},
        {"id": "due", "label": "Due", "kind": "date", "value": get("due")},
        {"id": "owner", "label": "Whose (blank = mine)", "kind": "text", "value": if get("owner") == "me" { String::new() } else { get("owner") }},
        {"id": "project", "label": "Project", "kind": "choice", "value": project, "options": options},
        {"id": "jira", "label": "Jira key (alias)", "kind": "text", "value": get("jira")},
        {"id": "notes", "label": "Notes", "kind": "multiline", "value": get("notes")}
    ], "submit": {"id": "save", "label": if todo.is_some() { "Save" } else { "Add todo" }, "keys": "ctrl+enter"}})
}

/// The preview of a todo row: its words as the title (a Jira task's summary), the Jira key, project and source as
/// tags under it, a properties block (status, due, who, time, where it came from, Jira's fields), then its notes,
/// the Jira description and where else it was mentioned, as clean Markdown. `issue` is the daemon's `jira_issue`
/// answer for a Jira todo, when it could be read.
pub fn todo_preview(t: &Value, today: &str, issue: Option<&Value>) -> Value {
    let status = t["status"].as_str().unwrap_or("open");
    let i = issue.map(|v| &v["issue"]);
    let title = i
        .and_then(|i| i["summary"].as_str())
        .filter(|s| !s.trim().is_empty())
        .map_or_else(|| title_of(t), str::to_string);
    // The tags are its identity (the Jira key, its type, the project); everything else is a property, said once.
    let mut tags: Vec<Value> = Vec::new();
    if let Some(k) = jira_key(t) {
        tags.push(json!({"text": k, "tone": "blue"}));
    }
    if let Some(ty) = i.and_then(|i| i["type"].as_str()).filter(|x| !x.is_empty()) {
        tags.push(json!({"text": ty, "tone": "muted"}));
    }
    if let Some(p) = t["project"].as_str().filter(|x| !x.is_empty()) {
        tags.push(json!({"text": p, "tone": "muted"}));
    }
    let mut props = Vec::new();
    if t["jira_issue"].is_object() {
        props.extend(crate::trowel_jira::preview_props(t, i));
    } else {
        props.push(json!({"label": "Status", "value": match status {
            "done" => "Done", "waiting" => "Waiting on someone", "suggested" => "Suggested", _ => "Open"},
            "tone": if status == "done" { "ok" } else { "muted" }}));
    }
    if let Some(due) = t["due"].as_str() {
        let parsed = day(due);
        let late = parsed
            .zip(day(today))
            .map(|(d, t)| (t - d).num_days())
            .filter(|n| *n > 0 && status != "done");
        let tone = if late.is_some() {
            "warn"
        } else if due == today {
            "accent"
        } else {
            "muted"
        };
        let label = due_label(due, today);
        let mut p = json!({"label": "Due", "value": label, "tone": tone});
        // The full date beside a relative word ("Today · Mon 23 Nov"), and how late it is.
        let mut note: Vec<String> = parsed
            .map(|x| x.format("%a %-d %b").to_string())
            .filter(|f| *f != label)
            .into_iter()
            .collect();
        if let Some(n) = late {
            note.push(format!("{n} day{} overdue", if n == 1 { "" } else { "s" }));
        }
        if !note.is_empty() {
            p["note"] = json!(note.join(" · "));
        }
        props.push(p);
    }
    if let Some(o) = t["owner"].as_str().filter(|o| *o != "me") {
        props.push(
            json!({"label": if status == "waiting" { "Waiting on" } else { "For" }, "value": o}),
        );
    }
    props.extend(crate::trowel_worklog::preview_props(t));
    // Where it came from; a Jira task's "Jira · <status>" only repeats the key tag and the Status row.
    if let Some(l) = t["source_label"]
        .as_str()
        .filter(|_| t["source_kind"] != "jira")
    {
        props.push(json!({"label": "From", "value": l}));
    }
    let mut body: Vec<String> = Vec::new();
    if let Some(n) = t["notes"].as_str().filter(|n| !n.trim().is_empty()) {
        body.push(crate::trowel_ext::tidy_markdown(n));
    }
    if let Some(d) = i
        .and_then(|i| i["description"].as_str())
        .filter(|d| !d.trim().is_empty())
    {
        body.push(format!(
            "## Description\n\n{}",
            crate::trowel_ext::tidy_markdown(d)
        ));
    }
    if let Some(w) = issue
        .and_then(|v| v["waiting_to_send"].as_array())
        .filter(|w| !w.is_empty())
    {
        let items: Vec<String> = w
            .iter()
            .map(|a| format!("- {}", a["title"].as_str().unwrap_or("A change")))
            .collect();
        body.push(format!(
            "## Waiting to send\n\n{}\n\nNothing has gone to Jira yet: each one waits for your ↵.",
            items.join("\n")
        ));
    }
    if let Some(links) = t["links"].as_array().filter(|l| !l.is_empty()) {
        body.push(format!("## Linked work\n\n{}", linked_work(links, today)));
    }
    let also: Vec<&str> = t["also_in"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !also.is_empty() {
        body.push(format!("Also mentioned in {}.", also.join(", ")));
    }
    json!({"type": "markdown", "title": title, "tags": tags,
           "properties": props.into_iter().take(12).collect::<Vec<_>>(), "markdown": body.join("\n\n")})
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
    fn a_row_is_a_status_glyph_the_words_the_project_and_one_tag() {
        let r = todo_row_at(
            &todo(json!({"due": "2026-11-20"})),
            "2026-11-23",
            "Overdue",
            0,
        );
        assert_eq!(r["id"], "t|4");
        assert_eq!(r["glyph"], json!({"kind": "ring", "tone": "warning"}));
        assert_eq!(r["subtitle"], "ledger", "the project only");
        // One tag: the due date (warn once it has passed); the Jira alias is a keyword, not a capsule.
        assert_eq!(r["accessories"], json!([{"text": "Fri", "tone": "warn"}]));
        assert!(r["keywords"]
            .as_array()
            .unwrap()
            .contains(&json!("AD-2404")));
        assert!(r["keywords"]
            .as_array()
            .unwrap()
            .contains(&json!("from Weekly sync")));
        assert_eq!(r["group_tone"], "warn");
        assert_eq!(
            r["actions"][0],
            json!({"id": "done", "label": "Mark done", "keys": "enter"})
        );
        let today = todo_row_at(
            &todo(json!({"due": "2026-11-23", "jira": null})),
            "2026-11-23",
            "Today",
            0,
        );
        assert_eq!(
            today["accessories"],
            json!([{"text": "Today", "tone": "accent"}])
        );
        assert_eq!(today["glyph"], json!({"kind": "ring", "tone": ""}));
        assert!(today.get("group_tone").is_none());
        let later = todo_row_at(
            &todo(json!({"due": "2026-12-12"})),
            "2026-11-23",
            "Later",
            0,
        );
        assert_eq!(
            later["accessories"],
            json!([{"text": "12 Dec", "tone": "muted"}])
        );
        let nodate = todo_row_at(
            &todo(json!({"due": null, "jira": null})),
            "2026-11-23",
            "No date",
            0,
        );
        assert_eq!(nodate["accessories"], json!([]));
        let done = todo_row_at(&todo(json!({"status": "done"})), "2026-11-23", "Done", 0);
        assert_eq!(done["glyph"], json!({"kind": "tick", "tone": "success"}));
        assert_eq!(done["accessories"], json!([]), "the tick says it is done");
        let suggested = todo_row_at(&todo(json!({"status": "suggested"})), "2026-11-23", "g", 0);
        assert_eq!(suggested["glyph"]["kind"], "dashed");
        // A running timer is the one tag, and the glyph says it is in progress.
        let timing = todo_row_at(
            &todo(json!({"time": {"total": 900, "today": 900, "running_since": 1000}})),
            "2026-11-23",
            "g",
            1000 + 754,
        );
        assert_eq!(
            timing["accessories"],
            json!([{"text": "● 12:34", "tone": "accent"}])
        );
        assert_eq!(timing["glyph"], json!({"kind": "half", "tone": "info"}));
        // Waiting on someone without a date says so; time logged never reaches the row.
        let waiting = todo_row_at(
            &todo(json!({"status": "waiting", "owner": "Ronan", "due": null,
                         "time": {"total": 18000, "today": 0, "running_since": null}})),
            "2026-11-23",
            "g",
            0,
        );
        assert_eq!(
            waiting["accessories"],
            json!([{"text": "Waiting", "tone": "muted"}])
        );
        assert!(waiting["keywords"]
            .as_array()
            .unwrap()
            .contains(&json!("Ronan")));
    }

    #[test]
    fn a_jira_todo_drops_the_key_from_its_title_and_takes_its_glyph_from_jira() {
        let jira = |status: &str, category: &str| {
            todo(
                json!({"text": "AD-2335 Metrix API: retry the upload", "jira": "AD-2335", "due": null,
                "jira_issue": {"key": "AD-2335", "status": status, "status_category": category, "story_points": 4.0,
                               "labels": ["backend"], "waiting_to_send": 0}}),
            )
        };
        let r = todo_row_at(&jira("In Progress", "indeterminate"), "2026-11-23", "g", 0);
        assert_eq!(r["title"], "Metrix API: retry the upload");
        assert_eq!(r["glyph"], json!({"kind": "half", "tone": "info"}));
        assert_eq!(
            r["accessories"],
            json!([]),
            "no status, points or time on the row"
        );
        let kw = r["keywords"].as_array().unwrap();
        for k in ["AD-2335", "In Progress", "backend"] {
            assert!(kw.contains(&json!(k)), "{k}");
        }
        assert_eq!(
            todo_row_at(&jira("To Do", "new"), "2026-11-23", "g", 0)["glyph"]["kind"],
            "ring"
        );
        assert_eq!(
            todo_row_at(&jira("Done", "done"), "2026-11-23", "g", 0)["glyph"]["kind"],
            "tick"
        );
        assert_eq!(
            todo_row_at(&jira("Blocked", "indeterminate"), "2026-11-23", "g", 0)["accessories"],
            json!([{"text": "Blocked", "tone": "warn"}])
        );
        // Only a whole key at the very start goes; other text stays as typed.
        for (text, want) in [
            ("ad-2335 - lower case", "lower case"),
            ("AD-23350 another issue", "AD-23350 another issue"),
            ("Fix AD-2335 later", "Fix AD-2335 later"),
            ("AD-2335", "AD-2335"),
            ("[AD-2335] bracketed", "[AD-2335] bracketed"),
        ] {
            assert_eq!(
                title_of(&json!({"text": text, "jira": "AD-2335"})),
                want,
                "{text}"
            );
        }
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
        let manual = todo_row(&todo(json!({"source_kind": "manual"})), "2026-11-23", "g");
        assert!(!manual["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "open-source"));
    }

    #[test]
    fn duplicates_are_one_row_found_by_where_else_it_was_mentioned() {
        let r = todo_row(
            &todo(json!({"also_in": ["Weekly sync", "the session “Fix”"]})),
            "2026-11-23",
            "g",
        );
        assert!(r["keywords"]
            .as_array()
            .unwrap()
            .contains(&json!("the session “Fix”")));
        assert_eq!(r["subtitle"], "ledger");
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
        // The parsed date is the one tag; the other fields are inline and in the preview.
        assert_eq!(r["accessories"], json!([{"text": "Fri", "tone": "accent"}]));
        assert_eq!(r["subtitle"], "ledger · for Ronan · AD-77");
        assert_eq!(r["glyph"]["kind"], "dashed");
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
        assert_eq!(plain["subtitle"], "↵ adds it");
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
            None,
        );
        assert_eq!(p["type"], "markdown");
        assert_eq!(p["title"], "Send invoice to Ronan");
        // Identity in the tags, nothing repeated: no subtitle, and no Project or Jira row beside the tags.
        assert!(p.get("subtitle").is_none(), "{p}");
        assert_eq!(
            p["tags"],
            json!([{"text": "AD-2404", "tone": "blue"}, {"text": "ledger", "tone": "muted"}])
        );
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
        assert!(props.contains(&("From".into(), "from Weekly sync".into())));
        assert!(
            !props.iter().any(|(l, _)| l == "Jira" || l == "Project"),
            "{props:?}"
        );
        assert_eq!(
            p["markdown"],
            "ask finance first\n\nAlso mentioned in Weekly sync."
        );
        // Today and overdue say so in their capsule's tone; overdue says by how much.
        let today = todo_preview(&todo(json!({"due": "2026-11-23"})), "2026-11-23", None);
        assert_eq!(today["properties"][1]["tone"], "accent");
        let late = todo_preview(&todo(json!({"due": "2026-11-20"})), "2026-11-23", None);
        assert_eq!(late["properties"][1]["tone"], "warn");
        assert_eq!(late["properties"][1]["note"], "3 days overdue");
    }

    #[test]
    fn a_jira_preview_is_titled_by_the_summary_and_shows_the_description_as_markdown() {
        let t = todo(
            json!({"text": "AD-2335 Metrix API", "jira": "AD-2335", "notes": null, "jira_issue": {
            "key": "AD-2335", "status": "In Progress", "status_category": "indeterminate", "story_points": 4.0,
            "estimate_secs": 57600, "remaining_secs": 43200, "spent_secs": 14400, "labels": ["api"], "priority": "High",
            "sprint": "AD Sprint 9", "waiting_to_send": 1}}),
        );
        let issue = json!({"issue": {"key": "AD-2335", "summary": "Metrix API: retry uploads", "type": "Story",
            "description": "The upload fails on large files.\n\n  Steps:\n  1. upload\n\u{a0}\n",
            "parent": {"key": "AD-2000", "summary": "Uploads"}},
            "waiting_to_send": [{"title": "AD-2335: status → Done"}]});
        let p = todo_preview(&t, "2026-11-23", Some(&issue));
        assert_eq!(p["title"], "Metrix API: retry uploads");
        let tags: Vec<&str> = p["tags"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["text"].as_str())
            .collect();
        assert_eq!(tags, ["AD-2335", "Story", "ledger"]);
        // A task synced from Jira doesn't say "From Jira · In Progress": the key and the Status row say it.
        let mut synced = t.clone();
        synced["source_kind"] = json!("jira");
        synced["source_label"] = json!("Jira · In Progress");
        let sp = todo_preview(&synced, "2026-11-23", Some(&issue));
        assert!(!sp.to_string().contains("Jira · In Progress"), "{sp}");
        let labels: Vec<&str> = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| x["label"].as_str())
            .collect();
        for l in [
            "Status",
            "Sprint",
            "Story points",
            "Estimate",
            "Priority",
            "Labels",
            "Parent",
            "Due",
        ] {
            assert!(labels.contains(&l), "{l} in {labels:?}");
        }
        let est = p["properties"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["label"] == "Estimate")
            .unwrap();
        assert_eq!(est["value"], "16 h \u{b7} 12 h left \u{b7} 4 h logged");
        let md = p["markdown"].as_str().unwrap();
        assert!(
            md.starts_with(
                "## Description\n\nThe upload fails on large files.\n\nSteps:\n  1. upload"
            ),
            "{md}"
        );
        assert!(
            md.contains("## Waiting to send\n\n- AD-2335: status → Done"),
            "{md}"
        );
        assert!(!md.contains('\u{a0}'), "{md}");
        // Without the issue (it couldn't be read): the todo's words without the key.
        assert_eq!(todo_preview(&t, "2026-11-23", None)["title"], "Metrix API");
    }
}
