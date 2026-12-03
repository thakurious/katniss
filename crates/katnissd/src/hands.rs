//! Her hands (PLAN A32, `docs/SELF-CARE.md` §10, D66): shell, programs, windows, Claude sessions, and (by stage) files,
//! keys, the screen and root. One op, `hands {action, …}`. The host decides what each call can reach (`katniss-hands`),
//! whatever the model wrote: a call runs at once, becomes a preview the person confirms, or is refused; every call is
//! logged. Off until `assistant.system_control` is on.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use katniss_core::integrations as integ;
use katniss_core::proto::Code;
use katniss_core::redact::redact;
use katniss_core::selfcare as core;
use katniss_hands::exec::{Exec, Out, Real, Run};
use katniss_hands::log::{ActionLog, Entry};
use katniss_hands::policy::{Decision, Mode, Rails};
use katniss_hands::shell::{self, Ctx, Protect, Reach, RealFs, Verdict};
use katniss_hands::{sandbox, windows};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::{now, Daemon};
use crate::t3_ops::{bad, propose_as, str_of};

// ---- the machine behind a hook, so each action is tested with a fake -----------------------------------------------

#[cfg(test)]
type PanelHook = Arc<dyn Fn(&str, Value) -> Result<Value, String>>;

#[cfg(test)]
thread_local! {
    pub(crate) static ROOT_HELPER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static EXEC: std::cell::RefCell<Option<Arc<dyn Exec>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static PANEL: std::cell::RefCell<Option<PanelHook>> = const { std::cell::RefCell::new(None) };
}

fn machine() -> Arc<dyn Exec> {
    #[cfg(test)]
    if let Some(e) = EXEC.with(|e| e.borrow().clone()) {
        return e;
    }
    Arc::new(Real::default())
}

/// A runner that keeps a long output whole (Omarchy's command list is about 300 KB; the usual one cuts at 64 KB).
fn machine_big() -> Arc<dyn Exec> {
    #[cfg(test)]
    if let Some(e) = EXEC.with(|e| e.borrow().clone()) {
        return e;
    }
    Arc::new(Real {
        cap: 8 * 1024 * 1024,
    })
}

fn panel(op: &str, params: Value) -> Result<Value, String> {
    #[cfg(test)]
    if let Some(f) = PANEL.with(|p| p.borrow().clone()) {
        return f(op, params);
    }
    crate::assistant::panel_call(
        &json!({"panel_op": op, "params": params})
            .as_object()
            .cloned()
            .unwrap_or_default(),
    )
}

// ---- a turn that read outside text asks for everything (§10.4) -----------------------------------------------------

static TAINT: OnceLock<Mutex<HashMap<i64, String>>> = OnceLock::new();

/// Ops whose results are text someone else wrote (mail, chat, issues and comments, the clipboard): reading one taints the
/// turn.
pub fn taints(op: &str, p: &Map<String, Value>) -> bool {
    matches!(
        op,
        "mail_search"
            | "mail_thread"
            | "jira_issues"
            | "jira_issue"
            | "remote_call"
            | "t3_pr"
            | "t3_thread"
    ) || op.starts_with("slack")
        || op.starts_with("mail_")
        || (op == "panel_call"
            && matches!(
                p.get("panel_op")
                    .or_else(|| p.get("op"))
                    .and_then(Value::as_str),
                Some("clip_get" | "clip_query" | "open_url")
            ))
}

pub fn taint(conv: i64, turn: Option<String>) {
    if let Some(t) = turn {
        TAINT
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(conv, t);
    }
}

fn tainted(p: &Map<String, Value>) -> bool {
    let (Some(c), Some(t)) = (
        p.get("conversation").and_then(Value::as_i64),
        p.get("turn").and_then(Value::as_str),
    ) else {
        return false;
    };
    TAINT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&c)
        .is_some_and(|x| x == t)
}

// ---- setup -------------------------------------------------------------------------------------------------------

fn config(d: &Daemon) -> katniss_core::config::Config {
    katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone())
}

fn rails(d: &Daemon) -> Rails {
    let h = config(d).hands;
    Rails {
        delete: Mode::parse(&h.rail_delete),
        process: Mode::parse(&h.rail_process),
        outside: Mode::parse(&h.rail_outside),
        install: Mode::parse(&h.rail_install),
        exec: Mode::parse(&h.rail_exec),
        unknown: Mode::parse(&h.rail_unknown),
        write: Mode::parse(&h.rail_write),
    }
}

fn protect(d: &Daemon) -> Protect {
    Protect::standard(&d.paths.home, core::repo_dir(&d.paths).as_deref())
}

fn log(d: &Daemon) -> ActionLog {
    ActionLog::new(&d.paths.data_dir)
}

fn cap(s: &str, n: usize) -> (String, bool) {
    let r = redact(s).text;
    if r.len() <= n {
        return (r, false);
    }
    let cut = (0..=n).rev().find(|i| r.is_char_boundary(*i)).unwrap_or(0);
    (format!("{}…", &r[..cut]), true)
}

/// `hands {action, …}`: log, windows, shell, run, claude (and, as each stage lands, files, undo, keys, screen, sudo).
pub fn op(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    if !config(d).assistant.system_control {
        return Err((
            Code::NotReady,
            "her hands are off: the person turns them on in Settings (assistant.system_control)"
                .into(),
        ));
    }
    act(d, p, false)
}

/// Runs an action; `confirmed` is the person's yes on a preview of exactly this (the call is classified again: a yes never
/// lifts a refusal).
fn act(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    match str_of(p, "action").ok_or_else(|| {
        bad("\"action\" is log, windows, omarchy, keep, shell, run, claude, files, undo, keys, click, screen, root or sudo")
    })? {
        "log" => action_log(d, p),
        "windows" => action_windows(d, p, confirmed),
        "shell" => action_shell(d, p, confirmed),
        "run" => action_run(d, p, confirmed),
        "claude" => action_claude(d, p, confirmed),
        "files" => action_files(d, p, confirmed),
        "undo" => action_undo(d, p, confirmed),
        "keys" => action_keys(d, p, confirmed),
        "click" => action_click(d, p, confirmed),
        "screen" => action_screen(d, p, confirmed),
        "root" => action_root(d, p, confirmed),
        "sudo" => action_sudo(d, p, confirmed),
        "omarchy" => action_omarchy(d, p, confirmed),
        "keep" => keep::action_keep(d, p, confirmed),
        other => Err(bad(format!("{other:?} isn't a hands action"))),
    }
}

// ---- the gate every acting call goes through -----------------------------------------------------------------------

struct Spec<'a> {
    action: &'a str,
    /// Exactly what will happen, in words (the preview, the log).
    what: String,
    verdict: Verdict,
    cwd: Option<PathBuf>,
    /// Asks whatever the rails say (a call that spends the subscription).
    always_ask: Option<String>,
}

/// A call cleared to run: the rails the person moved that fired, and whether their yes on a preview cleared it.
struct Ran {
    moved: Vec<String>,
    yes: bool,
}

enum Go {
    Run(Ran),
    Reply(Value),
}

fn clean_params(p: &Map<String, Value>) -> Value {
    let mut m = p.clone();
    m.remove("conversation");
    m.remove("turn");
    Value::Object(m)
}

fn gate(
    d: &Daemon,
    p: &Map<String, Value>,
    s: &Spec<'_>,
    confirmed: bool,
) -> Result<Go, (Code, String)> {
    let heard = str_of(p, "heard");
    let conv = p.get("conversation").and_then(Value::as_i64);
    let decision = rails(d).decide(&s.verdict, if confirmed { false } else { tainted(p) });
    let why_all = |w: &[String]| w.to_vec();
    let entry = |tier: &'static str, why: Vec<String>| {
        let _ = log(d).append(&Entry {
            at: now(),
            action: s.action,
            heard,
            conversation: conv,
            what: &s.what,
            cwd: s.cwd.as_deref(),
            tier,
            why,
            ..Entry::default()
        });
    };
    match decision {
        Decision::Never { why } => {
            entry("refused", vec![why.clone()]);
            Ok(Go::Reply(
                json!({"refused": true, "said": format!("I won't: {why}."), "why": why}),
            ))
        }
        Decision::Run { moved } => match &s.always_ask {
            Some(why) if !confirmed => {
                entry("ask", vec![why.clone()]);
                Ok(Go::Reply(preview(d, p, s, std::slice::from_ref(why))?))
            }
            _ => Ok(Go::Run(Ran {
                moved,
                yes: confirmed,
            })),
        },
        Decision::Ask { why } => {
            if confirmed {
                Ok(Go::Run(Ran {
                    moved: vec![],
                    yes: true,
                }))
            } else {
                entry("ask", why_all(&why));
                Ok(Go::Reply(preview(d, p, s, &why)?))
            }
        }
    }
}

fn preview(d: &Daemon, p: &Map<String, Value>, s: &Spec<'_>, why: &[String]) -> OpResult {
    let mut text = format!("**{}**\n\n`{}`\n", s.action, s.what);
    if let Some(c) = &s.cwd {
        text.push_str(&format!("\nIn: {}\n", c.display()));
    }
    text.push_str("\nWhy I'm asking:\n");
    for w in why {
        text.push_str(&format!("- {w}\n"));
    }
    if !s.verdict.clobbers.is_empty() {
        text.push_str("\nIt would overwrite or remove:\n");
        for c in s.verdict.clobbers.iter().take(8) {
            text.push_str(&format!("- {}\n", c.display()));
        }
    }
    let dedupe = format!(
        "hands:{}:{}",
        s.action,
        hash(&format!("{}{:?}", s.what, s.cwd))
    );
    let mut r = propose_as(
        d,
        "hands",
        "act",
        &format!("{}: {}", s.action, cap(&s.what, 60).0),
        &text,
        json!({"params": clean_params(p)}),
        Some(dedupe),
    )?;
    r["said"] = json!(format!(
        "I'd {}: {}. {} Go ahead?",
        s.action,
        cap(&s.what, 100).0,
        why.first().map_or(String::new(), |w| format!("({w}.)"))
    ));
    Ok(r)
}

