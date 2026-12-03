//! `katniss doctor` (PLAN A1.5): one line per dependency. Read-only: it never writes to the vault,
//! never makes an LLM call and never reads the LiteLLM key, only checks that the file is there.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use katniss_core::config::Config;
use katniss_core::db;
use katniss_core::paths::Paths;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Warn,
    Fail,
    /// The part that would be checked isn't built yet.
    Later,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub check: &'static str,
    pub status: Status,
    pub detail: String,
}

fn check(check: &'static str, status: Status, detail: impl Into<String>) -> Check {
    Check {
        check,
        status,
        detail: detail.into(),
    }
}

const MIN_FREE: u64 = 2 * 1024 * 1024 * 1024;

pub fn run(paths: &Paths) -> Vec<Check> {
    let mut out = Vec::new();
    let config = match katniss_core::settings::load(paths) {
        Ok(c) => {
            let tz = c.timezone();
            out.push(match tz {
                Ok(tz) => check(
                    "config",
                    Status::Ok,
                    format!("{} (time zone {})", shown(&paths.config_file()), tz.name()),
                ),
                Err(e) => check("config", Status::Fail, e),
            });
            c
        }
        Err(e) => {
            out.push(check("config", Status::Fail, e.to_string()));
            Config::default()
        }
    };
    out.push(daemon(paths));
    out.push(idle(paths));
    out.push(database(&paths.db_file()));
    out.push(claude(&paths.expand(&config.llm.claude_config_dir)));
    out.push(agents(paths, &config));
    out.push(utilization(paths, &config));
    out.push(litellm(paths, &config));
    out.push(collectors(paths));
    out.push(vault(paths, &config));
    out.push(panel());
    out.push(whisper(paths, &config));
    out.push(parakeet(paths, &config));
    out.push(diarizer(paths, &config));
    out.push(pipewire());
    out.push(disk(&paths.data_dir));
    out
}

fn shown(p: &Path) -> String {
    p.display().to_string()
}

fn daemon(paths: &Paths) -> Check {
    match crate::client::Client::connect(&paths.socket()) {
        Ok(mut c) => {
            let pid = c
                .call("status", json!({}))
                .ok()
                .map(|s| s["daemon"]["pid"].to_string())
                .unwrap_or_else(|| "?".into());
            check(
                "daemon",
                Status::Ok,
                format!("katnissd {} running (pid {pid})", c.daemon),
            )
        }
        Err(e) => check("daemon", Status::Fail, format!("{e:#}")),
    }
}

/// Each collector's last run, from the daemon's `status`.
fn collectors(paths: &Paths) -> Check {
    let status = crate::client::Client::connect(&paths.socket())
        .and_then(|mut c| c.call("status", json!({})));
    match status {
        Ok(s) => {
            let (st, text) = collectors_summary(&s["collectors"]);
            check("collectors", st, text)
        }
        Err(_) => check(
            "collectors",
            Status::Warn,
            "unknown: the daemon isn't reachable",
        ),
    }
}

fn ago_secs(ts: Option<i64>) -> String {
    let Some(ts) = ts else { return "never".into() };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    match (now - ts).max(0) {
        s @ 0..=59 => format!("{s}s ago"),
        s @ 60..=3599 => format!("{}m ago", s / 60),
        s @ 3600..=86_399 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86_400),
    }
}

/// Notes that mean a collector can't work until you act (gh missing or logged out).
fn needs_action(note: &str) -> bool {
    note.contains("isn't installed") || note.contains("isn't authenticated")
}

