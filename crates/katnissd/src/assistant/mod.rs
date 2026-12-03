//! The voice assistant's connection (PLAN A17.2's second half, D41). A connection whose `hello` says `scope: "assistant"`
//! may call every capability of the registry (`katniss_core::capabilities`), Katniss's ops directly and Katniss's through
//! `panel_call {op, params}`. What the model must not do alone (D31) is held: a `system` or `spend` call is not run but
//! kept as a confirmation the person answers ("yes" matched by the host, ↵, a click) with `confirm_answer`, which no
//! assistant or agent connection may send. Reads, local changes (they have an undo) and `outside` previews (they wait for
//! the person in the Inbox already) run. Anything without a capability entry is refused.
//!
//! The conversation itself (A17.3) is [`engine`]: a turn's states and events, her model process ([`brain`]), what she
//! knows up front ([`context`]), her voice queue ([`mouth`]), the undo of what she changed ([`undo`]) and the requests
//! that need no model ([`fast`]).

pub mod ack;
pub mod announce;
pub mod brain;
pub mod context;
pub mod director;
pub mod engine;
pub mod fast;
pub mod floor;
pub mod learn;
pub mod lost;
pub mod memory;
pub mod mouth;
pub mod narrate;
pub mod orchestra;
pub mod outside;
pub mod phone_view;
pub mod reveal;
pub mod show;
pub mod skills;
pub mod speech;
pub mod stats;
pub mod tasks;
pub mod undo;
pub mod watch;
pub mod working;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use katniss_core::capabilities::{self as caps, Capability, Class, Target};
use serde_json::{json, Map, Value};

/// How long a held call waits for the person's answer.
const HOLD: Duration = Duration::from_secs(300);

#[derive(Debug, PartialEq)]
pub enum Gate {
    Run,
    /// Held for the person: the class and the question to ask.
    Confirm(Class, String),
    Refuse(String),
}

/// The capability a call is: the op, and for `meeting_do` its action, for `meeting_stop` whether it discards, for
/// Katniss's `system_run` the kind of command.
pub fn capability_of(
    target: Target,
    op: &str,
    p: &Map<String, Value>,
) -> Option<&'static Capability> {
    let variant: Option<String> = match (target, op) {
        (Target::Katniss, "meeting_do") => {
            p.get("action").and_then(Value::as_str).map(str::to_string)
        }
        (Target::Katniss, "meeting_stop") if p.get("discard") == Some(&json!(true)) => {
            Some("discard".into())
        }
        (Target::Katniss, "routine" | "heal" | "hands" | "phone" | "learn") => {
            p.get("action").and_then(Value::as_str).map(str::to_string)
        }
        (Target::Panel, "system_run") => {
            let id = p.get("command_id").and_then(Value::as_str).unwrap_or("");
            Some(system_kind(id).into())
        }
        _ => None,
    };
    caps::CAPABILITIES
        .iter()
        .find(|c| c.target == target && c.op == op && c.variant == variant.as_deref())
}

/// Katniss's `system_run` ids (`desk/system.rs`) by what they reach: the session (`lock-screen`, `sleep`, `log-out`,
/// `restart`, `shut-down`), Omarchy's scripts and menu (installs, removals), or a toggle, a theme, a service restart.
fn system_kind(id: &str) -> &'static str {
    let id = id.to_lowercase();
    if id.starts_with("omarchy:") || id.starts_with("menu:") {
        "omarchy"
    } else if matches!(
        id.as_str(),
        "lock-screen" | "sleep" | "log-out" | "restart" | "shut-down"
    ) {
        "session"
    } else {
        "look"
    }
}

