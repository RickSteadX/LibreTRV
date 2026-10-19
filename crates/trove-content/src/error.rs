//! The crate-level error type for install, archive and table access.

use std::path::PathBuf;

use thiserror::Error;

use crate::archive::IndexError;
use crate::inflate::InflateError;

/// Errors from opening an install, reading entries, fingerprinting and table extraction.
///
/// Messages name install-relative content paths or files under the install root; this crate
/// handles no account data or secrets.
#[derive(Debug, Error)]
pub enum Error {
    /// A file or directory under the install could not be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// An `index.tfi` is malformed.
    #[error("{}: {source}", path.display())]
    Index {
        /// The index file.
        path: PathBuf,
        /// What is wrong, and where.
        #[source]
        source: IndexError,
    },
    /// An index refers to an `archive<N>.tfa` that is not on disk.
    #[error("{archive}: referenced by its index but missing on disk")]
    MissingArchive {
        /// Install-relative archive path.
        archive: String,
    },
    /// No entry has this path.
    #[error("no archive entry {0:?}")]
    NotFound(String),
    /// The entry or archive handle belongs to a different install.
    #[error("entry or archive does not belong to this install")]
    ForeignHandle,
    /// An archive could not be inflated.
    #[error("{archive}: {source}")]
    Inflate {
        /// Install-relative archive path.
        archive: String,
        /// The inflate failure.
        #[source]
        source: InflateError,
    },
    /// An archive inflated to fewer bytes than its index needs.
    #[error("{archive}: inflated to {actual} bytes, but its index needs {required}")]
    ArchiveTooShort {
        /// Install-relative archive path.
        archive: String,
        /// Inflated length.
        actual: u64,
        /// End of the furthest entry.
        required: u64,
    },
    /// An earlier entry of the same archive already failed in this scan.
    #[error("{archive}: unavailable after an earlier error in this scan")]
    ArchiveUnavailable {
        /// Install-relative archive path.
        archive: String,
    },
    /// An entry's content does not match the hash stored in its index.
    #[error("{path}: content hash {actual:#010x} does not match the index ({expected:#010x})")]
    HashMismatch {
        /// Install-relative entry path.
        path: String,
        /// Hash stored in the index.
        expected: u32,
        /// Hash of the content read.
        actual: u32,
    },
    /// A glob pattern is invalid.
    #[error("invalid glob {pattern:?}: {source}")]
    Glob {
        /// The pattern.
        pattern: String,
        /// The parse error.
        #[source]
        source: globset::Error,
    },
    /// `manifest.txt` does not start with a version line.
    #[error("{}: first line is not a version line", path.display())]
    Manifest {
        /// The manifest file.
        path: PathBuf,
    },
    /// A content file does not have the structure a table extractor expects.
    #[error("{path}: {reason}")]
    Malformed {
        /// Install-relative entry path.
        path: String,
        /// What was expected.
        reason: String,
    },
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}
