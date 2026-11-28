//! Everything Jira holds on a task is read, editable here and sent back only on ↵ (A12.2b): the active-sprint query,
//! the snapshot of every field, one preview per issue that merges edits, a refusal when Jira changed meanwhile, and
//! moves between statuses by the name Jira shows.

use std::sync::{Arc, Mutex};

use chrono::NaiveTime;
use katniss_connect::fake::Server;
use katniss_connect::jira::{Creds, Jira};
use katniss_connect::jira_edit::{normalize, propose_transition, propose_update};
use katniss_connect::jira_sync::{self as sync, Opts};
use katniss_core::day::DayClock;
use katniss_core::integrations as integ;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

const NOW: i64 = 1_764_000_000;

fn clock() -> DayClock {
    DayClock::new(
        chrono_tz::Asia::Kolkata,
        NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
    )
}

fn issue(key: &str) -> Value {
    json!({"key": key, "fields": {
        "summary": "Wire the thing", "status": {"id": "3", "name": "To Do", "statusCategory": {"key": "new"}},
        "issuetype": {"name": "Task"}, "project": {"key": "AD"}, "duedate": "2025-12-01",
        "timeoriginalestimate": 7200, "timeestimate": 3600, "timespent": 1800, "updated": "2025-11-24T10:00:00.000+0530",
        "labels": ["backend"], "priority": {"name": "Medium"}, "customfield_10016": 5.0,
        "description": {"type": "doc", "version": 1, "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Do it well"}]}]},
        "assignee": {"displayName": "Me"}, "reporter": {"displayName": "Boss"},
        "parent": {"key": "AD-1", "fields": {"summary": "The epic"}},
        "components": [{"name": "api"}], "fixVersions": [{"name": "v2"}],
        "customfield_10020": [
            {"id": 7, "name": "AD Sprint 8", "state": "closed"},
            {"id": 9, "name": "AD Sprint 9", "state": "active", "startDate": "2025-11-17T04:00:00.000Z", "endDate": "2025-12-01T04:00:00.000Z"}]}})
}

#[derive(Default)]
struct World {
    issues: Vec<Value>,
}

fn hm_secs(t: &str) -> i64 {
    t.split_whitespace()
        .map(|p| {
            let n: i64 = p[..p.len() - 1].parse().unwrap();
            if p.ends_with('h') {
                n * 3600
            } else {
                n * 60
            }
        })
        .sum()
}

fn fake(world: Arc<Mutex<World>>) -> Server {
    Server::start(move |method, path, body| {
        let mut w = world.lock().unwrap();
        let route = path.split('?').next().unwrap().to_string();
        let key_of = |r: &str| {
            r.trim_start_matches("/rest/api/3/issue/")
                .split('/')
                .next()
                .unwrap()
                .to_string()
        };
        match (method, route.as_str()) {
            ("GET", "/rest/api/3/myself") => (200, json!({"accountId": "me1", "displayName": "Me"}).to_string()),
            ("POST", "/rest/api/3/search/jql") => {
                let issues: Vec<Value> = if body.contains("worklogAuthor") { vec![] } else { w.issues.clone() };
                (200, json!({"issues": issues, "isLast": true}).to_string())
            }
            ("GET", r) if r.ends_with("/worklog") => (200, json!({"worklogs": []}).to_string()),
            ("GET", r) if r.ends_with("/transitions") => (
                200,
                json!({"transitions": [
                    {"id": "11", "name": "Start progress", "to": {"id": "4", "name": "In Progress", "statusCategory": {"key": "indeterminate"}}},
                    {"id": "31", "name": "Finish", "to": {"id": "5", "name": "Done", "statusCategory": {"key": "done"}}}]})
                .to_string(),
            ),
            ("POST", r) if r.ends_with("/transitions") => {
                let id = serde_json::from_str::<Value>(body).unwrap()["transition"]["id"].as_str().unwrap().to_string();
                let (name, cat) = if id == "11" { ("In Progress", "indeterminate") } else { ("Done", "done") };
                let k = key_of(r);
                for i in w.issues.iter_mut().filter(|i| i["key"] == k.as_str()) {
                    i["fields"]["status"] = json!({"id": "9", "name": name, "statusCategory": {"key": cat}});
                }
                (204, String::new())
            }
            ("GET", r) if r.starts_with("/rest/api/3/issue/") => {
                let k = key_of(r);
                w.issues.iter().find(|i| i["key"] == k.as_str()).map_or((404, "{}".into()), |i| (200, i.to_string()))
            }
            ("PUT", r) => {
                let k = key_of(r);
                let f = serde_json::from_str::<Value>(body).unwrap()["fields"].clone();
                for i in w.issues.iter_mut().filter(|i| i["key"] == k.as_str()) {
                    for (name, v) in f.as_object().unwrap() {
                        match name.as_str() {
                            "priority" => i["fields"]["priority"] = v.clone(),
                            "timetracking" => {
                                if let Some(t) = v["originalEstimate"].as_str() { i["fields"]["timeoriginalestimate"] = json!(hm_secs(t)); }
                                if let Some(t) = v["remainingEstimate"].as_str() { i["fields"]["timeestimate"] = json!(hm_secs(t)); }
                            }
                            other => i["fields"][other] = v.clone(),
                        }
                    }
                }
                (204, String::new())
            }
            _ => (404, "{}".into()),
        }
    })
}

