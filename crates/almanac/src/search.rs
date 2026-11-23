//! `almanac search <words>` (PLAN A3.5): keyword search over everything indexed (sessions, commits,
//! PRs). Opens the database read-only, so it works whether or not the daemon is running; the daemon
//! keeps the index current.

use std::process::ExitCode;

use almanac_core::config::Config;
use almanac_core::day::DayClock;
use almanac_core::paths::Paths;
use almanac_core::store;
use almanac_index::{hybrid, Filters, Hit};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

pub struct Args {
    pub query: String,
    pub project: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub kinds: Vec<String>,
    pub limit: usize,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// `7d` (days ago) or `2026-11-18` (that local day's start).
fn when(spec: &str, clock: &DayClock, now: i64) -> anyhow::Result<i64> {
    if let Some(n) = spec.strip_suffix('d').and_then(|n| n.parse::<i64>().ok()) {
        return Ok(now - n * 86_400);
    }
    let day = chrono::NaiveDate::parse_from_str(spec, "%Y-%m-%d")
        .map_err(|_| anyhow::anyhow!("{spec:?} isn't a date: use YYYY-MM-DD or 7d"))?;
    Ok(clock.bounds(day).0)
}

pub fn run(cli: &crate::Cli, paths: &Paths, a: Args) -> anyhow::Result<ExitCode> {
    anyhow::ensure!(!a.query.trim().is_empty(), "say what to search for");
    let db = paths.db_file();
    anyhow::ensure!(
        db.exists(),
        "{} doesn't exist yet; start almanacd first (`systemctl --user start almanacd`)",
        db.display()
    );
    let config = Config::load(&paths.config_file())?;
    let clock = DayClock::new(
        config.timezone().map_err(anyhow::Error::msg)?,
        config.day_starts_at(),
    );
    let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let t = now();
    let mut f = Filters {
        limit: a.limit,
        kinds: a.kinds,
        ..Filters::default()
    };
    if let Some(p) = &a.project {
        f.project_id = Some(match store::find_project(&conn, p)? {
            Ok(id) => id,
            Err(store::FindError::NotFound) => anyhow::bail!("no project matches {p:?}"),
            Err(store::FindError::Ambiguous(keys)) => {
                anyhow::bail!("{p:?} is ambiguous: {}", keys.join(", "))
            }
        });
    }
    if let Some(s) = &a.since {
        f.since = Some(when(s, &clock, t)?);
    }
    if let Some(s) = &a.until {
        f.until = Some(when(s, &clock, t)?);
    }
    // The query's vector comes from Trowel when it is running; otherwise this is keyword search.
    let qvec = almanac_index::embed::query_vector(&a.query, std::time::Duration::from_secs(5));
    let hits = hybrid(
        &conn,
        &a.query,
        &f,
        qvec.as_ref().map(|(m, v)| (m.as_str(), v.as_slice())),
        t,
    )?;
    let mode = if qvec.is_some() { "hybrid" } else { "keyword" };
    let v = json!({"query": a.query, "hits": hits.iter().map(|h| json!({
        "kind": h.kind, "id": h.id, "project": h.project, "ts": h.ts, "day": clock.day_key(h.ts),
        "title": h.title, "snippet": h.snippet, "score": h.score})).collect::<Vec<Value>>(),
        "mode": mode});
    crate::print(cli.json, &v, || text(&hits, &clock, mode));
    Ok(if hits.is_empty() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn text(hits: &[Hit], clock: &DayClock, mode: &str) -> String {
    if hits.is_empty() {
        return format!("No matches ({mode} search).\n");
    }
    let mut o = String::new();
    for h in hits {
        o.push_str(&format!(
            "{}  {:<7} {:<22} {}\n    {}\n",
            clock.day_key(h.ts),
            h.kind,
            h.project.as_deref().unwrap_or("-"),
            h.title,
            h.snippet
        ));
    }
    o.push_str(&format!(
        "\n({})\n",
        if mode == "hybrid" {
            "keyword and meaning"
        } else {
            "keyword search only: Trowel isn't running"
        }
    ));
    o
}
