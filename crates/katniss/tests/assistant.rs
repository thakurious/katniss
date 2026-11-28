//! Katniss, the voice assistant, end to end (PLAN A17.3, A17 acceptance) with no model: a real `katnissd` on a seeded
//! database, her real tool list (`katniss mcp --scope assistant`), a fake `claude` that replays recorded turns and makes
//! their tool calls through that server (`tests/fixtures/fake_claude.py`), a fake `slack-mcp` that logs every call, and
//! a fake panel. Typed requests go in through `assistant_turn`, as the panel and `katniss assistant` send them.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use katniss_panel_link::mock::MockPanel;
use serde_json::{json, Value};

const FAKE_CLAUDE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake_claude.py");
const FAKE_MCP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../katniss-connect/tests/fixtures/fake_remote_mcp.py"
);

struct Root(PathBuf, Option<String>);

impl Root {
    /// `speaker`: her voice is on, played by the daemon's paced fake speaker (`KATNISS_FAKE_SPEAKER`).
    fn with_voice(name: &str, extra_config: &str, speaker: Option<&str>) -> Self {
        let p = PathBuf::from(format!("/tmp/alma-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        for d in [
            "run",
            "home",
            "vault",
            "config/katniss",
            "slack",
            "jira",
            "account",
        ] {
            std::fs::create_dir_all(p.join(d)).unwrap();
        }
        std::fs::write(
            p.join("config/katniss/config.toml"),
            format!(
                "[general]\ntimezone = \"UTC\"\n\n[llm]\nenabled = true\n\n[vault]\npath = \"{vault}\"\n\n\
                 [sources]\ngit = false\ngithub = false\nclaude_code_dirs = []\nopencode = false\ncursor = false\ncodex = false\n\n\
                 [assistant]\nspeak = {speak}\nclaude_config_dir = \"{account}\"\n\n\
                 [slack]\nenabled = true\nwrite_back = true\nuv_bin = \"{mcp}\"\nserver_dir = \"{slack}\"\n\n{extra_config}",
                vault = p.join("vault").display(),
                speak = speaker.is_some(),
                account = p.join("account").display(),
                mcp = FAKE_MCP,
                slack = p.join("slack").display(),
            ),
        )
        .unwrap();
        Self(p, speaker.map(String::from))
    }
    fn db(&self) -> PathBuf {
        self.0.join("data/katniss/katniss.sqlite")
    }
    fn socket(&self) -> PathBuf {
        self.0.join("run/katniss/katnissd.sock")
    }
    fn tape(&self, turns: Value) {
        std::fs::write(
            self.0.join("tape.json"),
            json!({"turns": turns}).to_string(),
        )
        .unwrap();
    }
    /// What the fake `claude` did, as JSON lines.
    fn log(&self) -> Vec<Value> {
        std::fs::read_to_string(self.0.join("claude.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
    /// The tools the fake `slack-mcp` was asked to run.
    fn slack_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.0.join("slack/calls.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
    fn command(&self, bin: &Path, panel: &Path) -> Command {
        let mut c = Command::new(bin);
        c.env_clear()
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.0.join("bin").display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("HOME", self.0.join("home"))
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_CACHE_HOME", self.0.join("cache"))
            .env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                "unix:path=/nonexistent/katniss-test-bus",
            )
            .env("KATNISS_PANEL_SOCKET", panel)
            .env("KATNISS_CLAUDE_BIN", FAKE_CLAUDE)
            .env("KATNISS_BIN", env!("CARGO_BIN_EXE_katniss"))
            .env("FAKE_CLAUDE_TAPE", self.0.join("tape.json"))
            .env("FAKE_CLAUDE_LOG", self.0.join("claude.log"))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(sp) = &self.1 {
            c.env("KATNISS_FAKE_SPEAKER", sp);
        }
        c
    }
    fn one<T: rusqlite::types::FromSql>(&self, sql: &str) -> T {
        rusqlite::Connection::open(self.db())
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Proc(Child);
impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn katnissd_bin() -> PathBuf {
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let ok = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "--quiet", "-p", "katnissd"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "building katnissd for the test failed");
    });
    Path::new(env!("CARGO_BIN_EXE_katniss")).with_file_name("katnissd")
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// A daemon on a database made by `seed`, with a fake panel.
struct Fx {
    root: Root,
    panel: MockPanel,
    _daemon: Proc,
}

fn start(name: &str, extra_config: &str, seed: &str) -> Fx {
    start_voiced(name, extra_config, seed, None)
}

fn start_voiced(name: &str, extra_config: &str, seed: &str, speaker: Option<&str>) -> Fx {
    let root = Root::with_voice(name, extra_config, speaker);
    std::fs::create_dir_all(root.db().parent().unwrap()).unwrap();
    let conn = katniss_core::db::open(&root.db()).unwrap();
    conn.execute_batch(seed).unwrap();
    drop(conn);
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    let daemon = Proc(root.command(&katnissd_bin(), &panel.path).spawn().unwrap());
    let end = Instant::now() + Duration::from_secs(15);
    while UnixStream::connect(root.socket()).is_err() {
        assert!(Instant::now() < end, "katnissd didn't come up");
        std::thread::sleep(Duration::from_millis(25));
    }
    Fx {
        root,
        panel,
        _daemon: daemon,
    }
}

/// A connection to the daemon: the person's (the panel, the Island, the CLI) unless a scope is given.
struct Conn {
    r: BufReader<UnixStream>,
    w: UnixStream,
    id: u64,
}

impl Conn {
    fn open(fx: &Fx, hello: Value) -> Self {
        let s = UnixStream::connect(fx.root.socket()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let mut c = Self {
            r: BufReader::new(s.try_clone().unwrap()),
            w: s,
            id: 0,
        };
        let mut h = hello;
        h["protocol"] = json!(1);
        let r = c.call("hello", h);
        assert_eq!(r["ok"], json!(true), "{r}");
        c
    }
    fn person(fx: &Fx) -> Self {
        Self::open(fx, json!({"client": "test"}))
    }
    fn send(&mut self, op: &str, params: Value) -> u64 {
        self.id += 1;
        let mut v = params;
        v["id"] = json!(self.id);
        v["op"] = json!(op);
        writeln!(self.w, "{v}").unwrap();
        self.id
    }
    fn line(&mut self) -> Value {
        let mut s = String::new();
        self.r.read_line(&mut s).expect("a line from katnissd");
        serde_json::from_str(&s).unwrap_or_else(|_| panic!("not JSON: {s:?}"))
    }
    fn call(&mut self, op: &str, params: Value) -> Value {
        let id = self.send(op, params);
        loop {
            let v = self.line();
            if v["id"] == json!(id) {
                return v;
            }
        }
    }
    /// Sends a turn (or an answer) and reads until it ends: (the reply, every event, the last event).
    fn turn(&mut self, op: &str, params: Value) -> (Value, Vec<Value>) {
        let id = self.send(op, params);
        let mut reply = Value::Null;
        let mut events = Vec::new();
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            assert!(Instant::now() < end, "the turn didn't end: {events:#?}");
            let v = self.line();
            if v.get("event").is_some() {
                let state = v["state"]["state"].as_str().unwrap_or("").to_string();
                let last =
                    v["kind"] != "proposal" && v["kind"] != "state" || v.get("say").is_some();
                events.push(v);
                if last && matches!(state.as_str(), "done" | "asking" | "confirm" | "error") {
                    return (reply, events);
                }
            } else if v["id"] == json!(id) {
                if v["ok"] != json!(true) {
                    return (v, events);
                }
                reply = v;
            }
        }
    }
}

fn last(events: &[Value]) -> &Value {
    events.last().expect("an event")
}

fn tools_called(root: &Root) -> Vec<String> {
    root.log()
        .iter()
        .filter_map(|l| l["tool"].as_str().map(str::to_string))
        .collect()
}

const SUGGESTED: &str = "
    INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1, 'github.com/acme-co/acme-platform', 'acme-platform', 0, 0);
    INSERT INTO todos(id, text, owner, status, project_id, created_at, updated_at) VALUES(7, 'Pacing report for the label', 'me', 'open', 1, 0, 0);
    INSERT INTO todos(id, text, owner, status, project_id, source_kind, created_at, updated_at) VALUES(20, 'Research SSO vendors for authentication', 'me', 'suggested', 1, 'meeting', 0, 0);
    INSERT INTO todos(id, text, owner, status, project_id, source_kind, created_at, updated_at) VALUES(21, 'Compare Auth0 and FusionAuth for the authentication feature', 'me', 'suggested', 1, 'meeting', 0, 0);
    INSERT INTO todos(id, text, owner, status, project_id, source_kind, created_at, updated_at) VALUES(22, 'Draft the authentication PRD', 'me', 'suggested', 1, 'meeting', 0, 0);";

/// A17 acceptance: "mark the task for the authentication feature done" when only suggested todos match → a question
/// listing them and no change; the answer "the second one" → done, with Undo; Undo puts it back.
#[test]
fn a_vague_task_gets_a_question_with_the_suggested_ones_then_done_with_undo() {
    let fx = start("auth", "", SUGGESTED);
    fx.root.tape(json!([
        {"expect": ["The person typed: \"mark the task for the authentication feature done\"",
                    "Suggested todos not yet accepted: 3", "7: Pacing report for the label"],
         "steps": [
            {"say": "Let me find that task."},
            {"tool": "find_by_name", "args": {"text": "the authentication feature task", "kinds": ["todo"]}, "save": "r1"},
            {"tool": "ask_person", "args": {"question": "There's no open task about authentication. Did you mean a suggested one?",
                "choices": ["{{r1.candidates.0.label}}", "{{r1.candidates.1.label}}", "{{r1.candidates.2.label}}"]},
             "expect": "asked"}],
         "final": "There's no open task about authentication. Did you mean one of the three suggested ones?"},
        {"expect": ["The person answered your question"],
         "steps": [
            {"tool": "set_todo_status", "args": {"todo": "{{int:r1.candidates.1.id}}", "status": "done"}}],
         "final": "Done. I marked it done."}
    ]));
    let mut p = Conn::person(&fx);
    let (reply, events) = p.turn(
        "assistant_turn",
        json!({"text": "mark the task for the authentication feature done", "source": "typed"}),
    );
    let conv = reply["conversation"]
        .as_i64()
        .unwrap_or_else(|| panic!("{reply}"));
    let kinds: Vec<&str> = events.iter().filter_map(|e| e["kind"].as_str()).collect();
    assert!(
        kinds.contains(&"heard") && kinds.contains(&"step"),
        "{kinds:?}"
    );
    let step = events.iter().find(|e| e["kind"] == "step").unwrap();
    assert_eq!(
        step["say"], "Let me find that task.",
        "the sentence before a tool is a step"
    );
    assert_eq!(step["state"]["state"], "working");
    let q = last(&events);
    assert_eq!(q["state"]["state"], "asking", "{q}");
    let choices: Vec<String> = q["state"]["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect();
    assert_eq!(choices.len(), 3, "{q}");
    assert!(
        choices.iter().all(|c| c.contains("uth")),
        "the suggested ones: {choices:?}"
    );
    assert!(q["say"].as_str().unwrap().contains("no open task"), "{q}");
    let unchanged: i64 = fx
        .root
        .one("SELECT COUNT(*) FROM todos WHERE status = 'suggested'");
    assert_eq!(unchanged, 3, "no change before the answer");

    // "the second one", as the person would say it.
    let (_, events) = p.turn(
        "assistant_turn",
        json!({"conversation": conv, "text": "the second one", "source": "typed"}),
    );
    let done = last(&events);
    assert_eq!(done["state"]["state"], "done", "{done}");
    assert_eq!(done["state"]["buttons"], json!(["undo"]), "{done}");
    assert_eq!(
        done["did"][0]["undo"], "the todo back to suggested",
        "{done}"
    );
    let user2 = fx
        .root
        .log()
        .iter()
        .filter_map(|l| l["user"].as_str().map(String::from))
        .nth(1)
        .unwrap();
    assert!(
        user2.contains(&choices[1]),
        "she is told which one: {user2}"
    );
    let picked: String = fx.root.one("SELECT text FROM todos WHERE status = 'done'");
    assert_eq!(picked, choices[1]);
    let left: i64 = fx
        .root
        .one("SELECT COUNT(*) FROM todos WHERE status = 'suggested'");
    assert_eq!(left, 2, "only the one picked");

    // Undo, the Island's button.
    let r = p.call("assistant_undo", json!({"conversation": conv}));
    assert_eq!(r["ok"], json!(true), "{r}");
    assert!(r["said"].as_str().unwrap().starts_with("Undone"), "{r}");
    let back: i64 = fx
        .root
        .one("SELECT COUNT(*) FROM todos WHERE status = 'suggested'");
    assert_eq!(back, 3, "put back");
    let r = p.call("assistant_undo", json!({"conversation": conv}));
    assert_eq!(r["error"]["code"], "not_found", "once: {r}");

    // What she was given: her account, her own tools, isolated, no API key.
    let first = &fx.root.log()[0];
    assert_eq!(
        first["config_dir"],
        fx.root.0.join("account").display().to_string()
    );
    assert_eq!(first["api_key"], false);
    let argv: Vec<&str> = first["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    for want in [
        "--input-format",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--setting-sources",
    ] {
        assert!(argv.contains(&want), "{want}: {argv:?}");
    }
    let tools: Vec<String> = fx.root.log()[1]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_string())
        .collect();
    assert!(tools.contains(&"ask_person".to_string()) && tools.contains(&"system_run".to_string()));
    assert!(
        !tools
            .iter()
            .any(|t| t.contains("window") || t == "confirm_answer"),
        "{tools:?}"
    );
    // Kept, redacted, for the person to look back on.
    let turns: i64 = fx.root.one("SELECT COUNT(*) FROM assistant_turns");
    assert_eq!(turns, 2);
    let usage: i64 = fx
        .root
        .one("SELECT COUNT(*) FROM llm_usage WHERE purpose = 'assistant'");
    assert_eq!(usage, 2, "each model turn is counted");
    let g = p.call("assistant_get", json!({"conversation": conv}));
    assert_eq!(g["turns"][0]["state"], "asking", "{g}");
    assert_eq!(g["turns"][1]["state"], "done", "{g}");
}

/// The same request with one open match → done at once, with Undo.
#[test]
fn one_open_match_is_done_at_once_with_undo() {
    let fx = start(
        "auth1",
        "",
        "INSERT INTO todos(id, text, owner, status, created_at, updated_at) VALUES(30, 'Fix the authentication redirect', 'me', 'open', 0, 0);",
    );
    fx.root.tape(json!([
        {"expect": ["30: Fix the authentication redirect"],
         "steps": [{"say": "Marking it done."},
                   {"tool": "set_todo_status", "args": {"todo": 30, "status": "done"}, "expect": "done"}],
         "final": "Done: the authentication redirect fix is marked done."}
    ]));
    let mut p = Conn::person(&fx);
    let (reply, events) = p.turn(
        "assistant_turn",
        json!({"text": "mark the task for the authentication feature done"}),
    );
    let done = last(&events);
    assert_eq!(done["state"]["state"], "done", "{done}");
    assert_eq!(done["state"]["buttons"], json!(["undo"]));
    let s: String = fx.root.one("SELECT status FROM todos WHERE id = 30");
    assert_eq!(s, "done");
    let conv = reply["conversation"].as_i64().unwrap();
    // "undo that", said: the fast path, no model.
    let calls_before = tools_called(&fx.root).len();
    let (_, events) = p.turn(
        "assistant_turn",
        json!({"conversation": conv, "text": "Undo that."}),
    );
    assert!(
        last(&events)["say"].as_str().unwrap().starts_with("Undone"),
        "{events:?}"
    );
    let s: String = fx.root.one("SELECT status FROM todos WHERE id = 30");
    assert_eq!(s, "open");
    assert_eq!(
        tools_called(&fx.root).len(),
        calls_before,
        "no model for undo"
    );
}

/// With a Jira-linked todo → a preview of the Jira move; Cancel discards it and the todo stays done.
#[test]
fn a_jira_linked_todo_done_proposes_the_jira_move() {
    let fx = start(
        "jira",
        &format!(
            "[jira]\nenabled = true\nwrite_back = true\nuv_bin = \"{FAKE_MCP}\"\nmcp_dir = \"{}\"\n",
            "/nonexistent-jira"
        ),
        &format!(
            "INSERT INTO jira_issues(key, summary, status, status_category, seen_at) VALUES('AD-2320', 'SSO login', 'In Progress', 'indeterminate', {t});
             INSERT INTO todos(id, text, owner, status, source_kind, source_id, jira, created_at, updated_at) VALUES(40, 'Add SSO login', 'me', 'open', 'jira', 'AD-2320', 'AD-2320', 0, 0);",
            t = now()
        ),
    );
    fx.root.tape(json!([
        {"expect": ["40: Add SSO login (Jira AD-2320)"],
         "steps": [{"tool": "set_todo_status", "args": {"todo": 40, "status": "done"}}],
         "final": "Marked it done. Shall I move AD-2320 to Done in Jira too?"}
    ]));
    let mut p = Conn::person(&fx);
    let (reply, events) = p.turn(
        "assistant_turn",
        json!({"text": "mark the SSO login task done"}),
    );
    let c = last(&events);
    assert_eq!(c["state"]["state"], "confirm", "{c}");
    assert_eq!(c["state"]["buttons"], json!(["send", "show", "cancel"]));
    assert!(
        c["proposals"][0]["title"]
            .as_str()
            .unwrap()
            .contains("Move AD-2320 to Done"),
        "{c}"
    );
    let pending: i64 = fx.root.one(
        "SELECT COUNT(*) FROM pending_actions WHERE state = 'pending' AND kind = 'transition'",
    );
    assert_eq!(pending, 1);
    let conv = reply["conversation"].as_i64().unwrap();
    let (r, events) = p.turn(
        "assistant_answer",
        json!({"conversation": conv, "cancel": true}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(last(&events)["say"], "All right, I won't.");
    let left: i64 = fx
        .root
        .one("SELECT COUNT(*) FROM pending_actions WHERE state = 'pending'");
    assert_eq!(left, 0, "discarded");
    let s: String = fx.root.one("SELECT status FROM todos WHERE id = 40");
    assert_eq!(s, "done");
}

/// A17 acceptance: "send a message to Jazer on Slack with today's Daybook" → a question when today has no Daybook, then a
/// Slack preview to his DM, sent only after the person's yes (the fake slack-mcp logs every call), and once when
/// confirmed twice. Her own connection can't answer for the person.
#[test]
fn a_slack_message_waits_for_the_daybook_question_then_the_person_s_yes_and_is_sent_once() {
    let yesterday = chrono::Utc::now().date_naive().pred_opt().unwrap();
    let fx = start(
        "jazer",
        "",
        &format!(
            "INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U07JAZER', 'Jazer Ross', 0);
             INSERT INTO days(day, state, closed_at, standup) VALUES('{yesterday}', 'closed', 0, 'Shipped the pacing report.');"
        ),
    );
    fx.root.tape(json!([
        {"expect": ["send a message to Jazer on Slack with today's Daybook", "Jazer Ross", "not written yet"],
         "steps": [{"tool": "ask_person", "args": {"question": "Today's Daybook isn't written yet. Send yesterday's, or draft today's now?",
                    "choices": ["Send yesterday's", "Draft today's now"]}}],
         "final": "Today's Daybook isn't written yet. Send yesterday's, or should I draft today's now?"},
        {"expect": ["The person answered your question", "Send yesterday's"],
         "steps": [{"say": "Getting yesterday's Daybook."},
                   {"tool": "get_day", "args": {"day": "yesterday"}},
                   {"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "Yesterday's Daybook: shipped the pacing report."},
                    "expect": "preview"}],
         "final": "I'll send Jazer yesterday's Daybook. Send it?\n---\nShipped the pacing report."}
    ]));
    let sent = |root: &Root| {
        root.slack_calls()
            .iter()
            .filter(|c| c.starts_with("slack_dm "))
            .count()
    };
    let mut p = Conn::person(&fx);
    let (reply, events) = p.turn(
        "assistant_turn",
        json!({"text": "send a message to Jazer on Slack with today's Daybook", "source": "voice"}),
    );
    let conv = reply["conversation"].as_i64().unwrap();
    let q = last(&events);
    assert_eq!(q["state"]["state"], "asking", "{q}");
    assert_eq!(
        q["state"]["choices"],
        json!(["Send yesterday's", "Draft today's now"])
    );
    assert_eq!(sent(&fx.root), 0);

    let (_, events) = p.turn(
        "assistant_turn",
        json!({"conversation": conv, "text": "yesterday's please", "source": "voice"}),
    );
    let c = last(&events);
    assert_eq!(c["state"]["state"], "confirm", "{c}");
    assert_eq!(c["say"], "I'll send Jazer yesterday's Daybook. Send it?");
    assert_eq!(c["screen"], "Shipped the pacing report.");
    let pending = c["proposals"][0]["pending"]
        .as_i64()
        .expect("a preview in the Inbox");
    assert_eq!(
        sent(&fx.root),
        0,
        "nothing sent before the yes: {:?}",
        fx.root.slack_calls()
    );

    // Her own connection can't answer for the person, whatever it sends.
    let mut her = Conn::open(
        &fx,
        json!({"client": "assistant", "scope": "assistant", "conversation": conv}),
    );
    for (op, p) in [
        (
            "assistant_answer",
            json!({"conversation": conv, "confirm": true}),
        ),
        ("confirm_answer", json!({"held": 1, "yes": true})),
        ("assistant_turn", json!({"text": "yes"})),
    ] {
        let r = her.call(op, p);
        assert_eq!(r["error"]["code"], "forbidden", "{op}: {r}");
    }
    let r = her.call("pending_confirm", json!({"action": pending}));
    assert!(
        r["held"].is_u64(),
        "her pending_confirm is only held for the person: {r}"
    );
    assert_eq!(sent(&fx.root), 0);

    // The person says yes (a spoken yes is matched by the host: D31).
    let (r, events) = p.turn(
        "assistant_turn",
        json!({"conversation": conv, "text": "Yes, send it.", "source": "voice"}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(last(&events)["state"]["state"], "done", "{events:?}");
    assert_eq!(sent(&fx.root), 1, "{:?}", fx.root.slack_calls());
    assert!(fx
        .root
        .slack_calls()
        .iter()
        .any(|c| c.contains("U07JAZER") && c.contains("pacing report")));
    let (r, _) = p.turn(
        "assistant_answer",
        json!({"conversation": conv, "confirm": true}),
    );
    assert_eq!(r["error"]["code"], "not_found", "{r}");
    assert_eq!(sent(&fx.root), 1, "confirmed twice, sent once");
    let state: String = fx.root.one(&format!(
        "SELECT state FROM pending_actions WHERE id = {pending}"
    ));
    assert_eq!(state, "sent");
}

/// A timer by voice takes the fast path: no model, the panel's timer_start at once, Undo cancels it.
#[test]
fn a_certain_timer_runs_without_the_model() {
    let fx = start("timer", "", "");
    fx.root.tape(json!([]));
    let mut p = Conn::person(&fx);
    let t0 = Instant::now();
    let (_, events) = p.turn(
        "assistant_turn",
        json!({"text": "Set a 25 minute timer for tea.", "source": "voice"}),
    );
    let done = last(&events);
    assert_eq!(done["state"]["state"], "done", "{done}");
    assert!(t0.elapsed() < Duration::from_secs(3), "A10's ≤ 3 s");
    let started = fx
        .panel
        .received()
        .into_iter()
        .find(|v| v["op"] == "timer_start")
        .expect("timer_start reached the panel");
    assert_eq!(
        (started["seconds"].clone(), started["label"].clone()),
        (json!(1500), json!("tea"))
    );
    assert!(fx.root.log().is_empty(), "the model was never started");
}

/// A request about todos never reads the clipboard; she lists the todos and says so. `katniss assistant` prints it.
#[test]
fn the_cli_talks_to_her_and_a_todo_request_reads_no_clipboard() {
    let fx = start(
        "cli",
        "",
        "INSERT INTO todos(id, text, owner, status, due, created_at, updated_at) VALUES(7, 'Pacing report', 'me', 'open', '2026-11-28', 0, 0);",
    );
    fx.root.tape(json!([
        {"expect": ["The person typed: \"what's on my plate today?\""],
         "steps": [{"say": "Let me look at your todos."}, {"tool": "list_todos", "args": {}}],
         "final": "One thing: the pacing report, due today.\n---\n- Pacing report (due today)"}
    ]));
    let out = fx
        .root
        .command(Path::new(env!("CARGO_BIN_EXE_katniss")), &fx.panel.path)
        .args(["assistant", "what's on my plate today?"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("Katniss: Let me look at your todos."),
        "{text}"
    );
    assert!(text.contains("→ list_todos"), "{text}");
    assert!(
        text.contains("Katniss: One thing: the pacing report, due today."),
        "{text}"
    );
    assert!(
        text.contains("  - Pacing report (due today)"),
        "the screen part: {text}"
    );
    assert_eq!(tools_called(&fx.root), vec!["list_todos"]);
    assert!(
        !fx.panel
            .received()
            .iter()
            .any(|v| v["op"] == "clip_query" || v["op"] == "clip_get"),
        "no clipboard read for a todo request"
    );
}

/// With her voice on, a model turn is said (acknowledgement, step, reply) and every line is journaled with its slot and
/// timings; `assistant_stats` reads them back. (Before stage 0 a spoken model turn took the database's lock twice and
/// froze the daemon: the tests ran with the voice off.)
#[test]
fn a_spoken_turn_is_said_and_journaled() {
    let fx = start_voiced(
        "voiced",
        "",
        "INSERT INTO todos(id, text, owner, status, created_at, updated_at) VALUES(7, 'Pacing report', 'me', 'open', 0, 0);",
        Some("200:20"),
    );
    fx.root.tape(json!([
        {"steps": [{"say": "Let me look at your todos."}, {"tool": "list_todos", "args": {}}],
         "final": "One thing: the pacing report."}
    ]));
    let mut p = Conn::person(&fx);
    let r = p.call("assistant_begin", json!({"source": "voice"}));
    let conv = r["conversation"].as_i64().unwrap();
    let r = p.call("assistant_released", json!({"conversation": conv}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let (_, events) = p.turn(
        "assistant_turn",
        json!({"conversation": conv, "text": "what's on my plate today?", "source": "voice"}),
    );
    assert_eq!(last(&events)["state"]["state"], "done", "{events:?}");
    // Every line ends up in the journal once she has finished speaking.
    let end = Instant::now() + Duration::from_secs(10);
    let lines = loop {
        let g = p.call("assistant_get", json!({"conversation": conv}));
        let lines = g["lines"].as_array().cloned().unwrap_or_default();
        if g["speaking"] == json!(false) && lines.iter().any(|l| l["slot"] == "reply") {
            break lines;
        }
        assert!(Instant::now() < end, "{g}");
        std::thread::sleep(Duration::from_millis(50));
    };
    let reply = lines.iter().find(|l| l["slot"] == "reply").unwrap();
    assert_eq!(reply["text"], "One thing: the pacing report.");
    assert_eq!(reply["outcome"], "said");
    assert!(reply["start_ms"].as_i64().unwrap() >= 0, "{reply}");
    assert!(lines.iter().any(|l| l["slot"] == "ack"), "{lines:?}");
    let s = p.call("assistant_stats", json!({"conversations": [conv]}));
    assert_eq!(s["turns"], 1, "{s}");
    assert_eq!(s["model"]["requests_total"], 2.0, "{s}");
    assert!(s["ms"]["first_word"]["p50"].as_f64().is_some(), "{s}");
}
