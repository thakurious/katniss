//! The job runner (PLAN §1.4): one lane each for LLM, CPU and I/O work, jobs claimed when their
//! `needs` hold (network, AC or battery level, idle), nothing started while the machine is going to
//! sleep, and a job interrupted by sleep put back without costing an attempt. Crash recovery is
//! `jobs::recover` at start.
//!
//! The first job kind is `collect` (A2): one permanent row per collector that reschedules itself
//! after each run, so waking from sleep finds every overdue collector due and catches up at once.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use katniss_collect::SOURCES;
use katniss_core::jobs::{self, Conditions, Lane, Needs, NewJob};
use rusqlite::Connection;
use serde_json::json;
use tokio::sync::Notify;

use crate::state::{now, Daemon, SysEvent};

/// Running jobs allowed per lane (§1.4). The LLM lane's Haiku/Sonnet split arrives with A3.
pub fn lane_capacity(lane: Lane) -> usize {
    match lane {
        Lane::Llm => 3,
        Lane::Cpu | Lane::Io => 1,
    }
}

const LANES: [Lane; 3] = [Lane::Io, Lane::Cpu, Lane::Llm];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// A recurring job: run again at this time.
    Again(i64),
    /// The handler stopped early because the machine is going to sleep; run again after waking.
    Interrupted,
}

/// What a job handler is told besides the job.
pub struct RunCtx<'a> {
    /// True once sleep is near: finish the current unit of work and return `Interrupted`.
    pub stop: &'a AtomicBool,
}

pub trait Handler: Send + Sync + 'static {
    /// Whether this handler runs jobs of `kind`; others stay queued for whoever does (A3 adds LLM kinds).
    fn handles(&self, _kind: &str) -> bool {
        true
    }
    fn run(&self, job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String>;
}

/// The machine state the runner consults before claiming: conditions, and whether sleep is near.
pub type Env = Arc<dyn Fn() -> (Conditions, bool) + Send + Sync>;

pub struct Runner<H: Handler> {
    db: Arc<Mutex<Connection>>,
    handler: Arc<H>,
    env: Env,
    pub stop: Arc<AtomicBool>,
    running: Arc<Mutex<HashMap<&'static str, usize>>>,
    /// Woken when a job ends, so the next one starts without waiting for the timer.
    pub wake: Arc<Notify>,
    /// Held for the whole of a `tick`, so a stop can wait out a claim that is in flight.
    tick_lock: Arc<Mutex<()>>,
}

impl<H: Handler> Runner<H> {
    pub fn new(db: Arc<Mutex<Connection>>, handler: Arc<H>, env: Env) -> Self {
        Self {
            db,
            handler,
            env,
            stop: Arc::new(AtomicBool::new(false)),
            running: Arc::new(Mutex::new(HashMap::new())),
            wake: Arc::new(Notify::new()),
            tick_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn running(&self, lane: Lane) -> usize {
        *self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(lane.as_str())
            .unwrap_or(&0)
    }

    /// Claims and starts every job that may start now. Returns the threads started (tests join them).
    pub fn tick(&self) -> Vec<JoinHandle<()>> {
        let _tick = self.tick_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (cond, sleeping) = (self.env)();
        let mut started = Vec::new();
        // `stop` is set for sleep and for shutdown: either way nothing new starts.
        if sleeping || self.stop.load(Ordering::Relaxed) {
            return started;
        }
        for lane in LANES {
            while self.running(lane) < lane_capacity(lane) {
                let claimed = {
                    let mut db = self.db.lock().unwrap_or_else(|e| e.into_inner());
                    jobs::claim_where(&mut db, lane, &cond, now(), &|k| self.handler.handles(k))
                };
                match claimed {
                    Ok(Some(job)) => started.push(self.start(lane, job)),
                    Ok(None) => break,
                    Err(e) => {
                        eprintln!("katnissd: claiming a {} job failed: {e}", lane.as_str());
                        break;
                    }
                }
            }
        }
        started
    }

    fn start(&self, lane: Lane, job: jobs::Job) -> JoinHandle<()> {
        *self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(lane.as_str())
            .or_insert(0) += 1;
        let (db, handler, stop, running, wake) = (
            self.db.clone(),
            self.handler.clone(),
            self.stop.clone(),
            self.running.clone(),
            self.wake.clone(),
        );
        std::thread::Builder::new()
            .name(format!("katniss-{}-{}", lane.as_str(), job.id))
            .spawn(move || {
                let ctx = RunCtx { stop: &stop };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handler.run(&job, &ctx)
                }))
                .unwrap_or_else(|_| Err("the job handler panicked".into()));
                {
                    let db = db.lock().unwrap_or_else(|e| e.into_inner());
                    let t = now();
                    let applied = match result {
                        Ok(Outcome::Done) => jobs::complete(&db, job.id, t),
                        Ok(Outcome::Again(at)) => jobs::reschedule(&db, job.id, at, t),
                        Ok(Outcome::Interrupted) => jobs::release(&db, job.id, t, t),
                        Err(e) => {
                            eprintln!("katnissd: job {} ({}) failed: {e}", job.id, job.key);
                            jobs::fail(&db, job.id, &e, t).map(drop)
                        }
                    };
                    if let Err(e) = applied {
                        eprintln!("katnissd: recording job {} failed: {e}", job.id);
                    }
                }
                *running
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .entry(lane.as_str())
                    .or_insert(1) -= 1;
                wake.notify_one();
            })
            .expect("spawn job thread")
    }
}

