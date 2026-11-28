//! The `dayclose` job kind (PLAN §1.3, A4.4): one permanent job that closes days. A day is closed by
//! writing its Daybook (one Sonnet call), recording `days.state='closed'` and the standup text.
//!
//! * **Past days** (after the boundary, whichever trigger gets here first: a wake, an unlock, the
//!   daemon starting, or just this job's next turn) are closed oldest first, one per run. Only days
//!   from `dayclose.auto_from` on are closed on their own: older history is closed by `katniss day
//!   close DATE`, so a backfill never spends Sonnet calls unasked.
//! * A day waits until its sessions have settled and been summarised, for at most six hours.
//! * **Today** gets a draft in the evening (after 18:00, idle for 20 minutes, on AC or battery ≥ 40 %).
//! * A **closed** day whose evidence changed (a late session summary) is amended, at most hourly.
//! * Days with no evidence are closed without writing a file; running again changes nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::{NaiveDate, TimeZone, Timelike};
use katniss_core::config::Config;
use katniss_core::jobs::{self, Lane, Needs, NewJob};
use katniss_llm::usage::Class;
use katniss_llm::{Call, Client, Error};
use katniss_vault::daybook::{self, finish, gather, up_to_date};
use katniss_vault::notes::Ctx;
use katniss_vault::Vault;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::runner::{Handler, Outcome, RunCtx};
use crate::state::{now, Daemon};

pub const KIND: &str = "dayclose";
pub const KEY: &str = "dayclose:sweep";
/// Between runs while days remain, and with nothing to do.
const NEXT_SECS: i64 = 2;
const IDLE_SECS: i64 = 120;
const MAX_WAIT_SECS: i64 = 1800;
/// How long a finished day waits for its sessions to settle and be summarised before it closes anyway.
const GRACE_SECS: i64 = 6 * 3600;
const DRAFT_EVERY_SECS: i64 = 2 * 3600;
const AMEND_EVERY_SECS: i64 = 3600;
/// Closed days this recent may be amended.
const AMEND_WINDOW_DAYS: i64 = 7;
const AUTO_FROM_BACK_DAYS: i64 = 3;

pub struct DayCloseHandler {
    pub d: Arc<Daemon>,
    pub client: Client,
}

impl DayCloseHandler {
    pub fn new(d: Arc<Daemon>) -> Self {
        let client = Client::new(&d.llm(), &d.paths);
        Self { d, client }
    }
}

/// What the machine is doing, for the evening-draft rule.
#[derive(Debug, Clone, Copy, Default)]
pub struct Signals {
    pub idle_secs: Option<i64>,
    pub on_ac: bool,
    pub battery_pct: u8,
}

#[derive(Debug, PartialEq)]
pub enum AskError {
    Wait(i64),
    Interrupted,
    Failed(String),
}

impl From<Error> for AskError {
    fn from(e: Error) -> Self {
        match e {
            Error::Wait { until, .. } => AskError::Wait(until),
            Error::Interrupted => AskError::Interrupted,
            Error::Failed(m) => AskError::Failed(m),
        }
    }
}

impl Handler for DayCloseHandler {
    fn handles(&self, kind: &str) -> bool {
        kind == KIND
    }

