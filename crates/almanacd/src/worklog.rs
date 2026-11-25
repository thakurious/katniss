//! Keeps a running timer honest (D22): it stops, at the last input, when the keyboard and pointer have been still
//! for `worklog.idle_stop_minutes` and no call is being recorded, and when the laptop goes to sleep. The person
//! hears about it once when they are back (`time_running` hands the notice out a single time).

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use almanac_core::worklog as core;
use serde_json::{json, Value};

use crate::state::{now, Daemon, SysEvent};

/// What the person is told about the stop they didn't click, once, when they are active again.
fn pending() -> &'static Mutex<Option<Value>> {
    static P: OnceLock<Mutex<Option<Value>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(None))
}

/// The notice waiting for the person, if there is one (taken: it is handed out once).
pub fn take_notice() -> Option<Value> {
    pending().lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// When a running timer should have ended because of idleness, or `None` to keep it running.
/// `idle_for`: seconds without input (None: not idle or unknown); a call being recorded keeps it running.
pub fn idle_stop_at(
    now: i64,
    idle_for: Option<i64>,
    limit_minutes: u32,
    recording: bool,
) -> Option<i64> {
    let limit = i64::from(limit_minutes) * 60;
    // The compositor says idle after its own threshold; `idle_for` counts from the start of the stretch.
    (limit > 0 && !recording && idle_for.is_some_and(|s| s >= limit))
        .then(|| now - idle_for.unwrap_or(0))
}

fn stopped(d: &Daemon, why: &str, at: i64) {
    let conn = d.db();
    match core::stop(&conn, at, None, Some(why), now()) {
        Ok(Some(e)) => {
            let todo: String = conn
                .query_row("SELECT text FROM todos WHERE id=?1", [e.todo_id], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            let what = if why == "sleep" {
                "when the laptop went to sleep"
            } else {
                "because you were away"
            };
            eprintln!(
                "almanacd: timer stopped {what}: {} of {todo:?}",
                core::short(e.seconds)
            );
            *pending().lock().unwrap_or_else(|x| x.into_inner()) = Some(json!({
                "text": format!("Timer stopped {what}"), "seconds": e.seconds, "todo": e.todo_id,
                "todo_text": todo, "entry": e.id, "at": now()
            }));
        }
        Ok(None) => {}
        Err(e) => eprintln!("almanacd: couldn't stop the timer: {e}"),
    }
}

/// One look: stop the timer if the person has been away long enough.
pub fn tick(d: &Daemon) {
    let limit = d.config.worklog.idle_stop_minutes;
    if limit == 0 {
        return;
    }
    let t = now();
    let idle_for = d.idle().idle_for(t);
    let recording = crate::capture::get().recording();
    if let Some(at) = idle_stop_at(t, idle_for, limit, recording) {
        if core::running(&d.db()).ok().flatten().is_some() {
            stopped(d, "idle", at);
        }
    }
}

pub fn spawn(d: Arc<Daemon>) {
    {
        let d = d.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(15));
            tick(&d);
        });
    }
    let mut events = d.events.subscribe();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(SysEvent::Sleeping) => {
                    let d = d.clone();
                    let _ = tokio::task::spawn_blocking(move || stopped(&d, "sleep", now())).await;
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_timer_stops_at_the_last_input_after_the_limit_unless_a_call_is_recorded() {
        let now = 10_000;
        assert_eq!(idle_stop_at(now, Some(900), 15, false), Some(now - 900));
        assert_eq!(idle_stop_at(now, Some(2000), 15, false), Some(now - 2000));
        assert_eq!(
            idle_stop_at(now, Some(899), 15, false),
            None,
            "not away long enough"
        );
        assert_eq!(
            idle_stop_at(now, None, 15, false),
            None,
            "not idle, or unknown"
        );
        assert_eq!(
            idle_stop_at(now, Some(5000), 15, true),
            None,
            "a call is being recorded"
        );
        assert_eq!(
            idle_stop_at(now, Some(5000), 0, false),
            None,
            "0 means never"
        );
    }
}
