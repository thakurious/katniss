//! A fake `katniss-paneld` for tests: answers `hello`, `ext_register` and the other extension ops with
//! `ok`, answers `embed_texts` with deterministic bag-of-words vectors (texts that share words get
//! similar vectors), records everything it receives, and pushes events to its clients on request.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};

use crate::encode_f16;

pub const MOCK_DIM: usize = 64;
pub const MOCK_MODEL: &str = "mock-embedder-1";

#[derive(Default)]
struct State {
    received: Vec<Value>,
    clients: Vec<UnixStream>,
    /// `embed_texts` answers `not_ready` this many more times.
    not_ready: usize,
    embed_calls: usize,
    model: String,
    /// What `hello` advertises (`["extensions"]`, a v4 Katniss, unless set).
    capabilities: Vec<String>,
}

pub struct MockPanel {
    pub path: PathBuf,
    state: Arc<Mutex<State>>,
}

/// Words hash into `MOCK_DIM` buckets; the vector is normalised. Case and punctuation don't matter.
pub fn fake_vector(text: &str) -> Vec<f32> {
    let mut v = vec![0.0f32; MOCK_DIM];
    for w in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1)
    {
        let h = w.bytes().fold(1469598103934665603u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(1099511628211)
        });
        v[(h % MOCK_DIM as u64) as usize] += 1.0;
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}

impl MockPanel {
    pub fn start(dir: &Path) -> Self {
        std::fs::create_dir_all(dir).expect("mock dir");
        let path = dir.join("katniss-paneld.sock");
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).expect("bind mock katniss-panel");
        let state = Arc::new(Mutex::new(State {
            model: MOCK_MODEL.into(),
            capabilities: vec!["extensions".into()],
            ..State::default()
        }));
        let st = state.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let st = st.clone();
                if let Ok(c) = conn.try_clone() {
                    st.lock().unwrap().clients.push(c);
                }
                std::thread::spawn(move || serve(conn, st));
            }
        });
        Self { path, state }
    }

    /// Every request received so far, in order.
    pub fn received(&self) -> Vec<Value> {
        self.state.lock().unwrap().received.clone()
    }

    pub fn embed_calls(&self) -> usize {
        self.state.lock().unwrap().embed_calls
    }

    /// The next `n` `embed_texts` calls answer `not_ready`.
    pub fn fail_embeds(&self, n: usize) {
        self.state.lock().unwrap().not_ready = n;
    }

    /// The model name `embed_texts` reports from now on.
    pub fn set_model(&self, model: &str) {
        self.state.lock().unwrap().model = model.into();
    }

    /// What `hello` advertises to clients that connect from now on (`ext-ui-3`: protocol v5's additions).
    pub fn set_capabilities(&self, caps: &[&str]) {
        self.state.lock().unwrap().capabilities = caps.iter().map(|c| c.to_string()).collect();
    }

    /// Sends an event line to every connected client.
    pub fn push_event(&self, event: Value) {
        let line = format!("{event}\n");
        for c in &mut self.state.lock().unwrap().clients {
            let _ = c.write_all(line.as_bytes());
        }
    }

    /// The first received request for which `pred` holds, waiting up to `timeout`.
    pub fn wait_for(&self, timeout: Duration, pred: impl Fn(&Value) -> bool) -> Option<Value> {
        let end = Instant::now() + timeout;
        loop {
            if let Some(v) = self.received().into_iter().find(|v| pred(v)) {
                return Some(v);
            }
            if Instant::now() >= end {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Closes every client connection, as a dying `katniss-paneld` would.
    pub fn drop_clients(&self) {
        for c in self.state.lock().unwrap().clients.drain(..) {
            let _ = c.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn serve(conn: UnixStream, st: Arc<Mutex<State>>) {
    let Ok(mut out) = conn.try_clone() else {
        return;
    };
    for line in BufReader::new(conn).lines().map_while(Result::ok) {
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = req["id"].as_u64().unwrap_or(0);
        let mut s = st.lock().unwrap();
        s.received.push(req.clone());
        let reply = match req["op"].as_str().unwrap_or("") {
            "hello" => {
                json!({"id": id, "ok": true, "protocol": 4, "daemon": "mock", "capabilities": s.capabilities})
            }
            "embed_texts" => {
                s.embed_calls += 1;
                if s.not_ready > 0 {
                    s.not_ready -= 1;
                    json!({"id": id, "ok": false, "error": {"code": "not_ready", "message": "starting", "retry_ms": 20}})
                } else {
                    let texts = req["texts"].as_array().cloned().unwrap_or_default();
                    let vectors: Vec<String> = texts
                        .iter()
                        .map(|t| {
                            base64::engine::general_purpose::STANDARD
                                .encode(encode_f16(&fake_vector(t.as_str().unwrap_or(""))))
                        })
                        .collect();
                    json!({"id": id, "ok": true, "vectors": vectors, "dim": MOCK_DIM, "model": s.model})
                }
            }
            _ => json!({"id": id, "ok": true}),
        };
        drop(s);
        if out.write_all(format!("{reply}\n").as_bytes()).is_err() {
            return;
        }
    }
}
