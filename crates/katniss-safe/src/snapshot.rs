//! Snapshots: a manifest naming every file of what runs by hash, the files themselves in the store's blobs.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::layout::{Layout, Part};
use crate::store::{hash_file, Store};
use crate::{io_at, Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub part: Part,
    /// Absolute path.
    pub path: String,
    /// The blob's hash; empty for a symlink.
    pub sha256: String,
    pub mode: u32,
    pub size: u64,
    /// A symlink's target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub created_at: i64,
    pub label: String,
    pub why: String,
    pub who: String,
    /// The source commit the QML and binaries were built from, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The database's schema version, if the snapshot holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_schema: Option<i64>,
    pub with_data: bool,
    pub units: Vec<String>,
    pub files: Vec<FileEntry>,
}

impl Manifest {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    pub fn parts(&self) -> Vec<Part> {
        let mut p: Vec<Part> = Vec::new();
        for f in &self.files {
            if !p.contains(&f.part) {
                p.push(f.part);
            }
        }
        p
    }
}

pub struct NewSnapshot<'a> {
    pub label: &'a str,
    pub why: &'a str,
    pub who: &'a str,
    pub with_data: bool,
    pub commit: Option<String>,
    pub db_schema: Option<i64>,
    pub at: i64,
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    out.chars().take(32).collect::<String>()
}

fn stamp(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .unwrap_or_default()
        .format("%Y%m%d-%H%M%S")
        .to_string()
}

fn entry_of(store: &Store, part: Part, path: &Path) -> Result<FileEntry> {
    let name = path.to_string_lossy().into_owned();
    if name.contains(['\t', '\n']) {
        return Err(Error::Invalid(format!(
            "{name:?} has a tab or a newline in its name"
        )));
    }
    let meta = std::fs::symlink_metadata(path).map_err(|e| io_at(path, e))?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path).map_err(|e| io_at(path, e))?;
        return Ok(FileEntry {
            part,
            path: name,
            sha256: String::new(),
            mode: 0o777,
            size: 0,
            link: Some(target.to_string_lossy().into_owned()),
        });
    }
    let sha = store.put(path)?;
    Ok(FileEntry {
        part,
        path: name,
        sha256: sha,
        mode: meta.permissions().mode() & 0o7777,
        size: meta.len(),
        link: None,
    })
}

/// Takes a snapshot of the code parts (and the database when `with_data`; `db_copy` writes a consistent copy of it to
/// the path it is given). Every file is stored by content, so unchanged files cost nothing.
pub fn create(
    store: &Store,
    layout: &Layout,
    new: &NewSnapshot<'_>,
    db_copy: &dyn Fn(&Path) -> Result<()>,
) -> Result<Manifest> {
    store.open()?;
    let base = format!("{}-{}", stamp(new.at), slug(new.label));
    let base = base.trim_end_matches('-').to_string();
    let mut id = base.clone();
    let mut n = 2;
    while store.snapshot_dir(&id).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    let mut files = Vec::new();
    for part in Part::CODE {
        for p in layout.files(part)? {
            files.push(entry_of(store, part, &p)?);
        }
    }
    if new.with_data {
        let tmp = store
            .root
            .join(format!("db-copy-{}.tmp", std::process::id()));
        db_copy(&tmp)?;
        let entry = entry_of(store, Part::Data, &tmp);
        let _ = std::fs::remove_file(&tmp);
        let mut entry = entry?;
        entry.path = layout.db_file.to_string_lossy().into_owned();
        entry.mode = 0o600;
        files.push(entry);
    }
    let m = Manifest {
        id: id.clone(),
        created_at: new.at,
        label: new.label.to_string(),
        why: new.why.to_string(),
        who: new.who.to_string(),
        commit: new.commit.clone(),
        db_schema: new.db_schema,
        with_data: new.with_data,
        units: layout.units.clone(),
        files,
    };
    let dir = store.snapshot_dir(&id);
    crate::script::write_snapshot_files(store, &dir, &m)?;
    store.journal(
        new.at,
        "snapshot",
        json!({"id": id, "label": new.label, "who": new.who, "files": m.files.len(), "bytes": m.bytes(), "with_data": new.with_data}),
    );
    Ok(m)
}

