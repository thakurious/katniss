//! Deterministic feature grouping (PLAN A3.4) on a small fixture of sessions, commits and PRs.

use katniss_llm::features::assign;
use rusqlite::{params, Connection};
use serde_json::json;

const DAY: i64 = 86_400;
const NOW: i64 = 1_800_000_000;

fn db() -> Connection {
    let conn = katniss_core::db::open_in_memory().unwrap();
    conn.execute(
        "INSERT INTO projects(id, key, name, created_at) VALUES(1, 'github.com/o/plat', 'plat', 0)",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(2, 'github.com/o/secret', 'secret', 1, 0)", []).unwrap();
    conn
}

fn session(conn: &Connection, id: &str, project: i64, branch: &str, tickets: &[&str], ts: i64) {
    let summary = json!({"title": format!("title of {id}"), "tickets": tickets}).to_string();
    conn.execute(
        "INSERT INTO sessions(id, tool, project_id, branch, last_at, started_at, turns, settled, summary)
         VALUES(?1, 'claude', ?2, ?3, ?4, ?4, 1, 1, ?5)",
        params![id, project, branch, ts, summary],
    )
    .unwrap();
}

fn pr(conn: &Connection, n: i64, project: i64, branch: &str, title: &str, merged_at: Option<i64>) {
    let id = format!("github.com/o/plat#{n}");
    conn.execute(
        "INSERT INTO prs(id, project_id, number, title, state, branch, created_at, merged_at, updated_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?7)",
        params![id, project, n, title, if merged_at.is_some() { "merged" } else { "open" }, branch, NOW - 40 * DAY, merged_at],
    )
    .unwrap();
    for kind in ["pr_open", "pr_merge"] {
        conn.execute(
            "INSERT INTO events(ts, day, kind, source, source_ref, project_id, payload) VALUES(?1, 'd', ?2, 'github', ?3, ?4, ?5)",
            params![NOW - 40 * DAY, kind, format!("{kind}:{n}"), project, json!({"pr": id, "number": n}).to_string()],
        )
        .unwrap();
    }
}

fn commit(conn: &Connection, sha: &str, branches: &[&str], subject: &str, ts: i64) -> i64 {
    conn.execute(
        "INSERT INTO events(ts, day, kind, source, source_ref, project_id, payload) VALUES(?1, 'd', 'commit', 'git', ?2, 1, ?3)",
        params![ts, sha, json!({"sha": sha, "branches": branches, "subject": subject}).to_string()],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn feature_of(conn: &Connection, sid: &str) -> Option<i64> {
    conn.query_row("SELECT feature_id FROM sessions WHERE id=?1", [sid], |r| {
        r.get(0)
    })
    .unwrap()
}

fn fixture() -> Connection {
    let conn = db();
    let t = NOW - 2 * DAY;
    session(&conn, "s1", 1, "fix/ad-1854-publishing", &[], t);
    session(
        &conn,
        "s2",
        1,
        "fix/ad-1854-publishing-v2",
        &["AD-1854"],
        t + 10,
    );
    session(&conn, "s3", 1, "main", &["AD-1483"], t + 20);
    session(&conn, "s4", 1, "main", &[], t + 30);
    session(&conn, "s5", 1, "phase-11-ux", &[], t + 40);
    session(&conn, "s6", 1, "phase-11-ux", &[], t + 50);
    session(&conn, "x1", 2, "fix/ad-1-secret", &[], t); // excluded project
    pr(
        &conn,
        1,
        1,
        "fix/ad-1854-publishing",
        "AD-1854 Publishing fulfilment",
        Some(NOW - 20 * DAY),
    );
    pr(
        &conn,
        2,
        1,
        "feat/x",
        "feature AD-1483: mandate retries",
        None,
    );
    commit(&conn, "c1", &["feat/x"], "wip", t + 5);
    commit(&conn, "c2", &["main"], "chore: bump", t + 6);
    conn
}

#[test]
fn sessions_commits_and_prs_group_by_branch_and_ticket_and_trunk_work_stays_loose() {
    let conn = fixture();
    let st = assign(&conn, NOW).unwrap();
    assert!(st.created >= 3, "{st:?}");

    // Two branches for AD-1854, joined by the ticket and by the PR on the first branch.
    let f1 = feature_of(&conn, "s1").unwrap();
    assert_eq!(feature_of(&conn, "s2"), Some(f1));
    // The AD-1483 ticket joins a session on main (by its summary's ticket), the PR (by title) and the
    // branch feat/x with its commit.
    let f3 = feature_of(&conn, "s3").unwrap();
    assert_ne!(f1, f3);
    let commit_feature: i64 = conn
        .query_row(
            "SELECT feature_id FROM events WHERE source_ref='c1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(commit_feature, f3);
    let pr_events: Vec<Option<i64>> = {
        let mut s = conn
            .prepare("SELECT feature_id FROM events WHERE kind LIKE 'pr_%' ORDER BY source_ref")
            .unwrap();
        s.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        pr_events,
        vec![Some(f1), Some(f3), Some(f1), Some(f3)],
        "merge:1, merge:2, open:1, open:2"
    );
    // Work on main without a ticket belongs to no feature; a commit on main neither.
    assert_eq!(feature_of(&conn, "s4"), None);
    let c2: Option<i64> = conn
        .query_row(
            "SELECT feature_id FROM events WHERE source_ref='c2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(c2, None);
    // `phase-11` is not a ticket: that branch is a feature of its own.
    let f5 = feature_of(&conn, "s5").unwrap();
    assert_eq!(feature_of(&conn, "s6"), Some(f5));
    assert!(![f1, f3].contains(&f5));
    // The excluded project has none.
    assert_eq!(feature_of(&conn, "x1"), None);

    let row = |id: i64| -> (String, String, String, String) {
        conn.query_row(
            "SELECT slug, title, status, branches FROM features WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap()
    };
    let (slug, title, status, branches) = row(f1);
    assert_eq!(
        (slug.as_str(), title.as_str()),
        ("ad-1854", "AD-1854 Publishing fulfilment")
    );
    assert_eq!(
        status, "active",
        "the PR is merged but the sessions are two days old: not quiet yet"
    );
    assert_eq!(
        branches,
        r#"["fix/ad-1854-publishing","fix/ad-1854-publishing-v2"]"#
    );
    // A week of silence after the merge makes it `merged`; the unmerged one is still only `active`.
    assign(&conn, NOW + 8 * DAY).unwrap();
    assert_eq!(row(f1).2, "merged");
    assert_eq!(row(f3).2, "active");
    let (slug, title, status, _) = row(f3);
    assert_eq!(
        (slug.as_str(), title.as_str(), status.as_str()),
        ("ad-1483", "feature AD-1483: mandate retries", "active")
    );
    let _ = status;
    let (slug, title, _, _) = row(f5);
    assert_eq!(
        (slug.as_str(), title.as_str()),
        ("phase-11-ux", "title of s5")
    );
    let n: i64 = conn
        .query_row(
            "SELECT count(*) FROM features WHERE project_id=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn a_second_run_changes_nothing() {
    let conn = fixture();
    assert!(assign(&conn, NOW).unwrap().sessions > 0);
    let snapshot = |c: &Connection| -> String {
        let mut s = c
            .prepare(
                "SELECT 'f' || id || '|' || slug || '|' || title || '|' || status || '|' || branches || '|' || first_ts || '|' || last_ts FROM features
                 UNION ALL SELECT 's' || id || '|' || COALESCE(feature_id, '') FROM sessions
                 UNION ALL SELECT 'e' || id || '|' || COALESCE(feature_id, '') FROM events ORDER BY 1",
            )
            .unwrap();
        s.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let before = snapshot(&conn);
    let st = assign(&conn, NOW + 60).unwrap();
    assert_eq!(
        (st.created, st.merged_away, st.sessions, st.events),
        (0, 0, 0, 0),
        "{st:?}"
    );
    assert_eq!(snapshot(&conn), before);
}

#[test]
fn a_commit_that_names_both_tickets_merges_the_two_features_and_keeps_the_oldest_id() {
    let conn = fixture();
    assign(&conn, NOW).unwrap();
    let (f1, f3) = (
        feature_of(&conn, "s1").unwrap(),
        feature_of(&conn, "s3").unwrap(),
    );
    // feat/x (AD-1483) now also fixes AD-1854.
    commit(
        &conn,
        "c3",
        &["feat/x"],
        "AD-1854 follow-up on the mandate branch",
        NOW - DAY,
    );
    let st = assign(&conn, NOW).unwrap();
    assert!(st.merged_away >= 1, "{st:?}");
    let keep = f1.min(f3);
    assert_eq!(feature_of(&conn, "s1"), Some(keep));
    assert_eq!(feature_of(&conn, "s3"), Some(keep));
    let (slug, n): (String, i64) = conn
        .query_row("SELECT slug, (SELECT count(*) FROM features WHERE project_id=1) FROM features WHERE id=?1", [keep], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(slug, "ad-1483", "the lowest ticket names it");
    assert_eq!(n, 2, "the merged feature and phase-11-ux");
}

#[test]
fn status_follows_the_pr_and_the_calendar_and_abandoned_sticks() {
    let conn = db();
    session(&conn, "old", 1, "spike/old-idea", &[], NOW - 45 * DAY);
    session(&conn, "new", 1, "spike/new-idea", &[], NOW - DAY);
    session(&conn, "dropped", 1, "spike/dropped", &[], NOW - 2 * DAY);
    assign(&conn, NOW).unwrap();
    let status = |sid: &str| -> String {
        conn.query_row(
            "SELECT f.status FROM features f JOIN sessions s ON s.feature_id=f.id WHERE s.id=?1",
            [sid],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(
        (status("old").as_str(), status("new").as_str()),
        ("stale", "active")
    );
    conn.execute("UPDATE features SET status='abandoned' WHERE id=(SELECT feature_id FROM sessions WHERE id='dropped')", []).unwrap();
    assign(&conn, NOW + 60 * DAY).unwrap();
    assert_eq!(
        status("dropped"),
        "abandoned",
        "the user's call is never overwritten"
    );
    assert_eq!(status("new"), "stale");
}

#[test]
fn features_nothing_points_at_any_more_are_removed() {
    let conn = fixture();
    assign(&conn, NOW).unwrap();
    conn.execute("DELETE FROM sessions WHERE id IN ('s5','s6')", [])
        .unwrap();
    let st = assign(&conn, NOW).unwrap();
    assert_eq!(st.merged_away, 1);
    let n: i64 = conn
        .query_row(
            "SELECT count(*) FROM features WHERE slug='phase-11-ux'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn a_session_that_merely_mentions_tickets_does_not_glue_features_together() {
    // The A3 labelling found one audit session joining 11 unrelated branches into one feature.
    let conn = db();
    let t = NOW - 2 * DAY;
    session(&conn, "a", 1, "fix/ad-1854-publishing", &[], t);
    session(&conn, "b", 1, "fix/ad-2053-strikes", &[], t + 1);
    // On a feature branch, the summary's tickets are ignored.
    session(
        &conn,
        "audit",
        1,
        "fix/ad-1909-gtm",
        &["AD-1854", "AD-2053"],
        t + 2,
    );
    // On trunk, several tickets mean a review: loose. One ticket names the work.
    session(&conn, "review", 1, "main", &["AD-1854", "AD-2053"], t + 3);
    session(&conn, "one", 1, "main", &["AD-1854"], t + 4);
    conn.execute("UPDATE sessions SET summary=json_set(summary, '$.tickets', json('[\"AD-1854\",\"AD-2053\",\"AD-1909\"]')) WHERE id='a'", []).unwrap();
    assign(&conn, NOW).unwrap();
    let (a, b, audit) = (
        feature_of(&conn, "a").unwrap(),
        feature_of(&conn, "b").unwrap(),
        feature_of(&conn, "audit").unwrap(),
    );
    assert!(a != b && a != audit && b != audit);
    assert_eq!(feature_of(&conn, "review"), None);
    assert_eq!(feature_of(&conn, "one"), Some(a));
}

#[test]
fn a_session_that_lost_its_keys_goes_loose_but_a_haiku_filing_stays() {
    let conn = db();
    let t = NOW - 2 * DAY;
    session(&conn, "a", 1, "fix/ad-1854-publishing", &["AD-1854"], t);
    session(&conn, "m", 1, "main", &["AD-1854"], t + 1);
    session(&conn, "h", 1, "main", &[], t + 2);
    assign(&conn, NOW).unwrap();
    let f = feature_of(&conn, "a").unwrap();
    assert_eq!(feature_of(&conn, "m"), Some(f));
    // Haiku filed `h` into the feature.
    conn.execute(
        "UPDATE sessions SET feature_id=?1, meta='{\"grouped\":true}' WHERE id='h'",
        [f],
    )
    .unwrap();
    // `m` now mentions two tickets (an old filing made by a looser rule): it must come loose.
    conn.execute("UPDATE sessions SET summary=json_set(summary, '$.tickets', json('[\"AD-1854\",\"AD-2053\"]')) WHERE id='m'", []).unwrap();
    assign(&conn, NOW).unwrap();
    assert_eq!(feature_of(&conn, "m"), None);
    assert_eq!(feature_of(&conn, "h"), Some(f));
}

#[test]
fn a_deleted_t3_thread_gets_its_project_from_the_thread_name() {
    let conn = db();
    session(&conn, "gone", 1, "fix/ad-1854-publishing", &[], NOW - DAY);
    conn.execute(
        "UPDATE sessions SET project_id=NULL, meta='{\"t3\":{\"project\":\"plat\"}}' WHERE id='gone'",
        [],
    )
    .unwrap();
    assign(&conn, NOW).unwrap();
    let p: Option<i64> = conn
        .query_row("SELECT project_id FROM sessions WHERE id='gone'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(p, Some(1));
    assert!(feature_of(&conn, "gone").is_some());
}
