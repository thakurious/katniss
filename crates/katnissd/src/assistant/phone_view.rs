//! What the phone is shown of a turn (A33.5): a read-only copy of the live turn, taken under the engine's lock. The
//! phone's event stream (`crate::phone::events`) diffs these, so it needs no hook at each of the engine's many emit sites.

use serde_json::Value;

pub use super::engine::Proposal;
use super::engine::{lock, ENGINE};

#[derive(Debug, Clone, Default)]
pub struct PhoneTurn {
    pub conv: i64,
    /// Still in the session's own conversation: its topic isn't known yet, so the phone is shown nothing of it.
    pub staging: bool,
    /// The turn's identity across conversations (see `Turn::tag`); `"<conv>.<n>"` when the engine gave it none.
    pub tag: String,
    pub source: String,
    pub heard: String,
    pub state: &'static str,
    pub steps: Vec<String>,
    pub say: String,
    pub draft: String,
    pub question: Option<String>,
    pub choices: Vec<String>,
    pub show: Vec<Value>,
    pub proposals: Vec<Proposal>,
    pub did: Vec<String>,
    /// For each of `did`: what undoing it would take back, while the 30-second window is open (V6).
    pub did_undo: Vec<Option<String>>,
    pub error: Option<(String, String)>,
}

/// The live turn of conversation `conv`, if it has one.
pub fn turn_of(conv: i64) -> Option<PhoneTurn> {
    let convs = lock(&ENGINE.convs);
    let c = convs.get(&conv)?;
    let t = c.turn.as_ref()?;
    Some(PhoneTurn {
        conv,
        staging: c.session,
        tag: if t.tag.is_empty() {
            format!("{conv}.{}", t.n)
        } else {
            t.tag.clone()
        },
        source: t.source.clone(),
        heard: t.heard.clone(),
        state: t.state.word(),
        steps: t.steps.clone(),
        say: t.say.clone(),
        draft: t.draft.clone(),
        question: t.question.clone(),
        choices: t.choices.clone(),
        show: super::show::public(&t.show),
        proposals: t.proposals.clone(),
        did: t.did.iter().map(|d| d.said.clone()).collect(),
        did_undo: t
            .did
            .iter()
            .map(|d| {
                d.undo
                    .clone()
                    .filter(|_| d.at.elapsed() < std::time::Duration::from_secs(super::undo::WINDOW_SECS))
            })
            .collect(),
        error: t.error.clone(),
    })
}

/// Every conversation that has a turn now (the phone's cold start).
pub fn all_turns() -> Vec<PhoneTurn> {
    let ids: Vec<i64> = lock(&ENGINE.convs)
        .values()
        .filter(|c| c.turn.is_some())
        .map(|c| c.id)
        .collect();
    ids.into_iter().filter_map(turn_of).collect()
}

// ---- the person's answer to a preview, from the phone (A33.4) --------------------------------------------------------

use std::sync::Arc;

use serde_json::json;

use super::engine::{self as eng, State};
use crate::state::Daemon;

/// `p12` (a preview in the Inbox), `h3` (a held call), `a7` (an armed action): the ids a phone is given, one name space.
pub fn preview_id(p: &Proposal) -> String {
    match p {
        Proposal::Pending { action, .. } => format!("p{action}"),
        Proposal::Held { held, .. } => format!("h{held}"),
        Proposal::Arm { task, .. } => format!("a{task}"),
    }
}

pub fn parse_preview_id(id: &str) -> Option<Proposal> {
    let (k, n) = id.split_at(1.min(id.len()));
    let n: i64 = n.parse().ok()?;
    match k {
        "p" => Some(Proposal::Pending {
            action: n,
            title: String::new(),
            preview: String::new(),
        }),
        "h" => Some(Proposal::Held {
            held: u64::try_from(n).ok()?,
            question: String::new(),
        }),
        "a" => Some(Proposal::Arm {
            task: n,
            title: String::new(),
        }),
        _ => None,
    }
}

/// Runs (yes) or drops (no) one preview by the id the phone has, once: the host does it as it would for the laptop's yes,
/// never her. The turn that held it stops waiting. `Err` is a code and words (`not_found`: already dealt with).
pub fn answer(d: &Arc<Daemon>, id: &str, yes: bool) -> Result<Value, (String, String)> {
    let pr = parse_preview_id(id).ok_or_else(|| {
        (
            "bad_request".to_string(),
            "That isn't a preview of hers.".to_string(),
        )
    })?;
    let gone = || {
        (
            "not_found".to_string(),
            "That's already been dealt with.".to_string(),
        )
    };
    match &pr {
        Proposal::Pending { action, .. } => {
            let live = katniss_core::integrations::get(&d.db(), *action)
                .map(|a| a.state == "pending")
                .unwrap_or(false);
            if !live {
                return Err(gone());
            }
        }
        Proposal::Held { held, .. } => {
            if super::held_op(*held).is_none() {
                return Err(gone());
            }
        }
        Proposal::Arm { .. } => {}
    }
    let convs: Vec<i64> = lock(&ENGINE.convs).keys().copied().collect();
    let same = |a: &Proposal, b: &Proposal| preview_id(a) == preview_id(b);
    for conv in convs {
        eng::update(conv, "state", json!({}), |t| {
            let before = t.proposals.len();
            t.proposals.retain(|p| !same(p, &pr));
            if before != t.proposals.len() && t.proposals.is_empty() && t.state == State::Confirm {
                t.state = State::Done;
            }
        });
    }
    let done = eng::run_answer(d, yes, std::slice::from_ref(&pr));
    eng::attention_changed();
    if done.failed {
        let r = &done.results[0];
        return Err((
            r["code"].as_str().unwrap_or("internal").to_string(),
            r["message"]
                .as_str()
                .unwrap_or("That didn't go through.")
                .to_string(),
        ));
    }
    Ok(json!({"said": done.words, "results": done.results}))
}

/// What a preview would be, for the phone's verdict: the underlying op's name (the Slack or Jira tool for a remote call).
pub fn op_of(d: &Daemon, pr: &Proposal) -> String {
    match pr {
        Proposal::Pending { action, .. } => {
            match katniss_core::integrations::get(&d.db(), *action) {
                Ok(a) => {
                    if a.kind == "remote_call" {
                        a.payload["tool"]
                            .as_str()
                            .unwrap_or("remote_call")
                            .to_string()
                    } else {
                        format!("{}_{}", a.integration, a.kind)
                    }
                }
                Err(_) => String::new(),
            }
        }
        Proposal::Held { held, .. } => super::held_op(*held).unwrap_or_default(),
        Proposal::Arm { .. } => "task_watch".into(),
    }
}
