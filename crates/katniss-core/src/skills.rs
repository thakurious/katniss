//! Her skills (D68): how the person does a job, written once, loaded when a request is about that job. A skill is one
//! Markdown file in `<data>/skills/<name>.md`: a line `description:` saying when to use it, then the steps in words.
//! They are text for her to follow, nothing more: a skill never widens what she may do, every tool a step names still
//! goes through the same gate, previews and yes (D31, D64), and every write passes the redactor first.
//!
//! The person can write or edit the files by hand (the daemon reads them fresh each turn) or tell her ("remember how I do
//! a release: …"). A change keeps the text it replaced under `.history/`, a removal moves the file to `.trash/`, so each has
//! an undo; nothing here deletes a skill for good.

use std::path::{Path, PathBuf};

use crate::paths::Paths;

/// At most this many skills (her turn carries one line for each).
pub const MAX_SKILLS: usize = 60;
/// Characters in a skill's steps, and in the line that says when to use it.
pub const MAX_BODY: usize = 6000;
pub const MAX_DESCRIPTION: usize = 160;
/// Old versions kept for each skill.
const KEEP_HISTORY: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    /// The file's name without `.md`: lower case, digits and hyphens.
    pub name: String,
    /// One line: when to use it.
    pub description: String,
    /// The steps, Markdown.
    pub body: String,
    /// When the file last changed (Unix seconds).
    pub updated: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Something the person or model sent is not usable (the words say what).
    Invalid(String),
    /// No skill by that name, or nothing like it.
    NotFound(String),
    /// More than one skill matches the words (the names).
    Ambiguous(Vec<String>),
    /// The disk said no.
    Io(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Invalid(m) | Error::Io(m) => f.write_str(m),
            Error::NotFound(m) => f.write_str(m),
            Error::Ambiguous(n) => {
                write!(f, "{} skills match: {}. Say which.", n.len(), n.join(", "))
            }
        }
    }
}

impl std::error::Error for Error {}

fn io(e: std::io::Error) -> Error {
    Error::Io(e.to_string())
}

pub fn dir(paths: &Paths) -> PathBuf {
    paths.data_dir.join("skills")
}

/// `Cut a release!` → `cut-a-release`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(40).collect()
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2)
        .map(str::to_string)
        .collect()
}

/// `---\ndescription: …\n---\nsteps`. A file with no header is all steps.
fn parse(name: &str, text: &str, updated: i64) -> Skill {
    let t = text.trim_start_matches('\u{feff}');
    let (description, body) = match t.strip_prefix("---\n").and_then(|r| r.split_once("\n---")) {
        Some((head, rest)) => {
            let d = head
                .lines()
                .find_map(|l| l.strip_prefix("description:"))
                .map(|d| d.trim().trim_matches('"').to_string())
                .unwrap_or_default();
            (d, rest.trim_start_matches('\n').trim().to_string())
        }
        None => (String::new(), t.trim().to_string()),
    };
    Skill {
        name: name.to_string(),
        description,
        body,
        updated,
    }
}

fn render(description: &str, body: &str) -> String {
    format!("---\ndescription: {description}\n---\n{}\n", body.trim())
}

fn modified(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}

/// Every skill, by name.
pub fn list(dir: &Path) -> Vec<Skill> {
    let mut out: Vec<Skill> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_name()?.to_str()?.strip_suffix(".md")?.to_string();
            if name.starts_with('.') || name != slug(&name) {
                return None;
            }
            let text = std::fs::read_to_string(&p).ok()?;
            Some(parse(&name, &text, modified(&p)))
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// One line for each, for her turn: `name: when to use it`, at most `max` lines.
pub fn index(dir: &Path, max: usize) -> Vec<String> {
    list(dir)
        .into_iter()
        .take(max)
        .map(|s| {
            if s.description.is_empty() {
                s.name
            } else {
                format!("{}: {}", s.name, s.description)
            }
        })
        .collect()
}

/// A skill by its name, or by words that single one out (`the release one`).
pub fn find(dir: &Path, query: &str) -> Result<Skill, Error> {
    let all = list(dir);
    let q = slug(query);
    if let Some(s) = all.iter().find(|s| s.name == q) {
        return Ok(s.clone());
    }
    let qw = words(query);
    if qw.is_empty() {
        return Err(Error::Invalid("say which skill, by its name".into()));
    }
    let mut scored: Vec<(usize, &Skill)> = all
        .iter()
        .map(|s| {
            let hay = words(&format!("{} {}", s.name, s.description));
            (qw.iter().filter(|w| hay.contains(w)).count(), s)
        })
        .filter(|(n, _)| *n > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.cmp(&b.1.name)));
    match scored.as_slice() {
        [] => Err(Error::NotFound(format!(
            "I don't have a skill like \"{}\".",
            query.trim()
        ))),
        [(_, one)] => Ok((*one).clone()),
        [(a, one), (b, _), ..] if a > b => Ok((*one).clone()),
        many => Err(Error::Ambiguous(
            many.iter().take(4).map(|(_, s)| s.name.clone()).collect(),
        )),
    }
}

