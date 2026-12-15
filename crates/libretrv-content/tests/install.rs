//! Checks against the user's own install, skipped when it is absent (CI has none).
//!
//! The install is found through `TRV_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`, and is
//! only read. The checks are structural (every hash verifies, every blueprint decodes, ...) and run
//! on any build; the figures of builds 103-455 and 103-457 are in docs/research/s6-content-census.md,
//! p4-content-formats.md and gear-items.md.
//!
//! The passes over all archives run on up to 8 threads; even on one CPU the full hash pass takes
//! seconds, so every pass covers the whole install rather than a sample.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bytes::Bytes;
use libretrv_content::binfab::{self, Binfab, Document, Element, FailureKind, Pointer, Value};
use libretrv_content::blueprint::{self, BlueprintError};
use libretrv_content::fingerprint::{self, BuildFingerprint};
use libretrv_content::tables::{self, LanguageTable};
use libretrv_content::{Entry, Error, Install, trv_hash};

fn install_root() -> PathBuf {
    match std::env::var_os("TRV_INSTALL") {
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
                    "no TRV install at {}: skipping install tests",
                    root.display()
                );
                return None;
            }
            Some(Install::open(&root).expect("open install"))
        })
        .as_ref()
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
    for entry in install.iter().filter(|e| is_ext(e, "blueprint")) {
        let named: Vec<&Entry> = install.entries_named(entry.name()).collect();
        assert!(
            named.iter().any(|&e| std::ptr::eq(e, entry)),
            "{}",
            entry.path()
        );
        assert!(named.is_sorted_by_key(|e| e.path()));
    }
    assert!(install.entry("prefabs/class/gunslinger.binfab").is_some());
    // A directory's archives are numbered contiguously from 0 (doc §1.3).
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
                        tally.add("finished_streams", u64::from(inflated.finished));
                        // Every archive inflates to its last file's end rounded up to 4 (doc §0.4).
                        if len != archive.expected_len() {
                            tally.add("unexpected_length", 1);
                        }
                        for entry in install.archive_entries(archive) {
                            let start = entry.offset() as usize;
                            let end = start + entry.size() as usize;
                            if trv_hash(&inflated.data[start..end]) != entry.hash() {
                                tally.add("hash_mismatch", 1);
                            }
                        }
                        // The reads trvd makes, in place for stored archives, give the same bytes.
                        tally.add("in_place", u64::from(install.in_place(archive)));
                        for (entry, read) in install.scan(install.archive_entries(archive)) {
                            let start = entry.offset() as usize;
                            let end = start + entry.size() as usize;
                            if read.ok().as_deref() != Some(&inflated.data[start..end]) {
                                tally.add("read_differs", 1);
                            }
                        }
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
    assert_eq!(tally.get("read_differs"), 0);
    assert!(tally.get("in_place") > 0);
    assert_eq!(tally.get("unexpected_length"), 0);
    assert_eq!(
        tally.get("finished_streams"),
        0,
        "the client's archives are never finished"
    );
}

