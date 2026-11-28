//! Change with AI, the engine (DECISIONS D29). The person says in words what should change on one item; one model call
//! proposes changes; each is checked against what the item allows and shown as a diff; ↵ makes exactly those. The
//! engine is the same for every kind of item: a kind is an [`Adapter`] (what it reads, which operations it allows,
//! how one is checked and made). Todos are the first kind.
//!
//! Ops: `act_info {kind, item}` (what it can do and reads; no model call), `act_plan {kind, item, request, history?}`
//! (one model call; the proposal is kept here until it is made or thrown away), `act_apply {plan, kind, item}`,
//! `act_discard {plan}`. None of them is open to an agent's connection (`agent.rs`): an agent can't make the person's
//! ↵, and a proposal costs a call on the person's subscription.

pub mod todo;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use chrono::{Datelike, NaiveDate};
use katniss_core::proto::Code;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::Daemon;

/// One proposed change, as the diff shows it and as [`Adapter::apply`] makes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// Where it changes: "Due", "Time · Today", "Jira · Status".
    pub label: String,
    /// What it is now (none for something new).
    pub old: Option<String>,
    pub new: String,
    /// Sent to an outside service (Jira) when it is made.
    pub outside: bool,
    /// The checked operation in the adapter's own form.
    pub op: Value,
}

impl Change {
    pub fn to_json(&self) -> Value {
        let mut v = json!({"label": self.label, "new": self.new, "outside": self.outside});
        if let Some(o) = &self.old {
            v["old"] = json!(o);
        }
        v
    }
}

/// What the model is given about one item, and what the person is told it reads and can do.
pub struct Context {
    pub title: String,
    /// The item and what may be referred to, for the model.
    pub value: Value,
    /// The operations allowed on this item now (the schema's enum).
    pub ops: Vec<&'static str>,
    /// One line per operation, with its fields.
    pub guide: String,
    /// "Reading the todo, 3 time entries, 12 commits" (the Thinking line).
    pub reading: String,
    /// "Due date, notes, status, …" (the first callout's *It can*).
    pub can: Vec<String>,
    /// "This todo, its time, …" (*It reads*).
    pub reads: Vec<String>,
    /// Warnings shown before the first request ("Jira write-back is off …").
    pub notes: Vec<String>,
    /// What the adapter needs again when it checks (Jira's statuses from here, the daily limit).
    pub extra: Value,
}

pub struct Checked {
    pub changes: Vec<Change>,
    /// "Not proposed: …" lines.
    pub refused: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Made {
    /// "Due → Fri 27 Nov".
    pub made: Vec<String>,
    /// Changes sent to the outside service.
    pub sent: usize,
    /// "Not sent to Jira: …" (they wait in Jira › Waiting to send).
    pub failed: Vec<String>,
}

pub trait Adapter: Sync {
    fn kind(&self) -> &'static str;
    /// `live`: also read what needs the network (Jira's statuses from here). `act_info` reads nothing live.
    fn context(
        &self,
        d: &Daemon,
        conn: &Connection,
        id: &str,
        request: &str,
        live: bool,
    ) -> Result<Context, (Code, String)>;
    /// A hash of everything a proposal depends on, from the database only: a proposal is made only while it holds.
    fn fingerprint(&self, conn: &Connection, id: &str) -> Result<String, (Code, String)>;
    fn check(
        &self,
        d: &Daemon,
        conn: &Connection,
        id: &str,
        cx: &Context,
        proposed: &[Value],
    ) -> Checked;
    /// Makes the changes: the item's own ones in one transaction (all or none), then the outside ones as pending
    /// actions that are sent at once (this *is* the person's ↵ on the exact diff).
    fn apply(
        &self,
        d: &Daemon,
        conn: &Connection,
        id: &str,
        changes: &[Change],
    ) -> Result<Made, String>;
}

fn adapter(kind: &str) -> Result<&'static dyn Adapter, (Code, String)> {
    match kind {
        "todo" => Ok(&todo::TODO),
        other => Err((
            Code::BadRequest,
            format!("Change with AI doesn't know {other:?} items (yet): todo"),
        )),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    Waiting,
    Made,
    Discarded,
}

struct Plan {
    /// The database the item lives in (one daemon has one; tests run several in a process).
    db: std::path::PathBuf,
    kind: String,
    id: String,
    fingerprint: String,
    changes: Vec<Change>,
    state: State,
    at: i64,
}

/// Proposals are kept for two hours (a proposal is not durable state: after a restart it is asked again).
const KEEP_SECS: i64 = 2 * 3600;

fn plans() -> &'static Mutex<HashMap<u64, Plan>> {
    static P: OnceLock<Mutex<HashMap<u64, Plan>>> = OnceLock::new();
    P.get_or_init(Mutex::default)
}

