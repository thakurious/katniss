//! Real PROTOCOL daemon. Owns the Searcher; watches folders; speaks the socket.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use katniss_panel_core::{Embedder, FakeEmbedder, FileKind, IndexStore, Prompts, Rules, Searcher};
use katniss_panel_proto::ops::KNOWN_OPS;
use katniss_panel_proto::{
    CalcReply, Config, ErrorBody, ErrorCode, HomePin, HomeResult, Meaning, Op, PasteMode, Request,
    SearchMode, Status, MAX_LINE_BYTES, OLDEST_PROTOCOL, PROTOCOL_VERSION,
};
use serde_json::{json, Value};

use crate::actions;
use crate::apps::{self, icons::IconIndex, AppIndex, AppsEnv, Launches};
use crate::cache::QueryCache;
use crate::calc::Calculator;
use crate::clip::{
    self,
    store::Limits,
    watch::{CaptureEnv, Watcher},
};
use crate::config_file::{self, expand_tilde};
use crate::disk;
use crate::doctor;
use crate::encoder::QueryEncoder;
use crate::fs_kind::{self, RootKind};
use crate::helper::{self, Helper, HelperOpts};
use crate::hotkey;
use crate::lock::InstanceLock;
use crate::logind;
use crate::power;
use crate::present;
use crate::previews;
use crate::state::{self, StateDb};
use crate::watcher::{FolderWatch, CODE_LONGEST_WAIT, DEBOUNCE};

const QUEUE_CAP: usize = 256;
const DAEMON_VERSION: &str = env!("CARGO_PKG_VERSION");
/// v2: `apps` since L2, `clipboard` since L3; `calc` (D22) has been served since L2c.
/// How long after a wake from suspend the catch-up sync of the folders waits.
const WAKE_SYNC_DELAY: Duration = Duration::from_secs(30);
/// Code changes with no helper running wait until the code folders have been quiet this long
/// (bounded by `CODE_LONGEST_WAIT`) before a helper starts for them: upstream's
/// `codeQuietSeconds` default (`upstream/Sources/DigUpApp/AppSettings.swift`). With a helper
/// running, `config.code_quiet_seconds` (Settings → "Re-read code after") applies.
/// `KATNISS_PANEL_CODE_SETTLE` (seconds) overrides it for tests and the churn bench.
const CODE_SETTLE: Duration = Duration::from_secs(60);

/// With no helper running, code changes don't start one sooner than this after the last helper
/// ended: an isolated save every minute or two (a coding agent between test runs) shares one
/// helper and one model load per few minutes instead of one each (`CODE_LONGEST_WAIT` still
/// bounds the wait from the first change). `KATNISS_PANEL_CODE_CATCH_UP` overrides it.
const CODE_CATCH_UP: Duration = Duration::from_secs(300);

fn env_secs(name: &str, default: Duration) -> Duration {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(Duration::from_secs_f64)
        .unwrap_or(default)
}

fn code_settle() -> Duration {
    env_secs("KATNISS_PANEL_CODE_SETTLE", CODE_SETTLE)
}

fn code_catch_up() -> Duration {
    env_secs("KATNISS_PANEL_CODE_CATCH_UP", CODE_CATCH_UP)
}

/// A code pass shows in `status.code` (the panel's "Indexing code N%") once it has had files to
/// embed this long: a saved file embedded at once never flashes the badge.
const CODE_BADGE_AFTER: Duration = Duration::from_secs(2);

/// The helper's running code pass (`code_pass` / `file` `pass_done`/`pass_total` events).
#[derive(Clone)]
struct CodePass {
    since: Instant,
    done: u64,
    total: u64,
    current: Option<String>,
}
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
];
const SEARCHER_REFRESH: Duration = Duration::from_secs(2);

pub struct EngineOpts {
    pub socket: Option<PathBuf>,
    pub index: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub fake: bool,
    /// Where `state.sqlite` lives. Default `$XDG_DATA_HOME/panel`.
    pub state_dir: Option<PathBuf>,
}

struct Engine {
    config_path: PathBuf,
    index_dir: PathBuf,
    socket: PathBuf,
    fake: bool,
    config: Mutex<Config>,
    status: Mutex<Status>,
    searcher: Mutex<Searcher>,
    /// Separate `code.sqlite` searcher. CLI `cmd_search` already opens
    /// `IndexStore::CODE_FILE` for `code:` queries; the daemon must too.
    /// `upstream/Sources/DigUpKit/Searcher.swift` `isCode`.
    code_searcher: Mutex<Option<Searcher>>,
    last_reload: Mutex<Instant>,
    paused: AtomicBool,
    /// Counts pauses, so a timed pause lifts only if no other pause came after it.
    pause_gen: std::sync::atomic::AtomicU64,
    sync_wanted: AtomicBool,
    helper: Mutex<Option<Arc<Helper>>>,
    /// Which spawn `helper` is (0: none). Events carry the id of the helper that sent them: the
    /// one that ended says "exit" and then, from its reader thread, "exited", and an id tells an
    /// old helper's "exited" from the current one's.
    helper_id: AtomicU64,
    helper_starting: AtomicBool,
    code_pass: Mutex<Option<CodePass>>,
    /// When the last helper ended (`CODE_CATCH_UP`).
    helper_ended: Mutex<Option<Instant>>,
    subscribers: Mutex<Vec<Arc<Outbox>>>,
    query_cache: QueryCache,
    preview_cache: Mutex<PreviewCache>,
    newest_typed: Mutex<Option<String>>,
    last_use: Mutex<Instant>,
    watch: Mutex<Option<FolderWatch>>,
    code_watch: Mutex<Option<FolderWatch>>,
    config_watch: Mutex<Option<FolderWatch>>,
    encoder: Mutex<Option<QueryEncoder>>,
    overflow: Arc<AtomicBool>,
    sleeping: Arc<AtomicBool>,
    was_sleeping: AtomicBool,
    was_on_battery: AtomicBool,
    calc: Calculator,
    state_dir: PathBuf,
    /// Opened on first use, so a daemon that never launches or copies never creates the file.
    state: Mutex<Option<StateDb>>,
    apps_env: AppsEnv,
    apps: RwLock<AppIndex>,
    /// `state.sqlite` launches, loaded on the first `apps_query`.
    app_launches: Mutex<Option<std::collections::HashMap<String, Launches>>>,
    /// `state.sqlite` `learned` (apps and commands), loaded on the first `apps_query`.
    learned: Mutex<Option<std::collections::HashMap<String, crate::learn::Learned>>>,
    apps_watch: Mutex<Option<apps::AppsWatch>>,
    clip_watch: Arc<Watcher>,
    clip_subscribers: Arc<Mutex<Vec<Arc<Outbox>>>>,
    clip_events: clip::Events,
    /// Captures are ignored until then: the daemon's own `wl-copy` from a `clip_paste`.
    clip_suppress: Mutex<Option<Instant>>,
    /// Some entry may be waiting to expire (a one-time code, D38); the ticker checks while true.
    clip_expiring: AtomicBool,
    /// Entries D38's one-time sweep found, waiting for the Island's Remove / Keep.
    clip_sensitive_found: Mutex<Vec<i64>>,
    /// Phase 9 (island, processes, system commands, timers, snippets). Set right after the
    /// engine is built, since its host holds a weak reference back.
    desk: std::sync::OnceLock<Arc<crate::desk::Desk>>,
    /// Phase 12: what connected extensions registered, and the routing between them and panels.
    ext: crate::ext::Registry,
    managed: Arc<crate::ext_managed::Supervisor>,
}

/// The desk's view of the real daemon.
struct EngineHost(std::sync::Weak<Engine>);

impl crate::desk::Host for EngineHost {
    fn with_state(
        &self,
        f: &mut dyn FnMut(&StateDb) -> Result<Value, katniss_panel_core::DbError>,
    ) -> Result<Value, String> {
        let engine = self.0.upgrade().ok_or("daemon is stopping")?;
        engine.with_state(f)
    }

    fn paste_text(&self, text: &str, copy_only: bool) -> Result<(), String> {
        // Our own `wl-copy` is not a copy the user made (as for `clip_paste`).
        if let Some(engine) = self.0.upgrade() {
            *engine.clip_suppress.lock().expect("clip suppress") =
                Some(Instant::now() + Duration::from_secs(1));
        }
        actions::copy_text(text).map_err(|e| e.to_string())?;
        if !copy_only {
            actions::paste_keystroke();
        }
        Ok(())
    }

    fn spawn(&self, argv: &[String]) -> Result<(), String> {
        apps::spawn(argv).map_err(|e| e.to_string())
    }

    fn capture(&self, argv: &[String], timeout: Duration) -> Result<String, String> {
        crate::desk::capture_command(argv, timeout)
    }

    fn home(&self) -> PathBuf {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    fn script_dirs(&self) -> Vec<PathBuf> {
        crate::desk::system::script_dirs(&self.home())
    }

    /// `Menu.qml` `defaultMenuPath` / `userMenuPath` (the user's is under `$HOME/.config` there,
    /// not `$XDG_CONFIG_HOME`).
    fn menu_files(&self) -> Vec<PathBuf> {
        let omarchy = std::env::var_os("OMARCHY_PATH")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/usr/share/omarchy"));
        vec![
            omarchy.join("default/omarchy/omarchy-menu.jsonc"),
            self.home()
                .join(".config/omarchy/extensions/omarchy-menu.jsonc"),
        ]
    }

    fn uwsm(&self) -> bool {
        apps::uwsm_available()
    }

    fn island_button(&self, activity_id: &str, action: &str) -> bool {
        match self.0.upgrade() {
            Some(engine) if activity_id == SENSITIVE_ACTIVITY => {
                engine.clip_sensitive_answer(action)
            }
            _ => false,
        }
    }

    fn keylock_state(&self) -> Option<Value> {
        let path = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("katniss-panel/keyboard-lock.json");
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }

    fn proc_source(&self) -> Box<dyn crate::desk::procs::Source> {
        Box::new(crate::desk::procs::ProcFs::new(
            crate::desk::procs::proc_root(),
        ))
    }

    fn clipboard_text(&self) -> String {
        crate::desk::capture_command(
            &[
                "wl-paste".into(),
                "--no-newline".into(),
                "--type".into(),
                "text".into(),
            ],
            Duration::from_secs(1),
        )
        .unwrap_or_default()
    }

    fn panel_exe(&self) -> String {
        crate::helper::locate_panel().display().to_string()
    }

    fn timer_sound(&self) -> bool {
        self.0
            .upgrade()
            .and_then(|e| e.config.lock().ok().map(|c| c.timer_sound))
            .unwrap_or(true)
    }

    fn state_exists(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|e| e.state_dir.join("state.sqlite").exists())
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
    /// Bumped by each `preview`; a queued render that is no longer the newest is skipped.
    preview_epoch: Arc<AtomicU64>,
    last_status: Mutex<Option<Instant>>,
    /// `SO_PEERCRED` pid: `clip_ingest` is only taken from our own capture child.
    peer_pid: u32,
    /// This connection as the desk sees it (subscriptions to `island`, `proc`, `timers`).
    sink: crate::desk::Sink,
}

pub fn run(opts: EngineOpts) -> io::Result<()> {
    // First thing, while the process is still single-threaded: `take_systemd_listener` edits the
    // environment, and everything spawned later (apps, helpers) inherits it.
    let activated = take_systemd_listener();
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let dir = runtime.join("katniss-panel");
    let lock_path = dir.join("katniss-paneld.lock");
    let Some(_lock) = InstanceLock::acquire(&lock_path)? else {
        eprintln!("katniss-paneld already running");
        return Ok(());
    };
    let config_path = opts.config.unwrap_or_else(config_file::default_config_path);
    let cfg = config_file::load_or_create(&config_path)?;
    let index_dir = opts.index.unwrap_or_else(|| expand_tilde(&cfg.index_dir));
    fs::create_dir_all(&index_dir)?;
    let store = IndexStore::open(&index_dir).map_err(io_err)?;
    let searcher = Searcher::new(store, true).map_err(io_err)?;
    let socket = opts
        .socket
        .unwrap_or_else(|| dir.join("katniss-paneld.sock"));
    let listener = bind_listener(&socket, activated)?;

    let status = Status {
        vectors_loaded: searcher.vectors_loaded,
        worker: if opts.fake { "ready" } else { "down" }.into(),
        ..Default::default()
    };
    // ~10 ms; icons follow on a thread (`start_apps`).
    let apps_env = AppsEnv::from_env();
    let clip_watch = Watcher::new(&socket, clip_env(&cfg));
    let clip_subscribers: Arc<Mutex<Vec<Arc<Outbox>>>> = Arc::new(Mutex::new(Vec::new()));
    let event_subs = Arc::clone(&clip_subscribers);
    let clip_events = clip::Events::new(move |event| {
        let line = event.to_string();
        let mut subs = event_subs.lock().expect("clip subscribers");
        subs.retain(|out| !out.dead.load(Ordering::Relaxed));
        for out in subs.iter() {
            out.push_line(line.clone());
        }
    });
    let engine = Arc::new(Engine {
        config_path: config_path.clone(),
        index_dir: index_dir.clone(),
        socket: socket.clone(),
        fake: opts.fake,
        config: Mutex::new(cfg.clone()),
        status: Mutex::new(status),
        searcher: Mutex::new(searcher),
        code_searcher: Mutex::new(open_code_searcher(&index_dir)),
        last_reload: Mutex::new(Instant::now()),
        paused: AtomicBool::new(false),
        pause_gen: std::sync::atomic::AtomicU64::new(0),
        sync_wanted: AtomicBool::new(false),
        helper: Mutex::new(None),
        helper_id: AtomicU64::new(0),
        helper_starting: AtomicBool::new(false),
        code_pass: Mutex::new(None),
        helper_ended: Mutex::new(None),
        subscribers: Mutex::new(Vec::new()),
        query_cache: QueryCache::default(),
        preview_cache: Mutex::new(PreviewCache::default()),
        newest_typed: Mutex::new(None),
        last_use: Mutex::new(Instant::now()),
        watch: Mutex::new(None),
        code_watch: Mutex::new(None),
        config_watch: Mutex::new(None),
        encoder: Mutex::new(None),
        overflow: Arc::new(AtomicBool::new(false)),
        sleeping: Arc::new(AtomicBool::new(false)),
        was_sleeping: AtomicBool::new(false),
        was_on_battery: AtomicBool::new(power::on_battery()),
        apps: RwLock::new(AppIndex::scan(&apps_env).0),
        apps_env,
        app_launches: Mutex::new(None),
        learned: Mutex::new(None),
        apps_watch: Mutex::new(None),
        calc: Calculator::default(),
        state_dir: opts.state_dir.unwrap_or_else(state::default_state_dir),
        state: Mutex::new(None),
        clip_watch,
        clip_subscribers,
        clip_events,
        clip_suppress: Mutex::new(None),
        clip_expiring: AtomicBool::new(true),
        clip_sensitive_found: Mutex::new(Vec::new()),
        desk: std::sync::OnceLock::new(),
        ext: crate::ext::Registry::new(),
        managed: Arc::new(crate::ext_managed::Supervisor::new(
            socket.clone(),
            &crate::ext_managed::BACKOFF,
        )),
    });
    engine
        .ext
        .set_disabled(engine.config.lock().expect("config").disabled_extensions());
    start_managed_extensions(&engine);
    let _ = engine.desk.set(crate::desk::Desk::new(Arc::new(EngineHost(
        Arc::downgrade(&engine),
    ))));

    start_apps(&engine);
    engine.clip_watch.start();
    start_clip_gc(&engine);
    logind::bind_signals(&engine.overflow, &engine.sleeping);
    let sleep_eng = Arc::clone(&engine);
    logind::start(move |going| {
        sleep_eng.sleeping.store(going, Ordering::SeqCst);
        watchdog_for_sleep(going);
    });
    start_config_watch(&engine);
    if cfg.onboarded {
        start_watch(&engine);
        engine.request_sync();
    }
    spawn_idle_reaper(Arc::clone(&engine));
    spawn_watchdog(Arc::clone(&engine));

    sd_notify("READY=1");
    eprintln!("katniss-paneld listening on {}", socket.display());
    for incoming in listener.incoming() {
        let stream = incoming?;
        let peer_pid = match reject_foreign_uid(&stream) {
            Ok(pid) => pid,
            Err(err) => {
                eprintln!("katniss-paneld drop peer: {err}");
                continue;
            }
        };
        let engine = Arc::clone(&engine);
        thread::spawn(move || {
            if let Err(err) = handle_conn(stream, engine, peer_pid) {
                if err.kind() != io::ErrorKind::BrokenPipe {
                    eprintln!("katniss-paneld connection: {err}");
                }
            }
        });
    }
    Ok(())
}

fn io_err(err: impl std::fmt::Display) -> io::Error {
    io::Error::other(err.to_string())
}

/// Returns the peer's pid.
fn reject_foreign_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut libc::c_void,
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    let me = unsafe { libc::getuid() };
    if cred.uid != me {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "peer uid mismatch",
        ));
    }
    Ok(cred.pid.max(0) as u32)
}

