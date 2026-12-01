//! The one error type of the connectors and a small blocking HTTP helper. Tokens are held in headers only: they are
//! never part of an error message or a log line.

use std::time::Duration;

use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The service refused the credentials (401/403, a revoked token): shown as an Inbox warning, never a crash.
    #[error("{0} refused the sign-in: {1}")]
    Auth(&'static str, String),
    #[error("{0} answered {1}: {2}")]
    Status(&'static str, u16, String),
    #[error("can't reach {0}: {1}")]
    Network(&'static str, String),
    #[error("{0}")]
    Setup(String),
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn is_auth(&self) -> bool {
        matches!(self, Error::Auth(..))
    }
}

pub fn client(timeout_secs: u64) -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent("katniss")
        .build()
        .expect("a plain HTTP client always builds")
}

/// One POST of raw bytes that follows no redirect and never puts the address in an error (Web Push, A33.7: the address is
/// the phone's secret and a redirect could carry the request somewhere else). Returns the status and the first 300 characters
/// of the body.
pub fn post_bytes(
    who: &'static str,
    url: &str,
    headers: &[(&str, String)],
    body: Vec<u8>,
    timeout_secs: u64,
) -> Result<(u16, String), Error> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("katniss")
        .build()
        .map_err(|e| Error::Setup(e.without_url().to_string()))?;
    let mut req = client.post(url).body(body);
    for (k, v) in headers {
        req = req.header(*k, v);
    }
    let resp = req
        .send()
        .map_err(|e| Error::Network(who, e.without_url().to_string()))?;
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    Ok((status, text.chars().take(300).collect()))
}

/// Turns a response into JSON (`Null` for an empty body) or the right error. `who` is the service's name.
pub fn json_of(who: &'static str, resp: reqwest::blocking::Response) -> Result<Value, Error> {
    let status = resp.status().as_u16();
    let text = resp
        .text()
        .map_err(|e| Error::Network(who, e.to_string()))?;
    if (200..300).contains(&status) {
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        return serde_json::from_str(&text)
            .map_err(|e| Error::Other(format!("{who}: bad JSON: {e}")));
    }
    let gist = gist(&text);
    if status == 401 || status == 403 {
        return Err(Error::Auth(who, gist));
    }
    Err(Error::Status(who, status, gist))
}

/// The part of an error body worth showing: Jira's and Google's messages, else the first line.
fn gist(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        for path in [
            "/errorMessages/0",
            "/error/message",
            "/error_description",
            "/message",
            "/errors",
        ] {
            if let Some(m) = v.pointer(path) {
                let s = m.as_str().map_or_else(|| m.to_string(), str::to_string);
                if !s.is_empty() && s != "{}" {
                    return s.chars().take(300).collect();
                }
            }
        }
    }
    body.lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(300)
        .collect()
}

pub fn exec(who: &'static str, req: reqwest::blocking::RequestBuilder) -> Result<Value, Error> {
    let resp = req
        .send()
        .map_err(|e| Error::Network(who, e.without_url().to_string()))?;
    json_of(who, resp)
}

/// Percent-encodes a query or form value (RFC 3986 unreserved characters stay).
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `?a=1&b=2` (or nothing) from pairs; also the body of a form POST without the `?`.
pub fn pairs(query: &[(&str, String)]) -> String {
    query
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn with_query(url: &str, query: &[(&str, String)]) -> String {
    if query.is_empty() {
        url.to_string()
    } else {
        format!("{url}?{}", pairs(query))
    }
}
