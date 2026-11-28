//! Obsidian writer (PLAN §1.9, A4.1): notes made of Katniss-owned regions between
//! `<!-- katniss:begin NAME -->` and `<!-- katniss:end NAME -->`. Text outside the markers belongs to
//! the user and is never touched. A region the user edited (its text no longer hashes to what Katniss
//! last wrote) is left alone and reported, never overwritten. Writes are atomic (a temporary file in
//! the same folder, then `rename`), skipped while a sync-conflict copy of the note exists, redacted
//! first (§1.6), and idempotent: the same content leaves the file, and its mtime, untouched. A note
//! the user renamed or moved is found again by its `katniss_id` in the frontmatter.

pub mod bases;
pub mod canvas;
pub mod daybook;
pub mod frontmatter;
pub mod meeting;
pub mod names;
pub mod notes;
pub mod sync;
pub mod todos;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use katniss_core::redact::redact;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

pub use frontmatter::Value;

const BEGIN: &str = "<!-- katniss:begin ";
const END: &str = "<!-- katniss:end ";
/// Markers and the id key of notes written before D47 (Almanac): still read; a region is rewritten with the new markers
/// when it next changes, and the id line when the note's frontmatter is next written.
const LEGACY_BEGIN: &str = "<!-- almanac:begin ";
const LEGACY_END: &str = "<!-- almanac:end ";
pub(crate) const LEGACY_ID: &str = "almanac_id:";
const CLOSE: &str = " -->";
/// The region hash that means "the user keeps this region; stop managing it".
const FROZEN: &str = "frozen";

/// One note Katniss wants on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// Stable identity, written to the frontmatter (`katniss_id`).
    pub id: String,
    /// Where to create it, relative to the vault root. Ignored once the note exists somewhere.
    pub path: PathBuf,
    /// Written as the file's `# title` heading on creation (outside every region).
    pub title: String,
    /// Frontmatter keys Katniss owns. Other keys in the file are the user's and stay.
    pub frontmatter: Vec<(String, Value)>,
    /// `(name, markdown)` in order.
    pub regions: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Created,
    Updated,
    Unchanged,
    /// The note had a region the user edited; those regions were not touched, the rest was written.
    UserEdited(Vec<String>),
    /// A sync-conflict copy sits next to the note: nothing was written.
    SyncConflict(PathBuf),
}

#[derive(Debug)]
pub enum Error {
    Io(PathBuf, std::io::Error),
    Db(rusqlite::Error),
    /// A region marker is broken (begin without end, or a repeated name).
    Markers(PathBuf, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(p, e) => write!(f, "{}: {e}", p.display()),
            Error::Db(e) => write!(f, "database: {e}"),
            Error::Markers(p, m) => write!(f, "{}: {m}", p.display()),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e)
    }
}

pub struct Vault {
    pub root: PathBuf,
}

