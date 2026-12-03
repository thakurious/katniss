//! Finding a file by what the person remembers of its name ("the vacation trip video"), D82. Host-side and read-only: it
//! returns paths, sizes and times, never contents. Secret files, hidden folders and build/cache folders are skipped, and
//! the walk is bounded (entries and time), so an honest "I didn't find it" arrives in seconds. Pure over the file system
//! it is given: tests run on a temporary folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use walkdir::WalkDir;

use crate::files::is_secret;

/// What kind of thing is wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Any,
    Video,
    Audio,
    Image,
    Document,
    Folder,
}

const VIDEO: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "avi", "m4v", "wmv", "flv", "mpg", "mpeg", "ogv",
];
const AUDIO: &[&str] = &["mp3", "flac", "ogg", "opus", "m4a", "wav", "aac", "wma"];
const IMAGE: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "heic", "avif", "tiff",
];
const DOCUMENT: &[&str] = &[
    "pdf", "doc", "docx", "odt", "txt", "md", "rtf", "epub", "xls", "xlsx", "csv", "ppt", "pptx",
    "odp", "ods",
];

impl Kind {
    /// "video", "videos", "movie", "film", "song", "picture", "photo", "document", "folder", … (anything else is `Any`).
    pub fn parse(s: &str) -> Kind {
        match s.trim().to_lowercase().trim_end_matches('s') {
            "video" | "movie" | "film" | "clip" | "recording" => Kind::Video,
            "audio" | "music" | "song" | "track" | "podcast" => Kind::Audio,
            "image" | "picture" | "photo" | "pic" | "screenshot" => Kind::Image,
            "document" | "doc" | "pdf" | "text" | "spreadsheet" | "slide" => Kind::Document,
            "folder" | "directory" | "dir" => Kind::Folder,
            _ => Kind::Any,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Any => "any",
            Kind::Video => "video",
            Kind::Audio => "audio",
            Kind::Image => "image",
            Kind::Document => "document",
            Kind::Folder => "folder",
        }
    }

    fn wants(self, path: &Path, is_dir: bool) -> bool {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        match self {
            Kind::Any => true,
            Kind::Folder => is_dir,
            Kind::Video => !is_dir && VIDEO.contains(&ext.as_str()),
            Kind::Audio => !is_dir && AUDIO.contains(&ext.as_str()),
            Kind::Image => !is_dir && IMAGE.contains(&ext.as_str()),
            Kind::Document => !is_dir && DOCUMENT.contains(&ext.as_str()),
        }
    }
}

/// Folders never walked: build output, caches, dependencies, version control.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "__pycache__",
    "venv",
    "site-packages",
    "dist",
    "build",
];

#[derive(Debug, Clone)]
pub struct Query {
    /// The words, as the person said the name: "vacation trip".
    pub words: String,
    pub kind: Kind,
    /// Tiers of folders, searched in order; the search stops after the first tier that has a hit.
    pub tiers: Vec<Vec<PathBuf>>,
    pub limit: usize,
    pub max_visited: usize,
    pub budget: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    /// Unix seconds.
    pub modified: i64,
    pub score: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// Best first, at most `limit`.
    pub hits: Vec<Hit>,
    /// How many matched in all.
    pub total: usize,
    /// The folders that were walked.
    pub searched: Vec<PathBuf>,
    /// False when the walk was cut by its entry or time limit before it finished.
    pub complete: bool,
}

