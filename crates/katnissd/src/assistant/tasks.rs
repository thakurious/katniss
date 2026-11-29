//! Tasks (PLAN A18.2, A18.6, A18.8; D51): something that goes on after a turn ends, kept in `assistant_tasks` so it
//! survives a restart. A watch (a coding run, a PR, a Slack reply, a Jira issue), a reminder, or a draft being
//! dictated. Watching is deterministic code ([`super::watch`]); no model runs to watch. This module is the store, the
//! ops the person (and her model) call, the time words they are said with, and drafts.
//!
//! Ops (each a capability, `docs/CAPABILITIES.md`): `task_list`, `task_get`, `task_watch`, `task_cancel`,
//! `task_snooze`, `quiet_set`, `missed_list`, `draft_start`, `draft_change`, `draft_send`. `attention_list` and
//! `attention_next` are the floor's (`engine`).

use chrono::{Datelike, Duration as CDuration, NaiveTime, TimeZone, Timelike};
use katniss_core::proto::Code;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::{now, Daemon};

/// States a task can be in. `proposed`: an armed action waiting for the person's yes.
pub const LIVE: &[&str] = &["proposed", "active", "needs_you"];

fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn str_of<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: i64,
    pub kind: String,
    /// `{kind, id, name}`.
    pub subject: Value,
    pub origin: Value,
    pub state: String,
    pub condition: Value,
    pub then: Value,
    pub said: Option<String>,
    pub body: Vec<String>,
    pub stream: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub expires_at: Option<i64>,
    pub snoozed_until: Option<i64>,
}

impl Task {
    /// Its spoken name ("the auth thread", "Robin's reply", "PR 412").
    pub fn name(&self) -> String {
        self.subject["name"]
            .as_str()
            .unwrap_or("something")
            .to_string()
    }

    pub fn glyph(&self) -> &'static str {
        match self.state.as_str() {
            "needs_you" | "proposed" => "circle-alert",
            "failed" => "circle-x",
            "done" => "circle-check",
            "cancelled" | "expired" => "circle-slash",
            _ => match self.kind.as_str() {
                "remind" => "alarm-clock",
                "draft" => "pencil-line",
                _ => "eye",
            },
        }
    }

    pub fn json(&self, clock: &katniss_core::day::DayClock) -> Value {
        let tz = clock;
        json!({"task": self.id, "kind": self.kind, "subject": self.subject, "name": self.name(),
               "state": self.state, "condition": self.condition, "then": self.then, "said": self.said,
               "draft": if self.kind == "draft" { json!(self.body) } else { Value::Null },
               "stream": self.stream, "created": words_ago(self.created_at, tz),
               "expires_at": self.expires_at, "snoozed_until": self.snoozed_until, "glyph": self.glyph()})
    }
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    let js = |s: String| serde_json::from_str::<Value>(&s).unwrap_or(Value::Null);
    Ok(Task {
        id: r.get(0)?,
        kind: r.get(1)?,
        subject: js(r.get(2)?),
        origin: js(r.get(3)?),
        state: r.get(4)?,
        condition: js(r.get(5)?),
        then: js(r.get(6)?),
        said: r.get(7)?,
        body: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
        stream: r.get(9)?,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
        expires_at: r.get(12)?,
        snoozed_until: r.get(13)?,
    })
}

const COLS: &str = "id, kind, subject, origin, state, condition, then_do, said, body, stream, created_at, updated_at, \
                    expires_at, snoozed_until";

pub fn get(db: &Connection, id: i64) -> Option<Task> {
    db.query_row(
        &format!("SELECT {COLS} FROM assistant_tasks WHERE id = ?1"),
        [id],
        row,
    )
    .optional()
    .ok()
    .flatten()
}

/// Tasks in `states` (all when empty), newest first.
pub fn list(db: &Connection, states: &[&str]) -> Vec<Task> {
    let sql = if states.is_empty() {
        format!("SELECT {COLS} FROM assistant_tasks ORDER BY id DESC LIMIT 200")
    } else {
        let q: Vec<String> = states.iter().map(|s| format!("'{s}'")).collect();
        format!(
            "SELECT {COLS} FROM assistant_tasks WHERE state IN ({}) ORDER BY id DESC LIMIT 200",
            q.join(",")
        )
    };
    db.prepare(&sql)
        .and_then(|mut st| st.query_map([], row)?.collect())
        .unwrap_or_default()
}

pub struct New<'a> {
    pub kind: &'a str,
    pub subject: Value,
    pub origin: Value,
    pub state: &'a str,
    pub condition: Value,
    pub then: Value,
    pub stream: Option<i64>,
    pub expires_at: Option<i64>,
}