// ---- the `collect` job kind

pub struct CollectHandler {
    pub d: Arc<Daemon>,
}

impl Handler for CollectHandler {
    fn handles(&self, kind: &str) -> bool {
        kind == "collect"
    }

    fn run(&self, job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        let name = job.payload["source"].as_str().unwrap_or_default();
        let src =
            katniss_collect::source(name).ok_or_else(|| format!("no collector named {name:?}"))?;
        let d = &self.d;
        if !(src.enabled)(&d.config) {
            // Disabled since the job was queued: park it; enabling it and restarting re-queues it.
            return Ok(Outcome::Done);
        }
        if ctx.stop.load(Ordering::Relaxed) {
            return Ok(Outcome::Interrupted);
        }
        // Its own connection: a long parse must not hold the daemon's lock.
        let conn = katniss_core::db::open(&d.paths.db_file()).map_err(|e| e.to_string())?;
        let t = now();
        // A pending backfill widens this source's window until one complete run has used it.
        let days = katniss_collect::backfill::days_for(&conn, name)
            .map_or(katniss_collect::INITIAL_DAYS, |d| {
                d.max(katniss_collect::INITIAL_DAYS)
            });
        let c = katniss_collect::Ctx {
            conn: &conn,
            paths: &d.paths,
            config: &d.config,
            clock: &d.clock,
            now: t,
            stop: ctx.stop,
            gh: "gh",
            idle_secs: d.idle().idle_for(t),
            days,
        };
        katniss_collect::run_recorded(src, &c)?;
        if ctx.stop.load(Ordering::Relaxed) {
            // Cut short by sleep: whatever wasn't reached is picked up on wake.
            return Ok(Outcome::Interrupted);
        }
        if days > katniss_collect::INITIAL_DAYS {
            katniss_collect::backfill::finish(&conn, name, days).map_err(|e| e.to_string())?;
        }
        Ok(Outcome::Again(now() + src.every))
    }
}

/// Hands each job to the handler that owns its kind.
pub struct Dispatch {
    pub collect: CollectHandler,
    pub understand: crate::understand::UnderstandHandler,
    pub index: crate::indexing::IndexHandler,
    pub embed: crate::embedding::EmbedHandler,
    pub vault: crate::vault::VaultHandler,
    pub dayclose: crate::dayclose::DayCloseHandler,
    pub meetings: crate::meetings::MeetingHandler,
    pub social: crate::social::SocialHandler,
    pub learn: crate::learning::LearnHandler,
}

impl Handler for Dispatch {
    fn handles(&self, kind: &str) -> bool {
        self.collect.handles(kind)
            || self.understand.handles(kind)
            || self.index.handles(kind)
            || self.embed.handles(kind)
            || self.vault.handles(kind)
            || self.dayclose.handles(kind)
            || self.meetings.handles(kind)
            || self.social.handles(kind)
            || self.learn.handles(kind)
    }

    fn run(&self, job: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
        if self.understand.handles(&job.kind) {
            self.understand.run(job, ctx)
        } else if self.index.handles(&job.kind) {
            self.index.run(job, ctx)
        } else if self.embed.handles(&job.kind) {
            self.embed.run(job, ctx)
        } else if self.vault.handles(&job.kind) {
            self.vault.run(job, ctx)
        } else if self.dayclose.handles(&job.kind) {
            self.dayclose.run(job, ctx)
        } else if self.meetings.handles(&job.kind) {
            self.meetings.run(job, ctx)
        } else if self.social.handles(&job.kind) {
            self.social.run(job, ctx)
        } else if self.learn.handles(&job.kind) {
            self.learn.run(job, ctx)
        } else {
            self.collect.run(job, ctx)
        }
    }
}

