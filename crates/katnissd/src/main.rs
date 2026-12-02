//! `katnissd`: the Katniss daemon (PLAN §1.1). Today it owns the database, recovers interrupted jobs,
//! serves the socket API, follows sleep/lock/power/network over D-Bus and keeps systemd's watchdog fed.
//! Collectors (A2), the LLM lanes (A3) and the rest attach to this skeleton.

mod act;
mod agent;
mod agent_ops;
mod ask;
mod assistant;
mod attach;
mod capture;
mod clips;
mod connectors;
mod dayclose;
mod detect;
mod ears;
mod embedding;
mod face;
mod gpu;
mod hands;
mod idle;
mod indexing;
mod learning;
mod levels;
mod machine;
mod meetings;
mod ops;
mod phone;
mod routines;
mod runner;
mod said;
mod selfcare;
mod server;
mod settings_ops;
mod social;
mod state;
mod system;
mod systemd;
mod t3;
mod t3_ops;
mod todos_watch;
mod trace;
mod understand;
mod vault;
mod voice_ops;
mod voice_warm;
mod voiceprint;
mod wake;
mod worklog;

use std::os::unix::fs::PermissionsExt;
use std::process::ExitCode;
use std::sync::Arc;

use katniss_core::day::DayClock;
use katniss_core::paths::{ensure_private_dir, Paths};
use katniss_core::{db, jobs};

use crate::state::{now, Daemon};

