//! The owner-only projection (`trove_entity::others_view`, docs/refactor.md step 2.4) against the
//! census, on the real files: the component stubs `trovecap entity-census` cut from strangers'
//! entities (`troveps-component-stubs/1`) and the shared hub entry (`troveps-world-entry/2`) that
//! troved builds its players into.
//!
//! The files come from private captures and stay outside the repository: the test runs only when
//! `TROVEPS_PRIVATE_STUBS` and `TROVEPS_PRIVATE_SHARED` name them and a Trove install is at hand
//! (`TROVE_INSTALL`, else the workspace's), reads them in place and prints counts and component
//! types only. Its assertions name no value from the files. Without them it prints a note and
//! skips.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value as Json;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_content::Install;
use trove_content::binfab;
use trove_store::WorldKind;
use troved::EntryContext;
use troved::world::content::{
    BaseStats, CapturedEntryContent, HubEntry, OWN_COMPONENTS, PlayerBuilder, PlayerProfile,
};

/// The format of the stub file.
const STUBS_FORMAT: &str = "troveps-component-stubs/1";

/// The knight's wire number: the starter class of troved's configuration by default.
const KNIGHT: i64 = 0;

/// Standard base64 with padding, as trovecap writes bodies.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let sextet = |c: u8| -> Option<u32> {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        Some(u32::from(value))
    };
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().rev().take_while(|b| **b == b'=').count();
        if pad > 2 {
            return None;
        }
        let mut word = 0u32;
        for &c in &chunk[..4 - pad] {
            word = word << 6 | sextet(c)?;
        }
        word <<= 6 * pad;
        out.extend_from_slice(&word.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}

/// A stub file, per component type: every stub body, the modal one first. Panics name line
/// numbers only.
fn read_stubs(path: &Path) -> BTreeMap<u64, Vec<Vec<u8>>> {
    let text = std::fs::read_to_string(path).expect("the stub file reads");
    let mut stubs: BTreeMap<u64, Vec<Vec<u8>>> = BTreeMap::new();
    let mut ended = false;
    for (index, line) in text.lines().enumerate() {
        let at = index + 1;
        let record: Json =
            serde_json::from_str(line).unwrap_or_else(|_| panic!("line {at} is not JSON"));
        match record.get("type").and_then(Json::as_str) {
            Some("meta") if index == 0 => assert!(
                record.get("format").and_then(Json::as_str) == Some(STUBS_FORMAT),
                "not a {STUBS_FORMAT} file"
            ),
            Some("stub") if !ended => {
                let component = record["component"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("line {at}: no component type"));
                let body = record["body"]
                    .as_str()
                    .and_then(decode_base64)
                    .unwrap_or_else(|| panic!("line {at}: the body is not base64"));
                let list = stubs.entry(component).or_default();
                if record["modal"].as_bool() == Some(true) {
                    list.insert(0, body);
                } else {
                    list.push(body);
                }
            }
            Some("end") if !ended => ended = true,
            _ => panic!("line {at} is no record of {STUBS_FORMAT} here"),
        }
    }
    assert!(ended, "the stub file has no end line");
    stubs
}

/// The user's install (`TROVE_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`), if there.
fn install() -> Option<Install> {
    let root = std::env::var_os("TROVE_INSTALL").map_or_else(
        || {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .map(|workspace| workspace.join("Trove/Games/Trove/Live"))
        },
        |root| Some(PathBuf::from(root)),
    )?;
    root.join("manifest.txt")
        .is_file()
        .then(|| Install::open(root).expect("the install opens"))
}

/// A complete parse that writes back to the same bytes.
fn parses(body: &[u8]) -> bool {
    let doc = binfab::parse_sections(body);
    doc.is_complete() && binfab::encode_document(&doc) == body
}

