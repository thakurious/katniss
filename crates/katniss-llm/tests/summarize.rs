//! Session summaries end to end against the fake `claude`: which sessions are picked, what the model
//! is given, batching, re-summarising, waiting under the usage guard, and that nothing is stored twice.

mod common;

use std::sync::atomic::AtomicBool;

use common::{fake, set_usage};
use katniss_llm::summarize::{self, Step};
use katniss_llm::Error;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

const NOW: i64 = 1_800_000_000;

fn project(conn: &Connection, id: i64, name: &str, excluded: bool) {
    conn.execute(
        "INSERT INTO projects(id, key, name, excluded, created_at) VALUES(?1, ?2, ?3, ?4, 0)",
        params![id, format!("github.com/o/{name}"), name, excluded],
    )
    .unwrap();
}

/// A settled session with `turns` prompts and an answer, in project `project` (None = unfiled).
fn session(conn: &Connection, id: &str, project: Option<i64>, turns: i64, last_at: i64) {
    conn.execute(
        "INSERT INTO sessions(id, tool, project_id, branch, title, started_at, last_at, turns, settled, meta)
         VALUES(?1, 'claude', ?2, 'ad-1483-mandates', 'Mandates', ?3, ?4, ?5, 1, ?6)",
        params![
            id,
            project,
            last_at - 600,
            last_at,
            turns,
            json!({"files_edited":["src/mandate.rs"],"commands":[{"kind":"test","cmd":"cargo test"}]}).to_string()
        ],
    )
    .unwrap();
    for i in 0..turns {
        conn.execute(
            "INSERT INTO session_turns(session_id, uid, ts, role, final, text) VALUES(?1, ?2, ?3, 'user', 0, ?4)",
            params![id, format!("u{i}"), last_at - 600 + i, format!("prompt {i} of {id}")],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO session_turns(session_id, uid, ts, role, final, text) VALUES(?1, 'a1', ?2, 'assistant', 1, ?3)",
        params![id, last_at, format!("All done for {id}.")],
    )
    .unwrap();
}

fn summary(conn: &Connection, id: &str) -> Option<Value> {
    let s: Option<String> = conn
        .query_row("SELECT summary FROM sessions WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    s.map(|s| serde_json::from_str(&s).unwrap())
}

fn step(c: &katniss_llm::Client, conn: &Connection, now: i64) -> Result<Step, Error> {
    summarize::step(c, conn, &AtomicBool::new(false), now)
}

#[test]
fn only_settled_unsummarised_sessions_of_included_projects_are_picked() {
    let conn = katniss_core::db::open_in_memory().unwrap();
    project(&conn, 1, "acme", false);
    project(&conn, 2, "secret", true);
    session(&conn, "claude:a", Some(1), 3, NOW - 100);
    session(&conn, "claude:b", None, 1, NOW - 200); // unfiled is fine
    session(&conn, "claude:c", Some(2), 3, NOW - 300); // excluded project
    session(&conn, "claude:d", Some(1), 0, NOW - 400); // no prompts: nothing to summarise
    conn.execute("UPDATE sessions SET settled=0 WHERE id='claude:b'", [])
        .unwrap();
    session(&conn, "claude:e", Some(1), 2, NOW - 500);
    conn.execute(
        "UPDATE sessions SET summary='{}', summarized_turns=2 WHERE id='claude:e'",
        [],
    )
    .unwrap();
    assert_eq!(summarize::pending(&conn, 10).unwrap(), vec!["claude:a"]);
    assert_eq!(summarize::count_pending(&conn).unwrap(), 1);

    // A resumed session counts again once it has grown by ten prompts, not before.
    conn.execute("UPDATE sessions SET turns=11 WHERE id='claude:e'", [])
        .unwrap();
    assert_eq!(summarize::count_pending(&conn).unwrap(), 1);
    conn.execute("UPDATE sessions SET turns=12 WHERE id='claude:e'", [])
        .unwrap();
    assert_eq!(
        summarize::pending(&conn, 10).unwrap(),
        vec!["claude:a", "claude:e"]
    );
}

#[test]
fn the_input_has_what_the_plan_lists_and_keeps_first_and_last_prompts() {
    let conn = katniss_core::db::open_in_memory().unwrap();
    project(&conn, 1, "acme", false);
    session(&conn, "claude:long", Some(1), 60, NOW);
    conn.execute(
        "INSERT INTO commits(sha, project_id, ts, subject) VALUES('abc', 1, ?1, 'feat: mandate retries')",
        [NOW - 300],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO commits(sha, project_id, ts, subject, superseded_by) VALUES('old', 1, ?1, 'rebased away', 'abc')",
        [NOW - 300],
    )
    .unwrap();
    for n in 0..4 {
        conn.execute(
            "INSERT INTO session_turns(session_id, uid, ts, role, final, text) VALUES('claude:long', ?1, ?2, 'assistant', 1, ?3)",
            params![format!("f{n}"), NOW + 1 + n, format!("final answer {n}")],
        )
        .unwrap();
    }
    let p = &summarize::prepare(&conn, &["claude:long".into()]).unwrap()[0];
    let t = &p.text;
    assert_eq!(p.turns, 60);
    for needle in [
        "=== session s1 ===",
        "project: acme",
        "branch: ad-1483-mandates",
        "title given by the tool: Mandates",
        "1. prompt 0 of claude:long",
        "prompts left out",
        "60. prompt 59 of claude:long",
        "- src/mandate.rs",
        "test: cargo test",
        "feat: mandate retries",
    ] {
        assert!(t.contains(needle), "{needle} missing from:\n{t}");
    }
    assert!(!t.contains("prompt 25 of"), "the middle is elided");
    assert!(
        !t.contains("rebased away"),
        "superseded commits are not listed"
    );
    // Only the last three final answers.
    assert!(
        t.contains("final answer 3")
            && t.contains("final answer 1")
            && !t.contains("final answer 0")
    );
    assert!(t.contains("from: 2027-01-1") || t.contains("UTC"), "{t}");
}

#[test]
fn a_run_stores_summaries_in_batches_of_ten_and_a_second_run_changes_nothing() {
    let (f, client, conn) = fake("sum-batches");
    std::fs::write(f.root.join("mode"), "summaries").unwrap();
    project(&conn, 1, "acme", false);
    for i in 0..12 {
        session(&conn, &format!("claude:{i:02}"), Some(1), 2, NOW - 1000 + i);
    }
    assert_eq!(
        step(&client, &conn, NOW),
        Ok(Step::Done {
            applied: 10,
            more: true
        })
    );
    assert_eq!(
        step(&client, &conn, NOW + 1),
        Ok(Step::Done {
            applied: 2,
            more: false
        })
    );
    assert_eq!(step(&client, &conn, NOW + 2), Ok(Step::Idle));
    assert_eq!(
        std::fs::read_to_string(f.root.join("count"))
            .unwrap()
            .trim(),
        "2",
        "no third call"
    );

    let s = summary(&conn, "claude:11").unwrap(); // newest = first in the batch = ref s1
    assert_eq!(s["title"], json!("Summary of s1"));
    assert_eq!(s["written_by"], json!("claude/haiku"));
    assert!(s.get("ref").is_none(), "the batch ref is not stored");
    let (turns, n): (i64, i64) = conn
        .query_row("SELECT summarized_turns, (SELECT count(*) FROM sessions WHERE summary IS NOT NULL) FROM sessions WHERE id='claude:00'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((turns, n), (2, 12));
    // The batch the model saw carried refs s1..s10 for ten distinct sessions.
    let first_input = std::fs::read_to_string(f.root.join("stdin")).unwrap();
    assert!(
        first_input.contains("=== session s1 ===") && !first_input.contains("session s10"),
        "second batch has two"
    );
}

#[test]
fn sessions_the_model_skips_stay_pending_and_a_useless_answer_is_an_error() {
    let (f, client, conn) = fake("sum-omit");
    project(&conn, 1, "acme", false);
    for i in 0..3 {
        session(&conn, &format!("claude:{i}"), Some(1), 2, NOW - 100 * i);
    }
    std::fs::write(f.root.join("mode"), "omit_second").unwrap();
    assert_eq!(
        step(&client, &conn, NOW),
        Ok(Step::Done {
            applied: 2,
            more: true
        })
    );
    assert!(
        summary(&conn, "claude:1").is_none(),
        "the skipped session is still pending"
    );
    // Asked about that one alone it is ref s1, which the fake answers.
    std::fs::write(f.root.join("mode"), "summaries").unwrap();
    assert_eq!(
        step(&client, &conn, NOW + 1),
        Ok(Step::Done {
            applied: 1,
            more: false
        })
    );

    // An answer that names none of the sessions must not look like progress.
    let (f2, client2, conn2) = fake("sum-useless");
    project(&conn2, 1, "acme", false);
    session(&conn2, "claude:x", Some(1), 2, NOW);
    std::fs::write(f2.root.join("mode"), "omit_second").unwrap(); // only s1 exists → answered
    assert!(step(&client2, &conn2, NOW).is_ok());
    session(&conn2, "claude:y", Some(1), 2, NOW);
    conn2
        .execute("UPDATE sessions SET summary=NULL WHERE id='claude:x'", [])
        .unwrap();
    // Make the model answer for refs that were never asked.
    std::fs::write(f2.root.join("mode"), "ok").unwrap(); // {"title":"hello"} fails the schema twice
    let e = step(&client2, &conn2, NOW + 1).unwrap_err();
    assert!(matches!(e, Error::Failed(_)), "{e:?}");
}

#[test]
fn a_resumed_session_is_summarised_again_with_its_earlier_summary_as_context() {
    let (f, client, conn) = fake("sum-resume");
    std::fs::write(f.root.join("mode"), "summaries").unwrap();
    project(&conn, 1, "acme", false);
    session(&conn, "claude:r", Some(1), 2, NOW - 5000);
    assert!(step(&client, &conn, NOW).is_ok());
    assert_eq!(step(&client, &conn, NOW), Ok(Step::Idle));
    // Ten more prompts arrive.
    conn.execute("UPDATE sessions SET turns=12 WHERE id='claude:r'", [])
        .unwrap();
    assert_eq!(
        step(&client, &conn, NOW + 10),
        Ok(Step::Done {
            applied: 1,
            more: false
        })
    );
    let input = std::fs::read_to_string(f.root.join("stdin")).unwrap();
    assert!(
        input.contains("earlier summary") && input.contains("Summary of s1"),
        "{input}"
    );
    let turns: i64 = conn
        .query_row("SELECT summarized_turns FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(turns, 12);
}

#[test]
fn under_usage_pressure_bulk_waits_without_touching_anything_and_remembers_since_when() {
    let (f, client, conn) = fake("sum-wait");
    std::fs::write(f.root.join("mode"), "summaries").unwrap();
    project(&conn, 1, "acme", false);
    session(&conn, "claude:w", Some(1), 2, NOW - 5000);
    set_usage(&f, 80.0);
    let e = step(&client, &conn, NOW).unwrap_err();
    let Error::Wait { until, .. } = e else {
        panic!("{e:?}")
    };
    assert!(until > NOW);
    assert!(summary(&conn, "claude:w").is_none());
    assert!(
        std::fs::read_to_string(f.root.join("count")).is_err(),
        "claude wasn't run"
    );
    let since: String = conn
        .query_row(
            "SELECT value FROM meta WHERE key='llm.bulk_waiting_since'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(since, NOW.to_string());
    // Still blocked 13 h later: the work has waited long enough for the fallback to take it.
    let later = NOW + 13 * 3600;
    let e = step(&client, &conn, later).unwrap_err();
    // The fake LiteLLM answers {"title":"from grok"}: not a summary batch, so it fails validation and stores nothing.
    assert!(
        matches!(&e, Error::Failed(m) if m.contains("schema")),
        "{e:?}"
    );
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM llm_usage WHERE provider='litellm'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2,
        "the fallback took the call after 12 h of waiting"
    );
    assert!(summary(&conn, "claude:w").is_none());
    // Pressure gone: it runs, and the "waiting since" note is cleared.
    set_usage(&f, 10.0);
    assert!(step(&client, &conn, later + 120).is_ok());
    let left: i64 = conn
        .query_row(
            "SELECT count(*) FROM meta WHERE key='llm.bulk_waiting_since'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_project_hint_files_an_unfiled_session_only_when_it_names_exactly_one_project() {
    let (f, client, conn) = fake("sum-refile");
    project(&conn, 1, "acme", false);
    session(&conn, "claude:u", None, 2, NOW);
    let sent = summarize::prepare(&conn, &["claude:u".into()]).unwrap();
    let answer = |hint: Value| {
        json!({"summaries":[{"ref":"s1","title":"t","goal":"g","outcome":"done","what_changed":[],"decisions":[],
          "follow_ups":[],"files":[],"feature_hint":"","project_hint":hint,"people":[],"tickets":[]}]})
    };
    let project_of = |conn: &Connection| -> Option<i64> {
        conn.query_row(
            "SELECT project_id FROM sessions WHERE id='claude:u'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    summarize::apply(&conn, &sent, &answer(json!("nonexistent")), "t").unwrap();
    assert_eq!(project_of(&conn), None);
    summarize::apply(&conn, &sent, &answer(json!("ACME")), "t").unwrap();
    assert_eq!(project_of(&conn), Some(1));
    // A session that already has a project is never moved.
    project(&conn, 2, "katniss-panel", false);
    summarize::apply(&conn, &sent, &answer(json!("katniss-panel")), "t").unwrap();
    assert_eq!(project_of(&conn), Some(1));
    let _ = (&f, &client);
}

#[test]
fn the_schema_accepts_a_good_answer_and_rejects_a_long_title() {
    let schema = summarize::schema();
    let good = json!({"summaries":[{"ref":"s1","title":"t","goal":"g","outcome":"done","what_changed":[],"decisions":[],
      "follow_ups":[],"files":[],"feature_hint":"","project_hint":null,"people":[],"tickets":[]}]});
    assert!(katniss_llm::schema::validate(&schema, &good).is_ok());
    let mut bad = good.clone();
    bad["summaries"][0]["title"] = json!("x".repeat(81));
    assert!(katniss_llm::schema::validate(&schema, &bad).is_err());
    let mut bad = good;
    bad["summaries"][0]["outcome"] = json!("great");
    assert!(katniss_llm::schema::validate(&schema, &bad).is_err());
}
