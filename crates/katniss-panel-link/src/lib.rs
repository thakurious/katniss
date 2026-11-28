//! Katniss protocol v4, extension side (Katniss's `EXTENSIONS.md`, PROTOCOL §4). One UTF-8 JSON object
//! per line over `katniss-paneld.sock`; the first request is `hello` with `client:"extension"`. Replies echo
//! the request `id`; events have none. Blocking std I/O: Katniss's jobs and its extension process run on
//! plain threads.
//!
//! `Link` is the simple client (send, wait for the reply). `Link::split` gives a `Reader` and a cloneable
//! `Writer` for the extension process, which reads events on one thread and answers from several.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Map, Value};

pub mod mock;

pub const PROTOCOL: u64 = 4;
/// Katniss's limits for `embed_texts` (PROTOCOL §4).
pub const MAX_TEXTS: usize = 64;
pub const MAX_TEXT_BYTES: usize = 8 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Katniss is not running ({0})")]
    Unreachable(String),
    #[error("Katniss closed the connection")]
    Closed,
    #[error("Katniss did not answer in time")]
    Timeout,
    /// The embedder is down or loading; ask again after `retry_ms`.
    #[error("Katniss's embedder is not ready")]
    NotReady { retry_ms: u64 },
    #[error("Katniss refused {op}: {code}: {message}")]
    Refused {
        op: String,
        code: String,
        message: String,
    },
    #[error("Katniss sent something unexpected: {0}")]
    Protocol(String),
}

/// `$KATNISS_PANEL_SOCKET`, else `$XDG_RUNTIME_DIR/panel/katniss-paneld.sock`.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("KATNISS_PANEL_SOCKET").filter(|p| !p.is_empty()) {
        return p.into();
    }
    let run =
        std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    run.join("katniss-panel").join("katniss-paneld.sock")
}

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    Reply {
        id: u64,
        ok: bool,
        body: Value,
    },
    /// `{"event": name, …}`; `body` is the whole object.
    Event {
        name: String,
        body: Value,
    },
}

/// Whether a `hello` reply lists `capability` in its `capabilities`.
pub fn has_capability(hello: &Value, capability: &str) -> bool {
    hello["capabilities"]
        .as_array()
        .is_some_and(|c| c.iter().any(|x| x == capability))
}

pub fn parse_line(line: &str) -> Result<Msg, Error> {
    let v: Value = serde_json::from_str(line).map_err(|e| Error::Protocol(e.to_string()))?;
    if let Some(name) = v.get("event").and_then(Value::as_str) {
        return Ok(Msg::Event {
            name: name.to_string(),
            body: v,
        });
    }
    let id = v
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| Error::Protocol(format!("neither an event nor a reply: {line}")))?;
    let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
    Ok(Msg::Reply { id, ok, body: v })
}

#[derive(Clone)]
pub struct Writer {
    stream: Arc<Mutex<UnixStream>>,
    next: Arc<AtomicU64>,
}

impl Writer {
    /// Sends `{"id":n,"op":op,…fields}` and returns the id.
    pub fn send(&self, op: &str, fields: Value) -> Result<u64, Error> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let mut obj = match fields {
            Value::Object(m) => m,
            Value::Null => Map::new(),
            other => {
                return Err(Error::Protocol(format!(
                    "fields must be an object: {other}"
                )))
            }
        };
        obj.insert("id".into(), json!(id));
        obj.insert("op".into(), json!(op));
        let mut line = Value::Object(obj).to_string();
        line.push('\n');
        let mut s = self.stream.lock().map_err(|_| Error::Closed)?;
        s.write_all(line.as_bytes()).map_err(|_| Error::Closed)?;
        Ok(id)
    }
}

pub struct Reader {
    inner: BufReader<UnixStream>,
}

impl Reader {
    /// The next message; `Err(Timeout)` when the stream's read timeout passes with nothing.
    pub fn recv(&mut self) -> Result<Msg, Error> {
        let mut line = String::new();
        match self.inner.read_line(&mut line) {
            Ok(0) => Err(Error::Closed),
            Ok(_) => parse_line(line.trim_end()),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Err(Error::Timeout)
            }
            Err(_) => Err(Error::Closed),
        }
    }
}

pub struct Link {
    reader: Reader,
    writer: Writer,
    /// Events that arrived while waiting for a reply.
    pub events: Vec<Msg>,
    /// Katniss's answer to `hello` (its `capabilities` say which additive fields it draws).
    pub hello: Value,
}

