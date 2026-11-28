//! Her voice queue (A17.5, A17.11 part 3). `voice_warm::speak` stops whatever is playing, so the lines of a turn (the
//! acknowledgement, a step, the reply) go through this queue and play one after another:
//! - the acknowledgement is always said;
//! - a step line is said only when nothing else waits and the last line started ≥ 3 s ago ("no more than one spoken
//!   line every ~3 s"; the screen shows every step), and a waiting step is dropped once the reply is ready;
//! - the reply is always said;
//! - [`Mouth::stop`] (barge-in, Stop) empties the queue and cuts the line playing.
//!
//! The speaker is the real voice (`voice_ops::preview`: the warm Qwen persona or the sherpa voices; silent during a
//! recorded call) or, in tests, a fake.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// At most one spoken step every this long.
pub const STEP_GAP: Duration = Duration::from_secs(3);

pub trait Speaker: Send + Sync {
    /// Says `text`, calling `started` when its sound starts; returns when it has been said or was stopped.
    fn say(&self, text: &str, started: &mut dyn FnMut()) -> Result<(), String>;
    fn stop(&self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ack,
    Step,
    Reply,
}

type Hook = Box<dyn FnOnce() + Send>;

/// What a line is for, as the journal (`assistant_lines`) and `assistant_stats` name it.
#[allow(dead_code)] // host and partial lines come with stage 1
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
}

/// Where a line belongs: its turn, its slot, the situation it was chosen in, and the turn's key-up (the clock its
/// timings are measured on).
#[derive(Debug, Clone)]
pub struct Meta {
    pub conv: i64,
    pub turn: i64,
    pub slot: &'static str,
    pub t0: Instant,
    pub situation: serde_json::Value,
    pub mood: Option<String>,
}

impl Default for Meta {
    fn default() -> Self {
        Self {
            conv: 0,
            turn: 0,
            slot: slot::REPLY,
            t0: Instant::now(),
            situation: serde_json::json!({}),
            mood: None,
        }
    }
}

/// How a line ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Said,
    /// The queue's rules skipped it (a step with no room, a step gone stale when the reply came).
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
    /// Runs when its sound starts (the turn shows "speaking" then).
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
            Kind::Step => slot::STEP,
            Kind::Reply => slot::REPLY,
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

struct Inner {
    queue: Mutex<VecDeque<Line>>,
    cv: Condvar,
    /// When the line being said started, if one is.
    speaking: Mutex<Option<Instant>>,
    last_start: Mutex<Option<Instant>>,
    /// Bumped by `stop`, so a line started before it isn't followed by the rest of the queue.
    epoch: AtomicU64,
    speaker: Box<dyn Speaker>,
    journal: Option<Journal>,
}

