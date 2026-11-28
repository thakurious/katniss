//! A small MCP client over stdio (initialize, tools/call). Katniss runs the human's own `slack-mcp` through it, and
//! A8 reuses it. A client is created with the list of tools it may call: anything else is refused here, before a
//! byte is sent, so a bug elsewhere cannot make Katniss post to Slack.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::http::Error;

pub struct McpClient {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    next: i64,
    allowed: HashSet<String>,
    timeout: Duration,
    who: &'static str,
}

fn err(who: &'static str, e: impl std::fmt::Display) -> Error {
    Error::Network(who, e.to_string())
}

impl McpClient {
    /// Starts `program args` with `env` added and shakes hands. `allowed` are the only tools [`call`](Self::call) sends.
    pub fn spawn(
        who: &'static str,
        program: &str,
        args: &[String],
        env: &[(&str, &str)],
        allowed: &[&str],
        timeout: Duration,
    ) -> Result<Self, Error> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| Error::Setup(format!("can't start {program}: {e}")))?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    if tx.send(v).is_err() {
                        break;
                    }
                }
            }
        });
        let mut c = Self {
            child,
            stdin,
            rx,
            next: 1,
            allowed: allowed.iter().map(|s| s.to_string()).collect(),
            timeout,
            who,
        };
        c.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "katniss", "version": env!("CARGO_PKG_VERSION")}}),
        )?;
        c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        Ok(c)
    }

    fn send(&mut self, v: &Value) -> Result<(), Error> {
        writeln!(self.stdin, "{v}")
            .and_then(|()| self.stdin.flush())
            .map_err(|e| err(self.who, e))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, Error> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let deadline = Instant::now() + self.timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(v) if v["id"] == json!(id) && v.get("method").is_none() => {
                    if let Some(e) = v.get("error") {
                        return Err(Error::Other(format!(
                            "{}: {}",
                            self.who,
                            e["message"].as_str().unwrap_or("error")
                        )));
                    }
                    return Ok(v["result"].clone());
                }
                Ok(_) => {} // a notification or a request of the server's: nothing to answer
                Err(RecvTimeoutError::Timeout) => {
                    return Err(Error::Network(
                        self.who,
                        format!("no answer to {method} in {:?}", self.timeout),
                    ))
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Error::Network(self.who, "the server stopped".into()))
                }
            }
        }
    }

    /// The tool names the server offers (to show, never to widen what may be called).
    pub fn tools(&mut self) -> Result<Vec<String>, Error> {
        let r = self.request("tools/list", json!({}))?;
        Ok(r["tools"]
            .as_array()
            .map(|t| {
                t.iter()
                    .filter_map(|t| t["name"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The tools the server offers, as it describes them (name, description, input schema).
    pub fn tool_defs(&mut self) -> Result<Vec<Value>, Error> {
        let r = self.request("tools/list", json!({}))?;
        Ok(r["tools"].as_array().cloned().unwrap_or_default())
    }

    /// Calls one allowed tool and returns its JSON answer (tools here answer a JSON document as text).
    pub fn call(&mut self, tool: &str, args: Value) -> Result<Value, Error> {
        if !self.allowed.contains(tool) {
            return Err(Error::Other(format!(
                "Katniss won't call {tool}: this connection may only use {}",
                {
                    let mut a: Vec<_> = self.allowed.iter().cloned().collect();
                    a.sort();
                    a.join(", ")
                }
            )));
        }
        let r = self.request("tools/call", json!({"name": tool, "arguments": args}))?;
        let text: String = r["content"]
            .as_array()
            .map(|c| {
                c.iter()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("")
            })
            .unwrap_or_default();
        if r["isError"].as_bool() == Some(true) {
            return Err(Error::Other(format!(
                "{}: {}",
                self.who,
                text.chars().take(300).collect::<String>()
            )));
        }
        let v: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Other(format!("{}: {tool} didn't answer JSON", self.who)))?;
        if v["ok"].as_bool() == Some(false) {
            return Err(Error::Other(format!(
                "{}: {}",
                self.who,
                v["error"].as_str().unwrap_or("failed")
            )));
        }
        Ok(v)
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
