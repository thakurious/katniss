//! Read ops that give an agent the whole picture (A8): projects and features, a day, where a working directory stands,
//! where the time went, and the local stores of Slack, Gmail and Jira. All of it is read from what Katniss already
//! stored (redacted when it was stored); nothing here calls a model or an outside service. Excluded projects never
//! appear.

use chrono::NaiveDate;
use katniss_core::proto::Code;
use katniss_core::store;
use rusqlite::{params_from_iter, types::Value as Sql, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::ask::note_path_in;
use crate::ops::{readable, OpResult};
use crate::state::{now, Daemon};

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn bad(m: impl Into<String>) -> (Code, String) {
    (Code::BadRequest, m.into())
}

fn s<'a>(p: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn limit(p: &Map<String, Value>, default: i64, max: i64) -> i64 {
    p.get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(default)
        .clamp(1, max)
}

/// `YYYY-MM-DD`, `today`, `yesterday` or a phrase like `fri`, `-3d`.
fn day_of(d: &Daemon, word: &str) -> Result<NaiveDate, (Code, String)> {
    let today = d.clock.day_of(now());
    match word {
        "today" => Ok(today),
        "yesterday" => Ok(today - chrono::Duration::days(1)),
        w => NaiveDate::parse_from_str(w, "%Y-%m-%d")
            .ok()
            .or_else(|| katniss_core::dates::parse_phrase(w, today))
            .ok_or_else(|| {
                bad(format!(
                    "{w:?} isn't a day (use YYYY-MM-DD, today or yesterday)"
                ))
            }),
    }
}

/// `[since, until]` as Unix seconds from two day words (both ends inclusive of the whole day).
pub(crate) fn range(
    d: &Daemon,
    p: &Map<String, Value>,
) -> Result<(Option<i64>, Option<i64>), (Code, String)> {
    let since = s(p, "since")
        .map(|w| day_of(d, w).map(|x| d.clock.bounds(x).0))
        .transpose()?;
    let until = s(p, "until")
        .map(|w| day_of(d, w).map(|x| d.clock.bounds(x).1))
        .transpose()?;
    Ok((since, until))
}