    fn run(&self, _job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        let d = &self.d;
        if !d.llm().enabled || !d.config.vault.enabled {
            return Ok(Outcome::Done);
        }
        let vault = Vault::new(d.paths.expand(&d.config.vault.path));
        if !vault.available() {
            return Ok(Outcome::Again(now() + IDLE_SECS * 5));
        }
        let conn = katniss_core::db::open(&d.paths.db_file()).map_err(|e| e.to_string())?;
        let t = now();
        let sig = {
            let sys = d.sys();
            Signals {
                idle_secs: d.idle().idle_for(t),
                on_ac: !sys.on_battery.unwrap_or(false),
                battery_pct: sys.battery_pct.map_or(100, |p| p.clamp(0.0, 100.0) as u8),
            }
        };
        let c = Ctx {
            conn: &conn,
            clock: &d.clock,
            root: &d.config.vault.root,
            daybook_dir: &d.config.vault.daybook_dir,
        };
        crate::connectors::digests(d, &conn, t);
        let client = self.client.with_cfg(&d.llm());
        let mut ask = |system: &str, input: &str, schema: &Value| -> Result<Value, AskError> {
            let reply = client.call(
                &conn,
                &Call {
                    purpose: daybook::PURPOSE,
                    class: Class::Synth,
                    system,
                    input,
                    schema,
                    effort: "medium",
                    age_secs: 0,
                },
                ctx.stop,
                t,
            )?;
            Ok(reply.value)
        };
        match tick(&c, &vault, &mut ask, t, sig, ctx.stop) {
            Ok(Next::More) => Ok(Outcome::Again(t + NEXT_SECS)),
            Ok(Next::Idle) => Ok(Outcome::Again(t + IDLE_SECS)),
            Ok(Next::At(at)) => Ok(Outcome::Again(at.clamp(t + 30, t + MAX_WAIT_SECS))),
            Err(AskError::Wait(until)) => {
                Ok(Outcome::Again(until.clamp(t + 30, t + MAX_WAIT_SECS)))
            }
            Err(AskError::Interrupted) => Ok(Outcome::Interrupted),
            Err(AskError::Failed(e)) => Err(e),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// More days may be waiting: run again right away.
    More,
    Idle,
    /// Nothing can be done before this time (a day is still settling).
    At(i64),
}

/// `(state, draft_at, closed_at, amended_at)` of a `days` row.
type DayRow = (String, Option<i64>, Option<i64>, Option<i64>);

fn day_state(conn: &Connection, day: &str) -> rusqlite::Result<Option<DayRow>> {
    conn.query_row(
        "SELECT state, draft_at, closed_at, amended_at FROM days WHERE day=?1",
        [day],
        |r| {
            Ok((
                r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
            ))
        },
    )
    .optional()
}

fn meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
        .optional()
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=?2",
        params![key, value],
    )?;
    Ok(())
}

fn mark(
    conn: &Connection,
    day: &str,
    state: &str,
    col: &str,
    now: i64,
    hash: Option<&str>,
    standup: Option<&str>,
) -> rusqlite::Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO days(day, state, {col}, daybook_hash, standup) VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(day) DO UPDATE SET state=?2, {col}=?3,
               daybook_hash=COALESCE(?4, daybook_hash), standup=COALESCE(?5, standup)"
        ),
        params![day, state, now, hash, standup],
    )?;
    Ok(())
}

/// Sessions with activity in `[start, end)` that are still unsettled or waiting for their summary.
fn unsettled(conn: &Connection, start: i64, end: i64) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT count(*) FROM sessions s LEFT JOIN projects p ON p.id=s.project_id
         WHERE COALESCE(p.excluded, 0)=0 AND COALESCE(s.last_at, s.started_at, 0) >= ?1 AND COALESCE(s.started_at, s.last_at, 0) < ?2
           AND s.turns > 0 AND (s.settled=0 OR (s.summary IS NULL AND s.project_id IS NOT NULL))",
        params![start, end],
        |r| r.get(0),
    )
}

fn write_day(
    c: &Ctx<'_>,
    vault: &Vault,
    ask: &mut dyn FnMut(&str, &str, &Value) -> Result<Value, AskError>,
    ev: &daybook::Evidence,
    status: &str,
    now: i64,
) -> Result<String, AskError> {
    let answer = ask(daybook::SYSTEM, &ev.text, &daybook::schema())?;
    // Kept, so a draft can become the closed day (no banner) without paying for the call again.
    set_meta(c.conn, &answer_key(&ev.day), &answer.to_string())
        .map_err(|e| AskError::Failed(e.to_string()))?;
    let (_, rendered) =
        finish(c, vault, ev, &answer, status, now).map_err(|e| AskError::Failed(e.to_string()))?;
    Ok(rendered.standup)
}

