//! The orchestrator's routing rules (PLAN A18.3): where each thing the person says goes, decided by host code before any
//! model runs. Pure: a [`Scene`] (the live streams, what holds the floor, what waits, an open draft, the working set's
//! head) and the words in, a [`Route`] out. Spike P2 replays the eval set's follow-ups and the corrections corpus through
//! [`route`] (`evals/assistant/routing.json`).
//!
//! The rules, in order:
//! 1. an open draft takes its own commands ("read it back", "change the last part to …", "send it") and its lines;
//! 2. a yes, a no or a pick while a question or preview holds the floor → that item (D31, A18.4); "next" moves it;
//!    "send the Jazer one" picks a waiting item by its title;
//! 3. "stop", "cancel", "never mind" → the stream named, else the one with the floor, else the newest;
//!    "drop the Slack one" ends that stream;
//! 4. a correction within 20 s of a stream's request ("no, Sasha", "I meant staging", "actually make it tomorrow") →
//!    that stream as its next message;
//! 5. "about X …", "back to X", or "it"/"that" with no subject of its own, where X is a stream's subject or a task →
//!    that stream (restarted from its card if it was released); a follow-up about the last answer ("and which of those
//!    are in progress?") → the stream that gave it;
//! 6. anything else → a new stream. When unsure it is a new stream: that is safe, because anything that leaves the
//!    machine still waits for a yes.

/// How long after a stream's request a correction still belongs to it.
pub const CORRECTION_SECS: f64 = 20.0;
/// How long a bare yes, no or pick may come after the floor's item was said.
pub const FLOOR_SECS: f64 = 60.0;
/// How long after an answer a follow-up about it still goes to its stream.
pub const FOLLOW_UP_SECS: f64 = 90.0;
/// How long "it" keeps meaning the working set's newest subject.
pub const IT_SECS: f64 = 10.0 * 60.0;