/// Plan numbers start from the clock, so one from before a restart never names a new plan.
fn next_plan() -> u64 {
    static N: OnceLock<AtomicU64> = OnceLock::new();
    N.get_or_init(|| AtomicU64::new((now() as u64) << 12))
        .fetch_add(1, Ordering::SeqCst)
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn str_of<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str)
}

fn item_of(p: &Map<String, Value>) -> Result<(&'static dyn Adapter, String), (Code, String)> {
    let a = adapter(str_of(p, "kind").ok_or_else(|| bad("\"kind\" is required"))?)?;
    // `item`, not `id`: the socket's requests already carry their own `id`.
    let id = match p.get("item") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(bad("\"item\" (the item's id) is required")),
    };
    Ok((a, id))
}

fn open_db(d: &Daemon) -> Result<Connection, (Code, String)> {
    katniss_core::db::open(&d.paths.db_file()).map_err(internal)
}

/// `act_info {kind, item}`: the item's title, what it can change and reads, and warnings. No model call, no network.
pub fn info(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let (a, id) = item_of(p)?;
    let conn = open_db(d)?;
    let cx = a.context(d, &conn, &id, "", false)?;
    Ok(
        json!({"kind": a.kind(), "item": id, "title": cx.title, "reading": cx.reading, "can": cx.can, "reads": cx.reads, "notes": cx.notes,
              "model": d.llm().models.act, "ready": d.llm().enabled}),
    )
}

/// `act_plan {kind, item, request, history?: [{request, reply}]}`: one model call. Replies `{plan, reply, changes[],
/// refused[], model, provider, elapsed_ms}`; `plan` is null when nothing is to change.
pub fn plan(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    plan_with(d, p, |llm| katniss_llm::Client::new(llm, &d.paths))
}

