//! The usage report (PLAN §1.7): how much of the Claude subscription is used, where a bulk, a synthesis and an
//! interactive call would go now, and what Katniss sent in the last days. Shared by `katniss usage` and the daemon's
//! `usage` op (docs/VOICE.md V1). The one network request is the usage endpoint (cached 60 s inside the client).

use katniss_core::config::Config;
use katniss_core::paths::Paths;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use crate::usage::{route, Class, Route};
use crate::{group, summarize, Client, Utilization};

pub struct UsageReport {
    pub json: Value,
    pub util: Option<Utilization>,
    /// The last utilization a call recorded: `(when, fraction)`.
    pub last_reading: Option<(i64, f64)>,
    /// `(bulk | synthesis | ask, where it would go)`.
    pub routes: Vec<(&'static str, String)>,
}

pub fn usage(config: &Config, paths: &Paths, days: u32, t: i64) -> rusqlite::Result<UsageReport> {
    let client = Client::new(&config.llm, paths);
    let util = client.utilization(t);
    let fallback_ok = fallback_available(&client);
    let routes: Vec<(&'static str, String)> = [
        ("bulk", Class::Bulk),
        ("synthesis", Class::Synth),
        ("ask", Class::Interactive),
    ]
    .into_iter()
    .map(|(name, class)| {
        let r = route(class, util.as_ref(), &config.llm, fallback_ok, 0, false, t);
        (name, describe(r, t))
    })
    .collect();

    let db = paths.db_file();
    let mut grouping: Option<i64> = None;
    let mut last_reading: Option<(i64, f64)> = None;
    let (rows, pending) = if db.exists() {
        let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        grouping = group::estimate_calls(&conn).ok();
        // The usage endpoint answers 429 when polled often; the daemon's last call recorded a reading.
        last_reading = conn
            .query_row(
                "SELECT ts, utilization FROM llm_usage WHERE utilization IS NOT NULL ORDER BY ts DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        (
            usage_rows(&conn, t - i64::from(days) * 86_400)?,
            summarize::count_pending(&conn).ok(),
        )
    } else {
        (Vec::new(), None)
    };
    let five_hour = util
        .as_ref()
        .and_then(|u| u.five_hour)
        .or(last_reading.map(|(_, u)| u));
    let calls: i64 = rows.iter().map(|r| r["calls"].as_i64().unwrap_or(0)).sum();
    let said = format!(
        "{}Katniss made {} model call{} in the last {} day{}.",
        five_hour.map_or(String::new(), |f| format!(
            "You've used {:.0} percent of your five-hour Claude window. ",
            f * 100.0
        )),
        calls,
        if calls == 1 { "" } else { "s" },
        days,
        if days == 1 { "" } else { "s" },
    );
    let json = json!({
        "enabled": config.llm.enabled,
        "utilization": util.as_ref().map(|u| json!({
            "five_hour": u.five_hour, "seven_day": u.seven_day,
            "five_hour_resets": u.five_hour_resets, "seven_day_resets": u.seven_day_resets})),
        "routes": routes.iter().map(|(n, r)| (n.to_string(), json!(r))).collect::<serde_json::Map<_, _>>(),
        "last_recorded_utilization": last_reading.map(|(ts, u)| json!({"at": ts, "utilization": u})),
        "fallback_available": fallback_ok,
        "summaries_pending": pending,
        "summary_calls_needed": pending.map(|p| (p as usize).div_ceil(summarize::BATCH)),
        "grouping_calls_at_most": grouping,
        "days": days,
        "calls": rows,
        "said": said,
    });
    Ok(UsageReport {
        json,
        util,
        last_reading,
        routes,
    })
}

fn fallback_available(c: &Client) -> bool {
    c.cfg.fallback.enabled
        && crate::litellm::resolve(
            &c.opencode_json,
            &c.cfg.fallback.opencode_provider,
            &c.paths,
        )
        .is_ok()
}

fn describe(r: Route, now: i64) -> String {
    match r {
        Route::Claude => "Claude".into(),
        Route::Fallback => "LiteLLM fallback".into(),
        Route::Wait(at) => format!("wait {} min for the window", ((at - now).max(0) + 59) / 60),
    }
}

fn usage_rows(conn: &Connection, since: i64) -> rusqlite::Result<Vec<Value>> {
    let mut s = conn.prepare(
        "SELECT provider, purpose, model, count(*), sum(ok), sum(input), sum(output), sum(duration_ms)
         FROM llm_usage WHERE ts >= ?1 GROUP BY provider, purpose, model ORDER BY provider, purpose",
    )?;
    let rows = s
        .query_map([since], |r| {
            Ok(json!({
                "provider": r.get::<_, String>(0)?, "purpose": r.get::<_, String>(1)?,
                "model": r.get::<_, String>(2)?, "calls": r.get::<_, i64>(3)?, "ok": r.get::<_, i64>(4)?,
                "input_tokens": r.get::<_, i64>(5)?, "output_tokens": r.get::<_, i64>(6)?,
                "seconds": r.get::<_, i64>(7)? / 1000,
            }))
        })?
        .collect();
    rows
}
