//! Every valid and invalid transition of the import state machine, exercised through the store.

use time::macros::datetime;
use trove_store::{
    AccountId, ApplyMode, ApplyOptions, CollectionEntry, ImportAction, ImportKind, ImportState,
    StagedRow, Store, StoreError,
};

use crate::common::*;

const STATES: [ImportState; 5] = [
    ImportState::Never,
    ImportState::Staged(ImportKind::First),
    ImportState::Imported,
    ImportState::Armed,
    ImportState::Staged(ImportKind::Reimport),
];

const ACTIONS: [ImportAction; 7] = [
    ImportAction::Stage(ImportKind::First),
    ImportAction::Stage(ImportKind::Reimport),
    ImportAction::ApplyFirst,
    ImportAction::Arm,
    ImportAction::Apply,
    ImportAction::Cancel,
    ImportAction::Skip,
];

/// The documented edges (docs/03 §2.7 and the module docs), written out independently of the
/// implementation: (from, action, to, audit action).
const VALID: [(ImportState, ImportAction, ImportState, &str); 8] = [
    (
        ImportState::Never,
        ImportAction::Stage(ImportKind::First),
        ImportState::Staged(ImportKind::First),
        "import.stage",
    ),
    (
        ImportState::Never,
        ImportAction::Skip,
        ImportState::Imported,
        "import.skip",
    ),
    (
        ImportState::Staged(ImportKind::First),
        ImportAction::ApplyFirst,
        ImportState::Imported,
        "import.apply_first",
    ),
    (
        ImportState::Imported,
        ImportAction::Arm,
        ImportState::Armed,
        "import.arm",
    ),
    (
        ImportState::Armed,
        ImportAction::Stage(ImportKind::Reimport),
        ImportState::Staged(ImportKind::Reimport),
        "import.stage",
    ),
    (
        ImportState::Staged(ImportKind::Reimport),
        ImportAction::Apply,
        ImportState::Imported,
        "import.apply",
    ),
    (
        ImportState::Armed,
        ImportAction::Cancel,
        ImportState::Imported,
        "import.cancel",
    ),
    (
        ImportState::Staged(ImportKind::Reimport),
        ImportAction::Cancel,
        ImportState::Imported,
        "import.cancel",
    ),
];

fn rows_for(action: ImportAction) -> Vec<StagedRow> {
    match action {
        ImportAction::Stage(ImportKind::First) => official_profile_v1(),
        _ => official_profile_v2(),
    }
}

/// Performs `action` with the actor troved would use for it.
fn perform(store: &mut Store, account: AccountId, action: ImportAction) -> Result<(), StoreError> {
    match action {
        ImportAction::Stage(kind) => store
            .import()
            .stage(
                server(),
                account,
                kind,
                Some(REIMPORT_BUILD),
                &rows_for(action),
            )
            .map(drop),
        ImportAction::ApplyFirst => store.import().apply_first(server(), account).map(drop),
        ImportAction::Arm => store.import().arm(admin(), account),
        ImportAction::Apply => store
            .import()
            .apply(admin(), account, ApplyOptions::default())
            .map(drop),
        ImportAction::Cancel => store.import().cancel(admin(), account),
        ImportAction::Skip => store.import().skip(admin(), account),
    }
}

