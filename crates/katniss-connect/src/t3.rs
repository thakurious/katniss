//! T3 Code through its outside-agents MCP endpoint (PLAN A19.1, D50): the part A18 needs. JSON-RPC over HTTP with
//! `reqwest` (no new dependency): `initialize` once (the `Mcp-Session-Id` header it returns goes on every later
//! request), `tools/call`, and T3's live event stream for the milestones a watch follows (`thread.run_settled`,
//! `thread.needs_input`, `pr.watch_wake`; `events/stream` on the stateless 2026-07-28 protocol, the only one T3 serves
//! events on). A response may be plain JSON or an SSE stream of `data:` lines; both are read.
//!
//! Not built here (A19): the OAuth sign-in (the token is read from the secret store, `t3-token`), `tools/list`
//! coverage, reconnect backoff beyond the daemon's own retry.

use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

/// The secret store's key for T3's access token (A19.1: never in the config or a log).
pub const TOKEN: &str = "t3-token";

pub struct T3 {
    url: String,
    token: String,
    session: Mutex<Option<String>>,
    next: Mutex<u64>,
    http: reqwest::blocking::Client,
}

/// The endpoint: `t3.url` when set, else the `origin` T3 writes to `~/.t3/userdata/server-runtime.json`, plus `/mcp`.
pub fn endpoint(configured: &str, home: &std::path::Path) -> Option<String> {
    let base = if configured.trim().is_empty() {
        let text = std::fs::read_to_string(home.join(".t3/userdata/server-runtime.json")).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        v["origin"].as_str()?.to_string()
    } else {
        configured.trim().to_string()
    };
    let base = base.trim_end_matches('/');
    Some(if base.ends_with("/mcp") {
        base.to_string()
    } else {
        format!("{base}/mcp")
    })
}

/// The JSON of a response body: plain JSON, or the last `data:` message of an SSE stream that answers `id`.
fn body_json(text: &str, id: u64) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(text.trim()) {
        return Some(v);
    }
    let mut found = None;
    for line in text.lines() {
        if let Some(d) = line.strip_prefix("data:") {
            if let Ok(v) = serde_json::from_str::<Value>(d.trim()) {
                if v["id"] == json!(id) || found.is_none() {
                    found = Some(v);
                }
            }
        }
    }
    found
}

