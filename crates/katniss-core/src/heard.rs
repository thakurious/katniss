//! What was heard, cleaned before the model reads it (PLAN A17.4, D39): speech-to-text loops and near-misses of the
//! person's own words are fixed by rule, with no model. Ported from `cleanup()` in `scripts/a17-voice-requests.py`,
//! where it was measured on the person's recorded requests (every name, key and command word right after it).
//!
//! 1. Repeats: a sentence said twice in a row, one word said 3+ times, or a run of 3-12 words said twice, is kept once
//!    ("very very" and "light light" are left for step 3).
//! 2. Jira keys: a number that belongs to exactly one known key becomes that key ("ARI 23-20", "2320" -> AD-2320). The
//!    word before it goes too when it is the key's letters as heard (its prefix, or 2-4 capitals), never "on" or "a".
//! 3. Known words (people, projects, features, keys, command words): a word is replaced only when speech-to-text took
//!    it for a name (capitalized, not starting a sentence) and it is close in spelling (>= 0.72) or sounds the same
//!    (same consonants: "Jazair" -> Jazer); a phrase needs >= 0.9 ("light light" -> night light).
//!
//! Typed requests go through it too: a typo of a name is fixed the same way, and correct text is never touched.

/// Words the person says to the assistant that speech-to-text gets wrong without help.
pub const COMMAND_WORDS: &[&str] = &[
    "Jira",
    "Slack",
    "Daybook",
    "Island",
    "Inbox",
    "todo",
    "sprint",
    "standup",
    "night light",
    "do not disturb",
    "keep awake",
    "timer",
    "recording",
    "meeting",
    "worklog",
    "Obsidian",
];

/// Spoken fillers a literal engine writes down (the English list of T3 Code's filter, D77).
const FILLERS: &[&str] = &[
    "uh", "uhm", "umm", "uhh", "uhhh", "ehh", "ehm", "ahm", "hmm", "hm", "mmm", "um", "ah", "eh",
];

/// "Um, send it to Robin" is "Send it to Robin": a filler word goes, with the comma or full stop right after it, and
/// a sentence that began with one starts with a capital again. Parakeet writes what it hears, "uh" and "um" included;
/// whisper hardly does, so the same filter runs on both.
pub fn remove_fillers(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut capital = false;
    for tok in text.split_whitespace() {
        let core = tok
            .strip_suffix(',')
            .or_else(|| tok.strip_suffix('.'))
            .unwrap_or(tok);
        if FILLERS.contains(&core.to_lowercase().as_str()) {
            let starts = out.last().is_none_or(|p| p.ends_with(['.', '?', '!']));
            capital |= starts;
            continue;
        }
        let mut word = tok.to_string();
        if capital {
            let mut cs = word.chars();
            if let Some(c) = cs.next() {
                word = c.to_uppercase().chain(cs).collect();
            }
            capital = false;
        }
        out.push(word);
    }
    out.join(" ")
}

