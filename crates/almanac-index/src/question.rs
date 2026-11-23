//! Reads a question the way Ask needs it (PLAN A5.2): project names, dates and kinds are filters; what
//! is left, without filler words, is the query. Deterministic, no model: "what did I do on ledger
//! last week" becomes project = ledger, last Monday to Sunday, query "do".

use almanac_core::day::DayClock;
use chrono::{Datelike, Duration, NaiveDate};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    /// The words that should match (filter phrases and filler removed).
    pub query: String,
    pub project_id: Option<i64>,
    /// `[since, until)` in epoch seconds.
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// `session`, `commit`, `pr`; empty = all.
    pub kinds: Vec<String>,
}

/// `(id, name, key)` of a project; its words are matched against the question.
pub type ProjectRef<'a> = (i64, &'a str, &'a str);

const FILLER: &[&str] = &[
    "a", "about", "all", "an", "and", "any", "are", "as", "at", "be", "been", "by", "can", "could",
    "did", "do", "does", "for", "from", "had", "has", "have", "how", "i", "in", "is", "it", "me",
    "my", "of", "on", "or", "should", "show", "tell", "that", "the", "this", "to", "was", "we",
    "were", "what", "when", "where", "which", "who", "why", "with", "would", "you", "last",
    "since", "ago", "past", "recent", "recently", "find", "give", "list", "did",
];

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn month_of(w: &str) -> Option<u32> {
    MONTHS
        .iter()
        .position(|m| *m == w || (w.len() == 3 && m.starts_with(w)))
        .map(|i| i as u32 + 1)
}

fn weekday_of(w: &str) -> Option<i64> {
    WEEKDAYS
        .iter()
        .position(|d| *d == w || (w.len() == 3 && d.starts_with(w)))
        .map(|i| i as i64)
}

fn last_day_of_month(y: i32, m: u32) -> NaiveDate {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).expect("month") - Duration::days(1)
}

/// The month `m` that has most recently started on or before `today`.
fn recent_month(today: NaiveDate, m: u32) -> (i32, u32) {
    if m <= today.month() {
        (today.year(), m)
    } else {
        (today.year() - 1, m)
    }
}

