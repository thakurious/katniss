//! The phone (PLAN A33, D67): what a phone may do (the verdict of every op), its devices and pairing, and the small
//! pieces both the daemon and the gateway's test double stand on (the event ring, the limits, the idempotency table).
//!
//! The daemon decides, default-deny: [`verdict`] gives one of `allow | tap | slide | laptop` for every op of the
//! capability registry, and anything the registry doesn't know is `laptop`. The coverage test at the bottom fails when
//! an op of the registry has no verdict by rule. Nothing here calls a model.

use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::capabilities::{self as caps, Class, Target};

// ---- verdicts (A33.4) -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Verdict {
    /// Runs when asked; a `local` change offers Undo.
    Allow,
    /// A preview the person confirms with a tap on the phone.
    Tap,
    /// A preview confirmed by a second, deliberate gesture: nothing here can be taken back.
    Slide,
    /// Refused: "That needs your laptop."
    Laptop,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Allow => "allow",
            Verdict::Tap => "tap",
            Verdict::Slide => "slide",
            Verdict::Laptop => "laptop",
        }
    }
}

/// What a device is: the web app, the Siri Shortcut's own token (A33.12) or the watch's (A33.11b). Each answers on its own
/// listener and is judged by its own verdict scope: a token for one is never good for another.
pub const KIND_APP: &str = "app";
pub const KIND_SHORTCUT: &str = "shortcut";
pub const KIND_WATCH: &str = "watch";

/// A watch token ends after this many days (`expires_at`).
pub const WATCH_TOKEN_DAYS: i64 = 90;

/// The listener a kind of device may use: the phone's socket (tailnet only: the app), the Shortcut's one route
/// (`POST /v1/shortcut`, on the same socket: its token is good nowhere else, A33.12) or the watch's (public, one route).
pub fn listener_ok(kind: &str, listener: &str) -> bool {
    match kind {
        KIND_WATCH => listener == "watch",
        KIND_APP => listener == "phone",
        KIND_SHORTCUT => listener == "shortcut",
        _ => false,
    }
}

/// What the watch may read without the person turning more on (A33.11b): the day's plate, timers, her status, the day's summary.
const WATCH_READS: &[&str] = &[
    "todo_list",
    "todo_get",
    "time_running",
    "time_day",
    "day_get",
    "status",
];

/// The verdict for a device of `kind` (its scope). A phone app is judged by [`verdict`]; a watch by less (default-deny,
/// A33.11b): the few reads above, local changes that have an undo, a preview for anything that reaches another person or
/// service, a turn to her; the slide and everything of the laptop's are refused (`needs_laptop`).
pub fn verdict_for(kind: &str, target: Target, op: &str, variant: Option<&str>) -> Verdict {
    let base = verdict(target, op, variant);
    if kind == KIND_SHORTCUT {
        return shortcut_verdict(base, target, op, variant);
    }
    if kind != KIND_WATCH {
        return base;
    }
    if target == Target::Katniss && op == "assistant_turn" {
        return Verdict::Allow;
    }
    // A watch has no controls of the phone's, nor the person's own answers to previews.
    if target != Target::Katniss || op.starts_with("phone_") || PERSONS_OWN.contains(&op) {
        return Verdict::Laptop;
    }
    match base {
        Verdict::Allow => {
            let c = caps::CAPABILITIES.iter().find(|c| {
                c.target == target && c.op == op && (variant.is_none() || c.variant == variant)
            });
            match c {
                Some(c) if c.class == Class::Local && c.undo.is_some() => Verdict::Allow,
                Some(c) if c.class == Class::Read && WATCH_READS.contains(&op) => Verdict::Allow,
                _ => Verdict::Laptop,
            }
        }
        Verdict::Tap => Verdict::Tap,
        Verdict::Slide | Verdict::Laptop => Verdict::Laptop,
    }
}

/// The verdict for the Siri Shortcut's token (A33.12): narrower than the app's. It reads as the app does, changes only what
/// has an undo (a todo, a note), turns anything else that changes something (mail, Slack, Jira, a recording, what costs) into
/// a preview that waits in the app for the person's tap (a Shortcut can be shared with its token inside), makes no answer to a
/// preview of its own and has none of the app's controls; whatever is the laptop's stays the laptop's.
fn shortcut_verdict(base: Verdict, target: Target, op: &str, variant: Option<&str>) -> Verdict {
    if target == Target::Katniss && op == "assistant_turn" {
        return Verdict::Allow;
    }
    if (target == Target::Katniss && op.starts_with("phone_"))
        || PERSONS_OWN.contains(&op)
        || PHONE_OPS_ALLOWED.contains(&op)
    {
        return Verdict::Laptop;
    }
    match base {
        Verdict::Allow => {
            let c = caps::CAPABILITIES.iter().find(|c| {
                c.target == target && c.op == op && (variant.is_none() || c.variant == variant)
            });
            match c {
                Some(c) if c.class == Class::Read => Verdict::Allow,
                Some(c) if c.class == Class::Local && c.undo.is_some() => Verdict::Allow,
                Some(_) => Verdict::Tap,
                // Allowed by name but not a capability (the handshake): nothing a Shortcut needs.
                None if op == "hello" => Verdict::Allow,
                None => Verdict::Laptop,
            }
        }
        other => other,
    }
}

pub const NEEDS_LAPTOP: &str = "That needs your laptop.";
pub const NEEDS_LAPTOP_DETAIL: &str = "Nothing ran. Hands-on work stays at the laptop.";

/// Ops of the phone's own conversation with her that are not capabilities (the registry excludes them because the
/// *model* must never call them) and that a phone's person may: their words, their Stop, their tap on a preview.
const PERSONS_OWN: &[&str] = &[
    "assistant_turn",
    "assistant_stop",
    "assistant_answer",
    "assistant_undo",
    "pending_confirm",
    "pending_discard",
    "confirm_answer",
    "confirm_list",
    "pending_list",
];

/// Ops of the phone itself (A33.6). `phone_pair`, `phone_approve`, `phone_list` and `phone_pause` are the laptop's.
const PHONE_OPS_ALLOWED: &[&str] = &[
    "phone_state",
    "phone_set",
    "phone_rename",
    "phone_test",
    "phone_token",
    "phone_push",
    "phone_revoke",
    "routine_answer",
    "leave_note",
];

/// The `phone {action}` actions the phone's own app may take (`revoke` only for itself: the daemon holds that).
pub const PHONE_ACTIONS_ALLOWED: &[&str] =
    &["state", "set", "rename", "test", "token", "push", "revoke"];

/// What can't be taken back and D64 still asks about (A33.4): the app takes these only with a slide.
pub fn irreversible(op: &str) -> bool {
    matches!(
        op,
        "t3_pr_merge" | "t3_project_remove" | "t3_connect" | "jira_release_version"
    ) || op.starts_with("jira_delete")
        || (op.starts_with("slack_") && op.contains("delete"))
}

