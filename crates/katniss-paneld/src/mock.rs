//! Canned PROTOCOL daemon (v1 ops here, v2 in `mock_launcher`). `PROTOCOL.md` §7; `EXECUTION-PLAN.md` Phase 1 task 6.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use katniss_panel_proto::ops::KNOWN_OPS;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::mock_launcher::{LauncherFixture, LauncherMock};
use katniss_panel_proto::{
    Config, ErrorBody, ErrorCode, Meaning, ModelStatus, Op, Request, ResultGroup, ResultRow,
    SearchResult, Status, MAX_LINE_BYTES, PROTOCOL_VERSION,
};

const QUEUE_CAP: usize = 256;
const DEFAULT_FIXTURE: &str = include_str!("fixture_default.json");
const DAEMON_VERSION: &str = env!("CARGO_PKG_VERSION");
/// v2 adds `apps` and `clipboard` (D22); the mock serves both from `fixture_launcher.json`.
const CAPABILITIES: &[&str] = &[
    "code",
    "audio",
    "video",
    "ocr",
    "apps",
    "clipboard",
    "calc",
    "extensions",
    "ext-ui-2",
    "ext-ui-3",
    "ext-ui-4",
    "island-voice",
];

pub struct MockOpts {
    pub socket: Option<PathBuf>,
    pub fixture: Option<PathBuf>,
    pub latency_ms: u64,
    /// Artificial `apps_query` latency (the panel's ↵-waits-for-the-launcher check, 11.4).
    pub apps_latency_ms: u64,
}

#[derive(Clone, Deserialize)]
struct CannedSearch {
    #[serde(rename = "match")]
    needle: String,
    #[serde(default)]
    groups: Vec<ResultGroup>,
    #[serde(default)]
    weaker: Vec<ResultRow>,
    #[serde(default = "skipped")]
    meaning: Meaning,
}

fn skipped() -> Meaning {
    Meaning::Skipped
}

#[derive(Clone, Deserialize)]
struct StatusStep {
    #[serde(default)]
    delay_ms: u64,
    #[serde(default = "one")]
    repeat: u32,
    #[serde(default)]
    patch: Value,
}

fn one() -> u32 {
    1
}

#[derive(Clone, Deserialize)]
struct FixtureFile {
    #[serde(default = "ready")]
    state: String,
    #[serde(default)]
    status: Status,
    #[serde(default)]
    model_status: ModelStatus,
    #[serde(default)]
    searches: Vec<CannedSearch>,
    #[serde(default)]
    segments: BTreeMap<String, String>,
    #[serde(default)]
    status_script: Vec<StatusStep>,
    /// Apps, clipboard and calculator rows. Absent → `fixture_launcher.json`.
    #[serde(default)]
    launcher: Option<LauncherFixture>,
}

fn ready() -> String {
    "ready".into()
}

struct MockState {
    fixture: FixtureFile,
    latency: Duration,
    apps_latency: Duration,
    config: Mutex<Config>,
    status: Mutex<Status>,
    launcher: LauncherMock,
    /// Phase 9, the real code over a throwaway `state.sqlite` ([`MockHost`]).
    desk: Arc<crate::desk::Desk>,
    ext: crate::ext::Registry,
}

/// The mock's desk host: a private state dir, and paste/spawn only recorded (never run), so a
/// harness can't lock a keyboard or log the user out.
pub struct MockHost {
    state_dir: std::path::PathBuf,
    state: Mutex<Option<crate::state::StateDb>>,
    pub log: Mutex<Vec<String>>,
}

impl MockHost {
    pub fn new(state_dir: std::path::PathBuf) -> Self {
        Self {
            state_dir,
            state: Mutex::new(None),
            log: Mutex::new(Vec::new()),
        }
    }
}

impl crate::desk::Host for MockHost {
    fn with_state(
        &self,
        f: &mut dyn FnMut(&crate::state::StateDb) -> Result<Value, katniss_panel_core::DbError>,
    ) -> Result<Value, String> {
        let mut slot = self.state.lock().expect("mock state");
        if slot.is_none() {
            *slot = Some(crate::state::StateDb::open(&self.state_dir).map_err(|e| e.to_string())?);
        }
        f(slot.as_ref().expect("open")).map_err(|e| e.to_string())
    }

