//! `said` (docs/VOICE.md V8): one or two plain sentences a person would want to hear about what an op did, next to the data
//! for the screen. No ids, URLs, markdown or tables; numbers and days in words a voice reads well. The dispatcher adds it
//! to every successful reply that doesn't carry one already (an op that knows better, `inbox_resolve` or `doctor`, sets
//! its own). Pure: the reply and the request in, a sentence out.

use serde_json::{Map, Value};

/// The sentence for a successful `op` with params `p` and reply `r` (the envelope's fields). `today` is `YYYY-MM-DD`.
pub fn said(op: &str, p: &Map<String, Value>, r: &Value, today: &str) -> Option<String> {
    let text = |v: &Value| v.as_str().filter(|s| !s.trim().is_empty()).map(quote);
    let todo = || text(&r["todo"]["text"]).unwrap_or_else(|| "the todo".into());
    let entry_todo = |e: &Value| text(&e["todo_text"]).unwrap_or_else(|| "the todo".into());
    let s = match op {
        // ---- todos
        "todo_add" if r["created"] == Value::Bool(false) => {
            format!("{} is already on your list.", todo())
        }
        "todo_add" => match r["todo"]["due"].as_str() {
            Some(d) => format!("Added {}, due {}.", todo(), day_words(d, today)),
            None => format!("Added {}.", todo()),
        },
        "todo_update" => format!("Changed {}.", todo()),
        "todo_status" => match r["todo"]["status"].as_str().unwrap_or("") {
            "done" => format!("Marked {} done.", todo()),
            "dropped" => format!("Dropped {}.", todo()),
            "waiting" => format!("{} is waiting on someone else now.", capital(&todo())),
            _ => format!("{} is open again.", capital(&todo())),
        },
        "todo_snooze" => match r["todo"]["due"].as_str() {
            Some(d) => format!("Snoozed {} to {}.", todo(), day_words(d, today)),
            None => format!("Snoozed {}.", todo()),
        },
        "todo_get" => {
            let due = r["todo"]["due"]
                .as_str()
                .map(|d| format!(", due {}", day_words(d, today)));
            format!("{}{}.", capital(&todo()), due.unwrap_or_default())
        }
        "todo_parse" => format!(
            "That reads as {}.",
            text(&r["text"]).unwrap_or_else(|| "a todo".into())
        ),
        // ---- time
        "time_start" => format!("The timer is running on {}.", entry_todo(&r["entry"])),
        "time_stop" if r["entry"].is_object() => format!(
            "Logged {} on {}.",
            duration_words(r["entry"]["seconds"].as_i64().unwrap_or(0)),
            entry_todo(&r["entry"])
        ),
        "time_stop" => "Stopped; under thirty seconds isn't kept.".into(),
        "time_running" => match r["entry"].as_object() {
            Some(_) => format!(
                "The timer has been on {} for {}.",
                entry_todo(&r["entry"]),
                duration_words(r["entry"]["seconds"].as_i64().unwrap_or(0))
            ),
            None => "No timer is running.".into(),
        },
        "time_add" => format!(
            "Logged {} on {}.",
            duration_words(r["entry"]["seconds"].as_i64().unwrap_or(0)),
            entry_todo(&r["entry"])
        ),
        "time_update" => format!(
            "That entry is {} now.",
            duration_words(r["entry"]["seconds"].as_i64().unwrap_or(0))
        ),
        "time_delete" => "Deleted that time entry.".into(),
        "time_day" => {
            let n = count(&r["entries"]);
            let total = r["total"].as_i64().unwrap_or(0);
            if n == 0 {
                "Nothing is logged then.".into()
            } else {
                format!(
                    "{} in {}.",
                    capital(&duration_words(total)),
                    plural(n, "entry", "entries")
                )
            }
        }
        // ---- meetings
        "meeting_start" => "Recording the call.".into(),
        "meeting_stop" if p.get("discard") == Some(&Value::Bool(true)) => {
            "The recording is thrown away.".into()
        }
        "meeting_stop" => "Stopped recording; the notes come after transcription.".into(),
        "meeting_mark" => "Marked this moment.".into(),
        "meeting_resume" => "Recording again, in the same meeting.".into(),
        "meeting_live" => {
            if r["recording"].is_object() || r["recording"] == Value::Bool(true) {
                "A call is being recorded.".into()
            } else {
                "Nothing is being recorded.".into()
            }
        }
        "meeting_get" => format!(
            "Here are the notes of {}.",
            text(&r["meeting"]["title"]).unwrap_or_else(|| "the meeting".into())
        ),
        "meeting_do" => match p.get("action").and_then(Value::as_str).unwrap_or("") {
            "retry" | "retry_now" => "Trying that meeting again.".into(),
            "details" => "Saved who was there.".into(),
            "speaker" => format!("Saved: {}.", r["label"].as_str().unwrap_or("that voice")),
            "diarize" => "Telling the voices apart again.".into(),
            "finish_review" => "Review done.".into(),
            "add_all" => format!(
                "Added {} to your todos.",
                plural(r["changed"].as_u64().unwrap_or(0) as usize, "task", "tasks")
            ),
            "drop_all" => format!(
                "Discarded {}.",
                plural(r["changed"].as_u64().unwrap_or(0) as usize, "task", "tasks")
            ),
            "resummarize" => "Writing the notes again.".into(),
            "delete_audio" => "Deleted the recording; the notes and transcript stay.".into(),
            "forget" => "Forgot that meeting.".into(),
            _ => "Done.".into(),
        },
        // ---- days, previews, the rest that changes something
        "day_close" => format!(
            "Writing the Daybook for {}.",
            day_words(r["day"].as_str().unwrap_or(today), today)
        ),
        "day_get" => format!(
            "Here's {}.",
            day_words(r["day"].as_str().unwrap_or(today), today)
        ),
        "mail_compose" => "The mail is ready: say yes to send it.".into(),
        "jira_issue_edit" | "jira_move" | "jira_comment" => {
            "Ready for Jira: say yes to send it.".into()
        }
        "pending_confirm" => "Sent.".into(),
        "pending_discard" => "Thrown away.".into(),
        "settings_set" => "Saved the setting.".into(),
        "integration_sync" => "Reading it again now.".into(),
        "integration_select" => "Saved what I follow.".into(),
        "integration_purge" => "Forgot everything read from it.".into(),
        "gmail_connect" => "Finish the sign-in in your browser.".into(),
        "projects_rename" => "Renamed the project.".into(),
        "projects_exclude" => "Saved: that project's collection changed.".into(),
        "jobs_retry" => "Trying that job again.".into(),
        "jobs_cancel" => "Cancelled that job.".into(),
        "backfill_start" => "Importing older history in the background.".into(),
        "agent_test" => {
            if r["ok"] == Value::Bool(true) || r["answered"] == Value::Bool(true) {
                "The agent answered.".into()
            } else {
                "The agent didn't answer.".into()
            }
        }
        "status" => "Everything is running.".into(),
        // ---- the panel's own changes (its replies carry no words)
        "app_launch" => format!("Opening {}.", app_name(p)),
        "entity_get" => format!(
            "Here's {}.",
            text(&r["title"]).unwrap_or_else(|| "that item".into())
        ),
        "jira_issue" => format!(
            "Here's {}.",
            text(&r["issue"]["summary"]).unwrap_or_else(|| "that issue".into())
        ),
        "project_context" => format!(
            "Here's where {} stands.",
            text(&r["project"]["name"]).unwrap_or_else(|| "that project".into())
        ),
        "hello" | "subscribe" | "ask" | "ask_cancel" => return None,
        // ---- lists: how many, in words
        _ => {
            let (n, noun) = list_count(op, r)?;
            match n {
                0 => format!("No {} found.", noun.1),
                1 => format!("One {}.", noun.0),
                n => format!("{} {}.", capital(&number_words(n)), noun.1),
            }
        }
    };
    Some(s)
}