/// `cleanup(text)` with what it changed: the model is told both when they differ (A17.11, "the doubt").
pub fn cleanup(text: &str, vocab: &[String]) -> String {
    snap(&drop_repeats(text), vocab)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Python's `norm` of the spike: lowercased words, `today's` as `today`, wrapped in spaces for whole-word `contains`.
fn norm(text: &str) -> String {
    let t = text.to_lowercase().replace('-', " ").replace('’', "'");
    let t: String = t
        .chars()
        .map(|c| {
            if is_word_char(c) || c.is_whitespace() || c == ':' || c == '\'' {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = t
        .split_whitespace()
        .map(|w| {
            w.strip_suffix("'s")
                .or_else(|| w.strip_suffix('\''))
                .unwrap_or(w)
        })
        .collect();
    format!(" {} ", words.join(" "))
}

/// Splits after `.`, `?` or `!` followed by whitespace.
fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        cur.push(c);
        if matches!(c, '.' | '?' | '!') && chars.peek().is_some_and(|n| n.is_whitespace()) {
            while chars.peek().is_some_and(|n| n.is_whitespace()) {
                chars.next();
            }
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A token's word part for comparing repeats: trailing commas don't count ("meeting, meeting").
fn core_of(tok: &str) -> String {
    tok.trim_end_matches(',').to_lowercase()
}

/// Loops of speech-to-text: the same sentence twice in a row, one word 3+ times, a run of 3-12 words twice or more.
pub fn drop_repeats(text: &str) -> String {
    let mut kept: Vec<String> = Vec::new();
    for s in sentences(text) {
        if kept.last().is_some_and(|l| norm(l) == norm(&s)) {
            continue;
        }
        kept.push(s);
    }
    let mut toks: Vec<String> = kept
        .join(" ")
        .split_whitespace()
        .map(str::to_string)
        .collect();
    loop {
        let before = toks.len();
        toks = collapse_words(toks);
        toks = collapse_runs(toks);
        if toks.len() == before {
            return toks.join(" ");
        }
    }
}

/// One word said three or more times in a row (separated by spaces or commas) is kept once.
fn collapse_words(toks: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let c = core_of(&toks[i]);
        let mut j = i + 1;
        // Every copy but the last may carry only commas after the word; the last may end a sentence.
        while j < toks.len() && core_of(&toks[j - 1]) == c && word_part(&toks[j]) == c {
            j += 1;
        }
        if j - i >= 3 && !c.is_empty() {
            let last = &toks[j - 1];
            let tail = &last[word_part(last).len().min(last.len())..];
            out.push(format!("{}{tail}", toks[i].trim_end_matches(',')));
        } else {
            out.extend(toks[i..j].iter().cloned());
        }
        i = j;
    }
    out
}

/// The word of a token without trailing punctuation, lowercased.
fn word_part(tok: &str) -> String {
    tok.trim_end_matches(|c: char| !is_word_char(c))
        .to_lowercase()
}

/// A run of 3-12 words said twice or more in a row is kept once (the shortest run first, left to right).
fn collapse_runs(toks: Vec<String>) -> Vec<String> {
    let same = |a: &[String], b: &[String]| {
        a.iter().zip(b).enumerate().all(|(k, (x, y))| {
            if k + 1 == a.len() {
                word_part(x) == word_part(y)
            } else {
                core_of(x) == core_of(y)
            }
        })
    };
    for i in 0..toks.len() {
        for n in 3..=12 {
            if i + 2 * n > toks.len() {
                break;
            }
            if same(&toks[i..i + n], &toks[i + n..i + 2 * n]) {
                let mut end = i + 2 * n;
                while end + n <= toks.len() && same(&toks[i..i + n], &toks[end..end + n]) {
                    end += n;
                }
                let mut out: Vec<String> = toks[..i].to_vec();
                let mut run: Vec<String> = toks[i..i + n].to_vec();
                // The copy kept ends with the last copy's punctuation ("… the build. ").
                let last = &toks[end - 1];
                let tail = last[word_part(last).len().min(last.len())..].to_string();
                let w = run.last_mut().expect("n >= 3");
                *w = format!("{}{tail}", w.trim_end_matches(|c: char| !is_word_char(c)));
                out.extend(run);
                out.extend(toks[end..].iter().cloned());
                return out;
            }
        }
    }
    toks
}

fn is_jira_key(v: &str) -> bool {
    let Some((p, n)) = v.split_once('-') else {
        return false;
    };
    let mut pc = p.chars();
    pc.next().is_some_and(|c| c.is_ascii_uppercase())
        && p.len() <= 7
        && pc.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
}

/// Replaces near-misses of known words with the word: names, projects, Jira keys, command words.
pub fn snap(text: &str, vocab: &[String]) -> String {
    let keys: Vec<&String> = vocab.iter().filter(|v| is_jira_key(v)).collect();
    let mut text = text.to_string();
    // A number that is exactly one known Jira key's number ("ARI 23-20", "2320").
    'again: loop {
        let mut words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
        for i in 0..words.len() {
            let w = words[i].clone();
            let digits: String = w.chars().filter(char::is_ascii_digit).collect();
            if digits.len() < 3 {
                continue;
            }
            let m: Vec<&&String> = keys
                .iter()
                .filter(|k| k.split_once('-').map(|x| x.1) == Some(digits.as_str()))
                .collect();
            if m.len() == 1 && !text.contains(m[0].as_str()) {
                // The key's letters as heard ("ARI 23-20"): its own prefix, or 2-4 capitals. Not "on", "a", "I".
                let prefix = m[0].split_once('-').map_or("", |x| x.0);
                let lead = usize::from(
                    i > 0 && {
                        let p = &words[i - 1];
                        p.eq_ignore_ascii_case(prefix)
                            || ((2..=4).contains(&p.len())
                                && p.chars().all(|c| c.is_ascii_uppercase()))
                    },
                );
                // What follows the number ("2328." keeps its full stop).
                let punct = &w[w.trim_end_matches(|c: char| !is_word_char(c)).len()..];
                words.splice(i - lead..=i, [format!("{}{punct}", m[0])]);
                text = words.join(" ");
                continue 'again;
            }
        }
        break;
    }
    // Hyphens between letters become spaces unless the word is a known hyphenated one.
    let hyphenated: Vec<String> = vocab
        .iter()
        .filter(|v| v.contains('-'))
        .map(|v| v.to_lowercase())
        .collect();
    text = text
        .split_whitespace()
        .map(|w| {
            let bare = w
                .trim_end_matches(|c: char| !is_word_char(c))
                .to_lowercase();
            if hyphenated.contains(&bare) {
                return w.to_string();
            }
            let cs: Vec<char> = w.chars().collect();
            cs.iter()
                .enumerate()
                .map(|(k, &c)| {
                    if c == '-'
                        && k > 0
                        && k + 1 < cs.len()
                        && cs[k - 1].is_alphabetic()
                        && cs[k + 1].is_alphabetic()
                    {
                        ' '
                    } else {
                        c
                    }
                })
                .collect()
        })
        .collect::<Vec<String>>()
        .join(" ");
    let mut terms: Vec<&String> = vocab
        .iter()
        .filter(|v| !is_jira_key(v) && v.chars().count() >= 4)
        .collect();
    terms.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then(a.cmp(b)));
    terms.dedup();
    for term in terms {
        if norm(&text).contains(&norm(term)) {
            continue;
        }
        let n = term.split_whitespace().count();
        let mut toks: Vec<String> = text.split_whitespace().map(str::to_string).collect();
        if toks.len() < n {
            continue;
        }
        for i in 0..=toks.len() - n {
            let window = toks[i..i + n].join(" ");
            let core = strip_core(&window);
            if core.is_empty() || core.to_lowercase() == term.to_lowercase() {
                continue;
            }
            let r = ratio(&core.to_lowercase(), &term.to_lowercase());
            let ok = if n > 1 {
                r >= 0.9
            } else {
                let starts = i == 0 || toks[i - 1].ends_with(['.', '?', '!']);
                core.chars().next().is_some_and(char::is_uppercase)
                    && !starts
                    && (r >= 0.72 || sounds_alike(&core, term))
            };
            if ok {
                let replaced = window.replacen(&core, term, 1);
                toks.splice(i..i + n, [replaced]);
                text = toks.join(" ");
                break;
            }
        }
    }
    text
}

/// A window without leading and trailing punctuation and a trailing `'s`.
fn strip_core(w: &str) -> String {
    let w = w.trim_start_matches(|c: char| !is_word_char(c));
    let w = w.trim_end_matches(|c: char| !is_word_char(c));
    w.strip_suffix("'s").unwrap_or(w).to_string()
}

/// Same consonants in the same order after the first letter, e.g. Jazair / Jazer (j-z-r).
pub fn sounds_alike(a: &str, b: &str) -> bool {
    let skeleton = |w: &str| {
        let w: String = w
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_lowercase())
            .collect();
        let mut cs = w.chars();
        match cs.next() {
            Some(f) => std::iter::once(f)
                .chain(cs.filter(|c| !"aeiouyhw".contains(*c)))
                .collect::<String>(),
            None => String::new(),
        }
    };
    let (sa, sb) = (skeleton(a), skeleton(b));
    sb.len() >= 3 && sa == sb
}

