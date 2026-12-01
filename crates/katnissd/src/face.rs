//! Her face: the conversation drawn on the Island (PLAN A17.5, A17.12). Every turn's events ([`assistant::engine`])
//! become one Island activity, `katniss.voice`, that changes shape: its `voice` block (`island-voice`) carries the
//! state, the words heard and what the cleanup changed, her spoken step, the tools running, her question's choices
//! and the buttons. Levels of the mic and of her voice go beside it as `voice_level` (≤ 30 a second, only while a
//! turn is open). A panel without `island-voice` gets the plain activity (title, subtitle, buttons) as before.
//!
//! Every button is an op (D40): Stop is `assistant_stop`, a choice and Send/Cancel are `assistant_answer`, Undo is
//! `assistant_undo`, Show opens the Assistant view. Quiet (Do Not Disturb, a recorded call) is said in the block, and
//! the panel draws no light and makes no sound for it.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use katniss_panel_link::{Link, Msg, Writer};
use serde_json::{json, Map, Value};

use crate::state::Daemon;

pub const ACTIVITY: &str = "katniss.voice";
/// Done folds to a pill this long after her voice ends; with an Undo it stays for the undo's 30 s.
const FOLD_AFTER: Duration = Duration::from_millis(1200);
/// A card stays while it is used, then folds (A21.7, D55 (9)).
const CARD_FOLD: Duration = Duration::from_secs(45);
const DONE_TTL: f64 = 2.5;
const UNDO_TTL: f64 = 30.0;

enum Event {
    Turn(Value),
    Level {
        source: &'static str,
        level: f64,
        t: Option<f64>,
    },
    /// Nothing to show any more (the person let go without a turn): the Island drops her face.
    Dismiss,
    /// The first `chars` characters of her line `line` have been heard.
    Spoken {
        line: u64,
        text: String,
        chars: usize,
    },
}

static TX: OnceLock<Mutex<Sender<Event>>> = OnceLock::new();

/// Sends one level to the panel (never blocks the audio threads).
pub fn level(source: &'static str, level: f64, t: Option<f64>) {
    if let Some(tx) = TX.get() {
        let _ = tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Event::Level { source, level, t });
    }
}

/// Her words as they are heard (from `levels`, which follows the audio): the Island streams them.
pub fn spoken(line: u64, text: &str, chars: usize) {
    if let Some(tx) = TX.get() {
        let _ = tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Event::Spoken {
                line,
                text: text.to_string(),
                chars,
            });
    }
}

/// Takes her face off the Island at once (a hold cancelled before any turn began: no turn event will fold it).
pub fn dismiss() {
    if let Some(tx) = TX.get() {
        let _ = tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Event::Dismiss);
    }
}

