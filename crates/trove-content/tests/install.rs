//! Checks against the user's own install, skipped when it is absent (CI has none).
//!
//! The install is found through `TROVE_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`, and is
//! only read. Figures pinned to build STABLE-103-455-A-339046 (from docs/research/s6-content-census.md
//! and docs/research/p4-content-formats.md) are asserted only when the manifest names that build, and
//! the gear figures pinned to STABLE-103-457-A-339204 (docs/research/gear-items.md) only on that one;
//! the structural checks (every hash verifies, every blueprint decodes, ...) run on any build.
//!
//! The passes over all archives run on up to 8 threads. Even on one CPU in the dev profile the full
//! hash pass (3,310 archives, 1.9 GB inflated) takes about 3.5 s and the slowest test about 6 s on
//! the development host, so every pass covers the whole install.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bytes::Bytes;
use trove_content::binfab::{self, Binfab, Document, Element, FailureKind, Pointer, Value};
use trove_content::blueprint::{self, BlueprintError};
use trove_content::fingerprint::{self, BuildFingerprint};
use trove_content::tables::{self, LanguageTable};
use trove_content::{Entry, Error, Install, trove_hash};

const PINNED_BUILD: &str = "STABLE-103-455-A-339046";
/// The build of the gear figures.
const GEAR_BUILD: &str = "STABLE-103-457-A-339204";

fn install_root() -> PathBuf {
    match std::env::var_os("TROVE_INSTALL") {
        Some(root) => PathBuf::from(root),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace root")
            .join("Trove/Games/Trove/Live"),
    }
}

/// The opened install shared by all tests, or `None` (after a note on stderr) when it is absent.
fn install() -> Option<&'static Install> {
    static INSTALL: OnceLock<Option<Install>> = OnceLock::new();
    INSTALL
        .get_or_init(|| {
            let root = install_root();
            if !root.join(fingerprint::MANIFEST_FILE_NAME).is_file() {
                eprintln!(
                    "no Trove install at {}: skipping install tests",
                    root.display()
                );
                return None;
            }
            Some(Install::open(&root).expect("open install"))
        })
        .as_ref()
}

/// Whether the install is the build the pinned figures were measured on.
fn pinned(install: &Install) -> bool {
    static PINNED: OnceLock<bool> = OnceLock::new();
    *PINNED.get_or_init(|| {
        let version = fingerprint::read_manifest_version(
            &install.root().join(fingerprint::MANIFEST_FILE_NAME),
        )
        .expect("manifest version");
        if version != PINNED_BUILD {
            eprintln!("install is {version}, not {PINNED_BUILD}: skipping build-pinned figures");
        }
        version == PINNED_BUILD
    })
}

/// Whether the install is the build the gear figures were measured on.
fn gear_pinned(install: &Install) -> bool {
    static PINNED: OnceLock<bool> = OnceLock::new();
    *PINNED.get_or_init(|| {
        let version = fingerprint::read_manifest_version(
            &install.root().join(fingerprint::MANIFEST_FILE_NAME),
        )
        .expect("manifest version");
        if version != GEAR_BUILD {
            eprintln!("install is {version}, not {GEAR_BUILD}: skipping the gear figures");
        }
        version == GEAR_BUILD
    })
}

macro_rules! require_install {
    () => {
        match install() {
            Some(install) => install,
            None => return,
        }
    };
}

fn threads() -> usize {
    std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8)
}

/// Runs `visit` over every selected entry, archives spread round-robin over threads, each archive
/// inflated once. Returns one accumulator per thread.
fn par_scan<T: Default + Send>(
    install: &'static Install,
    select: impl Fn(&Entry) -> bool + Sync,
    visit: impl Fn(&mut T, &Entry, Result<Bytes, Error>) + Sync,
) -> Vec<T> {
    let n = threads();
    let archives = install.archives();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..n)
            .map(|t| {
                let (select, visit) = (&select, &visit);
                scope.spawn(move || {
                    let mut acc = T::default();
                    let entries = archives
                        .iter()
                        .skip(t)
                        .step_by(n)
                        .flat_map(|archive| install.archive_entries(archive))
                        .filter(|entry| select(entry));
                    for (entry, data) in install.scan(entries) {
                        visit(&mut acc, entry, data);
                    }
                    acc
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().expect("worker"))
            .collect()
    })
}

fn is_ext(entry: &Entry, ext: &str) -> bool {
    entry.extension() == Some(ext)
}

#[derive(Default)]
struct Tally(BTreeMap<String, u64>);

impl Tally {
    fn add(&mut self, key: impl Into<String>, n: u64) {
        *self.0.entry(key.into()).or_default() += n;
    }

    fn merge(parts: Vec<Self>) -> Self {
        let mut all = Self::default();
        for part in parts {
            for (k, v) in part.0 {
                all.add(k, v);
            }
        }
        all
    }

    fn get(&self, key: &str) -> u64 {
        self.0.get(key).copied().unwrap_or(0)
    }
}

#[test]
fn catalog_matches_the_census() {
    let install = require_install!();
    let stats = install.stats();
    assert_eq!(
        stats.archives_unreferenced,
        0,
        "{:?}",
        install.unreferenced_archives()
    );
    assert_eq!(stats.duplicate_paths, 0, "{:?}", install.duplicate_paths());
    // Names are flat and relative to their index's directory: an entry's path is that directory
    // plus the stored name, and its archive sits in the same directory (doc §1.1).
    for entry in install.iter() {
        let archive = install.archive_of(entry).expect("archive");
        assert_eq!(entry.dir(), archive.dir(), "{}", entry.path());
        assert!(!entry.name().is_empty() && !entry.name().contains(['/', '\\', '\0']));
        assert_eq!(entry.archive_number(), archive.number());
    }
    // Content names blueprints by bare file name, and names repeat (doc §1.1).
    let mut copies: HashMap<String, usize> = HashMap::new();
    for entry in install.iter().filter(|e| is_ext(e, "blueprint")) {
        let named: Vec<&Entry> = install.entries_named(entry.name()).collect();
        assert!(
            named.iter().any(|&e| std::ptr::eq(e, entry)),
            "{}",
            entry.path()
        );
        assert!(named.is_sorted_by_key(|e| e.path()));
        copies.insert(entry.name().to_ascii_lowercase(), named.len());
    }
    assert!(install.entry("prefabs/class/gunslinger.binfab").is_some());
    if !pinned(install) {
        return;
    }
    assert_eq!(stats.index_files, 2_942);
    assert_eq!(stats.archive_files_on_disk, 3_310);
    assert_eq!(stats.archives_referenced, 3_310);
    assert_eq!(stats.archive_bytes_on_disk, 1_379_524_428);
    assert_eq!(stats.entries, 142_210);
    assert_eq!(stats.entry_bytes, 1_876_260_368);
    assert_eq!(stats.zero_size_entries, 7);
    let mut by_ext: HashMap<String, usize> = HashMap::new();
    for entry in install.iter() {
        *by_ext
            .entry(entry.extension().unwrap_or("(none)").to_ascii_lowercase())
            .or_default() += 1;
    }
    assert_eq!(by_ext.len(), 38);
    assert_eq!(by_ext["blueprint"], 73_988);
    assert_eq!(by_ext["binfab"], 44_625);
    assert_eq!(by_ext["pkfx"], 9_428);
    assert_eq!(copies.len(), 72_328);
    assert_eq!(copies.values().filter(|&&n| n > 1).count(), 1_032);
    assert_eq!(copies.values().max(), Some(&9));
    // Each index lists one directory; 29 index directories have no index above them (doc §1.1).
    let dirs: HashSet<&str> = install.archives().iter().map(|a| a.dir()).collect();
    assert_eq!(dirs.len(), 2_942);
    let roots = dirs
        .iter()
        .filter(|dir| {
            let mut parent = **dir;
            while let Some((up, _)) = parent.rsplit_once('/') {
                if dirs.contains(up) {
                    return false;
                }
                parent = up;
            }
            true
        })
        .count();
    assert_eq!(roots, 29);
    // Up to 76 archives in one directory, numbered contiguously from 0 (doc §1.3).
    let mut per_dir: HashMap<&str, Vec<u32>> = HashMap::new();
    for archive in install.archives() {
        per_dir
            .entry(archive.dir())
            .or_default()
            .push(archive.number());
    }
    for numbers in per_dir.values_mut() {
        numbers.sort_unstable();
        assert!(numbers.iter().enumerate().all(|(i, &n)| n as usize == i));
    }
    assert_eq!(per_dir.values().map(Vec::len).max(), Some(76));
}

#[test]
fn every_hash_verifies() {
    let install = require_install!();
    let archives = install.archives();
    let n = threads();
    let parts: Vec<Tally> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..n)
            .map(|t| {
                scope.spawn(move || {
                    let mut tally = Tally::default();
                    for archive in archives.iter().skip(t).step_by(n) {
                        let inflated = match install.inflate_archive(archive) {
                            Ok(inflated) => inflated,
                            Err(err) => panic!("{}: {err}", archive.path()),
                        };
                        let len = inflated.data.len() as u64;
                        tally.add("archives", 1);
                        tally.add("inflated_bytes", len);
                        tally.add("finished_streams", u64::from(inflated.finished));
                        // Every archive inflates to its last file's end rounded up to 4 (doc §0.4).
                        if len != archive.expected_len() {
                            tally.add("unexpected_length", 1);
                        }
                        let mut covered = 0u64;
                        for entry in install.archive_entries(archive) {
                            let start = entry.offset() as usize;
                            let end = start + entry.size() as usize;
                            covered += u64::from(entry.size());
                            if trove_hash(&inflated.data[start..end]) == entry.hash() {
                                tally.add("hash_ok", 1);
                            } else {
                                tally.add("hash_mismatch", 1);
                            }
                        }
                        tally.add("not_indexed", len - covered);
                    }
                    tally
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().expect("worker"))
            .collect()
    });
    let tally = Tally::merge(parts);
    assert_eq!(tally.get("hash_mismatch"), 0);
    assert_eq!(tally.get("unexpected_length"), 0);
    assert_eq!(
        tally.get("finished_streams"),
        0,
        "the client's archives are never finished"
    );
    if pinned(install) {
        assert_eq!(tally.get("archives"), 3_310);
        assert_eq!(tally.get("hash_ok"), 142_210);
        assert_eq!(tally.get("inflated_bytes"), 1_876_471_560);
        assert_eq!(tally.get("not_indexed"), 211_192);
    }
}

