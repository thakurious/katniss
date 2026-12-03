//! The orchestrator's routing rules (PLAN A18.3): where each thing the person says goes, decided by host code before any
//! model runs. Pure: a [`Scene`] (the live streams, what holds the floor, what waits, an open draft, the working set's
//! head) and the words in, a [`Route`] out. Spike P2 replays the eval set's follow-ups and the corrections corpus through
//! [`route`] (`evals/assistant/routing.json`).
//!
//! The rules, in order:
//! 1. an open draft takes its own commands ("read it back", "change the last part to …", "send it") and its lines;
//! 2. a yes, a no or a pick while a question or preview holds the floor → that item (D31, A18.4); "next" moves it;
//!    "send the Jazer one" picks a waiting item by its title;
//! 3. "stop", "cancel", "never mind" → the stream named, else the one with the floor, else the newest;
//!    "drop the Slack one" ends that stream;
//! 4. a correction within 20 s of a stream's request ("no, Sasha", "I meant staging", "actually make it tomorrow") →
//!    that stream as its next message;
//! 5. "about X …", "back to X", or "it"/"that" with no subject of its own, where X is a stream's subject or a task →
//!    that stream (restarted from its card if it was released); a follow-up about the last answer ("and which of those
//!    are in progress?") → the stream that gave it;
//! 6. anything else → a new stream. When unsure it is a new stream: that is safe, because anything that leaves the
//!    machine still waits for a yes.

// ---- words ----------------------------------------------------------------------------------------------------------

pub fn norm(text: &str) -> String {
    text.to_lowercase()
        .replace(['\u{2019}', '`'], "'")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '\'' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The norm without apostrophes (for word lists written without them).
fn flat(text: &str) -> String {
    norm(text).replace('\'', "")
}

/// Words that say nothing about what a stream is about.
const STOP: &[&str] = &[
    "the",
    "a",
    "an",
    "to",
    "on",
    "in",
    "of",
    "for",
    "and",
    "or",
    "my",
    "me",
    "i",
    "it",
    "that",
    "this",
    "is",
    "was",
    "about",
    "with",
    "what",
    "whats",
    "one",
    "thing",
    "back",
    "also",
    "please",
    "can",
    "you",
    "your",
    "from",
    "at",
    "by",
    "be",
    "do",
    "did",
    "does",
    "have",
    "has",
    "had",
    "im",
    "i'm",
    "its",
    "it's",
    "just",
    "now",
    "again",
    "too",
    "some",
    "any",
    "there",
    "here",
    "so",
    "if",
    "then",
    "up",
    "out",
    "get",
    "go",
    "say",
    "said",
    "tell",
    "ask",
    "send",
    "let",
    "know",
    "when",
    "how",
    "who",
    "which",
    "message",
    "thread",
    "ticket",
    "issue",
    "task",
    "prompt",
    "today",
    "yesterday",
    "tomorrow",
    "add",
    "make",
    "write",
    "check",
    "him",
    "her",
    "them",
    "they",
    "he",
    "she",
    "we",
    "our",
    "us",
    "be",
    "been",
    "being",
    "are",
    "were",
    "will",
    "would",
    "should",
    "could",
    "not",
    "no",
    "yes",
    "but",
    "as",
    "all",
    "more",
    "new",
    "old",
    "other",
    "another",
    "same",
    "still",
];

/// The content words of `text`: lowercase, no stop words, at least two letters.
pub fn content_words(text: &str) -> Vec<String> {
    flat(text)
        .split_whitespace()
        .filter(|w| w.chars().count() >= 2 && !STOP.contains(w))
        .map(str::to_string)
        .collect()
}

/// A Jira key in the words ("TD-74", "td 74" said as "TD seventy four" is the cleanup's job).
fn jira_key(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '-')
        .find(|w| {
            let mut parts = w.splitn(2, '-');
            let (a, b) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            a.len() >= 2
                && a.chars().all(|c| c.is_ascii_alphabetic())
                && !b.is_empty()
                && b.chars().all(|c| c.is_ascii_digit())
        })
        .map(str::to_uppercase)
}

