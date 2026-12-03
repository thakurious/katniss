//! What she says at once, chosen by the situation, with no model (A17.11 part 3; stage 1 of
//! `docs/research/making-katniss-sound-human`). A person doesn't have more phrases than she does: they decide whether
//! to say anything, what to name, and they don't say the same thing twice in a row. So:
//! - **nothing** for the fast path (the answer is the acknowledgement), for an answer to her question, and for a quick
//!   follow-up in the same conversation (the reply opens with a joining word instead);
//! - **topical**, naming the thing heard ("Jazer's messages…", "Your sprint…"), when something can be named;
//! - **a commitment with a rough time** when the request names several places ("Slack and your sprint. A few
//!   seconds.");
//! - **after a "no"** a preface that doesn't sound like agreement ("Okay, then."), and **a retry** of the same request
//!   says so ("Looking again.");
//! - **neutral** otherwise.
//!
//! Each cell has a wide pool (6–12 at first; the neutral ones 40, 2026-12-03, when the human heard the same few) (written by hand, then widened once with lines the real model proposed by verbalized
//! sampling, stage 2; kept only when they follow the rules below) and a no-repeat history per cell (the last five used), plus the openings of the last two
//! acknowledgements across cells. An acknowledgement never implies a result: it names what she will look at, not what
//! she found. Every line here is also read by `the_model_reads_no_product_names`.

use std::collections::VecDeque;
use std::sync::Mutex;

/// What the daemon knows about this request when it chooses.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Situation {
    /// The previous turn of this conversation ended moments ago (a quick run).
    pub follow_up: bool,
    /// This is the person's answer to her question or preview.
    pub answer: bool,
    /// The same request as one made in the last few minutes.
    pub retry: bool,
    /// The person just said no to something.
    pub after_no: bool,
    /// A short, clipped request ("quick", a handful of words).
    pub terse: bool,
}

/// The cell an acknowledgement comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Silent,
    Neutral,
    Topical(Thing),
    Commitment(Vec<Thing>),
    AfterNo,
    Retry,
}

impl Cell {
    pub fn name(&self) -> &'static str {
        match self {
            Cell::Silent => "silent",
            Cell::Neutral => "neutral",
            Cell::Topical(_) => "topical",
            Cell::Commitment(_) => "commitment",
            Cell::AfterNo => "after_no",
            Cell::Retry => "retry",
        }
    }
}

/// Something a request can name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Thing {
    /// A person's Slack messages.
    Messages(String),
    /// A message to a person.
    MessageTo(String),
    Slack,
    Sprint,
    Jira(String),
    Mail,
    Meetings(Option<String>),
    Day,
    Todos,
    Memory,
    PullRequests,
    Time,
    Person(String),
}

impl Thing {
    /// How the thing is said inside a commitment ("Slack and your sprint").
    fn short(&self) -> String {
        match self {
            Thing::Messages(p) => format!("{p}'s messages"),
            Thing::MessageTo(p) => format!("a message for {p}"),
            Thing::Slack => "Slack".into(),
            Thing::Sprint => "your sprint".into(),
            Thing::Jira(k) => k.clone(),
            Thing::Mail => "your mail".into(),
            Thing::Meetings(Some(p)) => format!("your calls with {p}"),
            Thing::Meetings(None) => "your meetings".into(),
            Thing::Day => "your day".into(),
            Thing::Todos => "your todos".into(),
            Thing::Memory => "my notes".into(),
            Thing::PullRequests => "your pull requests".into(),
            Thing::Time => "your time".into(),
            Thing::Person(p) => p.clone(),
        }
    }
}

const NEUTRAL: &[&str] = &[
    "Sure.",
    "One sec.",
    "Let me look.",
    "Okay.",
    "Mm-hm.",
    "Alright.",
    "Give me a second.",
    "Let's see.",
    "On it.",
    "Right, looking.",
    "Leave it with me.",
    "Looking now.",
    "Let me check.",
    "Checking.",
    "Just a second.",
    "Hang on a sec.",
    "Okay, one moment.",
    "Let me have a look.",
    "Right, let me see.",
    "Give me a moment.",
    "Looking into it.",
    "Let me dig in.",
    "Okay, let's take a look.",
    "Sure, one moment.",
    "Coming right up.",
    "Taking a look.",
    "Let me pull that up.",
    "Bear with me.",
    "Right, give me a second.",
    "I'll take a look.",
    "Okay, on it.",
    "Let me see what's going on.",
    "Mm, let me see.",
    "Okay, checking.",
    "Gotcha, one sec.",
    "Yep, looking.",
    "Right, on it.",
    "I'm looking.",
    "Alright, let me see.",
    "Okay, let me look.",
];

