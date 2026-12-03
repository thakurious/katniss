//! Announcements: when she speaks unasked (PLAN A18.5, D51 (4)). Never while the talk key is held, while she is saying
//! anything, during a recorded call or in Do Not Disturb; those wait (shown on the Island). At the first pause of 2 s
//! after her last line, with the floor free, the waiting news is said together, needs-you first ("Two things: …"), in
//! one sentence each from the event (no model), with the first item's offer; that item then takes the floor. Quiet
//! rules (`quiet_set`) keep news back without dropping it ("what did I miss?" says it). After a call: "While you were in
//! the call: …", the needs-you items only. With nothing new, an item waiting with the floor free is offered again
//! ("The message to Jazer is still waiting. Send it?").

use std::sync::Arc;
use std::time::Duration;

use rusqlite::params;

use super::floor;
use super::tasks::{self};
use crate::state::{now, Daemon};

/// The pause after her last line (and after the person's last words) before news is said.
pub const PAUSE: Duration = Duration::from_millis(2000);
/// At most this many items in one announcement; the rest wait for the next pause.
const MAX_ITEMS: usize = 3;

static STARTED: std::sync::Once = std::sync::Once::new();

#[derive(Default)]
struct St {
    was_recording: bool,
    after_call: bool,
}

pub fn spawn(d: Arc<Daemon>) {
    STARTED.call_once(|| {
        std::thread::Builder::new()
            .name("announcer".into())
            .spawn(move || {
                let mut st = St::default();
                loop {
                    tick(&d, &mut st);
                    std::thread::sleep(Duration::from_millis(250));
                }
            })
            .expect("announcer thread");
    });
}

struct News {
    id: i64,
    task: Option<i64>,
    priority: String,
    kind: String,
    subject: String,
    said: String,
    offer: Option<String>,
}

fn rank(p: &str) -> u8 {
    match p {
        "needs_you" => 0,
        "failed" => 1,
        "done" => 2,
        _ => 3,
    }
}

fn load(d: &Daemon, state: &str) -> Vec<News> {
    d.db()
        .prepare(
            "SELECT n.id, n.task, n.priority, n.kind, n.subject, n.said, n.offer FROM assistant_news n
             LEFT JOIN assistant_tasks t ON t.id = n.task
             WHERE n.state = ?1 AND (t.snoozed_until IS NULL OR t.snoozed_until <= ?2) ORDER BY n.id",
        )
        .and_then(|mut st| {
            st.query_map(params![state, now()], |r| {
                Ok(News {
                    id: r.get(0)?,
                    task: r.get(1)?,
                    priority: r.get(2)?,
                    kind: r.get(3)?,
                    subject: r.get(4)?,
                    said: r.get(5)?,
                    offer: r.get(6)?,
                })
            })?
            .collect()
        })
        .unwrap_or_default()
}

fn mark(d: &Daemon, ids: &[i64], state: &str) {
    let db = d.db();
    for id in ids {
        let _ = db.execute(
            "UPDATE assistant_news SET state = ?2, said_at = CASE WHEN ?2 = 'said' THEN ?3 ELSE said_at END WHERE id = ?1",
            params![id, state, now()],
        );
    }
}

/// Whether a quiet rule keeps this item back.
fn muted(n: &News, level: &str, mutes: &[String]) -> bool {
    if level == "none" || (level == "needs_you" && n.priority != "needs_you") {
        return true;
    }
    let subj = n.subject.to_lowercase();
    mutes
        .iter()
        .any(|m| *m == n.kind || (!m.is_empty() && subj.contains(m.as_str())))
}

/// The end of the reply of the coding thread a task followed, for her news (D61); none for other tasks.
fn thread_reply_tail(d: &Arc<Daemon>, task: i64) -> Option<String> {
    let t = tasks::get(&d.db(), task)?;
    if t.kind != "watch_t3_run" {
        return None;
    }
    let thread = t.condition["thread"].as_str()?;
    let reply = crate::t3::live_of(thread)
        .and_then(|l| l.last_reply)
        .or_else(|| crate::t3::last_words(d, thread))?;
    Some(crate::t3::reply_tail(&reply, 1200))
}

