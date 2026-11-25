//! Time on todos (D22): a timer you start and stop, entries you type, and the day's log. Every entry belongs to a
//! todo, so a Jira ticket's worklog (A12) is the same row with `source = 'jira'`. Nothing here is written by a
//! model: time only exists because the person (or their idle/sleep state) said so.

use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::day::DayClock;
use crate::redact::redact;

/// A timer shorter than this is dropped when it stops: it was a mis-click.
pub const MIN_TIMER_SECS: i64 = 30;
/// One entry can't be longer than this (a typo like `90h` would otherwise sit in every total).
pub const MAX_ENTRY_SECS: i64 = 16 * 3600;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("no todo {0}")]
    NoTodo(i64),
    #[error("no time entry {0}")]
    NotFound(i64),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: i64,
    pub todo_id: i64,
    pub day: String,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub seconds: i64,
    pub note: Option<String>,
    pub source: String,
    pub auto_stopped: Option<String>,
}

impl Entry {
    pub fn running(&self) -> bool {
        self.source == "timer" && self.ended_at.is_none()
    }

    /// Seconds worked as of `now` (a running timer counts up).
    pub fn seconds_at(&self, now: i64) -> i64 {
        match (self.running(), self.started_at) {
            (true, Some(s)) => (now - s).max(0),
            _ => self.seconds,
        }
    }

    pub fn to_json(&self, now: i64) -> Value {
        json!({"entry": self.id, "todo": self.todo_id, "day": self.day, "started_at": self.started_at,
               "ended_at": self.ended_at, "seconds": self.seconds_at(now), "note": self.note,
               "source": self.source, "running": self.running(), "auto_stopped": self.auto_stopped})
    }
}

const COLS: &str = "id, todo_id, day, started_at, ended_at, seconds, note, source, auto_stopped";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: r.get(0)?,
        todo_id: r.get(1)?,
        day: r.get(2)?,
        started_at: r.get(3)?,
        ended_at: r.get(4)?,
        seconds: r.get(5)?,
        note: r.get(6)?,
        source: r.get(7)?,
        auto_stopped: r.get(8)?,
    })
}

pub fn get(conn: &Connection, id: i64) -> Result<Entry, Error> {
    conn.query_row(
        &format!("SELECT {COLS} FROM time_entries WHERE id=?1"),
        [id],
        row,
    )
    .optional()?
    .ok_or(Error::NotFound(id))
}

/// `1h 30m`, `90m`, `1.5h`, `1:30`, `45` (minutes), `2h`, `1h30`. Seconds, or `None` when it isn't a duration.
pub fn parse_duration(text: &str) -> Option<i64> {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return None;
    }
    if let Some((h, m)) = t.split_once(':') {
        let (h, m) = (h.trim().parse::<i64>().ok()?, m.trim().parse::<i64>().ok()?);
        return (m < 60 && h >= 0).then_some(h * 3600 + m * 60);
    }
    if let Ok(n) = t.parse::<f64>() {
        return (n > 0.0).then(|| (n * 60.0).round() as i64);
    }
    let mut total = 0.0;
    let mut num = String::new();
    let mut last_was_hours = false;
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
        } else if c.is_whitespace() || c == ',' || c == '&' {
            continue;
        } else {
            let mut word = c.to_string();
            while let Some(n) = chars.peek().filter(|n| n.is_alphabetic()) {
                word.push(*n);
                chars.next();
            }
            if word == "and" && num.is_empty() {
                continue;
            }
            let n: f64 = num.parse().ok()?;
            num.clear();
            let (unit, hours) = match word.as_str() {
                "h" | "hr" | "hrs" | "hour" | "hours" => (3600.0, true),
                "m" | "min" | "mins" | "minute" | "minutes" => (60.0, false),
                "s" | "sec" | "secs" | "second" | "seconds" => (1.0, false),
                _ => return None,
            };
            total += n * unit;
            last_was_hours = hours;
        }
    }
    // `1h30`: a trailing bare number right after hours means minutes.
    if !num.is_empty() {
        let n: f64 = num.parse().ok()?;
        if !last_was_hours {
            return None;
        }
        total += n * 60.0;
    }
    (total > 0.0).then(|| total.round() as i64)
}

