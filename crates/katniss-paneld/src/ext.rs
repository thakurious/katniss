//! Extensions (Phase 12, protocol v4; `EXTENSIONS.md`). Another local program connects to the
//! socket, says `hello` with `client: "extension"` and registers commands, prefix sources and
//! views. The daemon only routes: the panel's main-field text goes out to the sources it matches
//! with a deadline, a view's lifetime is a session, and everything a connection registered
//! disappears when it closes. Rows, previews and text are the extension's; Katniss never learns
//! what they mean.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use katniss_panel_proto::{ErrorCode, Op};
use serde_json::{json, Map, Value};

use crate::blocks::markdown_to_blocks;
use crate::desk::{OpResult, Sink};
use crate::ext_blocks;

const MAX_ROWS: usize = 200;
const MAX_ACTIONS: usize = 12;
const MAX_MARKDOWN: usize = 64 * 1024;
const MAX_REGISTERED: usize = 200;
const DEFAULT_DEADLINE_MS: u64 = 150;
const MAX_DEADLINE_MS: u64 = 1000;
/// A global source answers queries of at least this many characters.
const GLOBAL_MIN_CHARS: usize = 3;
/// Keys an action may name (`ext-ui-4`, design system → Keyboard): the primary / secondary / tertiary, the global
/// numbered keys, the View keys pool, and the global keys whose meaning an action may carry (Ctrl+E edit, Ctrl+C copy,
/// Ctrl+Shift+C copy a link, Ctrl+Delete remove, Ctrl+Z undo). A view-level action with any other key fails
/// `ext_register` / `ext_update` with `bad_key`; a row's action keeps the action and loses the key (logged once per view
/// and key). v4's `ctrl+n` and `space` are no longer in it (D8: Ctrl+N moves down, Space types).
const KEYS: &[&str] = &[
    "enter",
    "ctrl+enter",
    "shift+enter",
    "ctrl+1",
    "ctrl+2",
    "ctrl+3",
    "ctrl+4",
    "ctrl+5",
    "ctrl+6",
    "ctrl+7",
    "ctrl+8",
    "ctrl+9",
    "ctrl+shift+n",
    "ctrl+d",
    "ctrl+t",
    "ctrl+l",
    "ctrl+r",
    "ctrl+s",
    "ctrl+shift+p",
    "ctrl+g",
    "ctrl+up",
    "ctrl+down",
    "ctrl+e",
    "ctrl+c",
    "ctrl+shift+c",
    "ctrl+delete",
    "ctrl+z",
];
/// Toast styles the action bar draws.
const TOAST_STYLES: &[&str] = &["progress", "success", "failure", "neutral"];
/// The only key a toast's button may claim.
const TOAST_KEYS: &[&str] = &["ctrl+z"];
const TONES: &[&str] = &["ok", "warn", "muted", "accent", "blue"];
const MAX_ACCESSORIES: usize = 4;
const MAX_PROPERTIES: usize = 12;
const PREVIEW_TYPES: &[&str] = &["markdown", "text", "form", "image"];
/// Protocol v5 view layouts; v4's `list-preview` (and no layout) is `list-detail`. `grid` is `ext-ui-4`.
const LAYOUTS: &[&str] = &["list-detail", "detail", "list", "grid"];
/// Search accessory (`ext-ui-4`): a dropdown's options, at most.
const MAX_ACCESSORY_OPTIONS: usize = 64;
/// Extension-sent blocks are kept up to this much JSON (four times the Markdown cap: blocks are wordier).
const MAX_BLOCKS_JSON: usize = 4 * MAX_MARKDOWN;
/// Follow-up chips under an answer.
const MAX_SUGGESTIONS: usize = 3;

struct Ext {
    name: String,
    version: String,
    icon: Option<String>,
    commands: Vec<Value>,
    sources: Vec<Value>,
    views: Vec<Value>,
    sink: Sink,
}

struct Pending {
    ext: String,
    source: String,
    ui: Sink,
    gen: u64,
    deadline: Instant,
}

struct Session {
    ext: String,
    ui: Sink,
    /// The view this session shows (the extension log names it when a row's key is dropped).
    view_id: String,
}

#[derive(Default)]
struct Inner {
    exts: HashMap<String, Ext>,
    /// Extensions seen this run that are not connected now: Settings shows "Not running".
    gone: HashMap<String, (String, String)>,
    disabled: HashSet<String>,
    ui: Vec<Sink>,
    queries: HashMap<u64, Pending>,
    sessions: HashMap<u64, Session>,
    previews: HashMap<u64, (String, Sink)>,
    /// Streamed text so far per (extension, stream_id), for `ext_text.blocks`; dropped on done, error or disconnect.
    streams: HashMap<(String, String), Stream>,
    /// (extension, view, key) whose drop from a row's action was logged already: each is logged once.
    dropped_keys: HashSet<(String, String, String)>,
    next: u64,
}

/// At most this many dropped keys are remembered (and logged); an extension can't grow the set without bound.
const MAX_DROPPED_KEYS: usize = 1024;

/// A stream's text so far (≤ 64 KiB, like a markdown preview) and when it started, to evict the oldest.
struct Stream {
    seq: u64,
    text: String,
}

/// Live streams one extension may keep; a newer stream evicts its oldest unfinished one.
const MAX_STREAMS: usize = 32;

/// A managed extension as the supervisor sees it (`ext_managed`), for `list`.
pub struct ManagedRow {
    pub id: String,
    pub state: &'static str,
    pub reason: String,
}

type ManagedSource = Box<dyn Fn() -> Vec<ManagedRow> + Send + Sync>;

#[derive(Default)]
pub struct Registry {
    inner: Mutex<Inner>,
    managed: Mutex<Option<ManagedSource>>,
}

fn bad(msg: impl Into<String>) -> (ErrorCode, String) {
    (ErrorCode::BadRequest, msg.into())
}

/// What one `ext_view_state` carries (each `None` = not sent; `Some(None)` = sent as null).
struct ViewState {
    loading: Option<bool>,
    status: Option<Option<String>>,
    accessory: Option<Option<Value>>,
    empty: Option<Option<Value>>,
    scope: Option<Option<String>>,
}

/// `ext_view_state.empty`: `{title, subtitle?, icon?}` with a non-empty `title`; `subtitle` and `icon` (a Lucide
/// name) are kept only as non-empty strings, anything else on it is dropped.
fn clean_empty(e: &Value) -> Result<Value, (ErrorCode, String)> {
    let Some(title) = str_of(e, "title") else {
        return Err(bad(
            "empty needs a title (or null for the declared empty text)",
        ));
    };
    let mut out = json!({ "title": title });
    for key in ["subtitle", "icon"] {
        if let Some(v) = str_of(e, key) {
            out[key] = json!(v);
        }
    }
    Ok(out)
}

fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    (3..=64).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'.' || *c == b'-')
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Commands, sources and views must each have an id (and commands and views a name or title).
fn check_decls(kind: &str, list: &[Value], need: &[&str]) -> Result<(), (ErrorCode, String)> {
    if list.len() > MAX_REGISTERED {
        return Err(bad(format!("too many {kind}")));
    }
    let mut seen = HashSet::new();
    for item in list {
        let Some(id) = str_of(item, "id") else {
            return Err(bad(format!("a {kind} needs an id")));
        };
        for field in need {
            if str_of(item, field).is_none() {
                return Err(bad(format!("{kind} {id} needs {field}")));
            }
        }
        if !seen.insert(id.to_string()) {
            return Err(bad(format!("{kind} {id} is declared twice")));
        }
    }
    Ok(())
}

/// A row from an extension: `id` and `title` are required; an action key Katniss doesn't let a row claim is dropped
/// (and returned, for the extension log) and actions are capped, so a row can never claim a key Katniss owns.
fn clean_row(row: &Value) -> Result<(Value, Vec<String>), (ErrorCode, String)> {
    let Some(obj) = row.as_object() else {
        return Err(bad("a row is an object"));
    };
    if str_of(row, "id").is_none() || str_of(row, "title").is_none() {
        return Err(bad("a row needs id and title"));
    }
    let mut out = obj.clone();
    let mut dropped = Vec::new();
    if let Some(Value::Array(actions)) = out.get("actions").cloned() {
        let (actions, lost) = clean_actions(&actions);
        dropped = lost;
        out.insert("actions".into(), Value::Array(actions));
    }
    // `ext-ui-4` grid tiles: `image` is a local absolute path; anything else (a URL, a relative path) is not drawn.
    if out.contains_key("image")
        && !out
            .get("image")
            .and_then(Value::as_str)
            .is_some_and(local_path)
    {
        out.remove("image");
    }
    // Several chips on one row: `{text, tone?}` each; anything else is dropped, never drawn half.
    if let Some(Value::Array(list)) = out.get("accessories").cloned() {
        let cleaned: Vec<Value> = list
            .into_iter()
            .filter(|a| str_of(a, "text").is_some())
            .take(MAX_ACCESSORIES)
            .map(|mut a| {
                let ok = a
                    .get("tone")
                    .and_then(Value::as_str)
                    .is_some_and(|t| TONES.contains(&t));
                if !ok {
                    if let Some(m) = a.as_object_mut() {
                        m.remove("tone");
                    }
                }
                a
            })
            .collect();
        out.insert("accessories".into(), Value::Array(cleaned));
    }
    Ok((Value::Object(out), dropped))
}

/// A local absolute path (no URL, no `..`), as a grid tile's `image`.
fn local_path(p: &str) -> bool {
    p.starts_with('/') && !p.split('/').any(|seg| seg == "..") && !p.contains('\0')
}

/// A row's (or a detail view's) actions: each needs an id and a label, at most `MAX_ACTIONS`; a key Katniss doesn't let
/// an action claim is dropped (and returned), and so is a `push` (protocol v5) that doesn't name a view.
fn clean_actions(actions: &[Value]) -> (Vec<Value>, Vec<String>) {
    let mut dropped = Vec::new();
    let kept = actions
        .iter()
        .filter(|a| str_of(a, "id").is_some() && str_of(a, "label").is_some())
        .take(MAX_ACTIONS)
        .map(|a| {
            let mut a = a.clone();
            let key = a.get("keys").cloned();
            let keys_ok = key
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|k| KEYS.contains(&k));
            if !keys_ok {
                match &key {
                    Some(Value::String(k)) if !k.is_empty() => dropped.push(k.clone()),
                    Some(Value::Null) | None => {}
                    Some(other) => dropped.push(other.to_string()),
                }
            }
            let push = a.get("push").map(|p| {
                str_of(p, "view_id").map(|v| {
                    let params = p.get("params").cloned().unwrap_or_else(|| json!({}));
                    json!({"view_id": v, "params": params})
                })
            });
            if let Some(m) = a.as_object_mut() {
                if !keys_ok {
                    m.remove("keys");
                }
                match push {
                    Some(Some(p)) => {
                        m.insert("push".into(), p);
                    }
                    Some(None) => {
                        m.remove("push");
                    }
                    None => {}
                }
            }
            a
        })
        .collect();
    (kept, dropped)
}

/// `ext-ui-4` search accessory (on a view declaration or `ext_view_state`): `{kind:"dropdown", id, label?,
/// options:[{id,label}], value}`, `{kind:"date", id, label?, value:"YYYY-MM-DD"|null, placeholder?}` or
/// `{kind:"status", text, icon?}`. Returns the cleaned accessory; a malformed one is refused, never drawn half.
fn clean_accessory(acc: &Value) -> Result<Value, (ErrorCode, String)> {
    let Some(kind) = str_of(acc, "kind") else {
        return Err(bad("search_accessory needs a kind"));
    };
    let text = |key: &str| str_of(acc, key).map(|s| json!(s));
    let mut out = Map::new();
    out.insert("kind".into(), json!(kind));
    match kind {
        "dropdown" | "date" => {
            let Some(id) = str_of(acc, "id") else {
                return Err(bad(format!("a {kind} search_accessory needs an id")));
            };
            out.insert("id".into(), json!(id));
            if let Some(l) = text("label") {
                out.insert("label".into(), l);
            }
        }
        "status" => {
            let Some(t) = text("text") else {
                return Err(bad("a status search_accessory needs text"));
            };
            out.insert("text".into(), t);
            if let Some(i) = text("icon") {
                out.insert("icon".into(), i);
            }
            return Ok(Value::Object(out));
        }
        other => {
            return Err(bad(format!(
                "search_accessory kind {other} is not dropdown, date or status"
            )))
        }
    }
    if kind == "dropdown" {
        let options: Vec<Value> = acc
            .get("options")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|o| {
                        Some(json!({"id": str_of(o, "id")?, "label": str_of(o, "label")?}))
                    })
                    .take(MAX_ACCESSORY_OPTIONS)
                    .collect()
            })
            .unwrap_or_default();
        if options.is_empty() {
            return Err(bad(
                "a dropdown search_accessory needs options [{id, label}]",
            ));
        }
        // The value is one of the options; anything else shows the first.
        let value = str_of(acc, "value")
            .filter(|v| options.iter().any(|o| o["id"] == *v))
            .map_or_else(|| options[0]["id"].clone(), |v| json!(v));
        out.insert("options".into(), Value::Array(options));
        out.insert("value".into(), value);
    } else {
        let value = match acc.get("value") {
            None | Some(Value::Null) => Value::Null,
            Some(Value::String(d)) if iso_day(d) => json!(d),
            Some(_) => return Err(bad("a date search_accessory's value is YYYY-MM-DD or null")),
        };
        out.insert("value".into(), value);
        if let Some(p) = text("placeholder") {
            out.insert("placeholder".into(), p);
        }
    }
    Ok(Value::Object(out))
}

