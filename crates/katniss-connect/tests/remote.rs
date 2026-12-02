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
    // The server's 58 (12 before D75, 46 since), and her three of her own for Slack's files (download, read, check the token).
    assert_eq!(names.len(), 61, "{names:?}");
    assert!(names.contains(&"slack_file_download") && names.contains(&"slack_file_read"));
    assert!(
        names.contains(&"slack_dm")
            && names.contains(&"slack_post_message")
            && names.contains(&"slack_upload")
    );
    // Every Slack tool the server lists is placed (none is a silent gap), and the classes are the ones D75 chose.
    let sclass = |n: &str| {
        slack["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == n)
            .unwrap()["class"]
            .clone()
    };
    assert!(slack["tools"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["placed"] == true));
    for read in [
        "slack_get_message",
        "slack_list_pins",
        "slack_get_reactions",
        "slack_channel_info",
        "slack_list_reminders",
    ] {
        assert_eq!(sclass(read), "read", "{read}");
    }
    for out in [
        "slack_edit_message",
        "slack_add_reaction",
        "slack_pin_message",
        "slack_set_status",
        "slack_invite_to_channel",
    ] {
        assert_eq!(sclass(out), "outside", "{out}");
    }
    for gone in [
        "slack_delete_message",
        "slack_delete_file",
        "slack_delete_reminder",
        "slack_remove_bookmark",
        "slack_remove_from_channel",
        "slack_leave_channel",
        "slack_archive_channel",
    ] {
        assert_eq!(sclass(gone), "system", "{gone} can't be put back");
    }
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
    // Each file names its id, so it can be asked for.
    assert_eq!(m[1]["files"][0]["id"], "F1");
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

// ---- Slack's files: download, read, check (her own tools beside the server's) -----------------------------------

/// A two-page PDF with a text layer (hand-written; the reader repairs its table of contents).
fn pdf_with(pages: &[&str]) -> String {
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            (0..pages.len())
                .map(|i| format!("{} 0 R", 4 + 2 * i))
                .collect::<Vec<_>>()
                .join(" "),
            pages.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    for (i, t) in pages.iter().enumerate() {
        let body = format!("BT /F1 18 Tf 72 700 Td ({t}) Tj ET");
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + 2 * i));
        objs.push(format!(
            "<< /Length {} >>\nstream\n{body}\nendstream",
            body.len()
        ));
    }
    let mut out = String::from("%PDF-1.4\n");
    for (i, o) in objs.iter().enumerate() {
        out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
    }
    out.push_str("trailer\n<< /Root 1 0 R /Size 99 >>\n%%EOF\n");
    out
}

