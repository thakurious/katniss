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
    match str_of(p, "action")
        .ok_or_else(|| bad("\"action\" is log, windows, shell, run or claude"))?
    {
        "log" => action_log(d, p),
        "windows" => action_windows(d, p, confirmed),
        "shell" => action_shell(d, p, confirmed),
        "run" => action_run(d, p, confirmed),
        "claude" => action_claude(d, p, confirmed),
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
    let all = windows::list(ex.as_ref()).map_err(|e| (Code::Io, e.to_string()))?;
    let what = str_of(p, "do").unwrap_or("list");
    if what == "list" {
        let shown: Vec<Value> = all.iter().map(windows::Window::public).collect();
        let apps: Vec<String> = all.iter().map(|w| w.class.clone()).collect();
        return Ok(
            json!({"windows": shown, "said": format!("{} window{} open: {}.", all.len(), if all.len() == 1 { "" } else { "s" }, apps.join(", "))}),
        );
    }
    let workspace = p.get("workspace").and_then(Value::as_i64);
    let act = match what {
        "workspace" => windows::Act::Workspace(
            workspace.ok_or_else(|| bad("\"workspace\" (a number) is required"))?,
        ),
        "focus" => windows::Act::Focus,
        "move" => windows::Act::Move(
            workspace.ok_or_else(|| bad("\"workspace\" (a number) is required"))?,
        ),
        "float" => windows::Act::Float(match str_of(p, "mode").unwrap_or("toggle") {
            "on" | "enable" => "enable",
            "off" | "disable" => "disable",
            _ => "toggle",
        }),
        "close" => windows::Act::Close,
        other => {
            return Err(bad(format!(
                "{other:?} isn't a windows action: list, focus, move, workspace, float or close"
            )))
        }
    };
    let target = if matches!(act, windows::Act::Workspace(_)) {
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

#[cfg(test)]
mod tests;
