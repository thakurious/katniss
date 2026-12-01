//! T3 Code by voice (PLAN A19.3–A19.4, A19.7, D50): the capabilities over T3's outside-agents MCP that don't need A18's
//! engine. Reads run at once; local changes run and carry their undo in the reply (`undo`); anything that tells a coding
//! agent something, runs CI or adds a project is a preview the person confirms (integration `t3`, confirmed in
//! [`confirmed`]); stopping a run and removing a project are `system` (held by the gate for the person's yes).
//!
//! Names resolve here (A19.4): a thread by its title, branch or PR from the collector's copy of T3 (no call), then by
//! T3's own search (message text) only when names don't settle it; a project by its title, folder or repository
//! (owner/name) from T3's project list. Close candidates come back as a question with up to three choices, each with
//! its state, and nothing is done.
//!
//! `t3_threads`, `t3_send` and `t3_pr_merge` are A18's (`crate::t3`, branch `a18-streams`); the watch a start or a
//! send makes (A18.6) and the events (A19.2) join them when the branches merge.

use std::sync::Arc;

use katniss_connect::t3::{self as client, T3};
use katniss_connect::t3_signin::{self as signin, SignIn};
use katniss_core::integrations as integ;
use katniss_core::proto::Code;
use katniss_core::redact::redact;
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::{now, Daemon};

// ---- the connection --------------------------------------------------------------------------------------------

/// What the ops need from T3: one tool call. The real client, or a recorded fake in tests.
pub trait Tools: Send + Sync {
    fn call(&self, tool: &str, args: Value) -> Result<Value, String>;
}

impl Tools for T3 {
    fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        T3::call(self, tool, args)
    }
}

pub(crate) fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

pub(crate) fn failed(e: String) -> (Code, String) {
    if e.contains("sign in to T3 again") {
        (Code::NotReady, e)
    } else {
        (Code::Io, e)
    }
}

pub(crate) fn str_of<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn bool_of(p: &Map<String, Value>, k: &str) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn config(d: &Daemon) -> katniss_core::config::Config {
    katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone())
}

fn secrets(d: &Daemon) -> Box<dyn katniss_connect::secrets::Secrets> {
    katniss_connect::secrets::from_config(&config(d).social.secrets, &d.paths.config_dir)
}

fn origin(d: &Daemon) -> Option<String> {
    client::endpoint(&config(d).t3.url, &d.paths.home).map(|u| signin::origin_of(&u))
}

/// The connection, when T3 is on, running and signed in.
pub fn tools(d: &Daemon) -> Result<Arc<dyn Tools>, (Code, String)> {
    let url = client::endpoint(&config(d).t3.url, &d.paths.home).ok_or((
        Code::NotReady,
        "T3 isn't running: I can't find its server".to_string(),
    ))?;
    let s = secrets(d);
    match signin::status(s.as_ref(), now()) {
        SignIn::Missing => Err((
            Code::NotReady,
            "I'm not signed in to T3 yet: say \"sign in to T3\"".into(),
        )),
        SignIn::Expired => Err((
            Code::NotReady,
            "my T3 sign-in ran out: say \"sign in to T3\" to renew it".into(),
        )),
        SignIn::Valid { .. } => {
            let token = s.get(client::TOKEN).unwrap_or_default();
            Ok(Arc::new(T3::new(&url, &token)))
        }
    }
}

// ---- words -----------------------------------------------------------------------------------------------------

/// The spoken state of a thread (A19.4): running, waiting for you, done, failed, stopped, queued.
pub fn state_word(t: &Value) -> &'static str {
    if t["pendingRequestCount"].as_i64().unwrap_or(0) > 0 {
        return "waiting for you";
    }
    match t["status"].as_str().unwrap_or("") {
        "waiting" => "waiting for you",
        "preparing" | "starting" | "running" => "running",
        "queued" => "queued",
        "completed" => "done",
        "failed" => "failed",
        "interrupted" | "cancelled" => "stopped",
        "rolled_back" => "rolled back",
        "idle" if t["runCount"].as_i64().unwrap_or(1) == 0 => "not started",
        _ => "done",
    }
}

/// Needs-you first, then running, then the rest (A19.4's tie rule).
fn urgency(t: &Value) -> u8 {
    match state_word(t) {
        "waiting for you" => 0,
        "running" | "queued" => 1,
        "failed" => 2,
        _ => 3,
    }
}

fn ts_of(iso: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|t| t.timestamp())
}

/// "5 minutes ago", "yesterday", "3 days ago".
pub fn ago(ts: i64, now: i64) -> String {
    let s = (now - ts).max(0);
    let n = |v: i64, unit: &str| {
        if v == 1 {
            format!("a {unit} ago").replace("a hour", "an hour")
        } else {
            format!("{v} {unit}s ago")
        }
    };
    match s {
        0..=59 => "just now".into(),
        60..=3_599 => n(s / 60, "minute"),
        3_600..=86_399 => n(s / 3_600, "hour"),
        86_400..=172_799 => "yesterday".into(),
        _ => n(s / 86_400, "day"),
    }
}

fn when_of(t: &Value, now: i64) -> String {
    t["updatedAt"]
        .as_str()
        .and_then(ts_of)
        .map(|ts| ago(ts, now))
        .unwrap_or_default()
}

fn count_words(n: usize) -> String {
    const W: [&str; 11] = [
        "no", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    W.get(n).map_or_else(|| n.to_string(), |w| (*w).to_string())
}

/// The first letter up, for a count at the start of a sentence.
fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| {
        f.to_uppercase().collect::<String>() + c.as_str()
    })
}

/// A thread's title as she says it: in italics on screen, plain in speech.
fn name(t: &str) -> String {
    let t = t.trim();
    if t.is_empty() {
        "the thread".into()
    } else {
        t.to_string()
    }
}

fn first_sentence(text: &str, max: usize) -> String {
    let t = text.trim();
    let end = t
        .char_indices()
        .find(|&(i, c)| matches!(c, '.' | '!' | '?' | '\n') && i > 10)
        .map_or(t.len(), |(i, c)| i + c.len_utf8());
    let s = t[..end].trim();
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max).collect();
        format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |(a, _)| a))
    }
}

fn clean(text: &str) -> String {
    redact(text).text
}

// ---- finding things (A19.4) ------------------------------------------------------------------------------------

/// A thread Katniss knows from the collector's copy of T3.
#[derive(Debug, Clone)]
struct Known {
    id: String,
    title: String,
    project: String,
    branch: String,
    last_at: i64,
}

fn known(d: &Daemon) -> Vec<Known> {
    let db = d.db();
    let Ok(mut st) = db.prepare(
        "SELECT json_extract(meta,'$.t3.thread_id'), COALESCE(json_extract(meta,'$.t3.title'), title, ''),
                COALESCE(json_extract(meta,'$.t3.project'), ''), COALESCE(json_extract(meta,'$.t3.branch'), branch, ''),
                COALESCE(last_at, 0)
         FROM sessions WHERE json_extract(meta,'$.t3.thread_id') IS NOT NULL
           AND COALESCE(json_extract(meta,'$.t3.deleted'), 0) = 0
         ORDER BY last_at DESC LIMIT 2000",
    ) else {
        return Vec::new();
    };
    st.query_map([], |r| {
        Ok(Known {
            id: r.get(0)?,
            title: r.get(1)?,
            project: r.get(2)?,
            branch: r.get(3)?,
            last_at: r.get(4)?,
        })
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

/// T3's thread ids come in three shapes: a UUID, `thread:subagent:<hex>` (a subagent's) and `mcp:launch:<hex>` (one an
/// agent started); the link T3 writes for a thread (`t3-thread://v2/<environment>/<id>`) carries one too. Returns the id.
fn thread_id_of(s: &str) -> Option<String> {
    let s = s.trim();
    // The link T3 writes for a thread, bare or inside a markdown link.
    let s = match s.find("t3-thread://") {
        Some(at) => {
            let link = s[at..]
                .split(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"'))
                .next()?;
            link.strip_prefix("t3-thread://")?
                .split_once('/')?
                .1
                .split_once('/')?
                .1
        }
        None => s.trim_matches(|c| matches!(c, '`' | '"' | '\'' | '<' | '>')),
    };
    let uuid = s.len() == 36
        && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        && s.matches('-').count() == 4;
    let prefixed = {
        let parts: Vec<&str> = s.split(':').collect();
        parts.len() >= 3
            && parts[..parts.len() - 1].iter().all(|p| {
                !p.is_empty()
                    && p.chars().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'
                    })
            })
            && parts.last().is_some_and(|l| {
                l.len() >= 8
                    && l.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
    };
    (uuid || prefixed).then(|| s.to_string())
}

/// What the person answered to "Which one?": the nth choice, the last, or all of them.
#[derive(Debug, PartialEq)]
enum Pick {
    Nth(usize),
    Last,
    All,
}

fn answer_of(said: &str) -> Option<Pick> {
    let lower = said.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            !w.is_empty()
                && !matches!(
                    *w,
                    "the"
                        | "that"
                        | "this"
                        | "one"
                        | "ones"
                        | "thread"
                        | "number"
                        | "no"
                        | "num"
                        | "of"
                        | "them"
                        | "please"
                        | "yes"
                        | "yeah"
                        | "go"
                        | "with"
                        | "i"
                        | "mean"
                )
        })
        .collect();
    if words.len() != 1 {
        return None;
    }
    const ORD: [(&[&str], usize); 6] = [
        (&["1", "1st", "first", "one"], 1),
        (&["2", "2nd", "second", "two"], 2),
        (&["3", "3rd", "third", "three"], 3),
        (&["4", "4th", "fourth", "four"], 4),
        (&["5", "5th", "fifth", "five"], 5),
        (&["6", "6th", "sixth", "six"], 6),
    ];
    match words[0] {
        "last" | "final" | "latter" => Some(Pick::Last),
        "both" | "all" | "every" | "each" | "everything" => Some(Pick::All),
        w => ORD
            .iter()
            .find(|(ws, _)| ws.contains(&w))
            .map(|(_, n)| Pick::Nth(*n)),
    }
}

/// The question just asked ("Which one?") and what it offered, so "the first one" answers it. She asks one question at
/// a time, and an answer after ten minutes is a new request.
fn remember_asked(d: &Daemon, choices: Vec<(String, String)>) {
    *d.asked.lock().unwrap_or_else(|e| e.into_inner()) = Some((now(), choices));
}

fn asked(d: &Daemon) -> Vec<(String, String)> {
    match &*d.asked.lock().unwrap_or_else(|e| e.into_inner()) {
        Some((at, c)) if now() - at <= 600 => c.clone(),
        _ => Vec::new(),
    }
}

/// What a name found.
pub enum Found {
    One(Value),
    /// Close candidates: the question to ask, and the reply that carries it.
    Many(Value),
    /// Every close match, because the person asked for all of them ("both", `all`).
    Several(Vec<Value>),
    None(String),
}

/// The live thread (`t3_thread_read`'s `thread`), by id.
fn read_thread(t: &dyn Tools, id: &str) -> Result<Value, String> {
    let r = t.call(
        "t3_thread_read",
        json!({"threadId": id, "limit": 1, "maxCharsPerItem": 200}),
    )?;
    Ok(r["thread"].clone())
}

/// The candidates for a spoken thread name, best first: (score, thread id, title, why).
fn rank_known(d: &Daemon, said: &str, project: Option<&str>) -> Vec<(f64, Known, String)> {
    let mut out: Vec<(f64, Known, String)> = known(d)
        .into_iter()
        .filter(|k| {
            project.is_none_or(|p| katniss_core::resolve::score(p, &k.project, false).is_some())
        })
        .filter_map(|k| {
            let by_title = katniss_core::resolve::score(said, &k.title, false);
            let by_branch = (!k.branch.is_empty())
                .then(|| {
                    katniss_core::resolve::score(
                        said,
                        &k.branch.replace(['-', '_', '/'], " "),
                        false,
                    )
                })
                .flatten()
                .map(|(s, _)| (s * 0.9, "its branch".to_string()));
            let best = match (by_title, by_branch) {
                (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
                (a, b) => a.or(b),
            }?;
            Some((best.0, k, best.1))
        })
        .collect();
    out.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.1.last_at.cmp(&a.1.last_at))
    });
    out
}

