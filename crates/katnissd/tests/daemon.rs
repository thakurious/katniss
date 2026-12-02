//! `katnissd` as a process: the socket contract, start-up refusals, crash recovery, shutdown, and a
//! simulated suspend on a private D-Bus (PLAN A1 acceptance). Each test gets its own short temp root
//! (Unix socket paths are limited to 108 bytes).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

static N: AtomicUsize = AtomicUsize::new(0);

struct Root(PathBuf);

impl Root {
    fn new() -> Self {
        let p = PathBuf::from(format!(
            "/tmp/almt-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("run")).unwrap();
        Self(p)
    }
    fn socket(&self) -> PathBuf {
        self.0.join("run/katniss/katnissd.sock")
    }
    fn db(&self) -> PathBuf {
        self.0.join("data/katniss/katniss.sqlite")
    }
    fn config(&self) -> PathBuf {
        self.0.join("config/katniss/config.toml")
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn command(root: &Root, bus: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_katnissd"));
    c.env_clear()
        .env("PATH", {
            let mut p = std::ffi::OsString::from(root.0.join("bin"));
            p.push(":");
            p.push(std::env::var_os("PATH").unwrap_or_default());
            p
        })
        .env("HOME", root.0.join("home"))
        .env("XDG_CONFIG_HOME", root.0.join("config"))
        .env("XDG_DATA_HOME", root.0.join("data"))
        .env("XDG_CACHE_HOME", root.0.join("cache"))
        .env("XDG_RUNTIME_DIR", root.0.join("run"))
        .env("DBUS_SYSTEM_BUS_ADDRESS", bus)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    c
}

const NO_BUS: &str = "unix:path=/nonexistent/katniss-test-bus";

struct Daemon(Child);

impl Daemon {
    fn start(root: &Root, bus: &str) -> Self {
        let child = command(root, bus).spawn().unwrap();
        let d = Self(child);
        let until = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(root.socket()).is_err() {
            assert!(Instant::now() < until, "katnissd didn't come up");
            std::thread::sleep(Duration::from_millis(20));
        }
        d
    }
    fn term(mut self) -> std::process::Output {
        Command::new("kill")
            .arg(self.0.id().to_string())
            .status()
            .unwrap();
        let child = std::mem::replace(&mut self.0, Command::new("true").spawn().unwrap());
        child.wait_with_output().unwrap()
    }
    fn kill9(mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Client {
    r: BufReader<UnixStream>,
    w: UnixStream,
}

impl Client {
    fn raw(root: &Root) -> Self {
        let s = UnixStream::connect(root.socket()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        Self {
            r: BufReader::new(s.try_clone().unwrap()),
            w: s,
        }
    }
    fn hello(root: &Root) -> Self {
        let mut c = Self::raw(root);
        let r = c.send(&json!({"id": 1, "op": "hello", "protocol": 1, "client": "test"}));
        assert_eq!(r["ok"], json!(true), "{r}");
        c
    }
    fn line(&mut self, line: &str) -> Value {
        self.w.write_all(line.as_bytes()).unwrap();
        self.w.write_all(b"\n").unwrap();
        let mut buf = String::new();
        self.r.read_line(&mut buf).unwrap();
        serde_json::from_str(&buf).unwrap_or(Value::Null)
    }
    fn send(&mut self, v: &Value) -> Value {
        self.line(&v.to_string())
    }
    fn status(&mut self) -> Value {
        self.send(&json!({"id": 99, "op": "status"}))
    }
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("")
}

#[test]
fn socket_contract() {
    let root = Root::new();
    let _d = Daemon::start(&root, NO_BUS);
    let mut c = Client::raw(&root);

    let r = c.send(&json!({"id": 1, "op": "status"}));
    assert_eq!(
        (r["id"].clone(), code(&r)),
        (json!(1), "bad_request"),
        "hello comes first: {r}"
    );
    let r = c.send(&json!({"id": 2, "op": "hello", "protocol": 99}));
    assert_eq!(code(&r), "bad_request");
    assert!(
        r["error"]["message"].as_str().unwrap().contains("restart"),
        "{r}"
    );
    let r =
        c.send(&json!({"id": 3, "op": "hello", "protocol": 1, "client": "test", "extra": true}));
    assert_eq!(r["ok"], json!(true));
    assert_eq!(r["protocol"], json!(1));
    assert_eq!(r["id"], json!(3));

    let s = c.status();
    assert_eq!(s["ok"], json!(true));
    for key in [
        "daemon",
        "paths",
        "db",
        "day",
        "idle",
        "events_today",
        "queue",
        "llm_today",
        "system",
        "collectors",
        "meeting",
    ] {
        assert!(s.get(key).is_some(), "status lacks {key}: {s}");
    }
    assert_eq!(s["db"]["schema_version"], json!(katniss_core::db::LATEST));
    assert!(
        s["system"]["bus"]
            .as_str()
            .unwrap()
            .starts_with("unavailable"),
        "{s}"
    );
    assert_eq!(s["paths"]["socket"], json!(root.socket()));

    let r = c.send(&json!({"id": 4, "op": "frobnicate"}));
    assert_eq!((r["id"].clone(), code(&r)), (json!(4), "unknown_op"));
    let r = c.line("{not json");
    assert_eq!(code(&r), "bad_request");
    assert!(r.get("id").is_none());
    let r = c.send(&json!({"id": 5, "op": "jobs_retry"}));
    assert_eq!(code(&r), "bad_request");
    let r = c.send(&json!({"id": 6, "op": "jobs_cancel", "job": 12345}));
    assert_eq!(code(&r), "not_found");
    // One permanent job per collector, plus the search index; no `understand` job exists while
    // `llm.enabled` is false, so a fresh install makes no LLM call. The `learn` job (D73) counts the ledger without a
    // model; its one daily call is made only when `llm.enabled`.
    let r = c.send(&json!({"id": 7, "op": "jobs_list"}));
    let kinds: Vec<&str> = r["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.iter().all(|k| matches!(
            *k,
            "collect" | "index" | "vault" | "embed" | "meeting_scan" | "calendar_sync" | "learn"
        )),
        "{r}"
    );
    assert!(
        kinds.contains(&"index") && !kinds.contains(&"understand"),
        "{r}"
    );

    // A line over 4 MiB closes the connection with too_large; other clients are unaffected.
    let mut big = Client::hello(&root);
    let huge = format!(
        "{{\"id\":8,\"op\":\"status\",\"pad\":\"{}\"}}",
        "x".repeat(4 * 1024 * 1024 + 10)
    );
    // The daemon answers and hangs up after 4 MiB, possibly before we've finished writing: a write
    // error here is the connection closing, not a failure.
    let _ = big.w.write_all(huge.as_bytes());
    let _ = big.w.write_all(b"\n");
    let mut reply = String::new();
    big.r.read_line(&mut reply).unwrap();
    let r: Value = serde_json::from_str(&reply).unwrap_or(Value::Null);
    assert_eq!(r, json!({"error": "too_large"}));
    let mut rest = String::new();
    assert_eq!(
        big.r.read_to_string(&mut rest).unwrap_or(0),
        0,
        "connection closed"
    );
    assert_eq!(c.status()["ok"], json!(true));
}

/// The voice assistant's connection (A17.2, D41): it runs reads and local changes, holds what the person must say yes
/// to, refuses what isn't a capability, can't answer for the person, and the person's yes runs the held call once.
#[test]
fn the_assistant_runs_holds_and_only_the_person_answers() {
    let root = Root::new();
    let _d = Daemon::start(&root, NO_BUS);
    let mut a = Client::raw(&root);
    let r = a.send(&json!({"id": 1, "op": "hello", "protocol": 1, "client": "assistant", "scope": "assistant"}));
    assert_eq!(r["ok"], json!(true), "{r}");
    let r = a.send(&json!({"id": 2, "op": "todo_add", "text": "Send the invoice"}));
    assert_eq!(r["ok"], json!(true), "a local change runs: {r}");
    assert!(
        r["said"].as_str().unwrap().contains("Send the invoice"),
        "{r}"
    );
    let todo = r["todo"]["todo"].as_i64().unwrap();
    let r = a.send(&json!({"id": 3, "op": "settings_set", "changes": {"mcp.allow_writes": false}}));
    let held = r["held"]
        .as_u64()
        .unwrap_or_else(|| panic!("a setting is held for the person: {r}"));
    assert!(
        r["question"].as_str().unwrap().ends_with("Go ahead?"),
        "{r}"
    );
    let r = a.send(&json!({"id": 4, "op": "confirm_answer", "held": held, "yes": true}));
    assert_eq!(
        code(&r),
        "forbidden",
        "the assistant can't say yes for the person: {r}"
    );
    let r = a.send(&json!({"id": 5, "op": "subscribe"}));
    assert_eq!(code(&r), "forbidden", "{r}");
    let r = a.send(&json!({"id": 6, "op": "panel_call", "op_name": "x"}));
    assert_eq!(
        code(&r),
        "forbidden",
        "a Katniss call names a Katniss capability: {r}"
    );

    // The person (a plain connection: the Island, Katniss, the host on a spoken yes) sees it and answers.
    let mut p = Client::raw(&root);
    p.send(&json!({"id": 1, "op": "hello", "protocol": 1, "client": "test"}));
    let l = p.send(&json!({"id": 2, "op": "confirm_list"}));
    assert!(
        l["held"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["held"] == json!(held)),
        "{l}"
    );
    let r = p.send(&json!({"id": 3, "op": "confirm_answer", "held": held, "yes": true}));
    assert_eq!(r["ok"], json!(true), "the person's yes runs it: {r}");
    let r = p.send(&json!({"id": 4, "op": "confirm_answer", "held": held, "yes": true}));
    assert_eq!(code(&r), "not_found", "once only: {r}");
    let s = p.send(&json!({"id": 5, "op": "settings_list"}));
    assert!(s.to_string().contains("allow_writes"), "{s}");
    let r = p.send(&json!({"id": 6, "op": "todo_get", "todo": todo}));
    assert_eq!(r["todo"]["text"], json!("Send the invoice"));
}

#[test]
fn socket_and_its_directory_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = Root::new();
    let _d = Daemon::start(&root, NO_BUS);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&root.socket()), 0o600);
    assert_eq!(mode(root.socket().parent().unwrap()), 0o700);
}

#[test]
fn bad_config_refuses_to_start_with_the_key_named() {
    let root = Root::new();
    std::fs::create_dir_all(root.config().parent().unwrap()).unwrap();
    std::fs::write(root.config(), "[general]\nday_starts_at = \"late\"\n").unwrap();
    let out = command(&root, NO_BUS).output().unwrap();
    assert_eq!(out.status.code(), Some(78));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("general.day_starts_at"), "{err}");
    assert!(!root.socket().exists());
}

#[test]
fn second_daemon_refuses_and_a_stale_socket_is_replaced() {
    let root = Root::new();
    let first = Daemon::start(&root, NO_BUS);
    let out = command(&root, NO_BUS).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("another katnissd"));
    first.kill9();
    assert!(
        root.socket().exists(),
        "kill -9 leaves the socket file behind"
    );
    let _second = Daemon::start(&root, NO_BUS);
    assert_eq!(Client::hello(&root).status()["ok"], json!(true));
}

