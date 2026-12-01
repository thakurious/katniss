use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Body, Bytes, Frame, Incoming};
use hyper::header::HeaderMap;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use katniss_core::phone::Replay;
use serde_json::{json, Value};
use tokio::net::UnixListener;
use tokio::sync::{broadcast, mpsc};

use crate::daemon::{Error, Link};
use crate::hub::{Close, Hub};

type Resp = Response<UnsyncBoxBody<Bytes, Infallible>>;

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; manifest-src 'self'; worker-src 'self'; media-src 'self' blob:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
/// Bodies: a request (text is 8 kB) and a pairing. The later steps' audio (2 MB) and subscription are answered before their body is read.
const OP_BODY: usize = 64 * 1024;
const PAIR_BODY: usize = 2 * 1024;
/// A Shortcut's request (text is at most 2000 characters) and a push subscription (an endpoint and two keys).
const SHORTCUT_BODY: usize = 8 * 1024;
const PUSH_BODY: usize = 4 * 1024;
const BODY_WAIT: Duration = Duration::from_secs(15);
const HEADER_WAIT: Duration = Duration::from_secs(10);
const PAIR_WAIT: Duration = Duration::from_secs(305);
const PING: Duration = Duration::from_secs(20);
const RECHECK: Duration = Duration::from_secs(5);
/// A device's calls in flight at once.
const PER_DEVICE: usize = 6;

pub struct Settings {
    /// Names `Host` may be (and `Origin`'s authority), lower case. Empty: loopback names only (a local trial).
    pub hosts: Vec<String>,
    pub static_dir: PathBuf,
    /// `Tailscale-User-Login` and friends are the daemon's to judge; this only passes them on.
    pub ping: Duration,
}

impl Settings {
    pub fn from_config(
        cfg: &katniss_core::config::Config,
        paths: &katniss_core::paths::Paths,
    ) -> Self {
        let mut hosts = Vec::new();
        for n in std::iter::once(&cfg.phone.host).chain(cfg.phone.allow_hosts.iter()) {
            let n = n.trim().to_lowercase();
            if n.is_empty() {
                continue;
            }
            if let Some(bare) = n.strip_suffix(":443") {
                hosts.push(bare.to_string());
            }
            hosts.push(n);
        }
        let dir = if cfg.phone.static_dir.trim().is_empty() {
            paths.data_dir.join("phone")
        } else {
            paths.expand(cfg.phone.static_dir.trim())
        };
        Self {
            hosts,
            static_dir: dir,
            ping: PING,
        }
    }
}

/// A source's failures in the last ten minutes, and until when it is locked.
type Failures = (VecDeque<Instant>, Option<Instant>);

#[derive(Default)]
struct Lockout {
    by: Mutex<HashMap<String, Failures>>,
}

impl Lockout {
    fn locked(&self, who: &str) -> bool {
        let mut g = self.by.lock().unwrap_or_else(|e| e.into_inner());
        match g.get_mut(who) {
            Some((_, Some(until))) if *until > Instant::now() => true,
            Some(e) => {
                if e.1.is_some() {
                    *e = (VecDeque::new(), None);
                }
                false
            }
            None => false,
        }
    }

    /// Five failures in ten minutes lock a source for fifteen (A33.3).
    fn fail(&self, who: &str) {
        let mut g = self.by.lock().unwrap_or_else(|e| e.into_inner());
        let e = g.entry(who.to_string()).or_default();
        let now = Instant::now();
        e.0.push_back(now);
        while e
            .0
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(600))
        {
            e.0.pop_front();
        }
        if e.0.len() >= 5 {
            e.1 = Some(now + Duration::from_secs(900));
        }
    }
}

pub struct Gateway {
    pub settings: Settings,
    pub daemon: Link,
    pub hub: Arc<Hub>,
    lockout: Lockout,
    inflight: Mutex<HashMap<String, usize>>,
    /// A pairing code a phone's Safari staged for its Home Screen app (QR pairing): source address → (login, code, expires).
    staged: Mutex<HashMap<String, (String, String, Instant)>>,
}

impl Gateway {
    pub fn new(settings: Settings, daemon: Link) -> Arc<Self> {
        Arc::new(Self {
            settings,
            daemon,
            hub: Arc::new(Hub::default()),
            lockout: Lockout::default(),
            inflight: Mutex::new(HashMap::new()),
            staged: Mutex::new(HashMap::new()),
        })
    }
}

// ---- responses -------------------------------------------------------------------------------------------------------

