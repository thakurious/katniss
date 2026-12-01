//! Typing and clicking into a window (`docs/SELF-CARE.md` §10.2): `wtype` for keys, Hyprland's cursor and shortcut
//! dispatch for a click. What a keystroke can do depends on the window, so the window's app is part of the verdict.

use crate::exec::{Exec, Run};
use crate::shell::{Reach, Verdict};
use crate::windows::{addr_ok, dispatch, Window};
use crate::{Error, Result};

/// Apps she never types into: a terminal runs what is typed, a password manager and the polkit dialog hold secrets, the
/// lock screen is the person's.
pub const NO_KEYS: &[&str] = &[
    "ghostty",
    "foot",
    "kitty",
    "alacritty",
    "wezterm",
    "konsole",
    "xterm",
    "urxvt",
    "st-256color",
    "terminator",
    "tilix",
    "gnome-terminal",
    "xfce4-terminal",
    "terminal",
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
    "org.kde.polkit",
];

fn app_matches(class: &str, list: &[&str]) -> bool {
    let c = class.to_lowercase();
    list.iter().any(|a| c.contains(a))
}

const MODS: &[&str] = &["ctrl", "shift", "alt", "super", "logo"];

/// A combination like `ctrl+shift+t`: modifiers and one key. Returns (mods, key).
pub fn parse_combo(s: &str) -> Result<(Vec<String>, String)> {
    let parts: Vec<&str> = s
        .split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let (key, mods) = parts
        .split_last()
        .ok_or_else(|| Error::Invalid("an empty key combination".into()))?;
    let mods: Vec<String> = mods.iter().map(|m| m.to_lowercase()).collect();
    if let Some(bad) = mods.iter().find(|m| !MODS.contains(&m.as_str())) {
        return Err(Error::Invalid(format!(
            "{bad:?} isn't a modifier: ctrl, shift, alt, super"
        )));
    }
    let ok_key = key.len() == 1
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-=[];',./`\\".contains(c))
        || (key.starts_with('F') && key[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)))
        || matches!(
            key.to_lowercase().as_str(),
            "return"
                | "enter"
                | "escape"
                | "esc"
                | "tab"
                | "space"
                | "backspace"
                | "delete"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
                | "page_up"
                | "page_down"
                | "pageup"
                | "pagedown"
                | "insert"
                | "menu"
        );
    if !ok_key {
        return Err(Error::Invalid(format!("{key:?} isn't a key I can press")));
    }
    let key = match key.to_lowercase().as_str() {
        "enter" => "Return".to_string(),
        "esc" => "Escape".to_string(),
        "pageup" => "Page_Up".to_string(),
        "pagedown" => "Page_Down".to_string(),
        k if k.len() > 1 && !k.starts_with('f') || k == "space" => {
            let mut c = k.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        }
        _ => key.to_string(),
    };
    Ok((mods, key))
}

/// `wtype` arguments for a combination: `-M ctrl -M shift -k t -m shift -m ctrl`.
pub fn combo_argv(mods: &[String], key: &str) -> Vec<String> {
    let name = |m: &String| {
        if m == "super" {
            "logo".to_string()
        } else {
            m.clone()
        }
    };
    let mut v = vec!["wtype".to_string()];
    for m in mods {
        v.push("-M".into());
        v.push(name(m));
    }
    v.push("-k".into());
    v.push(key.to_string());
    for m in mods.iter().rev() {
        v.push("-m".into());
        v.push(name(m));
    }
    v
}

pub fn text_argv(text: &str) -> Vec<String> {
    vec!["wtype".into(), "--".into(), text.to_string()]
}

/// What typing `text` or pressing `combo` into this window can do.
pub fn verdict(w: &Window, text: Option<&str>, combo: Option<&(Vec<String>, String)>) -> Verdict {
    let mut v = Verdict::default();
    if app_matches(&w.class, NO_KEYS) {
        v.found.push((
            Reach::Never,
            format!(
                "I don't type into {}: it runs what is typed or holds secrets",
                w.class
            ),
        ));
        return v;
    }
    v.found
        .push((Reach::Write, format!("types into {}", w.class)));
    let submits_text = text.is_some_and(|t| t.contains('\n') || t.contains('\r'));
    let submits_combo = combo.is_some_and(|(_, k)| k == "Return");
    if submits_text || submits_combo {
        v.found.push((
            Reach::Outside,
            format!("Enter can send or submit in {}", w.class),
        ));
    }
    if let Some((mods, key)) = combo {
        let ctrl = mods.iter().any(|m| m == "ctrl");
        let alt = mods.iter().any(|m| m == "alt");
        let sup = mods.iter().any(|m| m == "super" || m == "logo");
        if (ctrl && matches!(key.to_lowercase().as_str(), "q" | "w")) || (alt && key == "F4") {
            v.found.push((
                Reach::Process,
                "that closes a tab, a window or the app".into(),
            ));
        }
        if sup {
            v.found.push((
                Reach::Unknown,
                "a Super shortcut is the desktop's, not the app's".into(),
            ));
        }
    }
    v
}

pub const BUTTONS: &[(&str, &str)] = &[
    ("left", "mouse:272"),
    ("right", "mouse:273"),
    ("middle", "mouse:274"),
];

/// A click at (x, y) inside the window (its own coordinates): the pointer is moved, the button pressed and released on that
/// window, and the pointer left where it is. **Not verified live** (`docs/API-NOTES.md`): Hyprland reports its own error if
/// the shortcut dispatch doesn't take a mouse button, and that error is returned.
pub fn click(exec: &dyn Exec, w: &Window, x: i64, y: i64, button: &str) -> Result<()> {
    if !addr_ok(&w.address) {
        return Err(Error::Invalid("that isn't a window handle".into()));
    }
    if x < 0 || y < 0 || x > w.size.0 || y > w.size.1 {
        return Err(Error::Invalid(format!(
            "({x}, {y}) is outside the window ({}×{})",
            w.size.0, w.size.1
        )));
    }
    let key = BUTTONS
        .iter()
        .find(|(b, _)| *b == button)
        .map(|(_, k)| *k)
        .ok_or_else(|| Error::Invalid("button is left, right or middle".into()))?;
    dispatch(
        exec,
        &format!(
            "hl.dsp.cursor.move({{ x = {}, y = {} }})",
            w.at.0 + x,
            w.at.1 + y
        ),
    )?;
    for state in ["down", "up"] {
        dispatch(exec, &format!("hl.dsp.send_key_state({{ mods = \"\", key = \"{key}\", state = \"{state}\", window = \"address:{}\" }})", w.address))?;
    }
    Ok(())
}

pub fn type_it(exec: &dyn Exec, argv: Vec<String>) -> Result<()> {
    let o = exec.run(&Run {
        argv,
        timeout: Some(std::time::Duration::from_secs(10)),
        ..Run::default()
    })?;
    if o.ok() {
        Ok(())
    } else {
        Err(Error::Io(format!("wtype: {}", o.stderr.trim())))
    }
}
