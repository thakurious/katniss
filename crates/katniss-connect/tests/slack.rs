//! Slack through a fake `slack-mcp` (A12.3/A12.3b acceptance): picked conversations sync incrementally with no
//! duplicates, an unpicked one is never read, a closed laptop loses nothing, the write tools are never called, and a
//! signed-out Slack is a reason, not a crash.

use std::path::PathBuf;

use katniss_connect::remote::Launch;
use katniss_connect::slack::{self, Slack};
use katniss_connect::slack_files::Files;
use katniss_core::integrations as integ;
use serde_json::{json, Value};

struct Fx {
    dir: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let dir = std::env::temp_dir().join(format!("katniss-slack-{name}-{}", std::process::id()));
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
    /// Katniss's Slack helper, played by the fake server in its helper mode (`raw.json` is what Slack holds).
    fn files(&self) -> Files {
        let fake = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/fake_remote_mcp.py"
        );
        Files::with_launch(
            Launch {
                program: fake.into(),
                args: vec![
                    "run".into(),
                    "--directory".into(),
                    self.dir.display().to_string(),
                    "python".into(),
                ],
            },
            self.dir.join("cache").join("slack-files"),
        )
    }
    fn raw(&self, v: Value) {
        std::fs::write(self.dir.join("raw.json"), v.to_string()).unwrap();
    }
    fn helper_calls(&self) -> usize {
        std::fs::read_to_string(self.dir.join("helper.log"))
            .unwrap_or_default()
            .lines()
            .count()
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
    let c = katniss_core::db::open_in_memory().unwrap();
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
    let c = katniss_core::db::open_in_memory().unwrap();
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
    let c = katniss_core::db::open_in_memory().unwrap();
    integ::select(&c, "slack", "channel", "C1", "#dev", None, 1).unwrap();
    let mut s = fx.slack();
    let e = slack::sync(&c, &mut s, 3, NOW).unwrap_err();
    assert!(e.to_string().contains("not signed in"));
    let (_, err) = integ::health(&c, "slack").unwrap();
    assert!(err.unwrap().contains("not signed in"));
}

fn table() -> Value {
    json!([{"type": "table", "rows": [
        [{"type": "raw_text", "text": "Source"}, {"type": "raw_text", "text": "Cost"}],
        [{"type": "raw_text", "text": "StopForumSpam"}, {"type": "raw_text", "text": "Free"}]]}])
}

fn text_of(c: &rusqlite::Connection, ts: &str) -> String {
    c.query_row("SELECT text FROM slack_messages WHERE ts=?1", [ts], |r| {
        r.get(0)
    })
    .unwrap()
}

#[test]
fn the_stored_copy_keeps_tables_and_files_once_and_a_failed_run_is_made_up_next_time() {
    let fx = Fx::new("rich");
    let mut d = world(vec![]);
    d["messages"]["C1"][2]["text"] = json!("This message contains interactive elements.");
    d["messages"]["C1"][1]["text"] = json!("");
    fx.data(d);
    let mut snippet = json!({"id": "F1", "name": "notes.txt", "mimetype": "text/plain", "mode": "snippet", "size": 9,
        "permalink": "https://x.slack.com/files/U1/F1/notes.txt", "url_private": "https://files.slack.com/files-pri/T-F1/notes.txt"});
    snippet["filetype"] = json!("text");
    fx.raw(json!({"messages": {
        "1764000200.000100": {"files": [snippet]},
        "1764000300.000100": {"blocks": table()}},
        "blobs": {"F1": "call me xoxb-123456789012-abcdefabcdef"}}));
    let c = katniss_core::db::open_in_memory().unwrap();
    integ::select(&c, "slack", "channel", "C1", "#dev", None, 1).unwrap();
    let mut s = fx.slack();
    let files = fx.files();

    // Slack signed out for the helper: the messages are stored plain and nothing is lost.
    std::fs::write(fx.dir.join("signed_out"), "").unwrap();
    let r = slack::sync_with(&c, &mut s, Some(&files), 3, NOW).unwrap();
    assert_eq!((r.new_messages, r.failed), (3, 0));
    assert!(!text_of(&c, "1764000300.000100").contains("StopForumSpam"));

    // Next run, the helper works: the messages stored before are made up (the person's table, the file's text).
    std::fs::remove_file(fx.dir.join("signed_out")).unwrap();
    slack::sync_with(&c, &mut s, Some(&files), 3, NOW + 60).unwrap();
    let t = text_of(&c, "1764000300.000100");
    assert!(
        t.starts_with(
            "This message contains interactive elements.\n\n[rich content]\n| Source | Cost |"
        ),
        "{t}"
    );
    assert!(t.contains("| StopForumSpam | Free |"));
    let f = text_of(&c, "1764000200.000100");
    assert!(f.contains("📎 notes.txt (text/plain"), "{f}");
    assert!(f.contains("/cache/slack-files/F1-notes.txt"), "{f}");
    assert!(
        f.contains("call me") && !f.contains("xoxb-123456789012"),
        "tokens are redacted: {f}"
    );
    assert_eq!(
        text_of(&c, "1764000100.000100")
            .matches("[rich content]")
            .count(),
        0
    );

    // Idempotent: more runs add nothing and don't ask Slack again.
    let (before, rows) = (fx.helper_calls(), text_of(&c, "1764000300.000100"));
    slack::sync_with(&c, &mut s, Some(&files), 3, NOW + 120).unwrap();
    slack::sync_with(&c, &mut s, Some(&files), 3, NOW + 180).unwrap();
    assert_eq!(fx.helper_calls(), before);
    assert_eq!(text_of(&c, "1764000300.000100"), rows);
    assert_eq!(rows.matches("[rich content]").count(), 1);
    assert!(fx
        .calls()
        .iter()
        .all(|n| !n.starts_with("slack_post") && n != "slack_dm" && n != "slack_upload"));

    // A message that arrives later is read when it is stored.
    let mut d = world(vec![]);
    d["messages"]["C1"]
        .as_array_mut()
        .unwrap()
        .push(msg("1764000350.000100", "U3", "see table"));
    fx.data(d);
    let mut raw: Value =
        serde_json::from_str(&std::fs::read_to_string(fx.dir.join("raw.json")).unwrap()).unwrap();
    raw["messages"]["1764000350.000100"] = json!({"blocks": table()});
    fx.raw(raw);
    slack::sync_with(&c, &mut s, Some(&files), 3, NOW + 240).unwrap();
    assert!(text_of(&c, "1764000350.000100").starts_with("see table\n\n[rich content]\n| Source"));
}

#[test]
fn without_the_helper_the_sync_is_what_it_was() {
    let fx = Fx::new("plain");
    fx.data(world(vec![]));
    let c = katniss_core::db::open_in_memory().unwrap();
    integ::select(&c, "slack", "channel", "C1", "#dev", None, 1).unwrap();
    let mut s = fx.slack();
    slack::sync(&c, &mut s, 3, NOW).unwrap();
    assert_eq!(fx.helper_calls(), 0);
    assert_eq!(text_of(&c, "1764000300.000100"), "lunch?");
}
