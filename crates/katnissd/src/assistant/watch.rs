//! The watchers (PLAN A18.6): deterministic code, never the model. Each active task is checked against the source
//! that already syncs on this machine: the clock (reminders), Slack's followed conversations (`slack_messages`), Jira
//! (`jira_issues`), pull requests (`prs`, and T3's `pr.watch_wake`), and T3's run milestones (`thread.run_settled`,
//! `thread.needs_input`, read by [`crate::t3`]). Every event has an id and a task ignores one it has seen, so a
//! restart (tasks reload from the database; T3 is reconciled from the threads' current state) announces only what
//! changed while it was down, once.
//!
//! When a task's condition holds, `then` decides: `say` (news), `ask` (news with an offer of the next step), or
//! `armed` (the action the person confirmed ahead runs once; if what it would act on changed since the yes, it asks
//! again instead, D51 (7)).

use std::sync::Arc;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::tasks::{self, capital, Task};
use crate::state::{now, Daemon};

static STARTED: std::sync::Once = std::sync::Once::new();

/// Starts the watchers' clock (every 2 s: cheap reads of local tables).
pub fn spawn(d: Arc<Daemon>) {
    STARTED.call_once(|| {
        std::thread::Builder::new()
            .name("watchers".into())
            .spawn(move || loop {
                tick(&d);
                std::thread::sleep(Duration::from_secs(2));
            })
            .expect("watchers thread");
    });
}

/// One pass over the live tasks.
pub fn tick(d: &Arc<Daemon>) {
    let live = tasks::list(&d.db(), &["active"]);
    let at = now();
    for t in live {
        if t.expires_at.is_some_and(|e| e <= at) && t.kind != "remind" {
            tasks::set_state(&d.db(), t.id, "expired", None);
            continue;
        }
        match t.kind.as_str() {
            "remind" => remind(d, &t, at),
            "watch_slack_reply" => slack_reply(d, &t),
            "watch_jira" => jira(d, &t),
            "watch_pr" => pr_store(d, &t),
            _ => {}
        }
    }
}

fn remind(d: &Arc<Daemon>, t: &Task, at: i64) {
    let Some(when) = t.condition["at"].as_i64() else {
        return;
    };
    if when > at {
        return;
    }
    let said = format!("Reminder: {}.", t.name().trim_end_matches('.'));
    fire(
        d,
        t,
        &format!("remind:{}", t.id),
        said,
        None,
        "info",
        None,
        json!({}),
    );
}

