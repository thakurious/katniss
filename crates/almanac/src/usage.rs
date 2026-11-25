//! `almanac usage` (PLAN §1.7): how much of the Claude subscription is used right now, what the
//! guard would do with a bulk, a synthesis and an interactive call, and what Almanac itself has
//! sent in the last days, by provider and purpose. Read-only; the one network request is the
//! usage endpoint (cached 60 s inside the client).

use std::process::ExitCode;

use almanac_core::config::Config;
use almanac_core::paths::Paths;
use almanac_llm::usage::{route, Class, Route};
use almanac_llm::{summarize, Client, Utilization};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn run(cli: &crate::Cli, paths: &Paths, days: u32) -> anyhow::Result<ExitCode> {
    let config = almanac_core::settings::load(paths)?;
    let client = Client::new(&config.llm, paths);
    let t = now();
    let util = client.utilization(t);
    let fallback_ok = client_fallback_ok(&client);
    let routes = [
        ("bulk", Class::Bulk),
        ("synthesis", Class::Synth),
        ("ask", Class::Interactive),
    ]
    .map(|(name, class)| {
        let r = route(class, util.as_ref(), &config.llm, fallback_ok, 0, false, t);
        (name, describe(r, t))
    });

    let db = paths.db_file();
    let mut grouping: Option<i64> = None;
    let mut last_reading: Option<(i64, f64)> = None;
    let (rows, pending) = if db.exists() {
        let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        grouping = almanac_llm::group::estimate_calls(&conn).ok();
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

    let v = json!({
        "enabled": config.llm.enabled,
        "utilization": util.map(|u| json!({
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
    });
    crate::print(cli.json, &v, || {
        text(&v, util.as_ref(), last_reading, t, &config, &routes)
    });
    Ok(ExitCode::SUCCESS)
}

fn client_fallback_ok(c: &Client) -> bool {
    c.cfg.fallback.enabled
        && almanac_llm::litellm::resolve(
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

fn pct(f: Option<f64>) -> String {
    f.map_or("unknown".into(), |f| format!("{:.0} %", f * 100.0))
}

fn text(
    v: &Value,
    u: Option<&Utilization>,
    last_reading: Option<(i64, f64)>,
    now: i64,
    config: &Config,
    routes: &[(&str, String)],
) -> String {
    let mut o = String::from("Claude subscription\n");
    match u {
        Some(u) => o.push_str(&format!(
            "  5-hour window  {}   7-day window  {}\n",
            pct(u.five_hour),
            pct(u.seven_day)
        )),
        None => match last_reading {
            Some((ts, util)) => o.push_str(&format!(
                "  utilization {:.0} % as of the last call, {} min ago (the usage endpoint is not answering now)\n",
                util * 100.0,
                (now - ts).max(0) / 60
            )),
            None => o.push_str("  utilization unknown (usage endpoint unreachable); the guard relies on rate-limit errors\n"),
        },
    }
    o.push_str(&format!(
        "  bulk waits above {:.0} %, everything moves to the fallback at {:.0} %\n",
        config.llm.bulk_max_utilization * 100.0,
        config.llm.fallback_at_utilization * 100.0
    ));
    for (name, r) in routes {
        o.push_str(&format!("  {name} calls go to: {r}\n"));
    }
    o.push_str(&format!(
        "\nBackground LLM work: {}\n",
        if config.llm.enabled {
            "on"
        } else {
            "OFF (llm.enabled = false in config.toml: Almanac makes no calls)"
        }
    ));
    if let Some(p) = v["summaries_pending"].as_i64() {
        o.push_str(&format!(
            "  sessions waiting for a summary: {p} ({} Haiku calls of up to {} sessions)\n",
            v["summary_calls_needed"],
            summarize::BATCH
        ));
    }
    if let Some(g) = v["grouping_calls_at_most"].as_i64() {
        o.push_str(&format!(
            "  sessions to file under features: at most {g} more Haiku calls (per project, {} per call)\n",
            almanac_llm::group::BATCH
        ));
    }
    let calls = v["calls"].as_array().cloned().unwrap_or_default();
    o.push_str(&format!("\nSent in the last {} days\n", v["days"]));
    if calls.is_empty() {
        o.push_str("  nothing\n");
    }
    for c in calls {
        o.push_str(&format!(
            "  {:<8} {:<20} {:<12} {:>4} calls ({} failed)  {} in / {} out tokens  {} s\n",
            c["provider"].as_str().unwrap_or(""),
            c["purpose"].as_str().unwrap_or(""),
            c["model"].as_str().unwrap_or(""),
            c["calls"],
            c["calls"].as_i64().unwrap_or(0) - c["ok"].as_i64().unwrap_or(0),
            c["input_tokens"],
            c["output_tokens"],
            c["seconds"]
        ));
    }
    o
}
