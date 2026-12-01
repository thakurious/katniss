//! The phone (PLAN A33, D67) in the daemon: the gate every phone call passes, pairing, the devices, and what the
//! gateway (a separate process, `katniss-gateway`) may ask. The gateway judges nothing: it speaks the socket as
//! `hello {scope: "gateway"}` for what comes before a device is known (its token, a pairing code, the event stream)
//! and as `hello {scope: "phone", device}` for a device's own calls. The daemon decides, default-deny, from the verdict
//! of every op (`katniss_core::phone::verdict`): `allow` runs, `tap` and `slide` become a preview the person confirms on
//! the phone (a tap is their yes, D31, claimed once; the model never confirms), `laptop` is refused in words.

pub mod events;
pub mod notify;
pub mod push;
pub mod shortcut;
mod today;
mod view;
mod voice;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use katniss_core::capabilities::Target;
use katniss_core::config::Config;
use katniss_core::phone::{self as core, Verdict};
use katniss_core::proto::{self, Code, Request};
use serde_json::{json, Map, Value};

use crate::assistant;
use crate::assistant::phone_view as pv;
use crate::state::{now, Daemon};

type Tx = tokio::sync::mpsc::UnboundedSender<Value>;

#[derive(Default)]
struct Phone {
    limiter: core::Limiter,
    idem: core::IdemTable,
    /// A pause ends at this time (seconds); 0: not paused.
    paused_until: AtomicI64,
    /// The token minted at the laptop's yes, kept until the waiting phone collects it once: pairing id → (device, token, when).
    minted: Mutex<HashMap<i64, (core::Device, String, i64)>>,
    /// The held question each pairing put to the person (so another way of answering takes it off the list).
    asks: Mutex<HashMap<i64, u64>>,
    /// The gateway's connections that follow the phone's events.
    gateways: Mutex<Vec<Tx>>,
    /// Source of the number of op calls, for tests and `phone status`.
    calls: AtomicI64,
}

static PHONE: LazyLock<Phone> = LazyLock::new(Phone::default);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn config(d: &Daemon) -> Config {
    katniss_core::settings::load(&d.paths).unwrap_or_default()
}

// ---- replies ---------------------------------------------------------------------------------------------------------

fn fail(id: u64, code: Code, reason: &str, message: &str) -> Value {
    proto::err_reason(Some(id), code, message, reason)
}

fn refuse_laptop(id: u64) -> Value {
    let mut v = fail(id, Code::Forbidden, "needs_laptop", core::NEEDS_LAPTOP);
    v["error"]["detail"] = json!(core::NEEDS_LAPTOP_DETAIL);
    v
}

