use std::io::Cursor;

use serde_json::{json, Value};

use super::tools::Backend;
use super::*;

#[derive(Default)]
struct Fake {
    calls: Vec<(String, Value)>,
    client: String,
    fail: Option<String>,
}

impl Backend for Fake {
    fn call(&mut self, op: &str, params: Value) -> Result<Value, String> {
        self.calls.push((op.to_string(), params.clone()));
        if let Some(e) = &self.fail {
            return Err(e.clone());
        }
        Ok(match op {
            "search" => {
                json!({"hits": [{"kind": "session", "id": "claude:s1", "title": "Mandate retry", "snippet": "token sk-ant-api03-abcdefghijklmnopqrstuvwx"}]})
            }
            "mail_compose" => json!({"action": 7, "preview": "**To:** a@b.com"}),
            "time_day" => {
                json!({"entries": [{"id": 1, "running": false}, {"id": 2, "running": true, "todo_text": "x"}]})
            }
            "time_running" => {
                assert_eq!(
                    params["peek"],
                    json!(true),
                    "an agent leaves the idle notice to the person"
                );
                json!({"entry": {"id": 2, "running": true, "todo_text": "x"}})
            }
            "status" => json!({"daemon": "ok"}),
            "remote_tools" if params["server"] == "jira" => json!({"tools": [
                {"name": "jira_search", "description": "Search issues with JQL.", "class": "read",
                 "inputSchema": {"type": "object", "properties": {"jql": {"type": "string"}}, "required": ["jql"]}},
                {"name": "jira_create_issue", "description": "Create an issue.", "class": "outside",
                 "inputSchema": {"type": "object", "properties": {"project_key": {"type": "string"}, "summary": {"type": "string"},
                     "description": {"anyOf": [{"type": "string"}, {"type": "null"}], "default": null}}, "required": ["project_key", "summary"]}},
                {"name": "jira_delete_issue", "description": "Delete an issue.", "class": "system",
                 "inputSchema": {"type": "object", "properties": {"issue_key": {"type": "string"}}}}]}),
            "remote_tools" => return Err("Slack is off".into()),
            "remote_read" if params["args"]["jql"] == "x" => json!([{"key": "AD-1"}]),
            "remote_propose" => {
                json!({"action": 4, "title": "Create a task in AD: x", "preview": "- **summary:** x",
                                       "class": "outside", "status": "waiting for the person's confirmation: nothing has been sent"})
            }
            "integrations_status" => {
                json!({"integrations": [{"integration": "jira"}], "pending": 1})
            }
            _ => json!({"ok": true}),
        })
    }
    fn client(&mut self, name: &str) {
        self.client = name.to_string();
    }
}

