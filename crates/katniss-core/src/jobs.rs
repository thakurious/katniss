//! The job queue (PLAN §1.4). Jobs are rows; the runner claims one at a time per lane when its
//! conditions hold. Every job is idempotent, so a job interrupted by a crash or a suspend simply runs
//! again.

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

/// Wait before retry `n` (1-based); after the last one the job is `dead`.
pub const BACKOFF_SECS: [i64; 4] = [30, 120, 600, 3600];
/// Claims allowed before a job is dead: the first run plus one per backoff step.
pub const MAX_ATTEMPTS: i64 = BACKOFF_SECS.len() as i64 + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lane {
    /// LLM calls (concurrency 3 Haiku / 1 Sonnet, decided by the runner).
    Llm,
    /// Transcription, embedding batches (concurrency 1).
    Cpu,
    /// Collectors, vault writes.
    Io,
}

impl Lane {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Llm => "llm",
            Self::Cpu => "cpu",
            Self::Io => "io",
        }
    }
}

/// What a job needs before it may start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Needs {
    pub network: bool,
    /// On AC, or on battery at or above this percentage.
    pub ac_or_battery_pct: Option<u8>,
    pub idle: bool,
    #[serde(alias = "trowel")] // jobs queued before the rename (D47)
    pub panel: bool,
}

/// The machine's state as the scheduler last saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conditions {
    pub online: bool,
    pub on_ac: bool,
    pub battery_pct: u8,
    pub idle: bool,
    pub panel: bool,
}

