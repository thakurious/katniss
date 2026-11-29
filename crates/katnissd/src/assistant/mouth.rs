//! Her voice queue (A17.5, A17.11 part 3; stage 1 of `docs/research/making-katniss-sound-human`). One line plays at
//! a time, in order, on its own thread; nothing else ever waits for it: the model's stream, her tools and the turn go
//! on while she speaks (the turn's outcome is sent when it is known, not when it has been said).
//! - **Ack** and **Speech** (her own words, sentence by sentence as the model writes them) are always said;
//! - **Host** lines (what the daemon says while she works: what is running, a partial result, "still on…") are said
//!   only when nothing else plays or waits: the engine's narrator picks the moment;
//! - **Reply** lines (the answer, her question, a preview, an error) are always said, and drop host lines and an
//!   acknowledgement still waiting (out of date once the answer is here);
//! - [`Mouth::stop`] (barge-in, Stop) empties the queue and cuts the line playing, and says how much of it was heard.
//!
//! Every line, said or not, goes to the journal (`assistant_lines`) with its slot, its situation and its timings.
//! The speaker is the real voice ([`Real`]: a pre-rendered clip when one is ready, else `voice_ops::preview`, the warm
//! Qwen persona or the sherpa voices; silent during a recorded call), a paced fake for the end-to-end tests
//! ([`Paced`]), or a recording fake in unit tests.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub trait Speaker: Send + Sync {
    /// Says `text`, calling `started` when its sound starts; returns when it has been said or was stopped.
    fn say(
        &self,
        text: &str,
        mood: Option<&str>,
        style: Option<&str>,
        started: &mut dyn FnMut(),
    ) -> Result<(), String>;
    fn stop(&self);
    /// Starts making `text` ready ahead (rendering it), so it starts at once when said. Default: nothing.
    fn prepare(&self, _text: &str, _mood: Option<&str>, _style: Option<&str>) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ack,
    Speech,
    Host,
    Reply,
    /// A task's announcement (A18.5): queued only in a pause, never dropped by a reply.
    News,
}

type Hook = Box<dyn FnOnce() + Send>;

/// What a line is for, as the journal (`assistant_lines`) and `assistant_stats` name it.
pub mod slot {
    pub const EARCON: &str = "earcon";
    pub const ACK: &str = "ack";
    pub const STEP: &str = "step";
    pub const HOST: &str = "host";
    pub const PARTIAL: &str = "partial";
    pub const STILL: &str = "still";
    pub const REPLY: &str = "reply";
    pub const QUESTION: &str = "question";
    pub const CONFIRM: &str = "confirm";
    pub const ERROR: &str = "error";
    pub const NEWS: &str = "news";
}

/// A slot decided later: her sentences are spoken as she writes them, before it is known whether they lead into a
/// tool call (a step) or are the answer (the reply).
pub type SlotCell = Arc<Mutex<&'static str>>;

/// Where a line belongs: its turn, its slot, the situation it was chosen in, and the turn's key-up (the clock its
/// timings are measured on).
#[derive(Debug, Clone)]
pub struct Meta {
    pub conv: i64,
    pub turn: i64,
    pub slot: &'static str,
    /// When set, the slot as finally decided (it wins over `slot`).
    pub cell: Option<SlotCell>,
    pub t0: Instant,
    pub situation: serde_json::Value,
    pub mood: Option<String>,
    /// Its speech style (`voices::STYLES`), spoken by the style voice when its render is ready in time.
    pub style: Option<String>,
}

impl Meta {
    pub fn slot_now(&self) -> &'static str {
        self.cell
            .as_ref()
            .map_or(self.slot, |c| *c.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Default for Meta {
    fn default() -> Self {
        Self {
            conv: 0,
            turn: 0,
            slot: slot::REPLY,
            cell: None,
            t0: Instant::now(),
            situation: serde_json::json!({}),
            mood: None,
            style: None,
        }
    }
}

/// How a line ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Said,
    /// The queue's rules skipped it (a host line with no room, one gone stale when the reply came).
    Dropped,
    /// Cut by barge-in or Stop.
    Stopped,
    /// No voice: a recorded call, the voice not installed.
    Silent,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Said => "said",
            Outcome::Dropped => "dropped",
            Outcome::Stopped => "stopped",
            Outcome::Silent => "silent",
        }
    }
}

