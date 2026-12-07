// Ported from AallynReed/BetterTroveTools (P4), https://github.com/AallynReed/BetterTroveTools,
// commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb, MIT License, Copyright (c) 2026-Present Aallyn Reed:
// utils/archive_parser.py (TFIndex.get_files_list, TFArchive.content, TroveFile.content) and
// models/trv/prefab_ally.py (read_archive_content, _load_index, find_index_entry). See
// THIRD_PARTY_NOTICES.md. Format restated in docs/research/p4-content-formats.md §1.

//! The client's archive tree.
//!
//! An archive is a directory holding one `index.tfi` and one or more `archive<N>.tfa`. The index
//! lists only the files of its own directory, as flat names; subdirectories carry their own index.
//! So an entry's install-relative path is the index directory plus the stored name, for example
//! `prefabs/class/gunslinger.binfab` (doc §1.1). Each `.tfa` is one zlib stream, sync-flushed and
//! never finished, and an entry's offset and size address the inflated stream (doc §1.4).
//!
//! [`Install::open`] walks the install root and parses every index. An archive whose stream is
//! all stored blocks (every archive of most directories, doc §1.4) is read in place: a file's
//! bytes are copied out of the blocks that hold them, skipping each block's 5-byte header, with
//! nothing kept between reads. Any other archive is inflated lazily, as a whole, on the first read
//! of one of its entries, and kept in a byte-bounded LRU. Every read is bounds-checked and, by
//! default, verified against the index hash ([`crate::trv_hash`]).
//!
//! Only `index.tfi` and `archive<N>.tfa` files are opened, read-only. Directories named `Logs` are
//! not entered.

use std::collections::{BTreeMap, btree_map};
use std::fmt;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use bytes::Bytes;
use globset::GlobBuilder;
use serde::Serialize;
use thiserror::Error;

use crate::cache::{ByteLru, CacheStats};
use crate::error::Error;
use crate::hash::trv_hash;
use crate::inflate;
use crate::reader::Reader;
use crate::varint::VarintError;

/// File name of an archive directory's index.
pub const INDEX_FILE_NAME: &str = "index.tfi";

/// Default budget of the inflated-archive cache: 64 MiB. Only archives that are not all stored
/// blocks go through it, stored ones being read in place: 191 of the 3,311 of build 103-457 (3,349
/// archives in 103-475).
pub const DEFAULT_CACHE_BUDGET: u64 = 64 << 20;

/// Output allowed past the length an archive's index implies before inflating stops with an error.
/// In build 103-455 every archive inflates to exactly the end of its last file rounded up to 4
/// (doc §1.4); the slack absorbs a different alignment in a later build while still bounding memory.
const INFLATE_SLACK: usize = 1 << 20;

/// Settings for [`Install::open_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOptions {
    /// Bytes of inflated archives the cache may hold. An archive larger than this is inflated for
    /// each read and not cached. Zero disables caching.
    pub cache_budget_bytes: u64,
    /// Check each read against the hash stored in the index.
    pub verify_hashes: bool,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            cache_budget_bytes: DEFAULT_CACHE_BUDGET,
            verify_hashes: true,
        }
    }
}

// index.tfi

/// One record of an `index.tfi`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexRecord {
    /// File name, relative to the index's directory.
    pub name: String,
    /// `N` of the `archive<N>.tfa` holding the file.
    pub archive: u32,
    /// Byte offset in the inflated archive.
    pub offset: u32,
    /// Size in bytes (0 is valid).
    pub size: u32,
    /// TRV checksum of the file bytes.
    pub hash: u32,
}

/// A malformed `index.tfi`: what is wrong and at which byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("byte {offset}: {kind}")]
pub struct IndexError {
    /// Byte offset of the failing field.
    pub offset: usize,
    /// What is wrong.
    pub kind: IndexErrorKind,
}

/// The kinds of [`IndexError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum IndexErrorKind {
    /// A varint field is truncated, too long or wider than 32 bits.
    #[error("{field}: {error}")]
    Varint {
        /// Which field.
        field: &'static str,
        /// The varint failure.
        error: VarintError,
    },
    /// The name length runs past the end of the index.
    #[error("name length {0} runs past the end of the index")]
    NameLength(u64),
    /// A record with an empty name.
    #[error("empty file name")]
    EmptyName,
    /// A name that is not UTF-8.
    #[error("file name is not UTF-8")]
    NameNotUtf8,
    /// A name containing NUL, `/` or `\` (LOCAL: none of the 142,210 names in 103-455 does).
    #[error("file name contains a NUL byte or a path separator")]
    NameCharacters,
}

/// Parses a whole `index.tfi`: records repeat to the end of the file, with no header, count or
/// trailer, and the last record must end exactly at the end (doc §1.2).
pub fn parse_index(data: &[u8]) -> Result<Vec<IndexRecord>, IndexError> {
    let mut r = Reader::new(data);
    let mut records = Vec::new();
    while !r.is_empty() {
        let at = r.pos();
        let name_len = r.uleb().map_err(|error| IndexError {
            offset: at,
            kind: IndexErrorKind::Varint {
                field: "name length",
                error,
            },
        })?;
        let name_at = r.pos();
        let raw = usize::try_from(name_len)
            .ok()
            .and_then(|len| r.take(len))
            .ok_or(IndexError {
                offset: at,
                kind: IndexErrorKind::NameLength(name_len),
            })?;
        let name = index_name(raw).map_err(|kind| IndexError {
            offset: name_at,
            kind,
        })?;
        let archive = u32_field(&mut r, "archive number")?;
        let offset = u32_field(&mut r, "offset")?;
        let size = u32_field(&mut r, "size")?;
        let hash = u32_field(&mut r, "hash")?;
        records.push(IndexRecord {
            name,
            archive,
            offset,
            size,
            hash,
        });
    }
    Ok(records)
}

fn u32_field(r: &mut Reader<'_>, field: &'static str) -> Result<u32, IndexError> {
    let at = r.pos();
    r.uleb32().map_err(|error| IndexError {
        offset: at,
        kind: IndexErrorKind::Varint { field, error },
    })
}

fn index_name(raw: &[u8]) -> Result<String, IndexErrorKind> {
    if raw.is_empty() {
        return Err(IndexErrorKind::EmptyName);
    }
    if raw.iter().any(|&b| matches!(b, 0 | b'/' | b'\\')) {
        return Err(IndexErrorKind::NameCharacters);
    }
    String::from_utf8(raw.to_vec()).map_err(|_| IndexErrorKind::NameNotUtf8)
}

// catalog types

/// One file listed by an `index.tfi`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    path: Box<str>,
    archive: usize,
    archive_number: u32,
    offset: u32,
    size: u32,
    hash: u32,
}

impl Entry {
    /// Install-relative path with `/` separators, directory case as on disk (lookups ignore case).
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The stored file name.
    pub fn name(&self) -> &str {
        self.path
            .rsplit_once('/')
            .map_or(&self.path, |(_, name)| name)
    }