/// The host's first words when a turn has been silent for a few seconds (the director's silence line): never a result.
pub const HOST_FIRST: &[&str] = &[
    "On it.",
    "Working on it.",
    "One moment.",
    "Give me a moment.",
    "Looking into it.",
    "Just a second.",
    "Hang on.",
    "Bear with me.",
    "Still looking.",
    "Let me see.",
    "Give me a sec.",
    "Checking on that.",
    "Right, one moment.",
    "Okay, working on it.",
    "Pulling that together.",
    "Let me dig into that.",
    "Hold on a moment.",
    "Okay, on it.",
    "Gathering that now.",
    "Bear with me a moment.",
    "Just a moment.",
    "Okay, let me work on that.",
    "Looking at it now.",
    "Hang tight a moment.",
    "Taking care of it.",
    "Let me get on that.",
    "Sorting that out.",
];

const AFTER_NO: &[&str] = &[
    "Okay, then.",
    "Fine.",
    "Alright.",
    "Right.",
    "Okay.",
    "No problem.",
    "Okay, leaving it.",
    "Fine, I'll leave that alone.",
    "Fair enough.",
    "Understood.",
    "Got it, leaving it.",
    "Okay, skipping that.",
    "All good.",
    "Alright, moving on.",
    "Sure, forget it.",
    "Okay, never mind.",
    "That's fine.",
    "Okay, let it be.",
];

/// What she says when the person says no to a preview (the host's own words, D31: varied like the rest).
pub const NO_REPLY: &[&str] = &[
    "All right, I won't.",
    "Okay, I'll leave it.",
    "Fine, left as it is.",
    "Okay, it stays here.",
    "Alright, dropped.",
    "No problem, I won't.",
];

const RETRY: &[&str] = &[
    "Looking again.",
    "Checking once more.",
    "Let me look again.",
    "Once more.",
    "Rechecking.",
    "Another look.",
    "Taking another look.",
    "Fresh look, one moment.",
    "Same question, so I'll recheck.",
    "Let me run that again.",
    "Trying again.",
    "One more look.",
    "Looking at it again.",
    "Okay, again.",
    "Let me re-check.",
    "Going back over it.",
    "Taking it from the top.",
    "Another try.",
];

