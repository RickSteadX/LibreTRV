//! The admin re-import merge policy, dry runs, snapshots and profile hashes.

use libretrv_store::{
    AccountId, ApplyMode, ApplyReport, Character, ImportKind, ImportState, InventoryItem,
    ProfileMeta, StagedCornerstone, StagedRow, Store, StoreError, TableCounts,
};
use serde_json::{Value, json};

use crate::common::*;

fn counts(added: u32, replaced: u32, kept_local: u32, unchanged: u32) -> TableCounts {
    TableCounts {
        added,
        replaced,
        kept_local,
        unchanged,
    }
}

/// An account imported from v1, then played locally (class 1 levelled, a local-only unlock, a
/// local-only item, a new cornerstone revision), then armed and staged with v2.
fn played_and_restaged() -> (Store, AccountId) {
    let (mut store, account) = store_with_account();
    first_import(&mut store, account);
    store
        .profile()
        .upsert_character_local(account, &character(1, 15))
        .unwrap();
    store
        .profile()
        .upsert_collection_local(account, &collectible("mount", "local-only"))
        .unwrap();
    store
        .profile()
        .upsert_inventory_local(account, &item(2, &[0xC0]))
        .unwrap();
    assert_eq!(
        store
            .cornerstones()
            .save(account, 0, None, &[2; 64], Some(&json!({ "chest": 2 })))
            .unwrap(),
        2
    );
    store.import().arm(admin(), account).unwrap();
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
    (store, account)
}

fn restage(store: &mut Store, account: AccountId, rows: &[StagedRow]) {
    store.import().arm(admin(), account).unwrap();
    store
        .import()
        .stage(
            server(),
            account,
            ImportKind::Reimport,
            Some(REIMPORT_BUILD),
            rows,
        )
        .unwrap();
}

struct Case {
    mode: ApplyMode,
    include_cornerstone: bool,
    characters: TableCounts,
    cornerstones: TableCounts,
    cornerstone_revision: Option<u32>,
    /// Level of class 1 afterwards (15 = local progress kept, 12 = remote applied).
    class1_level: u32,
    /// Fill byte of the latest cornerstone afterwards (2 = local, 3 = remote).
    latest_cornerstone_fill: u8,
    revisions: Vec<u32>,
}

