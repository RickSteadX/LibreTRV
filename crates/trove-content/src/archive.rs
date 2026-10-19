// Ported from AallynReed/BetterTroveTools (P4), https://github.com/AallynReed/BetterTroveTools,
// commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb, MIT License, Copyright (c) 2026-Present Aallyn Reed:
// utils/archive_parser.py (TFIndex.get_files_list, TFArchive.content, TroveFile.content) and
// models/trove/prefab_ally.py (read_archive_content, _load_index, find_index_entry). See
// THIRD_PARTY_NOTICES.md. Format restated in docs/research/p4-content-formats.md §1; the directory walk,
// grouped scans and the byte-bounded cache follow spikes/content_census.py (this project's own code).

//! The client's archive tree.
//!
//! An archive is a directory holding one `index.tfi` and one or more `archive<N>.tfa`. The index
//! lists only the files of its own directory, as flat names; subdirectories carry their own index.
//! So an entry's install-relative path is the index directory plus the stored name, for example
//! `prefabs/class/gunslinger.binfab` (doc §1.1). Each `.tfa` is one zlib stream, sync-flushed and
//! never finished, and an entry's offset and size address the inflated stream (doc §1.4).
//!
//! [`Install::open`] walks the install root and parses every index; archives are inflated lazily,
//! as a whole, on the first read of one of their entries, and kept in a byte-bounded LRU. Every read
//! is bounds-checked and, by default, verified against the index hash ([`crate::trove_hash`]).
//!
//! Only `index.tfi` and `archive<N>.tfa` files are opened, read-only. Directories named `Logs` are
//! not entered.

use std::collections::{BTreeMap, HashMap, btree_map, hash_map};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use bytes::Bytes;
use globset::GlobBuilder;
use serde::Serialize;
use thiserror::Error;

use crate::cache::{ByteLru, CacheStats};
use crate::error::Error;
use crate::hash::trove_hash;
use crate::inflate;
use crate::reader::Reader;
use crate::varint::VarintError;

/// File name of an archive directory's index.
pub const INDEX_FILE_NAME: &str = "index.tfi";

/// Default budget of the inflated-archive cache: 512 MiB.
pub const DEFAULT_CACHE_BUDGET: u64 = 512 << 20;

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

// ---------------------------------------------------------------------------------------------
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
    /// Trove checksum of the file bytes.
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

// ---------------------------------------------------------------------------------------------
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

    /// Trove checksum stored in the index.
    pub fn hash(&self) -> u32 {
        self.hash
    }
}