#[test]
fn reads_stored_archives_in_place() {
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
    // prefabs/class is all stored blocks: read in place, nothing cached.
    let after = install.stats().cache;
    assert_eq!((after.hits, after.misses), (before.hits, before.misses));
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
            match blueprint::decode(&data) {
                Ok(bp) => {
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

fn english() -> &'static LanguageTable {
    static ENGLISH: OnceLock<LanguageTable> = OnceLock::new();
    ENGLISH.get_or_init(|| LanguageTable::load(install().expect("install"), "en").expect("english"))
}

#[test]
fn english_table_resolves_display_names() {
    require_install!();
    let english = english();
    assert!(
        english.incomplete().is_empty(),
        "{:?}",
        english.incomplete()
    );
    assert_eq!(english.get("$DisplayName_Gunslinger"), Some("Gunslinger"));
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
}

#[test]
fn placeable_items_carry_the_palettes_materials() {
    let install = require_install!();
    let palette = tables::load_block_palette(install).expect("palette");
    let items = tables::load_placeable_items(install).expect("placeable items");
    assert!(!items.is_empty());
    // Every palette entry has an item prefab with a material; where the palette lists its path
    // once, the item's material is the entry's (a flags of 0 the prefab leaves out reads as 0).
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

/// The head catalogue gives the Lunar Lancer (11) and the Revenant (12) their own heads, the very
/// models the exe's authority writes the first time either class is active (FACT 103-475
/// `0x140697b60`), and no other class one.
#[test]
fn the_lancer_and_the_revenant_own_the_heads_the_exe_gives_them() {
    let Some(install) = install() else { return };
    let data = install
        .read(tables::HEADS_PATH)
        .expect("the head catalogue");
    let heads = tables::class_heads(&data);
    let models = |class| {
        let head = &heads[&class];
        (head.head.as_str(), head.hair.as_str(), head.eyes.as_str())
    };
    assert_eq!(heads.keys().copied().collect::<Vec<_>>(), [11, 12]);
    let lancer = (
        "C_P_head_lunarLancer_01",
        "C_P_hair_male_02",
        "C_P_eyes_lunarLancer",
    );
    assert_eq!(models(11), lancer);
    assert_eq!(models(12), ("empty", "C_P_hair_bald", "empty"));
    assert_eq!(heads[&12].race, "$CustomHead_Race_Headless");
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
    // The Heart-a-Phone's 0x1F0, as the broadcast lines' colour and key (FACT, 103-475).
    let phone = catalog
        .get("item/broadcast_friend")
        .and_then(|item| item.broadcast.clone());
    let phone = phone.expect("the Heart-a-Phone's 0x1F0");
    assert_eq!(phone.kind, tables::BroadcastItem::FRIEND);
    assert_eq!((phone.colour, phone.mastery), ([224, 72, 85], 20));
    assert_eq!(phone.key, "$Broadcast_Friend");
    assert_eq!(phone.packed_colour(), -532_130_560);
}

/// Every ally names an NPC prefab the install has and equips as a pet; a collection bonus with a key
/// has its label (docs/research/gear-items.md sections 6.2 and 6.3).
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
}

/// The power rank table has a row for every rarity, and every key is one the exe names
/// (docs/research/gear-items.md section 8.2).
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
}

/// Each appearance of the loot pools names a model, or a banner's prefab that the install has
/// (docs/research/s7-action-content.md section 4.1).
#[test]
fn appearance_pools_hold_the_gear_looks() {
    let install = require_install!();
    let pools = tables::AppearancePools::load(install).expect("pools");
    let catalog = tables::ItemCatalog::load(install).expect("catalog");
    // Each appearance names a model, or a banner's prefab that the install has.
    for pool in &pools.pools {
        for appearance in pool.appearances() {
            if appearance.blueprint.is_empty() {
                assert!(
                    catalog.get(&appearance.prefab).is_some(),
                    "{}: {}",
                    pool.name,
                    appearance.name_key
                );
            }
        }
    }
}

/// The class gear and gem slot tables read on any build (their 103-457 figures:
/// docs/research/gear-items.md sections 5.1 and 7.2).
#[test]
fn the_class_gear_and_gem_slot_tables_read() {
    let install = require_install!();
    tables::load_class_gear(install).expect("class gear");
    tables::GemSlots::load(install).expect("gem slots");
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
        // As another class's subclass: six levels of rows and a passive item.
        assert_eq!(gear.subclass_levels_at(30), 6, "{name}");
        let item = gear.subclass_item.as_deref().unwrap_or_default();
        assert!(item.starts_with("abilities/subclass/"), "{name}");
        // Its Paragon levels: a Trovian Loop's claim at each, its Primal Loop's at the 168 primes
        // below 1,000, and four past-service claims from level 30's experience.
        let paragon = &gear.paragon;
        let prime = format!("prestige_levelup_reward_prime_{name}");
        assert_eq!(paragon.every, ["prestige_levelup_reward_basic"], "{name}");
        assert_eq!(paragon.levels.len(), 168, "{name}");
        assert_eq!(paragon.claims_at(97), [paragon.every[0].as_str(), &prime]);
        assert_eq!(paragon.claims_at(98), paragon.every, "{name}");
        assert_eq!(paragon.past_service.len(), 4, "{name}");
        let base = format!("prestige_xp_cap_{name}_base");
        assert_eq!(paragon.past_service_at(12_119_650), Some(base.as_str()));
        classes.insert(name, gear);
    }
    assert_eq!(classes.len(), 18);
    let light = classes["solarion"]
        .subclass_stats_at(30)
        .filter(|m| m.stat == 39);
    assert_eq!(light.map(|m| m.amount).sum::<f32>(), 140.0);
}

