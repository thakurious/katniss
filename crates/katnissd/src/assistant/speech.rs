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
    /// The speech style she gave this sentence (`voices::STYLES`), if any: only this sentence.
    pub style: Option<&'static str>,
    /// The sound she put in this sentence (`voices::SOUNDS`: "[sigh]"), played before it by a voice "with emotion"
    /// (D63); a sound standing alone goes with the next sentence.
    pub sound: Option<&'static str>,
}

/// The first sound tag in a text (`[sigh]`, `[clear throat]`), if any.
pub fn first_sound(text: &str) -> Option<&'static str> {
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        let after = &rest[i + 1..];
        let end = after.find(']')?;
        let tag = after[..end].trim().to_lowercase();
        if let Some(s) = voices::SOUNDS.iter().find(|s| **s == tag) {
            return Some(s);
        }
        rest = &after[end + 1..];
    }
    None
}

/// Strips leading `[mood]` tags: the last known one wins, unknown ones are dropped (and noted as `None`).
pub fn strip_mood(text: &str) -> (Option<&'static str>, String) {
    let (mood, _, rest) = strip_tags(text);
    (mood, rest)
}

/// Strips leading tags: a mood (the last known one wins) and a speech style (`voices::STYLES`); unknown ones go.
pub fn strip_tags(text: &str) -> (Option<&'static str>, Option<&'static str>, String) {
    let mut rest = text.trim_start();
    let mut mood = None;
    let mut style = None;
    while let Some(r) = rest.strip_prefix('[') {
        let Some(end) = r.find(']') else { break };
        let tag = r[..end].trim().to_lowercase();
        // A sound ("[sigh]") is part of what is said, not a mood: it stays.
        if tag.len() > 20 || tag.contains(' ') || voices::is_sound(&tag) {
            break;
        }
        // A style is that sentence's alone: a tag that is also a mood ([concerned]) doesn't become a mood that
        // carries on to the sentences after it (live test 2026-12-01: a sarcastic sentence was said concerned).
        if let Some(st) = voices::STYLES.iter().find(|x| **x == tag) {
            style = Some(*st);
        } else if let Some(m) = voices::MOODS.iter().find(|m| **m == tag) {
            mood = Some(*m);
        }
        rest = r[end + 1..].trim_start();
    }
    (mood, style, rest.to_string())
}

/// Removes every `[mood]`-like tag anywhere in a text, except sound tags (`voices::SOUNDS`; [`plain`] removes those).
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
    /// A sound that stood alone ("[sigh]"): it goes with the next sentence.
    sound: Option<&'static str>,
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
        let (mood, style, text) = strip_tags(raw);
        if mood.is_some() {
            self.mood = mood;
        }
        // A sound is never read out: a voice "with emotion" plays it from its bank before the sentence (D63), every
        // other voice drops it. Styles are per sentence.
        let sound = first_sound(raw).or(self.sound.take());
        let text = katniss_llm::assistant::spoken(&plain(&text));
        if text.is_empty() {
            self.sound = sound;
            return None;
        }
        Some(Sentence {
            text,
            mood: self.mood,
            style,
            sound,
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
                mood: Some("brisk"),
                style: None,
                sound: None,
            }]
        );
        let out = s.feed("ease, version 3.5 is out? [concerned] Your sprint has two left.\n---\n- AD-12\n- AD-13");
        // [concerned] is a style too (D63 (5)): that sentence's own, the mood before it carries on.
        assert_eq!(
            out.iter()
                .map(|x| (x.text.as_str(), x.mood, x.style))
                .collect::<Vec<_>>(),
            vec![
                (
                    "The first is the release, version 3.5 is out?",
                    Some("brisk"),
                    None
                ),
                (
                    "Your sprint has two left.",
                    Some("brisk"),
                    Some("concerned")
                ),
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
                mood: None,
                style: None,
                sound: None,
            }]
        );
    }

    #[test]
    fn a_style_belongs_to_its_sentence_only() {
        let mut sp = Splitter::default();
        let mut out =
            sp.feed("[calm] Jira took a while. [sarcastic] Oh good, it's slow again. And done.");
        out.extend(sp.flush());
        let styles: Vec<Option<&str>> = out.iter().map(|x| x.style).collect();
        assert_eq!(styles, vec![None, Some("sarcastic"), None]);
        assert_eq!(out[1].text, "Oh good, it's slow again.");
        assert_eq!(strip_tags("[happy] [pleased] Done.").0, Some("pleased"));
        assert_eq!(
            strip_tags("[shouting] Done.").1,
            None,
            "only the closed set"
        );
        let mut sp = Splitter::default();
        let s = sp.feed("[sigh] Not today. ");
        assert_eq!(s[0].text, "Not today.", "a sound is never read out");
        assert_eq!(s[0].sound, Some("sigh"), "it goes with its sentence (D63)");
        let mut sp = Splitter::default();
        let mut s = sp.feed("Done. [chuckle] ");
        s.extend(sp.feed("Of course it passed now. "));
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].sound, None);
        assert_eq!(
            s[1].sound,
            Some("chuckle"),
            "a sound standing alone goes with the next sentence"
        );
        assert_eq!(
            first_sound("A [happy] thing [clear throat] here"),
            Some("clear throat")
        );
        assert_eq!(first_sound("[shouting] no"), None);
        let mut sp = Splitter::default();
        let mut s =
            sp.feed("[concerned] Three broken builds today. [sarcastic] Consistent, at least. ");
        s.extend(sp.flush());
        assert_eq!(
            s.iter().map(|x| (x.mood, x.style)).collect::<Vec<_>>(),
            vec![(None, Some("concerned")), (None, Some("sarcastic"))],
            "a style tag that is also a mood stays with its own sentence"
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
    fn tags_never_reach_the_voice_or_the_screen() {
        assert_eq!(strip_mood("[apologetic] [sigh] Sorry.").1, "[sigh] Sorry.");
        assert_eq!(
            plain("[calm] [sigh] Sorry. [clear throat] Okay. [sarcastic] Sure."),
            "Sorry. Okay. Sure."
        );
        assert_eq!(plain("see [the list]"), "see [the list]");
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
