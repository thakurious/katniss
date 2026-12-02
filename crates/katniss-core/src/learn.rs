//! Her learning (D73, `docs/LEARNING.md`): what the person does with her work is written to a ledger of outcomes
//! (`learn_events`), distilled into short visible **lessons** (`lessons`), and the few relevant ones ride on each turn.
//! A lesson is words: it never widens what she may do. Everything here is local, redacted, short, and caused by the person
//! (`origin = person` is the only origin that is written), so text she read from outside can't write a lesson.
//!
//! This module is the rules and the storage; the ops, the turn's block, the signals' hooks and the daily call are the
//! daemon's. Nothing here calls a model.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::redact::redact;

/// At most this many lessons are alive (candidates and active); the least used non-taught ones retire first.
pub const MAX_LESSONS: i64 = 200;
/// Characters in a lesson, and in an event's detail.
pub const MAX_TEXT: usize = 300;
pub const MAX_DETAIL: usize = 500;
/// What a turn carries: at most this many lessons and characters.
pub const CARRY_LINES: usize = 8;
pub const CARRY_CHARS: usize = 2400;
/// A lesson nobody used for this long retires (unless the person taught it).
pub const UNUSED_DAYS: i64 = 60;
/// A lesson retires when, after this many uses, more than three in ten of them were corrected.
pub const RETIRE_MIN_USES: i64 = 10;
/// A local cluster becomes a lesson at this many events over this many distinct days (and at most one against).
pub const CLUSTER_MIN: usize = 3;
pub const CLUSTER_DAYS: usize = 2;
/// Events older than this are dropped (their lessons keep the ids).
pub const KEEP_DAYS: i64 = 90;
/// The daily call is made only when there is this much to learn from.
pub const MIN_EVENTS: usize = 5;
/// At most this many events go into the daily call.
pub const MAX_CALL_EVENTS: usize = 300;

pub const EVENT_KINDS: &[&str] = &[
    "correction",
    "undo",
    "declined",
    "edited",
    "accepted",
    "heard_fix",
    "todo_verdict",
    "jira_fix",
    "suggestion",
    "pattern",
];
pub const KINDS: &[&str] = &[
    "alias",
    "default",
    "style",
    "workflow",
    "example",
    "extraction",
    "arming",
    "code",
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("no lesson #{0}")]
    NotFound(i64),
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
}

type Res<T> = Result<T, Error>;

fn bad<T>(m: impl Into<String>) -> Res<T> {
    Err(Error::Invalid(m.into()))
}

// ---- the ledger ----------------------------------------------------------------------------------------------------

/// One thing that happened. Build it with [`NewEvent::person`].
#[derive(Debug, Clone)]
pub struct NewEvent {
    pub at: i64,
    pub kind: String,
    pub capability: String,
    pub subject: String,
    pub outcome: String,
    pub context: Value,
    pub detail: String,
    pub origin: String,
    pub dedupe: String,
}

impl NewEvent {
    /// An event the person caused. `subject` is an id ("pending:12", "turn:431").
    pub fn person(kind: &str, subject: &str, at: i64) -> Self {
        Self {
            at,
            kind: kind.into(),
            capability: String::new(),
            subject: subject.into(),
            outcome: String::new(),
            context: json!({}),
            detail: String::new(),
            origin: "person".into(),
            dedupe: String::new(),
        }
    }
    pub fn capability(mut self, c: &str) -> Self {
        self.capability = c.into();
        self
    }
    pub fn outcome(mut self, o: &str) -> Self {
        self.outcome = o.into();
        self
    }
    pub fn context(mut self, c: Value) -> Self {
        self.context = c;
        self
    }
    pub fn detail(mut self, d: &str) -> Self {
        self.detail = d.into();
        self
    }
    pub fn dedupe(mut self, d: &str) -> Self {
        self.dedupe = d.into();
        self
    }
}

/// Is this outcome a point against what she did (a correction, an undo, a decline, an edit, a fix)?
pub fn is_negative(kind: &str, outcome: &str) -> bool {
    match kind {
        "correction" | "undo" | "declined" | "edited" | "heard_fix" | "jira_fix" => true,
        "todo_verdict" => matches!(outcome, "dismissed" | "dropped"),
        "suggestion" => outcome == "skipped",
        _ => false,
    }
}

fn is_positive(kind: &str, outcome: &str) -> bool {
    match kind {
        "accepted" => true,
        "todo_verdict" => matches!(outcome, "accepted" | "added"),
        "suggestion" => outcome == "taken",
        _ => false,
    }
}

fn cut(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max {
        t.to_string()
    } else {
        let mut o: String = t.chars().take(max.saturating_sub(1)).collect();
        o.push('…');
        o
    }
}

/// Writes one event. `Ok(None)` when it was already there (the same `dedupe`) or learning is paused for it; `Err` when
/// the event is not something the person did. A negative event that names the turn it was about (`context.turn`) counts
/// against the lessons that turn carried.
pub fn record(conn: &Connection, e: &NewEvent) -> Res<Option<i64>> {
    if e.origin != "person" {
        return bad("only what the person did is learned from");
    }
    if !EVENT_KINDS.contains(&e.kind.as_str()) {
        return bad(format!("unknown event kind {:?}", e.kind));
    }
    if paused_for(conn, &e.capability, &e.context) {
        return Ok(None);
    }
    let dedupe = if e.dedupe.is_empty() {
        format!("{}:{}:{}", e.kind, e.subject, e.outcome)
    } else {
        e.dedupe.clone()
    };
    let context = cut(&e.context.to_string(), MAX_DETAIL);
    let n = conn.execute(
        "INSERT OR IGNORE INTO learn_events(at, kind, capability, subject, outcome, context, detail, origin, dedupe)
         VALUES(?1,?2,?3,?4,?5,?6,?7,'person',?8)",
        params![
            e.at,
            e.kind,
            e.capability,
            cut(&e.subject, 80),
            cut(&redact(&e.outcome).text, 120),
            if serde_json::from_str::<Value>(&context).is_ok() {
                context
            } else {
                "{}".to_string()
            },
            cut(&redact(&e.detail).text, MAX_DETAIL),
            dedupe
        ],
    )?;
    if n == 0 {
        return Ok(None);
    }
    let id = conn.last_insert_rowid();
    if is_negative(&e.kind, &e.outcome) {
        if let Some(turn) = e.context["turn"].as_i64() {
            conn.execute(
                "UPDATE lessons SET corrections_since = corrections_since + 1
                 WHERE id IN (SELECT lesson FROM lesson_uses WHERE turn = ?1)",
                [turn],
            )?;
        }
    }
    Ok(Some(id))
}