fn tick(d: &Arc<Daemon>, st: &mut St) {
    let rec = crate::capture::get().recording();
    if st.was_recording && !rec {
        st.after_call = true;
    }
    st.was_recording = rec;
    if crate::ears::holding() || super::engine::voice_busy() || super::director::busy() {
        return;
    }
    if super::engine::quiet_secs() < PAUSE.as_secs_f64() {
        return;
    }
    let at = now();
    let (level, mutes) = tasks::quiet_now(&d.db(), at);
    let waiting = load(d, "waiting");
    let (keep, held): (Vec<News>, Vec<News>) =
        waiting.into_iter().partition(|n| !muted(n, &level, &mutes));
    if !held.is_empty() {
        mark(d, &held.iter().map(|n| n.id).collect::<Vec<_>>(), "muted");
        super::engine::attention_changed();
    }
    let quiet = rec || crate::face::dnd();
    if quiet {
        if !keep.is_empty() {
            // On the Island only; said after the call (needs-you) or kept for "what did I miss?".
            mark(d, &keep.iter().map(|n| n.id).collect::<Vec<_>>(), "island");
            super::engine::attention_changed();
        }
        return;
    }
    let (mut items, lead) = if st.after_call {
        st.after_call = false;
        // The director decides what is worth saying after a call (D56 (9)); the host's own line keeps to needs-you.
        let mut all: Vec<News> = load(d, "island");
        all.extend(keep);
        (all, Some("While you were in the call:"))
    } else {
        (keep, None)
    };
    if items.is_empty() {
        // The director (A22): what waits is on its tab, and hers to bring up; the host doesn't re-offer it.
        return;
    }
    // A floor item answered by the person a moment ago is never talked over by its own news: the floor must be free.
    if floor::holder().is_some_and(|h| {
        h.said_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(8))
    }) {
        return;
    }
    items.sort_by_key(|n| rank(&n.priority));
    let now_items: Vec<News> = items.into_iter().take(MAX_ITEMS).collect();
    // The director (A22, D56 (9)): the manners stay here (the pause, no call, no Do Not Disturb, never over the person);
    // whether to say it, and in what words, is hers.

    let lines: Vec<String> = now_items
        .iter()
        .map(|n| {
            let mut l = format!("[{}] {}", n.priority.replace('_', " "), n.said);
            if let Some(o) = &n.offer {
                l.push_str(&format!(" (you could offer: {o})"));
            }
            // A coding thread's end: the end of its own reply, where it asks or suggests what next (D61).
            if let Some(tail) = n.task.and_then(|t| thread_reply_tail(d, t)) {
                l.push_str(&format!(" (its reply ends: \"{tail}\")"));
            }
            if let Some(t) = n.task {
                l.push_str(&format!(" (task {t})"));
            }
            // A routine's news (A26.7): which one, so its numbered questions and drafts can be read.
            if n.kind == "routine" {
                // What a routine tells is what the person asked to hear (live 2026-11-30: she kept quiet about it).
                let say = if matches!(n.priority.as_str(), "info" | "done") {
                    "; the person asked this routine to tell them: say it"
                } else {
                    ""
                };
                l.push_str(&format!(" (routine \"{}\"{say})", n.subject));
            }
            if let Some(lead) = lead {
                l = format!("{lead} {l}");
            }
            l
        })
        .collect();
    mark(
        d,
        &now_items.iter().map(|n| n.id).collect::<Vec<_>>(),
        "said",
    );
    super::engine::attention_changed();
    // Aloud unless every item is about work asked for by typing (D58 (5): text mode is text only).
    let aloud = now_items.iter().any(|n| {
        n.task
            .and_then(|t| tasks::get(&d.db(), t))
            .is_none_or(|t| t.origin["mode"].as_str() != Some("text"))
    });
    super::director::news(d, &lines, aloud);
}
