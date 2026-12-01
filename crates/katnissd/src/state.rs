//! What the daemon holds while it runs, and the `status` answer built from it.

use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use crate::idle::{Idle, Update};
use katniss_core::config::{Config, Llm};
use katniss_core::day::DayClock;
use katniss_core::paths::Paths;
use katniss_core::{db, jobs};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use tokio::sync::broadcast;

/// Internal signals the day-close logic (A4) and the job runner consume (PLAN A1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SysEvent {
    Sleeping,
    Woke,
    Locked,
    Unlocked,
    PowerChanged,
    NetworkUp,
    NetworkDown,
    IdleStart,
    IdleEnd,
}

#[derive(Debug, Clone, Default)]
pub struct Flush {
    pub at: i64,
    pub took_ms: u128,
    pub reason: &'static str,
}

/// The machine as D-Bus last reported it. `None` means "not known" (service missing, not read yet).
#[derive(Debug, Clone, Default)]
pub struct System {
    /// `"connected"`, or why the system bus can't be used.
    pub bus: String,
    pub inhibitor: bool,
    pub on_battery: Option<bool>,
    pub battery_pct: Option<f64>,
    pub online: Option<bool>,
    pub locked: Option<bool>,
    /// Between `PrepareForSleep(true)` and `(false)`: no new jobs start.
    pub sleeping: bool,
    pub last_sleep_at: Option<i64>,
    pub last_wake_at: Option<i64>,
    pub flushes: u64,
    pub last_flush: Option<Flush>,
}

pub struct Daemon {
    pub paths: Paths,
    pub config: Config,
    /// The `[llm]` section as Settings last changed it: agents apply without a restart (A12.1).
    pub llm: RwLock<Llm>,
    pub clock: DayClock,
    pub db: Arc<Mutex<Connection>>,
    pub started_at: i64,
    pub sys: Mutex<System>,
    pub events: broadcast::Sender<SysEvent>,
    pub idle: Mutex<Idle>,
    /// The coding threads her last "Which one?" offered (time, (id, title)), so "the first one" answers it.
    pub asked: Mutex<Option<Asked>>,
}

