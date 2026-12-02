//! The tool door of a routine's run (PLAN A26.5, D62 (2)): a connection whose `hello` says `scope: "routine"` with its
//! routine and run. Reads run. Anything that changes something runs only if the card names its tool: under "on its
//! own" at once (a preview it makes is sent, as the person's Start already said yes), under "asks first" as a draft the
//! person sends (Slack, Jira, mail: a pending action), anything else is refused. In a check or a rehearsal nothing is
//! changed at all. Plus the run's own tools: `routine_ask`, `routine_note`, `routine_verdict`.

use std::sync::Arc;

use katniss_core::capabilities::{Class, Target};
use katniss_core::proto::{self, Code, Request};
use serde_json::{json, Map, Value};

use super::{card, event, get};
use crate::assistant::{capability_of, persons_only};
use crate::state::Daemon;

type Tx = tokio::sync::mpsc::UnboundedSender<Value>;

/// Ops no routine may call, whatever its card says: the person's own, her console and voice, and routines themselves.
fn closed(op: &str) -> bool {
    persons_only(op)
        || op == "routine"
        || [
            "console_",
            "topic_",
            "card_",
            "assistant_",
            "listen_",
            "voice_",
            "settings_",
            "integration",
        ]
        .iter()
        .any(|p| op.starts_with(p))
        || matches!(
            op,
            "remember"
                | "forget"
                | "memories"
                | "skill_list"
                | "skill_get"
                | "skill_save"
                | "skill_remove"
                | "learn"
                | "news_inject"
                | "config_set"
        )
}

#[derive(Debug, Clone)]
pub struct Ctx {
    pub routine: i64,
    pub run: i64,
}

fn mode_of(d: &Daemon, run: i64) -> String {
    d.db()
        .query_row("SELECT mode FROM routine_runs WHERE id = ?1", [run], |r| {
            r.get::<_, String>(0)
        })
        .unwrap_or_else(|_| "check".into())
}

fn s<'a>(p: &'a Map<String, Value>, k: &str) -> &'a str {
    p.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
}

pub fn call(d: &Arc<Daemon>, req: &Request, tx: &Tx, ctx: &Ctx) -> Value {
    match handle(d, req, tx, ctx) {
        Ok(v) => proto::ok(req.id, v),
        Err((code, why)) => proto::err(Some(req.id), code, why),
    }
}