/// Starts her face: listens to every turn and keeps the Island's activity in step.
pub fn spawn(d: Arc<Daemon>) {
    let (tx, rx) = mpsc::channel();
    if TX.set(Mutex::new(tx.clone())).is_err() {
        return;
    }
    let (etx, mut erx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    crate::assistant::engine::subscribe(&etx);
    // Keep the sender alive: the engine drops subscribers whose receiver is gone, not the other way round.
    std::mem::forget(etx);
    std::thread::Builder::new()
        .name("face-events".into())
        .spawn(move || {
            while let Some(v) = erx.blocking_recv() {
                if tx.send(Event::Turn(v)).is_err() {
                    return;
                }
            }
        })
        .expect("face events thread");
    std::thread::Builder::new()
        .name("face".into())
        .spawn(move || run(d, rx))
        .expect("face thread");
}

/// What the Island shows of the current turn.
#[derive(Default, Clone)]
struct Face {
    conv: i64,
    turn: i64,
    state: String,
    text: String,
    heard: String,
    understood: String,
    steps: Vec<String>,
    /// Tools in the order she called them, with whether each has finished.
    tools: Vec<(String, bool)>,
    choices: Vec<String>,
    buttons: Vec<String>,
    tone: String,
    proposal: Option<String>,
    /// Her lines in this turn as heard so far: (line, its words, characters heard).
    said: Vec<(u64, String, usize)>,
    /// When the turn's state became final (done, error) and when her voice was last heard.
    settled: Option<Instant>,
    folded: bool,
    /// The turn is answered on screen only (her voice off, or typed): its words show whole and stay to be read.
    silent: bool,
}

impl Face {
    fn open(&self) -> bool {
        !self.folded
    }

    /// Takes one engine event.
    fn take(&mut self, v: &Value) {
        let conv = v["conversation"].as_i64().unwrap_or(0);
        let turn = v["turn"].as_i64().unwrap_or(0);
        if conv != self.conv || turn != self.turn {
            *self = Face {
                conv,
                turn,
                ..Face::default()
            };
        }
        let s = &v["state"];
        let state = s["state"].as_str().unwrap_or("working").to_string();
        let kind = v["kind"].as_str().unwrap_or("");
        if kind == "heard" {
            self.heard = v["heard"].as_str().unwrap_or("").to_string();
            self.understood = v["understood"].as_str().unwrap_or("").to_string();
        }
        if kind == "step" {
            // A new batch: what ran before it has finished.
            for t in &mut self.tools {
                t.1 = true;
            }
            for t in v["tools"].as_array().into_iter().flatten() {
                if let Some(n) = t.as_str() {
                    self.tools.push((n.to_string(), false));
                }
            }
        }
        if kind == "proposal" {
            self.proposal = v["title"].as_str().map(str::to_string);
        }
        if !matches!(state.as_str(), "working" | "heard" | "listening") {
            for t in &mut self.tools {
                t.1 = true;
            }
        }
        if matches!(state.as_str(), "done" | "error" | "news") {
            self.settled.get_or_insert_with(Instant::now);
        } else {
            self.settled = None;
            self.folded = false;
        }
        self.state = state;
        self.text = s["text"].as_str().unwrap_or("").to_string();
        if self.state == "heard" && !self.understood.is_empty() {
            self.text = self.understood.clone();
        }
        self.steps = strings(&s["steps"]);
        self.choices = strings(&s["choices"]);
        self.buttons = strings(&s["buttons"]);
        self.tone = s["tone"].as_str().unwrap_or("calm").to_string();
        self.silent = s["silent"] == json!(true);
        if v.get("stopped") == Some(&json!(true)) {
            self.folded = true;
        }
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The words and icon a tool chip shows: her tools are named by what they reach.
pub fn tool_chip(name: &str) -> (String, &'static str) {
    let n = name.rsplit("__").next().unwrap_or(name);
    let table: &[(&str, &str, &str)] = &[
        ("todo", "Todos", "list-checks"),
        ("jira", "Jira", "ticket"),
        ("slack", "Slack", "message-square"),
        ("mail", "Mail", "mail"),
        ("day", "Daybook", "calendar"),
        ("meeting", "Meetings", "audio-lines"),
        ("recording", "Recording", "circle-dot"),
        ("timer", "Timer", "timer"),
        ("time", "Time", "clock"),
        ("find_by_name", "Names", "user"),
        ("people", "People", "users"),
        ("search_memory", "Memory", "history"),
        ("search", "Search", "search"),
        ("project", "Projects", "folder"),
        ("commit", "Commits", "git-commit-horizontal"),
        ("proc", "Processes", "cpu"),
        ("pr", "Pull requests", "git-pull-request"),
        ("clip", "Clipboard", "clipboard"),
        ("panel", "Desktop", "monitor"),
        ("ask_person", "Asking you", "circle-help"),
    ];
    for (key, words, icon) in table {
        if n.contains(key) {
            return ((*words).to_string(), icon);
        }
    }
    let words = n.replace('_', " ");
    let mut c = words.chars();
    let words = c
        .next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default();
    (words, "sparkles")
}

/// The cleanup's changes: words heard that became other words ("Jazair" → "Jazer").
pub fn corrections(heard: &str, understood: &str) -> Vec<(String, String)> {
    let a: Vec<&str> = heard.split_whitespace().collect();
    let b: Vec<&str> = understood.split_whitespace().collect();
    if a.len() != b.len() {
        return vec![];
    }
    let bare = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    a.iter()
        .zip(&b)
        .filter(|(x, y)| bare(x) != bare(y))
        .map(|(x, y)| {
            (
                x.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                    .to_string(),
                y.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                    .to_string(),
            )
        })
        .take(3)
        .collect()
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n - 1).collect();
    out.push('…');
    out
}

/// Her words heard so far in this turn, the last ~240 characters (cut at a word, "…" in front).
pub fn spoken_text(said: &[(u64, String, usize)]) -> String {
    let all: Vec<String> = said
        .iter()
        .map(|(_, t, n)| t.chars().take(*n).collect::<String>())
        .filter(|t| !t.trim().is_empty())
        .collect();
    let all = all.join(" ");
    let n = all.chars().count();
    if n <= 240 {
        return all;
    }
    let tail: String = all.chars().skip(n - 240).collect();
    match tail.split_once(' ') {
        Some((_, rest)) => format!("…{rest}"),
        None => tail,
    }
}

/// The streams beside the one shown, what waits and what is watched (A18.9): the Island's stack.
fn stack(f: &Face, att: &Value) -> Value {
    let streams: Vec<Value> = att["streams"]
        .as_array()
        .into_iter()
        .flatten()
        .take(5)
        .map(|s| {
            json!({"conversation": s["conversation"], "subject": s["subject"].as_str().map(|x| cut(x, 40)),
                   "state": s["state"], "thinking": s["thinking"], "shown": s["conversation"] == json!(f.conv)})
        })
        .collect();
    let waiting = att["waiting"].as_array().map_or(0, Vec::len);
    json!({"streams": streams, "waiting": waiting,
           "floor": att["floor"]["title"].as_str().map(|t| cut(t, 120)),
           "tasks": {"active": att["tasks"]["active"].as_u64().unwrap_or(0), "worst": att["tasks"]["worst"]},
           "news": att["news"].as_u64().unwrap_or(0) + att["missed"].as_u64().unwrap_or(0)})
}

/// How long an answer shown but not said takes to read: about 15 characters a second (her own speaking pace, so a
/// reply stays as long as it would have taken her to say it), at least 4 s, at most 30 s.
fn reading_time(text: &str) -> Duration {
    let chars = text.chars().count() as u64;
    Duration::from_millis((chars * 1000 / 15).clamp(4_000, 30_000))
}

/// The Island activity for `f`; `quiet` keeps it to text (Do Not Disturb, a recorded call).
fn activity(f: &Face, quiet: bool, att: &Value, work: &[Value]) -> Value {
    let state = if f.folded && f.state == "done" {
        "done"
    } else {
        f.state.as_str()
    };
    let mut buttons: Vec<Value> = Vec::new();
    for b in &f.buttons {
        let (label, opens) = match b.as_str() {
            "stop" => ("Stop", false),
            "send" => ("Send", false),
            // Her console on this conversation (A24; it opened the launcher's retired Assistant view, 2026-11-30).
            "show" => ("Show", false),
            "cancel" => ("Cancel", false),
            "undo" => ("Undo", false),
            _ => continue,
        };
        let mut x = json!({"id": b, "label": label});
        if b == "cancel" {
            x["danger"] = json!(false);
        }
        if opens {
            x["opens"] = json!({"ext": "katniss", "view_id": "assistant",
                                "params": {"conversation": f.conv}});
        }
        buttons.push(x);
    }
    let tools: Vec<Value> = f
        .tools
        .iter()
        .rev()
        .take(3)
        .rev()
        .map(|(n, done)| {
            let (words, icon) = tool_chip(n);
            json!({"name": words, "icon": icon, "done": done})
        })
        .collect();
    let fixes: Vec<Value> = corrections(&f.heard, &f.understood)
        .into_iter()
        .map(|(a, b)| json!({"heard": a, "meant": b}))
        .collect();
    let title = match state {
        "listening" if f.text.is_empty() => "Listening…".to_string(),
        "confirm" => f.proposal.clone().unwrap_or_else(|| f.text.clone()),
        _ => f.text.clone(),
    };
    let voice = json!({
        "state": state,
        "text": cut(&f.text, 600),
        "heard": cut(&f.heard, 300),
        "fixes": fixes,
        "steps": f.steps.iter().rev().take(6).rev().collect::<Vec<_>>(),
        "tools": tools,
        "choices": f.choices.iter().take(3).map(|c| cut(c, 60)).collect::<Vec<_>>(),
        "buttons": f.buttons.iter().take(3).collect::<Vec<_>>(),
        "tone": f.tone,
        "quiet": quiet,
        "folded": f.folded,
        "conversation": f.conv,
        "proposal": f.proposal.as_deref().map(|p| cut(p, 300)),
        "spoken": spoken_text(&f.said),
        "silent": f.silent,
        "stack": stack(f, att),
        // In flight while it is folded (A24 follow-up): the pill stays and says what runs, until it is done.
        "work": work.iter().take(3).cloned().collect::<Vec<_>>(),
        "working": work.len(),
    });
    let mut a = json!({
        "id": ACTIVITY,
        "icon": match state { "done" => "circle-check", "error" => "triangle-alert", "confirm" => "send",
                              "asking" => "circle-help", "news" => "bell-ring", _ => "audio-lines" },
        "title": cut(if title.is_empty() { "Katniss" } else { &title }, 120),
        "priority": 95,
        "actions": buttons.into_iter().take(3).collect::<Vec<_>>(),
        "voice": voice,
    });
    if !f.steps.is_empty() && matches!(state, "working") {
        a["subtitle"] = json!(cut(
            &f.tools
                .iter()
                .map(|t| tool_chip(&t.0).0)
                .collect::<Vec<_>>()
                .join(" · "),
            200
        ));
    }
    // Work in flight keeps the folded pill on the Island (no time to live) until it is done.
    if state == "done" && f.folded && work.is_empty() {
        a["ttl"] = json!(if f.buttons.iter().any(|b| b == "undo") {
            UNDO_TTL
        } else {
            DONE_TTL
        });
    }
    if state == "error" && f.folded {
        a["ttl"] = json!(4.0);
    }
    if state == "news" && f.folded {
        a["ttl"] = json!(DONE_TTL);
    }
    a
}

/// Do Not Disturb, asked of the shell at most every 10 s (the announcer waits while it is on, A18.5).
pub fn dnd() -> bool {
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    if std::env::var_os("KATNISS_PANEL_SOCKET").is_some()
        && std::env::var_os("KATNISS_FAKE_DND").is_some()
    {
        return std::env::var("KATNISS_FAKE_DND").as_deref() == Ok("1");
    }
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, q)) = *c {
        if at.elapsed() < Duration::from_secs(10) {
            return q;
        }
    }
    let q = std::process::Command::new("omarchy-shell")
        .args(["notifications", "isDnd"])
        .output()
        .ok()
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "on");
    *c = Some((Instant::now(), q));
    q
}

