//! `katniss mcp` (A8): Katniss as an MCP server on stdio, for any agent or model that speaks the Model Context Protocol
//! (Claude Code, Codex, opencode, Cursor, or your own). It holds no data: every tool asks `katnissd` over its socket
//! with a connection that says it is an agent, so the daemon, not this file, decides what an agent may do. Nothing but
//! protocol goes to stdout.

pub mod assistant;
pub mod setup;
pub mod shape;
pub mod tools;

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{json, Map, Value};
use tools::{Backend, Class, Tool};

const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

pub const INSTRUCTIONS: &str = "These tools are the person's own memory of their work, kept on this laptop: what they built with coding agents, their commits and pull requests, \
meetings they recorded, their todos and time, and (if they turned them on) the Slack conversations, email and Jira issues they follow. \
The memory tools read what is already stored here. The slack_* and jira_* tools (when Slack or Jira is on) are the person's whole \
Slack and Jira, live: read anything, and ask for any change (post, DM, upload; create, edit, move, assign, sprint, comment, log, \
link, version, delete), which becomes a preview the person confirms. Start with project_context when you begin work in a \
repository, search_memory for \"what did we decide about X\", and list_todos or get_day to see what is on their plate. \
You can change the person's own todos, timers and time entries. You can never send anything: compose_mail, comment_on_jira and every slack_*/jira_* change only \
prepare a preview that waits for the person's own confirmation, and you can't change settings, sign in or confirm. \
Results are redacted and capped in size; if one says _truncated, ask again with a narrower question. If a tool says the person \
switched something off, tell them rather than looking for another way.";

/// Talks to `katnissd` as an agent: lazily connected, reconnected once when the daemon restarts.
pub struct Daemon {
    socket: PathBuf,
    client_name: String,
    conn: Option<crate::client::Client>,
    /// `Some(conversation)`: the voice assistant's connection (A17.3), tagged with its conversation.
    assistant: Option<i64>,
    /// `Some((routine, run))`: a routine's run (A26.5): what it may change is its card's.
    routine: Option<(i64, i64)>,
}

impl Daemon {
    pub fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            client_name: "agent".into(),
            conn: None,
            assistant: None,
            routine: None,
        }
    }

    /// A routine's run (A26.5).
    pub fn routine(socket: PathBuf, routine: i64, run: i64) -> Self {
        Self {
            routine: Some((routine, run)),
            ..Self::new(socket)
        }
    }

    /// The voice assistant's connection for `conversation`: every capability, gated by the daemon (A17.2, D41).
    pub fn assistant(socket: PathBuf, conversation: i64) -> Self {
        Self {
            assistant: Some(conversation),
            ..Self::new(socket)
        }
    }

    /// The same identity on a connection of its own (made on the first call).
    fn duplicate(&self) -> Self {
        Self {
            socket: self.socket.clone(),
            client_name: self.client_name.clone(),
            conn: None,
            assistant: self.assistant,
            routine: self.routine,
        }
    }

    fn hello(&self) -> Value {
        if let Some((routine, run)) = self.routine {
            return json!({"scope": "routine", "client": "routine", "routine": routine, "run": run});
        }
        match self.assistant {
            Some(n) => json!({"scope": "assistant", "client": "assistant", "conversation": n}),
            None => json!({"scope": "agent", "client": self.client_name}),
        }
    }
}

impl Backend for Daemon {
    fn client(&mut self, name: &str) {
        if self.client_name != name {
            // The tool list was read before the handshake named the agent: the next call reconnects as it, so its
            // previews carry its name.
            self.conn = None;
        }
        self.client_name = name.to_string();
    }

    fn fork(&self) -> Option<Box<dyn Backend + Send>> {
        Some(Box::new(self.duplicate()))
    }