    /// The install-relative directory of the entry's index (empty for the root).
    pub fn dir(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }

    /// The text after the last `.` of the name, if the name has one that is not its first byte.
    pub fn extension(&self) -> Option<&str> {
        let name = self.name();
        match name.rfind('.') {
            Some(dot) if dot > 0 => Some(&name[dot + 1..]),
            _ => None,
        }
    }

    /// `N` of the `archive<N>.tfa` holding the entry.
    pub fn archive_number(&self) -> u32 {
        self.archive_number
    }

    /// Byte offset in the inflated archive.
    pub fn offset(&self) -> u32 {
        self.offset
    }

    /// Size in bytes.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// TRV checksum stored in the index.
    pub fn hash(&self) -> u32 {
        self.hash
    }
}

/// One `archive<N>.tfa` referenced by an index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    dir: Box<str>,
    number: u32,
    required_len: u64,
    entries: Vec<usize>,
}

impl Archive {
    /// Install-relative directory.
    pub fn dir(&self) -> &str {
        &self.dir
    }

    /// The archive number `N`.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// Install-relative path of the `.tfa` file.
    pub fn path(&self) -> String {
        archive_path(&self.dir, self.number)
    }

    /// End of the furthest entry: the inflated stream must be at least this long.
    pub fn required_len(&self) -> u64 {
        self.required_len
    }

    /// The inflated length the index implies: the end of the last file rounded up to 4 (LOCAL:
    /// 3,310 of 3,310 archives in 103-455, doc §0.4).
    pub fn expected_len(&self) -> u64 {
        self.required_len.next_multiple_of(4)
    }

    /// Number of index records in this archive.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }
}

/// A whole archive inflated by [`Install::inflate_archive`].
#[derive(Debug, Clone)]
pub struct InflatedArchive {
    /// The inflated stream.
    pub data: Bytes,
    /// Whether the zlib stream had a final block; the client's own archives never do.
    pub finished: bool,
    /// Input bytes after the end of a finished stream.
    pub trailing_input: usize,
}

/// Counts describing an open install, for logs and the census.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Stats {
    /// `index.tfi` files parsed.
    pub index_files: usize,
    /// `archive<N>.tfa` files found on disk.
    pub archive_files_on_disk: usize,
    /// Their total size.
    pub archive_bytes_on_disk: u64,
    /// Archives referenced by an index.
    pub archives_referenced: usize,
    /// Archives on disk that no index references.
    pub archives_unreferenced: usize,
    /// Index records.
    pub entries: usize,
    /// Sum of entry sizes.
    pub entry_bytes: u64,
    /// Entries of size 0.
    pub zero_size_entries: usize,
    /// Entries whose path repeats an earlier one, ignoring case (not reachable by path lookup).
    pub duplicate_paths: usize,
    /// Archives inflated so far (cached reads, uncached reads and scans).
    pub archives_inflated: u64,
    /// Bytes produced by those inflations.
    pub inflated_bytes: u64,
    /// The inflated-archive cache.
    pub cache: CacheStats,
}

// install

/// The archive catalog of one client install, opened read-only.
///
/// `Send + Sync`: reads share the cache and block on file I/O, so async code calls them from a
/// blocking thread.
pub struct Install {
    root: PathBuf,
    options: InstallOptions,
    archives: Vec<Archive>,
    entries: Vec<Entry>,
    /// Entry ids sorted by ASCII-lowercased path, a path repeated (ignoring case) only by its
    /// first in path order: the lookup by path, without a lowercased copy of every path.
    by_path: Vec<usize>,
    /// Entry ids sorted by ASCII-lowercased file name, then path; built on first use.
    by_name: OnceLock<Vec<usize>>,
    index_files: usize,
    archive_files_on_disk: usize,
    archive_bytes_on_disk: u64,
    entry_bytes: u64,
    zero_size_entries: usize,
    unreferenced_archives: Vec<String>,
    duplicate_paths: Vec<String>,
    cache: Mutex<ByteLru>,
    /// Per archive, how its file holds its stream; found on its first read.
    layouts: Box<[OnceLock<Layout>]>,
    archives_inflated: AtomicU64,
    inflated_bytes: AtomicU64,
}

/// How an archive's file holds its zlib stream ([`Install::layout`]).
#[derive(Debug)]
enum Layout {
    /// Every block stored and none final, the stream exactly as long as the index implies: its
    /// files are read in place.
    Stored(Vec<StoredBlock>),
    /// Anything else, or a file that could not be looked at: inflated whole.
    Deflated,
}

/// One stored block of an archive's stream that holds data.
#[derive(Debug, Clone, Copy)]
struct StoredBlock {
    /// Where its data starts in the inflated stream.
    start: u64,
    /// And in the file.
    file: u64,
    /// Its length.
    len: u64,
}

impl StoredBlock {
    fn end(&self) -> u64 {
        self.start + self.len
    }
}

impl fmt::Debug for Install {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Install")
            .field("root", &self.root)
            .field("options", &self.options)
            .field("index_files", &self.index_files)
            .field("archives", &self.archives.len())
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

/// Listing of one directory of the walk.
struct DirListing {
    abs: PathBuf,
    rel: String,
    has_index: bool,
    /// Archive number to on-disk size.
    archives: BTreeMap<u32, u64>,
}

impl Install {
    /// Opens the install at `root` (the directory holding `prefabs/`, `blueprints/`, ... ; for the
    /// Steam build `.../Trove/Games/Trove/Live`) with default options.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, Error> {
        Self::open_with(root, InstallOptions::default())
    }

