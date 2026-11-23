//! `almanac trowel-ext` (PLAN A5): Almanac as a Trowel extension. It connects to `troweld.sock` as an
//! extension, registers what Almanac adds (the `?` Ask source, "From your work" rows, the Memory and
//! Inbox views, two commands), and answers Trowel's events with data from `almanacd`. Everything it
//! registered disappears from Trowel the moment this process exits; Trowel restarts it when it is a
//! managed extension. Trowel itself knows nothing about Almanac.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use almanac_core::paths::Paths;
use almanac_trowel::{Link, Msg, Reader, Writer};
use serde_json::{json, Value};

use crate::client::Client;

pub const EXT_ID: &str = "almanac";

// ---------------------------------------------------------------- pure parts

pub fn registration() -> Value {
    json!({
        "ext": EXT_ID, "name": "Almanac", "version": env!("CARGO_PKG_VERSION"), "icon": "timer",
        "commands": [
            {"id": "memory", "name": "Memory", "subtitle": "Everything you worked on, by day",
             "keywords": ["history", "log", "timeline", "sessions", "features", "almanac"],
             "opens_view": "memory", "icon": "files"},
            {"id": "inbox", "name": "Almanac Inbox", "subtitle": "Questions and warnings from Almanac",
             "keywords": ["approvals", "review", "almanac"], "opens_view": "inbox", "icon": "pin"},
            {"id": "close-day", "name": "Close the day", "subtitle": "Write today's Daybook now",
             "keywords": ["daybook", "standup", "almanac"], "action": "close-day", "icon": "text"},
            {"id": "copy-standup", "name": "Copy standup", "subtitle": "The latest standup to the clipboard",
             "keywords": ["standup", "status", "almanac"], "action": "copy-standup", "icon": "clipboard"}
        ],
        "sources": [
            {"id": "ask", "name": "Ask", "prefix": "?", "placeholder": "Ask your work history…",
             "deadline_ms": 500, "max_rows": 1},
            {"id": "memory", "name": "From your work", "global": true, "deadline_ms": 120, "max_rows": 3}
        ],
        "views": [
            {"id": "memory", "title": "Memory", "placeholder": "Filter by title or project",
             "layout": "list-preview",
             "chips": [{"id": "all", "label": "All"}, {"id": "feature", "label": "Features"},
                       {"id": "session", "label": "Sessions"}, {"id": "pr", "label": "PRs"}],
             "empty": {"title": "Nothing yet", "subtitle": "Work appears here as Almanac learns about it"}},
            {"id": "inbox", "title": "Almanac Inbox", "placeholder": "Filter", "layout": "list-preview",
             "chips": [{"id": "open", "label": "Open"}, {"id": "done", "label": "Resolved"}],
             "empty": {"title": "Nothing needs you", "subtitle": "Almanac asks here when it isn't sure"}}
        ]
    })
}

/// `Today`, `Yesterday` or `Mon 17 Nov` for a `YYYY-MM-DD` day, given today's day.
pub fn day_label(day: &str, today: &str) -> String {
    use chrono::{Duration as D, NaiveDate};
    let (Ok(d), Ok(t)) = (
        NaiveDate::parse_from_str(day, "%Y-%m-%d"),
        NaiveDate::parse_from_str(today, "%Y-%m-%d"),
    ) else {
        return day.to_string();
    };
    if d == t {
        "Today".into()
    } else if d == t - D::days(1) {
        "Yesterday".into()
    } else {
        d.format("%a %-d %b").to_string()
    }
}

/// `obsidian://open?vault=<name>&file=<note without .md>`, percent-encoded.
pub fn obsidian_url(vault_path: &str, note_rel: &str) -> String {
    let vault = std::path::Path::new(vault_path.trim_end_matches('/'))
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let file = note_rel.strip_suffix(".md").unwrap_or(note_rel);
    format!("obsidian://open?vault={}&file={}", enc(&vault), enc(file))
}

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                o.push(b as char)
            }
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

fn icon_for(kind: &str) -> &'static str {
    match kind {
        "feature" => "folder",
        "session" => "terminal",
        "pr" => "code",
        "commit" => "code",
        "meeting" => "audio",
        _ => "doc",
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "feature" => "Feature",
        "session" => "Session",
        "pr" => "PR",
        "commit" => "Commit",
        "meeting" => "Meeting",
        _ => "Item",
    }
}

