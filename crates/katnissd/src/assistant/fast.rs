//! Requests that need no model (PLAN A17.3's fast path): a small grammar whose certain matches run at once, all in
//! the local class (or her own Stop and Undo). This is how a timer meets A10's ≤ 3 s. Anything less than certain goes to
//! the model: "set a timer" with no length, "remind me at four", "stop the timer" (which one?) are not matched here.

use katniss_core::capabilities::Target;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum Fast {
    /// One op, run as the person asked it.
    Run {
        target: Target,
        op: &'static str,
        params: Value,
        /// What she says when it worked (the op's own `said` wins).
        said: String,
    },
    /// "Undo that": the last thing she changed in this conversation.
    Undo,
    /// "Stop", "never mind": stop talking and end the turn.
    Stop,
}

fn number(w: &str) -> Option<i64> {
    if let Ok(n) = w.parse::<i64>() {
        return Some(n);
    }
    const WORDS: &[(&str, i64)] = &[
        ("a", 1),
        ("an", 1),
        ("one", 1),
        ("two", 2),
        ("three", 3),
        ("four", 4),
        ("five", 5),
        ("six", 6),
        ("seven", 7),
        ("eight", 8),
        ("nine", 9),
        ("ten", 10),
        ("eleven", 11),
        ("twelve", 12),
        ("fifteen", 15),
        ("twenty", 20),
        ("thirty", 30),
        ("forty", 40),
        ("forty-five", 45),
        ("fifty", 50),
        ("sixty", 60),
        ("ninety", 90),
    ];
    WORDS.iter().find(|(k, _)| *k == w).map(|(_, n)| *n)
}

fn unit(w: &str) -> Option<i64> {
    Some(match w {
        "s" | "sec" | "secs" | "second" | "seconds" => 1,
        "m" | "min" | "mins" | "minute" | "minutes" => 60,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
        _ => return None,
    })
}

/// A length said in words, all of it: "25 minutes", "an hour", "1 hour 30 minutes", "half an hour", "25m", "an hour
/// and a half". `None` unless every word is part of it.
pub fn duration(text: &str) -> Option<i64> {
    let t = text.trim().to_lowercase().replace('-', " ");
    if t == "half an hour" || t == "half hour" {
        return Some(1800);
    }
    let words: Vec<&str> = t.split_whitespace().filter(|w| *w != "and").collect();
    let mut total = 0;
    let mut i = 0;
    let mut any = false;
    while i < words.len() {
        let w = words[i];
        // "25m", "1h"
        if let Some(pos) = w.find(|c: char| c.is_ascii_alphabetic()).filter(|&p| p > 0) {
            let (n, u) = w.split_at(pos);
            total += n.parse::<i64>().ok()? * unit(u)?;
            i += 1;
            any = true;
            continue;
        }
        if w == "a" && words.get(i + 1) == Some(&"half") && any {
            // "an hour and a half": half of the last unit said
            let last = unit(words[i - 1])?;
            total += last / 2;
            i += 2;
            continue;
        }
        let mut n = number(w)?;
        // "twenty five"
        if let Some(m) = words
            .get(i + 1)
            .and_then(|x| number(x))
            .filter(|m| *m < 10 && n >= 20)
        {
            n += m;
            i += 1;
        }
        let u = unit(words.get(i + 1)?)?;
        total += n * u;
        i += 2;
        any = true;
    }
    (any && total > 0 && total <= 24 * 3600).then_some(total)
}

fn seconds_in_words(s: i64) -> String {
    let (h, m, sec) = (s / 3600, s % 3600 / 60, s % 60);
    let part = |n: i64, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    let mut out = Vec::new();
    if h > 0 {
        out.push(part(h, "hour"));
    }
    if m > 0 {
        out.push(part(m, "minute"));
    }
    if sec > 0 {
        out.push(part(sec, "second"));
    }
    out.join(" ")
}

