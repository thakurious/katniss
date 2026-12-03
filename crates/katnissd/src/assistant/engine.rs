//! The conversation engine (PLAN A17.3): typed or spoken requests in, a turn's states and events out.
//!
//! A turn goes `heard` → `working` (her spoken steps) → `speaking` → `done`, or ends `asking` (her question with up to
//! three choices), `confirm` (a preview waiting for the person's yes) or `error`. `listening` comes before, from
//! `assistant_begin` (the talk key going down). Every event carries the turn's `state` block, `{state, text, steps,
//! choices, buttons, tone}`, which is what the Island's voice activity (A17.12) and the Assistant view (A17.5) draw.
//!
//! What she does is seen from both sides: her model process's stream gives her words (a sentence before a tool call is
//! a step; the last text is the reply, split into the spoken part and the screen part at `---`), and the daemon sees
//! each op she calls on her `assistant` connection, tagged with the conversation ([`observe`], [`held`], [`ask`]):
//! previews, held calls, questions and the undo of each local change. The person answers with [`answer`]: a choice,
//! words, or yes / no to a preview, which the host runs itself (D31: the model never confirms).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use katniss_core::capabilities::{Class, Target};
use katniss_core::proto::{self, Code, Request};
use katniss_llm::assistant::TurnEnd;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc::UnboundedSender;

use super::mouth::{self, slot, Kind, Mouth};
use super::undo::{self, Undo};
use super::{ack, narrate, orchestra, speech, stats};
use crate::state::{now, Daemon};

type Tx = UnboundedSender<Value>;

/// How long one line of her process may take, and a whole turn.
pub(super) const LINE_WAIT: Duration = Duration::from_secs(90);
pub(super) const TURN_WAIT: Duration = Duration::from_secs(240);
/// A conversation with no turn for this long is forgotten here (the database keeps it for `keep_days`).
const FORGET: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Listening,
    Heard,
    Working,
    /// Kept in the closed set the Island draws; since stage 1 the outcome is sent as soon as it is known and her
    /// voice plays on in that state, so the engine no longer enters it.
    #[allow(dead_code)]
    Speaking,
    Asking,
    Confirm,
    Done,
    Error,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Listening => "listening",
            State::Heard => "heard",
            State::Working => "working",
            State::Speaking => "speaking",
            State::Asking => "asking",
            State::Confirm => "confirm",
            State::Done => "done",
            State::Error => "error",
        }
    }
}

/// Something waiting for the person's yes.
#[derive(Debug, Clone, PartialEq)]
pub enum Proposal {
    /// A preview in the Inbox (Slack, mail, Jira): `pending_confirm` sends it.
    Pending {
        action: i64,
        title: String,
        preview: String,
    },
    /// A held `system`/`spend` call (`assistant::hold`): `confirm_answer` runs it.
    Held { held: u64, question: String },
    /// An armed action (A18.6): the person's yes arms the watch that will do it once.
    Arm { task: i64, title: String },
}

impl Proposal {
    fn json(&self) -> Value {
        match self {
            Proposal::Pending {
                action,
                title,
                preview,
            } => json!({"pending": action, "title": title, "preview": preview}),
            Proposal::Held { held, question } => json!({"held": held, "title": question}),
            Proposal::Arm { task, title } => json!({"arm": task, "title": title}),
        }
    }
    pub(super) fn title(&self) -> &str {
        match self {
            Proposal::Pending { title, .. } => title,
            Proposal::Held { question, .. } => question,
            Proposal::Arm { title, .. } => title,
        }
    }
}

/// A local change she made, and what its undo would put back (the undo itself is kept on the conversation, so "undo
/// that" in the next turn still finds it).
#[derive(Debug, Clone)]
pub struct Did {
    pub said: String,
    pub undo: Option<String>,
    pub at: Instant,
}

#[derive(Debug, Clone)]
pub struct Turn {
    pub n: i64,
    /// Who the turn is, whichever conversation it is in (the director moves it from the session's to its topic's):
    /// `r<request number>`, or the id the phone gave its request (A33). Empty for a turn of the streams' engine.
    pub tag: String,
    pub source: String,
    pub heard: String,
    pub understood: String,
    pub state: State,
    /// Her spoken steps and the tools she called, in words, in order.
    pub steps: Vec<String>,
    pub tools: Vec<String>,
    pub say: String,
    /// Her answer as the model writes it, before the turn ends (the console shows it as it comes, D55 (1)).
    pub draft: String,
    pub screen: String,
    pub question: Option<String>,
    pub choices: Vec<String>,
    pub proposals: Vec<Proposal>,
    pub did: Vec<Did>,
    pub error: Option<(String, String)>,
    pub speak: bool,
    /// The person said stop: the rest of this turn is quiet.
    pub stopped: bool,
    pub model_turns: i64,
    pub(super) row: i64,
    started: Instant,
    /// The key going up (or the typed request): the clock her lines' timings are measured on.
    pub t0: Instant,
    /// When things happened, ms from `t0`, and what the model cost (`assistant_turns.timing`).
    pub timing: Map<String, Value>,
    /// What was said (or queued) aloud in this turn: a line that mostly repeats one of these isn't said again.
    pub said: Vec<String>,
    /// The person has the outcome already (her question was asked the moment she asked it): nothing more is sent
    /// or said for this turn, even while her process finishes it.
    pub settled: bool,
    /// Her answer was spoken sentence by sentence as she wrote it.
    pub reply_spoken: bool,
    /// Refusals already said aloud: her sentences restating one are not said again.
    pub refused: Vec<String>,
    /// How many sentences of her answer were queued (at most three are spoken; the screen has all of them).
    pub reply_sentences: usize,
    /// This turn's number among all turns since the daemon started (for the style rate limit).
    pub n_global: i64,
    /// A sentence of this turn has a speech style already.
    pub style_used: bool,
    /// A sentence of this turn has a sound already (at most one an answer, D63).
    pub sound_used: bool,
    /// What her tools answered in this turn (for the card's `results` blocks, A21.3).
    pub outs: Vec<super::show::ToolOut>,
    /// The card: her screen part as blocks, `results` resolved from `outs` (kept with the unfiltered rows).
    pub show: Vec<Value>,
    /// Her sentences queued to be said in this turn, and how far her voice has got with each: the console shows her
    /// words as they are heard (D57 (1)).
    pub voiced: Vec<Voiced>,
    /// The lessons that rode on this turn (D73): kept on the row so `why` and a later correction find them.
    pub lessons: Vec<i64>,
}

/// A sentence of hers queued to be said, followed as it is heard.
#[derive(Debug, Clone)]
pub struct Voiced {
    pub text: String,
    pub track: mouth::Track,
}

impl Turn {
    fn new(n: i64, source: &str, heard: &str, speak: bool) -> Self {
        Self::at(n, source, heard, speak, Instant::now())
    }

    pub(super) fn at(n: i64, source: &str, heard: &str, speak: bool, t0: Instant) -> Self {
        Self {
            n,
            tag: String::new(),
            source: source.into(),
            heard: heard.into(),
            understood: heard.into(),
            state: State::Heard,
            steps: Vec::new(),
            tools: Vec::new(),
            say: String::new(),
            draft: String::new(),
            screen: String::new(),
            question: None,
            choices: Vec::new(),
            proposals: Vec::new(),
            did: Vec::new(),
            error: None,
            speak,
            stopped: false,
            model_turns: 0,
            row: 0,
            started: Instant::now(),
            t0,
            timing: Map::new(),
            said: Vec::new(),
            settled: false,
            reply_spoken: false,
            refused: Vec::new(),
            reply_sentences: 0,
            n_global: TURNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1,
            style_used: false,
            sound_used: false,
            outs: Vec::new(),
            show: Vec::new(),
            voiced: Vec::new(),
            lessons: Vec::new(),
        }
    }

    /// Notes that `what` happened now, ms after key-up (the first time only).
    pub(super) fn mark(&mut self, what: &str) {
        if !self.timing.contains_key(what) {
            let ms = self.t0.elapsed().as_millis() as i64;
            self.timing.insert(what.into(), json!(ms));
        }
    }

    fn undoable(&self) -> bool {
        self.did
            .iter()
            .any(|d| d.undo.is_some() && d.at.elapsed() < Duration::from_secs(undo::WINDOW_SECS))
    }

    /// The block the Island and the Assistant view draw (A17.12's `voice` block).
    pub fn snapshot(&self) -> Value {
        let text = match self.state {
            State::Listening => "Listening…".to_string(),
            State::Heard => self.understood.clone(),
            State::Working => self
                .steps
                .last()
                .cloned()
                .unwrap_or_else(|| "Working on it.".into()),
            State::Asking => {
                if self.say.is_empty() {
                    self.question.clone().unwrap_or_default()
                } else {
                    self.say.clone()
                }
            }
            State::Error => self.error.as_ref().map(|e| e.1.clone()).unwrap_or_default(),
            _ => self.say.clone(),
        };
        let buttons: Vec<&str> = match self.state {
            State::Working | State::Speaking | State::Heard => vec!["stop"],
            State::Confirm => vec!["send", "show", "cancel"],
            State::Done if self.undoable() => vec!["undo"],
            State::Asking | State::Done | State::Error => vec![],
            State::Listening => vec!["stop"],
        };
        let tone = match self.state {
            State::Error => "warning",
            State::Confirm => "accent",
            State::Done => "success",
            _ => "calm",
        };
        let n = self.steps.len();
        // `silent`: this turn is answered on screen only (her voice off, or a typed request), so its words show
        // whole at once and stay long enough to read.
        json!({"state": self.state.word(), "text": text, "steps": self.steps[n.saturating_sub(6)..],
               "choices": if self.state == State::Asking { self.choices.clone() } else { vec![] },
               "buttons": buttons, "tone": tone, "silent": !self.speak})
    }
}

pub(super) struct Conv {
    pub(super) id: i64,
    /// A turn is running (its thread holds the brain).
    pub(super) busy: bool,
    /// The current or last turn.
    pub(super) turn: Option<Turn>,
    pub(super) n: i64,
    pub(super) last_used: Instant,
    /// What she should hear with the next message (answers to her previews, undos).
    pub(super) notes: Vec<String>,
    /// The connection of the current turn.
    pub(super) tx: Option<Tx>,
    /// What can still be undone: the turn that changed it, when, and how.
    pub(super) undos: Vec<(i64, Instant, Undo)>,
    /// When the talk key went up (`assistant_released`): the next turn's clock starts there.
    pub(super) released: Option<Instant>,
    /// When the last turn ended, and how.
    pub(super) ended: Option<Instant>,
    pub(super) prev_state: Option<State>,
    /// When the person last said no to one of her previews.
    /// What it is about (A18.3), for routing and the reply's opener: "Jazer", "the auth thread".
    pub(super) subject: Option<String>,
    /// The words that name it (its requests' content words, people, keys).
    pub(super) words: Vec<String>,
    /// When the person last asked it something, and when its last answer ended.
    pub(super) asked: Option<Instant>,
    /// The task it was started for (a card, A18.7), if any.
    /// What its tab shows (A21.3): the newest turn's card that had a table; later turns without one keep it.
    pub(super) card: Vec<Value>,
    /// Its tab's title, from the request that opened it (a follow-up never renames it: "Those progress", 2026-11-29).
    pub(super) title: Option<String>,
    /// Only the host answered it (a timer, "what are you doing?"): no tab of its own unless it shows something.
    pub(super) host_only: bool,
    /// The director's session conversation (A22): the tag of her calls and where a turn waits for its topic; never a
    /// tab.
    pub(super) session: bool,
    /// A topic of the director's session (A22.6): a tab titled by her.
    pub(super) topic: bool,
    /// A tab the person opened, or one their typed requests used (A23, D58): shown even while empty, and it stays until
    /// they close it (it never leaves by itself).
    pub(super) manual: bool,
    /// Its earlier turns, oldest first (A24: a tab is a conversation; the console shows them above the current one).
    pub(super) past: Vec<Turn>,
}

impl Conv {
    pub(super) fn new(id: i64, _dry_run: bool) -> Self {
        Self {
            id,
            busy: false,
            turn: None,
            n: 0,
            last_used: Instant::now(),
            notes: Vec::new(),
            tx: None,
            undos: Vec::new(),
            released: None,
            ended: None,
            prev_state: None,
            subject: None,
            words: Vec::new(),
            asked: None,
            card: Vec::new(),
            title: None,
            host_only: false,
            session: false,
            topic: false,
            manual: false,
            past: Vec::new(),
        }
    }

    /// A new turn in this conversation: the one it replaces goes into its history (the newest few kept).
    pub(super) fn set_turn(&mut self, t: Turn) {
        if let Some(old) = self.turn.take() {
            if old.n != t.n && !self.session {
                self.past.push(old);
                if self.past.len() > PAST_KEPT {
                    self.past.remove(0);
                }
            }
        }
        self.turn = Some(t);
    }
}

/// How many earlier turns a tab keeps for the console, and how many it shows (A28: each is a card of the deck).
pub(super) const PAST_KEPT: usize = 8;
const PAST_SHOWN: usize = 8;

#[derive(Default)]
pub(super) struct Engine {
    pub(super) convs: Mutex<HashMap<i64, Conv>>,
    subs: Mutex<Vec<Tx>>,
}

pub(super) static ENGINE: LazyLock<Engine> = LazyLock::new(Engine::default);
/// The daemon, for the announcer, the watchers and the face's attention events (set by [`init`]).
static DAEMON: OnceLock<Arc<Daemon>> = OnceLock::new();
/// When a tab was last switched to (a correction moments later switches again).
pub(super) static LAST_SWITCH: Mutex<Option<Instant>> = Mutex::new(None);
/// When the console was last set by an op (hers or the person's: a tab, its size, hidden): the turn that set it keeps
/// it as set, so moving into its topic or answering doesn't bring another tab forward or open it again (A22.18 (1):
/// "bigger" and "hide it" were answered but undone by her turn moving into its tab).
static CONSOLE_SET: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether the console was set after `t0` (the turn's start).
pub(super) fn console_set_since(t0: Instant) -> bool {
    lock(&CONSOLE_SET).is_some_and(|t| t >= t0)
}

/// Whether the console was set during the turn now in `conv`.
pub(super) fn console_set_in(conv: i64) -> bool {
    lock(&ENGINE.convs)
        .get(&conv)
        .and_then(|c| c.turn.as_ref().map(|t| t.t0))
        .is_some_and(console_set_since)
}
/// The stream the person spoke to last (A18.4): its steps and host lines are said; the others' are shown.
pub(super) static FOCUS: Mutex<i64> = Mutex::new(0);
/// When the person last said something (a request routed, the key going up).
static LAST_REQUEST: Mutex<Option<Instant>> = Mutex::new(None);

/// Starts what runs beside the conversations (A18): the watchers, the announcer, T3's events.
pub fn init(d: &Arc<Daemon>) {
    if DAEMON.set(d.clone()).is_err() {
        return;
    }
    // What a stop left unanswered is closed and told before anything new runs.
    super::lost::recover(d);
    super::watch::spawn(d.clone());
    super::announce::spawn(d.clone());
    crate::t3::spawn(d.clone());
    super::director::spawn_keeper(d.clone());
}

fn spoke_now() {
    *lock(&LAST_REQUEST) = Some(Instant::now());
}

/// Seconds since anything was said, by her or the person (the announcer waits for a pause, A18.5).
pub fn quiet_secs() -> f64 {
    let mine = MOUTH
        .get()
        .and_then(|m| m.last().1)
        .map(|t| t.elapsed().as_secs_f64());
    let theirs = lock(&LAST_REQUEST).map(|t| t.elapsed().as_secs_f64());
    match (mine, theirs) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => f64::MAX,
    }
}

/// An op run as the person: a confirmation they gave, an armed action, a draft becoming its preview.
pub fn run_as_person(d: &Arc<Daemon>, op: &str, params: Value) -> crate::ops::OpResult {
    run_op(d, Target::Katniss, op, params).map_err(|(code, m)| {
        let c = match code.as_str() {
            "not_found" => Code::NotFound,
            "bad_request" => Code::BadRequest,
            "not_ready" => Code::NotReady,
            "forbidden" => Code::Forbidden,
            _ => Code::Internal,
        };
        (c, m)
    })
}

/// Says a task's news in her voice (the announcer chose the moment). The floor item it offers, if any, holds the
/// floor from when it is heard.
pub fn say_news(d: &Arc<Daemon>, text: &str, stream: Option<i64>, item: Option<u64>) -> bool {
    if !config(d).assistant.speak {
        return true;
    }
    // Its own earcon first: news never sounds like the start of a reply (A18.5).
    if mouth::Paced::from_env().is_none() && !crate::capture::get().recording() {
        if let Some(p) = crate::clips::news_earcon(d) {
            let _ = crate::voice_ops::chime(&p);
        }
    }
    let mut line = mouth::Line::new(Kind::News, text).of(mouth::Meta {
        conv: stream.unwrap_or(0),
        turn: 0,
        slot: slot::NEWS,
        cell: None,
        t0: Instant::now(),
        situation: json!({"news": true}),
        mood: None,
        style: None,
        sound: None,
    });
    if let Some(i) = item {
        line.on_end = Some(Box::new(move || super::floor::refresh(i)));
    }
    mouth(d).say(line)
}

