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
    // T3's send takes the prompt as `message` (2026-11-30: "Unknown argument \"text\"").
    let r = t3.call(
        "t3_thread_send",
        json!({"threadId": thread, "message": pl["text"], "mode": mode, "outputSchema": client::output_schema()}),
    )?;
    let name = pl["name"].as_str().unwrap_or("the thread");
    follow(
        d,
        thread,
        name,
        pl["conversation"].as_i64(),
        a.action.id,
        r["runId"].as_str().or_else(|| r["turnId"].as_str()),
    );
    Ok(
        json!({"sent": true, "thread": thread, "said": format!("Sent. I'll tell you when {name} is done.")}),
    )
}

/// She follows a thread she started or sent to (A18.6, A24): one watch per thread (a second send keeps the first),
/// remembering whether it was asked for by voice or typed (a typed one reports back as text only, D58 (5)).
pub fn follow(
    d: &Daemon,
    thread: &str,
    name: &str,
    conversation: Option<i64>,
    action: i64,
    run: Option<&str>,
) {
    if thread.is_empty() {
        return;
    }
    let db = d.db();
    let live = crate::assistant::tasks::list(&db, &["active", "needs_you", "proposed"]);
    let mode = if crate::assistant::director::text_turn() {
        "text"
    } else {
        "voice"
    };
    if let Some(t) = live
        .iter()
        .find(|t| t.kind == "watch_t3_run" && t.condition["thread"] == thread)
    {
        // Already followed: the newest run is the one to report.
        let _ = db.execute(
            "UPDATE assistant_tasks SET condition = json_set(condition, '$.run', ?2), updated_at = ?3 WHERE id = ?1",
            rusqlite::params![t.id, run, now()],
        );
        return;
    }
    let cfg = config(d);
    let _ = crate::assistant::tasks::create(
        &db,
        &crate::assistant::tasks::New {
            kind: "watch_t3_run",
            subject: json!({"kind": "t3_thread", "id": thread, "name": name}),
            origin: json!({"conversation": conversation, "action": action, "mode": mode}),
            state: "active",
            condition: json!({"thread": thread, "run": run}),
            then: json!({"mode": "ask"}),
            stream: conversation,
            expires_at: Some(now() + cfg.assistant.watch_hours as i64 * 3600),
        },
        now(),
    );
    drop(db);
    crate::assistant::engine::attention_changed();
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
                follow_tick(d, c);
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

// ---- following her threads live (A24) -----------------------------------------------------------------------------

/// A thread she follows, as last read: its state, its newest steps (newest last), its branch and PRs, and when done its
/// final message. Read every few seconds while it is followed; one line of it is in her context, the whole of it is a
/// card in the tab that started it.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub thread: String,
    pub name: String,
    pub stream: Option<i64>,
    pub state: String,
    pub started: Option<i64>,
    pub updated: Option<i64>,
    pub steps: Vec<String>,
    pub branch: Option<String>,
    pub prs: i64,
    pub last_reply: Option<String>,
    pub read_at: Option<std::time::Instant>,
}

static LIVE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Live>>> =
    std::sync::LazyLock::new(Default::default);

fn live() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, Live>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner())
}

/// How often a followed thread is read again.
const FOLLOW_EVERY: Duration = Duration::from_secs(8);

fn unix_of(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.timestamp())
}