/// A row for one entity of the Memory view or a "From your work" search hit.
pub fn entity_row(prefix: &str, it: &Value, today: Option<&str>) -> Value {
    let kind = it["kind"].as_str().unwrap_or("");
    let id = it["id"].as_str().unwrap_or("");
    let mut sub = vec![kind_label(kind).to_string()];
    if let Some(p) = it["project"].as_str() {
        sub.push(p.to_string());
    }
    if let Some(s) = it["status"].as_str().filter(|_| kind != "session") {
        sub.push(s.to_string());
    }
    let day = it["day"].as_str().unwrap_or("");
    if today.is_none() {
        sub.push(day.to_string());
    }
    let mut actions = Vec::new();
    if it["note"].as_str().is_some() {
        actions.push(json!({"id": "open", "label": "Open in Obsidian", "keys": "enter"}));
    }
    if kind == "pr" {
        actions.push(json!({"id": "open-pr", "label": "Open the pull request",
                            "keys": if actions.is_empty() { "enter" } else { "ctrl+enter" }}));
    }
    if it["note"].as_str().is_some() {
        actions.push(json!({"id": "copy-link", "label": "Copy Obsidian link"}));
    }
    let mut row = json!({
        "id": format!("{prefix}|{kind}|{id}"),
        "title": it["title"].as_str().unwrap_or("(untitled)"),
        "subtitle": sub.join(" · "),
        "icon": icon_for(kind),
        "actions": actions,
    });
    if let Some(t) = today {
        row["group"] = json!(day_label(day, t));
    }
    row
}

/// `(kind, id)` of an entity row id made by `entity_row`.
pub fn parse_entity_row(row_id: &str) -> Option<(&str, &str)> {
    let mut p = row_id.splitn(3, '|');
    p.next()?;
    Some((p.next()?, p.next()?))
}

fn action_label(a: &str) -> &str {
    match a {
        "yes" => "Yes, file it there",
        "new_feature" => "Make it a new feature",
        "skip" => "Skip",
        "keep" => "Keep my edits",
        "regenerate" => "Regenerate it",
        "retry" => "Retry",
        "dismiss" => "Dismiss",
        other => other,
    }
}

pub fn inbox_row(it: &Value) -> Value {
    let open = it["state"] == "open";
    let actions: Vec<Value> = if open {
        it["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .enumerate()
            .map(|(i, a)| {
                let mut v = json!({"id": a, "label": action_label(a)});
                if i == 0 {
                    v["keys"] = json!("enter");
                }
                v
            })
            .collect()
    } else {
        Vec::new()
    };
    json!({
        "id": format!("i|{}", it["id"]),
        "title": it["title"].as_str().unwrap_or("(no title)"),
        "subtitle": match it["kind"].as_str().unwrap_or("") {
            "feature_guess" => "Which feature is this work part of?",
            "vault_edit" => "You edited a generated note",
            "vault_conflict" => "Sync conflict in the vault",
            "job_dead" => "A background job keeps failing",
            "collector_format" => "A source's format changed",
            _ => "Almanac",
        },
        "icon": if open { "pin" } else { "doc" },
        "accessory": if open { Value::Null } else { json!({"text": it["state"], "tone": "muted"}) },
        "actions": actions,
    })
}

/// The `Sources` footer of an answer.
pub fn sources_footer(citations: &[Value], mode: &str) -> String {
    let mut s = String::new();
    if !citations.is_empty() {
        s.push_str("\n\nSources\n");
        for c in citations {
            s.push_str(&format!(
                "[{}] {} · {} · {}\n",
                c["n"],
                c["title"].as_str().unwrap_or(""),
                c["project"].as_str().unwrap_or("no project"),
                c["day"].as_str().unwrap_or("")
            ));
        }
    }
    if mode == "keyword" {
        s.push_str("\n(keyword search only: Trowel's embedder wasn't available)\n");
    }
    s
}

// ---------------------------------------------------------------- the process

struct ViewState {
    view: String,
    text: String,
    chip: String,
    gen: u64,
}

#[derive(Default, Clone)]
struct AskState {
    stream: String,
    running: bool,
    answer: Option<String>,
    citations: Vec<Value>,
}

pub struct Ext {
    trowel: Writer,
    socket: PathBuf,
    daemon: Mutex<Option<Client>>,
    views: Mutex<HashMap<u64, ViewState>>,
    asks: Mutex<HashMap<String, AskState>>,
    /// The last answered questions, for Shift+↵ follow-ups.
    chain: Mutex<Vec<(String, String)>>,
    vault: Mutex<String>,
    gen: std::sync::atomic::AtomicU64,
}

fn short(s: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:x}", h.finish())
}