/// Topical lines for a thing; `{}` is its name.
fn topical(t: &Thing) -> (&'static [&'static str], Option<String>) {
    match t {
        Thing::Messages(p) => (
            &[
                "{}'s messages…",
                "What {} wrote…",
                "Messages from {}…",
                "Looking at {}'s messages.",
                "{} on Slack…",
                "Checking what {} said.",
                "Pulling up {}'s messages.",
                "Reading through {}'s messages.",
            ],
            Some(p.clone()),
        ),
        Thing::MessageTo(p) => (
            &[
                "A message for {}.",
                "Okay, for {}.",
                "Something for {}, then.",
                "Writing to {}.",
                "For {}. One moment.",
                "{}, okay.",
                "Drafting something for {}.",
                "Putting a message together for {}.",
                "Getting a draft ready for {}.",
            ],
            Some(p.clone()),
        ),
        Thing::Slack => (
            &[
                "Slack…",
                "Checking Slack.",
                "Looking at Slack.",
                "Your Slack…",
                "Let me look at Slack.",
                "Over to Slack.",
            ],
            None,
        ),
        Thing::Sprint => (
            &[
                "Your sprint…",
                "This sprint…",
                "Looking at the sprint.",
                "Checking the board.",
                "Your Jira tickets…",
                "Let me pull up the sprint.",
                "Let's see where the sprint stands.",
                "Pulling up your sprint.",
            ],
            None,
        ),
        Thing::Jira(k) => (
            &[
                "{}…",
                "Looking at {}.",
                "Pulling up {}.",
                "Checking {}.",
                "{}, one moment.",
                "Let me find {}.",
            ],
            Some(k.clone()),
        ),
        Thing::Mail => (
            &[
                "Your inbox…",
                "Your mail…",
                "Checking your mail.",
                "Looking through your inbox.",
                "Mail, one moment.",
                "Let me look at your mail.",
                "Skimming your mail now.",
                "Seeing what's landed in your inbox.",
            ],
            None,
        ),
        Thing::Meetings(Some(p)) => (
            &[
                "Your calls with {}…",
                "Calls with {}…",
                "Looking for calls with {}.",
                "Checking your meetings with {}.",
                "{} and you, on calls…",
                "Let me find those calls.",
            ],
            Some(p.clone()),
        ),
        Thing::Meetings(None) => (
            &[
                "Your meetings…",
                "Your calls…",
                "Looking at your meetings.",
                "Checking your calls.",
                "Meetings, one moment.",
                "Let me look at your calls.",
            ],
            None,
        ),
        Thing::Day => (
            &[
                "Your day…",
                "Let me look at the day.",
                "Checking the Daybook.",
                "Looking back at the day.",
                "The day's notes…",
                "Pulling up the Daybook.",
            ],
            None,
        ),
        Thing::Todos => (
            &[
                "Your todos…",
                "Your list…",
                "Let's see what's open.",
                "Checking your list.",
                "Looking at your todos.",
                "Today's list…",
                "Reading down your list.",
            ],
            None,
        ),
        Thing::Memory => (
            &[
                "Let me think back.",
                "Looking back through my notes.",
                "Checking what we said.",
                "Let me find that.",
                "Going through my notes.",
                "Searching my memory.",
                "Let me see what we decided.",
                "Checking whether I wrote that down.",
                "Digging through my notes.",
            ],
            None,
        ),
        Thing::PullRequests => (
            &[
                "Your pull requests…",
                "Checking the pull requests.",
                "Looking at your PRs.",
                "Let me pull up the PRs.",
                "Your open work…",
                "Pull requests, one moment.",
            ],
            None,
        ),
        Thing::Time => (
            &[
                "Your time…",
                "Checking your hours.",
                "Looking at your time.",
                "Let me add it up.",
                "Your log for today…",
                "Totting it up.",
            ],
            None,
        ),
        Thing::Person(p) => (
            &[
                "{}…",
                "Looking for {}.",
                "About {}…",
                "Let me check on {}.",
                "{}, one moment.",
                "Checking {}.",
            ],
            Some(p.clone()),
        ),
    }
}

/// The commitment when the places include a person or a key (nothing named, so it can be rendered ahead).
const COMMIT_PLAIN: &[&str] = &[
    "That's a few places to look. A few seconds.",
    "A few things to check. Give me a moment.",
    "Several places to look. One moment.",
    "That takes a few searches. Back in a moment.",
    "A couple of places to check. Bear with me.",
    "Let me go through those. A few seconds.",
    "A few places to look. Won't be long.",
    "Several things to check. Hang tight.",
    "Let me check a few places. Back shortly.",
    "That's a handful of lookups. Bear with me.",
    "A few lookups needed. Give me a few seconds.",
    "Quite a few things to check. Just a moment.",
];

/// The commitment for several places: the places named, then a rough time.
const COMMIT_TAIL: &[&str] = &[
    "A few seconds.",
    "Give me a moment.",
    "This takes a few seconds.",
    "One moment.",
    "Bear with me a few seconds.",
    "Back in a moment.",
    "Just a few seconds.",
    "Hold on a few seconds.",
    "Won't be long.",
    "Shouldn't take long.",
    "A moment.",
    "Hang tight.",
    "Give me a few seconds.",
    "Be right back.",
];