#[test]
fn reads_through_the_cache() {
    let install = require_install!();
    let before = install.stats().cache;
    let gunslinger = install
        .read("prefabs/class/gunslinger.binfab")
        .expect("read");
    // F8: the class prefab starts with field 0 = its display-name key.
    let mut prefix = vec![0x08, 0x17];
    prefix.extend_from_slice(b"$DisplayName_Gunslinger");
    assert!(gunslinger.starts_with(&prefix));
    let again = install
        .read("Prefabs\\Class\\GUNSLINGER.binfab")
        .expect("read");
    assert_eq!(gunslinger, again);
    let after = install.stats().cache;
    assert!(after.hits > before.hits);
    assert!(after.held_bytes <= after.budget_bytes);
    let classes: Vec<&str> = install
        .entries("prefabs/class/*.binfab")
        .expect("glob")
        .map(Entry::name)
        .collect();
    assert_eq!(classes.len(), 20);
    assert!(classes.contains(&"dinotamer_ultimate.binfab"));
    assert!(matches!(
        install.read("prefabs/class/nobody.binfab"),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn fingerprint_names_the_build() {
    let install = require_install!();
    let fp = BuildFingerprint::from_install(install.root()).expect("fingerprint");
    assert!(fp.version_check_string().is_some());
    if pinned(install) {
        assert_eq!(fp.manifest_version, PINNED_BUILD);
        assert_eq!(fp.version_check_string(), Some("STABLE-103-455"));
        assert_eq!(
            fp.exe_sha256.to_string(),
            "01832de75604e77e83713acf8a6489947dd6064d2f190b6bcde1c9fdf7f56027"
        );
    }
}

fn blueprint_failure(err: &BlueprintError) -> &'static str {
    match err {
        BlueprintError::Empty => "empty file",
        BlueprintError::BadMagic => "bad magic",
        BlueprintError::UnsupportedVersion(_) => "unsupported version",
        BlueprintError::Truncated { .. } => "truncated",
        BlueprintError::Varint { .. } => "varint",
        BlueprintError::TrailingBytes { .. } => "trailing bytes",
        BlueprintError::UnknownV4Tail(_) => "unknown v4 tail",
        BlueprintError::Inflate(_) => "inflate",
        BlueprintError::BadPlaceholder => "bad placeholder",
        BlueprintError::NegativeCount(_) => "negative count",
        BlueprintError::BadSize(_) => "bad size",
        BlueprintError::IndexOutOfRange { .. } => "index out of range",
        BlueprintError::IndexNotIncreasing { .. } => "index not increasing",
        BlueprintError::CoordinateOverflow => "coordinate overflow",
    }
}

#[test]
fn all_blueprints_decode() {
    let install = require_install!();
    let parts = par_scan(
        install,
        |entry| is_ext(entry, "blueprint"),
        |tally: &mut Tally, entry, data| {
            let data = data.unwrap_or_else(|err| panic!("{}: {err}", entry.path()));
            tally.add("files", 1);
            match blueprint::decode(&data) {
                Ok(bp) => {
                    tally.add(format!("v{}", bp.version), 1);
                    if bp.is_empty() {
                        tally.add(format!("empty v{}", bp.version), 1);
                    }
                    tally.add("voxels", bp.voxels.len() as u64);
                    if !bp.entities.is_empty() {
                        tally.add("files with entities", 1);
                    }
                    for entity in &bp.entities {
                        tally.add("entities", 1);
                        // Every entity sits on an occupied voxel (doc §2.7).
                        if bp.voxels.iter().any(|v| v.pos == entity.pos) {
                            tally.add("entities on a voxel", 1);
                        }
                        if entity.prefab_path().is_some() {
                            tally.add("entities naming a prefab", 1);
                        } else if entity.data == [0x1E] {
                            tally.add("bare entities", 1);
                        }
                    }
                }
                Err(err) => tally.add(format!("failed: {}", blueprint_failure(&err)), 1),
            }
        },
    );
    let tally = Tally::merge(parts);
    let failures: u64 = tally
        .0
        .iter()
        .filter(|(k, _)| k.starts_with("failed: "))
        .map(|(_, v)| v)
        .sum();
    // The only failures are zero-length index entries, which have no header to decode.
    assert_eq!(failures, tally.get("failed: empty file"), "{:?}", tally.0);
    assert_eq!(tally.get("entities on a voxel"), tally.get("entities"));
    // Every record names a prefab unless it is bare (doc §2.7).
    assert_eq!(
        tally.get("entities naming a prefab") + tally.get("bare entities"),
        tally.get("entities")
    );
    if pinned(install) {
        assert_eq!(tally.get("files"), 73_988);
        assert_eq!(tally.get("failed: empty file"), 4);
        assert_eq!(
            (tally.get("v3"), tally.get("v4"), tally.get("v5")),
            (1_484, 608, 71_892)
        );
        assert_eq!(
            (
                tally.get("empty v3"),
                tally.get("empty v4"),
                tally.get("empty v5")
            ),
            (6, 1, 6_114)
        );
        assert_eq!(tally.get("files with entities"), 173);
        assert_eq!(tally.get("entities"), 4_885);
        // 4,396 in field 6, 204 in field 0 and 10 in field 2; 275 bare.
        assert_eq!(tally.get("entities naming a prefab"), 4_610);
        assert_eq!(tally.get("bare entities"), 275);
        assert_eq!(tally.get("voxels"), 49_748_273);
    }
}

fn failure_label(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::CompositeKind(_) => "composite kind",
        FailureKind::IndexToken { .. } => "index token",
        FailureKind::Terminator(0x1E) => "terminator 1e",
        FailureKind::Terminator(_) => "terminator other",
        FailureKind::MapKey(_) => "map key",
        FailureKind::EntryToken(_) => "entry token",
        FailureKind::WireType(_) => "wire type",
        FailureKind::Truncated => "truncated",
        FailureKind::LengthPastEnd(_) => "length past end",
        FailureKind::NonMinimalVarint => "non-minimal varint",
        _ => "other",
    }
}

/// Counts the composites of a parsed tree by kind: kind 5 by payload, kinds 6 and 7 with their
/// entries, and the multi-section elements.
fn tally_composites(tally: &mut Tally, value: &Value<'_>) {
    let children: Vec<&Value<'_>> = match value {
        Value::FixedArray { items, .. } | Value::Vector { items, .. } => items.iter().collect(),
        Value::Tagged { object, .. } | Value::Object(object) => {
            object.fields.iter().map(|f| &f.value).collect()
        }
        Value::Sections(sections) => {
            tally.add("multi-section elements", 1);
            sections
                .iter()
                .flat_map(|s| s.fields.iter().map(|f| &f.value))
                .collect()
        }
        Value::Map { entries, .. } => entries.iter().map(|(_, v)| v).collect(),
        Value::Pointer(Pointer::Null) => {
            tally.add("kind 5 null", 1);
            vec![]
        }
        Value::Pointer(Pointer::Entity(_)) => {
            tally.add("kind 5 entity", 1);
            vec![]
        }
        Value::Pointer(Pointer::Other(_)) => {
            tally.add("kind 5 other", 1);
            vec![]
        }
        Value::IntMap {
            entries,
            element,
            header_extra,
        } => {
            tally.add("kind 6", 1);
            tally.add("kind 6 entries", entries.len() as u64);
            tally.add(
                "kind 6 other header",
                u64::from(*element != Element::Composite(2) || *header_extra != [0, 0]),
            );
            entries.iter().map(|(_, v)| v).collect()
        }
        Value::StringMap {
            entries,
            element,
            header_extra,
        } => {
            tally.add("kind 7", 1);
            tally.add("kind 7 entries", entries.len() as u64);
            tally.add(
                "kind 7 other header",
                u64::from(*element != Element::Composite(2) || *header_extra != [0, 0]),
            );
            entries.iter().map(|(_, v)| v).collect()
        }
        _ => vec![],
    };
    for child in children {
        tally_composites(tally, child);
    }
}

/// Tallies one parse of `data`: complete or why not, written back identically, and its composites.
fn tally_document(tally: &mut Tally, what: &str, doc: &Document<'_>, data: &[u8]) {
    tally.add(what, 1);
    match doc.failure {
        None => {
            tally.add(format!("{what} complete"), 1);
            tally.add(
                format!("{what} identical"),
                u64::from(binfab::encode_document(doc) == data),
            );
            for section in &doc.sections {
                for field in &section.fields {
                    tally_composites(tally, &field.value);
                }
            }
        }
        Some(failure) => tally.add(format!("{what} {}", failure_label(failure.kind)), 1),
    }
}