fn hash(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Records what ran and builds the receipt the model reads.
fn finish(
    d: &Daemon,
    p: &Map<String, Value>,
    s: &Spec<'_>,
    ran: &Ran,
    out: &Out,
    began: Instant,
    said: String,
) -> OpResult {
    finish_u(d, p, s, ran, out, began, said, None)
}

/// [`finish`] for an action that kept originals: the undo id goes in the log and the receipt.
#[allow(clippy::too_many_arguments)]
fn finish_u(
    d: &Daemon,
    p: &Map<String, Value>,
    s: &Spec<'_>,
    ran: &Ran,
    out: &Out,
    began: Instant,
    said: String,
    undo: Option<&str>,
) -> OpResult {
    let moved = &ran.moved;
    let (stdout, t1) = cap(&out.stdout, 8 * 1024);
    let (stderr, t2) = cap(&out.stderr, 2 * 1024);
    let id = log(d)
        .append(&Entry {
            at: now(),
            action: s.action,
            heard: str_of(p, "heard"),
            conversation: p.get("conversation").and_then(Value::as_i64),
            what: &s.what,
            cwd: s.cwd.as_deref(),
            tier: if ran.yes { "ran_after_yes" } else { "run" },
            why: moved.to_vec(),
            code: out.code,
            millis: Some(began.elapsed().as_millis()),
            output: Some(&out.stdout),
            bytes_out: Some(out.bytes_out.max(out.stdout.len())),
            undo,
            ..Entry::default()
        })
        .unwrap_or(0);
    let mut r = json!({"ran": true, "code": out.code, "timed_out": out.timed_out, "stdout": stdout, "stderr": stderr,
                       "truncated": t1 || t2, "millis": began.elapsed().as_millis() as u64, "log": id, "said": said});
    if !moved.is_empty() {
        r["rails_moved"] = json!(moved);
        r["said"] = json!(format!(
            "{} (Your rails let this run without asking: {}.)",
            r["said"].as_str().unwrap_or(""),
            moved.join("; ")
        ));
    }
    if let Some(u) = undo {
        r["undo"] = json!(u);
    }
    if out.stdout.trim().is_empty() && out.stderr.trim().is_empty() {
        r["stdout"] = json!("");
    }
    Ok(r)
}

fn lines(s: &str) -> usize {
    s.lines().count()
}

// ---- reads ---------------------------------------------------------------------------------------------------------

fn action_log(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let n = p
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(10, |n| n.clamp(1, 50)) as usize;
    let since = p
        .get("since_hours")
        .and_then(Value::as_i64)
        .map(|h| now() - h * 3600);
    let entries = log(d).read(n, since, str_of(p, "of"));
    let shown: Vec<Value> = entries
        .iter()
        .map(|e| json!({"id": e["id"], "at": e["at"], "when": core::ago(e["at"].as_i64().unwrap_or(0), now()), "action": e["action"], "what": e["what"], "tier": e["tier"], "code": e["code"], "undo": e["undo"]}))
        .collect();
    Ok(
        json!({"actions": shown, "said": format!("{} thing{} I did, newest first.", shown.len(), if shown.len() == 1 { "" } else { "s" })}),
    )
}

// ---- windows -------------------------------------------------------------------------------------------------------

fn action_windows(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let ex = machine();
    let what = str_of(p, "do").unwrap_or("list");
    match what {
        "workspaces" | "monitors" => return windows_overview(ex.as_ref()),
        "launch" => return windows_launch(d, p, confirmed),
        "move_all" => return windows_move_all(d, p, confirmed),
        "tidy" => return windows_tidy(d, p, confirmed),
        "restore" => return windows_restore(d, p, confirmed),
        _ => {}
    }
    let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    if what == "list" {
        let shown: Vec<Value> = all.iter().map(windows::Window::public).collect();
        let apps: Vec<String> = all.iter().map(|w| w.class.clone()).collect();
        return Ok(
            json!({"windows": shown, "said": format!("{} window{} open: {}.", all.len(), if all.len() == 1 { "" } else { "s" }, apps.join(", "))}),
        );
    }
    let workspace = p.get("workspace").and_then(Value::as_i64);
    let int = |k: &str| p.get(k).and_then(Value::as_i64);
    let need = |v: Option<i64>, what: &str| {
        v.ok_or_else(|| bad(format!("\"{what}\" (a number) is required")))
    };
    let onoff = |p: &Map<String, Value>| match str_of(p, "mode").unwrap_or("toggle") {
        "on" | "enable" | "set" => "set",
        "off" | "disable" | "unset" => "unset",
        _ => "toggle",
    };
    let act = match what {
        "workspace" => windows::Act::Workspace(need(workspace, "workspace")?),
        "focus" => windows::Act::Focus,
        "move" => windows::Act::Move(need(workspace, "workspace")?),
        "float" => windows::Act::Float(match str_of(p, "mode").unwrap_or("toggle") {
            "on" | "enable" => "enable",
            "off" | "disable" => "disable",
            _ => "toggle",
        }),
        "close" => windows::Act::Close,
        "fullscreen" => windows::Act::Fullscreen(
            match str_of(p, "kind").unwrap_or("fullscreen") {
                "maximized" | "maximize" => "maximized",
                _ => "fullscreen",
            },
            onoff(p),
        ),
        "pin" => windows::Act::Pin,
        "center" => windows::Act::Center,
        "resize" => windows::Act::Resize(need(int("width"), "width")?, need(int("height"), "height")?),
        "place" => windows::Act::Place(need(int("x"), "x")?, need(int("y"), "y")?),
        "monitor" => windows::Act::ToMonitor(
            str_of(p, "monitor")
                .ok_or_else(|| bad("\"monitor\" (its name, like eDP-1) is required"))?
                .to_string(),
        ),
        "special" => windows::Act::Special(
            str_of(p, "name")
                .ok_or_else(|| bad("\"name\" (of the special workspace) is required"))?
                .to_string(),
        ),
        other => {
            return Err(bad(format!(
                "{other:?} isn't a windows action: list, workspaces, monitors, focus, move, move_all, workspace, launch, tidy, restore, float, fullscreen, pin, center, resize, place, monitor, special or close"
            )))
        }
    };
    let target = if matches!(act, windows::Act::Workspace(_) | windows::Act::Special(_)) {
        None
    } else {
        let said = str_of(p, "target").unwrap_or("active");
        match windows::resolve(&all, said, None) {
            windows::Found::One(w) => Some(w.clone()),
            windows::Found::Many(m) => {
                let shown: Vec<Value> = m.iter().map(|w| w.public()).collect();
                return Ok(
                    json!({"ambiguous": true, "windows": shown, "said": format!("Which window? {} of them match; say the handle or the workspace.", m.len())}),
                );
            }
            windows::Found::None => {
                return Ok(
                    json!({"found": false, "said": format!("I don't see a window like \u{201c}{said}\u{201d}.")}),
                )
            }
        }
    };
    let words = match (&act, &target) {
        (windows::Act::Workspace(n), _) => format!("switch to workspace {n}"),
        (windows::Act::Special(n), _) => format!("show or hide the {n} scratch workspace"),
        (a, Some(w)) => format!(
            "{} the {} window on workspace {}",
            format!("{a:?}")
                .split('(')
                .next()
                .unwrap_or("")
                .to_lowercase(),
            w.class,
            w.workspace
        ),
        _ => what.to_string(),
    };
    let mut verdict = Verdict::default();
    verdict.found.push(if matches!(act, windows::Act::Close) {
        (
            Reach::Process,
            "closing a window can lose unsaved work".to_string(),
        )
    } else {
        (Reach::Read, "arranges windows".to_string())
    });
    let spec = Spec {
        action: "windows",
        what: words.clone(),
        verdict,
        cwd: None,
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    // A move can be put back: the layout before it is kept (windows restore).
    if matches!(
        act,
        windows::Act::Move(_) | windows::Act::Float(_) | windows::Act::ToMonitor(_)
    ) {
        keep_layout(d, &all);
    }
    windows::apply(ex.as_ref(), &act, target.as_ref(), &all)
        .map_err(|e| (Code::Io, e.to_string()))?;
    finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        format!("Done: {words}."),
    )
}

/// Workspaces (how many windows each holds, its layout, its monitor) and monitors. No titles.
fn windows_overview(ex: &dyn Exec) -> OpResult {
    let ws = windows::workspaces(ex).map_err(|e| (Code::Io, e.to_string()))?;
    let mons = windows::monitors(ex).map_err(|e| (Code::Io, e.to_string()))?;
    let all = windows::list(ex).map_err(|e| (Code::Io, e.to_string()))?;
    let per: Vec<Value> = ws
        .iter()
        .map(|w| {
            let mut apps: Vec<String> = all
                .iter()
                .filter(|x| x.workspace == w.id)
                .map(|x| x.class.clone())
                .collect();
            apps.sort();
            let mut v = w.public();
            v["apps"] = json!(apps);
            v
        })
        .collect();
    let said = ws
        .iter()
        .map(|w| {
            let apps: Vec<&str> = all
                .iter()
                .filter(|x| x.workspace == w.id)
                .map(|x| x.class.as_str())
                .collect();
            format!(
                "workspace {} has {}",
                w.id,
                if apps.is_empty() {
                    "nothing".into()
                } else {
                    apps.join(", ")
                }
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    Ok(
        json!({"workspaces": per, "monitors": mons.iter().map(|m| m.public()).collect::<Vec<_>>(),
              "said": format!("{said}.")}),
    )
}

fn layout_file(d: &Daemon) -> PathBuf {
    d.paths.data_dir.join("hands-layout-undo.json")
}

/// The layout before a change, so `windows restore` can put the windows back (one level: the newest).
fn keep_layout(d: &Daemon, all: &[windows::Window]) {
    let l = windows::snapshot(all, now());
    if let Ok(text) = serde_json::to_string(&l) {
        let _ = std::fs::write(layout_file(d), text);
    }
}

fn launch_wait() -> (Duration, Duration) {
    if cfg!(test) {
        (Duration::from_millis(60), Duration::from_millis(10))
    } else {
        (Duration::from_secs(8), Duration::from_millis(300))
    }
}

fn spec_arranges<'a>(what: String) -> Spec<'a> {
    let mut verdict = Verdict::default();
    verdict.found.push((Reach::Read, "arranges windows".into()));
    Spec {
        action: "windows",
        what,
        verdict,
        cwd: None,
        always_ask: None,
    }
}

fn ws_param(p: &Map<String, Value>, key: &str) -> Result<i64, (Code, String)> {
    let n = p
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| bad(format!("\"{key}\" (a workspace number) is required")))?;
    if (1..=99).contains(&n) {
        Ok(n)
    } else {
        Err(bad(format!("workspace {n} isn't between 1 and 99")))
    }
}

/// `windows {do: launch, app, workspace, follow?}`: starts an app and puts the window it opens on the workspace, then reads
/// the windows back to check it landed. An app that was already open (one that raises its window instead of making
/// another) is reported as such and left where it is.
fn windows_launch(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let app = str_of(p, "app").ok_or_else(|| bad("\"app\" (the app's name) is required"))?;
    let ws = ws_param(p, "workspace")?;
    let follow = p.get("follow").and_then(Value::as_bool).unwrap_or(false);
    let rows = panel("apps_query", json!({"text": app, "limit": 3, "gen": 1}))
        .map_err(|e| (Code::Io, e))?;
    let Some(first) = rows["rows"].as_array().and_then(|r| r.first().cloned()) else {
        return Ok(json!({"launched": false, "found": false,
            "said": format!("I don't have an app called \u{201c}{app}\u{201d}.")}));
    };
    let (id, name) = (
        first["id"].as_str().unwrap_or("").to_string(),
        first["name"].as_str().unwrap_or(app).to_string(),
    );
    let spec = spec_arranges(format!("open {name} on workspace {ws}"));
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let ex = machine();
    let before = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    keep_layout(d, &before);
    let before_ids: Vec<String> = before.iter().map(|w| w.address.clone()).collect();
    panel("app_launch", json!({"app_id": id, "query": app})).map_err(|e| (Code::Io, e))?;
    let (timeout, poll) = launch_wait();
    let fresh = windows::wait_new(ex.as_ref(), &before_ids, timeout, poll);
    let want = app.to_lowercase().replace([' ', '-'], "");
    let pick = fresh
        .iter()
        .find(|w| {
            w.class
                .to_lowercase()
                .replace([' ', '-', '.'], "")
                .contains(&want)
        })
        .or_else(|| fresh.first())
        .cloned();
    let (said, extra) = match pick {
        None => {
            let existing: Vec<Value> = before
                .iter()
                .filter(|w| {
                    w.class
                        .to_lowercase()
                        .replace([' ', '-', '.'], "")
                        .contains(&want)
                })
                .map(windows::Window::public)
                .collect();
            let said = if existing.is_empty() {
                format!("I started {name}, but no window appeared yet. It may still be loading; I haven't moved anything.")
            } else {
                format!("{name} was already open, so it raised that window instead of making a new one. I left it where it is; say the word and I'll move it to workspace {ws}.")
            };
            (said, json!({"new_window": false, "existing": existing}))
        }
        Some(w) => {
            windows::apply(ex.as_ref(), &windows::Act::Move(ws), Some(&w), &before)
                .map_err(|e| (Code::Io, e.to_string()))?;
            if follow {
                windows::apply(ex.as_ref(), &windows::Act::Workspace(ws), None, &before)
                    .map_err(|e| (Code::Io, e.to_string()))?;
            }
            let landed = windows::list(ex.as_ref())
                .map(|l| {
                    l.iter()
                        .any(|x| x.address == w.address && x.workspace == ws)
                })
                .unwrap_or(false);
            let said = if landed {
                format!(
                    "Opened {name} on workspace {ws}{}.",
                    if follow { " and switched there" } else { "" }
                )
            } else {
                format!("I opened {name} and asked for workspace {ws}, but I can't see it there: check it.")
            };
            (
                said,
                json!({"new_window": true, "window": w.public(), "verified": landed, "followed": follow}),
            )
        }
    };
    let mut r = finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        said,
    )?;
    r["launched"] = json!(true);
    r["workspace"] = json!(ws);
    if let Some(o) = extra.as_object() {
        for (k, v) in o {
            r[k] = v.clone();
        }
    }
    Ok(r)
}

/// `windows {do: move_all, from_workspace, workspace, app?, except?}`: every window on one workspace to another, or only
/// one app's, or all but one app's.
fn windows_move_all(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let from = ws_param(p, "from_workspace")?;
    let to = ws_param(p, "workspace")?;
    let ex = machine();
    let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    let has = |w: &windows::Window, said: &str| {
        let n: String = said
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect();
        let c: String = w
            .class
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect();
        !n.is_empty() && c.contains(&n)
    };
    let only = str_of(p, "app");
    let except = str_of(p, "except");
    let moving: Vec<&windows::Window> = all
        .iter()
        .filter(|w| w.workspace == from)
        .filter(|w| only.is_none_or(|a| has(w, a)))
        .filter(|w| except.is_none_or(|a| !has(w, a)))
        .collect();
    if moving.is_empty() {
        return Ok(
            json!({"moved": 0, "said": format!("There is nothing to move from workspace {from}.")}),
        );
    }
    let spec = spec_arranges(format!(
        "move {} window{} from workspace {from} to {to}",
        moving.len(),
        if moving.len() == 1 { "" } else { "s" }
    ));
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    keep_layout(d, &all);
    for w in &moving {
        windows::apply(ex.as_ref(), &windows::Act::Move(to), Some(w), &all)
            .map_err(|e| (Code::Io, e.to_string()))?;
    }
    let apps: Vec<String> = moving.iter().map(|w| w.class.clone()).collect();
    let mut r = finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        format!(
            "Moved {} window{} from workspace {from} to {to}: {}. Say \"put them back\" to undo.",
            moving.len(),
            if moving.len() == 1 { "" } else { "s" },
            apps.join(", ")
        ),
    )?;
    r["moved"] = json!(moving.len());
    Ok(r)
}

/// `windows {do: tidy, workspace, apply?}`: the plan of `windows::plan_tidy`: strays go to where their app lives, big
/// floating windows are tiled; nothing is closed. `apply: false` only says what it would do.
fn windows_tidy(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let ws = ws_param(p, "workspace")?;
    let ex = machine();
    let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    let mons = windows::monitors(ex.as_ref()).unwrap_or_default();
    let screen = mons
        .iter()
        .find(|m| m.workspace == ws)
        .or_else(|| mons.first())
        .map_or((1920, 1200), |m| {
            (
                (m.size.0 as f64 / m.scale.max(0.1)) as i64,
                (m.size.1 as f64 / m.scale.max(0.1)) as i64,
            )
        });
    let here: Vec<&windows::Window> = all.iter().filter(|w| w.workspace == ws).collect();
    if here.is_empty() {
        return Ok(json!({"changed": false, "said": format!("Workspace {ws} is empty.")}));
    }
    let plan = windows::plan_tidy(&all, ws, screen);
    let describe = |plan: &windows::TidyPlan| {
        let mut parts: Vec<String> = Vec::new();
        if !plan.moves.is_empty() {
            let m: Vec<String> = plan
                .moves
                .iter()
                .map(|m| format!("{} to {}", m.app, m.to))
                .collect();
            parts.push(format!(
                "move {} to where {} live ({})",
                plan.moves.len(),
                if plan.moves.len() == 1 {
                    "its app lives"
                } else {
                    "their apps"
                },
                m.join(", ")
            ));
        }
        if !plan.tile.is_empty() {
            parts.push(format!(
                "tile {} large floating window{}",
                plan.tile.len(),
                if plan.tile.len() == 1 { "" } else { "s" }
            ));
        }
        parts.join(" and ")
    };
    let mut apps: Vec<String> = here.iter().map(|w| w.class.clone()).collect();
    apps.sort();
    if plan.is_empty() {
        return Ok(json!({"changed": false, "apps": apps, "said": format!(
            "Workspace {ws} already looks tidy: {}. Nothing is out of place that I can tell; if you want some of these elsewhere, tell me which.", apps.join(", "))}));
    }
    if p.get("apply").and_then(Value::as_bool) == Some(false) {
        return Ok(
            json!({"changed": false, "plan": describe(&plan), "apps": apps,
            "said": format!("On workspace {ws} I would {}. I would close nothing.", describe(&plan))}),
        );
    }
    let spec = spec_arranges(format!("tidy workspace {ws}: {}", describe(&plan)));
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    keep_layout(d, &all);
    for m in &plan.moves {
        if let Some(w) = all.iter().find(|w| w.address == m.address) {
            windows::apply(ex.as_ref(), &windows::Act::Move(m.to), Some(w), &all)
                .map_err(|e| (Code::Io, e.to_string()))?;
        }
    }
    for (addr, _) in &plan.tile {
        if let Some(w) = all.iter().find(|w| &w.address == addr) {
            windows::apply(ex.as_ref(), &windows::Act::Float("disable"), Some(w), &all)
                .map_err(|e| (Code::Io, e.to_string()))?;
        }
    }
    let mut r = finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        format!(
            "Tidied workspace {ws}: I {}. I closed nothing; say \"put them back\" to undo.",
            describe(&plan)
        ),
    )?;
    r["changed"] = json!(true);
    r["moved"] = json!(plan.moves.len());
    r["tiled"] = json!(plan.tile.len());
    Ok(r)
}