/// A new task, or the live one of the same kind and subject already there (V7: asking twice watches once).
pub fn create(db: &Connection, n: &New<'_>, at: i64) -> rusqlite::Result<(i64, bool)> {
    let same: Option<i64> = db
        .query_row(
            "SELECT id FROM assistant_tasks WHERE kind = ?1 AND subject = ?2 AND condition = ?3
             AND state IN ('proposed','active','needs_you') AND kind != 'draft'",
            params![n.kind, n.subject.to_string(), n.condition.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = same {
        return Ok((id, false));
    }
    db.execute(
        "INSERT INTO assistant_tasks(kind, subject, origin, state, condition, then_do, stream, created_at, updated_at,
                                     expires_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9)",
        params![
            n.kind,
            n.subject.to_string(),
            n.origin.to_string(),
            n.state,
            n.condition.to_string(),
            n.then.to_string(),
            n.stream,
            at,
            n.expires_at
        ],
    )?;
    Ok((db.last_insert_rowid(), true))
}

pub fn set_state(db: &Connection, id: i64, state: &str, said: Option<&str>) {
    let _ = db.execute(
        "UPDATE assistant_tasks SET state = ?2, said = COALESCE(?3, said), updated_at = ?4 WHERE id = ?1",
        params![id, state, said.map(|s| katniss_core::redact::redact(s).text), now()],
    );
}

pub fn set_then(db: &Connection, id: i64, then: &Value) {
    let _ = db.execute(
        "UPDATE assistant_tasks SET then_do = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, then.to_string(), now()],
    );
}

pub fn set_condition(db: &Connection, id: i64, c: &Value) {
    let _ = db.execute(
        "UPDATE assistant_tasks SET condition = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, c.to_string(), now()],
    );
}

pub fn set_stream(db: &Connection, id: i64, stream: i64) {
    let _ = db.execute(
        "UPDATE assistant_tasks SET stream = ?2 WHERE id = ?1",
        params![id, stream],
    );
}

/// Whether `event` was seen for this task already; records it when not (a task ignores an event it has seen).
pub fn seen(db: &Connection, id: i64, event: &str) -> bool {
    let list: Vec<String> = db
        .query_row(
            "SELECT seen FROM assistant_tasks WHERE id = ?1",
            [id],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if list.iter().any(|e| e == event) {
        return true;
    }
    let mut list = list;
    list.push(event.to_string());
    let n = list.len();
    if n > 50 {
        list.drain(..n - 50);
    }
    let _ = db.execute(
        "UPDATE assistant_tasks SET seen = ?2, last_event = ?3, updated_at = ?4 WHERE id = ?1",
        params![id, json!(list).to_string(), event, now()],
    );
    false
}

/// News for the person (A18.5), once per event. `priority`: needs_you | failed | done | info. Its id, or `None` when
/// that event was announced already.
#[allow(clippy::too_many_arguments)]
pub fn news(
    db: &Connection,
    task: Option<i64>,
    priority: &str,
    kind: &str,
    subject: &str,
    said: &str,
    offer: Option<&str>,
    event: &str,
) -> Option<i64> {
    let red = |s: &str| katniss_core::redact::redact(s).text;
    let n = db
        .execute(
            "INSERT OR IGNORE INTO assistant_news(task, priority, kind, subject, said, offer, event, created_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![task, priority, kind, red(subject), red(said), offer.map(red), event, now()],
        )
        .ok()?;
    (n > 0).then(|| db.last_insert_rowid())
}

// ---- time in words --------------------------------------------------------------------------------------------------

fn small_number(w: &str) -> Option<u32> {
    if let Ok(n) = w.parse::<u32>() {
        return Some(n);
    }
    const W: &[(&str, u32)] = &[
        ("one", 1),
        ("two", 2),
        ("three", 3),
        ("four", 4),
        ("five", 5),
        ("six", 6),
        ("seven", 7),
        ("eight", 8),
        ("nine", 9),
        ("ten", 10),
        ("eleven", 11),
        ("twelve", 12),
        ("noon", 12),
        ("midday", 12),
    ];
    W.iter().find(|(k, _)| *k == w).map(|(_, n)| *n)
}

/// "four", "4pm", "16:30", "half past four", "4.30" → a time of day (afternoon for 1–7 said without am/pm: a work day).
fn clock_time(words: &[&str]) -> Option<NaiveTime> {
    let joined = words.join(" ");
    let (mut half, mut quarter) = (false, 0i64);
    let mut rest: Vec<&str> = words.to_vec();
    if joined.starts_with("half past ") {
        half = true;
        rest = words[2..].to_vec();
    } else if joined.starts_with("quarter past ") {
        quarter = 15;
        rest = words[2..].to_vec();
    } else if joined.starts_with("quarter to ") {
        quarter = -15;
        rest = words[2..].to_vec();
    }
    let first = *rest.first()?;
    let (body, pm, am) = if let Some(b) = first.strip_suffix("pm") {
        (b, true, false)
    } else if let Some(b) = first.strip_suffix("am") {
        (b, false, true)
    } else {
        let next = rest.get(1).copied().unwrap_or("");
        (
            first,
            next == "pm" || next == "p.m.",
            next == "am" || next == "a.m.",
        )
    };
    // "16:30" and "4.30" arrive as "16 30" and "4 30" (the words are normalised first).
    let minutes_word = rest
        .get(1)
        .filter(|w| w.len() == 2 && w.chars().all(|c| c.is_ascii_digit()))
        .and_then(|w| w.parse::<u32>().ok());
    let (h, m) = if let Some((h, m)) = body.split_once([':', '.']) {
        (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?)
    } else {
        (small_number(body)?, minutes_word.unwrap_or(0))
    };
    if h > 23 || m > 59 {
        return None;
    }
    let mut h = h;
    if pm && h < 12 {
        h += 12;
    } else if am && h == 12 {
        h = 0;
    } else if !pm && !am && (1..=7).contains(&h) {
        h += 12;
    }
    let t = NaiveTime::from_hms_opt(h, m, 0)?;
    let t = if half {
        t + CDuration::minutes(30)
    } else {
        t + CDuration::minutes(quarter)
    };
    Some(t)
}

/// A moment said in words, as epoch seconds: "now", "in 20 minutes", "in an hour", "at four", "at 16:30", "tomorrow
/// at nine", "until five", "till lunch", "tonight", "for an hour", "Monday". `None` when it can't be read.
pub fn when(text: &str, at: i64, clock: &katniss_core::day::DayClock) -> Option<i64> {
    let tz = clock.tz;
    let t = super::orchestra::norm(text);
    let t = t
        .trim_start_matches("until ")
        .trim_start_matches("till ")
        .trim_start_matches("til ")
        .trim_start_matches("by ")
        .trim();
    if matches!(t, "now" | "right now" | "") {
        return Some(at);
    }
    for p in ["in ", "for "] {
        if let Some(rest) = t.strip_prefix(p) {
            if let Some(s) = super::fast::duration(rest) {
                return Some(at + s);
            }
        }
    }
    if let Some(s) = super::fast::duration(t) {
        return Some(at + s);
    }
    let local = tz.timestamp_opt(at, 0).single()?;
    let mut day = local.date_naive();
    let mut words: Vec<&str> = t.split_whitespace().collect();
    if words.first() == Some(&"tomorrow") {
        day = day.succ_opt()?;
        words.remove(0);
    } else if words.first() == Some(&"today") {
        words.remove(0);
    } else if let Some(d) = words
        .first()
        .and_then(|w| katniss_core::dates::parse_phrase(w, day))
    {
        if d > day {
            day = d;
            words.remove(0);
        }
    }
    if words.first() == Some(&"at") {
        words.remove(0);
    }
    let time = match words.as_slice() {
        [] => NaiveTime::from_hms_opt(9, 0, 0)?,
        ["lunch"] | ["lunchtime"] | ["after", "lunch"] => NaiveTime::from_hms_opt(13, 0, 0)?,
        ["tonight"] | ["evening"] | ["this", "evening"] => NaiveTime::from_hms_opt(19, 0, 0)?,
        ["end", "of", "day"] | ["the", "end", "of", "the", "day"] | ["eod"] => {
            NaiveTime::from_hms_opt(18, 0, 0)?
        }
        ["morning"] | ["the", "morning"] => NaiveTime::from_hms_opt(9, 0, 0)?,
        w => clock_time(w)?,
    };
    let mut target = tz
        .from_local_datetime(&day.and_time(time))
        .earliest()?
        .timestamp();
    // "at four" said at five means tomorrow's four.
    if target <= at && t.split_whitespace().next() != Some("today") {
        target += 86_400;
    }
    let _ = (local.weekday(), local.hour());
    Some(target)
}

/// "at 4:00 pm", "tomorrow at 9:00 am": a moment for a sentence.
pub fn moment_words(ts: i64, at: i64, clock: &katniss_core::day::DayClock) -> String {
    let tz = clock.tz;
    let (Some(t), Some(n)) = (
        tz.timestamp_opt(ts, 0).single(),
        tz.timestamp_opt(at, 0).single(),
    ) else {
        return "later".into();
    };
    let clock = t.format("%-I:%M %P").to_string().replace(":00", "");
    if t.date_naive() == n.date_naive() {
        format!("at {clock}")
    } else if Some(t.date_naive()) == n.date_naive().succ_opt() {
        format!("tomorrow at {clock}")
    } else {
        format!("{} at {clock}", t.format("%A"))
    }
}

pub fn words_ago(ts: i64, clock: &katniss_core::day::DayClock) -> String {
    let tz = clock;
    let secs = (now() - ts).max(0);
    let _ = tz;
    match secs {
        0..=59 => "just now".into(),
        60..=119 => "a minute ago".into(),
        120..=3599 => format!("{} minutes ago", secs / 60),
        3600..=7199 => "an hour ago".into(),
        7200..=86_399 => format!("{} hours ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

// ---- resolving what is named ----------------------------------------------------------------------------------------

/// A T3 thread by its title (the collector's copy of T3's threads): (thread id, title).
pub fn t3_thread(db: &Connection, said: &str) -> Option<(String, String)> {
    let mut st = db
        .prepare(
            "SELECT json_extract(meta,'$.t3.thread_id'), COALESCE(json_extract(meta,'$.t3.title'), title)
             FROM sessions WHERE json_extract(meta,'$.t3.thread_id') IS NOT NULL
               AND COALESCE(json_extract(meta,'$.t3.deleted'), 0) = 0
             ORDER BY last_at DESC LIMIT 500",
        )
        .ok()?;
    let rows: Vec<(String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok()?
        .filter_map(Result::ok)
        .collect();
    let words: Vec<String> = super::orchestra::content_words(said);
    let mut best: Option<(usize, (String, String))> = None;
    for (id, title) in rows {
        if id == said {
            return Some((id, title));
        }
        let names = super::orchestra::content_words(&title);
        let n = words
            .iter()
            .filter(|w| {
                names
                    .iter()
                    .any(|x| x == *w || x.starts_with(w.as_str()) && w.len() >= 4)
            })
            .count();
        if n > 0 && best.as_ref().is_none_or(|b| n > b.0) {
            best = Some((n, (id, title)));
        }
    }
    best.map(|b| b.1)
}

/// A Slack person she follows or has heard from: (user id if known, their name).
pub fn slack_person(db: &Connection, said: &str) -> Option<(Option<String>, String)> {
    let first = said
        .split_whitespace()
        .next()?
        .trim_end_matches("'s")
        .to_lowercase();
    if first.len() < 2 {
        return None;
    }
    let sel: Option<(String, String)> = db
        .query_row(
            "SELECT ref, COALESCE(label, ref) FROM selections WHERE integration = 'slack' AND kind = 'person'
             AND lower(COALESCE(label, ref)) LIKE ?1 || '%' LIMIT 1",
            [&first],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    if let Some((id, name)) = sel {
        return Some((Some(id), name));
    }
    db.query_row(
        "SELECT user_id, user_name FROM slack_messages WHERE lower(user_name) LIKE ?1 || '%' ORDER BY ts_s DESC LIMIT 1",
        [&first],
        |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)),
    )
    .optional()
    .ok()
    .flatten()
    .or_else(|| {
        let mut n = first.clone();
        if let Some(c) = n.get(..1) {
            n = c.to_uppercase() + &n[1..];
        }
        Some((None, n))
    })
}

fn first_name(name: &str) -> String {
    name.split_whitespace().next().unwrap_or(name).to_string()
}

// ---- ops ------------------------------------------------------------------------------------------------------------

fn origin(p: &Map<String, Value>) -> Value {
    json!({"conversation": p.get("conversation").and_then(Value::as_i64)})
}

fn task_arg(p: &Map<String, Value>) -> Result<i64, (Code, String)> {
    p.get("task")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("\"task\" is required (task_list finds it by what it is about)"))
}

/// `task_list {state?, kind?, subject?, limit?}`: what she is watching, reminding and drafting, with a count.
pub fn task_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let state = str_of(p, "state").unwrap_or("live");
    let states: Vec<&str> = match state {
        "live" | "active" => LIVE.to_vec(),
        "needs_you" => vec!["needs_you", "proposed"],
        "done" => vec!["done", "failed", "cancelled", "expired"],
        "all" => vec![],
        other => {
            return Err(bad(format!(
                "{other:?} isn't a state: live, needs_you, done or all"
            )))
        }
    };
    let kind = str_of(p, "kind");
    let subject = str_of(p, "subject").map(super::orchestra::content_words);
    let limit = p
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 100) as usize;
    let db = d.db();
    let tasks: Vec<Task> = list(&db, &states)
        .into_iter()
        .filter(|t| kind.is_none_or(|k| t.kind == k || t.kind == format!("watch_{k}")))
        .filter(|t| {
            subject.as_ref().is_none_or(|w| {
                let names = super::orchestra::content_words(&t.name());
                w.iter().any(|x| names.contains(x))
            })
        })
        .take(limit)
        .collect();
    let n = tasks.len();
    let said = match n {
        0 => "I'm not watching anything for you.".to_string(),
        _ => {
            let names: Vec<String> = tasks.iter().take(3).map(spoken_task).collect();
            let more = if n > 3 {
                format!(", and {} more", n - 3)
            } else {
                String::new()
            };
            format!("{}{more}.", capital(&join_and(&names)))
        }
    };
    Ok(
        json!({"tasks": tasks.iter().map(|t| t.json(&d.clock)).collect::<Vec<_>>(), "count": n, "said": said}),
    )
}

/// One task in a few words: "watching the auth thread", "reminding you to check the migration at four".
pub fn spoken_task(t: &Task) -> String {
    let name = t.name();
    match t.kind.as_str() {
        "remind" => format!("a reminder: {name}"),
        "draft" => format!("a draft for {name}"),
        _ if t.state == "proposed" => format!("{name}, waiting for your OK"),
        _ if t.state == "needs_you" => format!("{name}, which needs you"),
        _ => {
            if t.then["mode"] == "armed" {
                format!(
                    "watching {name}, to {}",
                    t.then["what"].as_str().unwrap_or("act")
                )
            } else {
                format!("watching {name}")
            }
        }
    }
}

pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

pub fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        _ => format!(
            "{}, and {}",
            items[..items.len() - 1].join(", "),
            items[items.len() - 1]
        ),
    }
}

