//! `katniss phone …` (A33, D67): pair, list, revoke and look at the phone from the terminal. The same `phone {action}` op
//! she uses, through the daemon. Pairing shows the code and a QR (the installed `qrencode`, no library) and waits for the
//! laptop's own yes: the person types it here, or answers the card in the console.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use anyhow::bail;
use clap::Subcommand;
use katniss_core::paths::Paths;
use serde_json::{json, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum PhoneCmd {
    /// Make a one-time code (five minutes, one use) and a QR for it, then wait for the phone and ask you to allow it.
    Pair {
        /// Write the QR as an SVG image to this file.
        #[arg(long)]
        svg: Option<PathBuf>,
        /// Write the QR as a PNG image to this file.
        #[arg(long)]
        png: Option<PathBuf>,
        /// Print the code and stop; allow the phone later with `katniss phone approve`.
        #[arg(long)]
        no_wait: bool,
    },
    /// Say yes (or `--no`) to a phone that is pairing.
    Approve {
        /// The number `katniss phone list` shows (the only one waiting by default).
        pairing: Option<i64>,
        #[arg(long)]
        no: bool,
    },
    /// The paired phones, and any waiting for your yes.
    List,
    /// Remove a phone: it is cut off within two seconds and pairing again is the only way back.
    Revoke {
        /// Words of its name, or its id (the only phone by default).
        device: Option<String>,
    },
    /// Whether the phone gateway is running, what is paired, whether the phone is paused.
    Status,
    /// Make the token for the "Ask Katniss" Siri Shortcut (shown once; a new one ends the old one; `--off` ends it).
    Token {
        /// Words of the phone's name (the only phone by default).
        device: Option<String>,
        /// End the Shortcut's token instead of making one.
        #[arg(long)]
        off: bool,
        /// Write the QR of the token as an SVG image to this file.
        #[arg(long)]
        svg: Option<PathBuf>,
    },
    /// Send the phone a test notification.
    Test {
        /// Words of the phone's name (the only phone by default).
        device: Option<String>,
    },
    /// Refuse every phone request for a while.
    Pause {
        #[arg(long, default_value_t = 60)]
        minutes: i64,
    },
    /// End a pause.
    Resume,
}

fn qrencode() -> String {
    std::env::var("KATNISS_QRENCODE_BIN").unwrap_or_else(|_| "qrencode".into())
}

/// `qrencode <args> <text>`; `None` when it isn't installed or failed.
fn qr(args: &[&str], text: &str) -> Option<std::process::Output> {
    Command::new(qrencode())
        .args(args)
        .arg(text)
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &PhoneCmd) -> anyhow::Result<ExitCode> {
    let mut c = Client::connect(&paths.socket())?;
    match cmd {
        PhoneCmd::Pair { svg, png, no_wait } => {
            return pair(cli, &mut c, svg.as_deref(), png.as_deref(), *no_wait)
        }
        PhoneCmd::Approve { pairing, no } => {
            let id = match pairing {
                Some(p) => *p,
                None => {
                    let l = c.call("phone", json!({"action": "list"}))?;
                    let ids: Vec<i64> = l["asking"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|a| a["pairing"].as_i64())
                        .collect();
                    match ids.as_slice() {
                        [one] => *one,
                        [] => bail!("no phone is waiting for your yes"),
                        _ => {
                            bail!("more than one phone is waiting: name it (`katniss phone list`)")
                        }
                    }
                }
            };
            let r = c.call("phone_approve", json!({"pairing": id, "yes": !no}))?;
            crate::print(cli.json, &r, || {
                format!("{}\n", r["said"].as_str().unwrap_or("Done."))
            });
        }
        PhoneCmd::List => {
            let r = c.call("phone", json!({"action": "list"}))?;
            crate::print(cli.json, &r, || list_text(&r));
        }
        PhoneCmd::Revoke { device } => {
            let r = c.call("phone", json!({"action": "revoke", "device": device}))?;
            crate::print(cli.json, &r, || {
                format!("{}\n", r["said"].as_str().unwrap_or("Removed."))
            });
        }
        PhoneCmd::Status => {
            let r = c.call("phone", json!({"action": "list"}))?;
            let sock = paths.runtime_dir.join("gateway.sock");
            let up = std::os::unix::net::UnixStream::connect(&sock).is_ok();
            let cfg = katniss_core::settings::load(paths).unwrap_or_default();
            let mut v = r.clone();
            v["gateway"] = json!({"socket": sock, "running": up});
            v["enabled"] = json!(cfg.phone.enabled);
            v["host"] = json!(cfg.phone.host);
            crate::print(cli.json, &v, || {
                format!(
                    "phone.enabled: {}\nserved name: {}\ngateway: {} ({})\n{}",
                    cfg.phone.enabled,
                    if cfg.phone.host.is_empty() {
                        "(not set: only localhost)"
                    } else {
                        &cfg.phone.host
                    },
                    if up {
                        "running"
                    } else {
                        "not running (systemctl --user start katniss-gateway)"
                    },
                    sock.display(),
                    list_text(&r)
                )
            });
        }
        PhoneCmd::Token { device, off, svg } => {
            let r = c.call("phone_token", json!({"device": device, "off": off}))?;
            crate::print(cli.json, &r, || token_text(&r, svg.as_deref()));
        }
        PhoneCmd::Test { device } => {
            let r = c.call("phone", json!({"action": "test", "device": device}))?;
            crate::print(cli.json, &r, || {
                format!("{}\n", r["said"].as_str().unwrap_or("Sent."))
            });
        }
        PhoneCmd::Pause { minutes } => {
            let r = c.call("phone", json!({"action": "pause", "minutes": minutes}))?;
            crate::print(cli.json, &r, || {
                format!("{}\n", r["said"].as_str().unwrap_or("Paused."))
            });
        }
        PhoneCmd::Resume => {
            let r = c.call("phone", json!({"action": "resume"}))?;
            crate::print(cli.json, &r, || {
                format!("{}\n", r["said"].as_str().unwrap_or("Resumed."))
            });
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// The Shortcut's token, once: the token, the whole header, the address and a QR of the token (a Shortcut can *Scan QR/Barcode*).
fn token_text(r: &Value, svg: Option<&std::path::Path>) -> String {
    let Some(token) = r["token"].as_str() else {
        return format!("{}\n", r["said"].as_str().unwrap_or("Done."));
    };
    let mut out = format!(
        "Shortcut token (shown once; a new one ends the old one):\n{token}\n\nHeader:  Authorization: Bearer {token}\nAddress: {}\n",
        r["url"].as_str().unwrap_or("(set phone.host to see the address)")
    );
    match qr(&["-t", "ANSIUTF8"], token) {
        Some(o) => out.push_str(&format!(
            "\nQR of the token (in the Shortcut: Scan QR/Barcode):\n{}\n",
            String::from_utf8_lossy(&o.stdout)
        )),
        None => out.push_str(
            "\n(qrencode isn't installed, so there is no QR here: `sudo pacman -S qrencode`.)\n",
        ),
    }
    if let Some(path) = svg {
        let own = qr(&["-t", "SVG", "-o", "-"], token)
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .or_else(|| r["qr_svg"].as_str().map(str::to_string));
        match own.and_then(|s| std::fs::write(path, s).ok()) {
            Some(()) => out.push_str(&format!("QR written to {}\n", path.display())),
            None => out.push_str("Couldn't write the SVG: qrencode isn't installed.\n"),
        }
    }
    out
}

fn list_text(r: &Value) -> String {
    let mut out = String::new();
    for d in r["devices"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "{:<10} {:<24} {:<9} seen {}\n",
            d["id"].as_str().unwrap_or(""),
            d["name"].as_str().unwrap_or(""),
            d["kind"].as_str().unwrap_or(""),
            d["seen"]
                .as_i64()
                .map_or("never".to_string(), |t| format!("{t} (unix time)"))
        ));
    }
    for a in r["asking"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "waiting for your yes: #{} {} ({} {})   `katniss phone approve {}`\n",
            a["pairing"],
            a["name"].as_str().unwrap_or(""),
            a["login"].as_str().unwrap_or(""),
            a["ip"].as_str().unwrap_or(""),
            a["pairing"]
        ));
    }
    if out.is_empty() {
        out.push_str("No phone is paired. `katniss phone pair` makes a code.\n");
    }
    if r["paused"] == json!(true) {
        out.push_str("The phone is paused (`katniss phone resume`).\n");
    }
    out
}

