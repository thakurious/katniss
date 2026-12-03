//! One floor (PLAN A18.4, D51 (3)): everything that waits for the person (her question, a preview, an offer after an
//! announcement, an armed action to confirm) is an item here, and exactly one holds the floor: the one on the Island and
//! the last one said. A bare yes, no or pick applies only to it, only within 60 s of it being said (the orchestrator's
//! rule, `orchestra::FLOOR_SECS`), and only if nothing else took the floor since (taking the floor is being said). The
//! others wait, counted on the Island ("1 more waiting"); "next" moves the floor, a title picks one ("the Jazer one").
//!
//! The attention queue (A18.2) is this list plus the tasks' unheard news (`announce`): the announcer offers the oldest
//! waiting item when the floor is free.

use std::sync::Mutex;
use std::time::Instant;

use super::orchestra::{FloorKind, FloorView, Waiting};

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Question {
        choices: Vec<String>,
    },
    Preview,
    /// After an announcement: yes starts the offered next step in a stream (`ask`), or runs an armed action whose
    /// subject changed since the person's yes (`run`).
    Offer {
        task: i64,
        run: bool,
    },
    /// A change one of Claude's other tools wants to make (D81): her turn waits for the yes, which answers `outside::answer`.
    Gate {
        gate: u64,
    },
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: u64,
    pub stream: Option<i64>,
    pub kind: Kind,
    pub title: String,
    /// The words said for it (what an offer asks), said again when a yes comes too late.
    pub ask: String,
    pub said_at: Option<Instant>,
}

#[derive(Default)]
struct State {
    items: Vec<Item>,
    holder: Option<u64>,
    next: u64,
}

static FLOOR: Mutex<State> = Mutex::new(State {
    items: Vec::new(),
    holder: None,
    next: 0,
});

fn lock() -> std::sync::MutexGuard<'static, State> {
    FLOOR.lock().unwrap_or_else(|e| e.into_inner())
}

/// Puts what a stream waits for on the floor (it replaces what that stream waited for before: a stream waits for one
/// thing at a time). It takes the floor now: it is the newest thing said. Returns its id.
pub fn put(stream: Option<i64>, kind: Kind, title: &str, ask: &str) -> u64 {
    let mut s = lock();
    if let Some(st) = stream {
        s.items.retain(|i| {
            i.stream != Some(st) || matches!(i.kind, Kind::Offer { .. } | Kind::Gate { .. })
        });
    }
    s.next += 1;
    let id = s.next;
    s.items.push(Item {
        id,
        stream,
        kind,
        title: title.to_string(),
        ask: ask.to_string(),
        said_at: Some(Instant::now()),
    });
    s.holder = Some(id);
    id
}

/// Its line was heard (or said again): it holds the floor from now.
pub fn said(id: u64) {
    let mut s = lock();
    if let Some(i) = s.items.iter_mut().find(|i| i.id == id) {
        i.said_at = Some(Instant::now());
        s.holder = Some(id);
    }
}

/// Its line was heard again: the clock starts again, if it still holds the floor.
pub fn refresh(id: u64) {
    let mut s = lock();
    if s.holder == Some(id) {
        if let Some(i) = s.items.iter_mut().find(|i| i.id == id) {
            i.said_at = Some(Instant::now());
        }
    }
}

/// A stream's question or preview line was heard: its item's clock starts again.
pub fn heard(stream: i64) {
    let mut s = lock();
    let id = s
        .items
        .iter()
        .rev()
        .find(|i| i.stream == Some(stream) && !matches!(i.kind, Kind::Offer { .. }))
        .map(|i| i.id);
    if let Some(id) = id {
        if s.holder == Some(id) {
            if let Some(i) = s.items.iter_mut().find(|i| i.id == id) {
                i.said_at = Some(Instant::now());
            }
        }
    }
}

/// Nothing holds the floor (the visible tab has nothing waiting, A21.5): every item waits, none answers a bare yes.
pub fn release() {
    lock().holder = None;
}

pub fn get(id: u64) -> Option<Item> {
    lock().items.iter().find(|i| i.id == id).cloned()
}

pub fn holder() -> Option<Item> {
    let s = lock();
    let h = s.holder?;
    s.items.iter().find(|i| i.id == h).cloned()
}

/// Everything waiting that doesn't hold the floor, oldest first.
pub fn waiting() -> Vec<Item> {
    let s = lock();
    s.items
        .iter()
        .filter(|i| Some(i.id) != s.holder)
        .cloned()
        .collect()
}

#[cfg(test)]
pub fn count() -> usize {
    lock().items.len()
}