/// [`plan`] with the client made by `client` (tests point it at a fake `claude`).
pub fn plan_with(
    d: &Daemon,
    p: &Map<String, Value>,
    client: impl FnOnce(&katniss_core::config::Llm) -> katniss_llm::Client,
) -> OpResult {
    let (a, id) = item_of(p)?;
    let request = str_of(p, "request")
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .ok_or_else(|| bad("say what should change (\"request\")"))?;
    if request.chars().count() > 2000 {
        return Err(bad("that request is long: say it in under 2000 characters"));
    }
    let llm = d.llm();
    if !llm.enabled {
        return Err((
            Code::NotReady,
            "Change with AI needs the model: turn on Background understanding in Agents and integrations"
                .into(),
        ));
    }
    let conn = open_db(d)?;
    let cx = a.context(d, &conn, &id, request, true)?;
    let history: Vec<(String, String)> = p
        .get("history")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some((
                t["request"].as_str()?.to_string(),
                t["reply"].as_str().unwrap_or("").to_string(),
            ))
        })
        .collect();
    // The last four requests are enough to refine the newest.
    let history = &history[history.len().saturating_sub(4)..];
    let turns: Vec<katniss_llm::act::Turn<'_>> = history
        .iter()
        .map(|(r, a)| katniss_llm::act::Turn {
            request: r,
            reply: a,
        })
        .collect();
    let t = now();
    let today = d.clock.day_of(t);
    let today_text = format!("{} ({})", today.format("%Y-%m-%d"), today.format("%A"));
    let input = katniss_llm::act::Input {
        kind: a.kind(),
        today: &today_text,
        guide: &cx.guide,
        context: &cx.value,
        history: &turns,
        request,
    };
    let client = client(&llm);
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    let reply = katniss_llm::act::propose(&client, &conn, &input, &cx.ops, &stop, t).map_err(
        |e| match e {
            katniss_llm::Error::Wait { why, .. } => (Code::NotReady, why),
            katniss_llm::Error::Interrupted => {
                (Code::NotReady, "the laptop is going to sleep".to_string())
            }
            katniss_llm::Error::Failed(m) => (Code::Internal, m),
        },
    )?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let proposed: Vec<Value> = reply.value["changes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let checked = a.check(d, &conn, &id, &cx, &proposed);
    let said = katniss_core::redact::redact(reply.value["reply"].as_str().unwrap_or("").trim())
        .text
        .chars()
        .take(400)
        .collect::<String>();
    let plan = if checked.changes.is_empty() {
        None
    } else {
        let n = next_plan();
        let fingerprint = a.fingerprint(&conn, &id)?;
        let mut g = plans().lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|_, p| t - p.at < KEEP_SECS);
        // A new proposal for the same item replaces the one before it.
        for p in g.values_mut() {
            if p.db == d.paths.db_file()
                && p.kind == a.kind()
                && p.id == id
                && p.state == State::Waiting
            {
                p.state = State::Discarded;
            }
        }
        g.insert(
            n,
            Plan {
                db: d.paths.db_file(),
                kind: a.kind().to_string(),
                id: id.clone(),
                fingerprint,
                changes: checked.changes.clone(),
                state: State::Waiting,
                at: t,
            },
        );
        Some(n)
    };
    Ok(json!({
        "plan": plan, "reply": said, "reading": cx.reading,
        "changes": checked.changes.iter().map(Change::to_json).collect::<Vec<_>>(),
        "refused": checked.refused, "provider": reply.provider, "model": reply.model, "elapsed_ms": elapsed_ms,
    }))
}

fn plan_id(p: &Map<String, Value>) -> Result<u64, (Code, String)> {
    p.get("plan")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad("\"plan\" (the number from act_plan) is required"))
}

/// `act_apply {plan, kind, item}`: makes the proposal, once. Refused when it was made or thrown away, belongs to another
/// item, is older than two hours, or the item changed since it was proposed.
pub fn apply(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let n = plan_id(p)?;
    let (a, id) = item_of(p)?;
    let conn = open_db(d)?;
    let changes = {
        let mut g = plans().lock().unwrap_or_else(|e| e.into_inner());
        let plan = g
            .get_mut(&n)
            .filter(|pl| now() - pl.at < KEEP_SECS)
            .ok_or_else(|| {
                (
                    Code::NotFound,
                    "this proposal is gone: propose again".to_string(),
                )
            })?;
        if plan.db != d.paths.db_file() || plan.kind != a.kind() || plan.id != id {
            return Err(bad("this proposal is for another item"));
        }
        match plan.state {
            State::Made => return Err(bad("these changes are made already")),
            State::Discarded => {
                return Err(bad(
                    "this proposal was replaced or thrown away: propose again",
                ))
            }
            State::Waiting => {}
        }
        if a.fingerprint(&conn, &id)? != plan.fingerprint {
            return Err(bad(format!(
                "this {} changed since: propose again",
                a.kind()
            )));
        }
        // Taken now, so a second ↵ while Jira answers can't make it twice.
        plan.state = State::Made;
        plan.changes.clone()
    };
    match a.apply(d, &conn, &id, &changes) {
        Ok(m) => Ok(json!({"plan": n, "made": m.made, "sent": m.sent, "failed": m.failed})),
        Err(e) => {
            // Nothing of the item's own was made: the proposal can be made again.
            if let Some(pl) = plans()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_mut(&n)
            {
                pl.state = State::Waiting;
            }
            Err(bad(e))
        }
    }
}

