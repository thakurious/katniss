//! The store: `<safe>/blobs/<ab>/<sha256>` (each file once), `snapshots/`, `changes/`, `journal.jsonl`, `last-good`.
//! Everything is written to a temporary name and renamed, so a crash leaves a whole file or none.

use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{io_at, Error, Result};

#[derive(Debug, Clone)]
pub struct Store {
    pub root: PathBuf,
}

/// The hex SHA-256 of a file, read in chunks.
pub fn hash_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path).map_err(|e| io_at(path, e))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| io_at(path, e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn private_dir(p: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .map_err(|e| io_at(p, e))
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn open(&self) -> Result<()> {
        for d in ["blobs", "snapshots", "changes", "staging"] {
            private_dir(&self.root.join(d))?;
        }
        Ok(())
    }

    pub fn blob(&self, sha: &str) -> PathBuf {
        self.root.join("blobs").join(&sha[..2]).join(sha)
    }

    pub fn snapshot_dir(&self, id: &str) -> PathBuf {
        self.root.join("snapshots").join(id)
    }

    pub fn change_file(&self, id: &str) -> PathBuf {
        self.root.join("changes").join(format!("{id}.json"))
    }

    pub fn staging_dir(&self, change: &str) -> PathBuf {
        self.root.join("staging").join(change)
    }

    /// Copies `src` into the store by content and returns its hash; a blob already there is not written again. The file
    /// is hashed as it is copied, so the hash is of what was stored.
    pub fn put(&self, src: &Path) -> Result<String> {
        let tmp = self
            .root
            .join("blobs")
            .join(format!(".put-{}", std::process::id()));
        let mut from = std::fs::File::open(src).map_err(|e| io_at(src, e))?;
        let mut to = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| io_at(&tmp, e))?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = from.read(&mut buf).map_err(|e| io_at(src, e))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            to.write_all(&buf[..n]).map_err(|e| io_at(&tmp, e))?;
        }
        to.sync_all().map_err(|e| io_at(&tmp, e))?;
        drop(to);
        let sha = hex(&h.finalize());
        let dest = self.blob(&sha);
        if dest.is_file() {
            let _ = std::fs::remove_file(&tmp);
            return Ok(sha);
        }
        private_dir(dest.parent().unwrap_or(&self.root))?;
        std::fs::rename(&tmp, &dest).map_err(|e| io_at(&dest, e))?;
        Ok(sha)
    }

    /// Whether the blob is there and still hashes to its name.
    pub fn blob_ok(&self, sha: &str) -> bool {
        let p = self.blob(sha);
        p.is_file() && hash_file(&p).is_ok_and(|h| h == sha)
    }

    /// Writes `bytes` to `path` whole (temporary name, then rename), with `mode`.
    pub fn write_atomic(&self, path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
        if let Some(d) = path.parent() {
            private_dir(d)?;
        }
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(mode)
                .open(&tmp)
                .map_err(|e| io_at(&tmp, e))?;
            f.write_all(bytes).map_err(|e| io_at(&tmp, e))?;
            f.sync_all().map_err(|e| io_at(&tmp, e))?;
        }
        std::fs::rename(&tmp, path).map_err(|e| io_at(path, e))
    }

    /// One line in `journal.jsonl`: what happened, when, and the fields given.
    pub fn journal(&self, at: i64, event: &str, mut fields: Value) {
        fields["at"] = json!(at);
        fields["event"] = json!(event);
        let line = format!("{fields}\n");
        let path = self.root.join("journal.jsonl");
        if private_dir(&self.root).is_ok() {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(path)
            {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }

    /// The journal's last `n` lines, newest last.
    pub fn journal_tail(&self, n: usize) -> Vec<Value> {
        let text = std::fs::read_to_string(self.root.join("journal.jsonl")).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(n)..]
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    pub fn last_good(&self) -> Option<String> {
        std::fs::read_to_string(self.root.join("last-good"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn set_last_good(&self, id: &str) -> Result<()> {
        self.write_atomic(
            &self.root.join("last-good"),
            format!("{id}\n").as_bytes(),
            0o600,
        )
    }

    pub fn read_json(&self, path: &Path) -> Result<Value> {
        let text = std::fs::read_to_string(path).map_err(|e| io_at(path, e))?;
        serde_json::from_str(&text).map_err(Error::from)
    }

    /// Copies a file with its mode (a blob to its place, a place to a copy).
    pub fn copy_mode(from: &Path, to: &Path, mode: u32) -> Result<()> {
        std::fs::copy(from, to).map_err(|e| io_at(to, e))?;
        std::fs::set_permissions(to, std::fs::Permissions::from_mode(mode))
            .map_err(|e| io_at(to, e))
    }
}