pub fn hash(text: &str) -> String {
    let d = Sha256::digest(normalise(text).as_bytes());
    d.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// A region's body is compared without its surrounding blank lines and trailing spaces.
fn normalise(text: &str) -> String {
    text.trim_matches('\n')
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

impl Vault {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn available(&self) -> bool {
        self.root.is_dir()
    }

    /// Writes `note`, or leaves it exactly as it is. See the module docs for the rules.
    pub fn write(&self, conn: &Connection, note: &Note, now: i64) -> Result<Outcome, Error> {
        let regions: Vec<(String, String)> = note
            .regions
            .iter()
            .map(|(n, b)| (n.clone(), redact(b).text))
            .collect();
        let title = redact(&note.title).text;
        let known: Option<(String, String)> = conn
            .query_row(
                "SELECT path, COALESCE(region_hashes, '{}') FROM vault_files WHERE katniss_id=?1",
                [&note.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let mut hashes: BTreeMap<String, String> = known
            .as_ref()
            .and_then(|(_, h)| serde_json::from_str(h).ok())
            .unwrap_or_default();

        // Where is it? The recorded path, else a scan for the id (the user moved or renamed it), else new.
        let existing = known
            .as_ref()
            .map(|(p, _)| self.root.join(p))
            .filter(|p| p.is_file())
            .or_else(|| self.find_by_id(&note.id))
            // A file already sits where the note would go (a Maestro Daybook, or a note of the user's
            // with this name): adopt it and add our regions, never replace it. Unless it is another
            // Katniss note (two notes want the same name): then this one takes the next free name.
            .or_else(|| {
                Some(self.root.join(&note.path))
                    .filter(|p| p.is_file() && !belongs_to_another(p, &note.id))
            });
        let path = existing
            .clone()
            .unwrap_or_else(|| self.free_path(&note.path, &note.id));

        if let Some(copy) = conflict_copy(&path) {
            return Ok(Outcome::SyncConflict(copy));
        }

        let (text, outcome) = match &existing {
            None => {
                let text = render_new(note, &title, &regions);
                for (n, b) in &regions {
                    hashes.insert(n.clone(), hash(b));
                }
                (text, Outcome::Created)
            }
            Some(p) => {
                let current = std::fs::read_to_string(p).map_err(|e| Error::Io(p.clone(), e))?;
                let (text, edited) = merge(p, &current, note, &regions, &mut hashes)?;
                let outcome = if !edited.is_empty() {
                    Outcome::UserEdited(edited)
                } else if text == current {
                    Outcome::Unchanged
                } else {
                    Outcome::Updated
                };
                (text, outcome)
            }
        };

        let changed = existing.as_ref().is_none_or(|p| {
            std::fs::read_to_string(p)
                .map(|c| c != text)
                .unwrap_or(true)
        });
        if changed {
            atomic_write(&path, &text)?;
        }
        let rel = path.strip_prefix(&self.root).unwrap_or(&path);
        conn.execute(
            "INSERT INTO vault_files(katniss_id, path, region_hashes, written_at) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(katniss_id) DO UPDATE SET path=?2, region_hashes=?3,
               written_at=CASE WHEN ?5 THEN ?4 ELSE written_at END",
            params![
                note.id,
                rel.to_string_lossy(),
                serde_json::to_string(&hashes).unwrap_or_default(),
                now,
                changed
            ],
        )?;
        Ok(outcome)
    }

    /// The user's answer to "You edited the generated part of X": `keep` freezes the region (Katniss
    /// stops writing it); otherwise the region is regenerated by the next `write`.
    pub fn resolve(
        &self,
        conn: &Connection,
        id: &str,
        region: &str,
        keep: bool,
    ) -> Result<(), Error> {
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT path, COALESCE(region_hashes, '{}') FROM vault_files WHERE katniss_id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((path, h)) = row else { return Ok(()) };
        let mut hashes: BTreeMap<String, String> = serde_json::from_str(&h).unwrap_or_default();
        if keep {
            hashes.insert(region.to_string(), FROZEN.into());
        } else {
            // The recorded hash becomes the file's current text, so the next write sees "unedited".
            let full = self.root.join(&path);
            let text = std::fs::read_to_string(&full).map_err(|e| Error::Io(full.clone(), e))?;
            if let Some(cur) = parse_regions(&full, &text)?.get(region) {
                hashes.insert(region.to_string(), hash(&cur.body));
            }
        }
        conn.execute(
            "UPDATE vault_files SET region_hashes=?2 WHERE katniss_id=?1",
            params![id, serde_json::to_string(&hashes).unwrap_or_default()],
        )?;
        Ok(())
    }

    /// `rel` under the root, or `name (2).md`, `name (3).md`… when another Katniss note holds it.
    fn free_path(&self, rel: &Path, id: &str) -> PathBuf {
        let first = self.root.join(rel);
        if !first.is_file() || !belongs_to_another(&first, id) {
            return first;
        }
        let stem = rel
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        (2..)
            .map(|n| {
                self.root
                    .join(rel.with_file_name(format!("{stem} ({n}).md")))
            })
            .find(|p| !p.exists())
            .unwrap_or(first)
    }

    /// Finds a note by its `katniss_id` anywhere under the vault (the user moved it).
    pub fn find_by_id(&self, id: &str) -> Option<PathBuf> {
        // Ids like `session:claude:x` are quoted by the renderer: search for the line as written.
        let needle = frontmatter::line("katniss_id", &Value::Str(id.to_string()));
        let legacy = frontmatter::line("almanac_id", &Value::Str(id.to_string()));
        let mut stack = vec![self.root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue; // .obsidian, .trash, .git
                }
                if p.is_dir() {
                    stack.push(p);
                } else if name.ends_with(".md")
                    && head(&p)
                        .lines()
                        .any(|l| l.trim() == needle || l.trim() == legacy)
                {
                    return Some(p);
                }
            }
        }
        None
    }
}

/// Whether the file is a Katniss note with a different id.
fn belongs_to_another(path: &Path, id: &str) -> bool {
    head(path)
        .lines()
        .find_map(|l| {
            l.strip_prefix("katniss_id:")
                .or_else(|| l.strip_prefix(LEGACY_ID))
        })
        .is_some_and(|v| v.trim().trim_matches('"') != id)
}

/// The first part of a file: the frontmatter lives there.
fn head(p: &Path) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; 4096];
    let n = std::fs::File::open(p)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Obsidian Sync and Syncthing leave `note (conflicted copy …).md` / `note.sync-conflict-….md`.
fn conflict_copy(path: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let dir = path.parent()?;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(&stem)
            && name != path.file_name()?.to_string_lossy()
            && (name.contains("(conflicted copy") || name.contains(".sync-conflict-"))
        {
            return Some(e.path());
        }
    }
    None
}