/// "PR 412", "pull request 412".
fn pr_number(text: &str) -> Option<String> {
    let t = norm(text).replace("pull request", "pr");
    let words: Vec<&str> = t.split_whitespace().collect();
    words.windows(2).find_map(|w| {
        (w[0] == "pr" && w[1].chars().all(|c| c.is_ascii_digit()) && !w[1].is_empty())
            .then(|| format!("PR {}", w[1]))
    })
}

/// "the auth thread", "the migration thread": the words before "thread".
fn thread_name(text: &str) -> Option<String> {
    let t = norm(text);
    let words: Vec<&str> = t.split_whitespace().collect();
    let i = words.iter().position(|w| *w == "thread")?;
    let mut name: Vec<&str> = Vec::new();
    for w in words[..i].iter().rev() {
        if matches!(
            *w,
            "the" | "a" | "that" | "this" | "my" | "to" | "in" | "on" | "about" | "for"
        ) {
            break;
        }
        name.insert(0, w);
        if name.len() == 3 {
            break;
        }
    }
    (!name.is_empty()).then(|| format!("the {} thread", name.join(" ")))
}

/// A person she knows, named in `text` (first name, capitalised).
pub fn person_in(text: &str, people: &[String]) -> Option<String> {
    let words: Vec<String> = flat(text).split_whitespace().map(str::to_string).collect();
    people.iter().find_map(|p| {
        let first = p.split_whitespace().next()?;
        let f = flat(first);
        (f.len() >= 3 && words.iter().any(|w| *w == f || *w == format!("{f}s"))).then(|| {
            let mut n = first.to_string();
            if let Some(c) = n.get(..1) {
                n = c.to_uppercase() + &n[1..];
            }
            n
        })
    })
}

/// What a request is about, in words a reply can open with ("Jazer", "TD-74", "PR 412", "the auth thread"), and the
/// words that name it. `None` when it names nothing in particular.
pub fn subject_of(text: &str, people: &[String]) -> Option<(String, Vec<String>)> {
    let label = thread_name(text)
        .or_else(|| jira_key(text))
        .or_else(|| pr_number(text))
        .or_else(|| person_in(text, people))?;
    let words = content_words(&label);
    Some((label, words))
}

/// The reply's opener when two streams are in flight: "About Jazer:", "The auth thread:", "About TD-74:".
pub fn opener(subject: &str) -> String {
    if let Some(rest) = subject.strip_prefix("the ") {
        format!("The {rest}:")
    } else {
        format!("About {subject}:")
    }
}

// ---- drafts ---------------------------------------------------------------------------------------------------------

// ---- the rules ------------------------------------------------------------------------------------------------------

/// Two words one letter apart (a letter changed, added or dropped): "nail" and "mail".
fn one_off(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 || a == b {
        return false;
    }
    let (s, l) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    let mut i = 0;
    while i < s.len() && s[i] == l[i] {
        i += 1;
    }
    if s.len() == l.len() {
        s[i + 1..] == l[i + 1..]
    } else {
        s[i..] == l[i + 1..]
    }
}

/// A stream's words widened by their kind: a tab about "tickets" is the Jira one, a tab about "dms" the Slack one
/// (real use, 2026-11-29: "go back to the jira tab" didn't find the tab titled "Assigned to you").
pub fn kind_words(words: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for d in DOMAINS {
        if words.iter().any(|w| d.contains(&w.as_str())) {
            out.extend(d.iter().map(|w| w.to_string()));
        }
    }
    out
}