    /// Opens the install at `root`: walks it, parses every `index.tfi` and checks that every
    /// referenced archive exists. Archives are not inflated until read.
    pub fn open_with(root: impl AsRef<Path>, options: InstallOptions) -> Result<Self, Error> {
        let root = root.as_ref().to_path_buf();
        let dirs = walk(&root)?;
        let mut archives: Vec<Archive> = Vec::new();
        let mut entries: Vec<Entry> = Vec::new();
        let mut unreferenced_archives = Vec::new();
        let (mut index_files, mut archive_files_on_disk, mut archive_bytes_on_disk) = (0, 0, 0u64);
        for dir in &dirs {
            archive_files_on_disk += dir.archives.len();
            archive_bytes_on_disk += dir.archives.values().sum::<u64>();
            let mut ids: BTreeMap<u32, usize> = BTreeMap::new();
            if dir.has_index {
                index_files += 1;
                let index_path = dir.abs.join(INDEX_FILE_NAME);
                let data = fs::read(&index_path).map_err(Error::io(&index_path))?;
                let records = parse_index(&data).map_err(|source| Error::Index {
                    path: index_path.clone(),
                    source,
                })?;
                for record in records {
                    let id = match ids.entry(record.archive) {
                        btree_map::Entry::Occupied(slot) => *slot.get(),
                        btree_map::Entry::Vacant(slot) => {
                            if !dir.archives.contains_key(&record.archive) {
                                return Err(Error::MissingArchive {
                                    archive: archive_path(&dir.rel, record.archive),
                                });
                            }
                            archives.push(Archive {
                                dir: dir.rel.clone().into_boxed_str(),
                                number: record.archive,
                                required_len: 0,
                                entries: Vec::new(),
                            });
                            *slot.insert(archives.len() - 1)
                        }
                    };
                    let end = u64::from(record.offset) + u64::from(record.size);
                    let archive = &mut archives[id];
                    archive.required_len = archive.required_len.max(end);
                    entries.push(Entry {
                        path: join(&dir.rel, &record.name).into_boxed_str(),
                        archive: id,
                        archive_number: record.archive,
                        offset: record.offset,
                        size: record.size,
                        hash: record.hash,
                    });
                }
            }
            for &number in dir.archives.keys() {
                if !ids.contains_key(&number) {
                    unreferenced_archives.push(archive_path(&dir.rel, number));
                }
            }
        }

        entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        for (i, entry) in entries.iter().enumerate() {
            archives[entry.archive].entries.push(i);
        }
        // Ids are in path order: of paths equal but for case, the first in path order leads.
        let mut by_path: Vec<usize> = (0..entries.len()).collect();
        let lower_path = |&i: &usize| &*entries[i].path;
        by_path.sort_unstable_by(|a, b| {
            cmp_ignore_ascii_case(lower_path(a), lower_path(b)).then(a.cmp(b))
        });
        let mut repeated = Vec::new();
        by_path.dedup_by(|later, first| {
            let same = entries[*later]
                .path
                .eq_ignore_ascii_case(&entries[*first].path);
            if same {
                repeated.push(*later);
            }
            same
        });
        repeated.sort_unstable();
        let duplicate_paths: Vec<String> = (repeated.iter())
            .map(|&i| entries[i].path.to_string())
            .collect();
        if let Some(first) = duplicate_paths.first() {
            tracing::warn!(
                count = duplicate_paths.len(),
                first = %first,
                "entry paths repeat (ignoring case); lookups return the first in path order"
            );
        }
        if let Some(first) = unreferenced_archives.first() {
            tracing::warn!(
                count = unreferenced_archives.len(),
                first = %first,
                "archives on disk that no index references"
            );
        }
        let entry_bytes = entries.iter().map(|e| u64::from(e.size)).sum();
        let zero_size_entries = entries.iter().filter(|e| e.size == 0).count();
        tracing::debug!(
            root = %root.display(),
            index_files,
            archives = archives.len(),
            entries = entries.len(),
            "opened install"
        );
        Ok(Self {
            cache: Mutex::new(ByteLru::new(options.cache_budget_bytes)),
            layouts: archives.iter().map(|_| OnceLock::new()).collect(),
            root,
            options,
            archives,
            entries,
            by_path,
            by_name: OnceLock::new(),
            index_files,
            archive_files_on_disk,
            archive_bytes_on_disk,
            entry_bytes,
            zero_size_entries,
            unreferenced_archives,
            duplicate_paths,
            archives_inflated: AtomicU64::new(0),
            inflated_bytes: AtomicU64::new(0),
        })
    }

    /// The install root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The options in effect.
    pub fn options(&self) -> &InstallOptions {
        &self.options
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the install lists no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// All entries, sorted by path.
    pub fn iter(&self) -> std::slice::Iter<'_, Entry> {
        self.entries.iter()
    }

    /// The entry at an install-relative path. Case is ignored, `\` counts as `/`, and a leading
    /// `./` or `/` is dropped.
    pub fn entry(&self, path: &str) -> Option<&Entry> {
        let path = normalize_path(path);
        let found = (self.by_path)
            .binary_search_by(|&i| cmp_ignore_ascii_case(&self.entries[i].path, &path));
        found.ok().map(|at| &self.entries[self.by_path[at]])
    }

    /// Entries whose path matches a glob, in path order. Matching ignores case and `*` also
    /// crosses `/` (as with Python's `fnmatch`); `**` works as well.
    pub fn entries(&self, pattern: &str) -> Result<impl Iterator<Item = &Entry>, Error> {
        let matcher = GlobBuilder::new(pattern)
            .case_insensitive(true)
            .literal_separator(false)
            .build()
            .map_err(|source| Error::Glob {
                pattern: pattern.to_owned(),
                source,
            })?
            .compile_matcher();
        Ok(self
            .entries
            .iter()
            .filter(move |entry| matcher.is_match(&*entry.path)))
    }

    /// Entries whose file name is `name` (a bare name such as `foo.blueprint`; ASCII case is
    /// ignored), wherever they sit, in path order.
    ///
    /// Names are not unique, so the caller chooses among the matches; the index is built on first
    /// use.
    pub fn entries_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Entry> {
        let ids = self.by_name.get_or_init(|| {
            let mut ids: Vec<usize> = (0..self.entries.len()).collect();
            // Ids are in path order, so they order entries of the same name by path.
            let name = |&i: &usize| self.entries[i].name();
            ids.sort_unstable_by(|a, b| cmp_ignore_ascii_case(name(a), name(b)).then(a.cmp(b)));
            ids
        });
        let first =
            ids.partition_point(|&i| cmp_ignore_ascii_case(self.entries[i].name(), name).is_lt());
        ids[first..]
            .iter()
            .map(|&i| &self.entries[i])
            .take_while(move |entry| entry.name().eq_ignore_ascii_case(name))
    }

    /// Entries listed by the index of directory `dir` (its direct files), in path order; case is
    /// ignored.
    pub fn entries_in_dir(&self, dir: &str) -> impl Iterator<Item = &Entry> {
        let dir = normalize_path(dir);
        let dir = dir.trim_end_matches('/').to_owned();
        self.entries
            .iter()
            .filter(move |entry| entry.dir().eq_ignore_ascii_case(&dir))
    }

    /// Every archive referenced by an index.
    pub fn archives(&self) -> &[Archive] {
        &self.archives
    }

    /// The archive holding `entry`.
    pub fn archive_of(&self, entry: &Entry) -> Option<&Archive> {
        if !self.owns_entry(entry) {
            return None;
        }
        self.archives.get(entry.archive)
    }

    /// The entries stored in `archive`, in path order.
    pub fn archive_entries(&self, archive: &Archive) -> impl Iterator<Item = &Entry> {
        let ids: &[usize] = if self.owns_archive(archive) {
            &archive.entries
        } else {
            &[]
        };
        ids.iter().filter_map(|&i| self.entries.get(i))
    }

    /// Reads the file at an install-relative path (see [`Install::entry`] for path rules).
    pub fn read(&self, path: &str) -> Result<Bytes, Error> {
        let entry = self
            .entry(path)
            .ok_or_else(|| Error::NotFound(path.to_owned()))?;
        self.read_entry(entry)
    }

