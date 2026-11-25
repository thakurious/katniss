//! Slack through a fake `slack-mcp` (A12.3/A12.3b acceptance): picked conversations sync incrementally with no
//! duplicates, an unpicked one is never read, a closed laptop loses nothing, the write tools are never called, and a
//! signed-out Slack is a reason, not a crash.

use std::path::PathBuf;

use almanac_connect::slack::{self, Slack};
use almanac_core::integrations as integ;
use serde_json::{json, Value};

struct Fx {
    dir: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let dir = std::env::temp_dir().join(format!("almanac-slack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Fx { dir }
    }
    fn data(&self, v: Value) {
        std::fs::write(self.dir.join("data.json"), v.to_string()).unwrap();
    }
    fn slack(&self) -> Slack {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/fake_slack_mcp.py"
        );
        Slack::start_with(
            "python3",
            &[
                script.into(),
                self.dir.join("data.json").display().to_string(),
                self.dir.join("calls.log").display().to_string(),
            ],
        )
        .unwrap()
    }
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

fn msg(ts: &str, user: &str, text: &str) -> Value {
    json!({"ts": ts, "user": user, "user_name": user, "text": text, "permalink": format!("https://x.slack.com/archives/C1/p{ts}")})
}

fn world(extra: Vec<Value>) -> Value {
    let mut c1 = vec![
        msg(
            "1764000100.000100",
            "U2",
            "can you review <@U1> the PR today? token xoxb-123456789012-abcdefabcdef",
        ),
        msg("1764000200.000100", "U1", "on it"),
        msg("1764000300.000100", "U3", "lunch?"),
    ];
    c1.extend(extra);
    json!({"me": "U1", "page": 2,
        "conversations": [
            {"id": "C1", "kind": "public", "title": "dev"},
            {"id": "C9", "kind": "public", "title": "random"},
            {"id": "D1", "kind": "im", "title": "Pia", "user": "U2"}],
        "messages": {"C1": c1, "C9": [msg("1764000150.000100", "U3", "secret chatter")],
                     "D1": [msg("1764000250.000100", "U2", "ping")]},
        "replies": {}})
}

const NOW: i64 = 1_764_000_400;

#[test]
fn picked_conversations_sync_incrementally_without_duplicates_and_unpicked_ones_are_never_read() {
    let fx = Fx::new("sync");
    fx.data(world(vec![]));
    let c = almanac_core::db::open_in_memory().unwrap();
    // Nothing chosen: nothing read, Slack isn't even started for messages.
    let mut s = fx.slack();
    assert_eq!(
        slack::sync(&c, &mut s, 3, NOW).unwrap(),
        slack::Report::default()
    );
    assert!(fx.calls().is_empty());

    integ::select(&c, "slack", "channel", "C1", "#dev", None, 1).unwrap();
    integ::select(&c, "slack", "person", "U2", "Pia", None, 1).unwrap();
    let r = slack::sync(&c, &mut s, 3, NOW).unwrap();
    assert_eq!((r.conversations, r.new_messages, r.failed), (2, 4, 0));
    let r = slack::sync(&c, &mut s, 3, NOW + 60).unwrap();
    assert_eq!(r.new_messages, 0, "a second run stores nothing new");
    assert_eq!(
        c.query_row("SELECT count(*) FROM slack_messages", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        4
    );

    let (text, mine, mentions): (String, i64, i64) = c
        .query_row(
            "SELECT text, mine, mentions_me FROM slack_messages WHERE ts='1764000100.000100'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert!(
        !text.contains("xoxb-123456789012"),
        "tokens are redacted before storing: {text}"
    );
    assert_eq!((mine, mentions), (0, 1));
    let mine_n: i64 = c
        .query_row(
            "SELECT count(*) FROM slack_messages WHERE mine=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mine_n, 1);
    // C9 was never asked for, and neither was any write tool.
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM slack_messages WHERE channel_id='C9'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    let calls = fx.calls();
    assert!(
        calls
            .iter()
            .all(|n| !["slack_post_message", "slack_dm", "slack_upload"].contains(&n.as_str())),
        "{calls:?}"
    );
}

#[test]
fn a_closed_laptop_loses_nothing_and_threads_are_read() {
    let fx = Fx::new("closed");
    fx.data(world(vec![]));
    let c = almanac_core::db::open_in_memory().unwrap();
    integ::select(&c, "slack", "channel", "C1", "#dev", None, 1).unwrap();
    let mut s = fx.slack();
    slack::sync(&c, &mut s, 3, NOW).unwrap();

    // Hours pass with the laptop closed: new messages (one is a thread parent) and a reply arrive.
    let mut d = world(vec![]);
    let mut parent = msg("1764030000.000100", "U2", "deploy plan?");
    parent["reply_count"] = json!(1);
    parent["thread_ts"] = json!("1764030000.000100");
    d["messages"]["C1"].as_array_mut().unwrap().push(parent);
    d["messages"]["C1"]
        .as_array_mut()
        .unwrap()
        .push(msg("1764030500.000100", "U3", "later"));
    let mut reply = msg("1764030100.000200", "U1", "I'll do it tomorrow");
    reply["thread_ts"] = json!("1764030000.000100");
    d["replies"] = json!({"C1:1764030000.000100": [d["messages"]["C1"][3].clone(), reply]});
    fx.data(d);
    let r = slack::sync(&c, &mut s, 3, NOW + 30_000).unwrap();
    assert_eq!(
        r.new_messages, 3,
        "two new messages and the thread's reply, once"
    );
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM slack_messages WHERE thread_ts='1764030000.000100'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        slack::sync(&c, &mut s, 3, NOW + 30_060)
            .unwrap()
            .new_messages,
        0
    );
}

#[test]
fn the_write_tools_cannot_be_called_even_by_mistake() {
    let fx = Fx::new("readonly");
    fx.data(world(vec![]));
    let mut s = fx.slack();
    let e = s.post_for_test().unwrap_err().to_string();
    assert!(e.contains("won't call slack_post_message"), "{e}");
    assert!(
        fx.calls().is_empty(),
        "the refusal happens before anything is sent"
    );
}

#[test]
fn a_signed_out_slack_is_a_reason_in_the_card_not_a_crash() {
    let fx = Fx::new("signedout");
    let mut d = world(vec![]);
    d["signed_out"] = json!(true);
    fx.data(d);
    let c = almanac_core::db::open_in_memory().unwrap();
    integ::select(&c, "slack", "channel", "C1", "#dev", None, 1).unwrap();
    let mut s = fx.slack();
    let e = slack::sync(&c, &mut s, 3, NOW).unwrap_err();
    assert!(e.to_string().contains("not signed in"));
    let (_, err) = integ::health(&c, "slack").unwrap();
    assert!(err.unwrap().contains("not signed in"));
}