#[test]
fn binfab_grammar_coverage() {
    let install = require_install!();
    let parts = par_scan(
        install,
        |entry| is_ext(entry, "binfab"),
        |tally: &mut Tally, entry, data| {
            let data = data.unwrap_or_else(|err| panic!("{}: {err}", entry.path()));
            match binfab::parse(&data) {
                Binfab::Sections(doc) => {
                    tally_document(tally, "headerless", &doc, &data);
                    if !doc.is_complete() && entry.path().starts_with("prefabs/blocks/") {
                        tally.add("failing headerless block tables", 1);
                    }
                    for (group, prefix) in
                        [("class", "prefabs/class/"), ("languages", "languages/")]
                    {
                        if entry.path().starts_with(prefix) {
                            tally.add(group, 1);
                            tally.add(format!("{group} complete"), u64::from(doc.is_complete()));
                        }
                    }
                }
                Binfab::Entity {
                    components,
                    framing_failure,
                    ..
                } => {
                    tally.add("entity", 1);
                    tally.add("entity framed", u64::from(framing_failure.is_none()));
                    let reassembled = binfab::parse_entity(&data)
                        .is_ok_and(|entity| binfab::assemble_entity(&entity) == data[..]);
                    tally.add("entity reassembled", u64::from(reassembled));
                    for component in components {
                        tally.add(format!("type {:#x}", component.kind), 1);
                        let doc = component.parse();
                        if !doc.is_complete() {
                            tally.add(format!("failing type {:#x}", component.kind), 1);
                        }
                        tally_document(tally, "body", &doc, component.body());
                    }
                }
            }
        },
    );
    let tally = Tally::merge(parts);
    eprintln!(
        "binfab round trip: component bodies {} parsed fully, {} re-encoded identically, of {}; \
         header-less files {} parsed fully, {} re-encoded identically, of {}; \
         entity prefabs {} reassembled identically, of {}",
        tally.get("body complete"),
        tally.get("body identical"),
        tally.get("body"),
        tally.get("headerless complete"),
        tally.get("headerless identical"),
        tally.get("headerless"),
        tally.get("entity reassembled"),
        tally.get("entity"),
    );
    eprintln!(
        "binfab composites: {:?}; failures: {:?}",
        tally
            .0
            .iter()
            .filter(|(k, _)| k.starts_with("kind ") || k.starts_with("multi"))
            .collect::<Vec<_>>(),
        tally
            .0
            .iter()
            .filter(|(k, _)| (k.starts_with("body ")
                || k.starts_with("headerless ")
                || k.starts_with("failing "))
                && !k.ends_with(" complete")
                && !k.ends_with(" identical"))
            .collect::<Vec<_>>()
    );
    // The component framing is exact wherever the header is present, and gives the file back.
    assert_eq!(tally.get("entity framed"), tally.get("entity"));
    assert_eq!(tally.get("entity reassembled"), tally.get("entity"));
    // Whatever parses completely is written back byte for byte.
    assert_eq!(tally.get("body identical"), tally.get("body complete"));
    assert_eq!(
        tally.get("headerless identical"),
        tally.get("headerless complete")
    );
    // Class and language files parse to the last byte (doc §4.5).
    assert_eq!(tally.get("class complete"), tally.get("class"));
    assert_eq!(tally.get("languages complete"), tally.get("languages"));
    if pinned(install) {
        // Coverage figures of doc §4.4-§4.5.
        assert_eq!(
            (tally.get("entity"), tally.get("headerless")),
            (34_824, 9_801)
        );
        assert_eq!(tally.get("body"), 272_018);
        assert_eq!(
            tally.0.keys().filter(|k| k.starts_with("type ")).count(),
            315
        );
        assert_eq!(tally.get("type 0x62"), 18_784);
        assert_eq!(tally.get("body complete"), 272_015);
        assert_eq!(tally.get("headerless complete"), 9_793);
        assert_eq!((tally.get("class"), tally.get("languages")), (20, 2_033));
        // Every body that stops is an effect spawner, 0x140. An object element's later section can
        // start with field 0 as a string, `08`, the byte of the vector terminator; an empty one now
        // reads (`element_ends`), and these 3 hold a longer one.
        assert_eq!(tally.get("failing type 0x140"), 3);
        assert_eq!(
            [
                tally.get("body length past end"),
                tally.get("body wire type"),
                tally.get("body map key"),
            ],
            [0, 3, 0]
        );
        // The 8 header-less files that stop are block tables under prefabs/blocks/.
        assert_eq!(tally.get("failing headerless block tables"), 8);
        assert_eq!(
            [
                tally.get("headerless wire type"),
                tally.get("headerless index token")
            ],
            [7, 1]
        );
        // What the composites of the complete parses are: no kind-5 pointer of a content file
        // points anywhere, no kind-6 map has an entry, and no varint is longer than it must be.
        assert_eq!(
            [
                tally.get("kind 5 null"),
                tally.get("kind 5 entity"),
                tally.get("kind 5 other"),
            ],
            [49_152, 0, 0]
        );
        assert_eq!(
            [tally.get("kind 6"), tally.get("kind 6 entries")],
            [10_585, 0]
        );
        assert_eq!(
            [tally.get("kind 7"), tally.get("kind 7 entries")],
            [8_770, 3_778]
        );
        // Every kind-6 and kind-7 map holds objects, with `X` and `X2` both 0.
        assert_eq!(
            tally.get("kind 6 other header") + tally.get("kind 7 other header"),
            0
        );
        assert_eq!(tally.get("multi-section elements"), 21_007);
        assert_eq!(
            tally.get("body non-minimal varint") + tally.get("headerless non-minimal varint"),
            0
        );
    }
}

/// The delta reader reads every whole body of the install as the full reader does, so that an
/// update's whole components read right: no header varint of theirs looks like the first token
/// of a delta.
#[test]
fn the_delta_reader_reads_whole_bodies_alike() {
    let install = require_install!();
    let parts = par_scan(
        install,
        |entry| is_ext(entry, "binfab"),
        |tally: &mut Tally, entry, data| {
            let data = data.unwrap_or_else(|err| panic!("{}: {err}", entry.path()));
            let mut check = |what: &str, body: &[u8]| {
                let full = binfab::parse_sections(body);
                if full.is_complete() {
                    tally.add(what, 1);
                    if binfab::parse_sections_delta(body) != full {
                        tally.add(format!("{what} read otherwise"), 1);
                    }
                }
            };
            match binfab::parse(&data) {
                Binfab::Sections(_) => check("header-less files", &data),
                Binfab::Entity { components, .. } => {
                    for component in components {
                        check("component bodies", component.body());
                    }
                }
            }
        },
    );
    let tally = Tally::merge(parts);
    eprintln!(
        "delta reader: {} of {} complete component bodies and {} of {} complete header-less files \
         read otherwise",
        tally.get("component bodies read otherwise"),
        tally.get("component bodies"),
        tally.get("header-less files read otherwise"),
        tally.get("header-less files"),
    );
    assert!(tally.get("component bodies") > 0);
    assert_eq!(tally.get("component bodies read otherwise"), 0);
    assert_eq!(tally.get("header-less files read otherwise"), 0);
}

#[derive(Default)]
struct Harvest {
    tally: Tally,
    files_per_string: HashMap<String, u64>,
}

#[test]
fn binfab_string_harvest_matches_the_census() {
    let install = require_install!();
    let parts = par_scan(
        install,
        |entry| is_ext(entry, "binfab"),
        |acc: &mut Harvest, entry, data| {
            let data = data.unwrap_or_else(|err| panic!("{}: {err}", entry.path()));
            let start = binfab::entity_header(&data).map_or(0, |h| h.content_start);
            acc.tally
                .add(format!("walk {}", binfab::flat_walk(&data, start).stop), 1);
            let strings = binfab::harvest_strings(&data, 3);
            acc.tally.add("strings", strings.len() as u64);
            for s in &strings {
                let key = match s.key {
                    Some(key) => format!("key nibble {}", key.wire),
                    None => "loose".to_owned(),
                };
                acc.tally.add(key, 1);
            }
            let distinct: HashSet<&str> = strings.iter().map(|s| s.text.as_ref()).collect();
            for text in distinct {
                *acc.files_per_string.entry(text.to_owned()).or_default() += 1;
            }
        },
    );
    let mut tally = Tally::default();
    let mut files_per_string: HashMap<String, u64> = HashMap::new();
    for part in parts {
        for (k, v) in part.tally.0 {
            tally.add(k, v);
        }
        for (s, n) in part.files_per_string {
            *files_per_string.entry(s).or_default() += n;
        }
    }
    if pinned(install) {
        // docs/research/s6-content-census.md §2.
        assert_eq!(tally.get("strings"), 1_284_949);
        assert_eq!(files_per_string.len(), 473_162);
        assert_eq!(
            [
                tally.get("key nibble 8"),
                tally.get("key nibble 4"),
                tally.get("key nibble 1"),
                tally.get("loose")
            ],
            [1_154_989, 82_612, 4_960, 42_388]
        );
        assert_eq!(files_per_string.get("AP_head"), Some(&3_231));
        assert_eq!(tally.get("walk end"), 1_250);
        assert_eq!(
            tally.get("walk wire type 0xb outside the documented grammar"),
            15_370
        );
        assert_eq!(tally.get("walk field value runs past the end"), 2_385);
        assert_eq!(tally.get("walk uleb128 longer than 10 bytes"), 26);
    }
}

/// docs/research/s6-content-census.md §4: file, display key, bytes, harvested strings (min 3).
const CLASSES: [(&str, Option<&str>, u32, usize); 20] = [
    ("adventurer", Some("$DisplayName_Boomeranger"), 14_706, 247),
    ("bard", Some("$DisplayName_Bard"), 14_077, 241),
    (
        "candybarbarian",
        Some("$DisplayName_CandyBarbarian"),
        14_201,
        235,
    ),
    (
        "chloromancer",
        Some("$DisplayName_Chloromancer"),
        14_081,
        234,
    ),
    (
        "crimefighter",
        Some("$DisplayName_CrimeFighter"),
        14_260,
        239,
    ),
    ("dinotamer", Some("$DisplayName_DinoTamer"), 14_091, 233),
    ("dinotamer_ultimate", None, 264, 1),
    ("dracolyte", Some("$DisplayName_Dracolyte"), 14_158, 236),
    (
        "dracolyte_ultimate",
        Some("$DisplayName_DracolyteUltimate"),
        5_348,
        29,
    ),
    (
        "faetrickster",
        Some("$DisplayName_FaeTrickster"),
        14_518,
        237,
    ),
    ("gunslinger", Some("$DisplayName_Gunslinger"), 14_245, 237),
    ("icemage", Some("$DisplayName_IceSage"), 13_931, 233),
    ("knight", Some("$DisplayName_Knight"), 13_861, 233),
    ("lunarlancer", Some("$DisplayName_LunarLancer"), 13_892, 236),
    ("neonninja", Some("$DisplayName_NeonNinja"), 14_110, 236),
    ("piratelord", Some("$DisplayName_Pirate"), 14_080, 234),
    (
        "shadowhunter",
        Some("$DisplayName_ShadowHunter"),
        14_489,
        240,
    ),
    ("solarion", Some("$DisplayName_Solarion"), 14_130, 235),
    ("spirittank", Some("$DisplayName_Revenant"), 14_113, 233),
    ("tombraiser", Some("$DisplayName_TombRaiser"), 14_178, 236),
];

fn english() -> &'static LanguageTable {
    static ENGLISH: OnceLock<LanguageTable> = OnceLock::new();
    ENGLISH.get_or_init(|| LanguageTable::load(install().expect("install"), "en").expect("english"))
}

