//! What she says while she works, worded by the daemon (stage 1 of `docs/research/making-katniss-sound-human`): the
//! model is busy with its own tool calls and can't speak, so the host keeps the person informed, each line naming
//! something new:
//! - **doing**: what is running now, from the stream's tool calls ("Reading Robin's messages.");
//! - **found**: a partial result as a tool answers (its `said`, or a count: "Three messages so far.");
//! - **slow**: a tool still running after a few seconds ("Jira's slow today.");
//! - **still**: only when there is nothing new; from its second use it names the work ("Still on Robin's
//!   messages.").
//!
//! Lines vary (several per family, a no-repeat history) and never name a product or a tool: they are her own work.

use serde_json::Value;

use super::ack::History;

/// The family a tool belongs to, and its object in words when the arguments name one.
#[derive(Debug, Clone, PartialEq)]
pub struct Work {
    pub family: &'static str,
    /// "Robin's messages", "TD-74", "your todos".
    pub object: String,
}

fn first_name(s: &str, people: &[String]) -> Option<String> {
    let low = s.to_lowercase();
    people.iter().find_map(|p| {
        let first = p.split_whitespace().next()?;
        let f = first.to_lowercase();
        (f.len() >= 3 && (low.contains(&f) || p.to_lowercase() == low)).then(|| {
            let mut n = first.to_string();
            if let Some(c) = n.get(..1) {
                n = c.to_uppercase() + &n[1..];
            }
            n
        })
    })
}

fn arg<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| args.get(*k).and_then(Value::as_str))
        .filter(|s| !s.trim().is_empty())
}

/// What a tool call is working on.
pub fn work(tool: &str, args: &Value, people: &[String]) -> Work {
    let person = arg(
        args,
        &[
            "person",
            "user",
            "from",
            "channel",
            "conversation",
            "name",
            "query",
            "text",
        ],
    )
    .and_then(|s| first_name(s, people));
    let key = arg(args, &["key", "issue_key", "issue"]).map(str::to_uppercase);
    let w = |family: &'static str, object: String| Work { family, object };
    let t = tool;
    if t.starts_with("slack_post") || t == "slack_dm" || t == "slack_upload" || t == "slack_send" {
        return w(
            "slack_write",
            person.map_or("the message".into(), |p| format!("the message for {p}")),
        );
    }
    if t.contains("slack") {
        return w(
            "slack",
            person.map_or("Slack".into(), |p| format!("{p}'s messages")),
        );
    }
    if t.starts_with("jira_") || t.contains("jira") {
        if let Some(k) = key {
            return w("jira", k);
        }
        let sprint = t.contains("search")
            || t.contains("my_issues")
            || t.contains("list")
            || t.contains("sprint");
        return w(
            "jira",
            if sprint {
                "your sprint".into()
            } else {
                "Jira".into()
            },
        );
    }
    if t.contains("mail") {
        return w(
            "mail",
            person.map_or("your mail".into(), |p| format!("mail from {p}")),
        );
    }
    if t.contains("meeting") {
        return w(
            "meetings",
            person.map_or("your calls".into(), |p| format!("your calls with {p}")),
        );
    }
    if t.contains("todo") {
        return w("todos", "your todos".into());
    }
    if matches!(
        t,
        "get_day" | "list_days" | "activity_summary" | "day_timeline"
    ) {
        return w("day", "the day's notes".into());
    }
    if matches!(
        t,
        "search_memory" | "list_memory" | "get_entity" | "get_session_turns" | "project_context"
    ) {
        return w("memory", "my notes".into());
    }
    if matches!(t, "list_prs" | "list_commits" | "list_features") {
        return w(
            "code",
            if t == "list_commits" {
                "your commits".into()
            } else {
                "your pull requests".into()
            },
        );
    }
    if t.contains("time") || t.contains("timer") {
        return w("time", "your time".into());
    }
    if t == "find_by_name" {
        let what = arg(args, &["text", "name", "query"]).unwrap_or("that");
        let what: String = what
            .split_whitespace()
            .take(5)
            .collect::<Vec<_>>()
            .join(" ");
        return w("find", what);
    }
    w("other", "that".into())
}

