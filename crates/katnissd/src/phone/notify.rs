//! When she pushes to the phone, and what (PLAN A33.7, A33.9). The sending itself is `push.rs`; this is the manners:
//!
//! * **What pushes:** her questions (a routine's, `ask_person`), a preview waiting for a tap, a finished coding thread, news
//!   and a brief if the phone asked for them, a Shortcut request that took longer than it could wait, and the notices that
//!   concern the phone itself (a Shortcut token made or used for the first time, a test).
//! * **When:** items wait on the laptop first (she says them at a pause). A push goes out only if the item is *still
//!   unanswered*, has waited `phone.push_wait_secs`, the phone's choice for its kind is on, the quiet rules (her `quiet_set`,
//!   Do Not Disturb, the phone's own quiet hours) allow it, and the person is **not at the laptop** (locked, idle, or no
//!   console touch for three minutes) unless the phone's `away_only` says otherwise. One push per item and phone, ever (the
//!   `phone_push` ledger survives a restart); several due together are one digest; a badge says how many need the person.
//! * **What it carries:** one redacted line of at most 90 characters and an id, never content: URLs, e-mail addresses and
//!   long digit runs are taken out, the phone's `push_detail` may replace the line with "Katniss needs you". The content is
//!   fetched after the tap (`GET /v1/item/<id>`).
//!
//! The decision is a pure function of facts ([`decide`]) so a table of cases can say exactly when a push goes out.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use rusqlite::params;
use serde_json::{json, Value};

use super::push::{self, Options, Outcome, Subscription};
use super::view;
use crate::state::{now, Daemon};

/// A phone's choices of kinds (`notify.ask|done|news|brief` in Settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Her question, a routine's question, a preview waiting for the person's tap.
    Ask,
    /// A coding thread finished, a CI result.
    Done,
    /// Followed Slack or Jira.
    News,
    /// A morning brief, a meeting about to start.
    Brief,
    /// About the phone itself (a Shortcut token made, the test): always sent, with the phone's own sign-up.
    Notice,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Ask => "ask",
            Kind::Done => "done",
            Kind::News => "news",
            Kind::Brief => "brief",
            Kind::Notice => "notice",
        }
    }
    /// How long an unanswered item is still worth a push: a question goes stale in an hour (RFC 8030 `TTL`), the rest later.
    fn life(self) -> i64 {
        match self {
            Kind::Ask => 3600,
            _ => 6 * 3600,
        }
    }
}

/// One thing that may be pushed.
#[derive(Debug, Clone)]
pub struct Item {
    /// The id `GET /v1/item/<id>` takes (and the push's `Topic`, so a newer state replaces an older one).
    pub id: String,
    pub kind: Kind,
    /// The line the phone shows, already clean ([`clean_line`]).
    pub line: String,
    pub born: i64,
    /// Whether it is still waiting is read from the daemon's own lists (a question, a preview, news): an item that came
    /// from nowhere the lists know (a Shortcut's late answer, a notice) is not.
    pub tracked: bool,
    /// Only these devices (a notice about one phone goes to that phone); empty: every phone.
    pub only: Vec<String>,
}

// ---- the line --------------------------------------------------------------------------------------------------------------

/// The longest line a push carries.
pub const LINE_MAX: usize = 90;
pub const GENERIC: &str = "Katniss needs you";

/// What a notification may say: redacted again (§1.6), then no URL, no e-mail address, no run of six digits or more, one line,
/// at most 90 characters. Nothing else of the item goes out.
pub fn clean_line(raw: &str) -> String {
    let r = katniss_core::redact::redact(raw);
    let words: Vec<String> = r
        .text
        .split_whitespace()
        .filter(|w| {
            let w = w.to_lowercase();
            // A URL, an e-mail address or an @name (the address of someone) never rides in a notification.
            !(w.contains("://")
                || w.starts_with("www.")
                || w.contains('@')
                || w.contains('\u{2039}'))
        })
        .map(|w| {
            // A long digit run (a card, a phone number, an account) goes; short numbers (a key like AD-2340) stay.
            let mut out = String::new();
            let mut run = String::new();
            for c in w.chars().chain(std::iter::once(' ')) {
                if c.is_ascii_digit() {
                    run.push(c);
                } else {
                    if run.len() < 6 {
                        out.push_str(&run);
                    }
                    run.clear();
                    if c != ' ' {
                        out.push(c);
                    }
                }
            }
            out
        })
        .filter(|w| !w.is_empty())
        .collect();
    let line: String = words
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if line.chars().count() <= LINE_MAX {
        return line;
    }
    let head: String = line.chars().take(LINE_MAX - 1).collect();
    format!("{}\u{2026}", head.trim_end())
}