pub fn parse(question: &str, projects: &[ProjectRef<'_>], now: i64, clock: &DayClock) -> Parsed {
    let today = clock.day_of(now);
    let words: Vec<String> = question
        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let mut used = vec![false; words.len()];
    let mut out = Parsed::default();
    let mut range: Option<(NaiveDate, NaiveDate)> = None; // inclusive days

    // Kinds.
    for (i, w) in words.iter().enumerate() {
        let kind = match w.as_str() {
            "meeting" | "meetings" | "call" | "calls" => Some("meeting"),
            "pr" | "prs" => Some("pr"),
            "session" | "sessions" | "conversation" | "conversations" => Some("session"),
            "commit" | "commits" => Some("commit"),
            _ => None,
        };
        if let Some(k) = kind {
            used[i] = true;
            if !out.kinds.iter().any(|x| x == k) {
                out.kinds.push(k.to_string());
            }
        }
    }
    // "pull request(s)".
    for i in 0..words.len().saturating_sub(1) {
        if words[i] == "pull" && words[i + 1].starts_with("request") {
            used[i] = true;
            used[i + 1] = true;
            if !out.kinds.iter().any(|x| x == "pr") {
                out.kinds.push("pr".into());
            }
        }
    }

    // Dates, longest phrases first.
    let n = words.len();
    let at = |i: usize| words.get(i).map(String::as_str);
    let mut i = 0;
    while i < n {
        let w = words[i].as_str();
        let mut take = 0usize;
        let mut found: Option<(NaiveDate, NaiveDate)> = None;
        match w {
            "today" => {
                take = 1;
                found = Some((today, today));
            }
            "yesterday" => {
                take = 1;
                found = Some((today - Duration::days(1), today - Duration::days(1)));
            }
            "last" | "this" if at(i + 1) == Some("week") => {
                take = 2;
                let monday =
                    today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
                found = Some(if w == "this" {
                    (monday, today)
                } else {
                    (monday - Duration::days(7), monday - Duration::days(1))
                });
            }
            "last" | "this" if at(i + 1) == Some("month") => {
                take = 2;
                let first = today.with_day(1).expect("day 1");
                found = Some(if w == "this" {
                    (first, today)
                } else {
                    let prev_end = first - Duration::days(1);
                    (prev_end.with_day(1).expect("day 1"), prev_end)
                });
            }
            "last" | "past"
                if at(i + 1).is_some_and(|x| x.parse::<i64>().is_ok())
                    && at(i + 2).is_some_and(|u| u.starts_with("day") || u.starts_with("week")) =>
            {
                take = 3;
                let k: i64 = words[i + 1].parse().unwrap_or(0);
                let days = if words[i + 2].starts_with("week") {
                    k * 7
                } else {
                    k
                };
                found = Some((today - Duration::days(days - 1), today));
            }
            "since" if at(i + 1).and_then(weekday_of).is_some() => {
                take = 2;
                let target = weekday_of(&words[i + 1]).unwrap_or(0);
                let back =
                    (i64::from(today.weekday().num_days_from_monday()) - target).rem_euclid(7);
                found = Some((today - Duration::days(back), today));
            }
            "on" | "in" if at(i + 1).and_then(weekday_of).is_some() && w == "on" => {
                take = 2;
                let target = weekday_of(&words[i + 1]).unwrap_or(0);
                let back =
                    (i64::from(today.weekday().num_days_from_monday()) - target).rem_euclid(7);
                let d = today - Duration::days(if back == 0 { 7 } else { back });
                found = Some((d, d));
            }
            _ => {}
        }
        if take == 0 {
            // "12 nov", "nov 12", "on 12 nov 2026", "in october", "october 2026".
            let skip_prep = usize::from(matches!(w, "on" | "in" | "of"));
            let j = i + skip_prep;
            if let (Some(d), Some(m)) = (
                at(j)
                    .and_then(|x| {
                        x.trim_end_matches(|c: char| c.is_alphabetic())
                            .parse::<u32>()
                            .ok()
                    })
                    .filter(|d| (1..=31).contains(d)),
                at(j + 1).and_then(month_of),
            ) {
                let (y, _) = recent_month(today, m);
                let (y, extra) = match at(j + 2)
                    .and_then(|x| x.parse::<i32>().ok())
                    .filter(|y| (2000..2100).contains(y))
                {
                    Some(yy) => (yy, 1),
                    None => (y, 0),
                };
                if let Some(date) = NaiveDate::from_ymd_opt(y, m, d) {
                    take = skip_prep + 2 + extra;
                    found = Some((date, date));
                }
            } else if let (Some(m), Some(d)) = (
                at(j).and_then(month_of),
                at(j + 1)
                    .and_then(|x| {
                        x.trim_end_matches(|c: char| c.is_alphabetic())
                            .parse::<u32>()
                            .ok()
                    })
                    .filter(|d| (1..=31).contains(d)),
            ) {
                let (y, _) = recent_month(today, m);
                if let Some(date) = NaiveDate::from_ymd_opt(y, m, d) {
                    take = skip_prep + 2;
                    found = Some((date, date));
                }
            } else if let Some(m) = at(j).and_then(month_of).filter(|_| {
                // A bare month word needs "in"/"of" before it or a year after it ("may" is a verb).
                skip_prep > 0 || at(j + 1).is_some_and(|x| x.parse::<i32>().is_ok())
            }) {
                let (mut y, _) = recent_month(today, m);
                let mut len = skip_prep + 1;
                if let Some(yy) = at(j + 1)
                    .and_then(|x| x.parse::<i32>().ok())
                    .filter(|y| (2000..2100).contains(y))
                {
                    y = yy;
                    len += 1;
                }
                take = len;
                found = Some((
                    NaiveDate::from_ymd_opt(y, m, 1).expect("month"),
                    last_day_of_month(y, m),
                ));
            }
        }
        if take > 0 {
            for u in used.iter_mut().skip(i).take(take) {
                *u = true;
            }
            if let Some(f) = found {
                range = Some(match range {
                    Some((a, b)) => (a.min(f.0), b.max(f.1)),
                    None => f,
                });
            }
            i += take;
        } else {
            i += 1;
        }
    }
    if let Some((a, b)) = range {
        out.since = Some(clock.bounds(a).0);
        out.until = Some(clock.bounds(b).1);
    }

    // A project: the longest project name (or key's last segment) that appears among the words.
    let mut best: Option<(usize, usize, i64, usize)> = None; // (len chars, start, id, word count)
    for &(id, name, key) in projects {
        let tail = key.rsplit('/').next().unwrap_or(key);
        for label in [name, tail] {
            let pw: Vec<String> = label
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect();
            if pw.is_empty() || pw.iter().map(String::len).sum::<usize>() < 3 {
                continue;
            }
            for s in 0..words.len().saturating_sub(pw.len() - 1) {
                if words[s..s + pw.len()] == pw[..] && !used[s..s + pw.len()].iter().any(|u| *u) {
                    let len: usize = pw.iter().map(String::len).sum();
                    if best.is_none_or(|b| len > b.0) {
                        best = Some((len, s, id, pw.len()));
                    }
                }
            }
        }
    }
    if let Some((_, s, id, count)) = best {
        out.project_id = Some(id);
        for u in used.iter_mut().skip(s).take(count) {
            *u = true;
        }
    }

    let rest: Vec<&str> = words
        .iter()
        .enumerate()
        .filter(|(i, w)| !used[*i] && !FILLER.contains(&w.as_str()))
        .map(|(_, w)| w.as_str())
        .collect();
    out.query = rest.join(" ");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;
    use chrono_tz::Asia::Kolkata;

    fn clock() -> DayClock {
        DayClock::new(Kolkata, NaiveTime::from_hms_opt(4, 0, 0).unwrap())
    }

    /// Monday 2026-11-23, 15:00 local.
    fn now() -> i64 {
        clock()
            .bounds(NaiveDate::from_ymd_opt(2026, 11, 23).unwrap())
            .0
            + 11 * 3600
    }

    const PROJECTS: &[ProjectRef<'static>] = &[
        (1, "ledger", "github.com/o/ledger"),
        (2, "acme platform", "github.com/o/acme-platform"),
        (3, "almanac", "github.com/o/almanac"),
    ];

    fn day(y: i32, m: u32, d: u32) -> i64 {
        clock().bounds(NaiveDate::from_ymd_opt(y, m, d).unwrap()).0
    }

    #[test]
    fn filler_goes_and_the_topic_stays() {
        let p = parse("when did I build the clipboard grid", &[], now(), &clock());
        assert_eq!(p.query, "build clipboard grid");
        assert_eq!((p.since, p.until, p.project_id), (None, None, None));
    }

    #[test]
    fn relative_dates_become_ranges() {
        let c = clock();
        let p = parse("what did I do yesterday", &[], now(), &c);
        assert_eq!(
            (p.since, p.until),
            (Some(day(2026, 11, 22)), Some(day(2026, 11, 23)))
        );
        assert_eq!(p.query, "");
        // Today is Monday: last week is Mon 16 to Sun 22.
        let p = parse("payco mandates last week", &[], now(), &c);
        assert_eq!(
            (p.since, p.until),
            (Some(day(2026, 11, 16)), Some(day(2026, 11, 23)))
        );
        assert_eq!(p.query, "payco mandates");
        let p = parse("since friday", &[], now(), &c);
        assert_eq!(
            (p.since, p.until),
            (Some(day(2026, 11, 20)), Some(day(2026, 11, 24)))
        );
        let p = parse("in the last 3 days", &[], now(), &c);
        assert_eq!(
            (p.since, p.until),
            (Some(day(2026, 11, 21)), Some(day(2026, 11, 24)))
        );
    }

    #[test]
    fn named_dates_and_months() {
        let c = clock();
        let p = parse("what happened on 12 nov", &[], now(), &c);
        assert_eq!(
            (p.since, p.until),
            (Some(day(2026, 11, 12)), Some(day(2026, 11, 13)))
        );
        let p = parse("work on nov 12th", &[], now(), &c);
        assert_eq!(p.since, Some(day(2026, 11, 12)));
        // A month after today's month is last year's.
        let p = parse("mandates in october", &[], now(), &c);
        assert_eq!(
            (p.since, p.until),
            (Some(day(2026, 10, 1)), Some(day(2026, 11, 1)))
        );
        let p = parse("what happened in december", &[], now(), &c);
        assert_eq!(
            (p.since, p.until),
            (Some(day(2025, 12, 1)), Some(day(2026, 1, 1)))
        );
        // "may" alone is a verb.
        let p = parse("what may break", &[], now(), &c);
        assert_eq!(p.since, None);
        assert_eq!(p.query, "may break");
    }

    #[test]
    fn projects_and_kinds_are_filters_not_query_words() {
        let p = parse("ledger PRs about auth", PROJECTS, now(), &clock());
        assert_eq!(p.project_id, Some(1));
        assert_eq!(p.kinds, vec!["pr"]);
        assert_eq!(p.query, "auth");
        let p = parse(
            "meetings about acme platform billing",
            PROJECTS,
            now(),
            &clock(),
        );
        assert_eq!(p.project_id, Some(2));
        assert_eq!(p.kinds, vec!["meeting"]);
        assert_eq!(p.query, "billing");
        let p = parse("pull requests merged", PROJECTS, now(), &clock());
        assert_eq!(p.kinds, vec!["pr"]);
        assert_eq!(p.query, "merged");
    }

    #[test]
    fn a_ticket_key_stays_in_the_query() {
        let p = parse("what is AD-2404 about", &[], now(), &clock());
        assert_eq!(p.query, "ad-2404");
    }
}
