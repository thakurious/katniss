//! T3 Code from the daemon (PLAN A19, the part A18's acceptance needs): find a thread by its title (the collector's
//! copy, no call), send it a prompt (a preview the person confirms), merge a PR through T3, and follow T3's events for
//! the tasks that watch a run or a PR (`assistant::watch`). Every send from Katniss is watched without being asked
//! (A18.6, D51 (2)) and asks the run to end with its own spoken summary (`outputSchema`, D51 (9)).
//!
//! The poller reads `events/poll` every `t3.poll_secs`; on its first read after a (re)start it reconciles: each thread
//! a live task watches is read (`t3_thread_read`) and a run that settled while Katniss was away becomes the event it
//! implies, once (A19.2). The sign-in and the rest of T3 by voice are `t3_ops` (A19).

use std::sync::Arc;
use std::time::Duration;

use katniss_connect::t3::{self as client, T3};
use katniss_core::proto::Code;
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::{now, Daemon};

fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

fn str_of<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn config(d: &Daemon) -> katniss_core::config::Config {
    katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone())
}

/// The client, when T3 runs and the sign-in is valid. A valid sign-in is what turns T3 on (A19.1: the sign-in writes
/// no setting, the running daemon refuses keys it doesn't know); `t3.enabled` still turns it on by hand.
pub fn connect(d: &Daemon) -> Result<T3, String> {
    use katniss_connect::t3_signin::{status, SignIn};
    let cfg = config(d);
    let url = client::endpoint(&cfg.t3.url, &d.paths.home)
        .ok_or("T3 isn't running: I can't find its server")?;
    let secrets = katniss_connect::secrets::from_config(&cfg.social.secrets, &d.paths.config_dir);
    match status(secrets.as_ref(), now()) {
        SignIn::Missing => Err("I'm not signed in to T3 yet: say \"sign in to T3\"".into()),
        SignIn::Expired => Err("my T3 sign-in ran out: say \"sign in to T3\" to renew it".into()),
        SignIn::Valid { .. } => {
            let token = secrets.get(client::TOKEN).ok_or("sign in to T3 first")?;
            Ok(T3::new(&url, &token))
        }
    }
}

/// `t3_threads {query?, limit?}`: coding threads by title, newest first, from the collector's copy (no call).
pub fn threads(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(1, 50) as i64;
    let q = str_of(p, "query").unwrap_or("");
    let db = d.db();
    let words = crate::assistant::orchestra::content_words(q);
    let rows: Vec<(String, String, Option<String>, i64)> = db
        .prepare(
            "SELECT json_extract(meta,'$.t3.thread_id'), COALESCE(json_extract(meta,'$.t3.title'), title),
                    json_extract(meta,'$.t3.project'), COALESCE(last_at, 0)
             FROM sessions WHERE json_extract(meta,'$.t3.thread_id') IS NOT NULL
               AND COALESCE(json_extract(meta,'$.t3.deleted'), 0) = 0
             ORDER BY last_at DESC LIMIT 500",
        )
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect())
        .map_err(|e: rusqlite::Error| (Code::Internal, e.to_string()))?;
    let found: Vec<Value> = rows
        .into_iter()
        .filter(|(_, title, project, _)| {
            words.is_empty() || {
                let names = crate::assistant::orchestra::content_words(&format!(
                    "{title} {}",
                    project.clone().unwrap_or_default()
                ));
                words.iter().any(|w| {
                    names
                        .iter()
                        .any(|n| n == w || (w.len() >= 4 && n.starts_with(w.as_str())))
                })
            }
        })
        .take(limit as usize)
        .map(|(id, title, project, at)| {
            json!({"thread": id, "title": title, "project": project,
                   "when": crate::assistant::tasks::words_ago(at, &d.clock)})
        })
        .collect();
    let n = found.len();
    let said = match n {
        0 => "I don't see a thread like that.".to_string(),
        1 => format!(
            "The thread \u{201c}{}\u{201d}.",
            found[0]["title"].as_str().unwrap_or("")
        ),
        n => format!("{n} threads."),
    };
    Ok(json!({"threads": found, "count": n, "said": said}))
}

