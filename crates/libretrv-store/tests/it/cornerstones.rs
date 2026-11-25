//! Cornerstone revisions and retention.

use std::num::NonZeroU32;

use libretrv_store::{ApplyMode, ImportKind, StagedRow, Store, StoreOptions};
use serde_json::json;

use crate::common::*;

fn store_keeping(revisions: u32) -> Store {
    let mut options = StoreOptions::default();
    options.cornerstone_revisions_kept = NonZeroU32::new(revisions).unwrap();
    Store::open_in_memory_with(options).unwrap()
}

#[test]
fn saves_are_monotonic_revisions() {
    let (mut store, account) = store_with_account();
    assert_eq!(store.cornerstones().latest(account, 0).unwrap(), None);
    assert!(store.cornerstones().revisions(account).unwrap().is_empty());

    for expected in 1..=3u8 {
        let fixtures = json!({ "beds": expected });
        let revision = store
            .cornerstones()
            .save(
                account,
                0,
                None,
                &vec![expected; usize::from(expected) * 10],
                Some(&fixtures),
            )
            .unwrap();
        assert_eq!(revision, u32::from(expected));
    }
    let latest = store.cornerstones().latest(account, 0).unwrap().unwrap();
    assert_eq!((latest.account_id, latest.revision), (account, 3));
    assert_eq!(latest.voxel_blob, vec![3; 30]);
    assert_eq!(latest.fixtures, Some(json!({ "beds": 3 })));

    let second = store.cornerstones().get(account, 2).unwrap().unwrap();
    assert_eq!(second.voxel_blob, vec![2; 20]);
    assert_eq!(store.cornerstones().get(account, 9).unwrap(), None);

    let revisions: Vec<(u32, u64)> = store
        .cornerstones()
        .revisions(account)
        .unwrap()
        .iter()
        .map(|revision| (revision.revision, revision.voxel_len))
        .collect();
    assert_eq!(revisions, [(1, 10), (2, 20), (3, 30)]);
    assert_eq!(
        store.options().cornerstone_revisions_kept.get(),
        20,
        "default retention"
    );
}

#[test]
fn saves_prune_beyond_the_configured_retention_but_never_reuse_numbers() {
    let mut store = store_keeping(3);
    let account = store.accounts().allow(admin(), GLYPH_ID, None).unwrap().id;
    for fill in 1..=5u8 {
        store
            .cornerstones()
            .save(account, 0, None, &[fill], None)
            .unwrap();
    }
    let kept = |store: &mut Store| -> Vec<u32> {
        store
            .cornerstones()
            .revisions(account)
            .unwrap()
            .iter()
            .map(|revision| revision.revision)
            .collect()
    };
    assert_eq!(kept(&mut store), [3, 4, 5]);
    assert_eq!(
        store
            .cornerstones()
            .save(account, 0, None, &[6], None)
            .unwrap(),
        6
    );
    assert_eq!(kept(&mut store), [4, 5, 6]);
    assert_eq!(store.cornerstones().get(account, 3).unwrap(), None);
}

#[test]
fn each_slot_keeps_its_own_revisions_and_name() {
    let mut store = store_keeping(2);
    let account = store.accounts().allow(admin(), GLYPH_ID, None).unwrap().id;
    let save = |store: &mut Store, slot, over, fill| {
        let saved = store
            .cornerstones()
            .save(account, slot, over, &[fill], None);
        saved.unwrap()
    };
    assert_eq!(save(&mut store, 0, None, 1), 1);
    assert_eq!(save(&mut store, 1, None, 2), 2);
    // Over a revision of the slot: in place. Over another slot's: a new revision.
    assert_eq!(save(&mut store, 1, Some(2), 3), 2);
    assert_eq!(save(&mut store, 0, Some(2), 4), 3);
    // Slot 0 keeps its newest two, slot 1 its own; over a revision pruned: a new one.
    assert_eq!(save(&mut store, 0, None, 5), 4);
    assert_eq!(save(&mut store, 0, Some(1), 6), 5);
    let kept: Vec<(u32, u8)> = store
        .cornerstones()
        .revisions(account)
        .unwrap()
        .iter()
        .map(|revision| (revision.revision, revision.slot))
        .collect();
    assert_eq!(kept, [(2, 1), (4, 0), (5, 0)]);
    let slot_1 = store.cornerstones().latest(account, 1).unwrap().unwrap();
    assert_eq!((slot_1.revision, slot_1.voxel_blob), (2, vec![3]));

    store
        .cornerstones()
        .set_name(account, 2, Some("Castle"))
        .unwrap();
    store
        .cornerstones()
        .set_name(account, 3, Some("Farm"))
        .unwrap();
    store.cornerstones().set_name(account, 3, None).unwrap();
    let names = store.cornerstones().names(account).unwrap();
    assert_eq!(names, [(2, "Castle".to_owned())].into());
}

#[test]
fn an_imported_cornerstone_never_prunes_local_revisions() {
    let mut store = store_keeping(1);
    let account = store.accounts().allow(admin(), GLYPH_ID, None).unwrap().id;
    store
        .import()
        .stage(
            server(),
            account,
            ImportKind::First,
            None,
            &official_profile_v1(),
        )
        .unwrap();
    store.import().apply_first(server(), account).unwrap();
    assert_eq!(
        store
            .cornerstones()
            .save(account, 0, None, &[2; 8], None)
            .unwrap(),
        2
    );
    let local: Vec<u32> = store
        .cornerstones()
        .revisions(account)
        .unwrap()
        .iter()
        .map(|r| r.revision)
        .collect();
    assert_eq!(local, [2], "gameplay saves apply the retention");

    store.import().arm(admin(), account).unwrap();
    store
        .import()
        .stage(
            server(),
            account,
            ImportKind::Reimport,
            None,
            &[StagedRow::Cornerstone(staged_cornerstone(9))],
        )
        .unwrap();
    let report = store
        .import()
        .apply(
            admin(),
            account,
            options(ApplyMode::RemoteWins, true, false),
        )
        .unwrap();
    assert_eq!(report.cornerstone_revision, Some(3));
    let after: Vec<u32> = store
        .cornerstones()
        .revisions(account)
        .unwrap()
        .iter()
        .map(|r| r.revision)
        .collect();
    assert_eq!(after, [2, 3], "the superseded local revision is kept");
    assert_eq!(
        store
            .cornerstones()
            .latest(account, 0)
            .unwrap()
            .unwrap()
            .voxel_blob,
        vec![9; 64]
    );
}
