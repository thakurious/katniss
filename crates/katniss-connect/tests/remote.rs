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
