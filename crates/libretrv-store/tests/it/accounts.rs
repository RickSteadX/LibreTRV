//! The allow-list and how account identities are kept out of displays and the audit log.

use libretrv_store::{AccountId, CollectionEntry, ImportState, StoreError};
use serde_json::json;

use crate::common::*;

#[test]
fn allow_reenables_same_account() {
    let mut store = store();
    let created = store
        .accounts()
        .allow(admin(), GLYPH_ID, Some("Rick"))
        .unwrap();
    assert!(created.allowed);
    assert_eq!(created.import_state, ImportState::Never);
    assert_eq!(created.display_name.as_deref(), Some("Rick"));
    assert_eq!(created.glyph_account_id(), GLYPH_ID);

    let denied = store.accounts().deny(admin(), created.id).unwrap();
    assert!(!denied.allowed);
    assert_eq!(
        denied.import_state,
        ImportState::Never,
        "deny keeps the data and import state"
    );

    let again = store.accounts().allow(admin(), GLYPH_ID, None).unwrap();
    assert_eq!(again.id, created.id);
    assert!(again.allowed);
    assert_eq!(
        again.display_name.as_deref(),
        Some("Rick"),
        "no name given keeps the old one"
    );
    assert_eq!(again.created_at, created.created_at);

    let renamed = store
        .accounts()
        .allow(admin(), GLYPH_ID, Some("Rickstead"))
        .unwrap();
    assert_eq!(renamed.display_name.as_deref(), Some("Rickstead"));

    let friend = store
        .accounts()
        .allow(admin(), "5647382910", Some("Friend"))
        .unwrap();
    assert_ne!(friend.id, created.id);
    let listed: Vec<AccountId> = store
        .accounts()
        .list()
        .unwrap()
        .iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(listed, [created.id, friend.id]);
    assert_eq!(
        store.accounts().get(friend.id).unwrap().as_ref(),
        Some(&friend)
    );
    assert_eq!(
        store
            .accounts()
            .find_by_glyph_id(GLYPH_ID)
            .unwrap()
            .map(|a| a.id),
        Some(created.id)
    );
    assert_eq!(store.accounts().find_by_glyph_id("0000").unwrap(), None);
    assert_eq!(store.accounts().get(AccountId(99)).unwrap(), None);

    let notes: Vec<_> = audit_rows(&mut store)
        .into_iter()
        .filter(|row| row.target.as_deref() == Some(format!("account:{}", created.id).as_str()))
        .map(|row| (row.action, row.note.unwrap_or_default()))
        .collect();
    assert_eq!(
        notes,
        [
            (
                "account.allow".to_owned(),
                "created; glyph ***4756".to_owned()
            ),
            ("account.deny".to_owned(), "denied".to_owned()),
            (
                "account.allow".to_owned(),
                "re-enabled; glyph ***4756".to_owned()
            ),
            (
                "account.allow".to_owned(),
                "already allowed; glyph ***4756".to_owned()
            ),
        ]
    );
}

#[test]
fn glyph_id_masked_in_output() {
    let mut store = store();
    let account = store
        .accounts()
        .allow(admin(), GLYPH_ID, Some("Rick"))
        .unwrap();
    assert_eq!(account.masked_glyph_id(), "***4756");

    let display = account.to_string();
    let debug = format!("{account:?}");
    let pretty = format!("{account:#?}");
    assert_eq!(
        display,
        format!("account {} (***4756) \"Rick\"", account.id)
    );
    for text in [&display, &debug, &pretty] {
        assert!(!text.contains(GLYPH_ID), "glyph id leaked: {text}");
        assert!(text.contains("***4756"), "masked id missing: {text}");
    }

    let denied = store.accounts().deny(admin(), account.id).unwrap();
    assert!(denied.to_string().ends_with("[denied]"));
}

#[test]
fn audit_rows_mask_glyph_id() {
    let (mut store, account) = store_with_account();
    first_import(&mut store, account);
    store.import().arm(admin(), account).unwrap();
    store.import().cancel(admin(), account).unwrap();
    store.accounts().deny(admin(), account).unwrap();
    for row in audit_rows(&mut store) {
        let text = format!("{row:?}");
        assert!(!text.contains(GLYPH_ID), "glyph id in audit row: {text}");
    }
}

