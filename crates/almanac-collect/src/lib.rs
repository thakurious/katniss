//! Collectors (PLAN A2): git reflogs, GitHub, Claude Code (with T3 Code), opencode, Cursor, Codex,
//! screenshots. Each is incremental (watermarks in the database), idempotent (events are unique per
//! `(source, source_ref)`), opens foreign databases read-only, never reads secret files, and survives
//! a format change by skipping the record and counting the error instead of failing the run.
//!
//! A collector gets a [`Ctx`] with its own database connection, so a long parse never holds the
//! daemon's lock. There are no LLM calls here: summaries are A3.

pub mod backfill;
pub mod calendar;
pub mod claude;
pub mod codex;
pub mod cursor;
pub mod git;
pub mod github;
pub mod opencode;
pub mod screenshots;
pub mod sessions;
pub mod t3;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use almanac_core::config::{Config, DirList};
use almanac_core::day::DayClock;
use almanac_core::paths::Paths;
use almanac_core::store::RunReport;
use rusqlite::Connection;

/// Everything a collector needs for one run.
pub struct Ctx<'a> {
    pub conn: &'a Connection,
    pub paths: &'a Paths,
    pub config: &'a Config,
    pub clock: &'a DayClock,
    pub now: i64,
    /// Set when the machine is about to sleep: finish the current unit and return.
    pub stop: &'a AtomicBool,
    /// The `gh` binary (a test points it at a fake).
    pub gh: &'a str,
    /// Seconds the user has been idle, when known. GitHub polling slows down once it passes 30 min.
    pub idle_secs: Option<i64>,
    /// How far back a first run looks, in days. Normal runs use [`INITIAL_DAYS`]; the backfill passes
    /// `config.backfill.days`.
    pub days: u32,
}

impl Ctx<'_> {
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub fn since(&self) -> i64 {
        self.now - i64::from(self.days) * 86_400
    }
}

/// A collector's first run looks this far back; `almanac backfill` imports more.
pub const INITIAL_DAYS: u32 = 7;

pub struct Source {
    pub name: &'static str,
    /// Seconds between runs.
    pub every: i64,
    /// Whether the job needs the network.
    pub network: bool,
    pub run: fn(&Ctx<'_>) -> Result<RunReport, String>,
    pub enabled: fn(&Config) -> bool,
}

/// In the order they run when several are due: cheap and local first.
pub const SOURCES: &[Source] = &[
    Source {
        name: "git",
        every: 30,
        network: false,
        run: git::run,
        enabled: |c| c.sources.git,
    },
    Source {
        name: "claude",
        every: 30,
        network: false,
        run: claude::run,
        enabled: |c| !matches!(&c.sources.claude_code_dirs, DirList::List(l) if l.is_empty()),
    },
    Source {
        name: "opencode",
        every: 60,
        network: false,
        run: opencode::run,
        enabled: |c| c.sources.opencode,
    },
    Source {
        name: "cursor",
        every: 300,
        network: false,
        run: cursor::run,
        enabled: |c| c.sources.cursor,
    },
    Source {
        name: "codex",
        every: 120,
        network: false,
        run: codex::run,
        enabled: |c| c.sources.codex,
    },
    Source {
        name: "screenshots",
        every: 60,
        network: false,
        run: screenshots::run,
        enabled: |c| !c.sources.screenshots_dir.trim().is_empty(),
    },
    Source {
        name: "github",
        every: 300,
        network: true,
        run: github::run,
        enabled: |c| c.sources.github,
    },
];

pub fn source(name: &str) -> Option<&'static Source> {
    SOURCES.iter().find(|s| s.name == name)
}

/// Runs one collector and records the outcome in `collector_runs`. A panic inside a collector is a
/// failed run, not a dead daemon.
pub fn run_recorded(src: &Source, ctx: &Ctx<'_>) -> Result<RunReport, String> {
    let started = std::time::Instant::now();
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (src.run)(ctx)))
        .unwrap_or_else(|_| Err(format!("the {} collector panicked", src.name)));
    let took = started.elapsed().as_millis();
    let recorded = match &out {
        Ok(r) => almanac_core::store::record_run(ctx.conn, src.name, ctx.now, took, Ok(r)),
        Err(e) => almanac_core::store::record_run(ctx.conn, src.name, ctx.now, took, Err(e)),
    };
    if let Err(e) = recorded {
        return Err(format!("recording the {} run: {e}", src.name));
    }
    out
}

/// A path as the user wrote it, with `~` expanded.
pub fn expand(paths: &Paths, p: &str) -> PathBuf {
    paths.expand(p)
}

/// Reads and parses a unix timestamp from an ISO-8601 / RFC 3339 string.
pub fn parse_iso(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp())
}

/// Opens a foreign SQLite database strictly read-only (`mode=ro`, which still reads a live WAL). A
/// busy writer is waited for briefly, never taken over.
pub fn open_ro(path: &std::path::Path) -> rusqlite::Result<Connection> {
    use rusqlite::OpenFlags;
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(3))?;
    Ok(conn)
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;
    use almanac_core::db;
    use chrono::NaiveTime;
    use std::path::Path;

    pub struct Env {
        pub root: PathBuf,
        pub paths: Paths,
        pub config: Config,
        pub clock: DayClock,
        pub conn: Connection,
        pub stop: AtomicBool,
    }

    impl Env {
        pub fn new(name: &str) -> Self {
            let root = PathBuf::from(format!("/tmp/alm-c-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("home")).unwrap();
            let paths = Paths::under(&root);
            let mut config = Config::default();
            // Never read the real machine's directories from a test.
            config.projects.code_roots = vec![];
            config.sources.claude_code_dirs = DirList::List(vec![]);
            config.sources.screenshots_dir = String::new();
            config.vault.enabled = false;
            Self {
                root,
                paths,
                config,
                clock: DayClock::new(
                    chrono_tz::Asia::Kolkata,
                    NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
                ),
                conn: db::open_in_memory().unwrap(),
                stop: AtomicBool::new(false),
            }
        }
        pub fn home(&self) -> PathBuf {
            self.paths.home.clone()
        }
        pub fn ctx(&self, now: i64) -> Ctx<'_> {
            Ctx {
                conn: &self.conn,
                paths: &self.paths,
                config: &self.config,
                clock: &self.clock,
                now,
                stop: &self.stop,
                gh: "gh",
                idle_secs: None,
                days: INITIAL_DAYS,
            }
        }
        pub fn count(&self, table: &str) -> i64 {
            self.conn
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    pub fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}
