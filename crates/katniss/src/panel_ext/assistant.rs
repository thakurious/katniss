//! Her screen (PLAN A17.5, design system 06-views-katniss → Assistant): Katniss's conversations in the panel.
//!
//! `assistant` (list-preview): typing a request makes the first row ("Ask Katniss"), ↵ starts a conversation; below,
//! the conversations of the last week, today's first, each previewed whole. `conversation` (detail): one conversation,
//! live. The person's words as heard (with what the cleanup changed), her steps as a timed trace, what she said, her
//! question with its choices (Ctrl+1–3, or say it), what waits for a yes drawn whole (↵ sends, Ctrl+Delete drops),
//! what she changed with Undo (Ctrl+Z). The field is the follow-up box: typing continues the conversation, and so
//! does holding the talk key. Both views declare `presence: "voice"`: the panel draws her filament (the Island's
//! light) under the search bar. Every action is the same op the Island, the keys, the CLI and her voice use (D40).

use super::*;
use crate::panel_blocks as b;
use std::sync::LazyLock;

pub const LIST: &str = "assistant";
pub const CONV: &str = "conversation";

/// The latest event of each conversation she is having (the live turn), merged: heard, understood, proposals.
static LIVE: LazyLock<Mutex<HashMap<i64, Value>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn live_of(conv: i64) -> Option<Value> {
    LIVE.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&conv)
        .cloned()
}

/// Remembers an `assistant` event of conversation `conv`; returns the conversation.
pub fn remember(ev: &Value) -> Option<i64> {
    let conv = ev["conversation"].as_i64()?;
    let mut g = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    let e = g.entry(conv).or_insert_with(|| json!({}));
    if e["turn"] != ev["turn"] {
        *e = json!({"turn": ev["turn"]});
    }
    e["state"] = ev["state"].clone();
    for k in [
        "heard",
        "understood",
        "say",
        "screen",
        "proposals",
        "did",
        "error",
    ] {
        if !ev[k].is_null() {
            e[k] = ev[k].clone();
        }
    }
    if ev["kind"] == "step" {
        let tools = e["tools"].as_array().cloned().unwrap_or_default();
        let mut tools = tools;
        tools.extend(ev["tools"].as_array().cloned().unwrap_or_default());
        e["tools"] = json!(tools);
    }
    Some(conv)
}

/// The two views and the command (registered only for a panel that draws reading views, `ext-ui-3`).
pub fn views() -> Vec<Value> {
    vec![
        json!({"id": LIST, "title": "Katniss", "layout": "list-preview", "presence": "voice", "icon": "audio-lines",
               "placeholder": "Ask Katniss, or hold the Copilot key and talk",
               "empty": {"title": "Ask her anything", "subtitle": "Type a request and press ↵, or hold the Copilot key and say it. What you asked this week is listed here."}}),
        json!({"id": CONV, "title": "Katniss", "layout": "detail", "presence": "voice", "icon": "audio-lines",
               "placeholder": "Say or type a follow-up",
               "empty": {"title": "This conversation is gone", "subtitle": "Conversations are kept for a week."}}),
    ]
}

pub fn command() -> Value {
    json!({"id": LIST, "name": "Talk to Katniss", "subtitle": "Ask her anything by typing, or hold the Copilot key and say it",
           "keywords": ["assistant", "katniss", "voice", "talk", "ask her", "conversation", "speak"],
           "opens_view": LIST, "icon": "audio-lines"})
}

/// Words that differ between what whisper heard and what she understood ("Jazair" → "Jazer").
pub fn fixes(heard: &str, understood: &str) -> Vec<(String, String)> {
    let a: Vec<&str> = heard.split_whitespace().collect();
    let u: Vec<&str> = understood.split_whitespace().collect();
    if a.len() != u.len() {
        return Vec::new();
    }
    let bare = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    a.iter()
        .zip(&u)
        .filter(|(x, y)| bare(x) != bare(y))
        .map(|(x, y)| {
            let t = |w: &str| {
                w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                    .to_string()
            };
            (t(x), t(y))
        })
        .take(3)
        .collect()
}

fn state_word(state: &str) -> &'static str {
    match state {
        "listening" => "listening",
        "heard" => "heard you",
        "working" => "working",
        "speaking" => "speaking",
        "asking" => "asking you",
        "confirm" => "waiting for your yes",
        "error" => "couldn't",
        _ => "done",
    }
}