/// `windows {do: restore}`: puts windows back where the last move, tidy or launch found them.
fn windows_restore(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let Ok(text) = std::fs::read_to_string(layout_file(d)) else {
        return Ok(json!({"restored": 0, "said": "There is no earlier layout to go back to."}));
    };
    let Ok(saved) = serde_json::from_str::<windows::Layout>(&text) else {
        return Ok(json!({"restored": 0, "said": "The earlier layout can't be read any more."}));
    };
    let ex = machine();
    let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    let steps = windows::restore_plan(&all, &saved);
    if steps.is_empty() {
        let _ = std::fs::remove_file(layout_file(d));
        return Ok(json!({"restored": 0, "said": "Everything is already where it was."}));
    }
    let spec = spec_arranges(format!(
        "put {} window{} back where {} were",
        steps.len(),
        if steps.len() == 1 { "" } else { "s" },
        if steps.len() == 1 { "it was" } else { "they" }
    ));
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    for (w, ws, floating) in &steps {
        if w.workspace != *ws {
            windows::apply(ex.as_ref(), &windows::Act::Move(*ws), Some(w), &all)
                .map_err(|e| (Code::Io, e.to_string()))?;
        }
        if w.floating != *floating {
            windows::apply(
                ex.as_ref(),
                &windows::Act::Float(if *floating { "enable" } else { "disable" }),
                Some(w),
                &all,
            )
            .map_err(|e| (Code::Io, e.to_string()))?;
        }
    }
    let _ = std::fs::remove_file(layout_file(d));
    let mut r = finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        format!(
            "Put {} window{} back.",
            steps.len(),
            if steps.len() == 1 { "" } else { "s" }
        ),
    )?;
    r["restored"] = json!(steps.len());
    Ok(r)
}