/// "Reading Robin's messages." and its siblings, for one piece of work.
pub fn doing(wk: &Work) -> Vec<String> {
    let o = &wk.object;
    let lines: Vec<String> = match wk.family {
        "slack" => vec![
            format!("Reading {o}."),
            format!("Going through {o}."),
            format!("Looking through {o}."),
            format!("Scanning {o}."),
        ],
        "slack_write" => vec![
            format!("Drafting {o}."),
            format!("Writing {o}."),
            format!("Putting {o} together."),
        ],
        "jira" => vec![
            format!("Checking {o}."),
            format!("Looking at {o}."),
            format!("Going through {o}."),
            format!("Pulling up {o}."),
        ],
        "mail" => vec![
            format!("Reading {o}."),
            format!("Going through {o}."),
            format!("Looking through {o}."),
        ],
        "meetings" => vec![
            format!("Looking through {o}."),
            format!("Checking {o}."),
            format!("Going through {o}."),
        ],
        "todos" => vec![
            format!("Going through {o}."),
            format!("Checking {o}."),
            format!("Looking at {o}."),
        ],
        "day" => vec![
            format!("Reading {o}."),
            format!("Going through {o}."),
            format!("Looking back at {o}."),
        ],
        "memory" => vec![
            "Searching my notes.".into(),
            "Going back through my notes.".into(),
            "Looking back through what we did.".into(),
        ],
        "code" => vec![
            format!("Looking at {o}."),
            format!("Going through {o}."),
            format!("Checking {o}."),
        ],
        "time" => vec![
            format!("Adding up {o}."),
            format!("Checking {o}."),
            format!("Looking at {o}."),
        ],
        "find" => vec![
            format!("Looking for {o}."),
            format!("Finding {o}."),
            format!("Searching for {o}."),
        ],
        _ => Vec::new(),
    };
    lines
}

/// "Jira's slow today." for a tool still running after a few seconds.
pub fn slow(wk: &Work) -> Vec<String> {
    let place = match wk.family {
        "slack" | "slack_write" => "Slack",
        "jira" => "Jira",
        "mail" => "Mail",
        _ => {
            return vec![
                "This one's taking a moment.".into(),
                "Still waiting on that.".into(),
            ]
        }
    };
    vec![
        format!("{place}'s slow today."),
        format!("{place} is taking its time."),
        format!("Still waiting on {place}."),
        format!("{place} is being slow."),
        format!("Waiting on {place}; it's slow."),
        format!("{place} is dragging a bit."),
        format!("{place} is sluggish today."),
    ]
}

/// "Still going." first; from the second use it names the work.
pub fn still(n: usize, wk: Option<&Work>) -> Vec<String> {
    match (n, wk) {
        (0, _) | (_, None) => vec![
            "Still going.".into(),
            "Still on it.".into(),
            "Nearly there.".into(),
            "Hang on.".into(),
            "Almost.".into(),
            "Still working.".into(),
            "Still at it.".into(),
            "Bear with me, still working.".into(),
            "Still busy with it.".into(),
            "Just a bit longer.".into(),
            "Still looking.".into(),
            "Hold on, still going.".into(),
            "Not much longer.".into(),
            "Still pulling it together.".into(),
            "Sorry, still working.".into(),
            "Still digging.".into(),
            "Coming along.".into(),
            "Give me a little longer.".into(),
            "Still on the case.".into(),
            "Getting there.".into(),
            "Still checking.".into(),
        ],
        (_, Some(w)) => {
            let o = &w.object;
            vec![
                format!("Still on {o}."),
                format!("Still going through {o}."),
                format!("Still at {o}."),
                format!("Working through {o}."),
                format!("Still reading through {o}."),
                format!("Not finished with {o} yet."),
                format!("Bear with me, still on {o}."),
            ]
        }
    }
}

fn in_words(n: usize) -> String {
    const W: &[&str] = &[
        "No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten",
        "Eleven", "Twelve",
    ];
    W.get(n).map_or_else(|| n.to_string(), |w| w.to_string())
}

