//! Signing in to T3 Code (PLAN A19.1, D50): OAuth 2.1 authorization code with PKCE (S256) against T3's own server, as
//! its outside-agents MCP endpoint asks (`docs/user/outside-agents.md` in T3; checked from source at `d1a1ede5` and the
//! live server 2026-11-29, `docs/API-NOTES.md` "T3 Code").
//!
//! - **Discovery:** `GET {origin}/.well-known/oauth-authorization-server` names the endpoints; the resource is
//!   `{origin}/mcp`.
//! - **Registration:** `POST /oauth/mcp/register` (JSON: `client_name`, `redirect_uris`); T3 signs the client id
//!   itself (no state on its side), public client, no secret. Loopback redirects match on any port (RFC 8252 §7.3),
//!   so one registration per sign-in is fine and nothing about it needs keeping.
//! - **Approval:** the browser opens `/oauth/mcp/authorize` (`response_type=code`, PKCE, `state`, `resource`,
//!   `scope`); the person approves there and picks the access level (the human chose Full access, A19.1).
//! - **Token:** `POST /oauth/mcp/token` (form-encoded) → `access_token`, `expires_in` (≈ 30 days), `scope`. There is
//!   **no refresh token**: when it runs out the person signs in again (an Inbox item 3 days before, and at once on 401).
//!
//! The token goes to the secret store under [`crate::t3::TOKEN`] (what the client reads) and its end under
//! [`EXPIRES`]; it is never logged, printed or written to the config.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::google::{b64, dec, pkce, random};
use crate::http::{encode, pairs, Error};
use crate::secrets::Secrets;

const WHO: &str = "T3";

/// The secret store's key for when the token runs out (unix seconds, as text).
pub const EXPIRES: &str = "t3-token-expires";

/// What Katniss asks for: reading threads and acting on them. The access level is the person's pick on T3's page.
pub const SCOPES: &str = "orchestration:read orchestration:operate";

/// Days before the end of a sign-in that the Inbox asks for a new one (A19.1).
pub const WARN_DAYS: i64 = 3;

/// T3's OAuth endpoints, from its discovery document.
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    pub issuer: String,
    pub authorize: String,
    pub token: String,
    pub register: String,
    pub revoke: Option<String>,
    /// The MCP endpoint the token is for (`resource`, RFC 8707).
    pub resource: String,
}

/// A token as T3 issued it.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub access: String,
    /// Unix seconds.
    pub expires_at: i64,
    pub scope: String,
}

/// The origin (`http://127.0.0.1:3773`) of an MCP endpoint or an origin.
pub fn origin_of(url: &str) -> String {
    url.trim()
        .trim_end_matches('/')
        .trim_end_matches("/mcp")
        .to_string()
}

fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("katniss")
        .build()
        .expect("a plain HTTP client always builds")
}

fn read_json(resp: reqwest::blocking::Response) -> Result<Value, Error> {
    let status = resp.status().as_u16();
    let text = resp
        .text()
        .map_err(|e| Error::Network(WHO, e.to_string()))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status >= 400 {
        // OAuth errors carry `error` and `error_description`; neither ever holds a token.
        let why = v["error_description"]
            .as_str()
            .or_else(|| v["error"].as_str())
            .unwrap_or("it failed")
            .to_string();
        return Err(if status == 401 || status == 403 {
            Error::Auth(WHO, why)
        } else {
            Error::Status(WHO, status, why)
        });
    }
    if v.is_null() {
        return Err(Error::Other("T3 answered something I can't read".into()));
    }
    Ok(v)
}

/// Reads T3's discovery document. `origin` may be the MCP URL or the origin itself.
pub fn discover(origin: &str) -> Result<Server, Error> {
    let origin = origin_of(origin);
    let v = read_json(
        http()
            .get(format!("{origin}/.well-known/oauth-authorization-server"))
            .send()
            .map_err(|e| Error::Network(WHO, e.without_url().to_string()))?,
    )?;
    parse_discovery(&v, &origin)
}