#[test]
fn english_table_resolves_display_names() {
    let install = require_install!();
    let english = english();
    assert!(
        english.incomplete().is_empty(),
        "{:?}",
        english.incomplete()
    );
    assert_eq!(english.get("$DisplayName_Gunslinger"), Some("Gunslinger"));
    if pinned(install) {
        assert_eq!(english.files(), 326);
    }
}

#[test]
fn class_table() {
    let install = require_install!();
    let classes = tables::load_classes(install, english()).expect("classes");
    // Every class prefab names its display key, except one variant; every key resolves.
    for class in &classes {
        assert_eq!(class.is_variant, class.id.ends_with("_ultimate"));
        if let Some(key) = &class.display_key {
            assert!(key.starts_with("$DisplayName_"), "{key}");
            assert!(
                class
                    .display_name
                    .as_deref()
                    .is_some_and(|name| !name.is_empty()),
                "{key}"
            );
        }
    }
    let gunslinger = classes
        .iter()
        .find(|c| c.id == "gunslinger")
        .expect("gunslinger");
    assert_eq!(gunslinger.display_name.as_deref(), Some("Gunslinger"));
    if !pinned(install) {
        return;
    }
    let found: Vec<(&str, Option<&str>)> = classes
        .iter()
        .map(|c| (c.id.as_str(), c.display_key.as_deref()))
        .collect();
    let expected: Vec<(&str, Option<&str>)> =
        CLASSES.iter().map(|&(id, key, _, _)| (id, key)).collect();
    assert_eq!(found, expected);
    assert_eq!(classes.iter().filter(|c| c.is_variant).count(), 2);
    // The harvest reproduces the census's per-file string counts.
    for (id, _, bytes, strings) in CLASSES {
        let path = format!("{}/{id}.binfab", tables::CLASS_DIR);
        let data = install.read(&path).expect("class");
        assert_eq!(data.len(), bytes as usize, "{path}");
        assert_eq!(binfab::harvest_strings(&data, 3).len(), strings, "{path}");
    }
    let generic = install
        .read("prefabs/class/dinotamer_ultimate.binfab")
        .expect("variant");
    let first = binfab::harvest_strings(&generic, 3);
    assert_eq!(
        first.first().map(|s| s.text.as_ref()),
        Some("Set_sw_class_generic")
    );
}

#[test]
fn block_palette() {
    let install = require_install!();
    let palette = tables::load_block_palette(install).expect("palette");
    assert!(!palette.is_empty());
    for (i, entry) in palette.entries.iter().enumerate() {
        assert_eq!(entry.index as usize, i);
        assert!(entry.path.starts_with("placeable/"), "{}", entry.path);
        assert!(palette.indices_of(&entry.path).any(|i| i == entry.index));
        let (Some(block_type), Some(flags), Some(value)) =
            (entry.block_type, entry.flags, entry.value)
        else {
            panic!("entry {i} lacks fields 0 to 2");
        };
        assert_eq!(
            palette
                .by_material(block_type, flags, value)
                .map(|e| e.index),
            Some(entry.index)
        );
    }
    if !pinned(install) {
        return;
    }
    assert_eq!(palette.len(), 329);
    let paths: HashSet<&str> = palette.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths.len(), 302);
    let mut categories: HashMap<&str, usize> = HashMap::new();
    for entry in &palette.entries {
        let category = match entry.path.split('/').collect::<Vec<_>>()[..] {
            ["placeable", "block", category, ..] => category,
            ["placeable", "sign", "player", ..] => "player signs",
            _ => "outside placeable/block",
        };
        *categories.entry(category).or_default() += 1;
    }
    assert_eq!(categories.get("outside placeable/block"), Some(&6));
    // docs/research/s6-content-census.md §5.1; "other" is the 12 entries in smaller categories,
    // among them the 6 `placeable/mechanical/` prefabs.
    let named = [
        ("color", 70),
        ("gameplay", 68),
        ("textured", 54),
        ("glass", 36),
        ("metal", 34),
        ("glow", 25),
        ("music", 15),
        ("player signs", 8),
        ("particles", 7),
    ];
    for (category, count) in named {
        assert_eq!(categories.get(category), Some(&count), "{category}");
    }
    let other: usize = categories
        .iter()
        .filter(|(c, _)| !named.iter().any(|(n, _)| n == *c))
        .map(|(_, n)| n)
        .sum();
    assert_eq!(other, 12);
    // The inferred material reading (see tables::palette).
    for entry in &palette.entries {
        match entry
            .path
            .strip_prefix("placeable/block/")
            .and_then(|p| p.split('/').next())
        {
            Some("color") => assert_eq!((entry.block_type, entry.flags), (Some(24), Some(0))),
            Some("glass") => assert_eq!((entry.block_type, entry.flags), (Some(18), Some(3))),
            Some("glow") => assert_eq!(entry.block_type, Some(55)),
            _ => {}
        }
    }
}

#[test]
fn placeable_items_carry_the_palettes_materials() {
    let install = require_install!();
    let palette = tables::load_block_palette(install).expect("palette");
    let items = tables::load_placeable_items(install).expect("placeable items");
    assert!(!items.is_empty());
    // Every palette entry has an item prefab with a material; where the palette lists its path
    // once, the item's material is the entry's (a flags of 0 the prefab leaves out reads as 0).
    let mut equal = 0;
    for entry in &palette.entries {
        let item = items
            .get(&entry.path)
            .unwrap_or_else(|| panic!("no item for {}", entry.path));
        let material = item.material;
        let same = (
            Some(material.block_type),
            Some(material.flags),
            Some(material.value),
        ) == (entry.block_type, entry.flags, entry.value);
        equal += usize::from(same);
        if palette.indices_of(&entry.path).count() == 1 {
            assert!(same, "{}", entry.path);
        }
    }
    for pair in items.items.windows(2) {
        assert!(
            pair[0].path.to_ascii_lowercase() < pair[1].path.to_ascii_lowercase(),
            "sorted and unique"
        );
    }
    if !pinned(install) {
        return;
    }
    // docs/research/s9-map-columns.md section 12.
    assert_eq!(items.len(), 5_704);
    assert_eq!(equal, 302);
    // 4,408 objects, and 4 palette entries of anchor types (the water source and the monorails).
    let anchors = items
        .items
        .iter()
        .filter(|i| i.material.is_anchor())
        .count();
    assert_eq!(anchors, 4_412);
    // docs/research/s9-map-columns.md section 14: what an anchor item's material names.
    let mut itself = 0;
    let mut other = 0;
    let mut none = 0;
    for item in items.items.iter().filter(|i| i.material.is_anchor()) {
        match item.places.as_deref() {
            None => none += 1,
            Some(places) if places.eq_ignore_ascii_case(&item.path) => itself += 1,
            Some(_) => other += 1,
        }
    }
    assert_eq!((itself, other, none), (3_048, 1_092, 272));
    // Items of other block types whose material names a prefab too: 879, 45 of them under
    // `placeable/block/` (types 60, 89, 107, 160 and 175), the rest elsewhere (types 11 (465),
    // 177 (151), 61 (83), 7 (76) and 7 more).
    let (under_block, elsewhere) = items
        .items
        .iter()
        .filter(|i| !i.material.is_anchor() && i.places.is_some())
        .fold((0, 0), |(under, elsewhere), i| {
            if i.path.starts_with("placeable/block/") {
                (under + 1, elsewhere)
            } else {
                (under, elsewhere + 1)
            }
        });
    assert_eq!((under_block, elsewhere), (45, 834));
}

/// Every full class prefab gives a look whose skins exist and hang their parts on the class's
/// skeleton; the starter items name prefabs the install has (docs/research/protocol-map/content-files.md
/// section 2). The chloromancer's level skins dress its gatling plant, whose prefab hangs no parts.
#[test]
fn every_class_has_a_look_and_its_skins() {
    let Some(install) = install() else { return };
    let mut classes = 0;
    let mut gatlings = 0;
    for entry in install
        .entries_in_dir(tables::CLASS_DIR)
        .filter(|e| is_ext(e, "binfab") && !e.name().contains("_ultimate"))
    {
        let data = install.read_entry(entry).expect("read");
        let look = tables::class_look(&data).unwrap_or_else(|| panic!("{}: no look", entry.name()));
        assert!(look.skeleton.ends_with(".skeleton.gr2"), "{}", entry.name());
        assert!(look.animation_set.ends_with(".gsf"), "{}", entry.name());
        assert!(!look.skins.is_empty(), "{}: no skin", entry.name());
        for name in look.skins.values() {
            let path = format!("{}/{name}.binfab", tables::SKIN_DIR);
            let data = install
                .read(&path)
                .unwrap_or_else(|e| panic!("{path}: {e}"));
            let skin = tables::skin(&data).unwrap_or_else(|| panic!("{path}: no skin"));
            assert_eq!(skin.skeleton, look.skeleton, "{path}");
            assert!(!skin.parts.is_empty(), "{path}: no parts");
            assert!(
                skin.parts.iter().all(|p| p.attach_point.starts_with("AP_")),
                "{path}"
            );
            if let Some(parts) = skin.creature_parts("chloromancer_flower_gatling.skeleton.gr2") {
                assert_eq!(parts.len(), 4, "{path}");
                gatlings += 1;
            }
        }
        for item in &look.starter_items {
            let stem = item.strip_suffix(".prefab").unwrap_or(item);
            let path = format!("prefabs/{stem}.binfab");
            assert!(install.entry(&path).is_some(), "{}: {path}", entry.name());
        }
        classes += 1;
    }
    assert_eq!(classes, 18);
    assert!(gatlings > 0);
}

