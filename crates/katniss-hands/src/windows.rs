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
    pub pinned: bool,
    /// 0 none, 1 maximized, 2 fullscreen.
    pub fullscreen: i64,
    pub pid: i64,
    /// Top-left and size in layout coordinates.
    pub at: (i64, i64),
    pub size: (i64, i64),
}

impl Window {
    /// What the model may see.
    pub fn public(&self) -> Value {
        json!({"handle": self.address, "app": self.class, "workspace": self.workspace, "floating": self.floating, "focused": self.focused, "pinned": self.pinned, "fullscreen": self.fullscreen != 0})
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
                pinned: c["pinned"].as_bool().unwrap_or(false),
                fullscreen: c["fullscreen"].as_i64().unwrap_or(0),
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
    /// `mode` is "fullscreen" or "maximized"; `action` is "toggle", "set" or "unset".
    Fullscreen(&'static str, &'static str),
    /// Pinned windows follow you to every workspace (a toggle).
    Pin,
    Center,
    /// An exact size in pixels (floats the window first if it is tiled).
    Resize(i64, i64),
    /// An exact position in pixels, top left (a floating window).
    Place(i64, i64),
    /// To another monitor, by name.
    ToMonitor(String),
    /// Show or hide a special (scratch) workspace by name; acts on no window.
    Special(String),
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

fn target(w: &Window) -> Result<String> {
    if addr_ok(&w.address) {
        Ok(format!("address:{}", w.address))
    } else {
        Err(Error::Invalid("that isn't a window handle".into()))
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
            // `window.move` takes a window (probed live on 0.56.2, D83) and `follow = false` leaves your focus alone.
            dispatch(
                exec,
                &format!(
                    "hl.dsp.window.move({{ workspace = \"{n}\", follow = false, window = \"{}\" }})",
                    target(w)?
                ),
            )
        }
        Act::Fullscreen(mode, action) => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            if !matches!(*mode, "fullscreen" | "maximized")
                || !matches!(*action, "toggle" | "set" | "unset")
            {
                return Err(Error::Invalid("fullscreen mode or action unknown".into()));
            }
            dispatch(
                exec,
                &format!(
                    "hl.dsp.window.fullscreen({{ mode = \"{mode}\", action = \"{action}\", window = \"{}\" }})",
                    target(w)?
                ),
            )
        }
        Act::Pin => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            dispatch(
                exec,
                &format!("hl.dsp.window.pin({{ window = \"{}\" }})", target(w)?),
            )
        }
        Act::Center => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            dispatch(
                exec,
                &format!("hl.dsp.window.center({{ window = \"{}\" }})", target(w)?),
            )
        }
        Act::Resize(x, y) => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            if !(100..=10_000).contains(x) || !(100..=10_000).contains(y) {
                return Err(Error::Invalid("a size between 100 and 10000 pixels".into()));
            }
            let t = target(w)?;
            if !w.floating {
                dispatch(
                    exec,
                    &format!("hl.dsp.window.float({{ action = \"enable\", window = \"{t}\" }})"),
                )?;
            }
            dispatch(
                exec,
                &format!("hl.dsp.window.resize({{ x = {x}, y = {y}, window = \"{t}\" }})"),
            )
        }
        Act::Place(x, y) => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            if !(-5_000..=20_000).contains(x) || !(-5_000..=20_000).contains(y) {
                return Err(Error::Invalid("a position inside the screen".into()));
            }
            let t = target(w)?;
            if !w.floating {
                dispatch(
                    exec,
                    &format!("hl.dsp.window.float({{ action = \"enable\", window = \"{t}\" }})"),
                )?;
            }
            dispatch(
                exec,
                &format!("hl.dsp.window.move({{ x = {x}, y = {y}, window = \"{t}\" }})"),
            )
        }
        Act::ToMonitor(name) => {
            let w = w.ok_or_else(|| Error::Invalid("which window?".into()))?;
            if name.is_empty()
                || name.len() > 40
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
            {
                return Err(Error::Invalid("that isn't a monitor name".into()));
            }
            dispatch(
                exec,
                &format!(
                    "hl.dsp.window.move({{ monitor = \"{name}\", window = \"{}\" }})",
                    target(w)?
                ),
            )
        }
        Act::Special(name) => {
            if name.is_empty()
                || name.len() > 32
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            {
                return Err(Error::Invalid(
                    "a name of letters, digits and dashes".into(),
                ));
            }
            dispatch(
                exec,
                &format!("hl.dsp.workspace.toggle_special(\"{name}\")"),
            )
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

// ---- workspaces and monitors (read-only; no titles) -----------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Workspace {
    pub id: i64,
    pub name: String,
    pub monitor: String,
    pub windows: i64,
    pub layout: String,
}

impl Workspace {
    pub fn public(&self) -> Value {
        json!({"id": self.id, "name": self.name, "monitor": self.monitor, "windows": self.windows, "layout": self.layout})
    }
}

/// `lastwindowtitle` is dropped here: titles stay on the machine.
pub fn parse_workspaces(json_text: &str) -> Vec<Workspace> {
    let v: Value = serde_json::from_str(json_text).unwrap_or(Value::Null);
    let mut out: Vec<Workspace> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| Workspace {
            id: w["id"].as_i64().unwrap_or(0),
            name: w["name"].as_str().unwrap_or("").to_string(),
            monitor: w["monitor"].as_str().unwrap_or("").to_string(),
            windows: w["windows"].as_i64().unwrap_or(0),
            layout: w["tiledLayout"].as_str().unwrap_or("").to_string(),
        })
        .collect();
    out.sort_by_key(|w| w.id);
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub size: (i64, i64),
    pub scale: f64,
    pub focused: bool,
    pub workspace: i64,
}