/// Reads each followed thread that is due; what changed is seen by the console and by her next message.
fn follow_tick(d: &Arc<Daemon>, c: &T3) {
    let followed: Vec<crate::assistant::tasks::Task> =
        crate::assistant::tasks::list(&d.db(), &["active", "needs_you", "done"])
            .into_iter()
            .filter(|t| t.kind == "watch_t3_run")
            .filter(|t| t.state != "done" || now() - t.updated_at < 3600)
            .collect();
    let keep: Vec<String> = followed
        .iter()
        .filter_map(|t| t.condition["thread"].as_str().map(str::to_string))
        .collect();
    live().retain(|k, _| keep.contains(k));
    let mut changed = false;
    for t in &followed {
        let Some(thread) = t.condition["thread"].as_str() else {
            continue;
        };
        let due = live()
            .get(thread)
            .and_then(|l| l.read_at)
            .is_none_or(|r| r.elapsed() >= FOLLOW_EVERY);
        let settled = live()
            .get(thread)
            .is_some_and(|l| l.state != "running" && l.last_reply.is_some());
        if !due || (t.state == "done" && settled) {
            continue;
        }
        let Ok(r) = c.call(
            "t3_thread_read",
            json!({"threadId": thread, "view": "activity", "limit": 12, "maxCharsPerItem": 240}),
        ) else {
            continue;
        };
        let th = &r["thread"];
        let state = match th["status"].as_str().unwrap_or("") {
            "running" | "starting" | "queued" => "running",
            "needs_input" | "waiting" => "needs you",
            "failed" | "error" => "failed",
            "" => "unknown",
            _ => "done",
        }
        .to_string();
        // T3's page is oldest first: the newest steps are its last items.
        let steps: Vec<String> = r["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| {
                i["title"]
                    .as_str()
                    .or_else(|| i["text"].as_str())
                    .map(|s| crate::assistant::watch::first_sentence(s.trim(), 110))
            })
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        // Done: its own last words, the summary she reports (not the first line of the page).
        let last_reply = if state != "running" {
            c.call(
                "t3_thread_read",
                json!({"threadId": thread, "view": "messages", "limit": 6, "maxCharsPerItem": 1500}),
            )
            .ok()
            .and_then(|m| {
                m["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .rev()
                    .find(|i| {
                        i["type"] == "assistant_message"
                            && i["text"].as_str().is_some_and(|s| !s.trim().is_empty())
                    })
                    .and_then(|i| i["text"].as_str().map(str::to_string))
            })
        } else {
            None
        };
        let next = Live {
            thread: thread.to_string(),
            name: t.name(),
            stream: t.stream,
            state,
            started: th["createdAt"].as_str().and_then(unix_of),
            updated: th["updatedAt"].as_str().and_then(unix_of),
            steps,
            branch: th["branch"].as_str().map(str::to_string),
            prs: th["openPullRequestCount"].as_i64().unwrap_or(0),
            last_reply,
            read_at: Some(std::time::Instant::now()),
        };
        let mut g = live();
        let was = g.get(thread);
        if was.is_none_or(|w| {
            w.state != next.state
                || w.steps != next.steps
                || w.prs != next.prs
                || w.last_reply != next.last_reply
        }) {
            changed = true;
        }
        g.insert(thread.to_string(), next);
    }
    if changed {
        crate::assistant::engine::attention_changed();
    }
}

/// The threads followed for a tab, as the console's `thread` cards (newest first).
pub fn live_cards(stream: i64) -> Vec<Value> {
    let mut v: Vec<Live> = live()
        .values()
        .filter(|l| l.stream == Some(stream))
        .cloned()
        .collect();
    v.sort_by_key(|l| std::cmp::Reverse(l.started.unwrap_or(0)));
    let n = now();
    v.into_iter()
        .take(3)
        .map(|l| {
            let mins = l.started.map(|s| (n - s).max(0) / 60);
            json!({"type": "thread", "thread": l.thread, "title": l.name, "state": l.state, "minutes": mins,
                   "steps": l.steps, "branch": l.branch, "prs": l.prs,
                   "summary": l.last_reply.as_deref().map(|r| crate::assistant::watch::first_sentence(r, 240))})
        })
        .collect()
}

/// One line per followed thread, for her context (the newest five).
pub fn live_lines() -> Vec<String> {
    let mut v: Vec<Live> = live().values().cloned().collect();
    v.sort_by_key(|l| std::cmp::Reverse(l.updated.unwrap_or(0)));
    let n = now();
    v.into_iter()
        .take(5)
        .map(|l| {
            let mins = l
                .started
                .map(|s| format!(", {} min in", (n - s).max(0) / 60))
                .unwrap_or_default();
            let mut s = format!("\"{}\" ({}{mins}", l.name, l.state);
            if let Some(b) = &l.branch {
                s.push_str(&format!(", branch {b}"));
            }
            if l.prs > 0 {
                s.push_str(&format!(", {} open PR", l.prs));
            }
            s.push(')');
            if let Some(step) = l.steps.last() {
                s.push_str(&format!("; now: {step}"));
            }
            if let Some(r) = &l.last_reply {
                s.push_str(&format!(
                    "; its last words: {}",
                    crate::assistant::watch::first_sentence(r, 300)
                ));
            }
            s
        })
        .collect()
}

/// What she knows of a followed thread (for the end-of-run news).
pub fn live_of(thread: &str) -> Option<Live> {
    live().get(thread).cloned()
}

/// A thread's last words, read now (a run that settled before the follower read its end).
pub fn last_words(d: &Daemon, thread: &str) -> Option<String> {
    let c = connect(d).ok()?;
    let m = c
        .call(
            "t3_thread_read",
            json!({"threadId": thread, "view": "messages", "limit": 6, "maxCharsPerItem": 1500}),
        )
        .ok()?;
    m["items"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|i| {
            i["type"] == "assistant_message"
                && i["text"].as_str().is_some_and(|s| !s.trim().is_empty())
        })
        .and_then(|i| i["text"].as_str().map(str::to_string))
}

/// A run settled: what she knows of the thread says so at once (not "running" until the next read).
pub fn settled(thread: &str, outcome: &str, last_reply: Option<String>) {
    if let Some(l) = live().get_mut(thread) {
        l.state = if outcome == "completed" {
            "done".into()
        } else {
            outcome.to_string()
        };
        if last_reply.is_some() {
            l.last_reply = last_reply;
        }
    }
}
