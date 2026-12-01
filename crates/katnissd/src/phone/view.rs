//! What the phone is drawn from (A33.5, `design/system/08-views-phone.md` § Wire shapes): the cold-start picture
//! (`phone_state`), a preview's card, an item behind a notification, and the mapping of her cards to the phone's blocks.
//! Pure shaping of what the daemon already holds; nothing here decides what a phone may do.

use std::sync::Arc;

use katniss_core::phone::{self as core, Verdict};
use serde_json::{json, Value};

use crate::assistant::phone_view as pv;
use crate::state::{now, Daemon};

/// A card's blocks (`assistant::show`) as the phone's: `rows`, `chips`, `facts`, `text`.
pub fn blocks_of(show: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for b in show {
        match b["type"].as_str().unwrap_or("") {
            "markdown" => {
                if let Some(t) = b["text"].as_str().filter(|t| !t.trim().is_empty()) {
                    out.push(json!({"type": "text", "text": t.trim()}));
                }
            }
            "results" => out.push(rows_block(b)),
            "suggestions" => {
                let chips: Vec<Value> = b["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|s| json!({"label": s, "say": s}))
                    .collect();
                if !chips.is_empty() {
                    out.push(json!({"type": "chips", "chips": chips}));
                }
            }
            "routine" => {
                let rows: Vec<Value> = b["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| {
                        Some(json!({"title": format!("{}: {}", r[0].as_str()?, r[1].as_str().unwrap_or(""))}))
                    })
                    .collect();
                out.push(json!({"type": "facts", "title": b["title"].as_str().unwrap_or("Routine"), "rows": rows}));
            }
            _ => {
                if let Some(t) = b["title"].as_str().or_else(|| b["text"].as_str()) {
                    out.push(json!({"type": "text", "text": t}));
                }
            }
        }
    }
    out
}

fn status_word(s: &str) -> &'static str {
    let s = s.to_lowercase();
    if s.contains("overdue") {
        "overdue"
    } else if s.contains("done") || s.contains("closed") || s.contains("resolved") {
        "done"
    } else if s.contains("progress") || s.contains("review") || s.contains("doing") {
        "progress"
    } else if s.contains("suggest") {
        "suggested"
    } else if s.contains("running") {
        "running"
    } else {
        "todo"
    }
}

fn is_key(s: &str) -> bool {
    let mut parts = s.splitn(2, '-');
    matches!((parts.next(), parts.next()), (Some(a), Some(b)) if !a.is_empty()
        && a.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && !b.is_empty() && b.chars().all(|c| c.is_ascii_digit()))
}

fn rows_block(b: &Value) -> Value {
    let cols: Vec<&str> = b["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let rows: Vec<Value> = b["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let cells: Vec<&str> = r["cells"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| c.as_str().unwrap_or(""))
                .collect();
            let at = |names: &[&str]| {
                cols.iter()
                    .position(|c| names.contains(&c.to_lowercase().as_str()))
                    .and_then(|i| cells.get(i).copied())
            };
            let key = at(&["key", "id"]).filter(|k| is_key(k) || !k.is_empty() && k.len() < 12);
            let status = at(&["status", "state"]).unwrap_or("");
            let title = at(&["summary", "title", "text", "name"])
                .filter(|t| !t.is_empty())
                .or_else(|| {
                    cells
                        .iter()
                        .copied()
                        .find(|c| !c.is_empty() && Some(*c) != key && Some(*c) != Some(status))
                })
                .unwrap_or("");
            let mut row = json!({"title": title, "status": status_word(status)});
            if let Some(k) = key {
                row["key"] = json!(k);
            }
            row
        })
        .collect();
    let mut v = json!({"type": "rows", "title": b["title"].as_str().unwrap_or(""), "rows": rows});
    let total = b["total"].as_i64().unwrap_or(0);
    let shown = b["rows"].as_array().map_or(0, Vec::len) as i64;
    if total > shown {
        v["more"] = json!(total - shown);
    }
    v
}

/// A preview card (`08`): what would happen, whole, and the two answers by id.
pub fn preview(
    id: &str,
    op: &str,
    verdict: Verdict,
    title: &str,
    text: &str,
    leaves: Option<&str>,
) -> Value {
    let slide = verdict == Verdict::Slide;
    let blocks = if text.trim().is_empty() {
        json!([])
    } else {
        json!([{"type": "text", "text": text}])
    };
    let mut p = json!({
        "id": id, "op": op, "verdict": verdict.word(), "title": title, "summary": first_line(text, title),
        "blocks": blocks,
        "yes": {"label": if slide { "Slide to confirm" } else { "Yes" }, "op": "pending_confirm", "params": {"action": id}},
        "no": {"label": if slide { "Cancel" } else { "No" }, "op": "pending_discard", "params": {"action": id}},
    });
    if let Some(l) = leaves {
        p["leaves"] = json!(l);
    }
    if slide {
        p["danger"] = json!("Can't be undone");
    }
    p
}

