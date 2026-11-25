//! Google Calendar, read only (PLAN A6.10). A desktop OAuth client (the one `~/.config/almanac/google_client.json`
//! holds; a copy of Meetnotes' client file) signs in once through the browser with a loopback redirect and PKCE;
//! the refresh token lives in the keyring (`secret-tool`, libsecret) or, without it, a 0600 file. Events of
//! today and tomorrow are kept in `calendar_events` and a meeting that starts inside one takes its title.
//!
//! Endpoints come from the client file (`auth_uri`, `token_uri`) and `ALMANAC_GOOGLE_API` (tests point it at a fake).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const SCOPE: &str = "https://www.googleapis.com/auth/calendar.readonly";
const KEYRING_ATTR: (&str, &str) = ("service", "almanac-google-calendar");
const DEFAULT_API: &str = "https://www.googleapis.com/calendar/v3";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    pub secret: String,
    pub auth_uri: String,
    pub token_uri: String,
}

/// A client file as Google gives it: `{"installed": {client_id, client_secret, auth_uri, token_uri}}`.
pub fn parse_client(text: &str) -> Result<Client, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("client file: {e}"))?;
    let b = v.get("installed").or_else(|| v.get("web")).unwrap_or(&v);
    let get = |k: &str| b[k].as_str().map(str::to_string);
    Ok(Client {
        id: get("client_id").ok_or("client file has no client_id")?,
        secret: get("client_secret").ok_or("client file has no client_secret")?,
        auth_uri: get("auth_uri")
            .unwrap_or_else(|| "https://accounts.google.com/o/oauth2/v2/auth".into()),
        token_uri: get("token_uri").unwrap_or_else(|| "https://oauth2.googleapis.com/token".into()),
    })
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn random(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    }
    buf
}

/// `(verifier, challenge)` of a PKCE pair (S256).
pub fn pkce() -> (String, String) {
    let verifier = b64(&random(48));
    let challenge = b64(&Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                o.push(b as char)
            }
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn auth_url(c: &Client, redirect: &str, state: &str, challenge: &str) -> String {
    format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent",
        c.auth_uri,
        enc(&c.id),
        enc(redirect),
        enc(SCOPE),
        enc(state),
        enc(challenge)
    )
}

/// The `code` and `state` of the request line of the redirect (`GET /?code=…&state=… HTTP/1.1`), or the error Google sent.
pub fn parse_redirect(request: &str) -> Result<(String, String), String> {
    let line = request.lines().next().unwrap_or("");
    let target = line
        .split_whitespace()
        .nth(1)
        .ok_or("not an HTTP request")?;
    let query = target.split_once('?').map_or("", |(_, q)| q);
    let mut code = None;
    let mut state = String::new();
    let mut error = None;
    for pair in query.split('&') {
        match pair.split_once('=') {
            Some(("code", v)) => code = Some(dec(v)),
            Some(("state", v)) => state = dec(v),
            Some(("error", v)) => error = Some(dec(v)),
            _ => {}
        }
    }
    if let Some(e) = error {
        return Err(format!("Google said: {e}"));
    }
    Ok((code.ok_or("no code in the redirect")?, state))
}

// ---- where the refresh token lives

pub trait Vault {
    fn load(&self) -> Option<String>;
    fn save(&self, token: &str) -> Result<(), String>;
    fn clear(&self);
}

/// The keyring through `secret-tool` (libsecret).
pub struct Keyring;

impl Vault for Keyring {
    fn load(&self) -> Option<String> {
        let o = Command::new("secret-tool")
            .args(["lookup", KEYRING_ATTR.0, KEYRING_ATTR.1])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
        (o.status.success() && !t.is_empty()).then_some(t)
    }

    fn save(&self, token: &str) -> Result<(), String> {
        let mut c = Command::new("secret-tool")
            .args([
                "store",
                "--label",
                "Almanac: Google Calendar",
                KEYRING_ATTR.0,
                KEYRING_ATTR.1,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("secret-tool: {e}"))?;
        c.stdin
            .take()
            .ok_or("secret-tool has no stdin")?
            .write_all(token.as_bytes())
            .map_err(|e| e.to_string())?;
        let out = c.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "secret-tool: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    fn clear(&self) {
        let _ = Command::new("secret-tool")
            .args(["clear", KEYRING_ATTR.0, KEYRING_ATTR.1])
            .stdin(Stdio::null())
            .status();
    }
}

/// A 0600 file, for a machine without a keyring (and for tests).
pub struct FileVault(pub PathBuf);

impl Vault for FileVault {
    fn load(&self) -> Option<String> {
        std::fs::read_to_string(&self.0)
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
    }

