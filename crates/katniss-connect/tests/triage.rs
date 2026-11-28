//! Triage with a fake model (never a real call): important mail is found, bulk mail never reaches the model, a request
//! becomes one suggested todo (run twice: one), secrets are redacted before the model sees anything, and with no
//! agent available everything waits.

use std::cell::RefCell;

use katniss_connect::triage::{self, Ask, Model};
use katniss_core::todos;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

const NOW: i64 = 1_764_000_000;

type Answer = Box<dyn Fn(&str) -> Result<Value, Ask>>;

struct Fake {
    seen: RefCell<Vec<String>>,
    answer: Answer,
}

impl Model for Fake {
    fn ask(
        &self,
        _purpose: &str,
        _system: &str,
        input: &str,
        _schema: &Value,
    ) -> Result<Value, Ask> {
        self.seen.borrow_mut().push(input.to_string());
        (self.answer)(input)
    }
}

fn fake(f: impl Fn(&str) -> Result<Value, Ask> + 'static) -> Fake {
    Fake {
        seen: RefCell::default(),
        answer: Box::new(f),
    }
}

#[allow(clippy::too_many_arguments)]
fn mail(
    c: &Connection,
    id: &str,
    ts: i64,
    name: &str,
    addr: &str,
    subject: &str,
    body: &str,
    bulk: i64,
    sent: i64,
) {
    c.execute(
        "INSERT INTO gmail_messages(id, thread_id, ts, from_addr, from_name, subject, snippet, body, bulk, sent, url, created_at)
         VALUES(?1,?1,?2,?3,?4,?5,?6,?6,?7,?8,'https://mail.google.com/x',?2)",
        params![id, ts, addr, name, subject, body, bulk, sent],
    )
    .unwrap();
}

