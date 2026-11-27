//! `resolve` (PLAN A17.2, docs/VOICE.md V3): what a person names, turned into the things Almanac knows, ranked, each with
//! why it matched. Todos of every state (suggested ones too), Jira issues, people from meetings, followed Slack channels and
//! people, projects, features and meetings. Names also match by sound, so a name that speech-to-text spelled a little
//! wrong ("Jusar") still finds the person. Read-only.

use rusqlite::Connection;
use serde_json::{json, Value};

/// The kinds `resolve` searches, in the order a tie is broken.
pub const KINDS: &[&str] = &[
    "todo", "jira", "person", "slack", "project", "feature", "meeting",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub kind: &'static str,
    /// What the other ops take: a todo's id, a Jira key, a name, a Slack ref, a project key, a feature id, a meeting id.
    pub id: String,
    pub label: String,
    /// The state, where it has one (a todo's status, a Jira status).
    pub status: Option<String>,
    pub score: f64,
    pub why: String,
}

impl Candidate {
    pub fn to_json(&self) -> Value {
        json!({"kind": self.kind, "id": self.id, "label": self.label, "status": self.status,
               "score": (self.score * 100.0).round() / 100.0, "why": self.why})
    }
}

/// Words that say what kind of thing it is, not which one ("the task for the authentication feature").
const FILLER: &[&str] = &[
    "the", "a", "an", "for", "of", "to", "on", "in", "my", "about", "with", "and", "task", "todo",
    "ticket", "issue", "feature", "meeting", "call", "project", "channel", "that", "this", "one",
    "please",
];

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn meaningful(s: &str) -> Vec<String> {
    words(s)
        .into_iter()
        .filter(|w| !FILLER.contains(&w.as_str()))
        .collect()
}

/// American Soundex of one word ("Jazer" and "Jusar" are both J260).
pub fn soundex(word: &str) -> String {
    let code = |c: char| match c {
        'b' | 'f' | 'p' | 'v' => '1',
        'c' | 'g' | 'j' | 'k' | 'q' | 's' | 'x' | 'z' => '2',
        'd' | 't' => '3',
        'l' => '4',
        'm' | 'n' => '5',
        'r' => '6',
        _ => '0',
    };
    let letters: Vec<char> = word
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphabetic)
        .collect();
    let Some(&first) = letters.first() else {
        return String::new();
    };
    let mut out = first.to_ascii_uppercase().to_string();
    let mut last = code(first);
    for &c in &letters[1..] {
        let d = code(c);
        if d != '0' && d != last {
            out.push(d);
        }
        // h and w don't separate equal codes; vowels do.
        if c != 'h' && c != 'w' {
            last = d;
        }
        if out.len() == 4 {
            break;
        }
    }
    while out.len() < 4 {
        out.push('0');
    }
    out
}

/// A Jira key in what was said: `AD-12`, `ad 12`, `AD12`.
pub fn jira_key_in(text: &str) -> Option<String> {
    let w = words(text);
    for (i, x) in w.iter().enumerate() {
        let letters: String = x.chars().take_while(char::is_ascii_alphabetic).collect();
        let digits = &x[letters.len()..];
        if (2..=10).contains(&letters.len())
            && !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
        {
            return Some(format!("{}-{digits}", letters.to_uppercase()));
        }
        if (2..=10).contains(&x.len()) && x.chars().all(|c| c.is_ascii_alphabetic()) {
            if let Some(n) = w
                .get(i + 1)
                .filter(|n| n.chars().all(|c| c.is_ascii_digit()))
            {
                return Some(format!("{}-{n}", x.to_uppercase()));
            }
        }
    }
    None
}