/// What a tool's answer says, as a short line, when it says something worth hearing before the reply.
pub fn found(wk: &Work, result: &str) -> Option<String> {
    let v: Value = serde_json::from_str(result.trim()).ok()?;
    if let Some(s) = v.get("said").and_then(Value::as_str) {
        let s = s.trim();
        // A short spoken sentence from the op itself (V8); long ones are the reply's job.
        // Not an empty one ("Here's yesterday.": it says that something came, not what).
        let empty =
            s.starts_with("Here's") || s.starts_with("Here is") || s.split_whitespace().count() < 2;
        if !s.is_empty() && !empty && s.chars().count() <= 90 && !s.contains("http") {
            return Some(s.to_string());
        }
        return None;
    }
    let things = match wk.family {
        "slack" => ("message", "messages"),
        "jira" => ("issue", "issues"),
        "mail" => ("mail", "mails"),
        "meetings" => ("call", "calls"),
        _ => return None,
    };
    let n = [
        "messages", "matches", "issues", "results", "items", "threads",
    ]
    .iter()
    .find_map(|k| v.get(*k).and_then(Value::as_array).map(Vec::len))
    .or_else(|| v.as_array().map(Vec::len))?;
    let noun = if n == 1 { things.0 } else { things.1 };
    let who = wk
        .object
        .strip_suffix("'s messages")
        .map(|p| format!(" from {p}"))
        .unwrap_or_default();
    Some(format!("{} {noun}{who} so far.", in_words(n)))
}

/// Picks one of `pool` through the history (`family` keeps each family's own memory).
pub fn pick(h: &mut History, family: &'static str, pool: &[String], roll: u64) -> Option<String> {
    h.pick(family, pool, roll)
}

/// Every line this module could say, for a spread of work (the no-product-names test).
#[cfg(test)]
pub fn all_lines() -> Vec<String> {
    let people = vec!["Robin Stone".to_string()];
    let mut v = Vec::new();
    for (tool, args) in [
        ("search_slack", serde_json::json!({"person": "Robin"})),
        ("slack_dm", serde_json::json!({"user": "Robin"})),
        ("jira_get_issue", serde_json::json!({"key": "AD-1"})),
        ("jira_search", serde_json::json!({})),
        ("search_mail", serde_json::json!({})),
        ("list_meetings", serde_json::json!({})),
        ("list_todos", serde_json::json!({})),
        ("get_day", serde_json::json!({})),
        ("search_memory", serde_json::json!({})),
        ("list_prs", serde_json::json!({})),
        ("get_time", serde_json::json!({})),
        ("find_by_name", serde_json::json!({"text": "the auth task"})),
        ("status", serde_json::json!({})),
    ] {
        let w = work(tool, &args, &people);
        v.extend(doing(&w));
        v.extend(slow(&w));
        v.extend(still(1, Some(&w)));
    }
    v.extend(still(0, None));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn people() -> Vec<String> {
        vec!["Robin Stone".to_string(), "Jazer Ross".into()]
    }

    #[test]
    fn host_lines_name_what_is_running() {
        let w = work(
            "search_slack",
            &json!({"person": "Robin", "since": "today"}),
            &people(),
        );
        assert_eq!(
            w,
            Work {
                family: "slack",
                object: "Robin's messages".into()
            }
        );
        assert!(doing(&w).contains(&"Reading Robin's messages.".to_string()));
        assert_eq!(
            work("jira_get_issue", &json!({"key": "td-74"}), &people()).object,
            "TD-74"
        );
        assert_eq!(
            work("jira_my_issues", &json!({}), &people()).object,
            "your sprint"
        );
        assert_eq!(
            slow(&work("jira_search", &json!({}), &people()))[0],
            "Jira's slow today."
        );
        let s = still(1, Some(&w));
        assert!(s[0].contains("Robin's messages"), "{s:?}");
        assert_eq!(
            found(&w, r#"{"messages": [{"t":1},{"t":2},{"t":3}]}"#).as_deref(),
            Some("Three messages from Robin so far.")
        );
        assert_eq!(
            found(&w, r#"{"said": "Five open todos.", "count": 5}"#).as_deref(),
            Some("Five open todos.")
        );
        assert_eq!(found(&w, "not json"), None);
    }
}