/// Python's `difflib.SequenceMatcher(None, a, b).ratio()`: twice the matched characters over both lengths, matches
/// found as the longest common block, then recursively on each side (Ratcliff/Obershelp; no junk at these lengths).
pub fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    fn matched(a: &[char], b: &[char]) -> usize {
        // The longest common block, the earliest in `a` and then in `b` on ties (difflib's choice).
        let (mut best, mut bi, mut bj) = (0usize, 0usize, 0usize);
        let mut prev = vec![0usize; b.len() + 1];
        for (i, x) in a.iter().enumerate() {
            let mut cur = vec![0usize; b.len() + 1];
            for (j, y) in b.iter().enumerate() {
                if x == y {
                    cur[j + 1] = prev[j] + 1;
                    let k = cur[j + 1];
                    if k > best {
                        best = k;
                        bi = i + 1 - k;
                        bj = j + 1 - k;
                    }
                }
            }
            prev = cur;
        }
        if best == 0 {
            return 0;
        }
        best + matched(&a[..bi], &b[..bj]) + matched(&a[bi + best..], &b[bj + best..])
    }
    2.0 * matched(&a, &b) as f64 / (a.len() + b.len()) as f64
}

/// The words the cleanup snaps to, from what this machine knows: followed people and meeting people (full names and
/// first names), projects, the sprint's Jira keys (open issues), then the command words.
pub fn vocabulary(conn: &rusqlite::Connection) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |v: String| {
        let v = v.trim().to_string();
        if !v.is_empty() && !out.contains(&v) {
            out.push(v);
        }
    };
    let rows = |sql: &str| -> Vec<String> {
        conn.prepare(sql)
            .and_then(|mut st| {
                st.query_map([], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()
            })
            .unwrap_or_default()
    };
    // Followed Slack people (their labels are names) and the people of recorded meetings.
    let mut people = rows(
        "SELECT COALESCE(label, ref) FROM selections WHERE integration = 'slack' AND kind = 'person' LIMIT 200",
    );
    people.extend(crate::meetings::people_names(conn).unwrap_or_default());
    for p in &people {
        if let Some(first) = p.split_whitespace().next() {
            add(first.to_string());
        }
    }
    for p in people {
        add(p);
    }
    for p in rows("SELECT name FROM projects WHERE excluded = 0 ORDER BY id DESC LIMIT 30") {
        add(p);
    }
    for k in rows(
        "SELECT key FROM jira_issues WHERE COALESCE(status_category,'') <> 'done' ORDER BY updated_ts DESC LIMIT 60",
    ) {
        add(k);
    }
    for w in COMMAND_WORDS {
        add((*w).to_string());
    }
    out
}