fn full(status: u16, ctype: &str, body: Vec<u8>, extra: &[(&'static str, String)]) -> Resp {
    let mut r = Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
        .header("Content-Type", ctype)
        .header("Content-Length", body.len())
        .header("X-Content-Type-Options", "nosniff")
        .header("Referrer-Policy", "no-referrer");
    for (k, v) in extra {
        r = r.header(*k, v);
    }
    r.body(Full::new(Bytes::from(body)).boxed_unsync())
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new()).boxed_unsync()))
}

fn json_resp(status: u16, body: &Value) -> Resp {
    full(
        status,
        "application/json",
        serde_json::to_vec(body).unwrap_or_default(),
        &[("Cache-Control", "no-store".into())],
    )
}

fn err(status: u16, code: &str, reason: &str, message: &str) -> Resp {
    json_resp(
        status,
        &json!({"ok": false, "error": {"code": code, "message": message, "reason": reason}}),
    )
}

fn asleep() -> Resp {
    // `said` and `state` are the Shortcut's own words for it (A33.12); the app reads `error`.
    json_resp(
        503,
        &json!({"ok": false, "state": "asleep", "said": "Your laptop is asleep.",
                "error": {"code": "not_ready", "message": "Your laptop is asleep.", "reason": "asleep"}}),
    )
}

fn status_of(reply: &Value) -> u16 {
    if reply["ok"] == json!(true) {
        return 200;
    }
    let reason = reply["error"]["reason"].as_str().unwrap_or("");
    match (reply["error"]["code"].as_str().unwrap_or(""), reason) {
        (_, "revoked") => 401,
        ("bad_request", _) => 400,
        ("unknown_op", _) => 404,
        ("not_ready", _) => 503,
        ("cancelled", _) => 409,
        ("not_found", _) => 404,
        ("forbidden", _) => 403,
        ("busy", _) => 429,
        _ => 500,
    }
}

/// The daemon's reply as the HTTP body (its request id is no use to a phone).
fn reply_resp(mut reply: Value, extra: &[(&'static str, String)]) -> Resp {
    if let Some(o) = reply.as_object_mut() {
        o.remove("id");
    }
    let status = status_of(&reply);
    let mut r = json_resp(status, &reply);
    for (k, v) in extra {
        if let Ok(v) = v.parse() {
            r.headers_mut().insert(*k, v);
        }
    }
    r
}

// ---- the edge: Host, Origin, bodies -------------------------------------------------------------------------------------

fn loopback_host(h: &str) -> bool {
    let name = h
        .rsplit_once(':')
        .filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
        .map_or(h, |(n, _)| n);
    matches!(name, "localhost" | "127.0.0.1" | "[::1]")
}

/// The name the browser asked for. `tailscale serve` with a `unix:` target rewrites `Host` to `localhost` and puts the real
/// name in `X-Forwarded-Host` (read off the wire on 2026-12-01: `host: localhost`, `x-forwarded-host: <name>:8443`, plus
/// `Tailscale-User-Login`). The socket is 0600 and only tailscaled and this user can reach it, so the forwarded name is taken
/// only when `Host` itself is a loopback name; any other `Host` stands as it is. The device token is still the authority.
fn effective_host(h: &HeaderMap) -> String {
    let host = header(h, "host").unwrap_or("").to_string();
    if loopback_host(&host.to_lowercase()) {
        if let Some(f) = header(h, "x-forwarded-host") {
            let first = f.split(',').next().unwrap_or("").trim();
            if !first.is_empty() {
                return first.to_string();
            }
        }
    }
    host
}

fn host_ok(gw: &Gateway, h: &str) -> bool {
    let h = h.to_lowercase();
    if gw.settings.hosts.is_empty() {
        loopback_host(&h)
    } else {
        gw.settings.hosts.contains(&h)
    }
}

fn origin_ok(gw: &Gateway, o: &str) -> bool {
    let Some((scheme, rest)) = o.split_once("://") else {
        return false;
    };
    if rest.contains('/') {
        return false;
    }
    let rest = rest.to_lowercase();
    if gw.settings.hosts.is_empty() {
        return matches!(scheme, "http" | "https") && loopback_host(&rest);
    }
    scheme == "https" && gw.settings.hosts.contains(&rest)
}

fn header<'a>(h: &'a HeaderMap, k: &str) -> Option<&'a str> {
    h.get(k).and_then(|v| v.to_str().ok())
}