/// The socket systemd activated us with (`activated`), or bind
/// `$XDG_RUNTIME_DIR/panel/katniss-paneld.sock`.
fn bind_listener(socket: &Path, activated: Option<UnixListener>) -> io::Result<UnixListener> {
    if let Some(listener) = activated {
        return Ok(listener);
    }
    if let Some(parent) = socket.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent)?;
            let mut perms = fs::metadata(parent)?.permissions();
            perms.set_mode(0o700);
            fs::set_permissions(parent, perms)?;
        }
    }
    let _ = fs::remove_file(socket);
    let listener = UnixListener::bind(socket)?;
    let mut sock_perms = fs::metadata(socket)?.permissions();
    sock_perms.set_mode(0o600);
    fs::set_permissions(socket, sock_perms)?;
    Ok(listener)
}

/// `sd_listen_fds(1)`'s environment variables.
const LISTEN_VARS: [&str; 4] = [
    "LISTEN_FDS",
    "LISTEN_PID",
    "LISTEN_PIDFDID",
    "LISTEN_FDNAMES",
];

/// Claims the socket systemd passed as fd 3. The variables are always removed, claimed or not:
/// they describe *this* process's descriptors, and a child that inherits them (an app started
/// through `gtk-launch`, `wl-paste`, the helper) believes it was socket-activated too. T3 Code's
/// `cloudflared` did exactly that and died on "error inheriting socket fd 3". The fd gets
/// `FD_CLOEXEC` for the same reason: no child should hold the listening socket open.
fn take_systemd_listener() -> Option<UnixListener> {
    let ours = listen_fds_are_ours(
        std::env::var("LISTEN_FDS").ok().as_deref(),
        std::env::var("LISTEN_PID").ok().as_deref(),
        std::process::id(),
    );
    for var in LISTEN_VARS {
        std::env::remove_var(var);
    }
    if !ours {
        return None;
    }
    // SD_LISTEN_FDS_START == 3
    let fd = 3i32;
    // SAFETY: systemd handed us `fd` for this process (`LISTEN_PID` matched); fcntl on it is
    // harmless, and nothing else owns it.
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        Some(UnixListener::from_raw_fd(fd))
    }
}

/// Whether `LISTEN_FDS` / `LISTEN_PID` say systemd passed descriptors to process `me`. A missing
/// `LISTEN_PID` is accepted (hand-rolled launchers); a present one must match.
fn listen_fds_are_ours(fds: Option<&str>, pid: Option<&str>, me: u32) -> bool {
    let Some(fds) = fds.and_then(|v| v.parse::<u32>().ok()) else {
        return false;
    };
    if fds == 0 {
        return false;
    }
    pid.is_none_or(|p| p.parse::<u32>().is_ok_and(|p| p == me))
}

fn sd_notify(msg: &str) {
    // systemd's notify socket is SOCK_DGRAM (often `@abstract` or a path).
    // A stream connect silently fails, so Type=notify never sees READY and
    // kills katniss-paneld after TimeoutStartSec.
    let Ok(raw) = std::env::var("NOTIFY_SOCKET") else {
        return;
    };
    if raw.is_empty() {
        return;
    }
    let Ok(sock) = UnixDatagram::unbound() else {
        return;
    };
    let _ = sock.set_nonblocking(true);
    if let Some(name) = raw.strip_prefix('@') {
        let mut addr = libc::sockaddr_un {
            sun_family: libc::AF_UNIX as libc::sa_family_t,
            sun_path: [0; 108],
        };
        let bytes = name.as_bytes();
        if bytes.len() + 1 >= addr.sun_path.len() {
            return;
        }
        for (i, b) in bytes.iter().enumerate() {
            addr.sun_path[i + 1] = *b as libc::c_char;
        }
        let len = std::mem::offset_of!(libc::sockaddr_un, sun_path) + 1 + bytes.len();
        unsafe {
            libc::sendto(
                sock.as_raw_fd(),
                msg.as_ptr().cast(),
                msg.len(),
                0,
                std::ptr::from_ref(&addr).cast(),
                len as libc::socklen_t,
            );
        }
        return;
    }
    let _ = sock.send_to(msg.as_bytes(), Path::new(&raw));
}

fn handle_conn(stream: UnixStream, engine: Arc<Engine>, peer_pid: u32) -> io::Result<()> {
    let writer = stream.try_clone()?;
    let out = Arc::new(Outbox::new());
    let out_w = Arc::clone(&out);
    let write_thread = thread::spawn(move || writer_loop(writer, out_w));
    let mut conn = Conn {
        helloed: false,
        out: Arc::clone(&out),
        inflight: Arc::new(Mutex::new(None)),
        epoch: Arc::new(AtomicU64::new(0)),
        preview_epoch: Arc::new(AtomicU64::new(0)),
        last_status: Mutex::new(None),
        peer_pid,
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
            Line::Ok(buf) => dispatch_line(&buf, &mut conn, &engine)?,
        }
    }
    out.close();
    engine.desk().forget(&conn.sink);
    engine.ext.disconnect(&conn.sink);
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

fn dispatch_line(buf: &[u8], conn: &mut Conn, engine: &Arc<Engine>) -> io::Result<()> {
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
    handle_op(req, conn, engine);
    Ok(())
}

