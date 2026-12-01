//! The Siri Shortcut (PLAN A33.12): `POST /v1/shortcut {text, speak?}` → `{said, state}`. One request is one director turn, answered
//! when she has finished or after 25 seconds ("still working: I'll push it"). The Shortcut holds a token of its own, narrower
//! than the app's (`katniss_core::phone::shortcut_verdict`, and the listener: the token is good on this one route only): she
//! reads as for the app, changes only what has an undo, and anything else that changes something (mail, Slack, Jira, a
//! recording) becomes a preview that waits in the app, announced by a push ("Tap to confirm"), because a Shortcut can be shared
//! with its token inside; what only the laptop may do is refused in words. The answer is her own sentence, redacted, a few
//! hundred characters at most.
//!
//! `speak: "audio"` is not built: her voice (Phonon, Delia) plays through the laptop's own speaker from a warm helper and has no
//! way to hand back a WAV without taking the speaker, which would talk over a live conversation. The Shortcut says `said` in
//! Siri's voice instead (its *Speak Text* action), and the reply says so.

use std::sync::Arc;
use std::time::{Duration, Instant};

use katniss_core::phone as core;
use katniss_core::proto::{self, Code, Request};
use serde_json::{json, Map, Value};

use super::{fail, notify, view};
use crate::assistant::phone_view as pv;
use crate::state::Daemon;

/// How long one request waits for her before it says it is still working (`phone.shortcut_wait_secs`, 25 by default).
fn wait_of(d: &Daemon) -> Duration {
    Duration::from_secs(u64::from(super::config(d).phone.shortcut_wait_secs))
}
/// The longest `said` a Shortcut is given.
pub const SAID_MAX: usize = 600;

/// The phone turns (by tag) one of whose calls was refused as the laptop's (the Shortcut's `needs_laptop`).
static REFUSED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Called where a phone turn's call is refused with "That needs your laptop."
pub fn note_refused() {
    let tag = crate::assistant::director::running_tag();
    if tag.is_empty() {
        return;
    }
    let mut r = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    if !r.contains(&tag) {
        r.push(tag);
    }
    let n = r.len();
    if n > 64 {
        r.drain(..n - 64);
    }
}

fn was_refused(tag: &str) -> bool {
    REFUSED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|t| t == tag)
}

fn ended(state: &str) -> bool {
    matches!(state, "done" | "error" | "asking" | "confirm")
}

/// Her words as a Shortcut may say them: redacted, one paragraph, at most [`SAID_MAX`] characters.
pub fn said_for_shortcut(words: &str) -> String {
    let r = katniss_core::redact::redact(words).text;
    let one: String = r.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= SAID_MAX {
        return one;
    }
    let head: String = one.chars().take(SAID_MAX - 1).collect();
    format!("{}\u{2026}", head.trim_end())
}

/// What a finished turn comes to for the Shortcut: `(state, said)`.
pub fn outcome(t: &pv::PhoneTurn, refused: bool) -> (&'static str, String) {
    let words = view::said_of(t);
    if !t.proposals.is_empty() {
        let mut said = said_for_shortcut(&words);
        if !said.contains("confirm") {
            if !said.is_empty() {
                said.push(' ');
            }
            said.push_str("I've put it in Katniss for you to confirm.");
        }
        return ("preview", said);
    }
    if refused {
        let said = said_for_shortcut(&words);
        return (
            "needs_laptop",
            if said.is_empty() {
                core::NEEDS_LAPTOP.to_string()
            } else {
                said
            },
        );
    }
    let said = said_for_shortcut(&words);
    (
        "done",
        if said.is_empty() {
            "Done.".to_string()
        } else {
            said
        },
    )
}

fn find(tag: &str) -> Option<pv::PhoneTurn> {
    pv::all_turns().into_iter().find(|t| t.tag == tag)
}

