//! What Katniss draws on a Katniss that speaks extension protocol v5 (`ext-ui-3` in its `hello`): the reading views
//! (`detail` layout) for an Ask conversation, a meeting and a Memory item, pushed on top of the list they came from;
//! Memory's pages; the Ask row's preview; the progress toasts of Close the day and Copy standup. A v4 Katniss never
//! reaches any of this: its rows carry no `push`, and these views aren't registered.

use super::*;
use crate::panel_blocks as b;

/// The views drawn as one reading surface (`ext_view_detail`), not as a list.
pub const DETAIL_VIEWS: [&str; 5] = ["answer", "meeting", "item", "change", "conversation"];

/// Memory rows per page: with the two rows that page, an answer stays within Katniss's 200 rows.
pub const PAGE: u64 = 198;

/// The preview of a Memory page row (`mpage|next`, `mpage|first`).
pub fn page_row_preview(row_id: &str) -> Option<Value> {
    let md = match row_id.strip_prefix("mpage|")? {
        "next" => format!("↵ shows the next {PAGE} items, older work."),
        _ => "↵ goes back to the newest work.".to_string(),
    };
    Some(json!({"type": "markdown", "markdown": md}))
}

fn page_row(which: &str, title: &str, group: &str) -> Value {
    json!({"id": format!("mpage|{which}"), "title": title, "subtitle": "", "icon": "files", "group": group,
           "accessories": [], "actions": [{"id": "page", "label": title, "keys": "enter"}]})
}

/// A preview with its Markdown as blocks, its properties first (a detail view draws only blocks).
pub fn detail_of(p: &Value) -> Value {
    let mut blocks = Vec::new();
    if let Some(props) = p["properties"].as_array().filter(|a| !a.is_empty()) {
        blocks.push(b::properties(props));
    }
    blocks.extend(b::from_markdown(p["markdown"].as_str().unwrap_or("")));
    let mut d = json!({"type": "markdown", "markdown": p["markdown"], "blocks": blocks});
    for k in ["title", "subtitle", "tags"] {
        if !p[k].is_null() {
            d[k] = p[k].clone();
        }
    }
    d
}

/// The answer view's actions: ↵ with text in the field asks a follow-up.
pub fn answer_actions() -> Vec<Value> {
    vec![
        json!({"id": "follow-up", "label": "Follow up", "keys": "enter"}),
        json!({"id": "again", "label": "Ask again", "keys": "ctrl+r"}),
        json!({"id": "copy", "label": "Copy the answer"}),
        json!({"id": "copy-md", "label": "Copy as Markdown with sources", "keys": "ctrl+shift+c"}),
    ]
}

/// `4.2 s`.
fn seconds(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0)
}

/// The stream an answered turn is drawn as with `ext-ui-4`: the one it was answered on, else one named after the
/// question (an earlier answer reopened), so drawing it again keeps what the panel has.
fn shown_stream(q: &str, st: &AskState) -> String {
    if st.stream.is_empty() {
        format!("ask-done-{}", short(q))
    } else {
        st.stream.clone()
    }
}

/// The conversation of an answer view: every finished turn as a `turn` and its answer's blocks (prose, sources), and
/// the turn being answered as a stream (`text` preview with the earlier turns in `blocks_before`). Returns the
/// preview, the status line and, with `ext-ui-4` (`ui4`), the stream parts that finish the last answer when it has
/// follow-up suggestions: suggestions are a stream part, so that answer stays a (finished) stream with its sources
/// and chips instead of becoming blocks.
fn answer_view(
    turns: &[(String, AskState)],
    today: &str,
    ui4: bool,
) -> (Value, String, Option<Value>) {
    let mut blocks = Vec::new();
    let last = turns.len().saturating_sub(1);
    let asked: Vec<String> = turns.iter().map(|(q, _)| q.clone()).collect();
    for (i, (q, st)) in turns.iter().enumerate() {
        if i == last && st.running {
            let preview = json!({"type": "text", "stream_id": st.stream, "initial": st.partial,
                                 "question": q, "blocks_before": blocks});
            return (preview, "Answering…".to_string(), None);
        }
        if let (true, true, Some(a)) = (ui4, i == last, &st.answer) {
            let suggestions = ui4::suggestions(&st.citations, &asked);
            if !suggestions.is_empty() {
                let stream = shown_stream(q, st);
                let preview = json!({"type": "text", "stream_id": stream, "initial": a,
                                     "question": q, "blocks_before": blocks});
                let mut parts = json!({"stream_id": stream, "replace": a,
                                       "sources": source_items(&st.citations, today),
                                       "suggestions": suggestions, "done": true});
                if let Some(ms) = st.elapsed_ms {
                    parts["finish"] = json!({"elapsed_ms": ms});
                    if let Some(m) = &st.model {
                        parts["finish"]["model"] = json!(m);
                    }
                }
                return (preview, answered_status(st), Some(parts));
            }
        }
        blocks.push(b::turn(q));
        match (&st.answer, &st.error) {
            (Some(a), _) => blocks.extend(answer_blocks(a, &st.citations, today)),
            (None, Some(e)) => blocks.push(b::callout(
                "danger",
                None,
                &format!("Couldn't answer: {e}. Ctrl+R asks again."),
            )),
            _ => {}
        }
    }
    let status = match turns.last().map(|(_, s)| s) {
        Some(s) if s.answer.is_some() => answered_status(s),
        Some(s) if s.error.is_some() => {
            format!("Couldn't answer: {}", s.error.clone().unwrap_or_default())
        }
        _ => String::new(),
    };
    let preview = json!({"type": "markdown", "markdown": b::plain(&blocks), "blocks": blocks});
    (preview, status, None)
}