/// Whether the Island should be quiet: Do Not Disturb (asked of the shell at most every 10 s) or a call being recorded.
fn quiet(cache: &mut Option<(Instant, bool)>) -> bool {
    if crate::capture::get().recording() {
        return true;
    }
    if let Some((at, q)) = cache {
        if at.elapsed() < Duration::from_secs(10) {
            return *q;
        }
    }
    let q = std::process::Command::new("omarchy-shell")
        .args(["notifications", "isDnd"])
        .output()
        .ok()
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "on");
    *cache = Some((Instant::now(), q));
    q
}

struct Panel {
    writer: Writer,
    voice: bool,
    /// The panel draws her console (`island-console`, A21).
    console: bool,
}

fn connect(d: &Arc<Daemon>) -> Option<Panel> {
    let mut link =
        Link::connect(&katniss_panel_link::socket_path(), Duration::from_secs(5)).ok()?;
    let voice = link.has_capability("island-voice");
    let console = link.has_capability("island-console");
    link.call("subscribe", json!({"topics": ["island"]})).ok()?;
    let writer = link.writer();
    let (mut reader, _) = link.split();
    let d = d.clone();
    std::thread::Builder::new()
        .name("face-buttons".into())
        .spawn(move || loop {
            match reader.recv() {
                Ok(Msg::Event { name, body }) if name == "island_action" => {
                    if body["activity_id"] == ACTIVITY {
                        press(&d, body["action"].as_str().unwrap_or(""));
                    }
                }
                Ok(_) | Err(katniss_panel_link::Error::Timeout) => {}
                Err(_) => return,
            }
        })
        .ok()?;
    Some(Panel {
        writer,
        voice,
        console,
    })
}