/// How the ears write her name when the person says it: "Katniss", but also "Kadnes" and "Cadness" (a speaker who
/// flaps the t, 2026-12-03). Letters that sound alike are folded (c/q/g to k, d to t, e/y to i, z to s, no h, a repeated
/// letter once), so all of those become `katnis`; a word within one edit of it that starts with k and ends with s is her name.
fn sounds_like_her_name(word: &str) -> bool {
    let mut folded: Vec<char> = Vec::new();
    for c in word
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
    {
        let c = match c {
            'c' | 'q' | 'g' => 'k',
            'd' => 't',
            'e' | 'y' => 'i',
            'z' => 's',
            'h' => continue,
            c => c,
        };
        if folded.last() != Some(&c) {
            folded.push(c);
        }
    }
    const NAME: [char; 6] = ['k', 'a', 't', 'n', 'i', 's'];
    if folded.len() < 5 || folded.first() != Some(&'k') || folded.last() != Some(&'s') {
        return false;
    }
    // Edit distance of at most one, against `katnis`.
    let (a, b) = (&folded[..], &NAME[..]);
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Equal => {
            let bad: Vec<usize> = (0..a.len()).filter(|i| a[*i] != b[*i]).collect();
            // One letter off, or two neighbours swapped ("Cadenz": katins).
            bad.len() <= 1
                || (bad.len() == 2
                    && bad[1] == bad[0] + 1
                    && a[bad[0]] == b[bad[1]]
                    && a[bad[1]] == b[bad[0]])
        }
        std::cmp::Ordering::Less => (0..b.len()).any(|skip| {
            let rest: Vec<char> = b
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != skip)
                .map(|(_, c)| *c)
                .collect();
            rest == a
        }),
        std::cmp::Ordering::Greater => (0..a.len()).any(|skip| {
            let rest: Vec<char> = a
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != skip)
                .map(|(_, c)| *c)
                .collect();
            rest == b
        }),
    }
}