/// One `archive<N>.tfa` referenced by an index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    dir: Box<str>,
    number: u32,
    compressed_len: u64,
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

    /// Size of the `.tfa` file on disk.
    pub fn compressed_len(&self) -> u64 {
        self.compressed_len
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

// ---------------------------------------------------------------------------------------------
// install

/// The archive catalog of one client install, opened read-only.
///
/// `Install` is `Send + Sync`; reads from several threads share the cache. Opening and reading
/// block on file I/O and inflation (milliseconds for a typical 4 MiB archive), so async code should
/// call them from a blocking thread.
pub struct Install {
    root: PathBuf,
    options: InstallOptions,
    archives: Vec<Archive>,
    entries: Vec<Entry>,
    by_path: HashMap<Box<str>, usize>,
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
    archives_inflated: AtomicU64,
    inflated_bytes: AtomicU64,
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
                            let Some(&compressed_len) = dir.archives.get(&record.archive) else {
                                return Err(Error::MissingArchive {
                                    archive: archive_path(&dir.rel, record.archive),
                                });
                            };
                            archives.push(Archive {
                                dir: dir.rel.clone().into_boxed_str(),
                                number: record.archive,
                                compressed_len,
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
        let mut by_path = HashMap::with_capacity(entries.len());
        let mut duplicate_paths = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            archives[entry.archive].entries.push(i);
            match by_path.entry(entry.path.to_ascii_lowercase().into_boxed_str()) {
                hash_map::Entry::Vacant(slot) => {
                    slot.insert(i);
                }
                hash_map::Entry::Occupied(_) => duplicate_paths.push(entry.path.to_string()),
            }
        }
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
        self.by_path
            .get(normalize_path(path).as_str())
            .and_then(|&i| self.entries.get(i))
    }

    /// Entries whose path matches a glob, in path order. Matching ignores case and `*` also
    /// crosses `/` (as with `fnmatch` in `spikes/content_census.py`); `**` works as well.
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
    /// Content refers to blueprints by bare file name (doc §1.1), and names are not unique: in
    /// 103-455, 1,032 of the 72,328 distinct blueprint names occur more than once (up to 9 times),
    /// so the caller chooses among the matches (P4 prefers the path that shares most folders with
    /// the referring prefab). The name index is built on the first call.
    pub fn entries_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Entry> {
        let ids = self.by_name.get_or_init(|| {
            let mut ids: Vec<usize> = (0..self.entries.len()).collect();
            // Ids are in path order, so they order entries of the same name by path.
            ids.sort_by_cached_key(|&i| (self.entries[i].name().to_ascii_lowercase(), i));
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

    /// Reads one entry through the archive cache, bounds-checked and (unless disabled) verified
    /// against its index hash.
    ///
    /// A file of at least half its archive shares the cached buffer; smaller files are copied, so
    /// holding one never pins more than twice its size.
    pub fn read_entry(&self, entry: &Entry) -> Result<Bytes, Error> {
        if !self.owns_entry(entry) {
            return Err(Error::ForeignHandle);
        }
        let archive = self
            .archives
            .get(entry.archive)
            .ok_or(Error::ForeignHandle)?;
        let data = self.cached_archive(entry.archive, archive)?;
        let file = self.extract(&data, entry, archive)?;
        if file.len().saturating_mul(2) >= data.len() {
            Ok(file)
        } else {
            Ok(Bytes::copy_from_slice(&file))
        }
    }

    /// Inflates a whole archive from disk, bypassing the cache.
    ///
    /// Fails if the stream is corrupt, shorter than its index needs, or more than 1 MiB longer than
    /// the index implies; a length that differs from [`Archive::expected_len`] within that slack is
    /// logged as a warning.
    pub fn inflate_archive(&self, archive: &Archive) -> Result<InflatedArchive, Error> {
        if !self.owns_archive(archive) {
            return Err(Error::ForeignHandle);
        }
        let file = self
            .root
            .join(&*archive.dir)
            .join(archive_file_name(archive.number));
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

    /// Reads many entries with one inflation per archive, bypassing the cache: entries are grouped
    /// by archive and read in offset order. Each item is the entry and its bytes (bounds-checked and,
    /// unless disabled, hash-verified). The bytes share the archive buffer, which is freed once the
    /// caller drops them.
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
        let file = data.slice(start..end);
        if self.options.verify_hashes {
            let actual = trove_hash(&file);
            if actual != entry.hash {
                return Err(Error::HashMismatch {
                    path: entry.path.to_string(),
                    expected: entry.hash,
                    actual,
                });
            }
        }
        Ok(file)
    }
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
    /// The archive being read: its id and its data, or `None` after it failed.
    current: Option<(usize, Option<Bytes>)>,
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
            match install.inflate_archive(archive) {
                Ok(inflated) => self.current = Some((entry.archive, Some(inflated.data))),
                Err(err) => {
                    self.current = Some((entry.archive, None));
                    return Some((entry, Err(err)));
                }
            }
        }
        let result = match &self.current {
            Some((_, Some(data))) => install.extract(data, entry, archive),
            _ => Err(Error::ArchiveUnavailable {
                archive: archive.path(),
            }),
        };
        Some((entry, result))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.queue.size_hint()
    }
}

// ---------------------------------------------------------------------------------------------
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
    for (x, y) in a.bytes().zip(b.bytes()) {
        let (x, y) = (x.to_ascii_lowercase(), y.to_ascii_lowercase());
        if x != y {
            return x.cmp(&y);
        }
    }
    a.len().cmp(&b.len())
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
            abs: abs.clone(),
            rel: rel.clone(),
            has_index: false,
            archives: BTreeMap::new(),
        };
        let mut subdirs = Vec::new();
        for item in fs::read_dir(&abs).map_err(Error::io(&abs))? {
            let item = item.map_err(Error::io(&abs))?;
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
            let child_rel = join(&rel, &name);
            stack.push((abs.join(&name), child_rel));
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
                records.push((*name, *number, offset, data.len() as u32, trove_hash(data)));
            }
            let path = root.join(d);
            fs::create_dir_all(&path).expect("mkdir");
            fs::write(
                path.join(archive_file_name(*number)),
                sync_flushed(&stream, 6),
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
            ("a.binfab", 0, 0, 4, trove_hash(b"abcd")),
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