    fn paste_text(&self, text: &str, copy_only: bool) -> Result<(), String> {
        let verb = if copy_only { "copy" } else { "paste" };
        self.log.lock().expect("log").push(format!("{verb} {text}"));
        Ok(())
    }

    fn spawn(&self, argv: &[String]) -> Result<(), String> {
        let line = format!("spawn {}", argv.join(" "));
        eprintln!("mock: {line}");
        self.log.lock().expect("log").push(line);
        Ok(())
    }

    /// Canned answers for the read-only probes; nothing is run.
    fn capture(&self, argv: &[String], _timeout: Duration) -> Result<String, String> {
        let line = format!("capture {}", argv.join(" "));
        eprintln!("mock: {line}");
        self.log.lock().expect("log").push(line);
        match argv.first().map(String::as_str) {
            Some("omarchy-toggle-nightlight") => {
                Ok(r#"{"enabled":false,"temperature":6500}"#.into())
            }
            Some("omarchy-shell") => Ok("off\n".into()),
            Some("omarchy-theme-list") => Ok("Catppuccin\nGruvbox\nKanagawa\nTokyo Night\n".into()),
            Some("omarchy-theme-current") => Ok("Tokyo Night\n".into()),
            // The `panel` CLI the desk runs for the keyboard lock and autostart (nothing is locked or enabled).
            Some("katniss-panel") => {
                Ok(match argv.get(1..).unwrap_or_default().join(" ").as_str() {
                    "autostart status" => "enabled\n".into(),
                    "keyboard status" => "{\"locked\":false}\n".into(),
                    "keyboard unlock" => "{\"unlocked\":[]}\n".into(),
                    a if a.starts_with("keyboard lock ") => {
                        format!(
                            "{{\"locked\":true,\"seconds\":{}}}\n",
                            a.trim_start_matches("keyboard lock ")
                        )
                    }
                    _ => String::new(),
                })
            }
            _ => Ok(String::new()),
        }
    }

    fn home(&self) -> std::path::PathBuf {
        self.state_dir.join("home")
    }

    fn script_dirs(&self) -> Vec<std::path::PathBuf> {
        vec![self.state_dir.join("bin")]
    }

    fn menu_files(&self) -> Vec<std::path::PathBuf> {
        vec![self.state_dir.join("omarchy-menu.jsonc")]
    }

    fn uwsm(&self) -> bool {
        false
    }

    fn keylock_state(&self) -> Option<Value> {
        None
    }

    fn proc_source(&self) -> Box<dyn crate::desk::procs::Source> {
        Box::<crate::desk::procs::Fake>::default()
    }

    fn clipboard_text(&self) -> String {
        "copied text".into()
    }

    fn panel_exe(&self) -> String {
        "katniss-panel".into()
    }

    fn timer_sound(&self) -> bool {
        true
    }

    fn state_exists(&self) -> bool {
        self.state_dir.join("state.sqlite").exists()
    }
}

/// Fixture `omarchy-*` scripts for "All Omarchy commands" (never run: spawn only logs).
fn write_mock_scripts(dir: &std::path::Path) {
    let bin = dir.join("bin");
    let _ = fs::create_dir_all(&bin);
    for (name, body) in [
        ("omarchy-theme-bg-next", "# omarchy:summary=Cycle to the next background for the current theme\n"),
        ("omarchy-update", "# omarchy:summary=Update Omarchy and the system\ngum confirm \"Update?\"\n"),
        ("omarchy-toggle-idle", "# omarchy:summary=Toggle idle behavior\n# omarchy:args=[toggle|stay-awake|allow-idle|status]\n"),
        ("omarchy-theme-set", "# omarchy:summary=Apply an Omarchy theme\n# omarchy:args=<theme-name>\n"),
        ("omarchy-internal", "# omarchy:summary=Internal\n# omarchy:hidden=true\n"),
    ] {
        let _ = fs::write(bin.join(name), body);
    }
    // A slice of Omarchy's menu (D35) in its own format; guards are never run here.
    let _ = fs::write(
        dir.join("omarchy-menu.jsonc"),
        r#"{
  // Mock Omarchy menu
  "apps": {"icon":"󰀻","label":"Apps","provider":"apps"},
  "style": {"icon":"","label":"Style"},
  "install": {"icon":"󰉉","label":"Install"},
  "remove": {"icon":"󰭌","label":"Remove","aliases":["uninstall"]},
  "update": {"icon":"","label":"Update","aliases":["restart","refresh"]},
  "system": {"icon":"","label":"System","aliases":["power-menu"]},
  "system.lock": {"icon":"","label":"Lock","action":"omarchy-system-lock"},
  "system.reboot": {"icon":"󰜉","label":"Reboot","action":"omarchy-system-reboot"},
  "style.theme": {"icon":"󰸌","label":"Theme","aliases":["theme","themes"],"action":"omarchy-theme-switcher"},
  "install.package": {"icon":"󰣇","label":"Package","action":"xdg-terminal-exec --app-id=org.omarchy.terminal omarchy-pkg-install"},
  "install.aur": {"icon":"󰣇","label":"AUR","action":"xdg-terminal-exec --app-id=org.omarchy.terminal omarchy-pkg-aur-install"},
  "install.browser": {"icon":"","label":"Browser"},
  "install.browser.firefox": {"icon":"","label":"Firefox","action":"omarchy-install-browser firefox"},
  "remove.package": {"icon":"󰣇","label":"Package","action":"omarchy-pkg-remove"},
  "update.omarchy": {"icon":"","label":"Omarchy","action":"omarchy-launch-floating-terminal-with-presentation omarchy-update"},
  "update.channel": {"icon":"󰔫","label":"Channel"},
  "update.channel.stable": {"icon":"","label":"Stable","checked":"true","action":"omarchy-channel-set stable"},
}
"#,
    );
}