    fn call(&mut self, op: &str, params: Value) -> Result<Value, String> {
        for attempt in 0..2 {
            if self.conn.is_none() {
                self.conn = Some(
                    crate::client::Client::connect_as(&self.socket, self.hello())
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
        Err("katnissd isn't answering".into())
    }
}

/// `katniss mcp --dry-run`: the live daemon answers every read; Slack and Jira are driven in this process (so it works
/// before a daemon with D42 is installed), and nothing is changed anywhere: a write returns what it would do.
pub struct DryRun {
    inner: Daemon,
    paths: katniss_core::paths::Paths,
}

impl DryRun {
    pub fn over(inner: Daemon, paths: &katniss_core::paths::Paths) -> Self {
        Self {
            inner,
            paths: paths.clone(),
        }
    }
}

impl Backend for DryRun {
    fn client(&mut self, name: &str) {
        self.inner.client(name);
    }

    fn fork(&self) -> Option<Box<dyn Backend + Send>> {
        Some(Box::new(DryRun {
            inner: self.inner.duplicate(),
            paths: self.paths.clone(),
        }))
    }

    fn call(&mut self, op: &str, params: Value) -> Result<Value, String> {
        use katniss_connect::remote;
        let p = match &params {
            Value::Object(o) => o.clone(),
            _ => Map::new(),
        };
        let cfg = katniss_core::settings::load(&self.paths).map_err(|e| e.to_string())?;
        match op {
            "remote_tools" => remote::op_tools(&cfg, &self.paths, &p),
            "remote_read" => remote::op_read(&cfg, &self.paths, &p),
            "remote_propose" => remote::op_propose(&cfg, None, &p, "", 0),
            _ => self.inner.call(op, params),
        }
    }
}

pub struct Server {
    tools: Vec<Tool>,
    instructions: &'static str,
    max_bytes: usize,
    dry_run: bool,
    /// Her list (the assistant scope) publishes compact schemas (`published`); the agents' list stays as it is.
    compact: bool,
    /// The tools always sent with a request (D68): the rest of the list is deferred behind Claude Code's tool search and
    /// found by what they do. `None`: the agents' list and routines', which are sent whole.
    core: Option<&'static [&'static str]>,
    /// Stand-in ids a dry run hands out (-1, -2, …), so a chain (add a todo, then time it) can still be walked through.
    dry_ids: std::sync::atomic::AtomicI64,
}

impl Server {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            tools: tools::all(),
            instructions: INSTRUCTIONS,
            max_bytes,
            dry_run: false,
            compact: false,
            core: None,
            dry_ids: std::sync::atomic::AtomicI64::new(0),
        }
    }

    /// The voice assistant's tools (`assistant.rs`) instead of the agents'.
    pub fn assistant(mut self) -> Self {
        self.tools = assistant::all();
        self.instructions = assistant::INSTRUCTIONS;
        self.compact = true;
        self.core = Some(assistant::CORE);
        self
    }

    /// The director's tools (A22.5): hers, with her topics and `say`, without the streams' tools.
    /// Adds the tool for her hands (`assistant.system_control`, D66).
    pub fn with_system_control(mut self) -> Self {
        self.tools.extend(assistant::system_control());
        self
    }

    /// Adds the tool for her own care (`assistant.self_care`, D65).
    pub fn with_self_care(mut self) -> Self {
        self.tools.extend(assistant::self_care());
        self
    }

    /// Adds the tool for the person's phone (`phone.enabled`, A33.6).
    pub fn with_phone(mut self) -> Self {
        self.tools.extend(assistant::phone());
        self
    }

    pub fn director(mut self) -> Self {
        self.tools = assistant::director();
        self.instructions = assistant::INSTRUCTIONS;
        self.compact = true;
        self.core = Some(assistant::CORE);
        self
    }

    /// A routine's tools (A26.5).
    pub fn routine(mut self) -> Self {
        self.tools = assistant::routine();
        self.instructions = assistant::ROUTINE_INSTRUCTIONS;
        self.compact = true;
        self
    }