#[test]
fn important_mail_is_found_bulk_never_reaches_the_model_and_a_request_is_one_suggested_todo() {
    let c = katniss_core::db::open_in_memory().unwrap();
    mail(
        &c,
        "m1",
        NOW - 100,
        "Pia",
        "pia@acme.com",
        "Contract",
        "Please send the signed contract by 2025-12-05. key sk-ant-api03-abcdefghijklmnopqrstuvwx",
        0,
        0,
    );
    mail(
        &c,
        "m2",
        NOW - 90,
        "Deals",
        "deals@shop.com",
        "50% off",
        "buy",
        1,
        0,
    );
    mail(
        &c,
        "m3",
        NOW - 80,
        "Me",
        "me@x.com",
        "Re: Contract",
        "ok",
        0,
        1,
    );
    mail(
        &c,
        "m4",
        NOW - 70,
        "Remy",
        "ravi@c.io",
        "Lunch",
        "pizza on friday?",
        0,
        0,
    );
    let model = fake(|_| {
        Ok(json!({"results": [
            {"n": 1, "verdict": "important", "reason": "contract deadline", "ask_text": "Send the signed contract to Pia",
             "ask_quote": "Please send the signed contract by 2025-12-05.", "ask_due": "2025-12-05", "confidence": 0.9},
            {"n": 2, "verdict": "fyi", "reason": "social", "ask_text": "Reply about pizza", "ask_quote": "pizza on friday?", "ask_due": "soon", "confidence": 0.4}]}))
    });
    assert_eq!(triage::mail_waiting(&c).unwrap(), 2);
    assert_eq!(triage::calls_for(2), 1);
    for _ in 0..2 {
        let r = triage::triage_mail(&c, &model, "me@x.com", "2025-11-24", NOW).unwrap();
        let _ = r;
    }
    assert_eq!(
        model.seen.borrow().len(),
        1,
        "the second run has nothing left to ask"
    );
    let sent_to_model = model.seen.borrow()[0].clone();
    assert!(
        sent_to_model.contains("signed contract")
            && !sent_to_model.contains("sk-ant-api03-abcdefghijklmnopqrstuvwx"),
        "redacted: {sent_to_model}"
    );
    assert!(
        !sent_to_model.contains("50% off") && !sent_to_model.contains("Re: Contract"),
        "bulk and sent mail stay out"
    );

    let v = |id: &str| -> (String, Option<i64>) {
        c.query_row(
            "SELECT verdict, asks_me FROM gmail_messages WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    };
    assert_eq!(v("m1"), ("important".into(), Some(1)));
    assert_eq!(v("m2").0, "ignore");
    assert_eq!(v("m3").0, "sent");
    assert_eq!(
        v("m4"),
        ("fyi".into(), Some(0)),
        "a low-confidence ask is not a todo"
    );
    let todos = todos::list(
        &c,
        &todos::Filter {
            status: Some("suggested".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(todos.len(), 1);
    assert_eq!(
        (
            todos[0].text.as_str(),
            todos[0].due.as_deref(),
            todos[0].source_kind.as_deref()
        ),
        (
            "Send the signed contract to Pia",
            Some("2025-12-05"),
            Some("gmail")
        )
    );
    assert!(todos[0]
        .notes
        .as_deref()
        .unwrap()
        .contains("https://mail.google.com/x"));
}

#[test]
fn with_no_agent_available_the_mail_waits_and_nothing_is_guessed() {
    let c = katniss_core::db::open_in_memory().unwrap();
    mail(
        &c,
        "m1",
        NOW - 100,
        "Pia",
        "pia@acme.com",
        "Contract",
        "please sign",
        0,
        0,
    );
    let model = fake(|_| Err(Ask::Wait("both agents are rate limited".into())));
    assert!(matches!(
        triage::triage_mail(&c, &model, "me@x.com", "2025-11-24", NOW),
        Err(Ask::Wait(_))
    ));
    assert_eq!(triage::mail_waiting(&c).unwrap(), 1);
    let nothing = fake(|_| Ok(json!({"results": []})));
    assert!(matches!(
        triage::triage_mail(&c, &nothing, "me@x.com", "2025-11-24", NOW),
        Err(Ask::Failed(_))
    ));
    assert_eq!(
        triage::mail_waiting(&c).unwrap(),
        1,
        "an unusable answer settles nothing"
    );
}

#[test]
fn only_fresh_important_mail_is_announced_once() {
    let c = katniss_core::db::open_in_memory().unwrap();
    mail(&c, "old", NOW - 86_400, "A", "a@x.com", "Old", "x", 0, 0);
    mail(&c, "new", NOW - 120, "Pia", "p@x.com", "Fresh", "x", 0, 0);
    mail(&c, "fyi", NOW - 100, "B", "b@x.com", "Meh", "x", 0, 0);
    c.execute(
        "UPDATE gmail_messages SET verdict='important', reason='why' WHERE id IN ('old','new')",
        [],
    )
    .unwrap();
    c.execute("UPDATE gmail_messages SET verdict='fyi' WHERE id='fyi'", [])
        .unwrap();
    let n = triage::due_notices(&c, NOW, 2 * 3600).unwrap();
    assert_eq!(n.len(), 1);
    assert_eq!(
        (n[0].title.as_str(), n[0].body.as_str()),
        ("Pia", "Fresh\nwhy")
    );
    triage::mark_notified(&c, &n[0].id, NOW).unwrap();
    assert!(
        triage::due_notices(&c, NOW + 10, 2 * 3600)
            .unwrap()
            .is_empty(),
        "announced once"
    );
}

#[test]
fn a_slack_request_becomes_one_suggested_todo_and_chatter_is_not_asked_about() {
    let c = katniss_core::db::open_in_memory().unwrap();
    #[allow(clippy::too_many_arguments)]
    let ins = |ts: &str, user: &str, text: &str, kind: &str, mine: i64, mentions: i64| {
        c.execute(
            "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, channel_kind, user_id, user_name, text, permalink, mine, mentions_me, created_at)
             VALUES(?8,?1,?2,'dev',?3,?4,?4,?5,'https://x.slack.com/p'||?1,?6,?7,1)",
            params![ts, ts.split('.').next().unwrap().parse::<i64>().unwrap(), kind, user, text, mine, mentions, if kind == "im" { "D1" } else { "C1" }],
        )
        .unwrap();
    };
    ins(
        "1764000100.000100",
        "Pia",
        "<@U1> can you review the PR today?",
        "public",
        0,
        1,
    );
    ins("1764000200.000100", "me", "sure", "public", 1, 0);
    ins("1764000300.000100", "Remy", "lunch anyone", "public", 0, 0);
    ins("1764000400.000100", "Sam", "thanks!", "im", 0, 0);
    assert_eq!(triage::slack_waiting(&c).unwrap(), 2);
    let model = fake(|_| {
        Ok(json!({"results": [
            {"n": 1, "ask_text": "Review Pia's PR", "ask_quote": "can you review the PR today?", "ask_due": null, "confidence": 0.9},
            {"n": 2, "ask_text": null, "ask_quote": null, "ask_due": null, "confidence": 0.1}]}))
    });
    for _ in 0..2 {
        triage::triage_slack(&c, &model, "2025-11-24", NOW).unwrap();
    }
    assert_eq!(model.seen.borrow().len(), 1);
    let sent = model.seen.borrow()[0].clone();
    assert!(
        !sent.contains("lunch anyone"),
        "unaddressed chatter isn't sent: {sent}"
    );
    let todos = todos::list(
        &c,
        &todos::Filter {
            status: Some("suggested".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].text, "Review Pia's PR");
    assert!(todos[0]
        .notes
        .as_deref()
        .unwrap()
        .contains("https://x.slack.com/p1764000100.000100"));
}