// ---- Omarchy's commands, read from Omarchy itself (D83) --------------------------------------------------------------

static OMARCHY: OnceLock<Mutex<HashMap<PathBuf, katniss_hands::omarchy::Catalog>>> =
    OnceLock::new();

fn omarchy_root(d: &Daemon) -> PathBuf {
    if cfg!(test) {
        d.paths.home.join("omarchy-root")
    } else {
        PathBuf::from("/usr/share/omarchy")
    }
}

/// The catalog of Omarchy's commands: read from `omarchy commands --all --json` and read again only when the folder, the
/// dispatcher or the version file changed (or `refresh`), so a command Omarchy adds is there on the next call.
fn omarchy_catalog(
    d: &Daemon,
    refresh: bool,
) -> Result<katniss_hands::omarchy::Catalog, (Code, String)> {
    use katniss_hands::omarchy as om;
    let root = omarchy_root(d);
    let stamp = om::stamp_of(&root.join("bin"), &root.join("version"));
    let cache = OMARCHY.get_or_init(|| Mutex::new(HashMap::new()));
    if !refresh {
        if let Some(c) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&root) {
            if c.stamp == stamp {
                return Ok(c.clone());
            }
        }
    }
    let out = machine_big()
        .run(&Run {
            argv: vec![
                root.join("bin/omarchy").to_string_lossy().to_string(),
                "commands".into(),
                "--all".into(),
                "--json".into(),
            ],
            timeout: Some(Duration::from_secs(20)),
            ..Run::default()
        })
        .map_err(|e| (Code::Io, e.to_string()))?;
    let cat = (out.ok())
        .then(|| om::parse(&out.stdout, &stamp))
        .flatten()
        .ok_or_else(|| {
            (
                Code::NotReady,
                "I can't read Omarchy's list of commands (is Omarchy installed?)".to_string(),
            )
        })?;
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(root, cat.clone());
    Ok(cat)
}

fn tier_word(r: Reach) -> &'static str {
    match r {
        Reach::Never => "refused",
        Reach::Root => "needs root (the sudo action)",
        Reach::Read | Reach::Write => "runs",
        _ => "asks first",
    }
}

fn omarchy_card(c: &katniss_hands::omarchy::Command, long: bool) -> Value {
    let (reach, _) = katniss_hands::omarchy::classify(c);
    let mut v = json!({"command": c.route, "summary": c.summary, "args": c.args, "when_run": tier_word(reach)});
    if long {
        v["examples"] = json!(c.examples);
    } else {
        v["examples"] = json!(c.examples.iter().take(2).collect::<Vec<_>>());
    }
    v
}

/// `omarchy {do: find|help|groups|run, query?, command?, args?, refresh?}`: Omarchy's own commands, as Omarchy lists them.
fn action_omarchy(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    use katniss_hands::omarchy as om;
    let what = str_of(p, "do").unwrap_or(
        if str_of(p, "command").is_some() && p.get("args").is_some() {
            "run"
        } else {
            "find"
        },
    );
    let refresh = p.get("refresh").and_then(Value::as_bool).unwrap_or(false);
    let cat = omarchy_catalog(d, refresh)?;
    match what {
        "groups" => {
            let g = cat.groups();
            Ok(json!({"total": cat.commands.len(),
                "groups": g.iter().map(|(n, c)| json!({"group": n, "commands": c})).collect::<Vec<_>>(),
                "said": format!("Omarchy has {} commands in {} groups; ask me to find one by what it does.", cat.commands.len(), g.len())}))
        }
        "find" => {
            let q = str_of(p, "query")
                .or_else(|| str_of(p, "command"))
                .unwrap_or("");
            let hits = cat.search(q, 8);
            if hits.is_empty() {
                return Ok(json!({"found": false, "total": cat.commands.len(),
                    "said": format!("I don't see an Omarchy command for \u{201c}{q}\u{201d}. I can list its groups if that helps.")}));
            }
            Ok(json!({"found": true, "total": cat.commands.len(),
                "commands": hits.iter().map(|c| omarchy_card(c, false)).collect::<Vec<_>>(),
                "said": format!("{} match{}: {}.", hits.len(), if hits.len() == 1 { "" } else { "es" },
                    hits.iter().map(|c| c.route.as_str()).collect::<Vec<_>>().join(", "))}))
        }
        "help" => {
            let said = str_of(p, "command")
                .ok_or_else(|| bad("\"command\" (like \"theme set\") is required"))?;
            match cat.get(said) {
                Some(c) => Ok(json!({"found": true, "command": omarchy_card(c, true),
                    "said": format!("{}: {}.", c.route, c.summary.trim_end_matches('.'))})),
                None => Ok(
                    json!({"found": false, "said": format!("I don't know an Omarchy command called \u{201c}{said}\u{201d}.")}),
                ),
            }
        }
        "run" => {
            let said = str_of(p, "command")
                .ok_or_else(|| bad("\"command\" (like \"theme set\") is required"))?;
            let Some(c) = cat.get(said) else {
                let near: Vec<String> = cat
                    .search(said, 5)
                    .iter()
                    .map(|c| c.route.clone())
                    .collect();
                return Ok(json!({"found": false, "ran": false, "closest": near,
                    "said": format!("I don't know an Omarchy command called \u{201c}{said}\u{201d}.{}", if near.is_empty() { String::new() } else { format!(" The closest are {}.", near.join(", ")) })}));
            };
            let args: Vec<String> = p
                .get("args")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            if args.iter().any(|a| a.contains('\0')) {
                return Err(bad("an argument has a NUL byte"));
            }
            let (reach, why) = om::classify(c);
            let mut verdict = Verdict::default();
            verdict.found.push((reach, why));
            let line = std::iter::once(format!("omarchy {}", c.route))
                .chain(args.iter().map(|a| quote(a)))
                .collect::<Vec<_>>()
                .join(" ");
            let spec = Spec {
                action: "omarchy",
                what: line.clone(),
                verdict,
                cwd: None,
                always_ask: None,
            };
            let ran = match gate(d, p, &spec, confirmed)? {
                Go::Reply(r) => return Ok(r),
                Go::Run(r) => r,
            };
            let began = Instant::now();
            let b = c.binary.trim_start_matches("omarchy-");
            let detach = b.starts_with("launch-")
                || b.starts_with("menu")
                || b.starts_with("capture-screenrecording")
                || b == "hyprland-monitor-watch";
            let mut argv = vec![omarchy_root(d)
                .join("bin/omarchy")
                .to_string_lossy()
                .to_string()];
            argv.extend(c.route.split(' ').map(String::from));
            argv.extend(args);
            let out = machine()
                .run(&Run {
                    argv,
                    timeout: Some(Duration::from_secs(60)),
                    detach,
                    ..Run::default()
                })
                .map_err(|e| (Code::Io, e.to_string()))?;
            let first = |t: &str| {
                t.lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("")
                    .to_string()
            };
            let clean = Out {
                stdout: redact(&out.stdout).text,
                stderr: redact(&out.stderr).text,
                ..out.clone()
            };
            let said = if out.timed_out {
                format!("{line} didn't finish in a minute, so I stopped waiting.")
            } else if out.ok() {
                let o = first(&clean.stdout);
                if o.is_empty() || o.len() > 160 {
                    format!("Ran {line}.")
                } else {
                    format!("Ran {line}: {o}")
                }
            } else {
                let e = first(&clean.stderr);
                format!(
                    "{line} failed{}.",
                    if e.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", e.chars().take(160).collect::<String>())
                    }
                )
            };
            finish(d, p, &spec, &ran, &clean, began, said)
        }
        other => Err(bad(format!(
            "{other:?} isn't an omarchy action: find, help, groups or run"
        ))),
    }
}

// ---- shell ---------------------------------------------------------------------------------------------------------

fn cwd_of(d: &Daemon, p: &Map<String, Value>) -> PathBuf {
    match str_of(p, "cwd") {
        Some(c) => d.paths.expand(c),
        None => d.paths.home.clone(),
    }
}

fn classify(d: &Daemon, line: &str, cwd: &std::path::Path) -> Verdict {
    let pr = protect(d);
    shell::classify(
        line,
        &Ctx {
            home: &d.paths.home,
            cwd,
            fs: &RealFs,
            protect: &pr,
        },
    )
}

/// Runs `argv` under the sandbox, or plain when it only looks. No sandbox and more than a look: nothing runs.
fn run_boxed(
    d: &Daemon,
    argv: Vec<String>,
    cwd: &std::path::Path,
    timeout: Duration,
    detach: bool,
    v: &Verdict,
) -> Result<Out, (Code, String)> {
    let ex = machine();
    let boxed = v.worst() > Reach::Read;
    let argv = if boxed {
        if !sandbox::works(ex.as_ref()) {
            return Err((
                Code::NotReady,
                "the sandbox (bwrap) isn't available, so I only run commands that just look".into(),
            ));
        }
        sandbox::wrap(&protect(d), &argv)
    } else {
        argv
    };
    ex.run(&Run {
        argv,
        cwd: Some(cwd.to_path_buf()),
        timeout: Some(timeout),
        detach,
        ..Run::default()
    })
    .map_err(|e| (Code::Io, e.to_string()))
}