/// `task_get {task}`: one task, its subject, state and what was last said about it; a draft's text.
pub fn task_get(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = task_arg(p)?;
    let t = get(&d.db(), id).ok_or((Code::NotFound, "There's no such task.".into()))?;
    let said = if t.kind == "draft" {
        if t.body.is_empty() {
            format!("The draft for {} is empty so far.", t.name())
        } else {
            format!("So far: {}", t.body.join(" "))
        }
    } else {
        format!(
            "{}. {}",
            capital(&spoken_task(&t)),
            t.said.clone().unwrap_or_default()
        )
        .trim()
        .to_string()
    };
    Ok(json!({"task": t.json(&d.clock), "said": said}))
}

/// `task_watch {what, subject?, thread?, pr?, person?, key?, status?, at?, text?, then?, action?}`: watch something
/// and tell the person (say), offer the next step (ask, the default), or, with an `action`, do it once when it
/// happens (armed: a preview the person confirms now; the yes arms it, D51 (7)).
pub fn task_watch(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let what = str_of(p, "what")
        .ok_or_else(|| bad("\"what\" is required: t3_run, pr, slack_reply, jira or remind"))?;
    let cfg = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
    let at = now();
    let tz = &d.clock;
    let db = d.db();
    let expires = Some(at + cfg.assistant.watch_hours as i64 * 3600);
    let (kind, subject, condition, expires_at): (&str, Value, Value, Option<i64>) = match what {
        "remind" => {
            let text = str_of(p, "text")
                .or_else(|| str_of(p, "subject"))
                .ok_or_else(|| bad("\"text\" (what to remind about) is required"))?;
            let when_said =
                str_of(p, "at").ok_or_else(|| bad("\"at\" (when, in words) is required"))?;
            let ts = when(when_said, at, tz)
                .ok_or_else(|| bad(format!("I can't tell when \u{201c}{when_said}\u{201d} is.")))?;
            (
                "remind",
                json!({"kind": "reminder", "id": "", "name": text}),
                json!({"at": ts}),
                Some(ts + 3600),
            )
        }
        "slack_reply" => {
            let who = str_of(p, "person")
                .or_else(|| str_of(p, "subject"))
                .ok_or_else(|| bad("\"person\" (whose reply) is required"))?;
            let (uid, name) =
                slack_person(&db, who).ok_or_else(|| bad("I don't know who that is."))?;
            let first = first_name(&name);
            (
                "watch_slack_reply",
                json!({"kind": "slack_person", "id": uid.clone().unwrap_or_default(), "name": format!("{first}'s reply")}),
                json!({"user_id": uid, "user_name": first, "after": at}),
                expires,
            )
        }
        "jira" => {
            let key = str_of(p, "key")
                .and_then(katniss_core::resolve::jira_key_in)
                .or_else(|| str_of(p, "subject").and_then(katniss_core::resolve::jira_key_in))
                .ok_or_else(|| bad("\"key\" (the Jira issue) is required"))?;
            let status: Option<String> = db
                .query_row(
                    "SELECT status FROM jira_issues WHERE key = ?1",
                    [&key],
                    |r| r.get(0),
                )
                .optional()
                .map_err(internal)?
                .flatten();
            (
                "watch_jira",
                json!({"kind": "jira", "id": key, "name": key}),
                json!({"key": key, "status_was": status, "until": str_of(p, "status")}),
                expires,
            )
        }
        "pr" => {
            let said = str_of(p, "pr")
                .or_else(|| str_of(p, "subject"))
                .ok_or_else(|| bad("\"pr\" (the pull request) is required"))?;
            let number: i64 = said
                .split(|c: char| !c.is_ascii_digit())
                .find(|w| !w.is_empty())
                .and_then(|w| w.parse().ok())
                .ok_or_else(|| bad("Which pull request? Say its number."))?;
            let state: Option<String> = db
                .query_row(
                    "SELECT state FROM prs WHERE number = ?1 ORDER BY updated_at DESC LIMIT 1",
                    [number],
                    |r| r.get(0),
                )
                .optional()
                .map_err(internal)?
                .flatten();
            let until = str_of(p, "status").unwrap_or("ci_passed");
            (
                "watch_pr",
                json!({"kind": "pr", "id": number.to_string(), "name": format!("PR {number}")}),
                json!({"number": number, "state_was": state, "until": until,
                       "thread": str_of(p, "thread")}),
                expires,
            )
        }
        "t3_run" => {
            let said = str_of(p, "thread")
                .or_else(|| str_of(p, "subject"))
                .ok_or_else(|| bad("\"thread\" (which coding thread) is required"))?;
            let (id, title) = t3_thread(&db, said).ok_or_else(|| {
                bad(format!(
                    "I can't find a thread called \u{201c}{said}\u{201d}."
                ))
            })?;
            (
                "watch_t3_run",
                json!({"kind": "t3_thread", "id": id, "name": said_thread(said).unwrap_or_else(|| thread_name(&title))}),
                json!({"thread": id}),
                expires,
            )
        }
        other => {
            return Err(bad(format!(
                "{other:?} can't be watched: t3_run, pr, slack_reply, jira or remind"
            )))
        }
    };
    let action = p.get("action").filter(|a| a.is_object()).cloned();
    let mode = match (&action, str_of(p, "then")) {
        (Some(_), _) => "armed",
        (None, Some("say")) => "say",
        _ => "ask",
    };
    if let Some(a) = &action {
        let tool = a["tool"].as_str().unwrap_or("");
        let cap = katniss_core::capabilities::CAPABILITIES.iter().find(|c| {
            c.target == katniss_core::capabilities::Target::Katniss
                && (c.op == tool || c.tools.contains(&tool))
        });
        match cap {
            Some(c)
                if matches!(
                    c.class,
                    katniss_core::capabilities::Class::Outside
                        | katniss_core::capabilities::Class::System
                        | katniss_core::capabilities::Class::Local
                ) => {}
            _ => {
                return Err(bad(format!(
                    "{tool:?} can't be done later: name an action of mine (an op)"
                )))
            }
        }
    }
    let what_words = action
        .as_ref()
        .and_then(|a| a["what"].as_str().map(str::to_string))
        .unwrap_or_default();
    let then = json!({"mode": mode, "action": action, "what": what_words});
    let state = if mode == "armed" {
        "proposed"
    } else {
        "active"
    };
    let (id, fresh) = create(
        &db,
        &New {
            kind,
            subject: subject.clone(),
            origin: origin(p),
            state,
            condition: condition.clone(),
            then: then.clone(),
            stream: p.get("conversation").and_then(Value::as_i64),
            expires_at,
        },
        at,
    )
    .map_err(internal)?;
    let name = subject["name"].as_str().unwrap_or("it").to_string();
    let said = match (kind, mode) {
        ("remind", _) => format!(
            "I'll remind you {}.",
            moment_words(condition["at"].as_i64().unwrap_or(at), at, &d.clock)
        ),
        (_, "armed") => format!(
            "{} OK?",
            armed_sentence(kind, &name, &condition, &what_words)
        ),
        ("watch_slack_reply", _) => format!(
            "I'll tell you when {} replies.",
            subject["name"]
                .as_str()
                .unwrap_or("they")
                .trim_end_matches("'s reply")
        ),
        ("watch_jira", _) => format!("I'll tell you when {name} moves."),
        ("watch_pr", _) => format!("I'll tell you when {}.", pr_until_words(&name, &condition)),
        _ => format!("I'll tell you when {name} is done."),
    };
    let mut out = json!({"task": id, "created": fresh, "kind": kind, "name": name, "said": said});
    if mode == "armed" {
        // The person's yes arms it (`engine` puts it on the floor as a preview).
        out["arm"] = json!(id);
        out["title"] = json!(armed_sentence(kind, &name, &condition, &what_words));
    }
    Ok(out)
}