/// A mount moves on the ground and wings glide, each with its speed per kind (0xA0 s1 f5, f6);
/// the delve rides the item texts and the Trove wiki name are delve usable (0x68 f4), a store
/// mount not.
#[test]
fn conveyances_carry_their_movement_speeds() {
    let install = require_install!();
    let read = |path: &str| install.read(&format!("prefabs/{path}.binfab")).expect(path);
    let item = |path: &str| tables::item_def(path, &read(path)).unwrap();
    let speeds = |def: &tables::ItemDef| -> Vec<(i64, i64, f32, String)> {
        let kinds = def.movement.iter();
        let each = kinds.flat_map(|kind| kind.modifiers.iter().map(move |m| (kind.kind, m)));
        each.map(|(kind, m)| (kind, m.stat, m.amount, m.label.clone()))
            .collect()
    };
    let raptor = item("collections/mount/raptor_birdgold");
    assert_eq!(raptor.conveyance_kinds, [0]);
    assert_eq!(speeds(&raptor), [(0, 8, 90.0, "ground_movespeed".into())]);
    let wings = item("collections/wings/dragonfly");
    assert_eq!(wings.conveyance_kinds, [2]);
    let glide = [
        (2, 8, 100.0, "wing_movespeed".into()),
        (2, 26, 100.0, "glide_movespeed".into()),
    ];
    assert_eq!(speeds(&wings), glide);
    let delve = [
        "mount/mammoth_geode_green",
        "mount/mammoth_geode_red",
        "mount/mammoth_geode_undertow",
        "mount/butterfly_geode",
        "mount/warhorse_pegasus_moon",
        "mount/rocket_pistol",
        "mount/carpet_moon",
        "mount/ufo_pinata",
        "wings/crystal_white",
    ];
    for ride in delve {
        assert!(item(&format!("collections/{ride}")).delve_usable, "{ride}");
    }
    assert!(!raptor.delve_usable && !wings.delve_usable);
}

/// Gardening's tables read, the cans and the waterer and harvester mounts'
/// abilities say how they tend, the mounts list them, the upkeep interactive's requirements let
/// anyone tend outside a Home world, and the Water Sponge takes water.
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
}

/// Fishing's tables read as one book: the poles and the liquids they fish, the bite ranges, the
/// fish, the per-liquid candidates and the Lure's bait.
#[test]
fn the_fishing_book_reads_the_install() {
    let install = require_install!();
    let book = tables::FishingBook::load(install).expect("fishing book");
    assert_eq!(book.poles.len(), 24);
    let basic = book.pole("collections/fishing/basic_pole").unwrap();
    assert_eq!(basic.liquids, ["water"]);
    assert_eq!((basic.speed, basic.gravity), (36.0, -46.0));
    assert_eq!(
        basic.explosion,
        "collections/fishing/basic_bobber_explosion"
    );
    assert_eq!(basic.bobber, "collections/fishing/basic_bobber");
    assert_eq!(basic.bobber_fields, ([0x7FFF_FFFF; 2], [18.0, 32.0]));
    let dragon = book.pole("collections/fishing/dragon_pole").unwrap();
    assert_eq!(dragon.liquids, ["lava", "water"]);
    assert!(book.poles.values().all(|pole| !pole.bobber.is_empty()));
    assert!(book.poles.values().all(|pole| !pole.blueprint.is_empty()));
    assert_eq!(book.speeds[&3], [8.0, 13.0]);
    assert_eq!(book.speeds[&0], [12.0, 20.0]);
    assert_eq!(book.fish.len(), 155);
    let common = &book.fish["item/fish/water/common_01"];
    let silver = "placeable/deco/trophy_fish_water_uncommon_silver";
    assert_eq!((common.trophy(2), common.trophy(0)), (Some(silver), None));
    assert!(book.fish.values().all(|fish| fish.trophy(3).is_some()));
    let water = &book.open["water"];
    for fish in ["item/fish/water/common_01", "item/fish/water/rare_ancient"] {
        assert!(water.iter().any(|path| path == fish), "{fish}");
    }
    assert_eq!(book.open.len(), 4);
    assert_eq!(book.pooled.len(), 4);
    let lure = book.bait("effects/fishingbait/bait_default").unwrap();
    assert_eq!((lure.uses, lure.seconds, lure.speed), (100, 7_200.0, 3));
    let shark = book
        .pool("placeable/fishingpools/water/normal_shark_rare")
        .unwrap();
    assert_eq!((shark.catches, shark.liquid, shark.rarity), ([3, 5], 19, 8));
    assert_eq!(book.pools.len(), 33);
    assert!(book.pools.values().all(|pool| !pool.body.is_empty()));
    assert_eq!(book.class_shares.len(), 4);
    assert_eq!(book.weights[&3], [25.0, 120.0]);
}