fn ask(server: &Server, b: &mut Fake, msgs: &[Value]) -> Vec<Value> {
    let input: String = msgs.iter().map(|m| format!("{m}\n")).collect();
    let mut out = Vec::new();
    serve(server, b, &mut Cursor::new(input.into_bytes()), &mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn call(name: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": name, "arguments": args}})
}

#[test]
fn the_handshake_names_the_client_lists_the_tools_with_hints_and_ignores_notifications() {
    let server = Server::new(20_000);
    let mut b = Fake::default();
    let r = ask(
        &server,
        &mut b,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "claude-code", "version": "1"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "nope"}),
            json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}),
        ],
    );
    assert_eq!(r.len(), 5, "the notification gets no reply");
    assert_eq!(r[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(r[0]["result"]["serverInfo"]["name"], "katniss");
    assert!(r[0]["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("never send anything"));
    assert_eq!(b.client, "claude-code");
    let tools = r[1]["result"]["tools"].as_array().unwrap();
    assert!(tools.len() >= 40);
    let by = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap().clone();
    assert_eq!(by("search_memory")["annotations"]["readOnlyHint"], true);
    assert_eq!(by("add_todo")["annotations"]["readOnlyHint"], false);
    assert_eq!(
        by("search_memory")["inputSchema"]["additionalProperties"],
        false
    );
    assert_eq!(r[2]["result"]["resources"], json!([]));
    assert_eq!(r[3]["error"]["code"], -32601);
    // An unknown version falls back to the newest the server speaks.
    let r = ask(
        &server,
        &mut Fake::default(),
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}}),
        ],
    );
    assert_eq!(r[0]["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn a_tool_call_goes_to_the_daemon_is_redacted_and_returned_as_text_and_structure() {
    let server = Server::new(20_000);
    let mut b = Fake::default();
    let r = ask(
        &server,
        &mut b,
        &[call(
            "search_memory",
            json!({"query": "mandates", "since": "yesterday", "kinds": ["session"]}),
        )],
    );
    assert_eq!(b.calls[0].0, "search");
    assert_eq!(b.calls[0].1["since"], "yesterday");
    let res = &r[0]["result"];
    assert_eq!(res["isError"], false);
    let text = res["content"][0]["text"].as_str().unwrap();
    assert!(
        !text.contains("sk-ant-api03-abcdefghijklmnopqrstuvwx"),
        "{text}"
    );
    assert_eq!(res["structuredContent"]["hits"][0]["id"], "claude:s1");
    // Renamed arguments reach the daemon under its names.
    ask(
        &server,
        &mut b,
        &[call("get_entity", json!({"type": "pr", "id": "o/r#7"}))],
    );
    assert_eq!(b.calls[1].1, json!({"kind": "pr", "entity": "o/r#7"}));
}

#[test]
fn bad_arguments_and_daemon_refusals_are_tool_errors_the_model_can_read_and_an_unknown_tool_is_a_protocol_error(
) {
    let server = Server::new(20_000);
    let mut b = Fake::default();
    let r = ask(
        &server,
        &mut b,
        &[
            call("search_memory", json!({})),
            call("search_memory", json!({"query": "x", "surprise": 1})),
            call("search_memory", json!({"query": "x", "limit": 500})),
            call("add_todo", json!("not an object")),
            call("confirm_pending", json!({})),
        ],
    );
    for (i, reply) in r.iter().enumerate().take(4) {
        assert_eq!(reply["result"]["isError"], true, "{i}: {reply}");
    }
    assert!(r[0]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("bad arguments"));
    assert_eq!(r[4]["error"]["code"], -32602);
    assert!(b.calls.is_empty(), "nothing invalid reached the daemon");
    b.fail = Some("the person has switched off agent writes".into());
    let r = ask(&server, &mut b, &[call("add_todo", json!({"text": "x"}))]);
    assert_eq!(r[0]["result"]["isError"], true);
    assert!(r[0]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("switched off"));
}

#[test]
fn composing_mail_says_nothing_was_sent_and_a_draft_flag_becomes_a_mode() {
    let server = Server::new(20_000);
    let mut b = Fake::default();
    let r = ask(
        &server,
        &mut b,
        &[call(
            "compose_mail",
            json!({"to": "a@b.com", "subject": "Hi", "body": "yo", "draft": true}),
        )],
    );
    assert_eq!(b.calls[0].0, "mail_compose");
    assert_eq!(b.calls[0].1["mode"], "draft");
    assert!(b.calls[0].1.get("draft").is_none());
    let out = &r[0]["result"]["structuredContent"];
    assert!(out["status"]
        .as_str()
        .unwrap()
        .contains("nothing has been sent"));
    assert_eq!(out["preview_id"], 7);
}

#[test]
fn composite_tools_combine_calls_and_a_huge_result_is_cut_to_the_cap() {
    let server = Server::new(2_500);
    let mut b = Fake::default();
    let r = ask(
        &server,
        &mut b,
        &[call("current_timer", json!({})), call("status", json!({}))],
    );
    assert_eq!(r[0]["result"]["structuredContent"]["running"]["id"], 2);
    assert_eq!(
        r[1]["result"]["structuredContent"]["waiting_for_confirmation"],
        1
    );

    struct Big;
    impl Backend for Big {
        fn call(&mut self, _: &str, _: Value) -> Result<Value, String> {
            Ok(
                json!({"hits": (0..500).map(|i| json!({"id": i, "snippet": "lorem ipsum ".repeat(10)})).collect::<Vec<_>>()}),
            )
        }
    }
    let mut out = Vec::new();
    serve(
        &server,
        &mut Big,
        &mut Cursor::new(
            format!("{}\n", call("search_memory", json!({"query": "x"}))).into_bytes(),
        ),
        &mut out,
    )
    .unwrap();
    let v: Value = serde_json::from_slice(&out).unwrap();
    let text = v["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.len() <= 2_500, "{}", text.len());
    assert!(serde_json::from_str::<Value>(text).unwrap()["_truncated"].is_string());
}

#[test]
fn garbage_gets_a_parse_error_and_a_batch_gets_a_batch_back() {
    let server = Server::new(20_000);
    let mut out = Vec::new();
    let input = format!(
        "not json\n[{},{}]\n",
        json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})
    );
    serve(
        &server,
        &mut Fake::default(),
        &mut Cursor::new(input.into_bytes()),
        &mut out,
    )
    .unwrap();
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0]["error"]["code"], -32700);
    assert_eq!(lines[1].as_array().unwrap().len(), 2);
}

