//! The working set (PLAN A18.2): the shared "it". The last 12 things mentioned or announced in any stream (a thread, a
//! PR, a person, a Jira issue, a Slack message), newest first, with when and why. Every stream gets it up front, and
//! the orchestrator reads its head for "it", "that thread", "make a PR for it" right after an announcement.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

use super::orchestra::Head;

const KEEP: usize = 12;

#[derive(Debug, Clone)]
pub struct Entry {
    pub subject: String,
    pub stream: Option<i64>,
    pub task: Option<i64>,
    pub why: String,
    pub at: Instant,
}

static SET: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());

fn lock() -> std::sync::MutexGuard<'static, VecDeque<Entry>> {
    SET.lock().unwrap_or_else(|e| e.into_inner())
}

/// `subject` was just mentioned (asked about, announced): it moves to the front.
pub fn note(subject: &str, stream: Option<i64>, task: Option<i64>, why: &str) {
    if subject.trim().is_empty() {
        return;
    }
    let mut s = lock();
    let key = subject.to_lowercase();
    let old = s.iter().position(|e| e.subject.to_lowercase() == key);
    let (stream, task) = match old.map(|i| s.remove(i)) {
        Some(Some(e)) => (stream.or(e.stream), task.or(e.task)),
        _ => (stream, task),
    };
    s.push_front(Entry {
        subject: subject.to_string(),
        stream,
        task,
        why: why.to_string(),
        at: Instant::now(),
    });
    s.truncate(KEEP);
}

pub fn head() -> Option<Head> {
    lock().front().map(|e| Head {
        subject: e.subject.clone(),
        stream: e.stream,
        task: e.task,
        secs: e.at.elapsed().as_secs_f64(),
    })
}

/// A stream ended: what it named stays, without the stream.
pub fn forget_stream(stream: i64) {
    for e in lock().iter_mut() {
        if e.stream == Some(stream) {
            e.stream = None;
        }
    }
}

/// The lines every stream reads up front: "the auth thread (announced: done, 2 min ago); Jazer (asked about, …)".
pub fn text() -> String {
    let s = lock();
    if s.is_empty() {
        return String::new();
    }
    let items: Vec<String> = s
        .iter()
        .map(|e| {
            let secs = e.at.elapsed().as_secs();
            let ago = if secs < 90 {
                "just now".to_string()
            } else {
                format!("{} min ago", secs / 60)
            };
            format!("{} ({}, {ago})", e.subject, e.why)
        })
        .collect();
    format!(
        "Mentioned lately, newest first (\"it\" usually means the first): {}.\n",
        items.join("; ")
    )
}

#[cfg(test)]
pub fn clear() {
    lock().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_mention_is_it_and_twelve_are_kept() {
        clear();
        note("Jazer", Some(2), None, "a Slack message");
        note("the auth thread", Some(1), Some(9), "announced: done");
        assert_eq!(head().unwrap().subject, "the auth thread");
        note("jazer", None, None, "asked about");
        let h = head().unwrap();
        assert_eq!(
            (h.subject.as_str(), h.stream),
            ("jazer", Some(2)),
            "moves up, keeps its stream"
        );
        for i in 0..20 {
            note(&format!("thing {i}"), None, None, "x");
        }
        assert_eq!(lock().len(), KEEP);
        assert!(text().starts_with("Mentioned lately"));
        clear();
    }
}
