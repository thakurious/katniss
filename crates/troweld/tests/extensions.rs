//! Phase 12: a program connects as an extension, registers, and the daemon routes a panel's
//! queries and views to it; `embed_texts` hands out the on-device embedder. Real `troweld --fake`.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};
use trowel_core::{Embedder, FakeEmbedder, Prompts, Vectors};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct Daemon {
    child: Child,
    socket: PathBuf,
    root: PathBuf,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn start() -> Daemon {
    let root = std::env::temp_dir().join(format!(
        "trowel-ext-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).unwrap();
    let cfg = trowel_proto::Config {
        onboarded: true,
        index_dir: root.join("index").to_string_lossy().into_owned(),
        ..Default::default()
    };
    troweld::config_file::save(&root.join("config.toml"), &cfg).unwrap();
    let socket = root.join("troweld.sock");
    let child = Command::new(env!("CARGO_BIN_EXE_troweld"))
        .arg("--fake")
        .arg("--socket")
        .arg(&socket)
        .arg("--index")
        .arg(root.join("index"))
        .arg("--config")
        .arg(root.join("config.toml"))
        .arg("--state-dir")
        .arg(root.join("state"))
        .env("XDG_RUNTIME_DIR", &root)
        .env("XDG_CONFIG_HOME", &root)
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_DATA_DIRS", root.join("sys"))
        .env("OMARCHY_PATH", root.join("omarchy"))
        .env("WAYLAND_DISPLAY", "trowel-test-no-compositor")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn troweld");
    let d = Daemon {
        child,
        socket,
        root,
    };
    let deadline = Instant::now() + Duration::from_secs(4);
    while !d.socket.exists() {
        assert!(Instant::now() < deadline, "troweld did not bind");
        thread::sleep(Duration::from_millis(10));
    }
    d
}

struct Peer {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
    next: u64,
}

impl Peer {
    fn new(d: &Daemon, client: &str) -> Self {
        let deadline = Instant::now() + Duration::from_secs(2);
        let stream = loop {
            match UnixStream::connect(&d.socket) {
                Ok(s) => break s,
                Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Err(e) => panic!("connect: {e}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let reader = BufReader::new(stream.try_clone().unwrap());
        let mut p = Self {
            stream,
            reader,
            next: 0,
        };
        let hello = p.call(json!({"op": "hello", "protocol": 4, "client": client, "pid": 1}));
        assert_eq!(hello["protocol"], 4);
        assert!(hello["capabilities"].to_string().contains("extensions"));
        p
    }

    fn line(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("{line:?}: {e}"))
    }

    /// The next event named `name` (replies and other events are skipped).
    fn event(&mut self, name: &str) -> Value {
        loop {
            let v = self.line();
            if v["event"] == name {
                return v;
            }
        }
    }

    fn call(&mut self, mut req: Value) -> Value {
        self.next += 1;
        let id = self.next;
        req["id"] = json!(id);
        writeln!(self.stream, "{req}").unwrap();
        loop {
            let v = self.line();
            if v["id"] == id {
                return v;
            }
        }
    }
}

fn register(ext: &mut Peer) -> Value {
    ext.call(json!({
        "op": "ext_register", "ext": "demo", "name": "Demo", "version": "0.1",
        "commands": [{"id": "todos", "name": "Todos", "opens_view": "todos"}],
        "sources": [{"id": "echo", "name": "Echo", "prefix": "!", "deadline_ms": 400}],
        "views": [{"id": "todos", "title": "Todos"}],
    }))
}

#[test]
fn register_query_view_preview_and_disconnect() {
    let d = start();
    let mut ext = Peer::new(&d, "extension");
    let mut panel = Peer::new(&d, "panel");
    assert_eq!(register(&mut ext)["ok"], true);
    let list = panel.call(json!({"op": "ext_list"}));
    assert_eq!(list["extensions"][0]["id"], "demo");
    assert_eq!(list["extensions"][0]["commands"][0]["name"], "Todos");

    // The main field: "! hi" goes to the prefix source, stripped.
    let reply = panel.call(json!({"op": "ext_query_main", "text": "! hi", "gen": 5}));
    assert_eq!(reply["matched"][0]["source"], "echo");
    let q = ext.event("ext_query");
    assert_eq!(q["text"], "hi");
    let r = ext.call(
        json!({"op": "ext_rows", "request_id": q["request_id"], "done": true,
                            "rows": [{"id": "e1", "title": "hi back"}]}),
    );
    assert_eq!(r["ok"], true);
    let rows = panel.event("ext_rows");
    assert_eq!(rows["gen"], 5);
    assert_eq!(rows["rows"][0]["title"], "hi back");

    // A view, a preview, a streamed text and an action.
    let opened = panel.call(json!({"op": "ext_view_open", "ext": "demo", "view_id": "todos"}));
    let n = opened["view_session"].clone();
    assert_eq!(ext.event("ext_view_open")["view_id"], "todos");
    ext.call(json!({"op": "ext_view_rows", "view_session": n, "rows": [{"id": "t1", "title": "Send mapping"}]}));
    assert_eq!(panel.event("ext_view_rows")["rows"][0]["id"], "t1");
    let sel =
        panel.call(json!({"op": "ext_select", "ext": "demo", "row_id": "t1", "view_session": n}));
    let req = ext.event("ext_preview_request");
    assert_eq!(req["request_id"], sel["request_id"]);
    ext.call(json!({"op": "ext_preview", "request_id": req["request_id"],
                    "preview": {"type": "text", "stream_id": "s1", "initial": "Thinking…"}}));
    assert_eq!(panel.event("ext_preview")["preview"]["stream_id"], "s1");
    ext.call(json!({"op": "ext_text", "stream_id": "s1", "delta": "Done.", "done": true}));
    let t = panel.event("ext_text");
    assert_eq!(
        (t["delta"].as_str(), t["done"].as_bool()),
        (Some("Done."), Some(true))
    );
    panel.call(json!({"op": "ext_run", "ext": "demo", "row_id": "t1", "action_id": "done"}));
    assert_eq!(ext.event("ext_action")["action_id"], "done");

    // Killing the extension removes everything within a second.
    let gone = Instant::now();
    drop(ext);
    let closed = panel.event("ext_view_closed");
    assert_eq!(closed["view_session"], n);
    let list = panel.call(json!({"op": "ext_list"}));
    assert_eq!(list["extensions"][0]["state"], "not_running");
    assert!(list["extensions"][0]["commands"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(gone.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_panel_cannot_register_nothing_and_bad_ids_are_refused() {
    let d = start();
    let mut ext = Peer::new(&d, "extension");
    let bad = ext.call(json!({"op": "ext_register", "ext": "No Good", "name": "X"}));
    assert_eq!(bad["error"]["code"], "bad_request");
    // Rows before registering: not allowed.
    let r = ext.call(json!({"op": "ext_rows", "request_id": 1, "rows": []}));
    assert_eq!(r["error"]["code"], "not_allowed");
}

#[test]
fn embed_texts_matches_the_workers_vectors() {
    let d = start();
    let mut ext = Peer::new(&d, "extension");
    let texts = ["send the mapping to Ronan", "weekly sync notes"];
    let doc = ext.call(json!({"op": "embed_texts", "texts": texts, "purpose": "document"}));
    assert_eq!(doc["ok"], true, "{doc}");
    assert_eq!(doc["model"], "embeddinggemma-2");
    let dim = doc["dim"].as_u64().unwrap() as usize;
    let want = FakeEmbedder::new()
        .embed_texts(
            &texts
                .iter()
                .map(|t| Prompts::document(None, t))
                .collect::<Vec<_>>(),
        )
        .unwrap();
    for (i, v) in doc["vectors"].as_array().unwrap().iter().enumerate() {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(v.as_str().unwrap())
            .unwrap();
        assert_eq!(bytes.len(), dim * 2);
        assert_eq!(bytes, Vectors::half(&want[i]), "text {i}");
    }
    // The query purpose uses the query prefix: a different vector for the same words.
    let q = ext.call(json!({"op": "embed_texts", "texts": [texts[0]], "purpose": "query"}));
    assert_ne!(q["vectors"][0], doc["vectors"][0]);
    let too_many: Vec<String> = (0..65).map(|i| format!("t{i}")).collect();
    let err = ext.call(json!({"op": "embed_texts", "texts": too_many}));
    assert_eq!(err["error"]["code"], "bad_request");
}