#[test]
fn sigterm_flushes_and_removes_the_socket() {
    let root = Root::new();
    let d = Daemon::start(&root, NO_BUS);
    let out = d.term();
    assert!(out.status.success(), "{out:?}");
    assert!(!root.socket().exists());
    // The WAL was checkpointed and truncated on the way out.
    let wal = root.db().with_extension("sqlite-wal");
    assert!(
        std::fs::metadata(&wal).map_or(0, |m| m.len()) == 0,
        "WAL not truncated"
    );
}

#[test]
fn job_running_at_kill_9_is_requeued_on_restart() {
    let root = Root::new();
    let d = Daemon::start(&root, NO_BUS);
    // What the runner does when it claims a job (the LLM lanes arrive in A3).
    {
        let conn = rusqlite::Connection::open(root.db()).unwrap();
        // Collectors write too: wait for the lock like the daemon does.
        conn.busy_timeout(Duration::from_secs(5)).unwrap();
        conn.execute(
            "INSERT INTO jobs(kind, key, payload, lane, state, attempts, next_at, created_at, updated_at)
             VALUES('summarize-session', 'summarize-session:claude:x:3', '{}', 'llm', 'running', 1, 0, 1, 1)",
            [],
        )
        .unwrap();
    }
    d.kill9();
    let _d = Daemon::start(&root, NO_BUS);
    let r = Client::hello(&root).send(&json!({"id": 2, "op": "jobs_list"}));
    let job = r["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["key"] == json!("summarize-session:claude:x:3"))
        .unwrap_or_else(|| panic!("job missing: {r}"));
    assert_eq!(job["state"], json!("queued"), "{r}");
    assert_eq!(
        job["error"],
        json!("interrupted (daemon stopped while running)")
    );
}

// ---- simulated suspend

/// A logind stand-in: hands out delay locks as pipe write ends, so the test can see when the daemon
/// lets go of one (the read end hits EOF).
struct FakeLogin {
    inhibits: Arc<AtomicUsize>,
    readers: Arc<Mutex<Vec<std::io::PipeReader>>>,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl FakeLogin {
    fn inhibit(&self, what: &str, _who: &str, _why: &str, mode: &str) -> zbus::zvariant::OwnedFd {
        assert_eq!((what, mode), ("sleep", "delay"));
        let (r, w) = std::io::pipe().unwrap();
        self.readers.lock().unwrap().push(r);
        self.inhibits.fetch_add(1, Ordering::SeqCst);
        std::os::fd::OwnedFd::from(w).into()
    }

    #[zbus(signal)]
    async fn prepare_for_sleep(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        start: bool,
    ) -> zbus::Result<()>;
}

struct Bus(Child, String);

impl Bus {
    fn start(root: &Root) -> Self {
        let addr = format!("unix:path={}", root.0.join("bus").display());
        let mut child = Command::new("dbus-daemon")
            .args([
                "--session",
                "--nofork",
                "--print-address",
                "--address",
                &addr,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("dbus-daemon is needed for the suspend test (package dbus)");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.starts_with("unix:"), "dbus-daemon said {line:?}");
        Self(child, line.trim().to_string())
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for(what: &str, limit: Duration, mut f: impl FnMut() -> bool) -> Duration {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < limit, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
    start.elapsed()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn simulated_suspend_flushes_within_a_second_and_releases_the_lock() {
    let root = Root::new();
    let bus = Bus::start(&root);
    let inhibits = Arc::new(AtomicUsize::new(0));
    let readers = Arc::new(Mutex::new(Vec::new()));
    let login = zbus::connection::Builder::address(bus.1.as_str())
        .unwrap()
        .name("org.freedesktop.login1")
        .unwrap()
        .serve_at(
            "/org/freedesktop/login1",
            FakeLogin {
                inhibits: inhibits.clone(),
                readers: readers.clone(),
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();

    let _d = Daemon::start(&root, &bus.1);
    let mut c = Client::hello(&root);
    wait_for("the delay lock", Duration::from_secs(5), || {
        inhibits.load(Ordering::SeqCst) == 1
    });
    // The fake hands out the lock before the daemon records that it holds it.
    wait_for("the inhibitor in status", Duration::from_secs(5), || {
        c.status()["system"]["inhibitor"] == json!(true)
    });
    let s = c.status();
    assert_eq!(s["system"]["bus"], json!("connected"));
    assert_eq!(s["system"]["inhibitor"], json!(true));
    assert_eq!(s["system"]["flushes"], json!(0));

    let iface = login
        .object_server()
        .interface::<_, FakeLogin>("/org/freedesktop/login1")
        .await
        .unwrap();
    let t0 = Instant::now();
    FakeLogin::prepare_for_sleep(iface.signal_emitter(), true)
        .await
        .unwrap();
    let took = tokio::task::block_in_place(|| {
        wait_for("the sleep flush", Duration::from_secs(1), || {
            c.status()["system"]["flushes"] == json!(1)
        });
        t0.elapsed()
    });
    assert!(took < Duration::from_secs(1), "flush took {took:?}");
    let s = c.status();
    assert_eq!(s["system"]["sleeping"], json!(true));
    assert_eq!(s["system"]["last_flush"]["reason"], json!("sleep"));
    assert_eq!(s["system"]["inhibitor"], json!(false));

    // The delay lock was released: the pipe's only write end (the daemon's) is closed.
    let mut reader = readers.lock().unwrap().remove(0);
    let eof = tokio::task::spawn_blocking(move || {
        let mut b = [0u8; 1];
        reader.read(&mut b).unwrap()
    });
    let n = tokio::time::timeout(Duration::from_secs(1), eof)
        .await
        .expect("lock still held")
        .unwrap();
    assert_eq!(n, 0);

    // Waking takes the lock again for the next sleep.
    FakeLogin::prepare_for_sleep(iface.signal_emitter(), false)
        .await
        .unwrap();
    tokio::task::block_in_place(|| {
        wait_for("the wake", Duration::from_secs(2), || {
            inhibits.load(Ordering::SeqCst) == 2 && c.status()["system"]["sleeping"] == json!(false)
        });
    });
    let s = c.status();
    assert!(s["system"]["last_wake_at"].is_i64());
    assert_eq!(s["system"]["inhibitor"], json!(true));
    eprintln!("sleep signal → flush recorded in {took:?}");
}

/// Polls `status` until `idle.why` mentions `needle` (the helper thread reports after the daemon is up).
fn idle_why(root: &Root, needle: &str) -> Value {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let s = Client::hello(root).status();
        let why = s["idle"]["why"].as_str().unwrap_or("");
        if why.contains(needle) {
            return s["idle"].clone();
        }
        assert!(
            Instant::now() < until,
            "idle.why never mentioned {needle:?}: {s}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn idle_without_wayland_display_is_reported_not_fatal() {
    let root = Root::new();
    let _d = Daemon::start(&root, NO_BUS);
    let idle = idle_why(&root, "WAYLAND_DISPLAY");
    assert_eq!(idle["available"], json!(false));
    assert_eq!(idle["idle"], Value::Null);
    assert_eq!(idle["threshold_s"], json!(300));
    // The rest of the daemon is unaffected.
    assert_eq!(Client::hello(&root).status()["ok"], json!(true));
}

#[test]
fn idle_with_a_stale_wayland_socket_names_the_path() {
    let root = Root::new();
    let mut cmd = command(&root, NO_BUS);
    cmd.env("WAYLAND_DISPLAY", "wayland-gone");
    let child = cmd.spawn().unwrap();
    let _d = Daemon(child);
    let until = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(root.socket()).is_err() {
        assert!(Instant::now() < until, "katnissd didn't come up");
        std::thread::sleep(Duration::from_millis(20));
    }
    let idle = idle_why(&root, "wayland-gone");
    assert_eq!(idle["available"], json!(false));
}

#[test]
fn idle_threshold_comes_from_the_config() {
    let root = Root::new();
    std::fs::create_dir_all(root.config().parent().unwrap()).unwrap();
    std::fs::write(root.config(), "[general]\nidle_after_secs = 90\n").unwrap();
    let _d = Daemon::start(&root, NO_BUS);
    assert_eq!(
        Client::hello(&root).status()["idle"]["threshold_s"],
        json!(90)
    );
}

// ---- collectors and projects inside the daemon

fn git_in(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn commit_file(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), name).unwrap();
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-q", "-m", name]);
}

/// Home with one repo (`~/Projects/app`, origin github.com/Me/App) holding one commit; GitHub off so
/// the test never touches the network.
fn home_with_repo(root: &Root) -> PathBuf {
    let repo = root.0.join("home/Projects/app");
    std::fs::create_dir_all(&repo).unwrap();
    git_in(&repo, &["init", "-q", "-b", "main"]);
    git_in(&repo, &["config", "user.email", "me@example.com"]);
    git_in(&repo, &["config", "user.name", "Me"]);
    git_in(
        &repo,
        &["remote", "add", "origin", "https://github.com/Me/App.git"],
    );
    commit_file(&repo, "first");
    std::fs::create_dir_all(root.config().parent().unwrap()).unwrap();
    std::fs::write(root.config(), "[sources]\ngithub = false\n").unwrap();
    repo
}

fn projects(root: &Root) -> Value {
    Client::hello(root).send(&json!({"id": 3, "op": "projects_list"}))["projects"].clone()
}

#[test]
fn collectors_run_inside_the_daemon_and_the_projects_ops_work() {
    let root = Root::new();
    let repo = home_with_repo(&root);
    let _d = Daemon::start(&root, NO_BUS);
    // The git collector runs at start: the repo, its project and the commit appear.
    wait_for(
        "the git collector's first run",
        Duration::from_secs(15),
        || {
            let s = Client::hello(&root).status();
            let git = s["collectors"]
                .as_array()
                .and_then(|a| a.iter().find(|c| c["name"] == "git"))
                .cloned()
                .unwrap_or(Value::Null);
            git["last_ok_at"].is_number()
                && projects(&root).as_array().is_some_and(|p| !p.is_empty())
        },
    );
    let list = projects(&root);
    assert_eq!(list[0]["key"], json!("github.com/me/app"));
    assert_eq!(list[0]["commits"], json!(1), "{list}");
    let s = Client::hello(&root).status();
    let names: Vec<&str> = s["collectors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "git",
            "claude",
            "opencode",
            "cursor",
            "codex",
            "screenshots",
            "github"
        ]
    );
    let github = s["collectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "github")
        .unwrap();
    assert_eq!(github["enabled"], json!(false));

    // Rename, then exclude by name: the flag is returned and persists.
    let mut c = Client::hello(&root);
    let r = c.send(&json!({"id": 4, "op": "projects_rename", "project": "app", "name": "The App"}));
    assert_eq!(r["project"]["name"], json!("The App"), "{r}");
    let r = c.send(&json!({"id": 5, "op": "projects_exclude", "project": "the app"}));
    assert_eq!(r["project"]["excluded"], json!(true), "{r}");
    let r = c.send(&json!({"id": 6, "op": "projects_exclude", "project": "nope"}));
    assert_eq!(code(&r), "not_found");
    let r = c.send(&json!({"id": 7, "op": "projects_rename", "project": "github.com/me/app"}));
    assert_eq!(code(&r), "bad_request");

    // An excluded project's new commits are never collected.
    commit_file(&repo, "second");
    std::thread::sleep(Duration::from_secs(4));
    let list = projects(&root);
    assert_eq!(
        (list[0]["excluded"].clone(), list[0]["commits"].clone()),
        (json!(true), json!(1)),
        "{list}"
    );
}

#[test]
fn the_runner_stops_cleanly_with_collectors_running_and_the_wal_is_truncated() {
    let root = Root::new();
    home_with_repo(&root);
    let d = Daemon::start(&root, NO_BUS);
    wait_for("a collector run", Duration::from_secs(15), || {
        Client::hello(&root).status()["collectors"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c["last_ok_at"].is_number()))
    });
    let out = d.term();
    assert!(out.status.success(), "{out:?}");
    let wal = root.db().with_extension("sqlite-wal");
    assert!(
        std::fs::metadata(&wal).map_or(0, |m| m.len()) == 0,
        "WAL not truncated"
    );
}

#[test]
fn a_backfill_makes_the_running_daemon_collect_older_history_once() {
    let root = Root::new();
    let repo = home_with_repo(&root);
    // A commit 40 days old: outside the first run's 7-day window.
    let old = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 40 * 86_400;
    std::fs::write(repo.join("old"), "old").unwrap();
    git_in(&repo, &["add", "."]);
    assert!(Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["commit", "-q", "-m", "old"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_DATE", format!("@{old} +0000"))
        .env("GIT_COMMITTER_DATE", format!("@{old} +0000"))
        .status()
        .unwrap()
        .success());
    let _d = Daemon::start(&root, NO_BUS);
    wait_for("the first collection", Duration::from_secs(15), || {
        projects(&root)
            .as_array()
            .is_some_and(|p| !p.is_empty() && p[0]["commits"] == json!(1))
    });
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(
        projects(&root)[0]["commits"],
        json!(1),
        "only the recent one"
    );

    let mut c = Client::hello(&root);
    let r = c.send(&json!({"id": 10, "op": "backfill_start", "days": 120}));
    assert_eq!(r["days"], json!(120), "{r}");
    assert!(r["sources"].as_array().unwrap().iter().any(|s| s == "git"));
    wait_for("the older commit", Duration::from_secs(20), || {
        projects(&root)[0]["commits"] == json!(2)
    });
    wait_for("the backfill to finish", Duration::from_secs(20), || {
        let r = Client::hello(&root).send(&json!({"id": 11, "op": "backfill_status"}));
        !r["pending"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["source"] == "git")
    });
    let r = c.send(&json!({"id": 12, "op": "backfill_start", "days": 5000}));
    assert_eq!(code(&r), "bad_request");
}

/// A `claude` that answers every call with a small valid Daybook (stream-json, like the real one).
const FAKE_CLAUDE: &str = r#"#!/bin/bash
cat > /dev/null
echo '{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":4102444800,"unifiedWindows":{"five_hour":{"utilization":0.1,"resetsAt":4102444800},"seven_day":{"utilization":0.1,"resetsAt":4102444900}}}}'
echo '{"type":"result","subtype":"success","is_error":false,"duration_ms":1,"total_cost_usd":0,"structured_output":{"summary":[{"text":"Fixed the fee.","refs":["S1"]}],"projects":[],"decisions":[],"open_loops":[],"standup":{"yesterday":"Fixed the fee.","today":"Ship it.","blockers":""}},"usage":{"input_tokens":1,"output_tokens":1}}'
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_laptop_closed_overnight_gets_yesterdays_daybook_within_90_seconds_of_waking() {
    let root = Root::new();
    std::fs::create_dir_all(root.0.join("bin")).unwrap();
    std::fs::write(root.0.join("bin/claude"), FAKE_CLAUDE).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            root.0.join("bin/claude"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    let vault = root.0.join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::create_dir_all(root.config().parent().unwrap()).unwrap();
    std::fs::write(
        root.config(),
        format!(
            "[general]\ntimezone = \"UTC\"\n\n[llm]\nenabled = true\n\n[vault]\npath = \"{}\"\n\n\
             [sources]\ngit = false\ngithub = false\nclaude_code_dirs = []\nopencode = false\ncursor = false\ncodex = false\n",
            vault.display()
        ),
    )
    .unwrap();

    let bus = Bus::start(&root);
    let inhibits = Arc::new(AtomicUsize::new(0));
    let login = zbus::connection::Builder::address(bus.1.as_str())
        .unwrap()
        .name("org.freedesktop.login1")
        .unwrap()
        .serve_at(
            "/org/freedesktop/login1",
            FakeLogin {
                inhibits: inhibits.clone(),
                readers: Arc::new(Mutex::new(Vec::new())),
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();
    let _d = Daemon::start(&root, &bus.1);
    let mut c = Client::hello(&root);
    wait_for("the delay lock", Duration::from_secs(5), || {
        inhibits.load(Ordering::SeqCst) == 1
    });
    let iface = login
        .object_server()
        .interface::<_, FakeLogin>("/org/freedesktop/login1")
        .await
        .unwrap();

    // The lid closes, and while the laptop sleeps yesterday's work is already in the database.
    FakeLogin::prepare_for_sleep(iface.signal_emitter(), true)
        .await
        .unwrap();
    tokio::task::block_in_place(|| {
        wait_for("sleeping", Duration::from_secs(2), || {
            c.status()["system"]["sleeping"] == json!(true)
        });
    });
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        - 30 * 3600;
    // Days start at 04:00 UTC in the default config.
    let day = (chrono_day(ts - 4 * 3600)).to_string();
    {
        let conn = rusqlite::Connection::open(root.db()).unwrap();
        conn.busy_timeout(Duration::from_secs(5)).unwrap();
        conn.execute("INSERT INTO projects(id, key, name, created_at) VALUES(1, 'github.com/o/plat', 'plat', 0)", []).unwrap();
        let summary =
            json!({"title": "Fix fee", "goal": "g", "outcome": "done", "what_changed": ["x"],
                             "decisions": [], "follow_ups": [], "files": [], "tickets": []})
            .to_string();
        conn.execute(
            "INSERT INTO sessions(id, tool, project_id, started_at, last_at, turns, settled, summary)
             VALUES('claude:y', 'claude', 1, ?1, ?1, 3, 1, ?2)",
            rusqlite::params![ts, summary],
        ).unwrap();
        conn.execute(
            "INSERT INTO events(ts, day, kind, source, source_ref, project_id, payload) VALUES(?1, ?2, 'session', 'claude', 'claude:y', 1, '{}')",
            rusqlite::params![ts, day],
        ).unwrap();
    }
    std::thread::sleep(Duration::from_secs(2));
    let book = vault.join(format!("Daybook/{}/{day}.md", &day[..4]));
    assert!(!book.exists(), "nothing runs while the laptop sleeps");

    // The lid opens.
    FakeLogin::prepare_for_sleep(iface.signal_emitter(), false)
        .await
        .unwrap();
    let took = tokio::task::block_in_place(|| {
        wait_for("yesterday's Daybook", Duration::from_secs(90), || {
            book.exists()
        })
    });
    let text = std::fs::read_to_string(&book).unwrap();
    assert!(
        text.contains("<!-- katniss:begin daybook -->") && text.contains("Fixed the fee."),
        "{text}"
    );
    let r = c.send(&json!({"id": 5, "op": "days_list"}));
    assert_eq!(r["days"][0]["day"], json!(day), "{r}");
    assert_eq!(r["days"][0]["state"], json!("closed"));
    assert!(r["days"][0]["standup"]
        .as_str()
        .unwrap()
        .contains("Ship it."));
    eprintln!("wake → Daybook written in {took:?}");
}

fn chrono_day(ts: i64) -> String {
    // Civil date from a Unix time (UTC), without pulling chrono into the test crate.
    let z = ts.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}