fn action_shell(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let line = str_of(p, "command").ok_or_else(|| bad("\"command\" is required"))?;
    let cwd = cwd_of(d, p);
    let verdict = classify(d, line, &cwd);
    let timeout = Duration::from_secs(
        p.get("timeout")
            .and_then(Value::as_u64)
            .map_or(60, |t| t.clamp(1, 600)),
    );
    let spec = Spec {
        action: "shell",
        what: line.to_string(),
        verdict,
        cwd: Some(cwd.clone()),
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let out = run_boxed(
        d,
        vec!["bash".into(), "-c".into(), line.to_string()],
        &cwd,
        timeout,
        false,
        &spec.verdict,
    )?;
    if spec.verdict.taints {
        taint_turn(p);
    }
    let said = if out.timed_out {
        format!(
            "It didn't finish in {} s, so I stopped it.",
            timeout.as_secs()
        )
    } else if out.ok() {
        format!(
            "Ran it: {} line{} of output.",
            lines(&out.stdout),
            if lines(&out.stdout) == 1 { "" } else { "s" }
        )
    } else {
        format!(
            "It failed (exit {}).",
            out.code.map_or("?".into(), |c| c.to_string())
        )
    };
    finish(d, p, &spec, &ran, &out, began, said)
}

/// What a run read from outside taints the rest of the turn.
fn taint_turn(p: &Map<String, Value>) {
    if let (Some(c), Some(t)) = (
        p.get("conversation").and_then(Value::as_i64),
        p.get("turn").and_then(Value::as_str),
    ) {
        taint(c, Some(t.to_string()));
    }
}

// ---- programs ------------------------------------------------------------------------------------------------------

/// Quotes one argument so `classify` reads it as one word.
fn quote(a: &str) -> String {
    if !a.is_empty()
        && a.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@,+%".contains(c))
    {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', "'\\''"))
    }
}

fn action_run(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    // A file to open, with the default app or the one named (D83).
    if let Some(path) = str_of(p, "path") {
        return action_open(d, p, confirmed, path);
    }
    // An app by name: the panel's own launcher (its desktop entries are the person's installed apps).
    if let Some(app) = str_of(p, "app") {
        let rows = panel("apps_query", json!({"text": app, "limit": 3, "gen": 1}))
            .map_err(|e| (Code::Io, e))?;
        let rows = rows["rows"].as_array().cloned().unwrap_or_default();
        let Some(first) = rows.first() else {
            return Ok(
                json!({"found": false, "said": format!("I don't have an app called \u{201c}{app}\u{201d}.")}),
            );
        };
        let (id, name) = (
            first["id"].as_str().unwrap_or(""),
            first["name"].as_str().unwrap_or(app),
        );
        let mut v = Verdict::default();
        v.found.push((Reach::Read, "opens an installed app".into()));
        let spec = Spec {
            action: "run",
            what: format!("open {name}"),
            verdict: v,
            cwd: None,
            always_ask: None,
        };
        let ran = match gate(d, p, &spec, confirmed)? {
            Go::Reply(r) => return Ok(r),
            Go::Run(r) => r,
        };
        let began = Instant::now();
        panel("app_launch", json!({"app_id": id, "query": app})).map_err(|e| (Code::Io, e))?;
        return finish(
            d,
            p,
            &spec,
            &ran,
            &Out {
                code: Some(0),
                ..Out::default()
            },
            began,
            format!("Opening {name}."),
        );
    }
    let program = str_of(p, "program").ok_or_else(|| {
        bad("\"app\" (an installed app) or \"program\" (an executable) is required")
    })?;
    let args: Vec<String> = p
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let args = gui_args(program, args);
    let line = std::iter::once(program.to_string())
        .chain(args.iter().cloned())
        .map(|a| quote(&a))
        .collect::<Vec<_>>()
        .join(" ");
    let cwd = cwd_of(d, p);
    let mut verdict = classify(d, &line, &cwd);
    // Starting a program leaves it running: at least `exec`, since what it does afterwards is its own.
    if verdict.worst() < Reach::Exec
        && !matches!(
            program.rsplit('/').next().unwrap_or(""),
            "xdg-open" | "notify-send"
        )
    {
        verdict
            .found
            .push((Reach::Exec, "a program that keeps running".into()));
    }
    let spec = Spec {
        action: "run",
        what: line.clone(),
        verdict,
        cwd: Some(cwd.clone()),
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let mut argv = vec![program.to_string()];
    argv.extend(args);
    let wait = p.get("wait").and_then(Value::as_bool).unwrap_or(false);
    let out = run_boxed(d, argv, &cwd, Duration::from_secs(60), !wait, &spec.verdict)?;
    finish(
        d,
        p,
        &spec,
        &ran,
        &out,
        began,
        format!("Started {}.", program.rsplit('/').next().unwrap_or(program)),
    )
}

// ---- finding and opening a file (D83) ------------------------------------------------------------------------------

/// Folders to look in, nearest first: where that kind of thing is usually kept, then the other usual folders, then home.
fn search_tiers(d: &Daemon, kind: katniss_hands::find::Kind) -> Vec<Vec<PathBuf>> {
    use katniss_hands::find::Kind;
    let h = &d.paths.home;
    let in_home = |names: &[&str]| names.iter().map(|n| h.join(n)).collect::<Vec<_>>();
    let near = match kind {
        Kind::Video => in_home(&["Videos", "Movies", "Downloads", "Desktop"]),
        Kind::Audio => in_home(&["Music", "Downloads", "Desktop"]),
        Kind::Image => in_home(&["Pictures", "Downloads", "Desktop"]),
        Kind::Document => in_home(&["Documents", "Downloads", "Desktop"]),
        Kind::Any | Kind::Folder => in_home(&["Documents", "Downloads", "Desktop", "Projects"]),
    };
    let usual = in_home(&[
        "Documents",
        "Pictures",
        "Music",
        "Videos",
        "Projects",
        "Desktop",
    ]);
    vec![near, usual, vec![h.clone()]]
}

fn tilde(d: &Daemon, p: &std::path::Path) -> String {
    match p.strip_prefix(&d.paths.home) {
        Ok(r) if r.as_os_str().is_empty() => "~".into(),
        Ok(r) => format!("~/{}", r.display()),
        Err(_) => p.display().to_string(),
    }
}

/// `files {do: find, query, kind?, in?, limit?}`: a file or folder by the words of its name. Names, sizes and dates only:
/// never contents; secret files, hidden and build folders are skipped. An empty answer is an answer: it says where it looked.
fn action_find(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    use katniss_hands::find as fnd;
    let words = str_of(p, "query")
        .ok_or_else(|| bad("\"query\" is the words of the name, like \"vacation trip\""))?;
    let kind = fnd::Kind::parse(str_of(p, "kind").unwrap_or(""));
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(8)
        .clamp(1, 25) as usize;
    let tiers = match str_of(p, "in") {
        Some(inside) => vec![vec![resolve_path(d, p, inside)]],
        None => search_tiers(d, kind),
    };
    let mut verdict = Verdict::default();
    match tiers.as_slice() {
        [one] if str_of(p, "in").is_some() => {
            let root = one[0].clone();
            verdict = file_verdict(d, &[&root], &[], &[]);
        }
        _ => verdict
            .found
            .push((Reach::Read, "looks for a file by its name".into())),
    }
    let spec = Spec {
        action: "files",
        what: format!("find \u{201c}{words}\u{201d}"),
        verdict,
        cwd: None,
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let found = fnd::find(&fnd::Query {
        words: words.to_string(),
        kind,
        tiers,
        limit,
        max_visited: 400_000,
        budget: Duration::from_secs(4),
    });
    // A name someone else chose (the Downloads folder, /tmp) is outside text: the rest of the turn is previewed.
    let outside = |q: &std::path::Path| {
        q.starts_with(d.paths.home.join("Downloads")) || q.starts_with("/tmp")
    };
    if found.hits.iter().any(|h| outside(&h.path)) {
        taint_turn(p);
    }
    let where_ = found
        .searched
        .iter()
        .map(|q| tilde(d, q))
        .collect::<Vec<_>>();
    let files: Vec<Value> = found
        .hits
        .iter()
        .map(|h| {
            json!({
                "path": h.path.display().to_string(),
                "name": h.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                "folder": h.path.parent().map(|f| tilde(d, f)).unwrap_or_default(),
                "kind": if h.is_dir { "folder" } else { "file" },
                "size_bytes": h.size,
                "modified": chrono::DateTime::from_timestamp(h.modified, 0)
                    .map(|t| t.format("%Y-%m-%d").to_string()),
            })
        })
        .collect();
    let said = match found.hits.as_slice() {
        [] => format!(
            "I didn't find anything called \u{201c}{words}\u{201d} in {}.{}",
            where_.join(", "),
            if found.complete {
                ""
            } else {
                " I stopped before I had looked everywhere."
            }
        ),
        [one] => format!(
            "Found {} in {}.",
            one.path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            one.path.parent().map(|f| tilde(d, f)).unwrap_or_default()
        ),
        [best, ..] => format!(
            "{} match{}; the closest is {} in {}.",
            found.total,
            if found.total == 1 { "" } else { "es" },
            best.path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            best.path.parent().map(|f| tilde(d, f)).unwrap_or_default()
        ),
    };
    let listing = found
        .hits
        .iter()
        .map(|h| h.path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let mut r = finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            stdout: listing,
            ..Out::default()
        },
        began,
        said,
    )?;
    r["found"] = json!(!found.hits.is_empty());
    r["total"] = json!(found.total);
    r["complete"] = json!(found.complete);
    r["searched"] = json!(where_);
    r["files"] = json!(files);
    Ok(r)
}

/// What the person's default app for this file is, by its desktop-file name ("mpv"); `None` when nothing is set.
fn default_app_for(path: &std::path::Path) -> Option<(String, String)> {
    let ex = machine();
    let ask = |argv: &[&str]| -> String {
        ex.run(&Run {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            timeout: Some(Duration::from_secs(3)),
            ..Run::default()
        })
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default()
    };
    let mime = ask(&["xdg-mime", "query", "filetype", &path.to_string_lossy()]);
    if mime.is_empty() {
        return None;
    }
    let desktop = ask(&["xdg-mime", "query", "default", &mime]);
    if desktop.is_empty() {
        return None;
    }
    Some((mime, desktop.trim_end_matches(".desktop").to_string()))
}

/// A media player started as a bare program has no window for an audio file (nothing to see, nothing to close). mpv's own
/// desktop entry starts it in its window mode; a program started by name gets the same (D83, found live).
fn gui_args(program: &str, mut args: Vec<String>) -> Vec<String> {
    let name = program.rsplit('/').next().unwrap_or(program);
    if name == "mpv"
        && !args.iter().any(|a| {
            a.starts_with("--player-operation-mode")
                || a.starts_with("--force-window")
                || a == "--no-video"
        })
    {
        args.insert(0, "--player-operation-mode=pseudo-gui".into());
    }
    args
}

/// `run {path, app?}`: opens a file with the person's default app for it, or with the app they named. A file that could run
/// code (an executable, a script, a launcher) is a program, not a document: it goes through `run program` and its rails.
fn action_open(d: &Daemon, p: &Map<String, Value>, confirmed: bool, said_path: &str) -> OpResult {
    use std::os::unix::fs::PermissionsExt;
    let path = resolve_path(d, p, said_path);
    let shown = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    if !path.exists() {
        return Ok(
            json!({"opened": false, "found": false, "said": format!("{shown} isn't there.")}),
        );
    }
    let mut verdict = file_verdict(d, &[&path], &[], &[]);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let executable = path.is_file()
        && (path
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
            || matches!(
                ext.as_str(),
                "sh" | "desktop" | "appimage" | "run" | "bin" | "py"
            ));
    if executable {
        verdict
            .found
            .push((Reach::Exec, "could run code when opened".into()));
    }
    // The app: the one named, or the default for this kind of file.
    let (argv, app_name) = match str_of(p, "app") {
        Some(app) => {
            let rows = panel("apps_query", json!({"text": app, "limit": 3, "gen": 1}))
                .map_err(|e| (Code::Io, e))?;
            let Some(first) = rows["rows"].as_array().and_then(|r| r.first().cloned()) else {
                return Ok(json!({"opened": false, "found": false,
                    "said": format!("I don't have an app called \u{201c}{app}\u{201d}.")}));
            };
            let id = first["id"].as_str().unwrap_or("").to_string();
            let name = first["name"].as_str().unwrap_or(app).to_string();
            (
                vec![
                    "uwsm-app".to_string(),
                    "--".into(),
                    "gtk-launch".into(),
                    format!("{id}.desktop"),
                    path.to_string_lossy().to_string(),
                ],
                name,
            )
        }
        None => match default_app_for(&path) {
            Some((_, app)) => (
                vec!["xdg-open".to_string(), path.to_string_lossy().to_string()],
                app,
            ),
            None => {
                return Ok(json!({"opened": false, "found": true,
                    "said": format!("Nothing is set to open {shown}. Tell me which app to use.")}))
            }
        },
    };
    verdict
        .found
        .push((Reach::Read, format!("opens it in {app_name}")));
    let spec = Spec {
        action: "run",
        what: format!("open {shown} in {app_name}"),
        verdict,
        cwd: None,
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let out = machine()
        .run(&Run {
            argv,
            timeout: Some(Duration::from_secs(10)),
            detach: true,
            ..Run::default()
        })
        .map_err(|e| (Code::Io, e.to_string()))?;
    let mut r = finish(
        d,
        p,
        &spec,
        &ran,
        &out,
        began,
        format!("Opening {shown} in {app_name}."),
    )?;
    r["opened"] = json!(out.ok());
    r["app"] = json!(app_name);
    r["path"] = json!(path.display().to_string());
    Ok(r)
}

// ---- Claude sessions -----------------------------------------------------------------------------------------------

fn action_claude(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let mode = str_of(p, "mode").unwrap_or("terminal");
    let prompt = str_of(p, "prompt");
    let cwd = cwd_of(d, p);
    match mode {
        "thread" => Ok(
            json!({"use": "coding_start", "said": "A coding thread is started with the coding_start tool: it is followed, visible and answerable. Use that."}),
        ),
        "terminal" => {
            let term = std::env::var("TERMINAL")
                .ok()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "ghostty".into());
            let mut argv = vec![term.clone()];
            if term.ends_with("ghostty") {
                argv.push(format!("--working-directory={}", cwd.display()));
            }
            argv.push("-e".into());
            argv.push("claude".into());
            if let Some(pr) = prompt {
                argv.push(pr.to_string());
            }
            let line = argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
            let mut v = Verdict::default();
            v.found.push((
                Reach::Exec,
                "a Claude session in a terminal can run commands and edit files".into(),
            ));
            let spec = Spec {
                action: "claude",
                what: format!(
                    "open a Claude session in {}{}",
                    cwd.display(),
                    prompt.map_or(String::new(), |p| format!(
                        " starting with: {}",
                        cap(p, 80).0
                    ))
                ),
                verdict: v,
                cwd: Some(cwd.clone()),
                always_ask: None,
            };
            let ran = match gate(d, p, &spec, confirmed)? {
                Go::Reply(r) => return Ok(r),
                Go::Run(r) => r,
            };
            let began = Instant::now();
            let out = machine()
                .run(&Run {
                    argv,
                    cwd: Some(cwd),
                    detach: true,
                    ..Run::default()
                })
                .map_err(|e| (Code::Io, e.to_string()))?;
            let _ = line;
            finish(
                d,
                p,
                &spec,
                &ran,
                &out,
                began,
                "Opened a Claude session in a terminal.".into(),
            )
        }
        "headless" => {
            let prompt = prompt.ok_or_else(|| bad("\"prompt\" is required for a headless call"))?;
            let mut v = Verdict::default();
            v.found.push((
                Reach::Exec,
                "a Claude call can run commands and edit files".into(),
            ));
            let spec = Spec {
                action: "claude",
                what: format!(
                    "one claude -p call in {}: {}",
                    cwd.display(),
                    cap(prompt, 120).0
                ),
                verdict: v,
                cwd: Some(cwd.clone()),
                always_ask: Some("this uses one call of your Claude subscription".into()),
            };
            let ran = match gate(d, p, &spec, confirmed)? {
                Go::Reply(r) => return Ok(r),
                Go::Run(r) => r,
            };
            let began = Instant::now();
            let out = run_boxed(
                d,
                vec!["claude".into(), "-p".into(), prompt.to_string()],
                &cwd,
                Duration::from_secs(300),
                false,
                &spec.verdict,
            )?;
            finish(d, p, &spec, &ran, &out, began, "Claude answered.".into())
        }
        other => Err(bad(format!(
            "{other:?} isn't a mode: terminal, headless or thread"
        ))),
    }
}

// ---- files ---------------------------------------------------------------------------------------------------------

fn undo_store(d: &Daemon) -> katniss_hands::files::Undo {
    katniss_hands::files::Undo::new(&d.paths.data_dir.join("actions"))
}

/// A path as the person said it (`~`, relative to `cwd`), made absolute and followed through symlinks, so a link into a
/// protected place is that place.
fn resolve_path(d: &Daemon, p: &Map<String, Value>, said: &str) -> PathBuf {
    let base = d.paths.expand(said);
    let joined = if base.is_absolute() {
        base
    } else {
        cwd_of(d, p).join(base)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c.as_os_str()),
        }
    }
    if let Ok(c) = std::fs::canonicalize(&out) {
        return c;
    }
    match (
        out.parent().and_then(|p| std::fs::canonicalize(p).ok()),
        out.file_name(),
    ) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => out,
    }
}

