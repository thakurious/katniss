//! Windows (Hyprland 0.56, Lua dispatch; the shapes are in `docs/API-NOTES.md`). Window **titles never leave the machine**
//! (PLAN §1.10): the model gets the app, workspace and an opaque handle, and a title the person says ("the one with my
//! invoice") is matched here, on the host.

use serde_json::{json, Value};

use crate::exec::{Exec, Run};
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub address: String,
    pub class: String,
    /// Kept on the host: matched against what the person said, never returned to the model.
    pub title: String,
    pub workspace: i64,
    pub floating: bool,
    pub focused: bool,
    pub pid: i64,
    /// Top-left and size in layout coordinates.
    pub at: (i64, i64),
    pub size: (i64, i64),
}

impl Window {
    /// What the model may see.
    pub fn public(&self) -> Value {
        json!({"handle": self.address, "app": self.class, "workspace": self.workspace, "floating": self.floating, "focused": self.focused})
    }
}

pub fn parse_clients(json_text: &str, active: Option<&str>) -> Vec<Window> {
    let v: Value = serde_json::from_str(json_text).unwrap_or(Value::Null);
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|c| {
            c["mapped"].as_bool().unwrap_or(true) && !c["hidden"].as_bool().unwrap_or(false)
        })
        .filter_map(|c| {
            let address = c["address"].as_str()?.to_string();
            Some(Window {
                focused: active == Some(address.as_str()),
                address,
                class: c["class"].as_str().unwrap_or("").to_string(),
                title: c["title"].as_str().unwrap_or("").to_string(),
                workspace: c["workspace"]["id"].as_i64().unwrap_or(0),
                floating: c["floating"].as_bool().unwrap_or(false),
                pid: c["pid"].as_i64().unwrap_or(0),
                at: (
                    c["at"][0].as_i64().unwrap_or(0),
                    c["at"][1].as_i64().unwrap_or(0),
                ),
                size: (
                    c["size"][0].as_i64().unwrap_or(0),
                    c["size"][1].as_i64().unwrap_or(0),
                ),
            })
        })
        .collect()
}

fn hypr(exec: &dyn Exec, args: &[&str]) -> Result<crate::exec::Out> {
    exec.run(&Run {
        argv: std::iter::once("hyprctl")
            .chain(args.iter().copied())
            .map(String::from)
            .collect(),
        timeout: Some(std::time::Duration::from_secs(5)),
        ..Run::default()
    })
}

pub fn list(exec: &dyn Exec) -> Result<Vec<Window>> {
    let c = hypr(exec, &["-j", "clients"])?;
    if !c.ok() {
        return Err(Error::Io(format!("hyprctl clients: {}", c.stderr.trim())));
    }
    let a = hypr(exec, &["-j", "activewindow"])?;
    let active = serde_json::from_str::<Value>(&a.stdout)
        .ok()
        .and_then(|v| v["address"].as_str().map(String::from));
    Ok(parse_clients(&c.stdout, active.as_deref()))
}

pub enum Found<'a> {
    One(&'a Window),
    Many(Vec<&'a Window>),
    None,
}

fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// A window by what was said: `active`, a handle, the app ("chrome", "t3"), or words of its title; "on workspace 3" narrows.
pub fn resolve<'a>(ws: &'a [Window], said: &str, workspace: Option<i64>) -> Found<'a> {
    let s = said.trim();
    let pool: Vec<&Window> = ws
        .iter()
        .filter(|w| workspace.is_none_or(|n| w.workspace == n))
        .collect();
    if matches!(
        s.to_lowercase().as_str(),
        "active" | "focused" | "this" | "this one" | "current" | "the active one" | ""
    ) {
        return pool
            .iter()
            .find(|w| w.focused)
            .map_or(Found::None, |w| Found::One(w));
    }
    if let Some(w) = pool.iter().find(|w| w.address == s) {
        return Found::One(w);
    }
    let n = norm(s);
    let by_class: Vec<&Window> = pool
        .iter()
        .copied()
        .filter(|w| !n.is_empty() && norm(&w.class).contains(&n))
        .collect();
    let hits = if by_class.is_empty() {
        pool.iter()
            .copied()
            .filter(|w| !n.is_empty() && norm(&w.title).contains(&n))
            .collect()
    } else {
        by_class
    };
    match hits.len() {
        0 => Found::None,
        1 => Found::One(hits[0]),
        _ => {
            // Several of one app: the focused one first, then the rest.
            Found::Many(hits)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Focus,
    /// Move to a workspace (the window keeps focus off: the person's own focus is put back).
    Move(i64),
    /// Switch the view to a workspace.
    Workspace(i64),
    Float(&'static str),
    Close,
}

pub fn addr_ok(a: &str) -> bool {
    a.starts_with("0x")
        && a.len() > 2
        && a.len() <= 18
        && a[2..].chars().all(|c| c.is_ascii_hexdigit())
}

fn ws_ok(n: i64) -> Result<i64> {
    if (1..=99).contains(&n) {
        Ok(n)
    } else {
        Err(Error::Invalid(format!(
            "workspace {n} isn't between 1 and 99"
        )))
    }
}

pub fn dispatch(exec: &dyn Exec, lua: &str) -> Result<()> {
    let o = hypr(exec, &["dispatch", lua])?;
    let text = format!("{}{}", o.stdout, o.stderr);
    if text.lines().any(|l| l.starts_with("error")) || !o.ok() {
        return Err(Error::Io(format!("hyprland: {}", text.trim())));
    }
    Ok(())
}

/// Does `act` to `w` (and puts the person's focus back where it was when the act moved it).
pub fn apply(exec: &dyn Exec, act: &Act, w: Option<&Window>, all: &[Window]) -> Result<()> {
    let focus_lua = |a: &str| -> Result<String> {
        if addr_ok(a) {
            Ok(format!("hl.dsp.focus({{ window = \"address:{a}\" }})"))
        } else {
            Err(Error::Invalid("that isn't a window handle".into()))
        }
    };
    let before = all.iter().find(|x| x.focused).map(|x| x.address.clone());
    match act {
        Act::Workspace(n) => dispatch(
            exec,
            &format!("hl.dsp.focus({{ workspace = {} }})", ws_ok(*n)?),
        ),
        Act::Focus => dispatch(
            exec,
            &focus_lua(
                &w.ok_or_else(|| Error::Invalid("which window?".into()))?
                    .address,
            )?,
        ),
        Act::Float(mode) => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            if !addr_ok(&w.address) {
                return Err(Error::Invalid("that isn't a window handle".into()));
            }
            dispatch(
                exec,
                &format!(
                    "hl.dsp.window.float({{ action = \"{mode}\", window = \"address:{}\" }})",
                    w.address
                ),
            )
        }
        Act::Move(n) => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            let n = ws_ok(*n)?;
            // `window.move` has no window field: it moves the active one.
            dispatch(exec, &focus_lua(&w.address)?)?;
            let r = dispatch(exec, &format!("hl.dsp.window.move({{ workspace = {n} }})"));
            if let Some(b) = before.filter(|b| *b != w.address) {
                let _ = dispatch(exec, &focus_lua(&b)?);
            }
            r
        }
        Act::Close => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            dispatch(exec, &focus_lua(&w.address)?)?;
            let r = dispatch(exec, "hl.dsp.window.close()");
            if let Some(b) = before.filter(|b| *b != w.address) {
                let _ = dispatch(exec, &focus_lua(&b)?);
            }
            r
        }
    }
}