/// `YYYY-MM-DD` with a real month and day.
fn iso_day(d: &str) -> bool {
    let b = d.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| d.get(r).and_then(|s| s.parse::<u32>().ok());
    let (Some(y), Some(m), Some(day)) = (num(0..4), num(5..7), num(8..10)) else {
        return false;
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    (1..=12).contains(&m) && day >= 1 && day <= days[(m - 1) as usize]
}

/// Protocol v5 view declarations: `layout` is `list-detail` (the default; v4's `list-preview` too), `detail`, `list` or
/// (`ext-ui-4`) `grid`, anything else is refused; `scopes` / `default_scope` are aliases of `chips` / `default_chip`;
/// `icon` is a Lucide name for the breadcrumb. `ext-ui-4`: `search_accessory` is cleaned (a malformed one is refused),
/// and a view-level action (`actions`) whose `keys` Katniss doesn't give actions fails with `bad_key`.
fn clean_views(views: &mut [Value]) -> Result<(), (ErrorCode, String)> {
    for v in views.iter_mut() {
        let id = str_of(v, "id").unwrap_or_default().to_string();
        let layout = match v.get("layout") {
            None | Some(Value::Null) => "list-detail".to_string(),
            Some(Value::String(l)) if l == "list-preview" => "list-detail".to_string(),
            Some(Value::String(l)) if LAYOUTS.contains(&l.as_str()) => l.clone(),
            Some(_) => {
                return Err(bad(format!(
                    "view {id}: layout is list-detail, detail, list or grid"
                )))
            }
        };
        let accessory = match v.get("search_accessory") {
            None | Some(Value::Null) => None,
            Some(a) => Some(
                clean_accessory(a).map_err(|(code, msg)| (code, format!("view {id}: {msg}")))?,
            ),
        };
        let actions = match v.get("actions") {
            None | Some(Value::Null) => None,
            Some(Value::Array(list)) => {
                for a in list {
                    let Some(k) = a.get("keys").filter(|k| !k.is_null()) else {
                        continue;
                    };
                    if !k.as_str().is_some_and(|k| KEYS.contains(&k)) {
                        let key = k.as_str().map_or_else(|| k.to_string(), str::to_string);
                        let action = str_of(a, "id").unwrap_or("?");
                        return Err((
                            ErrorCode::BadKey,
                            format!(
                                "view {id}: action {action} claims {key}, which is not a key a view may bind \
                                 (ctrl+1…ctrl+9, the View keys pool, enter, ctrl+enter, shift+enter, ctrl+e, ctrl+c, \
                                 ctrl+shift+c, ctrl+delete, ctrl+z)"
                            ),
                        ));
                    }
                }
                Some(clean_actions(list).0)
            }
            Some(_) => return Err(bad(format!("view {id}: actions is a list"))),
        };
        let Some(m) = v.as_object_mut() else {
            continue;
        };
        m.insert("layout".into(), json!(layout));
        match accessory {
            Some(a) => {
                m.insert("search_accessory".into(), a);
            }
            None => {
                m.remove("search_accessory");
            }
        }
        if let Some(a) = actions {
            m.insert("actions".into(), Value::Array(a));
        } else {
            m.remove("actions");
        }
        if !m.contains_key("chips") {
            if let Some(scopes) = m.get("scopes").cloned() {
                m.insert("chips".into(), scopes);
            }
        }
        if !m.contains_key("default_chip") {
            if let Some(d) = m.get("default_scope").cloned() {
                m.insert("default_chip".into(), d);
            }
        }
        if m.get("icon").is_some_and(|i| !i.is_string()) {
            m.remove("icon");
        }
    }
    Ok(())
}

/// A properties block: `{label, value, tone?}` rows above a markdown preview.
fn clean_properties(list: &[Value]) -> Vec<Value> {
    list.iter()
        .filter(|p| str_of(p, "label").is_some() && str_of(p, "value").is_some())
        .take(MAX_PROPERTIES)
        .map(|p| {
            let mut p = p.clone();
            let ok = p
                .get("tone")
                .and_then(Value::as_str)
                .is_some_and(|t| TONES.contains(&t));
            if !ok {
                if let Some(m) = p.as_object_mut() {
                    m.remove("tone");
                }
            }
            p
        })
        .collect()
}

/// Rows, and the keys their actions lost (each once).
fn clean_rows(rows: &[Value]) -> Result<(Vec<Value>, Vec<String>), (ErrorCode, String)> {
    if rows.len() > MAX_ROWS {
        return Err(bad(format!("at most {MAX_ROWS} rows per answer")));
    }
    let mut out = Vec::with_capacity(rows.len());
    let mut dropped: Vec<String> = Vec::new();
    for row in rows {
        let (r, lost) = clean_row(row)?;
        out.push(r);
        for k in lost {
            if !dropped.contains(&k) {
                dropped.push(k);
            }
        }
    }
    Ok((out, dropped))
}

fn clean_preview(preview: &Value) -> Result<Value, (ErrorCode, String)> {
    let Some(kind) = str_of(preview, "type") else {
        return Err(bad("a preview needs a type"));
    };
    if !PREVIEW_TYPES.contains(&kind) {
        return Err(bad(format!("unknown preview type {kind}")));
    }
    if kind == "markdown" {
        let len = preview
            .get("markdown")
            .and_then(Value::as_str)
            .map_or(0, str::len);
        if len > MAX_MARKDOWN {
            return Err(bad("markdown is limited to 64 KiB"));
        }
    }
    if kind == "text" && str_of(preview, "stream_id").is_none() {
        return Err(bad("a text preview needs a stream_id"));
    }
    let mut out = preview.clone();
    if let Some(Value::Array(list)) = preview.get("properties") {
        if let Some(m) = out.as_object_mut() {
            m.insert("properties".into(), Value::Array(clean_properties(list)));
        }
    }
    // Protocol v5: blocks the extension sent are kept (cleaned to the contract's shapes); katniss-paneld adds blocks only
    // when there are none.
    if let Some(given) = preview.get("blocks").filter(|b| !b.is_null()) {
        let Some(blocks) = ext_blocks::clean_blocks(given) else {
            return Err(bad("blocks is a list"));
        };
        if blocks.to_string().len() > MAX_BLOCKS_JSON {
            return Err(bad("blocks are limited to 256 KiB"));
        }
        if let Some(m) = out.as_object_mut() {
            m.insert("blocks".into(), blocks);
        }
    }
    // A stream may open with blocks drawn above it (earlier turns of a conversation): cleaned the same way.
    if let Some(given) = preview.get("blocks_before").filter(|b| !b.is_null()) {
        let Some(blocks) = ext_blocks::clean_blocks(given) else {
            return Err(bad("blocks_before is a list"));
        };
        if blocks.to_string().len() > MAX_BLOCKS_JSON {
            return Err(bad("blocks_before is limited to 256 KiB"));
        }
        if let Some(m) = out.as_object_mut() {
            m.insert("blocks_before".into(), blocks);
        }
    }
    if preview.get("question").is_some_and(|q| !q.is_string()) {
        if let Some(m) = out.as_object_mut() {
            m.remove("question");
        }
    }
    Ok(out)
}

/// Appends what fits under `MAX_MARKDOWN`, cut at a character boundary.
fn push_capped(buf: &mut String, more: &str) {
    let room = MAX_MARKDOWN.saturating_sub(buf.len());
    let mut end = more.len().min(room);
    while !more.is_char_boundary(end) {
        end -= 1;
    }
    buf.push_str(&more[..end]);
}

fn send(sink: &Sink, value: Value) {
    sink.send(value.to_string());
}

/// Logs, once per (extension, view, key), that a row's action lost a key Katniss doesn't let it claim (`ext-ui-4`).
fn log_dropped(inner: &mut Inner, ext: &str, view: &str, keys: &[String]) {
    for k in keys {
        if inner.dropped_keys.len() >= MAX_DROPPED_KEYS {
            return;
        }
        if inner
            .dropped_keys
            .insert((ext.to_string(), view.to_string(), k.clone()))
        {
            eprintln!(
                "katniss-paneld: extension {ext}: view {view}: an action's key {k:?} is not one an action may claim; \
                 the action stays without it"
            );
        }
    }
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_managed(&self, source: impl Fn() -> Vec<ManagedRow> + Send + Sync + 'static) {
        *self.managed.lock().expect("managed") = Some(Box::new(source));
    }

    /// Extensions switched off in Settings: their `ext_register` is refused.
    pub fn set_disabled(&self, ids: HashSet<String>) {
        let mut inner = self.inner.lock().expect("ext");
        inner.disabled = ids;
        let off: Vec<String> = inner
            .exts
            .keys()
            .filter(|id| inner.disabled.contains(*id))
            .cloned()
            .collect();
        for id in off {
            Self::drop_ext(&mut inner, &id);
        }
        Self::changed(&inner);
    }

    fn changed(inner: &Inner) {
        for ui in &inner.ui {
            send(ui, json!({"event": "ext_changed"}));
        }
    }

    /// Removes one extension and everything routed through it.
    fn drop_ext(inner: &mut Inner, id: &str) {
        if let Some(ext) = inner.exts.remove(id) {
            inner
                .gone
                .insert(id.to_string(), (ext.name.clone(), ext.version.clone()));
        }
        inner.queries.retain(|_, p| p.ext != id);
        inner.previews.retain(|_, (ext, _)| ext != id);
        inner.streams.retain(|(ext, _), _| ext != id);
        let closed: Vec<u64> = inner
            .sessions
            .iter()
            .filter(|(_, s)| s.ext == id)
            .map(|(n, _)| *n)
            .collect();
        for n in closed {
            if let Some(s) = inner.sessions.remove(&n) {
                send(
                    &s.ui,
                    json!({"event": "ext_view_closed", "view_session": n}),
                );
            }
        }
    }

    /// The connection closed: an extension's registrations vanish; a panel's sessions end.
    pub fn disconnect(&self, sink: &Sink) {
        let mut inner = self.inner.lock().expect("ext");
        let mine: Vec<String> = inner
            .exts
            .iter()
            .filter(|(_, e)| e.sink.id == sink.id)
            .map(|(id, _)| id.clone())
            .collect();
        let was_ext = !mine.is_empty();
        for id in mine {
            Self::drop_ext(&mut inner, &id);
        }
        inner.ui.retain(|u| u.id != sink.id);
        let dead: Vec<(u64, String)> = inner
            .sessions
            .iter()
            .filter(|(_, s)| s.ui.id == sink.id)
            .map(|(n, s)| (*n, s.ext.clone()))
            .collect();
        for (n, ext) in dead {
            inner.sessions.remove(&n);
            if let Some(e) = inner.exts.get(&ext) {
                send(
                    &e.sink,
                    json!({"event": "ext_view_close", "view_session": n}),
                );
            }
        }
        let stale: Vec<u64> = inner
            .queries
            .iter()
            .filter(|(_, p)| p.ui.id == sink.id)
            .map(|(n, _)| *n)
            .collect();
        for n in stale {
            inner.queries.remove(&n);
        }
        inner.previews.retain(|_, (_, ui)| ui.id != sink.id);
        if was_ext {
            Self::changed(&inner);
        }
    }

    fn owner(inner: &Inner, sink: &Sink) -> Result<String, (ErrorCode, String)> {
        inner
            .exts
            .iter()
            .find(|(_, e)| e.sink.id == sink.id)
            .map(|(id, _)| id.clone())
            .ok_or((ErrorCode::NotAllowed, "ext_register first".into()))
    }

    fn describe(id: &str, e: &Ext) -> Value {
        json!({
            "id": id, "name": e.name, "version": e.version, "icon": e.icon,
            "commands": e.commands, "sources": e.sources, "views": e.views,
            "state": "connected",
        })
    }

    /// For Settings and the main list: connected extensions with what they registered, then the
    /// managed ones that are starting or failed, then ones seen earlier that are gone.
    pub fn list(&self) -> Value {
        let managed: Vec<ManagedRow> = self
            .managed
            .lock()
            .expect("managed")
            .as_ref()
            .map(|f| f())
            .unwrap_or_default();
        let inner = self.inner.lock().expect("ext");
        let is_managed = |id: &str| managed.iter().any(|m| m.id == id);
        let mut rows: Vec<Value> = inner
            .exts
            .iter()
            .map(|(id, e)| {
                let mut row = Self::describe(id, e);
                row["managed"] = json!(is_managed(id));
                row
            })
            .collect();
        rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        let mut absent: Vec<(String, String, String, String)> = Vec::new();
        for m in &managed {
            if !inner.exts.contains_key(&m.id) {
                let (name, version) = inner
                    .gone
                    .get(&m.id)
                    .cloned()
                    .unwrap_or((m.id.clone(), String::new()));
                absent.push((m.id.clone(), name, version, m.reason.clone()));
            }
        }
        for (id, (name, version)) in &inner.gone {
            if !is_managed(id) {
                absent.push((id.clone(), name.clone(), version.clone(), String::new()));
            }
        }
        absent.sort();
        for (id, name, version, reason) in absent {
            let state = if inner.disabled.contains(&id) {
                "disabled"
            } else {
                managed
                    .iter()
                    .find(|m| m.id == id)
                    .map_or("not_running", |m| m.state)
            };
            rows.push(json!({
                "id": id, "name": name, "version": version, "icon": null,
                "commands": [], "sources": [], "views": [], "state": state,
                "managed": is_managed(&id), "reason": reason,
            }));
        }
        json!({"extensions": rows})
    }

    pub fn handle(&self, op: Op, sink: &Sink) -> Option<OpResult> {
        Some(match op {
            Op::ExtRegister {
                ext,
                name,
                version,
                icon,
                commands,
                sources,
                views,
            } => self.register(sink, ext, name, version, icon, commands, sources, views),
            Op::ExtUpdate {
                commands,
                sources,
                views,
            } => self.update(sink, commands, sources, views),
            Op::ExtRows {
                request_id,
                rows,
                done,
            } => self.rows(sink, request_id, &rows, done),
            Op::ExtViewRows {
                view_session,
                rows,
                status,
                counts,
                clear_query,
                done,
            } => self.view_rows(sink, view_session, &rows, status, counts, clear_query, done),
            Op::ExtPreview {
                request_id,
                preview,
            } => self.preview(sink, request_id, &preview),
            Op::ExtText {
                stream_id,
                delta,
                replace,
                done,
                error,
                status,
                sources,
                suggestions,
                finish,
            } => self.text(
                sink,
                stream_id,
                delta,
                replace,
                done,
                error,
                Parts {
                    status,
                    sources,
                    suggestions,
                    finish,
                },
            ),
            Op::ExtToast {
                text,
                ttl_ms,
                action,
                style,
                toast_id,
            } => self.toast(sink, text, ttl_ms, action, style, toast_id),
            Op::ExtPush {
                view_session,
                view_id,
                params,
            } => self.push(sink, view_session, &view_id, params),
            Op::ExtViewDetail {
                view_session,
                preview,
                actions,
                status,
                clear_query,
            } => self.view_detail(sink, view_session, &preview, actions, status, clear_query),
            Op::ExtList => {
                self.attach(sink);
                Ok(self.list())
            }
            Op::PanelShow {
                view,
                ext,
                view_id,
                params,
                query,
            } => self.panel_show(view, ext, view_id, params, query),
            Op::ExtQueryMain { text, gen } => self.query_main(sink, &text, gen),
            Op::ExtViewOpen {
                ext,
                view_id,
                params,
            } => self.view_open(sink, &ext, &view_id, params),
            Op::ExtViewQuery {
                view_session,
                text,
                filter,
            } => self.view_query(sink, view_session, text, filter),
            Op::ExtViewClose { view_session } => self.view_close(sink, view_session),
            Op::ExtSelect {
                ext,
                row_id,
                view_session,
            } => self.select(sink, &ext, &row_id, view_session),
            Op::ExtRun {
                ext,
                row_id,
                action_id,
                view_session,
                form,
                query,
                value,
            } => self.run(&ext, &row_id, &action_id, view_session, form, query, value),
            Op::ExtViewState {
                view_session,
                loading,
                status,
                search_accessory,
                empty,
                scope,
            } => self.view_state(
                sink,
                view_session,
                ViewState {
                    loading,
                    status,
                    accessory: search_accessory,
                    empty,
                    scope,
                },
            ),
            _ => return None,
        })
    }

    /// A panel: it gets `ext_changed`, `ext_rows`, `ext_view_rows`, `ext_preview`, `ext_text`.
    pub fn attach(&self, sink: &Sink) {
        let mut inner = self.inner.lock().expect("ext");
        if !inner.ui.iter().any(|u| u.id == sink.id) {
            inner.ui.push(sink.clone());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn register(
        &self,
        sink: &Sink,
        ext: String,
        name: String,
        version: String,
        icon: Option<String>,
        commands: Vec<Value>,
        sources: Vec<Value>,
        mut views: Vec<Value>,
    ) -> OpResult {
        if !valid_id(&ext) {
            return Err(bad("ext must match [a-z0-9][a-z0-9.-]{2,63}"));
        }
        if name.trim().is_empty() {
            return Err(bad("name is required"));
        }
        check_decls("command", &commands, &["name"])?;
        check_decls("source", &sources, &["name"])?;
        check_decls("view", &views, &["title"])?;
        clean_views(&mut views)?;
        let mut inner = self.inner.lock().expect("ext");
        if inner.disabled.contains(&ext) {
            return Err((
                ErrorCode::NotAllowed,
                format!("{ext} is turned off in Settings"),
            ));
        }
        Self::check_prefixes(&inner, &ext, &sources)?;
        if inner
            .exts
            .get(&ext)
            .is_some_and(|old| old.sink.id != sink.id)
        {
            inner.streams.retain(|(e, _), _| *e != ext);
        }
        inner.gone.remove(&ext);
        inner.exts.insert(
            ext,
            Ext {
                name,
                version,
                icon,
                commands,
                sources,
                views,
                sink: sink.clone(),
            },
        );
        Self::changed(&inner);
        Ok(json!({}))
    }

    /// A prefix belongs to one source: a second claim is refused so typing it is never ambiguous.
    fn check_prefixes(
        inner: &Inner,
        ext: &str,
        sources: &[Value],
    ) -> Result<(), (ErrorCode, String)> {
        let mut mine = HashSet::new();
        for s in sources {
            let Some(prefix) = str_of(s, "prefix") else {
                continue;
            };
            if prefix.chars().count() > 3 || prefix.chars().any(char::is_whitespace) {
                return Err(bad("a prefix is 1 to 3 characters without spaces"));
            }
            if !mine.insert(prefix.to_string()) {
                return Err(bad(format!("prefix {prefix} is used twice")));
            }
            for (id, other) in &inner.exts {
                if id != ext
                    && other
                        .sources
                        .iter()
                        .any(|o| str_of(o, "prefix") == Some(prefix))
                {
                    return Err((
                        ErrorCode::Busy,
                        format!("prefix {prefix} already belongs to {id}"),
                    ));
                }
            }
        }
        Ok(())
    }

    fn update(
        &self,
        sink: &Sink,
        commands: Option<Vec<Value>>,
        sources: Option<Vec<Value>>,
        mut views: Option<Vec<Value>>,
    ) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        let id = Self::owner(&inner, sink)?;
        if let Some(c) = &commands {
            check_decls("command", c, &["name"])?;
        }
        if let Some(s) = &sources {
            check_decls("source", s, &["name"])?;
            Self::check_prefixes(&inner, &id, s)?;
        }
        if let Some(v) = &mut views {
            check_decls("view", v, &["title"])?;
            clean_views(v)?;
        }
        let ext = inner.exts.get_mut(&id).expect("owner exists");
        if let Some(c) = commands {
            ext.commands = c;
        }
        if let Some(s) = sources {
            ext.sources = s;
        }
        if let Some(v) = views {
            ext.views = v;
        }
        Self::changed(&inner);
        Ok(json!({}))
    }

    /// Which sources a main-field text goes to: the one whose prefix starts it (with the prefix
    /// stripped), else every `global` source for a long enough text.
    fn matching(inner: &Inner, text: &str) -> Vec<(String, String, String, u64)> {
        let mut out = Vec::new();
        let trimmed = text.trim_start();
        for (ext_id, ext) in &inner.exts {
            for s in &ext.sources {
                let Some(source) = str_of(s, "id") else {
                    continue;
                };
                let deadline = s
                    .get("deadline_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(DEFAULT_DEADLINE_MS)
                    .clamp(10, MAX_DEADLINE_MS);
                match str_of(s, "prefix") {
                    Some(prefix) if trimmed.starts_with(prefix) => out.push((
                        ext_id.clone(),
                        source.to_string(),
                        trimmed[prefix.len()..].trim_start().to_string(),
                        deadline,
                    )),
                    Some(_) => {}
                    None => {
                        if s.get("global").and_then(Value::as_bool) == Some(true)
                            && trimmed.chars().count() >= GLOBAL_MIN_CHARS
                        {
                            out.push((
                                ext_id.clone(),
                                source.to_string(),
                                trimmed.to_string(),
                                deadline.min(DEFAULT_DEADLINE_MS),
                            ));
                        }
                    }
                }
            }
        }
        // A prefix claims the whole query: the global sources stay out of it.
        let prefixed: Vec<_> = out
            .iter()
            .filter(|(e, s, _, _)| {
                inner
                    .exts
                    .get(e)
                    .and_then(|x| x.sources.iter().find(|v| str_of(v, "id") == Some(s)))
                    .is_some_and(|v| str_of(v, "prefix").is_some())
            })
            .cloned()
            .collect();
        if prefixed.is_empty() {
            out
        } else {
            prefixed
        }
    }

    fn query_main(&self, ui: &Sink, text: &str, gen: u64) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        if !inner.ui.iter().any(|u| u.id == ui.id) {
            inner.ui.push(ui.clone());
        }
        let now = Instant::now();
        // Older questions from this panel are void; a slow answer would only repaint stale rows.
        let stale: Vec<u64> = inner
            .queries
            .iter()
            .filter(|(_, p)| p.ui.id == ui.id || now > p.deadline + Duration::from_secs(5))
            .map(|(n, _)| *n)
            .collect();
        for n in stale {
            if let Some(p) = inner.queries.remove(&n) {
                if let Some(e) = inner.exts.get(&p.ext) {
                    send(&e.sink, json!({"event": "ext_cancel", "request_id": n}));
                }
            }
        }
        let targets = Self::matching(&inner, text);
        let mut matched = Vec::new();
        for (ext, source, query, deadline_ms) in targets {
            inner.next += 1;
            let request_id = inner.next;
            let sink = inner.exts[&ext].sink.clone();
            send(
                &sink,
                json!({"event": "ext_query", "request_id": request_id, "source_id": source,
                       "text": query, "deadline_ms": deadline_ms}),
            );
            matched.push(json!({"ext": ext, "source": source}));
            inner.queries.insert(
                request_id,
                Pending {
                    ext,
                    source,
                    ui: ui.clone(),
                    gen,
                    deadline: now + Duration::from_millis(deadline_ms),
                },
            );
        }
        Ok(json!({"gen": gen, "matched": matched}))
    }

    fn rows(&self, sink: &Sink, request_id: u64, rows: &[Value], done: bool) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        let ext = Self::owner(&inner, sink)?;
        let (rows, lost) = clean_rows(rows)?;
        let Some(p) = inner.queries.get(&request_id) else {
            return Ok(json!({"dropped": true}));
        };
        if !lost.is_empty() {
            let view = format!("source:{}", p.source);
            log_dropped(&mut inner, &ext, &view, &lost);
        }
        let Some(p) = inner.queries.get(&request_id) else {
            return Ok(json!({"dropped": true}));
        };
        if p.ext != ext {
            return Err((ErrorCode::NotAllowed, "not your request".into()));
        }
        if Instant::now() > p.deadline {
            inner.queries.remove(&request_id);
            return Ok(json!({"dropped": true}));
        }
        send(
            &p.ui,
            json!({"event": "ext_rows", "gen": p.gen, "ext": ext, "source": p.source,
                   "rows": rows, "done": done}),
        );
        if done {
            inner.queries.remove(&request_id);
        }
        Ok(json!({}))
    }

    fn view_open(&self, ui: &Sink, ext: &str, view_id: &str, params: Value) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        let Some(e) = inner.exts.get(ext) else {
            return Err((ErrorCode::NotFound, format!("{ext} is not running")));
        };
        let Some(decl) = e.views.iter().find(|v| str_of(v, "id") == Some(view_id)) else {
            return Err((ErrorCode::NotFound, format!("{ext} has no view {view_id}")));
        };
        let decl = decl.clone();
        let sink = e.sink.clone();
        inner.next += 1;
        let session = inner.next;
        inner.sessions.insert(
            session,
            Session {
                ext: ext.to_string(),
                ui: ui.clone(),
                view_id: view_id.to_string(),
            },
        );
        send(
            &sink,
            json!({"event": "ext_view_open", "view_session": session, "view_id": view_id,
                   "params": params}),
        );
        Ok(json!({"view_session": session, "view": decl}))
    }

    fn session_ext(inner: &Inner, ui: &Sink, n: u64) -> Result<Sink, (ErrorCode, String)> {
        let s = inner
            .sessions
            .get(&n)
            .filter(|s| s.ui.id == ui.id)
            .ok_or((ErrorCode::NotFound, "no such view session".to_string()))?;
        inner
            .exts
            .get(&s.ext)
            .map(|e| e.sink.clone())
            .ok_or((ErrorCode::NotFound, "the extension is not running".into()))
    }

    fn view_query(&self, ui: &Sink, n: u64, text: String, filter: Option<String>) -> OpResult {
        let inner = self.inner.lock().expect("ext");
        let sink = Self::session_ext(&inner, ui, n)?;
        send(
            &sink,
            json!({"event": "ext_view_query", "view_session": n, "text": text, "filter": filter}),
        );
        Ok(json!({}))
    }

    fn view_close(&self, ui: &Sink, n: u64) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        if let Ok(sink) = Self::session_ext(&inner, ui, n) {
            send(&sink, json!({"event": "ext_view_close", "view_session": n}));
        }
        inner.sessions.remove(&n);
        Ok(json!({}))
    }

    #[allow(clippy::too_many_arguments)]
    fn view_rows(
        &self,
        sink: &Sink,
        n: u64,
        rows: &[Value],
        status: Option<String>,
        counts: Option<Value>,
        clear_query: bool,
        done: bool,
    ) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        let ext = Self::owner(&inner, sink)?;
        let (rows, lost) = clean_rows(rows)?;
        // Chip counts are `{chip id: number}`; anything else is not drawn.
        let counts = counts.and_then(|c| c.as_object().cloned()).map(|m| {
            Value::Object(
                m.into_iter()
                    .filter(|(_, v)| v.as_u64().is_some())
                    .collect(),
            )
        });
        let Some(s) = inner.sessions.get(&n).filter(|s| s.ext == ext) else {
            return Ok(json!({"dropped": true}));
        };
        if !lost.is_empty() {
            let view = s.view_id.clone();
            log_dropped(&mut inner, &ext, &view, &lost);
        }
        let Some(s) = inner.sessions.get(&n) else {
            return Ok(json!({"dropped": true}));
        };
        send(
            &s.ui,
            json!({"event": "ext_view_rows", "view_session": n, "rows": rows,
                   "status": status, "counts": counts, "clear_query": clear_query, "done": done}),
        );
        Ok(json!({}))
    }

    fn select(&self, ui: &Sink, ext: &str, row_id: &str, view_session: Option<u64>) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        let Some(e) = inner.exts.get(ext) else {
            return Err((ErrorCode::NotFound, format!("{ext} is not running")));
        };
        let sink = e.sink.clone();
        inner.next += 1;
        let request_id = inner.next;
        // Only the newest preview of a panel matters.
        inner.previews.retain(|_, (_, u)| u.id != ui.id);
        inner
            .previews
            .insert(request_id, (ext.to_string(), ui.clone()));
        send(
            &sink,
            json!({"event": "ext_preview_request", "request_id": request_id, "row_id": row_id,
                   "view_session": view_session}),
        );
        Ok(json!({"request_id": request_id}))
    }

    fn preview(&self, sink: &Sink, request_id: u64, preview: &Value) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        let ext = Self::owner(&inner, sink)?;
        let preview = clean_preview(preview)?;
        let Some((owner, ui)) = inner.previews.remove(&request_id) else {
            return Ok(json!({"dropped": true}));
        };
        if owner != ext {
            return Err((ErrorCode::NotAllowed, "not your request".into()));
        }
        let preview = Self::prepare(&mut inner, &ext, preview);
        send(
            &ui,
            json!({"event": "ext_preview", "request_id": request_id, "ext": ext,
                   "preview": preview}),
        );
        Ok(json!({}))
    }

    /// What a preview carries to the panel (`ext_preview`, `ext_view_detail`): a markdown preview without blocks gets
    /// katniss-paneld's (17.D; `markdown` stays for older panels), and a text preview starts its stream again from `initial`,
    /// as the panel does.
    fn prepare(inner: &mut Inner, ext: &str, mut preview: Value) -> Value {
        let md = preview
            .get("markdown")
            .and_then(Value::as_str)
            .filter(|_| str_of(&preview, "type") == Some("markdown"))
            .filter(|_| preview.get("blocks").is_none_or(Value::is_null))
            .map(markdown_to_blocks);
        if let (Some(blocks), Some(m)) = (md, preview.as_object_mut()) {
            m.insert("blocks".into(), blocks);
        }
        if str_of(&preview, "type") == Some("text") {
            if let Some(id) = str_of(&preview, "stream_id") {
                let initial = str_of(&preview, "initial").unwrap_or_default();
                Self::stream_text(inner, ext, id, Some(initial), None);
            }
        }
        preview
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        sink: &Sink,
        stream_id: String,
        delta: Option<String>,
        replace: Option<String>,
        done: bool,
        error: Option<String>,
        parts: Parts,
    ) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        let ext = Self::owner(&inner, sink)?;
        // `finish` ends the stream as `done` does (the caret goes).
        let done = done || parts.finish.is_some();
        let key = (ext.clone(), stream_id.clone());
        // A part alone (status, sources, suggestions, finish) for a stream that is over leaves its text as it is: no
        // blocks are sent, so the panel keeps what it drew.
        let text_changed = delta.is_some() || replace.is_some();
        let blocks = if text_changed || inner.streams.contains_key(&key) {
            let text = Self::stream_text(
                &mut inner,
                &ext,
                &stream_id,
                replace.as_deref(),
                delta.as_deref(),
            );
            Some(markdown_to_blocks(&text))
        } else {
            None
        };
        if done || error.is_some() {
            inner.streams.remove(&key);
        }
        let mut line = Map::new();
        line.insert("event".into(), json!("ext_text"));
        line.insert("ext".into(), json!(ext));
        line.insert("stream_id".into(), json!(stream_id));
        line.insert("delta".into(), json!(delta));
        line.insert("replace".into(), json!(replace));
        line.insert("done".into(), json!(done));
        line.insert("error".into(), json!(error));
        if let Some(b) = blocks {
            line.insert("blocks".into(), b);
        }
        parts.write(&mut line);
        for ui in &inner.ui {
            send(ui, Value::Object(line.clone()));
        }
        Ok(json!({}))
    }

    /// Applies `replace` (else `delta`) to a stream's text, capped at 64 KiB, and returns the text so far.
    fn stream_text(
        inner: &mut Inner,
        ext: &str,
        stream_id: &str,
        replace: Option<&str>,
        delta: Option<&str>,
    ) -> String {
        let key = (ext.to_string(), stream_id.to_string());
        if !inner.streams.contains_key(&key) {
            let mine: Vec<(u64, String)> = inner
                .streams
                .iter()
                .filter(|((e, _), _)| e == ext)
                .map(|((_, id), s)| (s.seq, id.clone()))
                .collect();
            if mine.len() >= MAX_STREAMS {
                if let Some((_, oldest)) = mine.into_iter().min() {
                    inner.streams.remove(&(ext.to_string(), oldest));
                }
            }
            inner.next += 1;
            let seq = inner.next;
            inner.streams.insert(
                key.clone(),
                Stream {
                    seq,
                    text: String::new(),
                },
            );
        }
        let s = inner.streams.get_mut(&key).expect("inserted");
        if let Some(r) = replace {
            s.text.clear();
            push_capped(&mut s.text, r);
        } else if let Some(d) = delta {
            push_capped(&mut s.text, d);
        }
        s.text.clone()
    }

    fn toast(
        &self,
        sink: &Sink,
        text: String,
        ttl_ms: Option<u32>,
        action: Option<Value>,
        style: Option<String>,
        toast_id: Option<String>,
    ) -> OpResult {
        let inner = self.inner.lock().expect("ext");
        let ext = Self::owner(&inner, sink)?;
        let toast_id = toast_id.filter(|t| !t.is_empty() && t.len() <= 64);
        // A button needs an id and a label; its key can only be one Katniss allows on a toast.
        let action = action
            .filter(|a| str_of(a, "id").is_some() && str_of(a, "label").is_some())
            .map(|mut a| {
                let ok = a
                    .get("keys")
                    .and_then(Value::as_str)
                    .is_some_and(|k| TOAST_KEYS.contains(&k));
                if !ok {
                    if let Some(m) = a.as_object_mut() {
                        m.remove("keys");
                    }
                }
                a
            });
        for ui in &inner.ui {
            send(
                ui,
                json!({"event": "ext_toast", "ext": ext, "text": text, "ttl_ms": ttl_ms, "action": action,
                    "style": style.as_deref().filter(|s| TOAST_STYLES.contains(s)), "toast_id": toast_id}),
            );
        }
        Ok(json!({}))
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        ext: &str,
        row_id: &str,
        action_id: &str,
        view_session: Option<u64>,
        form: Option<Value>,
        query: Option<String>,
        value: Option<Value>,
    ) -> OpResult {
        let inner = self.inner.lock().expect("ext");
        let Some(e) = inner.exts.get(ext) else {
            return Err((ErrorCode::NotFound, format!("{ext} is not running")));
        };
        let mut line = json!({"event": "ext_action", "row_id": row_id, "action_id": action_id,
                              "view_session": view_session, "form": form});
        if let Some(q) = query {
            line["query"] = json!(q);
        }
        // `ext-ui-4`: the search accessory's change always carries `value` (null: a date cleared).
        if row_id == "accessory" || value.as_ref().is_some_and(|v| !v.is_null()) {
            line["value"] = value.unwrap_or(Value::Null);
        }
        send(&e.sink, line);
        Ok(json!({}))
    }

    /// Protocol v5 `ext_push`: the panel showing `view_session` pushes the extension's view `view_id` on top of it
    /// (Esc pops back to the row it came from), then opens it with `ext_view_open` as usual.
    /// Without a session (a toast's button, say) every panel gets it and pushes onto what it shows, or opens the view
    /// from the search.
    fn push(&self, sink: &Sink, n: Option<u64>, view_id: &str, params: Value) -> OpResult {
        let inner = self.inner.lock().expect("ext");
        let ext = Self::owner(&inner, sink)?;
        let uis: Vec<Sink> = match n {
            Some(n) => match inner.sessions.get(&n).filter(|s| s.ext == ext) {
                Some(s) => vec![s.ui.clone()],
                None => return Err((ErrorCode::NotFound, "no such view session".into())),
            },
            None => inner.ui.clone(),
        };
        let declared = inner.exts[&ext]
            .views
            .iter()
            .any(|v| str_of(v, "id") == Some(view_id));
        if !declared {
            return Err((ErrorCode::NotFound, format!("{ext} has no view {view_id}")));
        }
        let params = if params.is_null() { json!({}) } else { params };
        for ui in &uis {
            send(
                ui,
                json!({"event": "ext_push", "view_session": n, "ext": ext, "view_id": view_id,
                       "params": params}),
            );
        }
        Ok(json!({}))
    }

    /// `panel_show`: any client shows the panel on a view (Scriptable by design). A built-in `view` is a short name the
    /// panel knows (it ignores one it doesn't); an extension's view must be declared by a connected extension. Sent as
    /// the event `panel_show` to every panel; `not_ready` when no panel is connected.
    fn panel_show(
        &self,
        view: Option<String>,
        ext: Option<String>,
        view_id: Option<String>,
        params: Value,
        query: Option<String>,
    ) -> OpResult {
        let inner = self.inner.lock().expect("ext");
        let mut ev = json!({"event": "panel_show"});
        match (&view, &ext) {
            (Some(_), Some(_)) => {
                return Err(bad("give a built-in view or an extension's view, not both"))
            }
            (Some(v), None) => {
                if v.is_empty()
                    || v.len() > 32
                    || !v.chars().all(|c| c.is_ascii_lowercase() || c == '-')
                {
                    return Err(bad(format!("{v:?} is not a view name")));
                }
                ev["view"] = json!(v);
            }
            (None, Some(e)) => {
                let Some(id) = view_id.as_deref() else {
                    return Err(bad("an extension's view needs view_id"));
                };
                let declared = inner
                    .exts
                    .get(e)
                    .is_some_and(|x| x.views.iter().any(|v| str_of(v, "id") == Some(id)));
                if !declared {
                    return Err((ErrorCode::NotFound, format!("{e} has no view {id}")));
                }
                ev["ext"] = json!(e);
                ev["view_id"] = json!(id);
                ev["params"] = if params.is_null() { json!({}) } else { params };
            }
            (None, None) => {}
        }
        if let Some(q) = query.filter(|q| !q.is_empty()) {
            ev["query"] = json!(q.chars().take(500).collect::<String>());
        }
        if inner.ui.is_empty() {
            return Err((ErrorCode::NotReady, "the panel isn't running".into()));
        }
        for ui in &inner.ui {
            send(ui, ev.clone());
        }
        Ok(json!({"panels": inner.ui.len()}))
    }

    /// `ext-ui-4` `ext_view_state`: the view's loading bar, the action bar's status (null: the default "N items"), its
    /// search accessory (null: none), its empty text (`{title, subtitle?, icon?}`; null: the declared one again) and
    /// its scope (a declared scope id; null: no scope tab selected). Only the fields sent reach the panel. An unknown
    /// session, or one that isn't the caller's, is `not_found` (as `ext_push`); a malformed field is `bad_request`.
    fn view_state(&self, sink: &Sink, n: u64, st: ViewState) -> OpResult {
        let inner = self.inner.lock().expect("ext");
        let ext = Self::owner(&inner, sink)?;
        let accessory = match st.accessory {
            Some(Some(a)) if !a.is_null() => Some(clean_accessory(&a)?),
            Some(_) => Some(Value::Null),
            None => None,
        };
        let empty = match st.empty {
            Some(Some(e)) if !e.is_null() => Some(clean_empty(&e)?),
            Some(_) => Some(Value::Null),
            None => None,
        };
        let Some(s) = inner.sessions.get(&n).filter(|s| s.ext == ext) else {
            return Err((ErrorCode::NotFound, "no such view session".into()));
        };
        if let Some(Some(id)) = &st.scope {
            let decl = inner
                .exts
                .get(&ext)
                .and_then(|e| e.views.iter().find(|v| str_of(v, "id") == Some(&s.view_id)));
            let declared = decl
                .and_then(|d| d.get("chips"))
                .and_then(Value::as_array)
                .is_some_and(|c| c.iter().any(|c| str_of(c, "id") == Some(id.as_str())));
            if !declared {
                return Err(bad(format!(
                    "view {} has no scope {id} (scope is a declared scope id or null)",
                    s.view_id
                )));
            }
        }
        let mut line = json!({"event": "ext_view_state", "view_session": n, "ext": ext});
        if let Some(l) = st.loading {
            line["loading"] = json!(l);
        }
        if let Some(text) = st.status {
            line["status"] = json!(text);
        }
        if let Some(a) = accessory {
            line["search_accessory"] = a;
        }
        if let Some(e) = empty {
            line["empty"] = e;
        }
        if let Some(sc) = st.scope {
            line["scope"] = json!(sc);
        }
        send(&s.ui, line);
        Ok(json!({}))
    }

    /// Protocol v5 `ext_view_detail`: a `detail` view's whole surface (any preview kind), its actions and status.
    fn view_detail(
        &self,
        sink: &Sink,
        n: u64,
        preview: &Value,
        actions: Option<Vec<Value>>,
        status: Option<String>,
        clear_query: bool,
    ) -> OpResult {
        let mut inner = self.inner.lock().expect("ext");
        let ext = Self::owner(&inner, sink)?;
        let preview = clean_preview(preview)?;
        let Some(ui) = inner
            .sessions
            .get(&n)
            .filter(|s| s.ext == ext)
            .map(|s| s.ui.clone())
        else {
            return Ok(json!({"dropped": true}));
        };
        let preview = Self::prepare(&mut inner, &ext, preview);
        let (actions, lost) = clean_actions(&actions.unwrap_or_default());
        if !lost.is_empty() {
            let view = inner
                .sessions
                .get(&n)
                .map(|s| s.view_id.clone())
                .unwrap_or_default();
            log_dropped(&mut inner, &ext, &view, &lost);
        }
        send(
            &ui,
            json!({"event": "ext_view_detail", "view_session": n, "ext": ext, "preview": preview,
                   "actions": actions, "status": status, "clear_query": clear_query}),
        );
        Ok(json!({}))
    }
}

