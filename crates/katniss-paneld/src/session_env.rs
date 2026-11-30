//! The desktop session's environment, read when a program starts, not when the daemon did.
//!
//! katniss-paneld is a user service (`WantedBy=default.target`, socket-activated), so it can
//! start before the compositor has exported `WAYLAND_DISPLAY`, `DISPLAY` and
//! `HYPRLAND_INSTANCE_SIGNATURE` to the systemd user manager (uwsm does that when Hyprland is up).
//! Its own environment then never has them, and neither does anything it starts: apps launched
//! through `uwsm-app` (whose `systemd-run --scope` keeps the caller's environment) could not reach
//! the screen and quit silently, `wl-copy`/`wl-paste`/`wtype` found no compositor. Seen
//! 2026-11-30: after a reboot no app opened from the launcher. A compositor restart changes
//! `HYPRLAND_INSTANCE_SIGNATURE` the same way.
//!
//! So every program started for the person (apps, actions, clipboard, paste, `hyprctl`,
//! extensions) gets the manager's current environment laid over the daemon's own. The manager's
//! environment is what the session hands every unit, the same one a launch from a Hyprland key
//! binding gets; variables only the daemon has (its unit's `Environment=`) stay.

use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// How long `systemctl --user show-environment` may take before the launch goes ahead without it.
const QUERY_TIMEOUT: Duration = Duration::from_secs(1);

/// Lays the session's current environment over `cmd`'s. Without a user manager (tests, a daemon
/// run by hand) nothing changes.
pub fn apply(cmd: &mut Command) -> &mut Command {
    apply_vars(cmd, &current())
}

/// `cmd` with these variables set.
pub fn apply_vars<'a>(cmd: &'a mut Command, vars: &[(String, String)]) -> &'a mut Command {
    for (key, value) in vars {
        cmd.env(key, value);
    }
    cmd
}

/// The systemd user manager's environment now; empty when it can't be read in time.
pub fn current() -> Vec<(String, String)> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let out = Command::new("systemctl")
            .args(["--user", "show-environment"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let _ = tx.send(out);
    });
    match rx.recv_timeout(QUERY_TIMEOUT) {
        Ok(Ok(out)) if out.status.success() => parse(&String::from_utf8_lossy(&out.stdout)),
        _ => Vec::new(),
    }
}

/// `systemctl show-environment` output: one `KEY=value` per line; a value with special
/// characters comes in ANSI-C quotes (`HYPRLAND_CMD=$'Hyprland --watchdog-fd 4'`).
pub fn parse(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            let valid_key = !key.is_empty()
                && !key.starts_with(|c: char| c.is_ascii_digit())
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid_key {
                return None;
            }
            Some((key.to_string(), unquote(value)?))
        })
        .collect()
}

/// `$'…'` → its text (the escapes systemd's shell quoting produces); anything else as it is.
fn unquote(value: &str) -> Option<String> {
    let Some(inner) = value
        .strip_prefix("$'")
        .and_then(|rest| rest.strip_suffix('\''))
    else {
        return Some(value.to_string());
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'v' => out.push('\x0b'),
            'e' | 'E' => out.push('\x1b'),
            'x' => {
                let hex: String = chars.clone().take(2).collect();
                let byte = u8::from_str_radix(&hex, 16).ok()?;
                chars.nth(hex.len() - 1);
                out.push(char::from(byte));
            }
            other => out.push(other),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn parses_plain_and_quoted_values() {
        let text = "DISPLAY=:0\n\
                    HYPRLAND_CMD=$'Hyprland --watchdog-fd 4'\n\
                    UWSM_FINALIZE_VARNAMES=$'A B\\nC'\n\
                    QUOTE=$'it\\'s \\x41'\n\
                    WAYLAND_DISPLAY=wayland-1\n\
                    EMPTY=\n\
                    not a var\n\
                    1BAD=x\n";
        let vars = parse(text);
        let get = |k: &str| {
            vars.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("DISPLAY"), Some(":0"));
        assert_eq!(get("WAYLAND_DISPLAY"), Some("wayland-1"));
        assert_eq!(get("HYPRLAND_CMD"), Some("Hyprland --watchdog-fd 4"));
        assert_eq!(get("UWSM_FINALIZE_VARNAMES"), Some("A B\nC"));
        assert_eq!(get("QUOTE"), Some("it's A"));
        assert_eq!(get("EMPTY"), Some(""));
        assert_eq!(get("1BAD"), None);
        assert_eq!(vars.len(), 6);
    }

    #[test]
    fn a_broken_escape_drops_only_that_variable() {
        let vars = parse("A=$'bad\\x'\nB=ok\n");
        assert_eq!(vars, vec![("B".to_string(), "ok".to_string())]);
    }

    /// The 2026-11-30 failure: the daemon started without the compositor's variables, and the
    /// app it launched inherited that. The launch must carry the session's.
    #[test]
    fn a_launch_carries_the_session_display() {
        let session = parse("WAYLAND_DISPLAY=wayland-1\nHYPRLAND_INSTANCE_SIGNATURE=abc\n");
        let mut cmd = Command::new("gtk-launch");
        cmd.env_remove("WAYLAND_DISPLAY")
            .env("KATNISS_PANEL_WORKER", "/bin/worker");
        apply_vars(&mut cmd, &session);
        let env: Vec<_> = cmd.get_envs().collect();
        assert!(env.contains(&(OsStr::new("WAYLAND_DISPLAY"), Some(OsStr::new("wayland-1")))));
        assert!(env.contains(&(
            OsStr::new("HYPRLAND_INSTANCE_SIGNATURE"),
            Some(OsStr::new("abc"))
        )));
        assert!(env.contains(&(
            OsStr::new("KATNISS_PANEL_WORKER"),
            Some(OsStr::new("/bin/worker"))
        )));
    }
}
