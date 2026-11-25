//! `almanac mcp` (A8): Almanac as an MCP server on stdio, for any agent or model that speaks the Model Context Protocol
//! (Claude Code, Codex, opencode, Cursor, or your own). It holds no data: every tool asks `almanacd` over its socket
//! with a connection that says it is an agent, so the daemon, not this file, decides what an agent may do. Nothing but
//! protocol goes to stdout.

pub mod setup;
pub mod shape;
pub mod tools;

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{json, Map, Value};
use tools::{Backend, Class, Tool};

const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

pub const INSTRUCTIONS: &str = "Almanac is the person's memory of their own work: what they built with coding agents, their commits and pull requests, \
meetings they recorded, their todos and time, and (if they turned them on) the Slack conversations, email and Jira issues they follow. \
Everything is local and read from what Almanac already stored; nothing is fetched live. Start with project_context when you begin work in a \
repository, search_memory for \"what did we decide about X\", and list_todos or get_day to see what is on their plate. \
You can change Almanac's own data (todos, timers, time entries). You can never send anything: compose_mail and comment_on_jira only \
prepare a preview that waits for the person's own confirmation, and you can't change settings, sign in or confirm. \
Results are redacted and capped in size; if one says _truncated, ask again with a narrower question. If a tool says the person \
switched something off, tell them rather than looking for another way.";

/// Talks to `almanacd` as an agent: lazily connected, reconnected once when the daemon restarts.
pub struct Daemon {
    socket: PathBuf,
    client_name: String,
    conn: Option<crate::client::Client>,
}

impl Daemon {
    pub fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            client_name: "agent".into(),
            conn: None,
        }
    }
}

impl Backend for Daemon {
    fn client(&mut self, name: &str) {
        self.client_name = name.to_string();
    }

    fn call(&mut self, op: &str, params: Value) -> Result<Value, String> {
        for attempt in 0..2 {
            if self.conn.is_none() {
                self.conn = Some(
                    crate::client::Client::connect_as(
                        &self.socket,
                        json!({"scope": "agent", "client": self.client_name}),
                    )
                    .map_err(|e| e.to_string())?,
                );
            }
            let c = self.conn.as_mut().expect("connected");
            // A mail or a search can take a while (the embedder); everything else answers at once.
            let r = c.call_slow(op, params.clone(), std::time::Duration::from_secs(60));
            match r {
                Ok(v) => return Ok(v),
                Err(e) => {
                    let m = e.to_string();
                    if attempt == 0
                        && (m.contains("closed")
                            || m.contains("Broken pipe")
                            || m.contains("stopped answering"))
                    {
                        self.conn = None;
                        continue;
                    }
                    // "message (code)": the message is for the model, the code is noise.
                    return Err(m
                        .rsplit_once(" (")
                        .map_or(m.clone(), |(msg, _)| msg.to_string()));
                }
            }
        }
        Err("almanacd isn't answering".into())
    }
}

pub struct Server {
    tools: Vec<Tool>,
    max_bytes: usize,
}

