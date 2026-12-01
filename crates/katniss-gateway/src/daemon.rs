//! The gateway's side of `katnissd.sock`: newline-delimited JSON. A request opens its own short connection (a unix
//! connection is cheap and it keeps one device's call from ever sharing state with another's); the events of the phone
//! come on one long connection (`follow`).

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;

pub const PROTOCOL: u64 = 1;

#[derive(Clone)]
pub struct Link {
    pub socket: PathBuf,
}

pub struct Session {
    r: BufReader<OwnedReadHalf>,
    w: OwnedWriteHalf,
    next: u64,
}

#[derive(Debug)]
pub enum Error {
    /// Nothing answered: the daemon is down (or the laptop asleep).
    Down,
    /// It answered something unreadable, or took too long.
    Broken(String),
}

impl Link {
    pub async fn session(&self, scope: Value) -> Result<Session, Error> {
        let s = tokio::time::timeout(Duration::from_secs(3), UnixStream::connect(&self.socket))
            .await
            .map_err(|_| Error::Down)?
            .map_err(|_| Error::Down)?;
        let (r, w) = s.into_split();
        let mut me = Session {
            r: BufReader::new(r),
            w,
            next: 1,
        };
        let mut hello = scope;
        hello["protocol"] = json!(PROTOCOL);
        let reply = me.call("hello", hello).await?;
        if reply["ok"] != json!(true) {
            return Err(Error::Broken(format!("hello was refused: {reply}")));
        }
        Ok(me)
    }

    /// One call on a fresh connection.
    pub async fn once(&self, scope: Value, op: &str, params: Value) -> Result<Value, Error> {
        let mut s = self.session(scope).await?;
        s.call(op, params).await
    }
}

impl Session {
    /// Sends `op` and returns its reply; lines that are events are passed over.
    pub async fn call(&mut self, op: &str, params: Value) -> Result<Value, Error> {
        let id = self.next;
        self.next += 1;
        let mut req = match params {
            Value::Object(o) => Value::Object(o),
            _ => json!({}),
        };
        req["id"] = json!(id);
        req["op"] = json!(op);
        let mut line = serde_json::to_vec(&req).unwrap_or_default();
        line.push(b'\n');
        self.w.write_all(&line).await.map_err(|_| Error::Down)?;
        loop {
            let v = self.line(Duration::from_secs(320)).await?;
            if v["id"] == json!(id) {
                return Ok(v);
            }
        }
    }

    /// The next line (an event or a reply) within `wait`.
    pub async fn line(&mut self, wait: Duration) -> Result<Value, Error> {
        let mut buf = String::new();
        let n = tokio::time::timeout(wait, self.r.read_line(&mut buf))
            .await
            .map_err(|_| Error::Broken("the daemon took too long".into()))?
            .map_err(|_| Error::Down)?;
        if n == 0 {
            return Err(Error::Down);
        }
        serde_json::from_str(&buf).map_err(|e| Error::Broken(format!("unreadable line: {e}")))
    }
}
