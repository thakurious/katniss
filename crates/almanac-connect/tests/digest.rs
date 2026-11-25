//! The day's Slack and Email digests with a fake model: one call per day and source, none when nothing changed, a
//! late message refreshes only its day, and the model only ever sees redacted text.

use std::cell::RefCell;

use almanac_connect::digest;
use almanac_connect::triage::{Ask, Model};
use rusqlite::params;
use serde_json::{json, Value};

const START: i64 = 1_794_960_000;
const END: i64 = START + 86_400;

struct Fake {
    calls: RefCell<Vec<(String, String)>>,
}

impl Model for Fake {
    fn ask(
        &self,
        purpose: &str,
        _system: &str,
        input: &str,
        _schema: &Value,
    ) -> Result<Value, Ask> {
        self.calls.borrow_mut().push((purpose.into(), input.into()));
        Ok(if purpose == digest::EMAIL_PURPOSE {
            json!({"lines": [{"n": 1, "line": "Pia wants the signed contract by Friday."}, {"n": 9, "line": "invented"}]})
        } else {
            json!({"items": [{"n": 1, "kind": "ask", "line": "Pia asked you to review the PR."}, {"n": 99, "kind": "other", "line": "bogus"}]})
        })
    }
}

#[test]
fn one_call_per_day_and_source_unchanged_rows_cost_nothing_and_a_late_message_refreshes_the_day() {
    let c = almanac_core::db::open_in_memory().unwrap();
    let m = Fake {
        calls: RefCell::default(),
    };
    // No rows: no call, nothing stored.
    assert!(!digest::email(&c, &m, "2026-11-18", START, END, 1).unwrap());
    assert!(!digest::slack(&c, &m, "2026-11-18", START, END, 1).unwrap());
    assert!(m.calls.borrow().is_empty());

    c.execute(
        "INSERT INTO gmail_messages(id, thread_id, ts, from_addr, from_name, subject, body, verdict, reason, created_at)
         VALUES('g1','t1',?1,'p@acme.com','Pia','Contract','sign it. token sk-ant-api03-abcdefghijklmnopqrstuvwx','important','deadline',1)",
        [START + 100],
    ).unwrap();
    c.execute(
        "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, channel_kind, user_name, text, permalink, created_at)
         VALUES('C1','1.1',?1,'dev','public','Pia','<@U1> review the PR?','https://x.slack.com/p1',1)",
        [START + 200],
    ).unwrap();
    for _ in 0..2 {
        digest::email(&c, &m, "2026-11-18", START, END, 5).unwrap();
        digest::slack(&c, &m, "2026-11-18", START, END, 5).unwrap();
    }
    assert_eq!(
        m.calls.borrow().len(),
        2,
        "one call per source, none the second time"
    );
    assert!(
        !m.calls.borrow()[0]
            .1
            .contains("sk-ant-api03-abcdefghijklmnopqrstuvwx"),
        "redacted"
    );
    let body: String = c
        .query_row("SELECT body FROM digests WHERE kind='email'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        v["threads"]["t1"],
        "Pia wants the signed contract by Friday."
    );
    assert_eq!(
        v["threads"].as_object().unwrap().len(),
        1,
        "an invented thread number is dropped"
    );
    let body: String = c
        .query_row("SELECT body FROM digests WHERE kind='slack'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 1);
    assert_eq!(v["items"][0]["permalink"], "https://x.slack.com/p1");
    assert_eq!(v["items"][0]["label"], "#dev");

    // A late message lands on the same day: only that day's slack digest is asked again.
    c.execute(
        "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, channel_kind, user_name, text, created_at)
         VALUES('C1','2.2',?1,'dev','public','Sam','also the docs please',1)",
        [START + 4000],
    ).unwrap();
    assert!(digest::slack(&c, &m, "2026-11-18", START, END, 9).unwrap());
    assert!(!digest::email(&c, &m, "2026-11-18", START, END, 9).unwrap());
    assert!(
        !digest::slack(&c, &m, "2026-11-19", END, END + 86_400, 9).unwrap(),
        "another day: no rows"
    );
    assert_eq!(m.calls.borrow().len(), 3);
    let _ = params![1];
}

#[test]
fn a_busy_feed_cannot_crowd_a_quiet_conversation_out_of_the_days_digest() {
    let c = almanac_core::db::open_in_memory().unwrap();
    for i in 0..200 {
        c.execute(
            "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, channel_kind, user_name, text, created_at)
             VALUES('A_BOTS',?1,?2,'alerts','public','bot','alert number '||?1,1)",
            rusqlite::params![format!("{i}.1"), START + 10 + i],
        )
        .unwrap();
    }
    c.execute(
        "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, channel_kind, user_name, text, created_at)
         VALUES('Z_DM','9.9',?1,'Pia','im','Pia','can you send the deck?',1)",
        [START + 5000],
    )
    .unwrap();
    let m = Fake {
        calls: std::cell::RefCell::default(),
    };
    digest::slack(&c, &m, "2026-11-18", START, END, 1).unwrap();
    let input = m.calls.borrow()[0].1.clone();
    assert!(
        input.contains("can you send the deck?"),
        "the DM is in the call"
    );
    assert_eq!(
        input.matches("alert number").count(),
        30,
        "the feed is cut to its newest 30"
    );
    assert!(input.contains("alert number 199.1") && !input.contains("alert number 0.1"));
}