/// The item catalog reads every prefab with the identity component, and each names its own prefab
/// (docs/research/gear-items.md section 2.1; docs/research/s7-action-content.md section 4.1).
#[test]
fn the_item_catalog_reads_every_item_prefab() {
    let install = require_install!();
    let catalog = tables::ItemCatalog::load(install).expect("catalog");
    assert!(!catalog.is_empty());
    for pair in catalog.items.windows(2) {
        assert!(
            pair[0].path.to_ascii_lowercase() < pair[1].path.to_ascii_lowercase(),
            "sorted and unique"
        );
    }
    for item in &catalog.items {
        assert!(item.has(tables::IDENTITY_COMPONENT), "{}", item.path);
        // Blocks and currencies stack, gems do not (0x62 field 8).
        match item.category.as_str() {
            "Blocks" | "Currency" => assert!(item.stackable, "{}", item.path),
            "Gems" => assert!(!item.stackable, "{}", item.path),
            _ => {}
        }
        let prefab = format!("prefabs/{}.binfab", item.path);
        assert!(install.entry(&prefab).is_some(), "{prefab}");
        if let Some(equip) = &item.equip {
            assert!(
                tables::slot_type::name(equip.slot_type).is_some(),
                "{}: slot type {}",
                item.path,
                equip.slot_type
            );
        }
    }
    if !gear_pinned(install) {
        return;
    }
    assert_eq!(catalog.len(), 18_784);
    assert_eq!(catalog.items.iter().filter(|i| i.stackable).count(), 11_544);
    let kinds = catalog
        .items
        .iter()
        .fold(BTreeMap::new(), |mut kinds, item| {
            *kinds.entry(item.kind).or_insert(0) += 1;
            kinds
        });
    assert_eq!(kinds, BTreeMap::from([(0x36, 17_402), (0x4e, 1_382)]));
    let equipment: Vec<_> = catalog.under("equipment/").collect();
    assert_eq!(equipment.len(), 826);
    let with = |component| equipment.iter().filter(|i| i.has(component)).count();
    assert_eq!((with(0x100), with(0x1ba)), (236, 234));
    assert_eq!(equipment.iter().filter(|i| i.gear.is_some()).count(), 236);
    // One equipment prefab writes item type 0, which the exe's table does not name.
    let unnamed: Vec<_> = catalog
        .items
        .iter()
        .filter(|i| tables::item_type::name(i.item_type).is_none())
        .collect();
    assert_eq!(unnamed.len(), 1);
    assert_eq!(unnamed[0].item_type, 0);
    // The 508 gems are of item type Gem, and the 545 banners equip as PVPBanner.
    let gems: Vec<_> = catalog.items.iter().filter(|i| i.gem.is_some()).collect();
    assert_eq!(gems.len(), 508);
    assert!(gems.iter().all(|g| g.item_type == tables::item_type::GEM));
    // Every gem prefab leaves its level unset (0x2D2 field 4, −1), and the gem tiers of the upgrade
    // table are the 27 the prefabs carry (gear-items.md section 5.2).
    assert!(
        gems.iter()
            .all(|g| g.gem.as_ref().is_some_and(|gem| gem.level == -1))
    );
    let tiers = tables::GemTiers::load(install).expect("gem tiers");
    let carried: BTreeMap<i64, ()> = gems
        .iter()
        .filter_map(|g| g.gem.as_ref())
        .map(|gem| (gem.tier, ()))
        .collect();
    assert!(carried.keys().eq(tiers.tiers.keys()));
    assert_eq!(tiers.len(), 27);
    assert_eq!(
        [3, 12, 110, 150].map(|tier| tiers.highest_level(tier)),
        [Some(8), Some(35), Some(25), Some(25)]
    );
    // Every tier but 150 rolls three stats and lists health regeneration among them, 150 two
    // stats of two; every stat a gem may roll with a weight has a range at the gem's tier
    // (gear-items.md section 5.2).
    for (tier, record) in &tiers.tiers {
        let prismatic = *tier == 150;
        assert_eq!(record.stat_count, if prismatic { 2 } else { 3 }, "{tier}");
        assert_eq!(record.range(4, 1).is_none(), prismatic, "{tier}");
        assert!(record.ranges.iter().all(|range| range.low <= range.high));
    }
    for gem in gems.iter().filter_map(|g| g.gem.as_ref()) {
        let record = tiers.get(gem.tier).expect("its tier");
        assert!(!gem.pool.is_empty());
        assert!(
            gem.pool
                .iter()
                .filter(|entry| entry.weight > 0.0)
                .all(|entry| record.range(entry.stat, entry.op).is_some()),
            "tier {}",
            gem.tier
        );
    }
    // The roll definitions add, but for one test hat's percent of health, its third roll, as
    // the official pieces' second group has it (gear-items.md section 2.5).
    let percents: Vec<(&str, i64)> = equipment
        .iter()
        .filter_map(|i| Some((i.path.as_str(), i.gear.as_ref()?)))
        .flat_map(|(path, gear)| gear.rolls.iter().map(move |roll| (path, roll)))
        .filter(|(_, roll)| roll.op != 1)
        .map(|(path, roll)| (path, roll.stat))
        .collect();
    assert_eq!(percents, [("equipment/pts/hat_radiant", 2)]);
    let banners = catalog
        .items
        .iter()
        .filter(|i| i.item_type == tables::item_type::PVP_BANNER)
        .count();
    assert_eq!(banners, 545);
    assert!(
        catalog
            .items
            .iter()
            .filter(|i| i.item_type == tables::item_type::PVP_BANNER)
            .all(|i| i.equip.as_ref().map(|e| e.slot_type) == Some(tables::slot_type::PVP_BANNER))
    );
    // The 299 lockboxes (0x1E2; lootbox design section 3): a Chaos Chest opens free over every
    // tier or by karma at Rare, the Cookiephant chest also for a Golden Key.
    use tables::lockbox_rule::{FREE, KARMA, KEY};
    let boxes = catalog.items.iter().filter(|i| i.lockbox.is_some());
    assert_eq!(boxes.count(), 299);
    let lockbox = |path| catalog.get(path).and_then(|i| i.lockbox.clone()).unwrap();
    let rule = |r: &tables::UnlockRule| (r.kind, r.tiers, r.costs.len(), r.step);
    let chest = lockbox("item/lootbox/chaoschest_notrade");
    let rules: Vec<_> = chest.rules.iter().map(rule).collect();
    assert_eq!(rules, [(FREE, (0, 2), 0, 0), (KARMA, (2, 2), 0, 1)]);
    assert_eq!(chest.tiers[2], "chaoschest_rareitems");
    let key = &lockbox("item/lootbox/adventure/cookiephant").rules[1];
    assert_eq!(rule(key), (KEY, (2, 2), 1, 0));
    assert_eq!(key.costs[0].prefab, "item/crafting/goldenkey_notrade");
}

/// Every ally names an NPC prefab the install has; the dragons' collection bonus carries the Dragon
/// key (docs/research/gear-items.md sections 6.2 and 6.3).
#[test]
fn allies_name_their_npcs_and_dragons_their_bonus() {
    let install = require_install!();
    let catalog = tables::ItemCatalog::load(install).expect("catalog");
    let allies: Vec<_> = catalog
        .under("collections/pet/")
        .filter(|i| i.ally_npc.is_some())
        .collect();
    for ally in &allies {
        let npc = ally.ally_npc.as_deref().unwrap_or_default();
        assert!(
            install.entry(&format!("prefabs/{npc}.binfab")).is_some(),
            "{}: {npc}",
            ally.path
        );
        let equip = ally.equip.as_ref().expect("an ally equips");
        assert_eq!(equip.slot_type, tables::slot_type::PET, "{}", ally.path);
    }
    let bonuses: Vec<_> = catalog
        .items
        .iter()
        .filter_map(|i| Some((i, i.collection_bonus.as_ref()?)))
        .collect();
    for (item, bonus) in &bonuses {
        if bonus.power_rank_key != 0 {
            assert!(!bonus.power_rank_label.is_empty(), "{}", item.path);
        }
    }
    if !gear_pinned(install) {
        return;
    }
    assert_eq!(allies.len(), 1_225);
    let keys = allies.iter().fold(BTreeMap::new(), |mut keys, ally| {
        let key = ally.equip.as_ref().map_or(-1, |e| e.power_rank_key);
        *keys.entry(key).or_insert(0) += 1;
        keys
    });
    use tables::power_rank_key::{ALLY_COMMON, ALLY_RARE, ALLY_UNCOMMON, DRAGON};
    assert_eq!(
        keys,
        BTreeMap::from([
            (0, 13),
            (ALLY_COMMON, 231),
            (ALLY_UNCOMMON, 794),
            (ALLY_RARE, 187)
        ])
    );
    // 83 mounts carry 0x2E2, 66 of them the Dragon key and 13 nothing at all.
    assert_eq!(bonuses.len(), 83);
    assert!(
        bonuses
            .iter()
            .all(|(i, _)| i.path.starts_with("collections/mount/"))
    );
    assert_eq!(
        bonuses
            .iter()
            .filter(|(_, b)| b.power_rank_key == DRAGON)
            .count(),
        66
    );
    assert_eq!(bonuses.iter().filter(|(_, b)| b.is_empty()).count(), 13);
}

/// The power rank table has a row for the rarities, the allies, the dragons and the banners, every
/// key one the exe names (docs/research/gear-items.md section 8.2).
#[test]
fn the_power_rank_table_has_the_exes_keys() {
    let install = require_install!();
    let table = tables::PowerRankTable::load(install).expect("power rank table");
    use tables::power_rank_key as key;
    let named = |k: i64| {
        k == 0
            || (key::EQUIPMENT_RARITY_COMMON..=32).contains(&k)
            || [
                key::META_LEVEL,
                key::GEODE_META_LEVEL,
                key::META_LEVEL_AFTER_CAP,
                key::FLASK_VIAL_GOOD,
                key::FLASK_EMBLEM_GOOD,
                key::ALLY_COMMON,
                key::ALLY_UNCOMMON,
                key::ALLY_RARE,
                key::DRAGON,
                key::GEM_ABILITY_AUGMENT,
            ]
            .contains(&k)
            || (key::GEM_TIER1_STAT..key::GEM_TIER1_STAT + 48).contains(&k)
            || (key::GEM_TIER109_STAT..key::GEM_TIER109_STAT + 20).contains(&k)
            || (key::EQUIPMENT_BANNER01..=key::EQUIPMENT_BANNER13).contains(&k)
    };
    for k in table.rows.keys() {
        assert!(named(*k), "key {k}");
    }
    for rarity in tables::item_rarity::COMMON..=tables::item_rarity::MYSTIC5 {
        assert!(table.of_rarity(rarity) > 0, "rarity {rarity}");
    }
    if !gear_pinned(install) {
        return;
    }
    assert_eq!(table.len(), 124);
    let rarities: Vec<i64> = (0..7).map(|r| table.of_rarity(r)).collect();
    assert_eq!(rarities, [1, 7, 13, 19, 25, 33, 43]);
    assert_eq!(table.of_rarity(tables::item_rarity::MYSTIC5), 1_400);
    assert_eq!(
        (table.get(key::ALLY_RARE), table.get(key::DRAGON)),
        (75, 30)
    );
    let banners: Vec<i64> = (key::EQUIPMENT_BANNER01..=key::EQUIPMENT_BANNER13)
        .map(|k| table.get(k))
        .collect();
    assert_eq!(banners, (0..13).map(|n| 50 + 25 * n).collect::<Vec<_>>());
}