/// A thread by what the person called it (`thread`: a title, words of it, a branch, an id, or the answer to the question
/// just asked: "the first one"), within `project` if named. One clear match → that thread, read live; several close → a
/// question; none → T3's own search.
pub fn find_thread(
    d: &Daemon,
    t: &dyn Tools,
    said: &str,
    project: Option<&str>,
) -> Result<Found, String> {
    find_threads(d, t, said, project, false)
}

/// A thread by its id, read live; an id T3 doesn't know is said, not an error.
fn thread_by_id(t: &dyn Tools, id: &str) -> Result<Found, String> {
    match read_thread(t, id) {
        Ok(v) if v.is_object() => Ok(Found::One(v)),
        Ok(_) | Err(_) => Ok(Found::None(format!(
            "I don't see a coding thread with the id {id}."
        ))),
    }
}

/// [`find_thread`], and with `all` every thread the name matches closely (duplicates by title: "archive both").
pub fn find_threads(
    d: &Daemon,
    t: &dyn Tools,
    said: &str,
    project: Option<&str>,
    all: bool,
) -> Result<Found, String> {
    let said = said.trim();
    if let Some(id) = thread_id_of(said) {
        return thread_by_id(t, &id);
    }
    // The answer to "Which one?": "the first one", "2", "both".
    if let Some(answer) = answer_of(said) {
        let offered = asked(d);
        if !offered.is_empty() {
            return match answer {
                Pick::Nth(n) if n <= offered.len() => thread_by_id(t, &offered[n - 1].0),
                Pick::Nth(n) => Ok(Found::None(format!(
                    "There are only {} to choose from, not {n}.",
                    count_words(offered.len())
                ))),
                Pick::Last => thread_by_id(t, &offered[offered.len() - 1].0),
                Pick::All => {
                    let live: Vec<Value> = offered
                        .iter()
                        .filter_map(|(id, _)| read_thread(t, id).ok())
                        .filter(Value::is_object)
                        .collect();
                    Ok(Found::Several(live))
                }
            };
        }
    }
    let ranked = rank_known(d, said, project);
    let mut ids: Vec<(String, String)> = Vec::new();
    if let Some((best, _, _)) = ranked.first() {
        // Close: within 0.1 of the best (the resolve scores of A17.2). The same thread twice is one thread.
        for (s, k, _) in &ranked {
            if *s + 0.1 >= *best && ids.len() < 6 && !ids.iter().any(|(id, _)| *id == k.id) {
                ids.push((k.id.clone(), k.title.clone()));
            }
        }
    } else {
        let mut args = json!({"query": said, "limit": 5});
        let project_id = project.and_then(|p| match find_project(t, p) {
            Ok(ProjectFound::One(v)) => v["id"].as_str().map(str::to_string),
            _ => None,
        });
        if let Some(p) = &project_id {
            args["projectId"] = json!(p);
        }
        let r = t.call("t3_thread_search", args)?;
        fn add(ids: &mut Vec<(String, String)>, th: &Value) {
            let id = th["threadId"]
                .as_str()
                .or_else(|| th["id"].as_str())
                .unwrap_or("");
            if !id.is_empty() && ids.len() < 6 && !ids.iter().any(|(i, _)| i == id) {
                ids.push((
                    id.to_string(),
                    th["title"].as_str().unwrap_or("").to_string(),
                ));
            }
        }
        for th in r["threads"]
            .as_array()
            .or_else(|| r["results"].as_array())
            .into_iter()
            .flatten()
        {
            if ids.len() < 3 {
                add(&mut ids, th);
            }
        }
        // Search skips subagent threads, and the collector's copy may not have them yet: the list sees both.
        if ids.is_empty() {
            let mut args = json!({"limit": 20, "titleContains": said, "includeSubagents": true});
            match &project_id {
                Some(p) => args["projectId"] = json!(p),
                None => args["allProjects"] = json!(true),
            }
            if let Ok(r) = t.call("t3_thread_list", args) {
                for th in r["threads"].as_array().into_iter().flatten() {
                    add(&mut ids, th);
                }
            }
        }
    }
    match ids.len() {
        0 => Ok(Found::None(format!(
            "I don't see a coding thread like \u{201c}{said}\u{201d}."
        ))),
        1 => Ok(Found::One(read_thread(t, &ids[0].0)?)),
        _ => {
            let mut live: Vec<Value> = ids
                .iter()
                .filter_map(|(id, _)| read_thread(t, id).ok())
                .filter(|v| v.is_object())
                .collect();
            live.sort_by_key(urgency);
            if live.len() == 1 {
                return Ok(Found::One(live.remove(0)));
            }
            if all {
                return Ok(Found::Several(live));
            }
            live.truncate(3);
            Ok(Found::Many(which_one(d, &live)))
        }
    }
}

/// "Which one?", with each choice's id so it can be answered by id, by place ("the first one") or with "both".
fn which_one(d: &Daemon, live: &[Value]) -> Value {
    let now = now();
    let ids: Vec<String> = live
        .iter()
        .map(|v| v["threadId"].as_str().unwrap_or("").to_string())
        .collect();
    let titles: Vec<&str> = live
        .iter()
        .map(|v| v["title"].as_str().unwrap_or(""))
        .collect();
    let choices: Vec<String> = live
        .iter()
        .map(|v| {
            let mut s = format!(
                "{}, {}",
                name(v["title"].as_str().unwrap_or("")),
                state_word(v)
            );
            if v["openPullRequestCount"].as_i64().unwrap_or(0) > 0 {
                s.push_str(", PR open");
            }
            let w = when_of(v, now);
            if !w.is_empty() {
                s.push_str(&format!(", {w}"));
            }
            s
        })
        .collect();
    remember_asked(
        d,
        ids.iter()
            .cloned()
            .zip(titles.iter().map(|t| t.to_string()))
            .collect(),
    );
    let said = format!(
        "Which one? {}",
        choices
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{}. {c}", i + 1))
            .collect::<Vec<_>>()
            .join("; ")
    );
    json!({
        "ambiguous": true,
        "choices": choices,
        "threads": live.iter().map(|v| json!({"thread": v["threadId"], "title": v["title"], "state": state_word(v)})).collect::<Vec<_>>(),
        "answer_with": "pass one choice's id (or \"the first one\", \"2\") as \"thread\"; to act on all of them, \"both\" or all: true",
        "said": said,
    })
}

/// One thread or the reply to give instead (a question, or "I don't see …").
fn one_thread(
    d: &Daemon,
    t: &dyn Tools,
    p: &Map<String, Value>,
) -> Result<Result<Value, Value>, (Code, String)> {
    let said =
        str_of(p, "thread").ok_or_else(|| bad("\"thread\" (which coding thread) is required"))?;
    match find_thread(d, t, said, str_of(p, "project")).map_err(failed)? {
        Found::One(v) if v.is_object() => Ok(Ok(v)),
        Found::One(_) => Ok(Err(
            json!({"found": false, "said": format!("I can't read the thread \u{201c}{said}\u{201d}.")}),
        )),
        Found::Many(q) => Ok(Err(q)),
        Found::Several(v) => Ok(Err(which_one(d, &v))),
        Found::None(s) => Ok(Err(json!({"found": false, "said": s}))),
    }
}

/// `?` for [`one_thread`]: the thread, or return its question.
macro_rules! thread_or_reply {
    ($d:expr, $t:expr, $p:expr) => {
        match one_thread($d, $t, $p)? {
            Ok(v) => v,
            Err(reply) => return Ok(reply),
        }
    };
}

pub enum ProjectFound {
    One(Value),
    Many(Vec<Value>),
    None,
}

fn all_projects(t: &dyn Tools) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut cursor: Option<Value> = None;
    for _ in 0..10 {
        let mut args = json!({"limit": 100});
        if let Some(c) = &cursor {
            args["cursor"] = c.clone();
        }
        let r = t.call("t3_project_list", args)?;
        out.extend(r["projects"].as_array().cloned().unwrap_or_default());
        match &r["nextCursor"] {
            Value::Null => break,
            c => cursor = Some(c.clone()),
        }
    }
    out.retain(|p| p["deletedAt"].is_null());
    Ok(out)
}

/// A project by its title, folder name or repository (owner/name; "acme" → the Acme-co repos).
pub fn find_project(t: &dyn Tools, said: &str) -> Result<ProjectFound, String> {
    let projects = all_projects(t)?;
    let s = said.trim();
    if let Some(p) = projects.iter().find(|p| p["id"].as_str() == Some(s)) {
        return Ok(ProjectFound::One(p.clone()));
    }
    let mut scored: Vec<(f64, &Value)> = projects
        .iter()
        .filter_map(|p| {
            let repo = &p["repositoryIdentity"];
            let labels = [
                p["title"].as_str().unwrap_or("").replace(['-', '_'], " "),
                repo["displayName"]
                    .as_str()
                    .unwrap_or("")
                    .replace(['-', '_', '/'], " "),
                repo["owner"]
                    .as_str()
                    .unwrap_or("")
                    .replace(['-', '_'], " "),
                p["workspaceRoot"]
                    .as_str()
                    .unwrap_or("")
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .replace(['-', '_'], " "),
            ];
            labels
                .iter()
                .filter(|l| !l.is_empty())
                .filter_map(|l| {
                    katniss_core::resolve::score(&s.replace(['-', '_', '/'], " "), l, false)
                })
                .map(|(sc, _)| sc)
                .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))))
                .map(|sc| (sc, p))
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let Some(best) = scored.first().map(|x| x.0) else {
        return Ok(ProjectFound::None);
    };
    let close: Vec<Value> = scored
        .iter()
        .filter(|(sc, _)| *sc + 0.05 >= best)
        .map(|(_, p)| (*p).clone())
        .collect();
    Ok(if close.len() == 1 {
        ProjectFound::One(close.into_iter().next().unwrap_or_default())
    } else {
        ProjectFound::Many(close)
    })
}

fn one_project(t: &dyn Tools, said: &str) -> Result<Result<Value, Value>, (Code, String)> {
    match find_project(t, said).map_err(failed)? {
        ProjectFound::One(p) => Ok(Ok(p)),
        ProjectFound::Many(ps) => {
            let titles: Vec<String> = ps
                .iter()
                .take(3)
                .map(|p| p["title"].as_str().unwrap_or("").to_string())
                .collect();
            Ok(Err(json!({"ambiguous": true, "choices": titles,
                "said": format!("Which project? {}", titles.iter().enumerate().map(|(i, t)| format!("{}. {t}", i + 1)).collect::<Vec<_>>().join("; "))})))
        }
        ProjectFound::None => Ok(Err(json!({"found": false,
            "said": format!("T3 has no project like \u{201c}{said}\u{201d}. I can add it if you tell me its folder.")}))),
    }
}

macro_rules! project_or_reply {
    ($t:expr, $said:expr) => {
        match one_project($t, $said)? {
            Ok(v) => v,
            Err(reply) => return Ok(reply),
        }
    };
}

// ---- models (A19.7: "Opus on high") ----------------------------------------------------------------------------