/// Who a failure is counted against: the forwarded address, else the tailnet login, else "the unix socket".
fn source(h: &HeaderMap) -> String {
    // `tailscale serve` appends the address it saw to any `X-Forwarded-For` the client sent: the LAST entry is its, the first can be
    // anything a client writes (found 2026-12-01 when the forwarded headers were read off the wire).
    header(h, "x-forwarded-for")
        .and_then(|v| v.rsplit(',').next())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| header(h, "tailscale-user-login").map(str::to_string))
        .unwrap_or_else(|| "local".into())
}

async fn read_body(req: Request<Incoming>, cap: usize) -> Result<Bytes, Resp> {
    if let Some(n) = header(req.headers(), "content-length").and_then(|v| v.parse::<usize>().ok()) {
        if n > cap {
            return Err(too_big());
        }
    }
    match tokio::time::timeout(BODY_WAIT, Limited::new(req.into_body(), cap).collect()).await {
        Ok(Ok(c)) => Ok(c.to_bytes()),
        Ok(Err(_)) => Err(too_big()),
        Err(_) => Err(err(
            408,
            "bad_request",
            "timeout",
            "That request took too long to arrive.",
        )),
    }
}

fn too_big() -> Resp {
    err(
        413,
        "bad_request",
        "too_large",
        "That is too big to send from the phone.",
    )
}

fn bad_json() -> Resp {
    err(400, "bad_request", "", "That wasn't readable.")
}

// ---- who is calling ----------------------------------------------------------------------------------------------------

struct Caller {
    device: String,
    rotated: Option<String>,
    token: String,
}

async fn authenticate(gw: &Gateway, h: &HeaderMap, listener: &str) -> Result<Caller, Resp> {
    let who = source(h);
    if gw.lockout.locked(&who) {
        return Err(err(
            403,
            "forbidden",
            "locked",
            "Too many wrong tries. Try again in a while.",
        ));
    }
    let Some(token) = header(h, "authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
    else {
        gw.lockout.fail(&who);
        return Err(err(401, "forbidden", "no_token", "Pair this phone first."));
    };
    let r = gw
        .daemon
        .once(
            json!({"scope": "gateway"}),
            "phone_auth",
            json!({"token": token, "listener": listener, "login": header(h, "tailscale-user-login"), "ip": who}),
        )
        .await;
    match r {
        Err(Error::Down) => Err(asleep()),
        Err(Error::Broken(m)) => Err(err(500, "internal", "", &m)),
        Ok(v) if v["ok"] == json!(true) => Ok(Caller {
            device: v["device"]["id"].as_str().unwrap_or("").to_string(),
            rotated: v["rotated"].as_str().map(str::to_string),
            token: token.to_string(),
        }),
        Ok(v) => {
            if matches!(v["error"]["reason"].as_str(), Some("revoked" | "login")) {
                gw.lockout.fail(&who);
            }
            let mut v = v;
            if v["error"]["reason"] == json!("login") {
                v["error"]["code"] = json!("forbidden");
            }
            Err(reply_resp(v, &[]))
        }
    }
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        let mut g = self.0.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = g.get_mut(&self.1) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                g.remove(&self.1);
            }
        }
    }
}

struct Flight<'a>(&'a Gateway, String);

fn flight<'a>(gw: &'a Gateway, device: &str) -> Option<Flight<'a>> {
    let mut g = gw.inflight.lock().unwrap_or_else(|e| e.into_inner());
    let n = g.entry(device.to_string()).or_insert(0);
    if *n >= PER_DEVICE {
        return None;
    }
    *n += 1;
    Some(Flight(gw, device.to_string()))
}

// ---- routes --------------------------------------------------------------------------------------------------------------

async fn route(gw: Arc<Gateway>, req: Request<Incoming>) -> Resp {
    let host = effective_host(req.headers());
    if !host_ok(&gw, &host) {
        return err(
            421,
            "forbidden",
            "bad_host",
            "That isn't this laptop's address.",
        );
    }
    let method = req.method().clone();
    if method != Method::GET && method != Method::HEAD {
        if let Some(o) = header(req.headers(), "origin") {
            if !origin_ok(&gw, o) {
                return err(
                    403,
                    "forbidden",
                    "bad_origin",
                    "That request came from somewhere else.",
                );
            }
        }
    }
    let path = req.uri().path().to_string();
    if !path.starts_with("/v1/") {
        if method != Method::GET && method != Method::HEAD {
            return err(405, "bad_request", "", "Only reading is allowed here.");
        }
        return static_file(&gw, &path, req.uri().query()).await;
    }
    match (method.clone(), path.as_str()) {
        (Method::GET, "/v1/hello") => hello(&gw, &host).await,
        (Method::POST, "/v1/pair") => pair(&gw, req).await,
        (Method::POST, "/v1/pair/stage") => stage(&gw, req).await,
        (Method::GET, "/v1/pair/staged") => staged(&gw, req.headers()),
        (_, "/v1/state" | "/v1/events" | "/v1/op" | "/v1/voice" | "/v1/shortcut" | "/v1/push") => {
            authed(gw, req, &path).await
        }
        (_, p) if p.starts_with("/v1/item/") => authed(gw, req, &path).await,
        _ => err(404, "unknown_op", "", "There's nothing at that address."),
    }
}