/// Pausing: `all`, or one scope (`capability:<op>`, `project:<id>`). Stops observing; what is learned stays.
pub fn paused_scopes(conn: &Connection) -> Vec<String> {
    conn.query_row("SELECT value FROM meta WHERE key='learn.paused'", [], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
    .unwrap_or_default()
}

fn paused_for(conn: &Connection, capability: &str, context: &Value) -> bool {
    let p = paused_scopes(conn);
    if p.is_empty() {
        return false;
    }
    p.iter().any(|s| {
        s == "all"
            || (!capability.is_empty() && *s == format!("capability:{capability}"))
            || context["project"]
                .as_str()
                .is_some_and(|pr| *s == format!("project:{pr}"))
    })
}

pub fn pause(conn: &Connection, scope: &str) -> Res<Vec<String>> {
    let scope = valid_scope(scope.trim())?;
    let mut p = paused_scopes(conn);
    if !p.contains(&scope) {
        p.push(scope);
    }
    set_paused(conn, &p)?;
    Ok(p)
}

/// Resumes one scope, or everything when `scope` is `all` or empty.
pub fn resume(conn: &Connection, scope: &str) -> Res<Vec<String>> {
    let scope = scope.trim();
    let p: Vec<String> = if scope.is_empty() || scope == "all" {
        Vec::new()
    } else {
        paused_scopes(conn)
            .into_iter()
            .filter(|s| s != scope)
            .collect()
    };
    set_paused(conn, &p)?;
    Ok(p)
}

fn set_paused(conn: &Connection, p: &[String]) -> Res<()> {
    if p.is_empty() {
        conn.execute("DELETE FROM meta WHERE key='learn.paused'", [])?;
    } else {
        conn.execute(
            "INSERT INTO meta(key, value) VALUES('learn.paused', ?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [serde_json::to_string(p).unwrap_or_default()],
        )?;
    }
    Ok(())
}

// ---- hooks: what a preview's end tells ----------------------------------------------------------------------------

fn short(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    cut(&redact(&s).text, 80)
}

/// The changed top-level fields between what a preview was and what was sent: `(field, old, new)`.
pub fn diff_fields(original: &Value, now: &Value) -> Vec<(String, String, String)> {
    let (Some(a), Some(b)) = (original.as_object(), now.as_object()) else {
        return Vec::new();
    };
    let mut keys: BTreeSet<&String> = a.keys().collect();
    keys.extend(b.keys());
    let mut out = Vec::new();
    for k in keys {
        if k.starts_with('_') {
            continue;
        }
        match (a.get(k), b.get(k)) {
            (Some(x), Some(y)) if x != y => out.push((k.clone(), short(x), short(y))),
            (None, Some(y)) => out.push((k.clone(), String::new(), short(y))),
            (Some(x), None) => out.push((k.clone(), short(x), String::new())),
            _ => {}
        }
    }
    out
}

/// A preview ended by the person: `sent` (they pressed ↵, maybe after editing) or discarded. Writes `accepted`, `edited`
/// (one event per changed field) or `declined`. Best effort and idempotent: the caller ignores the result.
pub fn on_pending_resolved(conn: &Connection, id: i64, sent: bool, now: i64) -> Res<()> {
    let row: Option<(String, String, String, Option<String>)> = conn
        .query_row(
            "SELECT integration, kind, payload, payload_original FROM pending_actions WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((integration, kind, payload, original)) = row else {
        return Ok(());
    };
    let capability = format!("{integration}:{kind}");
    let subject = format!("pending:{id}");
    if !sent {
        record(
            conn,
            &NewEvent::person("declined", &subject, now)
                .capability(&capability)
                .outcome("discarded"),
        )?;
        return Ok(());
    }
    let changes = match (
        original
            .as_deref()
            .and_then(|o| serde_json::from_str::<Value>(o).ok()),
        serde_json::from_str::<Value>(&payload).ok(),
    ) {
        (Some(o), Some(p)) => diff_fields(&o, &p),
        _ => Vec::new(),
    };
    if changes.is_empty() {
        record(
            conn,
            &NewEvent::person("accepted", &subject, now)
                .capability(&capability)
                .outcome("sent"),
        )?;
    }
    for (field, old, new) in changes {
        record(
            conn,
            &NewEvent::person("edited", &subject, now)
                .capability(&capability)
                .outcome(&format!("{field}={new}"))
                .detail(&format!("{field}: {old} → {new}"))
                .dedupe(&format!("edited:{subject}:{field}")),
        )?;
    }
    Ok(())
}

// ---- lessons -------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Lesson {
    pub id: i64,
    pub kind: String,
    pub text: String,
    pub scope: String,
    pub state: String,
    pub risk: String,
    pub source: String,
    pub evidence: Vec<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_confirmed: Option<i64>,
    pub last_used: Option<i64>,
    pub uses: i64,
    pub corrections_since: i64,
    pub retired_reason: Option<String>,
    pub prior_state: Option<String>,
    pub previous: Option<String>,
    pub payload: Value,
}

impl Lesson {
    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "kind": self.kind, "text": self.text, "scope": self.scope, "state": self.state,
               "risk": self.risk, "source": self.source, "evidence": self.evidence, "uses": self.uses,
               "corrections": self.corrections_since, "created": self.created_at, "updated": self.updated_at,
               "confirmed": self.last_confirmed, "last_used": self.last_used,
               "retired_reason": self.retired_reason, "payload": self.payload})
    }
}

const COLS: &str = "id, kind, text, scope, state, risk, source, evidence, created_at, updated_at, last_confirmed, last_used,
    uses, corrections_since, retired_reason, prior_state, previous, payload";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Lesson> {
    let evidence: String = r.get(7)?;
    let payload: String = r.get(17)?;
    Ok(Lesson {
        id: r.get(0)?,
        kind: r.get(1)?,
        text: r.get(2)?,
        scope: r.get(3)?,
        state: r.get(4)?,
        risk: r.get(5)?,
        source: r.get(6)?,
        evidence: serde_json::from_str(&evidence).unwrap_or_default(),
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
        last_confirmed: r.get(10)?,
        last_used: r.get(11)?,
        uses: r.get(12)?,
        corrections_since: r.get(13)?,
        retired_reason: r.get(14)?,
        prior_state: r.get(15)?,
        previous: r.get(16)?,
        payload: serde_json::from_str(&payload).unwrap_or(json!({})),
    })
}

/// Words that mean acting on someone else or on something outside: a lesson that has one is never low risk.
const OUTWARD: &[&str] = &[
    "send",
    "post",
    "dm",
    "message",
    "mail",
    "email",
    "cc",
    "reply",
    "notify",
    "invite",
    "share",
    "delete",
    "remove",
    "merge",
    "push",
    "deploy",
    "pay",
    "publish",
    "tweet",
    "upload",
    "assign",
    "transition",
    "close",
];

fn words(t: &str) -> Vec<String> {
    t.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// `low`, `medium` or `high` for a lesson of this kind. `hint` (from the daily call) may lower a default, an example or
/// an extraction rule to `low`, never when its words are about acting on someone or something outside.
pub fn risk_of(kind: &str, text: &str, scope: &str, hint: Option<&str>) -> Res<&'static str> {
    Ok(match kind {
        "alias" | "style" => "low",
        "arming" | "code" => "high",
        "workflow" => "medium",
        "default" | "example" | "extraction" => {
            let outward = words(&format!("{text} {scope}"))
                .iter()
                .any(|w| OUTWARD.contains(&w.as_str()));
            if hint == Some("low") && !outward {
                "low"
            } else {
                "medium"
            }
        }
        other => {
            return bad(format!(
                "unknown lesson kind {other:?} (one of {})",
                KINDS.join(", ")
            ))
        }
    })
}

/// `global`, `project:<id>`, `person:<name>` or `capability:<op>`.
pub fn valid_scope(s: &str) -> Res<String> {
    let s = s.trim();
    if s == "global" || s == "all" {
        return Ok(s.to_string());
    }
    for p in ["project:", "person:", "capability:"] {
        if let Some(rest) = s.strip_prefix(p) {
            let rest = rest.trim();
            if !rest.is_empty() && rest.chars().count() <= 60 && !rest.contains('\n') {
                return Ok(format!("{p}{rest}"));
            }
        }
    }
    bad("scope is global, project:<id>, person:<name> or capability:<op>")
}

fn norm(t: &str) -> String {
    words(t).join(" ")
}

fn clean_text(text: &str) -> Res<String> {
    let t = redact(text).text;
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() < 3 {
        return bad("a lesson needs a few words");
    }
    if t.chars().count() > MAX_TEXT {
        return bad(format!("a lesson is at most {MAX_TEXT} characters"));
    }
    Ok(t)
}

fn find_same(conn: &Connection, kind: &str, text: &str, scope: &str) -> Res<Option<Lesson>> {
    let n = norm(text);
    let mut st = conn.prepare(&format!(
        "SELECT {COLS} FROM lessons WHERE kind=?1 AND scope=?2"
    ))?;
    let all = st
        .query_map(params![kind, scope], row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(all.into_iter().find(|l| norm(&l.text) == n))
}

pub fn get(conn: &Connection, id: i64) -> Res<Lesson> {
    conn.query_row(
        &format!("SELECT {COLS} FROM lessons WHERE id=?1"),
        [id],
        row,
    )
    .optional()?
    .ok_or(Error::NotFound(id))
}

fn alive(conn: &Connection) -> Res<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM lessons WHERE state IN ('candidate','active')",
        [],
        |r| r.get(0),
    )?)
}

