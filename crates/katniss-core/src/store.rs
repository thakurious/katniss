//! Helpers every collector shares (PLAN A2): events, watermarks, project resolution with exclusions,
//! per-collector run records and the "can't read the new format" Inbox item. Collectors write only
//! through here, so idempotence (`UNIQUE(source, source_ref)`) and redaction live in one place.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::day::DayClock;
use crate::project;

/// Share of a run's records that may fail before the format is declared unreadable (PLAN A2).
pub const FORMAT_ERROR_RATIO: f64 = 0.20;
/// Fewer records than this can't say anything about a format.
pub const FORMAT_MIN_RECORDS: u64 = 5;

pub struct NewEvent<'a> {
    pub ts: i64,
    pub kind: &'a str,
    pub source: &'a str,
    pub source_ref: &'a str,
    pub project_id: Option<i64>,
    pub payload: &'a Value,
}

/// Inserts an event; an existing `(source, source_ref)` is left alone. Returns whether it was new.
pub fn insert_event(
    conn: &Connection,
    clock: &DayClock,
    e: &NewEvent<'_>,
) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "INSERT INTO events(ts, day, kind, source, source_ref, project_id, payload)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(source, source_ref) DO NOTHING",
        params![
            e.ts,
            clock.day_key(e.ts),
            e.kind,
            e.source,
            e.source_ref,
            e.project_id,
            e.payload.to_string()
        ],
    )?;
    Ok(n == 1)
}

/// Like [`insert_event`], but an existing event is updated: for things that evolve (sessions, PRs).
pub fn upsert_event(
    conn: &Connection,
    clock: &DayClock,
    e: &NewEvent<'_>,
) -> rusqlite::Result<bool> {
    let existed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM events WHERE source=?1 AND source_ref=?2)",
        params![e.source, e.source_ref],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO events(ts, day, kind, source, source_ref, project_id, payload)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(source, source_ref) DO UPDATE SET ts=excluded.ts, day=excluded.day, kind=excluded.kind,
           project_id=excluded.project_id, payload=excluded.payload",
        params![
            e.ts,
            clock.day_key(e.ts),
            e.kind,
            e.source,
            e.source_ref,
            e.project_id,
            e.payload.to_string()
        ],
    )?;
    Ok(!existed)
}

pub fn watermark(conn: &Connection, source: &str, scope: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM watermarks WHERE source=?1 AND scope=?2",
        params![source, scope],
        |r| r.get(0),
    )
    .optional()
}

pub fn set_watermark(
    conn: &Connection,
    source: &str,
    scope: &str,
    value: &str,
    now: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO watermarks(source, scope, value, updated_at) VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(source, scope) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        params![source, scope, value, now],
    )?;
    Ok(())
}

pub fn clear_watermark(conn: &Connection, source: &str, scope: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM watermarks WHERE source=?1 AND scope=?2",
        params![source, scope],
    )?;
    Ok(())
}

/// Where a working directory (or project key) belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Project {
        id: i64,
        key: String,
    },
    /// Not inside a repo (a scratch dir, `~`): kept, shown as "Other" (§1.5).
    Unfiled,
    /// Excluded by config, `.katnissignore` or `katniss projects exclude`: never collected.
    Excluded,
}

impl Resolution {
    pub fn project_id(&self) -> Option<i64> {
        match self {
            Self::Project { id, .. } => Some(*id),
            _ => None,
        }
    }
}

/// Resolves directories to projects, remembering answers for one run. `git` is spawned at most once
/// per distinct directory.
pub struct Resolver {
    excludes: Vec<String>,
    cache: HashMap<PathBuf, Resolution>,
    keys: HashMap<String, Resolution>,
    now: i64,
}

impl Resolver {
    pub fn new(config_excludes: &[String], now: i64) -> Self {
        Self {
            excludes: config_excludes
                .iter()
                .map(|k| k.trim().to_ascii_lowercase())
                .collect(),
            cache: HashMap::new(),
            keys: HashMap::new(),
            now,
        }
    }

