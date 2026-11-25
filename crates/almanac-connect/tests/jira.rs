//! Jira against a fake Jira server (A12.2 acceptance): an assigned issue is one todo however often it syncs, a worklog
//! made in Jira appears once, one made in Almanac is sent once and only after ↵, and a 401 is an Inbox warning.

use std::sync::{Arc, Mutex};

use almanac_connect::fake::Server;
use almanac_connect::jira::{Creds, Jira};
use almanac_connect::jira_sync::{self as sync, Opts};
use almanac_core::day::DayClock;
use almanac_core::integrations as integ;
use chrono::NaiveTime;
use rusqlite::Connection;
use serde_json::{json, Value};

const NOW: i64 = 1_764_000_000; // 2025-11-24 16:00 UTC

fn clock() -> DayClock {
    DayClock::new(
        chrono_tz::Asia::Kolkata,
        NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
    )
}

fn issue(key: &str, summary: &str, cat: &str, status: &str) -> Value {
    json!({"key": key, "fields": {"summary": summary, "status": {"name": status, "statusCategory": {"key": cat}},
        "issuetype": {"name": "Task"}, "project": {"key": "AD"}, "duedate": "2025-12-01",
        "timeoriginalestimate": 7200, "updated": "2025-11-24T10:00:00.000+0530"}})
}

#[derive(Default)]
struct World {
    queue: Vec<Value>,
    worklogs: Vec<Value>,
    /// What the worklog query finds, when it differs from the queue.
    logged: Option<Vec<Value>>,
    status: u16,
}