/// `t3_send {thread, text, how?}`: a prompt for a coding thread, as a preview the person confirms (its full text
/// shown). On the yes it is sent, and a task watches the run.
pub fn send(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let said =
        str_of(p, "thread").ok_or_else(|| bad("\"thread\" (which coding thread) is required"))?;
    let text = str_of(p, "text").ok_or_else(|| bad("\"text\" (the prompt) is required"))?;
    let how = str_of(p, "how").unwrap_or("auto");
    if !matches!(how, "auto" | "after" | "now") {
        return Err(bad(
            "\"how\" is auto, after (queued) or now (steers the running turn)",
        ));
    }
    let db = d.db();
    let (id, title) = crate::assistant::tasks::t3_thread(&db, said).ok_or_else(|| {
        bad(format!(
            "I can't find a thread called \u{201c}{said}\u{201d}."
        ))
    })?;
    let name = crate::assistant::tasks::said_thread(said)
        .unwrap_or_else(|| crate::assistant::tasks::thread_name(&title));
    // What Katniss adds to a prompt reaches a model through T3: redacted first (§1.6, A19.7).
    let text = katniss_core::redact::redact(text).text;
    let preview = format!("**To:** {title} (T3)\n\n{text}");
    let payload = json!({"thread": id, "title": title, "name": name, "text": text, "how": how,
                         "conversation": p.get("conversation").and_then(Value::as_i64)});
    let dedupe = format!("t3_send:{id}:{}", sha(&text));
    let (action, _) = katniss_core::integrations::propose(
        &db,
        &katniss_core::integrations::NewPending {
            integration: "t3",
            kind: "send",
            title: &format!("Prompt for {name}"),
            preview: &preview,
            payload: payload.clone(),
            created_by: "katniss",
            todo_id: None,
            dedupe: Some(&dedupe),
        },
        now(),
    )
    .map_err(|e| (Code::Internal, e.to_string()))?;
    Ok(
        json!({"action": action, "title": format!("Prompt for {name}"), "preview": preview,
              "said": format!("I'll ask {name}: {}. Send it?", crate::assistant::watch::first_sentence(&text, 120).trim_end_matches('.'))}),
    )
}

fn sha(s: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    format!("{:012x}", h.finish() & 0xffff_ffff_ffff)
}

/// `t3_pr_merge {pr, thread?}`: merges a pull request through T3 (a system action: the person's yes, or an armed
/// action they confirmed ahead).
pub fn pr_merge(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let said = p
        .get("pr")
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string())
        })
        .ok_or_else(|| bad("\"pr\" (the pull request's number) is required"))?;
    let number: i64 = said
        .split(|c: char| !c.is_ascii_digit())
        .find(|w| !w.is_empty())
        .and_then(|w| w.parse().ok())
        .ok_or_else(|| bad("Which pull request? Say its number."))?;
    let t3 = connect(d).map_err(|e| (Code::NotReady, e))?;
    let mut args = json!({"number": number});
    if let Some(t) = str_of(p, "thread") {
        args["threadId"] = json!(t);
    }
    if let Some(r) = str_of(p, "repository") {
        args["repository"] = json!(r);
    }
    // T3 merges only the head it was shown (`expectedHeadSha`, API-NOTES): read it first, so a push since the
    // person's yes is never merged unseen.
    let read = t3
        .call("pull_request_read", args.clone())
        .map_err(|e| (Code::Internal, e))?;
    let head = read["headSha"]
        .as_str()
        .or_else(|| read["pullRequest"]["headSha"].as_str())
        .ok_or((Code::Internal, format!("T3 didn't say PR {number}'s head")))?;
    args["expectedHeadSha"] = json!(head);
    t3.call("pull_request_merge", args)
        .map_err(|e| (Code::Internal, e))?;
    Ok(json!({"pr": number, "merged": true, "said": format!("Merged PR {number}.")}))
}

