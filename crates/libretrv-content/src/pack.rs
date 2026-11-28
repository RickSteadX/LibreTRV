//! Content packs: a mini-install that holds only the part of an install a server reads.
//!
//! [`write()`] copies a chosen set of entries into a new folder in the install's own format, an
//! `index.tfi` and `archive<N>.tfa` files per directory, so [`Install::open`] reads the pack as it
//! reads the install. Two kinds of entries go in:
//!
//! - [`Keep::Data`]: the entry whole, in the archive of the same number it had, laid out again at
//!   4-byte offsets and deflated at level 9 as one sync-flushed stream that never finishes (the
//!   client's own archives are stored blocks, so a pack is a fraction of their size);
//! - [`Keep::Listing`]: the name, size and hash alone, in an archive of its own that holds no data
//!   (`archive<M>.tfa` with `M` one past the directory's highest number). Listings, globs and
//!   name lookups see the entry, and reading it fails with [`Error::ArchiveTooShort`].
//!
//! Every other entry is left out, and a directory with nothing kept is not written. The root
//! files the build fingerprint reads, `manifest.txt` and `Trove_x64.exe`, are copied as they are.
//!
//! What a server reads comes from [`record_reads`]: while it is on, every entry read through any
//! [`Install`] of the process is noted, and [`recorded_reads`] hands the paths back.
//!
//! A pack is game content: whoever makes one keeps it to themselves.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::archive::{Entry, INDEX_FILE_NAME, Install};
use crate::error::Error;
use crate::fingerprint::{EXE_FILE_NAME, MANIFEST_FILE_NAME};
use crate::inflate::deflate_unfinished;
use crate::varint::write_uleb;

/// The deflate level of a pack's archives.
const LEVEL: u32 = 9;

static RECORDING: AtomicBool = AtomicBool::new(false);
static READS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Starts noting every entry read through any [`Install`] of this process, from an empty list, or
/// stops it.
pub fn record_reads(on: bool) {
    if on {
        lock_reads().clear();
    }
    RECORDING.store(on, Ordering::Release);
}

/// The install-relative paths of the entries read since [`record_reads`] was turned on.
#[must_use]
pub fn recorded_reads() -> BTreeSet<String> {
    lock_reads().clone()
}

/// Notes a read entry while recording ([`crate::archive`]'s reads call it).
pub(crate) fn note_read(path: &str) {
    if RECORDING.load(Ordering::Acquire) {
        lock_reads().insert(path.to_owned());
    }
}

fn lock_reads() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
    READS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a pack keeps of an entry ([`write()`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// The whole entry.
    Data,
    /// Its name, size and hash, without its bytes.
    Listing,
}

/// What [`write()`] wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PackStats {
    /// Directories written, each with an index.
    pub dirs: usize,
    /// Entries kept whole, and their bytes.
    pub data_entries: usize,
    pub data_bytes: u64,
    /// Entries kept as names only.
    pub listed_entries: usize,
    /// Entries left out.
    pub dropped_entries: usize,
    /// Bytes on disk: the archives, the indexes and the root files.
    pub archive_bytes: u64,
    pub index_bytes: u64,
    pub root_bytes: u64,
}

impl PackStats {
    /// Every byte the pack holds on disk.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.archive_bytes + self.index_bytes + self.root_bytes
    }
}

/// One directory's records, in path order, and its data archives by number.
#[derive(Default)]
struct Dir<'a> {
    records: Vec<(&'a Entry, Keep)>,
    archives: BTreeMap<u32, Vec<&'a Entry>>,
}