/// The conversation the Island shows (for its buttons).
static SHOWN: Mutex<i64> = Mutex::new(0);

/// An Island button: the same op the keys, the CLI and her voice use (D40).
pub fn press(d: &Arc<Daemon>, action: &str) {
    let conv = *SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = Map::new();
    p.insert("conversation".into(), json!(conv));
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    use crate::assistant::engine;
    match action {
        "stop" => {
            // While the talk key (or her name) holds the mic, Stop drops what was said; afterwards it stops her.
            if crate::ears::holding() {
                crate::ears::cancel(d, 0, &Map::new());
            } else {
                engine::stop(d, &p);
            }
        }
        "send" => {
            p.insert("confirm".into(), json!(true));
            engine::answer(d, 0, &p, &tx);
        }
        "cancel" => {
            p.insert("cancel".into(), json!(true));
            engine::answer(d, 0, &p, &tx);
        }
        "undo" => {
            engine::undo_op(d, 0, &p);
        }
        "show" => {
            let mut q = Map::new();
            if conv != 0 {
                q.insert("stream".into(), json!(conv));
            }
            q.insert("focus".into(), json!(false));
            let _ = engine::console_op(d, "console_open", &q);
            engine::attention_changed();
        }
        // Her console (A21): every click is an op (D40).
        a if a.starts_with("tab:") => {
            if let Ok(n) = a["tab:".len()..].parse::<i64>() {
                let mut q = Map::new();
                q.insert("stream".into(), json!(n));
                let _ = engine::console_op(d, "console_show", &q);
            }
        }
        a if a.starts_with("row:") => {
            if let Ok(n) = a["row:".len()..].parse::<u64>() {
                let mut q = Map::new();
                q.insert("row".into(), json!(n));
                let _ = engine::card_op(d, "card_select", &q);
            }
        }
        a if a.starts_with("say:") || a.starts_with("suggest:") => {
            let text = a.split_once(':').map_or("", |x| x.1).trim();
            if !text.is_empty() {
                let mut q = Map::new();
                q.insert(
                    "text".into(),
                    json!(text.chars().take(2000).collect::<String>()),
                );
                q.insert("source".into(), json!("typed"));
                // Typed in her console: text mode (A23, D58), text only unless the typing line's switch says to speak.
                q.insert("mode".into(), json!("text"));
                q.insert("speak".into(), json!(engine::typed_voice()));
                let attached = engine::take_attachments();
                if !attached.is_empty() {
                    q.insert("attachments".into(), json!(attached));
                }
                engine::turn(d, 0, &q, &tx);
            }
        }
        a if a.starts_with("focus:") => {
            let mut q = Map::new();
            q.insert("focus".into(), json!(a.ends_with('1')));
            let _ = engine::console_op(d, "console_state", &q);
            crate::assistant::engine::attention_changed();
        }
        // A coding thread's card (A24): open it in T3, or stop it (the person's own click).
        a if a.starts_with("t3open:") || a.starts_with("t3stop:") => {
            let (what, thread) = a.split_once(':').unwrap_or(("", ""));
            if !thread.is_empty() {
                let mut q = Map::new();
                q.insert("thread".into(), json!(thread));
                let d2 = d.clone();
                let stop = what == "t3stop";
                std::thread::spawn(move || {
                    let r = if stop {
                        crate::t3_ops::stop(&d2, &q)
                    } else {
                        crate::t3_ops::open(&d2, &q)
                    };
                    if let Err((_, e)) = r {
                        eprintln!("katnissd: thread card: {e}");
                    }
                });
            }
        }
        // Attachments for the next typed request (A24, D59): the file chooser, the clipboard (an image, copied files).
        "attach:files" | "attach:clipboard" => {
            let d2 = d.clone();
            let files = action == "attach:files";
            std::thread::spawn(move || {
                let found = if files {
                    crate::attach::pick_files()
                } else {
                    crate::attach::from_clipboard(&d2)
                };
                match found {
                    Ok(v) if !v.is_empty() => {
                        engine::attach(v);
                        engine::attention_changed();
                    }
                    Ok(_) => {}
                    Err(e) => eprintln!("katnissd: attach: {e}"),
                }
            });
        }
        a if a.starts_with("detach:") => {
            engine::detach(a["detach:".len()..].parse::<usize>().ok());
            engine::attention_changed();
        }
        // A receipt's Undo (A24): the newest undoable change of that conversation.
        a if a.starts_with("undo:") => {
            if let Ok(n) = a["undo:".len()..].parse::<i64>() {
                let mut q = Map::new();
                q.insert("conversation".into(), json!(n));
                engine::undo_op(d, 0, &q);
            }
        }
        // The typing line's switch: typed requests answered as text only, or aloud too (A24).
        a if a.starts_with("typedvoice:") => {
            let mut q = Map::new();
            q.insert("typed_voice".into(), json!(a.ends_with('1')));
            let _ = engine::console_op(d, "console_state", &q);
            crate::assistant::engine::attention_changed();
        }
        // Text size and contrast from the console's own controls (A24): `console_size {text | contrast}`.
        a if a.starts_with("text:") || a.starts_with("contrast:") => {
            let (k, v) = a.split_once(':').unwrap_or(("", ""));
            let mut q = Map::new();
            if k == "text" {
                q.insert("text".into(), json!(v.parse::<i64>().unwrap_or(0)));
            } else {
                q.insert("contrast".into(), json!(v));
            }
            let _ = engine::console_op(d, "console_size", &q);
            crate::assistant::engine::attention_changed();
        }
        // Minimized or not (A28.3): `console_open {mini}`, the console's own button.
        a if a.starts_with("mini:") => {
            let mut q = Map::new();
            q.insert("mini".into(), json!(a.ends_with('1')));
            let _ = engine::console_op(d, "console_open", &q);
        }
        // Minimized, the pointer on her pill (peek:1) or gone from the console (peek:0): the panel's report.
        a if a.starts_with("peek:") => {
            let mut q = Map::new();
            q.insert("peek".into(), json!(a.ends_with('1')));
            let _ = engine::console_op(d, "console_state", &q);
        }
        // Docked to the side or back under the bar (A24): `console_open {dock}`.
        a if a.starts_with("dock:") => {
            let mut q = Map::new();
            q.insert("dock".into(), json!(&a["dock:".len()..]));
            q.insert("focus".into(), json!(false));
            let _ = engine::console_op(d, "console_open", &q);
            crate::assistant::engine::attention_changed();
        }
        // The person's own tabs (A23): a new one, or one closed.
        "newtab" => {
            let _ = engine::console_op(d, "console_new_tab", &Map::new());
        }
        a if a.starts_with("closetab:") => {
            if let Ok(n) = a["closetab:".len()..].parse::<i64>() {
                let mut q = Map::new();
                q.insert("stream".into(), json!(n));
                let _ = engine::console_op(d, "console_close_tab", &q);
            }
        }
        "close" => {
            let _ = engine::console_op(d, "console_close", &Map::new());
            crate::assistant::engine::attention_changed();
        }
        "overview" => {
            let mut q = Map::new();
            q.insert("overview".into(), json!(true));
            let _ = engine::console_op(d, "console_show", &q);
        }
        // A click on her folded pill: the console back where it was.
        "open" | "reopen" => {
            let mut q = Map::new();
            q.insert("focus".into(), json!(false));
            let _ = engine::console_op(d, "console_open", &q);
        }
        a if a.starts_with("choice:") => {
            if let Ok(n) = a["choice:".len()..].parse::<u64>() {
                p.insert("choice".into(), json!(n));
                engine::answer(d, 0, &p, &tx);
            }
        }
        _ => {}
    }
}