/// Where a file action may reach: the person's home and the temporary folders. Anything else needs root.
fn within_reach(d: &Daemon, p: &std::path::Path) -> bool {
    p.starts_with(&d.paths.home)
        || p.starts_with("/tmp")
        || p.starts_with("/var/tmp")
        || p.starts_with(std::env::temp_dir())
}

fn config_like(d: &Daemon, p: &std::path::Path) -> bool {
    p.starts_with(d.paths.home.join(".config"))
        || p.parent() == Some(d.paths.home.as_path())
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
}

fn file_verdict(
    d: &Daemon,
    reads: &[&std::path::Path],
    writes: &[&std::path::Path],
    removes: &[&std::path::Path],
) -> Verdict {
    let pr = protect(d);
    let mut v = Verdict::default();
    for r in reads {
        if katniss_hands::files::is_secret(r) {
            v.found.push((
                Reach::Never,
                format!("{} is a secret file: I never read those", r.display()),
            ));
        } else if r.starts_with(d.paths.home.join("Downloads")) || r.starts_with("/tmp") {
            v.taints = true;
            v.found.push((
                Reach::Read,
                "reads a file that may have come from outside".into(),
            ));
        } else {
            v.found.push((Reach::Read, "reads a file".into()));
        }
    }
    for w in writes.iter().chain(removes.iter()) {
        if pr.covers(w) {
            v.found.push((
                Reach::Never,
                format!("{} is part of what takes her back", w.display()),
            ));
        } else if !within_reach(d, w) {
            v.found
                .push((Reach::Root, format!("{} is outside your home", w.display())));
        }
    }
    for w in writes {
        if !pr.covers(w) && within_reach(d, w) {
            let existed = w.exists();
            v.found.push((
                Reach::Write,
                if existed {
                    format!("changes {} (the original is kept for undo)", w.display())
                } else {
                    format!("makes {}", w.display())
                },
            ));
        }
    }
    for r in removes {
        if !pr.covers(r) && within_reach(d, r) {
            v.clobbers.push(r.to_path_buf());
            v.found
                .push((Reach::Delete, format!("moves {} to the trash", r.display())));
        }
    }
    v
}

fn files_err(e: katniss_hands::Error) -> (Code, String) {
    match e {
        katniss_hands::Error::Invalid(m) => (Code::BadRequest, m),
        other => (Code::Io, other.to_string()),
    }
}

/// Keeps every file under `p` (a folder is walked) in the recorder; the total over the cap is marked too big.
fn keep_tree(
    rec: &mut katniss_hands::files::Recorder<'_>,
    p: &std::path::Path,
) -> Result<(), katniss_hands::Error> {
    if p.is_dir() && !p.is_symlink() {
        rec.keep(p)?;
        for e in std::fs::read_dir(p)?.flatten() {
            keep_tree(rec, &e.path())?;
        }
        Ok(())
    } else {
        rec.keep(p)
    }
}