/// Protocol v5 stream parts on `ext_text` (17.G), relayed to panels when present.
#[derive(Default)]
struct Parts {
    status: Option<String>,
    sources: Option<Vec<Value>>,
    suggestions: Option<Vec<Value>>,
    finish: Option<Value>,
}

impl Parts {
    fn write(self, line: &mut Map<String, Value>) {
        if let Some(s) = self.status {
            line.insert("status".into(), json!(s));
        }
        if let Some(list) = self.sources {
            line.insert("sources".into(), json!(ext_blocks::sources(&list)));
        }
        if let Some(list) = self.suggestions {
            let chips: Vec<Value> = list
                .into_iter()
                .filter(|s| s.as_str().is_some_and(|t| !t.trim().is_empty()))
                .take(MAX_SUGGESTIONS)
                .collect();
            line.insert("suggestions".into(), json!(chips));
        }
        if let Some(f) = self.finish {
            let mut out = Map::new();
            out.insert(
                "elapsed_ms".into(),
                json!(f.get("elapsed_ms").and_then(Value::as_u64)),
            );
            if let Some(m) = f.get("model").and_then(Value::as_str) {
                out.insert("model".into(), json!(m));
            }
            line.insert("finish".into(), Value::Object(out));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    struct Wire {
        sink: Sink,
        lines: Arc<StdMutex<Vec<Value>>>,
    }

    impl Wire {
        fn new() -> Self {
            let lines = Arc::new(StdMutex::new(Vec::new()));
            let push = Arc::clone(&lines);
            Self {
                sink: Sink::new(
                    move |l| push.lock().unwrap().push(serde_json::from_str(&l).unwrap()),
                    || true,
                ),
                lines,
            }
        }
        fn events(&self, name: &str) -> Vec<Value> {
            self.lines
                .lock()
                .unwrap()
                .iter()
                .filter(|l| l["event"] == name)
                .cloned()
                .collect()
        }
    }

    fn op(v: Value) -> Op {
        let mut v = v;
        v["id"] = json!(1);
        serde_json::from_value::<katniss_panel_proto::Request>(v)
            .unwrap()
            .op
    }

    fn register(reg: &Registry, w: &Wire, ext: &str, sources: Value) -> OpResult {
        reg.handle(
            op(
                json!({"op": "ext_register", "ext": ext, "name": "Demo", "version": "1",
                      "commands": [{"id": "c", "name": "Do"}], "sources": sources,
                      "views": [{"id": "v", "title": "View"}]}),
            ),
            &w.sink,
        )
        .unwrap()
    }

    #[test]
    fn register_validates_and_lists() {
        let reg = Registry::new();
        let e = Wire::new();
        assert!(register(&reg, &e, "Bad Id", json!([])).is_err());
        assert!(register(&reg, &e, "ab", json!([])).is_err());
        register(
            &reg,
            &e,
            "demo",
            json!([{"id": "echo", "name": "Echo", "prefix": "!"}]),
        )
        .unwrap();
        let list = reg.list();
        assert_eq!(list["extensions"][0]["id"], "demo");
        assert_eq!(list["extensions"][0]["state"], "connected");
        let e2 = Wire::new();
        let err = register(
            &reg,
            &e2,
            "other",
            json!([{"id": "x", "name": "X", "prefix": "!"}]),
        );
        assert_eq!(
            err.unwrap_err().0,
            ErrorCode::Busy,
            "a prefix has one owner"
        );
        let err = reg.handle(
            op(json!({"op": "ext_register", "ext": "dup", "name": "D",
                      "commands": [{"id": "a", "name": "A"}, {"id": "a", "name": "B"}]})),
            &e2.sink,
        );
        assert!(err.unwrap().is_err(), "a duplicate command id is refused");
    }

    #[test]
    fn prefix_query_fans_out_with_the_prefix_stripped_and_answers_are_routed() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(
            &reg,
            &e,
            "demo",
            json!([
                {"id": "echo", "name": "Echo", "prefix": "!", "deadline_ms": 500},
                {"id": "all", "name": "All", "global": true}
            ]),
        )
        .unwrap();
        let reply = reg
            .handle(
                op(json!({"op": "ext_query_main", "text": "! hello", "gen": 7})),
                &ui.sink,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            reply["matched"].as_array().unwrap().len(),
            1,
            "a prefix claims the query"
        );
        let q = &e.events("ext_query")[0];
        assert_eq!(q["source_id"], "echo");
        assert_eq!(q["text"], "hello");
        let rid = q["request_id"].as_u64().unwrap();
        reg.handle(
            op(json!({"op": "ext_rows", "request_id": rid, "done": true,
                      "rows": [{"id": "r1", "title": "one",
                                "actions": [{"id": "a", "label": "A", "keys": "ctrl+q"},
                                            {"id": "b", "label": "B", "keys": "ctrl+e"}]}]})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        let got = &ui.events("ext_rows")[0];
        assert_eq!(got["gen"], 7);
        assert_eq!(got["ext"], "demo");
        let actions = got["rows"][0]["actions"].as_array().unwrap();
        assert!(
            actions[0].get("keys").is_none(),
            "an unknown key is dropped"
        );
        assert_eq!(actions[1]["keys"], "ctrl+e");
        // Answered once: the request is gone.
        let again = reg
            .handle(
                op(json!({"op": "ext_rows", "request_id": rid, "rows": []})),
                &e.sink,
            )
            .unwrap()
            .unwrap();
        assert_eq!(again["dropped"], true);
    }

    #[test]
    fn global_sources_need_three_characters_and_a_newer_query_cancels_the_older() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(
            &reg,
            &e,
            "demo",
            json!([{"id": "all", "name": "All", "global": true}]),
        )
        .unwrap();
        let none = reg
            .handle(
                op(json!({"op": "ext_query_main", "text": "ab", "gen": 1})),
                &ui.sink,
            )
            .unwrap()
            .unwrap();
        assert!(none["matched"].as_array().unwrap().is_empty());
        reg.handle(
            op(json!({"op": "ext_query_main", "text": "abc", "gen": 2})),
            &ui.sink,
        );
        reg.handle(
            op(json!({"op": "ext_query_main", "text": "abcd", "gen": 3})),
            &ui.sink,
        );
        let queries = e.events("ext_query");
        assert_eq!(queries.len(), 2);
        let cancels = e.events("ext_cancel");
        assert_eq!(cancels.len(), 1);
        assert_eq!(cancels[0]["request_id"], queries[0]["request_id"]);
        // The first answer is late now: dropped, nothing reaches the panel.
        let old = queries[0]["request_id"].as_u64().unwrap();
        let r = reg
            .handle(
                op(json!({"op": "ext_rows", "request_id": old, "rows": []})),
                &e.sink,
            )
            .unwrap()
            .unwrap();
        assert_eq!(r["dropped"], true);
        assert!(ui.events("ext_rows").is_empty());
    }

    #[test]
    fn a_late_answer_is_dropped() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(
            &reg,
            &e,
            "demo",
            json!([{"id": "s", "name": "S", "prefix": "?", "deadline_ms": 10}]),
        )
        .unwrap();
        reg.handle(
            op(json!({"op": "ext_query_main", "text": "?x", "gen": 1})),
            &ui.sink,
        );
        let rid = e.events("ext_query")[0]["request_id"].as_u64().unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let r = reg
            .handle(
                op(json!({"op": "ext_rows", "request_id": rid, "rows": [], "done": true})),
                &e.sink,
            )
            .unwrap()
            .unwrap();
        assert_eq!(r["dropped"], true);
        assert!(ui.events("ext_rows").is_empty());
    }

    #[test]
    fn rows_keep_several_chips_and_number_keys_and_drop_what_they_may_not_claim() {
        let r = clean_row(&json!({"id": "a", "title": "T",
            "accessories": [{"text": "Fri", "tone": "warn"}, {"text": "AD-1", "tone": "purple"}, {"tone": "ok"},
                            {"text": "3"}, {"text": "4"}, {"text": "5"}],
            "actions": [{"id": "x", "label": "X", "keys": "ctrl+3"}, {"id": "y", "label": "Y", "keys": "ctrl+n"},
                        {"id": "z", "label": "Z", "keys": "ctrl+9"}]}))
        .unwrap()
        .0;
        let acc = r["accessories"].as_array().unwrap();
        assert_eq!(
            acc.len(),
            MAX_ACCESSORIES,
            "empty-text chips are dropped, the rest capped at four"
        );
        assert_eq!(acc[0]["tone"], "warn");
        assert!(
            acc[1].get("tone").is_none(),
            "an unknown tone is dropped, the chip stays"
        );
        let keys: Vec<Option<&str>> = r["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["keys"].as_str())
            .collect();
        assert_eq!(
            keys,
            vec![Some("ctrl+3"), None, Some("ctrl+9")],
            "ctrl+n moves down (D8): no action may claim it"
        );
    }

    #[test]
    fn a_markdown_preview_may_carry_a_properties_block() {
        let p = clean_preview(&json!({"type": "markdown", "markdown": "x",
            "properties": [{"label": "Due", "value": "Today", "tone": "accent"}, {"label": "Odd"},
                           {"label": "Project", "value": "ledger", "tone": "nope"}]}))
        .unwrap();
        let props = p["properties"].as_array().unwrap();
        assert_eq!(props.len(), 2, "a property without a value is dropped");
        assert_eq!(props[0]["tone"], "accent");
        assert!(props[1].get("tone").is_none());
    }

    #[test]
    fn rows_keep_the_view_key_pool_and_the_confirm_and_style_fields() {
        // Phase 17.B: the design system's view keys (Ctrl+T, Ctrl+L, …) reach the panel; a confirmation and a
        // destructive style pass through untouched for the panel to draw.
        let r = clean_row(&json!({"id": "a", "title": "T", "actions": [
            {"id": "t", "label": "Start timer", "keys": "ctrl+t"},
            {"id": "l", "label": "Log time…", "keys": "ctrl+l"},
            {"id": "n", "label": "New…", "keys": "ctrl+shift+n"},
            {"id": "c", "label": "Copy link", "keys": "ctrl+shift+c"},
            {"id": "q", "label": "Quit", "keys": "ctrl+q"},
            {"id": "f", "label": "Forget", "keys": "ctrl+delete", "style": "destructive",
             "confirm": {"title": "Forget it?", "message": "Gone for good.", "confirm_label": "Forget"}}]}))
        .unwrap()
        .0;
        let acts = r["actions"].as_array().unwrap();
        let keys: Vec<Option<&str>> = acts.iter().map(|a| a["keys"].as_str()).collect();
        assert_eq!(
            keys,
            vec![
                Some("ctrl+t"),
                Some("ctrl+l"),
                Some("ctrl+shift+n"),
                Some("ctrl+shift+c"),
                None,
                Some("ctrl+delete")
            ],
            "ctrl+q is not in the pool"
        );
        assert_eq!(acts[5]["style"], "destructive");
        assert_eq!(acts[5]["confirm"]["confirm_label"], "Forget");
    }

    #[test]
    fn a_toast_style_reaches_the_panel_only_when_panel_knows_it() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(&reg, &e, "demo", json!([])).unwrap();
        reg.handle(op(json!({"op": "ext_list"})), &ui.sink);
        for (text, style) in [
            ("Sending…", "progress"),
            ("Sent", "success"),
            ("Odd", "sparkly"),
        ] {
            reg.handle(
                op(json!({"op": "ext_toast", "text": text, "style": style, "ttl_ms": 900})),
                &e.sink,
            )
            .unwrap()
            .unwrap();
        }
        let toasts = ui.events("ext_toast");
        assert_eq!(toasts[0]["style"], "progress");
        assert_eq!(toasts[1]["style"], "success");
        assert!(toasts[2]["style"].is_null(), "an unknown style is dropped");
        assert_eq!(toasts[0]["ttl_ms"], 900);
    }

    #[test]
    fn chip_counts_and_a_toast_button_reach_the_panel() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(&reg, &e, "demo", json!([])).unwrap();
        reg.handle(op(json!({"op": "ext_list"})), &ui.sink);
        let opened = reg
            .handle(
                op(json!({"op": "ext_view_open", "ext": "demo", "view_id": "v"})),
                &ui.sink,
            )
            .unwrap()
            .unwrap();
        let n = opened["view_session"].as_u64().unwrap();
        reg.handle(
            op(json!({"op": "ext_view_rows", "view_session": n, "rows": [],
                      "counts": {"open": 7, "done": "x", "all": 9}})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            ui.events("ext_view_rows")[0]["counts"],
            json!({"open": 7, "all": 9})
        );
        reg.handle(
            op(json!({"op": "ext_toast", "text": "Done", "action": {"id": "undo", "label": "Undo", "keys": "ctrl+z"}})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        reg.handle(
            op(json!({"op": "ext_toast", "text": "Saved", "action": {"id": "u", "label": "Undo", "keys": "ctrl+q"}})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        reg.handle(
            op(json!({"op": "ext_toast", "text": "No label", "action": {"id": "u"}})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        let toasts = ui.events("ext_toast");
        assert_eq!(
            toasts[0]["action"],
            json!({"id": "undo", "label": "Undo", "keys": "ctrl+z"})
        );
        assert_eq!(
            toasts[1]["action"],
            json!({"id": "u", "label": "Undo"}),
            "a key Katniss doesn't allow is dropped"
        );
        assert!(
            toasts[2]["action"].is_null(),
            "a button without a label is not drawn"
        );
    }

    #[test]
    fn views_previews_text_and_toasts_reach_the_panel() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(&reg, &e, "demo", json!([])).unwrap();
        reg.handle(op(json!({"op": "ext_list"})), &ui.sink);
        let opened = reg
            .handle(
                op(json!({"op": "ext_view_open", "ext": "demo", "view_id": "v"})),
                &ui.sink,
            )
            .unwrap()
            .unwrap();
        let n = opened["view_session"].as_u64().unwrap();
        assert_eq!(opened["view"]["title"], "View");
        assert_eq!(e.events("ext_view_open")[0]["view_id"], "v");
        reg.handle(
            op(
                json!({"op": "ext_view_rows", "view_session": n, "status": "3 open",
                             "rows": [{"id": "t1", "title": "Todo"}]}),
            ),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        assert_eq!(ui.events("ext_view_rows")[0]["rows"][0]["id"], "t1");
        // Another panel can't drive this session.
        let other = Wire::new();
        assert!(reg
            .handle(
                op(json!({"op": "ext_view_query", "view_session": n, "text": "x"})),
                &other.sink
            )
            .unwrap()
            .is_err());
        reg.handle(
            op(json!({"op": "ext_view_query", "view_session": n, "text": "x"})),
            &ui.sink,
        )
        .unwrap()
        .unwrap();
        assert_eq!(e.events("ext_view_query")[0]["text"], "x");
        let sel = reg
            .handle(
                op(json!({"op": "ext_select", "ext": "demo", "row_id": "t1", "view_session": n})),
                &ui.sink,
            )
            .unwrap()
            .unwrap();
        let rid = sel["request_id"].as_u64().unwrap();
        assert!(reg
            .handle(
                op(json!({"op": "ext_preview", "request_id": rid,
                              "preview": {"type": "video"}})),
                &e.sink
            )
            .unwrap()
            .is_err());
        reg.handle(
            op(json!({"op": "ext_preview", "request_id": rid,
                             "preview": {"type": "text", "stream_id": "s1"}})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        assert_eq!(ui.events("ext_preview")[0]["preview"]["stream_id"], "s1");
        reg.handle(
            op(json!({"op": "ext_text", "stream_id": "s1", "delta": "Hi", "done": true})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        assert_eq!(ui.events("ext_text")[0]["delta"], "Hi");
        reg.handle(op(json!({"op": "ext_toast", "text": "Saved"})), &e.sink)
            .unwrap()
            .unwrap();
        assert_eq!(ui.events("ext_toast")[0]["text"], "Saved");
        reg.handle(
            op(
                json!({"op": "ext_run", "ext": "demo", "row_id": "t1", "action_id": "done",
                             "form": {"text": "x"}}),
            ),
            &ui.sink,
        )
        .unwrap()
        .unwrap();
        assert_eq!(e.events("ext_action")[0]["form"]["text"], "x");
        reg.handle(
            op(json!({"op": "ext_view_close", "view_session": n})),
            &ui.sink,
        )
        .unwrap()
        .unwrap();
        assert_eq!(e.events("ext_view_close")[0]["view_session"], n);
    }

    /// Selects `row` in `ext` from `ui` and returns the preview request id.
    fn select(reg: &Registry, ui: &Wire, ext: &str, row: &str) -> u64 {
        reg.handle(
            op(json!({"op": "ext_select", "ext": ext, "row_id": row})),
            &ui.sink,
        )
        .unwrap()
        .unwrap()["request_id"]
            .as_u64()
            .unwrap()
    }

    fn text(reg: &Registry, e: &Wire, v: Value) {
        let mut v = v;
        v["op"] = json!("ext_text");
        reg.handle(op(v), &e.sink).unwrap().unwrap();
    }

    #[test]
    fn a_markdown_preview_reaches_the_panel_with_blocks_and_its_markdown() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(&reg, &e, "demo", json!([])).unwrap();
        reg.handle(op(json!({"op": "ext_list"})), &ui.sink);
        let md = "<!-- katniss:region -->\n## Summary\n\n- [[people/ada|Ada]] agreed¹";
        let rid = select(&reg, &ui, "demo", "m1");
        reg.handle(
            op(json!({"op": "ext_preview", "request_id": rid,
                      "preview": {"type": "markdown", "markdown": md, "title": "Sync"}})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        let p = &ui.events("ext_preview")[0]["preview"];
        assert_eq!(p["markdown"], md, "older panels still get the markdown");
        assert_eq!(p["title"], "Sync");
        assert_eq!(
            p["blocks"],
            json!([
                {"type": "heading", "level": 2, "html": "Summary"},
                {"type": "list", "ordered": false, "start": 1, "items": [
                    {"html": "<a href=\"obsidian-wiki:people/ada\">Ada</a> agreed<cite>1</cite>",
                     "checked": null, "blocks": []}]},
            ])
        );
        // Other preview types are left as they are.
        let rid = select(&reg, &ui, "demo", "f1");
        reg.handle(
            op(json!({"op": "ext_preview", "request_id": rid,
                      "preview": {"type": "form", "fields": [], "markdown": "# no"}})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        assert!(ui.events("ext_preview")[1]["preview"]
            .get("blocks")
            .is_none());
    }

    #[test]
    fn streamed_text_carries_blocks_of_the_whole_text_so_far() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(&reg, &e, "demo", json!([])).unwrap();
        reg.handle(op(json!({"op": "ext_list"})), &ui.sink);
        let rid = select(&reg, &ui, "demo", "q");
        reg.handle(
            op(json!({"op": "ext_preview", "request_id": rid,
                      "preview": {"type": "text", "stream_id": "s1", "initial": ""}})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        text(
            &reg,
            &e,
            json!({"stream_id": "s1", "delta": "**25 Aug** Paygate"}),
        );
        text(
            &reg,
            &e,
            json!({"stream_id": "s1", "delta": " was added¹.\n\n- one"}),
        );
        let ev = ui.events("ext_text");
        assert_eq!(
            ev[0]["delta"], "**25 Aug** Paygate",
            "the delta is relayed as before"
        );
        assert_eq!(
            ev[0]["blocks"],
            json!([{"type": "paragraph", "html": "<b>25 Aug</b> Paygate"}])
        );
        assert_eq!(
            ev[1]["blocks"],
            json!([
                {"type": "paragraph", "html": "<b>25 Aug</b> Paygate was added<cite>1</cite>."},
                {"type": "list", "ordered": false, "start": 1, "items": [
                    {"html": "one", "checked": null, "blocks": []}]},
            ])
        );
        // `replace` starts the text again.
        text(&reg, &e, json!({"stream_id": "s1", "replace": "# New"}));
        assert_eq!(
            ui.events("ext_text")[2]["blocks"],
            json!([{"type": "heading", "level": 1, "html": "New"}])
        );
        // `done` carries the final blocks and drops the buffer.
        text(
            &reg,
            &e,
            json!({"stream_id": "s1", "delta": " answer", "done": true}),
        );
        assert_eq!(
            ui.events("ext_text")[3]["blocks"],
            json!([{"type": "heading", "level": 1, "html": "New answer"}])
        );
        assert!(reg.inner.lock().unwrap().streams.is_empty());
        // An error ends a stream too, keeping what came before it.
        text(&reg, &e, json!({"stream_id": "s2", "delta": "half"}));
        text(&reg, &e, json!({"stream_id": "s2", "error": "timed out"}));
        let ev = ui.events("ext_text");
        assert_eq!(
            ev[5]["blocks"],
            json!([{"type": "paragraph", "html": "half"}])
        );
        assert!(reg.inner.lock().unwrap().streams.is_empty());
    }

    #[test]
    fn streams_are_kept_per_extension_capped_and_dropped_on_disconnect() {
        let reg = Registry::new();
        let (a, b, ui) = (Wire::new(), Wire::new(), Wire::new());
        register(&reg, &a, "aaa", json!([])).unwrap();
        register(&reg, &b, "bbb", json!([])).unwrap();
        reg.handle(op(json!({"op": "ext_list"})), &ui.sink);
        text(&reg, &a, json!({"stream_id": "s", "delta": "from a"}));
        text(&reg, &b, json!({"stream_id": "s", "delta": "from b"}));
        text(&reg, &a, json!({"stream_id": "s", "delta": " again"}));
        let ev = ui.events("ext_text");
        assert_eq!(ev[2]["ext"], "aaa");
        assert_eq!(ev[2]["blocks"][0]["html"], "from a again");
        // At most 64 KiB is kept, like a markdown preview.
        let big = "x".repeat(MAX_MARKDOWN);
        text(&reg, &b, json!({"stream_id": "s", "delta": big}));
        assert_eq!(
            reg.inner.lock().unwrap().streams[&("bbb".to_string(), "s".to_string())]
                .text
                .len(),
            MAX_MARKDOWN
        );
        // An extension that never finishes its streams keeps only the newest few.
        for n in 0..MAX_STREAMS + 5 {
            text(
                &reg,
                &b,
                json!({"stream_id": format!("n{n}"), "delta": "x"}),
            );
        }
        let live = |ext: &str| {
            reg.inner
                .lock()
                .unwrap()
                .streams
                .keys()
                .filter(|(e, _)| e == ext)
                .count()
        };
        assert_eq!(live("bbb"), MAX_STREAMS);
        assert_eq!(live("aaa"), 1);
        reg.disconnect(&a.sink);
        assert_eq!(live("aaa"), 0, "a closed extension's streams go with it");
        assert_eq!(live("bbb"), MAX_STREAMS);
    }

    #[test]
    fn a_disconnect_removes_everything_and_the_panel_is_told() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(
            &reg,
            &e,
            "demo",
            json!([{"id": "s", "name": "S", "prefix": "?"}]),
        )
        .unwrap();
        reg.handle(op(json!({"op": "ext_list"})), &ui.sink);
        let n = reg
            .handle(
                op(json!({"op": "ext_view_open", "ext": "demo", "view_id": "v"})),
                &ui.sink,
            )
            .unwrap()
            .unwrap()["view_session"]
            .as_u64()
            .unwrap();
        reg.disconnect(&e.sink);
        assert_eq!(ui.events("ext_view_closed")[0]["view_session"], n);
        assert!(!ui.events("ext_changed").is_empty());
        let list = reg.list();
        assert_eq!(list["extensions"][0]["state"], "not_running");
        assert!(list["extensions"][0]["commands"]
            .as_array()
            .unwrap()
            .is_empty());
        // The prefix is free again.
        let e2 = Wire::new();
        register(
            &reg,
            &e2,
            "next",
            json!([{"id": "s", "name": "S", "prefix": "?"}]),
        )
        .unwrap();
    }

    #[test]
    fn a_panel_closing_ends_its_sessions_and_a_restart_replaces_the_old_registration() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(&reg, &e, "demo", json!([])).unwrap();
        let n = reg
            .handle(
                op(json!({"op": "ext_view_open", "ext": "demo", "view_id": "v"})),
                &ui.sink,
            )
            .unwrap()
            .unwrap()["view_session"]
            .as_u64()
            .unwrap();
        reg.disconnect(&ui.sink);
        assert_eq!(e.events("ext_view_close")[0]["view_session"], n);
        // The new process registers before the old connection is seen to close.
        let e2 = Wire::new();
        register(&reg, &e2, "demo", json!([])).unwrap();
        reg.disconnect(&e.sink);
        assert_eq!(
            reg.list()["extensions"][0]["state"],
            "connected",
            "the old close leaves the new one"
        );
    }

    #[test]
    fn disabled_extensions_are_refused_and_dropped() {
        let reg = Registry::new();
        let e = Wire::new();
        register(&reg, &e, "demo", json!([])).unwrap();
        reg.set_disabled(["demo".to_string()].into());
        assert_eq!(reg.list()["extensions"][0]["state"], "disabled");
        let e2 = Wire::new();
        assert_eq!(
            register(&reg, &e2, "demo", json!([])).unwrap_err().0,
            ErrorCode::NotAllowed
        );
        reg.set_disabled(HashSet::new());
        register(&reg, &e2, "demo", json!([])).unwrap();
    }

    #[test]
    fn rows_are_limited() {
        let reg = Registry::new();
        let e = Wire::new();
        register(&reg, &e, "demo", json!([])).unwrap();
        let rows: Vec<Value> = (0..201)
            .map(|i| json!({"id": format!("r{i}"), "title": "t"}))
            .collect();
        let err = reg
            .handle(
                op(json!({"op": "ext_view_rows", "view_session": 1, "rows": rows})),
                &e.sink,
            )
            .unwrap();
        assert_eq!(err.unwrap_err().0, ErrorCode::BadRequest);
        let err = reg
            .handle(
                op(json!({"op": "ext_view_rows", "view_session": 1, "rows": [{"id": "x"}]})),
                &e.sink,
            )
            .unwrap();
        assert!(err.is_err(), "a row needs a title");
    }

    // ---- Protocol v5 (17.G). ----

    /// Registers `demo` with a list view `v`, a detail view `answer` and the given extra views; opens `v` from `ui`.
    fn v5(reg: &Registry, e: &Wire, ui: &Wire, extra: Value) -> u64 {
        let mut views = vec![
            json!({"id": "v", "title": "View", "layout": "list-preview"}),
            json!({"id": "answer", "title": "Answer", "layout": "detail", "icon": "sparkles"}),
        ];
        views.extend(extra.as_array().cloned().unwrap_or_default());
        reg.handle(
            op(json!({"op": "ext_register", "ext": "demo", "name": "Demo", "views": views})),
            &e.sink,
        )
        .unwrap()
        .unwrap();
        reg.handle(op(json!({"op": "ext_list"})), &ui.sink);
        reg.handle(
            op(json!({"op": "ext_view_open", "ext": "demo", "view_id": "v"})),
            &ui.sink,
        )
        .unwrap()
        .unwrap()["view_session"]
            .as_u64()
            .unwrap()
    }

    fn call(reg: &Registry, w: &Wire, v: Value) -> OpResult {
        reg.handle(op(v), &w.sink).unwrap()
    }

    #[test]
    fn views_take_a_layout_an_icon_and_scopes_as_chips() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        v5(
            &reg,
            &e,
            &ui,
            json!([{"id": "todos", "title": "Todos", "layout": "list",
                    "scopes": [{"id": "open", "label": "Open"}], "default_scope": "open"},
                   {"id": "plain", "title": "Plain"}]),
        );
        let views = reg.list()["extensions"][0]["views"].clone();
        let by = |id: &str| {
            views
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["id"] == id)
                .unwrap()
                .clone()
        };
        assert_eq!(by("v")["layout"], "list-detail", "v4's list-preview");
        assert_eq!(by("plain")["layout"], "list-detail", "the default");
        assert_eq!(by("answer")["layout"], "detail");
        assert_eq!(by("answer")["icon"], "sparkles");
        assert_eq!(by("todos")["layout"], "list");
        assert_eq!(by("todos")["chips"][0]["id"], "open", "scopes are chips");
        assert_eq!(by("todos")["default_chip"], "open");
        let bad = call(
            &reg,
            &e,
            json!({"op": "ext_update", "views": [{"id": "g", "title": "G", "layout": "carousel"}]}),
        );
        assert_eq!(
            bad.unwrap_err().0,
            ErrorCode::BadRequest,
            "an unknown layout is refused"
        );
        let opened = call(
            &reg,
            &ui,
            json!({"op": "ext_view_open", "ext": "demo", "view_id": "answer"}),
        )
        .unwrap();
        assert_eq!(opened["view"]["layout"], "detail");
        // ext-ui-4: `grid` is a layout.
        call(
            &reg,
            &e,
            json!({"op": "ext_update", "views": [{"id": "g", "title": "G", "layout": "grid"}]}),
        )
        .unwrap();
        assert_eq!(reg.list()["extensions"][0]["views"][0]["layout"], "grid");
    }

    #[test]
    fn ext_push_reaches_the_panel_of_that_session_for_a_declared_view() {
        let reg = Registry::new();
        let (e, ui, other) = (Wire::new(), Wire::new(), Wire::new());
        let n = v5(&reg, &e, &ui, json!([]));
        reg.handle(op(json!({"op": "ext_list"})), &other.sink);
        call(
            &reg,
            &e,
            json!({"op": "ext_push", "view_session": n, "view_id": "answer", "params": {"q": "Which providers?"}}),
        )
        .unwrap();
        let pushed = ui.events("ext_push");
        assert_eq!(pushed.len(), 1);
        assert_eq!(pushed[0]["view_session"], n);
        assert_eq!(pushed[0]["ext"], "demo");
        assert_eq!(pushed[0]["view_id"], "answer");
        assert_eq!(pushed[0]["params"]["q"], "Which providers?");
        assert!(
            other.events("ext_push").is_empty(),
            "only the session's panel"
        );
        call(
            &reg,
            &e,
            json!({"op": "ext_push", "view_session": n, "view_id": "answer"}),
        )
        .unwrap();
        assert_eq!(
            ui.events("ext_push")[1]["params"],
            json!({}),
            "params default to an empty object"
        );
        let missing = call(
            &reg,
            &e,
            json!({"op": "ext_push", "view_session": n, "view_id": "nope"}),
        );
        assert_eq!(missing.unwrap_err().0, ErrorCode::NotFound);
        let stale = call(
            &reg,
            &e,
            json!({"op": "ext_push", "view_session": 999, "view_id": "answer"}),
        );
        assert_eq!(stale.unwrap_err().0, ErrorCode::NotFound);
        // Another extension can't push onto demo's session.
        let e2 = Wire::new();
        register(&reg, &e2, "other", json!([])).unwrap();
        let foreign = call(
            &reg,
            &e2,
            json!({"op": "ext_push", "view_session": n, "view_id": "v"}),
        );
        assert_eq!(foreign.unwrap_err().0, ErrorCode::NotFound);
    }

    #[test]
    fn a_push_action_is_kept_only_when_it_names_a_view() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        let n = v5(&reg, &e, &ui, json!([]));
        call(
            &reg,
            &e,
            json!({"op": "ext_view_rows", "view_session": n, "rows": [{"id": "m1", "title": "Weekly sync",
                "actions": [{"id": "open", "label": "Open", "keys": "enter", "push": {"view_id": "answer", "params": {"m": 1}}},
                            {"id": "bare", "label": "Bare", "push": {"view_id": "answer"}},
                            {"id": "bad", "label": "Bad", "push": {"params": {}}}]}]}),
        )
        .unwrap();
        let acts = ui.events("ext_view_rows")[0]["rows"][0]["actions"].clone();
        assert_eq!(
            acts[0]["push"],
            json!({"view_id": "answer", "params": {"m": 1}})
        );
        assert_eq!(acts[1]["push"], json!({"view_id": "answer", "params": {}}));
        assert!(
            acts[2].get("push").is_none(),
            "a push without a view is dropped"
        );
        assert_eq!(acts[2]["id"], "bad", "the action itself stays");
    }

    #[test]
    fn ext_view_detail_reaches_its_panel_with_blocks_actions_and_status() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        let n = v5(&reg, &e, &ui, json!([]));
        call(
            &reg,
            &e,
            json!({"op": "ext_view_detail", "view_session": n, "status": "2 matches",
                   "preview": {"type": "markdown", "title": "Orbit royalty ingestion", "markdown": "## Summary\n\nIngest now."},
                   "actions": [{"id": "open", "label": "Open in Obsidian", "keys": "enter"},
                               {"id": "x", "label": "X", "keys": "ctrl+q"}, {"id": "nolabel"}]}),
        )
        .unwrap();
        let d = &ui.events("ext_view_detail")[0];
        assert_eq!(d["view_session"], n);
        assert_eq!(d["ext"], "demo");
        assert_eq!(d["status"], "2 matches");
        assert_eq!(
            d["preview"]["blocks"][0]["type"], "heading",
            "katniss-paneld parses the markdown"
        );
        assert_eq!(d["preview"]["markdown"], "## Summary\n\nIngest now.");
        assert_eq!(
            d["actions"].as_array().unwrap().len(),
            2,
            "an action needs a label"
        );
        assert!(
            d["actions"][1].get("keys").is_none(),
            "a key Katniss doesn't allow is dropped"
        );
        // A bad preview is refused; a session that isn't the extension's is dropped.
        assert!(call(
            &reg,
            &e,
            json!({"op": "ext_view_detail", "view_session": n, "preview": {"type": "video"}})
        )
        .is_err());
        let r = call(
            &reg,
            &e,
            json!({"op": "ext_view_detail", "view_session": 4242, "preview": {"type": "markdown", "markdown": "x"}}),
        )
        .unwrap();
        assert_eq!(r["dropped"], true);
        // A text preview in a detail view starts its stream from `initial`, like a pane's.
        call(
            &reg,
            &e,
            json!({"op": "ext_view_detail", "view_session": n,
                   "preview": {"type": "text", "stream_id": "ask-1", "initial": "You use ", "question": "Which providers?"}}),
        )
        .unwrap();
        assert_eq!(
            ui.events("ext_view_detail")[1]["preview"]["question"],
            "Which providers?"
        );
        text(
            &reg,
            &e,
            json!({"stream_id": "ask-1", "delta": "**Stripe**"}),
        );
        let t = ui.events("ext_text");
        assert_eq!(t[0]["blocks"][0]["html"], "You use <b>Stripe</b>");
        // ↵ with text in a detail view: `ext_action` with `row_id: ""` and the query.
        call(
            &reg,
            &ui,
            json!({"op": "ext_run", "ext": "demo", "row_id": "", "action_id": "ask", "view_session": n, "query": "And PayCo?"}),
        )
        .unwrap();
        let a = &e.events("ext_action")[0];
        assert_eq!(a["row_id"], "");
        assert_eq!(a["query"], "And PayCo?");
        call(
            &reg,
            &ui,
            json!({"op": "ext_run", "ext": "demo", "row_id": "t1", "action_id": "done"}),
        )
        .unwrap();
        assert!(
            e.events("ext_action")[1].get("query").is_none(),
            "no query, no field"
        );
    }

    #[test]
    fn stream_parts_are_relayed_cleaned_and_finish_ends_the_stream() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        v5(&reg, &e, &ui, json!([]));
        text(
            &reg,
            &e,
            json!({"stream_id": "a", "status": "Searching your history…"}),
        );
        text(
            &reg,
            &e,
            json!({"stream_id": "a", "status": "Reading 12 notes", "delta": "You use Stripe [1]."}),
        );
        text(
            &reg,
            &e,
            json!({"stream_id": "a", "sources": [{"n": 1, "title": "Paygate provider", "meta": "PR · 25 Aug", "target": "pr:1"},
                                                  {"title": ""}, {"n": "x", "title": "Subscription picker"}],
                   "suggestions": ["When did we add PayCo?", "", 7, "Who owns Play billing?", "a", "b"]}),
        );
        text(
            &reg,
            &e,
            json!({"stream_id": "a", "status": "Read 12 notes", "finish": {"elapsed_ms": 2100, "model": "sonnet", "x": 1}}),
        );
        let t = ui.events("ext_text");
        assert_eq!(t.len(), 4);
        assert_eq!(t[0]["status"], "Searching your history…");
        assert!(t[0].get("sources").is_none(), "absent parts stay absent");
        assert_eq!(t[1]["blocks"][0]["html"], "You use Stripe <cite>1</cite>.");
        assert_eq!(
            t[2]["sources"],
            json!([{"n": 1, "title": "Paygate provider", "meta": "PR · 25 Aug", "target": "pr:1"},
                   {"n": 2, "title": "Subscription picker"}])
        );
        assert_eq!(
            t[2]["suggestions"],
            json!(["When did we add PayCo?", "Who owns Play billing?", "a"]),
            "strings only, at most three"
        );
        assert_eq!(
            t[2]["blocks"][0]["html"], "You use Stripe <cite>1</cite>.",
            "a part alone keeps the text"
        );
        assert_eq!(
            t[3]["finish"],
            json!({"elapsed_ms": 2100, "model": "sonnet"})
        );
        assert_eq!(t[3]["done"], true, "finish ends the stream");
        // After finish the stream is gone: a late part carries no blocks, so the panel keeps what it drew.
        text(
            &reg,
            &e,
            json!({"stream_id": "a", "suggestions": ["Later?"]}),
        );
        let late = &ui.events("ext_text")[4];
        assert!(late.get("blocks").is_none(), "{late}");
        assert_eq!(late["suggestions"], json!(["Later?"]));
    }

    #[test]
    fn extension_blocks_are_kept_and_paneld_adds_blocks_only_when_absent() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        register(&reg, &e, "demo", json!([])).unwrap();
        let rid = select(&reg, &ui, "demo", "m1");
        call(
            &reg,
            &e,
            json!({"op": "ext_preview", "request_id": rid, "preview": {"type": "markdown", "markdown": "# Ignored",
                "blocks": [{"type": "transcript", "segments": [{"t": "03:12", "speaker": "Jazer", "speaker_index": 1, "html": "Orbit <b>royalty</b>"}]},
                           {"type": "diff", "rows": [{"label": "Status", "old": "In Progress", "new": "Done"}]},
                           {"type": "mail", "from": "Mara", "to": ["Ronan"], "subject": "Invoice", "blocks": [{"type": "paragraph", "html": "<img src=x>"}]}]}}),
        )
        .unwrap();
        let p = &ui.events("ext_preview")[0]["preview"];
        let kinds: Vec<&str> = p["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            ["transcript", "diff", "mail"],
            "the extension's blocks, not the markdown's"
        );
        assert_eq!(
            p["blocks"][2]["blocks"][0]["html"], "&lt;img src=x&gt;",
            "inline html is cleaned"
        );
        assert_eq!(
            p["markdown"], "# Ignored",
            "markdown stays for older panels"
        );
        let rid = select(&reg, &ui, "demo", "m2");
        call(
            &reg,
            &e,
            json!({"op": "ext_preview", "request_id": rid, "preview": {"type": "markdown", "markdown": "# Parsed"}}),
        )
        .unwrap();
        assert_eq!(
            ui.events("ext_preview")[1]["preview"]["blocks"][0]["type"],
            "heading"
        );
        let rid = select(&reg, &ui, "demo", "m3");
        let bad = call(
            &reg,
            &e,
            json!({"op": "ext_preview", "request_id": rid, "preview": {"type": "markdown", "blocks": {"type": "paragraph"}}}),
        );
        assert!(bad.is_err(), "blocks is a list");
        let rid = select(&reg, &ui, "demo", "m4");
        let huge: Vec<Value> = (0..3000)
            .map(|_| json!({"type": "paragraph", "html": "x".repeat(100)}))
            .collect();
        let big = call(
            &reg,
            &e,
            json!({"op": "ext_preview", "request_id": rid, "preview": {"type": "markdown", "blocks": huge}}),
        );
        assert!(big.is_err(), "blocks are capped");
    }

    #[test]
    fn a_toast_id_reaches_the_panel_so_it_can_replace_in_place() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        v5(&reg, &e, &ui, json!([]));
        call(
            &reg,
            &e,
            json!({"op": "ext_toast", "text": "Sending…", "style": "progress", "toast_id": "send-1"}),
        )
        .unwrap();
        call(
            &reg,
            &e,
            json!({"op": "ext_toast", "text": "Sent", "style": "success", "toast_id": "send-1"}),
        )
        .unwrap();
        call(&reg, &e, json!({"op": "ext_toast", "text": "Plain"})).unwrap();
        let t = ui.events("ext_toast");
        assert_eq!(t[0]["toast_id"], "send-1");
        assert_eq!(t[1]["toast_id"], "send-1");
        assert_eq!(t[1]["style"], "success");
        assert!(t[2]["toast_id"].is_null());
    }

    #[test]
    fn ext_push_without_a_session_goes_to_every_panel() {
        let reg = Registry::new();
        let (e, ui, other) = (Wire::new(), Wire::new(), Wire::new());
        v5(&reg, &e, &ui, json!([]));
        reg.handle(op(json!({"op": "ext_list"})), &other.sink);
        call(
            &reg,
            &e,
            json!({"op": "ext_push", "view_id": "answer", "params": {"q": "From a toast"}}),
        )
        .unwrap();
        for w in [&ui, &other] {
            let p = &w.events("ext_push")[0];
            assert!(p["view_session"].is_null(), "{p}");
            assert_eq!(p["view_id"], "answer");
            assert_eq!(p["ext"], "demo");
        }
        let missing = call(&reg, &e, json!({"op": "ext_push", "view_id": "nope"}));
        assert_eq!(missing.unwrap_err().0, ErrorCode::NotFound);
    }

    #[test]
    fn a_detail_may_clear_the_query_and_a_stream_may_carry_blocks_before() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        let n = v5(&reg, &e, &ui, json!([]));
        call(
            &reg,
            &e,
            json!({"op": "ext_view_detail", "view_session": n, "clear_query": true,
                   "preview": {"type": "text", "stream_id": "t2", "question": "And PayCo?",
                               "blocks_before": [{"type": "turn", "question": "Which providers?"},
                                                 {"type": "paragraph", "html": "Stripe <img src=x>"},
                                                 {"type": "mail", "from": "Mara", "subject": "Invoice", "collapsed": true}]}}),
        )
        .unwrap();
        let d = &ui.events("ext_view_detail")[0];
        assert_eq!(d["clear_query"], true);
        let before = &d["preview"]["blocks_before"];
        assert_eq!(before[0]["type"], "turn");
        assert_eq!(before[1]["html"], "Stripe &lt;img src=x&gt;");
        assert_eq!(before[2]["collapsed"], true);
        call(
            &reg,
            &e,
            json!({"op": "ext_view_detail", "view_session": n, "preview": {"type": "markdown", "markdown": "x"}}),
        )
        .unwrap();
        assert_eq!(ui.events("ext_view_detail")[1]["clear_query"], false);
        let bad = call(
            &reg,
            &e,
            json!({"op": "ext_view_detail", "view_session": n,
                   "preview": {"type": "text", "stream_id": "t3", "blocks_before": "nope"}}),
        );
        assert!(bad.is_err());
    }

    // ---- ext-ui-4 (Phase 17 completion contract). ----

    #[test]
    fn ext_view_state_reaches_the_sessions_panel_with_only_what_was_sent() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        let n = v5(&reg, &e, &ui, json!([]));
        call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": n, "loading": true}),
        )
        .unwrap();
        call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": n, "loading": false, "status": "Fetched 4 channels",
                   "search_accessory": {"kind": "status", "text": "Synced 2 min ago", "icon": "refresh-cw"}}),
        )
        .unwrap();
        call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": n, "status": null, "search_accessory": null}),
        )
        .unwrap();
        let ev = ui.events("ext_view_state");
        assert_eq!(ev.len(), 3);
        assert_eq!(ev[0]["loading"], true);
        assert!(
            ev[0].get("status").is_none() && ev[0].get("search_accessory").is_none(),
            "only what was sent: {}",
            ev[0]
        );
        assert_eq!(ev[0]["ext"], "demo");
        assert_eq!(ev[1]["loading"], false);
        assert_eq!(ev[1]["status"], "Fetched 4 channels");
        assert_eq!(
            ev[1]["search_accessory"],
            json!({"kind": "status", "text": "Synced 2 min ago", "icon": "refresh-cw"})
        );
        assert!(ev[2].get("loading").is_none());
        assert!(
            ev[2]["status"].is_null() && ev[2].as_object().unwrap().contains_key("status"),
            "null restores the default"
        );
        assert!(
            ev[2]["search_accessory"].is_null()
                && ev[2].as_object().unwrap().contains_key("search_accessory")
        );
        // An unknown session (or a session that isn't this extension's) is not_found; a malformed accessory is refused.
        let unknown = call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": 4242, "loading": true}),
        );
        assert_eq!(unknown.unwrap_err().0, ErrorCode::NotFound);
        let other = Wire::new();
        reg.handle(
            op(json!({"op": "ext_register", "ext": "other", "name": "Other"})),
            &other.sink,
        )
        .unwrap()
        .unwrap();
        let foreign = call(
            &reg,
            &other,
            json!({"op": "ext_view_state", "view_session": n, "loading": true}),
        );
        assert_eq!(foreign.unwrap_err().0, ErrorCode::NotFound);
        let bad = call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": n, "search_accessory": {"kind": "slider", "id": "x"}}),
        );
        assert_eq!(bad.unwrap_err().0, ErrorCode::BadRequest);
        assert_eq!(
            ui.events("ext_view_state").len(),
            3,
            "nothing reached the panel"
        );
    }

    #[test]
    fn ext_view_state_carries_an_empty_text_and_a_scope_or_none() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        v5(
            &reg,
            &e,
            &ui,
            json!([{"id": "log", "title": "Work log", "scopes": [{"id": "today", "label": "Today"},
                    {"id": "week", "label": "This week"}], "default_scope": "today"}]),
        );
        let n = call(
            &reg,
            &ui,
            json!({"op": "ext_view_open", "ext": "demo", "view_id": "log"}),
        )
        .unwrap()["view_session"]
            .as_u64()
            .unwrap();
        // A picked day: no scope tab selected, and the view's own empty text for it (extra keys dropped).
        call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": n, "scope": null,
                   "empty": {"title": "Nothing logged on Tue 24 Nov", "subtitle": "Pick another day", "icon": "calendar",
                             "tone": "danger"}}),
        )
        .unwrap();
        // A scope tab chosen again: its scope, and the declared empty text back.
        call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": n, "scope": "week", "empty": null}),
        )
        .unwrap();
        // Only what was sent: no empty, no scope.
        call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": n, "loading": true}),
        )
        .unwrap();
        let ev = ui.events("ext_view_state");
        assert_eq!(ev.len(), 3);
        let first = ev[0].as_object().unwrap();
        assert!(
            first.contains_key("scope") && ev[0]["scope"].is_null(),
            "{}",
            ev[0]
        );
        assert_eq!(
            ev[0]["empty"],
            json!({"title": "Nothing logged on Tue 24 Nov", "subtitle": "Pick another day", "icon": "calendar"})
        );
        assert_eq!(ev[1]["scope"], "week");
        assert!(ev[1].as_object().unwrap().contains_key("empty") && ev[1]["empty"].is_null());
        assert!(ev[2].get("scope").is_none() && ev[2].get("empty").is_none());
        // Refused, and nothing reaches the panel: a scope the view doesn't declare, an empty text without a title.
        for bad in [
            json!({"op": "ext_view_state", "view_session": n, "scope": "month"}),
            json!({"op": "ext_view_state", "view_session": n, "empty": {"subtitle": "no title"}}),
            json!({"op": "ext_view_state", "view_session": n, "empty": {"title": ""}}),
            json!({"op": "ext_view_state", "view_session": n, "empty": "Nothing"}),
        ] {
            let got = call(&reg, &e, bad.clone());
            assert_eq!(got.unwrap_err().0, ErrorCode::BadRequest, "{bad}");
        }
        assert_eq!(
            ui.events("ext_view_state").len(),
            3,
            "nothing reached the panel"
        );
        // A view with no scopes takes no scope id, but null is fine.
        let plain = call(
            &reg,
            &ui,
            json!({"op": "ext_view_open", "ext": "demo", "view_id": "v"}),
        )
        .unwrap()["view_session"]
            .as_u64()
            .unwrap();
        let refused = call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": plain, "scope": "today"}),
        );
        assert_eq!(refused.unwrap_err().0, ErrorCode::BadRequest);
        call(
            &reg,
            &e,
            json!({"op": "ext_view_state", "view_session": plain, "scope": null}),
        )
        .unwrap();
    }

    #[test]
    fn search_accessories_are_cleaned_on_views_and_refused_when_malformed() {
        let dd = clean_accessory(&json!({"kind": "dropdown", "id": "group", "label": "Group",
            "options": [{"id": "apps", "label": "Apps"}, {"id": "procs", "label": "Processes"}, {"id": "x"}],
            "value": "nope", "extra": 1}))
        .unwrap();
        assert_eq!(
            dd,
            json!({"kind": "dropdown", "id": "group", "label": "Group", "value": "apps",
                   "options": [{"id": "apps", "label": "Apps"}, {"id": "procs", "label": "Processes"}]}),
            "a value outside the options shows the first; an option without a label goes; unknown fields go"
        );
        let date = clean_accessory(
            &json!({"kind": "date", "id": "day", "label": "Pick a day", "value": "2026-11-26",
                                           "placeholder": "Today"}),
        )
        .unwrap();
        assert_eq!(date["value"], "2026-11-26");
        assert_eq!(date["placeholder"], "Today");
        assert!(clean_accessory(&json!({"kind": "date", "id": "day"})).unwrap()["value"].is_null());
        for wrong in [
            json!({"kind": "date", "id": "day", "value": "2026-02-30"}),
            json!({"kind": "date", "id": "day", "value": "26 Nov"}),
            json!({"kind": "date", "value": null}),
            json!({"kind": "dropdown", "id": "g", "options": []}),
            json!({"kind": "status"}),
            json!({"text": "no kind"}),
        ] {
            assert!(clean_accessory(&wrong).is_err(), "{wrong}");
        }
        assert!(iso_day("2028-02-29") && !iso_day("2026-02-29") && !iso_day("2026-13-01"));
        // On a declaration: cleaned, or the registration is refused naming the view.
        let reg = Registry::new();
        let e = Wire::new();
        let ok = call(
            &reg,
            &e,
            json!({"op": "ext_register", "ext": "demo", "name": "Demo", "views": [
                {"id": "day", "title": "Day", "search_accessory": {"kind": "date", "id": "day", "label": "Pick a day"}},
                {"id": "plain", "title": "Plain", "search_accessory": null}]}),
        );
        assert!(ok.is_ok());
        let views = reg.list()["extensions"][0]["views"].clone();
        assert_eq!(views[0]["search_accessory"]["kind"], "date");
        assert!(views[1].get("search_accessory").is_none());
        let refused = call(
            &reg,
            &e,
            json!({"op": "ext_update", "views": [{"id": "day", "title": "Day",
                   "search_accessory": {"kind": "date", "id": "day", "value": "tomorrow"}}]}),
        )
        .unwrap_err();
        assert_eq!(refused.0, ErrorCode::BadRequest);
        assert!(refused.1.contains("view day"), "{}", refused.1);
    }

    #[test]
    fn a_view_level_action_outside_the_key_pool_is_refused_with_bad_key() {
        let reg = Registry::new();
        let e = Wire::new();
        let decl = |keys: &str| {
            json!({"op": "ext_register", "ext": "demo", "name": "Demo", "views": [
                {"id": "todos", "title": "Todos", "actions": [
                    {"id": "new", "label": "New todo", "keys": "ctrl+shift+n"},
                    {"id": "odd", "label": "Odd", "keys": keys}]}]})
        };
        for key in ["ctrl+q", "ctrl+n", "space", "alt+x", "ctrl+shift+z"] {
            let err = call(&reg, &e, decl(key)).unwrap_err();
            assert_eq!(err.0, ErrorCode::BadKey, "{key}");
            assert!(
                err.1.contains(key) && err.1.contains("view todos"),
                "{}",
                err.1
            );
            assert_eq!(err.0.as_str(), "bad_key");
        }
        for key in KEYS {
            assert!(
                call(&reg, &e, decl(key)).is_ok(),
                "{key} is a key a view may bind"
            );
        }
        let kept = reg.list()["extensions"][0]["views"][0]["actions"].clone();
        assert_eq!(kept[0]["keys"], "ctrl+shift+n");
        // ext_update is checked the same way and leaves the registration as it was.
        let err = call(
            &reg,
            &e,
            json!({"op": "ext_update", "views": [{"id": "todos", "title": "Todos",
                   "actions": [{"id": "x", "label": "X", "keys": "ctrl+o"}]}]}),
        )
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::BadKey);
        assert_eq!(
            reg.list()["extensions"][0]["views"][0]["actions"][0]["id"],
            "new"
        );
        // A key that is not a string is refused too.
        let err = call(
            &reg,
            &e,
            json!({"op": "ext_update", "views": [{"id": "t", "title": "T",
            "actions": [{"id": "x", "label": "X", "keys": 5}]}]}),
        )
        .unwrap_err();
        assert_eq!(err.0, ErrorCode::BadKey);
    }

    #[test]
    fn a_row_action_with_a_key_outside_the_pool_keeps_the_action_and_the_drop_is_logged_once() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        let n = v5(&reg, &e, &ui, json!([]));
        let rows = json!([{"id": "a", "title": "A", "actions": [
            {"id": "open", "label": "Open", "keys": "enter"},
            {"id": "quit", "label": "Quit", "keys": "ctrl+q"},
            {"id": "pg", "label": "Page", "keys": "space"}]},
            {"id": "b", "title": "B", "actions": [{"id": "quit", "label": "Quit", "keys": "ctrl+q"},
                                                  {"id": "up", "label": "Move up", "keys": "ctrl+up"}]}]);
        for _ in 0..2 {
            call(
                &reg,
                &e,
                json!({"op": "ext_view_rows", "view_session": n, "rows": rows}),
            )
            .unwrap();
        }
        let got = ui.events("ext_view_rows")[0]["rows"].clone();
        assert_eq!(
            got[0]["actions"].as_array().unwrap().len(),
            3,
            "the actions stay"
        );
        assert!(
            got[0]["actions"][1].get("keys").is_none()
                && got[0]["actions"][2].get("keys").is_none()
        );
        assert_eq!(got[1]["actions"][1]["keys"], "ctrl+up");
        let inner = reg.inner.lock().unwrap();
        let mut logged: Vec<_> = inner.dropped_keys.iter().cloned().collect();
        logged.sort();
        assert_eq!(
            logged,
            vec![
                ("demo".to_string(), "v".to_string(), "ctrl+q".to_string()),
                ("demo".to_string(), "v".to_string(), "space".to_string())
            ],
            "once per (view, key), however often the rows come"
        );
    }

    #[test]
    fn an_accessory_change_reaches_the_extension_with_its_value() {
        let reg = Registry::new();
        let (e, ui) = (Wire::new(), Wire::new());
        let n = v5(&reg, &e, &ui, json!([]));
        call(
            &reg,
            &ui,
            json!({"op": "ext_run", "ext": "demo", "row_id": "accessory", "action_id": "day",
                               "view_session": n, "value": "2026-11-20", "query": ""}),
        )
        .unwrap();
        call(
            &reg,
            &ui,
            json!({"op": "ext_run", "ext": "demo", "row_id": "accessory", "action_id": "day",
                               "view_session": n, "value": null}),
        )
        .unwrap();
        call(
            &reg,
            &ui,
            json!({"op": "ext_run", "ext": "demo", "row_id": "t1", "action_id": "done"}),
        )
        .unwrap();
        let a = e.events("ext_action");
        assert_eq!(
            (
                a[0]["row_id"].as_str(),
                a[0]["action_id"].as_str(),
                a[0]["value"].as_str(),
                a[0]["query"].as_str()
            ),
            (Some("accessory"), Some("day"), Some("2026-11-20"), Some(""))
        );
        assert_eq!(a[0]["view_session"], n);
        assert!(
            a[1]["value"].is_null() && a[1].as_object().unwrap().contains_key("value"),
            "a cleared date is null"
        );
        assert!(a[2].get("value").is_none(), "a row action carries no value");
    }

    #[test]
    fn a_grid_tile_keeps_a_local_image_and_drops_anything_else() {
        let ok = clean_row(&json!({"id": "a", "title": "A", "image": "/home/u/Pictures/shot.png"}))
            .unwrap()
            .0;
        assert_eq!(ok["image"], "/home/u/Pictures/shot.png");
        for bad in [
            "https://x/y.png",
            "file:///tmp/x.png",
            "pics/x.png",
            "/tmp/../etc/x.png",
        ] {
            let r = clean_row(&json!({"id": "a", "title": "A", "image": bad}))
                .unwrap()
                .0;
            assert!(r.get("image").is_none(), "{bad}");
        }
        let r = clean_row(&json!({"id": "a", "title": "A", "image": 3}))
            .unwrap()
            .0;
        assert!(r.get("image").is_none());
    }
}