    /// In a routine's run, a Slack or Jira write runs by the card, not as a preview the person confirms: its words say
    /// so instead of "nothing is sent".
    fn for_routine(mut self) -> Self {
        for t in &mut self.tools {
            if let Some((head, _)) = t.description.split_once(" NOTHING IS SENT") {
                t.description = format!(
                    "{head} Runs only if this routine's card lists it: on its own, at once; asks first, as a draft."
                );
            }
        }
        self
    }

    /// Her own Slack and Jira writes run when the person asked for them (D64): their words say so instead of "nothing is
    /// sent". A delete or release keeps its preview; an agent's tools (no assistant) keep every preview.
    fn asked_runs(mut self) -> Self {
        const PREVIEW: &str =
            " NOTHING IS SENT: this makes a preview that waits for the person's confirmation.";
        for t in &mut self.tools {
            if let Some(head) = t.description.strip_suffix(PREVIEW) {
                t.description = format!("{head} [runs]");
            }
        }
        self
    }

    /// Adds the live Slack and Jira tools (D42) the daemon lists.
    pub fn with_remote(mut self, backend: &mut dyn Backend) -> Self {
        let taken: Vec<&'static str> = self.tools.iter().map(|t| t.name).collect();
        self.tools.extend(tools::remote(backend, &taken));
        self
    }

    /// Nothing is changed: Katniss's own writes answer what they would do, Slack and Jira writes their preview.
    pub fn dry_run(mut self) -> Self {
        self.dry_run = true;
        self
    }

    fn tool_list(&self) -> Value {
        json!({"tools": self.tools.iter().map(|t| {
            let mut v = json!({
            "name": t.name, "title": t.title,
            "description": t.description, "inputSchema": if self.compact { published(&t.schema) } else { t.schema.clone() },
            "annotations": {
                "title": t.title,
                "readOnlyHint": t.class == Class::Read,
                "destructiveHint": false,
                "idempotentHint": t.class == Class::Read,
                "openWorldHint": false
            }});
            // Her list leaves out a title that only repeats the name (most generated tools). Left OUT: the client
            // refuses the whole list over one `"title": null` (2026-11-29: she had no tools for an hour).
            if self.compact && t.title == t.name {
                v.as_object_mut().map(|o| o.remove("title"));
            }
            // Claude Code defers every tool of a server behind its tool search unless the server marks it (D68).
            if self.core.is_some_and(|c| c.contains(&t.name)) {
                v["_meta"] = json!({"anthropic/alwaysLoad": true});
            }
            v
        }).collect::<Vec<_>>()})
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
        if let Err(e) = katniss_llm::schema::validate(&tool.schema, &Value::Object(args.clone())) {
            return Ok(failure(&format!("bad arguments: {e}")));
        }
        let remote = tool.name.starts_with("slack_") || tool.name.starts_with("jira_");
        if self.dry_run && tool.class != Class::Read && !remote {
            let id = self
                .dry_ids
                .fetch_sub(1, std::sync::atomic::Ordering::SeqCst)
                - 1;
            let v = json!({"dry_run": true, "would_call": name, "arguments": args, "status": "dry run: nothing was done",
                           "id": id, "note": "a stand-in id: pass it to the next calls so the rest can be walked through too"});
            let text = serde_json::to_string(&v).unwrap_or_default();
            return Ok(
                json!({"content": [{"type": "text", "text": text}], "structuredContent": v, "isError": false}),
            );
        }
        match (tool.run)(backend, &args) {
            Ok(mut v) => {
                // MCP's structuredContent is an object; jira-mcp and slack-mcp answer some reads with a list.
                if !v.is_object() {
                    v = json!({"result": v});
                }
                shape::redact_all(&mut v);
                shape::fit(&mut v, self.max_bytes);
                let text = serde_json::to_string(&v).unwrap_or_default();
                let mut content = vec![json!({"type": "text", "text": text})];
                content.extend(image_block(
                    &v,
                    &katniss_hands::screen::shots_dir(
                        &katniss_core::paths::Paths::from_env().data_dir,
                    ),
                ));
                Ok(json!({"content": content, "structuredContent": v, "isError": false}))
            }
            Err(e) => Ok(failure(&e)),
        }
    }

