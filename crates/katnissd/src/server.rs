//! `katnissd.sock`: newline-delimited JSON, one task per connection, same-uid peers only (PLAN A1.4,
//! Katniss PROTOCOL §1–3).

use std::os::unix::fs::MetadataExt;
use std::sync::Arc;

use katniss_core::jobs;
use katniss_core::proto::{self, Code, Request};
use katniss_core::store;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

use crate::state::{now, Daemon};
use crate::{ask, ops};

pub async fn serve(d: Arc<Daemon>, listener: UnixListener) {
    let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    loop {
        let stream = match listener.accept().await {
            Ok((s, _)) => s,
            Err(e) => {
                eprintln!("katnissd: accept failed: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                continue;
            }
        };
        let peer = stream.peer_cred().ok().map(|c| c.uid());
        if uid.is_none() || peer != uid {
            eprintln!("katnissd: refused a connection from uid {peer:?}");
            continue;
        }
        tokio::spawn(connection(d.clone(), stream));
    }
}

async fn connection(d: Arc<Daemon>, stream: UnixStream) {
    let (rd, mut wr) = stream.into_split();
    let mut rd = BufReader::new(rd);
    // Replies and events (an Ask streams) share one writer, so lines never interleave.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        while let Some(v) = rx.recv().await {
            if write(&mut wr, &v).await.is_err() {
                return;
            }
        }
    });
    let mut greeted = false;
    // Set by a `hello` with `scope: "agent"`: this connection then gets only what `agent::gate` allows (A8).
    let mut agent: Option<String> = None;
    // `scope: "assistant"` (A17.2, D41): every capability, with `system`/`spend` calls held for the person; the number
    // is her conversation (A17.3), 0 when the connection names none.
    let mut assistant: Option<i64> = None;
    // `scope: "routine"` (A26.5, D62): a routine's run; what it may change is its card's.
    let mut routine: Option<crate::routines::scope::Ctx> = None;
    // `scope: "gateway"` (A33.2): the phone gateway, before it knows a device; `scope: "phone"` with a `device`: that
    // device's own calls, each one through `phone::call` (the verdict of every op, default-deny).
    let mut gateway = false;
    let mut phone_dev: Option<String> = None;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let limit = proto::MAX_LINE as u64 + 1;
        match (&mut rd).take(limit).read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if buf.len() > proto::MAX_LINE {
            let _ = tx.send(json!({"error": "too_large"}));
            return;
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let reply = match proto::parse_request(line) {
            Err((id, why)) => proto::err(id, Code::BadRequest, why),
            Ok(req) if !greeted && req.op != "hello" => {
                proto::err(Some(req.id), Code::BadRequest, "send hello first")
            }
            Ok(mut req) => {
                let mut reply = match &agent {
                    Some(client) if req.op != "hello" => match crate::agent::gate(&d, &req.op) {
                        // Whatever the agent claims, a preview or an entry it makes carries its own name.
                        Ok(()) => {
                            req.params
                                .insert("created_by".into(), json!(format!("agent:{client}")));
                            handle(&d, &req, &tx)
                        }
                        Err(why) => proto::err(Some(req.id), Code::Forbidden, why),
                    },
                    _ if assistant.is_some() && req.op != "hello" => {
                        // How long each of her calls took in here, so a slow turn can be split into the model's time and the
                        // tools' (the stored turn only has the total).
                        let began = std::time::Instant::now();
                        let r = assistant_call(&d, &req, &tx, assistant.unwrap_or(0));
                        crate::trace::ev(
                            "assistant",
                            "op",
                            json!({"op": req.op, "tool": req.params.get("tool"),
                                   "ms": began.elapsed().as_millis() as i64, "ok": r["ok"]}),
                        );
                        r
                    }
                    _ if gateway && req.op != "hello" => crate::phone::gateway_call(&d, &req, &tx),
                    _ if phone_dev.is_some() && req.op != "hello" => {
                        crate::phone::call(&d, &req, &tx, phone_dev.as_deref().unwrap_or(""))
                    }
                    _ if routine.is_some() && req.op != "hello" => {
                        crate::routines::scope::call(&d, &req, &tx, routine.as_ref().expect("set"))
                    }
                    _ => handle(&d, &req, &tx),
                };
                // V8: every successful reply says what happened in a sentence (an op that knows better sets its own).
                if reply["ok"] == json!(true) && reply.get("said").is_none() {
                    let today = d.clock.day_key(crate::state::now());
                    if let Some(said) = crate::said::said(&req.op, &req.params, &reply, &today) {
                        reply["said"] = json!(said);
                    }
                }
                // Time logged or a status changed on a todo: Jira is looked at again at once (worklogs are proposed).
                if reply["ok"] == json!(true)
                    && matches!(
                        req.op.as_str(),
                        "time_add"
                            | "time_stop"
                            | "time_update"
                            | "time_delete"
                            | "todo_status"
                            | "jira_issue_edit"
                            | "act_apply"
                    )
                {
                    crate::connectors::sync_now("jira");
                }
                let said_hello = req.op == "hello" && reply["ok"] == json!(true);
                greeted |= said_hello;
                if said_hello
                    && req.params.get("scope").and_then(Value::as_str) == Some("assistant")
                {
                    assistant = Some(
                        req.params
                            .get("conversation")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                    );
                }
                if said_hello && req.params.get("scope").and_then(Value::as_str) == Some("gateway")
                {
                    gateway = true;
                }
                if said_hello && req.params.get("scope").and_then(Value::as_str) == Some("phone") {
                    phone_dev = req
                        .params
                        .get("device")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
                if said_hello && req.params.get("scope").and_then(Value::as_str) == Some("routine")
                {
                    routine = Some(crate::routines::scope::Ctx {
                        routine: req
                            .params
                            .get("routine")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        run: req.params.get("run").and_then(Value::as_i64).unwrap_or(0),
                    });
                }
                if said_hello
                    && agent.is_none()
                    && req.params.get("scope").and_then(Value::as_str) == Some("agent")
                {
                    let name: String = req
                        .params
                        .get("client")
                        .and_then(Value::as_str)
                        .unwrap_or("agent")
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || "-_. ".contains(*c))
                        .take(40)
                        .collect();
                    agent = Some(if name.trim().is_empty() {
                        "agent".into()
                    } else {
                        name.trim().to_string()
                    });
                }
                reply
            }
        };
        // Null: the op already queued its own reply (an Ask must answer before its first event).
        if !reply.is_null() && tx.send(reply).is_err() {
            return;
        }
    }
}