fn answer_key(day: &str) -> String {
    format!("daybook.answer.{day}")
}

/// Renders the stored answer again with a different banner. `None` when no answer was kept.
fn rewrite(
    c: &Ctx<'_>,
    vault: &Vault,
    ev: &daybook::Evidence,
    status: &str,
    now: i64,
) -> Result<Option<String>, AskError> {
    let db = |e: rusqlite::Error| AskError::Failed(e.to_string());
    let Some(raw) = meta(c.conn, &answer_key(&ev.day)).map_err(db)? else {
        return Ok(None);
    };
    let Ok(answer) = serde_json::from_str::<Value>(&raw) else {
        return Ok(None);
    };
    let (_, rendered) =
        finish(c, vault, ev, &answer, status, now).map_err(|e| AskError::Failed(e.to_string()))?;
    Ok(Some(rendered.standup))
}

/// One step of the pipeline. `ask` is the model (the daemon's Sonnet call; tests use a canned answer).
pub fn tick(
    c: &Ctx<'_>,
    vault: &Vault,
    ask: &mut dyn FnMut(&str, &str, &Value) -> Result<Value, AskError>,
    now: i64,
    sig: Signals,
    stop: &AtomicBool,
) -> Result<Next, AskError> {
    let db = |e: rusqlite::Error| AskError::Failed(e.to_string());
    let conn = c.conn;
    if stop.load(Ordering::Relaxed) {
        return Err(AskError::Interrupted);
    }
    let today = c.clock.day_key(now);
    let auto_from = match meta(conn, "dayclose.auto_from").map_err(db)? {
        Some(d) => d,
        None => {
            let d = c.clock.day_key(now - AUTO_FROM_BACK_DAYS * 86_400);
            set_meta(conn, "dayclose.auto_from", &d).map_err(db)?;
            d
        }
    };

    // Days asked for by hand come first, then the open past days, oldest first.
    let mut manual: Vec<String> = Vec::new();
    {
        let mut q = conn
            .prepare("SELECT key FROM meta WHERE key LIKE 'dayclose.manual.%' ORDER BY key")
            .map_err(db)?;
        for k in q
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db)?
            .flatten()
        {
            if let Some(d) = k.strip_prefix("dayclose.manual.") {
                manual.push(d.to_string());
            }
        }
    }
    let mut candidates: Vec<(String, bool)> = manual.into_iter().map(|d| (d, true)).collect();
    {
        let mut q = conn
            .prepare(
                "SELECT DISTINCT e.day FROM events e WHERE e.day >= ?1 AND e.day < ?2
                   AND NOT EXISTS (SELECT 1 FROM days d WHERE d.day=e.day AND d.state='closed')
                 ORDER BY e.day",
            )
            .map_err(db)?;
        for d in q
            .query_map(params![auto_from, today], |r| r.get::<_, String>(0))
            .map_err(db)?
            .flatten()
        {
            if !candidates.iter().any(|(x, _)| *x == d) {
                candidates.push((d, false));
            }
        }
    }

    for (day, manual) in candidates {
        let Ok(date) = NaiveDate::parse_from_str(&day, "%Y-%m-%d") else {
            conn.execute(
                "DELETE FROM meta WHERE key=?1",
                [format!("dayclose.manual.{day}")],
            )
            .map_err(db)?;
            continue;
        };
        let (start, end) = c.clock.bounds(date);
        // Today by hand is allowed (a day can be closed early and amended later); a past day waits for
        // its sessions, unless the grace period is over or it was asked for by hand.
        if !manual && unsettled(conn, start, end).map_err(db)? > 0 && now < end + GRACE_SECS {
            return Ok(Next::At(now + 300));
        }
        let status = if manual
            && day_state(conn, &day)
                .map_err(db)?
                .is_some_and(|s| s.0 == "closed")
        {
            format!("Updated {}", hm(c, now))
        } else {
            String::new()
        };
        let ev = gather(c, &day).map_err(db)?;
        let standup = match &ev {
            None => None,
            Some(ev) if !manual && up_to_date(conn, vault, ev).map_err(db)? => {
                // The evidence is what the draft was written from: closing only drops its banner.
                let was_draft = day_state(conn, &day)
                    .map_err(db)?
                    .is_some_and(|s| s.0 != "closed" && s.1.is_some());
                if was_draft {
                    rewrite(c, vault, ev, "", now)?
                } else {
                    None
                }
            }
            Some(ev) => Some(write_day(c, vault, ask, ev, &status, now)?),
        };
        mark(
            conn,
            &day,
            "closed",
            "closed_at",
            now,
            ev.as_ref().map(|e| e.hash.as_str()),
            standup.as_deref(),
        )
        .map_err(db)?;
        conn.execute(
            "DELETE FROM meta WHERE key=?1",
            [format!("dayclose.manual.{day}")],
        )
        .map_err(db)?;
        return Ok(Next::More);
    }

    // Today's draft, in the evening, when the laptop is quietly on power.
    let hour = c
        .clock
        .tz
        .timestamp_opt(now, 0)
        .single()
        .map_or(0, |d| d.hour());
    let calm = sig.idle_secs.is_some_and(|s| s >= 20 * 60) && (sig.on_ac || sig.battery_pct >= 40);
    if hour >= 18 && calm {
        let st = day_state(conn, &today).map_err(db)?;
        let last_draft = st.as_ref().and_then(|s| s.1);
        let closed = st.as_ref().is_some_and(|s| s.0 == "closed");
        if !closed && last_draft.is_none_or(|t| now - t >= DRAFT_EVERY_SECS) {
            if let Some(ev) = gather(c, &today).map_err(db)? {
                if !up_to_date(conn, vault, &ev).map_err(db)? {
                    let standup = write_day(c, vault, ask, &ev, "Draft", now)?;
                    mark(
                        conn,
                        &today,
                        "open",
                        "draft_at",
                        now,
                        Some(&ev.hash),
                        Some(&standup),
                    )
                    .map_err(db)?;
                    return Ok(Next::More);
                }
            }
        }
    }

    // A closed day whose evidence changed since (a late summary) is rewritten.
    let mut q = conn
        .prepare("SELECT day, closed_at, amended_at FROM days WHERE state='closed' AND day >= ?1 ORDER BY day DESC")
        .map_err(db)?;
    let recent = c.clock.day_key(now - AMEND_WINDOW_DAYS * 86_400);
    let rows: Vec<(String, Option<i64>, Option<i64>)> = q
        .query_map([&recent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(db)?
        .flatten()
        .collect();
    for (day, closed_at, amended_at) in rows {
        if day == today && hour < 18 {
            continue;
        }
        if closed_at.is_some_and(|t| now - t < 1800)
            || amended_at.is_some_and(|t| now - t < AMEND_EVERY_SECS)
        {
            continue;
        }
        if let Some(ev) = gather(c, &day).map_err(db)? {
            if !up_to_date(conn, vault, &ev).map_err(db)? {
                let standup =
                    write_day(c, vault, ask, &ev, &format!("Updated {}", hm(c, now)), now)?;
                mark(
                    conn,
                    &day,
                    "closed",
                    "amended_at",
                    now,
                    Some(&ev.hash),
                    Some(&standup),
                )
                .map_err(db)?;
                return Ok(Next::More);
            }
        }
    }
    Ok(Next::Idle)
}

fn hm(c: &Ctx<'_>, ts: i64) -> String {
    c.clock
        .tz
        .timestamp_opt(ts, 0)
        .single()
        .map_or_else(String::new, |d| d.format("%H:%M").to_string())
}

/// Runs the sweep now instead of at its next turn: the machine woke, unlocked or got its network back.
pub fn poke(conn: &Connection, now: i64) {
    let _ = conn.execute(
        "UPDATE jobs SET next_at=?2, updated_at=?2 WHERE key=?1 AND state='queued' AND next_at>?2",
        params![KEY, now],
    );
}

/// Asks for a day to be closed now (`katniss day close DATE`). The job picks it up on its next turn.
pub fn request(conn: &Connection, day: &str, now: i64) -> rusqlite::Result<()> {
    set_meta(conn, &format!("dayclose.manual.{day}"), &now.to_string())?;
    conn.execute(
        "UPDATE jobs SET next_at=?2, updated_at=?2 WHERE key=?1 AND state='queued'",
        params![KEY, now],
    )?;
    Ok(())
}

/// Queues the permanent job when both the LLM and the vault are enabled; parks it otherwise.
pub fn ensure(conn: &Connection, config: &Config, now: i64) -> rusqlite::Result<()> {
    if config.llm.enabled && config.vault.enabled {
        jobs::enqueue(
            conn,
            &NewJob {
                kind: KIND.into(),
                key: KEY.into(),
                payload: serde_json::json!({}),
                lane: Lane::Llm,
                priority: 1,
                needs: Needs {
                    network: true,
                    ..Needs::default()
                },
                run_at: now,
            },
            now,
        )?;
        conn.execute(
            "UPDATE jobs SET state='queued', attempts=0, next_at=?2, error=NULL, updated_at=?2
             WHERE key=?1 AND state IN ('done','cancelled','dead')",
            params![KEY, now],
        )?;
    } else {
        conn.execute(
            "UPDATE jobs SET state='cancelled', updated_at=?2 WHERE key=?1 AND state='queued'",
            params![KEY, now],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use katniss_core::day::DayClock;
    use serde_json::json;

    // 2026-11-18 14:32 IST
    const T: i64 = 1_794_992_520;
    const DAY: i64 = 86_400;

    struct Fx {
        root: std::path::PathBuf,
        conn: Connection,
        clock: DayClock,
        asked: std::cell::Cell<u32>,
    }

    impl Fx {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("katnissd-dayclose-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let conn = katniss_core::db::open_in_memory().unwrap();
            conn.execute("INSERT INTO projects(id, key, name, created_at) VALUES(1, 'github.com/o/plat', 'plat', 0)", []).unwrap();
            Self {
                root,
                conn,
                clock: DayClock::new(
                    chrono_tz::Asia::Kolkata,
                    chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
                ),
                asked: std::cell::Cell::new(0),
            }
        }

        /// A summarised, settled session on the day of `ts`.
        fn session(&self, id: &str, ts: i64, settled: bool, summary: bool) {
            let s = json!({"title": "Fix fee", "goal": "g", "outcome": "done", "what_changed": ["x"], "decisions": [], "follow_ups": [], "files": [], "tickets": []});
            self.conn.execute(
                "INSERT INTO sessions(id, tool, project_id, started_at, last_at, turns, settled, summary) VALUES(?1, 'claude', 1, ?2, ?2, 3, ?3, ?4)",
                params![id, ts, settled, summary.then(|| s.to_string())],
            ).unwrap();
            self.conn.execute(
                "INSERT INTO events(ts, day, kind, source, source_ref, project_id, payload) VALUES(?1, ?2, 'session', 'claude', ?3, 1, '{}')",
                params![ts, self.clock.day_key(ts), id],
            ).unwrap();
        }

        fn ctx(&self) -> Ctx<'_> {
            Ctx {
                conn: &self.conn,
                clock: &self.clock,
                root: "Katniss",
                daybook_dir: "Daybook",
            }
        }

        fn run(&self, now: i64, sig: Signals, fail: Option<AskError>) -> Result<Next, AskError> {
            let mut fail = fail;
            let mut ask = |_: &str, input: &str, _: &Value| -> Result<Value, AskError> {
                self.asked.set(self.asked.get() + 1);
                if let Some(e) = fail.take() {
                    return Err(e);
                }
                assert!(input.contains("DAY "), "{input}");
                Ok(
                    json!({"summary": [{"text": "Did it.", "refs": ["S1"]}], "projects": [], "decisions": [], "open_loops": [],
                          "standup": {"yesterday": "Y", "today": "T", "blockers": ""}}),
                )
            };
            tick(
                &self.ctx(),
                &Vault::new(&self.root),
                &mut ask,
                now,
                sig,
                &AtomicBool::new(false),
            )
        }

        fn state(&self, day: &str) -> Option<(String, Option<String>)> {
            self.conn
                .query_row("SELECT state, standup FROM days WHERE day=?1", [day], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()
                .unwrap()
        }

        fn daybook(&self, day: &str) -> Option<String> {
            std::fs::read_to_string(self.root.join(format!("Daybook/{}/{day}.md", &day[..4]))).ok()
        }
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const NOON: Signals = Signals {
        idle_secs: None,
        on_ac: true,
        battery_pct: 100,
    };

    #[test]
    fn a_past_day_is_closed_once_with_its_daybook_and_standup_and_never_asked_twice() {
        let fx = Fx::new("close");
        fx.session("claude:a", T, true, true);
        let now = T + DAY;
        assert_eq!(fx.run(now, NOON, None), Ok(Next::More));
        assert_eq!(fx.asked.get(), 1);
        let (state, standup) = fx.state("2026-11-18").unwrap();
        assert_eq!(state, "closed");
        assert_eq!(
            standup.as_deref(),
            Some("**Yesterday:** Y **Today:** T **Blockers:** none")
        );
        let book = fx.daybook("2026-11-18").unwrap();
        assert!(
            book.contains("<!-- katniss:begin daybook -->") && !book.contains("_Draft_"),
            "{book}"
        );
        assert!(book.contains("Did it. ([[Katniss/Sessions/"), "{book}");
        // Nothing left to do; running again asks nothing and writes nothing.
        let before = std::fs::metadata(fx.root.join("Daybook/2026/2026-11-18.md"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(fx.run(now + 60, NOON, None), Ok(Next::Idle));
        assert_eq!(fx.asked.get(), 1);
        assert_eq!(
            std::fs::metadata(fx.root.join("Daybook/2026/2026-11-18.md"))
                .unwrap()
                .modified()
                .unwrap(),
            before
        );
    }

    #[test]
    fn a_day_with_no_evidence_closes_without_a_call_or_a_file() {
        let fx = Fx::new("empty");
        fx.conn.execute("INSERT INTO events(ts, day, kind, source, source_ref, payload) VALUES(?1, '2026-11-18', 'screenshot', 'screenshots', 'a.png', '{}')", [T]).unwrap();
        assert_eq!(fx.run(T + DAY, NOON, None), Ok(Next::More));
        assert_eq!(
            (fx.asked.get(), fx.state("2026-11-18").unwrap().0.as_str()),
            (0, "closed")
        );
        assert!(fx.daybook("2026-11-18").is_none());
    }

    #[test]
    fn a_day_waits_for_unsettled_work_then_closes_after_the_grace_period() {
        let fx = Fx::new("grace");
        fx.session("claude:a", T, false, false);
        let end_of_day = T - 10 * 3600 + DAY; // 04:00 next day: close enough for the test arithmetic below
        let now = end_of_day + 3600;
        assert!(matches!(fx.run(now, NOON, None), Ok(Next::At(_))));
        assert_eq!(fx.asked.get(), 0);
        assert!(fx.state("2026-11-18").is_none());
        // Six hours past the day's end, it closes with what there is.
        assert_eq!(fx.run(end_of_day + 7 * 3600, NOON, None), Ok(Next::More));
        assert_eq!(fx.state("2026-11-18").unwrap().0, "closed");
    }

    #[test]
    fn only_days_from_auto_from_close_on_their_own_older_ones_need_a_request() {
        let fx = Fx::new("autofrom");
        let old = T - 30 * DAY;
        fx.session("claude:old", old, true, true);
        let now = T + DAY;
        assert_eq!(
            fx.run(now, NOON, None),
            Ok(Next::Idle),
            "30 days back is not closed by itself"
        );
        assert_eq!(fx.asked.get(), 0);
        request(&fx.conn, &fx.clock.day_key(old), now).unwrap();
        assert_eq!(fx.run(now, NOON, None), Ok(Next::More));
        assert_eq!(fx.asked.get(), 1);
        assert!(fx.daybook(&fx.clock.day_key(old)).is_some());
        // The request is spent.
        assert_eq!(fx.run(now + 5, NOON, None), Ok(Next::Idle));
    }

    #[test]
    fn a_rate_limited_call_leaves_the_day_open_for_later() {
        let fx = Fx::new("wait");
        fx.session("claude:a", T, true, true);
        let r = fx.run(T + DAY, NOON, Some(AskError::Wait(T + DAY + 3600)));
        assert_eq!(r, Err(AskError::Wait(T + DAY + 3600)));
        assert!(fx.state("2026-11-18").is_none());
        assert!(fx.daybook("2026-11-18").is_none());
        assert_eq!(fx.run(T + DAY + 3600, NOON, None), Ok(Next::More));
        assert_eq!(fx.state("2026-11-18").unwrap().0, "closed");
    }

    #[test]
    fn the_evening_draft_needs_idle_power_and_the_hour_and_is_not_repeated() {
        let fx = Fx::new("draft");
        let evening = T + 4 * 3600 + 28 * 60; // 19:00 IST on 2026-11-18
        fx.session("claude:a", T, true, true);
        let calm = Signals {
            idle_secs: Some(25 * 60),
            on_ac: true,
            battery_pct: 100,
        };
        // Too early in the day, not idle, or low on battery: no draft.
        assert_eq!(fx.run(T, calm, None), Ok(Next::Idle));
        assert_eq!(
            fx.run(
                evening,
                Signals {
                    idle_secs: Some(60),
                    ..calm
                },
                None
            ),
            Ok(Next::Idle)
        );
        assert_eq!(
            fx.run(
                evening,
                Signals {
                    on_ac: false,
                    battery_pct: 30,
                    ..calm
                },
                None
            ),
            Ok(Next::Idle)
        );
        assert_eq!(fx.asked.get(), 0);
        assert_eq!(fx.run(evening, calm, None), Ok(Next::More));
        assert!(fx.daybook("2026-11-18").unwrap().contains("_Draft_"));
        assert_eq!(fx.state("2026-11-18").unwrap().0, "open");
        // The same evidence doesn't ask again.
        assert_eq!(fx.run(evening + 3 * 3600, calm, None), Ok(Next::Idle));
        assert_eq!(fx.asked.get(), 1);
        // The next morning the real close replaces the draft banner.
        assert_eq!(fx.run(T + DAY, NOON, None), Ok(Next::More));
        assert!(!fx.daybook("2026-11-18").unwrap().contains("_Draft_"));
        assert_eq!(fx.state("2026-11-18").unwrap().0, "closed");
    }

    #[test]
    fn a_late_session_amends_a_closed_day_but_not_within_the_first_half_hour() {
        let fx = Fx::new("amend");
        fx.session("claude:a", T, true, true);
        let closed_at = T + DAY;
        assert_eq!(fx.run(closed_at, NOON, None), Ok(Next::More));
        fx.session("claude:b", T + 100, true, true);
        assert_eq!(
            fx.run(closed_at + 600, NOON, None),
            Ok(Next::Idle),
            "settling time after a close"
        );
        assert_eq!(fx.run(closed_at + 1900, NOON, None), Ok(Next::More));
        assert!(fx.daybook("2026-11-18").unwrap().contains("_Updated "));
        // Hourly at most, and not at all once nothing changed.
        fx.session("claude:c", T + 200, true, true);
        assert_eq!(fx.run(closed_at + 2000, NOON, None), Ok(Next::Idle));
        assert_eq!(fx.run(closed_at + 1900 + 3700, NOON, None), Ok(Next::More));
        assert_eq!(
            fx.run(closed_at + 1900 + 3700 + 10, NOON, None),
            Ok(Next::Idle)
        );
    }
}