    /// Whether this message is a call of a tool that only reads, so it may run beside others (see [`serve`]).
    pub fn overlaps(&self, msg: &Value) -> bool {
        msg.get("id").is_some()
            && msg["method"] == "tools/call"
            && msg["params"]["name"].as_str().is_some_and(|n| {
                !IN_ORDER.contains(&n)
                    && self
                        .tools
                        .iter()
                        .any(|t| t.name == n && t.class == Class::Read)
            })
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
                    "serverInfo": {"name": "katniss", "title": "Katniss", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": self.instructions,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tool_list()),
            "tools/call" => self.call(backend, &msg["params"]),
            // Katniss offers tools only; a client that asks for the rest gets an empty list rather than an error.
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

/// How many reads may run at once in one server.
const MAX_PARALLEL: usize = 6;

/// Her tools of the read class that are about the conversation, not the world: they keep their place in the order.
const IN_ORDER: &[&str] = &[
    "ask_person",
    "say",
    "stream_note",
    "answer_preview",
    "routine_ask",
    "routine_note",
    "routine_verdict",
];

/// How many reads are in flight, and a way to wait for them.
#[derive(Default)]
struct InFlight {
    n: std::sync::Mutex<usize>,
    changed: std::sync::Condvar,
}

impl InFlight {
    fn enter(&self, most: usize) {
        let mut n = self.n.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= most {
            n = self.changed.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
    }

    fn leave(&self) {
        let mut n = self.n.lock().unwrap_or_else(|e| e.into_inner());
        *n = n.saturating_sub(1);
        self.changed.notify_all();
    }

    fn idle(&self) {
        let mut n = self.n.lock().unwrap_or_else(|e| e.into_inner());
        while *n > 0 {
            n = self.changed.wait(n).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// Leaves the count even if the read panics.
struct Leave<'a>(&'a InFlight);

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        self.0.leave();
    }
}

fn send(out: &std::sync::Mutex<&mut (dyn Write + Send)>, reply: &Value) -> std::io::Result<()> {
    let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(o, "{reply}")?;
    o.flush()
}

/// Serves stdin to stdout until it closes. Calls of read tools (when the backend can `fork`) run on threads of their own,
/// at most [`MAX_PARALLEL`] at once, and their replies go out as they finish (JSON-RPC matches them by id); everything
/// else (the handshake, the list, every change, a batch) runs in the order it came, after the reads before it are done.
/// The model sends several calls together only when they don't depend on each other.
pub fn serve(
    server: &Server,
    backend: &mut dyn Backend,
    input: &mut dyn BufRead,
    out: &mut (dyn Write + Send),
) -> std::io::Result<()> {
    let out = std::sync::Mutex::new(out);
    let flight = InFlight::default();
    std::thread::scope(|scope| -> std::io::Result<()> {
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
                Ok(Value::Array(batch)) => {
                    flight.idle();
                    batch
                        .iter()
                        .filter_map(|m| server.handle(backend, m))
                        .collect()
                }
                Ok(m) => {
                    if server.overlaps(&m) {
                        if let Some(mut own) = backend.fork() {
                            flight.enter(MAX_PARALLEL);
                            let (flight, out) = (&flight, &out);
                            scope.spawn(move || {
                                let _leave = Leave(flight);
                                let id = m.get("id").cloned().unwrap_or(Value::Null);
                                let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                    || server.handle(&mut *own, &m),
                                ))
                                .unwrap_or_else(|_| {
                                    Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": "the tool stopped unexpectedly"}}))
                                });
                                if let Some(r) = reply {
                                    let _ = send(out, &r);
                                }
                            });
                            continue;
                        }
                    }
                    flight.idle();
                    server.handle(backend, &m).into_iter().collect()
                }
                Err(e) => vec![
                    json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}}),
                ],
            };
            let reply = match replies.len() {
                0 => continue,
                1 if !text.starts_with('[') => replies.into_iter().next().expect("one"),
                _ => Value::Array(replies),
            };
            send(&out, &reply)?;
        }
    })
}