/// Whether the assistant may run `op` now, must hold it for the person, or may not call it at all.
pub fn gate(target: Target, op: &str, p: &Map<String, Value>) -> Gate {
    if target == Target::Katniss && op == "hello" {
        return Gate::Run;
    }
    let Some(c) = capability_of(target, op, p) else {
        let why = caps::EXCLUDED
            .iter()
            .find(|e| e.target == target && e.op == op)
            .map_or("it isn't a capability (docs/CAPABILITIES.md)", |e| e.reason);
        return Gate::Refuse(format!("the assistant can't call {op:?}: {why}"));
    };
    match c.class {
        Class::Read | Class::Local | Class::Outside => Gate::Run,
        Class::System => {
            // Many at once is one question, and says how many (D76).
            let many = p
                .get("items")
                .and_then(Value::as_array)
                .filter(|a| a.len() > 1)
                .map_or(String::new(), |a| format!(" That is {} of them.", a.len()));
            Gate::Confirm(c.class, question(c, &many))
        }
        Class::Spend => Gate::Confirm(c.class, question(c, " This uses the model subscription.")),
    }
}

/// What the person asks of their coding threads, Jira and Slack runs without a yes, spoken or typed (D64, the human,
/// 2026-12-01: "remove the approval gate fully … it should do what I ask it to do in one go"): its preview runs at once as
/// their yes would run it, and a receipt says what it did. Still asked first: merging a PR, removing a project or
/// connecting, and a Jira delete or release (`remote::runs_when_asked`). Mail and everything else keep their preview.
pub fn runs_when_asked(target: Target, op: &str, p: &Map<String, Value>) -> bool {
    if target != Target::Katniss {
        return false;
    }
    match op {
        "remote_propose" => katniss_connect::remote::runs_when_asked(p),
        o => caps::runs_when_asked(o),
    }
}

/// What she writes for another person (D74): a Slack message or upload, or a draft that may be one. With words the ears were
/// unsure of, it is a preview the person confirms instead of running at once (D64), because a misheard word can name the
/// wrong person or the wrong thing and a sent message can't be taken back.
pub fn reaches_a_person(target: Target, op: &str, p: &Map<String, Value>) -> bool {
    target == Target::Katniss
        && match op {
            "remote_propose" => p.get("server").and_then(Value::as_str) == Some("slack"),
            "draft_send" => true,
            _ => false,
        }
}

fn question(c: &Capability, extra: &str) -> String {
    let what = c
        .what
        .split(". ")
        .next()
        .unwrap_or(c.what)
        .trim_end_matches('.');
    format!("{what}.{extra} Go ahead?")
}

#[derive(Debug, Clone)]
pub struct Held {
    pub id: u64,
    /// The conversation that asked for it (0: none).
    pub conversation: i64,
    pub target: Target,
    pub op: String,
    pub params: Map<String, Value>,
    pub question: String,
    at: Instant,
}

static HELD: Mutex<(u64, Vec<Held>)> = Mutex::new((0, Vec::new()));

/// Keeps a call for the person's answer; returns the reply the assistant gets (`{held, question, said}`).
pub fn hold(
    conversation: i64,
    target: Target,
    op: &str,
    params: Map<String, Value>,
    question: String,
) -> Value {
    let mut h = HELD.lock().unwrap_or_else(|e| e.into_inner());
    h.1.retain(|x| x.at.elapsed() < HOLD);
    h.0 += 1;
    let id = h.0;
    h.1.push(Held {
        id,
        conversation,
        target,
        op: op.into(),
        params,
        question: question.clone(),
        at: Instant::now(),
    });
    json!({"held": id, "question": question, "said": question,
           "note": "Waiting for the person's yes. Say what it will do in one sentence and stop."})
}

/// What waits for the person, oldest first (for the Island and Katniss to show).
pub fn list() -> Value {
    let mut h = HELD.lock().unwrap_or_else(|e| e.into_inner());
    h.1.retain(|x| x.at.elapsed() < HOLD);
    json!({"held": h.1.iter().map(|x| json!({"held": x.id, "question": x.question, "conversation": x.conversation,
        "target": match x.target { Target::Katniss => "katniss", Target::Panel => "katniss-panel" }, "op": x.op}))
        .collect::<Vec<_>>(), "count": h.1.len()})
}

/// Takes a held call off the list (once: a second answer finds nothing, V7).
/// The op a held call would run, without taking it.
pub fn held_op(id: u64) -> Option<String> {
    let h = HELD.lock().unwrap_or_else(|e| e.into_inner());
    h.1.iter().find(|x| x.id == id).map(|x| x.op.clone())
}

