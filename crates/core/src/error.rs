//! Errors of the platform layer.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A read of the OS failed.
    Io(String),
    /// The OS state is too incomplete to classify anything safely (no mount table, no `/` entry).
    Incomplete(String),
    /// The hotplug monitor could not be set up.
    Monitor(String),
    /// `pkexec` refused or could not authorise the helper (exit 126 or 127).
    NotAuthorised,
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(m) => write!(f, "I/O error: {m}"),
            Error::Incomplete(m) => write!(f, "incomplete system state: {m}"),
            Error::Monitor(m) => write!(f, "device monitor: {m}"),
            Error::NotAuthorised => write!(f, "not authorised to run the helper"),
        }
    }
}

impl std::error::Error for Error {}