/// The loot pools hold the appearances of every kind of gear but the rings
/// (docs/research/s7-action-content.md section 4.1).
#[test]
fn appearance_pools_hold_the_gear_looks() {
    let install = require_install!();
    let pools = tables::AppearancePools::load(install).expect("pools");
    let catalog = tables::ItemCatalog::load(install).expect("catalog");
    // Each appearance names a model, or a banner's prefab that the install has.
    let mut banners = BTreeMap::new();
    for pool in &pools.pools {
        for appearance in pool.appearances() {
            if appearance.blueprint.is_empty() {
                assert!(
                    catalog.get(&appearance.prefab).is_some(),
                    "{}: {}",
                    pool.name,
                    appearance.name_key
                );
                *banners.entry(pool.name.as_str()).or_insert(0) += 1;
            }
        }
    }
    if !gear_pinned(install) {
        return;
    }
    let counts: Vec<(&str, usize, usize)> = pools
        .pools
        .iter()
        .map(|p| (p.name.as_str(), p.groups.len(), p.appearances().count()))
        .collect();
    assert_eq!(banners, BTreeMap::from([("pvpbanner", 114)]));
    assert_eq!(
        counts,
        [
            ("dailybonus", 7, 0),
            ("face", 46, 545),
            ("hat", 67, 1_294),
            ("pvpbanner", 22, 183),
            ("ring_lasermancy", 21, 0),
            ("ring_magicdamage", 44, 0),
            ("ring_maxhealth", 21, 0),
            ("ring_physicaldamage", 44, 0),
            ("weapon_bow", 48, 585),
            ("weapon_fist", 47, 268),
            ("weapon_melee", 50, 1_036),
            ("weapon_pistol", 48, 695),
            ("weapon_spear", 48, 492),
            ("weapon_staff", 51, 733),
        ]
    );
}

/// Every class lists the stat records of its levels, up to 30, but `dinotamer_ultimate`, which lists none,
/// and the knight's armor follows its health, regeneration and stat 6 (docs/research/gear-items.md
/// section 7.2).
#[test]
fn class_gear_lists_thirty_levels_of_stat_records_and_the_armor_sources() {
    let install = require_install!();
    let classes = tables::load_class_gear(install).expect("class gear");
    if !gear_pinned(install) {
        return;
    }
    assert_eq!(classes.len(), 20);
    for (class, gear) in &classes {
        if class == "dinotamer_ultimate" {
            assert!(gear.level_stats.is_empty());
            continue;
        }
        // Levels without records are left out: the fae trickster's first.
        let levels: Vec<u64> = gear.level_stats.keys().copied().collect();
        assert!(
            levels.iter().all(|level| (1..=30).contains(level)),
            "{class}"
        );
        assert!(levels.len() >= 29 && levels.last() == Some(&30), "{class}");
        assert!(gear.stats_at(30).all(|m| m.label.is_empty()), "{class}");
    }
    // The knight's first level: maximum health and critical damage, each MultiplySum.
    let knight = &classes["knight"];
    let first: Vec<(i64, i64, f32)> = knight
        .stats_at(1)
        .map(|m| (m.stat, m.op, m.amount))
        .collect();
    assert_eq!(first, [(2, 0, 0.3), (6, 0, 0.1)]);
    let armor: Vec<(&str, i64, i64, f32)> = knight
        .armor
        .iter()
        .map(|a| (a.kind.as_str(), a.stat, a.mode, a.factor))
        .collect();
    assert_eq!(
        armor,
        [
            ("Profession", -1, 0, 0.1),
            ("Profession", -1, 0, 0.1),
            ("EquippedStats", 2, 1, 0.125),
            ("EquippedStats", 4, 0, 0.003125),
            ("EquippedStats", 6, 0, 0.0625),
        ]
    );
    assert!(knight.armor.iter().all(|a| a.weapon_types.is_empty()));
}

/// Twelve gem slots in four groups of three, the third of each the empowered one
/// (docs/research/gear-items.md section 5.1).
#[test]
fn gem_slots_are_four_groups_of_three() {
    let install = require_install!();
    let slots = tables::GemSlots::load(install).expect("gem slots");
    if !gear_pinned(install) {
        return;
    }
    assert_eq!(slots.len(), 12);
    assert_eq!(slots.groups.len(), 4);
    let mut colours = Vec::new();
    for group in &slots.groups {
        let tiers: Vec<(i64, i64)> = group.iter().map(|s| (s.min_tier, s.max_tier)).collect();
        assert_eq!(tiers, [(0, 99), (0, 99), (100, 999)]);
        assert!(
            group
                .iter()
                .all(|s| s.colour == group[0].colour && !s.needs_unlock)
        );
        colours.push(group[0].colour);
    }
    colours.sort_unstable();
    colours.dedup();
    assert_eq!(colours.len(), 4, "one colour per group");
}

/// The forges' 0x124 and the gear upgrade costs (gear upgrade design sections 1 and 3.3); none of
/// the 15 upgrade stations is a crafting station.
#[test]
fn the_forges_offer_their_upgrades_and_the_table_prices_them() {
    use tables::{Material, item_rarity as rarity, upgrade_station as kind};
    let install = require_install!();
    if !gear_pinned(install) {
        return;
    }
    let stations = tables::StationBook::load(install).expect("stations");
    let upgrade = stations.iter().filter(|(_, s)| s.upgrades.is_some());
    let crafts = upgrade.map(|(_, s)| !s.categories.is_empty() || s.profession != -1);
    assert_eq!(crafts.collect::<Vec<_>>(), [false; 15]);
    let offers = |name| {
        let path = format!("placeable/crafting/forge_{name}_interactive");
        let forge = stations.get(&path).and_then(|s| s.upgrades.clone());
        let forge = forge.expect(name);
        let offered = (0..14).filter_map(|n| Some((n, forge.offer(n)?.materials.len())));
        (forge.kind, offered.collect::<Vec<_>>())
    };
    assert_eq!(offers("basic"), (kind::FORGE, vec![(1, 0), (3, 0)]));
    assert_eq!(offers("chaos"), (kind::CHAOS_FORGE, vec![(4, 2)]));
    let enchanted = vec![(0, 1), (2, 1), (5, 1), (6, 1)];
    assert_eq!(offers("advanced"), (kind::ADVANCED_FORGE, enchanted));
    let gem = vec![(9, 1), (10, 0), (11, 1)];
    assert_eq!(offers("gem"), (kind::GEM_FORGE, gem));
    assert_eq!(offers("upgrade").0, kind::UPGRADE_TREE);
    let material = |prefab: &str, count| Material {
        prefab: format!("item/crafting/{prefab}"),
        count,
    };
    let upgrades = tables::ItemUpgrades::load(install).expect("upgrades");
    assert_eq!(upgrades.rarity_from, rarity::CRYSTAL5);
    assert_eq!(upgrades.cost(rarity::COMMON, 1), [material("flux", 2)]);
    let depths = [("deep_core", 250), ("depths_soul", 25), ("ore_deep", 100)];
    let depths = depths.map(|(prefab, count)| material(prefab, count));
    assert_eq!(upgrades.cost(rarity::MYSTIC1, 0), depths);
}

/// Every full class may equip its starter weapon and hangs it, its hat and its face on attach
/// points of its own; its level map gives stat records (docs/research/gear-items.md sections 3.2
/// and 7.2).
#[test]
fn every_class_hangs_its_gear_on_its_attach_points() {
    let install = require_install!();
    let catalog = tables::ItemCatalog::load(install).expect("catalog");
    use tables::item_type::{FACE, HAT};
    let mut classes = BTreeMap::new();
    for entry in install
        .entries_in_dir(tables::CLASS_DIR)
        .filter(|e| is_ext(e, "binfab") && !e.name().contains("_ultimate"))
    {
        let data = install.read_entry(entry).expect("read");
        let gear = tables::class_gear(&data).expect("gear");
        let look = tables::class_look(&data).expect("look");
        let name = entry.name().trim_end_matches(".binfab").to_owned();
        assert!(!gear.item_types.is_empty(), "{name}");
        for item_type in gear.item_types.iter().copied().chain([HAT, FACE]) {
            assert!(
                gear.attach_points_of(item_type).count() > 0,
                "{name}: {item_type}"
            );
        }
        assert_eq!(
            gear.attach_points_of(HAT).next().map(|p| p.part.as_str()),
            Some("AP_hat")
        );
        assert_eq!(
            gear.attach_points_of(FACE).next().map(|p| p.part.as_str()),
            Some("AP_face")
        );
        for item in &look.starter_items {
            let path = item.strip_suffix(".prefab").unwrap_or(item);
            let starter = catalog
                .get(path)
                .unwrap_or_else(|| panic!("{name}: {path}"));
            assert!(
                gear.item_types.contains(&starter.item_type),
                "{name}: {path}"
            );
            assert_eq!(
                starter.equip.as_ref().map(|e| e.slot_type),
                Some(tables::slot_type::WEAPON),
                "{name}: {path}"
            );
        }
        assert!(gear.stats_at(30).count() > 0, "{name}");
        classes.insert(name, gear);
    }
    assert_eq!(classes.len(), 18);
    if !gear_pinned(install) {
        return;
    }
    let points = |class: &str| -> Vec<(String, String, i64, i64)> {
        classes[class]
            .attach_points
            .iter()
            .filter(|p| p.item_type != HAT && p.item_type != FACE)
            .map(|p| (p.part.clone(), p.effects.clone(), p.item_type, p.part_mode))
            .collect()
    };
    let point = |part: &str, effects: &str, item_type, mode| {
        (part.to_owned(), effects.to_owned(), item_type, mode)
    };
    use tables::item_type::{WEAPON_BOW, WEAPON_MELEE, WEAPON_PISTOL};
    assert_eq!(classes["knight"].item_types, [WEAPON_MELEE]);
    assert_eq!(
        points("knight"),
        [point("AP_r_prop", "AP_r_prop", WEAPON_MELEE, 0)]
    );
    assert_eq!(
        points("gunslinger"),
        [
            point("prop_r_JNT", "VFX_weapon_r", WEAPON_PISTOL, 0),
            point("prop_l_JNT", "VFX_weapon_l", WEAPON_PISTOL, 3),
        ]
    );
    assert_eq!(
        points("shadowhunter"),
        [
            point("AP_bow_up", "VFX_weapon_l", WEAPON_BOW, 1),
            point("AP_bow_lo", "", WEAPON_BOW, 2),
        ]
    );
    assert_eq!(classes["adventurer"].item_types, [WEAPON_BOW, WEAPON_MELEE]);
    assert!(classes.values().all(|g| g.level_stats.len() >= 29));
}