/// Component types as text: `0x2e 0x194`, or `none`.
fn type_list(types: &[u64]) -> String {
    if types.is_empty() {
        return "none".to_owned();
    }
    types
        .iter()
        .map(|kind| format!("{kind:#x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The (section, field number) pairs of a body.
fn pairs(body: &[u8]) -> HashSet<(usize, u64)> {
    binfab::parse_sections(body)
        .sections
        .iter()
        .enumerate()
        .flat_map(|(section, object)| object.fields.iter().map(move |f| (section, f.number)))
        .collect()
}

/// A built player, as troved serves it from the real shared entry and the install's class files,
/// against the census: the entity the other players get of it keeps the own entity's kind byte,
/// id and component order, every component parses, no component that has a stub holds a field
/// (section and number) that no stranger's stub of it holds, and every type whose modal stub is
/// ENDs alone gives that stub. Printed besides, by component type only: the types byte for byte
/// a stranger's stub, the others with a stub, the types without one, and the types left at their
/// ENDs where the modal stub holds fields (the client's defaults there). On 2026-10-22 the
/// projection of the former profile template matched 110 of its 117 types with a stub byte for
/// byte (docs/status.md, step 2.4); a built player's bodies hold troved's values instead.
#[test]
fn private_projection_matches_the_census() {
    let (Some(stubs_path), Some(shared_path)) = (
        std::env::var_os("TROVEPS_PRIVATE_STUBS"),
        std::env::var_os("TROVEPS_PRIVATE_SHARED"),
    ) else {
        eprintln!(
            "note: private_projection_matches_the_census: TROVEPS_PRIVATE_STUBS and \
             TROVEPS_PRIVATE_SHARED name no files; skipping"
        );
        return;
    };
    let Some(install) = install() else {
        eprintln!("note: private_projection_matches_the_census: no Trove install; skipping");
        return;
    };
    let stubs = read_stubs(&PathBuf::from(stubs_path));
    println!(
        "stubs: {} bodies of {} component types",
        stubs.values().map(Vec::len).sum::<usize>(),
        stubs.len()
    );
    // Errors name the path, line numbers, component types and counts only.
    let shared =
        CapturedEntryContent::load(&PathBuf::from(shared_path)).unwrap_or_else(|e| panic!("{e}"));
    println!("shared entry: {}", shared.summary());
    assert!(shared.is_shared(), "the entry file is not a shared /2 file");
    let base = BaseStats::of(trove_world::data::Data::builtin());
    let players = PlayerBuilder::load(&install, base).unwrap_or_else(|e| panic!("{e}"));
    let content =
        HubEntry::new(&shared, Arc::new(players), Some(KNIGHT)).unwrap_or_else(|e| panic!("{e}"));

    // A made-up player in a class other than the starter, holding what a new player holds, its
    // own entity as the entry carries it, and the entity the others get of it.
    let entity_id = content.highest_entity_id() + 1;
    let embedded: Vec<u64> = (0..content.embedded_entities() as u64)
        .map(|i| entity_id + 1 + i)
        .collect();
    let held = content
        .players()
        .starter_inventory(&trove_world::EntityIds::new(entity_id + 1_000));
    let player = PlayerProfile::new("Zq Madeup", 6, [12.5, 90.0, -7.5])
        .facing(1.0)
        .with_inventory(held);
    let entry = EntryContext::new(
        1,
        "hub",
        WorldKind::Hub,
        7,
        900_000_000_000_001,
        entity_id,
        [12, 90, -8],
    )
    .with_profile(player.clone(), embedded);
    let loaded = content.player_loaded_messages(&entry);
    let own = loaded
        .iter()
        .find(|m| m.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID)
        .and_then(|m| m.field(2))
        .and_then(|f| f.value.as_bytes())
        .expect("field 2 of the own WORLD_LOCAL_PLAYER_LOADED holds the own entity");
    let own_entity = binfab::parse_entity(own).expect("the own entity frames");
    let blob = content
        .others_entity(&player, &entry.own_ids(), 7)
        .expect("the others' entity");
    let entity = binfab::parse_entity(&blob).expect("the projection frames");
    assert!(
        (entity.kind, entity.id) == (own_entity.kind, own_entity.id),
        "the projection has another kind byte or id"
    );
    let kinds: Vec<u64> = entity.components.iter().map(|(k, _)| *k).collect();
    let own_kinds: Vec<u64> = own_entity.components.iter().map(|(k, _)| *k).collect();
    let official: Vec<u64> = OWN_COMPONENTS.iter().map(|(k, _)| *k).collect();
    assert!(
        kinds == own_kinds && kinds == official,
        "the components are not in the own entity's, the official, order"
    );
    let parsed = entity
        .components
        .iter()
        .filter(|(_, body)| parses(body))
        .count();

    // Byte for byte against the stubs.
    let of = |kind: u64| stubs.get(&kind).map_or(&[][..], Vec::as_slice);
    let (with_stub, without_stub): (Vec<u64>, Vec<u64>) = kinds
        .iter()
        .copied()
        .partition(|kind| !of(*kind).is_empty());
    let matched: Vec<u64> = entity
        .components
        .iter()
        .filter(|(kind, body)| of(*kind).iter().any(|stub| stub.as_slice() == *body))
        .map(|(kind, _)| *kind)
        .collect();
    let differ: Vec<u64> = with_stub
        .iter()
        .copied()
        .filter(|kind| !matched.contains(kind))
        .collect();
    // The privacy half of the rule: per type with stubs, the (section, field) pairs the
    // projection keeps are among those the strangers' stubs hold.
    let extra: Vec<u64> = entity
        .components
        .iter()
        .filter(|(kind, body)| {
            let forms = of(*kind);
            let carried: HashSet<(usize, u64)> =
                forms.iter().flat_map(|stub| pairs(stub)).collect();
            !forms.is_empty() && !pairs(body).is_subset(&carried)
        })
        .map(|(kind, _)| *kind)
        .collect();
    // Every type whose modal stub is ENDs alone gives that stub; types whose projection is ENDs
    // alone and whose modal stub holds fields keep the client's defaults there.
    let ends = |body: &[u8]| !body.is_empty() && body.iter().all(|b| *b == 0x1e);
    let mut end_stubs = 0;
    let mut off = Vec::new();
    let mut defaults = Vec::new();
    for &(kind, body) in &entity.components {
        match of(kind).first().map(Vec::as_slice) {
            Some(stub) if ends(stub) => {
                end_stubs += 1;
                if body != stub {
                    off.push(kind);
                }
            }
            Some(_) if ends(body) => defaults.push(kind),
            _ => {}
        }
    }
    println!(
        "projection: {} bytes of the own entity's {}, {} components in the official order, {} \
         parse completely",
        blob.len(),
        own.len(),
        entity.components.len(),
        parsed
    );
    println!(
        "types with a stub: {}, byte-identical to a stranger's: {}; the {} others: {}",
        with_stub.len(),
        matched.len(),
        differ.len(),
        type_list(&differ)
    );
    println!(
        "types with no stub: {}: {}",
        without_stub.len(),
        type_list(&without_stub)
    );
    println!(
        "types whose projection holds a field no stranger's stub holds: {}: {}",
        extra.len(),
        type_list(&extra)
    );
    println!(
        "types whose modal stub is ENDs alone: {end_stubs}, of which the projection gives another \
         body: {} ({}); ENDs alone where the modal stub holds fields: {} ({})",
        off.len(),
        type_list(&off),
        defaults.len(),
        type_list(&defaults)
    );
    assert!(
        parsed == entity.components.len(),
        "a projected component does not parse"
    );
    assert!(
        extra.is_empty(),
        "types whose projection holds a field no stranger's stub holds: {}",
        type_list(&extra)
    );
    assert!(
        off.is_empty(),
        "types whose modal stub is ENDs alone, projected to another body: {}",
        type_list(&off)
    );
}

#[test]
fn the_stub_reader_reads_the_census_format() {
    // A made-up stub file: 0x30's modal stub second in the file, a second 0x30 stub and 0x84's.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic.component-stubs.jsonl");
    let lines = [
        format!(r#"{{"type":"meta","format":"{STUBS_FORMAT}","min_players":3,"counts":{{}}}}"#),
        r#"{"type":"stub","component":48,"size":2,"players":3,"of":5,"modal":false,"body":"AB4="}"#
            .to_owned(),
        r#"{"type":"stub","component":48,"size":1,"players":4,"of":5,"modal":true,"body":"Hg=="}"#
            .to_owned(),
        r#"{"type":"stub","component":132,"size":3,"players":3,"of":3,"modal":true,"body":"AAEe"}"#
            .to_owned(),
        r#"{"type":"end","stubs":3,"bytes":6}"#.to_owned(),
    ];
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    let stubs = read_stubs(&path);
    assert_eq!(
        stubs,
        BTreeMap::from([
            (0x30, vec![vec![0x1e], vec![0x00, 0x1e]]),
            (0x84, vec![vec![0x00, 0x01, 0x1e]]),
        ])
    );
    assert_eq!(decode_base64("AAEe"), Some(vec![0x00, 0x01, 0x1e]));
    assert_eq!(decode_base64("AB4"), None);
    assert_eq!(decode_base64("A!=="), None);
}
