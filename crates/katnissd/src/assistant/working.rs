//! The working set (PLAN A18.2): the shared "it". The last 12 things mentioned or announced in any stream (a thread, a
//! PR, a person, a Jira issue, a Slack message), newest first, with when and why. Every stream gets it up front, and
//! the orchestrator reads its head for "it", "that thread", "make a PR for it" right after an announcement.

use std::collections::VecDeque;
use std::sync::Mutex;

const KEEP: usize = 12;

#[derive(Debug, Clone)]
pub struct Entry {
    pub subject: String,
    pub stream: Option<i64>,
    pub task: Option<i64>,
}

static SET: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());

fn lock() -> std::sync::MutexGuard<'static, VecDeque<Entry>> {
    SET.lock().unwrap_or_else(|e| e.into_inner())
}

/// `subject` was just mentioned (asked about, announced): it moves to the front.
pub fn note(subject: &str, stream: Option<i64>, task: Option<i64>, _why: &str) {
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
    });
    s.truncate(KEEP);
}

/// A stream ended: what it named stays, without the stream.
pub fn forget_stream(stream: i64) {
    for e in lock().iter_mut() {
        if e.stream == Some(stream) {
            e.stream = None;
        }
    }
}