#[test]
fn the_star_charts_nodes_costs_and_light_stars() {
    let install = require_install!();
    let systems = tables::ProgressionSystems::load(install).expect("progression systems");
    let names: Vec<&str> = systems.systems.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        ["fishing", "gearcrafting", "runecrafting", "standard"]
    );
    let chart = systems.get("standard").unwrap();
    let roots: Vec<&str> = chart.creation_roots().collect();
    assert_eq!(roots, ["gl.gathering", "gl.pve", "gl.combat"]);
    assert_eq!(
        (chart.unlock_cap, chart.upgrade_cap, chart.reset_mode),
        (-1, -1, 0)
    );
    let key = "item/currency/progression/progression_branch_unlock";
    let one_key = [tables::Material {
        prefab: key.to_owned(),
        count: 1,
    }];
    assert_eq!(chart.reset_cost, one_key);
    assert_eq!(chart.nodes.len(), 123);
    let keyed = chart
        .nodes
        .values()
        .filter_map(|node| match &node.cost[..] {
            [cost] if cost.prefab == key => Some(cost.count),
            _ => None,
        });
    let keyed: Vec<i64> = keyed.collect();
    assert_eq!((keyed.len(), keyed.iter().sum::<i64>()), (30, 615));
    assert_eq!(chart.upgrades.len(), 123);
    assert!(chart.upgrades.keys().all(|id| chart.nodes.contains_key(id)));
    let sphere = "item/currency/progression/progression_node_unlock";
    let spheres = chart
        .upgrades
        .values()
        .filter(|upgrade| match &upgrade.cost[..] {
            [cost] => (cost.prefab.as_str(), cost.count) == (sphere, 1),
            _ => false,
        });
    assert_eq!(spheres.count(), 120);
    // A Light star: its node asks its major star, and its parent is the tree's.
    let star = &chart.upgrades["gl.pve.b.0.a.1.a.1"];
    assert_eq!(
        (star.parent.as_deref(), star.root.as_str()),
        (Some("gl.pve.b.0.a.1.a"), "gl.pve")
    );
    let asks = chart.nodes["gl.pve.b.0.a.1.a.1"]
        .requirement
        .as_ref()
        .unwrap();
    let text = |text: &str| Some(tables::Param::Text(text.to_owned()));
    assert_eq!(asks.kind, "progression");
    assert_eq!(
        (asks.param(0).cloned(), asks.param(1).cloned()),
        (text("standard"), text("gl.pve.b.0.a.1.a"))
    );
    let read = |path: &str| install.read(&format!("prefabs/{path}.binfab")).expect(path);
    for (node, light) in [
        ("gl.pve.b.0.a.1.a.1", 50.0),
        ("gl.pve.b.0.b.0.a.0", 150.0),
        ("gl.pve.b.0.b.1.a.1", 50.0),
    ] {
        let tables::Grant::Effects(effects) = &chart.upgrades[node].grant else {
            panic!("{node} puts on no effects");
        };
        let [effect] = &effects[..] else {
            panic!("{node}: {effects:?}")
        };
        let prefab = tables::Prefab::read(effect, &read(effect)).unwrap();
        let Some(tables::EffectDetail::Stats(stats)) = prefab.effect.map(|e| e.detail) else {
            panic!("{effect} is no stat effect");
        };
        let rows: Vec<(i64, i64, f32)> = stats
            .modifiers
            .iter()
            .map(|m| (m.stat, m.op, m.amount))
            .collect();
        assert_eq!(rows, [(39, 1, light)], "{node}");
        assert_eq!(stats.modifiers[0].label, "progression_gl_physdmg_unlock");
    }
    // The other systems' forms: gearcrafting's caps and reset mode, fishing's root.
    let gearcrafting = systems.get("gearcrafting").unwrap();
    assert_eq!((gearcrafting.upgrade_cap, gearcrafting.reset_mode), (7, 1));
    // No system allows a client's downgrade (f7, sysdef +0x218).
    assert!(systems.systems.values().all(|system| !system.downgrade));
    let fishing = systems.get("fishing").unwrap();
    assert_eq!(
        fishing.creation_roots().collect::<Vec<_>>(),
        ["fishing.tree"]
    );
    assert!(
        fishing
            .upgrades
            .values()
            .any(|u| matches!(u.grant, tables::Grant::Stats(_)))
    );
}

