//! What Trowel draws for Jira tasks (A12.2b): the status badge in Jira's own words and colours, the sprint sections, the
//! capsules of points, estimates and labels, and the forms that edit a task or move it between statuses. Pure functions
//! over the daemon's JSON; the actions live in `trowel_ext/connect.rs`. A Jira todo carries `jira_issue` (Jira's fields).

use almanac_core::worklog::short;
use serde_json::{json, Value};

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// Jira's own colours for a status category: grey To Do, blue In Progress, green Done.
pub fn tone(category: &str) -> &'static str {
    match category {
        "done" => "ok",
        "indeterminate" => "blue",
        _ => "muted",
    }
}

fn hm(secs: i64) -> String {
    let (h, m) = (secs / 3600, (secs % 3600) / 60);
    match (h, m) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

fn points(p: f64) -> String {
    if p.fract() == 0.0 {
        format!("{} SP", p as i64)
    } else {
        format!("{p} SP")
    }
}

/// The capsules on a Jira todo's row: Jira's own status, a high priority, and what waits to be sent.
/// Few on purpose: the title gets the width that is left, so the key, the time and the labels are the subtitle
/// (`detail`) and the whole of it is in the preview. The due date and a running timer are added by the todo row.
pub fn accessories(t: &Value) -> Vec<Value> {
    let j = &t["jira_issue"];
    let mut out = Vec::new();
    if let Some(s) = j["status"].as_str() {
        out.push(json!({"text": s, "tone": tone(str_of(j, "status_category"))}));
    }
    // A finished task's priority no longer matters on a row (the preview still has it).
    if matches!(j["priority"].as_str(), Some("Highest" | "High"))
        && str_of(j, "status_category") != "done"
    {
        out.push(json!({"text": str_of(j, "priority"), "tone": "warn"}));
    }
    if let Some(n) = j["waiting_to_send"].as_i64().filter(|n| *n > 0) {
        out.push(json!({"text": format!("{n} waiting to send"), "tone": "accent"}));
    }
    out
}

/// The subtitle of a Jira todo's row: its key (when the title doesn't start with it), story points, time logged and left, labels.
pub fn detail(t: &Value) -> String {
    let j = &t["jira_issue"];
    let mut s: Vec<String> = Vec::new();
    let key = str_of(j, "key");
    if !key.is_empty()
        && !t["text"]
            .as_str()
            .is_some_and(|x| x.to_uppercase().starts_with(key))
    {
        s.push(key.to_string());
    }
    if let Some(p) = j["story_points"].as_f64() {
        s.push(points(p));
    }
    let logged = t["time"]["total"].as_i64().unwrap_or(0);
    if logged >= 60 {
        s.push(format!("{} logged", almanac_core::worklog::short(logged)));
    }
    match (j["remaining_secs"].as_i64(), j["estimate_secs"].as_i64()) {
        (Some(r), Some(e)) => s.push(format!("{} left of {}", hm(r), hm(e))),
        (None, Some(e)) => s.push(format!("est {}", hm(e))),
        (Some(r), None) => s.push(format!("{} left", hm(r))),
        _ => {}
    }
    let labels: Vec<&str> = j["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(3)
        .collect();
    if !labels.is_empty() {
        s.push(labels.join(", "));
    }
    if s.is_empty() {
        s.push("Jira".into());
    }
    s.join(" \u{b7} ")
}

/// The actions only a Jira task has.
pub fn actions(t: &Value) -> Vec<Value> {
    if t["jira_issue"].is_null() {
        return Vec::new();
    }
    vec![
        json!({"id": "jira-edit", "label": "Edit in Jira…", "keys": "ctrl+4", "opens": "form"}),
        json!({"id": "jira-move", "label": "Move to another status…", "keys": "ctrl+5", "opens": "form"}),
        json!({"id": "jira-comment", "label": "Comment…", "keys": "ctrl+6", "opens": "form"}),
        json!({"id": "jira-open", "label": "Open in Jira", "keys": "ctrl+7"}),
    ]
}

/// The sprint heading: its name and the days it runs.
pub fn sprint_heading(name: &str, start: Option<&str>, end: Option<&str>) -> String {
    let day = |d: &str| {
        chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
            .map_or(d.to_string(), |x| x.format("%-d %b").to_string())
    };
    match (start, end) {
        (Some(s), Some(e)) => format!("{name} \u{b7} {} \u{2013} {}", day(s), day(e)),
        _ => name.to_string(),
    }
}

/// The properties and text a Jira todo's preview gets, from `jira_issue` (the todo's own) and, when asked for, the whole
/// issue (`jira_issue` op).
pub fn preview_props(t: &Value) -> Vec<Value> {
    let j = &t["jira_issue"];
    if j.is_null() {
        return Vec::new();
    }
    let mut p = vec![
        json!({"label": "Jira status", "value": str_of(j, "status"), "tone": tone(str_of(j, "status_category"))}),
    ];
    if let Some(s) = j["sprint"].as_str() {
        p.push(json!({"label": "Sprint", "value": s}));
    }
    if let Some(x) = j["story_points"].as_f64() {
        p.push(json!({"label": "Story points", "value": points(x).trim_end_matches(" SP")}));
    }
    for (label, k) in [
        ("Original estimate", "estimate_secs"),
        ("Remaining", "remaining_secs"),
        ("Logged in Jira", "spent_secs"),
    ] {
        if let Some(s) = j[k].as_i64().filter(|s| *s > 0) {
            p.push(json!({"label": label, "value": short(s)}));
        }
    }
    if let Some(x) = j["priority"].as_str() {
        p.push(json!({"label": "Priority", "value": x, "tone": if matches!(x, "Highest" | "High") { "warn" } else { "muted" }}));
    }
    let labels: Vec<&str> = j["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !labels.is_empty() {
        p.push(json!({"label": "Labels", "value": labels.join(", ")}));
    }
    if let Some(n) = j["waiting_to_send"].as_i64().filter(|n| *n > 0) {
        p.push(json!({"label": "Waiting for your \u{21b5}", "value": format!("{n} change{}", if n == 1 { "" } else { "s" }), "tone": "accent",
                      "note": "see Waiting to send"}));
    }
    p
}

fn field(id: &str, label: &str, kind: &str, value: &str) -> Value {
    json!({"id": id, "label": label, "kind": kind, "value": value})
}

/// A choice's options, each label once (Jira lists a transition back to the status an issue is in, and the current
/// status is offered first, so "In Progress" came twice), in the order given; empty names are left out.
fn options(names: &[String]) -> Value {
    let mut seen = std::collections::HashSet::new();
    json!(names
        .iter()
        .filter(|n| !n.trim().is_empty() && seen.insert(n.trim().to_lowercase()))
        .map(|n| json!({"id": n, "label": n}))
        .collect::<Vec<_>>())
}

/// The edit form of a task: every field Jira lets you change. `issue` is the daemon's `jira_issue` answer, `opts` its
/// `jira_options` (statuses it can move to, priorities).
pub fn edit_form(issue: &Value, opts: &Value) -> Value {
    let i = &issue["issue"];
    let key = str_of(i, "key");
    let est = |k: &str| i[k].as_i64().map_or(String::new(), |m| hm(m * 60));
    let mut statuses = vec![str_of(i, "status").to_string()];
    statuses.extend(
        opts["transitions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str().map(String::from)),
    );
    statuses.dedup();
    let mut priorities: Vec<String> = opts["priorities"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(String::from))
        .collect();
    if let Some(p) = i["priority"].as_str() {
        if !priorities.iter().any(|x| x == p) {
            priorities.insert(0, p.to_string());
        }
    }
    let labels = i["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let mut status = field(
        "status",
        "Status (moves it in Jira)",
        "choice",
        str_of(i, "status"),
    );
    status["options"] = options(&statuses);
    let mut priority = field(
        "priority",
        "Priority",
        "choice",
        i["priority"].as_str().unwrap_or(""),
    );
    priority["options"] = options(&priorities);
    json!({"type": "form", "title": format!("{key} in Jira"), "fields": [
        field("summary", "Summary", "text", str_of(i, "summary")),
        status,
        priority,
        field("story_points", "Story points", "text", &i["story_points"].as_f64().map_or(String::new(), |p| points(p).trim_end_matches(" SP").to_string())),
        field("original_estimate", "Original estimate (2h 30m)", "text", &est("original_estimate_minutes")),
        field("remaining_estimate", "Remaining estimate (1h)", "text", &est("remaining_estimate_minutes")),
        field("due", "Due date", "date", i["due"].as_str().unwrap_or("")),
        field("labels", "Labels (comma separated)", "text", &labels),
        field("description", "Description", "multiline", i["description"].as_str().unwrap_or("")),
    ], "submit": {"id": "jira-save", "label": "Prepare the change", "keys": "ctrl+enter"},
       "note": "Nothing goes to Jira yet: you see exactly what will change and press \u{21b5} on it."})
}

/// The fields of the form that differ from what the issue has now, in the shape `jira_issue_edit` takes, and the status
/// to move to when it was changed.
pub fn changes_from(
    issue: &Value,
    form: &Value,
) -> (serde_json::Map<String, Value>, Option<String>) {
    let i = &issue["issue"];
    let mut changes = serde_json::Map::new();
    let get = |k: &str| form[k].as_str().map(str::trim);
    let est = |k: &str| i[k].as_i64().map_or(String::new(), |m| hm(m * 60));
    let current = |k: &str| -> String {
        match k {
            "summary" => str_of(i, "summary").into(),
            "priority" => str_of(i, "priority").into(),
            "description" => str_of(i, "description").trim().into(),
            "due" => str_of(i, "due").into(),
            "story_points" => i["story_points"].as_f64().map_or(String::new(), |p| {
                points(p).trim_end_matches(" SP").to_string()
            }),
            "original_estimate" => est("original_estimate_minutes"),
            "remaining_estimate" => est("remaining_estimate_minutes"),
            _ => i["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
        }
    };
    for k in [
        "summary",
        "priority",
        "description",
        "due",
        "story_points",
        "original_estimate",
        "remaining_estimate",
        "labels",
    ] {
        let Some(v) = get(k) else { continue };
        // An estimate Jira can't clear is left alone when blanked; everything else compares as typed.
        if v == current(k)
            || (matches!(k, "original_estimate" | "remaining_estimate") && v.is_empty())
        {
            continue;
        }
        changes.insert(k.to_string(), json!(v));
    }
    let status = get("status")
        .filter(|s| !s.is_empty() && *s != str_of(i, "status"))
        .map(String::from);
    (changes, status)
}

pub fn move_form(issue: &Value, opts: &Value) -> Value {
    let i = &issue["issue"];
    let names: Vec<String> = opts["transitions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["name"].as_str().map(String::from))
        .collect();
    let mut f = field(
        "to",
        &format!("Move {} from {} to", str_of(i, "key"), str_of(i, "status")),
        "choice",
        names.first().map_or("", String::as_str),
    );
    f["options"] = options(&names);
    f["required"] = json!(true);
    json!({"type": "form", "title": format!("Move {}", str_of(i, "key")), "fields": [f],
           "submit": {"id": "jira-move-save", "label": "Prepare the move", "keys": "ctrl+enter"},
           "note": "These are the statuses Jira allows from where it is now."})
}

pub fn comment_form(key: &str) -> Value {
    let mut f = field("text", "Comment", "multiline", "");
    f["required"] = json!(true);
    json!({"type": "form", "title": format!("Comment on {key}"), "fields": [f],
           "submit": {"id": "jira-comment-save", "label": "Prepare the comment", "keys": "ctrl+enter"}})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo() -> Value {
        json!({"todo": 3, "text": "AD-5 Wire the thing", "status": "open", "jira": "AD-5", "jira_issue": {
            "key": "AD-5", "status": "In Progress", "status_category": "indeterminate", "sprint": "AD Sprint 9", "story_points": 5.0,
            "estimate_secs": 7200, "remaining_secs": 3600, "spent_secs": 1800, "priority": "High", "labels": ["backend", "urgent", "x"],
            "waiting_to_send": 2}})
    }

    fn issue() -> Value {
        json!({"issue": {"key": "AD-5", "summary": "Wire the thing", "status": "In Progress", "priority": "Medium", "story_points": 5.0,
            "original_estimate_minutes": 120, "remaining_estimate_minutes": 60, "due": "2026-12-01", "labels": ["backend"], "description": "Do it"}})
    }

    #[test]
    fn the_badge_uses_jiras_words_and_colours_and_the_capsules_say_the_rest() {
        assert_eq!(
            (tone("new"), tone("indeterminate"), tone("done")),
            ("muted", "blue", "ok")
        );
        let a = accessories(&todo());
        let texts: Vec<&str> = a.iter().map(|c| c["text"].as_str().unwrap()).collect();
        assert_eq!(texts, ["In Progress", "High", "2 waiting to send"]);
        assert_eq!(a[0]["tone"], "blue");
        assert_eq!(a[1]["tone"], "warn");
        // The title already starts with the key, so the subtitle leaves it out: points, time, labels.
        assert_eq!(
            detail(&todo()),
            "5 SP \u{b7} 1h left of 2h \u{b7} backend, urgent, x"
        );
        let mut timed = todo();
        timed["time"] = json!({"total": 5400});
        assert_eq!(
            detail(&timed),
            "5 SP \u{b7} 1 h 30 m logged \u{b7} 1h left of 2h \u{b7} backend, urgent, x"
        );
        let renamed =
            json!({"text": "Wire it up", "jira_issue": {"key": "AD-5", "estimate_secs": 3600}});
        assert_eq!(detail(&renamed), "AD-5 \u{b7} est 1h");
        assert_eq!(
            detail(&json!({"text": "AD-1 x", "jira_issue": {"key": "AD-1"}})),
            "Jira"
        );
        let done = json!({"jira_issue": {"key": "AD-1", "status": "Done/Prod", "status_category": "done"}});
        assert_eq!(
            accessories(&done)[0],
            json!({"text": "Done/Prod", "tone": "ok"})
        );
    }

    #[test]
    fn sprint_headings_name_the_days_and_jira_tasks_get_their_own_actions() {
        assert_eq!(
            sprint_heading("AD Sprint 9", Some("2026-11-17"), Some("2026-12-01")),
            "AD Sprint 9 \u{b7} 17 Nov \u{2013} 1 Dec"
        );
        assert_eq!(sprint_heading("Backlog", None, None), "Backlog");
        let ids: Vec<String> = actions(&todo())
            .iter()
            .map(|a| a["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, ["jira-edit", "jira-move", "jira-comment", "jira-open"]);
        assert!(
            actions(&json!({"todo": 1})).is_empty(),
            "a plain todo has none"
        );
        let props = preview_props(&todo());
        assert_eq!(
            props[0],
            json!({"label": "Jira status", "value": "In Progress", "tone": "blue"})
        );
        assert!(props
            .iter()
            .any(|p| p["label"] == "Original estimate" && p["value"] == "2 h"));
        assert!(props
            .iter()
            .any(|p| p["label"] == "Waiting for your \u{21b5}"));
    }

    #[test]
    fn the_edit_form_offers_the_statuses_jira_allows_and_only_real_changes_are_sent() {
        let opts = json!({"priorities": ["Highest", "High", "Medium"], "transitions": [{"name": "Done"}, {"name": "To Do"}]});
        let f = edit_form(&issue(), &opts);
        let fields = f["fields"].as_array().unwrap();
        let by = |id: &str| fields.iter().find(|x| x["id"] == id).unwrap().clone();
        assert_eq!(
            by("status")["options"].as_array().unwrap().len(),
            3,
            "the current one and what it can move to"
        );
        assert_eq!(
            (
                by("story_points")["value"].clone(),
                by("original_estimate")["value"].clone(),
                by("labels")["value"].clone()
            ),
            (json!("5"), json!("2h"), json!("backend"))
        );
        assert_eq!(f["submit"]["id"], "jira-save");
        // Untouched: nothing to send. Changed: only what changed, and a new status separately.
        let same = json!({"summary": "Wire the thing", "status": "In Progress", "priority": "Medium", "story_points": "5", "original_estimate": "2h", "remaining_estimate": "1h", "due": "2026-12-01", "labels": "backend", "description": "Do it"});
        let (c, s) = changes_from(&issue(), &same);
        assert!(c.is_empty() && s.is_none(), "{c:?}");
        let edited = json!({"summary": "Wire it", "status": "Done", "priority": "High", "story_points": "8", "original_estimate": "", "labels": "backend, urgent", "due": ""});
        let (c, s) = changes_from(&issue(), &edited);
        assert_eq!(s.as_deref(), Some("Done"));
        let keys: Vec<&str> = c.keys().map(String::as_str).collect();
        assert!(
            keys.contains(&"summary")
                && keys.contains(&"priority")
                && keys.contains(&"story_points")
                && keys.contains(&"labels")
                && keys.contains(&"due"),
            "{keys:?}"
        );
        assert!(
            !keys.contains(&"original_estimate"),
            "a blanked estimate is left alone: Jira can't clear it"
        );
        let mv = move_form(&issue(), &opts);
        assert_eq!(mv["fields"][0]["options"].as_array().unwrap().len(), 2);
        // Jira's transition back to the current status is not a second "In Progress".
        let back = json!({"priorities": ["High", "High"], "transitions": [{"name": "Done"}, {"name": "In Progress"}]});
        let f = edit_form(&issue(), &back);
        let labels = |id: &str| -> Vec<String> {
            f["fields"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["id"] == id)
                .unwrap()["options"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| o["label"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(labels("status"), ["In Progress", "Done"]);
        assert_eq!(labels("priority"), ["Medium", "High"]);
        // Before Jira has answered: the stored status and priority, so the form is drawn at once.
        let f = edit_form(&issue(), &json!({}));
        assert_eq!(
            f["fields"][1]["options"],
            json!([{"id": "In Progress", "label": "In Progress"}])
        );
        assert_eq!(comment_form("AD-5")["submit"]["id"], "jira-comment-save");
    }
}
