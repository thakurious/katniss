//! Socket ops of the Settings view (PLAN A12.1): every settable key with its source, the agents' state and use,
//! saving changes into the overlay `settings.toml` (validated first), and a one-call agent test. Agent changes
//! take effect for the next job; keys marked `restart` are saved and say so.

use std::sync::atomic::AtomicBool;

use katniss_core::proto::Code;
use katniss_core::settings::{self, Applies, SetError};
use katniss_llm::{Agent, Client, Error};
use serde_json::{json, Map, Value};

use crate::ops::OpResult;
use crate::state::{now, Daemon};

fn internal(e: impl std::fmt::Display) -> (Code, String) {
    (Code::Internal, e.to_string())
}

fn agent_state(client: &Client, agent: Agent) -> Value {
    match client.describe(agent) {
        Ok(detail) => json!({"kind": agent.kind(), "ready": true, "detail": detail}),
        Err(why) => json!({"kind": agent.kind(), "ready": false, "detail": why}),
    }
}

/// Calls and tokens per day and provider for the last 7 days, and the newest Claude utilization reading.
fn usage(d: &Daemon) -> Result<Value, (Code, String)> {
    let conn = d.db();
    let since = now() - 7 * 86_400;
    let mut stmt = conn
        .prepare(
            "SELECT provider, ts, ok, input, output FROM llm_usage WHERE ts >= ?1 ORDER BY ts DESC",
        )
        .map_err(internal)?;
    let rows = stmt
        .query_map([since], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })
        .map_err(internal)?;
    // (day, provider) -> calls, failed, input, output
    let mut days: Vec<(String, String, i64, i64, i64, i64)> = Vec::new();
    for row in rows {
        let (provider, ts, ok, input, output) = row.map_err(internal)?;
        let day = d.clock.day_key(ts);
        match days.iter_mut().find(|e| e.0 == day && e.1 == provider) {
            Some(e) => {
                e.2 += 1;
                e.3 += i64::from(!ok);
                e.4 += input;
                e.5 += output;
            }
            None => days.push((day, provider, 1, i64::from(!ok), input, output)),
        }
    }
    let util: Option<(f64, i64)> = conn
        .query_row(
            "SELECT utilization, ts FROM llm_usage WHERE utilization IS NOT NULL ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    Ok(json!({
        "days": days.into_iter().map(|(day, provider, calls, failed, input, output)| json!({
            "day": day, "provider": provider, "calls": calls, "failed": failed,
            "input": input, "output": output})).collect::<Vec<_>>(),
        "utilization": util.map(|(v, at)| json!({"value": v, "at": at})),
    }))
}

/// `settings_list {}`: `{items, agents: {primary, backup}, usage, overlay}`.
pub fn list(d: &Daemon) -> OpResult {
    let items = settings::items(&d.paths).map_err(internal)?;
    let llm = d.llm();
    let client = Client::new(&llm, &d.paths);
    let backup = match llm.backup.as_str() {
        "none" => Value::Null,
        k => agent_state(&client, Agent::of(k)),
    };
    Ok(json!({
        "items": items,
        "agents": {"primary": agent_state(&client, Agent::of(&llm.primary)), "backup": backup},
        "usage": usage(d)?,
        "overlay": settings::overlay_file(&d.paths),
    }))
}