/// One line as it went, for the journal.
#[derive(Debug, Clone)]
pub struct Record {
    pub meta: Meta,
    pub text: String,
    pub queued: Instant,
    pub started: Option<Instant>,
    pub ended: Instant,
    pub outcome: Outcome,
    /// How much was heard (characters): all of it when said, an estimate from her pace when cut.
    pub played_chars: usize,
}

pub type Journal = Box<dyn Fn(Record) + Send + Sync>;

/// Her pace, characters a second (voice_warm's measurement; the sherpa voices are close), for estimating how much of a
/// cut line was heard.
pub const CHARS_PER_SEC: f64 = 14.0;

pub struct Line {
    pub text: String,
    pub kind: Kind,
    /// Runs when its sound starts.
    pub on_start: Option<Hook>,
    /// Runs when it has been said, stopped or dropped.
    pub on_end: Option<Hook>,
    pub meta: Meta,
    queued: Instant,
}

impl Line {
    pub fn new(kind: Kind, text: &str) -> Self {
        let slot = match kind {
            Kind::Ack => slot::ACK,
            Kind::Speech => slot::STEP,
            Kind::Host => slot::HOST,
            Kind::Reply => slot::REPLY,
            Kind::News => slot::NEWS,
        };
        Self {
            text: text.to_string(),
            kind,
            on_start: None,
            on_end: None,
            meta: Meta {
                slot,
                ..Meta::default()
            },
            queued: Instant::now(),
        }
    }

    /// The same line, placed in its turn.
    pub fn of(mut self, meta: Meta) -> Self {
        self.meta = meta;
        self
    }

    /// Ends a line that was never said (dropped by the rules or by `stop`).
    fn end_unsaid(mut self, journal: Option<&Journal>, outcome: Outcome) {
        if let Some(f) = self.on_end.take() {
            f();
        }
        if let Some(j) = journal {
            j(Record {
                meta: self.meta,
                text: self.text,
                queued: self.queued,
                started: None,
                ended: Instant::now(),
                outcome,
                played_chars: 0,
            });
        }
    }
}

/// What a barge-in cut short: the line, and how much of it was heard.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    pub conv: i64,
    pub text: String,
    pub heard: String,
}

/// The line playing now.
struct Playing {
    text: String,
    conv: i64,
    sound: Option<Instant>,
}

struct Inner {
    queue: Mutex<VecDeque<Line>>,
    cv: Condvar,
    playing: Mutex<Option<Playing>>,
    last_start: Mutex<Option<Instant>>,
    last_end: Mutex<Option<Instant>>,
    /// Bumped by `stop`, so a line started before it isn't followed by the rest of the queue.
    epoch: AtomicU64,
    speaker: Box<dyn Speaker>,
    journal: Option<Journal>,
}

#[derive(Clone)]
pub struct Mouth(Arc<Inner>);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The words of `text` heard in its first `chars` characters, rounded down to a whole word.
pub fn heard_part(text: &str, chars: usize) -> String {
    let head: String = text.chars().take(chars).collect();
    if head.len() == text.len() {
        return head;
    }
    match head.rfind(char::is_whitespace) {
        Some(i) => head[..i].trim_end().to_string(),
        None => String::new(),
    }
}

impl Mouth {
    #[cfg(test)]
    pub fn new(speaker: Box<dyn Speaker>) -> Self {
        Self::with_journal(speaker, None)
    }

    /// A mouth whose every line, said or not, is written to `journal`.
    pub fn with_journal(speaker: Box<dyn Speaker>, journal: Option<Journal>) -> Self {
        let inner = Arc::new(Inner {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            playing: Mutex::new(None),
            last_start: Mutex::new(None),
            last_end: Mutex::new(None),
            epoch: AtomicU64::new(0),
            speaker,
            journal,
        });
        let worker = inner.clone();
        std::thread::spawn(move || run(&worker));
        Self(inner)
    }

    /// Queues a line by the rules above; `false` when it was dropped (its `on_end` has run).
    pub fn say(&self, mut line: Line) -> bool {
        let text = katniss_llm::assistant::spoken(&line.text);
        if text.is_empty() {
            if let Some(f) = line.on_end.take() {
                f();
            }
            return false;
        }
        line.text = text;
        line.queued = Instant::now();
        let journal = self.0.journal.as_ref();
        let mut q = lock(&self.0.queue);
        match line.kind {
            Kind::Reply => {
                // Host lines and an acknowledgement still waiting are out of date once the answer is here: its own
                // stream's only (A18.4: a line is never cut by a line of another stream).
                let conv = line.meta.conv;
                let (keep, stale): (VecDeque<Line>, VecDeque<Line>) = q.drain(..).partition(|l| {
                    !(matches!(l.kind, Kind::Host | Kind::Ack) && l.meta.conv == conv)
                });
                *q = keep;
                for l in stale {
                    l.end_unsaid(journal, Outcome::Dropped);
                }
            }
            Kind::Host => {
                if !q.is_empty() || lock(&self.0.playing).is_some() {
                    drop(q);
                    line.end_unsaid(journal, Outcome::Dropped);
                    return false;
                }
            }
            Kind::Ack | Kind::Speech | Kind::News => {}
        }
        q.push_back(line);
        self.0.cv.notify_all();
        true
    }