/// A thread's spoken name: the person's own words when they named it ("the auth thread"), else its title's first words.
pub fn thread_name(title: &str) -> String {
    if let Some(n) = said_thread(title) {
        return n;
    }
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty())
        .take(3)
        .map(|w| {
            if w.chars().skip(1).any(char::is_uppercase) {
                w.to_string()
            } else {
                w.to_lowercase()
            }
        })
        .collect();
    format!("the {} thread", words.join(" "))
}

/// "the auth thread" said by the person, as they said it.
pub fn said_thread(said: &str) -> Option<String> {
    let s = super::orchestra::norm(said);
    s.contains("thread").then(|| {
        let x = super::orchestra::subject_of(said, &[]).map(|x| x.0);
        x.filter(|x| x.ends_with(" thread"))
    })?
}

fn pr_until_words(name: &str, c: &Value) -> String {
    match c["until"].as_str().unwrap_or("ci_passed") {
        "merged" => format!("{name} is merged"),
        "closed" => format!("{name} is closed"),
        "ci_failed" => format!("CI fails on {name}"),
        "any" => format!("something happens on {name}"),
        _ => format!("CI passes on {name}"),
    }
}

/// "When CI passes on PR 412, I'll merge it." (A18.6: the preview names the condition and the action.)
pub fn armed_sentence(kind: &str, name: &str, c: &Value, what: &str) -> String {
    let what = if what.is_empty() { "do it" } else { what };
    let cond = match kind {
        "watch_pr" => pr_until_words(name, c),
        "watch_slack_reply" => format!("{} replies", name.trim_end_matches("'s reply")),
        "watch_jira" => format!("{name} moves"),
        "watch_t3_run" => format!("{name} is done"),
        _ => name.to_string(),
    };
    format!("When {cond}, I'll {what}.")
}