impl T3 {
    pub fn new(url: &str, token: &str) -> Self {
        Self {
            url: url.to_string(),
            token: token.to_string(),
            session: Mutex::new(None),
            next: Mutex::new(0),
            http: reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(30))
                .user_agent("katniss")
                .build()
                .expect("a plain HTTP client always builds"),
        }
    }

    fn id(&self) -> u64 {
        let mut n = self.next.lock().unwrap_or_else(|e| e.into_inner());
        *n += 1;
        *n
    }

    fn post(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.id();
        let mut req = self
            .http
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        if let Some(s) = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            req = req.header("Mcp-Session-Id", s);
        }
        let resp = req
            .send()
            .map_err(|e| format!("T3 isn't answering ({e})"))?;
        let status = resp.status().as_u16();
        if let Some(s) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            *self.session.lock().unwrap_or_else(|e| e.into_inner()) = Some(s.to_string());
        }
        if status == 401 || status == 403 {
            return Err("T3 refused the sign-in: sign in to T3 again".into());
        }
        let text = resp.text().map_err(|e| e.to_string())?;
        if status >= 400 {
            return Err(format!("T3 answered {status}"));
        }
        let v = body_json(&text, id).ok_or("T3 answered something I can't read")?;
        if let Some(e) = v.get("error") {
            return Err(format!(
                "T3: {}",
                e["message"].as_str().unwrap_or("it failed")
            ));
        }
        Ok(v["result"].clone())
    }

    fn ready(&self) -> Result<(), String> {
        if self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
        {
            return Ok(());
        }
        self.post(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "katniss", "version": env!("CARGO_PKG_VERSION")}}),
        )?;
        Ok(())
    }

    /// One tool: its structured result, or the JSON in its text; an `isError` result is the error's text.
    pub fn call(&self, tool: &str, args: Value) -> Result<Value, String> {
        self.ready()?;
        let r = self.post("tools/call", json!({"name": tool, "arguments": args}))?;
        let text: String = r["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["text"].as_str())
            .collect();
        if r["isError"] == json!(true) {
            return Err(if text.is_empty() {
                "T3 refused it".into()
            } else {
                text
            });
        }
        Ok(match r.get("structuredContent") {
            Some(v) if !v.is_null() => v.clone(),
            _ => serde_json::from_str(&text).unwrap_or(json!({"text": text})),
        })
    }

    /// The tools T3 offers this client (`tools/list`, every page), for the coverage review (A19.1).
    pub fn list_tools(&self) -> Result<Value, String> {
        self.ready()?;
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..20 {
            let p = cursor
                .as_ref()
                .map_or_else(|| json!({}), |c| json!({"cursor": c}));
            let r = self.post("tools/list", p)?;
            tools.extend(r["tools"].as_array().cloned().unwrap_or_default());
            match r["nextCursor"].as_str() {
                Some(c) if !c.is_empty() => cursor = Some(c.to_string()),
                _ => break,
            }
        }
        Ok(json!({"tools": tools}))
    }

    /// Follows one milestone (`thread.run_settled`, …) on T3's live event stream (`events/stream`, MCP events SEP-3415)
    /// for at most `max`, calling `on` with each notice as it comes: `("active", …)` once the stream is open, then
    /// `("event", params)` for each event (`{eventId, name, timestamp, data, cursor}`) as it happens. T3 serves events only on its stateless protocol ([`EVENTS_PROTOCOL`]: each request carries `_meta`), never
    /// to a 2025-06-18 session (there `events/*` is "Method not found"; API-NOTES §7). `cursor` reads on from an earlier
    /// stream (`None`: from now). Returns the cursor to go on from when the stream ends (its time is up, or T3 closed it).
    pub fn stream_events(
        &self,
        name: &str,
        cursor: Option<&str>,
        max: Duration,
        on: &mut dyn FnMut(&str, &Value),
    ) -> Result<Option<String>, String> {
        use std::io::BufRead;
        let http = reqwest::blocking::Client::builder()
            .timeout(max)
            .user_agent("katniss")
            .build()
            .map_err(|e| e.to_string())?;
        let params = json!({"name": name, "cursor": cursor, "heartbeatMs": HEARTBEAT_MS, "_meta": {
            "io.modelcontextprotocol/protocolVersion": EVENTS_PROTOCOL,
            "io.modelcontextprotocol/clientCapabilities": {"extensions": {"io.modelcontextprotocol/events": {}}},
            "io.modelcontextprotocol/clientInfo": {"name": "katniss", "version": env!("CARGO_PKG_VERSION")}}});
        let resp = http
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", EVENTS_PROTOCOL)
            .header("Mcp-Method", "events/stream")
            .header("Mcp-Name", name)
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "events/stream", "params": params}))
            .send()
            .map_err(|e| format!("T3 isn't answering ({e})"))?;
        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err("T3 refused the sign-in: sign in to T3 again".into());
        }
        let sse = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.contains("text/event-stream"));
        if !sse {
            let text = resp.text().unwrap_or_default();
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let msg = v["error"]["message"].as_str().unwrap_or(text.trim());
            return Err(format!(
                "T3 has no event stream: {}",
                msg.chars().take(200).collect::<String>()
            ));
        }
        let mut last = cursor.map(str::to_string);
        for line in std::io::BufReader::new(resp).lines() {
            // A read that fails is the stream's time running out (or T3 going away): read on from `last`.
            let Ok(line) = line else { break };
            let Some(d) = line.strip_prefix("data:") else {
                continue;
            };
            let Ok(m) = serde_json::from_str::<Value>(d.trim()) else {
                continue;
            };
            if let Some(c) = m["params"]["cursor"].as_str() {
                last = Some(c.to_string());
            }
            match m["method"].as_str().unwrap_or("") {
                "notifications/events/event" => on("event", &m["params"]),
                "notifications/events/active" => on("active", &m["params"]),
                "notifications/events/terminated" => {
                    return Err(format!(
                        "T3 ended the event stream: {}",
                        m["params"]["error"]["message"]
                            .as_str()
                            .unwrap_or("no reason given")
                    ))
                }
                // The request's own answer: the stream is over (or was refused).
                "" if m.get("error").is_some() => {
                    return Err(format!(
                        "T3 has no event stream: {}",
                        m["error"]["message"].as_str().unwrap_or("refused")
                    ))
                }
                "" if m.get("result").is_some() => break,
                _ => {}
            }
        }
        Ok(last)
    }
}

/// The protocol version T3 serves its events on (stateless; checked live 2026-11-30, API-NOTES §7).
pub const EVENTS_PROTOCOL: &str = "2026-07-28";

/// The milestones Katniss follows, one stream each.
pub const EVENTS: [&str; 4] = [
    "thread.run_settled",
    "thread.needs_input",
    "thread.input_resolved",
    "pr.watch_wake",
];

/// How often T3 says an idle stream is still there.
const HEARTBEAT_MS: u64 = 15_000;

/// The schema T3's `outputSchema` asks a run to end with (A19.5): its own spoken summary, so watching costs no call.
pub fn output_schema() -> Value {
    json!({"type": "object", "properties": {
        "said": {"type": "string", "maxLength": 160,
                 "description": "One sentence to be spoken to the person about what was done: no ids, URLs or code."},
        "needs_you": {"type": "boolean"},
        "next": {"type": "string", "description": "The obvious next step, if any (\"open a PR\")."}},
        "required": ["said", "needs_you"], "additionalProperties": false})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_response_is_json_or_an_event_stream() {
        assert_eq!(
            body_json(r#"{"id":1,"result":{"ok":true}}"#, 1).unwrap()["result"]["ok"],
            true
        );
        let sse =
            "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"events\":[]}}\n\n";
        assert!(body_json(sse, 3).unwrap()["result"]["events"].is_array());
    }

    #[test]
    fn the_endpoint_comes_from_the_config_or_the_runtime_file() {
        let home = std::env::temp_dir().join(format!("t3-ep-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".t3/userdata")).unwrap();
        assert_eq!(
            endpoint("http://127.0.0.1:9/", &home).as_deref(),
            Some("http://127.0.0.1:9/mcp")
        );
        assert!(endpoint("", &home).is_none());
        std::fs::write(
            home.join(".t3/userdata/server-runtime.json"),
            r#"{"origin":"http://127.0.0.1:3773"}"#,
        )
        .unwrap();
        assert_eq!(
            endpoint("", &home).as_deref(),
            Some("http://127.0.0.1:3773/mcp")
        );
        let _ = std::fs::remove_dir_all(home);
    }
}
