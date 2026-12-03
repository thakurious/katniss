//! Running routines (PLAN A26.4): a thread looks every few seconds at the live ones, fires a schedule at its times and a
//! source when its store has rows the routine hasn't seen, and runs each as one model process whose only tools are the
//! routine scope ([`super::scope`]). Deterministic: the host never reads an item's words (D62 (4)).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use katniss_core::config::Config;
use katniss_llm::assistant::{self as model, Line, TurnEnd};
use katniss_llm::routine as rm;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::{card, event, get, set_state, Routine};
use crate::assistant::brain::{self, Brain};
use crate::state::{now, Daemon};

/// How often the runner looks.
const EVERY: Duration = Duration::from_secs(10);
/// Items given to one run at most; the rest go to the next.
const MAX_ITEMS: usize = 30;
/// A failed run's items are tried this many times.
const TRIES: i64 = 3;

pub fn config(d: &Daemon) -> Config {
    katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.live_config())
}

fn running() -> &'static Mutex<HashSet<i64>> {
    static R: OnceLock<Mutex<HashSet<i64>>> = OnceLock::new();
    R.get_or_init(Mutex::default)
}

fn kicked() -> &'static Mutex<bool> {
    static K: OnceLock<Mutex<bool>> = OnceLock::new();
    K.get_or_init(Mutex::default)
}

/// Look again now (an answer came, a routine started).
pub fn kick() {
    *kicked().lock().unwrap_or_else(|e| e.into_inner()) = true;
}

/// The names of the routines running now, for the bar (A30: "it doesn't show anything when a routine is working").
fn names() -> &'static Mutex<std::collections::HashMap<i64, String>> {
    static N: OnceLock<Mutex<std::collections::HashMap<i64, String>>> = OnceLock::new();
    N.get_or_init(Mutex::default)
}

pub fn running_names() -> Vec<String> {
    let mut v: Vec<String> = names()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect();
    v.sort();
    v
}

pub fn is_running(id: i64) -> bool {
    running()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&id)
}

pub fn spawn(d: Arc<Daemon>) {
    std::thread::spawn(move || {
        let mut last_tidy = Instant::now() - Duration::from_secs(3600);
        loop {
            let end = Instant::now() + EVERY;
            while Instant::now() < end {
                std::thread::sleep(Duration::from_millis(250));
                let mut k = kicked().lock().unwrap_or_else(|e| e.into_inner());
                if *k {
                    *k = false;
                    break;
                }
            }
            tick(&d);
            if last_tidy.elapsed() > Duration::from_secs(3600) {
                super::tidy(&d);
                last_tidy = Instant::now();
            }
        }
    });
}

fn ready(d: &Daemon) -> bool {
    let sys = d.sys();
    !sys.sleeping && sys.online != Some(false)
}

/// One look at every live routine.
pub fn tick(d: &Arc<Daemon>) {
    let cfg = config(d);
    super::lapse_questions(&d.db(), cfg.routines.question_hours, now());
    {
        let t = now();
        // An end time that came ends it first, live or paused (it never runs past it).
        // Read first: a guard made in the loop's head would live through the loop, and `end` locks the database.
        let list = super::all(&d.db(), false);
        for r in list
            .into_iter()
            .filter(|r| matches!(r.state.as_str(), "live" | "paused"))
        {
            if card::until_ts(&r.card, &d.clock).is_some_and(|u| u <= t) && !is_running(r.id) {
                super::end(d, &r);
            }
        }
    }
    if cfg.routines.paused || !ready(d) {
        super::refresh_flight(&d.db());
        return;
    }
    let t = now();
    super::refresh_flight(&d.db());
    let list = super::all(&d.db(), false);
    for r in list.into_iter().filter(|r| r.state == "live") {
        if r.hold_until.is_some_and(|h| h > t) {
            continue;
        }
        if r.hold_until.is_some() {
            // Its hold is over (a new day): it runs again.
            let db = d.db();
            let _ = db.execute(
                "UPDATE routines SET hold_until = NULL, note = NULL WHERE id = ?1",
                [r.id],
            );
        }
        digest(d, &r, t);
        if is_running(r.id) || !card::in_hours(&r.card, t, &d.clock) {
            continue;
        }
        if running().lock().unwrap_or_else(|e| e.into_inner()).len()
            >= cfg.routines.max_running.max(1) as usize
        {
            return;
        }
        if over_limit(d, &cfg, &r) {
            continue;
        }
        if let Some((trigger, items)) = due(d, &r, t) {
            if let Err(e) = launch(d.clone(), r.id, "live", trigger, Some(items)) {
                eprintln!("katnissd: routine {}: {e}", r.id);
            }
        }
    }
}

