//! `almanac features` (PLAN A3.4): the pieces of work Almanac has grouped, newest first.

use std::process::ExitCode;

use almanac_core::config::Config;
use almanac_core::day::DayClock;
use almanac_core::paths::Paths;
use almanac_core::store;
use rusqlite::{params_from_iter, types::Value as Sql, Connection, OpenFlags};
use serde_json::{json, Value};

pub fn run(
    cli: &crate::Cli,
    paths: &Paths,
    project: Option<String>,
    status: Vec<String>,
    limit: usize,
) -> anyhow::Result<ExitCode> {
    let db = paths.db_file();
    anyhow::ensure!(
        db.exists(),
        "{} doesn't exist yet; start almanacd first",
        db.display()
    );
    let config = Config::load(&paths.config_file())?;
    let clock = DayClock::new(
        config.timezone().map_err(anyhow::Error::msg)?,
        config.day_starts_at(),
    );
    let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let mut sql = String::from(
        "SELECT f.id, p.name, f.slug, f.title, f.status, f.first_ts, f.last_ts,
                (SELECT count(*) FROM sessions WHERE feature_id = f.id),
                (SELECT count(*) FROM events WHERE feature_id = f.id AND kind = 'commit'),
                (SELECT count(DISTINCT json_extract(payload, '$.pr')) FROM events
                   WHERE feature_id = f.id AND kind LIKE 'pr\\_%' ESCAPE '\\')
         FROM features f JOIN projects p ON p.id = f.project_id WHERE p.excluded = 0",
    );
    let mut args: Vec<Sql> = Vec::new();
    if let Some(sel) = &project {
        let id = match store::find_project(&conn, sel)? {
            Ok(id) => id,
            Err(store::FindError::NotFound) => anyhow::bail!("no project matches {sel:?}"),
            Err(store::FindError::Ambiguous(keys)) => {
                anyhow::bail!("{sel:?} is ambiguous: {}", keys.join(", "))
            }
        };
        args.push(id.into());
        sql.push_str(&format!(" AND f.project_id = ?{}", args.len()));
    }
    if !status.is_empty() {
        let marks: Vec<String> = status
            .iter()
            .map(|s| {
                args.push(s.clone().into());
                format!("?{}", args.len())
            })
            .collect();
        sql.push_str(&format!(" AND f.status IN ({})", marks.join(",")));
    }
    args.push((limit as i64).into());
    sql.push_str(&format!(" ORDER BY f.last_ts DESC LIMIT ?{}", args.len()));
    let mut s = conn.prepare(&sql)?;
    let rows: Vec<Value> = s
        .query_map(params_from_iter(args), |r| {
            let (first, last): (Option<i64>, Option<i64>) = (r.get(5)?, r.get(6)?);
            Ok(json!({
                "id": r.get::<_, i64>(0)?, "project": r.get::<_, String>(1)?, "slug": r.get::<_, String>(2)?,
                "title": r.get::<_, Option<String>>(3)?, "status": r.get::<_, Option<String>>(4)?,
                "first_day": first.map(|t| clock.day_key(t)), "last_day": last.map(|t| clock.day_key(t)),
                "sessions": r.get::<_, i64>(7)?, "commits": r.get::<_, i64>(8)?, "prs": r.get::<_, i64>(9)?,
            }))
        })?
        .collect::<Result<_, _>>()?;
    let v = json!({"features": rows});
    crate::print(cli.json, &v, || {
        if rows.is_empty() {
            return "No features yet.\n".into();
        }
        let mut o = String::new();
        for f in &rows {
            o.push_str(&format!(
                "{:<9} {:<10} {:<20} {:<16} {} sessions {} commits {} PRs  {} → {}\n    {}\n",
                f["status"].as_str().unwrap_or("-"),
                f["last_day"].as_str().unwrap_or("-"),
                f["project"].as_str().unwrap_or("-"),
                f["slug"].as_str().unwrap_or("-"),
                f["sessions"],
                f["commits"],
                f["prs"],
                f["first_day"].as_str().unwrap_or("-"),
                f["last_day"].as_str().unwrap_or("-"),
                f["title"].as_str().unwrap_or(""),
            ));
        }
        o
    });
    Ok(ExitCode::SUCCESS)
}