async fn write(wr: &mut tokio::net::unix::OwnedWriteHalf, v: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(v).expect("serialize");
    line.push(b'\n');
    wr.write_all(&line).await
}

pub(crate) fn handle(
    d: &Arc<Daemon>,
    req: &Request,
    tx: &tokio::sync::mpsc::UnboundedSender<Value>,
) -> Value {
    let id = req.id;
    let p = &req.params;
    match req.op.as_str() {
        "hello" => match p.get("protocol").and_then(Value::as_u64) {
            Some(v) if v == u64::from(proto::PROTOCOL) => proto::ok(
                id,
                json!({
                    "protocol": proto::PROTOCOL,
                    "daemon": katniss_core::VERSION,
                    "capabilities": ["status", "jobs", "projects", "backfill"],
                }),
            ),
            other => proto::err(
                Some(id),
                Code::BadRequest,
                format!(
                    "protocol {other:?} not spoken (daemon speaks {}); Katniss was updated, restart the client",
                    proto::PROTOCOL
                ),
            ),
        },
        "status" => proto::ok(id, d.status()),
        "jobs_list" => {
            let states: Vec<&str> = p
                .get("states")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let limit = p.get("limit").and_then(Value::as_i64).unwrap_or(50).clamp(1, 1000);
            match jobs::list(&d.db(), &states, limit) {
                Ok(list) => proto::ok(id, json!({"jobs": list})),
                Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
            }
        }
        "jobs_retry" | "jobs_cancel" => {
            let Some(job) = p.get("job").and_then(Value::as_i64) else {
                return proto::err(Some(id), Code::BadRequest, "\"job\" (a job id) is required");
            };
            let db = d.db();
            match jobs::get(&db, job) {
                Ok(None) => proto::err(Some(id), Code::NotFound, format!("no job {job}")),
                Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
                Ok(Some(before)) => {
                    let changed = if req.op == "jobs_retry" {
                        jobs::retry(&db, job, now())
                    } else {
                        jobs::cancel(&db, job, now())
                    };
                    match changed {
                        Ok(changed) => proto::ok(id, json!({"changed": changed, "was": before.state})),
                        Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
                    }
                }
            }
        }
        "backfill_start" => {
            let days = p
                .get("days")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(d.config.backfill.days));
            if !(1..=3650).contains(&days) {
                return proto::err(Some(id), Code::BadRequest, "\"days\" must be 1..3650");
            }
            let db = d.db();
            let t = now();
            match katniss_collect::backfill::start(&db, &d.config, days as u32) {
                Ok(sources) => {
                    // Run the collectors now instead of at their next turn.
                    let _ = db.execute(
                        "UPDATE jobs SET next_at=?1, updated_at=?1 WHERE kind='collect' AND state='queued'",
                        [t],
                    );
                    proto::ok(id, json!({"days": days, "sources": sources}))
                }
                Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
            }
        }
        "backfill_status" => match katniss_collect::backfill::pending(&d.db()) {
            Ok(p) => proto::ok(
                id,
                json!({"pending": p.into_iter().map(|(s, days)| json!({"source": s, "days": days})).collect::<Vec<_>>()}),
            ),
            Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
        },
        "day_close" => {
            let day = match p.get("day").and_then(Value::as_str) {
                Some(d) if chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok() => d.to_string(),
                Some(_) => return proto::err(Some(id), Code::BadRequest, "\"day\" must be YYYY-MM-DD"),
                None => d.clock.day_key(now()),
            };
            if !d.llm().enabled || !d.config.vault.enabled {
                return proto::err(
                    Some(id),
                    Code::BadRequest,
                    "closing a day needs llm.enabled and vault.enabled in config.toml",
                );
            }
            match crate::dayclose::request(&d.db(), &day, now()) {
                Ok(()) => proto::ok(id, json!({"day": day, "queued": true})),
                Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
            }
        }
        "days_list" => {
            let limit = p.get("limit").and_then(Value::as_i64).unwrap_or(14).clamp(1, 400);
            let db = d.db();
            let rows = db
                .prepare("SELECT day, COALESCE(state, ''), draft_at, closed_at, amended_at, standup FROM days ORDER BY day DESC LIMIT ?1")
                .and_then(|mut q| {
                    q.query_map([limit], |r| {
                        Ok(json!({"day": r.get::<_, String>(0)?, "state": r.get::<_, String>(1)?,
                                  "draft_at": r.get::<_, Option<i64>>(2)?, "closed_at": r.get::<_, Option<i64>>(3)?,
                                  "amended_at": r.get::<_, Option<i64>>(4)?, "standup": r.get::<_, Option<String>>(5)?}))
                    })
                    .and_then(|r| r.collect::<Result<Vec<_>, _>>())
                });
            match rows {
                Ok(days) => proto::ok(id, json!({"days": days})),
                Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
            }
        }
        "projects_list" => {
            let db = d.db();
            match store::list_projects(&db) {
                Ok(mut list) => {
                    // Keys excluded in config.toml apply even before a collector meets the project.
                    let cfg: Vec<String> = d
                        .config
                        .projects
                        .exclude
                        .iter()
                        .map(|k| k.to_ascii_lowercase())
                        .collect();
                    for p in &mut list {
                        p.excluded |= cfg.contains(&p.key.to_ascii_lowercase());
                    }
                    proto::ok(id, json!({"projects": list}))
                }
                Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
            }
        }
        "projects_rename" | "projects_exclude" => {
            let Some(sel) = p.get("project").and_then(Value::as_str) else {
                return proto::err(Some(id), Code::BadRequest, "\"project\" (id, key or name) is required");
            };
            let db = d.db();
            let found = match store::find_project(&db, sel) {
                Ok(Ok(pid)) => pid,
                Ok(Err(store::FindError::NotFound)) => {
                    return proto::err(Some(id), Code::NotFound, format!("no project {sel:?}; see `katniss projects list`"))
                }
                Ok(Err(store::FindError::Ambiguous(keys))) => {
                    return proto::err(
                        Some(id),
                        Code::BadRequest,
                        format!("{sel:?} matches several projects ({}); use the key", keys.join(", ")),
                    )
                }
                Err(e) => return proto::err(Some(id), Code::Internal, e.to_string()),
            };
            let done = if req.op == "projects_rename" {
                let Some(name) = p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) else {
                    return proto::err(Some(id), Code::BadRequest, "\"name\" is required");
                };
                store::rename_project(&db, found, name)
            } else {
                let excluded = p.get("excluded").and_then(Value::as_bool).unwrap_or(true);
                store::set_project_excluded(&db, found, excluded)
            };
            match done {
                Ok(()) => match store::list_projects(&db) {
                    Ok(list) => proto::ok(id, json!({"project": list.into_iter().find(|x| x.id == found)})),
                    Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
                },
                Err(e) => proto::err(Some(id), Code::Internal, e.to_string()),
            }
        }
        "settings_list" => done(id, crate::settings_ops::list(d)),
        // The usage report `katniss usage` prints; the usage endpoint may be asked (cached 60 s).
        "usage" => done(id, tokio::task::block_in_place(|| crate::settings_ops::usage_report(d, p))),
        // `katniss doctor`'s checks, run by the CLI binary beside this one (it checks this daemon from outside).
        "doctor" => done(id, tokio::task::block_in_place(|| crate::settings_ops::doctor(d))),
        "settings_set" => done(id, crate::settings_ops::set(d, p)),
        "voice_list" => done(id, crate::voice_ops::list(d)),
        "voice_preview" => done(id, tokio::task::block_in_place(|| crate::voice_ops::preview(d, p))),
        "voice_stop" => done(id, crate::voice_ops::stop()),
        "agent_test" => done(id, crate::settings_ops::agent_test(d, p)),
        "session_turns" => done(id, crate::agent_ops::session_turns(d, p)),
        "commits_list" => done(id, crate::agent_ops::commits_list(d, p)),
        "prs_list" => done(id, crate::agent_ops::prs_list(d, p)),
        "features_list" => done(id, crate::agent_ops::features_list(d, p)),
        "day_get" => done(id, crate::agent_ops::day_get(d, p)),
        "day_timeline" => done(id, crate::agent_ops::day_timeline(d, p)),
        "project_context" => done(id, crate::agent_ops::project_context(d, p)),
        "activity" => done(id, crate::agent_ops::activity(d, p)),
        "slack_followed" => done(id, crate::agent_ops::slack_followed(d, p)),
        "slack_search" => done(id, crate::agent_ops::slack_search(d, p)),
        "slack_thread" => done(id, crate::agent_ops::slack_thread(d, p)),
        "mail_search" => done(id, crate::agent_ops::mail_search(d, p)),
        "mail_thread" => done(id, crate::agent_ops::mail_thread(d, p)),
        "jira_issues" => done(id, crate::agent_ops::jira_issues(d, p)),
        "jira_issue" => done(id, crate::agent_ops::jira_issue(d, p)),
        "integrations_status" => done(id, crate::connectors::status(d)),
        // Network calls (a blocking HTTP client) must not run on the async worker itself.
        "integration_options" => done(id, tokio::task::block_in_place(|| crate::connectors::options(d, p))),
        "integration_select" => done(id, crate::connectors::select(d, p)),
        "integration_purge" => done(id, crate::connectors::purge(d, p)),
        "integration_sync" => {
            crate::connectors::sync_now(p.get("integration").and_then(Value::as_str).unwrap_or("all"));
            proto::ok(id, json!({"queued": true}))
        }
        "gmail_connect" => done(id, crate::connectors::gmail_connect(d, p)),
        // T3 Code by voice (A19): every call reaches T3's server, so it runs off the async workers.
        "t3_overview" => done(id, tokio::task::block_in_place(|| crate::t3_ops::overview(d, p))),
        "t3_thread" => done(id, tokio::task::block_in_place(|| crate::t3_ops::thread(d, p))),
        "t3_projects" => done(id, tokio::task::block_in_place(|| crate::t3_ops::projects(d, p))),
        "t3_models" => done(id, tokio::task::block_in_place(|| crate::t3_ops::models(d, p))),
        "t3_queue" => done(id, tokio::task::block_in_place(|| crate::t3_ops::queue(d, p))),
        "t3_pr" => done(id, tokio::task::block_in_place(|| crate::t3_ops::pr(d, p))),
        "t3_start" => done(id, tokio::task::block_in_place(|| crate::t3_ops::start(d, p))),
        "t3_answer" => done(id, tokio::task::block_in_place(|| crate::t3_ops::answer(d, p))),
        "t3_queue_change" => done(id, tokio::task::block_in_place(|| crate::t3_ops::queue_change(d, p))),
        "t3_project_add" => done(id, tokio::task::block_in_place(|| crate::t3_ops::project_add(d, p))),
        "t3_pr_reply" => done(id, tokio::task::block_in_place(|| crate::t3_ops::pr_reply(d, p))),
        "t3_ci_rerun" => done(id, tokio::task::block_in_place(|| crate::t3_ops::ci_rerun(d, p))),
        "t3_organize" => done(id, tokio::task::block_in_place(|| crate::t3_ops::organize(d, p))),
        "t3_rename" => done(id, tokio::task::block_in_place(|| crate::t3_ops::rename(d, p))),
        "t3_configure" => done(id, tokio::task::block_in_place(|| crate::t3_ops::configure(d, p))),
        "t3_project_change" => done(id, tokio::task::block_in_place(|| crate::t3_ops::project_change(d, p))),
        "t3_pr_watch" => done(id, tokio::task::block_in_place(|| crate::t3_ops::pr_watch(d, p))),
        "t3_issue_link" => done(id, tokio::task::block_in_place(|| crate::t3_ops::issue_link(d, p))),
        "t3_open" => done(id, tokio::task::block_in_place(|| crate::t3_ops::open(d, p))),
        "t3_stop" => done(id, tokio::task::block_in_place(|| crate::t3_ops::stop(d, p))),
        "t3_project_remove" => done(id, tokio::task::block_in_place(|| crate::t3_ops::project_remove(d, p))),
        "t3_connect" => done(id, crate::t3_ops::connect(d, p)),
        // Self-care (A31, D65): her backups, repairs and changes to herself, one op by `action`.
        "heal" => done(id, tokio::task::block_in_place(|| crate::selfcare::op(d, p))),
        // Her hands (A32, D66): one op by `action`; the host decides run, ask or refuse.
        "hands" => done(id, tokio::task::block_in_place(|| crate::hands::op(d, p))),
        // The phone (A33): the laptop's side. `phone {action}` is her tool and the CLI's; `phone_approve` is the person's yes.
        "phone" => done(id, crate::phone::op(d, p)),
        "phone_approve" => done(id, crate::phone::approve(d, p)),
        // The Shortcut's token, shown once to the person at the terminal (A33.12): a secret she never sees.
        "phone_token" => done(id, crate::phone::token_op(d, p)),
        // The gateway's own ops answer only on its connection (`phone::gateway_call`).
        "phone_info" | "phone_auth" | "phone_claim" | "phone_pair_state" | "phone_subscribe" => {
            proto::err(Some(id), Code::Forbidden, "only the phone gateway's connection speaks the pairing wire")
        }
        "social_status" => done(id, crate::social::status(d)),
        "social_app" => done(id, crate::social::store_app(d, p)),
        "social_connect" => done(id, crate::social::connect(d, p)),
        "social_refresh" => done(id, tokio::task::block_in_place(|| crate::social::refresh(d, p))),
        "social_disconnect" => done(id, crate::social::disconnect(d, p)),
        "social_projects" => done(id, crate::social::projects(d)),
        "social_media" => done(id, crate::social::media(d, p)),
        "social_project_public" => done(id, crate::social::project_public(d, p)),
        "post_create" => done(id, tokio::task::block_in_place(|| crate::social::create(d, p))),
        "post_edit" => done(id, crate::social::edit(d, p)),
        "post_get" => done(id, crate::social::get(d, p)),
        "post_list" => done(id, crate::social::list(d, p)),
        "post_retry" => done(id, crate::social::retry(d, p)),
        "post_resolve" => done(id, crate::social::resolve(d, p)),
        "post_delete" => done(id, tokio::task::block_in_place(|| crate::social::delete(d, p))),
        "pending_list" => done(id, crate::connectors::pending_list(d, p)),
        // Network calls (a blocking HTTP client) must not run on the async worker itself.
        "pending_confirm" => done(id, tokio::task::block_in_place(|| crate::connectors::pending_confirm(d, p))),
        "pending_discard" => done(id, crate::connectors::pending_discard(d, p)),
        "mail_compose" => done(id, crate::connectors::mail_compose(d, p)),
        "mail_list" => done(id, crate::connectors::mail_list(d, p)),
        "jira_issue_edit" => done(id, crate::connectors::jira_issue_edit(d, p)),
        "jira_move" => done(id, crate::connectors::jira_move(d, p)),
        // Network calls (a blocking HTTP client) must not run on the async worker itself.
        "jira_options" => done(id, tokio::task::block_in_place(|| crate::connectors::jira_options(d, p))),
        "jira_comment" => done(id, crate::connectors::jira_comment(d, p)),
        // Each starts the human's slack-mcp or jira-mcp (a child process, network calls).
        "remote_tools" => done(id, tokio::task::block_in_place(|| crate::connectors::remote_tools(d, p))),
        "remote_read" => done(id, tokio::task::block_in_place(|| crate::connectors::remote_read(d, p))),
        "remote_propose" => done(id, crate::connectors::remote_propose(d, p)),
        // Change with AI: a proposal is one model call and making it may send to Jira, so neither runs on the async
        // worker itself.
        "act_info" => done(id, crate::act::info(d, p)),
        "act_plan" => done(id, tokio::task::block_in_place(|| crate::act::plan(d, p))),
        "act_apply" => done(id, tokio::task::block_in_place(|| crate::act::apply(d, p))),
        "act_discard" => done(id, crate::act::discard(d, p)),
        "search" => done(id, ops::search(d, p)),
        "resolve" => done(id, ops::resolve(d, p)),
        "memory_list" => done(id, ops::memory_list(d, p)),
        "entity_get" => done(id, ops::entity_get(d, p)),
        "inbox_list" => done(id, ops::inbox_list(d, p)),
        "ask_history" => done(id, ops::ask_history(d, p)),
        "todo_list" => done(id, ops::todo_list(d, p)),
        "meeting_list" => done(id, ops::meeting_list(d, p)),
        "people_list" => done(id, ops::people_list(d, p)),
        "meeting_live" => proto::ok(id, crate::detect::live(d)),
        "meeting_start" => done(id, ops::meeting_start(d, p)),
        "meeting_stop" => done(id, ops::meeting_stop(d, p)),
        "meeting_mark" => done(id, ops::meeting_mark(d, p)),
        "meeting_resume" => done(id, ops::meeting_resume(d, p)),
        "subscribe" => subscribe(d, id, p, tx),
        "meeting_get" => done(id, ops::meeting_get(d, p)),
        "meeting_do" => done(id, ops::meeting_do(d, p)),
        "todo_get" => done(id, ops::todo_get(d, p)),
        "todo_add" => done(id, ops::todo_add(d, p)),
        "todo_parse" => done(id, ops::todo_parse(d, p)),
        "todo_update" => done(id, ops::todo_update(d, p)),
        "todo_status" => done(id, ops::todo_status(d, p)),
        "todo_snooze" => done(id, ops::todo_snooze(d, p)),
        "time_start" => done(id, ops::time_start(d, p)),
        "time_stop" => done(id, ops::time_stop(d, p)),
        "time_running" => done(id, ops::time_running(d, p)),
        "time_add" => done(id, ops::time_add(d, p)),
        "time_update" => done(id, ops::time_update(d, p)),
        "time_delete" => done(id, ops::time_delete(d, p)),
        "time_day" => done(id, ops::time_day(d, p)),
        // Network calls (a blocking HTTP client) must not run on the async worker itself.
        "inbox_resolve" => done(id, tokio::task::block_in_place(|| ops::inbox_resolve(d, p))),
        "ask" => ask_start(d, id, p, tx),
        // The assistant's door to Katniss (D35): one Katniss op, gated by its capability on an assistant connection.
        "panel_call" => match tokio::task::block_in_place(|| crate::assistant::panel_call(p)) {
            Ok(v) => proto::ok(id, v),
            Err(e) => proto::err(Some(id), Code::Internal, e),
        },
        // What the assistant holds for the person (D31, D41), and the person's answer (never an assistant's or agent's).
        "confirm_list" => proto::ok(id, crate::assistant::list()),
        "confirm_answer" => confirm_answer(d, id, p, tx),
        // Talking to Katniss (A17.3): the person's side of the conversation, streamed like an Ask.
        "assistant_begin" => crate::assistant::engine::begin(d, id, p, tx),
        "assistant_turn" => crate::assistant::engine::turn(d, id, p, tx),
        "assistant_answer" => crate::assistant::engine::answer(d, id, p, tx),
        "assistant_stop" => proto::ok(id, crate::assistant::engine::stop(d, p)),
        "assistant_undo" => crate::assistant::engine::undo_op(d, id, p),
        // The gate on Claude's other tools (D81): called by the hook of her own session, not by the model.
        // It waits for the person's yes, so it must not hold one of the runtime's threads.
        "outside_gate" => match tokio::task::block_in_place(|| crate::assistant::outside::gate(d, p)) {
            Ok(v) => proto::ok(id, v),
            Err(e) => proto::err(Some(id), Code::BadRequest, e),
        },
        "assistant_list" => crate::assistant::engine::list(d, id, p),
        "assistant_get" => crate::assistant::engine::get(d, id, p),
        "assistant_released" => crate::assistant::engine::released(d, id, p),
        "assistant_stats" => crate::assistant::engine::stats_op(d, id, p),
        "assistant_drop" => crate::assistant::engine::drop_op(d, id, p),
        // Several things at once (A18): tasks that watch, the floor, quiet rules, drafts.
        "task_list" => done(id, crate::assistant::tasks::task_list(d, p)),
        "task_get" => done(id, crate::assistant::tasks::task_get(d, p)),
        "task_watch" => done(id, crate::assistant::tasks::task_watch(d, p)),
        "routine" => done(id, crate::routines::op(d, p)),
        "task_cancel" => done(id, crate::assistant::tasks::task_cancel(d, p)),
        "task_snooze" => done(id, crate::assistant::tasks::task_snooze(d, p)),
        "quiet_set" => done(id, crate::assistant::tasks::quiet_set(d, p)),
        "missed_list" => done(id, crate::assistant::tasks::missed_list(d, p)),
        "attention_list" => done(id, crate::assistant::engine::attention_list(d)),
        "attention_next" => done(id, crate::assistant::engine::attention_next(d)),
        "draft_start" => done(id, crate::assistant::tasks::draft_start(d, p)),
        "draft_change" => done(id, crate::assistant::tasks::draft_change(d, p)),
        "draft_send" => done(id, tokio::task::block_in_place(|| crate::assistant::tasks::draft_send(d, p))),
        // Her console (A21.5, A21.7): tabs, the overview, focus, pin, size; `console_state` is the panel's report.
        "console_open" => done(id, crate::assistant::engine::console_op(d, "console_open", p)),
        "console_close" => done(id, crate::assistant::engine::console_op(d, "console_close", p)),
        "console_pin" => done(id, crate::assistant::engine::console_op(d, "console_pin", p)),
        "console_size" => done(id, crate::assistant::engine::console_op(d, "console_size", p)),
        "console_show" => done(id, crate::assistant::engine::console_op(d, "console_show", p)),
        "console_close_tab" => done(id, crate::assistant::engine::console_op(d, "console_close_tab", p)),
        "console_state" => done(id, crate::assistant::engine::console_op(d, "console_state", p)),
        "console_scroll" => done(id, crate::assistant::engine::console_op(d, "console_scroll", p)),
        "console_new_tab" => done(id, crate::assistant::engine::console_op(d, "console_new_tab", p)),
        "console_attach" => done(id, tokio::task::block_in_place(|| crate::attach::op_attach(d, p))),
        "console_detach" => {
            crate::assistant::engine::detach(p.get("index").and_then(Value::as_u64).map(|n| n as usize));
            crate::assistant::engine::attention_changed();
            proto::ok(id, json!({"said": "Taken off."}))
        }
        // Her console (A21.6): operations on the card in view, no model.
        // The director's (A22.5): her topics, the machine, her memory.
        "topic_open" | "topic_rename" | "topic_list" | "topic_delete" => {
            done(id, crate::assistant::director::topic_op(d, &req.op, p))
        }
        "system_now" => done(id, crate::machine::system_now(d)),
        "machine_set" => done(id, crate::machine::machine_set(d, p)),
        "remember" | "forget" | "memories" => {
            done(id, crate::assistant::memory::op(&d.db(), &req.op, p))
        }
        // Her skills (D68): the person's ways of doing things, as files she loads when a request is about one.
        "skill_list" | "skill_get" | "skill_save" | "skill_remove" => done(
            id,
            crate::assistant::skills::op(&katniss_core::skills::dir(&d.paths), &req.op, p),
        ),
        // What she has learned about how the person works (D73): lessons, the ledger's notes, the daily look-back.
        "learn" => done(
            id,
            tokio::task::block_in_place(|| {
                crate::assistant::learn::op(d, p, crate::assistant::director::persons_turn())
            }),
        ),
        "card_filter" | "card_sort" | "card_reset" | "card_more" | "card_read" | "card_select" => {
            done(id, crate::assistant::engine::card_op(d, &req.op, p))
        }
        // T3 Code (A19's part that A18 needs): a thread by name, a prompt as a preview, a merge.
        "t3_threads" => done(id, crate::t3::threads(d, p)),
        "t3_send" => done(id, crate::t3::send(d, p)),
        "t3_pr_merge" => done(id, tokio::task::block_in_place(|| crate::t3::pr_merge(d, p))),
        // Test plumbing for spike P3 and the end-to-end tests: news from a fake event source.
        "news_inject" => done(id, news_inject(d, p)),
        // Her ears (A17.4): the talk key down, up, or let go without a turn. The key-up runs whisper (≈ 1 s).
        "listen_start" => tokio::task::block_in_place(|| crate::ears::start(d, id, p)),
        "listen_stop" => tokio::task::block_in_place(|| crate::ears::stop(d, id, p)),
        "listen_cancel" => tokio::task::block_in_place(|| crate::ears::cancel(d, id, p)),
        "wake_status" => proto::ok(id, crate::wake::status()),
        "voiceprint_enroll" => done(id, tokio::task::block_in_place(|| crate::voiceprint::enroll(d, p))),
        // Her own question: only on her connection (`assistant_call`).
        "assistant_ask" | "assistant_split" | "assistant_note" | "assistant_say" | "assistant_confirm" => {
            proto::err(Some(id), Code::Forbidden, "only her own connection works with her streams")
        }
        "ask_cancel" => match p.get("ask").and_then(Value::as_u64) {
            Some(n) => proto::ok(id, json!({"cancelled": ask::cancel(n)})),
            None => proto::err(Some(id), Code::BadRequest, "\"ask\" (the number from the reply) is required"),
        },
        other => proto::err(Some(id), Code::UnknownOp, format!("unknown op {other:?}")),
    }
}