fn first_line(text: &str, fallback: &str) -> String {
    let l = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(fallback);
    l.chars().take(120).collect()
}

/// A preview of the Inbox (`pending_actions`) as the phone's card.
pub fn pending_preview(a: &katniss_core::integrations::Pending) -> Value {
    let op = if a.kind == "remote_call" {
        a.payload["tool"]
            .as_str()
            .unwrap_or("remote_call")
            .to_string()
    } else {
        format!("{}_{}", a.integration, a.kind)
    };
    let v = if core::irreversible(&op) {
        Verdict::Slide
    } else {
        Verdict::Tap
    };
    let mut p = preview(
        &format!("p{}", a.id),
        &op,
        v,
        &a.title,
        &a.preview,
        Some("Leaves your laptop"),
    );
    p["at"] = json!(a.created_at * 1000);
    p
}

fn held_previews() -> Vec<Value> {
    crate::assistant::list()["held"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|h| h["op"] != json!("phone_approve"))
        .map(|h| {
            let op = h["op"].as_str().unwrap_or("");
            let q = h["question"].as_str().unwrap_or("");
            preview(
                &format!("h{}", h["held"].as_u64().unwrap_or(0)),
                op,
                Verdict::Tap,
                q,
                q,
                None,
            )
        })
        .collect()
}

fn previews(d: &Daemon) -> Vec<Value> {
    let mut v: Vec<Value> = katniss_core::integrations::list(&d.db(), "pending")
        .unwrap_or_default()
        .iter()
        .map(pending_preview)
        .collect();
    v.extend(held_previews());
    v
}

fn phase_of(state: &str) -> &'static str {
    match state {
        "done" | "asking" | "confirm" => "done",
        "error" => "error",
        _ => "working",
    }
}

/// The blocks of a live turn: her card, and the choices she is asking about as chips.
pub fn blocks_for(t: &pv::PhoneTurn) -> Vec<Value> {
    let mut b = blocks_of(&t.show);
    if !t.choices.is_empty() && t.state == "asking" {
        let chips: Vec<Value> = t
            .choices
            .iter()
            .map(|c| json!({"label": c, "say": c}))
            .collect();
        b.push(json!({"type": "chips", "chips": chips}));
    }
    b
}

/// What she has said so far: her words, or the question she is asking.
pub fn said_of(t: &pv::PhoneTurn) -> String {
    if !t.say.is_empty() {
        t.say.clone()
    } else if !t.draft.is_empty() {
        t.draft.clone()
    } else {
        t.question.clone().unwrap_or_default()
    }
}

/// One receipt of a turn: what ran, and while it can still be taken back (30 s, V6) a button that does it. The words are
/// "Move back" for a status put back and "Undo" for the rest; the op is the phone's own `assistant_undo {turn}`.
pub fn receipt(tag: &str, i: usize, title: &str, undo: Option<&str>) -> Value {
    let mut r = json!({"id": format!("r-{tag}-{i}"), "title": title});
    if let Some(label) = undo {
        r["detail"] = json!(label);
        r["action"] = json!({"label": if label.contains(" back to ") { "Move back" } else { "Undo" },
            "op": "assistant_undo", "params": {"turn": tag}});
    }
    r
}

/// A live turn as the phone's `Turn`.
pub fn turn_json(t: &pv::PhoneTurn, at_ms: i64) -> Value {
    let said = said_of(t);
    let ended = matches!(t.state, "done" | "asking" | "confirm" | "error");
    let mut v = json!({
        "id": t.tag, "heard": t.heard, "source": t.source, "said": said, "saidDone": ended && !said.is_empty(),
        "phase": if ended { phase_of(t.state) } else if said.is_empty() { "working" } else { "saying" },
        "steps": t.steps.iter().enumerate().map(|(n, s)| json!({"n": n, "text": s, "ms": null, "done": ended || n + 1 < t.steps.len()})).collect::<Vec<_>>(),
        "blocks": blocks_for(t),
        "receipts": t.did.iter().enumerate().map(|(i, s)| receipt(&t.tag, i, s, t.did_undo.get(i).and_then(Option::as_deref))).collect::<Vec<_>>(),
        "previews": t.proposals.iter().map(pv::preview_id).collect::<Vec<_>>(),
        "at": at_ms,
    });
    if let Some((code, message)) = &t.error {
        v["error"] = json!({"code": code, "message": message});
    }
    v
}

