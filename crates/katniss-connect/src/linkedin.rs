//! LinkedIn (A15.1–A15.2; facts in `docs/API-NOTES.md` §5, verified by the A15.0 spike on 2026-11-26): signing in
//! with the app's client secret through a loopback redirect, who the token belongs to, uploading images and video,
//! and creating or deleting a post on the member's own profile. No refresh token exists for a self-serve app: the
//! token lives 60 days and signing in again is one browser round trip.
//!
//! Nothing here decides to post: [`crate::publish`] does that, and only for a post the person confirmed.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::http::{client, encode, pairs, Error};
use crate::secrets::{self, Secrets};

const WHO: &str = "LinkedIn";
/// The permissions asked for; a different set would invalidate earlier tokens, so it never changes.
pub const SCOPES: &str = "openid profile w_member_social";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub client_id: String,
    pub client_secret: String,
}

/// The stored token, as the spike stored it too: `{access_token, expires_at}` (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub access_token: String,
    pub expires_at: i64,
}

pub fn load_app(s: &dyn Secrets) -> Result<App, Error> {
    let get = |k: &str, what: &str| {
        s.get(k).ok_or_else(|| {
            Error::Setup(format!(
                "the LinkedIn app's {what} isn't stored yet: `katniss social connect linkedin` asks for it \
                 (docs/SOCIAL-SETUP.md §2)"
            ))
        })
    };
    Ok(App {
        client_id: get(secrets::LI_CLIENT_ID, "client id")?,
        client_secret: get(secrets::LI_CLIENT_SECRET, "client secret")?,
    })
}

pub fn store_app(s: &dyn Secrets, app: &App) -> Result<(), Error> {
    s.put(
        secrets::LI_CLIENT_ID,
        "Katniss LinkedIn client id",
        app.client_id.trim(),
    )
    .map_err(Error::Other)?;
    s.put(
        secrets::LI_CLIENT_SECRET,
        "Katniss LinkedIn client secret",
        app.client_secret.trim(),
    )
    .map_err(Error::Other)
}

/// The stored token, or `None` when there is none (or it can't be read).
pub fn load_token(s: &dyn Secrets) -> Option<Token> {
    serde_json::from_str(&s.get(secrets::LI_TOKEN)?).ok()
}

pub fn store_token(s: &dyn Secrets, t: &Token) -> Result<(), Error> {
    s.put(
        secrets::LI_TOKEN,
        "Katniss LinkedIn token",
        &serde_json::to_string(t).map_err(|e| Error::Other(e.to_string()))?,
    )
    .map_err(Error::Other)
}

/// A token that is there and not expired, or why not.
pub fn usable_token(s: &dyn Secrets, now: i64) -> Result<Token, Error> {
    let t = load_token(s).ok_or_else(|| {
        Error::Auth(
            WHO,
            "not connected: run `katniss social connect linkedin`".into(),
        )
    })?;
    if t.expires_at <= now {
        return Err(Error::Auth(
            WHO,
            "the sign-in expired (LinkedIn's tokens last 60 days): connect again".into(),
        ));
    }
    Ok(t)
}

pub fn redirect_uri(port: u16) -> String {
    format!("http://127.0.0.1:{port}/callback")
}

pub fn auth_url(oauth_base: &str, client_id: &str, redirect: &str, state: &str) -> String {
    format!(
        "{oauth_base}/authorization?response_type=code&client_id={}&redirect_uri={}&state={}&scope={}",
        encode(client_id),
        encode(redirect),
        encode(state),
        encode(SCOPES)
    )
}

fn param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| {
        kv.split_once('=')
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
    })
}