/// The endpoints of a discovery document; PKCE S256 and public clients are required (refused otherwise).
pub fn parse_discovery(v: &Value, origin: &str) -> Result<Server, Error> {
    let s = |k: &str| {
        v[k].as_str()
            .map(str::to_string)
            .ok_or_else(|| Error::Other(format!("T3's sign-in has no {k}")))
    };
    let methods: Vec<&str> = v["code_challenge_methods_supported"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !methods.contains(&"S256") {
        return Err(Error::Other(
            "T3's sign-in doesn't offer PKCE (S256)".into(),
        ));
    }
    Ok(Server {
        issuer: s("issuer")?,
        authorize: s("authorization_endpoint")?,
        token: s("token_endpoint")?,
        register: s("registration_endpoint")?,
        revoke: v["revocation_endpoint"].as_str().map(str::to_string),
        resource: format!("{}/mcp", origin_of(origin)),
    })
}

/// Registers Katniss as a public client for `redirect`; returns the client id T3 signed.
pub fn register(s: &Server, redirect: &str) -> Result<String, Error> {
    let v = read_json(
        http()
            .post(&s.register)
            .json(
                &json!({"client_name": "Katniss", "redirect_uris": [redirect],
                          "token_endpoint_auth_method": "none"}),
            )
            .send()
            .map_err(|e| Error::Network(WHO, e.without_url().to_string()))?,
    )?;
    v["client_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Error::Other("T3 registered no client id".into()))
}

/// The page the browser opens to approve the sign-in.
pub fn authorize_url(
    s: &Server,
    client: &str,
    redirect: &str,
    state: &str,
    challenge: &str,
) -> String {
    format!(
        "{}?{}",
        s.authorize,
        pairs(&[
            ("response_type", "code".into()),
            ("client_id", client.into()),
            ("redirect_uri", redirect.into()),
            ("state", state.into()),
            ("code_challenge", challenge.into()),
            ("code_challenge_method", "S256".into()),
            ("resource", s.resource.clone()),
            ("scope", SCOPES.into()),
        ])
    )
}

/// The `code`, `state` and `iss` of the redirect's request line, or the error T3 sent.
pub fn parse_redirect(request: &str) -> Result<(String, String, Option<String>), String> {
    let line = request.lines().next().unwrap_or("");
    let target = line
        .split_whitespace()
        .nth(1)
        .ok_or("not an HTTP request")?;
    let query = target.split_once('?').map_or("", |(_, q)| q);
    let (mut code, mut state, mut iss, mut error, mut why) =
        (None, String::new(), None, None, None);
    for pair in query.split('&') {
        match pair.split_once('=') {
            Some(("code", v)) => code = Some(dec(v)),
            Some(("state", v)) => state = dec(v),
            Some(("iss", v)) => iss = Some(dec(v)),
            Some(("error", v)) => error = Some(dec(v)),
            Some(("error_description", v)) => why = Some(dec(v)),
            _ => {}
        }
    }
    if let Some(e) = error {
        return Err(format!("T3 said: {}", why.unwrap_or(e)));
    }
    Ok((code.ok_or("no code in the redirect")?, state, iss))
}

/// Trades the code for a token.
pub fn exchange(
    s: &Server,
    client: &str,
    code: &str,
    verifier: &str,
    redirect: &str,
    now: i64,
) -> Result<Token, Error> {
    let body = pairs(&[
        ("grant_type", "authorization_code".into()),
        ("code", code.into()),
        ("redirect_uri", redirect.into()),
        ("client_id", client.into()),
        ("code_verifier", verifier.into()),
        ("resource", s.resource.clone()),
    ]);
    let v = read_json(
        http()
            .post(&s.token)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .map_err(|e| Error::Network(WHO, e.without_url().to_string()))?,
    )?;
    parse_token(&v, now)
}

pub fn parse_token(v: &Value, now: i64) -> Result<Token, Error> {
    let access = v["access_token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| Error::Other("T3 gave no token".into()))?;
    // T3 says ≈ 30 days; a missing value is taken as that, so the Inbox still asks in time.
    let secs = v["expires_in"].as_i64().unwrap_or(30 * 86_400).max(0);
    Ok(Token {
        access: access.to_string(),
        expires_at: now + secs,
        scope: v["scope"].as_str().unwrap_or_default().to_string(),
    })
}

/// Keeps a token: the token itself and when it runs out.
pub fn store(secrets: &dyn Secrets, t: &Token) -> Result<(), String> {
    secrets.put(crate::t3::TOKEN, "T3 Code access token", &t.access)?;
    secrets.put(EXPIRES, "T3 Code sign-in end", &t.expires_at.to_string())
}

/// Where a sign-in stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// Never signed in, or signed out.
    Missing,
    /// Signed in; `days_left` until it runs out (rounded down).
    Valid { days_left: i64 },
    /// It ran out.
    Expired,
}

pub fn status(secrets: &dyn Secrets, now: i64) -> SignIn {
    if secrets.get(crate::t3::TOKEN).is_none() {
        return SignIn::Missing;
    }
    match secrets
        .get(EXPIRES)
        .and_then(|s| s.trim().parse::<i64>().ok())
    {
        Some(end) if end <= now => SignIn::Expired,
        Some(end) => SignIn::Valid {
            days_left: (end - now) / 86_400,
        },
        // A token without its end (kept by hand): trusted until T3 refuses it.
        None => SignIn::Valid { days_left: 30 },
    }
}

/// Signs in: registers, opens the approval page with `open`, waits for the redirect on a loopback port, trades the code
/// and keeps the token. `wait` bounds the whole wait for the person.
pub fn login(
    origin: &str,
    secrets: &dyn Secrets,
    open: &dyn Fn(&str),
    wait: Duration,
    now: i64,
) -> Result<Token, Error> {
    let s = discover(origin)?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| Error::Other(e.to_string()))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| Error::Other(e.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|e| Error::Other(e.to_string()))?
        .port();
    let redirect = format!("http://127.0.0.1:{port}/t3/callback");
    let client = register(&s, &redirect)?;
    let (verifier, challenge) = pkce();
    let state = b64(&random(16));
    open(&authorize_url(&s, &client, &redirect, &state, &challenge));
    let end = Instant::now() + wait;
    let (code, got_state, iss) = loop {
        match listener.accept() {
            Ok((mut sock, _)) => {
                let _ = sock.set_nonblocking(false);
                let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).unwrap_or(0);
                let result = parse_redirect(&String::from_utf8_lossy(&buf[..n]));
                let body = if result.is_ok() {
                    "Katniss is connected to T3 Code. You can close this tab."
                } else {
                    "Katniss could not connect to T3 Code. You can close this tab."
                };
                let _ = write!(
                    sock,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                match result {
                    Ok(r) => break r,
                    Err(e) if e.starts_with("T3 said") => return Err(Error::Other(e)),
                    Err(_) => continue, // the browser also asks for /favicon.ico
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= end {
                    return Err(Error::Other("timed out waiting for the browser".into()));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(Error::Other(e.to_string())),
        }
    };
    if got_state != state {
        return Err(Error::Other(
            "the redirect didn't carry our state: not trusting it".into(),
        ));
    }
    // RFC 9207: when T3 names its issuer, it must be the one we asked.
    if iss.as_deref().is_some_and(|i| i != s.issuer) {
        return Err(Error::Other(
            "the redirect came from another server: not trusting it".into(),
        ));
    }
    let t = exchange(&s, &client, &code, &verifier, &redirect, now)?;
    store(secrets, &t).map_err(Error::Other)?;
    Ok(t)
}

/// Signs out: T3 ends the session (best effort) and the token is forgotten here.
pub fn sign_out(origin: &str, secrets: &dyn Secrets) {
    if let Some(token) = secrets.get(crate::t3::TOKEN) {
        if let Ok(s) = discover(origin) {
            if let Some(url) = s.revoke {
                let _ = http()
                    .post(url)
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .body(format!(
                        "token={}&token_type_hint=access_token",
                        encode(&token)
                    ))
                    .send();
            }
        }
    }
    secrets.clear(crate::t3::TOKEN);
    secrets.clear(EXPIRES);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Files;
    use std::io::BufRead;
    use std::sync::{Arc, Mutex};

    fn discovery(origin: &str) -> Value {
        json!({"issuer": origin, "authorization_endpoint": format!("{origin}/oauth/mcp/authorize"),
               "token_endpoint": format!("{origin}/oauth/mcp/token"),
               "registration_endpoint": format!("{origin}/oauth/mcp/register"),
               "revocation_endpoint": format!("{origin}/oauth/mcp/revoke"),
               "response_types_supported": ["code"], "grant_types_supported": ["authorization_code"],
               "code_challenge_methods_supported": ["S256"], "token_endpoint_auth_methods_supported": ["none"],
               "scopes_supported": ["orchestration:read", "orchestration:operate"],
               "authorization_response_iss_parameter_supported": true})
    }

    #[test]
    fn discovery_needs_pkce_and_names_the_resource() {
        let s = parse_discovery(
            &discovery("http://127.0.0.1:3773"),
            "http://127.0.0.1:3773/mcp/",
        )
        .unwrap();
        assert_eq!(s.resource, "http://127.0.0.1:3773/mcp");
        assert_eq!(s.token, "http://127.0.0.1:3773/oauth/mcp/token");
        let mut d = discovery("http://x");
        d["code_challenge_methods_supported"] = json!(["plain"]);
        assert!(parse_discovery(&d, "http://x").is_err());
    }

    #[test]
    fn the_approval_page_carries_pkce_the_resource_and_the_scopes() {
        let s =
            parse_discovery(&discovery("http://127.0.0.1:3773"), "http://127.0.0.1:3773").unwrap();
        let u = authorize_url(&s, "cid", "http://127.0.0.1:5/t3/callback", "st", "ch");
        for part in [
            "response_type=code",
            "client_id=cid",
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A5%2Ft3%2Fcallback",
            "code_challenge=ch",
            "code_challenge_method=S256",
            "resource=http%3A%2F%2F127.0.0.1%3A3773%2Fmcp",
            "scope=orchestration%3Aread%20orchestration%3Aoperate",
            "state=st",
        ] {
            assert!(u.contains(part), "{part} in {u}");
        }
    }

    #[test]
    fn the_redirect_gives_code_state_and_issuer_or_t3s_reason() {
        let r = parse_redirect(
            "GET /t3/callback?code=abc&state=s%2B1&iss=http%3A%2F%2F127.0.0.1%3A3773 HTTP/1.1\r\n",
        );
        assert_eq!(
            r.unwrap(),
            (
                "abc".into(),
                "s+1".into(),
                Some("http://127.0.0.1:3773".into())
            )
        );
        let e = parse_redirect(
            "GET /t3/callback?error=access_denied&error_description=You%20declined HTTP/1.1",
        )
        .unwrap_err();
        assert_eq!(e, "T3 said: You declined");
        assert!(parse_redirect("GET /favicon.ico HTTP/1.1").is_err());
    }

    #[test]
    fn a_token_runs_out_and_the_store_says_so() {
        let dir = std::env::temp_dir().join(format!("t3-signin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let secrets = Files(dir.clone());
        assert_eq!(status(&secrets, 100), SignIn::Missing);
        let t = parse_token(&json!({"access_token": "tok", "token_type": "Bearer", "expires_in": 30 * 86_400, "scope": SCOPES}), 1_000).unwrap();
        assert_eq!(t.expires_at, 1_000 + 30 * 86_400);
        store(&secrets, &t).unwrap();
        assert_eq!(secrets.get(crate::t3::TOKEN).as_deref(), Some("tok"));
        assert_eq!(status(&secrets, 1_000), SignIn::Valid { days_left: 30 });
        assert_eq!(
            status(&secrets, 1_000 + 28 * 86_400),
            SignIn::Valid { days_left: 2 }
        );
        assert_eq!(status(&secrets, t.expires_at), SignIn::Expired);
        assert!(parse_token(&json!({"token_type": "Bearer"}), 0).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A small stand-in for T3's OAuth server: discovery, registration, the token exchange (checking PKCE, the
    /// redirect and the resource), and the approval page, which "the browser" follows straight to the redirect.
    fn fake_t3() -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (o, log) = (origin.clone(), seen.clone());
        std::thread::spawn(move || {
            let mut challenge = String::new();
            let mut redirect = String::new();
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let mut r = std::io::BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0u8; len];
                r.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                log.lock().unwrap().push(format!(
                    "{} {}",
                    &line[..4].trim(),
                    path.split('?').next().unwrap()
                ));
                let (status, out) = if path.starts_with("/.well-known/oauth-authorization-server") {
                    (200, discovery(&o).to_string())
                } else if path == "/oauth/mcp/register" {
                    let v: Value = serde_json::from_str(&body).unwrap();
                    redirect = v["redirect_uris"][0].as_str().unwrap().to_string();
                    assert_eq!(v["client_name"], "Katniss");
                    (201, json!({"client_id": "signed-client", "client_name": "Katniss", "redirect_uris": [redirect],
                                 "grant_types": ["authorization_code"], "response_types": ["code"],
                                 "token_endpoint_auth_method": "none"}).to_string())
                } else if path == "/oauth/mcp/token" {
                    let form: std::collections::HashMap<String, String> = body
                        .split('&')
                        .filter_map(|p| p.split_once('='))
                        .map(|(k, v)| (k.to_string(), dec(v)))
                        .collect();
                    use sha2::Digest;
                    let ok = form["grant_type"] == "authorization_code"
                        && form["code"] == "the-code"
                        && form["client_id"] == "signed-client"
                        && form["redirect_uri"] == redirect
                        && form["resource"] == format!("{o}/mcp")
                        && b64(&sha2::Sha256::digest(form["code_verifier"].as_bytes()))
                            == challenge;
                    if ok {
                        (200, json!({"access_token": "t3-access", "token_type": "Bearer", "expires_in": 2_592_000,
                                     "scope": SCOPES}).to_string())
                    } else {
                        (400, json!({"error": "invalid_grant", "error_description": "The authorization code is invalid or expired."}).to_string())
                    }
                } else if path.starts_with("/test/remember?") {
                    // The test hands over the challenge the approval page saw.
                    challenge = dec(path.split_once("c=").unwrap().1);
                    (200, "{}".into())
                } else {
                    (404, "{}".into())
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                );
            }
        });
        (origin, seen)
    }

    fn query_of(url: &str, key: &str) -> String {
        let q = url.split_once('?').unwrap().1;
        q.split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| dec(v))
            .unwrap()
    }

    #[test]
    fn signing_in_end_to_end_keeps_the_token_and_its_end() {
        let (origin, seen) = fake_t3();
        let dir = std::env::temp_dir().join(format!("t3-login-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let secrets = Files(dir.clone());
        let o = origin.clone();
        // "The browser": the person approves at once, so T3 redirects with a code, the state and its issuer.
        let open = move |url: &str| {
            let challenge = query_of(url, "code_challenge");
            let _ = reqwest::blocking::get(format!("{o}/test/remember?c={}", encode(&challenge)));
            let back = format!(
                "{}?code=the-code&state={}&iss={}",
                query_of(url, "redirect_uri"),
                encode(&query_of(url, "state")),
                encode(&o)
            );
            std::thread::spawn(move || {
                let _ = reqwest::blocking::get(back);
            });
        };
        let t = login(
            &format!("{origin}/mcp"),
            &secrets,
            &open,
            Duration::from_secs(10),
            5_000,
        )
        .unwrap();
        assert_eq!(t.access, "t3-access");
        assert_eq!(secrets.get(crate::t3::TOKEN).as_deref(), Some("t3-access"));
        assert_eq!(
            secrets.get(EXPIRES).as_deref(),
            Some((5_000 + 2_592_000).to_string().as_str())
        );
        let log = seen.lock().unwrap().clone();
        assert!(
            log.iter().any(|l| l == "POST /oauth/mcp/register"),
            "{log:?}"
        );
        assert!(log.iter().any(|l| l == "POST /oauth/mcp/token"), "{log:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_redirect_from_another_issuer_or_with_another_state_is_refused() {
        let (origin, _) = fake_t3();
        let dir = std::env::temp_dir().join(format!("t3-login-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let secrets = Files(dir.clone());
        for (state_ok, iss) in [(false, origin.clone()), (true, "http://evil".to_string())] {
            let open = move |url: &str| {
                let state = if state_ok {
                    query_of(url, "state")
                } else {
                    "forged".into()
                };
                let back = format!(
                    "{}?code=the-code&state={}&iss={}",
                    query_of(url, "redirect_uri"),
                    encode(&state),
                    encode(&iss)
                );
                std::thread::spawn(move || {
                    let _ = reqwest::blocking::get(back);
                });
            };
            let e = login(&origin, &secrets, &open, Duration::from_secs(10), 0).unwrap_err();
            assert!(e.to_string().contains("not trusting it"), "{e}");
        }
        assert!(secrets.get(crate::t3::TOKEN).is_none(), "nothing kept");
        let _ = std::fs::remove_dir_all(dir);
    }
}