/// What the request names, in the order it names them.
pub fn things(text: &str, people: &[String]) -> Vec<Thing> {
    let t = format!(
        " {} ",
        text.to_lowercase().replace(['?', ',', '.', '!'], " ")
    );
    let has = |words: &[&str]| words.iter().any(|w| t.contains(&format!(" {w} ")));
    let mut named: Vec<String> = Vec::new();
    for p in people {
        let Some(first) = p.split_whitespace().next() else {
            continue;
        };
        let f = first.to_lowercase();
        if first.chars().count() >= 3 && t.contains(&format!(" {f} "))
            || t.contains(&format!(" {f}'s "))
        {
            let mut name: String = first.to_string();
            if let Some(c) = name.get(..1) {
                name = c.to_uppercase() + &name[1..];
            }
            if !named.contains(&name) {
                named.push(name);
            }
        }
    }
    let mut out = Vec::new();
    let slack = has(&[
        "slack", "dm", "dms", "messages", "message", "sent", "say", "said", "tell",
    ]);
    let sending = has(&["send", "tell", "message", "dm", "ask", "ping"])
        && !has(&["messages", "did", "what", "sent", "say", "said"]);
    if slack {
        if named.is_empty() {
            out.push(Thing::Slack);
        }
        for p in &named {
            out.push(if sending {
                Thing::MessageTo(p.clone())
            } else {
                Thing::Messages(p.clone())
            });
        }
    }
    if let Some(key) = t.split_whitespace().find(|w| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
        w.contains('-')
            && w.split('-')
                .next()
                .is_some_and(|a| a.chars().all(|c| c.is_ascii_alphabetic()) && !a.is_empty())
            && w.rsplit('-')
                .next()
                .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty())
    }) {
        out.push(Thing::Jira(key.to_uppercase()));
    } else if has(&[
        "jira", "ticket", "tickets", "sprint", "issue", "issues", "story", "board",
    ]) {
        out.push(Thing::Sprint);
    }
    if has(&["mail", "email", "emails", "inbox", "mails"]) {
        out.push(Thing::Mail);
    }
    if has(&["meeting", "meetings", "call", "calls", "standup"]) {
        out.push(Thing::Meetings(named.first().cloned()));
    }
    if has(&["pr", "prs", "pull", "commits", "commit"]) {
        out.push(Thing::PullRequests);
    }
    if has(&["daybook", "yesterday", "did i do", "worked on", "lately"]) && !has(&["task", "todo"])
    {
        out.push(Thing::Day);
    }
    if has(&["decide", "decided", "discussed", "decision", "remember"]) {
        out.push(Thing::Memory);
    }
    if has(&["log", "logged", "hours", "timesheet"]) && !has(&["timer"]) {
        out.push(Thing::Time);
    }
    if has(&["todo", "todos", "task", "tasks", "plate", "due"]) {
        out.push(Thing::Todos);
    }
    if out.is_empty() {
        if let Some(p) = named.first() {
            out.push(Thing::Person(p.clone()));
        }
    }
    out
}

impl Thing {
    /// The narrator's family for the same work (`narrate::work`), and the person it names, if any: a host line about
    /// work the acknowledgement already named would say it twice.
    pub fn family(&self) -> (&'static str, Option<&str>) {
        match self {
            Thing::Messages(p) | Thing::Person(p) => ("slack", Some(p)),
            Thing::MessageTo(p) => ("slack_write", Some(p)),
            Thing::Slack => ("slack", None),
            Thing::Sprint | Thing::Jira(_) => ("jira", None),
            Thing::Mail => ("mail", None),
            Thing::Meetings(_) => ("meetings", None),
            Thing::Day => ("day", None),
            Thing::Todos => ("todos", None),
            Thing::Memory => ("memory", None),
            Thing::PullRequests => ("code", None),
            Thing::Time => ("time", None),
        }
    }
}

impl Cell {
    /// What the acknowledgement named aloud (nothing for a plain commitment: it names no place).
    pub fn named(&self) -> Vec<Thing> {
        match self {
            Cell::Topical(t) => vec![t.clone()],
            Cell::Commitment(ts) => {
                if variants(self)
                    .iter()
                    .any(|l| COMMIT_PLAIN.contains(&l.as_str()))
                {
                    Vec::new()
                } else {
                    ts.clone()
                }
            }
            _ => Vec::new(),
        }
    }
}

