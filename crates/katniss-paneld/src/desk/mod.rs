//! Phase 9 (`PHASE9-PLAN.md`): the Island, process monitor, system commands, timers and snippets;
//! Phase 10 (D35): Omarchy's menu.
//! The same code serves `katniss-paneld` and `katniss-paneld --mock`; what differs (state file, clipboard, the
//! commands it may run, where process samples come from) is the [`Host`].

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use katniss_panel_proto::{
    ErrorCode, IslandActivity, KillSignal, Op, PasteMode, ProcGroup, ProcSort,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

use crate::state::StateDb;

pub mod clock;
pub mod island;
pub mod menu;
pub mod procs;
pub mod snippets;
pub mod system;
pub mod timers;

/// A connection's outgoing lines, for events pushed to a subscriber. `id` is unique per
/// connection; `alive` turns false once it closed.
#[derive(Clone)]
pub struct Sink {
    pub id: u64,
    push: Arc<dyn Fn(String) + Send + Sync>,
    alive: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Sink {
    pub fn new(
        push: impl Fn(String) + Send + Sync + 'static,
        alive: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            push: Arc::new(push),
            alive: Arc::new(alive),
        }
    }

    pub fn send(&self, line: String) {
        (self.push)(line)
    }

    pub fn alive(&self) -> bool {
        (self.alive)()
    }
}

pub type OpResult = Result<Value, (ErrorCode, String)>;

/// What the desk needs from the daemon around it.
pub trait Host: Send + Sync {
    /// Runs `f` on `state.sqlite`, opening it on first use.
    fn with_state(
        &self,
        f: &mut dyn FnMut(&StateDb) -> Result<Value, katniss_panel_core::DbError>,
    ) -> Result<Value, String>;
    /// Puts `text` on the clipboard and, unless `copy_only`, sends the paste keystroke (D21).
    fn paste_text(&self, text: &str, copy_only: bool) -> Result<(), String>;
    /// Runs an allow-listed argv detached (system commands, keyboard unlock, notifications).
    fn spawn(&self, argv: &[String]) -> Result<(), String>;
    /// Runs an allow-listed argv and returns its stdout (toggle state probes, theme list).
    fn capture(&self, argv: &[String], timeout: Duration) -> Result<String, String>;
    /// `$HOME` (toggle flag files live under it).
    fn home(&self) -> PathBuf;
    /// Where `omarchy-*` scripts are scanned for.
    fn script_dirs(&self) -> Vec<PathBuf>;
    /// `$XDG_RUNTIME_DIR/panel/keyboard-lock.json`, if a lock is recorded.
    fn keylock_state(&self) -> Option<Value>;
    /// Process samples: `/proc`, or a fixture.
    fn proc_source(&self) -> Box<dyn procs::Source>;
    /// The clipboard's text, for `{clipboard}`.
    fn clipboard_text(&self) -> String;
    /// The `panel` binary (keyboard unlock).
    fn panel_exe(&self) -> String;
    /// `timer_sound` from `config.toml`.
    fn timer_sound(&self) -> bool;
    /// Whether `state.sqlite` exists yet: the desk never creates it just to look for timers.
    fn state_exists(&self) -> bool;
    /// Omarchy's menu files, merged in this order (D35): the shipped one, then the user's
    /// extension. Missing files are skipped.
    fn menu_files(&self) -> Vec<PathBuf>;
    /// Whether menu actions start inside `uwsm-app` (their own scope, not katniss-paneld's cgroup with
    /// its `MemoryHigh` and stop-kills-children).
    fn uwsm(&self) -> bool;
    /// A button on an activity the daemon itself posted outside the desk (the clipboard's
    /// sensitive-items question, D38). True when handled.
    fn island_button(&self, _activity_id: &str, _action: &str) -> bool {
        false
    }
}

/// Runs `f` on the state DB with a typed result (the host's interface speaks `Value`).
pub fn with_db<T: Serialize + DeserializeOwned>(
    host: &dyn Host,
    mut f: impl FnMut(&StateDb) -> Result<T, katniss_panel_core::DbError>,
) -> Result<T, String> {
    let v = host.with_state(&mut |db| {
        f(db).and_then(|t| {
            serde_json::to_value(t).map_err(|e| katniss_panel_core::DbError::new(e.to_string()))
        })
    })?;
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// `argv` with a deadline: stdout on success, killed (and an error) when it takes longer.
pub fn capture_command(argv: &[String], timeout: Duration) -> Result<String, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let (program, args) = argv.split_first().ok_or("empty command")?;
    let mut child = crate::session_env::apply(&mut Command::new(program))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => {
                let out = reader.join().unwrap_or_default();
                return if status.success() {
                    Ok(out)
                } else {
                    Err(format!("{program} exited with {status}"))
                };
            }
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} took longer than {timeout:?}"));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// One pass over `base`: the guard script, then each provider's script. A failed guard run keeps
/// the last complete answers (`guardProc.onExited`); the first failure leaves every row showing.
fn refresh_menu(host: &dyn Host, state: &Mutex<MenuState>, base: &menu::Menu) {
    let script = menu::guard_script(base);
    let guards = if script.is_empty() {
        Some(menu::Guards::default())
    } else {
        host.capture(
            &["bash".into(), "-lc".into(), script],
            Duration::from_secs(10),
        )
        .ok()
        .map(|out| menu::parse_guards(&out))
    };
    let mut provided = Vec::new();
    for id in &base.order {
        let Some(spec) = base.get(id).and_then(|e| menu::provider(&e.provider)) else {
            continue;
        };
        if let Ok(out) = host.capture(
            &["bash".into(), "-lc".into(), spec.script.into()],
            Duration::from_secs(5),
        ) {
            provided.push((id.clone(), menu::provider_rows(spec, id, &out)));
        }
    }
    let mut st = state.lock().expect("menu");
    match guards {
        Some(g) => st.guards = Some(g),
        None if st.guards.is_none() => st.guards = Some(menu::Guards::default()),
        None => {}
    }
    for (id, rows) in provided {
        st.provided.retain(|(m, _)| *m != id);
        st.provided.push((id, rows));
    }
    st.refreshing = false;
    st.refreshed = Some(Instant::now());
}

struct ProcSub {
    sink: Sink,
    interval: Duration,
    sort: ProcSort,
    group: ProcGroup,
    all_users: bool,
}

#[derive(Default)]
struct ProcMon {
    sampler: Option<procs::Sampler>,
    subs: Vec<ProcSub>,
    running: bool,
}

/// Omarchy's menu as last read and evaluated (D35). Guards and providers come from one
/// background pass (≈ 0.9 s on this machine); replies use the last answers meanwhile, as
/// Omarchy's menu does (`Menu.qml` `evaluateGuards`).
#[derive(Default)]
struct MenuState {
    stamps: Vec<(PathBuf, Option<std::time::SystemTime>)>,
    base: menu::Menu,
    guards: Option<menu::Guards>,
    /// Provider rows by the submenu they belong to.
    provided: Vec<(String, Vec<menu::Item>)>,
    refreshing: bool,
    refreshed: Option<Instant>,
}

/// A second `system_commands` this soon after a pass doesn't start another.
const MENU_REFRESH_GAP: Duration = Duration::from_secs(2);

/// Wakes the ticker early (a timer started, an activity with a TTL was posted).
type Wake = Arc<(Mutex<bool>, Condvar)>;

pub struct Desk {
    host: Arc<dyn Host>,
    pub island: island::Island,
    wake: Wake,
    procs: Arc<Mutex<ProcMon>>,
    scripts: Mutex<Option<(Instant, Vec<system::Script>)>>,
    themes: Mutex<Vec<String>>,
    menu: Arc<Mutex<MenuState>>,
    /// Some timer may be running, paused or freshly done; while false the ticker leaves the DB
    /// alone.
    timers_live: std::sync::atomic::AtomicBool,
}

const NOTIFY_GLYPH: &str = "\u{f051b}";
const ALARM: &str = "/usr/share/sounds/freedesktop/stereo/alarm-clock-elapsed.oga";

/// The links `open_url` opens: a browser's and mail's, and Obsidian's notes; nothing that runs a program or a file.
pub fn open_url_allowed(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "obsidian://"]
        .iter()
        .any(|p| lower.starts_with(p) && lower.len() > p.len())
        && !url.chars().any(|c| c.is_control() || c == ' ')
}