/// Makes room for one more: retires the least used lesson the person didn't teach. `Err` when everything is taught.
fn make_room(conn: &Connection, now: i64) -> Res<()> {
    while alive(conn)? >= MAX_LESSONS {
        let victim: Option<i64> = conn
            .query_row(
                "SELECT id FROM lessons WHERE state IN ('candidate','active') AND source != 'taught'
                 ORDER BY (state='candidate') DESC, uses ASC, COALESCE(last_used, created_at) ASC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match victim {
            Some(id) => {
                retire(conn, id, "made room for a newer one", now)?;
            }
            None => {
                return bad(format!(
                    "{MAX_LESSONS} lessons, all of them taught: forget one first"
                ))
            }
        }
    }
    Ok(())
}

/// The person said it ("always …", "from now on …"): a lesson at once. Returns it and whether it is new (a same-worded
/// lesson is not made twice; a retired one comes back).
pub fn teach(
    conn: &Connection,
    kind: &str,
    text: &str,
    scope: &str,
    now: i64,
) -> Res<(Lesson, bool)> {
    let risk = risk_of(kind, text, scope, Some("low"))?;
    if risk == "high" {
        return bad(
            "that changes what she may do on her own: it is a suggestion the person turns on where it lives \
             (a routine's card, or the self-change path), not something she learns by being told",
        );
    }
    if kind == "workflow" {
        return bad("a way of doing a job is a skill: use skill_save");
    }
    let text = clean_text(text)?;
    let scope = valid_scope(scope)?;
    if let Some(l) = find_same(conn, kind, &text, &scope)? {
        if l.state == "active" {
            return Ok((l, false));
        }
        conn.execute(
            "UPDATE lessons SET state='active', source='taught', retired_reason=NULL, updated_at=?2, last_confirmed=?2 WHERE id=?1",
            params![l.id, now],
        )?;
        return Ok((get(conn, l.id)?, false));
    }
    make_room(conn, now)?;
    conn.execute(
        "INSERT INTO lessons(kind, text, scope, state, risk, source, created_at, updated_at, last_confirmed)
         VALUES(?1,?2,?3,'active',?4,'taught',?5,?5,?5)",
        params![kind, text, scope, risk, now],
    )?;
    Ok((get(conn, conn.last_insert_rowid())?, true))
}

/// What the local counting or the daily call proposes.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub kind: String,
    pub text: String,
    pub scope: String,
    pub evidence: Vec<i64>,
    pub source: String,
    pub risk_hint: Option<String>,
    pub payload: Value,
    /// A lesson this one replaces (retired when this is stored; never a taught one).
    pub replaces: Option<i64>,
}

/// Stores a proposed lesson by its risk: low is active at once, medium and high wait for the person. Never makes a lesson
/// twice (any state, a retired one included: what the person forgot is not brought back).
pub fn propose(conn: &Connection, c: &Candidate, now: i64) -> Res<Option<Lesson>> {
    let text = clean_text(&c.text)?;
    let scope = valid_scope(&c.scope)?;
    let risk = risk_of(&c.kind, &text, &scope, c.risk_hint.as_deref())?;
    if c.source != "observed" && c.source != "consolidated" {
        return bad("a proposal is observed or consolidated");
    }
    if find_same(conn, &c.kind, &text, &scope)?.is_some() {
        return Ok(None);
    }
    make_room(conn, now)?;
    let state = if risk == "low" { "active" } else { "candidate" };
    conn.execute(
        "INSERT INTO lessons(kind, text, scope, state, risk, source, evidence, created_at, updated_at, payload)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8,?9)",
        params![
            c.kind,
            text,
            scope,
            state,
            risk,
            c.source,
            serde_json::to_string(&c.evidence).unwrap_or_else(|_| "[]".into()),
            now,
            c.payload.to_string()
        ],
    )?;
    let id = conn.last_insert_rowid();
    if let Some(old) = c.replaces {
        if let Ok(o) = get(conn, old) {
            if o.source != "taught" && o.state != "retired" {
                retire(conn, old, "replaced by a newer lesson", now)?;
            }
        }
    }
    Ok(Some(get(conn, id)?))
}

/// The person's yes to a candidate. High-risk ones are not turned on here.
pub fn keep(conn: &Connection, id: i64, now: i64) -> Res<Lesson> {
    let l = get(conn, id)?;
    match l.kind.as_str() {
        "arming" => {
            return bad(
                "turning a standing approval on is done on its routine's card; this stays a suggestion until then",
            )
        }
        "code" => return bad("a change to her own code goes through the self-change path, with the person's yes"),
        _ => {}
    }
    if l.state == "retired" {
        return bad("that one was forgotten; teach it again if you want it back");
    }
    conn.execute(
        "UPDATE lessons SET state='active', last_confirmed=?2, updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    get(conn, id)
}

/// Changes a lesson's words (the old ones are kept for one undo).
pub fn edit(conn: &Connection, id: i64, text: &str, now: i64) -> Res<Lesson> {
    let l = get(conn, id)?;
    let text = clean_text(text)?;
    if text == l.text {
        return Ok(l);
    }
    conn.execute(
        "UPDATE lessons SET text=?2, previous=?3, updated_at=?4 WHERE id=?1",
        params![id, text, l.text, now],
    )?;
    get(conn, id)
}

pub fn retire(conn: &Connection, id: i64, reason: &str, now: i64) -> Res<Lesson> {
    let l = get(conn, id)?;
    if l.state == "retired" {
        return Ok(l);
    }
    conn.execute(
        "UPDATE lessons SET state='retired', prior_state=?2, retired_reason=?3, updated_at=?4 WHERE id=?1",
        params![id, l.state, cut(reason, 120), now],
    )?;
    get(conn, id)
}

/// Undoes a forget: back to the state it had.
pub fn restore(conn: &Connection, id: i64, now: i64) -> Res<Lesson> {
    let l = get(conn, id)?;
    if l.state != "retired" {
        return Ok(l);
    }
    conn.execute(
        "UPDATE lessons SET state=COALESCE(prior_state,'candidate'), retired_reason=NULL, prior_state=NULL, updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    get(conn, id)
}

/// The lessons, newest first, candidates before the rest. `state` `all` or one state; `query` filters by words.
pub fn list(conn: &Connection, state: &str, query: Option<&str>) -> Res<Vec<Lesson>> {
    let sql = match state {
        "all" | "" => format!("SELECT {COLS} FROM lessons"),
        "candidate" | "active" | "retired" => {
            format!("SELECT {COLS} FROM lessons WHERE state='{state}'")
        }
        other => {
            return bad(format!(
                "state is all, candidate, active or retired, not {other:?}"
            ))
        }
    };
    let mut st = conn.prepare(&format!(
        "{sql} ORDER BY (state='candidate') DESC, (state='active') DESC, updated_at DESC, id DESC"
    ))?;
    let mut all = st.query_map([], row)?.collect::<Result<Vec<_>, _>>()?;
    if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
        let qw = words(q);
        all.retain(|l| {
            let hay = format!("{} {} {}", l.text, l.scope, l.kind).to_lowercase();
            qw.iter().all(|w| hay.contains(w.as_str()))
        });
    }
    Ok(all)
}

/// A lesson by number, or by its words when only one matches.
pub fn find(conn: &Connection, q: &str) -> Res<Lesson> {
    let q = q.trim().trim_start_matches('#');
    if let Ok(id) = q.parse::<i64>() {
        return get(conn, id);
    }
    let hits = list(conn, "all", Some(q))?;
    match hits.len() {
        0 => bad(format!("no lesson about {q:?}")),
        1 => Ok(hits.into_iter().next().unwrap()),
        n => bad(format!("{n} lessons match {q:?}; say which (by number)")),
    }
}

// ---- on the turn ---------------------------------------------------------------------------------------------------

const STOP: &[&str] = &[
    "the", "and", "for", "that", "with", "this", "from", "have", "has", "was", "are", "you",
    "your", "not", "but", "can", "all", "when", "what", "then", "them", "they", "will", "would",
    "should", "could", "about", "into", "just", "like", "get", "got", "make", "please", "now",
    "use", "using", "usually", "always", "never",
];

fn tokens(t: &str) -> BTreeSet<String> {
    words(t)
        .into_iter()
        .filter(|w| w.chars().count() >= 3 && !STOP.contains(&w.as_str()))
        .collect()
}

/// The active lessons that bear on this request, best first: the words they share with it, a scope the request names,
/// and a little for being used before. A couple of standing global ones (style, defaults) ride along when they matter
/// to nothing in particular. Never arming, code or workflow lessons (they are not read as rules).
pub fn relevant(conn: &Connection, request: &str, limit: usize) -> Res<Vec<Lesson>> {
    let q = tokens(request);
    let mut scored: Vec<(f64, Lesson)> = Vec::new();
    for l in list(conn, "active", None)? {
        if matches!(l.kind.as_str(), "arming" | "code" | "workflow") {
            continue;
        }
        let lt = tokens(&format!(
            "{} {}",
            l.text,
            l.scope.split_once(':').map_or("", |x| x.1)
        ));
        let overlap = q.intersection(&lt).count() as f64;
        let scope_hit = l
            .scope
            .split_once(':')
            .is_some_and(|(_, v)| !v.is_empty() && tokens(v).iter().any(|t| q.contains(t)));
        let score =
            overlap * 2.0 + if scope_hit { 3.0 } else { 0.0 } + (l.uses.min(10) as f64) * 0.05;
        if overlap > 0.0 || scope_hit {
            scored.push((score, l));
        } else if l.scope == "global" && matches!(l.kind.as_str(), "style" | "default") {
            scored.push((0.01 + (l.uses.min(10) as f64) * 0.001, l));
        }
    }
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.1.id.cmp(&a.1.id))
    });
    let (matched, standing): (Vec<_>, Vec<_>) = scored.into_iter().partition(|(s, _)| *s >= 1.0);
    let mut out: Vec<Lesson> = matched.into_iter().map(|x| x.1).collect();
    out.extend(standing.into_iter().map(|x| x.1).take(2));
    out.truncate(limit);
    Ok(out)
}