/// Lowercase words of a name: anything that isn't a letter or a digit separates ("Vacation_Trip-2024" → vacation trip 2024).
fn words_of(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// 0 = no match. A file whose name holds the whole phrase beats one that holds the words apart, which beats one whose
/// folder holds them.
fn score(name_words: &[String], dir_words: &[String], want: &[String]) -> u32 {
    if want.is_empty() {
        return 0;
    }
    let holds = |hay: &[String]| {
        want.iter()
            .all(|w| hay.iter().any(|h| h.contains(w.as_str())))
    };
    if name_words == want {
        return 100;
    }
    if name_words
        .windows(want.len())
        .any(|win| win.iter().zip(want).all(|(h, w)| h.contains(w.as_str())))
    {
        return 80;
    }
    if holds(name_words) {
        return 50;
    }
    let both: Vec<String> = dir_words.iter().chain(name_words).cloned().collect();
    if holds(&both) {
        return 20;
    }
    0
}

pub fn find(q: &Query) -> Found {
    let want = words_of(&q.words);
    let mut out = Found {
        complete: true,
        ..Found::default()
    };
    if want.is_empty() {
        return out;
    }
    let began = Instant::now();
    let mut visited = 0usize;
    let mut done: HashSet<PathBuf> = HashSet::new();
    let mut all: Vec<Hit> = Vec::new();
    'tiers: for tier in &q.tiers {
        for root in tier {
            if !root.is_dir() || done.contains(root) {
                continue;
            }
            out.searched.push(root.clone());
            let skip: Vec<PathBuf> = done.iter().cloned().collect();
            let walk = WalkDir::new(root)
                .follow_links(false)
                .into_iter()
                .filter_entry(|e| {
                    if e.depth() == 0 {
                        return true;
                    }
                    let name = e.file_name().to_string_lossy();
                    if name.starts_with('.') {
                        return false;
                    }
                    if e.file_type().is_dir() {
                        return !SKIP_DIRS.contains(&name.as_ref())
                            && !skip.iter().any(|s| s == e.path());
                    }
                    true
                });
            for e in walk.flatten() {
                visited += 1;
                if visited > q.max_visited || began.elapsed() > q.budget {
                    out.complete = false;
                    break 'tiers;
                }
                if e.depth() == 0 {
                    continue;
                }
                let is_dir = e.file_type().is_dir();
                if !is_dir && !e.file_type().is_file() {
                    continue;
                }
                let path = e.path();
                if !q.kind.wants(path, is_dir) || is_secret(path) {
                    continue;
                }
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                let name_words = words_of(stem);
                let dir_words = path
                    .strip_prefix(root)
                    .ok()
                    .and_then(|r| r.parent())
                    .map(|p| words_of(&p.to_string_lossy()))
                    .unwrap_or_default();
                let s = score(&name_words, &dir_words, &want);
                if s == 0 {
                    continue;
                }
                let md = e.metadata().ok();
                all.push(Hit {
                    path: path.to_path_buf(),
                    is_dir,
                    size: md.as_ref().map_or(0, |m| m.len()),
                    modified: md
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs() as i64),
                    score: s,
                });
            }
            done.insert(root.clone());
        }
        if !all.is_empty() {
            break;
        }
    }
    out.total = all.len();
    all.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(b.modified.cmp(&a.modified))
            .then(a.path.cmp(&b.path))
    });
    all.truncate(q.limit.max(1));
    out.hits = all;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tree(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("katniss-find-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in [
            "Videos",
            "Videos/Goa Vacation Trip",
            "Downloads",
            "Documents",
            ".hidden",
            "Videos/node_modules",
            ".ssh",
        ] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in [
            "Videos/Vacation_Trip_2024.mp4",
            "Videos/vacation trip (old).mkv",
            "Videos/Goa Vacation Trip/IMG_0001.mp4",
            "Videos/trip to the office.mp4",
            "Downloads/vacation trip notes.pdf",
            ".hidden/vacation trip.mp4",
            "Videos/node_modules/vacation trip.mp4",
            ".ssh/vacation trip.mp4",
        ] {
            fs::write(root.join(f), "x").unwrap();
        }
        root
    }

    fn q(root: &Path, words: &str, kind: Kind) -> Query {
        Query {
            words: words.into(),
            kind,
            tiers: vec![
                vec![root.join("Videos"), root.join("Downloads")],
                vec![root.to_path_buf()],
            ],
            limit: 10,
            max_visited: 10_000,
            budget: Duration::from_secs(5),
        }
    }

    #[test]
    fn the_whole_phrase_beats_the_words_apart_and_the_folder_comes_last() {
        let root = tree("rank");
        let f = find(&q(&root, "vacation trip", Kind::Video));
        let names: Vec<String> = f
            .hits
            .iter()
            .map(|h| h.path.file_name().unwrap().to_string_lossy().into())
            .collect();
        // Both whole-phrase names first, then the one that only has the folder (IMG_0001); the hidden, the skipped
        // folder, the secret folder, the pdf (not a video) and "trip to the office" (one word) are absent.
        assert_eq!(f.total, 3, "{names:?}");
        assert!(names[0].to_lowercase().starts_with("vacation"), "{names:?}");
        assert!(names[1].to_lowercase().starts_with("vacation"), "{names:?}");
        assert_eq!(names[2], "IMG_0001.mp4");
        assert!(f.complete);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn it_stops_after_the_first_tier_with_a_hit_and_goes_on_when_there_is_none() {
        let root = tree("tiers");
        // In the first tier: a hit, so the home-wide walk never happens.
        let f = find(&q(&root, "vacation trip notes", Kind::Any));
        assert_eq!(f.total, 1);
        assert_eq!(f.searched.len(), 2, "{:?}", f.searched);
        // Nothing in the first tier: the second runs and is reported.
        fs::write(root.join("Documents/tax return 2025.pdf"), "x").unwrap();
        let f = find(&q(&root, "tax return", Kind::Document));
        assert_eq!(f.total, 1);
        assert_eq!(f.searched.len(), 3, "{:?}", f.searched);
        // The hidden folder, the secret one and node_modules are never walked, even from the top.
        let mut top = q(&root, "vacation trip", Kind::Video);
        top.tiers = vec![vec![root.clone()]];
        assert_eq!(find(&top).total, 3);
        // Nothing at all: an empty answer that says it looked everywhere and finished.
        let f = find(&q(&root, "no such thing", Kind::Any));
        assert!(f.hits.is_empty() && f.complete);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_cut_walk_says_so() {
        let root = tree("cut");
        let mut query = q(&root, "vacation trip", Kind::Video);
        query.max_visited = 2;
        let f = find(&query);
        assert!(!f.complete);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn kinds_are_said_in_the_persons_words() {
        assert_eq!(Kind::parse("videos"), Kind::Video);
        assert_eq!(Kind::parse("movie"), Kind::Video);
        assert_eq!(Kind::parse("photo"), Kind::Image);
        assert_eq!(Kind::parse("song"), Kind::Audio);
        assert_eq!(Kind::parse("folder"), Kind::Folder);
        assert_eq!(Kind::parse("file"), Kind::Any);
        assert_eq!(Kind::parse(""), Kind::Any);
    }
}
