//! Everything the protocol needs from the machine, so each path of it is tested with a fake.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub trait Host {
    fn now(&self) -> i64;
    fn sleep(&self, d: Duration);
    /// Stops her units (those that are running).
    fn stop(&self, units: &[String]) -> Result<(), String>;
    /// Reloads unit files and starts her units.
    fn start(&self, units: &[String]) -> Result<(), String>;
    /// Ok when her daemon answers and her units are active, waiting up to `within` for that to become true.
    fn healthy(&self, within: Duration) -> Result<(), String>;
    /// A desktop notification: the person hears about a rollback even when the shell is what broke.
    fn notify(&self, title: &str, body: &str);
}

/// The real machine: `systemctl --user`, `notify-send`, and a probe the caller supplies (the daemon's `status` over its
/// socket; this crate does not speak its protocol).
pub struct SystemdHost {
    pub probe: Box<dyn Fn() -> Result<(), String> + Send + Sync>,
    /// Units that must be `active` for the machine to count as healthy.
    pub must_run: Vec<String>,
}

fn systemctl(args: &[&str]) -> Result<bool, String> {
    Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .map_err(|e| format!("systemctl: {e}"))
}

impl Host for SystemdHost {
    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }

    fn stop(&self, units: &[String]) -> Result<(), String> {
        for u in units {
            // A unit that isn't running is already stopped.
            systemctl(&["stop", u])?;
        }
        Ok(())
    }

    fn start(&self, units: &[String]) -> Result<(), String> {
        systemctl(&["daemon-reload"])?;
        for u in units {
            if !systemctl(&["start", u])? {
                return Err(format!("{u} would not start"));
            }
        }
        Ok(())
    }

    fn healthy(&self, within: Duration) -> Result<(), String> {
        let end = Instant::now() + within;
        loop {
            let down = self
                .must_run
                .iter()
                .find(|u| !systemctl(&["is-active", "--quiet", u]).unwrap_or(false));
            let why = match down {
                Some(u) => Err(format!("{u} isn't running")),
                None => (self.probe)(),
            };
            match why {
                Ok(()) => return Ok(()),
                Err(e) if Instant::now() >= end => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }

    fn notify(&self, title: &str, body: &str) {
        let _ = Command::new("notify-send")
            .args(["-a", "Katniss", "-u", "critical", title, body])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}