impl Needs {
    pub fn met_by(&self, c: &Conditions) -> bool {
        (!self.network || c.online)
            && self
                .ac_or_battery_pct
                .is_none_or(|pct| c.on_ac || c.battery_pct >= pct)
            && (!self.idle || c.idle)
            && (!self.panel || c.panel)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewJob {
    pub kind: String,
    /// Deduplication key, e.g. `summarize-session:claude:<uuid>:<upto>`.
    pub key: String,
    pub payload: serde_json::Value,
    pub lane: Lane,
    pub priority: i64,
    pub needs: Needs,
    /// Earliest start.
    pub run_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub key: String,
    pub payload: serde_json::Value,
    pub lane: String,
    pub state: String,
    pub priority: i64,
    pub attempts: i64,
    pub next_at: i64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enqueued {
    Created(i64),
    /// A job with this key already exists (in any state); nothing changed.
    Exists(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// Queued again at this time.
    Retry(i64),
    /// Out of attempts; an Inbox item was posted.
    Dead,
}

const COLS: &str = "id, kind, key, payload, lane, state, priority, attempts, next_at, error";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
    let payload: String = r.get(3)?;
    Ok(Job {
        id: r.get(0)?,
        kind: r.get(1)?,
        key: r.get(2)?,
        payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
        lane: r.get(4)?,
        state: r.get(5)?,
        priority: r.get(6)?,
        attempts: r.get(7)?,
        next_at: r.get(8)?,
        error: r.get(9)?,
    })
}

pub fn enqueue(conn: &Connection, job: &NewJob, now: i64) -> rusqlite::Result<Enqueued> {
    let needs = serde_json::to_string(&job.needs).expect("needs serialize");
    let inserted = conn.execute(
        "INSERT INTO jobs(kind, key, payload, lane, state, priority, attempts, next_at, needs, created_at, updated_at)
         VALUES(?1, ?2, ?3, ?4, 'queued', ?5, 0, ?6, ?7, ?8, ?8)
         ON CONFLICT(key) DO NOTHING",
        params![
            job.kind,
            job.key,
            job.payload.to_string(),
            job.lane.as_str(),
            job.priority,
            job.run_at,
            needs,
            now
        ],
    )?;
    let id = conn.query_row("SELECT id FROM jobs WHERE key=?1", [&job.key], |r| r.get(0))?;
    Ok(if inserted == 1 {
        Enqueued::Created(id)
    } else {
        Enqueued::Exists(id)
    })
}

/// Claims the most urgent ready job in `lane` whose needs `c` meets, marking it `running`.
pub fn claim(
    conn: &mut Connection,
    lane: Lane,
    c: &Conditions,
    now: i64,
) -> rusqlite::Result<Option<Job>> {
    claim_where(conn, lane, c, now, &|_| true)
}

/// [`claim`], but only jobs whose `kind` the caller can run (a job nobody handles stays queued).
pub fn claim_where(
    conn: &mut Connection,
    lane: Lane,
    c: &Conditions,
    now: i64,
    handles: &dyn Fn(&str) -> bool,
) -> rusqlite::Result<Option<Job>> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let picked = {
        let mut stmt = tx.prepare(
            "SELECT id, needs, kind FROM jobs WHERE state='queued' AND lane=?1 AND next_at<=?2
             ORDER BY priority DESC, next_at, id",
        )?;
        let mut rows = stmt.query(params![lane.as_str(), now])?;
        let mut picked = None;
        while let Some(r) = rows.next()? {
            let kind: String = r.get(2)?;
            if !handles(&kind) {
                continue;
            }
            let needs: String = r.get(1)?;
            // An unreadable `needs` is treated as no needs rather than a job stuck forever.
            let needs: Needs = serde_json::from_str(&needs).unwrap_or_default();
            if needs.met_by(c) {
                picked = Some(r.get::<_, i64>(0)?);
                break;
            }
        }
        picked
    };
    let Some(id) = picked else {
        return Ok(None);
    };
    tx.execute(
        "UPDATE jobs SET state='running', attempts=attempts+1, updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    let job = tx.query_row(&format!("SELECT {COLS} FROM jobs WHERE id=?1"), [id], row)?;
    tx.commit()?;
    Ok(Some(job))
}

pub fn complete(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE jobs SET state='done', error=NULL, updated_at=?2 WHERE id=?1 AND state='running'",
        params![id, now],
    )?;
    Ok(())
}

/// Records a failure: queued again after the backoff, or `dead` with an Inbox item.
pub fn fail(conn: &Connection, id: i64, error: &str, now: i64) -> rusqlite::Result<Failed> {
    let (attempts, kind, key): (i64, String, String) = conn.query_row(
        "SELECT attempts, kind, key FROM jobs WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if attempts >= MAX_ATTEMPTS {
        conn.execute(
            "UPDATE jobs SET state='dead', error=?2, updated_at=?3 WHERE id=?1",
            params![id, error, now],
        )?;
        post_dead(conn, &kind, &key, error, now)?;
        return Ok(Failed::Dead);
    }
    let step = usize::try_from(attempts.max(1) - 1).unwrap_or(0);
    let at = now + BACKOFF_SECS[step.min(BACKOFF_SECS.len() - 1)];
    conn.execute(
        "UPDATE jobs SET state='queued', next_at=?2, error=?3, updated_at=?4 WHERE id=?1",
        params![id, at, error, now],
    )?;
    Ok(Failed::Retry(at))
}

fn post_dead(
    conn: &Connection,
    kind: &str,
    key: &str,
    error: &str,
    now: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO inbox(kind, key, title, body, actions, state, created_at)
         VALUES('job_dead', ?1, ?2, ?3, '[\"retry\",\"dismiss\"]', 'open', ?4)
         ON CONFLICT(key) DO UPDATE SET body=excluded.body, state='open', created_at=excluded.created_at,
           resolved_at=NULL",
        params![
            format!("job:{key}"),
            format!("Job failed {MAX_ATTEMPTS} times: {kind}"),
            error,
            now
        ],
    )?;
    Ok(())
}

/// A recurring job finished its run: queue it again at `at` with fresh attempts (collectors use one
/// row each, forever, instead of a new row per run).
pub fn reschedule(conn: &Connection, id: i64, at: i64, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE jobs SET state='queued', attempts=0, next_at=?2, error=NULL, updated_at=?3
         WHERE id=?1 AND state='running'",
        params![id, at, now],
    )?;
    Ok(())
}

/// Puts a running job back without counting the attempt (aborted for suspend, §1.4).
pub fn release(conn: &Connection, id: i64, at: i64, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE jobs SET state='queued', attempts=max(attempts-1, 0), next_at=?2, updated_at=?3
         WHERE id=?1 AND state='running'",
        params![id, at, now],
    )?;
    Ok(())
}