/// Five snippets and two timers, so every Phase 9 view has something to show.
fn seed_desk(desk: &crate::desk::Desk) {
    let sink = crate::desk::Sink::new(|_| {}, || false);
    let snippets = [
        ("Email signature", ";sig", "Best,\nAlex"),
        (
            "Meeting link",
            ";meet",
            "https://meet.example.com/katniss-panel",
        ),
        (
            "Greeting",
            ";hi",
            "Hi {argument:name}, thanks for reaching out!",
        ),
        ("Today's date", ";date", "{date}"),
        ("Quote clipboard", ";quote", "> {clipboard}"),
    ];
    for (name, keyword, body) in snippets {
        let _ = desk.handle(
            serde_json::from_value(json!({"op": "snippet_save", "snippet": {"name": name, "keyword": keyword, "body": body}}))
                .expect("op"),
            sink.clone(),
        );
    }
    let _ = desk.handle(
        serde_json::from_value(json!({"op": "timer_start", "seconds": 1500, "label": "Tea"}))
            .expect("op"),
        sink.clone(),
    );
    if let Ok(t) = desk.handle(
        serde_json::from_value(json!({"op": "timer_start", "seconds": 600, "label": "Stretch"}))
            .expect("op"),
        sink.clone(),
    ) {
        let _ = desk.handle(
            serde_json::from_value(json!({"op": "timer_pause", "timer_id": t["timer"]["id"]}))
                .expect("op"),
            sink,
        );
    }
}

enum Queued {
    Line(String),
    Status(Value),
}

struct Outbox {
    q: Mutex<VecDeque<Queued>>,
    cv: Condvar,
    dead: AtomicBool,
}

impl Outbox {
    fn new() -> Self {
        Self {
            q: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            dead: AtomicBool::new(false),
        }
    }

    fn push_line(&self, line: String) {
        let mut q = self.q.lock().expect("outbox");
        q.push_back(Queued::Line(line));
        self.cv.notify_one();
    }