fn atomic_write(path: &Path, text: &str) -> Result<(), Error> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::Io(dir.to_path_buf(), e))?;
    }
    let tmp = path.with_extension("md.katniss-tmp");
    std::fs::write(&tmp, text).map_err(|e| Error::Io(tmp.clone(), e))?;
    std::fs::rename(&tmp, path).map_err(|e| Error::Io(path.to_path_buf(), e))
}

fn marker(kind: &str, name: &str) -> String {
    format!("{kind}{name}{CLOSE}")
}

fn render_new(note: &Note, title: &str, regions: &[(String, String)]) -> String {
    let mut out = frontmatter::render(&with_id(note));
    out.push_str(&format!("\n# {title}\n"));
    for (name, body) in regions {
        out.push('\n');
        out.push_str(&region_text(name, body));
    }
    out
}

fn with_id(note: &Note) -> Vec<(String, Value)> {
    let mut fm = vec![("katniss_id".to_string(), Value::Str(note.id.clone()))];
    fm.extend(note.frontmatter.iter().cloned());
    fm
}

fn region_text(name: &str, body: &str) -> String {
    format!(
        "{}\n{}\n{}\n",
        marker(BEGIN, name),
        body.trim_matches('\n'),
        marker(END, name)
    )
}

#[derive(Debug, Clone)]
struct Found {
    /// Byte range of the whole region including both markers (and the newline after the end marker).
    start: usize,
    end: usize,
    body: String,
}

fn parse_regions(path: &Path, text: &str) -> Result<BTreeMap<String, Found>, Error> {
    let mut out = BTreeMap::new();
    let mut at = 0;
    loop {
        // The next begin marker, new or legacy; its end marker is of the same kind.
        let (b, begin, end_kind) = match (text[at..].find(BEGIN), text[at..].find(LEGACY_BEGIN)) {
            (Some(n), Some(o)) if o < n => (o, LEGACY_BEGIN, LEGACY_END),
            (Some(n), _) => (n, BEGIN, END),
            (None, Some(o)) => (o, LEGACY_BEGIN, LEGACY_END),
            (None, None) => break,
        };
        let start = at + b;
        let name_from = start + begin.len();
        let Some(close) = text[name_from..].find(CLOSE) else {
            return Err(Error::Markers(
                path.to_path_buf(),
                "unterminated begin marker".into(),
            ));
        };
        let name = text[name_from..name_from + close].to_string();
        let body_from = name_from + close + CLOSE.len();
        let end_marker = marker(end_kind, &name);
        let Some(e) = text[body_from..].find(&end_marker) else {
            return Err(Error::Markers(
                path.to_path_buf(),
                format!("region {name:?} has no end marker"),
            ));
        };
        let body = text[body_from..body_from + e].to_string();
        let mut end = body_from + e + end_marker.len();
        if text[end..].starts_with('\n') {
            end += 1;
        }
        if out
            .insert(name.clone(), Found { start, end, body })
            .is_some()
        {
            return Err(Error::Markers(
                path.to_path_buf(),
                format!("region {name:?} appears twice"),
            ));
        }
        at = end;
    }
    Ok(out)
}

