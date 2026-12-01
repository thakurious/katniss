//! `katniss-gateway`: the phone's HTTP, over `$XDG_RUNTIME_DIR/katniss/gateway.sock` (0600) for `tailscale serve`
//! (docs/PHONE.md). It reads the same config as the daemon (`[phone]`) and judges nothing itself.

use std::os::unix::fs::PermissionsExt;

use katniss_core::paths::{ensure_private_dir, Paths};
use katniss_gateway::{serve, Gateway, Link, Settings};

#[tokio::main]
async fn main() {
    let paths = Paths::from_env();
    let cfg = katniss_core::settings::load(&paths).unwrap_or_else(|e| {
        eprintln!("katniss-gateway: the config is unreadable ({e}); using the defaults");
        katniss_core::config::Config::default()
    });
    let sock = paths.runtime_dir.join("gateway.sock");
    if let Err(e) = ensure_private_dir(&paths.runtime_dir) {
        eprintln!(
            "katniss-gateway: can't make {}: {e}",
            paths.runtime_dir.display()
        );
        std::process::exit(1);
    }
    let _ = std::fs::remove_file(&sock);
    let listener = match tokio::net::UnixListener::bind(&sock) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("katniss-gateway: can't listen on {}: {e}", sock.display());
            std::process::exit(1);
        }
    };
    let _ = std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600));
    let settings = Settings::from_config(&cfg, &paths);
    eprintln!(
        "katniss-gateway: listening on {} (web app from {}; hosts: {})",
        sock.display(),
        settings.static_dir.display(),
        if settings.hosts.is_empty() {
            "loopback only".to_string()
        } else {
            settings.hosts.join(", ")
        }
    );
    let gw = Gateway::new(
        settings,
        Link {
            socket: paths.socket(),
        },
    );
    let server = tokio::spawn(serve(gw, listener));
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = async { match term.as_mut() { Some(t) => { t.recv().await; } None => std::future::pending::<()>().await } } => {}
        _ = server => {}
    }
    let _ = std::fs::remove_file(&sock);
}