#[test]
fn every_state_action_pair_behaves_as_documented() {
    let mut checked = 0;
    for from in STATES {
        for action in ACTIONS {
            let (mut store, account) = store_with_account();
            drive_to(&mut store, account, from);
            let audit_before = audit_rows(&mut store);
            let staged_before = store.import().staged(account).unwrap();
            let hash_before = store.profile().hash(account).unwrap();

            let result = perform(&mut store, account, action);
            let audit_after = audit_rows(&mut store);

            match VALID.iter().find(|(f, a, _, _)| *f == from && *a == action) {
                Some((_, _, to, audit_action)) => {
                    assert!(
                        result.is_ok(),
                        "{from} --{action}--> should succeed: {result:?}"
                    );
                    assert_eq!(
                        import_state(&mut store, account),
                        *to,
                        "{from} --{action}-->"
                    );
                    assert_eq!(
                        audit_after.len(),
                        audit_before.len() + 1,
                        "{from} --{action}--> audit rows"
                    );
                    let row = audit_after.last().unwrap();
                    assert_eq!(row.action, *audit_action);
                    assert_eq!(
                        row.target.as_deref(),
                        Some(format!("account:{account}").as_str())
                    );
                    let expected_actor = if action.is_admin_only() {
                        admin()
                    } else {
                        server()
                    };
                    assert_eq!(row.actor, expected_actor);
                    let staged = store.import().staged(account).unwrap();
                    match to {
                        ImportState::Staged(_) => assert_eq!(staged, rows_for(action)),
                        _ => assert!(
                            staged.is_empty(),
                            "{from} --{action}--> leaves staging empty"
                        ),
                    }
                }
                None => {
                    match result {
                        Err(StoreError::InvalidTransition {
                            account: failed,
                            from: reported,
                            action: rejected,
                        }) => {
                            assert_eq!((failed, reported, rejected), (account, from, action));
                        }
                        other => panic!("{from} --{action}--> should be rejected, got {other:?}"),
                    }
                    assert_eq!(
                        import_state(&mut store, account),
                        from,
                        "rejected action changes nothing"
                    );
                    assert_eq!(
                        audit_after, audit_before,
                        "rejected action writes no audit row"
                    );
                    assert_eq!(store.import().staged(account).unwrap(), staged_before);
                    assert_eq!(store.profile().hash(account).unwrap(), hash_before);
                }
            }
            checked += 1;
        }
    }
    assert_eq!(checked, STATES.len() * ACTIONS.len());
}

#[test]
fn re_import_actions_require_an_admin_actor() {
    for from in STATES {
        for action in [
            ImportAction::Arm,
            ImportAction::Apply,
            ImportAction::Cancel,
            ImportAction::Skip,
        ] {
            let (mut store, account) = store_with_account();
            drive_to(&mut store, account, from);
            let audit_before = audit_rows(&mut store).len();
            let result = match action {
                ImportAction::Arm => store.import().arm(server(), account),
                ImportAction::Apply => store
                    .import()
                    .apply(server(), account, ApplyOptions::default())
                    .map(drop),
                ImportAction::Skip => store.import().skip(server(), account),
                _ => store.import().cancel(server(), account),
            };
            assert!(
                matches!(result, Err(StoreError::AdminRequired { action: a, .. }) if a == action),
                "{from} --{action}--> by the server: {result:?}"
            );
            assert_eq!(import_state(&mut store, account), from);
            assert_eq!(audit_rows(&mut store).len(), audit_before);
        }
    }
}

#[test]
fn dry_run_is_allowed_only_where_apply_is_and_never_moves_the_state() {
    for from in STATES {
        let (mut store, account) = store_with_account();
        drive_to(&mut store, account, from);
        let result = store
            .import()
            .apply(admin(), account, options(ApplyMode::Merge, false, true));
        if from == ImportState::Staged(ImportKind::Reimport) {
            assert!(result.is_ok(), "{result:?}");
            assert_eq!(
                audit_rows(&mut store).last().unwrap().action,
                "import.apply.dry_run"
            );
        } else {
            assert!(
                matches!(result, Err(StoreError::InvalidTransition { .. })),
                "{from}: {result:?}"
            );
        }
        assert_eq!(import_state(&mut store, account), from);
    }
}