fn handle_op(req: Request, conn: &mut Conn, engine: &Arc<Engine>) {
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
            if !(OLDEST_PROTOCOL..=PROTOCOL_VERSION).contains(&protocol) {
                reply_error(
                    conn,
                    Some(id),
                    ErrorCode::BadRequest,
                    "Katniss was updated, restart it",
                );
                return;
            }
            conn.helloed = true;
            let cfg = engine.config.lock().expect("config");
            let state = if !cfg.onboarded {
                "onboarding"
            } else if katniss_panel_core::ModelFiles::complete() || engine.fake {
                "ready"
            } else {
                "model_missing"
            };
            reply_ok(
                conn,
                id,
                json!({
                    // The version the client speaks: a v2 panel keeps working (v3 is additive).
                    "protocol": protocol,
                    "daemon": DAEMON_VERSION,
                    "capabilities": CAPABILITIES
                        .iter()
                        .chain(engine.desk().capabilities())
                        .collect::<Vec<_>>(),
                    "state": state,
                }),
            );
        }
        Op::PanelOpened => {
            engine.touch();
            // Reply at once: the reload takes the searcher lock (60–80 ms with vectors), and the
            // panel's first `typing`/`search` lines are queued right behind this one.
            reply_ok(conn, id, json!({}));
            prewarm(engine);
        }
        Op::Pause { reason, for_secs } => {
            let reason = reason.unwrap_or_else(|| "user".into());
            {
                let status = engine.status.lock().expect("status");
                // A pause the person made (or the disk being full) is never replaced by a passing one.
                if engine.paused.load(Ordering::SeqCst)
                    && status.paused_reason.as_deref() != Some(reason.as_str())
                {
                    drop(status);
                    reply_ok(conn, id, json!({"paused": true, "reason": "kept"}));
                    return;
                }
            }
            let gen = engine.pause_gen.fetch_add(1, Ordering::SeqCst) + 1;
            engine.paused.store(true, Ordering::SeqCst);
            if let Some(helper) = engine.helper.lock().expect("helper").as_ref() {
                helper.stop();
            }
            {
                let mut status = engine.status.lock().expect("status");
                status.paused_reason = Some(reason.clone());
                status.phase = "paused".into();
            }
            engine.broadcast_status();
            if let Some(secs) = for_secs.filter(|s| *s > 0) {
                let eng = Arc::clone(engine);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(secs.min(600)));
                    let mine = eng.pause_gen.load(Ordering::SeqCst) == gen
                        && eng.status.lock().expect("status").paused_reason.as_deref()
                            == Some(reason.as_str());
                    if mine {
                        eng.resume_indexing();
                    }
                });
            }
            reply_ok(conn, id, json!({"paused": true}));
        }
        Op::Resume { reason } => {
            if let Some(r) = reason {
                if engine
                    .status
                    .lock()
                    .expect("status")
                    .paused_reason
                    .as_deref()
                    != Some(r.as_str())
                {
                    reply_ok(conn, id, json!({"resumed": false}));
                    return;
                }
            }
            engine.resume_indexing();
            reply_ok(conn, id, json!({"resumed": true}));
        }
        Op::Typing { text, code } => {
            reply_ok(conn, id, json!({}));
            engine.embed_ahead(text, code);
        }
        Op::Search {
            text,
            mode,
            code,
            kinds,
            limit,
            prefix_last,
            gen,
        } => start_search(
            id,
            gen,
            text,
            mode,
            code,
            kinds,
            limit,
            prefix_last,
            conn,
            engine,
        ),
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
        Op::Status => {
            let snap = engine.status.lock().expect("status").clone();
            reply_ok(conn, id, serde_json::to_value(snap).unwrap_or(json!({})));
        }
        Op::Subscribe { topics } => {
            reply_ok(conn, id, json!({}));
            if topics.iter().any(|t| t == "clipboard") {
                engine
                    .clip_subscribers
                    .lock()
                    .expect("clip subscribers")
                    .push(Arc::clone(&conn.out));
            }
            if topics.iter().any(|t| t == "island") {
                engine.desk().island.subscribe(conn.sink.clone());
            }
            if topics.iter().any(|t| t == "voice_level") {
                engine.desk().island.subscribe_levels(conn.sink.clone());
            }
            if topics.iter().any(|t| t == "status") {
                engine
                    .subscribers
                    .lock()
                    .expect("subscribers")
                    .push(Arc::clone(&conn.out));
                emit_status(conn, engine, true);
            }
        }
        Op::ConfigGet => {
            let cfg = engine.config.lock().expect("config").clone();
            reply_ok(conn, id, serde_json::to_value(cfg).unwrap_or(json!({})));
        }
        Op::ConfigSet { patch } => {
            let applied = {
                let mut cfg = engine.config.lock().expect("config");
                match config_file::apply_patch(&cfg, &patch) {
                    Ok(next) => {
                        if let Err(err) = config_file::save(&engine.config_path, &next) {
                            engine.status.lock().expect("status").last_error =
                                Some(format!("config write: {err}"));
                            reply_error(conn, Some(id), ErrorCode::Io, err.to_string());
                            return;
                        }
                        let prev = cfg.clone();
                        *cfg = next.clone();
                        Some((prev, next))
                    }
                    Err(err) => {
                        engine.status.lock().expect("status").last_error =
                            Some(format!("invalid config: {err}"));
                        reply_error(conn, Some(id), ErrorCode::BadRequest, err);
                        return;
                    }
                }
            };
            if let Some((prev, next)) = applied {
                reply_ok(conn, id, serde_json::to_value(&next).unwrap_or(json!({})));
                engine.clip_watch.set_env(clip_env(&next));
                engine.ext.set_disabled(next.disabled_extensions());
                // What the helper reads changed: restart it and sync, so a new skip drops its
                // files and a removed one brings them back.
                let folders_changed = next.roots != prev.roots
                    || next.code_roots != prev.code_roots
                    || next.excluded_folders != prev.excluded_folders
                    || next.excluded_types != prev.excluded_types
                    || next.code_excluded != prev.code_excluded
                    || next.index_speed != prev.index_speed
                    || next.onboarded != prev.onboarded;
                if next.onboarded && folders_changed {
                    if let Some(helper) = engine.helper.lock().expect("helper").clone() {
                        helper.stop();
                    }
                    start_watch(engine);
                    engine.request_sync();
                }
            }
        }
        Op::Sync { code } => {
            if code {
                engine.request_code_sync();
            } else {
                engine.request_sync();
            }
            reply_ok(conn, id, json!({}));
        }
        Op::Doctor => {
            let mut report = doctor::run(Some(&engine.index_dir), Some(&engine.socket));
            report.checks.push(engine.clip_doctor());
            report.checks.push(engine.ext_doctor());
            report.ok = report.checks.iter().all(|c| c.status != "FAIL");
            reply_ok(conn, id, doctor::json_report(&report));
        }
        Op::CopyPath { path } => {
            let dest = PathBuf::from(path.display());
            thread::spawn(move || actions::copy(&dest));
            reply_ok(conn, id, json!({"text": path.display()}));
        }
        // Renders (vips, pdftoppm, ffmpeg: 80–500 ms) run off the connection thread, so a
        // keystroke's `search` never waits behind the previews of the rows it is arrowing over.
        Op::Thumbnail {
            segment_id,
            path,
            size,
            code,
        } => {
            let file = path.as_ref().map(|p| PathBuf::from(p.display()));
            let prefer_code = prefer_code_store(engine, code);
            let (out, eng) = (Arc::clone(&conn.out), Arc::clone(engine));
            render_pool().run(move || {
                let body = thumbnail_body(&eng, segment_id, file.as_deref(), size, prefer_code);
                reply_preview_line(&out, id, body);
            });
        }
        Op::Preview {
            segment_id,
            width,
            code,
        } => {
            let query = engine
                .newest_typed
                .lock()
                .expect("typed")
                .clone()
                .and_then(|k| k.split('\u{0}').next_back().map(str::to_string));
            let prefer_code = prefer_code_store(engine, code);
            // Only the newest preview of a connection is worth rendering: arrowing down a list
            // asks for one per row.
            let ticket = conn.preview_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            let epoch = Arc::clone(&conn.preview_epoch);
            let (out, eng) = (Arc::clone(&conn.out), Arc::clone(engine));
            render_pool().run(move || {
                if epoch.load(Ordering::SeqCst) != ticket {
                    reply_error_line(&out, id, ErrorCode::Superseded, "superseded");
                    return;
                }
                let body = cached_preview(&eng, segment_id, width, query.as_deref(), prefer_code);
                reply_preview_line(&out, id, body);
            });
        }
        Op::TextOfSegment { segment_id, code } => {
            let prefer_code = prefer_code_store(engine, code);
            let (out, eng) = (Arc::clone(&conn.out), Arc::clone(engine));
            render_pool().run(move || {
                reply_preview_line(&out, id, text_of_body(&eng, segment_id, prefer_code));
            });
        }
        Op::Open {
            segment_id,
            path,
            code,
            loc,
        } => {
            let prefer_code = prefer_code_store(engine, code);
            let meta = segment_id.and_then(|sid| segment_meta_any(engine, sid, prefer_code));
            let dest = meta
                .as_ref()
                .map(|m| m.path.clone())
                .or_else(|| path.as_ref().map(|p| PathBuf::from(p.display())));
            let mut kind = meta.as_ref().map(|m| m.file_kind).unwrap_or(FileKind::Doc);
            if prefer_code {
                kind = FileKind::Code;
            }
            let loc = loc.or_else(|| meta.as_ref().and_then(|m| m.loc));
            let editor = engine.config.lock().expect("config").code_editor.clone();
            if let Some(dest) = dest {
                thread::spawn(move || actions::open(&dest, kind, loc, &editor));
            }
            reply_ok(conn, id, json!({}));
        }
        Op::Reveal { path } => {
            let dest = PathBuf::from(path.display());
            thread::spawn(move || actions::reveal(&dest));
            reply_ok(conn, id, json!({}));
        }
        Op::QuickLook { .. } => reply_ok(conn, id, json!({})),
        Op::Estimate { paths, code } => {
            let out = Arc::clone(&conn.out);
            thread::spawn(move || {
                let rows: Vec<Value> = paths
                    .iter()
                    .map(|p| estimate_path(PathBuf::from(p.display()), code))
                    .collect();
                out.push_line(json!({"event": "estimate", "per_path": rows.clone()}).to_string());
                let mut body = json!({"per_path": rows});
                if let Value::Object(map) = &mut body {
                    map.insert("id".into(), json!(id));
                    map.insert("ok".into(), json!(true));
                }
                out.push_line(body.to_string());
            });
        }
        Op::ModelStatus => reply_ok(conn, id, model_status_json()),
        Op::ModelDownload { .. } => reply_ok(conn, id, model_status_json()),
        Op::SetHotkey { chord } => match hotkey::write_chord(&chord) {
            Ok(conflict) => {
                engine.config.lock().expect("config").hotkey = chord.clone();
                let _ =
                    config_file::save(&engine.config_path, &engine.config.lock().expect("config"));
                reply_ok(conn, id, json!({"conflict": conflict}));
            }
            Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err.to_string()),
        },
        Op::AppsQuery {
            text,
            limit,
            gen,
            commands,
        } => {
            let started = Instant::now();
            let launches = engine.app_launches();
            let learned = engine.learned();
            let now = unix_now();
            let rows = engine.apps.read().expect("apps").query(
                &text,
                limit.min(200) as usize,
                &launches,
                &learned,
                now,
            );
            reply_ok(
                conn,
                id,
                json!(katniss_panel_proto::AppsResult {
                    gen,
                    rows,
                    took_us: Some(started.elapsed().as_micros() as u64),
                    commands: crate::learn::command_signals(&commands, &learned, &text, now),
                }),
            );
        }
        Op::HomeGet => {
            let ids = match engine.with_state(|s| s.home_pins()) {
                Ok(ids) => ids,
                Err(err) => {
                    reply_error(conn, Some(id), ErrorCode::Io, err.to_string());
                    return;
                }
            };
            let launches = engine.app_launches();
            let apps = engine.apps.read().expect("apps");
            let pins = ids
                .into_iter()
                .filter_map(|item_id| match item_id.strip_prefix("app:") {
                    // An uninstalled app drops out of the reply and comes back if reinstalled.
                    Some(app) => apps.row_for(app, &launches).map(|row| HomePin {
                        item_id: item_id.clone(),
                        app: Some(row),
                    }),
                    None => Some(HomePin { item_id, app: None }),
                })
                .collect();
            reply_ok(conn, id, json!(HomeResult { pins }));
        }
        Op::HomePin {
            item_id,
            pinned,
            position,
        } => {
            if !(item_id.starts_with("app:") || item_id.starts_with("cmd:")) {
                reply_error(
                    conn,
                    Some(id),
                    ErrorCode::BadRequest,
                    "item_id is app:<id> or cmd:<id>",
                );
                return;
            }
            match engine.with_state(|s| s.set_home_pin(&item_id, pinned, position, unix_now())) {
                Ok(()) => reply_ok(conn, id, json!({})),
                Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err.to_string()),
            }
        }
        Op::CommandRun { command_id, query } => {
            engine.learn(&format!("cmd:{command_id}"), query.as_deref().unwrap_or(""));
            reply_ok(conn, id, json!({}));
        }
        Op::AppLaunch {
            app_id,
            action,
            query,
        } => {
            let argv = {
                let apps = engine.apps.read().expect("apps");
                let Some(entry) = apps.get(&app_id) else {
                    reply_error(
                        conn,
                        Some(id),
                        ErrorCode::NotFound,
                        format!("no app {app_id}"),
                    );
                    return;
                };
                apps::launch_argv(entry, action.as_deref(), apps::uwsm_available())
            };
            let argv = match argv {
                Ok(argv) => argv,
                Err(err) => {
                    reply_error(conn, Some(id), ErrorCode::NotFound, err);
                    return;
                }
            };
            if let Err(err) = apps::spawn(&argv) {
                reply_error(conn, Some(id), ErrorCode::Io, err.to_string());
                return;
            }
            engine.learn(&format!("app:{app_id}"), query.as_deref().unwrap_or(""));
            match engine.with_state(|s| s.record_launch(&app_id, unix_now())) {
                Ok(row) => {
                    if let Some(cache) = engine.app_launches.lock().expect("launches").as_mut() {
                        cache.insert(app_id, row);
                    }
                }
                Err(err) => eprintln!("katniss-paneld: launch history: {err}"),
            }
            reply_ok(conn, id, json!({}));
        }
        Op::AppHide { app_id, hidden } => {
            if let Err(err) = apps::write_hide(&engine.apps_env.panel_hides, &app_id, hidden) {
                reply_error(conn, Some(id), ErrorCode::Io, err.to_string());
                return;
            }
            // Rescan now so the next query reflects it; the watcher's rescan follows.
            rescan_apps(engine);
            reply_ok(conn, id, json!({}));
        }
        Op::Calc { text, force, gen } => {
            let out = engine.calc.eval(&text, force);
            reply_ok(
                conn,
                id,
                json!(CalcReply {
                    gen,
                    result: out.result,
                    error: out.error,
                    took_us: Some(out.took_us),
                }),
            );
        }
        Op::CalcHistory { limit } => match engine.with_state(|s| s.calc_history(limit)) {
            Ok(rows) => reply_ok(conn, id, json!({ "rows": rows })),
            Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err),
        },
        Op::CalcCopy { text, expr, mode } => {
            // The UI has already hidden the panel (D21), so the keystroke reaches the app below.
            if let Err(err) = actions::copy_text(&text) {
                reply_error(conn, Some(id), ErrorCode::Io, err.to_string());
                return;
            }
            // `plain` is a paste too: a result is plain text already.
            if mode != PasteMode::Copy {
                actions::paste_keystroke();
            }
            if let Some(expr) = expr {
                let at = unix_now();
                if let Err(err) = engine.with_state(|s| s.record_calc(&expr, &text, at)) {
                    eprintln!("katniss-paneld: calc history: {err}");
                }
            }
            reply_ok(conn, id, json!({}));
        }
        Op::ClipQuery {
            text,
            kinds,
            limit,
            offset,
            gen,
        } => {
            // No history yet: answer without creating state.sqlite.
            if !engine.state_exists() {
                reply_ok(
                    conn,
                    id,
                    json!(katniss_panel_proto::ClipQueryResult {
                        gen,
                        rows: vec![],
                        total: 0
                    }),
                );
                return;
            }
            let limit = limit.min(500);
            match engine.with_state(|s| s.clip_query(&text, kinds.as_deref(), limit, offset)) {
                Ok((rows, total)) => reply_ok(
                    conn,
                    id,
                    json!(katniss_panel_proto::ClipQueryResult {
                        gen,
                        rows: rows.into_iter().map(clip::with_thumb).collect(),
                        total,
                    }),
                ),
                Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err),
            }
        }
        Op::ClipGet { clip_id } => match engine.clip_stored(clip_id) {
            Ok(Some(stored)) => reply_ok(conn, id, json!(clip::content(stored))),
            Ok(None) => reply_clip_missing(conn, id, clip_id),
            Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err),
        },
        Op::ClipPaste { clip_id, mode } => {
            let stored = match engine.clip_stored(clip_id) {
                Ok(Some(stored)) => stored,
                Ok(None) => return reply_clip_missing(conn, id, clip_id),
                Err(err) => return reply_error(conn, Some(id), ErrorCode::Io, err),
            };
            *engine.clip_suppress.lock().expect("clip suppress") =
                Some(Instant::now() + Duration::from_secs(1));
            match clip::restore(&stored, mode) {
                Ok(()) => {}
                Err(clip::RestoreError::Gone(msg)) => {
                    return reply_error(conn, Some(id), ErrorCode::NotFound, msg)
                }
                Err(clip::RestoreError::Io(msg)) => {
                    return reply_error(conn, Some(id), ErrorCode::Io, msg)
                }
            }
            // The UI has already hidden the panel (D21).
            if mode != PasteMode::Copy {
                actions::paste_keystroke();
            }
            if let Ok(Some(row)) = engine.with_state(|s| s.clip_touch(clip_id, unix_now())) {
                engine.clip_events.added(clip::with_thumb(row));
            }
            reply_ok(conn, id, json!({}));
        }
        Op::ClipPin { clip_id, pinned } => {
            if !engine.state_exists() {
                return reply_clip_missing(conn, id, clip_id);
            }
            match engine.with_state(|s| s.clip_pin(clip_id, pinned)) {
                Ok(Some(row)) => {
                    engine.clip_events.added(clip::with_thumb(row));
                    reply_ok(conn, id, json!({}));
                }
                Ok(None) => reply_clip_missing(conn, id, clip_id),
                Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err),
            }
        }
        Op::ClipDelete { clip_id } => {
            if !engine.state_exists() {
                return reply_clip_missing(conn, id, clip_id);
            }
            match engine.with_state(|s| s.clip_delete(clip_id)) {
                Ok(true) => {
                    engine.clip_removed(&[clip_id]);
                    reply_ok(conn, id, json!({}));
                }
                Ok(false) => reply_clip_missing(conn, id, clip_id),
                Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err),
            }
        }
        Op::ClipClear { keep_pinned } => {
            if !engine.state_exists() {
                return reply_ok(conn, id, json!({"removed": 0}));
            }
            match engine.with_state(|s| s.clip_clear(keep_pinned)) {
                Ok(ids) => {
                    engine.clip_removed(&ids);
                    reply_ok(conn, id, json!({"removed": ids.len()}));
                }
                Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err),
            }
        }
        Op::ClipPause { minutes } => {
            let until = engine.clip_watch.pause(minutes);
            engine.status.lock().expect("status").clip_paused_until = until;
            engine.broadcast_status();
            reply_ok(conn, id, json!({ "paused_until": until }));
        }
        Op::ClipIngest {
            types,
            offers,
            source_app,
        } => {
            let files: Vec<PathBuf> = offers.iter().map(|o| o.file.to_path_buf()).collect();
            if !engine.clip_watch.is_capture_peer(conn.peer_pid) {
                return reply_error(
                    conn,
                    Some(id),
                    ErrorCode::BadRequest,
                    "clip_ingest is only accepted from katniss-panel clip-capture",
                );
            }
            if let Some(bad) = files
                .iter()
                .find(|f| !clip::spooled(&engine.clip_watch.spool, f))
            {
                return reply_error(
                    conn,
                    Some(id),
                    ErrorCode::BadRequest,
                    format!("{} is not in the spool directory", bad.display()),
                );
            }
            let offers: Vec<clip::ingest::Offer> = offers
                .into_iter()
                .zip(&files)
                .map(|(o, path)| clip::ingest::Offer {
                    mime: o.mime,
                    path: path.clone(),
                })
                .collect();
            let outcome = engine.clip_ingest(&types, &offers, source_app);
            for file in &files {
                let _ = fs::remove_file(file);
            }
            match outcome {
                Ok(Some((clip_id, new))) => {
                    reply_ok(conn, id, json!({"clip_id": clip_id, "new": new}))
                }
                Ok(None) => reply_ok(conn, id, json!({"skipped": true})),
                Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err),
            }
        }
        Op::ClipImport { source } => {
            if source != "omarchy" {
                return reply_error(
                    conn,
                    Some(id),
                    ErrorCode::BadRequest,
                    format!("unknown import source {source}"),
                );
            }
            match engine.clip_import(&clip::import::default_path()) {
                Ok((imported, skipped)) => {
                    reply_ok(conn, id, json!({"imported": imported, "skipped": skipped}))
                }
                Err(err) => reply_error(conn, Some(id), ErrorCode::Io, err),
            }
        }
        Op::ExtRestart { ext } => {
            let off = engine
                .config
                .lock()
                .expect("config")
                .disabled_extensions()
                .contains(&ext);
            if off {
                reply_error(
                    conn,
                    Some(id),
                    ErrorCode::NotAllowed,
                    format!("{ext} is turned off"),
                );
            } else if engine.managed.restart(&ext) {
                reply_ok(conn, id, json!({}));
            } else {
                reply_error(
                    conn,
                    Some(id),
                    ErrorCode::NotFound,
                    format!("{ext} is not a managed extension"),
                );
            }
        }
        Op::EmbedTexts { texts, purpose } => match embed_texts(engine, &texts, purpose) {
            Ok(body) => reply_ok(conn, id, body),
            Err((code, message)) => reply_error(conn, Some(id), code, message),
        },
        op if op.is_v4() => match engine.ext.handle(op, &conn.sink) {
            Some(Ok(body)) => reply_ok(conn, id, body),
            Some(Err((code, message))) => reply_error(conn, Some(id), code, message),
            None => reply_error(conn, Some(id), ErrorCode::Internal, "unrouted op"),
        },
        op => match engine.desk().handle(op, conn.sink.clone()) {
            Ok(body) => reply_ok(conn, id, body),
            Err((code, message)) => reply_error(conn, Some(id), code, message),
        },
    }
}