/// The block a turn carries: what she learned that bears on the request. Empty when nothing does.
pub fn render(lessons: &[Lesson]) -> String {
    if lessons.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "What you have learned about how the person works (apply what bears on this request; the person can change or remove any):\n",
    );
    let head = out.chars().count();
    for l in lessons.iter().take(CARRY_LINES) {
        let line = if l.scope == "global" {
            format!("- {} (#{})\n", l.text, l.id)
        } else {
            format!("- {} [{}] (#{})\n", l.text, l.scope, l.id)
        };
        if out.chars().count() + line.chars().count() - head > CARRY_CHARS {
            break;
        }
        out.push_str(&line);
    }
    out
}

/// Which lessons rode on a turn (what `why` answers, and what a later correction is counted against).
pub fn record_uses(conn: &Connection, turn: i64, lessons: &[Lesson], now: i64) -> Res<()> {
    for l in lessons {
        let n = conn.execute(
            "INSERT OR IGNORE INTO lesson_uses(turn, lesson, at) VALUES(?1,?2,?3)",
            params![turn, l.id, now],
        )?;
        if n > 0 {
            conn.execute(
                "UPDATE lessons SET uses = uses + 1, last_used = ?2 WHERE id = ?1",
                params![l.id, now],
            )?;
        }
    }
    Ok(())
}

/// The lessons a turn carried.
pub fn why(conn: &Connection, turn: i64) -> Res<Vec<Lesson>> {
    let mut st = conn.prepare(&format!(
        "SELECT {COLS} FROM lessons WHERE id IN (SELECT lesson FROM lesson_uses WHERE turn=?1) ORDER BY id"
    ))?;
    let out = st.query_map([turn], row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(out)
}

// ---- distilling and reviewing --------------------------------------------------------------------------------------

/// (capability, field) → outcome → (event id, at).
type Edits = BTreeMap<(String, String), BTreeMap<String, Vec<(i64, i64)>>>;

fn day_of(at: i64) -> i64 {
    // The person's day starts at 04:00 local, but a UTC day is enough to tell "two different days" apart.
    at.div_euclid(86_400)
}

/// Counts the ledger and makes the lessons it proves, without a model: a mishearing corrected three times over two days
/// is an alias; the same field set the same way in three edits of one kind of preview, with at most one edit against, is a
/// default. Safe to run again: a lesson that exists in any state is not made twice.
pub fn distill(conn: &Connection, now: i64) -> Res<Vec<Lesson>> {
    let mut made = Vec::new();
    let mut st = conn.prepare(
        "SELECT id, at, kind, capability, outcome FROM learn_events WHERE kind IN ('heard_fix','edited') ORDER BY id",
    )?;
    let evs = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(st);
    // heard_fix: outcome "heard->meant".
    let mut fixes: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    // edited: per (capability, field) the outcomes.
    let mut edits: Edits = BTreeMap::new();
    for (id, at, kind, cap, outcome) in evs {
        if kind == "heard_fix" {
            fixes.entry(outcome).or_default().push((id, at));
        } else if let Some((field, _)) = outcome.split_once('=') {
            edits
                .entry((cap, field.to_string()))
                .or_default()
                .entry(outcome)
                .or_default()
                .push((id, at));
        }
    }
    let days = |v: &[(i64, i64)]| v.iter().map(|x| day_of(x.1)).collect::<BTreeSet<_>>().len();
    for (outcome, v) in fixes {
        if v.len() < CLUSTER_MIN || days(&v) < CLUSTER_DAYS {
            continue;
        }
        let Some((heard, meant)) = outcome.split_once("->") else {
            continue;
        };
        let c = Candidate {
            kind: "alias".into(),
            text: format!(
                "When you hear \"{}\", the person means \"{}\".",
                heard.trim(),
                meant.trim()
            ),
            scope: "global".into(),
            evidence: v.iter().map(|x| x.0).collect(),
            source: "observed".into(),
            risk_hint: None,
            payload: json!({}),
            replaces: None,
        };
        made.extend(propose(conn, &c, now)?);
    }
    for ((cap, field), by_value) in edits {
        let total: usize = by_value.values().map(Vec::len).sum();
        let Some((top_outcome, top)) = by_value.iter().max_by_key(|(_, v)| v.len()) else {
            continue;
        };
        if top.len() < CLUSTER_MIN || days(top) < CLUSTER_DAYS || total - top.len() > 1 {
            continue;
        }
        let value = top_outcome.split_once('=').map_or("", |x| x.1);
        let c = Candidate {
            kind: "default".into(),
            text: format!(
                "When you prepare a {cap}, the person usually sets {field} to \"{value}\": start from that."
            ),
            scope: format!("capability:{cap}"),
            evidence: top.iter().map(|x| x.0).collect(),
            source: "observed".into(),
            risk_hint: Some("low".into()),
            payload: json!({}),
            replaces: None,
        };
        made.extend(propose(conn, &c, now)?);
    }
    Ok(made)
}

/// Retires what stopped earning its place: observed or consolidated lessons nobody used for 60 days, or corrected on more
/// than three in ten uses after ten. What the person taught is never retired by counting.
pub fn review(conn: &Connection, now: i64) -> Res<Vec<(i64, String)>> {
    let mut out = Vec::new();
    for l in list(conn, "active", None)? {
        if l.source == "taught" {
            continue;
        }
        let idle = now
            - l.last_used
                .unwrap_or(l.created_at.max(l.last_confirmed.unwrap_or(0)));
        let reason = if idle > UNUSED_DAYS * 86_400 {
            Some("not used for 60 days")
        } else if l.uses >= RETIRE_MIN_USES && l.corrections_since * 10 > l.uses * 3 {
            Some("corrected too often")
        } else {
            None
        };
        if let Some(r) = reason {
            retire(conn, l.id, r, now)?;
            out.push((l.id, r.to_string()));
        }
    }
    Ok(out)
}

/// Drops events older than [`KEEP_DAYS`] (a lesson keeps its evidence ids; the rows are gone).
pub fn prune_events(conn: &Connection, now: i64) -> Res<usize> {
    Ok(conn.execute(
        "DELETE FROM learn_events WHERE at < ?1",
        [now - KEEP_DAYS * 86_400],
    )?)
}

// ---- measuring -----------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Rate {
    pub capability: String,
    pub positive: i64,
    pub negative: i64,
    pub by_kind: BTreeMap<String, i64>,
}