/// One stream as the orchestrator sees it.
#[derive(Debug, Clone, Default)]
pub struct StreamView {
    pub id: i64,
    /// What it is about, in words ("Jazer", "TD-74", "the auth thread").
    pub subject: Option<String>,
    /// Lowercase words that name it: its subject, the people and keys of its requests.
    pub words: Vec<String>,
    /// Seconds since the person's last request to it.
    pub asked_secs: Option<f64>,
    /// Seconds since its last answer ended.
    pub answered_secs: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FloorKind {
    /// Her question with its choices.
    Question { choices: Vec<String> },
    /// A preview (or several of one turn) waiting for a yes.
    Preview,
    /// An offer after an announcement ("Want a PR?") or an armed action to confirm.
    Offer,
}

/// What holds the floor.
#[derive(Debug, Clone)]
pub struct FloorView {
    pub item: u64,
    pub stream: Option<i64>,
    pub kind: FloorKind,
    pub title: String,
    /// Seconds since it was last said.
    pub said_secs: f64,
}

/// An item waiting for the person that doesn't hold the floor.
#[derive(Debug, Clone)]
pub struct Waiting {
    pub item: u64,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct DraftView {
    pub task: i64,
    /// Seconds since a line was last added.
    pub added_secs: f64,
}

/// A task that can be come back to (A18.7).
#[derive(Debug, Clone)]
pub struct TaskView {
    pub id: i64,
    pub subject: String,
    pub stream: Option<i64>,
}

/// The working set's newest entry (the shared "it", A18.2).
#[derive(Debug, Clone)]
pub struct Head {
    /// Shown in the trace; the route uses the stream and task.
    #[allow(dead_code)]
    pub subject: String,
    pub stream: Option<i64>,
    pub task: Option<i64>,
    pub secs: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub streams: Vec<StreamView>,
    pub floor: Option<FloorView>,
    pub waiting: Vec<Waiting>,
    pub draft: Option<DraftView>,
    pub head: Option<Head>,
    pub tasks: Vec<TaskView>,
    /// The people she knows by name (full names).
    pub people: Vec<String>,
    /// The floor's window (default [`FLOOR_SECS`]; the tests shorten it).
    pub floor_secs: Option<f64>,
    /// The visible tab shows a table (A21.6): "only the overdue ones", "sort by priority" are the host's.
    pub card: bool,
    /// The visible tab's stream: "those", "and which of them…" mean what is on screen (real use, 2026-11-29).
    pub visible: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Yes,
    No,
    /// A choice, 1-based.
    Pick(usize),
    /// Words that answer her question.
    Words,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DraftCmd {
    Append,
    ReadBack,
    /// "change the last part to …": the new words.
    ReplaceLast(String),
    /// "drop the second point": 1-based; 0 = the last.
    Drop(usize),
    /// "write it up properly": her model edits it.
    WriteUp,
    Send,
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// The floor's item answered.
    Floor {
        item: u64,
        answer: Answer,
    },
    /// A bare yes or no came too late (> 60 s): she asks again.
    AskAgain {
        item: u64,
    },
    /// "yes to both", "send all of them", "cancel them all" while several previews wait: every waiting preview is
    /// answered at once (the engine leaves out what isn't a preview: a question needs its own words).
    All {
        yes: bool,
    },
    /// A waiting item picked by name ("send the Jazer one"): it takes the floor and is confirmed.
    Pick {
        item: u64,
        yes: bool,
    },
    /// Several waiting items match: she asks which.
    Which {
        items: Vec<u64>,
    },
    /// "next": the floor moves on.
    Next,
    Stop {
        stream: Option<i64>,
    },
    /// "drop the Slack one": that stream ends, its preview discarded.
    Drop {
        stream: i64,
    },
    /// To this stream as its next message: a correction, a follow-up, "about X", "it".
    To {
        stream: i64,
        why: Why,
    },
    /// "about X" where X is a task with no live stream: a new stream primed with its card.
    Card {
        task: i64,
    },
    Draft {
        task: i64,
        cmd: DraftCmd,
    },
    /// "what are you doing?", "what's waiting for me?", "what did I miss?": answered by the host, no model.
    Host(&'static str),
    /// A bare yes or no with nothing waiting for one.
    Nothing,
    /// An operation on the visible card (A21.6), no model: the op and its parameters.
    OnScreen(&'static str, serde_json::Value),
    New,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Why {
    Correction,
    FollowUp,
    About,
    It,
}

// ---- words ----------------------------------------------------------------------------------------------------------

pub fn norm(text: &str) -> String {
    text.to_lowercase()
        .replace(['\u{2019}', '`'], "'")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '\'' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The norm without apostrophes (for word lists written without them).
fn flat(text: &str) -> String {
    norm(text).replace('\'', "")
}

/// A command's words without the run-up and the tail a person adds ("ok go back to the jira tab", "close the console
/// please"): real use, 2026-11-29, "ok …" went to the model and opened a tab of its own.
pub fn bare(text: &str) -> String {
    const LEAD: &[&str] = &[
        "ok ",
        "okay ",
        "alright ",
        "all right ",
        "so ",
        "and ",
        "now ",
        "um ",
        "uh ",
        "hey ",
        "katniss ",
        "please ",
        "can you ",
        "could you ",
        "would you ",
        "right ",
        "fine ",
        "cool ",
        "then ",
    ];
    const TAIL: &[&str] = &[
        " please",
        " for me",
        " now",
        " then",
        " thanks",
        " thank you",
    ];
    let mut t = flat(text);
    loop {
        let before = t.len();
        for p in LEAD {
            if let Some(r) = t.strip_prefix(p) {
                t = r.to_string();
            }
        }
        for p in TAIL {
            if let Some(r) = t.strip_suffix(p) {
                t = r.to_string();
            }
        }
        if t.len() == before {
            return t;
        }
    }
}

const YES: &[&str] = &[
    "yes",
    "yeah",
    "yep",
    "yup",
    "sure",
    "ok",
    "okay",
    "yes please",
    "send it",
    "send",
    "do it",
    "go ahead",
    "confirm",
    "yes send it",
    "yes do it",
    "ok send it",
    "okay send it",
    "yes go ahead",
    "haan",
    "haan bhejo",
    "all of them",
    "yes to all",
    "all three",
    "both",
    "sounds good",
    "ok do it",
    "okay do it",
    "please do",
    "yes please do",
    "arm it",
    // Her coding-thread previews ask "Start it?" and "Post it?" (A19.3).
    "start it",
    "yes start it",
    "post it",
    "yes post it",
];

const NO: &[&str] = &[
    "no",
    "nope",
    "cancel",
    "dont",
    "dont send it",
    "dont send",
    "never mind",
    "nevermind",
    "no dont",
    "no thanks",
    "nahi",
    "forget it",
    "cancel it",
    "not now",
    "dont do it",
    "no leave it",
    "leave it",
];

pub fn is_yes(text: &str) -> bool {
    YES.contains(&flat(text).as_str())
}

pub fn is_no(text: &str) -> bool {
    NO.contains(&flat(text).as_str())
}

/// Words that make a yes or no a plural one.
const PLURAL: &[&str] = &["all", "both", "everything", "every", "each", "lot"];
/// What else a plural yes may say and still be only that ("yes to all of them", "send both", "go ahead with everything").
const PLURAL_YES_WORDS: &[&str] = &[
    "yes", "yeah", "yep", "yup", "sure", "ok", "okay", "please", "send", "do", "it", "go", "ahead",
    "confirm", "approve", "post", "run", "start", "haan", "bhejo", "thanks", "thank", "you",
    "just", "good",
];
const PLURAL_NO_WORDS: &[&str] = &[
    "no", "nope", "cancel", "drop", "discard", "dont", "never", "mind", "forget", "leave", "nahi",
    "any", "send", "do", "it", "please",
];
const PLURAL_FILLER: &[&str] = &[
    "to",
    "for",
    "with",
    "of",
    "them",
    "those",
    "these",
    "the",
    "and",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "above",
    "that",
    "this",
    "on",
    "all",
    "both",
    "everything",
    "every",
    "each",
    "lot",
];

/// A yes (`Some(true)`) or a no (`Some(false)`) said for several things together: "yes to both", "send all of them",
/// "go ahead with everything", "cancel them all". Anything that adds a name or a condition ("yes to all except the Jira
/// one", "send all 13") is not this: it goes to her, who reads it whole.
pub fn plural_answer(text: &str) -> Option<bool> {
    let t = flat(text);
    let words: Vec<&str> = t.split_whitespace().collect();
    if words.is_empty() || !words.iter().any(|w| PLURAL.contains(w)) {
        return None;
    }
    let only = |extra: &[&str]| {
        words
            .iter()
            .all(|w| extra.contains(w) || PLURAL_FILLER.contains(w))
    };
    let yes_word = |w: &&str| {
        matches!(
            *w,
            "yes"
                | "yeah"
                | "yep"
                | "yup"
                | "sure"
                | "ok"
                | "okay"
                | "send"
                | "do"
                | "go"
                | "confirm"
                | "approve"
                | "post"
                | "run"
                | "start"
                | "haan"
                | "bhejo"
                | "both"
                | "all"
                | "everything"
        )
    };
    let no_word = |w: &&str| {
        matches!(
            *w,
            "no" | "nope"
                | "cancel"
                | "drop"
                | "discard"
                | "dont"
                | "never"
                | "forget"
                | "leave"
                | "nahi"
        )
    };
    if words.iter().any(no_word) && only(PLURAL_NO_WORDS) {
        return Some(false);
    }
    // A bare "all of them" or "both" is a yes (the same words the single-answer list has).
    if only(PLURAL_YES_WORDS) && words.iter().any(yes_word) {
        return Some(true);
    }
    None
}

/// The choice `text` picks among `choices` (1-based): "2", "the second one", "second", or the choice's own words.
pub fn choice_of(text: &str, choices: &[String]) -> Option<usize> {
    let t = norm(text);
    let t = t
        .trim_start_matches("the ")
        .trim_end_matches(" please")
        .trim_end_matches(" one")
        .to_string();
    const ORD: &[&[&str]] = &[
        &["1", "one", "first", "number one", "number 1"],
        &["2", "two", "second", "number two", "number 2"],
        &["3", "three", "third", "number three", "number 3"],
    ];
    for (i, words) in ORD.iter().enumerate() {
        if i < choices.len() && words.contains(&t.as_str()) {
            return Some(i + 1);
        }
    }
    if t == "last" && !choices.is_empty() {
        return Some(choices.len());
    }
    choices
        .iter()
        .position(|c| norm(c) == t || (t.len() >= 4 && norm(c).contains(&t)))
        .map(|i| i + 1)
}

/// How a new request usually starts: a command or a question about something else. A short answer to her question
/// doesn't.
const OPENERS: &[&str] = &[
    "what",
    "whats",
    "which",
    "how",
    "hows",
    "when",
    "who",
    "whos",
    "where",
    "why",
    "is",
    "are",
    "do",
    "does",
    "did",
    "can",
    "could",
    "would",
    "will",
    "tell",
    "send",
    "set",
    "remind",
    "open",
    "start",
    "check",
    "show",
    "find",
    "add",
    "mark",
    "move",
    "create",
    "make",
    "ask",
    "let",
    "please",
    "post",
    "message",
    "dm",
    "reply",
    "comment",
    "log",
    "stop",
    "pause",
    "resume",
    "record",
    "summarize",
    "summarise",
    "read",
    "write",
    "draft",
    "schedule",
    "book",
    "close",
    "merge",
    "launch",
    "play",
    "turn",
    "switch",
    "search",
    "look",
    "give",
    "list",
    "help",
    "katniss",
    "hey",
    "forward",
    "watch",
    "keep",
    "quiet",
    "mute",
    "undo",
    "run",
    "any",
    "anything",
    "hows",
];

fn first_word(t: &str) -> &str {
    t.split_whitespace().next().unwrap_or("")
}

fn opens_request(t: &str) -> bool {
    let f = flat(t);
    let w = first_word(&f);
    OPENERS.contains(&w)
}

/// Joining words that start a follow-up about the last answer.
const JOINS: &[&str] = &[
    "and", "also", "plus", "then", "so", "ok", "okay", "oh", "but",
];
/// Words that point back at what was just said.
const BACK: &[&str] = &[
    "those",
    "these",
    "them",
    "that",
    "it",
    "this",
    "they",
    "ones",
    "of those",
    "of them",
    "same",
    "else",
    "more",
    "tomorrow",
    "yesterday",
    "today",
    "instead",
];

/// Words that say nothing about what a stream is about.
const STOP: &[&str] = &[
    "the",
    "a",
    "an",
    "to",
    "on",
    "in",
    "of",
    "for",
    "and",
    "or",
    "my",
    "me",
    "i",
    "it",
    "that",
    "this",
    "is",
    "was",
    "about",
    "with",
    "what",
    "whats",
    "one",
    "thing",
    "back",
    "also",
    "please",
    "can",
    "you",
    "your",
    "from",
    "at",
    "by",
    "be",
    "do",
    "did",
    "does",
    "have",
    "has",
    "had",
    "im",
    "i'm",
    "its",
    "it's",
    "just",
    "now",
    "again",
    "too",
    "some",
    "any",
    "there",
    "here",
    "so",
    "if",
    "then",
    "up",
    "out",
    "get",
    "go",
    "say",
    "said",
    "tell",
    "ask",
    "send",
    "let",
    "know",
    "when",
    "how",
    "who",
    "which",
    "message",
    "thread",
    "ticket",
    "issue",
    "task",
    "prompt",
    "today",
    "yesterday",
    "tomorrow",
    "add",
    "make",
    "write",
    "check",
    "him",
    "her",
    "them",
    "they",
    "he",
    "she",
    "we",
    "our",
    "us",
    "be",
    "been",
    "being",
    "are",
    "were",
    "will",
    "would",
    "should",
    "could",
    "not",
    "no",
    "yes",
    "but",
    "as",
    "all",
    "more",
    "new",
    "old",
    "other",
    "another",
    "same",
    "still",
];

/// The content words of `text`: lowercase, no stop words, at least two letters.
pub fn content_words(text: &str) -> Vec<String> {
    flat(text)
        .split_whitespace()
        .filter(|w| w.chars().count() >= 2 && !STOP.contains(w))
        .map(str::to_string)
        .collect()
}

/// A Jira key in the words ("TD-74", "td 74" said as "TD seventy four" is the cleanup's job).
fn jira_key(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '-')
        .find(|w| {
            let mut parts = w.splitn(2, '-');
            let (a, b) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            a.len() >= 2
                && a.chars().all(|c| c.is_ascii_alphabetic())
                && !b.is_empty()
                && b.chars().all(|c| c.is_ascii_digit())
        })
        .map(str::to_uppercase)
}

/// "PR 412", "pull request 412".
fn pr_number(text: &str) -> Option<String> {
    let t = norm(text).replace("pull request", "pr");
    let words: Vec<&str> = t.split_whitespace().collect();
    words.windows(2).find_map(|w| {
        (w[0] == "pr" && w[1].chars().all(|c| c.is_ascii_digit()) && !w[1].is_empty())
            .then(|| format!("PR {}", w[1]))
    })
}

/// "the auth thread", "the migration thread": the words before "thread".
fn thread_name(text: &str) -> Option<String> {
    let t = norm(text);
    let words: Vec<&str> = t.split_whitespace().collect();
    let i = words.iter().position(|w| *w == "thread")?;
    let mut name: Vec<&str> = Vec::new();
    for w in words[..i].iter().rev() {
        if matches!(
            *w,
            "the" | "a" | "that" | "this" | "my" | "to" | "in" | "on" | "about" | "for"
        ) {
            break;
        }
        name.insert(0, w);
        if name.len() == 3 {
            break;
        }
    }
    (!name.is_empty()).then(|| format!("the {} thread", name.join(" ")))
}

/// A person she knows, named in `text` (first name, capitalised).
pub fn person_in(text: &str, people: &[String]) -> Option<String> {
    let words: Vec<String> = flat(text).split_whitespace().map(str::to_string).collect();
    people.iter().find_map(|p| {
        let first = p.split_whitespace().next()?;
        let f = flat(first);
        (f.len() >= 3 && words.iter().any(|w| *w == f || *w == format!("{f}s"))).then(|| {
            let mut n = first.to_string();
            if let Some(c) = n.get(..1) {
                n = c.to_uppercase() + &n[1..];
            }
            n
        })
    })
}

/// What a request is about, in words a reply can open with ("Jazer", "TD-74", "PR 412", "the auth thread"), and the
/// words that name it. `None` when it names nothing in particular.
pub fn subject_of(text: &str, people: &[String]) -> Option<(String, Vec<String>)> {
    let label = thread_name(text)
        .or_else(|| jira_key(text))
        .or_else(|| pr_number(text))
        .or_else(|| person_in(text, people))?;
    let words = content_words(&label);
    Some((label, words))
}

/// The words a request names a stream by: its subject's, plus every content word.
pub fn words_of(text: &str, people: &[String]) -> Vec<String> {
    let mut w = content_words(text);
    if let Some((_, s)) = subject_of(text, people) {
        for x in s {
            if !w.contains(&x) {
                w.push(x);
            }
        }
    }
    w
}

/// The reply's opener when two streams are in flight: "About Jazer:", "The auth thread:", "About TD-74:".
pub fn opener(subject: &str) -> String {
    if let Some(rest) = subject.strip_prefix("the ") {
        format!("The {rest}:")
    } else {
        format!("About {subject}:")
    }
}

/// How well `words` name a stream or task with `names` (shared content words; a person or key counts double).
fn overlap(words: &[String], names: &[String]) -> usize {
    words
        .iter()
        .filter(|w| {
            names
                .iter()
                .any(|n| n == *w || (w.len() >= 4 && n.starts_with(w.as_str())))
        })
        .map(|w| {
            if w.contains('-') || w.chars().next().is_some_and(char::is_numeric) {
                2
            } else {
                1
            }
        })
        .sum()
}

/// The single best match of `words` among `cands` (id, names); `None` when nothing or a tie.
fn best<T: Copy>(words: &[String], cands: impl Iterator<Item = (T, Vec<String>)>) -> Option<T> {
    let mut scored: Vec<(usize, T)> = cands
        .map(|(id, names)| (overlap(words, &names), id))
        .filter(|(s, _)| *s > 0)
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    match scored.as_slice() {
        [] => None,
        [one] => Some(one.1),
        [a, b, ..] if a.0 > b.0 => Some(a.1),
        _ => None,
    }
}

/// "about X, …", "back to X", "regarding X", "for the X thread, …": the X.
fn about(text: &str) -> Option<String> {
    let t = norm(text);
    for p in [
        "about ",
        "back to ",
        "going back to ",
        "regarding ",
        "re ",
        "on the ",
        "for the ",
        "as for ",
        "and about ",
        "also about ",
        "what about ",
        "now about ",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            // The subject ends at the first comma in the words as said, or after a few words.
            let raw = text.to_lowercase();
            let cut = raw.find([',', ':', ';', '-']).map(|i| norm(&raw[..i]));
            let x = match cut {
                Some(c) if c.len() > p.len() => c[p.len().min(c.len())..].to_string(),
                _ => rest
                    .split_whitespace()
                    .take(4)
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            let x = if p == "on the " || p == "for the " {
                format!("the {x}")
            } else {
                x
            };
            if !x.trim().is_empty() {
                return Some(x);
            }
        }
    }
    None
}

/// A correction of what was just asked: "no, Sasha", "I meant staging", "actually make it tomorrow", "not Mikrank,
/// Sasha", "sorry, the other one", "make that four".
pub fn is_correction(text: &str) -> bool {
    let t = flat(text);
    let starts = [
        "no ",
        "nope ",
        "i meant",
        "i mean ",
        "actually",
        "sorry i meant",
        "sorry ",
        "not ",
        "make it ",
        "make that ",
        "change it to",
        "change that to",
        "i said ",
        "instead ",
        "wait ",
        "oh i meant",
        "rather ",
        "correction",
        "my bad",
        "scratch that",
    ];
    // "the mandate retry backoff, not the limit": a contrast after a comma, as said.
    let contrast = text.to_lowercase().contains(", not ");
    starts.iter().any(|s| t.starts_with(s))
        || t.ends_with(" instead")
        || contrast
        || t.contains(" not ") && t.split_whitespace().count() <= 5
}

/// A follow-up about the last answer: starts with a joining word or points back ("and which of those …", "anything due
/// tomorrow?", "what about Robin?"), and doesn't start a new command ("and tell Jazer I'm on it" is new).
pub fn is_follow_up(text: &str) -> bool {
    let t = flat(text);
    let words: Vec<&str> = t.split_whitespace().collect();
    let Some(first) = words.first() else {
        return false;
    };
    // "and tell Jazer …", "also remind me …": a joining word, then a new command.
    let after_join = if JOINS.contains(first) {
        words.get(1).copied().unwrap_or("")
    } else {
        ""
    };
    let commands = [
        "tell", "send", "set", "remind", "open", "start", "ask", "post", "message", "dm", "add",
        "mark", "move", "create", "make", "log", "record", "launch", "play", "schedule", "merge",
        "draft", "write", "forward", "watch", "let",
    ];
    if commands.contains(&after_join) {
        return false;
    }
    if t.starts_with("what about")
        || t.starts_with("how about")
        || t.starts_with("and what")
        || t.starts_with("and which")
        || t.starts_with("and how")
        || t.starts_with("and when")
        || t.starts_with("and who")
        || t.starts_with("anything")
        || t.starts_with("any ")
        || (t.starts_with("which of those")
            || t.starts_with("which of them")
            || t.starts_with("which of these"))
        || (t.starts_with("how many of those")
            || t.starts_with("how many of them")
            || t.starts_with("how many of these"))
        || t.starts_with("and the ")
        || t.starts_with("only ")
        || t.starts_with("just the")
    {
        return true;
    }
    if JOINS.contains(first) && words.len() > 1 {
        return true;
    }
    // "What did I do yesterday?" asks a whole question; "and yesterday?", "same for tomorrow" follow one.
    let days = ["tomorrow", "yesterday", "today"];
    words.len() <= 6
        && BACK
            .iter()
            .any(|b| words.contains(b) && (!days.contains(b) || words.len() <= 3))
        && !commands.contains(first)
}

/// A follow-up by its opening words alone ("and which of those …", "what about …", "only …"), not by a word like "that"
/// somewhere in a short request.
fn is_plain_follow_up(text: &str) -> bool {
    let t = flat(text);
    [
        "what about",
        "how about",
        "and what",
        "and which",
        "and how",
        "and when",
        "and who",
        "which of those",
        "which of them",
        "which of these",
        "how many of those",
        "how many of them",
        "how many of these",
        "and the ",
        "only ",
        "just the",
    ]
    .iter()
    .any(|p| t.starts_with(p))
}

/// "it", "that", "that thread", "him" as the object, with no subject of its own: "make a PR for it", "merge that",
/// "what did it change?". "I'm on it" is not one.
pub fn points_back(text: &str, people: &[String]) -> bool {
    if subject_of(text, people).is_some() {
        return false;
    }
    let t = flat(text);
    if t.contains("im on it")
        || t.contains("on it ")
        || t.ends_with("on it")
        || t.contains("of it all")
    {
        return false;
    }
    // "What time is it?", "how cold is it?": an "it" that points at nothing (real use, 2026-11-29).
    if t.ends_with(" is it")
        && [
            "time", "day", "date", "hot", "cold", "late", "early", "weather",
        ]
        .iter()
        .any(|w| t.split_whitespace().any(|x| x == *w))
    {
        return false;
    }
    // "Any mail that needs a reply?", "tickets that are overdue": a "that" after a thing names it, it doesn't point.
    let things = [
        "mail",
        "mails",
        "email",
        "emails",
        "message",
        "messages",
        "ticket",
        "tickets",
        "issue",
        "issues",
        "pr",
        "prs",
        "todo",
        "todos",
        "task",
        "tasks",
        "thread",
        "threads",
        "meeting",
        "meetings",
        "app",
        "apps",
        "anything",
        "something",
        "everything",
        "one",
        "ones",
        "stuff",
        "dm",
        "dms",
        "slack",
        "requests",
        "reviews",
        "pings",
        "mentions",
    ];
    let w0: Vec<&str> = t.split_whitespace().collect();
    let relative = [
        "need", "needs", "are", "is", "have", "has", "were", "was", "came", "mention", "mentions",
        "i", "still", "might", "should", "want", "wait", "waiting",
    ];
    let after_a_thing = |p: &[&str]| {
        p[1] == "that"
            && (things.contains(&p[0])
                || (relative.contains(&p[2])
                    && !matches!(
                        p[0],
                        "do" | "did" | "is" | "about" | "to" | "with" | "on" | "for"
                    )))
    };
    let names_it = w0
        .iter()
        .any(|w| matches!(*w, "it" | "this" | "him" | "them" | "he" | "she" | "they"));
    if (w0.windows(3).any(after_a_thing)
        || w0
            .windows(2)
            .any(|p| p[1] == "that" && things.contains(&p[0])))
        && !names_it
    {
        return false;
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    // "What did he say?" after a request about Jazer (real use, 2026-11-29).
    let back = [
        "it", "that", "this", "him", "them", "its", "he", "she", "his", "her", "they", "their",
    ];
    words.iter().take(8).any(|w| back.contains(w))
        || t.contains("that thread")
        || t.contains("that one")
}

/// A reply with no one named ("draft a reply saying I'll check tomorrow", "reply that I'm on it"): to what was just
/// shown (real use, 2026-11-29: it opened a stream of its own that asked "reply to whom?").
pub fn answers_shown(text: &str, people: &[String]) -> bool {
    if subject_of(text, people).is_some() {
        return false;
    }
    let t = bare(text);
    [
        "reply ",
        "draft a reply",
        "write a reply",
        "write back",
        "respond ",
        "answer saying",
        "answer that",
        "tell them ",
        "say that ",
    ]
    .iter()
    .any(|p| t.starts_with(p))
}

// ---- drafts ---------------------------------------------------------------------------------------------------------

fn ordinal(w: &str) -> Option<usize> {
    Some(match w {
        "first" | "1st" | "one" => 1,
        "second" | "2nd" | "two" => 2,
        "third" | "3rd" | "three" => 3,
        "fourth" | "4th" | "four" => 4,
        "fifth" | "5th" | "five" => 5,
        "last" => 0,
        _ => return None,
    })
}

/// A command for the open draft, or `None` when the words are a new request rather than a line of it.
fn draft_cmd(text: &str) -> Option<DraftCmd> {
    let t = flat(text);
    if matches!(
        t.as_str(),
        "read it back"
            | "read it back to me"
            | "read back"
            | "read that back"
            | "what do i have so far"
            | "what have i got"
            | "read me the draft"
            | "read the draft"
            | "show it"
            | "show me the draft"
    ) {
        return Some(DraftCmd::ReadBack);
    }
    if matches!(
        t.as_str(),
        "send it"
            | "done"
            | "thats it"
            | "thats it send it"
            | "send"
            | "send the prompt"
            | "send the draft"
            | "ok send it"
            | "okay send it"
            | "finish"
            | "im done"
            | "done send it"
            | "thats all"
    ) {
        return Some(DraftCmd::Send);
    }
    if matches!(
        t.as_str(),
        "cancel the draft"
            | "scrap it"
            | "scrap the draft"
            | "throw it away"
            | "drop the draft"
            | "forget the draft"
            | "cancel the prompt"
            | "discard it"
            | "discard the draft"
    ) {
        return Some(DraftCmd::Cancel);
    }
    if t.starts_with("write it up")
        || t.starts_with("clean it up")
        || t.starts_with("tidy it up")
        || t.starts_with("make it read well")
        || t.starts_with("polish it")
    {
        return Some(DraftCmd::WriteUp);
    }
    for p in [
        "change the last part to ",
        "change the last bit to ",
        "change the last line to ",
        "change the last sentence to ",
        "change the end to ",
        "make the last part ",
        "replace the last part with ",
        "replace the last bit with ",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            // The new words as said (with their case): after the same number of words.
            let n = p.split_whitespace().count();
            let said: Vec<&str> = text.split_whitespace().skip(n).collect();
            let words = if said.is_empty() {
                rest.to_string()
            } else {
                said.join(" ")
            };
            return Some(DraftCmd::ReplaceLast(words));
        }
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    if matches!(
        words.first(),
        Some(&"drop") | Some(&"remove") | Some(&"delete") | Some(&"cut")
    ) && words.len() <= 5
        && words.iter().any(|w| {
            matches!(
                *w,
                "point" | "part" | "line" | "sentence" | "bit" | "paragraph"
            )
        })
    {
        if let Some(n) = words.iter().find_map(|w| ordinal(w)) {
            return Some(DraftCmd::Drop(n));
        }
    }
    None
}

/// Whether words said while a draft is open are a new request instead of a line of it: they start with her name, a
/// question about something else or a command of the fast path, or join one on ("… and also, what's on my
/// calendar").
fn new_during_draft(text: &str) -> bool {
    let t = flat(text);
    if t.starts_with("katniss")
        || t.starts_with("hey katniss")
        || super::fast::parse(text).is_some()
    {
        return true;
    }
    let questions = [
        "whats on",
        "what is on",
        "what time",
        "whats the time",
        "what did",
        "remind me",
        "set a timer",
        "and also what",
        "also whats",
        "and also whats",
        "quick question",
        "new request",
        "separately",
    ];
    questions
        .iter()
        .any(|q| t.starts_with(q) || t.contains(&format!(" {q}")))
}

// ---- the rules ------------------------------------------------------------------------------------------------------

fn stream_named<'a>(text: &str, s: &'a Scene) -> Option<&'a StreamView> {
    let words = content_words(text);
    let id = best(
        &words,
        s.streams.iter().map(|x| {
            let mut n = x.words.clone();
            n.extend(x.subject.as_deref().map(content_words).unwrap_or_default());
            (x.id, n)
        }),
    )?;
    s.streams.iter().find(|x| x.id == id)
}

/// Where `text` goes.
pub fn route(text: &str, s: &Scene) -> Route {
    let t = flat(text);
    if t.is_empty() {
        return Route::New;
    }
    // 1. The open draft.
    if let Some(d) = &s.draft {
        let floor_fresh = s.floor.as_ref().is_some_and(|f| f.said_secs < 10.0);
        if let Some(cmd) = draft_cmd(text) {
            if !(cmd == DraftCmd::Send && floor_fresh) {
                return Route::Draft { task: d.task, cmd };
            }
        } else if d.added_secs < 15.0 * 60.0
            && !new_during_draft(text)
            && !(floor_fresh && (is_yes(text) || is_no(text)))
        {
            return Route::Draft {
                task: d.task,
                cmd: DraftCmd::Append,
            };
        }
    }
    // 2. The floor.
    // A yes or no for several things together: every waiting preview, or the floor's own previews when only it waits.
    if let Some(yes) = plural_answer(text) {
        if let Some(f) = &s.floor {
            if matches!(f.kind, FloorKind::Preview) || !s.waiting.is_empty() {
                if f.said_secs > s.floor_secs.unwrap_or(FLOOR_SECS) {
                    return Route::AskAgain { item: f.item };
                }
                if s.waiting.is_empty() {
                    return Route::Floor {
                        item: f.item,
                        answer: if yes { Answer::Yes } else { Answer::No },
                    };
                }
                return Route::All { yes };
            }
        } else if !s.waiting.is_empty() {
            return Route::All { yes };
        }
    }
    if (t == "next"
        || t == "next one"
        || t == "whats next"
        || t == "skip"
        || t == "skip it"
        || t == "later")
        && s.floor.is_some()
    {
        return Route::Next;
    }
    if let Some(f) = &s.floor {
        let yes = is_yes(text);
        let no = is_no(text);
        let pick = match &f.kind {
            FloorKind::Question { choices } => choice_of(text, choices),
            _ => None,
        };
        if yes || no || pick.is_some() {
            if f.said_secs > s.floor_secs.unwrap_or(FLOOR_SECS) {
                return Route::AskAgain { item: f.item };
            }
            let answer = match (pick, yes) {
                (Some(n), _) => Answer::Pick(n),
                (None, true) => Answer::Yes,
                _ => Answer::No,
            };
            return Route::Floor {
                item: f.item,
                answer,
            };
        }
        // Words that answer her question: short, not a new request, soon after it.
        if let FloorKind::Question { .. } = f.kind {
            let short = t.split_whitespace().count() <= 8;
            if short
                && f.said_secs <= s.floor_secs.unwrap_or(FLOOR_SECS)
                && !opens_request(text)
                && !is_correction(text)
            {
                return Route::Floor {
                    item: f.item,
                    answer: Answer::Words,
                };
            }
        }
    }
    // Nothing holds the floor: a bare yes or no confirms nothing, even with items waiting on other tabs (D55 (5)).
    if s.floor.is_none() && (is_yes(text) || is_no(text)) && !is_correction(text) {
        return Route::Nothing;
    }
    // What is on screen (A21.6): filter, sort, read, pick a row, with no model.
    if s.card {
        if let Some(r) = card_cmd(text) {
            return r;
        }
    }
    // "send the Jazer one", "the Slack one", "yes, the Robin message": a waiting item (or the floor's) by its title.
    if let Some(r) = pick_by_name(text, s) {
        return r;
    }
    // 3. Stop, drop.
    if matches!(
        t.as_str(),
        "stop"
            | "cancel"
            | "never mind"
            | "nevermind"
            | "stop that"
            | "stop it"
            | "be quiet"
            | "shh"
            | "shush"
            | "quiet"
            | "stop talking"
            | "enough"
            | "forget it"
    ) {
        let stream = s
            .floor
            .as_ref()
            .and_then(|f| f.stream)
            .or_else(|| newest(s).map(|x| x.id));
        return Route::Stop { stream };
    }
    for p in ["stop ", "cancel ", "drop ", "forget ", "never mind "] {
        if let Some(rest) = t.strip_prefix(p) {
            if let Some(x) = stream_named(rest, s) {
                return if p == "stop " {
                    Route::Stop { stream: Some(x.id) }
                } else {
                    Route::Drop { stream: x.id }
                };
            }
        }
    }
    // The host answers these itself (one short spoken list, no model).
    let host = [
        ("what are you doing", "attention_list"),
        ("what are you working on", "attention_list"),
        ("what are you up to", "attention_list"),
        ("whats waiting for me", "attention_list"),
        ("what is waiting for me", "attention_list"),
        ("anything waiting for me", "attention_list"),
        ("what are you watching", "task_list"),
        ("what did i miss", "missed_list"),
        ("did i miss anything", "missed_list"),
        ("anything i missed", "missed_list"),
    ];
    for (q, op) in host {
        if t == q || t.trim_end_matches(" right now") == q || t.trim_end_matches(" now") == q {
            return Route::Host(op);
        }
    }
    // 4. A correction of a request moments ago.
    if is_correction(text) {
        if let Some(x) = s
            .streams
            .iter()
            .filter(|x| x.asked_secs.is_some_and(|a| a <= CORRECTION_SECS))
            .min_by(|a, b| {
                a.asked_secs
                    .partial_cmp(&b.asked_secs)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        {
            return Route::To {
                stream: x.id,
                why: Why::Correction,
            };
        }
    }
    // 5. About X, back to X, it.
    if let Some(x) = about(text) {
        let words = content_words(&x);
        if let Some(id) = best(&words, s.streams.iter().map(|st| (st.id, st.words.clone()))) {
            return Route::To {
                stream: id,
                why: Why::About,
            };
        }
        if let Some(id) = best(
            &words,
            s.tasks.iter().map(|tk| (tk.id, content_words(&tk.subject))),
        ) {
            let task = s.tasks.iter().find(|tk| tk.id == id);
            return match task
                .and_then(|tk| tk.stream)
                .filter(|st| s.streams.iter().any(|x| x.id == *st))
            {
                Some(stream) => Route::To {
                    stream,
                    why: Why::About,
                },
                None => Route::Card { task: id },
            };
        }
    }
    if let Some(h) = s.head.as_ref().filter(|h| h.secs <= IT_SECS) {
        if points_back(text, &s.people) && !is_follow_up_to_answer(text, s) {
            if let Some(st) = h.stream.filter(|st| s.streams.iter().any(|x| x.id == *st)) {
                return Route::To {
                    stream: st,
                    why: Why::It,
                };
            }
            if let Some(task) = h.task {
                return Route::Card { task };
            }
        }
    }
    // A follow-up about the answer just given: first the one on screen, when it has answered.
    if is_follow_up(text) {
        if let Some(v) = s.visible.and_then(|v| s.streams.iter().find(|x| x.id == v)) {
            // Within the follow-up time any follow-up; later, only one that says so by its opening words.
            let a = v.answered_secs.unwrap_or(f64::MAX);
            if (a <= FOLLOW_UP_SECS
                || (is_plain_follow_up(text) && (s.card || a <= FOLLOW_UP_SECS * 4.0)))
                && !new_domain(text, &v.words)
            {
                return Route::To {
                    stream: v.id,
                    why: Why::FollowUp,
                };
            }
        }
        if let Some(x) = s
            .streams
            .iter()
            .filter(|x| x.answered_secs.is_some_and(|a| a <= FOLLOW_UP_SECS))
            .min_by(|a, b| {
                a.answered_secs
                    .partial_cmp(&b.answered_secs)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .filter(|x| !new_domain(text, &x.words))
        {
            return Route::To {
                stream: x.id,
                why: Why::FollowUp,
            };
        }
    }
    Route::New
}

/// A command about the visible card: "only the overdue ones", "sort them by priority", "show all", "read them to me",
/// "the third one".
pub fn card_cmd(text: &str) -> Option<Route> {
    use serde_json::json;
    let t = bare(text);
    for p in [
        "the ones ",
        "only the ",
        "just the ",
        "show only the ",
        "show me only the ",
        "only show the ",
        "filter to the ",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            // "the ones in progress", "the ones that are overdue", "the overdue ones": the words that filter.
            let x = rest
                .trim_start_matches("ones ")
                .trim_start_matches("ones ")
                .trim_start_matches("that are ")
                .trim_start_matches("which are ")
                .trim_start_matches("with ")
                .trim_end_matches(" ones")
                .trim_end_matches(" one")
                .trim_end_matches(" issues")
                .trim_end_matches(" tickets")
                .trim_end_matches(" tasks")
                .trim();
            if !x.is_empty() && x.split_whitespace().count() <= 3 {
                return Some(Route::OnScreen("card_filter", json!({"text": x})));
            }
        }
    }
    for p in [
        "sort them by ",
        "sort it by ",
        "sort by ",
        "order them by ",
        "order by ",
        "sort the table by ",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            let desc = rest.contains("highest first")
                || rest.contains("newest first")
                || rest.ends_with(" desc")
                || rest.contains("descending");
            let col = rest.split_whitespace().next().unwrap_or("");
            if !col.is_empty() {
                return Some(Route::OnScreen(
                    "card_sort",
                    json!({"column": col, "order": if desc { "desc" } else { "asc" }}),
                ));
            }
        }
    }
    if matches!(
        t.as_str(),
        "show all"
            | "show all of them"
            | "clear the filter"
            | "reset the table"
            | "all of them again"
            | "undo the filter"
    ) {
        return Some(Route::OnScreen("card_reset", json!({})));
    }
    if matches!(
        t.as_str(),
        "read them to me"
            | "read them out"
            | "read them"
            | "read it out"
            | "read the list"
            | "read me the list"
    ) {
        return Some(Route::OnScreen("card_read", json!({})));
    }
    if let Some(rest) = t
        .strip_prefix("the ")
        .or_else(|| t.strip_prefix("select the "))
        .or_else(|| t.strip_prefix("pick the "))
    {
        let w = rest.trim_end_matches(" one").trim_end_matches(" row");
        if let Some(n) = ordinal(w).filter(|n| *n > 0) {
            return Some(Route::OnScreen("card_select", json!({"row": n})));
        }
    }
    None
}

/// A command for her console (A21.5): which tab is shown, the overview, hide, pin, size. Its op and parameters.
pub fn console_cmd(text: &str) -> Option<(&'static str, serde_json::Value)> {
    use serde_json::json;
    let t = bare(text);
    match t.as_str() {
        "next tab" | "the next tab" | "next one over" => {
            return Some(("console_show", json!({"step": 1})))
        }
        "previous tab" | "the previous tab" | "last tab" | "back a tab" => {
            return Some(("console_show", json!({"step": -1})))
        }
        "show me everything" | "show everything" | "show me all the tabs" | "overview" => {
            return Some(("console_show", json!({"overview": true})))
        }
        "hide" | "hide it" | "hide the console" | "fold it" | "go away" | "close the console"
        | "close console" | "close the panel" | "close the window" | "close it" | "close her"
        | "dismiss" | "dismiss it" | "minimise it" | "minimize it" | "minimise" | "minimize"
        | "hide this" | "put it away" => return Some(("console_close", json!({}))),
        "bring it back" | "open the console" | "show the console" | "show it again"
        | "open it again" => return Some(("console_open", json!({"focus": false}))),
        "let me type" | "i want to type" => return Some(("console_open", json!({}))),
        "pin it" | "pin the console" | "keep it open" => {
            return Some(("console_pin", json!({"on": true})))
        }
        "unpin it" | "unpin" => return Some(("console_pin", json!({"on": false}))),
        "bigger" | "make it bigger" | "wider" => return Some(("console_size", json!({"step": 1}))),
        "smaller" | "make it smaller" | "narrower" => {
            return Some(("console_size", json!({"step": -1})))
        }
        "close this" | "close this tab" | "close the tab" => {
            return Some(("console_close_tab", json!({})))
        }
        "scroll down" | "page down" | "down" | "further down" | "keep going" | "scroll" => {
            return Some(("console_scroll", json!({"step": 1})))
        }
        "scroll up" | "page up" | "up" | "go back up" => {
            return Some(("console_scroll", json!({"step": -1})))
        }
        "go to the top" | "back to the top" | "scroll to the top" | "top" => {
            return Some(("console_scroll", json!({"to": "top"})))
        }
        "go to the bottom" | "scroll to the bottom" | "bottom" | "the end" => {
            return Some(("console_scroll", json!({"to": "bottom"})))
        }
        "close the other tabs"
        | "close the others"
        | "close all the other tabs"
        | "close every other tab"
        | "close all other tabs"
        | "close the rest" => return Some(("console_close_tab", json!({"others": true}))),
        "close the finished ones"
        | "close everything that s done"
        | "close everything thats done"
        | "close the done ones" => return Some(("console_close_tab", json!({"done": true}))),
        _ => {}
    }
    // "close all tabs except jira", "close everything but the slack one": the one that stays.
    for p in [
        "close all tabs except ",
        "close all the tabs except ",
        "close all tabs but ",
        "close everything except ",
        "close everything but ",
        "close all except ",
        "close all but ",
        "close the tabs except ",
        "close every tab except ",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            let subj = tab_words(rest);
            if !subj.is_empty() {
                return Some(("console_close_tab", json!({"except": subj})));
            }
        }
    }
    // "close the slack tab", "close the jira one": that one.
    if let Some(rest) = t.strip_prefix("close the ") {
        if rest.ends_with(" tab") || rest.ends_with(" one") {
            let subj = tab_words(rest);
            if !subj.is_empty() && !matches!(subj.as_str(), "finished" | "done" | "other" | "last")
            {
                return Some(("console_close_tab", json!({"subject": subj})));
            }
        }
    }
    // The engine takes these over only when a tab matches ("show me my sprint" with no such tab stays a request).
    for p in [
        "show me what happened with the ",
        "show me what happened with ",
        "show me what ",
        "show me the ",
        "show me ",
        "switch back to the ",
        "switch back to my ",
        "switch back to ",
        "flip to the ",
        "jump to the ",
        "take me to the ",
        "take me back to the ",
        "back to the ",
        "back to my ",
        "back to ",
        "go back to the ",
        "go back to ",
        "go to the ",
        "go to ",
        "switch to the ",
        "switch to ",
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            let subj = tab_words(rest);
            if !subj.is_empty() && subj.split_whitespace().count() <= 4 {
                return Some(("console_show", json!({"subject": subj})));
            }
        }
    }
    None
}

/// Two words one letter apart (a letter changed, added or dropped): "nail" and "mail".
fn one_off(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 || a == b {
        return false;
    }
    let (s, l) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    let mut i = 0;
    while i < s.len() && s[i] == l[i] {
        i += 1;
    }
    if s.len() == l.len() {
        s[i + 1..] == l[i + 1..]
    } else {
        s[i..] == l[i + 1..]
    }
}

/// The words that name a tab, without "the", "one", "tab", "task", "thing".
fn tab_words(rest: &str) -> String {
    rest.trim_start_matches("the ")
        .trim_end_matches(" one")
        .trim_end_matches(" tab")
        .trim_end_matches(" task")
        .trim_end_matches(" thing")
        .trim()
        .to_string()
}

/// A stream's words widened by their kind: a tab about "tickets" is the Jira one, a tab about "dms" the Slack one
/// (real use, 2026-11-29: "go back to the jira tab" didn't find the tab titled "Assigned to you").
pub fn kind_words(words: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for d in DOMAINS {
        if words.iter().any(|w| d.contains(&w.as_str())) {
            out.extend(d.iter().map(|w| w.to_string()));
        }
    }
    out
}

/// The tab named by `words` among `tabs` (id, the words that name it, its title): the best match, or the candidates'
/// titles to ask between ("The Jazer one or the Robin one?"), empty when none matches. Never a guess between equals.
pub fn pick_tab(words: &str, tabs: &[(i64, Vec<String>, String)]) -> Result<i64, Vec<String>> {
    let norm_pr = |w: &str| {
        flat(w)
            .replace("pull request", "pr")
            .replace("pull requests", "pr")
    };
    let mut want = content_words(&norm_pr(words));
    if want.is_empty() {
        // "the thread", "the message": words a title has even though they name nothing on their own.
        want = flat(words)
            .split_whitespace()
            .filter(|w| w.len() >= 3 && !matches!(*w, "the" | "one" | "tab"))
            .map(str::to_string)
            .collect();
    }
    let mut scored: Vec<(usize, i64, String)> = tabs
        .iter()
        .map(|(id, names, title)| {
            let mut names = names.clone();
            names.extend(kind_words(&names.clone()));
            names.extend(content_words(title));
            names.extend(flat(title).split_whitespace().map(str::to_string));
            // One word may be the start of the other: "auth" and "authentication", "Robin" and "Robin's"; or one sound
            // off, as the ears mishear it ("the nail tab" for the mail one, real use by voice, 2026-11-29).
            let n = want
                .iter()
                .filter(|w| {
                    names.iter().any(|x| {
                        x == *w
                            || (w.len() >= 4 && x.starts_with(w.as_str()))
                            || (x.len() >= 4 && w.starts_with(x.as_str()))
                            || (w.len() >= 4 && x.len() >= 4 && one_off(w, x))
                    })
                })
                .count();
            (n, *id, title.clone())
        })
        .filter(|x| x.0 > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    match scored.as_slice() {
        [one] => Ok(one.1),
        [a, b, ..] if a.0 > b.0 => Ok(a.1),
        many => Err(many
            .iter()
            .take(3)
            .map(|x| format!("the {} one", x.2))
            .collect()),
    }
}

/// Words that point at rows of a table on screen: "the first one", "the last two", "those", "these", "all of them".
pub fn mentions_rows(text: &str) -> bool {
    let t = format!(" {} ", flat(text));
    [
        " first one",
        " second one",
        " third one",
        " fourth one",
        " fifth one",
        " last one",
        " first two",
        " last two",
        " first three",
        " these ",
        " those ",
        " them ",
        " all of them",
        " the top one",
        " that issue",
        " this issue",
        " that row",
        " this row",
        " the first ",
        " the second ",
        " the third ",
    ]
    .iter()
    .any(|w| t.contains(w))
}

/// The kinds of thing a request is about, by the words that name them.
const DOMAINS: &[&[&str]] = &[
    &["mail", "mails", "email", "emails", "inbox", "gmail"],
    &["slack", "message", "messages", "dm", "dms", "channel"],
    &["jira", "ticket", "tickets", "issue", "issues", "sprint"],
    &["pr", "prs", "pull", "review", "reviews", "ci"],
    &["call", "calls", "meeting", "meetings"],
    &["todo", "todos", "task", "tasks", "reminder"],
    &["commit", "commits", "branch"],
    &["thread", "threads", "agent"],
    &["timer", "timers", "time", "logged"],
    &[
        "battery",
        "memory",
        "cpu",
        "process",
        "processes",
        "app",
        "apps",
    ],
];

/// Whether the words bring in a kind of thing the stream never touched ("any important mail today?" after a question
/// about the sprint is a new request, "anything due tomorrow?" after the day's plate is not; real use, 2026-11-29).
pub fn new_domain(text: &str, stream_words: &[String]) -> bool {
    let words: Vec<String> = flat(text).split_whitespace().map(str::to_string).collect();
    DOMAINS.iter().any(|d| {
        words.iter().any(|w| d.contains(&w.as_str()))
            && !stream_words.iter().any(|w| d.contains(&w.as_str()))
    })
}

/// A follow-up that refers to the answer just given ("and which of those …") is the follow-up rule's, not "it"'s.
fn is_follow_up_to_answer(text: &str, s: &Scene) -> bool {
    is_follow_up(text)
        && s.streams
            .iter()
            .any(|x| x.answered_secs.is_some_and(|a| a <= FOLLOW_UP_SECS))
        && s.head.as_ref().is_some_and(|h| h.stream.is_none())
}

fn newest(s: &Scene) -> Option<&StreamView> {
    s.streams
        .iter()
        .filter(|x| x.asked_secs.is_some())
        .min_by(|a, b| {
            a.asked_secs
                .partial_cmp(&b.asked_secs)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

/// "send the Jazer one", "the Slack one", "confirm the Robin message", "no, not the Jira one".
fn pick_by_name(text: &str, s: &Scene) -> Option<Route> {
    let t = flat(text);
    let words: Vec<&str> = t.split_whitespace().collect();
    let names_one = words.iter().any(|w| {
        matches!(
            *w,
            "one" | "message" | "preview" | "comment" | "prompt" | "reply"
        )
    }) && words.len() <= 7;
    if !names_one {
        return None;
    }
    let lead = [
        "send", "confirm", "yes", "ok", "okay", "the", "go", "do", "no", "not", "cancel",
        "discard", "drop",
    ];
    if !lead.contains(&words[0]) {
        return None;
    }
    let no = matches!(words[0], "no" | "not" | "cancel" | "discard" | "drop");
    let mut items: Vec<(u64, String)> = s
        .waiting
        .iter()
        .map(|w| (w.item, w.title.clone()))
        .collect();
    if let Some(f) = &s.floor {
        items.push((f.item, f.title.clone()));
    }
    let ask: Vec<String> = content_words(text)
        .into_iter()
        .filter(|w| {
            !matches!(
                w.as_str(),
                "one"
                    | "preview"
                    | "confirm"
                    | "go"
                    | "ahead"
                    | "ok"
                    | "okay"
                    | "cancel"
                    | "discard"
                    | "drop"
                    | "reply"
                    | "comment"
            )
        })
        .collect();
    if ask.is_empty() {
        return None;
    }
    let scored: Vec<(usize, u64)> = items
        .iter()
        .map(|(id, title)| (overlap(&ask, &content_words(title)), *id))
        .filter(|(n, _)| *n > 0)
        .collect();
    let top = scored.iter().map(|x| x.0).max()?;
    let hits: Vec<u64> = scored.iter().filter(|x| x.0 == top).map(|x| x.1).collect();
    Some(match hits.as_slice() {
        [one] => Route::Pick {
            item: *one,
            yes: !no,
        },
        many => Route::Which {
            items: many.to_vec(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> Vec<String> {
        vec![
            "Jazer Ross".into(),
            "Robin Meyer".into(),
            "Sasha Kemp".into(),
            "Mitchell Shaw".into(),
        ]
    }

    fn stream(id: i64, request: &str, asked: f64, answered: Option<f64>) -> StreamView {
        StreamView {
            id,
            subject: subject_of(request, &people()).map(|x| x.0),
            words: words_of(request, &people()),
            asked_secs: Some(asked),
            answered_secs: answered,
        }
    }

    #[test]
    fn subjects_and_openers_come_from_the_words() {
        let p = people();
        assert_eq!(
            subject_of("ask the auth thread to add MFA", &p).unwrap().0,
            "the auth thread"
        );
        assert_eq!(
            subject_of("tell Jazer on Slack I'm on it", &p).unwrap().0,
            "Jazer"
        );
        assert_eq!(subject_of("what's TD-74 about?", &p).unwrap().0, "TD-74");
        assert_eq!(
            subject_of("merge PR 412 once CI is green", &p).unwrap().0,
            "PR 412"
        );
        assert!(subject_of("what's on my plate today?", &p).is_none());
        assert_eq!(opener("Jazer"), "About Jazer:");
        assert_eq!(opener("the auth thread"), "The auth thread:");
    }

    #[test]
    fn a_second_request_is_a_new_stream_beside_the_first() {
        let s = Scene {
            streams: vec![stream(1, "ask the auth thread to add MFA", 2.0, None)],
            people: people(),
            ..Default::default()
        };
        assert_eq!(route("tell Jazer on Slack I'm on it", &s), Route::New);
        assert_eq!(
            route("and tell Jazer I'm on it", &s),
            Route::New,
            "a joining word, then a command"
        );
    }

    #[test]
    fn a_correction_goes_to_the_request_it_corrects() {
        let s = Scene {
            streams: vec![
                stream(1, "tell Mikrank the build is ready", 6.0, None),
                stream(2, "what's in my sprint", 30.0, Some(20.0)),
            ],
            people: people(),
            ..Default::default()
        };
        assert_eq!(
            route("no, Sasha", &s),
            Route::To {
                stream: 1,
                why: Why::Correction
            }
        );
        assert_eq!(
            route("I meant staging", &s),
            Route::To {
                stream: 1,
                why: Why::Correction
            }
        );
        let late = Scene {
            streams: vec![stream(
                1,
                "tell Mikrank the build is ready",
                45.0,
                Some(30.0),
            )],
            people: people(),
            ..Default::default()
        };
        assert_eq!(
            route("no, Sasha", &late),
            Route::New,
            "past 20 s it is a new request"
        );
    }

    #[test]
    fn the_floor_takes_a_bare_yes_only_within_a_minute() {
        let mut s = Scene {
            floor: Some(FloorView {
                item: 7,
                stream: Some(2),
                kind: FloorKind::Preview,
                title: "Message to Jazer".into(),
                said_secs: 5.0,
            }),
            waiting: vec![Waiting {
                item: 6,
                title: "Prompt for the auth thread".into(),
            }],
            people: people(),
            ..Default::default()
        };
        assert_eq!(
            route("yes", &s),
            Route::Floor {
                item: 7,
                answer: Answer::Yes
            }
        );
        assert_eq!(
            route("No.", &s),
            Route::Floor {
                item: 7,
                answer: Answer::No
            }
        );
        assert_eq!(
            route("send the auth one", &s),
            Route::Pick { item: 6, yes: true }
        );
        assert_eq!(route("next", &s), Route::Next);
        s.floor.as_mut().unwrap().said_secs = 61.0;
        assert_eq!(route("yes", &s), Route::AskAgain { item: 7 });
    }

    #[test]
    fn a_yes_for_several_things_together_answers_them_all() {
        for t in [
            "yes to both",
            "Yes to all of them.",
            "send both",
            "go ahead with everything",
            "yes, send all of them",
            "approve all",
            "yes to all three",
            "all of them",
        ] {
            assert_eq!(plural_answer(t), Some(true), "{t}");
        }
        for t in [
            "no to both",
            "cancel them all",
            "drop all of them",
            "don't send any of them, cancel all",
        ] {
            assert_eq!(plural_answer(t), Some(false), "{t}");
        }
        for t in [
            "yes to all except the Jira one",
            "send all 13",
            "yes",
            "yes to the first one",
            "show me all the tabs",
            "yes and also tell Jazer",
        ] {
            assert_eq!(plural_answer(t), None, "{t}");
        }
        let s = Scene {
            floor: Some(FloorView {
                item: 7,
                stream: Some(2),
                kind: FloorKind::Preview,
                title: "Message to Jazer".into(),
                said_secs: 5.0,
            }),
            waiting: vec![Waiting {
                item: 6,
                title: "Prompt for the auth thread".into(),
            }],
            people: people(),
            ..Default::default()
        };
        assert_eq!(route("yes to both", &s), Route::All { yes: true });
        assert_eq!(route("cancel them all", &s), Route::All { yes: false });
        let alone = Scene {
            waiting: Vec::new(),
            ..s.clone()
        };
        assert_eq!(
            route("yes to both", &alone),
            Route::Floor {
                item: 7,
                answer: Answer::Yes
            },
            "one thing waits: the same as a yes"
        );
    }

    #[test]
    fn a_draft_takes_its_lines_and_commands_but_not_a_new_request() {
        let s = Scene {
            draft: Some(DraftView {
                task: 3,
                added_secs: 4.0,
            }),
            ..Default::default()
        };
        assert_eq!(
            route("also check the retry counter", &s),
            Route::Draft {
                task: 3,
                cmd: DraftCmd::Append
            }
        );
        assert_eq!(
            route("read it back", &s),
            Route::Draft {
                task: 3,
                cmd: DraftCmd::ReadBack
            }
        );
        assert_eq!(
            route("change the last part to use Redis", &s),
            Route::Draft {
                task: 3,
                cmd: DraftCmd::ReplaceLast("use Redis".into())
            }
        );
        assert_eq!(
            route("drop the second point", &s),
            Route::Draft {
                task: 3,
                cmd: DraftCmd::Drop(2)
            }
        );
        assert_eq!(
            route("send it", &s),
            Route::Draft {
                task: 3,
                cmd: DraftCmd::Send
            }
        );
        assert_eq!(route("and also, what's on my calendar", &s), Route::New);
        assert_eq!(route("set a 25 minute timer for tea", &s), Route::New);
    }

    #[test]
    fn it_after_an_announcement_means_its_subject() {
        let s = Scene {
            streams: vec![stream(
                4,
                "ask the auth thread to add MFA",
                700.0,
                Some(690.0),
            )],
            head: Some(Head {
                subject: "the auth thread".into(),
                stream: Some(4),
                task: Some(9),
                secs: 3.0,
            }),
            people: people(),
            ..Default::default()
        };
        assert_eq!(
            route("make a PR for it", &s),
            Route::To {
                stream: 4,
                why: Why::It
            }
        );
        assert_eq!(
            route("tell Jazer I'm on it", &s),
            Route::New,
            "a subject of its own"
        );
        let gone = Scene {
            streams: vec![],
            ..s.clone()
        };
        assert_eq!(route("make a PR for it", &gone), Route::Card { task: 9 });
        assert_eq!(
            route("about the auth thread, also add tests", &gone),
            Route::New,
            "no task listed"
        );
        let with_task = Scene {
            tasks: vec![TaskView {
                id: 9,
                subject: "the auth thread".into(),
                stream: None,
            }],
            ..gone
        };
        assert_eq!(
            route("about the auth thread, also add tests", &with_task),
            Route::Card { task: 9 }
        );
    }

    /// Spike P2: the eval set's follow-ups, the live sequences and the corrections replayed through the rules. Target
    /// (A18.10): no correction goes to a new stream, no new request goes to a running one. Prints the table
    /// (`cargo test -p katnissd spike_p2 -- --nocapture`).
    #[test]
    fn spike_p2_routing_rules_on_the_corpus() {
        let corpus: serde_json::Value =
            serde_json::from_str(include_str!("../../../../evals/assistant/routing.json")).unwrap();
        let people: Vec<String> = corpus["people"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        let mut by_src: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
        let mut wrong = Vec::new();
        for c in corpus["cases"].as_array().unwrap() {
            let streams: Vec<StreamView> = c["streams"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let req = s[0].as_str().unwrap();
                    StreamView {
                        id: i as i64,
                        subject: subject_of(req, &people).map(|x| x.0),
                        words: words_of(req, &people),
                        asked_secs: s[1].as_f64(),
                        answered_secs: s[2].as_f64(),
                    }
                })
                .collect();
            let floor = c.get("floor").map(|f| FloorView {
                item: 100,
                stream: Some(0),
                kind: match f["kind"].as_str() {
                    Some("question") => FloorKind::Question {
                        choices: f["choices"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|x| x.as_str().unwrap().to_string())
                            .collect(),
                    },
                    _ => FloorKind::Preview,
                },
                title: "the floor".into(),
                said_secs: f["said"].as_f64().unwrap_or(1.0),
            });
            let head = c.get("head").map(|h| Head {
                subject: h["subject"].as_str().unwrap().into(),
                stream: h["stream"].as_i64(),
                task: None,
                secs: h["secs"].as_f64().unwrap(),
            });
            let scene = Scene {
                streams,
                floor,
                head,
                people: people.clone(),
                ..Default::default()
            };
            let said = c["said"].as_str().unwrap();
            let got = match route(said, &scene) {
                Route::New | Route::Card { .. } => "new".to_string(),
                Route::To { stream, .. } => format!("same:{stream}"),
                Route::Floor { .. } | Route::AskAgain { .. } => "floor".into(),
                Route::Draft { .. } => "draft".into(),
                other => format!("{other:?}"),
            };
            let src = c["src"].as_str().unwrap().to_string();
            let e = by_src.entry(src.clone()).or_default();
            e.1 += 1;
            if got == c["expect"].as_str().unwrap() {
                e.0 += 1;
            } else {
                wrong.push(format!(
                    "[{src}] {said:?}: expected {}, got {got}",
                    c["expect"]
                ));
            }
        }
        println!("spike P2: routing rules");
        for (src, (ok, n)) in &by_src {
            println!("  {src:<9} {ok}/{n}");
        }
        for w in &wrong {
            println!("  wrong: {w}");
        }
        let corrections_lost = wrong
            .iter()
            .filter(|w| w.contains("expected \"same") && w.ends_with("got new"))
            .count();
        let joined_running = wrong
            .iter()
            .filter(|w| w.contains("expected \"new\"") && w.contains("got same"))
            .count();
        println!("  corrections sent to a new stream: {corrections_lost}; new requests sent to a running stream: {joined_running}");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
    /// Spike C3 (A21.11): 40 ways of saying "show me X" against five tabs, through the host rules: the right tab ≥ 95 %,
    /// and never a wrong tab silently (an ambiguous one asks).
    #[test]
    fn spike_c3_switching_words_find_the_right_tab() {
        let p = people();
        let tab = |id: i64, req: &str, title: &str| (id, words_of(req, &p), title.to_string());
        let tabs = vec![
            tab(
                1,
                "how many of my Jira tasks are pending?",
                "7 open in this sprint",
            ),
            tab(2, "tell Jazer on Slack I'm on it", "Jazer"),
            tab(3, "ask the auth thread to add MFA", "Auth thread"),
            tab(4, "merge PR 412 once CI is green", "PR 412"),
            tab(5, "check what Robin sent me today", "Robin"),
        ];
        let cases: &[(&str, i64)] = &[
            ("show me the Jira one", 1),
            ("back to the Jira tab", 1),
            ("show me the sprint", 1),
            ("go to the jira tasks", 1),
            ("show me what happened with the Jira task", 1),
            ("switch to the sprint one", 1),
            ("back to the tasks", 1),
            ("show me the open ones tab", 1),
            ("show me the Slack one", 2),
            ("show me what happened with the Slack task", 2),
            ("back to the Jazer one", 2),
            ("go to the Jazer tab", 2),
            ("switch to the slack message", 2),
            ("show me the message to Jazer", 2),
            ("back to the Slack thing", 2),
            ("show me Jazer", 2),
            ("back to the auth thread", 3),
            ("show me the auth one", 3),
            ("go to the MFA one", 3),
            ("show me what happened with the auth thread", 3),
            ("switch to the thread", 3),
            ("show me the MFA task", 3),
            ("back to the authentication thread", 3),
            ("go to the auth tab", 3),
            ("show me the PR one", 4),
            ("back to PR 412", 4),
            ("show me the CI one", 4),
            ("go to the merge one", 4),
            ("show me what happened with PR 412", 4),
            ("switch to the pull request", 4),
            ("show me the 412 tab", 4),
            ("back to the CI task", 4),
            ("show me the Robin one", 5),
            ("back to Robin", 5),
            ("show me what Robin sent", 5),
            ("go to the Robin tab", 5),
            ("show me what happened with the Robin thing", 5),
            ("switch to Robin's", 5),
            ("back to the Robin message", 5),
            ("show me Robin's one", 5),
        ];
        let (mut right, mut wrong, mut asked) = (0, Vec::new(), Vec::new());
        for (said, want) in cases {
            let Some(("console_show", params)) = console_cmd(said) else {
                wrong.push(format!("{said:?}: not a tab command"));
                continue;
            };
            match pick_tab(params["subject"].as_str().unwrap_or(""), &tabs) {
                Ok(id) if id == *want => right += 1,
                Ok(id) => wrong.push(format!("{said:?}: tab {id}, wanted {want}")),
                Err(t) => asked.push(format!("{said:?}: {t:?}")),
            }
        }
        println!(
            "spike C3: {right}/{} right; asked {}; wrong {}",
            cases.len(),
            asked.len(),
            wrong.len()
        );
        for a in &asked {
            println!("  asked: {a}");
        }
        for w in &wrong {
            println!("  wrong: {w}");
        }
        assert!(wrong.is_empty(), "never a wrong tab silently: {wrong:#?}");
        assert!(right * 100 >= cases.len() * 95, "{right}/{}", cases.len());
    }

    #[test]
    fn real_use_round_three_console_words() {
        use serde_json::json;
        // The run-up and the tail don't hide a command.
        assert_eq!(
            console_cmd("ok go back to the jira tab"),
            Some(("console_show", json!({"subject": "jira"})))
        );
        assert_eq!(
            console_cmd("Okay, next tab please"),
            Some(("console_show", json!({"step": 1})))
        );
        for w in [
            "close the console",
            "Close it.",
            "ok close the console",
            "minimise it",
            "dismiss",
        ] {
            assert_eq!(console_cmd(w).map(|x| x.0), Some("console_close"), "{w}");
        }
        assert_eq!(
            console_cmd("close all tabs except jira"),
            Some(("console_close_tab", json!({"except": "jira"})))
        );
        assert_eq!(
            console_cmd("close everything but the slack one"),
            Some(("console_close_tab", json!({"except": "slack"})))
        );
        assert_eq!(
            console_cmd("close the other tabs"),
            Some(("console_close_tab", json!({"others": true})))
        );
        assert_eq!(
            console_cmd("close the mail tab"),
            Some(("console_close_tab", json!({"subject": "mail"})))
        );
        assert_eq!(
            console_cmd("close the finished ones").map(|x| x.1),
            Some(json!({"done": true}))
        );
        // A filter keeps working after "ok".
        assert!(matches!(
            card_cmd("ok just the ones in progress"),
            Some(Route::OnScreen(..))
        ));
    }

    #[test]
    fn a_tab_is_found_by_its_kind() {
        // "Assigned to you" was asked about "jira stuff"; "Anything from slack" by its words; the mail one by "mails".
        let tabs = vec![
            (
                1,
                vec!["jira".to_string(), "assigned".to_string()],
                "Assigned to you".to_string(),
            ),
            (
                2,
                vec!["slack".to_string(), "missed".to_string()],
                "Anything from slack".to_string(),
            ),
            (
                3,
                vec!["mail".to_string(), "reply".to_string()],
                "Mail to answer".to_string(),
            ),
        ];
        assert_eq!(pick_tab("jira", &tabs), Ok(1));
        assert_eq!(pick_tab("tickets", &tabs), Ok(1));
        assert_eq!(pick_tab("dms", &tabs), Ok(2));
        assert_eq!(pick_tab("email", &tabs), Ok(3));
    }

    #[test]
    fn a_that_or_an_it_that_points_at_nothing() {
        assert!(!points_back("do i have any mail that needs a reply?", &[]));
        assert!(!points_back("what time is it", &[]));
        assert!(!points_back("any tickets that are overdue", &[]));
        assert!(points_back("reply to that", &[]));
        assert!(points_back("what did he say", &[]));
        assert!(points_back("add a todo to reply to that by tonight", &[]));
    }

    #[test]
    fn real_use_round_five_words() {
        use serde_json::json;
        assert_eq!(
            console_cmd("ok switch back to the sprint"),
            Some(("console_show", json!({"subject": "sprint"})))
        );
        assert!(!points_back("any slack DMs that need an answer?", &[]));
        assert!(!points_back("anything that needs me", &[]));
        assert!(points_back("what did that say", &[]));
        assert!(answers_shown(
            "draft a reply saying I'll check tomorrow",
            &[]
        ));
        assert!(!answers_shown(
            "reply to Jazer that I'm on it",
            &["Jazer".to_string()]
        ));
        assert!(!is_follow_up("what did I do yesterday?"));
        assert!(is_follow_up("and yesterday?"));
        assert_eq!(
            card_cmd("the ones not started yet"),
            Some(Route::OnScreen(
                "card_filter",
                json!({"text": "not started yet"})
            ))
        );
    }

    #[test]
    fn a_misheard_tab_word_one_sound_off_still_finds_it() {
        let tabs = vec![
            (
                1,
                vec!["jira".to_string()],
                "Show me my Jira tickets".to_string(),
            ),
            (
                2,
                vec!["mail".to_string(), "reply".to_string()],
                "Mail need reply".to_string(),
            ),
        ];
        assert_eq!(pick_tab("nail", &tabs), Ok(2));
        assert_eq!(pick_tab("jura", &tabs), Ok(1));
        assert!(one_off("mail", "nail") && one_off("mail", "mails") && !one_off("mail", "jira"));
    }
}