/// At daemon start: jobs left `running` by a crash are queued again (their attempt still counts, so a
/// job that crashes the daemon every time ends up `dead` instead of looping). Returns how many.
pub fn recover(conn: &Connection, now: i64) -> rusqlite::Result<usize> {
    let ids: Vec<i64> = {
        let mut s = conn.prepare("SELECT id FROM jobs WHERE state='running'")?;
        let ids = s.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        ids
    };
    for &id in &ids {
        fail(conn, id, "interrupted (daemon stopped while running)", now)?;
        // Recovery runs it again right away rather than after the backoff.
        conn.execute(
            "UPDATE jobs SET next_at=?2 WHERE id=?1 AND state='queued'",
            params![id, now],
        )?;
    }
    Ok(ids.len())
}

/// `katniss jobs retry`: a failed, dead or cancelled job runs again with fresh attempts.
pub fn retry(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE jobs SET state='queued', attempts=0, next_at=?2, updated_at=?2
         WHERE id=?1 AND state IN ('failed','dead','cancelled')",
        params![id, now],
    )?;
    if n == 1 {
        conn.execute(
            "UPDATE inbox SET state='done', resolved_at=?2
             WHERE key=(SELECT 'job:' || key FROM jobs WHERE id=?1) AND state='open'",
            params![id, now],
        )?;
    }
    Ok(n == 1)
}

/// `katniss jobs cancel`: only a queued job can be cancelled.
pub fn cancel(conn: &Connection, id: i64, now: i64) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE jobs SET state='cancelled', updated_at=?2 WHERE id=?1 AND state='queued'",
        params![id, now],
    )?;
    Ok(n == 1)
}

pub fn get(conn: &Connection, id: i64) -> rusqlite::Result<Option<Job>> {
    conn.query_row(&format!("SELECT {COLS} FROM jobs WHERE id=?1"), [id], row)
        .optional()
}

/// Jobs in `states` (all when empty), newest first.
pub fn list(conn: &Connection, states: &[&str], limit: i64) -> rusqlite::Result<Vec<Job>> {
    let filter = if states.is_empty() {
        String::new()
    } else {
        let quoted: Vec<String> = states
            .iter()
            .filter(|s| s.bytes().all(|c| c.is_ascii_lowercase()))
            .map(|s| format!("'{s}'"))
            .collect();
        format!("WHERE state IN ({})", quoted.join(","))
    };
    let mut s = conn.prepare(&format!(
        "SELECT {COLS} FROM jobs {filter} ORDER BY updated_at DESC, id DESC LIMIT ?1"
    ))?;
    let jobs = s.query_map([limit], row)?.collect::<Result<_, _>>()?;
    Ok(jobs)
}