/// A question and what it offered: when, and (thread id, title) of each choice.
pub type Asked = (i64, Vec<(String, String)>);

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Daemon {
    pub fn new(paths: Paths, config: Config, clock: DayClock, conn: Connection) -> Self {
        let idle_after_secs = config.general.idle_after_secs;
        Self {
            paths,
            llm: RwLock::new(config.llm.clone()),
            config,
            clock,
            db: Arc::new(Mutex::new(conn)),
            started_at: now(),
            sys: Mutex::new(System {
                bus: "not connected yet".into(),
                ..System::default()
            }),
            events: broadcast::channel(64).0,
            idle: Mutex::new(Idle::new(idle_after_secs)),
            asked: Mutex::new(None),
        }
    }

    /// The agent settings in force now.
    pub fn llm(&self) -> Llm {
        self.llm.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_llm(&self, llm: Llm) {
        *self.llm.write().unwrap_or_else(|e| e.into_inner()) = llm;
    }

    /// The start-up config with the live agent settings in it, for the jobs that are queued by it.
    pub fn live_config(&self) -> Config {
        Config {
            llm: self.llm(),
            ..self.config.clone()
        }
    }

    pub fn sys(&self) -> std::sync::MutexGuard<'_, System> {
        self.sys.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The shared connection, for the job runner.
    pub fn db_handle(&self) -> Arc<Mutex<Connection>> {
        self.db.clone()
    }

    pub fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn idle(&self) -> std::sync::MutexGuard<'_, Idle> {
        self.idle.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called from the idle helper thread: record the update, broadcast a change.
    pub fn idle_update(&self, u: Update) {
        let ev = self.idle().apply(u, now());
        if let Some(ev) = ev {
            self.emit(ev);
        }
    }

    pub fn emit(&self, e: SysEvent) {
        // No receivers yet is fine.
        let _ = self.events.send(e);
    }

    /// Makes everything durable before sleep or shutdown (§1.3: no network in this window). Today that
    /// is the WAL checkpoint; recordings (A6) and collector watermarks (A2) join it as they're built.
    pub fn flush(&self, reason: &'static str) -> Flush {
        let started = Instant::now();
        if let Err(e) = self
            .db()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        {
            eprintln!("katnissd: WAL checkpoint failed ({reason}): {e}");
        }
        let flush = Flush {
            at: now(),
            took_ms: started.elapsed().as_millis(),
            reason,
        };
        let mut sys = self.sys();
        sys.flushes += 1;
        sys.last_flush = Some(flush.clone());
        flush
    }

    /// One entry per collector: whether it's on, its job, and how its last run went.
    fn collectors(&self, db: &Connection) -> Vec<Value> {
        let runs = katniss_core::store::collector_statuses(db).unwrap_or_default();
        katniss_collect::SOURCES
            .iter()
            .map(|src| {
                let run = runs.iter().find(|r| r.source == src.name);
                let job: Option<(String, i64, Option<String>)> = db
                    .query_row(
                        "SELECT state, next_at, error FROM jobs WHERE key=?1",
                        [format!("collect:{}", src.name)],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()
                    .ok()
                    .flatten();
                json!({
                    "name": src.name,
                    "enabled": (src.enabled)(&self.config),
                    "every_s": src.every,
                    "job_state": job.as_ref().map(|j| j.0.clone()),
                    "next_at": job.as_ref().map(|j| j.1),
                    "job_error": job.and_then(|j| j.2),
                    "last_run_at": run.and_then(|r| r.last_run_at),
                    "last_ok_at": run.and_then(|r| r.last_ok_at),
                    "last_error": run.and_then(|r| r.last_error.clone()),
                    "runs": run.map_or(0, |r| r.runs),
                    "records": run.map_or(0, |r| r.records),
                    "errors": run.map_or(0, |r| r.errors),
                    "last_records": run.and_then(|r| r.last_records),
                    "last_errors": run.and_then(|r| r.last_errors),
                    "last_ms": run.and_then(|r| r.last_ms),
                    "note": run.and_then(|r| r.note.clone()),
                    "last_samples": run.and_then(|r| r.last_samples.clone()),
                })
            })
            .collect()
    }

    pub fn status(&self) -> Value {
        let now = now();
        let sys = self.sys().clone();
        let today = self.clock.day_key(now);
        let db = self.db();
        let schema = db::schema_version(&db).unwrap_or(0);
        let queue: Vec<Value> = jobs::depth(&db)
            .unwrap_or_default()
            .into_iter()
            .map(|(lane, state, count)| json!({"lane": lane, "state": state, "count": count}))
            .collect();
        let day_state: Option<String> = db
            .query_row("SELECT state FROM days WHERE day=?1", [&today], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten();
        let (day_start, _) = self.clock.bounds(self.clock.day_of(now));
        let llm: Vec<Value> = db
            .prepare(
                "SELECT provider, count(*), sum(ok) FROM llm_usage WHERE ts>=?1 GROUP BY provider",
            )
            .and_then(|mut s| {
                s.query_map([day_start], |r| {
                    Ok(
                        json!({"provider": r.get::<_, String>(0)?, "calls": r.get::<_, i64>(1)?,
                              "ok": r.get::<_, Option<i64>>(2)?.unwrap_or(0)}),
                    )
                })?
                .collect()
            })
            .unwrap_or_default();
        let collectors = self.collectors(&db);
        // What was recorded today, by event kind (commits, pushes, PRs, sessions, screenshots…).
        let events_today: serde_json::Map<String, Value> = db
            .prepare("SELECT kind, count(*) FROM events WHERE day=?1 GROUP BY kind ORDER BY kind")
            .and_then(|mut s| {
                s.query_map([&today], |r| {
                    Ok((r.get::<_, String>(0)?, json!(r.get::<_, i64>(1)?)))
                })?
                .collect()
            })
            .unwrap_or_default();
        drop(db);
        let idle = self.idle().status(now);
        json!({
            "daemon": {
                "version": katniss_core::VERSION,
                "pid": std::process::id(),
                "started_at": self.started_at,
                "uptime_s": now - self.started_at,
            },
            "paths": {
                "config": self.paths.config_file(),
                "db": self.paths.db_file(),
                "socket": self.paths.socket(),
            },
            "db": {"schema_version": schema},
            "day": {
                "today": today,
                "state": day_state.unwrap_or_else(|| "open".into()),
                "starts_at": self.config.general.day_starts_at,
                "timezone": self.clock.tz.name(),
            },
            "idle": idle,
            "queue": queue,
            "llm_today": llm,
            "system": {
                "bus": sys.bus,
                "inhibitor": sys.inhibitor,
                "on_battery": sys.on_battery,
                "battery_pct": sys.battery_pct,
                "online": sys.online,
                "locked": sys.locked,
                "sleeping": sys.sleeping,
                "last_sleep_at": sys.last_sleep_at,
                "last_wake_at": sys.last_wake_at,
                "flushes": sys.flushes,
                "last_flush": sys.last_flush.map(|f| json!({"at": f.at, "took_ms": f.took_ms, "reason": f.reason})),
            },
            "collectors": collectors,
            "events_today": events_today,
            // Filled in by later phases; listed so clients can rely on the keys.
            "meeting": crate::capture::get().status(),
        })
    }
}