#[test]
fn invalid_input_and_unknown_accounts() {
    let mut store = store();
    for bad in ["", "12 34", "12\t34"] {
        let result = store.accounts().allow(admin(), bad, None);
        assert!(
            matches!(result, Err(StoreError::InvalidInput(_))),
            "{bad:?}: {result:?}"
        );
    }
    // Display names are displayed, so an email (as found in the login ticket) is refused.
    for bad_name in ["rick@example.com", "", "Rick\nforged"] {
        let err = store
            .accounts()
            .allow(admin(), GLYPH_ID, Some(bad_name))
            .unwrap_err();
        assert!(
            matches!(err, StoreError::InvalidInput(_)),
            "{bad_name:?}: {err:?}"
        );
        if !bad_name.is_empty() {
            assert!(
                !err.to_string().contains(bad_name),
                "the refused name is not echoed: {err}"
            );
        }
    }
    assert!(store.accounts().list().unwrap().is_empty());
    assert!(audit_rows(&mut store).is_empty());

    let ghost = AccountId(7);
    assert!(
        matches!(store.accounts().deny(admin(), ghost), Err(StoreError::AccountNotFound(id)) if id == ghost)
    );
    assert!(matches!(
        store.profile().load(ghost),
        Err(StoreError::AccountNotFound(_))
    ));
    assert!(matches!(
        store.profile().upsert_character_local(ghost, &character(1, 1)),
        Err(StoreError::AccountNotFound(id)) if id == ghost
    ));
    assert!(matches!(
        store
            .profile()
            .upsert_inventory_local(ghost, &item(0, &[1])),
        Err(StoreError::AccountNotFound(_))
    ));
    assert!(matches!(
        store
            .profile()
            .upsert_collection_local(ghost, &collectible("mount", "m")),
        Err(StoreError::AccountNotFound(_))
    ));
    assert!(matches!(
        store.profile().upsert_profile_meta_local(ghost, &meta(1)),
        Err(StoreError::AccountNotFound(_))
    ));
    assert!(matches!(
        store.cornerstones().save(ghost, 0, None, &[1], None),
        Err(StoreError::AccountNotFound(id)) if id == ghost
    ));
}

#[test]
fn local_upserts_mark_and_validate() {
    let (mut store, account) = store_with_account();
    store
        .profile()
        .upsert_character_local(account, &character(4, 9))
        .unwrap();
    store
        .profile()
        .upsert_character_local(account, &character(4, 10))
        .unwrap();
    store
        .profile()
        .upsert_profile_meta_local(account, &meta(4))
        .unwrap();
    let profile = store.profile().load(account).unwrap();
    assert_eq!(profile.characters.len(), 1);
    assert_eq!(profile.characters[0].value, character(4, 10));
    assert!(profile.characters[0].modified_locally);
    assert!(profile.meta.unwrap().modified_locally);

    let mut negative = character(5, 1);
    negative.xp = -1;
    assert!(matches!(
        store.profile().upsert_character_local(account, &negative),
        Err(StoreError::InvalidInput(_))
    ));
    let unnamed = CollectionEntry {
        kind: "mount".into(),
        key: String::new(),
        unlocked_at: None,
    };
    let nul_key = collectible("mount", "\0m");
    // Written with a sign, a negative year would make the whole profile unreadable.
    let ancient = CollectionEntry {
        unlocked_at: Some(time::macros::datetime!(-0001-06-01 0:00 UTC)),
        ..collectible("mount", "m")
    };
    for bad in [unnamed, nul_key, ancient] {
        assert!(
            matches!(
                store.profile().upsert_collection_local(account, &bad),
                Err(StoreError::InvalidInput(_))
            ),
            "{bad:?}"
        );
    }
    assert!(
        store
            .profile()
            .load(account)
            .unwrap()
            .collections
            .is_empty()
    );
}

#[test]
fn lone_reads_agree_with_the_profile() {
    let (mut store, account) = store_with_account();
    assert!(store.profile().is_blank(account).unwrap());
    assert_eq!(store.profile().active_class(account).unwrap(), None);
    let extras = [("zq_a", &json!({"x": [1.5]})), ("zq_b", &json!(null))];
    store.profile().set_extras(account, &extras).unwrap();
    assert!(store.profile().is_blank(account).unwrap());
    store.profile().set_active_class_local(account, 4).unwrap();
    store
        .profile()
        .upsert_character_local(account, &character(4, 9))
        .unwrap();

    let mut profiles = store.profile();
    let whole = profiles.load(account).unwrap();
    assert_eq!(profiles.characters(account).unwrap(), [character(4, 9)]);
    assert_eq!(whole.characters[0].value, character(4, 9));
    let meta = whole.meta.unwrap();
    assert!(meta.modified_locally);
    assert_eq!(meta.value.active_class_id, Some(4));
    assert_eq!(profiles.active_class(account).unwrap(), Some(4));
    for (key, value) in extras {
        assert_eq!(meta.value.extra.as_ref().unwrap()[key], *value);
        assert_eq!(profiles.extra(account, key).unwrap().as_ref(), Some(value));
    }
    assert_eq!(profiles.extra(account, "zq_c").unwrap(), None);
    assert!(!profiles.is_blank(account).unwrap());
    let ghost = AccountId(99);
    assert!(profiles.active_class(ghost).is_err());
    assert!(profiles.set_active_class_local(ghost, 1).is_err());
}