    fn save(&self, token: &str) -> Result<(), String> {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&self.0)
            .map_err(|e| format!("{}: {e}", self.0.display()))?;
        f.write_all(token.as_bytes()).map_err(|e| e.to_string())
    }

    fn clear(&self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// ---- the flow

/// `a=1&b=2` with every value percent-encoded.
fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn post_form(url: &str, pairs: &[(&str, &str)]) -> Result<Value, String> {
    http()?
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form(pairs))
        .send()
        .map_err(|e| e.to_string())?
        .json()
        .map_err(|e| e.to_string())
}

fn http() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

/// Signs in: opens the browser (`open` gets the URL), waits for the redirect on a loopback port, trades the code for
/// tokens and stores the refresh token. Returns the account's address when Google tells it.
pub fn login(
    c: &Client,
    vault: &dyn Vault,
    open: &dyn Fn(&str),
    wait: Duration,
) -> Result<(), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/");
    let (verifier, challenge) = pkce();
    let state = b64(&random(16));
    open(&auth_url(c, &redirect, &state, &challenge));
    let end = Instant::now() + wait;
    let (code, got_state) = loop {
        match listener.accept() {
            Ok((mut s, _)) => {
                let _ = s.set_nonblocking(false);
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let result = parse_redirect(&req);
                let body = if result.is_ok() {
                    "Almanac is connected to your calendar. You can close this tab."
                } else {
                    "Almanac could not connect to your calendar. You can close this tab."
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                match result {
                    Ok(r) => break r,
                    // A browser asks for /favicon.ico too: keep waiting for the real redirect.
                    Err(e) if e.starts_with("Google said") => return Err(e),
                    Err(_) => continue,
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= end {
                    return Err("timed out waiting for the browser".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    if got_state != state {
        return Err("the redirect didn't carry our state: not trusting it".into());
    }
    let r = post_form(
        &c.token_uri,
        &[
            ("client_id", c.id.as_str()),
            ("client_secret", c.secret.as_str()),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect.as_str()),
        ],
    )?;
    let refresh = r["refresh_token"].as_str().ok_or_else(|| {
        format!(
            "Google gave no refresh token: {}",
            r["error_description"].as_str().unwrap_or("?")
        )
    })?;
    vault.save(refresh)
}

/// A short-lived access token from the stored refresh token.
pub fn access_token(c: &Client, vault: &dyn Vault) -> Result<String, String> {
    let refresh = vault
        .load()
        .ok_or("not signed in: run `almanac calendar login`")?;
    let r = post_form(
        &c.token_uri,
        &[
            ("client_id", c.id.as_str()),
            ("client_secret", c.secret.as_str()),
            ("refresh_token", refresh.as_str()),
            ("grant_type", "refresh_token"),
        ],
    )?;
    r["access_token"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "the token was refused ({}): sign in again with `almanac calendar login`",
                r["error"].as_str().unwrap_or("?")
            )
        })
}

// ---- events

#[derive(Debug, Clone, PartialEq)]
pub struct Guest {
    pub name: Option<String>,
    pub email: Option<String>,
    pub me: bool,
    pub response: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub guests: Vec<Guest>,
    pub link: Option<String>,
}

fn time_of(v: &Value) -> Option<i64> {
    // `date` (all-day) has no `dateTime`: not a meeting.
    DateTime::parse_from_rfc3339(v["dateTime"].as_str()?)
        .ok()
        .map(|t| t.timestamp())
}

/// Events from an `events.list` answer. All-day events, cancelled ones and ones the person declined are left out.
pub fn parse_events(v: &Value) -> Vec<Event> {
    v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["status"] != "cancelled")
        .filter_map(|e| {
            let (start, end) = (time_of(&e["start"])?, time_of(&e["end"])?);
            let guests: Vec<Guest> = e["attendees"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| Guest {
                    name: a["displayName"].as_str().map(str::to_string),
                    email: a["email"].as_str().map(str::to_string),
                    me: a["self"] == json!(true),
                    response: a["responseStatus"].as_str().map(str::to_string),
                })
                .collect();
            if guests
                .iter()
                .any(|g| g.me && g.response.as_deref() == Some("declined"))
            {
                return None;
            }
            Some(Event {
                id: e["id"].as_str()?.to_string(),
                title: e["summary"].as_str().unwrap_or("(no title)").to_string(),
                start,
                end,
                guests,
                link: e["hangoutLink"]
                    .as_str()
                    .or(e["htmlLink"].as_str())
                    .map(str::to_string),
            })
        })
        .collect()
}

pub fn fetch_events(token: &str, from: i64, to: i64) -> Result<Vec<Event>, String> {
    let base = std::env::var("ALMANAC_GOOGLE_API").unwrap_or_else(|_| DEFAULT_API.into());
    let iso = |t: i64| {
        DateTime::<Utc>::from_timestamp(t, 0)
            .unwrap_or_default()
            .to_rfc3339()
    };
    let query = form(&[
        ("timeMin", &iso(from)),
        ("timeMax", &iso(to)),
        ("singleEvents", "true"),
        ("orderBy", "startTime"),
        ("maxResults", "60"),
    ]);
    let r = http()?
        .get(format!("{base}/calendars/primary/events?{query}"))
        .bearer_auth(token)
        .send()
        .map_err(|e| e.to_string())?;
    let status = r.status();
    let body: Value = r.json().map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!(
            "calendar answered {status}: {}",
            body["error"]["message"].as_str().unwrap_or("?")
        ));
    }
    Ok(parse_events(&body))
}

/// Replaces the stored events between `from` and `to` with `events` (so a deleted or moved event goes away).
pub fn store(
    conn: &Connection,
    events: &[Event],
    from: i64,
    to: i64,
    now: i64,
) -> rusqlite::Result<usize> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM calendar_events WHERE start_at >= ?1 AND start_at < ?2",
        params![from, to],
    )?;
    for e in events {
        let guests: Vec<Value> = e
            .guests
            .iter()
            .map(
                |g| json!({"name": g.name, "email": g.email, "self": g.me, "response": g.response}),
            )
            .collect();
        tx.execute(
            "INSERT OR REPLACE INTO calendar_events(id, title, start_at, end_at, attendees, link, updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![e.id, e.title, e.start, e.end, serde_json::to_string(&guests).unwrap_or_default(), e.link, now],
        )?;
    }
    tx.commit()?;
    Ok(events.len())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub id: String,
    pub title: String,
    pub start: i64,
    /// Display names of the guests other than the person (never email addresses, never guessed).
    pub guests: Vec<String>,
}