/// Ops that act on the laptop itself or reach what stays there: shell, keys, windows, files, the screen, root, mending
/// herself, settings, sign-ins, purges, forgetting, the voiceprint, the clipboard (D38), social posts (D26), secrets.
fn laptop_only(target: Target, op: &str, what: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "hands",
        "heal",
        "settings_",
        "integration_",
        "gmail_",
        "voiceprint",
        "social_",
        "post_",
        "clip_",
        "snippet_",
        "ext_",
        "skill_",
        "backfill_",
        "projects_exclude",
        "vault_",
        "island_",
        "proc_",
        "system_",
        "config_",
        "listen_",
        "wake_",
        "act_",
        "console_",
        "panel_",
        "autostart_",
        "keyboard_",
        "agent_",
        "machine_",
        "voice_",
    ];
    const EXACT: &[&str] = &[
        "learn", // what she keeps about how the person works (D73): the laptop's, like settings
        "forget",
        "open",
        "reveal",
        "copy_path",
        "quick_look",
        "open_url",
        "set_hotkey",
        "app_launch",
        "app_hide",
        "apps_query",
        "home_pin",
        "home_get",
        "thumbnail",
        "preview",
        "search", // the panel's file search: paths and screens stay on the laptop
        "text_of_segment",
        "panel_call",
        "doctor",
        "jobs_retry",
        "jobs_cancel",
        "day_close",
        "meeting_forget",
        "topic_delete", // deletes a conversation (data): the laptop's, until the person gives the phone full control (D71)
        "phone_pair",
        "phone_approve",
        "phone_list",
        "phone_pause",
    ];
    if EXACT.contains(&op) || PREFIXES.iter().any(|p| op.starts_with(p)) {
        // The panel's timers and calculator are the one part of the panel a phone may use (below).
        return !(target == Target::Panel && panel_ok(op));
    }
    let w = what.to_lowercase();
    // Anything that would show or move what the clipboard held (D38), a secret, a token, a password or a window.
    w.contains("clipboard")
        || w.contains("password")
        || w.contains("secret")
        || w.contains("screenshot")
}

/// The panel's ops a phone may call: timers, the calculator, status.
fn panel_ok(op: &str) -> bool {
    op.starts_with("timer_") || matches!(op, "calc" | "calc_history" | "status")
}

/// The verdict of one op. `variant` is `meeting_do`'s action, `routine`'s action, `hands`'s and `heal`'s action.
/// Default-deny: not in the registry and not the person's own → `Laptop`.
pub fn verdict(target: Target, op: &str, variant: Option<&str>) -> Verdict {
    if target == Target::Katniss && op == "phone" {
        // `phone {action}`: the actions of the phone's own app are allowed, the laptop's are not (A33.6).
        return match variant {
            Some(a) if PHONE_ACTIONS_ALLOWED.contains(&a) => Verdict::Allow,
            _ => Verdict::Laptop,
        };
    }
    if target == Target::Katniss {
        // Hold to talk (A33.8): the app's own audio, heard by her ears; the words are a request like a typed one.
        if op == "phone_voice" {
            return Verdict::Allow;
        }
        if let Some(a) = op.strip_prefix("phone_") {
            // The flat names the app speaks.
            return if PHONE_OPS_ALLOWED.contains(&op) && PHONE_ACTIONS_ALLOWED.contains(&a) {
                Verdict::Allow
            } else {
                Verdict::Laptop
            };
        }
        if PERSONS_OWN.contains(&op) || PHONE_OPS_ALLOWED.contains(&op) {
            return Verdict::Allow;
        }
        if op == "hello" {
            return Verdict::Allow;
        }
    }
    // The strictest of the entries that match (an op with variants: the named one, or all when none is named).
    let mut found = false;
    let mut worst = Verdict::Allow;
    for c in caps::CAPABILITIES
        .iter()
        .filter(|c| c.target == target && c.op == op && (variant.is_none() || c.variant == variant))
    {
        found = true;
        worst = worst.max(of_capability(c));
    }
    if !found {
        return Verdict::Laptop;
    }
    worst
}

fn of_capability(c: &caps::Capability) -> Verdict {
    if laptop_only(c.target, c.op, c.what) {
        return Verdict::Laptop;
    }
    if c.target == Target::Panel && !panel_ok(c.op) {
        return Verdict::Laptop;
    }
    if c.target == Target::Katniss {
        let hands_like = matches!(c.op, "hands" | "heal");
        if hands_like {
            return Verdict::Laptop;
        }
        // Deleting a recording or its audio is deleting data (A33.4); starting one is a preview the person taps.
        if (c.op == "meeting_do" && matches!(c.variant, Some("forget" | "delete" | "delete_audio")))
            || (c.op == "meeting_stop" && c.variant == Some("discard"))
        {
            return Verdict::Laptop;
        }
        if matches!(c.op, "meeting_start" | "meeting_resume") {
            return Verdict::Tap;
        }
    }
    if irreversible(c.op) {
        return Verdict::Slide;
    }
    match c.class {
        Class::Read | Class::Local => Verdict::Allow,
        Class::Outside | Class::System | Class::Spend => Verdict::Tap,
    }
}

/// The verdict of a Jira or Slack tool name proposed through `remote_propose` (a preview waits for the person): the
/// five irreversible ones are `slide`, the rest of the writes `tap`.
pub fn tool_verdict(tool: &str) -> Verdict {
    if irreversible(tool) {
        Verdict::Slide
    } else {
        Verdict::Tap
    }
}

/// The table when the phone has full control (`phone.full_control`): one group, every op of every other group in it.
pub fn table_with(full: bool) -> Value {
    let t = table();
    if !full {
        return t;
    }
    let all: Vec<Value> = t
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["ops"].as_array().cloned().unwrap_or_default())
        .collect();
    json!([{
        "verdict": Verdict::Allow.word(),
        "title": "Runs when you ask",
        "items": ["Everything you can do at the laptop: your phone has full control. The laptop's own previews and privacy rules still apply, and a tap is your yes."],
        "ops": all,
    }])
}

/// `GET /v1/hello`'s table, in the daemon's own words: one group per verdict, the ops each covers.
pub fn table() -> Value {
    let groups = [
        (
            Verdict::Allow,
            "Runs when you ask",
            vec![
                "Jira, Slack and your coding threads, as at the laptop",
                "Todos, timers, time, notes",
                "Searching your work, Today, the Inbox",
            ],
        ),
        (
            Verdict::Tap,
            "Waits for your tap on Yes",
            vec![
                "Mail to anyone",
                "Other changes in Slack and Jira",
                "Starting a recording on the laptop",
                "A routine's drafts",
            ],
        ),
        (
            Verdict::Slide,
            "Waits for your slide",
            vec![
                "Merging a pull request",
                "Deleting a Jira issue, or a release",
                "Removing a coding project",
            ],
        ),
        (
            Verdict::Laptop,
            "Only at your laptop",
            vec![
                "Shell, files and keystrokes",
                "Windows and your screen",
                "Root, system updates and mending herself",
                "Settings, sign-ins, deleting or forgetting your data",
                "Clipboard history and social posts",
                "Anything secret: keys, passwords, tokens",
            ],
        ),
    ];
    let mut by: HashMap<Verdict, Vec<String>> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for c in caps::CAPABILITIES
        .iter()
        .filter(|c| c.target == Target::Katniss)
    {
        if seen.insert(c.op) {
            by.entry(verdict(Target::Katniss, c.op, None))
                .or_default()
                .push(c.op.to_string());
        }
    }
    for op in PERSONS_OWN.iter().chain(PHONE_OPS_ALLOWED) {
        if seen.insert(op) {
            by.entry(verdict(Target::Katniss, op, None))
                .or_default()
                .push((*op).to_string());
        }
    }
    for op in ["phone_pair", "phone_approve", "phone_list", "phone_pause"] {
        if seen.insert(op) {
            by.entry(Verdict::Laptop).or_default().push(op.to_string());
        }
    }
    let rows: Vec<Value> = groups
        .into_iter()
        .map(|(v, title, items)| {
            let mut ops = by.remove(&v).unwrap_or_default();
            ops.sort();
            json!({"verdict": v.word(), "title": title, "items": items, "ops": ops})
        })
        .collect();
    Value::Array(rows)
}

// ---- tokens and codes -----------------------------------------------------------------------------------------

pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .expect("the system's random source is readable");
    b
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn sha_hex(s: &str) -> String {
    hex(&Sha256::digest(s.as_bytes()))
}

/// A device token: 256 random bits, hex.
pub fn new_token() -> String {
    hex(&random_bytes(32))
}

/// 8 characters of a 32-symbol alphabet with no `I`, `O`, `0` or `1` (40 bits).
pub const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const CODE_LIFE_SECS: i64 = 300;
pub const CODE_TRIES: i64 = 5;