/// The nouns a list op counts: `(singular, plural)`.
fn nouns(op: &str) -> (&'static str, &'static str) {
    match op {
        "todo_list" => ("todo", "todos"),
        "meeting_list" => ("meeting", "meetings"),
        "inbox_list" => ("item in the Inbox", "items in the Inbox"),
        "people_list" => ("name", "names"),
        "search" => ("match", "matches"),
        "memory_list" => ("item", "items"),
        "projects_list" => ("project", "projects"),
        "days_list" => ("day", "days"),
        "features_list" => ("feature", "features"),
        "commits_list" => ("commit", "commits"),
        "prs_list" => ("pull request", "pull requests"),
        "slack_search" | "slack_thread" => ("message", "messages"),
        "slack_followed" => ("followed conversation", "followed conversations"),
        "mail_search" | "mail_list" => ("mail", "mails"),
        "mail_thread" => ("mail in the thread", "mails in the thread"),
        "jira_issues" => ("Jira issue", "Jira issues"),
        "jira_options" => ("status it can move to", "statuses it can move to"),
        "pending_list" => ("preview waiting", "previews waiting"),
        "session_turns" => ("turn", "turns"),
        "jobs_list" => ("job", "jobs"),
        "ask_history" => ("earlier question", "earlier questions"),
        "day_timeline" => ("thing that day", "things that day"),
        "integrations_status" => ("integration", "integrations"),
        "integration_options" => ("thing to follow", "things to follow"),
        "settings_list" => ("setting", "settings"),
        "activity" => ("project with activity", "projects with activity"),
        "backfill_status" => (
            "collector still to backfill",
            "collectors still to backfill",
        ),
        _ => ("result", "results"),
    }
}

