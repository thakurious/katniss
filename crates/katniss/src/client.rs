//! A blocking client for `katnissd.sock`: connect, `hello`, then one call at a time.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use serde_json::{json, Value};

pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next_id: u64,
    pub daemon: String,
}

impl Client {
    pub fn connect(socket: &Path) -> anyhow::Result<Self> {
        Self::connect_as(socket, json!({"client": "katniss-cli"}))
    }

    /// `connect` with these fields in the hello: `scope: "agent"` limits the connection to what an agent may do.
    pub fn connect_as(socket: &Path, who: Value) -> anyhow::Result<Self> {
        let stream = UnixStream::connect(socket).with_context(|| {
            format!(
                "katnissd isn't running ({}); start it with `systemctl --user start katnissd`",
                socket.display()
            )
        })?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut c = Self {
            reader: BufReader::new(stream.try_clone()?),
            writer: stream,
            next_id: 1,
            daemon: String::new(),
        };
        let mut params = who;
        params["protocol"] = json!(katniss_core::proto::PROTOCOL);
        params["pid"] = json!(std::process::id());
        let hello = c.call("hello", params)?;
        c.daemon = hello["daemon"].as_str().unwrap_or("?").to_string();
        Ok(c)
    }

    /// Sends `op` and returns its reply, then passes every event that follows to `on_event` until it
    /// returns `false` (an Ask streams `ask_*` events after its reply). `wait` bounds each read.
    pub fn call_events(
        &mut self,
        op: &str,
        params: Value,
        wait: Duration,
        on_event: &mut dyn FnMut(&Value) -> bool,
    ) -> anyhow::Result<Value> {
        let reply = self.call(op, params)?;
        self.writer.set_read_timeout(Some(wait))?;
        let mut buf = String::new();
        let result = loop {
            buf.clear();
            match self.reader.read_line(&mut buf) {
                Ok(0) => break Err(anyhow!("katnissd closed the connection")),
                Ok(_) => {}
                Err(e) => break Err(anyhow!("katnissd stopped answering: {e}")),
            }
            let Ok(v) = serde_json::from_str::<Value>(&buf) else {
                continue;
            };
            if v.get("event").is_some() && !on_event(&v) {
                break Ok(());
            }
        };
        self.writer
            .set_read_timeout(Some(Duration::from_secs(10)))?;
        result.map(|()| reply)
    }

    /// Sends `op`, then hands every line that follows to `on_event` (events that come before the reply included)
    /// until it returns `false`; returns the reply. The voice assistant's turns stream like this (A17.3).
    pub fn stream(
        &mut self,
        op: &str,
        params: Value,
        wait: Duration,
        on_event: &mut dyn FnMut(&Value) -> bool,
    ) -> anyhow::Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut req = params;
        req["id"] = json!(id);
        req["op"] = json!(op);
        let mut line = serde_json::to_vec(&req)?;
        line.push(b'\n');
        self.writer.write_all(&line)?;
        self.writer.set_read_timeout(Some(wait))?;
        let mut reply: Option<Value> = None;
        let mut buf = String::new();
        let out = loop {
            buf.clear();
            match self.reader.read_line(&mut buf) {
                Ok(0) => break Err(anyhow!("katnissd closed the connection")),
                Ok(_) => {}
                Err(e) => break Err(anyhow!("katnissd stopped answering: {e}")),
            }
            let Ok(v) = serde_json::from_str::<Value>(&buf) else {
                continue;
            };
            if v.get("event").is_some() {
                if !on_event(&v) {
                    break Ok(());
                }
                continue;
            }
            if v["id"] == json!(id) {
                if v["ok"] != json!(true) {
                    let e = &v["error"];
                    break Err(anyhow!(
                        "{} ({})",
                        e["message"].as_str().unwrap_or("request failed"),
                        e["code"].as_str().unwrap_or("?")
                    ));
                }
                reply = Some(v);
            }
        };
        self.writer
            .set_read_timeout(Some(Duration::from_secs(10)))?;
        out?;
        reply.ok_or_else(|| anyhow!("katnissd sent no reply"))
    }

    /// `call` with a longer wait for the answer (a model call made on the person's behalf takes seconds).
    pub fn call_slow(&mut self, op: &str, params: Value, wait: Duration) -> anyhow::Result<Value> {
        self.writer.set_read_timeout(Some(wait))?;
        let r = self.call(op, params);
        self.writer
            .set_read_timeout(Some(Duration::from_secs(10)))?;
        r
    }

    /// Sends `op` with `params` (an object) and returns the result fields of an `ok` response.
    pub fn call(&mut self, op: &str, params: Value) -> anyhow::Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut req = params;
        req["id"] = json!(id);
        req["op"] = json!(op);
        let mut line = serde_json::to_vec(&req)?;
        line.push(b'\n');
        self.writer.write_all(&line)?;
        let mut buf = String::new();
        if self.reader.read_line(&mut buf)? == 0 {
            bail!("katnissd closed the connection");
        }
        let mut v: Value = serde_json::from_str(&buf).context("katnissd sent a malformed reply")?;
        if v["ok"] != json!(true) {
            let e = &v["error"];
            return Err(anyhow!(
                "{} ({})",
                e["message"].as_str().unwrap_or("request failed"),
                e["code"].as_str().unwrap_or("?")
            ));
        }
        if let Some(m) = v.as_object_mut() {
            m.remove("id");
            m.remove("ok");
        }
        Ok(v)
    }
}
