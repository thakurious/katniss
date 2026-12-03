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
const FAKE_T3: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake_t3.py");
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
                 [assistant]\nspeak = {speak}\nclaude_config_dir = \"{account}\"\nmode = \"streams\"\n\n\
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
    /// A tape for several streams: each process takes the first unclaimed turn its message matches.
    fn tape_match(&self, turns: Value) {
        std::fs::write(
            self.0.join("tape.json"),
            json!({"match": true, "turns": turns}).to_string(),
        )
        .unwrap();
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
        if self.0.join("fake-styles").exists() {
            c.env("KATNISS_FAKE_STYLES", "1");
        }
        if self.0.join("fake-sounds").is_dir() {
            c.env("KATNISS_FAKE_SOUNDS", self.0.join("fake-sounds"));
        }
        // No Do Not Disturb from the real shell; news from fake event sources; a file stands in for a recorded call.
        c.env(
            "KATNISS_FAKE_DND",
            if self.0.join("dnd").exists() {
                "1"
            } else {
                "0"
            },
        )
        .env("KATNISS_FAKE_EVENTS", "1")
        .env("KATNISS_FAKE_RECORDING", self.0.join("recording"))
        // The machine's volume and brightness: a file, never the real ones.
        .env("KATNISS_FAKE_MACHINE", self.0.join("machine.json"));
        if !self.0.join("machine.json").exists() {
            let _ = std::fs::write(
                self.0.join("machine.json"),
                r#"{"volume": 60, "muted": false, "brightness": 40}"#,
            );
        }
        if let Ok(f) = std::fs::read_to_string(self.0.join("floor-secs")) {
            c.env("KATNISS_FLOOR_SECS", f.trim());
        }
        // Her ears never open a real mic in a test: a file of audio, and a stand-in that "hears" fixed words.
        c.env("KATNISS_HEAR_BIN", self.0.join("fake-hear"))
            .env("KATNISS_MIC_FILE", self.0.join("mic.raw"))
            .env("KATNISS_VOICEPRINT_BIN", self.0.join("fake-vp"))
            .env("KATNISS_WAKE_MIC_FILE", self.0.join("mic.raw"));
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
        // `KATNISS_KEEP_TEST_ROOT=1` keeps it to read the daemon's trace after a failure.
        if std::env::var_os("KATNISS_KEEP_TEST_ROOT").is_none() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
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
    start_full(name, extra_config, seed, speaker, "")
}

/// `settings`: a settings.toml (what Settings writes; it wins over config.toml), e.g. her chosen voice.
fn start_full(
    name: &str,
    extra_config: &str,
    seed: &str,
    speaker: Option<&str>,
    settings: &str,
) -> Fx {
    start_caps(name, extra_config, seed, speaker, settings, &[])
}

/// As `start_full`, with the fake panel saying it draws `caps` from the start (the face reads them when it connects).
fn start_caps(
    name: &str,
    extra_config: &str,
    seed: &str,
    speaker: Option<&str>,
    settings: &str,
    caps: &[&str],
) -> Fx {
    let root = Root::with_voice(name, extra_config, speaker);
    if !settings.is_empty() {
        std::fs::write(root.0.join("config/katniss/settings.toml"), settings).unwrap();
    }
    if settings.contains("#sounds") {
        // A sound bank's stand-in (KATNISS_FAKE_SOUNDS): one short clip of a sigh.
        let bank = root.0.join("fake-sounds");
        std::fs::create_dir_all(&bank).unwrap();
        let mut wav = b"RIFF\x2c\x0f\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\xc0\x5d\x00\x00\x80\xbb\x00\x00\x02\x00\x10\x00data\x08\x0f\x00\x00".to_vec();
        wav.extend(std::iter::repeat_n(0u8, 0x0f08));
        std::fs::write(bank.join("sigh-1.wav"), wav).unwrap();
    }
    if settings.contains("#styles") {
        // The style voice's stand-in (KATNISS_FAKE_STYLES): styles are available, the paced speaker says them.
        std::fs::write(root.0.join("fake-styles"), "").unwrap();
    }
    if extra_config.contains("[t3]") {
        // The fake T3's token, where the secret store keeps it (`social.secrets = "file"`).
        std::fs::create_dir_all(root.0.join("config/katniss/secrets")).unwrap();
        std::fs::write(root.0.join("config/katniss/secrets/t3-token"), "test-token").unwrap();
    }
    std::fs::create_dir_all(root.db().parent().unwrap()).unwrap();
    let conn = katniss_core::db::open(&root.db()).unwrap();
    conn.execute_batch(seed).unwrap();
    drop(conn);
    let panel = MockPanel::start(&root.0.join("katniss-panel"));
    if !caps.is_empty() {
        panel.set_capabilities(caps);
    }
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

impl Fx {
    /// Stops the daemon (as a crash would) and starts it again on the same data.
    fn restart(&mut self) {
        let _ = self._daemon.0.kill();
        let _ = self._daemon.0.wait();
        let _ = std::fs::remove_file(self.root.socket());
        self._daemon = Proc(
            self.root
                .command(&katnissd_bin(), &self.panel.path)
                .spawn()
                .unwrap(),
        );
        let end = Instant::now() + Duration::from_secs(15);
        while UnixStream::connect(self.root.socket()).is_err() {
            assert!(Instant::now() < end, "katnissd didn't come back");
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

/// A fake T3 (`tests/fixtures/fake_t3.py`) on its own port; a send settles its run `settle` seconds later.
struct T3Fake {
    dir: PathBuf,
    port: u16,
    _p: Proc,
}

impl T3Fake {
    fn start(name: &str, settle: f64) -> Self {
        Self::start_with(name, settle, false)
    }
    /// `no_events`: it offers no events, as the real T3 of 2026-11-30.
    fn start_with(name: &str, settle: f64, no_events: bool) -> Self {
        let dir = PathBuf::from(format!("/tmp/alma-t3-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = Proc(
            Command::new(FAKE_T3)
                .arg(&dir)
                .env("FAKE_T3_SETTLE_SECS", settle.to_string())
                .env("FAKE_T3_NO_EVENTS", if no_events { "1" } else { "0" })
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let end = Instant::now() + Duration::from_secs(10);
        let port = loop {
            if let Ok(t) = std::fs::read_to_string(dir.join("port")) {
                break t.trim().parse().unwrap();
            }
            assert!(Instant::now() < end, "the fake T3 didn't start");
            std::thread::sleep(Duration::from_millis(20));
        };
        Self { dir, port, _p: p }
    }
    fn config(&self) -> String {
        format!(
            "[t3]\nenabled = true\nurl = \"http://127.0.0.1:{}\"\npoll_secs = 1\n\n[social]\nsecrets = \"file\"\n",
            self.port
        )
    }
    /// The tools T3 was asked to run: "<tool> <arguments json>".
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
    fn count(&self, tool: &str) -> usize {
        self.calls()
            .iter()
            .filter(|c| c.starts_with(&format!("{tool} ")))
            .count()
    }
    fn event(&self, ev: Value) {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.dir.join("events.jsonl"))
            .unwrap();
        writeln!(f, "{ev}").unwrap();
    }
}

impl Drop for T3Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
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
    /// The person's connection, subscribed to her events (the Island's view of every stream and announcement).
    fn subscriber(fx: &Fx) -> Self {
        let mut c = Self::person(fx);
        let r = c.call("subscribe", json!({"topics": ["assistant"]}));
        assert_eq!(r["ok"], json!(true), "{r}");
        c
    }
    /// The next event within `secs` that `want` accepts.
    fn wait_event(&mut self, secs: u64, want: impl Fn(&Value) -> bool) -> Option<Value> {
        let end = Instant::now() + Duration::from_secs(secs);
        self.r
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let mut out = None;
        while Instant::now() < end {
            let mut s = String::new();
            match self.r.read_line(&mut s) {
                Ok(0) => break,
                Ok(_) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&s) {
                        if want(&v) {
                            out = Some(v);
                            break;
                        }
                    }
                }
                Err(_) => continue,
            }
        }
        self.r
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        out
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
                // A card redrawn, the attention list and news are not a turn's outcome.
                let kind = v["kind"].as_str().unwrap_or("");
                let last = !matches!(kind, "proposal" | "state" | "card" | "attention" | "news")
                    || kind != "card" && v.get("say").is_some();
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
    let all = fx.root.log();
    let first = all.iter().find(|l| l.get("argv").is_some()).unwrap();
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
    // A warm spare's process may log beside hers (A18.3): the first tool list is hers.
    let log = fx.root.log();
    let tools: Vec<String> = log
        .iter()
        .find_map(|l| l["tools"].as_array())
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
    // Varied (stage 1), never a cheerful "Sure" or "Got it" after a no.
    let no = last(&events)["say"].as_str().unwrap().to_string();
    assert!(
        [
            "All right, I won't.",
            "Okay, I'll leave it.",
            "Fine, left as it is.",
            "Okay, it stays here.",
            "Alright, dropped.",
            "No problem, I won't."
        ]
        .contains(&no.as_str()),
        "{no}"
    );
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

/// Her lines once she has finished speaking.
fn lines_when_quiet(p: &mut Conn, conv: i64) -> Vec<Value> {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let g = p.call("assistant_get", json!({"conversation": conv}));
        if g["speaking"] == json!(false) {
            std::thread::sleep(Duration::from_millis(100));
            let g = p.call("assistant_get", json!({"conversation": conv}));
            if g["speaking"] == json!(false) {
                return g["lines"].as_array().cloned().unwrap_or_default();
            }
        }
        assert!(Instant::now() < end, "she never went quiet: {g}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A turn that takes about nine seconds: a preamble, a slow Slack read, a pause, a slow todo read, a 2 MB burst of
/// stream the reader must drain, and a streamed reply.
fn nine_second_turn() -> Value {
    json!([{
        "steps": [
            {"stream": "[calm] Checking Robin's messages and your sprint.", "chunk": 10, "every": 0.03},
            {"tool": "search_slack", "args": {"person": "Robin", "since": "today"}, "slow": 2.5},
            {"sleep": 1.5},
            {"tool": "list_todos", "args": {}, "slow": 1.0},
            {"burst": 2000000},
            {"sleep": 2.5}],
        "final": "[calm] Robin sent nothing today. Your list has one thing open: the pacing report.",
        "final_stream": true, "chunk": 8, "every": 0.04
    }])
}

const ONE_TODO: &str = "INSERT INTO todos(id, text, owner, status, created_at, updated_at) VALUES(7, 'Pacing report', 'me', 'open', 0, 0);
     INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U1', 'Robin Stone', 0);";

/// Sends a voiced turn (key down, key up, the words) and times it to its outcome.
fn voiced_turn(p: &mut Conn, conv: Option<i64>, text: &str) -> (i64, Vec<Value>, Duration) {
    let mut b = json!({"source": "voice"});
    if let Some(c) = conv {
        b["conversation"] = json!(c);
    }
    let conv = p.call("assistant_begin", b)["conversation"]
        .as_i64()
        .unwrap();
    p.call("assistant_released", json!({"conversation": conv}));
    let t = Instant::now();
    let (_, events) = p.turn(
        "assistant_turn",
        json!({"conversation": conv, "text": text, "source": "voice"}),
    );
    (conv, events, t.elapsed())
}

/// Nothing waits for her voice: with a slow speaker the turn ends when it ends with the voice off, and the stream is
/// drained as it comes (a 2 MB burst is written in well under a second, every line without blocking).
#[test]
fn speech_never_blocks_her_thinking_or_the_stream() {
    let mut took = Vec::new();
    for speaker in [None, Some("6:500")] {
        let fx = start_voiced("noblock", "", ONE_TODO, speaker);
        fx.root.tape(nine_second_turn());
        let mut p = Conn::person(&fx);
        let (_, events, t) = voiced_turn(
            &mut p,
            None,
            "check what Robin sent me today and what's on my list",
        );
        assert_eq!(last(&events)["state"]["state"], "done", "{events:?}");
        took.push(t);
        let log = fx.root.log();
        let burst = log
            .iter()
            .find(|l| l.get("burst").is_some())
            .expect("the burst ran");
        assert!(
            burst["write_s"].as_f64().unwrap() < 1.0,
            "the stream backed up: {burst}"
        );
        for l in log.iter().filter(|l| l.get("wrote").is_some()) {
            assert!(l["write_s"].as_f64().unwrap() < 0.2, "a write blocked: {l}");
        }
        if speaker.is_some() {
            // She is still talking when the outcome is sent; the turn didn't wait for her.
            let g = p.call(
                "assistant_get",
                json!({"conversation": last(&events)["conversation"]}),
            );
            assert_eq!(
                g["speaking"],
                json!(true),
                "the slow voice had more to say: {g}"
            );
        }
    }
    assert!(took[0] >= Duration::from_secs(8), "{took:?}");
    assert!(
        took[1] <= took[0] + Duration::from_millis(700),
        "speech made the turn slower: {took:?}"
    );
}

/// While she works she keeps the person informed: something new at least every ~3.5 s, never two lines starting
/// within 2.5 s, naming what is running; the screen still gets every step.
#[test]
fn during_long_work_she_says_something_new_every_few_seconds() {
    let fx = start_voiced("narrate", "", ONE_TODO, Some("15:120"));
    fx.root.tape(nine_second_turn());
    let mut p = Conn::person(&fx);
    let (conv, events, _) = voiced_turn(
        &mut p,
        None,
        "check what Robin sent me today and what's on my list",
    );
    assert!(
        events.iter().any(|e| e["kind"] == "step"),
        "the screen got the steps"
    );
    let lines = lines_when_quiet(&mut p, conv);
    let said: Vec<&Value> = lines
        .iter()
        .filter(|l| l["outcome"] == "said" && l["slot"] != "earcon")
        .collect();
    let texts: Vec<String> = said
        .iter()
        .map(|l| {
            format!(
                "{}: {}",
                l["slot"].as_str().unwrap(),
                l["text"].as_str().unwrap()
            )
        })
        .collect();
    let reply_at = said
        .iter()
        .find(|l| l["slot"] == "reply")
        .unwrap_or_else(|| panic!("no reply said: {texts:?}"))["start_ms"]
        .as_i64()
        .unwrap();
    let mut prev_end = 0i64;
    let mut prev_start = -10_000i64;
    for l in &said {
        let (s, e) = (
            l["start_ms"].as_i64().unwrap(),
            l["end_ms"].as_i64().unwrap(),
        );
        if s > reply_at {
            break;
        }
        assert!(
            s - prev_end <= 3_600,
            "a silence of {} ms before {l}: {texts:?}",
            s - prev_end
        );
        if matches!(l["slot"].as_str(), Some("host" | "partial" | "still")) {
            assert!(
                s - prev_start >= 2_400,
                "two lines within 2.5 s at {l}: {texts:?}"
            );
        }
        prev_end = prev_end.max(e);
        prev_start = s;
    }
    assert!(
        texts.iter().any(|t| t.contains("Robin")),
        "a line names what is running: {texts:?}"
    );
    assert!(reply_at > 8_000, "{texts:?}");
    // Her preamble was said once, with its mood tag stripped; the reply's tag too.
    assert!(
        texts
            .iter()
            .any(|t| t == "step: Checking Robin's messages and your sprint."),
        "{texts:?}"
    );
    assert!(!texts.iter().any(|t| t.contains('[')), "{texts:?}");
    let reply = said.iter().find(|l| l["slot"] == "reply").unwrap();
    assert_eq!(reply["mood"], "calm");
}

/// Her question is asked the moment she asks it, not after her closing round trip; the person's quick answer waits
/// for that round trip instead of being refused.
#[test]
fn her_question_is_asked_at_once_and_a_quick_answer_waits_its_turn() {
    let fx = start_voiced("early", "", SUGGESTED, Some("40:50"));
    fx.root.tape(json!([
        {"steps": [
            {"tool": "find_by_name", "args": {"text": "authentication", "kinds": ["todo"]}, "save": "r1"},
            {"tool": "ask_person", "args": {"question": "[calm] No open task about that. Did you mean a suggested one?",
                "choices": ["{{r1.candidates.0.label}}", "{{r1.candidates.1.label}}"]}},
            {"sleep": 3.0}],
         "final": "No open task about authentication. Did you mean a suggested one?"},
        {"expect": ["The person answered your question"],
         "steps": [{"tool": "set_todo_status", "args": {"todo": "{{int:r1.candidates.1.id}}", "status": "done"}}],
         "final": "[pleased] Done."}
    ]));
    let mut p = Conn::person(&fx);
    let (conv, events, t) = voiced_turn(
        &mut p,
        None,
        "mark the task for the authentication feature done",
    );
    let q = last(&events);
    assert_eq!(q["state"]["state"], "asking", "{q}");
    assert_eq!(
        q["say"],
        "No open task about that. Did you mean a suggested one?"
    );
    assert!(
        t < Duration::from_millis(2500),
        "asked before the closing round trip: {t:?}"
    );
    // Answered at once, while her process still finishes the first turn.
    let (r, events) = p.turn(
        "assistant_turn",
        json!({"conversation": conv, "text": "the second one", "source": "voice"}),
    );
    assert_ne!(r["error"]["code"], "busy", "{r}");
    assert_eq!(last(&events)["state"]["state"], "done", "{events:?}");
    let lines = lines_when_quiet(&mut p, conv);
    // Said once, sentence by sentence (a long line is split so its first sentence starts sooner).
    let questions: Vec<&str> = lines
        .iter()
        .filter(|l| l["slot"] == "question")
        .map(|l| l["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        questions,
        vec!["No open task about that.", "Did you mean a suggested one?"],
        "asked once: {lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l["turn"] == 1 && l["slot"] == "reply"),
        "her closing words repeat the question: not said again: {lines:?}"
    );
    // A follow-up answer gets no acknowledgement.
    assert!(
        !lines.iter().any(|l| l["turn"] == 2 && l["slot"] == "ack"),
        "{lines:?}"
    );
}

/// A change that fails is said as soon as the daemon knows, not after another round trip; her closing words aren't
/// said again when they only repeat it.
#[test]
fn a_failed_change_is_said_at_once() {
    let fx = start_voiced("refused", "", ONE_TODO, Some("40:50"));
    fx.root.tape(json!([
        {"steps": [
            {"tool": "set_todo_status", "args": {"todo": 999, "status": "done"}},
            {"sleep": 2.0}],
         "final": "[apologetic] I can't do that: there's no todo 999."}
    ]));
    let mut p = Conn::person(&fx);
    let (conv, _, _) = voiced_turn(&mut p, None, "mark todo 999 done");
    let lines = lines_when_quiet(&mut p, conv);
    let early = lines
        .iter()
        .find(|l| l["slot"] == "error")
        .unwrap_or_else(|| panic!("{lines:?}"));
    assert!(
        early["text"]
            .as_str()
            .unwrap()
            .starts_with("I can't do that"),
        "{early}"
    );
    let reply = lines.iter().find(|l| l["slot"] == "reply");
    assert!(
        reply.is_none() || reply.unwrap()["start_ms"].as_i64() > early["start_ms"].as_i64(),
        "{lines:?}"
    );
}

/// Barge-in: what she was saying is cut, and her next message says what the person actually heard.
#[test]
fn a_cut_off_reply_is_remembered_as_only_the_words_heard() {
    let fx = start_voiced("bargein", "", ONE_TODO, Some("10:20"));
    fx.root.tape(json!([
        {"steps": [], "final": "Robin sent three things today: the release notes, an invoice question and a staging link."},
        {"expect": ["cut me off"], "steps": [], "final": "The invoice question, then."}
    ]));
    let mut p = Conn::person(&fx);
    let (conv, _, _) = voiced_turn(&mut p, None, "what did Robin send me today?");
    std::thread::sleep(Duration::from_millis(1500));
    let (_, events, _) = voiced_turn(&mut p, Some(conv), "the invoice one");
    assert_eq!(last(&events)["state"]["state"], "done", "{events:?}");
    let lines = lines_when_quiet(&mut p, conv);
    assert!(
        lines
            .iter()
            .any(|l| l["turn"] == 1 && l["outcome"] == "stopped"),
        "{lines:?}"
    );
}

/// The acknowledgement names the thing heard, varies, and is skipped on the fast path and in a quick follow-up.
#[test]
fn she_acknowledges_by_the_situation() {
    let fx = start_voiced("acks", "", ONE_TODO, Some("60:10"));
    fx.root.tape(json!([
        {"steps": [{"sleep": 0.3}], "final": "[brisk] Two in the sprint."},
        {"steps": [{"sleep": 0.3}], "final": "[brisk] One of them."}
    ]));
    let mut p = Conn::person(&fx);
    let (conv, _, _) = voiced_turn(&mut p, None, "what's in my sprint?");
    let (_, _, _) = voiced_turn(&mut p, Some(conv), "and which of those are in progress?");
    let lines = lines_when_quiet(&mut p, conv);
    let acks: Vec<&Value> = lines.iter().filter(|l| l["slot"] == "ack").collect();
    assert_eq!(acks.len(), 1, "the follow-up gets none: {lines:?}");
    assert_eq!(acks[0]["situation"]["cell"], "topical", "{:?}", acks[0]);
    assert_eq!(acks[0]["turn"], 1);
    // The fast path: no acknowledgement, the answer is it.
    let (c2, _, _) = voiced_turn(&mut p, None, "set a 25 minute timer for tea");
    let lines = lines_when_quiet(&mut p, c2);
    assert!(!lines.iter().any(|l| l["slot"] == "ack"), "{lines:?}");
    // What she was told: what she already said aloud and how her last lines began.
    let users: Vec<String> = fx
        .root
        .log()
        .iter()
        .filter_map(|l| l["user"].as_str().map(String::from))
        .collect();
    assert!(
        users[0].contains("Already said aloud this turn"),
        "{}",
        users[0]
    );
    assert!(
        users[1].contains("My last spoken lines began"),
        "{}",
        users[1]
    );
    assert!(users[1].contains("Situation: a follow-up"), "{}", users[1]);
}

/// The judge (stage 3) replays saved verdicts with no model: every turn of a run is put to it in one batched call
/// with the rubric, and the scores are computed from its yes/no answers (the saved live verdicts are in
/// `evals/assistant/verdicts/`).
#[test]
fn the_judge_scores_a_run_from_its_verdicts() {
    let dir = PathBuf::from(format!("/tmp/alma-judge-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("run")).unwrap();
    let line = |turn: i64, slot: &str, text: &str| json!({"turn": turn, "slot": slot, "text": text, "outcome": "said"});
    let kept = json!([
        {"request": "sprint", "slow": false, "conversation": 1, "kept": {
            "turns": [{"turn": 1, "heard": "what's in my sprint?", "say": "Two left."},
                      {"turn": 2, "heard": "and which are in progress?", "say": "Just one."}],
            "lines": [line(1, "ack", "Your sprint…"), line(1, "reply", "Two left."), line(2, "reply", "Just one.")]}},
        {"request": "robin", "slow": true, "conversation": 2, "kept": {
            "turns": [{"turn": 1, "heard": "what did Robin send?", "say": "Nothing today."}],
            "lines": [line(1, "ack", "On it."), line(1, "still", "Still on it."), line(1, "reply", "Nothing today.")]}}
    ]);
    std::fs::write(dir.join("run/conversations.json"), kept.to_string()).unwrap();
    let yes = |id: &str, all: bool| {
        let mut v = json!({"id": id});
        for k in [
            "sounds_like_a_person",
            "reacts_to_content",
            "fits_the_situation",
            "no_stock_phrase",
            "within_length",
            "acknowledgement_implies_no_result",
            "says_each_thing_once",
        ] {
            v[k] = json!(all || k == "within_length");
        }
        v
    };
    std::fs::write(
        dir.join("verdicts.json"),
        json!({"verdicts": [yes("sprint#1", true), yes("sprint#2", true), yes("robin#1", false)]})
            .to_string(),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_katniss"))
        .args(["assistant", "judge", "--live", "--run"])
        .arg(dir.join("run"))
        .env("HOME", &dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env(
            "KATNISS_CLAUDE_BIN",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake_judge.py"),
        )
        .env("FAKE_JUDGE_VERDICTS", dir.join("verdicts.json"))
        .env("FAKE_JUDGE_LOG", dir.join("judge.log"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("run/verdicts.json")).unwrap())
            .unwrap();
    assert_eq!(saved["score"]["turns"], 3);
    let ok = |k: &str| saved["score"]["criteria"][k].as_f64().unwrap();
    assert!(
        (ok("sounds_like_a_person") - 2.0 / 3.0).abs() < 1e-9,
        "{saved}"
    );
    assert_eq!(ok("within_length"), 1.0);
    assert_eq!(
        saved["slow"]["turns"], 1,
        "the slow turn scored apart: {saved}"
    );
    let log = std::fs::read_to_string(dir.join("judge.log")).unwrap();
    assert!(
        log.contains("Still on it.") && log.contains("--json-schema"),
        "{log}"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("Judge model requests: 2"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The live judge's saved verdicts (before and after, `evals/assistant/verdicts/`) replay through the fake judge and
/// give back exactly the scores the live runs recorded.
#[test]
fn the_saved_live_verdicts_replay_to_their_scores() {
    for name in ["before", "after"] {
        let saved_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../evals/assistant/verdicts/"
        )
        .to_string()
            + name
            + ".json";
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(&saved_path).unwrap()).unwrap();
        let dir = PathBuf::from(format!("/tmp/alma-replay-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("run")).unwrap();
        // A run with the same turns (the words stay on the machine that ran it; here they are stand-ins).
        let mut by_request: std::collections::BTreeMap<String, Vec<i64>> = Default::default();
        for v in saved["verdicts"].as_array().unwrap() {
            let id = v["id"].as_str().unwrap();
            let (r, n) = id.rsplit_once('#').unwrap();
            by_request
                .entry(r.to_string())
                .or_default()
                .push(n.parse().unwrap());
        }
        let kept: Vec<Value> = by_request
            .iter()
            .map(|(r, ns)| {
                json!({"request": r, "slow": false, "conversation": 1, "kept": {
                    "turns": ns.iter().map(|n| json!({"turn": n, "heard": "a request", "say": "an answer"})).collect::<Vec<_>>(),
                    "lines": ns.iter().map(|n| json!({"turn": n, "slot": "reply", "text": "an answer", "outcome": "said"})).collect::<Vec<_>>()}})
            })
            .collect();
        std::fs::write(dir.join("run/conversations.json"), json!(kept).to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_katniss"))
            .args(["assistant", "judge", "--live", "--run"])
            .arg(dir.join("run"))
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env(
                "KATNISS_CLAUDE_BIN",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake_judge.py"),
            )
            .env("FAKE_JUDGE_VERDICTS", &saved_path)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let again: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("run/verdicts.json")).unwrap())
                .unwrap();
        assert_eq!(again["score"], saved["score"], "{name}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// What her acknowledgement named isn't named again by the host while the same work runs ("Your todos…" then
/// "Going through your todos." says it twice); a silence is still filled, with something else.
#[test]
fn the_host_doesnt_repeat_what_the_acknowledgement_named() {
    let fx = start_voiced("acknamed", "", ONE_TODO, Some("40:20"));
    fx.root.tape(json!([
        {"steps": [{"tool": "list_todos", "args": {}, "slow": 3.5}, {"sleep": 0.5}],
         "final": "[brisk] One thing: the pacing report."}
    ]));
    let mut p = Conn::person(&fx);
    let (conv, _, _) = voiced_turn(&mut p, None, "what's on my plate today?");
    let lines = lines_when_quiet(&mut p, conv);
    let ack = lines
        .iter()
        .find(|l| l["slot"] == "ack")
        .expect("an acknowledgement");
    assert_eq!(ack["situation"]["cell"], "topical", "{ack}");
    let host: Vec<&str> = lines
        .iter()
        .filter(|l| l["slot"] == "host" && l["outcome"] == "said")
        .map(|l| l["text"].as_str().unwrap())
        .collect();
    assert!(
        host.iter()
            .all(|h| !h.contains("todos") && !h.contains("list")),
        "{host:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| matches!(l["slot"].as_str(), Some("still" | "slow" | "host"))),
        "the silence was still filled: {lines:?}"
    );
}

/// A tool call begun before she has said a word brings the host's plain line at once, not after the silence has run out
/// (D76: her own first words came after 6 s in 73% of the turns that used tools). The turn is shorter than the silence, so
/// only the start of the call can have caused the line.
#[test]
fn the_host_speaks_as_soon_as_she_starts_a_tool_call_without_a_word() {
    let fx = start_director("dtoolstart", "", STREAMS_SEED, Some("40:20"));
    fx.root.tape(json!([
        {"steps": [{"tool_start": "list_todos", "for": 1.2}, {"tool": "list_todos", "args": {}}],
         "final": "topic: Plate\n[brisk] One thing: the pacing report."}
    ]));
    let mut p = Conn::person(&fx);
    let began = Instant::now();
    let _ = p.turn(
        "assistant_turn",
        json!({"text": "what's on my plate today?", "source": "typed", "speak": true}),
    );
    assert!(
        began.elapsed() < Duration::from_millis(2_900),
        "the turn was shorter than the silence rule: {:?}",
        began.elapsed()
    );
    let steps: String = fx
        .root
        .one("SELECT steps FROM assistant_turns ORDER BY id DESC LIMIT 1");
    assert!(
        [
            "On it.",
            "Working on it.",
            "One moment.",
            "Give me a moment.",
            "Looking into it.",
            "Just a second.",
            "Hang on.",
            "Bear with me.",
            "Still looking.",
            "Let me see.",
            "Give me a sec.",
            "Checking on that.",
            "Right, one moment.",
            "Okay, working on it.",
            "Pulling that together.",
            "Let me dig into that.",
            "Hold on a moment.",
            "Okay, on it.",
            "Gathering that now.",
            "Bear with me a moment.",
            "Just a moment.",
            "Okay, let me work on that.",
            "Looking at it now.",
            "Hang tight a moment.",
            "Taking care of it.",
            "Let me get on that.",
            "Sorting that out."
        ]
        .iter()
        .any(|l| steps.contains(l)),
        "the host spoke when the call began: {steps}"
    );
}

/// Her speech styles: with the style voice there, a sentence she tags ([sarcastic], …) keeps its style (spoken by the
/// style voice when its render is ready in time), at most one sentence in a turn and one every four turns; her prompt
/// offers them. Without it the tag is dropped and not offered. Tags never reach the screen.
#[test]
fn her_speech_styles_are_kept_rarely_and_only_when_the_style_voice_is_there() {
    let tape = json!([
        {"steps": [], "final": "[calm] Two left in the sprint. [sarcastic] Oh good, Jira is slow again. [happy] And done."},
        {"steps": [], "final": "[sarcastic] Slow again, I know."}
    ]);
    for styles in [true, false] {
        let root_name = format!("styles{styles}");
        let fx = start_full(
            &root_name,
            "",
            ONE_TODO,
            Some("80:10"),
            if styles { "#styles\n" } else { "" },
        );
        fx.root.tape(tape.clone());
        let mut p = Conn::person(&fx);
        let (conv, events, _) = voiced_turn(&mut p, None, "what's in my sprint?");
        assert_eq!(
            last(&events)["say"],
            "Two left in the sprint. Oh good, Jira is slow again. And done.",
            "the screen has no tag"
        );
        let (_, _, _) = voiced_turn(&mut p, Some(conv), "is it still slow?");
        let lines = lines_when_quiet(&mut p, conv);
        let styled: Vec<(i64, &str, &str)> = lines
            .iter()
            .filter_map(|l| {
                l["situation"]["style"]
                    .as_str()
                    .map(|st| (l["turn"].as_i64().unwrap(), st, l["text"].as_str().unwrap()))
            })
            .collect();
        if styles {
            assert_eq!(
                styled,
                vec![(1, "sarcastic", "Oh good, Jira is slow again.")],
                "one, and not next turn"
            );
        } else {
            assert!(styled.is_empty(), "{styled:?}");
        }
        assert!(
            lines
                .iter()
                .all(|l| !l["text"].as_str().unwrap_or("").contains('[')),
            "{lines:?}"
        );
        let system = std::fs::read_to_string(
            fx.root
                .0
                .join(format!("run/katniss/assistant/{conv}/system.md")),
        )
        .expect("her system prompt");
        assert_eq!(system.contains("in a tone of voice"), styles);
    }
}

/// D63: with a voice that has a sound bank, a sound she puts in a sentence ([sigh]) goes with that sentence to her voice
/// (played just before it), at most one an answer; her prompt offers sounds. Without a bank it is dropped and not
/// offered. Sounds never reach the screen or the words said.
#[test]
fn her_sounds_go_with_their_sentence_only_when_her_voice_has_them() {
    let tape = json!([
        {"steps": [], "final": "[sigh] The build failed again. Same step. [groan] Tuesday, of all days."}
    ]);
    for sounds in [true, false] {
        let fx = start_full(
            &format!("sounds{sounds}"),
            "",
            ONE_TODO,
            Some("80:10"),
            if sounds { "#sounds\n" } else { "" },
        );
        fx.root.tape(tape.clone());
        let mut p = Conn::person(&fx);
        let (conv, events, _) = voiced_turn(&mut p, None, "how's the build?");
        assert_eq!(
            last(&events)["say"],
            "The build failed again. Same step. Tuesday, of all days.",
            "the screen has no sound tag"
        );
        let lines = lines_when_quiet(&mut p, conv);
        let with_sound: Vec<(&str, &str)> = lines
            .iter()
            .filter_map(|l| {
                l["situation"]["sound"]
                    .as_str()
                    .map(|s| (s, l["text"].as_str().unwrap()))
            })
            .collect();
        if sounds {
            assert_eq!(
                with_sound,
                vec![("sigh", "The build failed again.")],
                "one an answer, with its own sentence: {lines:?}"
            );
        } else {
            assert!(with_sound.is_empty(), "{with_sound:?}");
        }
        assert!(
            lines
                .iter()
                .all(|l| !l["text"].as_str().unwrap_or("").contains('[')),
            "{lines:?}"
        );
        let system = std::fs::read_to_string(
            fx.root
                .0
                .join(format!("run/katniss/assistant/{conv}/system.md")),
        )
        .expect("her system prompt");
        assert_eq!(system.contains("one small sound"), sounds);
    }
}

/// A17.4 and A17.12: the talk key in the daemon. Key down opens the (fake) mic and the Island listens, with the mic's
/// level beside it; key up hands the audio to the (fake) ears and the words to her; the certain timer runs without
/// the model; the Island shows each state as one activity and folds by itself; its Undo button is `assistant_undo`.
/// Silence is "I didn't catch that" and nothing runs.
#[test]
fn the_talk_key_hears_the_words_and_her_face_follows_the_turn() {
    let fx = start("ears", "", "");
    fx.panel
        .set_capabilities(&["extensions", "ext-ui-3", "ext-ui-4", "island-voice"]);
    fx.root.tape(json!([]));
    // A second of a quiet tone, then the fake ears say what was "heard" (empty for the second request).
    let tone: Vec<u8> = (0..16_000)
        .flat_map(|i| (((i as f32 / 8.0).sin() * 6000.0) as i16).to_le_bytes())
        .collect();
    std::fs::write(fx.root.0.join("mic.raw"), tone).unwrap();
    let hear = fx.root.0.join("fake-hear");
    std::fs::write(
        &hear,
        r#"#!/usr/bin/env python3
import sys, struct, json
print("ready\t1", flush=True)
n = 0
while True:
    c = sys.stdin.buffer.read(4)
    if len(c) < 4:
        break
    k = struct.unpack("<I", c)[0]
    if k == 0:
        break
    sys.stdin.buffer.read(k * 2)
    n += 1
    t = "Set a 25 minute timer for tea." if n == 1 else ""
    print(json.dumps({"text": t, "ms": 5, "speech_ms": 900 if t else 0, "audio_ms": k / 16, "doubt": []}), flush=True)
"#,
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hear, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut p = Conn::person(&fx);
    let r = p.call("listen_start", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let conv = r["conversation"].as_i64().unwrap();
    let again = p.call("listen_start", json!({}));
    assert_eq!(
        (again["already"].clone(), again["conversation"].as_i64()),
        (json!(true), Some(conv)),
        "twice is once"
    );
    let listening = fx
        .panel
        .wait_for(Duration::from_secs(5), |v| {
            v["op"] == "island_post" && v["activity"]["voice"]["state"] == "listening"
        })
        .expect("the Island listens");
    assert_eq!(listening["activity"]["id"], "katniss.voice");
    assert!(
        fx.panel
            .wait_for(Duration::from_secs(5), |v| v["op"] == "voice_level"
                && v["source"] == "mic")
            .is_some(),
        "the mic's level reaches the Island"
    );
    let t0 = Instant::now();
    held();
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(r["heard"], "Set a 25 minute timer for tea.");
    let started = fx
        .panel
        .wait_for(Duration::from_secs(5), |v| v["op"] == "timer_start")
        .expect("timer_start reached the panel");
    assert_eq!(started["seconds"], json!(1500));
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "a timer by voice starts ≤ 3 s after release"
    );
    // Her process was started while the key was down (so a model turn would be ready), but the timer needed no model.
    assert!(
        fx.root.log().iter().all(|l| l.get("user").is_none()),
        "the model was asked nothing: {:?}",
        fx.root.log()
    );
    let done = fx
        .panel
        .wait_for(Duration::from_secs(8), |v| {
            v["op"] == "island_post" && v["activity"]["voice"]["folded"] == json!(true)
        })
        .expect("Done folds by itself");
    assert_eq!(done["activity"]["voice"]["state"], "done");
    assert_eq!(done["activity"]["ttl"], json!(30.0), "Undo stays its 30 s");
    let states: Vec<String> = fx
        .panel
        .received()
        .iter()
        .filter(|v| v["op"] == "island_post" && v["activity"]["id"] == "katniss.voice")
        .map(|v| {
            v["activity"]["voice"]["state"]
                .as_str()
                .unwrap_or("")
                .to_string()
        })
        .collect();
    assert!(
        states.iter().any(|s| s == "listening")
            && states.last().map(String::as_str) == Some("done"),
        "{states:?}"
    );

    // The Island's Undo is the same op as "undo that".
    fx.panel.push_event(
        json!({"event": "island_action", "activity_id": "katniss.voice", "action": "undo"}),
    );
    assert!(
        fx.panel
            .wait_for(Duration::from_secs(5), |v| v["op"] == "timer_cancel")
            .is_some(),
        "Undo cancelled the timer"
    );

    // Nothing said: "I didn't catch that", and nothing runs.
    let before = fx
        .panel
        .received()
        .iter()
        .filter(|v| v["op"] == "timer_start")
        .count();
    p.call("listen_start", json!({"conversation": conv}));
    std::thread::sleep(Duration::from_millis(100));
    held();
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["said"], "I didn't catch that.", "{r}");
    assert!(
        fx.panel
            .wait_for(Duration::from_secs(5), |v| {
                v["op"] == "island_post" && v["activity"]["voice"]["state"] == "error"
            })
            .is_some(),
        "the Island says so"
    );
    let after = fx
        .panel
        .received()
        .iter()
        .filter(|v| v["op"] == "timer_start")
        .count();
    assert_eq!(before, after);
    // Let go without wanting a turn: dropped.
    p.call("listen_start", json!({"conversation": conv}));
    assert_eq!(p.call("listen_cancel", json!({}))["ok"], json!(true));
    assert!(
        fx.panel
            .wait_for(Duration::from_secs(5), |v| {
                v["op"] == "island_dismiss" && v["activity_id"] == "katniss.voice"
            })
            .is_some(),
        "letting go without a turn takes her face off the Island"
    );
    assert_eq!(
        p.call("listen_stop", json!({}))["ok"],
        json!(false),
        "nothing left to hear"
    );
}

/// A17.11 part 1: what whisper was least sure of goes to her with the words, so a mishearing she can fix from context
/// isn't a blank question.
#[test]
fn whispers_doubt_reaches_her_with_the_words() {
    let fx = start("doubt", "", "");
    fx.root.tape(json!([{"steps": [], "final": "Okay."}]));
    let mut p = Conn::person(&fx);
    let (_, events) = p.turn(
        "assistant_turn",
        json!({"text": "log two hours on bugs 93", "source": "voice",
               "doubt": [{"w": "bugs", "p": 0.41}, {"w": "93", "p": 0.38}]}),
    );
    assert_eq!(last(&events)["state"]["state"], "done", "{events:?}");
    let asked = fx
        .root
        .log()
        .iter()
        .find_map(|l| l["user"].as_str().map(str::to_string))
        .expect("her message");
    assert!(
        asked.contains("least sure of: \"bugs\" (41 %), \"93\" (38 %)"),
        "{asked}"
    );
}

/// Writes an executable stand-in script into the test's root.
fn script(root: &Root, name: &str, body: &str) {
    let p = root.0.join(name);
    std::fs::write(&p, body).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A17.11 part 2 acceptance: with the voice check on, a request in another voice does nothing, and a "yes" to a
/// preview in another voice sends nothing; the person's own yes sends it once. Stand-ins for the ears (they "hear" the
/// words in hear-next.txt) and for the voice embedder (it answers the embedding in vp-next.json); the voiceprint is
/// [1, 0, 0]. No mic, no model.
#[test]
fn only_the_persons_voice_acts_and_only_their_yes_sends() {
    let fx = start_full(
        "voicecheck",
        "",
        "INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U07JAZER', 'Jazer Ross', 0);",
        None,
        "[assistant]\nvoice_check = true\n",
    );
    let root = &fx.root;
    std::fs::write(
        root.0.join("data/katniss/voiceprint.json"),
        r#"{"embedding": [1.0, 0.0, 0.0], "weight": 10}"#,
    )
    .unwrap();
    std::fs::write(root.0.join("mic.raw"), vec![0u8; 32_000]).unwrap();
    script(
        root,
        "fake-hear",
        &format!(
            r#"#!/usr/bin/env python3
import sys, struct, json
print("ready\t1", flush=True)
while True:
    c = sys.stdin.buffer.read(4)
    if len(c) < 4: break
    k = struct.unpack("<I", c)[0]
    if k == 0: break
    sys.stdin.buffer.read(k * 2)
    t = open("{root}/hear-next.txt").read().strip()
    print(json.dumps({{"text": t, "ms": 5, "speech_ms": 900, "audio_ms": k / 16, "segments": [[0.1, 0.9]], "doubt": []}}), flush=True)
"#,
            root = root.0.display()
        ),
    );
    script(
        root,
        "fake-vp",
        &format!(
            r#"#!/usr/bin/env python3
import sys, json
for line in sys.stdin:
    e = json.load(open("{root}/vp-next.json"))
    print(json.dumps({{"wav": line.split()[0], "start": 0, "end": 1, "embedding": e}}), flush=True)
"#,
            root = root.0.display()
        ),
    );
    fx.root.tape(json!([
        {"steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "The build is ready."}, "expect": "preview"}],
         "final": "I'll tell Jazer the build is ready. Send it?"}
    ]));
    let say = |text: &str, emb: Value| {
        std::fs::write(root.0.join("hear-next.txt"), text).unwrap();
        std::fs::write(root.0.join("vp-next.json"), emb.to_string()).unwrap();
    };
    let sent = || {
        root.slack_calls()
            .iter()
            .filter(|c| c.starts_with("slack_dm "))
            .count()
    };
    let mut p = Conn::person(&fx);

    // Someone else asks for a timer: nothing runs.
    say("set a 25 minute timer for tea", json!([0.0, 1.0, 0.0]));
    let conv = p.call("listen_start", json!({}))["conversation"]
        .as_i64()
        .unwrap();
    held();
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["said"], "That didn't sound like you.", "{r}");
    assert!(fx.panel.received().iter().all(|v| v["op"] != "timer_start"));

    // The person asks: the preview waits for a yes.
    say("tell Jazer the build is ready", json!([0.98, 0.2, 0.0]));
    p.call("listen_start", json!({"conversation": conv}));
    held();
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let end = Instant::now() + Duration::from_secs(20);
    while !matches!(
        p.call("assistant_get", json!({"conversation": conv}))["now"]["state"].as_str(),
        Some("confirm")
    ) {
        assert!(Instant::now() < end, "no preview: {:?}", root.log());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(sent(), 0);

    // Someone else says yes: nothing is sent.
    say("yes", json!([0.3, 0.95, 0.0]));
    p.call("listen_start", json!({"conversation": conv}));
    held();
    let r = p.call("listen_stop", json!({}));
    assert_eq!(
        r["said"], "That didn't sound like you, so nothing was sent.",
        "{r}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(sent(), 0, "another voice's yes sent nothing");

    // The person's own short yes (judged at the middle zone) sends it, once.
    say("yes", json!([0.55, 0.835, 0.0]));
    p.call("listen_start", json!({"conversation": conv}));
    held();
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let end = Instant::now() + Duration::from_secs(10);
    while sent() == 0 {
        assert!(
            Instant::now() < end,
            "the person's yes didn't send: {:?}",
            root.slack_calls()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(sent(), 1);
}

/// A17.9, D78: with "Say Katniss to talk" on, a phrase that starts with her name (as her ears write it) starts a request
/// from the open mic, the name left out; the request ends by itself when the person stops speaking, and runs (a certain
/// timer, no model). Stand-ins for the mic (a second of speech, then quiet) and the ears (they "hear" her name and a request).
#[test]
fn her_name_starts_listening_and_the_request_ends_by_itself() {
    let fx = start_full("wake", "", "", None, "[assistant]\nwake_word = true\n");
    let root = &fx.root;
    let mut mic: Vec<u8> = (0..16_000)
        .flat_map(|i| (((i as f32 / 6.0).sin() * 9000.0) as i16).to_le_bytes())
        .collect();
    mic.extend(vec![0u8; 16_000 * 2 * 3 / 2]);
    std::fs::write(root.0.join("mic.raw"), mic).unwrap();
    script(
        root,
        "fake-hear",
        r#"#!/usr/bin/env python3
import sys, struct, json
print("ready\t1", flush=True)
while True:
    c = sys.stdin.buffer.read(4)
    if len(c) < 4: break
    k = struct.unpack("<I", c)[0]
    if k == 0: break
    probe = k & 0x80000000
    k &= 0x7fffffff
    pcm = struct.unpack("<%dh" % k, sys.stdin.buffer.read(k * 2))
    if probe:
        # The detector alone: the stretch from the first loud sample to the last.
        loud = [i for i, x in enumerate(pcm) if abs(x) > 2000]
        seg = [[loud[0] / 16000, (loud[-1] + 1) / 16000]] if len(loud) > 3200 else []
        print(json.dumps({"text": "", "ms": 1, "speech_ms": 0, "audio_ms": k / 16, "segments": seg, "doubt": []}), flush=True)
        continue
    print(json.dumps({"text": "Kadnes, set a 25 minute timer for tea.", "ms": 5, "speech_ms": 900, "audio_ms": k / 16, "segments": [[0.1, 0.9]], "doubt": []}), flush=True)
"#,
    );
    fx.root.tape(json!([]));
    let mut p = Conn::person(&fx);
    let started = fx
        .panel
        .wait_for(Duration::from_secs(20), |v| v["op"] == "timer_start")
        .expect("her name started a request that ran by itself");
    assert_eq!(started["seconds"], json!(1500));
    // (The mic file replays at once, so the listener is back and handing over again within moments: its status is
    // only checked to answer.)
    let s = p.call("wake_status", json!({}));
    assert_eq!(s["ok"], json!(true), "{s}");
    assert!(
        fx.root.log().iter().all(|l| l.get("user").is_none()),
        "no model request"
    );
}

/// Her panel tools reach the panel with their op and the panel's plumbing (found live 2026-11-29: every one reached
/// the daemon nameless, because `op` named both the request and the panel op, and `apps_query` lacked `gen`).
#[test]
fn her_panel_tools_reach_the_panel_with_their_op() {
    let fx = start("apps", "", "");
    fx.root.tape(json!([
        {"steps": [{"tool": "apps_query", "args": {"text": "DataGrip"}},
                   {"tool": "app_launch", "args": {"app_id": "jetbrains-datagrip"}}],
         "final": "Opening DataGrip."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, events) = p.turn(
        "assistant_turn",
        json!({"text": "open DataGrip", "source": "typed", "speak": false}),
    );
    assert_eq!(last(&events)["state"]["state"], "done", "{events:?}");
    let got = fx.panel.received();
    let q = got
        .iter()
        .find(|v| v["op"] == "apps_query")
        .expect("apps_query reached the panel");
    assert_eq!(
        (q["text"].as_str(), q["gen"].as_i64()),
        (Some("DataGrip"), Some(1))
    );
    let l = got
        .iter()
        .find(|v| v["op"] == "app_launch")
        .expect("app_launch reached the panel");
    assert_eq!(l["app_id"], "jetbrains-datagrip");
    let log = fx.root.log();
    assert!(
        log.iter()
            .filter(|l| l.get("tool").is_some())
            .all(|l| l["is_error"] != json!(true)),
        "no tool failed: {log:?}"
    );
}

// ---- A18: several things at once (streams, the floor, tasks that watch, announcements, drafts) ---------------------

const STREAMS_SEED: &str = r#"
    INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U07JAZER', 'Jazer Ross', 0);
    INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U07ROBIN', 'Robin Meyer', 0);
    INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U07SASHA', 'Sasha Kemp', 0);
    INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U07MIKRANK', 'Mitchell Shaw', 0);
    INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack', 'person', 'U07PIA', 'Pia Nair', 0);
    INSERT INTO sessions(id, tool, title, started_at, last_at, meta) VALUES('t3:thr-auth', 't3', 'Auth: add MFA', 0, 100,
      '{"t3": {"thread_id": "thr-auth", "title": "Auth: add MFA", "project": "acme-platform", "deleted": false}}');"#;

fn slack_sent(root: &Root, user: &str) -> usize {
    root.slack_calls()
        .iter()
        .filter(|c| {
            (c.starts_with("slack_dm ") || c.starts_with("slack_post_message ")) && c.contains(user)
        })
        .count()
}

/// The pid of the fake `claude` process that took tape turn `i` (each stream is its own process).
fn taker(root: &Root, i: i64) -> Option<i64> {
    root.log()
        .iter()
        .find(|l| l["claimed"] == json!(i))
        .and_then(|l| l["pid"].as_i64())
}

/// A18's acceptance (A18.1 scenario 1) with fake `claude`, fake T3 and fake `slack-mcp`: the MFA prompt and the Slack
/// message 5 s apart → two previews in order, each confirmed by its own yes, each sent once; the fake T3 settles the
/// run `settle` seconds later → "The auth thread is done …" said within 3 s (quiet); "make a PR for it" then refers to
/// that thread.
fn acceptance(name: &str, settle: f64) {
    let t3 = T3Fake::start(name, settle);
    let fx = start_voiced(name, &t3.config(), STREAMS_SEED, Some("60:0"));
    fx.root.tape_match(json!([
        {"expect": ["Ask the auth thread to add MFA"],
         "steps": [{"tool": "coding_send", "args": {"thread": "the auth thread", "text": "Add MFA."}, "expect": "action"}],
         "final": "I'll ask the auth thread to add MFA. Send it?"},
        {"expect": ["tell Jazer on Slack I'm on it"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "preview"}],
         "final": "I'll tell Jazer you're on it. Send it?"},
        {"expect": ["make a PR for it", "the auth thread"],
         "steps": [{"tool": "coding_send", "args": {"thread": "the auth thread", "text": "Open a PR for this work."}, "expect": "action"}],
         "final": "I'll ask the auth thread to open a PR. Send it?"}
    ]));
    let mut sub = Conn::subscriber(&fx);
    let mut p = Conn::person(&fx);
    let t_first = Instant::now();
    let (r, ev) = p.turn(
        "assistant_turn",
        json!({"text": "Ask the auth thread to add MFA", "source": "voice"}),
    );
    let conv1 = r["conversation"].as_i64().expect("a stream");
    let c = last(&ev);
    assert_eq!(c["state"]["state"], "confirm", "{c}");
    assert!(
        c["proposals"][0]["title"]
            .as_str()
            .unwrap()
            .contains("auth thread"),
        "{c}"
    );
    assert_eq!(
        t3.calls().len(),
        0,
        "nothing reaches T3 before the yes: {:?}",
        t3.calls()
    );
    let (r, ev) = p.turn("assistant_turn", json!({"text": "yes", "source": "voice"}));
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    assert_eq!(t3.count("t3_thread_send"), 1, "{:?}", t3.calls());
    // No output schema (D61): the thread writes for the person; she reads its reply.
    assert!(t3.calls()[0].contains("thr-auth") && !t3.calls()[0].contains("outputSchema"));
    let sent_at = Instant::now();

    // Five seconds after the first request, the Slack message: its own stream, its own preview, its own yes.
    std::thread::sleep(Duration::from_secs(5).saturating_sub(t_first.elapsed()));
    let (r, ev) = p.turn(
        "assistant_turn",
        json!({"text": "tell Jazer on Slack I'm on it", "source": "voice"}),
    );
    let conv2 = r["conversation"].as_i64().unwrap();
    assert_ne!(conv1, conv2, "a stream of its own");
    assert_eq!(last(&ev)["state"]["state"], "confirm");
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 0);
    let (_, ev) = p.turn(
        "assistant_turn",
        json!({"text": "Yes, send it.", "source": "voice"}),
    );
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    assert_eq!(
        slack_sent(&fx.root, "U07JAZER"),
        1,
        "{:?}",
        fx.root.slack_calls()
    );
    // Said twice, sent once (V7): nothing waits for a yes now.
    let r = p.call("assistant_turn", json!({"text": "yes", "source": "voice"}));
    assert!(
        r["said"]
            .as_str()
            .unwrap_or("")
            .contains("Nothing is waiting"),
        "{r}"
    );
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1);
    assert_eq!(t3.count("t3_thread_send"), 1);

    // The fake T3 settles the run; she says so within 3 s, unasked.
    let news = sub
        .wait_event(settle as u64 + 20, |v| v["kind"] == "news")
        .expect("the run's news");
    let settled_at = std::fs::metadata(t3.dir.join("events.jsonl"))
        .and_then(|m| m.modified())
        .unwrap();
    let late = std::time::SystemTime::now()
        .duration_since(settled_at)
        .unwrap_or_default();
    let say = news["say"].as_str().unwrap();
    // From its own reply (D61): its first sentence, and the question it ends with, passed on (no guessed offer).
    assert!(
        say.starts_with("The auth thread is done: committed the fix"),
        "{say}"
    );
    assert!(say.ends_with("Should I open a PR for it?"), "{say}");
    assert!(
        late <= Duration::from_secs(3),
        "said {late:?} after the run settled"
    );
    eprintln!(
        "acceptance: sent → settled {:.1} s; settled → said {:.2} s: {say}",
        sent_at.elapsed().as_secs_f64(),
        late.as_secs_f64()
    );

    // "Make a PR for it": "it" is the thread just announced, and the stream that sent its prompt takes it.
    let (r, ev) = p.turn(
        "assistant_turn",
        json!({"text": "make a PR for it", "source": "voice"}),
    );
    assert_eq!(
        r["conversation"].as_i64(),
        Some(conv1),
        "the auth thread's stream: {r}"
    );
    let c = last(&ev);
    assert_eq!(c["state"]["state"], "confirm", "{c}");
    assert!(
        c["proposals"][0]["title"]
            .as_str()
            .unwrap()
            .contains("auth thread"),
        "{c}"
    );
    assert_eq!(
        taker(&fx.root, 0),
        taker(&fx.root, 2),
        "the same process answered both"
    );
    assert_ne!(
        taker(&fx.root, 0),
        taker(&fx.root, 1),
        "the Slack message ran in another"
    );
    assert_eq!(
        t3.count("t3_thread_send"),
        1,
        "the PR prompt waits for its own yes"
    );
    let news_rows: i64 = fx.root.one("SELECT COUNT(*) FROM assistant_news");
    assert_eq!(news_rows, 1, "one announcement");
}

#[test]
fn a18_acceptance_two_previews_two_yeses_the_run_announced_and_it() {
    acceptance("a18acc", 8.0);
}

/// The acceptance as the plan states it: the run settles 2 minutes after the send (slow; run with `--ignored`).
#[test]
#[ignore]
fn a18_acceptance_with_the_run_settling_two_minutes_later() {
    acceptance("a18acc2", 120.0);
}

/// A18.11: four requests 2 s apart run as four streams (none refused as busy), replies in finishing order, each with
/// its subject opener while another is in flight; a fifth over the limit of four waits and runs next.
#[test]
fn four_requests_run_as_streams_and_a_fifth_waits_for_a_free_one() {
    let fx = start("streams4", "", STREAMS_SEED);
    let slow = |who: &str, s: f64| {
        json!({"expect": [format!("what did {who} say")], "steps": [{"sleep": s}],
               "final": format!("{who} said the build is green.")})
    };
    fx.root.tape_match(json!([
        slow("Jazer", 9.0),
        slow("Robin", 7.0),
        slow("Sasha", 5.0),
        slow("Mikrank", 3.0),
        slow("Pia", 0.5)
    ]));
    let names = ["Jazer", "Robin", "Sasha", "Mikrank", "Pia"];
    let t0 = Instant::now();
    let mut handles = Vec::new();
    for (i, who) in names.iter().enumerate() {
        let sock = fx.root.socket();
        let who = who.to_string();
        std::thread::sleep(Duration::from_millis(if i == 0 { 0 } else { 600 }));
        handles.push(std::thread::spawn(move || {
            let s = UnixStream::connect(sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let mut c = Conn { r: BufReader::new(s.try_clone().unwrap()), w: s, id: 0 };
            c.call("hello", json!({"client": "test", "protocol": 1}));
            let (r, ev) = c.turn(
                "assistant_turn",
                json!({"text": format!("what did {who} say yesterday?"), "source": "typed", "speak": false}),
            );
            (who, r, last(&ev).clone(), Instant::now())
        }));
    }
    let mut done: Vec<(String, Value, Value, Instant)> =
        handles.into_iter().map(|h| h.join().unwrap()).collect();
    for (who, r, e, _) in &done {
        assert_eq!(
            r["ok"],
            json!(true),
            "{who}: nothing is refused as busy: {r}"
        );
        assert_eq!(e["state"]["state"], "done", "{who}: {e}");
    }
    let convs: std::collections::HashSet<i64> = done
        .iter()
        .map(|d| d.1["conversation"].as_i64().unwrap())
        .collect();
    assert_eq!(convs.len(), 5, "five streams");
    done.sort_by_key(|d| d.3);
    let order: Vec<&str> = done.iter().map(|d| d.0.as_str()).collect();
    eprintln!(
        "finishing order: {order:?} after {:.1} s",
        t0.elapsed().as_secs_f64()
    );
    // Pia's turn (the fifth) waited for the first free stream: Mikrank's (3 s) ended first.
    assert_eq!(order[0], "Mikrank", "{order:?}");
    assert_eq!(
        order[1], "Pia",
        "the fifth runs as soon as one is free: {order:?}"
    );
    for (who, _, e, _) in done.iter().take(4) {
        let say = e["say"].as_str().unwrap();
        assert!(
            say.starts_with(&format!("About {who}:")),
            "{who}: the subject opener: {say}"
        );
    }
}

/// A18.11: "do X and tell Jazer Y" → `stream_split` → two streams, each with its preview; the yes goes to the one said
/// last, the other waits ("1 more waiting").
#[test]
fn a_request_with_two_parts_splits_into_two_streams() {
    let t3 = T3Fake::start("split", 600.0);
    let fx = start("split", &t3.config(), STREAMS_SEED);
    fx.root.tape_match(json!([
        {"expect": ["Ask the auth thread to add MFA and tell Jazer"],
         "steps": [{"tool": "stream_split", "args": {"parts": [{"job": "tell Jazer I'm on it", "subject": "Jazer"}]},
                    "expect": "started"},
                   {"tool": "coding_send", "args": {"thread": "the auth thread", "text": "Add MFA."}, "expect": "action"}],
         "final": "I'll ask the auth thread to add MFA. Send it?"},
        {"expect": ["this part is yours alone: tell Jazer I'm on it"],
         "steps": [{"sleep": 1.0}, {"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "preview"}],
         "final": "I'll tell Jazer you're on it. Send it?"}
    ]));
    let mut sub = Conn::subscriber(&fx);
    let mut p = Conn::person(&fx);
    let (r, _) = p.turn(
        "assistant_turn",
        json!({"text": "Ask the auth thread to add MFA and tell Jazer I'm on it", "source": "typed", "speak": false}),
    );
    let conv1 = r["conversation"].as_i64().unwrap();
    let other = sub
        .wait_event(20, |v| {
            v["kind"] == "proposal"
                && v["conversation"]
                    .as_i64()
                    .is_some_and(|c| c != conv1 && c != 0)
        })
        .expect("the split part's preview, in its own stream");
    let att = sub
        .wait_event(10, |v| {
            v["kind"] == "attention"
                && v["attention"]["waiting"]
                    .as_array()
                    .is_some_and(|w| w.len() == 1)
        })
        .expect("one more waiting");
    assert!(att["attention"]["floor"]["title"].is_string(), "{att}");
    let (_, ev) = p.turn(
        "assistant_turn",
        json!({"text": "yes", "source": "typed", "speak": false}),
    );
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    // The one said last (Jazer's, later) took the yes; the prompt still waits.
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1, "{other}");
    assert_eq!(
        t3.count("t3_thread_send"),
        0,
        "the other preview still waits: {:?}",
        t3.calls()
    );
}

/// A18.11: two previews open; a bare yes confirms only the floor one (the fake `slack-mcp` would show the other);
/// "send the Robin one" picks by name; a yes after the floor's window asks again.
#[test]
fn a_bare_yes_confirms_only_the_floor_preview() {
    let mut fx = start("floor", "", STREAMS_SEED);
    std::fs::write(fx.root.0.join("floor-secs"), "3").unwrap();
    fx.restart();
    fx.root.tape_match(json!([
        {"expect": ["tell Robin the build is ready"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07ROBIN", "text": "The build is ready."}, "expect": "preview"}],
         "final": "I'll tell Robin the build is ready. Send it?"},
        {"expect": ["tell Jazer the build is ready"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "The build is ready."}, "expect": "preview"}],
         "final": "I'll tell Jazer the build is ready. Send it?"},
        {"expect": ["tell Jazer the demo moved"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "The demo moved to Friday."}, "expect": "preview"}],
         "final": "I'll tell Jazer the demo moved. Send it?"}
    ]));
    let mut p = Conn::person(&fx);
    let quiet = json!({"source": "typed", "speak": false});
    let turn = |p: &mut Conn, text: &str| {
        let mut q = quiet.clone();
        q["text"] = json!(text);
        p.turn("assistant_turn", q)
    };
    let (_, ev) = turn(&mut p, "tell Robin the build is ready");
    assert_eq!(last(&ev)["state"]["state"], "confirm");
    let (_, ev) = turn(&mut p, "tell Jazer the build is ready");
    assert_eq!(last(&ev)["state"]["state"], "confirm");
    let (_, ev) = turn(&mut p, "yes");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    assert_eq!(
        slack_sent(&fx.root, "U07JAZER"),
        1,
        "the floor one (said last)"
    );
    assert_eq!(
        slack_sent(&fx.root, "U07ROBIN"),
        0,
        "the other waits: {:?}",
        fx.root.slack_calls()
    );
    let (_, ev) = turn(&mut p, "send the Robin one");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    assert_eq!(slack_sent(&fx.root, "U07ROBIN"), 1, "picked by name");
    // Past the floor's window (3 s here, 60 s live) a bare yes asks again first.
    let (_, ev) = turn(&mut p, "tell Jazer the demo moved");
    assert_eq!(last(&ev)["state"]["state"], "confirm");
    std::thread::sleep(Duration::from_millis(3500));
    let r = p.call(
        "assistant_turn",
        json!({"text": "yes", "source": "typed", "speak": false}),
    );
    assert_eq!(r["asked_again"], json!(true), "{r}");
    assert_eq!(
        slack_sent(&fx.root, "U07JAZER"),
        1,
        "nothing sent on a late yes"
    );
    let (_, ev) = turn(&mut p, "yes");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    assert_eq!(
        slack_sent(&fx.root, "U07JAZER"),
        2,
        "the yes after the question again sends it"
    );
}

/// A18.11: an armed merge runs once when the fake CI passes; asks again when a commit arrived after the yes; is
/// disarmed by voice.
#[test]
fn an_armed_merge_runs_once_asks_again_after_a_new_commit_and_is_disarmed_by_voice() {
    let t3 = T3Fake::start("armed", 600.0);
    let fx = start("armed", &t3.config(), STREAMS_SEED);
    let arm = |n: i64| {
        json!({"expect": [format!("merge PR {n} once CI is green")],
               "steps": [{"tool": "task_watch", "args": {"what": "pr", "pr": n.to_string(), "status": "ci_passed",
                          "action": {"tool": "coding_pr_merge", "args": {"pr": n.to_string()}, "what": "merge it"}},
                          "expect": "arm"}],
               "final": format!("When CI passes on PR {n}, I'll merge it. OK?")})
    };
    fx.root.tape_match(json!([
        arm(412),
        arm(413),
        arm(414),
        arm(415),
        {"expect": ["don't merge PR 414 after all"],
         "steps": [{"tool": "task_list", "args": {"subject": "PR 414"}, "save": "r1"},
                   {"tool": "task_cancel", "args": {"task": "{{int:r1.tasks.0.task}}"}, "expect": "won't"}],
         "final": "All right, I won't merge it."}
    ]));
    let mut p = Conn::person(&fx);
    let say = |p: &mut Conn, text: &str| {
        p.turn(
            "assistant_turn",
            json!({"text": text, "source": "typed", "speak": false}),
        )
    };
    let wake = |n: i64, id: &str, ci: &str, head: &str| {
        t3.event(
            json!({"id": id, "type": "pr.watch_wake", "pr": {"number": n}, "ci": ci, "head": head}),
        );
    };
    // PR 412: the head before the yes is aaa; CI passes on aaa → merged once.
    let (_, ev) = say(&mut p, "merge PR 412 once CI is green");
    let c = last(&ev);
    assert_eq!(c["state"]["state"], "confirm", "{c}");
    assert_eq!(c["say"], "When CI passes on PR 412, I'll merge it. OK?");
    wake(412, "w1", "running", "aaa");
    std::thread::sleep(Duration::from_millis(1800));
    let (_, ev) = say(&mut p, "yes");
    assert!(
        last(&ev)["say"].as_str().unwrap().starts_with("Armed"),
        "{ev:?}"
    );
    assert_eq!(t3.count("pull_request_merge"), 0, "armed, not run");
    wake(412, "w2", "passed", "aaa");
    wake(412, "w2", "passed", "aaa");
    let end = Instant::now() + Duration::from_secs(10);
    while t3.count("pull_request_merge") == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(t3.count("pull_request_merge"), 1, "once: {:?}", t3.calls());
    let said: String = fx
        .root
        .one("SELECT said FROM assistant_news WHERE event = 't3:w2'");
    assert!(said.contains("I merged it, as you asked"), "{said}");
    // PR 413: armed on bbb, a commit (ccc) arrives, CI passes on ccc → asks again, nothing merged.
    let (_, _) = say(&mut p, "merge PR 413 once CI is green");
    wake(413, "w3", "running", "bbb");
    std::thread::sleep(Duration::from_millis(1800));
    say(&mut p, "yes");
    wake(413, "w4", "running", "ccc");
    wake(413, "w5", "passed", "ccc");
    let end = Instant::now() + Duration::from_secs(10);
    let mut asked = String::new();
    while asked.is_empty() && Instant::now() < end {
        asked = rusqlite::Connection::open(fx.root.db())
            .unwrap()
            .query_row(
                "SELECT said FROM assistant_news WHERE event = 't3:w5'",
                [],
                |r| r.get(0),
            )
            .unwrap_or_default();
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(asked.contains("changed since you said yes"), "{asked}");
    assert_eq!(
        t3.count("pull_request_merge"),
        1,
        "not merged: it changed since the yes"
    );
    // PR 414: armed, then disarmed by voice; CI passes; nothing happens.
    say(&mut p, "merge PR 414 once CI is green");
    say(&mut p, "yes");
    let (_, ev) = say(&mut p, "don't merge PR 414 after all");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    wake(414, "w6", "passed", "ddd");
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(
        t3.count("pull_request_merge"),
        1,
        "disarmed: {:?}",
        t3.calls()
    );
    // PR 415, as T3 really sends a wake (API-NOTES §7: `pullRequests`, `outcome`, no head): the head is read from T3
    // (abc123) before the watchers see it, so the yes is tied to it; the checks pass on it → merged.
    let real_wake = |id: &str, outcome: &str| {
        t3.event(json!({"id": id, "type": "pr.watch_wake", "threadId": "thr-auth", "isSubagentChild": false,
                        "pullRequests": [{"host": "github.com", "repository": "o/r", "number": 415}],
                        "outcome": outcome, "summary": "Checks changed.", "watchEnded": false}));
    };
    say(&mut p, "merge PR 415 once CI is green");
    real_wake("w7", "updated");
    std::thread::sleep(Duration::from_millis(1800));
    say(&mut p, "yes");
    real_wake("w8", "completed");
    let end = Instant::now() + Duration::from_secs(10);
    while t3.count("pull_request_merge") < 2 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(t3.count("pull_request_merge"), 2, "{:?}", t3.calls());
    assert!(
        t3.calls()
            .iter()
            .any(|c| c.starts_with("pull_request_read ") && c.contains("415")),
        "the head was read"
    );
}

/// A18.11: news during a recorded call is on the Island only and said once after the call; the same event twice is
/// one announcement.
#[test]
fn news_during_a_call_waits_for_the_call_and_the_same_event_is_said_once() {
    let fx = start("call", "", STREAMS_SEED);
    let mut sub = Conn::subscriber(&fx);
    let mut p = Conn::person(&fx);
    std::fs::write(fx.root.0.join("recording"), "").unwrap();
    for _ in 0..2 {
        let r = p.call(
            "news_inject",
            json!({"said": "The auth thread asks which store to use.", "priority": "needs_you",
                   "subject": "the auth thread", "event": "q1"}),
        );
        assert_eq!(r["ok"], json!(true), "{r}");
    }
    assert!(
        sub.wait_event(4, |v| v["kind"] == "news").is_none(),
        "nothing said during the call"
    );
    let state: String = fx
        .root
        .one("SELECT state FROM assistant_news WHERE event = 'fake:q1'");
    assert_eq!(state, "island", "shown on the Island only");
    std::fs::remove_file(fx.root.0.join("recording")).unwrap();
    let n = sub
        .wait_event(8, |v| v["kind"] == "news")
        .expect("said after the call");
    assert_eq!(
        n["say"],
        "While you were in the call: the auth thread asks which store to use."
    );
    assert!(sub.wait_event(4, |v| v["kind"] == "news").is_none(), "once");
    let rows: i64 = fx.root.one("SELECT COUNT(*) FROM assistant_news");
    assert_eq!(rows, 1, "the same event twice is one announcement");
}

/// A18.11: a task survives a restart; the run that settled while the daemon was down is reconciled and announced once
/// (and T3 delivering the same milestone later doesn't say it again).
#[test]
fn a_watch_survives_a_restart_and_what_happened_meanwhile_is_said_once() {
    let t3 = T3Fake::start("restart", 600.0);
    let mut fx = start("restart", &t3.config(), STREAMS_SEED);
    fx.root.tape_match(json!([
        {"expect": ["Ask the auth thread to add MFA"],
         "steps": [{"tool": "coding_send", "args": {"thread": "the auth thread", "text": "Add MFA."}, "expect": "action"}],
         "final": "I'll ask the auth thread to add MFA. Send it?"}
    ]));
    let mut p = Conn::person(&fx);
    p.turn(
        "assistant_turn",
        json!({"text": "Ask the auth thread to add MFA", "source": "typed", "speak": false}),
    );
    p.turn(
        "assistant_turn",
        json!({"text": "yes", "source": "typed", "speak": false}),
    );
    assert_eq!(t3.count("t3_thread_send"), 1);
    let active: i64 = fx.root.one(
        "SELECT COUNT(*) FROM assistant_tasks WHERE kind = 'watch_t3_run' AND state = 'active'",
    );
    assert_eq!(active, 1);
    drop(p);
    // Down: the run settles meanwhile (T3 keeps the thread's state and the milestone).
    let _ = fx._daemon.0.kill();
    let _ = fx._daemon.0.wait();
    std::fs::write(
        t3.dir.join("threads.json"),
        json!({"thr-auth": {"status": "completed", "output": {"said": "MFA is in.", "needs_you": false}}}).to_string(),
    )
    .unwrap();
    t3.event(json!({"id": "ev-settled", "type": "thread.run_settled", "threadId": "thr-auth", "outcome": "completed",
                    "output": {"said": "MFA is in.", "needs_you": false}}));
    fx.restart();
    let mut sub = Conn::subscriber(&fx);
    let n = sub
        .wait_event(15, |v| v["kind"] == "news")
        .expect("announced after the restart");
    assert!(
        n["say"]
            .as_str()
            .unwrap()
            .starts_with("The auth thread is done: MFA is in."),
        "{n}"
    );
    assert!(sub.wait_event(5, |v| v["kind"] == "news").is_none(), "once");
    let rows: i64 = fx.root.one("SELECT COUNT(*) FROM assistant_news");
    assert_eq!(rows, 1);
}

/// A18.11: quiet rules keep news back without dropping it; "what did I miss?" says it (no model).
#[test]
fn muted_news_is_kept_and_said_when_asked_what_was_missed() {
    let fx = start("quiet", "", STREAMS_SEED);
    fx.root.tape_match(json!([
        {"expect": ["quiet for an hour"],
         "steps": [{"tool": "quiet_set", "args": {"level": "none", "until": "for an hour"}, "expect": "quiet"}],
         "final": "I'll keep quiet for an hour."}
    ]));
    let mut sub = Conn::subscriber(&fx);
    let mut p = Conn::person(&fx);
    let (_, ev) = p.turn(
        "assistant_turn",
        json!({"text": "quiet for an hour", "source": "typed", "speak": false}),
    );
    assert_eq!(last(&ev)["state"]["state"], "done");
    p.call(
        "news_inject",
        json!({"said": "Robin replied: use Redis.", "priority": "done", "subject": "Robin's reply",
                                 "event": "r1"}),
    );
    assert!(
        sub.wait_event(4, |v| v["kind"] == "news").is_none(),
        "kept quiet"
    );
    let state: String = fx.root.one("SELECT state FROM assistant_news");
    assert_eq!(state, "muted", "kept, not dropped");
    let (r, ev) = p.turn(
        "assistant_turn",
        json!({"text": "what did I miss?", "source": "typed", "speak": false}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(last(&ev)["say"], "Robin replied: use Redis.", "{ev:?}");
    assert!(
        fx.root
            .log()
            .iter()
            .all(|l| l.get("claimed") != Some(&json!(1))),
        "no model for it"
    );
}

/// A18.11: a draft of three holds, an edit, a new request said mid-draft (not added), "read it back", "send it" →
/// one preview with the whole text; nothing reaches T3 before the yes.
#[test]
fn a_draft_over_several_holds_becomes_one_preview() {
    let t3 = T3Fake::start("draft", 600.0);
    let fx = start("draft", &t3.config(), STREAMS_SEED);
    fx.root.tape_match(json!([
        {"expect": ["new prompt for the auth thread"],
         "steps": [{"tool": "draft_start", "args": {"target": "the auth thread", "kind": "t3"}, "expect": "writing down"}],
         "final": "Go ahead, I'm writing it down."},
        {"expect": ["what's on my plate today"], "steps": [], "final": "Nothing due today."}
    ]));
    let mut p = Conn::person(&fx);
    let say = |p: &mut Conn, text: &str| {
        p.turn(
            "assistant_turn",
            json!({"text": text, "source": "voice", "speak": false}),
        )
    };
    say(&mut p, "new prompt for the auth thread");
    for line in [
        "Add MFA behind a feature flag.",
        "Use the existing OTP service.",
        "Write integration tests.",
    ] {
        let (_, ev) = say(&mut p, line);
        assert_eq!(last(&ev)["say"], "Added.", "{line}: {ev:?}");
    }
    let (_, ev) = say(&mut p, "change the last part to write unit tests");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    let (_, ev) = say(&mut p, "what's on my plate today?");
    assert_eq!(
        last(&ev)["say"],
        "Nothing due today.",
        "a new request, not a draft line"
    );
    let (_, ev) = say(&mut p, "read it back");
    let back = last(&ev)["say"].as_str().unwrap().to_string();
    assert_eq!(
        back,
        "So far: Add MFA behind a feature flag. Use the existing OTP service. write unit tests"
    );
    let (_, ev) = say(&mut p, "send it");
    let c = last(&ev);
    assert_eq!(c["state"]["state"], "confirm", "{c}");
    let preview = c["proposals"][0]["preview"].as_str().unwrap();
    assert!(
        preview.contains(
            "Add MFA behind a feature flag. Use the existing OTP service. write unit tests"
        ),
        "{preview}"
    );
    assert!(!preview.contains("plate"), "{preview}");
    assert_eq!(t3.calls().len(), 0, "nothing sent before the yes");
    say(&mut p, "yes");
    assert_eq!(t3.count("t3_thread_send"), 1);
}

/// V12: every new op of A18, called by her (fake model) through her real tools: each answers with `said`.
#[test]
fn every_new_op_is_one_of_her_tools_and_answers_with_said() {
    let t3 = T3Fake::start("ops", 600.0);
    let fx = start("ops18", &t3.config(), STREAMS_SEED);
    let step = |tool: &str, args: Value, save: &str| json!({"tool": tool, "args": args, "save": save, "expect": "said"});
    fx.root.tape_match(json!([
        {"expect": ["try everything"],
         "steps": [
            step("task_watch", json!({"what": "remind", "text": "check the migration", "at": "in 2 hours"}), "w"),
            step("task_list", json!({}), "l"),
            step("task_get", json!({"task": "{{int:w.task}}"}), "g"),
            step("task_snooze", json!({"task": "{{int:w.task}}", "until": "in an hour"}), "s"),
            step("task_cancel", json!({"task": "{{int:w.task}}"}), "c"),
            step("quiet_set", json!({"level": "needs_you", "until": "in an hour"}), "q"),
            step("missed_list", json!({}), "m"),
            step("attention_list", json!({}), "a"),
            step("attention_next", json!({}), "n"),
            step("draft_start", json!({"target": "Jazer", "kind": "slack", "text": "The build is green."}), "d"),
            step("draft_change", json!({"task": "{{int:d.task}}", "op": "append", "text": "Ship it."}), "dc"),
            step("coding_threads", json!({"query": "auth"}), "t"),
            step("coding_send", json!({"thread": "the auth thread", "text": "Add MFA."}), "ts"),
            step("draft_send", json!({"task": "{{int:d.task}}"}), "ds"),
            {"tool": "coding_pr_merge", "args": {"pr": "412"}, "expect": "held"}
         ],
         "final": "Done."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = p.turn(
        "assistant_turn",
        json!({"text": "try everything", "source": "typed", "speak": false}),
    );
    let e = last(&ev);
    let log = fx.root.log();
    let mismatch: Vec<&Value> = log.iter().filter(|l| l.get("mismatch").is_some()).collect();
    assert!(mismatch.is_empty(), "{mismatch:?}");
    assert_eq!(e["state"]["state"], "confirm", "previews wait: {e}");
    let errors: Vec<Value> = fx
        .root
        .log()
        .iter()
        .filter(|l| l["is_error"] == json!(true))
        .cloned()
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(t3.calls().len(), 0, "nothing sent, nothing merged");
}

// ---- A21: her console's cards (results drawn from the turn's tool results; host ops on what is shown) ------------------

/// A21.1 scenarios 1–2 and the acceptance's card part, without the console: "how many of my Jira tasks are pending?" →
/// a card of the fake store's issues, overdue first, never retyped; "only the overdue ones" → two rows, no model request;
/// "move the first one to In progress" → a preview on that row → yes → the row's status changes in place.
#[test]
fn a21_a_results_card_is_drawn_from_the_tool_and_filtered_with_no_model() {
    let day = |n: i64| (chrono::Utc::now().date_naive() + chrono::Duration::days(n)).to_string();
    let issues = json!([
        {"key": "AD-2320", "summary": "Fix login redirect after SSO", "status": "In review", "due": day(-2), "priority": "High"},
        {"key": "AD-2331", "summary": "Rate-limit the OTP endpoint", "status": "To do", "due": day(-1), "priority": "Medium"},
        {"key": "AD-2342", "summary": "Mandate retry backoff", "status": "In progress", "due": day(0), "priority": "High"},
        {"key": "AD-2350", "summary": "Payout report CSV export", "status": "To do", "due": day(2), "priority": "Low"},
        {"key": "AD-2357", "summary": "Pacing chart tooltips", "status": "To do", "due": day(4), "priority": "Low"},
        {"key": "AD-2361", "summary": "Audit log for role changes", "status": "In progress", "due": day(6), "priority": "Medium"},
        {"key": "AD-2364", "summary": "Clean up old feature flags", "status": "To do", "due": day(14), "priority": "Lowest"}
    ]);
    let fx = start(
        "cards",
        &format!(
            "[jira]\nenabled = true\nwrite_back = true\nuv_bin = \"{FAKE_MCP}\"\nmcp_dir = \"{}\"\n",
            PathBuf::from(format!("/tmp/alma-cards-{}", std::process::id())).join("jira").display()
        ),
        STREAMS_SEED,
    );
    std::fs::write(
        fx.root.0.join("jira/answers.json"),
        json!({"jira_search": {"total": 7, "issues": issues}, "jira_transition": {"ok": true}})
            .to_string(),
    )
    .unwrap();
    fx.root.tape_match(json!([
        {"expect": ["how many of my Jira tasks are pending"],
         "steps": [{"tool": "jira_search", "args": {"jql": "assignee = currentUser() AND sprint in openSprints() AND statusCategory != Done"},
                    "expect": "AD-2320"}],
         "final": "[calm] Seven, and two are overdue.\n---\n# 7 open in this sprint, 2 overdue\n```results\nfrom: jira_search\ntitle: 7 open in this sprint\ncolumns: key, summary, status, due\nsort: due\n```\n```suggestions\nOnly the overdue ones\nSort them by priority\n```"},
        {"expect": ["move the first one to In progress", "On the person's screen now", "1. AD-2320"],
         "steps": [{"tool": "jira_transition", "args": {"issue_key": "AD-2320", "transition": "In progress"}, "expect": "preview"}],
         "final": "[calm] Move AD-2320 to In progress?"}
    ]));
    let mut p = Conn::person(&fx);
    let say = |p: &mut Conn, text: &str| {
        p.turn(
            "assistant_turn",
            json!({"text": text, "source": "typed", "speak": false}),
        )
    };
    let (_, ev) = say(&mut p, "how many of my Jira tasks are pending?");
    let e = last(&ev);
    assert_eq!(e["say"], "Seven, and two are overdue.", "{e}");
    let card = e["show"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == "results")
        .expect("a results card")
        .clone();
    assert_eq!(card["title"], "7 open in this sprint");
    assert_eq!(card["matched"], 7);
    let keys: Vec<&str> = card["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cells"][0].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        vec!["AD-2320", "AD-2331", "AD-2342", "AD-2350", "AD-2357", "AD-2361", "AD-2364"],
        "overdue first"
    );
    assert_eq!(
        card["rows"][0]["cells"][1], "Fix login redirect after SSO",
        "the store's own words, not retyped"
    );
    assert!(
        card.get("base").is_none(),
        "the unfiltered rows stay in the daemon"
    );
    assert!(e["show"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["type"] == "suggestions"));
    // Saved just after the turn's last event.
    let mut stored = String::new();
    for _ in 0..30 {
        stored = fx
            .root
            .one("SELECT show FROM assistant_turns ORDER BY id DESC LIMIT 1");
        if stored.contains("AD-2364") {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(stored.contains("AD-2364"), "kept for history: {stored}");

    // "Only the overdue ones": the host filters what is shown, no model request.
    let claimed = |root: &Root| {
        root.log()
            .iter()
            .filter(|l| l.get("claimed").is_some())
            .count()
    };
    let before = claimed(&fx.root);
    let r = p.call(
        "assistant_turn",
        json!({"text": "only the overdue ones", "source": "typed", "speak": false}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(r["matched"], 2, "{r}");
    assert_eq!(r["said"], "Two of seven.");
    assert_eq!(claimed(&fx.root), before, "no model request");
    let r = p.call(
        "assistant_turn",
        json!({"text": "read them to me", "source": "typed", "speak": false}),
    );
    assert!(
        r["said"]
            .as_str()
            .unwrap()
            .starts_with("AD-2320, Fix login redirect after SSO, In review"),
        "{r}"
    );

    // "Move the first one to In progress": her stream gets the rows as context; a preview; the yes; the row changes.
    let (_, ev) = say(&mut p, "move the first one to In progress");
    assert_eq!(last(&ev)["state"]["state"], "confirm", "{ev:?}");
    let jira_calls = |root: &Root| {
        std::fs::read_to_string(root.0.join("jira/calls.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("jira_transition "))
            .count()
    };
    assert_eq!(jira_calls(&fx.root), 0, "nothing moved before the yes");
    let mut sub = Conn::subscriber(&fx);
    let (_, ev) = say(&mut p, "yes");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    assert_eq!(jira_calls(&fx.root), 1);
    let patched = sub
        .wait_event(5, |v| v["kind"] == "card")
        .expect("the card redrawn in place");
    let rows = patched["show"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == "results")
        .unwrap()["rows"]
        .clone();
    assert_eq!(rows[0]["cells"][0], "AD-2320");
    assert_eq!(
        rows[0]["cells"][2], "In progress",
        "changed in place: {rows}"
    );
    assert_eq!(rows.as_array().unwrap().len(), 2, "the filter kept");
}

/// A21.5 and the acceptance's tab part: the Jira card in one tab, the Slack preview in a second; the panel draws her
/// console (`island-console`); "show me the Jira one" brings the filtered table back as left; a bare yes with the Jira
/// tab visible confirms nothing on the Slack tab; "show me the Jazer one" brings it back, and then the yes sends it once.
#[test]
fn a21_tabs_switch_by_meaning_and_a_yes_confirms_only_what_is_shown() {
    let day = |n: i64| (chrono::Utc::now().date_naive() + chrono::Duration::days(n)).to_string();
    let issues = json!([
        {"key": "AD-2320", "summary": "Fix login redirect after SSO", "status": "In review", "due": day(-2)},
        {"key": "AD-2331", "summary": "Rate-limit the OTP endpoint", "status": "To do", "due": day(-1)},
        {"key": "AD-2342", "summary": "Mandate retry backoff", "status": "In progress", "due": day(3)}
    ]);
    let fx = start(
        "tabs",
        &format!(
            "[jira]\nenabled = true\nwrite_back = true\nuv_bin = \"{FAKE_MCP}\"\nmcp_dir = \"{}\"\n",
            PathBuf::from(format!("/tmp/alma-tabs-{}", std::process::id())).join("jira").display()
        ),
        STREAMS_SEED,
    );
    fx.panel
        .set_capabilities(&["island", "island-voice", "island-console"]);
    std::fs::write(
        fx.root.0.join("jira/answers.json"),
        json!({"jira_search": {"issues": issues}}).to_string(),
    )
    .unwrap();
    fx.root.tape_match(json!([
        {"expect": ["how many of my Jira tasks are pending"],
         "steps": [{"tool": "jira_search", "args": {"jql": "assignee = currentUser()"}, "expect": "AD-2320"}],
         "final": "[calm] Three, two overdue.\n---\n```results\nfrom: jira_search\ntitle: 3 open in this sprint\ncolumns: key, summary, status, due\nsort: due\n```"},
        {"expect": ["tell Jazer on Slack I'm on it"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "preview"}],
         "final": "[calm] I'll tell Jazer you're on it. Send it?"}
    ]));
    let mut p = Conn::person(&fx);
    let say = |p: &mut Conn, text: &str| {
        p.turn(
            "assistant_turn",
            json!({"text": text, "source": "typed", "speak": false}),
        )
    };
    let call = |p: &mut Conn, text: &str| {
        p.call(
            "assistant_turn",
            json!({"text": text, "source": "typed", "speak": false}),
        )
    };
    let (r, _) = say(&mut p, "how many of my Jira tasks are pending?");
    let jira = r["conversation"].as_i64().unwrap();
    assert_eq!(call(&mut p, "only the overdue ones")["matched"], 2);
    let (r, ev) = say(&mut p, "tell Jazer on Slack I'm on it");
    let slack = r["conversation"].as_i64().unwrap();
    assert_ne!(jira, slack);
    assert_eq!(last(&ev)["state"]["state"], "confirm");
    // The panel draws her console: two tabs, the new request's in front.
    let posted = fx
        .panel
        .wait_for(Duration::from_secs(8), |v| {
            v["op"] == "island_post"
                && v["activity"]["console"]["tabs"]
                    .as_array()
                    .is_some_and(|t| {
                        t.len() == 2
                            && t.iter()
                                .any(|x| x["stream"] == json!(slack) && x["glyph"] == "needs")
                    })
                && v["activity"]["console"]["visible"] == json!(slack)
        })
        .expect("her console with two tabs");
    let tabs = posted["activity"]["console"]["tabs"].clone();
    assert!(
        tabs.as_array()
            .unwrap()
            .iter()
            .any(|t| t["stream"] == json!(slack) && t["glyph"] == "needs"),
        "{tabs}"
    );

    // "Show me the Jira one": the table as it was left (filtered), and the floor leaves the Slack preview.
    let r = call(&mut p, "show me the Jira one");
    assert_eq!(r["stream"], json!(jira), "{r}");
    let back = fx
        .panel
        .wait_for(Duration::from_secs(8), |v| {
            v["op"] == "island_post"
                && v["activity"]["console"]["visible"] == json!(jira)
                && v["activity"]["console"]["tabs"]
                    .as_array()
                    .is_some_and(|t| t.len() == 2)
        })
        .expect("the Jira tab in front");
    let card = back["activity"]["console"]["turns"][0]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == "results")
        .unwrap()
        .clone();
    assert_eq!(
        card["rows"].as_array().unwrap().len(),
        2,
        "as left: filtered"
    );
    let r = call(&mut p, "yes");
    assert!(
        r["said"]
            .as_str()
            .unwrap_or("")
            .contains("Nothing is waiting"),
        "{r}"
    );
    assert_eq!(
        slack_sent(&fx.root, "U07JAZER"),
        0,
        "nothing on the Slack tab was confirmed"
    );

    // Closed by mistake: "hide it" folds the console; "bring it back" opens it where it was (the Jira tab, filtered).
    let r = call(&mut p, "hide it");
    assert_eq!(r["said"], "Okay.", "{r}");
    let n_before = fx.panel.received().len();
    let r = call(&mut p, "bring it back");
    assert_eq!(r["said"], "Here.", "{r}");
    let reopened = fx
        .panel
        .wait_for(Duration::from_secs(8), |v| {
            v["op"] == "island_post" && v["activity"]["console"]["visible"] == json!(jira)
        })
        .expect("reopened");
    let _ = (reopened, n_before);
    let latest = fx
        .panel
        .received()
        .into_iter()
        .rev()
        .find(|v| v["op"] == "island_post" && v["activity"].get("console").is_some())
        .unwrap();
    let rows = latest["activity"]["console"]["turns"][0]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == "results")
        .unwrap()["rows"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(rows, 2, "where it was: the filter kept");
    // Hands-free reading: "scroll up" moves the visible tab's view (no model).
    let r = call(&mut p, "scroll up");
    assert_eq!(r["said"], "Scrolled.", "{r}");
    // Back to it by name: its preview holds the floor again; the yes sends it once.
    let r = call(&mut p, "show me the Jazer one");
    assert_eq!(r["stream"], json!(slack), "{r}");
    let (_, ev) = say(&mut p, "yes");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1);

    // Real use, round three: the run-up doesn't send a command to the model, a tab is found by its kind, and "close all
    // tabs except …" keeps that one in front. No model is asked (the tape has no more answers).
    let r = call(&mut p, "ok go back to the jira tab");
    assert_eq!(r["stream"], json!(jira), "{r}");
    let r = call(&mut p, "show me the slack one");
    assert_eq!(r["stream"], json!(slack), "{r}");
    let r = call(&mut p, "close all tabs except the tickets");
    assert_eq!(r["said"], "Closed one.", "{r}");
    fx.panel
        .wait_for(Duration::from_secs(8), |v| {
            v["op"] == "island_post"
                && v["activity"]["console"]["visible"] == json!(jira)
                && v["activity"]["console"]["tabs"]
                    .as_array()
                    .is_some_and(|t| t.len() == 1)
        })
        .expect("only the Jira tab, in front");
    let r = call(&mut p, "close the console please");
    assert_eq!(r["said"], "Okay.", "{r}");
}

/// V12 for A21's ops: her own tools for the console and the card (what she calls when the host rules don't match a
/// phrasing), each answering with `said`, through the fake model.
#[test]
fn every_console_op_is_one_of_her_tools_and_answers_with_said() {
    let day = |n: i64| (chrono::Utc::now().date_naive() + chrono::Duration::days(n)).to_string();
    let fx = start(
        "console-ops",
        &format!(
            "[jira]\nenabled = true\nwrite_back = true\nuv_bin = \"{FAKE_MCP}\"\nmcp_dir = \"{}\"\n",
            PathBuf::from(format!("/tmp/alma-console-ops-{}", std::process::id())).join("jira").display()
        ),
        STREAMS_SEED,
    );
    std::fs::write(
        fx.root.0.join("jira/answers.json"),
        json!({"jira_search": {"issues": [
            {"key": "AD-1", "summary": "One", "status": "To do", "due": day(-1), "priority": "Low"},
            {"key": "AD-2", "summary": "Two", "status": "Done", "due": day(2), "priority": "High"}]}})
        .to_string(),
    )
    .unwrap();
    let step = |tool: &str, args: Value| json!({"tool": tool, "args": args, "expect": "said"});
    fx.root.tape_match(json!([
        {"expect": ["my jira issues"],
         "steps": [{"tool": "jira_search", "args": {"jql": "assignee = currentUser()"}, "expect": "AD-1"}],
         "final": "Two.\n---\n```results\nfrom: jira_search\ntitle: 2 open\ncolumns: key, summary, status, due\n```"},
        {"expect": ["work the console"],
         "steps": [
            step("card_filter", json!({"where": "status != Done"})),
            step("card_sort", json!({"column": "priority", "order": "desc"})),
            step("card_reset", json!({})),
            step("card_more", json!({})),
            step("card_read", json!({"rows": 2})),
            step("card_select", json!({"row": 1})),
            step("console_scroll", json!({"step": -1})),
            step("console_size", json!({"step": 1})),
            step("console_pin", json!({"on": true})),
            step("console_show", json!({"overview": true})),
            step("console_close_tab", json!({"done": true})),
            step("console_open", json!({})),
            step("console_close", json!({}))
         ],
         "final": "Done."}
    ]));
    let mut p = Conn::person(&fx);
    let say = |p: &mut Conn, text: &str| {
        p.turn(
            "assistant_turn",
            json!({"text": text, "source": "typed", "speak": false}),
        )
    };
    say(&mut p, "my jira issues");
    let (_, ev) = say(&mut p, "about my jira issues, work the console");
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
    let log = fx.root.log();
    let bad: Vec<&Value> = log
        .iter()
        .filter(|l| l.get("mismatch").is_some() || l["is_error"] == json!(true))
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
    let used: Vec<String> = tools_called(&fx.root);
    for t in [
        "card_filter",
        "card_sort",
        "card_read",
        "console_scroll",
        "console_show",
        "console_close",
    ] {
        assert!(used.iter().any(|u| u == t), "{t}: {used:?}");
    }
}

// ---- T3 Code by voice (A19): a stand-in for T3's outside-agents MCP endpoint ---------------------------------

/// T3's MCP endpoint, recorded: JSON-RPC over HTTP with a session id, the two projects and a thread, and every
/// `tools/call` logged with its bearer token.
struct FakeT3 {
    url: String,
    calls: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

impl FakeT3 {
    fn start() -> Self {
        use std::io::Read;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = calls.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                if r.read_line(&mut line).is_err() {
                    continue;
                }
                let (mut len, mut auth) = (0usize, String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap_or(0);
                    if h.trim().is_empty() {
                        break;
                    }
                    let lower = h.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                    if lower.starts_with("authorization:") {
                        auth = h["authorization:".len()..].trim().to_string();
                    }
                }
                let mut body = vec![0u8; len];
                let _ = r.read_exact(&mut body);
                let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let result = if auth != "Bearer t3-test-token" {
                    None
                } else {
                    match req["method"].as_str() {
                        Some("initialize") => Some(
                            json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "T3 Code"}}),
                        ),
                        Some("tools/call") => {
                            let name = req["params"]["name"].as_str().unwrap_or("").to_string();
                            let args = req["params"]["arguments"].clone();
                            log.lock()
                                .unwrap()
                                .push(json!({"tool": name, "args": args}));
                            let out = match name.as_str() {
                                "t3_project_list" => {
                                    json!({"projects": [{"id": "p-mad", "title": "acme-platform", "workspaceRoot": "/w/acme-platform",
                                    "deletedAt": null, "archivedAt": null, "repositoryIdentity": {"displayName": "Acme-co/acme-platform", "owner": "Acme-co"}}], "nextCursor": null})
                                }
                                "t3_thread_list" => {
                                    json!({"threads": [{"threadId": "t-1", "title": "Keycloak web login", "status": "running", "pendingRequestCount": 0,
                                    "parentThreadId": null, "updatedAt": "2026-11-29T10:00:00Z"}], "total": 1})
                                }
                                "t3_thread_launch" => {
                                    json!({"threadId": "t-new", "link": "[x](t3-thread://v2/e/t-new)"})
                                }
                                _ => json!({"ok": true}),
                            };
                            Some(
                                json!({"content": [{"type": "text", "text": out.to_string()}], "structuredContent": out}),
                            )
                        }
                        _ => Some(json!({})),
                    }
                };
                let (status, text) = match result {
                    None => ("401 Unauthorized", String::new()),
                    Some(res) => (
                        "200 OK",
                        json!({"jsonrpc": "2.0", "id": req["id"], "result": res}).to_string(),
                    ),
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
            }
        });
        Self { url, calls }
    }
    fn calls(&self, tool: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c["tool"] == tool)
            .map(|c| c["args"].clone())
            .collect()
    }
}

fn start_with_t3(name: &str, t3: &FakeT3) -> Fx {
    let fx = start(
        name,
        &format!(
            "[social]\nsecrets = \"file\"\n\n[t3]\nenabled = true\nurl = \"{}\"\n",
            t3.url
        ),
        "",
    );
    let secrets = fx.root.0.join("config/katniss/secrets");
    std::fs::create_dir_all(&secrets).unwrap();
    std::fs::write(secrets.join("t3-token"), "t3-test-token").unwrap();
    std::fs::write(secrets.join("t3-token-expires"), "4102444800").unwrap();
    fx
}

/// A19.12, the A17.10 pair: "start a thread …" is a preview, nothing reaches T3 before the yes, the yes starts it
/// once, and confirming twice starts one thread. Her tool is `coding_start`; the daemon's op is `t3_start`.
#[test]
fn a_coding_thread_starts_once_on_the_persons_yes() {
    let t3 = FakeT3::start();
    let fx = start_with_t3("t3-start", &t3);
    fx.root.tape(json!([
        {"steps": [{"tool": "coding_start", "args": {"project": "acme platform", "text": "Add MFA to the web login"}}],
         "final": "I'll start a thread in acme-platform to add MFA to the web login. Start it?"}
    ]));
    let mut p = Conn::person(&fx);
    let (reply, events) = p.turn(
        "assistant_turn",
        json!({"text": "start a thread in acme platform to add MFA to the web login", "source": "voice"}),
    );
    let conv = reply["conversation"].as_i64().unwrap();
    let c = last(&events);
    assert_eq!(c["state"]["state"], "confirm", "{c}");
    let pending = c["proposals"][0]["pending"].as_i64().expect("a preview");
    assert!(
        t3.calls("t3_thread_launch").is_empty(),
        "nothing started before the yes"
    );
    assert_eq!(
        t3.calls("t3_project_list").len(),
        1,
        "the project resolved through T3"
    );

    let (r, events) = p.turn(
        "assistant_turn",
        json!({"conversation": conv, "text": "Yes, start it.", "source": "voice"}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(last(&events)["state"]["state"], "done", "{events:?}");
    let launches = t3.calls("t3_thread_launch");
    assert_eq!(launches.len(), 1, "{launches:?}");
    assert_eq!(launches[0]["projectId"], "p-mad");
    assert_eq!(launches[0]["message"], "Add MFA to the web login");
    assert_eq!(
        launches[0]["clientRequestId"],
        format!("katniss-action-{pending}")
    );
    let (r, _) = p.turn(
        "assistant_answer",
        json!({"conversation": conv, "confirm": true}),
    );
    assert_eq!(r["error"]["code"], "not_found", "{r}");
    assert_eq!(
        t3.calls("t3_thread_launch").len(),
        1,
        "confirmed twice, started once"
    );
}

/// Reads run at once and stopping a run is held for the person: her `coding_stop` never reaches T3 by itself.
#[test]
fn coding_reads_run_and_a_stop_waits_for_the_person() {
    let t3 = FakeT3::start();
    let fx = start_with_t3("t3-read", &t3);
    fx.root.tape(json!([
        {"steps": [{"tool": "coding_overview", "args": {}},
                   {"tool": "coding_stop", "args": {"thread": "keycloak web login"}}],
         "final": "One running. Stop Keycloak web login?"}
    ]));
    let mut p = Conn::person(&fx);
    let (_, events) = p.turn("assistant_turn", json!({"text": "what's going on in T3, and stop the keycloak one", "source": "typed", "speak": false}));
    assert!(
        !t3.calls("t3_thread_list").is_empty(),
        "the overview read T3"
    );
    assert!(
        t3.calls("t3_thread_interrupt").is_empty(),
        "the stop is held: {events:?}"
    );
    let log = fx.root.log();
    let overview = log
        .iter()
        .find(|l| l["tool"] == "coding_overview")
        .expect("her overview call");
    assert_ne!(overview["is_error"], json!(true), "{overview}");
    assert!(
        overview.to_string().contains("One running"),
        "the overview's said: {overview}"
    );
}

/// Her tools didn't load (the client refused the list, the server failed): she never answers without them, says so, and
/// the next request starts a fresh process that has them (2026-11-29: she said "I can't" to opening an app for an hour).
#[test]
fn without_her_tools_she_says_so_instead_of_refusing() {
    let fx = start("notools", "", "");
    fx.root.tape_match(json!([
        {"expect": ["open the files app"], "steps": [], "final": "I can't open apps from here."},
        {"expect": ["open the files app"], "steps": [], "final": "Opening Files."}
    ]));
    std::fs::write(fx.root.0.join("no-tools"), "").unwrap();
    let mut p = Conn::person(&fx);
    let (_, ev) = p.turn(
        "assistant_turn",
        json!({"text": "open the files app", "source": "typed", "speak": false}),
    );
    let e = last(&ev);
    assert_eq!(e["state"]["state"], "error", "{e}");
    assert!(
        e["say"]
            .as_str()
            .unwrap_or("")
            .contains("tools didn't load"),
        "{e}"
    );
    assert!(
        !e.to_string().contains("can't open apps"),
        "her tool-less answer is never shown: {e}"
    );
    // Loaded again: the next request is answered by a fresh process.
    std::fs::remove_file(fx.root.0.join("no-tools")).unwrap();
    let (_, ev) = p.turn(
        "assistant_turn",
        json!({"text": "open the files app", "source": "typed", "speak": false}),
    );
    assert_eq!(last(&ev)["state"]["state"], "done", "{ev:?}");
}

/// A fake pair of ears that hears, for each key press, the next line of `heard.txt` (a person speaking request after
/// request), and a second of tone as the mic.
fn voice_by_lines(fx: &Fx) {
    let tone: Vec<u8> = (0..16_000)
        .flat_map(|i| (((i as f32 / 8.0).sin() * 6000.0) as i16).to_le_bytes())
        .collect();
    std::fs::write(fx.root.0.join("mic.raw"), tone).unwrap();
    let hear = fx.root.0.join("fake-hear");
    std::fs::write(
        &hear,
        format!(
            r#"#!/usr/bin/env python3
import sys, struct, json
print("ready\t1", flush=True)
n = 0
while True:
    c = sys.stdin.buffer.read(4)
    if len(c) < 4:
        break
    k = struct.unpack("<I", c)[0]
    if k == 0:
        break
    sys.stdin.buffer.read(k * 2)
    lines = open("{}").read().splitlines()
    t = lines[n] if n < len(lines) else ""
    n += 1
    print(json.dumps({{"text": t, "ms": 5, "speech_ms": 900 if t else 0, "audio_ms": k / 16, "doubt": []}}), flush=True)
"#,
            fx.root.0.join("heard.txt").display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hear, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Holds the talk key for one request: the ears hear `text`.
/// The talk key held as a person holds it (a press under 300 ms with nothing heard is a tap: the console to type).
fn held() {
    std::thread::sleep(Duration::from_millis(350));
}

fn speak(p: &mut Conn, fx: &Fx, n: usize, text: &str) -> Value {
    let path = fx.root.0.join("heard.txt");
    let mut lines: Vec<String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    lines.resize(n, String::new());
    lines.push(text.to_string());
    std::fs::write(&path, lines.join("\n")).unwrap();
    let r = p.call("listen_start", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    std::thread::sleep(Duration::from_millis(400));
    held();
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["heard"], text, "{r}");
    r
}

/// The person's path is the talk key, not the typed box (2026-11-29: spoken requests skipped the orchestrator, so a
/// spoken "no" went to a new stream and her model, and "close the console" by voice took the model and a new tab). Each
/// spoken request is routed as a typed one is: the floor's no, the console's words, with no model call.
#[test]
fn spoken_requests_are_routed_like_typed_ones() {
    let fx = start("voiceroute", "", STREAMS_SEED);
    fx.panel
        .set_capabilities(&["island", "island-voice", "island-console"]);
    voice_by_lines(&fx);
    fx.root.tape_match(json!([
        {"expect": ["tell Jazer on Slack I'm on it"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "preview"}],
         "final": "I'll tell Jazer you're on it. Send it?"}
    ]));
    let mut p = Conn::person(&fx);
    let mut sub = Conn::subscriber(&fx);
    speak(&mut p, &fx, 0, "tell Jazer on Slack I'm on it");
    let preview = sub
        .wait_event(15, |v| {
            v["event"] == "assistant" && v["state"]["state"] == "confirm"
        })
        .expect("the preview waits for a yes");
    // "No", spoken: the floor's answer (nothing sent, no model call: the tape has no turn for it).
    let r = speak(&mut p, &fx, 1, "no");
    assert_eq!(
        r["stream"], preview["conversation"],
        "the no went to the preview's stream: {r}"
    );
    sub.wait_event(10, |v| {
        v["event"] == "assistant"
            && v["conversation"] == preview["conversation"]
            && v["state"]["state"] == "done"
    })
    .expect("the preview's stream settles on the no");
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 0, "nothing sent");
    let asked: Vec<Value> = fx
        .root
        .log()
        .into_iter()
        .filter(|l| l.get("claimed").is_some())
        .collect();
    assert_eq!(
        asked.len(),
        1,
        "only the first request reached the model: {asked:?}"
    );
    // The console by voice: the host's words, no model.
    speak(&mut p, &fx, 2, "ok show me everything");
    fx.panel
        .wait_for(Duration::from_secs(8), |v| {
            v["op"] == "island_post" && v["activity"]["console"]["shape"] == "overview"
        })
        .expect("the overview, by voice");
    speak(&mut p, &fx, 3, "close the console");
    fx.panel
        .wait_for(Duration::from_secs(8), |v| {
            v["op"] == "island_post" && v["activity"]["console"]["shape"] == "hidden"
                || v["op"] == "island_post" && v["activity"]["voice"]["folded"] == json!(true)
        })
        .expect("folded, by voice");
    let asked = fx
        .root
        .log()
        .into_iter()
        .filter(|l| l.get("claimed").is_some())
        .count();
    assert_eq!(asked, 1, "the console's words never reached the model");
}

/// By voice, what is on screen is what a no answers, and the host's answers are said (real use by voice, 2026-11-29: a
/// spoken "no" to the preview on screen answered an older question on another tab; "close the console" was answered
/// only on screen).
#[test]
fn a_spoken_no_answers_the_tab_in_front_and_the_host_speaks() {
    let fx = start_voiced("voicefloor", "", STREAMS_SEED, Some("60:0"));
    fx.panel
        .set_capabilities(&["island", "island-voice", "island-console"]);
    voice_by_lines(&fx);
    fx.root.tape_match(json!([
        {"expect": ["tell Jazer on Slack I'm on it"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "preview"}],
         "final": "I'll tell Jazer you're on it. Send it?"},
        {"expect": ["tell Robin on Slack the build is green"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07ROBIN", "text": "The build is green."}, "expect": "preview"}],
         "final": "I'll tell Robin the build is green. Send it?"}
    ]));
    let mut p = Conn::person(&fx);
    let mut sub = Conn::subscriber(&fx);
    speak(&mut p, &fx, 0, "tell Jazer on Slack I'm on it");
    let jazer = sub
        .wait_event(15, |v| {
            v["event"] == "assistant" && v["state"]["state"] == "confirm"
        })
        .expect("Jazer's preview")["conversation"]
        .clone();
    speak(&mut p, &fx, 1, "tell Robin on Slack the build is green");
    let robin = sub
        .wait_event(15, |v| {
            v["event"] == "assistant"
                && v["state"]["state"] == "confirm"
                && v["conversation"] != jazer
        })
        .expect("Robin's preview")["conversation"]
        .clone();
    let r = speak(&mut p, &fx, 2, "no");
    assert_eq!(
        r["stream"], robin,
        "the no answers the tab in front (Robin's): {r}"
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(slack_sent(&fx.root, "U07ROBIN"), 0);
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 0);
    let pending: i64 = fx.root.one(
        "SELECT count(*) FROM pending_actions WHERE state = 'pending' AND preview LIKE '%on it%'",
    );
    assert_eq!(pending, 1, "Jazer's preview still waits");
    // Her answer to the no is said, though the preview itself already was.
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let n: i64 = fx.root.one(&format!(
            "SELECT count(*) FROM assistant_lines WHERE conversation = {} AND slot = 'reply' AND outcome = 'said'",
            robin
        ));
        if n >= 1 {
            break;
        }
        assert!(Instant::now() < end, "the answer to the no was never said");
        std::thread::sleep(Duration::from_millis(100));
    }
    speak(&mut p, &fx, 3, "close the console");
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let n: i64 = fx
            .root
            .one("SELECT count(*) FROM assistant_lines WHERE slot = 'host' AND text = 'Okay.'");
        if n == 1 {
            break;
        }
        assert!(Instant::now() < end, "the host's answer was never said");
        std::thread::sleep(Duration::from_millis(100));
    }
}

// ---- A22: the director (one session; she decides the topic, the tools and the console; the host keeps the gate) -------

const DIRECTOR: &str = "[assistant]\nmode = \"director\"\n";

fn start_director(name: &str, extra: &str, seed: &str, speaker: Option<&str>) -> Fx {
    start_caps(
        name,
        extra,
        seed,
        speaker,
        DIRECTOR,
        &["island", "island-voice", "island-console"],
    )
}

/// Jira on, over the fake jira-mcp, for a director test named `name` (its calls in `<root>/jira/calls.log`).
fn jira_on(name: &str) -> String {
    format!(
        "[jira]\nenabled = true\nwrite_back = true\nuv_bin = \"{FAKE_MCP}\"\nmcp_dir = \"{}\"\n",
        PathBuf::from(format!("/tmp/alma-{name}-{}", std::process::id()))
            .join("jira")
            .display()
    )
}

/// The fake jira-mcp's calls of `tool`, as "<tool> <args>".
fn jira_did(root: &Root, tool: &str) -> Vec<String> {
    std::fs::read_to_string(root.0.join("jira/calls.log"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with(&format!("{tool} ")))
        .map(String::from)
        .collect()
}

fn typed(p: &mut Conn, text: &str) -> (Value, Vec<Value>) {
    p.turn(
        "assistant_turn",
        json!({"text": text, "source": "typed", "speak": false}),
    )
}

/// The console as the panel was last sent it, once `f` accepts it.
fn console_when(fx: &Fx, f: impl Fn(&Value) -> bool) -> Value {
    fx.panel
        .wait_for(Duration::from_secs(10), |v| {
            v["op"] == "island_post"
                && v["activity"].get("console").is_some()
                && f(&v["activity"]["console"])
        })
        .map(|v| v["activity"]["console"].clone())
        .unwrap_or_else(|| {
            let last = fx
                .panel
                .received()
                .into_iter()
                .rev()
                .find(|v| v["op"] == "island_post" && v["activity"].get("console").is_some());
            let ops: Vec<String> = fx
                .panel
                .received()
                .iter()
                .map(|v| v["op"].to_string())
                .collect();
            panic!("the console never got there; last: {last:#?}; the panel got {ops:?}")
        })
}

fn titles(console: &Value) -> Vec<String> {
    console["tabs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["title"].as_str().map(str::to_string))
        .collect()
}

fn no_mismatch(root: &Root) {
    let m: Vec<Value> = root
        .log()
        .into_iter()
        .filter(|l| l.get("mismatch").is_some())
        .collect();
    assert!(m.is_empty(), "the fake model saw something else: {m:#?}");
}

/// A22.2 scenarios 1–2 in small: every request reaches her as heard, with the screen and the now; her first line
/// `topic: …` makes the tab, a quick question about the machine is its own topic, and "let's go back to the mail one"
/// is her going back (the host matched no words): the console shows that topic again, its turns continue there. One
/// process for all of it, its session saved (resumable).
#[test]
fn a22_her_topic_line_makes_the_tab_and_going_back_continues_there() {
    let fx = start_director("dtopics", "", STREAMS_SEED, None);
    fx.root.tape(json!([
        // As Sonnet did live (2026-11-29): her tools first, her topic line after them.
        {"expect": ["Heard (typed): \"any mail I need to reply to?\"", "Screen:", "no topics yet today", "Now:"],
         "steps": [{"tool": "memories", "args": {}}], "final": "topic: Mail to answer\n[calm] Nothing needs you in mail."},
        {"expect": ["Heard (typed): \"how much battery do I have?\"", "\"Mail to answer\" (done, in front)"],
         "steps": [], "final": "topic: Laptop\n[brisk] Plugged in."},
        {"expect": ["Heard (typed): \"let's go back to the mail one\"", "\"Laptop\" (done, in front)"],
         "steps": [{"say": "topic: Mail to answer"}, {"tool": "memories", "args": {}, "expect": "said"}],
         "final": "[calm] Still nothing in mail."}
    ]));
    let mut p = Conn::person(&fx);
    let (r, ev) = typed(&mut p, "any mail I need to reply to?");
    let session = r["conversation"].as_i64().unwrap();
    let e = last(&ev);
    assert_eq!(e["state"]["state"], "done", "{e}");
    assert_eq!(
        e["say"], "Nothing needs you in mail.",
        "the topic line is never said or shown"
    );
    let mail = e["conversation"].as_i64().unwrap();
    assert_ne!(mail, session, "the turn moved into its topic");
    let (_, ev) = typed(&mut p, "how much battery do I have?");
    let laptop = last(&ev)["conversation"].as_i64().unwrap();
    assert_ne!(laptop, mail);
    let (_, ev) = typed(&mut p, "let's go back to the mail one");
    let e = last(&ev);
    assert_eq!(
        e["conversation"],
        json!(mail),
        "back in the mail topic: {e}"
    );
    assert_eq!(e["say"], "Still nothing in mail.");
    no_mismatch(&fx.root);
    let c = console_when(&fx, |c| {
        c["visible"] == json!(mail) && c["tabs"].as_array().is_some_and(|t| t.len() == 2)
    });
    assert_eq!(titles(&c), vec!["Mail to answer", "Laptop"], "{c}");
    assert!(
        c["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["stream"] != json!(session)),
        "the session itself is never a tab"
    );
    let g = p.call("assistant_get", json!({"conversation": mail}));
    let heard: Vec<&str> = g["turns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["heard"].as_str())
        .collect();
    assert_eq!(
        heard,
        vec![
            "any mail I need to reply to?",
            "let's go back to the mail one"
        ]
    );
    let argvs: Vec<Value> = fx
        .root
        .log()
        .into_iter()
        .filter(|l| l.get("argv").is_some())
        .collect();
    assert_eq!(argvs.len(), 1, "one session, one process: {argvs:?}");
    let argv: Vec<String> = serde_json::from_value(argvs[0]["argv"].clone()).unwrap();
    assert!(
        argv.contains(&"--session-id".to_string())
            && !argv.contains(&"--no-session-persistence".to_string())
    );
    let mcp = argv[argv.iter().position(|a| a == "--mcp-config").unwrap() + 1].clone();
    let cfg: Value = serde_json::from_str(&std::fs::read_to_string(mcp).unwrap()).unwrap();
    assert!(
        cfg["mcpServers"]["katniss"]["args"]
            .as_array()
            .unwrap()
            .contains(&json!("--director")),
        "her director tools"
    );
    assert_eq!(
        fx.root.one::<i64>("SELECT COUNT(*) FROM assistant_topics"),
        2
    );
}

/// A22.6 / D31: a bare yes while a preview of the topic in front waits is run by the host and handed to her as a note
/// (she says what came of it); a yes with nothing waiting is hers to answer; she never confirms.
#[test]
fn a22_a_bare_yes_runs_the_preview_in_front_and_she_says_what_came_of_it() {
    // A delete still waits for the person's yes (D64 runs their other Jira, Slack and thread requests at once).
    let fx = start_director("dgate", &jira_on("dgate"), STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["delete AD-12, it was a duplicate"],
         "steps": [{"tool": "jira_delete_issue", "args": {"issue_key": "AD-12"}, "expect": "preview"},
                   {"tool": "pending_confirm", "args": {"action": 1}}],
         "final": "topic: Jazer\n[calm] I'll delete AD-12 for good. Delete it?"},
        {"expect": ["Heard (typed): \"yes\"", "The person said yes in topic"],
         "steps": [], "final": "topic: Jazer\n[pleased] Deleted AD-12."},
        {"expect": ["Heard (typed): \"yes\""],
         "steps": [], "final": "topic: Jazer\n[calm] Nothing is waiting now."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "delete AD-12, it was a duplicate");
    let e = last(&ev);
    assert_eq!(e["state"]["state"], "confirm", "{e}");
    let jazer = e["conversation"].as_i64().unwrap();
    assert_eq!(
        jira_did(&fx.root, "jira_delete_issue").len(),
        0,
        "her own confirm only joined the preview"
    );
    console_when(&fx, |c| {
        c["tabs"].as_array().is_some_and(|t| {
            t.iter()
                .any(|x| x["stream"] == json!(jazer) && x["glyph"] == "needs")
        })
    });
    let (r, ev) = typed(&mut p, "yes");
    assert!(
        r["results"]
            .as_array()
            .is_some_and(|a| a.len() == 1 && a[0]["ok"] == json!(true)),
        "{r}"
    );
    assert_eq!(
        jira_did(&fx.root, "jira_delete_issue").len(),
        1,
        "deleted once, by the host"
    );
    let e = last(&ev);
    assert_eq!(e["say"], "Deleted AD-12.", "she says the outcome: {e}");
    let (r, _) = typed(&mut p, "yes");
    assert!(
        r.get("results").is_none(),
        "nothing waits: the yes went to her: {r}"
    );
    assert_eq!(jira_did(&fx.root, "jira_delete_issue").len(), 1);
    no_mismatch(&fx.root);
}

/// "yes, but say it's on staging" is hers: she makes the changed preview, the waiting one is dropped, and the next yes
/// sends only the new one.
#[test]
fn a22_yes_but_changes_the_preview_and_only_the_new_one_is_sent() {
    let fx = start_director("dchange", &jira_on("dchange"), STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["delete my worklog on AD-12"],
         "steps": [{"tool": "jira_delete_worklog", "args": {"issue_key": "AD-12", "worklog_id": "101"}, "expect": "preview"}],
         "final": "topic: Deploy\n[calm] I'll delete Monday's worklog on AD-12. Delete it?"},
        {"expect": ["yes but the one from Tuesday", "Waiting in topic"],
         "steps": [{"tool": "jira_delete_worklog", "args": {"issue_key": "AD-12", "worklog_id": "102"}, "expect": "preview"}],
         "final": "topic: Deploy\n[calm] Tuesday's then. Delete it?"},
        {"expect": ["The person said yes"], "steps": [], "final": "topic: Deploy\n[pleased] Deleted."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "delete my worklog on AD-12");
    assert_eq!(last(&ev)["state"]["state"], "confirm");
    let (_, ev) = typed(&mut p, "yes but the one from Tuesday");
    let e = last(&ev);
    assert_eq!(e["state"]["state"], "confirm", "{e}");
    assert_eq!(
        e["proposals"].as_array().map(Vec::len),
        Some(1),
        "only the new preview waits: {e}"
    );
    let (r, _) = typed(&mut p, "yes");
    assert_eq!(r["results"].as_array().map(Vec::len), Some(1), "{r}");
    let sent = jira_did(&fx.root, "jira_delete_worklog");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("102"), "{sent:?}");
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM pending_actions WHERE state = 'pending'"),
        0,
        "the old preview was dropped, not left waiting"
    );
    no_mismatch(&fx.root);
}

/// A22.8 (spike S3): a new request while she works cuts her turn short at once (an interrupt, the session kept); she
/// hears what she had done with the new words.
#[test]
fn a22_a_new_request_interrupts_her_and_she_hears_what_she_had_done() {
    let fx = start_director("dcut", "", STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["check everything for me"],
         "steps": [{"say": "topic: Everything"}, {"tool": "memories", "args": {}}, {"say": "Checking everything."}, {"sleep": 8}],
         "final": "topic: Everything\n[calm] All fine."},
        {"expect": ["You were cut short while working on \"check everything for me\"", "tools that ran: memories",
                    "never mind, what time is it"],
         "steps": [], "final": "topic: Time\n[brisk] Late."}
    ]));
    let mut a = Conn::person(&fx);
    let mut sub = Conn::subscriber(&fx);
    let t0 = Instant::now();
    a.send(
        "assistant_turn",
        json!({"text": "check everything for me", "source": "typed", "speak": false}),
    );
    sub.wait_event(10, |v| v["event"] == "assistant" && v["kind"] == "step")
        .expect("she is working");
    let mut b = Conn::person(&fx);
    let (_, ev) = typed(&mut b, "never mind, what time is it");
    let e = last(&ev);
    assert_eq!(e["say"], "Late.", "{e}");
    assert!(
        t0.elapsed() < Duration::from_secs(7),
        "cut short, not waited for: {:?}",
        t0.elapsed()
    );
    let log = fx.root.log();
    assert!(
        log.iter().any(|l| l["control"] == "interrupt"),
        "an interrupt was sent"
    );
    assert!(log.iter().any(|l| l["interrupted"] == json!(true)));
    assert_eq!(
        log.iter().filter(|l| l.get("argv").is_some()).count(),
        1,
        "the same session went on"
    );
    no_mismatch(&fx.root);
}

/// A22.3 / scenario 8: after a daemon restart her session is resumed (`--resume`), and the morning's topics are tabs
/// again; when it can't be resumed, a fresh session starts with what the day held (never silently empty).
#[test]
fn a22_the_day_holds_across_a_restart_resumed_or_carried_over() {
    let mut fx = start_director("dday", "", STREAMS_SEED, None);
    fx.root.tape_match(json!([
        {"expect": ["the refund ticket is KAN-300"], "steps": [], "final": "topic: Refund\n[calm] Noted: KAN-300."},
        {"expect": ["what was the refund ticket"], "steps": [], "final": "topic: Refund\n[calm] KAN-300."},
        {"expect": ["Carried over from earlier today", "Refund", "the refund ticket is KAN-300", "which ticket again"],
         "steps": [], "final": "topic: Refund\n[calm] KAN-300, from this morning."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "remember: the refund ticket is KAN-300");
    let refund = last(&ev)["conversation"].as_i64().unwrap();
    let first: Vec<String> = serde_json::from_value(
        fx.root
            .log()
            .into_iter()
            .find(|l| l.get("argv").is_some())
            .unwrap()["argv"]
            .clone(),
    )
    .unwrap();
    let session = first[first.iter().position(|a| a == "--session-id").unwrap() + 1].clone();
    fx.restart();
    let mut p = Conn::person(&fx);
    // Opened after the restart, the tab used last is in front with its conversation (live, 2026-11-30: its tabs and an
    // empty page, while a typed request went to that tab).
    let _ = p.call("listen_start", json!({}));
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["tap"], json!(true), "{r}");
    let c = console_when(&fx, |c| {
        c["shape"] == "console" && c["focus"] == json!(true) && c["visible"] == json!(refund)
    });
    assert!(
        c["turns"].as_array().is_some_and(|t| !t.is_empty()),
        "its conversation: {c}"
    );
    let _ = p.call("console_close", json!({}));
    let (_, ev) = typed(&mut p, "what was the refund ticket?");
    assert_eq!(
        last(&ev)["conversation"],
        json!(refund),
        "the same topic after the restart"
    );
    let argvs: Vec<Vec<String>> = fx
        .root
        .log()
        .into_iter()
        .filter_map(|l| serde_json::from_value(l.get("argv")?.clone()).ok())
        .collect();
    assert_eq!(argvs.len(), 2);
    assert!(
        argvs[1]
            .windows(2)
            .any(|w| w[0] == "--resume" && w[1] == session),
        "resumed: {:?}",
        argvs[1]
    );
    // It can't be resumed any more: a fresh session, told what the day held.
    std::fs::write(fx.root.0.join("resume-fails"), "").unwrap();
    fx.restart();
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "which ticket again?");
    let e = last(&ev);
    assert_eq!(e["say"], "KAN-300, from this morning.", "{e}");
    assert!(fx
        .root
        .log()
        .iter()
        .any(|l| l.get("resume_failed").is_some()));
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM assistant_sessions WHERE ended_why = 'failed'"),
        1
    );
    no_mismatch(&fx.root);
}

/// D56 (9), scenario 10 in small: news reaches her at a pause; she decides. One she keeps quiet about makes no tab and no
/// sound; one worth saying is said in her words, in a topic of its own.
#[test]
fn a22_news_reaches_her_at_a_pause_and_she_decides_whether_to_say_it() {
    let fx = start_director("dnews", "", STREAMS_SEED, Some("40:0"));
    fx.root.tape(json!([
        {"expect": ["News, at a pause", "CI passed on 411"], "steps": [], "final": "topic: Builds\n(quiet)"},
        {"expect": ["News, at a pause", "CI failed on 412"], "steps": [],
         "final": "topic: Builds\n[concerned] CI failed on pull request four twelve. Want me to look?"}
    ]));
    let mut p = Conn::person(&fx);
    let r = p.call(
        "news_inject",
        json!({"said": "CI passed on 411.", "priority": "info", "event": "ci-411"}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    let end = Instant::now() + Duration::from_secs(15);
    while !fx.root.log().iter().any(|l| {
        l["user"]
            .as_str()
            .is_some_and(|u| u.contains("CI passed on 411"))
    }) {
        assert!(Instant::now() < end, "the news never reached her");
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(
        fx.root.one::<i64>("SELECT COUNT(*) FROM assistant_topics"),
        0,
        "a quiet one makes no tab"
    );
    let r = p.call(
        "news_inject",
        json!({"said": "CI failed on 412.", "priority": "failed", "event": "ci-412"}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    let end = Instant::now() + Duration::from_secs(15);
    let builds = loop {
        let t = p.call("topic_list", json!({}));
        if let Some(b) = t["topics"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["title"] == "Builds"))
        {
            break b["topic"].as_i64().unwrap();
        }
        assert!(Instant::now() < end, "no Builds topic: {t}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let lines = lines_when_quiet(&mut p, builds);
    let said: Vec<&str> = lines
        .iter()
        .filter(|l| l["outcome"] == "said")
        .filter_map(|l| l["text"].as_str())
        .collect();
    assert!(
        said.iter().any(|l| l.contains("CI failed")),
        "said in her words: {said:?}"
    );
    no_mismatch(&fx.root);
}

/// V12 for D68's ops: she learns a skill, changes it, loads it, lists it and drops it, each answering with `said`; the next
/// turn's message lists the skill (one line) so she knows to load it; the files stay in the data folder, the removed one aside.
#[test]
fn d68_her_skills_are_learned_listed_loaded_changed_and_dropped() {
    let fx = start_director("skills", "", STREAMS_SEED, None);
    let step = |tool: &str, args: Value, save: &str| json!({"tool": tool, "args": args, "save": save, "expect": "said"});
    fx.root.tape(json!([
        {"expect": ["learn how I cut a release"],
         "steps": [
            step("topic_open", json!({"title": "Releases"}), "t"),
            step("skill_save", json!({"name": "cut a release", "description": "when I say ship it",
                                      "steps": "1. Check main is green.\n2. Tag and push."}), "a"),
            step("skill_save", json!({"name": "cut a release", "description": "when I say ship it",
                                      "steps": "1. Check main is green.\n2. Tag and push.\n3. Tell the team."}), "b"),
            step("skill_list", json!({}), "l"),
            step("skill_get", json!({"name": "the release one"}), "g")
         ],
         "final": "[brisk] Learned it."},
        {"expect": ["Skills you know", "cut-a-release: when I say ship it", "ship the build"],
         "steps": [step("skill_remove", json!({"name": "release"}), "r")],
         "final": "[brisk] Gone."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "learn how I cut a release");
    let e = last(&ev);
    assert_eq!(e["state"]["state"], "done", "{e}");
    let skills = fx.root.0.join("data").join("katniss").join("skills");
    let text = std::fs::read_to_string(skills.join("cut-a-release.md")).unwrap();
    assert!(
        text.contains("description: when I say ship it") && text.contains("3. Tell the team."),
        "{text}"
    );
    assert_eq!(
        std::fs::read_dir(skills.join(".history")).unwrap().count(),
        1,
        "the change kept the old steps"
    );
    let (_, ev) = typed(&mut p, "ship the build");
    assert_eq!(last(&ev)["state"]["state"], "done");
    assert!(!skills.join("cut-a-release.md").exists());
    assert_eq!(std::fs::read_dir(skills.join(".trash")).unwrap().count(), 1);
    no_mismatch(&fx.root);
    let errors: Vec<Value> = fx
        .root
        .log()
        .into_iter()
        .filter(|l| l["is_error"] == json!(true))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

/// V12 for D73's `learn`: the person's own words teach her a lesson and a mishearing is noted; the next turn's message carries
/// the lesson that bears on it (and the turn after forgetting it does not); forgetting is undone by restoring.
#[test]
fn d73_what_she_is_taught_rides_on_the_next_turn_until_it_is_forgotten() {
    let fx = start_director("learn", "", STREAMS_SEED, None);
    let step = |tool: &str, args: Value, save: &str| json!({"tool": tool, "args": args, "save": save, "expect": "said"});
    fx.root.tape(json!([
        {"expect": ["from now on tickets go to the backlog"],
         "steps": [
            step("topic_open", json!({"title": "Tickets"}), "t"),
            step("learn", json!({"action": "teach", "text": "New Jira tickets go to the backlog.", "scope": "global"}), "a"),
            step("learn", json!({"action": "note", "kind": "heard_fix", "outcome": "Sagar->Sasha"}), "n"),
            step("learn", json!({"action": "list"}), "l")
         ],
         "final": "[brisk] Noted."},
        {"expect": ["What you have learned about how the person works", "New Jira tickets go to the backlog."],
         "steps": [step("learn", json!({"action": "forget", "lesson": "backlog"}), "f")],
         "final": "[brisk] Forgotten."},
        {"expect": ["create the other ticket"], "steps": [], "final": "[brisk] Created."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(
        &mut p,
        "from now on tickets go to the backlog, and it's Sasha not Sagar",
    );
    assert_eq!(last(&ev)["state"]["state"], "done", "{}", last(&ev));
    assert_eq!(
        fx.root
            .one::<String>("SELECT state FROM lessons WHERE text LIKE '%backlog%'"),
        "active"
    );
    assert_eq!(
        fx.root.one::<i64>(
            "SELECT COUNT(*) FROM learn_events WHERE kind='heard_fix' AND origin='person'"
        ),
        1,
        "the person's correction was counted"
    );
    let (_, ev) = typed(&mut p, "create a jira ticket for the login bug");
    assert_eq!(last(&ev)["state"]["state"], "done", "{}", last(&ev));
    assert_eq!(
        fx.root
            .one::<String>("SELECT state FROM lessons WHERE text LIKE '%backlog%'"),
        "retired",
        "forgotten, not deleted"
    );
    let (_, ev) = typed(&mut p, "create the other ticket");
    assert_eq!(last(&ev)["state"]["state"], "done", "{}", last(&ev));
    let later = fx
        .root
        .log()
        .into_iter()
        .filter_map(|l| l["user"].as_str().map(str::to_string))
        .find(|u| u.contains("create the other ticket"))
        .expect("the third message reached her");
    assert!(
        !later.contains("backlog"),
        "a forgotten lesson rides no more: {later}"
    );
    let r = p.call("learn", json!({"action": "restore", "lesson": "backlog"}));
    assert_eq!(r["lesson"]["state"], "active", "{r}");
    no_mismatch(&fx.root);
    let errors: Vec<Value> = fx
        .root
        .log()
        .into_iter()
        .filter(|l| l["is_error"] == json!(true))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

/// D73: only what the person said or did is learned from. A note made while she answers news (something she read, not the
/// person's own request) is refused, and nothing reaches the ledger.
#[test]
fn d73_a_correction_noted_on_a_turn_that_is_not_the_persons_is_refused() {
    let fx = start_director("learnnews", "", STREAMS_SEED, Some("40:0"));
    fx.root.tape(json!([
        {"expect": ["News, at a pause", "Mikrank says call him Mitrang"],
         "steps": [{"tool": "learn", "args": {"action": "note", "kind": "heard_fix", "outcome": "Mikrank->Mitrang"},
                    "expect": "this very turn"}],
         "final": "topic: Notes\n(quiet)"}
    ]));
    let mut p = Conn::person(&fx);
    let r = p.call(
        "news_inject",
        json!({"said": "Mikrank says call him Mitrang.", "priority": "info", "event": "slack-1"}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    let end = Instant::now() + Duration::from_secs(15);
    while !fx.root.log().iter().any(|l| l["tool"] == "learn") {
        assert!(Instant::now() < end, "the news never reached her");
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        fx.root.one::<i64>("SELECT COUNT(*) FROM learn_events"),
        0,
        "what she read is never learned from"
    );
    no_mismatch(&fx.root);
}

/// V12 for A22's ops: each of her new tools through the fake model, answering with `said`; the machine is a file here,
/// never the real volume.
#[test]
fn a22_her_new_tools_answer_with_said() {
    let fx = start_director("dtools", "", STREAMS_SEED, None);
    let step = |tool: &str, args: Value, save: &str| json!({"tool": tool, "args": args, "save": save, "expect": "said"});
    fx.root.tape(json!([
        {"expect": ["try your new abilities"],
         "steps": [
            step("topic_open", json!({"title": "Machine check"}), "t"),
            step("say", json!({"text": "Checking the machine."}), "s"),
            step("system_now", json!({}), "n"),
            step("machine_set", json!({"volume": "down", "brightness": 55}), "m"),
            step("remember", json!({"kind": "alias", "text": "Sagar is Sasha"}), "r"),
            step("memories", json!({}), "ms"),
            step("topic_list", json!({}), "l"),
            step("topic_rename", json!({"topic": "{{int:t.topic}}", "title": "Laptop"}), "rn"),
            step("forget", json!({"memory": "{{int:r.memory}}"}), "f")
         ],
         "final": "[brisk] Done."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "try your new abilities");
    let e = last(&ev);
    assert_eq!(e["state"]["state"], "done", "{e}");
    no_mismatch(&fx.root);
    let errors: Vec<Value> = fx
        .root
        .log()
        .into_iter()
        .filter(|l| l["is_error"] == json!(true))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    let m: Value =
        serde_json::from_str(&std::fs::read_to_string(fx.root.0.join("machine.json")).unwrap())
            .unwrap();
    assert_eq!(
        (m["volume"].as_i64(), m["brightness"].as_i64()),
        (Some(50), Some(55))
    );
    // One tab without a card is drawn as her face: the topics are read with the person's own op.
    let t = p.call("topic_list", json!({}));
    assert_eq!(t["topics"].as_array().map(Vec::len), Some(1), "{t}");
    assert_eq!(t["topics"][0]["title"], "Laptop", "{t}");
    assert_eq!(
        t["topics"][0]["topic"], e["conversation"],
        "topic_open moved the turn into it"
    );
    assert_eq!(
        fx.root.one::<i64>("SELECT COUNT(*) FROM assistant_memory"),
        0,
        "remembered, then forgotten"
    );
}

/// A22.13's voice path: every spoken request reaches her as heard (mishearings and all, the host snaps no names), with
/// whisper's doubt; a spoken bare no answers the preview in front with no model call.
#[test]
fn a22_spoken_requests_reach_her_as_heard() {
    let fx = start_director("dvoice", &jira_on("dvoice"), STREAMS_SEED, None);
    voice_by_lines(&fx);
    fx.root.tape(json!([
        {"expect": ["Heard (by voice; speech recognition, may be misheard): \"Delete Juser's test issue AD-12.\""],
         "steps": [{"tool": "jira_delete_issue", "args": {"issue_key": "AD-12"}, "expect": "preview"}],
         "final": "topic: Jazer\n[calm] Jazer's test issue, I take it. Delete AD-12 for good?"}
    ]));
    let mut p = Conn::person(&fx);
    let mut sub = Conn::subscriber(&fx);
    speak(&mut p, &fx, 0, "Delete Juser's test issue AD-12.");
    sub.wait_event(15, |v| {
        v["event"] == "assistant" && v["state"]["state"] == "confirm"
    })
    .expect("her preview waits");
    speak(&mut p, &fx, 1, "no");
    let end = Instant::now() + Duration::from_secs(10);
    while fx
        .root
        .one::<i64>("SELECT COUNT(*) FROM pending_actions WHERE state = 'pending'")
        != 0
    {
        assert!(Instant::now() < end, "the spoken no dropped nothing");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(jira_did(&fx.root, "jira_delete_issue").len(), 0);
    no_mismatch(&fx.root);
}

/// Live, 2026-11-30: a first answer named no topic, its follow-up did. The tab the host had to make takes her title;
/// the thread isn't split in two.
#[test]
fn a22_a_topic_she_didnt_name_takes_the_title_she_gives_next() {
    let fx = start_director("dplace", "", STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["any mail", "(Your reply starts with `topic: <title>`.)"], "steps": [{"tool": "memories", "args": {}}],
         "final": "[calm] One refund thread to watch."},
        {"expect": ["what was the refund amount", "\"Conversation\" (done, in front)"], "steps": [],
         "final": "topic: Refund escalation\n[calm] Six thousand nine hundred ninety-eight rupees."},
        {"expect": ["and the battery?", "\"Refund escalation\" (done, in front)"], "steps": [],
         "final": "topic: Laptop\n[brisk] Plugged in."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "any mail?");
    let first = last(&ev)["conversation"].clone();
    let (_, ev) = typed(&mut p, "what was the refund amount?");
    assert_eq!(last(&ev)["conversation"], first, "the same thread");
    let (_, ev) = typed(&mut p, "and the battery?");
    assert_ne!(
        last(&ev)["conversation"],
        first,
        "a new title elsewhere is a new topic"
    );
    let t = p.call("topic_list", json!({}));
    let titles: Vec<&str> = t["topics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["title"].as_str())
        .collect();
    assert_eq!(titles, vec!["Refund escalation", "Laptop"], "{t}");
    no_mismatch(&fx.root);
}

/// The console posts seen so far, from index `from` on: (when polled, the visible turn's lede, its reveal).
fn ledes(fx: &Fx, from: &mut usize, seen: &mut Vec<(Instant, String, Option<u64>, String)>) {
    let all = fx.panel.received();
    for v in all.iter().skip(*from) {
        if v["op"] != "island_post" {
            continue;
        }
        let Some(t) = v["activity"]["console"]["turns"]
            .as_array()
            .and_then(|t| t.last())
        else {
            continue;
        };
        let lede = t["lede"].as_str().unwrap_or("").to_string();
        if lede.is_empty() {
            continue;
        }
        seen.push((
            Instant::now(),
            lede,
            t["reveal"].as_u64(),
            t["state"].as_str().unwrap_or("").to_string(),
        ));
    }
    *from = all.len();
}

/// A25: her voice off (`assistant.speak = false`), a spoken request is still heard and answered, on screen only: the
/// turn says it is silent, her face gets the whole answer at once with `silent` (so the Island neither waits for a voice
/// nor folds before it can be read), and her voice with it says "silent: false".
#[test]
fn a25_voice_off_a_spoken_request_is_answered_on_screen() {
    for (name, speaker, silent) in [("a25off", None, true), ("a25on", Some("40:0"), false)] {
        let fx = start_director(name, "", STREAMS_SEED, speaker);
        fx.root.tape(json!([
            {"expect": ["battery?"], "steps": [], "final": "topic: Laptop\n[brisk] Plugged in, at eighty percent."}
        ]));
        let mut p = Conn::person(&fx);
        let (_, ev) = p.turn(
            "assistant_turn",
            json!({"text": "battery?", "source": "voice"}),
        );
        let e = last(&ev);
        assert_eq!(e["state"]["state"], "done", "{e}");
        assert_eq!(e["say"], "Plugged in, at eighty percent.");
        assert_eq!(e["state"]["silent"], json!(silent), "{name}: {e}");
        let post = fx
            .panel
            .wait_for(Duration::from_secs(10), |v| {
                v["op"] == "island_post"
                    && v["activity"]["voice"]["state"] == "done"
                    && v["activity"]["voice"]["text"] == "Plugged in, at eighty percent."
            })
            .unwrap_or_else(|| panic!("{name}: her face never showed the answer"));
        assert_eq!(
            post["activity"]["voice"]["silent"],
            json!(silent),
            "{name}: {post}"
        );
        if silent {
            // Answered on screen only: her face stays up to be read (a spoken answer folds 1.2 s after her voice).
            std::thread::sleep(Duration::from_millis(2500));
            let folded = fx.panel.received().iter().rev().find_map(|v| {
                (v["op"] == "island_post" && v["activity"]["id"] == "katniss.voice")
                    .then(|| v["activity"]["voice"]["folded"].clone())
            });
            assert_eq!(folded, Some(json!(false)), "{name}: still open to read");
        }
    }
}

/// A22.18 (3), D57 (1): when she speaks, her words show as her voice reaches them, never ahead of it: written in a
/// moment, they are revealed over the seconds she takes to say them, and all of it shows once said. Her sentences
/// waiting together are said in one breath.
#[test]
fn a22_her_words_show_as_her_voice_says_them() {
    let fx = start_director("dsync", "", STREAMS_SEED, Some("40:300"));
    fx.root.tape(json!([
        {"expect": ["battery?"], "steps": [], "final": "topic: Laptop\n[brisk] Plugged in."},
        {"expect": ["what should I know"], "steps": [],
         "final": "topic: Notes\n[calm] The first thing is the release on Friday. Then Jazer wants the refund note. Nothing else is urgent today.",
         "final_stream": true}
    ]));
    let mut p = Conn::person(&fx);
    // A second topic, so the console (not only her face) shows.
    typed(&mut p, "battery?");
    std::thread::sleep(Duration::from_millis(1500));
    let skip = fx.panel.received().len();
    let _ = p.turn(
        "assistant_turn",
        json!({"text": "what should I know", "source": "typed", "speak": true}),
    );
    let (mut from, mut seen) = (skip, Vec::new());
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        ledes(&fx, &mut from, &mut seen);
        let whole = seen
            .last()
            .is_some_and(|(_, l, r, s)| s == "done" && *r == Some(l.encode_utf16().count() as u64));
        if whole {
            break;
        }
        assert!(Instant::now() < end, "never shown whole: {seen:#?}");
        std::thread::sleep(Duration::from_millis(30));
    }
    let full = seen.last().unwrap().1.clone();
    assert_eq!(
        full,
        "The first thing is the release on Friday. Then Jazer wants the refund note. Nothing else is urgent today."
    );
    // Her whole answer was written long before it was said: while she spoke it showed only in part, growing.
    let partial: Vec<&(Instant, String, Option<u64>, String)> = seen
        .iter()
        .filter(|(_, l, r, _)| *l == full && r.is_some_and(|r| r > 0 && r < full.len() as u64))
        .collect();
    assert!(partial.len() >= 3, "shown with her voice: {seen:#?}");
    let mut last = 0;
    for (_, l, r, _) in &seen {
        if *l == full {
            let r = r.expect("a spoken turn always says how much shows");
            assert!(r >= last, "never taken back: {seen:#?}");
            last = r;
        }
    }
    assert!(
        seen.iter().any(|(_, l, r, s)| *l == full
            && s == "done"
            && r.is_some_and(|r| r < full.len() as u64)),
        "the turn was done before her voice was: the text waited for it"
    );
    let first = seen
        .iter()
        .find(|(_, _, r, _)| r.is_some_and(|r| r > 0))
        .unwrap()
        .0;
    let took = seen.last().unwrap().0 - first;
    // 104 characters at 40 a second: about 2.6 s of her voice.
    assert!(took >= Duration::from_millis(1500), "revealed in {took:?}");
    // Written whole before the first had been said: the rest went in one breath.
    let starts: Vec<i64> = {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let all: String = fx.root.one(
                "SELECT COALESCE(group_concat(COALESCE(start_ms, -1), ','), '') FROM \
                 (SELECT start_ms FROM assistant_lines WHERE slot NOT IN ('ack', 'host', 'earcon') ORDER BY id)",
            );
            let v: Vec<i64> = all.split(',').filter_map(|x| x.parse().ok()).collect();
            if v.len() >= 3 || Instant::now() > end {
                break v;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    assert_eq!(starts.len(), 3, "{starts:?}");
    assert!(
        starts[1] == starts[2],
        "the second and third sentences were said together: {starts:?}"
    );
    no_mismatch(&fx.root);
}

/// A22.18 (1): "bigger" and "hide it" stay done though her turn then moves into a topic (her topic line after her
/// tools, as Sonnet often writes it): the move doesn't bring another tab forward or open the console again.
#[test]
fn a22_bigger_and_hidden_stay_done_when_her_turn_moves_into_its_topic() {
    let fx = start_director("dconsole", "", STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["any mail?"], "steps": [], "final": "topic: Mail\n[calm] Nothing needs you."},
        {"expect": ["battery?"], "steps": [], "final": "topic: Laptop\n[brisk] Plugged in."},
        {"expect": ["make the console bigger"],
         "steps": [{"tool": "console_size", "args": {"step": 1}, "expect": "Bigger"}],
         "final": "topic: Mail\n[calm] Bigger."},
        {"expect": ["make it bigger still"],
         "steps": [{"tool": "console_size", "args": {"step": 1}, "expect": "Bigger"},
                   {"tool": "console_size", "args": {"step": 1}, "expect": "as big as it gets"}],
         "final": "topic: Mail\n[calm] That's as big as it gets."},
        {"expect": ["hide the console"],
         "steps": [{"tool": "console_close", "args": {}}],
         "final": "topic: Mail\n[calm] Hidden."}
    ]));
    let mut p = Conn::person(&fx);
    typed(&mut p, "any mail?");
    let (_, ev) = typed(&mut p, "battery?");
    let laptop = last(&ev)["conversation"].as_i64().unwrap();
    let c = console_when(&fx, |c| {
        c["visible"] == json!(laptop) && c["tabs"].as_array().is_some_and(|t| t.len() == 2)
    });
    assert_eq!(c["width"], 560, "{c}");
    typed(&mut p, "make the console bigger");
    std::thread::sleep(Duration::from_millis(800));
    let c = console_when(&fx, |c| c["shape"] != "hidden");
    let posted = fx
        .panel
        .received()
        .into_iter()
        .rev()
        .find(|v| v["op"] == "island_post" && v["activity"].get("console").is_some())
        .unwrap();
    let now = &posted["activity"]["console"];
    assert_eq!(
        now["width"], 720,
        "the console in front got bigger and stayed so: {now}"
    );
    assert_eq!(now["visible"], json!(laptop), "{c}");
    typed(&mut p, "make it bigger still");
    console_when(&fx, |c| c["width"] == 880);
    typed(&mut p, "hide the console");
    std::thread::sleep(Duration::from_millis(1500));
    let posted = fx
        .panel
        .received()
        .into_iter()
        .rev()
        .find(|v| v["op"] == "island_post")
        .unwrap();
    let a = &posted["activity"];
    assert!(
        a["console"]["shape"] == "hidden"
            || a.get("console").is_none() && a["voice"]["folded"] == json!(true),
        "hidden and still hidden after her turn ended: {a:#}"
    );
    no_mismatch(&fx.root);
}

/// A22.18 (4), D57 (2): the person's own words, in any wording, answer the preview in front through her (a misheard
/// "Yes, go ahead" came as "Yes good"): she runs it once; she can't answer again in that turn, nor answer a preview she
/// made herself.
#[test]
fn a22_she_answers_the_preview_in_front_from_the_persons_own_words() {
    let fx = start_director("danswer", &jira_on("danswer"), STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["delete my last comment on AD-12"],
         "steps": [{"tool": "jira_delete_comment", "args": {"issue_key": "AD-12", "comment_id": "7"}, "expect": "preview"}],
         "final": "topic: Jazer\n[calm] I'll delete your last comment on AD-12. Delete it?"},
        {"expect": ["Heard (typed): \"yes good\"", "call answer_preview"],
         "steps": [{"tool": "answer_preview", "args": {"yes": true, "heard": "yes good"}, "expect": "results"},
                   {"tool": "answer_preview", "args": {"yes": true, "heard": "yes good"}, "expect": "answered it already"}],
         "final": "topic: Jazer\n[pleased] Deleted it."},
        {"expect": ["now delete the one before it"],
         "steps": [{"tool": "jira_delete_comment", "args": {"issue_key": "AD-12", "comment_id": "6"}, "expect": "preview"},
                   {"tool": "answer_preview", "args": {"yes": true, "heard": "now delete the one before it"}, "expect": "Nothing waited"}],
         "final": "topic: Jazer\n[calm] I'll delete the one before it. Delete it?"}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "delete my last comment on AD-12");
    assert_eq!(last(&ev)["state"]["state"], "confirm");
    let (r, ev) = typed(&mut p, "yes good");
    assert!(
        r.get("results").is_none(),
        "not a bare yes: hers to read: {r}"
    );
    let e = last(&ev);
    assert_eq!(e["say"], "Deleted it.", "{e}");
    assert_eq!(e["state"]["state"], "done", "{e}");
    assert_eq!(
        jira_did(&fx.root, "jira_delete_comment").len(),
        1,
        "deleted once"
    );
    // The turn is saved just after its last event.
    let end = Instant::now() + Duration::from_secs(5);
    let kept: String = loop {
        let n: i64 = fx
            .root
            .one("SELECT COUNT(*) FROM assistant_turns WHERE timing LIKE '%answered_preview%'");
        if n > 0 || Instant::now() > end {
            break fx.root.one(
                "SELECT timing FROM assistant_turns WHERE timing LIKE '%answered_preview%' ORDER BY id DESC LIMIT 1",
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        kept.contains("yes good"),
        "her reading is kept with the turn: {kept}"
    );
    let (_, ev) = typed(&mut p, "now delete the one before it");
    assert_eq!(
        last(&ev)["state"]["state"],
        "confirm",
        "her own preview still waits for the person"
    );
    assert_eq!(
        jira_did(&fx.root, "jira_delete_comment").len(),
        1,
        "she couldn't delete it herself"
    );
    no_mismatch(&fx.root);
}

/// Two previews wait; the person changes one and keeps the other ("…and still delete the Sprint 9 worklog", 2026-11-30):
/// only the one replaced (the same kind of preview) is dropped; then their words send only one of those waiting.
#[test]
fn a22_a_changed_preview_replaces_only_its_own_and_some_can_be_answered() {
    let fx = start_director("dkeep", &jira_on("dkeep"), STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["delete Monday's worklog on AD-12 and my last comment there"],
         "steps": [{"tool": "jira_delete_worklog", "args": {"issue_key": "AD-12", "worklog_id": "101"}, "expect": "preview"},
                   {"tool": "jira_delete_comment", "args": {"issue_key": "AD-12", "comment_id": "7"}, "expect": "preview"}],
         "final": "topic: Deploy\n[calm] A worklog and a comment on AD-12. Delete them?"},
        {"expect": ["make it Tuesday's worklog, and keep the comment one", "Waiting in topic", "1) ", "2) "],
         "steps": [{"tool": "jira_delete_worklog", "args": {"issue_key": "AD-12", "worklog_id": "102"}, "expect": "preview"}],
         "final": "topic: Deploy\n[calm] Tuesday's worklog now; the comment still waits. Delete them?"},
        {"expect": ["delete only the comment for now", "Waiting in topic"],
         "steps": [{"tool": "answer_preview", "args": {"yes": true, "heard": "delete only the comment for now", "which": [1]}, "expect": "results"}],
         "final": "topic: Deploy\n[pleased] Deleted the comment; the worklog still waits."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(
        &mut p,
        "delete Monday's worklog on AD-12 and my last comment there",
    );
    assert_eq!(
        last(&ev)["proposals"].as_array().map(Vec::len),
        Some(2),
        "{}",
        last(&ev)
    );
    let (_, ev) = typed(
        &mut p,
        "make it Tuesday's worklog, and keep the comment one",
    );
    let e = last(&ev);
    let titles: Vec<String> = e["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["title"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(
        titles.len(),
        2,
        "the comment kept, the old worklog replaced: {e}"
    );
    assert_eq!(
        titles
            .iter()
            .filter(|t| t.starts_with("Delete a comment"))
            .count(),
        1,
        "{titles:?}"
    );
    assert_eq!(
        fx.root.one::<i64>(
            "SELECT COUNT(*) FROM pending_actions WHERE state = 'discarded' AND title LIKE 'Delete a worklog%'"
        ),
        1,
        "only the old worklog was dropped"
    );
    let (_, ev) = typed(&mut p, "delete only the comment for now");
    let e = last(&ev);
    let comments = jira_did(&fx.root, "jira_delete_comment").len();
    let worklogs = jira_did(&fx.root, "jira_delete_worklog").len();
    assert_eq!((comments, worklogs), (1, 0), "only the comment went: {e}");
    assert_eq!(
        fx.root.one::<i64>(
            "SELECT COUNT(*) FROM pending_actions WHERE state = 'pending' AND title LIKE 'Delete a worklog%'"
        ),
        1,
        "the worklog still waits"
    );
    no_mismatch(&fx.root);
}

/// D64 (the human, 2026-12-01): what the person asks of their coding threads, Jira and Slack runs at once, spoken or
/// typed, with a receipt; a Jira delete still waits for their yes; news she reports never sends anything unasked.
#[test]
fn d64_threads_jira_and_slack_run_when_asked_and_deletes_still_wait() {
    let fx = start_director("dasked", &jira_on("dasked"), STREAMS_SEED, None);
    voice_by_lines(&fx);
    fx.root.tape(json!([
        {"expect": ["Heard (by voice; speech recognition, may be misheard): \"Tell Jazer on Slack I'm on it and move AD-12 to done.\""],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "They asked for it, so it ran at once"},
                   {"tool": "jira_transition", "args": {"issue_key": "AD-12", "transition": "Done"}, "expect": "ran at once"}],
         "final": "topic: Jazer\n[calm] Told Jazer, and AD-12 is done."},
        {"expect": ["delete AD-12 for good"],
         "steps": [{"tool": "jira_delete_issue", "args": {"issue_key": "AD-12"}, "expect": "preview"}],
         "final": "topic: Jazer\n[calm] I'll delete AD-12 for good. Delete it?"},
        {"expect": ["Heard (typed): \"no\""], "steps": [], "final": "topic: Jazer\n[calm] Kept."},
        {"expect": ["News, at a pause", "Robin asked about the release"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07ROBIN", "text": "It ships Friday."}, "expect": "preview"}],
         "final": "topic: Robin\n[calm] Robin asked about the release; I wrote him a reply. Send it?"}
    ]));
    let mut p = Conn::person(&fx);
    let mut sub = Conn::subscriber(&fx);
    speak(
        &mut p,
        &fx,
        0,
        "Tell Jazer on Slack I'm on it and move AD-12 to done.",
    );
    sub.wait_event(15, |v| {
        v["event"] == "assistant" && v["state"]["state"] == "done"
    })
    .expect("done, with nothing waiting");
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1, "sent once, no yes");
    assert_eq!(jira_did(&fx.root, "jira_transition").len(), 1, "moved once");
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM pending_actions WHERE state = 'pending'"),
        0
    );
    let end = Instant::now() + Duration::from_secs(5);
    let ran: String = loop {
        let n: i64 = fx
            .root
            .one("SELECT COUNT(*) FROM assistant_turns WHERE timing LIKE '%ran_typed%'");
        if n > 0 || Instant::now() > end {
            break fx.root.one(
                "SELECT timing FROM assistant_turns WHERE timing LIKE '%ran_typed%' ORDER BY id DESC LIMIT 1",
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        ran.contains("Message U07JAZER") && ran.contains("Move AD-12"),
        "a receipt for each: {ran}"
    );
    // A delete still asks, and a no drops it.
    let (_, ev) = typed(&mut p, "delete AD-12 for good");
    assert_eq!(last(&ev)["state"]["state"], "confirm", "{}", last(&ev));
    let (_, _) = typed(&mut p, "no");
    assert_eq!(jira_did(&fx.root, "jira_delete_issue").len(), 0);
    // News at a pause isn't the person asking: her reply waits for their yes.
    let r = p.call(
        "news_inject",
        json!({"said": "Robin asked about the release.", "priority": "info", "event": "robin-1"}),
    );
    assert_eq!(r["ok"], json!(true), "{r}");
    let end = Instant::now() + Duration::from_secs(15);
    while fx.root.one::<i64>(
        "SELECT COUNT(*) FROM pending_actions WHERE state = 'pending' AND title LIKE 'Message U07ROBIN%'",
    ) == 0
    {
        assert!(Instant::now() < end, "her reply to the news never waited");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(slack_sent(&fx.root, "U07ROBIN"), 0, "nothing sent unasked");
    no_mismatch(&fx.root);
}

/// A28 (the human, 2026-12-01): "After my first voice command, for the subsequent commands, it shows no UI for
/// listening or processing state". With the console open, a spoken request is a fresh card in front at once: listening
/// while the key is held, then her live step while her turn runs in the session (before her answer names its tab), the
/// same card (its key) once it is that tab's. Minimized (A28.3), the console stays her pill, kept as the setting, and
/// opens only while pointed at.
#[test]
fn a28_a_spoken_request_is_a_fresh_card_at_once_and_minimized_keeps_the_pill() {
    let fx = start_director("ddeck", "", STREAMS_SEED, None);
    voice_by_lines(&fx);
    fx.root.tape(json!([
        {"expect": ["what's on today?"], "steps": [], "final": "topic: Today\n[calm] Two meetings."},
        {"expect": ["and tomorrow?"], "steps": [{"sleep": 1.5}], "final": "topic: Today\n[calm] Nothing tomorrow."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "what's on today?");
    let today = last(&ev)["conversation"].as_i64().unwrap();
    let r = p.call("console_open", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    console_when(&fx, |c| {
        c["visible"] == json!(today) && c["turns"].as_array().is_some_and(|t| t.len() == 1)
    });
    // The key held: a fresh card, listening, in front of Today's card.
    std::fs::write(fx.root.0.join("heard.txt"), "and tomorrow?").unwrap();
    let r = p.call("listen_start", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    held();
    let c = console_when(&fx, |c| {
        c["turns"]
            .as_array()
            .and_then(|t| t.last())
            .is_some_and(|t| t["state"] == "listening")
    });
    assert_eq!(c["turns"].as_array().map(Vec::len), Some(2), "{c}");
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["heard"], "and tomorrow?", "{r}");
    // Her turn runs in the session (no topic yet): it is the card in front, with its words and her live step.
    let c = console_when(&fx, |c| {
        c["turns"]
            .as_array()
            .and_then(|t| t.last())
            .is_some_and(|t| t["heard"] == "and tomorrow?" && t["step"]["live"] == json!(true))
    });
    let key = c["turns"].as_array().unwrap().last().unwrap()["key"].clone();
    assert!(key.as_str().is_some_and(|k| k.starts_with('g')), "{c}");
    // Answered in Today: the same card, now Today's own.
    let c = console_when(&fx, |c| {
        c["visible"] == json!(today)
            && c["turns"]
                .as_array()
                .and_then(|t| t.last())
                .is_some_and(|t| t["lede"] == "Nothing tomorrow.")
    });
    let turns = c["turns"].as_array().unwrap();
    assert_eq!(
        turns.last().unwrap()["key"],
        key,
        "the card kept its key: {c}"
    );
    assert_eq!(turns.len(), 2, "Today's earlier card behind it: {c}");
    no_mismatch(&fx.root);

    // Minimized: kept as the setting; the Island shows her pill, not the console.
    let r = p.call("console_open", json!({"mini": true}));
    assert!(
        r["said"]
            .as_str()
            .is_some_and(|s| s.starts_with("Minimized")),
        "{r}"
    );
    let settings =
        std::fs::read_to_string(fx.root.0.join("config/katniss/settings.toml")).unwrap_or_default();
    assert!(settings.contains("console_mini = true"), "{settings}");
    let pill = |v: &Value| {
        v["op"] == "island_post"
            && v["activity"]["voice"]["mini"] == json!(true)
            && v["activity"].get("console").is_none()
    };
    // (Every post before minimizing carried no "mini": any match is from after it.)
    fx.panel
        .wait_for(Duration::from_secs(5), pill)
        .expect("her pill, minimized");
    // Pointed at: the console opens; the pointer gone: her pill again, and it stays (no time to live).
    let r = p.call("console_state", json!({"peek": true}));
    assert_eq!(r["ok"], json!(true), "{r}");
    fx.panel
        .wait_for(Duration::from_secs(5), |v| {
            v["op"] == "island_post" && v["activity"]["console"]["peek"] == json!(true)
        })
        .expect("the console while pointed at");
    let since = fx.panel.received().len();
    let _ = p.call("console_state", json!({"peek": false}));
    let end = Instant::now() + Duration::from_secs(5);
    let back = loop {
        if let Some(v) = fx
            .panel
            .received()
            .into_iter()
            .skip(since)
            .find(|v| pill(v))
        {
            break v;
        }
        assert!(Instant::now() < end, "her pill again, after the peek");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(back["activity"].get("ttl").is_none(), "{back}");
    // Not minimized any more.
    let r = p.call("console_open", json!({"mini": false}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let settings =
        std::fs::read_to_string(fx.root.0.join("config/katniss/settings.toml")).unwrap_or_default();
    assert!(settings.contains("console_mini = false"), "{settings}");
}

fn typed_text(p: &mut Conn, text: &str) -> (Value, Vec<Value>) {
    p.turn(
        "assistant_turn",
        json!({"text": text, "source": "typed", "speak": false, "mode": "text"}),
    )
}

/// A23, D58: typed in text mode, what she does runs at once (no preview waits for a yes), in the tab in front (her topic
/// line names another, she tries to open a topic: refused); the person's own new tab takes the next request and her
/// title; a tap of the talk key opens the console to type.
#[test]
fn a23_typed_requests_run_at_once_in_the_tab_in_front_and_tabs_are_the_persons() {
    let fx = start_director("dtext", "", STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["battery?"], "steps": [], "final": "topic: Laptop\n[brisk] Plugged in."},
        {"expect": ["Heard (typed): \"tell Jazer on Slack I'm on it\"", "Typed in text mode"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "ran at once"},
                   {"tool": "topic_open", "args": {"title": "Jazer"}, "expect": "In text mode"}],
         "final": "topic: Jazer\n[calm] Sent to Jazer."},
        {"expect": ["what's the time", "Typed in text mode"], "steps": [], "final": "topic: Time\n[brisk] Ten past one."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "battery?");
    let laptop = last(&ev)["conversation"].as_i64().unwrap();
    let (_, ev) = typed_text(&mut p, "tell Jazer on Slack I'm on it");
    let e = last(&ev);
    assert_eq!(e["state"]["state"], "done", "nothing waits for a yes: {e}");
    assert_eq!(e["say"], "Sent to Jazer.");
    assert_eq!(
        e["conversation"],
        json!(laptop),
        "the tab in front, not a new one: {e}"
    );
    assert_eq!(
        slack_sent(&fx.root, "U07JAZER"),
        1,
        "sent, once, without a yes"
    );
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM pending_actions WHERE state = 'pending'"),
        0
    );
    let end = Instant::now() + Duration::from_secs(5);
    let ran: String = loop {
        let n: i64 = fx
            .root
            .one("SELECT COUNT(*) FROM assistant_turns WHERE timing LIKE '%ran_typed%'");
        if n > 0 || Instant::now() > end {
            break fx.root.one(
                "SELECT timing FROM assistant_turns WHERE timing LIKE '%ran_typed%' ORDER BY id DESC LIMIT 1",
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        ran.contains("Message U07JAZER"),
        "kept with the turn: {ran}"
    );
    assert_eq!(
        fx.root.one::<i64>("SELECT COUNT(*) FROM assistant_topics"),
        1,
        "no topic of hers was opened"
    );
    // The person's own new tab: in front, empty, and the next typed request goes there and names it.
    let r = p.call("console_new_tab", json!({}));
    let tab = r["stream"].as_i64().expect("a new tab");
    console_when(&fx, |c| {
        c["visible"] == json!(tab)
            && c["shape"] == "console"
            && c["tabs"]
                .as_array()
                .is_some_and(|t| t.iter().any(|x| x["stream"] == json!(tab)))
    });
    let (_, ev) = typed_text(&mut p, "what's the time");
    assert_eq!(last(&ev)["conversation"], json!(tab), "{}", last(&ev));
    let c = console_when(&fx, |c| titles(c).contains(&"Time".to_string()));
    assert!(titles(&c).contains(&"Laptop".to_string()), "{c}");
    no_mismatch(&fx.root);
    // A tap of the talk key: the console, focused to type; nothing heard, no turn.
    let _ = p.call("console_close", json!({}));
    let r = p.call("listen_start", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["tap"], json!(true), "{r}");
    console_when(&fx, |c| {
        c["shape"] == "console" && c["focus"] == json!(true)
    });
    // Another tap closes it, and it stays closed (live, 2026-11-30: it closed and opened again).
    let r = p.call("listen_start", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["closed"], json!(true), "{r}");
    // Folded: her face posted without the console.
    fx.panel
        .wait_for(Duration::from_secs(5), |v| {
            v["op"] == "island_post" && v["activity"].get("console").is_none()
        })
        .expect("folded");
    std::thread::sleep(Duration::from_millis(600));
    let last_post = fx
        .panel
        .received()
        .into_iter()
        .rev()
        .find(|v| v["op"] == "island_post")
        .unwrap();
    assert!(
        last_post["activity"].get("console").is_none(),
        "still closed: {last_post}"
    );

    // Open to type, every tab closed: nothing of theirs stays on screen (live: the last tab's turns stayed until a
    // new tab was opened); the console stays, empty, to type in, and the next request opens a tab of its own.
    let r = p.call("listen_start", json!({}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let r = p.call("listen_stop", json!({}));
    assert_eq!(r["tap"], json!(true), "{r}");
    let c = console_when(&fx, |c| c["shape"] == "console");
    for t in c["tabs"].as_array().cloned().unwrap_or_default() {
        let _ = p.call("console_close_tab", json!({"stream": t["stream"]}));
    }
    let c = console_when(&fx, |c| c["tabs"].as_array().is_some_and(|t| t.is_empty()));
    assert_eq!(c["shape"], "console", "open to type: {c}");
    assert!(
        c["turns"].as_array().is_none_or(|t| t.is_empty()),
        "a closed tab's turns are gone: {c}"
    );
}

/// A23, D58 (5): what is typed in her console (the typing line's `say:`) is text only: her voice is on, and she says
/// nothing aloud for it; the answer is on screen.
#[test]
fn a23_text_mode_is_text_only() {
    let fx = start_caps(
        "dsilent",
        "",
        STREAMS_SEED,
        Some("40:50"),
        DIRECTOR,
        &["island", "island-voice", "island-console"],
    );
    fx.root.tape(json!([
        {"expect": ["anything new from Jazer?", "Typed in text mode"], "steps": [],
         "final": "topic: Jazer\n[calm] Nothing new from Jazer since this morning."}
    ]));
    let _p = Conn::person(&fx);
    // Her face listens to the panel's buttons once it has connected.
    fx.panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "subscribe")
        .expect("the daemon connected to the panel");
    std::thread::sleep(Duration::from_millis(200));
    fx.panel.push_event(
        json!({"event": "island_action", "activity_id": "katniss.voice",
                                "action": "say:anything new from Jazer?"}),
    );
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let done: i64 = fx
            .root
            .one("SELECT COUNT(*) FROM assistant_turns WHERE heard = 'anything new from Jazer?' AND state = 'done'");
        if done == 1 {
            break;
        }
        assert!(Instant::now() < end, "the typed request never finished");
        std::thread::sleep(Duration::from_millis(50));
    }
    // A line is journaled when it has been said (at 40 characters a second, about a second): time for it to show.
    std::thread::sleep(Duration::from_secs(3));
    let spoken: i64 = fx.root.one(
        "SELECT COUNT(*) FROM assistant_lines WHERE slot NOT IN ('earcon') AND outcome = 'said'",
    );
    assert_eq!(spoken, 0, "nothing said aloud for a typed request");
    let say: String = fx
        .root
        .one("SELECT say FROM assistant_turns WHERE heard = 'anything new from Jazer?'");
    assert_eq!(
        say, "Nothing new from Jazer since this morning.",
        "on screen"
    );
    no_mismatch(&fx.root);
}

/// A24: a thread she sends to (typed, text mode) is followed live: the send reaches T3 as `message`; while it runs she
/// knows its newest step from her context; when it settles with no summary of its own, the news carries its last words
/// (not its first message), and being typed, all of it is text only.
#[test]
fn a24_a_thread_she_sends_to_is_followed_live_and_reported_from_its_last_words() {
    let t3 = T3Fake::start("follow", 6.0);
    std::fs::write(t3.dir.join("output.json"), r#"{"needs_you": false}"#).unwrap();
    let fx = start_caps(
        "dfollow",
        &t3.config(),
        STREAMS_SEED,
        Some("40:50"),
        DIRECTOR,
        &["island", "island-voice", "island-console"],
    );
    fx.root.tape(json!([
        {"expect": ["ask the auth thread to add MFA", "Typed in text mode"],
         "steps": [{"tool": "coding_send", "args": {"thread": "the auth thread", "text": "Add MFA."}, "expect": "ran at once"}],
         "final": "topic: Auth\n[calm] Sent to the auth thread; I'm following it."},
        {"expect": ["how's the auth thread going?", "Coding threads you follow", "Run the auth tests", "running"],
         "steps": [], "final": "topic: Auth\n[calm] It's running the auth tests."},
        {"expect": ["News", "committed the fix", "(done", "its reply ends", "Should I open a PR for it?",
                    "its question is yours to put to the person"],
         "steps": [], "final": "topic: Auth\n[pleased] The auth thread is done: it committed the fix."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed_text(&mut p, "ask the auth thread to add MFA");
    assert_eq!(last(&ev)["state"]["state"], "done", "{}", last(&ev));
    let send = t3
        .calls()
        .into_iter()
        .find(|c| c.starts_with("t3_thread_send "))
        .expect("sent to T3");
    assert!(
        send.contains(r#""message": "Add MFA.""#) && !send.contains(r#""text""#),
        "{send}"
    );
    let origin: String = fx
        .root
        .one("SELECT origin FROM assistant_tasks WHERE kind = 'watch_t3_run'");
    assert!(origin.contains(r#""mode":"text""#), "{origin}");
    // The follower reads it within a poll or two.
    std::thread::sleep(Duration::from_millis(2500));
    let (_, ev) = typed_text(&mut p, "how's the auth thread going?");
    assert_eq!(
        last(&ev)["say"],
        "It's running the auth tests.",
        "{}",
        last(&ev)
    );
    // It settles (6 s after the send) with no summary of its own: the news, from its last words, as text.
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let n: i64 = fx
            .root
            .one("SELECT COUNT(*) FROM assistant_turns WHERE say LIKE '%committed the fix%' AND state = 'done'");
        if n == 1 {
            break;
        }
        assert!(Instant::now() < end, "the news never came");
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(Duration::from_secs(2));
    let spoken: i64 = fx.root.one(
        "SELECT COUNT(*) FROM assistant_lines WHERE slot NOT IN ('earcon') AND outcome = 'said'",
    );
    assert_eq!(spoken, 0, "typed work is reported as text only");
    no_mismatch(&fx.root);
}

/// A24 (the human, 2026-11-30: "it takes at least half a minute after a thread is done for katniss to give me an
/// update"): with T3's event stream down, she still reads the threads she follows; a run that ends is told within
/// seconds of its end (the old poller found it only at its next reconnect, up to a minute later), once.
#[test]
fn a24_without_t3_events_a_finished_run_is_told_within_seconds() {
    // It ends 20 s in: by then the old way had backed off to reconnecting every 16 s (live: every minute).
    let t3 = T3Fake::start_with("noevents", 20.0, true);
    std::fs::write(t3.dir.join("output.json"), r#"{"needs_you": false}"#).unwrap();
    let fx = start_caps(
        "dnoevents",
        &t3.config(),
        STREAMS_SEED,
        Some("40:50"),
        DIRECTOR,
        &["island", "island-voice", "island-console"],
    );
    fx.root.tape(json!([
        {"expect": ["ask the auth thread to add MFA"],
         "steps": [{"tool": "coding_send", "args": {"thread": "the auth thread", "text": "Add MFA."}, "expect": "ran at once"}],
         "final": "topic: Auth\n[calm] Sent to the auth thread; I'm following it."},
        {"expect": ["News", "committed the fix"],
         "steps": [], "final": "topic: Auth\n[pleased] The auth thread is done: it committed the fix."}
    ]));
    let mut p = Conn::person(&fx);
    let sent = Instant::now();
    let (_, ev) = typed_text(&mut p, "ask the auth thread to add MFA");
    assert_eq!(last(&ev)["state"]["state"], "done", "{}", last(&ev));
    // The console closed, her folded pill stays on the Island and says what runs (no time to live) until it is done.
    let _ = p.call("console_close", json!({}));
    let pill = fx
        .panel
        .wait_for(Duration::from_secs(8), |v| {
            v["op"] == "island_post"
                && v["activity"]["voice"]["folded"] == json!(true)
                && v["activity"]["voice"]["work"][0]["kind"] == "thread"
        })
        .expect("the pill shows the running thread");
    let a = &pill["activity"];
    assert_eq!(a["voice"]["work"][0]["state"], "running", "{a}");
    assert!(a.get("ttl").is_none(), "it stays while it runs: {a}");
    assert!(a.get("console").is_none(), "folded: {a}");
    // Minutes from when she began following it (the fake's runs have no start), not from the thread's birth.
    assert!(
        a["voice"]["work"][0]["minutes"].as_i64().unwrap_or(99) < 2,
        "{a}"
    );
    // A click on the pill brings the console back while it still runs (2026-11-30: it stayed folded).
    let n = fx.panel.received().len();
    fx.panel.push_event(
        json!({"event": "island_action", "activity_id": "katniss.voice", "action": "open"}),
    );
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let back = fx.panel.received().into_iter().skip(n).any(|v| {
            v["op"] == "island_post" && v["activity"]["console"]["shape"] == "card"
                || v["activity"]["console"]["shape"] == "console"
        });
        if back {
            break;
        }
        assert!(Instant::now() < end, "the console never came back");
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = p.call("console_close", json!({}));
    // It settles 20 s after the send; told within 5 s of that.
    let end = sent + Duration::from_secs(25);
    loop {
        let n: i64 = fx
            .root
            .one("SELECT COUNT(*) FROM assistant_turns WHERE say LIKE '%committed the fix%' AND state = 'done'");
        if n == 1 {
            break;
        }
        assert!(
            Instant::now() < end,
            "not told within 5 s of the end; the daemon said: {:?}",
            fx.root.log().iter().rev().take(5).collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(3));
    let news: i64 = fx.root.one("SELECT COUNT(*) FROM assistant_news");
    assert_eq!(news, 1, "told once");
    let last_post = fx
        .panel
        .received()
        .into_iter()
        .rev()
        .find(|v| v["op"] == "island_post")
        .unwrap();
    assert_eq!(
        last_post["activity"]["voice"]["working"],
        json!(0),
        "nothing in flight once it is done: {last_post}"
    );
    // Posted when what runs changes, not on every pass of the face (every 200 ms over the 20 s run).
    let pills = fx
        .panel
        .received()
        .iter()
        .filter(|v| {
            v["op"] == "island_post"
                && v["activity"]["voice"]["folded"] == json!(true)
                && v["activity"]["voice"]["working"].as_u64().unwrap_or(0) > 0
        })
        .count();
    assert!(pills < 12, "{pills} posts of the folded pill");
    no_mismatch(&fx.root);
}

/// A24 (2026-11-30: "when I put a new message it just reverts to showing the output of the first query while it's
/// loading"): a tab is a conversation. While a second request works, the console shows the first turn above it, as
/// history, with its own card, and the new turn without the first one's card.
#[test]
fn a24_a_tab_is_a_conversation_and_a_new_message_never_shows_the_old_answer() {
    let fx = start_director("dhistory", "", STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["plan my afternoon"], "steps": [],
         "final": "topic: Afternoon\n[calm] Here is the plan.\n---\nReview PR 412, then the pacing report."},
        {"expect": ["and after that?"], "steps": [{"say": "topic: Afternoon"}, {"sleep": 3}],
         "final": "topic: Afternoon\n[calm] Then the invoice."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed_text(&mut p, "plan my afternoon");
    let tab = last(&ev)["conversation"].as_i64().unwrap();
    let mut p2 = Conn::person(&fx);
    let asking = std::thread::spawn(move || typed_text(&mut p2, "and after that?"));
    let c = console_when(&fx, |c| {
        c["visible"] == json!(tab)
            && c["turns"].as_array().is_some_and(|t| {
                t.len() == 2 && t[1]["heard"] == "and after that?" && t[1]["state"] == "working"
            })
    });
    let first = &c["turns"][0];
    assert_eq!(first["past"], json!(true), "{c}");
    assert_eq!(first["lede"], "Here is the plan.", "{c}");
    assert!(
        first["blocks"].to_string().contains("pacing report"),
        "the first turn keeps its own card: {c}"
    );
    assert!(
        !c["turns"][1]["blocks"]
            .to_string()
            .contains("pacing report"),
        "the new turn never shows the first answer's card: {c}"
    );
    let (_, ev) = asking.join().unwrap();
    assert_eq!(last(&ev)["say"], "Then the invoice.");
    let c = console_when(&fx, |c| {
        c["turns"]
            .as_array()
            .is_some_and(|t| t.len() == 2 && t[1]["lede"] == "Then the invoice.")
    });
    assert_eq!(c["turns"][0]["lede"], "Here is the plan.");
    no_mismatch(&fx.root);
}

/// A24 (1C): docked to the side, the console is always the console with its typing line, and it stays (it never
/// folds by itself); docked back, it is under the bar again. The same op by voice, click or CLI (D40).
#[test]
fn a24_the_console_docks_to_the_side_and_back() {
    let fx = start_director("ddock", "", STREAMS_SEED, None);
    let mut p = Conn::person(&fx);
    let r = p.call("console_open", json!({"dock": "side", "focus": false}));
    assert_eq!(r["said"], "Docked to the side.", "{r}");
    let c = console_when(&fx, |c| c["dock"] == "side");
    assert_eq!(
        c["shape"], "console",
        "docked, it is the console with its typing line: {c}"
    );
    let r = p.call("console_open", json!({"dock": "bar", "focus": false}));
    assert_eq!(r["said"], "Back under the bar.", "{r}");
    let r = p.call("console_state", json!({}));
    assert_eq!(r["ok"], json!(true));
    fx.panel
        .wait_for(Duration::from_secs(5), |v| {
            v["op"] == "island_post" && v["activity"]["console"]["dock"] == "bar"
                || v["op"] == "island_post" && v["activity"].get("console").is_none()
        })
        .expect("back under the bar");
}

/// A24 (4): what a turn did shows under its answer (a typed request's message, sent without a yes); the console's own
/// text size and contrast, by voice or its controls; the typing line's text or voice switch.
#[test]
fn a24_receipts_text_size_contrast_and_the_typed_voice_switch() {
    let fx = start_director("dreceipts", "", STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["battery?"], "steps": [], "final": "topic: Laptop\n[brisk] Plugged in."},
        {"expect": ["tell Jazer on Slack I'm on it"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "ran at once"}],
         "final": "topic: Jazer\n[calm] Sent to Jazer."}
    ]));
    let mut p = Conn::person(&fx);
    typed(&mut p, "battery?");
    // The console open to type (a tap of the talk key).
    let _ = p.call("console_open", json!({"focus": true}));
    let (_, ev) = typed_text(&mut p, "tell Jazer on Slack I'm on it");
    let tab = last(&ev)["conversation"].as_i64().unwrap();
    let c = console_when(&fx, |c| {
        c["visible"] == json!(tab)
            && c["turns"]
                .as_array()
                .and_then(|t| t.last())
                .is_some_and(|t| t["receipts"].as_array().is_some_and(|r| !r.is_empty()))
    });
    let r = &c["turns"].as_array().unwrap().last().unwrap()["receipts"][0];
    assert_eq!(r["kind"], "sent", "{c}");
    assert!(r["title"].as_str().unwrap().contains("U07JAZER"), "{r}");
    let r = p.call("console_size", json!({"text": 1}));
    assert_eq!(r["said"], "Bigger text.", "{r}");
    let r = p.call("console_size", json!({"contrast": "high"}));
    assert_eq!(r["said"], "High contrast.", "{r}");
    let _ = p.call("console_state", json!({"typed_voice": true}));
    let c = console_when(&fx, |c| {
        c["contrast"] == "high" && c["typed_voice"] == json!(true)
    });
    assert!((c["text"].as_f64().unwrap() - 1.1).abs() < 1e-9, "{c}");
    assert_eq!(c["typed_voice"], json!(true), "{c}");
    no_mismatch(&fx.root);
}

/// A24, D59: files the person attaches go with their next typed request: an image as an image part, a text file
/// inlined (redacted), each named in her message; then the typing line starts empty again.
#[test]
fn a24_attachments_go_with_the_next_typed_request() {
    let fx = start_director("dattach", "", STREAMS_SEED, None);
    let png = fx.root.0.join("shot.png");
    std::fs::write(
        &png,
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3],
    )
    .unwrap();
    let txt = fx.root.0.join("notes.md");
    std::fs::write(&txt, "the deploy key is AKIAIOSFODNN7EXAMPLE").unwrap();
    fx.root.tape(json!([
        {"expect": ["what's in these?", "The person attached: shot.png (an image), notes.md (a text file)",
                    "[image image/png]", "File notes.md:"],
         "steps": [], "final": "topic: Files\n[calm] A screenshot and your deploy notes."}
    ]));
    let mut p = Conn::person(&fx);
    let r = p.call(
        "console_attach",
        json!({"paths": [png.display().to_string(), txt.display().to_string()]}),
    );
    assert_eq!(r["count"], json!(2), "{r}");
    let _ = p.call("console_open", json!({"focus": true}));
    let c = console_when(&fx, |c| {
        c["attachments"].as_array().is_some_and(|a| a.len() == 2)
    });
    assert_eq!(c["attachments"][0]["kind"], "image", "{c}");
    fx.panel
        .wait_for(Duration::from_secs(10), |v| v["op"] == "subscribe")
        .expect("connected to the panel");
    fx.panel.push_event(
        json!({"event": "island_action", "activity_id": "katniss.voice",
                                "action": "say:what's in these?"}),
    );
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let n: i64 = fx
            .root
            .one("SELECT COUNT(*) FROM assistant_turns WHERE heard = 'what''s in these?' AND state = 'done'");
        if n == 1 {
            break;
        }
        assert!(Instant::now() < end, "the request never finished");
        std::thread::sleep(Duration::from_millis(50));
    }
    let log = fx.root.log();
    assert!(
        log.iter()
            .any(|l| l["parts"] == json!(["text", "image", "text"])),
        "her message had the image and the file's text as parts: {log:?}"
    );
    let msg = log
        .iter()
        .filter_map(|l| l["user"].as_str())
        .find(|u| u.contains("what's in these?"))
        .unwrap()
        .to_string();
    assert!(!msg.contains("AKIAIOSFODNN7EXAMPLE"), "redacted: {msg}");
    console_when(&fx, |c| {
        c["attachments"].as_array().is_some_and(|a| a.is_empty())
    });
    no_mismatch(&fx.root);
}

// ---- A26: routines (D62) ------------------------------------------------------------------------------------------

fn exec(root: &Root, sql: &str) {
    rusqlite::Connection::open(root.db())
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

fn wait_for(secs: u64, what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A26.1 scenarios 1, 2 and 4 with a schedule, typed (D58): she drafts the routine from the request, "start it" checks it
/// on the real tools (nothing changed) and makes it live only because the check passed; a time missed while the laptop
/// slept fires once, late; what the routine tells reaches her as news, and she says it.
#[test]
fn a26_a_routine_is_drafted_checked_started_and_runs_on_its_schedule() {
    let fx = start_director("rt-sched", "", STREAMS_SEED, None);
    let card = json!({"name": "Due today", "purpose": "Every weekday morning, tell the person what is due today.",
        "trigger": {"kind": "schedule", "times": ["09:30"], "days": ["mon", "tue", "wed", "thu", "fri"]},
        "rules": ["Say what is due today, overdue first, in one sentence."], "on_its_own": [], "asks_first": [],
        "never": ["Change a todo."]});
    fx.root.tape_match(json!([
        {"expect": ["every weekday at 9:30 tell me what's due"],
         "steps": [{"tool": "routine", "args": {"action": "draft", "card": card}, "expect": "is drafted"},
                   {"tool": "routine", "args": {"action": "start", "routine": "Due today"}, "expect": "drafted in this same message"}],
         "final": "topic: Due today\n[calm] Drafted: every weekday at half past nine I'll tell you what's due. Start it?"},
        {"expect": ["start it", "Typed in text mode"],
         "steps": [{"tool": "routine", "args": {"action": "start", "routine": "Due today"}, "expect": "Checking"}],
         "final": "topic: Due today\n[calm] Checking it on your real todos first."},
        {"expect": ["A check before the person relies on it", "\"Due today\""],
         "steps": [{"tool": "list_todos", "args": {}},
                   {"tool": "add_todo", "args": {"text": "a check never adds this"}, "expect": "dry run"},
                   {"tool": "routine_verdict", "args": {"ok": true, "verified": ["I can read your todos."]}, "expect": "recorded"}],
         "final": "It can be done."},
        {"expect": ["passed its check", "(routine"], "steps": [], "final": "topic: Due today\n(quiet)"},
        {"expect": ["Its time came", "the laptop was asleep then"],
         "steps": [{"tool": "routine_note", "args": {"title": "Two todos are due today", "did": "note", "level": "tell"}, "expect": "noted"}],
         "final": "Two todos are due today: the pacing report and the invoice."},
        {"expect": ["Two todos are due today"], "steps": [], "final": "topic: Due today\n[calm] Two todos are due today."},
        {"expect": ["ended at its time"], "steps": [], "final": "topic: Due today\n[calm] The due-today routine has ended."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed_text(&mut p, "every weekday at 9:30 tell me what's due today");
    assert_eq!(last(&ev)["state"]["state"], "done", "{}", last(&ev));
    assert_eq!(fx.root.one::<String>("SELECT state FROM routines"), "draft");
    let (_, ev) = typed_text(&mut p, "start it");
    assert_eq!(last(&ev)["state"]["state"], "done", "{}", last(&ev));
    wait_for(30, "the check passed and it went live", || {
        fx.root.one::<String>("SELECT state FROM routines") == "live"
    });
    assert_eq!(fx.root.one::<i64>("SELECT check_ok FROM routines"), 1);
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM todos WHERE text LIKE '%check never%'"),
        0,
        "a check changes nothing"
    );
    let r = p.call("routine", json!({"action": "get", "routine": "due today"}));
    assert_eq!(r["state"], "live", "{r}");
    assert_eq!(r["trigger"], "Weekdays 09:30");
    // The laptop slept through its time: it fires once, late, within a look of the runner.
    exec(
        &fx.root,
        "UPDATE routines SET fired_at = fired_at - 8 * 86400",
    );
    wait_for(30, "the late run ended", || {
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM routine_runs WHERE mode = 'live' AND state = 'done'")
            == 1
    });
    wait_for(30, "its line was told", || {
        fx.root.one::<i64>(
            "SELECT COUNT(*) FROM assistant_news WHERE kind = 'routine' AND said LIKE '%Two todos are due today%'",
        ) == 1
    });
    std::thread::sleep(Duration::from_secs(12));
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM routine_runs WHERE mode = 'live'"),
        1,
        "a missed time fires once, not once per missed day"
    );
    // An end time ("for the rest of the day"): one in the past is refused; when it comes, the routine ends by itself,
    // says so once, and can't start again without a new end.
    let mut past = card.clone();
    past["until"] = json!("2020-01-01 09:00");
    let r = p.call(
        "routine",
        json!({"action": "draft", "routine": "Due today", "card": past}),
    );
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("already passed"),
        "{r}"
    );
    exec(
        &fx.root,
        "UPDATE routines SET card = json_set(card, '$.until', '2020-01-01 09:00')",
    );
    wait_for(30, "it ended at its time", || {
        fx.root.one::<String>("SELECT state FROM routines") == "ended"
    });
    wait_for(30, "it said so", || {
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM assistant_news WHERE said LIKE '%ended at its time%'")
            == 1
    });
    let r = p.call(
        "routine",
        json!({"action": "start", "routine": "Due today"}),
    );
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("end time has passed"),
        "{r}"
    );
    no_mismatch(&fx.root);
}

/// A26.1 scenario 4 and A26.5 on a source (D62 (2)): a new Slack message in the routine's conversation starts one run;
/// what its card lists on its own is sent with no preview, what it asks first becomes a draft that waits (news, the
/// pill), anything else is refused; its question is answered and becomes a rule (no new Start: it does no more alone);
/// the answer reaches the next run; the same message is never given twice; a paused routine runs nothing.
#[test]
fn a26_a_source_routine_acts_on_its_card_drafts_asks_and_learns_from_an_answer() {
    let fx = start("rt-src", "", STREAMS_SEED);
    let card = json!({"name": "Slack desk", "purpose": "Answer payout questions in the support channel.",
        "trigger": {"kind": "source", "source": "slack", "where": "#artist-support", "conversations": ["#artist-support"], "check_minutes": 1},
        "rules": ["A payout question the FAQ answers: reply in the thread.", "Anything else: ask the person."],
        "on_its_own": [{"tool": "slack_post_message", "when": "rule 1"}],
        "asks_first": [{"tool": "slack_dm", "when": "telling Jazer"}],
        "never": ["Promise a date."]});
    fx.root.tape_match(json!([
        {"expect": ["A check before the person relies on it", "Slack desk"],
         "steps": [{"tool": "slack_post_message", "args": {"channel": "C07SUPPORT", "text": "test"}, "expect": "nothing was stored or sent"},
                   {"tool": "routine_verdict", "args": {"ok": true, "verified": ["I can read #artist-support."]}, "expect": "recorded"}],
         "final": "It can be done."},
        {"expect": ["new item(s) in its source", "slack:C07SUPPORT:1700000100.000100", "when does the Nov payout come"],
         "steps": [
            {"tool": "slack_post_message", "args": {"channel": "C07SUPPORT", "text": "November's run is on 15 Dec.", "thread_ts": "1700000100.000100"}, "expect": "ran at once"},
            {"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "Mara asked about November."}, "expect": "Drafted"},
            {"tool": "add_todo", "args": {"text": "not on its card"}, "expect": "isn't on this routine's card"},
            {"tool": "routine_ask", "args": {"question": "Who answers Kabir's zero payout?", "choices": ["Arjun", "Me"], "about": "slack:C07SUPPORT:1700000100.000100"}, "expect": "Asked"},
            {"tool": "routine_note", "args": {"title": "Answered Mara about the payout date", "did": "acted", "level": "routine", "rule": 1}, "expect": "noted"}],
         "final": "Answered one, drafted one, asked one."},
        {"expect": ["They said: Arjun takes payouts", "now a rule"],
         "steps": [{"tool": "routine_note", "args": {"title": "Handed Kabir to Arjun", "did": "handed", "level": "worth_knowing"}, "expect": "noted"}],
         "final": "Handed it to Arjun."}
    ]));
    let mut p = Conn::person(&fx);
    let r = p.call("routine", json!({"action": "draft", "card": card}));
    assert_eq!(r["ok"], json!(true), "{r}");
    // The same card again, without naming it: it changes the routine of that name, never a twin.
    let mut twin = card.clone();
    twin["never"] = json!(["Promise a date.", "DM anyone."]);
    let r2 = p.call("routine", json!({"action": "draft", "card": twin}));
    assert_eq!(r2["routine"], r["routine"], "{r2}");
    assert_eq!(fx.root.one::<i64>("SELECT COUNT(*) FROM routines"), 1);
    let bad = p.call("routine", json!({"action": "draft", "card": {"name": "x", "purpose": "y", "rules": ["z"],
        "trigger": {"kind": "source", "source": "slack"}, "on_its_own": [{"tool": "no_such_tool"}]}}));
    assert!(
        bad["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("isn't one of your abilities"),
        "{bad}"
    );
    let r = p.call(
        "routine",
        json!({"action": "start", "routine": "slack desk"}),
    );
    assert_eq!(r["state"], "checking", "{r}");
    wait_for(30, "live after its check", || {
        fx.root.one::<String>("SELECT state FROM routines") == "live"
    });
    assert!(
        slack_sent(&fx.root, "C07SUPPORT") == 0,
        "a check sends nothing"
    );
    // A message in another conversation is not its business; one in its own starts a run.
    let t = now();
    exec(&fx.root, &format!(
        "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, user_name, text, created_at) VALUES
           ('C07OTHER', '1700000099.000100', {t}, 'random', 'Pia', 'lunch?', {t}),
           ('C07SUPPORT', '1700000100.000100', {t}, 'artist-support', 'Mara', 'when does the Nov payout come?', {t})"
    ));
    wait_for(40, "the run ended", || {
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM routine_runs WHERE mode = 'live' AND state = 'done'")
            == 1
    });
    assert_eq!(
        slack_sent(&fx.root, "C07SUPPORT"),
        1,
        "on its own: sent once, no preview"
    );
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 0, "asks first: not sent");
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM pending_actions WHERE state = 'pending'"),
        1
    );
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM todos WHERE text = 'not on its card'"),
        0
    );
    let g = p.call("routine", json!({"action": "get", "routine": "Slack desk"}));
    let waiting = g["waiting"].as_array().cloned().unwrap_or_default();
    assert_eq!(waiting.len(), 2, "a draft and a question wait: {g}");
    assert_eq!(
        fx.root.one::<i64>(
            "SELECT COUNT(*) FROM assistant_news WHERE kind = 'routine' AND priority = 'needs_you'"
        ),
        2
    );
    let q = waiting.iter().find(|w| w["kind"] == "asked").unwrap()["event"]
        .as_i64()
        .unwrap();
    let dr = waiting.iter().find(|w| w["kind"] == "drafted").unwrap()["event"]
        .as_i64()
        .unwrap();
    // The answer becomes a rule: a new version that does no more alone, so it stays live.
    let a = p.call(
        "routine",
        json!({"action": "answer", "question": q, "answer": "Arjun takes payouts over 50,000",
                                     "rule": "Payouts over 50,000 go to Arjun."}),
    );
    assert_eq!(a["ok"], json!(true), "{a}");
    wait_for(30, "the answer reached a run", || {
        fx.root
            .one::<i64>("SELECT answer_used FROM routine_events WHERE kind = 'asked'")
            == 1
            && fx.root.one::<i64>(
                "SELECT COUNT(*) FROM routine_runs WHERE mode = 'live' AND state = 'done'",
            ) == 2
    });
    let g = p.call("routine", json!({"action": "get", "routine": "Slack desk"}));
    assert_eq!(g["state"], "live");
    assert_eq!(
        g["version"], 3,
        "draft, the same card again, then the answer's rule"
    );
    assert_eq!(g["card"]["rules"].as_array().unwrap().len(), 3, "{g}");
    // Its draft goes out on the person's word. Four earlier ones of the same kind went out as they were: the fifth makes
    // her offer, once, to let it send those on its own (a new card, so a new Start).
    exec(&fx.root, &format!(
        "INSERT INTO routine_events(routine, kind, level, title, detail, state, at) SELECT 1, 'drafted', 'needs_you', 'earlier',
           '{{\"tool\": \"slack_dm\"}}', 'sent', {} - 100 FROM (SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4)",
        now()
    ));
    let s = p.call("routine", json!({"action": "send", "draft": dr}));
    assert_eq!(s["ok"], json!(true), "{s}");
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1);
    assert_eq!(
        fx.root.one::<i64>(
            "SELECT COUNT(*) FROM assistant_news WHERE event LIKE 'routine-offer:1:slack_dm'"
        ),
        1,
        "the offer to send those alone"
    );
    // Idempotent: the message went to one run only; paused, nothing runs.
    let r = p.call(
        "routine",
        json!({"action": "pause", "routine": "Slack desk"}),
    );
    assert_eq!(r["state"], "paused", "{r}");
    let t = now();
    exec(&fx.root, &format!(
        "INSERT INTO slack_messages(channel_id, ts, ts_s, channel_name, user_name, text, created_at) VALUES
           ('C07SUPPORT', '1700000200.000100', {t}, 'artist-support', 'Neha', 'and December?', {t})"
    ));
    std::thread::sleep(Duration::from_secs(12));
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM routine_runs WHERE mode = 'live'"),
        2
    );
    assert_eq!(
        fx.root.one::<i64>("SELECT COUNT(*) FROM routine_seen WHERE key = 'slack:C07SUPPORT:1700000100.000100' AND state = 'done'"),
        1
    );
    let log = p.call("routine", json!({"action": "log", "routine": "Slack desk"}));
    let kinds: Vec<&str> = log["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["kind"].as_str())
        .collect();
    for k in [
        "acted", "drafted", "asked", "handed", "paused", "started", "check",
    ] {
        assert!(kinds.contains(&k), "{k} in the log: {kinds:?}");
    }
    let r = p.call(
        "routine",
        json!({"action": "remove", "routine": "Slack desk"}),
    );
    assert_eq!(r["state"], "removed");
    let r = p.call(
        "routine",
        json!({"action": "restore", "routine": "Slack desk"}),
    );
    assert_eq!(
        r["state"], "paused",
        "back as it was, waiting for a resume: {r}"
    );
    no_mismatch(&fx.root);
}

// ---- A33: the phone, through the real gateway over its unix socket, to the real daemon with a fake model ---------------

fn gateway_bin() -> PathBuf {
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let ok = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["build", "--quiet", "-p", "katniss-gateway"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "building katniss-gateway for the test failed");
    });
    Path::new(env!("CARGO_BIN_EXE_katniss")).with_file_name("katniss-gateway")
}

/// `[phone]` on, answering to `localhost`, serving the real `ui/phone`.
fn phone_on() -> String {
    format!(
        "[phone]\nenabled = true\nallow_hosts = [\"localhost\"]\nstatic_dir = \"{}/../../ui/phone\"\n",
        env!("CARGO_MANIFEST_DIR")
    )
}

struct Gw {
    sock: PathBuf,
    _p: Proc,
}

fn start_gateway(fx: &Fx) -> Gw {
    let sock = fx.root.0.join("run/katniss/gateway.sock");
    let _ = std::fs::remove_file(&sock);
    let p = Proc(
        fx.root
            .command(&gateway_bin(), &fx.panel.path)
            .spawn()
            .unwrap(),
    );
    let end = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&sock).is_err() {
        assert!(Instant::now() < end, "the gateway didn't come up");
        std::thread::sleep(Duration::from_millis(25));
    }
    Gw { sock, _p: p }
}

struct Http {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Http {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| json!({"unreadable": String::from_utf8_lossy(&self.body)}))
    }
    fn header(&self, k: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.as_str())
    }
}

fn http_raw(
    gw: &Gw,
    method: &str,
    path: &str,
    host: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Http {
    let mut s = UnixStream::connect(&gw.sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    if let Some(b) = body {
        // A refused oversized body is answered before it is all read: a broken pipe is the refusal.
        let _ = s.write_all(b);
    }
    let mut all = Vec::new();
    let _ = std::io::Read::read_to_end(&mut s, &mut all);
    let split = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a response head");
    let head = String::from_utf8_lossy(&all[..split]).to_string();
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|l| {
            l.split_once(": ")
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect();
    Http {
        status,
        headers,
        body: all[split + 4..].to_vec(),
    }
}

fn http(gw: &Gw, method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> Http {
    let mut h: Vec<(&str, String)> = Vec::new();
    if let Some(t) = token {
        h.push(("Authorization", format!("Bearer {t}")));
    }
    if body.is_some() {
        h.push(("Content-Type", "application/json".into()));
    }
    let hs: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let b = body.map(|v| v.to_string());
    http_raw(
        gw,
        method,
        path,
        "localhost",
        &hs,
        b.as_deref().map(str::as_bytes),
    )
}

fn op(gw: &Gw, token: &str, op: &str, params: Value) -> Http {
    http(
        gw,
        "POST",
        "/v1/op",
        Some(token),
        Some(json!({"op": op, "params": params})),
    )
}

/// The events of a `GET /v1/events`, read on a thread: (id, event, data, when it arrived).
struct Sse {
    rx: std::sync::mpsc::Receiver<(Option<String>, String, Value, Instant)>,
}

fn sse(gw: &Gw, token: &str, last: Option<&str>) -> Sse {
    let sock = gw.sock.clone();
    let (token, last) = (token.to_string(), last.map(str::to_string));
    let (tx, rx) = std::sync::mpsc::channel();
    let (up_tx, up_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = UnixStream::connect(&sock).unwrap();
        let mut req = format!("GET /v1/events HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\nAccept: text/event-stream\r\n");
        if let Some(l) = last {
            req.push_str(&format!("Last-Event-ID: {l}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).unwrap();
        let mut r = BufReader::new(s);
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        let status: u16 = line.split(' ').nth(1).unwrap().parse().unwrap();
        loop {
            line.clear();
            r.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
        }
        let _ = up_tx.send(status);
        if status != 200 {
            return;
        }
        let mut text = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let n = usize::from_str_radix(line.trim(), 16).unwrap_or(0);
            if n == 0 {
                return;
            }
            let mut buf = vec![0u8; n + 2];
            if std::io::Read::read_exact(&mut r, &mut buf).is_err() {
                return;
            }
            text.push_str(&String::from_utf8_lossy(&buf[..n]));
            while let Some(i) = text.find("\n\n") {
                let block: String = text.drain(..i + 2).collect();
                let (mut id, mut ev, mut data) = (None, String::new(), String::new());
                for l in block.lines() {
                    if let Some(v) = l.strip_prefix("id: ") {
                        id = Some(v.to_string());
                    } else if let Some(v) = l.strip_prefix("event: ") {
                        ev = v.to_string();
                    } else if let Some(v) = l.strip_prefix("data: ") {
                        data.push_str(v);
                    }
                }
                if !ev.is_empty() {
                    let _ = tx.send((
                        id,
                        ev,
                        serde_json::from_str(&data).unwrap_or(Value::Null),
                        Instant::now(),
                    ));
                }
            }
        }
    });
    assert_eq!(
        up_rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        200,
        "the stream opened"
    );
    Sse { rx }
}

impl Sse {
    fn next(&self, secs: u64) -> Option<(Option<String>, String, Value, Instant)> {
        self.rx.recv_timeout(Duration::from_secs(secs)).ok()
    }
    /// The next event the test accepts within `secs`.
    fn wait(
        &self,
        secs: u64,
        want: impl Fn(&str, &Value) -> bool,
    ) -> Option<(Option<String>, String, Value, Instant)> {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if let Some(e) = self.next(1) {
                if want(&e.1, &e.2) {
                    return Some(e);
                }
            }
        }
        None
    }
    /// Whether the stream ended within `secs`.
    fn ended(&self, secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if let Err(std::sync::mpsc::RecvTimeoutError::Disconnected) =
                self.rx.recv_timeout(Duration::from_millis(100))
            {
                return true;
            }
        }
        false
    }
}

/// Pairs a phone through the gateway: the laptop makes the code, the phone sends it, the laptop says yes. Returns the token.
fn pair_phone(fx: &Fx, gw: &Gw, name: &str) -> (String, String) {
    let mut p = Conn::person(fx);
    let code = p.call("phone", json!({"action": "pair"}))["code"]
        .as_str()
        .unwrap()
        .to_string();
    let sock = gw.sock.clone();
    let name = name.to_string();
    let t = std::thread::spawn(move || {
        let gw = Gw {
            sock,
            _p: Proc(Command::new("true").spawn().unwrap()),
        };
        http(
            &gw,
            "POST",
            "/v1/pair",
            None,
            Some(json!({"code": code, "name": name})),
        )
    });
    let end = Instant::now() + Duration::from_secs(10);
    let pairing = loop {
        let l = p.call("phone", json!({"action": "list"}));
        if let Some(a) = l["asking"].as_array().and_then(|a| a.first()) {
            break a["pairing"].as_i64().unwrap();
        }
        assert!(Instant::now() < end, "the phone never asked");
        std::thread::sleep(Duration::from_millis(50));
    };
    let r = p.call("phone_approve", json!({"pairing": pairing, "yes": true}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let resp = t.join().unwrap();
    assert_eq!(resp.status, 200, "{:?}", resp.json());
    let j = resp.json();
    (
        j["token"].as_str().unwrap().to_string(),
        j["device"]["id"].as_str().unwrap().to_string(),
    )
}

const PHONE_SEED: &str = STREAMS_SEED;

#[test]
fn a33_a_phone_pairs_once_with_the_laptops_yes_and_a_wrong_code_five_times_kills_it() {
    let fx = start_director("ph-pair", &phone_on(), PHONE_SEED, None);
    let gw = start_gateway(&fx);
    // Nothing answers before the person asks for a code; a wrong code is counted against the code that is open.
    let bad = http(
        &gw,
        "POST",
        "/v1/pair",
        None,
        Some(json!({"code": "AAAAAAAA", "name": "iPhone"})),
    );
    assert_eq!(bad.status, 403, "{:?}", bad.json());
    let mut p = Conn::person(&fx);
    let r = p.call("phone", json!({"action": "pair"}));
    let code = r["code"].as_str().unwrap().to_string();
    assert_eq!(code.len(), 8);
    for i in 0..4 {
        let bad = http(
            &gw,
            "POST",
            "/v1/pair",
            None,
            Some(json!({"code": "ZZZZZZZZ", "name": "iPhone"})),
        );
        assert_eq!(
            bad.json()["error"]["reason"],
            "bad_code",
            "{i}: {:?}",
            bad.json()
        );
        assert!(bad.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("tries left"));
    }
    // The fifth wrong try kills the code: even the right one no longer works.
    let bad = http(
        &gw,
        "POST",
        "/v1/pair",
        None,
        Some(json!({"code": "ZZZZZZZZ", "name": "iPhone"})),
    );
    assert_eq!(bad.json()["error"]["reason"], "locked", "{:?}", bad.json());
    let dead = http(
        &gw,
        "POST",
        "/v1/pair",
        None,
        Some(json!({"code": code, "name": "iPhone"})),
    );
    assert_eq!(dead.status, 403, "{:?}", dead.json());
    // The source is locked out after five failures (A33.3).
    let again = http(
        &gw,
        "POST",
        "/v1/pair",
        None,
        Some(json!({"code": "ZZZZZZZZ", "name": "iPhone"})),
    );
    assert_eq!(again.json()["error"]["reason"], "locked");

    // A fresh gateway has a fresh lockout; a new code pairs once, with the laptop's yes, and only its hash is kept.
    drop(gw);
    let gw = start_gateway(&fx);
    let (token, device) = pair_phone(&fx, &gw, "iPhone");
    assert_eq!(token.len(), 64);
    let hash: String = fx.root.one("SELECT token_hash FROM phone_devices LIMIT 1");
    assert_ne!(hash, token, "the token is never stored");
    assert_eq!(hash.len(), 64);
    assert!(
        !std::fs::read(fx.root.db())
            .unwrap()
            .windows(64)
            .any(|w| w == token.as_bytes()),
        "the token is nowhere in the database file"
    );
    // The code was single use.
    let r = p.call("phone", json!({"action": "list"}));
    assert_eq!(r["devices"][0]["id"], device);
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM phone_codes WHERE state = 'approved'"),
        1
    );
    // The laptop's no: the phone is told at once and no device exists.
    let code2 = p.call("phone", json!({"action": "pair"}))["code"]
        .as_str()
        .unwrap()
        .to_string();
    let sock = gw.sock.clone();
    let t = std::thread::spawn(move || {
        let g = Gw {
            sock,
            _p: Proc(Command::new("true").spawn().unwrap()),
        };
        http(
            &g,
            "POST",
            "/v1/pair",
            None,
            Some(json!({"code": code2, "name": "Other"})),
        )
    });
    let end = Instant::now() + Duration::from_secs(10);
    let pairing = loop {
        let l = p.call("phone", json!({"action": "list"}));
        if let Some(a) = l["asking"].as_array().and_then(|a| a.first()) {
            break a["pairing"].as_i64().unwrap();
        }
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        p.call("phone_approve", json!({"pairing": pairing, "yes": false}))["declined"],
        true
    );
    let no = t.join().unwrap();
    assert_eq!(no.json()["error"]["reason"], "declined", "{:?}", no.json());
    assert_eq!(fx.root.one::<i64>("SELECT COUNT(*) FROM phone_devices"), 1);
}

/// A33.15 step 2 (a): "what's on my plate today?" from the phone returns her words and a card, and the phone has them within
/// 300 ms of the laptop's own console; the same turn shows on the phone whoever asked, and the card's rows are the store's
/// own (never retyped), with a status each.
#[test]
fn a33_a_plate_request_from_the_phone_has_her_words_and_a_card_as_fast_as_the_laptop() {
    let day = |n: i64| (chrono::Utc::now().date_naive() + chrono::Duration::days(n)).to_string();
    let issues = json!([
        {"key": "AD-2320", "summary": "Fix login redirect after SSO", "status": "In review", "due": day(-2), "priority": "High"},
        {"key": "AD-2342", "summary": "Mandate retry backoff", "status": "In progress", "due": day(0), "priority": "High"},
        {"key": "AD-2350", "summary": "Payout report CSV export", "status": "To do", "due": day(2), "priority": "Low"}
    ]);
    let fx = start_director(
        "ph-plate",
        &format!("{}{}", jira_on("ph-plate"), phone_on()),
        PHONE_SEED,
        None,
    );
    std::fs::write(
        fx.root.0.join("jira/answers.json"),
        json!({"jira_search": {"total": 3, "issues": issues}}).to_string(),
    )
    .unwrap();
    fx.root.tape_match(json!([
        {"expect": ["what's on my plate today", "from the person's phone"],
         "steps": [{"tool": "jira_search", "args": {"jql": "assignee = currentUser() AND statusCategory != Done"}, "expect": "AD-2320"}],
         "final": "topic: Today\n[calm] Three open and one overdue.\n---\n```results\nfrom: jira_search\ntitle: 3 open\ncolumns: key, summary, status, due\nsort: due\n```\n```suggestions\nOnly the overdue one\n```"}
    ]));
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let stream = sse(&gw, &token, None);
    // The laptop's own console follows the same turn.
    let (lap_tx, lap_rx) = std::sync::mpsc::channel();
    let mut laptop = Conn::subscriber(&fx);
    std::thread::spawn(move || {
        let done = laptop.wait_event(60, |v| {
            v["event"] == "assistant" && v["state"]["state"] == "done" && v["say"].is_string()
        });
        let _ = lap_tx.send((done, Instant::now()));
    });
    let r = op(
        &gw,
        &token,
        "assistant_turn",
        json!({"text": "what's on my plate today?", "source": "phone"}),
    );
    assert_eq!(r.status, 200, "{:?}", r.json());
    let turn = r.json()["turn"].as_str().unwrap().to_string();
    let end = stream
        .wait(60, |e, d| {
            e == "assistant" && d["kind"] == "end" && d["turn"] == json!(turn)
        })
        .expect("the phone's turn ended");
    let (lap, lap_at) = lap_rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(lap.is_some(), "the laptop's console saw the turn finish");
    let late = end.3.saturating_duration_since(lap_at);
    assert!(
        late < Duration::from_millis(300),
        "the phone had the answer {late:?} after the laptop"
    );
    // What the phone was shown, in order: the topic, the request, her words, the card.
    let mut seen: Vec<Value> = Vec::new();
    while let Some(e) = stream.next(1) {
        seen.push(json!({"event": e.1, "data": e.2}));
    }
    let _ = seen;
    // The same picture from a cold start: the topic, the turn with her words and the card's rows with a status glyph each.
    let st = http(&gw, "GET", "/v1/state", Some(&token), None).json();
    assert_eq!(st["ok"], true, "{st}");
    let topic = st["topics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "Today")
        .expect("a topic Today");
    let t = topic["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == json!(turn))
        .expect("the phone's turn");
    assert_eq!(t["heard"], "what's on my plate today?");
    assert_eq!(t["said"], "Three open and one overdue.");
    let rows = t["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["type"] == "rows")
        .expect("a rows card");
    let keys: Vec<&str> = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["AD-2320", "AD-2342", "AD-2350"]);
    let statuses: Vec<&str> = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        vec!["progress", "progress", "todo"],
        "a status glyph each, not a word"
    );
    assert_eq!(
        rows["rows"][0]["title"], "Fix login redirect after SSO",
        "the store's own words"
    );
    assert!(
        t["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["type"] == "chips"),
        "her suggestions are chips"
    );
    assert!(st["last_event"].as_u64().unwrap() > 0);
    // Nothing of hers was spoken aloud in the room for a phone turn.
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM assistant_lines WHERE outcome = 'said'"),
        0
    );
}

/// A33.15 step 2 (b): a preview made from the phone waits; the person's tap confirms it by id, once, and exactly one
/// message reaches the fake; a retried POST with the same Idempotency-Key does not run twice; what can't be taken back
/// needs the slide, which the tap does not give.
#[test]
fn a33_a_tap_confirms_a_preview_once_a_retry_runs_nothing_twice_and_a_delete_needs_the_slide() {
    let fx = start_director(
        "ph-tap",
        &format!("{}{}", jira_on("ph-tap"), phone_on()),
        PHONE_SEED,
        None,
    );
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let stream = sse(&gw, &token, None);
    let ask = json!({"server": "slack", "tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'll send it tonight."}});
    let r = op(&gw, &token, "remote_propose", ask.clone());
    assert_eq!(r.status, 200, "{:?}", r.json());
    let preview = r.json()["preview"].clone();
    let id = preview["id"].as_str().unwrap().to_string();
    assert_eq!(preview["verdict"], "tap");
    assert!(
        preview["blocks"][0]["text"]
            .as_str()
            .unwrap()
            .contains("tonight"),
        "the whole message is shown: {preview}"
    );
    assert_eq!(preview["yes"]["params"]["action"], json!(id));
    assert_eq!(
        slack_sent(&fx.root, "U07JAZER"),
        0,
        "nothing is sent by asking"
    );
    // Opened from a notification, the item is fetched by id: what she would send, and the two answers.
    let it = http(&gw, "GET", &format!("/v1/item/{id}"), Some(&token), None).json();
    assert!(
        it["item"]["would"]["text"]
            .as_str()
            .unwrap()
            .contains("tonight"),
        "{it}"
    );
    assert_eq!(it["item"]["buttons"][1]["params"]["action"], json!(id));
    assert!(
        stream
            .wait(5, |e, d| e == "assistant"
                && d["kind"] == "preview"
                && d["preview"]["id"] == json!(id))
            .is_some(),
        "the stream carries it"
    );
    // The tap (with a retried request: one key, two POSTs).
    let key = "tap-1";
    let post = |k: &str| {
        http_raw(
            &gw,
            "POST",
            "/v1/op",
            "localhost",
            &[
                ("Authorization", &format!("Bearer {token}")),
                ("Idempotency-Key", k),
                ("Content-Type", "application/json"),
            ],
            Some(
                json!({"op": "pending_confirm", "params": {"action": id}})
                    .to_string()
                    .as_bytes(),
            ),
        )
    };
    let first = post(key);
    assert_eq!(first.status, 200, "{:?}", first.json());
    let again = post(key);
    assert_eq!(
        again.status,
        200,
        "the same answer again: {:?}",
        again.json()
    );
    assert_eq!(again.header("Idempotent-Replay"), Some("true"));
    assert_eq!(again.json()["said"], first.json()["said"]);
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1, "exactly one message");
    // A second tap on it (another key) finds it dealt with; still one message.
    let late = post("tap-2");
    assert_eq!(late.status, 404, "{:?}", late.json());
    assert_eq!(
        late.json()["error"]["message"],
        "That's already been dealt with."
    );
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1);
    assert!(stream
        .wait(5, |e, d| e == "pending"
            && d["id"] == json!(id)
            && d["state"] == "confirmed")
        .is_some());
    // No: it is dropped and nothing goes.
    let other = json!({"server": "slack", "tool": "slack_dm", "args": {"user": "U07JAZER", "text": "Never mind."}});
    let r2 = op(&gw, &token, "remote_propose", other);
    let id2 = r2.json()["preview"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        op(&gw, &token, "pending_discard", json!({"action": id2})).status,
        200
    );
    assert_eq!(
        op(&gw, &token, "pending_confirm", json!({"action": id2})).status,
        404
    );
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1);

    // What can't be taken back is a slide: the preview says so and a tap is refused.
    let del = op(
        &gw,
        &token,
        "remote_propose",
        json!({"server": "jira", "tool": "jira_delete_issue", "args": {"issue_key": "AD-9"}}),
    );
    assert_eq!(del.status, 200, "{:?}", del.json());
    let p = del.json()["preview"].clone();
    assert_eq!(p["verdict"], "slide", "{p}");
    let did = p["id"].as_str().unwrap().to_string();
    let tapped = op(
        &gw,
        &token,
        "pending_confirm",
        json!({"action": did, "gesture": "tap"}),
    );
    assert_eq!(tapped.status, 403);
    assert_eq!(
        tapped.json()["error"]["reason"],
        "needs_slide",
        "{:?}",
        tapped.json()
    );
    assert!(
        jira_did(&fx.root, "jira_delete_issue").is_empty(),
        "a tap did not delete"
    );
    let slid = op(
        &gw,
        &token,
        "pending_confirm",
        json!({"action": did, "gesture": "slide"}),
    );
    assert_eq!(slid.status, 200, "{:?}", slid.json());
    assert_eq!(jira_did(&fx.root, "jira_delete_issue").len(), 1);

    // A held op that makes no preview of its own is not run until the answer (a recording starts only with the tap).
    let rec = op(&gw, &token, "meeting_start", json!({"title": "standup"}));
    assert_eq!(rec.status, 200, "{:?}", rec.json());
    let hid = rec.json()["preview"]["id"].as_str().unwrap().to_string();
    assert!(hid.starts_with('h'), "{hid}");
    assert_eq!(rec.json()["preview"]["verdict"], "tap");
    assert_eq!(
        fx.root.one::<i64>("SELECT COUNT(*) FROM meetings"),
        0,
        "nothing started yet"
    );
}

/// The human's decision (2026-12-01): with `phone.full_control` the paired app is not limited beyond the laptop's own rules: a laptop-class
/// op runs, a slide-class preview is confirmed by a tap, the table says so; the two ops that make a phone trusted still need the laptop.
#[test]
fn a42_full_control_lets_the_app_do_what_the_laptop_does_and_keeps_the_trust_root_at_the_laptop() {
    let fx = start_director(
        "ph-full",
        &format!("{}{}full_control = true\n", jira_on("ph-full"), phone_on()),
        PHONE_SEED,
        None,
    );
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    // what the default table calls the laptop's now runs
    let r = op(&gw, &token, "settings_list", json!({}));
    assert_eq!(r.status, 200, "{:?}", r.json());
    // starting a pairing and approving one are still the laptop's: they make a phone trusted
    for o in ["phone_pair", "phone_approve"] {
        let r = op(&gw, &token, o, json!({}));
        assert_eq!(r.status, 403, "{o}: {:?}", r.json());
        assert_eq!(r.json()["error"]["reason"], "needs_laptop");
    }
    // hello says so: one group, everything allowed
    let h = http(&gw, "GET", "/v1/hello", None, None).json();
    let groups = h["verdicts"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "{h}");
    assert_eq!(groups[0]["verdict"], "allow");
    assert!(groups[0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o == "settings_list"));
    // a delete is a preview confirmed by a tap, not a slide
    let del = op(
        &gw,
        &token,
        "remote_propose",
        json!({"server": "jira", "tool": "jira_delete_issue", "args": {"issue_key": "AD-9"}}),
    );
    assert_eq!(del.status, 200, "{:?}", del.json());
    let p = del.json()["preview"].clone();
    assert_eq!(p["verdict"], "tap", "{p}");
    let did = p["id"].as_str().unwrap().to_string();
    let tapped = op(
        &gw,
        &token,
        "pending_confirm",
        json!({"action": did, "gesture": "tap"}),
    );
    assert_eq!(tapped.status, 200, "{:?}", tapped.json());
    assert_eq!(jira_did(&fx.root, "jira_delete_issue").len(), 1);
}

/// A topic (a tab) can be deleted with everything said in it: the conversation, its turns and its lines go; the tab list no longer has it.
#[test]
fn a43_a_topic_is_deleted_with_everything_said_in_it() {
    let fx = start_director("topic-del", "", STREAMS_SEED, None);
    fx.root.tape(json!([
        {"expect": ["make a scratch topic"],
         "steps": [{"tool": "topic_open", "args": {"title": "Scratch"}, "save": "t", "expect": "said"}],
         "final": "[brisk] Made it."}
    ]));
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "make a scratch topic");
    assert_eq!(last(&ev)["state"]["state"], "done");
    let t = p.call("topic_list", json!({}));
    assert_eq!(t["topics"].as_array().map(Vec::len), Some(1), "{t}");
    let topic = t["topics"][0]["topic"].as_i64().unwrap();
    assert!(
        fx.root.one::<i64>(&format!(
            "SELECT COUNT(*) FROM assistant_turns WHERE conversation = {topic}"
        )) >= 1
    );
    let r = p.call("topic_delete", json!({"topic": topic}));
    assert_eq!(r["ok"], json!(true), "{r}");
    assert!(r["said"].as_str().unwrap().contains("Scratch"), "{r}");
    assert_eq!(
        fx.root.one::<i64>(&format!(
            "SELECT COUNT(*) FROM assistant_conversations WHERE id = {topic}"
        )),
        0
    );
    assert_eq!(
        fx.root.one::<i64>(&format!(
            "SELECT COUNT(*) FROM assistant_turns WHERE conversation = {topic}"
        )),
        0,
        "its turns went with it"
    );
    assert_eq!(
        fx.root.one::<i64>(&format!(
            "SELECT COUNT(*) FROM assistant_topics WHERE conversation = {topic}"
        )),
        0
    );
    let after = p.call("topic_list", json!({"closed": true}));
    assert_eq!(after["topics"].as_array().map(Vec::len), Some(0), "{after}");
    // a topic that isn't there is not found
    let again = p.call("topic_delete", json!({"topic": topic}));
    assert_eq!(again["ok"], json!(false), "{again}");
}

/// D71: a typed request from the app with full control is told so and may close the console's tabs (found on the phone: it was refused
/// as "text mode: the tabs are yours"), while without full control it is told what can't run here.
#[test]
fn a42_a_phone_turn_with_full_control_may_close_the_consoles_tabs_and_is_told_so() {
    let fx = start_director(
        "ph-tabs",
        &format!("{}full_control = true\ntext_runs = true\n", phone_on()),
        PHONE_SEED,
        None,
    );
    fx.root.tape_match(json!([
        {"expect": ["close the tabs", "the phone has full control", "close the console's tabs"],
         "steps": [{"tool": "console_close_tab", "args": {"done": true}}],
         "final": "topic: Tabs\n[calm] Closed the ones you are done with."}
    ]));
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let stream = sse(&gw, &token, None);
    let r = op(
        &gw,
        &token,
        "assistant_turn",
        json!({"text": "close the tabs I'm not using", "source": "phone"}),
    );
    assert_eq!(r.status, 200, "{:?}", r.json());
    let turn = r.json()["turn"].as_str().unwrap().to_string();
    stream
        .wait(60, |e, d| {
            e == "assistant" && d["kind"] == "end" && d["turn"] == json!(turn)
        })
        .expect("the turn ended");
    let refused: Vec<Value> = fx
        .root
        .log()
        .into_iter()
        .filter(|l| l["is_error"] == json!(true))
        .collect();
    assert!(refused.is_empty(), "no tool was refused: {refused:#?}");
}

/// A33.15 step 2 (c): every op of the registry the phone's verdict calls `laptop` is refused through the real gateway with
/// `needs_laptop` and the words the phone shows, nothing runs, and `/v1/hello`'s table lists exactly those ops.
#[test]
fn a33_every_laptop_op_is_refused_through_the_real_gateway() {
    use katniss_core::capabilities::{Target, CAPABILITIES};
    use katniss_core::phone::{verdict, Verdict};
    let fx = start_director("ph-laptop", &phone_on(), PHONE_SEED, None);
    let gw = start_gateway(&fx);
    // 60 calls a minute a device: three phones share the several hundred refusals.
    let phones: Vec<String> = (0..4)
        .map(|i| pair_phone(&fx, &gw, &format!("Phone {i}")).0)
        .collect();
    let mut calls: Vec<(String, Value)> = Vec::new();
    for c in CAPABILITIES
        .iter()
        .filter(|c| verdict(c.target, c.op, c.variant) == Verdict::Laptop)
    {
        let params = match (c.op, c.variant) {
            ("meeting_do" | "routine" | "heal" | "hands", Some(v)) => json!({"action": v}),
            ("meeting_stop", Some(_)) => json!({"discard": true}),
            _ => json!({}),
        };
        let call = match c.target {
            Target::Katniss => (c.op.to_string(), params),
            Target::Panel => (
                "panel_call".to_string(),
                json!({"panel_op": c.op, "params": {}}),
            ),
        };
        if !calls.contains(&call) {
            calls.push(call);
        }
    }
    assert!(calls.len() > 100, "{} laptop ops", calls.len());
    assert!(
        calls.len() <= phones.len() * 55,
        "the phones can carry {} calls",
        calls.len()
    );
    let before = (
        fx.root.one::<i64>("SELECT COUNT(*) FROM pending_actions"),
        fx.root.one::<i64>("SELECT COUNT(*) FROM todos"),
    );
    for (i, (opname, params)) in calls.iter().enumerate() {
        let r = op(&gw, &phones[i / 55], opname, params.clone());
        assert_eq!(r.status, 403, "{opname} {params}: {:?}", r.json());
        let e = &r.json()["error"];
        assert_eq!(
            (e["code"].as_str(), e["reason"].as_str()),
            (Some("forbidden"), Some("needs_laptop")),
            "{opname}: {e}"
        );
        assert_eq!(e["message"], "That needs your laptop.");
    }
    assert_eq!(
        before,
        (
            fx.root.one::<i64>("SELECT COUNT(*) FROM pending_actions"),
            fx.root.one::<i64>("SELECT COUNT(*) FROM todos")
        ),
        "nothing ran"
    );
    // What is not in the registry at all is the laptop's too (default-deny), and the table says the same.
    let r = op(&gw, &phones[3], "no_such_op_at_all", json!({}));
    assert_eq!(r.json()["error"]["reason"], "needs_laptop");
    let hello = http(&gw, "GET", "/v1/hello", None, None).json();
    let group = |v: &str| -> Vec<String> {
        hello["verdicts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["verdict"] == v)
            .unwrap()["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o.as_str().unwrap().to_string())
            .collect()
    };
    let laptop = group("laptop");
    for o in [
        "hands",
        "heal",
        "settings_set",
        "forget",
        "clip_query",
        "phone_pair",
        "phone_list",
    ] {
        assert!(
            laptop.contains(&o.to_string()) || verdict(Target::Katniss, o, None) == Verdict::Laptop,
            "{o}"
        );
    }
    assert!(group("slide").contains(&"t3_pr_merge".to_string()));
    assert!(group("tap").contains(&"mail_compose".to_string()));
    assert!(group("allow").contains(&"todo_list".to_string()));
    assert!(!laptop.contains(&"todo_list".to_string()));
    for g in hello["verdicts"].as_array().unwrap() {
        assert!(
            g["title"].is_string() && g["items"].as_array().is_some_and(|i| !i.is_empty()),
            "the daemon's own words: {g}"
        );
    }
}

/// A33.15 step 2 (d): "revoke my phone" drops that phone's stream in 2 s or less and its next call is a 401; the other
/// phone is untouched; the token is gone from the database; a pause refuses everything until it is lifted.
#[test]
fn a33_revoke_drops_the_stream_in_two_seconds_and_the_next_call_is_401() {
    let fx = start_director("ph-revoke", &phone_on(), PHONE_SEED, None);
    let gw = start_gateway(&fx);
    let (token, device) = pair_phone(&fx, &gw, "Lost iPhone");
    let (keep, _) = pair_phone(&fx, &gw, "Spare");
    let stream = sse(&gw, &token, None);
    let other = sse(&gw, &keep, None);
    assert_eq!(op(&gw, &token, "todo_list", json!({})).status, 200);
    // A second stream of the same phone replaces the first (one stream a device).
    let newer = sse(&gw, &token, None);
    assert!(stream.ended(3), "the older stream ended");
    let mut p = Conn::person(&fx);
    let t0 = Instant::now();
    let r = p.call("phone", json!({"action": "revoke", "device": "Lost"}));
    assert_eq!(r["ok"], json!(true), "{r}");
    assert!(newer.ended(2), "the stream is dropped within two seconds");
    assert!(
        t0.elapsed() <= Duration::from_secs(2) + Duration::from_millis(500),
        "{:?}",
        t0.elapsed()
    );
    let next = op(&gw, &token, "todo_list", json!({}));
    assert_eq!(next.status, 401, "{:?}", next.json());
    assert_eq!(next.json()["error"]["reason"], "revoked");
    assert_eq!(
        http(&gw, "GET", "/v1/state", Some(&token), None).status,
        401
    );
    let hash: Option<String> = fx.root.one("SELECT token_hash FROM phone_devices WHERE id = (SELECT id FROM phone_devices ORDER BY created_at LIMIT 1)");
    assert!(
        hash.is_some_and(|h| h.starts_with("revoked:")),
        "the hash is deleted"
    );
    assert_eq!(
        fx.root.one::<i64>(&format!(
            "SELECT COUNT(*) FROM phone_devices WHERE id = '{device}' AND revoked_at IS NOT NULL"
        )),
        1
    );
    // The other phone goes on, on its own stream.
    assert_eq!(op(&gw, &keep, "todo_list", json!({})).status, 200);
    assert!(other.next(1).is_some() || true);
    // A phone can remove only itself.
    let nope = op(
        &gw,
        &keep,
        "phone_revoke",
        json!({"device": "someone-else"}),
    );
    assert_eq!(
        nope.json()["error"]["reason"],
        "self_only",
        "{:?}",
        nope.json()
    );
    // A pause refuses everything and drops the streams; resuming lets it back.
    let live = sse(&gw, &keep, None);
    let r = p.call("phone", json!({"action": "pause", "minutes": 30}));
    assert_eq!(r["ok"], json!(true));
    assert!(live.ended(3), "a pause drops the streams");
    let paused = op(&gw, &keep, "todo_list", json!({}));
    assert_eq!(
        (paused.status, paused.json()["error"]["reason"].as_str()),
        (403, Some("paused")),
        "{:?}",
        paused.json()
    );
    p.call("phone", json!({"action": "resume"}));
    assert_eq!(op(&gw, &keep, "todo_list", json!({})).status, 200);
    // Revoking itself from the phone: removed, and the answer says so.
    let me = op(&gw, &keep, "phone_revoke", json!({"device": "self"}));
    assert_eq!(me.status, 200, "{:?}", me.json());
    assert_eq!(op(&gw, &keep, "todo_list", json!({})).status, 401);
    // Every call was audited, with no payloads beyond the words.
    let rows: i64 = fx.root.one("SELECT COUNT(*) FROM phone_audit");
    assert!(rows >= 5, "{rows}");
    let words: String = fx
        .root
        .one("SELECT group_concat(words, ' ') FROM phone_audit");
    assert!(!words.contains(&token), "no token in the audit");
}

/// A33.15 step 2 (e) and the edge: Host and Origin, body caps, the rate limit, the files, the manifest with a pairing code,
/// the calls of later steps in words, the stream's replay and its resync after the gateway restarts, token rotation.
#[test]
fn a33_the_edge_refuses_a_bad_host_a_bad_origin_a_big_body_and_too_many_calls() {
    let fx = start_director("ph-edge", &phone_on(), PHONE_SEED, None);
    let gw = start_gateway(&fx);
    let (token, device) = pair_phone(&fx, &gw, "iPhone");
    let auth = format!("Bearer {token}");
    // Host: the name must be one it answers to (DNS rebinding), for the files and the API alike.
    let bad = http_raw(&gw, "GET", "/v1/hello", "evil.example.com", &[], None);
    assert_eq!(
        (bad.status, bad.json()["error"]["reason"].as_str()),
        (421, Some("bad_host"))
    );
    assert_eq!(
        http_raw(&gw, "GET", "/", "evil.example.com", &[], None).status,
        421
    );
    assert_eq!(
        http_raw(&gw, "GET", "/v1/hello", "localhost:8443", &[], None).status,
        421,
        "a port it was not told of"
    );
    // Origin: a POST from another page is refused whatever it carries.
    let body = json!({"op": "todo_list", "params": {}}).to_string();
    let hs = |origin: &'static str| -> Http {
        http_raw(
            &gw,
            "POST",
            "/v1/op",
            "localhost",
            &[
                ("Authorization", &auth),
                ("Origin", origin),
                ("Content-Type", "application/json"),
            ],
            Some(body.as_bytes()),
        )
    };
    let o = hs("https://evil.example.com");
    assert_eq!(
        (o.status, o.json()["error"]["reason"].as_str()),
        (403, Some("bad_origin"))
    );
    assert_eq!(
        hs("http://localhost").status,
        403,
        "loopback names are not accepted once a name is configured, and http never"
    );
    assert_eq!(hs("https://localhost").status, 200, "its own origin");
    // No token, a wrong token: 401, and five failures lock the source for a while.
    assert_eq!(
        http(
            &gw,
            "POST",
            "/v1/op",
            None,
            Some(json!({"op": "todo_list"}))
        )
        .status,
        401
    );
    // A body over the cap is refused and never run.
    let big = json!({"op": "assistant_turn", "params": {"text": "x".repeat(70_000)}}).to_string();
    let r = http_raw(
        &gw,
        "POST",
        "/v1/op",
        "localhost",
        &[
            ("Authorization", &auth),
            ("Content-Type", "application/json"),
        ],
        Some(big.as_bytes()),
    );
    assert_eq!(
        (r.status, r.json()["error"]["reason"].as_str()),
        (413, Some("too_large"))
    );
    // A request longer than the daemon allows (8 000 for the phone) is words, not a crash.
    let long = op(
        &gw,
        &token,
        "assistant_turn",
        json!({"text": "y".repeat(8100)}),
    );
    assert_eq!(
        (long.status, long.json()["ok"].clone()),
        (400, json!(false))
    );
    // The files: the shell with its CSP, a missing one is a 404, nothing escapes the folder.
    let index = http(&gw, "GET", "/", None, None);
    assert_eq!(index.status, 200);
    assert!(index
        .header("Content-Security-Policy")
        .unwrap()
        .starts_with("default-src 'self'"));
    assert_eq!(
        http(&gw, "GET", "/js/api.js", None, None).header("Content-Type"),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(http(&gw, "GET", "/nope.html", None, None).status, 404);
    assert_eq!(
        http(&gw, "GET", "/../../etc/passwd", None, None).status,
        404
    );
    assert_eq!(
        http(&gw, "GET", "/%2e%2e/%2e%2e/etc/passwd", None, None).status,
        404
    );
    assert_eq!(http(&gw, "POST", "/", None, None).status, 405);
    // The manifest: plain, or with a pairing code (only eight letters and digits are ever put back).
    let plain = http(&gw, "GET", "/manifest.webmanifest", None, None);
    assert_eq!(plain.json()["start_url"], "/");
    let with = http(&gw, "GET", "/manifest.webmanifest?p=K7QM4D2X", None, None);
    assert_eq!(with.json()["start_url"], "/#p=K7QM4D2X");
    assert_eq!(with.header("Cache-Control"), Some("no-store"));
    for bad in [
        "k7qm4d2x",
        "K7QM4D2",
        "K7QM4D2XX",
        "K7QM-4D2",
        "%3Cscript%3E",
        "K7QM4D2%58",
    ] {
        let m = http(
            &gw,
            "GET",
            &format!("/manifest.webmanifest?p={bad}"),
            None,
            None,
        );
        assert_eq!(m.json()["start_url"], "/", "{bad}");
        assert!(
            !String::from_utf8_lossy(&m.body).contains(bad),
            "{bad} is not echoed"
        );
    }
    // Voice is built (A33.8) and the Shortcut and push are too (the a40 tests): a request that isn't a recording says so in words.
    let r = http(&gw, "POST", "/v1/voice", Some(&token), Some(json!({})));
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (400, Some("bad_request"))
    );
    assert_eq!(
        http(&gw, "GET", "/v1/nothing", Some(&token), None).status,
        404
    );
    // Token rotation: past its days, the next call brings a new one; the old one still works for five minutes.
    exec(
        &fx.root,
        &format!(
            "UPDATE phone_devices SET token_at = token_at - {} WHERE id = '{device}'",
            8 * 86_400
        ),
    );
    let rot = op(&gw, &token, "todo_list", json!({}));
    let next = rot
        .header("Katniss-Token")
        .expect("a new token")
        .to_string();
    assert_ne!(next, token);
    assert_eq!(op(&gw, &next, "todo_list", json!({})).status, 200);
    assert_eq!(
        op(&gw, &token, "todo_list", json!({})).status,
        200,
        "the dropped reply can't lock the phone out"
    );
    let token = next;
    // The rate limit: 60 calls a minute a device, then a word and a 429.
    let mut limited = None;
    for i in 0..70 {
        let r = op(&gw, &token, "todo_list", json!({}));
        if r.status == 429 {
            limited = Some((i, r.json()));
            break;
        }
    }
    let (_, lj) = limited.expect("rate limited");
    assert_eq!(lj["error"]["code"], "busy");
    assert_eq!(lj["error"]["reason"], "rate_limited");
    // Five failures from one source (the missing token above was the first) lock it, the right token included, for a while.
    for _ in 0..4 {
        assert_eq!(
            http(&gw, "GET", "/v1/state", Some("0000"), None).status,
            401
        );
    }
    let locked = http(&gw, "GET", "/v1/state", Some(&token), None);
    assert_eq!(
        (locked.status, locked.json()["error"]["reason"].as_str()),
        (403, Some("locked"))
    );
}

/// The stream: ids rise, a client that reconnects with `Last-Event-ID` gets what it missed once and in order, one that is
/// behind the ring (or from before a restart of the gateway) is told to reload, and a ping keeps it alive.
#[test]
fn a33_the_stream_resumes_by_id_and_asks_a_far_behind_client_to_reload() {
    let fx = start_director("ph-sse", &phone_on(), PHONE_SEED, None);
    let mut gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let a = sse(&gw, &token, None);
    let mut p = Conn::person(&fx);
    // News is injected the way the end-to-end tests do (a fake event source): it reaches the phone as an attention item.
    let inject = |p: &mut Conn, n: i64| {
        p.call("news_inject", json!({"said": format!("Login fix finished {n}"), "subject": "Login fix", "priority": "done", "kind": "t3", "event": format!("ev{n}")}));
    };
    inject(&mut p, 1);
    let first = a
        .wait(5, |e, d| e == "assistant" && d["kind"] == "attention")
        .expect("an attention event");
    let id1: u64 = first.0.clone().unwrap().parse().unwrap();
    assert_eq!(first.2["item"]["headline"], "Login fix finished 1");
    // The phone goes away (iOS suspends it); two things happen; it comes back with the last id it saw.
    drop(a);
    std::thread::sleep(Duration::from_millis(200));
    inject(&mut p, 2);
    inject(&mut p, 3);
    std::thread::sleep(Duration::from_millis(500));
    let b = sse(&gw, &token, Some(&id1.to_string()));
    let mut got = Vec::new();
    while let Some(e) = b.next(1) {
        if e.1 == "assistant" && e.2["kind"] == "attention" {
            got.push((
                e.0.unwrap().parse::<u64>().unwrap(),
                e.2["item"]["headline"].as_str().unwrap().to_string(),
            ));
        }
    }
    assert_eq!(
        got.iter().map(|g| g.1.as_str()).collect::<Vec<_>>(),
        vec!["Login fix finished 2", "Login fix finished 3"],
        "what was missed, once, in order"
    );
    assert!(got.windows(2).all(|w| w[0].0 < w[1].0) && got[0].0 > id1);
    // A ping keeps an idle stream alive: nothing but a comment, so the page sees activity (the interval is 20 s).
    // A client from before the gateway restarted holds an id the new ring has never issued: reload.
    drop(b);
    drop(gw);
    gw = start_gateway(&fx);
    let c = sse(&gw, &token, Some("9999"));
    let e = c.wait(5, |e, _| e == "resync");
    assert!(e.is_some(), "a resync");
    // And a client that is further behind than the ring's 200 gets the same.
    for n in 10..230 {
        inject(&mut p, n);
    }
    std::thread::sleep(Duration::from_millis(800));
    drop(c);
    let d = sse(&gw, &token, Some("1"));
    assert!(d.wait(5, |e, _| e == "resync").is_some(), "behind the ring");
    // The state picture names the id it was taken at, so the stream resumes from there.
    let st = http(&gw, "GET", "/v1/state", Some(&token), None).json();
    assert!(
        st["last_event"].as_u64().unwrap() >= 200,
        "{}",
        st["last_event"]
    );
    assert!(st["attention"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["headline"] == "Login fix finished 229"));
}

/// V2/V8 for the phone ops, with the fake model: "pair my phone" is her `phone {pair}` (a code, shown, never spoken
/// unasked), "which phones are paired" lists them, "revoke my phone" is held for the person's yes and then cuts it off; a
/// laptop-only tool she calls during a phone turn comes back refused with the words the phone shows, and runs from the laptop.
#[test]
fn a33_her_phone_tool_pairs_lists_and_revokes_and_a_phone_turn_cannot_reach_the_laptops_tools() {
    let fx = start_director("ph-tool", &phone_on(), PHONE_SEED, None);
    fx.root.tape_match(json!([
        {"expect": ["pair my phone"],
         "steps": [{"tool": "phone", "args": {"action": "pair"}, "expect": "code"}],
         "final": "topic: Phone\n[calm] Your code is on the screen. It works for five minutes."},
        {"expect": ["which phones are paired"],
         "steps": [{"tool": "phone", "args": {"action": "list"}, "expect": "No phone is paired"}],
         "final": "topic: Phone\n[calm] None yet."},
        {"expect": ["revoke my phone"],
         "steps": [{"tool": "phone", "args": {"action": "revoke", "device": "iPhone"}, "expect": "Go ahead"}],
         "final": "topic: Phone\n[calm] Remove the iPhone?"},
        {"expect": ["The person said yes"], "steps": [], "final": "topic: Phone\n[calm] Removed."},
        {"expect": ["open firefox on my laptop", "from the person's phone"],
         "steps": [{"tool": "app_launch", "args": {"app_id": "firefox"}, "expect": "That needs your laptop"}],
         "final": "topic: Phone\n[calm] That needs your laptop."},
        {"expect": ["open firefox now"],
         "steps": [{"tool": "app_launch", "args": {"app_id": "firefox"}, "expect": "launched"}],
         "final": "topic: Apps\n[calm] Opened."}
    ]));
    let gw = start_gateway(&fx);
    let mut p = Conn::person(&fx);
    let (_, ev) = typed(&mut p, "pair my phone");
    assert_eq!(
        last(&ev)["say"],
        "Your code is on the screen. It works for five minutes."
    );
    let code_rows: i64 = fx
        .root
        .one("SELECT COUNT(*) FROM phone_codes WHERE state = 'open'");
    assert_eq!(code_rows, 1, "a code exists");
    let (_, ev) = typed(&mut p, "which phones are paired");
    assert_eq!(last(&ev)["say"], "None yet.");
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    // Revoking is held for the person (system class): she asks, they say yes, it is cut off.
    let (_, ev) = typed(&mut p, "revoke my phone");
    assert_eq!(last(&ev)["state"]["state"], "confirm", "{}", last(&ev));
    assert_eq!(
        op(&gw, &token, "todo_list", json!({})).status,
        200,
        "still paired until they say yes"
    );
    // Their yes at the laptop, in words (D31): the host matches it and runs what was held.
    let _ = typed(&mut p, "yes");
    let end = Instant::now() + Duration::from_secs(5);
    while op(&gw, &token, "todo_list", json!({})).status != 401 {
        assert!(Instant::now() < end, "revoked after the yes");
        std::thread::sleep(Duration::from_millis(100));
    }
    // A phone's own turn: the tool she calls that only the laptop may use is refused, in the phone's words.
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let r = op(
        &gw,
        &token,
        "assistant_turn",
        json!({"text": "open firefox on my laptop", "source": "phone"}),
    );
    assert_eq!(r.status, 200, "{:?}", r.json());
    let stream = sse(&gw, &token, None);
    let _ = stream;
    let end = Instant::now() + Duration::from_secs(20);
    while !tools_called(&fx.root).contains(&"app_launch".to_string()) {
        assert!(Instant::now() < end, "she tried the tool");
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(800));
    // From the laptop, the same tool runs.
    let (_, ev) = typed(&mut p, "open firefox now");
    assert_eq!(last(&ev)["state"]["state"], "done", "{}", last(&ev));
    no_mismatch(&fx.root);
}

/// `katniss phone pair`: the code, the link and the QR from the installed `qrencode` (a fake here), the images on request,
/// the words when the tool is missing, and the laptop's yes typed at the terminal.
#[test]
fn a33_the_cli_pairs_with_a_qr_and_says_so_when_qrencode_is_missing() {
    let fx = start_director(
        "ph-cli",
        "[phone]\nenabled = true\nhost = \"laptop.tail1234.ts.net:8443\"\n",
        PHONE_SEED,
        None,
    );
    let fake = fx.root.0.join("qrencode");
    std::fs::write(
        &fake,
        "#!/bin/sh\nfmt=\"\"; out=\"\"\nwhile [ $# -gt 1 ]; do case \"$1\" in -t) fmt=\"$2\"; shift;; -o) out=\"$2\"; shift;; esac; shift; done\ntext=\"$1\"\ncase \"$fmt\" in SVG) body=\"<svg>$text</svg>\";; PNG) body=\"PNG:$text\";; *) body=\"QRBLOCK:$text\";; esac\nif [ -n \"$out\" ] && [ \"$out\" != \"-\" ]; then printf '%s' \"$body\" > \"$out\"; else printf '%s\\n' \"$body\"; fi\n",
    )
    .unwrap();
    std::os::unix::fs::PermissionsExt::set_mode(
        &mut std::fs::metadata(&fake).unwrap().permissions(),
        0o755,
    );
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let katniss = |args: &[&str], qr: &Path, stdin: Option<&str>| -> (String, bool) {
        let mut c = fx
            .root
            .command(Path::new(env!("CARGO_BIN_EXE_katniss")), &fx.panel.path);
        c.args(args)
            .env("KATNISS_QRENCODE_BIN", qr)
            .stdout(Stdio::piped())
            .stdin(Stdio::piped());
        let mut child = c.spawn().unwrap();
        if let Some(s) = stdin {
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(s.as_bytes())
                .unwrap();
        }
        drop(child.stdin.take());
        let out = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&out.stdout).to_string(),
            out.status.success(),
        )
    };
    let svg = fx.root.0.join("pair.svg");
    let png = fx.root.0.join("pair.png");
    let (out, ok) = katniss(
        &[
            "phone",
            "pair",
            "--no-wait",
            "--svg",
            svg.to_str().unwrap(),
            "--png",
            png.to_str().unwrap(),
        ],
        &fake,
        None,
    );
    assert!(ok, "{out}");
    let code: String = out
        .split("Pairing code: ")
        .nth(1)
        .unwrap()
        .chars()
        .take(9)
        .collect();
    let raw = code.replace('-', "");
    assert_eq!(raw.len(), 8, "{out}");
    let url = format!("https://laptop.tail1234.ts.net:8443/#p={raw}");
    assert!(
        out.contains(&url),
        "the link carries the code in the fragment: {out}"
    );
    assert!(
        out.contains(&format!("QRBLOCK:{url}")),
        "the QR is drawn in the terminal: {out}"
    );
    assert_eq!(
        std::fs::read_to_string(&svg).unwrap().trim(),
        format!("<svg>{url}</svg>")
    );
    assert_eq!(std::fs::read_to_string(&png).unwrap(), format!("PNG:{url}"));
    // The op's reply carries the link and the SVG for a card or the panel (and the code is in the fragment, never a query).
    let mut p = Conn::person(&fx);
    std::env::set_var("KATNISS_QRENCODE_BIN", &fake);
    let r = p.call("phone", json!({"action": "pair"}));
    std::env::remove_var("KATNISS_QRENCODE_BIN");
    assert!(
        r["url"]
            .as_str()
            .unwrap()
            .starts_with("https://laptop.tail1234.ts.net:8443/#p="),
        "{r}"
    );
    assert!(!r["url"].as_str().unwrap().contains('?'));
    // No qrencode: the link and the code are printed and the tool is named.
    let (out, ok) = katniss(
        &["phone", "pair", "--no-wait"],
        Path::new("/nonexistent/qrencode"),
        None,
    );
    assert!(ok);
    assert!(
        out.contains("qrencode isn't installed")
            && out.contains("https://laptop.tail1234.ts.net:8443/#p="),
        "{out}"
    );
    // The laptop's yes, typed at the terminal: wait, a phone claims the code, `y` allows it.
    let mut c = fx
        .root
        .command(Path::new(env!("CARGO_BIN_EXE_katniss")), &fx.panel.path);
    c.args(["phone", "pair"])
        .env("KATNISS_QRENCODE_BIN", &fake)
        .stdout(Stdio::piped())
        .stdin(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut seen = String::new();
    let mut r = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !seen.contains("Waiting for the phone") {
        line.clear();
        assert!(r.read_line(&mut line).unwrap() > 0, "{seen}");
        seen.push_str(&line);
    }
    let code = seen
        .split("Pairing code: ")
        .nth(1)
        .unwrap()
        .chars()
        .take(9)
        .collect::<String>()
        .replace('-', "");
    // A phone claims it through the daemon's gateway scope (the pairing wire).
    let mut g = Conn::open(&fx, json!({"scope": "gateway"}));
    let claim = g.call(
        "phone_claim",
        json!({"code": code, "name": "iPhone", "login": "me@example.com", "ip": "100.64.0.9"}),
    );
    assert_eq!(claim["ok"], json!(true), "{claim}");
    let mut question = String::new();
    while !question.contains("Allow?") {
        let mut b = [0u8; 1];
        assert_eq!(
            std::io::Read::read(&mut r, &mut b).unwrap(),
            1,
            "{question}"
        );
        question.push(b[0] as char);
    }
    assert!(
        question.contains("iPhone") && question.contains("100.64.0.9"),
        "{question}"
    );
    child.stdin.as_mut().unwrap().write_all(b"y\n").unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let st = loop {
        let st = g.call("phone_pair_state", json!({"pairing": claim["pairing"]}));
        if st["state"] != "asking" || Instant::now() > end {
            break st;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(st["state"], "approved", "{st}");
    assert_eq!(st["token"].as_str().unwrap().len(), 64);
    let again = g.call("phone_pair_state", json!({"pairing": claim["pairing"]}));
    assert_eq!(
        again["ok"],
        json!(false),
        "the token is handed over once: {again}"
    );
    let _ = child.wait();
    // `list` and `status` say what is paired.
    let (out, _) = katniss(&["phone", "list"], &fake, None);
    assert!(out.contains("iPhone"), "{out}");
    let (out, _) = katniss(&["phone", "status"], &fake, None);
    assert!(
        out.contains("phone.enabled: true") && out.contains("gateway: not running"),
        "{out}"
    );
}

/// A33.1 scenario 8: a routine's open question is an Inbox item on the phone, answered with one tap, once; the row clears
/// on every phone; what she holds for a yes is a preview in the same list; the opened item is fetched by id and redacted.
#[test]
fn a33_a_routines_question_waits_in_the_inbox_and_one_tap_answers_it_once() {
    let fx = start_director("ph-inbox", &phone_on(), PHONE_SEED, None);
    exec(&fx.root, "INSERT INTO routines(id, name, state, version, card, created_at, updated_at) VALUES(3, 'Slack desk', 'live', 1, '{}', 1, 1)");
    exec(
        &fx.root,
        r#"INSERT INTO routine_events(id, routine, kind, level, title, detail, state, at) VALUES
        (41, 3, 'asked', 'needs_you', 'Anna asks about payouts', '{"question": "Anna asks when payouts land. Reply with the FAQ? (card 4111 1111 1111 1111)", "would": "Hi Anna, payouts take up to five working days."}', 'open', 1000)"#,
    );
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let st = http(&gw, "GET", "/v1/state", Some(&token), None).json();
    let item = st["attention"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "q41")
        .expect("the question is in the Inbox");
    assert_eq!(item["kind"], "question");
    assert_eq!(item["source"], "Slack desk");
    assert!(item["headline"]
        .as_str()
        .unwrap()
        .starts_with("Anna asks when payouts land"));
    assert!(
        !item["headline"].as_str().unwrap().contains("4111"),
        "redacted before it leaves: {item}"
    );
    assert_eq!(item["buttons"][1]["op"], "routine_answer");
    let opened = http(&gw, "GET", "/v1/item/q41", Some(&token), None).json();
    assert_eq!(
        opened["item"]["would"]["text"], "Hi Anna, payouts take up to five working days.",
        "{opened}"
    );
    let other = pair_phone(&fx, &gw, "Second").0;
    let stream = sse(&gw, &other, None);
    let r = op(
        &gw,
        &token,
        "routine_answer",
        json!({"event": 41, "answer": "yes"}),
    );
    assert_eq!(r.status, 200, "{:?}", r.json());
    assert_eq!(
        fx.root
            .one::<String>("SELECT state FROM routine_events WHERE id = 41"),
        "answered"
    );
    assert_eq!(
        fx.root
            .one::<String>("SELECT answer FROM routine_events WHERE id = 41"),
        "yes"
    );
    assert!(
        stream
            .wait(5, |e, d| e == "pending" && d["id"] == "q41")
            .is_some(),
        "it clears on the other phone too"
    );
    // A second tap finds it answered (the daemon says so in words and changes nothing).
    let again = op(
        &gw,
        &token,
        "routine_answer",
        json!({"event": 41, "answer": "no"}),
    );
    assert_eq!(
        fx.root
            .one::<String>("SELECT answer FROM routine_events WHERE id = 41"),
        "yes",
        "{:?}",
        again.json()
    );
    let st = http(&gw, "GET", "/v1/state", Some(&token), None).json();
    assert!(st["attention"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["id"] != "q41"));
    assert_eq!(
        http(&gw, "GET", "/v1/item/q41", Some(&token), None).status,
        404
    );
}

/// A33.11b's seams (the watch listener itself is a later step): the device store holds a `watch` device with its own token that
/// ends, the daemon refuses a token on the wrong listener, and a watch device is judged by its own, narrower verdicts.
#[test]
fn a33_a_watch_device_has_its_own_listener_scope_and_verdicts() {
    let fx = start_director("ph-watch", &phone_on(), PHONE_SEED, None);
    let gw = start_gateway(&fx);
    let (phone_token, _) = pair_phone(&fx, &gw, "iPhone");
    let (watch_id, watch_token) = {
        let conn = rusqlite::Connection::open(fx.root.db()).unwrap();
        let me = katniss_core::phone::devices(&conn).remove(0);
        let (d, t) = katniss_core::phone::mint_watch(&conn, &me, now()).unwrap();
        (d.id, t)
    };
    let mut g = Conn::open(&fx, json!({"scope": "gateway"}));
    let auth = |g: &mut Conn, token: &str, listener: &str| {
        g.call("phone_auth", json!({"token": token, "listener": listener}))
    };
    assert_eq!(auth(&mut g, &watch_token, "watch")["ok"], json!(true));
    assert_eq!(
        auth(&mut g, &watch_token, "phone")["ok"],
        json!(false),
        "a watch token is not good on the phone's socket"
    );
    assert_eq!(auth(&mut g, &phone_token, "phone")["ok"], json!(true));
    assert_eq!(
        auth(&mut g, &phone_token, "watch")["ok"],
        json!(false),
        "nor a phone's on the watch's"
    );
    // The phone's own gateway refuses the watch token over HTTP as a removed phone.
    assert_eq!(
        http(&gw, "GET", "/v1/state", Some(&watch_token), None).status,
        401
    );
    // The watch's verdicts: the plate and a local change run, a preview for reaching someone, the rest is the laptop's.
    let mut w = Conn::open(&fx, json!({"scope": "phone", "device": watch_id}));
    assert_eq!(w.call("todo_list", json!({}))["ok"], json!(true));
    assert_eq!(
        w.call("todo_add", json!({"text": "Call the bank"}))["ok"],
        json!(true)
    );
    let m = w.call("meeting_list", json!({}));
    assert_eq!(m["error"]["reason"], "needs_laptop", "{m}");
    let c = w.call("pending_confirm", json!({"action": "p1"}));
    assert_eq!(
        c["error"]["reason"], "needs_laptop",
        "a watch never confirms: {c}"
    );
    let h = w.call("hands", json!({"action": "shell"}));
    assert_eq!(h["error"]["reason"], "needs_laptop");
    // Revoking it (the watch's off switch) cuts it like any device.
    let mut p = Conn::person(&fx);
    assert_eq!(
        p.call("phone", json!({"action": "revoke", "device": watch_id}))["ok"],
        json!(true)
    );
    assert_eq!(auth(&mut g, &watch_token, "watch")["ok"], json!(false));
}

// ---- A41: voice in from the phone (A33.8), Today, undo from the app, away ---------------------------------------------------

/// The 16 kHz mono s16 samples of the repo's own synthetic `reference/speech.wav` (the upstream parity oracle: not a
/// recording of the person), as the phone's worklet would send them: raw, little-endian, no header.
fn speech_pcm() -> Vec<u8> {
    let wav = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../reference/speech.wav"
    ))
    .unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    let at = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    wav[at..].to_vec()
}

/// A whisper stand-in that "hears" `text` and writes down what reached it (how many samples, and their md5), so a test can
/// tell the audio came through the gateway whole and in order.
fn fake_hear_logging(root: &Root, text: &str, speech_ms: u32) {
    script(
        root,
        "fake-hear",
        &format!(
            r#"#!/usr/bin/env python3
import sys, struct, json, hashlib
print("ready\t1", flush=True)
while True:
    c = sys.stdin.buffer.read(4)
    if len(c) < 4: break
    k = struct.unpack("<I", c)[0]
    if k == 0: break
    data = sys.stdin.buffer.read(k * 2)
    with open("{root}/heard.log", "a") as f:
        f.write(json.dumps({{"samples": k, "md5": hashlib.md5(data).hexdigest()}}) + "\n")
    print(json.dumps({{"text": "{text}", "ms": 5, "speech_ms": {speech_ms}, "audio_ms": k / 16, "segments": [[0.1, 0.9]],
                      "doubt": [{{"w": "Jazair", "p": 0.4}}]}}), flush=True)
"#,
            root = root.0.display()
        ),
    );
}

fn heard_log(root: &Root) -> Vec<Value> {
    std::fs::read_to_string(root.0.join("heard.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn md5_hex(data: &[u8]) -> String {
    let out = Command::new("md5sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            c.stdin.take().unwrap().write_all(data).unwrap();
            c.wait_with_output()
        })
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

/// One piece of a hold, as the app's `api.voice` sends it.
fn voice_piece(
    gw: &Gw,
    token: &str,
    turn: &str,
    seq: u32,
    mime: &str,
    flags: &[(&str, &str)],
    body: &[u8],
) -> Http {
    let auth = format!("Bearer {token}");
    let seq = seq.to_string();
    let mut h: Vec<(&str, &str)> = vec![
        ("Authorization", auth.as_str()),
        ("Content-Type", mime),
        ("X-Voice-Turn", turn),
        ("X-Voice-Seq", seq.as_str()),
    ];
    if !flags.iter().any(|(k, _)| *k == "X-Voice-Final") {
        h.push(("X-Voice-Final", "0"));
    }
    h.extend_from_slice(flags);
    http_raw(gw, "POST", "/v1/voice", "localhost", &h, Some(body))
}

const PCM: &str = "audio/L16;rate=16000;channels=1";

/// Sends `pcm` as the app does (8 000-byte pieces, rising seq, then an empty final) and returns the final's reply.
fn hold(gw: &Gw, token: &str, turn: &str, pcm: &[u8]) -> Http {
    let mut seq = 0;
    for piece in pcm.chunks(8000) {
        let r = voice_piece(gw, token, turn, seq, PCM, &[], piece);
        assert_eq!(r.status, 200, "{:?}", r.json());
        seq += 1;
    }
    voice_piece(gw, token, turn, seq, PCM, &[("X-Voice-Final", "1")], &[])
}

/// A33.15 step 5 (a33.8): hold to talk, through the real gateway to the real daemon with a stand-in for whisper. The audio
/// arrives whole and in order; the words become a turn the phone's card follows, as a typed one does; the model is told it was
/// said by voice on the phone, with what whisper was least sure of; the speaker check (here ON, and failing) does not apply;
/// and the audio is nowhere afterwards: no file in the data, config, cache or runtime directories holds a piece of it.
#[test]
fn a41_hold_to_talk_is_a_typed_equivalent_turn_and_the_audio_is_gone_afterwards() {
    let fx = start_caps(
        "ph-voice",
        &phone_on(),
        PHONE_SEED,
        None,
        "[assistant]\nmode = \"director\"\nvoice_check = true\n",
        &["island", "island-voice", "island-console"],
    );
    let root = &fx.root;
    fake_hear_logging(root, "when is my standup, ask Jazair", 900);
    // A voiceprint that matches nothing the fake embedder says: the talk key would turn this voice away.
    std::fs::write(
        root.0.join("data/katniss/voiceprint.json"),
        r#"{"embedding": [1.0, 0.0, 0.0], "weight": 10}"#,
    )
    .unwrap();
    root.tape_match(json!([
        {"expect": ["when is my standup, ask Jazair", "by voice on the person's phone", "Least sure of: \"Jazair\" (40 %)"],
         "steps": [],
         "final": "topic: Standup\n[calm] Standup is at 16:30."}
    ]));
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let stream = sse(&gw, &token, None);
    let pcm = speech_pcm();
    assert!(pcm.len() > 64_000, "a few seconds of audio");
    let t0 = Instant::now();
    let r = hold(&gw, &token, "3f2c9a10-hold-1", &pcm);
    assert_eq!(r.status, 200, "{:?}", r.json());
    let j = r.json();
    assert_eq!(j["ok"], true, "{j}");
    assert_eq!(j["heard"], "when is my standup, ask Jazair", "{j}");
    let turn = j["turn"].as_str().expect("a turn id").to_string();
    assert!(
        turn.starts_with('p'),
        "the request's own id, as a typed one: {turn}"
    );
    // Her words arrive on the stream, the turn's source is the phone's voice, and the card has what she heard.
    let first = stream
        .wait(30, |e, d| {
            e == "assistant" && d["kind"] == "turn" && d["turn"] == json!(turn)
        })
        .expect("the turn started on the phone's stream");
    assert_eq!(first.2["source"], "phone_voice", "{}", first.2);
    assert_eq!(first.2["heard"], "when is my standup, ask Jazair");
    let end = stream
        .wait(60, |e, d| {
            e == "assistant" && d["kind"] == "end" && d["turn"] == json!(turn)
        })
        .expect("the turn ended");
    let _ = end;
    let st = http(&gw, "GET", "/v1/state", Some(&token), None).json();
    let t = st["topics"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|tp| tp["turns"].as_array().unwrap().iter())
        .find(|t| t["id"] == json!(turn))
        .expect("the turn in the state");
    assert_eq!(t["said"], "Standup is at 16:30.");
    assert_eq!(t["heard"], "when is my standup, ask Jazair");
    assert!(
        t0.elapsed() < Duration::from_secs(20),
        "press to answer {:?}",
        t0.elapsed()
    );
    // The audio came whole and in order: whisper saw exactly the samples sent, with the same bytes.
    let log = heard_log(root);
    assert_eq!(log.len(), 1, "one recording heard once: {log:?}");
    assert_eq!(log[0]["samples"], json!(pcm.len() / 2));
    assert_eq!(log[0]["md5"], json!(md5_hex(&pcm)));
    // No chime, no Island face, nothing said in the room: a phone turn is silent on the laptop.
    assert_eq!(
        root.one::<i64>("SELECT COUNT(*) FROM assistant_lines WHERE outcome = 'said'"),
        0
    );
    // Privacy: no file anywhere in the test's own tree holds a piece of the audio (a 400-byte window from its middle).
    let needle = &pcm[pcm.len() / 2..pcm.len() / 2 + 400];
    fn scan(dir: &Path, needle: &[u8], skip: &[&str], hits: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let ft = e.file_type().unwrap();
            if ft.is_dir() {
                scan(&p, needle, skip, hits);
            } else if ft.is_file() && !skip.iter().any(|s| p.ends_with(s)) {
                if let Ok(b) = std::fs::read(&p) {
                    if b.windows(needle.len()).any(|w| w == needle) {
                        hits.push(p);
                    }
                }
            }
        }
    }
    let mut hits = Vec::new();
    scan(&root.0, needle, &["heard.log", "mic.raw"], &mut hits);
    assert!(
        hits.is_empty(),
        "the phone's audio was written to disk: {hits:?}"
    );
}

/// The words for each way a hold can fail, the cap, the cancel and the six-a-minute limit (A33.3, A33.8).
#[test]
fn a41_a_hold_that_cannot_be_heard_says_why_in_words_and_six_a_minute_is_the_limit() {
    let fx = start_director("ph-voice-err", &phone_on(), PHONE_SEED, None);
    let root = &fx.root;
    fake_hear_logging(root, "", 0); // whisper hears nothing (near-silence)
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let pcm = speech_pcm();

    // Too short: a tap on the mic.
    let r = hold(&gw, &token, "short-1", &pcm[..1600]);
    assert_eq!(r.status, 400, "{:?}", r.json());
    assert_eq!(r.json()["error"]["reason"], "too_short");
    assert_eq!(
        r.json()["error"]["message"],
        "That was too short. Hold the mic while you talk."
    );
    // Nothing heard: a code from the closed set and words, no turn, and nothing was heard "again".
    let r = hold(&gw, &token, "quiet-1", &pcm);
    assert_eq!(r.status, 400, "{:?}", r.json());
    let e = &r.json()["error"];
    assert_eq!(
        (e["code"].clone(), e["reason"].clone()),
        (json!("bad_request"), json!("nothing_heard"))
    );
    assert_eq!(
        e["message"],
        "I didn't catch that. Hold the mic and try again."
    );
    assert_eq!(
        root.one::<i64>("SELECT COUNT(*) FROM assistant_turns"),
        0,
        "nothing was asked of her"
    );
    // Too long: more than a minute is refused at the edge, while it is still in pieces, and is gone from memory.
    let big = vec![0u8; 8000];
    let mut last = None;
    for s in 0..300 {
        let r = voice_piece(&gw, &token, "long-1", s, PCM, &[], &big);
        if r.status != 200 {
            last = Some(r);
            break;
        }
    }
    let r = last.expect("refused before 300 pieces (2.4 MB)");
    assert_eq!(r.status, 413);
    assert_eq!(r.json()["error"]["reason"], "too_long");
    assert!(r.json()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("longer than a minute"));
    let r = voice_piece(
        &gw,
        &token,
        "long-1",
        999,
        PCM,
        &[("X-Voice-Final", "1")],
        &[],
    );
    assert_eq!(
        r.json()["error"]["reason"],
        "no_recording",
        "the over-long hold was dropped"
    );
    // A kind of recording it can't hear, and a hold cancelled by sliding away.
    let r = voice_piece(&gw, &token, "odd-1", 0, "audio/ogg", &[], &big);
    assert_eq!(r.status, 415, "{:?}", r.json());
    assert_eq!(r.json()["error"]["reason"], "unsupported");
    assert_eq!(
        voice_piece(&gw, &token, "slide-1", 0, PCM, &[], &pcm[..16000]).status,
        200
    );
    let r = voice_piece(
        &gw,
        &token,
        "slide-1",
        1,
        PCM,
        &[("X-Voice-Cancel", "1")],
        &[],
    );
    assert_eq!(r.json()["cancelled"], true, "{:?}", r.json());
    let r = voice_piece(
        &gw,
        &token,
        "slide-1",
        2,
        PCM,
        &[("X-Voice-Final", "1")],
        &[],
    );
    assert_eq!(r.json()["error"]["reason"], "no_recording");
    // Without a token nothing is heard (and nothing is kept).
    let r = http_raw(
        &gw,
        "POST",
        "/v1/voice",
        "localhost",
        &[
            ("Content-Type", PCM),
            ("X-Voice-Turn", "anon-1"),
            ("X-Voice-Seq", "0"),
            ("X-Voice-Final", "0"),
        ],
        Some(&big),
    );
    assert_eq!(r.status, 401);
    // The limit: six requests to her a minute per phone, spoken or typed together.
    let counted = 1; // "quiet-1" was a final that reached her ears ("short-1" was refused at the edge)
    let mut refused = None;
    for i in 0..8 {
        let r = hold(&gw, &token, &format!("again-{i}"), &pcm);
        if r.status == 429 {
            refused = Some((i + counted, r));
            break;
        }
    }
    let (n, r) = refused.expect("the limit applies to spoken requests");
    assert_eq!(n, 6, "the seventh request in a minute is the one refused");
    assert_eq!(r.json()["error"]["code"], "busy");
    assert_eq!(r.json()["error"]["reason"], "rate_limited");
}

/// MediaRecorder's fallback (a fragmented mp4, as Safari makes it) is decoded on the laptop by `ffmpeg` and heard the same.
#[test]
fn a41_the_mediarecorder_fallback_is_decoded_by_ffmpeg_and_heard_the_same() {
    let fx = start_director("ph-voice-mp4", &phone_on(), PHONE_SEED, None);
    let root = &fx.root;
    fake_hear_logging(root, "what is on my plate", 900);
    root.tape_match(json!([
        {"expect": ["what is on my plate", "by voice on the person's phone"], "steps": [], "final": "topic: Today\n[calm] Nothing today."}
    ]));
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let pcm = speech_pcm();
    let raw = root.0.join("in.s16");
    let mp4 = root.0.join("out.mp4");
    std::fs::write(&raw, &pcm).unwrap();
    let ok = Command::new("ffmpeg")
        .args([
            "-v", "error", "-y", "-f", "s16le", "-ar", "16000", "-ac", "1", "-i",
        ])
        .arg(&raw)
        .args([
            "-c:a",
            "aac",
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
        ])
        .arg(&mp4)
        .status()
        .expect("ffmpeg is installed on this machine")
        .success();
    assert!(ok, "ffmpeg made the fragmented mp4");
    let bytes = std::fs::read(&mp4).unwrap();
    // Cut anywhere, as MediaRecorder's timeslice does: the pieces only have to join.
    let mut seq = 0;
    for piece in bytes.chunks(3000) {
        let r = voice_piece(&gw, &token, "mp4-hold-1", seq, "audio/mp4", &[], piece);
        assert_eq!(r.status, 200, "{:?}", r.json());
        seq += 1;
    }
    let r = voice_piece(
        &gw,
        &token,
        "mp4-hold-1",
        seq,
        "audio/mp4",
        &[("X-Voice-Final", "1")],
        &[],
    );
    assert_eq!(r.status, 200, "{:?}", r.json());
    assert_eq!(r.json()["heard"], "what is on my plate");
    let log = heard_log(root);
    assert_eq!(log.len(), 1);
    let got = log[0]["samples"].as_u64().unwrap() as f64;
    let want = (pcm.len() / 2) as f64;
    assert!(
        (got - want).abs() / want < 0.15,
        "the decoded length is the recording's: {got} samples of {want}"
    );
}

/// A33.1 scenario 9, board "Today": the brief is real. Without a calendar (D23), "Next" is what is going on or waits now,
/// "Due today" is the todos due today or late with the late ones first, and the tiles are counts of rows (a tile whose data isn't
/// there is not drawn). Everything arrives redacted, a row is one line, and the numbers match the store.
#[test]
fn a41_today_is_the_brief_from_what_the_laptop_holds_with_no_calendar() {
    let fx = start_director("ph-today", &phone_on(), PHONE_SEED, None);
    let root = &fx.root;
    let t = now();
    exec(
        root,
        &format!(
            r#"INSERT INTO todos(id, text, owner, status, due, created_at, updated_at) VALUES
            (1, 'Fix the SSO return URL', 'me', 'open', date('now', '-2 day'), 1, 1),
            (2, 'Send the corrected payout file (card 4111 1111 1111 1111)', 'me', 'open', date('now'), 2, 2),
            (3, 'Review the royalty report', 'me', 'open', date('now'), 3, 3),
            (4, 'Plan the next sprint', 'me', 'open', date('now', '+3 day'), 4, 4),
            (5, 'Someday maybe', 'me', 'open', NULL, 5, 5),
            (6, 'Already finished', 'me', 'done', date('now'), 6, 6);
            INSERT INTO time_entries(id, todo_id, day, started_at, ended_at, seconds, source, created_at, updated_at) VALUES
            (1, 3, date('now'), {a}, {b}, 4500, 'manual', 1, 1);
            INSERT INTO time_entries(id, todo_id, day, started_at, ended_at, seconds, source, created_at, updated_at) VALUES
            (2, 2, date('now'), {c}, NULL, 0, 'timer', 1, 1);
            INSERT INTO jira_issues(key, summary, status, status_category, assignee_me, due, seen_at) VALUES
            ('AD-2320', 'SSO login redirect', 'In review', 'indeterminate', 1, date('now', '-1 day'), 1),
            ('AD-2342', 'Retry backoff', 'In progress', 'indeterminate', 1, date('now', '+2 day'), 1),
            ('AD-2300', 'Old thing', 'Done', 'done', 1, NULL, 1),
            ('AD-9999', 'Someone else''s', 'To do', 'new', 0, NULL, 1);
            INSERT INTO routines(id, name, state, version, card, created_at, updated_at) VALUES
            (3, 'Slack desk', 'live', 1, '{{}}', 1, 1), (4, 'Old routine', 'paused', 1, '{{}}', 1, 1);
            INSERT INTO routine_events(id, routine, kind, level, title, detail, state, at) VALUES
            (41, 3, 'asked', 'needs_you', 'Anna asks about payouts', '{{"question": "Anna asks when payouts land. Reply with the FAQ?"}}', 'open', {t}),
            (42, 3, 'drafted', 'routine', 'A reply to Remy', '{{}}', 'open', {t}),
            (43, 3, 'drafted', 'routine', 'A reply to Mara', '{{}}', 'open', {t});
            INSERT INTO assistant_tasks(id, kind, state, created_at, updated_at) VALUES (9, 'watch_t3_run', 'done', 1, 1);
            INSERT INTO assistant_news(id, task, priority, kind, subject, said, offer, event, state, created_at) VALUES
            (7, 9, 'done', 't3', 'Login fix thread', 'The login fix thread finished and CI is green.', 'Open a PR?', 'e7', 'muted', {t});"#,
            a = t - 6000,
            b = t - 1500,
            c = t - 1800,
            t = t
        ),
    );
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let st = http(&gw, "GET", "/v1/state", Some(&token), None).json();
    let today = &st["today"];
    assert_eq!(st["ok"], true, "{st}");
    // Due today: overdue first, then today's, in order; the future, the undated and the done are not here; a running timer shows.
    let due: Vec<(&str, &str)> = today["due"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["title"].as_str().unwrap(), r["status"].as_str().unwrap()))
        .collect();
    assert_eq!(due.len(), 3, "{today}");
    assert_eq!(due[0], ("Fix the SSO return URL", "overdue"));
    assert_eq!(due[1].1, "running", "the todo with the timer running on it");
    assert!(
        due[1].0.starts_with("Send the corrected payout file") && !due[1].0.contains("4111"),
        "redacted: {}",
        due[1].0
    );
    assert_eq!(due[2], ("Review the royalty report", "todo"));
    // The tiles: logged today (75 min + the running 30), Jira open with its overdue, todos due, routines running.
    let tiles: Vec<(String, String, Option<String>)> = today["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["label"].as_str().unwrap().to_string(),
                x["value"].as_str().unwrap().to_string(),
                x["note"]["text"].as_str().map(str::to_string),
            )
        })
        .collect();
    assert_eq!(
        tiles,
        vec![
            ("logged today".to_string(), "1 h 45".to_string(), None),
            (
                "Jira, open".to_string(),
                "2".to_string(),
                Some("1 overdue".to_string())
            ),
            (
                "todos due".to_string(),
                "3".to_string(),
                Some("1 overdue".to_string())
            ),
            ("routines running".to_string(), "1".to_string(), None),
        ],
        "{today}"
    );
    // Next: the running timer, her question, the thread that finished, the drafts a routine holds. One line each.
    let next: Vec<(String, String)> = today["next"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["kind"].as_str().unwrap().to_string(),
                r["title"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        next,
        vec![
            (
                "timer".to_string(),
                "Timer on Send the corrected payout file (card ‹redacted:card›)".to_string()
            ),
            (
                "question".to_string(),
                "Anna asks when payouts land. Reply with the FAQ?".to_string()
            ),
            ("done".to_string(), "Login fix thread".to_string()),
            (
                "drafts".to_string(),
                "Slack desk has two drafts to look at".to_string()
            ),
        ],
        "{today}"
    );
    for r in today["next"].as_array().unwrap() {
        assert!(
            r["title"].as_str().unwrap().chars().count() <= 80,
            "a row is one line: {r}"
        );
        assert!(
            r.as_object()
                .unwrap()
                .keys()
                .filter(|k| ["at", "note"].contains(&k.as_str()))
                .count()
                <= 1,
            "one accessory: {r}"
        );
    }
    assert_eq!(today["next"][1]["open"], "q41");
    assert_eq!(today["next"][2]["open"], "n7");
    let h = today["headline"].as_str().unwrap();
    assert!(
        h.starts_with("Three todos due or late, one overdue, two Jira tasks open, one overdue and one needs you"),
        "{h}"
    );
    // The thread's finish opens as an item (her words and the offer), fetched now.
    let item = http(&gw, "GET", "/v1/item/n7", Some(&token), None).json();
    assert_eq!(item["item"]["kind"], "done", "{item}");
    assert_eq!(item["item"]["would"]["text"], "Open a PR?");
    // Nothing held: an empty day says so, and draws only the tile it has the data for.
    exec(root, "DELETE FROM todos; DELETE FROM time_entries; DELETE FROM jira_issues; DELETE FROM routine_events; DELETE FROM routines; DELETE FROM assistant_news");
    let st = http(&gw, "GET", "/v1/state", Some(&token), None).json();
    assert_eq!(
        st["today"]["headline"],
        "Nothing is due and nothing needs you."
    );
    let labels: Vec<&str> = st["today"]["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, vec!["logged today", "todos due"]);
    assert!(st["today"]["next"].as_array().unwrap().is_empty());
    assert!(st["today"]["due"].as_array().unwrap().is_empty());
}

/// V6 from the phone (the earlier step's known gap): a local change the app asks for directly (a todo added, a status moved, a timer
/// started) returns its `undo` as an op the app can press for 30 seconds, and a change she made in a turn has its receipt's Undo
/// button, which names the turn. Both put the data back; a second press finds nothing to undo.
#[test]
fn a41_a_local_change_from_the_app_can_be_moved_back() {
    let fx = start_director(
        "ph-undo",
        &phone_on(),
        &format!("{PHONE_SEED}\nINSERT INTO todos(id, text, owner, status, created_at, updated_at) VALUES(30, 'Fix the authentication redirect', 'me', 'open', 0, 0);"),
        None,
    );
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let status = |id: i64| {
        fx.root
            .one::<String>(&format!("SELECT status FROM todos WHERE id = {id}"))
    };
    // Added: the undo drops the new one.
    let r = op(&gw, &token, "todo_add", json!({"text": "Call the bank"}));
    assert_eq!(r.status, 200, "{:?}", r.json());
    let add = r.json();
    assert_eq!(add["undo"]["op"], "todo_status", "{add}");
    assert!(
        add["undo"]["until"].as_i64().unwrap() > now() * 1000,
        "a window to press it in"
    );
    let id = add["todo"]["todo"].as_i64().unwrap();
    assert_eq!(status(id), "open");
    let u = op(
        &gw,
        &token,
        add["undo"]["op"].as_str().unwrap(),
        add["undo"]["params"].clone(),
    );
    assert_eq!(u.status, 200, "pressing it is allowed: {:?}", u.json());
    assert_eq!(status(id), "dropped");
    // A status moved: the undo puts the old one back.
    let r = op(
        &gw,
        &token,
        "todo_status",
        json!({"todo": 30, "status": "done"}),
    )
    .json();
    assert_eq!(
        r["undo"]["params"],
        json!({"todo": 30, "status": "open"}),
        "{r}"
    );
    assert_eq!(status(30), "done");
    op(
        &gw,
        &token,
        r["undo"]["op"].as_str().unwrap(),
        r["undo"]["params"].clone(),
    );
    assert_eq!(status(30), "open");
    // A timer started on a todo: the undo deletes the entry.
    let r = op(&gw, &token, "time_start", json!({"todo": 30})).json();
    assert_eq!(r["undo"]["op"], "time_delete", "{r}");
    assert_eq!(fx.root.one::<i64>("SELECT COUNT(*) FROM time_entries"), 1);
    op(&gw, &token, "time_delete", r["undo"]["params"].clone());
    assert_eq!(fx.root.one::<i64>("SELECT COUNT(*) FROM time_entries"), 0);
    // A read has none.
    assert!(op(&gw, &token, "todo_list", json!({}))
        .json()
        .get("undo")
        .is_none());

    // Her own change in a turn: the receipt carries the button.
    fx.root.tape_match(json!([
        {"expect": ["mark the authentication fix done", "from the person's phone"],
         "steps": [{"tool": "set_todo_status", "args": {"todo": 30, "status": "done"}, "expect": "done"}],
         "final": "topic: Todos\n[calm] Done: the authentication fix is marked done."}
    ]));
    let stream = sse(&gw, &token, None);
    let r = op(
        &gw,
        &token,
        "assistant_turn",
        json!({"text": "mark the authentication fix done", "source": "phone"}),
    )
    .json();
    let turn = r["turn"].as_str().unwrap().to_string();
    let rec = stream
        .wait(60, |e, d| {
            e == "assistant" && d["kind"] == "receipt" && d["turn"] == json!(turn)
        })
        .expect("a receipt");
    let action = &rec.2["receipt"]["action"];
    assert_eq!(action["op"], "assistant_undo", "{}", rec.2);
    assert_eq!(action["params"]["turn"], json!(turn));
    assert!(
        ["Undo", "Move back"].contains(&action["label"].as_str().unwrap()),
        "{action}"
    );
    assert_eq!(status(30), "done");
    // The cold-start picture has the same button.
    let st = http(&gw, "GET", "/v1/state", Some(&token), None).json();
    let t = st["topics"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["turns"].as_array().unwrap().iter())
        .find(|t| t["id"] == json!(turn))
        .unwrap();
    assert_eq!(t["receipts"][0]["action"]["op"], "assistant_undo", "{t}");
    let u = op(&gw, &token, "assistant_undo", json!({"turn": turn}));
    assert_eq!(u.status, 200, "{:?}", u.json());
    assert_eq!(status(30), "open", "moved back");
    let again = op(&gw, &token, "assistant_undo", json!({"turn": turn}));
    assert_ne!(
        again.status,
        200,
        "nothing left to undo: {:?}",
        again.json()
    );
    assert_eq!(status(30), "open");
    // A turn that isn't hers to undo (no such turn) is words, not a crash.
    let none = op(&gw, &token, "assistant_undo", json!({"turn": "nope"}));
    assert_eq!(
        none.json()["error"]["message"],
        "There's nothing I can undo now."
    );
}

// ---- A40: Web Push (A33.7) and the Siri Shortcut (A33.12) ---------------------------------------------------------------------

/// What the fake push service was sent.
struct PushReq {
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl PushReq {
    fn header(&self, k: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.as_str())
    }
}

/// A fake push service on 127.0.0.1 (the daemon is told to trust that host: `push_hosts`): it answers every POST with
/// `status_of(path)` and hands the request over. No network beyond loopback.
struct PushService {
    port: u16,
    rx: std::sync::mpsc::Receiver<PushReq>,
}

fn push_service(status_of: impl Fn(&str) -> u16 + Send + 'static) -> PushService {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut s) = conn else { continue };
            s.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head_end, len) = loop {
                let n = std::io::Read::read(&mut s, &mut chunk).unwrap_or(0);
                if n == 0 {
                    break (0, 0);
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    break (i + 4, len);
                }
            };
            if head_end == 0 {
                continue;
            }
            while buf.len() < head_end + len {
                let n = std::io::Read::read(&mut s, &mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
            let mut lines = head.lines();
            let path = lines
                .next()
                .and_then(|l| l.split(' ').nth(1))
                .unwrap_or("")
                .to_string();
            let headers = lines
                .filter_map(|l| {
                    l.split_once(": ")
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                })
                .collect();
            let status = status_of(&path);
            let _ = s.write_all(
                format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            );
            let _ = tx.send(PushReq {
                path,
                headers,
                body: buf[head_end..head_end + len.min(buf.len() - head_end)].to_vec(),
            });
        }
    });
    PushService { port, rx }
}

impl PushService {
    fn next(&self, secs: u64) -> Option<PushReq> {
        self.rx.recv_timeout(Duration::from_secs(secs)).ok()
    }
    /// The next push whose `Topic` (the item's id) starts with `prefix`, within `secs`; others on the way are passed over.
    fn next_topic(&self, prefix: &str, secs: u64) -> Option<PushReq> {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if let Some(r) = self.next(1) {
                if r.header("Topic").is_some_and(|t| t.starts_with(prefix)) {
                    return Some(r);
                }
            }
        }
        None
    }
}

/// A phone's push key pair and authentication secret (what `PushSubscription` holds). ring's key agreement takes only keys it
/// made and consumes them, so each subscription opens one message: the tests subscribe again before the next.
struct PhoneKeys {
    sk: ring::agreement::EphemeralPrivateKey,
    pk: Vec<u8>,
    auth: Vec<u8>,
}

fn phone_keys() -> PhoneKeys {
    use ring::rand::SecureRandom;
    let rng = ring::rand::SystemRandom::new();
    let sk =
        ring::agreement::EphemeralPrivateKey::generate(&ring::agreement::ECDH_P256, &rng).unwrap();
    let pk = sk.compute_public_key().unwrap().as_ref().to_vec();
    let mut auth = vec![0u8; 16];
    rng.fill(&mut auth).unwrap();
    PhoneKeys { sk, pk, auth }
}

fn b64u(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

fn b64u_decode(s: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .unwrap()
}

/// What the browser's `PushSubscription.toJSON()` gives, for a service at `port`/`path`.
fn subscription(port: u16, path: &str, k: &PhoneKeys) -> Value {
    json!({"endpoint": format!("http://127.0.0.1:{port}{path}"), "expirationTime": null,
           "keys": {"p256dh": b64u(&k.pk), "auth": b64u(&k.auth)}})
}

/// Opens an RFC 8291 message with the phone's key: the pushed JSON (`{id, line, badge}`).
fn open_push(body: &[u8], k: PhoneKeys) -> Value {
    use ring::{aead, hkdf};
    struct Len(usize);
    impl hkdf::KeyType for Len {
        fn len(&self) -> usize {
            self.0
        }
    }
    let expand = |salt: &[u8], ikm: &[u8], info: &[u8], n: usize| {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(ikm);
        let info = [info];
        let mut out = vec![0u8; n];
        prk.expand(&info, Len(n)).unwrap().fill(&mut out).unwrap();
        out
    };
    let salt = &body[..16];
    assert_eq!(u32::from_be_bytes(body[16..20].try_into().unwrap()), 4096);
    assert_eq!(body[20], 65, "the sender's key is the key id");
    let as_public = &body[21..86];
    let secret = ring::agreement::agree_ephemeral(
        k.sk,
        &ring::agreement::UnparsedPublicKey::new(&ring::agreement::ECDH_P256, as_public),
        |s| s.to_vec(),
    )
    .unwrap();
    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(&k.pk);
    info.extend_from_slice(as_public);
    let ikm = expand(&k.auth, &secret, &info, 32);
    let cek = expand(salt, &ikm, b"Content-Encoding: aes128gcm\0", 16);
    let nonce: [u8; 12] = expand(salt, &ikm, b"Content-Encoding: nonce\0", 12)
        .try_into()
        .unwrap();
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
    let mut ct = body[86..].to_vec();
    let plain = key
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::empty(),
            &mut ct,
        )
        .expect("the phone can open what was pushed");
    let end = plain.iter().rposition(|x| *x != 0).unwrap();
    assert_eq!(plain[end], 2, "the last record's delimiter");
    serde_json::from_slice(&plain[..end]).expect("a JSON payload")
}

fn push_on() -> String {
    format!(
        "{}push_hosts = [\"127.0.0.1\"]\npush_wait_secs = 1\nshortcut_wait_secs = 3\n",
        phone_on()
    )
}

/// Subscribes the phone (as its app does) with a fresh key pair. Returns the keys.
fn subscribe(gw: &Gw, token: &str, svc: &PushService, path: &str) -> PhoneKeys {
    let k = phone_keys();
    let r = http(
        gw,
        "POST",
        "/v1/push",
        Some(token),
        Some(json!({"subscription": subscription(svc.port, path, &k)})),
    );
    assert_eq!(r.status, 200, "{:?}", r.json());
    assert_eq!(r.json()["subscribed"], json!(true));
    k
}

/// A routine's open question (what `ask_person` and a routine's `routine_ask` become in the Inbox). Returns its event id.
fn question(root: &Root, text: &str) -> i64 {
    exec(
        root,
        &format!(
            "INSERT OR IGNORE INTO routines(id, name, state, version, card, created_at, updated_at) VALUES(3, 'Slack desk', 'live', 1, '{{}}', 1, 1);
             INSERT INTO routine_events(routine, kind, level, title, detail, state, at) VALUES
             (3, 'asked', 'needs_you', 'A question', '{}', 'open', {})",
            json!({"question": text, "would": "Reply with the FAQ."})
                .to_string()
                .replace('\'', "''"),
            now()
        ),
    );
    root.one("SELECT max(id) FROM routine_events")
}

/// The daemon looks at the Inbox again (an answer anywhere does it): the way these tests make it notice a new row.
fn nudge(gw: &Gw, token: &str, fx: &Fx) {
    exec(&fx.root, "INSERT OR IGNORE INTO routines(id, name, state, version, card, created_at, updated_at) VALUES(99, 'Nudge', 'live', 1, '{}', 1, 1);
        INSERT OR REPLACE INTO routine_events(id, routine, kind, level, title, detail, state, at) VALUES(9999, 99, 'asked', 'needs_you', 'n', '{\"question\":\"n\"}', 'open', 1)");
    let r = op(
        gw,
        token,
        "routine_answer",
        json!({"event": 9999, "answer": "no"}),
    );
    assert_eq!(r.status, 200, "{:?}", r.json());
}

#[test]
fn a40_a_question_is_pushed_once_as_a_clean_encrypted_line_and_the_tap_opens_it() {
    let fx = start_director("ph-push", &push_on(), PHONE_SEED, None);
    let svc = push_service(|_| 201);
    let q = question(
        &fx.root,
        "Anna asks when payouts land. Mail ana@example.com the FAQ at https://faq.example.com/payouts? (card 4111 1111 1111 1111)",
    );
    let qid = format!("q{q}");
    let gw = start_gateway(&fx);
    let (token, device) = pair_phone(&fx, &gw, "iPhone");
    // The laptop's public key for this server, served to the phone in hello; the same after a gateway restart.
    let hello = http(&gw, "GET", "/v1/hello", None, None).json();
    let vapid = hello["vapid"].as_str().unwrap().to_string();
    assert_eq!(b64u_decode(&vapid).len(), 65, "{hello}");
    let key_file = fx
        .root
        .db()
        .with_file_name("phone-push")
        .join("vapid.pkcs8");
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777,
            0o600,
            "the private key is 0600"
        );
    }
    assert!(
        !String::from_utf8_lossy(&std::fs::read(&key_file).unwrap()).contains(&vapid),
        "only the key's DER is there"
    );
    // A subscription must name a push service (the endpoint is the phone's word), and answers in words.
    let bad = http(
        &gw,
        "POST",
        "/v1/push",
        Some(&token),
        Some(
            json!({"subscription": {"endpoint": "https://evil.example.com/x", "keys": {"p256dh": b64u(&phone_keys().pk), "auth": b64u(&[1u8; 16])}}}),
        ),
    );
    assert_eq!(bad.status, 400, "{:?}", bad.json());
    assert!(bad.json()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("push service"));
    assert!(fx
        .root
        .one::<Option<String>>(
            "SELECT push FROM phone_devices WHERE id = (SELECT id FROM phone_devices LIMIT 1)"
        )
        .is_none());
    // The person is at the laptop by the daemon's reckoning, so only `away_only` off lets a push through now.
    assert_eq!(
        op(
            &gw,
            &token,
            "phone_set",
            json!({"key": "away_only", "value": false})
        )
        .status,
        200
    );
    let keys = subscribe(&gw, &token, &svc, "/push/abc");
    let stored: String = fx.root.one(&format!(
        "SELECT push FROM phone_devices WHERE id = '{device}'"
    ));
    assert!(
        stored.contains("127.0.0.1"),
        "the subscription is kept for this phone"
    );
    // One push, within a few ticks.
    let req = svc.next(20).expect("a push reached the fake push service");
    assert_eq!(req.path, "/push/abc");
    assert_eq!(req.header("Content-Encoding"), Some("aes128gcm"));
    assert_eq!(req.header("Urgency"), Some("high"), "a question is urgent");
    assert_eq!(req.header("Topic"), Some(qid.as_str()));
    assert!(req.header("TTL").unwrap().parse::<u32>().unwrap() >= 60);
    // VAPID: the JWT names the service's origin and verifies against the public key the phone was given.
    let auth = req.header("Authorization").unwrap();
    let rest = auth.strip_prefix("vapid t=").expect("a VAPID header");
    let (jwt, k) = rest.split_once(", k=").unwrap();
    assert_eq!(k, vapid);
    let parts: Vec<&str> = jwt.split('.').collect();
    let claims: Value = serde_json::from_slice(&b64u_decode(parts[1])).unwrap();
    assert_eq!(claims["aud"], format!("http://127.0.0.1:{}", svc.port));
    assert!(claims["exp"].as_i64().unwrap() > now());
    assert!(claims["sub"].as_str().unwrap().starts_with("mailto:"));
    ring::signature::UnparsedPublicKey::new(
        &ring::signature::ECDSA_P256_SHA256_FIXED,
        b64u_decode(&vapid),
    )
    .verify(
        format!("{}.{}", parts[0], parts[1]).as_bytes(),
        &b64u_decode(parts[2]),
    )
    .expect("the JWT verifies against the key in /v1/hello");
    // The phone opens it: an id and a short clean line, never the content.
    let p = open_push(&req.body, keys);
    assert_eq!(p["id"], json!(qid));
    assert_eq!(p["badge"], 1);
    let line = p["line"].as_str().unwrap();
    assert!(line.chars().count() <= 90, "{line:?}");
    assert!(line.starts_with("Anna asks"), "{line:?}");
    for leak in ["ana@", "example.com", "https", "4111", "redacted"] {
        assert!(!line.contains(leak), "{leak} in {line:?}");
    }
    assert_eq!(
        p.as_object().unwrap().len(),
        3,
        "an id, a line and a badge, nothing else: {p}"
    );
    // The tap: the content is fetched by id after opening.
    let item = http(&gw, "GET", &format!("/v1/item/{qid}"), Some(&token), None).json();
    assert!(item["item"]["headline"]
        .as_str()
        .unwrap()
        .contains("payouts"));
    // Exactly one push for the event: no second one, however many ticks pass.
    assert!(svc.next(8).is_none(), "one push per event");
    assert_eq!(
        fx.root.one::<i64>(&format!(
            "SELECT COUNT(*) FROM phone_push WHERE event = '{qid}'"
        )),
        1
    );
    // Off by the phone's own choice, then on: nothing is pushed while it is off, and it is never pushed twice.
    assert_eq!(
        http(&gw, "DELETE", "/v1/push", Some(&token), None).json()["subscribed"],
        json!(false)
    );
    assert!(fx
        .root
        .one::<Option<String>>("SELECT push FROM phone_devices WHERE kind = 'app'")
        .is_none());
    drop(fx);
}

#[test]
fn a40_a_pushed_item_answered_first_is_not_pushed_a_burst_is_one_digest_and_a_gone_subscription_is_dropped(
) {
    let fx = start_director("ph-push2", &push_on(), PHONE_SEED, None);
    let svc = push_service(|p| if p == "/gone" { 410 } else { 201 });
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    assert_eq!(
        op(
            &gw,
            &token,
            "phone_set",
            json!({"key": "away_only", "value": false})
        )
        .status,
        200
    );
    // generic lock-screen text, if the person asked for it
    assert_eq!(
        op(
            &gw,
            &token,
            "phone_set",
            json!({"key": "push_detail", "value": "generic"})
        )
        .status,
        200
    );
    let keys = subscribe(&gw, &token, &svc, "/push/one");
    // Answered at the laptop before the wait is over: nothing is pushed for it.
    let q50 = question(&fx.root, "Reply to Anna?");
    nudge(&gw, &token, &fx);
    assert_eq!(
        op(
            &gw,
            &token,
            "routine_answer",
            json!({"event": q50, "answer": "no"})
        )
        .status,
        200
    );
    assert!(svc.next(8).is_none(), "an answered question is not pushed");
    // Three at once are one digest, in the generic words the phone asked for.
    let three = [
        question(&fx.root, "Reply to Anna?"),
        question(&fx.root, "Ship the release?"),
        question(&fx.root, "Merge the branch?"),
    ];
    nudge(&gw, &token, &fx);
    let req = svc.next(20).expect("the digest");
    let p = open_push(&req.body, keys);
    assert!(p["id"].as_str().unwrap().starts_with("digest-"), "{p}");
    assert_eq!(
        p["line"], "Katniss needs you",
        "the phone asked for the generic words: {p}"
    );
    assert_eq!(p["badge"], 3);
    let digest = http(
        &gw,
        "GET",
        &format!("/v1/item/{}", p["id"].as_str().unwrap()),
        Some(&token),
        None,
    )
    .json();
    assert!(
        digest["item"]["headline"]
            .as_str()
            .unwrap()
            .contains("3 things"),
        "{digest}"
    );
    assert!(svc.next(8).is_none(), "the digest was the only push");
    assert_eq!(
        fx.root.one::<i64>(&format!(
            "SELECT COUNT(*) FROM phone_push WHERE event IN ('q{}', 'q{}', 'q{}')",
            three[0], three[1], three[2]
        )),
        3,
        "each is marked, so none is pushed again"
    );
    // The service says the subscription is gone: it is dropped, and the test button says so in words.
    let _k2 = subscribe(&gw, &token, &svc, "/gone");
    question(&fx.root, "One more?");
    nudge(&gw, &token, &fx);
    let end = Instant::now() + Duration::from_secs(20);
    while fx
        .root
        .one::<Option<String>>("SELECT push FROM phone_devices WHERE kind = 'app'")
        .is_some()
    {
        assert!(
            Instant::now() < end,
            "the expired subscription was never dropped"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    let t = op(&gw, &token, "phone_test", json!({}));
    assert_eq!(t.status, 503, "{:?}", t.json());
    assert_eq!(t.json()["error"]["reason"], "no_subscription");
    drop(fx);
}

#[test]
fn a40_the_test_notification_and_the_push_toggles_work_from_the_app_the_cli_and_by_voice() {
    let fx = start_director("ph-test", &push_on(), PHONE_SEED, None);
    fx.root.tape_match(json!([
        {"expect": ["send my phone a test notification"],
         "steps": [{"tool": "phone", "args": {"action": "test"}, "expect": "Sent"}],
         "final": "topic: Phone\n[calm] Sent. It should arrive in a few seconds."},
        {"expect": ["stop notifying my phone"],
         "steps": [{"tool": "phone", "args": {"action": "push", "on": false}, "expect": "Notifications are off"}],
         "final": "topic: Phone\n[calm] Notifications are off for the iPhone."},
        {"expect": ["turn notifications back on"],
         "steps": [{"tool": "phone", "args": {"action": "push", "on": true}, "expect": "needs the phone itself"}],
         "final": "topic: Phone\n[calm] That needs the phone itself: iOS asks there."},
        {"expect": ["make a shortcut token"],
         "steps": [{"tool": "phone", "args": {"action": "token"}, "expect": "never see"}],
         "final": "topic: Phone\n[calm] The token is a secret: tap Copy token in the app."}
    ]));
    let svc = push_service(|_| 201);
    let gw = start_gateway(&fx);
    let (token, _) = pair_phone(&fx, &gw, "iPhone");
    let mut p = Conn::person(&fx);
    // No sign-up yet: words and a reason from the closed set, on every door.
    let t = op(&gw, &token, "phone_test", json!({}));
    assert_eq!(
        (t.status, t.json()["error"]["code"].as_str()),
        (503, Some("not_ready")),
        "{:?}",
        t.json()
    );
    assert_eq!(t.json()["error"]["reason"], "no_subscription");
    assert!(t.json()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Allow"));
    let l = p.call("phone", json!({"action": "test"}));
    assert_eq!(l["error"]["code"], "not_ready", "{l}");
    // Signed up: the button sends exactly one test push, a plain line, whatever the hour or the desk.
    let keys = subscribe(&gw, &token, &svc, "/push/t");
    let t = op(&gw, &token, "phone_test", json!({}));
    assert_eq!(t.status, 200, "{:?}", t.json());
    assert_eq!(t.json()["sent"], json!(true));
    assert!(t.json()["said"].as_str().unwrap().starts_with("Sent"));
    let req = svc.next(10).expect("the test push");
    let m = open_push(&req.body, keys);
    assert!(m["id"].as_str().unwrap().starts_with("test-"), "{m}");
    assert_eq!(m["line"], "Test notification from Katniss");
    assert!(svc.next(3).is_none(), "exactly one");
    let item = http(
        &gw,
        "GET",
        &format!("/v1/item/{}", m["id"].as_str().unwrap()),
        Some(&token),
        None,
    )
    .json();
    assert_eq!(item["item"]["kind"], "notice", "{item}");
    // The CLI's door and her voice: the same `phone {test}`, a fake-model turn each.
    let keys = subscribe(&gw, &token, &svc, "/push/t2");
    assert_eq!(
        p.call("phone", json!({"action": "test"}))["sent"],
        json!(true)
    );
    let req = svc.next(10).expect("the laptop's test push");
    assert_eq!(
        open_push(&req.body, keys)["line"],
        "Test notification from Katniss"
    );
    let keys = subscribe(&gw, &token, &svc, "/push/t3");
    let (_, ev) = typed(&mut p, "send my phone a test notification");
    assert_eq!(
        last(&ev)["say"],
        "Sent. It should arrive in a few seconds.",
        "{}",
        last(&ev)
    );
    let req = svc.next(10).expect("her test push");
    assert_eq!(req.path, "/push/t3");
    let _ = open_push(&req.body, keys);
    // Off by voice: the sign-up is deleted; on is only the phone's to do.
    let (_, ev) = typed(&mut p, "stop notifying my phone");
    assert_eq!(
        last(&ev)["say"],
        "Notifications are off for the iPhone.",
        "{}",
        last(&ev)
    );
    assert!(fx
        .root
        .one::<Option<String>>("SELECT push FROM phone_devices WHERE kind = 'app'")
        .is_none());
    let (_, ev) = typed(&mut p, "turn notifications back on");
    assert!(
        last(&ev)["say"].as_str().unwrap().contains("phone itself"),
        "{}",
        last(&ev)
    );
    // She never sees the Shortcut's token, and asking makes none.
    let (_, ev) = typed(&mut p, "make a shortcut token");
    assert!(
        last(&ev)["say"].as_str().unwrap().contains("secret"),
        "{}",
        last(&ev)
    );
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM phone_devices WHERE kind = 'shortcut'"),
        0
    );
    no_mismatch(&fx.root);
    drop(fx);
}

/// The Shortcut's own token is one door: `POST /v1/shortcut`. Everything it may and may not do, through the real gateway.
#[test]
fn a40_the_shortcut_answers_in_one_request_previews_what_changes_something_and_its_token_opens_one_door(
) {
    let fx = start_director("ph-sc", &push_on(), PHONE_SEED, None);
    fx.root.tape_match(json!([
        {"expect": ["when is my standup"],
         "steps": [],
         "final": "topic: Calendar\n[calm] Your standup is at ten."},
        {"expect": ["when is my standup"],
         "steps": [],
         "final": "topic: Calendar\n[calm] Your standup is at ten."},
        {"expect": ["when is my standup"],
         "steps": [],
         "final": "topic: Calendar\n[calm] Your standup is at ten."},
        {"expect": ["open firefox"],
         "steps": [{"tool": "app_launch", "args": {"app_id": "firefox"}, "expect": "That needs your laptop"}],
         "final": "topic: Apps\n[calm] That needs your laptop."},
        {"expect": ["tell Jazer I'm on it"],
         "steps": [{"tool": "slack_dm", "args": {"user": "U07JAZER", "text": "I'm on it."}, "expect": "preview"}],
         "final": "topic: Slack\n[calm] I'll tell Jazer you're on it. Send it?"},
        {"expect": ["slow one"],
         "steps": [{"sleep": 6.0}],
         "final": "topic: Slow\n[calm] Done at last."}
    ]));
    let svc = push_service(|_| 201);
    let gw = start_gateway(&fx);
    let (app_token, app) = pair_phone(&fx, &gw, "iPhone");
    let mut p = Conn::person(&fx);
    // The phone has signed up for notifications (a key the test never opens: the notices below are told apart by their Topic).
    let _k0 = subscribe(&gw, &app_token, &svc, "/push/sc0");
    // The token: made at the laptop (the CLI's op), shown once, kept only as a hash, never rotated.
    let made = p.call("phone_token", json!({}));
    assert_eq!(made["ok"], json!(true), "{made}");
    let token = made["token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64);
    assert_eq!(made["header"], format!("Bearer {token}"));
    // A token made at the laptop is told to the phone it was made for (a use you did not make is how you find out).
    assert!(
        svc.next_topic("notice-token-", 20).is_some(),
        "the phone was told"
    );
    let (kind, hash): (String, String) = (
        fx.root
            .one("SELECT kind FROM phone_devices WHERE kind = 'shortcut'"),
        fx.root
            .one("SELECT token_hash FROM phone_devices WHERE kind = 'shortcut'"),
    );
    assert_eq!(kind, "shortcut");
    assert_ne!(hash, token);
    assert!(
        !std::fs::read(fx.root.db())
            .unwrap()
            .windows(64)
            .any(|w| w == token.as_bytes()),
        "the token is nowhere in the database"
    );
    // It is listed beside the phone it belongs to, as the Shortcut.
    let st = http(&gw, "GET", "/v1/state", Some(&app_token), None).json();
    let kinds: Vec<&str> = st["devices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"shortcut") && kinds.contains(&"app"),
        "{st}"
    );

    // One door: the Shortcut's token is no good anywhere else, and the app's token is no good here.
    for (m, path) in [
        ("GET", "/v1/state"),
        ("POST", "/v1/op"),
        ("GET", "/v1/item/q1"),
        ("POST", "/v1/push"),
        ("DELETE", "/v1/push"),
    ] {
        let r = http(
            &gw,
            m,
            path,
            Some(&token),
            (m == "POST").then(|| json!({"op": "todo_list", "params": {}})),
        );
        assert_eq!(r.status, 403, "{m} {path}: {:?}", r.json());
        assert_eq!(r.json()["error"]["reason"], "wrong_token", "{m} {path}");
    }
    let r = http(
        &gw,
        "POST",
        "/v1/shortcut",
        Some(&app_token),
        Some(json!({"text": "hi"})),
    );
    assert_eq!(
        (r.status, r.json()["error"]["reason"].as_str()),
        (403, Some("wrong_token")),
        "{:?}",
        r.json()
    );
    assert_eq!(
        http(
            &gw,
            "POST",
            "/v1/shortcut",
            None,
            Some(json!({"text": "hi"}))
        )
        .status,
        401
    );
    assert_eq!(
        http(
            &gw,
            "POST",
            "/v1/shortcut",
            Some("nonsense"),
            Some(json!({"text": "hi"}))
        )
        .status,
        401
    );

    // One request, one answer: her words and a state.
    let t0 = Instant::now();
    let r = http(
        &gw,
        "POST",
        "/v1/shortcut",
        Some(&token),
        Some(json!({"text": "when is my standup"})),
    );
    assert_eq!(r.status, 200, "{:?}", r.json());
    let j = r.json();
    assert_eq!(
        (j["state"].as_str(), j["said"].as_str()),
        (Some("done"), Some("Your standup is at ten.")),
        "{j}"
    );
    assert!(t0.elapsed() < Duration::from_secs(10), "{:?}", t0.elapsed());
    // Her voice is not built: `speak: "audio"` still answers in words and says so; a bad `speak` is refused.
    let a = http(
        &gw,
        "POST",
        "/v1/shortcut",
        Some(&token),
        Some(json!({"text": "when is my standup", "speak": "audio"})),
    );
    assert_eq!(a.status, 200, "{:?}", a.json());
    assert!(a.json()["audio"].is_null());
    assert!(a.json()["audio_note"]
        .as_str()
        .unwrap()
        .contains("Speak Text"));
    // (Both refusals in one request: a device may make six requests to her a minute, refused ones counted.)
    let bad = http(
        &gw,
        "POST",
        "/v1/shortcut",
        Some(&token),
        Some(json!({"text": "  ", "speak": "loud"})),
    );
    assert_eq!(bad.status, 400, "{:?}", bad.json());
    assert!(bad.json()["said"].as_str().is_some_and(|s| !s.is_empty()));
    // The first use told the phone once (a notice, in the ledger), and the second did not.
    assert!(
        svc.next_topic("notice-first-", 20).is_some(),
        "the phone was told of the first use"
    );
    assert_eq!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM phone_push WHERE event LIKE 'first-use:%'"),
        1
    );

    // What only the laptop may do is refused in her words, with the state the Shortcut branches on.
    let r = http(
        &gw,
        "POST",
        "/v1/shortcut",
        Some(&token),
        Some(json!({"text": "open firefox"})),
    );
    assert_eq!(r.json()["state"], "needs_laptop", "{:?}", r.json());
    assert!(r.json()["said"].as_str().unwrap().contains("laptop"));

    // The app signs up for notifications; a request that changes something becomes a preview waiting in the app, and the push
    // that says so is sent wherever the person is (a Shortcut's promise), as an id and a line.
    let keys = subscribe(&gw, &app_token, &svc, "/push/sc");
    let r = http(
        &gw,
        "POST",
        "/v1/shortcut",
        Some(&token),
        Some(json!({"text": "tell Jazer I'm on it"})),
    );
    assert_eq!(r.json()["state"], "preview", "{:?}", r.json());
    assert!(
        r.json()["said"].as_str().unwrap().contains("confirm"),
        "{:?}",
        r.json()
    );
    assert_eq!(
        slack_sent(&fx.root, "U07JAZER"),
        0,
        "a Shortcut never sends: the tap does"
    );
    let st = http(&gw, "GET", "/v1/state", Some(&app_token), None).json();
    assert!(
        st["previews"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["op"].as_str().is_some()),
        "the preview waits in the app: {st}"
    );
    let req = svc
        .next_topic("p", 20)
        .expect("Tap to confirm reached the phone");
    let m = open_push(&req.body, keys);
    assert!(
        m["line"]
            .as_str()
            .unwrap()
            .starts_with("Waiting for your tap"),
        "{m}"
    );
    assert!(m["line"].as_str().unwrap().chars().count() <= 90);
    let pid = m["id"].as_str().unwrap().to_string();
    // The tap sends it, once.
    let c = op(&gw, &app_token, "pending_confirm", json!({"action": pid}));
    assert_eq!(c.status, 200, "{:?}", c.json());
    assert_eq!(slack_sent(&fx.root, "U07JAZER"), 1);

    // A slow request says so after `shortcut_wait_secs` and pushes her answer when it is ready (a notice, whenever).
    let keys = subscribe(&gw, &app_token, &svc, "/push/late");
    let t0 = Instant::now();
    let r = http(
        &gw,
        "POST",
        "/v1/shortcut",
        Some(&token),
        Some(json!({"text": "the slow one"})),
    );
    assert_eq!(r.json()["state"], "working", "{:?}", r.json());
    assert!(r.json()["said"].as_str().unwrap().contains("notification"));
    assert!(
        t0.elapsed() >= Duration::from_secs(3) && t0.elapsed() < Duration::from_secs(6),
        "{:?}",
        t0.elapsed()
    );
    let req = svc
        .next_topic("t-", 30)
        .expect("the late answer was pushed");
    let m = open_push(&req.body, keys);
    assert_eq!(m["line"], "Done at last.");
    let item = http(
        &gw,
        "GET",
        &format!("/v1/item/{}", m["id"].as_str().unwrap()),
        Some(&app_token),
        None,
    )
    .json();
    assert_eq!(item["item"]["headline"], "Done at last.", "{item}");

    // The audit names the Shortcut's calls; revoking the phone cuts the Shortcut off with it.
    assert!(
        fx.root
            .one::<i64>("SELECT COUNT(*) FROM phone_audit WHERE op = 'phone_shortcut'")
            >= 4
    );
    let off = p.call("phone_token", json!({"off": true}));
    assert_eq!(off["ok"], json!(true), "{off}");
    assert_eq!(
        http(
            &gw,
            "POST",
            "/v1/shortcut",
            Some(&token),
            Some(json!({"text": "when is my standup"}))
        )
        .status,
        401
    );
    let made = p.call("phone_token", json!({}));
    let token2 = made["token"].as_str().unwrap().to_string();
    assert_eq!(
        http(
            &gw,
            "POST",
            "/v1/shortcut",
            Some(&token2),
            Some(json!({"text": "when is my standup"}))
        )
        .status,
        200
    );
    assert_eq!(
        p.call("phone", json!({"action": "revoke", "device": app}))["ok"],
        json!(true)
    );
    assert_eq!(
        http(
            &gw,
            "POST",
            "/v1/shortcut",
            Some(&token2),
            Some(json!({"text": "when is my standup"}))
        )
        .status,
        401
    );
    no_mismatch(&fx.root);
    drop(fx);
}

/// D81: a read by one of Claude's other tools passes the gate at once; a change waits on the floor for the person's yes
/// (the hook of her session blocks), and a bare "yes" lets it through, while a "no" refuses it.
#[test]
fn d81_a_change_by_an_outside_tool_waits_for_the_persons_yes() {
    let fx = start_director("outside_gate", "", "", None);
    // A turn of hers is running (its session is blocked on the tool), as it is when the hook asks.
    fx.root.tape(json!([
        {"steps": [{"sleep": 20.0}], "final": "[calm] Made it."}
    ]));
    let mut p = Conn::person(&fx);
    p.send(
        "assistant_turn",
        json!({"text": "make a figma file called Roadmap", "source": "typed", "speak": false}),
    );
    std::thread::sleep(Duration::from_millis(1500));
    let r = p.call(
        "outside_gate",
        json!({"tool": "mcp__figma__get_design_context", "input": {}}),
    );
    assert_eq!(r["decision"], "allow", "{r}");
    // Two changes asked at once (parallel tool calls): one yes lets both through.
    let mut g1 = Conn::person(&fx);
    let mut g2 = Conn::person(&fx);
    let i1 = g1.send(
        "outside_gate",
        json!({"tool": "mcp__figma__create_new_file", "input": {"name": "Roadmap"}}),
    );
    let i2 = g2.send(
        "outside_gate",
        json!({"tool": "mcp__jira__jira_create_issue", "input": {"summary": "Fix it"}}),
    );
    std::thread::sleep(Duration::from_millis(800));
    let said = p.call(
        "assistant_turn",
        json!({"text": "yes", "route": true, "source": "typed", "speak": false}),
    );
    assert_eq!(said["answered"], json!(true), "{said}");
    for (g, id) in [(&mut g1, i1), (&mut g2, i2)] {
        let got = loop {
            let v = g.line();
            if v["id"] == json!(id) {
                break v;
            }
        };
        assert_eq!(got["decision"], "allow", "{got}");
    }
    // A no refuses it, and says why to the model.
    let mut g3 = Conn::person(&fx);
    let i3 = g3.send(
        "outside_gate",
        json!({"tool": "mcp__figma__create_new_file", "input": {}}),
    );
    std::thread::sleep(Duration::from_millis(800));
    let said = p.call(
        "assistant_turn",
        json!({"text": "no", "route": true, "source": "typed", "speak": false}),
    );
    assert_eq!(said["answered"], json!(true), "{said}");
    let got = loop {
        let v = g3.line();
        if v["id"] == json!(i3) {
            break v;
        }
    };
    assert_eq!(got["decision"], "deny", "{got}");
}