/// Queues one permanent `collect` job per enabled collector, parks the disabled ones, and puts a
/// finished one back (a collector turned on after being off). Safe to run on every start.
pub fn ensure_collectors(
    conn: &Connection,
    config: &katniss_core::config::Config,
    now: i64,
) -> rusqlite::Result<()> {
    for (i, src) in SOURCES.iter().enumerate() {
        let key = format!("collect:{}", src.name);
        if (src.enabled)(config) {
            jobs::enqueue(
                conn,
                &NewJob {
                    kind: "collect".into(),
                    key: key.clone(),
                    payload: json!({"source": src.name}),
                    lane: Lane::Io,
                    // Earlier in SOURCES = more urgent.
                    priority: i64::try_from(SOURCES.len() - i).unwrap_or(0),
                    needs: Needs {
                        network: src.network,
                        ..Needs::default()
                    },
                    run_at: now,
                },
                now,
            )?;
            conn.execute(
                "UPDATE jobs SET state='queued', attempts=0, next_at=?2, updated_at=?2
                 WHERE key=?1 AND state IN ('done','cancelled')",
                rusqlite::params![key, now],
            )?;
        } else {
            conn.execute(
                "UPDATE jobs SET state='cancelled', updated_at=?2 WHERE key=?1 AND state='queued'",
                rusqlite::params![key, now],
            )?;
        }
    }
    Ok(())
}

pub fn conditions(d: &Daemon) -> (Conditions, bool) {
    let sys = d.sys().clone();
    let idle = d.idle().idle == Some(true);
    (
        Conditions {
            // Unknown (no bus) must not freeze every network job: they fail and back off instead.
            online: sys.online.unwrap_or(true),
            on_ac: !sys.on_battery.unwrap_or(false),
            battery_pct: sys.battery_pct.map_or(100, |p| p.clamp(0.0, 100.0) as u8),
            idle,
            panel: katniss_panel_link::socket_path().exists(),
        },
        sys.sleeping,
    )
}

/// Lets `main` stop the runner at shutdown and wait for running jobs, so the last checkpoint isn't
/// held back by a collector's own connection.
#[derive(Clone)]
pub struct Stopper {
    stop: Arc<AtomicBool>,
    tick_lock: Arc<Mutex<()>>,
    running: Arc<Mutex<HashMap<&'static str, usize>>>,
}

