//! Shared fixtures for the integration tests.

use libretrv_store::{
    AccountId, Actor, ApplyOptions, AuditEntry, Character, CollectionEntry, ImportKind,
    ImportState, InventoryItem, ProfileMeta, StagedCornerstone, StagedRow, Store,
};
use serde_json::json;

/// A Glyph-style account id; tests assert it never leaks into displays or audit rows.
pub const GLYPH_ID: &str = "1029384756";
pub const FIRST_BUILD: &str = "STABLE-103-455";
pub const REIMPORT_BUILD: &str = "STABLE-103-460";

pub fn admin() -> Actor {
    Actor::Admin {
        uid: 1000,
        pid: 4242,
    }
}

pub fn server() -> Actor {
    Actor::Server { pid: 77 }
}

pub fn store() -> Store {
    Store::open_in_memory().unwrap()
}

/// A fresh store with one allow-listed account in state `never`.
pub fn store_with_account() -> (Store, AccountId) {
    let mut store = store();
    let id = store
        .accounts()
        .allow(admin(), GLYPH_ID, Some("Rick"))
        .unwrap()
        .id;
    (store, id)
}

pub fn character(class_id: u32, level: u32) -> Character {
    Character {
        class_id,
        level,
        xp: i64::from(level) * 1_000,
        prestige: level / 10,
        gear: Some(json!({ "weapon": format!("w{class_id}-{level}"), "slots": [level, class_id] })),
    }
}

pub fn item(slot: u32, bytes: &[u8]) -> InventoryItem {
    InventoryItem {
        slot,
        item_blob: Some(bytes.to_vec()),
    }
}

pub fn collectible(kind: &str, key: &str) -> CollectionEntry {
    CollectionEntry {
        kind: kind.into(),
        key: key.into(),
        unlocked_at: None,
    }
}

pub fn meta(active_class_id: u32) -> ProfileMeta {
    ProfileMeta {
        active_class_id: Some(active_class_id),
        extra: Some(json!({ "flux": 120 })),
    }
}

pub fn staged_cornerstone(fill: u8) -> StagedCornerstone {
    StagedCornerstone {
        voxel_blob: vec![fill; 64],
        fixtures: Some(json!({ "chest": fill })),
    }
}

/// The profile as the official server sends it on the first entrance.
pub fn official_profile_v1() -> Vec<StagedRow> {
    vec![
        StagedRow::Character(character(1, 10)),
        StagedRow::Character(character(2, 20)),
        StagedRow::Inventory(item(0, &[0xA0])),
        StagedRow::Inventory(item(1, &[0xB0])),
        StagedRow::Collection(collectible("mount", "m1")),
        StagedRow::ProfileMeta(meta(1)),
        StagedRow::Cornerstone(staged_cornerstone(1)),
    ]
}

/// The same account captured again later: progressed on official servers.
pub fn official_profile_v2() -> Vec<StagedRow> {
    vec![
        StagedRow::Character(character(1, 12)),
        StagedRow::Character(character(2, 25)),
        StagedRow::Character(character(3, 1)),
        StagedRow::Inventory(item(0, &[0xA0])),
        StagedRow::Inventory(item(1, &[0xB1])),
        StagedRow::Collection(collectible("mount", "m1")),
        StagedRow::Collection(collectible("mount", "m3")),
        StagedRow::ProfileMeta(meta(2)),
        StagedRow::Cornerstone(staged_cornerstone(3)),
    ]
}

pub fn import_state(store: &mut Store, account: AccountId) -> ImportState {
    store.accounts().get(account).unwrap().unwrap().import_state
}

pub fn audit_rows(store: &mut Store) -> Vec<AuditEntry> {
    store.audit().tail(usize::MAX, None).unwrap()
}

pub fn first_import(store: &mut Store, account: AccountId) {
    store
        .import()
        .stage(
            server(),
            account,
            ImportKind::First,
            Some(FIRST_BUILD),
            &official_profile_v1(),
        )
        .unwrap();
    store.import().apply_first(server(), account).unwrap();
}

/// Drives a fresh account (state `never`) to `target` through valid transitions only.
pub fn drive_to(store: &mut Store, account: AccountId, target: ImportState) {
    let path = [
        ImportState::Never,
        ImportState::Staged(ImportKind::First),
        ImportState::Imported,
        ImportState::Armed,
        ImportState::Staged(ImportKind::Reimport),
    ];
    let steps = path
        .iter()
        .position(|state| *state == target)
        .expect("target is on the path");
    for state in path.into_iter().take(steps + 1).skip(1) {
        match state {
            ImportState::Staged(ImportKind::First) => {
                store
                    .import()
                    .stage(
                        server(),
                        account,
                        ImportKind::First,
                        Some(FIRST_BUILD),
                        &official_profile_v1(),
                    )
                    .unwrap();
            }
            ImportState::Imported => {
                store.import().apply_first(server(), account).unwrap();
            }
            ImportState::Armed => store.import().arm(admin(), account).unwrap(),
            ImportState::Staged(ImportKind::Reimport) => {
                store
                    .import()
                    .stage(
                        server(),
                        account,
                        ImportKind::Reimport,
                        Some(REIMPORT_BUILD),
                        &official_profile_v2(),
                    )
                    .unwrap();
            }
            ImportState::Never => unreachable!("never is the starting state"),
        }
    }
    assert_eq!(import_state(store, account), target);
}

/// Apply options shorthand.
pub fn options(
    mode: libretrv_store::ApplyMode,
    include_cornerstone: bool,
    dry_run: bool,
) -> ApplyOptions {
    ApplyOptions {
        mode,
        include_cornerstone,
        dry_run,
    }
}