#[test]
fn merge_and_remote_wins_follow_the_policy_and_dry_runs_predict_them() {
    let cases = [
        Case {
            mode: ApplyMode::Merge,
            include_cornerstone: false,
            characters: counts(1, 1, 1, 0),
            cornerstones: counts(0, 0, 1, 0),
            cornerstone_revision: None,
            class1_level: 15,
            latest_cornerstone_fill: 2,
            revisions: vec![1, 2],
        },
        Case {
            mode: ApplyMode::RemoteWins,
            include_cornerstone: false,
            characters: counts(1, 2, 0, 0),
            cornerstones: counts(0, 0, 1, 0),
            cornerstone_revision: None,
            class1_level: 12,
            latest_cornerstone_fill: 2,
            revisions: vec![1, 2],
        },
        Case {
            mode: ApplyMode::RemoteWins,
            include_cornerstone: true,
            characters: counts(1, 2, 0, 0),
            cornerstones: counts(0, 1, 0, 0),
            cornerstone_revision: Some(3),
            class1_level: 12,
            latest_cornerstone_fill: 3,
            revisions: vec![1, 2, 3],
        },
    ];

    for case in cases {
        let label = format!(
            "mode={} include_cornerstone={}",
            case.mode, case.include_cornerstone
        );
        let (mut store, account) = played_and_restaged();
        let canonical_before = store.profile().canonical_json(account).unwrap();
        let hash_before = store.profile().hash(account).unwrap();
        let staged_before = store.import().staged(account).unwrap();
        let account_before = store.accounts().get(account).unwrap().unwrap();
        let snapshots_before = store.profile().snapshots(account).unwrap();
        let revisions_before = store.cornerstones().revisions(account).unwrap();
        let audit_before = audit_rows(&mut store);

        // Dry run: same report, nothing written but one audit row.
        let dry = store
            .import()
            .apply(
                admin(),
                account,
                options(case.mode, case.include_cornerstone, true),
            )
            .unwrap();
        assert_eq!(
            store.profile().canonical_json(account).unwrap(),
            canonical_before,
            "{label}"
        );
        assert_eq!(
            store.import().staged(account).unwrap(),
            staged_before,
            "{label}"
        );
        assert_eq!(
            store.accounts().get(account).unwrap().unwrap(),
            account_before,
            "{label}"
        );
        assert_eq!(
            store.profile().snapshots(account).unwrap(),
            snapshots_before,
            "{label}"
        );
        assert_eq!(
            store.cornerstones().revisions(account).unwrap(),
            revisions_before,
            "{label}"
        );
        let audit_after_dry = audit_rows(&mut store);
        assert_eq!(audit_after_dry.len(), audit_before.len() + 1, "{label}");
        assert_eq!(
            audit_after_dry[..audit_before.len()],
            audit_before[..],
            "{label}"
        );
        let dry_row = audit_after_dry.last().unwrap();
        assert_eq!(dry_row.action, "import.apply.dry_run");
        assert_eq!(dry_row.actor, admin());
        assert_eq!(
            dry_row.before_hash.as_deref(),
            Some(dry.before_hash.as_str())
        );
        assert_eq!(dry_row.after_hash.as_deref(), Some(dry.after_hash.as_str()));

        // Real apply.
        let report = store
            .import()
            .apply(
                admin(),
                account,
                options(case.mode, case.include_cornerstone, false),
            )
            .unwrap();
        assert_eq!(
            report, dry,
            "{label}: the dry run predicts the real apply exactly"
        );
        assert_eq!(report.characters, case.characters, "{label}");
        assert_eq!(report.inventory, counts(0, 1, 0, 1), "{label}");
        assert_eq!(report.collections, counts(1, 0, 0, 1), "{label}");
        assert_eq!(report.profile_meta, counts(0, 1, 0, 0), "{label}");
        assert_eq!(report.cornerstones, case.cornerstones, "{label}");
        assert_eq!(
            report.cornerstone_revision, case.cornerstone_revision,
            "{label}"
        );

        // Hashes and snapshot.
        assert_eq!(report.before_hash, hash_before, "{label}");
        assert_eq!(
            report.after_hash,
            store.profile().hash(account).unwrap(),
            "{label}"
        );
        assert!(report.changed(), "{label}");
        let snapshots = store.profile().snapshots(account).unwrap();
        assert_eq!(snapshots.len(), snapshots_before.len() + 1, "{label}");
        let snapshot = snapshots.last().unwrap();
        assert_eq!(snapshot.snapshot_json, canonical_before, "{label}");
        assert_eq!(snapshot.reason, "before import.apply");
        assert_eq!(snapshot.account_id, account);
        let apply_row = audit_rows(&mut store).pop().unwrap();
        assert_eq!(apply_row.action, "import.apply");
        assert_eq!(apply_row.before_hash.as_deref(), Some(hash_before.as_str()));
        assert_eq!(
            apply_row.after_hash.as_deref(),
            Some(report.after_hash.as_str())
        );
        assert!(
            apply_row
                .note
                .unwrap()
                .contains(&format!("snapshot {}", snapshot.id))
        );

        // State and staging.
        let after = store.accounts().get(account).unwrap().unwrap();
        assert_eq!(after.import_state, ImportState::Imported);
        assert_eq!(after.import_kind, Some(ImportKind::Reimport));
        assert_eq!(after.imported_from_build.as_deref(), Some(REIMPORT_BUILD));
        assert!(
            store.import().staged(account).unwrap().is_empty(),
            "{label}"
        );

        // Live rows.
        let profile = store.profile().load(account).unwrap();
        let characters: Vec<(u32, u32, bool)> = profile
            .characters
            .iter()
            .map(|row| (row.value.class_id, row.value.level, row.modified_locally))
            .collect();
        assert_eq!(
            characters,
            [
                (1, case.class1_level, case.mode == ApplyMode::Merge),
                (2, 25, false),
                (3, 1, false)
            ],
            "{label}"
        );
        assert_eq!(
            profile.characters[1].value,
            character(2, 25),
            "{label}: replaced row is the staged row"
        );
        let collections: Vec<(&str, bool)> = profile
            .collections
            .iter()
            .map(|row| (row.value.key.as_str(), row.modified_locally))
            .collect();
        assert_eq!(
            collections,
            [("local-only", true), ("m1", false), ("m3", false)],
            "{label}: local-only unlock kept"
        );
        let inventory: Vec<(u32, Option<Vec<u8>>, bool)> = profile
            .inventory
            .iter()
            .map(|row| {
                (
                    row.value.slot,
                    row.value.item_blob.clone(),
                    row.modified_locally,
                )
            })
            .collect();
        assert_eq!(
            inventory,
            [
                (0, Some(vec![0xA0]), false),
                (1, Some(vec![0xB1]), false),
                (2, Some(vec![0xC0]), true),
            ],
            "{label}: local-only item kept"
        );
        let meta = profile.meta.unwrap();
        assert_eq!(
            (meta.value.active_class_id, meta.modified_locally),
            (Some(2), false)
        );

        let latest = store.cornerstones().latest(account, 0).unwrap().unwrap();
        assert_eq!(
            latest.voxel_blob,
            vec![case.latest_cornerstone_fill; 64],
            "{label}"
        );
        let revisions: Vec<u32> = store
            .cornerstones()
            .revisions(account)
            .unwrap()
            .iter()
            .map(|revision| revision.revision)
            .collect();
        assert_eq!(revisions, case.revisions, "{label}: older revisions kept");
    }
}