/// What the person's attention is wanted for, now: live streams, what waits, what is watched (A18.9).
/// Work in flight while her console is folded (the Console spec's Pill, A24 follow-up): her own requests still working
/// and the coding threads she follows that run or wait for the person, oldest first. Her folded pill stays on the
/// Island and shows it until it is done.
pub fn work_in_flight() -> Vec<Value> {
    let mut v: Vec<Value> = {
        let convs = lock(&ENGINE.convs);
        let mut busy: Vec<&Conv> = convs.values().filter(|c| c.busy && !c.session).collect();
        busy.sort_by_key(|c| c.id);
        busy.iter()
            .map(|c| {
                let title = c
                    .title
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| c.subject.clone())
                    .unwrap_or_else(|| "Your request".into());
                json!({"kind": "request", "title": title, "state": "working"})
            })
            .collect()
    };
    let n = crate::state::now();
    // Routines (A26.7): one waiting for the person, or one running a check or a rehearsal she was asked for.
    v.extend(crate::routines::in_flight());
    for (name, state, started) in crate::t3::in_flight() {
        let mut t = super::tasks::capital(&name);
        if t.is_empty() {
            t = "A coding thread".into();
        }
        v.push(json!({"kind": "thread", "title": t, "state": if state == "needs you" { "needs you" } else { "running" },
                      "minutes": started.map(|s| (n - s).max(0) / 60)}));
    }
    v
}

pub fn attention() -> Value {
    let streams: Vec<Value> = {
        let convs = lock(&ENGINE.convs);
        let mut v: Vec<&Conv> = convs
            .values()
            .filter(|c| {
                !c.session
                    && c.turn.is_some()
                    && (c.busy || c.last_used.elapsed() < Duration::from_secs(10 * 60))
            })
            .collect();
        v.sort_by_key(|c| std::cmp::Reverse(c.id));
        v.iter()
            .take(6)
            .map(|c| {
                let t = c.turn.as_ref();
                let state = t.map_or("done", |t| t.state.word());
                json!({"conversation": c.id, "subject": c.subject, "state": if c.busy && state == "done" { "working" } else { state },
                       "thinking": c.busy, "text": t.map(|t| t.snapshot()["text"].clone()).unwrap_or_default(),
                       "heard": t.map(|t| t.understood.clone())})
            })
            .collect()
    };
    let holder = super::floor::holder();
    let waiting = super::floor::waiting();
    let (tasks, news, missed) = match DAEMON.get() {
        Some(d) => {
            let db = d.db();
            let live = super::tasks::list(&db, super::tasks::LIVE);
            let unheard: i64 = db
                .query_row(
                    "SELECT COUNT(*) FROM assistant_news WHERE state IN ('waiting','island')",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let missed: i64 = db
                .query_row(
                    "SELECT COUNT(*) FROM assistant_news WHERE state = 'muted'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            (live, unheard, missed)
        }
        None => (Vec::new(), 0, 0),
    };
    let worst = tasks
        .iter()
        .map(|t| match t.state.as_str() {
            "needs_you" | "proposed" => (0, "needs_you"),
            _ => (2, "active"),
        })
        .min()
        .map(|x| x.1);
    json!({"streams": streams,
           "floor": holder.map(|i| json!({"item": i.id, "conversation": i.stream, "title": i.title, "ask": i.ask,
                                           "kind": match i.kind { super::floor::Kind::Question { .. } => "question",
                                                                   super::floor::Kind::Preview => "preview", }})),
           "waiting": waiting.iter().map(|i| json!({"item": i.id, "conversation": i.stream, "title": i.title})).collect::<Vec<_>>(),
           "tasks": {"active": tasks.len(), "worst": worst,
                     "list": tasks.iter().take(8).map(|t| json!({"task": t.id, "kind": t.kind, "name": t.name(),
                         "state": t.state, "glyph": t.glyph()})).collect::<Vec<_>>()},
           "news": news, "missed": missed})
}

/// Tells the Island and the Assistant view that what waits or is watched changed.
pub fn attention_changed() {
    let v = json!({"event": "assistant", "conversation": 0, "turn": 0, "kind": "attention", "attention": attention()});
    lock(&ENGINE.subs).retain(|s| s.send(v.clone()).is_ok());
}
static MOUTH: OnceLock<Mouth> = OnceLock::new();
pub(super) static CLIENT: OnceLock<katniss_llm::Client> = OnceLock::new();
static REAPER: std::sync::Once = std::sync::Once::new();

pub(super) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn mouth(d: &Arc<Daemon>) -> &'static Mouth {
    MOUTH.get_or_init(|| {
        let speaker: Box<dyn mouth::Speaker> = match mouth::Paced::from_env() {
            Some(p) => Box::new(p),
            None => Box::new(mouth::Real { d: d.clone() }),
        };
        Mouth::with_journal(speaker, Some(journal(d.clone())))
    })
}

/// Writes every line she said or meant to say to `assistant_lines` (stage 0: the numbers come from here).
fn journal(d: Arc<Daemon>) -> mouth::Journal {
    Box::new(move |r: mouth::Record| {
        if r.meta.conv == 0 {
            return;
        }
        if r.outcome == mouth::Outcome::Said
            && matches!(r.meta.slot_now(), slot::CONFIRM | slot::QUESTION)
        {
            super::floor::heard(r.meta.conv);
        }
        let ms = |t: Instant| -> i64 {
            if t >= r.meta.t0 {
                (t - r.meta.t0).as_millis() as i64
            } else {
                -((r.meta.t0 - t).as_millis() as i64)
            }
        };
        let text = redacted(&r.text);
        let _ = d.db().execute(
            "INSERT INTO assistant_lines(conversation, turn, at, slot, text, opening, situation, mood, queued_ms, start_ms,
                                         end_ms, outcome, played_chars)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            rusqlite::params![r.meta.conv, r.meta.turn, now(), r.meta.slot_now(), text, stats::opening(&text),
                r.meta.situation.to_string(), r.meta.mood, ms(r.queued), r.started.map(ms), ms(r.ended),
                r.outcome.word(), r.played_chars as i64],
        );
    })
}

/// Where a line of conversation `conv`'s current turn belongs.
fn meta(conv: i64, slot_name: &'static str, situation: Value) -> mouth::Meta {
    let convs = lock(&ENGINE.convs);
    let (turn, t0) = convs
        .get(&conv)
        .and_then(|c| c.turn.as_ref())
        .map_or((0, Instant::now()), |t| (t.n, t.t0));
    mouth::Meta {
        conv,
        turn,
        slot: slot_name,
        cell: None,
        t0,
        situation,
        mood: None,
        style: None,
        sound: None,
    }
}

pub(super) fn config(d: &Daemon) -> katniss_core::config::Config {
    katniss_core::settings::load(&d.paths).unwrap_or_else(|_| d.config.clone())
}

// ---- events -------------------------------------------------------------------------------------------------------

/// Her voice stops now (barge-in): what was cut, if anything was playing.
pub(super) fn stop_voice() -> Option<mouth::Cut> {
    MOUTH.get().and_then(Mouth::stop)
}

/// Whether she has lines being said or waiting to be said (the Island stays open until they are all heard).
pub fn voice_busy() -> bool {
    MOUTH.get().is_some_and(Mouth::busy)
}

/// `subscribe {topics: ["assistant"]}`: every turn's events, for the Island and the Assistant view.
pub fn subscribe(tx: &Tx) {
    lock(&ENGINE.subs).push(tx.clone());
}

pub(super) fn emit(conv: &mut Conv, kind: &str, extra: Value) {
    let (n, state) = match &conv.turn {
        Some(t) => (t.n, t.snapshot()),
        None => {
            let mut t = Turn::new(conv.n + 1, "voice", "", false);
            t.state = State::Listening;
            (t.n, t.snapshot())
        }
    };
    if crate::trace::current() != (conv.id, n) {
        crate::trace::turn(conv.id, n);
    }
    crate::trace::ev(
        "engine",
        kind,
        json!({"state": state["state"], "text": state["text"].as_str().map(|t| t.chars().take(80).collect::<String>())}),
    );
    let mut v = json!({"event": "assistant", "conversation": conv.id, "turn": n, "kind": kind, "state": state});
    if let Value::Object(o) = extra {
        for (k, x) in o {
            v[k] = x;
        }
    }
    if let Some(tx) = &conv.tx {
        if tx.send(v.clone()).is_err() {
            conv.tx = None;
        }
    }
    lock(&ENGINE.subs).retain(|s| s.send(v.clone()).is_ok());
}

/// Runs `f` on the conversation's current turn and sends one event.
pub(super) fn update(id: i64, kind: &str, extra: Value, f: impl FnOnce(&mut Turn)) {
    let mut convs = lock(&ENGINE.convs);
    let Some(c) = convs.get_mut(&id) else {
        return;
    };
    // A stopped turn is quiet; a settled one (the person has its outcome) keeps its state and sends nothing more.
    let quiet = c.turn.as_ref().is_some_and(|t| t.stopped || t.settled);
    if let Some(t) = c.turn.as_mut() {
        let keep = t.settled.then_some(t.state);
        f(t);
        if let Some(s) = keep {
            t.state = s;
        }
    }
    if !quiet {
        emit(c, kind, extra);
    }
}

// ---- the database ---------------------------------------------------------------------------------------------------

pub(super) fn redacted(s: &str) -> String {
    katniss_core::redact::redact(s).text
}

pub(super) fn new_conversation(d: &Daemon, source: &str, dry_run: bool) -> Result<i64, String> {
    let db = d.db();
    let t = now();
    db.execute(
        "INSERT INTO assistant_conversations(started_at, updated_at, source, dry_run) VALUES(?1, ?1, ?2, ?3)",
        rusqlite::params![t, source, dry_run],
    )
    .map_err(|e| e.to_string())?;
    Ok(db.last_insert_rowid())
}

/// A read tool's answer, fetched by the host for a card (her block named a read she didn't call this turn). Reads only.
pub(super) fn fetch_read(d: &Arc<Daemon>, tool: &str) -> Option<Value> {
    use katniss_core::capabilities::{of_tool, Class as C};
    let c = of_tool(tool).find(|c| c.class == C::Read)?;
    run_op(d, Target::Katniss, c.op, json!({})).ok()
}

/// A card as stored: without the host's unfiltered rows, redacted, capped at 256 KiB.
fn show_json(show: &[Value]) -> String {
    let s = redacted(&json!(super::show::public(show)).to_string());
    if s.len() > 256 * 1024 {
        "[]".into()
    } else {
        s
    }
}

pub(super) fn save(d: &Daemon, conv: i64, t: &Turn) -> i64 {
    let detail = json!({"choices": t.choices, "question": t.question, "tools": t.tools,
        "proposals": t.proposals.iter().map(Proposal::json).collect::<Vec<_>>(),
        "did": t.did.iter().map(|x| json!({"said": x.said, "undo": x.undo})).collect::<Vec<_>>(),
        "lessons": t.lessons,
        "error": t.error.as_ref().map(|e| json!({"code": e.0, "message": e.1}))});
    let steps = json!(t.steps).to_string();
    let db = d.db();
    let at = now();
    let _ = db.execute(
        "UPDATE assistant_conversations SET updated_at = ?2 WHERE id = ?1",
        rusqlite::params![conv, at],
    );
    let ms = t.started.elapsed().as_millis() as i64;
    let timing = Value::Object(t.timing.clone()).to_string();
    let row = if t.row == 0 {
        let insert = |n: i64| {
            db.execute(
                "INSERT INTO assistant_turns(conversation, n, at, source, heard, understood, steps, say, screen, state, detail, model_turns, ms, timing, show)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                rusqlite::params![conv, n, at, t.source, redacted(&t.heard), redacted(&t.understood), redacted(&steps),
                    redacted(&t.say), redacted(&t.screen), t.state.word(), redacted(&detail.to_string()), t.model_turns, ms, timing,
                    show_json(&t.show)],
            )
        };
        // Found 2026-12-02: after a restart the session's turn counter began at 1 again, the insert hit UNIQUE(conversation, n)
        // and failed unseen, `last_insert_rowid` then named an older row, and the turn's later updates overwrote that one:
        // most of the evening of 2026-12-01 was missing from the log. A taken number gets the next free one.
        if let Err(e) = insert(t.n) {
            let next: i64 = db
                .query_row(
                    "SELECT COALESCE(MAX(n), 0) + 1 FROM assistant_turns WHERE conversation = ?1",
                    [conv],
                    |r| r.get(0),
                )
                .unwrap_or(t.n + 1);
            eprintln!(
                "katnissd: turn {} of conversation {conv} not saved ({e}); saved as {next}",
                t.n
            );
            if insert(next).is_err() {
                return 0;
            }
        }
        db.last_insert_rowid()
    } else {
        let _ = db.execute(
            "UPDATE assistant_turns SET understood=?2, steps=?3, say=?4, screen=?5, state=?6, detail=?7, model_turns=?8, ms=?9,
                    timing=?10, show=?11
             WHERE id=?1",
            rusqlite::params![t.row, redacted(&t.understood), redacted(&steps), redacted(&t.say), redacted(&t.screen),
                t.state.word(), redacted(&detail.to_string()), t.model_turns, ms, timing, show_json(&t.show)],
        );
        t.row
    };
    // Which lessons rode on it (D73): written once the row has its id; saving again changes nothing.
    if !t.lessons.is_empty() {
        super::learn::uses(&db, row, &t.lessons);
    }
    row
}

pub(super) fn record_usage(d: &Daemon, model_name: &str, end: &TurnEnd, util: Option<f64>) {
    let _ = d.db().execute(
        "INSERT INTO llm_usage(ts, purpose, model, input, output, provider, duration_ms, utilization, ok)
         VALUES(?1, 'assistant', ?2, ?3, ?4, 'claude', ?5, ?6, ?7)",
        rusqlite::params![now(), model_name, end.input_tokens, end.output_tokens, end.duration_ms, util, end.ok],
    );
}

// ---- ops the person calls -----------------------------------------------------------------------------------------

fn bad(id: u64, why: impl Into<String>) -> Value {
    proto::err(Some(id), Code::BadRequest, why)
}

/// How long since any conversation last did something (a turn, the key, her voice): background voice work for the
/// Qwen persona waits for a quiet spell so it never competes with a live line.
pub fn quiet_for() -> Duration {
    let convs = lock(&ENGINE.convs);
    if convs.values().any(|c| c.busy) || MOUTH.get().is_some_and(Mouth::busy) {
        return Duration::ZERO;
    }
    convs
        .values()
        .map(|c| c.last_used.elapsed())
        .min()
        .unwrap_or(Duration::MAX)
}

fn reaper(_d: &Arc<Daemon>) {
    REAPER.call_once(move || {
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            let mut convs = lock(&ENGINE.convs);
            // The director's session conversation lives as long as its session (A22.3).
            let gone: Vec<i64> = convs
                .values()
                .filter(|c| !c.busy && !c.session && c.last_used.elapsed() >= FORGET)
                .map(|c| c.id)
                .collect();
            convs.retain(|_, c| c.busy || c.session || c.last_used.elapsed() < FORGET);
            drop(convs);
            for g in gone {
                super::floor::remove_stream(g);
                super::working::forget_stream(g);
            }
        });
    });
}

/// `assistant_begin {source?, conversation?, dry_run?}`: the talk key went down. Starts her process and says
/// "listening"; the words follow with `assistant_turn` on the same conversation.
pub fn begin(d: &Arc<Daemon>, id: u64, p: &Map<String, Value>, tx: &Tx) -> Value {
    reaper(d);
    super::director::begin(d, id, p, tx)
}

/// The ears heard nothing to act on (A17.4, D39): the Island says so with what was heard, and nothing runs (no model).
pub fn not_heard(conv: i64, heard: &str, why: &str) {
    let mut convs = lock(&ENGINE.convs);
    let Some(c) = convs.get_mut(&conv) else {
        return;
    };
    if c.busy {
        return;
    }
    let mut t = Turn::new(c.n + 1, "voice", heard, false);
    t.state = State::Error;
    t.error = Some(("not_heard".into(), why.into()));
    let saved = c.turn.replace(t);
    emit(
        c,
        "error",
        json!({"heard": heard, "error": {"code": "not_heard", "message": why}}),
    );
    c.turn = saved;
}