pub fn load(store: &Store, id: &str) -> Result<Manifest> {
    let f = store.snapshot_dir(id).join("manifest.json");
    if id.contains('/') || !f.is_file() {
        return Err(Error::SnapshotMissing(id.to_string()));
    }
    let text = std::fs::read_to_string(&f).map_err(|e| io_at(&f, e))?;
    serde_json::from_str(&text).map_err(|e| Error::SnapshotCorrupt {
        id: id.into(),
        why: format!("its manifest is unreadable: {e}"),
    })
}

/// Every snapshot, newest first. A damaged manifest is skipped (and shows up in `verify`).
pub fn list(store: &Store) -> Vec<Manifest> {
    let mut out: Vec<Manifest> = std::fs::read_dir(store.root.join("snapshots"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| load(store, &e.file_name().to_string_lossy()).ok())
        .collect();
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    out
}

/// Every blob a snapshot names is present and still hashes to its name.
pub fn verify(store: &Store, m: &Manifest) -> Result<()> {
    for f in &m.files {
        if f.link.is_none() && !store.blob_ok(&f.sha256) {
            return Err(Error::SnapshotCorrupt {
                id: m.id.clone(),
                why: format!("the stored copy of {} is missing or changed", f.path),
            });
        }
    }
    Ok(())
}

/// How what is on disk differs from a snapshot (code parts only).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Drift {
    pub changed: Vec<String>,
    pub missing: Vec<String>,
    pub extra: Vec<String>,
}

impl Drift {
    pub fn none(&self) -> bool {
        self.changed.is_empty() && self.missing.is_empty() && self.extra.is_empty()
    }
}

pub fn drift(layout: &Layout, m: &Manifest) -> Result<Drift> {
    let mut d = Drift::default();
    let mut known: HashSet<&str> = HashSet::new();
    for f in m.files.iter().filter(|f| f.part != Part::Data) {
        known.insert(&f.path);
        let p = Path::new(&f.path);
        match std::fs::symlink_metadata(p) {
            Err(_) => d.missing.push(f.path.clone()),
            Ok(meta) if meta.file_type().is_symlink() => {
                let now = std::fs::read_link(p)
                    .ok()
                    .map(|t| t.to_string_lossy().into_owned());
                if now != f.link {
                    d.changed.push(f.path.clone());
                }
            }
            Ok(meta) => {
                let same = f.link.is_none()
                    && meta.len() == f.size
                    && hash_file(p).is_ok_and(|h| h == f.sha256);
                if !same || meta.permissions().mode() & 0o7777 != f.mode {
                    d.changed.push(f.path.clone());
                }
            }
        }
    }
    for part in Part::CODE {
        for p in layout.files(part)? {
            let s = p.to_string_lossy();
            if !known.contains(s.as_ref()) {
                d.extra.push(s.into_owned());
            }
        }
    }
    Ok(d)
}