    fn excluded_by_config(&self, key: &str) -> bool {
        // Keys are lowercased hosts/paths for remotes, case-preserving for `local:` paths.
        self.excludes.iter().any(|e| e == &key.to_ascii_lowercase())
    }

    /// The project with this key (created if new), unless excluded.
    pub fn for_key(&mut self, conn: &Connection, key: &str) -> rusqlite::Result<Resolution> {
        if let Some(r) = self.keys.get(key) {
            return Ok(r.clone());
        }
        let r = self.upsert_project(conn, key, false)?;
        self.keys.insert(key.to_string(), r.clone());
        Ok(r)
    }

    fn upsert_project(
        &self,
        conn: &Connection,
        key: &str,
        force_exclude: bool,
    ) -> rusqlite::Result<Resolution> {
        conn.execute(
            "INSERT INTO projects(key, name, excluded, created_at) VALUES(?1, ?2, 0, ?3)
             ON CONFLICT(key) DO NOTHING",
            params![key, project::display_name(key), self.now],
        )?;
        if force_exclude || self.excluded_by_config(key) {
            conn.execute("UPDATE projects SET excluded=1 WHERE key=?1", [key])?;
        }
        let (id, excluded): (i64, bool) = conn.query_row(
            "SELECT id, excluded FROM projects WHERE key=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(if excluded {
            Resolution::Excluded
        } else {
            Resolution::Project {
                id,
                key: key.to_string(),
            }
        })
    }

    /// The project of a working directory. A directory that no longer exists (a deleted worktree) is
    /// matched against repos seen earlier.
    pub fn for_dir(&mut self, conn: &Connection, dir: &Path) -> rusqlite::Result<Resolution> {
        if let Some(r) = self.cache.get(dir) {
            return Ok(r.clone());
        }
        let r = self.resolve_dir(conn, dir)?;
        self.cache.insert(dir.to_path_buf(), r.clone());
        Ok(r)
    }

    fn resolve_dir(&mut self, conn: &Connection, dir: &Path) -> rusqlite::Result<Resolution> {
        if dir.is_dir() {
            return match project::resolve_repo(dir) {
                Some(repo) => self.for_repo(conn, &repo),
                None => Ok(Resolution::Unfiled),
            };
        }
        let d = dir.to_string_lossy();
        let known: Option<i64> = conn
            .query_row(
                "SELECT project_id FROM repos WHERE project_id IS NOT NULL
                   AND (?1 = path OR substr(?1, 1, length(path) + 1) = path || '/')
                 ORDER BY length(path) DESC LIMIT 1",
                [d.as_ref()],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let Some(id) = known else {
            return Ok(Resolution::Unfiled);
        };
        let (key, excluded): (String, bool) = conn.query_row(
            "SELECT key, excluded FROM projects WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(if excluded {
            Resolution::Excluded
        } else {
            Resolution::Project { id, key }
        })
    }

    /// Records the repo (so deleted worktrees stay resolvable) and applies exclusions.
    pub fn for_repo(
        &mut self,
        conn: &Connection,
        repo: &project::Repo,
    ) -> rusqlite::Result<Resolution> {
        let ignored =
            repo.root.join(".katnissignore").exists() || repo.root.join(".almanacignore").exists(); // the old name (D47)
        let r = self.upsert_project(conn, &repo.key, ignored)?;
        let id = match &r {
            Resolution::Project { id, .. } => Some(*id),
            _ => conn
                .query_row("SELECT id FROM projects WHERE key=?1", [&repo.key], |r| {
                    r.get(0)
                })
                .optional()?,
        };
        conn.execute(
            "INSERT INTO repos(path, common_dir, project_id, last_seen) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET common_dir=excluded.common_dir,
               project_id=excluded.project_id, last_seen=excluded.last_seen",
            params![
                repo.root.to_string_lossy(),
                repo.common_dir.to_string_lossy(),
                id,
                self.now
            ],
        )?;
        Ok(r)
    }
}

