//! Text Katniss works out from a meeting for a person to read: the note to start from and what each voice said. Pure
//! functions over `meeting_get`'s JSON, used by the daemon so every client (Katniss's review, the voice assistant) gets the
//! same words (docs/VOICE.md V1).

use serde_json::Value;

/// `mm:ss` (or `h:mm:ss`) of a moment in a recording.
pub fn clock(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// `s` cut to at most `max` characters at a word, with "…" when something was cut.
pub fn cut(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let head: String = s.chars().take(max.saturating_sub(1)).collect();
    let head = match head.rfind(' ') {
        Some(i) if i > max / 2 => &head[..i],
        _ => head.as_str(),
    };
    format!("{}…", head.trim_end_matches([',', ';', ':', ' ']))
}

/// A short summary of the meeting to start its note from: the first sentence of each of the notes' first summary
/// points (at most three), until it says enough (about two lines), cut at a word. Empty when there are no notes.
pub fn summary_gist(notes: &Value) -> String {
    let mut out = String::new();
    for point in notes["summary"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(3)
    {
        let point = point.trim();
        // The first sentence: up to the first ". " (or the whole point).
        let first = point.find(". ").map_or(point, |i| &point[..=i]).trim();
        if first.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(first);
        if !first.ends_with(['.', '!', '?']) {
            out.push('.');
        }
        if out.chars().count() >= 120 {
            break;
        }
    }
    cut(&out, 280)
}

/// The moments of a meeting to show when the person names a voice.
const VOICE_MOMENTS: usize = 8;

/// What one voice said, enough to tell who it is: up to eight moments spread over the meeting, each the line said
/// just before it by someone else (what it answered) and the voice's own line, `12:04  Me: …`, a blank line apart.
/// Lines of a few words ("Yes.") are only shown when there aren't eight longer ones. `transcript` is `meeting_get`'s.
pub fn voice_excerpt(transcript: &[Value], label: &str) -> String {
    let said = |i: usize| transcript[i]["text"].as_str().unwrap_or("").trim();
    let who = |i: usize| transcript[i]["speaker"].as_str().unwrap_or("");
    let line = |i: usize, max: usize| {
        format!(
            "{}  {}: {}",
            clock(transcript[i]["t_ms"].as_i64().unwrap_or(0)),
            who(i),
            cut(said(i), max)
        )
    };
    let mine: Vec<usize> = (0..transcript.len())
        .filter(|&i| who(i) == label && !said(i).is_empty())
        .collect();
    let long: Vec<usize> = mine
        .iter()
        .copied()
        .filter(|&i| said(i).split_whitespace().count() >= 4)
        .collect();
    let want = VOICE_MOMENTS.min(mine.len());
    let spread = |from: &[usize], k: usize| -> Vec<usize> {
        (0..k).map(|j| from[j * from.len() / k]).collect()
    };
    let pool = if long.len() >= want {
        long
    } else {
        let short: Vec<usize> = mine.iter().copied().filter(|i| !long.contains(i)).collect();
        let mut pool = spread(&short, want - long.len());
        pool.extend(long);
        pool.sort_unstable();
        pool
    };
    let mut picked = spread(&pool, want);
    picked.dedup();
    let mut out: Vec<String> = Vec::new();
    let mut last: Option<usize> = None;
    for i in picked {
        let mut moment = Vec::new();
        // What it answered, unless that line is already shown just above.
        if i > 0 && who(i - 1) != label && !said(i - 1).is_empty() && last != Some(i - 1) {
            moment.push(line(i - 1, 160));
        }
        moment.push(line(i, 240));
        if last.is_some_and(|l| l + 1 == i || (l + 2 == i && moment.len() == 2)) {
            // Right after the previous moment: the same exchange, no blank line between.
            if let Some(prev) = out.last_mut() {
                prev.push('\n');
                prev.push_str(&moment.join("\n"));
            }
        } else {
            out.push(moment.join("\n"));
        }
        last = Some(i);
    }
    out.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_note_starts_as_a_short_summary_until_the_person_writes_one() {
        let notes = json!({"summary": [
            "V3 is deployed and being monitored. Takedowns seem to work, but no Dolby release came in.",
            "You showed a first prototype of phone-number sign-in. It uses the same session logic.",
            "Open issues: duplicate phone numbers in the database. PayCo needs an email.",
            "A fourth point that is never reached."]});
        let gist = summary_gist(&notes);
        assert_eq!(
            gist,
            "V3 is deployed and being monitored. You showed a first prototype of phone-number sign-in. \
             Open issues: duplicate phone numbers in the database."
        );
        assert!(gist.chars().count() <= 280);
        // One long point is cut at a word.
        let long = summary_gist(&json!({"summary": ["word ".repeat(100)]}));
        assert!(
            long.ends_with("word…") && long.chars().count() <= 280,
            "{long}"
        );
    }

    fn line(ms: i64, who: &str, text: &str) -> Value {
        json!({"t_ms": ms, "speaker": who, "text": text})
    }

    #[test]
    fn naming_a_voice_shows_what_it_said_and_what_it_answered() {
        let t = vec![
            line(0, "Me", "Hello, can you hear me?"),
            line(2_000, "Speaker 1", "Yes."),
            line(4_000, "Me", "Did the V3 deploy go through?"),
            line(6_000, "Speaker 1", "It did, we are monitoring it today."),
            line(
                8_000,
                "Speaker 1",
                "Takedowns and deliveries both look fine.",
            ),
            line(65_000, "Them", "Who is on the release this week?"),
            line(70_000, "Speaker 1", "I will take the Dolby release myself."),
        ];
        let x = voice_excerpt(&t, "Speaker 1");
        // Few lines: all of them, in one block (they follow each other), each with what it answered.
        assert_eq!(
            x,
            "00:00  Me: Hello, can you hear me?\n\
             00:02  Speaker 1: Yes.\n\
             00:04  Me: Did the V3 deploy go through?\n\
             00:06  Speaker 1: It did, we are monitoring it today.\n\
             00:08  Speaker 1: Takedowns and deliveries both look fine.\n\
             01:05  Them: Who is on the release this week?\n\
             01:10  Speaker 1: I will take the Dolby release myself."
        );
        assert_eq!(voice_excerpt(&t, "Speaker 9"), "");
        // A long meeting: eight moments spread from start to end, each its own block, no "Yes." while longer lines exist.
        let many: Vec<Value> = (0..100)
            .flat_map(|i| {
                [
                    line(i * 20_000, "Me", &format!("question {i}?")),
                    line(
                        i * 20_000 + 5_000,
                        "Speaker 1",
                        &format!("point number {i} of the talk"),
                    ),
                    line(i * 20_000 + 9_000, "Speaker 1", "Yes."),
                ]
            })
            .collect();
        let x = voice_excerpt(&many, "Speaker 1");
        assert_eq!(x.matches("Speaker 1:").count(), 8);
        assert_eq!(x.matches("\n\n").count(), 7, "{x}");
        assert!(!x.contains("Yes."), "{x}");
        assert!(
            x.starts_with("00:00  Me: question 0?\n00:05  Speaker 1: point number 0"),
            "{x}"
        );
        assert!(x.contains("point number 87"), "{x}");
    }
}