/// One line for `doctor`: ok when every enabled collector's last run succeeded, warn with the
/// first problem otherwise, `later` before anything has run.
pub fn collectors_summary(collectors: &Value) -> (Status, String) {
    let Some(list) = collectors.as_array() else {
        return (Status::Warn, "the daemon sent no collector list".into());
    };
    let on: Vec<&Value> = list
        .iter()
        .filter(|c| c["enabled"] == json!(true))
        .collect();
    if on.iter().all(|c| c["last_run_at"].is_null()) {
        return (Status::Later, "no collector has run yet".into());
    }
    let mut problems = Vec::new();
    let mut parts = Vec::new();
    for c in &on {
        let name = c["name"].as_str().unwrap_or("?");
        if let Some(e) = c["last_error"].as_str() {
            problems.push(format!("{name}: {e}"));
        } else if let Some(n) = c["note"].as_str().filter(|n| needs_action(n)) {
            problems.push(format!("{name}: {n}"));
        } else if c["job_state"] == json!("dead") {
            problems.push(format!(
                "{name}: its job is dead (`katniss jobs list --state dead`)"
            ));
        }
        parts.push(format!("{name} {}", ago_secs(c["last_ok_at"].as_i64())));
    }
    if problems.is_empty() {
        (Status::Ok, format!("all ran: {}", parts.join(", ")))
    } else {
        (Status::Warn, problems.join("; "))
    }
}

/// The `Collectors` block of `katniss status`: one indented line per collector.
pub fn collector_lines(collectors: &Value) -> String {
    let Some(list) = collectors.as_array() else {
        return String::new();
    };
    let mut out = String::new();
    for c in list {
        let name = c["name"].as_str().unwrap_or("?");
        let line = if c["enabled"] != json!(true) {
            "off (disabled in config.toml)".to_string()
        } else if c["last_run_at"].is_null() {
            "not run yet".to_string()
        } else {
            let mut s = format!(
                "{} · ran {} · {} records, {} errors last run",
                if c["last_error"].is_null() {
                    "ok"
                } else {
                    "ERROR"
                },
                ago_secs(c["last_run_at"].as_i64()),
                c["last_records"].as_i64().unwrap_or(0),
                c["last_errors"].as_i64().unwrap_or(0),
            );
            if let Some(e) = c["last_error"].as_str() {
                s.push_str(&format!(" · {e}"));
            }
            if let Some(n) = c["note"].as_str() {
                s.push_str(&format!(" · {n}"));
            }
            s
        };
        out.push_str(&format!("  {name:<12} {line}\n"));
    }
    out
}

/// What the daemon's idle watcher says (`ext-idle-notify-v1`, D15): watching, or why it can't.
fn idle(paths: &Paths) -> Check {
    let status = crate::client::Client::connect(&paths.socket())
        .and_then(|mut c| c.call("status", json!({})));
    match status {
        Ok(s) => {
            let (ok, text) = idle_summary(&s["idle"]);
            check("idle", if ok { Status::Ok } else { Status::Warn }, text)
        }
        Err(_) => check("idle", Status::Warn, "unknown: the daemon isn't reachable"),
    }
}

/// One line for `status` and `doctor`; the bool is "the watcher is working".
pub fn idle_summary(idle: &Value) -> (bool, String) {
    if idle["available"] != json!(true) {
        let why = idle["why"].as_str().unwrap_or("no reason given");
        return (false, format!("unavailable: {why}"));
    }
    let after = idle["threshold_s"].as_u64().unwrap_or(0);
    let text = match (idle["idle"].as_bool(), idle["idle_for_s"].as_i64()) {
        (Some(true), Some(s)) => format!(
            "idle for {} (counted after {after} s without input)",
            span(s)
        ),
        (Some(true), None) => "idle".into(),
        (Some(false), _) => format!("active (idle after {after} s without input)"),
        (None, _) => "watching, no state yet".into(),
    };
    (true, text)
}

