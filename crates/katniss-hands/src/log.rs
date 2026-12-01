//! The action log (`docs/SELF-CARE.md` §10.7): `actions.jsonl`, 0600, append-only, every hands action.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use katniss_core::redact::redact;
use serde_json::{json, Value};

use crate::{Error, Result};

pub struct ActionLog {
    pub path: PathBuf,
}

/// Everything a line records. Text fields are redacted before they are written.
#[derive(Debug, Clone, Default)]
pub struct Entry<'a> {
    pub at: i64,
    pub action: &'a str,
    /// What the person said, if she was asked something.
    pub heard: Option<&'a str>,
    pub conversation: Option<i64>,
    /// The command line or the arguments, in words.
    pub what: &'a str,
    pub cwd: Option<&'a Path>,
    /// `run`, `ask`, `ran_after_yes`, `refused`.
    pub tier: &'a str,
    pub why: Vec<String>,
    pub code: Option<i32>,
    pub millis: Option<u128>,
    pub output: Option<&'a str>,
    pub bytes_out: Option<usize>,
    /// The id the undo store keeps the originals under, if any were kept.
    pub undo: Option<&'a str>,
    pub extra: Option<Value>,
}

impl ActionLog {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("actions.jsonl"),
        }
    }

    /// Writes the line and returns its id (the line number, 1-based).
    pub fn append(&self, e: &Entry<'_>) -> Result<u64> {
        if let Some(d) = self.path.parent() {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(d)?;
        }
        let id = self.count() + 1;
        let out = e.output.map(|o| {
            let r = redact(o).text;
            if r.len() > 2048 {
                let cut = (0..=2048)
                    .rev()
                    .find(|i| r.is_char_boundary(*i))
                    .unwrap_or(0);
                format!("{}…", &r[..cut])
            } else {
                r
            }
        });
        let line = json!({
            "id": id, "at": e.at, "action": e.action, "heard": e.heard.map(|h| redact(h).text),
            "conversation": e.conversation, "what": redact(e.what).text, "cwd": e.cwd,
            "tier": e.tier, "why": e.why.iter().map(|w| redact(w).text).collect::<Vec<_>>(),
            "code": e.code, "millis": e.millis, "output": out, "bytes_out": e.bytes_out,
            "undo": e.undo, "extra": e.extra,
        });
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        f.write_all(format!("{line}\n").as_bytes())
            .map_err(Error::from)?;
        Ok(id)
    }

    pub fn count(&self) -> u64 {
        std::fs::read_to_string(&self.path).map_or(0, |t| t.lines().count() as u64)
    }

    /// The newest `n` entries, newest first; `since` keeps only those at or after that time; `action` filters.
    pub fn read(&self, n: usize, since: Option<i64>, action: Option<&str>) -> Vec<Value> {
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        text.lines()
            .rev()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| since.is_none_or(|s| v["at"].as_i64().unwrap_or(0) >= s))
            .filter(|v| action.is_none_or(|a| v["action"] == a))
            .take(n)
            .collect()
    }

    pub fn get(&self, id: u64) -> Option<Value> {
        std::fs::read_to_string(&self.path)
            .ok()?
            .lines()
            .nth(id.checked_sub(1)? as usize)
            .and_then(|l| serde_json::from_str(l).ok())
    }

    /// Drops lines older than `keep_secs` (the log keeps 30 days; after that nothing about the action remains but a count).
    pub fn prune(&self, now: i64, keep_secs: i64) -> usize {
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        let (keep, drop): (Vec<&str>, Vec<&str>) = text.lines().partition(|l| {
            serde_json::from_str::<Value>(l)
                .ok()
                .is_none_or(|v| now - v["at"].as_i64().unwrap_or(now) <= keep_secs)
        });
        if drop.is_empty() {
            return 0;
        }
        let body = keep.iter().map(|l| format!("{l}\n")).collect::<String>();
        let _ = std::fs::write(&self.path, body);
        drop.len()
    }
}
