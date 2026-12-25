//! Held items (`items`, schema version 5): writes, loads, a restart and the profile's reset.

use libretrv_store::{AccountId, ItemRow, StoreError};
use serde_json::json;

use crate::common::*;

/// The bag's registry index, as libretrv-world names it.
const BAG: u32 = 203;
/// The gem inventory's registry index.
const GEMS: u32 = 364;

fn row(container: u32, slot: u32, prefab: &str, count: u32) -> ItemRow {
    ItemRow {
        container,
        slot,
        prefab: prefab.into(),
        count,
        data: None,
    }
}

/// A rolled piece's data, made up.
fn rolled() -> serde_json::Value {
    json!({ "gear": { "rarity": 7, "level": 2, "rolls": [], "stats": [], "look": null } })
}

#[test]
fn slots_round_trip_by_container() {
    let (mut store, account) = store_with_account();
    assert!(store.items().load(account).unwrap().is_empty());
    let hat = ItemRow {
        data: Some(rolled()),
        ..row(BAG, 4, "equipment/zq_hat", 1)
    };
    let gem = row(GEMS, 0x2_0003, "item/gem/zq_gem", 1);
    store
        .items()
        .write(
            account,
            &[
                row(BAG, 0, "item/zq_potion", 9_999),
                hat.clone(),
                gem.clone(),
            ],
            &[],
        )
        .unwrap();
    assert_eq!(
        store.items().load(account).unwrap(),
        [
            row(BAG, 0, "item/zq_potion", 9_999),
            hat.clone(),
            gem.clone()
        ]
    );
    // A slot written again holds what it holds now; an emptied one has no row; emptying a slot
    // without a row changes nothing.
    store
        .items()
        .write(
            account,
            &[row(BAG, 0, "item/zq_potion", 12)],
            &[(BAG, 4), (BAG, 77)],
        )
        .unwrap();
    assert_eq!(
        store.items().load(account).unwrap(),
        [row(BAG, 0, "item/zq_potion", 12), gem]
    );
    // A slot both filled and emptied in one write ends up empty.
    store.items().write(account, &[hat], &[(BAG, 4)]).unwrap();
    assert_eq!(store.items().load(account).unwrap().len(), 2);
}

#[test]
fn a_bad_row_writes_nothing() {
    let (mut store, account) = store_with_account();
    let good = row(BAG, 0, "item/zq_potion", 1);
    for bad in [
        row(BAG, 1, "", 1),
        row(BAG, 1, "item/zq\npotion", 1),
        row(BAG, 1, &"x".repeat(257), 1),
        row(BAG, 1, "item/zq_potion", 0),
        row(0, 1, "item/zq_potion", 1),
    ] {
        let error = store
            .items()
            .write(account, &[good.clone(), bad], &[])
            .unwrap_err();
        assert!(matches!(error, StoreError::InvalidInput(_)), "{error}");
    }
    assert!(store.items().load(account).unwrap().is_empty());
    assert!(matches!(
        store.items().write(AccountId(99), &[good], &[]),
        Err(StoreError::AccountNotFound(AccountId(99)))
    ));
    assert!(matches!(
        store.items().load(AccountId(99)),
        Err(StoreError::AccountNotFound(AccountId(99)))
    ));
}

#[test]
fn items_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let account;
    let rows = vec![
        row(BAG, 2, "item/zq_potion", 3),
        ItemRow {
            data: Some(rolled()),
            ..row(BAG, 5, "equipment/zq_hat", 1)
        },
    ];
    {
        let mut store = libretrv_store::Store::open(&path).unwrap();
        account = store
            .accounts()
            .allow(admin(), GLYPH_ID, Some("Rick"))
            .unwrap()
            .id;
        store.items().write(account, &rows, &[]).unwrap();
    }
    let mut store = libretrv_store::Store::open(&path).unwrap();
    assert_eq!(store.items().load(account).unwrap(), rows);
}

#[test]
fn reset_snapshots_then_removes() {
    let (mut store, account) = store_with_account();
    let other = store
        .accounts()
        .allow(admin(), "5647382910", Some("Other"))
        .unwrap()
        .id;
    let rows = [
        row(BAG, 0, "item/zq_potion", 3),
        row(BAG, 1, "item/zq_scroll", 1),
    ];
    store.items().write(account, &rows, &[]).unwrap();
    store.items().write(other, &rows[..1], &[]).unwrap();
    let profile = store.profile().load(account).unwrap();
    assert_eq!(profile.items, rows);
    assert!(!profile.is_empty());
    let before = store.profile().canonical_json(account).unwrap();
    assert!(
        before.contains("item/zq_scroll"),
        "the items are in the profile"
    );
    let report = store.profile().reset(admin(), account).unwrap();
    assert_eq!(report.items, 2);
    assert_eq!(report.removed(), 2);
    assert!(store.items().load(account).unwrap().is_empty());
    assert!(store.profile().load(account).unwrap().is_empty());
    let snapshot = store.profile().snapshots(account).unwrap().pop().unwrap();
    assert_eq!(snapshot.id, report.snapshot);
    assert_eq!(snapshot.snapshot_json, before);
    assert!(report.to_string().contains("items 2"));
    // Another account's items stay.
    assert_eq!(store.items().load(other).unwrap(), rows[..1]);
}

#[test]
fn ledger_prune_goes_in_parts() {
    let (mut store, account) = store_with_account();
    for slot in 0..3 {
        let rows = [row(BAG, slot, "item/zq_potion", 1)];
        store.items().write(account, &rows, &[]).unwrap();
    }
    assert_eq!(store.ledger().prune(1, 2).unwrap(), 0, "none is a day old");
    assert_eq!(store.ledger().prune(0, 2).unwrap(), 2);
    assert_eq!(store.ledger().prune(0, 2).unwrap(), 1);
}
