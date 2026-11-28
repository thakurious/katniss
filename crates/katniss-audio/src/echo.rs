//! Echo removal (PLAN A6.5): on laptop speakers the microphone hears the remote voice, so the `me` track
//! contains a copy of what `them` said. Where a `me` line overlaps a `them` line in time and the two read
//! almost the same, the `me` copy is dropped. Pure.

use crate::whisper::Piece;

pub const THRESHOLD: f64 = 0.8;
/// Longest text compared; longer lines are cut so the comparison stays cheap.
const MAX_CHARS: usize = 400;

fn norm(s: &str) -> Vec<char> {
    let mut out = Vec::new();
    for w in s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(w.chars().flat_map(char::to_lowercase));
    }
    out.truncate(MAX_CHARS);
    out
}

/// 1 − (edit distance / longer length), over lower-cased words: 1.0 is identical, 0.0 unrelated.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (norm(a), norm(b));
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 0.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur.push(sub.min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    1.0 - prev[b.len()] as f64 / longest as f64
}

/// How much of `a`'s words `b` contains, 0..1.
fn contained(a: &[String], b: &std::collections::HashSet<String>) -> f64 {
    if a.is_empty() {
        return 0.0;
    }
    a.iter().filter(|w| b.contains(*w)).count() as f64 / a.len() as f64
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// A `me` line is the remote voice heard through the speakers when a `them` line overlaps it (within 2 s) and
/// either reads almost the same, or contains most of its words (the microphone hears it worse and shorter).
pub const CONTAINED: f64 = 0.6;

/// `me` without the lines that are echoes of `them`. Times in both are in the same clock.
pub fn drop_echo(me: Vec<Piece>, them: &[Piece]) -> Vec<Piece> {
    me.into_iter()
        .filter(|m| {
            let near: Vec<&Piece> = them
                .iter()
                .filter(|t| t.start_ms < m.end_ms + 2000 && m.start_ms < t.end_ms + 2000)
                .collect();
            if near
                .iter()
                .any(|t| similarity(&m.text, &t.text) > THRESHOLD)
            {
                return false;
            }
            let heard: std::collections::HashSet<String> =
                near.iter().flat_map(|t| words(&t.text)).collect();
            contained(&words(&m.text), &heard) < CONTAINED
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: i64, b: i64, t: &str) -> Piece {
        Piece {
            start_ms: a,
            end_ms: b,
            text: t.into(),
        }
    }

    #[test]
    fn similarity_ignores_case_and_punctuation() {
        assert!(similarity("We ship on Friday.", "we ship on friday") > 0.99);
        assert!(similarity("We ship on Friday", "ship Friday we") < 0.6);
        assert_eq!(similarity("", ""), 0.0);
        assert!(similarity("the mandate retry flow", "the mandate retry flaw") > 0.8);
    }

    #[test]
    fn a_shorter_garbled_copy_is_an_echo_too() {
        let them = vec![p(
            120_000,
            126_000,
            "I think some API token or something, some access token, not very sure about this",
        )];
        let me = vec![
            p(123_000, 124_000, "Some access token."),
            p(124_000, 125_500, "Not very sure about this."),
            p(125_000, 126_000, "Okay, send me the link."),
            p(200_000, 201_000, "Some access token."),
        ];
        let kept = drop_echo(me, &them);
        let texts: Vec<&str> = kept.iter().map(|k| k.text.as_str()).collect();
        assert_eq!(
            texts,
            ["Okay, send me the link.", "Some access token."],
            "only what nobody else said at that time stays"
        );
    }

    #[test]
    fn only_overlapping_near_copies_are_dropped() {
        let them = vec![p(10_000, 14_000, "We will ship the fix on Friday")];
        let me = vec![
            p(10_300, 14_200, "We will ship the fix on friday."),
            p(20_000, 22_000, "We will ship the fix on Friday"),
            p(11_000, 12_000, "Okay sounds good"),
        ];
        let kept = drop_echo(me, &them);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].start_ms, 20_000, "the same words later are my own");
        assert_eq!(kept[1].text, "Okay sounds good");
    }
}