/// The cell for a request in a situation.
pub fn cell(text: &str, people: &[String], s: &Situation) -> Cell {
    if s.answer || s.follow_up {
        return Cell::Silent;
    }
    if s.retry {
        return Cell::Retry;
    }
    if s.after_no {
        return Cell::AfterNo;
    }
    let mut ts = things(text, people);
    if ts.len() >= 2 {
        ts.truncate(3);
        return Cell::Commitment(ts);
    }
    match ts.pop() {
        Some(t) if !s.terse || matches!(t, Thing::MessageTo(_) | Thing::Jira(_)) => {
            Cell::Topical(t)
        }
        _ => Cell::Neutral,
    }
}

/// Every line a cell could say (for pre-rendering and the no-product-names test).
pub fn variants(c: &Cell) -> Vec<String> {
    match c {
        Cell::Silent => Vec::new(),
        Cell::Neutral => NEUTRAL.iter().map(|s| s.to_string()).collect(),
        Cell::AfterNo => AFTER_NO.iter().map(|s| s.to_string()).collect(),
        Cell::Retry => RETRY.iter().map(|s| s.to_string()).collect(),
        Cell::Topical(t) => {
            let (pool, name) = topical(t);
            pool.iter()
                .map(|p| match &name {
                    Some(n) => p.replace("{}", n),
                    None => p.to_string(),
                })
                .collect()
        }
        Cell::Commitment(ts)
            if ts.iter().any(|t| {
                matches!(
                    t,
                    Thing::Messages(_)
                        | Thing::MessageTo(_)
                        | Thing::Jira(_)
                        | Thing::Person(_)
                        | Thing::Meetings(Some(_))
                )
            }) =>
        {
            // Names make too many combinations to render ahead: a commitment that names nobody, said at once; the
            // host's lines name the work as it runs.
            COMMIT_PLAIN.iter().map(|s| s.to_string()).collect()
        }
        Cell::Commitment(ts) => {
            let names: Vec<String> = ts.iter().map(Thing::short).collect();
            let places = match names.len() {
                0 => String::new(),
                1 => names[0].clone(),
                n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
            };
            let mut places = places;
            if let Some(c) = places.get(..1) {
                places = c.to_uppercase() + &places[1..];
            }
            COMMIT_TAIL
                .iter()
                .map(|tail| format!("{places}. {tail}"))
                .collect()
        }
    }
}

/// The lines that can be said without knowing the request: pre-rendered per voice so they start at once.
pub fn fixed_lines() -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for pool in [NEUTRAL, AFTER_NO, RETRY, COMMIT_PLAIN, HOST_FIRST] {
        v.extend(pool.iter().map(|s| s.to_string()));
    }
    for t in [
        Thing::Slack,
        Thing::Sprint,
        Thing::Mail,
        Thing::Meetings(None),
        Thing::Day,
        Thing::Todos,
        Thing::Memory,
        Thing::PullRequests,
        Thing::Time,
    ] {
        v.extend(variants(&Cell::Topical(t)));
    }
    v
}

/// The lines naming a person, for pre-rendering the people she knows best.
pub fn person_lines(first: &str) -> Vec<String> {
    let mut v = variants(&Cell::Topical(Thing::Messages(first.to_string())));
    v.extend(variants(&Cell::Topical(Thing::MessageTo(
        first.to_string(),
    ))));
    v
}

/// What was said lately, per cell, so a line doesn't come back too soon.
pub struct History {
    per_cell: Vec<(&'static str, VecDeque<String>)>,
    openings: VecDeque<String>,
}

const PER_CELL: usize = 8;

impl History {
    pub const fn new() -> Self {
        Self {
            per_cell: Vec::new(),
            openings: VecDeque::new(),
        }
    }

    fn cell_mut(&mut self, cell: &'static str) -> &mut VecDeque<String> {
        if let Some(i) = self.per_cell.iter().position(|(c, _)| *c == cell) {
            return &mut self.per_cell[i].1;
        }
        self.per_cell.push((cell, VecDeque::new()));
        &mut self.per_cell.last_mut().expect("just pushed").1
    }