    fn push_status(&self, status: Value) {
        let mut q = self.q.lock().expect("outbox");
        if let Some(existing) = q.iter_mut().find(|item| matches!(item, Queued::Status(_))) {
            *existing = Queued::Status(status);
        } else if q.len() < QUEUE_CAP {
            q.push_back(Queued::Status(status));
        }
        self.cv.notify_one();
    }

    fn pop(&self) -> Option<Queued> {
        let mut q = self.q.lock().expect("outbox");
        loop {
            if self.dead.load(Ordering::Relaxed) && q.is_empty() {
                return None;
            }
            if let Some(item) = q.pop_front() {
                return Some(item);
            }
            q = self.cv.wait(q).expect("outbox wait");
        }
    }

    fn close(&self) {
        self.dead.store(true, Ordering::Relaxed);
        self.cv.notify_all();
    }
}

struct Conn {
    helloed: bool,
    out: Arc<Outbox>,
    inflight: Arc<Mutex<Option<u64>>>,
    epoch: Arc<AtomicU64>,
    last_status: Mutex<Option<Instant>>,
    sink: crate::desk::Sink,
}

pub fn run(opts: MockOpts) -> io::Result<()> {
    let fixture = load_fixture(opts.fixture.as_deref())?;
    let socket = opts.socket.unwrap_or_else(default_socket);
    if let Some(parent) = socket.parent() {
        // `$XDG_RUNTIME_DIR/panel` is 0700. Do not chmod `/tmp` (test sockets live there).
        if !parent.exists() {
            fs::create_dir_all(parent)?;
            let mut perms = fs::metadata(parent)?.permissions();
            perms.set_mode(0o700);
            fs::set_permissions(parent, perms)?;
        }
    }
    let launcher = LauncherMock::new(
        fixture
            .launcher
            .clone()
            .unwrap_or_else(LauncherFixture::default_fixture),
    );
    // `<socket>.state`: one per mock (tests run several side by side in /tmp), empty each run.
    let desk_dir = std::path::PathBuf::from(format!("{}.state", socket.display()));
    let _ = fs::remove_dir_all(&desk_dir);
    write_mock_scripts(&desk_dir);
    let desk = crate::desk::Desk::new(Arc::new(MockHost::new(desk_dir)));
    seed_desk(&desk);
    let state = Arc::new(MockState {
        desk,
        ext: crate::ext::Registry::new(),
        launcher,
        status: Mutex::new(fixture.status.clone()),
        config: Mutex::new(Config::default()),
        fixture,
        latency: Duration::from_millis(opts.latency_ms),
        apps_latency: Duration::from_millis(opts.apps_latency_ms),
    });

    // Bind only once the state is built: a client that connects early would otherwise wait out
    // the setup inside its first request, and `ui-trace` would bill it to `hello`.
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    let mut sock_perms = fs::metadata(&socket)?.permissions();
    sock_perms.set_mode(0o600);
    fs::set_permissions(&socket, sock_perms)?;

    eprintln!("katniss-paneld --mock listening on {}", socket.display());
    for incoming in listener.incoming() {
        let stream = incoming?;
        let state = Arc::clone(&state);
        thread::spawn(move || {
            if let Err(err) = handle_conn(stream, state) {
                if err.kind() != io::ErrorKind::BrokenPipe {
                    eprintln!("katniss-paneld --mock connection: {err}");
                }
            }
        });
    }
    Ok(())
}

fn default_socket() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    runtime.join("katniss-panel/katniss-paneld.sock")
}