impl Rate {
    /// Negative outcomes over all outcomes (0 when there are none).
    pub fn rate(&self) -> f64 {
        let t = self.positive + self.negative;
        if t == 0 {
            0.0
        } else {
            self.negative as f64 / t as f64
        }
    }
    pub fn to_json(&self) -> Value {
        json!({"capability": if self.capability.is_empty() { "(general)" } else { &self.capability },
               "positive": self.positive, "negative": self.negative, "rate": (self.rate() * 1000.0).round() / 1000.0,
               "by_kind": self.by_kind})
    }
}

/// The correction rate per capability since `since` (Unix seconds): how often what she did was undone, declined,
/// edited or corrected, out of everything that ended. `pattern` events are not outcomes.
pub fn correction_rate(conn: &Connection, since: i64) -> Res<Vec<Rate>> {
    let mut st = conn.prepare(
        "SELECT capability, kind, outcome, COUNT(*) FROM learn_events WHERE at >= ?1 AND kind != 'pattern'
         GROUP BY capability, kind, outcome",
    )?;
    let rows = st
        .query_map([since], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut by: BTreeMap<String, Rate> = BTreeMap::new();
    for (cap, kind, outcome, n) in rows {
        let e = by.entry(cap.clone()).or_insert_with(|| Rate {
            capability: cap,
            positive: 0,
            negative: 0,
            by_kind: BTreeMap::new(),
        });
        *e.by_kind.entry(kind.clone()).or_default() += n;
        if is_negative(&kind, &outcome) {
            e.negative += n;
        } else if is_positive(&kind, &outcome) {
            e.positive += n;
        }
    }
    let mut v: Vec<Rate> = by.into_values().collect();
    v.sort_by(|a, b| {
        (b.positive + b.negative)
            .cmp(&(a.positive + a.negative))
            .then(a.capability.cmp(&b.capability))
    });
    Ok(v)
}

/// Everything `learn status` says.
pub fn status(conn: &Connection, since: i64) -> Res<Value> {
    let mut events = serde_json::Map::new();
    let mut st =
        conn.prepare("SELECT kind, COUNT(*) FROM learn_events GROUP BY kind ORDER BY kind")?;
    for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (k, n) = r?;
        events.insert(k, json!(n));
    }
    let mut lessons = serde_json::Map::new();
    let mut st = conn.prepare("SELECT state, COUNT(*) FROM lessons GROUP BY state")?;
    for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
        let (k, n) = r?;
        lessons.insert(k, json!(n));
    }
    let last_run: Option<(String, i64, i64, Option<String>)> = conn
        .query_row(
            "SELECT day, calls, candidates, error FROM learn_runs ORDER BY day DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    Ok(json!({
        "events": events,
        "lessons": lessons,
        "paused": paused_scopes(conn),
        "rates": correction_rate(conn, since)?.iter().map(Rate::to_json).collect::<Vec<_>>(),
        "last_consolidation": last_run.map(|(day, calls, candidates, error)|
            json!({"day": day, "calls": calls, "candidates": candidates, "error": error})),
    }))
}

// ---- the daily call ------------------------------------------------------------------------------------------------

/// What the daily call is told. It names no product: she reads it as her own reflection.
pub const CONSOLIDATION_PROMPT: &str = "You are looking back over what happened in the person's recent work with you, to learn \
how they like things done. Below are the lessons you already have and the outcomes since: corrections, undone or declined \
or edited drafts, mishearings fixed, suggestions taken or skipped. Propose a few new lessons that the evidence supports, \
and changes to existing ones. Rules: a lesson is one short sentence the person would agree with if they read it; it is about \
how they work or what they prefer, never about a secret, a third person's private content, or anything you only read; every \
lesson cites the ids of the outcomes that prove it (at least two, from different days when you can); prefer nothing over a \
guess; never propose something that gives you more permission (that is for the person to turn on). Kinds: alias (a name or \
term heard wrong), style (how you write for someone or somewhere), default (what to do when not told), example (a request and \
the right decision), extraction (what counts as a todo or a decision), workflow (a repeated job: also give name, description \
and steps), arming (a draft the person always sends unchanged: give the capability), code (a change to your own behaviour). \
Scope is global, project:<id>, person:<name> or capability:<op>. Answer with only a JSON array, at most six items, each \
{\"kind\": \"…\", \"text\": \"…\", \"scope\": \"…\", \"evidence\": [ids], \"risk\": \"low\"|\"medium\" (only for default, \
example, extraction; low only if acting on it contacts no one and changes nothing outside), \"replaces\": id or null, \
\"name\"/\"description\"/\"steps\" for a workflow, \"capability\" for arming}. An empty array is a good answer.";

/// Claims today's one call. `false` when it was already made (a skipped or failed day is not made up).
pub fn claim_run(conn: &Connection, day: &str, now: i64) -> Res<bool> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO learn_runs(day, at, calls) VALUES(?1, ?2, 1)",
        params![day, now],
    )?;
    Ok(n > 0)
}

pub fn finish_run(conn: &Connection, day: &str, candidates: usize, error: Option<&str>) -> Res<()> {
    conn.execute(
        "UPDATE learn_runs SET candidates=?2, error=?3 WHERE day=?1",
        params![day, candidates as i64, error.map(|e| cut(e, 200))],
    )?;
    Ok(())
}

