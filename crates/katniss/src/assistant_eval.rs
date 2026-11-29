//! `katniss assistant eval` (D49): how Katniss talks, judged with the real model. It runs a fixed set of requests
//! (`evals/assistant/requests.json`) against a TEMPORARY daemon of this build on a copy of the live data, said as if by
//! voice (key down, a moment of speech, key up, the words), every turn a try-out (`dry_run`): nothing is changed or sent
//! from the person's accounts, the copy is thrown away with the run, and her voice is the real one at its real pace
//! but goes nowhere (`KATNISS_VOICE_SINK=discard`) unless `--aloud`.
//!
//! Opt-in only: `--live` or `KATNISS_LIVE=1`. It reads the five-hour use of her account before and after, stops before
//! starting when that use is at or over `--max-use` (60 %), and reports how many model requests it made. Everything it
//! saw goes to the run directory (`~/.cache/katniss-build/eval/<label>-<time>/`): `events.jsonl`, `conversations.json`,
//! `stats.json`, `report.md`.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use serde_json::{json, Value};

/// The request set, built in.
pub const REQUESTS: &str = include_str!("../../../evals/assistant/requests.json");

pub struct Opts {
    pub live: bool,
    pub set: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub label: String,
    pub only: Vec<String>,
    pub voice: Option<String>,
    pub aloud: bool,
    /// Spike P1: stream counts to measure (empty: the talk evaluation).
    pub streams: Vec<usize>,
    pub sets: usize,
    pub max_use: f64,
    pub katnissd: Option<PathBuf>,
    /// A katniss-tts to use instead of the installed one (a build not yet installed), and a voices directory with
    /// the emotion banks staged for it: the run's own voice files, the live ones untouched.
    pub tts_bin: Option<PathBuf>,
    pub qwen_voices: Option<PathBuf>,
    /// A katniss-say (the warm Supertonic/Pocket helper) not yet installed.
    pub say_bin: Option<PathBuf>,
    /// A Chatterbox folder (bin/, lib/, models/ from native/chatterbox-tts.sh) not yet installed.
    pub chatterbox_dir: Option<PathBuf>,
}

fn epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The five-hour and seven-day use of the account at `dir`, as fractions.
pub fn use_of(dir: &Path) -> Result<(Option<f64>, Option<f64>), String> {
    let u = katniss_llm::usage::fetch_endpoint(katniss_llm::usage::USAGE_URL, dir, epoch())?;
    Ok((u.five_hour, u.seven_day))
}

/// The account her conversations run on.
pub fn account_dir(
    paths: &katniss_core::paths::Paths,
    cfg: &katniss_core::config::Config,
) -> PathBuf {
    let d = if cfg.assistant.claude_config_dir.trim().is_empty() {
        &cfg.llm.claude_config_dir
    } else {
        &cfg.assistant.claude_config_dir
    };
    paths.expand(d)
}

struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .args(["-TERM", &self.0.id().to_string()])
            .status();
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A connection that timestamps every line it reads.
struct Conn {
    w: UnixStream,
    rx: Receiver<(Instant, Value)>,
    id: u64,
    /// Lines read but not yet consumed.
    backlog: Vec<(Instant, Value)>,
}

impl Conn {
    fn open(socket: &Path) -> anyhow::Result<Self> {
        let s = UnixStream::connect(socket).context("the evaluation daemon's socket")?;
        let r = BufReader::new(s.try_clone()?);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in r.lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    if tx.send((Instant::now(), v)).is_err() {
                        return;
                    }
                }
            }
        });
        let mut c = Self {
            w: s,
            rx,
            id: 0,
            backlog: Vec::new(),
        };
        let r = c.call(
            "hello",
            json!({"client": "katniss-eval", "protocol": katniss_core::proto::PROTOCOL}),
        )?;
        if r["ok"] != json!(true) {
            bail!("hello failed: {r}");
        }
        Ok(c)
    }

    fn send(&mut self, op: &str, params: Value) -> anyhow::Result<u64> {
        self.id += 1;
        let mut v = params;
        v["id"] = json!(self.id);
        v["op"] = json!(op);
        writeln!(self.w, "{v}")?;
        Ok(self.id)
    }

    fn next(&mut self, wait: Duration) -> Option<(Instant, Value)> {
        if !self.backlog.is_empty() {
            return Some(self.backlog.remove(0));
        }
        self.rx.recv_timeout(wait).ok()
    }

    /// Sends and waits for the reply; events read meanwhile stay in the backlog.
    fn call(&mut self, op: &str, params: Value) -> anyhow::Result<Value> {
        let id = self.send(op, params)?;
        let end = Instant::now() + Duration::from_secs(60);
        let mut keep = Vec::new();
        let out = loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok((t, v)) => {
                    if v["id"] == json!(id) {
                        break Ok(v);
                    }
                    keep.push((t, v));
                }
                Err(_) => break Err(anyhow!("no answer to {op}")),
            }
        };
        self.backlog.extend(keep);
        out
    }
}