/// The tab named by `words` among `tabs` (id, the words that name it, its title): the best match, or the candidates'
/// titles to ask between ("The Jazer one or the Robin one?"), empty when none matches. Never a guess between equals.
pub fn pick_tab(words: &str, tabs: &[(i64, Vec<String>, String)]) -> Result<i64, Vec<String>> {
    let norm_pr = |w: &str| {
        flat(w)
            .replace("pull request", "pr")
            .replace("pull requests", "pr")
    };
    let mut want = content_words(&norm_pr(words));
    if want.is_empty() {
        // "the thread", "the message": words a title has even though they name nothing on their own.
        want = flat(words)
            .split_whitespace()
            .filter(|w| w.len() >= 3 && !matches!(*w, "the" | "one" | "tab"))
            .map(str::to_string)
            .collect();
    }
    let mut scored: Vec<(usize, i64, String)> = tabs
        .iter()
        .map(|(id, names, title)| {
            let mut names = names.clone();
            names.extend(kind_words(&names.clone()));
            names.extend(content_words(title));
            names.extend(flat(title).split_whitespace().map(str::to_string));
            // One word may be the start of the other: "auth" and "authentication", "Robin" and "Robin's"; or one sound
            // off, as the ears mishear it ("the nail tab" for the mail one, real use by voice, 2026-11-29).
            let n = want
                .iter()
                .filter(|w| {
                    names.iter().any(|x| {
                        x == *w
                            || (w.len() >= 4 && x.starts_with(w.as_str()))
                            || (x.len() >= 4 && w.starts_with(x.as_str()))
                            || (w.len() >= 4 && x.len() >= 4 && one_off(w, x))
                    })
                })
                .count();
            (n, *id, title.clone())
        })
        .filter(|x| x.0 > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    match scored.as_slice() {
        [one] => Ok(one.1),
        [a, b, ..] if a.0 > b.0 => Ok(a.1),
        many => Err(many
            .iter()
            .take(3)
            .map(|x| format!("the {} one", x.2))
            .collect()),
    }
}

/// The kinds of thing a request is about, by the words that name them.
const DOMAINS: &[&[&str]] = &[
    &["mail", "mails", "email", "emails", "inbox", "gmail"],
    &["slack", "message", "messages", "dm", "dms", "channel"],
    &["jira", "ticket", "tickets", "issue", "issues", "sprint"],
    &["pr", "prs", "pull", "review", "reviews", "ci"],
    &["call", "calls", "meeting", "meetings"],
    &["todo", "todos", "task", "tasks", "reminder"],
    &["commit", "commits", "branch"],
    &["thread", "threads", "agent"],
    &["timer", "timers", "time", "logged"],
    &[
        "battery",
        "memory",
        "cpu",
        "process",
        "processes",
        "app",
        "apps",
    ],
];

#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> Vec<String> {
        vec![
            "Jazer Ross".into(),
            "Robin Meyer".into(),
            "Sasha Kemp".into(),
            "Mitchell Shaw".into(),
        ]
    }

    #[test]
    fn subjects_and_openers_come_from_the_words() {
        let p = people();
        assert_eq!(
            subject_of("ask the auth thread to add MFA", &p).unwrap().0,
            "the auth thread"
        );
        assert_eq!(
            subject_of("tell Jazer on Slack I'm on it", &p).unwrap().0,
            "Jazer"
        );
        assert_eq!(subject_of("what's TD-74 about?", &p).unwrap().0, "TD-74");
        assert_eq!(
            subject_of("merge PR 412 once CI is green", &p).unwrap().0,
            "PR 412"
        );
        assert!(subject_of("what's on my plate today?", &p).is_none());
        assert_eq!(opener("Jazer"), "About Jazer:");
        assert_eq!(opener("the auth thread"), "The auth thread:");
    }

    #[test]
    fn a_tab_is_found_by_its_kind() {
        // "Assigned to you" was asked about "jira stuff"; "Anything from slack" by its words; the mail one by "mails".
        let tabs = vec![
            (
                1,
                vec!["jira".to_string(), "assigned".to_string()],
                "Assigned to you".to_string(),
            ),
            (
                2,
                vec!["slack".to_string(), "missed".to_string()],
                "Anything from slack".to_string(),
            ),
            (
                3,
                vec!["mail".to_string(), "reply".to_string()],
                "Mail to answer".to_string(),
            ),
        ];
        assert_eq!(pick_tab("jira", &tabs), Ok(1));
        assert_eq!(pick_tab("tickets", &tabs), Ok(1));
        assert_eq!(pick_tab("dms", &tabs), Ok(2));
        assert_eq!(pick_tab("email", &tabs), Ok(3));
    }

    #[test]
    fn a_misheard_tab_word_one_sound_off_still_finds_it() {
        let tabs = vec![
            (
                1,
                vec!["jira".to_string()],
                "Show me my Jira tickets".to_string(),
            ),
            (
                2,
                vec!["mail".to_string(), "reply".to_string()],
                "Mail need reply".to_string(),
            ),
        ];
        assert_eq!(pick_tab("nail", &tabs), Ok(2));
        assert_eq!(pick_tab("jura", &tabs), Ok(1));
        assert!(one_off("mail", "nail") && one_off("mail", "mails") && !one_off("mail", "jira"));
    }
}