    /// Renders `text` ahead, when the voice can.
    pub fn prepare(&self, text: &str, mood: Option<&str>, style: Option<&str>) {
        let t = katniss_llm::assistant::spoken(text);
        if !t.is_empty() {
            self.0.speaker.prepare(&t, mood, style);
        }
    }

    /// Stops what is being said and drops what waits; what was cut, and how much of it was heard.
    pub fn stop(&self) -> Option<Cut> {
        self.0.epoch.fetch_add(1, Ordering::SeqCst);
        let cut = lock(&self.0.playing).as_ref().map(|p| {
            let chars = p
                .sound
                .map_or(0.0, |s| s.elapsed().as_secs_f64() * CHARS_PER_SEC)
                as usize;
            Cut {
                conv: p.conv,
                text: p.text.clone(),
                heard: heard_part(&p.text, chars),
            }
        });
        let dropped: Vec<Line> = lock(&self.0.queue).drain(..).collect();
        for l in dropped {
            l.end_unsaid(self.0.journal.as_ref(), Outcome::Stopped);
        }
        self.0.speaker.stop();
        cut
    }

    /// Whether anything is being said or waits.
    pub fn busy(&self) -> bool {
        !lock(&self.0.queue).is_empty() || lock(&self.0.playing).is_some()
    }

    /// The streams with lines playing or waiting.
    pub fn streams(&self) -> Vec<i64> {
        let mut v: Vec<i64> = lock(&self.0.queue).iter().map(|l| l.meta.conv).collect();
        if let Some(p) = lock(&self.0.playing).as_ref() {
            v.push(p.conv);
        }
        v.sort_unstable();
        v.dedup();
        v
    }

    /// When the last line's sound started, and when the last line ended.
    pub fn last(&self) -> (Option<Instant>, Option<Instant>) {
        (*lock(&self.0.last_start), *lock(&self.0.last_end))
    }

