//! The two pieces of the systemd protocol `katnissd` needs, without libsystemd: `sd_notify` (READY,
//! WATCHDOG, STATUS, STOPPING) and socket activation (`LISTEN_FDS`).

use std::os::unix::net::UnixDatagram;
use std::time::Duration;

/// Sends `state` to `$NOTIFY_SOCKET`. A no-op outside systemd.
pub fn notify(state: &str) {
    let Some(path) = std::env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    let Ok(sock) = UnixDatagram::unbound() else {
        return;
    };
    let bytes = path.as_encoded_bytes();
    let sent = if let Some(name) = bytes.strip_prefix(b"@") {
        use std::os::linux::net::SocketAddrExt;
        std::os::unix::net::SocketAddr::from_abstract_name(name)
            .and_then(|addr| sock.send_to_addr(state.as_bytes(), &addr))
    } else {
        sock.send_to(state.as_bytes(), &path)
    };
    if let Err(e) = sent {
        eprintln!("katnissd: sd_notify failed: {e}");
    }
}

/// How often to send `WATCHDOG=1`: half of `$WATCHDOG_USEC`, if systemd set it for this process.
pub fn watchdog_interval() -> Option<Duration> {
    let usec: u64 = std::env::var("WATCHDOG_USEC").ok()?.parse().ok()?;
    if let Ok(pid) = std::env::var("WATCHDOG_PID") {
        if pid.parse::<u32>().ok()? != std::process::id() {
            return None;
        }
    }
    (usec > 0).then(|| Duration::from_micros(usec / 2))
}

/// Whether `LISTEN_PID` / `LISTEN_FDS` say systemd passed exactly one socket to process `me`.
fn activated(listen_pid: Option<&str>, listen_fds: Option<&str>, me: u32) -> bool {
    listen_pid.and_then(|p| p.parse::<u32>().ok()) == Some(me)
        && listen_fds.and_then(|n| n.parse::<u32>().ok()) == Some(1)
}

/// The listening socket systemd passed in (fd 3), if any. The variables are removed so children
/// (`claude -p`, the transcriber) never inherit them.
pub fn take_listener() -> Option<std::os::unix::net::UnixListener> {
    let pid = std::env::var("LISTEN_PID").ok();
    let fds = std::env::var("LISTEN_FDS").ok();
    for var in ["LISTEN_PID", "LISTEN_FDS", "LISTEN_FDNAMES"] {
        // SAFETY-free: `remove_var` is safe in edition 2021; this runs before any thread starts.
        std::env::remove_var(var);
    }
    if !activated(pid.as_deref(), fds.as_deref(), std::process::id()) {
        return None;
    }
    // SD_LISTEN_FDS_START == 3. systemd guarantees fd 3 is the socket from `katnissd.socket` and that
    // nothing else owns it; this is the only `unsafe` in Katniss (same as Katniss's katniss-paneld).
    #[allow(unsafe_code)]
    let listener = unsafe {
        use std::os::fd::FromRawFd;
        std::os::unix::net::UnixListener::from_raw_fd(3)
    };
    Some(listener)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_needs_our_pid_and_one_fd() {
        assert!(activated(Some("42"), Some("1"), 42));
        assert!(
            !activated(Some("41"), Some("1"), 42),
            "another process's fds"
        );
        assert!(
            !activated(Some("42"), Some("2"), 42),
            "only one socket is expected"
        );
        assert!(!activated(None, Some("1"), 42));
        assert!(!activated(Some("42"), None, 42));
        assert!(!activated(Some("x"), Some("1"), 42));
    }

    #[test]
    fn notify_reaches_a_datagram_socket() {
        let dir = std::env::temp_dir().join(format!("katniss-notify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notify");
        let rx = UnixDatagram::bind(&path).unwrap();
        // The variable is process-wide; this is the only test that sets it.
        std::env::set_var("NOTIFY_SOCKET", &path);
        notify("READY=1");
        std::env::remove_var("NOTIFY_SOCKET");
        let mut buf = [0u8; 64];
        let n = rx.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"READY=1");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