/// `1 h 30 m`, `45 m`, `20 s`: the short way the views write a length.
pub fn short(secs: i64) -> String {
    let secs = secs.max(0);
    let (h, m) = (secs / 3600, secs / 60 % 60);
    if h > 0 && m > 0 {
        format!("{h} h {m} m")
    } else if h > 0 {
        format!("{h} h")
    } else if m > 0 {
        format!("{m} m")
    } else {
        format!("{secs} s")
    }
}

fn clean_note(note: Option<&str>) -> Option<String> {
    note.map(|n| redact(n.trim()).text)
        .filter(|n| !n.is_empty())
}

fn open_todo(conn: &Connection, todo: i64) -> Result<String, Error> {
    let status: Option<String> = conn
        .query_row("SELECT status FROM todos WHERE id=?1", [todo], |r| r.get(0))
        .optional()?;
    status.ok_or(Error::NoTodo(todo))
}

/// The timer that is running, if any.
pub fn running(conn: &Connection) -> Result<Option<Entry>, Error> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM time_entries WHERE source='timer' AND ended_at IS NULL"),
            [],
            row,
        )
        .optional()?)
}

/// Stops the running timer at `at` (a time not after `now`, so an idle stretch can be cut off). Under
/// [`MIN_TIMER_SECS`] the entry is removed and `None` comes back. `why` is `idle` or `sleep` for a stop nobody clicked.
pub fn stop(
    conn: &Connection,
    at: i64,
    note: Option<&str>,
    why: Option<&str>,
    now: i64,
) -> Result<Option<Entry>, Error> {
    let Some(e) = running(conn)? else {
        return Ok(None);
    };
    let end = at.max(e.started_at.unwrap_or(at));
    let secs = (end - e.started_at.unwrap_or(end)).min(MAX_ENTRY_SECS);
    if secs < MIN_TIMER_SECS {
        conn.execute("DELETE FROM time_entries WHERE id=?1", [e.id])?;
        return Ok(None);
    }
    let note = clean_note(note).or(e.note.clone());
    conn.execute(
        "UPDATE time_entries SET ended_at=?2, seconds=?3, note=?4, auto_stopped=?5, updated_at=?6 WHERE id=?1",
        params![e.id, end, secs, note, why, now],
    )?;
    get(conn, e.id).map(Some)
}

/// Starts a timer on an open or waiting todo. Another running timer is stopped first (one thing at a time);
/// starting the one that already runs changes nothing. Returns the new entry and the one it stopped.
pub fn start(
    conn: &Connection,
    clock: &DayClock,
    todo: i64,
    now: i64,
) -> Result<(Entry, Option<Entry>), Error> {
    let status = open_todo(conn, todo)?;
    if !matches!(status.as_str(), "open" | "waiting") {
        return Err(Error::Invalid(format!(
            "a {status} todo can't be timed; add it to your todos first"
        )));
    }
    let mut stopped = None;
    if let Some(cur) = running(conn)? {
        if cur.todo_id == todo {
            return Ok((cur, None));
        }
        stopped = stop(conn, now, None, None, now)?;
    }
    conn.execute(
        "INSERT INTO time_entries(todo_id, day, started_at, seconds, source, created_at, updated_at)
         VALUES(?1, ?2, ?3, 0, 'timer', ?3, ?3)",
        params![todo, clock.day_key(now), now],
    )?;
    Ok((get(conn, conn.last_insert_rowid())?, stopped))
}

/// An entry typed by hand: `seconds` of work on `day` (default: today).
pub fn add(
    conn: &Connection,
    clock: &DayClock,
    todo: i64,
    seconds: i64,
    day: Option<NaiveDate>,
    note: Option<&str>,
    now: i64,
) -> Result<Entry, Error> {
    open_todo(conn, todo)?;
    check_len(seconds)?;
    let day = day
        .unwrap_or_else(|| clock.day_of(now))
        .format("%Y-%m-%d")
        .to_string();
    conn.execute(
        "INSERT INTO time_entries(todo_id, day, seconds, note, source, created_at, updated_at)
         VALUES(?1, ?2, ?3, ?4, 'manual', ?5, ?5)",
        params![todo, day, seconds, clean_note(note), now],
    )?;
    get(conn, conn.last_insert_rowid())
}

