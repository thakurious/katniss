//! `katniss learn …` (D73, `docs/LEARNING.md`): what she has learned about how the person works, from the terminal. The
//! same op she uses (`learn {action}`), through the daemon. `status` is the phase-1 acceptance line: how much was counted and
//! how often what she did was corrected, undone, declined or edited, per kind of action.

use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use katniss_core::paths::Paths;
use serde_json::{json, Map, Value};

use crate::client::Client;

#[derive(Subcommand)]
pub enum LearnCmd {
    /// The lessons she has learned (live ones; candidates wait for your yes).
    List {
        /// A word of the lesson, its scope or kind.
        query: Option<String>,
        /// live (default), all, candidate, active or retired.
        #[arg(long)]
        state: Option<String>,
    },
    /// One lesson in full.
    Show { lesson: String },
    /// Which lessons shaped a turn (the newest when none is named).
    Why {
        #[arg(long)]
        turn: Option<i64>,
    },
    /// Tell her something to keep: `katniss learn teach "New tickets go to the backlog."`.
    Teach {
        text: String,
        /// alias, style, default (the default), example or extraction.
        #[arg(long)]
        kind: Option<String>,
        /// global (the default), project:<id>, person:<name> or capability:<op>.
        #[arg(long)]
        scope: Option<String>,
    },
    /// Change a lesson's words.
    Edit { lesson: String, text: String },
    /// Say yes to a candidate lesson.
    Keep { lesson: String },
    /// Stop using a lesson (it is kept aside; `restore` brings it back).
    Forget { lesson: String },
    /// Bring a forgotten lesson back.
    Restore { lesson: String },
    /// Stop counting what you do, everywhere or for one scope (project:<id>, capability:<op>).
    Pause { scope: Option<String> },
    /// Count again.
    Resume { scope: Option<String> },
    /// What was counted, the lessons by state, and the correction rate per kind of action.
    Status {
        /// How far back the rates look.
        #[arg(long, default_value_t = 30)]
        days: i64,
    },
    /// Count what was recorded and make the lessons it proves (no model; safe to run again).
    Distill,
    /// The day's one model call: look back and propose lessons (at most once a day, on her account).
    Consolidate,
}

fn call_of(cmd: &LearnCmd) -> Value {
    let mut p = Map::new();
    let mut set = |k: &str, v: Value| {
        if !v.is_null() {
            p.insert(k.into(), v);
        }
    };
    let action = match cmd {
        LearnCmd::List { query, state } => {
            set("query", json!(query));
            set("state", json!(state));
            "list"
        }
        LearnCmd::Show { lesson } => {
            set("lesson", json!(lesson));
            "show"
        }
        LearnCmd::Why { turn } => {
            set("turn", json!(turn));
            "why"
        }
        LearnCmd::Teach { text, kind, scope } => {
            set("text", json!(text));
            set("kind", json!(kind));
            set("scope", json!(scope));
            "teach"
        }
        LearnCmd::Edit { lesson, text } => {
            set("lesson", json!(lesson));
            set("text", json!(text));
            "edit"
        }
        LearnCmd::Keep { lesson } => {
            set("lesson", json!(lesson));
            "keep"
        }
        LearnCmd::Forget { lesson } => {
            set("lesson", json!(lesson));
            "forget"
        }
        LearnCmd::Restore { lesson } => {
            set("lesson", json!(lesson));
            "restore"
        }
        LearnCmd::Pause { scope } => {
            set("scope", json!(scope));
            "pause"
        }
        LearnCmd::Resume { scope } => {
            set("scope", json!(scope));
            "resume"
        }
        LearnCmd::Status { days } => {
            set("days", json!(days));
            "status"
        }
        LearnCmd::Distill => "distill",
        LearnCmd::Consolidate => "consolidate",
    };
    p.insert("action".into(), json!(action));
    Value::Object(p)
}