fn reply_clip_missing(conn: &Conn, id: u64, clip_id: i64) {
    reply_error(
        conn,
        Some(id),
        ErrorCode::NotFound,
        format!("no clipboard entry {clip_id}"),
    );
}

fn clip_env(cfg: &Config) -> CaptureEnv {
    CaptureEnv {
        enabled: cfg.clipboard.capture,
        excluded_apps: cfg.clipboard.excluded_apps.clone(),
        max_bytes: cfg.clipboard.max_entry_mb.saturating_mul(1024 * 1024),
    }
}

/// Retention runs after every ingest; this sweep catches age expiry on an idle machine, heals
/// blob refcounts and drops orphan files and thumbnails (`LAUNCHER-PLAN.md` L3 "Retention").
fn start_clip_gc(engine: &Arc<Engine>) {
    let eng = Arc::clone(engine);
    thread::Builder::new()
        .name("katniss-paneld-clip-gc".into())
        .spawn(move || {
            thread::sleep(Duration::from_secs(30));
            eng.clip_sensitive_sweep();
            loop {
                eng.clip_sweep();
                thread::sleep(Duration::from_secs(3600));
            }
        })
        .ok();
    // One-time codes leave within ~10 s of their deadline (D38).
    let eng = Arc::clone(engine);
    thread::Builder::new()
        .name("katniss-paneld-clip-expiry".into())
        .spawn(move || loop {
            thread::sleep(Duration::from_secs(10));
            if eng.clip_expiring.load(Ordering::Relaxed) {
                eng.clip_expire();
            }
        })
        .ok();
}

/// The Island activity that asks about sensitive items already in history (D38).
const SENSITIVE_ACTIVITY: &str = "clip-sensitive";

