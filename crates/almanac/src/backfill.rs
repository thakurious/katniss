//! `almanac backfill [--days N] [--dry-run | --yes | --status]` (PLAN A2.8). The dry run counts what is
//! in the sources (read-only, no network, no `claude -p`) and estimates how many Claude calls importing
//! it would take. The real run shows the same estimate, asks, then tells almanacd to widen the window of
//! every collector (`backfill_start`); the summaries and grouping that follow are the ordinary A3 jobs.

use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use almanac_collect::backfill::{estimate, Estimate};
use almanac_core::config::Config;
use almanac_core::day::DayClock;
use almanac_core::paths::Paths;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

pub fn run(
    cli: &crate::Cli,
    paths: &Paths,
    days: Option<u32>,
    dry_run: bool,
    yes: bool,
    status: bool,
) -> anyhow::Result<ExitCode> {
    if status {
        let mut c = crate::client::Client::connect(&paths.socket())?;
        let v = c.call("backfill_status", json!({}))?;
        crate::print(cli.json, &v, || {
            let list = v["pending"].as_array().cloned().unwrap_or_default();
            if list.is_empty() {
                "No backfill is pending.\n".to_string()
            } else {
                let mut t = String::from("Collectors still importing history:\n");
                for p in list {
                    t.push_str(&format!(
                        "  {:<12} {} days\n",
                        p["source"].as_str().unwrap_or("?"),
                        p["days"]
                    ));
                }
                t
            }
        });
        return Ok(ExitCode::SUCCESS);
    }
    let config = Config::load(&paths.config_file())?;
    let tz = config.timezone().map_err(anyhow::Error::msg)?;
    let clock = DayClock::new(tz, config.day_starts_at());
    let days = days.unwrap_or(config.backfill.days);
    anyhow::ensure!(
        (1..=3650).contains(&days),
        "--days must be between 1 and 3650"
    );
    let db = paths.db_file();
    anyhow::ensure!(
        db.exists(),
        "{} doesn't exist yet; start almanacd first (`systemctl --user start almanacd`)",
        db.display()
    );
    // Read-only: a dry run must not change anything, not even through a migration.
    let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let stop = AtomicBool::new(false);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let ctx = almanac_collect::Ctx {
        conn: &conn,
        paths,
        config: &config,
        clock: &clock,
        now,
        stop: &stop,
        gh: "gh",
        idle_secs: None,
        days,
    };
    let e = estimate(&ctx, days).map_err(anyhow::Error::msg)?;
    let v = json!({"dry_run": dry_run, "estimate": to_json(&e)});
    if dry_run {
        crate::print(cli.json, &v, || text(&e));
        return Ok(ExitCode::SUCCESS);
    }
    if !cli.json {
        print!("{}", text(&e));
    }
    if !yes {
        anyhow::ensure!(
            std::io::IsTerminal::is_terminal(&std::io::stdin()),
            "not a terminal: pass --yes once you have approved the call count above"
        );
        print!(
            "\nImport {days} days now? About {} Haiku calls on your Claude subscription. [y/N] ",
            e.calls
        );
        std::io::Write::flush(&mut std::io::stdout())?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            println!("Nothing was imported.");
            return Ok(ExitCode::FAILURE);
        }
    }
    let mut c = crate::client::Client::connect(&paths.socket())?;
    let started = c.call("backfill_start", json!({"days": days}))?;
    crate::print(cli.json, &started, || {
        format!(
            "Importing {days} days: {} collectors were told to look further back and will run now.\n\
             Summaries and feature grouping follow on their own, paced by the usage guard.\n\
             Watch it with `almanac backfill --status`, `almanac usage` and `almanac jobs list`.\n",
            started["sources"].as_array().map_or(0, Vec::len)
        )
    });
    Ok(ExitCode::SUCCESS)
}

fn to_json(e: &Estimate) -> Value {
    json!({
        "days": e.days, "since": e.since, "repos": e.repos, "commits": e.commits, "prs": e.prs,
        "sessions": e.sessions.iter().map(|(n, c)| json!({"source": n, "count": c})).collect::<Vec<_>>(),
        "session_total": e.session_total, "screenshots": e.screenshots,
        "history_prompts": e.history_prompts, "claude_oldest": e.claude_oldest,
        "calls": {"haiku": e.calls, "session_summaries": e.session_calls, "feature_grouping": e.group_calls,
                  "sonnet_daybooks_if_written": e.active_days},
        "active_days": e.active_days,
        "estimated_minutes": {"haiku": e.haiku_minutes, "sonnet_daybooks": e.sonnet_minutes},
        "notes": e.notes,
    })
}

pub fn text(e: &Estimate) -> String {
    let mut out = format!(
        "Backfill of the last {} days (dry run: nothing stored, no calls made)\n\n",
        e.days
    );
    out.push_str(&format!(
        "  commits         {:>6}   in {} known repos\n",
        e.commits, e.repos
    ));
    out.push_str(&format!(
        "  pull requests   {:>6}   already collected\n",
        e.prs
    ));
    for (name, n) in &e.sessions {
        out.push_str(&format!("  {:<15} {:>6}   sessions\n", name, n));
    }
    out.push_str(&format!("  sessions total  {:>6}\n", e.session_total));
    out.push_str(&format!(
        "  screenshots     {:>6}   (file names only)\n",
        e.screenshots
    ));
    if let Some(n) = e.history_prompts {
        out.push_str(&format!("  Claude prompts  {:>6}   in history.jsonl\n", n));
    }
    out.push_str(&format!(
        "\nEstimated `claude -p` calls: up to {} (Haiku, batched)\n    {} session summaries ({} sessions in the sources, {} stored already, up to {} per call)\n    {} feature-grouping calls at most (commits and PRs are grouped without a model)\n",
        e.calls,
        e.session_calls,
        e.session_total,
        e.stored_sessions,
        almanac_collect::backfill::SESSIONS_PER_CALL,
        e.group_calls,
    ));
    out.push_str(&format!(
        "  + up to {} Sonnet calls if Daybooks are written for the {} active days (A4)\n",
        e.active_days, e.active_days
    ));
    out.push_str(&format!(
        "Time: about {} min of Haiku work and {} min of Sonnet work, spread over idle time by the usage guard\n(5-hour window use per call is measured in A3; the plan is Pro, so it may take several windows).\n",
        e.haiku_minutes, e.sonnet_minutes
    ));
    if !e.notes.is_empty() {
        out.push_str("\nNotes:\n");
        for n in &e.notes {
            out.push_str(&format!("  - {n}\n"));
        }
    }
    out
}
