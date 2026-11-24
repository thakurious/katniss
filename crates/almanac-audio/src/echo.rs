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

/// `me` without the lines that are echoes of `them`. Times in both are in the same clock.
pub fn drop_echo(me: Vec<Piece>, them: &[Piece]) -> Vec<Piece> {
    me.into_iter()
        .filter(|m| {
            !them.iter().any(|t| {
                t.start_ms < m.end_ms + 1500
                    && m.start_ms < t.end_ms + 1500
                    && similarity(&m.text, &t.text) > THRESHOLD
            })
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