// ---- the decision ------------------------------------------------------------------------------------------------------------

/// Where the person is, as far as the laptop can tell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Presence {
    pub locked: bool,
    /// Seconds idle (the compositor's idle notice, after `general.idle_after_secs`); `None`: not idle or not known.
    pub idle_secs: Option<i64>,
    /// Seconds since the person last touched her console (a typed or spoken request at the laptop, or the daemon's start).
    pub console_quiet_secs: i64,
}

impl Presence {
    /// A33.7: idle for two minutes, locked, or no console touch for three. (The lid is not seen: closed means asleep, and a
    /// sleeping laptop pushes nothing, A33.9.)
    pub fn away(&self) -> bool {
        self.locked || self.idle_secs.is_some_and(|i| i >= 120) || self.console_quiet_secs >= 180
    }
}

#[derive(Debug, Clone)]
pub struct Facts {
    pub now: i64,
    pub born: i64,
    pub kind: Kind,
    /// Still unanswered (for an item the daemon's lists know; `true` for one they don't).
    pub waiting: bool,
    /// Already pushed to this phone.
    pub sent: bool,
    pub subscribed: bool,
    /// This phone's `notify.<kind>`.
    pub notify: bool,
    pub away_only: bool,
    /// The phone's quiet hours: `Some((from, to))` in minutes after local midnight, when on.
    pub quiet_hours: Option<(u32, u32)>,
    /// Local minutes after midnight.
    pub minute: u32,
    pub presence: Presence,
    /// Do Not Disturb on the laptop.
    pub dnd: bool,
    /// Her `quiet_set` level: `all`, `needs_you` or `none`.
    pub quiet_level: String,
    pub wait_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Send,
    /// Not now; look again (the reason, for the tests and `katniss phone status`).
    Wait(&'static str),
    /// Never (for this phone): forget it.
    Drop(&'static str),
}

fn in_quiet_hours(from: u32, to: u32, minute: u32) -> bool {
    if from == to {
        false
    } else if from < to {
        (from..to).contains(&minute)
    } else {
        minute >= from || minute < to
    }
}

/// "HH:MM" as minutes after midnight.
pub fn minutes_of(hhmm: &str) -> Option<u32> {
    let (h, m) = hhmm.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn decide(f: &Facts) -> Decision {
    if !f.subscribed {
        return Decision::Drop("no sign-up");
    }
    if f.sent {
        return Decision::Drop("already pushed");
    }
    if f.kind == Kind::Notice {
        // About the phone itself: never held back by where the person is or the hour.
        return Decision::Send;
    }
    if !f.waiting {
        return Decision::Drop("answered");
    }
    if !f.notify {
        return Decision::Drop("this kind is off");
    }
    if f.now - f.born > f.kind.life() {
        return Decision::Drop("too old");
    }
    // She says it at a pause first.
    if f.now - f.born < f.wait_secs {
        return Decision::Wait("waiting on the laptop");
    }
    if f.quiet_level == "none" || (f.quiet_level == "needs_you" && f.kind != Kind::Ask) {
        return Decision::Wait("a quiet rule");
    }
    if f.dnd {
        return Decision::Wait("do not disturb");
    }
    if let Some((from, to)) = f.quiet_hours {
        if in_quiet_hours(from, to, f.minute) {
            return Decision::Wait("quiet hours");
        }
    }
    if f.away_only && !f.presence.away() {
        return Decision::Wait("the person is at the laptop");
    }
    Decision::Send
}

/// How many due items are one digest instead (counting the ones sent a moment ago).
pub const DIGEST_AT: usize = 3;
/// "A moment ago" for the digest rule.
pub const BURST_SECS: i64 = 120;

// ---- the runtime ----------------------------------------------------------------------------------------------------------------

#[derive(Default)]
struct State {
    pending: Vec<Item>,
    /// Things the phone can fetch by id that the daemon's own lists don't hold: a notice, a digest, a Shortcut's late answer.
    extra: VecDeque<(String, Value)>,
    /// Failed deliveries: (item, device) → (attempts, next try).
    tries: HashMap<(String, String), (u32, i64)>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static LAST_TOUCH: AtomicI64 = AtomicI64::new(0);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The person used her console at the laptop (typed or spoke a request): they are there.
pub fn note_laptop_touch() {
    LAST_TOUCH.store(now(), Ordering::SeqCst);
}

fn presence(d: &Daemon) -> Presence {
    let t = now();
    let touched = LAST_TOUCH.load(Ordering::SeqCst).max(d.started_at);
    Presence {
        locked: d
            .sys
            .lock()
            .map(|s| s.locked == Some(true))
            .unwrap_or(false),
        idle_secs: d.idle().idle_for(t),
        console_quiet_secs: (t - touched).max(0),
    }
}

fn local_minute(d: &Daemon, ts: i64) -> u32 {
    use chrono::{TimeZone, Timelike};
    chrono::Utc
        .timestamp_opt(ts, 0)
        .single()
        .map(|u| {
            let l = u.with_timezone(&d.clock.tz);
            l.hour() * 60 + l.minute()
        })
        .unwrap_or(0)
}

fn config(d: &Daemon) -> katniss_core::config::Config {
    katniss_core::settings::load(&d.paths).unwrap_or_default()
}

/// Adds something that may be pushed. An id already pending (or already pushed to a phone) is not added twice.
pub fn offer(item: Item) {
    let mut s = lock(&STATE);
    if s.pending.iter().any(|p| p.id == item.id) {
        return;
    }
    s.pending.push(item);
}

/// A page the phone may fetch (`GET /v1/item/<id>`) that the daemon's own lists don't hold. Kept: the last 40.
pub fn keep_item(id: &str, item: Value) {
    let mut s = lock(&STATE);
    s.extra.retain(|(i, _)| i != id);
    s.extra.push_back((id.to_string(), item));
    while s.extra.len() > 40 {
        s.extra.pop_front();
    }
}

pub fn kept_item(id: &str) -> Option<Value> {
    lock(&STATE)
        .extra
        .iter()
        .find(|(i, _)| i == id)
        .map(|(_, v)| v.clone())
}

/// A notice about the phone itself: pushed to `only` (empty: every phone), fetched after the tap like anything else.
pub fn notice(id: &str, title: &str, words: &str, only: &[String]) {
    keep_item(
        id,
        json!({"id": id, "kind": "notice", "title": title, "headline": words, "buttons": [], "fetched_at": now() * 1000}),
    );
    offer(Item {
        id: id.to_string(),
        kind: Kind::Notice,
        line: clean_line(words),
        born: now(),
        tracked: false,
        only: only.to_vec(),
    });
}

/// What a phone event may push, if anything: the translated events of `events.rs` pass through here (already redacted). A
/// preview made by a request from the app (`source` "phone" or "phone_voice") is not pushed: the person is looking at it. One
/// made by a Shortcut or at the laptop is (A33.4: "Tap to confirm").
pub fn from_event(name: &str, data: &Value) {
    if name != "assistant" {
        return;
    }
    let from_phone = matches!(data["source"].as_str(), Some("phone" | "phone_voice"));
    match data["kind"].as_str() {
        Some("attention") => {
            let it = &data["item"];
            let id = it["id"].as_str().unwrap_or("");
            if id.is_empty() {
                return;
            }
            let (kind, raw) = match (it["kind"].as_str(), it["origin"].as_str()) {
                (Some("done"), _) => (Kind::Done, it["headline"].as_str()),
                // A routine's result worth knowing is her own sentence about her own work: a brief.
                (Some("news"), Some("routine")) => (Kind::Brief, it["headline"].as_str()),
                // Followed Slack and Jira say only what they are about: a message's line is content (A33.7).
                (Some("news"), _) => (Kind::News, it["title"].as_str()),
                _ => (Kind::Ask, it["headline"].as_str()),
            };
            offer(Item {
                id: id.to_string(),
                kind,
                line: clean_line(raw.unwrap_or("")),
                born: now(),
                tracked: true,
                only: vec![],
            });
        }
        Some("preview") if !from_phone => {
            let p = &data["preview"];
            let id = p["id"].as_str().unwrap_or("");
            if id.is_empty() {
                return;
            }
            // A Shortcut's preview was promised a push ("Tap to confirm", A33.4): that is a notice, sent wherever the person is.
            let shortcut = data["source"].as_str() == Some("phone_shortcut");
            offer(Item {
                id: id.to_string(),
                kind: if shortcut { Kind::Notice } else { Kind::Ask },
                line: clean_line(&format!(
                    "Waiting for your tap: {}",
                    p["title"].as_str().unwrap_or("a preview")
                )),
                born: now(),
                tracked: true,
                only: vec![],
            });
        }
        _ => {}
    }
}

/// The payload: `{id, line, badge}`; the declarative form (iOS 18.4's Declarative Web Push) adds what Safari draws itself. Never
/// anything but the line and the id.
pub fn payload(
    id: &str,
    line: &str,
    badge: usize,
    declarative: bool,
    origin: Option<&str>,
) -> Vec<u8> {
    let mut v = json!({"id": id, "line": line, "badge": badge});
    if let (true, Some(origin)) = (declarative, origin) {
        v["web_push"] = json!(8030);
        v["notification"] = json!({"title": "Katniss", "body": line, "navigate": format!("{origin}/?item={id}"),
                                    "app_badge": badge, "silent": false});
    }
    v.to_string().into_bytes()
}

fn app_devices(d: &Daemon) -> Vec<(katniss_core::phone::Device, Subscription)> {
    let conn = d.db();
    katniss_core::phone::devices(&conn)
        .into_iter()
        .filter(|x| x.kind == katniss_core::phone::KIND_APP)
        .filter_map(|x| push::stored(&conn, &x.id).map(|s| (x, s)))
        .collect()
}

fn ledger_has(d: &Daemon, event: &str, device: &str) -> bool {
    d.db()
        .query_row(
            "SELECT 1 FROM phone_push WHERE event = ?1 AND device = ?2",
            params![event, device],
            |_| Ok(()),
        )
        .is_ok()
}

fn ledger_mark(d: &Daemon, event: &str, device: &str, kind: &str) {
    let conn = d.db();
    let _ = conn.execute(
        "INSERT OR IGNORE INTO phone_push(event, device, kind, at) VALUES(?1, ?2, ?3, ?4)",
        params![event, device, kind, now()],
    );
    let _ = conn.execute(
        "DELETE FROM phone_push WHERE at < ?1",
        [now() - 30 * 86_400],
    );
}

fn recent_sends(d: &Daemon, device: &str) -> usize {
    d.db()
        .query_row(
            "SELECT COUNT(*) FROM phone_push WHERE device = ?1 AND at >= ?2",
            params![device, now() - BURST_SECS],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n as usize)
        .unwrap_or(0)
}

/// One message to push: the item's id (its fetch address and the push's `Topic`), the line, the badge, how urgent.
struct Msg<'a> {
    id: &'a str,
    line: &'a str,
    badge: usize,
    urgent: bool,
}

/// Delivers one message to one phone's push service (blocking). A subscription the service says is gone is dropped.
fn deliver(
    d: &Daemon,
    cfg: &katniss_core::config::Config,
    dev: &katniss_core::phone::Device,
    sub: &Subscription,
    m: &Msg<'_>,
) -> Outcome {
    let Msg {
        id,
        line,
        badge,
        urgent,
    } = *m;
    let Some(key) = push::vapid(&d.paths.data_dir) else {
        return Outcome::Refused(0);
    };
    let settings = katniss_core::phone::settings_of(dev);
    let line = if settings["push_detail"] == json!("generic") || line.is_empty() {
        GENERIC
    } else {
        line
    };
    let origin = super::served_url(cfg);
    let body = payload(
        id,
        line,
        badge,
        cfg.phone.push_format == "declarative",
        origin.as_deref(),
    );
    let out = push::send(
        sub,
        &body,
        &Options {
            ttl: if urgent { 3600 } else { 6 * 3600 },
            urgency: if urgent { "high" } else { "normal" },
            topic: push::topic_of(id),
        },
        key,
        &cfg.phone.push_subject,
        now(),
    );
    if out == Outcome::Gone {
        push::clear(&d.db(), &dev.id);
    }
    out
}

/// What one tick found: how many pushes it sent (for the tests).
pub fn tick(d: &Arc<Daemon>) -> usize {
    let cfg = config(d);
    if !cfg.phone.enabled {
        return 0;
    }
    let t = now();
    let waiting: HashSet<String> = view::waiting_ids(d);
    let items: Vec<Item> = {
        let mut s = lock(&STATE);
        // What was answered at the laptop (or ran out) is forgotten; a notice and a late answer stay until their life ends.
        s.pending
            .retain(|i| (!i.tracked || waiting.contains(&i.id)) && t - i.born <= i.kind.life());
        s.pending.clone()
    };
    if items.is_empty() {
        return 0;
    }
    let devices = app_devices(d);
    let badge = items.iter().filter(|i| i.tracked).count();
    let pres = presence(d);
    let (dnd, (level, _)) = (
        crate::face::dnd(),
        crate::assistant::tasks::quiet_now(&d.db(), t),
    );
    let mut sent = 0;
    for (dev, sub) in &devices {
        let settings = katniss_core::phone::settings_of(dev);
        let quiet = settings["quiet"]
            .get("on")
            .and_then(Value::as_bool)
            .filter(|on| *on)
            .and_then(|_| {
                Some((
                    minutes_of(settings["quiet"]["from"].as_str()?)?,
                    minutes_of(settings["quiet"]["to"].as_str()?)?,
                ))
            });
        let mut due: Vec<&Item> = Vec::new();
        for it in &items {
            if !it.only.is_empty() && !it.only.contains(&dev.id) {
                continue;
            }
            if lock(&STATE)
                .tries
                .get(&(it.id.clone(), dev.id.clone()))
                .is_some_and(|(n, next)| *n >= 3 || *next > t)
            {
                continue;
            }
            let f = Facts {
                now: t,
                born: it.born,
                kind: it.kind,
                waiting: !it.tracked || waiting.contains(&it.id),
                sent: ledger_has(d, &it.id, &dev.id),
                subscribed: true,
                notify: it.kind == Kind::Notice
                    || settings["notify"][it.kind.key()].as_bool().unwrap_or(false),
                away_only: settings["away_only"].as_bool().unwrap_or(true),
                quiet_hours: quiet,
                minute: local_minute(d, t),
                presence: pres,
                dnd,
                quiet_level: level.clone(),
                wait_secs: i64::from(cfg.phone.push_wait_secs),
            };
            if decide(&f) == Decision::Send {
                due.push(it);
            }
        }
        if due.is_empty() {
            continue;
        }
        // A burst is one digest: three or more things at once (counting what went a moment ago) say "N things need you".
        let notices: Vec<&Item> = due
            .iter()
            .copied()
            .filter(|i| i.kind == Kind::Notice)
            .collect();
        let rest: Vec<&Item> = due
            .iter()
            .copied()
            .filter(|i| i.kind != Kind::Notice)
            .collect();
        let mut singles: Vec<&Item> = notices;
        if rest.len() + recent_sends(d, &dev.id) >= DIGEST_AT && rest.len() >= 2 {
            let id = format!("digest-{t}");
            let words = format!("{} things need you", rest.len());
            keep_item(
                &id,
                json!({"id": id, "kind": "digest", "title": "Needs you", "buttons": [],
                       "headline": format!("{} things are waiting for you. They are in your Inbox.", rest.len()),
                       "fetched_at": now() * 1000}),
            );
            let msg = Msg {
                id: &id,
                line: &words,
                badge,
                urgent: true,
            };
            let out = deliver(d, &cfg, dev, sub, &msg);
            if out == Outcome::Sent {
                sent += 1;
                for it in &rest {
                    ledger_mark(d, &it.id, &dev.id, it.kind.key());
                }
                ledger_mark(d, &id, &dev.id, "digest");
            } else {
                note_failure(&rest, &dev.id, t);
            }
        } else {
            singles.extend(rest);
        }
        for it in singles {
            let msg = Msg {
                id: &it.id,
                line: &it.line,
                badge,
                urgent: it.kind == Kind::Ask,
            };
            let out = deliver(d, &cfg, dev, sub, &msg);
            match out {
                Outcome::Sent => {
                    sent += 1;
                    ledger_mark(d, &it.id, &dev.id, it.kind.key());
                }
                Outcome::Gone => break,
                _ => note_failure(&[it], &dev.id, t),
            }
        }
    }
    sent
}

fn note_failure(items: &[&Item], device: &str, t: i64) {
    let mut s = lock(&STATE);
    for it in items {
        let e = s
            .tries
            .entry((it.id.clone(), device.to_string()))
            .or_insert((0, 0));
        e.0 += 1;
        e.1 = t + 30 * i64::from(e.0);
    }
}

/// The laptop woke: what waited through the sleep is looked at afresh (a question that waited an hour asleep isn't stale), and
/// the ledger keeps anything already pushed from going out again (A33.9: never the old pushes again).
fn woke() {
    let mut s = lock(&STATE);
    let t = now();
    for i in &mut s.pending {
        i.born = t;
    }
}

/// Starts the sender for good: a thread that looks at what waits every few seconds, and a listener for the laptop waking.
pub fn start(d: Arc<Daemon>) {
    let d2 = d.clone();
    std::thread::Builder::new()
        .name("phone-push".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            tick(&d2);
        })
        .expect("a thread for the phone's pushes");
    let mut rx = d.events.subscribe();
    std::thread::Builder::new()
        .name("phone-push-wake".into())
        .spawn(move || {
            while let Ok(e) = rx.blocking_recv() {
                if e == crate::state::SysEvent::Woke {
                    woke();
                }
            }
        })
        .expect("a thread for the phone's wake listener");
}

/// Sends the phone a test notification now (the Settings button): ignores presence and quiet hours, because the person asked.
/// `Err` is the words and the reason.
pub fn test(
    d: &Arc<Daemon>,
    dev: &katniss_core::phone::Device,
) -> Result<&'static str, (&'static str, &'static str)> {
    let cfg = config(d);
    let Some(sub) = push::stored(&d.db(), &dev.id) else {
        return Err((
            "no_subscription",
            "This phone hasn't turned notifications on yet. In the app: Settings, Notifications, Allow.",
        ));
    };
    if push::vapid(&d.paths.data_dir).is_none() {
        return Err(("no_key", "I couldn't make the key notifications need."));
    }
    let id = format!("test-{}", now());
    keep_item(
        &id,
        json!({"id": id, "kind": "notice", "title": "Test", "headline": "This is the test notification you asked for.", "buttons": [], "fetched_at": now() * 1000}),
    );
    let msg = Msg {
        id: &id,
        line: "Test notification from Katniss",
        badge: badge_now(d),
        urgent: false,
    };
    match deliver(d, &cfg, dev, &sub, &msg) {
        Outcome::Sent => Ok("Sent. It should arrive in a few seconds."),
        Outcome::Gone => Err((
            "expired",
            "That phone's notification sign-up has expired, so I dropped it. Turn notifications on again in the app.",
        )),
        Outcome::Refused(_) => Err((
            "refused",
            "The push service refused it. Check that notifications are on for Katniss in iOS Settings, and try again.",
        )),
        Outcome::Unreachable => Err((
            "unreachable",
            "I couldn't reach the push service from the laptop. Check the internet connection.",
        )),
    }
}

fn badge_now(d: &Arc<Daemon>) -> usize {
    view::attention(d).len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            now: 10_000,
            born: 10_000 - 60,
            kind: Kind::Ask,
            waiting: true,
            sent: false,
            subscribed: true,
            notify: true,
            away_only: true,
            quiet_hours: None,
            minute: 12 * 60,
            presence: Presence {
                locked: true,
                idle_secs: None,
                console_quiet_secs: 0,
            },
            dnd: false,
            quiet_level: "all".into(),
            wait_secs: 20,
        }
    }

    /// A33.15 step 3: a table of when a push is sent (away, idle, quiet, answered, repeated, ...).
    #[test]
    fn when_a_push_is_sent_a_table() {
        use Decision::{Drop, Send, Wait};
        type Edit = fn(&mut Facts);
        let table: Vec<(&str, Edit, Decision)> = vec![
            ("a question, the laptop locked", |_| {}, Send),
            (
                "idle for three minutes",
                |f| {
                    f.presence = Presence {
                        locked: false,
                        idle_secs: Some(180),
                        console_quiet_secs: 10,
                    }
                },
                Send,
            ),
            (
                "idle for one minute only",
                |f| {
                    f.presence = Presence {
                        locked: false,
                        idle_secs: Some(60),
                        console_quiet_secs: 10,
                    }
                },
                Wait("the person is at the laptop"),
            ),
            (
                "at the desk",
                |f| {
                    f.presence = Presence {
                        locked: false,
                        idle_secs: None,
                        console_quiet_secs: 10,
                    }
                },
                Wait("the person is at the laptop"),
            ),
            (
                "no console touch for 200 s",
                |f| {
                    f.presence = Presence {
                        locked: false,
                        idle_secs: None,
                        console_quiet_secs: 200,
                    }
                },
                Send,
            ),
            (
                "at the desk but away_only is off",
                |f| {
                    f.presence = Presence {
                        locked: false,
                        idle_secs: None,
                        console_quiet_secs: 10,
                    };
                    f.away_only = false
                },
                Send,
            ),
            (
                "already answered at the laptop",
                |f| f.waiting = false,
                Drop("answered"),
            ),
            (
                "already pushed (never twice)",
                |f| f.sent = true,
                Drop("already pushed"),
            ),
            ("no sign-up", |f| f.subscribed = false, Drop("no sign-up")),
            (
                "this kind is off",
                |f| f.notify = false,
                Drop("this kind is off"),
            ),
            (
                "not waited long enough on the laptop",
                |f| f.born = f.now - 5,
                Wait("waiting on the laptop"),
            ),
            (
                "an hour old question",
                |f| f.born = f.now - 3601,
                Drop("too old"),
            ),
            (
                "a done item at five hours is still fine",
                |f| {
                    f.kind = Kind::Done;
                    f.born = f.now - 5 * 3600
                },
                Send,
            ),
            (
                "a done item at seven hours is not",
                |f| {
                    f.kind = Kind::Done;
                    f.born = f.now - 7 * 3600
                },
                Drop("too old"),
            ),
            (
                "her quiet rule: none",
                |f| f.quiet_level = "none".into(),
                Wait("a quiet rule"),
            ),
            (
                "her quiet rule: needs_you keeps a question",
                |f| f.quiet_level = "needs_you".into(),
                Send,
            ),
            (
                "her quiet rule: needs_you holds a done",
                |f| {
                    f.quiet_level = "needs_you".into();
                    f.kind = Kind::Done
                },
                Wait("a quiet rule"),
            ),
            ("Do Not Disturb", |f| f.dnd = true, Wait("do not disturb")),
            (
                "the phone's quiet hours, inside",
                |f| {
                    f.quiet_hours = Some((22 * 60, 7 * 60));
                    f.minute = 23 * 60
                },
                Wait("quiet hours"),
            ),
            (
                "the phone's quiet hours, after midnight",
                |f| {
                    f.quiet_hours = Some((22 * 60, 7 * 60));
                    f.minute = 3 * 60
                },
                Wait("quiet hours"),
            ),
            (
                "the phone's quiet hours, outside",
                |f| {
                    f.quiet_hours = Some((22 * 60, 7 * 60));
                    f.minute = 12 * 60
                },
                Send,
            ),
            (
                "a daytime window, inside",
                |f| {
                    f.quiet_hours = Some((13 * 60, 14 * 60));
                    f.minute = 13 * 60 + 30
                },
                Wait("quiet hours"),
            ),
            (
                "a notice ignores the hour, the desk and the kinds",
                |f| {
                    f.kind = Kind::Notice;
                    f.dnd = true;
                    f.notify = false;
                    f.away_only = true;
                    f.born = f.now;
                    f.presence = Presence {
                        locked: false,
                        idle_secs: None,
                        console_quiet_secs: 0,
                    }
                },
                Send,
            ),
            (
                "a notice is still never repeated",
                |f| {
                    f.kind = Kind::Notice;
                    f.sent = true
                },
                Drop("already pushed"),
            ),
        ];
        for (name, edit, want) in table {
            let mut f = facts();
            edit(&mut f);
            assert_eq!(decide(&f), want, "{name}");
        }
    }

    #[test]
    fn the_quiet_window_wraps_midnight() {
        assert!(in_quiet_hours(22 * 60, 7 * 60, 23 * 60));
        assert!(in_quiet_hours(22 * 60, 7 * 60, 6 * 60 + 59));
        assert!(!in_quiet_hours(22 * 60, 7 * 60, 7 * 60));
        assert!(
            !in_quiet_hours(9 * 60, 9 * 60, 9 * 60),
            "from = to is no window"
        );
        assert_eq!(minutes_of("07:30"), Some(450));
        assert_eq!(minutes_of("24:00"), None);
        assert_eq!(minutes_of("7:3x"), None);
    }

    /// The line a push carries never exceeds 90 characters and never holds a URL, an e-mail address or a long number.
    #[test]
    fn a_line_is_at_most_90_characters_with_no_url_email_or_long_number() {
        let cases = [
            "Send the quarterly numbers to bob@example.com? See https://internal.example.com/a/b?c=d for the draft",
            "Card 4111 1111 1111 1111 and account 123456789012 and phone +91 98765 43210 and key AD-2340 and 12345",
            &"a long question ".repeat(30),
            "www.example.com/secret is the link, mail me at a.b@c.io",
            "   \n\t tabs \u{0007} and\nnewlines   ",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789ABCD is a token",
            "",
        ];
        for raw in cases {
            let line = clean_line(raw);
            assert!(line.chars().count() <= LINE_MAX, "{line:?}");
            assert!(!line.contains("://") && !line.contains("www."), "{line:?}");
            assert!(!line.contains('@'), "{line:?}");
            assert!(
                !line.contains('\n') && !line.chars().any(char::is_control),
                "{line:?}"
            );
            let longest = line
                .split(|c: char| !c.is_ascii_digit())
                .map(str::len)
                .max()
                .unwrap_or(0);
            assert!(longest < 6, "{line:?}");
            assert!(!line.contains("ghp_"), "{line:?}");
        }
        assert_eq!(
            clean_line("Move AD-2340 to Done, 12 of 30 left?"),
            "Move AD-2340 to Done, 12 of 30 left?",
            "short numbers and keys stay"
        );
        assert_eq!(clean_line(&"x".repeat(200)).chars().count(), LINE_MAX);
    }

    /// A randomised property: whatever goes in, what comes out holds the three rules.
    #[test]
    fn the_line_property_holds_for_random_text() {
        let alphabet: Vec<char> = "abc XYZ 0123456789 @:/.-_\n\t\u{e9}\u{2603}https://www."
            .chars()
            .collect();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        for _ in 0..2000 {
            let n = (seed % 300) as usize;
            let raw: String = (0..n)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    alphabet[(seed % alphabet.len() as u64) as usize]
                })
                .collect();
            let line = clean_line(&raw);
            assert!(line.chars().count() <= LINE_MAX, "{line:?}");
            assert!(!line.contains("://") && !line.contains('@'), "{line:?}");
            assert!(
                line.split(|c: char| !c.is_ascii_digit())
                    .map(str::len)
                    .max()
                    .unwrap_or(0)
                    < 6,
                "{line:?}"
            );
        }
    }

    #[test]
    fn the_payload_is_an_id_a_line_and_a_badge_and_nothing_else() {
        let p: Value = serde_json::from_slice(&payload("q7", "Ship it?", 2, false, None)).unwrap();
        assert_eq!(p, json!({"id": "q7", "line": "Ship it?", "badge": 2}));
        let p: Value = serde_json::from_slice(&payload(
            "q7",
            "Ship it?",
            2,
            true,
            Some("https://l.t.ts.net:8443"),
        ))
        .unwrap();
        assert_eq!(p["web_push"], 8030);
        assert_eq!(
            p["notification"]["navigate"],
            "https://l.t.ts.net:8443/?item=q7"
        );
        assert_eq!(p["notification"]["body"], "Ship it?");
        assert_eq!(p["notification"]["app_badge"], 2);
        // Declarative without a served name falls back to the classic form.
        let p: Value = serde_json::from_slice(&payload("q7", "x", 0, true, None)).unwrap();
        assert!(p.get("web_push").is_none());
    }

    #[test]
    fn what_a_phone_event_may_push() {
        // Serialised with the other tests that use the shared pending list.
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        lock(&STATE).pending.clear();
        let q = json!({"kind": "attention", "item": {"id": "q4", "kind": "question", "title": "Inbox triage",
            "headline": "Reply to ana@example.com about https://x.example/y? Card 4111111111111111."}});
        from_event("assistant", &q);
        from_event("assistant", &q); // twice: one
        let n = json!({"kind": "attention", "item": {"id": "n9", "kind": "news", "title": "Slack: #eng", "headline": "Pia: the deploy key is hunter2"}});
        from_event("assistant", &n);
        let done = json!({"kind": "attention", "item": {"id": "n10", "kind": "done", "title": "auth thread", "headline": "The auth thread is done."}});
        from_event("assistant", &done);
        let pv = json!({"kind": "preview", "source": "phone", "preview": {"id": "p3", "title": "Mail to Bob"}});
        from_event("assistant", &pv); // made from the app: the person is looking at it
        from_event(
            "assistant",
            &json!({"kind": "preview", "source": "phone_shortcut", "preview": {"id": "p4", "title": "Mail to Bob"}}),
        );
        from_event("pending", &json!({"id": "q4"}));
        let s = lock(&STATE);
        let ids: Vec<&str> = s.pending.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["q4", "n9", "n10", "p4"]);
        let by = |id: &str| s.pending.iter().find(|i| i.id == id).unwrap().clone();
        assert!(
            !by("q4").line.contains('@')
                && !by("q4").line.contains("://")
                && !by("q4").line.contains("4111")
        );
        assert_eq!(by("n9").kind, Kind::News);
        assert_eq!(
            by("n9").line,
            "Slack: #eng",
            "news says what it is about, not what was said"
        );
        assert_eq!(by("n10").kind, Kind::Done);
        assert_eq!(by("p4").line, "Waiting for your tap: Mail to Bob");
        drop(s);
        lock(&STATE).pending.clear();
    }

    pub(super) static TEST_LOCK: Mutex<()> = Mutex::new(());
}
