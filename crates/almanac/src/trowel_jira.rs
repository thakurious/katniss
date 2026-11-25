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

/// A row of the Jira sprint view: the status glyph from Jira's category, the summary, the key inline, and one tag, the
/// most important first: the running timer, "N waiting" (changes wait to be sent), a blocking status by name, the due
/// date. Jira's status name, points, estimates and labels are in the preview. `i` is one of `jira_issues`' issues and
/// `t` the todo that carries it.
pub fn issue_row(i: &Value, t: &Value, today: &str, group: &str, now: i64) -> Value {
    let mut row = crate::trowel_todos::todo_row_at(t, today, group, now);
    let key = str_of(i, "key");
    if let Some(s) = i["summary"].as_str().filter(|s| !s.trim().is_empty()) {
        row["title"] = json!(s);
    }
    row["subtitle"] = json!(key);
    let waiting = t["jira_issue"]["waiting_to_send"]
        .as_i64()
        .or_else(|| i["changes_waiting_to_send"].as_i64())
        .filter(|n| *n > 0);
    let due = i["due"].as_str().or_else(|| t["due"].as_str());
    let tag = crate::trowel_worklog::timer_tag(t, now)
        .or_else(|| waiting.map(|n| json!({"text": format!("{n} waiting"), "tone": "accent"})))
        .or_else(|| crate::trowel_todos::blocked_tag(t))
        .or_else(|| {
            due.filter(|_| str_of(i, "status_category") != "done")
                .map(|d| crate::trowel_todos::due_tag(d, today))
        });
    row["accessories"] = json!(tag.into_iter().collect::<Vec<_>>());
    if let Some(k) = row["keywords"].as_array_mut() {
        for f in [&i["type"], &i["parent"]["summary"], &i["parent"]["key"]] {
            if let Some(x) = f.as_str() {
                k.push(json!(x));
            }
        }
    }
    row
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

/// The properties a Jira todo's preview gets, from `jira_issue` (the todo's own) and, when it could be read, the whole
/// issue (`issue`, the `jira_issue` op's `issue`): Jira's status in its colours, sprint, points, the estimate, remaining
/// and logged time on one line, priority, labels, the parent, and what waits to be sent.
pub fn preview_props(t: &Value, issue: Option<&Value>) -> Vec<Value> {
    let j = &t["jira_issue"];
    if j.is_null() {
        return Vec::new();
    }
    let mut p = vec![
        json!({"label": "Status", "value": str_of(j, "status"), "tone": tone(str_of(j, "status_category"))}),
    ];
    if let Some(s) = j["sprint"].as_str() {
        p.push(json!({"label": "Sprint", "value": s}));
    }
    if let Some(x) = j["story_points"].as_f64() {
        p.push(json!({"label": "Story points", "value": points(x).trim_end_matches(" SP")}));
    }
    let secs = |k: &str| j[k].as_i64().filter(|s| *s > 0);
    let mut est: Vec<String> = Vec::new();
    est.extend(secs("estimate_secs").map(short));
    est.extend(secs("remaining_secs").map(|s| format!("{} left", short(s))));
    est.extend(secs("spent_secs").map(|s| format!("{} logged", short(s))));
    if !est.is_empty() {
        p.push(json!({"label": "Estimate", "value": est.join(" \u{b7} ")}));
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
    if let Some(parent) = issue.map(|i| &i["parent"]).filter(|x| x.is_object()) {
        let k = str_of(parent, "key");
        let v = match parent["summary"].as_str() {
            Some(s) if !s.is_empty() => format!("{k} {s}"),
            _ => k.to_string(),
        };
        p.push(json!({"label": "Parent", "value": v}));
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
    json!({"type": "form", "title": format!("{key} in Jira"),
       "description": "Nothing goes to Jira yet: you see exactly what will change and press \u{21b5} on it.", "fields": [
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
    json!({"type": "form", "title": format!("Move {}", str_of(i, "key")),
           "description": "These are the statuses Jira allows from where it is now. Nothing moves until you press \u{21b5} on the change.",
           "fields": [f],
           "submit": {"id": "jira-move-save", "label": "Prepare the move", "keys": "ctrl+enter"},
           "note": "These are the statuses Jira allows from where it is now."})
}

pub fn comment_form(key: &str) -> Value {
    let mut f = field("text", "Comment", "multiline", "");
    f["required"] = json!(true);
    json!({"type": "form", "title": format!("Comment on {key}"),
           "description": "Nothing goes to Jira until you press \u{21b5} on the preview.", "fields": [f],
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
    fn a_jira_row_is_a_glyph_the_summary_the_key_and_one_tag() {
        assert_eq!(
            (tone("new"), tone("indeterminate"), tone("done")),
            ("muted", "blue", "ok")
        );
        let i = json!({"key": "AD-5", "summary": "Wire the thing", "status_category": "indeterminate", "type": "Story",
                       "parent": {"key": "AD-1", "summary": "Payments"}, "due": "2026-11-20"});
        let r = issue_row(&i, &todo(), "2026-11-25", "AD Sprint 9", 0);
        assert_eq!(r["title"], "Wire the thing");
        assert_eq!(r["subtitle"], "AD-5");
        assert_eq!(r["glyph"], json!({"kind": "half", "tone": "info"}));
        // What waits to be sent beats the due date; Jira's status name, points and labels are not on the row.
        assert_eq!(
            r["accessories"],
            json!([{"text": "2 waiting", "tone": "accent"}])
        );
        let kw = r["keywords"].to_string();
        for k in ["AD-5", "In Progress", "backend", "Story", "Payments"] {
            assert!(kw.contains(k), "{k} in {kw}");
        }
        // A running timer is the tag; then a blocking status by its name; then the due date.
        let mut timed = todo();
        timed["time"] = json!({"running_since": 100});
        assert_eq!(
            issue_row(&i, &timed, "2026-11-25", "g", 100 + 754)["accessories"],
            json!([{"text": "● 12:34", "tone": "accent"}])
        );
        let mut blocked = todo();
        blocked["jira_issue"]["waiting_to_send"] = json!(0);
        blocked["jira_issue"]["status"] = json!("Blocked");
        assert_eq!(
            issue_row(&i, &blocked, "2026-11-25", "g", 0)["accessories"],
            json!([{"text": "Blocked", "tone": "warn"}])
        );
        blocked["jira_issue"]["status"] = json!("In Progress");
        assert_eq!(
            issue_row(&i, &blocked, "2026-11-25", "g", 0)["accessories"],
            json!([{"text": "Fri", "tone": "warn"}])
        );
        let done = json!({"todo": 9, "text": "AD-1 x", "status": "open", "jira": "AD-1",
                          "jira_issue": {"key": "AD-1", "status": "Done/Prod", "status_category": "done"}});
        let d = issue_row(
            &json!({"key": "AD-1", "summary": "x", "status_category": "done", "due": "2026-11-01"}),
            &done,
            "2026-11-25",
            "g",
            0,
        );
        assert_eq!(d["glyph"], json!({"kind": "tick", "tone": "success"}));
        assert_eq!(
            d["accessories"],
            json!([]),
            "a finished task's due date says nothing"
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
        let issue = json!({"key": "AD-5", "parent": {"key": "AD-1", "summary": "Payments"}});
        let props = preview_props(&todo(), Some(&issue));
        assert_eq!(
            props[0],
            json!({"label": "Status", "value": "In Progress", "tone": "blue"})
        );
        // Estimate, remaining and logged on one line.
        assert!(
            props.iter().any(|p| p["label"] == "Estimate"
                && p["value"] == "2 h \u{b7} 1 h left \u{b7} 30 m logged"),
            "{props:?}"
        );
        assert!(props
            .iter()
            .any(|p| p["label"] == "Parent" && p["value"] == "AD-1 Payments"));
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
