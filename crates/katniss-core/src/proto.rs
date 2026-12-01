//! The `katnissd.sock` envelope (PLAN §1.1, A1.4). Same rules as Katniss's PROTOCOL §1–2: one JSON
//! object per line, a client-chosen `id` per request, exactly one response per request, events
//! without an `id`, a closed set of error codes, unknown fields ignored.

use serde_json::{json, Map, Value};

/// Version spoken on the socket. A client's `hello` must name it.
pub const PROTOCOL: u32 = 1;
/// Longer lines close the connection with `too_large`.
pub const MAX_LINE: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    BadRequest,
    UnknownOp,
    NotReady,
    Cancelled,
    NotFound,
    /// An agent's connection asked for something only the person may do.
    Forbidden,
    Io,
    Busy,
    Internal,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BadRequest => "bad_request",
            Self::UnknownOp => "unknown_op",
            Self::NotReady => "not_ready",
            Self::Cancelled => "cancelled",
            Self::NotFound => "not_found",
            Self::Forbidden => "forbidden",
            Self::Io => "io",
            Self::Busy => "busy",
            Self::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: u64,
    pub op: String,
    /// Every other field of the request object.
    pub params: Map<String, Value>,
}

/// Parses one request line. On failure returns the id (if one could be read) and the error.
pub fn parse_request(line: &str) -> Result<Request, (Option<u64>, String)> {
    let value: Value = serde_json::from_str(line).map_err(|e| (None, format!("not JSON: {e}")))?;
    let Value::Object(mut map) = value else {
        return Err((None, "a request must be a JSON object".into()));
    };
    let id = match map.remove("id") {
        Some(Value::Number(n)) => n.as_u64().filter(|&n| n > 0),
        _ => None,
    };
    let Some(id) = id else {
        return Err((None, "\"id\" must be a positive integer".into()));
    };
    let op = match map.remove("op") {
        Some(Value::String(op)) if !op.is_empty() => op,
        _ => return Err((Some(id), "\"op\" must be a non-empty string".into())),
    };
    Ok(Request {
        id,
        op,
        params: map,
    })
}

/// `{"id":…, "ok":true, …result}`; `result` must be an object (or null for an empty result).
pub fn ok(id: u64, result: Value) -> Value {
    let mut map = match result {
        Value::Object(m) => m,
        Value::Null => Map::new(),
        other => {
            let mut m = Map::new();
            m.insert("result".into(), other);
            m
        }
    };
    map.insert("id".into(), json!(id));
    map.insert("ok".into(), json!(true));
    Value::Object(map)
}

pub fn err(id: Option<u64>, code: Code, message: impl Into<String>) -> Value {
    let mut v = json!({"ok": false, "error": {"code": code.as_str(), "message": message.into()}});
    if let Some(id) = id {
        v["id"] = json!(id);
    }
    v
}

/// As [`err`], with a `reason` from the closed list of reasons a code can carry (`needs_laptop`, `asleep`, `rate_limited`, …).
pub fn err_reason(id: Option<u64>, code: Code, message: impl Into<String>, reason: &str) -> Value {
    let mut v = err(id, code, message);
    v["error"]["reason"] = json!(reason);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_parse_and_keep_their_params() {
        let r = parse_request(r#"{"id":3,"op":"status","x":1,"future_field":true}"#).unwrap();
        assert_eq!((r.id, r.op.as_str()), (3, "status"));
        assert_eq!(r.params["x"], json!(1));
        assert!(r.params.contains_key("future_field"));
    }

    #[test]
    fn bad_requests_say_why_and_keep_the_id_when_known() {
        assert_eq!(parse_request("nope").unwrap_err().0, None);
        assert_eq!(parse_request("[1]").unwrap_err().0, None);
        assert_eq!(parse_request(r#"{"op":"x"}"#).unwrap_err().0, None);
        assert_eq!(parse_request(r#"{"id":0,"op":"x"}"#).unwrap_err().0, None);
        assert_eq!(parse_request(r#"{"id":7}"#).unwrap_err().0, Some(7));
        assert_eq!(parse_request(r#"{"id":7,"op":""}"#).unwrap_err().0, Some(7));
    }

    #[test]
    fn envelopes_have_the_documented_shape() {
        assert_eq!(ok(1, json!({"a":2})), json!({"id":1,"ok":true,"a":2}));
        assert_eq!(ok(1, Value::Null), json!({"id":1,"ok":true}));
        assert_eq!(
            err(Some(2), Code::UnknownOp, "no such op"),
            json!({"id":2,"ok":false,"error":{"code":"unknown_op","message":"no such op"}})
        );
    }
}
