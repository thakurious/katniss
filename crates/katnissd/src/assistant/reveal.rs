//! Her words on the console as they are heard (D57 (1)): when a turn speaks, the console shows her text only as far as
//! her voice has got. Each sentence she says is found in the text on screen (the text and the line said differ only in
//! spaces and markup), and the text is shown to the end of the word being said; a sentence not yet started holds back
//! everything after it. Words her voice doesn't say (past the spoken part, a sentence it skipped) show once the turn
//! has its answer and nothing of it is left to say. The panel types the shown part in and fades it.

use std::time::{Duration, Instant};

use super::mouth::Track;

/// A sentence queued this long without its voice starting shows anyway: a stuck voice never hides her answer.
pub const STUCK: Duration = Duration::from_secs(12);

/// Her pace (characters a second) for a line whose audio the player doesn't follow (a voice with no level stream).
const CHARS_PER_SEC: f64 = super::mouth::CHARS_PER_SEC;

/// One of her sentences as the console sees it: its words, how many characters of it were heard, and whether it is
/// over (said, cut, dropped, silent or stuck).
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    pub text: String,
    pub chars: usize,
    pub over: bool,
}

/// How far a queued sentence has been heard, now.
pub fn heard(text: &str, track: &Track, now: Instant) -> Heard {
    let p = track.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let len = text.chars().count();
    let (chars, over) = if p.ended {
        (len, true)
    } else if let Some(st) = p.started {
        let by_levels = p.heard_line.and_then(|(id, off)| {
            crate::levels::heard_of_at(id, now).map(|(n, whole)| {
                if whole {
                    len
                } else {
                    n.saturating_sub(off).min(len)
                }
            })
        });
        let n = by_levels.unwrap_or_else(|| {
            // No audio to follow (a test's paced voice): her pace from when it started.
            ((now.saturating_duration_since(st).as_secs_f64() * CHARS_PER_SEC) as usize).min(len)
        });
        (n, false)
    } else {
        let stuck = p
            .queued
            .is_some_and(|q| now.saturating_duration_since(q) > STUCK);
        (if stuck { len } else { 0 }, stuck)
    };
    Heard {
        text: text.to_string(),
        chars,
        over,
    }
}

/// Characters that differ between the text shown and the line said (`assistant::spoken` drops them), and spaces.
fn skipped(c: char) -> bool {
    c.is_whitespace() || matches!(c, '*' | '_' | '`' | '#' | '>' | '|')
}

/// The text's characters that count, with where each is in the text (in characters).
fn norm(s: &str) -> Vec<(char, usize)> {
    s.chars()
        .enumerate()
        .filter(|(_, c)| !skipped(*c))
        .flat_map(|(i, c)| c.to_lowercase().map(move |l| (l, i)))
        .collect()
}

fn find(hay: &[(char, usize)], needle: &[(char, usize)], from: usize) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| {
        hay[i..i + needle.len()]
            .iter()
            .zip(needle)
            .all(|(a, b)| a.0 == b.0)
    })
}

/// How much of `lede` may show (characters), given her sentences in the order said. `finished`: the turn has its
/// answer (nothing more will be written).
pub fn shown(lede: &str, lines: &[Heard], finished: bool) -> usize {
    let total = lede.chars().count();
    let chars: Vec<char> = lede.chars().collect();
    let hay = norm(lede);
    let mut cursor = 0usize;
    let mut upto = 0usize;
    let mut all_over = true;
    for l in lines {
        all_over &= l.over;
        let needle = norm(&l.text);
        let Some(at) = find(&hay, &needle, cursor) else {
            // Not on screen (a step said before her tools, her acknowledgement): it holds nothing back.
            continue;
        };
        let end = hay[at + needle.len() - 1].1 + 1;
        if l.over {
            upto = end;
            cursor = at + needle.len();
            continue;
        }
        if l.chars == 0 {
            // Not heard yet: nothing from here on shows.
            return upto;
        }
        // Part of it heard: the same characters on screen (spaces and markup aside), out to the end of the word being said.
        let said: String = l.text.chars().take(l.chars).collect();
        let k = norm(&said).len().clamp(1, needle.len());
        let mut e = hay[at + k - 1].1 + 1;
        while e < end && !chars[e].is_whitespace() {
            e += 1;
        }
        return e.max(upto);
    }
    if finished && all_over {
        total
    } else {
        upto
    }
}