/// Where her name ends in `text` when the words begin with it ("Katniss, start a timer", "Hey Kadnes open Jira",
/// "Cat Ness stop"): the byte offset just after it, or `None` when the words don't start with her name.
pub fn her_name_end(text: &str) -> Option<usize> {
    let mut words: Vec<(usize, usize, &str)> = Vec::new();
    let mut at = None;
    for (i, c) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        match (c.is_whitespace(), at) {
            (false, None) => at = Some(i),
            (true, Some(start)) => {
                words.push((start, i, &text[start..i]));
                at = None;
            }
            _ => {}
        }
    }
    let plain = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    let mut i = 0;
    if words.first().is_some_and(|w| {
        matches!(
            plain(w.2).as_str(),
            "hey" | "hi" | "hello" | "ok" | "okay" | "yo"
        )
    }) {
        i = 1;
    }
    let first = words.get(i)?;
    if sounds_like_her_name(first.2) {
        return Some(first.1);
    }
    // "Cat Ness": two short words that read as her name together.
    let second = words.get(i + 1)?;
    (plain(first.2).len() <= 4 && sounds_like_her_name(&(plain(first.2) + &plain(second.2))))
        .then_some(second.1)
}

/// The words after her name, or `None` if they don't start with it.
pub fn after_her_name(text: &str) -> Option<&str> {
    let end = her_name_end(text)?;
    Some(
        text[end..]
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .trim_end(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fillers_go_with_their_comma_and_a_new_sentence_gets_its_capital() {
        assert_eq!(remove_fillers("Um, send it to Robin"), "Send it to Robin");
        assert_eq!(
            remove_fillers("Open the inbox. Uh, and then, hmm, the timer."),
            "Open the inbox. And then, the timer."
        );
        assert_eq!(
            remove_fillers("Humm and ahead of the umbrella"),
            "Humm and ahead of the umbrella"
        );
        assert_eq!(remove_fillers("Uh. Hmm."), "");
    }

    fn vocab() -> Vec<String> {
        [
            "Jazer",
            "Jazer Ross",
            "Mikrank",
            "Sasha",
            "Robin",
            "Robin Stone",
            "acme-platform",
            "AD-2320",
            "AD-2328",
            "BUGS-93",
        ]
        .iter()
        .map(|s| s.to_string())
        .chain(COMMAND_WORDS.iter().map(|s| s.to_string()))
        .collect()
    }

    #[test]
    fn difflib_ratio_matches_python() {
        // Values from Python's difflib.SequenceMatcher(None, a, b).ratio().
        assert!((ratio("jazair", "jazer") - 0.7272727).abs() < 1e-6);
        assert!((ratio("zira", "jira") - 0.75).abs() < 1e-9);
        assert!((ratio("light light", "night light") - 0.9090909).abs() < 1e-6);
        assert!((ratio("abcd", "bcda") - 0.75).abs() < 1e-9);
        assert_eq!(ratio("", ""), 1.0);
        assert_eq!(ratio("abc", "xyz"), 0.0);
    }

    #[test]
    fn loops_are_kept_once_and_people_s_doubles_are_not() {
        assert_eq!(
            drop_repeats("Start the timer. Start the timer. Start the timer."),
            "Start the timer."
        );
        assert_eq!(drop_repeats("One. One. One. One."), "One.");
        assert_eq!(
            drop_repeats("open the meeting, meeting, meeting notes"),
            "open the meeting notes"
        );
        assert_eq!(
            drop_repeats("send it to Jazer send it to Jazer send it to Jazer now"),
            "send it to Jazer now"
        );
        assert_eq!(
            drop_repeats("it was very very good"),
            "it was very very good"
        );
        assert_eq!(
            drop_repeats("turn the light light on"),
            "turn the light light on"
        );
    }

    #[test]
    fn a_number_of_one_known_key_becomes_the_key() {
        let v = vocab();
        assert_eq!(
            cleanup("Move ARI 23-20 to review.", &v),
            "Move AD-2320 to review."
        );
        assert_eq!(cleanup("log an hour on 2328", &v), "log an hour on AD-2328");
        assert_eq!(
            cleanup("Move AD-2320 to review", &v),
            "Move AD-2320 to review",
            "already right"
        );
        assert_eq!(
            cleanup("I spent 25 minutes", &v),
            "I spent 25 minutes",
            "too short"
        );
    }

    #[test]
    fn names_snap_by_spelling_or_sound_only_where_speech_took_them_for_a_name() {
        let v = vocab();
        assert_eq!(
            cleanup("send a message to Jazair on Slack", &v),
            "send a message to Jazer on Slack"
        );
        assert_eq!(cleanup("what did Mikrankh say", &v), "what did Mikrank say");
        assert_eq!(cleanup("open my Zira issues", &v), "open my Jira issues");
        assert_eq!(
            cleanup("turn the light light on", &v),
            "turn the night light on"
        );
        assert_eq!(
            cleanup("check the stack trace", &v),
            "check the stack trace",
            "lowercase is never touched"
        );
        assert_eq!(cleanup("the light is on", &v), "the light is on");
        assert_eq!(
            cleanup("Zira is down.", &v),
            "Zira is down.",
            "a capital that starts a sentence is not a name"
        );
        assert_eq!(cleanup("ask Jazer's team", &v), "ask Jazer's team");
        assert_eq!(cleanup("tell Jazair's team", &v), "tell Jazer's team");
    }

    #[test]
    fn hyphens_split_unless_the_word_is_known() {
        let v = vocab();
        assert_eq!(
            cleanup("deploy acme-platform today", &v),
            "deploy acme-platform today"
        );
        assert_eq!(
            cleanup("a follow-up for Robin", &v),
            "a follow up for Robin"
        );
    }

    #[test]
    fn her_name_is_heard_in_the_ways_a_person_says_it() {
        for t in [
            "Katniss",
            "katniss, start a timer",
            "Hey Katniss open Jira",
            "Kadnes.",
            "Cadness stop",
            "Okay Kadness, what's next",
            "Cat Ness, mute",
            "Katnis",
            "Cadenz",
            "Gadness",
        ] {
            assert!(super::her_name_end(t).is_some(), "{t}");
        }
        for t in [
            "Catnip is good",
            "Kate, open Jira",
            "Open Katniss",
            "Cats",
            "Katie",
            "",
            "Hey there",
        ] {
            assert!(super::her_name_end(t).is_none(), "{t}");
        }
        assert_eq!(
            super::after_her_name("Katniss, start a 25 minute timer."),
            Some("start a 25 minute timer.")
        );
        assert_eq!(super::after_her_name("Hey Cadness"), Some(""));
        assert_eq!(super::after_her_name("Open the inbox"), None);
    }
}