fn span(s: i64) -> String {
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

fn database(path: &Path) -> Check {
    if !path.exists() {
        return check(
            "database",
            Status::Warn,
            format!("{} doesn't exist yet; katnissd creates it", shown(path)),
        );
    }
    let conn = match rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        Ok(c) => c,
        Err(e) => return check("database", Status::Fail, format!("{}: {e}", shown(path))),
    };
    let version = db::schema_version(&conn).unwrap_or(0);
    match db::quick_check(&conn) {
        Ok(Ok(())) if version == db::LATEST => check(
            "database",
            Status::Ok,
            format!("schema {version}, quick_check ok"),
        ),
        Ok(Ok(())) => check(
            "database",
            Status::Warn,
            format!(
                "schema {version}, this Katniss expects {}; katnissd migrates it on start",
                db::LATEST
            ),
        ),
        Ok(Err(problems)) => check("database", Status::Fail, format!("quick_check: {problems}")),
        Err(e) => check("database", Status::Fail, e.to_string()),
    }
}

/// `claude auth status` for the configured account. Its JSON can follow a notice line, so parse from
/// the first `{` (verified in A0.5).
fn claude(dir: &Path) -> Check {
    let out = Command::new("claude")
        .args(["auth", "status"])
        .env("CLAUDE_CONFIG_DIR", dir)
        .output();
    let out = match out {
        Ok(o) => o,
        Err(e) => return check("claude", Status::Fail, format!("can't run `claude`: {e}")),
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let parsed: Option<Value> = text
        .find('{')
        .and_then(|i| serde_json::from_str(&text[i..]).ok());
    match parsed {
        Some(v) if v["loggedIn"] == json!(true) => check(
            "claude",
            Status::Ok,
            format!(
                "logged in ({} plan) for {}",
                v["subscriptionType"].as_str().unwrap_or("unknown"),
                shown(dir)
            ),
        ),
        Some(_) => check(
            "claude",
            Status::Fail,
            format!(
                "not logged in for {}; run `CLAUDE_CONFIG_DIR={} claude auth login`",
                shown(dir),
                shown(dir)
            ),
        ),
        None => check(
            "claude",
            Status::Fail,
            format!("`claude auth status` printed no JSON (exit {})", out.status),
        ),
    }
}

/// The fallback's provider entry and key file exist (reachability is checked in A3).
/// The usage guard's reading (PLAN §1.7); unknown is a warning, not a failure: the guard then relies on
/// the rate-limit errors of the calls themselves.
fn utilization(paths: &Paths, config: &Config) -> Check {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let client = katniss_llm::Client::new(&config.llm, paths);
    let Some(u) = client.utilization(now) else {
        return check(
            "utilization",
            Status::Warn,
            "can't read the subscription's usage (the usage endpoint needs a valid login); calls rely on rate-limit errors",
        );
    };
    let pct = |f: Option<f64>| f.map_or("?".into(), |f| format!("{:.0} %", f * 100.0));
    let detail = format!(
        "5-hour {}, 7-day {} (bulk work waits above {:.0} %, the fallback takes over at {:.0} %); background LLM work is {}",
        pct(u.five_hour),
        pct(u.seven_day),
        config.llm.bulk_max_utilization * 100.0,
        config.llm.fallback_at_utilization * 100.0,
        if config.llm.enabled { "on" } else { "off (llm.enabled)" }
    );
    let level = u.max().unwrap_or(0.0);
    let status = if level >= config.llm.fallback_at_utilization {
        Status::Warn
    } else {
        Status::Ok
    };
    check("utilization", status, detail)
}

/// Which agent is primary and which is the backup, and whether each is ready to be called (A12.1).
fn agents(paths: &Paths, config: &Config) -> Check {
    let client = katniss_llm::Client::new(&config.llm, paths);
    let one = |kind: &str| match client.describe(katniss_llm::Agent::of(kind)) {
        Ok(d) => (true, format!("{kind} ({d})")),
        Err(e) => (false, format!("{kind}: {e}")),
    };
    let (ok1, primary) = one(&config.llm.primary);
    let (ok2, backup) = if config.llm.backup == "none" {
        (true, "no backup".to_string())
    } else {
        one(&config.llm.backup)
    };
    check(
        "agents",
        if ok1 && ok2 { Status::Ok } else { Status::Warn },
        format!(
            "primary {primary}; backup {backup} (change them with `katniss settings` or in Katniss)"
        ),
    )
}

fn litellm(paths: &Paths, config: &Config) -> Check {
    if !config.llm.fallback.enabled {
        return check("litellm", Status::Ok, "fallback disabled in config");
    }
    let file = paths.home.join(".config/opencode/opencode.json");
    let parsed: Option<Value> = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let Some(v) = parsed else {
        return check(
            "litellm",
            Status::Warn,
            format!("can't read {}; the fallback is off", shown(&file)),
        );
    };
    let name = &config.llm.fallback.opencode_provider;
    let opts = &v["provider"][name]["options"];
    if opts.is_null() {
        return check(
            "litellm",
            Status::Warn,
            format!("no provider {name:?} in {}", shown(&file)),
        );
    }
    let key_ref = opts["apiKey"].as_str().unwrap_or("");
    let key_ok = match key_ref
        .strip_prefix("{file:")
        .and_then(|r| r.strip_suffix('}'))
    {
        Some(p) => paths.expand(p).is_file(),
        None => !key_ref.is_empty(),
    };
    let base = opts["baseURL"].as_str().unwrap_or("?");
    if key_ok {
        check(
            "litellm",
            Status::Ok,
            format!("{name} at {base}, key present (reachability: A3)"),
        )
    } else {
        check(
            "litellm",
            Status::Warn,
            format!("{name} at {base}, but its key file is missing"),
        )
    }
}

/// The vault folder exists and its owner can write it. Nothing is written to check.
fn vault(paths: &Paths, config: &Config) -> Check {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if !config.vault.enabled {
        return check("vault", Status::Ok, "disabled in config");
    }
    let dir = paths.expand(&config.vault.path);
    match std::fs::metadata(&dir) {
        Ok(m) if m.is_dir() => {
            let me = std::fs::metadata("/proc/self").map(|s| s.uid()).ok();
            if Some(m.uid()) == me && m.permissions().mode() & 0o200 != 0 {
                check("vault", Status::Ok, format!("{} is writable", shown(&dir)))
            } else {
                check(
                    "vault",
                    Status::Fail,
                    format!("{} isn't writable by you", shown(&dir)),
                )
            }
        }
        Ok(_) => check(
            "vault",
            Status::Fail,
            format!("{} isn't a folder", shown(&dir)),
        ),
        Err(e) => check("vault", Status::Fail, format!("{}: {e}", shown(&dir))),
    }
}

/// Katniss answers `hello` with protocol 4 (extensions, `embed_texts`).
fn panel() -> Check {
    use std::io::{BufRead, BufReader, Write};
    let socket = std::env::var_os("KATNISS_PANEL_SOCKET")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(|r| PathBuf::from(r).join("katniss-panel/katniss-paneld.sock"))
        });
    let Some(socket) = socket else {
        return check(
            "katniss-panel",
            Status::Warn,
            "no XDG_RUNTIME_DIR; can't find Katniss",
        );
    };
    let attempt = || -> std::io::Result<Value> {
        let s = std::os::unix::net::UnixStream::connect(&socket)?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut w = s.try_clone()?;
        let hello = json!({"id": 1, "op": "hello", "protocol": 4, "client": "katniss-doctor", "pid": std::process::id()});
        w.write_all(format!("{hello}\n").as_bytes())?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line)?;
        serde_json::from_str(&line).map_err(std::io::Error::other)
    };
    match attempt() {
        Ok(v) if v["ok"] == json!(true) => check(
            "katniss-panel",
            Status::Ok,
            format!(
                "katniss-paneld {} speaks protocol {}",
                v["daemon"].as_str().unwrap_or("?"),
                v["protocol"]
            ),
        ),
        Ok(v) => check(
            "katniss-panel",
            Status::Warn,
            format!(
                "Katniss refused protocol 4: {}; search is keyword-only",
                v["error"]["message"].as_str().unwrap_or("?")
            ),
        ),
        Err(e) => check(
            "katniss-panel",
            Status::Warn,
            format!("not reachable ({e}); search is keyword-only"),
        ),
    }
}

