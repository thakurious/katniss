//! T3 Code from the daemon (PLAN A19, the part A18's acceptance needs): find a thread by its title (the collector's
//! copy, no call), send it a prompt (a preview the person confirms), merge a PR through T3, and follow T3's events for
//! the tasks that watch a run or a PR (`assistant::watch`). Every send from Katniss is watched without being asked
//! (A18.6, D51 (2)); its reply is read whole when it ends (D61: no output schema, so the thread writes for the person).
//!
//! T3's milestones come live on its event stream (`events/stream`, one per milestone, the stateless 2026-07-28 protocol:
//! API-NOTES §7) and go to the watchers as they happen. Beside it, each thread she follows is read every 2 s while it
//! runs (its steps for the console; its end, should the stream be down). On its first read after a (re)start it
//! reconciles: each thread a live task watches is read
//! (`t3_thread_read`) and a run that settled while Katniss was away becomes the event it implies, once (A19.2). The
//! sign-in and the rest of T3 by voice are `t3_ops` (A19).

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
        // No output schema (D61): the thread answers you as it would, and she reads its reply.
        json!({"threadId": thread, "message": pl["text"], "mode": mode}),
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
        KICK.store(true, std::sync::atomic::Ordering::SeqCst);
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
    // Read at once, not at the follower's next pass.
    KICK.store(true, std::sync::atomic::Ordering::SeqCst);
    crate::assistant::engine::attention_changed();
}

/// Set when she starts following a thread: the follower reads it now.
static KICK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static STARTED: std::sync::Once = std::sync::Once::new();

/// Starts the poller and the event streams when T3 is switched on.
pub fn spawn(d: Arc<Daemon>) {
    // Always: the loops wait quietly until T3 runs and a sign-in is valid (the sign-in turns it on, A19.1).
    STARTED.call_once(|| {
        let d2 = d.clone();
        std::thread::Builder::new()
            .name("t3-follow".into())
            .spawn(move || poll_loop(&d2))
            .expect("t3 thread");
        for name in client::EVENTS {
            let d = d.clone();
            std::thread::Builder::new()
                .name(format!("t3-{name}"))
                .spawn(move || stream_loop(&d, name))
                .expect("t3 stream thread");
        }
    });
}

/// How many of the event streams are open now (the follower raises a question itself only when none is).
static STREAMING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How long one stream request lasts before it is opened again from its cursor (nothing is lost in between).
const STREAM_FOR: Duration = Duration::from_secs(300);

