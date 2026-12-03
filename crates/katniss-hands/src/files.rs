//! Files (`docs/SELF-CARE.md` §10.6): reading, writing, editing, copying, moving, making folders and trashing, each with the
//! original kept in the undo store first (content-addressed, 50 MB a file, 7 days). The host does these itself with
//! `std::fs`, after the caller has checked the paths: nothing here goes through a shell.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use katniss_safe::store::Store;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

pub const MAX_KEPT: u64 = 50 * 1024 * 1024;
pub const KEEP_SECS: i64 = 7 * 86_400;

/// Files that are secrets: never read, whatever the person asks (CLAUDE.md, PLAN §1.10).
pub fn is_secret(p: &Path) -> bool {
    let s = p.to_string_lossy().to_lowercase();
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();
    const DIRS: &[&str] = &[
        "/.ssh/",
        "/.gnupg/",
        "/.aws/",
        "/.kube/",
        "/.docker/config",
        "/.config/gh/",
        "/.config/gcloud/",
        "/.password-store/",
        "/.local/share/keyrings/",
        "/.config/1password",
        "/.config/bitwarden",
        "/katniss/keep.",
    ];
    const NAMES: &[&str] = &[
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".git-credentials",
        "credentials",
        "credentials.json",
        "secrets.json",
        "secrets.toml",
        "token",
        "tokens.json",
        "auth.json",
        "login data",
        "cookies",
        "cookies.sqlite",
        "key4.db",
        "logins.json",
        "keep.vault",
        "keep.prev",
        "keep.key",
    ];
    DIRS.iter().any(|d| s.contains(d))
        || NAMES.iter().any(|n| name == *n)
        || name.starts_with(".env")
        || [
            ".pem",
            ".key",
            ".p12",
            ".pfx",
            ".kdbx",
            ".keystore",
            ".jks",
            ".asc",
            ".gpg",
        ]
        .iter()
        .any(|e| name.ends_with(e))
        || s.contains("/.config/katniss/")
            && (name.contains("secret") || name.contains("client") || name.contains("token"))
        || s.contains("/.local/share/katniss/")
            && (name.contains("secret") || name.contains("token") || name.contains("key"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Before {
    Absent,
    File {
        sha256: String,
        mode: u32,
        size: u64,
    },
    Link {
        target: String,
    },
    /// A folder (kept only as "it existed": its files are separate items).
    Dir,
    /// Too big to keep: the change goes ahead if the person said so, and says it can't be undone.
    TooBig {
        size: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub path: PathBuf,
    pub before: Before,
    /// The file's hash after the action, so an undo can tell it has been changed again since.
    #[serde(default)]
    pub after_sha: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rec {
    pub id: String,
    pub at: i64,
    pub what: String,
    pub items: Vec<Item>,
}

impl Rec {
    pub fn undoable(&self) -> bool {
        !self
            .items
            .iter()
            .any(|i| matches!(i.before, Before::TooBig { .. }))
    }
}

pub struct Undo {
    pub store: Store,
    dir: PathBuf,
}

fn hash_of(p: &Path) -> Option<String> {
    katniss_safe::store::hash_file(p).ok()
}

impl Undo {
    /// `root` is `<data>/actions`.
    pub fn new(root: &Path) -> Self {
        Self {
            store: Store::new(root.join("undo")),
            dir: root.join("undo/records"),
        }
    }

    /// Starts a record: take each path's `before` with [`Recorder::keep`] first, then change the files, then `finish`.
    pub fn begin(&self, at: i64, what: &str) -> Recorder<'_> {
        let seq = std::fs::read_dir(&self.dir).map_or(0, |d| d.count());
        Recorder {
            undo: self,
            rec: Rec {
                id: format!("u-{at}-{seq}"),
                at,
                what: what.to_string(),
                items: Vec::new(),
            },
        }
    }

    pub fn load(&self, id: &str) -> Result<Rec> {
        if id.contains('/') {
            return Err(Error::Invalid("that isn't an undo id".into()));
        }
        let p = self.dir.join(format!("{id}.json"));
        let text = std::fs::read_to_string(&p).map_err(|_| {
            Error::Invalid(format!(
                "there is nothing to undo for {id} (kept {} days)",
                KEEP_SECS / 86_400
            ))
        })?;
        serde_json::from_str(&text).map_err(|e| Error::Io(e.to_string()))
    }

    /// Records older than a week go, and with them the blobs nothing else names.
    pub fn prune(&self, now: i64) {
        let mut live = std::collections::HashSet::new();
        let mut any_removed = false;
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let Some(rec) = std::fs::read_to_string(e.path())
                .ok()
                .and_then(|t| serde_json::from_str::<Rec>(&t).ok())
            else {
                continue;
            };
            if now - rec.at > KEEP_SECS {
                let _ = std::fs::remove_file(e.path());
                any_removed = true;
            } else {
                live.extend(rec.items.into_iter().filter_map(|i| {
                    if let Before::File { sha256, .. } = i.before {
                        Some(sha256)
                    } else {
                        None
                    }
                }));
            }
        }
        if any_removed {
            for sub in std::fs::read_dir(self.store.root.join("blobs"))
                .into_iter()
                .flatten()
                .flatten()
            {
                for b in std::fs::read_dir(sub.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    if !live.contains(&b.file_name().to_string_lossy().to_string()) {
                        let _ = std::fs::remove_file(b.path());
                    }
                }
            }
        }
    }

    /// Puts every item of `rec` back as it was. A file changed again since the action is moved aside first
    /// (`<name>.katniss-undone-<time>`), never overwritten unseen. Returns what was done, in words.
    pub fn undo(&self, id: &str, now: i64) -> Result<Vec<String>> {
        let rec = self.load(id)?;
        if !rec.undoable() {
            return Err(Error::Invalid(
                "part of it was too big to keep, so it can't be undone".into(),
            ));
        }
        let mut done = Vec::new();
        for it in rec.items.iter().rev() {
            let p = &it.path;
            let now_sha = if p.is_file() { hash_of(p) } else { None };
            let changed_since =
                it.after_sha.is_some() && now_sha.is_some() && now_sha != it.after_sha;
            let aside = |p: &Path| -> Result<()> {
                if std::fs::symlink_metadata(p).is_ok() {
                    let to = PathBuf::from(format!("{}.katniss-undone-{now}", p.display()));
                    std::fs::rename(p, &to)
                        .map_err(|e| Error::Io(format!("{}: {e}", p.display())))?;
                    done.len();
                }
                Ok(())
            };
            match &it.before {
                Before::Absent => {
                    if changed_since {
                        aside(p)?;
                        done.push(format!(
                            "{} was changed again after; kept as {}.katniss-undone-{now}",
                            p.display(),
                            p.display()
                        ));
                    } else if p.is_dir() && !p.is_symlink() {
                        let _ = std::fs::remove_dir(p);
                        done.push(format!("removed the folder {}", p.display()));
                    } else if std::fs::symlink_metadata(p).is_ok() {
                        std::fs::remove_file(p)
                            .map_err(|e| Error::Io(format!("{}: {e}", p.display())))?;
                        done.push(format!("removed {} (it didn't exist before)", p.display()));
                    }
                }
                Before::File { sha256, mode, .. } => {
                    if changed_since {
                        aside(p)?;
                    }
                    if let Some(d) = p.parent() {
                        std::fs::create_dir_all(d).map_err(|e| Error::Io(e.to_string()))?;
                    }
                    let tmp = PathBuf::from(format!("{}.katniss-new", p.display()));
                    std::fs::copy(self.store.blob(sha256), &tmp)
                        .map_err(|e| Error::Io(format!("{}: {e}", tmp.display())))?;
                    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(*mode))
                        .map_err(|e| Error::Io(e.to_string()))?;
                    std::fs::rename(&tmp, p)
                        .map_err(|e| Error::Io(format!("{}: {e}", p.display())))?;
                    done.push(format!("put back {}", p.display()));
                }
                Before::Link { target } => {
                    let _ = std::fs::remove_file(p);
                    std::os::unix::fs::symlink(target, p).map_err(|e| Error::Io(e.to_string()))?;
                    done.push(format!("put back the link {}", p.display()));
                }
                Before::Dir | Before::TooBig { .. } => {}
            }
        }
        // The record stays (an undo is itself recorded by the log), marked so it isn't undone twice.
        let _ = std::fs::rename(
            self.dir.join(format!("{id}.json")),
            self.dir.join(format!("{id}.undone")),
        );
        Ok(done)
    }
}

pub struct Recorder<'a> {
    undo: &'a Undo,
    rec: Rec,
}

impl Recorder<'_> {
    pub fn id(&self) -> &str {
        &self.rec.id
    }

    /// Keeps what `p` is now (a file by content, a link, a folder, nothing), before it is changed.
    pub fn keep(&mut self, p: &Path) -> Result<()> {
        if self.rec.items.iter().any(|i| i.path == p) {
            return Ok(());
        }
        let before = match std::fs::symlink_metadata(p) {
            Err(_) => Before::Absent,
            Ok(m) if m.file_type().is_symlink() => Before::Link {
                target: std::fs::read_link(p)
                    .map(|t| t.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            },
            Ok(m) if m.is_dir() => Before::Dir,
            Ok(m) if m.len() > MAX_KEPT => Before::TooBig { size: m.len() },
            Ok(m) => {
                self.undo.store.open()?;
                Before::File {
                    sha256: self.undo.store.put(p)?,
                    mode: m.permissions().mode() & 0o7777,
                    size: m.len(),
                }
            }
        };
        self.rec.items.push(Item {
            path: p.to_path_buf(),
            before,
            after_sha: None,
        });
        Ok(())
    }

    /// Everything kept so far is of the files as they are, and what they are now is what an undo will compare with.
    pub fn finish(mut self) -> Result<Rec> {
        for it in &mut self.rec.items {
            it.after_sha = if it.path.is_file() {
                hash_of(&it.path)
            } else {
                None
            };
        }
        std::fs::create_dir_all(&self.undo.dir).map_err(|e| Error::Io(e.to_string()))?;
        let body = serde_json::to_string_pretty(&self.rec).map_err(|e| Error::Io(e.to_string()))?;
        self.undo
            .store
            .write_atomic(
                &self.undo.dir.join(format!("{}.json", self.rec.id)),
                body.as_bytes(),
                0o600,
            )
            .map_err(|e| Error::Io(e.to_string()))?;
        self.undo.prune(self.rec.at);
        Ok(self.rec)
    }

    pub fn too_big(&self) -> bool {
        !self.rec.undoable()
    }
}

/// Up to `max` bytes of a text file (cut at a character boundary), and whether it was cut.
pub fn read_capped(p: &Path, max: usize) -> Result<(String, bool)> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).map_err(|e| Error::Io(format!("{}: {e}", p.display())))?;
    let mut buf = Vec::new();
    f.by_ref()
        .take(max as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| Error::Io(e.to_string()))?;
    let cut = buf.len() > max;
    buf.truncate(max);
    if buf.contains(&0) {
        return Err(Error::Invalid(
            "that looks like a binary file, not text".into(),
        ));
    }
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if cut {
        s.push('…');
    }
    Ok((s, cut))
}

