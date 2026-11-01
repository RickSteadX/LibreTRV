//! `Profiles::reset`: the wipe of an account's profile (docs/showcase.md, P3).

use trove_store::{AccountId, CLASS_COLLECTION, ImportState, RESET_ACTION, StoreError};

use crate::common::*;

#[test]
fn reset_snapshots_wipes_the_profile_audits_and_keeps_the_cornerstone() {
    let (mut store, account) = store_with_account();
    first_import(&mut store, account);
    store
        .profile()
        .grant_class_local(account, "gunslinger")
        .unwrap();
    store
        .cornerstones()
        .save(account, 0, None, &[7; 64], None)
        .unwrap();
    // Another account's rows stay as they are.
    let other = store
        .accounts()
        .allow(admin(), "5647382910", Some("Other"))
        .unwrap()
        .id;
    store.profile().grant_class_local(other, "knight").unwrap();
    store
        .profile()
        .upsert_profile_meta_local(other, &meta(3))
        .unwrap();
    let other_before = store.profile().canonical_json(other).unwrap();

    let before = store.profile().load(account).unwrap();
    assert!(!before.is_empty());
    let canonical_before = store.profile().canonical_json(account).unwrap();
    let hash_before = store.profile().hash(account).unwrap();
    let cornerstone = store.cornerstones().latest(account, 0).unwrap().unwrap();

    let report = store.profile().reset(admin(), account).unwrap();
    assert_eq!(report.characters, before.characters.len() as u64);
    assert_eq!(report.inventory, before.inventory.len() as u64);
    assert_eq!(report.collections, before.collections.len() as u64);
    assert_eq!(report.profile_meta, 1);
    assert_eq!(
        report.removed(),
        report.characters + report.inventory + 1 + report.collections
    );
    assert_eq!(report.before_hash, hash_before);
    assert_eq!(report.after_hash, store.profile().hash(account).unwrap());
    assert_ne!(report.before_hash, report.after_hash);

    // Every profile row is gone, owned classes included; the cornerstone and the import state
    // stay.
    assert!(store.profile().load(account).unwrap().is_empty());
    assert!(store.profile().owned_classes(account).unwrap().is_empty());
    assert_eq!(
        store.cornerstones().latest(account, 0).unwrap().unwrap(),
        cornerstone
    );
    assert_eq!(import_state(&mut store, account), ImportState::Imported);
    assert_eq!(store.profile().canonical_json(other).unwrap(), other_before);
    assert_eq!(
        store.profile().owned_classes(other).unwrap(),
        ["knight".to_owned()]
    );

    // The snapshot holds the profile as it was.
    let snapshots = store.profile().snapshots(account).unwrap();
    let snapshot = snapshots.last().unwrap();
    assert_eq!(snapshot.id, report.snapshot);
    assert_eq!(snapshot.reason, "before account.reset_profile");
    assert_eq!(snapshot.snapshot_json, canonical_before);
    assert!(snapshot.snapshot_json.contains(CLASS_COLLECTION));

    // One audit row, by local id, with the hashes.
    let rows = audit_rows(&mut store);
    let row = rows.last().unwrap();
    assert_eq!(row.action, RESET_ACTION);
    assert_eq!(row.actor, admin());
    assert_eq!(
        row.target.as_deref(),
        Some(format!("account:{}", account.0).as_str())
    );
    assert_eq!(
        row.before_hash.as_deref(),
        Some(report.before_hash.as_str())
    );
    assert_eq!(row.after_hash.as_deref(), Some(report.after_hash.as_str()));
    let note = row.note.as_deref().unwrap();
    assert!(
        note.contains(&format!("snapshot {}", report.snapshot)),
        "{note}"
    );
    assert!(!note.contains(GLYPH_ID), "{note}");

    // A second reset finds nothing to remove, and still snapshots and audits.
    let again = store.profile().reset(admin(), account).unwrap();
    assert_eq!(again.removed(), 0);
    assert_eq!(again.before_hash, again.after_hash);
    assert_eq!(
        store.profile().snapshots(account).unwrap().len(),
        snapshots.len() + 1
    );
    assert_eq!(audit_rows(&mut store).len(), rows.len() + 1);
}

#[test]
fn reset_of_an_unknown_account_writes_nothing() {
    let mut store = store();
    let error = store.profile().reset(admin(), AccountId(99)).unwrap_err();
    assert!(
        matches!(error, StoreError::AccountNotFound(AccountId(99))),
        "{error}"
    );
    assert!(audit_rows(&mut store).is_empty());
}