/// The event a meeting that starts at `at` belongs to: one running now, or about to start / just ended (±10 min);
/// the one that starts nearest to `at`.
pub fn matching(conn: &Connection, at: i64) -> rusqlite::Result<Option<Match>> {
    let mut s = conn.prepare(
        "SELECT id, title, start_at, attendees FROM calendar_events
         WHERE start_at - 600 <= ?1 AND end_at + 600 >= ?1 ORDER BY abs(start_at - ?1) LIMIT 1",
    )?;
    let mut rows = s.query([at])?;
    let Some(r) = rows.next()? else {
        return Ok(None);
    };
    let attendees: Option<String> = r.get(3)?;
    let guests: Vec<Value> = attendees
        .and_then(|a| serde_json::from_str(&a).ok())
        .unwrap_or_default();
    Ok(Some(Match {
        id: r.get(0)?,
        title: r.get(1)?,
        start: r.get(2)?,
        guests: guests
            .iter()
            .filter(|g| g["self"] != json!(true))
            .filter_map(|g| g["name"].as_str().map(str::to_string))
            .collect(),
    }))
}

pub fn client_file(config_dir: &Path) -> PathBuf {
    config_dir.join("google_client.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    const CLIENT: &str = r#"{"installed":{"client_id":"cid","client_secret":"sec","auth_uri":"http://127.0.0.1:1/auth","token_uri":"TOKEN"}}"#;

    /// A fake Google: answers each request with the next canned JSON body; remembers the request lines and bodies.
    struct Fake {
        addr: String,
        seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    fn fake(bodies: Vec<&'static str>) -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let s2 = seen.clone();
        std::thread::spawn(move || {
            for body in bodies {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let mut len = 0;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut b = vec![0u8; len];
                r.read_exact(&mut b).unwrap();
                s2.lock().unwrap().push(format!(
                    "{} || {}",
                    first.trim(),
                    String::from_utf8_lossy(&b)
                ));
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        Fake { addr, seen }
    }

    fn client(token_uri: &str) -> Client {
        parse_client(&CLIENT.replace("TOKEN", &format!("{token_uri}/token"))).unwrap()
    }

    #[test]
    fn the_client_file_and_the_pkce_pair_are_read_and_made_properly() {
        let c = parse_client(CLIENT).unwrap();
        assert_eq!((c.id.as_str(), c.secret.as_str()), ("cid", "sec"));
        assert!(parse_client("{}").is_err() && parse_client("nope").is_err());
        let (v, ch) = pkce();
        assert!(v.len() >= 43 && ch.len() == 43, "{v} {ch}");
        assert_eq!(ch, b64(&Sha256::digest(v.as_bytes())));
        assert_ne!(pkce().0, v);
        let u = auth_url(&c, "http://127.0.0.1:9/", "st", &ch);
        for want in [
            "client_id=cid",
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A9%2F",
            "code_challenge_method=S256",
            "access_type=offline",
            "calendar.readonly",
        ] {
            assert!(u.contains(want), "{want} in {u}");
        }
    }

    #[test]
    fn the_redirect_gives_a_code_or_the_reason_it_failed() {
        assert_eq!(
            parse_redirect("GET /?code=4%2F0abc&state=xyz HTTP/1.1\r\nHost: x\r\n").unwrap(),
            ("4/0abc".into(), "xyz".into())
        );
        assert!(parse_redirect("GET /?error=access_denied&state=x HTTP/1.1")
            .unwrap_err()
            .contains("access_denied"));
        assert!(parse_redirect("GET /favicon.ico HTTP/1.1").is_err());
        assert!(parse_redirect("").is_err());
    }

    #[test]
    fn signing_in_trades_the_code_for_a_refresh_token_and_refreshing_gives_an_access_token() {
        let g = fake(vec![
            r#"{"refresh_token":"R1","access_token":"A0"}"#,
            r#"{"access_token":"A1","expires_in":3599}"#,
        ]);
        let c = client(&g.addr);
        let path = std::env::temp_dir().join(format!("almanac-gvault-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let vault = FileVault(path.clone());
        // The "browser" is a thread that follows the redirect with a code and the state it was given.
        let open = |url: &str| {
            let q = url.split_once('?').unwrap().1;
            let get = |k: &str| {
                q.split('&')
                    .find_map(|p| p.strip_prefix(&format!("{k}=")))
                    .map(dec)
                    .unwrap()
            };
            let (redirect, state) = (get("redirect_uri"), get("state"));
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                let host = redirect
                    .trim_start_matches("http://")
                    .trim_end_matches('/')
                    .to_string();
                let mut s = std::net::TcpStream::connect(host).unwrap();
                write!(
                    s,
                    "GET /?code=CODE1&state={} HTTP/1.1\\r\\nHost: x\\r\\n\\r\\n",
                    enc(&state)
                )
                .unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
            });
        };
        login(&c, &vault, &open, Duration::from_secs(10)).unwrap();
        assert_eq!(vault.load().as_deref(), Some("R1"));
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(&path).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600, "the token file is private");
        assert_eq!(access_token(&c, &vault).unwrap(), "A1");
        let seen = g.seen.lock().unwrap().clone();
        assert!(
            seen[0].contains("grant_type=authorization_code")
                && seen[0].contains("code_verifier=")
                && seen[0].contains("code=CODE1"),
            "{}",
            seen[0]
        );
        assert!(
            seen[1].contains("grant_type=refresh_token") && seen[1].contains("refresh_token=R1"),
            "{}",
            seen[1]
        );
        vault.clear();
        assert!(access_token(&c, &vault)
            .unwrap_err()
            .contains("almanac calendar login"));
    }

    #[test]
    fn a_wrong_state_in_the_redirect_is_not_trusted() {
        let c = client("http://127.0.0.1:1");
        let vault =
            FileVault(std::env::temp_dir().join(format!("almanac-gvault2-{}", std::process::id())));
        let open = |url: &str| {
            let redirect = dec(url
                .split("redirect_uri=")
                .nth(1)
                .unwrap()
                .split('&')
                .next()
                .unwrap());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                let mut s = std::net::TcpStream::connect(
                    redirect.trim_start_matches("http://").trim_end_matches('/'),
                )
                .unwrap();
                write!(s, "GET /?code=C&state=forged HTTP/1.1\\r\\n\\r\\n").unwrap();
                let mut o = String::new();
                let _ = s.read_to_string(&mut o);
            });
        };
        let e = login(&c, &vault, &open, Duration::from_secs(5)).unwrap_err();
        assert!(e.contains("state"), "{e}");
        assert!(vault.load().is_none());
    }

    const EVENTS: &str = r#"{"items":[
      {"id":"e1","summary":"Weekly sync","start":{"dateTime":"2026-11-24T10:00:00+05:30"},"end":{"dateTime":"2026-11-24T10:30:00+05:30"},
       "hangoutLink":"https://meet.google.com/abc","attendees":[{"email":"me@x.co","self":true,"responseStatus":"accepted"},{"email":"s@x.co","displayName":"Sasha Kane"},{"email":"nameless@x.co"}]},
      {"id":"e2","summary":"Holiday","start":{"date":"2026-11-24"},"end":{"date":"2026-11-25"}},
      {"id":"e3","summary":"Declined","start":{"dateTime":"2026-11-24T11:00:00+05:30"},"end":{"dateTime":"2026-11-24T11:30:00+05:30"},"attendees":[{"self":true,"responseStatus":"declined"}]},
      {"id":"e4","status":"cancelled","summary":"Cancelled","start":{"dateTime":"2026-11-24T12:00:00+05:30"},"end":{"dateTime":"2026-11-24T12:30:00+05:30"}}]}"#;

    #[test]
    fn events_leave_out_all_day_declined_and_cancelled_ones() {
        let e = parse_events(&serde_json::from_str(EVENTS).unwrap());
        assert_eq!(e.len(), 1);
        assert_eq!(
            (e[0].id.as_str(), e[0].title.as_str()),
            ("e1", "Weekly sync")
        );
        assert_eq!(e[0].end - e[0].start, 1800);
        assert_eq!(e[0].guests.len(), 3);
        assert_eq!(e[0].link.as_deref(), Some("https://meet.google.com/abc"));
    }

    #[test]
    fn a_meeting_takes_the_event_it_starts_inside_and_offers_only_real_guest_names() {
        let conn = almanac_core::db::open_in_memory().unwrap();
        let ev = parse_events(&serde_json::from_str(EVENTS).unwrap());
        let start = ev[0].start;
        assert_eq!(
            store(&conn, &ev, start - 3600, start + 86_400, 5).unwrap(),
            1
        );
        let m = matching(&conn, start + 120).unwrap().unwrap();
        assert_eq!(
            (m.title.as_str(), m.guests.clone()),
            ("Weekly sync", vec!["Sasha Kane".to_string()])
        );
        assert!(
            matching(&conn, start - 540).unwrap().is_some(),
            "10 minutes early still belongs to it"
        );
        assert!(
            matching(&conn, start + 1800 + 540).unwrap().is_some(),
            "and 10 minutes after the end"
        );
        assert!(matching(&conn, start - 700).unwrap().is_none());
        assert!(matching(&conn, start + 5000).unwrap().is_none());
        // A moved or deleted event goes away on the next sync.
        store(&conn, &[], start - 3600, start + 86_400, 6).unwrap();
        assert!(matching(&conn, start + 120).unwrap().is_none());
    }

    #[test]
    fn the_events_request_carries_the_token_and_the_window() {
        let g = fake(vec![EVENTS]);
        std::env::set_var("ALMANAC_GOOGLE_API", &g.addr);
        let ev = fetch_events("TOK", 1_795_000_000, 1_795_200_000).unwrap();
        std::env::remove_var("ALMANAC_GOOGLE_API");
        assert_eq!(ev.len(), 1);
        let seen = g.seen.lock().unwrap()[0].clone();
        assert!(
            seen.starts_with("GET /calendars/primary/events?")
                && seen.contains("singleEvents=true")
                && seen.contains("timeMin="),
            "{seen}"
        );
    }
}
