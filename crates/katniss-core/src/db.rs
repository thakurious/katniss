//! `katniss.sqlite` (PLAN A1.2): WAL, foreign keys on, numbered migrations applied in one transaction
//! each, `schema_version` in `meta`.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

/// `(version, name, sql)`, in order. Never edit a released migration; add a new one.
const MIGRATIONS: &[(u32, &str, &str)] = &[
    (1, "init", include_str!("../migrations/001_init.sql")),
    (
        2,
        "collectors",
        include_str!("../migrations/002_collectors.sql"),
    ),
    (
        3,
        "embeddings",
        include_str!("../migrations/003_embeddings.sql"),
    ),
    (4, "asks", include_str!("../migrations/004_asks.sql")),
    (5, "todos", include_str!("../migrations/005_todos.sql")),
    (
        6,
        "meetings",
        include_str!("../migrations/006_meetings.sql"),
    ),
    (
        7,
        "meeting_review",
        include_str!("../migrations/007_meeting_review.sql"),
    ),
    (
        8,
        "meeting_details",
        include_str!("../migrations/008_meeting_details.sql"),
    ),
    (
        9,
        "calendar",
        include_str!("../migrations/009_calendar.sql"),
    ),
    (
        10,
        "speakers",
        include_str!("../migrations/010_speakers.sql"),
    ),
    (11, "worklog", include_str!("../migrations/011_worklog.sql")),
    (
        12,
        "no_calendar",
        include_str!("../migrations/012_no_calendar.sql"),
    ),
    (
        13,
        "integrations",
        include_str!("../migrations/013_integrations.sql"),
    ),
    (
        14,
        "jira_fields",
        include_str!("../migrations/014_jira_fields.sql"),
    ),
    (
        15,
        "todo_links",
        include_str!("../migrations/015_todo_links.sql"),
    ),
    (16, "social", include_str!("../migrations/016_social.sql")),
    (17, "katniss", include_str!("../migrations/017_katniss.sql")),
    (
        18,
        "assistant",
        include_str!("../migrations/018_assistant.sql"),
    ),
    (
        19,
        "assistant_lines",
        include_str!("../migrations/019_assistant_lines.sql"),
    ),
    (
        20,
        "assistant_tasks",
        include_str!("../migrations/020_assistant_tasks.sql"),
    ),
    (
        21,
        "assistant_show",
        include_str!("../migrations/021_assistant_show.sql"),
    ),
    (
        22,
        "director",
        include_str!("../migrations/022_director.sql"),
    ),
    (
        23,
        "routines",
        include_str!("../migrations/023_routines.sql"),
    ),
    (24, "phone", include_str!("../migrations/024_phone.sql")),
    (
        25,
        "phone_push",
        include_str!("../migrations/025_phone_push.sql"),
    ),
    (
        26,
        "learning",
        include_str!("../migrations/026_learning.sql"),
    ),
];

pub const LATEST: u32 = MIGRATIONS[MIGRATIONS.len() - 1].0;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(
        "the database is at schema {found}, newer than this Katniss ({LATEST}); update Katniss"
    )]
    TooNew { found: u32 },
    #[error("migration {version} ({name}) failed: {source}")]
    Migration {
        version: u32,
        name: &'static str,
        source: rusqlite::Error,
    },
}

/// Opens (creating with mode 0600 if needed) and migrates the database at `path`.
pub fn open(path: &Path) -> Result<Connection, DbError> {
    if let Some(dir) = path.parent() {
        crate::paths::ensure_private_dir(dir)?;
    }
    if !path.exists() {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .or_else(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => std::fs::File::open(path),
                _ => Err(e),
            })?;
    }
    let mut conn = Connection::open(path)?;
    configure(&conn)?;
    migrate(&mut conn)?;
    Ok(conn)
}

/// An in-memory database at the latest schema, for tests.
pub fn open_in_memory() -> Result<Connection, DbError> {
    let mut conn = Connection::open_in_memory()?;
    configure(&conn)?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    // `journal_mode` returns a row; in-memory databases answer "memory".
    let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;")
}