pub fn take(id: u64) -> Option<Held> {
    let mut h = HELD.lock().unwrap_or_else(|e| e.into_inner());
    h.1.retain(|x| x.at.elapsed() < HOLD);
    let i = h.1.iter().position(|x| x.id == id)?;
    Some(h.1.remove(i))
}

/// Ops the assistant's connection never sends, whatever it is: the person's answers and the person's side of the
/// conversation (talking to her, answering her, her Stop and Undo buttons). Her own question is `assistant_ask`.
pub fn persons_only(op: &str) -> bool {
    matches!(
        op,
        "confirm_answer"
            | "phone_token"
            | "assistant_begin"
            | "assistant_turn"
            | "assistant_answer"
            | "assistant_stop"
            | "assistant_undo"
            | "assistant_released"
            | "assistant_drop"
            | "listen_start"
            | "listen_stop"
            | "listen_cancel"
    )
}

/// The panel's search-as-you-type ops number their requests (`gen`) and the file search names its `mode`: plumbing a
/// person never says and her tools don't carry. Filled in here (found live: every app lookup of hers failed with
/// "missing field `gen`", 2026-11-29).
pub fn plumbing(op: &str, params: &mut Value) {
    if matches!(
        op,
        "apps_query" | "clip_query" | "calc" | "search" | "ext_query_main"
    ) && params.get("gen").is_none()
    {
        params["gen"] = json!(1);
    }
    if op == "search" && params.get("mode").is_none() {
        params["mode"] = json!("hybrid");
    }
}