/// Writes `bytes` to `p` whole (temporary name, then rename), keeping an existing file's mode.
pub fn write_whole(p: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| Error::Io(format!("{}: {e}", d.display())))?;
    }
    let mode = std::fs::metadata(p)
        .map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(0o644);
    let tmp = PathBuf::from(format!("{}.katniss-new", p.display()));
    std::fs::write(&tmp, bytes).map_err(|e| Error::Io(format!("{}: {e}", tmp.display())))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))
        .map_err(|e| Error::Io(e.to_string()))?;
    std::fs::rename(&tmp, p).map_err(|e| Error::Io(format!("{}: {e}", p.display())))
}

/// The text with `old` replaced by `new`: exactly once, or `all` of them; an error says why when it can't.
pub fn replace_in(text: &str, old: &str, new: &str, all: bool) -> Result<(String, usize)> {
    if old.is_empty() {
        return Err(Error::Invalid(
            "\"old\" (the text to replace) is empty".into(),
        ));
    }
    let n = text.matches(old).count();
    match (n, all) {
        (0, _) => Err(Error::Invalid("that text isn't in the file".into())),
        (1, _) | (_, true) => Ok((text.replace(old, new), n)),
        (n, false) => Err(Error::Invalid(format!(
            "that text is in the file {n} times; give more around it, or say all"
        ))),
    }
}

/// `<file>.bak.katniss-<time>` beside the person's live config (CLAUDE.md): the copy, and its name.
pub fn backup_beside(p: &Path, now: i64) -> Result<Option<PathBuf>> {
    if !p.is_file() {
        return Ok(None);
    }
    let to = PathBuf::from(format!("{}.bak.katniss-{now}", p.display()));
    std::fs::copy(p, &to).map_err(|e| Error::Io(format!("{}: {e}", to.display())))?;
    Ok(Some(to))
}