#[allow(clippy::too_many_arguments)]
fn start_search(
    id: u64,
    gen: u64,
    text: String,
    mode: SearchMode,
    code: bool,
    kinds: Option<Vec<String>>,
    limit: u32,
    prefix_last: bool,
    conn: &Conn,
    engine: &Arc<Engine>,
) {
    {
        let mut slot = conn.inflight.lock().expect("inflight");
        if let Some(old) = slot.take() {
            reply_error(conn, Some(old), ErrorCode::Superseded, "superseded");
        }
        *slot = Some(id);
    }
    let epoch = conn.epoch.fetch_add(1, Ordering::SeqCst) + 1;
    let out = Arc::clone(&conn.out);
    let inflight = Arc::clone(&conn.inflight);
    let conn_epoch = Arc::clone(&conn.epoch);
    let engine = Arc::clone(engine);
    thread::spawn(move || {
        if conn_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        let started = Instant::now();
        engine.touch();
        let kind_set: Option<HashSet<FileKind>> =
            kinds.map(|list| list.into_iter().filter_map(|s| s.parse().ok()).collect());
        let mut q = text.clone();
        let mut use_code = code;
        if let Some(rest) = katniss_panel_core::CodeQuery::text_of(&q) {
            q = rest;
            use_code = true;
        }
        // Hybrid with prefix_last=false is upstream-correct once document
        // vectors exist. With none yet (first crawl / battery backfill), that
        // path drops prefix keyword hits like "bitw"→bitwig.pdf and the UI
        // shows "No good matches". Keep words+prefix until embeddings land.
        if mode == SearchMode::Hybrid {
            // Meaning search needs the vectors; usually `panel_opened` loaded them already.
            ensure_vectors(&engine, use_code);
        }
        let has_doc_vectors = if use_code {
            ensure_code_searcher(&engine);
            engine
                .code_searcher
                .lock()
                .expect("code_searcher")
                .as_ref()
                .map(Searcher::has_document_vectors)
                .unwrap_or(false)
        } else {
            engine
                .searcher
                .lock()
                .expect("searcher")
                .has_document_vectors()
        };
        let (use_query_vector, fts_prefix) = search_plan(mode, prefix_last, has_doc_vectors);
        let vector = if use_query_vector {
            query_vector(&engine, &q, use_code)
        } else {
            None
        };
        let meaning = if vector.is_some() {
            Meaning::Used
        } else if mode == SearchMode::Keyword {
            Meaning::Skipped
        } else {
            Meaning::Unavailable
        };
        let mut tab_counts = None;
        let hits = {
            let searched = if use_code {
                ensure_code_searcher(&engine);
                let mut slot = engine.code_searcher.lock().expect("code_searcher");
                slot.as_mut().map(|searcher| {
                    searcher.search(
                        &q,
                        vector.as_deref(),
                        kind_set.as_ref(),
                        limit as usize,
                        Searcher::Z_GATE,
                        None,
                        fts_prefix,
                    )
                })
            } else {
                let mut searcher = engine.searcher.lock().expect("searcher");
                // A kind tab: the counts on the tabs come from the same query unfiltered
                // (`SearchWindow.swift:311`). The filter is applied after scoring, so the
                // filtered list ranks exactly as the All tab does.
                if kind_set.is_some() {
                    if let Ok(all) = searcher.search(
                        &q,
                        vector.as_deref(),
                        None,
                        limit as usize,
                        Searcher::Z_GATE,
                        None,
                        fts_prefix,
                    ) {
                        tab_counts = Some(present::kind_counts(&all));
                    }
                }
                Some(searcher.search(
                    &q,
                    vector.as_deref(),
                    kind_set.as_ref(),
                    limit as usize,
                    Searcher::Z_GATE,
                    None,
                    fts_prefix,
                ))
            };
            match searched {
                Some(Ok(h)) => h,
                Some(Err(err)) => {
                    reply_error_line(&out, id, ErrorCode::Internal, err.to_string());
                    return;
                }
                None => Vec::new(),
            }
        };
        let took_ms = started.elapsed().as_millis() as u64;
        let mut result = present::result_set(&hits, gen, took_ms, meaning);
        if let Some(counts) = tab_counts {
            result.counts = counts;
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

fn query_vector(engine: &Engine, text: &str, code: bool) -> Option<Vec<f32>> {
    let key = QueryCache::key(text, code);
    if let Some(cached) = engine.query_cache.get(&key) {
        return Some(cached);
    }
    let prompt = if code {
        Prompts::code_query(text)
    } else {
        Prompts::query(text)
    };
    let vector = if engine.fake {
        let mut embedder = FakeEmbedder::new();
        embedder.embed_texts(&[prompt]).ok()?.into_iter().next()
    } else {
        let source = vector_source_for(engine, code);
        if source.as_deref().is_some_and(|s| s.starts_with("fake@")) {
            let mut embedder = FakeEmbedder::new();
            embedder.embed_texts(&[prompt]).ok()?.into_iter().next()
        } else {
            let mut slot = engine.encoder.lock().expect("encoder");
            if !start_encoder(engine, &mut slot) {
                return None;
            }
            slot.as_mut()?
                .embed_texts(&[prompt])
                .ok()?
                .into_iter()
                .next()
        }
    };
    if let Some(values) = &vector {
        engine.query_cache.insert(key, values.clone());
    }
    vector
}

/// Starts the extensions in `<config dir>/extensions/*.toml` and lets the registry report them.
fn start_managed_extensions(engine: &Arc<Engine>) {
    let dir = engine
        .config_path
        .parent()
        .map(|p| p.join("extensions"))
        .unwrap_or_default();
    let (specs, problems) = crate::ext_managed::load_specs(&dir);
    for problem in problems {
        eprintln!("katniss-paneld: extension {problem}");
    }
    let disabled = engine.config.lock().expect("config").disabled_extensions();
    engine.managed.start(specs, &disabled);
    let sup = Arc::clone(&engine.managed);
    engine.ext.set_managed(move || {
        sup.ids()
            .into_iter()
            .filter_map(|id| {
                let (state, reason) = match sup.state(&id)? {
                    crate::ext_managed::State::Starting | crate::ext_managed::State::Running => {
                        ("starting", String::new())
                    }
                    crate::ext_managed::State::Waiting(_) => ("restarting", String::new()),
                    crate::ext_managed::State::Failed(why) => ("failed", why),
                };
                Some(crate::ext::ManagedRow { id, state, reason })
            })
            .collect()
    });
}

/// `embed_texts` (v4): the on-device embedder for an extension, so none loads a second model. The
/// worker starts on demand (`not_ready` if it can't; the caller retries) and idles out like any
/// other use of it.
fn embed_texts(
    engine: &Engine,
    texts: &[String],
    purpose: katniss_panel_proto::EmbedPurpose,
) -> Result<Value, (ErrorCode, String)> {
    use base64::Engine as _;
    if texts.is_empty() || texts.len() > 64 {
        return Err((ErrorCode::BadRequest, "send 1 to 64 texts".into()));
    }
    if texts.iter().any(|t| t.len() > 8 * 1024) {
        return Err((ErrorCode::BadRequest, "a text is at most 8 KiB".into()));
    }
    let prompts: Vec<String> = texts
        .iter()
        .map(|t| match purpose {
            katniss_panel_proto::EmbedPurpose::Query => Prompts::query(t),
            katniss_panel_proto::EmbedPurpose::Document => Prompts::document(None, t),
        })
        .collect();
    engine.touch();
    let vectors = if engine.fake {
        FakeEmbedder::new().embed_texts(&prompts)
    } else {
        let mut slot = engine.encoder.lock().expect("encoder");
        if !start_encoder(engine, &mut slot) {
            return Err((ErrorCode::NotReady, "the embedder is not ready".into()));
        }
        slot.as_mut()
            .ok_or((ErrorCode::NotReady, "no embedder".into()))?
            .embed_texts(&prompts)
    }
    .map_err(|e| (ErrorCode::Internal, e))?;
    let dim = vectors.first().map_or(0, Vec::len);
    let encoded: Vec<String> = vectors
        .iter()
        .map(|v| {
            base64::engine::general_purpose::STANDARD.encode(katniss_panel_core::Vectors::half(v))
        })
        .collect();
    Ok(json!({"vectors": encoded, "dim": dim, "model": "embeddinggemma-2"}))
}

/// `(embed_query, fts_prefix_last)`. Hybrid without document vectors must not
/// claim meaning-search or drop the in-progress last token.
fn search_plan(mode: SearchMode, prefix_last: bool, has_doc_vectors: bool) -> (bool, bool) {
    match mode {
        SearchMode::Keyword => (false, prefix_last),
        SearchMode::Hybrid if has_doc_vectors => (true, prefix_last),
        SearchMode::Hybrid => (false, true),
    }
}

fn start_encoder(engine: &Engine, slot: &mut Option<QueryEncoder>) -> bool {
    if slot.is_some() {
        return true;
    }
    engine.status.lock().expect("status").worker = "starting".into();
    match QueryEncoder::spawn() {
        Ok(enc) => {
            engine.status.lock().expect("status").worker = "ready".into();
            *slot = Some(enc);
            true
        }
        Err(err) => {
            let mut status = engine.status.lock().expect("status");
            status.worker = "down".into();
            status.last_error = Some(err);
            false
        }
    }
}

/// Gets meaning search ready as the panel opens: starts the query encoder (~1 s cold here) and
/// loads the vectors, in parallel, so both are usually done by the time a few words are typed.
/// Vectors already loaded are not read again. `upstream/Sources/DigUpApp/Engine.swift:847` `prewarm`.
fn prewarm(engine: &Arc<Engine>) {
    let eng = Arc::clone(engine);
    thread::spawn(move || {
        ensure_vectors(&eng, false);
        ensure_vectors(&eng, true);
    });
    if engine.fake {
        return;
    }
    let eng = Arc::clone(engine);
    thread::spawn(move || {
        let fake_vectors = vector_source_for(&eng, false).is_some_and(|s| s.starts_with("fake@"));
        if !fake_vectors {
            if let Ok(mut slot) = eng.encoder.lock() {
                start_encoder(&eng, &mut slot);
            }
        }
    });
}

/// Loads the vectors of one searcher if they aren't (released when idle, or never loaded).
fn ensure_vectors(engine: &Engine, code: bool) {
    if code {
        ensure_code_searcher(engine);
        if let Ok(mut slot) = engine.code_searcher.lock() {
            if let Some(searcher) = slot.as_mut().filter(|s| !s.vectors_loaded) {
                let _ = searcher.reload();
            }
        }
    } else if let Ok(mut searcher) = engine.searcher.lock() {
        if !searcher.vectors_loaded {
            let _ = searcher.reload();
        }
        engine.status.lock().expect("status").vectors_loaded = searcher.vectors_loaded;
    }
}

/// New vectors reach search, at most every 2 s during a long pass. A searcher whose vectors
/// aren't loaded (the panel hasn't been used lately) only re-reads its files; its vectors load
/// fresh when the panel opens. Reloading them all here kept ~all vectors in memory through an
/// index pass and re-read them every 2 s. `upstream/Sources/DigUpApp/Engine.swift:673`.
fn reload_searcher(engine: &Engine, force: bool) {
    {
        let mut last = engine.last_reload.lock().expect("reload");
        if !force && last.elapsed() < SEARCHER_REFRESH {
            return;
        }
        *last = Instant::now();
    }
    let refresh = |searcher: &mut Searcher| {
        let _ = if searcher.vectors_loaded {
            searcher.reload()
        } else {
            searcher.refresh_files()
        };
    };
    if let Ok(mut searcher) = engine.searcher.lock() {
        refresh(&mut searcher);
        engine.status.lock().expect("status").vectors_loaded = searcher.vectors_loaded;
    }
    ensure_code_searcher(engine);
    if let Ok(mut slot) = engine.code_searcher.lock() {
        if let Some(searcher) = slot.as_mut() {
            refresh(searcher);
        }
    }
}

fn open_code_searcher(index_dir: &Path) -> Option<Searcher> {
    IndexStore::open_named(index_dir, IndexStore::CODE_FILE)
        .and_then(|store| Searcher::new(store, true))
        .ok()
}

fn ensure_code_searcher(engine: &Engine) {
    let mut slot = engine.code_searcher.lock().expect("code_searcher");
    if slot.is_none() {
        *slot = open_code_searcher(&engine.index_dir);
    }
}

fn vector_source_for(engine: &Engine, code: bool) -> Option<String> {
    if code {
        if let Ok(slot) = engine.code_searcher.lock() {
            if let Some(source) = slot.as_ref().and_then(|s| s.vector_source.clone()) {
                return Some(source);
            }
        }
    }
    engine
        .searcher
        .lock()
        .ok()
        .and_then(|s| s.vector_source.clone())
}

fn prefer_code_store(engine: &Engine, explicit: bool) -> bool {
    if explicit {
        return true;
    }
    engine
        .newest_typed
        .lock()
        .ok()
        .and_then(|k| k.clone())
        .is_some_and(|k| k.starts_with("code\u{0}"))
}

fn preview_body(
    engine: &Engine,
    segment_id: i64,
    width: u32,
    query: Option<&str>,
    prefer_code: bool,
) -> Value {
    lookup_segment(engine, segment_id, prefer_code, |searcher| {
        previews::preview(searcher, segment_id, width, query)
    })
    .unwrap_or_else(|| json!({"error": {"code": "not_found", "message": "unknown segment"}}))
}

fn text_of_body(engine: &Engine, segment_id: i64, prefer_code: bool) -> Value {
    lookup_segment(engine, segment_id, prefer_code, |searcher| {
        previews::text_of(searcher, segment_id)
    })
    .unwrap_or_else(|| json!({"error": {"code": "not_found", "message": "unknown segment"}}))
}

fn thumbnail_body(
    engine: &Engine,
    segment_id: Option<i64>,
    path: Option<&Path>,
    size: u32,
    prefer_code: bool,
) -> Value {
    if let Some(id) = segment_id {
        if let Some(body) = lookup_segment(engine, id, prefer_code, |searcher| {
            previews::thumbnail(searcher, Some(id), path, size)
        }) {
            return body;
        }
        if path.is_none() {
            return json!({"error": {"code": "not_found", "message": "no file"}});
        }
    }
    let searcher = engine.searcher.lock().expect("searcher");
    previews::thumbnail(&searcher, segment_id, path, size)
}

fn segment_meta_any(
    engine: &Engine,
    segment_id: i64,
    prefer_code: bool,
) -> Option<previews::SegmentMeta> {
    lookup_segment(engine, segment_id, prefer_code, |searcher| {
        previews::segment_meta(searcher, segment_id)
    })
    .flatten()
}

fn lookup_segment<T>(
    engine: &Engine,
    segment_id: i64,
    prefer_code: bool,
    mut f: impl FnMut(&Searcher) -> T,
) -> Option<T> {
    let try_main = |engine: &Engine, f: &mut dyn FnMut(&Searcher) -> T| -> Option<T> {
        let searcher = engine.searcher.lock().expect("searcher");
        previews::segment_meta(&searcher, segment_id).map(|_| f(&searcher))
    };
    let try_code = |engine: &Engine, f: &mut dyn FnMut(&Searcher) -> T| -> Option<T> {
        ensure_code_searcher(engine);
        let slot = engine.code_searcher.lock().expect("code_searcher");
        slot.as_ref()
            .and_then(|searcher| previews::segment_meta(searcher, segment_id).map(|_| f(searcher)))
    };
    if prefer_code {
        try_code(engine, &mut f).or_else(|| try_main(engine, &mut f))
    } else {
        try_main(engine, &mut f).or_else(|| try_code(engine, &mut f))
    }
}

fn emit_status(conn: &Conn, engine: &Engine, force: bool) {
    let now = Instant::now();
    if !force {
        let mut last = conn.last_status.lock().expect("last_status");
        if let Some(prev) = *last {
            if now.duration_since(prev) < Duration::from_millis(250) {
                push_status_event(conn, engine);
                return;
            }
        }
        *last = Some(now);
    }
    push_status_event(conn, engine);
}

fn push_status_event(conn: &Conn, engine: &Engine) {
    let snap = engine.status.lock().expect("status").clone();
    let mut v = serde_json::to_value(snap).unwrap_or(json!({}));
    if let Value::Object(map) = &mut v {
        map.insert("event".into(), json!("status"));
    }
    conn.out.push_status(v);
}

fn reply_preview_line(out: &Outbox, id: u64, body: Value) {
    if let Some(err) = body.get("error") {
        let code = match err.get("code").and_then(Value::as_str) {
            Some("not_found") => ErrorCode::NotFound,
            Some("io") => ErrorCode::Io,
            _ => ErrorCode::Internal,
        };
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("preview failed");
        reply_error_line(out, id, code, message);
        return;
    }
    let mut body = body;
    if let Value::Object(map) = &mut body {
        map.insert("id".into(), json!(id));
        map.insert("ok".into(), json!(true));
    }
    out.push_line(body.to_string());
}

/// A few threads for renders, so ten thumbnails don't start ten ffmpegs at once.
struct RenderPool {
    tx: Mutex<std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>>,
}

impl RenderPool {
    fn run(&self, job: impl FnOnce() + Send + 'static) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(Box::new(job));
        }
    }
}

fn render_pool() -> &'static RenderPool {
    static POOL: std::sync::OnceLock<RenderPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let rx = Arc::new(Mutex::new(rx));
        for n in 0..3 {
            let rx = Arc::clone(&rx);
            let _ = thread::Builder::new()
                .name(format!("katniss-paneld-render-{n}"))
                .spawn(move || loop {
                    let job = match rx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    match job {
                        Ok(job) => job(),
                        Err(_) => return,
                    }
                });
        }
        RenderPool { tx: Mutex::new(tx) }
    })
}

/// Previews already rendered, by what was asked and the file's mtime: going back up the list
/// (or an audio waveform, 450 ms each time) is instant. Upstream keeps `Previews.shared`.
#[derive(Default)]
struct PreviewCache {
    entries: VecDeque<(PreviewKey, Value)>,
}

#[derive(PartialEq, Eq, Clone)]
struct PreviewKey {
    code: bool,
    segment: i64,
    width: u32,
    query: Option<String>,
    path: PathBuf,
    mtime: Option<std::time::SystemTime>,
}

const PREVIEW_CACHE_ENTRIES: usize = 48;

fn cached_preview(
    engine: &Engine,
    segment_id: i64,
    width: u32,
    query: Option<&str>,
    prefer_code: bool,
) -> Value {
    let Some(meta) = segment_meta_any(engine, segment_id, prefer_code) else {
        return preview_body(engine, segment_id, width, query, prefer_code);
    };
    let key = PreviewKey {
        code: prefer_code,
        segment: segment_id,
        width,
        query: query.map(str::to_string),
        mtime: fs::metadata(&meta.path).and_then(|m| m.modified()).ok(),
        path: meta.path,
    };
    if let Ok(cache) = engine.preview_cache.lock() {
        if let Some((_, body)) = cache.entries.iter().find(|(k, _)| *k == key) {
            if rendered_files_exist(body) {
                return body.clone();
            }
        }
    }
    let body = preview_body(engine, segment_id, width, query, prefer_code);
    if body.get("error").is_none() {
        if let Ok(mut cache) = engine.preview_cache.lock() {
            cache.entries.retain(|(k, _)| *k != key);
            cache.entries.push_back((key, body.clone()));
            while cache.entries.len() > PREVIEW_CACHE_ENTRIES {
                cache.entries.pop_front();
            }
        }
    }
    body
}

/// Rendered files may have been cleaned up since (`previews` keeps a bounded folder).
fn rendered_files_exist(body: &Value) -> bool {
    ["file", "frame", "thumb"].iter().all(|k| {
        body.get(*k)
            .and_then(Value::as_str)
            .is_none_or(|p| Path::new(p).exists())
    })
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
    reply_error_line(&conn.out, id.unwrap_or(0), code, message);
}