impl Stopper {
    /// Asks running jobs to finish their current unit and waits up to `wait` for them. Returns whether
    /// every job ended in time.
    pub fn stop_and_wait(&self, wait: std::time::Duration) -> bool {
        self.stop.store(true, Ordering::Relaxed);
        // A tick that passed the stop check is finishing its claims; wait for it, then count.
        drop(self.tick_lock.lock().unwrap_or_else(|e| e.into_inner()));
        let until = std::time::Instant::now() + wait;
        loop {
            let n: usize = self
                .running
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .sum();
            if n == 0 {
                return true;
            }
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

/// Queues the jobs that need the model when `llm.enabled` (as Settings left it), parks them otherwise.
pub fn ensure_llm_jobs(d: &Daemon) {
    let config = d.live_config();
    if let Err(e) = crate::understand::ensure(&d.db(), &config, now()) {
        eprintln!("katnissd: queueing the understand job failed: {e}");
    }
    if let Err(e) = crate::dayclose::ensure(&d.db(), &config, now()) {
        eprintln!("katnissd: queueing the dayclose job failed: {e}");
    }
}

/// Starts the runner: collector jobs queued, then a loop that ticks every second and whenever a job
/// ends or the machine's state changes.
pub fn start(d: Arc<Daemon>) -> Stopper {
    if let Err(e) = ensure_collectors(&d.db(), &d.config, now()) {
        eprintln!("katnissd: queueing collectors failed: {e}");
    }
    ensure_llm_jobs(&d);
    if let Err(e) = crate::vault::ensure(&d.db(), &d.config, now()) {
        eprintln!("katnissd: queueing the vault job failed: {e}");
    }
    if let Err(e) = crate::indexing::ensure(&d.db(), now()) {
        eprintln!("katnissd: queueing the index job failed: {e}");
    }
    if let Err(e) = crate::meetings::ensure(&d.db(), now()) {
        eprintln!("katnissd: queueing the meeting scan failed: {e}");
    }
    if let Err(e) = crate::embedding::ensure(&d.db(), now()) {
        eprintln!("katnissd: queueing the embed job failed: {e}");
    }
    if let Err(e) = crate::learning::ensure(&d.db(), now()) {
        eprintln!("katnissd: queueing the learning job failed: {e}");
    }
    let env: Env = {
        let d = d.clone();
        Arc::new(move || conditions(&d))
    };
    let handler = Arc::new(Dispatch {
        collect: CollectHandler { d: d.clone() },
        understand: crate::understand::UnderstandHandler::new(d.clone()),
        index: crate::indexing::IndexHandler { d: d.clone() },
        embed: crate::embedding::EmbedHandler { d: d.clone() },
        vault: crate::vault::VaultHandler { d: d.clone() },
        dayclose: crate::dayclose::DayCloseHandler::new(d.clone()),
        meetings: crate::meetings::MeetingHandler::new(d.clone()),
        social: crate::social::SocialHandler {
            d: d.clone(),
            notify: true,
        },
        learn: crate::learning::LearnHandler::new(d.clone()),
    });
    let runner = Arc::new(Runner::new(d.db_handle(), handler, env));
    let stopper = Stopper {
        stop: runner.stop.clone(),
        tick_lock: runner.tick_lock.clone(),
        running: runner.running.clone(),
    };
    let mut events = d.events.subscribe();
    {
        let (runner, d) = (runner.clone(), d.clone());
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(SysEvent::Sleeping) => runner.stop.store(true, Ordering::Relaxed),
                    Ok(SysEvent::Woke) => {
                        runner.stop.store(false, Ordering::Relaxed);
                        // §1.3: waking, unlocking or getting the network back is when yesterday closes.
                        crate::dayclose::poke(&d.db(), now());
                        runner.wake.notify_one();
                    }
                    Ok(ev @ (SysEvent::Unlocked | SysEvent::NetworkUp)) => {
                        let _ = ev;
                        crate::dayclose::poke(&d.db(), now());
                        runner.wake.notify_one();
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        runner.wake.notify_one();
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
            }
        });
    }
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(std::time::Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = timer.tick() => {}
                () = runner.wake.notified() => {}
            }
            let r = runner.clone();
            // Claiming touches the database: keep it off the async threads.
            let _ = tokio::task::spawn_blocking(move || drop(r.tick())).await;
        }
    });
    stopper
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    use katniss_core::db;

    const ANY: Conditions = Conditions {
        online: true,
        on_ac: true,
        battery_pct: 100,
        idle: true,
        panel: true,
    };

    struct Fake {
        calls: AtomicUsize,
        concurrent: AtomicUsize,
        peak: AtomicUsize,
        hold: Duration,
        outcome: Mutex<OutcomeFn>,
    }

    type OutcomeFn = Box<dyn Fn(usize) -> Result<Outcome, String> + Send>;

    impl Fake {
        fn new(
            hold_ms: u64,
            f: impl Fn(usize) -> Result<Outcome, String> + Send + 'static,
        ) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                concurrent: AtomicUsize::new(0),
                peak: AtomicUsize::new(0),
                hold: Duration::from_millis(hold_ms),
                outcome: Mutex::new(Box::new(f)),
            })
        }
    }

    impl Handler for Fake {
        fn run(&self, _: &jobs::Job, ctx: &RunCtx<'_>) -> Result<Outcome, String> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let c = self.concurrent.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(c, Ordering::SeqCst);
            // Hold the job open, but notice a stop request like a real collector does.
            let until = std::time::Instant::now() + self.hold;
            while std::time::Instant::now() < until {
                if ctx.stop.load(Ordering::SeqCst) {
                    self.concurrent.fetch_sub(1, Ordering::SeqCst);
                    return Ok(Outcome::Interrupted);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            self.concurrent.fetch_sub(1, Ordering::SeqCst);
            (self.outcome.lock().unwrap())(n)
        }
    }

    fn db() -> Arc<Mutex<Connection>> {
        Arc::new(Mutex::new(db::open_in_memory().unwrap()))
    }

    fn add(db: &Arc<Mutex<Connection>>, key: &str, lane: Lane, needs: Needs) {
        jobs::enqueue(
            &db.lock().unwrap(),
            &NewJob {
                kind: "test".into(),
                key: key.into(),
                payload: json!({}),
                lane,
                priority: 0,
                needs,
                run_at: 0,
            },
            now(),
        )
        .unwrap();
    }

    fn state(db: &Arc<Mutex<Connection>>, key: &str) -> (String, i64, i64) {
        db.lock()
            .unwrap()
            .query_row(
                "SELECT state, attempts, next_at FROM jobs WHERE key=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    }

    fn env(cond: Arc<Mutex<(Conditions, bool)>>) -> Env {
        Arc::new(move || *cond.lock().unwrap())
    }

    fn join(hs: Vec<JoinHandle<()>>) {
        for h in hs {
            h.join().unwrap();
        }
    }

    #[test]
    fn a_job_runs_once_and_completes() {
        let db = db();
        add(&db, "a", Lane::Io, Needs::default());
        let h = Fake::new(0, |_| Ok(Outcome::Done));
        let r = Runner::new(
            db.clone(),
            h.clone(),
            env(Arc::new(Mutex::new((ANY, false)))),
        );
        join(r.tick());
        assert_eq!(state(&db, "a").0, "done");
        join(r.tick());
        assert_eq!(
            h.calls.load(Ordering::SeqCst),
            1,
            "a done job isn't run again"
        );
    }

    #[test]
    fn lanes_run_in_parallel_but_each_is_capped() {
        let db = db();
        for k in ["io1", "io2", "io3"] {
            add(&db, k, Lane::Io, Needs::default());
        }
        for k in ["cpu1", "cpu2"] {
            add(&db, k, Lane::Cpu, Needs::default());
        }
        for k in ["l1", "l2", "l3", "l4", "l5"] {
            add(&db, k, Lane::Llm, Needs::default());
        }
        let h = Fake::new(150, |_| Ok(Outcome::Done));
        let r = Runner::new(
            db.clone(),
            h.clone(),
            env(Arc::new(Mutex::new((ANY, false)))),
        );
        let started = r.tick();
        assert_eq!(started.len(), 1 + 1 + 3, "io 1, cpu 1, llm 3");
        assert_eq!(r.running(Lane::Io), 1);
        assert_eq!(r.running(Lane::Llm), 3);
        // A second tick while they run starts nothing more.
        assert!(r.tick().is_empty());
        join(started);
        // Drain the rest.
        for _ in 0..10 {
            join(r.tick());
        }
        assert_eq!(h.calls.load(Ordering::SeqCst), 10);
        assert!(h.peak.load(Ordering::SeqCst) <= 5);
        let n: i64 = db
            .lock()
            .unwrap()
            .query_row("SELECT count(*) FROM jobs WHERE state='done'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 10);
    }

    #[test]
    fn needs_hold_a_job_back_until_the_conditions_change() {
        let db = db();
        add(
            &db,
            "net",
            Lane::Io,
            Needs {
                network: true,
                ..Needs::default()
            },
        );
        add(
            &db,
            "battery",
            Lane::Cpu,
            Needs {
                ac_or_battery_pct: Some(50),
                ..Needs::default()
            },
        );
        add(
            &db,
            "idle",
            Lane::Cpu,
            Needs {
                idle: true,
                ..Needs::default()
            },
        );
        let cond = Arc::new(Mutex::new((
            Conditions {
                online: false,
                on_ac: false,
                battery_pct: 30,
                idle: false,
                panel: true,
            },
            false,
        )));
        let h = Fake::new(0, |_| Ok(Outcome::Done));
        let r = Runner::new(db.clone(), h.clone(), env(cond.clone()));
        join(r.tick());
        assert_eq!(
            h.calls.load(Ordering::SeqCst),
            0,
            "offline, low battery, not idle"
        );
        cond.lock().unwrap().0.online = true;
        join(r.tick());
        assert_eq!(state(&db, "net").0, "done");
        assert_eq!(state(&db, "battery").0, "queued");
        cond.lock().unwrap().0.on_ac = true;
        join(r.tick());
        assert_eq!(state(&db, "battery").0, "done");
        assert_eq!(state(&db, "idle").0, "queued");
        cond.lock().unwrap().0.idle = true;
        join(r.tick());
        assert_eq!(state(&db, "idle").0, "done");
    }

    #[test]
    fn nothing_starts_while_sleeping_and_an_interrupted_job_is_released_without_an_attempt() {
        let db = db();
        add(&db, "long", Lane::Io, Needs::default());
        add(&db, "next", Lane::Cpu, Needs::default());
        let cond = Arc::new(Mutex::new((ANY, false)));
        let h = Fake::new(2000, |_| Ok(Outcome::Done));
        let r = Runner::new(db.clone(), h.clone(), env(cond.clone()));
        let started = r.tick();
        assert_eq!(started.len(), 2);
        std::thread::sleep(Duration::from_millis(50));
        // PrepareForSleep(true): the daemon sets `sleeping` and the stop flag.
        cond.lock().unwrap().1 = true;
        r.stop.store(true, Ordering::SeqCst);
        join(started);
        for k in ["long", "next"] {
            let (st, attempts, _) = state(&db, k);
            assert_eq!(
                (st.as_str(), attempts),
                ("queued", 0),
                "{k}: back in the queue, attempt not counted"
            );
        }
        assert!(r.tick().is_empty(), "no new job starts while sleeping");
        // Wake.
        cond.lock().unwrap().1 = false;
        r.stop.store(false, Ordering::SeqCst);
        let h2 = Fake::new(0, |_| Ok(Outcome::Done));
        let r2 = Runner::new(db.clone(), h2.clone(), env(cond));
        join(r2.tick());
        assert_eq!(state(&db, "long").0, "done");
        assert_eq!(state(&db, "next").0, "done");
    }

    #[test]
    fn a_recurring_job_is_rescheduled_and_runs_again_when_due() {
        let db = db();
        add(&db, "tick", Lane::Io, Needs::default());
        let at = now() + 3600;
        let h = Fake::new(0, move |_| Ok(Outcome::Again(at)));
        let r = Runner::new(
            db.clone(),
            h.clone(),
            env(Arc::new(Mutex::new((ANY, false)))),
        );
        join(r.tick());
        let (st, attempts, next) = state(&db, "tick");
        assert_eq!((st.as_str(), attempts, next), ("queued", 0, at));
        join(r.tick());
        assert_eq!(h.calls.load(Ordering::SeqCst), 1, "not due yet");
        // Sleep passes: the due time is now in the past, so it runs at once.
        db.lock()
            .unwrap()
            .execute("UPDATE jobs SET next_at=1 WHERE key='tick'", [])
            .unwrap();
        join(r.tick());
        assert_eq!(h.calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn failures_back_off_and_end_dead_with_an_inbox_item() {
        let db = db();
        add(&db, "bad", Lane::Io, Needs::default());
        let h = Fake::new(0, |_| Err("boom".into()));
        let r = Runner::new(
            db.clone(),
            h.clone(),
            env(Arc::new(Mutex::new((ANY, false)))),
        );
        for round in 1..=jobs::MAX_ATTEMPTS {
            join(r.tick());
            let (st, attempts, _) = state(&db, "bad");
            assert_eq!(attempts, round);
            if round < jobs::MAX_ATTEMPTS {
                assert_eq!(st, "queued");
                db.lock()
                    .unwrap()
                    .execute("UPDATE jobs SET next_at=1", [])
                    .unwrap();
            } else {
                assert_eq!(st, "dead");
            }
        }
        let n: i64 = db
            .lock()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM inbox WHERE kind='job_dead'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn a_panicking_handler_fails_the_job_not_the_daemon() {
        let db = db();
        add(&db, "p", Lane::Io, Needs::default());
        let h = Fake::new(0, |_| panic!("handler bug"));
        let r = Runner::new(db.clone(), h, env(Arc::new(Mutex::new((ANY, false)))));
        join(r.tick());
        let (st, attempts, _) = state(&db, "p");
        assert_eq!((st.as_str(), attempts), ("queued", 1));
        assert_eq!(r.running(Lane::Io), 0);
    }

    #[test]
    fn ensure_collectors_queues_enabled_ones_once_and_parks_disabled_ones() {
        let conn = db::open_in_memory().unwrap();
        let mut cfg = katniss_core::config::Config::default();
        ensure_collectors(&conn, &cfg, 100).unwrap();
        ensure_collectors(&conn, &cfg, 200).unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM jobs WHERE kind='collect'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, SOURCES.len() as i64);
        let net: String = conn
            .query_row(
                "SELECT needs FROM jobs WHERE key='collect:github'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(net.contains("\"network\":true"), "{net}");
        cfg.sources.cursor = false;
        ensure_collectors(&conn, &cfg, 300).unwrap();
        let st: String = conn
            .query_row(
                "SELECT state FROM jobs WHERE key='collect:cursor'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(st, "cancelled");
        cfg.sources.cursor = true;
        ensure_collectors(&conn, &cfg, 400).unwrap();
        let st: String = conn
            .query_row(
                "SELECT state FROM jobs WHERE key='collect:cursor'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(st, "queued", "turned back on");
    }
}