/// What a save did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub skill: Skill,
    /// A new skill, not a change to one.
    pub created: bool,
    /// The text it replaced (for the undo).
    pub previous: Option<Skill>,
    /// Secrets the redactor took out of the words.
    pub redacted: usize,
}

fn write_atomic(path: &Path, text: &str) -> Result<(), Error> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("md.tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(io)?;
    f.write_all(text.as_bytes()).map_err(io)?;
    f.sync_all().map_err(io)?;
    std::fs::rename(&tmp, path).map_err(io)
}

fn keep_history(dir: &Path, old: &Skill, now: i64) -> Result<(), Error> {
    let h = dir.join(".history");
    crate::paths::ensure_private_dir(&h).map_err(io)?;
    write_atomic(
        &h.join(format!("{}-{now}.md", old.name)),
        &render(&old.description, &old.body),
    )?;
    let mut mine: Vec<PathBuf> = std::fs::read_dir(&h)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&format!("{}-", old.name)))
        })
        .collect();
    mine.sort();
    while mine.len() > KEEP_HISTORY {
        let _ = std::fs::remove_file(mine.remove(0));
    }
    Ok(())
}

/// Writes a skill: a new one, or the person's change to one (the old text goes to `.history`). The same words saved
/// twice change nothing (idempotent): `created` is false and no history is kept.
pub fn save(
    dir: &Path,
    name: &str,
    description: &str,
    body: &str,
    now: i64,
) -> Result<Saved, Error> {
    let name = slug(name);
    if name.is_empty() {
        return Err(Error::Invalid(
            "a skill needs a name (letters, digits)".into(),
        ));
    }
    let description: String = crate::redact::redact(description)
        .text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if description.is_empty() || description.chars().count() > MAX_DESCRIPTION {
        return Err(Error::Invalid(format!(
            "say in one line, at most {MAX_DESCRIPTION} characters, when to use it"
        )));
    }
    let r = crate::redact::redact(body);
    let body = r.text.trim().to_string();
    if body.is_empty() {
        return Err(Error::Invalid("a skill needs its steps".into()));
    }
    if body.chars().count() > MAX_BODY {
        return Err(Error::Invalid(format!(
            "the steps are longer than {MAX_BODY} characters; keep the essentials"
        )));
    }
    crate::paths::ensure_private_dir(dir).map_err(io)?;
    let previous = list(dir).into_iter().find(|s| s.name == name);
    if previous.is_none() && list(dir).len() >= MAX_SKILLS {
        return Err(Error::Invalid(format!(
            "I keep at most {MAX_SKILLS} skills; remove one first"
        )));
    }
    let path = dir.join(format!("{name}.md"));
    if let Some(p) = &previous {
        if p.description == description && p.body == body {
            return Ok(Saved {
                skill: p.clone(),
                created: false,
                previous: Some(p.clone()),
                redacted: r.secrets,
            });
        }
        keep_history(dir, p, now)?;
    }
    write_atomic(&path, &render(&description, &body))?;
    Ok(Saved {
        skill: Skill {
            name,
            description,
            body,
            updated: modified(&path),
        },
        created: previous.is_none(),
        previous,
        redacted: r.secrets,
    })
}