fn dec(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| (b as char).to_digit(16);
                if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the browser brought back to `/callback`: `Ok(Some((code, state)))`, `Err(LinkedIn's reason)`, or
/// `Ok(None)` for any other request (a browser also asks for `/favicon.ico`).
pub fn parse_callback(request: &str) -> Result<Option<(String, String)>, String> {
    let line = request.lines().next().unwrap_or("");
    let target = line.split_whitespace().nth(1).unwrap_or("");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/callback" {
        return Ok(None);
    }
    if let Some(e) = param(query, "error") {
        let why = param(query, "error_description")
            .map(dec)
            .unwrap_or_default();
        return Err(format!("LinkedIn said {}: {why}", dec(e))
            .trim_end_matches(": ")
            .to_string());
    }
    match (param(query, "code"), param(query, "state")) {
        (Some(c), Some(s)) => Ok(Some((dec(c), dec(s)))),
        _ => Err("the redirect carried no code".into()),
    }
}

fn random_state() -> String {
    let mut buf = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// Signs in: listens on `127.0.0.1:<port>`, hands the authorization URL to `open` (the browser), waits for the
/// redirect, checks its state and trades the code for a token, which is stored before this returns. Returns the
/// token and the scopes LinkedIn granted.
pub fn login(
    oauth_base: &str,
    app: &App,
    port: u16,
    s: &dyn Secrets,
    open: &dyn Fn(&str),
    wait: Duration,
    now: i64,
) -> Result<(Token, String), Error> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| {
        Error::Setup(format!(
            "port {port} is busy ({e}): another sign-in may be waiting; close it and try again"
        ))
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|e| Error::Other(e.to_string()))?;
    let redirect = redirect_uri(port);
    let state = random_state();
    open(&auth_url(oauth_base, &app.client_id, &redirect, &state));
    let end = Instant::now() + wait;
    let code = loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let got = parse_callback(&String::from_utf8_lossy(&buf[..n]));
                let body = match &got {
                    Ok(Some((_, st))) if *st == state => "Katniss is connected to LinkedIn. You can close this tab.",
                    Ok(None) => "",
                    _ => "Katniss could not connect to LinkedIn: see the terminal or Agents and integrations.",
                };
                let status = if body.is_empty() {
                    "404 Not Found"
                } else {
                    "200 OK"
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                match got {
                    Ok(Some((code, st))) if st == state => break code,
                    Ok(Some(_)) => {
                        return Err(Error::Other(
                            "the redirect didn't carry our state: not trusting it".into(),
                        ))
                    }
                    Ok(None) => continue,
                    Err(why) => return Err(Error::Auth(WHO, why)),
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
    let (token, scope) = exchange(oauth_base, app, &code, &redirect, now)?;
    store_token(s, &token)?;
    Ok((token, scope))
}

/// Trades an authorization code for a token.
pub fn exchange(
    oauth_base: &str,
    app: &App,
    code: &str,
    redirect: &str,
    now: i64,
) -> Result<(Token, String), Error> {
    let body = pairs(&[
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
        ("redirect_uri", redirect.to_string()),
        ("client_id", app.client_id.clone()),
        ("client_secret", app.client_secret.clone()),
    ]);
    let resp = client(30)
        .post(format!("{oauth_base}/accessToken"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .map_err(|e| Error::Network(WHO, e.without_url().to_string()))?;
    let status = resp.status().as_u16();
    let text = resp.text().unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let Some(access) = v["access_token"].as_str().filter(|_| status == 200) else {
        let why = v["error_description"]
            .as_str()
            .or(v["error"].as_str())
            .unwrap_or("refused");
        return Err(Error::Auth(WHO, format!("the code wasn't accepted: {why}")));
    };
    let expires_in = v["expires_in"].as_i64().unwrap_or(0);
    Ok((
        Token {
            access_token: access.to_string(),
            expires_at: now + expires_in,
        },
        v["scope"].as_str().unwrap_or_default().to_string(),
    ))
}

// ---- the REST calls ---------------------------------------------------------------------------------------------

pub struct LinkedIn {
    api: String,
    version: String,
    token: String,
    http: reqwest::blocking::Client,
}

/// One part of a video upload: send bytes `first..=last` to `url`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub first: u64,
    pub last: u64,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoUpload {
    pub urn: String,
    pub upload_token: String,
    pub parts: Vec<Part>,
}

/// The media of a post, already uploaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    None,
    Images(Vec<(String, Option<String>)>),
    Video(String),
}

/// Why creating a post failed, and whether it may still have been created.
#[derive(Debug)]
pub enum SendError {
    /// LinkedIn answered and refused, or the request never left: nothing was posted.
    Refused(Error),
    /// The answer is unknown (a timeout, a lost connection, a server error): it may have been posted.
    Unclear(Error),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SendError::Refused(e) | SendError::Unclear(e) => e.fmt(f),
        }
    }
}

fn gist(text: &str) -> String {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    v["message"]
        .as_str()
        .or(v["error_description"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| {
            text.lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(300)
                .collect()
        })
}

fn status_error(status: u16, text: &str) -> Error {
    let why = gist(text);
    if status == 401 || status == 403 {
        Error::Auth(WHO, why)
    } else {
        Error::Status(WHO, status, why)
    }
}

impl LinkedIn {
    pub fn new(api_base: &str, version: &str, token: &str) -> Self {
        Self {
            api: api_base.trim_end_matches('/').to_string(),
            version: version.to_string(),
            token: token.to_string(),
            http: client(120),
        }
    }

    /// Upload URLs come back absolute; a relative one (the tests' fake server) is taken as under the API base.
    fn abs(&self, url: &str) -> String {
        if url.starts_with("http://") || url.starts_with("https://") {
            url.to_string()
        } else {
            format!("{}/{}", self.api, url.trim_start_matches('/'))
        }
    }

    fn rest(&self, method: reqwest::Method, path: &str) -> reqwest::blocking::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.api))
            .bearer_auth(&self.token)
            .header("Linkedin-Version", &self.version)
            .header("X-Restli-Protocol-Version", "2.0.0")
    }

    fn send(
        &self,
        req: reqwest::blocking::RequestBuilder,
    ) -> Result<(u16, reqwest::header::HeaderMap, String), Error> {
        let resp = req
            .send()
            .map_err(|e| Error::Network(WHO, e.without_url().to_string()))?;
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        let text = resp
            .text()
            .map_err(|e| Error::Network(WHO, e.to_string()))?;
        Ok((status, headers, text))
    }

    fn json(&self, req: reqwest::blocking::RequestBuilder) -> Result<Value, Error> {
        let (status, _, text) = self.send(req)?;
        if !(200..300).contains(&status) {
            return Err(status_error(status, &text));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|e| Error::Other(format!("LinkedIn: bad JSON: {e}")))
    }

    /// `(urn:li:person:…, name)` of the signed-in member.
    pub fn me(&self) -> Result<(String, String), Error> {
        let v = self.json(
            self.http
                .get(format!("{}/v2/userinfo", self.api))
                .bearer_auth(&self.token),
        )?;
        let sub = v["sub"]
            .as_str()
            .ok_or_else(|| Error::Other("LinkedIn: userinfo has no sub".into()))?;
        Ok((
            format!("urn:li:person:{sub}"),
            v["name"].as_str().unwrap_or("").to_string(),
        ))
    }

    /// Uploads one image (initializeUpload, then a PUT of the bytes) and returns its URN.
    pub fn upload_image(&self, owner: &str, bytes: Vec<u8>) -> Result<String, Error> {
        let v = self.json(
            self.rest(
                reqwest::Method::POST,
                "/rest/images?action=initializeUpload",
            )
            .json(&json!({"initializeUploadRequest": {"owner": owner}})),
        )?;
        let url = v["value"]["uploadUrl"]
            .as_str()
            .ok_or_else(|| Error::Other("LinkedIn: no uploadUrl for the image".into()))?;
        let urn = v["value"]["image"]
            .as_str()
            .ok_or_else(|| Error::Other("LinkedIn: no image URN".into()))?
            .to_string();
        let (status, _, text) = self.send(
            self.http
                .put(self.abs(url))
                .bearer_auth(&self.token)
                .header("Content-Type", "application/octet-stream")
                .body(bytes),
        )?;
        if !(200..300).contains(&status) {
            return Err(status_error(status, &text));
        }
        Ok(urn)
    }

    pub fn init_video(&self, owner: &str, size: u64) -> Result<VideoUpload, Error> {
        let v = self.json(
            self.rest(
                reqwest::Method::POST,
                "/rest/videos?action=initializeUpload",
            )
            .json(
                &json!({"initializeUploadRequest": {"owner": owner, "fileSizeBytes": size,
                              "uploadCaptions": false, "uploadThumbnail": false}}),
            ),
        )?;
        let val = &v["value"];
        let parts = val["uploadInstructions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| Part {
                first: p["firstByte"].as_u64().unwrap_or(0),
                last: p["lastByte"].as_u64().unwrap_or(0),
                url: p["uploadUrl"].as_str().unwrap_or("").to_string(),
            })
            .collect::<Vec<_>>();
        if parts.is_empty() || parts.iter().any(|p| p.url.is_empty() || p.last < p.first) {
            return Err(Error::Other(
                "LinkedIn: bad upload instructions for the video".into(),
            ));
        }
        Ok(VideoUpload {
            urn: val["video"]
                .as_str()
                .ok_or_else(|| Error::Other("LinkedIn: no video URN".into()))?
                .to_string(),
            upload_token: val["uploadToken"].as_str().unwrap_or("").to_string(),
            parts,
        })
    }

    /// Sends one part (no auth header, as the docs say) and returns its `ETag`.
    pub fn put_part(&self, url: &str, bytes: Vec<u8>) -> Result<String, Error> {
        let (status, headers, text) = self.send(
            self.http
                .put(self.abs(url))
                .header("Content-Type", "application/octet-stream")
                .body(bytes),
        )?;
        if !(200..300).contains(&status) {
            return Err(status_error(status, &text));
        }
        headers
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .ok_or_else(|| {
                Error::Other("LinkedIn: an uploaded part came back without an ETag".into())
            })
    }

    pub fn finalize_video(&self, v: &VideoUpload, etags: &[String]) -> Result<(), Error> {
        self.json(
            self.rest(reqwest::Method::POST, "/rest/videos?action=finalizeUpload")
                .json(
                    &json!({"finalizeUploadRequest": {"video": v.urn, "uploadToken": v.upload_token,
                              "uploadedPartIds": etags}}),
                ),
        )
        .map(|_| ())
    }

    /// `WAITING_UPLOAD`, `PROCESSING`, `AVAILABLE` or `PROCESSING_FAILED` (allowed with `w_member_social`: spike).
    pub fn video_status(&self, urn: &str) -> Result<String, Error> {
        let v = self.json(self.rest(
            reqwest::Method::GET,
            &format!("/rest/videos/{}", encode(urn)),
        ))?;
        Ok(v["status"].as_str().unwrap_or("UNKNOWN").to_string())
    }

    /// Creates the post and returns its URN (`x-restli-id`). `commentary` is already escaped.
    pub fn create_post(
        &self,
        author: &str,
        commentary: &str,
        visibility: &str,
        content: &Content,
    ) -> Result<String, SendError> {
        let mut body = json!({
            "author": author, "commentary": commentary, "visibility": visibility,
            "distribution": {"feedDistribution": "MAIN_FEED", "targetEntities": [], "thirdPartyDistributionChannels": []},
            "lifecycleState": "PUBLISHED", "isReshareDisabledByAuthor": false,
        });
        match content {
            Content::None => {}
            Content::Images(list) if list.len() == 1 => {
                let (id, alt) = &list[0];
                let mut m = json!({"id": id});
                if let Some(a) = alt {
                    m["altText"] = json!(a);
                }
                body["content"] = json!({"media": m});
            }
            Content::Images(list) => {
                let images: Vec<Value> = list
                    .iter()
                    .map(|(id, alt)| {
                        let mut m = json!({"id": id});
                        if let Some(a) = alt {
                            m["altText"] = json!(a);
                        }
                        m
                    })
                    .collect();
                body["content"] = json!({"multiImage": {"images": images}});
            }
            Content::Video(id) => body["content"] = json!({"media": {"id": id}}),
        }
        let resp = self
            .rest(reqwest::Method::POST, "/rest/posts")
            .json(&body)
            .send()
            .map_err(|e| {
                let never_sent = e.is_connect() || e.is_builder();
                let err = Error::Network(WHO, e.without_url().to_string());
                if never_sent {
                    SendError::Refused(err)
                } else {
                    SendError::Unclear(err)
                }
            })?;
        let status = resp.status().as_u16();
        let id = resp
            .headers()
            .get("x-restli-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = resp.text().unwrap_or_default();
        match (status, id) {
            (201, Some(id)) => Ok(id),
            (200..=299, _) => Err(SendError::Unclear(Error::Other(
                "LinkedIn accepted the post but gave no id".into(),
            ))),
            (500..=599, _) => Err(SendError::Unclear(status_error(status, &text))),
            _ => Err(SendError::Refused(status_error(status, &text))),
        }
    }

    pub fn delete_post(&self, urn: &str) -> Result<(), Error> {
        let (status, _, text) = self.send(self.rest(
            reqwest::Method::DELETE,
            &format!("/rest/posts/{}", encode(urn)),
        ))?;
        if (200..300).contains(&status) || status == 404 {
            Ok(())
        } else {
            Err(status_error(status, &text))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Reply, Server};
    use crate::secrets::Files;

    fn secrets_dir(name: &str) -> Files {
        let d = std::env::temp_dir().join(format!("katniss-li-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Files(d)
    }

    #[test]
    fn the_callback_gives_the_code_or_linkedins_reason() {
        assert_eq!(dec("a%20b+c%2"), "a b c%2");
        assert_eq!(
            parse_callback("GET /callback?code=AQ%2Bx&state=s1 HTTP/1.1\r\n"),
            Ok(Some(("AQ+x".into(), "s1".into())))
        );
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1\r\n"), Ok(None));
        let e = parse_callback(
            "GET /callback?error=invalid_scope_error&error_description=The+requested+permission+scope+is+not+valid&state=s HTTP/1.1",
        )
        .unwrap_err();
        assert_eq!(
            e,
            "LinkedIn said invalid_scope_error: The requested permission scope is not valid"
        );
        let url = auth_url(
            "https://www.linkedin.com/oauth/v2",
            "cid",
            &redirect_uri(47823),
            "st",
        );
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A47823%2Fcallback"));
        assert!(url.contains("scope=openid%20profile%20w_member_social"));
    }

    #[test]
    fn login_trades_the_code_and_stores_the_token_without_printing_it() {
        let fake = Server::start(|m, p, body| match (m, p) {
            ("POST", "/oauth/accessToken") => {
                assert!(body.contains("grant_type=authorization_code"));
                assert!(body.contains("code=the-code"));
                assert!(body.contains("client_secret=sec"));
                assert!(body.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A"));
                (200, r#"{"access_token":"tok-1","expires_in":5183999,"scope":"openid,profile,w_member_social"}"#.into())
            }
            _ => (404, "{}".into()),
        });
        let s = secrets_dir("login");
        let app = App {
            client_id: "cid".into(),
            client_secret: "sec".into(),
        };
        // A free port for the loopback; the "browser" follows the redirect with our state.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let open = move |url: &str| {
            let state = url
                .split("state=")
                .nth(1)
                .unwrap()
                .split('&')
                .next()
                .unwrap()
                .to_string();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(s, "GET /favicon.ico HTTP/1.1\r\n\r\n").unwrap();
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(
                    s,
                    "GET /callback?code=the-code&state={state} HTTP/1.1\r\n\r\n"
                )
                .unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
                assert!(out.contains("connected to LinkedIn"));
            });
        };
        let (t, scope) = login(
            &format!("{}/oauth", fake.base),
            &app,
            port,
            &s,
            &open,
            Duration::from_secs(10),
            1_000,
        )
        .unwrap();
        assert_eq!(
            t,
            Token {
                access_token: "tok-1".into(),
                expires_at: 1_000 + 5_183_999
            }
        );
        assert_eq!(scope, "openid,profile,w_member_social");
        assert_eq!(load_token(&s), Some(t.clone()));
        assert!(usable_token(&s, 2_000).is_ok());
        let expired = usable_token(&s, t.expires_at).unwrap_err();
        assert!(expired.is_auth() && expired.to_string().contains("expired"));
        let _ = std::fs::remove_dir_all(&s.0);
    }

    #[test]
    fn a_refused_sign_in_is_an_auth_error() {
        let s = secrets_dir("refused");
        let app = App {
            client_id: "cid".into(),
            client_secret: "sec".into(),
        };
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let open = move |_: &str| {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(
                    s,
                    "GET /callback?error=user_cancelled_login&state=x HTTP/1.1\r\n\r\n"
                )
                .unwrap();
            });
        };
        let e = login(
            "http://127.0.0.1:9",
            &app,
            port,
            &s,
            &open,
            Duration::from_secs(5),
            0,
        )
        .unwrap_err();
        assert!(e.is_auth(), "{e}");
        assert!(load_token(&s).is_none());
    }

    fn li_fake() -> Server {
        Server::start_full(|m, p, body| {
            let ok = |b: &str| Reply {
                status: 200,
                body: b.into(),
                headers: vec![],
            };
            match (m, p.split('?').next().unwrap_or(""), p) {
                ("GET", "/v2/userinfo", _) => ok(r#"{"sub":"By4Up","name":"Test Person"}"#),
                ("POST", "/rest/images", _) => {
                    ok(r#"{"value":{"uploadUrl":"UPLOAD/img/1","image":"urn:li:image:I1"}}"#)
                }
                ("PUT", "/UPLOAD/img/1", _) => ok(""),
                ("POST", "/rest/videos", q) if q.contains("initializeUpload") => {
                    assert!(body.contains("\"fileSizeBytes\":10"));
                    ok(
                        r#"{"value":{"video":"urn:li:video:V1","uploadToken":"","uploadInstructions":[
                        {"firstByte":0,"lastByte":5,"uploadUrl":"UPLOAD/v/0"},{"firstByte":6,"lastByte":9,"uploadUrl":"UPLOAD/v/1"}]}}"#,
                    )
                }
                ("PUT", path, _) if path.starts_with("/UPLOAD/v/") => Reply {
                    status: 200,
                    body: String::new(),
                    headers: vec![("ETag".into(), format!("etag-{}", &path[10..]))],
                },
                ("POST", "/rest/videos", q) if q.contains("finalizeUpload") => {
                    assert!(
                        body.contains(r#""uploadedPartIds":["etag-0","etag-1"]"#),
                        "{body}"
                    );
                    ok("")
                }
                ("GET", path, _) if path.starts_with("/rest/videos/") => {
                    ok(r#"{"status":"AVAILABLE"}"#)
                }
                ("POST", "/rest/posts", _) => Reply {
                    status: 201,
                    body: String::new(),
                    headers: vec![("x-restli-id".into(), "urn:li:share:77".into())],
                },
                ("DELETE", _, _) => Reply {
                    status: 204,
                    body: String::new(),
                    headers: vec![],
                },
                _ => Reply {
                    status: 404,
                    body: r#"{"message":"no route"}"#.into(),
                    headers: vec![],
                },
            }
        })
    }

    #[test]
    fn rest_calls_send_the_version_headers_and_read_the_answers() {
        let fake = li_fake();
        // Upload URLs are absolute in real life; the fake hands back paths under its own base.
        let li = LinkedIn::new(&fake.base, "202611", "tok");
        assert_eq!(
            li.me().unwrap(),
            ("urn:li:person:By4Up".into(), "Test Person".into())
        );
        let v = li.init_video("urn:li:person:By4Up", 10).unwrap();
        assert_eq!(v.parts.len(), 2);
        let etags: Vec<String> = v
            .parts
            .iter()
            .map(|p| {
                li.put_part(&p.url, vec![0u8; (p.last - p.first + 1) as usize])
                    .unwrap()
            })
            .collect();
        li.finalize_video(&v, &etags).unwrap();
        assert_eq!(li.video_status(&v.urn).unwrap(), "AVAILABLE");
        let urn = li
            .create_post(
                "urn:li:person:By4Up",
                r"Hi \(there\)",
                "CONNECTIONS",
                &Content::Video(v.urn.clone()),
            )
            .unwrap();
        assert_eq!(urn, "urn:li:share:77");
        li.delete_post(&urn).unwrap();
        let seen = fake.requests();
        let post = seen.iter().find(|s| s.line == "POST /rest/posts").unwrap();
        let body: Value = serde_json::from_str(&post.body).unwrap();
        assert_eq!(body["commentary"], r"Hi \(there\)");
        assert_eq!(body["visibility"], "CONNECTIONS");
        assert_eq!(body["content"]["media"]["id"], "urn:li:video:V1");
        assert!(post
            .headers
            .contains(&("linkedin-version".into(), "202611".into())));
        assert!(post
            .headers
            .contains(&("x-restli-protocol-version".into(), "2.0.0".into())));
        assert_eq!(post.auth, "Bearer tok");
        let part = seen.iter().find(|s| s.line == "PUT /UPLOAD/v/0").unwrap();
        assert_eq!(
            (part.len, part.auth.as_str()),
            (6, ""),
            "parts go without the token"
        );
        assert!(seen
            .iter()
            .any(|s| s.line == "DELETE /rest/posts/urn%3Ali%3Ashare%3A77"));
    }

    #[test]
    fn post_errors_say_whether_it_may_have_posted() {
        let fake = Server::start_full(|_, p, _| match p {
            "/rest/posts" => Reply {
                status: 422,
                body: r#"{"message":"duplicate"}"#.into(),
                headers: vec![],
            },
            _ => Reply {
                status: 503,
                body: "{}".into(),
                headers: vec![],
            },
        });
        let li = LinkedIn::new(&fake.base, "202611", "tok");
        match li.create_post("urn:li:person:x", "t", "PUBLIC", &Content::None) {
            Err(SendError::Refused(Error::Status(_, 422, m))) => assert_eq!(m, "duplicate"),
            other => panic!("{other:?}"),
        }
        let li = LinkedIn::new(&format!("{}/x", fake.base), "202611", "tok");
        assert!(matches!(
            li.create_post("urn:li:person:x", "t", "PUBLIC", &Content::None),
            Err(SendError::Unclear(_))
        ));
        // Nothing listens on port 9: the request never left.
        let li = LinkedIn::new("http://127.0.0.1:9", "202611", "tok");
        assert!(matches!(
            li.create_post("urn:li:person:x", "t", "PUBLIC", &Content::None),
            Err(SendError::Refused(Error::Network(..)))
        ));
        let multi = Content::Images(vec![
            ("urn:li:image:a".into(), Some("A".into())),
            ("urn:li:image:b".into(), None),
        ]);
        let fake2 = li_fake();
        let li = LinkedIn::new(&fake2.base, "202611", "tok");
        li.create_post("urn:li:person:x", "t", "PUBLIC", &multi)
            .unwrap();
        let body: Value = serde_json::from_str(&fake2.requests().last().unwrap().body).unwrap();
        assert_eq!(
            body["content"]["multiImage"]["images"][0],
            json!({"id": "urn:li:image:a", "altText": "A"})
        );
        assert_eq!(
            body["content"]["multiImage"]["images"][1],
            json!({"id": "urn:li:image:b"})
        );
    }
}