/// One call on an assistant connection: run, held for the person, or refused (`assistant/mod.rs`). What ran, was
/// held or was asked is told to her conversation (`assistant::engine`).
fn assistant_call(
    d: &Arc<Daemon>,
    req: &Request,
    tx: &tokio::sync::mpsc::UnboundedSender<Value>,
    conv: i64,
) -> Value {
    use crate::assistant::{engine, gate, hold, persons_only, undo, Gate};
    use katniss_core::capabilities::Target;
    // The director's session stands for the turn she is running (A22: one session, its turns in topics).
    let conv = crate::assistant::director::tag(conv);
    if persons_only(&req.op) {
        return proto::err(
            Some(req.id),
            Code::Forbidden,
            "only the person answers her, confirms or talks to her (D31)",
        );
    }
    if req.op == "assistant_confirm" {
        return match crate::assistant::director::answer_preview(d, &req.params) {
            Ok(v) => proto::ok(req.id, v),
            Err(e) => proto::err(Some(req.id), Code::BadRequest, e),
        };
    }
    if req.op == "assistant_say" {
        return match crate::assistant::director::say(d, conv, &req.params) {
            Ok(v) => proto::ok(req.id, v),
            Err(e) => proto::err(Some(req.id), Code::BadRequest, e),
        };
    }
    if req.op == "assistant_ask" {
        return match engine::ask(d, conv, &req.params) {
            Ok(v) => proto::ok(req.id, v),
            Err(e) => proto::err(Some(req.id), Code::BadRequest, e),
        };
    }
    // Her own ways of working with her other streams (A18.3): only on her connection.
    if req.op == "assistant_split" || req.op == "assistant_note" {
        let r = if req.op == "assistant_split" {
            engine::split(d, conv, &req.params)
        } else {
            engine::note(conv, &req.params)
        };
        return match r {
            Ok(v) => proto::ok(req.id, v),
            Err(e) => proto::err(Some(req.id), Code::BadRequest, e),
        };
    }
    // A watch, a draft and a coding prompt belong to the stream that asked for them.
    let mut req = req.clone();
    if matches!(
        req.op.as_str(),
        "task_watch" | "draft_start" | "t3_send" | "t3_start" | "routine"
    ) && conv != 0
    {
        req.params.entry("conversation").or_insert(json!(conv));
    }
    // Which of her turns drafts or starts a routine (A26): Start isn't taken in the turn that wrote the card.
    if req.op == "routine" {
        let k = if crate::assistant::director::on(d) {
            Some(format!(
                "request:{}",
                crate::assistant::director::request_no()
            ))
        } else {
            engine::turn_key(conv)
        };
        if let Some(k) = k {
            req.params.insert("turn".into(), json!(k));
        }
    }
    // Her hands act for the turn that asked: the host knows which turn it is, and which turns read outside text (§10.4).
    if req.op == "hands" && conv != 0 {
        req.params.entry("conversation").or_insert(json!(conv));
        let k = if crate::assistant::director::on(d) {
            Some(format!(
                "request:{}",
                crate::assistant::director::request_no()
            ))
        } else {
            engine::turn_key(conv)
        };
        if let Some(k) = k {
            req.params.insert("turn".into(), json!(k));
        }
    }
    if conv != 0 && crate::hands::taints(&req.op, &req.params) {
        let k = if crate::assistant::director::on(d) {
            Some(format!(
                "request:{}",
                crate::assistant::director::request_no()
            ))
        } else {
            engine::turn_key(conv)
        };
        crate::hands::taint(conv, k);
    }
    let req = &req;
    let (target, op, params) = if req.op == "panel_call" {
        let op = req
            .params
            .get("panel_op")
            .or_else(|| req.params.get("op"))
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
    // A turn from the phone (A33.4): what only the laptop may do is refused when she calls it, with the words the phone shows.
    // With full control the app's own turns are not limited either; a Shortcut's turn always is.
    if crate::assistant::director::phone_turn()
        && (crate::assistant::director::shortcut_turn() || !crate::phone::full_control(d))
        && crate::phone::verdict_of_target(target, &op, &params)
            == katniss_core::phone::Verdict::Laptop
    {
        crate::phone::shortcut::note_refused();
        return proto::err_reason(
            Some(req.id),
            Code::Forbidden,
            katniss_core::phone::NEEDS_LAPTOP,
            "needs_laptop",
        );
    }
    // Typed in text mode (A23, D58): the tabs are the person's, and what they typed runs without a yes.
    let text = crate::assistant::director::text_turn();
    // The phone has no tabs of its own to protect: with full control (D71) a request from the app may open, switch and close the
    // console's tabs, as a spoken request at the laptop may (found on the phone: "close the tabs I'm not using" was refused).
    let tabs_are_hers_to_manage = crate::assistant::director::phone_turn()
        && !crate::assistant::director::shortcut_turn()
        && crate::phone::full_control(d);
    if text
        && !tabs_are_hers_to_manage
        && target == Target::Katniss
        && matches!(
            op.as_str(),
            "topic_open" | "console_show" | "console_close_tab" | "console_new_tab"
        )
    {
        return proto::err(
            Some(req.id),
            Code::Forbidden,
            "In text mode the person opens, switches and closes tabs; work in the tab in front.",
        );
    }
    // Asked of their coding threads, Jira or Slack (D64): it runs without a yes, spoken too.
    // Not from a Shortcut (A33.12): its token can be shared, so what it asks that changes something waits for a tap in the app.
    // Except what reaches another person from words the ears were unsure of: that waits for the person's yes (D74).
    let doubt_holds = crate::assistant::director::doubtful_turn()
        && crate::assistant::reaches_a_person(target, &op, &params);
    if doubt_holds {
        crate::trace::ev("director", "doubt_held", json!({"op": op}));
    }
    let asked = crate::assistant::director::persons_turn()
        && !crate::assistant::director::shortcut_turn()
        && !doubt_holds
        && crate::assistant::runs_when_asked(target, &op, &params);
    let at_once = text || asked;
    let why = if text { "text_mode_ran" } else { "asked_ran" };
    let gated = match gate(target, &op, &params) {
        Gate::Confirm(..) if at_once => {
            crate::trace::ev("director", why, json!({"op": op, "held": true}));
            Gate::Run
        }
        g => g,
    };
    match gated {
        Gate::Run => {
            let before = undo::before(d, target, &op, &params);
            let mut reply = handle(d, req, tx);
            if at_once {
                // A preview it made is the person's to run: their typing, or their asking for it, was their yes.
                let made = engine::proposals_of(target, &op, &params, &reply);
                if !made.is_empty() {
                    let done = engine::run_answer(d, true, &made);
                    crate::trace::ev(
                        "director",
                        why,
                        json!({"op": op, "titles": done.titles, "failed": done.failed}),
                    );
                    engine::ran_typed(conv, &done.titles, &done.words);
                    let note = match (text, done.failed) {
                        (true, true) => "Typed in text mode: it ran at once, and failed (see results).",
                        (true, false) => "Typed in text mode: it ran at once (no preview waits).",
                        (false, true) => "They asked for it, so it ran at once, and failed (see results).",
                        (false, false) => {
                            "They asked for it, so it ran at once (no preview waits): say what you did."
                        }
                    };
                    return proto::ok(
                        req.id,
                        json!({"done": !done.failed, "results": done.results, "said": done.words, "note": note}),
                    );
                }
            }
            // The said of a reply is needed for what she did; the connection loop would add it later.
            if reply["ok"] == json!(true) && reply.get("said").is_none() {
                let today = d.clock.day_key(now());
                if let Some(s) = crate::said::said(&op, &params, &reply, &today) {
                    reply["said"] = json!(s);
                }
            }
            engine::observe(d, conv, target, &op, &params, &reply, before.as_ref());
            reply
        }
        Gate::Confirm(_, question) => {
            let r = hold(conv, target, &op, params.clone(), question.clone());
            if let Some(n) = r["held"].as_u64() {
                engine::held(d, conv, n, &question, &op, &params);
            }
            proto::ok(req.id, r)
        }
        Gate::Refuse(why) => proto::err(Some(req.id), Code::Forbidden, why),
    }
}

/// `news_inject {said, offer?, priority?, subject?}`: news from a fake event source, for spike P3 (the announcements'
/// timing judged by ear) and the tests. Refused unless the daemon was started with `KATNISS_FAKE_EVENTS=1`.
fn news_inject(d: &Arc<Daemon>, p: &serde_json::Map<String, Value>) -> ops::OpResult {
    if std::env::var("KATNISS_FAKE_EVENTS").as_deref() != Ok("1") {
        return Err((
            Code::Forbidden,
            "fake events are off (KATNISS_FAKE_EVENTS=1)".into(),
        ));
    }
    let said = p
        .get("said")
        .and_then(Value::as_str)
        .ok_or((Code::BadRequest, "\"said\" is required".to_string()))?;
    let priority = p.get("priority").and_then(Value::as_str).unwrap_or("info");
    let subject = p.get("subject").and_then(Value::as_str).unwrap_or("");
    let event = format!(
        "fake:{}",
        p.get("event")
            .and_then(Value::as_str)
            .map_or_else(|| now().to_string() + said, str::to_string)
    );
    let n = crate::assistant::tasks::news(
        &d.db(),
        None,
        priority,
        p.get("kind").and_then(Value::as_str).unwrap_or("fake"),
        subject,
        said,
        p.get("offer").and_then(Value::as_str),
        &event,
    );
    crate::assistant::engine::attention_changed();
    Ok(json!({"news": n, "said": "Queued."}))
}

/// `confirm_answer {held, yes}`: the person's answer to a held call. Yes runs it as it was asked; no drops it. Once only.
fn confirm_answer(
    d: &Arc<Daemon>,
    id: u64,
    p: &serde_json::Map<String, Value>,
    tx: &tokio::sync::mpsc::UnboundedSender<Value>,
) -> Value {
    let Some(n) = p.get("held").and_then(Value::as_u64) else {
        return proto::err(
            Some(id),
            Code::BadRequest,
            "\"held\" (the number of the held action) is required",
        );
    };
    let Some(h) = crate::assistant::take(n) else {
        return proto::err(
            Some(id),
            Code::NotFound,
            "nothing is waiting for that answer any more",
        );
    };
    if p.get("yes") != Some(&json!(true)) {
        if h.op == "phone_approve" {
            crate::phone::decline(d, &h.params);
        }
        return proto::ok(id, json!({"dropped": true, "said": "All right, I won't."}));
    }
    match h.target {
        katniss_core::capabilities::Target::Katniss => handle(
            d,
            &Request {
                id,
                op: h.op,
                params: h.params,
            },
            tx,
        ),
        katniss_core::capabilities::Target::Panel => {
            let mut call = serde_json::Map::new();
            call.insert("op".into(), json!(h.op));
            call.insert("params".into(), Value::Object(h.params));
            match tokio::task::block_in_place(|| crate::assistant::panel_call(&call)) {
                Ok(v) => proto::ok(id, v),
                Err(e) => proto::err(Some(id), Code::Internal, e),
            }
        }
    }
}

fn done(id: u64, r: ops::OpResult) -> Value {
    match r {
        Ok(v) => proto::ok(id, v),
        Err((code, message)) => proto::err(Some(id), code, message),
    }
}

/// `ask {question, history?: [{q, a}]}`: replies `{ask: n}` at once, then streams `ask_*` events.
fn ask_start(
    d: &Arc<Daemon>,
    id: u64,
    p: &serde_json::Map<String, Value>,
    tx: &tokio::sync::mpsc::UnboundedSender<Value>,
) -> Value {
    let Some(question) = p
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|q| !q.is_empty())
    else {
        return proto::err(Some(id), Code::BadRequest, "\"question\" is required");
    };
    if !d.llm().enabled {
        return proto::err(
            Some(id),
            Code::NotReady,
            "Ask needs the LLM; set `[llm] enabled = true` in config.toml",
        );
    }
    let history: Vec<(String, String)> = p
        .get("history")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|t| Some((t["q"].as_str()?.to_string(), t["a"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let (n, stop) = ask::register();
    let _ = tx.send(proto::ok(id, json!({"ask": n})));
    let (d, tx, question) = (d.clone(), tx.clone(), question.to_string());
    std::thread::spawn(move || {
        let question_text = question.clone();
        let send = |ev| {
            let _ = tx.send(ask::event_json(n, ev));
        };
        match katniss_core::db::open(&d.paths.db_file()) {
            Err(e) => send(ask::Event::Failed(e.to_string())),
            Ok(conn) => {
                let client = katniss_llm::Client::new(&d.llm(), &d.paths);
                let embed = |q: &str| {
                    katniss_index::embed::query_vector(q, std::time::Duration::from_secs(2))
                };
                let note_path = |i: &str| ask::note_path_in(&conn, i);
                let env = ask::Env {
                    conn: &conn,
                    client: &client,
                    clock: &d.clock,
                    now: now(),
                    embed: &embed,
                    note_path: &note_path,
                };
                ask::run(&env, &question, &history, &stop, &mut |ev| {
                    if let ask::Event::Done {
                        text,
                        citations,
                        mode,
                        ..
                    } = &ev
                    {
                        ask::save(&conn, now(), &question_text, text, citations, mode);
                    }
                    send(ev)
                });
            }
        }
        ask::finish(n);
    });
    Value::Null
}

/// `subscribe {topics: ["meeting"]}`: replies at once, then sends `{"event":"meeting", ...}` (what `meeting_live`
/// answers) whenever it changes, at most every 100 ms and at least every second, until the connection closes.
fn subscribe(
    d: &Arc<Daemon>,
    id: u64,
    p: &serde_json::Map<String, Value>,
    tx: &tokio::sync::mpsc::UnboundedSender<Value>,
) -> Value {
    let topics: Vec<&str> = p
        .get("topics")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if topics.contains(&"assistant") {
        // Every turn's events, for the Island and the Assistant view (A17.3, A17.12).
        crate::assistant::engine::subscribe(tx);
        if !topics.contains(&"meeting") {
            return proto::ok(id, json!({"subscribed": ["assistant"]}));
        }
    }
    if !topics.contains(&"meeting") {
        return proto::err(
            Some(id),
            Code::BadRequest,
            "topics: \"meeting\" and \"assistant\" are the topics there are",
        );
    }
    let (d, tx) = (d.clone(), tx.clone());
    tokio::spawn(async move {
        let mut last = Value::Null;
        let mut quiet = 0;
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(100));
        loop {
            tick.tick().await;
            let mut v = crate::detect::live(&d);
            v["event"] = json!("meeting");
            quiet += 1;
            if v != last || quiet >= 10 {
                if tx.send(v.clone()).is_err() {
                    return;
                }
                last = v;
                quiet = 0;
            } else if tx.is_closed() {
                return;
            }
        }
    });
    proto::ok(id, json!({"subscribed": ["meeting"]}))
}

/// The capability coverage test (PLAN A17.2, `docs/VOICE.md` V2): every op this dispatcher answers, and every action
/// of `meeting_do`, has an entry in `katniss_core::capabilities` or an `EXCLUDED` reason. The op names are read from
/// this file's own source, so a new match arm without that decision fails here.
#[cfg(test)]
mod capability_coverage {
    use katniss_core::capabilities::{self as caps, Status, Target};

    /// The quoted names on the arms of `match` at `marker`'s depth: `"a" | "b" =>` and `"c" =>`.
    fn arms(src: &str, marker: &str) -> Vec<String> {
        let start = src
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} not found"));
        let body = &src[start..];
        let mut out = Vec::new();
        let mut depth = 0i32;
        let mut arm_depth = None;
        for line in body.lines() {
            let t = line.trim();
            if arm_depth.is_none()
                && (t.starts_with("match ") || t.contains(" match "))
                && t.ends_with('{')
            {
                arm_depth = Some(depth + 1);
            }
            if Some(depth) == arm_depth && t.starts_with('"') {
                let head = t.split("=>").next().unwrap_or("");
                if t.contains("=>") {
                    for part in head.split('|') {
                        let p = part.trim();
                        if let Some(name) = p.strip_prefix('"').and_then(|p| p.split('"').next()) {
                            out.push(name.to_string());
                        }
                    }
                }
            }
            depth += t.matches('{').count() as i32 - t.matches('}').count() as i32;
            if arm_depth.is_some() && depth < arm_depth.unwrap_or(0) {
                break;
            }
        }
        out
    }

    fn dispatcher_ops() -> Vec<String> {
        let mut ops = arms(include_str!("server.rs"), "\npub(crate) fn handle(");
        ops.sort();
        ops.dedup();
        ops
    }

    #[test]
    fn every_daemon_op_has_an_entry_or_an_exclusion() {
        let ops = dispatcher_ops();
        assert!(
            ops.len() >= 77,
            "parsed {} ops from the dispatcher: {ops:?}",
            ops.len()
        );
        for known in [
            "hello",
            "todo_status",
            "meeting_do",
            "ask_cancel",
            "jira_move",
        ] {
            assert!(ops.iter().any(|o| o == known), "the parser missed {known}");
        }
        let missing: Vec<&String> = ops
            .iter()
            .filter(|op| !caps::is_decided(Target::Katniss, op, None))
            .collect();
        assert!(
            missing.is_empty(),
            "katnissd ops with neither a capability entry nor an EXCLUDED reason (docs/VOICE.md V2): {missing:?}"
        );
        let stale: Vec<String> = caps::CAPABILITIES
            .iter()
            .filter(|c| c.target == Target::Katniss && !ops.contains(&c.op.to_string()))
            .map(|c| c.label())
            .chain(
                caps::EXCLUDED
                    .iter()
                    .filter(|e| e.target == Target::Katniss && !ops.contains(&e.op.to_string()))
                    .map(|e| e.label()),
            )
            .collect();
        assert!(
            stale.is_empty(),
            "entries for ops the dispatcher doesn't have: {stale:?}"
        );
        let (ready, only, excluded) = caps::counts(Target::Katniss);
        println!(
            "katnissd: {} ops; registry: {ready} voice-ready, {only} op-only, {excluded} excluded (variants counted apart)",
            ops.len()
        );
    }

    #[test]
    fn every_meeting_action_has_an_entry() {
        let actions = arms(include_str!("ops.rs"), "pub fn meeting_do(");
        assert!(actions.len() >= 11, "{actions:?}");
        for a in &actions {
            assert!(
                caps::is_decided(Target::Katniss, "meeting_do", Some(a)),
                "meeting_do {{action: {a:?}}} has no capability entry"
            );
        }
        for c in caps::CAPABILITIES.iter().filter(|c| c.op == "meeting_do") {
            assert!(
                actions.iter().any(|a| Some(a.as_str()) == c.variant),
                "{} is not an action of meeting_do",
                c.label()
            );
        }
    }

    /// The registry agrees with the agent gate (`agent.rs`, D25): what an MCP tool calls is open to agents, and what
    /// is excluded as the person's is refused to them.
    #[test]
    fn the_registry_agrees_with_the_agent_gate() {
        for c in caps::CAPABILITIES
            .iter()
            .filter(|c| c.target == Target::Katniss)
        {
            if c.status() == Status::VoiceReady {
                assert!(
                    crate::agent::class_of(c.op).is_some(),
                    "{} has an MCP tool but agents may not call it",
                    c.label()
                );
            }
        }
        for e in caps::EXCLUDED
            .iter()
            .filter(|e| e.target == Target::Katniss && e.op != "hello")
        {
            assert!(
                crate::agent::class_of(e.op).is_none(),
                "{} is excluded but agents may call it",
                e.label()
            );
        }
    }
}
