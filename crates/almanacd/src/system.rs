//! System signals over D-Bus (PLAN A1.3): logind sleep with a delay inhibitor, session lock, UPower,
//! NetworkManager. Each watcher runs on its own and gives up quietly when its service is missing, so
//! a bare test bus (or a machine without UPower) only loses that one signal.
//!
//! Idle detection is not here: logind's `IdleHint` stays false on Hyprland without hypridle, and the
//! `ext-idle-notify-v1` route needs `wayland-client` (P-D15, waiting for the human).

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;

use zbus::export::futures_core::Stream;
use zbus::zvariant::{OwnedFd, OwnedObjectPath};

use crate::state::{now, Daemon, SysEvent};

#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login1 {
    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::Result<OwnedFd>;
    fn get_session(&self, id: &str) -> zbus::Result<OwnedObjectPath>;
    #[zbus(signal)]
    fn prepare_for_sleep(&self, start: bool) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Session",
    default_service = "org.freedesktop.login1"
)]
trait Session {
    #[zbus(property)]
    fn id(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn locked_hint(&self) -> zbus::Result<bool>;
    #[zbus(signal)]
    fn lock(&self) -> zbus::Result<()>;
    #[zbus(signal)]
    fn unlock(&self) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.UPower",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower"
)]
trait UPower {
    #[zbus(property)]
    fn on_battery(&self) -> zbus::Result<bool>;
}

#[zbus::proxy(
    interface = "org.freedesktop.UPower.Device",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower/devices/DisplayDevice"
)]
trait Battery {
    #[zbus(property)]
    fn percentage(&self) -> zbus::Result<f64>;
}

#[zbus::proxy(
    interface = "org.freedesktop.NetworkManager",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager"
)]
trait Network {
    #[zbus(property)]
    fn state(&self) -> zbus::Result<u32>;
}

/// NM_STATE_CONNECTED_SITE. NetworkManager only says CONNECTED_GLOBAL (70) when its own connectivity
/// check passes; on this machine the check reports "limited" while GitHub is reachable, so 70 would
/// leave every network job waiting forever. A job that really has no network fails and backs off.
const NM_CONNECTED_SITE: u32 = 60;

async fn next<S: Stream + Unpin>(s: &mut S) -> Option<S::Item> {
    poll_fn(|cx| Pin::new(&mut *s).poll_next(cx)).await
}

/// Connects to the system bus (`$DBUS_SYSTEM_BUS_ADDRESS` is honoured, which the tests use) and
/// starts every watcher.
pub async fn run(d: Arc<Daemon>) {
    let conn = match zbus::Connection::system().await {
        Ok(c) => c,
        Err(e) => {
            d.sys().bus = format!("unavailable: {e}");
            eprintln!("almanacd: no system bus ({e}); sleep, power and network signals are off");
            return;
        }
    };
    d.sys().bus = "connected".into();
    tokio::spawn(watch("sleep", sleep(d.clone(), conn.clone())));
    tokio::spawn(watch("lock", lock(d.clone(), conn.clone())));
    tokio::spawn(watch("power", power(d.clone(), conn.clone())));
    tokio::spawn(watch("network", network(d, conn)));
}

async fn watch(name: &str, task: impl std::future::Future<Output = zbus::Result<()>>) {
    if let Err(e) = task.await {
        eprintln!("almanacd: {name} watcher stopped: {e}");
    }
}

async fn take_inhibitor(d: &Daemon, m: &Login1Proxy<'_>) -> Option<OwnedFd> {
    match m
        .inhibit(
            "sleep",
            "Almanac",
            "Saving recordings and the database before sleep",
            "delay",
        )
        .await
    {
        Ok(fd) => {
            d.sys().inhibitor = true;
            Some(fd)
        }
        Err(e) => {
            d.sys().inhibitor = false;
            eprintln!("almanacd: no sleep inhibitor ({e}); flushing without a delay lock");
            None
        }
    }
}