/// A model as said ("Opus 5.5", "sonnet", "codex", "cursor grok") and an effort ("high"), resolved against what T3
/// offers: `{provider instance, model, options}` for `modelSelection`, or the words of a question.
pub fn pick_model(
    caps: &Value,
    said: &str,
    effort: Option<&str>,
    prefer: Option<&str>,
) -> Result<Value, String> {
    let said_l = said.to_lowercase();
    let mut cands: Vec<(f64, &Value, &Value)> = Vec::new();
    for p in caps["providers"].as_array().into_iter().flatten() {
        // A provider that can't run (signed out, disabled, unpaid) is never picked.
        if p["constraints"].as_array().is_some_and(|c| !c.is_empty()) {
            continue;
        }
        let pname = format!(
            "{} {}",
            p["displayName"].as_str().unwrap_or(""),
            p["driverKind"].as_str().unwrap_or("")
        )
        .to_lowercase();
        for m in p["models"].as_array().into_iter().flatten() {
            let label = format!(
                "{} {}",
                m["label"].as_str().unwrap_or(""),
                m["id"].as_str().unwrap_or("").replace(['-', '/'], " ")
            )
            .to_lowercase();
            let words: Vec<&str> = said_l
                .split_whitespace()
                .filter(|w| !matches!(*w, "on" | "with" | "the" | "use" | "model"))
                .collect();
            let hits = words
                .iter()
                .filter(|w| label.contains(*w) || pname.contains(*w))
                .count();
            if hits == 0 {
                continue;
            }
            let mut score = hits as f64 / words.len().max(1) as f64;
            if prefer.is_some_and(|i| p["providerInstanceId"].as_str() == Some(i)) {
                score += 0.05;
            }
            cands.push((score, p, m));
        }
    }
    cands.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let Some(&(best, p, m)) = cands.first() else {
        return Err(format!(
            "I don't know a model called \u{201c}{said}\u{201d}."
        ));
    };
    // The same model under several accounts with nothing to choose between them: ask.
    let ties: Vec<&(f64, &Value, &Value)> = cands
        .iter()
        .filter(|c| (c.0 - best).abs() < 1e-9 && c.2["id"] == m["id"])
        .collect();
    if ties.len() > 1 && prefer.is_none() {
        let names: Vec<&str> = ties
            .iter()
            .take(3)
            .filter_map(|c| c.1["displayName"].as_str())
            .collect();
        return Err(format!(
            "Which account for {}? {}",
            m["label"].as_str().unwrap_or(said),
            names.join(", ")
        ));
    }
    let mut options: Vec<Value> = Vec::new();
    if let Some(e) = effort.map(str::to_lowercase) {
        let opt = m["options"].as_array().into_iter().flatten().find(|o| {
            matches!(
                o["id"].as_str(),
                Some("effort" | "reasoning_effort" | "reasoningEffort" | "variant")
            )
        });
        match opt {
            Some(o)
                if o["values"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|x| x.as_str() == Some(e.as_str()))) =>
            {
                options.push(json!({"id": o["id"], "value": e}));
            }
            Some(o) => {
                return Err(format!(
                    "{} doesn't take \u{201c}{e}\u{201d}: {}",
                    m["label"].as_str().unwrap_or("That model"),
                    o["values"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }
            None => {
                return Err(format!(
                    "{} has no effort setting",
                    m["label"].as_str().unwrap_or("That model")
                ))
            }
        }
    }
    Ok(json!({
        "instanceId": p["providerInstanceId"],
        "provider": p["driverKind"],
        "model": m["id"],
        "options": options,
        "label": format!("{}{}", m["label"].as_str().unwrap_or(""), effort.map(|e| format!(" ({e})")).unwrap_or_default()),
        "account": p["displayName"],
    }))
}

fn selection(m: &Value) -> Value {
    let mut s =
        json!({"model": m["model"], "instanceId": m["instanceId"], "provider": m["provider"]});
    if m["options"].as_array().is_some_and(|o| !o.is_empty()) {
        s["options"] = m["options"].clone();
    }
    s
}

/// The provider instance the person used last (their usual account), from T3's newest threads.
fn usual_instance(t: &dyn Tools) -> Option<String> {
    let r = t
        .call("t3_thread_list", json!({"allProjects": true, "limit": 10}))
        .ok()?;
    r["threads"]
        .as_array()?
        .iter()
        .find_map(|th| th["providerInstanceId"].as_str().map(str::to_string))
}

// ---- reads -----------------------------------------------------------------------------------------------------

fn threads_of(
    t: &dyn Tools,
    project: Option<&str>,
    statuses: &[&str],
    limit: u64,
) -> Result<Vec<Value>, String> {
    let mut args = json!({"limit": limit, "statuses": statuses});
    match project {
        Some(id) => args["projectId"] = json!(id),
        None => args["allProjects"] = json!(true),
    }
    let r = t.call("t3_thread_list", args)?;
    Ok(r["threads"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|th| th["parentThreadId"].is_null())
        .collect())
}

/// `t3_overview {project?}`: counts by state, needs-you first, and what finished today.
pub fn overview(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    overview_with(d, t.as_ref(), p)
}

fn overview_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let project = match str_of(p, "project") {
        Some(s) => Some(project_or_reply!(t, s)),
        None => None,
    };
    let pid = project.as_ref().and_then(|p| p["id"].as_str());
    let live = threads_of(
        t,
        pid,
        &["preparing", "queued", "starting", "running", "waiting"],
        100,
    )
    .map_err(failed)?;
    let (start, _) = d.clock.bounds(d.clock.day_of(now()));
    let done: Vec<Value> = threads_of(t, pid, &["completed", "failed", "interrupted"], 100)
        .map_err(failed)?
        .into_iter()
        .filter(|th| {
            th["updatedAt"]
                .as_str()
                .and_then(ts_of)
                .is_some_and(|ts| ts >= start)
        })
        .filter(|th| th["settled"] != json!(true))
        .collect();
    let by = |w: &str| live.iter().filter(|th| state_word(th) == w).count();
    let (waiting, running, queued) = (by("waiting for you"), by("running"), by("queued"));
    let failed_today = done.iter().filter(|th| state_word(th) == "failed").count();
    let done_today = done.len() - failed_today;
    let mut parts: Vec<String> = Vec::new();
    if waiting > 0 {
        parts.push(format!("{} waiting for you", count_words(waiting)));
    }
    if running > 0 {
        parts.push(format!("{} running", count_words(running)));
    }
    if queued > 0 {
        parts.push(format!("{} queued", count_words(queued)));
    }
    if done_today > 0 {
        parts.push(format!("{} done today", count_words(done_today)));
    }
    if failed_today > 0 {
        parts.push(format!("{} failed today", count_words(failed_today)));
    }
    let where_ = project
        .as_ref()
        .and_then(|p| p["title"].as_str())
        .map(|t| format!(" in {t}"))
        .unwrap_or_default();
    let said = if parts.is_empty() {
        format!("Nothing is running{where_}, and nothing finished today.")
    } else {
        let mut s = parts.join(", ");
        s = s[..1].to_uppercase() + &s[1..];
        format!("{s}{where_}.")
    };
    let now = now();
    let row = |th: &Value| {
        json!({"thread": th["threadId"], "title": th["title"], "state": state_word(th),
               "when": when_of(th, now), "pr": th["openPullRequestCount"].as_i64().unwrap_or(0) > 0})
    };
    let mut needs: Vec<&Value> = live
        .iter()
        .filter(|th| state_word(th) == "waiting for you")
        .collect();
    needs.sort_by_key(|th| th["updatedAt"].as_str().and_then(ts_of).unwrap_or(0));
    Ok(json!({
        "waiting": needs.iter().map(|th| row(th)).collect::<Vec<_>>(),
        "running": live.iter().filter(|th| state_word(th) != "waiting for you").map(row).collect::<Vec<_>>(),
        "done_today": done.iter().map(row).collect::<Vec<_>>(),
        "count": live.len() + done.len(),
        "said": said,
    }))
}

/// `t3_thread {thread, project?, show?: status|reply|activity|changes|question|model}`: one thread, as asked.
pub fn thread(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    thread_with(d, t.as_ref(), p)
}

fn thread_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let th = thread_or_reply!(d, t, p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    let show = str_of(p, "show").unwrap_or("status");
    let now = now();
    let base = json!({"thread": id, "title": title, "state": state_word(&th), "when": when_of(&th, now),
                      "model": th["model"], "branch": th["branch"], "prs": th["openPullRequestCount"]});
    let mut out = base.clone();
    match show {
        "status" => {
            let mut s = format!("{title} is {}", state_word(&th));
            let w = when_of(&th, now);
            if !w.is_empty() {
                s.push_str(&format!(
                    ", {}",
                    if state_word(&th) == "running" {
                        format!("last active {w}")
                    } else {
                        w
                    }
                ));
            }
            if th["openPullRequestCount"].as_i64().unwrap_or(0) > 0 {
                s.push_str(", with a PR open");
            }
            s.push('.');
            out["said"] = json!(s);
        }
        "reply" => {
            let r = t
                .call("t3_thread_read", crate::t3::reply_read(&id))
                .map_err(failed)?;
            // The latest run's whole reply, every message of it (2026-11-30: a run answered with a table, then "I've
            // submitted the output"; only that last line was read, and the numbers looked hidden).
            match crate::t3::run_reply(&r) {
                Some(text) => {
                    let text = clean(&text);
                    out["said"] = json!(format!("{title} said: {}", first_sentence(&text, 200)));
                    out["reply"] = json!(text);
                }
                None => out["said"] = json!(format!("{title} hasn't replied yet.")),
            }
            // What the run returned against its output schema, when it has ended (read at once).
            if state_word(&th) != "running" {
                if let Ok(w) = t.call("t3_thread_wait", json!({"threadId": id, "timeoutMs": 1000}))
                {
                    if w["output"].is_object() {
                        out["output"] = w["output"].clone();
                    }
                }
            }
        }
        "activity" => {
            let r = t
                .call(
                    "t3_thread_read",
                    json!({"threadId": id, "view": "activity", "limit": 8, "maxCharsPerItem": 300}),
                )
                .map_err(failed)?;
            // Newest first (T3's page comes oldest first).
            let items: Vec<Value> = r["items"]
                .as_array()
                .into_iter()
                .flatten()
                .rev()
                // In words, never a tool call's JSON; its thinking and checkpoints left out (2026-11-30).
                .filter_map(|i| {
                    let step = crate::t3::step_of(i)?;
                    Some(json!({"type": i["type"], "title": step, "status": i["status"]}))
                })
                .collect();
            let latest = items
                .first()
                .and_then(|i| i["title"].as_str().or_else(|| i["text"].as_str()))
                .unwrap_or("");
            let started = th["createdAt"].as_str().and_then(ts_of);
            out["activity"] = json!(items);
            out["said"] = json!(if state_word(&th) == "running" {
                format!(
                    "{title} is working{}{}.",
                    if latest.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", first_sentence(latest, 100).trim_end_matches('.'))
                    },
                    started
                        .map(|s| format!(", {} in", ago(s, now).trim_end_matches(" ago")))
                        .unwrap_or_default()
                )
            } else {
                format!(
                    "{title} is {}{}.",
                    state_word(&th),
                    if latest.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "; last: {}",
                            first_sentence(latest, 100).trim_end_matches('.')
                        )
                    }
                )
            });
        }
        "changes" => {
            let path = match th["worktreePath"].as_str().filter(|s| !s.is_empty()) {
                Some(p) => Some(p.to_string()),
                None => th["projectId"].as_str().and_then(|pid| {
                    t.call("t3_project_read", json!({"projectId": pid}))
                        .ok()
                        .and_then(|r| {
                            r["project"]["workspaceRoot"]
                                .as_str()
                                .or_else(|| r["workspaceRoot"].as_str())
                                .map(str::to_string)
                        })
                }),
            };
            let Some(path) = path else {
                out["said"] = json!(format!("I can't find {title}'s folder."));
                return Ok(out);
            };
            let (files, added, removed, stat) = diff_stat(&path);
            // What it committed on its branch (2026-11-30: a thread that committed its work read as "no changes").
            let branch = th["branch"].as_str().filter(|b| !b.is_empty());
            let committed = branch.and_then(|b| branch_stat(&path, b));
            let prs = th["openPullRequestCount"].as_i64().unwrap_or(0);
            out["changes"] = json!({"path": path, "files": files, "added": added, "removed": removed, "stat": stat,
                                    "branch": branch, "committed": committed, "open_prs": prs});
            let mut parts = Vec::new();
            if let Some(c) = &committed {
                let n = c["commits"].as_u64().unwrap_or(0);
                if n > 0 {
                    parts.push(format!(
                        "{n} commit{} on {} ({})",
                        if n == 1 { "" } else { "s" },
                        branch.unwrap_or("its branch"),
                        c["shortstat"].as_str().unwrap_or("").trim()
                    ));
                }
            }
            if files > 0 {
                parts.push(format!(
                    "{files} uncommitted file{} (+{added} −{removed})",
                    if files == 1 { "" } else { "s" }
                ));
            }
            if prs > 0 {
                parts.push(format!("{prs} open PR{}", if prs == 1 { "" } else { "s" }));
            }
            out["said"] = json!(if parts.is_empty() {
                format!("{title} has no changes: nothing committed, nothing uncommitted, no PR.")
            } else {
                format!("{title}: {}.", parts.join("; "))
            });
        }
        "question" => {
            let q = question_of(t, &id).map_err(failed)?;
            match q {
                Some((rid, qs)) => {
                    let first = &qs[0];
                    let opts: Vec<String> = first["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|o| o["label"].as_str().map(str::to_string))
                        .collect();
                    out["request"] = json!(rid);
                    out["questions"] = json!(qs);
                    out["choices"] = json!(opts.iter().take(3).collect::<Vec<_>>());
                    out["said"] = json!(format!(
                        "{title} asks: {}{}",
                        clean(first["question"].as_str().unwrap_or("")),
                        if opts.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", opts.join(", "))
                        }
                    ));
                }
                None => out["said"] = json!(format!("{title} isn't asking anything.")),
            }
        }
        "model" => {
            let r = t
                .call("t3_thread_configure", json!({"threadId": id}))
                .map_err(failed)?;
            out["selection"] = r.clone();
            out["said"] = json!(format!(
                "{title} runs on {}.",
                r["model"]
                    .as_str()
                    .or_else(|| r["modelSelection"]["model"].as_str())
                    .or_else(|| th["model"].as_str())
                    .unwrap_or("its default model")
            ));
        }
        other => {
            return Err(bad(format!(
                "\"show\" is status, reply, activity, changes, question or model, not {other:?}"
            )))
        }
    }
    Ok(out)
}