/// The abilities' block attacks (docs/research/protocol-map/mining.md section 3): the knight's
/// basic attack as the rig's client hit blocks with it, a shooter through its projectile.
#[test]
fn abilities_hit_blocks_mobs_and_players_with_their_damage_parameters() {
    let install = require_install!();
    if !gear_pinned(install) {
        return;
    }
    let attacks = attacks_of(install);
    let attack = |path: &str| {
        attacks
            .get(path)
            .map(|a| (a.power, a.damage, a.mining_factor))
    };
    assert_eq!(
        attack("abilities/knight/basic_melee"),
        Some((100, 12, None))
    );
    assert_eq!(attack("abilities/knight/smash"), Some((200, 10, None)));
    assert_eq!(attack("abilities/icemage/iceshards"), Some((200, 20, None)));
    assert_eq!(
        attack("abilities/gunslinger/revamp/basic_shoot"),
        Some((200, 4, None))
    );
    assert!(attacks.len() > 100, "{} abilities", attacks.len());
    // What they do to mobs and players (docs/research/gear-items.md section 9).
    let hit = |path: &str| {
        attacks
            .damage(path)
            .map(|d| (d.flat, d.damage_type, d.factor, d.critical, d.health_share))
    };
    assert_eq!(
        hit("abilities/knight/basic_melee"),
        Some((150, 0, 4.55, 1.0, 0.0))
    );
    assert_eq!(
        hit("abilities/icemage/iceshards"),
        Some((350, 1, 2.25, 1.0, 0.0))
    );
    // The knight's charge hurts through its dash's field 1, its end hit (FACT, the exe: 0x78
    // `+0xE0`), the figure of today's route's strike, which no class takes on 103-457 since step
    // KN9: the engine's flight lands field 1 at its stop and field 12 on its way.
    assert_eq!(hit("abilities/knight/charge"), Some((50, 0, 6.5, 1.0, 0.0)));
    // A heal hurts nothing; an attack does.
    assert!(attacks.is_harmless("abilities/knight/shield_heal"));
    assert!(!attacks.is_harmless("abilities/knight/basic_melee"));
    assert!(!attacks.is_harmless("abilities/knight/charge"));
    // Most abilities hurt through what they spawn, shoot or pick (module docs of
    // `tables::attacks`); heals and shields reach nothing that does.
    for path in [
        "abilities/icemage/freezeblast",
        "abilities/icemage/icicledrop",
        "abilities/solarion/basic_attack",
        "abilities/neonninja/basic_attack",
        "abilities/gunslinger/revamp/charge_shot",
        "abilities/piratelord/cannon",
    ] {
        assert!(!attacks.is_harmless(path), "{path}");
        assert!(
            attacks.damage(path).is_some_and(|d| d.deals_damage()),
            "{path}"
        );
    }
    for path in [
        "abilities/bard/peaceful_song",
        "abilities/icemage/iceward",
        "abilities/solarion/guiding_light",
    ] {
        assert!(attacks.is_harmless(path), "{path}");
    }
}

/// The gem power rank's keys of each tier (`GemTier<n>Stat` and its upgrade keys) and the ability
/// augments of the empowered gems (docs/research/gear-items.md section 5.4).
#[test]
fn gem_tiers_name_their_power_rank_keys_and_empowered_gems_their_augments() {
    let install = require_install!();
    if !gear_pinned(install) {
        return;
    }
    let tiers = tables::GemTiers::load(install).expect("tiers");
    assert_eq!(
        tiers.get(1).unwrap().power_rank_keys,
        [600, 601, 602, 603, 600]
    );
    assert!(
        tiers
            .tiers
            .values()
            .all(|tier| tier.power_rank_keys[0] >= 600)
    );
    // The level rewards: a stat at level 1, its list's second always and a third at 35 %, a step
    // at 2; tier 10's stat at 5, random upgrade at 15 and two steps at 16 (gear upgrade design
    // section 7.4).
    let rewards = |tier, level| tiers.get(tier).unwrap().levels[&level].clone();
    let first = rewards(1, 1);
    assert_eq!(first.rewards, [2]);
    assert_eq!(first.random, [(1.0, vec![2]), (0.35, vec![2])]);
    let at = |tier, level| rewards(tier, level).rewards;
    assert_eq!([at(1, 2), at(10, 5), at(10, 15)], [[3], [2], [1]]);
    assert_eq!(at(10, 16), [3, 3]);
    // Reroll Stat's cost, none at tier 150, and each focus's share of a range (design section 7.2).
    let reroll = |tier| tiers.get(tier).unwrap().reroll.clone();
    let cost: Vec<_> = reroll(1).into_iter().map(|m| (m.prefab, m.count)).collect();
    let spark = "item/gem/booster/chaosspark".to_owned();
    assert_eq!(
        cost,
        [("item/crafting/warpseed".to_owned(), 75), (spark, 1)]
    );
    assert!(reroll(150).is_empty());
    let catalog = tables::ItemCatalog::load(install).expect("catalog");
    let augment = |n| {
        let focus = catalog.get(&format!("item/gem/booster/augment{n}"));
        focus
            .and_then(|item| item.booster)
            .map(|booster| booster.augment)
    };
    assert_eq!(
        [1, 2, 3].map(augment),
        [Some(0.025), Some(0.05), Some(0.125)]
    );
    // A level's cost and chances (design section 7.4): S1's tier 6 level 6 took flux 19 and yellow
    // dust 10; tier 11 asks amber too at 26. The colours' dusts, opal's at field 4, and the boosters.
    let six = rewards(6, 6);
    let flux = [("item/crafting/flux".to_owned(), 19)];
    let cost: Vec<_> = six
        .materials
        .into_iter()
        .map(|m| (m.prefab, m.count))
        .collect();
    assert_eq!((cost, six.dust, six.cost), (flux.to_vec(), 10, 0));
    assert_eq!((six.chance, six.double), (0.72, 0.005));
    let late = rewards(11, 26);
    assert_eq!((late.cost, late.dust, late.amber), (2, 1850, 1));
    let dusts = tables::GemDusts::load(install).expect("dusts");
    let dust = |colour| dusts.of(colour).map(|(dust, _)| dust.clone());
    assert_eq!(dust(3).as_deref(), Some("item/crafting/gemdust_yellow"));
    assert_eq!(dust(5).as_deref(), Some("item/crafting/gemdust_opal"));
    let insurance = tables::GemInsurance::load(install).expect("insurance");
    assert!(insurance.offers("item/gem/booster/booster2", 7));
    assert!(insurance.offers("item/gem/booster/booster6", 13));
    // Tier-up (design section 7.5): 10 becomes 11 of Crystal1 for a Crystal Gem Converter, 11
    // becomes 12 of Mystic1 for a Mystic one, and 12 goes no further.
    let up = |tier| {
        let tier = tiers.get(tier).unwrap();
        let cost: Vec<_> = tier
            .converter
            .iter()
            .map(|m| (m.prefab.clone(), m.count))
            .collect();
        (tier.tier_up, cost)
    };
    let converter = |n| vec![(format!("item/gem/booster/booster{n}"), 1)];
    assert_eq!(up(10), ((2, 22), converter(6)));
    assert_eq!(up(11), ((2, 27), converter(7)));
    assert_eq!(up(12), ((0, 0), Vec::new()));
    assert!(insurance.offers("item/gem/booster/booster7", 13));
    let booster = |name| {
        catalog
            .get(&format!("item/gem/booster/{name}"))
            .unwrap()
            .booster
    };
    let factors = |name| booster(name).map(|b| (b.chance, b.double));
    assert_eq!(factors("booster2"), Some((1.5, 1.0)));
    assert_eq!(factors("booster4"), Some((3.0, 5.0)));
    let gems: Vec<_> = catalog
        .items
        .iter()
        .filter_map(|item| Some((item.path.as_str(), item.gem.as_ref()?)))
        .collect();
    let (empowered, plain): (Vec<_>, Vec<_>) = gems
        .iter()
        .partition(|(path, _)| path.starts_with("item/gem/large/"));
    assert!(!empowered.is_empty() && !plain.is_empty());
    let with = empowered
        .iter()
        .filter(|(_, gem)| !gem.augments.is_empty())
        .count();
    eprintln!(
        "{with} of {} empowered gems name an augment",
        empowered.len()
    );
    assert!(with * 2 > empowered.len());
    let swap = catalog
        .get("item/gem/large/blue_adventurer_swap_t110")
        .and_then(|item| item.gem.as_ref())
        .expect("a gem");
    assert_eq!(
        swap.augments,
        ["abilities/gems/adventurer_swap_bomb_to_bawk_bomb"]
    );
    assert!(
        plain
            .iter()
            .filter(|(path, _)| path.starts_with("item/gem/small/"))
            .all(|(_, gem)| gem.augments.is_empty())
    );
}