pub fn run(cli: &crate::Cli, paths: &Paths, cmd: &LearnCmd) -> anyhow::Result<ExitCode> {
    let mut c = Client::connect(&paths.socket())?;
    let params = call_of(cmd);
    let r: Value = if matches!(cmd, LearnCmd::Consolidate) {
        // A model call on her account: it takes seconds.
        c.call_slow("learn", params, Duration::from_secs(180))?
    } else {
        c.call("learn", params)?
    };
    crate::print(cli.json, &r, || text(cmd, &r));
    Ok(ExitCode::SUCCESS)
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn lesson_line(l: &Value) -> String {
    let scope = s(l, "scope");
    format!(
        "#{:<4} {:<9} {:<9} {}{}\n",
        l["id"].as_i64().unwrap_or(0),
        s(l, "state"),
        s(l, "kind"),
        s(l, "text"),
        if scope.is_empty() || scope == "global" {
            String::new()
        } else {
            format!("  [{scope}]")
        }
    )
}

/// The human text of a reply.
pub fn text(cmd: &LearnCmd, r: &Value) -> String {
    match cmd {
        LearnCmd::List { .. } | LearnCmd::Why { .. } => {
            let mut out = String::new();
            for l in r["lessons"].as_array().into_iter().flatten() {
                out.push_str(&lesson_line(l));
            }
            if out.is_empty() {
                out.push_str(match cmd {
                    LearnCmd::Why { .. } => "No lessons shaped that turn.\n",
                    _ => "Nothing learned yet. `katniss learn teach --help`, or tell her \"from now on …\".\n",
                });
            }
            out
        }
        LearnCmd::Show { .. } => {
            let l = &r["lesson"];
            if l.is_null() {
                return format!("{}\n", s(r, "said"));
            }
            let mut out = lesson_line(l);
            out.push_str(&format!(
                "  source {}, risk {}, used {} times, corrected {} times",
                s(l, "source"),
                s(l, "risk"),
                l["uses"].as_i64().unwrap_or(0),
                l["corrections"].as_i64().unwrap_or(0)
            ));
            let n = l["evidence"].as_array().map_or(0, Vec::len);
            if n > 0 {
                out.push_str(&format!(", {n} outcomes behind it"));
            }
            if let Some(why) = l["retired_reason"].as_str() {
                out.push_str(&format!(", retired: {why}"));
            }
            out.push('\n');
            out
        }
        LearnCmd::Status { days } => status_text(r, *days),
        _ => format!("{}\n", s(r, "said").trim().trim_end_matches('\n')).replace("\n\n", "\n"),
    }
}

fn status_text(r: &Value, days: i64) -> String {
    let mut out = String::new();
    let line = |m: &Value| {
        m.as_object()
            .map(|o| {
                o.iter()
                    .map(|(k, v)| format!("{} {}", v, k))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|t| !t.is_empty())
    };
    out.push_str(&format!(
        "Counted:  {}\n",
        line(&r["events"]).unwrap_or_else(|| "nothing yet".into())
    ));
    out.push_str(&format!(
        "Lessons:  {}\n",
        line(&r["lessons"]).unwrap_or_else(|| "none yet".into())
    ));
    let paused: Vec<&str> = r["paused"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !paused.is_empty() {
        out.push_str(&format!("Paused:   {}\n", paused.join(", ")));
    }
    let last = &r["last_consolidation"];
    if !last.is_null() {
        out.push_str(&format!(
            "Daily look: {} ({} call, {} proposed){}\n",
            s(last, "day"),
            last["calls"].as_i64().unwrap_or(0),
            last["candidates"].as_i64().unwrap_or(0),
            last["error"]
                .as_str()
                .map(|e| format!(", failed: {e}"))
                .unwrap_or_default()
        ));
    }
    let rates = r["rates"].as_array().cloned().unwrap_or_default();
    if rates.is_empty() {
        out.push_str(&format!("\nNo outcomes in the last {days} days yet.\n"));
    } else {
        out.push_str(&format!(
            "\nCorrection rate, last {days} days (corrected, undone, declined or edited, of everything that ended):\n"
        ));
        for x in &rates {
            let pos = x["positive"].as_i64().unwrap_or(0);
            let neg = x["negative"].as_i64().unwrap_or(0);
            out.push_str(&format!(
                "  {:<28} {:>5.0} %   ({} of {})\n",
                s(x, "capability"),
                x["rate"].as_f64().unwrap_or(0.0) * 100.0,
                neg,
                pos + neg
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_becomes_the_learn_call_with_only_the_arguments_given() {
        let c = call_of(&LearnCmd::Teach {
            text: "New tickets go to the backlog.".into(),
            kind: None,
            scope: Some("capability:jira:create".into()),
        });
        assert_eq!(
            c,
            json!({"action": "teach", "text": "New tickets go to the backlog.", "scope": "capability:jira:create"})
        );
        assert_eq!(
            call_of(&LearnCmd::Status { days: 7 }),
            json!({"action": "status", "days": 7})
        );
        assert_eq!(call_of(&LearnCmd::Distill), json!({"action": "distill"}));
    }

    #[test]
    fn status_prints_the_counts_and_the_correction_rate_per_capability() {
        let r = json!({
            "events": {"accepted": 8, "edited": 2},
            "lessons": {"active": 3, "candidate": 1},
            "paused": ["capability:slack:post"],
            "rates": [{"capability": "jira:create", "positive": 6, "negative": 2, "rate": 0.25}],
            "last_consolidation": {"day": "2026-12-02", "calls": 1, "candidates": 2, "error": null}
        });
        let t = status_text(&r, 30);
        assert!(t.contains("8 accepted, 2 edited"), "{t}");
        assert!(t.contains("Paused:   capability:slack:post"), "{t}");
        assert!(
            t.contains("jira:create") && t.contains("25 %") && t.contains("(2 of 8)"),
            "{t}"
        );
        assert!(
            text(&LearnCmd::Distill, &json!({"said": "Made one lesson."}))
                .starts_with("Made one lesson.")
        );
        let empty = status_text(
            &json!({"events": {}, "lessons": {}, "paused": [], "rates": []}),
            30,
        );
        assert!(
            empty.contains("nothing yet") && empty.contains("No outcomes"),
            "{empty}"
        );
    }
}