/// The activities: every file reads to its end, the Adventurine adventures sit in their categories
/// with their claims, the limits and caps are the meta file's, the hub pebbles give their own
/// adventure, and an objective's own fields are the file's bytes (what an accepted state copies).
#[test]
fn activities_read_the_adventures_limits_and_givers() {
    let install = require_install!();
    for entry in install.entries_in_dir(tables::ACTIVITIES_DIR) {
        let data = install.read_entry(entry).unwrap();
        let doc = binfab::parse_table(&data);
        assert!(doc.is_complete(), "{}: {doc}", entry.path());
    }
    let activities = tables::Activities::load(install).unwrap();
    let in_file = |file: &str| {
        let of = activities.by_id.values().filter(|a| a.file == file);
        of.map(|a| a.category).collect::<Vec<_>>()
    };
    for (file, category, count) in [
        ("npc_adventures", 5, 35),
        ("adventures", 2, 22),
        ("geode_npc_adventures", 6, 5),
        ("crystallogy_adventures", 7, 9),
    ] {
        let categories = in_file(file);
        assert_eq!(categories.len(), count, "{file}");
        assert!(categories.iter().all(|c| *c == category), "{file}");
    }
    let limits: Vec<_> = activities.active_limits.clone().into_iter().collect();
    assert_eq!(limits, [(2, 5), (5, 3), (6, 1), (7, 0)]);
    let caps: Vec<_> = activities.daily_caps.clone().into_iter().collect();
    assert_eq!(caps, [(2, 20), (5, 20), (6, 5)]);

    let gabbro = activities.get("adv_geode_gabbro_interact_critter").unwrap();
    let objective = &gabbro.objective;
    assert_eq!(
        (objective.kind.as_str(), objective.count),
        ("npckilled", 15)
    );
    assert_eq!(objective.tags, ["cavecritter"]);
    assert_eq!(
        (gabbro.duration, gabbro.claim.as_str()),
        (64_800.0, "crystal_lesser_xp_geodeadventure")
    );
    let quest = activities.get("adv_neon_lumin_medium_dungeons").unwrap();
    assert_eq!(
        (quest.objective.count, &quest.objective.zones[..]),
        (3, &["neon city".to_owned()][..])
    );
    let metric = activities.get("adv_geode_surface_dungeon_5star_2").unwrap();
    assert_eq!(
        (metric.objective.metric, metric.objective.count),
        (Some(86), 2)
    );
    let source = activities.source("npc/pebble_gabbro_aide").unwrap();
    assert!(source.offers("adv_geode_gabbro_interact_critter"));
    assert!(
        activities
            .source("npc/outpost/highlands_adventure")
            .is_some()
    );
    // The club heroes: 21 of the 23 hero prefabs drawn, each fixture's weights at tiers 1 to 3,
    // the Rally's among them, and each hero's 0x336 with its banish cost.
    assert_eq!(activities.heroes.len(), 21);
    let rally = |prefab: &String| {
        let weights = &activities.heroes[prefab];
        weights
            .iter()
            .any(|(fixture, tiers)| fixture == "placeable/fixture/adventure" && tiers.len() == 3)
    };
    assert!(activities.heroes.keys().any(rally));
    for prefab in activities.heroes.keys() {
        let source = activities.source(prefab).unwrap();
        assert_eq!(source.cost, 200, "{prefab}");
    }

    let file = install
        .read("prefabs/meta/activities/npc_adventures.binfab")
        .unwrap();
    for activity in activities
        .by_id
        .values()
        .filter(|a| a.file == "npc_adventures")
    {
        // Its own sections as the file writes them, each closed by END.
        let own: Vec<u8> = (activity.objective.own.iter())
            .flat_map(|section| section.iter().flat_map(|(_, b)| b.clone()).chain([0x1e]))
            .collect();
        assert!(file.windows(own.len()).any(|w| w == own), "{}", activity.id);
    }

    let claims = tables::Claims::load(install).unwrap();
    let adventurine = |key: &str| {
        let claim = claims.get(key).unwrap();
        let found = claim
            .items
            .iter()
            .find(|(item, _)| item == "item/currency/adventurine_01");
        found.map(|(_, n)| *n)
    };
    for (key, amount) in [
        ("adventurine_xp_trovian", 75),
        ("crystal_lesser_xp_geodeadventure", 350),
        ("surface_cache_xp_geodeadventure", 350),
        ("adventurine_common_new", 150),
        ("adventurine_legendary_new", 350),
    ] {
        assert_eq!(adventurine(key), Some(amount), "{key}");
    }
}

