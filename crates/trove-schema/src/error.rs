//! Load and validation errors.

use std::fmt;
use std::path::{Path, PathBuf};

/// One problem found while loading the catalog, located by file and key path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// File the problem is in.
    pub file: PathBuf,
    /// Dotted key path inside the file (`AUTH_LOGIN.fields[2].const`), or empty for the whole file.
    pub key_path: String,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.key_path.is_empty() {
            write!(f, "{}: {}", self.file.display(), self.message)
        } else {
            write!(
                f,
                "{}: {}: {}",
                self.file.display(),
                self.key_path,
                self.message
            )
        }
    }
}

/// Why a catalog, schema set or profile failed to load.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// A file or directory could not be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The path.
        path: PathBuf,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
    /// The YAML parsed badly or failed validation; every problem found is listed.
    #[error("{}", DisplayIssues(issues))]
    Invalid {
        /// All problems, in discovery order.
        issues: Vec<Issue>,
    },
}

impl LoadError {
    /// The validation problems, if this is a validation error.
    pub fn issues(&self) -> &[Issue] {
        match self {
            Self::Invalid { issues } => issues,
            Self::Io { .. } => &[],
        }
    }
}

struct DisplayIssues<'a>(&'a [Issue]);

impl fmt::Display for DisplayIssues<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "protocol description has {} problem(s):", self.0.len())?;
        for issue in self.0 {
            write!(f, "\n  {issue}")?;
        }
        Ok(())
    }
}

/// Collects issues while loading so that one run reports all of them.
#[derive(Debug, Default)]
pub(crate) struct Issues(pub(crate) Vec<Issue>);

impl Issues {
    pub(crate) fn push(
        &mut self,
        file: &Path,
        key_path: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.0.push(Issue {
            file: file.to_path_buf(),
            key_path: key_path.into(),
            message: message.into(),
        });
    }

    pub(crate) fn extend(&mut self, other: Issues) {
        self.0.extend(other.0);
    }

    pub(crate) fn into_result<T>(self, value: T) -> Result<T, LoadError> {
        if self.0.is_empty() {
            Ok(value)
        } else {
            Err(LoadError::Invalid { issues: self.0 })
        }
    }
}