fn reply_error_line(out: &Outbox, id: u64, code: ErrorCode, message: impl Into<String>) {
    let err = ErrorBody::new(code, message);
    let mut body = json!({"ok": false, "error": err});
    if id != 0 {
        if let Value::Object(map) = &mut body {
            map.insert("id".into(), json!(id));
        }
    }
    out.push_line(body.to_string());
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

pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The watcher first, then a rescan for anything that changed since the startup scan, then
/// icons (100–200 ms). Watching only after the icon walk missed installs in that window.
fn start_apps(engine: &Arc<Engine>) {
    let eng = Arc::clone(engine);
    thread::Builder::new()
        .name("katniss-paneld-apps".into())
        .spawn(move || {
            let watch_eng = Arc::clone(&eng);
            let on_change = move || {
                // Entries first (~10 ms) so a new app is searchable at once; icons follow.
                rescan_apps(&watch_eng);
                let icons = IconIndex::build();
                watch_eng.apps.write().expect("apps").set_icons(icons);
            };
            match apps::watch(&eng.apps_env, on_change) {
                Ok(w) => *eng.apps_watch.lock().expect("apps watch") = Some(w),
                Err(err) => eprintln!("katniss-paneld: cannot watch application dirs: {err}"),
            }
            rescan_apps(&eng);
            let icons = IconIndex::build();
            eng.apps.write().expect("apps").set_icons(icons);
        })
        .ok();
}

/// Re-reads the entries, keeping the current icon index.
fn rescan_apps(engine: &Engine) {
    let (mut index, _) = AppIndex::scan(&engine.apps_env);
    index.set_icons(engine.apps.read().expect("apps").icons().clone());
    *engine.apps.write().expect("apps") = index;
}

impl Engine {
    /// Launch counts for frecency, read from `state.sqlite` once.
    fn app_launches(&self) -> std::collections::HashMap<String, Launches> {
        let mut cache = self.app_launches.lock().expect("launches");
        if cache.is_none() {
            // A daemon that never launched anything has no state.sqlite; don't create one here.
            let exists = self.state_dir.join(crate::state::STATE_FILE).is_file();
            let loaded = if exists {
                self.with_state(|s| s.launches()).unwrap_or_default()
            } else {
                Default::default()
            };
            *cache = Some(loaded);
        }
        cache.clone().unwrap_or_default()
    }

    /// Learned frecency and search terms, read from `state.sqlite` once (like `app_launches`).
    fn learned(&self) -> std::collections::HashMap<String, crate::learn::Learned> {
        let mut cache = self.learned.lock().expect("learned");
        if cache.is_none() {
            let exists = self.state_dir.join(crate::state::STATE_FILE).is_file();
            let loaded = if exists {
                self.with_state(|s| s.learned()).unwrap_or_default()
            } else {
                Default::default()
            };
            *cache = Some(loaded);
        }
        cache.clone().unwrap_or_default()
    }

    /// Records one pick of `item` with `query` (`app_launch`, `command_run`).
    fn learn(&self, item: &str, query: &str) {
        match self.with_state(|s| s.record_learned(item, query, unix_now())) {
            Ok(row) => {
                if let Some(cache) = self.learned.lock().expect("learned").as_mut() {
                    cache.insert(item.to_string(), row);
                }
            }
            Err(err) => eprintln!("katniss-paneld: learning: {err}"),
        }
    }

    fn state_exists(&self) -> bool {
        self.state.lock().expect("state").is_some()
            || self.state_dir.join(crate::state::STATE_FILE).is_file()
    }

    fn clip_stored(&self, clip_id: i64) -> Result<Option<clip::store::Stored>, String> {
        if !self.state_exists() {
            return Ok(None);
        }
        self.with_state(|s| s.clip_stored(clip_id))
    }

    fn clip_limits(&self) -> Limits {
        let cfg = self.config.lock().expect("config");
        Limits {
            max_entries: cfg.clipboard.max_entries,
            max_age_days: cfg.clipboard.max_age_days,
            max_blob_bytes: cfg.clipboard.max_blob_mb.saturating_mul(1024 * 1024),
        }
    }

    fn clip_removed(&self, ids: &[i64]) {
        for id in ids {
            clip::thumbs::remove(*id);
        }
        self.clip_events.removed(ids);
    }

    /// One capture: skip rules, build, store, retention, thumbnail. `None` when skipped.
    fn clip_ingest(
        &self,
        types: &[String],
        offers: &[clip::ingest::Offer],
        source_app: Option<String>,
    ) -> Result<Option<(i64, bool)>, String> {
        let env = self.clip_watch.env();
        if !env.enabled || self.clip_watch.paused() {
            return Ok(None);
        }
        // Belt and braces: `clip-capture` already checks these before reading anything.
        if types.iter().any(|t| t == clip::ingest::SENSITIVE_MIME) {
            return Ok(None);
        }
        if let Some(app) = source_app.as_deref() {
            if env
                .excluded_apps
                .iter()
                .any(|x| x.eq_ignore_ascii_case(app))
            {
                return Ok(None);
            }
        }
        {
            let mut suppress = self.clip_suppress.lock().expect("clip suppress");
            match *suppress {
                Some(until) if Instant::now() < until => return Ok(None),
                Some(_) => *suppress = None,
                None => {}
            }
        }
        let Some(mut entry) = clip::ingest::build(offers, source_app, unix_now(), env.max_bytes)?
        else {
            return Ok(None);
        };
        // D38: card numbers and credentials are never stored; one-time codes leave after 2 min.
        let protect = self
            .config
            .lock()
            .expect("config")
            .clipboard
            .protect_sensitive;
        if protect {
            use katniss_panel_core::sensitive::{classify, Class, OTP_TTL_SECONDS};
            match entry.body.as_deref().and_then(classify) {
                Some(class @ (Class::Card | Class::Secret)) => {
                    eprintln!(
                        "katniss-paneld: clipboard skipped a sensitive copy ({})",
                        class.as_str()
                    );
                    return Ok(None);
                }
                Some(Class::Otp) => {
                    entry.expires_at = Some(entry.at + OTP_TTL_SECONDS);
                    self.clip_expiring.store(true, Ordering::Relaxed);
                }
                None => {}
            }
        }
        let limits = self.clip_limits();
        let (row, new, removed, blob_dir) = self.with_state(|s| {
            let (row, new) = s.clip_upsert(&entry)?;
            let removed = s.clip_enforce(limits, unix_now())?;
            Ok((row, new, removed, s.blob_dir()))
        })?;
        self.clip_removed(&removed);
        let id = row.id;
        let thumb_src = match (&entry.blob, &entry.files) {
            (Some(blob), _) if row.kind == katniss_panel_proto::ClipKind::Image => {
                Some(blob_dir.join(format!("{}.{}", blob.sha256, blob.ext)))
            }
            (_, Some(files)) => clip::ingest::thumb_source(files),
            _ => None,
        };
        self.clip_events.added(clip::with_thumb(row.clone()));
        if let Some(src) = thumb_src.filter(|_| clip::thumbs::row_thumb(id).is_none()) {
            let events = self.clip_events.clone();
            thread::spawn(move || {
                if clip::thumbs::render(id, &src) {
                    events.added(clip::with_thumb(row));
                }
            });
        }
        Ok(Some((id, new)))
    }

    /// `clip_import`: Omarchy's history, oldest first, skipping what is already stored.
    fn clip_import(&self, file: &Path) -> Result<(u64, u64), String> {
        let max_bytes = self.clip_watch.env().max_bytes;
        let parsed = clip::import::parse(file, unix_now(), max_bytes)?;
        let limits = self.clip_limits();
        let mut skipped = parsed.skipped;
        let (imported, newest, removed) = self.with_state(|s| {
            let mut imported = 0u64;
            let mut newest = None;
            for entry in &parsed.entries {
                if s.clip_has(&entry.hash)? {
                    skipped += 1;
                    continue;
                }
                newest = Some(s.clip_upsert(entry)?.0);
                imported += 1;
            }
            let removed = s.clip_enforce(limits, unix_now())?;
            Ok((imported, newest, removed))
        })?;
        self.clip_removed(&removed);
        if let Some(row) = newest {
            self.clip_events.added(clip::with_thumb(row));
        }
        Ok((imported, skipped))
    }

    /// Removes expired one-time codes; the ticker stops checking once none are left.
    fn clip_expire(&self) {
        if !self.state_exists() {
            self.clip_expiring.store(false, Ordering::Relaxed);
            return;
        }
        let limits = self.clip_limits();
        match self.with_state(|s| Ok((s.clip_enforce(limits, unix_now())?, s.clip_has_expiring()?)))
        {
            Ok((removed, left)) => {
                self.clip_removed(&removed);
                self.clip_expiring.store(left, Ordering::Relaxed);
            }
            Err(err) => eprintln!("katniss-paneld: clipboard expiry: {err}"),
        }
    }

    /// Once, after the filter arrives: if history already holds card numbers or credentials, ask
    /// on the Island whether to remove them. The answer is remembered either way.
    fn clip_sensitive_sweep(&self) {
        let protect = self
            .config
            .lock()
            .expect("config")
            .clipboard
            .protect_sensitive;
        if !protect || !self.state_exists() {
            return;
        }
        let found = self.with_state(|s| {
            if s.meta("clip_sensitive_sweep")?.is_some() {
                return Ok(Vec::new());
            }
            let ids = s.clip_sensitive_ids()?;
            if ids.is_empty() {
                s.set_meta("clip_sensitive_sweep", "clean")?;
            }
            Ok(ids)
        });
        let ids = match found {
            Ok(ids) if !ids.is_empty() => ids,
            Ok(_) => return,
            Err(err) => {
                eprintln!("katniss-paneld: clipboard sensitive sweep: {err}");
                return;
            }
        };
        let n = ids.len();
        *self.clip_sensitive_found.lock().expect("sensitive") = ids;
        let activity = serde_json::from_value(json!({
            "id": SENSITIVE_ACTIVITY, "icon": "lock",
            "title": format!("{n} sensitive item{} in clipboard history", if n == 1 { "" } else { "s" }),
            "subtitle": "Card numbers or keys copied before Katniss filtered them",
            "priority": 60,
            "actions": [{"id": "remove", "label": "Remove", "danger": true}, {"id": "keep", "label": "Keep"}],
        }))
        .expect("sensitive activity");
        self.desk().island.post(activity);
    }

    /// The Island's Remove / Keep (or Dismiss) for [`Self::clip_sensitive_sweep`].
    fn clip_sensitive_answer(&self, action: &str) -> bool {
        let ids = std::mem::take(&mut *self.clip_sensitive_found.lock().expect("sensitive"));
        let answer = match action {
            "remove" => "removed",
            "keep" | "dismiss" => "kept",
            _ => return false,
        };
        let result = self.with_state(|s| {
            let mut removed = Vec::new();
            if answer == "removed" {
                for id in &ids {
                    if s.clip_delete(*id)? {
                        removed.push(*id);
                    }
                }
            }
            s.set_meta("clip_sensitive_sweep", answer)?;
            Ok(removed)
        });
        match result {
            Ok(removed) => self.clip_removed(&removed),
            Err(err) => eprintln!("katniss-paneld: clipboard sensitive sweep: {err}"),
        }
        true
    }

    /// Hourly: retention, GC, thumbnail sweep. Never creates `state.sqlite`.
    fn clip_sweep(&self) {
        if !self.state_exists() {
            return;
        }
        let limits = self.clip_limits();
        let result = self.with_state(|s| {
            let removed = s.clip_enforce(limits, unix_now())?;
            let gc = s.clip_gc()?;
            Ok((removed, gc, s.clip_ids()?))
        });
        match result {
            Ok((removed, gc, ids)) => {
                self.clip_removed(&removed);
                let swept = clip::thumbs::sweep(&ids.into_iter().collect());
                if gc.files + gc.blob_rows + swept > 0 {
                    eprintln!(
                        "katniss-paneld: clipboard gc removed {} orphan blob files, {} blob rows, {} thumbnails",
                        gc.files, gc.blob_rows, swept
                    );
                }
            }
            Err(err) => eprintln!("katniss-paneld: clipboard gc: {err}"),
        }
    }

    fn clip_doctor(&self) -> doctor::Check {
        let env = self.clip_watch.env();
        let stats = if self.state_exists() {
            self.with_state(|s| s.clip_stats()).ok()
        } else {
            Some((0, 0))
        };
        doctor::clipboard_check(
            env.enabled,
            self.clip_watch.paused(),
            self.clip_watch.running(),
            self.clip_watch
                .last_error
                .lock()
                .expect("watch err")
                .clone(),
            stats,
        )
    }

    /// `doctor`'s "Extensions" line: who is connected, and a warning for any that failed.
    fn ext_doctor(&self) -> doctor::Check {
        let list = self.ext.list();
        let rows = list["extensions"].as_array().cloned().unwrap_or_default();
        let count = |state: &str| rows.iter().filter(|r| r["state"] == state).count();
        let failed: Vec<String> = rows
            .iter()
            .filter(|r| r["state"] == "failed")
            .map(|r| {
                format!(
                    "{} ({})",
                    r["id"].as_str().unwrap_or("?"),
                    r["reason"].as_str().unwrap_or("")
                )
            })
            .collect();
        let detail = format!(
            "{} connected, {} not running, {} off",
            count("connected"),
            count("not_running") + count("starting") + count("restarting"),
            count("disabled")
        );
        if failed.is_empty() {
            doctor::Check {
                name: "extensions".into(),
                status: "OK",
                detail,
                fix: None,
            }
        } else {
            doctor::Check {
                name: "extensions".into(),
                status: "WARN",
                detail: format!("{detail}; failed: {}", failed.join(", ")),
                fix: Some(
                    "run the extension by hand to see why it exits, then Restart it in Extensions"
                        .into(),
                ),
            }
        }
    }

    fn desk(&self) -> &Arc<crate::desk::Desk> {
        self.desk.get().expect("desk set at start")
    }

    /// Runs `f` on `state.sqlite`, opening it on first use.
    fn with_state<T>(
        &self,
        f: impl FnOnce(&StateDb) -> Result<T, katniss_panel_core::DbError>,
    ) -> Result<T, String> {
        let mut slot = self.state.lock().expect("state");
        if slot.is_none() {
            *slot = Some(StateDb::open(&self.state_dir).map_err(|e| e.to_string())?);
        }
        f(slot.as_ref().expect("state open")).map_err(|e| e.to_string())
    }

    fn touch(&self) {
        if let Ok(mut last) = self.last_use.lock() {
            *last = Instant::now();
        }
    }

    fn idle_for(&self) -> Duration {
        self.last_use
            .lock()
            .ok()
            .map(|t| t.elapsed())
            .unwrap_or_default()
    }

    fn encoder_idle(&self) -> Duration {
        let secs = self
            .config
            .lock()
            .ok()
            .map(|c| c.encoder_idle_seconds)
            .unwrap_or(600);
        Duration::from_secs(secs.max(1))
    }

    fn onboarded(&self) -> bool {
        self.config.lock().ok().is_some_and(|c| c.onboarded)
    }

    fn request_sync(self: &Arc<Self>) {
        if !self.onboarded() || self.paused.load(Ordering::SeqCst) {
            self.sync_wanted.store(true, Ordering::SeqCst);
            return;
        }
        self.sync_wanted.store(true, Ordering::SeqCst);
        if let Some(helper) = self.helper.lock().expect("helper").clone() {
            if helper.running() {
                helper.send("sync");
                return;
            }
        }
        self.start_helper();
    }

    /// Tell a running helper to start or stop the backfill, or spawn one when
    /// AC (or `index_on_battery`) now allows it.
    /// `upstream/Sources/DigUpApp/Engine.swift:707` `setBackfillBlocker`.
    fn apply_backfill_policy(self: &Arc<Self>) {
        if !self.onboarded() || self.paused.load(Ordering::SeqCst) {
            return;
        }
        let index_on_battery = self
            .config
            .lock()
            .ok()
            .map(|c| c.index_on_battery)
            .unwrap_or(false);
        let allowed = power::backfill_blocker(index_on_battery).is_none();
        if let Some(helper) = self.helper.lock().expect("helper").clone() {
            if helper.running() {
                helper.send(if allowed {
                    "backfill on"
                } else {
                    "backfill off"
                });
                return;
            }
        }
        if allowed {
            self.start_helper();
        }
    }

    fn request_code_sync(self: &Arc<Self>) {
        if self.paused.load(Ordering::SeqCst) {
            return;
        }
        self.sync_wanted.store(true, Ordering::SeqCst);
        if let Some(helper) = self.helper.lock().expect("helper").clone() {
            if helper.running() {
                helper.send("sync code");
                return;
            }
        }
        self.start_helper();
    }

    fn helper_running(&self) -> bool {
        self.helper
            .lock()
            .ok()
            .and_then(|h| h.clone())
            .is_some_and(|h| h.running())
    }

    /// Indexing runs again (a resume, or a timed pause that lifted by itself).
    fn resume_indexing(self: &Arc<Self>) {
        self.paused.store(false, Ordering::SeqCst);
        {
            let mut status = self.status.lock().expect("status");
            status.paused_reason = None;
            status.phase = "idle".into();
        }
        self.broadcast_status();
        self.start_helper();
    }

    fn start_helper(self: &Arc<Self>) {
        if self.paused.load(Ordering::SeqCst) || !self.onboarded() {
            eprintln!(
                "katniss-paneld: not starting the helper: paused={} onboarded={}",
                self.paused.load(Ordering::SeqCst),
                self.onboarded()
            );
            return;
        }
        if self.sleeping.load(Ordering::SeqCst) {
            eprintln!("katniss-paneld: not starting the helper: the system is going to sleep");
            return;
        }
        if let Some(reason) = disk::too_full(&self.index_dir) {
            eprintln!("katniss-paneld: not starting the helper: {reason}");
            let mut status = self.status.lock().expect("status");
            status.paused_reason = Some(reason);
            status.phase = "paused".into();
            return;
        }
        if let Some(helper) = self.helper.lock().expect("helper").clone() {
            if helper.running() {
                eprintln!("katniss-paneld: helper running; asked it to sync");
                helper.send("sync");
                return;
            }
        }
        if self.helper_starting.swap(true, Ordering::SeqCst) {
            eprintln!("katniss-paneld: not starting the helper: one is starting");
            return;
        }
        let cfg = self.config.lock().expect("config").clone();
        if cfg.roots.is_empty() && cfg.code_roots.is_empty() {
            self.helper_starting.store(false, Ordering::SeqCst);
            return;
        }
        let backfill = power::backfill_blocker(cfg.index_on_battery).is_none();
        let opts = HelperOpts {
            index_dir: self.index_dir.clone(),
            fake: self.fake,
            backfill,
            linger: helper::linger_seconds(),
        };
        static SPAWNS: AtomicU64 = AtomicU64::new(0);
        let id = SPAWNS.fetch_add(1, Ordering::SeqCst) + 1;
        // Set before the spawn: the helper's first events can come before `spawn` returns.
        self.helper_id.store(id, Ordering::SeqCst);
        let eng = Arc::clone(self);
        match Helper::spawn(opts, &cfg, move |event| eng.on_helper_event(id, event)) {
            Ok(h) => {
                if !backfill {
                    h.send("backfill off");
                }
                *self.helper.lock().expect("helper") = Some(h);
                let mut status = self.status.lock().expect("status");
                if status.phase == "idle" {
                    status.phase = "syncing".into();
                }
            }
            Err(err) => {
                self.helper_id.store(0, Ordering::SeqCst);
                eprintln!("katniss-paneld helper: {err}");
                self.status.lock().expect("status").last_error =
                    Some(format!("Can't start indexing: {err}"));
                self.status.lock().expect("status").phase = "error".into();
            }
        }
        self.helper_starting.store(false, Ordering::SeqCst);
        self.broadcast_status();
    }

    fn on_helper_event(self: &Arc<Self>, id: u64, event: Value) {
        let Some(kind) = event.get("event").and_then(Value::as_str) else {
            return;
        };
        if self.helper_id.load(Ordering::SeqCst) != id {
            // A helper that is no longer the current one. Before ids, its "exited" (which
            // always follows its "exit") forgot the helper started on that "exit": the new one
            // ran on unseen, and the next request started a second one beside it (two helpers
            // on one index, each stamping the other's files' attempts).
            if kind == "exited" {
                eprintln!("katniss-paneld: an earlier helper ended");
            }
            return;
        }
        let code = event.get("code").and_then(Value::as_bool).unwrap_or(false);
        match kind {
            "sync" => {
                let new = event.get("new").and_then(Value::as_u64).unwrap_or(0);
                if new > 0 {
                    // A code sync is the code pass's progress, never the main one's: it set
                    // main to 0/N, and nothing about the main index ever corrected it (the
                    // badge and bar sat at 0% while code was indexed).
                    // `upstream/Sources/DigUpApp/Engine.swift` handleCode "sync".
                    // A code sync no longer touches `status.code` either: it set it to 0/new on
                    // every save, mid-pass (the badge fell to 0 % and came back); the pass's own
                    // numbers come with `code_pass` and `file`.
                    let mut status = self.status.lock().expect("status");
                    status.phase = "indexing".into();
                    if !code {
                        status.main.total = new;
                        status.main.done = 0;
                    }
                } else {
                    self.status.lock().expect("status").phase = "syncing".into();
                }
                self.apply_counts(&event);
            }
            "file" => {
                let mut status = self.status.lock().expect("status");
                status.phase = "indexing".into();
                if code {
                    // The helper reads code only once the main index has nothing waiting:
                    // the main pass is over.
                    status.main = Default::default();
                    drop(status);
                    let field = |pass: &str, run: &str| {
                        event
                            .get(pass)
                            .or_else(|| event.get(run))
                            .and_then(Value::as_u64)
                            .unwrap_or(0)
                    };
                    self.code_pass_update(
                        field("pass_done", "done"),
                        field("pass_total", "total"),
                        event.get("path").and_then(Value::as_str),
                    );
                    status = self.status.lock().expect("status");
                } else {
                    status.main.done = event.get("done").and_then(Value::as_u64).unwrap_or(0);
                    status.main.total = event.get("total").and_then(Value::as_u64).unwrap_or(0);
                    status.main.current = event
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
                drop(status);
                reload_searcher(self, false);
            }
            "code_pass" => {
                self.status.lock().expect("status").phase = "indexing".into();
                self.code_pass_update(
                    event.get("done").and_then(Value::as_u64).unwrap_or(0),
                    event.get("total").and_then(Value::as_u64).unwrap_or(0),
                    None,
                );
            }
            "rest" => {
                self.status.lock().expect("status").phase = "finishing_long_files".into();
                reload_searcher(self, false);
            }
            "idle" => {
                self.sync_wanted.store(false, Ordering::SeqCst);
                *self.code_pass.lock().expect("code_pass") = None;
                {
                    let mut status = self.status.lock().expect("status");
                    status.phase = "idle".into();
                    status.main = Default::default();
                    status.code = Default::default();
                }
                self.apply_counts(&event);
                reload_searcher(self, true);
            }
            "waiting" => {
                self.status.lock().expect("status").phase = "waiting_for_model".into();
                self.apply_counts(&event);
            }
            "error" => {
                let msg = event
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("indexing error")
                    .to_string();
                let mut status = self.status.lock().expect("status");
                status.last_error = Some(msg);
                if event.get("fatal").and_then(Value::as_bool).unwrap_or(false) {
                    status.phase = "error".into();
                }
            }
            "reindex" => {
                let from = event.get("from").and_then(Value::as_str).unwrap_or("?");
                let to = event.get("to").and_then(Value::as_str).unwrap_or("?");
                eprintln!("katniss-paneld indexer: model or settings changed, reindexing (was: {from}; now: {to})");
            }
            "exit" => {
                // Its last word; the process ends next and "exited" (below) follows from the
                // reader thread. A restart waits for that, as upstream `helperExited` does: a
                // helper started now overlapped the one still closing.
                let mut status = self.status.lock().expect("status");
                if status.phase == "indexing"
                    || status.phase == "syncing"
                    || status.phase == "finishing_long_files"
                {
                    status.phase = "idle".into();
                }
            }
            "exited" => {
                self.helper_id.store(0, Ordering::SeqCst);
                *self.helper_ended.lock().expect("helper_ended") = Some(Instant::now());
                *self.code_pass.lock().expect("code_pass") = None;
                self.status.lock().expect("status").code = Default::default();
                *self.helper.lock().expect("helper") = None;
                // Must drop this before start_helper(); otherwise the next
                // spawn is skipped forever after the first helper exits.
                self.helper_starting.store(false, Ordering::SeqCst);
                {
                    let mut status = self.status.lock().expect("status");
                    if status.phase == "indexing"
                        || status.phase == "syncing"
                        || status.phase == "finishing_long_files"
                    {
                        status.phase = "idle".into();
                    }
                }
                reload_searcher(self, true);
                if self.sync_wanted.load(Ordering::SeqCst) && !self.paused.load(Ordering::SeqCst) {
                    self.start_helper();
                }
            }
            _ => {}
        }
        self.broadcast_status();
    }

    /// The code pass moved on: keep its numbers, and show them in `status.code` once it has had
    /// work for [`CODE_BADGE_AFTER`] (a status goes out then even if no event comes).
    fn code_pass_update(self: &Arc<Self>, done: u64, total: u64, current: Option<&str>) {
        let since = {
            let mut slot = self.code_pass.lock().expect("code_pass");
            let fresh = slot.is_none();
            let pass = slot.get_or_insert_with(|| CodePass {
                since: Instant::now(),
                done: 0,
                total: 0,
                current: None,
            });
            pass.done = pass.done.max(done);
            pass.total = total.max(pass.done);
            if let Some(path) = current {
                pass.current = Some(path.to_string());
            }
            fresh.then_some(pass.since)
        };
        self.show_code_pass();
        if let Some(since) = since {
            let eng = Arc::clone(self);
            thread::spawn(move || {
                thread::sleep(CODE_BADGE_AFTER);
                let same = eng
                    .code_pass
                    .lock()
                    .ok()
                    .is_some_and(|p| p.as_ref().is_some_and(|p| p.since == since));
                if same {
                    eng.show_code_pass();
                    eng.broadcast_status();
                }
            });
        }
    }

    /// `status.code` from the running code pass: its cumulative numbers while it has files left
    /// and has had them for [`CODE_BADGE_AFTER`], else nothing.
    fn show_code_pass(&self) {
        let pass = self.code_pass.lock().expect("code_pass").clone();
        let shown = match pass {
            Some(p) if p.done < p.total && p.since.elapsed() >= CODE_BADGE_AFTER => {
                katniss_panel_proto::status::Progress {
                    done: p.done,
                    total: p.total,
                    current: p.current,
                }
            }
            _ => Default::default(),
        };
        self.status.lock().expect("status").code = shown;
    }

    /// `status.counts`: searchable files per kind in both indexes (PROTOCOL §5).
    fn apply_counts(&self, _event: &Value) {
        let mut counts = katniss_panel_proto::status::Counts::default();
        let mut add = |by_kind: &std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, usize>,
        >| {
            for (kind, states) in by_kind {
                let n = states
                    .iter()
                    .filter(|(state, _)| state.as_str() == "done" || state.as_str() == "partial")
                    .map(|(_, n)| *n as u64)
                    .sum::<u64>();
                match kind.as_str() {
                    "screenshot" => counts.screenshots += n,
                    "image" => counts.images += n,
                    "pdf" | "doc" => counts.documents += n,
                    "video" => counts.video += n,
                    "audio" => counts.audio += n,
                    "code" => counts.code += n,
                    _ => {}
                }
            }
        };
        if let Ok(searcher) = self.searcher.lock() {
            if let Ok(c) = searcher.store.counts() {
                add(&c.by_kind_and_state);
            }
        }
        if let Ok(slot) = self.code_searcher.lock() {
            if let Some(c) = slot.as_ref().and_then(|s| s.store.counts().ok()) {
                add(&c.by_kind_and_state);
            }
        }
        self.status.lock().expect("status").counts = counts;
    }

    fn broadcast_status(&self) {
        let snap = self.status.lock().expect("status").clone();
        let mut v = serde_json::to_value(snap).unwrap_or(json!({}));
        if let Value::Object(map) = &mut v {
            map.insert("event".into(), json!("status"));
        }
        let mut subs = self.subscribers.lock().expect("subscribers");
        subs.retain(|out| !out.dead.load(Ordering::Relaxed));
        for out in subs.iter() {
            out.push_status(v.clone());
        }
    }

    fn embed_ahead(self: &Arc<Self>, text: String, code: bool) {
        self.touch();
        let key = QueryCache::key(&text, code);
        *self.newest_typed.lock().expect("typed") = Some(key.clone());
        let engine = Arc::clone(self);
        thread::spawn(move || {
            let newest = engine.newest_typed.lock().expect("typed").clone();
            if newest.as_deref() != Some(key.as_str()) {
                return;
            }
            let _ = query_vector(&engine, &text, code);
        });
    }

    fn release_idle_memory(&self) {
        if let Ok(mut searcher) = self.searcher.lock() {
            searcher.release_vectors();
            self.status.lock().expect("status").vectors_loaded = false;
        }
        if let Ok(mut slot) = self.code_searcher.lock() {
            if let Some(searcher) = slot.as_mut() {
                searcher.release_vectors();
            }
        }
        if let Ok(mut slot) = self.encoder.lock() {
            if let Some(mut enc) = slot.take() {
                enc.close();
            }
        }
        if !self.fake {
            self.status.lock().expect("status").worker = "down".into();
        }
        self.query_cache.clear();
    }

    fn enter_sleep(&self) {
        if let Some(helper) = self.helper.lock().expect("helper").as_ref() {
            helper.stop();
        }
        *self.watch.lock().expect("watch") = None;
        *self.code_watch.lock().expect("code_watch") = None;
    }

    fn leave_sleep(self: &Arc<Self>) {
        if self.onboarded() {
            start_watch(self);
            // The whole machine is waking at once (network, shell, GPU): the catch-up scan of the
            // folders waits half a minute instead of adding a CPU-bound walk to that moment.
            let eng = Arc::clone(self);
            thread::spawn(move || {
                thread::sleep(WAKE_SYNC_DELAY);
                if !eng.sleeping.load(Ordering::SeqCst) {
                    eng.request_sync();
                }
            });
        }
    }

    fn reload_config_file(&self) {
        match config_file::load(&self.config_path) {
            Ok(next) => {
                self.clip_watch.set_env(clip_env(&next));
                self.ext.set_disabled(next.disabled_extensions());
                *self.config.lock().expect("config") = next;
            }
            Err(err) => {
                self.status.lock().expect("status").last_error =
                    Some(format!("invalid config: {err}"));
            }
        }
    }
}

fn start_watch(engine: &Arc<Engine>) {
    let cfg = engine.config.lock().expect("config").clone();
    let roots: Vec<PathBuf> = cfg.roots.iter().map(|r| expand_tilde(r)).collect();
    let code_roots: Vec<PathBuf> = cfg.code_roots.iter().map(|r| expand_tilde(r)).collect();
    let poll: Vec<PathBuf> = roots
        .iter()
        .chain(code_roots.iter())
        .filter(|p| fs_kind::classify(p) != RootKind::Local)
        .cloned()
        .collect();
    let local: Vec<PathBuf> = roots
        .iter()
        .filter(|p| fs_kind::classify(p) == RootKind::Local)
        .cloned()
        .collect();
    if local.is_empty() {
        *engine.watch.lock().expect("watch") = None;
    } else {
        let eng = Arc::clone(engine);
        let walks = crawl_walks(&cfg.excluded_folders, false);
        match FolderWatch::start_scoped(local, DEBOUNCE, walks, move |_| {
            if !eng.paused.load(Ordering::SeqCst) && !eng.sleeping.load(Ordering::SeqCst) {
                eng.request_sync();
            }
        }) {
            Ok(watch) => *engine.watch.lock().expect("watch") = Some(watch),
            Err(err) => {
                eprintln!("katniss-paneld watcher: {err}");
                engine.overflow.store(true, Ordering::SeqCst);
            }
        }
    }
    let local_code: Vec<PathBuf> = code_roots
        .iter()
        .filter(|p| fs_kind::classify(p) == RootKind::Local)
        .cloned()
        .collect();
    if local_code.is_empty() {
        *engine.code_watch.lock().expect("code_watch") = None;
    } else {
        let eng = Arc::clone(engine);
        let walks = crawl_walks(&cfg.code_excluded, true);
        let quiet_eng = Arc::clone(engine);
        let settle = code_settle();
        let catch_up = code_catch_up();
        // Asked at each change. A running helper (its worker likely warm) takes the change after
        // the user's quiet; with none, a helper starts once the code has settled, and not sooner
        // than `CODE_CATCH_UP` after the last helper ended: a save every minute or two (a coding
        // agent at work) no longer starts a helper and loads the model for each one (275 helper
        // starts in a day on the live machine, 2026-11-26). The watcher's longest wait (10 min
        // from the first change) still applies.
        let quiet: crate::watcher::Quiet = Arc::new(move || {
            let user = quiet_eng
                .config
                .lock()
                .map(|c| c.code_quiet_seconds)
                .unwrap_or(2)
                .clamp(1, 600);
            let user = Duration::from_secs(user);
            if quiet_eng.helper_running() {
                return user;
            }
            let since_helper = quiet_eng
                .helper_ended
                .lock()
                .ok()
                .and_then(|t| *t)
                .map(|t| catch_up.saturating_sub(t.elapsed()))
                .unwrap_or_default();
            user.max(settle).max(since_helper)
        });
        match FolderWatch::start_code(local_code, quiet, CODE_LONGEST_WAIT, walks, move |_| {
            if !eng.paused.load(Ordering::SeqCst) && !eng.sleeping.load(Ordering::SeqCst) {
                eng.request_code_sync();
            }
        }) {
            Ok(watch) => *engine.code_watch.lock().expect("code_watch") = Some(watch),
            Err(err) => eprintln!("katniss-paneld code watcher: {err}"),
        }
    }
    if !poll.is_empty() {
        let eng = Arc::clone(engine);
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(30 * 60));
            if eng.onboarded() && !eng.paused.load(Ordering::SeqCst) {
                eng.request_sync();
            }
        });
    }
}