/// §1.6: whatever leaves the daemon for a phone has been through redaction (strings anywhere in the reply).
pub fn redact_value(v: &mut Value) {
    match v {
        Value::String(s) => {
            let r = katniss_core::redact::redact(s);
            if r.changed() {
                *s = r.text;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(redact_value),
        Value::Object(o) => o.values_mut().for_each(redact_value),
        _ => {}
    }
}

// ---- who may call, and the verdict ---------------------------------------------------------------------------------------

/// The verdict of a call she makes during a phone turn, Katniss's op or the panel's.
pub fn verdict_of_target(target: Target, op: &str, params: &Map<String, Value>) -> Verdict {
    match target {
        Target::Katniss => verdict_of_call(op, params),
        Target::Panel => core::verdict(Target::Panel, op, None),
    }
}

/// The verdict of a call by its capability (with its variant), default-deny.
pub fn verdict_of_call(op: &str, params: &Map<String, Value>) -> Verdict {
    let c = assistant::capability_of(Target::Katniss, op, params);
    match c {
        Some(c) => core::verdict(Target::Katniss, op, c.variant),
        None => core::verdict(Target::Katniss, op, None),
    }
}

/// The paired phone app has full control (`phone.full_control`, the human's decision 2026-12-01): no phone-only limit. A Siri Shortcut's
/// token and the watch never do, and the two ops that make a phone trusted (starting a pairing and approving one) stay at the laptop.
pub fn full_control(d: &Daemon) -> bool {
    config(d).phone.full_control
}

const TRUST_ROOT: &[&str] = &["phone_pair", "phone_approve"];

/// The verdict of a direct call from a phone: the op itself, a panel op through `panel_call`.
fn verdict_of_direct(full: bool, kind: &str, op: &str, params: &Map<String, Value>) -> Verdict {
    let limited = verdict_of_direct_limited(kind, op, params);
    if full && kind == core::KIND_APP && !TRUST_ROOT.contains(&op) {
        // A change the person asks for by a press runs, as it does at the laptop. What is a proposal by its nature (something for another
        // service, drafted for a yes) stays a preview, now confirmed by a tap whatever it is: ↵ at the laptop, a tap here.
        return if op == "remote_propose" {
            match limited {
                Verdict::Laptop | Verdict::Slide => Verdict::Tap,
                v => v,
            }
        } else {
            Verdict::Allow
        };
    }
    limited
}

/// The same without full control.
fn verdict_of_direct_limited(kind: &str, op: &str, params: &Map<String, Value>) -> Verdict {
    if op == "panel_call" {
        let inner = params
            .get("panel_op")
            .or_else(|| params.get("op"))
            .and_then(Value::as_str)
            .unwrap_or("");
        return core::verdict_for(kind, Target::Panel, inner, None);
    }
    if op == "remote_propose" {
        let v = core::tool_verdict(params.get("tool").and_then(Value::as_str).unwrap_or(""));
        // The watch has no slide: what would need one is the laptop's.
        return if kind == core::KIND_WATCH && v == Verdict::Slide {
            Verdict::Laptop
        } else {
            v
        };
    }
    let c = assistant::capability_of(Target::Katniss, op, params);
    core::verdict_for(kind, Target::Katniss, op, c.and_then(|c| c.variant))
}

/// Whether the phone may reach her at all now: on, not paused. `Err` is the reason and the words.
fn open_for_business(d: &Daemon) -> Result<(), (&'static str, &'static str)> {
    if !config(d).phone.enabled {
        return Err(("disabled", "The phone is switched off at your laptop."));
    }
    let until = PHONE.paused_until.load(Ordering::SeqCst);
    if until > now() {
        return Err(("paused", "The phone is paused. Resume it at your laptop."));
    }
    Ok(())
}

/// The device's words for the audit: the op and how it ended.
fn audit(d: &Daemon, device: &str, op: &str, class: &str, reply: &Value) {
    let outcome = if reply["ok"] == json!(true) {
        "ok"
    } else {
        reply["error"]["code"].as_str().unwrap_or("error")
    };
    // A Shortcut's answer is her words about what the person asked: the log keeps only how it ended (done, preview, ...).
    let words = if op == "phone_shortcut" {
        reply["state"].as_str().unwrap_or("")
    } else {
        reply["said"]
            .as_str()
            .or_else(|| reply["error"]["message"].as_str())
            .unwrap_or("")
    };
    core::audit(
        &d.db(),
        device,
        op,
        class,
        outcome,
        &katniss_core::redact::redact(words).text,
        now(),
    );
}

// ---- gateway connections ------------------------------------------------------------------------------------------------

/// `hello {scope: "gateway"}`: what the gateway may ask before a device is known.
pub fn gateway_call(d: &Arc<Daemon>, req: &Request, tx: &Tx) -> Value {
    let (id, p) = (req.id, &req.params);
    let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
    match req.op.as_str() {
        "phone_info" => proto::ok(
            id,
            json!({"laptop": hostname(), "server_time": now() * 1000, "verdicts": core::table_with(config(d).phone.full_control),
                   "enabled": config(d).phone.enabled, "login_header": config(d).phone.login_header,
                   "host": config(d).phone.host, "static_dir": config(d).phone.static_dir,
                   // The public half of this laptop's push key: what a phone subscribes to (RFC 8292). Empty when the phone
                   // is switched off or the key can't be made.
                   "vapid": if config(d).phone.enabled {
                       push::vapid(&d.paths.data_dir).map(|v| v.public_b64()).unwrap_or_default()
                   } else { String::new() }}),
        ),
        "phone_auth" => {
            let cfg = config(d);
            if let Err((reason, words)) = open_for_business(d) {
                return fail(id, Code::Forbidden, reason, words);
            }
            let login = p.get("login").and_then(Value::as_str);
            let r = core::authenticate(
                &d.db(),
                s("token"),
                login,
                s("ip"),
                &cfg.phone.login_header,
                cfg.phone.token_days,
                now(),
            );
            match r {
                // A token is good only on its own listener (the phone's socket, or the watch's: A33.11b).
                Ok(a)
                    if !core::listener_ok(
                        &a.device.kind,
                        p.get("listener").and_then(Value::as_str).unwrap_or("phone"),
                    ) =>
                {
                    // The watch's token on the phone's door is a removed phone, as before; the Shortcut's token and the app's are
                    // not each other's: each opens its own door only, and the words say so.
                    if a.device.kind == core::KIND_WATCH {
                        return fail(id, Code::Forbidden, "revoked", "This phone was removed.");
                    }
                    fail(
                        id,
                        Code::Forbidden,
                        "wrong_token",
                        "That token belongs to another door: the Shortcut's token only works for the Shortcut, and the app's only in the app.",
                    )
                }
                Ok(a) => proto::ok(
                    id,
                    json!({"device": a.device.to_json(Some(&a.device.id)), "kind": a.device.kind,
                           "rotated": a.rotated}),
                ),
                Err(core::AuthError::Revoked) => {
                    fail(id, Code::Forbidden, "revoked", "This phone was removed.")
                }
                Err(core::AuthError::LoginMismatch | core::AuthError::LoginMissing) => fail(
                    id,
                    Code::Forbidden,
                    "login",
                    "This phone isn't signed in to the tailnet as the person who paired it.",
                ),
            }
        }
        "phone_claim" => {
            if let Err((reason, words)) = open_for_business(d) {
                return fail(id, Code::Forbidden, reason, words);
            }
            let r = core::claim(&d.db(), s("code"), s("name"), s("login"), s("ip"), now());
            match r {
                core::Claim::Asked { id: pid } => {
                    ask_the_person(d, pid);
                    proto::ok(id, json!({"pairing": pid, "state": "asking"}))
                }
                core::Claim::Bad { tries_left } => fail(
                    id,
                    Code::Forbidden,
                    "bad_code",
                    &format!("That code isn't right. {tries_left} tries left."),
                ),
                core::Claim::Locked => fail(
                    id,
                    Code::Forbidden,
                    "locked",
                    "That code no longer works. Ask her for a new one at the laptop.",
                ),
                core::Claim::Expired => fail(
                    id,
                    Code::Forbidden,
                    "expired",
                    "That code ran out. Ask her for a new one at the laptop.",
                ),
            }
        }
        "phone_pair_state" => {
            let Some(pid) = p.get("pairing").and_then(Value::as_i64) else {
                return fail(id, Code::BadRequest, "", "\"pairing\" is required");
            };
            pair_state(d, id, pid)
        }
        "phone_subscribe" => {
            lock(&PHONE.gateways).push(tx.clone());
            proto::ok(id, json!({"subscribed": "phone"}))
        }
        _ => fail(
            id,
            Code::Forbidden,
            "gateway",
            "the gateway may only authenticate a phone, take a pairing code and follow the stream",
        ),
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "your laptop".into())
}

/// A phone sent the right code: the laptop must say yes. The question is held for the person (the Island, the console)
/// and answered with `phone_approve` (`katniss phone approve`, or the confirm card).
fn ask_the_person(d: &Arc<Daemon>, pairing: i64) {
    let Some(p) = core::pairing(&d.db(), pairing) else {
        return;
    };
    let from = if p.login.is_empty() {
        String::new()
    } else {
        format!(" as {}", p.login)
    };
    let q = format!(
        "A phone named {} is pairing{from}, from {}. Allow?",
        p.name,
        if p.ip.is_empty() {
            "your tailnet"
        } else {
            &p.ip
        }
    );
    let mut params = Map::new();
    params.insert("pairing".into(), json!(pairing));
    params.insert("yes".into(), json!(true));
    let r = assistant::hold(0, Target::Katniss, "phone_approve", params, q);
    if let Some(h) = r["held"].as_u64() {
        lock(&PHONE.asks).insert(pairing, h);
    }
    assistant::engine::attention_changed();
}

fn pair_state(d: &Arc<Daemon>, id: u64, pid: i64) -> Value {
    let Some(p) = core::pairing(&d.db(), pid) else {
        return fail(id, Code::NotFound, "", "there's no such pairing");
    };
    match p.state.as_str() {
        "approved" => match lock(&PHONE.minted).remove(&pid) {
            Some((dev, token, _)) => proto::ok(
                id,
                json!({"state": "approved", "device": {"id": dev.id, "name": dev.name}, "token": token}),
            ),
            None => fail(
                id,
                Code::Forbidden,
                "taken",
                "That pairing was already completed.",
            ),
        },
        "declined" => fail(id, Code::Forbidden, "declined", "Your laptop said no."),
        "claimed" if now() < p.expires_at + core::CODE_LIFE_SECS => {
            proto::ok(id, json!({"state": "asking"}))
        }
        _ => fail(
            id,
            Code::Forbidden,
            "expired",
            "Your laptop didn't answer in time.",
        ),
    }
}

// ---- the laptop's side: `phone {action}` ------------------------------------------------------------------------------

/// `phone_approve {pairing, yes}`: the laptop's own yes (or no) to a phone that is pairing.
pub fn approve(d: &Arc<Daemon>, p: &Map<String, Value>) -> crate::ops::OpResult {
    let Some(pid) = p.get("pairing").and_then(Value::as_i64) else {
        return Err((
            Code::BadRequest,
            "\"pairing\" (the number `katniss phone list` shows) is required".into(),
        ));
    };
    let yes = p.get("yes").and_then(Value::as_bool).unwrap_or(true);
    // The token is kept under this lock from the moment the device exists, so a phone polling for the outcome that sees
    // "approved" always finds it (it waits for the lock rather than for a token that isn't stored yet).
    let mut minted = lock(&PHONE.minted);
    let r = core::answer(&d.db(), pid, yes, now()).map_err(|e| (Code::BadRequest, e))?;
    if let Some(h) = lock(&PHONE.asks).remove(&pid) {
        let _ = assistant::take(h);
    }
    assistant::engine::attention_changed();
    match r {
        Some((dev, token)) => {
            minted.insert(pid, (dev.clone(), token, now()));
            drop(minted);
            // The phones already paired are told (a new phone is a thing to notice, A33.10).
            let others: Vec<String> = core::devices(&d.db())
                .into_iter()
                .filter(|x| x.kind == core::KIND_APP && x.id != dev.id)
                .map(|x| x.id)
                .collect();
            if !others.is_empty() {
                notify::notice(
                    &format!("notice-pair-{}", dev.id),
                    "New phone",
                    &format!("A phone named {} was paired with your laptop.", dev.name),
                    &others,
                );
            }
            Ok(json!({"device": dev.to_json(None), "said": format!("{} is paired.", dev.name)}))
        }
        None => Ok(json!({"declined": true, "said": "I told the phone no."})),
    }
}

/// The person said no in the confirm card: the pairing is declined (the phone is told at once, not after five minutes).
pub fn decline(d: &Arc<Daemon>, params: &Map<String, Value>) {
    let mut p = params.clone();
    p.insert("yes".into(), json!(false));
    let _ = approve(d, &p);
}

/// The ops of the `phone` tool at the laptop, and (through [`call`]) the app's own flat ones.
pub fn op(d: &Arc<Daemon>, p: &Map<String, Value>) -> crate::ops::OpResult {
    let action = p.get("action").and_then(Value::as_str).unwrap_or("");
    laptop_action(d, action, p, None)
}

fn only_device(d: &Daemon, which: Option<&str>) -> Result<core::Device, (Code, String)> {
    let conn = d.db();
    match which {
        Some(w) if !w.is_empty() => core::find_device(&conn, w).map_err(|e| (Code::NotFound, e)),
        _ => {
            let apps: Vec<core::Device> = core::devices(&conn)
                .into_iter()
                .filter(|x| x.kind == "app")
                .collect();
            match apps.len() {
                1 => Ok(apps.into_iter().next().expect("one")),
                0 => Err((Code::NotFound, "no phone is paired".into())),
                _ => Err((
                    Code::BadRequest,
                    "more than one phone is paired: name it".into(),
                )),
            }
        }
    }
}

fn pair_reply(d: &Daemon) -> crate::ops::OpResult {
    let (code, ends) =
        core::issue_code(&d.db(), now()).map_err(|e| (Code::Internal, e.to_string()))?;
    let cfg = config(d);
    let url = served_url(&cfg).map(|u| format!("{u}/#p={code}"));
    let qr = url.as_deref().and_then(qr_svg);
    Ok(
        json!({"code": code, "shown": core::show_code(&code), "expires_at": ends, "url": url, "qr_svg": qr,
              "said": format!("Your code is {}. It works for five minutes, once. When the phone sends it I will ask you to allow it.", core::show_code(&code))}),
    )
}

/// `https://<host>` for the QR and the pairing link: the served name (with its port, as the address bar shows it).
pub fn served_url(cfg: &Config) -> Option<String> {
    let h = cfg.phone.host.trim();
    if h.is_empty() {
        None
    } else {
        Some(format!("https://{h}"))
    }
}

/// The QR as SVG, from the installed `qrencode` (no new dependency); `None` when it is missing.
pub fn qr_svg(text: &str) -> Option<String> {
    let bin = std::env::var("KATNISS_QRENCODE_BIN").unwrap_or_else(|_| "qrencode".into());
    let out = std::process::Command::new(bin)
        .args(["-t", "SVG", "-o", "-", text])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
        .filter(|s| s.contains("<svg"))
}

fn laptop_action(
    d: &Arc<Daemon>,
    action: &str,
    p: &Map<String, Value>,
    me: Option<&core::Device>,
) -> crate::ops::OpResult {
    let s = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
    match action {
        "pair" => pair_reply(d),
        "list" => {
            let conn = d.db();
            let devs: Vec<Value> = core::devices(&conn)
                .iter()
                .map(|x| x.to_json(None))
                .collect();
            let asking: Vec<Value> = core::asking(&conn, now())
                .iter()
                .map(|a| json!({"pairing": a.id, "name": a.name, "login": a.login, "ip": a.ip}))
                .collect();
            let said = match (devs.len(), asking.len()) {
                (0, 0) => "No phone is paired.".to_string(),
                (n, 0) => format!("{n} phone{} paired.", if n == 1 { " is" } else { "s are" }),
                (n, a) => format!("{n} paired, and {a} waiting for your yes."),
            };
            Ok(
                json!({"devices": devs, "asking": asking, "paused": PHONE.paused_until.load(Ordering::SeqCst) > now(), "said": said}),
            )
        }
        "revoke" => {
            let dev = match me {
                Some(m) => m.clone(),
                None => only_device(d, s("device").as_deref())?,
            };
            revoke_device(d, &dev);
            Ok(json!({"revoked": dev.id, "said": format!("{} was removed.", dev.name)}))
        }
        "pause" => {
            let minutes = p
                .get("minutes")
                .and_then(Value::as_i64)
                .unwrap_or(60)
                .clamp(1, 7 * 24 * 60);
            let until = now() + minutes * 60;
            PHONE.paused_until.store(until, Ordering::SeqCst);
            notify_gateways(json!({"kind": "paused", "until": until}));
            Ok(
                json!({"until": until, "undo": {"op": "phone", "params": {"action": "resume"}},
                      "said": format!("The phone is paused for {minutes} minutes.")}),
            )
        }
        "resume" => {
            PHONE.paused_until.store(0, Ordering::SeqCst);
            Ok(json!({"said": "The phone can reach me again."}))
        }
        "state" => {
            let dev = match me {
                Some(m) => Some(m.clone()),
                None => only_device(d, s("device").as_deref()).ok(),
            };
            let mut v = view::state(d, dev.as_ref());
            v["said"] = json!("Here is what is on your phone.");
            Ok(v)
        }
        "set" => {
            let dev = match me {
                Some(m) => m.clone(),
                None => only_device(d, s("device").as_deref())?,
            };
            let key = s("key").ok_or((Code::BadRequest, "\"key\" is required".to_string()))?;
            let value = p.get("value").cloned().unwrap_or(Value::Null);
            let before = core::settings_of(&dev);
            let old = match key.split_once('.') {
                Some((a, b)) => before[a][b].clone(),
                None => before[key.as_str()].clone(),
            };
            let settings = core::set_setting(&d.db(), &dev.id, &key, &value)
                .map_err(|e| (Code::BadRequest, e))?;
            Ok(
                json!({"settings": settings, "undo": {"op": "phone_set", "params": {"key": key, "value": old}},
                      "said": "Done."}),
            )
        }
        "rename" => {
            let dev = match me {
                Some(m) => m.clone(),
                None => only_device(d, s("device").as_deref())?,
            };
            let name = s("name").ok_or((Code::BadRequest, "\"name\" is required".to_string()))?;
            if !core::rename(&d.db(), &dev.id, &name) {
                return Err((Code::BadRequest, "Give the phone a name.".into()));
            }
            Ok(
                json!({"name": name.trim(), "undo": {"op": "phone_rename", "params": {"name": dev.name}},
                      "said": format!("Named it {}.", name.trim())}),
            )
        }
        "test" => {
            let dev = match me {
                Some(m) => m.clone(),
                None => only_device(d, s("device").as_deref())?,
            };
            match tokio::task::block_in_place(|| notify::test(d, &dev)) {
                Ok(said) => Ok(json!({"sent": true, "said": said})),
                Err((_, words)) => Err((Code::NotReady, words.to_string())),
            }
        }
        "token" => match me {
            // The app asks for its own Shortcut token: shown once, to the person holding the phone.
            Some(m) => token_for(d, m, p, false),
            // Her own tool call is told where to get it and never sees it (`phone_token` at the socket is the person's, and
            // `persons_only` keeps it from her connection).
            None => Ok(
                json!({"said": "The Shortcut's token is a secret, so I never see it. Open the app's Settings, then Siri shortcut, and tap Copy token; or run `katniss phone token` at a terminal. A new one ends the old one."}),
            ),
        },
        "push" => {
            let dev = match me {
                Some(m) => m.clone(),
                None => only_device(d, s("device").as_deref())?,
            };
            if let Some(raw) = p.get("subscription") {
                // Only the phone's own app signs itself up: the subscription is its secret.
                if me.is_none() {
                    return Err((
                        Code::Forbidden,
                        "Only the phone itself can turn notifications on: iOS asks there.".into(),
                    ));
                }
                let sub = push::Subscription::parse(raw, &config(d).phone.push_hosts)
                    .map_err(|e| (Code::BadRequest, e))?;
                if push::vapid(&d.paths.data_dir).is_none() {
                    return Err((
                        Code::Internal,
                        "I couldn't make the key notifications need.".into(),
                    ));
                }
                if !push::store(&d.db(), &dev.id, &sub) {
                    return Err((Code::NotFound, "That phone isn't paired any more.".into()));
                }
                Ok(
                    json!({"subscribed": true, "service": sub.service(), "undo": {"op": "phone_push", "params": {"on": false}},
                          "said": "Notifications are on for this phone."}),
                )
            } else if p.get("on").and_then(Value::as_bool) == Some(false) {
                let had = push::clear(&d.db(), &dev.id);
                Ok(
                    json!({"subscribed": false, "said": if had { format!("Notifications are off for {}.", dev.name) } else { "Notifications were already off.".to_string() }}),
                )
            } else {
                Err((
                    Code::NotReady,
                    "Turning notifications on needs the phone itself: iOS asks there. In the app: Settings, Notifications, Allow."
                        .into(),
                ))
            }
        }
        other => Err((Code::BadRequest, format!("phone doesn't know {other:?}"))),
    }
}

/// A Shortcut token for the app `app` (A33.12): 256 random bits, shown once and kept only as a hash; a new one ends the old one.
/// `off` ends it and makes none. The reply carries what the Shortcut needs: the address, the whole header, a QR of the token.
fn token_for(
    d: &Arc<Daemon>,
    app: &core::Device,
    p: &Map<String, Value>,
    from_laptop: bool,
) -> crate::ops::OpResult {
    if app.kind != core::KIND_APP {
        return Err((
            Code::Forbidden,
            "Only a paired phone makes a Shortcut token.".into(),
        ));
    }
    if p.get("off").and_then(Value::as_bool) == Some(true) {
        let all = core::shortcuts_of(&d.db(), &app.id);
        for sc in &all {
            revoke_device(d, sc);
        }
        return Ok(
            json!({"revoked": all.len(), "said": if all.is_empty() { "No Shortcut token was on." } else { "The Shortcut can't reach me any more." }}),
        );
    }
    let (dev, token) =
        core::mint_shortcut(&d.db(), app, now()).map_err(|e| (Code::Internal, e.to_string()))?;
    let cfg = config(d);
    let url = served_url(&cfg).map(|u| format!("{u}/v1/shortcut"));
    if from_laptop {
        // Made at the laptop: the phone it was made for is told, so a token it did not ask for is noticed (A33.10).
        notify::notice(
            &format!("notice-token-{}", dev.id),
            "Shortcut token",
            "A Siri shortcut token was made for this phone at your laptop. If that wasn't you, remove it in Settings.",
            std::slice::from_ref(&app.id),
        );
    }
    Ok(
        json!({"token": token, "header": format!("Bearer {token}"), "url": url, "device": dev.to_json(None),
              "qr_svg": qr_svg(&token),
              "said": "Here is the Shortcut's token. It is shown once. A new one ends the old one."}),
    )
}

/// `phone_token` from the laptop's own socket (`katniss phone token`): the person's, never hers.
pub fn token_op(d: &Arc<Daemon>, p: &Map<String, Value>) -> crate::ops::OpResult {
    let app = only_device(d, p.get("device").and_then(Value::as_str))?;
    token_for(d, &app, p, true)
}

/// Deletes the device's token and subscription; the gateway drops its streams within a second; its next call is a 401.
fn revoke_device(d: &Arc<Daemon>, dev: &core::Device) {
    core::revoke(&d.db(), &dev.id, now());
    notify_gateways(json!({"kind": "revoked", "device": dev.id}));
}

fn notify_gateways(v: Value) {
    let line = json!({"event": "phone_gate", "gate": v});
    lock(&PHONE.gateways).retain(|g| g.send(line.clone()).is_ok());
}

/// Called by the events task: one phone event for every gateway that follows.
pub(crate) fn broadcast(name: &str, data: Value) {
    let line = json!({"event": "phone", "name": name, "data": data});
    lock(&PHONE.gateways).retain(|g| g.send(line.clone()).is_ok());
}

// ---- a device's own calls --------------------------------------------------------------------------------------------

/// One call on a device's connection. `tx` is the connection's own channel (an `assistant_turn`'s events are the phone
/// stream's, not this connection's).
pub fn call(d: &Arc<Daemon>, req: &Request, tx: &Tx, device: &str) -> Value {
    let id = req.id;
    if req.op == "hello" {
        return proto::ok(id, json!({"scope": "phone"}));
    }
    if let Err((reason, words)) = open_for_business(d) {
        return fail(id, Code::Forbidden, reason, words);
    }
    let Some(dev) = core::device(&d.db(), device) else {
        return fail(id, Code::Forbidden, "revoked", "This phone was removed.");
    };
    let mut req = req.clone();
    let key = req
        .params
        .remove("idempotency_key")
        .and_then(|k| k.as_str().map(str::to_string))
        .filter(|k| !k.is_empty() && k.len() <= 128);
    let t_ms =
        now() * 1000 + i64::from(chrono::Timelike::nanosecond(&chrono::Utc::now()) / 1_000_000);
    PHONE.calls.fetch_add(1, Ordering::SeqCst);
    if !PHONE
        .limiter
        .hit(&dev.id, "ops", core::OPS_PER_MINUTE, t_ms)
        || ((matches!(req.op.as_str(), "assistant_turn" | "phone_shortcut")
            || voice::is_final(&req))
            && !PHONE
                .limiter
                .hit(&dev.id, "turns", core::TURNS_PER_MINUTE, t_ms))
    {
        let r = fail(
            id,
            Code::Busy,
            "rate_limited",
            "Slow down a little. Try again in a moment.",
        );
        audit(d, &dev.id, &req.op, "busy", &r);
        return r;
    }
    if let Some(k) = &key {
        match PHONE.idem.begin(&dev.id, k, t_ms) {
            core::Idem::Replay(mut v) => {
                v["id"] = json!(id);
                v["replayed"] = json!(true);
                return v;
            }
            core::Idem::Busy => {
                return fail(
                    id,
                    Code::Busy,
                    "in_flight",
                    "That request is still running.",
                );
            }
            core::Idem::Run => {}
        }
    }
    let mut reply = dispatch(d, &req, tx, &dev);
    if reply["ok"] == json!(true) && reply.get("said").is_none() {
        let today = d.clock.day_key(now());
        if let Some(s) = crate::said::said(&req.op, &req.params, &reply, &today) {
            reply["said"] = json!(s);
        }
    }
    redact_value(&mut reply);
    let class = if reply["error"]["reason"] == json!("needs_laptop") {
        "laptop"
    } else if reply["preview"].is_object() {
        "preview"
    } else {
        "run"
    };
    audit(d, &dev.id, &req.op, class, &reply);
    if let Some(k) = &key {
        // A failure before anything ran can be retried with the same key; a settled answer is replayed.
        if reply["ok"] == json!(false)
            && matches!(reply["error"]["code"].as_str(), Some("internal" | "io"))
        {
            PHONE.idem.forget(&dev.id, k);
        } else {
            PHONE.idem.finish(&dev.id, k, &reply);
        }
    }
    reply
}

fn dispatch(d: &Arc<Daemon>, req: &Request, tx: &Tx, dev: &core::Device) -> Value {
    let id = req.id;
    let p = &req.params;
    let s = |k: &str| p.get(k).and_then(Value::as_str);
    // The watch has none of the app's own controls (its stop, its answers to previews and questions, its settings): only a
    // request to her and the ops its verdicts allow (A33.11b).
    let app_own = req.op.starts_with("phone_")
        || matches!(
            req.op.as_str(),
            "assistant_stop"
                | "pending_confirm"
                | "pending_discard"
                | "routine_answer"
                | "leave_note"
        );
    if dev.kind == core::KIND_WATCH && app_own {
        return refuse_laptop(id);
    }
    // A Shortcut's token reaches one op: its request (A33.12). The gateway lets it nowhere else; this is the second lock.
    if dev.kind == core::KIND_SHORTCUT {
        return if req.op == "phone_shortcut" {
            shortcut::handle(d, req, dev)
        } else {
            refuse_laptop(id)
        };
    }
    if req.op == "phone_shortcut" {
        return refuse_laptop(id);
    }
    match req.op.as_str() {
        "assistant_turn" => turn(d, req, tx, dev),
        "phone_voice" => voice::handle(d, req, tx, dev),
        // The receipt's Undo (V6): the turn's own changes, while the window is open. The phone names the turn, not a conversation.
        "assistant_undo" => {
            let Some(conv) = s("turn").and_then(|tag| {
                assistant::phone_view::all_turns()
                    .into_iter()
                    .find(|t| t.tag == tag)
                    .map(|t| t.conv)
            }) else {
                return fail(id, Code::NotFound, "", "There's nothing I can undo now.");
            };
            let mut q = Map::new();
            q.insert("conversation".into(), json!(conv));
            assistant::engine::undo_op(d, id, &q)
        }
        "assistant_stop" => {
            let r = assistant::engine::stop(d, &Map::new());
            proto::ok(
                id,
                json!({"said": r["said"].as_str().unwrap_or("Stopped."), "stopped": r}),
            )
        }
        "pending_confirm" | "pending_discard" => answer(d, req, dev),
        "routine_answer" => routine_answer(d, req),
        "leave_note" => {
            let text = s("text").unwrap_or("").trim();
            if text.is_empty() {
                return fail(id, Code::BadRequest, "", "Say what to leave.");
            }
            let text: String = text.chars().take(400).collect();
            // A note on the laptop: the next thing she hears (A33.4's refusal, "Leave a note on the laptop").
            let _ = assistant::engine::note(
                0,
                &json!({"text": format!("From the phone ({}): {text}", dev.name)})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            );
            proto::ok(id, json!({"said": "I left a note on your laptop."}))
        }
        "phone_state" => {
            let mut v = view::state(d, Some(dev));
            v["id"] = json!(id);
            v["ok"] = json!(true);
            v["said"] = json!("Here is what is on your phone.");
            v
        }
        "phone_item" => match view::item(d, s("item").unwrap_or("")) {
            Some(item) => proto::ok(id, json!({"item": item})),
            None => fail(id, Code::NotFound, "", "That has already been dealt with."),
        },
        "phone_activity" => proto::ok(
            id,
            json!({"activity": core::activity(&d.db(), Some(&dev.id), 20)}),
        ),
        "phone_test" => match tokio::task::block_in_place(|| notify::test(d, dev)) {
            Ok(said) => proto::ok(id, json!({"sent": true, "said": said})),
            Err((reason, words)) => fail(id, Code::NotReady, reason, words),
        },
        "phone_set" | "phone_rename" | "phone_token" | "phone_push" | "phone_revoke" => {
            let action = req.op.trim_start_matches("phone_");
            if action == "revoke" && s("device").is_some_and(|x| x != "self" && x != dev.id) {
                return fail(
                    id,
                    Code::Forbidden,
                    "self_only",
                    "A phone can remove only itself.",
                );
            }
            let mut q = p.clone();
            if action == "token" && s("kind").is_some_and(|k| k != "shortcut") {
                return fail(
                    id,
                    Code::BadRequest,
                    "",
                    "Only the Siri shortcut has a token of its own.",
                );
            }
            q.insert("action".into(), json!(action));
            done(id, laptop_action(d, action, &q, Some(dev)), action)
        }
        op => direct(d, req, tx, dev, op),
    }
}

fn done(id: u64, r: crate::ops::OpResult, what: &str) -> Value {
    match r {
        Ok(v) => proto::ok(id, v),
        Err((Code::NotReady, m)) => fail(id, Code::NotReady, what, &m),
        Err((c, m)) => proto::err(Some(id), c, m),
    }
}

/// An op of the daemon called directly from a phone, by its verdict.
fn direct(d: &Arc<Daemon>, req: &Request, tx: &Tx, dev: &core::Device, op: &str) -> Value {
    let id = req.id;
    match verdict_of_direct(full_control(d), &dev.kind, op, &req.params) {
        Verdict::Laptop => refuse_laptop(id),
        Verdict::Allow => {
            let mut r = req.clone();
            r.params
                .insert("created_by".into(), json!(format!("phone:{}", dev.id)));
            // A local change made from the app says how to take it back, as her own do (V6): the inverse is read before the
            // change runs (a status), worked out from its answer, and offered for 30 seconds.
            let (target, uop, uparams) = undo_subject(op, &req.params);
            let before = assistant::undo::before(d, target, &uop, &uparams);
            let mut reply = crate::server::handle(d, &r, tx);
            if reply["ok"] == json!(true) && reply.get("undo").is_none_or(Value::is_null) {
                // A `panel_call` answers with the panel op's own fields at the top, as the op would.
                let inner = reply.clone();
                if let Some(u) =
                    assistant::undo::recipe(target, &uop, &uparams, &inner, before.as_ref())
                {
                    reply["undo"] = undo_json(&u);
                }
            } else if reply["ok"] == json!(true) {
                // The op said its own inverse (the director's and T3's local changes): the phone gets it in the same shape.
                let u = reply["undo"].clone();
                if let Some(o) = u["op"].as_str() {
                    reply["undo"] = json!({"label": u["label"].as_str().unwrap_or("Undo"), "op": o,
                        "params": u["params"], "until": (now() + assistant::undo::WINDOW_SECS as i64) * 1000});
                }
            }
            reply
        }
        v @ (Verdict::Tap | Verdict::Slide) => {
            let mut r = req.clone();
            r.params
                .insert("created_by".into(), json!(format!("phone:{}", dev.id)));
            // An op that makes its own preview (mail, Slack, Jira: class `outside`) is run to make it, and the preview
            // waits; any other (a recording, a merge) is not run at all: it is held, and runs only with the person's answer.
            let makes_preview = op == "remote_propose"
                || assistant::capability_of(Target::Katniss, op, &req.params)
                    .is_some_and(|c| c.class == katniss_core::capabilities::Class::Outside);
            let (pid, title, text) = if makes_preview {
                let reply = crate::server::handle(d, &r, tx);
                if reply["ok"] != json!(true) {
                    return reply;
                }
                match reply["action"].as_i64() {
                    Some(a) => (
                        format!("p{a}"),
                        reply["title"].as_str().unwrap_or("Confirm").to_string(),
                        reply["preview"].as_str().unwrap_or("").to_string(),
                    ),
                    // It answered without a preview (nothing to confirm): its answer stands.
                    None => return reply,
                }
            } else {
                let q = format!("{} Go ahead?", op.replace('_', " "));
                let mut params = req.params.clone();
                params.remove("created_by");
                let held = assistant::hold(0, Target::Katniss, op, params, q.clone());
                (
                    format!("h{}", held["held"].as_u64().unwrap_or(0)),
                    q.clone(),
                    q,
                )
            };
            let slide = !(full_control(d) && dev.kind == core::KIND_APP)
                && (v == Verdict::Slide || core::irreversible(op));
            let preview = view::preview(
                &pid,
                op,
                if slide { Verdict::Slide } else { Verdict::Tap },
                &title,
                &text,
                Some("Leaves your laptop"),
            );
            broadcast(
                "assistant",
                json!({"kind": "preview", "preview": preview.clone()}),
            );
            proto::ok(
                id,
                json!({"preview": preview, "said": if slide { "That can't be taken back, so I need your slide." } else { "I wrote it. Look it over, then tap Yes." }}),
            )
        }
    }
}

/// Which op the undo of a direct call is worked out from: the op itself, or the panel op inside a `panel_call`.
fn undo_subject(op: &str, params: &Map<String, Value>) -> (Target, String, Map<String, Value>) {
    if op == "panel_call" {
        let inner = params
            .get("panel_op")
            .or_else(|| params.get("op"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let p = params
            .get("params")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        return (Target::Panel, inner.to_string(), p);
    }
    (Target::Katniss, op.to_string(), params.clone())
}

/// An undo as the app presses it: `{label, op, params, until}`. A panel op's inverse goes back through `panel_call`.
fn undo_json(u: &assistant::undo::Undo) -> Value {
    let (op, params) = if u.target == Target::Panel {
        ("panel_call", json!({"panel_op": u.op, "params": u.params}))
    } else {
        (u.op.as_str(), u.params.clone())
    };
    json!({"label": "Undo", "what": u.label, "op": op, "params": params,
           "until": (now() + assistant::undo::WINDOW_SECS as i64) * 1000})
}

/// `assistant_turn {text, topic?, source}`: a typed request. The reply is at once; her work arrives on the stream.
fn turn(d: &Arc<Daemon>, req: &Request, tx: &Tx, dev: &core::Device) -> Value {
    let id = req.id;
    let text = req
        .params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if text.is_empty() {
        return fail(id, Code::BadRequest, "", "Say or type something first.");
    }
    if text.chars().count() > 8000 {
        return fail(
            id,
            Code::BadRequest,
            "",
            "That's too long for the phone. Keep it under eight thousand characters.",
        );
    }
    if text.chars().count() > 2000 {
        return fail(
            id,
            Code::BadRequest,
            "",
            "A request is at most 2000 characters.",
        );
    }
    let cfg = config(d);
    let tag = format!(
        "p{}-{}",
        &dev.id[2.min(dev.id.len())..],
        core::hex(&core::random_bytes(4))
    );
    let source = if req.params.get("source").and_then(Value::as_str) == Some("phone_voice") {
        "phone_voice"
    } else {
        "phone"
    };
    let mut p = Map::new();
    p.insert("text".into(), json!(text));
    p.insert("source".into(), json!(source));
    // Her replies don't speak aloud in the room unless the person turned that on for this phone (A33.4; "speak_laptop", a switch in the
    // app that takes effect on the next request). The laptop's own `assistant.speak` still has the last word.
    p.insert(
        "speak".into(),
        json!(core::settings_of(dev)["speak_laptop"] == json!(true)),
    );
    p.insert("phone_turn".into(), json!(tag));
    if cfg.phone.text_runs {
        p.insert("mode".into(), json!("text"));
    }
    // What whisper was least sure of (a spoken request only): the model is told, as for the talk key (A17.11).
    if let Some(doubt) = req.params.get("doubt").filter(|_| source == "phone_voice") {
        p.insert("doubt".into(), doubt.clone());
    }
    // Events of this turn go to the phone's stream (the subscription), not to this connection.
    let (sink, _rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let _ = tx;
    let r = crate::server::handle(
        d,
        &Request {
            id,
            op: "assistant_turn".into(),
            params: p,
        },
        &sink,
    );
    if r["ok"] != json!(true) {
        return r;
    }
    // Typed requests keep a card at once on the phone; the topic is hers to choose and arrives on the stream.
    proto::ok(id, json!({"turn": tag, "said": "Sent."}))
}

fn answer(d: &Arc<Daemon>, req: &Request, dev: &core::Device) -> Value {
    let id = req.id;
    let yes = req.op == "pending_confirm";
    let Some(raw) = req.params.get("action") else {
        return fail(
            id,
            Code::BadRequest,
            "",
            "That preview has nothing to answer.",
        );
    };
    let pid = match raw {
        Value::String(s) => s.clone(),
        Value::Number(n) => format!("p{n}"),
        _ => {
            return fail(
                id,
                Code::BadRequest,
                "",
                "That preview has nothing to answer.",
            )
        }
    };
    let Some(pr) = pv::parse_preview_id(&pid) else {
        return fail(id, Code::BadRequest, "", "That isn't a preview of hers.");
    };
    if yes {
        // What can't be taken back needs the slide, not a tap (A33.4): the phone says which it was.
        let name = pv::op_of(d, &pr);
        // With full control a tap is enough for everything: the person's yes, as ↵ is at the laptop.
        if !(full_control(d) && dev.kind == core::KIND_APP)
            && (core::irreversible(&name) || core::tool_verdict(&name) == Verdict::Slide)
            && req.params.get("gesture").and_then(Value::as_str) != Some("slide")
        {
            return fail(
                id,
                Code::Forbidden,
                "needs_slide",
                "Slide to confirm this one.",
            );
        }
        if !name.is_empty()
            && verdict_of_direct(full_control(d), &dev.kind, &name, &Map::new()) == Verdict::Laptop
            && !matches!(pr, pv::Proposal::Pending { .. })
        {
            return refuse_laptop(id);
        }
    }
    match pv::answer(d, &pid, yes) {
        Ok(mut v) => {
            let state = if yes { "confirmed" } else { "discarded" };
            broadcast("pending", json!({"id": pid, "state": state}));
            if yes {
                // A preview sent but left pending with the reason (nothing went out): say so.
                let res = &v["results"][0]["result"];
                if res["state"] == json!("pending") && res["error"].is_string() {
                    return fail(
                        id,
                        Code::NotReady,
                        "send_failed",
                        res["error"].as_str().unwrap_or("It didn't go out."),
                    );
                }
            }
            let words = v["said"]
                .as_str()
                .unwrap_or(if yes { "Done." } else { "Dropped it." })
                .to_string();
            v["said"] = json!(words);
            let _ = dev;
            proto::ok(id, v)
        }
        Err((code, msg)) => {
            if code == "not_found" {
                broadcast("pending", json!({"id": pid, "state": "gone"}));
            }
            let c = match code.as_str() {
                "not_found" => Code::NotFound,
                "bad_request" => Code::BadRequest,
                "forbidden" => Code::Forbidden,
                _ => Code::Internal,
            };
            proto::err(Some(id), c, msg)
        }
    }
}

fn routine_answer(d: &Arc<Daemon>, req: &Request) -> Value {
    let p = &req.params;
    let (Some(event), Some(answer)) = (p.get("event"), p.get("answer").and_then(Value::as_str))
    else {
        return fail(
            req.id,
            Code::BadRequest,
            "",
            "Which question, and yes or no?",
        );
    };
    let mut q = Map::new();
    q.insert("action".into(), json!("answer"));
    q.insert("question".into(), event.clone());
    q.insert("answer".into(), json!(answer));
    match crate::routines::op(d, &q) {
        Ok(mut v) => {
            // Answered once, anywhere: the Inbox row clears on every phone, and the laptop's list changes.
            broadcast(
                "pending",
                json!({"id": format!("q{}", event.as_i64().unwrap_or(0)), "state": "answered"}),
            );
            assistant::engine::attention_changed();
            if v.get("said").is_none() {
                v["said"] = json!(if answer == "yes" {
                    "Sent it."
                } else {
                    "Left it."
                });
            }
            proto::ok(req.id, v)
        }
        Err((_, m)) => fail(req.id, Code::NotFound, "", &m),
    }
}

/// Called once at start-up: the phone's event translation follows the console's stream.
pub fn start(d: Arc<Daemon>) {
    notify::start(d.clone());
    events::start(d);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_timer_started_from_the_app_is_cancelled_back_through_panel_call() {
        let params = json!({"panel_op": "timer_start", "params": {"seconds": 60, "label": "tea"}})
            .as_object()
            .cloned()
            .unwrap();
        let (target, op, p) = undo_subject("panel_call", &params);
        assert_eq!((target, op.as_str()), (Target::Panel, "timer_start"));
        assert_eq!(p["label"], "tea");
        // The panel answers with the timer at the top of the reply; the recipe turns that into its cancel.
        let u = assistant::undo::recipe(
            target,
            &op,
            &p,
            &json!({"ok": true, "timer": {"id": 3}}),
            None,
        )
        .expect("an undo");
        let j = undo_json(&u);
        assert_eq!(j["op"], "panel_call");
        assert_eq!(
            j["params"],
            json!({"panel_op": "timer_cancel", "params": {"timer_id": 3}})
        );
        // And the verdict lets the phone press it (timers are the one part of the panel a phone may use).
        let inner = j["params"].as_object().cloned().unwrap();
        assert_eq!(
            verdict_of_direct(false, "app", "panel_call", &inner),
            Verdict::Allow
        );
        // A katniss op is its own inverse by name.
        let (t, o, _) = undo_subject("todo_add", &Map::new());
        assert_eq!((t, o.as_str()), (Target::Katniss, "todo_add"));
    }
}