fn slack_reply(d: &Arc<Daemon>, t: &Task) {
    let c = &t.condition;
    let after = c["after"].as_i64().unwrap_or(t.created_at);
    let first = c["user_name"].as_str().unwrap_or("").to_lowercase();
    let row: Option<(String, String, String, String)> = {
        let db = d.db();
        db.query_row(
            "SELECT channel_id, ts, COALESCE(user_name, ''), text FROM slack_messages
             WHERE ts_s > ?1 AND mine = 0 AND (user_id = ?2 OR (?3 != '' AND lower(user_name) LIKE ?3 || '%'))
             ORDER BY ts_s LIMIT 1",
            params![after, c["user_id"].as_str().unwrap_or("\u{1}"), first],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .ok()
        .flatten()
    };
    let Some((channel, ts, who, text)) = row else {
        return;
    };
    let who = who.split_whitespace().next().unwrap_or("They").to_string();
    let gist = first_sentence(&katniss_core::redact::redact(&text).text, 110);
    let said = format!("{who} replied: {gist}");
    fire(
        d,
        t,
        &format!("slack:{channel}:{ts}"),
        said,
        Some("Want to answer?".into()),
        "done",
        None,
        json!({"reply": text, "who": who}),
    );
}

fn jira(d: &Arc<Daemon>, t: &Task) {
    let key = t.condition["key"].as_str().unwrap_or("").to_string();
    let row: Option<(Option<String>, Option<String>)> = d
        .db()
        .query_row(
            "SELECT status, status_category FROM jira_issues WHERE key = ?1",
            [&key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    let Some((Some(status), cat)) = row else {
        return;
    };
    let was = t.condition["status_was"].as_str();
    if was == Some(status.as_str()) {
        return;
    }
    if let Some(until) = t.condition["until"].as_str() {
        let u = until.to_lowercase();
        let hit = status.to_lowercase() == u
            || cat.as_deref().is_some_and(|c| c.to_lowercase() == u)
            || (u == "done" && cat.as_deref() == Some("done"));
        if !hit {
            let mut c = t.condition.clone();
            c["status_was"] = json!(status);
            tasks::set_condition(&d.db(), t.id, &c);
            return;
        }
    }
    let said = format!("{key} moved to {status}.");
    fire(
        d,
        t,
        &format!("jira:{key}:{status}"),
        said,
        None,
        "done",
        None,
        json!({}),
    );
}

fn pr_store(d: &Arc<Daemon>, t: &Task) {
    let number = t.condition["number"].as_i64().unwrap_or(0);
    let until = t.condition["until"].as_str().unwrap_or("ci_passed");
    if !matches!(until, "merged" | "closed" | "any") {
        return; // CI comes from T3's pr.watch_wake (`pr_event`).
    }
    let state: Option<String> = d
        .db()
        .query_row(
            "SELECT state FROM prs WHERE number = ?1 ORDER BY updated_at DESC LIMIT 1",
            [number],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten();
    let Some(state) = state else {
        return;
    };
    let was = t.condition["state_was"].as_str();
    let hit = match until {
        "merged" => state.eq_ignore_ascii_case("merged"),
        "closed" => state.eq_ignore_ascii_case("closed") || state.eq_ignore_ascii_case("merged"),
        _ => was != Some(state.as_str()),
    };
    if !hit {
        return;
    }
    let said = format!("PR {number} is {}.", state.to_lowercase());
    fire(
        d,
        t,
        &format!("pr:{number}:{state}"),
        said,
        None,
        "done",
        None,
        json!({}),
    );
}

/// A T3 milestone (`thread.run_settled`, `thread.needs_input`, `pr.watch_wake`) for the tasks that watch it.
pub fn t3_event(d: &Arc<Daemon>, ev: &Value) {
    // One at a time: the stream, the follower and a reconcile may see the same end together, and each is told once.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let kind = ev["type"]
        .as_str()
        .or_else(|| ev["name"].as_str())
        .unwrap_or("");
    let id = ev["id"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| ev["id"].to_string());
    if ev["isSubagentChild"] == json!(true) {
        return;
    }
    let thread = ev["threadId"]
        .as_str()
        .or_else(|| ev["thread_id"].as_str())
        .or_else(|| ev["thread"]["id"].as_str())
        .unwrap_or("");
    // A watch not yet armed still records what it will act on (the fingerprint taken at the yes).
    let live = tasks::list(&d.db(), &["active", "needs_you", "proposed"]);
    match kind {
        "thread.run_settled" | "thread.needs_input" | "thread.input_resolved" => {
            for t in live.iter().filter(|t| {
                t.kind == "watch_t3_run" && t.state != "proposed" && t.condition["thread"] == thread
            }) {
                run_event(d, t, kind, &id, ev);
            }
        }
        "pr.watch_wake" => {
            let number = ev["pr"]["number"]
                .as_i64()
                .or_else(|| ev["number"].as_i64())
                .unwrap_or(0);
            for t in live
                .iter()
                .filter(|t| t.kind == "watch_pr" && t.condition["number"] == json!(number))
            {
                pr_event(d, t, &id, ev);
            }
        }
        _ => {}
    }
}

/// The question a reply ends with, if it ends with one: its last line's last sentence, Markdown marks dropped (a thread
/// that asks "Should I open a PR?" is asking the person, D61).
pub(crate) fn closing_question(reply: &str) -> Option<String> {
    let last = reply.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let plain = last.replace("**", "").replace('`', "");
    let plain = plain.trim_start_matches(['-', '*', '#', ' ']).trim();
    if !plain.ends_with('?') {
        return None;
    }
    let start = plain[..plain.len() - 1]
        .rfind(['.', '!', '?'])
        .map(|i| i + 1)
        .unwrap_or(0);
    let q = plain[start..].trim();
    (q.len() > 3 && q.chars().count() <= 240).then(|| q.to_string())
}

#[cfg(test)]
mod question_tests {
    /// What a thread asks at the end of its reply is what she asks (D61); a reply that ends with a statement asks nothing.
    #[test]
    fn a_reply_ending_with_a_question_asks_it() {
        assert_eq!(
            super::closing_question(
                "Committed the fix.\n\nThe tests pass. Should I open a PR for it?"
            )
            .as_deref(),
            Some("Should I open a PR for it?")
        );
        assert_eq!(
            super::closing_question("- **Next:** want me to rerun it tonight?").as_deref(),
            Some("Next: want me to rerun it tonight?")
        );
        assert_eq!(super::closing_question("All seven runs succeeded."), None);
        let tail = crate::t3::reply_tail(
            &format!("{}\nShould I open a PR?", "word ".repeat(600)),
            200,
        );
        assert!(
            tail.starts_with('…') && tail.ends_with("Should I open a PR?"),
            "{tail}"
        );
    }
}

fn run_event(d: &Arc<Daemon>, t: &Task, kind: &str, id: &str, ev: &Value) {
    let name = capital(&t.name());
    match kind {
        "thread.run_settled" => {
            let outcome = ev["outcome"].as_str().unwrap_or("completed");
            let out = &ev["output"];
            // Its own summary, else its last words as last read (never its first message: 2026-11-30).
            let thread = t.condition["thread"].as_str().unwrap_or("");
            let words = crate::t3::live_of(thread)
                .and_then(|l| l.last_reply)
                .or_else(|| crate::t3::last_words(d, thread));
            crate::t3::settled(thread, outcome, words.clone());
            let gist = out["said"]
                .as_str()
                .map(|s| first_sentence(s, 160))
                .or_else(|| words.as_deref().map(|r| first_sentence(r, 240)));
            // A question the reply ends with is what the thread wants next (D61).
            let asks = words.as_deref().and_then(closing_question);
            crate::t3::settled(thread, outcome, None);
            let (said, offer, priority) = match outcome {
                "completed" => {
                    let said = match &gist {
                        Some(g) => format!("{name} is done: {}", lower_first(g)),
                        None => format!("{name} is done."),
                    };
                    // What next is hers to say from the thread's own reply (D61: what it asks or suggests); a run
                    // still sent with an output schema may name it. Never a guess here ("Want a PR?" after a read-only
                    // check, 2026-11-30).
                    let offer = if out["needs_you"] == json!(true) {
                        Some("It wants you to look at it.".to_string())
                    } else {
                        out["next"]
                            .as_str()
                            .filter(|n| !n.trim().is_empty())
                            .map(|n| {
                                format!(
                                    "Want me to {}?",
                                    lower_first(n.trim_end_matches(['.', '?']))
                                )
                            })
                            .or(asks)
                    };
                    (
                        said,
                        offer,
                        if out["needs_you"] == json!(true) {
                            "needs_you"
                        } else {
                            "done"
                        },
                    )
                }
                "failed" => (
                    match &gist {
                        Some(g) => format!("{name} failed: {}", lower_first(g)),
                        None => format!("{name} failed."),
                    },
                    Some("Retry?".to_string()),
                    "failed",
                ),
                other => (format!("{name} was {other}."), None, "info"),
            };
            fire(
                d,
                t,
                &format!("t3:{id}"),
                said,
                offer,
                priority,
                None,
                ev.clone(),
            );
        }
        "thread.needs_input" => {
            if tasks::seen(&d.db(), t.id, &format!("t3:{id}")) {
                return;
            }
            let (said, offer) = if ev["kind"] == "approval" {
                (
                    format!("{name} wants permission to run something. I can't approve from here."),
                    Some("Open it?".to_string()),
                )
            } else {
                // T3's milestone names the request, not its words.
                match ev["question"].as_str() {
                    Some(q) => (format!("{name} asks: {}", first_sentence(q, 160)), None),
                    None => (
                        format!("{name} is waiting for your answer."),
                        Some("Open it?".to_string()),
                    ),
                }
            };
            tasks::set_state(&d.db(), t.id, "needs_you", Some(&said));
            tasks::news(
                &d.db(),
                Some(t.id),
                "needs_you",
                &t.kind,
                &t.name(),
                &said,
                offer.as_deref(),
                &format!("t3:{id}"),
            );
            super::engine::attention_changed();
        }
        _ => {
            // Answered in T3's window meanwhile: it no longer needs the person.
            tasks::set_state(&d.db(), t.id, "active", None);
            super::engine::attention_changed();
        }
    }
}

fn pr_event(d: &Arc<Daemon>, t: &Task, id: &str, ev: &Value) {
    let head = ev["head"]
        .as_str()
        .or_else(|| ev["pr"]["head"].as_str())
        .map(str::to_string);
    let ci = ev["ci"]
        .as_str()
        .or_else(|| ev["pr"]["ci"].as_str())
        .unwrap_or("");
    let state = ev["state"]
        .as_str()
        .or_else(|| ev["pr"]["state"].as_str())
        .unwrap_or("");
    // Every event keeps the newest head: an armed action compares it with the one at the yes.
    if let Some(h) = &head {
        let mut c = t.condition.clone();
        c["head"] = json!(h);
        tasks::set_condition(&d.db(), t.id, &c);
    }
    if t.state == "proposed" {
        return;
    }
    let until = t.condition["until"].as_str().unwrap_or("ci_passed");
    let number = t.condition["number"].as_i64().unwrap_or(0);
    let hit = match until {
        "ci_passed" => ci == "passed" || ci == "success",
        "ci_failed" => ci == "failed" || ci == "failure",
        "merged" => state == "merged",
        "closed" => state == "closed" || state == "merged",
        _ => !ci.is_empty() || !state.is_empty(),
    };
    if !hit {
        let _ = tasks::seen(&d.db(), t.id, &format!("t3:{id}"));
        return;
    }
    let said = match until {
        "ci_failed" => format!("CI failed on PR {number}."),
        "merged" => format!("PR {number} is merged."),
        _ => format!("CI passed on PR {number}."),
    };
    let offer = (until == "ci_passed").then(|| "Merge it?".to_string());
    let fp = head;
    fire(
        d,
        t,
        &format!("t3:{id}"),
        said,
        offer,
        "done",
        fp,
        ev.clone(),
    );
}

/// The condition held: news, an offer, or the armed action (once).
#[allow(clippy::too_many_arguments)]
fn fire(
    d: &Arc<Daemon>,
    t: &Task,
    event: &str,
    said: String,
    offer: Option<String>,
    priority: &str,
    fingerprint: Option<String>,
    ctx: Value,
) {
    if tasks::seen(&d.db(), t.id, event) {
        return;
    }
    let mode = t.then["mode"].as_str().unwrap_or("ask");
    if mode == "armed" {
        return armed(d, t, event, &said, fingerprint, &ctx);
    }
    let offer = if mode == "say" { None } else { offer };
    tasks::set_state(&d.db(), t.id, "done", Some(&said));
    tasks::news(
        &d.db(),
        Some(t.id),
        priority,
        &t.kind,
        &t.name(),
        &said,
        offer.as_deref(),
        event,
    );
    super::engine::attention_changed();
}

/// The armed action: runs once when its condition holds, unless what it acts on changed since the yes.
fn armed(
    d: &Arc<Daemon>,
    t: &Task,
    event: &str,
    said: &str,
    fingerprint: Option<String>,
    ctx: &Value,
) {
    let then = &t.then;
    let what = then["what"].as_str().unwrap_or("do it").to_string();
    let at_yes = then["fingerprint"].as_str();
    if let (Some(was), Some(now_fp)) = (at_yes, fingerprint.as_deref()) {
        if was != now_fp {
            let ask = format!(
                "{} But {} changed since you said yes. Should I still {what}?",
                said.trim_end(),
                t.name()
            );
            tasks::set_state(&d.db(), t.id, "needs_you", Some(&ask));
            tasks::news(
                &d.db(),
                Some(t.id),
                "needs_you",
                &t.kind,
                &t.name(),
                &ask,
                None,
                event,
            );
            // Bound first: a guard in an `if let` lives through its block, and the lock isn't reentrant.
            let nid = news_id(&d.db(), event);
            if let Some(id) = nid {
                let _ = d.db().execute(
                    "UPDATE assistant_news SET kind = 'rearm' WHERE id = ?1",
                    [id],
                );
            }
            super::engine::attention_changed();
            return;
        }
    }
    let r = run_armed(d, t, ctx);
    let line = match &r {
        Ok(_) => format!("{} I {}, as you asked.", said.trim_end(), past(&what)),
        Err(e) => format!(
            "{} I tried to {what} as you asked, but it didn't go through: {e}.",
            said.trim_end()
        ),
    };
    tasks::set_state(
        &d.db(),
        t.id,
        if r.is_ok() { "done" } else { "failed" },
        Some(&line),
    );
    tasks::news(
        &d.db(),
        Some(t.id),
        if r.is_ok() { "done" } else { "failed" },
        &t.kind,
        &t.name(),
        &line,
        None,
        event,
    );
    super::engine::attention_changed();
}

/// Runs a task's armed action now, as the person (their yes came ahead). A preview it makes is confirmed at once: the
/// yes already covered it. Fields `{{reply}}`, `{{who}}` in its arguments are filled from the event.
pub fn run_armed(d: &Arc<Daemon>, t: &Task, ctx: &Value) -> Result<Value, String> {
    let a = &t.then["action"];
    let tool = a["tool"].as_str().ok_or("no action")?;
    let mut args = a["args"].clone();
    fill(&mut args, ctx);
    let op = katniss_core::capabilities::of_tool(tool)
        .next()
        .map(|c| c.op)
        .ok_or("that action isn't mine")?;
    let r = super::engine::run_as_person(d, op, args).map_err(|e| e.1)?;
    if let Some(action) = r["action"].as_i64() {
        let c = super::engine::run_as_person(d, "pending_confirm", json!({"action": action}))
            .map_err(|e| e.1)?;
        if let Some(e) = c["error"].as_str() {
            return Err(e.to_string());
        }
        return Ok(c);
    }
    Ok(r)
}

fn fill(v: &mut Value, ctx: &Value) {
    match v {
        Value::String(s) => {
            for k in ["reply", "who"] {
                let tag = format!("{{{{{k}}}}}");
                if s.contains(&tag) {
                    *s = s.replace(&tag, ctx[k].as_str().unwrap_or(""));
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| fill(x, ctx)),
        Value::Object(o) => o.values_mut().for_each(|x| fill(x, ctx)),
        _ => {}
    }
}

fn news_id(db: &Connection, event: &str) -> Option<i64> {
    db.query_row(
        "SELECT id FROM assistant_news WHERE event = ?1",
        [event],
        |r| r.get(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// The person's yes armed it: active from now, with the fingerprint of what it acts on at this moment.
pub fn arm(d: &Daemon, task: i64) -> Result<String, String> {
    let db = d.db();
    let t = tasks::get(&db, task).ok_or("it's gone")?;
    if t.state != "proposed" {
        return Err("it isn't waiting for a yes".into());
    }
    let mut then = t.then.clone();
    then["armed_at"] = json!(now());
    if let Some(h) = t.condition["head"].as_str() {
        then["fingerprint"] = json!(h);
    }
    tasks::set_then(&db, task, &then);
    tasks::set_state(&db, task, "active", None);
    Ok(format!(
        "Armed: {}",
        lower_first(&tasks::armed_sentence(
            &t.kind,
            &t.name(),
            &t.condition,
            then["what"].as_str().unwrap_or("")
        ))
    ))
}

fn past(what: &str) -> String {
    let w = what.trim();
    let (verb, rest) = w.split_once(' ').unwrap_or((w, ""));
    let v = match verb {
        "merge" => "merged".to_string(),
        "send" => "sent".into(),
        "tell" => "told".into(),
        "forward" => "forwarded".into(),
        "open" => "opened".into(),
        "start" => "started".into(),
        "ask" => "asked".into(),
        "move" => "moved".into(),
        "post" => "posted".into(),
        "do" => "did".into(),
        v if v.ends_with('e') => format!("{v}d"),
        v => format!("{v}ed"),
    };
    if rest.is_empty() {
        v
    } else {
        format!("{v} {rest}")
    }
}

pub fn first_sentence(s: &str, max: usize) -> String {
    let s = s.trim();
    let end = s
        .char_indices()
        .find(|(i, c)| matches!(c, '.' | '!' | '?') && s[*i + 1..].starts_with(' '))
        .map_or(s.len(), |(i, _)| i + 1);
    let one: String = s[..end].chars().take(max).collect();
    let one = one.trim().to_string();
    if one.ends_with(['.', '!', '?']) {
        one
    } else {
        format!("{one}.")
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        // "MFA is …" keeps its capitals; "The tests pass" doesn't.
        Some(f) if c.clone().next().is_some_and(char::is_lowercase) => {
            f.to_lowercase().collect::<String>() + c.as_str()
        }
        Some(f) => f.to_string() + c.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_are_cut_and_verbs_put_in_the_past() {
        assert_eq!(
            first_sentence("MFA is behind a flag. The tests pass.", 160),
            "MFA is behind a flag."
        );
        assert_eq!(first_sentence("Done with it", 160), "Done with it.");
        assert_eq!(past("merge it"), "merged it");
        assert_eq!(past("forward it to Jazer"), "forwarded it to Jazer");
        assert_eq!(lower_first("The tests pass"), "the tests pass");
        assert_eq!(lower_first("MFA is on"), "MFA is on");
    }

    #[test]
    fn an_armed_action_fills_in_what_the_event_brought() {
        let mut args = json!({"text": "Robin said: {{reply}}", "to": ["{{who}}"]});
        fill(&mut args, &json!({"reply": "use Redis", "who": "Robin"}));
        assert_eq!(
            args,
            json!({"text": "Robin said: use Redis", "to": ["Robin"]})
        );
    }
}