/// One turn as blocks: the person's words, her steps, what she said, her question, what waits, what she did.
fn turn_blocks(t: &Value, ui4: bool, last: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let heard = t["heard"].as_str().unwrap_or("");
    let understood = t["understood"]
        .as_str()
        .filter(|u| !u.is_empty())
        .unwrap_or(heard);
    out.push(b::turn(if understood.is_empty() {
        "…"
    } else {
        understood
    }));
    let fx = fixes(heard, understood);
    if !fx.is_empty() {
        let words: Vec<String> = fx.iter().map(|(h, m)| format!("“{h}” → {m}")).collect();
        let how = if t["source"] == "voice" {
            "Heard"
        } else {
            "Read"
        };
        out.push(b::paragraph(&format!("*{how} {}*", words.join(", "))));
    }
    let steps: Vec<String> = t["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .collect();
    let tools: Vec<String> = t["detail"]["tools"]
        .as_array()
        .or(t["tools"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|n| tool_words(n).to_string())
        .collect();
    if !steps.is_empty() || !tools.is_empty() {
        if ui4 {
            let mut items: Vec<Value> = steps
                .iter()
                .enumerate()
                .map(|(i, s)| b::timeline_item(&format!("{}", i + 1), s, "", "sparkles"))
                .collect();
            let mut seen = std::collections::HashSet::new();
            let reached: Vec<String> = tools
                .into_iter()
                .filter(|t| seen.insert(t.clone()))
                .collect();
            if !reached.is_empty() {
                items.push(b::timeline_item(
                    "",
                    &format!("Looked at {}", reached.join(", ")),
                    "",
                    "search",
                ));
            }
            out.push(b::timeline(items));
        } else {
            out.push(b::list(&steps, false));
        }
    }
    let state = t["state"].as_str().unwrap_or("done");
    let said = t["screen"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or(t["say"].as_str())
        .unwrap_or("");
    if !said.trim().is_empty() {
        out.extend(b::from_markdown(said));
    }
    let choices: Vec<String> = t["detail"]["choices"]
        .as_array()
        .or(t["state"]["choices"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if last && state == "asking" && !choices.is_empty() {
        let numbered: Vec<String> = choices
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c} (Ctrl+{})", i + 1))
            .collect();
        out.push(b::list(&numbered, false));
    }
    for p in t["detail"]["proposals"]
        .as_array()
        .or(t["proposals"].as_array())
        .into_iter()
        .flatten()
    {
        let title = p["title"].as_str().unwrap_or("Waiting for your yes");
        let preview = p["preview"].as_str().unwrap_or("");
        let tone = if last && state == "confirm" {
            "info"
        } else {
            "neutral"
        };
        out.push(b::callout(
            tone,
            Some(title),
            if preview.is_empty() {
                "↵ sends it; Ctrl+Delete drops it."
            } else {
                preview
            },
        ));
    }
    for d in t["detail"]["did"]
        .as_array()
        .or(t["did"].as_array())
        .into_iter()
        .flatten()
    {
        if let Some(s) = d["said"].as_str() {
            let undo = d["undo"].is_string() && last;
            out.push(b::callout(
                "success",
                None,
                &if undo {
                    format!("{s} Ctrl+Z undoes it.")
                } else {
                    s.to_string()
                },
            ));
        }
    }
    if let Some(m) = t["detail"]["error"]["message"]
        .as_str()
        .or(t["error"]["message"].as_str())
    {
        out.push(b::callout("warning", None, m));
    }
    out
}

/// The words a tool is shown as on her screen (the same as the Island's chips).
pub fn tool_words(name: &str) -> &'static str {
    let n = name.rsplit("__").next().unwrap_or(name);
    let table: &[(&str, &str)] = &[
        ("todo", "your todos"),
        ("jira", "Jira"),
        ("slack", "Slack"),
        ("mail", "mail"),
        ("day", "the Daybook"),
        ("meeting", "meetings"),
        ("timer", "timers"),
        ("time", "your time"),
        ("find_by_name", "names"),
        ("people", "people"),
        ("search", "your memory"),
        ("project", "projects"),
        ("commit", "commits"),
        ("pr", "pull requests"),
        ("clip", "the clipboard"),
        ("panel", "the desktop"),
        ("ask_person", "you"),
    ];
    table
        .iter()
        .find(|(k, _)| n.contains(k))
        .map_or("her tools", |(_, w)| w)
}

/// The conversation's turns (kept) with the live turn merged in: what the screen shows.
pub fn merged_turns(got: &Value, live: Option<&Value>) -> Vec<Value> {
    let mut turns: Vec<Value> = got["turns"].as_array().cloned().unwrap_or_default();
    let Some(l) = live else { return turns };
    let n = l["turn"].as_i64().unwrap_or(0);
    let state = &l["state"];
    match turns.iter_mut().find(|t| t["turn"].as_i64() == Some(n)) {
        Some(t) => {
            // The kept row lags the live turn by a moment: the live state wins while she works.
            if let Some(s) = state["state"].as_str() {
                t["state"] = json!(s);
            }
            if t["steps"].as_array().is_none_or(Vec::is_empty) {
                t["steps"] = state["steps"].clone();
            }
            for k in ["say", "screen"] {
                if t[k].as_str().is_none_or(str::is_empty) && l[k].is_string() {
                    t[k] = l[k].clone();
                }
            }
            if t["tools"].is_null() {
                t["tools"] = l["tools"].clone();
            }
        }
        None if n > 0 && state["state"] != "listening" => turns.push(json!({
            "turn": n, "heard": l["heard"], "understood": l["understood"], "state": state["state"],
            "steps": state["steps"], "say": if state["state"] == "working" { Value::Null } else { state["text"].clone() },
            "tools": l["tools"], "proposals": l["proposals"], "did": l["did"], "error": l["error"],
            "detail": {"choices": state["choices"]},
        })),
        None => {}
    }
    turns
}

/// The conversation as a preview (blocks), its status line and its actions, for the screen.
pub fn conversation_view(turns: &[Value], ui4: bool, typed: &str) -> (Value, String, Vec<Value>) {
    let mut blocks = Vec::new();
    let last = turns.len().saturating_sub(1);
    for (i, t) in turns.iter().enumerate() {
        blocks.extend(turn_blocks(t, ui4, i == last));
    }
    let state = turns
        .last()
        .and_then(|t| t["state"].as_str())
        .unwrap_or("done")
        .to_string();
    let mut status = format!("Katniss · {}", state_word(&state));
    if let Some(t) = turns.last() {
        if let (Some(ms), Some(n)) = (t["ms"].as_i64(), t["model_turns"].as_i64()) {
            if state != "working" && n > 0 {
                status.push_str(&format!(
                    " · {:.1} s · {n} model request{}",
                    ms as f64 / 1000.0,
                    if n == 1 { "" } else { "s" }
                ));
            }
        }
    }
    let mut actions = Vec::new();
    let has_text = !typed.trim().is_empty();
    if has_text {
        actions.push(json!({"id": "say", "label": "Say it", "keys": "enter"}));
    } else if state == "confirm" {
        actions.push(json!({"id": "send", "label": "Send", "keys": "enter"}));
    }
    if state == "confirm" {
        actions.push(json!({"id": "cancel", "label": "Don't send", "keys": "ctrl+delete"}));
    }
    if state == "asking" {
        let choices: Vec<String> = turns
            .last()
            .and_then(|t| t["detail"]["choices"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|c| c.as_str().map(str::to_string))
            .take(3)
            .collect();
        for (i, c) in choices.iter().enumerate() {
            actions.push(json!({"id": format!("choice-{}", i + 1), "label": c, "keys": format!("ctrl+{}", i + 1)}));
        }
    }
    let undoable = turns.last().is_some_and(|t| {
        t["detail"]["did"]
            .as_array()
            .or(t["did"].as_array())
            .is_some_and(|d| d.iter().any(|x| x["undo"].is_string()))
    });
    if undoable && state == "done" {
        actions.push(json!({"id": "undo", "label": "Undo", "keys": "ctrl+z"}));
    }
    if matches!(
        state.as_str(),
        "working" | "listening" | "heard" | "speaking"
    ) {
        actions.push(json!({"id": "stop", "label": "Stop her"}));
    }
    actions.push(json!({"id": "copy", "label": "Copy what she said", "keys": "ctrl+c"}));
    let preview = json!({"type": "markdown", "markdown": b::plain(&blocks), "blocks": blocks});
    (preview, status, actions)
}

/// A conversation row: her first request, when, and a status glyph (design system: one line, ≤ 2 accessories).
pub fn row(c: &Value, today: &str, tz_day: &dyn Fn(i64) -> String) -> Value {
    let id = c["conversation"].as_i64().unwrap_or(0);
    let first = c["first"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("A conversation");
    let day = tz_day(c["updated_at"].as_i64().unwrap_or(0));
    let when = super::short_day(&day, today);
    let turns = c["turns"].as_i64().unwrap_or(0);
    json!({"id": format!("a|{id}"), "title": first, "subtitle": "",
           "icon": if c["source"] == "voice" { "mic" } else { "message-square" },
           "group": if day == today { "Today" } else { "This week" },
           "keywords": [format!("conversation {id}")],
           "accessories": [{"text": if turns == 1 { "1 turn".to_string() } else { format!("{turns} turns") }}, {"text": when}],
           "actions": [{"id": "open", "label": "Open the conversation", "keys": "enter",
                        "push": {"view_id": CONV, "params": {"conversation": id}}},
                       {"id": "copy", "label": "Copy her last answer", "keys": "ctrl+c"}]})
}

impl Ext {
    pub(super) fn assistant_rows(&self, text: &str) -> anyhow::Result<ViewOut> {
        let today = self.today_key();
        let mut rows = Vec::new();
        let t = text.trim();
        if !t.is_empty() {
            rows.push(json!({"id": "a|new", "title": t, "subtitle": "", "icon": "sparkles", "group": "Ask Katniss",
                "accessories": [],
                "actions": [{"id": "say", "label": "Ask Katniss", "keys": "enter",
                             "push": {"view_id": CONV, "params": {"say": t}}}]}));
        }
        let got = self.dcall("assistant_list", json!({"days": 7, "limit": 60}))?;
        let clock = self.clock;
        let day = move |ts: i64| clock.day_of(ts).format("%Y-%m-%d").to_string();
        for c in got["conversations"].as_array().into_iter().flatten() {
            let first = c["first"].as_str().unwrap_or("");
            if !t.is_empty() && !b::matches(first, t) {
                continue;
            }
            rows.push(row(c, &today, &day));
        }
        let n = rows.len() - usize::from(!t.is_empty());
        let status = match n {
            0 => "No conversations this week".to_string(),
            1 => "1 conversation this week".to_string(),
            n => format!("{n} conversations this week"),
        };
        Ok((rows, status, None))
    }

    /// The preview of an `a|…` row: the conversation whole, or what ↵ will do.
    pub(super) fn assistant_preview(&self, row_id: &str) -> Option<Value> {
        let id = row_id.strip_prefix("a|")?;
        if id == "new" {
            return Some(json!({"type": "markdown",
                "markdown": "↵ asks Katniss. She reads your todos, meetings, Slack and Jira to answer; anything that would leave this laptop waits for your yes."}));
        }
        let conv: i64 = id.parse().ok()?;
        let got = self
            .dcall("assistant_get", json!({"conversation": conv}))
            .ok()?;
        let live = live_of(conv);
        let (preview, ..) = conversation_view(&merged_turns(&got, live.as_ref()), self.ui4, "");
        Some(preview)
    }

    pub(super) fn assistant_row_action(&self, row_id: &str, action: &str) {
        let Some(conv) = row_id
            .strip_prefix("a|")
            .and_then(|i| i.parse::<i64>().ok())
        else {
            return;
        };
        if action == "copy" {
            self.copy_last(conv);
        }
    }

    fn copy_last(&self, conv: i64) {
        let got = self.dcall("assistant_get", json!({"conversation": conv}));
        let said = got.ok().and_then(|g| {
            g["turns"].as_array()?.iter().rev().find_map(|t| {
                t["screen"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or(t["say"].as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
        });
        match said {
            Some(s) if self.copy(&s) => self.toast("Copied what she said"),
            _ => self.toast("Nothing to copy"),
        }
    }

    /// The conversation detail view: drawn from what is kept plus the live turn; on first open with `say`, the
    /// request is sent (typed) and the view follows it.
    pub(super) fn conversation_detail(self: &Arc<Self>, session: u64, params: &Value, text: &str) {
        let conv = params["conversation"].as_i64();
        if conv.is_none() {
            if let Some(say) = params["say"].as_str().filter(|s| !s.trim().is_empty()) {
                // Started once: the conversation's number goes into the view's params when she replies.
                let started = {
                    let mut g = self.views.lock().unwrap_or_else(|e| e.into_inner());
                    match g.get_mut(&session) {
                        Some(v) if v.params["started"].is_null() => {
                            v.params["started"] = json!(true);
                            true
                        }
                        _ => false,
                    }
                };
                if started {
                    self.assistant_say(session, None, say);
                }
                let blocks = vec![b::turn(say)];
                let preview = json!({"type": "markdown", "markdown": say, "blocks": blocks});
                self.send_detail(session, preview, vec![], "Katniss · thinking", false);
                return;
            }
        }
        let conv = match conv {
            Some(c) => c,
            None => match self
                .dcall("assistant_list", json!({"limit": 1}))
                .ok()
                .and_then(|l| l["conversations"][0]["conversation"].as_i64())
            {
                Some(c) => c,
                None => {
                    let preview = json!({"type": "markdown", "markdown": "We haven't talked this week. Type a request below, or hold the Copilot key and say it."});
                    self.send_detail(session, preview, vec![], "Katniss", false);
                    return;
                }
            },
        };
        let got = self
            .dcall("assistant_get", json!({"conversation": conv}))
            .unwrap_or_else(|_| json!({"turns": []}));
        let live = live_of(conv);
        let (preview, status, actions) =
            conversation_view(&merged_turns(&got, live.as_ref()), self.ui4, text);
        self.send_detail(session, preview, actions, &status, false);
    }

    /// Sends what the person typed to her (a new conversation when `conv` is none), in the background; the view
    /// follows the turn's events.
    fn assistant_say(self: &Arc<Self>, session: u64, conv: Option<i64>, text: &str) {
        let me = self.clone();
        let text = text.to_string();
        std::thread::spawn(move || {
            let mut p = json!({"text": text, "source": "typed"});
            if let Some(c) = conv {
                p["conversation"] = json!(c);
            }
            let Ok(mut client) = crate::client::Client::connect(&me.socket) else {
                me.toast("Katniss isn't running: start it with katniss start");
                return;
            };
            let mut seen: Option<i64> = conv;
            let r = client.stream("assistant_turn", p, Duration::from_secs(120), &mut |ev| {
                if let Some(c) = remember(ev) {
                    if seen.is_none() {
                        seen = Some(c);
                        me.adopt(session, c);
                    }
                    me.refresh_conversation(c);
                }
                let s = ev["state"]["state"].as_str().unwrap_or("");
                !(matches!(s, "done" | "asking" | "confirm" | "error")
                    && (ev["kind"] != "state" || ev.get("say").is_some()))
            });
            if let Ok(v) = &r {
                if let Some(c) = v["conversation"].as_i64() {
                    me.adopt(session, c);
                    me.refresh_conversation(c);
                }
            }
            if let Err(e) = r {
                me.toast(&format!("She couldn't take that: {e}"));
            }
        });
    }

    /// The view `session` now shows conversation `conv`.
    fn adopt(&self, session: u64, conv: i64) {
        if let Some(v) = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&session)
        {
            v.params["conversation"] = json!(conv);
        }
    }

    /// Redraws every open view of conversation `conv` (and the lists).
    pub(super) fn refresh_conversation(self: &Arc<Self>, conv: i64) {
        let open: Vec<(u64, Value, String, String)> = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, v)| {
                (v.view == CONV && v.params["conversation"].as_i64() == Some(conv))
                    || v.view == LIST
            })
            .map(|(s, v)| (*s, v.params.clone(), v.text.clone(), v.view.clone()))
            .collect();
        for (session, params, text, view) in open {
            if view == CONV {
                self.conversation_detail(session, &params, &text);
            } else if let Ok(out) = self.assistant_rows(&text) {
                self.view_rows(session, out);
            }
        }
    }

    /// The conversation view's own actions.
    pub(super) fn conversation_action(self: &Arc<Self>, session: u64, action: &str, query: &str) {
        let conv = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .and_then(|v| v.params["conversation"].as_i64());
        let Some(conv) = conv else {
            if action == "say" && !query.is_empty() {
                self.assistant_say(session, None, query);
            }
            return;
        };
        let answer = |p: Value| {
            let mut p = p;
            p["conversation"] = json!(conv);
            match self.dcall("assistant_answer", p) {
                Ok(_) => {}
                Err(e) => self.toast(&format!("{e}")),
            }
        };
        match action {
            "say" if !query.is_empty() => {
                // Typing answers her too: "yes", "the second one", "yes but say it's on staging" (D31: the host
                // matches the words).
                self.assistant_say(session, Some(conv), query);
                let _ = self.panel.send(
                    "ext_view_detail",
                    json!({"view_session": session, "clear_query": true}),
                );
            }
            "send" => answer(json!({"confirm": true})),
            "cancel" => answer(json!({"cancel": true})),
            a if a.starts_with("choice-") => {
                if let Ok(n) = a["choice-".len()..].parse::<u64>() {
                    answer(json!({"choice": n}));
                }
            }
            "undo" => match self.dcall("assistant_undo", json!({"conversation": conv})) {
                Ok(v) => self.toast(v["said"].as_str().unwrap_or("Undone")),
                Err(e) => self.toast(&format!("{e}")),
            },
            "stop" => {
                let _ = self.dcall("assistant_stop", json!({"conversation": conv}));
            }
            "copy" => self.copy_last(conv),
            _ => {}
        }
        self.refresh_conversation(conv);
    }
}

/// Follows every turn (`subscribe {topics: ["assistant"]}`) so an open conversation redraws as she works, whoever
/// started it: the talk key, the Island, the CLI or this view.
pub fn follow(ext: Arc<Ext>) {
    std::thread::spawn(move || loop {
        if let Ok(mut c) = crate::client::Client::connect(&ext.socket) {
            let me = ext.clone();
            let _ = c.stream(
                "subscribe",
                json!({"topics": ["assistant"]}),
                Duration::from_secs(3600),
                &mut |ev| {
                    if let Some(conv) = remember(ev) {
                        me.refresh_conversation(conv);
                    }
                    true
                },
            );
        }
        std::thread::sleep(Duration::from_secs(5));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(state: &str) -> Value {
        json!({"turn": 1, "source": "voice", "heard": "send Jazair a message on Slack with today's Daybook",
               "understood": "send Jazer a message on Slack with today's Daybook",
               "steps": ["Reading today's Daybook."], "say": "Here's the note for Jazer.", "screen": "",
               "state": state, "ms": 4100, "model_turns": 3,
               "detail": {"tools": ["mcp__katniss__get_day", "mcp__katniss__slack_dm"],
                          "choices": ["The draft", "Yesterday's"],
                          "proposals": [{"pending": 4, "title": "Slack · message to Jazer Ross", "preview": "Today: priced the SSO vendors."}],
                          "did": [], "error": null}})
    }

    #[test]
    fn a_conversation_reads_as_heard_steps_answer_and_what_waits() {
        let (p, status, actions) = conversation_view(&[turn("confirm")], true, "");
        let blocks = p["blocks"].as_array().unwrap();
        assert_eq!(blocks[0]["type"], "turn");
        assert_eq!(
            blocks[0]["question"],
            "send Jazer a message on Slack with today's Daybook"
        );
        assert!(
            blocks[1]["html"].as_str().unwrap().contains("Jazair"),
            "the cleanup's change is shown"
        );
        assert_eq!(blocks[2]["type"], "timeline");
        let callout = blocks.iter().find(|b| b["type"] == "callout").unwrap();
        assert_eq!(callout["tone"], "info");
        assert!(status.contains("waiting for your yes"));
        assert_eq!(actions[0]["id"], "send");
        assert_eq!(actions[0]["keys"], "enter");
        assert!(actions
            .iter()
            .any(|a| a["id"] == "cancel" && a["keys"] == "ctrl+delete"));
        // Typing turns ↵ into "say it": the words answer her (yes, no, or a change).
        let (_, _, typed) =
            conversation_view(&[turn("confirm")], true, "yes but say it's on staging");
        assert_eq!(typed[0]["id"], "say");
    }

    #[test]
    fn her_question_is_picked_with_the_number_keys() {
        let (p, status, actions) = conversation_view(&[turn("asking")], false, "");
        assert!(status.contains("asking you"));
        let picks: Vec<&Value> = actions
            .iter()
            .filter(|a| a["id"].as_str().unwrap().starts_with("choice-"))
            .collect();
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[1]["keys"], "ctrl+2");
        assert!(p["markdown"]
            .as_str()
            .unwrap()
            .contains("Yesterday's (Ctrl+2)"));
        // Every key is one the panel knows.
        for a in &actions {
            if let Some(k) = a["keys"].as_str() {
                assert!(
                    [
                        "enter",
                        "ctrl+delete",
                        "ctrl+z",
                        "ctrl+c",
                        "ctrl+1",
                        "ctrl+2",
                        "ctrl+3"
                    ]
                    .contains(&k),
                    "{k}"
                );
            }
        }
    }

    #[test]
    fn the_live_turn_is_drawn_before_it_is_kept() {
        let got = json!({"turns": [turn("done")]});
        let live = json!({"turn": 2, "heard": "and to Sasha", "understood": "and to Sasha",
                          "state": {"state": "working", "text": "Writing it.", "steps": ["Writing it."], "choices": []},
                          "tools": ["mcp__katniss__slack_dm"]});
        let turns = merged_turns(&got, Some(&live));
        assert_eq!(turns.len(), 2);
        let (_, status, actions) = conversation_view(&turns, true, "");
        assert!(status.contains("working"));
        assert!(actions.iter().any(|a| a["id"] == "stop"));
        assert_eq!(
            fixes("ask Sawyer", "ask Sasha"),
            vec![("Sawyer".into(), "Sasha".into())]
        );
    }

    /// What the offscreen harness's stand-in extension serves (tests/ext-demo/katniss_assistant.py): this module's
    /// own views, rows and conversation pages, so the screenshots show what Katniss really sends. Regenerate with
    /// `KATNISS_WRITE_FIXTURES=1 cargo test -p katniss the_harness_fixture`.
    #[test]
    fn the_harness_fixture_is_what_this_module_sends() {
        let today = "2026-11-29";
        let day = |_: i64| today.to_string();
        let rows: Vec<Value> = [
            json!({"conversation": 12, "first": "Send Jazer a message on Slack with today's Daybook", "updated_at": 0, "source": "voice", "turns": 2}),
            json!({"conversation": 11, "first": "What's on my plate today?", "updated_at": 0, "source": "voice", "turns": 1}),
            json!({"conversation": 10, "first": "Start a 25 minute timer for tea", "updated_at": 0, "source": "typed", "turns": 1}),
        ]
        .iter()
        .map(|c| row(c, today, &day))
        .collect();
        let first = turn("done");
        let mut first = first;
        first["state"] = json!("asking");
        first["say"] = json!("Today's Daybook is still a draft. Send the draft, or yesterday's?");
        first["detail"]["proposals"] = json!([]);
        first["detail"]["choices"] = json!(["The draft", "Yesterday's", "Write today's now"]);
        let mut second = turn("confirm");
        second["turn"] = json!(2);
        second["source"] = json!("voice");
        second["heard"] = json!("the draft");
        second["understood"] = json!("the draft");
        second["steps"] = json!(["Writing it for Jazer."]);
        second["say"] = json!("Here's the note for Jazer, with today's three points. Send it?");
        second["detail"]["proposals"] = json!([{"pending": 4, "title": "Slack · message to Jazer Ross",
            "preview": "Today so far: priced the three SSO vendors (FusionAuth comes out cheapest), fixed AD-2320, the export timeout, and reviewed Robin's pricing-page pull request."}]);
        let mut working = second.clone();
        working["state"] = json!("working");
        working["say"] = Value::Null;
        working["detail"]["proposals"] = json!([]);
        let page = |turns: &[Value]| {
            let (p, st, a) = conversation_view(turns, true, "");
            json!({"preview": p, "status": st, "actions": a})
        };
        let fixture = json!({
            "views": views(), "command": command(), "rows": rows,
            "pages": {"asking": page(std::slice::from_ref(&first)), "confirm": page(&[first.clone(), second]),
                      "working": page(&[first, working])},
        });
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/ext-demo/assistant-fixture.json");
        let text = serde_json::to_string_pretty(&fixture).unwrap() + "\n";
        if std::env::var_os("KATNISS_WRITE_FIXTURES").is_some() {
            std::fs::write(&path, &text).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap_or_default(),
            text,
            "regenerate the fixture (see the doc comment)"
        );
    }

    #[test]
    fn rows_are_one_line_with_two_accessories_and_dates_in_words() {
        let c = json!({"conversation": 9, "first": "what's on my plate today", "updated_at": 0, "source": "voice", "turns": 3});
        let r = row(&c, "2026-11-29", &|_| "2026-11-29".to_string());
        assert_eq!(r["id"], "a|9");
        assert_eq!(r["accessories"].as_array().unwrap().len(), 2);
        assert_eq!(r["accessories"][1]["text"], "Today");
        assert_eq!(r["actions"][0]["push"]["view_id"], CONV);
        assert!(r["keywords"][0].as_str().unwrap().contains('9'));
    }
}