/// The first pending question of a thread: (request id, its questions).
fn question_of(t: &dyn Tools, thread: &str) -> Result<Option<(String, Vec<Value>)>, String> {
    let r = t.call(
        "t3_pending_request",
        json!({"threadId": thread, "action": "list"}),
    )?;
    let Some(rid) = r["requestIds"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(Value::as_str)
    else {
        return Ok(None);
    };
    let q = t.call(
        "t3_pending_request",
        json!({"threadId": thread, "action": "read", "requestId": rid}),
    )?;
    let qs = q["questions"].as_array().cloned().unwrap_or_default();
    Ok((!qs.is_empty()).then(|| (rid.to_string(), qs)))
}

/// `git diff --stat` of a folder, against HEAD (staged and unstaged), plus untracked files: run locally, read only
/// (T3 hides a thread's worktree status from outside clients).
fn diff_stat(path: &str) -> (usize, usize, usize, String) {
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(path)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let num = run(&["diff", "--numstat", "HEAD"]);
    let (mut files, mut added, mut removed) = (0, 0, 0);
    for l in num.lines() {
        let mut it = l.split('\t');
        let (a, r) = (it.next().unwrap_or("0"), it.next().unwrap_or("0"));
        files += 1;
        added += a.parse::<usize>().unwrap_or(0);
        removed += r.parse::<usize>().unwrap_or(0);
    }
    let untracked = run(&["ls-files", "--others", "--exclude-standard"])
        .lines()
        .count();
    let stat = run(&["diff", "--stat", "HEAD"]);
    (
        files + untracked,
        added,
        removed,
        stat.lines()
            .rev()
            .take(40)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// `t3_projects {query?}`: T3's projects, with how many active threads each has.
pub fn projects(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    projects_with(t.as_ref(), p)
}

fn projects_with(t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let mut ps = all_projects(t).map_err(failed)?;
    if let Some(q) = str_of(p, "query") {
        ps = match find_project(t, q).map_err(failed)? {
            ProjectFound::One(v) => vec![v],
            ProjectFound::Many(v) => v,
            ProjectFound::None => Vec::new(),
        };
    }
    let rows: Vec<Value> = ps
        .iter()
        .map(|pr| {
            let id = pr["id"].as_str().unwrap_or("");
            let active = t
                .call(
                    "t3_thread_list",
                    json!({"projectId": id, "limit": 100, "settled": false}),
                )
                .ok()
                .and_then(|r| {
                    r["total"]
                        .as_u64()
                        .or_else(|| r["threads"].as_array().map(|a| a.len() as u64))
                })
                .unwrap_or(0);
            json!({"project": id, "title": pr["title"], "folder": pr["workspaceRoot"],
                   "repo": pr["repositoryIdentity"]["displayName"], "active_threads": active,
                   "archived": !pr["archivedAt"].is_null()})
        })
        .collect();
    let n = rows.len();
    let said = match n {
        0 => "T3 has no project like that.".to_string(),
        1 => format!(
            "{}, {} active thread{}.",
            rows[0]["title"].as_str().unwrap_or(""),
            rows[0]["active_threads"],
            if rows[0]["active_threads"] == 1 {
                ""
            } else {
                "s"
            }
        ),
        n => format!("{} projects.", cap(&count_words(n))),
    };
    Ok(json!({"projects": rows, "count": n, "said": said}))
}

/// `t3_models {query?, effort?}`: what T3 can run, or one model resolved as said ("Opus 5.5 on high").
pub fn models(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    models_with(t.as_ref(), p)
}

fn models_with(t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let caps = t
        .call("orchestrator_capabilities", json!({}))
        .map_err(failed)?;
    if let Some(q) = str_of(p, "query") {
        let prefer = usual_instance(t);
        return match pick_model(&caps, q, str_of(p, "effort"), prefer.as_deref()) {
            Ok(m) => Ok(
                json!({"model": m, "said": format!("{} on {}.", m["label"].as_str().unwrap_or(""), m["account"].as_str().unwrap_or(""))}),
            ),
            Err(e) => Ok(json!({"found": false, "said": e})),
        };
    }
    let mut rows = Vec::new();
    for pr in caps["providers"].as_array().into_iter().flatten() {
        if pr["constraints"].as_array().is_some_and(|c| !c.is_empty()) {
            continue;
        }
        for m in pr["models"].as_array().into_iter().flatten() {
            rows.push(json!({"account": pr["displayName"], "model": m["label"], "id": m["id"],
                             "options": m["options"].as_array().into_iter().flatten().map(|o| json!({"id": o["id"], "values": o["values"]})).collect::<Vec<_>>()}));
        }
    }
    let n = rows.len();
    Ok(
        json!({"models": rows, "count": n, "said": format!("{} models I can start threads on.", cap(&count_words(n)))}),
    )
}

/// `t3_queue {thread}`: the messages waiting to be sent to a thread, in order.
pub fn queue(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    queue_with(d, t.as_ref(), p)
}

fn queued_items(t: &dyn Tools, id: &str) -> Result<Vec<Value>, String> {
    let r = t.call(
        "t3_queue",
        json!({"threadId": id, "action": "list", "limit": 20}),
    )?;
    Ok(r["items"]
        .as_array()
        .or_else(|| r["queued"].as_array())
        .or_else(|| r["runs"].as_array())
        .cloned()
        .unwrap_or_default())
}

fn queue_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let th = thread_or_reply!(d, t, p);
    let id = th["threadId"].as_str().unwrap_or("");
    let title = name(th["title"].as_str().unwrap_or(""));
    let items = queued_items(t, id).map_err(failed)?;
    let rows: Vec<Value> = items
        .iter()
        .enumerate()
        .map(|(i, q)| json!({"n": i + 1, "item": q["runId"].as_str().or_else(|| q["queuedRunId"].as_str()),
                             "text": first_sentence(&clean(q["text"].as_str().or_else(|| q["message"].as_str()).unwrap_or("")), 160)}))
        .collect();
    let said = match rows.len() {
        0 => format!("Nothing is queued for {title}."),
        1 => format!(
            "One message waits for {title}: {}",
            rows[0]["text"].as_str().unwrap_or("")
        ),
        n => format!("{} messages wait for {title}.", cap(&count_words(n))),
    };
    Ok(json!({"thread": id, "title": title, "queue": rows, "count": rows.len(), "said": said}))
}

/// The newest open PR of a thread (else its newest): (number, repository, the thread's PR row).
fn pr_of(t: &dyn Tools, thread: &str) -> Result<Option<(i64, String, Value)>, String> {
    let r = t.call("list_thread_pull_requests", json!({"threadId": thread}))?;
    let prs = r["pullRequests"]
        .as_array()
        .or_else(|| r["items"].as_array())
        .cloned()
        .unwrap_or_default();
    let pick = prs
        .iter()
        .rev()
        .find(|p| p["state"] == "open")
        .or_else(|| prs.last())
        .cloned();
    Ok(pick.and_then(|p| {
        let n = p["number"].as_i64()?;
        let repo = p["repository"]
            .as_str()
            .or_else(|| p["repo"].as_str())
            .map(str::to_string)
            .or_else(|| p["url"].as_str().and_then(repo_of_url))?;
        Some((n, repo, p))
    }))
}

fn repo_of_url(url: &str) -> Option<String> {
    // https://github.com/owner/name/pull/12
    let rest = url.split("://").nth(1)?;
    let parts: Vec<&str> = rest.split('/').collect();
    (parts.len() >= 3).then(|| format!("{}/{}", parts[1], parts[2]))
}

/// `t3_pr {thread}`: the thread's PR, its state and its CI.
pub fn pr(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    pr_with(d, t.as_ref(), p)
}

fn pr_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let th = thread_or_reply!(d, t, p);
    let id = th["threadId"].as_str().unwrap_or("");
    let title = name(th["title"].as_str().unwrap_or(""));
    let Some((n, repo, _)) = pr_of(t, id).map_err(failed)? else {
        return Ok(
            json!({"thread": id, "title": title, "pr": null, "said": format!("{title} has no PR yet. Want me to ask it to open one?")}),
        );
    };
    let r = t
        .call(
            "pull_request_read",
            json!({"number": n, "repository": repo, "include": ["checks"]}),
        )
        .map_err(failed)?;
    let state = r["state"]
        .as_str()
        .or_else(|| r["pullRequest"]["state"].as_str())
        .unwrap_or("open")
        .to_lowercase();
    let checks: Vec<&Value> = r["checks"]
        .as_array()
        .or_else(|| r["pullRequest"]["checks"].as_array())
        .into_iter()
        .flatten()
        .collect();
    let failing: Vec<String> = checks
        .iter()
        .filter(|c| {
            matches!(
                c["conclusion"]
                    .as_str()
                    .or_else(|| c["state"].as_str())
                    .map(str::to_lowercase)
                    .as_deref(),
                Some("failure" | "failed" | "error" | "timed_out" | "cancelled")
            )
        })
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect();
    let pending = checks
        .iter()
        .filter(|c| {
            matches!(
                c["status"]
                    .as_str()
                    .or_else(|| c["state"].as_str())
                    .map(str::to_lowercase)
                    .as_deref(),
                Some("queued" | "in_progress" | "pending")
            )
        })
        .count();
    let ci = if !failing.is_empty() {
        format!("CI failed on {}", failing.join(", "))
    } else if pending > 0 {
        "CI is still running".to_string()
    } else if checks.is_empty() {
        "no checks".to_string()
    } else {
        "CI passed".to_string()
    };
    let mut out = json!({"thread": id, "title": title, "pr": n, "repository": repo, "state": state,
                         "head": r["headSha"].as_str().or_else(|| r["pullRequest"]["headSha"].as_str()),
                         "url": r["url"].as_str().or_else(|| r["pullRequest"]["url"].as_str()),
                         "failing": failing, "said": format!("PR {n} is {state}, {ci}.")});
    if !out["failing"].as_array().is_some_and(|a| a.is_empty()) {
        if let Ok(l) = t.call(
            "ci_logs",
            json!({"number": n, "repository": repo, "tailLines": 40}),
        ) {
            out["logs"] = json!(clean(
                l["text"]
                    .as_str()
                    .or_else(|| l["logs"].as_str())
                    .unwrap_or(&l.to_string())
            ));
        }
    }
    Ok(out)
}

// ---- previews (outside: the person confirms) ------------------------------------------------------------------

fn propose(
    d: &Daemon,
    kind: &str,
    title: &str,
    preview: &str,
    payload: Value,
    dedupe: Option<String>,
) -> OpResult {
    propose_as(d, "t3", kind, title, preview, payload, dedupe)
}

/// [`propose`] for another integration's confirm (the self-care changes, D65).
pub(crate) fn propose_as(
    d: &Daemon,
    integration: &str,
    kind: &str,
    title: &str,
    preview: &str,
    payload: Value,
    dedupe: Option<String>,
) -> OpResult {
    let db = d.db();
    let (action, fresh) = integ::propose(
        &db,
        &integ::NewPending {
            integration,
            kind,
            title,
            preview,
            payload,
            created_by: "katniss",
            todo_id: None,
            dedupe: dedupe.as_deref(),
        },
        now(),
    )
    .map_err(|e| (Code::Internal, e.to_string()))?;
    Ok(json!({"action": action, "new": fresh, "title": title, "preview": preview}))
}

/// A short key for "the same request twice is one preview" (FNV-1a: stable across builds, no new dependency).
fn hash(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn home(d: &Daemon) -> String {
    d.paths.home.to_string_lossy().into_owned()
}

fn expand(d: &Daemon, path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", home(d)),
        None if path == "~" => home(d),
        None => path.to_string(),
    }
}

/// The default branch of a checkout as `origin/<branch>` (for a new worktree), read locally.
/// What a branch holds beyond the default branch: its commits and their short stat (`git diff --shortstat base...b`).
fn branch_stat(path: &str, branch: &str) -> Option<Value> {
    let base = default_base(path).unwrap_or_else(|| "main".into());
    if base.ends_with(branch) || branch == base {
        return None;
    }
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(path)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let range = format!("{base}..{branch}");
    let commits: u64 = git(&["rev-list", "--count", &range])?.parse().ok()?;
    let shortstat =
        git(&["diff", "--shortstat", &format!("{base}...{branch}")]).unwrap_or_default();
    let log = git(&["log", "--format=%s", "-n", "5", &range]).unwrap_or_default();
    Some(
        json!({"base": base, "commits": commits, "shortstat": shortstat,
                "subjects": log.lines().collect::<Vec<_>>()}),
    )
}

fn default_base(root: &str) -> Option<String> {
    let o = std::process::Command::new("git")
        .args([
            "-C",
            root,
            "symbolic-ref",
            "--short",
            "refs/remotes/origin/HEAD",
        ])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !s.is_empty()).then_some(s)
}