/// `task_cancel {task, restore?}`: stops watching (or drops a draft); `restore` puts a cancelled task back (its undo).
pub fn task_cancel(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = task_arg(p)?;
    let db = d.db();
    let t = get(&db, id).ok_or((Code::NotFound, "There's no such task.".into()))?;
    if p.get("restore") == Some(&json!(true)) {
        if t.state != "cancelled" {
            return Ok(json!({"task": id, "said": format!("{} is still on.", capital(&t.name()))}));
        }
        let back = t.origin["was"].as_str().unwrap_or("active").to_string();
        set_state(&db, id, &back, None);
        return Ok(
            json!({"task": id, "state": back, "said": format!("Back on: {}.", spoken_task(&t))}),
        );
    }
    if !LIVE.contains(&t.state.as_str()) {
        return Ok(
            json!({"task": id, "state": t.state, "said": format!("{} had already ended.", capital(&t.name()))}),
        );
    }
    let mut origin = t.origin.clone();
    origin["was"] = json!(t.state);
    let _ = db.execute(
        "UPDATE assistant_tasks SET origin = ?2 WHERE id = ?1",
        params![id, origin.to_string()],
    );
    set_state(&db, id, "cancelled", None);
    let said = match (t.kind.as_str(), t.then["mode"].as_str()) {
        ("draft", _) => format!("Dropped the draft for {}.", t.name()),
        ("remind", _) => "I won't remind you.".to_string(),
        (_, Some("armed")) => format!(
            "I won't {} after all.",
            t.then["what"].as_str().unwrap_or("do it")
        ),
        _ => format!("I stopped watching {}.", t.name()),
    };
    Ok(json!({"task": id, "state": "cancelled", "was": t.state, "said": said}))
}