fn jira(s: &Server) -> Jira {
    Jira::new(&Creds::new(
        &s.base,
        "me@example.com",
        "SECRET-TOKEN",
        Some(8.0),
    ))
}

fn opts(clock: &DayClock) -> Opts<'_> {
    Opts {
        jql: "assignee = currentUser()",
        active_sprint_only: true,
        worklog_days: 14,
        write_back: true,
        clock,
    }
}

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn setup() -> (Server, Arc<Mutex<World>>, Connection, DayClock) {
    let world = Arc::new(Mutex::new(World {
        issues: vec![issue("AD-5")],
    }));
    let s = fake(world.clone());
    let c = katniss_core::db::open_in_memory().unwrap();
    let clock = clock();
    sync::sync(&c, &jira(&s), &opts(&clock), NOW).unwrap();
    (s, world, c, clock)
}

fn confirm_and_send(c: &Connection, s: &Server, id: i64, now: i64) -> Result<Value, String> {
    let conf = integ::confirm(c, id).unwrap();
    let out = katniss_connect::jira_sync::send(c, &jira(s), &conf, now);
    integ::finish(c, conf, out.clone(), now).unwrap();
    out
}

#[test]
fn only_the_active_sprint_is_asked_for_and_every_field_is_kept() {
    let (s, _w, c, _) = setup();
    let q = s
        .requests()
        .into_iter()
        .find(|r| r.line.starts_with("POST /rest/api/3/search/jql"))
        .unwrap()
        .body;
    assert!(
        q.contains("sprint in openSprints()") && q.contains("(assignee = currentUser())"),
        "{q}"
    );
    assert!(
        q.contains("customfield_10020") && q.contains("customfield_10016"),
        "the sprint and points fields are asked for"
    );
    let row: (String, i64, String, String, f64, i64, i64, String, String, String, String) = c
        .query_row(
            "SELECT sprint_name, sprint_id, sprint_state, status_id, story_points, estimate_secs, remaining_secs, labels, priority, description, parent_key
             FROM jira_issues WHERE key='AD-5'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?, r.get(10)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "AD Sprint 9".into(),
            9,
            "active".into(),
            "3".into(),
            5.0,
            7200,
            3600,
            "[\"backend\"]".into(),
            "Medium".into(),
            "Do it well".into(),
            "AD-1".into()
        ),
        "the active sprint, not the closed one"
    );
}