/// sysexits EX_CONFIG: the unit sets `RestartPreventExitStatus=78` so a bad config doesn't loop.
const EX_CONFIG: u8 = 78;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("katnissd {}", katniss_core::VERSION);
        return ExitCode::SUCCESS;
    }
    // Before any thread exists: take the systemd socket and clear its variables.
    let activated = systemd::take_listener();
    // Still single-threaded: systemd starts us at boot before the session's PATH exists (no `~/.local/bin`).
    if let Some(home) = std::env::var_os("HOME") {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::set_var(
            "PATH",
            path_with_user_bins(&path, std::path::Path::new(&home)),
        );
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("katnissd: can't start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    rt.block_on(run(activated))
}

/// `path` with the user's own program directories added at the end when missing, so the agents she starts
/// (`claude`, `opencode`) are found even when systemd started the daemon before the desktop session set `PATH`.
fn path_with_user_bins(path: &std::ffi::OsStr, home: &std::path::Path) -> std::ffi::OsString {
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(path).collect();
    for extra in [home.join(".local/bin")] {
        if !dirs.contains(&extra) {
            dirs.push(extra);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| path.to_owned())
}

fn fail(code: u8, msg: String) -> ExitCode {
    eprintln!("katnissd: {msg}");
    systemd::notify(&format!("STATUS={msg}"));
    ExitCode::from(code)
}

async fn run(activated: Option<std::os::unix::net::UnixListener>) -> ExitCode {
    // Before anything is served: a SIGTERM arriving during start-up must still shut down cleanly.
    let signals = ShutdownSignals::install();
    let paths = Paths::from_env();
    let config = match katniss_core::settings::load(&paths) {
        Ok(c) => c,
        Err(e) => return fail(EX_CONFIG, format!("config error, not starting: {e}")),
    };
    let tz = match config.timezone() {
        Ok(tz) => tz,
        Err(e) => return fail(EX_CONFIG, format!("config error, not starting: {e}")),
    };
    let clock = DayClock::new(tz, config.day_starts_at());
    let conn = match db::open(&paths.db_file()) {
        Ok(c) => c,
        Err(e) => return fail(1, format!("database {}: {e}", paths.db_file().display())),
    };
    match jobs::recover(&conn, now()) {
        Ok(0) => {}
        Ok(n) => eprintln!("katnissd: requeued {n} job(s) interrupted by the last stop"),
        Err(e) => return fail(1, format!("job recovery failed: {e}")),
    }

    let (listener, owned_socket) = match activated {
        Some(l) => (l, false),
        None => match bind(&paths) {
            Ok(l) => (l, true),
            Err(e) => return fail(1, e),
        },
    };
    let listener = match listener
        .set_nonblocking(true)
        .and_then(|()| tokio::net::UnixListener::from_std(listener))
    {
        Ok(l) => l,
        Err(e) => return fail(1, format!("socket: {e}")),
    };

    trace::init(&paths.cache_dir);
    let d = Arc::new(Daemon::new(paths.clone(), config, clock, conn));
    tokio::spawn(server::serve(d.clone(), listener));
    tokio::spawn(system::run(d.clone()));
    idle::spawn(d.clone(), d.config.general.idle_after_secs);
    let runner = runner::start(d.clone());
    todos_watch::spawn(d.clone());
    capture::spawn(d.clone());
    detect::spawn(d.clone());
    worklog::spawn(d.clone());
    connectors::spawn(d.clone());
    social::spawn(d.clone());
    t3_ops::spawn(d.clone());
    face::spawn(d.clone());
    routines::run::spawn(d.clone());
    assistant::engine::init(&d);
    phone::start(d.clone());
    wake::spawn(d.clone());
    if let Some(every) = systemd::watchdog_interval() {
        tokio::spawn(watchdog(d.clone(), every));
    }
    systemd::notify("READY=1\nSTATUS=running");
    eprintln!(
        "katnissd {} ready on {}",
        katniss_core::VERSION,
        paths.socket().display()
    );

    signals.wait().await;
    systemd::notify("STOPPING=1");
    // The turn she is answering finishes first; what could not is recorded and told after the start (assistant/lost.rs).
    {
        let d = d.clone();
        let _ = tokio::task::spawn_blocking(move || assistant::lost::drain(&d)).await;
    }
    // Running collectors finish their current unit first, so the checkpoint can truncate the WAL.
    let ended = {
        let runner = runner.clone();
        tokio::task::spawn_blocking(move || runner.stop_and_wait(std::time::Duration::from_secs(5)))
            .await
            .unwrap_or(false)
    };
    if !ended {
        eprintln!("katnissd: a job was still running after 5 s; stopping anyway");
    }
    d.flush("shutdown");
    if owned_socket {
        let _ = std::fs::remove_file(paths.socket());
    }
    ExitCode::SUCCESS
}

/// Binds the socket ourselves (no systemd activation): directory 0700, socket 0600, a stale socket
/// replaced, a live daemon left alone.
fn bind(paths: &Paths) -> Result<std::os::unix::net::UnixListener, String> {
    let path = paths.socket();
    ensure_private_dir(&paths.runtime_dir)
        .map_err(|e| format!("{}: {e}", paths.runtime_dir.display()))?;
    if path.exists() {
        if std::os::unix::net::UnixStream::connect(&path).is_ok() {
            return Err(format!("another katnissd is running on {}", path.display()));
        }
        std::fs::remove_file(&path).map_err(|e| format!("stale {}: {e}", path.display()))?;
    }
    let l = std::os::unix::net::UnixListener::bind(&path)
        .map_err(|e| format!("bind {}: {e}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod {}: {e}", path.display()))?;
    Ok(l)
}

/// Pings systemd only while the database answers, so a wedged daemon gets restarted.
async fn watchdog(d: Arc<Daemon>, every: std::time::Duration) {
    let mut tick = tokio::time::interval(every);
    loop {
        tick.tick().await;
        let d2 = d.clone();
        let alive = tokio::task::spawn_blocking(move || {
            d2.db()
                .query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
                .is_ok()
        })
        .await
        .unwrap_or(false);
        if alive {
            systemd::notify("WATCHDOG=1");
        }
    }
}

/// SIGTERM and SIGINT handlers, installed once at the top of `run`.
struct ShutdownSignals(Option<(tokio::signal::unix::Signal, tokio::signal::unix::Signal)>);

impl ShutdownSignals {
    fn install() -> Self {
        use tokio::signal::unix::{signal, SignalKind};
        match (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            (Ok(t), Ok(i)) => Self(Some((t, i))),
            _ => Self(None),
        }
    }

    async fn wait(self) {
        let Some((mut term, mut int)) = self.0 else {
            // Without signal handlers, run until killed.
            std::future::pending::<()>().await;
            return;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
    }
}

#[cfg(test)]
mod path_tests {
    use super::path_with_user_bins;
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn the_users_bin_is_added_once() {
        let home = Path::new("/home/x");
        let bare = path_with_user_bins(OsStr::new("/usr/local/bin:/usr/bin"), home);
        assert_eq!(
            bare,
            OsStr::new("/usr/local/bin:/usr/bin:/home/x/.local/bin")
        );
        assert_eq!(path_with_user_bins(&bare, home), bare);
    }
}
