//! `almanacd` as a process: the socket contract, start-up refusals, crash recovery, shutdown, and a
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
        self.0.join("run/almanac/almanacd.sock")
    }
    fn db(&self) -> PathBuf {
        self.0.join("data/almanac/almanac.sqlite")
    }
    fn config(&self) -> PathBuf {
        self.0.join("config/almanac/config.toml")
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn command(root: &Root, bus: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_almanacd"));
    c.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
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

const NO_BUS: &str = "unix:path=/nonexistent/almanac-test-bus";

struct Daemon(Child);

impl Daemon {
    fn start(root: &Root, bus: &str) -> Self {
        let child = command(root, bus).spawn().unwrap();
        let d = Self(child);
        let until = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(root.socket()).is_err() {
            assert!(Instant::now() < until, "almanacd didn't come up");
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
        "queue",
        "llm_today",
        "system",
        "collectors",
        "meeting",
    ] {
        assert!(s.get(key).is_some(), "status lacks {key}: {s}");
    }
    assert_eq!(s["db"]["schema_version"], json!(almanac_core::db::LATEST));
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
    let r = c.send(&json!({"id": 7, "op": "jobs_list"}));
    assert_eq!(r["jobs"], json!([]));

    // A line over 4 MiB closes the connection with too_large; other clients are unaffected.
    let mut big = Client::hello(&root);
    let huge = format!(
        "{{\"id\":8,\"op\":\"status\",\"pad\":\"{}\"}}",
        "x".repeat(4 * 1024 * 1024 + 10)
    );
    let r = big.line(&huge);
    assert_eq!(r, json!({"error": "too_large"}));
    let mut rest = String::new();
    assert_eq!(
        big.r.read_to_string(&mut rest).unwrap_or(0),
        0,
        "connection closed"
    );
    assert_eq!(c.status()["ok"], json!(true));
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
    assert!(String::from_utf8_lossy(&out.stderr).contains("another almanacd"));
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
    let job = &r["jobs"][0];
    assert_eq!(job["key"], json!("summarize-session:claude:x:3"));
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
        assert!(Instant::now() < until, "almanacd didn't come up");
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