#[derive(Debug, Clone, Default)]
pub struct RestoreOpts {
    /// Also put the database back (throws away what happened since; the daemon must be stopped).
    pub with_data: bool,
    /// Only these parts; empty is every code part.
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Restored {
    pub written: Vec<String>,
    pub removed: Vec<String>,
}

/// Puts a snapshot's files back. Nothing is touched unless every stored copy verifies and every target is a place this
/// crate may write; all files are staged beside their targets first and then renamed into place. Files a restored code
/// part has now that the snapshot did not (a binary or a QML file the change added) are removed, except config.
pub fn restore(store: &Store, layout: &Layout, id: &str, opts: &RestoreOpts) -> Result<Restored> {
    let m = load(store, id)?;
    verify(store, &m)?;
    let mut parts: Vec<Part> = if opts.parts.is_empty() {
        Part::CODE.to_vec()
    } else {
        opts.parts
            .iter()
            .copied()
            .filter(|p| *p != Part::Data)
            .collect()
    };
    if opts.with_data {
        if !m.with_data {
            return Err(Error::Invalid(format!(
                "snapshot {id} was taken without the database"
            )));
        }
        parts.push(Part::Data);
    }
    let chosen: Vec<&FileEntry> = m.files.iter().filter(|f| parts.contains(&f.part)).collect();
    for f in &chosen {
        if layout.allows(Path::new(&f.path)) != Some(f.part) {
            return Err(Error::Forbidden(f.path.clone()));
        }
    }
    // Stage everything first: a failure here leaves the machine as it was.
    let stage_all = || -> Result<Vec<(PathBuf, PathBuf)>> {
        let mut staged = Vec::new();
        for f in &chosen {
            let target = PathBuf::from(&f.path);
            let tmp = PathBuf::from(format!("{}.katniss-new", f.path));
            if let Some(d) = target.parent() {
                std::fs::create_dir_all(d).map_err(|e| io_at(d, e))?;
            }
            let _ = std::fs::remove_file(&tmp);
            match &f.link {
                Some(t) => std::os::unix::fs::symlink(t, &tmp).map_err(|e| io_at(&tmp, e))?,
                None => Store::copy_mode(&store.blob(&f.sha256), &tmp, f.mode)?,
            }
            staged.push((tmp, target));
        }
        Ok(staged)
    };
    let staged = match stage_all() {
        Ok(s) => s,
        Err(e) => {
            for f in &chosen {
                let _ = std::fs::remove_file(format!("{}.katniss-new", f.path));
            }
            return Err(e);
        }
    };
    let mut out = Restored::default();
    if parts.contains(&Part::Data) {
        for ext in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", layout.db_file.display()));
        }
    }
    for (tmp, target) in &staged {
        // A symlink replacing a file or a file replacing a symlink: rename replaces either.
        std::fs::rename(tmp, target).map_err(|e| io_at(target, e))?;
        out.written.push(target.to_string_lossy().into_owned());
    }
    let had: HashMap<&str, ()> = m.files.iter().map(|f| (f.path.as_str(), ())).collect();
    for part in &parts {
        if matches!(part, Part::Config | Part::Data) {
            continue;
        }
        for p in layout.files(*part)? {
            let s = p.to_string_lossy().into_owned();
            if !had.contains_key(s.as_str()) && layout.allows(&p) == Some(*part) {
                std::fs::remove_file(&p).map_err(|e| io_at(&p, e))?;
                out.removed.push(s);
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Default)]
pub struct Keep {
    /// The newest this many snapshots.
    pub newest: usize,
    /// Never removed (last-good, the ones changes still point at).
    pub protect: Vec<String>,
    /// Never removed while younger than this (seconds).
    pub min_age: i64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Pruned {
    pub snapshots: Vec<String>,
    pub blobs: usize,
    pub bytes: u64,
}

/// Removes snapshots beyond `keep`, then every blob no remaining snapshot names.
pub fn prune(store: &Store, now: i64, keep: &Keep) -> Result<Pruned> {
    let all = list(store);
    let mut out = Pruned::default();
    for (i, m) in all.iter().enumerate() {
        let protected = keep.protect.contains(&m.id) || now - m.created_at < keep.min_age;
        if i >= keep.newest && !protected {
            std::fs::remove_dir_all(store.snapshot_dir(&m.id))
                .map_err(|e| io_at(&store.snapshot_dir(&m.id), e))?;
            out.snapshots.push(m.id.clone());
        }
    }
    if out.snapshots.is_empty() {
        return Ok(out);
    }
    let live: HashSet<String> = list(store)
        .into_iter()
        .flat_map(|m| m.files.into_iter().map(|f| f.sha256))
        .collect();
    for sub in std::fs::read_dir(store.root.join("blobs"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if !sub.path().is_dir() {
            continue;
        }
        for b in std::fs::read_dir(sub.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = b.file_name().to_string_lossy().into_owned();
            if !live.contains(&name) {
                out.bytes += b.metadata().map_or(0, |m| m.size());
                let _ = std::fs::remove_file(b.path());
                out.blobs += 1;
            }
        }
    }
    store.journal(
        now,
        "prune",
        json!({"snapshots": out.snapshots, "blobs": out.blobs, "bytes": out.bytes}),
    );
    Ok(out)
}
