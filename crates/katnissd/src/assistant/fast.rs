//! Requests that need no model (PLAN A17.3's fast path): a small grammar whose certain matches run at once, all in
//! the local class (or her own Stop and Undo). This is how a timer meets A10's ≤ 3 s. Anything less than certain goes to
//! the model: "set a timer" with no length, "remind me at four", "stop the timer" (which one?) are not matched here.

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
}