#[test]
fn including_the_cornerstone_requires_remote_wins() {
    let (mut store, account) = played_and_restaged();
    let canonical_before = store.profile().canonical_json(account).unwrap();
    let audit_before = audit_rows(&mut store).len();
    for dry_run in [false, true] {
        let result =
            store
                .import()
                .apply(admin(), account, options(ApplyMode::Merge, true, dry_run));
        assert!(
            matches!(result, Err(StoreError::InvalidInput(_))),
            "{result:?}"
        );
    }
    assert_eq!(
        store.profile().canonical_json(account).unwrap(),
        canonical_before
    );
    assert_eq!(
        import_state(&mut store, account),
        ImportState::Staged(ImportKind::Reimport)
    );
    assert_eq!(audit_rows(&mut store).len(), audit_before);
    assert_eq!(
        store
            .cornerstones()
            .latest(account, 0)
            .unwrap()
            .unwrap()
            .revision,
        2
    );
}

#[test]
fn first_import_fills_an_empty_profile_and_snapshots_it_first() {
    let (mut store, account) = store_with_account();
    let empty_hash = store.profile().hash(account).unwrap();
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
    let report = store.import().apply_first(server(), account).unwrap();
    assert_eq!(report.characters, counts(2, 0, 0, 0));
    assert_eq!(report.inventory, counts(2, 0, 0, 0));
    assert_eq!(report.collections, counts(1, 0, 0, 0));
    assert_eq!(report.profile_meta, counts(1, 0, 0, 0));
    assert_eq!(report.cornerstones, counts(1, 0, 0, 0));
    assert_eq!(report.cornerstone_revision, Some(1));
    assert_eq!(report.before_hash, empty_hash);
    assert_ne!(report.after_hash, empty_hash);

    let snapshots = store.profile().snapshots(account).unwrap();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(
        snapshots[0].snapshot_json,
        r#"{"board_scores":[],"characters":[],"claims":[],"collections":[],"cornerstone":null,"entitlements":[],"format":7,"inventory":[],"items":[],"market_listings":[],"metrics":[],"profile_meta":null,"wallet":{"credits":0,"cubits":0}}"#
    );
    assert_eq!(snapshots[0].reason, "before import.apply_first");

    let profile = store.profile().load(account).unwrap();
    assert!(profile.characters.iter().all(|row| !row.modified_locally));
    assert_eq!(profile.characters[0].value, character(1, 10));
    let cornerstone = store.cornerstones().latest(account, 0).unwrap().unwrap();
    assert_eq!(
        (cornerstone.revision, cornerstone.voxel_blob),
        (1, vec![1; 64])
    );
    assert_eq!(cornerstone.fixtures, Some(json!({ "chest": 1 })));
}

