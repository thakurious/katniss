//! Routines (PLAN A26, D62): what she keeps doing on her own, by the card the person agreed. This module is the store
//! and the `routine {action}` op the person, her model and the panel call; [`run`] runs them, [`scope`] is the tool
//! door a run's model goes through, [`card`] checks a card's shape.
//!
//! The model understands (the card's words, every item, what to ask); the host keeps the rails: the card's tool lists,
//! its schedule and sources, hours and limit, redaction, the log, and the questions and drafts on the floor (D62 (4)).

pub mod card;
pub mod run;
pub mod scope;

use std::sync::Arc;

use katniss_core::proto::Code;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::{now, Daemon};

/// The turn of hers that last drafted each routine (A26, the human's agreement): Start from that same turn is refused.
static DRAFTED_IN: std::sync::Mutex<Vec<(i64, String)>> = std::sync::Mutex::new(Vec::new());

fn drafted_in(id: i64, turn: Option<&str>) {
    let mut g = DRAFTED_IN.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|(r, _)| *r != id);
    if let Some(t) = turn {
        g.push((id, t.to_string()));
    }
}

fn same_turn(id: i64, turn: Option<&str>) -> bool {
    turn.is_some_and(|t| {
        DRAFTED_IN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|(r, x)| *r == id && x == t)
    })
}

/// A removed routine can be brought back this long; then it is deleted with its log.
pub const KEEP_REMOVED_SECS: i64 = 30 * 86_400;

fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn red(s: &str) -> String {
    katniss_core::redact::redact(s).text
}

#[derive(Debug, Clone)]
pub struct Routine {
    pub id: i64,
    pub name: String,
    pub state: String,
    pub version: i64,
    pub card: Value,
    pub checked_version: Option<i64>,
    pub check_ok: Option<bool>,
    pub check_result: Value,
    pub started_version: Option<i64>,
    pub note: Option<String>,
    pub hold_until: Option<i64>,
    pub cursor_at: Option<i64>,
    pub fired_at: Option<i64>,
    pub digest_at: Option<i64>,
    pub failures: i64,
    pub conversation: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub removed_at: Option<i64>,
}

const COLS: &str = "id, name, state, version, card, checked_version, check_ok, check_result, started_version, note, \
                    hold_until, cursor_at, fired_at, digest_at, failures, conversation, created_at, updated_at, removed_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Routine> {
    let js = |s: Option<String>| {
        s.and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null)
    };
    Ok(Routine {
        id: r.get(0)?,
        name: r.get(1)?,
        state: r.get(2)?,
        version: r.get(3)?,
        card: js(r.get(4)?),
        checked_version: r.get(5)?,
        check_ok: r.get::<_, Option<i64>>(6)?.map(|v| v != 0),
        check_result: js(r.get(7)?),
        started_version: r.get(8)?,
        note: r.get(9)?,
        hold_until: r.get(10)?,
        cursor_at: r.get(11)?,
        fired_at: r.get(12)?,
        digest_at: r.get(13)?,
        failures: r.get(14)?,
        conversation: r.get(15)?,
        created_at: r.get(16)?,
        updated_at: r.get(17)?,
        removed_at: r.get(18)?,
    })
}

pub fn get(db: &Connection, id: i64) -> Option<Routine> {
    db.query_row(
        &format!("SELECT {COLS} FROM routines WHERE id = ?1"),
        [id],
        row,
    )
    .optional()
    .ok()
    .flatten()
}

pub fn all(db: &Connection, removed_too: bool) -> Vec<Routine> {
    let q = if removed_too {
        format!("SELECT {COLS} FROM routines ORDER BY id")
    } else {
        format!("SELECT {COLS} FROM routines WHERE state != 'removed' ORDER BY id")
    };
    db.prepare(&q)
        .and_then(|mut s| s.query_map([], row)?.collect())
        .unwrap_or_default()
}