/// Takes an item off (answered, discarded); the floor is free when it held it.
pub fn remove(id: u64) -> Option<Item> {
    let mut s = lock();
    let i = s.items.iter().position(|x| x.id == id)?;
    if s.holder == Some(id) {
        s.holder = None;
    }
    Some(s.items.remove(i))
}

/// Takes off what a stream waits for (it ended, was answered, made a new one).
pub fn remove_stream(stream: i64) {
    let mut s = lock();
    let gone: Vec<u64> = s
        .items
        .iter()
        .filter(|i| {
            i.stream == Some(stream) && !matches!(i.kind, Kind::Offer { .. } | Kind::Gate { .. })
        })
        .map(|i| i.id)
        .collect();
    s.items.retain(|i| !gone.contains(&i.id));
    if s.holder.is_some_and(|h| gone.contains(&h)) {
        s.holder = None;
    }
}

/// A turn moved into its topic (the director, A22.6): what it waits for moves with it.
pub fn move_stream(from: i64, to: i64) {
    let mut s = lock();
    for i in s.items.iter_mut() {
        if i.stream == Some(from) {
            i.stream = Some(to);
        }
    }
}

/// What a stream waits for, if anything.
pub fn of_stream(stream: i64) -> Option<Item> {
    lock()
        .items
        .iter()
        .rev()
        .find(|i| i.stream == Some(stream) && !matches!(i.kind, Kind::Offer { .. }))
        .cloned()
}

/// "next": the floor goes to the oldest waiting item (the one before it waits again). The new holder, to be said.
pub fn next() -> Option<Item> {
    let mut s = lock();
    let h = s.holder;
    let n = s.items.iter().find(|i| Some(i.id) != h)?.clone();
    // The one that held it goes to the back of the line.
    if let Some(h) = h {
        if let Some(pos) = s.items.iter().position(|i| i.id == h) {
            let x = s.items.remove(pos);
            s.items.push(x);
        }
    }
    s.holder = Some(n.id);
    if let Some(i) = s.items.iter_mut().find(|i| i.id == n.id) {
        i.said_at = Some(Instant::now());
    }
    Some(n)
}

/// The oldest item waiting while the floor is free: the announcer offers it.
pub fn free_head() -> Option<Item> {
    let s = lock();
    if s.holder.is_some() {
        return None;
    }
    s.items.first().cloned()
}

/// The orchestrator's view.
pub fn view() -> (Option<FloorView>, Vec<Waiting>) {
    let s = lock();
    let floor = s
        .holder
        .and_then(|h| s.items.iter().find(|i| i.id == h))
        .map(|i| FloorView {
            item: i.id,
            stream: i.stream,
            kind: match &i.kind {
                Kind::Question { choices } => FloorKind::Question {
                    choices: choices.clone(),
                },
                Kind::Preview | Kind::Gate { .. } => FloorKind::Preview,
                Kind::Offer { .. } => FloorKind::Offer,
            },
            title: i.title.clone(),
            said_secs: i.said_at.map_or(f64::MAX, |t| t.elapsed().as_secs_f64()),
        });
    let waiting = s
        .items
        .iter()
        .filter(|i| Some(i.id) != s.holder)
        .map(|i| Waiting {
            item: i.id,
            title: i.title.clone(),
        })
        .collect();
    (floor, waiting)
}

#[cfg(test)]
pub fn clear() {
    let mut s = lock();
    s.items.clear();
    s.holder = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floor_is_the_last_said_and_the_others_wait() {
        clear();
        let a = put(
            Some(1),
            Kind::Preview,
            "Prompt for the auth thread",
            "Send it?",
        );
        assert_eq!(holder().unwrap().id, a);
        let b = put(Some(2), Kind::Preview, "Message to Jazer", "Send it?");
        assert_eq!(holder().unwrap().id, b, "the newest said holds it");
        assert_eq!(waiting().iter().map(|i| i.id).collect::<Vec<_>>(), vec![a]);
        // A stream's new preview replaces its old one.
        let b2 = put(
            Some(2),
            Kind::Preview,
            "Message to Jazer (edited)",
            "Send it?",
        );
        assert_eq!(count(), 2);
        assert_eq!(holder().unwrap().id, b2);
        // Answered: the floor is free, the other is offered next.
        remove(b2);
        assert!(holder().is_none());
        assert_eq!(free_head().unwrap().id, a);
        said(a);
        assert_eq!(holder().unwrap().id, a);
        let c = put(
            Some(3),
            Kind::Question {
                choices: vec!["Redis".into()],
            },
            "Which store?",
            "Redis or Postgres?",
        );
        assert_eq!(next().unwrap().id, a, "next goes to the oldest waiting");
        assert_eq!(waiting().last().unwrap().id, c);
        remove_stream(1);
        assert!(holder().is_none());
        clear();
    }
}