const MODES: &[(&str, &str, &str)] = &[
    ("full", "full-access", "full access"),
    ("auto", "auto", "auto"),
    ("edits", "auto-accept-edits", "accepts edits"),
    ("supervised", "approval-required", "asks before acting"),
];

/// `t3_start {project, text, title?, model?, effort?, plan?, mode?, worktree?, base?, branch?}`: a new coding thread,
/// as a preview with the project, model, workspace and the whole prompt.
pub fn start(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    start_with(d, t.as_ref(), p)
}

fn start_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    start_as(d, t, p, "t3", "start", json!({}))
}

/// The preview of a new thread, filed under `integration`/`kind` with `extra` merged into its payload. A self-change
/// starts its coding thread this way and takes its own snapshot when the person confirms (D65).
pub(crate) fn start_as(
    d: &Daemon,
    t: &dyn Tools,
    p: &Map<String, Value>,
    integration: &str,
    kind: &str,
    extra: Value,
) -> OpResult {
    let project_said =
        str_of(p, "project").ok_or_else(|| bad("\"project\" (which T3 project) is required"))?;
    let text = str_of(p, "text").ok_or_else(|| bad("\"text\" (the prompt) is required"))?;
    let proj = project_or_reply!(t, project_said);
    let pid = proj["id"].as_str().unwrap_or("").to_string();
    let ptitle = proj["title"].as_str().unwrap_or(project_said).to_string();
    // What Katniss adds to a prompt reaches a model through T3: redacted first (§1.6, A19.7).
    let text = clean(text);
    let model = match str_of(p, "model") {
        Some(m) => {
            let caps = t
                .call("orchestrator_capabilities", json!({}))
                .map_err(failed)?;
            match pick_model(&caps, m, str_of(p, "effort"), usual_instance(t).as_deref()) {
                Ok(m) => Some(m),
                Err(e) => return Ok(json!({"found": false, "said": e})),
            }
        }
        None if str_of(p, "effort").is_some() => {
            return Ok(json!({"found": false, "said": "Which model should take that effort?"}));
        }
        None => None,
    };
    let mode_said = str_of(p, "mode").unwrap_or("full");
    let (_, runtime, mode_words) = MODES
        .iter()
        .find(|(k, v, _)| *k == mode_said || *v == mode_said)
        .copied()
        .ok_or_else(|| bad("\"mode\" is full, auto, edits or supervised"))?;
    let plan = bool_of(p, "plan");
    let worktree =
        bool_of(p, "worktree") || str_of(p, "base").is_some() || str_of(p, "branch").is_some();
    let mut workspace = json!({"type": "root"});
    let mut where_words = "in the project folder".to_string();
    if worktree {
        let root = proj["workspaceRoot"].as_str().unwrap_or("");
        // A self-change starts from the local branch: that is what is installed, and it may be ahead of origin (D65).
        let local = extra["local_base"] == json!(true);
        let base = str_of(p, "base")
            .map(|b| {
                if b.contains('/') || local {
                    b.to_string()
                } else {
                    format!("origin/{b}")
                }
            })
            .or_else(|| default_base(root));
        workspace = json!({"type": "worktree", "startFromOrigin": !local});
        if let Some(b) = &base {
            workspace["baseRef"] = json!(b);
        }
        if let Some(br) = str_of(p, "branch") {
            workspace["branch"] = json!(br);
        }
        where_words = format!(
            "on a new worktree{}",
            base.map(|b| format!(" off {b}")).unwrap_or_default()
        );
    }
    let title = str_of(p, "title").map(str::to_string).unwrap_or_else(|| {
        first_sentence(&text, 60)
            .trim_end_matches(['.', '!', '?'])
            .to_string()
    });
    let model_words = model
        .as_ref()
        .map_or("the project's default model".to_string(), |m| {
            m["label"].as_str().unwrap_or("").to_string()
        });
    let preview = format!(
        "**New thread in {ptitle}** · {model_words} · {where_words} · {mode_words}{}\n\n**Title:** {title}\n\n{text}",
        if plan { " · plans first" } else { "" }
    );
    let mut launch = json!({"projectId": pid, "title": title, "message": text, "runtimeMode": runtime,
                            "interactionMode": if plan { "plan" } else { "default" },
                            "workspaceStrategy": workspace});
    if let Some(m) = &model {
        launch["modelSelection"] = selection(m);
    }
    let dedupe = format!("t3_start:{pid}:{}", hash(&format!("{title}\n{text}")));
    let mut payload = json!({"launch": launch, "project": ptitle, "title": title, "conversation": p.get("conversation")});
    if let (Some(o), Some(e)) = (payload.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    let mut r = propose_as(
        d,
        integration,
        kind,
        &format!("New thread in {ptitle}"),
        &preview,
        payload,
        Some(dedupe),
    )?;
    r["said"] = json!(format!(
        "I'll start a thread in {ptitle} on {model_words}{}: {}. Start it?",
        if plan { ", planning first" } else { "" },
        first_sentence(&text, 120).trim_end_matches('.')
    ));
    Ok(r)
}

/// `t3_answer {thread, answers, request?}`: the person's answer to a thread's question, as a preview of exactly what
/// is sent. `answers` is the pick as said ("Redis", "the first one", "2") or the text of an open answer.
pub fn answer(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    answer_with(d, t.as_ref(), p)
}

/// The option a spoken pick names: by number ("2", "the second one"), by its label, or none (an open answer).
pub fn pick_option<'a>(options: &'a [Value], said: &str) -> Option<&'a Value> {
    let s = said.trim().to_lowercase();
    const ORD: [&str; 5] = ["first", "second", "third", "fourth", "fifth"];
    let n = s.split(|c: char| !c.is_alphanumeric()).find_map(|w| {
        w.parse::<usize>()
            .ok()
            .or_else(|| ORD.iter().position(|o| *o == w).map(|i| i + 1))
    });
    if let Some(n) = n.filter(|n| (1..=options.len()).contains(n)) {
        if s.len() <= 20 {
            return options.get(n - 1);
        }
    }
    options.iter().find(|o| {
        let label = o["label"].as_str().unwrap_or("").to_lowercase();
        !label.is_empty()
            && (s == label
                || s.starts_with(&label)
                || s.split(|c: char| !c.is_alphanumeric()).any(|w| w == label))
    })
}

fn answer_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let said = str_of(p, "answers")
        .or_else(|| str_of(p, "answer"))
        .ok_or_else(|| bad("\"answers\" (the answer as said) is required"))?;
    let th = thread_or_reply!(d, t, p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    let Some((rid, qs)) = question_of(t, &id).map_err(failed)? else {
        return Ok(json!({"thread": id, "said": format!("{title} isn't asking anything now.")}));
    };
    if let Some(r) = str_of(p, "request") {
        if r != rid {
            return Ok(
                json!({"thread": id, "said": format!("That question of {title} was already answered.")}),
            );
        }
    }
    // Several questions in one request are asked one at a time (A19.5): this answers the first; any others say so.
    let q = &qs[0];
    let opts = q["options"].as_array().cloned().unwrap_or_default();
    let value = match pick_option(&opts, said) {
        Some(o) => o["value"]
            .as_str()
            .or_else(|| o["label"].as_str())
            .unwrap_or("")
            .to_string(),
        None if q["allowCustomAnswer"] == json!(false) => {
            let labels: Vec<&str> = opts.iter().filter_map(|o| o["label"].as_str()).collect();
            return Ok(
                json!({"thread": id, "choices": labels, "said": format!("It needs one of: {}.", labels.join(", "))}),
            );
        }
        None => clean(said),
    };
    let qid = q["id"].as_str().unwrap_or("answer").to_string();
    let answer_val = if q["multiSelect"] == json!(true) {
        json!([value])
    } else {
        json!(value)
    };
    let mut answers = Map::new();
    answers.insert(qid, answer_val);
    let preview = format!(
        "**Answer to {title}**\n\n> {}\n\n{value}",
        clean(q["question"].as_str().unwrap_or(""))
    );
    let mut r = propose(
        d,
        "answer",
        &format!("Answer for {title}"),
        &preview,
        json!({"thread": id, "request": rid, "answers": answers, "title": title, "more": qs.len() > 1}),
        Some(format!("t3_answer:{rid}")),
    )?;
    r["said"] = json!(format!("I'll answer {title}: {value}. Send it?"));
    Ok(r)
}

