//! The model part of feature grouping against the fake `claude`.

mod common;

use std::sync::atomic::AtomicBool;

use common::fake;
use katniss_llm::group::{self, Step};
use katniss_llm::Error;
use rusqlite::{params, Connection};
use serde_json::json;

const NOW: i64 = 1_800_000_000;

fn setup(conn: &Connection) {
    conn.execute(
        "INSERT INTO projects(id, key, name, created_at) VALUES(1, 'github.com/o/plat', 'plat', 0)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO features(id, project_id, slug, title, status, branches, first_ts, last_ts)
         VALUES(7, 1, 'ad-1854', 'Publishing fulfilment', 'active', '[\"b\"]', ?1, ?1)",
        [NOW - 86_400],
    )
    .unwrap();
    // Five summarised sessions on main (s1..s5 in the order of last_at, newest first), one already placed,
    // one without summary, one in an excluded project.
    for (i, id) in ["a", "b", "c", "d", "e"].iter().enumerate() {
        conn.execute(
            "INSERT INTO sessions(id, tool, project_id, branch, title, last_at, turns, settled, summary)
             VALUES(?1, 'claude', 1, 'main', ?1, ?2, 1, 1, ?3)",
            params![id, NOW - 100 * i as i64, json!({"title": format!("work {id}"), "goal":"g","what_changed":["x"],"feature_hint":"hint"}).to_string()],
        )
        .unwrap();
    }
    conn.execute("INSERT INTO sessions(id, tool, project_id, branch, last_at, turns, settled, feature_id, summary) VALUES('placed','claude',1,'main',1,1,1,7,'{}')", []).unwrap();
    conn.execute("INSERT INTO sessions(id, tool, project_id, branch, last_at, turns, settled) VALUES('nosum','claude',1,'main',1,1,1)", []).unwrap();
    conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(2, 'github.com/o/x', 'x', 1, 0)", []).unwrap();
    conn.execute("INSERT INTO sessions(id, tool, project_id, branch, last_at, turns, settled, summary) VALUES('excl','claude',2,'main',1,1,1,'{}')", []).unwrap();
}

fn feature(conn: &Connection, sid: &str) -> Option<i64> {
    conn.query_row("SELECT feature_id FROM sessions WHERE id=?1", [sid], |r| {
        r.get(0)
    })
    .unwrap()
}

#[test]
fn the_model_files_sessions_under_existing_new_or_no_features_and_unsure_ones_go_to_the_inbox() {
    let (f, client, conn) = fake("group");
    setup(&conn);
    std::fs::write(f.root.join("mode"), "group").unwrap();
    assert_eq!(group::count_pending(&conn).unwrap(), 5);
    let st = group::step(&client, &conn, &AtomicBool::new(false), NOW).unwrap();
    assert_eq!(
        st,
        Step::Done {
            assigned: 2,
            created: 1,
            asked: 1,
            more: false
        }
    );

    // s1 (a): the listed feature; s2 (b): a new one with a cleaned slug; s3 (c): too unsure; the rest: none.
    assert_eq!(feature(&conn, "a"), Some(7));
    let new: i64 = feature(&conn, "b").unwrap();
    let (slug, title, status, branches): (String, String, String, String) = conn
        .query_row(
            "SELECT slug, title, status, branches FROM features WHERE id=?1",
            [new],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (
            slug.as_str(),
            title.as_str(),
            status.as_str(),
            branches.as_str()
        ),
        ("new-thing", "A new thing", "active", "[]")
    );
    assert_eq!(feature(&conn, "c"), None);
    let (kind, key, title): (String, String, String) = conn
        .query_row("SELECT kind, key, title FROM inbox", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(
        (kind.as_str(), key.as_str()),
        ("feature_guess", "feature_guess:c")
    );
    assert!(title.contains("Unsure"), "{title}");
    assert_eq!(feature(&conn, "d"), None);

    // The model was shown the feature list and the sessions, never the excluded or unsummarised ones.
    let input = std::fs::read_to_string(f.root.join("stdin")).unwrap();
    assert!(
        input.contains("id 7: Publishing fulfilment (ad-1854)"),
        "{input}"
    );
    assert!(
        input.contains("work a") && !input.contains("excl") && !input.contains("nosum"),
        "{input}"
    );

    // Everything was asked once: nothing is pending, and a second step makes no call.
    assert_eq!(group::count_pending(&conn).unwrap(), 0);
    let before = std::fs::read_to_string(f.root.join("count")).unwrap();
    assert_eq!(
        group::step(&client, &conn, &AtomicBool::new(false), NOW + 1),
        Ok(Step::Idle)
    );
    assert_eq!(
        std::fs::read_to_string(f.root.join("count")).unwrap(),
        before
    );
    // The collectors' digest keys survive the marker.
    let meta: String = conn
        .query_row("SELECT meta FROM sessions WHERE id='a'", [], |r| r.get(0))
        .unwrap();
    assert!(meta.contains("grouped"), "{meta}");
}

#[test]
fn a_new_feature_with_an_existing_slug_joins_it_and_an_answer_for_nothing_is_an_error() {
    let (f, client, conn) = fake("group2");
    setup(&conn);
    conn.execute("INSERT INTO features(id, project_id, slug, title, status, branches, first_ts, last_ts) VALUES(9, 1, 'new-thing', 'Old title', 'active', '[]', 1, 1)", []).unwrap();
    std::fs::write(f.root.join("mode"), "group").unwrap();
    let st = group::step(&client, &conn, &AtomicBool::new(false), NOW).unwrap();
    assert!(matches!(st, Step::Done { created: 0, .. }), "{st:?}");
    assert_eq!(
        feature(&conn, "b"),
        Some(9),
        "no duplicate feature, and the old title is kept"
    );

    // An answer that names none of the sessions is a failure, not progress.
    let (f2, client2, conn2) = fake("group3");
    setup(&conn2);
    std::fs::write(f2.root.join("mode"), "ok").unwrap(); // {"title":"hello"} is not an assignments object
    let e = group::step(&client2, &conn2, &AtomicBool::new(false), NOW).unwrap_err();
    assert!(matches!(e, Error::Failed(_)), "{e:?}");
    assert_eq!(group::count_pending(&conn2).unwrap(), 5);
}
