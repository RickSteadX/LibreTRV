//! The JSON-lines files troved reads captured content from: the hub entry, the spawn templates,
//! the product books and the map columns. Line 1 is the `meta` record; every later line is one
//! record of a `type`, blank lines are skipped, and the `end` record comes last.

use std::fs::File;
use std::io::{BufRead, BufReader, Lines, Read, Take};
use std::iter::Enumerate;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::captured::json_problem;

/// Why a content file cannot be used. Descriptions hold the path, line numbers, counts and field
/// numbers only, never a value of the file.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    /// The file cannot be read.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not a usable file of its format.
    #[error("{}: {reason}", path.display())]
    Format {
        /// The file.
        path: PathBuf,
        /// What is wrong (fixed text and numbers).
        reason: String,
    },
}

#[derive(Deserialize)]
pub(super) struct TypeOnly {
    #[serde(rename = "type")]
    pub(super) kind: String,
}

/// Opens the file at `path` to be read as [`JsonLines`], refused when it is larger than `limit`
/// bytes.
pub(crate) fn open(path: &Path, limit: u64) -> Result<BufReader<Take<File>>, FileError> {
    let io = |source| FileError::Io {
        path: path.to_path_buf(),
        source,
    };
    let file = File::open(path).map_err(io)?;
    if file.metadata().map_err(io)?.len() > limit {
        return Err(FileError::Format {
            path: path.to_path_buf(),
            reason: format!("larger than {} MiB", limit >> 20),
        });
    }
    Ok(BufReader::new(file.take(limit)))
}

/// The records of a content file, numbered by line from 1.
pub(crate) struct JsonLines<'a, R> {
    path: &'a Path,
    lines: Enumerate<Lines<R>>,
    ended: bool,
}

impl<'a, R: BufRead> JsonLines<'a, R> {
    /// The records `reader` holds, of the file at `path`, which names it in errors.
    pub(crate) fn new(reader: R, path: &'a Path) -> Self {
        Self {
            path,
            lines: reader.lines().enumerate(),
            ended: false,
        }
    }

    fn bad(&self, reason: String) -> FileError {
        FileError::Format {
            path: self.path.to_path_buf(),
            reason,
        }
    }

    fn next(&mut self) -> Result<Option<(usize, String)>, FileError> {
        let Some((n, line)) = self.lines.next() else {
            return Ok(None);
        };
        let line = line.map_err(|source| FileError::Io {
            path: self.path.to_path_buf(),
            source,
        })?;
        Ok(Some((n + 1, line)))
    }

    /// Line 1, the meta record.
    pub(crate) fn first(&mut self) -> Result<String, FileError> {
        match self.next()? {
            Some((_, first)) => Ok(first),
            None => Err(self.bad("empty file".to_owned())),
        }
    }

    /// The next record: its line number, its type and its text, blank lines skipped; `None` past
    /// the `end` record, which the caller checks as it checks the others. Refused: a line that is
    /// not a typed record, a record after the end record, and a file without one.
    pub(crate) fn record(&mut self) -> Result<Option<(usize, String, String)>, FileError> {
        while let Some((n, line)) = self.next()? {
            if line.trim().is_empty() {
                continue;
            }
            if self.ended {
                return Err(self.bad(format!("line {n}: a record after the end record")));
            }
            let kind: TypeOnly = serde_json::from_str(&line)
                .map_err(|e| self.bad(format!("line {n}: {}", json_problem(&e))))?;
            self.ended = kind.kind == "end";
            return Ok(Some((n, kind.kind, line)));
        }
        if !self.ended {
            return Err(self.bad("no end record: the file is incomplete".to_owned()));
        }
        Ok(None)
    }
}

/// Writes `lines` into a file of a new temporary directory, for tests.
#[cfg(test)]
pub(crate) fn write_lines(lines: &[String]) -> (tempfile::TempDir, PathBuf) {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("content.jsonl");
    let mut file = File::create(&path).unwrap();
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
    (dir, path)
}
