//! `almanacd.sock`: newline-delimited JSON, one task per connection, same-uid peers only (PLAN A1.4,
//! Trowel PROTOCOL §1–3).

use std::os::unix::fs::MetadataExt;
use std::sync::Arc;

use almanac_core::jobs;
use almanac_core::proto::{self, Code, Request};
use almanac_core::store;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

use crate::state::{now, Daemon};

pub async fn serve(d: Arc<Daemon>, listener: UnixListener) {
    let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    loop {
        let stream = match listener.accept().await {
            Ok((s, _)) => s,
            Err(e) => {
                eprintln!("almanacd: accept failed: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                continue;
            }
        };
        let peer = stream.peer_cred().ok().map(|c| c.uid());
        if uid.is_none() || peer != uid {
            eprintln!("almanacd: refused a connection from uid {peer:?}");
            continue;
        }
        tokio::spawn(connection(d.clone(), stream));
    }
}

async fn connection(d: Arc<Daemon>, stream: UnixStream) {
    let (rd, mut wr) = stream.into_split();
    let mut rd = BufReader::new(rd);
    let mut greeted = false;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let limit = proto::MAX_LINE as u64 + 1;
        match (&mut rd).take(limit).read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if buf.len() > proto::MAX_LINE {
            let _ = write(&mut wr, &json!({"error": "too_large"})).await;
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
            Ok(req) => {
                let reply = handle(&d, &req);
                greeted |= req.op == "hello" && reply["ok"] == json!(true);
                reply
            }
        };
        if write(&mut wr, &reply).await.is_err() {
            return;
        }
    }
}

async fn write(wr: &mut tokio::net::unix::OwnedWriteHalf, v: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(v).expect("serialize");
    line.push(b'\n');
    wr.write_all(&line).await
}

fn handle(d: &Daemon, req: &Request) -> Value {
    let id = req.id;
    let p = &req.params;
    match req.op.as_str() {
        "hello" => match p.get("protocol").and_then(Value::as_u64) {
            Some(v) if v == u64::from(proto::PROTOCOL) => proto::ok(
                id,
                json!({
                    "protocol": proto::PROTOCOL,
                    "daemon": almanac_core::VERSION,
                    "capabilities": ["status", "jobs", "projects", "backfill"],
                }),
            ),
            other => proto::err(
                Some(id),
                Code::BadRequest,
                format!(
                    "protocol {other:?} not spoken (daemon speaks {}); Almanac was updated, restart the client",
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
            match almanac_collect::backfill::start(&db, &d.config, days as u32) {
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
        "backfill_status" => match almanac_collect::backfill::pending(&d.db()) {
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
            if !d.config.llm.enabled || !d.config.vault.enabled {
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
                    return proto::err(Some(id), Code::NotFound, format!("no project {sel:?}; see `almanac projects list`"))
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
        other => proto::err(Some(id), Code::UnknownOp, format!("unknown op {other:?}")),
    }
}