/// The folders the crawl walks, for the watcher (`Rules::walks_into`). Skipped folders are
/// matched as written and as real paths, as upstream `startWatching` does.
fn crawl_walks(excluded: &[String], code: bool) -> crate::watcher::Walks {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()));
    let mut skips: Vec<String> = Vec::new();
    for folder in excluded {
        let path = expand_tilde(folder).to_string_lossy().into_owned();
        let real = katniss_panel_core::folder_selection::real_path(&path);
        skips.push(path);
        if !skips.contains(&real) {
            skips.push(real);
        }
    }
    Arc::new(move |folder: &Path| Rules::walks_into(folder, &home, &skips, code))
}

fn start_config_watch(engine: &Arc<Engine>) {
    let path = engine.config_path.clone();
    let Some(parent) = path.parent().map(PathBuf::from) else {
        return;
    };
    if !parent.is_dir() {
        return;
    }
    let name = path.file_name().map(|s| s.to_os_string());
    let eng = Arc::clone(engine);
    // Only the config folder itself, not what is below it.
    let only_root: crate::watcher::Walks = Arc::new(|_| false);
    match FolderWatch::start_scoped(
        vec![parent],
        Duration::from_millis(400),
        only_root,
        move |paths| {
            if paths.iter().any(|p| {
                name.as_ref()
                    .is_some_and(|n| p.file_name() == Some(n.as_os_str()))
            }) {
                eng.reload_config_file();
            }
        },
    ) {
        Ok(watch) => *engine.config_watch.lock().expect("config_watch") = Some(watch),
        Err(err) => eprintln!("katniss-paneld config watch: {err}"),
    }
}