fn whisper(paths: &Paths, config: &Config) -> Check {
    let model = paths.expand(&config.meetings.model);
    let vad = paths.expand(&config.meetings.vad_model);
    let bin = paths.expand(&config.meetings.whisper_bin);
    match (bin.is_file(), model.is_file(), vad.is_file()) {
        (true, true, true) => check(
            "whisper",
            Status::Ok,
            format!("{} with {} and VAD", shown(&bin), shown(&model)),
        ),
        (false, _, _) => check(
            "whisper",
            Status::Warn,
            format!(
                "{} is missing; meetings can't be transcribed (see docs/DECISIONS.md D20)",
                shown(&bin)
            ),
        ),
        _ => check(
            "whisper",
            Status::Warn,
            format!(
                "{} or its VAD model is missing; transcription needs them",
                shown(&model)
            ),
        ),
    }
}

/// Her ears (D77): Parakeet's helper and its two models, which `native/hear-parakeet.sh` installs. Without them she
/// listens with whisper, so a missing file is a warning and not a failure.
fn parakeet(paths: &Paths, config: &Config) -> Check {
    let a = &config.assistant;
    if a.ears != "parakeet" {
        return check("parakeet", Status::Ok, "off (assistant.ears is whisper)");
    }
    let bin = paths
        .expand(&config.meetings.whisper_bin)
        .with_file_name("katniss-hear-parakeet");
    let files = [
        bin,
        paths.expand(&a.parakeet_model),
        paths.expand(&a.parakeet_vad),
    ];
    match files.iter().find(|f| !f.is_file()) {
        None => check(
            "parakeet",
            Status::Ok,
            format!("{} with its model and VAD", shown(&files[0])),
        ),
        Some(f) => check(
            "parakeet",
            Status::Warn,
            format!(
                "{} is missing; her ears use whisper until native/hear-parakeet.sh has run",
                shown(f)
            ),
        ),
    }
}