/// Writes a pack of `install` into `out`, which must not exist or be empty, keeping of each entry
/// what `keep` says ([`Keep`], `None` to leave it out).
///
/// # Errors
///
/// [`Error::Io`] when `out` is not empty or a file cannot be written, or any read error of the
/// install.
pub fn write(
    install: &Install,
    keep: impl Fn(&Entry) -> Option<Keep>,
    out: &Path,
) -> Result<PackStats, Error> {
    match fs::read_dir(out).map(|mut items| items.next().is_some()) {
        Ok(true) => {
            let error = std::io::Error::new(ErrorKind::AlreadyExists, "the folder is not empty");
            return Err(Error::io(out)(error));
        }
        Ok(false) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(Error::io(out)(error)),
    }
    let mut stats = PackStats::default();
    let mut dirs: BTreeMap<&str, Dir<'_>> = BTreeMap::new();
    for entry in install.iter() {
        let Some(kept) = keep(entry) else {
            stats.dropped_entries += 1;
            continue;
        };
        let dir = dirs.entry(entry.dir()).or_default();
        dir.records.push((entry, kept));
        if kept == Keep::Data {
            let archive = dir.archives.entry(entry.archive_number()).or_default();
            archive.push(entry);
        }
    }
    for (rel, dir) in &dirs {
        let abs = out.join(rel);
        fs::create_dir_all(&abs).map_err(Error::io(&abs))?;
        // Each data archive laid out again: the new offset of each entry.
        let mut offsets: BTreeMap<&str, u32> = BTreeMap::new();
        for (&number, entries) in &dir.archives {
            let mut data = Vec::new();
            for (entry, bytes) in install.scan(entries.iter().copied()) {
                let bytes = bytes?;
                data.resize(data.len().next_multiple_of(4), 0);
                offsets.insert(entry.path(), offset(data.len(), &abs)?);
                data.extend_from_slice(&bytes);
                stats.data_entries += 1;
                stats.data_bytes += bytes.len() as u64;
            }
            data.resize(data.len().next_multiple_of(4), 0);
            stats.archive_bytes += write_archive(&abs, number, &data)?;
        }
        let listing = dir
            .records
            .iter()
            .any(|(_, kept)| *kept == Keep::Listing)
            .then(|| {
                let highest = dir.records.iter().map(|(entry, _)| entry.archive_number());
                highest.max().unwrap_or(0).saturating_add(1)
            });
        if let Some(number) = listing {
            stats.archive_bytes += write_archive(&abs, number, &[])?;
        }
        let mut index = Vec::new();
        for &(entry, kept) in &dir.records {
            let (archive, at) = match (kept, listing) {
                (Keep::Listing, Some(number)) => {
                    stats.listed_entries += 1;
                    (number, 0)
                }
                _ => (entry.archive_number(), offsets[entry.path()]),
            };
            write_uleb(entry.name().len() as u64, &mut index);
            index.extend_from_slice(entry.name().as_bytes());
            for value in [archive, at, entry.size(), entry.hash()] {
                write_uleb(u64::from(value), &mut index);
            }
        }
        let path = abs.join(INDEX_FILE_NAME);
        fs::write(&path, &index).map_err(Error::io(&path))?;
        stats.index_bytes += index.len() as u64;
        stats.dirs += 1;
    }
    fs::create_dir_all(out).map_err(Error::io(out))?;
    for name in [MANIFEST_FILE_NAME, EXE_FILE_NAME] {
        let (from, to) = (install.root().join(name), out.join(name));
        stats.root_bytes += fs::copy(&from, &to).map_err(Error::io(&from))?;
    }
    Ok(stats)
}

fn offset(len: usize, dir: &Path) -> Result<u32, Error> {
    u32::try_from(len).map_err(|_| {
        let error = std::io::Error::new(ErrorKind::FileTooLarge, "an archive passes 4 GiB");
        Error::io(dir)(error)
    })
}