/// Takes a skill away: the file moves to `.trash/` (the undo puts it back through [`save`]).
pub fn remove(dir: &Path, query: &str, now: i64) -> Result<Skill, Error> {
    let s = find(dir, query)?;
    let t = dir.join(".trash");
    crate::paths::ensure_private_dir(&t).map_err(io)?;
    std::fs::rename(
        dir.join(format!("{}.md", s.name)),
        t.join(format!("{}-{now}.md", s.name)),
    )
    .map_err(io)?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("katniss-skills-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_name_is_what_can_be_said() {
        assert_eq!(slug("Cut a release!"), "cut-a-release");
        assert_eq!(slug("  PR triage  "), "pr-triage");
        assert_eq!(slug("!!!"), "");
        assert_eq!(slug(&"a".repeat(80)).len(), 40);
    }

    #[test]
    fn a_skill_is_saved_found_by_its_words_changed_with_history_and_removed_with_a_way_back() {
        let d = tmp("flow");
        let a = save(
            &d,
            "Cut a release",
            "when I say ship it or cut a release",
            "1. Check main is green.\n2. Tag and push.\n3. Tell the team.",
            100,
        )
        .unwrap();
        assert!(a.created && a.previous.is_none());
        assert_eq!(a.skill.name, "cut-a-release");
        save(
            &d,
            "triage prs",
            "when I ask what needs my review",
            "Look at PRs waiting on me.",
            101,
        )
        .unwrap();
        // By name, by words, and a tie asks.
        assert_eq!(find(&d, "cut-a-release").unwrap().name, "cut-a-release");
        assert_eq!(find(&d, "the release one").unwrap().name, "cut-a-release");
        assert_eq!(find(&d, "review").unwrap().name, "triage-prs");
        assert!(matches!(
            find(&d, "nothing alike here"),
            Err(Error::NotFound(_))
        ));
        // The same words twice change nothing and keep no history.
        let same = save(
            &d,
            "cut a release",
            "when I say ship it or cut a release",
            &a.skill.body,
            102,
        )
        .unwrap();
        assert!(!same.created);
        assert!(!d.join(".history").exists());
        // A change keeps what it replaced.
        let c = save(
            &d,
            "cut a release",
            "when I say ship it",
            "1. Tag and push.",
            103,
        )
        .unwrap();
        assert_eq!(c.previous.as_ref().unwrap().body, a.skill.body);
        assert_eq!(std::fs::read_dir(d.join(".history")).unwrap().count(), 1);
        // The index is one line each, in order.
        assert_eq!(
            index(&d, 10),
            [
                "cut-a-release: when I say ship it",
                "triage-prs: when I ask what needs my review"
            ]
        );
        // Removing moves the file; its text comes back through save.
        let gone = remove(&d, "release", 104).unwrap();
        assert_eq!(gone.name, "cut-a-release");
        assert!(find(&d, "cut-a-release").is_err());
        assert_eq!(std::fs::read_dir(d.join(".trash")).unwrap().count(), 1);
        let back = save(&d, &gone.name, &gone.description, &gone.body, 105).unwrap();
        assert!(back.created);
        assert_eq!(list(&d).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_is_written_by_hand_is_read_and_what_is_unusable_is_refused() {
        let d = tmp("hand");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("standup.md"),
            "---\ndescription: \"when I ask for my standup\"\n---\n\nSay what I did yesterday.\n",
        )
        .unwrap();
        std::fs::write(d.join("no header.md"), "ignored: not a slug").unwrap();
        std::fs::write(d.join("plain.md"), "Just steps.").unwrap();
        let all = list(&d);
        assert_eq!(all.len(), 2, "{all:?}");
        let s = find(&d, "standup").unwrap();
        assert_eq!(
            (s.description.as_str(), s.body.as_str()),
            ("when I ask for my standup", "Say what I did yesterday.")
        );
        assert_eq!(find(&d, "plain").unwrap().description, "");
        assert!(save(&d, "", "d", "b", 1).is_err());
        assert!(save(&d, "x", "", "b", 1).is_err());
        assert!(save(&d, "x", "d", "  ", 1).is_err());
        assert!(save(&d, "x", &"d".repeat(MAX_DESCRIPTION + 1), "b", 1).is_err());
        assert!(save(&d, "x", "d", &"b".repeat(MAX_BODY + 1), 1).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_secret_in_the_steps_is_taken_out_before_it_is_written() {
        let d = tmp("secret");
        let r = save(
            &d,
            "deploy",
            "when I deploy",
            "Run it with token ghp_abcdefghijklmnopqrstuvwxyz0123456789AB then check.",
            1,
        )
        .unwrap();
        assert!(r.redacted >= 1, "{r:?}");
        assert!(!r.skill.body.contains("ghp_abcdef"));
        let on_disk = std::fs::read_to_string(d.join("deploy.md")).unwrap();
        assert!(!on_disk.contains("ghp_abcdef"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_number_of_skills_is_capped() {
        let d = tmp("cap");
        for i in 0..MAX_SKILLS {
            save(&d, &format!("skill {i}"), "when", "steps", 1).unwrap();
        }
        assert!(save(&d, "one more", "when", "steps", 1).is_err());
        // A change to one that exists is not "one more".
        assert!(save(&d, "skill 3", "when", "other steps", 2).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }
}