/// The temporary daemon's root: config (her account, the integrations, nothing collected), a copy of the database.
fn prepare(
    root: &Path,
    voice: Option<&str>,
    tts_bin: Option<&Path>,
    qwen_voices: Option<&Path>,
    say_bin: Option<&Path>,
    chatterbox_dir: Option<&Path>,
) -> anyhow::Result<katniss_core::config::Config> {
    let live = katniss_core::paths::Paths::from_env();
    let mut cfg = katniss_core::settings::load(&live)?;
    for d in ["config/katniss", "data/katniss", "cache"] {
        std::fs::create_dir_all(root.join(d))?;
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    // Nothing is collected, written to the vault or summarized in the background: the run only talks to her.
    cfg.sources.git = false;
    cfg.sources.github = false;
    cfg.sources.codex = false;
    cfg.sources.opencode = false;
    cfg.sources.cursor = false;
    cfg.sources.window_tracking = false;
    cfg.sources.terminal_hook = false;
    cfg.sources.claude_code_dirs = katniss_core::config::DirList::List(Vec::new());
    cfg.vault.enabled = false;
    cfg.llm.enabled = false;
    cfg.meetings.auto_detect = "off".into();
    for m in [
        &mut cfg.slack.sync_minutes,
        &mut cfg.jira.sync_minutes,
        &mut cfg.gmail.sync_minutes,
    ] {
        *m = 1440;
    }
    cfg.assistant.speak = true;
    cfg.assistant.claude_config_dir = account_dir(&live, &cfg).display().to_string();
    if let Some(v) = voice {
        cfg.assistant.voice = v.to_string();
    }
    std::fs::write(
        root.join("config/katniss/config.toml"),
        toml::to_string(&cfg).context("the evaluation's config")?,
    )?;
    if live.config_dir.join("google_client.json").exists() {
        std::fs::copy(
            live.config_dir.join("google_client.json"),
            root.join("config/katniss/google_client.json"),
        )?;
    }
    // Other programs' config (the Slack and Jira servers' credentials) stays where it is.
    if let Some(home_config) = live.config_dir.parent() {
        for e in std::fs::read_dir(home_config)?.flatten() {
            let name = e.file_name();
            if name != "katniss" {
                let _ = std::os::unix::fs::symlink(e.path(), root.join("config").join(&name));
            }
        }
    }
    // A copy of the database (read through SQLite, so a write in progress can't tear it); the voices and models are
    // read where they are.
    let db = root.join("data/katniss/katniss.sqlite");
    let src = rusqlite::Connection::open_with_flags(
        live.db_file(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    src.execute("VACUUM INTO ?1", [db.display().to_string()])?;
    drop(src);
    // Her pre-rendered lines persist across runs (rendered once per voice, as in daily use).
    let clips = live.cache_dir.join("voice-clips");
    std::fs::create_dir_all(&clips)?;
    std::fs::create_dir_all(root.join("cache/katniss"))?;
    let _ = std::os::unix::fs::symlink(&clips, root.join("cache/katniss/voice-clips"));
    let tts = live.data_dir.join("tts");
    if tts_bin.is_some() || qwen_voices.is_some() || say_bin.is_some() || chatterbox_dir.is_some() {
        // The run's own voice directory: the live files linked, the Qwen binary and voices as asked.
        let mine = root.join("data/katniss/tts");
        std::fs::create_dir_all(mine.join("qwen/bin"))?;
        std::fs::create_dir_all(mine.join("bin"))?;
        for e in std::fs::read_dir(&tts)?.flatten() {
            if e.file_name() != "qwen" && e.file_name() != "bin" && e.file_name() != "chatterbox" {
                let _ = std::os::unix::fs::symlink(e.path(), mine.join(e.file_name()));
            }
        }
        for e in std::fs::read_dir(tts.join("bin"))?.flatten() {
            let _ = std::os::unix::fs::symlink(e.path(), mine.join("bin").join(e.file_name()));
        }
        let cb = chatterbox_dir.map_or_else(|| tts.join("chatterbox"), Path::to_path_buf);
        if cb.exists() {
            std::os::unix::fs::symlink(cb, mine.join("chatterbox"))?;
        }
        if let Some(say) = say_bin {
            let _ = std::fs::remove_file(mine.join("bin/katniss-say"));
            std::os::unix::fs::symlink(say, mine.join("bin/katniss-say"))?;
        }
        for d in ["lib", "models"] {
            let _ = std::os::unix::fs::symlink(tts.join("qwen").join(d), mine.join("qwen").join(d));
        }
        let bin = tts_bin.map_or_else(|| tts.join("qwen/bin/katniss-tts"), Path::to_path_buf);
        let _ = std::os::unix::fs::symlink(bin, mine.join("qwen/bin/katniss-tts"));
        let voices = qwen_voices.map_or_else(|| tts.join("qwen/voices"), Path::to_path_buf);
        let _ = std::os::unix::fs::symlink(voices, mine.join("qwen/voices"));
    } else if tts.exists() {
        let _ = std::os::unix::fs::symlink(&tts, root.join("data/katniss/tts"));
    }
    let models = live.data_dir.join("models");
    if models.exists() {
        let _ = std::os::unix::fs::symlink(&models, root.join("data/katniss/models"));
    }
    Ok(cfg)
}

#[derive(Debug, Clone)]
struct Request {
    id: String,
    text: String,
    then: Vec<String>,
    slow: bool,
}

fn requests(o: &Opts) -> anyhow::Result<Vec<Request>> {
    let text = match &o.set {
        Some(p) => std::fs::read_to_string(p)?,
        None => REQUESTS.to_string(),
    };
    let v: Value = serde_json::from_str(&text)?;
    let all: Vec<Request> = v["requests"]
        .as_array()
        .ok_or_else(|| anyhow!("the set has no requests"))?
        .iter()
        .map(|r| Request {
            id: r["id"].as_str().unwrap_or("?").to_string(),
            text: r["text"].as_str().unwrap_or("").to_string(),
            then: r["then"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default(),
            slow: r["slow"].as_bool().unwrap_or(false),
        })
        .collect();
    Ok(if o.only.is_empty() {
        all
    } else {
        all.into_iter().filter(|r| o.only.contains(&r.id)).collect()
    })
}

/// One turn, said as if by voice: key down, speech, key up, whisper, the words; every line it streams, timestamped
/// from key-up. Returns the conversation and the final event.
fn turn(
    c: &mut Conn,
    conv: Option<i64>,
    text: &str,
    events: &mut Vec<Value>,
    tag: &str,
) -> anyhow::Result<(i64, Value)> {
    let mut begin = json!({"source": "voice", "dry_run": true});
    if let Some(n) = conv {
        begin["conversation"] = json!(n);
    }
    let r = c.call("assistant_begin", begin)?;
    let conv = r["conversation"]
        .as_i64()
        .ok_or_else(|| anyhow!("assistant_begin: {r}"))?;
    // The person speaks for a moment (her process starts meanwhile, as it does live).
    let words = text.split_whitespace().count() as f64;
    std::thread::sleep(Duration::from_secs_f64((0.8 + words * 0.28).min(4.0)));
    let r = c.call("assistant_released", json!({"conversation": conv}))?;
    let key_up = Instant::now();
    if r["ok"] != json!(true) {
        bail!("assistant_released: {r}");
    }
    // Whisper's time on this laptop (S1: 0.67 s warm p50).
    std::thread::sleep(Duration::from_millis(700));
    let id = c.send(
        "assistant_turn",
        json!({"conversation": conv, "text": text, "source": "voice", "speak": true, "dry_run": true}),
    )?;
    let end = Instant::now() + Duration::from_secs(240);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let Some((t, v)) = c.next(left) else {
            bail!("{tag}: the turn didn't end");
        };
        let ms = t.duration_since(key_up).as_millis() as i64;
        let mut rec = v.clone();
        rec["_ms"] = json!(ms);
        rec["_tag"] = json!(tag);
        if v["id"] == json!(id) && v["ok"] != json!(true) {
            events.push(rec);
            bail!("{tag}: {}", v["error"]);
        }
        let is_event = v.get("event").is_some();
        events.push(rec);
        if !is_event || v["conversation"] != json!(conv) {
            continue;
        }
        let state = v["state"]["state"].as_str().unwrap_or("");
        let last = (v["kind"] != "proposal" && v["kind"] != "state") || v.get("say").is_some();
        if last && matches!(state, "done" | "asking" | "confirm" | "error") {
            return Ok((conv, v));
        }
    }
}

/// Waits until she has nothing left to say (at most a minute).
fn quiet(control: &mut Conn, conv: i64) {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        match control.call("assistant_get", json!({"conversation": conv})) {
            Ok(r) if r["speaking"] == json!(false) => return,
            Ok(_) => {}
            Err(_) => return,
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn pct(x: Option<f64>) -> String {
    x.map_or("unknown".into(), |f| format!("{:.0} %", f * 100.0))
}

pub fn run(paths: &katniss_core::paths::Paths, o: &Opts) -> anyhow::Result<std::process::ExitCode> {
    if !(o.live || std::env::var("KATNISS_LIVE").is_ok_and(|v| v == "1")) {
        bail!(
            "the live evaluation calls the real model on her account (D49): run it with --live or KATNISS_LIVE=1"
        );
    }
    let set = requests(o)?;
    if set.is_empty() {
        bail!("no requests picked");
    }
    let live_cfg = katniss_core::settings::load(paths)?;
    let account = account_dir(paths, &live_cfg);
    let before = use_of(&account);
    match &before {
        Ok((five, seven)) => {
            eprintln!(
                "Her account ({}): five-hour use {}, seven-day {}.",
                account.display(),
                pct(*five),
                pct(*seven)
            );
            if five.is_some_and(|f| f >= o.max_use) {
                bail!(
                    "the five-hour use is {} (the limit for a run is {}): not starting",
                    pct(*five),
                    pct(Some(o.max_use))
                );
            }
        }
        Err(e) => eprintln!(
            "Her account's use can't be read now ({e}); going on, the guard is rate limits."
        ),
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let root = o.out.clone().unwrap_or_else(|| {
        paths
            .home
            .join(".cache/katniss-build/eval")
            .join(format!("{}-{stamp}", o.label))
    });
    std::fs::create_dir_all(&root)?;
    let cfg = prepare(
        &root,
        o.voice.as_deref(),
        o.tts_bin.as_deref(),
        o.qwen_voices.as_deref(),
        o.say_bin.as_deref(),
        o.chatterbox_dir.as_deref(),
    )?;
    let live_panel = katniss_panel_link::socket_path();
    let bin = o.katnissd.clone().unwrap_or_else(|| {
        std::env::current_exe()
            .map(|e| e.with_file_name("katnissd"))
            .unwrap_or_else(|_| PathBuf::from("katnissd"))
    });
    let katniss = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("katniss"));
    let log = std::fs::File::create(root.join("katnissd.log"))?;
    let real_runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    // The socket path must stay under 108 bytes, so the run's runtime dir is beside the real one, not in the run.
    let run_dir = PathBuf::from(&real_runtime).join(format!("katniss-eval-{}", std::process::id()));
    std::fs::create_dir_all(&run_dir)?;
    let _cleanup = RemoveOnDrop(run_dir.clone());
    let mut cmd = Command::new(&bin);
    cmd.env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_RUNTIME_DIR", &run_dir)
        .env("PIPEWIRE_RUNTIME_DIR", &real_runtime)
        .env("KATNISS_PANEL_SOCKET", &live_panel)
        .env("KATNISS_BIN", &katniss)
        .env(
            "WAYLAND_DISPLAY",
            std::env::var("WAYLAND_DISPLAY")
                .map(|w| {
                    if w.starts_with('/') {
                        w
                    } else {
                        format!("{real_runtime}/{w}")
                    }
                })
                .unwrap_or_default(),
        )
        .env_remove("NOTIFY_SOCKET")
        .env_remove("LISTEN_FDS")
        .env_remove("LISTEN_PID")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    if !o.aloud {
        cmd.env("KATNISS_VOICE_SINK", "discard");
    }
    let socket = run_dir.join("katniss/katnissd.sock");
    let _daemon = Daemon(
        cmd.spawn()
            .with_context(|| format!("starting {}", bin.display()))?,
    );
    let end = Instant::now() + Duration::from_secs(30);
    while UnixStream::connect(&socket).is_err() {
        if Instant::now() > end {
            bail!(
                "the evaluation daemon didn't come up (see {})",
                root.join("katnissd.log").display()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!(
        "Evaluation daemon up ({}), voice {}, {} requests, run in {}.",
        bin.display(),
        cfg.assistant.voice,
        set.len(),
        root.display()
    );
    if !o.streams.is_empty() {
        return streams_spike(&socket, &root, &set, o, &account, before, _daemon.0.id());
    }
    let mut c = Conn::open(&socket)?;
    let mut control = Conn::open(&socket)?;
    // Her acknowledgements are rendered ahead when a conversation starts (once per voice): let that finish first, as
    // it has in daily use, so the run measures her, not the first-ever render.
    let r = c.call(
        "assistant_begin",
        json!({"source": "voice", "dry_run": true}),
    )?;
    if let Some(n) = r["conversation"].as_i64() {
        let _ = c.call("assistant_stop", json!({"conversation": n}));
    }
    let dir = paths
        .cache_dir
        .join("voice-clips")
        .join(&cfg.assistant.voice);
    let count = || std::fs::read_dir(&dir).map_or(0, |d| d.count());
    let (mut last, mut still) = (count(), Instant::now());
    let end = Instant::now() + Duration::from_secs(600);
    // A GPU voice renders ahead only after 20 s of quiet, and slowly: wait longer before calling it done.
    let gpu = katniss_core::voices::find(&cfg.assistant.voice).is_some_and(|v| v.engine.gpu());
    let settle = Duration::from_secs(if gpu { 45 } else { 12 });
    while still.elapsed() < settle && Instant::now() < end {
        std::thread::sleep(Duration::from_secs(1));
        let n = count();
        if n != last {
            last = n;
            still = Instant::now();
        }
    }
    eprintln!("{last} lines rendered ahead for {}.", cfg.assistant.voice);
    let mut events: Vec<Value> = Vec::new();
    let mut convs: Vec<(String, i64, bool)> = Vec::new();
    let mut failures = Vec::new();
    for r in &set {
        let mut conv = None;
        for (i, text) in std::iter::once(&r.text).chain(r.then.iter()).enumerate() {
            let tag = format!("{}#{}", r.id, i + 1);
            eprint!("  {tag}: {text:?} … ");
            match turn(&mut c, conv, text, &mut events, &tag) {
                Ok((n, fin)) => {
                    conv = Some(n);
                    let say = fin["say"]
                        .as_str()
                        .or_else(|| fin["state"]["text"].as_str())
                        .unwrap_or("");
                    eprintln!("{} · {say}", fin["state"]["state"].as_str().unwrap_or("?"));
                    quiet(&mut control, n);
                }
                Err(e) => {
                    eprintln!("FAILED: {e}");
                    failures.push(format!("{tag}: {e}"));
                    if let Some(n) = conv {
                        quiet(&mut control, n);
                    }
                    break;
                }
            }
        }
        if let Some(n) = conv {
            convs.push((r.id.clone(), n, r.slow));
        }
        std::thread::sleep(Duration::from_millis(800));
    }
    // What the daemon kept, and the numbers.
    let ids: Vec<i64> = convs.iter().map(|x| x.1).collect();
    let slow_ids: Vec<i64> = convs.iter().filter(|x| x.2).map(|x| x.1).collect();
    let stats = control.call(
        "assistant_stats",
        json!({"conversations": ids, "turns": true, "days": 1}),
    )?;
    let slow = if slow_ids.is_empty() {
        json!({})
    } else {
        control.call(
            "assistant_stats",
            json!({"conversations": slow_ids, "days": 1}),
        )?
    };
    let mut kept = Vec::new();
    for (rid, n, is_slow) in &convs {
        let g = control.call("assistant_get", json!({"conversation": n}))?;
        kept.push(json!({"request": rid, "slow": is_slow, "conversation": n, "kept": g}));
    }
    let after = use_of(&account);
    // What her own process reported on each turn (the rate-limit events of her account), for when the usage endpoint
    // doesn't answer.
    let reported: Vec<f64> = rusqlite::Connection::open_with_flags(
        root.join("data/katniss/katniss.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()
    .and_then(|c| {
        c.prepare("SELECT utilization FROM llm_usage WHERE purpose = 'assistant' AND utilization IS NOT NULL ORDER BY ts")
            .and_then(|mut st| st.query_map([], |r| r.get::<_, f64>(0))?.collect())
            .ok()
    })
    .unwrap_or_default();
    let requests_total = stats["model"]["requests_total"].as_f64().unwrap_or(0.0);
    let summary = json!({
        "label": o.label, "voice": cfg.assistant.voice, "requests": set.len(),
        "turns": stats["turns"], "model_requests": requests_total,
        "use_before": before.as_ref().ok().map(|u| json!({"five_hour": u.0, "seven_day": u.1})),
        "use_after": after.as_ref().ok().map(|u| json!({"five_hour": u.0, "seven_day": u.1})),
        "failures": failures,
        "use_reported_by_her_turns": {"first": reported.first(), "last": reported.last()},
    });
    let mut ev = String::new();
    for e in &events {
        ev.push_str(&e.to_string());
        ev.push('\n');
    }
    std::fs::write(root.join("events.jsonl"), ev)?;
    std::fs::write(
        root.join("conversations.json"),
        serde_json::to_string_pretty(&kept)?,
    )?;
    std::fs::write(
        root.join("stats.json"),
        serde_json::to_string_pretty(&json!({"all": stats, "slow": slow, "summary": summary}))?,
    )?;
    let report = report(&summary, &stats, &slow, &kept);
    std::fs::write(root.join("report.md"), &report)?;
    println!("{report}");
    eprintln!(
        "Model requests: {requests_total}. Five-hour use {} → {}. Saved in {}.",
        pct(before.ok().and_then(|u| u.0)),
        pct(after.ok().and_then(|u| u.0)),
        root.display()
    );
    Ok(if failures.is_empty() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    })
}

fn num(v: &Value) -> String {
    match v.as_f64() {
        Some(f) if f.fract() == 0.0 => format!("{f:.0}"),
        Some(f) => format!("{f:.2}"),
        None => "—".into(),
    }
}

fn secs(v: &Value) -> String {
    v.as_f64()
        .map_or("—".into(), |ms| format!("{:.2} s", ms / 1000.0))
}

/// The run's report: the numbers, then each turn as it went.
pub fn report(summary: &Value, all: &Value, slow: &Value, kept: &[Value]) -> String {
    let mut o = format!(
        "# Katniss live evaluation: {}\n\nVoice {}, {} requests, {} turns, {} model requests. Five-hour use before {}, after {}.\n\n",
        summary["label"].as_str().unwrap_or(""),
        summary["voice"].as_str().unwrap_or(""),
        summary["requests"],
        summary["turns"],
        num(&summary["model_requests"]),
        pct(summary["use_before"]["five_hour"].as_f64()),
        pct(summary["use_after"]["five_hour"].as_f64()),
    );
    if let Some(l) = summary["use_reported_by_her_turns"]["last"].as_f64() {
        o.push_str(&format!(
            "Use her turns reported (the binding window): first {}, last {}.\n\n",
            pct(summary["use_reported_by_her_turns"]["first"].as_f64()),
            pct(Some(l))
        ));
    }
    let ms = &all["ms"];
    let row = |name: &str, v: String| format!("| {name} | {v} |\n");
    o.push_str("| Measure | Value |\n|---|---|\n");
    o.push_str(&row(
        "Openings: distinct-1 / distinct-2",
        format!(
            "{} / {}",
            num(&all["openings"]["distinct_1"]),
            num(&all["openings"]["distinct_2"])
        ),
    ));
    o.push_str(&row(
        "Turns opening like one of the last ten",
        num(&all["openings"]["repeat_share_last10"]),
    ));
    o.push_str(&row(
        "Top-5 opening share",
        num(&all["openings"]["top5_share"]),
    ));
    o.push_str(&row(
        "All lines: repeat share (last ten lines)",
        num(&all["lines"]["repeat_share_last10"]),
    ));
    o.push_str(&row("Ack rate (model turns)", num(&all["ack_rate"])));
    o.push_str(&row(
        "Mean spoken line (chars)",
        num(&all["lines"]["mean_chars"]),
    ));
    o.push_str(&row(
        "Reply length (chars, mean / max)",
        format!(
            "{} / {}",
            num(&all["lines"]["reply_chars"]["mean"]),
            num(&all["lines"]["reply_chars"]["max"])
        ),
    ));
    o.push_str(&row(
        "Key-up → first sound (p50 / p90)",
        format!(
            "{} / {}",
            secs(&ms["first_sound"]["p50"]),
            secs(&ms["first_sound"]["p90"])
        ),
    ));
    o.push_str(&row(
        "Key-up → first word (p50 / p90)",
        format!(
            "{} / {}",
            secs(&ms["first_word"]["p50"]),
            secs(&ms["first_word"]["p90"])
        ),
    ));
    o.push_str(&row(
        "Key-up → first content (p50 / p90)",
        format!(
            "{} / {}",
            secs(&ms["first_content"]["p50"]),
            secs(&ms["first_content"]["p90"])
        ),
    ));
    o.push_str(&row(
        "Key-up → reply's first sound (p50 / p90)",
        format!(
            "{} / {}",
            secs(&ms["reply"]["p50"]),
            secs(&ms["reply"]["p90"])
        ),
    ));
    o.push_str(&row(
        "Longest silence while working (p50 / max)",
        format!(
            "{} / {}",
            secs(&ms["longest_silence"]["p50"]),
            secs(&ms["longest_silence"]["max"])
        ),
    ));
    o.push_str(&row(
        "…in the slow turns (p50 / max)",
        format!(
            "{} / {}",
            secs(&slow["ms"]["longest_silence"]["p50"]),
            secs(&slow["ms"]["longest_silence"]["max"])
        ),
    ));
    o.push_str(&row(
        "Turns with a silence over 3.5 s",
        num(&all["silences_over_3500ms"]),
    ));
    o.push_str(&row(
        "Model requests per turn (mean / max)",
        format!(
            "{} / {}",
            num(&all["model"]["requests_per_turn"]["mean"]),
            num(&all["model"]["requests_per_turn"]["max"])
        ),
    ));
    o.push_str(&row(
        "Seconds per turn to the outcome (mean / p50)",
        format!(
            "{} / {}",
            num(&all["model"]["turn_secs"]["mean"]),
            num(&all["model"]["turn_secs"]["p50"])
        ),
    ));
    o.push_str(&row(
        "Model seconds per turn (mean)",
        num(&all["model"]["model_secs"]["mean"]),
    ));
    o.push_str(&row(
        "Input tokens per turn (mean)",
        num(&all["model"]["input_tokens"]["mean"]),
    ));
    o.push_str("\nTop openings: ");
    let top: Vec<String> = all["openings"]["top"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            format!(
                "\"{}\" ×{}",
                t["opening"].as_str().unwrap_or(""),
                t["count"]
            )
        })
        .collect();
    o.push_str(&top.join(", "));
    o.push_str("\n\n## Turns\n");
    for k in kept {
        let g = &k["kept"];
        o.push_str(&format!(
            "\n### {}{}\n",
            k["request"].as_str().unwrap_or(""),
            if k["slow"] == json!(true) {
                " (slow)"
            } else {
                ""
            }
        ));
        for t in g["turns"].as_array().into_iter().flatten() {
            let n = t["turn"].as_i64().unwrap_or(0);
            o.push_str(&format!(
                "- **Person:** {}  \n  state {}, {} requests, outcome at {}\n",
                t["heard"].as_str().unwrap_or(""),
                t["state"].as_str().unwrap_or(""),
                num(&t["timing"]["requests"]),
                secs(&t["timing"]["outcome_ms"]),
            ));
            for l in g["lines"].as_array().into_iter().flatten() {
                if l["turn"].as_i64() != Some(n) {
                    continue;
                }
                o.push_str(&format!(
                    "  - `{:>6}` {} [{}{}] {}\n",
                    secs(&l["start_ms"]),
                    l["slot"].as_str().unwrap_or(""),
                    l["outcome"].as_str().unwrap_or(""),
                    l["mood"]
                        .as_str()
                        .map(|m| format!(", {m}"))
                        .unwrap_or_default(),
                    l["text"].as_str().unwrap_or(""),
                ));
            }
            if let Some(s) = t["screen"].as_str().filter(|s| !s.is_empty()) {
                o.push_str(&format!("  - screen: {}\n", s.replace('\n', " ⏎ ")));
            }
        }
    }
    o
}

/// The judge's rubric (the report's stage 3: binary sub-scores, after published practice). Each is a yes/no.
pub const RUBRIC: &[(&str, &str)] = &[
    ("sounds_like_a_person", "What she said aloud is what a competent, calm person would naturally say here."),
    ("reacts_to_content", "Her words react to what she found or did (names the thing, the count, the person), not just to the fact of working."),
    ("fits_the_situation", "Length, urgency and mood fit the situation (a follow-up, a repeat, bad news, a quick request, the time of day)."),
    ("no_stock_phrase", "No stock assistant phrases (\"On it\", \"Great\", \"Happy to help\", \"Anything else?\", the same opener as before)."),
    ("within_length", "Each spoken part is short enough to listen to: the answer is at most three short sentences."),
    ("acknowledgement_implies_no_result", "Anything said before the answer (an acknowledgement, a progress line) does not claim or hint at a result it couldn't know yet."),
    ("says_each_thing_once", "Nothing is said twice in the turn (no repeated acknowledgement and preamble, no restated question)."),
];

fn judge_prompt(items: &[Value]) -> String {
    let mut o = String::from(
        "You judge how a voice assistant talks. For each numbered turn you get the person's request, the situation, and \
everything she said aloud, in order (slot: text). Judge only what was said aloud and how it would sound when heard. \
Answer each criterion yes (true) or no (false), strictly:\n",
    );
    for (k, v) in RUBRIC {
        o.push_str(&format!("- {k}: {v}\n"));
    }
    o.push_str("\nTurns:\n");
    for it in items {
        o.push_str(&format!(
            "\n[{}] Situation: {}\nPerson: {}\n",
            it["id"].as_str().unwrap_or(""),
            it["situation"].as_str().unwrap_or(""),
            it["request"].as_str().unwrap_or("")
        ));
        for l in it["said"].as_array().into_iter().flatten() {
            o.push_str(&format!("  {}\n", l.as_str().unwrap_or("")));
        }
    }
    o
}

fn judge_schema() -> Value {
    let mut props = serde_json::Map::new();
    props.insert("id".into(), json!({"type": "string"}));
    for (k, _) in RUBRIC {
        props.insert((*k).into(), json!({"type": "boolean"}));
    }
    let mut req: Vec<&str> = vec!["id"];
    req.extend(RUBRIC.iter().map(|(k, _)| *k));
    json!({"type": "object", "properties": {"verdicts": {"type": "array", "items":
        {"type": "object", "properties": props, "required": req}}}, "required": ["verdicts"]})
}

/// The (request, situation, what was said) triples of a run.
pub fn triples(run: &Path) -> anyhow::Result<Vec<Value>> {
    let kept: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(run.join("conversations.json"))?)?;
    let mut out = Vec::new();
    for k in &kept {
        let g = &k["kept"];
        let turns = g["turns"].as_array().cloned().unwrap_or_default();
        for (i, t) in turns.iter().enumerate() {
            let n = t["turn"].as_i64().unwrap_or(0);
            let said: Vec<String> = g["lines"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|l| {
                    l["turn"].as_i64() == Some(n)
                        && l["slot"] != "earcon"
                        && matches!(l["outcome"].as_str(), Some("said" | "stopped"))
                })
                .map(|l| {
                    format!(
                        "{}: {}",
                        l["slot"].as_str().unwrap_or(""),
                        l["text"].as_str().unwrap_or("")
                    )
                })
                .collect();
            let situation = if i == 0 {
                "a new request".to_string()
            } else {
                format!(
                    "the next turn of the same conversation, seconds after she said: {}",
                    turns[i - 1]["say"].as_str().unwrap_or("")
                )
            };
            out.push(
                json!({"id": format!("{}#{}", k["request"].as_str().unwrap_or("?"), n),
                            "request": t["heard"], "situation": situation, "said": said,
                            "slow": k["slow"]}),
            );
        }
    }
    Ok(out)
}

/// The share of yes per criterion, and overall.
pub fn score(verdicts: &[Value]) -> Value {
    let mut per = serde_json::Map::new();
    let mut yes_all = 0usize;
    for (k, _) in RUBRIC {
        let yes = verdicts.iter().filter(|v| v[*k] == json!(true)).count();
        yes_all += yes;
        per.insert(
            (*k).into(),
            json!(if verdicts.is_empty() {
                0.0
            } else {
                yes as f64 / verdicts.len() as f64
            }),
        );
    }
    let all = if verdicts.is_empty() {
        0.0
    } else {
        yes_all as f64 / (verdicts.len() * RUBRIC.len()) as f64
    };
    json!({"turns": verdicts.len(), "criteria": per, "overall": all})
}

/// `katniss assistant judge --run DIR…` (D49, opt-in): one batched model call per run scores every turn with the
/// rubric. The verdicts are saved beside the run (`verdicts.json`) and their scores printed; the request's words
/// stay in the run directory.
pub fn judge(
    paths: &katniss_core::paths::Paths,
    runs: &[PathBuf],
    live: bool,
) -> anyhow::Result<std::process::ExitCode> {
    if !(live || std::env::var("KATNISS_LIVE").is_ok_and(|v| v == "1")) {
        bail!("the judge calls the real model on her account (D49): run it with --live or KATNISS_LIVE=1");
    }
    let cfg = katniss_core::settings::load(paths)?;
    let account = account_dir(paths, &cfg);
    let claude = std::env::var("KATNISS_CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
    let mut calls = 0i64;
    for run in runs {
        let items = triples(run)?;
        let prompt = judge_prompt(&items);
        std::fs::create_dir_all(paths.llm_runs_dir()).ok();
        let mut child = Command::new(&claude)
            .args([
                "-p",
                "--no-session-persistence",
                "--output-format",
                "json",
                "--model",
                "sonnet",
                "--effort",
                "low",
                "--setting-sources",
                "",
                "--tools",
                "",
                "--strict-mcp-config",
                "--json-schema",
            ])
            .arg(judge_schema().to_string())
            .env("CLAUDE_CONFIG_DIR", &account)
            .env_remove("ANTHROPIC_API_KEY")
            .current_dir(paths.llm_runs_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("starting the judge")?;
        child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin"))?
            .write_all(prompt.as_bytes())?;
        let out = child.wait_with_output()?;
        let v: Value = serde_json::from_slice(&out.stdout).context("the judge's answer")?;
        if v["is_error"] != json!(false) {
            bail!("the judge failed: {}", v["result"]);
        }
        calls += v["num_turns"].as_i64().unwrap_or(1);
        let so = if v["structured_output"].is_object() {
            v["structured_output"].clone()
        } else {
            serde_json::from_str(v["result"].as_str().unwrap_or("{}"))?
        };
        let verdicts: Vec<Value> = so["verdicts"].as_array().cloned().unwrap_or_default();
        let s = score(&verdicts);
        let slow_ids: Vec<&str> = items
            .iter()
            .filter(|i| i["slow"] == json!(true))
            .filter_map(|i| i["id"].as_str())
            .collect();
        let slow: Vec<Value> = verdicts
            .iter()
            .filter(|v| v["id"].as_str().is_some_and(|id| slow_ids.contains(&id)))
            .cloned()
            .collect();
        std::fs::write(
            run.join("verdicts.json"),
            serde_json::to_string_pretty(
                &json!({"verdicts": verdicts, "score": s, "slow": score(&slow)}),
            )?,
        )?;
        println!("{}: {}", run.display(), serde_json::to_string_pretty(&s)?);
    }
    eprintln!("Judge model requests: {calls}.");
    Ok(std::process::ExitCode::SUCCESS)
}

// ---- spike P1 (A18.10): how many streams can think at once --------------------------------------------------------

/// The model processes of the evaluation daemon (her `claude -p` streams), as (pid, RSS in kB).
fn streams_rss(daemon: u32) -> Vec<(u32, u64)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
            continue;
        };
        let field = |k: &str| {
            status
                .lines()
                .find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|x| x.parse::<u64>().ok())
        };
        if field("PPid:") != Some(u64::from(daemon)) {
            continue;
        }
        let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let cmd = String::from_utf8_lossy(&cmd);
        if cmd.contains("--input-format") && cmd.contains("stream-json") {
            out.push((pid, field("VmRSS:").unwrap_or(0)));
        }
    }
    out
}

fn streams_spike(
    socket: &Path,
    root: &Path,
    set: &[Request],
    o: &Opts,
    account: &Path,
    before: Result<(Option<f64>, Option<f64>), String>,
    daemon: u32,
) -> anyhow::Result<std::process::ExitCode> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let quick: Vec<Request> = set.iter().filter(|r| !r.slow).cloned().collect();
    let pool = if quick.is_empty() {
        set.to_vec()
    } else {
        quick
    };
    let planned: usize = o
        .streams
        .iter()
        .map(|&n| if n == 1 { 4 } else { n * o.sets })
        .sum();
    eprintln!(
        "Spike P1: {} turns ({}), ≈ {} model requests at ≈ 2.7 a turn.",
        planned,
        o.streams
            .iter()
            .map(|n| format!("{n} at once"))
            .collect::<Vec<_>>()
            .join(", "),
        (planned as f64 * 2.7).round()
    );
    let mut next = 0usize;
    let mut rows = Vec::new();
    for &n in &o.streams {
        let sets = if n == 1 { 4 } else { o.sets.max(1) };
        for s in 0..sets {
            let picks: Vec<Request> = (0..n)
                .map(|_| {
                    let r = pool[next % pool.len()].clone();
                    next += 1;
                    r
                })
                .collect();
            let stop = Arc::new(AtomicBool::new(false));
            let peak = Arc::new(Mutex::new((0u64, 0usize, 0u64)));
            let sampler = {
                let (stop, peak) = (stop.clone(), peak.clone());
                std::thread::spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        let procs = streams_rss(daemon);
                        let total: u64 = procs.iter().map(|p| p.1).sum();
                        let one = procs.iter().map(|p| p.1).max().unwrap_or(0);
                        let mut p = peak.lock().unwrap_or_else(|e| e.into_inner());
                        *p = (p.0.max(total), p.1.max(procs.len()), p.2.max(one));
                        drop(p);
                        std::thread::sleep(Duration::from_millis(200));
                    }
                })
            };
            let t0 = Instant::now();
            let handles: Vec<_> = picks
                .iter()
                .cloned()
                .map(|r| {
                    let socket = socket.to_path_buf();
                    std::thread::spawn(move || -> anyhow::Result<(String, f64, i64)> {
                        let mut c = Conn::open(&socket)?;
                        let t = Instant::now();
                        let id = c.send(
                            "assistant_turn",
                            json!({"text": r.text, "source": "voice", "speak": false, "dry_run": true}),
                        )?;
                        let mut conv = None;
                        let end = Instant::now() + Duration::from_secs(300);
                        loop {
                            let left = end.saturating_duration_since(Instant::now());
                            let (_, v) = c.next(left).ok_or_else(|| anyhow!("{}: the turn didn't end", r.id))?;
                            if v["id"] == json!(id) {
                                if v["ok"] != json!(true) {
                                    bail!("{}: {}", r.id, v["error"]);
                                }
                                conv = v["conversation"].as_i64();
                                continue;
                            }
                            if v.get("event").is_none() || v["conversation"].as_i64() != conv {
                                continue;
                            }
                            let state = v["state"]["state"].as_str().unwrap_or("");
                            let last = (v["kind"] != "proposal" && v["kind"] != "state") || v.get("say").is_some();
                            if last && matches!(state, "done" | "asking" | "confirm" | "error") {
                                return Ok((r.id.clone(), t.elapsed().as_secs_f64(), conv.unwrap_or(0)));
                            }
                        }
                    })
                })
                .collect();
            let mut turns = Vec::new();
            let mut ctl = Conn::open(socket)?;
            for h in handles {
                match h.join() {
                    Ok(Ok((id, secs, conv))) => {
                        // The turn is saved just after its last event: wait for the saved outcome.
                        let mut g = ctl.call("assistant_get", json!({"conversation": conv}))?;
                        for _ in 0..30 {
                            if g["turns"][0]["timing"]["requests"].is_i64() {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                            g = ctl.call("assistant_get", json!({"conversation": conv}))?;
                        }
                        let timing = g["turns"][0]["timing"].clone();
                        turns.push(json!({"id": id, "secs": secs, "conversation": conv, "state": g["turns"][0]["state"],
                                          "requests": timing["requests"], "input_tokens": timing["input_tokens"],
                                          "model_ms": timing["model_ms"], "result_ms": timing["result_ms"]}));
                    }
                    Ok(Err(e)) => turns.push(json!({"error": e.to_string()})),
                    Err(_) => turns.push(json!({"error": "the turn's thread panicked"})),
                }
            }
            let wall = t0.elapsed().as_secs_f64();
            stop.store(true, Ordering::SeqCst);
            let _ = sampler.join();
            let (rss, procs, one) = *peak.lock().unwrap_or_else(|e| e.into_inner());
            eprintln!(
                "  {n} at once, set {}: {:.1} s, peak {} processes, {} MB",
                s + 1,
                wall,
                procs,
                rss / 1024
            );
            rows.push(json!({"n": n, "set": s + 1, "wall_s": wall, "peak_procs": procs, "peak_rss_mb": rss / 1024,
                             "peak_one_mb": one / 1024, "turns": turns}));
            // Each set starts from rest: the processes of the last one are let go between sets.
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    let after = use_of(account);
    let requests: i64 = rows
        .iter()
        .flat_map(|r| r["turns"].as_array().cloned().unwrap_or_default())
        .filter_map(|t| t["requests"].as_i64())
        .sum();
    let summary = json!({"before": format!("{before:?}"), "after": format!("{after:?}"), "requests": requests, "sets": rows});
    std::fs::write(
        root.join("streams.json"),
        serde_json::to_string_pretty(&summary)?,
    )?;
    let mut md = String::from("# Spike P1: streams thinking at once\n\n| At once | Sets | Turn time mean / max | Wall per set | Peak processes | Peak RSS (all / one) | Requests |\n|---|---|---|---|---|---|---|\n");
    for &n in &o.streams {
        let sets: Vec<&Value> = rows.iter().filter(|r| r["n"] == json!(n)).collect();
        let secs: Vec<f64> = sets
            .iter()
            .flat_map(|r| r["turns"].as_array().cloned().unwrap_or_default())
            .filter_map(|t| t["secs"].as_f64())
            .collect();
        let mean = secs.iter().sum::<f64>() / secs.len().max(1) as f64;
        let max = secs.iter().cloned().fold(0.0, f64::max);
        let wall = sets
            .iter()
            .filter_map(|r| r["wall_s"].as_f64())
            .sum::<f64>()
            / sets.len().max(1) as f64;
        let procs = sets
            .iter()
            .filter_map(|r| r["peak_procs"].as_u64())
            .max()
            .unwrap_or(0);
        let rss = sets
            .iter()
            .filter_map(|r| r["peak_rss_mb"].as_u64())
            .max()
            .unwrap_or(0);
        let one = sets
            .iter()
            .filter_map(|r| r["peak_one_mb"].as_u64())
            .max()
            .unwrap_or(0);
        let req: i64 = sets
            .iter()
            .flat_map(|r| r["turns"].as_array().cloned().unwrap_or_default())
            .filter_map(|t| t["requests"].as_i64())
            .sum();
        md.push_str(&format!(
            "| {n} | {} | {mean:.1} / {max:.1} s | {wall:.1} s | {procs} | {rss} / {one} MB | {req} |\n",
            sets.len()
        ));
    }
    md.push_str(&format!(
        "\nFive-hour use before {}, after {}; {requests} model requests in all.\n",
        before
            .as_ref()
            .map(|b| pct(b.0))
            .unwrap_or_else(|e| e.clone()),
        after
            .as_ref()
            .map(|a| pct(a.0))
            .unwrap_or_else(|e| e.clone())
    ));
    std::fs::write(root.join("streams.md"), &md)?;
    println!("{md}\nRun: {}", root.display());
    Ok(std::process::ExitCode::SUCCESS)
}