/// `t3_queue_change {thread, item, action, text?}`: change what a thread will be told next (a preview).
pub fn queue_change(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    queue_change_with(d, t.as_ref(), p)
}

fn queue_change_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let action =
        str_of(p, "action").ok_or_else(|| bad("\"action\" is edit, cancel, last, or now"))?;
    let tool_action = match action {
        "edit" => "edit",
        "cancel" | "remove" => "cancel",
        "last" | "reorder" => "reorder",
        "now" | "steer" => "promote_to_steer",
        other => {
            return Err(bad(format!(
                "\"action\" is edit, cancel, last or now, not {other:?}"
            )))
        }
    };
    let th = thread_or_reply!(d, t, p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    let items = queued_items(t, &id).map_err(failed)?;
    if items.is_empty() {
        return Ok(json!({"thread": id, "said": format!("Nothing is queued for {title}.")}));
    }
    let item_said = str_of(p, "item").unwrap_or("1");
    let texts: Vec<Value> = items.iter().map(|q| json!({"label": q["text"].as_str().or_else(|| q["message"].as_str()).unwrap_or("")})).collect();
    let idx = pick_option(&texts, item_said)
        .and_then(|o| texts.iter().position(|x| x == o))
        .unwrap_or(0);
    let item = &items[idx];
    let run = item["runId"]
        .as_str()
        .or_else(|| item["queuedRunId"].as_str())
        .unwrap_or("")
        .to_string();
    let mut args = json!({"threadId": id, "action": tool_action, "queuedRunId": run});
    let old = first_sentence(&clean(texts[idx]["label"].as_str().unwrap_or("")), 160);
    let what = match tool_action {
        "edit" => {
            let text = clean(
                str_of(p, "text")
                    .ok_or_else(|| bad("\"text\" (the new message) is required to edit"))?,
            );
            args["text"] = json!(text);
            format!("Replace the queued message for {title}:\n\n> {old}\n\nwith:\n\n{text}")
        }
        "cancel" => format!("Drop the queued message for {title}:\n\n> {old}"),
        "reorder" => {
            args["beforeRunId"] = Value::Null;
            format!("Move to the end of {title}'s queue:\n\n> {old}")
        }
        _ => {
            if let Some(active) = th["activeRunId"].as_str() {
                args["targetRunId"] = json!(active);
            }
            format!("Tell {title} now, while it works:\n\n> {old}")
        }
    };
    let mut r = propose(
        d,
        "queue",
        &format!("Queue of {title}"),
        &what,
        json!({"call": args, "title": title}),
        None,
    )?;
    r["said"] = json!(format!(
        "{} OK?",
        first_sentence(&what.replace("\n\n> ", ": ").replace('\n', " "), 160)
    ));
    Ok(r)
}

/// `t3_project_add {path? | repo?, title?, model?}`: a folder (cloned first when a repository is named) becomes a T3
/// project (a preview).
pub fn project_add(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let path = str_of(p, "path").map(|s| expand(d, s));
    let repo = str_of(p, "repo");
    if path.is_none() && repo.is_none() {
        return Err(bad(
            "\"path\" (a folder) or \"repo\" (owner/name to clone) is required",
        ));
    }
    let dest = match (&path, repo) {
        (Some(p), _) => p.clone(),
        (None, Some(r)) => format!(
            "{}/Work/{}",
            home(d),
            r.rsplit('/').next().unwrap_or(r).trim_end_matches(".git")
        ),
        _ => unreachable!(),
    };
    let title = str_of(p, "title")
        .map(str::to_string)
        .unwrap_or_else(|| dest.rsplit('/').next().unwrap_or("project").to_string());
    let preview = match repo {
        Some(r) => format!("**Clone** {r} into `{dest}`, then **add it to T3** as *{title}*"),
        None => format!("**Add** `{dest}` **to T3** as *{title}*"),
    };
    let mut r = propose(
        d,
        "project_add",
        &format!("Add {title} to T3"),
        &preview,
        json!({"dest": dest, "repo": repo, "title": title, "model": str_of(p, "model")}),
        Some(format!("t3_project_add:{dest}")),
    )?;
    r["said"] = json!(format!(
        "I'll {} as a project called {title}. OK?",
        if repo.is_some() {
            format!("clone {} and add it", repo.unwrap_or(""))
        } else {
            format!("add {dest}")
        }
    ));
    Ok(r)
}