/// The person confirmed a T3 preview: send it, and watch the run (A18.6).
pub fn confirmed(d: &Daemon, a: &katniss_core::integrations::Confirmed) -> Result<Value, String> {
    let pl = &a.action.payload;
    let t3 = connect(d)?;
    let thread = pl["thread"].as_str().ok_or("no thread")?;
    let mode = match pl["how"].as_str() {
        Some("after") => "queue",
        Some("now") => "steer",
        _ => "auto",
    };
    let r = t3.call(
        "t3_thread_send",
        json!({"threadId": thread, "text": pl["text"], "mode": mode, "outputSchema": client::output_schema()}),
    )?;
    let db = d.db();
    let name = pl["name"].as_str().unwrap_or("the thread");
    let cfg = config(d);
    let _ = crate::assistant::tasks::create(
        &db,
        &crate::assistant::tasks::New {
            kind: "watch_t3_run",
            subject: json!({"kind": "t3_thread", "id": thread, "name": name}),
            origin: json!({"conversation": pl["conversation"], "action": a.action.id}),
            state: "active",
            condition: json!({"thread": thread, "run": r["runId"].as_str().or_else(|| r["turnId"].as_str())}),
            then: json!({"mode": "ask"}),
            stream: pl["conversation"].as_i64(),
            expires_at: Some(now() + cfg.assistant.watch_hours as i64 * 3600),
        },
        now(),
    );
    drop(db);
    crate::assistant::engine::attention_changed();
    Ok(
        json!({"sent": true, "thread": thread, "said": format!("Sent. I'll tell you when {name} is done.")}),
    )
}

static STARTED: std::sync::Once = std::sync::Once::new();

/// Starts the poller when T3 is switched on.
pub fn spawn(d: Arc<Daemon>) {
    // Always: the loop waits quietly until T3 runs and a sign-in is valid (the sign-in turns it on, A19.1).
    STARTED.call_once(|| {
        std::thread::Builder::new()
            .name("t3-events".into())
            .spawn(move || poll_loop(&d))
            .expect("t3 thread");
    });
}

fn poll_loop(d: &Arc<Daemon>) {
    let mut cursor: Option<String> = None;
    let mut reconciled = false;
    let mut client: Option<T3> = None;
    let mut wait = Duration::from_secs(1);
    loop {
        let every = Duration::from_secs(config(d).t3.poll_secs.max(1));
        if client.is_none() {
            client = connect(d).ok();
            reconciled = false;
        }
        let Some(c) = client.as_ref() else {
            std::thread::sleep(every.max(Duration::from_secs(30)));
            continue;
        };
        if !reconciled {
            reconcile(d, c);
            reconciled = true;
        }
        match c.poll(cursor.as_deref()) {
            Ok((events, next)) => {
                cursor = next;
                for ev in &events {
                    crate::assistant::watch::t3_event(d, ev);
                }
                wait = Duration::from_secs(1);
                std::thread::sleep(every);
            }
            Err(e) => {
                eprintln!("katnissd: t3 events: {e}");
                // The server restarted or the session ended: connect again and reconcile (A19.2).
                client = None;
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_secs(60));
            }
        }
    }
}

/// After a (re)connect: every thread a live task watches is read; a run that settled while away becomes its event.
fn reconcile(d: &Arc<Daemon>, c: &T3) {
    let live = crate::assistant::tasks::list(&d.db(), &["active", "needs_you"]);
    for t in live.iter().filter(|t| t.kind == "watch_t3_run") {
        let Some(thread) = t.condition["thread"].as_str() else {
            continue;
        };
        // T3's thread read has the views `messages` and `activity`; its status is in `thread` (API-NOTES, A19).
        let Ok(r) = c.call(
            "t3_thread_read",
            json!({"threadId": thread, "limit": 1, "maxCharsPerItem": 2000}),
        ) else {
            continue;
        };
        let status = r["thread"]["status"]
            .as_str()
            .or_else(|| r["status"].as_str())
            .unwrap_or("");
        if matches!(
            status,
            "completed" | "failed" | "interrupted" | "cancelled" | "idle" | "settled"
        ) {
            let outcome = if status == "idle" || status == "settled" {
                "completed"
            } else {
                status
            };
            let run = r["thread"]["latestRunId"]
                .as_str()
                .or_else(|| r["runId"].as_str())
                .unwrap_or("last");
            let ev = json!({"id": format!("reconcile:{thread}:{run}"), "type": "thread.run_settled",
                            "threadId": thread, "outcome": outcome, "output": r["output"]});
            crate::assistant::watch::t3_event(d, &ev);
        }
    }
}