/// The schema version recorded in `meta`, 0 for an empty database.
pub fn schema_version(conn: &Connection) -> rusqlite::Result<u32> {
    let has_meta: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta')",
        [],
        |r| r.get(0),
    )?;
    if !has_meta {
        return Ok(0);
    }
    let v: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key='schema_version'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(v.and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// Applies every migration newer than the database. Running it again is a no-op.
pub fn migrate(conn: &mut Connection) -> Result<u32, DbError> {
    let current = schema_version(conn)?;
    if current > LATEST {
        return Err(DbError::TooNew { found: current });
    }
    for &(version, name, sql) in MIGRATIONS.iter().filter(|m| m.0 > current) {
        let tx = conn.transaction()?;
        let step = tx.execute_batch(sql).and_then(|()| {
            tx.execute(
                "INSERT INTO meta(key, value) VALUES('schema_version', ?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [version.to_string()],
            )
        });
        if let Err(source) = step {
            return Err(DbError::Migration {
                version,
                name,
                source,
            });
        }
        tx.commit()?;
    }
    Ok(LATEST)
}

/// `PRAGMA quick_check`; `Ok(())` when the database is sound, else the first problems reported.
pub fn quick_check(conn: &Connection) -> rusqlite::Result<Result<(), String>> {
    let mut stmt = conn.prepare("PRAGMA quick_check")?;
    let rows: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(if rows == ["ok"] {
        Ok(())
    } else {
        Err(rows.join("; "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables(conn: &Connection) -> Vec<String> {
        let mut s = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'chunks_fts_%' ORDER BY name")
            .unwrap();
        s.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn empty_database_migrates_to_latest() {
        let conn = open_in_memory().unwrap();
        assert_eq!(schema_version(&conn).unwrap(), LATEST);
        let t = tables(&conn);
        for name in [
            "meta",
            "projects",
            "repos",
            "watermarks",
            "events",
            "commits",
            "prs",
            "sessions",
            "features",
            "meetings",
            "segments",
            "speakers",
            "people",
            "todos",
            "chunks",
            "chunks_fts",
            "chunk_vecs",
            "days",
            "jobs",
            "llm_usage",
            "inbox",
            "window_spans",
            "glossary",
            "vault_files",
            "canvas_layout",
            "asks",
        ] {
            assert!(t.iter().any(|x| x == name), "missing table {name}");
        }
        assert_eq!(quick_check(&conn).unwrap(), Ok(()));
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
    }

    #[test]
    fn migrating_twice_is_a_no_op() {
        let mut conn = open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO projects(key, name, created_at) VALUES('github.com/a/b', 'b', 1)",
            [],
        )
        .unwrap();
        assert_eq!(migrate(&mut conn).unwrap(), LATEST);
        let n: i64 = conn
            .query_row("SELECT count(*) FROM projects", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn fixture_database_keeps_its_rows() {
        // A v1 database with data, as an older Katniss left it.
        let dir = std::env::temp_dir().join(format!("katniss-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("katniss.sqlite");
        {
            let mut conn = Connection::open({
                crate::paths::ensure_private_dir(&dir).unwrap();
                &path
            })
            .unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute_batch(MIGRATIONS[0].2).unwrap();
            tx.execute_batch(include_str!("../tests/fixtures/db_v1_rows.sql"))
                .unwrap();
            tx.commit().unwrap();
        }
        let conn = open(&path).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), LATEST);
        let (events, hits): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT count(*) FROM events),
                        (SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH 'hinglish')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(events, 2);
        assert_eq!(hits, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_newer_database_is_refused() {
        let mut conn = open_in_memory().unwrap();
        conn.execute(
            "UPDATE meta SET value=?1 WHERE key='schema_version'",
            [(LATEST + 1).to_string()],
        )
        .unwrap();
        assert!(matches!(migrate(&mut conn), Err(DbError::TooNew { .. })));
    }

    #[test]
    fn database_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("katniss-perm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("data/katniss.sqlite");
        drop(open(&path).unwrap());
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fts_follows_chunk_updates_and_deletes() {
        let conn = open_in_memory().unwrap();
        conn.execute(
            "INSERT INTO chunks(id, entity_type, entity_id, title, text) VALUES(1,'session','s','t','kal meeting hai')",
            [],
        )
        .unwrap();
        let count = |q: &str| -> i64 {
            conn.query_row(
                "SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH ?1",
                [q],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(count("meeting"), 1);
        conn.execute("UPDATE chunks SET text='release notes' WHERE id=1", [])
            .unwrap();
        assert_eq!(count("meeting"), 0);
        assert_eq!(count("release"), 1);
        conn.execute("DELETE FROM chunks WHERE id=1", []).unwrap();
        assert_eq!(count("release"), 0);
    }
}