/// Whether a day has been claimed already.
pub fn run_claimed(conn: &Connection, day: &str) -> bool {
    conn.query_row("SELECT 1 FROM learn_runs WHERE day=?1", [day], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some()
}

/// The text of the daily call, or `None` when there is too little to learn from (then no call is made and none is
/// counted). Redacted; `pattern` events go in only as counts.
pub fn consolidation_input(conn: &Connection, since: i64) -> Res<Option<String>> {
    let mut st = conn.prepare(
        "SELECT id, at, kind, capability, outcome, detail FROM learn_events
         WHERE at >= ?1 AND origin='person' AND kind != 'pattern' ORDER BY id DESC LIMIT ?2",
    )?;
    let evs = st
        .query_map(params![since, MAX_CALL_EVENTS as i64], |r| {
            Ok(json!({"id": r.get::<_, i64>(0)?, "day": day_of(r.get::<_, i64>(1)?), "kind": r.get::<_, String>(2)?,
                      "capability": r.get::<_, String>(3)?, "outcome": r.get::<_, String>(4)?,
                      "detail": cut(&r.get::<_, String>(5)?, 200)}))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if evs.len() < MIN_EVENTS {
        return Ok(None);
    }
    let mut pat = conn.prepare(
        "SELECT capability, outcome, COUNT(*) FROM learn_events WHERE at >= ?1 AND kind = 'pattern'
         GROUP BY capability, outcome ORDER BY COUNT(*) DESC LIMIT 20",
    )?;
    let patterns = pat
        .query_map([since], |r| {
            Ok(json!({"capability": r.get::<_, String>(0)?, "outcome": r.get::<_, String>(1)?, "times": r.get::<_, i64>(2)?}))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let lessons: Vec<Value> = list(conn, "all", None)?
        .into_iter()
        .filter(|l| l.state != "retired")
        .map(|l| json!({"id": l.id, "kind": l.kind, "scope": l.scope, "state": l.state, "text": l.text}))
        .collect();
    let body = json!({"lessons": lessons, "outcomes": evs, "patterns": patterns});
    Ok(Some(
        redact(&serde_json::to_string_pretty(&body).unwrap_or_default()).text,
    ))
}

/// Reads the model's answer: the JSON array in it, each item checked. An item is dropped (and counted) when its kind,
/// text or scope is not valid, or when it cites an outcome that doesn't exist or isn't the person's, or cites none.
pub fn parse_candidates(conn: &Connection, raw: &str) -> Res<(Vec<Candidate>, usize)> {
    let (Some(a), Some(b)) = (raw.find('['), raw.rfind(']')) else {
        return bad("no list in the answer");
    };
    if b < a {
        return bad("no list in the answer");
    }
    let items: Vec<Value> = serde_json::from_str(&raw[a..=b])
        .map_err(|e| Error::Invalid(format!("the answer is not a JSON list: {e}")))?;
    let mut out = Vec::new();
    let mut dropped = 0;
    for it in items.into_iter().take(6) {
        let kind = it["kind"].as_str().unwrap_or("").to_string();
        let text = it["text"].as_str().unwrap_or("").to_string();
        let scope = it["scope"].as_str().unwrap_or("global").to_string();
        let evidence: Vec<i64> = it["evidence"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let proven = !evidence.is_empty()
            && evidence.len() <= 20
            && evidence.iter().all(|id| {
                conn.query_row(
                "SELECT 1 FROM learn_events WHERE id=?1 AND origin='person' AND kind != 'pattern'",
                [id],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
            });
        let payload = match kind.as_str() {
            "workflow" => {
                json!({"name": it["name"], "description": it["description"], "steps": it["steps"]})
            }
            "arming" => json!({"capability": it["capability"]}),
            _ => json!({}),
        };
        let workflow_ok = kind != "workflow"
            || ["name", "description", "steps"]
                .iter()
                .all(|k| it[*k].as_str().is_some_and(|s| !s.trim().is_empty()));
        let ok = proven
            && workflow_ok
            && KINDS.contains(&kind.as_str())
            && clean_text(&text).is_ok()
            && valid_scope(&scope).is_ok();
        if !ok {
            dropped += 1;
            continue;
        }
        out.push(Candidate {
            kind,
            text,
            scope,
            evidence,
            source: "consolidated".into(),
            risk_hint: it["risk"].as_str().map(String::from),
            payload,
            replaces: it["replaces"].as_i64(),
        });
    }
    Ok((out, dropped))
}

/// Stores the checked candidates. Returns the lessons that were made.
pub fn apply_candidates(conn: &Connection, cands: &[Candidate], now: i64) -> Res<Vec<Lesson>> {
    let mut out = Vec::new();
    for c in cands {
        out.extend(propose(conn, c, now)?);
    }
    Ok(out)
}

// ---- for the daemon ------------------------------------------------------------------------------------------------

/// Gives a claimed day back: the call was never made (the account was waiting, the machine went to sleep), so the day is
/// not spent. A day whose call was made (or failed) is never given back.
pub fn release_run(conn: &Connection, day: &str) -> Res<()> {
    conn.execute(
        "DELETE FROM learn_runs WHERE day=?1 AND candidates=0 AND error IS NULL",
        [day],
    )?;
    Ok(())
}

/// When the last consolidation was claimed (Unix seconds).
pub fn last_run_at(conn: &Connection) -> Option<i64> {
    conn.query_row("SELECT MAX(at) FROM learn_runs", [], |r| {
        r.get::<_, Option<i64>>(0)
    })
    .ok()
    .flatten()
}

/// The ledger rows with these ids, as the Settings view and `show` read them (redacted words only).
pub fn events_by_ids(conn: &Connection, ids: &[i64]) -> Res<Vec<Value>> {
    let mut out = Vec::new();
    for id in ids.iter().take(20) {
        let row = conn
            .query_row(
                "SELECT id, at, kind, capability, outcome, detail FROM learn_events WHERE id=?1",
                [id],
                |r| {
                    Ok(json!({"id": r.get::<_, i64>(0)?, "at": r.get::<_, i64>(1)?, "kind": r.get::<_, String>(2)?,
                              "capability": r.get::<_, String>(3)?, "outcome": r.get::<_, String>(4)?,
                              "detail": r.get::<_, String>(5)?}))
                },
            )
            .optional()?;
        out.extend(row);
    }
    Ok(out)
}

/// The most recent turns that carried lessons, newest first: `(turn, lessons)`.
pub fn recent_uses(conn: &Connection, turns: usize) -> Res<Vec<(i64, Vec<Lesson>)>> {
    let mut st = conn.prepare(
        "SELECT turn FROM lesson_uses GROUP BY turn ORDER BY MAX(at) DESC, turn DESC LIMIT ?1",
    )?;
    let ids = st
        .query_map([turns as i64], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ids.into_iter().map(|t| Ok((t, why(conn, t)?))).collect()
}

// ---- tests ---------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    const T0: i64 = 1_790_000_000;

    fn db() -> Connection {
        crate::db::open_in_memory().unwrap()
    }

    fn ev(kind: &str, subject: &str, at: i64) -> NewEvent {
        NewEvent::person(kind, subject, at)
    }

    #[test]
    fn an_event_is_written_once_redacted_and_only_if_the_person_caused_it() {
        let c = db();
        let e = ev("declined", "pending:1", T0)
            .capability("slack:post")
            .outcome("discarded")
            .detail("sent with xoxb-123456789012-abcdefghijklmnop to #general");
        assert!(record(&c, &e).unwrap().is_some());
        assert!(
            record(&c, &e).unwrap().is_none(),
            "the same event twice writes nothing"
        );
        let d: String = c
            .query_row("SELECT detail FROM learn_events", [], |r| r.get(0))
            .unwrap();
        assert!(!d.contains("xoxb-"), "{d}");
        let mut outside = ev("correction", "turn:1", T0);
        outside.origin = "slack".into();
        assert!(
            record(&c, &outside).is_err(),
            "text she read can't write a lesson"
        );
        assert!(record(&c, &ev("nonsense", "x", T0)).is_err());
    }

    #[test]
    fn pausing_stops_observing_for_everything_or_one_scope() {
        let c = db();
        pause(&c, "capability:jira:create").unwrap();
        let e = ev("declined", "pending:2", T0)
            .capability("jira:create")
            .outcome("discarded");
        assert!(record(&c, &e).unwrap().is_none());
        assert!(record(
            &c,
            &ev("declined", "pending:3", T0)
                .capability("slack:post")
                .outcome("discarded")
        )
        .unwrap()
        .is_some());
        pause(&c, "all").unwrap();
        assert!(record(&c, &ev("undo", "turn:9", T0)).unwrap().is_none());
        resume(&c, "all").unwrap();
        assert!(record(&c, &ev("undo", "turn:9", T0)).unwrap().is_some());
        assert!(pause(&c, "nonsense").is_err());
    }

    fn pending(c: &Connection, id: i64, original: Option<&str>, payload: &str) {
        c.execute(
            "INSERT INTO pending_actions(id, integration, kind, title, preview, payload, payload_original, created_at)
             VALUES(?1,'jira','create','t','p',?2,?3,?4)",
            params![id, payload, original, T0],
        )
        .unwrap();
    }

    #[test]
    fn a_preview_sent_as_it_was_is_accepted_edited_fields_are_edits_and_discarded_is_declined() {
        let c = db();
        pending(&c, 1, None, r#"{"summary":"a","priority":"High"}"#);
        on_pending_resolved(&c, 1, true, T0).unwrap();
        pending(
            &c,
            2,
            Some(r#"{"summary":"a","priority":"High"}"#),
            r#"{"summary":"a","priority":"Low","points":3}"#,
        );
        on_pending_resolved(&c, 2, true, T0).unwrap();
        on_pending_resolved(&c, 2, true, T0).unwrap();
        pending(&c, 3, None, r#"{"summary":"a"}"#);
        on_pending_resolved(&c, 3, false, T0).unwrap();
        let kinds: Vec<(String, String)> = c
            .prepare("SELECT kind, outcome FROM learn_events ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            kinds,
            vec![
                ("accepted".into(), "sent".into()),
                ("edited".into(), "points=3".into()),
                ("edited".into(), "priority=Low".into()),
                ("declined".into(), "discarded".into()),
            ],
            "twice resolved writes once"
        );
        let r = correction_rate(&c, 0).unwrap();
        assert_eq!(r[0].capability, "jira:create");
        assert_eq!((r[0].positive, r[0].negative), (1, 3));
    }

    #[test]
    fn a_lesson_is_taught_active_edited_forgotten_and_brought_back_each_step_undoable() {
        let c = db();
        let (l, new) = teach(
            &c,
            "default",
            "New Jira tickets go to the backlog.",
            "global",
            T0,
        )
        .unwrap();
        assert!(new && l.state == "active" && l.source == "taught");
        let (again, new) = teach(
            &c,
            "default",
            "new jira tickets go to the backlog",
            "global",
            T0,
        )
        .unwrap();
        assert!(!new && again.id == l.id, "the same words are one lesson");
        let e = edit(
            &c,
            l.id,
            "New Jira tickets go to the backlog with 3 points.",
            T0 + 1,
        )
        .unwrap();
        assert_eq!(
            e.previous.as_deref(),
            Some("New Jira tickets go to the backlog.")
        );
        let f = retire(&c, l.id, "the person forgot it", T0 + 2).unwrap();
        assert_eq!(
            (f.state.as_str(), f.prior_state.as_deref()),
            ("retired", Some("active"))
        );
        assert_eq!(restore(&c, l.id, T0 + 3).unwrap().state, "active");
        assert!(
            teach(&c, "arming", "send this unchanged", "global", T0).is_err(),
            "autonomy isn't taught"
        );
        assert!(
            teach(&c, "workflow", "cut a release", "global", T0).is_err(),
            "a workflow is a skill"
        );
        assert!(teach(&c, "default", "ab", "global", T0).is_err());
        assert!(teach(&c, "default", "ok then", "nowhere", T0).is_err());
        let secret = teach(
            &c,
            "style",
            "Sign off with token xoxb-123456789012-abcdefghijklmnop",
            "global",
            T0,
        )
        .unwrap()
        .0;
        assert!(!secret.text.contains("xoxb-"));
    }

    fn cand(kind: &str, text: &str, hint: Option<&str>) -> Candidate {
        Candidate {
            kind: kind.into(),
            text: text.into(),
            scope: "global".into(),
            evidence: vec![],
            source: "consolidated".into(),
            risk_hint: hint.map(String::from),
            payload: json!({}),
            replaces: None,
        }
    }

    #[test]
    fn risk_decides_what_goes_live_low_at_once_medium_waits_high_is_only_a_proposal() {
        let c = db();
        let a = propose(&c, &cand("alias", "\"Sagar\" means \"Sasha\".", None), T0)
            .unwrap()
            .unwrap();
        assert_eq!((a.risk.as_str(), a.state.as_str()), ("low", "active"));
        let d = propose(
            &c,
            &cand("default", "Estimate new tickets at 3 points.", Some("low")),
            T0,
        )
        .unwrap()
        .unwrap();
        assert_eq!((d.risk.as_str(), d.state.as_str()), ("low", "active"));
        let o = propose(
            &c,
            &cand(
                "default",
                "Post the standup summary to the channel.",
                Some("low"),
            ),
            T0,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            (o.risk.as_str(), o.state.as_str()),
            ("medium", "candidate"),
            "acting outward is never low"
        );
        let ar = propose(
            &c,
            &cand("arming", "Jira worklogs go out unchanged.", None),
            T0,
        )
        .unwrap()
        .unwrap();
        assert_eq!((ar.risk.as_str(), ar.state.as_str()), ("high", "candidate"));
        assert!(
            keep(&c, ar.id, T0).is_err(),
            "a standing approval is turned on where it lives"
        );
        assert_eq!(keep(&c, o.id, T0 + 1).unwrap().state, "active");
        assert!(
            propose(&c, &cand("alias", "\"sagar\" means \"sasha\"", None), T0)
                .unwrap()
                .is_none(),
            "never twice"
        );
        retire(&c, a.id, "forgotten", T0).unwrap();
        assert!(
            propose(&c, &cand("alias", "\"Sagar\" means \"Sasha\".", None), T0)
                .unwrap()
                .is_none(),
            "a forgotten lesson doesn't come back"
        );
    }

    #[test]
    fn three_edits_over_two_days_make_a_default_and_three_mishearings_make_an_alias_and_it_is_idempotent(
    ) {
        let c = db();
        for (i, day) in [0, 0, 1].iter().enumerate() {
            let at = T0 + day * DAY + i as i64;
            record(
                &c,
                &ev("edited", &format!("pending:{i}"), at)
                    .capability("jira:create")
                    .outcome("points=3")
                    .dedupe(&format!("e{i}")),
            )
            .unwrap();
            record(
                &c,
                &ev("heard_fix", &format!("turn:{i}"), at).outcome("Sagar->Sasha"),
            )
            .unwrap();
        }
        // Two edits one day apart are not enough for another field.
        record(
            &c,
            &ev("edited", "pending:9", T0)
                .capability("jira:create")
                .outcome("priority=Low")
                .dedupe("e9"),
        )
        .unwrap();
        let made = distill(&c, T0 + 3 * DAY).unwrap();
        let texts: Vec<&str> = made.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(made.len(), 2, "{texts:?}");
        assert!(texts
            .iter()
            .any(|t| t.contains("\"Sagar\"") && t.contains("\"Sasha\"")));
        let d = made.iter().find(|l| l.kind == "default").unwrap();
        assert_eq!(d.scope, "capability:jira:create");
        assert_eq!(
            d.state, "active",
            "a low-risk default drafted for a ticket goes live with its receipt"
        );
        assert_eq!(d.evidence.len(), 3);
        assert!(
            distill(&c, T0 + 3 * DAY).unwrap().is_empty(),
            "running again changes nothing"
        );
        // One edit against (still ≤ 1) keeps it; two against stops a new cluster.
        let c2 = db();
        for (i, day) in [0, 1, 1, 2].iter().enumerate() {
            record(
                &c2,
                &ev("edited", &format!("p{i}"), T0 + day * DAY)
                    .capability("x:y")
                    .outcome("points=5")
                    .dedupe(&format!("a{i}")),
            )
            .unwrap();
        }
        for i in 0..2 {
            record(
                &c2,
                &ev("edited", &format!("q{i}"), T0)
                    .capability("x:y")
                    .outcome("points=8")
                    .dedupe(&format!("b{i}")),
            )
            .unwrap();
        }
        assert!(
            distill(&c2, T0 + 4 * DAY).unwrap().is_empty(),
            "two edits against: no lesson"
        );
    }

    #[test]
    fn only_the_lessons_that_bear_on_a_request_ride_and_a_correction_counts_against_the_ones_that_rode(
    ) {
        let c = db();
        teach(
            &c,
            "default",
            "New Jira tickets go to the backlog.",
            "global",
            T0,
        )
        .unwrap();
        teach(
            &c,
            "style",
            "Write to Mikrank casually, short sentences.",
            "person:Mikrank",
            T0,
        )
        .unwrap();
        teach(&c, "style", "Keep replies to two sentences.", "global", T0).unwrap();
        teach(
            &c,
            "alias",
            "When you hear \"Mitrang\", the person means \"Mikrank\".",
            "global",
            T0,
        )
        .unwrap();
        teach(
            &c,
            "default",
            "Meeting notes go in the daybook.",
            "global",
            T0,
        )
        .unwrap();
        let r = relevant(&c, "create a jira ticket for the login bug", 8).unwrap();
        let t: Vec<&str> = r.iter().map(|l| l.text.as_str()).collect();
        assert!(t[0].contains("backlog"), "{t:?}");
        assert!(
            t.iter().any(|x| x.contains("two sentences")),
            "a standing style rides along: {t:?}"
        );
        assert!(
            !t.iter().any(|x| x.contains("Mikrank casually")),
            "another person's style stays out: {t:?}"
        );
        let m = relevant(&c, "tell Mikrank the deploy is done", 8).unwrap();
        assert!(
            m[0].text.contains("Mikrank casually"),
            "a scope the request names comes first"
        );
        let block = render(&r);
        assert!(block.contains("(#") && block.contains("backlog"));
        assert_eq!(render(&[]), "");
        record_uses(&c, 431, &r, T0).unwrap();
        record_uses(&c, 431, &r, T0).unwrap();
        assert_eq!(why(&c, 431).unwrap().len(), r.len());
        assert_eq!(
            get(&c, r[0].id).unwrap().uses,
            1,
            "a turn counts a lesson once"
        );
        record(
            &c,
            &ev("correction", "turn:432", T0 + 5)
                .context(json!({"turn": 431}))
                .outcome("no I meant"),
        )
        .unwrap();
        assert_eq!(get(&c, r[0].id).unwrap().corrections_since, 1);
        record(
            &c,
            &ev("accepted", "pending:1", T0 + 6)
                .context(json!({"turn": 431}))
                .outcome("sent"),
        )
        .unwrap();
        assert_eq!(
            get(&c, r[0].id).unwrap().corrections_since,
            1,
            "an accepted draft is not a correction"
        );
    }

    #[test]
    fn lessons_that_stop_earning_their_place_retire_but_what_the_person_taught_stays() {
        let c = db();
        let a = propose(&c, &cand("style", "Use bullet points.", None), T0)
            .unwrap()
            .unwrap();
        let b = propose(&c, &cand("style", "Use a table for lists.", None), T0)
            .unwrap()
            .unwrap();
        let t = teach(&c, "style", "Say hello first.", "global", T0)
            .unwrap()
            .0;
        for _ in 0..4 {
            c.execute(
                "UPDATE lessons SET uses = 10, corrections_since = 4, last_used = ?2 WHERE id = ?1",
                params![b.id, T0 + 70 * DAY],
            )
            .unwrap();
        }
        let gone = review(&c, T0 + 70 * DAY).unwrap();
        let ids: Vec<i64> = gone.iter().map(|g| g.0).collect();
        assert!(ids.contains(&a.id), "unused for 60 days: {gone:?}");
        assert!(ids.contains(&b.id), "corrected on 4 of 10 uses: {gone:?}");
        assert!(
            !ids.contains(&t.id),
            "taught lessons are never retired by counting"
        );
        assert_eq!(get(&c, a.id).unwrap().state, "retired");
        assert!(get(&c, a.id).unwrap().retired_reason.is_some());
    }

    #[test]
    fn there_are_at_most_two_hundred_lessons_the_least_used_observed_one_makes_room() {
        let c = db();
        for i in 0..MAX_LESSONS {
            propose(
                &c,
                &cand(
                    "style",
                    &format!("Observed style number {i} is nice."),
                    None,
                ),
                T0 + i,
            )
            .unwrap();
        }
        assert_eq!(alive(&c).unwrap(), MAX_LESSONS);
        let (_, new) = teach(&c, "style", "Taught: always greet.", "global", T0 + 999).unwrap();
        assert!(new);
        assert_eq!(alive(&c).unwrap(), MAX_LESSONS, "one retired to make room");
    }

    #[test]
    fn the_daily_call_is_claimed_once_runs_only_with_enough_to_learn_and_its_answer_is_checked() {
        let c = db();
        assert!(
            consolidation_input(&c, 0).unwrap().is_none(),
            "nothing to learn from, no call"
        );
        let mut ids = Vec::new();
        for i in 0..6 {
            let id = record(
                &c,
                &ev("edited", &format!("pending:{i}"), T0 + i)
                    .capability("jira:create")
                    .outcome("points=3")
                    .detail("points: 5 → 3")
                    .dedupe(&format!("d{i}")),
            )
            .unwrap()
            .unwrap();
            ids.push(id);
        }
        let mut other = ev("correction", "turn:1", T0);
        other.origin = "mail".into();
        assert!(record(&c, &other).is_err());
        let input = consolidation_input(&c, 0).unwrap().unwrap();
        assert!(input.contains("points: 5 → 3") && input.contains("\"outcomes\""));
        assert!(claim_run(&c, "2026-12-02", T0).unwrap());
        assert!(
            !claim_run(&c, "2026-12-02", T0 + 1).unwrap(),
            "one call a day"
        );
        assert!(run_claimed(&c, "2026-12-02") && !run_claimed(&c, "2026-12-03"));
        finish_run(&c, "2026-12-02", 1, None).unwrap();
        let answer = format!(
            "Here you go:\n[{{\"kind\":\"default\",\"text\":\"New tickets get 3 points.\",\"scope\":\"capability:jira:create\",\"evidence\":[{},{}],\"risk\":\"low\"}},\
              {{\"kind\":\"style\",\"text\":\"Invented.\",\"scope\":\"global\",\"evidence\":[9999]}},\
              {{\"kind\":\"style\",\"text\":\"No evidence.\",\"scope\":\"global\",\"evidence\":[]}},\
              {{\"kind\":\"nonsense\",\"text\":\"Bad kind.\",\"scope\":\"global\",\"evidence\":[{}]}},\
              {{\"kind\":\"workflow\",\"text\":\"Cut a release\",\"scope\":\"global\",\"evidence\":[{}]}}]",
            ids[0], ids[1], ids[0], ids[0]
        );
        let (ok, dropped) = parse_candidates(&c, &answer).unwrap();
        assert_eq!(
            (ok.len(), dropped),
            (1, 4),
            "unproven, unknown, and incomplete items are dropped"
        );
        let made = apply_candidates(&c, &ok, T0).unwrap();
        assert_eq!(made.len(), 1);
        assert_eq!(
            (made[0].source.as_str(), made[0].state.as_str()),
            ("consolidated", "active")
        );
        assert!(parse_candidates(&c, "I have nothing to add").is_err());
        assert_eq!(
            parse_candidates(&c, "[]").unwrap().0.len(),
            0,
            "an empty list is a good answer"
        );
        let s = status(&c, 0).unwrap();
        assert_eq!(s["last_consolidation"]["calls"], 1);
        assert_eq!(s["events"]["edited"], 6);
    }

    #[test]
    fn what_the_daily_call_reads_names_no_product() {
        let p = CONSOLIDATION_PROMPT.to_lowercase();
        for name in [
            "claude",
            "anthropic",
            "katniss",
            "almanac",
            "trowel",
            "openai",
            "t3",
        ] {
            assert!(!p.contains(name), "{name}");
        }
    }

    #[test]
    fn old_events_are_dropped_and_the_correction_rate_counts_only_outcomes() {
        let c = db();
        record(
            &c,
            &ev("accepted", "pending:1", T0)
                .capability("a:b")
                .outcome("sent"),
        )
        .unwrap();
        record(
            &c,
            &ev("undo", "turn:2", T0).capability("a:b").outcome("undone"),
        )
        .unwrap();
        record(
            &c,
            &ev("pattern", "day:1", T0)
                .capability("a:b")
                .outcome("morning"),
        )
        .unwrap();
        let r = correction_rate(&c, 0).unwrap();
        assert_eq!((r[0].positive, r[0].negative), (1, 1));
        assert!((r[0].rate() - 0.5).abs() < 1e-9);
        assert_eq!(prune_events(&c, T0 + KEEP_DAYS * DAY + 10).unwrap(), 3);
    }
}
