//! Announcements: when she speaks unasked (PLAN A18.5, D51 (4)). Never while the talk key is held, while she is saying
//! anything, during a recorded call or in Do Not Disturb; those wait (shown on the Island). At the first pause of 2 s
//! after her last line, with the floor free, the waiting news is said together, needs-you first ("Two things: …"), in
//! one sentence each from the event (no model), with the first item's offer; that item then takes the floor. Quiet
//! rules (`quiet_set`) keep news back without dropping it ("what did I miss?" says it). After a call: "While you were in
//! the call: …", the needs-you items only. With nothing new, an item waiting with the floor free is offered again
//! ("The message to Jazer is still waiting. Send it?").

use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::params;
use serde_json::json;

use super::floor;
use super::tasks::{self, number_word};
use crate::state::{now, Daemon};

/// The pause after her last line (and after the person's last words) before news is said.
pub const PAUSE: Duration = Duration::from_millis(2000);
/// At most this many items in one announcement; the rest wait for the next pause.
const MAX_ITEMS: usize = 3;
/// A waiting item is offered again at most this often.
const REOFFER: Duration = Duration::from_secs(90);

static STARTED: std::sync::Once = std::sync::Once::new();

#[derive(Default)]
struct St {
    was_recording: bool,
    after_call: bool,
    offered: Option<(u64, Instant)>,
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

/// "The auth thread is done" → "the auth thread is done" inside a list; names keep their capitals.
fn inner(s: &str) -> String {
    let s = s.trim().trim_end_matches('.');
    match s.strip_prefix("The ") {
        Some(rest) => format!("the {rest}"),
        None => match s.strip_prefix("Reminder: ") {
            Some(rest) => format!("a reminder to {rest}"),
            None => s.to_string(),
        },
    }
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

/// The sentence for some items: one is said as it is, several together, needs-you first.
pub fn compose(items: &[(String, Option<String>)], lead: Option<&str>) -> String {
    let body = match items {
        [] => String::new(),
        [(said, offer)] => match offer {
            Some(o) => format!("{} {o}", said.trim()),
            None => said.trim().to_string(),
        },
        many => {
            let parts: Vec<String> = many.iter().map(|(s, _)| inner(s)).collect();
            let list = super::tasks::join_and(&parts);
            let offer = many[0]
                .1
                .as_ref()
                .map(|o| format!(" {o}"))
                .unwrap_or_default();
            format!("{} things: {list}.{offer}", number_word(many.len()))
        }
    };
    match lead {
        Some(l) if !body.is_empty() => format!("{l} {}", inner_lead(&body)),
        _ => body,
    }
}

fn inner_lead(s: &str) -> String {
    match s.strip_prefix("The ") {
        Some(rest) => format!("the {rest}"),
        None => s.to_string(),
    }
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
        let director = super::director::on(d);
        let island: Vec<News> = load(d, "island")
            .into_iter()
            .filter(|n| director || n.priority == "needs_you")
            .collect();
        let mut all = island;
        all.extend(keep);
        (all, Some("While you were in the call:"))
    } else {
        (keep, None)
    };
    if items.is_empty() {
        // The director (A22): what waits is on its tab, and hers to bring up; the host doesn't re-offer it.
        if super::director::on(d) {
            return;
        }
        return offer_waiting(d, st);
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
    if super::director::on(d) {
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
        return;
    }
    let lines: Vec<(String, Option<String>)> = now_items
        .iter()
        .map(|n| (n.said.clone(), n.offer.clone()))
        .collect();
    let text = compose(&lines, lead);
    let first = &now_items[0];
    let stream = first
        .task
        .and_then(|t| tasks::get(&d.db(), t))
        .and_then(|t| t.stream);
    // The first item takes the floor when it asks something (an offer, an armed action to confirm again).
    let item = if first.kind == "rearm" {
        first.task.map(|t| {
            floor::put(
                stream,
                floor::Kind::Offer { task: t, run: true },
                &first.subject,
                &first.said,
            )
        })
    } else {
        match (&first.offer, first.task) {
            (Some(o), Some(t)) => Some(floor::put(
                stream,
                floor::Kind::Offer {
                    task: t,
                    run: false,
                },
                &first.subject,
                o,
            )),
            _ => None,
        }
    };
    for n in &now_items {
        let task_stream = n
            .task
            .and_then(|t| tasks::get(&d.db(), t))
            .and_then(|t| t.stream);
        super::working::note(&n.subject, task_stream, n.task, "announced");
    }
    mark(
        d,
        &now_items.iter().map(|n| n.id).collect::<Vec<_>>(),
        "said",
    );
    super::engine::say_news(d, &text, stream, item);
    super::engine::emit_news(
        &text,
        json!(now_items
            .iter()
            .map(
                |n| json!({"news": n.id, "task": n.task, "priority": n.priority,
            "subject": n.subject, "said": n.said, "offer": n.offer})
            )
            .collect::<Vec<_>>()),
    );
}

/// With nothing new and the floor free: the oldest waiting item is offered again.
fn offer_waiting(d: &Arc<Daemon>, st: &mut St) {
    let Some(i) = floor::free_head() else {
        return;
    };
    // A question the person moved on from (they asked something else after it) stays on its tab, unrepeated (real use
    // by voice, 2026-11-29: "Did you mean the Jira tab, or the mail one?" was said again in the middle of the next answer).
    if matches!(i.kind, floor::Kind::Question { .. })
        && i.said_at.is_some_and(super::engine::moved_on_since)
    {
        return;
    }
    if st
        .offered
        .is_some_and(|(id, at)| id == i.id && at.elapsed() < REOFFER)
    {
        return;
    }
    st.offered = Some((i.id, Instant::now()));
    let text = match &i.kind {
        floor::Kind::Offer { .. } => format!("About {}: {}", i.title, i.ask),
        floor::Kind::Gate { .. } => i.ask.clone(),
        // A question with no subject of its own is its title: "Open what? … is still waiting. Open what? …" was said
        // (real use, 2026-11-29). Then it is asked once, as still waiting.
        _ if i.title.trim_end().ends_with('?') || i.ask.starts_with(i.title.trim()) => {
            format!("Still waiting on you: {}", i.ask)
        }
        _ => format!("{} is still waiting. {}", tasks::capital(&i.title), i.ask),
    };
    floor::said(i.id);
    super::engine::say_news(d, &text, i.stream, Some(i.id));
    super::engine::emit_news(&text, json!([{"floor": i.id, "subject": i.title}]));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_items_are_said_together_needs_you_first() {
        assert_eq!(
            compose(
                &[(
                    "The auth thread is done: MFA is behind a flag.".into(),
                    Some("Want a PR?".into())
                )],
                None
            ),
            "The auth thread is done: MFA is behind a flag. Want a PR?"
        );
        assert_eq!(
            compose(
                &[
                    ("The auth thread asks which store to use.".into(), None),
                    (
                        "Robin replied: use Redis.".into(),
                        Some("Want to answer?".into())
                    )
                ],
                None
            ),
            "Two things: the auth thread asks which store to use and Robin replied: use Redis."
        );
        assert_eq!(
            compose(
                &[("The auth thread is done.".into(), None)],
                Some("While you were in the call:")
            ),
            "While you were in the call: the auth thread is done."
        );
    }
}