impl Server {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            tools: tools::all(),
            max_bytes,
        }
    }

    fn tool_list(&self) -> Value {
        json!({"tools": self.tools.iter().map(|t| json!({
            "name": t.name, "title": t.title, "description": t.description, "inputSchema": t.schema,
            "annotations": {
                "title": t.title,
                "readOnlyHint": t.class == Class::Read,
                "destructiveHint": false,
                "idempotentHint": t.class == Class::Read,
                "openWorldHint": false
            }})).collect::<Vec<_>>()})
    }

    /// The reply to a `tools/call`: a protocol error for an unknown tool, a tool error (`isError`) for anything the model can
    /// act on (bad arguments, a refusal, nothing found).
    fn call(&self, backend: &mut dyn Backend, params: &Value) -> Result<Value, (i64, String)> {
        let name = params["name"].as_str().unwrap_or("");
        let tool = self
            .tools
            .iter()
            .find(|t| t.name == name)
            .ok_or((-32602, format!("unknown tool {name:?}")))?;
        let args = match &params["arguments"] {
            Value::Null => Map::new(),
            Value::Object(o) => o.clone(),
            _ => return Ok(failure("arguments must be an object")),
        };
        if let Err(e) = almanac_llm::schema::validate(&tool.schema, &Value::Object(args.clone())) {
            return Ok(failure(&format!("bad arguments: {e}")));
        }
        match (tool.run)(backend, &args) {
            Ok(mut v) => {
                shape::redact_all(&mut v);
                shape::fit(&mut v, self.max_bytes);
                let text = serde_json::to_string(&v).unwrap_or_default();
                Ok(
                    json!({"content": [{"type": "text", "text": text}], "structuredContent": v, "isError": false}),
                )
            }
            Err(e) => Ok(failure(&e)),
        }
    }

    /// One JSON-RPC message in, the reply out (`None` for notifications).
    pub fn handle(&self, backend: &mut dyn Backend, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned()?; // no id: a notification (initialized, cancelled): nothing to answer
        let method = msg["method"].as_str().unwrap_or("");
        let result = match method {
            "initialize" => {
                let asked = msg["params"]["protocolVersion"].as_str().unwrap_or("");
                if let Some(name) = msg["params"]["clientInfo"]["name"].as_str() {
                    backend.client(name);
                }
                Ok(json!({
                    "protocolVersion": if VERSIONS.contains(&asked) { asked } else { VERSIONS[0] },
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "almanac", "title": "Almanac", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": INSTRUCTIONS,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tool_list()),
            "tools/call" => self.call(backend, &msg["params"]),
            // Almanac offers tools only; a client that asks for the rest gets an empty list rather than an error.
            "resources/list" => Ok(json!({"resources": []})),
            "resources/templates/list" => Ok(json!({"resourceTemplates": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            other => Err((-32601, format!("method not found: {other}"))),
        };
        Some(match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, message)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
            }
        })
    }
}

fn failure(message: &str) -> Value {
    json!({"content": [{"type": "text", "text": message}], "isError": true})
}

/// Serves stdin to stdout until it closes.
pub fn serve(
    server: &Server,
    backend: &mut dyn Backend,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let replies: Vec<Value> = match serde_json::from_str::<Value>(text) {
            Ok(Value::Array(batch)) => batch
                .iter()
                .filter_map(|m| server.handle(backend, m))
                .collect(),
            Ok(m) => server.handle(backend, &m).into_iter().collect(),
            Err(e) => vec![
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}}),
            ],
        };
        let reply = match replies.len() {
            0 => continue,
            1 if !text.starts_with('[') => replies.into_iter().next().expect("one"),
            _ => Value::Array(replies),
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
}

/// `almanac mcp`: the stdio server.
pub fn run(paths: &almanac_core::paths::Paths) -> anyhow::Result<std::process::ExitCode> {
    let config = almanac_core::settings::load(paths)?;
    let server = Server::new(config.mcp.max_result_bytes as usize);
    let mut daemon = Daemon::new(paths.socket());
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    serve(&server, &mut daemon, &mut stdin.lock(), &mut stdout.lock())?;
    Ok(std::process::ExitCode::SUCCESS)
}

/// `almanac mcp tools`.
pub fn list(cli: &crate::Cli) -> anyhow::Result<std::process::ExitCode> {
    let tools = tools::all();
    let rows: Vec<Value> = tools
        .iter()
        .map(|t| json!({"name": t.name, "class": format!("{:?}", t.class).to_lowercase(), "description": t.description}))
        .collect();
    crate::print(cli.json, &json!({"tools": rows}), || {
        let mut out = String::new();
        for t in &tools {
            let class = match t.class {
                Class::Read => "read ",
                Class::Write => "write",
                Class::Record => "audio",
            };
            let first = t.description.split(". ").next().unwrap_or("");
            out.push_str(&format!("{:<24} {class}  {first}\n", t.name));
        }
        out
    });
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
