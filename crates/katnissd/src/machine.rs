//! The machine, for her (PLAN A22.5): `system_now` reads what the bar and the panel show (battery and power, network
//! and Wi-Fi, volume, brightness, lock, Do Not Disturb, a recorded call, load and memory); `machine_set` sets the volume,
//! mute and brightness (local and undone by setting them back). Volume is PipeWire's default sink (`wpctl`), brightness
//! the backlight (`brightnessctl`), Wi-Fi NetworkManager (`nmcli`). `KATNISS_FAKE_MACHINE` (a JSON file) stands in for
//! all three in tests, so a test never changes the real machine.

use std::process::Command;
use std::sync::Arc;

use katniss_core::proto::Code;
use serde_json::{json, Map, Value};

use crate::state::Daemon;

/// Volume, mute and brightness now: `(volume %, muted, brightness %)`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Levels {
    volume: Option<i64>,
    muted: Option<bool>,
    brightness: Option<i64>,
}

fn fake() -> Option<std::path::PathBuf> {
    std::env::var_os("KATNISS_FAKE_MACHINE").map(Into::into)
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

fn levels() -> Levels {
    if let Some(f) = fake() {
        let v: Value = std::fs::read_to_string(f)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        return Levels {
            volume: v["volume"].as_i64(),
            muted: v["muted"].as_bool(),
            brightness: v["brightness"].as_i64(),
        };
    }
    // "Volume: 0.60 [MUTED]"
    let (volume, muted) = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .map(|s| {
            let v = s
                .split_whitespace()
                .nth(1)
                .and_then(|x| x.parse::<f64>().ok())
                .map(|x| (x * 100.0).round() as i64);
            (v, Some(s.contains("MUTED")))
        })
        .unwrap_or((None, None));
    // "intel_backlight,backlight,100,25%,400"
    let brightness = run("brightnessctl", &["-m"]).and_then(|s| {
        s.lines()
            .next()?
            .split(',')
            .nth(3)?
            .trim_end_matches('%')
            .parse()
            .ok()
    });
    Levels {
        volume,
        muted,
        brightness,
    }
}

fn set(l: Levels) -> Result<(), String> {
    if let Some(f) = fake() {
        let v = json!({"volume": l.volume, "muted": l.muted, "brightness": l.brightness});
        return std::fs::write(f, v.to_string()).map_err(|e| e.to_string());
    }
    if let Some(v) = l.volume {
        let frac = format!("{:.2}", v.clamp(0, 100) as f64 / 100.0);
        run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &frac])
            .ok_or("the volume couldn't be set")?;
    }
    if let Some(m) = l.muted {
        run(
            "wpctl",
            &[
                "set-mute",
                "@DEFAULT_AUDIO_SINK@",
                if m { "1" } else { "0" },
            ],
        )
        .ok_or("mute couldn't be set")?;
    }
    if let Some(b) = l.brightness {
        // Never fully dark: the person couldn't see to undo it.
        let pct = format!("{}%", b.clamp(5, 100));
        run("brightnessctl", &["-q", "set", &pct]).ok_or("the brightness couldn't be set")?;
    }
    Ok(())
}

/// A level asked for: a number (0–100, or a fraction of 1), `up`/`down` (10 points), or `+n`/`-n`.
fn level(asked: &Value, now: Option<i64>) -> Result<i64, String> {
    let base = now.unwrap_or(50);
    match asked {
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(0.0);
            let x = if x > 0.0 && x < 1.0 { x * 100.0 } else { x };
            Ok(x.round().clamp(0.0, 100.0) as i64)
        }
        Value::String(s) => {
            let s = s.trim().to_lowercase();
            let s = s.trim_end_matches('%');
            match s {
                "up" => Ok((base + 10).min(100)),
                "down" => Ok((base - 10).max(0)),
                "max" => Ok(100),
                _ => {
                    if let Some(r) = s.strip_prefix('+') {
                        r.trim()
                            .parse::<i64>()
                            .map(|n| (base + n).min(100))
                            .map_err(|e| e.to_string())
                    } else if let Some(r) = s.strip_prefix('-') {
                        r.trim()
                            .parse::<i64>()
                            .map(|n| (base - n).max(0))
                            .map_err(|e| e.to_string())
                    } else {
                        s.parse::<f64>()
                            .map(|x| x.round().clamp(0.0, 100.0) as i64)
                            .map_err(|_| {
                                format!("{s:?} isn't a level: a number, up, down, +n or -n")
                            })
                    }
                }
            }
        }
        _ => Err("a level is a number, up, down, +n or -n".into()),
    }
}