fn load_fixture(path: Option<&Path>) -> io::Result<FixtureFile> {
    let raw = match path {
        Some(p) => fs::read_to_string(p)?,
        None => DEFAULT_FIXTURE.to_string(),
    };
    serde_json::from_str(&raw).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

fn handle_conn(stream: UnixStream, state: Arc<MockState>) -> io::Result<()> {
    let writer = stream.try_clone()?;
    let out = Arc::new(Outbox::new());
    let out_w = Arc::clone(&out);
    let write_thread = thread::spawn(move || writer_loop(writer, out_w));

    let mut conn = Conn {
        helloed: false,
        out: Arc::clone(&out),
        inflight: Arc::new(Mutex::new(None)),
        epoch: Arc::new(AtomicU64::new(0)),
        last_status: Mutex::new(None),
        sink: {
            let push = Arc::clone(&out);
            let alive = Arc::clone(&out);
            crate::desk::Sink::new(
                move |line| push.push_line(line),
                move || !alive.dead.load(Ordering::Relaxed),
            )
        },
    };
    let mut reader = BufReader::new(stream);
    loop {
        match read_line(&mut reader) {
            Line::Eof => break,
            Line::TooLarge => {
                conn.out.push_line(r#"{"error":"too_large"}"#.into());
                break;
            }
            Line::Err(err) => return Err(err),
            Line::Ok(buf) => dispatch_line(&buf, &mut conn, &state)?,
        }
    }
    out.close();
    state.desk.forget(&conn.sink);
    state.ext.disconnect(&conn.sink);
    let _ = write_thread.join();
    Ok(())
}

enum Line {
    Ok(Vec<u8>),
    Eof,
    TooLarge,
    Err(io::Error),
}

fn read_line(reader: &mut BufReader<UnixStream>) -> Line {
    let mut buf = Vec::new();
    loop {
        let mut byte = [0u8; 1];
        match reader.read_exact(&mut byte) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
                return if buf.is_empty() {
                    Line::Eof
                } else {
                    Line::Ok(buf)
                };
            }
            Err(err) => return Line::Err(err),
        }
        if byte[0] == b'\n' {
            return Line::Ok(buf);
        }
        buf.push(byte[0]);
        if buf.len() > MAX_LINE_BYTES {
            return Line::TooLarge;
        }
    }
}

fn dispatch_line(buf: &[u8], conn: &mut Conn, state: &Arc<MockState>) -> io::Result<()> {
    let text = match std::str::from_utf8(buf) {
        Ok(s) => s.trim(),
        Err(_) => {
            reply_error(conn, None, ErrorCode::BadRequest, "line is not UTF-8");
            return Ok(());
        }
    };
    if text.is_empty() {
        return Ok(());
    }
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(err) => {
            reply_error(conn, None, ErrorCode::BadRequest, err.to_string());
            return Ok(());
        }
    };
    let id = value.get("id").and_then(Value::as_u64);
    if id == Some(0) {
        reply_error(
            conn,
            id,
            ErrorCode::BadRequest,
            "id must be a positive integer",
        );
        return Ok(());
    }
    let Some(op_name) = value.get("op").and_then(Value::as_str) else {
        reply_error(conn, id, ErrorCode::BadRequest, "missing op");
        return Ok(());
    };
    if !KNOWN_OPS.contains(&op_name) {
        reply_error(
            conn,
            id,
            ErrorCode::UnknownOp,
            format!("unknown op {op_name}"),
        );
        return Ok(());
    }
    let req: Request = match serde_json::from_value(value) {
        Ok(r) => r,
        Err(err) => {
            reply_error(conn, id, ErrorCode::BadRequest, err.to_string());
            return Ok(());
        }
    };
    handle_op(req, conn, state);
    Ok(())
}