fn action_files(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    use katniss_hands::files as f;
    let what = str_of(p, "do")
        .ok_or_else(|| bad("\"do\" is find, read, write, edit, copy, move, mkdir or trash"))?;
    if what == "find" {
        return action_find(d, p, confirmed);
    }
    let path = resolve_path(
        d,
        p,
        str_of(p, "path").ok_or_else(|| bad("\"path\" is required"))?,
    );
    let to = str_of(p, "to").map(|t| resolve_path(d, p, t));
    let (verdict, words) = match what {
        "read" => (
            file_verdict(d, &[&path], &[], &[]),
            format!("read {}", path.display()),
        ),
        "write" => (
            file_verdict(d, &[], &[&path], &[]),
            format!(
                "write {} bytes to {}",
                str_of(p, "content").map_or(0, str::len),
                path.display()
            ),
        ),
        "edit" => (
            file_verdict(d, &[&path], &[&path], &[]),
            format!("edit {}", path.display()),
        ),
        "mkdir" => (
            file_verdict(d, &[], &[&path], &[]),
            format!("make the folder {}", path.display()),
        ),
        "trash" => (
            file_verdict(d, &[], &[], &[&path]),
            format!("move {} to the trash", path.display()),
        ),
        "copy" | "move" => {
            let to = to.as_ref().ok_or_else(|| bad("\"to\" is required"))?;
            let mut v = file_verdict(d, &[&path], &[to], &[]);
            if what == "move" {
                v.found.extend(
                    file_verdict(d, &[], &[&path], &[])
                        .found
                        .into_iter()
                        .filter(|(r, _)| matches!(r, Reach::Never | Reach::Root)),
                );
            }
            (v, format!("{what} {} to {}", path.display(), to.display()))
        }
        other => {
            return Err(bad(format!(
            "{other:?} isn't a files action: find, read, write, edit, copy, move, mkdir or trash"
        )))
        }
    };
    let spec = Spec {
        action: "files",
        what: words.clone(),
        verdict,
        cwd: None,
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let now_ = now();
    if what == "read" {
        let (text, cut) = f::read_capped(
            &path,
            str_of(p, "max")
                .and_then(|m| m.parse().ok())
                .unwrap_or(32 * 1024)
                .min(64 * 1024),
        )
        .map_err(files_err)?;
        if spec.verdict.taints {
            taint_turn(p);
        }
        let mut r = finish(
            d,
            p,
            &spec,
            &ran,
            &Out {
                code: Some(0),
                stdout: String::new(),
                ..Out::default()
            },
            began,
            format!("Read {}.", path.display()),
        )?;
        r["content"] = json!(redact(&text).text);
        r["truncated"] = json!(cut);
        return Ok(r);
    }
    let undo = undo_store(d);
    let mut rec = undo.begin(now_, &words);
    let mut backup: Option<PathBuf> = None;
    let target = to.clone().unwrap_or_else(|| path.clone());
    let result: Result<String, katniss_hands::Error> = (|| match what {
        "write" => {
            let content = p
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| katniss_hands::Error::Invalid("\"content\" is required".into()))?;
            rec.keep(&path)?;
            if config_like(d, &path) {
                backup = f::backup_beside(&path, now_)?;
            }
            f::write_whole(&path, content.as_bytes())?;
            Ok(format!("Wrote {}.", path.display()))
        }
        "edit" => {
            let old = p.get("old").and_then(Value::as_str).unwrap_or("");
            let new = p.get("new").and_then(Value::as_str).unwrap_or("");
            let (text, _) = f::read_capped(&path, 4 * 1024 * 1024)?;
            let (out, n) = f::replace_in(
                &text,
                old,
                new,
                p.get("all").and_then(Value::as_bool).unwrap_or(false),
            )?;
            rec.keep(&path)?;
            if config_like(d, &path) {
                backup = f::backup_beside(&path, now_)?;
            }
            f::write_whole(&path, out.as_bytes())?;
            Ok(format!(
                "Edited {} ({n} change{}).",
                path.display(),
                if n == 1 { "" } else { "s" }
            ))
        }
        "mkdir" => {
            rec.keep(&path)?;
            std::fs::create_dir_all(&path)?;
            Ok(format!("Made {}.", path.display()))
        }
        "copy" => {
            if path.is_dir() {
                return Err(katniss_hands::Error::Invalid(
                    "I copy files, not folders; use a shell command for a folder".into(),
                ));
            }
            rec.keep(&target)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&path, &target)?;
            Ok(format!("Copied it to {}.", target.display()))
        }
        "move" => {
            keep_tree(&mut rec, &path)?;
            rec.keep(&target)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(&path, &target)?;
            Ok(format!("Moved it to {}.", target.display()))
        }
        "trash" => {
            keep_tree(&mut rec, &path)?;
            let o = machine().run(&Run {
                argv: vec![
                    "gio".into(),
                    "trash".into(),
                    path.to_string_lossy().into_owned(),
                ],
                timeout: Some(Duration::from_secs(30)),
                ..Run::default()
            })?;
            if !o.ok() {
                return Err(katniss_hands::Error::Io(format!(
                    "gio trash: {}",
                    o.stderr.trim()
                )));
            }
            Ok(format!("Moved {} to the trash.", path.display()))
        }
        _ => Err(katniss_hands::Error::Invalid("unknown".into())),
    })();
    let said = match result {
        Ok(s) => s,
        Err(e) => return Err(files_err(e)),
    };
    let too_big = rec.too_big();
    let record = rec.finish().map_err(files_err)?;
    let mut r = finish_u(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        said,
        Some(&record.id),
    )?;
    if let Some(b) = backup {
        r["backup"] = json!(b);
        r["said"] = json!(format!(
            "{} A copy of the original config is beside it: {}.",
            r["said"].as_str().unwrap_or(""),
            b.display()
        ));
    }
    if too_big {
        r["said"] = json!(format!(
            "{} Part of it was too big to keep, so this can't be undone.",
            r["said"].as_str().unwrap_or("")
        ));
        r["undo"] = Value::Null;
    } else {
        r["said"] = json!(format!(
            "{} Say \"undo that\" to put it back.",
            r["said"].as_str().unwrap_or("")
        ));
    }
    Ok(r)
}

/// `undo {id}`: puts back what a file action changed (the log's number, or the undo id). A file changed again since is
/// kept aside, not overwritten.
fn action_undo(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let said_id = match p.get("id") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => {
            // "undo that": the newest action that kept originals.
            log(d)
                .read(50, None, Some("files"))
                .into_iter()
                .find_map(|e| e["undo"].as_str().map(String::from))
                .ok_or_else(|| bad("there is nothing of mine to undo"))?
        }
    };
    let id = match said_id.parse::<u64>() {
        Ok(n) => log(d)
            .get(n)
            .and_then(|e| e["undo"].as_str().map(String::from))
            .ok_or_else(|| bad(format!("action {n} kept no originals")))?,
        Err(_) => said_id,
    };
    let undo = undo_store(d);
    let rec = undo.load(&id).map_err(files_err)?;
    let pr = protect(d);
    let mut v = Verdict::default();
    for it in &rec.items {
        if pr.covers(&it.path) {
            v.found.push((
                Reach::Never,
                format!("{} is part of what takes her back", it.path.display()),
            ));
        }
    }
    v.found
        .push((Reach::Write, "puts the originals back".into()));
    let spec = Spec {
        action: "undo",
        what: format!("undo: {}", rec.what),
        verdict: v,
        cwd: None,
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let done = undo.undo(&id, now()).map_err(files_err)?;
    // The person took back what she did to their files: a signal she learns from (D73).
    let _ = katniss_core::learn::record(
        &d.db(),
        &katniss_core::learn::NewEvent::person("undo", &format!("hands:{id}"), now())
            .capability("hands:files")
            .outcome("undone")
            .detail(&rec.what),
    );
    let mut r = finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        format!(
            "Put it back: {} thing{}.",
            done.len(),
            if done.len() == 1 { "" } else { "s" }
        ),
    )?;
    r["done"] = json!(done);
    Ok(r)
}

// ---- keys, clicks and looking -------------------------------------------------------------------------------------

/// Windows she has been let look at: `(scope, until)`, the scope a window's handle or "screen". One yes lasts
/// `hands.look_minutes`; it ends on time, on closing the window (the handle goes), or on "stop looking".
static LOOKS: OnceLock<Mutex<Vec<(String, i64)>>> = OnceLock::new();

fn looks() -> std::sync::MutexGuard<'static, Vec<(String, i64)>> {
    LOOKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn looking(scope: &str) -> bool {
    let t = now();
    let mut l = looks();
    l.retain(|(_, until)| *until > t);
    l.iter().any(|(s, _)| s == scope)
}

fn grant_look(d: &Daemon, scope: &str) {
    let minutes = config(d).hands.look_minutes as i64;
    if minutes > 0 {
        looks().push((scope.to_string(), now() + minutes * 60));
    }
}

fn pick_window(
    d: &Daemon,
    p: &Map<String, Value>,
    all: &[windows::Window],
) -> Result<windows::Window, Value> {
    let _ = d;
    let said = str_of(p, "target").unwrap_or("active");
    match windows::resolve(all, said, None) {
        windows::Found::One(w) => Ok(w.clone()),
        windows::Found::Many(m) => Err(
            json!({"ambiguous": true, "windows": m.iter().map(|w| w.public()).collect::<Vec<_>>(), "said": format!("Which window? {} of them match; say the handle or the workspace.", m.len())}),
        ),
        windows::Found::None => Err(
            json!({"found": false, "said": format!("I don't see a window like \u{201c}{said}\u{201d}.")}),
        ),
    }
}

fn action_keys(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    use katniss_hands::keys;
    let text = str_of(p, "text");
    let combo = match str_of(p, "combo") {
        Some(c) => Some(keys::parse_combo(c).map_err(|e| bad(e.to_string()))?),
        None => None,
    };
    if text.is_none() == combo.is_none() {
        return Err(bad(
            "give \"text\" to type, or \"combo\" (like ctrl+s) to press, not both",
        ));
    }
    if text.is_some_and(|t| t.chars().count() > 2000) {
        return Err(bad("that is more than 2000 characters; type it in parts"));
    }
    let ex = machine();
    let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    let w = match pick_window(d, p, &all) {
        Ok(w) => w,
        Err(r) => return Ok(r),
    };
    let words = match (&text, &combo) {
        (Some(t), _) => format!("type {} characters into {}", t.chars().count(), w.class),
        (_, Some((m, k))) => format!(
            "press {} in {}",
            m.iter()
                .chain(std::iter::once(k))
                .cloned()
                .collect::<Vec<_>>()
                .join("+"),
            w.class
        ),
        _ => String::new(),
    };
    let spec = Spec {
        action: "keys",
        what: words.clone(),
        verdict: keys::verdict(&w, text, combo.as_ref()),
        cwd: None,
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    // Typing goes to the focused window: focus it, and check it really is the one before a key is sent.
    windows::apply(ex.as_ref(), &windows::Act::Focus, Some(&w), &all)
        .map_err(|e| (Code::Io, e.to_string()))?;
    let now_active = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    if !now_active
        .iter()
        .any(|x| x.focused && x.address == w.address)
    {
        return Err((
            Code::Io,
            "that window didn't take focus, so I typed nothing".into(),
        ));
    }
    let argv = match (&text, &combo) {
        (Some(t), _) => keys::text_argv(t),
        (_, Some((m, k))) => keys::combo_argv(m, k),
        _ => unreachable!(),
    };
    keys::type_it(ex.as_ref(), argv).map_err(|e| (Code::Io, e.to_string()))?;
    finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        format!("Done: {words}."),
    )
}