fn diarizer(paths: &Paths, config: &Config) -> Check {
    let m = &config.meetings;
    if !m.diarize {
        return check(
            "speakers",
            Status::Ok,
            "turned off (meetings.diarize = false)",
        );
    }
    let files = [
        &m.diarize_bin,
        &m.diarize_segmentation,
        &m.diarize_embedding,
    ]
    .map(|f| paths.expand(f));
    if files.iter().all(|f| f.is_file()) {
        check(
            "speakers",
            Status::Ok,
            format!("{} with its two models", shown(&files[0])),
        )
    } else {
        check(
            "speakers",
            Status::Warn,
            "the voices on a call stay \"Them\": run native/build.sh (see docs/DECISIONS.md D21)",
        )
    }
}

fn pipewire() -> Check {
    let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return check("pipewire", Status::Warn, "no XDG_RUNTIME_DIR");
    };
    let sock = PathBuf::from(rt).join("pipewire-0");
    if sock.exists() {
        check("pipewire", Status::Ok, format!("{} present", shown(&sock)))
    } else {
        check(
            "pipewire",
            Status::Warn,
            format!("{} missing; recording won't work", shown(&sock)),
        )
    }
}

/// Free space where the data lives (the nearest existing ancestor if it isn't created yet).
fn disk(dir: &Path) -> Check {
    let mut at = dir.to_path_buf();
    while !at.exists() {
        if !at.pop() {
            break;
        }
    }
    let out = Command::new("df")
        .args(["--output=avail", "-B1"])
        .arg(&at)
        .output();
    let free = out
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|t| t.lines().nth(1).and_then(|l| l.trim().parse::<u64>().ok()));
    match free {
        Some(b) if b >= MIN_FREE => check(
            "disk",
            Status::Ok,
            format!("{:.1} GB free at {}", gb(b), shown(&at)),
        ),
        Some(b) => check(
            "disk",
            Status::Fail,
            format!("only {:.1} GB free at {} (need 2 GB)", gb(b), shown(&at)),
        ),
        None => check(
            "disk",
            Status::Warn,
            format!("couldn't read free space at {}", shown(&at)),
        ),
    }
}