/// `act_discard {plan}`.
pub fn discard(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let n = plan_id(p)?;
    let mut g = plans().lock().unwrap_or_else(|e| e.into_inner());
    match g.get_mut(&n).filter(|pl| pl.db == d.paths.db_file()) {
        Some(pl) if pl.state == State::Waiting => {
            pl.state = State::Discarded;
            Ok(json!({"plan": n, "state": "discarded"}))
        }
        Some(_) => Err(bad("this proposal isn't waiting any more")),
        None => Ok(json!({"plan": n, "state": "gone"})),
    }
}

/// "Today", "Tomorrow", "Yesterday", "Fri 27 Nov" ("Fri 27 Nov 2025" in another year).
pub fn day_words(day: NaiveDate, today: NaiveDate) -> String {
    match (day - today).num_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        _ if day.year() == today.year() => day.format("%a %-d %b").to_string(),
        _ => day.format("%a %-d %b %Y").to_string(),
    }
}

/// The same, from `YYYY-MM-DD` (anything else as it is).
pub fn day_text(day: &str, today: NaiveDate) -> String {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .map_or_else(|_| day.to_string(), |d| day_words(d, today))
}

/// "1 h 30 min", "45 min".
pub fn minutes_words(secs: i64) -> String {
    let m = (secs + 30) / 60;
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_lengths_read_as_words() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
        assert_eq!(day_text("2026-11-26", today), "Today");
        assert_eq!(day_text("2026-11-25", today), "Yesterday");
        assert_eq!(day_text("2026-11-27", today), "Tomorrow");
        assert_eq!(day_text("2026-11-30", today), "Mon 30 Nov");
        assert_eq!(day_text("2025-12-01", today), "Mon 1 Dec 2025");
        assert_eq!(minutes_words(90 * 60), "1 h 30 min");
        assert_eq!(minutes_words(45 * 60), "45 min");
        assert_eq!(minutes_words(7200), "2 h");
    }

    #[test]
    fn an_unknown_kind_is_refused_with_the_kinds_there_are() {
        let e = adapter("meeting").err().unwrap();
        assert!(e.1.contains("todo"), "{e:?}");
    }
}

#[cfg(test)]
mod flow_tests {
    //! The whole flow on a real database file with a fake `claude` (a recorded answer) and a fake Jira: no model call,
    //! nothing sent anywhere real.
    use super::*;
    use chrono::NaiveTime;
    use katniss_connect::fake::Server;
    use katniss_core::config::Config;
    use katniss_core::paths::Paths;

    struct Fx {
        d: Daemon,
        root: std::path::PathBuf,
    }