fn spawn_idle_reaper(engine: Arc<Engine>) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(200));
        if engine.idle_for() >= engine.encoder_idle() {
            engine.release_idle_memory();
        }
        let overflowed = engine.overflow.swap(false, Ordering::SeqCst)
            || engine
                .watch
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(FolderWatch::take_overflow))
                .unwrap_or(false)
            || engine
                .code_watch
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(FolderWatch::take_overflow))
                .unwrap_or(false);
        if overflowed {
            engine.request_sync();
        }
        let sleep = engine.sleeping.load(Ordering::SeqCst);
        let was = engine.was_sleeping.swap(sleep, Ordering::SeqCst);
        if sleep && !was {
            engine.enter_sleep();
        }
        if !sleep && was {
            engine.leave_sleep();
        }
        let on_battery = power::on_battery();
        let was_battery = engine.was_on_battery.swap(on_battery, Ordering::SeqCst);
        if was_battery != on_battery {
            // upstream/Sources/DigUpApp/Engine.swift setBackfillBlocker
            engine.apply_backfill_policy();
        }
    });
}

/// systemd counts time spent suspended against `WatchdogSec`, so every resume after more than 30 s
/// of sleep killed katniss-paneld (6 times between 2026-10-17 and 11-07, each in the second the laptop
/// woke). Before sleep the limit is raised to a year and pinged; after resume it is pinged and put
/// back. `logind::start` holds a delay lock so the first half runs before the system sleeps.
fn watchdog_for_sleep(going: bool) {
    for msg in watchdog_messages(going, std::env::var("WATCHDOG_USEC").ok().as_deref()) {
        sd_notify(&msg);
    }
    if going {
        // Let the manager read the datagrams before the delay lock goes.
        thread::sleep(Duration::from_millis(100));
    }
}

/// The notify messages for [`watchdog_for_sleep`]; `usec` is the unit's own `WATCHDOG_USEC`.
fn watchdog_messages(going: bool, usec: Option<&str>) -> Vec<String> {
    let Some(usec) = usec.and_then(|u| u.parse::<u64>().ok()).filter(|u| *u > 0) else {
        return Vec::new();
    };
    if going {
        let year = 365 * 24 * 3600 * 1_000_000u64;
        vec![format!("WATCHDOG_USEC={year}"), "WATCHDOG=1".into()]
    } else {
        vec!["WATCHDOG=1".into(), format!("WATCHDOG_USEC={usec}")]
    }
}

fn spawn_watchdog(engine: Arc<Engine>) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(10));
        sd_notify("WATCHDOG=1");
        let _ = engine.idle_for();
    });
}

fn estimate_path(path: PathBuf, code: bool) -> Value {
    let options = katniss_panel_core::IndexOptions {
        code,
        include_code: code,
        ..Default::default()
    };
    if !path.is_dir() {
        return json!({
            "path": path.display().to_string(),
            "files": 0,
            "by_kind": {},
            "est_seconds": 0,
            "est_bytes": 0,
            "skips": ["can't read it"],
        });
    }
    let report = katniss_panel_core::Crawler::crawl(std::slice::from_ref(&path), &options);
    let estimate = katniss_panel_core::Estimator::estimate(
        &report.candidates,
        &options,
        &katniss_panel_core::Costs::default(),
        report.directories,
    );
    let mut by_kind = serde_json::Map::new();
    for (kind, n) in estimate.files {
        by_kind.insert(kind.as_str().to_string(), json!(n));
    }
    json!({
        "path": path.display().to_string(),
        "files": report.candidates.len(),
        "by_kind": by_kind,
        "est_seconds": estimate.seconds,
        "est_bytes": estimate.bytes,
        "skips": report.skipped_folders.keys().cloned().collect::<Vec<String>>(),
        "directories": estimate.directories,
    })
}

fn model_status_json() -> Value {
    use katniss_panel_core::ModelFiles;
    let present = ModelFiles::complete();
    let mut bytes = 0u64;
    if let Ok(text) = ModelFiles::locate_text() {
        bytes += std::fs::metadata(text).map(|m| m.len()).unwrap_or(0);
    }
    if let Some(media) = ModelFiles::locate_media() {
        bytes += std::fs::metadata(media).map(|m| m.len()).unwrap_or(0);
    }
    json!({
        "present": present,
        "verified": present,
        "bytes": bytes,
        "total": ModelFiles::TOTAL_BYTES,
        "downloading": false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_without_vectors_keeps_prefix() {
        assert_eq!(search_plan(SearchMode::Keyword, true, false), (false, true));
        assert_eq!(search_plan(SearchMode::Hybrid, false, false), (false, true));
        assert_eq!(search_plan(SearchMode::Hybrid, false, true), (true, false));
        assert_eq!(search_plan(SearchMode::Hybrid, true, true), (true, true));
    }

    #[test]
    fn listen_fds_are_ours_follows_sd_listen_fds() {
        assert!(listen_fds_are_ours(Some("1"), Some("42"), 42));
        assert!(
            listen_fds_are_ours(Some("2"), None, 42),
            "no LISTEN_PID: accepted"
        );
        assert!(
            !listen_fds_are_ours(Some("1"), Some("41"), 42),
            "another process's"
        );
        assert!(
            !listen_fds_are_ours(Some("1"), Some("x"), 42),
            "unparseable pid"
        );
        assert!(!listen_fds_are_ours(Some("0"), Some("42"), 42));
        assert!(!listen_fds_are_ours(Some("x"), Some("42"), 42));
        assert!(!listen_fds_are_ours(None, Some("42"), 42));
    }

    #[test]
    fn sleep_raises_the_watchdog_and_resume_restores_it() {
        assert_eq!(
            watchdog_messages(true, Some("30000000")),
            ["WATCHDOG_USEC=31536000000000", "WATCHDOG=1"]
        );
        assert_eq!(
            watchdog_messages(false, Some("30000000")),
            ["WATCHDOG=1", "WATCHDOG_USEC=30000000"]
        );
        assert!(
            watchdog_messages(true, None).is_empty(),
            "no watchdog: nothing to do"
        );
        assert!(watchdog_messages(true, Some("0")).is_empty());
    }

    #[test]
    fn sd_notify_sends_datagram() {
        let path =
            std::env::temp_dir().join(format!("katniss-panel-notify-{}.sock", std::process::id()));
        let _ = fs::remove_file(&path);
        let sock = UnixDatagram::bind(&path).expect("bind notify sock");
        sock.set_read_timeout(Some(Duration::from_secs(2)))
            .expect("read timeout");
        let prev = std::env::var_os("NOTIFY_SOCKET");
        unsafe { std::env::set_var("NOTIFY_SOCKET", &path) };
        sd_notify("READY=1");
        match prev {
            Some(p) => unsafe { std::env::set_var("NOTIFY_SOCKET", p) },
            None => unsafe { std::env::remove_var("NOTIFY_SOCKET") },
        }
        let mut buf = [0u8; 32];
        let n = sock.recv(&mut buf).expect("recv READY");
        let _ = fs::remove_file(&path);
        assert_eq!(&buf[..n], b"READY=1");
    }
}