#[derive(Clone)]
pub struct Mouth(Arc<Inner>);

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
            speaking: Mutex::new(None),
            last_start: Mutex::new(None),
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
                // Steps still waiting are out of date once the answer is here.
                let stale: Vec<Line> = {
                    let (keep, stale): (VecDeque<Line>, VecDeque<Line>) =
                        q.drain(..).partition(|l| l.kind != Kind::Step);
                    *q = keep;
                    stale.into_iter().collect()
                };
                for l in stale {
                    l.end_unsaid(journal, Outcome::Dropped);
                }
            }
            Kind::Step => {
                let busy = !q.is_empty() || lock(&self.0.speaking).is_some();
                let recent = lock(&self.0.last_start).is_some_and(|t| t.elapsed() < STEP_GAP);
                if busy || recent {
                    drop(q);
                    line.end_unsaid(journal, Outcome::Dropped);
                    return false;
                }
            }
            Kind::Ack => {}
        }
        q.push_back(line);
        self.0.cv.notify_all();
        true
    }

    /// Stops what is being said and drops what waits.
    pub fn stop(&self) {
        self.0.epoch.fetch_add(1, Ordering::SeqCst);
        let dropped: Vec<Line> = lock(&self.0.queue).drain(..).collect();
        for l in dropped {
            l.end_unsaid(self.0.journal.as_ref(), Outcome::Stopped);
        }
        self.0.speaker.stop();
    }

    /// Whether anything is being said or waits.
    pub fn busy(&self) -> bool {
        !lock(&self.0.queue).is_empty() || lock(&self.0.speaking).is_some()
    }

    /// Waits until nothing is said or waits, at most `limit`.
    #[cfg(test)]
    pub fn wait(&self, limit: Duration) {
        let end = Instant::now() + limit;
        while self.busy() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn run(inner: &Inner) {
    loop {
        let mut line = {
            let mut q = lock(&inner.queue);
            loop {
                if let Some(l) = q.pop_front() {
                    // Marked as speaking before the queue lock goes, so `busy` never sees a gap.
                    *lock(&inner.speaking) = Some(Instant::now());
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
            if let Some(f) = on_start.take() {
                f();
            }
        };
        let said = inner.speaker.say(&line.text, &mut started);
        if let Err(e) = &said {
            // Silent (a recorded call, the voice not installed): the screen still has every word.
            eprintln!("katnissd: not spoken ({e}): {}", line.text);
        }
        *lock(&inner.speaking) = None;
        if let Some(f) = line.on_end.take() {
            f();
        }
        let ended = Instant::now();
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
        if cut {
            continue; // stopped while it spoke: the queue was emptied already
        }
    }
}

/// Her real voice: the chosen `assistant.voice` through `voice_ops::preview` (the warm Qwen persona streams; the
/// sherpa voices render first). It refuses during a recorded call, so she is silent then (A17.5).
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
    fn say(&self, text: &str, started: &mut dyn FnMut()) -> Result<(), String> {
        let mut p = serde_json::Map::new();
        p.insert("text".into(), serde_json::json!(fit(text)));
        crate::voice_ops::preview(&self.d, &p).map_err(|(_, m)| m)?;
        started();
        let end = Instant::now() + Duration::from_secs(60);
        while crate::voice_ops::playing() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn stop(&self) {
        let _ = crate::voice_ops::stop();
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
    fn say(&self, text: &str, started: &mut dyn FnMut()) -> Result<(), String> {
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
        fn say(&self, text: &str, started: &mut dyn FnMut()) -> Result<(), String> {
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
    fn the_ack_and_the_reply_are_said_and_steps_only_when_there_is_room() {
        let f = Fake::new(60);
        let m = Mouth::new(Box::new(Shared(f.clone())));
        assert!(m.say(Line::new(Kind::Ack, "Checking your todos.")));
        // While the ack is said, a step would crowd it: dropped (the screen still shows it).
        assert!(!m.say(Line::new(Kind::Step, "Looking for the auth task.")));
        assert!(m.say(Line::new(
            Kind::Reply,
            "**No** open task about authentication."
        )));
        m.wait(Duration::from_secs(2));
        assert_eq!(
            *f.said.lock().unwrap(),
            vec!["Checking your todos.", "No open task about authentication."]
        );
    }

    #[test]
    fn a_step_waiting_when_the_reply_comes_is_dropped_and_stop_empties_the_queue() {
        let f = Fake::new(300);
        let m = Mouth::new(Box::new(Shared(f.clone())));
        // Long ago: a step may be said when nothing else is.
        assert!(m.say(Line::new(Kind::Step, "Reading today's Daybook.")));
        m.wait(Duration::from_secs(2));
        assert!(m.say(Line::new(Kind::Ack, "On it.")));
        let ended = Arc::new(Mutex::new(false));
        let e = ended.clone();
        let mut step = Line::new(Kind::Step, "Now checking Slack.");
        step.on_end = Some(Box::new(move || *e.lock().unwrap() = true));
        assert!(!m.say(step), "the ack is still playing");
        assert!(*ended.lock().unwrap(), "a dropped line still ends");
        assert!(m.say(Line::new(Kind::Reply, "Done.")));
        m.stop();
        m.wait(Duration::from_secs(2));
        let said = f.said.lock().unwrap().clone();
        assert!(
            !said.contains(&"Done.".to_string()),
            "stopped before the reply: {said:?}"
        );
        assert!(!m.busy());
    }
}