/// Each melee class's basic attack, and the abilities that swing a shape, hit the volume of
/// their melee component 0x6C (FACT, `tables::melee` module docs; the values read on
/// 2026-10-27 from STABLE-103-457-A-339204).
#[test]
fn every_melee_class_swings_its_own_volume() {
    use tables::MeleeShape::{Lengthwise, Wedge};
    let install = require_install!();
    if !gear_pinned(install) {
        return;
    }
    let attacks = attacks_of(install);
    let volume = |path: &str| {
        let volume = attacks.melee(path).unwrap_or_else(|| panic!("{path}"));
        (volume.shape, volume.bone.clone())
    };
    let capsule =
        |radius, length, bone: &str| (Lengthwise { radius, length }, Some(bone.to_owned()));
    let wedge = |near, far, length, height| {
        (
            Wedge {
                near,
                far,
                length,
                height,
            },
            None,
        )
    };
    // A capsule forward from the weapon's bone, per class.
    for (path, expected) in [
        (
            "abilities/knight/basic_melee",
            capsule(0.4, 2.45, "AP_r_prop"),
        ),
        (
            "abilities/neonninja/basic_attack",
            capsule(0.2, 3.25, "AP_r_prop"),
        ),
        (
            "abilities/candybarbarian/basic_melee",
            capsule(0.2, 3.0, "active_sword"),
        ),
        (
            "abilities/crimefighter/basic_attack",
            capsule(1.0, 1.75, "AP_damage"),
        ),
        (
            "abilities/adventurer/revamp/basic_attack",
            capsule(0.2, 2.45, "prop_r_JNT"),
        ),
        // The lancer's delegate picks its basic melee (INFERRED, module docs of attacks).
        (
            "abilities/lunarlancer/revamp/basic_melee_delegate",
            capsule(0.8, 2.45, "prop_r_JNT"),
        ),
        (
            "abilities/lunarlancer/revamp/basic_melee",
            capsule(0.8, 2.45, "prop_r_JNT"),
        ),
    ] {
        assert_eq!(volume(path), expected, "{path}");
    }
    // The revenant's wedge hangs on its weapon's bone.
    assert_eq!(
        volume("abilities/spirittank/basic_melee"),
        (
            Wedge {
                near: 0.25,
                far: 0.75,
                length: 2.25,
                height: 0.45
            },
            Some("prop_r_JNT".to_owned())
        )
    );
    // Wedges on the attacker itself: the bard's swing, the pirate's shotgun, the knight's smash.
    for (path, expected) in [
        ("abilities/bard/basic_attack", wedge(0.5, 1.4, 2.0, 1.9)),
        (
            "abilities/piratelord/basic_melee",
            wedge(0.5, 1.4, 6.0, 1.9),
        ),
        ("abilities/knight/smash", wedge(0.5, 4.0, 4.0, 1.9)),
        (
            "abilities/spirittank/active_smash",
            wedge(0.5, 3.5, 4.5, 1.9),
        ),
    ] {
        assert_eq!(volume(path), expected, "{path}");
    }
    // The classes that shoot have none.
    for path in [
        "abilities/icemage/basic_attack",
        "abilities/gunslinger/revamp/basic_shoot",
        "abilities/shadowhunter/revamp/basic_attack",
        "abilities/dracolyte/basic_attack",
    ] {
        assert!(attacks.melee(path).is_none(), "{path}");
    }
}

/// The install's attacks, read as the world content reads them.
fn attacks_of(install: &Install) -> tables::BlockAttacks {
    let (uses, prefabs) =
        tables::AbilityUses::load(install, &Default::default(), Vec::new()).expect("abilities");
    tables::BlockAttacks::of(&prefabs, uses.bar())
}

/// Gardening's tables read to their last rows, the cans and the waterer and harvester mounts'
/// abilities say how they tend, the mounts list them, the upkeep interactive's requirements let
/// anyone tend outside a Home world, and the Water Sponge takes water (gardening steps GD1, GD6
/// and GD8).
#[test]
fn gardening_reads_its_plants_cans_and_waterer() {
    let install = require_install!();
    let plants = tables::Plants::load(install).expect("plants");
    let row = plants.garden("plant/vegetable_plant_cabbage").unwrap();
    let daily = Some(tables::Period::Daily);
    assert_eq!((row.period, row.waterings, row.again), (daily, 2, 1));
    assert_eq!(row.lifetime, 7.0);
    let seed = plants
        .item("item/plantseed/vegetable_seed_cabbage")
        .unwrap();
    assert_eq!((seed.kind, seed.refusals), (62, 5));
    let body = binfab::parse_sections(&seed.body);
    assert_eq!(body.sections.len(), 1, "{body}");
    assert_eq!(body.sections[0].str(3), Some(seed.path.as_str()));
    let plant = plants.item("plant/vegetable_plant_cabbage").unwrap();
    assert_eq!(binfab::parse_sections(&plant.body).sections.len(), 2);
    let spore = plants.sprout("item/plantseed/mushroom_dark").unwrap();
    assert_eq!((spore.seconds, spore.outcomes[0].light), (3_600, [0, 4]));
    let upkeep = plants.upkeep("plant/meta/garden_upkeep_interactive");
    let waterer = "abilities/equipment/mount_block_garden_waterer";
    assert!(upkeep.unwrap().waters.contains(&(waterer.to_owned(), 1)));
    let read = |path: &str| install.read(&format!("prefabs/{path}.binfab")).expect(path);
    let item = |path| tables::item_def(path, &read(path)).unwrap();
    let can = item("item/gardening/wateringcan_basic").watering.unwrap();
    assert_eq!((can.hold, can.size), (3.0, [2.0, 1.0, 2.0]));
    assert!(can.used_up);
    let grower = item("item/consumable/instagrower").insta_grower.unwrap();
    assert_eq!((grower.hold, grower.radius, grower.kind), (3.0, 9.0, 62));
    let mount = tables::Prefab::read(waterer, &read(waterer)).unwrap();
    let gardening = mount.gardening.unwrap();
    assert_eq!((gardening.period, gardening.harvests), (0.5, false));
    let finder = mount.finder.as_ref().unwrap();
    let size = [2.0, 1.0, 2.5];
    let shape = Some(tables::MeleeShape::Box { size });
    assert_eq!((finder.shape, finder.offset), (shape, [0.0, 0.5, -0.5]));
    let harvester = "abilities/equipment/mount_block_garden_harvester";
    let mount = tables::Prefab::read(harvester, &read(harvester)).unwrap();
    let gardening = mount.gardening.unwrap();
    assert_eq!((gardening.period, gardening.harvests), (0.5, true));
    let finder = mount.finder.as_ref().unwrap();
    assert_eq!((finder.shape, finder.offset), (shape, [0.0, 0.5, -0.5]));
    let rides = |mount: &str| {
        let path = format!("collections/mount/{mount}");
        let def = tables::item_def(&path, &read(&path)).unwrap();
        def.riding_abilities
    };
    // Each sponge's shell stops on liquids, and its pop takes its liquid as it is, and its
    // flowing kind and kind 179 as it.
    for (name, liquid, flowing) in [
        ("watersponge", 19, 65),
        ("lavasponge", 67, 69),
        ("plasmasponge", 70, 71),
        ("chocosponge", 80, 81),
    ] {
        let shell = format!("item/sponge/{name}_projectile");
        let shell = tables::Prefab::read(&shell, &read(&shell)).unwrap();
        assert!(shell.projectile.unwrap().meets_liquids, "{name}");
        let pop = format!("item/sponge/{name}_explosion");
        let pop = tables::Prefab::read(&pop, &read(&pop)).unwrap();
        let sponge = pop.sponge.unwrap();
        let form = (sponge.radius, &sponge.liquids[..], &sponge.taken_as[..]);
        let pairs = [(flowing, liquid), (179, liquid)];
        assert_eq!(form, (0.3, &[liquid][..], &pairs[..]), "{name}");
    }
    assert!(rides("cycle_harvestyellow").contains(&harvester.to_owned()));
    for mount in ["cycle_plowred", "foxspirit_dolphin_gardening"] {
        assert!(rides(mount).contains(&waterer.to_owned()), "{mount}");
    }
    // setany(clubpermission 27, worldtype refusing type 11, Home).
    let node = |kind: &str, fields, children| tables::Requirement {
        kind: kind.to_owned(),
        fields,
        children,
    };
    let permission = vec![(0, tables::Param::Int(27))];
    let club = node("clubpermission", permission, Vec::new());
    let home = vec![
        (0, tables::Param::Texts(Vec::new())),
        (1, tables::Param::Ints(vec![11])),
    ];
    let world = node("worldtype", home, Vec::new());
    let tends = node("setany", Vec::new(), vec![club, world]);
    assert_eq!(upkeep.unwrap().requirements, [tends]);
    if gear_pinned(install) {
        // The projectiles that meet liquids (0xAE f21): the four sponges' shells, the fish foods'
        // and the fishing nets', three turrets' bullets, two battle royale bombs and tests'.
        let parts = par_scan(
            install,
            |entry| is_ext(entry, "binfab"),
            |found: &mut Vec<String>, entry, data| {
                let data = data.unwrap_or_else(|err| panic!("{}: {err}", entry.path()));
                let Binfab::Entity { components, .. } = binfab::parse(&data) else {
                    return;
                };
                if !components.iter().any(|component| component.kind == 0xAE) {
                    return;
                }
                let path = entry.path().trim_start_matches("prefabs/");
                let path = path.trim_end_matches(".binfab");
                let prefab = tables::Prefab::read(path, &data);
                let projectile = prefab.and_then(|prefab| prefab.projectile);
                if projectile.is_some_and(|projectile| projectile.meets_liquids) {
                    found.push(path.to_owned());
                }
            },
        );
        let mut liquid: Vec<String> = parts.into_iter().flatten().collect();
        liquid.sort();
        assert_eq!(liquid.len(), 21, "{liquid:?}");
        let shells = ["choco", "lava", "plasma", "water"].map(|kind| {
            let shell = format!("item/sponge/{kind}sponge_projectile");
            liquid.contains(&shell)
        });
        assert_eq!(shells, [true; 4]);
        let rows = (plants.sprouts.len(), plants.gardens.len());
        assert_eq!((rows, plants.plants.len()), ((158, 88), 159));
        assert_eq!((plants.items.len(), plants.upkeep.len()), (408, 14));
        let last = plants.gardens.last().unwrap();
        assert_eq!(last.plant, "plant/vegetable_plant_grape_september2026");
        assert_eq!(last.period, Some(tables::Period::Wild));
        let tag = &plants.plants.last().unwrap().tag;
        assert_eq!(tag, "harvesting_event_january_renewus_cocoon");
        assert_eq!(plants.sprouts.last().map(|row| row.seconds), Some(15));
    }
}