#[test]
fn identical_restage_changes_nothing_in_either_mode() {
    let (mut store, account) = store_with_account();
    first_import(&mut store, account);
    let hash = store.profile().hash(account).unwrap();

    restage(&mut store, account, &official_profile_v1());
    let merge = store
        .import()
        .apply(admin(), account, options(ApplyMode::Merge, false, false))
        .unwrap();
    assert_eq!(merge.characters, counts(0, 0, 0, 2));
    assert_eq!(merge.inventory, counts(0, 0, 0, 2));
    assert_eq!(merge.collections, counts(0, 0, 0, 1));
    assert_eq!(merge.profile_meta, counts(0, 0, 0, 1));
    assert_eq!(merge.cornerstones, counts(0, 0, 1, 0));
    assert_eq!(
        (merge.before_hash.as_str(), merge.after_hash.as_str()),
        (hash.as_str(), hash.as_str())
    );
    assert!(!merge.changed());

    restage(&mut store, account, &official_profile_v1());
    let remote = store
        .import()
        .apply(
            admin(),
            account,
            options(ApplyMode::RemoteWins, true, false),
        )
        .unwrap();
    assert_eq!(remote.cornerstones, counts(0, 0, 0, 1));
    assert_eq!(
        remote.cornerstone_revision, None,
        "an identical cornerstone adds no revision"
    );
    assert_eq!(remote.after_hash, hash);
    assert!(!remote.changed());
    assert_eq!(store.cornerstones().revisions(account).unwrap().len(), 1);
    assert_eq!(store.profile().hash(account).unwrap(), hash);
}

#[test]
fn hash_changes_when_a_row_changes() {
    let (mut store, account) = store_with_account();
    first_import(&mut store, account);
    let mut rows = official_profile_v1();
    rows[1] = StagedRow::Character(character(2, 21));
    restage(&mut store, account, &rows);
    let report = store
        .import()
        .apply(admin(), account, options(ApplyMode::Merge, false, false))
        .unwrap();
    assert_eq!(report.characters, counts(0, 1, 0, 1));
    assert!(report.changed());
    assert_eq!(report.after_hash, store.profile().hash(account).unwrap());
}

#[test]
fn local_flag_is_part_of_the_row_merge_keeps_it_remote_wins_clears_it() {
    let (mut store, account) = store_with_account();
    first_import(&mut store, account);
    let imported_hash = store.profile().hash(account).unwrap();

    // A gameplay write of identical data still marks the row as locally owned.
    store
        .profile()
        .upsert_character_local(account, &character(1, 10))
        .unwrap();
    let local_hash = store.profile().hash(account).unwrap();
    assert_ne!(local_hash, imported_hash);

    restage(&mut store, account, &official_profile_v1());
    let merge = store
        .import()
        .apply(admin(), account, options(ApplyMode::Merge, false, false))
        .unwrap();
    assert_eq!(merge.characters, counts(0, 0, 1, 1));
    assert_eq!(merge.after_hash, local_hash);
    assert!(!merge.changed());

    restage(&mut store, account, &official_profile_v1());
    let remote = store
        .import()
        .apply(
            admin(),
            account,
            options(ApplyMode::RemoteWins, false, false),
        )
        .unwrap();
    assert_eq!(remote.characters, counts(0, 1, 0, 1));
    assert!(remote.changed());
    assert_eq!(
        remote.after_hash, imported_hash,
        "back to exactly the imported state"
    );
    assert!(!store.profile().load(account).unwrap().characters[0].modified_locally);
}