#[test]
fn applies_record_kind_time_and_build() {
    let (mut store, account) = store_with_account();
    let fresh = store.accounts().get(account).unwrap().unwrap();
    assert_eq!(fresh.import_kind, None);
    assert_eq!(fresh.imported_at, None);
    assert!(fresh.import_state.relays_next_login());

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
    let first = store.accounts().get(account).unwrap().unwrap();
    assert_eq!(first.import_state, ImportState::Imported);
    assert_eq!(first.import_kind, Some(ImportKind::First));
    assert_eq!(first.imported_from_build.as_deref(), Some(FIRST_BUILD));
    assert!(first.imported_at.is_some());
    assert!(!first.import_state.relays_next_login());

    store.import().arm(admin(), account).unwrap();
    assert!(import_state(&mut store, account).relays_next_login());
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
    store.import().cancel(admin(), account).unwrap();
    let cancelled = store.accounts().get(account).unwrap().unwrap();
    assert_eq!(
        cancelled.import_kind,
        Some(ImportKind::First),
        "cancel keeps the last applied import"
    );
    assert_eq!(cancelled.imported_from_build.as_deref(), Some(FIRST_BUILD));
    assert_eq!(cancelled.imported_at, first.imported_at);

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
    store
        .import()
        .apply(admin(), account, ApplyOptions::default())
        .unwrap();
    let reimported = store.accounts().get(account).unwrap().unwrap();
    assert_eq!(reimported.import_kind, Some(ImportKind::Reimport));
    assert_eq!(
        reimported.imported_from_build.as_deref(),
        Some(REIMPORT_BUILD)
    );
    assert!(reimported.imported_at >= first.imported_at);
}

#[test]
fn staging_is_validated_before_anything_is_written() {
    let (mut store, account) = store_with_account();
    let empty = store
        .import()
        .stage(server(), account, ImportKind::First, None, &[]);
    assert!(
        matches!(empty, Err(StoreError::InvalidStaging(_))),
        "{empty:?}"
    );

    let duplicate = [
        StagedRow::Character(character(1, 1)),
        StagedRow::Character(character(1, 2)),
    ];
    let result = store
        .import()
        .stage(server(), account, ImportKind::First, None, &duplicate);
    assert!(
        matches!(result, Err(StoreError::InvalidStaging(_))),
        "{result:?}"
    );

    assert_eq!(import_state(&mut store, account), ImportState::Never);
    assert!(store.import().staged(account).unwrap().is_empty());
    assert_eq!(
        audit_rows(&mut store).len(),
        1,
        "only the account.allow row"
    );
}

/// `staged(first)` has no exit but `apply_first`, so `stage` must refuse anything that could not
/// be applied or read back later.
#[test]
fn rows_that_could_not_be_stored_or_read_back_are_refused_at_stage() {
    let (mut store, account) = store_with_account();
    let unreadable = [
        CollectionEntry {
            unlocked_at: Some(datetime!(-0001-06-01 0:00 UTC)),
            ..collectible("mount", "ancient")
        },
        CollectionEntry {
            unlocked_at: Some(datetime!(9999-12-31 23:00 -02:00)),
            ..collectible("mount", "future")
        },
        collectible("mount", "\0hidden"),
        collectible("\0", "m9"),
    ];
    for bad in unreadable {
        let mut rows = official_profile_v1();
        rows.push(StagedRow::Collection(bad.clone()));
        let result = store
            .import()
            .stage(server(), account, ImportKind::First, None, &rows);
        assert!(
            matches!(result, Err(StoreError::InvalidStaging(_))),
            "{bad:?}: {result:?}"
        );
        assert_eq!(import_state(&mut store, account), ImportState::Never);
        assert!(store.import().staged(account).unwrap().is_empty());
        assert!(store.profile().load(account).unwrap().is_empty());
    }
    assert_eq!(
        audit_rows(&mut store).len(),
        1,
        "only the account.allow row"
    );

    // The edge years themselves are storable, and staging leaves the live profile untouched.
    let mut rows = official_profile_v1();
    rows.push(StagedRow::Collection(CollectionEntry {
        unlocked_at: Some(datetime!(0000-01-01 0:00 UTC)),
        ..collectible("mount", "year-zero")
    }));
    store
        .import()
        .stage(server(), account, ImportKind::First, None, &rows)
        .unwrap();
    assert!(store.profile().load(account).unwrap().is_empty());
    assert!(store.cornerstones().revisions(account).unwrap().is_empty());
    let report = store.import().apply_first(server(), account).unwrap();
    assert_eq!(report.collections.added, 2);
    assert_eq!(import_state(&mut store, account), ImportState::Imported);
}