    /// Reads one entry, in place from an archive of stored blocks, else through the archive
    /// cache; bounds-checked and (unless disabled) verified against its index hash.
    pub fn read_entry(&self, entry: &Entry) -> Result<Bytes, Error> {
        if !self.owns_entry(entry) {
            return Err(Error::ForeignHandle);
        }
        let archive = self
            .archives
            .get(entry.archive)
            .ok_or(Error::ForeignHandle)?;
        if let Layout::Stored(blocks) = self.layout(entry.archive, archive) {
            let path = self.archive_file(archive);
            let file = File::open(&path).map_err(Error::io(&path))?;
            return self.read_stored(&file, blocks, entry, archive);
        }
        let data = self.cached_archive(entry.archive, archive)?;
        let file = self.extract(&data, entry, archive)?;
        if file.len().saturating_mul(2) >= data.len() {
            Ok(file)
        } else {
            Ok(Bytes::copy_from_slice(&file))
        }
    }

    /// Whether `archive` is read in place: its stream is all stored blocks, none final, exactly
    /// as long as its index implies. Looks at the file on the first call.
    pub fn in_place(&self, archive: &Archive) -> bool {
        let id = self.archives.iter().position(|a| std::ptr::eq(a, archive));
        id.is_some_and(|id| matches!(self.layout(id, archive), Layout::Stored(_)))
    }

    /// Inflates a whole archive from disk, bypassing the cache.
    ///
    /// Fails if the stream is corrupt, shorter than its index needs, or over 1 MiB longer.
    pub fn inflate_archive(&self, archive: &Archive) -> Result<InflatedArchive, Error> {
        if !self.owns_archive(archive) {
            return Err(Error::ForeignHandle);
        }
        let file = self.archive_file(archive);
        let compressed = fs::read(&file).map_err(Error::io(&file))?;
        let expected = usize::try_from(archive.expected_len()).unwrap_or(usize::MAX);
        let inflated = inflate::inflate_zlib(
            &compressed,
            expected,
            expected.saturating_add(INFLATE_SLACK),
        )
        .map_err(|source| Error::Inflate {
            archive: archive.path(),
            source,
        })?;
        let actual = inflated.data.len() as u64;
        self.archives_inflated.fetch_add(1, Ordering::Relaxed);
        self.inflated_bytes.fetch_add(actual, Ordering::Relaxed);
        if actual < archive.required_len {
            return Err(Error::ArchiveTooShort {
                archive: archive.path(),
                actual,
                required: archive.required_len,
            });
        }
        if actual != archive.expected_len() || inflated.trailing > 0 {
            tracing::warn!(
                archive = %archive.path(),
                actual,
                expected = archive.expected_len(),
                trailing_input = inflated.trailing,
                "archive length differs from what its index implies"
            );
        }
        Ok(InflatedArchive {
            data: Bytes::from(inflated.data),
            finished: inflated.finished,
            trailing_input: inflated.trailing,
        })
    }

    /// Reads many entries with one inflation per archive, in offset order, bypassing the cache;
    /// each item is the entry and its checked bytes, which share the archive buffer. An archive of
    /// stored blocks is read in place instead, a file at a time.
    pub fn scan<'a>(&'a self, entries: impl IntoIterator<Item = &'a Entry>) -> Scan<'a> {
        let mut queue: Vec<&'a Entry> = entries.into_iter().collect();
        queue.sort_by_key(|entry| (entry.archive, entry.offset, entry.size));
        Scan {
            install: self,
            queue: queue.into_iter(),
            current: None,
        }
    }

    /// Counts describing the install and the cache.
    pub fn stats(&self) -> Stats {
        Stats {
            index_files: self.index_files,
            archive_files_on_disk: self.archive_files_on_disk,
            archive_bytes_on_disk: self.archive_bytes_on_disk,
            archives_referenced: self.archives.len(),
            archives_unreferenced: self.unreferenced_archives.len(),
            entries: self.entries.len(),
            entry_bytes: self.entry_bytes,
            zero_size_entries: self.zero_size_entries,
            duplicate_paths: self.duplicate_paths.len(),
            archives_inflated: self.archives_inflated.load(Ordering::Relaxed),
            inflated_bytes: self.inflated_bytes.load(Ordering::Relaxed),
            cache: self.lock_cache().stats(),
        }
    }

    /// Install-relative paths of archives on disk that no index references.
    pub fn unreferenced_archives(&self) -> &[String] {
        &self.unreferenced_archives
    }

    /// Paths that repeat an earlier entry's path, ignoring case.
    pub fn duplicate_paths(&self) -> &[String] {
        &self.duplicate_paths
    }

    fn owns_entry(&self, entry: &Entry) -> bool {
        self.entries
            .as_ptr_range()
            .contains(&std::ptr::from_ref(entry))
    }

    fn owns_archive(&self, archive: &Archive) -> bool {
        self.archives
            .as_ptr_range()
            .contains(&std::ptr::from_ref(archive))
    }

    /// The `.tfa` file of `archive`.
    fn archive_file(&self, archive: &Archive) -> PathBuf {
        self.root
            .join(&*archive.dir)
            .join(archive_file_name(archive.number))
    }

    /// How the archive `id`'s file holds its stream, looked at on the first call: a file that
    /// cannot be opened or read counts as deflated, so that the inflating read reports why.
    fn layout(&self, id: usize, archive: &Archive) -> &Layout {
        self.layouts[id].get_or_init(|| {
            let found = File::open(self.archive_file(archive)).and_then(|file| {
                let len = file.metadata()?.len();
                stored_blocks(&file, len, archive.expected_len())
            });
            match found {
                Ok(Some(blocks)) => Layout::Stored(blocks),
                Ok(None) | Err(_) => Layout::Deflated,
            }
        })
    }

    /// The entry's bytes read in place from `file`, the archive's file whose stream is `blocks`,
    /// optionally hash-verified.
    fn read_stored(
        &self,
        file: &File,
        blocks: &[StoredBlock],
        entry: &Entry,
        archive: &Archive,
    ) -> Result<Bytes, Error> {
        let start = u64::from(entry.offset);
        let end = start + u64::from(entry.size);
        let held = blocks.last().map_or(0, StoredBlock::end);
        if end > held {
            return Err(Error::ArchiveTooShort {
                archive: archive.path(),
                actual: held,
                required: end,
            });
        }
        let mut out = vec![0u8; entry.size as usize];
        let (mut at, mut filled) = (start, 0);
        let mut block = blocks.partition_point(|block| block.end() <= start);
        while filled < out.len() {
            let Some(held) = blocks.get(block) else {
                break;
            };
            let within = at - held.start;
            let n = usize::try_from((held.len - within).min(end - at)).unwrap_or(usize::MAX);
            read_exact_at(file, &mut out[filled..filled + n], held.file + within)
                .map_err(Error::io(self.archive_file(archive)))?;
            (at, filled, block) = (at + n as u64, filled + n, block + 1);
        }
        self.verified(entry, Bytes::from(out))
    }