/// The timeline the console follows (A29): when, from the audio already queued for the player, more of `lede` may show,
/// as `[unix ms, UTF-16 units]` points after now (up to `ahead`). Each point is the moment a queued frame is heard, fixed
/// once queued, so a timeline computed again is the same until a word passes or more audio comes. `heard` gives her
/// sentences as heard at a moment; `finished` as for [`shown`].
pub fn plan(
    lede: &str,
    heard: impl Fn(Instant) -> Vec<Heard>,
    finished: bool,
    ahead: Duration,
) -> Vec<(i64, usize)> {
    let now = Instant::now();
    let mut last = utf16(lede, shown(lede, &heard(now), finished));
    let mut out = Vec::new();
    for at in crate::levels::queued_moments(now + ahead) {
        if at <= now {
            continue;
        }
        let n = utf16(lede, shown(lede, &heard(at), finished));
        if n > last {
            out.push((crate::levels::unix_ms(at), n));
            last = n;
        }
    }
    out
}

/// `shown`'s characters as the panel counts them (UTF-16 code units, JavaScript's string length).
pub fn utf16(lede: &str, chars: usize) -> usize {
    lede.chars().take(chars).map(char::len_utf16).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(text: &str, chars: usize, over: bool) -> Heard {
        Heard {
            text: text.into(),
            chars,
            over,
        }
    }

    const LEDE: &str = "Three are in progress. The **pacing report** is late.\nAsk me to move it.";

    #[test]
    fn nothing_shows_before_her_voice_starts() {
        let lines = [h("Three are in progress.", 0, false)];
        assert_eq!(shown(LEDE, &lines, false), 0);
        assert_eq!(shown(LEDE, &[], false), 0, "written, not yet said");
    }

    #[test]
    fn a_sentence_shows_to_the_word_being_said() {
        let lines = [h("Three are in progress.", 7, false)];
        // "Three a" heard: out to the end of "are".
        assert_eq!(&LEDE[..shown(LEDE, &lines, false)], "Three are");
    }

    #[test]
    fn said_sentences_show_whole_and_the_next_one_waits_for_its_voice() {
        let lines = [
            h("Three are in progress.", 22, true),
            h("The pacing report is late.", 0, false),
        ];
        assert_eq!(
            &LEDE[..shown(LEDE, &lines, false)],
            "Three are in progress."
        );
        let lines = [
            h("Three are in progress.", 22, true),
            h("The pacing report is late.", 26, true),
        ];
        // The markup and the line break don't stop it; the unsaid last sentence waits for the turn's end.
        assert_eq!(
            &LEDE[..shown(LEDE, &lines, false)],
            "Three are in progress. The **pacing report** is late."
        );
        assert_eq!(shown(LEDE, &lines, true), LEDE.chars().count());
    }

    #[test]
    fn a_line_not_on_screen_holds_nothing_back() {
        let lines = [
            h("Let me check Jira.", 18, true),
            h("Three are in progress.", 22, true),
        ];
        assert_eq!(
            &LEDE[..shown(LEDE, &lines, false)],
            "Three are in progress."
        );
        // Still playing and not on screen: skipped.
        let lines = [h("Let me check Jira.", 3, false)];
        assert_eq!(shown(LEDE, &lines, true), 0, "her answer isn't said yet");
    }

    #[test]
    fn a_turn_that_ends_with_everything_said_shows_all_of_it() {
        assert_eq!(shown(LEDE, &[], true), LEDE.chars().count());
        let lines = [h("Three are in progress.", 4, false)];
        assert_eq!(
            &LEDE[..shown(LEDE, &lines, true)],
            "Three",
            "still being said"
        );
    }

    #[test]
    fn the_panel_counts_in_utf16() {
        assert_eq!(utf16("a😀b", 2), 3);
        assert_eq!(utf16("abc", 2), 2);
    }

    #[test]
    fn a_stuck_voice_shows_the_sentence() {
        let t: Track = Default::default();
        t.lock().unwrap().queued = Some(Instant::now() - STUCK - Duration::from_secs(1));
        let x = heard("Hi there.", &t, Instant::now());
        assert!(x.over && x.chars == 9);
        let t: Track = Default::default();
        t.lock().unwrap().queued = Some(Instant::now());
        assert_eq!(heard("Hi there.", &t, Instant::now()).chars, 0);
    }
}