/// One milestone, live: T3's event stream, read on from its cursor whenever it ends; each event goes to the watchers
/// the moment it happens (A19.2; 2026-11-30: the poll this replaced was never answered, so a run's end waited for a
/// reconnect, up to a minute).
fn stream_loop(d: &Arc<Daemon>, name: &'static str) {
    use std::sync::atomic::Ordering;
    let mut cursor: Option<String> = None;
    let mut wait = Duration::from_secs(1);
    let mut said: Option<String> = None;
    let mut live_said = false;
    loop {
        let c = match connect(d) {
            Ok(c) => c,
            Err(_) => {
                std::thread::sleep(Duration::from_secs(30));
                continue;
            }
        };
        STREAMING.fetch_add(1, Ordering::SeqCst);
        let opened = std::time::Instant::now();
        let r = c.stream_events(name, cursor.as_deref(), STREAM_FOR, &mut |what, p| {
            if what == "active" && !live_said {
                eprintln!("katnissd: t3 events: {name} live");
                live_said = true;
            }
            if what == "event" {
                if let Some(mut ev) = milestone(&p["data"]) {
                    // A run's end carries no output: read what it returned (its own summary and next step).
                    if ev["type"] == "thread.run_settled" && ev["output"].is_null() {
                        if let Some(t) = ev["threadId"].as_str() {
                            if let Some(o) = run_output(&c, t, ev["runId"].as_str()) {
                                ev["output"] = o;
                            }
                        }
                    }
                    // A PR's wake names no head: read it, so an armed merge still sees a push since the yes (A18.7).
                    if ev["type"] == "pr.watch_wake" && ev["head"].is_null() {
                        if let Some(n) = ev["number"].as_i64() {
                            let mut args = json!({"number": n});
                            if let Some(t) = ev["threadId"].as_str() {
                                args["threadId"] = json!(t);
                            }
                            if let Ok(r) = c.call("pull_request_read", args) {
                                ev["head"] = r["headSha"]
                                    .as_str()
                                    .or_else(|| r["pullRequest"]["headSha"].as_str())
                                    .map_or(Value::Null, |h| json!(h));
                            }
                        }
                    }
                    crate::assistant::watch::t3_event(d, &ev);
                }
            }
        });
        STREAMING.fetch_sub(1, Ordering::SeqCst);
        match r {
            Ok(next) => {
                if said.take().is_some() {
                    eprintln!("katnissd: t3 events: {name} streaming again");
                }
                cursor = next.or(cursor);
                wait = Duration::from_secs(1);
                // A stream that ended at once is not opened again at once.
                if opened.elapsed() < Duration::from_secs(2) {
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
            Err(e) => {
                if said.as_deref() != Some(e.as_str()) {
                    eprintln!("katnissd: t3 events: {name}: {e}");
                    said = Some(e);
                }
                live_said = false;
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_secs(60));
            }
        }
    }
}

/// A milestone from T3's stream in the shape the watchers read (`assistant::watch::t3_event`). A run's end takes the
/// same id a reconcile or the follower gives it, so it is told once whoever sees it first; a pull request's wake names
/// its number and what its checks did.
pub fn milestone(data: &Value) -> Option<Value> {
    let kind = data["type"].as_str()?;
    let thread = data["threadId"].as_str().unwrap_or("");
    let mut ev = data.clone();
    match kind {
        "thread.run_settled" => {
            let run = data["runId"].as_str().unwrap_or("last");
            ev["id"] = json!(format!("reconcile:{thread}:{run}"));
        }
        "pr.watch_wake" if data["pullRequests"].is_array() => {
            ev["number"] = data["pullRequests"][0]["number"].clone();
            ev["ci"] = json!(match data["outcome"].as_str().unwrap_or("") {
                "completed" => "passed",
                "failed" => "failed",
                _ => "",
            });
            let summary = data["summary"].as_str().unwrap_or("").to_lowercase();
            if data["watchEnded"] == json!(true) && summary.contains("merged") {
                ev["state"] = json!("merged");
            } else if data["watchEnded"] == json!(true) && summary.contains("closed") {
                ev["state"] = json!("closed");
            }
        }
        _ => {}
    }
    Some(ev)
}

fn poll_loop(d: &Arc<Daemon>) {
    let mut reconciled = false;
    let mut client: Option<T3> = None;
    let mut wait = Duration::from_secs(1);
    loop {
        if client.is_none() {
            client = connect(d).ok();
            reconciled = false;
        }
        let Some(c) = client.as_ref() else {
            std::thread::sleep(Duration::from_secs(30));
            continue;
        };
        if !reconciled {
            reconcile(d, c);
            reconciled = true;
        }
        let tick = follow_tick(d, c);
        if tick.unreachable {
            // The server restarted or the session ended: connect again and reconcile (A19.2).
            client = None;
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_secs(60));
            continue;
        }
        wait = Duration::from_secs(1);
        // A thread running: read again in a moment (its steps for the console); nothing followed: now and then; a new
        // one followed: at once.
        let until = std::time::Instant::now()
            + if tick.running {
                FOLLOW_EVERY
            } else {
                Duration::from_secs(5)
            };
        while std::time::Instant::now() < until
            && !KICK.swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            std::thread::sleep(Duration::from_millis(100));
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
            let output = if r["output"].is_object() {
                Some(r["output"].clone())
            } else {
                run_output(c, thread, Some(run))
            };
            let ev = json!({"id": format!("reconcile:{thread}:{run}"), "type": "thread.run_settled",
                            "threadId": thread, "outcome": outcome, "output": output});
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
    /// When the run ended (T3's `recentRuns`), for its duration once done.
    pub ended: Option<i64>,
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

/// How often a followed thread is read again while it runs (a local call: what she says follows within seconds).
const FOLLOW_EVERY: Duration = Duration::from_secs(2);

/// What a pass of the follower saw.
#[derive(Debug, Default, Clone, Copy)]
struct Tick {
    /// A followed thread still runs or waits (read again soon).
    running: bool,
    /// Every read failed: T3 went away or the session ended.
    unreachable: bool,
}

fn unix_of(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.timestamp())
}

/// Reads each followed thread that is due; what changed is seen by the console and by her next message. A run that
/// ended (or a question it asks) becomes the event T3's stream would have sent, at once (the same event id a reconcile
/// uses, so it is told once).
fn follow_tick(d: &Arc<Daemon>, c: &T3) -> Tick {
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
    let mut tick = Tick::default();
    let (mut reads, mut failed) = (0, 0);
    let mut fire: Vec<Value> = Vec::new();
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
        if t.state != "done" {
            tick.running = true;
        }
        if !due || (t.state == "done" && settled) {
            continue;
        }
        reads += 1;
        let Ok(r) = c.call(
            "t3_thread_read",
            json!({"threadId": thread, "view": "activity", "limit": 12, "maxCharsPerItem": 240}),
        ) else {
            failed += 1;
            continue;
        };
        let th = &r["thread"];
        let status = th["status"].as_str().unwrap_or("");
        let state = state_of(status).to_string();
        // Ended or asking, and it is the run she follows: told now, not at the next reconnect.
        let was_running = live().get(thread).is_some_and(|l| l.state == "running");
        let run_now = th["latestRunId"].as_str().unwrap_or("");
        let ours = match t.condition["run"].as_str() {
            Some(w) if !w.is_empty() => run_now == w || was_running,
            _ => {
                was_running
                    || th["updatedAt"]
                        .as_str()
                        .and_then(unix_of)
                        .is_some_and(|u| u > t.created_at + 2)
            }
        };
        if ours && t.state != "done" {
            if let Some(outcome) = outcome_of(status) {
                fire.push(json!({"id": format!("reconcile:{thread}:{}", if run_now.is_empty() { "last" } else { run_now }),
                                 "type": "thread.run_settled", "threadId": thread, "outcome": outcome,
                                 "output": run_output(c, thread, Some(run_now))}));
            } else if state == "needs you"
                && t.state == "active"
                && STREAMING.load(std::sync::atomic::Ordering::SeqCst) == 0
            {
                fire.push(json!({"id": format!("follow:{thread}:{run_now}:asks"), "type": "thread.needs_input",
                                 "threadId": thread, "kind": "user_input"}));
            }
        }
        // T3's page is oldest first: the newest steps are its last items.
        let mut steps: Vec<String> = r["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(step_of)
            .collect::<Vec<_>>();
        steps.dedup();
        let steps: Vec<String> = steps
            .into_iter()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        // Done: its own last words, the summary she reports (not the first line of the page).
        let last_reply = if state != "running" {
            c.call("t3_thread_read", reply_read(thread))
                .ok()
                .and_then(|m| run_reply(&m))
        } else {
            None
        };
        let next = Live {
            thread: thread.to_string(),
            name: t.name(),
            stream: t.stream,
            state,
            // When this run started (T3's `recentRuns`), else when she began following it: a thread made hours ago
            // and sent a follow-up showed "199 min" (2026-11-30).
            started: r["recentRuns"]
                .as_array()
                .and_then(|runs| runs.iter().find(|x| x["runId"].as_str() == Some(run_now)))
                .and_then(|x| {
                    x["startedAt"]
                        .as_str()
                        .or_else(|| x["requestedAt"].as_str())
                })
                .and_then(unix_of)
                .or(Some(t.created_at)),
            ended: r["recentRuns"]
                .as_array()
                .and_then(|runs| runs.iter().find(|x| x["runId"].as_str() == Some(run_now)))
                .and_then(|x| x["completedAt"].as_str())
                .and_then(unix_of),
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
    // After what was read is kept (the news reads its last words from it).
    for ev in &fire {
        crate::assistant::watch::t3_event(d, ev);
    }
    if changed || !fire.is_empty() {
        crate::assistant::engine::attention_changed();
    }
    tick.unreachable = reads > 0 && failed == reads;
    tick
}

/// A T3 status in her words: running, needs you, failed, done.
fn state_of(status: &str) -> &'static str {
    match status {
        "running" | "starting" | "queued" | "preparing" => "running",
        "needs_input" | "waiting" => "needs you",
        "failed" | "error" => "failed",
        "interrupted" | "cancelled" | "rolled_back" => "stopped",
        "" => "unknown",
        _ => "done",
    }
}

/// How a run ended, for a status that says it did (none while it runs or waits).
fn outcome_of(status: &str) -> Option<&'static str> {
    match status {
        "completed" | "idle" | "settled" => Some("completed"),
        "failed" | "error" => Some("failed"),
        "interrupted" | "rolled_back" => Some("interrupted"),
        "cancelled" => Some("cancelled"),
        _ => None,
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
            // Running: how long so far; done: how long it took (it no longer counts up).
            let end = if l.state == "running" || l.state == "needs you" {
                n
            } else {
                l.ended.unwrap_or(n)
            };
            let mins = l.started.map(|s| (end - s).max(0) / 60);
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

/// One item of a thread's activity in a few words, or nothing (2026-11-30: a tool call showed as its raw JSON on the
/// card). Its thinking, checkpoints and the messages sent to it are left out; a tool call is named by what it did.
pub fn step_of(i: &Value) -> Option<String> {
    let first = |s: &str| crate::assistant::watch::first_sentence(s.trim(), 110);
    match i["type"].as_str().unwrap_or("") {
        "reasoning" | "checkpoint" | "user_message" => return None,
        "assistant_message" => {
            // Its first sentence, without the Markdown marks a reply opens with (**bold**, # heading, `code`).
            let plain = i["text"].as_str()?.replace("**", "").replace('`', "");
            let plain = plain.trim_start().trim_start_matches('#').trim_start();
            return Some(first(plain)).filter(|s| !s.is_empty());
        }
        _ => {}
    }
    // A title is already a few words: kept as written, at most 110 characters.
    if let Some(t) = i["title"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
        // A command's own line as its title ("$ cd /tmp/… && …", live 2026-11-30) says nothing to the person.
        if t.starts_with("$ ") || t.starts_with("> ") {
            return Some("Ran a command".into());
        }
        return Some(if t.chars().count() > 110 {
            format!("{}…", t.chars().take(109).collect::<String>())
        } else {
            t.to_string()
        });
    }
    let text = i["text"].as_str()?.trim();
    // A tool call as T3 shows it: {"toolName": …, "input": {…}} (often cut, so its name is read by hand).
    if text.starts_with('{') {
        let name = text
            .split("\"toolName\"")
            .nth(1)
            .and_then(|r| r.split('"').nth(1))
            .unwrap_or("");
        let tool = name.rsplit("__").next().unwrap_or(name);
        let failed = i["status"] == "failed";
        let words = match tool {
            "" => return None,
            "t3_submit_output" if failed => return None,
            "t3_submit_output" => "Handed back its result".to_string(),
            "Bash" | "bash" | "exec_command" | "shell" => "Ran a command".into(),
            "Read" | "read_file" => "Read a file".into(),
            "Edit" | "MultiEdit" | "Write" | "apply_patch" | "write_file" => "Edited files".into(),
            "Grep" | "Glob" | "search" => "Searched the code".into(),
            "WebFetch" | "WebSearch" | "web_search" => "Looked it up online".into(),
            "Task" | "Agent" => "Asked a helper".into(),
            "TodoWrite" => "Updated its plan".into(),
            t => format!("Used {}", t.trim_start_matches("t3_").replace('_', " ")),
        };
        return Some(if failed {
            format!("{words} (failed)")
        } else {
            words
        });
    }
    Some(first(text)).filter(|s| !s.is_empty())
}

/// The end of a thread's reply, as her news carries it: where a run asks its question or suggests what next (D61), at
/// most `max` characters, cut at a sentence or line, redacted like everything she reads (§1.6).
pub fn reply_tail(reply: &str, max: usize) -> String {
    let text = katniss_core::redact::redact(reply.trim()).text;
    let n = text.chars().count();
    if n <= max {
        return text;
    }
    let tail: String = text.chars().skip(n - max).collect();
    let start = tail
        .find(['\n', '.'])
        .map(|i| i + 1)
        .filter(|i| *i < tail.len() / 2)
        .unwrap_or(0);
    format!("…{}", tail[start..].trim_start())
}

/// The followed threads still in flight (running, or waiting for the person), oldest first: (name, state, started).
pub fn in_flight() -> Vec<(String, String, Option<i64>)> {
    let mut v: Vec<(String, String, Option<i64>)> = live()
        .values()
        .filter(|l| l.state == "running" || l.state == "needs you")
        .map(|l| (l.name.clone(), l.state.clone(), l.started))
        .collect();
    v.sort_by_key(|x| x.2.unwrap_or(0));
    v
}

/// What she knows of a followed thread (for the end-of-run news).
pub fn live_of(thread: &str) -> Option<Live> {
    live().get(thread).cloned()
}

/// A thread's last words, read now (a run that settled before the follower read its end).
pub fn last_words(d: &Daemon, thread: &str) -> Option<String> {
    let c = connect(d).ok()?;
    let m = c.call("t3_thread_read", reply_read(thread)).ok()?;
    run_reply(&m)
}

/// The read that holds a finished run's whole reply.
pub fn reply_read(thread: &str) -> Value {
    json!({"threadId": thread, "view": "messages", "limit": 12, "maxCharsPerItem": 12000})
}

/// What the latest run replied, whole: every message it wrote, oldest first (a run that answers with a table and then
/// "I've submitted the output" said both; 2026-11-30 she read only the last line and thought the numbers were hidden).
/// A page without run ids: its newest message.
pub fn run_reply(read: &Value) -> Option<String> {
    let items: Vec<&Value> = read["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| {
            i["type"] == "assistant_message"
                && i["text"].as_str().is_some_and(|s| !s.trim().is_empty())
        })
        .collect();
    let latest = read["thread"]["latestRunId"].as_str();
    let of_run: Vec<&str> = items
        .iter()
        .filter(|i| latest.is_some() && i["runId"].as_str() == latest)
        .filter_map(|i| i["text"].as_str())
        .collect();
    let whole = if of_run.is_empty() {
        items.last().and_then(|i| i["text"].as_str())?.to_string()
    } else {
        of_run.join("\n\n")
    };
    Some(capped(&whole))
}

/// At most this much of a run's reply reaches her: enough to summarise and pick the figures that matter, never so much
/// that it is copied out whole (2026-11-30: the person wants her summary, not the thread's output).
const REPLY_MAX: usize = 8000;

fn capped(text: &str) -> String {
    if text.chars().count() <= REPLY_MAX {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(REPLY_MAX).collect();
    if let Some(i) = cut.rfind('\n') {
        cut.truncate(i);
    }
    cut.push_str("\n… (the rest is in the thread)");
    cut
}

/// What a finished run returned against the output schema it was sent with (`said`, `needs_you`, `next`), read with
/// `t3_thread_wait`, which answers at once for a run that has ended (API-NOTES §7); none when it submitted nothing.
pub fn run_output(c: &T3, thread: &str, run: Option<&str>) -> Option<Value> {
    let mut args = json!({"threadId": thread, "timeoutMs": 1000});
    if let Some(r) = run.filter(|r| !r.is_empty() && *r != "last") {
        args["runId"] = json!(r);
    }
    let r = c.call("t3_thread_wait", args).ok()?;
    r.get("output").filter(|o| o.is_object()).cloned()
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

#[cfg(test)]
mod milestone_tests {
    use super::*;

    /// T3's milestones (as its stream sends them, API-NOTES §7) in the watchers' shape: a run's end takes the id a
    /// reconcile gives it (told once, whoever sees it first); a pull request's wake names its number and checks.
    #[test]
    fn milestones_take_the_watchers_shape() {
        let ev = milestone(
            &json!({"id": "m1", "type": "thread.run_settled", "threadId": "t-1", "runId": "run-9",
                                   "outcome": "completed", "isSubagentChild": false}),
        )
        .unwrap();
        assert_eq!(ev["id"], "reconcile:t-1:run-9");
        assert_eq!(ev["outcome"], "completed");
        let ev = milestone(&json!({"id": "m2", "type": "pr.watch_wake", "threadId": "t-1", "isSubagentChild": false,
                                   "pullRequests": [{"host": "github.com", "repository": "o/r", "number": 412}],
                                   "outcome": "completed", "summary": "Checks passed and it was merged.", "watchEnded": true}))
        .unwrap();
        assert_eq!(ev["number"], 412);
        assert_eq!(ev["ci"], "passed");
        assert_eq!(ev["state"], "merged");
        let ev = milestone(
            &json!({"id": "m3", "type": "thread.needs_input", "threadId": "t-1", "requestId": "r1",
                                   "kind": "user_input", "isSubagentChild": false}),
        )
        .unwrap();
        assert_eq!(ev["id"], "m3");
        assert!(milestone(&json!({"threadId": "t-1"})).is_none());
    }

    /// T3's activity in a few words: thinking and checkpoints left out, a tool call named by what it did, never its
    /// JSON (2026-11-30, the analytics thread's card).
    #[test]
    fn activity_items_read_as_steps() {
        let tool = |name: &str, status: &str| {
            json!({"type": "dynamic_tool", "status": status, "title": null,
                   "text": format!("{{\n  \"toolName\": \"{name}\",\n  \"input\": {{\n    \"json\": \"{{\\\"said")})
        };
        assert_eq!(
            step_of(&json!({"type": "reasoning", "title": "Thinking", "text": "I need to"})),
            None
        );
        assert_eq!(step_of(&json!({"type": "checkpoint", "text": "[]"})), None);
        assert_eq!(
            step_of(&tool("mcp__t3-code__t3_submit_output", "failed")),
            None
        );
        assert_eq!(
            step_of(&tool("mcp__t3-code__t3_submit_output", "completed")).as_deref(),
            Some("Handed back its result")
        );
        assert_eq!(
            step_of(&tool("Bash", "completed")).as_deref(),
            Some("Ran a command")
        );
        assert_eq!(
            step_of(&tool("mcp__github__create_issue", "failed")).as_deref(),
            Some("Used create issue (failed)")
        );
        assert_eq!(
            step_of(&json!({"type": "tool", "title": "Read webhook.ts", "status": "completed"}))
                .as_deref(),
            Some("Read webhook.ts")
        );
        let said = step_of(
            &json!({"type": "assistant_message", "text": "Found the cause in the logs. More."}),
        )
        .unwrap();
        assert!(said.starts_with("Found the cause in the logs"), "{said}");
        let bold = step_of(
            &json!({"type": "assistant_message", "text": "**The skipped rows were all YouTube.** More."}),
        )
        .unwrap();
        assert!(
            bold.starts_with("The skipped rows were all YouTube"),
            "{bold}"
        );
        assert_eq!(
            step_of(&json!({"type": "command_execution", "title": "$ cd /tmp/x && grep -c skip run.log"}))
                .as_deref(),
            Some("Ran a command"),
            "{bold}"
        );
    }

    /// A run's reply reaches her whole when short, cut at a line past 8 000 characters (hers to summarise, not copy).
    #[test]
    fn a_long_reply_is_cut_at_a_line() {
        let row = "| 11-23 | 6,517,280 | 23,345,379 |\n";
        let long = row.repeat(600);
        let read = json!({"thread": {"latestRunId": "r2"}, "items": [
            {"type": "assistant_message", "runId": "r1", "text": "older"},
            {"type": "assistant_message", "runId": "r2", "text": long}]});
        let r = run_reply(&read).unwrap();
        assert!(r.chars().count() <= REPLY_MAX + 40, "{}", r.len());
        assert!(
            r.ends_with("(the rest is in the thread)"),
            "{}",
            &r[r.len() - 60..]
        );
        assert!(
            r.lines().rev().nth(1).unwrap().ends_with('|'),
            "cut at a line"
        );
        let short = json!({"thread": {"latestRunId": "r2"}, "items": [
            {"type": "assistant_message", "runId": "r2", "text": "Done."},
            {"type": "assistant_message", "runId": "r2", "text": "I've submitted the output."}]});
        assert_eq!(
            run_reply(&short).unwrap(),
            "Done.\n\nI've submitted the output."
        );
    }
}
