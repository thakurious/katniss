//! The phone's event stream: the console's, translated (A33.5). The engine says "something changed in conversation C"
//! (`assistant::engine::subscribe`); this takes a read-only copy of that turn (`assistant::phone_view`), compares it with
//! what the phone was last sent, and sends the difference as the phone's events (`topic`, `turn`, `step`, `say`, `card`,
//! `preview`, `receipt`, `error`, `end`, `attention`) and `pending` (a preview that was answered, anywhere, once). Because
//! it compares whole turns it needs no hook at each of the engine's emit sites, and a turn still in the session's own
//! conversation (its topic not yet chosen) shows nothing until it moves into its topic. Redaction (§1.6) is applied to
//! every event before it leaves.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{json, Value};

use super::{notify, view};
use crate::assistant::phone_view as pv;
use crate::state::{now, Daemon};

#[derive(Default)]
struct Sent {
    topic: i64,
    heard: bool,
    steps: Vec<(String, bool)>,
    say: String,
    said_done: bool,
    card: String,
    previews: HashSet<String>,
    receipts: usize,
    error: bool,
    ended: bool,
}

#[derive(Default)]
struct Translator {
    turns: HashMap<String, Sent>,
    topics: HashMap<i64, String>,
    attention: HashSet<String>,
}

fn topic_title(d: &Daemon, conv: i64) -> String {
    d.db()
        .query_row(
            "SELECT title FROM assistant_topics WHERE conversation = ?1",
            [conv],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_else(|_| "Conversation".into())
}

impl Translator {
    /// The events that bring the phone up to date with one turn.
    fn turn(&mut self, d: &Daemon, t: &pv::PhoneTurn) -> Vec<(&'static str, Value)> {
        let mut out: Vec<(&'static str, Value)> = Vec::new();
        if t.staging {
            return out;
        }
        let ev = |kind: &str, topic: i64, extra: Value| {
            let mut v = json!({"kind": kind, "topic": topic, "turn": t.tag});
            if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
                for (k, x) in e {
                    o.insert(k.clone(), x.clone());
                }
            }
            ("assistant", v)
        };
        let title = topic_title(d, t.conv);
        if self.topics.get(&t.conv) != Some(&title) {
            self.topics.insert(t.conv, title.clone());
            out.push((
                "assistant",
                json!({"kind": "topic", "topic": {"id": t.conv, "title": title}}),
            ));
        }
        if matches!(t.source.as_str(), "voice" | "typed") {
            // The person is at the laptop (A33.7: no push while they are using her console).
            notify::note_laptop_touch();
        }
        let s = self.turns.entry(t.tag.clone()).or_default();
        if s.topic != t.conv {
            // The turn moved into its topic: the phone is told again where it lives (it moves the card).
            s.topic = t.conv;
            s.heard = false;
        }
        if !s.heard {
            s.heard = true;
            out.push(ev(
                "turn",
                t.conv,
                json!({"heard": t.heard, "source": t.source}),
            ));
        }
        let ended = matches!(t.state, "done" | "error" | "asking" | "confirm");
        for (n, text) in t.steps.iter().enumerate() {
            let done = ended || n + 1 < t.steps.len();
            let now_step = (text.clone(), done);
            if s.steps.get(n) != Some(&now_step) {
                if n < s.steps.len() {
                    s.steps[n] = now_step;
                } else {
                    s.steps.push(now_step);
                }
                out.push(ev(
                    "step",
                    t.conv,
                    json!({"n": n, "text": text, "done": done}),
                ));
            }
        }
        let say = view::said_of(t);
        let said_done = ended && !say.is_empty();
        if !say.is_empty() && (s.say != say || s.said_done != said_done) {
            s.say = say.clone();
            s.said_done = said_done;
            out.push(ev("say", t.conv, json!({"text": say, "done": said_done})));
        }
        let blocks = view::blocks_for(t);
        let card = serde_json::to_string(&blocks).unwrap_or_default();
        if !blocks.is_empty() && s.card != card {
            s.card = card;
            out.push(ev("card", t.conv, json!({"blocks": blocks})));
        }
        let now_previews: HashSet<String> = t.proposals.iter().map(pv::preview_id).collect();
        for pr in &t.proposals {
            let id = pv::preview_id(pr);
            if s.previews.insert(id.clone()) {
                if let Some(p) = preview_of(d, &id, pr) {
                    out.push(ev(
                        "preview",
                        t.conv,
                        json!({"preview": p, "source": t.source}),
                    ));
                }
            }
        }
        for gone in s
            .previews
            .clone()
            .into_iter()
            .filter(|p| !now_previews.contains(p))
        {
            s.previews.remove(&gone);
            out.push(("pending", json!({"id": gone, "state": "answered"})));
        }
        while s.receipts < t.did.len() {
            let text = &t.did[s.receipts];
            out.push(ev(
                "receipt",
                t.conv,
                json!({"receipt": super::view::receipt(&t.tag, s.receipts, text, t.did_undo.get(s.receipts).and_then(Option::as_deref))}),
            ));
            s.receipts += 1;
        }
        if let Some((code, message)) = &t.error {
            if !s.error {
                s.error = true;
                out.push(ev(
                    "error",
                    t.conv,
                    json!({"error": {"code": code, "message": message}}),
                ));
            }
        }
        if matches!(t.state, "done" | "error") && !s.ended {
            s.ended = true;
            out.push(ev("end", t.conv, json!({})));
        }
        out
    }

    fn attention(&mut self, d: &Arc<Daemon>) -> Vec<(&'static str, Value)> {
        let items = view::attention(d);
        let mut out = Vec::new();
        let now_ids: HashSet<String> = items
            .iter()
            .filter_map(|a| a["id"].as_str().map(str::to_string))
            .collect();
        // Oldest first: two items that appeared together reach the phone in the order they happened.
        for a in items.iter().rev() {
            let id = a["id"].as_str().unwrap_or("").to_string();
            if self.attention.insert(id) {
                out.push(("assistant", json!({"kind": "attention", "item": a})));
            }
        }
        for gone in self
            .attention
            .clone()
            .into_iter()
            .filter(|i| !now_ids.contains(i))
        {
            self.attention.remove(&gone);
            out.push(("pending", json!({"id": gone, "state": "answered"})));
        }
        out
    }
}

fn preview_of(d: &Daemon, id: &str, pr: &pv::Proposal) -> Option<Value> {
    match pr {
        pv::Proposal::Pending { action, .. } => katniss_core::integrations::get(&d.db(), *action)
            .ok()
            .map(|a| view::pending_preview(&a)),
        pv::Proposal::Held { question, .. } => {
            let op = pv::op_of(d, pr);
            Some(view::preview(
                id,
                &op,
                katniss_core::phone::Verdict::Tap,
                question,
                question,
                None,
            ))
        }
        pv::Proposal::Arm { title, .. } => Some(view::preview(
            id,
            "task_watch",
            katniss_core::phone::Verdict::Tap,
            title,
            title,
            None,
        )),
    }
}

/// Follows the console's stream for good (a thread).
pub fn start(d: Arc<Daemon>) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    crate::assistant::engine::subscribe(&tx);
    std::thread::Builder::new()
        .name("phone-events".into())
        .spawn(move || {
            let mut tr = Translator::default();
            while let Some(e) = rx.blocking_recv() {
                if e["event"] != "assistant" {
                    continue;
                }
                let mut out = Vec::new();
                if e["kind"] == "attention" {
                    out.extend(tr.attention(&d));
                } else if let Some(conv) = e["conversation"].as_i64().filter(|c| *c != 0) {
                    if let Some(t) = pv::turn_of(conv) {
                        out.extend(tr.turn(&d, &t));
                    }
                }
                for (name, mut data) in out {
                    super::redact_value(&mut data);
                    // What waits for the person may also go to their phone, if they are not at the laptop (A33.7).
                    notify::from_event(name, &data);
                    super::broadcast(name, data);
                }
                let _ = now();
            }
        })
        .expect("a thread for the phone's events");
}