/// `assistant_released {conversation}`: the talk key went up. The turn that follows (once the words are heard) measures
/// its timings from here, as the person feels them.
pub fn released(d: &Arc<Daemon>, id: u64, p: &Map<String, Value>) -> Value {
    let Some(conv) = p.get("conversation").and_then(Value::as_i64) else {
        return bad(id, "\"conversation\" is required");
    };
    let mut convs = lock(&ENGINE.convs);
    let Some(c) = convs.get_mut(&conv) else {
        return proto::err(
            Some(id),
            Code::NotFound,
            "that conversation is over; start a new one",
        );
    };
    let t = Instant::now();
    c.released = Some(t);
    c.last_used = t;
    drop(convs);
    // The console's fresh card: her ears are on it (A28.1).
    console_listening(Some("hearing"));
    // A short falling sound at once: she has it and is thinking (with her voice off too: it is the mic closing).
    if chime(d, true) {
        journal_earcon(d, conv, t, true);
    }
    proto::ok(id, json!({"conversation": conv, "said": "Got it."}))
}

/// Plays the key-down (rising) or key-up (falling) sound; whether it played.
pub(super) fn chime(d: &Daemon, up: bool) -> bool {
    if crate::capture::get().recording() || mouth::Paced::from_env().is_some() {
        return mouth::Paced::from_env().is_some();
    }
    crate::clips::earcon(d, up).is_some_and(|p| crate::voice_ops::chime(&p).is_ok())
}

/// The key-up earcon in the journal: it is the turn's first sound (`t` is when it started; it lasts 160 ms).
pub(super) fn journal_earcon(d: &Arc<Daemon>, conv: i64, t: Instant, up: bool) {
    let turn = lock(&ENGINE.convs).get(&conv).map_or(1, |c| c.n + 1);
    let meta = mouth::Meta {
        conv,
        turn,
        slot: slot::EARCON,
        cell: None,
        t0: t,
        situation: json!({"key": if up { "up" } else { "down" }}),
        mood: None,
        style: None,
        sound: None,
    };
    if up {
        (journal(d.clone()))(mouth::Record {
            meta,
            text: String::new(),
            queued: t,
            started: Some(t),
            ended: t + Duration::from_millis(160),
            outcome: mouth::Outcome::Said,
            played_chars: 0,
        });
    }
}

/// `assistant_stats {days?, conversations?}`: how she has sounded (repetition, acknowledgements, timings, model
/// requests), from what she said; no model.
pub fn stats_op(d: &Daemon, id: u64, p: &Map<String, Value>) -> Value {
    let conversations: Vec<i64> = p
        .get("conversations")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let days = p
        .get("days")
        .and_then(Value::as_i64)
        .unwrap_or(7)
        .clamp(1, 90);
    let f = stats::Filter {
        conversations,
        since: now() - days * 86_400,
    };
    let db = d.db();
    let mut r = stats::compute(&db, &f);
    if p.get("turns") == Some(&json!(true)) {
        r["per_turn"] = json!(stats::per_turn(&db, &f));
    }
    proto::ok(id, r)
}

/// `assistant_turn {text, conversation?, source?, context?, speak?, dry_run?}`: replies `{conversation, turn}`, then
/// streams the turn's events on this connection.
pub fn turn(d: &Arc<Daemon>, id: u64, p: &Map<String, Value>, tx: &Tx) -> Value {
    let Some(text) = p
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
    else {
        return bad(id, "\"text\" (what the person said or typed) is required");
    };
    if text.chars().count() > 2000 {
        return bad(id, "A request is at most 2000 characters.");
    }
    let source = p.get("source").and_then(Value::as_str).unwrap_or("typed");
    if !matches!(
        source,
        "voice" | "typed" | "cli" | "phone" | "phone_voice" | "phone_shortcut"
    ) {
        return bad(
            id,
            "\"source\" is voice, typed, cli, phone, phone_voice or phone_shortcut",
        );
    }
    spoke_now();
    // Every request goes to her, as heard; the host keeps only the yes/no gate (A22).
    super::director::turn(d, id, text, source, p, tx)
}

/// One op run as the person (the fast path, a confirmation, an undo): `Ok` is its reply.
pub(super) fn run_op(
    d: &Arc<Daemon>,
    target: Target,
    op: &str,
    params: Value,
) -> Result<Value, (String, String)> {
    let params = match params {
        Value::Object(o) => o,
        _ => Map::new(),
    };
    match target {
        Target::Katniss => {
            let (dummy, _rx) = tokio::sync::mpsc::unbounded_channel();
            let r = crate::server::handle(
                d,
                &Request {
                    id: 0,
                    op: op.into(),
                    params: params.clone(),
                },
                &dummy,
            );
            if r["ok"] == json!(true) {
                let mut r = r;
                if r.get("said").is_none() {
                    let today = d.clock.day_key(now());
                    if let Some(s) = crate::said::said(op, &params, &r, &today) {
                        r["said"] = json!(s);
                    }
                }
                Ok(r)
            } else {
                Err((
                    r["error"]["code"]
                        .as_str()
                        .unwrap_or("internal")
                        .to_string(),
                    r["error"]["message"]
                        .as_str()
                        .unwrap_or("it failed")
                        .to_string(),
                ))
            }
        }
        Target::Panel => {
            let mut call = Map::new();
            call.insert("op".into(), json!(op));
            call.insert("params".into(), Value::Object(params));
            super::panel_call(&call).map_err(|e| ("not_ready".to_string(), e))
        }
    }
}

/// Turns started, any conversation (the clock of the style rate limit).
static TURNS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
/// The turn her last styled sentence was in, and how many turns apart two are at least ("at most one turn in four or
/// five", the research's rate limit for expressive moves; the human: "only tastefully, not always").
static LAST_STYLE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-100);
const STYLE_EVERY: i64 = 4;

/// Whether anything of hers (her own words, not the acknowledgement) was said or queued in this turn already.
pub(super) fn spoke_before(conv: i64) -> bool {
    lock(&ENGINE.convs)
        .get(&conv)
        .and_then(|c| c.turn.as_ref())
        .is_some_and(|t| !t.steps.is_empty() || t.reply_sentences > 0)
}

/// Whether a sentence of this turn may keep the style she gave it: the style voice is there, no sentence of this
/// turn has one, and none of the last few turns did. Claims it when so.
pub(super) fn claim_style(d: &Daemon, conv: i64) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    if !crate::clips::styles_available(d) {
        return false;
    }
    let mut convs = lock(&ENGINE.convs);
    let Some(t) = convs.get_mut(&conv).and_then(|c| c.turn.as_mut()) else {
        return false;
    };
    // The turns apart hold for the Qwen personas (D54); the voice "with emotion" is the person's own choice to hear
    // her moods (D63): one styled sentence an answer, any answer.
    let gap = if matches!(
        crate::voice_ops::chosen(d).engine,
        katniss_core::voices::Engine::Phonon { emotion: true, .. }
    ) {
        0
    } else {
        STYLE_EVERY
    };
    if t.style_used || t.n_global < LAST_STYLE.load(SeqCst) + gap {
        return false;
    }
    t.style_used = true;
    LAST_STYLE.store(t.n_global, SeqCst);
    true
}

/// Whether a sentence of this turn may keep the sound she gave it: her voice has a sound bank and no sentence of this
/// turn has one (at most one an answer, D63). Claims it when so.
pub(super) fn claim_sound(d: &Daemon, conv: i64) -> bool {
    if !crate::clips::sounds_available(d) {
        return false;
    }
    let mut convs = lock(&ENGINE.convs);
    let Some(t) = convs.get_mut(&conv).and_then(|c| c.turn.as_mut()) else {
        return false;
    };
    if t.sound_used {
        return false;
    }
    t.sound_used = true;
    true
}

/// Says one line of conversation `conv`'s current turn: not when the turn doesn't speak or was stopped, and not when
/// it mostly repeats a line already said in this turn (each thing once; it is still on the screen). Whether it was
/// queued.
#[allow(clippy::too_many_arguments)]
pub(super) fn say_line(
    d: &Arc<Daemon>,
    conv: i64,
    kind: Kind,
    slot_name: &'static str,
    text: &str,
    mood: Option<&str>,
    cell: Option<mouth::SlotCell>,
    situation: Value,
) -> bool {
    // No tag is ever spoken: a style travels in `situation`, sound effects are not used (the human: not worth the
    // speed).
    let text = katniss_llm::assistant::spoken(&speech::plain(text));
    if text.is_empty() {
        return false;
    }
    // A long line goes sentence by sentence: the first starts sooner (a voice that renders a line whole waits for
    // all of it), and the next is rendered while the first plays.
    if kind != Kind::Ack {
        let mut sp = speech::Splitter::default();
        let mut parts = sp.feed(&text);
        parts.extend(sp.flush());
        if parts.len() > 1 {
            for p in parts.iter().skip(1) {
                mouth(d).prepare(&p.text, mood, None);
            }
            let mut any = false;
            let mut situation = situation;
            for p in parts {
                any |= say_line(
                    d,
                    conv,
                    kind,
                    slot_name,
                    &p.text,
                    mood,
                    cell.clone(),
                    situation.clone(),
                );
                // Its sound goes before the first part only.
                if let Some(o) = situation.as_object_mut() {
                    o.remove("sound");
                }
            }
            return any;
        }
    }
    {
        let mut convs = lock(&ENGINE.convs);
        let Some(t) = convs.get_mut(&conv).and_then(|c| c.turn.as_mut()) else {
            return unsaid(conv, slot_name, &text, "no turn");
        };
        if !t.speak || t.stopped {
            let why = if t.stopped { "stopped" } else { "not spoken" };
            return unsaid(conv, slot_name, &text, why);
        }
        // Two streams thinking: only the one the person spoke to last says its steps and host lines (A18.4).
        let minor = matches!(kind, Kind::Ack)
            || matches!(
                slot_name,
                slot::STEP | slot::HOST | slot::PARTIAL | slot::STILL
            ) && cell
                .as_ref()
                .is_none_or(|c| *c.lock().unwrap_or_else(|e| e.into_inner()) == slot::STEP);
        if minor && *lock(&FOCUS) != conv && *lock(&FOCUS) != 0 {
            return unsaid(conv, slot_name, &text, "another stream has the person");
        }
        let words = speech::plain(&text);
        if words.is_empty() || kind != Kind::Ack && speech::repeats(&words, &t.said) {
            return unsaid(conv, slot_name, &text, "repeats a line");
        }
        let answer = matches!(
            slot_name,
            slot::REPLY | slot::CONFIRM | slot::ERROR | slot::QUESTION
        ) || cell.is_some();
        if answer && slot_name != slot::ERROR && speech::restates_refusal(&text, &t.refused) {
            return unsaid(conv, slot_name, &text, "restates a refusal");
        }
        if slot_name == slot::ERROR && situation["early"] == json!(true) {
            t.refused.push(text.clone());
        }
        // Every sentence of her spoken part is said: what shows as her words is what is heard (A29, the human,
        // 2026-12-01: "the text has words which voice does not speak"; a cap at three dropped her closing question).
        // Her prompt keeps it to one to three short sentences; the rest of an answer is the screen's.
        if matches!(slot_name, slot::REPLY | slot::CONFIRM) && cell.is_none()
            || cell.as_ref().is_some_and(|c| {
                matches!(
                    *c.lock().unwrap_or_else(|e| e.into_inner()),
                    slot::REPLY | slot::CONFIRM
                )
            })
        {
            t.reply_sentences += 1;
        }
        t.said.push(words);
    }
    // The tab she speaks for is the one in front (the human, 2026-11-29: "when speaking results about a tab it does
    // not show that tab"), unless the person switched tabs themselves a moment ago.
    if matches!(
        slot_name,
        slot::REPLY | slot::CONFIRM | slot::QUESTION | slot::ERROR
    ) {
        front_for_answer(conv);
    }
    let style = situation["style"]
        .as_str()
        .filter(|st| katniss_core::voices::is_style(st))
        .map(str::to_string);
    let sound = situation["sound"]
        .as_str()
        .filter(|s| katniss_core::voices::is_sound(s))
        .map(str::to_string);
    let mut m = meta(conv, slot_name, situation);
    m.mood = mood.map(str::to_string);
    m.style = style;
    m.sound = sound;
    m.cell = cell;
    let mut line = mouth::Line::new(kind, &text).of(m);
    if matches!(kind, Kind::Speech | Kind::Reply) {
        // The console follows it: her words show as they are heard (D57 (1)).
        let track = mouth::Track::default();
        if let Some(t) = lock(&ENGINE.convs)
            .get_mut(&conv)
            .and_then(|c| c.turn.as_mut())
        {
            t.voiced.push(Voiced {
                text: text.clone(),
                track: track.clone(),
            });
        }
        line.track = Some(track);
    }
    mouth(d).say(line)
}

/// What the host answered a spoken request (a tab shown, the console folded, a filter, a refusal), said aloud: the
/// person spoke and may not be looking (real use, 2026-11-29: "Okay.", "Here." and refusals were only on screen).
pub fn say_host(d: &Arc<Daemon>, conv: i64, text: &str) {
    if !config(d).assistant.speak {
        return;
    }
    let text = katniss_llm::assistant::spoken(&speech::plain(text));
    if text.is_empty() {
        return;
    }
    let m = meta(conv, slot::HOST, json!({"host": true}));
    mouth(d).say(mouth::Line::new(Kind::Speech, &text).of(m));
}

/// A line she won't say, and why: traced, so a silent turn can be explained (2026-11-29: two turns were silent and
/// nothing said why).
fn unsaid(conv: i64, slot_name: &str, text: &str, why: &str) -> bool {
    crate::trace::ev(
        "voice",
        "unsaid",
        json!({"conv": conv, "slot": slot_name, "why": why, "words": text.chars().take(60).collect::<String>()}),
    );
    false
}

/// Brings the stream she is answering for to the front of her console, unless the person chose a tab in the last 8 s.
fn front_for_answer(conv: i64) {
    if console_set_in(conv) {
        return;
    }
    let has_tab = lock(&ENGINE.convs)
        .get(&conv)
        .is_some_and(|c| c.turn.is_some() && !c.host_only && !c.session);
    let chose_lately = lock(&LAST_SWITCH).is_some_and(|t| t.elapsed() < Duration::from_secs(8));
    if has_tab && *lock(&VISIBLE) == conv {
        // Already in front: what she asks now holds the floor.
        if let Some(i) = super::floor::of_stream(conv) {
            super::floor::said(i.id);
        }
        return;
    }
    if has_tab && !chose_lately {
        *lock(&VISIBLE) = conv;
        {
            let mut st = lock(&CONSOLE);
            st.overview = false;
            st.hidden = false;
            st.closed.retain(|c| *c != conv);
        }
        mark_seen(conv);
        // What you see is what a yes confirms (D55 (5)): the tab she speaks for holds the floor now.
        match super::floor::of_stream(conv) {
            Some(i) => super::floor::said(i.id),
            None => super::floor::release(),
        }
        attention_changed();
    }
}

pub(super) fn slot_of(state: State) -> &'static str {
    match state {
        State::Asking => slot::QUESTION,
        State::Confirm => slot::CONFIRM,
        State::Error => slot::ERROR,
        _ => slot::REPLY,
    }
}

/// Ends the turn in `state`: the outcome is sent at once (nothing waits for her voice), and `say` is spoken unless
/// it already was, sentence by sentence as she wrote it. A turn the person already has the outcome of (her question,
/// asked as soon as she asked it) sends nothing more.
pub(super) fn finish(d: &Arc<Daemon>, conv: i64, state: State, say: String, screen: String) {
    let say = speech::untag(&say);
    // Two streams in flight: each reply opens with what it is about ("About Jazer: …", A18.4), built by the host.
    let say = with_opener(d, conv, say);
    let shown = speech::plain(&say);
    let (speak, settled) = {
        let mut convs = lock(&ENGINE.convs);
        let Some(c) = convs.get_mut(&conv) else {
            return;
        };
        let Some(t) = c.turn.as_mut() else {
            return;
        };
        if !t.settled || t.say.is_empty() {
            t.say = shown.clone();
        }
        // Kept as written (A21.3): Markdown and blocks, for her console.
        t.screen = screen.trim().to_string();
        t.mark("outcome_ms");
        if t.stopped {
            t.state = State::Done;
            return;
        }
        (t.speak && !say.is_empty() && !t.reply_spoken, t.settled)
    };
    if speak {
        let (mood, text) = speech::strip_mood(&say);
        say_line(
            d,
            conv,
            Kind::Reply,
            slot_of(state),
            &text,
            mood,
            None,
            json!({}),
        );
    }
    if settled {
        let mut convs = lock(&ENGINE.convs);
        if let Some(t) = convs.get_mut(&conv).and_then(|c| c.turn.as_mut()) {
            t.state = state;
            t.mark("final_ms");
        }
        return;
    }
    let kind = match state {
        State::Asking => "question",
        State::Confirm => "proposal",
        State::Error => "error",
        _ => "done",
    };
    let extra = {
        let convs = lock(&ENGINE.convs);
        convs
            .get(&conv)
            .and_then(|c| c.turn.as_ref())
            .map(|t| {
                json!({"say": t.say, "screen": t.screen, "heard": t.heard,
                "show": super::show::public(&t.show),
                "proposals": t.proposals.iter().map(Proposal::json).collect::<Vec<_>>(),
                "did": t.did.iter().map(|x| json!({"said": x.said, "undo": x.undo})).collect::<Vec<_>>(),
                "error": t.error.as_ref().map(|e| json!({"code": e.0, "message": e.1}))})
            })
            .unwrap_or_default()
    };
    // The row says the turn was answered before the person can see the answer, so a stop right after it cannot leave the
    // turn open and have it told as lost (assistant/lost.rs).
    let answered = lock(&ENGINE.convs)
        .get(&conv)
        .and_then(|c| c.turn.clone())
        .filter(|t| t.row != 0)
        .map(|mut t| {
            t.state = state;
            t
        });
    if let Some(t) = answered {
        save(d, conv, &t);
    }
    // The floor changes before the person can see the outcome: a yes sent the moment the preview shows must find it.
    take_floor(conv, state);
    update(conv, kind, extra, |t| {
        t.state = state;
        t.mark("final_ms");
    });
    attention_changed();
}

