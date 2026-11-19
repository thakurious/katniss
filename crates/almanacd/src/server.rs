//! `almanacd.sock`: newline-delimited JSON, one task per connection, same-uid peers only (PLAN A1.4,
//! Trowel PROTOCOL §1–3).

use std::os::unix::fs::MetadataExt;
use std::sync::Arc;

use almanac_core::jobs;
use almanac_core::proto::{self, Code, Request};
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
                    "capabilities": ["status", "jobs"],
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
        other => proto::err(Some(id), Code::UnknownOp, format!("unknown op {other:?}")),
    }
}