fn handle(d: &Arc<Daemon>, req: &Request, tx: &Tx, ctx: &Ctx) -> Result<Value, (Code, String)> {
    let Some(r) = get(&d.db(), ctx.routine) else {
        return Err((Code::NotFound, "this routine is gone".into()));
    };
    let mode = mode_of(d, ctx.run);
    let rehearsal = mode == "rehearsal";
    let p = &req.params;
    match req.op.as_str() {
        "routine_ask" => {
            let q = s(p, "question");
            if q.is_empty() {
                return Err((
                    Code::BadRequest,
                    "the question, as you would ask the person".into(),
                ));
            }
            if mode != "live" {
                return Ok(
                    json!({"said": "In a check or a rehearsal nothing is asked: note the question instead."}),
                );
            }
            let detail = json!({"question": q, "context": s(p, "context"), "would": s(p, "would"),
                                "choices": p.get("choices").cloned().unwrap_or(json!([])), "about": s(p, "about")});
            let db = d.db();
            let id = event(
                &db,
                r.id,
                Some(ctx.run),
                "asked",
                "needs_you",
                q,
                &detail,
                Some("open"),
                false,
            );
            crate::assistant::tasks::news(
                &db,
                None,
                "needs_you",
                "routine",
                &r.name,
                &format!("{} asks: {q}", r.name),
                p.get("choices")
                    .and_then(Value::as_array)
                    .map(|c| {
                        c.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .filter(|c| !c.is_empty())
                    .as_deref(),
                &format!("routine-ask:{id}"),
            );
            super::refresh_flight(&db);
            drop(db);
            Ok(
                json!({"asked": id, "said": "Asked. That item waits for their answer; carry on with the others."}),
            )
        }
        "routine_note" => {
            let title = s(p, "title");
            if title.is_empty() {
                return Err((
                    Code::BadRequest,
                    "a title: the line as the person would read it".into(),
                ));
            }
            let did = match s(p, "did") {
                k @ ("acted" | "drafted" | "handed" | "passed" | "note") => k,
                _ => "note",
            };
            let level = match s(p, "level") {
                l @ ("tell" | "needs_you" | "worth_knowing" | "routine") => l,
                _ => "routine",
            };
            let detail = json!({"why": s(p, "why"), "rule": p.get("rule").cloned().unwrap_or(Value::Null),
                                "about": s(p, "about"), "detail": s(p, "detail")});
            // A draft it made is noted by the door itself (with its action); a note of one is just a line.
            let kind = if did == "drafted" { "note" } else { did };
            let db = d.db();
            let id = event(
                &db,
                r.id,
                Some(ctx.run),
                kind,
                level,
                title,
                &detail,
                None,
                rehearsal,
            );
            // What it tells reaches her at the run's end, as the run's whole answer (a title alone lost the standup's
            // five lines, live 2026-11-30); what needs the person goes now.
            if level == "needs_you" && mode == "live" {
                crate::assistant::tasks::news(
                    &db,
                    None,
                    "needs_you",
                    "routine",
                    &r.name,
                    &format!("{}: {title}", r.name),
                    None,
                    &format!("routine-note:{id}"),
                );
            }
            Ok(json!({"noted": id}))
        }
        "routine_verdict" => {
            if mode != "check" {
                return Err((Code::BadRequest, "only a check gives a verdict".into()));
            }
            let ok = p.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let list = |k: &str| -> Vec<String> {
                p.get(k)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|x| katniss_core::redact::redact(x).text)
                    .collect()
            };
            let (verified, problems) = (list("verified"), list("problems"));
            // A pass with problems listed is not a pass.
            let ok = ok && problems.is_empty();
            let res = json!({"ok": ok, "verified": verified, "problems": problems});
            let version: i64 = d
                .db()
                .query_row(
                    "SELECT version FROM routine_runs WHERE id = ?1",
                    [ctx.run],
                    |x| x.get(0),
                )
                .unwrap_or(r.version);
            let _ = d.db().execute(
                "UPDATE routines SET checked_version = ?2, check_ok = ?3, check_result = ?4 WHERE id = ?1",
                rusqlite::params![r.id, version, ok, res.to_string()],
            );
            Ok(json!({"recorded": true, "ok": ok}))
        }
        op if closed(op) => Err((Code::Forbidden, format!("a routine can't use {op}"))),
        _ => tool(d, req, tx, &r, ctx, &mode),
    }
}

/// Any of her abilities, by the card (D62 (2)).
fn tool(
    d: &Arc<Daemon>,
    req: &Request,
    tx: &Tx,
    r: &super::Routine,
    ctx: &Ctx,
    mode: &str,
) -> Result<Value, (Code, String)> {
    let (target, op, params) = if req.op == "panel_call" {
        let op = req
            .params
            .get("panel_op")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let params = req
            .params
            .get("params")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        (Target::Panel, op, params)
    } else {
        (Target::Katniss, req.op.clone(), req.params.clone())
    };
    let Some(c) = capability_of(target, &op, &params) else {
        return Err((Code::Forbidden, format!("{op} isn't one of your abilities")));
    };
    if c.class == Class::Read {
        return Ok(strip(crate::server::handle(d, req, tx)));
    }
    let names = card::tools_of(target, &op, &params);
    let on = |list: &str| {
        card::tools_on(&r.card, list)
            .iter()
            .any(|t| names.contains(t))
    };
    let alone = on("on_its_own");
    let first = on("asks_first");
    if !alone && !first {
        return Err((
            Code::Forbidden,
            format!(
                "{} isn't on this routine's card: ask the person (routine_ask) or leave it",
                names.first().cloned().unwrap_or(op.clone())
            ),
        ));
    }
    if mode != "live" {
        // A check or a rehearsal: nothing changes. A preview of an outside call is made without being kept.
        if op == "remote_propose" {
            let mut req = req.clone();
            req.params.insert("dry_run".into(), json!(true));
            let mut v = strip(crate::server::handle(d, &req, tx));
            v["note"] = json!("Nothing was sent: this is what it would send.");
            return Ok(v);
        }
        return Ok(
            json!({"would": names.first(), "said": "Nothing changes in a check or a rehearsal: this would run."}),
        );
    }
    let reply = crate::server::handle(d, req, tx);
    if reply["ok"] != json!(true) {
        return Err((
            Code::BadRequest,
            reply["error"]["message"]
                .as_str()
                .unwrap_or("it failed")
                .to_string(),
        ));
    }
    let made = crate::assistant::engine::proposals_of(target, &op, &params, &reply);
    // The log line: what the op said it did, else its title, else the tool's name (not the tool's description).
    let title = reply["said"]
        .as_str()
        .or_else(|| reply["title"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            names
                .first()
                .cloned()
                .unwrap_or(op.clone())
                .replace('_', " ")
        });
    if made.is_empty() {
        // A local change, or a system one on its card: done.
        event(
            &d.db(),
            r.id,
            Some(ctx.run),
            "acted",
            "routine",
            &title,
            &json!({"tool": names.first(), "auto": true}),
            None,
            false,
        );
        return Ok(strip(reply));
    }
    if alone {
        let done = crate::assistant::engine::run_answer(d, true, &made);
        crate::trace::ev(
            "routine",
            "ran",
            json!({"routine": r.id, "op": op, "failed": done.failed}),
        );
        event(
            &d.db(),
            r.id,
            Some(ctx.run),
            if done.failed { "error" } else { "acted" },
            if done.failed {
                "worth_knowing"
            } else {
                "routine"
            },
            &done.titles.join("; "),
            &json!({"tool": names.first(), "auto": true, "said": done.words}),
            None,
            false,
        );
        return Ok(
            json!({"done": !done.failed, "results": done.results, "said": done.words,
                         "note": "On this routine's card: it ran at once (no preview waits)."}),
        );
    }
    // Asks first: the preview waits for the person, as a draft of this routine.
    let action = reply["action"].as_i64();
    let db = d.db();
    let id = event(
        &db,
        r.id,
        Some(ctx.run),
        "drafted",
        "needs_you",
        &title,
        &json!({"tool": names.first(), "action": action, "preview": reply["preview"]}),
        Some("open"),
        false,
    );
    crate::assistant::tasks::news(
        &db,
        None,
        "needs_you",
        "routine",
        &r.name,
        &format!("{} drafted something that waits for you: {title}", r.name),
        Some("Send it, change it, or drop it?"),
        &format!("routine-draft:{id}"),
    );
    super::refresh_flight(&db);
    drop(db);
    // In the shape a Slack or Jira write's reply has (`status`, `preview_id`, `title`, `preview`), so it reads the same.
    Ok(
        json!({"drafted": id, "status": "Drafted: it waits for the person's yes. Carry on.", "action": action,
              "title": title, "preview": reply["preview"], "class": "outside",
              "said": "Drafted: it waits for the person's yes. Carry on."}),
    )
}

/// A reply's result without the envelope.
fn strip(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("id");
        o.remove("ok");
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_console_voice_and_routines_themselves_are_closed_to_a_routine() {
        for op in [
            "routine",
            "console_show",
            "topic_open",
            "assistant_confirm",
            "listen_start",
            "settings_set",
            "remember",
        ] {
            assert!(closed(op), "{op}");
        }
        for op in ["remote_propose", "todo_add", "search"] {
            assert!(!closed(op), "{op}");
        }
    }
}