/// How well `query` names `label`, 0 to 1, and why. `names`: match words by sound too (people, channels).
pub fn score(query: &str, label: &str, names: bool) -> Option<(f64, String)> {
    let q = meaningful(query);
    if q.is_empty() {
        return None;
    }
    let l = words(label);
    if l.is_empty() {
        return None;
    }
    if q.join(" ") == meaningful(label).join(" ") {
        return Some((1.0, "the same words".into()));
    }
    let mut hit = 0.0;
    let mut sounded = false;
    for w in &q {
        if l.iter().any(|x| x == w) {
            hit += 1.0;
        } else if w.len() >= 3
            && l.iter()
                .any(|x| x.starts_with(w.as_str()) || w.starts_with(x.as_str()) && x.len() >= 3)
        {
            hit += 0.8;
        } else if names && w.len() >= 3 && l.iter().any(|x| soundex(x) == soundex(w)) {
            hit += 0.7;
            sounded = true;
        }
    }
    if hit == 0.0 {
        return None;
    }
    let coverage = hit / q.len() as f64;
    // A long label that holds the words is a little less likely than a short one.
    let focus = (q.len() as f64 / l.len().max(q.len()) as f64).sqrt();
    let s = coverage * (0.75 + 0.25 * focus);
    let why = if sounded {
        "sounds like it".to_string()
    } else if coverage >= 1.0 {
        "has every word".to_string()
    } else {
        "has some of the words".to_string()
    };
    Some((s.min(0.99), why))
}