impl Link {
    /// Connects and says hello. `read_timeout` bounds every wait.
    pub fn connect(path: &Path, read_timeout: Duration) -> Result<Self, Error> {
        let stream = UnixStream::connect(path)
            .map_err(|e| Error::Unreachable(format!("{}: {e}", path.display())))?;
        stream
            .set_read_timeout(Some(read_timeout))
            .map_err(|e| Error::Unreachable(e.to_string()))?;
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| Error::Unreachable(e.to_string()))?;
        let read = stream
            .try_clone()
            .map_err(|e| Error::Unreachable(e.to_string()))?;
        let mut link = Self {
            reader: Reader {
                inner: BufReader::new(read),
            },
            writer: Writer {
                stream: Arc::new(Mutex::new(stream)),
                next: Arc::new(AtomicU64::new(1)),
            },
            events: Vec::new(),
            hello: Value::Null,
        };
        link.hello = link.call(
            "hello",
            json!({"protocol": PROTOCOL, "client": "extension", "pid": std::process::id()}),
        )?;
        Ok(link)
    }

    /// Whether Katniss's `hello` advertised `capability` (`ext-ui-2`, `ext-ui-3`, …).
    pub fn has_capability(&self, capability: &str) -> bool {
        has_capability(&self.hello, capability)
    }

    pub fn split(self) -> (Reader, Writer) {
        (self.reader, self.writer)
    }

    pub fn writer(&self) -> Writer {
        self.writer.clone()
    }

    /// Sends a request and waits for its reply; events seen meanwhile are kept in `events`.
    pub fn call(&mut self, op: &str, fields: Value) -> Result<Value, Error> {
        let id = self.writer.send(op, fields)?;
        loop {
            match self.reader.recv()? {
                Msg::Reply {
                    id: got, ok, body, ..
                } if got == id => {
                    if ok {
                        return Ok(body);
                    }
                    let e = &body["error"];
                    let code = e["code"].as_str().unwrap_or("internal").to_string();
                    if code == "not_ready" {
                        return Err(Error::NotReady {
                            retry_ms: e["retry_ms"].as_u64().unwrap_or(1000),
                        });
                    }
                    return Err(Error::Refused {
                        op: op.into(),
                        code,
                        message: e["message"].as_str().unwrap_or("").to_string(),
                    });
                }
                Msg::Reply { .. } => {}
                ev @ Msg::Event { .. } => self.events.push(ev),
            }
        }
    }

    /// Embeds up to 64 texts (each ≤ 8 KiB; longer ones are cut at a character boundary). One vector
    /// per text, in order.
    pub fn embed(&mut self, texts: &[String], purpose: Purpose) -> Result<Embedded, Error> {
        if texts.is_empty() || texts.len() > MAX_TEXTS {
            return Err(Error::Protocol(format!(
                "embed takes 1 to {MAX_TEXTS} texts, got {}",
                texts.len()
            )));
        }
        let cut: Vec<&str> = texts.iter().map(|t| clip(t, MAX_TEXT_BYTES)).collect();
        let body = self.call(
            "embed_texts",
            json!({"texts": cut, "purpose": purpose.as_str()}),
        )?;
        let model = body["model"].as_str().unwrap_or("").to_string();
        let dim = body["dim"].as_u64().unwrap_or(0) as usize;
        let vectors = body["vectors"]
            .as_array()
            .ok_or_else(|| Error::Protocol("embed_texts without vectors".into()))?
            .iter()
            .map(|v| {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(v.as_str().unwrap_or(""))
                    .map_err(|e| Error::Protocol(e.to_string()))?;
                if dim == 0 || bytes.len() != dim * 2 {
                    return Err(Error::Protocol(format!(
                        "a vector of {} bytes for dim {dim}",
                        bytes.len()
                    )));
                }
                Ok(bytes)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if vectors.len() != texts.len() {
            return Err(Error::Protocol(format!(
                "{} vectors for {} texts",
                vectors.len(),
                texts.len()
            )));
        }
        Ok(Embedded {
            model,
            dim,
            vectors,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Document,
    Query,
}

impl Purpose {
    fn as_str(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Query => "query",
        }
    }
}

/// Little-endian fp16 vectors exactly as stored in `chunk_vecs.vec`.
#[derive(Debug, Clone, PartialEq)]
pub struct Embedded {
    pub model: String,
    pub dim: usize,
    pub vectors: Vec<Vec<u8>>,
}

fn clip(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut n = max;
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}

/// fp16 LE bytes of a vector.
pub fn encode_f16(v: &[f32]) -> Vec<u8> {
    v.iter()
        .flat_map(|x| half::f16::from_f32(*x).to_le_bytes())
        .collect()
}

/// The floats of fp16 LE bytes (an odd trailing byte is ignored).
pub fn decode_f16(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<2>()
        .0
        .iter()
        .map(|c| half::f16::from_le_bytes(*c).to_f32())
        .collect()
}

/// Cosine similarity of two vectors (0 when either is all zeros or the lengths differ).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fp16_round_trips_within_half_precision() {
        let v = vec![0.5, -0.25, 0.1234, 1.0];
        let back = decode_f16(&encode_f16(&v));
        for (a, b) in v.iter().zip(&back) {
            assert!((a - b).abs() < 1e-3, "{a} vs {b}");
        }
    }

    #[test]
    fn clipping_never_splits_a_character() {
        assert_eq!(clip("héllo", 2), "h");
        assert_eq!(clip("héllo", 3), "hé");
        assert_eq!(clip("abc", 10), "abc");
    }

    #[test]
    fn lines_are_events_or_replies() {
        assert!(matches!(
            parse_line(r#"{"event":"ext_query","text":"x"}"#),
            Ok(Msg::Event { .. })
        ));
        assert!(matches!(
            parse_line(r#"{"id":3,"ok":true}"#),
            Ok(Msg::Reply {
                id: 3,
                ok: true,
                ..
            })
        ));
        assert!(parse_line("{}").is_err());
    }

    #[test]
    fn a_capability_is_read_from_the_hello_reply() {
        let hello = json!({"ok": true, "capabilities": ["extensions", "ext-ui-2", "ext-ui-3"]});
        assert!(has_capability(&hello, "ext-ui-3"));
        assert!(!has_capability(&hello, "ext-ui-4"));
        assert!(!has_capability(&json!({"ok": true}), "ext-ui-3"));
    }

    #[test]
    fn cosine_of_equal_vectors_is_one() {
        let a = [1.0, 2.0, 3.0];
        assert!((cosine(&a, &a) - 1.0).abs() < 1e-6);
        assert_eq!(cosine(&a, &[1.0]), 0.0);
    }
}
