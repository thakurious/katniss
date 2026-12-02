//! Her learning's background work (D73, `docs/LEARNING.md` §3): one permanent job, `learn`, that every half hour counts the
//! ledger into lessons (no model), retires what stopped earning its place, writes the day's work patterns as counts, and
//! once a day, in the evening when the machine is open and idle, makes the **one** model call that proposes more lessons.
//! A day is claimed before the call and a day that was claimed is never called twice; a call that never happened (the
//! account was waiting, the machine slept) gives the day back, a call that failed does not (it is not made up).

use std::sync::Arc;

use chrono::{NaiveDate, Timelike};
use katniss_core::day::DayClock;
use katniss_core::jobs::{self, Lane, Needs, NewJob};
use katniss_core::learn;
use katniss_core::proto::Code;
use katniss_llm::{Client, TextCall};
use rusqlite::{params, Connection};
use serde_json::json;

use crate::dayclose::AskError;
use crate::runner::{Handler, Outcome, RunCtx};
use crate::state::{now, Daemon};

pub const KIND: &str = "learn";
pub const KEY: &str = "learn:daily";
const EVERY_SECS: i64 = 1800;
/// The call is made after this hour (local), when the person has been idle this long (or after `LATE`).
const EVENING: u32 = 18;
const LATE: u32 = 22;
const IDLE_SECS: i64 = 300;
/// Patterns are written for the days before today (a finished day's counts don't change), this many back.
const PATTERN_DAYS: i64 = 3;
/// The call reads what happened since the last one, at most this far back.
const LOOKBACK_DAYS: i64 = 14;
pub const PURPOSE: &str = "learn-consolidate";

pub struct LearnHandler {
    pub d: Arc<Daemon>,
    pub client: Client,
}

impl LearnHandler {
    pub fn new(d: Arc<Daemon>) -> Self {
        let client = Client::new(&d.llm(), &d.paths);
        Self { d, client }
    }
}

/// Queues the permanent job (the local steps run whether or not the model is on).
pub fn ensure(conn: &Connection, t: i64) -> rusqlite::Result<()> {
    jobs::enqueue(
        conn,
        &NewJob {
            kind: KIND.into(),
            key: KEY.into(),
            payload: json!({}),
            lane: Lane::Llm,
            priority: 1,
            needs: Needs::default(),
            run_at: t,
        },
        t,
    )?;
    conn.execute(
        "UPDATE jobs SET state='queued', attempts=0, next_at=?2, error=NULL, updated_at=?2
         WHERE key=?1 AND state IN ('done','cancelled','dead')",
        params![KEY, t],
    )?;
    Ok(())
}

impl Handler for LearnHandler {
    fn handles(&self, kind: &str) -> bool {
        kind == KIND
    }

    fn run(&self, _job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        let d = &self.d;
        let conn = katniss_core::db::open(&d.paths.db_file()).map_err(|e| e.to_string())?;
        let t = now();
        local_steps(&conn, &d.clock, t).map_err(|e| e.to_string())?;
        if d.llm().enabled && evening(&d.clock, t, d.idle().idle_for(t)) {
            let day = d.clock.day_key(t);
            let client = self.client.with_cfg(&d.llm());
            let mut ask = |system: &str, input: &str| -> Result<String, AskError> {
                let r = client.stream_text(
                    &conn,
                    &TextCall {
                        purpose: PURPOSE,
                        system,
                        input,
                        effort: "low",
                    },
                    &mut |_| {},
                    ctx.stop,
                    t,
                )?;
                Ok(r.text)
            };
            match run_daily(&conn, &day, t, &mut ask) {
                Ok(Daily::Made { lessons, dropped }) => {
                    eprintln!("katnissd: learning: {lessons} lessons proposed, {dropped} dropped");
                }
                Ok(_) => {}
                Err(AskError::Interrupted) => return Ok(Outcome::Interrupted),
                Err(AskError::Wait(until)) => {
                    return Ok(Outcome::Again(until.clamp(t + 60, t + EVERY_SECS)));
                }
                Err(AskError::Failed(e)) => {
                    eprintln!("katnissd: learning: today's call failed: {e}")
                }
            }
        }
        Ok(Outcome::Again(t + EVERY_SECS))
    }
}

/// After 18:00, once the person has been idle five minutes (or after 22:00 whatever they do).
fn evening(clock: &DayClock, t: i64, idle: Option<i64>) -> bool {
    let hour = chrono::Utc
        .timestamp_opt(t, 0)
        .single()
        .map(|u| u.with_timezone(&clock.tz).hour())
        .unwrap_or(0);
    (EVENING..24).contains(&hour) && (hour >= LATE || idle.is_some_and(|i| i >= IDLE_SECS))
}

