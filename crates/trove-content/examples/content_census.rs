//! Census of the client archives, printed as one JSON document, to cross-check this crate against
//! `spikes/content_census.py` and the figures in `docs/research/s6-content-census.md` and
//! `docs/research/p4-content-formats.md`.
//!
//! ```text
//! cargo run --release -p trove-content --example content_census -- [--root DIR] [--cache-mb N] COMMAND
//!
//!   census [--verify [--hash]]   same keys and values as `content_census.py ROOT census [--verify [--hash]]`
//!   binfab-strings [--min-len N] [--top N]
//!                                same as `content_census.py ROOT binfab-strings '*' --summary [--min-len N]`
//!   binfab-grammar               coverage of the doc §4.5 grammar (doc §4.4-§4.5 figures)
//!   blueprints                   decode every .blueprint (doc §2 figures)
//!   tables                       build fingerprint, classes, block palette, English strings
//! ```
//!
//! ROOT defaults to `$TROVE_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`. The install is only
//! read. The output holds aggregates, entry paths and short strings (class names, palette paths).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use trove_content::binfab::{self, Binfab, FailureKind};
use trove_content::blueprint::{self, BlueprintError};
use trove_content::tables::{self, LanguageTable};
use trove_content::{BuildFingerprint, Entry, Install, InstallOptions, trove_hash};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "usage: content_census [--root DIR] [--cache-mb N] \
    (census [--verify [--hash]] | binfab-strings [--min-len N] [--top N] | binfab-grammar | blueprints | tables)";

/// Counter with Python `Counter` semantics: a key exists once it has been added to, even by 0.
#[derive(Default)]
struct Counter(BTreeMap<String, u64>);

impl Counter {
    fn add(&mut self, key: impl Into<String>, n: u64) {
        *self.0.entry(key.into()).or_default() += n;
    }

    fn json(&self) -> Value {
        json!(self.0)
    }
}