/// The size of the reply's main list: its `count` if it has one, else its longest array.
fn list_count(op: &str, r: &Value) -> Option<(usize, (&'static str, &'static str))> {
    // A reply with no list in it is no list: it gets no count (an empty launch reply read as "No results found.",
    // 2026-11-29).
    let o = r.as_object()?;
    let n = o
        .get("count")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .or_else(|| o.values().filter_map(Value::as_array).map(Vec::len).max())?;
    Some((n, nouns(op)))
}

/// The app a launch named: the words the person used, else the end of its id (`jetbrains-datagrip` → "Datagrip").
fn app_name(p: &Map<String, Value>) -> String {
    if let Some(q) = p
        .get("query")
        .and_then(Value::as_str)
        .filter(|q| !q.trim().is_empty())
    {
        return q.trim().to_string();
    }
    let id = p.get("app_id").and_then(Value::as_str).unwrap_or("");
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    let last = id.rsplit(['-', '.', '_']).next().unwrap_or("");
    let mut c = last.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => "the app".into(),
    }
}

fn count(v: &Value) -> usize {
    v.as_array().map_or(0, Vec::len)
}

fn quote(s: &str) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = s.chars().take(80).collect();
    let short = if short.len() < s.len() {
        format!("{}…", short.trim_end())
    } else {
        short
    };
    format!("\u{201c}{short}\u{201d}")
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    match n {
        1 => format!("one {one}"),
        n => format!("{} {many}", number_words(n)),
    }
}

/// Small numbers as words, larger ones as digits (a voice reads "twenty-three" and "1,204" fine).
pub fn number_words(n: usize) -> String {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    match n {
        0..=19 => ONES[n].into(),
        20..=99 if n.is_multiple_of(10) => TENS[n / 10].into(),
        20..=99 => format!("{}-{}", TENS[n / 10], ONES[n % 10]),
        _ => n.to_string(),
    }
}

/// `1 hour 30 minutes`, `45 minutes`, `under a minute`.
pub fn duration_words(secs: i64) -> String {
    let m = secs.max(0) / 60;
    let (h, m) = (m / 60, m % 60);
    let unit = |n: i64, one: &str, many: &str| {
        if n == 1 {
            format!("one {one}")
        } else {
            format!("{} {many}", number_words(n as usize))
        }
    };
    match (h, m) {
        (0, 0) => "under a minute".into(),
        (0, m) => unit(m, "minute", "minutes"),
        (h, 0) => unit(h, "hour", "hours"),
        (h, m) => format!(
            "{} {}",
            unit(h, "hour", "hours"),
            unit(m, "minute", "minutes")
        ),
    }
}

