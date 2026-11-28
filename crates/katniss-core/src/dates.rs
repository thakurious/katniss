//! Due dates from words (PLAN A7.1: date only, no times): `fri`, `tomorrow`, `+3d`, `next week`,
//! `2026-11-21`, `21 nov`. Used by `katniss todo add` and by Katniss's `+ text fri`.

use chrono::{Datelike, Duration, NaiveDate};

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
    if w.len() < 3 {
        return None;
    }
    WEEKDAYS
        .iter()
        .position(|d| d.starts_with(w))
        .map(|i| i as i64)
}

fn day_number(w: &str) -> Option<u32> {
    w.trim_end_matches(|c: char| c.is_alphabetic())
        .parse::<u32>()
        .ok()
        .filter(|d| (1..=31).contains(d))
}

/// The date a phrase names, relative to `today`. A weekday is its next occurrence (today's own name
/// means a week from today); a day and month already past this year mean next year.
pub fn parse_phrase(phrase: &str, today: NaiveDate) -> Option<NaiveDate> {
    let p = phrase.trim().to_lowercase();
    let words: Vec<&str> = p.split_whitespace().collect();
    match words.as_slice() {
        [] => None,
        ["today" | "tod" | "eod"] => Some(today),
        ["tomorrow" | "tmrw" | "tom" | "tmr"] => Some(today + Duration::days(1)),
        ["next", "week"] => Some(next_weekday(today, 0)),
        ["this", "week"] | ["eow"] | ["end", "of", "week"] => {
            let fri = 4 - i64::from(today.weekday().num_days_from_monday());
            Some(today + Duration::days(fri.max(0)))
        }
        ["next", "month"] => {
            let (y, m) = if today.month() == 12 {
                (today.year() + 1, 1)
            } else {
                (today.year(), today.month() + 1)
            };
            NaiveDate::from_ymd_opt(y, m, 1)
        }
        ["next", d] => weekday_of(d).map(|w| next_weekday(today, w) + Duration::days(0)),
        [w] if w.starts_with('+') => {
            let body = &w[1..];
            let (n, unit) = body.split_at(
                body.find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(body.len()),
            );
            let n: i64 = n.parse().ok()?;
            match unit {
                "" | "d" => Some(today + Duration::days(n)),
                "w" => Some(today + Duration::weeks(n)),
                _ => None,
            }
        }
        [w] if NaiveDate::parse_from_str(w, "%Y-%m-%d").is_ok() => {
            NaiveDate::parse_from_str(w, "%Y-%m-%d").ok()
        }
        [w] => weekday_of(w).map(|d| next_weekday(today, d)),
        [a, b] => {
            let (d, m) = match (day_number(a), month_of(b)) {
                (Some(d), Some(m)) => (d, m),
                _ => match (month_of(a), day_number(b)) {
                    (Some(m), Some(d)) => (d, m),
                    _ => return None,
                },
            };
            let this = NaiveDate::from_ymd_opt(today.year(), m, d)?;
            if this >= today {
                Some(this)
            } else {
                NaiveDate::from_ymd_opt(today.year() + 1, m, d)
            }
        }
        _ => None,
    }
}

/// The next `weekday` (0 = Monday) strictly after `today`.
fn next_weekday(today: NaiveDate, weekday: i64) -> NaiveDate {
    let cur = i64::from(today.weekday().num_days_from_monday());
    let ahead = (weekday - cur).rem_euclid(7);
    today + Duration::days(if ahead == 0 { 7 } else { ahead })
}

/// Splits a trailing due date off a todo's text: `send invoice to ronan by fri` →
/// (`send invoice to ronan`, Friday). Only the last one to three words are tried, so a date word in the
/// middle of a sentence stays text.
pub fn split_trailing(text: &str, today: NaiveDate) -> (String, Option<NaiveDate>) {
    let words: Vec<&str> = text.split_whitespace().collect();
    for take in (1..=3.min(words.len())).rev() {
        // Keep at least one word of text.
        if take >= words.len() {
            continue;
        }
        let cut = words.len() - take;
        if let Some(d) = parse_phrase(&words[cut..].join(" "), today) {
            let mut head = &words[..cut];
            if let Some(last) = head.last() {
                if matches!(
                    last.to_lowercase().as_str(),
                    "by" | "due" | "on" | "before" | "until"
                ) {
                    head = &head[..head.len() - 1];
                }
            }
            if head.is_empty() {
                continue;
            }
            return (head.join(" "), Some(d));
        }
    }
    (words.join(" "), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Monday 2026-11-23.
    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 23).unwrap()
    }

    fn d(y: i32, m: u32, day: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(y, m, day)
    }

    #[test]
    fn words_become_dates() {
        let t = today();
        assert_eq!(parse_phrase("today", t), Some(t));
        assert_eq!(parse_phrase("Tomorrow", t), d(2026, 11, 24));
        assert_eq!(parse_phrase("fri", t), d(2026, 11, 27));
        assert_eq!(parse_phrase("friday", t), d(2026, 11, 27));
        // Today's own weekday means next week's.
        assert_eq!(parse_phrase("mon", t), d(2026, 11, 30));
        assert_eq!(parse_phrase("next week", t), d(2026, 11, 30));
        assert_eq!(parse_phrase("eow", t), d(2026, 11, 27));
        assert_eq!(parse_phrase("+3d", t), d(2026, 11, 26));
        assert_eq!(parse_phrase("+2w", t), d(2026, 12, 7));
        assert_eq!(parse_phrase("2026-12-01", t), d(2026, 12, 1));
        assert_eq!(parse_phrase("21 nov", t), d(2027, 11, 21));
        assert_eq!(parse_phrase("nov 28", t), d(2026, 11, 28));
        assert_eq!(parse_phrase("next month", t), d(2026, 12, 1));
        assert_eq!(parse_phrase("banana", t), None);
        assert_eq!(parse_phrase("", t), None);
    }

    #[test]
    fn a_trailing_date_leaves_the_text() {
        let t = today();
        assert_eq!(
            split_trailing("send invoice to ronan fri", t),
            ("send invoice to ronan".into(), d(2026, 11, 27))
        );
        assert_eq!(
            split_trailing("send invoice by tomorrow", t),
            ("send invoice".into(), d(2026, 11, 24))
        );
        assert_eq!(
            split_trailing("review PR due next week", t),
            ("review PR".into(), d(2026, 11, 30))
        );
        assert_eq!(
            split_trailing("book venue 12 dec", t),
            ("book venue".into(), d(2026, 12, 12))
        );
    }

    #[test]
    fn a_date_word_in_the_middle_or_alone_stays_text() {
        let t = today();
        assert_eq!(
            split_trailing("friday standup notes", t),
            ("friday standup notes".into(), None)
        );
        assert_eq!(split_trailing("fri", t), ("fri".into(), None));
        assert_eq!(
            split_trailing("fix the may release", t),
            ("fix the may release".into(), None)
        );
    }
}