    /// `file`, the bytes of `entry`, unless they fail the hash check.
    fn verified(&self, entry: &Entry, file: Bytes) -> Result<Bytes, Error> {
        if self.options.verify_hashes {
            let actual = trv_hash(&file);
            if actual != entry.hash {
                return Err(Error::HashMismatch {
                    path: entry.path.to_string(),
                    expected: entry.hash,
                    actual,
                });
            }
        }
        crate::pack::note_read(&entry.path);
        Ok(file)
    }

    fn lock_cache(&self) -> MutexGuard<'_, ByteLru> {
        // The cache holds no invariant a panic elsewhere could break; keep using it.
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cached_archive(&self, id: usize, archive: &Archive) -> Result<Bytes, Error> {
        if let Some(data) = self.lock_cache().get(id) {
            return Ok(data);
        }
        // Inflate without holding the lock; a concurrent reader may inflate the same archive, and
        // the later insert simply replaces the earlier one.
        let data = self.inflate_archive(archive)?.data;
        self.lock_cache().insert(id, data.clone());
        Ok(data)
    }

    /// The entry's bytes within its inflated archive, bounds-checked and optionally hash-verified.
    fn extract(&self, data: &Bytes, entry: &Entry, archive: &Archive) -> Result<Bytes, Error> {
        let end = u64::from(entry.offset) + u64::from(entry.size);
        let range = usize::try_from(entry.offset)
            .ok()
            .zip(usize::try_from(end).ok())
            .filter(|&(_, end)| end <= data.len());
        let Some((start, end)) = range else {
            return Err(Error::ArchiveTooShort {
                archive: archive.path(),
                actual: data.len() as u64,
                required: end,
            });
        };
        self.verified(entry, data.slice(start..end))
    }
}

/// The data blocks of the zlib stream in `file` (`len` bytes) when every block is stored and none
/// is final, and their data come to exactly `expected` bytes; `None` otherwise. Each header is
/// read in place: stored blocks keep every later header on a byte boundary, and the bits after a
/// header's three are padding, which inflaters ignore.
fn stored_blocks(file: &File, len: u64, expected: u64) -> io::Result<Option<Vec<StoredBlock>>> {
    let mut zlib = [0u8; 2];
    if len < 2 {
        return Ok(None);
    }
    read_exact_at(file, &mut zlib, 0)?;
    let [cmf, flg] = zlib;
    let deflate = cmf & 0x0F == 8 && cmf >> 4 <= 7;
    if !deflate || flg & 0x20 != 0 || u16::from_be_bytes(zlib) % 31 != 0 {
        return Ok(None);
    }
    let (mut blocks, mut pos, mut start) = (Vec::new(), 2u64, 0u64);
    while pos < len {
        let mut header = [0u8; 5];
        if len - pos < 5 {
            return Ok(None);
        }
        read_exact_at(file, &mut header, pos)?;
        let [kind, l0, l1, n0, n1] = header;
        let size = u16::from_le_bytes([l0, l1]);
        // Final bit 0, type 00 (stored), and the length's complement.
        if kind & 0b111 != 0 || size != !u16::from_le_bytes([n0, n1]) {
            return Ok(None);
        }
        let (data, size) = (pos + 5, u64::from(size));
        if size > len - data {
            return Ok(None);
        }
        if size > 0 {
            blocks.push(StoredBlock {
                start,
                file: data,
                len: size,
            });
        }
        (pos, start) = (data + size, start + size);
    }
    Ok((start == expected).then_some(blocks))
}

/// Reads exactly `buf.len()` bytes of `file` at `offset`.
#[cfg(unix)]
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// Reads exactly `buf.len()` bytes of `file` at `offset` (each caller opens its own handle).
#[cfg(not(unix))]
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = file;
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(buf)
}

impl<'a> IntoIterator for &'a Install {
    type Item = &'a Entry;
    type IntoIter = std::slice::Iter<'a, Entry>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Iterator returned by [`Install::scan`].
pub struct Scan<'a> {
    install: &'a Install,
    queue: std::vec::IntoIter<&'a Entry>,
    /// The archive being read: its id and how.
    current: Option<(usize, Held<'a>)>,
}

/// How a [`Scan`] holds the archive it reads.
enum Held<'a> {
    /// Inflated whole.
    Inflated(Bytes),
    /// Open, its stored blocks read in place.
    Stored(File, &'a [StoredBlock]),
    /// Failed for an earlier entry.
    Failed,
}

impl fmt::Debug for Scan<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scan")
            .field("remaining", &self.queue.len())
            .finish_non_exhaustive()
    }
}

impl<'a> Iterator for Scan<'a> {
    type Item = (&'a Entry, Result<Bytes, Error>);

    fn next(&mut self) -> Option<Self::Item> {
        let entry = self.queue.next()?;
        let install = self.install;
        if !install.owns_entry(entry) {
            return Some((entry, Err(Error::ForeignHandle)));
        }
        let Some(archive) = install.archives.get(entry.archive) else {
            return Some((entry, Err(Error::ForeignHandle)));
        };
        if self.current.as_ref().map(|(id, _)| *id) != Some(entry.archive) {
            let held = match install.layout(entry.archive, archive) {
                Layout::Stored(blocks) => {
                    let path = install.archive_file(archive);
                    File::open(&path)
                        .map(|file| Held::Stored(file, blocks))
                        .map_err(Error::io(&path))
                }
                Layout::Deflated => install
                    .inflate_archive(archive)
                    .map(|inflated| Held::Inflated(inflated.data)),
            };
            match held {
                Ok(held) => self.current = Some((entry.archive, held)),
                Err(err) => {
                    self.current = Some((entry.archive, Held::Failed));
                    return Some((entry, Err(err)));
                }
            }
        }
        let extracted = match &self.current {
            Some((_, Held::Inflated(data))) => install.extract(data, entry, archive),
            Some((_, Held::Stored(file, blocks))) => {
                install.read_stored(file, blocks, entry, archive)
            }
            _ => Err(Error::ArchiveUnavailable {
                archive: archive.path(),
            }),
        };
        Some((entry, extracted))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.queue.size_hint()
    }
}

// paths and the walk

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn archive_file_name(number: u32) -> String {
    format!("archive{number}.tfa")
}

fn archive_path(dir: &str, number: u32) -> String {
    join(dir, &archive_file_name(number))
}

/// Orders like comparing the ASCII-lowercased strings.
fn cmp_ignore_ascii_case(a: &str, b: &str) -> std::cmp::Ordering {
    let a = a.bytes().map(|byte| byte.to_ascii_lowercase());
    a.cmp(b.bytes().map(|byte| byte.to_ascii_lowercase()))
}

/// Lookup key: `\` to `/`, no leading `./` or `/`, ASCII-lowercase.
fn normalize_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut rest = path.as_str();
    loop {
        let next = rest.trim_start_matches('/');
        let next = next.strip_prefix("./").unwrap_or(next);
        if next.len() == rest.len() {
            break;
        }
        rest = next;
    }
    rest.to_ascii_lowercase()
}