#[test]
fn a_slot_emptied_in_play_is_not_resurrected_by_merge() {
    let (mut store, account) = store_with_account();
    first_import(&mut store, account);
    store
        .profile()
        .upsert_inventory_local(
            account,
            &InventoryItem {
                slot: 1,
                item_blob: None,
            },
        )
        .unwrap();

    restage(&mut store, account, &official_profile_v1());
    let merge = store
        .import()
        .apply(admin(), account, options(ApplyMode::Merge, false, false))
        .unwrap();
    assert_eq!(merge.inventory, counts(0, 0, 1, 1));
    let slot = |store: &mut Store| {
        store.profile().load(account).unwrap().inventory[1]
            .value
            .item_blob
            .clone()
    };
    assert_eq!(slot(&mut store), None);

    restage(&mut store, account, &official_profile_v1());
    store
        .import()
        .apply(
            admin(),
            account,
            options(ApplyMode::RemoteWins, false, false),
        )
        .unwrap();
    assert_eq!(slot(&mut store), Some(vec![0xB0]));
}

#[test]
fn json_floats_and_nulls_read_back_exactly_so_identical_restages_change_nothing() {
    let (mut store, account) = store_with_account();
    // Floats that serde_json's default parser reads back one ULP off.
    let gear = json!({ "power": 1.0 / 11.0, "ratio": 99.999_200_001_066_67, "none": null });
    let fixtures = json!([
        { "kind": "chest", "pos": [0.1 + 0.2, 1.0 / 3.0, -2.5e-7], "rot": std::f64::consts::FRAC_1_SQRT_2 }
    ]);
    let rows = vec![
        StagedRow::Character(Character {
            gear: Some(gear.clone()),
            ..character(1, 10)
        }),
        StagedRow::Character(Character {
            gear: Some(Value::Null),
            ..character(2, 20)
        }),
        StagedRow::ProfileMeta(ProfileMeta {
            active_class_id: Some(1),
            extra: Some(json!({ "scale": 1.0 / 7.0 })),
        }),
        StagedRow::Cornerstone(StagedCornerstone {
            voxel_blob: vec![5; 16],
            fixtures: Some(fixtures.clone()),
        }),
    ];
    store
        .import()
        .stage(server(), account, ImportKind::First, None, &rows)
        .unwrap();
    store.import().apply_first(server(), account).unwrap();

    let profile = store.profile().load(account).unwrap();
    assert_eq!(profile.characters[0].value.gear, Some(gear));
    assert_eq!(
        profile.characters[1].value.gear, None,
        "a JSON null is stored as no value"
    );
    assert_eq!(
        store
            .cornerstones()
            .latest(account, 0)
            .unwrap()
            .unwrap()
            .fixtures,
        Some(fixtures)
    );
    let hash = store.profile().hash(account).unwrap();

    for (mode, include_cornerstone) in [(ApplyMode::Merge, false), (ApplyMode::RemoteWins, true)] {
        restage(&mut store, account, &rows);
        let report = store
            .import()
            .apply(admin(), account, options(mode, include_cornerstone, false))
            .unwrap();
        assert_eq!(report.characters, counts(0, 0, 0, 2), "{mode}");
        assert_eq!(report.profile_meta, counts(0, 0, 0, 1), "{mode}");
        assert_eq!(report.cornerstone_revision, None, "{mode}");
        assert!(!report.changed(), "{mode}: {report}");
    }
    assert_eq!(store.profile().hash(account).unwrap(), hash);
    assert_eq!(store.cornerstones().revisions(account).unwrap().len(), 1);

    // Gameplay writes read back exactly as written too.
    let local = Character {
        gear: Some(json!({ "power": 2.0 / 11.0 })),
        ..character(3, 1)
    };
    store
        .profile()
        .upsert_character_local(account, &local)
        .unwrap();
    assert_eq!(
        store.profile().load(account).unwrap().characters[2].value,
        local
    );
}

#[test]
fn report_display_summarises_non_empty_tables() {
    let report = ApplyReport {
        characters: counts(1, 2, 3, 4),
        cornerstones: counts(0, 0, 1, 0),
        cornerstone_revision: Some(7),
        ..ApplyReport::default()
    };
    assert_eq!(
        report.to_string(),
        "characters: added 1, replaced 2, kept_local 3, unchanged 4; \
         cornerstones: added 0, replaced 0, kept_local 1, unchanged 0; cornerstone revision 7"
    );
    assert_eq!(ApplyReport::default().to_string(), "no rows");
}