fn default_root() -> PathBuf {
    match std::env::var_os("TROVE_INSTALL") {
        Some(root) => PathBuf::from(root),
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap_or(Path::new("."))
            .join("Trove/Games/Trove/Live"),
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut root = default_root();
    let mut cache_mb = 512u64;
    let mut command = None;
    let mut rest = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" if command.is_none() => root = args.next().ok_or(USAGE)?.into(),
            "--cache-mb" if command.is_none() => cache_mb = args.next().ok_or(USAGE)?.parse()?,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ if command.is_none() => command = Some(arg),
            _ => rest.push(arg),
        }
    }
    let command = command.ok_or(USAGE)?;
    let flag = |name: &str| rest.iter().any(|a| a == name);
    let option = |name: &str, default: usize| -> Result<usize> {
        match rest.iter().position(|a| a == name) {
            Some(i) => Ok(rest.get(i + 1).ok_or(USAGE)?.parse()?),
            None => Ok(default),
        }
    };
    let install = Install::open_with(
        &root,
        InstallOptions {
            cache_budget_bytes: cache_mb << 20,
            verify_hashes: true,
        },
    )?;
    let output = match command.as_str() {
        "census" => census(&install, flag("--verify"), flag("--hash"))?,
        "binfab-strings" => {
            binfab_strings(&install, option("--min-len", 2)?, option("--top", 100)?)
        }
        "binfab-grammar" => binfab_grammar(&install),
        "blueprints" => blueprints(&install),
        "tables" => tables(&install)?,
        _ => return Err(USAGE.into()),
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

fn extension(entry: &Entry) -> String {
    entry
        .extension()
        .map_or_else(|| "(none)".to_owned(), str::to_ascii_lowercase)
}

fn is_ext(entry: &Entry, ext: &str) -> bool {
    entry
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// `{key: {"entries": n, "bytes": b}}` as `_sorted_counter` prints it.
fn sized_counter(counts: &BTreeMap<String, (u64, u64)>) -> Value {
    counts
        .iter()
        .map(|(k, (n, bytes))| (k.clone(), json!({"entries": n, "bytes": bytes})))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn census(install: &Install, verify: bool, hash: bool) -> Result<Value> {
    let stats = install.stats();
    let mut by_ext: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut by_top: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for entry in install.iter() {
        let size = u64::from(entry.size());
        let slot = by_ext.entry(extension(entry)).or_default();
        *slot = (slot.0 + 1, slot.1 + size);
        let top = entry
            .dir()
            .split('/')
            .next()
            .filter(|t| !t.is_empty())
            .unwrap_or("(root)");
        let slot = by_top.entry(top.to_owned()).or_default();
        *slot = (slot.0 + 1, slot.1 + size);
    }
    let examples = |items: &[String]| items.iter().take(20).cloned().collect::<Vec<_>>();
    let mut errors = Vec::new();
    let mut out = json!({
        "root": std::path::absolute(install.root())?.display().to_string(),
        "under": null,
        "index_files": stats.index_files,
        "archive_files_on_disk": stats.archive_files_on_disk,
        "archive_bytes_on_disk": stats.archive_bytes_on_disk,
        "archives_referenced": stats.archives_referenced,
        // Install::open fails on a missing archive, so an open install has none.
        "archives_missing": [],
        "archives_unreferenced": {
            "count": install.unreferenced_archives().len(),
            "examples": examples(install.unreferenced_archives()),
        },
        "total_entries": stats.entries,
        "total_entry_bytes": stats.entry_bytes,
        "zero_size_entries": stats.zero_size_entries,
        "duplicate_paths": {
            "count": install.duplicate_paths().len(),
            "examples": examples(install.duplicate_paths()),
        },
        "by_extension": sized_counter(&by_ext),
        "by_top_dir": sized_counter(&by_top),
        // Index names with NUL, separators or bad UTF-8 make Install::open fail instead.
        "name_notes": {},
    });
    if verify {
        out["verify"] = verify_archives(install, hash, &mut errors);
    }
    out["parse_errors"] = json!({"count": errors.len(), "items": errors});
    Ok(out)
}

/// Mirrors `verify_archives` in `spikes/content_census.py`.
fn verify_archives(install: &Install, hash: bool, errors: &mut Vec<Value>) -> Value {
    let mut stats = Counter::default();
    for archive in install.archives() {
        let inflated = match install.inflate_archive(archive) {
            Ok(inflated) => inflated,
            Err(err) => {
                errors.push(
                    json!({"where": archive.path(), "error": format!("inflate failed: {err}")}),
                );
                stats.add("archives_failed", 1);
                continue;
            }
        };
        let size = inflated.data.len() as u64;
        stats.add("archives_inflated", 1);
        stats.add("compressed_bytes", archive.compressed_len());
        stats.add("inflated_bytes", size);
        let kind = if inflated.finished {
            "streams_with_final_block"
        } else {
            "streams_without_final_block"
        };
        stats.add(kind, 1);
        if inflated.trailing_input > 0 {
            stats.add("archives_with_trailing_bytes", 1);
        }
        let mut entries: Vec<&Entry> = install.archive_entries(archive).collect();
        entries.sort_by_key(|e| (e.offset(), e.size()));
        let (mut covered, mut reach) = (0u64, 0u64);
        for entry in entries {
            let start = u64::from(entry.offset());
            let end = start + u64::from(entry.size());
            if end > size {
                stats.add("entries_out_of_bounds", 1);
                errors.push(json!({"where": entry.path(), "error": format!("[{start}, {end}) beyond {size}")}));
                continue;
            }
            if start < reach {
                stats.add("entries_overlapping_previous", 1);
            }
            covered += end.saturating_sub(start.max(reach));
            reach = reach.max(end);
            if hash {
                if trove_hash(&inflated.data[start as usize..end as usize]) == entry.hash() {
                    stats.add("hash_ok", 1);
                } else {
                    stats.add("hash_mismatch", 1);
                    errors.push(json!({"where": entry.path(), "error": "index hash does not match content"}));
                }
            }
        }
        stats.add("inflated_bytes_not_indexed", size - covered);
    }
    stats.json()
}

/// Mirrors `content_census.py ROOT binfab-strings '*' --summary`.
fn binfab_strings(install: &Install, min_len: usize, top: usize) -> Value {
    let entries: Vec<&Entry> = install.iter().filter(|e| is_ext(e, "binfab")).collect();
    let mut headers = Counter::default();
    let mut stops = Counter::default();
    let mut files_per_string: HashMap<String, u64> = HashMap::new();
    let mut total = 0usize;
    let mut errors = Vec::new();
    for (entry, data) in install.scan(entries.iter().copied()) {
        let data = match data {
            Ok(data) => data,
            Err(err) => {
                errors.push(json!({"where": entry.path(), "error": err.to_string()}));
                continue;
            }
        };
        let header = binfab::entity_header(&data);
        let start = header.map_or(0, |h| h.content_start);
        stops.add(binfab::flat_walk(&data, start).stop.to_string(), 1);
        headers.add(
            header.map_or_else(|| "none".to_owned(), |h| format!("0x{:02x}", h.kind)),
            1,
        );
        let strings = binfab::harvest_strings_from(&data, start, min_len);
        total += strings.len();
        let distinct: HashSet<&str> = strings.iter().map(|s| s.text.as_ref()).collect();
        for text in distinct {
            *files_per_string.entry(text.to_owned()).or_default() += 1;
        }
    }
    let mut ranked: Vec<(&String, &u64)> = files_per_string.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    json!({
        "glob": "*",
        "files": entries.len(),
        "strings": total,
        "headers": headers.json(),
        "walk_stops": stops.json(),
        "top_strings_by_files": ranked.iter().take(top).map(|(s, n)| json!({"s": s, "files": n})).collect::<Vec<_>>(),
        "distinct_strings": files_per_string.len(),
        "errors": errors,
    })
}

fn failure_label(kind: FailureKind) -> String {
    match kind {
        FailureKind::CompositeKind(k) => format!("composite kind {k}"),
        FailureKind::IndexToken { .. } => "index token".to_owned(),
        FailureKind::Terminator(0x1E) => "terminator 1e".to_owned(),
        FailureKind::Terminator(_) => "terminator other".to_owned(),
        FailureKind::MapKey(_) => "map key".to_owned(),
        FailureKind::EntryToken(_) => "entry token".to_owned(),
        FailureKind::WireType(w) => format!("wire type {w:#x}"),
        FailureKind::Truncated => "truncated".to_owned(),
        FailureKind::VarintTooLong => "varint too long".to_owned(),
        FailureKind::NonMinimalVarint => "non-minimal varint".to_owned(),
        FailureKind::LengthPastEnd(_) => "length past end".to_owned(),
        FailureKind::EntityLength(_) => "entity length".to_owned(),
        FailureKind::TooDeep => "too deep".to_owned(),
    }
}

/// Coverage of the doc §4.5 grammar over every binfab.
fn binfab_grammar(install: &Install) -> Value {
    let entries: Vec<&Entry> = install.iter().filter(|e| is_ext(e, "binfab")).collect();
    // Groups the doc reports separately, by path prefix.
    let groups = [
        ("class", "prefabs/class/"),
        ("languages", "languages/"),
        ("languages_en", "languages/en/"),
        ("zonelighting", "prefabs/zonelighting/"),
        ("fish_fish", "prefabs/fish/fish.binfab"),
        ("recipes", "prefabs/recipes/"),
        ("items", "prefabs/item/"),
    ];
    let mut group_stats: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    let mut c = Counter::default();
    let mut plain_failures = Counter::default();
    let mut body_failures = Counter::default();
    let mut component_types = Counter::default();
    let mut errors = Vec::new();
    for (entry, data) in install.scan(entries.iter().copied()) {
        let data = match data {
            Ok(data) => data,
            Err(err) => {
                errors.push(json!({"where": entry.path(), "error": err.to_string()}));
                continue;
            }
        };
        c.add("files", 1);
        let complete = match binfab::parse(&data) {
            Binfab::Sections(doc) => {
                c.add("headerless_files", 1);
                match doc.failure {
                    None => c.add("headerless_complete", 1),
                    Some(failure) => plain_failures.add(failure_label(failure.kind), 1),
                }
                doc.is_complete()
            }
            Binfab::Entity {
                components,
                framing_failure,
                ..
            } => {
                c.add("entity_files", 1);
                if framing_failure.is_none() {
                    c.add("entity_files_framed_exactly", 1);
                }
                let mut all = framing_failure.is_none();
                for component in &components {
                    c.add("components", 1);
                    component_types.add(format!("{:#x}", component.kind), 1);
                    if component.body().last().map(|&b| u64::from(b)) == Some(binfab::END) {
                        c.add("bodies_ending_1e", 1);
                    }
                    match component.parse().failure {
                        None => c.add("bodies_complete", 1),
                        Some(failure) => {
                            all = false;
                            body_failures.add(failure_label(failure.kind), 1);
                        }
                    }
                }
                all
            }
        };
        for (name, prefix) in groups {
            if entry.path().starts_with(prefix) {
                let slot = group_stats.entry(name).or_default();
                *slot = (slot.0 + 1, slot.1 + u64::from(complete));
            }
        }
    }
    let mut top_types: Vec<(&String, &u64)> = component_types.0.iter().collect();
    top_types.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    json!({
        "counts": c.json(),
        "distinct_component_types": component_types.0.len(),
        "top_component_types": top_types.iter().take(8).map(|(t, n)| json!([t, n])).collect::<Vec<_>>(),
        "headerless_failures": plain_failures.json(),
        "body_failures": body_failures.json(),
        "groups_files_complete": group_stats
            .iter()
            .map(|(k, (n, ok))| ((*k).to_owned(), json!({"files": n, "complete": ok})))
            .collect::<serde_json::Map<_, _>>(),
        "errors": errors,
    })
}

fn blueprint_failure_label(err: &BlueprintError) -> &'static str {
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

/// Decodes every `.blueprint`.
fn blueprints(install: &Install) -> Value {
    let entries: Vec<&Entry> = install.iter().filter(|e| is_ext(e, "blueprint")).collect();
    let mut c = Counter::default();
    let mut by_version = Counter::default();
    let mut empty_by_version = Counter::default();
    let mut failures = Counter::default();
    let mut entity_subs = Counter::default();
    let mut voxels_by_type = Counter::default();
    let mut type_flags: BTreeSet<(u16, u8)> = BTreeSet::new();
    let mut v5_axis_max = [0u64; 3];
    let mut v34_coord_range = (i32::MAX, i32::MIN);
    let mut max_voxels = 0usize;
    let mut errors = Vec::new();
    for (entry, data) in install.scan(entries.iter().copied()) {
        let data = match data {
            Ok(data) => data,
            Err(err) => {
                errors.push(json!({"where": entry.path(), "error": err.to_string()}));
                continue;
            }
        };
        match blueprint::decode(&data) {
            Ok(bp) => {
                by_version.add(format!("v{}", bp.version), 1);
                if bp.is_empty() {
                    empty_by_version.add(format!("v{}", bp.version), 1);
                }
                if !bp.entities.is_empty() {
                    c.add("files_with_entities", 1);
                    c.add("entity_records", bp.entities.len() as u64);
                }
                for entity in &bp.entities {
                    let doc = binfab::parse_sections(&entity.data);
                    match doc.failure {
                        None => entity_subs
                            .add(format!("complete, {} section(s)", doc.sections.len()), 1),
                        Some(failure) => {
                            entity_subs.add(format!("failed: {}", failure_label(failure.kind)), 1)
                        }
                    }
                    let form = match doc.root() {
                        Some(root) if root.get(6).is_some() => "field 6",
                        Some(root) if root.get(0).is_some() => "field 0",
                        Some(root) if root.fields.is_empty() => "bare",
                        _ => "other",
                    };
                    entity_subs.add(format!("form: {form}"), 1);
                    if entity.prefab_path().is_some() {
                        entity_subs.add("with prefab path", 1);
                    }
                }
                if let (5, Some(bounds)) = (bp.version, bp.bounds) {
                    for (axis, size) in bounds.size().into_iter().enumerate() {
                        v5_axis_max[axis] = v5_axis_max[axis].max(size);
                    }
                }
                max_voxels = max_voxels.max(bp.voxels.len());
                c.add("voxels", bp.voxels.len() as u64);
                for voxel in &bp.voxels {
                    voxels_by_type.add(voxel.block_type.to_string(), 1);
                    type_flags.insert((voxel.block_type, voxel.flags));
                    if bp.version != 5 {
                        let (lo, hi) = &mut v34_coord_range;
                        for v in voxel.pos {
                            *lo = (*lo).min(v);
                            *hi = (*hi).max(v);
                        }
                    }
                }
            }
            Err(err) => failures.add(blueprint_failure_label(&err), 1),
        }
    }
    json!({
        "files": entries.len(),
        "by_version": by_version.json(),
        "empty_by_version": empty_by_version.json(),
        "failures": failures.json(),
        "counts": c.json(),
        "entity_sub_messages": entity_subs.json(),
        "max_voxels_in_one_file": max_voxels,
        "v5_axis_max": v5_axis_max,
        "v34_coordinate_range": [v34_coord_range.0, v34_coord_range.1],
        "distinct_types": voxels_by_type.0.len(),
        "distinct_type_flag_pairs": type_flags.len(),
        "voxels_by_type": voxels_by_type.json(),
        "errors": errors,
    })
}

/// Fingerprint, class table, block palette and English strings.
fn tables(install: &Install) -> Result<Value> {
    let fingerprint = BuildFingerprint::from_install(install.root())?;
    let english = LanguageTable::load(install, "en")?;
    let classes = tables::load_classes(install, &english)?;
    let palette = tables::load_block_palette(install)?;
    Ok(json!({
        "fingerprint": {
            "manifest_version": fingerprint.manifest_version,
            "version_check_string": fingerprint.version_check_string(),
            "exe_sha256": fingerprint.exe_sha256.to_string(),
        },
        "language_en": {
            "files": english.files(),
            "strings": english.len(),
            "duplicate_keys": english.duplicates(),
            "incomplete_files": english.incomplete().len(),
        },
        "classes": classes,
        "palette": {
            "entries": palette.len(),
            "items": palette.entries,
        },
    }))
}