use chrono::TimeZone;

/// What needs no model: the day's patterns, the counting of the ledger, the retiring, the pruning. Safe to repeat.
pub fn local_steps(conn: &Connection, clock: &DayClock, t: i64) -> Result<(), learn::Error> {
    let today = clock.day_of(t);
    for back in 1..=PATTERN_DAYS {
        record_patterns(conn, clock, today - chrono::Duration::days(back))?;
    }
    learn::distill(conn, t)?;
    learn::review(conn, t)?;
    learn::prune_events(conn, t)?;
    Ok(())
}

// ---- the daily call ------------------------------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
pub enum Daily {
    /// Not made, and why (already claimed today, or too little to learn from).
    Skipped(&'static str),
    /// Made: how many lessons it made and how many of its items were dropped as unproven.
    Made { lessons: usize, dropped: usize },
    /// Made and failed (kept on the day's row; not made up).
    Failed(String),
}

/// One day's one call. `ask(system, input)` is the model: a test gives it a recorded answer.
pub fn run_daily(
    conn: &Connection,
    day: &str,
    t: i64,
    ask: &mut dyn FnMut(&str, &str) -> Result<String, AskError>,
) -> Result<Daily, AskError> {
    let fail = |e: learn::Error| AskError::Failed(e.to_string());
    if learn::run_claimed(conn, day) {
        return Ok(Daily::Skipped("already made today"));
    }
    let since = learn::last_run_at(conn)
        .unwrap_or(0)
        .max(t - LOOKBACK_DAYS * 86_400);
    let Some(input) = learn::consolidation_input(conn, since).map_err(fail)? else {
        return Ok(Daily::Skipped("too little to learn from"));
    };
    if !learn::claim_run(conn, day, t).map_err(fail)? {
        return Ok(Daily::Skipped("already made today"));
    }
    match ask(learn::CONSOLIDATION_PROMPT, &input) {
        Ok(answer) => match learn::parse_candidates(conn, &answer) {
            Ok((cands, dropped)) => {
                let made = learn::apply_candidates(conn, &cands, t).map_err(fail)?;
                learn::finish_run(conn, day, made.len(), None).map_err(fail)?;
                Ok(Daily::Made {
                    lessons: made.len(),
                    dropped,
                })
            }
            Err(e) => {
                learn::finish_run(conn, day, 0, Some(&e.to_string())).map_err(fail)?;
                Ok(Daily::Failed(e.to_string()))
            }
        },
        // The call never happened: the day is given back.
        Err(e @ (AskError::Wait(_) | AskError::Interrupted)) => {
            learn::release_run(conn, day).map_err(fail)?;
            Err(e)
        }
        Err(AskError::Failed(why)) => {
            learn::finish_run(conn, day, 0, Some(&why)).map_err(fail)?;
            Ok(Daily::Failed(why))
        }
    }
}

/// `learn {action: consolidate}`: the day's call now, if it hasn't been made.
pub fn consolidate_now(d: &Daemon) -> crate::ops::OpResult {
    if !d.llm().enabled {
        return Err((
            Code::Forbidden,
            "the model is switched off in Settings".into(),
        ));
    }
    let conn = katniss_core::db::open(&d.paths.db_file()).map_err(|e| (Code::Io, e.to_string()))?;
    let t = now();
    let day = d.clock.day_key(t);
    local_steps(&conn, &d.clock, t).map_err(|e| (Code::Io, e.to_string()))?;
    let client = Client::new(&d.llm(), &d.paths);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut ask = |system: &str, input: &str| -> Result<String, AskError> {
        let r = client.stream_text(
            &conn,
            &TextCall {
                purpose: PURPOSE,
                system,
                input,
                effort: "low",
            },
            &mut |_| {},
            &stop,
            t,
        )?;
        Ok(r.text)
    };
    match run_daily(&conn, &day, t, &mut ask) {
        Ok(Daily::Made { lessons, dropped }) => Ok(json!({
            "made": lessons, "dropped": dropped, "calls": 1,
            "said": if lessons == 0 { "I looked back and found nothing new.".to_string() }
                    else { format!("I found {lessons} new things about how you work.") }})),
        Ok(Daily::Skipped(why)) => Ok(json!({"made": 0, "calls": 0, "skipped": why,
            "said": format!("I didn't look back: {why}.")})),
        Ok(Daily::Failed(why)) => Err((Code::NotReady, format!("the look-back failed: {why}"))),
        Err(AskError::Wait(_)) => Err((
            Code::NotReady,
            "the account is waiting; try again later".into(),
        )),
        Err(AskError::Interrupted) => Err((Code::Cancelled, "interrupted".into())),
        Err(AskError::Failed(e)) => Err((Code::NotReady, e)),
    }
}

// ---- work patterns (counts only) -----------------------------------------------------------------------------------

/// The part of the day a timestamp is in, by the person's local hour (the day starts at `starts_at`).
fn bucket(clock: &DayClock, start: i64, ts: i64) -> &'static str {
    let hour = (clock.starts_at.hour() as i64 + (ts - start) / 3600).rem_euclid(24);
    match hour {
        5..=11 => "morning",
        12..=17 => "afternoon",
        18..=22 => "evening",
        _ => "night",
    }
}