fn topics(d: &Daemon) -> Vec<Value> {
    let day = d.clock.day_key(now());
    let live = pv::all_turns();
    let conn = d.db();
    let tops: Vec<(i64, String)> = conn
        .prepare("SELECT conversation, title FROM assistant_topics WHERE closed_at IS NULL AND day = ?1 ORDER BY opened_at")
        .and_then(|mut s| s.query_map([&day], |r| Ok((r.get(0)?, r.get(1)?))).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    tops.into_iter()
        .map(|(conv, title)| {
            let mut turns: Vec<Value> = conn
                .prepare("SELECT n, at, source, heard, COALESCE(say, ''), state, detail, timing, show FROM assistant_turns WHERE conversation = ?1 ORDER BY n DESC LIMIT 12")
                .and_then(|mut s| {
                    s.query_map([conv], |r| {
                        let js = |x: String| serde_json::from_str::<Value>(&x).unwrap_or(Value::Null);
                        let (n, at): (i64, i64) = (r.get(0)?, r.get(1)?);
                        let state: String = r.get(5)?;
                        let detail = js(r.get(6)?);
                        let timing = js(r.get(7)?);
                        let show = js(r.get(8)?);
                        let tag = timing["tag"].as_str().filter(|t| !t.is_empty()).map_or_else(|| format!("{conv}.{n}"), str::to_string);
                        let said: String = r.get(4)?;
                        let blocks = show.as_array().map(|a| blocks_of(a)).unwrap_or_default();
                        Ok(json!({"id": tag, "heard": r.get::<_, String>(3)?, "source": r.get::<_, String>(2)?, "said": said,
                            "saidDone": true, "phase": phase_of(&state), "steps": [], "blocks": blocks,
                            "receipts": detail["did"].as_array().into_iter().flatten().enumerate().filter_map(|(i, x)| Some(json!({"id": format!("r-{conv}-{n}-{i}"), "title": x.as_str().or_else(|| x["said"].as_str())?}))).collect::<Vec<_>>(),
                            "previews": [], "at": at * 1000}))
                    })
                    .map(|r| r.flatten().collect())
                })
                .unwrap_or_default();
            turns.reverse();
            for t in live.iter().filter(|t| t.conv == conv && !t.staging) {
                let tj = turn_json(t, now() * 1000);
                match turns.iter().position(|x| x["id"] == tj["id"]) {
                    Some(i) => turns[i] = tj,
                    None => turns.push(tj),
                }
            }
            json!({"id": conv, "title": title, "turns": turns})
        })
        .collect()
}

/// A routine's open question (D62) as an Inbox item the person answers with one tap.
fn question_item(id: i64, routine: &str, title: &str, detail: &Value, at: i64) -> Value {
    let q = detail["question"]
        .as_str()
        .filter(|q| !q.is_empty())
        .unwrap_or(title);
    let mut it = json!({"id": format!("q{id}"), "kind": "question", "source": routine, "title": routine,
        "headline": q, "at": at * 1000,
        "buttons": [{"label": "No", "role": "no", "op": "routine_answer", "params": {"event": id, "answer": "no"}},
                    {"label": "Yes", "role": "yes", "op": "routine_answer", "params": {"event": id, "answer": "yes"}}]});
    if let Some(w) = detail["would"].as_str().filter(|w| !w.is_empty()) {
        it["would"] = json!({"label": "What I would do", "text": w});
    }
    it
}

fn open_questions(d: &Daemon) -> Vec<Value> {
    d.db()
        .prepare("SELECT e.id, r.name, e.title, e.detail, e.at FROM routine_events e JOIN routines r ON r.id = e.routine WHERE e.kind = 'asked' AND e.state = 'open' AND e.rehearsal = 0 ORDER BY e.id DESC LIMIT 30")
        .and_then(|mut s| {
            s.query_map([], |r| {
                let detail: String = r.get(3)?;
                Ok(question_item(
                    r.get(0)?,
                    &r.get::<_, String>(1)?,
                    &r.get::<_, String>(2)?,
                    &serde_json::from_str(&detail).unwrap_or(Value::Null),
                    r.get(4)?,
                ))
            })
            .map(|r| r.flatten().collect())
        })
        .unwrap_or_default()
}

pub fn attention(d: &Daemon) -> Vec<Value> {
    let mut all = open_questions(d);
    all.extend(news(d));
    all
}

fn news(d: &Daemon) -> Vec<Value> {
    d.db()
        .prepare("SELECT id, priority, kind, subject, said, offer, created_at FROM assistant_news WHERE state IN ('waiting','island','muted') ORDER BY id DESC LIMIT 30")
        .and_then(|mut s| {
            s.query_map([], |r| {
                let (id, prio, said): (i64, String, String) = (r.get(0)?, r.get(1)?, r.get(4)?);
                let offer: Option<String> = r.get(5)?;
                let mut it = json!({"id": format!("n{id}"), "kind": if prio == "done" { "done" } else if prio == "info" { "news" } else { "attention" },
                    "origin": r.get::<_, String>(2)?,
                    "source": r.get::<_, String>(3)?, "title": r.get::<_, String>(3)?, "headline": said, "at": r.get::<_, i64>(6)? * 1000});
                if let Some(o) = offer {
                    it["would"] = json!({"label": "Next step", "text": o});
                }
                Ok(it)
            })
            .map(|r| r.flatten().collect())
        })
        .unwrap_or_default()
}

/// `GET /v1/state`: the cold-start picture. `last_event` is the gateway's to add (it owns the event ids).
pub fn state(d: &Arc<Daemon>, dev: Option<&core::Device>) -> Value {
    let own = dev.map(|x| x.id.as_str());
    let devices: Vec<Value> = core::devices(&d.db())
        .iter()
        .filter(|x| {
            x.kind == "app"
                || Some(x.id.as_str()) == own
                // This phone's own Shortcut is listed beside it, as "Shortcut" (A33.12).
                || (x.kind == "shortcut" && own.is_some() && x.settings["of"].as_str() == own)
        })
        .map(|x| x.to_json(own))
        .collect();
    let activity: Vec<Value> = core::activity(&d.db(), own, 20)
        .iter()
        .map(|a| {
            json!({"at": a["at"].as_i64().unwrap_or(0) * 1000, "words": if a["words"].as_str().unwrap_or("").is_empty() { a["op"].clone() } else { a["words"].clone() },
                   "outcome": a["outcome"]})
        })
        .collect();
    json!({
        "topics": topics(d), "previews": previews(d), "attention": attention(d), "today": super::today::today(d),
        "presence": {"laptop": "online", "seen": now() * 1000},
        "settings": dev.map(core::settings_of), "devices": devices, "activity": activity, "routines": null,
    })
}

/// Everything that is waiting for the person, by the id the phone knows it by: the Inbox's rows and the previews. A push that
/// has nothing waiting behind it any more is not sent (A33.7: only if the item is still unanswered).
pub fn waiting_ids(d: &Daemon) -> std::collections::HashSet<String> {
    attention(d)
        .into_iter()
        .chain(previews(d))
        .filter_map(|v| v["id"].as_str().map(str::to_string))
        .collect()
}

/// `GET /v1/item/<id>`: what is behind a notification or an Inbox row, fetched now.
pub fn item(d: &Arc<Daemon>, id: &str) -> Option<Value> {
    // A notice, a digest or a Shortcut's late answer: a page the daemon kept for the tap.
    if let Some(x) = super::notify::kept_item(id) {
        return Some(x);
    }
    if let Some(n) = id.strip_prefix('n').filter(|n| n.parse::<i64>().is_ok()) {
        let mut it = news(d)
            .into_iter()
            .find(|i| i["id"] == json!(format!("n{n}")))?;
        it["fetched_at"] = json!(now() * 1000);
        it["buttons"] = json!([]);
        return Some(it);
    }
    if let Some(n) = id.strip_prefix('q').and_then(|n| n.parse::<i64>().ok()) {
        let it = open_questions(d)
            .into_iter()
            .find(|i| i["id"] == json!(format!("q{n}")))?;
        let mut out = it.clone();
        out["id"] = json!(id);
        out["kind"] = json!("question");
        out["fetched_at"] = json!(now() * 1000);
        return Some(out);
    }
    // A coding thread's finish or a piece of news she is holding: her words and the offer, to read (nothing to press here).
    if id.starts_with('n') {
        let mut it = news(d).into_iter().find(|i| i["id"] == json!(id))?;
        it["kind"] = json!(if it["kind"] == json!("done") {
            "done"
        } else {
            "news"
        });
        it["fetched_at"] = json!(now() * 1000);
        return Some(it);
    }
    let pr = pv::parse_preview_id(id)?;
    let (title, text, p) = match &pr {
        pv::Proposal::Pending { action, .. } => {
            let a = katniss_core::integrations::get(&d.db(), *action)
                .ok()
                .filter(|a| a.state == "pending")?;
            (a.title.clone(), a.preview.clone(), pending_preview(&a))
        }
        pv::Proposal::Held { held, .. } => {
            let h = held_previews()
                .into_iter()
                .find(|p| p["id"] == json!(format!("h{held}")))?;
            (
                h["title"].as_str().unwrap_or("").to_string(),
                h["title"].as_str().unwrap_or("").to_string(),
                h,
            )
        }
        pv::Proposal::Arm { .. } => return None,
    };
    Some(
        json!({"id": id, "kind": "preview", "title": title, "headline": first_line(&text, &title),
        "would": {"label": "What I would do", "text": text},
        "buttons": [{"label": "No", "role": "no", "op": "pending_discard", "params": {"action": id}},
                    {"label": p["yes"]["label"], "role": "yes", "op": "pending_confirm", "params": {"action": id}}],
        "fetched_at": now() * 1000}),
    )
}