    /// Waits until nothing is said or waits, at most `limit`.
    #[cfg(test)]
    pub fn wait(&self, limit: Duration) {
        let end = Instant::now() + limit;
        while self.busy() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn run(inner: &Inner) {
    loop {
        let mut line = {
            let mut q = lock(&inner.queue);
            loop {
                if let Some(l) = q.pop_front() {
                    // Marked as playing before the queue lock goes, so `busy` never sees a gap.
                    *lock(&inner.playing) = Some(Playing {
                        text: l.text.clone(),
                        conv: l.meta.conv,
                        sound: None,
                    });
                    break l;
                }
                q = inner.cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let epoch = inner.epoch.load(Ordering::SeqCst);
        let mut on_start = line.on_start.take();
        let mut sound: Option<Instant> = None;
        let mut started = || {
            let t = Instant::now();
            sound = Some(t);
            *lock(&inner.last_start) = Some(t);
            if let Some(p) = lock(&inner.playing).as_mut() {
                p.sound = Some(t);
            }
            if let Some(f) = on_start.take() {
                f();
            }
        };
        let said = inner.speaker.say(
            &line.text,
            line.meta.mood.as_deref(),
            line.meta.style.as_deref(),
            &mut started,
        );
        if let Err(e) = &said {
            // Silent (a recorded call, the voice not installed): the screen still has every word.
            eprintln!("katnissd: not spoken ({e}): {}", line.text);
        }
        let ended = Instant::now();
        if sound.is_some() {
            *lock(&inner.last_end) = Some(ended);
        }
        let cut = inner.epoch.load(Ordering::SeqCst) != epoch;
        if let Some(j) = &inner.journal {
            let chars = line.text.chars().count();
            let (outcome, played) = match (&said, cut, sound) {
                (Err(_), _, _) | (_, _, None) => (Outcome::Silent, 0),
                (Ok(()), true, Some(s)) => {
                    let heard = (ended - s).as_secs_f64() * CHARS_PER_SEC;
                    (Outcome::Stopped, (heard as usize).min(chars))
                }
                (Ok(()), false, Some(_)) => (Outcome::Said, chars),
            };
            j(Record {
                meta: line.meta.clone(),
                text: line.text.clone(),
                queued: line.queued,
                started: sound,
                ended,
                outcome,
                played_chars: played,
            });
        }
        // Only now is she quiet: whoever waits for that finds the line in the journal.
        *lock(&inner.playing) = None;
        if let Some(f) = line.on_end.take() {
            f();
        }
    }
}

/// Her real voice: a clip rendered ahead when one is ready (the acknowledgements, prepared lines), else the chosen
/// `assistant.voice` live through `voice_ops::preview` (the warm Qwen persona streams; the sherpa voices render first).
/// It refuses during a recorded call, so she is silent then (A17.5).
pub struct Real {
    pub d: Arc<crate::state::Daemon>,
}

/// What one spoken line may be (`voice_preview`'s limit): a longer reply is cut at a sentence end.
const MAX_CHARS: usize = 400;

fn fit(text: &str) -> String {
    if text.chars().count() <= MAX_CHARS {
        return text.to_string();
    }
    let head: String = text.chars().take(MAX_CHARS).collect();
    match head.rfind(['.', '?', '!']) {
        Some(i) if i > 40 => head[..=i].to_string(),
        _ => head,
    }
}

impl Speaker for Real {
    fn say(
        &self,
        text: &str,
        mood: Option<&str>,
        style: Option<&str>,
        started: &mut dyn FnMut(),
    ) -> Result<(), String> {
        if crate::capture::get().recording() {
            return Err("a call is being recorded".into());
        }
        let text = fit(text);
        // A styled sentence: its render by the style voice if it is ready in time, else said plainly (never slower).
        let styled = style.and_then(|st| {
            crate::clips::styled_ready_or_wait(&self.d, &text, st, Duration::from_millis(800))
        });
        if let Some(st) = style {
            // Whether a style made it in time (the live evaluation counts these).
            eprintln!(
                "katnissd: styled line ({st}) {}",
                if styled.is_some() {
                    "played styled"
                } else {
                    "said plainly: its render wasn't ready"
                }
            );
        }
        // The Island shows her words as they are heard (`levels` follows the audio).
        crate::levels::line_text(&text);
        if let Some(clip) = styled {
            crate::voice_ops::play_file(&clip).map_err(|(_, m)| m)?;
        } else if let Some(clip) =
            crate::clips::ready_or_wait(&self.d, &text, mood, Duration::from_secs(4))
        {
            crate::voice_ops::play_file(&clip).map_err(|(_, m)| m)?;
        } else {
            let mut p = serde_json::Map::new();
            p.insert("text".into(), serde_json::json!(text));
            if let Some(m) = mood {
                p.insert("mood".into(), serde_json::json!(m));
            }
            crate::voice_ops::preview(&self.d, &p).map_err(|(_, m)| m)?;
        }
        started();
        let end = Instant::now() + Duration::from_secs(60);
        while crate::voice_ops::playing() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn stop(&self) {
        let _ = crate::voice_ops::stop();
    }

    fn prepare(&self, text: &str, mood: Option<&str>, style: Option<&str>) {
        match style {
            Some(st) => crate::clips::prepare_styled(&self.d, &fit(text), st),
            None => crate::clips::prepare(&self.d, &fit(text), mood),
        }
    }
}

/// A voice with no sound for the end-to-end tests (`KATNISS_FAKE_SPEAKER=<characters a second>[:<ms to first sound>]`):
/// each line takes as long as she would take to say it, so the queue and the turn see her real pace.
pub struct Paced {
    cps: f64,
    first_ms: u64,
    stopped: std::sync::atomic::AtomicBool,
}

impl Paced {
    /// From `KATNISS_FAKE_SPEAKER`, when it is set.
    pub fn from_env() -> Option<Self> {
        let v = std::env::var("KATNISS_FAKE_SPEAKER").ok()?;
        let mut it = v.split(':');
        let cps = it.next()?.trim().parse::<f64>().ok()?.max(0.5);
        let first_ms = it.next().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
        Some(Self {
            cps,
            first_ms,
            stopped: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn wait(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.stopped.load(Ordering::SeqCst) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }
}

impl Speaker for Paced {
    fn say(
        &self,
        text: &str,
        _mood: Option<&str>,
        _style: Option<&str>,
        started: &mut dyn FnMut(),
    ) -> Result<(), String> {
        self.stopped.store(false, Ordering::SeqCst);
        if !self.wait(Duration::from_millis(self.first_ms)) {
            return Ok(());
        }
        started();
        let secs = text.chars().count() as f64 / self.cps;
        self.wait(Duration::from_secs_f64(secs));
        Ok(())
    }
    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
pub mod fake {
    //! A speaker that records what it was asked to say, taking `ms` per line.
    use super::*;

    #[derive(Default)]
    pub struct Fake {
        pub said: Mutex<Vec<String>>,
        pub ms: u64,
        stopped: std::sync::atomic::AtomicBool,
    }

    impl Fake {
        pub fn new(ms: u64) -> Arc<Self> {
            Arc::new(Self {
                ms,
                ..Self::default()
            })
        }
    }

    pub struct Shared(pub Arc<Fake>);

    impl Speaker for Shared {
        fn say(
            &self,
            text: &str,
            _mood: Option<&str>,
            _style: Option<&str>,
            started: &mut dyn FnMut(),
        ) -> Result<(), String> {
            self.0.stopped.store(false, Ordering::SeqCst);
            started();
            lock(&self.0.said).push(text.to_string());
            let end = Instant::now() + Duration::from_millis(self.0.ms);
            while Instant::now() < end && !self.0.stopped.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        }
        fn stop(&self) {
            self.0.stopped.store(true, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{Fake, Shared};
    use super::*;

    #[test]
    fn her_words_are_said_in_order_and_host_lines_only_when_there_is_room() {
        let f = Fake::new(60);
        let m = Mouth::new(Box::new(Shared(f.clone())));
        assert!(m.say(Line::new(Kind::Ack, "Your todos…")));
        std::thread::sleep(Duration::from_millis(20));
        // While the ack is said, a host line would crowd it: dropped.
        assert!(!m.say(Line::new(Kind::Host, "Going through your todos.")));
        assert!(m.say(Line::new(Kind::Speech, "Let me find that task.")));
        assert!(m.say(Line::new(
            Kind::Reply,
            "**No** open task about authentication."
        )));
        m.wait(Duration::from_secs(2));
        assert_eq!(
            *f.said.lock().unwrap(),
            vec![
                "Your todos…",
                "Let me find that task.",
                "No open task about authentication."
            ]
        );
        let (start, end) = m.last();
        assert!(start.is_some() && end.is_some() && end >= start);
    }

    #[test]
    fn stop_empties_the_queue_and_says_what_was_heard() {
        let f = Fake::new(400);
        let m = Mouth::new(Box::new(Shared(f.clone())));
        let mut first = Line::new(
            Kind::Reply,
            "Robin sent three things today about the release.",
        );
        first.meta.conv = 7;
        assert!(m.say(first));
        let ended = Arc::new(Mutex::new(false));
        let e = ended.clone();
        let mut next = Line::new(Kind::Speech, "And two more.");
        next.on_end = Some(Box::new(move || *e.lock().unwrap() = true));
        assert!(m.say(next));
        std::thread::sleep(Duration::from_millis(250));
        let cut = m.stop().expect("something was playing");
        assert_eq!(cut.conv, 7);
        assert!(cut.text.starts_with("Robin sent"));
        assert!(
            cut.text.starts_with(&cut.heard) && cut.heard.len() < cut.text.len(),
            "{cut:?}"
        );
        assert!(*ended.lock().unwrap(), "a dropped line still ends");
        m.wait(Duration::from_secs(2));
        assert_eq!(f.said.lock().unwrap().len(), 1);
        assert!(!m.busy());
    }

    #[test]
    fn a_reply_drops_waiting_host_lines_and_a_waiting_ack() {
        let f = Fake::new(150);
        let m = Mouth::new(Box::new(Shared(f.clone())));
        assert!(m.say(Line::new(Kind::Speech, "Checking Slack.")));
        assert!(m.say(Line::new(Kind::Ack, "One sec.")));
        assert!(m.say(Line::new(Kind::Reply, "Nothing new from Robin.")));
        m.wait(Duration::from_secs(2));
        assert_eq!(
            *f.said.lock().unwrap(),
            vec!["Checking Slack.", "Nothing new from Robin."]
        );
        assert_eq!(heard_part("one two three", 5), "one");
        assert_eq!(heard_part("one two", 99), "one two");
    }
}
