//! Files downloaded from Slack on request (`slack_file_download`): where they live and what is kept beside each.
//!
//! `<data>/slack-files/<channel>/<message ts>/<file id>-<name>` is the file itself (0600). Beside it:
//! `<file>.katniss-meta.json` (what Slack said about it and where it came from) and `<file>.katniss.txt` (the text found in
//! it, redacted, pages separated by a form feed). The index reads the folder (it needs no database table), so what is
//! downloaded is found by meaning, and a file that is deleted drops out of the index.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::Paths;

pub const META_SUFFIX: &str = ".katniss-meta.json";
pub const TEXT_SUFFIX: &str = ".katniss.txt";
/// Between the pages of a file's text.
pub const PAGE_BREAK: char = '\u{c}';

/// The folder every download goes under.
pub fn root(paths: &Paths) -> PathBuf {
    paths.data_dir.join("slack-files")
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub mimetype: String,
    #[serde(default)]
    pub filetype: String,
    /// Slack's `mode` (`snippet`, `hosted`, …).
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub size: u64,
    pub channel: String,
    /// The message the file was sent in.
    pub ts: String,
    #[serde(default)]
    pub permalink: String,
    #[serde(default)]
    pub downloaded_at: i64,
}

impl Meta {
    /// The message's time in seconds (the part of its ts before the dot).
    pub fn secs(&self) -> i64 {
        self.ts
            .split('.')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(self.downloaded_at)
    }
}

/// The sidecars of a downloaded file.
pub fn meta_path(file: &Path) -> PathBuf {
    sidecar(file, META_SUFFIX)
}

pub fn text_path(file: &Path) -> PathBuf {
    sidecar(file, TEXT_SUFFIX)
}

fn sidecar(file: &Path, suffix: &str) -> PathBuf {
    let mut s = file.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// One downloaded file: where it is, what is known about it, and the text found in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub path: PathBuf,
    pub meta: Meta,
    pub pages: Vec<String>,
}

/// Every downloaded file that has a text found in it, oldest folder first (so the order is stable).
pub fn all_with_text(root: &Path) -> Vec<Stored> {
    let mut out = Vec::new();
    let Ok(channels) = std::fs::read_dir(root) else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for ch in channels.flatten().filter(|e| e.path().is_dir()) {
        if ch.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if let Ok(msgs) = std::fs::read_dir(ch.path()) {
            dirs.extend(msgs.flatten().map(|m| m.path()).filter(|p| p.is_dir()));
        }
    }
    dirs.sort();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut metas: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.to_string_lossy().ends_with(META_SUFFIX))
            .collect();
        metas.sort();
        for m in metas {
            let name = m.to_string_lossy();
            let file = PathBuf::from(&name[..name.len() - META_SUFFIX.len()]);
            let Some(meta) = std::fs::read_to_string(&m)
                .ok()
                .and_then(|t| serde_json::from_str::<Meta>(&t).ok())
            else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(text_path(&file)) else {
                continue;
            };
            if !file.is_file() || text.trim().is_empty() {
                continue;
            }
            let pages = text.split(PAGE_BREAK).map(str::to_string).collect();
            out.push(Stored {
                path: file,
                meta,
                pages,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecars_sit_beside_the_file_and_only_files_with_text_are_listed() {
        let root = std::env::temp_dir().join(format!("slackfiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = root.join("D1").join("10.000001");
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("F1-a.pdf");
        std::fs::write(&f, "x").unwrap();
        let meta = Meta {
            id: "F1".into(),
            name: "a.pdf".into(),
            channel: "D1".into(),
            ts: "10.000001".into(),
            ..Default::default()
        };
        std::fs::write(meta_path(&f), serde_json::to_string(&meta).unwrap()).unwrap();
        assert!(all_with_text(&root).is_empty(), "no text, nothing to index");
        std::fs::write(text_path(&f), format!("one{PAGE_BREAK}two")).unwrap();
        let all = all_with_text(&root);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].pages, vec!["one", "two"]);
        assert_eq!(all[0].meta.secs(), 10);
        assert_eq!(
            meta_path(&f).file_name().unwrap(),
            "F1-a.pdf.katniss-meta.json"
        );
        // A file that was deleted is not listed.
        std::fs::remove_file(&f).unwrap();
        assert!(all_with_text(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