/// At its limit (its own or all routines' together): it holds until tomorrow and says so once.
fn over_limit(d: &Daemon, cfg: &Config, r: &Routine) -> bool {
    let db = d.db();
    let (from, to) = d.clock.bounds(d.clock.day_of(now()));
    let mine: i64 = db
        .query_row(
            "SELECT COALESCE(SUM(requests), 0) FROM routine_runs WHERE routine = ?1 AND started_at >= ?2",
            params![r.id, from],
            |x| x.get(0),
        )
        .unwrap_or(0);
    let all = super::requests_today(&db, d);
    let own = r.card["daily_requests"].as_i64().unwrap_or(50);
    let why = if mine >= own {
        format!("it used its {own} requests for today")
    } else if all >= i64::from(cfg.routines.daily_requests) {
        format!(
            "routines used their {} requests for today",
            cfg.routines.daily_requests
        )
    } else {
        return false;
    };
    let _ = db.execute(
        "UPDATE routines SET hold_until = ?2, note = ?3 WHERE id = ?1",
        params![r.id, to, why],
    );
    event(
        &db,
        r.id,
        None,
        "stopped",
        "needs_you",
        &format!("Holding till tomorrow: {why}"),
        &json!({}),
        None,
        false,
    );
    crate::assistant::tasks::news(
        &db,
        None,
        "failed",
        "routine",
        &r.name,
        &format!("{} is holding till tomorrow: {why}.", r.name),
        None,
        &format!("routine-limit:{}:{to}", r.id),
    );
    true
}

/// What starts a run now, if anything: answers waiting, its time, or new items in its source.
fn due(d: &Daemon, r: &Routine, t: i64) -> Option<(Value, Vec<Value>)> {
    let db = d.db();
    let answered: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM routine_events WHERE routine = ?1 AND kind = 'asked' AND state = 'answered' AND answer_used = 0",
            [r.id],
            |x| x.get(0),
        )
        .unwrap_or(0);
    let trig = &r.card["trigger"];
    if trig["kind"] == "schedule" {
        let from = r.fired_at.unwrap_or(r.updated_at);
        if let Some(mut next) = card::next_fire(&r.card, from, &d.clock) {
            if next <= t {
                // Several times missed (a week away): the latest is the one that runs.
                while let Some(after) = card::next_fire(&r.card, next, &d.clock).filter(|a| *a <= t)
                {
                    next = after;
                }
                // A time missed while the laptop slept fires once, now (§1.3).
                let _ = db.execute(
                    "UPDATE routines SET fired_at = ?2 WHERE id = ?1",
                    params![r.id, t],
                );
                let late = t - next > 300;
                return Some((
                    json!({"kind": "schedule", "at": card::now_words(next, &d.clock), "late": late}),
                    Vec::new(),
                ));
            }
        }
    } else {
        freshen(trig);
        let items = new_items(&db, r, false);
        if !items.is_empty() {
            return Some((json!({"kind": "source", "items": items.len()}), items));
        }
    }
    (answered > 0).then(|| (json!({"kind": "answer"}), Vec::new()))
}

/// A routine on Slack asks for Slack to be read every `check_minutes` (A26.4).
fn freshen(trig: &Value) {
    static LAST: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let Some(src) = trig["source"].as_str() else {
        return;
    };
    let every = Duration::from_secs(trig["check_minutes"].as_u64().unwrap_or(2).clamp(1, 60) * 60);
    let mut m = LAST
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let key = src.to_string();
    if m.get(&key).is_none_or(|l| l.elapsed() >= every) {
        m.insert(key, Instant::now());
        crate::connectors::sync_now(match src {
            "mail" => "gmail",
            s => s,
        });
    }
}