/// The fast-path action for a cleaned request, if it is certain.
pub fn parse(text: &str) -> Option<Fast> {
    let mut t = text
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_lowercase()
        .replace(',', "");
    for lead in [
        "katniss ",
        "hey katniss ",
        "please ",
        "can you ",
        "could you ",
    ] {
        if let Some(r) = t.strip_prefix(lead) {
            t = r.to_string();
        }
    }
    let t = t.strip_suffix(" please").unwrap_or(&t).trim().to_string();
    match t.as_str() {
        "stop" | "stop talking" | "be quiet" | "quiet" | "never mind" | "nevermind" | "cancel"
        | "cancel that" | "forget it" => return Some(Fast::Stop),
        "undo" | "undo that" | "undo it" | "take that back" | "put it back" => {
            return Some(Fast::Undo)
        }
        "start recording"
        | "record this call"
        | "record the call"
        | "record this meeting"
        | "start recording this call"
        | "start recording the call" => {
            return Some(Fast::Run {
                target: Target::Katniss,
                op: "meeting_start",
                params: json!({}),
                said: "Recording.".into(),
            })
        }
        "stop recording" | "stop the recording" | "stop recording the call" => {
            return Some(Fast::Run {
                target: Target::Katniss,
                op: "meeting_stop",
                params: json!({}),
                said: "Stopped recording.".into(),
            })
        }
        _ => {}
    }
    // "set a 25 minute timer for tea", "start a timer for an hour", "timer for 10 minutes"
    let rest = [
        "set a ",
        "set an ",
        "start a ",
        "start an ",
        "set me a ",
        "set ",
        "start ",
        "",
    ]
    .iter()
    .find_map(|p| t.strip_prefix(p))?;
    let (len, label) = if let Some(r) = rest.strip_prefix("timer for ") {
        match r.split_once(" for ") {
            Some((a, b)) => (a.to_string(), b.to_string()),
            None => (r.to_string(), String::new()),
        }
    } else if let Some((a, b)) = rest.split_once(" timer") {
        let b = b.trim();
        let label = b.strip_prefix("for ").unwrap_or(b);
        if !b.is_empty() && !b.starts_with("for ") {
            return None;
        }
        (a.to_string(), label.to_string())
    } else {
        return None;
    };
    let seconds = duration(&len)?;
    let label = label.trim().to_string();
    let said = if label.is_empty() {
        format!("Timer set for {}.", seconds_in_words(seconds))
    } else {
        format!("Timer set for {}: {label}.", seconds_in_words(seconds))
    };
    let mut params = json!({"seconds": seconds});
    if !label.is_empty() {
        params["label"] = json!(label);
    }
    Some(Fast::Run {
        target: Target::Panel,
        op: "timer_start",
        params,
        said,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_in_words_are_read_whole_or_not_at_all() {
        assert_eq!(duration("25 minutes"), Some(1500));
        assert_eq!(duration("twenty five minutes"), Some(1500));
        assert_eq!(duration("an hour"), Some(3600));
        assert_eq!(duration("1 hour 30 minutes"), Some(5400));
        assert_eq!(duration("an hour and a half"), Some(5400));
        assert_eq!(duration("half an hour"), Some(1800));
        assert_eq!(duration("25m"), Some(1500));
        assert_eq!(duration("90 seconds"), Some(90));
        assert_eq!(duration("a while"), None);
        assert_eq!(duration("25"), None, "no unit, not certain");
        assert_eq!(duration("3 days"), None);
    }

    #[test]
    fn only_certain_requests_take_the_fast_path() {
        let timer = |t: &str| match parse(t) {
            Some(Fast::Run {
                op: "timer_start",
                params,
                said,
                ..
            }) => Some((params, said)),
            _ => None,
        };
        let (p, said) = timer("Set a 25 minute timer for tea.").unwrap();
        assert_eq!(p, json!({"seconds": 1500, "label": "tea"}));
        assert_eq!(said, "Timer set for 25 minutes: tea.");
        assert_eq!(
            timer("start a timer for an hour").unwrap().0,
            json!({"seconds": 3600})
        );
        assert_eq!(
            timer("Katniss, set a timer for 10 minutes for the pasta")
                .unwrap()
                .0,
            json!({"seconds": 600, "label": "the pasta"})
        );
        for t in [
            "set a timer",
            "remind me at four",
            "stop the timer",
            "what timers are running",
            "set a timer for a while",
            "mark the task for the authentication feature done",
            "the timer for tea went off, log it",
        ] {
            assert_eq!(parse(t), None, "{t}");
        }
        assert_eq!(parse("Stop."), Some(Fast::Stop));
        assert_eq!(parse("undo that"), Some(Fast::Undo));
        assert!(matches!(
            parse("start recording"),
            Some(Fast::Run {
                op: "meeting_start",
                ..
            })
        ));
    }
}