/// "Answered in 4.2 s · 3 sources · model".
fn answered_status(s: &AskState) -> String {
    let mut parts = Vec::new();
    if let Some(ms) = s.elapsed_ms {
        parts.push(format!("Answered in {}", seconds(ms)));
    } else {
        parts.push("Answered".to_string());
    }
    parts.push(match s.citations.len() {
        1 => "1 source".to_string(),
        n => format!("{n} sources"),
    });
    parts.extend(s.model.clone());
    parts.join(" · ")
}

impl Ext {
    pub(super) fn send_detail(
        &self,
        session: u64,
        preview: Value,
        actions: Vec<Value>,
        status: &str,
        clear: bool,
    ) {
        let mut m = json!({"view_session": session, "preview": preview, "actions": actions, "status": status});
        if clear {
            m["clear_query"] = json!(true);
        }
        let _ = self.panel.send("ext_view_detail", m);
    }

    /// `ext_push`: Katniss opens this extension's view `view_id` on top of the view `session` (Esc comes back).
    pub(super) fn push(&self, session: Option<u64>, view_id: &str, params: Value) {
        let mut m = json!({"view_id": view_id, "params": params});
        if let Some(s) = session {
            m["view_session"] = json!(s);
        }
        let _ = self.panel.send("ext_push", m);
    }

    /// An Island activity, its icon a Lucide name for protocol v5 and the old glyph for an older Katniss.
    pub(super) fn island_post(&self, mut a: Value) {
        if !self.v5 {
            let old = legacy_island_icon(a["icon"].as_str().unwrap_or(""));
            a["icon"] = json!(old);
        }
        let _ = self.panel.send("island_post", json!({"activity": a}));
    }

    /// A row action that pushes a view came back as an action (a Katniss that doesn't push by itself): push it from
    /// here. True when it was one.
    pub(super) fn push_instead(&self, row_id: &str, action: &str, view: Option<u64>) -> bool {
        if let Some(q) = row_id.strip_prefix("ask|") {
            if matches!(action, "ask" | "follow-up") {
                self.push(
                    view,
                    "answer",
                    json!({"question": q, "follow_up": action == "follow-up"}),
                );
                return true;
            }
        }
        if let (Some(id), "show") = (row_id.strip_prefix("h|"), action) {
            self.push(
                view,
                "answer",
                json!({"history": id.parse::<i64>().unwrap_or(-1)}),
            );
            return true;
        }
        if let (Some(id), "ai") = (row_id.strip_prefix("t|"), action) {
            self.push(view, "change", json!({"kind": "todo", "id": id}));
            return true;
        }
        if let (Some(id), "read") = (row_id.strip_prefix("mt|"), action) {
            self.push(view, "meeting", json!({"id": id}));
            return true;
        }
        if let (Some((kind, id)), "read") = (parse_entity_row(row_id), action) {
            let (v, params) = detail_target(kind, id);
            self.push(view, v, params);
            return true;
        }
        false
    }

    /// Answers `ext_view_open` / `ext_view_query` of a reading view.
    pub(super) fn detail_view(self: &Arc<Self>, session: u64, gen: u64) {
        let Some((view, text, params)) = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .filter(|v| v.gen == gen)
            .map(|v| (v.view.clone(), v.text.clone(), v.params.clone()))
        else {
            return;
        };
        match view.as_str() {
            "answer" => {
                let run = self.answer_open(session, &params);
                self.answer_detail(session, false);
                if let Some((q, stream, history)) = run {
                    self.stream_ask(&q, &stream, history);
                }
            }
            "meeting" => {
                let _loading = self.loading(Some(session));
                self.meeting_detail(session, gen, &params, &text)
            }
            "item" => {
                let _loading = self.loading(Some(session));
                self.item_detail(session, &params)
            }
            "change" => self.change_view(session, &params),
            "conversation" => self.conversation_detail(session, &params, &text),
            _ => {}
        }
    }

