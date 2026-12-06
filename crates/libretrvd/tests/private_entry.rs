//! The hub entry on the real file: the shared hub entry (`trv-world-entry/2`) that trvd
//! builds its players into, rendered for a made-up player as trvd serves it ([`HubEntry`]).
//!
//! The file comes from a private capture and stays outside the repository: the test runs only when
//! `TRV_PRIVATE_ENTRY` names it, reads it in place and prints message type ids, counts and
//! sizes only, never a value, so that the same run on another tree compares line by line. The
//! players are the synthetic builder's, so no install is needed. Without the variable it prints a
//! note and skips; `the_report_reads_a_made_up_entry` runs the same report on a made-up file.
//!
//! ```sh
//! TRV_PRIVATE_ENTRY=~/.local/share/trv/content/<name>.world-shared.jsonl \
//!   cargo test -p libretrvd --test private_entry -- --nocapture
//! ```

mod support;

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use libretrv_codec::RawMessage;
use libretrv_store::WorldKind;
use libretrvd::EntryContext;
use libretrvd::world::content::{
    ATLAS_SERVICE, CapturedEntryContent, HubEntry, PlayerBuilder, PlayerProfile,
};

/// The knight's wire number: the starter class of trvd's configuration by default.
const KNIGHT: i64 = 0;
/// The ice mage: the made-up player's class.
const ICEMAGE: i64 = 6;

/// The messages of one phase: per message its type id and size, in the order sent, then the
/// count and the bytes.
fn phase(report: &mut String, name: &str, messages: &[RawMessage]) {
    let mut total = 0;
    for (index, message) in messages.iter().enumerate() {
        let size = message.encode().expect("the message encodes").len();
        total += size;
        let _ = writeln!(
            report,
            "{name} #{index}: 0x{:08X}, {size} bytes",
            message.type_id
        );
    }
    let _ = writeln!(report, "{name}: {} messages, {total} bytes", messages.len());
}

/// Components as `wire:size` pairs.
fn components(components: &[(u64, Vec<u8>)]) -> String {
    components
        .iter()
        .map(|(wire, body)| format!("{wire:#x}:{}", body.len()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The report on the shared entry file at `path`: what it holds, then what a made-up player
/// entering gets, by type ids, counts and sizes.
fn report(path: &Path) -> String {
    let mut report = String::new();
    // Errors name the path, line numbers, field numbers and type ids only.
    let file = CapturedEntryContent::load(path).unwrap_or_else(|e| panic!("{e}"));
    let _ = writeln!(report, "file: {}", file.summary());
    let entry = HubEntry::new(&file, Arc::new(PlayerBuilder::synthetic()), Some(KNIGHT))
        .unwrap_or_else(|e| panic!("{e}"));
    let _ = writeln!(report, "model: {}", entry.summary());
    // trvd's atlas in the service that held the captured one: its items, by count.
    for service in entry.services() {
        let Ok(view) = libretrv_entity::EntityView::parse(&service.entity) else {
            continue;
        };
        let Some(atlas) = view.component(ATLAS_SERVICE) else {
            continue;
        };
        let items = match atlas.get(0, 0) {
            Some(libretrv_entity::Val::Obj(mapping)) => match mapping.get(0, 0) {
                Some(libretrv_entity::Val::List(items)) => items.len(),
                _ => 0,
            },
            _ => 0,
        };
        let _ = writeln!(
            report,
            "the atlas: {items} items, {} notes",
            atlas.notes().len()
        );
    }

    // The titles of its TitleService, each written back as trvd lists it, the service's flags
    // (not a favourite, new): byte for byte the service's own list.
    if let Some(body) = entry.service_component(0x80c) {
        let book = libretrv_content::tables::TitleBook::read(&body);
        let mut list = Vec::new();
        for (at, title) in book.iter().enumerate() {
            libretrv_content::varint::write_uleb(
                libretrv_content::binfab::index_token(at as u64),
                &mut list,
            );
            list.extend_from_slice(&title.element(false, true));
        }
        let whole = body.windows(list.len()).any(|window| window == list);
        let _ = writeln!(report, "the titles: {}, byte for byte: {whole}", book.len());
        assert!(whole && !book.is_empty(), "the TitleService's titles");
        // Granted by their rules: 155 (OBSERVED, the October hub capture), each with a rule.
        let earned: Vec<_> = book.iter().filter(|title| title.earned).collect();
        assert_eq!(earned.len(), 155, "the titles their rules grant");
        assert!(earned.iter().all(|title| title.requirement.is_some()));
    }

    let entity = entry.highest_entity_id() + 1;
    let embedded: Vec<u64> = (0..entry.embedded_entities() as u64)
        .map(|n| entity + 1 + n)
        .collect();
    let player = PlayerProfile::new("Zq Madeup", ICEMAGE, [63.5, 85.0, 64.5]).facing(1.0);
    let at = EntryContext::new(
        1,
        "hub",
        WorldKind::Hub,
        7,
        900_000_000_000_001,
        entity,
        [63, 85, 64],
    )
    .with_profile(player.clone(), embedded);
    phase(&mut report, "map data", &entry.map_data_messages(&at));
    phase(&mut report, "world data", &entry.world_data_messages(&at));
    phase(
        &mut report,
        "after WORLD_READY",
        &entry.player_loaded_messages(&at),
    );
    let _ = writeln!(report, "map columns: {}", entry.map_columns().len());
    let ids = at.own_ids();
    let others = entry
        .others_entity(&player, &ids, 7)
        .expect("the others' entity");
    let _ = writeln!(report, "the others' entity: {} bytes", others.len());
    let change = entry
        .class_change_components(&player, &ids)
        .expect("the class change");
    let _ = writeln!(report, "the class change: {}", components(&change));
    let switch = entry.class_switch(&player, &ids).expect("the class switch");
    let _ = writeln!(report, "the class switch: {}", components(&switch));
    report
}

#[test]
fn private_entry_renders_through_the_hub_entry() {
    let Some(path) = std::env::var_os("TRV_PRIVATE_ENTRY") else {
        eprintln!(
            "note: private_entry_renders_through_the_hub_entry: TRV_PRIVATE_ENTRY names no \
             file; skipping"
        );
        return;
    };
    print!("{}", report(Path::new(&path)));
}

#[test]
fn the_report_reads_a_made_up_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("made-up.world-shared.jsonl");
    support::columns::write_shared_entry(&path, &[(0, 0), (16, 0)], 40);
    let report = report(&path);
    for expected in [
        "file: 4 messages (2 map data, 1 world data, 1 after WORLD_READY)",
        "model: the descriptor, 0 services (no atlas), 0 notices, no permission state, 0 spawns \
         held typed (0 plots); 2 messages as captured (0 of a typed kind)",
        "map data #1: 0x0744D098, ",
        "map data: 2 messages, ",
        "world data: 1 messages, ",
        "after WORLD_READY #0: 0x08CB1808, ",
        "map columns: 2",
        "the class change: 0x14:",
    ] {
        assert!(report.contains(expected), "{expected}\n{report}");
    }
    // Type ids, counts and sizes: no name and no id of the made-up player.
    assert!(!report.contains("Zq Madeup"), "{report}");
}