/// The registry's voice-ready examples (`katniss_core::capabilities`, V12's data): each expected call is valid for its
/// tool's schema and, run through the real tool, reaches the capability's daemon op. Every MCP tool is in the registry.
#[test]
fn every_voice_ready_example_reaches_its_op_through_the_real_tool() {
    use katniss_core::capabilities::{Status, Target, CAPABILITIES};
    let server = Server::new(20_000);
    let mut checked = 0;
    for cap in CAPABILITIES
        .iter()
        .filter(|c| c.target == Target::Katniss && c.status() == Status::VoiceReady)
    {
        for ex in cap.examples {
            for (i, step) in ex.calls.iter().enumerate() {
                let args: Value = serde_json::from_str(step.args).unwrap();
                let mut b = Fake::default();
                let r = ask(&server, &mut b, &[call(step.tool, args.clone())]);
                assert_eq!(
                    r[0]["result"]["isError"],
                    json!(false),
                    "{}: {:?} step {i}: {} {args} → {}",
                    cap.label(),
                    ex.said,
                    step.tool,
                    r[0]
                );
                if i + 1 == ex.calls.len() {
                    assert!(
                        b.calls.iter().any(|(op, _)| op == cap.op),
                        "{}: {:?} calls {:?}, not {}",
                        cap.label(),
                        ex.said,
                        b.calls,
                        cap.op
                    );
                    if cap.variant == Some("discard") {
                        assert_eq!(b.calls[0].1["discard"], json!(true), "{}", cap.label());
                    }
                }
                checked += 1;
            }
        }
    }
    assert!(checked > 100, "{checked} calls checked");
    for t in tools::all() {
        assert!(
            CAPABILITIES.iter().any(|c| c.tools.contains(&t.name)),
            "MCP tool {} has no capability entry",
            t.name
        );
    }
    for cap in CAPABILITIES {
        for t in cap.tools {
            assert!(
                tools::all().iter().any(|x| x.name == *t),
                "{} names a tool that doesn't exist: {t}",
                cap.label()
            );
        }
    }
}