    /// A reading view's own action (`row_id: ""`).
    pub(super) fn detail_action(self: &Arc<Self>, session: u64, action: &str, query: &str) {
        let Some((view, params)) = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .map(|v| (v.view.clone(), v.params.clone()))
        else {
            return;
        };
        match view.as_str() {
            "answer" => self.answer_action(session, action, query),
            "change" => self.change_action(session, action, query),
            "conversation" => self.conversation_action(session, action, query),
            "meeting" => {
                let id = params["id"].as_str().unwrap_or("").to_string();
                if action == "review" {
                    self.push(Some(session), "meetings", json!({"review": id}));
                } else {
                    self.meeting_action(&id, action, None);
                }
            }
            "item" => {
                let (kind, id) = (
                    params["kind"].as_str().unwrap_or(""),
                    params["id"].as_str().unwrap_or(""),
                );
                if kind == "standup" {
                    if action == "copy" {
                        match self.standup_of(id) {
                            Some(s) if self.copy(&s) => self.toast("Standup copied"),
                            _ => self.toast("Nothing to copy"),
                        }
                    }
                } else {
                    self.entity_action(kind, id, action);
                }
            }
            _ => {}
        }
    }

    // ---- Ask

    /// The first time an answer view opens: its conversation from the params (a question to ask, or an earlier
    /// answer). Returns what to stream once the view shows it: `(question, stream, history)`.
    fn answer_open(
        self: &Arc<Self>,
        session: u64,
        params: &Value,
    ) -> Option<(String, String, Vec<Value>)> {
        let fresh = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .is_some_and(|v| v.turns.is_empty());
        if !fresh {
            return None;
        }
        let set_turns = |q: &str| {
            if let Some(v) = self
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&session)
            {
                v.turns = vec![q.to_string()];
            }
        };
        if let Some(h) = params["history"]
            .as_i64()
            .or_else(|| params["history"].as_str().and_then(|s| s.parse().ok()))
        {
            // An earlier answer, with the sources stored with it: nothing is asked.
            let v = self.dcall("ask_history", json!({"limit": 200})).ok()?;
            let it = v["items"].as_array()?.iter().find(|i| i["ask"] == h)?;
            let q = it["question"].as_str().unwrap_or("").to_string();
            {
                let mut g = self.asks.lock().unwrap_or_else(|e| e.into_inner());
                let st = g.entry(q.clone()).or_default();
                if !st.running {
                    st.answer = Some(it["answer"].as_str().unwrap_or("").to_string());
                    st.citations = it["citations"].as_array().cloned().unwrap_or_default();
                    st.error = None;
                    st.elapsed_ms = None;
                    st.model = None;
                }
            }
            set_turns(&q);
            return None;
        }
        let q = params["question"].as_str()?.trim().to_string();
        if q.is_empty() {
            return None;
        }
        set_turns(&q);
        // Asked before in this session: its answer shows (Ctrl+R asks again); nothing is asked twice by opening it.
        let st = self.ask_state(&q);
        if st.running || st.answer.is_some() {
            return None;
        }
        let history = self.chain_history(params["follow_up"] == json!(true));
        let stream = self.begin_ask(&q)?;
        Some((q, stream, history))
    }

    pub(super) fn answer_detail(&self, session: u64, clear: bool) {
        let turns = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .map(|v| v.turns.clone())
            .unwrap_or_default();
        if turns.is_empty() {
            let p = json!({"type": "markdown", "markdown": "That question is gone.",
                           "blocks": [b::callout("neutral", None, "That question is gone.")]});
            self.send_detail(session, p, Vec::new(), "", clear);
            return;
        }
        let states: Vec<(String, AskState)> = turns
            .iter()
            .map(|q| (q.clone(), self.ask_state(q)))
            .collect();
        let (preview, status, finish) = answer_view(&states, &self.today_key(), self.ui4);
        self.send_detail(session, preview, answer_actions(), &status, clear);
        // The finished answer's parts (its sources, suggestions and finish) on the stream it is drawn as, once per view
        // and stream: redrawn with the same stream, the panel keeps what it has.
        if let Some(parts) = finish {
            let stream = parts["stream_id"].as_str().unwrap_or("").to_string();
            let fresh = self
                .views
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&session)
                .is_some_and(|v| v.parts_sent.replace(stream.clone()) != Some(stream));
            if fresh {
                let _ = self.panel.send("ext_text", parts);
            }
        }
    }

    /// Every answer view whose conversation has `q` draws it again (its answer arrived).
    pub(super) fn refresh_answer_views(&self, q: &str) {
        let sessions: Vec<u64> = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, v)| v.view == "answer" && v.turns.iter().any(|t| t == q))
            .map(|(n, _)| *n)
            .collect();
        for n in sessions {
            self.answer_detail(n, false);
        }
    }

    /// The last (up to three) answered turns of a conversation before turn `upto`, as the daemon's `history`.
    fn turn_history(&self, turns: &[String], upto: usize) -> Vec<Value> {
        let mut h: Vec<Value> = turns[..upto.min(turns.len())]
            .iter()
            .filter_map(|q| {
                let a = self.ask_state(q).answer?;
                (!a.starts_with("I couldn't find")).then(|| json!({"q": q, "a": a}))
            })
            .collect();
        let drop = h.len().saturating_sub(3);
        h.drain(..drop);
        h
    }

    fn answer_action(self: &Arc<Self>, session: u64, action: &str, query: &str) {
        let turns = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .map(|v| v.turns.clone())
            .unwrap_or_default();
        let last = turns.last().cloned().unwrap_or_default();
        let last_answered = turns
            .iter()
            .rev()
            .map(|q| (q.clone(), self.ask_state(q)))
            .find(|(_, s)| s.answer.is_some());
        match action {
            "follow-up" | "again" => {
                let (q, history) = if action == "again" {
                    (
                        last.clone(),
                        self.turn_history(&turns, turns.len().saturating_sub(1)),
                    )
                } else if query.is_empty() {
                    self.toast("Type a follow-up in the field, then press ↵");
                    return;
                } else {
                    (query.to_string(), self.turn_history(&turns, turns.len()))
                };
                if q.is_empty() {
                    return;
                }
                if action == "follow-up" {
                    if let Some(v) = self
                        .views
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get_mut(&session)
                    {
                        // A question asked again moves to the end of the conversation.
                        v.turns.retain(|t| *t != q);
                        v.turns.push(q.clone());
                    }
                }
                let stream = self.begin_ask(&q);
                self.answer_detail(session, action == "follow-up");
                if let Some(stream) = stream {
                    self.stream_ask(&q, &stream, history);
                }
            }
            "copy" => match last_answered.and_then(|(_, s)| s.answer) {
                Some(a) if self.copy(&a) => self.toast("Answer copied"),
                _ => self.toast("Nothing to copy yet"),
            },
            "copy-md" => match last_answered {
                Some((q, s)) => {
                    let md = format!(
                        "## {q}\n\n{}",
                        answer_markdown(
                            s.answer.as_deref().unwrap_or(""),
                            &s.citations,
                            &self.today_key()
                        )
                    );
                    if self.copy(&md) {
                        self.toast("Answer and sources copied as Markdown");
                    }
                }
                None => self.toast("Nothing to copy yet"),
            },
            a if a.starts_with("source:") => {
                let n: u64 = a["source:".len()..].parse().unwrap_or(0);
                // The sources shown last: the newest turn that has any.
                let cite = turns.iter().rev().find_map(|q| {
                    self.ask_state(q)
                        .citations
                        .iter()
                        .find(|c| c["n"].as_u64() == Some(n))
                        .cloned()
                });
                let Some(c) = cite else {
                    self.toast(&format!("This answer has no source {n}"));
                    return;
                };
                let (kind, id) = (
                    c["kind"].as_str().unwrap_or(""),
                    c["id"].as_str().unwrap_or(""),
                );
                if let Some(note) = c["note"].as_str() {
                    self.open_note(note);
                } else if let Some(u) = self
                    .dcall("entity_get", json!({"kind": kind, "entity": id}))
                    .ok()
                    .and_then(|v| v["url"].as_str().map(str::to_string))
                {
                    self.open_url(&u);
                } else {
                    let (view, params) = detail_target(kind, id);
                    self.push(Some(session), view, params);
                }
            }
            // A follow-up chip (`ext-ui-4`): the same list the answer shows, made again from its sources.
            a if a.starts_with("suggest:") => {
                let i: usize = a["suggest:".len()..].parse().unwrap_or(usize::MAX);
                let pick = turns
                    .last()
                    .map(|q| self.ask_state(q))
                    .filter(|s| s.answer.is_some())
                    .and_then(|s| ui4::suggestions(&s.citations, &turns).get(i).cloned());
                match pick {
                    Some(q) => self.answer_action(session, "follow-up", &q),
                    None => self.toast("That suggestion is gone: type a follow-up instead"),
                }
            }
            _ => {}
        }
    }

    /// The Ask row's preview: what ↵ does, and the notes it will read.
    pub(super) fn ask_row_preview(&self, q: &str) -> Value {
        let today = self.today_key();
        let hits: Vec<Value> = self
            .dcall("search", json!({"query": q, "limit": 8}))
            .ok()
            .and_then(|v| v["hits"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let mut c = h.clone();
                c["n"] = json!(i + 1);
                c
            })
            .collect();
        let say = "↵ asks Claude with the notes below. Uses your Claude subscription.";
        let mut blocks = vec![b::callout("info", None, say)];
        let items = source_items(&hits, &today);
        if items.is_empty() {
            blocks.push(b::paragraph(
                "Nothing in your work matches these words yet: Claude is asked with the newest work instead.",
            ));
        } else {
            blocks.push(b::heading_block(3, "These notes will be read"));
            blocks.push(b::sources(items));
        }
        json!({"type": "markdown", "title": q, "markdown": b::plain(&blocks), "blocks": blocks})
    }

    // ---- Meetings and Memory

    fn meeting_detail(&self, session: u64, gen: u64, params: &Value, query: &str) {
        let id = params["id"].as_str().unwrap_or("");
        let (preview, actions, status) = match self.dcall("meeting_get", json!({"meeting": id})) {
            Ok(v) => {
                let (p, s) = crate::panel_meetings::meeting_detail(&v, query);
                (p, crate::panel_meetings::detail_actions(&v["meeting"]), s)
            }
            Err(e) => (
                json!({"type": "markdown", "markdown": format!("Can't read this meeting: {e}"),
                       "blocks": [b::callout("danger", None, &format!("Can't read this meeting: {e}"))]}),
                Vec::new(),
                String::new(),
            ),
        };
        // A newer keystroke in the filter replaced this one.
        let still = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&session)
            .is_some_and(|v| v.gen == gen);
        if still {
            self.send_detail(session, preview, actions, &status, false);
        }
    }

    fn standup_of(&self, day: &str) -> Option<String> {
        self.dcall("days_list", json!({"limit": 60}))
            .ok()?
            .get("days")?
            .as_array()?
            .iter()
            .find(|d| d["day"] == day)
            .and_then(|d| d["standup"].as_str().map(str::to_string))
            .filter(|s| !s.trim().is_empty())
    }

    /// A Memory item read in full: a feature, session, PR, Daybook, todo or a day's standup.
    fn item_detail(&self, session: u64, params: &Value) {
        let (kind, id) = (
            params["kind"].as_str().unwrap_or(""),
            params["id"].as_str().unwrap_or(""),
        );
        let today = self.today_key();
        if kind == "standup" {
            let md = self
                .standup_of(id)
                .unwrap_or_else(|| "This day has no standup yet.".into());
            let p = json!({"type": "markdown", "title": format!("Standup · {}", day_label(id, &today)),
                           "markdown": md});
            let actions =
                vec![json!({"id": "copy", "label": "Copy the standup", "keys": "ctrl+shift+c"})];
            self.send_detail(session, detail_of(&p), actions, "", false);
            return;
        }
        let p = self.entity_preview(kind, id);
        let mut actions = Vec::new();
        if let Ok(v) = self.dcall("entity_get", json!({"kind": kind, "entity": id})) {
            let note = v["note"].is_string();
            if note {
                actions
                    .push(json!({"id": "open", "label": "Open in Obsidian", "keys": "ctrl+enter"}));
            }
            if v["url"].is_string() {
                let id = if kind == "commit" {
                    "open-commit"
                } else {
                    "open-pr"
                };
                let mut a = json!({"id": id, "label": "Open on GitHub"});
                if !note {
                    a["keys"] = json!("ctrl+enter");
                }
                actions.push(a);
            }
            if note {
                actions.push(json!({"id": "copy-link", "label": "Copy Obsidian link", "keys": "ctrl+shift+c"}));
            }
        }
        if kind == "todo" {
            actions.push(
                json!({"id": "copy-title", "label": "Copy the todo", "keys": "ctrl+shift+c"}),
            );
        }
        let mut detail = detail_of(&p);
        // A Daybook opens with the timeline of its day, then its sections (`ext-ui-4`).
        if let Some(t) = (self.ui4 && kind == "day")
            .then(|| self.day_timeline(id))
            .flatten()
        {
            if let Some(blocks) = detail["blocks"].as_array_mut() {
                blocks.insert(0, t);
            }
        }
        self.send_detail(session, detail, actions, "", false);
    }

    /// One page of Memory: newest first, `PAGE` at a time, a last row that shows the next page and a first row
    /// back to the newest; counts on the scope chips.
    pub(super) fn memory_rows(&self, text: &str, chip: &str, page: u64) -> anyhow::Result<ViewOut> {
        let kind = if chip.is_empty() { "all" } else { chip };
        let v = self.dcall(
            "memory_list",
            json!({"kind": kind, "text": text, "limit": PAGE, "offset": page * PAGE}),
        )?;
        let today = v["today"].as_str().unwrap_or("").to_string();
        let mut rows = Vec::new();
        if page > 0 {
            rows.push(page_row("first", "Back to the newest", "Newer"));
        }
        let items = v["items"].as_array().cloned().unwrap_or_default();
        for it in &items {
            // The Daybooks scope: a row per day titled with it, under its week. Elsewhere a Daybook is titled
            // "Daybook" under the header of its day, its summary's first sentence below.
            if kind == "day" {
                rows.push(daybook_row(it, &today, self.v5));
                continue;
            }
            rows.push(if self.v5 {
                entity_row_v5("m", it, &today, true)
            } else {
                entity_row("m", it, &today, true)
            });
        }
        let more = v["more"] == json!(true);
        if more {
            rows.push(page_row("next", &format!("Show the next {PAGE}"), "Older"));
        }
        let n = items.len() as u64;
        let total = v["counts"][kind].as_u64().unwrap_or(n);
        let status = if page == 0 && !more {
            format!("{n} items")
        } else {
            let from = page * PAGE + 1;
            format!("{from}–{} of {total}", from + n.saturating_sub(1))
        };
        Ok((rows, status, v.get("counts").cloned()))
    }

    /// `mpage|next` / `mpage|first`: Memory shows another page.
    pub(super) fn memory_page(self: &Arc<Self>, view: Option<u64>, which: &str) {
        let Some(session) = view else { return };
        let gen = self.gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(v) = self
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&session)
        {
            v.page = if which == "next" { v.page + 1 } else { 0 };
            v.gen = gen;
        }
        self.push_view(session, gen, false);
    }

    // ---- Commands and their toasts

    /// A toast that a later one with the same `id` replaces in place (progress → success). The contract calls the field
    /// `id`, but an op's `id` is the request envelope's (each request has its own), so it travels as `toast_id`.
    pub(super) fn toast_with(
        &self,
        id: &str,
        style: &str,
        text: &str,
        action: Option<Value>,
        ttl_ms: u64,
    ) {
        let mut t = json!({"toast_id": id, "style": style, "text": text, "ttl_ms": ttl_ms});
        if let Some(a) = action {
            t["action"] = a;
        }
        let _ = self.panel.send("ext_toast", t);
    }

    /// Close the day: a progress toast while the Daybook is written, replaced by "Daybook written" with a button that
    /// opens it (or by a failure).
    pub(super) fn close_day_v5(self: &Arc<Self>) {
        let asked = now_secs();
        let day = match self.dcall("day_close", json!({})) {
            Ok(v) => v["day"].as_str().unwrap_or("").to_string(),
            Err(e) => {
                self.toast_with(
                    "close-day",
                    "failure",
                    &format!("Can't close the day: {e}"),
                    None,
                    6000,
                );
                return;
            }
        };
        self.toast_with(
            "close-day",
            "progress",
            "Writing today's Daybook…",
            None,
            600_000,
        );
        let me = self.clone();
        std::thread::spawn(move || {
            // The Daybook job runs within seconds to minutes; it is done when its day says it was written after the ask.
            for _ in 0..200 {
                std::thread::sleep(Duration::from_secs(3));
                let written = me
                    .dcall("days_list", json!({"limit": 3}))
                    .ok()
                    .and_then(|v| {
                        v["days"]
                            .as_array()?
                            .iter()
                            .find(|d| d["day"] == day.as_str())
                            .cloned()
                    })
                    .is_some_and(|d| {
                        ["closed_at", "amended_at", "draft_at"]
                            .iter()
                            .filter_map(|k| d[*k].as_i64())
                            .any(|t| t >= asked)
                    });
                if written {
                    me.toast_with(
                        "close-day",
                        "success",
                        "Daybook written",
                        Some(json!({"id": format!("open-day:{day}"), "label": "Open it"})),
                        10_000,
                    );
                    return;
                }
            }
            me.toast_with(
                "close-day",
                "neutral",
                "Still writing the Daybook: it appears in Memory and Obsidian when it's done",
                None,
                6000,
            );
        });
    }

    /// Copy standup: the newest standup to the clipboard, and a toast whose "Show" opens it.
    pub(super) fn copy_standup_v5(&self) {
        let days = match self.dcall("days_list", json!({})) {
            Ok(v) => v,
            Err(e) => {
                self.toast_with(
                    "standup",
                    "failure",
                    &format!("Katniss isn't answering: {e}"),
                    None,
                    6000,
                );
                return;
            }
        };
        let found = days["days"].as_array().into_iter().flatten().find_map(|d| {
            let s = d["standup"].as_str().filter(|s| !s.is_empty())?;
            Some((d["day"].as_str().unwrap_or("").to_string(), s.to_string()))
        });
        match found {
            Some((day, s)) if self.copy(&s) => self.toast_with(
                "standup",
                "success",
                "Standup copied",
                Some(json!({"id": format!("show-standup:{day}"), "label": "Show"})),
                8000,
            ),
            Some(_) => self.toast_with(
                "standup",
                "failure",
                "Can't copy: wl-copy isn't available",
                None,
                6000,
            ),
            None => self.toast_with(
                "standup",
                "neutral",
                "No standup yet: a day gets one when its Daybook is written",
                None,
                6000,
            ),
        }
    }

    /// A toast's button other than Undo: open the Daybook or the standup it is about.
    pub(super) fn toast_open(&self, action: &str, view: Option<u64>) {
        if let Some(day) = action.strip_prefix("open-day:") {
            self.push(view, "item", json!({"kind": "day", "id": day}));
        } else if let Some(day) = action.strip_prefix("show-standup:") {
            self.push(view, "item", json!({"kind": "standup", "id": day}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered(a: &str, cites: Vec<Value>) -> AskState {
        AskState {
            answer: Some(a.into()),
            citations: cites,
            elapsed_ms: Some(4200),
            model: Some("claude-sonnet".into()),
            ..AskState::default()
        }
    }

    #[test]
    fn a_conversation_is_turns_with_answers_and_sources_and_the_running_turn_streams() {
        let c = json!({"n": 1, "kind": "session", "id": "claude:s1", "title": "Mandate retry flow",
                       "project": "ledger", "day": "2026-11-24", "note": "Katniss/s.md"});
        let first = answered("You built it **on Monday** [1].", vec![c.clone()]);
        let (p, status, parts) =
            answer_view(&[("when?".into(), first.clone())], "2026-11-25", false);
        assert!(parts.is_none(), "without ext-ui-4 no stream parts follow");
        assert_eq!(p["type"], "markdown");
        let blocks = p["blocks"].as_array().unwrap();
        assert_eq!(blocks[0], json!({"type": "turn", "question": "when?"}));
        assert_eq!(
            blocks[1]["html"],
            "You built it <b>on Monday</b> <cite>1</cite>."
        );
        assert_eq!(
            blocks[2],
            json!({"type": "sources", "items": [{"n": 1, "title": "Mandate retry flow",
                   "meta": "Session · ledger · Yesterday", "kind": "session", "target": "Katniss/s.md"}]})
        );
        assert_eq!(status, "Answered in 4.2 s · 1 source · claude-sonnet");

        let running = AskState {
            running: true,
            stream: "ask-x-1".into(),
            partial: "So far".into(),
            ..AskState::default()
        };
        let (p, status, _) = answer_view(
            &[("when?".into(), first), ("and why?".into(), running)],
            "2026-11-25",
            false,
        );
        assert_eq!(
            (
                p["type"].clone(),
                p["stream_id"].clone(),
                p["question"].clone(),
                p["initial"].clone()
            ),
            (
                json!("text"),
                json!("ask-x-1"),
                json!("and why?"),
                json!("So far")
            )
        );
        assert_eq!(
            p["blocks_before"][0]["type"], "turn",
            "earlier turns stay above"
        );
        assert_eq!(status, "Answering…");

        let failed = AskState {
            error: Some("Claude is rate limited until 15:40".into()),
            ..AskState::default()
        };
        let (p, status, _) = answer_view(&[("q".into(), failed.clone())], "2026-11-25", true);
        assert_eq!(p["blocks"][1]["tone"], "danger");
        assert_eq!(
            status,
            "Couldn't answer: Claude is rate limited until 15:40"
        );
    }

    #[test]
    fn with_ext_ui_4_an_answer_with_sources_stays_a_finished_stream_with_its_suggestions() {
        let f = json!({"n": 1, "kind": "feature", "id": "f1", "title": "PayCo mandates", "project": "ledger",
                       "day": "2026-11-24"});
        let s = json!({"n": 2, "kind": "session", "id": "claude:s1", "title": "Mandate retry flow",
                       "project": "ledger", "day": "2026-11-24", "note": "Katniss/s.md"});
        let mut first = answered("Earlier [1].", vec![f.clone()]);
        first.stream = "ask-a-1".into();
        let mut second = answered("Mandates retry [1][2].", vec![f, s]);
        second.stream = "ask-b-2".into();
        let turns = [
            ("what is it?".to_string(), first),
            ("when did it ship?".to_string(), second.clone()),
        ];
        let (p, status, parts) = answer_view(&turns, "2026-11-25", true);
        assert_eq!(
            (
                p["type"].clone(),
                p["stream_id"].clone(),
                p["question"].clone(),
                p["initial"].clone()
            ),
            (
                json!("text"),
                json!("ask-b-2"),
                json!("when did it ship?"),
                json!("Mandates retry [1][2].")
            ),
            "the last answer is drawn on the stream it came on"
        );
        assert_eq!(
            p["blocks_before"][0],
            json!({"type": "turn", "question": "what is it?"})
        );
        assert_eq!(status, "Answered in 4.2 s · 2 sources · claude-sonnet");
        let parts = parts.expect("its parts follow");
        assert_eq!(parts["stream_id"], "ask-b-2");
        assert_eq!(parts["replace"], "Mandates retry [1][2].");
        assert_eq!(parts["sources"].as_array().unwrap().len(), 2);
        assert_eq!(
            parts["suggestions"],
            json!([
                "What's the status of PayCo mandates?",
                "What did I do on ledger this week?"
            ])
        );
        assert_eq!(
            parts["finish"],
            json!({"elapsed_ms": 4200, "model": "claude-sonnet"})
        );
        assert_eq!(parts["done"], true);
        // Drawn again: the same stream, so the panel keeps what it has.
        assert_eq!(answer_view(&turns, "2026-11-25", true).2, Some(parts));
        // Without ext-ui-4 the same conversation is blocks, as before.
        let (p, _, parts) = answer_view(&turns, "2026-11-25", false);
        assert_eq!(p["type"], "markdown");
        assert!(parts.is_none());
        // An answer without sources has nothing to suggest: blocks, saying it cites nothing.
        let bare = answered("Probably Monday.", vec![]);
        let (p, _, parts) = answer_view(&[("q".into(), bare)], "2026-11-25", true);
        assert_eq!(p["type"], "markdown");
        assert!(parts.is_none());
        // An earlier answer reopened (no stream of its own) is named after its question, and has no finish time.
        let mut past = second;
        past.stream = String::new();
        past.elapsed_ms = None;
        let (p, status, parts) = answer_view(&[("old one?".into(), past)], "2026-11-25", true);
        let parts = parts.unwrap();
        assert!(p["stream_id"].as_str().unwrap().starts_with("ask-done-"));
        assert_eq!(parts["stream_id"], p["stream_id"]);
        assert!(parts["finish"].is_null() && parts["done"] == true);
        assert_eq!(status, "Answered · 2 sources · claude-sonnet");
    }

    #[test]
    fn an_answer_that_cites_nothing_says_so() {
        let b = answer_blocks("I couldn't find this in your history.", &[], "2026-11-25");
        assert_eq!(
            b,
            vec![crate::panel_blocks::callout(
                "neutral",
                None,
                "Nothing in your history mentions this."
            )]
        );
        let b = answer_blocks("Probably on Monday.", &[], "2026-11-25");
        assert_eq!(b[1]["tone"], "neutral");
    }

    #[test]
    fn a_preview_as_a_detail_has_its_properties_as_a_block_first() {
        let p = json!({"type": "markdown", "title": "PayCo mandates", "subtitle": "ledger",
                       "properties": [{"label": "Status", "value": "active", "tone": "accent"}],
                       "markdown": "## Summary\n\n- [[Katniss/Sessions/x.md|a session]]"});
        let d = detail_of(&p);
        assert_eq!(d["title"], "PayCo mandates");
        assert_eq!(d["blocks"][0]["type"], "properties");
        assert_eq!(d["blocks"][1]["html"], "Summary");
        assert_eq!(
            d["blocks"][2]["items"][0]["html"],
            "<a href=\"obsidian-wiki:Katniss/Sessions/x.md\">a session</a>"
        );
        assert!(d["properties"].is_null());
    }

    #[test]
    fn memory_pages_say_what_enter_does() {
        assert!(page_row_preview("mpage|next").unwrap()["markdown"]
            .as_str()
            .unwrap()
            .contains(&PAGE.to_string()));
        assert!(page_row_preview("m|pr|x").is_none());
        let r = page_row("next", "Show the next 198", "Older");
        assert_eq!(r["actions"][0]["keys"], "enter");
    }
}