/// Applies `regions` and the frontmatter to the file text. Returns the new text and the names of
/// regions the user had edited (left as they are).
fn merge(
    path: &Path,
    current: &str,
    note: &Note,
    regions: &[(String, String)],
    hashes: &mut BTreeMap<String, String>,
) -> Result<(String, Vec<String>), Error> {
    let found = parse_regions(path, current)?;
    let mut edited = Vec::new();
    // Replace from the back so earlier byte ranges stay valid.
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut appended = String::new();
    for (name, body) in regions {
        match found.get(name) {
            Some(f) => {
                let theirs = hash(&f.body);
                match hashes.get(name).map(String::as_str) {
                    Some(FROZEN) => {}
                    Some(mine) if mine != theirs => edited.push(name.clone()),
                    // Never written by us before (a Maestro region, or the first time): take it over
                    // only when it is empty; otherwise it is the user's text.
                    None if !normalise(&f.body).is_empty() && theirs != hash(body) => {
                        edited.push(name.clone())
                    }
                    _ => {
                        if theirs != hash(body) {
                            edits.push((f.start, f.end, region_text(name, body)));
                        }
                        hashes.insert(name.clone(), hash(body));
                    }
                }
            }
            None => {
                appended.push('\n');
                appended.push_str(&region_text(name, body));
                hashes.insert(name.clone(), hash(body));
            }
        }
    }
    let mut text = current.to_string();
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (s, e, t) in edits {
        text.replace_range(s..e, &t);
    }
    if !appended.is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&appended);
    }
    let text = frontmatter::update(&text, &with_id(note));
    Ok((text, edited))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashing_ignores_blank_edges_and_trailing_spaces() {
        assert_eq!(hash("\na  \nb\n\n"), hash("a\nb"));
        assert_ne!(hash("a"), hash("b"));
    }

    #[test]
    fn regions_are_found_with_their_ranges() {
        let t = "x\n<!-- katniss:begin a -->\nbody\n<!-- katniss:end a -->\ntail\n";
        let r = parse_regions(Path::new("t.md"), t).unwrap();
        let a = &r["a"];
        assert_eq!(
            &t[a.start..a.end],
            "<!-- katniss:begin a -->\nbody\n<!-- katniss:end a -->\n"
        );
        assert_eq!(a.body.trim(), "body");
        assert!(parse_regions(Path::new("t.md"), "<!-- katniss:begin a -->").is_err());
        assert!(parse_regions(
            Path::new("t.md"),
            "<!-- katniss:begin a -->\n<!-- katniss:end a -->\n<!-- katniss:begin a -->\n<!-- katniss:end a -->"
        )
        .is_err());
    }

    #[test]
    fn notes_written_before_the_rename_are_still_ours() {
        // D47: an Almanac note's regions and id are read; a changed region is written with the new markers.
        let t = "---\nalmanac_id: s1\n---\n\n# T\n<!-- almanac:begin a -->\nold\n<!-- almanac:end a -->\ntail\n";
        let r = parse_regions(Path::new("n.md"), t).unwrap();
        assert_eq!(r["a"].body.trim(), "old");
        let fm = frontmatter::update(t, &[("katniss_id".into(), Value::Str("s1".into()))]);
        assert!(fm.starts_with("---\nkatniss_id: s1\n---\n"), "{fm}");
        assert!(!fm.contains("almanac_id"));
    }
}