#[test]
fn unknown_accounts_are_reported() {
    let mut store = store();
    let ghost = AccountId(42);
    let staged = store.import().stage(
        server(),
        ghost,
        ImportKind::First,
        None,
        &official_profile_v1(),
    );
    assert!(
        matches!(staged, Err(StoreError::AccountNotFound(id)) if id == ghost),
        "{staged:?}"
    );
    assert!(matches!(
        store.import().arm(admin(), ghost),
        Err(StoreError::AccountNotFound(_))
    ));
    assert!(matches!(
        store.import().apply_first(server(), ghost),
        Err(StoreError::AccountNotFound(_))
    ));
}

#[test]
fn transition_errors_name_local_ids_only() {
    let (mut store, account) = store_with_account();
    let err = store.import().arm(admin(), account).unwrap_err();
    let message = err.to_string();
    assert_eq!(
        message,
        format!("account {account}: import action arm is not allowed in state never")
    );
    assert!(!message.contains(GLYPH_ID));
}

/// `skip` takes a never-imported account straight to `imported` with an empty profile; a real
/// import later goes through the admin re-import path, and the merge policy keeps what was
/// played locally in between.
#[test]
fn skip_then_a_real_import_through_arm_and_apply() {
    let (mut store, account) = store_with_account();
    store.import().skip(admin(), account).unwrap();

    let skipped = store.accounts().get(account).unwrap().unwrap();
    assert_eq!(skipped.import_state, ImportState::Imported);
    assert!(!skipped.import_state.relays_next_login());
    assert_eq!(skipped.import_kind, Some(ImportKind::First));
    assert_eq!(skipped.imported_from_build, None);
    assert!(skipped.imported_at.is_some());
    assert!(store.profile().load(account).unwrap().is_empty());
    let row = audit_rows(&mut store).pop().unwrap();
    assert_eq!(row.action, "import.skip");
    assert_eq!(row.actor, admin());
    assert_eq!(
        row.target.as_deref(),
        Some(format!("account:{account}").as_str())
    );
    assert_eq!(
        row.after_hash.as_deref(),
        Some(store.profile().hash(account).unwrap().as_str())
    );
    let note = row.note.unwrap();
    assert!(note.contains("never -> imported"), "{note}");
    assert!(note.contains("profile left empty"), "{note}");
    assert!(!note.contains(GLYPH_ID), "{note}");

    // A second skip is refused: the state machine allows it from `never` only.
    assert!(matches!(
        store.import().skip(admin(), account),
        Err(StoreError::InvalidTransition {
            action: ImportAction::Skip,
            from: ImportState::Imported,
            ..
        })
    ));

    // Played locally, then imported for real: local progress wins under merge.
    store
        .profile()
        .upsert_character_local(account, &character(1, 50))
        .unwrap();
    store.import().arm(admin(), account).unwrap();
    store
        .import()
        .stage(
            server(),
            account,
            ImportKind::Reimport,
            Some(REIMPORT_BUILD),
            &official_profile_v1(),
        )
        .unwrap();
    let report = store
        .import()
        .apply(admin(), account, ApplyOptions::default())
        .unwrap();
    assert_eq!(report.characters.kept_local, 1);
    assert_eq!(report.characters.added, 1);
    let profile = store.profile().load(account).unwrap();
    let class_1 = profile
        .characters
        .iter()
        .find(|row| row.value.class_id == 1)
        .unwrap();
    assert_eq!(class_1.value.level, 50);
    assert!(class_1.modified_locally);
    let imported = store.accounts().get(account).unwrap().unwrap();
    assert_eq!(imported.import_kind, Some(ImportKind::Reimport));
    assert_eq!(
        imported.imported_from_build.as_deref(),
        Some(REIMPORT_BUILD)
    );
}

#[test]
fn skip_discards_leftover_staging_and_reports_kept_rows() {
    let (mut store, account) = store_with_account();
    store
        .profile()
        .upsert_character_local(account, &character(4, 2))
        .unwrap();
    store.import().skip(admin(), account).unwrap();
    let note = audit_rows(&mut store).pop().unwrap().note.unwrap();
    assert!(note.contains("1 local profile row(s) kept"), "{note}");
    assert_eq!(store.profile().load(account).unwrap().characters.len(), 1);
    assert!(store.import().staged(account).unwrap().is_empty());
}