/// The routine `p.routine` names: its number, or words of its name ("the Slack desk", "slack desk").
pub fn find(db: &Connection, p: &Map<String, Value>) -> Result<Routine, (Code, String)> {
    let v = p
        .get("routine")
        .ok_or_else(|| bad("which routine? (its name or number, from routine list)"))?;
    if let Some(id) = v
        .as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    {
        return get(db, id).ok_or_else(|| (Code::NotFound, format!("there's no routine {id}")));
    }
    let words = norm(v.as_str().unwrap_or(""));
    if words.is_empty() {
        return Err(bad("which routine? (its name or number)"));
    }
    let list = all(db, true);
    let hits: Vec<&Routine> = list
        .iter()
        .filter(|r| {
            let n = norm(&r.name);
            n == words || n.contains(&words) || words.contains(&n)
        })
        .collect();
    // A live one before a removed one of the same name.
    let best = hits
        .iter()
        .find(|r| r.state != "removed")
        .or_else(|| hits.first());
    match (best, hits.len()) {
        (Some(r), 1) => Ok((*r).clone()),
        (Some(r), _) if norm(&r.name) == words => Ok((*r).clone()),
        (Some(_), n) => Err(bad(format!(
            "{n} routines match \"{}\": {}",
            words,
            hits.iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
        (None, _) => Err((Code::NotFound, format!("no routine is called \"{words}\""))),
    }
}

fn norm(s: &str) -> String {
    let s = s.to_lowercase();
    let s = s
        .trim()
        .trim_start_matches("the ")
        .trim_end_matches(" routine")
        .trim();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One line of a routine's log (PLAN A26.5). Questions and drafts are `open` until the person answers.
#[allow(clippy::too_many_arguments)]
pub fn event(
    db: &Connection,
    routine: i64,
    run: Option<i64>,
    kind: &str,
    level: &str,
    title: &str,
    detail: &Value,
    state: Option<&str>,
    rehearsal: bool,
) -> i64 {
    let detail = red(&detail.to_string());
    let _ = db.execute(
        "INSERT INTO routine_events(routine, run, kind, level, title, detail, state, rehearsal, at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            routine,
            run,
            kind,
            level,
            red(title),
            detail,
            state,
            rehearsal,
            now()
        ],
    );
    db.last_insert_rowid()
}

fn set(db: &Connection, id: i64, sql: &str, p: &[&dyn rusqlite::ToSql]) {
    let mut all: Vec<&dyn rusqlite::ToSql> = vec![&id];
    all.extend_from_slice(p);
    let _ = db.execute(
        &format!("UPDATE routines SET {sql}, updated_at = strftime('%s','now') WHERE id = ?1"),
        all.as_slice(),
    );
}

pub fn set_state(db: &Connection, id: i64, state: &str, note: Option<&str>) {
    set(db, id, "state = ?2, note = ?3", &[&state, &note]);
}

/// Every name of her abilities a card may list: her own, and the live Slack and Jira tools when those are on.
pub fn known_tools(d: &Daemon) -> Vec<String> {
    let mut out = card::own_tools();
    for server in ["slack", "jira"] {
        let mut p = Map::new();
        p.insert("server".into(), json!(server));
        if let Ok(v) = crate::connectors::remote_tools(d, &p) {
            out.extend(
                v["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t["name"].as_str().map(str::to_string)),
            );
        }
    }
    out
}

/// What can't work on a card, known without the model (A26.2): a Slack or Jira tool that writes, on its lists, while
/// that integration's write switch is off (live 2026-11-30: a routine's drafts failed on "writing to Slack is off").
pub fn host_problems(d: &Daemon, c: &Value) -> Vec<String> {
    let listed: Vec<String> = card::tools_on(c, "on_its_own")
        .into_iter()
        .chain(card::tools_on(c, "asks_first"))
        .collect();
    let mut out = Vec::new();
    for (server, label) in [("slack", "Slack"), ("jira", "Jira")] {
        let mine: Vec<&String> = listed
            .iter()
            .filter(|t| t.starts_with(&format!("{server}_")))
            .collect();
        if mine.is_empty() {
            continue;
        }
        let mut p = Map::new();
        p.insert("server".into(), json!(server));
        let Ok(v) = crate::connectors::remote_tools(d, &p) else {
            out.push(format!(
                "{label} isn't reachable now, so {} can't be checked.",
                mine.iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            continue;
        };
        if v["write_back"] == json!(false) {
            let writes: Vec<&str> = mine
                .iter()
                .filter(|t| {
                    v["tools"].as_array().into_iter().flatten().any(|x| {
                        x["name"].as_str() == Some(t.as_str())
                            && !matches!(x["class"].as_str(), Some("read" | "local"))
                    })
                })
                .map(|s| s.as_str())
                .collect();
            if !writes.is_empty() {
                out.push(format!(
                    "Writing to {label} is switched off, so {} can't be used (not even as a draft): switch it on in \
                     Agents and integrations, or take it off the card.",
                    writes.join(", ")
                ));
            }
        }
    }
    out
}

fn sentence(r: &Routine) -> String {
    let c = &r.card;
    match r.state.as_str() {
        "live" if r.hold_until.is_some_and(|h| h > now()) => format!(
            "{} is holding: {}.",
            r.name,
            r.note.as_deref().unwrap_or("it reached its limit")
        ),
        "live" => format!(
            "{} is live: {}.",
            r.name,
            card::trigger_words(c).to_lowercase()
        ),
        "paused" => format!("{} is paused.", r.name),
        "ended" => format!("{} ended at its time.", r.name),
        "checking" => format!("{} is being checked.", r.name),
        "removed" => format!("{} was removed.", r.name),
        _ => format!("{} is a draft.", r.name),
    }
}

fn counts_today(db: &Connection, d: &Daemon, id: i64) -> Value {
    let (from, _) = d.clock.bounds(d.clock.day_of(now()));
    let mut by: Map<String, Value> = Map::new();
    if let Ok(mut st) = db.prepare(
        "SELECT kind, COUNT(*) FROM routine_events WHERE routine = ?1 AND at >= ?2 AND rehearsal = 0 GROUP BY kind",
    ) {
        if let Ok(rows) = st.query_map(params![id, from], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
            for (k, n) in rows.flatten() {
                by.insert(k, json!(n));
            }
        }
    }
    let requests: i64 = db
        .query_row(
            "SELECT COALESCE(SUM(requests), 0) FROM routine_runs WHERE routine = ?1 AND started_at >= ?2",
            params![id, from],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let runs: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM routine_runs WHERE routine = ?1 AND started_at >= ?2 AND mode = 'live'",
            params![id, from],
            |r| r.get(0),
        )
        .unwrap_or(0);
    json!({"events": by, "requests": requests, "runs": runs})
}

/// Requests all routines used today.
pub fn requests_today(db: &Connection, d: &Daemon) -> i64 {
    let (from, _) = d.clock.bounds(d.clock.day_of(now()));
    db.query_row(
        "SELECT COALESCE(SUM(requests), 0) FROM routine_runs WHERE started_at >= ?1",
        [from],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

pub fn events(db: &Connection, id: i64, only: Option<&str>, limit: i64) -> Vec<Value> {
    let q = "SELECT id, run, kind, level, title, detail, state, answer, rehearsal, at FROM routine_events
             WHERE routine = ?1 AND (?2 IS NULL OR kind = ?2 OR (?2 = 'waiting' AND state = 'open'))
             ORDER BY at DESC, id DESC LIMIT ?3";
    db.prepare(q)
        .and_then(|mut s| {
            s.query_map(params![id, only, limit], |r| {
                let detail: String = r.get(5)?;
                Ok(json!({"event": r.get::<_, i64>(0)?, "run": r.get::<_, Option<i64>>(1)?, "kind": r.get::<_, String>(2)?,
                          "level": r.get::<_, String>(3)?, "title": r.get::<_, String>(4)?,
                          "detail": serde_json::from_str::<Value>(&detail).unwrap_or(Value::Null),
                          "state": r.get::<_, Option<String>>(6)?, "answer": r.get::<_, Option<String>>(7)?,
                          "rehearsal": r.get::<_, bool>(8)?, "at": r.get::<_, i64>(9)?}))
            })?
            .collect()
        })
        .unwrap_or_default()
}

/// The questions and drafts waiting for the person.
pub fn waiting(db: &Connection, id: i64) -> Vec<Value> {
    events(db, id, Some("waiting"), 20)
}

/// A routine as the person, her model and the panel read it.
pub fn json_of(d: &Daemon, db: &Connection, r: &Routine, recent: i64) -> Value {
    let t = now();
    let next = if r.state == "live" {
        card::next_fire(&r.card, r.fired_at.unwrap_or(t), &d.clock)
    } else {
        None
    };
    json!({
        "routine": r.id, "name": r.name, "state": r.state, "version": r.version, "card": r.card,
        "trigger": card::trigger_words(&r.card),
        "until": card::until_words(&r.card, &d.clock, t),
        "holding": r.hold_until.filter(|h| *h > t).map(|_| r.note.clone()),
        "note": r.note, "next_at": next,
        "check": if r.checked_version.is_some() {
            json!({"version": r.checked_version, "ok": r.check_ok, "result": r.check_result,
                   "current": r.checked_version == Some(r.version)})
        } else { Value::Null },
        "started_version": r.started_version,
        "waiting": waiting(db, r.id),
        "today": counts_today(db, d, r.id),
        "recent": if recent > 0 { json!(events(db, r.id, None, recent)) } else { Value::Null },
        "removed_at": r.removed_at,
        "conversation": r.conversation,
        "created_at": r.created_at,
        "said": sentence(r),
    })
}

// ---- the op ---------------------------------------------------------------------------------------------------------

/// `routine {action, …}` (PLAN A26.6): one op, one capability per action (its class decides the gate).
pub fn op(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let action = p
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("\"action\" is required"))?;
    match action {
        "draft" => draft(d, p),
        "list" => list(d, p),
        "get" => {
            let db = d.db();
            let r = find(&db, p)?;
            Ok(json_of(d, &db, &r, 8))
        }
        "log" => log(d, p),
        "versions" => versions(d, p),
        "check" | "rehearse" | "run" => spend(d, p, action),
        "start" => start(d, p),
        "pause" | "resume" | "remove" | "restore" => state_change(d, p, action),
        "answer" => answer(d, p),
        "send" => send(d, p),
        other => Err(bad(format!("{other:?} isn't a routine action"))),
    }
}

fn draft(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let raw = p
        .get("card")
        .ok_or_else(|| bad("draft needs the whole card"))?;
    let known = known_tools(d);
    let c = card::validate(raw, &|t| known.iter().any(|k| k == t)).map_err(bad)?;
    if card::until_ts(&c, &d.clock).is_some_and(|u| u <= now()) {
        return Err(bad(format!(
            "until has already passed ({}): give a time still to come",
            c["until"].as_str().unwrap_or("")
        )));
    }
    let why = p
        .get("why")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let t = now();
    let conv = p.get("conversation").and_then(Value::as_i64);
    let db = d.db();
    let name = c["name"].as_str().unwrap_or("Routine").to_string();
    // A draft that names no routine but has the name of one that exists changes it (live 2026-12-01: a changed card
    // without `routine` made a second "PR reviews").
    let existing = if p.contains_key("routine") {
        Some(find(&db, p)?)
    } else {
        all(&db, false)
            .into_iter()
            .rev()
            .find(|r| norm(&r.name) == norm(&name))
    };
    let card_text = red(&c.to_string());
    let (id, version, state) = match existing {
        Some(r) if r.state == "removed" => {
            return Err(bad(format!("{} was removed: restore it first", r.name)))
        }
        Some(r) => {
            if r.card == c {
                return Ok(
                    json!({"routine": r.id, "version": r.version, "state": r.state, "card": r.card,
                                 "unchanged": true, "said": format!("{} is already like that.", r.name)}),
                );
            }
            let v = r.version + 1;
            // Doing more alone than the started version needs the person's Start again (D62 (2)).
            let started = r.started_version.and_then(|sv| version_card(&db, r.id, sv));
            let state = match (r.state.as_str(), started) {
                ("live" | "paused", Some(s)) if card::widens(&s, &c) => "draft",
                (s, _) => s,
            }
            .to_string();
            db.execute(
                "UPDATE routines SET name = ?2, card = ?3, version = ?4, state = ?5, updated_at = ?6 WHERE id = ?1",
                params![r.id, name, card_text, v, state, t],
            )
            .map_err(internal)?;
            (r.id, v, state)
        }
        None => {
            db.execute(
                "INSERT INTO routines(name, state, version, card, conversation, created_at, updated_at)
                 VALUES(?1, 'draft', 1, ?2, ?3, ?4, ?4)",
                params![name, card_text, conv, t],
            )
            .map_err(internal)?;
            (db.last_insert_rowid(), 1, "draft".to_string())
        }
    };
    let _ = db.execute(
        "INSERT OR REPLACE INTO routine_versions(routine, version, card, why, at) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![id, version, card_text, red(&why), t],
    );
    drafted_in(id, p.get("turn").and_then(Value::as_str));
    let r = get(&db, id).ok_or_else(|| internal("it vanished"))?;
    let mut v = json_of(d, &db, &r, 0);
    v["said"] = json!(match state.as_str() {
        "draft" if version > 1 && r.started_version.is_some() => format!(
            "{} changed: it may now do more on its own, so it waits for your Start again.",
            r.name
        ),
        "draft" => format!(
            "{} is drafted. When it's agreed, Start checks it and makes it live.",
            r.name
        ),
        _ => format!("{} changed (version {version}).", r.name),
    });
    Ok(v)
}

pub fn version_card(db: &Connection, id: i64, version: i64) -> Option<Value> {
    db.query_row(
        "SELECT card FROM routine_versions WHERE routine = ?1 AND version = ?2",
        params![id, version],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| serde_json::from_str(&s).ok())
}

fn list(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let want = p.get("state").and_then(Value::as_str).unwrap_or("");
    let text = p
        .get("text")
        .and_then(Value::as_str)
        .map(norm)
        .unwrap_or_default();
    let db = d.db();
    let rows: Vec<Value> = all(&db, want == "removed")
        .iter()
        .filter(|r| match want {
            "" | "all" => r.state != "removed",
            "needs_you" => {
                !waiting(&db, r.id).is_empty() || r.hold_until.is_some_and(|h| h > now())
            }
            s => r.state == s,
        })
        .filter(|r| text.is_empty() || norm(&r.name).contains(&text))
        .map(|r| json_of(d, &db, r, 0))
        .collect();
    let n = rows.len();
    let waiting: usize = rows
        .iter()
        .map(|r| r["waiting"].as_array().map_or(0, Vec::len))
        .sum();
    let said = match (n, waiting) {
        (0, _) => "You have no routines yet.".to_string(),
        (1, 0) => rows[0]["said"].as_str().unwrap_or("").to_string(),
        (n, 0) => format!(
            "You have {} routines.",
            crate::assistant::tasks::number_word(n)
        ),
        (n, w) => format!(
            "You have {} routines; {} waiting for you.",
            crate::assistant::tasks::number_word(n),
            if w == 1 {
                "one thing is".to_string()
            } else {
                format!("{} things are", crate::assistant::tasks::number_word(w))
            }
        ),
    };
    Ok(json!({"routines": rows, "count": n, "waiting": waiting,
              "requests_today": requests_today(&db, d), "said": said}))
}

fn log(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let db = d.db();
    let r = find(&db, p)?;
    let kind = p
        .get("kind")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let limit = p
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(30)
        .clamp(1, 200);
    let ev = events(&db, r.id, kind, limit);
    let n = ev.len();
    Ok(
        json!({"routine": r.id, "name": r.name, "events": ev, "count": n,
              "said": if n == 0 { format!("{} hasn't done anything yet.", r.name) }
                      else { format!("Here's what {} did.", r.name) }}),
    )
}

/// What changed from one card to the next, a line each ("+ rule: …", "- on its own: slack dm").
pub fn changes(old: &Value, new: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let texts = |c: &Value, k: &str| -> Vec<String> {
        c[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| {
                x.as_str().map(str::to_string).or_else(|| {
                    let t = x["tool"].as_str()?.replace('_', " ");
                    Some(match x["when"].as_str().filter(|w| !w.trim().is_empty()) {
                        Some(w) => format!("{t} ({w})"),
                        None => t,
                    })
                })
            })
            .collect()
    };
    for (k, word) in [
        ("rules", "rule"),
        ("on_its_own", "on its own"),
        ("asks_first", "asks first"),
        ("never", "never"),
    ] {
        let (a, b) = (texts(old, k), texts(new, k));
        for x in b.iter().filter(|x| !a.contains(x)) {
            out.push(format!("+ {word}: {x}"));
        }
        for x in a.iter().filter(|x| !b.contains(x)) {
            out.push(format!("- {word}: {x}"));
        }
    }
    for (k, word) in [
        ("trigger", "when"),
        ("hours", "hours"),
        ("digest", "digest"),
        ("daily_requests", "requests a day"),
        ("name", "name"),
        ("purpose", "purpose"),
    ] {
        if old[k] != new[k] {
            let show = |v: &Value| match k {
                "trigger" => card::trigger_words(&json!({"trigger": v})),
                _ => match v {
                    Value::String(s) => s.clone(),
                    Value::Null => "none".into(),
                    v => v.to_string(),
                },
            };
            out.push(format!("~ {word}: {} → {}", show(&old[k]), show(&new[k])));
        }
    }
    out
}

/// `versions {routine}`: every version of its card, newest first, with why and what changed from the one before.
fn versions(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let db = d.db();
    let r = find(&db, p)?;
    let rows: Vec<(i64, String, Option<String>, i64)> = db
        .prepare("SELECT version, card, why, at FROM routine_versions WHERE routine = ?1 ORDER BY version")
        .and_then(|mut s| s.query_map([r.id], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)))?.collect())
        .map_err(internal)?;
    let mut out: Vec<Value> = Vec::new();
    let mut prev = Value::Null;
    for (v, card, why, at) in rows {
        let c: Value = serde_json::from_str(&card).unwrap_or(Value::Null);
        let ch = if prev.is_null() {
            vec!["first version".to_string()]
        } else {
            changes(&prev, &c)
        };
        out.push(json!({"version": v, "why": why.filter(|w| !w.trim().is_empty()), "at": at, "changes": ch,
                        "started": r.started_version == Some(v), "current": r.version == v}));
        prev = c;
    }
    out.reverse();
    let n = out.len();
    Ok(
        json!({"routine": r.id, "name": r.name, "rules": r.card["rules"], "versions": out,
              "said": format!("{} has {} version{}.", r.name, crate::assistant::tasks::number_word(n), if n == 1 { "" } else { "s" })}),
    )
}

fn spend(d: &Arc<Daemon>, p: &Map<String, Value>, action: &str) -> OpResult {
    let r = find(&d.db(), p)?;
    if r.state == "removed" {
        return Err(bad(format!("{} was removed", r.name)));
    }
    if action == "run" && r.state != "live" {
        return Err(bad(format!(
            "{} isn't live: start or resume it first",
            r.name
        )));
    }
    let mode = match action {
        "check" => "check",
        "rehearse" => "rehearsal",
        _ => "live",
    };
    let trigger = match mode {
        "live" => json!({"kind": "now"}),
        _ => json!({"kind": mode}),
    };
    run::launch(d.clone(), r.id, mode, trigger, None).map_err(bad)?;
    Ok(
        json!({"routine": r.id, "started": mode, "said": match mode {
            "check" => format!("Checking {} on your real data; nothing changes. I'll tell you what I find.", r.name),
            "rehearsal" => format!("Trying {} on the last day; nothing is sent. I'll show you what it would have done.", r.name),
            _ => format!("Running {} now.", r.name),
        }}),
    )
}

/// Start (D62 (2)): the person's standing yes for the card's current version. A version whose check hasn't passed is
/// checked first, and goes live only if the check passes.
fn start(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let r = find(&d.db(), p)?;
    if card::until_ts(&r.card, &d.clock).is_some_and(|u| u <= now()) {
        return Err(bad(format!(
            "{}'s end time has passed: change its until (a draft with a new end), then start it",
            r.name
        )));
    }
    if same_turn(r.id, p.get("turn").and_then(Value::as_str)) {
        return Err(bad(format!(
            "{} was drafted in this same message: show the person the card, settle what is open, and start it only \
             when they agree, in a later message",
            r.name
        )));
    }
    match r.state.as_str() {
        "removed" => return Err(bad(format!("{} was removed: restore it first", r.name))),
        "live" if r.started_version == Some(r.version) => {
            return Ok(
                json!({"routine": r.id, "state": "live", "said": format!("{} is already live.", r.name)}),
            )
        }
        "checking" => {
            return Ok(json!({"routine": r.id, "state": "checking",
                             "said": format!("{} is being checked; it starts if the check passes.", r.name)}))
        }
        _ => {}
    }
    if r.checked_version == Some(r.version) && r.check_ok == Some(true) {
        go_live(d, r.id);
        let db = d.db();
        let r = get(&db, r.id).ok_or_else(|| internal("it vanished"))?;
        let mut v = json_of(d, &db, &r, 0);
        v["said"] = json!(format!(
            "{} is live: {}.",
            r.name,
            card::trigger_words(&r.card).to_lowercase()
        ));
        return Ok(v);
    }
    set_state(
        &d.db(),
        r.id,
        "checking",
        Some("starts when its check passes"),
    );
    run::launch(
        d.clone(),
        r.id,
        "check",
        json!({"kind": "check", "then": "start"}),
        None,
    )
    .map_err(|e| {
        set_state(&d.db(), r.id, "draft", None);
        bad(e)
    })?;
    let db = d.db();
    let r = get(&db, r.id).ok_or_else(|| internal("it vanished"))?;
    let mut v = json_of(d, &db, &r, 0);
    v["said"] = json!(format!(
        "Checking {} on your real data first; it goes live if everything works.",
        r.name
    ));
    Ok(v)
}

/// Its end time came (A26: "for the rest of the day"): it stops, says what it did, and stays in the list as ended
/// (its log and card kept; a new end and Start bring it back).
pub fn end(d: &Daemon, r: &Routine) {
    let db = d.db();
    let words = card::until_words(&r.card, &d.clock, now()).unwrap_or_else(|| "its time".into());
    let was_live = r.state == "live";
    set_state(
        &db,
        r.id,
        "ended",
        Some(&format!(
            "ended at its time ({})",
            r.card["until"].as_str().unwrap_or("")
        )),
    );
    event(
        &db,
        r.id,
        None,
        "ended",
        "routine",
        &format!("Ended at its time ({words})"),
        &json!({}),
        None,
        false,
    );
    if was_live {
        let today = counts_today(&db, d, r.id);
        let ev = &today["events"];
        let n = |k: &str| ev[k].as_i64().unwrap_or(0);
        let did = n("acted") + n("drafted") + n("handed") + n("asked") + n("note");
        crate::assistant::tasks::news(
            &db,
            None,
            "info",
            "routine",
            &r.name,
            &format!(
                "{} ended at its time, as agreed{}.",
                r.name,
                if did > 0 {
                    format!(
                        ": it did {} things today",
                        crate::assistant::tasks::number_word(did as usize)
                    )
                } else {
                    String::new()
                }
            ),
            None,
            &format!("routine-ended:{}:{}", r.id, r.version),
        );
    }
    refresh_flight(&db);
}

/// Live from now: its source is read from this moment, its schedule from its next time.
pub fn go_live(d: &Daemon, id: i64) {
    go_live_in(&d.db(), id);
}

pub fn go_live_in(db: &Connection, id: i64) {
    let t = now();
    if let Some(r) = get(db, id) {
        let fresh = r.started_version.is_none();
        set(
            db,
            id,
            "state = 'live', note = NULL, hold_until = NULL, failures = 0, started_version = version, \
             cursor_at = COALESCE(cursor_at, ?2), fired_at = CASE WHEN ?3 THEN ?2 ELSE COALESCE(fired_at, ?2) END",
            &[&t, &fresh],
        );
        event(
            db,
            id,
            None,
            "started",
            "routine",
            &format!("Started version {}", r.version),
            &json!({}),
            None,
            false,
        );
    }
}

fn state_change(d: &Arc<Daemon>, p: &Map<String, Value>, action: &str) -> OpResult {
    let db = d.db();
    let r = find(&db, p)?;
    let t = now();
    let said = match action {
        "pause" => {
            if r.state != "live" {
                return Ok(
                    json!({"routine": r.id, "state": r.state, "said": format!("{} isn't running.", r.name)}),
                );
            }
            let why = p
                .get("why")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            set_state(
                &db,
                r.id,
                "paused",
                Some(if why.is_empty() {
                    "paused by you"
                } else {
                    &why
                }),
            );
            event(
                &db,
                r.id,
                None,
                "paused",
                "routine",
                "Paused by you",
                &json!({"why": why}),
                None,
                false,
            );
            format!("{} is paused.", r.name)
        }
        "resume" => {
            if r.state != "paused" {
                return Ok(
                    json!({"routine": r.id, "state": r.state, "said": format!("{} isn't paused.", r.name)}),
                );
            }
            if r.started_version != Some(r.version) {
                return Err(bad(format!(
                    "{} changed since you started it: start it again",
                    r.name
                )));
            }
            if card::until_ts(&r.card, &d.clock).is_some_and(|u| u <= now()) {
                return Err(bad(format!(
                    "{}'s end time has passed: give it a new end, then start it",
                    r.name
                )));
            }
            go_live_in(&db, r.id);
            event(
                &db,
                r.id,
                None,
                "resumed",
                "routine",
                "Resumed by you",
                &json!({}),
                None,
                false,
            );
            format!("{} is running again.", r.name)
        }
        "remove" => {
            if r.state == "removed" {
                return Ok(
                    json!({"routine": r.id, "state": "removed", "said": format!("{} is already removed.", r.name)}),
                );
            }
            set(
                &db,
                r.id,
                "state = 'removed', removed_at = ?2, note = ?3",
                &[&t, &r.state],
            );
            format!("{} is removed. Undo brings it back for 30 days.", r.name)
        }
        _ => {
            if r.state != "removed" {
                return Ok(
                    json!({"routine": r.id, "state": r.state, "said": format!("{} isn't removed.", r.name)}),
                );
            }
            // Back as it was, but paused: it was stopped, so it waits for a resume.
            let back = match r.note.as_deref() {
                Some("live") => "paused",
                Some(s @ ("draft" | "paused")) => s,
                _ => "draft",
            };
            set(
                &db,
                r.id,
                "state = ?2, removed_at = NULL, note = NULL",
                &[&back],
            );
            format!("{} is back ({back}).", r.name)
        }
    };
    refresh_flight(&db);
    let r = get(&db, r.id).ok_or_else(|| internal("it vanished"))?;
    let mut v = json_of(d, &db, &r, 0);
    v["said"] = json!(said);
    Ok(v)
}

/// The person's answer to a question (D62: theirs; she passes on their words). With `rule`, the answer becomes a rule
/// on the card (a new version that does no more alone than before, so it needs no new Start).
fn answer(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let q = p
        .get("question")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("which question? (its number, from routine get's waiting)"))?;
    let words = p
        .get("answer")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("the answer, in the person's words"))?;
    let db = d.db();
    let (routine, kind, state): (i64, String, Option<String>) = db
        .query_row(
            "SELECT routine, kind, state FROM routine_events WHERE id = ?1",
            [q],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| (Code::NotFound, format!("there's no question {q}")))?;
    if kind != "asked" {
        return Err(bad("that isn't a question (a draft is sent with send)"));
    }
    if state.as_deref() != Some("open") {
        return Ok(json!({"question": q, "said": "That was answered already."}));
    }
    let rule = p
        .get("rule")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    db.execute(
        "UPDATE routine_events SET state = 'answered', answer = ?2, answer_used = 0,
                detail = json_set(detail, '$.remember', json(?3)) WHERE id = ?1",
        params![q, red(words), if rule.is_some() { "true" } else { "false" }],
    )
    .map_err(internal)?;
    let r = get(&db, routine).ok_or_else(|| internal("its routine is gone"))?;
    if let Some(rule) = rule {
        let mut c = r.card.clone();
        if let Some(a) = c["rules"].as_array_mut() {
            a.push(json!(red(rule)));
        }
        let v = r.version + 1;
        let text = c.to_string();
        let _ = db.execute(
            "UPDATE routines SET card = ?2, version = ?3, updated_at = ?4,
                    started_version = CASE WHEN started_version = ?5 THEN ?3 ELSE started_version END,
                    checked_version = CASE WHEN checked_version = ?5 THEN ?3 ELSE checked_version END WHERE id = ?1",
            params![r.id, text, v, now(), r.version],
        );
        let _ = db.execute(
            "INSERT OR REPLACE INTO routine_versions(routine, version, card, why, at) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![r.id, v, text, "a rule from your answer", now()],
        );
    }
    refresh_flight(&db);
    drop(db);
    run::kick();
    Ok(json!({"question": q, "routine": r.id,
              "said": if rule.is_some() { format!("Told {}, and it will do the same next time.", r.name) }
                      else { format!("Told {}.", r.name) }}))
}

/// A routine's draft goes out (the person's yes: this capability waits for it).
fn send(d: &Arc<Daemon>, p: &Map<String, Value>) -> OpResult {
    let e = p
        .get("draft")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("which draft? (its number, from routine get's waiting)"))?;
    let (routine, detail, state): (i64, String, Option<String>) = d
        .db()
        .query_row(
            "SELECT routine, detail, state FROM routine_events WHERE id = ?1 AND kind = 'drafted'",
            [e],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| (Code::NotFound, format!("there's no draft {e}")))?;
    if state.as_deref() != Some("open") {
        return Ok(json!({"draft": e, "said": "That draft was dealt with already."}));
    }
    let action = serde_json::from_str::<Value>(&detail).unwrap_or_default()["action"]
        .as_i64()
        .ok_or_else(|| internal("the draft has no action"))?;
    let drop = p.get("drop").and_then(Value::as_bool) == Some(true);
    let r = if drop {
        crate::connectors::discard(d, action)
    } else {
        crate::connectors::confirm(d, action)
    }?;
    let _ = d.db().execute(
        "UPDATE routine_events SET state = ?2 WHERE id = ?1",
        params![e, if drop { "dropped" } else { "sent" }],
    );
    if !drop {
        offer_alone(
            d,
            routine,
            &serde_json::from_str::<Value>(&detail).unwrap_or_default(),
        );
    }
    refresh_flight(&d.db());
    Ok(json!({"draft": e, "result": r, "said": if drop { "Dropped it." } else { "Sent." }}))
}

/// For her pill (A26.7): routines with questions or drafts waiting, and checks running. A live routine working quietly
/// isn't in flight: it shows nothing (the design's "quiet by default"). Kept here, refreshed by [`refresh_flight`].
static FLIGHT: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());

pub fn in_flight() -> Vec<Value> {
    FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// How many routines are live and how many items wait for the person, as of the last [`refresh_flight`].
static BAR: std::sync::Mutex<(usize, usize)> = std::sync::Mutex::new((0, 0));

/// For the bar (A30), cheap enough for its updates several times a second: how many routines are live, which are
/// running now, how many items wait for the person.
pub fn bar_state() -> Value {
    let (live, waiting) = *BAR.lock().unwrap_or_else(|e| e.into_inner());
    json!({"live": live, "running": run::running_names(), "waiting": waiting})
}

/// A question nobody answered goes stale: it lapses once the person has written in the Slack conversation it is about
/// (they dealt with it themselves), or after `routines.question_hours` (0: never). A lapsed question stays in the log.
/// Returns how many lapsed. Drafts are not touched: they wait to be sent or dropped.
pub fn lapse_questions(db: &Connection, hours: u32, t: i64) -> usize {
    let open: Vec<(i64, i64, String)> = db
        .prepare("SELECT id, at, json_extract(detail, '$.about') FROM routine_events WHERE kind = 'asked' AND state = 'open'")
        .and_then(|mut s| {
            s.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default()))
            })?
            .collect()
        })
        .unwrap_or_default();
    let mut n = 0;
    for (id, at, about) in open {
        let why = if hours > 0 && at <= t - i64::from(hours) * 3600 {
            Some("time")
        } else if replied_since(db, &about) {
            Some("replied")
        } else {
            None
        };
        if let Some(why) = why {
            n += db
                .execute(
                    "UPDATE routine_events SET state = 'lapsed', detail = json_set(detail, '$.lapsed', ?2)
                     WHERE id = ?1 AND state = 'open'",
                    params![id, why],
                )
                .unwrap_or(0);
        }
    }
    n
}