impl Monitor {
    pub fn public(&self) -> Value {
        json!({"name": self.name, "width": self.size.0, "height": self.size.1, "scale": self.scale, "focused": self.focused, "workspace": self.workspace})
    }
}

pub fn parse_monitors(json_text: &str) -> Vec<Monitor> {
    let v: Value = serde_json::from_str(json_text).unwrap_or(Value::Null);
    v.as_array()
        .into_iter()
        .flatten()
        .map(|m| Monitor {
            name: m["name"].as_str().unwrap_or("").to_string(),
            size: (
                m["width"].as_i64().unwrap_or(0),
                m["height"].as_i64().unwrap_or(0),
            ),
            scale: m["scale"].as_f64().unwrap_or(1.0),
            focused: m["focused"].as_bool().unwrap_or(false),
            workspace: m["activeWorkspace"]["id"].as_i64().unwrap_or(0),
        })
        .collect()
}

pub fn workspaces(exec: &dyn Exec) -> Result<Vec<Workspace>> {
    let o = hypr(exec, &["-j", "workspaces"])?;
    if !o.ok() {
        return Err(Error::Io(format!(
            "hyprctl workspaces: {}",
            o.stderr.trim()
        )));
    }
    Ok(parse_workspaces(&o.stdout))
}

pub fn monitors(exec: &dyn Exec) -> Result<Vec<Monitor>> {
    let o = hypr(exec, &["-j", "monitors"])?;
    if !o.ok() {
        return Err(Error::Io(format!("hyprctl monitors: {}", o.stderr.trim())));
    }
    Ok(parse_monitors(&o.stdout))
}

// ---- tidying a workspace: a plan that closes nothing, and the layout it can be put back to ---------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Relocation {
    pub address: String,
    pub app: String,
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TidyPlan {
    /// Large floating windows to tile.
    pub tile: Vec<(String, String)>,
    /// Windows whose app lives on another workspace, to go there.
    pub moves: Vec<Relocation>,
}

impl TidyPlan {
    pub fn is_empty(&self) -> bool {
        self.tile.is_empty() && self.moves.is_empty()
    }
}

/// What "declutter workspace N" does without anyone's say-so: (1) a window whose app has more windows on one other
/// workspace than there are here goes to that workspace (the app's home); (2) a floating window that covers a third of the
/// screen or more is tiled. Nothing is closed, small floating windows (dialogs, pickers) are left alone, and an app with a
/// single window is never moved. The caller keeps the layout it saw, so this can be undone.
pub fn plan_tidy(all: &[Window], workspace: i64, screen: (i64, i64)) -> TidyPlan {
    let here: Vec<&Window> = all.iter().filter(|w| w.workspace == workspace).collect();
    let mut plan = TidyPlan::default();
    let screen_area = (screen.0 * screen.1).max(1);
    let mut moved: Vec<&str> = Vec::new();
    for w in &here {
        let app = norm(&w.class);
        if app.is_empty() {
            continue;
        }
        let here_n = here.iter().filter(|x| norm(&x.class) == app).count();
        let mut elsewhere: std::collections::BTreeMap<i64, usize> =
            std::collections::BTreeMap::new();
        for x in all
            .iter()
            .filter(|x| x.workspace != workspace && x.workspace > 0 && norm(&x.class) == app)
        {
            *elsewhere.entry(x.workspace).or_default() += 1;
        }
        // The home: the other workspace with the most of this app (the lowest number on a tie).
        let home = elsewhere
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(ws, n)| (*ws, *n));
        match home {
            Some((ws, n)) if n > here_n && workspace > 0 => {
                moved.push(&w.address);
                plan.moves.push(Relocation {
                    address: w.address.clone(),
                    app: w.class.clone(),
                    from: workspace,
                    to: ws,
                });
            }
            _ => {}
        }
    }
    for w in &here {
        if w.floating
            && !moved.contains(&w.address.as_str())
            && (w.size.0 * w.size.1) * 3 >= screen_area
        {
            plan.tile.push((w.address.clone(), w.class.clone()));
        }
    }
    plan
}

/// Where every window was, to put it back (`windows restore`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Layout {
    pub at: i64,
    pub windows: Vec<(String, i64, bool)>,
}

pub fn snapshot(all: &[Window], at: i64) -> Layout {
    Layout {
        at,
        windows: all
            .iter()
            .map(|w| (w.address.clone(), w.workspace, w.floating))
            .collect(),
    }
}

/// What it takes to get from what is open now back to `saved`: windows that are gone are skipped.
pub fn restore_plan(now: &[Window], saved: &Layout) -> Vec<(Window, i64, bool)> {
    saved
        .windows
        .iter()
        .filter_map(|(addr, ws, floating)| {
            let w = now.iter().find(|w| &w.address == addr)?;
            (w.workspace != *ws || w.floating != *floating).then(|| (w.clone(), *ws, *floating))
        })
        .collect()
}

/// Windows that opened since `before` (their handles), polled until one appears or `timeout` passes. Used to put a window
/// where it was asked for after an app starts.
pub fn wait_new(
    exec: &dyn Exec,
    before: &[String],
    timeout: std::time::Duration,
    poll: std::time::Duration,
) -> Vec<Window> {
    let began = std::time::Instant::now();
    loop {
        if let Ok(now) = list(exec) {
            let fresh: Vec<Window> = now
                .into_iter()
                .filter(|w| !before.contains(&w.address))
                .collect();
            if !fresh.is_empty() {
                return fresh;
            }
        }
        if began.elapsed() >= timeout {
            return Vec::new();
        }
        std::thread::sleep(poll);
    }
}