fn action_click(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    use katniss_hands::keys;
    let ex = machine();
    let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    let w = match pick_window(d, p, &all) {
        Ok(w) => w,
        Err(r) => return Ok(r),
    };
    let (x, y) = (
        p.get("x")
            .and_then(Value::as_i64)
            .ok_or_else(|| bad("\"x\" (pixels from the window's left) is required"))?,
        p.get("y")
            .and_then(Value::as_i64)
            .ok_or_else(|| bad("\"y\" (pixels from the window's top) is required"))?,
    );
    let button = str_of(p, "button").unwrap_or("left");
    let words = format!("{button}-click at ({x}, {y}) in {}", w.class);
    let spec = Spec {
        action: "click",
        what: words.clone(),
        verdict: keys::verdict(&w, None, None),
        cwd: None,
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    keys::click(ex.as_ref(), &w, x, y, button).map_err(|e| (Code::Io, e.to_string()))?;
    finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        format!("Done: {words}."),
    )
}

/// `screen {what: window|screen, target?, do?: stop}`: a picture of one window (or the whole screen at half size) for her to
/// look at. Pixels can't be redacted and go to Claude, so it takes the person's yes; one yes lets her look at that window
/// for `hands.look_minutes` (to find her way around it), and ends on "stop looking". Never for secrets or private windows.
fn action_screen(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    if str_of(p, "do") == Some("stop") {
        let n = looks().len();
        looks().clear();
        return Ok(
            json!({"stopped": true, "said": if n > 0 { "I've stopped looking." } else { "I wasn't looking at anything." }}),
        );
    }
    let ex = machine();
    let whole = str_of(p, "what") == Some("screen");
    let (window, scope, label) = if whole {
        (None, "screen".to_string(), "your whole screen".to_string())
    } else {
        let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
        match pick_window(d, p, &all) {
            Ok(w) => {
                let s = w.address.clone();
                let l = format!("your {} window", w.class);
                (Some(w), s, l)
            }
            Err(r) => return Ok(r),
        }
    };
    let mut v = Verdict::default();
    if let Some(w) = &window {
        if let Err(why) = katniss_hands::screen::may_look(w) {
            v.found.push((Reach::Never, why));
        }
    }
    v.taints = true;
    v.found.push((Reach::Read, "looks at the screen".into()));
    let live = looking(&scope);
    let minutes = config(d).hands.look_minutes;
    let ask = (!live).then(|| {
        format!(
            "this sends a picture of {label} to Claude, and pixels can't be cleaned of secrets{}",
            if minutes > 0 {
                format!("; one yes lets me look at it for {minutes} minutes")
            } else {
                String::new()
            }
        )
    });
    let spec = Spec {
        action: "screen",
        what: format!("look at {label}"),
        verdict: v,
        cwd: None,
        always_ask: ask,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let path = katniss_hands::screen::take(ex.as_ref(), &d.paths.data_dir, window.as_ref(), now())
        .map_err(|e| (Code::Io, e.to_string()))?;
    if !live {
        grant_look(d, &scope);
    }
    taint_turn(p);
    let mut r = finish(
        d,
        p,
        &spec,
        &ran,
        &Out {
            code: Some(0),
            ..Out::default()
        },
        began,
        format!("Looking at {label}."),
    )?;
    r["image_path"] = json!(path);
    r["looking_for_minutes"] = json!(if minutes > 0 { minutes } else { 0 });
    r["said"] = json!(format!(
        "{} The picture is attached; say what you see and what you'll do next.",
        r["said"].as_str().unwrap_or("")
    ));
    Ok(r)
}

// ---- root ----------------------------------------------------------------------------------------------------------

/// Root calls are started by the user's systemd manager, not as children of this daemon: its unit sets
/// `NoNewPrivileges=yes` (kept), and with that flag `sudo` and `pkexec` can't escalate. `--pipe --wait` brings the output
/// and the exit code back.
fn via_manager(argv: Vec<String>) -> Vec<String> {
    [
        "systemd-run",
        "--user",
        "--pipe",
        "--wait",
        "--quiet",
        "--collect",
        "--",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain(argv)
    .collect()
}

fn helper_installed() -> bool {
    #[cfg(test)]
    {
        ROOT_HELPER.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        // /etc/sudoers.d is root-only: the line can't be seen from here, so a missing one shows up as sudo's own answer below.
        std::path::Path::new(katniss_root::HELPER_PATH).is_file()
    }
}

/// `root {kind: service|install|remove|timezone|journal, …}`: the helper's named actions (A20 path 1). The helper checks
/// every argument again; with no password, so the rails (not a dialog) are what stop a mishearing.
fn action_root(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    use katniss_root::{Action, Verb};
    let kind = str_of(p, "kind")
        .ok_or_else(|| bad("\"kind\" is service, install, remove, timezone or journal"))?;
    let strs = |k: &str| -> Vec<String> {
        p.get(k)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut args: Vec<String> = vec![kind.to_string()];
    match kind {
        "service" => {
            args.push(str_of(p, "verb").unwrap_or("status").to_string());
            args.push(
                str_of(p, "unit")
                    .ok_or_else(|| bad("\"unit\" is required"))?
                    .to_string(),
            );
        }
        "install" | "remove" => args.extend(strs("names")),
        "timezone" => args.push(
            str_of(p, "tz")
                .ok_or_else(|| bad("\"tz\" (like Asia/Kolkata) is required"))?
                .to_string(),
        ),
        "journal" => {
            for (k, flag) in [("lines", "--lines"), ("boot", "--boot")] {
                if let Some(n) = p.get(k).and_then(Value::as_i64) {
                    args.push(flag.into());
                    args.push(n.to_string());
                }
            }
            if let Some(u) = str_of(p, "unit") {
                args.push("--unit".into());
                args.push(u.to_string());
            }
        }
        other => {
            return Err(bad(format!(
                "{other:?} isn't a root action: service, install, remove, timezone or journal"
            )))
        }
    }
    let action = match katniss_root::parse(&args) {
        Ok(a) => a,
        Err(why) => {
            return Ok(json!({"refused": true, "said": format!("I won't: {why}."), "why": why}))
        }
    };
    if !helper_installed() {
        return Ok(
            json!({"found": false, "said": "I can't do that yet: root actions need a one-time install of my root helper. Run `katniss setup root` and type your password in the system's dialog."}),
        );
    }
    let mut v = Verdict::default();
    v.found.push(match &action {
        Action::Journal { .. } => (Reach::Read, "reads the system journal".into()),
        Action::Service {
            verb: Verb::Status, ..
        } => (Reach::Read, "looks at a service".into()),
        Action::Service { .. } => (
            Reach::Process,
            format!("{} (a system service)", action.words()),
        ),
        Action::Install(_) | Action::Timezone(_) => (
            Reach::Install,
            format!("{} (changes the system)", action.words()),
        ),
        Action::Remove(_) => (
            Reach::Delete,
            format!("{} (removes software)", action.words()),
        ),
    });
    let spec = Spec {
        action: "root",
        what: action.words(),
        verdict: v,
        cwd: None,
        always_ask: None,
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let mut argv = vec![
        "sudo".to_string(),
        "-n".into(),
        katniss_root::HELPER_PATH.into(),
    ];
    argv.extend(args);
    let out = machine()
        .run(&Run {
            argv: via_manager(argv),
            timeout: Some(Duration::from_secs(300)),
            ..Run::default()
        })
        .map_err(|e| (Code::Io, e.to_string()))?;
    let said = if out.ok() {
        format!("Done: {}.", action.words())
    } else if out.stderr.contains("password is required") || out.stderr.contains("not allowed") {
        "Root says no: its permission line isn't there. Run `katniss setup root` and type your password in the system's dialog.".to_string()
    } else {
        format!(
            "That failed (exit {}).",
            out.code.map_or("?".into(), |c| c.to_string())
        )
    };
    finish(d, p, &spec, &ran, &out, began, said)
}

/// `sudo {command}`: any other command as root (A20 path 2). Always a preview with the exact line; on the yes the daemon runs
/// it with `pkexec`, so **the system's own dialog asks for the password and the person types it there**: it never passes
/// through her, the daemon or the log. What is never allowed (her own files, the boot, users, disks, the lock screen) is
/// refused here too.
fn action_sudo(d: &Daemon, p: &Map<String, Value>, confirmed: bool) -> OpResult {
    let line = str_of(p, "command").ok_or_else(|| bad("\"command\" is required"))?;
    let cwd = d.paths.home.clone();
    let mut verdict = classify(d, line, &cwd);
    // Root is the point here; the rest of what the line reaches is what the preview says.
    verdict.found.retain(|(r, _)| !matches!(r, Reach::Root));
    if verdict.found.is_empty() {
        verdict.found.push((Reach::Read, "nothing else".into()));
    }
    let spec = Spec {
        action: "sudo",
        what: line.to_string(),
        verdict,
        cwd: Some(cwd.clone()),
        always_ask: Some(
            "this runs as root: you type your password in the system's own dialog, never to me"
                .into(),
        ),
    };
    let ran = match gate(d, p, &spec, confirmed)? {
        Go::Reply(r) => return Ok(r),
        Go::Run(r) => r,
    };
    let began = Instant::now();
    let out = machine()
        .run(&Run {
            argv: via_manager(vec![
                "pkexec".into(),
                "/usr/bin/bash".into(),
                "-c".into(),
                line.to_string(),
            ]),
            cwd: Some(cwd),
            timeout: Some(Duration::from_secs(300)),
            ..Run::default()
        })
        .map_err(|e| (Code::Io, e.to_string()))?;
    let said = match out.code {
        Some(0) => "Done, as root.".to_string(),
        Some(126) | Some(127) => {
            "The password dialog was dismissed or the password was wrong, so nothing ran."
                .to_string()
        }
        c => format!(
            "It failed (exit {}).",
            c.map_or("?".into(), |c| c.to_string())
        ),
    };
    finish(d, p, &spec, &ran, &out, began, said)
}

// ---- the person's yes ------------------------------------------------------------------------------------------------

pub fn confirmed(d: &Daemon, a: &integ::Confirmed) -> Result<Value, String> {
    let params = a.action.payload["params"]
        .as_object()
        .cloned()
        .ok_or("no params")?;
    // The yes is for exactly this call; it is classified again, and a refusal stands.
    if !config(d).assistant.system_control {
        return Err("her hands are off".into());
    }
    act(d, &params, true).map_err(|e| e.1)
}

mod keep;

#[cfg(test)]
mod tests;