/// Has the person written in the conversation `about` (`slack:<channel>:<ts>`) after that message?
fn replied_since(db: &Connection, about: &str) -> bool {
    let mut parts = about.splitn(3, ':');
    let (Some("slack"), Some(channel), Some(ts)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    // Slack's ts are fixed-width strings ("1796276138.439099"), so they order as text.
    db.query_row(
        "SELECT 1 FROM slack_messages WHERE channel_id = ?1 AND mine = 1 AND ts > ?2 LIMIT 1",
        params![channel, ts],
        |_| Ok(()),
    )
    .is_ok()
}

/// Reads what waits again, and tells the face when it changed.
pub fn refresh_flight(db: &Connection) {
    let mut out = Vec::new();
    let (mut live, mut waits) = (0usize, 0usize);
    for r in all(db, false) {
        let w = waiting(db, r.id).len();
        waits += w;
        if r.state == "live" {
            live += 1;
        }
        if w > 0 {
            out.push(json!({"kind": "routine", "title": if w == 1 { format!("{} asks", r.name) } else { format!("{} has {w} waiting", r.name) },
                            "state": "needs you"}));
        } else if r.state == "checking" {
            out.push(json!({"kind": "routine", "title": format!("Checking {}", r.name), "state": "running"}));
        }
    }
    *BAR.lock().unwrap_or_else(|e| e.into_inner()) = (live, waits);
    let changed = {
        let mut f = FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        let c = *f != out;
        *f = out;
        c
    };
    if changed {
        // Its own thread: the attention it sends reads the database, which the caller may be holding.
        std::thread::spawn(crate::assistant::engine::attention_changed);
    }
}

/// Drafts of one kind sent as they were this many times in a row: she offers to let the routine send them alone.
const SENT_AS_IS: usize = 5;

/// After the person sent several drafts of one tool in a row as they were (the canvas's 2C), she offers once to move
/// that tool to "on its own". Only an offer: saying yes is a new card, which needs their Start again (D62 (2)).
fn offer_alone(d: &Daemon, routine: i64, detail: &Value) {
    let Some(tool) = detail["tool"].as_str() else {
        return;
    };
    let db = d.db();
    let Some(r) = get(&db, routine) else {
        return;
    };
    if card::tools_on(&r.card, "on_its_own")
        .iter()
        .any(|t| t == tool)
    {
        return;
    }
    let states: Vec<String> = db
        .prepare(
            "SELECT state FROM routine_events WHERE routine = ?1 AND kind = 'drafted' AND state IN ('sent', 'dropped')
               AND json_extract(detail, '$.tool') = ?2 ORDER BY id DESC LIMIT ?3",
        )
        .and_then(|mut st| st.query_map(params![routine, tool, SENT_AS_IS as i64], |x| x.get(0))?.collect())
        .unwrap_or_default();
    let offered: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM routine_events WHERE routine = ?1 AND kind = 'offer' AND json_extract(detail, '$.tool') = ?2",
            params![routine, tool],
            |x| x.get(0),
        )
        .unwrap_or(0);
    if states.len() < SENT_AS_IS || states.iter().any(|s| s != "sent") || offered > 0 {
        return;
    }
    let what = tool.replace('_', " ");
    event(
        &db,
        routine,
        None,
        "offer",
        "needs_you",
        &format!("Offered to {what} on its own"),
        &json!({"tool": tool}),
        None,
        false,
    );
    crate::assistant::tasks::news(
        &db,
        None,
        "info",
        "routine",
        &r.name,
        &format!(
            "You sent the last {} {what} drafts of {} as they were. It could do those on its own from now on (a new card, \
             which needs your Start again).",
            crate::assistant::tasks::number_word(SENT_AS_IS),
            r.name
        ),
        Some("Let it, or keep asking?"),
        &format!("routine-offer:{routine}:{tool}"),
    );
}

/// Removed routines past their 30 days are deleted with their log; old log lines go after `log_days`.
pub fn tidy(d: &Daemon) {
    let cfg = run::config(d);
    let db = d.db();
    let t = now();
    let _ = db.execute(
        "DELETE FROM routines WHERE state = 'removed' AND removed_at < ?1",
        [t - KEEP_REMOVED_SECS],
    );
    let _ = db.execute(
        "DELETE FROM routine_events WHERE at < ?1 AND (state IS NULL OR state != 'open')",
        [t - i64::from(cfg.routines.log_days) * 86_400],
    );
    let _ = db.execute(
        "DELETE FROM routine_runs WHERE started_at < ?1",
        [t - i64::from(cfg.routines.log_days) * 86_400],
    );
}
