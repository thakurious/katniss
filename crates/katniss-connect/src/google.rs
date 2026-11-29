//! Signing in to Google (A12.4): a desktop OAuth client, a loopback redirect with PKCE, and the refresh token in the
//! keyring (`secret-tool`) or a 0600 file. Adapted from the calendar code of commit 07b019b. The scopes asked for are
//! chosen by the caller: `gmail.readonly` first, `gmail.compose` only when the human allows composing.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::http::{client, encode, json_of, pairs, Error};

pub const READONLY: &str = "https://www.googleapis.com/auth/gmail.readonly";
pub const COMPOSE: &str = "https://www.googleapis.com/auth/gmail.compose";
const KEYRING_ATTR: (&str, &str) = ("service", "katniss-google-gmail");
const WHO: &str = "Google";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub id: String,
    pub secret: String,
    pub auth_uri: String,
    pub token_uri: String,
}

/// A client file as Google gives it: `{"installed": {client_id, client_secret, auth_uri, token_uri}}`.
pub fn parse_client(text: &str) -> Result<Client, Error> {
    let v: Value = serde_json::from_str(text)
        .map_err(|_| Error::Setup("the Google client file isn't JSON".into()))?;
    let b = v.get("installed").or_else(|| v.get("web")).unwrap_or(&v);
    let get = |k: &str| b[k].as_str().map(str::to_string);
    Ok(Client {
        id: get("client_id").ok_or_else(|| Error::Setup("client file has no client_id".into()))?,
        secret: get("client_secret")
            .ok_or_else(|| Error::Setup("client file has no client_secret".into()))?,
        auth_uri: get("auth_uri")
            .unwrap_or_else(|| "https://accounts.google.com/o/oauth2/v2/auth".into()),
        token_uri: get("token_uri").unwrap_or_else(|| "https://oauth2.googleapis.com/token".into()),
    })
}

pub fn load_client(path: &Path) -> Result<Client, Error> {
    let text = std::fs::read_to_string(path).map_err(|_| {
        Error::Setup(format!(
            "no Google client file at {}: copy a desktop OAuth client there (mode 600)",
            path.display()
        ))
    })?;
    parse_client(&text)
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn random(n: usize) -> Vec<u8> {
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

pub(crate) fn dec(s: &str) -> String {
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

pub fn auth_url(
    c: &Client,
    redirect: &str,
    state: &str,
    challenge: &str,
    scopes: &[&str],
) -> String {
    format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent",
        c.auth_uri,
        encode(&c.id),
        encode(redirect),
        encode(&scopes.join(" ")),
        encode(state),
        encode(challenge)
    )
}

/// The `code` and `state` of the redirect's request line, or the error Google sent.
pub fn parse_redirect(request: &str) -> Result<(String, String), String> {
    let line = request.lines().next().unwrap_or("");
    let target = line
        .split_whitespace()
        .nth(1)
        .ok_or("not an HTTP request")?;
    let query = target.split_once('?').map_or("", |(_, q)| q);
    let (mut code, mut state, mut error) = (None, String::new(), None);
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

// ---- where the refresh token lives ------------------------------------------------------------------------------

pub trait Vault {
    fn load(&self) -> Option<String>;
    fn save(&self, token: &str) -> Result<(), String>;
    fn clear(&self);
}

/// The keyring through `secret-tool` (libsecret).
pub struct Keyring;

const LEGACY_KEYRING_SERVICE: &str = "almanac-google-gmail";

fn lookup(service: &str) -> Option<String> {
    let o = Command::new("secret-tool")
        .args(["lookup", KEYRING_ATTR.0, service])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !t.is_empty()).then_some(t)
}

impl Vault for Keyring {
    fn load(&self) -> Option<String> {
        if let Some(t) = lookup(KEYRING_ATTR.1) {
            return Some(t);
        }
        // Stored before D47 under Almanac's name: copied to the new name once, the old entry left as it is.
        let t = lookup(LEGACY_KEYRING_SERVICE)?;
        let _ = self.save(&t);
        Some(t)
    }

    fn save(&self, token: &str) -> Result<(), String> {
        let mut c = Command::new("secret-tool")
            .args([
                "store",
                "--label",
                "Katniss: Gmail",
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

/// The keyring when `secret-tool` works, else a 0600 file next to the settings.
pub fn default_vault(config_dir: &Path) -> Box<dyn Vault> {
    let has = Command::new("secret-tool")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok();
    if has {
        Box::new(Keyring)
    } else {
        Box::new(FileVault(config_dir.join("google_refresh_token")))
    }
}

// ---- the flow -------------------------------------------------------------------------------------------------

fn post_form(url: &str, form: &[(&str, &str)]) -> Result<Value, Error> {
    let body = pairs(
        &form
            .iter()
            .map(|(k, v)| (*k, (*v).to_string()))
            .collect::<Vec<_>>(),
    );
    let resp = client(20)
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .map_err(|e| Error::Network(WHO, e.without_url().to_string()))?;
    let status = resp.status().as_u16();
    let text = resp
        .text()
        .map_err(|e| Error::Network(WHO, e.to_string()))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if status >= 400 {
        let why = v["error_description"]
            .as_str()
            .or(v["error"].as_str())
            .unwrap_or("refused");
        return Err(if status == 400 || status == 401 {
            Error::Auth(WHO, why.into())
        } else {
            Error::Status(WHO, status, why.into())
        });
    }
    Ok(v)
}

/// Signs in: `open` gets the URL for the browser, the redirect is waited for on a loopback port, the code is traded
/// for tokens and the refresh token is stored. Returns the scopes Google says were granted.
pub fn login(
    c: &Client,
    vault: &dyn Vault,
    scopes: &[&str],
    open: &dyn Fn(&str),
    wait: Duration,
) -> Result<String, Error> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| Error::Other(e.to_string()))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| Error::Other(e.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|e| Error::Other(e.to_string()))?
        .port();
    let redirect = format!("http://127.0.0.1:{port}/");
    let (verifier, challenge) = pkce();
    let state = b64(&random(16));
    open(&auth_url(c, &redirect, &state, &challenge, scopes));
    let end = Instant::now() + wait;
    let (code, got_state) = loop {
        match listener.accept() {
            Ok((mut s, _)) => {
                let _ = s.set_nonblocking(false);
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let result = parse_redirect(&String::from_utf8_lossy(&buf[..n]));
                let body = if result.is_ok() {
                    "Katniss is connected to Gmail. You can close this tab."
                } else {
                    "Katniss could not connect to Gmail. You can close this tab."
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                match result {
                    Ok(r) => break r,
                    Err(e) if e.starts_with("Google said") => return Err(Error::Other(e)),
                    Err(_) => continue, // a browser also asks for /favicon.ico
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
    let refresh = r["refresh_token"]
        .as_str()
        .ok_or_else(|| Error::Other("Google gave no refresh token".into()))?;
    vault.save(refresh).map_err(Error::Other)?;
    Ok(r["scope"].as_str().unwrap_or_default().to_string())
}

/// A short-lived access token from the stored refresh token. A revoked token is `Error::Auth`.
pub fn access_token(c: &Client, vault: &dyn Vault) -> Result<String, Error> {
    let refresh = vault
        .load()
        .ok_or_else(|| Error::Auth(WHO, "not signed in: run `katniss gmail connect`".into()))?;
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
        .ok_or_else(|| Error::Auth(WHO, "no access token".into()))
}

pub fn json(resp: reqwest::blocking::Response) -> Result<Value, Error> {
    json_of("Gmail", resp)
}