/// `today`, `tomorrow`, `yesterday`, `Friday` (within a week ahead), else `Friday 4 December`.
pub fn day_words(day: &str, today: &str) -> String {
    use chrono::{Datelike, NaiveDate};
    let (Ok(d), Ok(t)) = (
        NaiveDate::parse_from_str(day, "%Y-%m-%d"),
        NaiveDate::parse_from_str(today, "%Y-%m-%d"),
    ) else {
        return day.to_string();
    };
    match (d - t).num_days() {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        2..=6 => d.format("%A").to_string(),
        _ if d.year() == t.year() => d.format("%A %-d %B").to_string(),
        _ => d.format("%A %-d %B %Y").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn m(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn a_launch_says_the_app_and_an_empty_reply_counts_nothing() {
        let t = "2026-11-29";
        let r = json!({"ok": true});
        assert_eq!(
            said(
                "app_launch",
                &m(json!({"app_id": "jetbrains-datagrip"})),
                &r,
                t
            )
            .unwrap(),
            "Opening Datagrip."
        );
        assert_eq!(
            said(
                "app_launch",
                &m(json!({"app_id": "x", "query": "DataGrip"})),
                &r,
                t
            )
            .unwrap(),
            "Opening DataGrip."
        );
        assert_eq!(said("app_hide", &m(json!({})), &json!({}), t), None);
    }

    #[test]
    fn sentences_say_what_happened_in_words() {
        let t = "2026-11-27";
        let r = json!({"todo": {"todo": 42, "text": "Send the invoice", "due": "2026-11-28", "status": "open"}, "created": true});
        assert_eq!(
            said("todo_add", &m(json!({})), &r, t).unwrap(),
            "Added \u{201c}Send the invoice\u{201d}, due tomorrow."
        );
        let r = json!({"todo": {"text": "Send the invoice", "status": "done"}});
        assert_eq!(
            said("todo_status", &m(json!({})), &r, t).unwrap(),
            "Marked \u{201c}Send the invoice\u{201d} done."
        );
        let r = json!({"entry": {"seconds": 5400, "todo_text": "Review"}});
        assert_eq!(
            said("time_add", &m(json!({})), &r, t).unwrap(),
            "Logged one hour thirty minutes on \u{201c}Review\u{201d}."
        );
        assert_eq!(
            said(
                "todo_list",
                &m(json!({})),
                &json!({"todos": [1, 2, 3], "today": t}),
                t
            )
            .unwrap(),
            "Three todos."
        );
        assert_eq!(
            said(
                "meeting_list",
                &m(json!({})),
                &json!({"items": [], "count": 0}),
                t
            )
            .unwrap(),
            "No meetings found."
        );
        assert_eq!(
            said("meeting_stop", &m(json!({"discard": true})), &json!({}), t).unwrap(),
            "The recording is thrown away."
        );
        assert_eq!(
            said(
                "meeting_do",
                &m(json!({"action": "add_all"})),
                &json!({"changed": 2}),
                t
            )
            .unwrap(),
            "Added two tasks to your todos."
        );
        assert_eq!(day_words("2026-12-04", t), "Friday 4 December");
        assert_eq!(day_words("2026-11-30", t), "Monday");
        assert_eq!(number_words(23), "twenty-three");
    }

    /// Every capability of Katniss has a sentence, and none reads out an id, a link or markdown.
    #[test]
    fn every_capability_says_something_speakable() {
        use katniss_core::capabilities::{Target, CAPABILITIES};
        let r = json!({"todo": {"todo": 42, "text": "x"}, "entry": {"entry": 7, "seconds": 60}, "items": [{"id": 1}],
                       "title": "A thing", "day": "2026-11-27", "url": "https://x.example/1"});
        for c in CAPABILITIES.iter().filter(|c| c.target == Target::Katniss) {
            let mut p = Map::new();
            if let Some(v) = c.variant {
                p.insert("action".into(), json!(v));
                if v == "discard" {
                    p.insert("discard".into(), json!(true));
                }
            }
            let Some(s) = said(c.op, &p, &r, "2026-11-27") else {
                assert!(
                    c.op == "ask" || c.op == "ask_cancel",
                    "{} says nothing",
                    c.label()
                );
                continue;
            };
            assert!(!s.is_empty(), "{}", c.label());
            for bad in ["http", "#", "*", "|", "42", "{", "_"] {
                assert!(!s.contains(bad), "{}: {s:?} has {bad:?}", c.label());
            }
        }
    }
}
