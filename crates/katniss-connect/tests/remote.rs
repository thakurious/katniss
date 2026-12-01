//! Full Slack and Jira control (D42) through a fake `slack-mcp` / `jira-mcp` that lists the real servers' tools: every
//! tool is offered with its class, reads run live, a write is only a preview until the person confirms it (asked
//! twice, it is one proposal; confirmed twice, it is sent once), the write switches and the on/off switches are
//! obeyed, and a dry run stores and sends nothing.

use std::path::PathBuf;

use katniss_connect::remote::{self, Remote};
use katniss_core::config::Config;
use katniss_core::integrations as integ;
use katniss_core::paths::Paths;
use serde_json::{json, Map, Value};

struct Fx {
    dir: PathBuf,
    cfg: Config,
    paths: Paths,
}

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

impl Fx {
    fn new(name: &str) -> Fx {
        let dir =
            std::env::temp_dir().join(format!("katniss-remote-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/fake_remote_mcp.py"
        );
        let mut cfg = Config::default();
        cfg.slack.enabled = true;
        cfg.slack.write_back = true;
        cfg.slack.uv_bin = fake.into();
        cfg.slack.server_dir = dir.display().to_string();
        cfg.jira.enabled = true;
        cfg.jira.write_back = true;
        cfg.jira.uv_bin = fake.into();
        cfg.jira.mcp_dir = dir.display().to_string();
        let paths = Paths {
            home: dir.clone(),
            config_dir: dir.join("config"),
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
            runtime_dir: dir.join("run"),
        };
        Fx { dir, cfg, paths }
    }
    fn answers(&self, v: Value) {
        std::fs::write(self.dir.join("answers.json"), v.to_string()).unwrap();
    }
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

#[test]
fn every_tool_of_both_servers_is_offered_with_its_class() {
    let fx = Fx::new("tools");
    let slack = remote::op_tools(&fx.cfg, &fx.paths, &obj(json!({"server": "slack"}))).unwrap();
    let names: Vec<&str> = slack["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    // Listed without SLACK_MCP_READONLY (which would hide the three write tools); the client still calls only reads.
    assert_eq!(names.len(), 12, "{names:?}");
    assert!(
        names.contains(&"slack_dm")
            && names.contains(&"slack_post_message")
            && names.contains(&"slack_upload")
    );
    let jira = remote::op_tools(&fx.cfg, &fx.paths, &obj(json!({"server": "jira"}))).unwrap();
    let tools = jira["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 37);
    let class = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap()["class"].clone();
    assert_eq!(class("jira_search"), "read");
    assert_eq!(class("jira_create_issue"), "outside");
    assert_eq!(class("jira_add_to_sprint"), "outside");
    assert_eq!(class("jira_delete_issue"), "system");
    assert!(tools.iter().all(|t| t["placed"] == true));
    assert!(tools.iter().all(|t| t["inputSchema"].is_object()));
    assert!(fx.calls().is_empty(), "listing calls no tool");
}

#[test]
fn reads_run_live_and_a_write_is_never_run_as_a_read() {
    let fx = Fx::new("reads");
    fx.answers(json!({"jira_list_sprints": {"sprints": [{"id": 10, "name": "AD Sprint 10", "state": "active"}]}}));
    let v = remote::op_read(
        &fx.cfg,
        &fx.paths,
        &obj(json!({"server": "jira", "tool": "jira_list_sprints", "args": {"project_key": "AD"}})),
    )
    .unwrap();
    assert_eq!(v["sprints"][0]["name"], "AD Sprint 10");
    let e = remote::op_read(
        &fx.cfg,
        &fx.paths,
        &obj(json!({"server": "jira", "tool": "jira_create_issue", "args": {"project_key": "AD", "summary": "x"}})),
    )
    .unwrap_err();
    assert!(e.contains("preview"), "{e}");
    let e = remote::op_read(
        &fx.cfg,
        &fx.paths,
        &obj(json!({"server": "slack", "tool": "jira_search"})),
    )
    .unwrap_err();
    // Even a reading connection's client refuses a write by itself, before a byte is sent.
    let mut c = remote::Conn::listing(
        Remote::Slack,
        &remote::launch(&fx.cfg, &fx.paths, Remote::Slack),
    )
    .unwrap();
    assert!(c
        .read("slack_dm", &obj(json!({"user": "x", "text": "y"})))
        .is_err());
    assert!(e.contains("isn't a Slack tool"), "{e}");
    assert_eq!(
        fx.calls(),
        vec![r#"jira_list_sprints {"project_key": "AD"}"#]
    );
}

#[test]
fn a_jira_error_reaches_the_caller_as_an_error() {
    let fx = Fx::new("err");
    fx.answers(json!({"jira_get_issue": {"error": "Issue does not exist", "status_code": 404, "body": ""}}));
    let e = remote::op_read(
        &fx.cfg,
        &fx.paths,
        &obj(json!({"server": "jira", "tool": "jira_get_issue", "args": {"issue_key": "AD-0"}})),
    )
    .unwrap_err();
    assert!(e.contains("Issue does not exist (HTTP 404)"), "{e}");
}

#[test]
fn a_write_waits_for_the_person_and_is_sent_once() {
    let fx = Fx::new("write");
    let conn = katniss_core::db::open_in_memory().unwrap();
    let ask = obj(
        json!({"server": "jira", "tool": "jira_create_issue", "created_by": "claude-code",
        "args": {"project_key": "AD", "summary": "Fix the service fee on resubmit", "issue_type": "Story",
                 "description": "From Robin on Slack"}}),
    );
    let first = remote::op_propose(&fx.cfg, Some(&conn), &ask, "2026-11-27", 100).unwrap();
    assert_eq!(
        first["title"],
        "Create a story in AD: Fix the service fee on resubmit"
    );
    assert!(first["status"]
        .as_str()
        .unwrap()
        .contains("nothing has been sent"));
    let again = remote::op_propose(&fx.cfg, Some(&conn), &ask, "2026-11-27", 101).unwrap();
    assert_eq!(
        again["action"], first["action"],
        "the same write asked twice is one proposal"
    );
    assert_eq!(again["new"], false);
    let id = first["action"].as_i64().unwrap();
    let inbox: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM inbox WHERE key=?1",
            [format!("action:{id}")],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(inbox, 1, "the person sees it in the Inbox");
    assert!(
        fx.calls().is_empty(),
        "nothing is sent before the person confirms"
    );

    let c = integ::confirm(&conn, id).unwrap();
    let launch = remote::launch(&fx.cfg, &fx.paths, Remote::Jira);
    let sent = remote::send(&launch, &c);
    assert!(sent.is_ok(), "{sent:?}");
    integ::finish(&conn, c, sent, 102).unwrap();
    assert!(
        integ::confirm(&conn, id).is_err(),
        "a second yes sends nothing"
    );
    let calls = fx.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].starts_with("jira_create_issue "), "{calls:?}");
    assert!(calls[0].contains("\"summary\": \"Fix the service fee on resubmit\""));
}

#[test]
fn a_slack_message_goes_through_a_writing_instance_only_after_the_yes() {
    let fx = Fx::new("slack");
    let conn = katniss_core::db::open_in_memory().unwrap();
    let r = remote::op_propose(
        &fx.cfg,
        Some(&conn),
        &obj(json!({"server": "slack", "tool": "slack_dm", "args": {"user": "Robin", "text": "On it"}})),
        "2026-11-27",
        5,
    )
    .unwrap();
    assert_eq!(r["title"], "Message Robin");
    let c = integ::confirm(&conn, r["action"].as_i64().unwrap()).unwrap();
    let out = remote::send(&remote::launch(&fx.cfg, &fx.paths, Remote::Slack), &c);
    assert!(out.is_ok(), "the writing instance isn't read-only: {out:?}");
    assert_eq!(fx.calls().len(), 1);
}

fn send_slack(fx: &Fx, tool: &str, args: Value) -> Value {
    let conn = katniss_core::db::open_in_memory().unwrap();
    let r = remote::op_propose(
        &fx.cfg,
        Some(&conn),
        &obj(json!({"server": "slack", "tool": tool, "args": args})),
        "2026-12-01",
        5,
    )
    .unwrap();
    assert!(
        r["preview"]
            .as_str()
            .unwrap()
            .contains("Automated response by Katniss"),
        "the person sees the footer before the yes: {r}"
    );
    let c = integ::confirm(&conn, r["action"].as_i64().unwrap()).unwrap();
    remote::send(&remote::launch(&fx.cfg, &fx.paths, Remote::Slack), &c).unwrap();
    let calls = fx.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    let (name, json) = calls[0].split_once(' ').unwrap();
    assert_eq!(name, tool);
    serde_json::from_str(json).unwrap()
}

#[test]
fn a_server_that_takes_blocks_gets_the_footer_as_a_context_block() {
    let fx = Fx::new("footer-blocks");
    std::fs::write(fx.dir.join("blocks"), "").unwrap();
    let sent = send_slack(
        &fx,
        "slack_post_message",
        json!({"channel": "C1", "text": "Build is ready", "thread_ts": "1.2"}),
    );
    assert_eq!(
        sent["text"], "Build is ready",
        "the plain text is the notification fallback"
    );
    assert_eq!(sent["thread_ts"], "1.2");
    assert_eq!(sent["blocks"][0]["text"]["text"], "Build is ready");
    assert_eq!(sent["blocks"][1]["type"], "context");
    assert_eq!(
        sent["blocks"][1]["elements"][0]["text"],
        "Automated response by Katniss"
    );
    let dm = send_slack(
        &fx_again(&fx),
        "slack_dm",
        json!({"user": "Robin", "text": "On it"}),
    );
    assert_eq!(dm["blocks"][1]["type"], "context");
}

/// The same directory, calls cleared.
fn fx_again(fx: &Fx) -> Fx {
    let _ = std::fs::remove_file(fx.dir.join("calls.log"));
    Fx {
        dir: fx.dir.clone(),
        cfg: fx.cfg.clone(),
        paths: fx.paths.clone(),
    }
}

#[test]
fn a_server_without_blocks_gets_the_footer_as_the_last_line_of_the_text() {
    let fx = Fx::new("footer-text");
    let sent = send_slack(
        &fx,
        "slack_post_message",
        json!({"channel": "C1", "text": "Build is ready"}),
    );
    assert_eq!(
        sent["text"],
        "Build is ready\n\n_Automated response by Katniss_"
    );
    assert!(sent.get("blocks").is_none(), "{sent}");
}

#[test]
fn an_upload_gets_no_footer() {
    let fx = Fx::new("footer-upload");
    let conn = katniss_core::db::open_in_memory().unwrap();
    let r = remote::op_propose(
        &fx.cfg,
        Some(&conn),
        &obj(json!({"server": "slack", "tool": "slack_upload", "args": {"channel": "C1", "files": "/tmp/a.png", "comment": "x"}})),
        "d",
        1,
    )
    .unwrap();
    assert!(!r["preview"]
        .as_str()
        .unwrap()
        .contains("Automated response"));
}

#[test]
fn switches_off_mean_no_proposal_and_no_server() {
    let mut fx = Fx::new("off");
    let conn = katniss_core::db::open_in_memory().unwrap();
    let ask = obj(
        json!({"server": "jira", "tool": "jira_add_comment", "args": {"issue_key": "AD-1", "body": "x"}}),
    );
    fx.cfg.jira.write_back = false;
    let e = remote::op_propose(&fx.cfg, Some(&conn), &ask, "d", 1).unwrap_err();
    assert!(e.contains("Jira: write-back"), "{e}");
    fx.cfg.jira.enabled = false;
    let e = remote::op_read(
        &fx.cfg,
        &fx.paths,
        &obj(json!({"server": "jira", "tool": "jira_search"})),
    )
    .unwrap_err();
    assert!(e.contains("Jira is off"), "{e}");
    assert_eq!(integ::list(&conn, "pending").unwrap().len(), 0);
    assert!(fx.calls().is_empty());
}

#[test]
fn a_dry_run_stores_and_sends_nothing_and_secrets_are_refused() {
    let fx = Fx::new("dry");
    let conn = katniss_core::db::open_in_memory().unwrap();
    let v = remote::op_propose(
        &fx.cfg,
        Some(&conn),
        &obj(json!({"server": "jira", "tool": "jira_add_to_sprint", "dry_run": true,
                    "args": {"project_key": "AD", "sprint": "AD Sprint 10", "issue_keys": ["AD-7"]}})),
        "d",
        1,
    )
    .unwrap();
    assert_eq!(v["dry_run"], true);
    assert_eq!(v["title"], "Add AD-7 to AD Sprint 10");
    let none = remote::op_propose(
        &fx.cfg,
        None,
        &obj(json!({"server": "jira", "tool": "jira_delete_issue", "args": {"issue_key": "AD-7"}})),
        "d",
        1,
    )
    .unwrap();
    assert_eq!(none["class"], "system");
    assert_eq!(integ::list(&conn, "pending").unwrap().len(), 0);
    let e = remote::op_propose(
        &fx.cfg,
        None,
        &obj(json!({"server": "slack", "tool": "slack_upload", "args": {"channel": "C1", "files": "/home/x/.ssh/id_ed25519"}})),
        "d",
        1,
    )
    .unwrap_err();
    assert!(e.contains("secret"), "{e}");
    assert!(fx.calls().is_empty());
}

// ---- files and rich blocks of Slack messages (read-only) --------------------------------------------------------

impl Fx {
    fn raw(&self, v: Value) {
        std::fs::write(self.dir.join("raw.json"), v.to_string()).unwrap();
    }
    fn helper_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("helper.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

fn table_block() -> Value {
    let raw = |t: &str| json!({"type": "raw_text", "text": t});
    json!([{"type": "table", "rows": [
        [{"type": "rich_text", "elements": [{"type": "rich_text_section", "elements": [{"type": "text", "text": "Source", "style": {"bold": true}}]}]}, raw("Cost")],
        [raw("StopForumSpam"), raw("Free")]]}])
}

fn file(id: &str, name: &str, mime: &str) -> Value {
    json!({"id": id, "name": name, "mimetype": mime, "size": 20, "original_w": 10, "original_h": 10,
           "permalink": format!("https://x.slack.com/files/U1/{id}/{name}"),
           "url_private": format!("https://files.slack.com/files-pri/T-{id}/{name}")})
}

#[test]
fn slack_reads_carry_their_files_and_tables_read_only() {
    let fx = Fx::new("slackfiles");
    fx.answers(json!({"slack_messages": {"channel": "D1", "has_more": false, "next_cursor": null, "messages": [
        {"ts": "1.000001", "text": "This message contains interactive elements."},
        {"ts": "2.000001", "text": "", "files": [{"name": "shot.png", "mimetype": "image/png"}, {"name": ".env"}]},
        {"ts": "3.000001", "text": "notes", "files": [{"name": "notes.txt"}]},
        {"ts": "4.000001", "text": "just words"}]}}));
    let mut snippet = file("F3", "notes.txt", "text/plain");
    snippet["mode"] = json!("snippet");
    fx.raw(json!({"messages": {
        "1.000001": {"text": "x", "blocks": table_block()},
        "2.000001": {"files": [file("F1", "shot.png", "image/png"), file("F2", ".env", "text/plain")]},
        "3.000001": {"files": [snippet]},
        "4.000001": {"text": "just words", "blocks": [{"type": "rich_text", "elements": [
            {"type": "rich_text_section", "elements": [{"type": "text", "text": "just words"}]}]}]}},
        "blobs": {"F1": "not really a png", "F3": "line one\nthe key is xoxb-123456789012-abcdefabcdef\n"}}));

    let v = remote::op_read(
        &fx.cfg,
        &fx.paths,
        &obj(json!({"server": "slack", "tool": "slack_messages", "args": {"channel": "D1"}})),
    )
    .unwrap();
    let m = &v["messages"];
    // The table behind Slack's placeholder is the message: a Markdown table.
    assert_eq!(
        m[0]["rich_text"],
        "| Source | Cost |\n| --- | --- |\n| StopForumSpam | Free |"
    );
    // The screenshot is on disk in a private folder; the secret-looking file was never asked for.
    let path = m[1]["files"][0]["path"].as_str().unwrap();
    assert!(
        path.starts_with(fx.paths.cache_dir.join("slack-files").to_str().unwrap()),
        "{path}"
    );
    assert!(std::path::Path::new(path).is_file());
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(std::path::Path::new(path)), 0o600);
        assert_eq!(mode(&fx.paths.cache_dir.join("slack-files")), 0o700);
    }
    assert!(m[1]["files"][0]["description"]
        .as_str()
        .unwrap()
        .starts_with("image/png, 10×10"));
    assert!(
        m[1]["files"][1]["error"]
            .as_str()
            .unwrap()
            .contains("secret file"),
        "{}",
        m[1]["files"][1]
    );
    assert!(m[1]["files"][1].get("path").is_none());
    // A snippet's text is read, redacted.
    let text = m[2]["files"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("line one") && !text.contains("xoxb-123456789012"),
        "{text}"
    );
    // Blocks that only repeat the words add nothing.
    assert!(m[3].get("rich_text").is_none(), "{}", m[3]);
    assert!(v.get("rich_error").is_none());

    // One look at Slack for the messages, one download for the files, both through the read-only switch.
    let calls = fx.helper_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls.iter().all(|c| c.contains("readonly=1")), "{calls:?}");
    assert!(
        calls[0].starts_with("fetch ") && calls[1].starts_with("download "),
        "{calls:?}"
    );
    assert!(
        calls[1].contains("F1") && calls[1].contains("F3") && !calls[1].contains("F2"),
        "{calls:?}"
    );
    assert!(!fx.calls().iter().any(|c| c.starts_with("slack_post")
        || c.starts_with("slack_dm")
        || c.starts_with("slack_upload")));
}

#[test]
fn history_replies_and_search_are_enriched_too_and_a_reply_is_asked_by_its_thread() {
    let fx = Fx::new("slackshapes");
    fx.answers(json!({
        "slack_history": [{"ts": "1.000001", "user": "U1", "text": "This message contains interactive elements.", "files": []}],
        "slack_replies": {"channel": "C1", "thread_ts": "5.000001", "messages": [
            {"ts": "5.000001", "text": "parent"}, {"ts": "6.000001", "thread_ts": "5.000001", "text": "This message contains interactive elements."}]},
        "slack_search": {"total": 1, "matches": [{"ts": "6.000001", "channel": {"id": "C1"}, "text": "This message contains interactive elements.",
            "permalink": "https://x.slack.com/archives/C1/p6000001?thread_ts=5.000001&cid=C1"}]}}));
    fx.raw(json!({"messages": {
        "1.000001": {"blocks": table_block()}, "5.000001": {"text": "parent"}, "6.000001": {"blocks": table_block()}}, "blobs": {}}));
    let read = |tool: &str, args: Value| {
        remote::op_read(
            &fx.cfg,
            &fx.paths,
            &obj(json!({"server": "slack", "tool": tool, "args": args})),
        )
        .unwrap()
    };
    let h = read("slack_history", json!({"channel": "D1", "limit": 5}));
    assert!(
        h[0]["rich_text"]
            .as_str()
            .unwrap()
            .starts_with("| Source | Cost |"),
        "{h}"
    );
    let r = read(
        "slack_replies",
        json!({"channel": "C1", "thread_ts": "5.000001"}),
    );
    assert!(r["messages"][0].get("rich_text").is_none());
    assert!(r["messages"][1]["rich_text"]
        .as_str()
        .unwrap()
        .contains("StopForumSpam"));
    let s = read("slack_search", json!({"query": "fraud"}));
    assert!(
        s["matches"][0]["rich_text"]
            .as_str()
            .unwrap()
            .contains("StopForumSpam"),
        "{s}"
    );
    let calls = fx.helper_calls();
    assert!(
        calls.iter().any(|c| c.contains(r#""channel": "D1""#)),
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .filter(|c| c.contains(r#""thread_ts": "5.000001""#))
            .count()
            >= 2,
        "a reply is looked up in its thread (from its permalink in a search): {calls:?}"
    );
}

#[test]
fn when_slack_cant_be_reached_the_plain_answer_is_kept_with_the_reason() {
    let fx = Fx::new("slacksignedout");
    fx.answers(json!({"slack_messages": {"channel": "D1", "messages": [{"ts": "1.000001", "text": "hi"}]}}));
    std::fs::write(fx.dir.join("signed_out"), "").unwrap();
    let v = remote::op_read(
        &fx.cfg,
        &fx.paths,
        &obj(json!({"server": "slack", "tool": "slack_messages", "args": {"channel": "D1"}})),
    )
    .unwrap();
    assert_eq!(v["messages"][0]["text"], "hi");
    assert!(
        v["rich_error"].as_str().unwrap().contains("not signed in"),
        "{v}"
    );
}
