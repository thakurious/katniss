//! Her words as they stream (stages 1 and 2 of `docs/research/making-katniss-sound-human`): the model's text arrives a
//! few tokens at a time; whole sentences go to her voice as soon as they are complete, so the first one plays while the
//! rest is written. Each spoken part may start with a mood tag from a closed set (`[calm]`, `[pleased]`, …), which is
//! checked and stripped here and never spoken. A line is not said twice in a turn: one that mostly repeats what she
//! has already said (her acknowledgement, a host line, the question already asked) is shown but not spoken.

use katniss_core::voices;

/// One sentence ready to be said, with its mood (a known one, or none).
#[derive(Debug, Clone, PartialEq)]
pub struct Sentence {
    pub text: String,
    pub mood: Option<&'static str>,
}

/// Strips leading `[mood]` tags: the last known one wins, unknown ones are dropped (and noted as `None`).
pub fn strip_mood(text: &str) -> (Option<&'static str>, String) {
    let mut rest = text.trim_start();
    let mut mood = None;
    while let Some(r) = rest.strip_prefix('[') {
        let Some(end) = r.find(']') else { break };
        let tag = r[..end].trim().to_lowercase();
        // A sound ("[sigh]") is part of what is said, not a mood: it stays.
        if tag.len() > 20 || tag.contains(' ') || voices::is_sound(&tag) {
            break;
        }
        if let Some(m) = voices::MOODS.iter().find(|m| **m == tag) {
            mood = Some(*m);
        }
        rest = r[end + 1..].trim_start();
    }
    (mood, rest.to_string())
}

/// Removes every `[mood]`-like tag anywhere in a text, except her sounds (`voices::SOUNDS`), which [`sounds`] decides
/// on later.
pub fn untag(text: &str) -> String {
    tags_out(text, true)
}