pub fn new_code() -> String {
    random_bytes(8)
        .iter()
        .map(|b| CODE_ALPHABET[(*b as usize) % CODE_ALPHABET.len()] as char)
        .collect()
}

/// What a person typed, normalised: upper case, only letters and digits.
pub fn normalize_code(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// `K7QM-4D2X` for the laptop's screen.
pub fn show_code(code: &str) -> String {
    if code.len() == 8 {
        format!("{}-{}", &code[..4], &code[4..])
    } else {
        code.to_string()
    }
}

// ---- the device store -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub login: String,
    pub ip: String,
    pub created_at: i64,
    pub last_seen: Option<i64>,
    pub settings: Value,
    /// This phone has a push subscription registered with the laptop (never the subscription itself).
    pub has_push: bool,
}

impl Device {
    pub fn to_json(&self, own: Option<&str>) -> Value {
        json!({"id": self.id, "name": self.name, "kind": self.kind, "self": own == Some(self.id.as_str()),
               "seen": self.last_seen, "paired": self.created_at, "push": self.has_push})
    }
}

const DEV_COLS: &str =
    "id, name, kind, login, ip, created_at, last_seen, settings, (push IS NOT NULL AND push != '')";

fn device_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Device> {
    let settings: String = r.get(7)?;
    Ok(Device {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        login: r.get(3)?,
        ip: r.get(4)?,
        created_at: r.get(5)?,
        last_seen: r.get(6)?,
        settings: serde_json::from_str(&settings).unwrap_or_else(|_| json!({})),
        has_push: r.get::<_, i64>(8)? != 0,
    })
}

/// Why a presented token or login was refused (the closed reasons the gateway turns into a 401/403).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// No such token, or the device was removed: 401, "This phone was removed."
    Revoked,
    /// The tailnet login on the request is not the one that paired this device.
    LoginMismatch,
    /// `required` and none came.
    LoginMissing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Authed {
    pub device: Device,
    /// A new token the phone must keep (the old one lives five more minutes).
    pub rotated: Option<String>,
}

/// Looks a presented token up. `login` is `Tailscale-User-Login` (None: absent). `mode` is `required|optional|off`.
/// Rotates the token when it is `token_days` old. Records last seen.
pub fn authenticate(
    conn: &Connection,
    token: &str,
    login: Option<&str>,
    ip: &str,
    mode: &str,
    token_days: u32,
    now: i64,
) -> Result<Authed, AuthError> {
    let h = sha_hex(token);
    let row: Option<(String, String, Option<i64>)> = conn
        .query_row(
            "SELECT id, login, prev_until FROM phone_devices
             WHERE revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?2) AND (token_hash = ?1 OR (prev_hash = ?1 AND prev_until > ?2))",
            params![h, now],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .unwrap_or(None);
    let Some((id, recorded, _)) = row else {
        return Err(AuthError::Revoked);
    };
    match (mode, login) {
        ("off", _) => {}
        ("required", None) => return Err(AuthError::LoginMissing),
        (_, Some(l)) if !recorded.is_empty() && l != recorded => {
            return Err(AuthError::LoginMismatch)
        }
        ("required", Some(l)) if recorded.is_empty() && l.is_empty() => {
            return Err(AuthError::LoginMissing)
        }
        _ => {}
    }
    let (current, token_at): (String, i64) = conn
        .query_row(
            "SELECT token_hash, token_at FROM phone_devices WHERE id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| AuthError::Revoked)?;
    let mut rotated = None;
    // A watch token is not rotated on use: it ends after its days and a new one is made at the laptop (A33.11b).
    let kind: String = conn
        .query_row("SELECT kind FROM phone_devices WHERE id = ?1", [&id], |r| {
            r.get(0)
        })
        .unwrap_or_default();
    // A Shortcut's token isn't rotated either: a Shortcut has nowhere to keep a new one (A33.12).
    if kind == KIND_APP && current == h && now - token_at >= i64::from(token_days) * 86_400 {
        let next = new_token();
        // The old token lives until `prev_until`: a dropped reply can't lock the phone out.
        let _ = conn.execute(
            "UPDATE phone_devices SET prev_hash = token_hash, prev_until = ?4, token_hash = ?3, token_at = ?2 WHERE id = ?1",
            params![id, now, sha_hex(&next), now + 300],
        );
        rotated = Some(next);
    }
    let _ = conn.execute(
        "UPDATE phone_devices SET last_seen = ?2, last_ip = ?3 WHERE id = ?1",
        params![id, now, ip],
    );
    let device = conn
        .query_row(
            &format!("SELECT {DEV_COLS} FROM phone_devices WHERE id = ?1"),
            [&id],
            device_row,
        )
        .map_err(|_| AuthError::Revoked)?;
    Ok(Authed { device, rotated })
}

pub fn devices(conn: &Connection) -> Vec<Device> {
    conn.prepare(&format!(
        "SELECT {DEV_COLS} FROM phone_devices WHERE revoked_at IS NULL ORDER BY created_at, id"
    ))
    .and_then(|mut s| s.query_map([], device_row).map(|r| r.flatten().collect()))
    .unwrap_or_default()
}

pub fn device(conn: &Connection, id: &str) -> Option<Device> {
    conn.query_row(
        &format!("SELECT {DEV_COLS} FROM phone_devices WHERE id = ?1 AND revoked_at IS NULL"),
        [id],
        device_row,
    )
    .optional()
    .unwrap_or(None)
}

/// A device by id or by words of its name (exactly one must match).
pub fn find_device(conn: &Connection, which: &str) -> Result<Device, String> {
    if let Some(d) = device(conn, which) {
        return Ok(d);
    }
    let w = which.trim().to_lowercase();
    let all = devices(conn);
    // A Shortcut is "<phone> shortcut" to a person's words: "iPhone" is the phone, "iPhone shortcut" its Shortcut.
    let key = |d: &Device| {
        if d.kind == KIND_SHORTCUT {
            format!("{} shortcut", d.name.to_lowercase())
        } else {
            d.name.to_lowercase()
        }
    };
    if let Some(d) = all.iter().find(|d| key(d) == w) {
        return Ok(d.clone());
    }
    let hits: Vec<&Device> = all.iter().filter(|d| key(d).contains(&w)).collect();
    match hits.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("no phone called {which:?}")),
        _ => Err(format!(
            "more than one phone matches {which:?}; name it fully or use its id"
        )),
    }
}