/// `task_snooze {task, until}`: no news about it before then ("not till lunch"); "now" lifts it.
pub fn task_snooze(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = task_arg(p)?;
    let until_said =
        str_of(p, "until").ok_or_else(|| bad("\"until\" (when, in words) is required"))?;
    let at = now();
    let ts = when(until_said, at, &d.clock).ok_or_else(|| {
        bad(format!(
            "I can't tell when \u{201c}{until_said}\u{201d} is."
        ))
    })?;
    let db = d.db();
    let t = get(&db, id).ok_or((Code::NotFound, "There's no such task.".into()))?;
    let _ = db.execute(
        "UPDATE assistant_tasks SET snoozed_until = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, if ts <= at { None } else { Some(ts) }, at],
    );
    let said = if ts <= at {
        format!("I'll tell you about {} again.", t.name())
    } else {
        format!(
            "Nothing about {} until {}.",
            t.name(),
            moment_words(ts, at, &d.clock).trim_start_matches("at ")
        )
    };
    Ok(
        json!({"task": id, "snoozed_until": (ts > at).then_some(ts), "was": t.snoozed_until, "said": said}),
    )
}

/// The quiet rules in force now: (level, muted kinds or subjects).
pub fn quiet_now(db: &Connection, at: i64) -> (String, Vec<String>) {
    let rows: Vec<(Option<String>, Option<String>, Option<String>)> = db
        .prepare(
            "SELECT level, mute_kind, mute_subject FROM assistant_quiet WHERE until_at > ?1 AND ended_at IS NULL
             ORDER BY id",
        )
        .and_then(|mut st| {
            st.query_map([at], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })
        .unwrap_or_default();
    let mut level = "all".to_string();
    let mut mutes = Vec::new();
    for (l, k, s) in rows {
        if let Some(l) = l {
            level = l;
        }
        mutes.extend(k);
        mutes.extend(s);
    }
    (level, mutes)
}

/// `quiet_set {level?, mute?, until, clear?}`: "quiet until five" (none), "only tell me if something needs me"
/// (needs_you), "nothing about T3 till lunch" (mute). Muted news is kept: "what did I miss?" says it. `clear` ends one
/// rule (the undo); `until: now` ends them all.
pub fn quiet_set(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let at = now();
    let db = d.db();
    if let Some(id) = p.get("clear").and_then(Value::as_i64) {
        let _ = db.execute(
            "UPDATE assistant_quiet SET ended_at = ?2 WHERE id = ?1",
            params![id, at],
        );
        return Ok(json!({"cleared": id, "said": "I'll speak up again."}));
    }
    let until_said = str_of(p, "until").unwrap_or("in an hour");
    let ts = when(until_said, at, &d.clock).ok_or_else(|| {
        bad(format!(
            "I can't tell when \u{201c}{until_said}\u{201d} is."
        ))
    })?;
    if ts <= at {
        let _ = db.execute(
            "UPDATE assistant_quiet SET ended_at = ?1 WHERE ended_at IS NULL",
            [at],
        );
        return Ok(json!({"said": "I'll tell you things as they happen again."}));
    }
    let level = str_of(p, "level");
    if let Some(l) = level {
        if !matches!(l, "all" | "needs_you" | "none") {
            return Err(bad("\"level\" is all, needs_you or none"));
        }
    }
    let mute = str_of(p, "mute").map(|m| m.to_lowercase());
    if level.is_none() && mute.is_none() {
        return Err(bad("say a level (all, needs_you, none) or what to mute"));
    }
    let (mute_kind, mute_subject) = match mute.as_deref() {
        Some("t3") | Some("coding") | Some("threads") | Some("coding threads") => {
            (Some("watch_t3_run".to_string()), None)
        }
        Some("slack") => (Some("watch_slack_reply".into()), None),
        Some("jira") => (Some("watch_jira".into()), None),
        Some("prs") | Some("pull requests") | Some("ci") => (Some("watch_pr".into()), None),
        Some(other) => (None, Some(other.to_string())),
        None => (None, None),
    };
    db.execute(
        "INSERT INTO assistant_quiet(level, mute_kind, mute_subject, until_at, created_at) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![level, mute_kind, mute_subject, ts, at],
    )
    .map_err(internal)?;
    let id = db.last_insert_rowid();
    let till = moment_words(ts, at, &d.clock).replacen("at ", "", 1);
    let said = match (level, &mute) {
        (Some("none"), _) => format!("I'll keep quiet until {till}."),
        (Some("needs_you"), _) => {
            format!("Until {till}, I'll only speak up when something needs you.")
        }
        (_, Some(m)) => format!("Nothing about {m} until {till}."),
        _ => format!("I'll tell you everything until {till}."),
    };
    Ok(json!({"quiet": id, "until": ts, "said": said}))
}

/// `missed_list {limit?}`: what she held back or the person didn't hear (muted, shown only during a call or Do Not
/// Disturb), newest last; they count as heard once said.
pub fn missed_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let limit = p
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(10)
        .clamp(1, 50);
    let db = d.db();
    let rows: Vec<(i64, String, Option<String>, String, i64)> = db
        .prepare(
            "SELECT id, said, offer, priority, created_at FROM assistant_news
             WHERE state IN ('muted', 'island', 'waiting') ORDER BY id DESC LIMIT ?1",
        )
        .and_then(|mut st| {
            st.query_map([limit], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect()
        })
        .unwrap_or_default();
    let mut rows = rows;
    rows.reverse();
    let n = rows.len();
    let said = match n {
        0 => "Nothing; you're up to date.".to_string(),
        1 => rows[0].1.clone(),
        n => {
            format!(
                "{} things: {}",
                number_word(n),
                rows.iter()
                    .map(|r| r.1.trim_end_matches('.').to_string())
                    .collect::<Vec<_>>()
                    .join("; ")
            ) + "."
        }
    };
    let at = now();
    for r in &rows {
        let _ = db.execute(
            "UPDATE assistant_news SET state = 'said', said_at = ?2 WHERE id = ?1",
            params![r.0, at],
        );
    }
    Ok(
        json!({"missed": rows.iter().map(|r| json!({"news": r.0, "said": r.1, "offer": r.2, "priority": r.3,
        "when": words_ago(r.4, &d.clock)})).collect::<Vec<_>>(), "count": n, "said": said}),
    )
}

pub fn number_word(n: usize) -> String {
    const W: [&str; 21] = [
        "None",
        "One",
        "Two",
        "Three",
        "Four",
        "Five",
        "Six",
        "Seven",
        "Eight",
        "Nine",
        "Ten",
        "Eleven",
        "Twelve",
        "Thirteen",
        "Fourteen",
        "Fifteen",
        "Sixteen",
        "Seventeen",
        "Eighteen",
        "Nineteen",
        "Twenty",
    ];
    W.get(n).map_or_else(|| n.to_string(), |w| (*w).to_string())
}

// ---- drafts (A18.8) -------------------------------------------------------------------------------------------------

/// What a draft is for, resolved from words: (target kind, id, spoken name).
fn draft_target(
    db: &Connection,
    said: &str,
    kind: Option<&str>,
) -> Option<(String, String, String)> {
    if kind == Some("jira") || katniss_core::resolve::jira_key_in(said).is_some() && kind.is_none()
    {
        let k = katniss_core::resolve::jira_key_in(said)?;
        return Some(("jira".into(), k.clone(), k));
    }
    if kind == Some("t3")
        || said.to_lowercase().contains("thread")
        || kind.is_none() && t3_thread(db, said).is_some() && kind != Some("slack")
    {
        if let Some((id, title)) = t3_thread(db, said) {
            return Some(("t3".into(), id, thread_name(&title)));
        }
        if kind == Some("t3") {
            return None;
        }
    }
    let (uid, name) = slack_person(db, said)?;
    Some(("slack".into(), uid.unwrap_or_default(), first_name(&name)))
}

/// `draft_start {target, kind?, text?}`: "new prompt for the auth thread", "let me dictate a message to Jazer", "draft a
/// comment on AD-2320". Each hold of the talk key then adds what was heard (no model).
pub fn draft_start(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let said = str_of(p, "target").ok_or_else(|| bad("\"target\" (what it is for) is required"))?;
    let db = d.db();
    let (tkind, tid, name) = draft_target(&db, said, str_of(p, "kind"))
        .ok_or_else(|| bad(format!("I can't tell what \u{201c}{said}\u{201d} is.")))?;
    let at = now();
    db.execute(
        "INSERT INTO assistant_tasks(kind, subject, origin, state, condition, then_do, body, stream, created_at,
                                     updated_at)
         VALUES('draft', ?1, ?2, 'active', '{}', '{\"mode\":\"say\"}', ?3, ?4, ?5, ?5)",
        params![
            json!({"kind": tkind, "id": tid, "name": name}).to_string(),
            origin(p).to_string(),
            json!(str_of(p, "text").map(|t| vec![t.to_string()]).unwrap_or_default()).to_string(),
            p.get("conversation").and_then(Value::as_i64),
            at
        ],
    )
    .map_err(internal)?;
    let id = db.last_insert_rowid();
    let what = match tkind.as_str() {
        "t3" => format!("the prompt for {name}"),
        "jira" => format!("the comment on {name}"),
        _ => format!("the message to {name}"),
    };
    Ok(
        json!({"task": id, "target": {"kind": tkind, "id": tid, "name": name},
              "said": format!("Go ahead: I'm writing down {what}. Say \u{201c}send it\u{201d} when you're done.")}),
    )
}