fn check_len(seconds: i64) -> Result<(), Error> {
    if seconds < 60 {
        return Err(Error::Invalid("an entry is at least a minute".into()));
    }
    if seconds > MAX_ENTRY_SECS {
        return Err(Error::Invalid(format!(
            "an entry is at most {}: add two for a longer day",
            short(MAX_ENTRY_SECS)
        )));
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct Patch {
    pub seconds: Option<i64>,
    pub day: Option<NaiveDate>,
    /// `Some("")` clears the note.
    pub note: Option<String>,
}

/// Changes a finished entry's length, day or note. The running timer is changed by stopping it.
pub fn update(conn: &Connection, id: i64, p: &Patch, now: i64) -> Result<Entry, Error> {
    let e = get(conn, id)?;
    if e.running() {
        return Err(Error::Invalid("stop the timer first".into()));
    }
    if let Some(s) = p.seconds {
        check_len(s)?;
        conn.execute(
            "UPDATE time_entries SET seconds=?2, updated_at=?3 WHERE id=?1",
            params![id, s, now],
        )?;
    }
    if let Some(d) = p.day {
        conn.execute(
            "UPDATE time_entries SET day=?2, updated_at=?3 WHERE id=?1",
            params![id, d.format("%Y-%m-%d").to_string(), now],
        )?;
    }
    if let Some(n) = &p.note {
        conn.execute(
            "UPDATE time_entries SET note=?2, updated_at=?3 WHERE id=?1",
            params![id, clean_note(Some(n)), now],
        )?;
    }
    get(conn, id)
}

pub fn delete(conn: &Connection, id: i64) -> Result<(), Error> {
    let n = conn.execute("DELETE FROM time_entries WHERE id=?1", [id])?;
    if n == 0 {
        return Err(Error::NotFound(id));
    }
    Ok(())
}

/// A todo that is finished or dropped can't keep a timer running: it stops now.
pub fn stop_for_todo(conn: &Connection, todo: i64, now: i64) -> Result<(), Error> {
    if running(conn)?.is_some_and(|e| e.todo_id == todo) {
        stop(conn, now, None, None, now)?;
    }
    Ok(())
}

/// One day's entries with the todo they belong to, oldest first (a running timer last).
pub fn for_day(conn: &Connection, day: &str) -> Result<Vec<(Entry, String)>, Error> {
    let mut st = conn.prepare(&format!(
        "SELECT {}, t.text FROM time_entries e JOIN todos t ON t.id=e.todo_id WHERE e.day=?1
         ORDER BY COALESCE(e.started_at, e.created_at), e.id",
        COLS.split(", ")
            .map(|c| format!("e.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))?;
    let rows = st.query_map([day], |r| Ok((row(r)?, r.get::<_, String>(9)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Entries between two days (inclusive), newest day first: the week view.
pub fn for_days(conn: &Connection, from: &str, to: &str) -> Result<Vec<(Entry, String)>, Error> {
    let mut st = conn.prepare(&format!(
        "SELECT {}, t.text FROM time_entries e JOIN todos t ON t.id=e.todo_id WHERE e.day BETWEEN ?1 AND ?2
         ORDER BY e.day DESC, COALESCE(e.started_at, e.created_at), e.id",
        COLS.split(", ")
            .map(|c| format!("e.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))?;
    let rows = st.query_map([from, to], |r| Ok((row(r)?, r.get::<_, String>(9)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What a todo has taken: finished time, plus the running timer counted up to `now`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub total: i64,
    pub today: i64,
    pub running_since: Option<i64>,
}

pub fn totals(conn: &Connection, todo: i64, today: &str, now: i64) -> Result<Totals, Error> {
    let mut t = Totals::default();
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM time_entries WHERE todo_id=?1"))?;
    for e in st.query_map([todo], row)? {
        let e = e?;
        let s = e.seconds_at(now);
        t.total += s;
        if e.day == today {
            t.today += s;
        }
        if e.running() {
            t.running_since = e.started_at;
        }
    }
    Ok(t)
}

/// Seconds per day for the given days (key `YYYY-MM-DD`), a running timer counted up to `now`.
pub fn day_total(conn: &Connection, day: &str, now: i64) -> Result<i64, Error> {
    Ok(for_day(conn, day)?
        .iter()
        .map(|(e, _)| e.seconds_at(now))
        .sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;
    use chrono_tz::Tz;

    fn clock() -> DayClock {
        DayClock::new(Tz::UTC, NaiveTime::from_hms_opt(4, 0, 0).unwrap())
    }

    fn db() -> Connection {
        let c = crate::db::open_in_memory().unwrap();
        for (id, status) in [(1, "open"), (2, "open"), (3, "done"), (4, "suggested")] {
            c.execute(
                "INSERT INTO todos(id, text, owner, status, created_at, updated_at) VALUES(?1, ?2, 'me', ?3, 0, 0)",
                params![id, format!("todo {id}"), status],
            )
            .unwrap();
        }
        c
    }

    // 2026-11-25 10:00:00 UTC
    const T0: i64 = 1_795_600_800;

    #[test]
    fn durations_are_read_the_way_a_person_types_them() {
        for (text, secs) in [
            ("1h 30m", 5400),
            ("1h30m", 5400),
            ("1h30", 5400),
            ("90m", 5400),
            ("90", 5400),
            ("1.5h", 5400),
            ("1:30", 5400),
            ("2 hours", 7200),
            ("45 min", 2700),
            ("1 hour and 15 minutes", 4500),
            ("  2H  ", 7200),
        ] {
            assert_eq!(parse_duration(text), Some(secs), "{text}");
        }
        for bad in ["", "abc", "0", "-5", "1:75", "5 days", "h", "30m 20"] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn lengths_read_short() {
        assert_eq!(short(5400), "1 h 30 m");
        assert_eq!(short(7200), "2 h");
        assert_eq!(short(900), "15 m");
        assert_eq!(short(20), "20 s");
    }

    #[test]
    fn a_timer_counts_up_and_stops_into_an_entry_with_a_note() {
        let c = db();
        let (e, stopped) = start(&c, &clock(), 1, T0).unwrap();
        assert!(e.running() && stopped.is_none());
        assert_eq!(e.day, "2026-11-25");
        assert_eq!(running(&c).unwrap().unwrap().seconds_at(T0 + 90), 90);
        let done = stop(&c, T0 + 1500, Some("wired the webhook"), None, T0 + 1500)
            .unwrap()
            .unwrap();
        assert_eq!((done.seconds, done.ended_at), (1500, Some(T0 + 1500)));
        assert_eq!(done.note.as_deref(), Some("wired the webhook"));
        assert!(running(&c).unwrap().is_none());
        assert!(stop(&c, T0 + 1600, None, None, T0 + 1600)
            .unwrap()
            .is_none());
    }

    #[test]
    fn only_one_timer_runs_and_starting_another_stops_the_first() {
        let c = db();
        let (first, _) = start(&c, &clock(), 1, T0).unwrap();
        let (same, none) = start(&c, &clock(), 1, T0 + 60).unwrap();
        assert_eq!(
            (same.id, none),
            (first.id, None),
            "starting it again changes nothing"
        );
        let (second, stopped) = start(&c, &clock(), 2, T0 + 600).unwrap();
        let stopped = stopped.unwrap();
        assert_eq!((stopped.todo_id, stopped.seconds), (1, 600));
        assert_eq!(running(&c).unwrap().unwrap().id, second.id);
    }

    #[test]
    fn a_mis_click_leaves_nothing_behind() {
        let c = db();
        start(&c, &clock(), 1, T0).unwrap();
        assert!(stop(&c, T0 + 10, None, None, T0 + 10).unwrap().is_none());
        assert!(for_day(&c, "2026-11-25").unwrap().is_empty());
    }

    #[test]
    fn done_dropped_and_suggested_todos_cannot_be_timed() {
        let c = db();
        for todo in [3, 4] {
            assert!(matches!(
                start(&c, &clock(), todo, T0),
                Err(Error::Invalid(_))
            ));
        }
        assert!(matches!(
            start(&c, &clock(), 99, T0),
            Err(Error::NoTodo(99))
        ));
    }

    #[test]
    fn an_idle_or_sleep_stop_ends_where_the_work_ended_and_says_why() {
        let c = db();
        start(&c, &clock(), 1, T0).unwrap();
        // Back at the laptop 3 hours later: the entry ends at the last input, 20 minutes in.
        let e = stop(&c, T0 + 1200, None, Some("idle"), T0 + 10_800)
            .unwrap()
            .unwrap();
        assert_eq!((e.seconds, e.auto_stopped.as_deref()), (1200, Some("idle")));
        // A stop time before the start is clamped (no negative work).
        start(&c, &clock(), 1, T0 + 20_000).unwrap();
        assert!(stop(&c, T0, None, None, T0 + 20_100).unwrap().is_none());
    }

    #[test]
    fn typed_entries_have_limits_and_a_day() {
        let c = db();
        let day = NaiveDate::from_ymd_opt(2026, 11, 24);
        let e = add(&c, &clock(), 1, 5400, day, Some("  planning  "), T0).unwrap();
        assert_eq!(
            (e.day.as_str(), e.note.as_deref()),
            ("2026-11-24", Some("planning"))
        );
        assert!(add(&c, &clock(), 1, 30, None, None, T0).is_err());
        assert!(add(&c, &clock(), 1, 17 * 3600, None, None, T0).is_err());
        assert!(add(&c, &clock(), 99, 600, None, None, T0).is_err());
        let e = update(
            &c,
            e.id,
            &Patch {
                seconds: Some(3600),
                note: Some(String::new()),
                day: NaiveDate::from_ymd_opt(2026, 11, 25),
            },
            T0,
        )
        .unwrap();
        assert_eq!(
            (e.seconds, e.note, e.day.as_str()),
            (3600, None, "2026-11-25")
        );
        delete(&c, e.id).unwrap();
        assert!(matches!(delete(&c, e.id), Err(Error::NotFound(_))));
    }

    #[test]
    fn the_running_timer_is_stopped_before_it_is_edited() {
        let c = db();
        let (e, _) = start(&c, &clock(), 1, T0).unwrap();
        assert!(update(&c, e.id, &Patch::default(), T0).is_err());
    }

    #[test]
    fn notes_are_redacted_like_every_other_text_that_is_stored() {
        let c = db();
        let e = add(
            &c,
            &clock(),
            1,
            600,
            None,
            Some("used key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789"),
            T0,
        )
        .unwrap();
        assert!(!e.note.unwrap().contains("sk-ant-api03"));
    }

    #[test]
    fn totals_and_the_day_log_add_up_and_a_running_timer_counts() {
        let c = db();
        let d = |n| NaiveDate::from_ymd_opt(2026, 11, n);
        add(&c, &clock(), 1, 3600, d(24), None, T0).unwrap();
        add(&c, &clock(), 1, 1800, d(25), Some("review"), T0).unwrap();
        add(&c, &clock(), 2, 600, d(25), None, T0).unwrap();
        start(&c, &clock(), 1, T0 + 100).unwrap();
        let t = totals(&c, 1, "2026-11-25", T0 + 400).unwrap();
        assert_eq!(
            t,
            Totals {
                total: 3600 + 1800 + 300,
                today: 1800 + 300,
                running_since: Some(T0 + 100)
            }
        );
        let log = for_day(&c, "2026-11-25").unwrap();
        assert_eq!(log.len(), 3);
        assert!(log.last().unwrap().0.running(), "the running timer is last");
        assert_eq!(
            day_total(&c, "2026-11-25", T0 + 400).unwrap(),
            1800 + 600 + 300
        );
        assert_eq!(for_days(&c, "2026-11-24", "2026-11-25").unwrap().len(), 4);
    }

    #[test]
    fn finishing_a_todo_stops_its_timer_but_not_another_ones() {
        let c = db();
        start(&c, &clock(), 1, T0).unwrap();
        stop_for_todo(&c, 2, T0 + 600).unwrap();
        assert!(running(&c).unwrap().is_some());
        stop_for_todo(&c, 1, T0 + 600).unwrap();
        assert!(running(&c).unwrap().is_none());
        assert_eq!(day_total(&c, "2026-11-25", T0 + 600).unwrap(), 600);
    }

    #[test]
    fn deleting_a_todo_removes_its_time() {
        let c = db();
        add(&c, &clock(), 2, 600, None, None, T0).unwrap();
        c.execute("DELETE FROM todos WHERE id=2", []).unwrap();
        assert!(for_day(&c, "2026-11-25").unwrap().is_empty());
    }
}