/// `t3_pr_reply {thread, body, review_thread?, resolved?}`: a comment on the thread's PR (a preview).
pub fn pr_reply(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    let body = clean(str_of(p, "body").ok_or_else(|| bad("\"body\" (what to say) is required"))?);
    let th = thread_or_reply!(d, t.as_ref(), p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    let Some((n, repo, _)) = pr_of(t.as_ref(), &id).map_err(failed)? else {
        return Ok(json!({"said": format!("{title} has no PR to comment on.")}));
    };
    let mut call = json!({"number": n, "repository": repo, "body": body});
    if let Some(rt) = str_of(p, "review_thread") {
        call["reviewThreadId"] = json!(rt);
        if bool_of(p, "resolved") {
            call["resolved"] = json!(true);
        }
    }
    let preview = format!("**Comment on PR {n}** ({repo})\n\n{body}");
    let mut r = propose(
        d,
        "pr_reply",
        &format!("Comment on PR {n}"),
        &preview,
        json!({"tool": "pull_request_respond", "call": call}),
        Some(format!("t3_pr_reply:{repo}#{n}:{}", hash(&body))),
    )?;
    r["said"] = json!(format!(
        "I'll comment on PR {n}: {}. Post it?",
        first_sentence(&body, 120).trim_end_matches('.')
    ));
    Ok(r)
}

/// `t3_ci_rerun {thread, check?}`: re-run the PR's failing checks (a preview).
pub fn ci_rerun(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    let th = thread_or_reply!(d, t.as_ref(), p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    let Some((n, repo, _)) = pr_of(t.as_ref(), &id).map_err(failed)? else {
        return Ok(json!({"said": format!("{title} has no PR.")}));
    };
    let mut call = json!({"number": n, "repository": repo});
    let check = str_of(p, "check");
    if let Some(c) = check {
        call["check"] = json!(c);
    }
    let what = check.map_or("the failing checks".to_string(), |c| {
        format!("the check {c}")
    });
    let mut r = propose(
        d,
        "ci_rerun",
        &format!("Re-run CI on PR {n}"),
        &format!("**Re-run {what}** on PR {n} ({repo})"),
        json!({"tool": "ci_rerun", "call": call}),
        None,
    )?;
    r["said"] = json!(format!("I'll re-run {what} on PR {n}. OK?"));
    Ok(r)
}

// ---- local changes (run, with their undo) ----------------------------------------------------------------------

fn undo(op: &str, params: Value, label: &str) -> Value {
    json!({"op": op, "params": params, "label": label})
}

const INVERSE: &[(&str, &str)] = &[
    ("pin", "unpin"),
    ("unpin", "pin"),
    ("snooze", "unsnooze"),
    ("unsnooze", "snooze"),
    ("settle", "unsettle"),
    ("unsettle", "settle"),
    ("archive", "unarchive"),
    ("unarchive", "archive"),
];

/// `t3_organize {thread | threads | project+status+older?, action, until?}`: pin, snooze, settle or archive threads
/// (and the inverses). More than three at once is a preview listing them.
pub fn organize(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    organize_with(d, t.as_ref(), p)
}

fn organize_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let action = str_of(p, "action").ok_or_else(|| {
        bad("\"action\" is pin, snooze, settle, archive, mark_unread or an un- of them")
    })?;
    if action != "mark_unread" && !INVERSE.iter().any(|(a, _)| *a == action) {
        return Err(bad(format!("\"action\" {action:?} isn't one of pin, snooze, settle, archive, mark_unread, unpin, unsnooze, unsettle, unarchive")));
    }
    let until = if action == "snooze" {
        let said = str_of(p, "until")
            .ok_or_else(|| bad("\"until\" (when to bring it back) is required to snooze"))?;
        let today = d.clock.day_of(now());
        let day = katniss_core::dates::parse_phrase(said, today)
            .ok_or_else(|| bad(format!("I can't tell when \u{201c}{said}\u{201d} is")))?;
        let (start, _) = d.clock.bounds(day);
        // Back at the start of the person's working morning (09:00 local), not at the day's 04:00 rollover.
        let at = chrono::DateTime::from_timestamp(start + 5 * 3600, 0).unwrap_or_default();
        Some(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    } else {
        None
    };
    let all = p.get("all").and_then(Value::as_bool).unwrap_or(false);
    // Which threads: one by name, several by names, or a filter.
    let mut targets: Vec<(String, String)> = Vec::new();
    if let Some(names) = p.get("threads").and_then(Value::as_array) {
        for n in names.iter().filter_map(Value::as_str) {
            match find_threads(d, t, n, str_of(p, "project"), all).map_err(failed)? {
                Found::One(v) => targets.push(target_of(&v)),
                Found::Several(vs) => targets.extend(vs.iter().map(target_of)),
                Found::Many(q) => return Ok(q),
                Found::None(s) => return Ok(json!({"found": false, "said": s})),
            }
        }
    } else if let Some(said) = str_of(p, "thread") {
        match find_threads(d, t, said, str_of(p, "project"), all).map_err(failed)? {
            Found::One(v) if v.is_object() => targets.push(target_of(&v)),
            Found::One(_) => {
                return Ok(
                    json!({"found": false, "said": format!("I can't read the thread \u{201c}{said}\u{201d}.")}),
                )
            }
            Found::Several(vs) => targets.extend(vs.iter().map(target_of)),
            Found::Many(q) => return Ok(q),
            Found::None(s) => return Ok(json!({"found": false, "said": s})),
        }
    } else if str_of(p, "status").is_some() || str_of(p, "project").is_some() {
        let pid = match str_of(p, "project") {
            Some(s) => Some(
                project_or_reply!(t, s)["id"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            ),
            None => None,
        };
        let statuses: Vec<&str> = match str_of(p, "status").unwrap_or("done") {
            "done" => vec!["completed", "idle"],
            "failed" => vec!["failed"],
            "stopped" => vec!["interrupted", "cancelled"],
            _ => vec!["completed", "idle", "failed", "interrupted", "cancelled"],
        };
        let older = p.get("older_days").and_then(Value::as_i64).unwrap_or(0);
        let cutoff = now() - older * 86_400;
        let mut args = json!({"limit": 200, "statuses": statuses, "settled": action == "unsettle"});
        match &pid {
            Some(id) => args["projectId"] = json!(id),
            None => args["allProjects"] = json!(true),
        }
        let r = t.call("t3_thread_list", args).map_err(failed)?;
        for th in r["threads"].as_array().into_iter().flatten() {
            if !th["parentThreadId"].is_null() {
                continue;
            }
            if older > 0
                && th["updatedAt"]
                    .as_str()
                    .and_then(ts_of)
                    .is_none_or(|ts| ts > cutoff)
            {
                continue;
            }
            targets.push((
                th["threadId"].as_str().unwrap_or("").into(),
                th["title"].as_str().unwrap_or("").into(),
            ));
        }
    } else {
        return Err(bad("say which thread (\"thread\"), which threads (\"threads\"), or a filter (\"project\", \"status\", \"older_days\")"));
    }
    // The same thread named twice is one thread.
    let mut seen = std::collections::HashSet::new();
    targets.retain(|(id, _)| seen.insert(id.clone()));
    if targets.is_empty() {
        return Ok(json!({"count": 0, "said": "No threads match that."}));
    }
    let verb = action.replace('_', " ");
    if targets.len() > 3 {
        let list: String = targets
            .iter()
            .map(|(_, t)| format!("- {}\n", name(t)))
            .collect();
        let preview = format!(
            "**{} {} threads**{}\n\n{list}",
            verb[..1].to_uppercase() + &verb[1..],
            targets.len(),
            until
                .as_ref()
                .map(|u| format!(" until {u}"))
                .unwrap_or_default()
        );
        let mut r = propose(
            d,
            "organize",
            &format!(
                "{} {} threads",
                verb[..1].to_uppercase() + &verb[1..],
                targets.len()
            ),
            &preview,
            json!({"action": action, "until": until, "threads": targets.iter().map(|(id, _)| id).collect::<Vec<_>>()}),
            None,
        )?;
        r["said"] = json!(format!(
            "That's {} threads to {verb}. Go ahead?",
            targets.len()
        ));
        return Ok(r);
    }
    let done = organize_now(
        t,
        action,
        until.as_deref(),
        &targets.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
    )
    .map_err(failed)?;
    let inverse = INVERSE.iter().find(|(a, _)| *a == action).map(|(_, b)| *b);
    let ids: Vec<&String> = targets.iter().map(|(id, _)| id).collect();
    let said = if targets.len() == 1 {
        format!("{} {}.", past(action), name(&targets[0].1))
    } else {
        format!("{} {} threads.", past(action), targets.len())
    };
    let mut out = json!({"count": done, "threads": ids, "said": said});
    if let Some(inv) = inverse.filter(|i| *i != "snooze") {
        out["undo"] = undo(
            "t3_organize",
            json!({"threads": ids, "action": inv}),
            &format!("{inv} them again"),
        );
    }
    Ok(out)
}

fn target_of(v: &Value) -> (String, String) {
    (
        v["threadId"].as_str().unwrap_or("").into(),
        v["title"].as_str().unwrap_or("").into(),
    )
}

fn past(action: &str) -> String {
    let s = match action {
        "pin" => "Pinned",
        "unpin" => "Unpinned",
        "snooze" => "Snoozed",
        "unsnooze" => "Brought back",
        "settle" => "Settled",
        "unsettle" => "Unsettled",
        "archive" => "Archived",
        "unarchive" => "Unarchived",
        "mark_unread" => "Marked unread",
        _ => "Done:",
    };
    s.to_string()
}

fn organize_now(
    t: &dyn Tools,
    action: &str,
    until: Option<&str>,
    ids: &[String],
) -> Result<usize, String> {
    let mut n = 0;
    for id in ids {
        let mut args = json!({"threadId": id, "action": action});
        if let Some(u) = until {
            args["snoozedUntil"] = json!(u);
        }
        t.call("t3_thread_organize", args)?;
        n += 1;
    }
    Ok(n)
}

/// `t3_rename {thread, title?}`: renames a thread; no title → T3 writes a new one.
pub fn rename(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    rename_with(d, t.as_ref(), p)
}

fn rename_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let th = thread_or_reply!(d, t, p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let old = th["title"].as_str().unwrap_or("").to_string();
    let (args, said) = match str_of(p, "title") {
        Some(new) => (
            json!({"threadId": id, "action": "rename", "title": new}),
            format!("Renamed it to {new}."),
        ),
        None => (
            json!({"threadId": id, "action": "regenerate_title"}),
            "I asked for a new title.".to_string(),
        ),
    };
    t.call("t3_thread_update", args).map_err(failed)?;
    Ok(json!({"thread": id, "was": old, "said": said,
              "undo": undo("t3_rename", json!({"thread": id, "title": old}), &format!("rename it back to {old}"))}))
}

/// `t3_configure {thread, model, effort?}`: switches the thread's model (its permission mode stays).
pub fn configure(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    configure_with(d, t.as_ref(), p)
}

fn configure_with(d: &Daemon, t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let th = thread_or_reply!(d, t, p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    // Restoring a saved selection (the undo) passes it as it was read.
    if let Some(sel) = p.get("selection").filter(|v| v.is_object()) {
        t.call(
            "t3_thread_configure",
            json!({"threadId": id, "modelSelection": sel}),
        )
        .map_err(failed)?;
        return Ok(
            json!({"thread": id, "said": format!("{title} is back on {}.", sel["model"].as_str().unwrap_or("its model"))}),
        );
    }
    let said_model =
        str_of(p, "model").ok_or_else(|| bad("\"model\" (which model) is required"))?;
    let before = t
        .call("t3_thread_configure", json!({"threadId": id}))
        .map_err(failed)?;
    let old = before.get("modelSelection").filter(|v| v.is_object()).cloned().unwrap_or_else(|| {
        json!({"model": before["model"].as_str().or_else(|| th["model"].as_str()), "instanceId": before["providerInstanceId"].as_str().or_else(|| th["providerInstanceId"].as_str())})
    });
    let caps = t
        .call("orchestrator_capabilities", json!({}))
        .map_err(failed)?;
    let m = match pick_model(
        &caps,
        said_model,
        str_of(p, "effort"),
        th["providerInstanceId"].as_str(),
    ) {
        Ok(m) => m,
        Err(e) => return Ok(json!({"found": false, "said": e})),
    };
    t.call(
        "t3_thread_configure",
        json!({"threadId": id, "modelSelection": selection(&m)}),
    )
    .map_err(failed)?;
    Ok(
        json!({"thread": id, "model": m, "said": format!("{title} now runs on {}.", m["label"].as_str().unwrap_or("")),
              "undo": undo("t3_configure", json!({"thread": id, "selection": old}), "switch it back")}),
    )
}

/// `t3_project_change {project, title?, model?, effort?}`: renames a project or sets its default model.
pub fn project_change(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    project_change_with(t.as_ref(), p)
}

fn project_change_with(t: &dyn Tools, p: &Map<String, Value>) -> OpResult {
    let said = str_of(p, "project").ok_or_else(|| bad("\"project\" is required"))?;
    let proj = project_or_reply!(t, said);
    let pid = proj["id"].as_str().unwrap_or("").to_string();
    let mut args = json!({"projectId": pid});
    let mut back = json!({"project": pid});
    let mut words = Vec::new();
    if let Some(title) = str_of(p, "title") {
        args["title"] = json!(title);
        back["title"] = proj["title"].clone();
        words.push(format!("renamed it to {title}"));
    }
    if let Some(sel) = p.get("selection").filter(|v| v.is_object()) {
        args["defaultModelSelection"] = sel.clone();
        words.push("set its model back".into());
    } else if let Some(model) = str_of(p, "model") {
        let caps = t
            .call("orchestrator_capabilities", json!({}))
            .map_err(failed)?;
        let m = match pick_model(&caps, model, str_of(p, "effort"), None) {
            Ok(m) => m,
            Err(e) => return Ok(json!({"found": false, "said": e})),
        };
        args["defaultModelSelection"] = selection(&m);
        if proj["defaultModelSelection"].is_object() {
            back["selection"] = proj["defaultModelSelection"].clone();
        }
        words.push(format!(
            "new threads start on {}",
            m["label"].as_str().unwrap_or("")
        ));
    }
    if words.is_empty() {
        return Err(bad("say a new \"title\" or \"model\""));
    }
    t.call("t3_project_update", args).map_err(failed)?;
    let mut out = json!({"project": pid, "said": format!("{}: {}.", proj["title"].as_str().unwrap_or(said), words.join(", "))});
    if back.as_object().is_some_and(|o| o.len() > 1) {
        out["undo"] = undo("t3_project_change", back, "change it back");
    }
    Ok(out)
}

/// `t3_pr_watch {thread, off?}`: T3 watches the thread's PR (CI, reviews, merge) and wakes Katniss on news.
pub fn pr_watch(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    let th = thread_or_reply!(d, t.as_ref(), p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    let Some((n, repo, _)) = pr_of(t.as_ref(), &id).map_err(failed)? else {
        return Ok(json!({"said": format!("{title} has no PR to watch.")}));
    };
    let off = bool_of(p, "off");
    let args = json!({"threadId": id, "number": n, "repository": repo});
    if off {
        t.call("unwatch_pull_request", args).map_err(failed)?;
        return Ok(
            json!({"pr": n, "said": format!("I stopped watching PR {n}."),
                         "undo": undo("t3_pr_watch", json!({"thread": id}), "watch it again")}),
        );
    }
    let mut a = args;
    a["until"] = json!("checks");
    t.call("watch_pull_request", a).map_err(failed)?;
    Ok(
        json!({"pr": n, "said": format!("I'm watching PR {n}'s CI."),
              "undo": undo("t3_pr_watch", json!({"thread": id, "off": true}), "stop watching it")}),
    )
}

/// `t3_issue_link {thread, issue, off?}`: shows a Jira issue beside the thread in T3.
pub fn issue_link(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    let said =
        str_of(p, "issue").ok_or_else(|| bad("\"issue\" (a Jira key, as said) is required"))?;
    let key = katniss_core::resolve::jira_key_in(said)
        .ok_or_else(|| bad(format!("\u{201c}{said}\u{201d} isn't a Jira key")))?;
    let th = thread_or_reply!(d, t.as_ref(), p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    let args = json!({"threadId": id, "key": key});
    if bool_of(p, "off") {
        t.call("unlink_issue", args).map_err(failed)?;
        return Ok(json!({"said": format!("Unlinked {key} from {title}."),
                         "undo": undo("t3_issue_link", json!({"thread": id, "issue": key}), "link it again")}));
    }
    t.call("link_issue", args).map_err(failed)?;
    Ok(json!({"said": format!("Linked {key} to {title}."),
              "undo": undo("t3_issue_link", json!({"thread": id, "issue": key, "off": true}), "unlink it")}))
}

/// `t3_open {thread? | project?}`: brings T3's window up and says the thread's state. T3 gives outside clients no
/// link that opens one thread in its window (spike T8, 2026-11-29), so the thread is named on screen.
pub fn open(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    // Opening the app needs no sign-in; only naming a thread does (2026-11-29: "open T3 code" was refused with "I'm
    // not signed in to T3 yet").
    let mut link: Option<String> = None;
    let mut out = if str_of(p, "thread").is_some() {
        let t = tools(d)?;
        let th = thread_or_reply!(d, t.as_ref(), p);
        let title = name(th["title"].as_str().unwrap_or(""));
        let id = th["threadId"].as_str().unwrap_or("");
        // The thread itself, by T3's own link (`t3code://threads/<environment>/<thread>`; its environment is in the
        // thread's `link`): 2026-11-30, "Open in T3" only started the app, from outside the desktop session.
        let shown = match th["link"].as_str() {
            Some(l) => l.to_string(),
            None => t
                .call(
                    "t3_thread_read",
                    json!({"threadId": id, "limit": 1, "maxCharsPerItem": 1}),
                )
                .ok()
                .and_then(|r| r["thread"]["link"].as_str().map(str::to_string))
                .unwrap_or_default(),
        };
        link = deep_link(&shown, id);
        json!({"thread": th["threadId"], "title": title, "state": state_word(&th),
               "said": format!("Opening {title} in T3. It is {}.", state_word(&th))})
    } else {
        json!({"said": "Opening T3."})
    };
    // From the desktop session's environment (the daemon may have started before the compositor).
    let mut cmd = match &link {
        Some(url) => {
            let mut c = std::process::Command::new("xdg-open");
            c.arg(url);
            c
        }
        None => {
            let mut c = std::process::Command::new("gtk-launch");
            c.arg("com.t3tools.T3Code");
            c
        }
    };
    let launched = cmd
        .envs(crate::attach::session_env())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok();
    out["opened"] = json!(launched);
    if !launched {
        out["said"] = json!("I couldn't open T3's window.");
    }
    Ok(out)
}

/// T3's app link to one thread, from the thread's own link (`t3-thread://v2/<environment>/<thread>`, Markdown or bare):
/// `t3code://threads/<environment>/<thread>` (T3's `promptLinkAppPath`, read 2026-11-30).
pub(crate) fn deep_link(link: &str, thread: &str) -> Option<String> {
    let at = link.find("t3-thread://v")?;
    let rest = &link[at + "t3-thread://v".len()..];
    let rest = rest.split_once('/')?.1;
    let env = rest.split('/').next().filter(|e| !e.is_empty())?;
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    (!thread.is_empty()).then(|| format!("t3code://threads/{}/{}", enc(env), enc(thread)))
}

// ---- system (the person's yes, held by the gate) ---------------------------------------------------------------

/// `t3_stop {thread}`: interrupts the thread's running turn.
pub fn stop(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    let th = thread_or_reply!(d, t.as_ref(), p);
    let id = th["threadId"].as_str().unwrap_or("").to_string();
    let title = name(th["title"].as_str().unwrap_or(""));
    if state_word(&th) != "running" && state_word(&th) != "waiting for you" {
        return Ok(json!({"thread": id, "said": format!("{title} isn't running.")}));
    }
    t.call("t3_thread_interrupt", json!({"threadId": id, "reason": "Stopped by the person, through Katniss", "clientRequestId": format!("katniss-stop-{id}-{}", th["latestRunId"].as_str().unwrap_or(""))}))
        .map_err(failed)?;
    Ok(json!({"thread": id, "said": format!("Stopped {title}.")}))
}

/// `t3_project_remove {project}`: deletes a project from T3, with its threads; the folder stays on disk.
pub fn project_remove(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = tools(d)?;
    let said = str_of(p, "project").ok_or_else(|| bad("\"project\" is required"))?;
    let proj = project_or_reply!(t.as_ref(), said);
    let pid = proj["id"].as_str().unwrap_or("").to_string();
    let n = t
        .call("t3_thread_list", json!({"projectId": pid, "limit": 200}))
        .ok()
        .and_then(|r| {
            r["total"]
                .as_u64()
                .or_else(|| r["threads"].as_array().map(|a| a.len() as u64))
        })
        .unwrap_or(0);
    t.call(
        "t3_project_delete",
        json!({"projectId": pid, "force": n > 0}),
    )
    .map_err(failed)?;
    Ok(
        json!({"project": pid, "threads": n, "said": format!("Removed {} from T3{}; its folder is still on disk.",
        proj["title"].as_str().unwrap_or(said), if n > 0 { format!(" with its {n} thread{}", if n == 1 { "" } else { "s" }) } else { String::new() })}),
    )
}

/// `t3_connect {}`: signs in to T3 in the browser (on a background thread; the reply says to finish there).
pub fn connect(d: &Arc<Daemon>, _p: &Map<String, Value>) -> OpResult {
    let origin = origin(d).ok_or((
        Code::NotReady,
        "T3 isn't running: I can't find its server".to_string(),
    ))?;
    let d2 = d.clone();
    std::thread::Builder::new()
        .name("t3-signin".into())
        .spawn(move || {
            let s = secrets(&d2);
            let open = |url: &str| {
                let _ = std::process::Command::new("xdg-open")
                    .arg(url)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
            };
            let r = signin::login(&origin, s.as_ref(), &open, std::time::Duration::from_secs(600), now());
            let db = d2.db();
            match r {
                Ok(_) => {
                    let _ = db.execute("UPDATE inbox SET state='done', resolved_at=?1 WHERE key IN ('t3:signin','t3:expiring') AND state='open'", [now()]);
                    drop(db);
                    review_tools(&d2);
                }
                Err(e) => {
                    let _ = integ::warn(&db, "t3:signin", "Sign in to T3 didn't finish", &e.to_string(), now());
                }
            }
        })
        .map_err(|e| (Code::Internal, e.to_string()))?;
    Ok(json!({"started": true, "said": "Approve me in the browser, and pick Full access."}))
}

// ---- the sign-in's life and T3's tools (A19.1) -----------------------------------------------------------------

/// The Inbox items a sign-in needs: none while it is good; "runs out soon" in its last 3 days; "sign in again" once
/// it ran out or T3 refused it. Run at start and every few hours.
pub fn check_signin(d: &Daemon, now: i64) -> SignIn {
    let s = secrets(d);
    let st = signin::status(s.as_ref(), now);
    let db = d.db();
    match st {
        SignIn::Valid { days_left } if days_left < signin::WARN_DAYS => {
            let _ = integ::warn(&db, "t3:expiring", "Sign in to T3 again soon",
                &format!("My T3 sign-in runs out in {} day{}; say \"sign in to T3\" or press Sign in in Settings.", days_left.max(0), if days_left == 1 { "" } else { "s" }), now);
        }
        SignIn::Expired => {
            let _ = integ::warn(&db, "t3:signin", "Sign in to T3 again", "My T3 sign-in ran out; until you sign in again I can't read or start coding threads.", now);
        }
        _ => {}
    }
    st
}

/// At start and every six hours: the sign-in's Inbox items; once a day while signed in, T3's tools reviewed.
pub fn spawn(d: Arc<Daemon>) {
    std::thread::Builder::new()
        .name("t3-signin-check".into())
        .spawn(move || {
            let mut last_review = 0;
            loop {
                let t = now();
                // Signed in is on: the sign-in writes no setting, so a daemon built before A19 keeps loading its config.
                {
                    if let SignIn::Valid { .. } = check_signin(&d, t) {
                        if t - last_review >= 86_400 {
                            review_tools(&d);
                            last_review = t;
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(6 * 3600));
            }
        })
        .expect("t3 sign-in check thread");
}

/// T3 refused the token (401): one Inbox item and no retry loop; the token is kept for the person to replace.
pub fn refused(d: &Daemon) {
    let _ = integ::warn(
        &d.db(),
        "t3:signin",
        "Sign in to T3 again",
        "T3 refused my sign-in (it may have been revoked in T3's Settings → Sharing & access).",
        now(),
    );
}

/// Reads T3's `tools/list` and turns what changed into Inbox items: a new ability, a tool gone, a changed schema.
pub fn review_tools(d: &Daemon) {
    let Ok(url) = client::endpoint(&config(d).t3.url, &d.paths.home).ok_or(()) else {
        return;
    };
    let Some(token) = secrets(d).get(client::TOKEN) else {
        return;
    };
    let c = T3::new(&url, &token);
    match c.list_tools() {
        Ok(list) => record_review(d, &katniss_connect::t3_tools::review(&list)),
        Err(e) if e.contains("sign in to T3 again") => refused(d),
        Err(_) => {}
    }
}

fn record_review(d: &Daemon, r: &katniss_connect::t3_tools::Review) {
    let db = d.db();
    for n in &r.new {
        let _ = integ::warn(&db, &format!("t3:tool:{n}"), &format!("T3 has a new ability: {n}"),
            "Katniss doesn't use it yet. It becomes a capability or an exclusion with a reason (docs/PLAN.md A19.1).", now());
    }
    for g in &r.gone {
        let _ = integ::warn(
            &db,
            &format!("t3:gone:{g}"),
            &format!("T3 no longer offers {g}"),
            "What Katniss did with it stops working until it is replaced.",
            now(),
        );
    }
    for c in &r.changed {
        let _ = integ::warn(
            &db,
            &format!("t3:changed:{}", c.split(':').next().unwrap_or(c)),
            "T3 changed one of its tools",
            c,
            now(),
        );
    }
}

// ---- the person's yes on a preview -----------------------------------------------------------------------------

/// The person confirmed a T3 preview (integration `t3`): do it. A18's `send` kind is `crate::t3::confirmed`'s; the
/// kinds here are A19's. Each call carries the action's own request id where T3 takes one, so a retried confirm
/// never starts a second thread.
pub fn confirmed(d: &Daemon, a: &integ::Confirmed) -> Result<Value, String> {
    let t = tools(d).map_err(|e| e.1)?;
    confirmed_with(t.as_ref(), d, a)
}

fn confirmed_with(t: &dyn Tools, d: &Daemon, a: &integ::Confirmed) -> Result<Value, String> {
    let pl = &a.action.payload;
    match a.action.kind.as_str() {
        "start" => {
            let mut launch = pl["launch"].clone();
            launch["clientRequestId"] = json!(format!("katniss-action-{}", a.action.id));
            let r = t.call("t3_thread_launch", launch)?;
            let id = r["threadId"]
                .as_str()
                .or_else(|| r["thread"]["threadId"].as_str())
                .unwrap_or("")
                .to_string();
            // She follows what she starts (2026-11-30: a thread she started was never followed).
            let title = pl["title"].as_str().unwrap_or("the thread");
            crate::t3::follow(
                d,
                &id,
                title,
                pl["conversation"].as_i64(),
                a.action.id,
                r["runId"].as_str(),
            );
            Ok(
                json!({"thread": id, "said": format!("Started {title}. I'm following it and will tell you what it finds.")}),
            )
        }
        "answer" => {
            t.call("t3_pending_request", json!({"threadId": pl["thread"], "action": "respond", "requestId": pl["request"], "answers": pl["answers"]}))?;
            let more = if pl["more"] == json!(true) {
                " It has another question."
            } else {
                ""
            };
            Ok(json!({"said": format!("Answered {}.{more}", pl["title"].as_str().unwrap_or("it"))}))
        }
        "queue" => {
            t.call("t3_queue", pl["call"].clone())?;
            Ok(json!({"said": "Done."}))
        }
        "organize" => {
            let ids: Vec<String> = pl["threads"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            let action = pl["action"].as_str().unwrap_or("");
            let n = organize_now(t, action, pl["until"].as_str(), &ids)?;
            Ok(json!({"count": n, "said": format!("{} {n} threads.", past(action))}))
        }
        "pr_reply" | "ci_rerun" => {
            let tool = pl["tool"].as_str().unwrap_or("");
            if !matches!(tool, "pull_request_respond" | "ci_rerun") {
                return Err(format!("not a PR action: {tool}"));
            }
            t.call(tool, pl["call"].clone())?;
            Ok(json!({"said": if tool == "ci_rerun" { "CI is running again." } else { "Posted." }}))
        }
        "project_add" => {
            let dest = pl["dest"].as_str().ok_or("no folder")?;
            if let Some(repo) = pl["repo"].as_str() {
                let mut c = json!({"destinationPath": dest});
                if repo.contains("://") || repo.starts_with("git@") {
                    c["remoteUrl"] = json!(repo);
                } else {
                    c["repository"] = json!(repo);
                }
                t.call("t3_project_clone", c)?;
            }
            let mut create = json!({"title": pl["title"], "workspaceRoot": dest});
            if let Some(m) = pl["model"].as_str() {
                if let Ok(caps) = t.call("orchestrator_capabilities", json!({})) {
                    if let Ok(m) = pick_model(&caps, m, None, None) {
                        create["defaultModelSelection"] = selection(&m);
                    }
                }
            }
            let r = t.call("t3_project_create", create)?;
            let _ = d;
            Ok(
                json!({"project": r["projectId"].as_str().or_else(|| r["project"]["id"].as_str()), "said": format!("Added {} to T3.", pl["title"].as_str().unwrap_or("it"))}),
            )
        }
        other => Err(format!("T3 has no action {other:?}")),
    }
}

#[cfg(test)]
mod tests;