/// `settings_set {changes: {key: value | null}}`: all or none; `null` goes back to `config.toml`.
pub fn set(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let changes = p
        .get("changes")
        .and_then(Value::as_object)
        .filter(|c| !c.is_empty())
        .ok_or((
            Code::BadRequest,
            "\"changes\" must be a non-empty object".into(),
        ))?;
    let mut list: Vec<(&str, Option<String>)> = Vec::new();
    for (k, v) in changes {
        let raw = match v {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            Value::Bool(b) => Some(b.to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => {
                return Err((
                    Code::BadRequest,
                    format!("{k}: expected a string, number, bool or null"),
                ))
            }
        };
        list.push((k, raw));
    }
    let args: Vec<(&str, Option<&str>)> = list.iter().map(|(k, v)| (*k, v.as_deref())).collect();
    let config = settings::set_many(&d.paths, &args).map_err(|e| match e {
        SetError::Unknown(_) | SetError::Refused { .. } => (Code::BadRequest, e.to_string()),
        e => internal(e),
    })?;
    // Agents and the model switch apply to the next job; nothing here waits for a restart.
    d.set_llm(config.llm);
    if changes.contains_key("assistant.console_mini") {
        crate::assistant::engine::console_mini_reload();
    }
    crate::runner::ensure_llm_jobs(d);
    let restart: Vec<&str> = changes
        .keys()
        .filter(|k| settings::find(k).is_some_and(|k| k.applies == Applies::Restart))
        .map(String::as_str)
        .collect();
    let mut out = list_items(d)?;
    out["restart_needed"] = json!(restart);
    Ok(out)
}

fn list_items(d: &Daemon) -> OpResult {
    Ok(json!({"items": settings::items(&d.paths).map_err(internal)?}))
}

/// `agent_test {agent: "primary" | "backup" | "claude-code" | "opencode"}`: one real call, to that agent only.
/// Answers `{passed, agent, provider, model, ms}` or `{passed: false, agent, error}` (not `ok`: that is the envelope's).
pub fn agent_test(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let llm = d.llm();
    let which = p.get("agent").and_then(Value::as_str).unwrap_or("primary");
    let kind = match which {
        "primary" => llm.primary.clone(),
        "backup" if llm.backup == "none" => {
            return Err((Code::BadRequest, "no backup agent is set".into()))
        }
        "backup" => llm.backup.clone(),
        k @ ("claude-code" | "opencode") => k.to_string(),
        other => return Err((Code::BadRequest, format!("unknown agent {other:?}"))),
    };
    let agent = Agent::of(&kind);
    let client = Client::new(&llm, &d.paths);
    let conn = katniss_core::db::open(&d.paths.db_file()).map_err(internal)?;
    match client.test(&conn, agent, &AtomicBool::new(false), now()) {
        Ok(r) => Ok(
            json!({"passed": true, "agent": kind, "provider": r.provider, "model": r.model, "ms": r.ms}),
        ),
        Err(Error::Failed(e)) => Ok(json!({"passed": false, "agent": kind, "error": e})),
        Err(Error::Wait { why, .. }) => Ok(json!({"passed": false, "agent": kind, "error": why})),
        Err(Error::Interrupted) => {
            Ok(json!({"passed": false, "agent": kind, "error": "interrupted"}))
        }
    }
}

/// `usage {days?}`: the usage report (`katniss_llm::report`), with a `said` sentence.
pub fn usage_report(d: &Daemon, p: &Map<String, Value>) -> OpResult {
    let days = p
        .get("days")
        .and_then(Value::as_u64)
        .map_or(7, |n| n.clamp(1, 90)) as u32;
    let config = katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone());
    katniss_llm::report::usage(&config, &d.paths, days, now())
        .map(|r| r.json)
        .map_err(|e| (Code::Internal, format!("can't read the usage: {e}")))
}

/// `doctor`: `katniss doctor --json` run from here (the checks look at this daemon from outside, so they live in the
/// CLI), as `{checks, failed, said}`.
pub fn doctor(_d: &Daemon) -> OpResult {
    let exe = std::env::current_exe()
        .ok()
        .map(|e| e.with_file_name("katniss"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from("katniss"));
    let out = std::process::Command::new(&exe)
        .args(["--json", "doctor"])
        .output()
        .map_err(|e| (Code::Internal, format!("can't run {}: {e}", exe.display())))?;
    let checks: Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        (
            Code::Internal,
            format!(
                "katniss doctor gave no report: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        )
    })?;
    Ok(doctor_report(checks))
}

/// The checks with what failed or warns, in a sentence.
pub fn doctor_report(checks: Value) -> Value {
    let named = |status: &str| -> Vec<String> {
        checks
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["status"] == status)
            .filter_map(|c| c["check"].as_str().map(str::to_string))
            .collect()
    };
    let (failed, warn) = (named("fail"), named("warn"));
    let said = match (failed.is_empty(), warn.is_empty()) {
        (true, true) => "Everything Katniss depends on is fine.".to_string(),
        (true, false) => format!("Nothing is broken; {} could be better.", warn.join(", ")),
        (false, _) => format!("{} failed.", failed.join(", ")),
    };
    json!({"checks": checks, "failed": failed, "warnings": warn, "said": said})
}

#[cfg(test)]
mod doctor_tests {
    use super::*;

    #[test]
    fn the_doctor_report_says_what_failed_in_words() {
        let ok = doctor_report(json!([{"check": "config", "status": "ok", "detail": ""}]));
        assert_eq!(ok["said"], "Everything Katniss depends on is fine.");
        let r = doctor_report(json!([
            {"check": "daemon", "status": "ok", "detail": ""},
            {"check": "katniss-panel", "status": "warn", "detail": "not running"},
            {"check": "whisper", "status": "fail", "detail": "no model"}
        ]));
        assert_eq!(r["failed"], json!(["whisper"]));
        assert_eq!(r["warnings"], json!(["katniss-panel"]));
        assert_eq!(r["said"], "whisper failed.");
    }
}
