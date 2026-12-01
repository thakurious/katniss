//! What "what runs" is: the places a snapshot reads and a restore or an apply may write. Nothing outside this list can
//! be written by this crate, whatever a manifest or a change record says (`allows`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{io_at, Result};

/// A part of what runs. `Data` is the database, restored only on its own, louder yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Bin,
    Unit,
    Config,
    Ui,
    Data,
}

impl Part {
    pub const CODE: [Part; 4] = [Part::Bin, Part::Unit, Part::Config, Part::Ui];

    pub fn word(self) -> &'static str {
        match self {
            Part::Bin => "binaries",
            Part::Unit => "units",
            Part::Config => "config",
            Part::Ui => "screen (QML)",
            Part::Data => "database",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Part::Bin => "bin",
            Part::Unit => "unit",
            Part::Config => "config",
            Part::Ui => "ui",
            Part::Data => "data",
        }
    }
}

/// The places Katniss runs from on this machine.
#[derive(Debug, Clone)]
pub struct Layout {
    /// `~/.local/bin`: only files named `katniss*` are hers.
    pub bin_dir: PathBuf,
    /// `~/.config/systemd/user`: only `katniss*` units are hers.
    pub units_dir: PathBuf,
    /// `~/.config/katniss`.
    pub config_dir: PathBuf,
    /// The QML the shell loads (the checkout's `ui/qml` and `ui/omarchy-plugin`).
    pub ui_dirs: Vec<PathBuf>,
    /// `~/.local/share/katniss/katniss.sqlite`.
    pub db_file: PathBuf,
    /// The store, `~/.local/share/katniss/safe`: never a restore target.
    pub safe_dir: PathBuf,
    /// The units to stop before files are swapped and start after (`katnissd.service`, `katniss-paneld.service`).
    pub units: Vec<String>,
}

fn is_backup(name: &str) -> bool {
    name.contains(".bak.") || name.ends_with(".katniss-new") || name.ends_with('~')
}

impl Layout {
    /// The usual places under `home` (XDG defaults), with the QML in `repo` if there is one.
    pub fn standard(home: &Path, repo: Option<&Path>) -> Self {
        Self {
            bin_dir: home.join(".local/bin"),
            units_dir: home.join(".config/systemd/user"),
            config_dir: home.join(".config/katniss"),
            ui_dirs: repo
                .map(|r| vec![r.join("ui/qml"), r.join("ui/omarchy-plugin")])
                .unwrap_or_default(),
            db_file: home.join(".local/share/katniss/katniss.sqlite"),
            safe_dir: home.join(".local/share/katniss/safe"),
            units: vec!["katnissd.service".into(), "katniss-paneld.service".into()],
        }
    }

    /// Whether this crate may ever write `path`: a `katniss*` file in the bin or unit folder, anything in her config or
    /// QML folders, the database. Never the store, never anything else, and no `..`.
    pub fn allows(&self, path: &Path) -> Option<Part> {
        if !path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            || path.starts_with(&self.safe_dir)
        {
            return None;
        }
        let name = path.file_name()?.to_str()?;
        let direct = |dir: &Path| path.parent() == Some(dir);
        if direct(&self.bin_dir) && name.starts_with("katniss") && !is_backup(name) {
            return Some(Part::Bin);
        }
        if direct(&self.units_dir) && name.starts_with("katniss") && !is_backup(name) {
            return Some(Part::Unit);
        }
        if path.starts_with(&self.config_dir) && !is_backup(name) {
            return Some(Part::Config);
        }
        if self.ui_dirs.iter().any(|d| path.starts_with(d)) && !is_backup(name) {
            return Some(Part::Ui);
        }
        (path == self.db_file).then_some(Part::Data)
    }

    /// Every file that belongs to `part` now (the database for `Data`, if it exists), sorted.
    pub fn files(&self, part: Part) -> Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        match part {
            Part::Bin => flat(&self.bin_dir, "katniss", &mut out)?,
            Part::Unit => flat(&self.units_dir, "katniss", &mut out)?,
            Part::Config => walk(&self.config_dir, &mut out)?,
            Part::Ui => {
                for d in &self.ui_dirs {
                    walk(d, &mut out)?;
                }
            }
            Part::Data => {
                if self.db_file.is_file() {
                    out.push(self.db_file.clone());
                }
            }
        }
        out.retain(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !is_backup(n))
        });
        out.sort();
        Ok(out)
    }
}

fn flat(dir: &Path, prefix: &str, out: &mut Vec<PathBuf>) -> Result<()> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_at(dir, e)),
    };
    for e in rd {
        let e = e.map_err(|e| io_at(dir, e))?;
        let name = e.file_name();
        let t = e.file_type().map_err(|e| io_at(dir, e))?;
        if name.to_string_lossy().starts_with(prefix) && (t.is_file() || t.is_symlink()) {
            out.push(e.path());
        }
    }
    Ok(())
}

/// Files and symlinks under `dir`, not into symlinked folders, skipping `.git` and hidden build folders.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_at(dir, e)),
    };
    for e in rd {
        let e = e.map_err(|e| io_at(dir, e))?;
        let t = e.file_type().map_err(|e| io_at(dir, e))?;
        let name = e.file_name();
        if t.is_dir() {
            if name != ".git" {
                walk(&e.path(), out)?;
            }
        } else if t.is_file() || t.is_symlink() {
            out.push(e.path());
        }
    }
    Ok(())
}