    fn fx(name: &str, config_toml: &str) -> Fx {
        let root = std::env::temp_dir().join(format!("katnissd-act-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::under(&root);
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        std::fs::write(paths.config_file(), config_toml).unwrap();
        let conn = katniss_core::db::open(&paths.db_file()).unwrap();
        let d = Daemon::new(
            paths,
            Config::default(),
            katniss_core::day::DayClock::new(
                chrono_tz::Asia::Kolkata,
                NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
            conn,
        );
        let mut llm = d.llm();
        llm.enabled = true;
        llm.fallback.enabled = false;
        llm.claude_config_dir = root.display().to_string();
        d.set_llm(llm);
        let t = now();
        d.db()
            .execute_batch(&format!(
                "INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1, 'github.com/o/ledger', 'ledger', 0, 0);
                 INSERT INTO commits(sha, project_id, ts, subject) VALUES('a1b2c3d4e5f6a7b8', 1, {}, 'fix: pacing rounding');
                 INSERT INTO commits(sha, project_id, ts, subject) VALUES('0000aaaa1111', 1, {}, 'chore: bump');
                 INSERT INTO todos(id, text, owner, status, project_id, created_at, updated_at) VALUES(7, 'Pacing report', 'me', 'open', 1, 0, 0);
                 INSERT INTO todos(id, text, owner, status, created_at, updated_at) VALUES(8, 'Someone else', 'me', 'open', 0, 0);
                 INSERT INTO time_entries(id, todo_id, day, seconds, source, created_at, updated_at) VALUES(40, 8, '2026-11-20', 600, 'manual', 0, 0);",
                t - 3600,
                t - 7200
            ))
            .unwrap();
        Fx { d, root }
    }

    /// Writes the recorded answer the fake `claude` gives to every call.
    fn answer(fx: &Fx, structured: Value) {
        let line = json!({"type": "result", "subtype": "success", "is_error": false, "duration_ms": 1,
                          "total_cost_usd": 0, "structured_output": structured,
                          "usage": {"input_tokens": 1, "output_tokens": 1}});
        std::fs::write(fx.root.join("answer.json"), line.to_string()).unwrap();
        let bin = fx.root.join("claude");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/bash\ncat > {}/input.txt\necho '{{\"type\":\"rate_limit_event\",\"rate_limit_info\":{{\"status\":\"allowed\",\"resetsAt\":4102444800,\"unifiedWindows\":{{\"five_hour\":{{\"utilization\":0.1,\"resetsAt\":4102444800}},\"seven_day\":{{\"utilization\":0.1,\"resetsAt\":4102444900}}}}}}}}'\ncat {}/answer.json\n",
                fx.root.display(),
                fx.root.display()
            ),
        )
        .unwrap();
        std::process::Command::new("chmod")
            .arg("755")
            .arg(&bin)
            .status()
            .unwrap();
    }

    fn propose(fx: &Fx, p: Value) -> OpResult {
        let bin = fx.root.join("claude").display().to_string();
        plan_with(&fx.d, p.as_object().unwrap(), |llm| {
            let mut c = katniss_llm::Client::new(llm, &fx.d.paths);
            c.claude_bin = bin;
            c.usage_url = "http://127.0.0.1:1/usage".into();
            c
        })
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn change(op: &str, v: Value) -> Value {
        let mut c = json!({"op": op, "value": null, "minutes": null, "day": null, "ref": null, "note": null});
        for (k, x) in v.as_object().unwrap() {
            c[k] = x.clone();
        }
        c
    }

    fn count(d: &Daemon, sql: &str) -> i64 {
        d.db().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_request_becomes_a_checked_diff_and_enter_makes_it_exactly_once() {
        let fx = fx("todo", "");
        let today = fx.d.clock.day_of(now());
        let due = (today + chrono::Duration::days(4))
            .format("%Y-%m-%d")
            .to_string();
        answer(
            &fx,
            json!({"reply": "Logs 1 h 30 min today, links the pacing fix and moves the due date.", "changes": [
                change("log_time", json!({"minutes": 90, "note": "Pacing fix"})),
                change("link", json!({"ref": "a1b2c3d4e5f6"})),
                change("set_due", json!({"day": due})),
                // Not offered: refused, never made.
                change("link", json!({"ref": "ffffffffffff"})),
                // Another todo's time: refused.
                change("delete_time", json!({"ref": "40"})),
                // Time logged in the future: refused.
                change("log_time", json!({"minutes": 30, "day": (today + chrono::Duration::days(2)).format("%Y-%m-%d").to_string()})),
            ]}),
        );
        let r = propose(&fx, json!({"kind": "todo", "item": "7", "request": "log 1h30 for the pacing fix, link my last commit, due in 4 days"})).unwrap();
        let labels: Vec<&str> = r["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["Time · Today", "Linked commit", "Due"], "{r}");
        assert_eq!(r["changes"][0]["new"], "+ 1 h 30 min · Pacing fix");
        assert_eq!(r["changes"][1]["new"], "a1b2c3d fix: pacing rounding");
        assert!(r["changes"][2].get("old").is_none(), "no due date before");
        assert_eq!(r["refused"].as_array().unwrap().len(), 3, "{r}");
        assert_eq!(r["model"], "sonnet", "llm.models.act");
        // The model saw the todo, its project's commits and the operations, after redaction.
        let input = std::fs::read_to_string(fx.root.join("input.txt")).unwrap();
        assert!(
            input.contains("a1b2c3d4e5f6")
                && input.contains("- log_time:")
                && !input.contains("jira_comment:")
        );
        let usage: String =
            fx.d.db()
                .query_row("SELECT purpose FROM llm_usage", [], |r| r.get(0))
                .unwrap();
        assert_eq!(usage, "act-todo");

        // Nothing changed before ↵.
        assert_eq!(
            count(&fx.d, "SELECT count(*) FROM time_entries WHERE todo_id=7"),
            0
        );
        assert_eq!(count(&fx.d, "SELECT count(*) FROM todo_links"), 0);
        let plan = r["plan"].as_u64().unwrap();
        let p = obj(json!({"plan": plan, "kind": "todo", "item": "7"}));
        assert!(
            apply(
                &fx.d,
                &obj(json!({"plan": plan, "kind": "todo", "item": "8"}))
            )
            .is_err(),
            "another todo's proposal"
        );
        let made = apply(&fx.d, &p).unwrap();
        assert_eq!(made["made"].as_array().unwrap().len(), 3, "{made}");
        assert_eq!(made["sent"], 0);
        assert_eq!(count(&fx.d, "SELECT count(*) FROM time_entries WHERE todo_id=7 AND seconds=5400 AND note='Pacing fix'"), 1);
        assert_eq!(
            count(
                &fx.d,
                "SELECT count(*) FROM todo_links WHERE todo_id=7 AND ref='a1b2c3d4e5f6a7b8'"
            ),
            1
        );
        let got: String =
            fx.d.db()
                .query_row("SELECT due FROM todos WHERE id=7", [], |r| r.get(0))
                .unwrap();
        assert_eq!(got, due);
        assert_eq!(
            count(&fx.d, "SELECT count(*) FROM time_entries WHERE id=40"),
            1,
            "the other todo's time is untouched"
        );
        // ↵ twice makes it once.
        assert!(apply(&fx.d, &p).unwrap_err().1.contains("made already"));
        assert_eq!(
            count(&fx.d, "SELECT count(*) FROM time_entries WHERE todo_id=7"),
            1
        );
    }

    #[test]
    fn a_todo_that_changed_after_the_proposal_is_not_changed_and_a_new_proposal_replaces_the_old() {
        let fx = fx("stale", "");
        answer(
            &fx,
            json!({"reply": "Adds a note.", "changes": [change("add_note", json!({"value": "Ask Jazer"}))]}),
        );
        let first = propose(
            &fx,
            json!({"kind": "todo", "item": 7, "request": "note: ask jazer"}),
        )
        .unwrap();
        let second = propose(&fx, json!({"kind": "todo", "item": 7, "request": "note: ask jazer", "history": [{"request": "x", "reply": "y"}]})).unwrap();
        let p1 = obj(json!({"plan": first["plan"], "kind": "todo", "item": 7}));
        assert!(apply(&fx.d, &p1).unwrap_err().1.contains("replaced"));
        let input = std::fs::read_to_string(fx.root.join("input.txt")).unwrap();
        assert!(input.contains("EARLIER REQUESTS") && input.contains("- x -> y"));
        // The todo changes elsewhere (another view, the Jira sync): the proposal isn't made.
        katniss_core::todos::update(
            &fx.d.db(),
            7,
            &katniss_core::todos::Patch {
                text: Some("Pacing report v2".into()),
                ..Default::default()
            },
            now(),
        )
        .unwrap();
        let p2 = obj(json!({"plan": second["plan"], "kind": "todo", "item": 7}));
        let e = apply(&fx.d, &p2).unwrap_err().1;
        assert!(e.contains("changed since"), "{e}");
        let notes: Option<String> =
            fx.d.db()
                .query_row("SELECT notes FROM todos WHERE id=7", [], |r| r.get(0))
                .unwrap();
        assert_eq!(notes, None);
        // Nothing to change: no plan.
        answer(
            &fx,
            json!({"reply": "Nothing to change: it has no due date.", "changes": [change("set_due", json!({"value": "none"}))]}),
        );
        let none = propose(
            &fx,
            json!({"kind": "todo", "item": 7, "request": "clear the due date"}),
        )
        .unwrap();
        assert!(
            none["plan"].is_null() && none["changes"].as_array().unwrap().is_empty(),
            "{none}"
        );
        // Discard.
        answer(
            &fx,
            json!({"reply": "Adds a note.", "changes": [change("add_note", json!({"value": "Ask Jazer"}))]}),
        );
        let third = propose(&fx, json!({"kind": "todo", "item": 7, "request": "note"})).unwrap();
        assert_eq!(
            discard(&fx.d, &obj(json!({"plan": third["plan"]}))).unwrap()["state"],
            "discarded"
        );
        assert!(apply(
            &fx.d,
            &obj(json!({"plan": third["plan"], "kind": "todo", "item": 7}))
        )
        .is_err());
    }

    #[test]
    fn the_model_switched_off_or_an_empty_request_is_refused_before_any_call() {
        let fx = fx("off", "");
        answer(&fx, json!({"reply": "", "changes": []}));
        assert!(propose(&fx, json!({"kind": "todo", "item": 7, "request": "  "})).is_err());
        assert!(propose(&fx, json!({"kind": "meeting", "item": 7, "request": "x"})).is_err());
        assert_eq!(
            propose(&fx, json!({"kind": "todo", "item": 99, "request": "x"}))
                .unwrap_err()
                .0,
            Code::NotFound
        );
        let mut llm = fx.d.llm();
        llm.enabled = false;
        fx.d.set_llm(llm);
        assert_eq!(
            propose(&fx, json!({"kind": "todo", "item": 7, "request": "log 1h"}))
                .unwrap_err()
                .0,
            Code::NotReady
        );
        assert!(
            !fx.root.join("input.txt").exists(),
            "no model call was made"
        );
    }

    fn jira_fx(name: &str, write_back: bool) -> (Fx, Server) {
        let fake = Server::start(|m, p, _| {
            match (m, p.split('?').next().unwrap()) {
            ("GET", p) if p.ends_with("/transitions") => (200, json!({"transitions": [
                {"id": "31", "name": "Ship", "to": {"name": "On Staging", "statusCategory": {"key": "indeterminate"}}},
                {"id": "41", "name": "Close", "to": {"name": "Done/Prod", "statusCategory": {"key": "done"}}}]}).to_string()),
            ("POST", p) if p.ends_with("/transitions") => (204, String::new()),
            ("POST", p) if p.ends_with("/worklog") => (201, json!({"id": "w9"}).to_string()),
            ("POST", p) if p.ends_with("/comment") => (201, json!({"id": "c9"}).to_string()),
            ("PUT", p) if p.ends_with("/issue/AD-2320") => (204, String::new()),
            ("GET", p) if p.contains("/issue/AD-2320") => (200, json!({"key": "AD-2320", "fields": {"summary": "Pacing report", "customfield_10016": 3, "priority": {"name": "Medium"}, "status": {"name": "In Progress", "id": "3", "statusCategory": {"key": "indeterminate"}}}}).to_string()),
            _ => (404, "{}".into()),
        }
        });
        let root =
            std::env::temp_dir().join(format!("katnissd-act-creds-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let creds = root.join("credentials.json");
        std::fs::write(&creds, json!({"host": fake.base, "email": "me@x.com", "api_token": "TOK", "daily_worklog_limit_hours": 8}).to_string()).unwrap();
        let fx = fx(
            name,
            &format!(
                "[jira]\nenabled = true\nwrite_back = {write_back}\ncredentials = \"{}\"\n",
                creds.display()
            ),
        );
        fx.d.db()
            .execute_batch(
                "UPDATE todos SET jira='AD-2320', source_kind='jira', source_id='AD-2320' WHERE id=7;
                 INSERT INTO jira_issues(key, summary, status, status_category, in_queue, todo_id, seen_at, priority, story_points)
                 VALUES('AD-2320', 'Pacing report', 'In Progress', 'indeterminate', 1, 7, 0, 'Medium', 3);",
            )
            .unwrap();
        (fx, fake)
    }

    #[test]
    fn on_a_jira_todo_the_same_enter_logs_time_here_and_sends_the_worklog_and_the_move() {
        let (fx, fake) = jira_fx("jira", true);
        answer(
            &fx,
            json!({"reply": "Logs 1 h, sends it to Jira and moves AD-2320 to On Staging.", "changes": [
                change("log_time", json!({"minutes": 60, "note": "Review fixes"})),
                change("jira_status", json!({"value": "on staging"})),
                change("jira_story_points", json!({"value": "5"})),
                // Its words follow Jira: refused with the way to do it.
                change("set_text", json!({"value": "Pacing"})),
                // Jira doesn't offer it from here.
                change("jira_status", json!({"value": "Blocked"})),
            ]}),
        );
        let info = info(&fx.d, &obj(json!({"kind": "todo", "item": 7}))).unwrap();
        assert!(info["can"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c.as_str().unwrap().starts_with("In Jira")));
        assert_eq!(fake.count("GET"), 0, "act_info reads nothing live");
        let r = propose(&fx, json!({"kind": "todo", "item": 7, "request": "log 1h for the review fixes and move it to staging, 5 points"})).unwrap();
        let rows: Vec<(String, bool)> = r["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["label"].as_str().unwrap().to_string(),
                    c["outside"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("Time · Today".to_string(), false),
                ("Jira · Worklog".to_string(), true),
                ("Jira · Status".to_string(), true),
                ("Jira · Story points".to_string(), true),
            ],
            "{r}"
        );
        assert_eq!(r["changes"][2]["old"], "In Progress");
        assert_eq!(r["changes"][2]["new"], "On Staging", "Jira's own name");
        let refused = r["refused"].to_string();
        assert!(
            refused.contains("Jira summary") && refused.contains("Blocked"),
            "{refused}"
        );
        assert_eq!(fake.count("POST"), 0, "nothing is sent before ↵");
        let input = std::fs::read_to_string(fx.root.join("input.txt")).unwrap();
        assert!(
            input.contains("On Staging") && input.contains("- jira_status:"),
            "the statuses Jira offers"
        );

        let made = apply(
            &fx.d,
            &obj(json!({"plan": r["plan"], "kind": "todo", "item": 7})),
        )
        .unwrap();
        assert_eq!(made["sent"], 3, "{made}");
        assert!(made["failed"].as_array().unwrap().is_empty(), "{made}");
        assert_eq!(fake.count("POST"), 2, "the worklog and the move, once each");
        assert_eq!(fake.count("PUT"), 1, "the points edit, once");
        let ext: String =
            fx.d.db()
                .query_row(
                    "SELECT external_id FROM time_entries WHERE todo_id=7",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
        assert_eq!(ext, "w9", "the entry and the worklog are the same row");
        let by: String =
            fx.d.db()
                .query_row("SELECT DISTINCT created_by FROM pending_actions", [], |r| {
                    r.get(0)
                })
                .unwrap();
        assert_eq!(by, "change-with-ai");
    }

    #[test]
    fn with_jira_write_back_off_only_katniss_changes_are_offered() {
        let (fx, fake) = jira_fx("jira-off", false);
        // A model that tries a Jira change anyway gets its whole answer refused by the schema: nothing is proposed.
        answer(
            &fx,
            json!({"reply": "Moves it.", "changes": [change("jira_status", json!({"value": "On Staging"}))]}),
        );
        let e = propose(
            &fx,
            json!({"kind": "todo", "item": 7, "request": "move to staging"}),
        )
        .unwrap_err();
        assert!(e.1.contains("jira_status"), "{e:?}");
        answer(
            &fx,
            json!({"reply": "Logs 30 min.", "changes": [change("log_time", json!({"minutes": 30}))]}),
        );
        let info = info(&fx.d, &obj(json!({"kind": "todo", "item": 7}))).unwrap();
        assert!(
            info["notes"].to_string().contains("write-back is off"),
            "{info}"
        );
        let r = propose(
            &fx,
            json!({"kind": "todo", "item": 7, "request": "move to staging, log 30m"}),
        )
        .unwrap();
        let labels: Vec<&str> = r["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["Time · Today"], "no worklog to Jira either: {r}");
        let input = std::fs::read_to_string(fx.root.join("input.txt")).unwrap();
        assert!(!input.contains("jira_status:"));
        apply(
            &fx.d,
            &obj(json!({"plan": r["plan"], "kind": "todo", "item": 7})),
        )
        .unwrap();
        assert_eq!(fake.requests().len(), 0, "Jira was never called");
    }
}