fn gb(b: u64) -> f64 {
    b as f64 / 1e9
}

pub fn text(checks: &[Check]) -> String {
    let mut out = String::new();
    for c in checks {
        let tag = match c.status {
            Status::Ok => "ok   ",
            Status::Warn => "warn ",
            Status::Fail => "FAIL ",
            Status::Later => "later",
        };
        out.push_str(&format!("{tag}  {:<12} {}\n", c.check, c.detail));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collectors_summary_ok_warn_and_later() {
        let none = json!([{"name": "git", "enabled": true, "last_run_at": null}]);
        assert_eq!(collectors_summary(&none).0, Status::Later);
        let ok = json!([
            {"name": "git", "enabled": true, "last_run_at": 1, "last_ok_at": 1, "last_error": null, "note": "3 repos"},
            {"name": "cursor", "enabled": false, "last_run_at": null}
        ]);
        let (st, t) = collectors_summary(&ok);
        assert_eq!(st, Status::Ok);
        assert!(t.starts_with("all ran: git "), "{t}");
        let bad = json!([
            {"name": "git", "enabled": true, "last_run_at": 1, "last_ok_at": 1, "last_error": null},
            {"name": "github", "enabled": true, "last_run_at": 1, "last_ok_at": 1, "last_error": null,
             "note": "gh isn't authenticated: run `gh auth login`"},
            {"name": "opencode", "enabled": true, "last_run_at": 1, "last_ok_at": null, "last_error": "3 of 10 records couldn't be read"}
        ]);
        let (st, t) = collectors_summary(&bad);
        assert_eq!(st, Status::Warn);
        assert!(
            t.contains("gh auth login") && t.contains("opencode: 3 of 10"),
            "{t}"
        );
    }

    #[test]
    fn collector_lines_show_off_not_run_ok_and_error() {
        let c = json!([
            {"name": "git", "enabled": true, "last_run_at": null},
            {"name": "cursor", "enabled": false},
            {"name": "claude", "enabled": true, "last_run_at": 1, "last_error": null, "last_records": 4, "last_errors": 0, "note": "2 session files"},
            {"name": "github", "enabled": true, "last_run_at": 1, "last_error": "gh graphql: boom", "last_records": 0, "last_errors": 0}
        ]);
        let t = collector_lines(&c);
        assert!(t.contains("git          not run yet"), "{t}");
        assert!(
            t.contains("cursor       off (disabled in config.toml)"),
            "{t}"
        );
        assert!(
            t.contains("4 records, 0 errors last run · 2 session files"),
            "{t}"
        );
        assert!(t.contains("ERROR") && t.contains("gh graphql: boom"), "{t}");
    }

    #[test]
    fn idle_summary_says_why_when_unavailable() {
        let (ok, t) =
            idle_summary(&json!({"available": false, "why": "WAYLAND_DISPLAY isn't set"}));
        assert!(!ok);
        assert_eq!(t, "unavailable: WAYLAND_DISPLAY isn't set");
        assert!(!idle_summary(&json!({})).0);
    }

    #[test]
    fn idle_summary_active_and_idle() {
        let active = json!({"available": true, "threshold_s": 300, "idle": false});
        assert_eq!(
            idle_summary(&active),
            (true, "active (idle after 300 s without input)".into())
        );
        let idle = json!({"available": true, "threshold_s": 300, "idle": true, "idle_for_s": 3725});
        assert_eq!(
            idle_summary(&idle),
            (
                true,
                "idle for 1 h 2 min (counted after 300 s without input)".into()
            )
        );
        let none = json!({"available": true, "threshold_s": 300, "idle": null});
        assert_eq!(idle_summary(&none), (true, "watching, no state yet".into()));
    }
}
