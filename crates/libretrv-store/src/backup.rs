//! Online backups of the database (docs/runbooks/backups.md): a consistent copy written while trvd
//! runs, checked, and kept with the newest few.
//!
//! The copy is SQLite's `VACUUM INTO` on a read-only connection of its own: in WAL mode it reads
//! one snapshot while the store's own connection goes on writing, and it writes a compact file
//! with every committed row of that snapshot. The file is made empty with mode 0600 first (the
//! database's own mode), then filled, then checked with `PRAGMA quick_check`. Backups are named
//! `trvd-<UTC time>.db`, so their names sort by age; once a backup is written, all but the newest
//! `keep` of them are removed. Files of any other name in the folder are left alone.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use time::OffsetDateTime;
use time::macros::format_description;

use crate::error::{Result, StoreError};

/// The start of a backup's file name.
pub const PREFIX: &str = "trvd-";

/// The end of a backup's file name.
pub const SUFFIX: &str = ".db";

/// What [`write()`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    /// The backup's file.
    pub path: PathBuf,
    /// Its size in bytes.
    pub bytes: u64,
    /// The backups the folder keeps now, newest first, this one among them.
    pub kept: Vec<PathBuf>,
    /// The older backups it removed.
    pub removed: Vec<PathBuf>,
}

fn failed(what: &str, path: &Path, error: impl std::fmt::Display) -> StoreError {
    StoreError::Backup(format!("{what} {}: {error}", path.display()))
}

/// The file name of a backup made at `now`: `trvd-20261206T013000Z.db`.
#[must_use]
pub fn file_name(now: OffsetDateTime) -> String {
    let stamp = now
        .to_offset(time::UtcOffset::UTC)
        .format(format_description!(
            "[year][month][day]T[hour][minute][second]Z"
        ))
        .unwrap_or_else(|_| "unknown".to_owned());
    format!("{PREFIX}{stamp}{SUFFIX}")
}

/// The backups in `dir`, newest first.
///
/// # Errors
///
/// [`StoreError::Backup`] when the folder cannot be read.
pub fn list(dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(dir).map_err(|error| failed("cannot read", dir, error))?;
    let mut found: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(PREFIX) && name.ends_with(SUFFIX)
        })
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found.reverse();
    Ok(found)
}

/// Writes a backup of the database `db` into `dir` (made with mode 0700 when missing) as made at
/// `now`, checks it, then removes all but the newest `keep` backups (at least this one).
///
/// # Errors
///
/// [`StoreError::Backup`] when the folder or the file cannot be made, a backup of that name
/// exists, or the copy fails its check (the file is removed then); [`StoreError::Sqlite`] when
/// the database cannot be read.
pub fn write(db: &Path, dir: &Path, keep: usize, now: OffsetDateTime) -> Result<Written> {
    make_dir(dir)?;
    let path = dir.join(file_name(now));
    make_private(&path)?;
    let copied = copy(db, &path);
    if let Err(error) = copied {
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    let bytes = std::fs::metadata(&path)
        .map_err(|error| failed("cannot read", &path, error))?
        .len();
    let mut kept = list(dir)?;
    let removed = kept.split_off(keep.max(1).min(kept.len()));
    for old in &removed {
        std::fs::remove_file(old).map_err(|error| failed("cannot remove", old, error))?;
    }
    Ok(Written {
        path,
        bytes,
        kept,
        removed,
    })
}

fn make_dir(dir: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .map_err(|error| failed("cannot make", dir, error))
}

/// Creates `path` empty with owner-only permissions; it must not exist.
fn make_private(path: &Path) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .map(drop)
        .map_err(|error| failed("cannot create", path, error))
}

/// `VACUUM INTO` of `db` into the empty file `into`, then its quick check.
fn copy(db: &Path, into: &Path) -> Result<()> {
    let source = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    source.busy_timeout(std::time::Duration::from_secs(30))?;
    let target = into
        .to_str()
        .ok_or_else(|| failed("not a UTF-8 path:", into, "VACUUM INTO needs one"))?;
    source.execute("VACUUM INTO ?1", [target])?;
    drop(source);
    let copy = Connection::open_with_flags(into, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let check: String = copy.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(failed("the copy failed its check", into, check));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Actor, Store};

    /// A backup is a whole copy the store opens with every row; the folder keeps the newest
    /// `keep`, and nothing else in it is touched.
    #[test]
    fn a_backup_copies_the_live_database_and_keeps_the_newest() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("trvd.db");
        let backups = dir.path().join("backups");
        let mut store = Store::open(&db).unwrap();
        store
            .accounts()
            .allow(Actor::server(), "900000000000001", Some("Alpha"))
            .unwrap();
        std::fs::create_dir_all(&backups).unwrap();
        std::fs::write(backups.join("notes.txt"), "kept").unwrap();
        let start = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        let mut last = None;
        for hour in 0..4 {
            let at = start + time::Duration::hours(hour);
            last = Some(write(&db, &backups, 2, at).unwrap());
        }
        let last = last.unwrap();
        assert_eq!(last.kept.len(), 2);
        assert_eq!(last.kept[0], last.path);
        assert_eq!(last.removed.len(), 1);
        assert!(backups.join("notes.txt").exists());
        assert_eq!(list(&backups).unwrap(), last.kept);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&last.path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        // The copy holds the account and opens as a store of the same schema.
        drop(store);
        let mut copy = Store::open(&last.path).unwrap();
        let accounts = copy.accounts().list().unwrap();
        assert_eq!(accounts.len(), 1);
        // A second backup in the same second is refused, not overwritten.
        assert!(write(&db, &backups, 2, start + time::Duration::hours(3)).is_err());
    }
}