/// A tool's schema as the model reads it: what doesn't help it choose arguments is left out (titles, an empty
/// `required`, `additionalProperties: false`, a `null` alternative and a `null` default, which the remote servers add
/// to every optional argument). Every tool is re-read on each model request, so this is paid many times a turn; the
/// server still checks calls against the full schema.
pub fn published(schema: &Value) -> Value {
    match schema {
        Value::Object(o) => {
            let mut out = serde_json::Map::new();
            for (k, v) in o {
                match (k.as_str(), v) {
                    ("title", Value::String(_)) => continue,
                    ("additionalProperties", Value::Bool(false)) => continue,
                    ("default", Value::Null) => continue,
                    ("required", Value::Array(a)) if a.is_empty() => continue,
                    ("properties", Value::Object(props)) => {
                        let p: serde_json::Map<String, Value> = props
                            .iter()
                            .map(|(n, s)| (n.clone(), published(s)))
                            .collect();
                        out.insert(k.clone(), Value::Object(p));
                        continue;
                    }
                    ("anyOf", Value::Array(alts)) => {
                        let real: Vec<&Value> =
                            alts.iter().filter(|a| a["type"] != "null").collect();
                        if real.len() == 1 && alts.len() == 2 {
                            if let Value::Object(inner) = published(real[0]) {
                                for (ik, iv) in inner {
                                    out.entry(ik).or_insert(iv);
                                }
                            }
                            continue;
                        }
                    }
                    _ => {}
                }
                out.insert(k.clone(), published(v));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(published).collect()),
        v => v.clone(),
    }
}

/// `katniss mcp`: the stdio server. `assistant`: the voice assistant's tools for that conversation (A17.3).
pub fn run(
    paths: &katniss_core::paths::Paths,
    dry_run: bool,
    assistant: Option<i64>,
    director: bool,
    routine: Option<(i64, i64)>,
) -> anyhow::Result<std::process::ExitCode> {
    let config = katniss_core::settings::load(paths)?;
    let mut server = Server::new(config.mcp.max_result_bytes as usize);
    if let Some((r, run)) = routine {
        // A check or a rehearsal changes nothing: her own writes answer what they would do here, and the daemon makes
        // Slack and Jira previews it doesn't keep (it checks them against the card first).
        let mut daemon = Daemon::routine(paths.socket(), r, run);
        let mut server = server.routine().with_remote(&mut daemon).for_routine();
        if dry_run {
            server = server.dry_run();
        }
        let stdin = std::io::stdin();
        serve(
            &server,
            &mut daemon,
            &mut stdin.lock(),
            &mut std::io::stdout(),
        )?;
        return Ok(std::process::ExitCode::SUCCESS);
    }
    if assistant.is_some() {
        server = if director {
            server.director()
        } else {
            server.assistant()
        };
        if config.assistant.self_care {
            server = server.with_self_care();
        }
        if config.assistant.system_control {
            server = server.with_system_control();
        }
        if config.phone.enabled {
            server = server.with_phone();
        }
    }
    let daemon = match assistant {
        Some(n) => Daemon::assistant(paths.socket(), n),
        None => Daemon::new(paths.socket()),
    };
    let stdin = std::io::stdin();
    if dry_run {
        let mut backend = DryRun::over(daemon, paths);
        let mut server = server.with_remote(&mut backend).dry_run();
        if assistant.is_some() {
            server = server.asked_runs();
        }
        serve(
            &server,
            &mut backend,
            &mut stdin.lock(),
            &mut std::io::stdout(),
        )?;
    } else {
        let mut daemon = daemon;
        let mut server = server.with_remote(&mut daemon);
        if assistant.is_some() {
            server = server.asked_runs();
        }
        serve(
            &server,
            &mut daemon,
            &mut stdin.lock(),
            &mut std::io::stdout(),
        )?;
    }
    Ok(std::process::ExitCode::SUCCESS)
}

/// A picture she may look at (D66): a screenshot her hands took, or an image downloaded from Slack on request. The picture
/// itself becomes an image the model sees. Only a file in one of those two folders is ever read this way, never a path a
/// model names: her `shots` folder (PNG), and `slack-files` beside it (PNG, JPEG, GIF or WebP).
fn image_block(v: &Value, shots: &std::path::Path) -> Option<Value> {
    use base64::Engine;
    let path = std::path::PathBuf::from(v["image_path"].as_str()?);
    let real = std::fs::canonicalize(&path).ok()?;
    let ext = real.extension()?.to_str()?.to_ascii_lowercase();
    // `<data>/actions/shots` → `<data>/slack-files`
    let slack = shots
        .parent()
        .and_then(|a| a.parent())
        .map(|d| d.join("slack-files"));
    let in_dir =
        |dir: &std::path::Path| std::fs::canonicalize(dir).is_ok_and(|d| real.starts_with(d));
    let mime = if in_dir(shots) && ext == "png" {
        "image/png"
    } else if slack.as_deref().is_some_and(in_dir) {
        match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => return None,
        }
    } else {
        return None;
    };
    let bytes = std::fs::read(real).ok()?;
    if bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    Some(
        json!({"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(bytes), "mimeType": mime}),
    )
}

/// `katniss mcp tools`.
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

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn a_screenshot_is_attached_only_from_her_own_shots_folder() {
        let root = std::env::temp_dir().join(format!("mcp-image-{}", std::process::id()));
        let shots = root.join("shots");
        std::fs::create_dir_all(&shots).unwrap();
        std::fs::write(shots.join("a.png"), [137, 80, 78, 71]).unwrap();
        std::fs::write(root.join("secret.png"), "not for the model").unwrap();
        std::fs::write(shots.join("note.txt"), "text").unwrap();
        let ok = image_block(&json!({"image_path": shots.join("a.png")}), &shots).unwrap();
        assert_eq!(ok["type"], "image");
        assert_eq!(ok["mimeType"], "image/png");
        assert_eq!(ok["data"], "iVBORw==");
        // A path she names elsewhere, a traversal, a non-image and a missing file give nothing.
        for p in [
            root.join("secret.png"),
            shots.join("../secret.png"),
            shots.join("note.txt"),
            shots.join("missing.png"),
            std::path::PathBuf::from("/etc/passwd"),
        ] {
            assert!(
                image_block(&json!({"image_path": p}), &shots).is_none(),
                "{}",
                p.display()
            );
        }
        assert!(image_block(&json!({"said": "no picture"}), &shots).is_none());
    }

    #[test]
    fn an_image_downloaded_from_slack_is_attached_by_its_own_type_and_nothing_else_beside_it() {
        let data = std::env::temp_dir().join(format!("mcp-slack-image-{}", std::process::id()));
        let shots = data.join("actions/shots");
        let files = data.join("slack-files/D1/1.000001");
        std::fs::create_dir_all(&shots).unwrap();
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("F1-a.jpg"), [0xff, 0xd8, 0xff]).unwrap();
        std::fs::write(files.join("F1-a.pdf"), "%PDF").unwrap();
        std::fs::write(data.join("katniss.sqlite"), [137, 80, 78, 71]).unwrap();
        let jpeg = image_block(&json!({"image_path": files.join("F1-a.jpg")}), &shots).unwrap();
        assert_eq!(jpeg["mimeType"], "image/jpeg");
        for p in [
            files.join("F1-a.pdf"),
            data.join("katniss.sqlite"),
            files.join("../../../katniss.sqlite"),
        ] {
            assert!(
                image_block(&json!({"image_path": p}), &shots).is_none(),
                "{}",
                p.display()
            );
        }
        let _ = std::fs::remove_dir_all(&data);
    }
}
