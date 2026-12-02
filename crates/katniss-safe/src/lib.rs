//! Self-care (`docs/SELF-CARE.md`, D65): snapshots of what runs, restore, the guard on what a change may touch, the change
//! record, and the apply protocol that rolls itself back when the new thing is unhealthy.
//!
//! This crate is the way back, so it stays small and depends on almost nothing (no database, no async, no model): a
//! snapshot is files under one folder, a restore needs only the standard library, and `rollback.sh` needs no Katniss
//! binary at all. Everything that touches the machine (systemd, the daemon's health, notifications, the clock) goes
//! through [`host::Host`], so every protocol path is tested with a fake.

pub mod apply;
pub mod change;
pub mod gate;
pub mod guard;
pub mod host;
pub mod land;
pub mod layout;
pub mod script;
pub mod snapshot;
pub mod store;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Io(String),
    #[error("there is no snapshot {0:?}")]
    SnapshotMissing(String),
    #[error("snapshot {id} is damaged: {why}")]
    SnapshotCorrupt { id: String, why: String },
    #[error("{0} isn't something a change may touch")]
    Forbidden(String),
    #[error("{0}")]
    NotVerified(String),
    #[error("{0}")]
    Invalid(String),
}

impl Error {
    /// The closed set of codes the daemon reports (`docs/SELF-CARE.md` §7).
    pub fn code(&self) -> &'static str {
        match self {
            Error::Io(_) => "io",
            Error::SnapshotMissing(_) => "snapshot_missing",
            Error::SnapshotCorrupt { .. } => "snapshot_corrupt",
            Error::Forbidden(_) => "forbidden_path",
            Error::NotVerified(_) => "not_verified",
            Error::Invalid(_) => "bad_request",
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Io(format!("a record is unreadable: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn io_at(path: &std::path::Path, e: std::io::Error) -> Error {
    Error::Io(format!("{}: {e}", path.display()))
}