/// `PrepareForSleep(true)`: stop starting jobs, flush, release the delay lock so sleep proceeds.
/// `PrepareForSleep(false)`: take the lock again and tell the day-close logic we woke (§1.3).
async fn sleep(d: Arc<Daemon>, conn: zbus::Connection) -> zbus::Result<()> {
    let m = Login1Proxy::new(&conn).await?;
    let mut signals = m.receive_prepare_for_sleep().await?;
    let mut inhibitor = take_inhibitor(&d, &m).await;
    while let Some(sig) = next(&mut signals).await {
        let Ok(args) = sig.args() else { continue };
        if args.start {
            {
                let mut sys = d.sys();
                sys.sleeping = true;
                sys.last_sleep_at = Some(now());
            }
            d.emit(SysEvent::Sleeping);
            let f = d.flush("sleep");
            drop(inhibitor.take());
            d.sys().inhibitor = false;
            eprintln!("almanacd: flushed for sleep in {} ms", f.took_ms);
        } else {
            {
                let mut sys = d.sys();
                sys.sleeping = false;
                sys.last_wake_at = Some(now());
            }
            d.emit(SysEvent::Woke);
            if inhibitor.is_none() {
                inhibitor = take_inhibitor(&d, &m).await;
            }
        }
    }
    Ok(())
}

async fn lock(d: Arc<Daemon>, conn: zbus::Connection) -> zbus::Result<()> {
    // `session/auto` resolves to the user's display session for a service outside any session, but
    // signals come from the session's real path, so look that up first.
    let auto = SessionProxy::builder(&conn)
        .path("/org/freedesktop/login1/session/auto")?
        .build()
        .await?;
    let id = auto.id().await?;
    let path = Login1Proxy::new(&conn).await?.get_session(&id).await?;
    let s = SessionProxy::builder(&conn).path(path)?.build().await?;
    let hint = s.locked_hint().await.ok();
    d.sys().locked = hint;
    let mut locks = s.receive_lock().await?;
    let mut unlocks = s.receive_unlock().await?;
    let mut hints = s.receive_locked_hint_changed().await;
    loop {
        let locked = tokio::select! {
            Some(_) = next(&mut locks) => true,
            Some(_) = next(&mut unlocks) => false,
            Some(c) = next(&mut hints) => match c.get().await { Ok(v) => v, Err(_) => continue },
            else => return Ok(()),
        };
        let changed = d.sys().locked.replace(locked) != Some(locked);
        if changed {
            d.emit(if locked {
                SysEvent::Locked
            } else {
                SysEvent::Unlocked
            });
        }
    }
}

async fn power(d: Arc<Daemon>, conn: zbus::Connection) -> zbus::Result<()> {
    let up = UPowerProxy::new(&conn).await?;
    let bat = BatteryProxy::new(&conn).await?;
    let (on_battery, pct) = (up.on_battery().await.ok(), bat.percentage().await.ok());
    {
        let mut sys = d.sys();
        sys.on_battery = on_battery;
        sys.battery_pct = pct;
    }
    let mut ac = up.receive_on_battery_changed().await;
    let mut pct = bat.receive_percentage_changed().await;
    loop {
        tokio::select! {
            Some(c) = next(&mut ac) => {
                if let Ok(v) = c.get().await {
                    d.sys().on_battery = Some(v);
                    d.emit(SysEvent::PowerChanged);
                }
            }
            Some(c) = next(&mut pct) => {
                if let Ok(v) = c.get().await {
                    d.sys().battery_pct = Some(v);
                }
            }
            else => return Ok(()),
        }
    }
}

async fn network(d: Arc<Daemon>, conn: zbus::Connection) -> zbus::Result<()> {
    let nm = NetworkProxy::new(&conn).await?;
    let online = nm.state().await.ok().map(|s| s >= NM_CONNECTED_SITE);
    d.sys().online = online;
    let mut states = nm.receive_state_changed().await;
    while let Some(c) = next(&mut states).await {
        let Ok(state) = c.get().await else { continue };
        let online = state >= NM_CONNECTED_SITE;
        if d.sys().online.replace(online) != Some(online) {
            d.emit(if online {
                SysEvent::NetworkUp
            } else {
                SysEvent::NetworkDown
            });
        }
    }
    Ok(())
}