/// A turn ended waiting for the person (a preview): it takes the floor; ended otherwise, what it waited for is gone.
pub(super) fn take_floor(conv: i64, state: State) {
    let item = {
        let convs = lock(&ENGINE.convs);
        convs.get(&conv).and_then(|c| c.turn.as_ref()).map(|t| {
            let title = match t.proposals.as_slice() {
                [one] => one.title().to_string(),
                [] => String::new(),
                many => format!(
                    "{} previews: {}",
                    many.len(),
                    many.iter()
                        .map(Proposal::title)
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            };
            (title, t.say.clone(), t.proposals.is_empty())
        })
    };
    match (state, item) {
        (State::Confirm, Some((title, say, false))) => {
            let title = DAEMON.get().map_or(title.clone(), |d| named(d, &title));
            super::floor::put(Some(conv), super::floor::Kind::Preview, &title, &say);
        }
        (State::Asking, _) => {}
        _ => super::floor::remove_stream(conv),
    }
}

/// A preview's title as a person says it: the Slack ids of people she follows become their first names ("Message
/// U07ROBIN" → "Message Robin"), so "the Robin one" picks it and the Island reads well.
fn named(d: &Daemon, title: &str) -> String {
    let people: Vec<(String, String)> = d
        .db()
        .prepare("SELECT ref, COALESCE(label, ref) FROM selections WHERE integration = 'slack' AND kind = 'person'")
        .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .unwrap_or_default();
    let mut t = title.to_string();
    for (id, label) in people {
        if !id.is_empty() && t.contains(&id) {
            let first = label
                .split_whitespace()
                .next()
                .unwrap_or(&label)
                .to_string();
            t = t.replace(&id, &first);
        }
    }
    t
}

/// The reply's subject opener, when another stream is in flight (thinking, or its lines playing or waiting).
fn with_opener(d: &Arc<Daemon>, conv: i64, say: String) -> String {
    if say.trim().is_empty() {
        return say;
    }
    let (subject, others) = {
        let convs = lock(&ENGINE.convs);
        let subject = convs.get(&conv).and_then(|c| c.subject.clone());
        let others = convs
            .values()
            .any(|c| c.id != conv && c.busy && c.turn.as_ref().is_some_and(|t| !t.settled));
        (subject, others)
    };
    let voiced = MOUTH
        .get()
        .is_some_and(|m| m.streams().iter().any(|s| *s != conv && *s != 0));
    let _ = d;
    match subject {
        Some(s) if others || voiced => {
            let o = orchestra::opener(&s);
            if say
                .to_lowercase()
                .starts_with(&o.to_lowercase().trim_end_matches(':').to_string())
            {
                say
            } else {
                format!("{o} {say}")
            }
        }
        _ => say,
    }
}

pub(super) fn fail(d: &Arc<Daemon>, conv: i64, code: &str, words: &str) {
    update(conv, "state", json!({}), |t| {
        t.error = Some((code.into(), words.into()));
    });
    finish(d, conv, State::Error, words.into(), String::new());
}

/// Keeps a change she made on the current turn, and its undo on the conversation.
pub(super) fn did(conv: i64, said: String, u: Option<Undo>) {
    let mut convs = lock(&ENGINE.convs);
    let Some(c) = convs.get_mut(&conv) else {
        return;
    };
    let n = c.turn.as_ref().map_or(0, |t| t.n);
    let label = u.as_ref().map(|u| u.label.clone());
    if let Some(u) = u {
        c.undos.push((n, Instant::now(), u));
    }
    if let Some(t) = c.turn.as_mut() {
        t.did.push(Did {
            said,
            undo: label,
            at: Instant::now(),
        });
    }
}

/// Undoes the changes of the newest turn that still has any (within the window), newest first; the words to say.
fn undo_last(d: &Arc<Daemon>, conv: i64) -> Result<String, String> {
    let (undos, undone_turn): (Vec<Undo>, i64) = {
        let mut convs = lock(&ENGINE.convs);
        let c = convs
            .get_mut(&conv)
            .ok_or("There's nothing I can undo now.")?;
        let window = Duration::from_secs(undo::WINDOW_SECS);
        c.undos.retain(|(_, at, _)| at.elapsed() < window);
        let Some(last) = c.undos.iter().map(|(n, ..)| *n).max() else {
            return Err("There's nothing I can undo now.".into());
        };
        let (take, keep): (Vec<_>, Vec<_>) = c.undos.drain(..).partition(|(n, ..)| *n == last);
        c.undos = keep;
        if let Some(t) = c.turn.as_mut().filter(|t| t.n == last) {
            for x in &mut t.did {
                x.undo = None;
            }
        }
        (take.into_iter().rev().map(|(_, _, u)| u).collect(), last)
    };
    let mut done = Vec::new();
    for u in &undos {
        match run_op(d, u.target, &u.op, u.params.clone()) {
            Ok(_) => done.push(u.label.clone()),
            Err((_, why)) => return Err(format!("I couldn't undo it: {why}")),
        }
    }
    // What the person took back is something she learns from (D73): the op, and the turn it was about.
    if let Some(first) = undos.first() {
        let db = d.db();
        let turn: Option<i64> = db
            .query_row(
                "SELECT id FROM assistant_turns WHERE conversation = ?1 AND n = ?2",
                rusqlite::params![conv, undone_turn],
                |r| r.get(0),
            )
            .ok();
        let mut e = katniss_core::learn::NewEvent::person(
            "undo",
            &format!("undo:{conv}:{undone_turn}"),
            now(),
        )
        .capability(&first.op)
        .outcome("undone")
        .detail(&done.join("; "));
        if let Some(turn) = turn {
            e = e.context(json!({"turn": turn}));
        }
        let _ = katniss_core::learn::record(&db, &e);
    }
    if let Some(c) = lock(&ENGINE.convs).get_mut(&conv) {
        c.notes.push(format!(
            "The person undid what I changed: {}.",
            done.join(", ")
        ));
    }
    Ok(format!("Undone: {}.", done.join(", ")))
}

// ---- streams, orchestrated (A18.3) ------------------------------------------------------------------------------

/// "drop the Slack one": the stream ends, its preview is discarded, and she says so.
fn drop_stream(d: &Arc<Daemon>, conv: i64) -> String {
    let c = lock(&ENGINE.convs).remove(&conv);
    let Some(mut c) = c else {
        return "That one is already gone.".into();
    };
    let mut gone = Vec::new();
    for pr in c
        .turn
        .as_ref()
        .map(|t| t.proposals.clone())
        .unwrap_or_default()
    {
        gone.push(pr.title().to_string());
        match pr {
            Proposal::Pending { action, .. } => {
                let _ = run_op(
                    d,
                    Target::Katniss,
                    "pending_discard",
                    json!({"action": action}),
                );
            }
            Proposal::Held { held, .. } => {
                let _ = super::take(held);
            }
            Proposal::Arm { task, .. } => {
                let _ = run_op(d, Target::Katniss, "task_cancel", json!({"task": task}));
            }
        }
    }
    if let Some(t) = c.turn.as_mut() {
        t.stopped = true;
    }
    super::floor::remove_stream(conv);
    super::working::forget_stream(conv);
    attention_changed();
    let what = c.subject.unwrap_or_else(|| "that one".into());
    if gone.is_empty() {
        format!("Dropped {what}.")
    } else {
        format!("Dropped {what}; nothing was sent.")
    }
}

/// `assistant_note {stream, text}` from her `stream_note` tool: a fact for another stream, read with its next message.
pub fn note(conv: i64, p: &Map<String, Value>) -> Result<Value, String> {
    let to = p
        .get("stream")
        .and_then(Value::as_i64)
        .ok_or("\"stream\" is required")?;
    let text = p
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or("\"text\" is required")?;
    let mut convs = lock(&ENGINE.convs);
    let c = convs.get_mut(&to).ok_or("that stream has ended")?;
    c.notes
        .push(format!("A note from stream {conv}: {}", redacted(text)));
    Ok(json!({"noted": true}))
}

/// `assistant_drop {conversation}`: the person ends one of her streams (the Assistant view's End, "drop the Slack one").
pub fn drop_op(d: &Arc<Daemon>, id: u64, p: &Map<String, Value>) -> Value {
    let Some(conv) = p.get("conversation").and_then(Value::as_i64) else {
        return bad(id, "\"conversation\" is required");
    };
    let said = drop_stream(d, conv);
    proto::ok(id, json!({"conversation": conv, "said": said}))
}

/// `attention_list`: what she is doing and what waits for the person, as one short spoken list (A18.1 scenario 4).
pub fn attention_list(d: &Arc<Daemon>) -> crate::ops::OpResult {
    let a = attention();
    let mut parts: Vec<String> = Vec::new();
    // Not the stream asking "what are you doing?" (it counted itself as "working on a request", real use 2026-11-29),
    // nor streams only the host answered.
    let (host_only, focus) = {
        let convs = lock(&ENGINE.convs);
        let h: Vec<i64> = convs
            .values()
            .filter(|c| c.host_only)
            .map(|c| c.id)
            .collect();
        (h, *lock(&FOCUS))
    };
    let streams: Vec<Value> = a["streams"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| {
            !s["conversation"]
                .as_i64()
                .is_some_and(|c| host_only.contains(&c) || c == focus)
        })
        .collect();
    let open: Vec<String> = {
        let convs = lock(&ENGINE.convs);
        streams
            .iter()
            .filter(|s| s["thinking"] != json!(true))
            .filter_map(|s| convs.get(&s["conversation"].as_i64()?).map(tab_title))
            .take(4)
            .collect()
    };
    let thinking: Vec<String> = streams
        .iter()
        .filter(|s| s["thinking"] == json!(true))
        .map(|s| {
            s["subject"]
                .as_str()
                .map_or_else(|| "a request".to_string(), |x| x.to_string())
        })
        .collect();
    if !thinking.is_empty() {
        parts.push(format!("working on {}", super::tasks::join_and(&thinking)));
    }
    let mut waits: Vec<String> = Vec::new();
    if let Some(f) = a["floor"]["title"].as_str() {
        waits.push(f.to_string());
    }
    for w in a["waiting"].as_array().into_iter().flatten() {
        if let Some(t) = w["title"].as_str() {
            waits.push(t.to_string());
        }
    }
    let live = super::tasks::list(&d.db(), super::tasks::LIVE);
    let watching: Vec<String> = live
        .iter()
        .filter(|t| t.kind != "draft")
        .take(3)
        .map(super::tasks::spoken_task)
        .collect();
    if !watching.is_empty() {
        parts.push(super::tasks::join_and(&watching));
    }
    if let Some(dr) = live.iter().find(|t| t.kind == "draft") {
        parts.push(format!("a draft for {}", dr.name()));
    }
    let mut said = if parts.is_empty() {
        "Nothing is running right now.".to_string()
    } else {
        format!("I'm {}.", super::tasks::join_and(&parts))
    };
    if !open.is_empty() {
        said.push_str(&format!(
            " Open: {}.",
            super::tasks::join_and(&open.iter().map(|t| t.to_lowercase()).collect::<Vec<_>>())
        ));
    }
    match waits.len() {
        0 => {}
        1 => said.push_str(&format!(" Waiting for you: {}.", waits[0])),
        n => said.push_str(&format!(
            " {} things wait for you: {}.",
            super::tasks::number_word(n),
            super::tasks::join_and(&waits)
        )),
    }
    let n = a["news"].as_i64().unwrap_or(0) + a["missed"].as_i64().unwrap_or(0);
    if n > 0 {
        said.push_str(&format!(
            " And {} unheard; ask what you missed.",
            if n == 1 {
                "one thing".to_string()
            } else {
                format!("{n} things")
            }
        ));
    }
    Ok(json!({"attention": a, "count": waits.len(), "said": said}))
}

/// `attention_next`: the floor moves to the next waiting item, which is said.
pub fn attention_next(d: &Arc<Daemon>) -> crate::ops::OpResult {
    match super::floor::next() {
        Some(i) => {
            let line = format!("{}: {}", super::tasks::capital(&i.title), i.ask);
            let _ = say_news(d, &line, i.stream, Some(i.id));
            attention_changed();
            Ok(json!({"item": i.id, "conversation": i.stream, "title": i.title, "said": line}))
        }
        None => Ok(json!({"said": "Nothing else is waiting."})),
    }
}

// ---- cards: host operations on what is shown (A21.6) --------------------------------------------------------------

/// The stream whose card is in view: the console's visible tab (`console_show`), else the one spoken to last.
pub(super) static VISIBLE: Mutex<i64> = Mutex::new(0);

pub fn visible_stream() -> i64 {
    let v = *lock(&VISIBLE);
    if v != 0 && lock(&ENGINE.convs).contains_key(&v) {
        v
    } else {
        *lock(&FOCUS)
    }
}

/// The index of the newest `results` block of a stream's card.
fn results_at(card: &[Value]) -> Option<usize> {
    card.iter().rposition(|b| b["type"] == "results")
}

/// The card's rows, as her context (V4: "the third one", "that issue" resolve without a search).
pub(super) fn card_text(conv: i64) -> String {
    let convs = lock(&ENGINE.convs);
    let Some(c) = convs.get(&conv) else {
        return String::new();
    };
    let Some(i) = results_at(&c.card) else {
        return String::new();
    };
    let b = &c.card[i];
    let rows: Vec<String> = b["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .enumerate()
        .map(|(n, r)| format!("{}. {}", n + 1, r["said"].as_str().unwrap_or("")))
        .collect();
    format!(
        "On the person's screen now, \"{}\" ({} of {} rows, in this order): {}.\n",
        b["title"].as_str().unwrap_or(""),
        b["matched"],
        b["total"],
        rows.join("; ")
    )
}

/// `card_filter`, `card_sort`, `card_reset`, `card_more`, `card_read`, `card_select` on the visible card.
pub fn card_op(d: &Arc<Daemon>, op: &str, p: &Map<String, Value>) -> crate::ops::OpResult {
    use super::show;
    let conv = p
        .get("stream")
        .and_then(Value::as_i64)
        .unwrap_or_else(visible_stream);
    let today = d.clock.day_key(now());
    let mut convs = lock(&ENGINE.convs);
    let t = convs.get_mut(&conv).ok_or((
        Code::NotFound,
        "Nothing is on screen to change.".to_string(),
    ))?;
    let i =
        results_at(&t.card).ok_or((Code::NotFound, "There's no table on screen.".to_string()))?;
    let b = t.card[i].clone();
    let base: Vec<Value> = b["base"].as_array().cloned().unwrap_or_default();
    let columns: Vec<String> = b["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str().map(str::to_string))
        .collect();
    let words = |n: usize| super::tasks::number_word(n).to_lowercase();
    let cur_where = b["where"].as_str().unwrap_or("").to_string();
    let cur_sort = b["sort"].as_str().map(str::to_string);
    let current = |w: &str, srt: Option<&String>| {
        let mut conds = show::parse_where(w);
        for c in &mut conds {
            if c.value.eq_ignore_ascii_case("today") {
                c.value = today.clone();
            }
        }
        show::apply(
            &base,
            &conds,
            srt.and_then(|x| show::parse_sort(x)).as_ref(),
        )
    };
    let row_said = |n: usize| -> Option<(String, Value)> {
        let r = b["rows"].get(n.checked_sub(1)?)?;
        Some((
            r["said"].as_str().unwrap_or("").to_string(),
            r["entity"].clone(),
        ))
    };
    let (new_where, new_sort, said): (String, Option<String>, String) = match op {
        "card_filter" => {
            let w = if let Some(w) = p.get("where").and_then(Value::as_str) {
                w.to_string()
            } else {
                let text = p
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_lowercase();
                if text.is_empty() {
                    return Err((Code::BadRequest, "Filter by what?".into()));
                }
                let due = columns.iter().find(|c| c.starts_with("due")).cloned();
                let status = columns
                    .iter()
                    .find(|c| *c == "status" || *c == "state")
                    .cloned();
                // Status in words: "not started yet" is To Do, "started" in progress, "finished" Done (by Jira's
                // status category, show::holds). Real use, 2026-11-29.
                let by_status = match text.trim_end_matches(" yet") {
                    "not started" | "to do" | "todo" | "new" | "unstarted" | "open" => {
                        Some("to do")
                    }
                    "in progress" | "started" | "ongoing" | "active" | "being worked on" => {
                        Some("in progress")
                    }
                    "done" | "finished" | "closed" | "completed" | "complete" => Some("done"),
                    _ => None,
                };
                if matches!(text.as_str(), "overdue" | "late" | "past due") && due.is_some() {
                    format!("{} < today", due.unwrap_or_default())
                } else if let (Some(v), Some(st)) = (by_status, status.as_ref()) {
                    format!("{st} = {v}")
                } else if let Some(st) = status.filter(|st| {
                    base.iter()
                        .any(|r| show::cell(r, st).to_lowercase().contains(&text))
                }) {
                    format!("{st} ~ {text}")
                } else {
                    let col = columns
                        .iter()
                        .find(|c| {
                            base.iter()
                                .any(|r| show::cell(r, c).to_lowercase().contains(&text))
                        })
                        .cloned()
                        .ok_or((
                            Code::NotFound,
                            format!("No row mentions \u{201c}{text}\u{201d}."),
                        ))?;
                    format!("{col} ~ {text}")
                }
            };
            // A new status replaces the one before ("the done ones" after the open ones), the rest adds up.
            let kept = if w.starts_with("status ") || w.starts_with("state ") {
                cur_where
                    .split(" and ")
                    .filter(|c| !c.starts_with("status ") && !c.starts_with("state "))
                    .collect::<Vec<_>>()
                    .join(" and ")
            } else {
                cur_where.clone()
            };
            let all = if kept.is_empty() {
                w.clone()
            } else {
                format!("{kept} and {w}")
            };
            let n = current(&all, cur_sort.as_ref()).len();
            // Of what was on screen, not of every row the tool returned ("Three of 35" when four were shown).
            let before = current(&cur_where, cur_sort.as_ref()).len();
            (
                all,
                cur_sort.clone(),
                format!("{} of {}.", super::tasks::capital(&words(n)), words(before)),
            )
        }
        "card_sort" => {
            let col = p
                .get("column")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let col = base
                .first()
                .and_then(|r| r.as_object())
                .and_then(|o| {
                    o.keys()
                        .find(|k| k.to_lowercase().starts_with(&col))
                        .cloned()
                })
                .ok_or((
                    Code::NotFound,
                    format!("The table has no \u{201c}{col}\u{201d}."),
                ))?;
            let desc = p.get("order").and_then(Value::as_str) == Some("desc");
            (
                cur_where.clone(),
                Some(format!("{col}{}", if desc { " desc" } else { "" })),
                format!("Sorted by {col}."),
            )
        }
        "card_reset" => {
            let w = b["first_where"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| cur_where.clone());
            let srt = b["first_sort"]
                .as_str()
                .map(str::to_string)
                .or(cur_sort.clone());
            let n = current(&w, srt.as_ref()).len();
            (w, srt, format!("All {} again.", words(n)))
        }
        "card_more" => (
            cur_where.clone(),
            cur_sort.clone(),
            "Showing all of them.".into(),
        ),
        "card_read" => {
            let n = p
                .get("rows")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 10) as usize;
            let lines: Vec<String> = (1..=n).filter_map(|k| row_said(k).map(|x| x.0)).collect();
            if lines.is_empty() {
                return Ok(json!({"said": "The table is empty."}));
            }
            return Ok(json!({"said": format!("{}.", lines.join(". ")), "read": lines.len()}));
        }
        "card_select" => {
            let n = p.get("row").and_then(Value::as_u64).unwrap_or(1) as usize;
            let (line, ent) =
                row_said(n).ok_or((Code::NotFound, format!("There's no row {n}.")))?;
            t.card[i]["selected"] = json!(n);
            drop(convs);
            if let Some(id) = ent["id"].as_str() {
                super::working::note(id, Some(conv), None, "selected on screen");
            }
            emit_card(conv);
            return Ok(json!({"row": n, "entity": ent, "said": line}));
        }
        other => return Err((Code::UnknownOp, format!("unknown card op {other:?}"))),
    };
    let shown = current(&new_where, new_sort.as_ref());
    let mut nb = show::results_block(
        b["from"].as_str().unwrap_or(""),
        b["title"].as_str().unwrap_or(""),
        &columns,
        &base,
        &shown,
        json!({"where": if new_where.is_empty() { Value::Null } else { json!(new_where) }, "sort": new_sort,
               "base": base, "first_where": b.get("first_where").cloned().unwrap_or_else(|| b["where"].clone()),
               "first_sort": b.get("first_sort").cloned().unwrap_or_else(|| b["sort"].clone())}),
    );
    if op == "card_filter" || op == "card_sort" {
        nb["changed"] = json!(op);
    }
    t.card[i] = nb;
    drop(convs);
    emit_card(conv);
    Ok(json!({"stream": conv, "matched": shown.len(), "said": said}))
}

/// A preview on a row was confirmed: the row changes where it is (A21.3's live cards, from what was sent; the store's
/// own sync confirms it later). A Jira move sets the issue's status.
fn patch_after(d: &Daemon, action: i64) {
    let payload: Option<String> = d
        .db()
        .query_row(
            "SELECT payload FROM pending_actions WHERE id = ?1 AND state = 'sent'",
            [action],
            |r| r.get(0),
        )
        .ok();
    let Some(pl) = payload.and_then(|p| serde_json::from_str::<Value>(&p).ok()) else {
        return;
    };
    let args = &pl["args"];
    let (key, to) = match pl["tool"].as_str() {
        Some("jira_transition") => (
            args["issue_key"].as_str().or_else(|| args["key"].as_str()),
            args["transition"]
                .as_str()
                .or_else(|| args["transition_name"].as_str())
                .or_else(|| args["status"].as_str()),
        ),
        _ => (pl["key"].as_str(), pl["to"].as_str()),
    };
    if let (Some(k), Some(t)) = (key, to) {
        patch_entity("jira", k, "status", t);
    }
}

/// A card's `where`, with `today` as today's date (the person's day, §1.3).
fn conds_of(w: &str) -> Vec<super::show::Cond> {
    let today = DAEMON.get().map(|d| d.clock.day_key(now()));
    let mut c = super::show::parse_where(w);
    for x in &mut c {
        if x.value.eq_ignore_ascii_case("today") {
            if let Some(t) = &today {
                x.value = t.clone();
            }
        }
    }
    c
}

/// Every card showing that entity takes the new value, its order and filter kept.
pub fn patch_entity(kind: &str, id: &str, field: &str, value: &str) {
    use super::show;
    let mut changed = Vec::new();
    {
        let mut convs = lock(&ENGINE.convs);
        for c in convs.values_mut() {
            for b in c.card.iter_mut().filter(|b| b["type"] == "results") {
                let mut base: Vec<Value> = b["base"].as_array().cloned().unwrap_or_default();
                let mut hit = false;
                for r in &mut base {
                    if show::entity_of(r).is_some_and(|e| e["kind"] == kind && e["id"] == id) {
                        r[field] = json!(value);
                        hit = true;
                    }
                }
                if !hit {
                    continue;
                }
                let columns: Vec<String> = b["columns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect();
                let conds = conds_of(b["where"].as_str().unwrap_or(""));
                let sort = b["sort"].as_str().and_then(show::parse_sort);
                let shown = show::apply(&base, &conds, sort.as_ref());
                let mut nb = show::results_block(
                    b["from"].as_str().unwrap_or(""),
                    b["title"].as_str().unwrap_or(""),
                    &columns,
                    &base,
                    &shown,
                    json!({"where": b["where"], "sort": b["sort"], "base": base, "first_where": b.get("first_where"),
                           "first_sort": b.get("first_sort"), "live": {"entity": {"kind": kind, "id": id}, "field": field}}),
                );
                if let Some(sel) = b.get("selected") {
                    nb["selected"] = sel.clone();
                }
                *b = nb;
                changed.push(c.id);
            }
        }
    }
    changed.dedup();
    for c in changed {
        emit_card(c);
    }
}

/// The visible card changed (filtered, sorted, a row selected): the console redraws it.
fn emit_card(conv: i64) {
    let mut convs = lock(&ENGINE.convs);
    let Some(c) = convs.get_mut(&conv) else {
        return;
    };
    let show = super::show::public(&c.card);
    emit(c, "card", json!({"show": show}));
}

// ---- her console (A21): tabs, the visible tab, the shape ----------------------------------------------------------

#[derive(Default)]
pub(super) struct ConsoleState {
    pub(super) overview: bool,
    pub(super) pinned: bool,
    pub(super) focus: bool,
    /// Width steps chosen by "bigger" / "smaller", per stream (0: by content).
    pub(super) size: HashMap<i64, i8>,
    /// The newest turn of each stream the person has seen (a tab counts "new" past it).
    pub(super) seen: HashMap<i64, i64>,
    pub(super) closed: Vec<i64>,
    /// Where the visible tab is scrolled, in pages up from the newest (0): "scroll up", "go to the top".
    pub(super) scroll: i64,
    /// Bumped on every scroll request, so the same position asked again still moves the view.
    pub(super) scroll_n: u64,
    /// Folded away ("hide", Esc, the close button, 45 s unused): everything above is kept, so it reopens where it was.
    pub(super) hidden: bool,
    /// When each tab was last in front (a finished tab closes by itself once it is neither used nor looked at).
    pub(super) shown_at: HashMap<i64, Instant>,
    /// Docked to the right edge, its width reserved so windows make room (A24, 1C); else under the bar.
    pub(super) docked: bool,
    /// The console's own text size, in steps of 10 % (A24: "bigger text"), and high contrast.
    pub(super) text_step: i8,
    pub(super) high_contrast: bool,
    /// What is typed in the console is answered aloud too (the typing line's switch; off: text only, D58 (5)).
    pub(super) typed_voice: bool,
    /// What the person attached for their next typed request (A24, D59): `{path, name, kind, bytes}`.
    pub(super) attachments: Vec<Value>,
    /// The talk key is held ("listening") or was let go and her ears are on it ("hearing"), before the turn exists:
    /// the console shows a fresh card for it at once (A28.1: a second request showed nothing until her answer).
    pub(super) listening: Option<(&'static str, Instant)>,
    /// Minimized, the person points at her pill: the console opens until the pointer leaves (A28.3; the panel's
    /// `console_state {peek}`).
    pub(super) peek: bool,
    /// Minimized (A28.3, `assistant.console_mini`): read from the setting once, then kept here; `None` reads it again.
    pub(super) mini: Option<bool>,
}

/// The minimized setting was changed elsewhere (Settings): the console reads it again.
pub fn console_mini_reload() {
    lock(&CONSOLE).mini = None;
    attention_changed();
}

fn mini_of(st: &mut ConsoleState) -> bool {
    if st.mini.is_none() {
        st.mini = DAEMON.get().map(|d| config(d).assistant.console_mini);
    }
    st.mini.unwrap_or(false)
}

/// The talk key's phase for the console's fresh card (A28.1): `Some("listening")` while held, `Some("hearing")` once let
/// go, `None` when the turn starts or nothing came of it. A phase not followed up within a minute is dropped.
pub fn console_listening(phase: Option<&'static str>) {
    {
        let mut st = lock(&CONSOLE);
        match phase {
            Some("hearing") if st.listening.is_none() => return,
            p => st.listening = p.map(|p| (p, Instant::now())),
        }
    }
    attention_changed();
}

/// Adds attachments for the next typed request (at most `attach::MAX_FILES`); how many there are now.
pub fn attach(found: Vec<Value>) -> usize {
    let mut st = lock(&CONSOLE);
    for a in found {
        if !st.attachments.iter().any(|x| x["path"] == a["path"]) {
            st.attachments.push(a);
        }
    }
    st.attachments.truncate(crate::attach::MAX_FILES);
    st.attachments.len()
}

/// Removes one attachment (by its place), or all.
pub fn detach(index: Option<usize>) {
    let mut st = lock(&CONSOLE);
    match index {
        Some(i) if i < st.attachments.len() => {
            st.attachments.remove(i);
        }
        Some(_) => {}
        None => st.attachments.clear(),
    }
}

/// The attachments for the request being sent now (taken: the next one starts empty).
pub fn take_attachments() -> Vec<String> {
    std::mem::take(&mut lock(&CONSOLE).attachments)
        .into_iter()
        .filter_map(|a| a["path"].as_str().map(str::to_string))
        .collect()
}

/// Whether the person closed this tab (a closed tab never comes back by itself).
pub(super) fn tab_closed(id: i64) -> bool {
    lock(&CONSOLE).closed.contains(&id)
}

/// Whether the console is open to type (focused under the bar, or docked): the talk key's tap then closes it.
pub fn console_open_to_type() -> bool {
    let st = lock(&CONSOLE);
    !st.hidden && (st.focus || st.docked)
}

/// Whether a request typed in the console is answered aloud (the typing line's switch).
pub fn typed_voice() -> bool {
    lock(&CONSOLE).typed_voice
}

/// What a turn did, as lines under its answer (A24): her local changes (with Undo while it can be undone), what ran
/// without a yes in text mode, what she answered for the person, and what the person's own yes ran.
fn receipts(t: &Turn) -> Vec<Value> {
    let mut out = Vec::new();
    let open = t.undoable();
    for d in &t.did {
        out.push(json!({"kind": "local", "title": d.said, "undo": open && d.undo.is_some()}));
    }
    for key in ["ran_typed", "confirmed"] {
        for r in t
            .timing
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let titles: Vec<&str> = r["titles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            out.push(
                json!({"kind": if r["failed"] == json!(true) { "failed" } else { "sent" },
                            "title": titles.join("; "), "detail": r["said"], "undo": false}),
            );
        }
    }
    if let Some(a) = t.timing.get("answered_preview") {
        let titles: Vec<&str> = a["titles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        out.push(json!({"kind": if a["yes"] == json!(true) { "sent" } else { "dropped" },
                        "title": titles.join("; "), "detail": format!("You said: \"{}\"", a["words"].as_str().unwrap_or("")),
                        "undo": false}));
    }
    out
}

/// A finished tab closes by itself after this long unused and not looked at (the human, 2026-11-29: "finished tabs
/// should close on their own after a while"); an answer never seen stays longer.
const TAB_IDLE: Duration = Duration::from_secs(20 * 60);
const TAB_IDLE_UNSEEN: Duration = Duration::from_secs(60 * 60);

/// Whether a tab stays on the strip: what works, waits for the person or watches always does, as does the one in front;
/// a finished one until it has been quiet (unused and not shown) for `TAB_IDLE`, or `TAB_IDLE_UNSEEN` if its newest
/// answer was never seen. It isn't closed: a new request or an announcement brings it back.
fn tab_stays(
    busy: bool,
    front: bool,
    waits: bool,
    watched: bool,
    quiet: Duration,
    unseen: bool,
) -> bool {
    busy || front || waits || watched || quiet < if unseen { TAB_IDLE_UNSEEN } else { TAB_IDLE }
}

pub(super) static CONSOLE: LazyLock<Mutex<ConsoleState>> = LazyLock::new(Default::default);

pub(super) fn tab_title(c: &Conv) -> String {
    if c.topic {
        if let Some(t) = &c.title {
            return t.clone();
        }
    }
    if let Some(s) = &c.subject {
        let mut t = s.trim_start_matches("the ").to_string();
        if let Some(f) = t.get(..1) {
            t = f.to_uppercase() + &t[1..];
        }
        return t;
    }
    // No subject: the card's own title ("3 open in this sprint"), else the request's words.
    if let Some(t) = c
        .card
        .iter()
        .rev()
        .find(|b| b["type"] == "results")
        .and_then(|b| b["title"].as_str())
    {
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Some(t) = &c.title {
        return t.clone();
    }
    let words: Vec<String> = c
        .turn
        .as_ref()
        .map(|t| orchestra::content_words(&t.understood))
        .unwrap_or_default()
        .into_iter()
        .take(3)
        .collect();
    let t = words.join(" ");
    let mut t = if t.is_empty() {
        "Request".to_string()
    } else {
        t
    };
    if let Some(f) = t.get(..1) {
        t = f.to_uppercase() + &t[1..];
    }
    t
}

/// What the console shows now (`island-console`): drawn by the panel, every gesture an op (D40).
pub fn console_block() -> Value {
    let vis = visible_stream();
    if lock(&CONSOLE).hidden {
        return json!({"shape": "hidden", "visible": vis});
    }
    let waiting: Vec<(Option<i64>, String)> = {
        let mut v: Vec<(Option<i64>, String)> = super::floor::waiting()
            .into_iter()
            .map(|i| (i.stream, i.title))
            .collect();
        if let Some(h) = super::floor::holder() {
            v.push((h.stream, h.title));
        }
        v
    };
    let watched: Vec<i64> = DAEMON
        .get()
        .map(|d| {
            super::tasks::list(&d.db(), super::tasks::LIVE)
                .iter()
                .filter_map(|t| t.stream)
                .collect()
        })
        .unwrap_or_default();
    let mut st = lock(&CONSOLE);
    st.shown_at.insert(vis, Instant::now());
    let (mini, peek) = (mini_of(&mut st), st.peek);
    let convs = lock(&ENGINE.convs);
    let mut list: Vec<&Conv> = convs
        .values()
        .filter(|c| (c.turn.is_some() || c.manual) && !st.closed.contains(&c.id) && !c.session)
        .filter(|c| !c.host_only || c.id == vis || !c.card.is_empty())
        .filter(|c| {
            let quiet = st.shown_at.get(&c.id).map_or(c.last_used.elapsed(), |t| {
                t.elapsed().min(c.last_used.elapsed())
            });
            let n = c.turn.as_ref().map_or(0, |t| t.n);
            let unseen = c.id != vis && st.seen.get(&c.id).is_some_and(|s| n > *s);
            c.manual
                || tab_stays(
                    c.busy,
                    c.id == vis,
                    waiting.iter().any(|w| w.0 == Some(c.id)),
                    watched.contains(&c.id),
                    quiet,
                    unseen,
                )
        })
        .collect();
    list.sort_by_key(|c| c.id);
    let tabs: Vec<Value> = list
        .iter()
        .map(|c| {
            let t = c.turn.as_ref();
            let glyph = if c.busy && !t.is_some_and(|t| t.settled) {
                "thinking"
            } else if waiting.iter().any(|w| w.0 == Some(c.id)) {
                "needs"
            } else if t.is_some_and(|t| t.state == State::Error) {
                "failed"
            } else if watched.contains(&c.id) {
                "watch"
            } else {
                "done"
            };
            let n = t.map_or(0, |t| t.n);
            let fresh = c.id != vis && st.seen.get(&c.id).is_some_and(|s| n > *s);
            json!({"stream": c.id, "title": cut_words(&tab_title(c), 28), "glyph": glyph, "fresh": fresh,
                   "visible": c.id == vis})
        })
        .collect();
    let mut turns = Vec::new();
    let mut wide = false;
    // A closed tab shows nothing (A24: closing the last tab left its conversation on screen until a new one opened).
    if let Some(c) = convs.get(&vis).filter(|_| !st.closed.contains(&vis)) {
        // The conversation so far (A24): its earlier turns above, each with its own card (its tables fold in the
        // view); never the card of an earlier answer in place of the current one (2026-11-30: a new message showed
        // the first answer's table until it was done).
        for p in c.past.iter().rev().take(PAST_SHOWN).rev() {
            let step = (!p.tools.is_empty()).then(
                || json!({"text": format!("Checked {}", tools_words(&p.tools)), "live": false}),
            );
            turns.push(json!({"key": format!("g{}", p.n_global), "turn": p.n, "heard": p.understood, "lede": p.say, "state": p.state.word(),
                              "reveal": null, "step": step, "blocks": super::show::public(&p.show), "past": true,
                              "question": null, "choices": [], "buttons": [], "receipts": receipts(p)}));
        }
        if let Some(t) = c.turn.as_ref() {
            turns.push(turn_json(c, t, &mut wide));
        }
    }
    // A request on its way (A28.1): the talk key held or let go, or her turn running in the session before she has
    // named its topic. It is the newest card of the tab in front at once; once her topic is known it is that tab's own.
    let running = convs
        .values()
        .find(|c| c.session && c.busy && c.id != vis)
        .and_then(|c| c.turn.as_ref().map(|t| (c, t)))
        // News she weighs at a pause isn't the person's request: it shows only if she says it, in its topic.
        .filter(|(_, t)| t.source != "news");
    let fresh_on = running.is_some()
        || st.listening.is_some_and(|(p, at)| {
            at.elapsed() < Duration::from_secs(if p == "listening" { 65 } else { 15 })
        });
    if fresh_on {
        // What was in front is now behind the fresh card: an earlier turn.
        if let Some(last) = turns.last_mut() {
            last["past"] = json!(true);
        }
    }
    if let Some((c, t)) = running {
        turns.push(turn_json(c, t, &mut wide));
    } else if let Some((phase, at)) = st.listening.filter(|(p, at)| {
        at.elapsed() < Duration::from_secs(if *p == "listening" { 65 } else { 15 })
    }) {
        let _ = at;
        let next = TURNS.load(std::sync::atomic::Ordering::SeqCst) + 1;
        turns.push(json!({"key": format!("g{next}"), "turn": 0, "heard": "", "lede": "",
                          "state": if phase == "listening" { "listening" } else { "heard" },
                          "reveal": null, "step": null, "blocks": [], "question": null, "choices": [],
                          "buttons": [], "receipts": [], "fresh": true}));
    }
    let has_card = turns
        .iter()
        .any(|t| t["blocks"].as_array().is_some_and(|b| !b.is_empty()));
    let shape = if st.overview {
        "overview"
    } else if st.focus || st.pinned || st.docked {
        // Docked, it is always the console with its typing line (A24).
        "console"
    } else if has_card || tabs.len() > 1 || (mini && peek) {
        // Minimized and pointed at (A28.3): the console, whatever it holds.
        "card"
    } else {
        "face"
    };
    let step = st.size.get(&vis).copied().unwrap_or(0);
    let base = if wide {
        2
    } else if has_card {
        1
    } else {
        0
    };
    let width = [560, 720, 880][(base + step as i32).clamp(0, 2) as usize];
    let (overview_on, pinned, focus, scroll, scroll_n, docked) = (
        st.overview,
        st.pinned,
        st.focus,
        st.scroll,
        st.scroll_n,
        st.docked,
    );
    let (text_scale, contrast, typed_voice) = (
        1.0 + f64::from(st.text_step) * 0.1,
        if st.high_contrast { "high" } else { "normal" },
        st.typed_voice,
    );
    let attachments: Vec<Value> = st
        .attachments
        .iter()
        .map(|a| json!({"name": a["name"], "kind": a["kind"]}))
        .collect();
    // `attention` takes the streams' lock itself: both are let go first (it deadlocked while the overview was on).
    drop(convs);
    drop(st);
    let overview: Vec<Value> = if overview_on {
        attention()["streams"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    json!({"shape": shape, "width": width, "tabs": tabs, "visible": vis, "turns": turns, "pinned": pinned,
           "focus": focus, "overview": overview, "scroll": {"pages": scroll, "n": scroll_n},
           "dock": if docked { "side" } else { "bar" }, "text": text_scale, "contrast": contrast,
           "typed_voice": typed_voice, "attachments": attachments, "mini": mini, "peek": peek,
           "subcommands": SUBCOMMANDS
               .iter().map(|(n, w)| json!({"name": n, "what": w})).collect::<Vec<_>>()})
}

/// One turn of a tab as the console shows it (A21, A24): its own card, her live step, her words as far as her voice has
/// got, what it did. `key` stays the same while the turn moves into its topic (A28: a card of the deck keeps its place).
fn turn_json(c: &Conv, t: &Turn, wide: &mut bool) -> Value {
    // Its own card: what it showed, the tab's live table when it made it or worked on it (filtered, sorted,
    // rows changed), else nothing yet.
    let has_table = t.show.iter().any(|b| b["type"] == "results");
    let worked_card = t.tools.iter().any(|x| {
        let n = x.rsplit("__").next().unwrap_or(x);
        n.starts_with("card_")
    });
    let mut blocks: Vec<Value> = if has_table || (t.show.is_empty() && worked_card) {
        super::show::public(&c.card)
    } else {
        super::show::public(&t.show)
    };
    for b in &blocks {
        if b["type"] == "results" && b["columns"].as_array().is_some_and(|c| c.len() >= 5) {
            *wide = true;
        }
    }
    // The coding threads this tab follows, live (A24).
    blocks.extend(crate::t3::live_cards(c.id));
    for pr in &t.proposals {
        if let Proposal::Pending { title, preview, .. } = pr {
            blocks.push(json!({"type": "preview", "title": title, "text": preview}));
        } else {
            blocks.push(json!({"type": "preview", "title": pr.title(), "text": ""}));
        }
    }
    let step = if c.busy && !t.settled {
        json!({"text": t.steps.last().cloned().unwrap_or_else(|| "Working on it.".into()), "live": true})
    } else if !t.tools.is_empty() {
        let secs = t
            .timing
            .get("result_ms")
            .and_then(Value::as_i64)
            .map(|m| format!(" · {:.1} s", m as f64 / 1000.0));
        json!({"text": format!("Checked {}{}", tools_words(&t.tools), secs.unwrap_or_default()), "live": false})
    } else {
        Value::Null
    };
    // Her words: the answer, or while she writes it, what she has written so far. When the turn speaks, only
    // as far as her voice has got (D57 (1), amending D55 (1)): `reveal` is how much of it may show (UTF-16
    // units); without it the panel types the text in as it comes.
    let lede = if t.say.is_empty() {
        t.draft.clone()
    } else {
        t.say.clone()
    };
    let reveal = t.speak.then(|| {
        let now = Instant::now();
        let lines: Vec<super::reveal::Heard> = t
            .voiced
            .iter()
            .map(|v| super::reveal::heard(&v.text, &v.track, now))
            .collect();
        let finished = !c.busy
            && !matches!(
                t.state,
                State::Working | State::Heard | State::Listening | State::Speaking
            );
        let n = super::reveal::shown(&lede, &lines, finished || t.stopped);
        super::reveal::utf16(&lede, n)
    });
    // Her words' timeline (A29): how far they may show over the next 3 s, from the audio already queued, so the console
    // follows her voice between posts instead of jumping at each one. Only while there is more to come.
    let reveal_plan = t
        .speak
        .then(|| {
            let finished = !c.busy
                && !matches!(
                    t.state,
                    State::Working | State::Heard | State::Listening | State::Speaking
                );
            super::reveal::plan(
                &lede,
                |at| {
                    t.voiced
                        .iter()
                        .map(|v| super::reveal::heard(&v.text, &v.track, at))
                        .collect()
                },
                finished || t.stopped,
                Duration::from_secs(3),
            )
        })
        .filter(|p| !p.is_empty())
        .map(|p| {
            p.into_iter()
                .map(|(ms, n)| json!([ms, n]))
                .collect::<Vec<_>>()
        });
    json!({"key": format!("g{}", t.n_global), "turn": t.n, "heard": t.understood, "lede": lede, "state": t.state.word(),
                      "reveal": reveal, "reveal_plan": reveal_plan, "step": step, "blocks": blocks, "question": t.question,
                      "choices": t.choices, "buttons": t.snapshot()["buttons"], "receipts": receipts(t)})
}

/// Her subcommands (A26): what "/" offers in the typing line. Each is words she reads like any typed request (D62 (4));
/// the list is here so the typing line shows what exists.
pub const SUBCOMMANDS: &[(&str, &str)] = &[
    ("/routine", "Make something run on its own"),
    ("/routines", "Open your routines"),
];

fn cut_words(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let head: String = s.chars().take(n).collect();
    match head.rfind(' ') {
        Some(i) => format!("{}…", &head[..i]),
        None => format!("{head}…"),
    }
}

fn tools_words(tools: &[String]) -> String {
    let mut names: Vec<String> = tools.iter().map(|t| crate::face::tool_chip(t).0).collect();
    names.dedup();
    names.truncate(3);
    super::tasks::join_and(&names)
}

/// The console folds by itself after a while unused (A21.7): hidden, its state kept for when it is opened again.
pub fn console_hide() {
    let mut st = lock(&CONSOLE);
    if !st.pinned && !st.focus {
        st.hidden = true;
    }
}

/// The person looked at a stream's tab: what it shows counts as seen.
pub(super) fn mark_seen(conv: i64) {
    let n = lock(&ENGINE.convs)
        .get(&conv)
        .and_then(|c| c.turn.as_ref())
        .map(|t| t.n);
    if let Some(n) = n {
        lock(&CONSOLE).seen.insert(conv, n);
    }
}

/// Shows a tab: it becomes the visible one, and its waiting item takes the floor (the visible tab holds it, D55 (5)).
pub(super) fn show_tab(conv: i64) {
    *lock(&LAST_SWITCH) = Some(Instant::now());
    // Not FOCUS: that is the stream the person spoke to last, whose steps are said; showing a tab (even by her own
    // console_show in the middle of a turn) mustn't silence the turn that did it (real use by voice, 2026-11-29: "next
    // tab" was answered on screen only, its reply dropped as another stream's step).
    *lock(&VISIBLE) = conv;
    {
        let mut st = lock(&CONSOLE);
        st.overview = false;
        st.hidden = false;
        st.closed.retain(|c| *c != conv);
    }
    mark_seen(conv);
    // What you see is what a yes confirms (D55 (5)): the shown tab's item takes the floor; a tab with nothing waiting
    // leaves the floor empty, so another tab's preview can't be confirmed by a bare yes.
    match super::floor::of_stream(conv) {
        Some(i) => super::floor::said(i.id),
        None => super::floor::release(),
    }
    attention_changed();
}

/// The streams with tabs, oldest first (for "next tab", Ctrl 1–9).
pub(super) fn tab_streams() -> Vec<i64> {
    console_block()["tabs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["stream"].as_i64())
        .collect()
}

/// `console_open {stream?}`, `console_close`, `console_pin {on}`, `console_size {step}`, `console_show {stream? |
/// subject? | overview? | step?}`, `console_close_tab {stream? | done?}`, `console_state` (the panel's report).
pub fn console_op(d: &Arc<Daemon>, op: &str, p: &Map<String, Value>) -> crate::ops::OpResult {
    let _ = d;
    if op != "console_state" {
        *lock(&CONSOLE_SET) = Some(Instant::now());
    }
    let said = match op {
        // Minimized (A28.3): her console stays her pill until pointed at; kept as the setting.
        "console_open" if p.get("mini").and_then(Value::as_bool).is_some() => {
            let on = p.get("mini").and_then(Value::as_bool).unwrap_or(false);
            {
                let mut st = lock(&CONSOLE);
                st.mini = Some(on);
                st.peek = false;
                if on {
                    st.focus = false;
                }
            }
            if let Err(e) = katniss_core::settings::set(
                &d.paths,
                "assistant.console_mini",
                if on { "true" } else { "false" },
            ) {
                eprintln!("katnissd: console_mini: {e}");
            }
            if on {
                "Minimized: I'll stay in my pill. Point at it to open me.".to_string()
            } else {
                "The console opens again when I have something to show.".to_string()
            }
        }
        "console_open" => {
            if let Some(s) = p.get("stream").and_then(Value::as_i64) {
                show_tab(s);
            }
            // Back where it was (the tab, its filter, the scroll): only the fold is undone.
            let said = {
                let mut st = lock(&CONSOLE);
                st.hidden = false;
                st.focus = p.get("focus").and_then(Value::as_bool).unwrap_or(true);
                // Docked to the side (windows make room) or back under the bar (A24).
                match p.get("dock").and_then(Value::as_str) {
                    Some("side") => {
                        st.docked = true;
                        "Docked to the side.".to_string()
                    }
                    Some("bar") => {
                        st.docked = false;
                        "Back under the bar.".to_string()
                    }
                    _ => "Here.".to_string(),
                }
            };
            // Tabs but none of them in front (after a restart, or her session's stream was the last spoken to): the
            // one used last comes to the front, where a typed request goes anyway (live, 2026-11-30: it opened with its
            // tabs and an empty page).
            let tabs = tab_streams();
            if p.get("stream").is_none() && !tabs.is_empty() && !tabs.contains(&visible_stream()) {
                let last = {
                    let convs = lock(&ENGINE.convs);
                    tabs.iter()
                        .copied()
                        .max_by_key(|t| convs.get(t).map(|c| c.last_used))
                };
                if let Some(t) = last {
                    show_tab(t);
                }
            }
            said
        }
        "console_close" => {
            let mut st = lock(&CONSOLE);
            st.hidden = true;
            st.focus = false;
            st.pinned = false;
            "Okay.".into()
        }
        "console_pin" => {
            let on = p.get("on").and_then(Value::as_bool).unwrap_or(true);
            lock(&CONSOLE).pinned = on;
            if on {
                "Pinned.".into()
            } else {
                "Unpinned.".into()
            }
        }
        "console_size" if p.get("text").is_some() || p.get("contrast").is_some() => {
            // Her console's own text size and contrast (A24): readable from across the desk, in any light.
            let mut st = lock(&CONSOLE);
            let mut said = Vec::new();
            if let Some(n) = p.get("text").and_then(Value::as_i64) {
                let was = st.text_step;
                st.text_step = (st.text_step + n.clamp(-3, 3) as i8).clamp(-2, 4);
                said.push(match (st.text_step == was, n > 0) {
                    (true, true) => "The text is as big as it gets.",
                    (true, false) => "The text is as small as it gets.",
                    (false, true) => "Bigger text.",
                    (false, false) => "Smaller text.",
                });
            }
            if let Some(c) = p.get("contrast").and_then(Value::as_str) {
                st.high_contrast = c == "high";
                said.push(if st.high_contrast {
                    "High contrast."
                } else {
                    "Normal contrast."
                });
            }
            said.join(" ")
        }
        "console_size" => {
            let step = p
                .get("step")
                .and_then(Value::as_i64)
                .unwrap_or(1)
                .clamp(-2, 2) as i8;
            let vis = visible_stream();
            // The width it shows now gives where the step starts from (a wide table already shows at the widest).
            let width = console_block()["width"].as_i64().unwrap_or(720);
            let at = [560, 720, 880]
                .iter()
                .position(|w| *w == width)
                .unwrap_or(1) as i8;
            let mut st = lock(&CONSOLE);
            let v = st.size.entry(vis).or_insert(0);
            let base = at - *v;
            let new = (*v + step).clamp(-base, 2 - base);
            let moved = new != *v;
            *v = new;
            match (moved, step > 0) {
                (true, true) => "Bigger.".into(),
                (true, false) => "Smaller.".into(),
                (false, true) => "It's as big as it gets.".into(),
                (false, false) => "It's as small as it gets.".into(),
            }
        }
        "console_show" => {
            if p.get("overview") == Some(&json!(true)) {
                {
                    let mut st = lock(&CONSOLE);
                    st.overview = true;
                    st.hidden = false;
                }
                attention_changed();
                return attention_list(d).map(|mut r| {
                    r["shape"] = json!("overview");
                    r
                });
            }
            let tabs = tab_streams();
            let target = if let Some(s) = p.get("stream").and_then(Value::as_i64) {
                Some(s)
            } else if let Some(step) = p.get("step").and_then(Value::as_i64) {
                let vis = visible_stream();
                let i = tabs.iter().position(|t| *t == vis).unwrap_or(0) as i64;
                let n = tabs.len() as i64;
                (n > 0).then(|| tabs[((i + step).rem_euclid(n)) as usize])
            } else if let Some(k) = p.get("index").and_then(Value::as_u64) {
                tabs.get((k as usize).saturating_sub(1)).copied()
            } else if let Some(subj) = p.get("subject").and_then(Value::as_str) {
                match tab_by_subject(subj) {
                    Ok(s) => Some(s),
                    Err(titles) if titles.len() > 1 => {
                        return Ok(
                            json!({"said": format!("{}?", super::tasks::capital(&titles.join(" or ")))}),
                        )
                    }
                    Err(_) => None,
                }
            } else {
                None
            };
            let Some(t) = target else {
                return Err((Code::NotFound, "I don't have a tab like that.".into()));
            };
            show_tab(t);
            let title = lock(&ENGINE.convs)
                .get(&t)
                .map(tab_title)
                .unwrap_or_default();
            // Said aloud: the person's own words for it ("The mail one."), else its title.
            let said = match p.get("subject").and_then(Value::as_str) {
                Some(w) if !w.trim().is_empty() => format!("The {} one.", w.trim()),
                _ => format!("{title}."),
            };
            return Ok(json!({"stream": t, "said": said}));
        }
        "console_scroll" => {
            // Hands-free reading (A21.7): a page up or down, the top, the bottom (the newest).
            let mut st = lock(&CONSOLE);
            match p.get("to").and_then(Value::as_str) {
                Some("top") => st.scroll = 1000,
                Some("bottom") => st.scroll = 0,
                _ => {
                    let step = p.get("step").and_then(Value::as_i64).unwrap_or(1);
                    st.scroll = (st.scroll - step).clamp(0, 1000);
                }
            }
            st.scroll_n += 1;
            if st.scroll == 0 {
                "At the newest.".into()
            } else {
                "Scrolled.".into()
            }
        }
        "console_close_tab" => {
            let vis = visible_stream();
            if p.get("done") == Some(&json!(true)) {
                let done: Vec<i64> = console_block()["tabs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|t| t["glyph"] == "done" && t["visible"] != json!(true))
                    .filter_map(|t| t["stream"].as_i64())
                    .collect();
                let n = done.len();
                lock(&CONSOLE).closed.extend(done);
                format!(
                    "Closed {}.",
                    if n == 1 {
                        "one".to_string()
                    } else {
                        super::tasks::number_word(n).to_lowercase()
                    }
                )
            } else if p.get("others") == Some(&json!(true)) || p.get("except").is_some() {
                // "close the other tabs", "close all tabs except jira": one stays, and is shown.
                let keep = match p.get("except").and_then(Value::as_str) {
                    Some(w) => match tab_by_subject(w) {
                        Ok(s) => s,
                        Err(c) if c.is_empty() => {
                            return Err((Code::NotFound, format!("No tab is about {w}.")))
                        }
                        Err(c) => {
                            return Ok(
                                json!({"said": format!("{}?", super::tasks::capital(&c.join(" or ")))}),
                            )
                        }
                    },
                    None => vis,
                };
                let others: Vec<i64> = tab_streams().into_iter().filter(|s| *s != keep).collect();
                let n = others.len();
                lock(&CONSOLE).closed.extend(others);
                *lock(&VISIBLE) = keep;
                lock(&CONSOLE).overview = false;
                match n {
                    0 => "There's only that one.".into(),
                    1 => "Closed one.".into(),
                    n => format!("Closed {}.", super::tasks::number_word(n).to_lowercase()),
                }
            } else {
                let s = match p.get("subject").and_then(Value::as_str) {
                    Some(w) => match tab_by_subject(w) {
                        Ok(s) => s,
                        Err(c) if c.is_empty() => {
                            return Err((Code::NotFound, format!("No tab is about {w}.")))
                        }
                        Err(c) => {
                            return Ok(
                                json!({"said": format!("{}?", super::tasks::capital(&c.join(" or ")))}),
                            )
                        }
                    },
                    None => p.get("stream").and_then(Value::as_i64).unwrap_or(vis),
                };
                lock(&CONSOLE).closed.push(s);
                if s == vis {
                    if let Some(next) = tab_streams().into_iter().next_back() {
                        *lock(&VISIBLE) = next;
                    }
                }
                // The last one closed: nothing left in front, and the console folds unless it is open to type (then
                // it stays, empty, ready for the next request; real use: an empty console stayed, then a closed tab's
                // conversation stayed on screen).
                if tab_streams().is_empty() {
                    *lock(&VISIBLE) = 0;
                    let typing = {
                        let st = lock(&CONSOLE);
                        st.focus || st.docked
                    };
                    if !typing {
                        console_hide();
                    }
                }
                "Closed.".into()
            }
        }
        "console_new_tab" => {
            // The person's own new tab (A23, D58: tabs are theirs in text mode): empty, in front, named by the first
            // request typed in it.
            let title = p
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty());
            let s = super::director::new_tab(d, title).map_err(|e| (Code::NotReady, e))?;
            show_tab(s);
            {
                let mut st = lock(&CONSOLE);
                st.hidden = false;
                st.focus = true;
            }
            attention_changed();
            return Ok(json!({"stream": s, "said": "A new tab."}));
        }
        "console_state" => {
            // The view's own report (A21.6): what it has in front, whether it has focus.
            if let Some(s) = p.get("visible").and_then(Value::as_i64) {
                if s != *lock(&VISIBLE) {
                    *lock(&VISIBLE) = s;
                    mark_seen(s);
                }
            }
            if let Some(f) = p.get("focus").and_then(Value::as_bool) {
                lock(&CONSOLE).focus = f;
            }
            if let Some(v) = p.get("typed_voice").and_then(Value::as_bool) {
                lock(&CONSOLE).typed_voice = v;
            }
            // Minimized, the pointer on her pill or gone from the console (A28.3).
            if let Some(v) = p.get("peek").and_then(Value::as_bool) {
                let mut st = lock(&CONSOLE);
                st.peek = v;
                if v {
                    st.hidden = false;
                }
                drop(st);
                attention_changed();
            }
            return Ok(json!({}));
        }
        other => return Err((Code::UnknownOp, format!("unknown console op {other:?}"))),
    };
    attention_changed();
    Ok(json!({"said": said}))
}

/// The tab whose subject or title matches the words; the candidates' titles when several (or none) do.
fn tab_by_subject(words: &str) -> Result<i64, Vec<String>> {
    let tabs: Vec<(i64, Vec<String>, String)> = lock(&ENGINE.convs)
        .values()
        .filter(|c| c.turn.is_some())
        .map(|c| (c.id, c.words.clone(), tab_title(c)))
        .collect();
    orchestra::pick_tab(words, &tabs)
}

// ---- the person's answers -----------------------------------------------------------------------------------------

/// What a conversation waits for: the state, her question and its choices, the previews.
type Waiting = (State, Option<String>, Vec<String>, Vec<Proposal>);

/// What the conversation waits for, if anything.
fn waiting(conv: i64) -> Option<Waiting> {
    let convs = lock(&ENGINE.convs);
    let t = convs.get(&conv)?.turn.as_ref()?;
    matches!(t.state, State::Asking | State::Confirm).then(|| {
        (
            t.state,
            t.question.clone(),
            t.choices.clone(),
            t.proposals.clone(),
        )
    })
}

/// Whether conversation `conv` waits for the person's yes to a preview (the voice check judges a spoken yes harder).
pub fn waits_for_yes(conv: i64) -> bool {
    let _ = conv;
    super::floor::holder().is_some_and(|i| !matches!(i.kind, super::floor::Kind::Question { .. }))
}

/// The person's yes or no to everything the last turn left waiting. Yes runs each (once: a preview is claimed once,
/// a held call is taken once); no discards each. She hears about it with the next message.
fn decide(d: &Arc<Daemon>, id: u64, conv: i64, yes: bool, tx: &Tx) -> Value {
    super::director::decide(
        d,
        id,
        conv,
        yes,
        if yes { "yes" } else { "no" },
        "click",
        tx,
    )
}

/// What the person's yes or no did to what a conversation's turn left waiting.
pub struct Confirmed {
    pub titles: Vec<String>,
    /// Per preview: `{title, ok, result | code, message}`.
    pub results: Vec<Value>,
    /// In words, as the host would say it ("Sent.", "That didn't go through: …", a "no" line).
    pub words: String,
    pub failed: bool,
}

/// The person's yes or no to everything the conversation's turn left waiting (D31: run by the host, never by her). Yes
/// runs each (once: a preview is claimed once, a held call is taken once); no discards each.
pub(super) fn confirm_all(
    d: &Arc<Daemon>,
    conv: i64,
    yes: bool,
    tx: &Tx,
) -> Result<Confirmed, String> {
    let proposals = {
        let mut convs = lock(&ENGINE.convs);
        let Some(c) = convs.get_mut(&conv) else {
            return Err("that conversation is over".into());
        };
        let Some(t) = c.turn.as_mut().filter(|t| t.state == State::Confirm) else {
            return Err("Nothing is waiting for your yes.".into());
        };
        c.tx = Some(tx.clone());
        std::mem::take(&mut t.proposals)
    };
    if proposals.is_empty() {
        return Err("Nothing is waiting for your yes.".into());
    }
    // Answered: it no longer holds the floor (the next waiting item is offered at a pause).
    super::floor::remove_stream(conv);
    Ok(run_answer(d, yes, &proposals))
}

/// Runs (yes) or drops (no) the previews given: each once (a preview is claimed once, a held call is taken once).
pub fn run_answer(d: &Arc<Daemon>, yes: bool, proposals: &[Proposal]) -> Confirmed {
    let mut said = Vec::new();
    let mut failed = Vec::new();
    let mut results = Vec::new();
    for pr in proposals {
        let r = match (pr, yes) {
            (Proposal::Pending { action, .. }, true) => {
                let r = run_op(
                    d,
                    Target::Katniss,
                    "pending_confirm",
                    json!({"action": action}),
                );
                if r.as_ref().is_ok_and(|v| v["state"] == "sent") {
                    patch_after(d, *action);
                }
                r
            }
            (Proposal::Pending { action, .. }, false) => run_op(
                d,
                Target::Katniss,
                "pending_discard",
                json!({"action": action}),
            ),
            (Proposal::Held { held, .. }, true) => match super::take(*held) {
                Some(h) => run_op(d, h.target, &h.op, Value::Object(h.params)),
                None => Err(("not_found".into(), "it had waited too long".into())),
            },
            (Proposal::Held { held, .. }, false) => {
                let _ = super::take(*held);
                Ok(json!({"said": "Dropped."}))
            }
            (Proposal::Arm { task, .. }, true) => super::watch::arm(d, *task)
                .map(|s| json!({"said": s}))
                .map_err(|e| ("not_found".to_string(), e)),
            (Proposal::Arm { task, .. }, false) => {
                let _ = run_op(d, Target::Katniss, "task_cancel", json!({"task": task}));
                Ok(json!({"said": "Dropped."}))
            }
        };
        match r {
            Ok(v) => {
                if let Some(s) = v["said"].as_str() {
                    said.push(s.to_string());
                }
                results.push(json!({"title": pr.title(), "ok": true, "result": v}));
            }
            Err((code, why)) => {
                failed.push(format!("{}: {why}", pr.title()));
                results
                    .push(json!({"title": pr.title(), "ok": false, "code": code, "message": why}));
            }
        }
    }
    let titles: Vec<String> = proposals.iter().map(|p| p.title().to_string()).collect();
    let words = if !yes {
        let pool: Vec<String> = ack::NO_REPLY.iter().map(|s| s.to_string()).collect();
        narrate::pick(
            &mut lock(&ack::HISTORY),
            "after_no_reply",
            &pool,
            ack::roll(),
        )
        .unwrap_or_else(|| "All right, I won't.".into())
    } else if failed.is_empty() {
        if said.is_empty() {
            "Done.".to_string()
        } else {
            said.join(" ")
        }
    } else {
        format!("That didn't go through: {}.", failed.join("; "))
    };
    Confirmed {
        titles,
        results,
        words,
        failed: !failed.is_empty(),
    }
}

/// `assistant_answer {conversation, choice? | text? | confirm? | cancel?}`: the person's answer to her question or
/// preview. Only the person's connections send it (her model's and agents' are refused).
pub fn answer(d: &Arc<Daemon>, id: u64, p: &Map<String, Value>, tx: &Tx) -> Value {
    let Some(conv) = p.get("conversation").and_then(Value::as_i64) else {
        return bad(id, "\"conversation\" is required");
    };
    if !lock(&ENGINE.convs).contains_key(&conv) {
        return proto::err(
            Some(id),
            Code::NotFound,
            "that conversation is over; start a new one",
        );
    }
    if p.get("confirm") == Some(&json!(true)) {
        return decide(d, id, conv, true, tx);
    }
    if p.get("cancel") == Some(&json!(true)) {
        return decide(d, id, conv, false, tx);
    }
    let source = p.get("source").and_then(Value::as_str).unwrap_or("typed");
    let text = if let Some(n) = p.get("choice").and_then(Value::as_u64) {
        let Some((State::Asking, _, choices, _)) = waiting(conv) else {
            return proto::err(Some(id), Code::NotFound, "I'm not waiting for a choice.");
        };
        match choices.get((n as usize).wrapping_sub(1)) {
            Some(c) => c.clone(),
            None => return bad(id, format!("There are {} choices.", choices.len())),
        }
    } else if let Some(t) = p
        .get("text")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
    {
        t.trim().to_string()
    } else {
        return bad(id, "say what: choice, text, confirm or cancel");
    };

    let source = if p.get("choice").is_some() {
        "click"
    } else {
        source
    };
    super::director::turn(d, id, &text, source, p, tx)
}

/// `assistant_stop {conversation?}`: she stops talking at once (barge-in, the Island's Stop); a turn still thinking
/// ends quietly.
pub fn stop(d: &Arc<Daemon>, p: &Map<String, Value>) -> Value {
    if let Some(m) = MOUTH.get() {
        m.stop();
    }
    let _ = crate::voice_ops::stop();
    let mut convs = lock(&ENGINE.convs);
    let wanted = p.get("conversation").and_then(Value::as_i64);
    for c in convs.values_mut() {
        if wanted.is_some_and(|w| w != c.id) || !c.busy {
            continue;
        }
        if let Some(t) = c.turn.as_mut() {
            t.state = State::Done;
            t.say = String::new();
        }
        emit(c, "done", json!({"stopped": true}));
        if let Some(t) = c.turn.as_mut() {
            t.stopped = true;
        }
    }
    drop(convs);
    // Her running turn is cut short too (A22.8).
    super::director::stopped(d);
    json!({"said": "Okay."})
}

/// `assistant_undo {conversation}`: undoes what her last turn changed, within 30 seconds (the Island's Undo).
pub fn undo_op(d: &Arc<Daemon>, id: u64, p: &Map<String, Value>) -> Value {
    let Some(conv) = p.get("conversation").and_then(Value::as_i64) else {
        return bad(id, "\"conversation\" is required");
    };
    match undo_last(d, conv) {
        Ok(said) => {
            if let Some(c) = lock(&ENGINE.convs).get_mut(&conv) {
                emit(c, "undone", json!({"said": said}));
            }
            proto::ok(id, json!({"said": said}))
        }
        Err(why) => proto::err(Some(id), Code::NotFound, why),
    }
}

/// `assistant_list {days?, limit?}`: her recent conversations (kept `assistant.keep_days`), newest first.
pub fn list(d: &Daemon, id: u64, p: &Map<String, Value>) -> Value {
    let limit = p
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(20)
        .clamp(1, 200);
    let days = p
        .get("days")
        .and_then(Value::as_i64)
        .unwrap_or(7)
        .clamp(1, 90);
    let db = d.db();
    let rows: Vec<Value> = db
        .prepare(
            "SELECT c.id, c.started_at, c.updated_at, c.source, c.dry_run, COUNT(t.id),
                    (SELECT heard FROM assistant_turns WHERE conversation = c.id ORDER BY n LIMIT 1)
             FROM assistant_conversations c LEFT JOIN assistant_turns t ON t.conversation = c.id
             WHERE c.updated_at >= ?1 GROUP BY c.id HAVING COUNT(t.id) > 0 ORDER BY c.updated_at DESC LIMIT ?2",
        )
        .and_then(|mut st| {
            st.query_map(rusqlite::params![now() - days * 86_400, limit], |r| {
                Ok(
                    json!({"conversation": r.get::<_, i64>(0)?, "started_at": r.get::<_, i64>(1)?,
                          "updated_at": r.get::<_, i64>(2)?, "source": r.get::<_, String>(3)?,
                          "try_out": r.get::<_, bool>(4)?, "turns": r.get::<_, i64>(5)?,
                          "first": r.get::<_, Option<String>>(6)?}),
                )
            })?
            .collect()
        })
        .unwrap_or_default();
    let n = rows.len();
    proto::ok(
        id,
        json!({"conversations": rows, "count": n,
        "said": match n { 0 => "We haven't talked lately.".to_string(), 1 => "One conversation.".into(), n => format!("{n} conversations.") }}),
    )
}

/// `assistant_get {conversation}`: one conversation's turns, as kept.
pub fn get(d: &Daemon, id: u64, p: &Map<String, Value>) -> Value {
    let Some(conv) = p.get("conversation").and_then(Value::as_i64) else {
        return bad(id, "\"conversation\" is required");
    };
    // The engine's lock is taken (and let go) before the database's, never while holding it.
    let live = lock(&ENGINE.convs)
        .get(&conv)
        .and_then(|c| c.turn.as_ref().map(Turn::snapshot));
    let speaking = MOUTH.get().is_some_and(Mouth::busy);
    let db = d.db();
    let turns: Vec<Value> = db
        .prepare(
            "SELECT n, at, source, heard, understood, steps, say, screen, state, detail, model_turns, ms, timing, show
             FROM assistant_turns WHERE conversation = ?1 ORDER BY n",
        )
        .and_then(|mut st| {
            st.query_map([conv], |r| {
                let js = |s: String| serde_json::from_str::<Value>(&s).unwrap_or(Value::Null);
                Ok(json!({"turn": r.get::<_, i64>(0)?, "at": r.get::<_, i64>(1)?, "source": r.get::<_, String>(2)?,
                    "heard": r.get::<_, String>(3)?, "understood": r.get::<_, String>(4)?,
                    "steps": js(r.get::<_, String>(5)?), "say": r.get::<_, Option<String>>(6)?,
                    "screen": r.get::<_, Option<String>>(7)?, "state": r.get::<_, String>(8)?,
                    "detail": js(r.get::<_, String>(9)?), "model_turns": r.get::<_, Option<i64>>(10)?,
                    "ms": r.get::<_, Option<i64>>(11)?, "timing": js(r.get::<_, String>(12)?),
                    "show": js(r.get::<_, String>(13)?)}))
            })?
            .collect()
        })
        .unwrap_or_default();
    if turns.is_empty() {
        return proto::err(
            Some(id),
            Code::NotFound,
            "I don't have that conversation (they are kept a week).",
        );
    }
    let lines: Vec<Value> = db
        .prepare(
            "SELECT turn, slot, text, mood, queued_ms, start_ms, end_ms, outcome, played_chars, situation
             FROM assistant_lines WHERE conversation = ?1 ORDER BY id",
        )
        .and_then(|mut st| {
            st.query_map([conv], |r| {
                Ok(json!({"turn": r.get::<_, i64>(0)?, "slot": r.get::<_, String>(1)?, "text": r.get::<_, String>(2)?,
                    "mood": r.get::<_, Option<String>>(3)?, "queued_ms": r.get::<_, Option<i64>>(4)?,
                    "start_ms": r.get::<_, Option<i64>>(5)?, "end_ms": r.get::<_, Option<i64>>(6)?,
                    "outcome": r.get::<_, String>(7)?, "played_chars": r.get::<_, Option<i64>>(8)?,
                    "situation": serde_json::from_str::<Value>(&r.get::<_, String>(9)?).unwrap_or(Value::Null)}))
            })?
            .collect()
        })
        .unwrap_or_default();
    proto::ok(
        id,
        json!({"conversation": conv, "turns": turns, "lines": lines, "now": live, "speaking": speaking}),
    )
}

// ---- what her connection does (called by `server.rs` on an assistant connection) ----------------------------------

/// An op she called ran: a preview it made waits for the person, a local change gets its undo.
pub fn observe(
    d: &Arc<Daemon>,
    conv: i64,
    target: Target,
    op: &str,
    p: &Map<String, Value>,
    reply: &Value,
    before: Option<&Value>,
) {
    if conv == 0 || reply["ok"] != json!(true) {
        return;
    }
    let Some(c) = super::capability_of(target, op, p) else {
        return;
    };
    let made = proposals_of(target, op, p, reply);
    if !made.is_empty() {
        for pr in made {
            propose(conv, pr);
        }
        return;
    }
    if c.class == Class::Local {
        let said = reply["said"].as_str().unwrap_or(c.what).to_string();
        did(conv, said, undo::recipe(target, op, p, reply, before));
        // A done todo whose Jira issue is still open proposes the move (what Jira's sync would do a moment later).
        if target == Target::Katniss
            && op == "todo_status"
            && p.get("status").and_then(Value::as_str) == Some("done")
        {
            if let Some(todo) = p.get("todo").and_then(Value::as_i64) {
                for pr in jira_moves(d, todo) {
                    propose(conv, pr);
                }
            }
        }
    }
}

/// The previews a reply made, waiting for the person: a Slack/Jira/mail call stored as a pending action, an armed watch
/// (A18.6), a local change too big to just run (organizing more than three coding threads).
pub fn proposals_of(
    target: Target,
    op: &str,
    p: &Map<String, Value>,
    reply: &Value,
) -> Vec<Proposal> {
    if reply["ok"] != json!(true) {
        return Vec::new();
    }
    let Some(c) = super::capability_of(target, op, p) else {
        return Vec::new();
    };
    let title = || reply["title"].as_str().unwrap_or(c.what).to_string();
    let pending = || Proposal::Pending {
        action: reply["action"].as_i64().unwrap_or_default(),
        title: title(),
        preview: reply["preview"].as_str().unwrap_or("").to_string(),
    };
    match c.class {
        Class::Outside if reply["action"].as_i64().is_some() => vec![pending()],
        Class::Local if reply["arm"].is_i64() => vec![Proposal::Arm {
            task: reply["arm"].as_i64().unwrap_or(0),
            title: title(),
        }],
        Class::Local if reply["action"].as_i64().is_some() && reply["preview"].is_string() => {
            vec![pending()]
        }
        _ => Vec::new(),
    }
}

/// What ran without a yes in a typed turn (A23, D58), kept with the turn (`assistant_turns.timing.ran_typed`).
pub fn ran_typed(conv: i64, titles: &[String], words: &str) {
    if let Some(t) = lock(&ENGINE.convs)
        .get_mut(&conv)
        .and_then(|c| c.turn.as_mut())
    {
        let mut v = t
            .timing
            .get("ran_typed")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        v.push(json!({"titles": titles, "said": words}));
        t.timing.insert("ran_typed".into(), json!(v));
    }
}

pub(super) fn propose(conv: i64, pr: Proposal) {
    let title = pr.title().to_string();
    update(conv, "proposal", json!({"title": title}), |t| {
        let same = |x: &Proposal| match (x, &pr) {
            (Proposal::Pending { action: a, .. }, Proposal::Pending { action: b, .. }) => a == b,
            (a, b) => a == b,
        };
        if !t.proposals.iter().any(same) {
            t.proposals.push(pr);
        }
    });
}

fn jira_moves(d: &Daemon, todo: i64) -> Vec<Proposal> {
    let cfg = config(d);
    if !cfg.jira.enabled {
        return Vec::new();
    }
    let db = d.db();
    let _ = katniss_connect::jira_sync::propose_transitions(&db, now());
    db.prepare(
        "SELECT id, title, preview FROM pending_actions WHERE todo_id = ?1 AND state = 'pending' AND kind = 'transition'",
    )
    .and_then(|mut st| {
        st.query_map([todo], |r| {
            Ok(Proposal::Pending {
                action: r.get(0)?,
                title: r.get(1)?,
                preview: r.get(2)?,
            })
        })?
        .collect()
    })
    .unwrap_or_default()
}

/// A `system`/`spend` call she made was held for the person (`assistant::hold`). Her asking to confirm a preview
/// (`pending_confirm`) is that preview waiting for the person, so it joins it instead of being a second one.
pub fn held(d: &Daemon, conv: i64, held: u64, question: &str, op: &str, p: &Map<String, Value>) {
    if conv == 0 {
        return;
    }
    if op == "pending_confirm" {
        if let Some(action) = p.get("action").and_then(Value::as_i64) {
            let _ = super::take(held);
            let row: Option<(String, String)> = d
                .db()
                .query_row(
                    "SELECT title, preview FROM pending_actions WHERE id = ?1 AND state = 'pending'",
                    [action],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok();
            if let Some((title, preview)) = row {
                propose(
                    conv,
                    Proposal::Pending {
                        action,
                        title,
                        preview,
                    },
                );
            }
            return;
        }
    }
    propose(
        conv,
        Proposal::Held {
            held,
            question: question.into(),
        },
    );
}

/// `assistant_ask {question, choices?}` from her `ask_person` tool: the turn ends asking.
pub fn ask(d: &Arc<Daemon>, conv: i64, p: &Map<String, Value>) -> Result<Value, String> {
    let q = p
        .get("question")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .ok_or("\"question\" is required")?
        .to_string();
    let choices: Vec<String> = p
        .get("choices")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .take(3)
                .collect()
        })
        .unwrap_or_default();
    if !lock(&ENGINE.convs).get(&conv).is_some_and(|c| c.busy) {
        return Err("there is no turn to ask in".into());
    }
    let (q2, c2) = (q.clone(), choices.clone());
    update(conv, "state", json!({}), |t| {
        t.question = Some(q2);
        t.choices = c2;
    });
    // The question is the turn's outcome: asked now, not after her process's closing round trip.
    let (mood, text) = speech::strip_mood(&q);
    say_line(
        d,
        conv,
        Kind::Reply,
        slot::QUESTION,
        &text,
        mood.or(Some("calm")),
        None,
        json!({"early": true}),
    );
    let extra = {
        let mut convs = lock(&ENGINE.convs);
        let Some(t) = convs.get_mut(&conv).and_then(|c| c.turn.as_mut()) else {
            return Err("there is no turn to ask in".into());
        };
        t.say = speech::plain(&text);
        t.reply_spoken = true;
        t.mark("outcome_ms");
        json!({"say": t.say, "screen": "", "heard": t.heard, "proposals": [], "did": [], "error": null})
    };
    super::floor::put(
        Some(conv),
        super::floor::Kind::Question {
            choices: choices.clone(),
        },
        &q,
        &speech::plain(&text),
    );
    update(conv, "question", extra, |t| {
        t.state = State::Asking;
        t.mark("final_ms");
        t.settled = true;
    });
    attention_changed();
    Ok(
        json!({"asked": true, "note": "The person sees your question now. End your turn: say only the question."}),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_turn_whose_number_is_taken_is_saved_as_the_next_one_and_never_overwrites_another() {
        use super::{save, State, Turn};
        use std::time::Instant;
        let root = std::env::temp_dir().join(format!("katnissd-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let d = crate::state::Daemon::new(
            katniss_core::paths::Paths::under(&root),
            katniss_core::config::Config::default(),
            katniss_core::day::DayClock::new(
                chrono_tz::Asia::Kolkata,
                chrono::NaiveTime::from_hms_opt(4, 0, 0).unwrap(),
            ),
            katniss_core::db::open_in_memory().unwrap(),
        );
        d.db()
            .execute(
                "INSERT INTO assistant_conversations(id, started_at, updated_at, source) VALUES(1, 1, 1, 'voice')",
                [],
            )
            .unwrap();
        // The turn the person had before a restart ...
        let mut old = Turn::at(1, "voice", "start the pie eight", false, Instant::now());
        old.state = State::Done;
        old.say = "Started.".into();
        let old_row = save(&d, 1, &old);
        // ... and the first turn after it, numbered 1 again.
        let mut fresh = Turn::at(1, "voice", "yes", false, Instant::now());
        let fresh_row = save(&d, 1, &fresh);
        assert_ne!(fresh_row, old_row, "it has a row of its own");
        fresh.row = fresh_row;
        fresh.state = State::Done;
        fresh.say = "Done.".into();
        save(&d, 1, &fresh);
        let rows: Vec<(i64, String, String)> = d
            .db()
            .prepare("SELECT n, heard, COALESCE(say, '') FROM assistant_turns ORDER BY n")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                (1, "start the pie eight".to_string(), "Started.".to_string()),
                (2, "yes".to_string(), "Done.".to_string())
            ]
        );
    }

    #[test]
    fn a_finished_tab_closes_by_itself_once_quiet_and_nothing_else_does() {
        use super::{tab_stays, Duration};
        let min = |m: u64| Duration::from_secs(m * 60);
        // Finished: stays while used or looked at in the last 20 minutes.
        assert!(tab_stays(false, false, false, false, min(19), false));
        assert!(!tab_stays(false, false, false, false, min(21), false));
        // An answer never seen stays an hour.
        assert!(tab_stays(false, false, false, false, min(45), true));
        assert!(!tab_stays(false, false, false, false, min(61), true));
        // Working, in front, waiting for the person, watching: never closed by time.
        for (busy, front, waits, watched) in [
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
            (false, false, false, true),
        ] {
            assert!(tab_stays(busy, front, waits, watched, min(600), false));
        }
    }

    use super::*;

    #[test]
    fn the_state_block_is_what_the_island_draws() {
        let mut t = Turn::new(1, "typed", "mark the auth task done", false);
        t.state = State::Working;
        t.steps.push("Let me find that task.".into());
        let s = t.snapshot();
        assert_eq!(s["state"], "working");
        assert_eq!(s["text"], "Let me find that task.");
        assert_eq!(s["buttons"], json!(["stop"]));
        t.state = State::Asking;
        t.question = Some("The suggested SSO task?".into());
        t.choices = vec!["Yes, that one".into(), "No".into()];
        let s = t.snapshot();
        assert_eq!(s["text"], "The suggested SSO task?");
        assert_eq!(s["choices"], json!(["Yes, that one", "No"]));
        t.state = State::Confirm;
        assert_eq!(t.snapshot()["buttons"], json!(["send", "show", "cancel"]));
        assert!(t.snapshot()["choices"].as_array().unwrap().is_empty());
        t.state = State::Done;
        t.did.push(Did {
            said: "Marked done.".into(),
            undo: Some("the todo back to open".into()),
            at: Instant::now(),
        });
        assert_eq!(t.snapshot()["buttons"], json!(["undo"]));
        assert_eq!(t.snapshot()["tone"], "success");
        t.state = State::Error;
        t.error = Some(("not_ready".into(), "Claude is out.".into()));
        assert_eq!(t.snapshot()["text"], "Claude is out.");
        assert_eq!(t.snapshot()["tone"], "warning");
    }
}