/// `phone_shortcut {text, speak?}` from a Shortcut device. Blocks up to [`WAIT`].
pub fn handle(d: &Arc<Daemon>, req: &Request, dev: &core::Device) -> Value {
    let id = req.id;
    let text = req
        .params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if text.is_empty() {
        return fail(id, Code::BadRequest, "", "Say or type something first.");
    }
    if text.chars().count() > 2000 {
        return fail(
            id,
            Code::BadRequest,
            "",
            "A request is at most 2000 characters.",
        );
    }
    let speak = req
        .params
        .get("speak")
        .and_then(Value::as_str)
        .unwrap_or("none");
    if !matches!(speak, "none" | "audio") {
        return fail(id, Code::BadRequest, "", "speak is \"none\" or \"audio\".");
    }
    first_use(d, dev);
    let tag = format!(
        "s{}-{}",
        &dev.id[2.min(dev.id.len())..],
        core::hex(&core::random_bytes(4))
    );
    let mut p = Map::new();
    p.insert("text".into(), json!(text));
    // `phone_shortcut` starts with "phone": the turn is a phone turn (the laptop's things are refused, a bare yes is no confirm),
    // and the director also knows it is a Shortcut's (D64's run-at-once does not apply: what it changes waits for a tap).
    p.insert("source".into(), json!("phone_shortcut"));
    p.insert("speak".into(), json!(false));
    p.insert("phone_turn".into(), json!(tag));
    let (sink, _rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let started = crate::server::handle(
        d,
        &Request {
            id,
            op: "assistant_turn".into(),
            params: p,
        },
        &sink,
    );
    if started["ok"] != json!(true) {
        return started;
    }
    let audio_note = (speak == "audio").then_some(
        "Her voice isn't available to a Shortcut yet: use Speak Text on `said` (Siri's voice).",
    );
    let waited = {
        let limit = wait_of(d);
        tokio::task::block_in_place(|| wait_for(&tag, limit))
    };
    let mut reply = match waited {
        Waited::Finished(t, refused) => {
            let (state, said) = outcome(&t, refused);
            json!({"state": state, "said": said, "turn": tag})
        }
        Waited::Error(code, message) => {
            let mut v = fail(id, Code::Internal, "", &message);
            v["state"] = json!("done");
            v["said"] = json!(message);
            v["error"]["detail"] = json!(code);
            return v;
        }
        Waited::StillWorking => {
            late_answer(&tag, dev);
            json!({"state": "working", "turn": tag,
                   "said": "Still working on it. I'll send a notification when it's done."})
        }
    };
    if let Some(n) = audio_note {
        reply["audio"] = Value::Null;
        reply["audio_note"] = json!(n);
    }
    proto::ok(id, reply)
}

enum Waited {
    Finished(Box<pv::PhoneTurn>, bool),
    Error(String, String),
    StillWorking,
}

/// Polls her turn until it ends or `limit` passes. A refusal counted while the turn ran is the laptop's `needs_laptop`.
fn wait_for(tag: &str, limit: Duration) -> Waited {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if let Some(t) = find(tag) {
            if ended(t.state) {
                if let Some((code, message)) = t.error.clone() {
                    return Waited::Error(code, message);
                }
                let refused = was_refused(tag);
                return Waited::Finished(Box::new(t), refused);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Waited::StillWorking
}

/// After the request has said it is still working: a thread follows the turn (up to ten minutes) and pushes its end to the
/// phone ("I'll push it"), a notice, because the person asked to be told.
fn late_answer(tag: &str, dev: &core::Device) {
    let tag = tag.to_string();
    let to: Vec<String> = dev
        .settings
        .get("of")
        .and_then(Value::as_str)
        .map(|s| vec![s.to_string()])
        .unwrap_or_default();
    let _ = std::thread::Builder::new()
        .name("phone-shortcut-late".into())
        .spawn(move || {
            let Waited::Finished(t, refused) = wait_for(&tag, Duration::from_secs(600)) else {
                return;
            };
            let (state, said) = outcome(&t, refused);
            let id = format!("t-{tag}");
            let title = match state {
                "preview" => "Tap to confirm",
                "needs_laptop" => "That needs your laptop",
                _ => "Your Shortcut request",
            };
            notify::keep_item(
                &id,
                json!({"id": id, "kind": "done", "title": title, "headline": said, "buttons": [],
                       "fetched_at": crate::state::now() * 1000}),
            );
            notify::offer(notify::Item {
                id,
                kind: notify::Kind::Notice,
                line: notify::clean_line(&if state == "preview" {
                    "Tap to confirm what I wrote".to_string()
                } else {
                    said
                }),
                born: crate::state::now(),
                tracked: false,
                only: to,
            });
        });
}

/// The first time a Shortcut token is used, the phone it was made on is told (A33.10: a use you did not make is how you find
/// out a token left the building).
fn first_use(d: &Arc<Daemon>, dev: &core::Device) {
    let key = format!("first-use:{}", dev.id);
    let first = d
        .db()
        .execute(
            "INSERT OR IGNORE INTO phone_push(event, device, kind, at) VALUES(?1, ?2, 'notice', ?3)",
            rusqlite::params![key, dev.id, crate::state::now()],
        )
        .map(|n| n > 0)
        .unwrap_or(false);
    if first {
        let of: Vec<String> = dev
            .settings
            .get("of")
            .and_then(Value::as_str)
            .map(|s| vec![s.to_string()])
            .unwrap_or_default();
        notify::notice(
            &format!("notice-first-{}", dev.id),
            "Shortcut used",
            "Your Siri shortcut was used for the first time. If that wasn't you, remove it in Settings.",
            &of,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(state: &'static str, say: &str, proposals: bool) -> pv::PhoneTurn {
        pv::PhoneTurn {
            tag: "s1".into(),
            state,
            say: say.into(),
            proposals: if proposals {
                vec![pv::Proposal::Held {
                    held: 3,
                    question: "x".into(),
                }]
            } else {
                vec![]
            },
            ..Default::default()
        }
    }

    #[test]
    fn what_a_turn_comes_to_for_a_shortcut() {
        assert_eq!(
            outcome(&turn("done", "Your standup is at ten.", false), false),
            ("done", "Your standup is at ten.".into())
        );
        assert_eq!(
            outcome(&turn("done", "", false), false),
            ("done", "Done.".into())
        );
        let (state, said) = outcome(&turn("confirm", "I wrote the mail.", true), false);
        assert_eq!(state, "preview");
        assert_eq!(
            said,
            "I wrote the mail. I've put it in Katniss for you to confirm."
        );
        // A preview wins over a refusal: something waits for the person.
        assert_eq!(outcome(&turn("confirm", "", true), true).0, "preview");
        assert_eq!(
            outcome(&turn("done", "", false), true),
            ("needs_laptop", core::NEEDS_LAPTOP.to_string())
        );
        assert_eq!(
            outcome(
                &turn(
                    "done",
                    "That needs your laptop; I can't open windows from the phone.",
                    false
                ),
                true
            )
            .0,
            "needs_laptop"
        );
    }

    #[test]
    fn her_words_are_redacted_one_paragraph_and_capped() {
        let long = format!("Line one.\n\nLine two {}", "word ".repeat(300));
        let s = said_for_shortcut(&long);
        assert!(s.chars().count() <= SAID_MAX);
        assert!(!s.contains('\n'));
        assert!(
            !said_for_shortcut("the key is ghp_abcdefghijklmnopqrstuvwxyz0123456789ABCD ok")
                .contains("ghp_abc")
        );
    }
}
