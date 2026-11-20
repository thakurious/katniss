//! `almanac doctor` (PLAN A1.5): one line per dependency. Read-only: it never writes to the vault,
//! never makes an LLM call and never reads the LiteLLM key, only checks that the file is there.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use almanac_core::config::Config;
use almanac_core::db;
use almanac_core::paths::Paths;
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
    let config = match Config::load(&paths.config_file()) {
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
    out.push(check(
        "utilization",
        Status::Later,
        "the usage guard arrives in A3",
    ));
    out.push(litellm(paths, &config));
    out.push(check(
        "collectors",
        Status::Later,
        "collectors arrive in A2",
    ));
    out.push(vault(paths, &config));
    out.push(trowel());
    out.push(whisper(paths, &config));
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
                format!("almanacd {} running (pid {pid})", c.daemon),
            )
        }
        Err(e) => check("daemon", Status::Fail, format!("{e:#}")),
    }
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
            format!("{} doesn't exist yet; almanacd creates it", shown(path)),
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
                "schema {version}, this Almanac expects {}; almanacd migrates it on start",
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

/// Trowel answers `hello` with protocol 4 (extensions, `embed_texts`).
fn trowel() -> Check {
    use std::io::{BufRead, BufReader, Write};
    let socket = std::env::var_os("TROWEL_SOCKET")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(|r| PathBuf::from(r).join("trowel/troweld.sock"))
        });
    let Some(socket) = socket else {
        return check(
            "trowel",
            Status::Warn,
            "no XDG_RUNTIME_DIR; can't find Trowel",
        );
    };
    let attempt = || -> std::io::Result<Value> {
        let s = std::os::unix::net::UnixStream::connect(&socket)?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut w = s.try_clone()?;
        let hello = json!({"id": 1, "op": "hello", "protocol": 4, "client": "almanac-doctor", "pid": std::process::id()});
        w.write_all(format!("{hello}\n").as_bytes())?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line)?;
        serde_json::from_str(&line).map_err(std::io::Error::other)
    };
    match attempt() {
        Ok(v) if v["ok"] == json!(true) => check(
            "trowel",
            Status::Ok,
            format!(
                "troweld {} speaks protocol {}",
                v["daemon"].as_str().unwrap_or("?"),
                v["protocol"]
            ),
        ),
        Ok(v) => check(
            "trowel",
            Status::Warn,
            format!(
                "Trowel refused protocol 4: {}; search is keyword-only",
                v["error"]["message"].as_str().unwrap_or("?")
            ),
        ),
        Err(e) => check(
            "trowel",
            Status::Warn,
            format!("not reachable ({e}); search is keyword-only"),
        ),
    }
}

fn whisper(paths: &Paths, config: &Config) -> Check {
    let model = paths.expand(&config.meetings.model);
    let vad = paths.expand(&config.meetings.vad_model);
    match (model.is_file(), vad.is_file()) {
        (true, true) => check(
            "whisper",
            Status::Ok,
            format!("{} and VAD present", shown(&model)),
        ),
        _ => check(
            "whisper",
            Status::Warn,
            format!(
                "{} or its VAD model is missing; transcription (A6) needs them",
                shown(&model)
            ),
        ),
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