fn like(text: &str) -> String {
    format!(
        "%{}%",
        text.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

fn project_id(conn: &Connection, sel: &str) -> Result<i64, (Code, String)> {
    match store::find_project(conn, sel).map_err(internal)? {
        Ok(id) => Ok(id),
        Err(store::FindError::NotFound) => {
            Err((Code::NotFound, format!("no project matches {sel:?}")))
        }
        Err(store::FindError::Ambiguous(keys)) => {
            Err(bad(format!("{sel:?} is ambiguous: {}", keys.join(", "))))
        }
    }
}

fn local_time(d: &Daemon, ts: i64) -> String {
    use chrono::TimeZone;
    d.clock
        .tz
        .timestamp_opt(ts, 0)
        .single()
        .map_or(String::new(), |t| t.format("%Y-%m-%d %H:%M").to_string())
}

// ---- projects and features ------------------------------------------------------------------------------------

/// `features_list {project?, status?, limit?}`: the pieces of work Katniss grouped, newest first.
pub fn features_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let mut sql = String::from(
        "SELECT f.id, p.name, f.slug, f.title, f.status, f.summary, f.first_ts, f.last_ts,
                (SELECT count(*) FROM sessions WHERE feature_id = f.id),
                (SELECT count(*) FROM events WHERE feature_id = f.id AND kind = 'commit'),
                (SELECT count(DISTINCT json_extract(payload, '$.pr')) FROM events
                   WHERE feature_id = f.id AND kind LIKE 'pr\\_%' ESCAPE '\\')
         FROM features f JOIN projects p ON p.id = f.project_id WHERE p.excluded = 0",
    );
    let mut args: Vec<Sql> = Vec::new();
    if let Some(sel) = s(p, "project") {
        args.push(project_id(&conn, sel)?.into());
        sql.push_str(&format!(" AND f.project_id = ?{}", args.len()));
    }
    if let Some(st) = s(p, "status") {
        args.push(st.to_string().into());
        sql.push_str(&format!(" AND f.status = ?{}", args.len()));
    }
    args.push(limit(p, 30, 100).into());
    sql.push_str(&format!(" ORDER BY f.last_ts DESC LIMIT ?{}", args.len()));
    let mut st = conn.prepare(&sql).map_err(internal)?;
    let rows = st
        .query_map(params_from_iter(args.iter()), |r| {
            let last: Option<i64> = r.get(7)?;
            let first: Option<i64> = r.get(6)?;
            Ok(json!({"feature": r.get::<_, i64>(0)?, "project": r.get::<_, String>(1)?, "slug": r.get::<_, String>(2)?,
                "title": r.get::<_, Option<String>>(3)?, "status": r.get::<_, Option<String>>(4)?,
                "summary": r.get::<_, Option<String>>(5)?,
                "first_day": first.map(|t| d.clock.day_key(t)), "last_day": last.map(|t| d.clock.day_key(t)),
                "sessions": r.get::<_, i64>(8)?, "commits": r.get::<_, i64>(9)?, "prs": r.get::<_, i64>(10)?}))
        })
        .map_err(internal)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(internal)?;
    Ok(json!({"features": rows}))
}

/// `day_get {day}`: the Daybook of a day (Markdown, if it was written) with its standup, and what the day held.
pub fn day_get(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let day = day_of(d, s(p, "day").unwrap_or("today"))?;
    let key = day.format("%Y-%m-%d").to_string();
    let conn = d.db();
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT state, standup FROM days WHERE day=?1",
            [&key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(internal)?;
    let note = note_path_in(&conn, &format!("day:{key}"));
    let markdown = note.as_ref().and_then(|rel| {
        std::fs::read_to_string(d.paths.expand(&d.config.vault.path).join(rel))
            .ok()
            .map(|t| readable(&t))
    });
    let (start, end) = d.clock.bounds(day);
    let mut st = conn
        .prepare(
            "SELECT s.id, s.tool, p.name, COALESCE(s.title,''), COALESCE(json_extract(s.summary,'$.outcome'),'')
             FROM sessions s JOIN projects p ON p.id=s.project_id
             WHERE p.excluded=0 AND COALESCE(s.started_at, s.last_at) >= ?1 AND COALESCE(s.started_at, s.last_at) < ?2
             ORDER BY s.started_at LIMIT 60",
        )
        .map_err(internal)?;
    let sessions: Vec<Value> = st
        .query_map([start, end], |r| {
            Ok(json!({"id": r.get::<_, String>(0)?, "tool": r.get::<_, String>(1)?, "project": r.get::<_, String>(2)?,
                      "title": r.get::<_, String>(3)?, "outcome": r.get::<_, String>(4)?}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    let mut cst = conn
        .prepare(
            "SELECT p.name, count(*) FROM commits c JOIN projects p ON p.id=c.project_id
             WHERE p.excluded=0 AND c.superseded_by IS NULL AND c.ts >= ?1 AND c.ts < ?2 GROUP BY p.name",
        )
        .map_err(internal)?;
    let commits: Vec<Value> = cst
        .query_map([start, end], |r| {
            Ok(json!({"project": r.get::<_, String>(0)?, "commits": r.get::<_, i64>(1)?}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    if row.is_none() && markdown.is_none() && sessions.is_empty() && commits.is_empty() {
        return Err((Code::NotFound, format!("nothing is recorded for {key}")));
    }
    Ok(
        json!({"day": key, "state": row.as_ref().and_then(|r| r.0.clone()), "standup": row.and_then(|r| r.1),
              "daybook": markdown, "sessions": sessions, "commits": commits, "note": note,
              "obsidian_url": note.as_deref().map(|n| katniss_core::paths::obsidian_url(&d.config.vault.path, n))}),
    )
}

/// The most a day's timeline lists (Katniss's `timeline` block draws at most 500 rows).
const TIMELINE_MAX: usize = 500;

/// `day_timeline {day}`: what happened on a day, in order: sessions (when they started), meetings, commits and pull
/// requests opened or merged, each `{ts, time, kind, id, title, project, meta}` with `time` the local `HH:MM`. For
/// Katniss's Daybook detail. Excluded projects never appear; titles are what Katniss stored (redacted when stored).
pub fn day_timeline(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let day = day_of(d, s(p, "day").unwrap_or("today"))?;
    let key = day.format("%Y-%m-%d").to_string();
    let (start, end) = d.clock.bounds(day);
    let conn = d.db();
    let mut items: Vec<(i64, Value)> = Vec::new();
    let mut add = |sql: &str, f: &dyn Fn(&rusqlite::Row) -> rusqlite::Result<(i64, Value)>| {
        let mut st = conn.prepare(sql).map_err(internal)?;
        let rows = st
            .query_map([start, end], |r| f(r))
            .map_err(internal)?
            .filter_map(Result::ok);
        items.extend(rows);
        Ok::<(), (Code, String)>(())
    };
    add(
        "SELECT s.id, s.tool, p.name, COALESCE(NULLIF(s.title,''), json_extract(s.summary,'$.outcome'), ''),
                COALESCE(s.started_at, s.last_at)
         FROM sessions s JOIN projects p ON p.id=s.project_id
         WHERE p.excluded=0 AND COALESCE(s.started_at, s.last_at) >= ?1 AND COALESCE(s.started_at, s.last_at) < ?2",
        &|r| {
            let ts: i64 = r.get(4)?;
            Ok((
                ts,
                json!({"kind": "session", "id": r.get::<_, String>(0)?, "tool": r.get::<_, String>(1)?,
                       "project": r.get::<_, String>(2)?, "title": r.get::<_, String>(3)?}),
            ))
        },
    )?;
    add(
        "SELECT id, COALESCE(title,''), started_at, ended_at FROM meetings
         WHERE started_at >= ?1 AND started_at < ?2",
        &|r| {
            let ts: i64 = r.get(2)?;
            let ended: Option<i64> = r.get(3)?;
            Ok((
                ts,
                json!({"kind": "meeting", "id": r.get::<_, String>(0)?, "title": r.get::<_, String>(1)?,
                       "minutes": ended.map(|e| (e - ts).max(0) / 60)}),
            ))
        },
    )?;
    add(
        "SELECT c.sha, p.name, COALESCE(c.subject,''), c.ts FROM commits c JOIN projects p ON p.id=c.project_id
         WHERE p.excluded=0 AND c.superseded_by IS NULL AND c.ts >= ?1 AND c.ts < ?2",
        &|r| {
            let ts: i64 = r.get(3)?;
            Ok((
                ts,
                json!({"kind": "commit", "id": r.get::<_, String>(0)?, "project": r.get::<_, String>(1)?,
                       "title": r.get::<_, String>(2)?}),
            ))
        },
    )?;
    for (col, event) in [("created_at", "opened"), ("merged_at", "merged")] {
        add(
            &format!(
                "SELECT x.id, p.name, COALESCE(x.title,''), x.number, x.{col} FROM prs x JOIN projects p ON p.id=x.project_id
                 WHERE p.excluded=0 AND x.{col} >= ?1 AND x.{col} < ?2"
            ),
            &|r| {
                let ts: i64 = r.get(4)?;
                Ok((
                    ts,
                    json!({"kind": "pr", "id": r.get::<_, String>(0)?, "project": r.get::<_, String>(1)?,
                           "title": r.get::<_, String>(2)?, "number": r.get::<_, Option<i64>>(3)?, "event": event}),
                ))
            },
        )?;
    }
    items.sort_by_key(|(ts, _)| *ts);
    let total = items.len();
    let tz = d.clock.tz;
    let items: Vec<Value> = items
        .into_iter()
        .take(TIMELINE_MAX)
        .map(|(ts, mut v)| {
            use chrono::TimeZone;
            v["ts"] = json!(ts);
            v["time"] = json!(tz
                .timestamp_opt(ts, 0)
                .single()
                .map_or_else(String::new, |t| t.format("%H:%M").to_string()));
            v
        })
        .collect();
    Ok(json!({"day": key, "items": items, "more": total.saturating_sub(TIMELINE_MAX)}))
}

/// `project_context {cwd}`: where a working directory stands: its project, the active features, recent sessions and
/// decisions, and the open todos. For an agent starting work in a repo.
pub fn project_context(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let cwd = s(p, "cwd").ok_or_else(|| bad("\"cwd\" is required"))?;
    let repo = katniss_core::project::resolve_repo(std::path::Path::new(cwd));
    let conn = d.db();
    let pid: Option<(i64, String, String, bool)> = repo.as_ref().and_then(|r| {
        conn.query_row(
            "SELECT id, key, name, excluded FROM projects WHERE key=?1",
            [&r.key],
            |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get::<_, i64>(3)? != 0)),
        )
        .optional()
        .ok()
        .flatten()
    });
    let Some((id, key, name, excluded)) = pid else {
        return Ok(
            json!({"project": null, "note": if repo.is_some() { "Katniss has no history for this repository yet" } else { "this directory isn't inside a git repository" }}),
        );
    };
    if excluded {
        return Ok(json!({"project": null, "note": "this project is excluded from Katniss"}));
    }
    let rows = |sql: &str| -> Result<Vec<Value>, (Code, String)> {
        let mut st = conn.prepare(sql).map_err(internal)?;
        let v = st
            .query_map([id], |r| {
                let n = r.as_ref().column_count();
                let mut o = Map::new();
                for i in 0..n {
                    let name = r.as_ref().column_name(i).unwrap_or("").to_string();
                    let v: Sql = r.get(i)?;
                    o.insert(
                        name,
                        match v {
                            Sql::Null => Value::Null,
                            Sql::Integer(x) => json!(x),
                            Sql::Real(x) => json!(x),
                            Sql::Text(t) => json!(t),
                            Sql::Blob(_) => Value::Null,
                        },
                    );
                }
                Ok(Value::Object(o))
            })
            .map_err(internal)?
            .filter_map(Result::ok)
            .collect();
        Ok(v)
    };
    let features = rows("SELECT id AS feature, slug, title, status, summary FROM features WHERE project_id=?1 AND status='active' ORDER BY last_ts DESC LIMIT 8")?;
    let sessions = rows("SELECT id, tool, branch, title, started_at, json_extract(summary,'$.goal') AS goal, json_extract(summary,'$.outcome') AS outcome FROM sessions WHERE project_id=?1 AND summary IS NOT NULL ORDER BY started_at DESC LIMIT 6")?;
    let mut decisions: Vec<Value> = Vec::new();
    {
        let mut st = conn
            .prepare("SELECT started_at, title, json_extract(summary,'$.decisions') FROM sessions WHERE project_id=?1 AND summary IS NOT NULL ORDER BY started_at DESC LIMIT 12")
            .map_err(internal)?;
        let mut q = st.query([id]).map_err(internal)?;
        while let Some(r) = q.next().map_err(internal)? {
            let (ts, title, dec): (Option<i64>, Option<String>, Option<String>) = (
                r.get(0).map_err(internal)?,
                r.get(1).map_err(internal)?,
                r.get(2).map_err(internal)?,
            );
            for t in dec
                .and_then(|j| serde_json::from_str::<Vec<String>>(&j).ok())
                .unwrap_or_default()
            {
                decisions.push(
                    json!({"day": ts.map(|t| d.clock.day_key(t)), "session": title, "decision": t}),
                );
            }
        }
        decisions.truncate(15);
    }
    let todos = {
        let mut st = conn
            .prepare("SELECT id, text, status, due FROM todos WHERE project_id=?1 AND status IN ('open','waiting') AND dedupe_of IS NULL ORDER BY COALESCE(due,'9999') LIMIT 15")
            .map_err(internal)?;
        let v: Vec<Value> = st
            .query_map([id], |r| Ok(json!({"todo": r.get::<_, i64>(0)?, "text": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?, "due": r.get::<_, Option<String>>(3)?})))
            .map_err(internal)?
            .filter_map(Result::ok)
            .collect();
        v
    };
    let commits = rows("SELECT sha, subject, ts FROM commits WHERE project_id=?1 AND superseded_by IS NULL ORDER BY ts DESC LIMIT 8")?;
    Ok(
        json!({"project": {"id": id, "key": key, "name": name}, "active_features": features, "recent_sessions": sessions,
              "recent_decisions": decisions, "open_todos": todos, "recent_commits": commits}),
    )
}

/// `activity {since?, until?}`: per project, the minutes in the foreground (not idle) and the sessions and commits of
/// the days from `since` to `until` (default today). Window titles are never stored or shown: only the project and the app.
pub fn activity(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let today = d.clock.day_of(now());
    let from = s(p, "since")
        .map(|w| day_of(d, w))
        .transpose()?
        .unwrap_or(today);
    let to = s(p, "until")
        .map(|w| day_of(d, w))
        .transpose()?
        .unwrap_or(from);
    let (from, to) = (from.min(to), from.max(to));
    let (start, end) = (d.clock.bounds(from).0, d.clock.bounds(to).1);
    let conn = d.db();
    let mut st = conn
        .prepare(
            "SELECT p.name,
                    COALESCE((SELECT sum(MIN(w.end, ?2) - MAX(w.start, ?1)) FROM window_spans w
                              WHERE w.project_id=p.id AND w.idle=0 AND w.end > ?1 AND w.start < ?2), 0),
                    (SELECT count(*) FROM sessions s WHERE s.project_id=p.id AND COALESCE(s.started_at, s.last_at) >= ?1 AND COALESCE(s.started_at, s.last_at) < ?2),
                    (SELECT count(*) FROM commits c WHERE c.project_id=p.id AND c.superseded_by IS NULL AND c.ts >= ?1 AND c.ts < ?2)
             FROM projects p WHERE p.excluded=0",
        )
        .map_err(internal)?;
    let mut rows: Vec<(String, i64, i64, i64)> = st
        .query_map([start, end], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .filter(|r| r.1 > 0 || r.2 > 0 || r.3 > 0)
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1));
    Ok(
        json!({"from": from.format("%Y-%m-%d").to_string(), "to": to.format("%Y-%m-%d").to_string(),
        "projects": rows.iter().map(|(n, secs, s, c)| json!({"project": n, "minutes": secs / 60, "sessions": s, "commits": c})).collect::<Vec<_>>()}),
    )
}

// ---- Slack, Gmail, Jira stores --------------------------------------------------------------------------------

fn conversation_label(kind: &str, name: &str) -> String {
    match kind {
        "im" => format!("DM with {name}"),
        "mpim" => format!("group: {name}"),
        _ => format!("#{name}"),
    }
}

/// `slack_followed {}`: the conversations and people Katniss follows, with how many messages it holds.
pub fn slack_followed(d: &Daemon, _p: &Map<String, Value>) -> OpResult {
    let conn = d.db();
    let mut st = conn
        .prepare(
            "SELECT channel_id, COALESCE(channel_name,''), COALESCE(channel_kind,''), count(*), max(ts_s), min(ts_s)
             FROM slack_messages GROUP BY channel_id ORDER BY max(ts_s) DESC",
        )
        .map_err(internal)?;
    let rows: Vec<Value> = st
        .query_map([], |r| {
            let (id, name, kind): (String, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            Ok(json!({"channel_id": id, "name": conversation_label(&kind, &name), "kind": kind, "messages": r.get::<_, i64>(3)?,
                      "newest": local_time(d, r.get::<_, i64>(4)?), "oldest": local_time(d, r.get::<_, i64>(5)?)}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    let picks = katniss_core::integrations::selected(&conn, "slack").map_err(internal)?;
    Ok(
        json!({"followed": picks.iter().map(|x| json!({"kind": x.kind, "ref": x.reference, "label": x.label})).collect::<Vec<_>>(),
              "conversations": rows}),
    )
}

/// `slack_search {query?, conversation?, person?, mine?, mentions_me?, since?, until?, limit?}`: messages Katniss stored
/// from the conversations it follows, newest first, with permalinks.
pub fn slack_search(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let (since, until) = range(d, p)?;
    let mut sql = String::from(
        "SELECT channel_id, ts, ts_s, COALESCE(channel_name,''), COALESCE(channel_kind,''),
                COALESCE(NULLIF(user_name,''), user_id, ''), mine, mentions_me, text, COALESCE(permalink,''), thread_ts, verdict
         FROM slack_messages WHERE 1=1",
    );
    let mut args: Vec<Sql> = Vec::new();
    // Binds a value and gives its placeholder.
    fn bind(args: &mut Vec<Sql>, v: impl Into<Sql>) -> String {
        args.push(v.into());
        format!("?{}", args.len())
    }
    if let Some(q) = s(p, "query") {
        let n = bind(&mut args, like(q));
        sql.push_str(&format!(" AND text LIKE {n} ESCAPE '\\'"));
    }
    if let Some(c) = s(p, "conversation") {
        let (id, name) = (
            bind(&mut args, c.to_string()),
            bind(&mut args, like(c.trim_start_matches('#'))),
        );
        sql.push_str(&format!(
            " AND (channel_id = {id} OR channel_name LIKE {name} ESCAPE '\\')"
        ));
    }
    if let Some(who) = s(p, "person") {
        let n = bind(&mut args, like(who));
        sql.push_str(&format!(" AND (user_name LIKE {n} ESCAPE '\\' OR (channel_kind = 'im' AND channel_name LIKE {n} ESCAPE '\\'))"));
    }
    if p.get("mine").and_then(Value::as_bool) == Some(true) {
        sql.push_str(" AND mine = 1");
    }
    if p.get("mentions_me").and_then(Value::as_bool) == Some(true) {
        sql.push_str(" AND mentions_me = 1");
    }
    if let Some(t) = since {
        let n = bind(&mut args, t);
        sql.push_str(&format!(" AND ts_s >= {n}"));
    }
    if let Some(t) = until {
        let n = bind(&mut args, t);
        sql.push_str(&format!(" AND ts_s < {n}"));
    }
    args.push(limit(p, 30, 100).into());
    sql.push_str(&format!(
        " ORDER BY ts_s DESC, ts DESC LIMIT ?{}",
        args.len()
    ));
    let conn = d.db();
    let mut st = conn.prepare(&sql).map_err(internal)?;
    let rows: Vec<Value> = st
        .query_map(params_from_iter(args.iter()), |r| {
            let (kind, name): (String, String) = (r.get(4)?, r.get(3)?);
            Ok(json!({"channel_id": r.get::<_, String>(0)?, "ts": r.get::<_, String>(1)?, "time": local_time(d, r.get::<_, i64>(2)?),
                "conversation": conversation_label(&kind, &name), "from": r.get::<_, String>(5)?, "mine": r.get::<_, i64>(6)? == 1,
                "mentions_me": r.get::<_, i64>(7)? == 1, "text": r.get::<_, String>(8)?, "permalink": r.get::<_, String>(9)?,
                "thread_ts": r.get::<_, Option<String>>(10)?, "asked_me_something": r.get::<_, Option<String>>(11)?.map(|v| v == "ask")}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    Ok(json!({"messages": rows}))
}

/// `slack_thread {channel_id, thread_ts}`: a thread in time order.
pub fn slack_thread(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let ch = s(p, "channel_id").ok_or_else(|| bad("\"channel_id\" is required"))?;
    let ts = s(p, "thread_ts").ok_or_else(|| bad("\"thread_ts\" is required"))?;
    let conn = d.db();
    let mut st = conn
        .prepare(
            "SELECT ts, ts_s, COALESCE(NULLIF(user_name,''), user_id, ''), mine, text, COALESCE(permalink,'')
             FROM slack_messages WHERE channel_id=?1 AND (ts=?2 OR thread_ts=?2) ORDER BY ts LIMIT 200",
        )
        .map_err(internal)?;
    let rows: Vec<Value> = st
        .query_map([ch, ts], |r| {
            Ok(json!({"ts": r.get::<_, String>(0)?, "time": local_time(d, r.get::<_, i64>(1)?), "from": r.get::<_, String>(2)?,
                      "mine": r.get::<_, i64>(3)? == 1, "text": r.get::<_, String>(4)?, "permalink": r.get::<_, String>(5)?}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    if rows.is_empty() {
        return Err((
            Code::NotFound,
            "no such thread among the stored messages".into(),
        ));
    }
    Ok(json!({"thread": rows}))
}

fn mail_json(d: &Daemon, r: &rusqlite::Row<'_>, with_body: bool) -> rusqlite::Result<Value> {
    let body: Option<String> = r.get(11)?;
    let mut v = json!({"id": r.get::<_, String>(0)?, "thread": r.get::<_, String>(1)?, "time": local_time(d, r.get::<_, i64>(2)?),
        "from": r.get::<_, Option<String>>(3)?, "from_name": r.get::<_, Option<String>>(4)?, "to": r.get::<_, Option<String>>(5)?,
        "subject": r.get::<_, Option<String>>(6)?, "snippet": r.get::<_, Option<String>>(7)?, "verdict": r.get::<_, Option<String>>(8)?,
        "reason": r.get::<_, Option<String>>(9)?, "sent": r.get::<_, i64>(10)? == 1, "url": r.get::<_, Option<String>>(12)?});
    if with_body {
        v["body"] = json!(body);
    }
    Ok(v)
}

const MAIL_COLS: &str = "id, thread_id, ts, from_addr, from_name, to_addrs, subject, snippet, verdict, reason, sent, body, url";

/// `mail_search {query?, from?, verdict?, sent?, include_bulk?, since?, until?, limit?}`: stored mail from the Gmail
/// labels you follow. Marketing and automated mail is left out unless asked for. Bodies are not included: ask
/// `mail_thread` for one conversation.
pub fn mail_search(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let (since, until) = range(d, p)?;
    let mut sql = format!("SELECT {MAIL_COLS} FROM gmail_messages WHERE 1=1");
    let mut args: Vec<Sql> = Vec::new();
    if p.get("include_bulk").and_then(Value::as_bool) != Some(true) {
        sql.push_str(" AND bulk = 0");
    }
    if let Some(q) = s(p, "query") {
        args.push(like(q).into());
        let n = args.len();
        sql.push_str(&format!(" AND (subject LIKE ?{n} ESCAPE '\\' OR body LIKE ?{n} ESCAPE '\\' OR snippet LIKE ?{n} ESCAPE '\\')"));
    }
    if let Some(f) = s(p, "from") {
        args.push(like(f).into());
        let n = args.len();
        sql.push_str(&format!(
            " AND (from_addr LIKE ?{n} ESCAPE '\\' OR from_name LIKE ?{n} ESCAPE '\\')"
        ));
    }
    if let Some(v) = s(p, "verdict") {
        args.push(v.to_string().into());
        sql.push_str(&format!(" AND verdict = ?{}", args.len()));
    }
    match p.get("sent").and_then(Value::as_bool) {
        Some(true) => sql.push_str(" AND sent = 1"),
        Some(false) => sql.push_str(" AND sent = 0"),
        None => {}
    }
    if let Some(t) = since {
        args.push(t.into());
        sql.push_str(&format!(" AND ts >= ?{}", args.len()));
    }
    if let Some(t) = until {
        args.push(t.into());
        sql.push_str(&format!(" AND ts < ?{}", args.len()));
    }
    args.push(limit(p, 30, 100).into());
    sql.push_str(&format!(" ORDER BY ts DESC LIMIT ?{}", args.len()));
    let conn = d.db();
    let mut st = conn.prepare(&sql).map_err(internal)?;
    let rows: Vec<Value> = st
        .query_map(params_from_iter(args.iter()), |r| mail_json(d, r, false))
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    Ok(json!({"mails": rows}))
}

/// `mail_thread {thread}`: every stored mail of one conversation, oldest first, with the bodies kept (not for bulk or
/// sent mail).
pub fn mail_thread(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let t = s(p, "thread").ok_or_else(|| bad("\"thread\" is required"))?;
    let conn = d.db();
    let mut st = conn
        .prepare(&format!(
            "SELECT {MAIL_COLS} FROM gmail_messages WHERE thread_id=?1 ORDER BY ts LIMIT 50"
        ))
        .map_err(internal)?;
    let rows: Vec<Value> = st
        .query_map([t], |r| mail_json(d, r, true))
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    if rows.is_empty() {
        return Err((Code::NotFound, format!("no stored mail in thread {t}")));
    }
    Ok(json!({"thread": rows}))
}

const JIRA_COLS: &str = "j.key, j.summary, j.status, j.status_category, j.issue_type, j.project, j.in_queue, j.due, j.estimate_secs,
    j.remaining_secs, j.spent_secs, j.story_points, j.labels, j.priority, j.sprint_name, j.sprint_state, j.sprint_start, j.sprint_end,
    j.assignee, j.parent_key, j.parent_summary, j.url, j.todo_id,
    (SELECT count(*) FROM pending_actions a WHERE a.state='pending' AND a.integration='jira' AND json_extract(a.payload,'$.key')=j.key),
    j.reporter, j.components, j.fix_versions, j.description";

fn jira_row(d: &Daemon, r: &rusqlite::Row<'_>, full: bool) -> rusqlite::Result<Value> {
    let json_list = |i: usize| -> rusqlite::Result<Value> {
        Ok(r.get::<_, Option<String>>(i)?
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(json!([])))
    };
    let mut v = json!({"key": r.get::<_, String>(0)?, "summary": r.get::<_, String>(1)?, "status": r.get::<_, Option<String>>(2)?,
        "status_category": r.get::<_, Option<String>>(3)?, "type": r.get::<_, Option<String>>(4)?, "project": r.get::<_, Option<String>>(5)?,
        "in_my_sprint": r.get::<_, i64>(6)? == 1, "due": r.get::<_, Option<String>>(7)?,
        "original_estimate_minutes": r.get::<_, Option<i64>>(8)?.map(|s| s / 60), "remaining_estimate_minutes": r.get::<_, Option<i64>>(9)?.map(|s| s / 60),
        "spent_minutes": r.get::<_, Option<i64>>(10)?.map(|s| s / 60), "story_points": r.get::<_, Option<f64>>(11)?, "labels": json_list(12)?,
        "priority": r.get::<_, Option<String>>(13)?,
        "sprint": r.get::<_, Option<String>>(14)?.map(|n| json!({"name": n, "state": r.get::<_, Option<String>>(15).ok().flatten(),
            "start": r.get::<_, Option<i64>>(16).ok().flatten().map(|t| d.clock.day_key(t)), "end": r.get::<_, Option<i64>>(17).ok().flatten().map(|t| d.clock.day_key(t))})),
        "assignee": r.get::<_, Option<String>>(18)?,
        "parent": r.get::<_, Option<String>>(19)?.map(|k| json!({"key": k, "summary": r.get::<_, Option<String>>(20).ok().flatten()})),
        "url": r.get::<_, Option<String>>(21)?, "todo": r.get::<_, Option<i64>>(22)?, "changes_waiting_to_send": r.get::<_, i64>(23)?});
    if full {
        v["reporter"] = json!(r.get::<_, Option<String>>(24)?);
        v["components"] = json_list(25)?;
        v["fix_versions"] = json_list(26)?;
        v["description"] = json!(r.get::<_, Option<String>>(27)?);
    }
    Ok(v)
}

/// `jira_issues {query?, status?, project?, sprint?, label?, priority?, type?, mine?, limit?}`: the issues Katniss holds
/// (those of yours in an active sprint, and ones that left it), with every field Jira has on them, sprint first.
pub fn jira_issues(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let mut sql = format!("SELECT {JIRA_COLS} FROM jira_issues j WHERE 1=1");
    let mut args: Vec<Sql> = Vec::new();
    if let Some(q) = s(p, "query") {
        args.push(like(q).into());
        sql.push_str(&format!(
            " AND (j.summary LIKE ?{0} ESCAPE '\\' OR j.key LIKE ?{0} ESCAPE '\\' OR j.labels LIKE ?{0} ESCAPE '\\' OR j.status LIKE ?{0} ESCAPE '\\' OR j.sprint_name LIKE ?{0} ESCAPE '\\')",
            args.len()
        ));
    }
    if let Some(v) = s(p, "status") {
        args.push(v.to_string().into());
        sql.push_str(&format!(
            " AND (j.status = ?{0} COLLATE NOCASE OR j.status_category = ?{0})",
            args.len()
        ));
    }
    if let Some(v) = s(p, "project") {
        args.push(v.to_uppercase().into());
        sql.push_str(&format!(" AND j.project = ?{}", args.len()));
    }
    if let Some(v) = s(p, "sprint") {
        args.push(like(v).into());
        sql.push_str(&format!(
            " AND j.sprint_name LIKE ?{} ESCAPE '\\'",
            args.len()
        ));
    }
    if let Some(v) = s(p, "label") {
        args.push(like(&format!("\"{v}\"")).into());
        sql.push_str(&format!(" AND j.labels LIKE ?{} ESCAPE '\\'", args.len()));
    }
    if let Some(v) = s(p, "priority") {
        args.push(v.to_string().into());
        sql.push_str(&format!(" AND j.priority = ?{} COLLATE NOCASE", args.len()));
    }
    if let Some(v) = s(p, "type") {
        args.push(v.to_string().into());
        sql.push_str(&format!(
            " AND j.issue_type = ?{} COLLATE NOCASE",
            args.len()
        ));
    }
    // `mine` (or nothing said): what is in your active sprint now; `all` also lists issues that left it.
    if p.get("mine").and_then(Value::as_bool) != Some(false)
        && p.get("all").and_then(Value::as_bool) != Some(true)
    {
        sql.push_str(" AND j.in_queue = 1");
    }
    args.push(limit(p, 100, 200).into());
    sql.push_str(&format!(
        " ORDER BY j.in_queue DESC, COALESCE(j.sprint_start, 0) DESC, j.sprint_name,
          CASE j.status_category WHEN 'indeterminate' THEN 0 WHEN 'new' THEN 1 ELSE 2 END, j.key LIMIT ?{}",
        args.len()
    ));
    let conn = d.db();
    let mut st = conn.prepare(&sql).map_err(internal)?;
    let rows: Vec<Value> = st
        .query_map(params_from_iter(args.iter()), |r| jira_row(d, r, false))
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    let mut sprints: Vec<Value> = Vec::new();
    for r in &rows {
        if let Some(n) = r["sprint"]["name"].as_str() {
            if !sprints.iter().any(|x| x["name"] == n) {
                sprints.push(r["sprint"].clone());
            }
        }
    }
    Ok(json!({"issues": rows, "sprints": sprints}))
}

/// `jira_issue {key}`: one issue with every field, the time logged on it here and in Jira, and what waits to be sent.
pub fn jira_issue(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let key = s(p, "key")
        .ok_or_else(|| bad("\"key\" is required"))?
        .to_uppercase();
    let conn = d.db();
    let issue = conn
        .query_row(
            &format!("SELECT {JIRA_COLS} FROM jira_issues j WHERE j.key=?1"),
            [&key],
            |r| jira_row(d, r, true),
        )
        .optional()
        .map_err(internal)?
        .ok_or_else(|| (Code::NotFound, format!("Katniss holds no issue {key}")))?;
    let mut st = conn
        .prepare(
            "SELECT e.day, e.seconds, COALESCE(e.note,''), e.source, e.external_id FROM time_entries e JOIN todos t ON t.id=e.todo_id
             WHERE t.jira=?1 ORDER BY e.day DESC, e.id DESC LIMIT 40",
        )
        .map_err(internal)?;
    let time: Vec<Value> = st
        .query_map([&key], |r| {
            Ok(json!({"day": r.get::<_, String>(0)?, "minutes": r.get::<_, i64>(1)? / 60, "note": r.get::<_, String>(2)?,
                      "source": r.get::<_, String>(3)?, "in_jira": r.get::<_, Option<String>>(4)?.is_some()}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    let mut st = conn
        .prepare(
            "SELECT id, kind, title, preview, created_by FROM pending_actions
             WHERE state='pending' AND integration='jira' AND json_extract(payload,'$.key')=?1 ORDER BY id",
        )
        .map_err(internal)?;
    let waiting: Vec<Value> = st
        .query_map([&key], |r| {
            Ok(json!({"action": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "title": r.get::<_, String>(2)?,
                      "preview": r.get::<_, String>(3)?, "made_by": r.get::<_, String>(4)?}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    Ok(json!({"issue": issue, "time": time, "waiting_to_send": waiting}))
}

// ---- sessions, commits, PRs -----------------------------------------------------------------------------------

/// `session_turns {session, role?, offset?, limit?}`: what was said in a coding-agent session, in order, as Katniss
/// stored it (redacted when stored). Sessions of excluded projects are not readable.
pub fn session_turns(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let id = s(p, "session")
        .ok_or_else(|| bad("\"session\" (a session id such as claude:abc) is required"))?;
    let conn = d.db();
    /// `(tool, title, branch, project)` of a session.
    type Head = (String, Option<String>, Option<String>, Option<String>);
    let head: Option<Head> = conn
        .query_row(
            "SELECT s.tool, s.title, s.branch, p.name FROM sessions s LEFT JOIN projects p ON p.id=s.project_id
             WHERE s.id=?1 AND COALESCE(p.excluded,0)=0",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(internal)?;
    let Some((tool, title, branch, project)) = head else {
        return Err((Code::NotFound, format!("no session {id}")));
    };
    let mut sql = String::from("SELECT ts, role, text FROM session_turns WHERE session_id=?1");
    let mut args: Vec<Sql> = vec![id.to_string().into()];
    if let Some(role) = s(p, "role") {
        args.push(role.to_string().into());
        sql.push_str(&format!(" AND role=?{}", args.len()));
    }
    args.push(limit(p, 40, 200).into());
    let n_limit = args.len();
    args.push(
        p.get("offset")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0)
            .into(),
    );
    sql.push_str(&format!(
        " ORDER BY ts, uid LIMIT ?{n_limit} OFFSET ?{}",
        args.len()
    ));
    let mut st = conn.prepare(&sql).map_err(internal)?;
    let turns: Vec<Value> = st
        .query_map(params_from_iter(args.iter()), |r| {
            Ok(json!({"time": r.get::<_, Option<i64>>(0)?.map(|t| local_time(d, t)), "role": r.get::<_, String>(1)?, "text": r.get::<_, String>(2)?}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    let total: i64 = conn
        .query_row(
            "SELECT count(*) FROM session_turns WHERE session_id=?1",
            [id],
            |r| r.get(0),
        )
        .map_err(internal)?;
    Ok(
        json!({"session": id, "tool": tool, "title": title, "branch": branch, "project": project, "total_turns": total, "turns": turns}),
    )
}

/// `commits_list {project?, text?, since?, until?, limit?}`: commits Katniss saw, newest first (a rewritten copy is hidden).
pub fn commits_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let (since, until) = range(d, p)?;
    let mut sql = String::from(
        "SELECT c.sha, p.name, c.ts, c.subject, c.body, c.files, c.insertions, c.deletions, c.branches, c.by_agent
         FROM commits c JOIN projects p ON p.id=c.project_id WHERE p.excluded=0 AND c.superseded_by IS NULL",
    );
    let mut args: Vec<Sql> = Vec::new();
    if let Some(sel) = s(p, "project") {
        let id = project_id(&d.db(), sel)?;
        args.push(id.into());
        sql.push_str(&format!(" AND c.project_id=?{}", args.len()));
    }
    if let Some(t) = s(p, "text") {
        args.push(like(t).into());
        sql.push_str(&format!(
            " AND (c.subject LIKE ?{0} ESCAPE '\\' OR c.body LIKE ?{0} ESCAPE '\\')",
            args.len()
        ));
    }
    if let Some(t) = since {
        args.push(t.into());
        sql.push_str(&format!(" AND c.ts >= ?{}", args.len()));
    }
    if let Some(t) = until {
        args.push(t.into());
        sql.push_str(&format!(" AND c.ts < ?{}", args.len()));
    }
    args.push(limit(p, 30, 100).into());
    sql.push_str(&format!(" ORDER BY c.ts DESC LIMIT ?{}", args.len()));
    let conn = d.db();
    let mut st = conn.prepare(&sql).map_err(internal)?;
    let rows: Vec<Value> = st
        .query_map(params_from_iter(args.iter()), |r| {
            Ok(json!({"sha": r.get::<_, String>(0)?, "project": r.get::<_, String>(1)?, "time": local_time(d, r.get::<_, i64>(2)?),
                "subject": r.get::<_, Option<String>>(3)?, "body": r.get::<_, Option<String>>(4)?, "files": r.get::<_, Option<i64>>(5)?,
                "insertions": r.get::<_, Option<i64>>(6)?, "deletions": r.get::<_, Option<i64>>(7)?,
                "branches": r.get::<_, Option<String>>(8)?, "by_agent": r.get::<_, i64>(9)? == 1}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    Ok(json!({"commits": rows}))
}

/// `prs_list {project?, state?, text?, limit?}`: pull requests, newest first.
pub fn prs_list(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let mut sql = String::from(
        "SELECT r.id, p.name, r.number, r.title, r.state, r.author, r.branch, r.base, r.created_at, r.merged_at, r.url, r.review_state, r.additions, r.deletions
         FROM prs r JOIN projects p ON p.id=r.project_id WHERE p.excluded=0",
    );
    let mut args: Vec<Sql> = Vec::new();
    if let Some(sel) = s(p, "project") {
        let id = project_id(&d.db(), sel)?;
        args.push(id.into());
        sql.push_str(&format!(" AND r.project_id=?{}", args.len()));
    }
    if let Some(st) = s(p, "state") {
        args.push(st.to_string().into());
        sql.push_str(&format!(" AND r.state=?{}", args.len()));
    }
    if let Some(t) = s(p, "text") {
        args.push(like(t).into());
        sql.push_str(&format!(
            " AND (r.title LIKE ?{0} ESCAPE '\\' OR r.body LIKE ?{0} ESCAPE '\\')",
            args.len()
        ));
    }
    args.push(limit(p, 30, 100).into());
    sql.push_str(&format!(
        " ORDER BY COALESCE(r.updated_at, r.created_at) DESC LIMIT ?{}",
        args.len()
    ));
    let conn = d.db();
    let mut st = conn.prepare(&sql).map_err(internal)?;
    let rows: Vec<Value> = st
        .query_map(params_from_iter(args.iter()), |r| {
            Ok(json!({"id": r.get::<_, String>(0)?, "project": r.get::<_, String>(1)?, "number": r.get::<_, i64>(2)?,
                "title": r.get::<_, Option<String>>(3)?, "state": r.get::<_, Option<String>>(4)?, "author": r.get::<_, Option<String>>(5)?,
                "branch": r.get::<_, Option<String>>(6)?, "base": r.get::<_, Option<String>>(7)?,
                "opened": r.get::<_, Option<i64>>(8)?.map(|t| local_time(d, t)), "merged": r.get::<_, Option<i64>>(9)?.map(|t| local_time(d, t)),
                "url": r.get::<_, Option<String>>(10)?, "review": r.get::<_, Option<String>>(11)?,
                "additions": r.get::<_, Option<i64>>(12)?, "deletions": r.get::<_, Option<i64>>(13)?}))
        })
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    Ok(json!({"prs": rows}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;
    use katniss_core::config::Config;
    use katniss_core::paths::Paths;

    fn daemon(name: &str) -> Daemon {
        let root =
            std::env::temp_dir().join(format!("katnissd-agentops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = Config::default();
        cfg.vault.path = root.join("vault").display().to_string();
        let conn = katniss_core::db::open_in_memory().unwrap();
        conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0)", []).unwrap();
        conn.execute("INSERT INTO projects(id, key, name, excluded, created_at) VALUES(2,'github.com/o/secret','secret',1,0)", []).unwrap();
        Daemon::new(
            Paths::under(&root),
            cfg,
            katniss_core::day::DayClock::new(
                chrono_tz::Asia::Kolkata,
                NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
            conn,
        )
    }

    fn day_param(day: &str) -> Map<String, Value> {
        json!({ "day": day }).as_object().cloned().unwrap()
    }

    #[test]
    fn a_day_timeline_is_sessions_meetings_commits_and_prs_in_local_order() {
        let d = daemon("timeline");
        let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
        let (start, end) = d.clock.bounds(day);
        // The day starts at 04:00 local.
        let at = |h: i64, m: i64| start + (h - 4) * 3600 + m * 60;
        {
            let c = d.db();
            c.execute("INSERT INTO sessions(id, tool, project_id, title, started_at, last_at) VALUES('claude:a','claude',1,'Mandate retry flow',?1,?1)", [at(9, 30)]).unwrap();
            c.execute("INSERT INTO sessions(id, tool, project_id, title, started_at, last_at) VALUES('claude:x','claude',2,'Secret work',?1,?1)", [at(10, 0)]).unwrap();
            c.execute("INSERT INTO sessions(id, tool, project_id, title, started_at, last_at) VALUES('claude:old','claude',1,'Yesterday',?1,?1)", [start - 60]).unwrap();
            c.execute("INSERT INTO meetings(id, title, started_at, ended_at, state) VALUES('mt1','Weekly sync',?1,?2,'done')", [at(11, 0), at(11, 32)]).unwrap();
            c.execute("INSERT INTO commits(sha, project_id, ts, subject) VALUES('abc',1,?1,'Retry mandates')", [at(12, 5)]).unwrap();
            c.execute("INSERT INTO commits(sha, project_id, ts, subject, superseded_by) VALUES('old',1,?1,'Rebased away','abc')", [at(12, 0)]).unwrap();
            c.execute("INSERT INTO prs(id, project_id, number, title, created_at, merged_at) VALUES('gh/o/ledger#7',1,7,'Mandate retries',?1,?2)", [at(13, 0), end + 10]).unwrap();
        }
        let v = day_timeline(&d, &day_param("2026-11-24")).unwrap();
        let items = v["items"].as_array().unwrap();
        let seen: Vec<(&str, &str, &str)> = items
            .iter()
            .map(|i| {
                (
                    i["time"].as_str().unwrap(),
                    i["kind"].as_str().unwrap(),
                    i["title"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("09:30", "session", "Mandate retry flow"),
                ("11:00", "meeting", "Weekly sync"),
                ("12:05", "commit", "Retry mandates"),
                ("13:00", "pr", "Mandate retries"),
            ],
            "the excluded project, the rebased commit, yesterday and a merge after the day are not on it"
        );
        assert_eq!(items[1]["minutes"], 32);
        assert_eq!(items[3]["event"], "opened");
        assert_eq!(items[0]["project"], "ledger");
        assert_eq!(v["more"], 0);
        // Asked twice, the same answer.
        assert_eq!(v, day_timeline(&d, &day_param("2026-11-24")).unwrap());
        assert!(day_timeline(&d, &day_param("not a day")).is_err());
        // A day with nothing is an empty timeline, not an error.
        assert_eq!(
            day_timeline(&d, &day_param("2026-10-01")).unwrap()["items"],
            json!([])
        );
    }
}