/// What one collector run did, for `status` and `doctor`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunReport {
    /// New or changed records stored this run.
    pub records: u64,
    /// Records seen and looked at (the denominator for the format-error ratio).
    pub seen: u64,
    /// Records that failed to parse and were skipped.
    pub errors: u64,
    /// A standing fact to show next to the collector ("no sessions", "partial: …").
    pub note: Option<String>,
    /// First parse failures, for the log (never record content).
    pub samples: Vec<String>,
}

impl RunReport {
    pub fn error(&mut self, what: impl Into<String>) {
        self.errors += 1;
        if self.samples.len() < 5 {
            self.samples.push(what.into());
        }
    }
}

/// Stores a run. A failed run (`error`) keeps `last_ok_at`; a run where more than 20 % of the records
/// failed to parse posts the format Inbox item (and clears it when a run is clean again).
pub fn record_run(
    conn: &Connection,
    source: &str,
    now: i64,
    took_ms: u128,
    outcome: Result<&RunReport, &str>,
) -> rusqlite::Result<()> {
    let ms = i64::try_from(took_ms).unwrap_or(i64::MAX);
    conn.execute(
        "INSERT INTO collector_runs(source) VALUES(?1) ON CONFLICT(source) DO NOTHING",
        [source],
    )?;
    match outcome {
        Err(e) => {
            conn.execute(
                "UPDATE collector_runs SET last_run_at=?2, last_error=?3, runs=runs+1, last_ms=?4 WHERE source=?1",
                params![source, now, e, ms],
            )?;
        }
        Ok(r) => {
            let unreadable = r.seen >= FORMAT_MIN_RECORDS
                && (r.errors as f64) / (r.seen as f64) > FORMAT_ERROR_RATIO;
            let err = unreadable.then(|| {
                format!(
                    "{} of {} records couldn't be read (e.g. {})",
                    r.errors,
                    r.seen,
                    r.samples.first().map_or("?", String::as_str)
                )
            });
            conn.execute(
                "UPDATE collector_runs SET last_run_at=?2, last_ok_at=CASE WHEN ?3 IS NULL THEN ?2 ELSE last_ok_at END,
                   last_error=?3, runs=runs+1, records=records+?4, errors=errors+?5, last_records=?4,
                   last_errors=?5, last_ms=?6, note=?7, last_samples=?8 WHERE source=?1",
                params![
                    source,
                    now,
                    err,
                    i64::try_from(r.records).unwrap_or(i64::MAX),
                    i64::try_from(r.errors).unwrap_or(i64::MAX),
                    ms,
                    r.note,
                    (!r.samples.is_empty()).then(|| clip(&r.samples.join("; "), 600).to_string())
                ],
            )?;
            let key = format!("collector-format:{source}");
            if unreadable {
                conn.execute(
                    "INSERT INTO inbox(kind, key, title, body, actions, state, created_at)
                     VALUES('collector_format', ?1, ?2, ?3, '[\"dismiss\"]', 'open', ?4)
                     ON CONFLICT(key) DO UPDATE SET body=excluded.body, state='open', resolved_at=NULL",
                    params![
                        key,
                        format!("The {source} collector can't read the new format. Katniss needs an update."),
                        r.samples.join("; "),
                        now
                    ],
                )?;
            } else if r.seen >= FORMAT_MIN_RECORDS {
                conn.execute(
                    "UPDATE inbox SET state='done', resolved_at=?2 WHERE key=?1 AND state='open'",
                    params![key, now],
                )?;
            }
        }
    }
    Ok(())
}

/// One collector's last run, for `status` and `doctor`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CollectorStatus {
    pub source: String,
    pub last_run_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    pub last_error: Option<String>,
    pub runs: i64,
    pub records: i64,
    pub errors: i64,
    pub last_records: Option<i64>,
    pub last_errors: Option<i64>,
    pub last_ms: Option<i64>,
    pub note: Option<String>,
    /// The first parse failures of the last run (never record content).
    pub last_samples: Option<String>,
}