/// `panel autostart status` (`enabled`, `disabled`, `unavailable`, …) as `{on, state}`.
fn autostart_state(out: &str) -> Value {
    let state = out.trim().to_string();
    json!({"on": state.starts_with("enabled"), "state": state})
}

fn bad(msg: impl Into<String>) -> (ErrorCode, String) {
    (ErrorCode::BadRequest, msg.into())
}

fn io(msg: impl Into<String>) -> (ErrorCode, String) {
    (ErrorCode::Io, msg.into())
}

fn to_value<T: Serialize>(t: T) -> Value {
    serde_json::to_value(t).unwrap_or(Value::Null)
}

impl Desk {
    pub fn new(host: Arc<dyn Host>) -> Arc<Self> {
        let desk = Arc::new(Self {
            host,
            island: island::Island::default(),
            wake: Arc::new((Mutex::new(false), Condvar::new())),
            procs: Arc::new(Mutex::new(ProcMon::default())),
            scripts: Mutex::new(None),
            themes: Mutex::new(Vec::new()),
            menu: Arc::new(Mutex::new(MenuState::default())),
            timers_live: std::sync::atomic::AtomicBool::new(false),
        });
        desk.repost_keylock();
        desk.repost_timers();
        let weak = Arc::downgrade(&desk);
        let wake = Arc::clone(&desk.wake);
        std::thread::Builder::new()
            .name("desk-ticker".into())
            .spawn(move || ticker(weak, wake))
            .expect("desk ticker");
        desk
    }