    /// Notes a line said in a cell (also used to seed the history from the journal).
    pub fn note(&mut self, cell: &'static str, line: &str) {
        let q = self.cell_mut(cell);
        q.push_back(line.to_string());
        while q.len() > PER_CELL {
            q.pop_front();
        }
        self.openings.push_back(super::stats::opening(line));
        while self.openings.len() > 2 {
            self.openings.pop_front();
        }
    }

    /// The lines of `pool` not said lately in `cell` and not opening like the last two lines.
    pub fn fresh(&mut self, cell: &'static str, pool: &[String]) -> Vec<String> {
        let recent = self.cell_mut(cell).clone();
        pool.iter()
            .filter(|l| !recent.contains(l) && !self.openings.contains(&super::stats::opening(l)))
            .cloned()
            .collect()
    }

    /// One of `pool` not said lately in `cell` and not opening like the last two lines; `roll` picks among them.
    pub fn pick(&mut self, cell: &'static str, pool: &[String], roll: u64) -> Option<String> {
        if pool.is_empty() {
            return None;
        }
        let recent = self.cell_mut(cell).clone();
        let fresh: Vec<&String> = pool
            .iter()
            .filter(|l| !recent.contains(l) && !self.openings.contains(&super::stats::opening(l)))
            .collect();
        let choices: Vec<&String> = if fresh.is_empty() {
            // Everything was said lately: the oldest-said one that isn't the last line.
            let last = recent.back();
            pool.iter().filter(|l| Some(*l) != last).collect()
        } else {
            fresh
        };
        let line = choices
            .get((roll % choices.len().max(1) as u64) as usize)?
            .to_string();
        self.note(cell, &line);
        Some(line)
    }
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

/// The daemon's history (all conversations share it: the person hears all of them).
pub static HISTORY: Mutex<History> = Mutex::new(History::new());

/// A small random number (no new dependency: a xorshift seeded from the clock and a counter).
pub fn roll() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static STATE: AtomicU64 = AtomicU64::new(0);
    let mut x = STATE.load(Ordering::Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64)
            | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    STATE.store(x, Ordering::Relaxed);
    x
}

/// The acknowledgement for this request and situation: the cell, and the line (none for a silent cell).
pub fn choose(
    text: &str,
    people: &[String],
    s: &Situation,
    h: &mut History,
    roll: u64,
) -> (Cell, Option<String>) {
    let c = cell(text, people, s);
    let pool = variants(&c);
    let line = h.pick(c.name(), &pool, roll);
    (c, line)
}

/// Every line the daemon could say on its own (for the no-product-names test), with sample names filled in.
#[cfg(test)]
pub fn all_lines() -> Vec<String> {
    let mut v = fixed_lines();
    v.extend(NO_REPLY.iter().map(|s| s.to_string()));
    v.extend(person_lines("Robin"));
    for t in [
        Thing::Jira("AD-1".into()),
        Thing::Meetings(Some("Asha".into())),
        Thing::Person("Asha".into()),
    ] {
        v.extend(variants(&Cell::Topical(t)));
    }
    v.extend(variants(&Cell::Commitment(vec![
        Thing::Slack,
        Thing::Mail,
        Thing::Sprint,
    ])));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// She speaks as herself (D47): no line she says on her own names a product (the twin of the MCP crate's
    /// `the_model_reads_no_product_names`, over the daemon's own pools).
    #[test]
    fn the_model_reads_no_product_names() {
        let mut lines = all_lines();
        lines.extend(super::super::narrate::all_lines());
        for l in &lines {
            for name in [
                "Almanac", "almanac", "Trowel", "trowel", "Katniss", "katniss", "Claude", "Qwen",
            ] {
                assert!(!l.contains(name), "{l:?} names {name}");
            }
        }
        assert!(lines.len() > 150, "{}", lines.len());
    }

    fn people() -> Vec<String> {
        vec![
            "Jazer Ross".to_string(),
            "Robin Stone".to_string(),
            "sasha bishop".into(),
        ]
    }

    #[test]
    fn she_names_what_she_will_look_at_and_says_nothing_when_nothing_is_needed() {
        let p = people();
        let s = Situation::default();
        assert_eq!(
            cell("did Robin send me anything on Slack today", &p, &s),
            Cell::Topical(Thing::Messages("Robin".into()))
        );
        assert_eq!(
            cell(
                "send a message to Jazer on Slack with today's Daybook",
                &p,
                &s
            ),
            Cell::Commitment(vec![Thing::MessageTo("Jazer".into()), Thing::Day])
        );
        assert_eq!(
            cell("what's TD-74 about?", &p, &s),
            Cell::Topical(Thing::Jira("TD-74".into()))
        );
        assert_eq!(
            cell("what's in my sprint?", &p, &s),
            Cell::Topical(Thing::Sprint)
        );
        assert_eq!(
            cell("which calls did I have with Sasha?", &p, &s),
            Cell::Topical(Thing::Meetings(Some("Sasha".into())))
        );
        assert_eq!(
            cell(
                "check what Robin sent me on Slack today and what's left in my sprint",
                &p,
                &s
            ),
            Cell::Commitment(vec![Thing::Messages("Robin".into()), Thing::Sprint])
        );
        assert_eq!(cell("is anything stuck", &p, &s), Cell::Neutral);
        for quiet in [
            Situation {
                follow_up: true,
                ..Situation::default()
            },
            Situation {
                answer: true,
                ..Situation::default()
            },
        ] {
            assert_eq!(cell("what's in my sprint?", &p, &quiet), Cell::Silent);
        }
        assert_eq!(
            cell(
                "what's in my sprint?",
                &p,
                &Situation {
                    retry: true,
                    ..s.clone()
                }
            ),
            Cell::Retry
        );
        assert_eq!(
            cell(
                "what's in my sprint?",
                &p,
                &Situation {
                    after_no: true,
                    ..s.clone()
                }
            ),
            Cell::AfterNo
        );
        let c = variants(&Cell::Commitment(vec![Thing::Mail, Thing::Sprint]));
        assert!(c[0].starts_with("Your mail and your sprint."), "{c:?}");
        let named = variants(&Cell::Commitment(vec![
            Thing::Messages("Robin".into()),
            Thing::Sprint,
        ]));
        assert!(
            named.iter().all(|l| !l.contains("Robin")),
            "names aren't rendered ahead: {named:?}"
        );
    }

    #[test]
    fn every_cell_has_six_to_twelve_lines_and_none_implies_a_result() {
        let mut cells = vec![Cell::Neutral, Cell::AfterNo, Cell::Retry];
        for t in [
            Thing::Messages("Robin".into()),
            Thing::MessageTo("Robin".into()),
            Thing::Slack,
            Thing::Sprint,
            Thing::Jira("AD-1".into()),
            Thing::Mail,
            Thing::Meetings(None),
            Thing::Meetings(Some("Asha".into())),
            Thing::Day,
            Thing::Todos,
            Thing::Memory,
            Thing::PullRequests,
            Thing::Time,
            Thing::Person("Asha".into()),
        ] {
            cells.push(Cell::Topical(t));
        }
        cells.push(Cell::Commitment(vec![Thing::Slack, Thing::Mail]));
        for c in &cells {
            let v = variants(c);
            assert!((6..=40).contains(&v.len()), "{c:?}: {}", v.len());
            for l in &v {
                let low = l.to_lowercase();
                for result in [
                    "found",
                    "done",
                    "sent",
                    "nothing",
                    "there are",
                    "you have",
                    "no ",
                    "none",
                ] {
                    assert!(
                        !low.contains(result) || low.starts_with("no problem"),
                        "{l:?} implies a result"
                    );
                }
                assert!(!l.contains('!'), "{l:?}");
            }
        }
    }

    #[test]
    fn a_line_does_not_come_back_too_soon() {
        let mut h = History::new();
        let pool = variants(&Cell::Neutral);
        let mut said = Vec::new();
        for i in 0..20u64 {
            said.push(h.pick("neutral", &pool, i * 7919).unwrap());
        }
        for (i, l) in said.iter().enumerate() {
            let before = &said[i.saturating_sub(PER_CELL)..i];
            assert!(
                !before.contains(l),
                "{l:?} repeated within {PER_CELL}: {said:?}"
            );
            if i > 0 {
                assert_ne!(
                    super::super::stats::opening(l),
                    super::super::stats::opening(&said[i - 1])
                );
            }
        }
    }
}