/// `panel_call {op, params}`: one Katniss op over Katniss's socket, as any same-user client (D35).
pub fn panel_call(p: &Map<String, Value>) -> Result<Value, String> {
    let op = p
        .get("panel_op")
        .or_else(|| p.get("op"))
        .and_then(Value::as_str)
        .ok_or("\"panel_op\" (a panel op) is required")?;
    let mut params = p.get("params").cloned().unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return Err("\"params\" must be an object".into());
    }
    plumbing(op, &mut params);
    let mut link = katniss_panel_link::Link::connect(
        &katniss_panel_link::socket_path(),
        Duration::from_secs(20),
    )
    .map_err(|e| format!("Katniss isn't answering: {e}"))?;
    link.call(op, params).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn only_what_reaches_another_person_waits_when_the_words_were_in_doubt() {
        use Target::*;
        let slack = m(json!({"server": "slack", "tool": "slack_post_message"}));
        let jira = m(json!({"server": "jira", "tool": "jira_comment"}));
        assert!(reaches_a_person(Katniss, "remote_propose", &slack));
        assert!(reaches_a_person(Katniss, "draft_send", &m(json!({}))));
        // Jira and coding threads stay at once (D64): they can be edited or undone.
        assert!(!reaches_a_person(Katniss, "remote_propose", &jira));
        assert!(!reaches_a_person(Katniss, "t3_send", &m(json!({}))));
        assert!(!reaches_a_person(Panel, "remote_propose", &slack));
    }

    #[test]
    fn her_panel_calls_carry_the_panels_plumbing() {
        let mut p = json!({"text": "datagrip"});
        plumbing("apps_query", &mut p);
        assert_eq!(p, json!({"text": "datagrip", "gen": 1}));
        let mut p = json!({"text": "invoice"});
        plumbing("search", &mut p);
        assert_eq!(p, json!({"text": "invoice", "gen": 1, "mode": "hybrid"}));
        let mut p = json!({"text": "x", "gen": 7});
        plumbing("calc", &mut p);
        assert_eq!(p["gen"], 7, "a given value stays");
        let mut p = json!({"app_id": "firefox"});
        plumbing("app_launch", &mut p);
        assert_eq!(p, json!({"app_id": "firefox"}));
    }

    #[test]
    fn the_assistant_runs_reads_and_local_changes_and_holds_what_the_person_must_say_yes_to() {
        use Target::*;
        assert_eq!(gate(Katniss, "todo_list", &m(json!({}))), Gate::Run);
        assert_eq!(
            gate(
                Katniss,
                "todo_status",
                &m(json!({"todo": 1, "status": "done"}))
            ),
            Gate::Run
        );
        assert_eq!(
            gate(Katniss, "mail_compose", &m(json!({}))),
            Gate::Run,
            "a preview waits for the person anyway"
        );
        for (op, p) in [
            ("pending_confirm", json!({"action": 3})),
            ("settings_set", json!({"changes": {}})),
            ("meeting_do", json!({"meeting": "m1", "action": "forget"})),
            ("meeting_stop", json!({"discard": true})),
            ("inbox_resolve", json!({"item": 1, "action": "yes"})),
        ] {
            assert!(
                matches!(gate(Katniss, op, &m(p)), Gate::Confirm(Class::System, _)),
                "{op}"
            );
        }
        assert!(
            matches!(gate(Katniss, "day_close", &m(json!({}))), Gate::Confirm(Class::Spend, q) if q.contains("subscription"))
        );
        assert_eq!(
            gate(Katniss, "meeting_stop", &m(json!({}))),
            Gate::Run,
            "stopping keeps the recording"
        );
        assert!(
            matches!(gate(Katniss, "subscribe", &m(json!({}))), Gate::Refuse(w) if w.contains("event stream"))
        );
        assert!(matches!(
            gate(Katniss, "no_such_op", &m(json!({}))),
            Gate::Refuse(_)
        ));
        // Katniss: toggles run, the session and Omarchy's scripts are held, the wire is refused.
        assert_eq!(
            gate(
                Panel,
                "system_run",
                &m(json!({"command_id": "night-light"}))
            ),
            Gate::Run
        );
        assert!(matches!(
            gate(Panel, "system_run", &m(json!({"command_id": "shut-down"}))),
            Gate::Confirm(Class::System, _)
        ));
        assert!(matches!(
            gate(
                Panel,
                "system_run",
                &m(json!({"command_id": "omarchy:omarchy-update"}))
            ),
            Gate::Confirm(..)
        ));
        assert!(matches!(
            gate(
                Panel,
                "proc_kill",
                &m(json!({"pids": [1], "signal": "term"}))
            ),
            Gate::Confirm(..)
        ));
        assert_eq!(
            gate(Panel, "timer_start", &m(json!({"text": "25m tea"}))),
            Gate::Run
        );
        assert!(matches!(
            gate(Panel, "ext_register", &m(json!({}))),
            Gate::Refuse(_)
        ));
        assert!(persons_only("confirm_answer"));
        for op in [
            "assistant_answer",
            "assistant_turn",
            "assistant_undo",
            "assistant_begin",
        ] {
            assert!(persons_only(op), "{op}");
        }
        assert!(!persons_only("assistant_ask"), "her own question");
    }

    #[test]
    fn a_held_call_is_answered_once() {
        let r = hold(
            0,
            Target::Katniss,
            "pending_confirm",
            m(json!({"action": 7})),
            "Send it? Go ahead?".into(),
        );
        let id = r["held"].as_u64().unwrap();
        assert!(list()["held"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["held"] == id));
        let h = take(id).expect("held");
        assert_eq!(
            (h.op.as_str(), h.params["action"].clone()),
            ("pending_confirm", json!(7))
        );
        assert!(take(id).is_none(), "a second yes does nothing (V7)");
    }
    #[test]
    fn many_follows_in_one_call_are_one_question_that_says_how_many() {
        let many = m(json!({"integration": "slack", "items": [
            {"kind": "dm", "ref": "U1"}, {"kind": "dm", "ref": "U2"}, {"kind": "dm", "ref": "U3"}]}));
        let Gate::Confirm(Class::System, q) = gate(Target::Katniss, "integration_select", &many)
        else {
            panic!("held")
        };
        assert!(q.contains("3 of them") && q.ends_with("Go ahead?"), "{q}");
        let one = m(json!({"integration": "slack", "kind": "dm", "ref": "U1"}));
        let Gate::Confirm(_, q) = gate(Target::Katniss, "integration_select", &one) else {
            panic!("held")
        };
        assert!(!q.contains("of them"), "{q}");
    }
}