    /// Capabilities this build serves, for `hello`.
    pub fn capabilities(&self) -> &'static [&'static str] {
        &[
            "island",
            // Her face on the Island (A17.12): the `voice` block and the `voice_level` topic.
            "island-voice",
            // Her console (A21): the `console` block on her activity.
            "island-console",
            "procs",
            "system",
            "timers",
            "snippets",
            "scriptable",
        ]
    }

    fn poke(&self) {
        let (lock, cv) = &*self.wake;
        *lock.lock().expect("wake") = true;
        cv.notify_all();
    }

    /// A keyboard lock that outlived a daemon restart gets its island back.
    fn repost_keylock(&self) {
        let Some(state) = self.host.keylock_state() else {
            return;
        };
        let until = state["until"].as_f64().unwrap_or(0.0);
        if until > clock::now() {
            self.island
                .post(keylock_activity(until, state["seconds"].as_f64()));
        }
    }

    /// Running, paused and recently finished timers are back on the island after a restart.
    fn repost_timers(&self) {
        if !self.host.state_exists() {
            return;
        }
        let now = clock::now();
        if let Ok(list) = timers::list(&*self.host, now) {
            self.set_timers_live(!list.is_empty());
            for t in list {
                self.island.post(timers::activity(&t, now));
            }
        }
    }

    fn set_timers_live(&self, live: bool) {
        self.timers_live
            .store(live, std::sync::atomic::Ordering::SeqCst);
    }

    fn timers_live(&self) -> bool {
        self.timers_live.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// One ticker pass: expired activities go, due timers fire.
    fn tick(&self) {
        self.island.prune();
        if !self.timers_live() {
            return;
        }
        let now = clock::now();
        match timers::due(&*self.host, now) {
            Ok(fired) => {
                for t in fired {
                    self.announce(&t, now);
                }
            }
            Err(e) => eprintln!("katniss-paneld: timers: {e}"),
        }
    }

    fn announce(&self, t: &katniss_panel_proto::Timer, now: f64) {
        self.island.post(timers::activity(t, now));
        let title = if t.label.is_empty() {
            "Timer done".to_string()
        } else {
            t.label.clone()
        };
        let body = if t.late {
            format!(
                "{} timer · finished while asleep",
                clock::countdown(t.total)
            )
        } else {
            format!("{} timer", clock::countdown(t.total))
        };
        let notify: Vec<String> = [
            "omarchy-notification-send",
            "-g",
            NOTIFY_GLYPH,
            "-u",
            "normal",
            &title,
            &body,
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        if self.host.spawn(&notify).is_err() {
            let _ = self.host.spawn(&[
                "notify-send".into(),
                "-a".into(),
                "Katniss".into(),
                title,
                body,
            ]);
        }
        if self.host.timer_sound() {
            let _ = self.host.spawn(&["pw-play".into(), ALARM.into()]);
        }
    }

    /// When the ticker should look again: the next TTL or timer end, at most 2 s ahead while a
    /// timer runs (the monotonic wait doesn't count a suspend; this bounds the catch-up after
    /// one), 60 s otherwise.
    fn next_wait(&self) -> Duration {
        let now = clock::now();
        let mut wait = Duration::from_secs(60);
        if let Some(t) = self.island.next_expiry() {
            wait = wait.min(t.saturating_duration_since(Instant::now()));
        }
        if let Some(end) = self
            .timers_live()
            .then(|| timers::next_end(&*self.host))
            .flatten()
        {
            let until = Duration::from_secs_f64((end - now).max(0.0));
            wait = wait.min(until).min(Duration::from_secs(2));
        }
        wait.max(Duration::from_millis(20))
    }

    fn post_timer(&self, t: &katniss_panel_proto::Timer) {
        self.set_timers_live(true);
        self.island.post(timers::activity(t, clock::now()));
        self.poke();
    }

    /// Handles one v3 op (`Op::is_v3`). `sink` is the caller's connection, for subscriptions.
    pub fn handle(&self, op: Op, sink: Sink) -> OpResult {
        let host = &*self.host;
        let now = clock::now();
        match op {
            Op::IslandPost { mut activity } => {
                validate_activity(&activity)?;
                if let Some(c) = activity.console.as_mut() {
                    normalize_console(c);
                }
                let ttl = activity.ttl.is_some();
                self.island.post(activity);
                if ttl {
                    self.poke();
                }
                Ok(json!({}))
            }
            Op::IslandDismiss { activity_id } => {
                if let Some(id) = timer_id(&activity_id) {
                    if let Ok(list) = timers::list(host, now) {
                        if list
                            .iter()
                            .any(|t| t.id == id && t.state == katniss_panel_proto::TimerState::Done)
                        {
                            let _ = timers::cancel(host, id);
                        }
                    }
                }
                Ok(json!({"dismissed": self.island.dismiss(&activity_id)}))
            }
            Op::IslandList => Ok(to_value(self.island.list())),
            Op::VoiceLevel { source, level, t } => {
                if !matches!(source.as_str(), "mic" | "speech") || !level.is_finite() {
                    return Err(bad(
                        "source is mic or speech, and level a number from 0 to 1",
                    ));
                }
                Ok(json!({"sent": self.island.level(&source, level, t)}))
            }
            Op::IslandAction {
                activity_id,
                action,
            } => self.island_action(&activity_id, &action),
            Op::ProcSubscribe {
                interval_ms,
                sort,
                group,
                all_users,
            } => {
                self.proc_subscribe(ProcSub {
                    sink,
                    interval: Duration::from_millis(u64::from(interval_ms.clamp(250, 10_000))),
                    sort,
                    group,
                    all_users,
                });
                Ok(json!({}))
            }
            Op::ProcUnsubscribe => {
                self.proc_forget(sink.id);
                Ok(json!({}))
            }
            Op::ProcDetail { pid } => self.proc_detail(pid),
            Op::ProcKill {
                pids,
                signal,
                confirm,
            } => self.proc_kill(&pids, signal, confirm.as_deref()),
            Op::SystemCommands => {
                let scripts = self.scripts();
                let (themes, current) = system::themes(host);
                *self.themes.lock().expect("themes") = themes.clone();
                let (menu, guards, ready) = self.menu_view();
                let rows = menu::rows(&menu, &guards, |a| {
                    system::curated_for_action(a).map(String::from)
                });
                self.menu_refresh();
                Ok(json!({
                    "commands": system::curated(host),
                    "omarchy": scripts.iter().map(system::script_json).collect::<Vec<_>>(),
                    "themes": themes,
                    "current_theme": current,
                    "menu": rows,
                    "menu_ready": ready,
                }))
            }
            Op::SystemRun { command_id } if command_id.starts_with("menu:") => {
                let id = &command_id["menu:".len()..];
                let (menu, guards, _) = self.menu_view();
                let action = menu::action_for(&menu, &guards, id)
                    .ok_or_else(|| (ErrorCode::NotFound, format!("no menu action {id}")))?;
                let mut argv: Vec<String> = Vec::new();
                if host.uwsm() {
                    argv.extend(["uwsm-app".into(), "--".into()]);
                }
                // `Util.execDetached`: `bash -lc <action>`.
                argv.extend(["bash".into(), "-lc".into(), action.to_string()]);
                host.spawn(&argv).map_err(io)?;
                // What it changed (a default, a toggle, a package) shows on the next open.
                self.menu.lock().expect("menu").refreshed = None;
                Ok(json!({}))
            }
            Op::SystemRun { command_id } => {
                let scripts = self.scripts();
                let mut themes = self.themes.lock().expect("themes").clone();
                if command_id.starts_with("theme:") && themes.is_empty() {
                    themes = system::themes(host).0;
                }
                match system::plan(&command_id, &scripts, &themes) {
                    system::Plan::Unknown => Err((
                        ErrorCode::NotFound,
                        format!("no system command {command_id}"),
                    )),
                    system::Plan::Run(argv, true) => {
                        host.capture(&argv, Duration::from_secs(4)).map_err(io)?;
                        Ok(json!({"state": system::state_after(host, &command_id)}))
                    }
                    system::Plan::Run(argv, false) => {
                        host.spawn(&argv).map_err(io)?;
                        Ok(json!({}))
                    }
                }
            }
            Op::TimerStart {
                text,
                seconds,
                label,
            } => {
                let (secs, label) = match (text, seconds) {
                    (_, Some(s)) => (s, label.unwrap_or_default()),
                    (Some(text), None) => {
                        let spec = timers::parse(&text, now, true)
                            .ok_or_else(|| bad(format!("“{text}” isn't a duration or a time")))?;
                        (spec.seconds, label.unwrap_or(spec.label))
                    }
                    (None, None) => return Err(bad("timer_start needs text or seconds")),
                };
                let t = timers::start(host, secs, &label, now).map_err(bad)?;
                self.post_timer(&t);
                // Wrapped: a timer's own `id` would collide with the reply envelope's.
                Ok(json!({"timer": t}))
            }
            Op::TimerParse { text } => Ok(json!({"spec": timers::parse(&text, now, false)})),
            Op::TimerList => {
                if !host.state_exists() {
                    return Ok(json!({"timers": []}));
                }
                let list = timers::list(host, now).map_err(io)?;
                self.set_timers_live(!list.is_empty());
                Ok(json!({"timers": list}))
            }
            Op::TimerPause { timer_id } => self.timer_change(timer_id, timers::Change::Pause),
            Op::TimerResume { timer_id } => self.timer_change(timer_id, timers::Change::Resume),
            Op::TimerAdd { timer_id, seconds } => {
                if !(seconds.is_finite() && seconds > 0.0) {
                    return Err(bad("add a positive number of seconds"));
                }
                self.timer_change(timer_id, timers::Change::Add(seconds))
            }
            Op::TimerCancel { timer_id } => {
                let gone = timers::cancel(host, timer_id).map_err(io)?;
                self.island.dismiss(&timers::activity_id(timer_id));
                self.poke();
                Ok(json!({"cancelled": gone}))
            }
            Op::SnippetQuery { text, limit } => {
                Ok(json!({"rows": snippets::query(host, &text, limit).map_err(io)?}))
            }
            Op::SnippetGet { snippet_id } => snippets::get(host, snippet_id)
                .map_err(io)?
                .map(|s| json!({"snippet": s}))
                .ok_or((ErrorCode::NotFound, format!("no snippet {snippet_id}"))),
            Op::SnippetSave { snippet } => snippets::save(host, snippet, now as i64)
                .map(|s| json!({"snippet": s}))
                .map_err(bad),
            Op::SnippetDelete { snippet_id } => {
                Ok(json!({"deleted": snippets::delete(host, snippet_id).map_err(io)?}))
            }
            Op::SnippetPaste {
                snippet_id,
                mode,
                args,
            } => {
                let s = snippets::get(host, snippet_id)
                    .map_err(io)?
                    .ok_or((ErrorCode::NotFound, format!("no snippet {snippet_id}")))?;
                let clip = || host.clipboard_text();
                let text = snippets::expand(&s.body, &args, &clip, now).map_err(bad)?;
                host.paste_text(&text, mode == PasteMode::Copy)
                    .map_err(io)?;
                let _ = snippets::mark_used(host, snippet_id, now as i64);
                Ok(json!({"text": text}))
            }
            Op::SnippetImport { path } => {
                let text =
                    std::fs::read_to_string(&path).map_err(|e| io(format!("{path}: {e}")))?;
                let (imported, skipped) = snippets::import(host, &text, now as i64).map_err(bad)?;
                Ok(json!({"imported": imported, "skipped": skipped}))
            }
            Op::SnippetExport { path } => {
                let text = snippets::export(host).map_err(io)?;
                let n = serde_json::from_str::<Vec<Value>>(&text)
                    .map(|v| v.len())
                    .unwrap_or(0);
                std::fs::write(&path, text).map_err(|e| io(format!("{path}: {e}")))?;
                Ok(json!({"exported": n}))
            }
            Op::OpenUrl { url } => {
                let url = url.trim();
                if !open_url_allowed(url) {
                    return Err(bad("only http, https, mailto and obsidian links open"));
                }
                host.spawn(&["xdg-open".to_string(), url.to_string()])
                    .map_err(io)?;
                Ok(json!({}))
            }
            Op::ProcList {
                text,
                sort,
                group,
                limit,
            } => Ok(self.proc_list(&text, sort, group, limit.clamp(1, 200))),
            Op::KeyboardLock { seconds } => {
                if seconds == 0 {
                    return Err(bad("lock for how long? seconds must be at least 1"));
                }
                let out = self.katniss_panel_cli(&["keyboard", "lock", &seconds.to_string()])?;
                self.repost_keylock();
                Ok(
                    json!({"lock": serde_json::from_str::<Value>(out.trim()).unwrap_or(Value::Null)}),
                )
            }
            Op::KeyboardUnlock => {
                let out = self.katniss_panel_cli(&["keyboard", "unlock"])?;
                Ok(serde_json::from_str(out.trim()).unwrap_or_else(|_| json!({})))
            }
            Op::KeyboardStatus => {
                let out = self.katniss_panel_cli(&["keyboard", "status"])?;
                Ok(
                    json!({"lock": serde_json::from_str::<Value>(out.trim()).unwrap_or(Value::Null)}),
                )
            }
            Op::AutostartGet => {
                let out = self.katniss_panel_cli(&["autostart", "status"])?;
                Ok(autostart_state(&out))
            }
            Op::AutostartSet { on } => {
                self.katniss_panel_cli(&["autostart", if on { "on" } else { "off" }])?;
                let out = self.katniss_panel_cli(&["autostart", "status"])?;
                Ok(autostart_state(&out))
            }
            other => Err((
                ErrorCode::UnknownOp,
                format!("{} is not a desk op", other.name()),
            )),
        }
    }

    /// Runs the `panel` CLI for what it already does safely (the keyboard lock schedules its own unlock first;
    /// autostart is `systemctl --user`), so the op and the CLI are one implementation.
    fn katniss_panel_cli(&self, args: &[&str]) -> Result<String, (ErrorCode, String)> {
        let mut argv = vec![self.host.panel_exe()];
        argv.extend(args.iter().map(|a| a.to_string()));
        self.host
            .capture(&argv, Duration::from_secs(15))
            .map_err(|e| io(format!("katniss-panel {}: {}", args.join(" "), e.trim())))
    }

    /// One look at the processes (`proc_list`): a second sample when the first had no rates yet, then the rows whose
    /// name or app id contains `text`.
    fn proc_list(&self, text: &str, sort: ProcSort, group: ProcGroup, limit: usize) -> Value {
        let needle = text.trim().to_lowercase();
        self.with_sampler(|s| {
            if s.samples < 2 {
                std::thread::sleep(Duration::from_millis(400));
                s.sample(true);
            }
            let rows: Vec<_> = s
                .rows(sort, group, false, 500)
                .into_iter()
                .filter(|r| {
                    needle.is_empty()
                        || r.name.to_lowercase().contains(&needle)
                        || r.app_id
                            .as_deref()
                            .is_some_and(|a| a.to_lowercase().contains(&needle))
                })
                .take(limit)
                .collect();
            json!({"rows": rows, "count": rows.len(), "totals": s.totals})
        })
    }

    fn timer_change(&self, id: i64, how: timers::Change) -> OpResult {
        let t = timers::change(&*self.host, id, how, clock::now()).map_err(bad)?;
        self.post_timer(&t);
        Ok(json!({"timer": t}))
    }

    fn island_action(&self, activity_id: &str, action: &str) -> OpResult {
        // Producers outside the daemon (`panel island post`) hear about their buttons.
        self.island.notify(json!({
            "event": "island_action", "activity_id": activity_id, "action": action,
        }));
        if self.host.island_button(activity_id, action) {
            self.island.dismiss(activity_id);
            return Ok(json!({}));
        }
        if activity_id == "keylock" && action == "unlock" {
            self.host
                .spawn(&[self.host.panel_exe(), "keyboard".into(), "unlock".into()])
                .map_err(io)?;
            self.island.dismiss("keylock");
            return Ok(json!({}));
        }
        if let Some(id) = timer_id(activity_id) {
            return match action {
                "pause" => self.timer_change(id, timers::Change::Pause),
                "resume" => self.timer_change(id, timers::Change::Resume),
                "add60" => self.timer_change(id, timers::Change::Add(60.0)),
                "add300" => self.timer_change(id, timers::Change::Add(300.0)),
                "cancel" | "dismiss" => {
                    let _ = timers::cancel(&*self.host, id);
                    self.island.dismiss(activity_id);
                    self.poke();
                    Ok(json!({}))
                }
                _ => Err(bad(format!("timers have no {action} button"))),
            };
        }
        if action == "dismiss" {
            self.island.dismiss(activity_id);
        }
        Ok(json!({}))
    }

    fn scripts(&self) -> Vec<system::Script> {
        let mut slot = self.scripts.lock().expect("scripts");
        if let Some((at, list)) = slot.as_ref() {
            if at.elapsed() < Duration::from_secs(60) {
                return list.clone();
            }
        }
        let list = system::scan(&self.host.script_dirs());
        *slot = Some((Instant::now(), list.clone()));
        list
    }

    /// The menu with its provider rows, the last guards, and whether they were evaluated yet. The
    /// files are read again when their mtimes changed (an extension edit, an Omarchy update).
    fn menu_view(&self) -> (menu::Menu, menu::Guards, bool) {
        let mut st = self.menu.lock().expect("menu");
        let stamps: Vec<_> = self
            .host
            .menu_files()
            .into_iter()
            .map(|p| {
                let m = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                (p, m)
            })
            .collect();
        if stamps != st.stamps {
            let sources: Vec<_> = stamps
                .iter()
                .filter(|(_, m)| m.is_some())
                .map(|(p, _)| menu::parse(&std::fs::read_to_string(p).unwrap_or_default()))
                .collect();
            st.base = menu::merge(&sources);
            st.stamps = stamps;
            st.refreshed = None;
        }
        let mut view = st.base.clone();
        for (menu_id, rows) in &st.provided {
            if view.get(menu_id).is_some() {
                view.swap_provider_rows(menu_id, rows.clone());
            }
        }
        let ready = st.guards.is_some();
        (view, st.guards.clone().unwrap_or_default(), ready)
    }

    /// Starts a guard + provider pass in the background unless one is running or just ran.
    fn menu_refresh(&self) {
        let base = {
            let mut st = self.menu.lock().expect("menu");
            if st.refreshing || st.refreshed.is_some_and(|t| t.elapsed() < MENU_REFRESH_GAP) {
                return;
            }
            st.refreshing = true;
            st.base.clone()
        };
        let host = Arc::clone(&self.host);
        let state = Arc::clone(&self.menu);
        let spawned = std::thread::Builder::new()
            .name("desk-menu".into())
            .spawn(move || refresh_menu(&*host, &state, &base));
        if spawned.is_err() {
            self.menu.lock().expect("menu").refreshing = false;
        }
    }

    fn proc_subscribe(&self, sub: ProcSub) {
        let start = {
            let mut mon = self.procs.lock().expect("procs");
            mon.subs
                .retain(|s| s.sink.id != sub.sink.id && s.sink.alive());
            mon.subs.push(sub);
            let start = !mon.running;
            mon.running = true;
            if mon.sampler.is_none() {
                mon.sampler = Some(procs::Sampler::new(self.host.proc_source()));
            }
            start
        };
        if start {
            let mon = Arc::clone(&self.procs);
            let pid = std::process::id() as i32;
            std::thread::Builder::new()
                .name("desk-procs".into())
                .spawn(move || proc_loop(mon, pid))
                .expect("proc sampler");
        }
    }

    fn proc_forget(&self, sink_id: u64) {
        self.procs
            .lock()
            .expect("procs")
            .subs
            .retain(|s| s.sink.id != sink_id);
    }

    /// The sampler with a sample under 2 s old (one taken now when there's none).
    fn with_sampler<T>(&self, f: impl FnOnce(&mut procs::Sampler) -> T) -> T {
        let mut mon = self.procs.lock().expect("procs");
        let fresh = mon.running;
        let sampler = mon
            .sampler
            .get_or_insert_with(|| procs::Sampler::new(self.host.proc_source()));
        if !fresh || sampler.last.is_empty() {
            sampler.sample(true);
        }
        f(sampler)
    }

    fn proc_detail(&self, pid: i32) -> OpResult {
        self.with_sampler(|s| {
            let mut d = s
                .source
                .detail(pid)
                .ok_or((ErrorCode::NotFound, format!("no process {pid}")))?;
            let app = s.raw(pid).map(procs::app_key);
            d["user"] = json!(s.raw(pid).map(|r| r.uid).map(|u| s.source.user_name(u)));
            d["engines"] = json!(s
                .engines(pid)
                .into_iter()
                .map(|(e, v)| json!({"engine": e, "busy": v}))
                .collect::<Vec<_>>());
            d["history"] = json!(s.history.get(&format!("pid:{pid}")));
            d["app_key"] = json!(app);
            d["app_history"] = json!(app.as_ref().and_then(|k| s.history.get(k)));
            d["protected"] = json!(s.raw(pid).map(|r| procs::protected(&r.comm)));
            Ok(d)
        })
    }

    fn proc_kill(&self, pids: &[i32], signal: KillSignal, confirm: Option<&str>) -> OpResult {
        let daemon = std::process::id() as i32;
        let alive = self.with_sampler(|s| {
            if let Some(why) = procs::kill_check(s, pids, confirm, daemon) {
                return Err((ErrorCode::NotAllowed, why));
            }
            let mut errors = Vec::new();
            for &pid in pids {
                if let Err(e) = s.source.kill(pid, signal) {
                    if s.source.alive(pid) {
                        errors.push(format!("{pid}: {e}"));
                    }
                }
            }
            if !errors.is_empty() && errors.len() == pids.len() {
                return Err(io(errors.join("; ")));
            }
            Ok(())
        });
        alive?;
        // Up to 500 ms for SIGTERM to land; the panel offers Force Quit for what's left.
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            let left: Vec<i32> = {
                let mut mon = self.procs.lock().expect("procs");
                match mon.sampler.as_mut() {
                    Some(s) => pids
                        .iter()
                        .copied()
                        .filter(|&p| s.source.alive(p))
                        .collect(),
                    None => Vec::new(),
                }
            };
            if left.is_empty() || Instant::now() >= deadline {
                return Ok(json!({"sent": pids.len(), "alive": left}));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The connection closed: drop its subscriptions.
    pub fn forget(&self, sink: &Sink) {
        self.island.forget(sink);
        self.proc_forget(sink.id);
    }
}

fn proc_loop(mon: Arc<Mutex<ProcMon>>, _daemon_pid: i32) {
    loop {
        let interval = {
            let mut m = mon.lock().expect("procs");
            m.subs.retain(|s| s.sink.alive());
            if m.subs.is_empty() {
                // Nothing runs while nobody looks (BENCHMARKS: zero cost when closed).
                m.running = false;
                m.sampler = None;
                return;
            }
            let all = m.subs.iter().any(|s| s.all_users);
            let ProcMon { sampler, subs, .. } = &mut *m;
            let Some(sampler) = sampler.as_mut() else {
                m.running = false;
                return;
            };
            sampler.sample(all);
            for s in subs.iter() {
                let rows = sampler.rows(s.sort, s.group, s.all_users, 200);
                s.sink.send(
                    json!({
                        "event": "proc",
                        "sort": s.sort,
                        "group": s.group,
                        "totals": sampler.totals,
                        "rows": rows,
                        "cost_ms": sampler.last_cost.as_secs_f64() * 1000.0,
                        "cpu_ms": sampler.last_cpu.as_secs_f64() * 1000.0,
                        "profile": sampler.source.profile(),
                    })
                    .to_string(),
                );
            }
            let every = subs
                .iter()
                .map(|s| s.interval)
                .min()
                .unwrap_or(Duration::from_secs(1));
            // The first pass has no rates (all 0 %): the second follows quickly.
            if sampler.samples < 2 {
                every.min(Duration::from_millis(300))
            } else {
                every
            }
        };
        std::thread::sleep(interval);
    }
}

fn ticker(desk: Weak<Desk>, wake: Wake) {
    loop {
        let wait = match desk.upgrade() {
            Some(d) => {
                d.tick();
                d.next_wait()
            }
            None => return,
        };
        let (lock, cv) = &*wake;
        let mut poked = lock.lock().expect("wake");
        if !*poked {
            poked = cv.wait_timeout(poked, wait).expect("wake wait").0;
        }
        *poked = false;
    }
}

fn timer_id(activity_id: &str) -> Option<i64> {
    activity_id.strip_prefix("timer:")?.parse().ok()
}

fn validate_activity(a: &IslandActivity) -> Result<(), (ErrorCode, String)> {
    if a.id.trim().is_empty() || a.id.len() > 64 {
        return Err(bad("an activity needs an id of 1 to 64 characters"));
    }
    if a.title.chars().count() > 120 || a.subtitle.as_deref().unwrap_or("").chars().count() > 200 {
        return Err(bad("title ≤ 120 and subtitle ≤ 200 characters"));
    }
    if a.actions.len() > 3 {
        return Err(bad("at most 3 buttons"));
    }
    if a.progress.is_some_and(|p| !(0.0..=1.0).contains(&p)) {
        return Err(bad("progress is 0 to 1"));
    }
    if let Some(v) = &a.voice {
        validate_voice(v)?;
    }
    if let Some(c) = &a.console {
        validate_console(c)?;
    }
    Ok(())
}

/// Her console's Markdown becomes the renderer's blocks here (one renderer, `blocks.rs`), so the QML draws blocks only.
fn normalize_console(c: &mut serde_json::Value) {
    let Some(turns) = c.get_mut("turns").and_then(serde_json::Value::as_array_mut) else {
        return;
    };
    for t in turns {
        let Some(blocks) = t
            .get_mut("blocks")
            .and_then(serde_json::Value::as_array_mut)
        else {
            continue;
        };
        let mut out = Vec::new();
        for b in blocks.drain(..) {
            if b["type"] == "markdown" {
                if let serde_json::Value::Array(a) =
                    crate::blocks::markdown_to_blocks(b["text"].as_str().unwrap_or(""))
                {
                    out.extend(a);
                }
            } else {
                out.push(b);
            }
        }
        *blocks = out;
    }
}

fn validate_console(c: &serde_json::Value) -> Result<(), (ErrorCode, String)> {
    if !c.is_object() {
        return Err(bad("console is an object"));
    }
    if c.to_string().len() > 256 * 1024 {
        return Err(bad("the console block is at most 256 KiB"));
    }
    let shape = c
        .get("shape")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("card");
    if !["pill", "face", "card", "console", "overview"].contains(&shape) {
        return Err(bad(
            "console.shape is pill, face, card, console or overview",
        ));
    }
    Ok(())
}

/// Her face's states, a closed set the panel draws (`island-voice`, PLAN A17.12).
pub const VOICE_STATES: &[&str] = &[
    "summoned",
    "listening",
    "heard",
    "working",
    "speaking",
    "asking",
    "confirm",
    "done",
    "error",
    // An announcement (A18.5): her face while she says news, then it folds.
    "news",
];

fn validate_voice(v: &serde_json::Value) -> Result<(), (ErrorCode, String)> {
    let state = v
        .get("state")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !VOICE_STATES.contains(&state) {
        return Err(bad(format!(
            "voice.state is one of {}",
            VOICE_STATES.join(", ")
        )));
    }
    if v.to_string().len() > 16 * 1024 {
        return Err(bad("the voice block is at most 16 KiB"));
    }
    let short = |k: &str, n: usize| {
        v.get(k)
            .and_then(serde_json::Value::as_array)
            .is_none_or(|a| a.len() <= n)
    };
    if !short("choices", 3) || !short("buttons", 3) || !short("steps", 6) || !short("tools", 6) {
        return Err(bad(
            "voice: at most 3 choices, 3 buttons, 6 steps and 6 tools",
        ));
    }
    Ok(())
}

/// The keyboard lock's island (D27 as amended by P-D29): a countdown and Unlock.
pub fn keylock_activity(until: f64, seconds: Option<f64>) -> IslandActivity {
    serde_json::from_value(json!({
        "id": "keylock", "icon": "lock", "title": "Keyboard locked",
        "subtitle": "The mouse still works", "ends_at": until, "total": seconds,
        "priority": 100, "actions": [{"id": "unlock", "label": "Unlock"}],
    }))
    .expect("keylock activity")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct TestHost {
        dir: PathBuf,
        state: Mutex<Option<StateDb>>,
        log: Mutex<Vec<String>>,
        keylock: Option<Value>,
    }

    impl TestHost {
        fn new(keylock: Option<Value>) -> Arc<Self> {
            let dir = std::env::temp_dir().join(format!(
                "katniss-panel-desk-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Arc::new(Self {
                dir,
                state: Mutex::new(None),
                log: Mutex::new(Vec::new()),
                keylock,
            })
        }
        fn logged(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
    }

    impl Host for TestHost {
        fn with_state(
            &self,
            f: &mut dyn FnMut(&StateDb) -> Result<Value, katniss_panel_core::DbError>,
        ) -> Result<Value, String> {
            let mut slot = self.state.lock().unwrap();
            if slot.is_none() {
                *slot = Some(StateDb::open(&self.dir).map_err(|e| e.to_string())?);
            }
            f(slot.as_ref().unwrap()).map_err(|e| e.to_string())
        }
        fn paste_text(&self, text: &str, copy_only: bool) -> Result<(), String> {
            self.log.lock().unwrap().push(format!(
                "{} {text}",
                if copy_only { "copy" } else { "paste" }
            ));
            Ok(())
        }
        fn spawn(&self, argv: &[String]) -> Result<(), String> {
            self.log.lock().unwrap().push(argv.join(" "));
            Ok(())
        }
        fn capture(&self, argv: &[String], _t: Duration) -> Result<String, String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("capture {}", argv.join(" ")));
            Ok(match argv[0].as_str() {
                "omarchy-theme-list" => "Catppuccin\nTokyo Night\n".into(),
                "omarchy-toggle-nightlight" => r#"{"enabled":true}"#.into(),
                // The menu's guard script, then the fonts provider.
                "bash" if argv[2].contains("__omarchy_pkgs") => {
                    "system.hibernate:w:0\nupdate.channel.stable:c:1\n".into()
                }
                "bash" if argv[2].contains("omarchy-font-list") => {
                    "Fira Code\tFira Code\tFira Code\nIosevka\tIosevka\tFira Code\n".into()
                }
                _ => String::new(),
            })
        }
        fn home(&self) -> PathBuf {
            self.dir.clone()
        }
        fn script_dirs(&self) -> Vec<PathBuf> {
            vec![self.dir.join("bin")]
        }
        fn menu_files(&self) -> Vec<PathBuf> {
            vec![self.dir.join("menu.jsonc"), self.dir.join("ext.jsonc")]
        }
        fn uwsm(&self) -> bool {
            true
        }
        fn keylock_state(&self) -> Option<Value> {
            self.keylock.clone()
        }
        fn proc_source(&self) -> Box<dyn procs::Source> {
            Box::<procs::Fake>::default()
        }
        fn clipboard_text(&self) -> String {
            "CLIP".into()
        }
        fn panel_exe(&self) -> String {
            "katniss-panel".into()
        }
        fn timer_sound(&self) -> bool {
            true
        }
        fn state_exists(&self) -> bool {
            self.dir.join("state.sqlite").exists()
        }
    }

    fn sink() -> (Sink, Arc<Mutex<Vec<Value>>>) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = Arc::clone(&got);
        (
            Sink::new(
                move |l| g.lock().unwrap().push(serde_json::from_str(&l).unwrap()),
                || true,
            ),
            got,
        )
    }

    fn op(v: Value) -> Op {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn her_face_is_validated_and_her_levels_reach_only_their_subscribers() {
        let host = TestHost::new(None);
        let desk = Desk::new(host.clone());
        let (island_sub, island_got) = sink();
        desk.island.subscribe(island_sub);
        let (s, _) = sink();
        let post = |voice: Value| {
            desk.handle(
                op(json!({"op": "island_post", "activity": {"id": "katniss.voice", "title": "Listening",
                    "priority": 80, "voice": voice}})),
                s.clone(),
            )
        };
        assert!(post(json!({"state": "listening", "text": "", "buttons": ["stop"]})).is_ok());
        assert!(
            post(json!({"state": "dancing"})).is_err(),
            "a state outside the closed set"
        );
        assert!(post(json!({"state": "asking", "choices": ["a", "b", "c", "d"]})).is_err());
        let shown = desk.island.list().activities;
        assert_eq!(shown[0].voice.as_ref().unwrap()["state"], "listening");
        // Levels go only to the level topic, 30 a second at most per source.
        let (lv, lv_got) = sink();
        desk.island.subscribe_levels(lv);
        let level = |src: &str, l: f64| {
            desk.handle(
                op(json!({"op": "voice_level", "source": src, "level": l, "t": 1.0})),
                s.clone(),
            )
            .unwrap()["sent"]
                .clone()
        };
        assert_eq!(level("mic", 0.5), json!(true));
        assert_eq!(level("mic", 0.6), json!(false), "coalesced");
        assert_eq!(level("speech", 2.0), json!(true), "another source; clamped");
        assert!(desk
            .handle(
                op(json!({"op": "voice_level", "source": "tv", "level": 0.1})),
                s.clone()
            )
            .is_err());
        let got = lv_got.lock().unwrap().clone();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0]["event"], "voice_level");
        assert_eq!(got[1]["level"], 1.0);
        assert!(island_got
            .lock()
            .unwrap()
            .iter()
            .all(|v| v["event"] != "voice_level"));
    }

    #[test]
    fn keylock_reposts_and_unlock_runs_panel() {
        let host = TestHost::new(Some(json!({"until": clock::now() + 60.0, "seconds": 60})));
        let desk = Desk::new(host.clone());
        assert_eq!(desk.island.list().activities[0].id, "keylock");
        let (s, _) = sink();
        desk.handle(
            op(json!({"op": "island_action", "activity_id": "keylock", "action": "unlock"})),
            s,
        )
        .unwrap();
        assert!(host
            .logged()
            .contains(&"katniss-panel keyboard unlock".to_string()));
        assert!(desk.island.list().activities.is_empty());
    }

    #[test]
    fn timer_fires_onto_the_island_with_sound_and_notification() {
        let host = TestHost::new(None);
        let desk = Desk::new(host.clone());
        let (s, got) = sink();
        desk.island.subscribe(s.clone());
        let t = desk
            .handle(
                op(json!({"op": "timer_start", "text": "1s tea"})),
                s.clone(),
            )
            .unwrap()["timer"]
            .clone();
        assert_eq!(t["label"], "tea");
        assert_eq!(
            desk.island.list().activities[0].id,
            format!("timer:{}", t["id"])
        );
        let fired = Instant::now();
        while Instant::now().duration_since(fired) < Duration::from_secs(3) {
            if desk
                .island
                .list()
                .activities
                .first()
                .is_some_and(|a| a.alert)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let ends = t["ends_at"].as_f64().unwrap();
        let a = &desk.island.list().activities[0];
        assert!(a.alert, "fired");
        assert!(clock::now() - ends < 0.5, "within 500 ms of its end");
        let log = host.logged();
        assert!(
            log.iter()
                .any(|l| l.starts_with("omarchy-notification-send")),
            "{log:?}"
        );
        assert!(log.iter().any(|l| l.starts_with("pw-play")), "{log:?}");
        assert!(got.lock().unwrap().len() >= 3);
        // Dismiss from the island removes the finished timer.
        desk.handle(
            op(json!({"op": "island_action", "activity_id": a.id, "action": "dismiss"})),
            s.clone(),
        )
        .unwrap();
        let list = desk.handle(op(json!({"op": "timer_list"})), s).unwrap();
        assert!(list["timers"].as_array().unwrap().is_empty());
    }

    #[test]
    fn timers_pause_resume_add_and_survive_a_new_desk() {
        let host = TestHost::new(None);
        let desk = Desk::new(host.clone());
        let (s, _) = sink();
        let t = desk
            .handle(
                op(json!({"op": "timer_start", "seconds": 120, "label": "x"})),
                s.clone(),
            )
            .unwrap()["timer"]
            .clone();
        let id = t["id"].as_i64().unwrap();
        let p = desk
            .handle(op(json!({"op": "timer_pause", "timer_id": id})), s.clone())
            .unwrap()["timer"]
            .clone();
        assert_eq!(p["state"], "paused");
        assert!(p.get("ends_at").is_none());
        let a = desk
            .handle(
                op(json!({"op": "timer_add", "timer_id": id, "seconds": 60})),
                s.clone(),
            )
            .unwrap()["timer"]
            .clone();
        assert!((a["left"].as_f64().unwrap() - 180.0).abs() < 1.0);
        let r = desk
            .handle(op(json!({"op": "timer_resume", "timer_id": id})), s.clone())
            .unwrap()["timer"]
            .clone();
        assert_eq!(r["state"], "running");
        // A restart: the row is still there and the island gets it back on the next start.
        drop(desk);
        let again = Desk::new(host.clone());
        let list = again.handle(op(json!({"op": "timer_list"})), s).unwrap();
        assert_eq!(list["timers"][0]["id"], id);
    }

    #[test]
    fn system_commands_are_ids_only() {
        let host = TestHost::new(None);
        std::fs::create_dir_all(host.dir.join("bin")).unwrap();
        std::fs::write(host.dir.join("bin/omarchy-hello"), "# omarchy:summary=Hi\n").unwrap();
        let desk = Desk::new(host.clone());
        let (s, _) = sink();
        let list = desk
            .handle(op(json!({"op": "system_commands"})), s.clone())
            .unwrap();
        let night = list["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "night-light")
            .unwrap();
        assert_eq!(night["state"], true);
        assert_eq!(list["omarchy"][0]["id"], "omarchy:omarchy-hello");
        assert_eq!(list["themes"][1], "Tokyo Night");
        let r = desk
            .handle(
                op(json!({"op": "system_run", "command_id": "night-light"})),
                s.clone(),
            )
            .unwrap();
        assert_eq!(r["state"], true);
        assert!(host
            .logged()
            .contains(&"capture omarchy-toggle-nightlight".to_string()));
        desk.handle(
            op(json!({"op": "system_run", "command_id": "lock-screen"})),
            s.clone(),
        )
        .unwrap();
        assert!(host.logged().contains(&"omarchy-system-lock".to_string()));
        let err = desk
            .handle(
                op(json!({"op": "system_run", "command_id": "rm -rf ~"})),
                s.clone(),
            )
            .unwrap_err();
        assert_eq!(err.0, ErrorCode::NotFound);
        desk.handle(
            op(json!({"op": "system_run", "command_id": "theme:Tokyo Night"})),
            s,
        )
        .unwrap();
        assert!(host
            .logged()
            .contains(&"omarchy-theme-set Tokyo Night".to_string()));
    }

    fn menu_rows(desk: &Desk, s: &Sink) -> Vec<Value> {
        desk.handle(op(json!({"op": "system_commands"})), s.clone())
            .unwrap()["menu"]
            .as_array()
            .unwrap()
            .clone()
    }

    #[test]
    fn omarchy_menu_rows_guards_and_runs() {
        let host = TestHost::new(None);
        std::fs::write(
            host.dir.join("menu.jsonc"),
            r#"{
  // shipped
  "install": {"label":"Install"},
  "install.aur": {"label":"AUR","action":"xdg-terminal-exec omarchy-pkg-aur-install"},
  "system": {"label":"System"},
  "system.lock": {"label":"Lock","action":"omarchy-system-lock"},
  "system.hibernate": {"label":"Hibernate","when":"omarchy-hibernation-available","action":"systemctl hibernate"},
  "style": {"label":"Style"},
  "style.font": {"label":"Font","provider":"fonts"},
  "update": {"label":"Update"},
  "update.channel": {"label":"Channel"},
  "update.channel.stable": {"label":"Stable","checked":"true","action":"omarchy-channel-set stable"},
}"#,
        )
        .unwrap();
        let desk = Desk::new(host.clone());
        let (s, _) = sink();
        let first = desk
            .handle(op(json!({"op": "system_commands"})), s.clone())
            .unwrap();
        // Before the first pass every row shows, unchecked.
        assert_eq!(first["menu_ready"], false);
        let ids = |rows: &[Value]| -> Vec<String> {
            rows.iter()
                .map(|r| r["id"].as_str().unwrap().to_string())
                .collect()
        };
        assert!(ids(first["menu"].as_array().unwrap()).contains(&"system.hibernate".into()));
        let deadline = Instant::now() + Duration::from_secs(5);
        while desk.menu.lock().unwrap().refreshing || desk.menu.lock().unwrap().guards.is_none() {
            assert!(Instant::now() < deadline, "menu pass never finished");
            std::thread::sleep(Duration::from_millis(10));
        }
        let rows = menu_rows(&desk, &s);
        let got = ids(&rows);
        assert!(!got.contains(&"system.hibernate".into()), "{got:?}");
        assert!(
            got.contains(&"style.font.iosevka".into()),
            "provider rows: {got:?}"
        );
        let stable = rows
            .iter()
            .find(|r| r["id"] == "update.channel.stable")
            .unwrap();
        assert_eq!(
            (stable["label"].as_str(), stable["checked"].as_bool()),
            (Some("Stable"), Some(true))
        );
        assert_eq!(stable["path"], "Update › Channel › Stable");
        let lock = rows.iter().find(|r| r["id"] == "system.lock").unwrap();
        assert_eq!(lock["dup_of"], "lock-screen");
        assert!(rows.iter().all(|r| r.get("action").is_none()));

        desk.handle(
            op(json!({"op": "system_run", "command_id": "menu:install.aur"})),
            s.clone(),
        )
        .unwrap();
        assert!(host.logged().contains(
            &"uwsm-app -- bash -lc xdg-terminal-exec omarchy-pkg-aur-install".to_string()
        ));
        desk.handle(
            op(json!({"op": "system_run", "command_id": "menu:style.font.iosevka"})),
            s.clone(),
        )
        .unwrap();
        assert!(host
            .logged()
            .contains(&"uwsm-app -- bash -lc omarchy-font-set 'Iosevka'".to_string()));
        for bad in [
            "menu:install",
            "menu:system.hibernate",
            "menu:rm -rf ~",
            "menu:",
        ] {
            let err = desk
                .handle(
                    op(json!({"op": "system_run", "command_id": bad})),
                    s.clone(),
                )
                .unwrap_err();
            assert_eq!(err.0, ErrorCode::NotFound, "{bad}");
        }

        // An extension edit is read on the next request.
        std::fs::write(
            host.dir.join("ext.jsonc"),
            r#"{"install.aur": {"label":"AUR Package","action":"true"}}"#,
        )
        .unwrap();
        let rows = menu_rows(&desk, &s);
        let aur = rows.iter().find(|r| r["id"] == "install.aur").unwrap();
        assert_eq!(aur["label"], "AUR Package");
    }

    #[test]
    fn snippets_save_query_paste_import_export() {
        let host = TestHost::new(None);
        let desk = Desk::new(host.clone());
        let (s, _) = sink();
        let saved = desk
            .handle(
                op(
                    json!({"op": "snippet_save", "snippet": {"name": "Signature", "keyword": ";sig",
                    "body": "Best, {argument:who}\n{clipboard}"}}),
                ),
                s.clone(),
            )
            .unwrap()["snippet"]
            .clone();
        assert_eq!(saved["arguments"], json!(["who"]));
        let id = saved["id"].as_i64().unwrap();
        let dup = desk.handle(
            op(json!({"op": "snippet_save", "snippet": {"name": "Other", "keyword": ";SIG", "body": "x"}})),
            s.clone(),
        );
        assert!(dup.unwrap_err().1.contains("already uses"));
        let q = desk
            .handle(
                op(json!({"op": "snippet_query", "text": ";sig"})),
                s.clone(),
            )
            .unwrap();
        assert_eq!(q["rows"][0]["id"], id);
        let q = desk
            .handle(
                op(json!({"op": "snippet_query", "text": "best"})),
                s.clone(),
            )
            .unwrap();
        assert_eq!(q["rows"][0]["id"], id);
        let missing = desk.handle(
            op(json!({"op": "snippet_paste", "snippet_id": id})),
            s.clone(),
        );
        assert_eq!(missing.unwrap_err().1, "needs who");
        let pasted = desk
            .handle(
                op(json!({"op": "snippet_paste", "snippet_id": id, "args": {"who": "Ana"}})),
                s.clone(),
            )
            .unwrap();
        assert_eq!(pasted["text"], "Best, Ana\nCLIP");
        assert!(host.logged().contains(&"paste Best, Ana\nCLIP".to_string()));
        let file = host.dir.join("raycast.json");
        std::fs::write(
            &file,
            r#"[{"name":"Addr","text":"1 Main St","keyword":"!addr"},{"name":"Signature","text":"Best, {argument:who}\n{clipboard}","keyword":";sig"}]"#,
        )
        .unwrap();
        let imp = desk
            .handle(op(json!({"op": "snippet_import", "path": file})), s.clone())
            .unwrap();
        assert_eq!(
            (imp["imported"].as_u64(), imp["skipped"].as_u64()),
            (Some(1), Some(1))
        );
        let out = host.dir.join("out.json");
        let exp = desk
            .handle(op(json!({"op": "snippet_export", "path": out})), s.clone())
            .unwrap();
        assert_eq!(exp["exported"], 2);
        let back: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert!(back
            .iter()
            .any(|v| v["keyword"] == "!addr" && v["text"] == "1 Main St"));
        assert_eq!(
            desk.handle(op(json!({"op": "snippet_delete", "snippet_id": id})), s)
                .unwrap()["deleted"],
            true
        );
    }

    #[test]
    fn proc_subscribe_streams_and_kill_follows_policy() {
        let host = TestHost::new(None);
        let desk = Desk::new(host.clone());
        let (s, got) = sink();
        desk.handle(
            op(json!({"op": "proc_subscribe", "interval_ms": 250, "sort": "cpu", "group": "pid"})),
            s.clone(),
        )
        .unwrap();
        let t0 = Instant::now();
        while got.lock().unwrap().len() < 2 && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let last = got.lock().unwrap().last().cloned().unwrap();
        assert_eq!(last["event"], "proc");
        assert_eq!(last["rows"][0]["name"], "yes");
        let refused = desk
            .handle(
                op(json!({"op": "proc_kill", "pids": [1300], "signal": "term"})),
                s.clone(),
            )
            .unwrap_err();
        assert_eq!(refused.0, ErrorCode::NotAllowed);
        let killed = desk
            .handle(
                op(json!({"op": "proc_kill", "pids": [1100], "signal": "term"})),
                s.clone(),
            )
            .unwrap();
        assert_eq!(killed["alive"], json!([]));
        let d = desk
            .handle(op(json!({"op": "proc_detail", "pid": 1200})), s.clone())
            .unwrap();
        assert_eq!(d["engines"][0]["engine"], "ccs");
        desk.handle(op(json!({"op": "proc_unsubscribe"})), s)
            .unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(
            !desk.procs.lock().unwrap().running,
            "the sampler stops with no one watching"
        );
    }
}

#[cfg(test)]
mod scriptable_tests {
    use super::*;

    #[test]
    fn open_url_opens_links_and_nothing_that_runs() {
        for ok in [
            "https://github.com/o/r/pull/1",
            "http://localhost:3000",
            "mailto:a@b.example",
            "obsidian://open?vault=V&file=x",
            "HTTPS://EXAMPLE.COM",
        ] {
            assert!(open_url_allowed(ok), "{ok}");
        }
        for no in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://",
            "/usr/bin/sh",
            "https://x.com/a b",
            "https://x.com/\n--arg",
            "ssh://host",
        ] {
            assert!(!open_url_allowed(no), "{no}");
        }
    }

    #[test]
    fn autostart_reads_the_cli_status() {
        assert_eq!(
            autostart_state("enabled\n"),
            json!({"on": true, "state": "enabled"})
        );
        assert_eq!(
            autostart_state("disabled"),
            json!({"on": false, "state": "disabled"})
        );
        assert_eq!(
            autostart_state("unavailable"),
            json!({"on": false, "state": "unavailable"})
        );
    }
}