/// Writes one finished day's work as counts: when the person committed and which tool their sessions used, per project,
/// and how long each app had focus. Ids, app classes and numbers only (never a title, a subject or a path); one event per
/// `(day, capability, outcome)`, so running again writes nothing.
pub fn record_patterns(
    conn: &Connection,
    clock: &DayClock,
    day: NaiveDate,
) -> Result<(), learn::Error> {
    let (start, end) = clock.bounds(day);
    let key = day.format("%Y-%m-%d").to_string();
    let put = |capability: &str, outcome: &str, n: i64| -> Result<(), learn::Error> {
        let e = learn::NewEvent::person("pattern", &format!("day:{key}"), start)
            .capability(capability)
            .outcome(outcome)
            .context(json!({"n": n, "day": key}))
            .dedupe(&format!("pattern:{key}:{capability}:{outcome}"));
        learn::record(conn, &e)?;
        Ok(())
    };
    // Commits by project and part of the day.
    let mut counts: std::collections::BTreeMap<(String, &'static str), i64> = Default::default();
    let mut st = conn.prepare(
        "SELECT COALESCE(p.key, ''), c.ts FROM commits c LEFT JOIN projects p ON p.id = c.project_id
         WHERE c.ts >= ?1 AND c.ts < ?2 AND COALESCE(p.excluded, 0) = 0",
    )?;
    for r in st.query_map([start, end], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (project, ts) = r?;
        *counts
            .entry((project, bucket(clock, start, ts)))
            .or_default() += 1;
    }
    for ((project, part), n) in counts {
        put(&project, part, n)?;
    }
    // Sessions by project and tool.
    let mut st = conn.prepare(
        "SELECT COALESCE(p.key, ''), s.tool, COUNT(*) FROM sessions s LEFT JOIN projects p ON p.id = s.project_id
         WHERE s.started_at >= ?1 AND s.started_at < ?2 AND COALESCE(p.excluded, 0) = 0 GROUP BY 1, 2",
    )?;
    let rows = st
        .query_map([start, end], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (project, tool, n) in rows {
        put(&project, &format!("tool:{tool}"), n)?;
    }
    // Focus per app, in minutes (apps with ten minutes or more).
    let mut st = conn.prepare(
        "SELECT app, SUM(MIN(end, ?2) - MAX(start, ?1)) FROM window_spans
         WHERE start < ?2 AND end > ?1 AND idle = 0 AND app IS NOT NULL AND app != '' GROUP BY app",
    )?;
    let rows = st
        .query_map([start, end], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (app, secs) in rows {
        if secs >= 600 {
            put("", &format!("focus:{}", app.to_lowercase()), secs / 60)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;

    const T0: i64 = 1_790_000_000;

    fn clock() -> DayClock {
        DayClock::new(
            chrono_tz::Asia::Kolkata,
            NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        )
    }

    fn ledger(c: &Connection) -> Vec<i64> {
        (0..6)
            .map(|i| {
                learn::record(
                    c,
                    &learn::NewEvent::person("edited", &format!("pending:{i}"), T0 + i)
                        .capability("jira:create")
                        .outcome("points=3")
                        .detail("points: 5 → 3")
                        .dedupe(&format!("d{i}")),
                )
                .unwrap()
                .unwrap()
            })
            .collect()
    }

    #[test]
    fn a_recorded_answer_makes_the_lessons_and_the_same_day_makes_no_second_call() {
        let c = katniss_core::db::open_in_memory().unwrap();
        let mut calls = 0;
        let mut quiet = |_: &str, _: &str| -> Result<String, AskError> {
            calls += 1;
            Ok("[]".into())
        };
        assert_eq!(
            run_daily(&c, "2026-12-02", T0, &mut quiet).unwrap(),
            Daily::Skipped("too little to learn from")
        );
        assert_eq!(calls, 0, "nothing to learn from, no call and no day spent");
        assert!(!learn::run_claimed(&c, "2026-12-02"));
        let ids = ledger(&c);
        let answer = format!(
            "[{{\"kind\":\"default\",\"text\":\"New tickets get 3 points.\",\"scope\":\"capability:jira:create\",\"evidence\":[{},{}],\"risk\":\"low\"}},\
              {{\"kind\":\"style\",\"text\":\"Invented.\",\"scope\":\"global\",\"evidence\":[9999]}}]",
            ids[0], ids[1]
        );
        let mut calls = 0;
        let mut ask = |system: &str, input: &str| -> Result<String, AskError> {
            calls += 1;
            assert!(system.contains("looking back") && input.contains("points: 5"));
            Ok(answer.clone())
        };
        assert_eq!(
            run_daily(&c, "2026-12-02", T0 + 10, &mut ask).unwrap(),
            Daily::Made {
                lessons: 1,
                dropped: 1
            }
        );
        assert_eq!(
            run_daily(&c, "2026-12-02", T0 + 20, &mut ask).unwrap(),
            Daily::Skipped("already made today"),
            "a day's call is made once"
        );
        assert_eq!(calls, 1);
        let l = learn::list(&c, "active", None).unwrap();
        assert_eq!((l.len(), l[0].source.as_str()), (1, "consolidated"));
        // A call that never happened gives the day back; one that failed does not.
        let c2 = katniss_core::db::open_in_memory().unwrap();
        ledger(&c2);
        let mut waits =
            |_: &str, _: &str| -> Result<String, AskError> { Err(AskError::Wait(T0 + 600)) };
        assert!(matches!(
            run_daily(&c2, "2026-12-03", T0, &mut waits),
            Err(AskError::Wait(_))
        ));
        assert!(!learn::run_claimed(&c2, "2026-12-03"), "given back");
        let mut broken =
            |_: &str, _: &str| -> Result<String, AskError> { Err(AskError::Failed("boom".into())) };
        assert_eq!(
            run_daily(&c2, "2026-12-03", T0, &mut broken).unwrap(),
            Daily::Failed("boom".into())
        );
        assert!(
            learn::run_claimed(&c2, "2026-12-03"),
            "a failed day is not made up"
        );
    }

    #[test]
    fn a_finished_days_work_is_written_as_counts_only_and_only_once() {
        let c = katniss_core::db::open_in_memory().unwrap();
        c.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
        c.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(2,'github.com/o/secret','secret',1,0)", []).unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
        let (start, _) = clock().bounds(day);
        for (i, off) in [5 * 3600, 6 * 3600, 12 * 3600].iter().enumerate() {
            c.execute(
                "INSERT INTO commits(sha, project_id, ts, subject) VALUES(?1, 1, ?2, 'SECRET subject with a password')",
                params![format!("s{i}"), start + off],
            )
            .unwrap();
        }
        c.execute(
            "INSERT INTO commits(sha, project_id, ts, subject) VALUES('x', 2, ?1, 'hidden')",
            [start + 5 * 3600],
        )
        .unwrap();
        c.execute(
            "INSERT INTO window_spans(start, end, app, project_id, idle) VALUES(?1, ?2, 'Firefox', 1, 0)",
            params![start + 3600, start + 3600 + 1800],
        )
        .unwrap();
        c.execute(
            "INSERT INTO window_spans(start, end, app, project_id, idle) VALUES(?1, ?2, 'signal', 1, 0)",
            params![start + 7200, start + 7260],
        )
        .unwrap();
        record_patterns(&c, &clock(), day).unwrap();
        record_patterns(&c, &clock(), day).unwrap();
        let rows: Vec<(String, String, String, String)> = c
            .prepare("SELECT capability, outcome, context, detail FROM learn_events WHERE kind='pattern' ORDER BY capability, outcome")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let outcomes: Vec<String> = rows.iter().map(|r| format!("{}|{}", r.0, r.1)).collect();
        assert_eq!(
            outcomes,
            vec![
                "|focus:firefox",
                "github.com/o/ledger|afternoon",
                "github.com/o/ledger|morning"
            ],
            "excluded projects, short spans and the second run write nothing: {rows:?}"
        );
        assert!(
            rows.iter()
                .all(|r| r.3.is_empty() && !r.2.contains("SECRET")),
            "counts, never text"
        );
        assert!(rows[2].2.contains("\"n\":2"));
    }

    #[test]
    fn the_call_waits_for_the_evening_and_an_idle_machine() {
        let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
        let (start, _) = clock().bounds(day);
        let at = |h: i64| start + (h - 4) * 3600;
        assert!(!evening(&clock(), at(14), Some(3600)), "afternoon: no");
        assert!(!evening(&clock(), at(19), Some(10)), "evening but busy: no");
        assert!(
            evening(&clock(), at(19), Some(600)),
            "evening and idle: yes"
        );
        assert!(evening(&clock(), at(22) + 60, None), "late: yes");
    }
}
