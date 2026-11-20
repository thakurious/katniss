//! Idle detection (PLAN A1.3, D15): a helper thread speaks Wayland `ext-idle-notify-v1` to the
//! compositor and reports `Idled` / `Resumed`; [`Idle`] turns those into the daemon's `IdleStart` /
//! `IdleEnd` events and the `status` answer.
//!
//! The compositor does the counting: we register one notification at `general.idle_after_secs` and
//! hear when input stops and when it comes back. Longer thresholds ("idle ≥ 20 min", §1.3) are
//! `idle_for()` against the recorded start. We ask for the *input* variant (version 2) so a playing
//! video or a call, which inhibits the screen from sleeping, doesn't count as the user being active.
//!
//! The daemon is a systemd user service, so it only sees the compositor if `WAYLAND_DISPLAY` was in
//! the user manager's environment when it started. When it isn't, or the compositor lacks the
//! protocol, the state says why (`status`, `doctor`) instead of the daemon failing.

use std::io::ErrorKind;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
    self, ExtIdleNotificationV1,
};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

use crate::state::{Daemon, SysEvent};

/// What the helper thread tells the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// Connected and registered: the compositor will now report input idleness.
    Watching,
    Idled,
    Resumed,
    /// No (more) idle information, with the reason to show.
    Unavailable(String),
}

/// Idle state as the daemon last heard it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idle {
    /// Seconds without input before the compositor says `Idled`.
    pub threshold_secs: u64,
    /// `None` until the helper connects; `Some(why)` while it can't.
    pub unavailable: Option<String>,
    pub watching: bool,
    /// `None`: unknown (not watching, or nothing heard yet). Jobs that need idle treat it as not idle.
    pub idle: Option<bool>,
    /// When the current idle stretch began (the `Idled` event minus the threshold).
    pub idle_since: Option<i64>,
    pub changed_at: Option<i64>,
}

impl Idle {
    pub fn new(threshold_secs: u64) -> Self {
        Self {
            threshold_secs,
            unavailable: Some("not connected yet".into()),
            watching: false,
            idle: None,
            idle_since: None,
            changed_at: None,
        }
    }

    /// Applies an update at `now` (unix seconds); returns the event to broadcast, if the idle bit
    /// changed. Repeated updates are no-ops, so a compositor that resends can't double-fire.
    pub fn apply(&mut self, u: Update, now: i64) -> Option<SysEvent> {
        match u {
            // Connected: until the compositor says otherwise the user is active (`Idled` only
            // comes after a full quiet threshold). If the user was already idle when we registered,
            // `Idled` arrives during setup, before `Watching`: keep what we learned.
            Update::Watching => {
                self.watching = true;
                self.unavailable = None;
                if self.idle.is_some() {
                    return None;
                }
                self.set(false, now)
            }
            Update::Resumed => {
                self.watching = true;
                self.unavailable = None;
                self.set(false, now)
            }
            Update::Idled => {
                self.watching = true;
                self.unavailable = None;
                self.set(true, now)
            }
            Update::Unavailable(why) => {
                self.watching = false;
                self.unavailable = Some(why);
                // Unknown is "not idle" for every consumer, so close an open idle stretch.
                let was_idle = self.idle == Some(true);
                self.idle = None;
                self.idle_since = None;
                self.changed_at = Some(now);
                was_idle.then_some(SysEvent::IdleEnd)
            }
        }
    }

    fn set(&mut self, idle: bool, now: i64) -> Option<SysEvent> {
        let before = self.idle;
        if before == Some(idle) {
            return None;
        }
        self.idle = Some(idle);
        self.changed_at = Some(now);
        if idle {
            // The compositor reports `Idled` after the threshold of quiet, so it began then.
            let secs = i64::try_from(self.threshold_secs).unwrap_or(i64::MAX);
            self.idle_since = Some(now.saturating_sub(secs));
            return Some(SysEvent::IdleStart);
        }
        self.idle_since = None;
        // None → false (first `Watching`, or a reconnect) is not an end: nothing was known idle.
        (before == Some(true)).then_some(SysEvent::IdleEnd)
    }