fn seen_state(db: &Connection, routine: i64, key: &str) -> Option<(String, i64)> {
    db.query_row(
        "SELECT state, tries FROM routine_seen WHERE routine = ?1 AND key = ?2",
        params![routine, key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

/// Rows of the routine's source it hasn't finished with (redacted), oldest first; a rehearsal takes the last day's.
pub fn new_items(db: &Connection, r: &Routine, rehearsal: bool) -> Vec<Value> {
    let trig = &r.card["trigger"];
    let since = if rehearsal {
        now() - 86_400
    } else {
        r.cursor_at.unwrap_or_else(now) - 60
    };
    let convs: Vec<String> = trig["conversations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_string))
        .collect();
    let red = |s: Option<String>| s.map(|s| katniss_core::redact::redact(&s).text);
    let rows: Vec<Value> = match trig["source"].as_str() {
        Some("slack") => db
            .prepare(
                "SELECT channel_id, ts, thread_ts, channel_name, user_name, text, permalink, mentions_me, ts_s
                 FROM slack_messages WHERE created_at >= ?1 AND mine = 0 ORDER BY ts_s, ts LIMIT 400",
            )
            .and_then(|mut s| {
                s.query_map([since], |x| {
                    let ch: String = x.get(0)?;
                    let ts: String = x.get(1)?;
                    Ok(json!({"key": format!("slack:{ch}:{ts}"), "conversation": ch, "ts": ts,
                              "thread_ts": x.get::<_, Option<String>>(2)?, "channel": x.get::<_, Option<String>>(3)?,
                              "from": x.get::<_, Option<String>>(4)?, "text": red(x.get(5)?),
                              "link": x.get::<_, Option<String>>(6)?, "mentions_you": x.get::<_, bool>(7)?,
                              "at": x.get::<_, i64>(8)?}))
                })?
                .collect()
            })
            .unwrap_or_default(),
        Some("mail") => db
            .prepare(
                "SELECT id, thread_id, ts, from_name, from_addr, subject, snippet, url FROM gmail_messages
                 WHERE created_at >= ?1 AND sent = 0 ORDER BY ts LIMIT 400",
            )
            .and_then(|mut s| {
                s.query_map([since], |x| {
                    let id: String = x.get(0)?;
                    Ok(json!({"key": format!("mail:{id}"), "mail": id, "thread": x.get::<_, String>(1)?,
                              "at": x.get::<_, i64>(2)?, "from": x.get::<_, Option<String>>(3)?,
                              "from_address": x.get::<_, Option<String>>(4)?, "subject": red(x.get(5)?),
                              "snippet": red(x.get(6)?), "link": x.get::<_, Option<String>>(7)?}))
                })?
                .collect()
            })
            .unwrap_or_default(),
        Some("jira") => db
            .prepare(
                "SELECT key, summary, status, assignee_me, due, url, updated_ts FROM jira_issues
                 WHERE updated_ts >= ?1 ORDER BY updated_ts LIMIT 400",
            )
            .and_then(|mut s| {
                s.query_map([since], |x| {
                    let k: String = x.get(0)?;
                    let up: i64 = x.get::<_, Option<i64>>(6)?.unwrap_or(0);
                    Ok(json!({"key": format!("jira:{k}:{up}"), "issue": k, "summary": red(x.get(1)?),
                              "status": x.get::<_, Option<String>>(2)?, "yours": x.get::<_, bool>(3)?,
                              "due": x.get::<_, Option<String>>(4)?, "link": x.get::<_, Option<String>>(5)?,
                              "updated": up}))
                })?
                .collect()
            })
            .unwrap_or_default(),
        Some("work") => {
            let kinds: Vec<String> = trig["kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k.as_str().map(str::to_string))
                .collect();
            db.prepare(
                "SELECT e.id, e.ts, e.kind, e.source, p.name, e.payload FROM events e LEFT JOIN projects p ON p.id = e.project_id
                 WHERE e.ts >= ?1 ORDER BY e.ts, e.id LIMIT 400",
            )
            .and_then(|mut s| {
                s.query_map([since], |x| {
                    let payload: String = x.get(5)?;
                    let mut p: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
                    // What a work event carries is redacted like everything else that leaves the store.
                    if let Some(o) = p.as_object_mut() {
                        for v in o.values_mut() {
                            if let Some(s) = v.as_str() {
                                *v = json!(katniss_core::redact::redact(s).text);
                            }
                        }
                    }
                    Ok(json!({"key": format!("work:{}", x.get::<_, i64>(0)?), "at": x.get::<_, i64>(1)?,
                              "kind": x.get::<_, String>(2)?, "from": x.get::<_, String>(3)?,
                              "project": x.get::<_, Option<String>>(4)?, "what": p}))
                })?
                .collect::<Result<Vec<Value>, _>>()
            })
            .map(|v| {
                v.into_iter()
                    .filter(|x| kinds.is_empty() || kinds.iter().any(|k| x["kind"] == json!(k)))
                    .collect()
            })
            .unwrap_or_default()
        }
        _ => Vec::new(),
    };
    rows.into_iter()
        .filter(|v| {
            // A conversation is named by its id or its name ("#tech", "tech"): the card is hers to write.
            convs.is_empty()
                || v["conversation"].as_str().is_none_or(|c| {
                    convs.iter().any(|x| {
                        let x = x.trim().trim_start_matches('#');
                        x == c
                            || v["channel"]
                                .as_str()
                                .is_some_and(|n| n.eq_ignore_ascii_case(x))
                    })
                })
        })
        .filter(|v| {
            rehearsal
                || match seen_state(db, r.id, v["key"].as_str().unwrap_or("")) {
                    None => true,
                    Some((s, tries)) => s == "given" && tries < TRIES && !is_running(r.id),
                }
        })
        .take(MAX_ITEMS)
        .collect()
}

struct Guard(i64);
impl Drop for Guard {
    fn drop(&mut self) {
        running()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
        names()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
        crate::assistant::engine::attention_changed();
    }
}

/// Starts one run in its own thread. `items`: given by the runner; `None` reads them now (a rehearsal: the last day).
pub fn launch(
    d: Arc<Daemon>,
    id: i64,
    mode: &str,
    trigger: Value,
    items: Option<Vec<Value>>,
) -> Result<i64, String> {
    {
        let mut r = running().lock().unwrap_or_else(|e| e.into_inner());
        if !r.insert(id) {
            return Err("it is already running; it will look again when this run ends".into());
        }
    }
    let guard = Guard(id);
    let r = get(&d.db(), id).ok_or("there's no such routine")?;
    names()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, r.name.clone());
    let items = match items {
        Some(i) => i,
        None if mode == "rehearsal" || mode == "check" => {
            if r.card["trigger"]["kind"] == "source" {
                let mut i = new_items(&d.db(), &r, true);
                if mode == "check" {
                    i.truncate(3);
                }
                i
            } else {
                Vec::new()
            }
        }
        None => {
            if r.card["trigger"]["kind"] == "source" {
                new_items(&d.db(), &r, false)
            } else {
                Vec::new()
            }
        }
    };
    let keys: Vec<String> = items
        .iter()
        .filter_map(|i| i["key"].as_str().map(str::to_string))
        .collect();
    let run = {
        let db = d.db();
        db.execute(
            "INSERT INTO routine_runs(routine, version, mode, trigger, items, started_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, r.version, mode, trigger.to_string(), json!(keys).to_string(), now()],
        )
        .map_err(|e| e.to_string())?;
        let run = db.last_insert_rowid();
        if mode == "live" {
            for k in &keys {
                let _ = db.execute(
                    "INSERT INTO routine_seen(routine, key, state, tries, at) VALUES(?1, ?2, 'given', 1, ?3)
                     ON CONFLICT(routine, key) DO UPDATE SET tries = tries + 1, at = ?3",
                    params![id, k, now()],
                );
            }
        }
        run
    };
    crate::assistant::engine::attention_changed();
    let mode = mode.to_string();
    std::thread::spawn(move || {
        let _g = guard;
        let out = execute(&d, &r, run, &mode, &trigger, &items);
        finish(&d, &r, run, &mode, &trigger, &keys, out);
        super::refresh_flight(&d.db());
    });
    Ok(run)
}

/// What a run's process gave back: its end, or why it failed.
type Out = Result<TurnEnd, String>;

fn execute(
    d: &Arc<Daemon>,
    r: &Routine,
    run: i64,
    mode: &str,
    trigger: &Value,
    items: &[Value],
) -> Out {
    let cfg = config(d);
    let dir = d
        .paths
        .runtime_dir
        .join("routines")
        .join(format!("{}-{run}", r.id));
    katniss_core::paths::ensure_private_dir(&dir).map_err(|e| e.to_string())?;
    let system_file = dir.join("system.md");
    let mcp_file = dir.join("mcp.json");
    brain::write_private(&system_file, &rm::system(mode))?;
    brain::write_private(
        &mcp_file,
        &rm::mcp_config(&brain::katniss_bin(), r.id, run, mode != "live").to_string(),
    )?;
    let args = rm::args(&rm::Brain {
        model: &cfg.routines.model,
        effort: &cfg.routines.effort,
        system_file: &system_file,
        mcp_config: &mcp_file,
    });
    let answers = take_answers(&d.db(), r.id, mode == "live");
    let trigger_words = match trigger["kind"].as_str() {
        Some("schedule") => format!(
            "Its time came: {}{}.",
            trigger["at"].as_str().unwrap_or("now"),
            if trigger["late"] == json!(true) {
                " (the laptop was asleep then; this is the run it missed)"
            } else {
                ""
            }
        ),
        Some("source") => format!("{} new item(s) in its source.", items.len()),
        Some("answer") => "The person answered a question it asked; act on the answer.".into(),
        Some("check") => "A check before the person relies on it.".into(),
        Some("rehearsal") => {
            if items.is_empty() {
                "A rehearsal: do what it does at its time, as if that were now.".into()
            } else {
                format!("A rehearsal on the last day's {} item(s).", items.len())
            }
        }
        // Run now: a schedule does its job as if its time were now; a source looks only at what is new (live: with
        // nothing new it went back over the day by itself).
        _ if r.card["trigger"]["kind"] == "schedule" => {
            "The person asked for a run now: do what it does at its time, as if that were now.".into()
        }
        _ if items.is_empty() => "The person asked for a run now, and nothing new has arrived since its last run: say so \
            in one sentence and stop; don't go back over older items."
            .into(),
        _ => format!("The person asked for a run now: {} new item(s) in its source.", items.len()),
    };
    let message = rm::message(
        &card::now_words(now(), &d.clock),
        &r.card,
        &answers,
        &trigger_words,
        items,
    );
    let account = if cfg.assistant.claude_config_dir.trim().is_empty() {
        cfg.llm.claude_config_dir.clone()
    } else {
        cfg.assistant.claude_config_dir.clone()
    };
    let bin = std::env::var("KATNISS_CLAUDE_BIN").unwrap_or_else(|_| "claude".into());
    crate::trace::ev(
        "routine",
        "run",
        json!({"routine": r.id, "run": run, "mode": mode, "items": items.len()}),
    );
    let mut b = Brain::spawn(
        &bin,
        &d.paths.expand(&account),
        &d.paths.llm_runs_dir(),
        &args,
    )?;
    b.send(&message)?;
    let end = Instant::now() + Duration::from_secs(cfg.routines.run_secs.max(30));
    loop {
        if Instant::now() > end {
            b.kill();
            return Err("it took too long and was stopped".into());
        }
        match b.next(Duration::from_millis(500)) {
            Ok(Some(line)) => {
                if let Some(Line::Result(t)) = model::parse_line(&line, now()) {
                    record_usage(d, &cfg.routines.model, &t);
                    b.stop();
                    return Ok(t);
                }
            }
            Ok(None) => {}
            Err(e) => return Err(e),
        }
    }
}

fn record_usage(d: &Daemon, model_name: &str, end: &TurnEnd) {
    let _ = d.db().execute(
        "INSERT INTO llm_usage(ts, purpose, model, input, output, provider, duration_ms, utilization, ok)
         VALUES(?1, 'routine', ?2, ?3, ?4, 'claude', ?5, NULL, ?6)",
        params![now(), model_name, end.input_tokens, end.output_tokens, end.duration_ms, end.ok],
    );
}

/// The person's answers its next live run acts on (marked used once given); a check or rehearsal only sees them.
fn take_answers(db: &Connection, routine: i64, mark: bool) -> Vec<Value> {
    let rows: Vec<(i64, String, Option<String>)> = db
        .prepare(
            "SELECT id, detail, answer FROM routine_events
             WHERE routine = ?1 AND kind = 'asked' AND state = 'answered' AND answer_used = 0 ORDER BY id",
        )
        .and_then(|mut s| s.query_map([routine], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    rows.into_iter()
        .map(|(id, detail, answer)| {
            if mark {
                let _ = db.execute("UPDATE routine_events SET answer_used = 1 WHERE id = ?1", [id]);
            }
            let d: Value = serde_json::from_str(&detail).unwrap_or_default();
            json!({"question": d["question"], "about": d["about"], "answer": answer, "remember": d["remember"]})
        })
        .collect()
}

fn finish(
    d: &Arc<Daemon>,
    r: &Routine,
    run: i64,
    mode: &str,
    trigger: &Value,
    keys: &[String],
    out: Out,
) {
    let db = d.db();
    let t = now();
    let (ok, summary, error, requests) = match &out {
        Ok(e) if e.ok => (true, e.text.trim().to_string(), None, e.num_turns.max(1)),
        Ok(e) => (
            false,
            String::new(),
            Some(e.text.clone()),
            e.num_turns.max(1),
        ),
        Err(e) => (false, String::new(), Some(e.clone()), 0),
    };
    let summary = katniss_core::redact::redact(&summary).text;
    let _ = db.execute(
        "UPDATE routine_runs SET state = ?2, summary = ?3, error = ?4, requests = ?5, ended_at = ?6 WHERE id = ?1",
        params![run, if ok { "done" } else { "failed" }, summary, error, requests, t],
    );
    match mode {
        "live" => {
            if ok {
                for k in keys {
                    let _ = db.execute(
                        "UPDATE routine_seen SET state = 'done' WHERE routine = ?1 AND key = ?2",
                        params![r.id, k],
                    );
                }
                let _ = db.execute(
                    "UPDATE routines SET failures = 0, cursor_at = MAX(COALESCE(cursor_at, 0), ?2 - 600) WHERE id = ?1",
                    params![r.id, t],
                );
                // What the run tells the person (a `tell` line, or a schedule's run that noted nothing) reaches her as its
                // whole answer, once: the lines' titles alone lose what was to be said.
                let count =
                    |sql: &str| -> i64 { db.query_row(sql, [run], |x| x.get(0)).unwrap_or(0) };
                let noted = count("SELECT COUNT(*) FROM routine_events WHERE run = ?1");
                let tells =
                    count("SELECT COUNT(*) FROM routine_events WHERE run = ?1 AND level = 'tell'");
                let schedule = trigger["kind"] == "schedule";
                if noted == 0 && !summary.is_empty() {
                    let level = if schedule { "worth_knowing" } else { "routine" };
                    event(
                        &db,
                        r.id,
                        Some(run),
                        "note",
                        level,
                        &first_line(&summary),
                        &json!({"why": summary}),
                        None,
                        false,
                    );
                }
                if !summary.is_empty() && (tells > 0 || (schedule && noted == 0)) {
                    crate::assistant::tasks::news(
                        &db,
                        None,
                        "info",
                        "routine",
                        &r.name,
                        &format!("{}: {}", r.name, summary),
                        None,
                        &format!("routine-run:{run}"),
                    );
                }
            } else {
                for k in keys {
                    let _ = db.execute(
                        "UPDATE routine_seen SET state = 'done' WHERE routine = ?1 AND key = ?2 AND tries >= ?3",
                        params![r.id, k, TRIES],
                    );
                }
                let fails = r.failures + 1;
                let why = error.clone().unwrap_or_default();
                event(
                    &db,
                    r.id,
                    Some(run),
                    "error",
                    "worth_knowing",
                    &format!("A run failed: {}", first_line(&why)),
                    &json!({"why": why}),
                    None,
                    false,
                );
                if fails >= TRIES {
                    set_state(&db, r.id, "paused", Some("it failed three times in a row"));
                    let _ = db.execute(
                        "UPDATE routines SET failures = ?2 WHERE id = ?1",
                        params![r.id, fails],
                    );
                    crate::assistant::tasks::news(
                        &db,
                        None,
                        "failed",
                        "routine",
                        &r.name,
                        &format!(
                            "{} stopped: it failed three times in a row ({}).",
                            r.name,
                            first_line(&why)
                        ),
                        Some("Look at its log, or try it again?"),
                        &format!("routine-failed:{run}"),
                    );
                } else {
                    let _ = db.execute(
                        "UPDATE routines SET failures = ?2 WHERE id = ?1",
                        params![r.id, fails],
                    );
                }
            }
        }
        "check" => {
            let fresh = get(&db, r.id);
            let verdict = fresh
                .as_ref()
                .filter(|f| f.checked_version == Some(r.version))
                .map(|f| (f.check_ok == Some(true), f.check_result.clone()));
            let (passed, result) = match (ok, verdict) {
                (true, Some(v)) => v,
                (true, None) => {
                    let res = json!({"ok": false, "verified": [], "problems": ["The check ended without a verdict."]});
                    let _ = db.execute(
                        "UPDATE routines SET checked_version = ?2, check_ok = 0, check_result = ?3 WHERE id = ?1",
                        params![r.id, r.version, res.to_string()],
                    );
                    (false, res)
                }
                (false, _) => {
                    let res = json!({"ok": false, "verified": [], "problems": [format!("The check couldn't run: {}", error.clone().unwrap_or_default())]});
                    let _ = db.execute(
                        "UPDATE routines SET checked_version = ?2, check_ok = 0, check_result = ?3 WHERE id = ?1",
                        params![r.id, r.version, res.to_string()],
                    );
                    (false, res)
                }
            };
            // What the laptop knows without the model: a Slack or Jira write tool on the card while its write switch is off.
            let host = super::host_problems(d, &r.card);
            let (passed, result) = if host.is_empty() {
                (passed, result)
            } else {
                let mut res = result.clone();
                let mut ps = res["problems"].as_array().cloned().unwrap_or_default();
                ps.extend(host.iter().map(|x| json!(x)));
                res["problems"] = json!(ps);
                res["ok"] = json!(false);
                let _ = db.execute(
                    "UPDATE routines SET checked_version = ?2, check_ok = 0, check_result = ?3 WHERE id = ?1",
                    params![r.id, r.version, res.to_string()],
                );
                (false, res)
            };
            let problems: Vec<String> = result["problems"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.as_str().map(str::to_string))
                .collect();
            event(
                &db,
                r.id,
                Some(run),
                "check",
                if passed { "routine" } else { "needs_you" },
                &if passed {
                    format!("Check passed (version {})", r.version)
                } else {
                    format!("Check found {} problem(s)", problems.len())
                },
                &result,
                None,
                false,
            );
            let starting =
                trigger["then"] == "start" && fresh_state(&db, r.id).as_deref() == Some("checking");
            drop(db);
            let said = if passed && starting {
                super::go_live(d, r.id);
                format!("{} passed its check and is live.", r.name)
            } else if passed {
                format!(
                    "{} passed its check: it can do everything on its card.",
                    r.name
                )
            } else {
                if starting {
                    set_state(&d.db(), r.id, "draft", Some("its check found problems"));
                }
                format!(
                    "The check of {} found a problem: {}",
                    r.name,
                    problems.first().cloned().unwrap_or_default()
                )
            };
            crate::assistant::tasks::news(
                &d.db(),
                None,
                if passed { "done" } else { "needs_you" },
                "routine",
                &r.name,
                &said,
                (!passed).then_some("Change the card, or try again?"),
                &format!("routine-check:{run}"),
            );
            let _ = fresh;
        }
        _ => {
            // A rehearsal: what it would have done, counted, for her to show.
            let lines: Vec<String> = events_of_run(&db, run);
            let said = if !ok {
                format!(
                    "The rehearsal of {} couldn't run: {}",
                    r.name,
                    first_line(&error.unwrap_or_default())
                )
            } else if lines.is_empty() {
                format!("Rehearsal of {}: {}", r.name, first_line(&summary))
            } else {
                format!(
                    "Rehearsal of {}, nothing sent: {}",
                    r.name,
                    lines.join("; ")
                )
            };
            crate::assistant::tasks::news(
                &db,
                None,
                "done",
                "routine",
                &r.name,
                &said,
                Some("Start it, or change something first?"),
                &format!("routine-rehearsal:{run}"),
            );
        }
    }
}

fn fresh_state(db: &Connection, id: i64) -> Option<String> {
    get(db, id).map(|r| r.state)
}

fn events_of_run(db: &Connection, run: i64) -> Vec<String> {
    db.prepare("SELECT title FROM routine_events WHERE run = ?1 ORDER BY id LIMIT 12")
        .and_then(|mut s| s.query_map([run], |r| r.get::<_, String>(0))?.collect())
        .unwrap_or_default()
}

fn first_line(s: &str) -> String {
    let l = s
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if l.chars().count() > 160 {
        format!("{}…", l.chars().take(159).collect::<String>())
    } else {
        l.to_string()
    }
}

/// At a digest time of its card: what it did that is worth knowing, counted, as one news item (A26.7).
fn digest(d: &Daemon, r: &Routine, t: i64) {
    let times: Vec<chrono::NaiveTime> = r.card["digest"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().and_then(card::hhmm))
        .collect();
    if times.is_empty() {
        return;
    }
    let day = d.clock.day_of(t);
    let Some(due) = times
        .iter()
        .filter_map(|tm| {
            use chrono::TimeZone;
            d.clock
                .tz
                .from_local_datetime(&day.and_time(*tm))
                .earliest()
                .map(|x| x.timestamp())
        })
        .filter(|ts| *ts <= t && r.digest_at.is_none_or(|a| a < *ts))
        .max()
    else {
        return;
    };
    let db = d.db();
    let _ = db.execute(
        "UPDATE routines SET digest_at = ?2 WHERE id = ?1",
        params![r.id, t],
    );
    let rows: Vec<(i64, String, String)> = db
        .prepare(
            "SELECT id, kind, title FROM routine_events
             WHERE routine = ?1 AND digested = 0 AND rehearsal = 0 AND level = 'worth_knowing' AND at <= ?2 ORDER BY id",
        )
        .and_then(|mut s| s.query_map(params![r.id, due], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))?.collect())
        .unwrap_or_default();
    if rows.is_empty() {
        return;
    }
    let mut by: Vec<(String, usize)> = Vec::new();
    for (_, k, _) in &rows {
        match by.iter_mut().find(|(x, _)| x == k) {
            Some((_, n)) => *n += 1,
            None => by.push((k.clone(), 1)),
        }
    }
    for (id, ..) in &rows {
        let _ = db.execute("UPDATE routine_events SET digested = 1 WHERE id = ?1", [id]);
    }
    let titles: Vec<String> = rows.iter().take(6).map(|(_, _, t)| t.clone()).collect();
    crate::assistant::tasks::news(
        &db,
        None,
        "info",
        "routine",
        &r.name,
        &format!(
            "{}'s digest: {} ({})",
            r.name,
            by.iter()
                .map(|(k, n)| format!("{n} {k}"))
                .collect::<Vec<_>>()
                .join(", "),
            titles.join("; ")
        ),
        None,
        &format!("routine-digest:{}:{due}", r.id),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routine(card: Value, cursor: i64) -> Routine {
        Routine {
            id: 1,
            name: "Reviews".into(),
            state: "live".into(),
            version: 1,
            card,
            checked_version: None,
            check_ok: None,
            check_result: Value::Null,
            started_version: Some(1),
            note: None,
            hold_until: None,
            cursor_at: Some(cursor),
            fired_at: None,
            digest_at: None,
            failures: 0,
            conversation: None,
            created_at: 0,
            updated_at: 0,
            removed_at: None,
        }
    }

    #[test]
    fn a_question_lapses_when_you_replied_or_after_its_hours() {
        let dir = std::env::temp_dir().join(format!("katniss-rt-lapse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = katniss_core::db::open(&dir.join("k.sqlite")).unwrap();
        db.execute_batch(
            "INSERT INTO routines(id, name, state, card, created_at, updated_at) VALUES(1, 'R', 'live', '{}', 0, 0);
             INSERT INTO slack_messages(channel_id, ts, ts_s, user_id, text, mine, created_at) VALUES
               ('D1', '1796276195.584679', 1796276195, 'ME', 'done already', 1, 0);
             INSERT INTO routine_events(id, routine, kind, title, detail, state, at) VALUES
               (1, 1, 'asked', 'replied to', '{\"about\":\"slack:D1:1796276138.439099\"}', 'open', 1000000),
               (2, 1, 'asked', 'old', '{\"about\":\"slack:D2:1796276138.439099\"}', 'open', 1000000),
               (3, 1, 'asked', 'fresh', '{\"about\":\"slack:D2:1796276138.439099\"}', 'open', 1009000),
               (4, 1, 'drafted', 'a draft', '{}', 'open', 1000000);",
        )
        .unwrap();
        let state = |id: i64| -> String {
            db.query_row(
                "SELECT state FROM routine_events WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap()
        };
        // Three hours later (1_000_000 + 10_800 = 1_010_800): 1 (you replied) and 2 (3 h old) lapse; 3 is 30 min old.
        assert_eq!(super::super::lapse_questions(&db, 3, 1_010_800), 2);
        assert_eq!(
            (state(1), state(2), state(3), state(4)),
            (
                "lapsed".into(),
                "lapsed".into(),
                "open".into(),
                "open".into()
            )
        );
        assert_eq!(
            super::super::lapse_questions(&db, 3, 1_010_800),
            0,
            "twice is the same"
        );
        // 0 hours: only a reply lapses a question.
        db.execute("UPDATE routine_events SET state = 'open' WHERE id = 2", [])
            .unwrap();
        assert_eq!(super::super::lapse_questions(&db, 0, 9_000_000), 0);
        assert_eq!(state(2), "open");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_work_routine_gets_new_events_of_its_kinds_only() {
        let dir = std::env::temp_dir().join(format!("katniss-rt-work-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = katniss_core::db::open(&dir.join("k.sqlite")).unwrap();
        db.execute_batch(
            "INSERT INTO projects(id, key, name, created_at) VALUES(1, 'k', 'katniss', 0);
             INSERT INTO events(ts, day, kind, source, source_ref, project_id, payload) VALUES
               (5000, 'd', 'pr_review', 'github', 'a', 1, '{\"title\": \"MFA behind a flag\"}'),
               (5001, 'd', 'commit', 'git', 'b', 1, '{\"message\": \"tidy\"}'),
               (10, 'd', 'pr_review', 'github', 'old', 1, '{\"title\": \"long ago\"}');",
        )
        .unwrap();
        let card = json!({"trigger": {"kind": "source", "source": "work", "kinds": ["pr_review"], "conversations": []}});
        let items = new_items(&db, &routine(card, 4900), false);
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(items[0]["kind"], "pr_review");
        assert_eq!(items[0]["project"], "katniss");
        assert_eq!(items[0]["what"]["title"], "MFA behind a flag");
        let all = json!({"trigger": {"kind": "source", "source": "work", "kinds": [], "conversations": []}});
        assert_eq!(
            new_items(&db, &routine(all, 4900), false).len(),
            2,
            "no kinds: every new event"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_running_routine_is_named_for_the_bar_until_its_run_ends() {
        running().lock().unwrap().insert(9_901);
        names()
            .lock()
            .unwrap()
            .insert(9_901, "Slack product issues".into());
        assert!(running_names().contains(&"Slack product issues".to_string()));
        assert_eq!(
            super::super::bar_state()["running"],
            serde_json::json!(running_names())
        );
        drop(Guard(9_901));
        assert!(!running_names().contains(&"Slack product issues".to_string()));
        assert!(!is_running(9_901));
    }
}