fn handle_op(req: Request, conn: &mut Conn, state: &Arc<MockState>) {
    let id = req.id;
    if !matches!(req.op, Op::Hello { .. }) && !conn.helloed {
        reply_error(
            conn,
            Some(id),
            ErrorCode::BadRequest,
            "hello must be the first request",
        );
        return;
    }
    match req.op {
        Op::Hello { protocol, .. } => {
            if !(katniss_panel_proto::OLDEST_PROTOCOL..=PROTOCOL_VERSION).contains(&protocol) {
                reply_error(
                    conn,
                    Some(id),
                    ErrorCode::BadRequest,
                    "Katniss was updated, restart it",
                );
                return;
            }
            conn.helloed = true;
            reply_ok(
                conn,
                id,
                json!({
                    // The version the client speaks: a v2 panel keeps working (v3 is additive).
                    "protocol": protocol,
                    "daemon": DAEMON_VERSION,
                    "capabilities": CAPABILITIES
                        .iter()
                        .chain(state.desk.capabilities())
                        .collect::<Vec<_>>(),
                    "state": state.fixture.state,
                }),
            );
        }
        Op::PanelOpened | Op::Pause | Op::Resume => reply_ok(conn, id, json!({})),
        Op::Typing { .. } => reply_ok(conn, id, json!({})),
        Op::Search {
            text,
            mode: _,
            code: _,
            kinds: _,
            limit: _,
            prefix_last: _,
            gen,
        } => start_search(id, gen, text, conn, state),
        Op::Cancel { target_id } => {
            let cancelled = {
                let mut slot = conn.inflight.lock().expect("inflight");
                if *slot == Some(target_id) {
                    *slot = None;
                    conn.epoch.fetch_add(1, Ordering::SeqCst);
                    true
                } else {
                    false
                }
            };
            if cancelled {
                reply_error(conn, Some(target_id), ErrorCode::Cancelled, "cancelled");
            }
            reply_ok(conn, id, json!({}));
        }
        Op::Thumbnail { .. } => reply_ok(
            conn,
            id,
            json!({"file": "/tmp/katniss-panel-mock/thumb.png"}),
        ),
        Op::Preview { .. } => reply_ok(conn, id, json!({"type": "text", "text": "mock preview"})),
        Op::TextOfSegment { segment_id, .. } => {
            match state.fixture.segments.get(&segment_id.to_string()) {
                Some(text) => reply_ok(conn, id, json!({"text": text})),
                None => reply_error(conn, Some(id), ErrorCode::NotFound, "unknown segment"),
            }
        }
        Op::Open { .. } | Op::Reveal { .. } | Op::QuickLook { .. } | Op::Sync { .. } => {
            reply_ok(conn, id, json!({}))
        }
        Op::CopyPath { path } => reply_ok(conn, id, json!({"text": path.display()})),
        Op::Subscribe { topics } => {
            reply_ok(conn, id, json!({}));
            for topic in topics {
                match topic.as_str() {
                    "status" => emit_status(conn, state, true),
                    "folders" => {
                        let roots = state.config.lock().expect("config").roots.clone();
                        conn.out
                            .push_line(json!({"event": "folders", "roots": roots}).to_string());
                    }
                    "model" => {
                        conn.out.push_line(
                            json!({
                                "event": "model",
                                "present": state.fixture.model_status.present,
                                "verified": state.fixture.model_status.verified,
                                "bytes": state.fixture.model_status.bytes,
                                "total": state.fixture.model_status.total,
                                "downloading": state.fixture.model_status.downloading,
                            })
                            .to_string(),
                        );
                    }
                    "island" => state.desk.island.subscribe(conn.sink.clone()),
                    "voice_level" => state.desk.island.subscribe_levels(conn.sink.clone()),
                    _ => {}
                }
            }
            if !state.fixture.status_script.is_empty() {
                let script = state.fixture.status_script.clone();
                let state = Arc::clone(state);
                let out = Arc::clone(&conn.out);
                thread::spawn(move || run_status_script(script, state, out));
            }
        }
        Op::Status => {
            let snap = state.status.lock().expect("status").clone();
            reply_ok(conn, id, serde_json::to_value(snap).unwrap_or(json!({})));
        }
        Op::ConfigGet => {
            let cfg = state.config.lock().expect("config").clone();
            reply_ok(conn, id, serde_json::to_value(cfg).unwrap_or(json!({})));
        }
        Op::ConfigSet { patch } => {
            let mut cfg = state.config.lock().expect("config");
            merge_config(&mut cfg, &patch);
            state.ext.set_disabled(cfg.disabled_extensions());
            reply_ok(conn, id, serde_json::to_value(&*cfg).unwrap_or(json!({})));
        }
        Op::Estimate { paths, .. } => {
            let mut per_path = Vec::new();
            for path in paths {
                let row = json!({
                    "path": path,
                    "files": 0,
                    "by_kind": {},
                    "est_seconds": 0,
                    "est_bytes": 0,
                    "skips": [],
                });
                conn.out
                    .push_line(json!({"event": "estimate", "per_path": [row.clone()]}).to_string());
                per_path.push(row);
            }
            reply_ok(conn, id, json!({"per_path": per_path}));
        }
        Op::ModelStatus => {
            reply_ok(
                conn,
                id,
                serde_json::to_value(&state.fixture.model_status).unwrap_or(json!({})),
            );
        }
        Op::ModelDownload { .. } => reply_ok(conn, id, json!({})),
        Op::Doctor => reply_ok(conn, id, json!({"ok": true, "checks": []})),
        Op::SetHotkey { .. } => reply_ok(conn, id, json!({})),
        Op::ExtRestart { .. } => reply_error(
            conn,
            Some(id),
            ErrorCode::NotFound,
            "the mock manages no extensions",
        ),
        Op::EmbedTexts { .. } => reply_error(
            conn,
            Some(id),
            ErrorCode::NotReady,
            "the mock has no embedder",
        ),
        op if op.is_v4() => match state.ext.handle(op, &conn.sink) {
            Some(Ok(body)) => reply_ok(conn, id, body),
            Some(Err((code, message))) => reply_error(conn, Some(id), code, message),
            None => reply_error(conn, Some(id), ErrorCode::Internal, "unrouted op"),
        },
        op if op.is_v3() => match state.desk.handle(op, conn.sink.clone()) {
            Ok(body) => reply_ok(conn, id, body),
            Err((code, message)) => reply_error(conn, Some(id), code, message),
        },
        op => {
            // Blocks this connection like a slow daemon would delay the answer.
            if matches!(op, Op::AppsQuery { .. }) && !state.apps_latency.is_zero() {
                std::thread::sleep(state.apps_latency);
            }
            match state.launcher.handle(op) {
                Ok(body) => reply_ok(conn, id, body),
                Err((code, message)) => reply_error(conn, Some(id), code, message),
            }
        }
    }
}

