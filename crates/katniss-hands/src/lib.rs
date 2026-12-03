//! Her hands (`docs/SELF-CARE.md` §10, D66). The host decides what an action can reach, whatever the model wrote:
//! [`shell`] reads a command line and says what it touches, [`policy`] turns that and the person's rails into run, ask or
//! never, [`log`] records every action, and the later modules do the work through the [`exec::Exec`] trait (so each is
//! tested with a fake, never against the real machine).

pub mod exec;
pub mod files;
pub mod find;
pub mod keys;
pub mod log;
pub mod omarchy;
pub mod policy;
pub mod sandbox;
pub mod screen;
pub mod shell;
pub mod windows;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Invalid(String),
    #[error("refused: {0}")]
    Refused(String),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

impl From<katniss_safe::Error> for Error {
    fn from(e: katniss_safe::Error) -> Self {
        Error::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