#[test]
fn edits_merge_into_one_preview_nothing_is_sent_until_enter_and_then_jira_has_them() {
    let (s, w, c, _) = setup();
    let id = propose_update(
        &c,
        "ad-5",
        &obj(json!({"story_points": 8, "labels": "backend, urgent"})),
        "katniss-panel",
        NOW,
    )
    .unwrap()
    .unwrap();
    let id2 = propose_update(&c, "AD-5", &obj(json!({"due": "2025-12-05", "summary": "Wire the thing properly", "remaining_estimate": "30m", "priority": "High"})), "katniss-panel", NOW + 1).unwrap().unwrap();
    assert_eq!(id, id2, "one preview per issue");
    assert_eq!(integ::list(&c, "pending").unwrap().len(), 1);
    let p = integ::get(&c, id).unwrap();
    for want in [
        "Story points**: 5 \u{2192} 8",
        "Labels**: backend \u{2192} backend, urgent",
        "Due date**: 2025-12-01 \u{2192} 2025-12-05",
        "Remaining estimate**: 1h \u{2192} 30m",
        "Priority**: Medium \u{2192} High",
    ] {
        assert!(p.preview.contains(want), "{want} in\n{}", p.preview);
    }
    assert_eq!(s.count("PUT"), 0, "nothing is sent by proposing");
    let inbox: String = c
        .query_row(
            "SELECT body FROM inbox WHERE key=?1",
            [format!("action:{id}")],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        inbox.contains("Priority"),
        "the Inbox row follows the merged preview"
    );

    // Setting a field back to what Jira has drops it from the change.
    propose_update(
        &c,
        "AD-5",
        &obj(json!({"priority": "Medium"})),
        "katniss-panel",
        NOW + 2,
    )
    .unwrap();
    assert!(!integ::get(&c, id).unwrap().preview.contains("Priority"));

    confirm_and_send(&c, &s, id, NOW + 3).unwrap();
    assert_eq!(s.count("PUT"), 1);
    let put = serde_json::from_str::<Value>(
        &s.requests()
            .into_iter()
            .find(|r| r.line.starts_with("PUT"))
            .unwrap()
            .body,
    )
    .unwrap();
    let f = &put["fields"];
    assert_eq!(
        (
            f["customfield_10016"].as_f64(),
            f["duedate"].as_str(),
            f["summary"].as_str()
        ),
        (
            Some(8.0),
            Some("2025-12-05"),
            Some("Wire the thing properly")
        )
    );
    assert_eq!(f["labels"], json!(["backend", "urgent"]));
    assert_eq!(
        f["timetracking"],
        json!({"remainingEstimate": "30m"}),
        "only the estimate that changed"
    );
    assert!(f.get("priority").is_none(), "an unchanged field isn't sent");
    // The snapshot is Jira's own afterwards, and the todo follows.
    let (pts, due, rem): (f64, String, i64) = c
        .query_row(
            "SELECT story_points, due, remaining_secs FROM jira_issues WHERE key='AD-5'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((pts, due.as_str(), rem), (8.0, "2025-12-05", 1800));
    let text: String = c
        .query_row("SELECT text FROM todos WHERE jira='AD-5'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(text, "AD-5 Wire the thing properly");
    assert_eq!(
        w.lock().unwrap().issues[0]["fields"]["summary"],
        "Wire the thing properly"
    );
    assert!(
        integ::confirm(&c, id).is_err(),
        "a second \u{21b5} is refused"
    );
    assert_eq!(s.count("PUT"), 1, "sent once");
}

#[test]
fn reverting_every_change_removes_the_preview_and_a_no_op_is_refused() {
    let (_s, _w, c, _) = setup();
    assert!(propose_update(
        &c,
        "AD-5",
        &obj(json!({"priority": "Medium"})),
        "katniss-panel",
        NOW
    )
    .unwrap_err()
    .to_string()
    .contains("already what Jira has"));
    let id = propose_update(
        &c,
        "AD-5",
        &obj(json!({"priority": "High"})),
        "katniss-panel",
        NOW,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        propose_update(
            &c,
            "AD-5",
            &obj(json!({"priority": "Medium"})),
            "katniss-panel",
            NOW + 1
        )
        .unwrap(),
        None
    );
    assert_eq!(integ::get(&c, id).unwrap().state, "discarded");
    let s: String = c
        .query_row(
            "SELECT state FROM inbox WHERE key=?1",
            [format!("action:{id}")],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(s, "dismissed");
}

#[test]
fn a_change_made_in_jira_meanwhile_stops_the_send_and_says_what_changed() {
    let (s, w, c, _) = setup();
    let id = propose_update(
        &c,
        "AD-5",
        &obj(json!({"priority": "High"})),
        "agent:claude",
        NOW,
    )
    .unwrap()
    .unwrap();
    assert_eq!(integ::get(&c, id).unwrap().created_by, "agent:claude");
    w.lock().unwrap().issues[0]["fields"]["priority"] = json!({"name": "Highest"});
    let err = confirm_and_send(&c, &s, id, NOW + 1).unwrap_err();
    assert!(
        err.contains("Priority was changed in Jira meanwhile") && err.contains("Highest"),
        "{err}"
    );
    assert_eq!(s.count("PUT"), 0);
    assert_eq!(
        integ::get(&c, id).unwrap().state,
        "pending",
        "it waits, with the reason"
    );
}

#[test]
fn a_move_goes_by_the_status_name_jira_shows_and_unknown_ones_list_the_choices() {
    let (s, _w, c, _) = setup();
    let id = propose_transition(&c, "AD-5", "In Progress", "katniss-panel", NOW).unwrap();
    assert!(integ::get(&c, id)
        .unwrap()
        .preview
        .contains("To Do \u{2192} In Progress"));
    assert!(
        propose_transition(&c, "AD-5", "to do", "katniss-panel", NOW)
            .unwrap_err()
            .to_string()
            .contains("already")
    );
    assert_eq!(s.count("POST /rest/api/3/issue/AD-5/transitions"), 0);
    confirm_and_send(&c, &s, id, NOW + 1).unwrap();
    assert_eq!(s.count("POST /rest/api/3/issue/AD-5/transitions"), 1);
    let (status, cat): (String, String) = c
        .query_row(
            "SELECT status, status_category FROM jira_issues WHERE key='AD-5'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (status.as_str(), cat.as_str()),
        ("In Progress", "indeterminate")
    );
    let bad = propose_transition(&c, "AD-5", "Blocked", "katniss-panel", NOW + 2).unwrap();
    let err = confirm_and_send(&c, &s, bad, NOW + 3).unwrap_err();
    assert!(
        err.contains("doesn't offer") && err.contains("Done"),
        "{err}"
    );
}

#[test]
fn what_is_typed_is_checked_before_it_becomes_a_preview() {
    assert_eq!(
        normalize("story_points", &json!("3.5")).unwrap(),
        json!(3.5)
    );
    assert!(normalize("story_points", &json!("lots")).is_err());
    assert_eq!(
        normalize("original_estimate", &json!("1h 30m")).unwrap(),
        json!(5400)
    );
    assert!(normalize("original_estimate", &json!(""))
        .unwrap_err()
        .contains("can't clear"));
    assert!(
        normalize("labels", &json!("two words"))
            .unwrap_err()
            .contains("single words"),
        "a label has no space"
    );
    assert!(normalize("labels", &json!(["two words"])).is_err());
    assert_eq!(
        normalize("labels", &json!("a, b ,a")).unwrap(),
        json!(["a", "b"])
    );
    assert!(normalize("due", &json!("tomorrow")).is_err());
    assert_eq!(normalize("due", &json!("")).unwrap(), Value::Null);
    assert!(normalize("summary", &json!("one\ntwo")).is_err());
    assert!(normalize("assignee", &json!("x"))
        .unwrap_err()
        .contains("can't be edited"));
}