fn start_search(id: u64, gen: u64, text: String, conn: &Conn, state: &Arc<MockState>) {
    {
        let mut slot = conn.inflight.lock().expect("inflight");
        if let Some(old) = slot.take() {
            reply_error(conn, Some(old), ErrorCode::Superseded, "superseded");
        }
        *slot = Some(id);
    }
    let epoch = conn.epoch.fetch_add(1, Ordering::SeqCst) + 1;
    let result = canned_search(&state.fixture, &text, gen, state.latency);
    let latency = state.latency;
    let out = Arc::clone(&conn.out);
    let inflight = Arc::clone(&conn.inflight);
    let conn_epoch = Arc::clone(&conn.epoch);
    thread::spawn(move || {
        if !latency.is_zero() {
            thread::sleep(latency);
        }
        if conn_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        let mut slot = inflight.lock().expect("inflight");
        if *slot != Some(id) {
            return;
        }
        *slot = None;
        drop(slot);
        let mut body = serde_json::to_value(&result).unwrap_or(json!({}));
        if let Value::Object(map) = &mut body {
            map.insert("id".into(), json!(id));
            map.insert("ok".into(), json!(true));
        }
        out.push_line(body.to_string());
    });
}

fn canned_search(fixture: &FixtureFile, text: &str, gen: u64, latency: Duration) -> SearchResult {
    let canned = fixture
        .searches
        .iter()
        .find(|c| !c.needle.is_empty() && text.contains(&c.needle));
    SearchResult {
        gen,
        groups: canned.map(|c| c.groups.clone()).unwrap_or_default(),
        weaker: canned.map(|c| c.weaker.clone()).unwrap_or_default(),
        took_ms: latency.as_millis() as u64,
        meaning: canned.map(|c| c.meaning).unwrap_or(Meaning::Skipped),
        counts: canned
            .map(|c| {
                c.groups
                    .iter()
                    .map(|g| (g.kind.clone(), g.rows.len() as u64))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn emit_status(conn: &Conn, state: &MockState, force: bool) {
    let now = Instant::now();
    if !force {
        let mut last = conn.last_status.lock().expect("last_status");
        if let Some(prev) = *last {
            if now.duration_since(prev) < Duration::from_millis(250) {
                let snap = state.status.lock().expect("status").clone();
                let mut v = serde_json::to_value(snap).unwrap_or(json!({}));
                if let Value::Object(map) = &mut v {
                    map.insert("event".into(), json!("status"));
                }
                conn.out.push_status(v);
                return;
            }
        }
        *last = Some(now);
    }
    let snap = state.status.lock().expect("status").clone();
    let mut v = serde_json::to_value(snap).unwrap_or(json!({}));
    if let Value::Object(map) = &mut v {
        map.insert("event".into(), json!("status"));
    }
    conn.out.push_status(v);
}

fn run_status_script(script: Vec<StatusStep>, state: Arc<MockState>, out: Arc<Outbox>) {
    for step in script {
        for _ in 0..step.repeat.max(1) {
            if !Duration::from_millis(step.delay_ms).is_zero() {
                thread::sleep(Duration::from_millis(step.delay_ms));
            }
            if out.dead.load(Ordering::Relaxed) {
                return;
            }
            {
                let mut status = state.status.lock().expect("status");
                apply_patch(&mut status, &step.patch);
                let mut v = serde_json::to_value(&*status).unwrap_or(json!({}));
                if let Value::Object(map) = &mut v {
                    map.insert("event".into(), json!("status"));
                }
                out.push_status(v);
            }
        }
    }
}

fn apply_patch(status: &mut Status, patch: &Value) {
    let Ok(mut base) = serde_json::to_value(&*status) else {
        return;
    };
    merge_objects(&mut base, patch);
    if let Ok(next) = serde_json::from_value(base) {
        *status = next;
    }
}

fn merge_objects(base: &mut Value, patch: &Value) {
    let (Value::Object(dst), Value::Object(src)) = (base, patch) else {
        return;
    };
    for (k, v) in src {
        if matches!(k.as_str(), "main" | "code" | "counts") && v.is_object() {
            merge_objects(dst.entry(k.clone()).or_insert_with(|| json!({})), v);
        } else {
            dst.insert(k.clone(), v.clone());
        }
    }
}

/// The real daemon's merge (`config_file::apply_patch`), so a nested `ui`/`clipboard` patch keeps
/// the keys it doesn't name. A shallow merge dropped such a patch whole.
fn merge_config(cfg: &mut Config, patch: &Value) {
    if let Ok(next) = crate::config_file::apply_patch(cfg, patch) {
        *cfg = next;
    }
}

fn reply_ok(conn: &Conn, id: u64, body: Value) {
    let mut out = body;
    match &mut out {
        Value::Object(map) => {
            map.insert("id".into(), json!(id));
            map.insert("ok".into(), json!(true));
        }
        other => {
            out = json!({"id": id, "ok": true, "value": other});
        }
    }
    conn.out.push_line(out.to_string());
}

fn reply_error(conn: &Conn, id: Option<u64>, code: ErrorCode, message: impl Into<String>) {
    let err = ErrorBody::new(code, message);
    let mut body = json!({"ok": false, "error": err});
    if let (Some(id), Value::Object(map)) = (id, &mut body) {
        map.insert("id".into(), json!(id));
    }
    conn.out.push_line(body.to_string());
}

fn writer_loop(mut stream: UnixStream, out: Arc<Outbox>) {
    while let Some(item) = out.pop() {
        let line = match item {
            Queued::Line(s) => s,
            Queued::Status(v) => v.to_string(),
        };
        if writeln!(stream, "{line}").is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_patch_keeps_sibling_keys() {
        let mut cfg = Config::default();
        let motion = cfg.ui.reduce_motion;
        merge_config(&mut cfg, &json!({"ui": {"pop_to_root_seconds": 120}}));
        assert_eq!(cfg.ui.pop_to_root_seconds, 120);
        assert_eq!(cfg.ui.reduce_motion, motion);
        merge_config(&mut cfg, &json!({"clipboard": {"max_entries": 500}}));
        assert_eq!(cfg.clipboard.max_entries, 500);
        assert_eq!(cfg.ui.pop_to_root_seconds, 120);
    }
}