fn pair(
    cli: &crate::Cli,
    c: &mut Client,
    svg: Option<&std::path::Path>,
    png: Option<&std::path::Path>,
    no_wait: bool,
) -> anyhow::Result<ExitCode> {
    let r = c.call("phone", json!({"action": "pair"}))?;
    let code = r["shown"].as_str().unwrap_or("").to_string();
    let url = r["url"].as_str().map(str::to_string);
    if cli.json {
        crate::print(true, &r, String::new);
    } else {
        println!("Pairing code: {code}   (one use, five minutes)");
        match &url {
            None => println!("No served name is set (phone.host), so there is no link or QR: type the code on the phone."),
            Some(u) => {
                println!("{u}");
                match qr(&["-t", "ANSIUTF8"], u) {
                    Some(o) => println!("{}", String::from_utf8_lossy(&o.stdout)),
                    None => println!("(qrencode isn't installed, so there is no QR here: `sudo pacman -S qrencode`. The link and the code above work.)"),
                }
            }
        }
    }
    if let (Some(u), Some(path)) = (&url, svg) {
        // This terminal's own qrencode first; the daemon's picture (in the reply) when there is none here.
        let own = qr(&["-t", "SVG", "-o", "-"], u)
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string());
        match own.or_else(|| r["qr_svg"].as_str().map(str::to_string)) {
            Some(s) => {
                std::fs::write(path, s)?;
                println!("QR written to {}", path.display());
            }
            None => println!("Couldn't write the SVG: qrencode isn't installed."),
        }
    }
    if let (Some(u), Some(path)) = (&url, png) {
        let ok = Command::new(qrencode())
            .args(["-t", "PNG", "-o"])
            .arg(path)
            .arg(u)
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        println!(
            "{}",
            if ok {
                format!("QR written to {}", path.display())
            } else {
                "Couldn't write the PNG: qrencode isn't installed.".into()
            }
        );
    }
    if (svg.is_some() || png.is_some()) && url.is_none() {
        println!("No QR image: set phone.host (the name `tailscale serve` answers to) first.");
    }
    if no_wait {
        return Ok(ExitCode::SUCCESS);
    }
    // Wait for the phone, then ask the person (the same yes the console's card takes).
    let end = Instant::now() + Duration::from_secs(300);
    println!("Waiting for the phone… (Ctrl-C to stop; the code ends by itself)");
    while Instant::now() < end {
        let l = c.call("phone", json!({"action": "list"}))?;
        if let Some(a) = l["asking"].as_array().and_then(|a| a.first()) {
            let id = a["pairing"].as_i64().unwrap_or(0);
            print!(
                "A phone named {} is pairing from {} {}. Allow? [y/N] ",
                a["name"].as_str().unwrap_or("?"),
                a["login"].as_str().unwrap_or(""),
                a["ip"].as_str().unwrap_or("")
            );
            std::io::stdout().flush()?;
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line)?;
            let yes = matches!(line.trim().to_lowercase().as_str(), "y" | "yes");
            let r = c.call("phone_approve", json!({"pairing": id, "yes": yes}));
            match r {
                Ok(r) => println!("{}", r["said"].as_str().unwrap_or("Done.")),
                Err(e) => println!("{e}"),
            }
            return Ok(ExitCode::SUCCESS);
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    println!("The code ran out. `katniss phone pair` makes another.");
    Ok(ExitCode::FAILURE)
}