/// Removes a device: the hash and the push subscription are deleted at once (A33.3). Returns whether one was removed.
pub fn revoke(conn: &Connection, id: &str, now: i64) -> bool {
    // The Shortcut tokens made on a phone go with it (a lost phone has Shortcuts too).
    let _ = conn.execute(
        "UPDATE phone_devices SET revoked_at = ?2, token_hash = 'revoked:' || id, push = NULL
         WHERE kind = 'shortcut' AND revoked_at IS NULL AND json_extract(settings, '$.of') = ?1",
        params![id, now],
    );
    conn.execute(
        "UPDATE phone_devices SET revoked_at = ?2, token_hash = 'revoked:' || id, prev_hash = NULL, prev_until = NULL, push = NULL
         WHERE id = ?1 AND revoked_at IS NULL",
        params![id, now],
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

pub fn rename(conn: &Connection, id: &str, name: &str) -> bool {
    let name: String = name.trim().chars().take(40).collect();
    !name.is_empty()
        && conn
            .execute(
                "UPDATE phone_devices SET name = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                params![id, name],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
}

/// Sets one of this phone's own choices (`notify.ask`, `away_only`, `quiet`, …). The keys are the closed list below.
pub const SETTING_KEYS: &[&str] = &[
    "notify.ask",
    "notify.done",
    "notify.news",
    "notify.brief",
    "away_only",
    "push_detail",
    "quiet",
    "speak_replies",
    "speak_laptop",
];

pub fn default_settings() -> Value {
    json!({"notify": {"ask": true, "done": true, "news": false, "brief": false}, "away_only": true,
           "push_detail": "line", "quiet": {"on": false, "from": "22:00", "to": "07:00"}, "speak_replies": false,
           "speak_laptop": false})
}

pub fn settings_of(d: &Device) -> Value {
    let mut base = default_settings();
    if let (Some(b), Some(s)) = (base.as_object_mut(), d.settings.as_object()) {
        for (k, v) in s {
            b.insert(k.clone(), v.clone());
        }
    }
    base
}

pub fn set_setting(conn: &Connection, id: &str, key: &str, value: &Value) -> Result<Value, String> {
    if !SETTING_KEYS.contains(&key) {
        return Err("I don't know that notification choice.".into());
    }
    let d = device(conn, id).ok_or("that phone isn't paired")?;
    let mut s = settings_of(&d);
    match key.split_once('.') {
        Some((a, b)) => {
            let Some(v) = value.as_bool() else {
                return Err("That choice is on or off.".into());
            };
            s[a][b] = json!(v);
        }
        None => match key {
            "away_only" | "speak_replies" | "speak_laptop" if value.is_boolean() => {
                s[key] = value.clone()
            }
            "push_detail" if matches!(value.as_str(), Some("line" | "generic")) => {
                s[key] = value.clone()
            }
            "quiet" if value.is_object() => {
                let hhmm = |k: &str| {
                    value[k].as_str().is_some_and(|t| {
                        t.len() == 5 && t.as_bytes()[2] == b':' && {
                            let (h, m) = (t[..2].parse::<u32>(), t[3..].parse::<u32>());
                            matches!((h, m), (Ok(h), Ok(m)) if h < 24 && m < 60)
                        }
                    })
                };
                if !(value["on"].is_boolean() && hhmm("from") && hhmm("to")) {
                    return Err("Quiet hours need on or off and two times like 22:00.".into());
                }
                s[key] = json!({"on": value["on"], "from": value["from"], "to": value["to"]});
            }
            _ => return Err("That value doesn't fit that choice.".into()),
        },
    }
    conn.execute(
        "UPDATE phone_devices SET settings = ?2 WHERE id = ?1",
        params![id, s.to_string()],
    )
    .map_err(|e| e.to_string())?;
    Ok(s)
}

// ---- pairing (A33.3) ------------------------------------------------------------------------------------------

/// A new code (older open ones die: one at a time). Returns the code to show and when it ends.
pub fn issue_code(conn: &Connection, now: i64) -> rusqlite::Result<(String, i64)> {
    conn.execute(
        "UPDATE phone_codes SET state = 'dead' WHERE state = 'open'",
        [],
    )?;
    let code = new_code();
    let end = now + CODE_LIFE_SECS;
    conn.execute(
        "INSERT INTO phone_codes(code_hash, created_at, expires_at) VALUES(?1, ?2, ?3)",
        params![sha_hex(&code), now, end],
    )?;
    Ok((code, end))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim {
    /// The code is right: the laptop must now say yes. `id` is the pairing.
    Asked {
        id: i64,
    },
    /// Wrong or used or expired; `tries_left` of the code that is open (0 if none).
    Bad {
        tries_left: i64,
    },
    /// Killed by wrong tries (or none open): ask the laptop for a new one.
    Locked,
    Expired,
}

/// A phone posts a code. Right: the code is claimed (single use) and waits for the laptop's yes. Wrong: counted against the
/// open code, which dies at the fifth.
pub fn claim(conn: &Connection, input: &str, name: &str, login: &str, ip: &str, now: i64) -> Claim {
    let open: Option<(i64, String, i64, i64)> = conn
        .query_row(
            "SELECT id, code_hash, expires_at, tries FROM phone_codes WHERE state = 'open' ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .unwrap_or(None);
    let Some((id, hash, expires, tries)) = open else {
        return Claim::Locked;
    };
    if now >= expires {
        let _ = conn.execute("UPDATE phone_codes SET state = 'dead' WHERE id = ?1", [id]);
        return Claim::Expired;
    }
    let given = normalize_code(input);
    if given.len() == 8 && sha_hex(&given) == hash {
        let name: String = name.trim().chars().take(40).collect();
        let _ = conn.execute(
            "UPDATE phone_codes SET state = 'claimed', pair_name = ?2, login = ?3, ip = ?4 WHERE id = ?1",
            params![id, if name.is_empty() { "iPhone" } else { &name }, login, ip],
        );
        return Claim::Asked { id };
    }
    let tries = tries + 1;
    if tries >= CODE_TRIES {
        let _ = conn.execute(
            "UPDATE phone_codes SET state = 'dead', tries = ?2 WHERE id = ?1",
            params![id, tries],
        );
        return Claim::Locked;
    }
    let _ = conn.execute(
        "UPDATE phone_codes SET tries = ?2 WHERE id = ?1",
        params![id, tries],
    );
    Claim::Bad {
        tries_left: CODE_TRIES - tries,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pairing {
    pub id: i64,
    pub name: String,
    pub login: String,
    pub ip: String,
    pub state: String,
    pub expires_at: i64,
}

pub fn pairing(conn: &Connection, id: i64) -> Option<Pairing> {
    conn.query_row(
        "SELECT id, COALESCE(pair_name, 'iPhone'), COALESCE(login, ''), COALESCE(ip, ''), state, expires_at FROM phone_codes WHERE id = ?1",
        [id],
        |r| Ok(Pairing { id: r.get(0)?, name: r.get(1)?, login: r.get(2)?, ip: r.get(3)?, state: r.get(4)?, expires_at: r.get(5)? }),
    )
    .optional()
    .unwrap_or(None)
}

/// Pairings waiting for the laptop's answer, oldest first.
pub fn asking(conn: &Connection, now: i64) -> Vec<Pairing> {
    conn.prepare(
        "SELECT id FROM phone_codes WHERE state = 'claimed' AND expires_at + ?1 > ?2 ORDER BY id",
    )
    .and_then(|mut s| {
        s.query_map(params![CODE_LIFE_SECS, now], |r| r.get::<_, i64>(0))
            .map(|r| r.flatten().collect::<Vec<_>>())
    })
    .unwrap_or_default()
    .into_iter()
    .filter_map(|id| pairing(conn, id))
    .collect()
}

/// The laptop's answer. Yes: a device exists and its token is returned (once; only its hash is kept). No: declined.
pub fn answer(
    conn: &Connection,
    id: i64,
    allow: bool,
    now: i64,
) -> Result<Option<(Device, String)>, String> {
    let p = pairing(conn, id).ok_or("there's no such pairing")?;
    if p.state != "claimed" {
        return Err("That pairing was already answered.".into());
    }
    if !allow {
        let _ = conn.execute(
            "UPDATE phone_codes SET state = 'declined' WHERE id = ?1",
            [id],
        );
        return Ok(None);
    }
    let token = new_token();
    let dev = hex(&random_bytes(3));
    let dev_id = format!("d-{dev}");
    conn.execute(
        "INSERT INTO phone_devices(id, name, kind, login, ip, token_hash, token_at, created_at, last_ip)
         VALUES(?1, ?2, 'app', ?3, ?4, ?5, ?6, ?6, ?4)",
        params![dev_id, p.name, p.login, p.ip, sha_hex(&token), now],
    )
    .map_err(|e| e.to_string())?;
    let _ = conn.execute(
        "UPDATE phone_codes SET state = 'approved', device_id = ?2 WHERE id = ?1",
        params![id, dev_id],
    );
    let d = device(conn, &dev_id).ok_or("the device was not stored")?;
    Ok(Some((d, token)))
}

/// A device of kind `shortcut`: a second token of its own (A33.12), minted for an app device and shown once. It is listed
/// in Settings as "Shortcut", never rotated (a Shortcut can't take a new one), removed with the phone it was made on, and
/// a new one replaces the old at once (one live token per phone: pressing "Copy token" again is the rotation).
pub fn mint_shortcut(
    conn: &Connection,
    of: &Device,
    now: i64,
) -> rusqlite::Result<(Device, String)> {
    conn.execute(
        "UPDATE phone_devices SET revoked_at = ?1, token_hash = 'revoked:' || id
         WHERE kind = 'shortcut' AND revoked_at IS NULL AND json_extract(settings, '$.of') = ?2",
        params![now, of.id],
    )?;
    let token = new_token();
    let id = format!("s-{}", hex(&random_bytes(3)));
    conn.execute(
        "INSERT INTO phone_devices(id, name, kind, login, ip, token_hash, token_at, created_at, settings)
         VALUES(?1, ?2, 'shortcut', ?3, ?4, ?5, ?6, ?6, ?7)",
        params![
            id,
            of.name,
            of.login,
            of.ip,
            sha_hex(&token),
            now,
            json!({"of": of.id}).to_string()
        ],
    )?;
    let d = device(conn, &id).expect("just stored");
    Ok((d, token))
}

/// The Shortcut devices made on `app` (live ones).
pub fn shortcuts_of(conn: &Connection, app: &str) -> Vec<Device> {
    devices(conn)
        .into_iter()
        .filter(|d| d.kind == KIND_SHORTCUT && d.settings["of"] == json!(app))
        .collect()
}

/// A device of kind `watch`: its own token, ending after [`WATCH_TOKEN_DAYS`]. A new one replaces any earlier one at once
/// (the old dies). Returns the device and the token, shown once.
pub fn mint_watch(conn: &Connection, of: &Device, now: i64) -> rusqlite::Result<(Device, String)> {
    conn.execute(
        "UPDATE phone_devices SET revoked_at = ?1, token_hash = 'revoked:' || id WHERE kind = 'watch' AND revoked_at IS NULL",
        [now],
    )?;
    let token = new_token();
    let id = format!("w-{}", hex(&random_bytes(3)));
    conn.execute(
        "INSERT INTO phone_devices(id, name, kind, login, ip, token_hash, token_at, created_at, expires_at)
         VALUES(?1, ?2, 'watch', ?3, ?4, ?5, ?6, ?6, ?7)",
        params![id, format!("{} (watch)", of.name), of.login, of.ip, sha_hex(&token), now, now + WATCH_TOKEN_DAYS * 86_400],
    )?;
    let d = device(conn, &id).expect("just stored");
    Ok((d, token))
}

// ---- the audit ------------------------------------------------------------------------------------------------

pub fn audit(
    conn: &Connection,
    device: &str,
    op: &str,
    class: &str,
    outcome: &str,
    words: &str,
    now: i64,
) {
    let words: String = words.chars().take(120).collect();
    let _ = conn.execute(
        "INSERT INTO phone_audit(at, device, op, class, outcome, words) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        params![now, device, op, class, outcome, words],
    );
    // The log is kept 90 days.
    let _ = conn.execute("DELETE FROM phone_audit WHERE at < ?1", [now - 90 * 86_400]);
}

/// The last `n` calls, newest first: `{at, words, outcome}` for the phone's Settings, with the device and op for the laptop.
pub fn activity(conn: &Connection, device: Option<&str>, n: i64) -> Vec<Value> {
    let sql = "SELECT at, device, op, class, outcome, words FROM phone_audit WHERE (?1 IS NULL OR device = ?1) ORDER BY id DESC LIMIT ?2";
    conn.prepare(sql)
        .and_then(|mut s| {
            s.query_map(params![device, n], |r| {
                Ok(json!({"at": r.get::<_, i64>(0)?, "device": r.get::<_, String>(1)?, "op": r.get::<_, String>(2)?,
                          "class": r.get::<_, String>(3)?, "outcome": r.get::<_, String>(4)?, "words": r.get::<_, String>(5)?}))
            })
            .map(|r| r.flatten().collect())
        })
        .unwrap_or_default()
}

// ---- the event ring (A33.5) -----------------------------------------------------------------------------------

pub const RING_SIZE: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: u64,
    pub name: String,
    pub data: Value,
}

#[derive(Debug, PartialEq)]
pub enum Replay {
    /// What came after `after`, oldest first.
    Events(Vec<Event>),
    /// The client is further behind than the ring (or from before a restart): it reloads the state.
    Resync,
}

/// The last 200 events with monotonic ids, and replay by `Last-Event-ID`.
pub struct Ring {
    inner: Mutex<(u64, VecDeque<Event>)>,
}

impl Default for Ring {
    fn default() -> Self {
        Self {
            inner: Mutex::new((1, VecDeque::new())),
        }
    }
}

impl Ring {
    pub fn push(&self, name: &str, data: Value) -> Event {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let ev = Event {
            id: g.0,
            name: name.into(),
            data,
        };
        g.0 += 1;
        g.1.push_back(ev.clone());
        while g.1.len() > RING_SIZE {
            g.1.pop_front();
        }
        ev
    }

    pub fn last_id(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).0 - 1
    }

    pub fn since(&self, after: u64) -> Replay {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let next = g.0;
        let first = g.1.front().map_or(next, |e| e.id);
        // `after` ahead of anything issued: the daemon restarted since the client last saw an id.
        if after >= next || after + 1 < first {
            return Replay::Resync;
        }
        Replay::Events(g.1.iter().filter(|e| e.id > after).cloned().collect())
    }
}

// ---- limits (A33.3) -------------------------------------------------------------------------------------------

/// 60 ops and 6 turns a minute per device.
pub const OPS_PER_MINUTE: usize = 60;
pub const TURNS_PER_MINUTE: usize = 6;

#[derive(Default)]
pub struct Limiter {
    seen: Mutex<HashMap<(String, &'static str), VecDeque<i64>>>,
}

impl Limiter {
    /// Counts one call at `now_ms`; false when the device is over `limit` in the last minute.
    pub fn hit(&self, device: &str, kind: &'static str, limit: usize, now_ms: i64) -> bool {
        let mut g = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let q = g.entry((device.to_string(), kind)).or_default();
        while q.front().is_some_and(|t| now_ms - t >= 60_000) {
            q.pop_front();
        }
        if q.len() >= limit {
            return false;
        }
        q.push_back(now_ms);
        true
    }
}

// ---- idempotency (V7) -----------------------------------------------------------------------------------------

pub const IDEM_LIFE_MS: i64 = 600_000;

pub enum Idem {
    /// First time: run it, then `finish`.
    Run,
    /// Already answered: the same reply again.
    Replay(Value),
    /// The first copy is still running.
    Busy,
}

/// When a key was first seen and, once it finished, the reply to replay.
type IdemEntry = (i64, Option<Value>);

#[derive(Default)]
pub struct IdemTable {
    seen: Mutex<HashMap<(String, String), IdemEntry>>,
}

impl IdemTable {
    pub fn begin(&self, device: &str, key: &str, now_ms: i64) -> Idem {
        let mut g = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|_, (at, _)| now_ms - *at < IDEM_LIFE_MS);
        match g.get(&(device.to_string(), key.to_string())) {
            Some((_, Some(v))) => Idem::Replay(v.clone()),
            Some((_, None)) => Idem::Busy,
            None => {
                g.insert((device.to_string(), key.to_string()), (now_ms, None));
                Idem::Run
            }
        }
    }

    pub fn finish(&self, device: &str, key: &str, reply: &Value) {
        let mut g = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = g.get_mut(&(device.to_string(), key.to_string())) {
            e.1 = Some(reply.clone());
        }
    }

    /// The first copy failed before it ran (it can be retried).
    pub fn forget(&self, device: &str, key: &str) {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(device.to_string(), key.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        crate::db::open_in_memory().expect("db")
    }

    #[test]
    fn every_op_of_the_registry_has_a_verdict_and_the_hands_and_settings_are_the_laptops() {
        let mut counts = HashMap::new();
        for c in caps::CAPABILITIES {
            let v = verdict(c.target, c.op, c.variant);
            *counts.entry(v).or_insert(0) += 1;
            // Read and local ops of Katniss are allowed unless they reach what stays on the laptop.
            if c.target == Target::Katniss
                && c.op != "phone"
                && matches!(c.class, Class::Read)
                && !laptop_only(c.target, c.op, c.what)
            {
                assert_eq!(v, Verdict::Allow, "{} is a read", c.label());
            }
            if matches!(c.op, "hands" | "heal") {
                assert_eq!(v, Verdict::Laptop, "{}", c.label());
            }
        }
        assert!(counts.len() == 4, "all four verdicts are used: {counts:?}");
        for op in [
            "settings_set",
            "integration_purge",
            "gmail_connect",
            "voiceprint_enroll",
            "clip_query",
            "system_run",
        ] {
            let t = if op == "clip_query" || op == "system_run" {
                Target::Panel
            } else {
                Target::Katniss
            };
            assert_eq!(verdict(t, op, None), Verdict::Laptop, "{op}");
        }
        for (op, want) in [
            ("todo_list", Verdict::Allow),
            ("todo_status", Verdict::Allow),
            ("mail_compose", Verdict::Tap),
            ("t3_pr_merge", Verdict::Slide),
            ("assistant_turn", Verdict::Allow),
            ("pending_confirm", Verdict::Allow),
            ("phone_pair", Verdict::Laptop),
            ("no_such_op", Verdict::Laptop),
            ("subscribe", Verdict::Laptop),
        ] {
            assert_eq!(verdict(Target::Katniss, op, None), want, "{op}");
        }
        assert_eq!(verdict(Target::Panel, "timer_start", None), Verdict::Allow);
        assert_eq!(verdict(Target::Panel, "proc_kill", None), Verdict::Laptop);
        assert_eq!(verdict(Target::Panel, "no_such_op", None), Verdict::Laptop);
    }

    #[test]
    fn the_irreversible_ones_need_the_slide() {
        for op in [
            "t3_pr_merge",
            "jira_delete_issue",
            "jira_delete_comment",
            "jira_release_version",
            "t3_project_remove",
            "t3_connect",
            "slack_delete_message",
        ] {
            assert!(irreversible(op), "{op}");
            assert_eq!(tool_verdict(op), Verdict::Slide, "{op}");
        }
        assert!(!irreversible("jira_move"));
        assert_eq!(tool_verdict("jira_transition"), Verdict::Tap);
        // Whatever the registry says, an irreversible op is never looser than slide.
        for c in caps::CAPABILITIES.iter().filter(|c| irreversible(c.op)) {
            assert!(
                verdict(c.target, c.op, c.variant) >= Verdict::Slide,
                "{}",
                c.label()
            );
        }
    }

    #[test]
    fn the_table_lists_each_op_once_under_its_verdict() {
        let t = table();
        let groups = t.as_array().unwrap();
        assert_eq!(groups.len(), 4);
        let mut seen = std::collections::HashSet::new();
        for g in groups {
            let v = g["verdict"].as_str().unwrap();
            for op in g["ops"].as_array().unwrap() {
                let op = op.as_str().unwrap();
                assert!(seen.insert(op.to_string()), "{op} twice");
                let want = if op.starts_with("phone_") && !PHONE_OPS_ALLOWED.contains(&op) {
                    Verdict::Laptop
                } else {
                    verdict(Target::Katniss, op, None)
                };
                assert_eq!(want.word(), v, "{op}");
            }
            assert!(!g["items"].as_array().unwrap().is_empty());
        }
    }

    #[test]
    fn codes_are_eight_characters_and_normalise() {
        let c = new_code();
        assert_eq!(c.len(), 8);
        assert!(c.bytes().all(|b| CODE_ALPHABET.contains(&b)));
        assert_eq!(normalize_code(" k7qm-4d2x "), "K7QM4D2X");
        assert_eq!(show_code("K7QM4D2X"), "K7QM-4D2X");
    }

    #[test]
    fn a_code_pairs_once_and_the_laptops_yes_makes_a_device_whose_token_is_never_stored() {
        let c = db();
        let (code, end) = issue_code(&c, 1000).unwrap();
        assert_eq!(end, 1300);
        let id = match claim(
            &c,
            &show_code(&code),
            "My iPhone",
            "me@x",
            "100.1.1.1",
            1010,
        ) {
            Claim::Asked { id } => id,
            other => panic!("{other:?}"),
        };
        // Single use: the same code again is wrong now (it is no longer open).
        assert_eq!(claim(&c, &code, "x", "", "", 1011), Claim::Locked);
        assert_eq!(asking(&c, 1012).len(), 1);
        let (dev, token) = answer(&c, id, true, 1020).unwrap().expect("a device");
        assert_eq!(
            (dev.name.as_str(), dev.login.as_str()),
            ("My iPhone", "me@x")
        );
        assert_eq!(token.len(), 64);
        let stored: String = c
            .query_row("SELECT token_hash FROM phone_devices", [], |r| r.get(0))
            .unwrap();
        assert_ne!(stored, token);
        assert_eq!(stored, sha_hex(&token));
        assert!(answer(&c, id, true, 1021).is_err(), "answered once");
        let a = authenticate(&c, &token, Some("me@x"), "100.1.1.1", "optional", 7, 1030).unwrap();
        assert_eq!(a.device.id, dev.id);
        assert!(a.rotated.is_none());
        assert_eq!(devices(&c).len(), 1);
    }

    #[test]
    fn five_wrong_tries_kill_the_code_and_an_old_code_expires() {
        let c = db();
        let (code, _) = issue_code(&c, 0).unwrap();
        for left in [4, 3, 2, 1] {
            assert_eq!(
                claim(&c, "AAAAAAAA", "x", "", "", 1),
                Claim::Bad { tries_left: left }
            );
        }
        assert_eq!(claim(&c, "AAAAAAAA", "x", "", "", 1), Claim::Locked);
        assert_eq!(
            claim(&c, &code, "x", "", "", 2),
            Claim::Locked,
            "the right one is dead too"
        );
        let (code, _) = issue_code(&c, 100).unwrap();
        assert_eq!(
            claim(&c, &code, "x", "", "", 100 + CODE_LIFE_SECS),
            Claim::Expired
        );
        let (_, _) = issue_code(&c, 1000).unwrap();
        assert_eq!(
            issue_code(&c, 1001).map(|x| x.1).unwrap(),
            1001 + CODE_LIFE_SECS
        );
        let open: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM phone_codes WHERE state='open'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(open, 1, "one open code at a time");
    }

    #[test]
    fn the_laptops_no_makes_no_device() {
        let c = db();
        let (code, _) = issue_code(&c, 0).unwrap();
        let Claim::Asked { id } = claim(&c, &code, "iPhone", "", "", 1) else {
            panic!()
        };
        assert!(answer(&c, id, false, 2).unwrap().is_none());
        assert!(devices(&c).is_empty());
        assert_eq!(pairing(&c, id).unwrap().state, "declined");
    }

    fn paired(c: &Connection, login: &str) -> (Device, String) {
        let (code, _) = issue_code(c, 0).unwrap();
        let Claim::Asked { id } = claim(c, &code, "iPhone", login, "100.2.2.2", 1) else {
            panic!()
        };
        answer(c, id, true, 2).unwrap().unwrap()
    }

    #[test]
    fn the_login_header_is_checked_by_mode_and_a_revoked_token_is_401() {
        let c = db();
        let (dev, token) = paired(&c, "me@x");
        let go = |l: Option<&str>, m: &str| {
            authenticate(&c, &token, l, "", m, 7, 10).map(|a| a.device.id)
        };
        assert!(go(Some("me@x"), "required").is_ok());
        assert_eq!(go(Some("you@x"), "optional"), Err(AuthError::LoginMismatch));
        assert_eq!(go(Some("you@x"), "required"), Err(AuthError::LoginMismatch));
        assert!(
            go(None, "optional").is_ok(),
            "absent header: optional lets the token be the authority"
        );
        assert_eq!(go(None, "required"), Err(AuthError::LoginMissing));
        assert!(go(Some("you@x"), "off").is_ok());
        assert_eq!(
            authenticate(&c, "nope", None, "", "off", 7, 10),
            Err(AuthError::Revoked)
        );
        assert!(revoke(&c, &dev.id, 20));
        assert_eq!(go(Some("me@x"), "off"), Err(AuthError::Revoked));
        assert!(!revoke(&c, &dev.id, 21), "removed once");
        assert!(devices(&c).is_empty());
    }

    #[test]
    fn a_token_is_replaced_after_its_days_and_the_old_one_lives_five_minutes() {
        let c = db();
        let (_, token) = paired(&c, "");
        let day = 86_400;
        let a = authenticate(&c, &token, None, "", "off", 7, 7 * day + 2).unwrap();
        let next = a.rotated.expect("rotated");
        assert_ne!(next, token);
        assert!(
            authenticate(&c, &token, None, "", "off", 7, 7 * day + 100).is_ok(),
            "the old one lives on"
        );
        assert_eq!(
            authenticate(&c, &token, None, "", "off", 7, 7 * day + 2 + 301),
            Err(AuthError::Revoked)
        );
        let b = authenticate(&c, &next, None, "", "off", 7, 7 * day + 400).unwrap();
        assert!(b.rotated.is_none(), "not again until it is old");
    }

    #[test]
    fn a_phones_own_choices_are_a_closed_list_and_validated() {
        let c = db();
        let (dev, _) = paired(&c, "");
        let s = set_setting(&c, &dev.id, "notify.news", &json!(true)).unwrap();
        assert_eq!(s["notify"]["news"], json!(true));
        assert!(set_setting(&c, &dev.id, "notify.nope", &json!(true)).is_err());
        assert!(set_setting(&c, &dev.id, "push_detail", &json!("everything")).is_err());
        assert!(set_setting(
            &c,
            &dev.id,
            "quiet",
            &json!({"on": true, "from": "25:00", "to": "07:00"})
        )
        .is_err());
        let s = set_setting(
            &c,
            &dev.id,
            "quiet",
            &json!({"on": true, "from": "22:30", "to": "07:00"}),
        )
        .unwrap();
        assert_eq!(s["quiet"]["from"], json!("22:30"));
        assert_eq!(
            settings_of(&device(&c, &dev.id).unwrap())["quiet"]["on"],
            json!(true)
        );
        assert!(rename(&c, &dev.id, "  Work phone "));
        assert_eq!(find_device(&c, "work").unwrap().id, dev.id);
        assert!(find_device(&c, "tablet").is_err());
    }

    #[test]
    fn the_ring_replays_by_id_and_asks_a_far_behind_client_to_resync() {
        let r = Ring::default();
        assert_eq!(r.since(0), Replay::Events(vec![]));
        for i in 0..250 {
            r.push("assistant", json!({"i": i}));
        }
        assert_eq!(r.last_id(), 250);
        match r.since(248) {
            Replay::Events(v) => {
                assert_eq!(v.iter().map(|e| e.id).collect::<Vec<_>>(), vec![249, 250])
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(r.since(10), Replay::Resync, "the ring holds 200");
        assert_eq!(r.since(300), Replay::Resync, "from before a restart");
        match r.since(50) {
            Replay::Events(v) => assert_eq!(v.len(), 200),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn limits_count_a_minute_per_device_and_kind() {
        let l = Limiter::default();
        for i in 0..TURNS_PER_MINUTE {
            assert!(l.hit("d", "turn", TURNS_PER_MINUTE, i as i64), "{i}");
        }
        assert!(!l.hit("d", "turn", TURNS_PER_MINUTE, 1000));
        assert!(l.hit("e", "turn", TURNS_PER_MINUTE, 1000), "another device");
        assert!(l.hit("d", "op", OPS_PER_MINUTE, 1000), "another kind");
        assert!(
            l.hit("d", "turn", TURNS_PER_MINUTE, 60_001),
            "a minute later"
        );
    }

    #[test]
    fn a_retried_key_replays_the_first_answer_and_a_running_one_is_busy() {
        let t = IdemTable::default();
        assert!(matches!(t.begin("d", "k", 0), Idem::Run));
        assert!(matches!(t.begin("d", "k", 1), Idem::Busy));
        t.finish("d", "k", &json!({"ok": true, "said": "Sent."}));
        match t.begin("d", "k", 2) {
            Idem::Replay(v) => assert_eq!(v["said"], "Sent."),
            _ => panic!(),
        }
        assert!(
            matches!(t.begin("e", "k", 2), Idem::Run),
            "keys are per device"
        );
        assert!(
            matches!(t.begin("d", "k", IDEM_LIFE_MS + 5), Idem::Run),
            "ten minutes"
        );
        t.forget("e", "k");
        assert!(matches!(t.begin("e", "k", 3), Idem::Run));
    }

    #[test]
    fn the_audit_keeps_the_calls_newest_first() {
        let c = db();
        audit(&c, "d-1", "todo_list", "read", "ok", "Five open.", 10);
        audit(&c, "d-1", "hands", "laptop", "refused", "needs_laptop", 11);
        audit(&c, "d-2", "todo_list", "read", "ok", "", 12);
        let mine = activity(&c, Some("d-1"), 20);
        assert_eq!(mine.len(), 2);
        assert_eq!(mine[0]["op"], "hands");
        assert_eq!(activity(&c, None, 20).len(), 3);
    }

    #[test]
    fn a_phone_can_choose_to_have_her_replies_spoken_at_the_laptop() {
        let c = db();
        let (dev, _) = paired(&c, "");
        assert_eq!(
            settings_of(&dev)["speak_laptop"],
            json!(false),
            "silent in the room by default"
        );
        let after = set_setting(&c, &dev.id, "speak_laptop", &json!(true)).unwrap();
        assert_eq!(after["speak_laptop"], json!(true));
        assert_eq!(
            settings_of(&device(&c, &dev.id).unwrap())["speak_laptop"],
            json!(true)
        );
        assert!(
            set_setting(&c, &dev.id, "speak_laptop", &json!("loud")).is_err(),
            "on or off only"
        );
    }

    #[test]
    fn with_full_control_the_table_is_one_allow_group_holding_every_op() {
        let normal = table();
        let all: usize = normal
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["ops"].as_array().unwrap().len())
            .sum();
        assert!(normal.as_array().unwrap().len() > 1);
        let full = table_with(true);
        let groups = full.as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["verdict"], "allow");
        assert_eq!(groups[0]["ops"].as_array().unwrap().len(), all);
        assert_eq!(table_with(false), normal);
    }

    /// `cargo test -p katniss-core print_the_verdicts -- --ignored --nocapture`: the table for a human to read.
    #[test]
    fn a_watch_is_judged_by_less_and_has_its_own_listener() {
        use Verdict::*;
        let k = Target::Katniss;
        assert_eq!(verdict_for(KIND_APP, k, "todo_list", None), Allow);
        assert_eq!(
            verdict_for(KIND_WATCH, k, "todo_list", None),
            Allow,
            "the day's plate is on"
        );
        assert_eq!(
            verdict_for(KIND_WATCH, k, "meeting_list", None),
            Laptop,
            "meeting content is off by default"
        );
        assert_eq!(
            verdict_for(KIND_WATCH, k, "todo_add", None),
            Allow,
            "a local change with an undo"
        );
        assert_eq!(verdict_for(KIND_WATCH, k, "assistant_turn", None), Allow);
        assert_eq!(
            verdict_for(KIND_WATCH, k, "mail_compose", None),
            Tap,
            "reaching someone is a preview"
        );
        assert_eq!(
            verdict_for(KIND_WATCH, k, "t3_pr_merge", None),
            Laptop,
            "no slide on the wrist"
        );
        assert_eq!(verdict_for(KIND_WATCH, k, "hands", Some("shell")), Laptop);
        assert_eq!(
            verdict_for(KIND_WATCH, k, "pending_confirm", None),
            Laptop,
            "a watch never confirms"
        );
        assert_eq!(verdict_for(KIND_WATCH, k, "phone_revoke", None), Laptop);
        assert_eq!(
            verdict_for(KIND_WATCH, Target::Panel, "timer_start", None),
            Laptop
        );
        assert!(listener_ok(KIND_WATCH, "watch") && !listener_ok(KIND_WATCH, "phone"));
        assert!(listener_ok(KIND_APP, "phone") && !listener_ok(KIND_APP, "watch"));
        // The Shortcut's token opens its one door (`POST /v1/shortcut`) and not the app's; the app's does not open the Shortcut's.
        assert!(listener_ok(KIND_SHORTCUT, "shortcut") && !listener_ok(KIND_SHORTCUT, "phone"));
        assert!(!listener_ok(KIND_APP, "shortcut") && !listener_ok("other", "phone"));
    }

    fn app(c: &Connection) -> (Device, String) {
        let (code, _) = issue_code(c, 1000).unwrap();
        let Claim::Asked { id } = claim(c, &code, "iPhone", "me@x", "100.1.1.1", 1010) else {
            panic!("claim")
        };
        answer(c, id, true, 1020).unwrap().expect("a device")
    }

    /// A33.12: a Shortcut reads as the app does, changes only what has an undo, previews anything else that changes something,
    /// has none of the app's own controls and never gets what is the laptop's.
    #[test]
    fn a_shortcut_is_judged_by_less_than_the_app_and_nothing_of_the_laptops_runs() {
        use Verdict::*;
        let k = Target::Katniss;
        let sc = |op: &str, v: Option<&str>| verdict_for(KIND_SHORTCUT, k, op, v);
        assert_eq!(sc("assistant_turn", None), Allow, "a turn to her");
        // Reads as the app.
        for op in ["todo_list", "get_day", "status"] {
            if caps::CAPABILITIES
                .iter()
                .any(|c| c.target == k && c.op == op)
            {
                assert_eq!(sc(op, None), verdict(k, op, None), "{op}");
            }
        }
        // A todo (local, with an undo) runs; mail and a recording and a merge do not run at once.
        assert_eq!(sc("todo_add", None), verdict(k, "todo_add", None));
        assert_eq!(
            sc("mail_compose", None),
            Tap,
            "reaching someone is a preview waiting in the app"
        );
        assert_eq!(sc("meeting_start", None), Tap);
        assert_eq!(sc("t3_pr_merge", None), Slide);
        // What is the laptop's stays the laptop's.
        for (op, v) in [
            ("hands", Some("shell")),
            ("heal", Some("restore")),
            ("forget", None),
            ("settings_set", None),
        ] {
            assert_eq!(sc(op, v), Laptop, "{op}");
        }
        // None of the app's own controls: it never answers a preview, stops her, or touches the phone's settings.
        for op in [
            "pending_confirm",
            "pending_discard",
            "assistant_stop",
            "phone_set",
            "phone_revoke",
            "phone_token",
            "phone_push",
            "routine_answer",
        ] {
            assert_eq!(sc(op, None), Laptop, "{op}");
        }
        // Nothing the registry knows is looser for a Shortcut than for the app.
        for c in caps::CAPABILITIES.iter().filter(|c| c.target == k) {
            assert!(
                verdict_for(KIND_SHORTCUT, k, c.op, c.variant) >= verdict(k, c.op, c.variant)
                    || c.op == "assistant_turn",
                "{}",
                c.label()
            );
        }
    }

    #[test]
    fn a_shortcut_token_is_made_once_hashed_never_rotated_listed_replaced_and_removed_with_its_phone(
    ) {
        let c = db();
        let (me, _) = app(&c);
        let (s1, t1) = mint_shortcut(&c, &me, 2000).unwrap();
        assert_eq!(
            (s1.kind.as_str(), s1.name.as_str()),
            (KIND_SHORTCUT, "iPhone")
        );
        let hash: String = c
            .query_row(
                "SELECT token_hash FROM phone_devices WHERE id = ?1",
                [&s1.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hash, sha_hex(&t1));
        assert_ne!(hash, t1, "the token itself is never stored");
        // Good a year on, and the same token (a Shortcut has nowhere to keep a new one).
        let a = authenticate(&c, &t1, None, "", "off", 7, 2000 + 365 * 86_400).unwrap();
        assert_eq!(a.rotated, None);
        assert_eq!(a.device.kind, KIND_SHORTCUT);
        // Listed beside its phone, found by words.
        assert_eq!(shortcuts_of(&c, &me.id).len(), 1);
        assert_eq!(find_device(&c, "iphone shortcut").unwrap().id, s1.id);
        assert_eq!(
            find_device(&c, "iphone").unwrap().id,
            me.id,
            "the phone, not its Shortcut"
        );
        // A new token ends the old one at once.
        let (s2, t2) = mint_shortcut(&c, &me, 3000).unwrap();
        assert!(authenticate(&c, &t1, None, "", "off", 7, 3001).is_err());
        assert!(authenticate(&c, &t2, None, "", "off", 7, 3001).is_ok());
        assert_eq!(shortcuts_of(&c, &me.id).len(), 1);
        // Removing the phone removes its Shortcut and its push sign-up.
        assert!(revoke(&c, &me.id, 4000));
        assert!(authenticate(&c, &t2, None, "", "off", 7, 4001).is_err());
        assert!(device(&c, &s2.id).is_none());
    }

    #[test]
    fn a_watch_token_ends_after_ninety_days_is_not_rotated_and_a_new_one_kills_the_old() {
        let c = db();
        let (code, _) = issue_code(&c, 1000).unwrap();
        let Claim::Asked { id } = claim(&c, &code, "iPhone", "me@x", "100.1.1.1", 1010) else {
            panic!("claim")
        };
        let (me, phone_token) = answer(&c, id, true, 1020).unwrap().expect("a device");
        let (w, wt) = mint_watch(&c, &me, 1000).unwrap();
        assert_eq!(w.kind, KIND_WATCH);
        assert!(authenticate(&c, &wt, None, "", "off", 7, 1000 + 10 * 86_400).is_ok());
        let again = authenticate(&c, &wt, None, "", "off", 7, 1000 + 20 * 86_400).unwrap();
        assert_eq!(again.rotated, None, "a watch token is not rotated on use");
        assert!(
            authenticate(&c, &wt, None, "", "off", 7, 1000 + 91 * 86_400).is_err(),
            "it ended"
        );
        let (_, wt2) = mint_watch(&c, &me, 2000).unwrap();
        assert!(
            authenticate(&c, &wt, None, "", "off", 7, 2001).is_err(),
            "the old one died at once"
        );
        assert!(authenticate(&c, &wt2, None, "", "off", 7, 2001).is_ok());
        assert!(
            authenticate(&c, &phone_token, None, "", "off", 7, 2001).is_ok(),
            "the phone is untouched"
        );
    }

    #[test]
    #[ignore]
    fn print_the_verdicts() {
        for c in caps::CAPABILITIES {
            println!(
                "{:8} {}",
                verdict(c.target, c.op, c.variant).word(),
                c.label()
            );
        }
    }
}