pub fn collector_statuses(conn: &Connection) -> rusqlite::Result<Vec<CollectorStatus>> {
    let mut s = conn.prepare(
        "SELECT source, last_run_at, last_ok_at, last_error, runs, records, errors, last_records,
                last_errors, last_ms, note, last_samples FROM collector_runs ORDER BY source",
    )?;
    let rows = s
        .query_map([], |r| {
            Ok(CollectorStatus {
                source: r.get(0)?,
                last_run_at: r.get(1)?,
                last_ok_at: r.get(2)?,
                last_error: r.get(3)?,
                runs: r.get(4)?,
                records: r.get(5)?,
                errors: r.get(6)?,
                last_records: r.get(7)?,
                last_errors: r.get(8)?,
                last_ms: r.get(9)?,
                note: r.get(10)?,
                last_samples: r.get(11)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Cuts `s` to at most `max` bytes on a char boundary.
pub fn clip(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use chrono::NaiveTime;
    use serde_json::json;

    fn clock() -> DayClock {
        DayClock::new(
            chrono_tz::Asia::Kolkata,
            NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
        )
    }

    #[test]
    fn insert_event_twice_is_one_row_and_upsert_updates() {
        let conn = db::open_in_memory().unwrap();
        let p = json!({"a": 1});
        let e = NewEvent {
            ts: 1_795_000_000,
            kind: "commit",
            source: "git",
            source_ref: "abc",
            project_id: None,
            payload: &p,
        };
        assert!(insert_event(&conn, &clock(), &e).unwrap());
        assert!(!insert_event(&conn, &clock(), &e).unwrap());
        let p2 = json!({"a": 2});
        let e2 = NewEvent { payload: &p2, ..e };
        assert!(
            !insert_event(&conn, &clock(), &e2).unwrap(),
            "insert keeps the first"
        );
        assert!(!upsert_event(&conn, &clock(), &e2).unwrap());
        let (n, payload): (i64, String) = conn
            .query_row("SELECT count(*), max(payload) FROM events", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((n, payload.as_str()), (1, r#"{"a":2}"#));
    }

    #[test]
    fn watermarks_round_trip() {
        let conn = db::open_in_memory().unwrap();
        assert_eq!(watermark(&conn, "s", "x").unwrap(), None);
        set_watermark(&conn, "s", "x", "1", 5).unwrap();
        set_watermark(&conn, "s", "x", "2", 6).unwrap();
        assert_eq!(watermark(&conn, "s", "x").unwrap().as_deref(), Some("2"));
        clear_watermark(&conn, "s", "x").unwrap();
        assert_eq!(watermark(&conn, "s", "x").unwrap(), None);
    }

    #[test]
    fn keys_are_created_once_and_excluded_keys_stay_excluded() {
        let conn = db::open_in_memory().unwrap();
        let mut r = Resolver::new(&["GitHub.com/Secret/Repo".into()], 10);
        let a = r.for_key(&conn, "github.com/me/app").unwrap();
        assert!(matches!(a, Resolution::Project { .. }));
        assert_eq!(
            r.for_key(&conn, "github.com/secret/repo").unwrap(),
            Resolution::Excluded
        );
        let mut r2 = Resolver::new(&[], 11);
        assert_eq!(
            r2.for_key(&conn, "github.com/secret/repo").unwrap(),
            Resolution::Excluded,
            "the flag is persisted"
        );
        let n: i64 = conn
            .query_row("SELECT count(*) FROM projects", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn deleted_worktree_dirs_resolve_through_known_repos() {
        let conn = db::open_in_memory().unwrap();
        let mut r = Resolver::new(&[], 10);
        let Resolution::Project { id, .. } = r.for_key(&conn, "github.com/me/app").unwrap() else {
            panic!()
        };
        conn.execute(
            "INSERT INTO repos(path, common_dir, project_id) VALUES('/gone/wt/app', '/gone/app/.git', ?1)",
            [id],
        )
        .unwrap();
        let mut r = Resolver::new(&[], 11);
        let got = r
            .for_dir(&conn, Path::new("/gone/wt/app/crates/x"))
            .unwrap();
        assert_eq!(got.project_id(), Some(id));
        // A sibling that merely shares the prefix is not inside the repo.
        assert_eq!(
            r.for_dir(&conn, Path::new("/gone/wt/app2")).unwrap(),
            Resolution::Unfiled
        );
        assert_eq!(
            r.for_dir(&conn, Path::new("/elsewhere")).unwrap(),
            Resolution::Unfiled
        );
    }

    #[test]
    fn a_run_with_over_20_percent_errors_posts_the_inbox_item_and_a_clean_run_clears_it() {
        let conn = db::open_in_memory().unwrap();
        let mut bad = RunReport {
            seen: 10,
            ..RunReport::default()
        };
        bad.error("missing column time_updated");
        bad.error("x");
        bad.error("y");
        record_run(&conn, "opencode", 100, 5, Ok(&bad)).unwrap();
        let (state, title): (String, String) = conn
            .query_row(
                "SELECT state, title FROM inbox WHERE key='collector-format:opencode'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(state, "open");
        assert!(title.contains("opencode") && title.contains("needs an update"));
        let s = &collector_statuses(&conn).unwrap()[0];
        assert!(s.last_error.as_deref().unwrap().contains("3 of 10"));
        assert_eq!(s.last_ok_at, None);

        let clean = RunReport {
            seen: 10,
            records: 4,
            ..RunReport::default()
        };
        record_run(&conn, "opencode", 200, 5, Ok(&clean)).unwrap();
        let state: String = conn
            .query_row(
                "SELECT state FROM inbox WHERE key='collector-format:opencode'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "done");
        let s = &collector_statuses(&conn).unwrap()[0];
        assert_eq!(
            (s.last_ok_at, s.last_error.clone(), s.runs),
            (Some(200), None, 2)
        );
    }

    #[test]
    fn a_failed_run_keeps_the_last_success() {
        let conn = db::open_in_memory().unwrap();
        record_run(&conn, "git", 100, 1, Ok(&RunReport::default())).unwrap();
        record_run(&conn, "git", 200, 1, Err("database is locked")).unwrap();
        let s = &collector_statuses(&conn).unwrap()[0];
        assert_eq!(s.last_ok_at, Some(100));
        assert_eq!(s.last_run_at, Some(200));
        assert_eq!(s.last_error.as_deref(), Some("database is locked"));
    }

    #[test]
    fn few_records_never_make_a_format_verdict() {
        let conn = db::open_in_memory().unwrap();
        let mut r = RunReport {
            seen: 2,
            ..RunReport::default()
        };
        r.error("a");
        r.error("b");
        record_run(&conn, "cursor", 1, 1, Ok(&r)).unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM inbox", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn clip_respects_char_boundaries() {
        assert_eq!(clip("héllo", 2), "h");
        assert_eq!(clip("abc", 10), "abc");
    }
}

// ---- projects (the `katniss projects` commands)

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ProjectInfo {
    pub id: i64,
    pub key: String,
    pub name: String,
    pub excluded: bool,
    pub commits: i64,
    pub sessions: i64,
    pub prs: i64,
    pub last_ts: Option<i64>,
    pub repos: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FindError {
    NotFound,
    /// More than one project has this name: the keys to choose from.
    Ambiguous(Vec<String>),
}

pub fn list_projects(conn: &Connection) -> rusqlite::Result<Vec<ProjectInfo>> {
    let mut s = conn.prepare(
        "SELECT p.id, p.key, p.name, p.excluded,
           (SELECT count(*) FROM commits c WHERE c.project_id=p.id AND c.superseded_by IS NULL),
           (SELECT count(*) FROM sessions s WHERE s.project_id=p.id),
           (SELECT count(*) FROM prs r WHERE r.project_id=p.id),
           (SELECT max(ts) FROM events e WHERE e.project_id=p.id)
         FROM projects p ORDER BY p.excluded, lower(p.name), p.key",
    )?;
    let mut rows: Vec<ProjectInfo> = s
        .query_map([], |r| {
            Ok(ProjectInfo {
                id: r.get(0)?,
                key: r.get(1)?,
                name: r.get(2)?,
                excluded: r.get(3)?,
                commits: r.get(4)?,
                sessions: r.get(5)?,
                prs: r.get(6)?,
                last_ts: r.get(7)?,
                repos: Vec::new(),
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut rs = conn.prepare("SELECT path FROM repos WHERE project_id=?1 ORDER BY path")?;
    for p in &mut rows {
        p.repos = rs
            .query_map([p.id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
    }
    Ok(rows)
}

/// A project by id, exact key, or name (case-insensitive; must be unambiguous).
pub fn find_project(conn: &Connection, sel: &str) -> rusqlite::Result<Result<i64, FindError>> {
    let sel = sel.trim();
    if let Ok(id) = sel.parse::<i64>() {
        if conn
            .query_row("SELECT 1 FROM projects WHERE id=?1", [id], |_| Ok(()))
            .optional()?
            .is_some()
        {
            return Ok(Ok(id));
        }
    }
    let by_key: Option<i64> = conn
        .query_row(
            "SELECT id FROM projects WHERE lower(key)=lower(?1)",
            [sel],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = by_key {
        return Ok(Ok(id));
    }
    let mut s =
        conn.prepare("SELECT id, key FROM projects WHERE lower(name)=lower(?1) ORDER BY key")?;
    let hits: Vec<(i64, String)> = s
        .query_map([sel], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(match hits.len() {
        0 => Err(FindError::NotFound),
        1 => Ok(hits[0].0),
        _ => Err(FindError::Ambiguous(
            hits.into_iter().map(|h| h.1).collect(),
        )),
    })
}

pub fn rename_project(conn: &Connection, id: i64, name: &str) -> rusqlite::Result<()> {
    conn.execute("UPDATE projects SET name=?2 WHERE id=?1", params![id, name])?;
    Ok(())
}

pub fn set_project_excluded(conn: &Connection, id: i64, excluded: bool) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE projects SET excluded=?2 WHERE id=?1",
        params![id, excluded],
    )?;
    Ok(())
}

#[cfg(test)]
mod project_tests {
    use super::*;
    use crate::db;

    #[test]
    fn find_by_id_key_or_unique_name_and_flag_changes_persist() {
        let conn = db::open_in_memory().unwrap();
        let mut r = Resolver::new(&[], 1);
        r.for_key(&conn, "github.com/me/app").unwrap();
        r.for_key(&conn, "github.com/a/site").unwrap();
        r.for_key(&conn, "github.com/b/site").unwrap();
        let find = |s: &str| find_project(&conn, s).unwrap();
        let id = find("github.com/me/app").unwrap();
        assert_eq!(find("APP"), Ok(id), "name, case-insensitive");
        assert_eq!(find(&id.to_string()), Ok(id));
        assert_eq!(find("nope"), Err(FindError::NotFound));
        assert_eq!(
            find("site"),
            Err(FindError::Ambiguous(vec![
                "github.com/a/site".into(),
                "github.com/b/site".into()
            ]))
        );
        rename_project(&conn, id, "The App").unwrap();
        assert_eq!(find("the app"), Ok(id));
        set_project_excluded(&conn, id, true).unwrap();
        let list = list_projects(&conn).unwrap();
        assert_eq!(list.last().unwrap().name, "The App", "excluded sort last");
        assert!(list.last().unwrap().excluded);
        // A later collector run keeps the name and the exclusion.
        let mut r2 = Resolver::new(&[], 2);
        assert_eq!(
            r2.for_key(&conn, "github.com/me/app").unwrap(),
            Resolution::Excluded
        );
        assert_eq!(find("github.com/me/app"), Ok(id));
        let again = list_projects(&conn).unwrap();
        assert_eq!(again.iter().find(|p| p.id == id).unwrap().name, "The App");
        set_project_excluded(&conn, id, false).unwrap();
        let mut r3 = Resolver::new(&[], 3);
        assert!(matches!(
            r3.for_key(&conn, "github.com/me/app"),
            Ok(Resolution::Project { .. })
        ));
    }
}