/// Removes every tag, sounds too: the words as shown on the screen and kept.
pub fn plain(text: &str) -> String {
    let t = tags_out(text, false);
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn tags_out(text: &str, keep_sounds: bool) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        let (before, after) = rest.split_at(i);
        out.push_str(before);
        let tag = after[1..]
            .find(']')
            .map(|j| (j, after[1..1 + j].trim().to_lowercase()));
        match tag {
            Some((j, t)) if keep_sounds && voices::is_sound(&t) => {
                out.push_str(&after[..2 + j]);
                rest = &after[2 + j..];
            }
            Some((j, t)) if voices::is_sound(&t) => {
                rest = after[2 + j..].trim_start_matches(' ');
            }
            Some((j, _))
                if j <= 20
                    && !after[1..1 + j].contains(' ')
                    && after[1..1 + j].chars().all(char::is_alphabetic) =>
            {
                rest = after[2 + j..].trim_start_matches(' ');
            }
            _ => {
                out.push('[');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Splits streamed text into whole sentences: feed it text as it comes; it hands back the sentences completed so far
/// and keeps the rest. Text after a line that is only `---` is for the screen and never comes out.
#[derive(Debug, Default)]
pub struct Splitter {
    buf: String,
    /// The `---` line was seen: the rest is the screen part.
    pub screen: bool,
    mood: Option<&'static str>,
}

fn boundary(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    for (i, c) in s.char_indices() {
        if matches!(c, '.' | '?' | '!' | '…') {
            let after = i + c.len_utf8();
            // A sentence end is followed by a space or a new line; "3.5" and "e.g." mid-word are not.
            if after < b.len() && (b[after] == b' ' || b[after] == b'\n') {
                let head = s[..after].trim();
                // Too short to be a sentence of its own ("Hm." is fine; "Mr." would glue on).
                if head.chars().count() >= 3 {
                    return Some(after);
                }
            }
        }
        if c == '\n' && s[..i].trim().chars().count() >= 3 {
            return Some(i + 1);
        }
    }
    None
}

impl Splitter {
    pub fn feed(&mut self, text: &str) -> Vec<Sentence> {
        if self.screen {
            return Vec::new();
        }
        self.buf.push_str(text);
        self.take(false)
    }

    /// The rest, at the end of a block.
    pub fn flush(&mut self) -> Vec<Sentence> {
        if self.screen {
            self.buf.clear();
            return Vec::new();
        }
        let out = self.take(true);
        self.buf.clear();
        out
    }

    fn take(&mut self, all: bool) -> Vec<Sentence> {
        let mut out = Vec::new();
        loop {
            // The screen marker ends what is spoken.
            if let Some(i) = self.buf.find("\n---") {
                let line_end = self.buf[i + 1..].find('\n').map(|j| i + 1 + j);
                let marker_line = &self.buf[i + 1..line_end.unwrap_or(self.buf.len())];
                if marker_line.trim() == "---" && (line_end.is_some() || all) {
                    let head = self.buf[..i].to_string();
                    self.buf = head;
                    self.screen = true;
                    while let Some(at) = boundary(&self.buf) {
                        let h: String = self.buf[..at].to_string();
                        self.buf = self.buf[at..].to_string();
                        if let Some(s) = self.sentence(&h) {
                            out.push(s);
                        }
                    }
                    let mut rest = self.take_all();
                    out.append(&mut rest);
                    self.buf.clear();
                    return out;
                }
            }
            if self.buf.trim_start().starts_with("---") && self.buf.trim() == "---" {
                if all {
                    self.screen = true;
                    self.buf.clear();
                }
                return out;
            }
            match boundary(&self.buf) {
                Some(at) => {
                    let head: String = self.buf[..at].to_string();
                    self.buf = self.buf[at..].to_string();
                    if let Some(s) = self.sentence(&head) {
                        out.push(s);
                    }
                }
                None => break,
            }
        }
        if all {
            out.append(&mut self.take_all());
        }
        out
    }

    fn take_all(&mut self) -> Vec<Sentence> {
        let rest = std::mem::take(&mut self.buf);
        self.sentence(&rest).into_iter().collect()
    }

    fn sentence(&mut self, raw: &str) -> Option<Sentence> {
        let (mood, text) = strip_mood(raw);
        if mood.is_some() {
            self.mood = mood;
        }
        let text = katniss_llm::assistant::spoken(&untag(&text));
        (!text.is_empty()).then_some(Sentence {
            text,
            mood: self.mood,
        })
    }
}

fn words(s: &str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric() || *c == '\'')
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|w| w.len() > 2 && !STOP.contains(&w.as_str()))
        .collect()
}

const STOP: &[&str] = &[
    "the", "and", "for", "you", "your", "that", "this", "with", "are", "was", "but", "not", "have",
    "has", "from", "one", "let", "me", "its", "it's", "i'm", "i'll", "now",
];

/// Whether `line` mostly repeats something in `said` (most of its content words are already in one line).
pub fn repeats(line: &str, said: &[String]) -> bool {
    let w = words(line);
    if w.is_empty() {
        return said
            .iter()
            .any(|s| s.trim().eq_ignore_ascii_case(line.trim()));
    }
    said.iter().any(|s| {
        let sw = words(s);
        let shared = w.iter().filter(|x| sw.contains(x)).count();
        shared as f64 / w.len() as f64 >= 0.7
    })
}

/// Whether `line` restates a refusal already said ("I can't message Mikrank, Slack write-back is off" after "I can't
/// do that: writing to Slack is off"): a negation and a shared content word.
pub fn restates_refusal(line: &str, refused: &[String]) -> bool {
    if refused.is_empty() {
        return false;
    }
    let low = line.to_lowercase().replace('\u{2019}', "'");
    let negates = [
        "can't",
        "cannot",
        "couldn't",
        "won't",
        "unable",
        "not able",
        "isn't possible",
        "is off",
        "switched off",
    ]
    .iter()
    .any(|n| low.contains(n));
    if !negates {
        return false;
    }
    let w = words(line);
    refused.iter().any(|r| {
        words(r)
            .iter()
            .any(|x| x.len() > 3 && x != "that" && w.contains(x))
    })
}

/// Her sounds in a line as the voice will say them: none for a voice that can't make them; for one that can, at most
/// one, and only when `allowed` (the rate limit); whether one is kept.
pub fn sounds(text: &str, expressive: bool, allowed: bool) -> (String, bool) {
    let mut kept = false;
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        let (before, after) = rest.split_at(i);
        out.push_str(before);
        match after[1..].find(']') {
            Some(j) if voices::is_sound(&after[1..1 + j].trim().to_lowercase()) => {
                if expressive && allowed && !kept {
                    out.push_str(&format!("[{}]", after[1..1 + j].trim().to_lowercase()));
                    kept = true;
                }
                rest = &after[2 + j..];
            }
            _ => {
                out.push('[');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    (out.split_whitespace().collect::<Vec<_>>().join(" "), kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_come_out_as_they_complete_and_the_screen_part_never_does() {
        let mut s = Splitter::default();
        assert!(s.feed("[brisk] Robin sent three th").is_empty());
        let out = s.feed("ings today. The first is the rel");
        assert_eq!(
            out,
            vec![Sentence {
                text: "Robin sent three things today.".into(),
                mood: Some("brisk")
            }]
        );
        let out = s.feed("ease, version 3.5 is out? [concerned] Your sprint has two left.\n---\n- AD-12\n- AD-13");
        assert_eq!(
            out.iter()
                .map(|x| (x.text.as_str(), x.mood))
                .collect::<Vec<_>>(),
            vec![
                (
                    "The first is the release, version 3.5 is out?",
                    Some("brisk")
                ),
                ("Your sprint has two left.", Some("concerned")),
            ]
        );
        assert!(s.screen);
        assert!(s.feed("more screen text. ").is_empty());
        assert!(s.flush().is_empty());
        let mut s = Splitter::default();
        assert!(s.feed("Done").is_empty());
        assert_eq!(
            s.flush(),
            vec![Sentence {
                text: "Done".into(),
                mood: None
            }]
        );
    }

    #[test]
    fn mood_tags_are_checked_and_stripped() {
        assert_eq!(
            strip_mood("[pleased] All done."),
            (Some("pleased"), "All done.".into())
        );
        assert_eq!(
            strip_mood("[gleeful] All done."),
            (None, "All done.".into()),
            "unknown: default"
        );
        assert_eq!(
            strip_mood("[1] is a citation"),
            (None, "is a citation".into())
        );
        assert_eq!(untag("Sent. [warm] Anything else?"), "Sent. Anything else?");
        assert_eq!(untag("see [the list] here"), "see [the list] here");
    }

    #[test]
    fn her_sounds_are_kept_for_a_voice_that_makes_them_once_and_only_when_allowed() {
        let line = "[sigh] I can't post to Slack. [chuckle] Odd, I know.";
        assert_eq!(strip_mood("[apologetic] [sigh] Sorry.").1, "[sigh] Sorry.");
        assert_eq!(untag("[calm] [sigh] Sorry."), "[sigh] Sorry.");
        assert_eq!(
            plain("[calm] [sigh] Sorry. [clear throat] Okay."),
            "Sorry. Okay."
        );
        assert_eq!(
            sounds(line, true, true),
            (
                "[sigh] I can't post to Slack. Odd, I know.".to_string(),
                true
            )
        );
        assert_eq!(
            sounds(line, true, false),
            ("I can't post to Slack. Odd, I know.".to_string(), false)
        );
        assert_eq!(
            sounds(line, false, true),
            ("I can't post to Slack. Odd, I know.".to_string(), false)
        );
        assert_eq!(
            sounds("[Clear throat] Okay.", true, true).0,
            "[clear throat] Okay."
        );
        assert_eq!(sounds("see [the list]", true, true).0, "see [the list]");
    }

    #[test]
    fn a_restated_refusal_is_caught() {
        let r = vec!["I can't do that: writing to Slack is off.".to_string()];
        assert!(restates_refusal(
            "I can't message Mikrank, because Slack write-back is switched off.",
            &r
        ));
        assert!(!restates_refusal(
            "If you turn on \"Slack: offer to post\" in Agents and integrations, I'll prepare it.",
            &r
        ));
        assert!(!restates_refusal("I can't see your calendar.", &[]));
    }

    #[test]
    fn a_line_that_repeats_what_was_said_is_caught() {
        let said = vec![
            "Robin's messages…".to_string(),
            "Three messages from Robin so far.".into(),
        ];
        assert!(repeats("Robin sent three messages so far.", &said));
        assert!(!repeats(
            "Robin sent three messages: the release, the invoice and a question about staging.",
            &said
        ));
        assert!(repeats(
            "Did you mean a suggested one?",
            &["There's no open task about that. Did you mean a suggested one?".to_string()]
        ));
    }
}