fn have(tool: &str) -> bool {
    std::process::Command::new(tool)
        .arg("-v")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

fn slack_file(id: &str, name: &str, mime: &str, channel: &str, ts: &str) -> Value {
    let mut f = file(id, name, mime);
    f["url_private_download"] = json!(format!(
        "https://files.slack.com/files-pri/T-{id}/download/{name}"
    ));
    json!({"file": f, "shares": [{"channel": channel, "ts": ts, "thread_ts": null}]})
}

#[test]
fn a_slack_file_is_downloaded_by_id_read_page_by_page_and_asked_again_without_slack() {
    if !have("pdftotext") {
        eprintln!("skipped: pdftotext is not installed");
        return;
    }
    let fx = Fx::new("filetools");
    fx.raw(json!({"files": {
            "F0AGREEMENT1": slack_file("F0AGREEMENT1", "Agreement One.pdf", "application/pdf", "D1", "10.000001"),
            "F0SECRET0001": slack_file("F0SECRET0001", ".env", "text/plain", "D1", "10.000001")},
        "blobs": {"F0AGREEMENT1": pdf_with(&["Indemnity cap is twice the fees", "Termination for convenience"])}}));
    let run = |tool: &str, args: Value| {
        remote::op_read(
            &fx.cfg,
            &fx.paths,
            &obj(json!({"server": "slack", "tool": tool, "args": args})),
        )
    };

    // The tools are offered beside the server's own, as reads (or local), never as writes.
    let tools = remote::op_tools(&fx.cfg, &fx.paths, &obj(json!({"server": "slack"}))).unwrap();
    let class = |n: &str| {
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == n)
            .unwrap()["class"]
            .clone()
    };
    assert_eq!(class("slack_file_download"), "local");
    assert_eq!(class("slack_file_read"), "read");

    // By the permalink; the folder is the conversation and the message it was shared in.
    let d = run(
        "slack_file_download",
        json!({"file": "https://x.slack.com/files/U1/F0AGREEMENT1/Agreement_One.pdf"}),
    )
    .unwrap();
    let path = std::path::PathBuf::from(d["path"].as_str().unwrap());
    assert_eq!(
        path,
        fx.paths
            .data_dir
            .join("slack-files/D1/10.000001/F0AGREEMENT1-Agreement One.pdf")
    );
    assert!(path.is_file());
    assert_eq!(d["type"], "pdf");
    assert_eq!(d["text_found"], true);
    assert_eq!(d["pages"], 2);
    assert!(d["bytes"].as_u64().unwrap() > 100);
    assert_eq!(d["already_downloaded"], false);
    // What was found in it is kept beside it, for the index.
    let kept = katniss_core::slackfiles::all_with_text(&katniss_core::slackfiles::root(&fx.paths));
    assert_eq!(kept.len(), 1);
    assert!(
        kept[0].pages[0].contains("Indemnity cap"),
        "{:?}",
        kept[0].pages
    );

    // Page by page.
    let r = run(
        "slack_file_read",
        json!({"file": "F0AGREEMENT1", "pages": 1}),
    )
    .unwrap();
    assert_eq!(r["page_count"], 2);
    assert_eq!(r["pages"][0]["page"], 1);
    assert!(r["pages"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Indemnity cap is twice the fees"));
    assert_eq!(r["next_page"], 2);
    let r2 = run(
        "slack_file_read",
        json!({"file": "F0AGREEMENT1", "page": 2}),
    )
    .unwrap();
    assert!(r2["pages"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Termination"));
    assert!(r2["next_page"].is_null());

    // Asked again, nothing is fetched from Slack: one look at the file, one download.
    let calls = fx.helper_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[0].starts_with("info ") && calls[1].starts_with("download "),
        "{calls:?}"
    );
    assert!(calls.iter().all(|c| c.contains("readonly=1")));

    // A secret-looking file is never downloaded; a bad id is refused before Slack is asked.
    let e = run("slack_file_download", json!({"file": "F0SECRET0001"})).unwrap_err();
    assert!(e.contains("secret"), "{e}");
    let e = run("slack_file_download", json!({"file": "not a file"})).unwrap_err();
    assert!(e.contains("file id"), "{e}");
    let e = run(
        "slack_file_download",
        json!({"file": "F0AGREEMENT1", "channel": "../x", "ts": "1.0"}),
    );
    assert!(
        e.is_ok(),
        "an id already downloaded is found whatever folder is named"
    );
    let e = run(
        "slack_file_download",
        json!({"file": "F0UNKNOWN001", "channel": "../x", "ts": "1.0"}),
    )
    .unwrap_err();
    assert!(e.contains("doesn't know"), "{e}");
}

#[test]
fn an_image_comes_with_its_path_for_the_model_to_look_at_and_a_message_with_its_table() {
    let fx = Fx::new("filetools-image");
    let mut shot = slack_file("F0SHOT00001", "shot.png", "image/png", "D1", "3.000001");
    shot["file"]["original_w"] = json!(10);
    fx.raw(json!({"files": {"F0SHOT00001": shot},
        "blobs": {"F0SHOT00001": "not really a png"},
        "messages": {"1.000001": {"text": "x", "blocks": table_block(),
            "files": [file("F0SHOT00001", "shot.png", "image/png")]}}}));
    let run = |args: Value| {
        remote::op_read(
            &fx.cfg,
            &fx.paths,
            &obj(json!({"server": "slack", "tool": "slack_file_read", "args": args})),
        )
        .unwrap()
    };
    let v = run(json!({"file": "F0SHOT00001"}));
    let image = v["image_path"].as_str().unwrap();
    assert!(
        image.starts_with(fx.paths.data_dir.join("slack-files").to_str().unwrap()),
        "{image}"
    );
    assert!(v["picture"].as_str().unwrap().contains("attached"));
    let v = run(json!({"file": "F0SHOT00001", "look": false}));
    assert!(v.get("image_path").is_none());

    // A message with no file named: its blocks as Markdown, its files by id.
    let m = run(json!({"channel": "D1", "ts": "1.000001"}));
    assert_eq!(
        m["blocks"],
        "| Source | Cost |\n| --- | --- |\n| StopForumSpam | Free |"
    );
    assert_eq!(m["files"][0]["id"], "F0SHOT00001");
    assert_eq!(m["files"][0]["type"], "image");
}

#[test]
fn the_token_is_checked_for_files_read_and_the_person_is_told_to_re_authorise() {
    let fx = Fx::new("filetools-scopes");
    let check = |scopes: Value| {
        fx.raw(json!({"scopes": scopes}));
        remote::op_read(
            &fx.cfg,
            &fx.paths,
            &obj(json!({"server": "slack", "tool": "slack_files_check"})),
        )
        .unwrap()
    };
    let bad =
        check(json!({"scopes": ["channels:history"], "files_read": false, "token_kind": "xoxb"}));
    assert_eq!(bad["files_read"], false);
    assert!(
        bad["message"].as_str().unwrap().contains("re-authorise"),
        "{bad}"
    );
    let ok = check(json!({"scopes": ["files:read"], "files_read": true, "token_kind": "xoxp"}));
    assert!(ok["message"].as_str().unwrap().contains("files:read"));
    let classic =
        check(json!({"scopes": ["client", "read"], "files_read": true, "token_kind": "xoxc"}));
    assert!(
        classic["message"].as_str().unwrap().contains("Desktop"),
        "{classic}"
    );
    let desktop = check(json!({"scopes": null, "files_read": true, "token_kind": "xoxc"}));
    assert!(
        desktop["message"].as_str().unwrap().contains("Desktop"),
        "{desktop}"
    );
    // A download Slack refuses says the same.
    fx.raw(json!({"files": {"F0REFUSED001": {"ok": false, "error": "missing_scope"}}}));
    let e = remote::op_read(
        &fx.cfg,
        &fx.paths,
        &obj(json!({"server": "slack", "tool": "slack_file_download", "args": {"file": "F0REFUSED001"}})),
    )
    .unwrap_err();
    assert!(
        e.contains("re-authorise") && e.contains("missing_scope"),
        "{e}"
    );
}

#[test]
fn a_recording_is_transcribed_locally_when_read_and_then_searched_like_the_rest() {
    use base64::Engine;
    if !have("ffmpeg") {
        eprintln!("skipped: ffmpeg is not installed");
        return;
    }
    let mut fx = Fx::new("filetools-audio");
    // A second of silence as a WAV (hand-written header), and a stand-in speech model that "hears" a fixed sentence.
    let mut wav = Vec::new();
    let data = vec![0u8; 16000 * 2];
    for part in [
        b"RIFF".to_vec(),
        (36 + data.len() as u32).to_le_bytes().to_vec(),
        b"WAVEfmt ".to_vec(),
        16u32.to_le_bytes().to_vec(),
        1u16.to_le_bytes().to_vec(),
        1u16.to_le_bytes().to_vec(),
        16000u32.to_le_bytes().to_vec(),
        32000u32.to_le_bytes().to_vec(),
        2u16.to_le_bytes().to_vec(),
        16u16.to_le_bytes().to_vec(),
        b"data".to_vec(),
        (data.len() as u32).to_le_bytes().to_vec(),
        data,
    ] {
        wav.extend(part);
    }
    let fake = fx.dir.join("whisper-cli");
    std::fs::write(
        &fake,
        r#"#!/usr/bin/env python3
import json, sys
out = sys.argv[sys.argv.index("-of") + 1]
json.dump({"result": {"language": "en"}, "transcription": [
    {"offsets": {"from": 0, "to": 2000}, "text": " The vendor agreed to the indemnity cap."},
    {"offsets": {"from": 65000, "to": 70000}, "text": " Sign by Friday."}]}, open(out + ".json", "w"))
"#,
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    fx.cfg.meetings.whisper_bin = fake.display().to_string();
    fx.raw(json!({"files": {"F0CALL000001": slack_file("F0CALL000001", "call.wav", "audio/wav", "D1", "5.000001")},
        "blobs": {"F0CALL000001": {"b64": base64::engine::general_purpose::STANDARD.encode(&wav)}}}));
    let run = |tool: &str| {
        remote::op_read(
            &fx.cfg,
            &fx.paths,
            &obj(json!({"server": "slack", "tool": tool, "args": {"file": "F0CALL000001"}})),
        )
        .unwrap()
    };
    // Downloading does not transcribe (it is slow); reading does, with times, and keeps the text for the index.
    let d = run("slack_file_download");
    assert_eq!(d["type"], "audio");
    assert_eq!(d["text_found"], false);
    let r = run("slack_file_read");
    let text = r["pages"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("[00:00] The vendor agreed to the indemnity cap."),
        "{text}"
    );
    assert!(text.contains("[01:05] Sign by Friday."), "{text}");
    let kept = katniss_core::slackfiles::all_with_text(&katniss_core::slackfiles::root(&fx.paths));
    assert_eq!(kept.len(), 1);
}

#[test]
fn editing_runs_at_once_when_asked_deleting_never_and_a_read_only_listing_has_no_write() {
    let fx = Fx::new("slackmore");
    let ask = |tool: &str| {
        obj(
            json!({"server": "slack", "tool": tool, "args": {"channel": "C1", "ts": "1795589115.209299"}}),
        )
    };
    // D64: a placed Outside write runs at once in the person's own request; a System one (a delete) always waits for the yes.
    assert!(remote::runs_when_asked(&ask("slack_edit_message")));
    assert!(remote::runs_when_asked(&ask("slack_add_reaction")));
    assert!(!remote::runs_when_asked(&ask("slack_delete_message")));
    assert!(!remote::runs_when_asked(&ask("slack_archive_channel")));
    // The previews say what will happen, and a delete says it can't be undone.
    let (title, body) = remote::preview(
        Remote::Slack,
        "slack_delete_message",
        &obj(json!({"channel": "C1", "ts": "1795589115.209299"})),
    );
    assert_eq!(title, "Delete a message in C1");
    assert!(body.contains("can't be undone"), "{body}");
    let (title, body) = remote::preview(
        Remote::Slack,
        "slack_edit_message",
        &obj(json!({"channel": "C1", "ts": "1795589115.209299", "text": "ship it monday"})),
    );
    assert_eq!(title, "Edit a message in C1");
    assert!(body.contains("> ship it monday"), "{body}");
    assert_eq!(
        remote::preview(Remote::Slack, "slack_set_status", &obj(json!({"text": ""}))).0,
        "Clear your Slack status"
    );
    // Reads run live; a write is refused as a read before anything is sent.
    fx.answers(json!({"slack_get_message": {"text": "ship it friday", "user_name": "Alex"}}));
    let v = remote::op_read(&fx.cfg, &fx.paths, &obj(json!({"server": "slack", "tool": "slack_get_message", "args": {"channel": "C1", "ts": "1795589115.209299"}}))).unwrap();
    assert_eq!(v["text"], "ship it friday");
    let e = remote::op_read(&fx.cfg, &fx.paths, &obj(json!({"server": "slack", "tool": "slack_delete_message", "args": {"channel": "C1", "ts": "1795589115.209299"}}))).unwrap_err();
    assert!(e.contains("preview"), "{e}");
    assert!(
        fx.calls()
            .iter()
            .all(|c| !c.starts_with("slack_delete_message")),
        "{:?}",
        fx.calls()
    );
}