fn fake(world: Arc<Mutex<World>>) -> Server {
    Server::start(move |method, path, body| {
        let w = world.lock().unwrap();
        if w.status != 200 {
            return (
                w.status,
                json!({"errorMessages": ["bad token"]}).to_string(),
            );
        }
        match (method, path.split('?').next().unwrap()) {
            ("GET", "/rest/api/3/myself") => (200, json!({"accountId": "me1", "displayName": "Me"}).to_string()),
            ("POST", "/rest/api/3/search/jql") => {
                let issues: Vec<Value> = if body.contains("worklogAuthor") {
                    w.logged.clone().unwrap_or_else(|| w.queue.clone())
                } else if body.contains("key in") {
                    vec![issue("AD-2", "Old thing", "done", "Done")]
                } else {
                    w.queue.clone()
                };
                (200, json!({"issues": issues, "isLast": true}).to_string())
            }
            ("GET", p) if p.ends_with("/worklog") => (200, json!({"worklogs": w.worklogs}).to_string()),
            ("POST", p) if p.ends_with("/worklog") => (201, json!({"id": "9001"}).to_string()),
            ("POST", p) if p.ends_with("/transitions") => (204, String::new()),
            ("GET", p) if p.ends_with("/transitions") => (
                200,
                json!({"transitions": [{"id": "31", "name": "Finish", "to": {"name": "Done", "statusCategory": {"key": "done"}}}]}).to_string(),
            ),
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

fn opts(clock: &DayClock, write_back: bool) -> Opts<'_> {
    Opts {
        jql: "assignee = currentUser()",
        active_sprint_only: false,
        worklog_days: 14,
        write_back,
        clock,
    }
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn an_assigned_issue_is_one_todo_and_nothing_is_sent_by_syncing() {
    let world = Arc::new(Mutex::new(World {
        queue: vec![issue(
            "AD-1",
            "Fix the thing",
            "indeterminate",
            "In Progress",
        )],
        status: 200,
        ..World::default()
    }));
    let s = fake(world);
    let c = almanac_core::db::open_in_memory().unwrap();
    let clock = clock();
    for _ in 0..2 {
        sync::sync(&c, &jira(&s), &opts(&clock, true), NOW).unwrap();
    }
    assert_eq!(
        count(&c, "SELECT count(*) FROM todos WHERE source_kind='jira'"),
        1
    );
    let (text, jira_alias, due): (String, String, String) = c
        .query_row("SELECT text, jira, due FROM todos", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(
        (text.as_str(), jira_alias.as_str(), due.as_str()),
        ("AD-1 Fix the thing", "AD-1", "2025-12-01")
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM jira_issues WHERE in_queue=1"),
        1
    );
    assert_eq!(s.count("POST /rest/api/3/issue"), 0, "reading never posts");
    assert!(s.requests().iter().all(|r| r.auth.starts_with("Basic ")));
}

#[test]
fn an_issue_that_leaves_the_sprint_settles_its_todo_by_itself_and_reopens_when_it_returns() {
    let world = Arc::new(Mutex::new(World {
        queue: vec![
            issue("AD-2", "Old thing", "indeterminate", "In Progress"),
            issue("AD-3", "Moved on", "indeterminate", "In Progress"),
        ],
        status: 200,
        ..World::default()
    }));
    let s = fake(world.clone());
    let c = almanac_core::db::open_in_memory().unwrap();
    let clock = clock();
    sync::sync(&c, &jira(&s), &opts(&clock, false), NOW).unwrap();
    // AD-2 finished (the fake's `key in` answer says Done), AD-3 just left the sprint (the fake only knows AD-2, so AD-3 is gone).
    world.lock().unwrap().queue.clear();
    let mut reports = Vec::new();
    for _ in 0..2 {
        reports.push(sync::sync(&c, &jira(&s), &opts(&clock, false), NOW + 60).unwrap());
    }
    assert_eq!(reports[0].dropped, 2);
    assert_eq!(
        reports[1].dropped, 0,
        "the second run has nothing left to settle"
    );
    let st = |key: &str| -> String {
        c.query_row("SELECT status FROM todos WHERE jira=?1", [key], |r| {
            r.get(0)
        })
        .unwrap()
    };
    assert_eq!(st("AD-2"), "done", "Jira says done");
    assert_eq!(st("AD-3"), "dropped", "not in the sprint any more");
    assert_eq!(
        count(&c, "SELECT count(*) FROM todos"),
        2,
        "nothing is deleted"
    );
    assert_eq!(
        count(&c, "SELECT count(*) FROM pending_actions"),
        0,
        "nothing to confirm"
    );
    // AD-3 comes back into the sprint: its todo opens again. A todo the person dropped themselves stays dropped.
    world.lock().unwrap().queue = vec![issue("AD-3", "Moved on", "indeterminate", "In Progress")];
    let r = sync::sync(&c, &jira(&s), &opts(&clock, false), NOW + 120).unwrap();
    assert_eq!(r.reopened, 1);
    assert_eq!(st("AD-3"), "open");
    c.execute("UPDATE todos SET status='dropped' WHERE jira='AD-3'", [])
        .unwrap();
    c.execute(
        "UPDATE jira_issues SET closed_by_sync=0 WHERE key='AD-3'",
        [],
    )
    .unwrap();
    sync::sync(&c, &jira(&s), &opts(&clock, false), NOW + 180).unwrap();
    assert_eq!(st("AD-3"), "dropped", "the person's own choice is kept");
}

#[test]
fn a_worklog_made_in_jira_appears_once_and_a_worklog_made_here_is_sent_once_after_enter() {
    let mine = json!({"id": "700", "author": {"accountId": "me1"}, "started": "2025-11-24T10:00:00.000+0530",
                      "timeSpentSeconds": 1800, "comment": {"type": "doc", "version": 1, "content": [{"type": "paragraph", "content": [{"type": "text", "text": "pairing"}]}]}});
    let theirs = json!({"id": "701", "author": {"accountId": "other"}, "started": "2025-11-24T11:00:00.000+0530", "timeSpentSeconds": 3600});
    let world = Arc::new(Mutex::new(World {
        queue: vec![issue(
            "AD-1",
            "Fix the thing",
            "indeterminate",
            "In Progress",
        )],
        worklogs: vec![mine, theirs],
        logged: None,
        status: 200,
    }));
    let s = fake(world);
    let c = almanac_core::db::open_in_memory().unwrap();
    let clock = clock();
    for _ in 0..2 {
        sync::sync(&c, &jira(&s), &opts(&clock, true), NOW).unwrap();
    }
    assert_eq!(
        count(&c, "SELECT count(*) FROM time_entries WHERE source='jira'"),
        1,
        "mine once, theirs never"
    );
    let note: String = c
        .query_row("SELECT note FROM time_entries", [], |r| r.get(0))
        .unwrap();
    assert_eq!(note, "pairing");

    // Work done here: 1 h typed on the todo.
    let todo: i64 = c
        .query_row("SELECT id FROM todos", [], |r| r.get(0))
        .unwrap();
    almanac_core::worklog::add(
        &c,
        &clock,
        todo,
        3600,
        Some(clock.day_of(NOW)),
        Some("fixing"),
        NOW,
    )
    .unwrap();
    sync::sync(&c, &jira(&s), &opts(&clock, true), NOW + 10).unwrap();
    sync::sync(&c, &jira(&s), &opts(&clock, true), NOW + 20).unwrap();
    let pending = integ::list(&c, "pending").unwrap();
    let wl: Vec<_> = pending.iter().filter(|p| p.kind == "worklog").collect();
    assert_eq!(wl.len(), 1, "one preview for the day");
    assert!(
        wl[0].preview.contains("AD-1") && wl[0].preview.contains("1 h"),
        "{}",
        wl[0].preview
    );
    assert_eq!(
        s.count("POST /rest/api/3/issue/AD-1/worklog"),
        0,
        "nothing is sent before ↵"
    );

    let conf = integ::confirm(&c, wl[0].id).unwrap();
    let out = sync::send(&c, &jira(&s), &conf, NOW + 30);
    integ::finish(&c, conf, out, NOW + 30).unwrap();
    assert_eq!(s.count("POST /rest/api/3/issue/AD-1/worklog"), 1);
    assert_eq!(
        count(
            &c,
            "SELECT count(*) FROM time_entries WHERE external_id='9001'"
        ),
        1
    );
    // The next sync neither re-proposes it nor reads our own worklog back as a second entry.
    sync::sync(&c, &jira(&s), &opts(&clock, true), NOW + 40).unwrap();
    assert!(integ::list(&c, "pending")
        .unwrap()
        .iter()
        .all(|p| p.kind != "worklog"));
    assert_eq!(count(&c, "SELECT count(*) FROM time_entries"), 2);
}

#[test]
fn the_daily_limit_trims_the_proposal() {
    let world = Arc::new(Mutex::new(World {
        queue: vec![issue("AD-1", "Fix", "indeterminate", "In Progress")],
        status: 200,
        ..World::default()
    }));
    let s = fake(world);
    let c = almanac_core::db::open_in_memory().unwrap();
    let clock = clock();
    sync::sync(&c, &jira(&s), &opts(&clock, true), NOW).unwrap();
    let todo: i64 = c
        .query_row("SELECT id FROM todos", [], |r| r.get(0))
        .unwrap();
    almanac_core::worklog::add(
        &c,
        &clock,
        todo,
        3600 * 5,
        Some(clock.day_of(NOW)),
        None,
        NOW,
    )
    .unwrap();
    almanac_core::worklog::add(
        &c,
        &clock,
        todo,
        3600 * 5,
        Some(clock.day_of(NOW)),
        None,
        NOW,
    )
    .unwrap();
    sync::sync(&c, &jira(&s), &opts(&clock, true), NOW + 5).unwrap();
    let p = &integ::list(&c, "pending").unwrap()[0];
    assert!(p.preview.contains("8 h"), "{}", p.preview);
    assert!(p.preview.contains("daily limit"), "{}", p.preview);
}

#[test]
fn a_401_is_an_inbox_warning_and_the_token_is_never_in_it() {
    let world = Arc::new(Mutex::new(World {
        status: 401,
        ..World::default()
    }));
    let s = fake(world);
    let c = almanac_core::db::open_in_memory().unwrap();
    let clock = clock();
    let err = sync::sync(&c, &jira(&s), &opts(&clock, true), NOW).unwrap_err();
    assert!(err.is_auth());
    let (title, body): (String, String) = c
        .query_row(
            "SELECT title, body FROM inbox WHERE key='jira:auth'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert!(title.contains("refused") && !format!("{err}{title}{body}").contains("SECRET-TOKEN"));
    let (_, last_error) = integ::health(&c, "jira").unwrap();
    assert!(last_error.unwrap().contains("bad token"));
}

#[test]
fn time_logged_on_an_issue_that_is_not_assigned_to_me_makes_no_todo() {
    let mine = json!({"id": "800", "author": {"accountId": "me1"}, "started": "2025-11-24T10:00:00.000+0530", "timeSpentSeconds": 1800});
    let world = Arc::new(Mutex::new(World {
        queue: vec![issue(
            "AD-1",
            "Assigned to me",
            "indeterminate",
            "In Progress",
        )],
        logged: Some(vec![issue(
            "AD-7",
            "Someone else's, I helped",
            "indeterminate",
            "In Progress",
        )]),
        worklogs: vec![mine],
        status: 200,
    }));
    let s = fake(world);
    let c = almanac_core::db::open_in_memory().unwrap();
    let clock = clock();
    sync::sync(&c, &jira(&s), &opts(&clock, false), NOW).unwrap();
    let keys: Vec<String> = {
        let mut st = c.prepare("SELECT jira FROM todos").unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(keys, ["AD-1"], "only the assigned issue is a todo");
    assert_eq!(
        count(&c, "SELECT count(*) FROM time_entries"),
        0,
        "no todo to hold the time"
    );
}