impl Ext {
    fn dcall(&self, op: &str, params: Value) -> anyhow::Result<Value> {
        let mut g = self.daemon.lock().unwrap_or_else(|e| e.into_inner());
        for attempt in 0..2 {
            if g.is_none() {
                *g = Some(Client::connect(&self.socket)?);
            }
            match g.as_mut().expect("connected").call(op, params.clone()) {
                Ok(v) => return Ok(v),
                Err(e) => {
                    // A closed connection is retried once on a fresh one; a refusal is the answer.
                    let msg = e.to_string();
                    if attempt == 0 && (msg.contains("closed") || msg.contains("Broken pipe")) {
                        *g = None;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        unreachable!("two attempts")
    }

    fn toast(&self, text: &str) {
        let _ = self
            .trowel
            .send("ext_toast", json!({"text": text, "ttl_ms": 4000}));
    }

    fn rows(&self, request_id: u64, rows: Vec<Value>) {
        let _ = self.trowel.send(
            "ext_rows",
            json!({"request_id": request_id, "rows": rows, "done": true}),
        );
    }

    fn view_rows(&self, session: u64, rows: Vec<Value>, status: &str) {
        let _ = self.trowel.send(
            "ext_view_rows",
            json!({"view_session": session, "rows": rows, "status": status}),
        );
    }

    fn vault_path(&self) -> String {
        self.vault.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn on_query(self: &Arc<Self>, body: &Value) {
        let request_id = body["request_id"].as_u64().unwrap_or(0);
        let text = body["text"].as_str().unwrap_or("").trim();
        match body["source_id"].as_str() {
            Some("ask") => {
                let q = text.trim_start_matches('?').trim();
                let rows = if q.is_empty() {
                    vec![]
                } else {
                    vec![json!({
                        "id": format!("ask|{q}"), "title": q, "icon": "text",
                        "subtitle": "↵ to ask · uses your Claude subscription",
                        "actions": [
                            {"id": "enter", "label": "Ask (then open the first source)", "keys": "enter"},
                            {"id": "follow-up", "label": "Ask as a follow-up", "keys": "shift+enter"},
                            {"id": "copy", "label": "Copy the answer"},
                            {"id": "source-1", "label": "Open source 1"},
                            {"id": "source-2", "label": "Open source 2"},
                            {"id": "source-3", "label": "Open source 3"}
                        ]
                    })]
                };
                self.rows(request_id, rows);
            }
            Some("memory") => {
                let rows = match self.dcall(
                    "search",
                    json!({"query": text, "limit": 3, "semantic": false}),
                ) {
                    Ok(v) => v["hits"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|h| entity_row("s", h, None))
                        .collect(),
                    Err(_) => Vec::new(),
                };
                self.rows(request_id, rows);
            }
            _ => self.rows(request_id, Vec::new()),
        }
    }

    fn push_view(&self, session: u64, gen: u64) {
        let (view, text, chip) = {
            let g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            match g.get(&session) {
                Some(v) if v.gen == gen => (v.view.clone(), v.text.clone(), v.chip.clone()),
                _ => return,
            }
        };
        let result = match view.as_str() {
            "memory" => self.dcall(
                "memory_list",
                json!({"kind": if chip.is_empty() { "all" } else { &chip }, "text": text, "limit": 200}),
            )
            .map(|v| {
                let today = v["today"].as_str().unwrap_or("").to_string();
                let rows: Vec<Value> = v["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|it| entity_row("m", it, Some(&today)))
                    .collect();
                let n = rows.len();
                (rows, format!("{n} items"))
            }),
            "inbox" => self
                .dcall("inbox_list", json!({"state": if chip == "done" { "done" } else { "open" }}))
                .map(|v| {
                    let needle = text.to_lowercase();
                    let rows: Vec<Value> = v["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|it| {
                            needle.is_empty()
                                || it["title"].as_str().unwrap_or("").to_lowercase().contains(&needle)
                        })
                        .map(inbox_row)
                        .collect();
                    let n = rows.len();
                    (rows, format!("{n} items"))
                }),
            _ => return,
        };
        // A newer keystroke replaced this one while the daemon answered.
        let still = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .is_some_and(|v| v.gen == gen);
        if !still {
            return;
        }
        match result {
            Ok((rows, status)) => self.view_rows(session, rows, &status),
            Err(e) => self.view_rows(
                session,
                Vec::new(),
                &format!("Almanac isn't answering: {e}"),
            ),
        }
    }

    fn on_view(self: &Arc<Self>, name: &str, body: &Value) {
        let Some(session) = body["view_session"].as_u64() else {
            return;
        };
        let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        {
            let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
            match name {
                "ext_view_open" => {
                    let view = body["view_id"].as_str().unwrap_or("").to_string();
                    let chip = if view == "inbox" { "open" } else { "all" };
                    g.insert(
                        session,
                        ViewState {
                            view,
                            text: String::new(),
                            chip: chip.into(),
                            gen,
                        },
                    );
                }
                "ext_view_query" => {
                    if let Some(v) = g.get_mut(&session) {
                        v.text = body["text"].as_str().unwrap_or("").to_string();
                        if let Some(c) = body["filter"].as_str().filter(|c| !c.is_empty()) {
                            v.chip = c.to_string();
                        }
                        v.gen = gen;
                    }
                }
                _ => {
                    g.remove(&session);
                    return;
                }
            }
        }
        let me = self.clone();
        std::thread::spawn(move || me.push_view(session, gen));
    }

    fn on_preview(self: &Arc<Self>, body: &Value) {
        let request_id = body["request_id"].as_u64().unwrap_or(0);
        let row_id = body["row_id"].as_str().unwrap_or("").to_string();
        let preview = if let Some(q) = row_id.strip_prefix("ask|") {
            let mut asks = self.asks.lock().unwrap_or_else(|e| e.into_inner());
            let st = asks.entry(q.to_string()).or_insert_with(|| AskState {
                stream: format!("ask-{}", short(q)),
                ..AskState::default()
            });
            json!({"type": "text", "stream_id": st.stream,
                   "initial": st.answer.clone().unwrap_or_else(|| "Press ↵ to ask. The question and the documents it finds go to Claude.".into())})
        } else if let Some(id) = row_id.strip_prefix("i|") {
            self.inbox_preview(id)
        } else if let Some((kind, id)) = parse_entity_row(&row_id) {
            match self.dcall("entity_get", json!({"kind": kind, "entity": id})) {
                Ok(v) => {
                    let md: String = v["markdown"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(60_000)
                        .collect();
                    json!({"type": "markdown", "markdown": md})
                }
                Err(e) => json!({"type": "markdown", "markdown": format!("Can't read this: {e}")}),
            }
        } else {
            return;
        };
        let _ = self.trowel.send(
            "ext_preview",
            json!({"request_id": request_id, "preview": preview}),
        );
    }

    fn inbox_preview(&self, id: &str) -> Value {
        let items = self.dcall("inbox_list", json!({"state": "open"}));
        let items = match items {
            Ok(v) => v,
            Err(e) => {
                return json!({"type": "markdown", "markdown": format!("Almanac isn't answering: {e}")})
            }
        };
        let mut all: Vec<Value> = items["items"].as_array().cloned().unwrap_or_default();
        if let Ok(v) = self.dcall("inbox_list", json!({"state": "done"})) {
            all.extend(v["items"].as_array().cloned().unwrap_or_default());
        }
        let Some(it) = all
            .iter()
            .find(|i| i["id"] == id.parse::<i64>().unwrap_or(-1))
        else {
            return json!({"type": "markdown", "markdown": "This item is gone."});
        };
        let mut md = format!("## {}\n\n", it["title"].as_str().unwrap_or(""));
        let body = it["body"].as_str().unwrap_or("");
        if it["kind"] == "feature_guess" {
            let sid = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|b| b["session"].as_str().map(str::to_string))
                .unwrap_or_else(|| body.to_string());
            md.push_str("The session in question:\n\n");
            match self.dcall("entity_get", json!({"kind": "session", "entity": sid})) {
                Ok(v) => md.push_str(
                    &v["markdown"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(6000)
                        .collect::<String>(),
                ),
                Err(_) => md.push_str("(it can't be read any more)"),
            }
        } else if it["kind"] == "vault_edit" {
            md.push_str("You changed text that Almanac generates. **Keep my edits** freezes that part of the note; **Regenerate it** replaces it at the next sync.");
        } else if !body.is_empty() {
            md.push_str(&format!("```\n{body}\n```"));
        }
        json!({"type": "markdown", "markdown": md})
    }

    fn open_url(&self, url: &str) {
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    fn copy(&self, text: &str) -> bool {
        use std::io::Write;
        let Ok(mut c) = std::process::Command::new("wl-copy")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return false;
        };
        if let Some(mut i) = c.stdin.take() {
            let _ = i.write_all(text.as_bytes());
        }
        true
    }

    fn open_note(&self, note: &str) {
        self.open_url(&obsidian_url(&self.vault_path(), note));
    }

    fn on_action(self: &Arc<Self>, body: &Value) {
        let row_id = body["row_id"].as_str().unwrap_or("").to_string();
        let action = body["action_id"].as_str().unwrap_or("").to_string();
        let view = body["view_session"].as_u64();
        let me = self.clone();
        std::thread::spawn(move || {
            if let Some(cmd) = row_id.strip_prefix("cmd:") {
                me.command(cmd, &action);
            } else if let Some(q) = row_id.strip_prefix("ask|") {
                me.ask_action(q, &action);
            } else if let Some(id) = row_id.strip_prefix("i|") {
                me.inbox_action(id, &action, view);
            } else if let Some((kind, id)) = parse_entity_row(&row_id) {
                me.entity_action(kind, id, &action);
            }
        });
    }

    fn command(&self, cmd: &str, action: &str) {
        match if action.is_empty() { cmd } else { action } {
            "close-day" => match self.dcall("day_close", json!({})) {
                Ok(v) => self.toast(&format!(
                    "Closing {}: the Daybook appears in Obsidian in a minute",
                    v["day"].as_str().unwrap_or("today")
                )),
                Err(e) => self.toast(&format!("Can't close the day: {e}")),
            },
            "copy-standup" => match self.dcall("days_list", json!({})) {
                Ok(v) => {
                    let standup = v["days"].as_array().into_iter().flatten().find_map(|d| {
                        d["standup"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    });
                    match standup {
                        Some(s) if self.copy(&s) => self.toast("Standup copied"),
                        Some(_) => self.toast("Can't copy: wl-copy isn't available"),
                        None => {
                            self.toast("No standup yet: a day gets one when its Daybook is written")
                        }
                    }
                }
                Err(e) => self.toast(&format!("Almanac isn't answering: {e}")),
            },
            _ => {}
        }
    }

    fn entity_action(&self, kind: &str, id: &str, action: &str) {
        let got = self.dcall("entity_get", json!({"kind": kind, "entity": id}));
        let Ok(v) = got else {
            self.toast("Can't read this item");
            return;
        };
        match action {
            "open" => match v["note"].as_str() {
                Some(n) => self.open_note(n),
                None => self.toast("This item has no note in Obsidian yet"),
            },
            "open-pr" => match v["url"].as_str() {
                Some(u) => self.open_url(u),
                None => self.toast("No link for this pull request"),
            },
            "copy-link" => match v["note"].as_str() {
                Some(n) if self.copy(&obsidian_url(&self.vault_path(), n)) => {
                    self.toast("Link copied")
                }
                _ => self.toast("Nothing to copy"),
            },
            _ => {}
        }
    }

    fn inbox_action(&self, id: &str, action: &str, view: Option<u64>) {
        let Ok(item) = id.parse::<i64>() else { return };
        match self.dcall("inbox_resolve", json!({"item": item, "action": action})) {
            Ok(v) => self.toast(v["said"].as_str().unwrap_or("Done")),
            Err(e) => self.toast(&format!("Can't do that: {e}")),
        }
        if let Some(session) = view {
            let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(v) = self
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&session)
            {
                v.gen = gen;
            }
            self.push_view(session, gen);
        }
    }

    fn ask_action(self: &Arc<Self>, q: &str, action: &str) {
        let state = self
            .asks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(q.to_string())
            .or_insert_with(|| AskState {
                stream: format!("ask-{}", short(q)),
                ..AskState::default()
            })
            .clone();
        match action {
            "copy" => match &state.answer {
                Some(a) if self.copy(a) => self.toast("Answer copied"),
                _ => self.toast("Nothing to copy yet"),
            },
            a if a.starts_with("source-") => {
                let n: usize = a[7..].parse().unwrap_or(0);
                match state
                    .citations
                    .iter()
                    .find(|c| c["n"] == n)
                    .and_then(|c| c["note"].as_str())
                {
                    Some(note) => self.open_note(note),
                    None => self.toast("No such source"),
                }
            }
            "enter" | "retry" | "follow-up" => {
                // After an answer, ↵ opens its first source; Shift+↵ and Retry ask again.
                if action == "enter" && state.answer.is_some() {
                    match state.citations.iter().find_map(|c| c["note"].as_str()) {
                        Some(note) => self.open_note(note),
                        None => self.toast("This answer has no source note to open"),
                    }
                    return;
                }
                if state.running {
                    return;
                }
                self.run_ask(q, action == "follow-up");
            }
            _ => {}
        }
    }

    fn run_ask(self: &Arc<Self>, q: &str, follow_up: bool) {
        let stream = {
            let mut g = self.asks.lock().unwrap_or_else(|e| e.into_inner());
            let st = g.entry(q.to_string()).or_default();
            st.running = true;
            st.answer = None;
            st.citations.clear();
            st.stream.clone()
        };
        let send = |v: Value| {
            let mut o = v;
            o["stream_id"] = json!(stream);
            let _ = self.trowel.send("ext_text", o);
        };
        send(json!({"replace": "Searching your history…"}));
        let history: Vec<Value> = if follow_up {
            self.chain
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(q, a)| json!({"q": q, "a": a}))
                .collect()
        } else {
            self.chain.lock().unwrap_or_else(|e| e.into_inner()).clear();
            Vec::new()
        };
        let mut client = match Client::connect(&self.socket) {
            Ok(c) => c,
            Err(e) => {
                send(json!({"error": format!("Almanac isn't running: {e}")}));
                self.finish_ask(q, None, Vec::new());
                return;
            }
        };
        let mut first = true;
        let mut outcome: Option<(String, Vec<Value>, String)> = None;
        let mut failure: Option<String> = None;
        let r = client.call_events(
            "ask",
            json!({"question": q, "history": history}),
            Duration::from_secs(120),
            &mut |ev| match ev["event"].as_str() {
                Some("ask_reading") => {
                    let n = ev["documents"].as_u64().unwrap_or(0);
                    if n > 0 {
                        send(json!({"replace": format!("Reading {n} documents…")}));
                    }
                    true
                }
                Some("ask_delta") => {
                    let d = ev["delta"].as_str().unwrap_or("");
                    if first {
                        send(json!({"replace": d}));
                        first = false;
                    } else {
                        send(json!({"delta": d}));
                    }
                    true
                }
                Some("ask_done") => {
                    outcome = Some((
                        ev["text"].as_str().unwrap_or("").to_string(),
                        ev["citations"].as_array().cloned().unwrap_or_default(),
                        ev["mode"].as_str().unwrap_or("").to_string(),
                    ));
                    false
                }
                Some("ask_waiting") => {
                    failure = Some(format!(
                        "Claude isn't available right now: {}",
                        ev["why"].as_str().unwrap_or("usage limit")
                    ));
                    false
                }
                Some("ask_error") => {
                    failure = Some(
                        ev["message"]
                            .as_str()
                            .unwrap_or("something went wrong")
                            .to_string(),
                    );
                    false
                }
                _ => true,
            },
        );
        match (r, outcome, failure) {
            (_, Some((text, citations, mode)), _) => {
                let full = format!("{text}{}", sources_footer(&citations, &mode));
                send(json!({"replace": full, "done": true}));
                if !text.starts_with("I couldn't find") {
                    let mut chain = self.chain.lock().unwrap_or_else(|e| e.into_inner());
                    chain.push((q.to_string(), text));
                    let drop = chain.len().saturating_sub(3);
                    chain.drain(..drop);
                }
                self.finish_ask(q, Some(full), citations);
            }
            (_, None, Some(msg)) => {
                send(json!({"error": msg}));
                self.finish_ask(q, None, Vec::new());
            }
            (Err(e), None, None) => {
                send(json!({"error": e.to_string()}));
                self.finish_ask(q, None, Vec::new());
            }
            (Ok(_), None, None) => {
                send(json!({"error": "Almanac ended the answer early"}));
                self.finish_ask(q, None, Vec::new());
            }
        }
    }

    fn finish_ask(&self, q: &str, answer: Option<String>, citations: Vec<Value>) {
        let mut g = self.asks.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = g.get_mut(q) {
            st.running = false;
            st.answer = answer;
            st.citations = citations;
        }
    }

    fn handle(self: &Arc<Self>, name: &str, body: &Value) {
        match name {
            "ext_query" => {
                let me = self.clone();
                let body = body.clone();
                std::thread::spawn(move || me.on_query(&body));
            }
            "ext_view_open" | "ext_view_query" | "ext_view_close" => self.on_view(name, body),
            "ext_preview_request" => {
                let me = self.clone();
                let body = body.clone();
                std::thread::spawn(move || me.on_preview(&body));
            }
            "ext_action" => self.on_action(body),
            _ => {}
        }
    }
}

/// The Island badge ("Almanac · 3") while the Inbox holds questions that need a decision. Warnings don't
/// count. It is re-posted every minute with a short life, so it disappears if this process does.
pub fn badge(inbox_items: &[Value]) -> Option<Value> {
    let n = inbox_items
        .iter()
        .filter(|i| matches!(i["kind"].as_str(), Some("feature_guess" | "vault_edit")))
        .count();
    (n > 0).then(|| {
        json!({
            "id": "almanac-inbox", "icon": "timer", "title": format!("Almanac · {n}"),
            "subtitle": if n == 1 { "1 question needs you".to_string() } else { format!("{n} questions need you") },
            "ttl": 180, "actions": []
        })
    })
}

impl Ext {
    fn island_tick(&self) {
        let items = self
            .dcall("inbox_list", json!({"state": "open"}))
            .ok()
            .and_then(|v| v["items"].as_array().cloned())
            .unwrap_or_default();
        match badge(&items) {
            Some(a) => {
                let _ = self.trowel.send("island_post", json!({"activity": a}));
            }
            None => {
                let _ = self
                    .trowel
                    .send("island_dismiss", json!({"activity_id": "almanac-inbox"}));
            }
        }
    }
}

/// Connects to Trowel, registers, and serves events until Trowel goes away.
pub fn run(paths: &Paths) -> anyhow::Result<()> {
    let socket = paths.socket();
    let config = almanac_core::config::Config::load(&paths.config_file())?;
    let vault = paths.expand(&config.vault.path).display().to_string();
    let path = almanac_trowel::socket_path();
    let mut link = Link::connect(&path, Duration::from_secs(5)).map_err(|e| {
        anyhow::anyhow!("{e}. Trowel starts this on its own once the extension is set up (`almanac setup trowel`)")
    })?;
    link.call("ext_register", registration())
        .map_err(|e| anyhow::anyhow!("Trowel refused Almanac: {e}"))?;
    let (mut reader, writer): (Reader, Writer) = link.split();
    let ext = Arc::new(Ext {
        trowel: writer,
        socket,
        daemon: Mutex::new(None),
        views: Mutex::new(HashMap::new()),
        asks: Mutex::new(HashMap::new()),
        chain: Mutex::new(Vec::new()),
        vault: Mutex::new(vault),
        gen: std::sync::atomic::AtomicU64::new(1),
    });
    {
        let ext = ext.clone();
        std::thread::spawn(move || loop {
            ext.island_tick();
            std::thread::sleep(Duration::from_secs(60));
        });
    }
    loop {
        match reader.recv() {
            Ok(Msg::Event { name, body }) => ext.handle(&name, &body),
            Ok(Msg::Reply { .. }) => {}
            // No event in a while is normal; the stream's read timeout only bounds each wait.
            Err(almanac_trowel::Error::Timeout) => {}
            Err(e) => return Err(anyhow::anyhow!("lost Trowel: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_read_like_a_person_says_them() {
        assert_eq!(day_label("2026-11-23", "2026-11-23"), "Today");
        assert_eq!(day_label("2026-11-22", "2026-11-23"), "Yesterday");
        assert_eq!(day_label("2026-11-17", "2026-11-23"), "Tue 17 Nov");
        assert_eq!(day_label("junk", "2026-11-23"), "junk");
    }

    #[test]
    fn obsidian_links_use_the_vault_folder_name_and_encode_the_path() {
        assert_eq!(
            obsidian_url("/home/u/Documents/Obsidian Vault", "Almanac/Sessions/2026/11/a b · c.md"),
            "obsidian://open?vault=Obsidian%20Vault&file=Almanac%2FSessions%2F2026%2F11%2Fa%20b%20%C2%B7%20c"
        );
    }

    #[test]
    fn an_entity_row_offers_only_what_it_can_do() {
        let session = json!({"kind": "session", "id": "claude:a", "title": "Fix retries", "project": "ledger",
                             "day": "2026-11-22", "note": "Almanac/Sessions/x.md", "status": "claude"});
        let r = entity_row("m", &session, Some("2026-11-23"));
        assert_eq!(r["id"], "m|session|claude:a");
        assert_eq!(r["group"], "Yesterday");
        assert_eq!(r["subtitle"], "Session · ledger");
        assert_eq!(r["actions"][0]["id"], "open");
        assert_eq!(r["actions"][0]["keys"], "enter");
        let commit = json!({"kind": "commit", "id": "abc", "title": "fix", "day": "2026-11-22"});
        assert_eq!(entity_row("s", &commit, None)["actions"], json!([]));
        let pr = json!({"kind": "pr", "id": "h/o/r#1", "title": "PR", "day": "2026-11-22"});
        let a = entity_row("s", &pr, None)["actions"].clone();
        assert_eq!(a[0]["id"], "open-pr");
        assert_eq!(a[0]["keys"], "enter");
        assert_eq!(parse_entity_row("m|pr|h/o/r#1"), Some(("pr", "h/o/r#1")));
    }

    #[test]
    fn an_inbox_row_makes_its_first_action_the_enter_key_and_closed_items_have_none() {
        let it = json!({"id": 4, "kind": "feature_guess", "title": "Is this part of “X”?", "state": "open",
                        "actions": ["yes", "new_feature", "skip"]});
        let r = inbox_row(&it);
        assert_eq!(r["id"], "i|4");
        assert_eq!(
            r["actions"][0],
            json!({"id": "yes", "label": "Yes, file it there", "keys": "enter"})
        );
        assert!(r["actions"][1].get("keys").is_none());
        let done = json!({"id": 4, "kind": "feature_guess", "title": "t", "state": "done", "actions": ["yes"]});
        assert_eq!(inbox_row(&done)["actions"], json!([]));
    }

    #[test]
    fn answers_end_with_their_sources_and_say_when_it_was_keyword_only() {
        let c =
            vec![json!({"n": 1, "title": "Mandates", "project": "ledger", "day": "2026-11-12"})];
        let f = sources_footer(&c, "keyword");
        assert!(f.contains("[1] Mandates · ledger · 2026-11-12"));
        assert!(f.contains("keyword search only"));
        assert_eq!(sources_footer(&[], "hybrid"), "");
    }

    #[test]
    fn the_badge_counts_questions_not_warnings_and_is_absent_when_there_are_none() {
        let items = vec![
            json!({"kind": "feature_guess"}),
            json!({"kind": "vault_edit"}),
            json!({"kind": "job_dead"}),
            json!({"kind": "collector_format"}),
        ];
        let b = badge(&items).unwrap();
        assert_eq!(b["title"], "Almanac · 2");
        assert_eq!(b["subtitle"], "2 questions need you");
        assert!(badge(&items[2..]).is_none());
        assert_eq!(
            badge(&items[..1]).unwrap()["subtitle"],
            "1 question needs you"
        );
    }

    #[test]
    fn the_registration_uses_only_what_exists_and_unique_ids() {
        let r = registration();
        assert_eq!(r["ext"], "almanac");
        let ids: Vec<&str> = r["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["memory", "inbox", "close-day", "copy-standup"]);
        assert_eq!(r["sources"][0]["prefix"], "?");
        assert_eq!(r["sources"][1]["global"], true);
        // Commands that open a view name a view that is declared.
        for c in r["commands"].as_array().unwrap() {
            if let Some(v) = c["opens_view"].as_str() {
                assert!(r["views"].as_array().unwrap().iter().any(|x| x["id"] == v));
            }
        }
    }
}
