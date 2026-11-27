//! `almanac usage` (PLAN §1.7): how much of the Claude subscription is used right now, what the
//! guard would do with a bulk, a synthesis and an interactive call, and what Almanac itself has
//! sent in the last days, by provider and purpose. Read-only; the one network request is the
//! usage endpoint (cached 60 s inside the client).

use std::process::ExitCode;

use almanac_core::config::Config;
use almanac_core::paths::Paths;
use almanac_llm::{summarize, Utilization};
use serde_json::Value;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn run(cli: &crate::Cli, paths: &Paths, days: u32) -> anyhow::Result<ExitCode> {
    let config = almanac_core::settings::load(paths)?;
    let t = now();
    // The same report the daemon's `usage` op gives (V1); this path also works while the daemon is down.
    let r = almanac_llm::report::usage(&config, paths, days, t)?;
    crate::print(cli.json, &r.json, || {
        text(
            &r.json,
            r.util.as_ref(),
            r.last_reading,
            t,
            &config,
            &r.routes,
        )
    });
    Ok(ExitCode::SUCCESS)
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
    routes: &[(&'static str, String)],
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