    /// Seconds idle at `now` (counting the quiet threshold), `None` when not idle or unknown.
    pub fn idle_for(&self, now: i64) -> Option<i64> {
        if self.idle == Some(true) {
            self.idle_since.map(|s| (now - s).max(0))
        } else {
            None
        }
    }

    pub fn status(&self, now: i64) -> Value {
        json!({
            "source": if self.watching { "wayland ext-idle-notify-v1" } else { "none" },
            "available": self.watching,
            "why": self.unavailable,
            "threshold_s": self.threshold_secs,
            "idle": self.idle,
            "idle_since": self.idle_since,
            "idle_for_s": self.idle_for(now),
            "changed_at": self.changed_at,
        })
    }
}

/// Where the compositor's socket is, from the two environment variables Wayland uses.
pub fn socket_path(display: Option<&str>, runtime_dir: Option<&str>) -> Result<PathBuf, String> {
    let display = display.filter(|d| !d.is_empty()).ok_or(
        "WAYLAND_DISPLAY isn't set in almanacd's environment; run `systemctl --user import-environment \
         WAYLAND_DISPLAY` (or start the compositor with it) and restart almanacd",
    )?;
    let p = PathBuf::from(display);
    if p.is_absolute() {
        return Ok(p);
    }
    let dir = runtime_dir
        .filter(|d| !d.is_empty())
        .ok_or("XDG_RUNTIME_DIR isn't set in almanacd's environment")?;
    Ok(PathBuf::from(dir).join(p))
}

/// Reports updates; shared because the reconnect loop also reports from outside the session.
pub type Sink = Arc<dyn Fn(Update) + Send + Sync>;

struct Wl {
    sink: Sink,
}

impl Dispatch<WlRegistry, GlobalListContents> for Wl {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as wayland_client::Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for Wl {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: <WlSeat as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for Wl {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotifierV1,
        _: <ExtIdleNotifierV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for Wl {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => (state.sink)(Update::Idled),
            ext_idle_notification_v1::Event::Resumed => (state.sink)(Update::Resumed),
            _ => {}
        }
    }
}

fn connect(path: &PathBuf) -> Result<Connection, String> {
    let stream = UnixStream::connect(path).map_err(|e| match e.kind() {
        ErrorKind::NotFound | ErrorKind::ConnectionRefused => format!(
            "no compositor at {} ({e}); is almanacd's WAYLAND_DISPLAY stale?",
            path.display()
        ),
        _ => format!("can't connect to {}: {e}", path.display()),
    })?;
    Connection::from_socket(stream).map_err(|e| format!("wayland handshake failed: {e}"))
}

/// One connection's life: connect, register for input idleness, report events until the compositor
/// goes away. Only returns on failure, with the reason.
pub fn session(path: &PathBuf, threshold: Duration, sink: &Sink) -> Result<(), String> {
    let conn = connect(path)?;
    let (globals, mut queue) = registry_queue_init::<Wl>(&conn)
        .map_err(|e| format!("couldn't read the compositor's globals: {e}"))?;
    let qh = queue.handle();
    let seat: WlSeat = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "the compositor has no wl_seat".to_string())?;
    let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=2, ()).map_err(|_| {
        "the compositor doesn't offer ext-idle-notify-v1; idle detection is off".to_string()
    })?;
    let ms = u32::try_from(threshold.as_millis()).unwrap_or(u32::MAX);
    // Version 2 adds the input-only variant that ignores idle inhibitors.
    let _notification = if wayland_client::Proxy::version(&notifier) >= 2 {
        notifier.get_input_idle_notification(ms, &seat, &qh, ())
    } else {
        notifier.get_idle_notification(ms, &seat, &qh, ())
    };
    let mut wl = Wl { sink: sink.clone() };
    // Flush the requests and wait until the compositor has seen them before claiming to watch.
    queue
        .roundtrip(&mut wl)
        .map_err(|e| format!("compositor refused the idle notification: {e}"))?;
    sink(Update::Watching);
    loop {
        queue
            .blocking_dispatch(&mut wl)
            .map_err(|e| format!("lost the compositor: {e}"))?;
    }
}