/// The candidates for `text` among `kinds` (all when empty), best first, at most `limit`.
pub fn resolve(
    conn: &Connection,
    text: &str,
    kinds: &[String],
    limit: usize,
) -> rusqlite::Result<Vec<Candidate>> {
    let want = |k: &str| kinds.is_empty() || kinds.iter().any(|x| x == k);
    let mut out: Vec<Candidate> = Vec::new();
    let mut keyed: Vec<Candidate> = Vec::new();
    let mut push =
        |kind: &'static str, id: String, label: String, status: Option<String>, names: bool| {
            if let Some((s, why)) = score(text, &label, names) {
                out.push(Candidate {
                    kind,
                    id,
                    label,
                    status,
                    score: s,
                    why,
                });
            }
        };
    if want("todo") {
        let mut st = conn.prepare(
            "SELECT id, text, COALESCE(status,'open') FROM todos WHERE COALESCE(status,'') <> 'dropped'
             ORDER BY COALESCE(updated_at, created_at) DESC LIMIT 3000",
        )?;
        for r in st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, t, s) = r?;
            push("todo", id.to_string(), t, Some(s), false);
        }
    }
    let key = jira_key_in(text);
    if want("jira") {
        let mut st = conn.prepare("SELECT key, summary, status FROM jira_issues")?;
        for r in st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })? {
            let (k, summary, status) = r?;
            if key.as_deref() == Some(k.as_str()) {
                keyed.push(Candidate {
                    kind: "jira",
                    id: k,
                    label: summary,
                    status,
                    score: 1.0,
                    why: "its key".into(),
                });
            } else {
                push("jira", k, summary, status, false);
            }
        }
    }
    if want("person") {
        for name in crate::meetings::people_names(conn)? {
            push("person", name.clone(), name, None, true);
        }
    }
    if want("slack") {
        let mut st = conn.prepare(
            "SELECT kind, ref, COALESCE(label, ref) FROM selections WHERE integration = 'slack'",
        )?;
        for r in st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (kind, reference, label) = r?;
            push("slack", reference, label, Some(kind), true);
        }
    }
    if want("project") {
        let mut st = conn.prepare("SELECT key, name FROM projects WHERE excluded = 0")?;
        for r in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (k, name) = r?;
            push("project", k, name, None, false);
        }
    }
    if want("feature") {
        let mut st = conn.prepare(
            "SELECT f.id, COALESCE(f.title, f.slug), f.status FROM features f JOIN projects p ON p.id = f.project_id
             WHERE p.excluded = 0 ORDER BY f.last_ts DESC LIMIT 2000",
        )?;
        for r in st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })? {
            let (id, t, s) = r?;
            push("feature", id.to_string(), t, s, false);
        }
    }
    if want("meeting") {
        let mut st = conn.prepare(
            "SELECT id, COALESCE(title,''), COALESCE(attendees,'') FROM meetings ORDER BY started_at DESC LIMIT 1000",
        )?;
        for r in st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, title, who) = r?;
            let who: Vec<String> = serde_json::from_str(&who).unwrap_or_default();
            let label = if who.is_empty() {
                title
            } else {
                format!("{title} with {}", who.join(", "))
            };
            push("meeting", id, label, None, true);
        }
    }
    out.extend(keyed);
    // What is finished is less likely to be what the person means now ("mark the auth task done").
    for c in &mut out {
        if c.kind == "todo" && c.status.as_deref() == Some("done") {
            c.score *= 0.85;
            c.why.push_str(", already done");
        }
    }
    // Open todos before done ones on a tie; then the order of KINDS.
    let rank = |c: &Candidate| KINDS.iter().position(|k| *k == c.kind).unwrap_or(99);
    let open = |c: &Candidate| {
        matches!(
            c.status.as_deref(),
            Some("open" | "waiting" | "suggested") | None
        )
    };
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(open(b).cmp(&open(a)))
            .then(rank(a).cmp(&rank(b)))
    });
    out.truncate(limit);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_by_sound_and_keys_by_how_they_are_said() {
        assert_eq!(soundex("Jazer"), soundex("Jusar"));
        assert_eq!(soundex("Robert"), "R163");
        assert_eq!(soundex("Rupert"), "R163");
        assert_ne!(soundex("Jazer"), soundex("Pia"));
        assert_eq!(jira_key_in("move AD 12 to done").as_deref(), Some("AD-12"));
        assert_eq!(
            jira_key_in("what about ad-2320").as_deref(),
            Some("AD-2320")
        );
        assert_eq!(jira_key_in("the invoice task"), None);
        assert!(score("Jusar", "Jazer Ross", true).is_some_and(|(_, w)| w == "sounds like it"));
        assert!(
            score("Jusar", "Jazer Ross", false).is_none(),
            "titles don't match by sound"
        );
    }

    #[test]
    fn resolve_ranks_every_kind_and_says_why() {
        let conn = crate::db::open_in_memory().unwrap();
        conn.execute_batch(
            "INSERT INTO projects(id, key, name, excluded, created_at) VALUES(1,'github.com/o/ledger','ledger',0,0);
             INSERT INTO todos(id, text, status, created_at) VALUES(1,'Research SSO vendors for authentication','suggested',1);
             INSERT INTO todos(id, text, status, created_at) VALUES(2,'Send the invoice','open',2);
             INSERT INTO todos(id, text, status, created_at) VALUES(3,'Fix the authentication redirect','done',3);
             INSERT INTO jira_issues(key, summary, status, seen_at) VALUES('AD-12','Login with phone number','In Progress',1);
             INSERT INTO people(name) VALUES('Jazer Ross');
             INSERT INTO selections(integration, kind, ref, label, created_at) VALUES('slack','channel','C1','design',1);
             INSERT INTO meetings(id, title, started_at, attendees) VALUES('m1','Weekly sync',1,'[\"Jazer Ross\"]');",
        )
        .unwrap();
        let all = resolve(&conn, "the task for the authentication feature", &[], 10).unwrap();
        assert_eq!(
            all.iter()
                .map(|c| (c.kind, c.id.as_str()))
                .collect::<Vec<_>>(),
            [("todo", "1"), ("todo", "3")],
            "{all:?}"
        );
        assert_eq!(
            all[0].status.as_deref(),
            Some("suggested"),
            "a suggested todo is a candidate too"
        );
        let k = resolve(&conn, "AD 12", &[], 5).unwrap();
        assert_eq!(
            (k[0].kind, k[0].id.as_str(), k[0].why.as_str()),
            ("jira", "AD-12", "its key")
        );
        let p = resolve(&conn, "Jusar", &["person".into()], 5).unwrap();
        assert_eq!(p[0].label, "Jazer Ross");
        let s = resolve(&conn, "design channel", &[], 5).unwrap();
        assert_eq!((s[0].kind, s[0].id.as_str()), ("slack", "C1"));
        let m = resolve(&conn, "the call with Jazer", &["meeting".into()], 5).unwrap();
        assert_eq!(m[0].id, "m1");
        assert!(
            resolve(&conn, "the", &[], 5).unwrap().is_empty(),
            "filler alone names nothing"
        );
    }
}