/// The registry's parameter schemas (A17.2's second half) agree with the daemon calls the real MCP tools make: every
/// call a voice-ready example makes reaches the daemon with parameters its capability's schema accepts.
#[test]
fn the_registry_parameters_take_what_the_tools_send() {
    use katniss_core::capabilities::{params_of, schema, Status, Target, CAPABILITIES};
    let server = Server::new(20_000);
    let mut checked = 0;
    for cap in CAPABILITIES
        .iter()
        .filter(|c| c.target == Target::Katniss && c.status() == Status::VoiceReady)
    {
        for ex in cap.examples {
            for step in ex.calls {
                let args: Value = serde_json::from_str(step.args).unwrap();
                let mut b = Fake::default();
                ask(&server, &mut b, &[call(step.tool, args)]);
                for (op, params) in &b.calls {
                    let owner = CAPABILITIES
                        .iter()
                        .filter(|c| c.target == Target::Katniss && c.op == op)
                        .find(|c| c.variant.is_none() || params["discard"] == json!(true))
                        .unwrap_or_else(|| panic!("{op} has no capability"));
                    let s = schema(params_of(owner)).unwrap();
                    if let Err(e) = katniss_llm::schema::validate(&s, params) {
                        panic!(
                            "{}: {:?}: {op} {params} doesn't fit the registry: {e}",
                            cap.label(),
                            ex.said
                        );
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 100, "{checked}");
}

#[test]
fn slack_and_jira_tools_are_offered_live_and_their_writes_only_ask() {
    let mut b = Fake::default();
    let server = Server::new(20_000).with_remote(&mut b);
    b.calls.clear();
    let r = ask(
        &server,
        &mut b,
        &[
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            call("jira_search", json!({"jql": "sprint = 10"})),
            call(
                "jira_create_issue",
                json!({"project_key": "AD", "summary": "x", "description": null}),
            ),
        ],
    );
    let tools = r[0]["result"]["tools"].as_array().unwrap();
    let by = |n: &str| tools.iter().find(|t| t["name"] == n).cloned();
    assert!(by("slack_dm").is_none(), "Slack is off: none of its tools");
    assert_eq!(
        by("jira_search").unwrap()["annotations"]["readOnlyHint"],
        true
    );
    let create = by("jira_create_issue").unwrap();
    assert!(create["description"]
        .as_str()
        .unwrap()
        .contains("NOTHING IS SENT"));
    assert!(by("jira_delete_issue").unwrap()["description"]
        .as_str()
        .unwrap()
        .contains("can't be undone"));
    assert_eq!(
        b.calls[0],
        (
            "remote_read".into(),
            json!({"server": "jira", "tool": "jira_search", "args": {"jql": "sprint = 10"}})
        )
    );
    assert_eq!(b.calls[1].0, "remote_propose");
    // A list answer is wrapped: structuredContent must be an object.
    let listed = ask(
        &server,
        &mut b,
        &[json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "jira_search", "arguments": {"jql": "x"}}})],
    );
    assert!(listed[0]["result"]["structuredContent"].is_object());
    assert_eq!(r[2]["result"]["structuredContent"]["preview_id"], 4);
    assert!(r[2]["result"]["structuredContent"]["status"]
        .as_str()
        .unwrap()
        .contains("nothing has been sent"));
}

#[test]
fn a_dry_run_changes_nothing_of_katniss_s_own() {
    let mut b = Fake::default();
    let server = Server::new(20_000).with_remote(&mut b).dry_run();
    b.calls.clear();
    let r = ask(
        &server,
        &mut b,
        &[
            call("add_todo", json!({"text": "call Robin"})),
            call("search_memory", json!({"query": "auth"})),
            call(
                "jira_create_issue",
                json!({"project_key": "AD", "summary": "x"}),
            ),
        ],
    );
    assert_eq!(
        r[0]["result"]["structuredContent"]["would_call"],
        "add_todo"
    );
    // A stand-in id, so the next step (start_timer on it) can be walked through as well.
    assert_eq!(r[0]["result"]["structuredContent"]["id"], -1);
    let ops: Vec<&str> = b.calls.iter().map(|(o, _)| o.as_str()).collect();
    assert_eq!(
        ops,
        vec!["search", "remote_propose"],
        "add_todo never reached the daemon"
    );
}

/// She speaks as herself (D47, K1): what the model reads never names the product as a third party. The tools are the
/// person's own memory and her own abilities, so "Katniss knows", "Almanac's timers" or "Trowel's index" would be read
/// out as if she used someone else's system. People's own words in examples ("Is Katniss working?") are fine.
#[test]
fn the_model_reads_no_product_names() {
    let bad = |what: &str, text: &str| {
        for name in ["Almanac", "almanac", "Trowel", "trowel", "Katniss"] {
            assert!(!text.contains(name), "{what} names {name:?}: {text}");
        }
    };
    bad("INSTRUCTIONS", super::INSTRUCTIONS);
    for t in super::tools::all() {
        bad(t.name, t.title);
        bad(t.name, &t.description);
        bad(t.name, t.name);
    }
    bad("assistant INSTRUCTIONS", super::assistant::INSTRUCTIONS);
    for t in super::assistant::all() {
        bad(t.name, t.title);
        bad(t.name, &t.description);
    }
    // Her system prompt names one thing: her, in its first words.
    let system = katniss_llm::assistant::SYSTEM;
    assert!(system.starts_with("You are Katniss, "));
    bad("SYSTEM", &system["You are Katniss, ".len()..]);
    bad("TRY_OUT", katniss_llm::assistant::TRY_OUT);
    // The director (A22): her prompt and her tool list.
    let director = katniss_llm::director::DIRECTOR;
    assert!(director.starts_with("You are Katniss, "));
    bad("DIRECTOR", &director["You are Katniss, ".len()..]);
    bad("director TRY_OUT", katniss_llm::director::TRY_OUT);
    let empty = katniss_llm::director::prompt("", &[], true, true, true);
    bad("director prompt", &empty["You are Katniss, ".len()..]);
    for t in super::assistant::director() {
        bad(t.name, t.title);
        bad(t.name, &t.description);
    }
    bad("STYLES", katniss_llm::assistant::STYLES);
    for (situation, lines) in katniss_llm::assistant::SAMPLES {
        bad(situation, situation);
        for l in *lines {
            bad(situation, l);
        }
    }
    for seed in 0..20 {
        bad("samples", &katniss_llm::assistant::samples(seed));
    }
    for c in katniss_core::capabilities::CAPABILITIES {
        bad(&c.label(), c.what);
        bad(&c.label(), c.args);
        if let Some(u) = c.undo {
            bad(&c.label(), u);
        }
    }
}

/// What the model reads of a schema is only what helps it choose arguments; the meaning stays.
#[test]
fn published_schemas_drop_what_the_model_doesnt_need() {
    let remote = json!({"properties": {"channel": {"title": "Channel", "type": "string"},
        "cursor": {"anyOf": [{"type": "string"}, {"type": "null"}], "default": null, "title": "Cursor"},
        "limit": {"default": 100, "title": "Limit", "type": "integer"}},
        "required": ["channel"], "title": "slack_messagesArguments", "type": "object"});
    assert_eq!(
        super::published(&remote),
        json!({"properties": {"channel": {"type": "string"}, "cursor": {"type": "string"},
            "limit": {"default": 100, "type": "integer"}}, "required": ["channel"], "type": "object"})
    );
    let own = json!({"type": "object", "properties": {"when": {"type": "string", "description": "A day."}},
        "required": [], "additionalProperties": false});
    assert_eq!(
        super::published(&own),
        json!({"type": "object", "properties": {"when": {"type": "string", "description": "A day."}}})
    );
}

/// Her `tools/list` as the client checks it (2026-11-29: one `"title": null` made the client refuse the whole list, and
/// she had no tools for an hour while every test passed). Every field present is the type MCP says; nothing is null.
#[test]
fn her_tool_list_is_what_the_client_accepts() {
    for s in [
        super::Server::new(65_536),
        super::Server::new(65_536).assistant(),
    ] {
        let list = s.tool_list();
        let tools = list["tools"].as_array().expect("tools");
        assert!(tools.len() > 40);
        for t in tools {
            let o = t.as_object().expect("a tool is an object");
            for (k, v) in o {
                assert!(!v.is_null(), "{}: {k} is null", t["name"]);
            }
            assert!(t["name"].is_string() && t["description"].is_string(), "{t}");
            assert!(
                t.get("title").is_none_or(Value::is_string),
                "{}: title",
                t["name"]
            );
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
            let ann = &t["annotations"];
            assert!(
                ann.get("title").is_none_or(Value::is_string),
                "{}: annotations.title",
                t["name"]
            );
            for h in [
                "readOnlyHint",
                "destructiveHint",
                "idempotentHint",
                "openWorldHint",
            ] {
                assert!(ann[h].is_boolean(), "{}: {h}", t["name"]);
            }
        }
    }
}

/// A backend whose reads each wait until `want` reads are in the call at once (they give up after a few seconds, so a
/// serial server fails the test instead of hanging it) and which records the order things finish in.
/// How many reads have arrived and what finished, in order; and what wakes the waiters.
type Gathering = (std::sync::Mutex<(usize, Vec<String>)>, std::sync::Condvar);

#[derive(Clone)]
struct Meet {
    state: std::sync::Arc<Gathering>,
    want: usize,
}

impl Meet {
    fn new(want: usize) -> Self {
        Self {
            state: Default::default(),
            want,
        }
    }
    fn log(&self) -> Vec<String> {
        self.state.0.lock().unwrap().1.clone()
    }
}

impl Backend for Meet {
    fn call(&mut self, op: &str, _: Value) -> Result<Value, String> {
        let (lock, cv) = &*self.state;
        let mut g = lock.lock().unwrap();
        if op == "search" {
            g.0 += 1;
            cv.notify_all();
            let (g2, t) = cv
                .wait_timeout_while(g, std::time::Duration::from_secs(5), |g| g.0 < self.want)
                .unwrap();
            g = g2;
            if t.timed_out() {
                return Err("the reads did not overlap".into());
            }
            g.1.push("read done".into());
        } else {
            g.1.push(format!("{op} ran"));
        }
        Ok(json!({"ok": true}))
    }
    fn fork(&self) -> Option<Box<dyn Backend + Send>> {
        Some(Box::new(self.clone()))
    }
}

fn run_all(server: &Server, b: &mut dyn Backend, msgs: &[Value]) -> Vec<Value> {
    let input: String = msgs.iter().map(|m| format!("{m}\n")).collect();
    let mut out = Vec::new();
    serve(server, b, &mut Cursor::new(input.into_bytes()), &mut out).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn call_id(id: i64, name: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})
}

