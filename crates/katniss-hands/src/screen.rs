//! Looking at a window (`docs/SELF-CARE.md` §10.2, D66): `grim` of one window or the screen. A screenshot is pixels, so
//! redaction can't clean it; it reaches the model only under the person's yes (a *look*, time-limited, for one window), never
//! for the apps in [`NO_LOOK`], and the file is kept a day.

use std::path::{Path, PathBuf};

use crate::exec::{Exec, Run};
use crate::windows::Window;
use crate::{Error, Result};

/// Windows she never looks at, however she is asked: secrets and the lock screen.
pub const NO_LOOK: &[&str] = &[
    "keepassxc",
    "bitwarden",
    "1password",
    "enpass",
    "pinentry",
    "polkit",
    "hyprpolkitagent",
    "gcr-prompter",
    "hyprlock",
    "swaylock",
];

pub fn may_look(w: &Window) -> std::result::Result<(), String> {
    let c = w.class.to_lowercase();
    let t = w.title.to_lowercase();
    if NO_LOOK.iter().any(|n| c.contains(n)) {
        return Err(format!("I don't look at {}: it holds secrets", w.class));
    }
    if t.contains("private browsing") || t.contains("incognito") || t.contains("inprivate") {
        return Err("I don't look at a private browsing window".into());
    }
    Ok(())
}

/// `grim -g "x,y wxh" out.png` for a window; the whole screen at half size (the model doesn't need more).
pub fn argv(w: Option<&Window>, out: &Path) -> Vec<String> {
    let mut v = vec!["grim".to_string()];
    match w {
        Some(w) => {
            v.push("-g".into());
            v.push(format!(
                "{},{} {}x{}",
                w.at.0,
                w.at.1,
                w.size.0.max(1),
                w.size.1.max(1)
            ));
        }
        None => {
            v.push("-s".into());
            v.push("0.5".into());
        }
    }
    v.push(out.to_string_lossy().into_owned());
    v
}

pub fn shots_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("actions/shots")
}

/// Takes the shot into `<data>/actions/shots/<time>.png` (0700 folder) and removes shots older than a day.
pub fn take(exec: &dyn Exec, data_dir: &Path, w: Option<&Window>, now: i64) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = shots_dir(data_dir);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    for e in std::fs::read_dir(&dir)?.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|a| a.as_secs() > 86_400);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let out = dir.join(format!("{now}-{}.png", std::process::id()));
    let o = exec.run(&Run {
        argv: argv(w, &out),
        timeout: Some(std::time::Duration::from_secs(15)),
        ..Run::default()
    })?;
    if !o.ok() {
        return Err(Error::Io(format!("grim: {}", o.stderr.trim())));
    }
    Ok(out)
}