fn run(d: Arc<Daemon>, rx: Receiver<Event>) {
    let mut panel: Option<Panel> = None;
    let mut retry = Instant::now();
    let mut face: Option<Face> = None;
    let mut posted: Option<Value> = None;
    let mut dnd: Option<(Instant, bool)> = None;
    let mut by_conv: HashMap<i64, Face> = HashMap::new();
    // What waits and what is watched (the engine's `attention` events, A18.9).
    let mut att = json!({});
    let mut news_n = 0i64;
    // The console as last seen, to notice it being used.
    let mut last_console = String::new();
    // Connected once at start (not only when there is something to show): a face or console left on the Island by an
    // earlier process of the daemon has nobody behind it, so its close button and tabs do nothing (2026-11-29: after a
    // restart the person couldn't close the console or switch tabs). With nothing to show, it is taken down.
    let mut checked = false;
    loop {
        let ev = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(e) => Some(e),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if panel.is_none()
            && retry <= Instant::now()
            && (face.is_some() || ev.is_some() || !checked)
        {
            panel = connect(&d);
            if panel.is_none() {
                retry = Instant::now() + Duration::from_secs(3);
            } else {
                posted = None;
                if face.is_none() {
                    if let Some(p) = panel.as_ref() {
                        let _ = p
                            .writer
                            .send("island_dismiss", json!({"activity_id": ACTIVITY}));
                    }
                }
                checked = true;
            }
        }
        match ev {
            Some(Event::Turn(v)) if v["kind"] == "attention" => {
                att = v["attention"].clone();
                if face.is_none() {
                    continue;
                }
            }
            Some(Event::Turn(v)) if v["kind"] == "news" => {
                // An announcement: her face shows it while she says it, then folds (A18.5).
                news_n += 1;
                let mut f = Face {
                    conv: 0,
                    turn: -news_n,
                    ..Face::default()
                };
                let mut ev = v.clone();
                ev["turn"] = json!(-news_n);
                f.take(&ev);
                face = Some(f);
            }
            Some(Event::Turn(v)) => {
                let conv = v["conversation"].as_i64().unwrap_or(0);
                let f = by_conv.entry(conv).or_default();
                f.take(&v);
                *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = conv;
                face = Some(f.clone());
                by_conv.retain(|c, _| *c == conv);
            }
            Some(Event::Level { source, level, t }) => {
                let open = face.as_ref().is_some_and(Face::open);
                if let (true, Some(p)) = (open, panel.as_ref()) {
                    if p.voice {
                        let mut f = json!({"source": source, "level": level});
                        if let Some(t) = t {
                            f["t"] = json!(t);
                        }
                        if p.writer.send("voice_level", f).is_err() {
                            panel = None;
                        }
                    }
                }
                continue;
            }
            Some(Event::Spoken { line, text, chars }) => {
                if let Some(f) = face.as_mut() {
                    match f.said.iter_mut().find(|x| x.0 == line) {
                        Some(x) => x.2 = chars,
                        None => f.said.push((line, text, chars)),
                    }
                    if let Some(b) = by_conv.get_mut(&f.conv) {
                        b.said = f.said.clone();
                    }
                }
            }
            Some(Event::Dismiss) => {
                if let Some(p) = panel.as_ref() {
                    if p.writer
                        .send("island_dismiss", json!({"activity_id": ACTIVITY}))
                        .is_err()
                    {
                        panel = None;
                    }
                }
                if let Some(f) = face.take() {
                    by_conv.remove(&f.conv);
                }
                posted = None;
                continue;
            }
            None => {}
        }
        // Her console (A21), once per pass: what it shows decides whether the Island stays open.
        let cb = panel
            .as_ref()
            .filter(|p| p.console)
            .map(|_| crate::assistant::engine::console_block());
        let shape = cb
            .as_ref()
            .and_then(|c| c["shape"].as_str().map(str::to_string))
            .unwrap_or_default();
        let card = matches!(shape.as_str(), "card" | "console" | "overview");
        // Docked to the side, it stays until folded on purpose (A24: it can stay open all day).
        let docked = cb.as_ref().is_some_and(|c| c["dock"] == "side") && card;
        // Minimized (A28.3): the console shows only while pointed at, typed in or docked; everything else is her pill.
        let mini = cb.as_ref().is_some_and(|c| c["mini"] == json!(true));
        let card = card
            && (!mini
                || docked
                || cb
                    .as_ref()
                    .is_some_and(|c| c["peek"] == json!(true) || c["focus"] == json!(true)));
        // A tab shown or a card changed after her face folded: the console comes back (it needs no turn to show).
        // Work in flight with nothing on the Island: her folded pill comes to say so (A24 follow-up: "no indicator
        // which shows the working threads once I close the console").
        let work = crate::assistant::engine::work_in_flight();
        if face.is_none() && (!work.is_empty() || mini) && !card {
            face = Some(Face {
                conv: 0,
                turn: -1,
                state: "done".into(),
                tone: "calm".into(),
                settled: Some(Instant::now()),
                folded: true,
                ..Face::default()
            });
        }
        // Opened again (a click on her folded pill, "show me"): a face kept folded for work in flight steps aside for
        // the console (2026-11-30: a click on the pill opened the console unseen, as only an unfolded face shows it).
        if card && face.as_ref().is_some_and(|f| f.folded) {
            face = None;
            posted = None;
        }
        if face.is_none() && card {
            face = Some(Face {
                conv: cb.as_ref().and_then(|c| c["visible"].as_i64()).unwrap_or(0),
                turn: -1,
                state: "done".into(),
                tone: "calm".into(),
                settled: Some(Instant::now()),
                ..Face::default()
            });
        }
        // Using the console (a tab, a filter, a scroll) keeps it open: its 45 s count from the last change.
        let console_now = cb.as_ref().map(|c| c.to_string()).unwrap_or_default();
        if console_now != last_console {
            last_console = console_now;
            if let Some(f) = face.as_mut() {
                if f.settled.is_some() {
                    f.settled = Some(Instant::now());
                }
            }
        }
        // Done or can't: fold once her voice has ended; a card after 45 s unused, unless pinned or typing.
        if let Some(f) = face.as_mut() {
            let pinned = docked
                || cb
                    .as_ref()
                    .is_some_and(|c| c["pinned"] == json!(true) || c["focus"] == json!(true));
            let wait = if card {
                CARD_FOLD
            } else if f.silent {
                // Nothing is said, so nothing else holds it open: long enough to read (her voice off, A25).
                FOLD_AFTER + reading_time(&f.text)
            } else {
                FOLD_AFTER
            };
            let hidden = shape == "hidden";
            if (hidden && !f.folded)
                || (!pinned
                    && !f.folded
                    && f.settled.is_some_and(|t| t.elapsed() >= wait)
                    && !crate::levels::speaking()
                    && !crate::voice_ops::playing()
                    && !crate::assistant::engine::voice_busy())
            {
                f.folded = true;
                if card {
                    // Folded, not forgotten: it reopens where it was ("bring it back", a click on the pill).
                    crate::assistant::engine::console_hide();
                }
                if let Some(b) = by_conv.get_mut(&f.conv) {
                    b.folded = true;
                }
            }
        }
        // Minimized and no longer pointed at: the console's own face folds to the pill at once.
        if mini && !card {
            if let Some(f) = face.as_mut().filter(|f| f.turn == -1 && !f.folded) {
                f.folded = true;
            }
        }
        let Some(f) = face.as_ref() else { continue };
        let mut a = activity(f, quiet(&mut dnd), &att, &work);
        if mini {
            a["voice"]["mini"] = json!(true);
            // Her pill stays while minimized: it is where the console opens from.
            if let Some(o) = a.as_object_mut() {
                o.remove("ttl");
            }
        }
        if card && (!f.folded || docked) {
            if let Some(c) = &cb {
                a["console"] = c.clone();
            }
        }
        if posted.as_ref() == Some(&a) {
            continue;
        }
        if let Some(p) = panel.as_ref() {
            let mut send = a.clone();
            if !p.voice {
                send.as_object_mut().map(|o| o.remove("voice"));
            }
            if posted
                .as_ref()
                .map(|x| (&x["voice"]["state"], &x["voice"]["folded"]))
                != Some((&a["voice"]["state"], &a["voice"]["folded"]))
            {
                crate::trace::ev(
                    "face",
                    "island",
                    json!({"state": a["voice"]["state"], "folded": a["voice"]["folded"],
                           "quiet": a["voice"]["quiet"], "panel_draws_face": p.voice}),
                );
            }
            if p.writer
                .send("island_post", json!({"activity": send}))
                .is_err()
            {
                panel = None;
                continue;
            }
            posted = Some(a);
        }
        if f.folded && work.is_empty() && !mini {
            // The panel drops it after its TTL; nothing more to send for this turn. (With work in flight it stays, and
            // is posted again only when what runs changes.)
            face = None;
            posted = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str, state: Value, extra: Value) -> Value {
        let mut v = json!({"event": "assistant", "conversation": 4, "turn": 2, "kind": kind, "state": state});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    #[test]
    fn a_turn_becomes_one_activity_that_changes_shape() {
        let mut f = Face::default();
        f.take(&ev(
            "listening",
            json!({"state": "listening", "text": "Listening…", "buttons": ["stop"]}),
            json!({}),
        ));
        let a = activity(&f, false, &json!({}), &[]);
        assert_eq!(a["id"], ACTIVITY);
        assert_eq!(a["voice"]["state"], "listening");
        assert_eq!(a["actions"][0]["id"], "stop");

        f.take(&ev(
            "heard",
            json!({"state": "heard", "text": "", "buttons": ["stop"]}),
            json!({"heard": "send Jazair a message", "understood": "send Jazer a message"}),
        ));
        let a = activity(&f, false, &json!({}), &[]);
        assert_eq!(
            a["voice"]["fixes"][0],
            json!({"heard": "Jazair", "meant": "Jazer"})
        );
        assert_eq!(a["title"], "send Jazer a message");

        f.take(&ev(
            "step",
            json!({"state": "working", "text": "Reading today's Daybook.", "steps": ["Reading today's Daybook."], "buttons": ["stop"]}),
            json!({"tools": ["mcp__katniss__get_day", "mcp__katniss__find_by_name"]}),
        ));
        f.take(&ev(
            "step",
            json!({"state": "working", "text": "Writing it.", "steps": ["Reading today's Daybook.", "Writing it."], "buttons": ["stop"]}),
            json!({"tools": ["mcp__katniss__slack_dm"]}),
        ));
        let a = activity(&f, false, &json!({}), &[]);
        let tools = a["voice"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 3);
        assert_eq!(
            tools[0],
            json!({"name": "Daybook", "icon": "calendar", "done": true})
        );
        assert_eq!(
            tools[2],
            json!({"name": "Slack", "icon": "message-square", "done": false})
        );

        f.take(&ev(
            "proposal",
            json!({"state": "confirm", "text": "Here's the note.", "buttons": ["send", "show", "cancel"], "tone": "accent"}),
            json!({"title": "Send to Jazer Ross on Slack"}),
        ));
        let a = activity(&f, true, &json!({}), &[]);
        assert_eq!(a["title"], "Send to Jazer Ross on Slack");
        assert_eq!(a["voice"]["quiet"], true);
        // Show opens her console on the conversation (an op), not a launcher view.
        assert_eq!(a["actions"][1]["id"], "show");
        assert!(a["actions"][1].get("opens").is_none(), "{a}");
        assert!(a["voice"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["done"] == true));

        f.take(&ev(
            "done",
            json!({"state": "done", "text": "Sent.", "buttons": ["undo"], "tone": "success"}),
            json!({}),
        ));
        assert!(f.settled.is_some());
        assert!(
            activity(&f, false, &json!({}), &[]).get("ttl").is_none(),
            "no TTL until it folds"
        );
        f.folded = true;
        assert_eq!(activity(&f, false, &json!({}), &[])["ttl"], UNDO_TTL);
        // Work in flight: the folded pill stays (no TTL) and says what runs.
        let work = [
            json!({"kind": "thread", "title": "Analytics ETL health check", "state": "running", "minutes": 3}),
        ];
        let a = activity(&f, false, &json!({}), &work);
        assert!(a.get("ttl").is_none(), "{a}");
        assert_eq!(a["voice"]["working"], 1);
        assert_eq!(a["voice"]["work"][0]["title"], "Analytics ETL health check");
    }

    #[test]
    fn an_answer_she_does_not_say_shows_whole_and_stays_to_be_read() {
        // Her voice off (A25): a spoken request answered on screen only.
        let mut f = Face::default();
        let text = "You have two meetings left today, and Robin is waiting on your review of the pricing page.";
        f.take(&ev(
            "done",
            json!({"state": "done", "text": text, "buttons": [], "tone": "success", "silent": true}),
            json!({}),
        ));
        assert!(f.silent);
        let a = activity(&f, false, &json!({}), &[]);
        assert_eq!(
            a["voice"]["silent"], true,
            "the Island shows it whole at once"
        );
        // ~90 characters: six seconds to read, where a spoken answer folds 1.2 s after her voice ends.
        let read = reading_time(&f.text);
        assert!(
            read >= Duration::from_secs(5) && read <= Duration::from_secs(7),
            "{read:?}"
        );
        assert_eq!(reading_time("Done."), Duration::from_secs(4));
        assert_eq!(reading_time(&"x".repeat(2000)), Duration::from_secs(30));
        // A spoken turn isn't silent.
        let mut g = Face::default();
        g.take(&ev(
            "done",
            json!({"state": "done", "text": text, "buttons": [], "tone": "success", "silent": false}),
            json!({}),
        ));
        assert!(!g.silent);
        assert_eq!(
            activity(&g, false, &json!({}), &[])["voice"]["silent"],
            false
        );
    }

    #[test]
    fn a_new_turn_starts_a_new_face() {
        let mut f = Face::default();
        f.take(&ev(
            "step",
            json!({"state": "working", "text": "x"}),
            json!({"tools": ["todo_list"]}),
        ));
        let mut v = ev(
            "listening",
            json!({"state": "listening", "text": ""}),
            json!({}),
        );
        v["turn"] = json!(3);
        f.take(&v);
        assert!(f.tools.is_empty());
        assert_eq!(f.turn, 3);
    }

    #[test]
    fn her_words_stream_as_they_are_heard() {
        let said = vec![
            (1, "Reading Jazer's messages.".to_string(), 25),
            (2, "Nothing from Jazer today.".to_string(), 12),
        ];
        assert_eq!(spoken_text(&said), "Reading Jazer's messages. Nothing from");
        let long = vec![(3, "word ".repeat(80), 400)];
        let t = spoken_text(&long);
        assert!(t.starts_with('…') && t.chars().count() <= 241, "{t}");
    }

    #[test]
    fn tools_are_named_by_what_they_reach() {
        assert_eq!(tool_chip("mcp__katniss__list_jira_issues").0, "Jira");
        assert_eq!(tool_chip("mcp__katniss__slack_dm").1, "message-square");
        assert_eq!(tool_chip("brand_new_thing").0, "Brand new thing");
        assert_eq!(
            corrections("ask Sawyer now", "ask Sasha now"),
            vec![("Sawyer".into(), "Sasha".into())]
        );
        assert!(corrections("same words", "same words").is_empty());
    }
}