/// Sentences of a draft line, for "the last part" and "the second point".
fn parts(body: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for line in body {
        let mut sp = super::speech::Splitter::default();
        let mut s = sp.feed(line);
        s.extend(sp.flush());
        if s.is_empty() {
            out.push(line.clone());
        } else {
            out.extend(s.into_iter().map(|x| x.text));
        }
    }
    out
}

/// `draft_change {task, op: append|replace_last|drop|set, text?, index?}`: adds a line, changes the last part, drops a
/// part (1-based; 0 = the last), or sets the whole text (the undo).
pub fn draft_change(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = task_arg(p)?;
    let op = str_of(p, "op").unwrap_or("append");
    let db = d.db();
    let t = get(&db, id).ok_or((Code::NotFound, "There's no such draft.".into()))?;
    if t.kind != "draft" || !LIVE.contains(&t.state.as_str()) {
        return Err((Code::NotFound, "That draft is closed.".into()));
    }
    let before = t.body.join(" ");
    let text = str_of(p, "text").map(str::to_string);
    let body: Vec<String> = match op {
        "append" => {
            let mut b = t.body.clone();
            b.push(text.ok_or_else(|| bad("\"text\" is required"))?);
            b
        }
        "set" => vec![text.unwrap_or_default()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect(),
        "replace_last" => {
            let mut s = parts(&t.body);
            let new = text.ok_or_else(|| bad("\"text\" is required"))?;
            if s.is_empty() {
                vec![new]
            } else {
                s.pop();
                s.push(new);
                s
            }
        }
        "drop" => {
            let mut s = parts(&t.body);
            let n = p.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            if s.is_empty() {
                return Err(bad("The draft is empty."));
            }
            let i = if n == 0 { s.len() - 1 } else { n - 1 };
            if i >= s.len() {
                return Err(bad(format!("The draft has {} parts.", s.len())));
            }
            s.remove(i);
            s
        }
        other => return Err(bad(format!("{other:?}: append, replace_last, drop or set"))),
    };
    let red: Vec<String> = body
        .iter()
        .map(|b| katniss_core::redact::redact(b).text)
        .collect();
    let _ = db.execute(
        "UPDATE assistant_tasks SET body = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, json!(red).to_string(), now()],
    );
    let said = match op {
        "append" => "Added.".to_string(),
        "set" => "Put back.".into(),
        "replace_last" => "Changed the last part.".into(),
        _ => "Dropped it.".into(),
    };
    Ok(json!({"task": id, "draft": red, "before": before, "said": said}))
}

/// `draft_send {task}`: the draft becomes the normal preview for its target (a T3 prompt, a Slack message, a Jira
/// comment), which then waits for the person's yes. The draft ends.
pub fn draft_send(d: &std::sync::Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let id = task_arg(p)?;
    let t = get(&d.db(), id).ok_or((Code::NotFound, "There's no such draft.".into()))?;
    if t.kind != "draft" || !LIVE.contains(&t.state.as_str()) {
        return Err((Code::NotFound, "That draft is closed.".into()));
    }
    let text = t.body.join(" ");
    if text.trim().is_empty() {
        return Err(bad("The draft is empty: say what to write first."));
    }
    let target = &t.subject;
    let tid = target["id"].as_str().unwrap_or("");
    let (op, params) = match target["kind"].as_str() {
        Some("t3") => ("t3_send", json!({"thread": tid, "text": text})),
        Some("jira") => ("jira_comment", json!({"key": tid, "text": text})),
        _ => (
            "remote_propose",
            json!({"server": "slack", "tool": "slack_dm", "args": {"user": tid, "text": text}}),
        ),
    };
    let r = super::engine::run_as_person(d, op, params)?;
    set_state(&d.db(), id, "done", Some("Sent to the preview."));
    let mut out = r;
    out["draft"] = json!(id);
    if out.get("said").is_none() {
        out["said"] = json!(format!("Here it is for {}. Send it?", t.name()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_read_from_words() {
        let utc: chrono_tz::Tz = "UTC".parse().unwrap();
        let tz = &katniss_core::day::DayClock::new(utc, NaiveTime::from_hms_opt(4, 0, 0).unwrap());
        // 2026-11-29 10:00 UTC
        let at = 1_795_946_400;
        let at_local = utc.timestamp_opt(at, 0).unwrap();
        assert_eq!(at_local.hour(), 10);
        assert_eq!(when("in 20 minutes", at, tz), Some(at + 1200));
        assert_eq!(when("for an hour", at, tz), Some(at + 3600));
        let four = when("at four", at, tz).unwrap();
        assert_eq!(utc.timestamp_opt(four, 0).unwrap().hour(), 16);
        let nine = when("tomorrow at 9am", at, tz).unwrap();
        assert_eq!(nine - at, 23 * 3600);
        assert_eq!(
            utc.timestamp_opt(when("till lunch", at, tz).unwrap(), 0)
                .unwrap()
                .hour(),
            13
        );
        assert_eq!(
            utc.timestamp_opt(when("until 16:30", at, tz).unwrap(), 0)
                .unwrap()
                .minute(),
            30
        );
        let early = when("at 8am", at, tz).unwrap();
        assert!(early > at, "a time passed today is tomorrow's");
        assert_eq!(when("now", at, tz), Some(at));
        assert!(when("whenever", at, tz).is_none());
    }

    #[test]
    fn a_watch_is_made_once_and_its_events_are_seen_once() {
        let db = katniss_core::db::open_in_memory().unwrap();
        let n = New {
            kind: "watch_jira",
            subject: json!({"kind": "jira", "id": "TD-74", "name": "TD-74"}),
            origin: json!({}),
            state: "active",
            condition: json!({"key": "TD-74"}),
            then: json!({"mode": "ask"}),
            stream: None,
            expires_at: None,
        };
        let (a, fresh) = create(&db, &n, 1).unwrap();
        assert!(fresh);
        let (b, again) = create(&db, &n, 2).unwrap();
        assert_eq!((a, again), (b, false), "asked twice, watched once (V7)");
        assert!(!seen(&db, a, "jira:TD-74:Done"));
        assert!(
            seen(&db, a, "jira:TD-74:Done"),
            "the same event twice is seen once"
        );
        assert!(news(
            &db,
            Some(a),
            "done",
            "watch_jira",
            "TD-74",
            "TD-74 moved to Done.",
            None,
            "e1"
        )
        .is_some());
        assert!(news(
            &db,
            Some(a),
            "done",
            "watch_jira",
            "TD-74",
            "TD-74 moved to Done.",
            None,
            "e1"
        )
        .is_none());
    }

    #[test]
    fn an_armed_action_says_its_condition_and_what_it_will_do() {
        assert_eq!(
            armed_sentence(
                "watch_pr",
                "PR 412",
                &json!({"until": "ci_passed"}),
                "merge it"
            ),
            "When CI passes on PR 412, I'll merge it."
        );
        assert_eq!(
            armed_sentence(
                "watch_slack_reply",
                "Robin's reply",
                &json!({}),
                "forward it to Jazer"
            ),
            "When Robin replies, I'll forward it to Jazer."
        );
    }
}