/// `machine_set {volume?, mute?, brightness?}`.
pub fn machine_set(_d: &Arc<Daemon>, p: &Map<String, Value>) -> crate::ops::OpResult {
    let bad = |m: String| (Code::BadRequest, m);
    let before = levels();
    let mut after = Levels {
        volume: None,
        muted: None,
        brightness: None,
    };
    let mut said = Vec::new();
    if let Some(v) = p.get("volume").filter(|v| !v.is_null()) {
        let n = level(v, before.volume).map_err(bad)?;
        after.volume = Some(n);
        said.push(format!("Volume {n} percent"));
    }
    if let Some(m) = p.get("mute").and_then(Value::as_bool) {
        after.muted = Some(m);
        said.push(if m { "Muted".into() } else { "Unmuted".into() });
    }
    if let Some(b) = p.get("brightness").filter(|v| !v.is_null()) {
        let n = level(b, before.brightness).map_err(bad)?.max(5);
        after.brightness = Some(n);
        said.push(format!("Brightness {n} percent"));
    }
    if said.is_empty() {
        return Err(bad("say what: volume, mute or brightness".into()));
    }
    // A fake keeps the levels not asked for.
    let write = if fake().is_some() {
        Levels {
            volume: after.volume.or(before.volume),
            muted: after.muted.or(before.muted),
            brightness: after.brightness.or(before.brightness),
        }
    } else {
        after
    };
    set(write).map_err(|e| (Code::Internal, e))?;
    let mut undo = Map::new();
    if after.volume.is_some() {
        undo.insert("volume".into(), json!(before.volume));
    }
    if after.muted.is_some() {
        undo.insert("mute".into(), json!(before.muted));
    }
    if after.brightness.is_some() {
        undo.insert("brightness".into(), json!(before.brightness));
    }
    Ok(json!({
        "before": {"volume": before.volume, "muted": before.muted, "brightness": before.brightness},
        "after": {"volume": after.volume, "muted": after.muted, "brightness": after.brightness},
        "undo": {"op": "machine_set", "params": undo, "label": "the levels as they were"},
        "said": format!("{}.", said.join(", "))
    }))
}

/// `system_now {}`: the machine right now, in one look.
pub fn system_now(d: &Arc<Daemon>) -> crate::ops::OpResult {
    let l = levels();
    let (battery, on_battery, online, locked) = {
        let s = d.sys();
        (s.battery_pct, s.on_battery, s.online, s.locked)
    };
    // Read-only, so real even when the levels are a stand-in.
    let wifi = if std::env::var_os("KATNISS_FAKE_NETWORK").is_some() {
        None
    } else {
        run("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "dev"]).and_then(|s| {
            s.lines()
                .filter_map(|l| {
                    let mut f = l.splitn(3, ':');
                    let (ty, st, name) = (f.next()?, f.next()?, f.next()?);
                    (ty == "wifi" && st == "connected").then(|| name.to_string())
                })
                .next()
        })
    };
    let load = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok());
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mem = std::fs::read_to_string("/proc/meminfo").ok().map(|s| {
        let kb = |k: &str| -> Option<f64> {
            s.lines()
                .find(|l| l.starts_with(k))?
                .split_whitespace()
                .nth(1)?
                .parse()
                .ok()
        };
        (kb("MemTotal:"), kb("MemAvailable:"))
    });
    let (mem_total_gb, mem_used_pct) = match mem {
        Some((Some(t), Some(a))) if t > 0.0 => (
            Some((t / 1_048_576.0 * 10.0).round() / 10.0),
            Some(((t - a) / t * 100.0).round() as i64),
        ),
        _ => (None, None),
    };
    let dnd = crate::face::dnd();
    let call = crate::capture::get().recording();
    let mut said = Vec::new();
    if let Some(b) = battery {
        said.push(format!(
            "{b:.0} percent battery, {}",
            if on_battery == Some(true) {
                "on battery"
            } else {
                "plugged in"
            }
        ));
    }
    if let Some(w) = &wifi {
        said.push(format!("on Wi-Fi {w}"));
    } else if online == Some(false) {
        said.push("offline".into());
    }
    let said = if said.is_empty() {
        "Here's the machine.".to_string()
    } else {
        let mut s = said.join(", ");
        if let Some(c) = s.get(..1) {
            s = c.to_uppercase() + &s[1..];
        }
        s + "."
    };
    Ok(json!({
        "battery": {"percent": battery, "on_battery": on_battery},
        "network": {"online": online, "wifi": wifi},
        "volume": {"percent": l.volume, "muted": l.muted},
        "brightness": l.brightness,
        "locked": locked,
        "do_not_disturb": dnd,
        "call_recording": call,
        "load": {"one_minute": load, "cpus": cpus},
        "memory": {"total_gb": mem_total_gb, "used_percent": mem_used_pct},
        "said": said
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_is_a_number_a_step_or_a_fraction() {
        assert_eq!(level(&json!(40), Some(60)), Ok(40));
        assert_eq!(level(&json!(0.3), Some(60)), Ok(30));
        assert_eq!(level(&json!("up"), Some(60)), Ok(70));
        assert_eq!(level(&json!("down"), Some(5)), Ok(0));
        assert_eq!(level(&json!("-25"), Some(60)), Ok(35));
        assert_eq!(level(&json!("+50"), Some(60)), Ok(100));
        assert_eq!(level(&json!("45%"), None), Ok(45));
        assert!(level(&json!("loud"), Some(60)).is_err());
    }
}