async fn authed(gw: Arc<Gateway>, req: Request<Incoming>, path: &str) -> Resp {
    // A Shortcut's token is good on its one route and nowhere else; the app's token is not good there (A33.12).
    let listener = if path == "/v1/shortcut" {
        "shortcut"
    } else {
        "phone"
    };
    let who = match authenticate(&gw, req.headers(), listener).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let rotate: Vec<(&'static str, String)> = who
        .rotated
        .iter()
        .map(|t| ("Katniss-Token", t.clone()))
        .collect();
    let mut resp = match (req.method().clone(), path) {
        (Method::GET, "/v1/state") => state(&gw, &who).await,
        (Method::GET, "/v1/events") => events(&gw, &req, &who),
        (Method::GET, p) if p.starts_with("/v1/item/") => item(&gw, &who, p).await,
        (Method::POST, "/v1/op") => op(&gw, &who, req).await,
        // Later steps (A33.15 steps 3, 5 and 6): said in the closed set, not a 404.
        (Method::POST, "/v1/voice") => err(
            503,
            "not_ready",
            "later",
            "Talking to her from the phone isn't ready yet. Type for now.",
        ),
        (Method::POST, "/v1/shortcut") => shortcut(&gw, &who, req).await,
        (Method::POST, "/v1/push") => push_on(&gw, &who, req).await,
        (Method::DELETE, "/v1/push") => push_off(&gw, &who).await,
        _ => err(404, "unknown_op", "", "There's nothing at that address."),
    };
    for (k, v) in rotate {
        if let Ok(v) = v.parse() {
            resp.headers_mut().insert(k, v);
        }
    }
    resp
}

async fn hello(gw: &Gateway, host: &str) -> Resp {
    match gw
        .daemon
        .once(json!({"scope": "gateway"}), "phone_info", json!({}))
        .await
    {
        Err(_) => asleep(),
        Ok(v) if v["ok"] == json!(true) => {
            let scheme = if loopback_host(host) { "http" } else { "https" };
            json_resp(
                200,
                &json!({"ok": true, "protocol": crate::PROTOCOL, "origin": format!("{scheme}://{host}"), "laptop": v["laptop"],
                        "vapid": v["vapid"], "server_time": v["server_time"], "verdicts": v["verdicts"]}),
            )
        }
        Ok(v) => reply_resp(v, &[]),
    }
}

/// How long a staged code waits for the Home Screen app to ask for it (the code's own life is five minutes).
const STAGE_LIFE: Duration = Duration::from_secs(300);
const STAGE_MAX: usize = 32;

fn code_shape(c: &str) -> Option<String> {
    let c = c.trim().to_uppercase();
    (c.len() == 8 && c.chars().all(|x| x.is_ascii_alphanumeric())).then_some(c)
}

/// `POST /v1/pair/stage {code}`: Safari, opened from the laptop's QR, leaves the code for this phone's Home Screen app. iOS keeps a
/// Home Screen app's storage apart from Safari's, and does not hand it the address it was added from, so the gateway is the go-between:
/// the code waits under the phone's tailnet address (and login) and is given once, to the next unpaired app asking from the same
/// address. It pairs nothing: the code is still single-use, short-lived, and the laptop's own yes is still needed.
async fn stage(gw: &Gateway, req: Request<Incoming>) -> Resp {
    let who = source(req.headers());
    let login = header(req.headers(), "tailscale-user-login")
        .unwrap_or("")
        .to_string();
    let body = match read_body(req, PAIR_BODY).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Ok(b) = serde_json::from_slice::<Value>(&body) else {
        return bad_json();
    };
    let Some(code) = b["code"].as_str().and_then(code_shape) else {
        return err(400, "bad_request", "", "The code is 8 letters and numbers.");
    };
    let mut g = gw.staged.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    g.retain(|_, (_, _, t)| *t > now);
    if g.len() >= STAGE_MAX && !g.contains_key(&who) {
        if let Some(oldest) = g
            .iter()
            .min_by_key(|(_, (_, _, t))| *t)
            .map(|(k, _)| k.clone())
        {
            g.remove(&oldest);
        }
    }
    g.insert(who, (login, code, now + STAGE_LIFE));
    json_resp(200, &json!({"ok": true}))
}

/// `GET /v1/pair/staged`: the code Safari left for this address, once; `null` when there is none.
fn staged(gw: &Gateway, h: &HeaderMap) -> Resp {
    let who = source(h);
    let login = header(h, "tailscale-user-login").unwrap_or("");
    let mut g = gw.staged.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    g.retain(|_, (_, _, t)| *t > now);
    let code = match g.get(&who) {
        Some((l, c, _)) if l == login => Some(c.clone()),
        _ => None,
    };
    if code.is_some() {
        g.remove(&who);
    }
    json_resp(200, &json!({"ok": true, "code": code}))
}

async fn pair(gw: &Gateway, req: Request<Incoming>) -> Resp {
    let who = source(req.headers());
    let login = header(req.headers(), "tailscale-user-login").map(str::to_string);
    if gw.lockout.locked(&who) {
        return err(
            403,
            "forbidden",
            "locked",
            "Too many wrong tries. Try again in a while.",
        );
    }
    let body = match read_body(req, PAIR_BODY).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Ok(b) = serde_json::from_slice::<Value>(&body) else {
        return bad_json();
    };
    let claim = gw
        .daemon
        .once(
            json!({"scope": "gateway"}),
            "phone_claim",
            json!({"code": b["code"], "name": b["name"], "login": login.clone().unwrap_or_default(), "ip": who}),
        )
        .await;
    let claim = match claim {
        Err(_) => return asleep(),
        Ok(v) => v,
    };
    if claim["ok"] != json!(true) {
        if matches!(
            claim["error"]["reason"].as_str(),
            Some("bad_code" | "locked")
        ) {
            gw.lockout.fail(&who);
        }
        return reply_resp(claim, &[]);
    }
    let pid = claim["pairing"].clone();
    // The laptop's own yes is waited for inside this call (up to five minutes).
    let end = Instant::now() + PAIR_WAIT;
    loop {
        match gw
            .daemon
            .once(
                json!({"scope": "gateway"}),
                "phone_pair_state",
                json!({"pairing": pid}),
            )
            .await
        {
            Err(_) => return asleep(),
            Ok(v) if v["ok"] == json!(true) && v["state"] == json!("approved") => {
                return json_resp(
                    200,
                    &json!({"ok": true, "device": v["device"], "token": v["token"]}),
                );
            }
            Ok(v) if v["ok"] == json!(true) => {}
            Ok(v) => return reply_resp(v, &[]),
        }
        if Instant::now() > end {
            return err(
                403,
                "forbidden",
                "expired",
                "Your laptop didn't answer in time.",
            );
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

async fn call_phone(gw: &Gateway, who: &Caller, op: &str, params: Value) -> Result<Value, Resp> {
    let Some(_f) = flight(gw, &who.device) else {
        return Err(err(
            429,
            "busy",
            "in_flight",
            "She's busy with your other requests. Try again in a moment.",
        ));
    };
    gw.daemon
        .once(json!({"scope": "phone", "device": who.device}), op, params)
        .await
        .map_err(|e| match e {
            Error::Down => asleep(),
            Error::Broken(m) => err(500, "internal", "", &m),
        })
}

async fn state(gw: &Gateway, who: &Caller) -> Resp {
    // The picture is taken after this id, so every later event replays on top of it.
    let last = gw.hub.ring.last_id();
    match call_phone(gw, who, "phone_state", json!({})).await {
        Ok(mut v) => {
            v["last_event"] = json!(last);
            reply_resp(v, &[])
        }
        Err(r) => r,
    }
}

async fn item(gw: &Gateway, who: &Caller, path: &str) -> Resp {
    let id = path.trim_start_matches("/v1/item/");
    if id.is_empty()
        || id.len() > 64
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return err(404, "not_found", "", "That has already been dealt with.");
    }
    match call_phone(gw, who, "phone_item", json!({"item": id})).await {
        Ok(v) => reply_resp(v, &[]),
        Err(r) => r,
    }
}

/// `POST /v1/push {subscription}`: this phone's Web Push sign-up (A33.7); the daemon checks that it names a push service.
async fn push_on(gw: &Gateway, who: &Caller, req: Request<Incoming>) -> Resp {
    let body = match read_body(req, PUSH_BODY).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Ok(b) = serde_json::from_slice::<Value>(&body) else {
        return bad_json();
    };
    match call_phone(
        gw,
        who,
        "phone_push",
        json!({"subscription": b["subscription"]}),
    )
    .await
    {
        Ok(v) => reply_resp(v, &[]),
        Err(r) => r,
    }
}

/// `DELETE /v1/push`: this phone no longer wants notifications; its sign-up is deleted.
async fn push_off(gw: &Gateway, who: &Caller) -> Resp {
    match call_phone(gw, who, "phone_push", json!({"on": false})).await {
        Ok(v) => reply_resp(v, &[]),
        Err(r) => r,
    }
}

/// `POST /v1/shortcut {text, speak?}`: one request, one answer `{said, state}`. She answers within 25 seconds or says she is still
/// working (A33.12). A Shortcut reads `said` and `state` from any answer, an error's included.
async fn shortcut(gw: &Gateway, who: &Caller, req: Request<Incoming>) -> Resp {
    // A retry of the same request (a Shortcut on a bad connection) with the same key is answered, not run again.
    let key = header(req.headers(), "idempotency-key").map(str::to_string);
    let body = match read_body(req, SHORTCUT_BODY).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Ok(b) = serde_json::from_slice::<Value>(&body) else {
        return bad_json();
    };
    let mut params = json!({"text": b["text"]});
    if b["speak"].is_string() {
        params["speak"] = b["speak"].clone();
    }
    if let Some(k) = key {
        params["idempotency_key"] = json!(k);
    }
    match call_phone(gw, who, "phone_shortcut", params).await {
        Ok(mut v) => {
            if v["ok"] == json!(false) && v["said"].is_null() {
                v["said"] = v["error"]["message"].clone();
            }
            if v["ok"] == json!(false) && v["state"].is_null() {
                v["state"] = json!(if v["error"]["reason"] == json!("needs_laptop") {
                    "needs_laptop"
                } else {
                    "done"
                });
            }
            reply_resp(v, &[])
        }
        Err(r) => r,
    }
}

async fn op(gw: &Gateway, who: &Caller, req: Request<Incoming>) -> Resp {
    let key = header(req.headers(), "idempotency-key").map(str::to_string);
    let body = match read_body(req, OP_BODY).await {
        Ok(b) => b,
        Err(r) => return r,
    };
    let Ok(b) = serde_json::from_slice::<Value>(&body) else {
        return bad_json();
    };
    let Some(opname) = b["op"].as_str().filter(|o| !o.is_empty() && o.len() < 64) else {
        return err(400, "bad_request", "", "Which op?");
    };
    let mut params = match &b["params"] {
        Value::Object(o) => Value::Object(o.clone()),
        Value::Null => json!({}),
        _ => return err(400, "bad_request", "", "That wasn't readable."),
    };
    if let Some(k) = key {
        params["idempotency_key"] = json!(k);
    }
    match call_phone(gw, who, opname, params).await {
        Ok(v) => {
            let mut resp = reply_resp(v.clone(), &[]);
            if v["replayed"] == json!(true) {
                resp.headers_mut()
                    .insert("Idempotent-Replay", "true".parse().expect("static"));
            }
            resp
        }
        Err(r) => r,
    }
}

// ---- the stream ---------------------------------------------------------------------------------------------------------

struct SseBody(mpsc::Receiver<Bytes>);

impl Body for SseBody {
    type Data = Bytes;
    type Error = Infallible;
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0.poll_recv(cx).map(|o| o.map(|b| Ok(Frame::data(b))))
    }
}

fn frame(id: Option<u64>, name: &str, data: &Value) -> Bytes {
    let mut s = String::new();
    if let Some(id) = id {
        s.push_str(&format!("id: {id}\n"));
    }
    s.push_str(&format!("event: {name}\ndata: {data}\n\n"));
    Bytes::from(s)
}

fn events(gw: &Arc<Gateway>, req: &Request<Incoming>, who: &Caller) -> Resp {
    let last: Option<u64> =
        header(req.headers(), "last-event-id").and_then(|v| v.trim().parse().ok());
    let hub = gw.hub.clone();
    let device = who.device.clone();
    let generation = hub.open_stream(&device);
    // Subscribed before the replay is read, so nothing falls between the two.
    let mut live = hub.events.subscribe();
    let mut close = hub.close.subscribe();
    let replay = last.map(|n| hub.ring.since(n));
    let (tx, rx) = mpsc::channel::<Bytes>(128);
    let (gw2, token, ping) = (gw.clone(), who.token.clone(), gw.settings.ping);
    tokio::spawn(async move {
        let mut sent: u64 = last.unwrap_or(0);
        if tx.send(Bytes::from("retry: 2000\n\n")).await.is_err() {
            return;
        }
        match replay {
            Some(Replay::Resync) => {
                if tx.send(frame(None, "resync", &json!({}))).await.is_err() {
                    return;
                }
                sent = hub.ring.last_id();
            }
            Some(Replay::Events(list)) => {
                for e in list {
                    sent = sent.max(e.id);
                    if tx.send(frame(Some(e.id), &e.name, &e.data)).await.is_err() {
                        return;
                    }
                }
            }
            None => sent = hub.ring.last_id(),
        }
        let mut pings = tokio::time::interval(ping);
        pings.tick().await;
        let mut recheck = tokio::time::interval(RECHECK);
        recheck.tick().await;
        loop {
            tokio::select! {
                ev = live.recv() => match ev {
                    Ok(e) => {
                        if e.id > sent {
                            sent = e.id;
                            if tx.send(frame(Some(e.id), &e.name, &e.data)).await.is_err() { break; }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if tx.send(frame(None, "resync", &json!({}))).await.is_err() { break; }
                        sent = hub.ring.last_id();
                    }
                    Err(_) => break,
                },
                c = close.recv() => match c {
                    Ok(Close::Device(d)) if d == device => break,
                    Ok(Close::All) => break,
                    Ok(Close::Replaced(d, g)) if d == device && g > generation => break,
                    Err(broadcast::error::RecvError::Closed) => break,
                    _ => {}
                },
                _ = pings.tick() => {
                    if tx.send(Bytes::from(":ping\n\n")).await.is_err() { break; }
                }
                _ = recheck.tick() => {
                    // A removed phone is cut off even if the gateway missed the daemon's word.
                    let r = gw2.daemon.once(json!({"scope": "gateway"}), "phone_auth", json!({"token": token, "listener": "phone"})).await;
                    if matches!(&r, Ok(v) if v["ok"] != json!(true)) { break; }
                }
            }
        }
        hub.close_stream(&device, generation);
    });
    Response::builder()
        .status(200)
        .header("Content-Type", "text/event-stream; charset=utf-8")
        .header("Cache-Control", "no-cache, no-transform")
        .header("X-Accel-Buffering", "no")
        .body(SseBody(rx).boxed_unsync())
        .unwrap_or_else(|_| asleep())
}

/// Follows the daemon's phone events for good: they are numbered here and sent to every open stream. A dropped
/// connection (the daemon restarted, the laptop slept) tells the phones, and the way back asks them to reload.
pub async fn follow(gw: Arc<Gateway>) {
    let mut seen_before = false;
    let mut up = false;
    loop {
        if let Ok(mut s) = gw.daemon.session(json!({"scope": "gateway"})).await {
            if s.call("phone_subscribe", json!({})).await.is_ok() {
                if seen_before {
                    gw.hub.push("resync", json!({}));
                }
                seen_before = true;
                if !up || seen_before {
                    gw.hub
                        .push("presence", json!({"laptop": "online", "seen": now_ms()}));
                }
                up = true;
                loop {
                    match s.line(Duration::from_secs(3600)).await {
                        Ok(v) => match v["event"].as_str() {
                            Some("phone") => {
                                if let Some(name) = v["name"].as_str() {
                                    gw.hub.push(name, v["data"].clone());
                                }
                            }
                            Some("phone_gate") => match v["gate"]["kind"].as_str() {
                                Some("revoked") => {
                                    let _ = gw.hub.close.send(Close::Device(
                                        v["gate"]["device"].as_str().unwrap_or("").to_string(),
                                    ));
                                }
                                Some("paused") => {
                                    let _ = gw.hub.close.send(Close::All);
                                }
                                _ => {}
                            },
                            _ => {}
                        },
                        Err(Error::Broken(_)) => {}
                        Err(Error::Down) => break,
                    }
                }
            }
        }
        if up {
            up = false;
            gw.hub
                .push("presence", json!({"laptop": "asleep", "seen": now_ms()}));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

// ---- static files ----------------------------------------------------------------------------------------------------------

fn ctype(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

fn pairing_code(query: Option<&str>) -> Option<String> {
    let q = query?;
    let v = q.split('&').find_map(|kv| kv.strip_prefix("p="))?;
    (v.len() == 8
        && v.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
    .then(|| v.to_string())
}

async fn static_file(gw: &Gateway, path: &str, query: Option<&str>) -> Resp {
    let rel = path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    // Only plain names under the folder: no `..`, no absolute parts, no hidden files.
    let clean = Path::new(rel).components().all(
        |c| matches!(c, std::path::Component::Normal(n) if !n.to_string_lossy().starts_with('.')),
    );
    if !clean {
        return full(404, "text/plain", b"Not found".to_vec(), &[]);
    }
    let file = gw.settings.static_dir.join(rel);
    let Ok(mut data) = tokio::fs::read(&file).await else {
        return full(404, "text/plain", b"Not found".to_vec(), &[]);
    };
    let mut headers: Vec<(&'static str, String)> = vec![
        ("Cache-Control", "no-cache".into()),
        ("Content-Security-Policy", CSP.into()),
    ];
    if rel == "sw.js" {
        headers.push(("Service-Worker-Allowed", "/".into()));
    }
    // The manifest asked for with a pairing code starts the installed app with it (`#p=CODE`): only a code of eight
    // letters and digits is ever put back, nothing else of the query is echoed.
    if rel == "manifest.webmanifest" {
        if let Some(code) = pairing_code(query) {
            if let Ok(mut m) = serde_json::from_slice::<Value>(&data) {
                m["start_url"] = json!(format!("/#p={code}"));
                data = serde_json::to_vec(&m).unwrap_or(data);
                headers.retain(|(k, _)| *k != "Cache-Control");
                headers.push(("Cache-Control", "no-store".into()));
            }
        }
    }
    full(200, ctype(&file), data, &headers)
}

// ---- serving ---------------------------------------------------------------------------------------------------------------

/// Serves `gw` on `listener` until the task is dropped.
pub async fn serve(gw: Arc<Gateway>, listener: UnixListener) {
    tokio::spawn(follow(gw.clone()));
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let gw = gw.clone();
        tokio::spawn(async move {
            let svc = service_fn(move |req| {
                let gw = gw.clone();
                async move { Ok::<_, Infallible>(route(gw, req).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_WAIT)
                .keep_alive(true)
                .serve_connection(TokioIo::new(stream), svc)
                .await;
        });
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut m = HeaderMap::new();
        for (k, v) in pairs {
            m.insert(
                hyper::header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                v.parse().unwrap(),
            );
        }
        m
    }

    #[test]
    fn the_source_is_the_last_forwarded_address_the_one_tailscale_appended() {
        let h = headers(&[("x-forwarded-for", "9.9.9.9, 100.64.0.7")]);
        assert_eq!(source(&h), "100.64.0.7");
        let h = headers(&[("x-forwarded-for", "100.64.0.7")]);
        assert_eq!(source(&h), "100.64.0.7");
        let h = headers(&[("tailscale-user-login", "me@example.com")]);
        assert_eq!(source(&h), "me@example.com");
    }

    #[test]
    fn a_staged_code_has_the_shape_of_a_code() {
        assert_eq!(code_shape(" k7qm4d2x "), Some("K7QM4D2X".to_string()));
        for bad in ["", "K7QM4D2", "K7QM4D2XZ", "K7QM-D2X", "<script>"] {
            assert_eq!(code_shape(bad), None, "{bad}");
        }
    }

    #[test]
    fn behind_tailscale_serve_the_forwarded_name_is_the_one_asked_for() {
        // what `tailscale serve` sends to a unix target
        let h = headers(&[
            ("host", "localhost"),
            ("x-forwarded-host", "laptop.tail.ts.net:8443"),
        ]);
        assert_eq!(effective_host(&h), "laptop.tail.ts.net:8443");
        // a forwarded name is taken only when Host is a loopback name: any other Host stands
        let h = headers(&[
            ("host", "evil.example"),
            ("x-forwarded-host", "laptop.tail.ts.net:8443"),
        ]);
        assert_eq!(effective_host(&h), "evil.example");
        // no forwarded name: Host as it is (a local trial through the socket)
        let h = headers(&[("host", "localhost")]);
        assert_eq!(effective_host(&h), "localhost");
        // an empty or comma list takes the first name
        let h = headers(&[
            ("host", "127.0.0.1:1"),
            ("x-forwarded-host", "a.ts.net:8443, b"),
        ]);
        assert_eq!(effective_host(&h), "a.ts.net:8443");
    }
}