#[test]
fn reads_in_one_step_overlap_and_each_reply_carries_its_own_id() {
    let server = Server::new(20_000);
    let mut b = Meet::new(3);
    let r = run_all(
        &server,
        &mut b,
        &(1..=3)
            .map(|i| call_id(i, "search_memory", json!({"query": "x"})))
            .collect::<Vec<_>>(),
    );
    assert_eq!(r.len(), 3);
    let mut ids: Vec<i64> = r.iter().map(|v| v["id"].as_i64().unwrap()).collect();
    ids.sort();
    assert_eq!(ids, [1, 2, 3]);
    for v in &r {
        assert_eq!(v["result"]["isError"], false, "{v}");
    }
}

#[test]
fn a_change_waits_for_the_reads_before_it_and_a_read_waits_for_the_change_before_it() {
    let server = Server::new(20_000);
    let mut b = Meet::new(2);
    let r = run_all(
        &server,
        &mut b,
        &[
            call_id(1, "search_memory", json!({"query": "a"})),
            call_id(2, "search_memory", json!({"query": "b"})),
            call_id(3, "add_todo", json!({"text": "x"})),
        ],
    );
    assert_eq!(r.len(), 3);
    let log = b.log();
    assert_eq!(
        log.iter().position(|e| e.ends_with("ran")),
        Some(2),
        "both reads finished before the change ran: {log:?}"
    );
}

#[test]
fn what_is_about_the_conversation_keeps_its_place_in_the_order() {
    let server = Server::new(20_000);
    let m = |name: &str| json!({"id": 1, "method": "tools/call", "params": {"name": name}});
    assert!(server.overlaps(&m("search_memory")));
    assert!(!server.overlaps(&m("add_todo")), "a change");
    assert!(
        !server.overlaps(&json!({"method": "tools/call", "params": {"name": "search_memory"}})),
        "no id"
    );
    assert!(!server.overlaps(&json!({"id": 1, "method": "tools/list"})));
    let her = Server::new(20_000).director();
    for name in ["ask_person", "say", "answer_preview"] {
        assert!(!her.overlaps(&m(name)), "{name}");
    }
}
