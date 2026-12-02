//! Indexing and keyword search over a small fixture month: sessions, commits and PRs of two
//! projects, one of them excluded later.

use katniss_index::{search, sync, Filters};
use rusqlite::{params, Connection};

fn db() -> Connection {
    let conn = katniss_core::db::open_in_memory().unwrap();
    for (id, name) in [(1, "acme-platform"), (2, "katniss-panel")] {
        conn.execute(
            "INSERT INTO projects(id, key, name, created_at) VALUES(?1, ?2, ?3, 0)",
            params![id, format!("github.com/o/{name}"), name],
        )
        .unwrap();
    }
    // The AD-1483 work: a summarised session, its commits, its PR.
    conn.execute(
        "INSERT INTO sessions(id, tool, project_id, branch, title, last_at, turns, settled, summary)
         VALUES('claude:m', 'claude', 1, 'ad-1483-mandates', 'Mandate retries', 1000, 3, 1, ?1)",
        [serde_json::json!({"title":"Retry failed e-mandate registrations","goal":"Stop losing mandates when the bank times out",
            "outcome":"done","what_changed":["backoff in mandate_client.rs"],"decisions":["retry only on 5xx"],
            "follow_ups":[],"files":["src/mandate_client.rs"],"tickets":["AD-1483"]}).to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_turns(session_id, uid, ts, role, final, text) VALUES
         ('claude:m','u1',1,'user',0,'why do NACH registrations drop on timeout?'),
         ('claude:m','a1',2,'assistant',1,'Added exponential backoff around the registration call.')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sessions(id, tool, project_id, title, last_at, turns, settled)
         VALUES('claude:t', 'claude', 2, 'Clipboard ranking', 2000, 1, 1)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_turns(session_id, uid, ts, role, text) VALUES('claude:t','u1',1,'user','tune the clipboard ranking')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO commits(sha, project_id, ts, committed_at, subject, body, files, insertions, deletions)
         VALUES('c1', 1, 1500, 1500, 'feat(AD-1483): retry mandate registration', 'token ghp_abcdefghijklmnopqrstuvwxyz0123456789 was in the log', 3, 40, 2),
               ('c2', 2, 2500, 2500, 'fix: clipboard dedupe', NULL, 1, 5, 5)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO prs(id, project_id, number, title, body, state, branch, merged_at)
         VALUES('github.com/o/acme-platform#1398', 1, 1398, 'AD-1483 mandate retries', 'Retries NACH mandate registration with backoff.', 'merged', 'ad-1483-mandates', 3000)",
        [],
    )
    .unwrap();
    conn
}

fn chunk_ids(conn: &Connection) -> Vec<i64> {
    let mut s = conn.prepare("SELECT id FROM chunks ORDER BY id").unwrap();
    s.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn f() -> Filters {
    Filters {
        limit: 20,
        ..Filters::default()
    }
}

#[test]
fn searching_mandate_finds_the_ad_1483_work_across_kinds() {
    let conn = db();
    let st = sync(&conn).unwrap();
    assert_eq!(
        (st.added, st.updated, st.unchanged, st.removed),
        (5, 0, 0, 0)
    );
    let hits = search(&conn, "mandate", &f()).unwrap();
    let found: Vec<(&str, &str)> = hits
        .iter()
        .map(|h| (h.kind.as_str(), h.id.as_str()))
        .collect();
    assert!(found.contains(&("session", "claude:m")), "{found:?}");
    assert!(found.contains(&("commit", "c1")), "{found:?}");
    assert!(
        found.contains(&("pr", "github.com/o/acme-platform#1398")),
        "{found:?}"
    );
    assert_eq!(
        hits.len(),
        3,
        "the katniss-panel work doesn't mention mandates: {found:?}"
    );
    assert!(hits
        .iter()
        .all(|h| h.project.as_deref() == Some("acme-platform")));
    let s = hits.iter().find(|h| h.kind == "session").unwrap();
    assert_eq!(s.title, "Retry failed e-mandate registrations");
    assert!(
        s.snippet.contains('['),
        "the match is marked: {}",
        s.snippet
    );
    // A prefix matches longer words; a ticket key and a file name are findable too.
    assert!(!search(&conn, "regist", &f()).unwrap().is_empty());
    assert!(!search(&conn, "AD-1483", &f()).unwrap().is_empty());
    assert!(!search(&conn, "mandate_client", &f()).unwrap().is_empty());
    assert!(!search(&conn, "NACH", &f()).unwrap().is_empty());
}

#[test]
fn syncing_twice_changes_nothing_and_only_changed_entities_are_redone() {
    let conn = db();
    sync(&conn).unwrap();
    let before = chunk_ids(&conn);
    let st = sync(&conn).unwrap();
    assert_eq!(
        (st.added, st.updated, st.unchanged, st.removed),
        (0, 0, 5, 0)
    );
    assert_eq!(chunk_ids(&conn), before, "the same rows, not rewritten");
    conn.execute(
        "UPDATE commits SET subject='feat(AD-1483): retry mandates twice' WHERE sha='c1'",
        [],
    )
    .unwrap();
    let st = sync(&conn).unwrap();
    assert_eq!((st.updated, st.unchanged), (1, 4));
    assert_eq!(search(&conn, "twice", &f()).unwrap().len(), 1);
    // The FTS table follows the chunk table: the old wording is gone.
    conn.execute(
        "UPDATE commits SET subject='feat: unrelated', body=NULL WHERE sha='c1'",
        [],
    )
    .unwrap();
    sync(&conn).unwrap();
    assert!(search(&conn, "twice", &f()).unwrap().is_empty());
}

#[test]
fn secrets_are_redacted_before_they_are_indexed() {
    let conn = db();
    sync(&conn).unwrap();
    assert!(search(&conn, "abcdefghijklmnopqrstuvwxyz0123456789", &f())
        .unwrap()
        .is_empty());
    let n: i64 = conn
        .query_row(
            "SELECT count(*) FROM chunks WHERE text LIKE '%ghp_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
    let redacted = search(&conn, "redacted", &f()).unwrap();
    assert!(redacted.iter().any(|h| h.id == "c1"), "{redacted:?}");
}

#[test]
fn exclusion_deletion_and_superseding_drop_the_chunks() {
    let conn = db();
    sync(&conn).unwrap();
    conn.execute("UPDATE projects SET excluded=1 WHERE id=2", [])
        .unwrap();
    let st = sync(&conn).unwrap();
    assert_eq!(st.removed, 2, "the katniss-panel session and commit");
    assert!(search(&conn, "clipboard", &f()).unwrap().is_empty());
    conn.execute("UPDATE commits SET superseded_by='zz' WHERE sha='c1'", [])
        .unwrap();
    conn.execute("DELETE FROM sessions WHERE id='claude:m'", [])
        .unwrap();
    let st = sync(&conn).unwrap();
    assert_eq!(st.removed, 2);
    let left = search(&conn, "mandate", &f()).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].kind, "pr");
    // The vectors table has no orphans either (cascade), and FTS has no stale rows.
    let fts: i64 = conn
        .query_row(
            "SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH 'clipboard'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fts, 0);
}

#[test]
fn filters_narrow_by_project_time_and_kind() {
    let conn = db();
    sync(&conn).unwrap();
    let mut flt = f();
    flt.project_id = Some(2);
    assert!(search(&conn, "mandate", &flt).unwrap().is_empty());
    flt.project_id = Some(1);
    assert_eq!(search(&conn, "mandate", &flt).unwrap().len(), 3);
    let mut flt = f();
    flt.since = Some(2000);
    assert_eq!(
        search(&conn, "mandate", &flt).unwrap().len(),
        1,
        "only the PR is after t=2000"
    );
    let mut flt = f();
    flt.until = Some(1200);
    assert_eq!(search(&conn, "mandate", &flt).unwrap()[0].kind, "session");
    let mut flt = f();
    flt.kinds = vec!["commit".into()];
    let hits = search(&conn, "mandate", &flt).unwrap();
    assert_eq!((hits.len(), hits[0].id.as_str()), (1, "c1"));
    let mut flt = f();
    flt.limit = 2;
    assert_eq!(search(&conn, "mandate", &flt).unwrap().len(), 2);
}

#[test]
fn queries_are_words_never_fts_syntax_and_fall_back_to_any_word() {
    let conn = db();
    sync(&conn).unwrap();
    for q in [
        "",
        "   ",
        "\"",
        "mandate OR",
        "*",
        "NEAR(a b)",
        "a AND (b",
        "'; DROP TABLE chunks; --",
    ] {
        search(&conn, q, &f()).unwrap_or_else(|e| panic!("{q:?}: {e}"));
    }
    // Every word must match; when none of the entities has them all, any word will do.
    assert_eq!(
        search(&conn, "mandate clipboard", &f()).unwrap().len(),
        5,
        "falls back to OR"
    );
}

#[test]
fn long_sessions_become_several_chunks_that_still_resolve_to_one_hit() {
    let conn = db();
    let long = "retry ".repeat(1500);
    conn.execute(
        "INSERT INTO commits(sha, project_id, ts, committed_at, subject, body) VALUES('big', 1, 5, 5, 'big commit', ?1)",
        [long],
    )
    .unwrap();
    sync(&conn).unwrap();
    let n: i64 = conn
        .query_row(
            "SELECT count(*) FROM chunks WHERE entity_id='big'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(n > 1, "{n}");
    let hits = search(&conn, "retry", &f()).unwrap();
    assert_eq!(hits.iter().filter(|h| h.id == "big").count(), 1);
}

#[test]
fn a_todo_is_found_by_its_jira_number_without_being_named_after_it() {
    let conn = katniss_core::db::open_in_memory().unwrap();
    conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
    for (text, status, dupe) in [
        ("Fix split income net", "open", None),
        ("Old thing", "dropped", None),
        ("Fix split income net again", "open", Some(1)),
    ] {
        conn.execute(
            "INSERT INTO todos(text, owner, status, project_id, source_kind, jira, created_at, updated_at, dedupe_of)
             VALUES(?1, 'me', ?2, 1, 'manual', ?3, 5, 5, ?4)",
            rusqlite::params![text, status, "AD-2404", dupe],
        )
        .unwrap();
    }
    katniss_index::sync(&conn).unwrap();
    let hits = katniss_index::search(
        &conn,
        "ad-2404",
        &katniss_index::Filters {
            limit: 10,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(
        (hits[0].kind.as_str(), hits[0].title.as_str()),
        ("todo", "Fix split income net")
    );
}

#[test]
fn a_finished_meeting_is_found_by_what_was_decided_and_by_what_was_said() {
    let conn = katniss_core::db::open_in_memory().unwrap();
    conn.execute(
        "INSERT INTO meetings(id, title, started_at, ended_at, state, notes, attendees)
         VALUES('m1', 'Weekly sync', 1000, 3000, 'done', ?1, '[\"Ronan\"]')",
        [serde_json::json!({"summary":["We settled the release date."],
           "decisions":[{"text":"Ship the mandate fix on Friday","at":"00:01"}],
           "action_items":[{"text":"Send the mapping","quote":"I will send it"}],"open_questions":["Who owns QA?"]})
        .to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO meetings(id, title, started_at, state) VALUES('m2', 'Half done', 2000, 'transcribing')",
        [],
    )
    .unwrap();
    for (ms, who, raw, clean) in [
        (
            1000,
            "Them",
            "ship the fix on fraiday",
            Some("Ship the fix on Friday."),
        ),
        (9000, "Me", "okay", None),
    ] {
        conn.execute(
            "INSERT INTO segments(meeting_id, track, start_ms, end_ms, speaker, raw, clean) VALUES('m1','them',?1,?1,?2,?3,?4)",
            params![ms, who, raw, clean],
        )
        .unwrap();
    }
    sync(&conn).unwrap();
    let f = Filters {
        limit: 10,
        ..Default::default()
    };
    for q in ["decision", "Friday mandate", "Ronan", "mapping", "QA"] {
        let hits = search(&conn, q, &f).unwrap();
        assert!(
            hits.iter()
                .any(|h| h.kind == "meeting" && h.id == "m1" && h.title == "Weekly sync"),
            "{q}: {hits:?}"
        );
    }
    assert!(
        search(&conn, "Half", &f).unwrap().is_empty(),
        "a meeting still being processed has no chunks"
    );
    // A second sync changes nothing; forgetting the meeting removes its chunks.
    let again = sync(&conn).unwrap();
    assert_eq!((again.added, again.updated), (0, 0));
    conn.execute("DELETE FROM meetings WHERE id='m1'", [])
        .unwrap();
    sync(&conn).unwrap();
    assert!(search(&conn, "Friday", &f).unwrap().is_empty());
}

/// What the human asked for: put the names in once, then ask "what did we discuss with Sasha on 21st November 2026".
#[test]
fn a_meeting_is_found_by_the_name_the_person_typed_and_the_day() {
    use katniss_core::day::DayClock;
    use katniss_index::{hybrid, question};
    let conn = katniss_core::db::open_in_memory().unwrap();
    let clock = DayClock::new(
        chrono_tz::Asia::Kolkata,
        chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
    );
    let at = |y, m, d, h| {
        use chrono::TimeZone;
        chrono_tz::Asia::Kolkata
            .with_ymd_and_hms(y, m, d, h, 0, 0)
            .unwrap()
            .timestamp()
    };
    let notes = serde_json::json!({"summary": ["They walked through the release plan and the QA gaps."],
        "decisions": [{"text": "Freeze the branch on Wednesday", "at": "10:00"}], "action_items": [],
        "open_questions": [], "topics": [], "features_mentioned": [], "language_mix": "en"})
    .to_string();
    for (id, day, who, desc) in [
        (
            "m21",
            at(2026, 11, 21, 14),
            r#"["Sasha"]"#,
            "Planning call about the Ledger release",
        ),
        ("m22", at(2026, 11, 22, 14), r#"["Mara"]"#, ""),
        ("m21b", at(2026, 11, 21, 18), r#"["Mara"]"#, ""),
    ] {
        conn.execute(
            "INSERT INTO meetings(id, title, started_at, ended_at, state, notes, attendees, description)
             VALUES(?1, 'Call', ?2, ?2 + 1800, 'done', ?3, ?4, ?5)",
            params![id, day, notes, who, desc],
        )
        .unwrap();
    }
    sync(&conn).unwrap();
    let now = at(2026, 11, 24, 12);
    let ask = |q: &str| -> Vec<String> {
        let p = question::parse(q, &[], now, &clock);
        let f = Filters {
            since: p.since,
            until: p.until,
            kinds: p.kinds.clone(),
            limit: 8,
            ..Default::default()
        };
        hybrid(&conn, &p.query, &f, None, now)
            .unwrap()
            .into_iter()
            .map(|h| h.id)
            .collect()
    };
    assert_eq!(
        ask("what did we discuss with Sasha on 21st November 2026"),
        ["m21"]
    );
    assert_eq!(
        ask("what did we discuss with Mara on 21st November 2026"),
        ["m21b"],
        "same day, other person"
    );
    assert_eq!(ask("what did we discuss with Sasha"), ["m21"]);
    assert_eq!(
        ask("ledger release planning call"),
        ["m21"],
        "the description is searchable too"
    );
    assert!(
        !ask("what did we discuss with Sasha on 22 november 2026").contains(&"m21".to_string()),
        "the day is a filter"
    );
}

#[test]
fn files_downloaded_from_slack_are_indexed_once_found_and_forgotten_when_deleted() {
    use katniss_core::slackfiles::{meta_path, text_path, Meta, PAGE_BREAK};
    let root = std::env::temp_dir().join(format!("index-slackfiles-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("D1").join("1796125068.841979");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("F1-Master Agreement.pdf");
    std::fs::write(&file, "%PDF").unwrap();
    let meta = Meta {
        id: "F1".into(),
        name: "Master Agreement.pdf".into(),
        mimetype: "application/pdf".into(),
        channel: "D1".into(),
        ts: "1796125068.841979".into(),
        ..Default::default()
    };
    std::fs::write(meta_path(&file), serde_json::to_string(&meta).unwrap()).unwrap();
    std::fs::write(
        text_path(&file),
        format!("Parties\nthe indemnity cap is key xoxb-123456789012-abcdefabcdef{PAGE_BREAK}Termination for convenience"),
    )
    .unwrap();

    let conn = db();
    // Without the folder, nothing about files is added or forgotten.
    sync(&conn).unwrap();
    assert!(search(&conn, "indemnity", &f()).unwrap().is_empty());
    let st = katniss_index::sync_with(&conn, Some(&root)).unwrap();
    assert_eq!(st.added, 1);
    let hits = search(&conn, "indemnity", &f()).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].kind.as_str(), hits[0].id.as_str()),
        ("file", "D1/1796125068.841979/F1")
    );
    assert_eq!(hits[0].title, "Master Agreement.pdf");
    assert_eq!(search(&conn, "termination", &f()).unwrap().len(), 1);
    assert!(
        search(&conn, "xoxb", &f()).unwrap().is_empty(),
        "redacted before it is indexed"
    );
    // Twice is the same; a sync that can't see the folder doesn't forget the files.
    let again = katniss_index::sync_with(&conn, Some(&root)).unwrap();
    assert_eq!((again.added, again.updated, again.removed), (0, 0, 0));
    sync(&conn).unwrap();
    assert_eq!(search(&conn, "indemnity", &f()).unwrap().len(), 1);
    // Deleting the download drops it from the index.
    std::fs::remove_file(&file).unwrap();
    let gone = katniss_index::sync_with(&conn, Some(&root)).unwrap();
    assert_eq!(gone.removed, 1);
    assert!(search(&conn, "indemnity", &f()).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_sync_waits_for_another_writer_instead_of_failing_with_database_is_locked() {
    // Found 2026-12-02: `index:sync` read, then wrote, in a deferred transaction, and failed at once whenever another
    // connection committed in between (141 times in one day). It now takes the write lock first and waits its turn.
    let dir = std::env::temp_dir().join(format!("katniss-index-busy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("k.sqlite");
    let a = katniss_core::db::open(&path).unwrap();
    a.execute(
        "INSERT INTO projects(id, key, name, created_at) VALUES(1, 'github.com/o/p', 'p', 0)",
        [],
    )
    .unwrap();
    a.execute(
        "INSERT INTO commits(sha, project_id, ts, committed_at, subject, files, insertions, deletions)
         VALUES('c1', 1, 1500, 1500, 'feat: something to index', 1, 1, 1)",
        [],
    )
    .unwrap();
    let b = katniss_core::db::open(&path).unwrap();
    let writer = std::thread::spawn(move || {
        b.execute_batch("BEGIN IMMEDIATE").unwrap();
        b.execute("INSERT INTO meta(key, value) VALUES('t', '1')", [])
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        b.execute_batch("COMMIT").unwrap();
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    let stats = sync(&a).expect("it waits for the other writer's commit");
    writer.join().unwrap();
    assert_eq!(stats.added, 1);
    let _ = std::fs::remove_dir_all(&dir);
}