/// Starts the helper thread: connect, watch, and on any failure report why and retry (the compositor
/// may restart, or the socket appear later). Never panics the daemon.
pub fn spawn(d: Arc<Daemon>, threshold_secs: u64) {
    let sink: Sink = {
        let d = d.clone();
        Arc::new(move |u: Update| d.idle_update(u))
    };
    let result = std::thread::Builder::new()
        .name("almanac-idle".into())
        .spawn(move || {
            let mut wait = 2;
            loop {
                let target = socket_path(
                    std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
                    std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
                );
                let why = match target {
                    Err(why) => why,
                    Ok(path) => match session(&path, Duration::from_secs(threshold_secs), &sink) {
                        Err(why) => why,
                        Ok(()) => "idle watcher ended".into(),
                    },
                };
                eprintln!("almanacd: idle detection unavailable: {why}");
                sink(Update::Unavailable(why));
                std::thread::sleep(Duration::from_secs(wait));
                wait = (wait * 2).min(60);
            }
        });
    if let Err(e) = result {
        d.idle_update(Update::Unavailable(format!(
            "couldn't start the idle thread: {e}"
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;

    const T: u64 = 300;

    fn idle() -> Idle {
        Idle::new(T)
    }

    #[test]
    fn starts_unknown_and_says_why() {
        let i = idle();
        assert_eq!(i.idle, None);
        assert!(!i.watching);
        let s = i.status(1000);
        assert_eq!(s["available"], json!(false));
        assert_eq!(s["why"], json!("not connected yet"));
        assert_eq!(s["idle"], Value::Null);
    }

    #[test]
    fn watching_means_active_and_is_not_an_idle_end() {
        let mut i = idle();
        assert_eq!(i.apply(Update::Watching, 1000), None);
        assert_eq!(i.idle, Some(false));
        assert!(i.watching && i.unavailable.is_none());
    }

    #[test]
    fn idled_then_resumed_emits_one_start_and_one_end() {
        let mut i = idle();
        i.apply(Update::Watching, 1000);
        assert_eq!(i.apply(Update::Idled, 2000), Some(SysEvent::IdleStart));
        // The stretch began a full threshold before the compositor told us.
        assert_eq!(i.idle_since, Some(2000 - T as i64));
        assert_eq!(i.idle_for(2000), Some(T as i64));
        assert_eq!(i.idle_for(2600), Some(T as i64 + 600));
        assert_eq!(i.apply(Update::Resumed, 2700), Some(SysEvent::IdleEnd));
        assert_eq!(i.idle, Some(false));
        assert_eq!(i.idle_since, None);
        assert_eq!(i.idle_for(2800), None);
    }

    #[test]
    fn repeated_updates_do_not_double_fire_or_move_the_start() {
        let mut i = idle();
        i.apply(Update::Watching, 0);
        i.apply(Update::Idled, 1000);
        let since = i.idle_since;
        assert_eq!(i.apply(Update::Idled, 1500), None);
        assert_eq!(i.idle_since, since);
        i.apply(Update::Resumed, 2000);
        assert_eq!(i.apply(Update::Resumed, 2001), None);
        assert_eq!(i.apply(Update::Watching, 2002), None);
    }

    #[test]
    fn losing_the_compositor_closes_an_idle_stretch_and_reports_why() {
        let mut i = idle();
        i.apply(Update::Idled, 1000);
        let ev = i.apply(Update::Unavailable("lost the compositor".into()), 1100);
        assert_eq!(ev, Some(SysEvent::IdleEnd));
        assert_eq!(i.idle, None);
        assert_eq!(i.idle_for(1200), None);
        assert_eq!(i.status(1200)["why"], json!("lost the compositor"));
        // Unavailable while active ends nothing.
        let mut j = idle();
        j.apply(Update::Watching, 0);
        assert_eq!(j.apply(Update::Unavailable("x".into()), 1), None);
        // Reconnecting after an outage starts from "active" without an IdleEnd.
        assert_eq!(j.apply(Update::Watching, 2), None);
        assert_eq!(j.idle, Some(false));
    }

    #[test]
    fn already_idle_at_registration_stays_idle_when_watching_follows() {
        let mut i = idle();
        assert_eq!(i.apply(Update::Idled, 1000), Some(SysEvent::IdleStart));
        assert_eq!(i.apply(Update::Watching, 1000), None);
        assert_eq!(i.idle, Some(true));
        assert!(i.watching);
    }

    #[test]
    fn resumed_before_any_idle_is_not_an_end() {
        let mut i = idle();
        assert_eq!(i.apply(Update::Resumed, 5), None);
        assert_eq!(i.idle, Some(false));
    }

    #[test]
    fn socket_path_explains_each_missing_piece() {
        let e = socket_path(None, Some("/run/user/1000")).unwrap_err();
        assert!(e.contains("WAYLAND_DISPLAY"), "{e}");
        assert!(socket_path(Some(""), Some("/run")).is_err());
        let e = socket_path(Some("wayland-1"), None).unwrap_err();
        assert!(e.contains("XDG_RUNTIME_DIR"), "{e}");
        assert_eq!(
            socket_path(Some("wayland-1"), Some("/run/user/1000")).unwrap(),
            PathBuf::from("/run/user/1000/wayland-1")
        );
        assert_eq!(
            socket_path(Some("/tmp/w"), None).unwrap(),
            PathBuf::from("/tmp/w")
        );
    }

    fn collect() -> (Sink, mpsc::Receiver<Update>) {
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        (Arc::new(move |u| drop(tx.lock().unwrap().send(u))), rx)
    }

    #[test]
    fn a_missing_socket_is_reported_not_fatal() {
        let (sink, _rx) = collect();
        let e = session(
            &PathBuf::from("/nonexistent/almanac-wayland"),
            Duration::from_secs(1),
            &sink,
        )
        .unwrap_err();
        assert!(e.contains("no compositor"), "{e}");
    }

    // ---- a hand-rolled compositor: just enough Wayland wire protocol to serve our client ----

    fn put_u32(b: &mut Vec<u8>, v: u32) {
        b.extend_from_slice(&v.to_ne_bytes());
    }
    fn put_str(b: &mut Vec<u8>, s: &str) {
        put_u32(b, s.len() as u32 + 1);
        b.extend_from_slice(s.as_bytes());
        b.push(0);
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
    }
    fn msg(object: u32, opcode: u16, body: &[u8]) -> Vec<u8> {
        let mut m = Vec::new();
        put_u32(&mut m, object);
        put_u32(&mut m, ((8 + body.len() as u32) << 16) | u32::from(opcode));
        m.extend_from_slice(body);
        m
    }
    fn read_msg(s: &mut UnixStream) -> Option<(u32, u16, Vec<u8>)> {
        let mut h = [0u8; 8];
        s.read_exact(&mut h).ok()?;
        let object = u32::from_ne_bytes(h[0..4].try_into().unwrap());
        let word = u32::from_ne_bytes(h[4..8].try_into().unwrap());
        let (size, opcode) = ((word >> 16) as usize, (word & 0xffff) as u16);
        let mut body = vec![0u8; size - 8];
        s.read_exact(&mut body).ok()?;
        Some((object, opcode, body))
    }
    fn str_at(body: &[u8], at: usize) -> (String, usize) {
        let len = u32::from_ne_bytes(body[at..at + 4].try_into().unwrap()) as usize;
        let s = String::from_utf8_lossy(&body[at + 4..at + 4 + len - 1]).into_owned();
        (s, at + 4 + len.div_ceil(4) * 4)
    }

    /// Serves `globals` (name, interface, version), then for the first idle-notification request it
    /// sees, plays `script`. Returns the timeout the client asked for and which request it used.
    fn fake_compositor(
        listener: UnixListener,
        globals: &'static [(&'static str, u32)],
        script: &'static [u16],
    ) -> std::thread::JoinHandle<Option<(u32, &'static str)>> {
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().ok()?;
            let mut registry = 0;
            let mut bound: Vec<(u32, String)> = Vec::new(); // (object id, interface)
            let mut asked = None;
            while let Some((obj, op, body)) = read_msg(&mut s) {
                match (obj, op) {
                    // wl_display.get_registry(new_id)
                    (1, 1) => {
                        registry = u32::from_ne_bytes(body[0..4].try_into().unwrap());
                        for (i, (iface, ver)) in globals.iter().enumerate() {
                            let mut b = Vec::new();
                            put_u32(&mut b, i as u32 + 1);
                            put_str(&mut b, iface);
                            put_u32(&mut b, *ver);
                            s.write_all(&msg(registry, 0, &b)).ok()?;
                        }
                    }
                    // wl_display.sync(callback): answer done.
                    (1, 0) => {
                        let cb = u32::from_ne_bytes(body[0..4].try_into().unwrap());
                        s.write_all(&msg(cb, 0, &0u32.to_ne_bytes())).ok()?;
                        if asked.is_some() {
                            // Script played and setup answered: hang up, the client must report it.
                            std::thread::sleep(Duration::from_millis(100));
                            return asked;
                        }
                    }
                    // wl_registry.bind(name, interface, version, new_id)
                    (o, 0) if o == registry => {
                        let (iface, next) = str_at(&body[4..], 0);
                        let id = u32::from_ne_bytes(
                            body[4 + next + 4..4 + next + 8].try_into().unwrap(),
                        );
                        bound.push((id, iface));
                    }
                    // ext_idle_notifier_v1: 1 get_idle_notification, 2 get_input_idle_notification
                    (o, op @ (1 | 2))
                        if bound
                            .iter()
                            .any(|(id, i)| *id == o && i == "ext_idle_notifier_v1") =>
                    {
                        let notification = u32::from_ne_bytes(body[0..4].try_into().unwrap());
                        let ms = u32::from_ne_bytes(body[4..8].try_into().unwrap());
                        asked = Some((ms, if op == 2 { "input" } else { "any" }));
                        for ev in script {
                            s.write_all(&msg(notification, *ev, &[])).ok()?;
                        }
                        // The client's setup roundtrip (a sync) follows; hang up after answering it.
                    }
                    _ => {}
                }
            }
            asked
        })
    }

    fn socket(name: &str) -> (UnixListener, PathBuf) {
        let dir = std::env::temp_dir().join(format!("almanac-idle-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wayland-test");
        let _ = std::fs::remove_file(&path);
        (UnixListener::bind(&path).unwrap(), path)
    }

    const GOOD: &[(&str, u32)] = &[("wl_seat", 1), ("ext_idle_notifier_v1", 2)];

    #[test]
    fn end_to_end_idled_and_resumed_reach_the_sink_with_the_input_variant() {
        let (listener, path) = socket("e2e");
        // opcode 0 = idled, 1 = resumed
        let server = fake_compositor(listener, GOOD, &[0, 1, 0]);
        let (sink, rx) = collect();
        let client =
            std::thread::spawn(move || session(&path, Duration::from_millis(300_000), &sink));
        // The fake compositor says `idled` as soon as it sees the request, so the first events land
        // during setup, ahead of `Watching` (which follows the setup roundtrip).
        let got: Vec<Update> = (0..4)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).expect("update"))
            .collect();
        assert_eq!(
            got,
            [
                Update::Idled,
                Update::Resumed,
                Update::Idled,
                Update::Watching
            ]
        );
        // The compositor hanging up surfaces as an error with a reason, not a panic or a hang.
        let e = client.join().unwrap().unwrap_err();
        assert!(e.contains("lost the compositor"), "{e}");
        let asked = server.join().unwrap();
        assert_eq!(
            asked,
            Some((300_000, "input")),
            "client asked for input idleness at 300 s"
        );
    }

    #[test]
    fn a_compositor_without_the_protocol_gives_a_clear_reason() {
        let (listener, path) = socket("noproto");
        let _server = fake_compositor(listener, &[("wl_seat", 1)], &[]);
        let (sink, _rx) = collect();
        let e = session(&path, Duration::from_secs(1), &sink).unwrap_err();
        assert!(e.contains("ext-idle-notify-v1"), "{e}");
    }

    #[test]
    fn a_compositor_that_hangs_up_is_an_error_with_a_reason() {
        let (listener, path) = socket("hangup");
        std::thread::spawn(move || drop(listener.accept()));
        let (sink, _rx) = collect();
        let e = session(&path, Duration::from_secs(1), &sink).unwrap_err();
        assert!(!e.is_empty(), "{e}");
    }
}