/// `N` of a canonical `archive<N>.tfa` file name.
fn parse_archive_file_name(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("archive")?.strip_suffix(".tfa")?;
    let canonical = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits.len() == 1 || !digits.starts_with('0'));
    if canonical { digits.parse().ok() } else { None }
}

/// Depth-first walk in name order. Symbolic links to files count as files; linked directories are
/// not entered (as with `os.walk`). Directories named `logs` (any case) are skipped: launcher and
/// client logs can hold account data and never hold content.
fn walk(root: &Path) -> Result<Vec<DirListing>, Error> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((abs, rel)) = stack.pop() {
        let mut listing = DirListing {
            abs,
            rel,
            has_index: false,
            archives: BTreeMap::new(),
        };
        let mut subdirs = Vec::new();
        for item in fs::read_dir(&listing.abs).map_err(Error::io(&listing.abs))? {
            let item = item.map_err(Error::io(&listing.abs))?;
            let path = item.path();
            let Ok(name) = item.file_name().into_string() else {
                tracing::warn!(path = %path.display(), "skipping a file name that is not UTF-8");
                continue;
            };
            let file_type = item.file_type().map_err(Error::io(&path))?;
            if file_type.is_dir() {
                if !name.eq_ignore_ascii_case("logs") {
                    subdirs.push(name);
                }
                continue;
            }
            let archive_number = parse_archive_file_name(&name);
            if name != INDEX_FILE_NAME && archive_number.is_none() {
                continue;
            }
            let meta = fs::metadata(&path).map_err(Error::io(&path))?;
            if !meta.is_file() {
                continue;
            }
            match archive_number {
                Some(number) => {
                    listing.archives.insert(number, meta.len());
                }
                None => listing.has_index = true,
            }
        }
        subdirs.sort_unstable();
        for name in subdirs.into_iter().rev() {
            let child_rel = join(&listing.rel, &name);
            stack.push((listing.abs.join(&name), child_rel));
        }
        out.push(listing);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::inflate::tests::sync_flushed;
    use crate::varint::write_uleb;

    fn index_bytes(records: &[(&str, u32, u32, u32, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        for &(name, archive, offset, size, hash) in records {
            write_uleb(name.len() as u64, &mut out);
            out.extend_from_slice(name.as_bytes());
            for v in [archive, offset, size, hash] {
                write_uleb(u64::from(v), &mut out);
            }
        }
        out
    }

    #[test]
    fn parses_index_records_to_the_end() {
        let data = index_bytes(&[
            ("a.binfab", 0, 0, 3, 0x7f59_7252),
            ("b.txt", 1, 4, 0, 0x811c_9dc5),
        ]);
        let records = parse_index(&data).expect("parse");
        assert_eq!(
            records,
            vec![
                IndexRecord {
                    name: "a.binfab".into(),
                    archive: 0,
                    offset: 0,
                    size: 3,
                    hash: 0x7f59_7252
                },
                IndexRecord {
                    name: "b.txt".into(),
                    archive: 1,
                    offset: 4,
                    size: 0,
                    hash: 0x811c_9dc5
                },
            ]
        );
        assert_eq!(parse_index(&[]), Ok(vec![]));
    }

    #[test]
    fn rejects_malformed_indexes() {
        let good = index_bytes(&[("a.binfab", 0, 0, 3, 7)]);
        // Every proper prefix fails, at or before the cut.
        for cut in 1..good.len() {
            let err = parse_index(&good[..cut]).expect_err("truncated");
            assert!(err.offset <= cut, "cut {cut}: {err}");
        }
        let mut wide = vec![1, b'a', 0, 0, 0];
        wide.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0x10]); // 2^32
        assert_eq!(
            parse_index(&wide),
            Err(IndexError {
                offset: 5,
                kind: IndexErrorKind::Varint {
                    field: "hash",
                    error: VarintError::Overflow32(1 << 32)
                }
            })
        );
        assert_eq!(
            parse_index(&[0, 0, 0, 0, 0]).map_err(|e| e.kind),
            Err(IndexErrorKind::EmptyName)
        );
        assert_eq!(
            parse_index(&[1, b'/', 0, 0, 0, 0]).map_err(|e| e.kind),
            Err(IndexErrorKind::NameCharacters)
        );
        assert_eq!(
            parse_index(&[1, 0xFF, 0, 0, 0, 0]).map_err(|e| e.kind),
            Err(IndexErrorKind::NameNotUtf8)
        );
        assert_eq!(
            parse_index(&[9, b'a']).map_err(|e| e.kind),
            Err(IndexErrorKind::NameLength(9))
        );
    }

    #[test]
    fn install_is_shareable_across_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Install>();
        assert_send_sync::<Error>();
    }

    #[test]
    fn paths_and_names() {
        assert_eq!(
            normalize_path("./Prefabs\\Class/x.binfab"),
            "prefabs/class/x.binfab"
        );
        assert_eq!(normalize_path("//./a"), "a");
        assert_eq!(parse_archive_file_name("archive0.tfa"), Some(0));
        assert_eq!(parse_archive_file_name("archive75.tfa"), Some(75));
        assert_eq!(parse_archive_file_name("archive01.tfa"), None);
        assert_eq!(parse_archive_file_name("archive.tfa"), None);
        assert_eq!(parse_archive_file_name("Archive1.tfa"), None);
        assert_eq!(parse_archive_file_name("archive99999999999.tfa"), None);
    }

    /// A small install: two archive directories (one nested, one mixed-case) and a Logs directory.
    pub(crate) struct Fixture {
        pub(crate) dir: tempfile::TempDir,
        pub(crate) files: Vec<(&'static str, Vec<u8>)>,
    }

    /// Writes an install holding `files` under `root`, packed like the client's archives: one
    /// index per directory, `.blueprint` files in `archive1.tfa` (to exercise several archives per
    /// directory) and the rest in `archive0.tfa`, each file 4-byte aligned.
    pub(crate) fn write_install(root: &Path, files: &[(&str, Vec<u8>)]) {
        write_install_at(root, files, 6);
    }

    /// [`write_install`] with the archives deflated at `level`: 0 gives stored blocks, as most of
    /// the client's directories hold.
    fn write_install_at(root: &Path, files: &[(&str, Vec<u8>)], level: u32) {
        type Members<'a> = Vec<(&'a str, &'a [u8])>;
        let mut layout: BTreeMap<(&str, u32), Members<'_>> = BTreeMap::new();
        for (path, data) in files {
            let (d, name) = path.rsplit_once('/').expect("dir");
            let number = u32::from(name.ends_with(".blueprint"));
            layout.entry((d, number)).or_default().push((name, data));
        }
        let mut indexes: BTreeMap<&str, Vec<u8>> = BTreeMap::new();
        for ((d, number), members) in &layout {
            let mut stream = Vec::new();
            let mut records = Vec::new();
            for (name, data) in members {
                let offset = stream.len() as u32;
                stream.extend_from_slice(data);
                stream.resize(stream.len().next_multiple_of(4), 0);
                records.push((*name, *number, offset, data.len() as u32, trv_hash(data)));
            }
            let path = root.join(d);
            fs::create_dir_all(&path).expect("mkdir");
            fs::write(
                path.join(archive_file_name(*number)),
                sync_flushed(&stream, level),
            )
            .expect("write");
            indexes.entry(d).or_default().extend(index_bytes(&records));
        }
        for (d, index) in indexes {
            fs::write(root.join(d).join(INDEX_FILE_NAME), index).expect("write index");
        }
    }

    pub(crate) fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let files: Vec<(&'static str, Vec<u8>)> = vec![
            (
                "prefabs/class/gunslinger.binfab",
                b"\x08\x05$Gun!\x1e".to_vec(),
            ),
            ("prefabs/class/knight.binfab", vec![0x1E]),
            ("prefabs/class/empty.txt", Vec::new()),
            (
                "prefabs/blocks/x.blueprint",
                (0..300u32).map(|i| i as u8).collect(),
            ),
            ("particles/Common/fx.pkfx", b"Particle".to_vec()),
            // The same file name in another directory.
            ("particles/Common/knight.binfab", b"\x08\x02xy\x1e".to_vec()),
        ];
        write_install(dir.path(), &files);
        // Content-free decoys: a Logs directory with an index-looking file, and an unreferenced archive.
        fs::create_dir_all(dir.path().join("Logs")).expect("mkdir");
        fs::write(dir.path().join("Logs").join(INDEX_FILE_NAME), b"\xff").expect("write");
        fs::write(
            dir.path().join("particles/Common/archive7.tfa"),
            sync_flushed(b"", 1),
        )
        .expect("write");
        Fixture { dir, files }
    }

    #[test]
    fn opens_reads_and_verifies() {
        let fx = fixture();
        let install = Install::open(fx.dir.path()).expect("open");
        let stats = install.stats();
        assert_eq!(stats.index_files, 3);
        assert_eq!(stats.entries, fx.files.len());
        assert_eq!(stats.archives_referenced, 3);
        assert_eq!(stats.archive_files_on_disk, 4);
        assert_eq!(stats.archives_unreferenced, 1);
        assert_eq!(
            install.unreferenced_archives(),
            ["particles/Common/archive7.tfa"]
        );
        assert_eq!(stats.zero_size_entries, 1);
        for (path, data) in &fx.files {
            assert_eq!(
                install.read(path).expect(path).as_ref(),
                data.as_slice(),
                "{path}"
            );
        }
        // Case-insensitive lookup; the stored path keeps the directory's case.
        let fxp = install.entry("PARTICLES/common/FX.pkfx").expect("entry");
        assert_eq!(fxp.path(), "particles/Common/fx.pkfx");
        assert_eq!(
            (fxp.dir(), fxp.name(), fxp.extension()),
            ("particles/Common", "fx.pkfx", Some("pkfx"))
        );
        assert!(matches!(
            install.read("prefabs/class/nope.binfab"),
            Err(Error::NotFound(_))
        ));
        let names: Vec<_> = install
            .entries("prefabs/class/*.binfab")
            .expect("glob")
            .map(Entry::name)
            .collect();
        assert_eq!(names, ["gunslinger.binfab", "knight.binfab"]);
        assert_eq!(install.entries("**/*.pkfx").expect("glob").count(), 1);
        // `*` crosses `/`, as with fnmatch, and matching ignores case.
        assert_eq!(
            install.entries("PREFABS/*.BINFAB").expect("glob").count(),
            2
        );
        assert_eq!(install.entries("*knight*").expect("glob").count(), 2);
        assert_eq!(install.entries_in_dir("Prefabs/Class").count(), 3);
        assert!(install.entries("[").is_err());
        // Lookup by bare file name, in path order.
        let named: Vec<&str> = install
            .entries_named("KNIGHT.binfab")
            .map(Entry::path)
            .collect();
        assert_eq!(
            named,
            [
                "particles/Common/knight.binfab",
                "prefabs/class/knight.binfab"
            ]
        );
        assert_eq!(install.entries_named("x.blueprint").count(), 1);
        assert_eq!(
            install.entries_named("prefabs/blocks/x.blueprint").count(),
            0
        );
        assert_eq!(install.entries_named("").count(), 0);
        assert_eq!(install.entries_named("zzz").count(), 0);
        // Each archive inflated once; later reads are cache hits.
        let stats = install.stats();
        assert_eq!(stats.archives_inflated, 3);
        assert_eq!(stats.cache.archives_held, 3);
        install.read("prefabs/class/knight.binfab").expect("read");
        assert_eq!(install.stats().archives_inflated, 3);
    }

    #[test]
    fn stored_archives_read_in_place_as_inflated() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A file over several stored blocks, and small ones on either side of it.
        let big: Vec<u8> = (0..300_001u32).map(|i| (i * 7 + i / 251) as u8).collect();
        let files = vec![
            ("prefabs/a.binfab", b"\x08\x05$Gun!\x1e".to_vec()),
            ("prefabs/big.binfab", big),
            ("prefabs/c.binfab", vec![0x1E; 70_000]),
            ("prefabs/d.blueprint", Vec::new()),
            ("models/e.gr2", b"granny".to_vec()),
        ];
        write_install_at(dir.path(), &files, 0);
        let install = Install::open(dir.path()).expect("open");
        for (id, archive) in install.archives().iter().enumerate() {
            assert!(matches!(install.layout(id, archive), Layout::Stored(_)));
            // Each entry as the whole inflated archive holds it.
            let inflated = install.inflate_archive(archive).expect("inflate").data;
            for entry in install.archive_entries(archive) {
                let (start, end) = (
                    entry.offset() as usize,
                    (entry.offset() + entry.size()) as usize,
                );
                let read = install.read_entry(entry).expect("read");
                assert_eq!(read.as_ref(), &inflated[start..end], "{}", entry.path());
            }
        }
        for (entry, data) in install.scan(install.iter()) {
            let expected = &files
                .iter()
                .find(|(p, _)| *p == entry.path())
                .expect("known")
                .1;
            assert_eq!(data.expect("data").as_ref(), expected.as_slice());
        }
        assert_eq!(install.stats().cache.archives_held, 0);
        // A cut stored stream is inflated instead, which tells what is wrong.
        let path = dir.path().join("prefabs/archive0.tfa");
        let whole = fs::read(&path).expect("read");
        fs::write(&path, &whole[..whole.len() / 2]).expect("write");
        let cut = Install::open(dir.path()).expect("open");
        let (id, archive) = (cut.archives().iter().enumerate())
            .find(|(_, a)| a.path() == "prefabs/archive0.tfa")
            .expect("archive");
        assert!(matches!(cut.layout(id, archive), Layout::Deflated));
        assert!(matches!(
            cut.read("prefabs/c.binfab"),
            Err(Error::ArchiveTooShort { .. })
        ));
    }

    #[test]
    fn a_path_repeated_but_for_case_finds_the_first_in_path_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = vec![
            ("prefabs/a/x.binfab", b"lower".to_vec()),
            ("Prefabs/A/X.binfab", b"upper".to_vec()),
            ("Prefabs/b.binfab", b"b".to_vec()),
        ];
        write_install(dir.path(), &files);
        let install = Install::open(dir.path()).expect("open");
        assert_eq!(install.duplicate_paths(), ["prefabs/a/x.binfab"]);
        let found = install.entry("PREFABS\\a\\x.BINFAB").expect("entry");
        assert_eq!(found.path(), "Prefabs/A/X.binfab");
        assert_eq!(
            install.read("prefabs/b.binfab").expect("read").as_ref(),
            b"b"
        );
        assert!(install.entry("prefabs/a").is_none());
    }

    #[test]
    fn scan_groups_by_archive() {
        let fx = fixture();
        let install = Install::open_with(
            fx.dir.path(),
            InstallOptions {
                cache_budget_bytes: 0,
                verify_hashes: true,
            },
        )
        .expect("open");
        let mut seen = 0;
        for (entry, data) in install.scan(install.iter()) {
            let expected = &fx
                .files
                .iter()
                .find(|(p, _)| *p == entry.path())
                .expect("known")
                .1;
            assert_eq!(data.expect("data").as_ref(), expected.as_slice());
            seen += 1;
        }
        assert_eq!(seen, fx.files.len());
        assert_eq!(install.stats().archives_inflated, 3);
        assert_eq!(install.stats().cache.archives_held, 0);
        for archive in install.archives() {
            let inflated = install.inflate_archive(archive).expect("inflate");
            assert_eq!(inflated.data.len() as u64, archive.expected_len());
            assert!(!inflated.finished);
            assert_eq!(
                install.archive_entries(archive).count(),
                archive.entry_count()
            );
        }
    }

    #[test]
    fn detects_hash_mismatch_and_missing_archives() {
        let fx = fixture();
        // Rewrite the class index with a wrong hash for knight.binfab.
        let index_path = fx.dir.path().join("prefabs/class").join(INDEX_FILE_NAME);
        let mut records = parse_index(&fs::read(&index_path).expect("read")).expect("parse");
        let knight = records
            .iter_mut()
            .find(|r| r.name == "knight.binfab")
            .expect("knight");
        knight.hash ^= 1;
        let tuples: Vec<_> = records
            .iter()
            .map(|r| (r.name.as_str(), r.archive, r.offset, r.size, r.hash))
            .collect();
        fs::write(&index_path, index_bytes(&tuples)).expect("write");
        let install = Install::open(fx.dir.path()).expect("open");
        assert!(matches!(
            install.read("prefabs/class/knight.binfab"),
            Err(Error::HashMismatch { .. })
        ));
        assert!(install.read("prefabs/class/gunslinger.binfab").is_ok());
        let lax = Install::open_with(
            fx.dir.path(),
            InstallOptions {
                verify_hashes: false,
                ..InstallOptions::default()
            },
        )
        .expect("open");
        assert_eq!(
            lax.read("prefabs/class/knight.binfab")
                .expect("read")
                .as_ref(),
            [0x1E]
        );

        fs::remove_file(fx.dir.path().join("prefabs/blocks/archive1.tfa")).expect("rm");
        assert!(matches!(
            Install::open(fx.dir.path()),
            Err(Error::MissingArchive { archive }) if archive == "prefabs/blocks/archive1.tfa"
        ));
    }

    #[test]
    fn corrupt_archives_fail_their_entries_only() {
        let fx = fixture();
        fs::write(
            fx.dir.path().join("prefabs/class/archive0.tfa"),
            [0x78, 0x01, 0xFF, 0xFF, 0xFF, 0xFF],
        )
        .expect("write");
        let install = Install::open(fx.dir.path()).expect("open");
        assert!(matches!(
            install.read("prefabs/class/knight.binfab"),
            Err(Error::Inflate { .. })
        ));
        assert!(install.read("particles/Common/fx.pkfx").is_ok());
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        for (entry, data) in install.scan(install.iter()) {
            let kind = match data {
                Ok(_) => "ok",
                Err(Error::Inflate { .. }) => "inflate",
                Err(Error::ArchiveUnavailable { .. }) => "unavailable",
                Err(other) => panic!("{}: {other}", entry.path()),
            };
            *kinds.entry(kind).or_default() += 1;
        }
        // The class archive's first entry reports the failure; its other two are skipped.
        assert_eq!(
            kinds,
            BTreeMap::from([("inflate", 1), ("ok", 3), ("unavailable", 2)])
        );
    }

    #[test]
    fn claims_past_the_archive_fail_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let d = dir.path().join("prefabs");
        fs::create_dir_all(&d).expect("mkdir");
        fs::write(d.join("archive0.tfa"), sync_flushed(b"abcd", 6)).expect("write");
        let records = [
            ("a.binfab", 0, 0, 4, trv_hash(b"abcd")),
            ("far.binfab", 0, u32::MAX, u32::MAX, 0),
        ];
        fs::write(d.join(INDEX_FILE_NAME), index_bytes(&records)).expect("write");
        let install = Install::open(dir.path()).expect("open");
        assert_eq!(
            install.archives()[0].required_len(),
            2 * u64::from(u32::MAX)
        );
        // Four inflated bytes against an index claiming about 8 GiB: an error, and the claim is
        // never used to size an allocation.
        for path in ["prefabs/a.binfab", "prefabs/far.binfab"] {
            assert!(
                matches!(
                    install.read(path),
                    Err(Error::ArchiveTooShort { actual: 4, .. })
                ),
                "{path}"
            );
        }
    }

    #[test]
    fn foreign_handles_are_rejected() {
        let fx = fixture();
        let a = Install::open(fx.dir.path()).expect("open");
        let b = Install::open(fx.dir.path()).expect("open");
        let entry = a.entry("prefabs/class/knight.binfab").expect("entry");
        assert!(matches!(b.read_entry(entry), Err(Error::ForeignHandle)));
        assert!(b.archive_of(entry).is_none());
        assert!(matches!(
            b.inflate_archive(&a.archives()[0]),
            Err(Error::ForeignHandle)
        ));
        assert_eq!(b.archive_entries(&a.archives()[0]).count(), 0);
    }
}