/// Queued and running jobs per lane, for `status`.
pub fn depth(conn: &Connection) -> rusqlite::Result<Vec<(String, String, i64)>> {
    let mut s = conn.prepare(
        "SELECT lane, state, count(*) FROM jobs WHERE state IN ('queued','running')
         GROUP BY lane, state ORDER BY lane, state",
    )?;
    let rows = s
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    const ANY: Conditions = Conditions {
        online: true,
        on_ac: true,
        battery_pct: 100,
        idle: true,
        panel: true,
    };

    fn job(key: &str) -> NewJob {
        NewJob {
            kind: "test".into(),
            key: key.into(),
            payload: serde_json::json!({"k": key}),
            lane: Lane::Llm,
            priority: 0,
            needs: Needs::default(),
            run_at: 0,
        }
    }

    #[test]
    fn same_key_is_enqueued_once() {
        let conn = db::open_in_memory().unwrap();
        let a = enqueue(&conn, &job("k1"), 10).unwrap();
        let b = enqueue(&conn, &job("k1"), 20).unwrap();
        let Enqueued::Created(id) = a else {
            panic!("{a:?}")
        };
        assert_eq!(b, Enqueued::Exists(id));
        let n: i64 = conn
            .query_row("SELECT count(*) FROM jobs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn claim_respects_lane_time_priority_and_marks_running() {
        let mut conn = db::open_in_memory().unwrap();
        enqueue(
            &conn,
            &NewJob {
                lane: Lane::Io,
                ..job("io")
            },
            0,
        )
        .unwrap();
        enqueue(
            &conn,
            &NewJob {
                run_at: 500,
                priority: 9,
                ..job("later")
            },
            0,
        )
        .unwrap();
        enqueue(&conn, &job("low"), 0).unwrap();
        enqueue(
            &conn,
            &NewJob {
                priority: 5,
                ..job("high")
            },
            0,
        )
        .unwrap();

        let j = claim(&mut conn, Lane::Llm, &ANY, 100).unwrap().unwrap();
        assert_eq!(
            (j.key.as_str(), j.state.as_str(), j.attempts),
            ("high", "running", 1)
        );
        assert_eq!(
            claim(&mut conn, Lane::Llm, &ANY, 100).unwrap().unwrap().key,
            "low"
        );
        assert!(
            claim(&mut conn, Lane::Llm, &ANY, 100).unwrap().is_none(),
            "'later' isn't due"
        );
        assert_eq!(
            claim(&mut conn, Lane::Llm, &ANY, 500).unwrap().unwrap().key,
            "later"
        );
        assert_eq!(
            claim(&mut conn, Lane::Io, &ANY, 0).unwrap().unwrap().key,
            "io"
        );
    }

    #[test]
    fn conditions_gate_claims_and_unmet_jobs_dont_block_others() {
        let mut conn = db::open_in_memory().unwrap();
        let transcribe = NewJob {
            priority: 9,
            lane: Lane::Cpu,
            needs: Needs {
                ac_or_battery_pct: Some(50),
                ..Needs::default()
            },
            ..job("transcribe")
        };
        let embed = NewJob {
            lane: Lane::Cpu,
            needs: Needs {
                panel: true,
                ..Needs::default()
            },
            ..job("embed")
        };
        enqueue(&conn, &transcribe, 0).unwrap();
        enqueue(&conn, &embed, 0).unwrap();
        let low_battery = Conditions {
            on_ac: false,
            battery_pct: 30,
            panel: false,
            ..ANY
        };
        assert!(claim(&mut conn, Lane::Cpu, &low_battery, 0)
            .unwrap()
            .is_none());
        let with_panel = Conditions {
            panel: true,
            ..low_battery
        };
        assert_eq!(
            claim(&mut conn, Lane::Cpu, &with_panel, 0)
                .unwrap()
                .unwrap()
                .key,
            "embed"
        );
        let charged = Conditions {
            battery_pct: 50,
            ..low_battery
        };
        assert_eq!(
            claim(&mut conn, Lane::Cpu, &charged, 0)
                .unwrap()
                .unwrap()
                .key,
            "transcribe"
        );

        let n = Needs {
            network: true,
            idle: true,
            ..Needs::default()
        };
        assert!(!n.met_by(&Conditions {
            online: false,
            ..ANY
        }));
        assert!(!n.met_by(&Conditions { idle: false, ..ANY }));
        assert!(n.met_by(&ANY));
    }

    #[test]
    fn failures_back_off_then_die_with_an_inbox_item() {
        let mut conn = db::open_in_memory().unwrap();
        enqueue(&conn, &job("flaky"), 0).unwrap();
        let mut now = 0;
        for wait in BACKOFF_SECS {
            let j = claim(&mut conn, Lane::Llm, &ANY, now).unwrap().unwrap();
            assert_eq!(
                fail(&conn, j.id, "boom", now).unwrap(),
                Failed::Retry(now + wait)
            );
            assert!(claim(&mut conn, Lane::Llm, &ANY, now + wait - 1)
                .unwrap()
                .is_none());
            now += wait;
        }
        let j = claim(&mut conn, Lane::Llm, &ANY, now).unwrap().unwrap();
        assert_eq!(j.attempts, MAX_ATTEMPTS);
        assert_eq!(fail(&conn, j.id, "boom", now).unwrap(), Failed::Dead);
        assert_eq!(get(&conn, j.id).unwrap().unwrap().state, "dead");
        let (title, state): (String, String) = conn
            .query_row(
                "SELECT title, state FROM inbox WHERE key='job:flaky'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(title.contains("test"));
        assert_eq!(state, "open");

        assert!(retry(&conn, j.id, now).unwrap());
        let j = get(&conn, j.id).unwrap().unwrap();
        assert_eq!((j.state.as_str(), j.attempts), ("queued", 0));
        let state: String = conn
            .query_row("SELECT state FROM inbox WHERE key='job:flaky'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(state, "done");
    }

    #[test]
    fn release_does_not_count_the_attempt_and_cancel_only_hits_queued() {
        let mut conn = db::open_in_memory().unwrap();
        enqueue(&conn, &job("a"), 0).unwrap();
        let j = claim(&mut conn, Lane::Llm, &ANY, 0).unwrap().unwrap();
        assert!(!cancel(&conn, j.id, 0).unwrap(), "running");
        release(&conn, j.id, 5, 0).unwrap();
        let j = get(&conn, j.id).unwrap().unwrap();
        assert_eq!((j.state.as_str(), j.attempts, j.next_at), ("queued", 0, 5));
        assert!(cancel(&conn, j.id, 0).unwrap());
        assert!(claim(&mut conn, Lane::Llm, &ANY, 10).unwrap().is_none());
        complete(&conn, j.id, 0).unwrap();
        assert_eq!(
            get(&conn, j.id).unwrap().unwrap().state,
            "cancelled",
            "complete needs running"
        );
    }

    /// Run by `crash_mid_job_is_requeued` in a child process: claims a job, then dies like kill -9.
    #[test]
    #[ignore = "child half of crash_mid_job_is_requeued"]
    fn crash_child() {
        let Some(path) = std::env::var_os("KATNISS_CRASH_DB") else {
            return;
        };
        let mut conn = db::open(std::path::Path::new(&path)).unwrap();
        let j = claim(&mut conn, Lane::Llm, &ANY, 100).unwrap().unwrap();
        assert_eq!(j.state, "running");
        // SIGKILL, not abort(): it is what kill -9 does, and it leaves no core dump (abort's set off a desktop
        // "Process crashed" notice on every test run).
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &std::process::id().to_string()])
            .status();
        std::thread::sleep(std::time::Duration::from_secs(30));
        unreachable!("SIGKILL did not land");
    }

    #[test]
    fn crash_mid_job_is_requeued() {
        let dir = std::env::temp_dir().join(format!("katniss-crash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("katniss.sqlite");
        {
            let conn = db::open(&path).unwrap();
            enqueue(&conn, &job("survivor"), 0).unwrap();
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "jobs::tests::crash_child",
                "--test-threads=1",
            ])
            .env("KATNISS_CRASH_DB", &path)
            .output()
            .unwrap()
            .status;
        assert!(!status.success(), "child must die mid-job");

        let mut conn = db::open(&path).unwrap();
        let j = list(&conn, &["running"], 10).unwrap();
        assert_eq!(j.len(), 1, "the crash left the job running");
        assert_eq!(recover(&conn, 200).unwrap(), 1);
        let j = claim(&mut conn, Lane::Llm, &ANY, 200).unwrap().unwrap();
        assert_eq!((j.key.as_str(), j.attempts), ("survivor", 2));
        assert_eq!(
            j.error.as_deref(),
            Some("interrupted (daemon stopped while running)")
        );
        complete(&conn, j.id, 201).unwrap();
        assert_eq!(recover(&conn, 300).unwrap(), 0, "recovery is idempotent");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn depth_counts_queued_and_running_per_lane() {
        let mut conn = db::open_in_memory().unwrap();
        enqueue(&conn, &job("a"), 0).unwrap();
        enqueue(&conn, &job("b"), 0).unwrap();
        claim(&mut conn, Lane::Llm, &ANY, 0).unwrap();
        assert_eq!(
            depth(&conn).unwrap(),
            vec![
                ("llm".into(), "queued".into(), 1),
                ("llm".into(), "running".into(), 1)
            ]
        );
    }
}
