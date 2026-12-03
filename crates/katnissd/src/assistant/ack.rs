//! What she says on her own, with no model: the host's first words when a turn has been quiet for a few seconds, and the
//! line for a "no" to a preview (D31). Varied: a no-repeat history per family (the last eight used) and the openings of
//! the last two lines across families, so the same few words never come back in a row (D80). Every line here is also read
//! by `the_model_reads_no_product_names`. (Until D82 this file also chose a topical acknowledgement for each request by
//! the words in it; the director decides what to say and the host's lines never name a result.)

use std::collections::VecDeque;
use std::sync::Mutex;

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

/// What she says when the person says no to a preview (the host's own words, D31: varied like the rest).
pub const NO_REPLY: &[&str] = &[
    "All right, I won't.",
    "Okay, I'll leave it.",
    "Fine, left as it is.",
    "Okay, it stays here.",
    "Alright, dropped.",
    "No problem, I won't.",
];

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

/// The lines the host can say on its own, pre-rendered per voice so they start at once.
pub fn director_lines() -> Vec<String> {
    HOST_FIRST
        .iter()
        .chain(NO_REPLY.iter())
        .map(|s| s.to_string())
        .chain(super::narrate::still())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// She speaks as herself (D47): no line she says on her own names a product or a result.
    #[test]
    fn the_model_reads_no_product_names() {
        let lines = director_lines();
        for l in &lines {
            for name in [
                "Almanac", "almanac", "Trowel", "trowel", "Katniss", "katniss", "Claude", "Qwen",
            ] {
                assert!(!l.contains(name), "{l:?} names {name}");
            }
            let low = l.to_lowercase();
            for result in ["found", "done", "sent", "created", "here is", "i have"] {
                assert!(!low.contains(result), "{l:?} implies a result");
            }
            assert!(!l.contains('!'), "{l:?}");
        }
        assert!(lines.len() > 40, "{}", lines.len());
    }

    #[test]
    fn a_line_does_not_come_back_too_soon() {
        let mut h = History::new();
        let pool: Vec<String> = HOST_FIRST.iter().map(|s| s.to_string()).collect();
        let mut said = Vec::new();
        for i in 0..20u64 {
            said.push(h.pick("host_first", &pool, i * 7919).unwrap());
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