/// Writes `data` as `archive<number>.tfa` in `dir`, deflated as the client's archives are laid
/// out; returns its size on disk.
fn write_archive(dir: &Path, number: u32, data: &[u8]) -> Result<u64, Error> {
    let path = dir.join(format!("archive{number}.tfa"));
    let stream = deflate_unfinished(data, LEVEL)
        .map_err(|error| Error::io(&path)(std::io::Error::other(error.to_string())))?;
    fs::write(&path, &stream).map_err(Error::io(&path))?;
    Ok(stream.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::trv_hash;
    use crate::inflate::tests::sync_flushed;

    /// An index record: name, archive, offset, size, hash.
    type Record<'a> = (&'a str, u32, u32, u32, u32);

    fn index_bytes(records: &[Record<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        for &(name, archive, offset, size, hash) in records {
            write_uleb(name.len() as u64, &mut out);
            out.extend_from_slice(name.as_bytes());
            for value in [archive, offset, size, hash] {
                write_uleb(u64::from(value), &mut out);
            }
        }
        out
    }

    /// An install of two directories: `a` holds `keep.bin` and `list.bin` in archive 0 and
    /// `drop.bin` in archive 1; `b/c` holds `other.bin`.
    fn install(root: &Path) -> Install {
        let files: [(&str, &str, u32, &[u8]); 4] = [
            ("a", "keep.bin", 0, b"kept whole"),
            ("a", "list.bin", 0, b"named only"),
            ("a", "drop.bin", 1, b"left out"),
            ("b/c", "other.bin", 0, b"also whole"),
        ];
        let mut indexes: BTreeMap<&str, Vec<Record<'_>>> = BTreeMap::new();
        let mut archives: BTreeMap<(&str, u32), Vec<u8>> = BTreeMap::new();
        for (dir, name, number, bytes) in files {
            let data = archives.entry((dir, number)).or_default();
            let at = data.len() as u32;
            data.extend_from_slice(bytes);
            let record = (name, number, at, bytes.len() as u32, trv_hash(bytes));
            indexes.entry(dir).or_default().push(record);
        }
        for (dir, records) in &indexes {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join(INDEX_FILE_NAME), index_bytes(records)).unwrap();
        }
        for ((dir, number), data) in &mut archives {
            data.resize(data.len().next_multiple_of(4), 0);
            let path = root.join(dir).join(format!("archive{number}.tfa"));
            fs::write(path, sync_flushed(data, 0)).unwrap();
        }
        fs::write(root.join(MANIFEST_FILE_NAME), "version STABLE-1-2-A-3\n").unwrap();
        fs::write(root.join(EXE_FILE_NAME), b"exe").unwrap();
        Install::open(root).unwrap()
    }

    #[test]
    fn a_pack_holds_the_read_entries_whole_and_names_the_listed_ones() {
        let dir = tempfile::tempdir().unwrap();
        let full = install(&dir.path().join("full"));
        record_reads(true);
        full.read("a/keep.bin").unwrap();
        for (_, bytes) in full.scan(full.entries("b/**").unwrap()) {
            bytes.unwrap();
        }
        record_reads(false);
        full.read("a/drop.bin").unwrap();
        // Other tests of this process may read while it records: only this install's paths count.
        let read = recorded_reads();
        let ours = ["a/keep.bin", "a/list.bin", "a/drop.bin", "b/c/other.bin"];
        let ours: Vec<&str> = ours
            .into_iter()
            .filter(|path| read.contains(*path))
            .collect();
        assert_eq!(ours, ["a/keep.bin", "b/c/other.bin"]);

        let out = dir.path().join("pack");
        let keep = |entry: &Entry| match entry.path() {
            path if read.contains(path) => Some(Keep::Data),
            "a/list.bin" => Some(Keep::Listing),
            _ => None,
        };
        let stats = write(&full, keep, &out).unwrap();
        assert_eq!(
            (
                stats.dirs,
                stats.data_entries,
                stats.listed_entries,
                stats.dropped_entries
            ),
            (2, 2, 1, 1)
        );
        assert_eq!(stats.root_bytes, 26);

        let pack = Install::open(&out).unwrap();
        assert_eq!(&pack.read("a/keep.bin").unwrap()[..], b"kept whole");
        assert_eq!(&pack.read("b/c/other.bin").unwrap()[..], b"also whole");
        let listed = pack.entry("a/list.bin").unwrap();
        assert_eq!(listed.size(), 10);
        assert!(matches!(
            pack.read_entry(listed),
            Err(Error::ArchiveTooShort { .. })
        ));
        assert!(pack.entry("a/drop.bin").is_none());
        assert_eq!(
            crate::BuildFingerprint::from_install(&out).unwrap(),
            crate::BuildFingerprint::from_install(full.root()).unwrap()
        );
        // A folder that holds something is never written into.
        assert!(matches!(write(&full, keep, &out), Err(Error::Io { .. })));
    }
}