/// The golden thread: 47 steps from the tutorial's starter class to the last Qubesly, each a
/// personal objective of category 1 read from the goldenthread file, its type's fields read (an
/// interaction's prefab, a world's least zone level, a metric's counter, the starter class with no
/// own fields at all) and its claim the file's.
#[test]
fn the_golden_thread_runs_from_the_starter_class_to_the_last_qubesly() {
    let install = require_install!();
    let activities = tables::Activities::load(install).unwrap();
    let thread = &activities.threads["golden_thread"];
    assert_eq!(thread.len(), 47);
    assert_eq!(
        (thread[0].as_str(), thread[46].as_str()),
        (
            "golden_thread_adventureworld_select_starter_class",
            "golden_thread_23_interact"
        )
    );
    for id in thread {
        let step = activities.get(id).unwrap();
        assert_eq!(
            (step.category, step.file.as_str()),
            (1, "goldenthread"),
            "{id}"
        );
    }
    assert_eq!(
        activities.thread_of("golden_thread_00_interact"),
        Some(("golden_thread", 19))
    );

    let start = activities
        .get("golden_thread_adventureworld_select_starter_class")
        .unwrap();
    assert_eq!(start.objective.kind, "starterclass");
    assert!(start.objective.own.is_empty());
    let hub = activities.get("golden_thread_adventureworld_hub").unwrap();
    let objective = &hub.objective;
    assert_eq!(
        (
            objective.world.as_deref(),
            objective.zone,
            hub.claim.as_str()
        ),
        (Some("Hub"), Some(-1), "golden_thread_adventureworld_hub")
    );
    let first = activities.get("golden_thread_00_interact").unwrap();
    let objective = &first.objective;
    assert_eq!(objective.kind, "interacted");
    assert_eq!(objective.targets, ["npc/hub/qubesly_scriptable_01"]);
    assert_eq!((objective.count, first.claim.as_str()), (1, ""));
    assert!((first.experience - 1.0).abs() < f32::EPSILON);
    let permafrost = activities.get("golden_thread_07_requestworld").unwrap();
    let objective = &permafrost.objective;
    assert_eq!(
        (objective.world.as_deref(), objective.zone),
        (Some("Adventure"), Some(1))
    );
    let shapestone = activities.get("golden_thread_16_metric").unwrap();
    let objective = &shapestone.objective;
    assert_eq!((objective.metric, objective.count), (Some(37), 10));
    let claims = activities.get("golden_thread_05_activeUI").unwrap();
    assert_eq!(claims.objective.ui.as_deref(), Some("ClaimsUI"));
    let ring = activities.get("golden_thread_19_equipped").unwrap();
    assert_eq!(ring.objective.slots, [6]);

    let templates = tables::Claims::load(install).unwrap();
    let flux = templates.get(&permafrost.claim).unwrap();
    assert_eq!(flux.items, [("item/crafting/flux".to_owned(), 25)]);
    // The tutorial's Qubesly pays the five Origin Portal Potions.
    let village = activities
        .get("golden_thread_adventureworld_interact_qubesly")
        .unwrap();
    let portals = templates.get(&village.claim).unwrap();
    assert_eq!(portals.items, [("townportal_tutorial".to_owned(), 5)]);
}

/// The club levels: rows 0 to 11, row 1 a new club's 24,000 and its 2 Base and 1 Event places,
/// the vault's caps by the Union's tier (FACT, research2 §1.1).
#[test]
fn club_levels_read_their_rows() {
    let install = require_install!();
    let levels = tables::ClubLevels::load(install).unwrap();
    let experience: Vec<i64> = levels.rows.iter().map(|row| row.experience).collect();
    assert_eq!(experience[..4], [0, 24_000, 30_000, 60_000]);
    assert_eq!((levels.rows.len(), levels.highest()), (12, 11));
    assert_eq!(levels.rows[1].places, [(0, 2), (4, 1)]);
    assert_eq!(levels.to_next(0), Some(24_000));
    assert_eq!(levels.vault_caps, [3_000, 9_000, -1]);
}
