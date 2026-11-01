//! The storage half of MVP criterion 3: everything survives closing and reopening the database.

use serde_json::json;
use trove_store::{Aabb, AuditRecord, ImportState, NewWorld, Store, WorldKind};

use crate::common::*;

#[test]
fn reopening_a_file_database_preserves_everything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("troved.db");

    let (account, hub, accounts, profile_json, latest, revisions, edits, areas, audit) = {
        let mut store = Store::open(&path).unwrap();
        let account = store
            .accounts()
            .allow(admin(), GLYPH_ID, Some("Rick"))
            .unwrap()
            .id;
        store.accounts().allow(admin(), "5647382910", None).unwrap();
        first_import(&mut store, account);
        store
            .profile()
            .upsert_character_local(account, &character(1, 11))
            .unwrap();
        for fill in 2..=4u8 {
            store
                .cornerstones()
                .save(
                    account,
                    0,
                    None,
                    &[fill; 128],
                    Some(&json!({ "fill": fill })),
                )
                .unwrap();
        }
        let hub = store
            .worlds()
            .create(admin(), &NewWorld::new("hub", WorldKind::Hub))
            .unwrap()
            .id;
        store
            .worlds()
            .protect(
                admin(),
                hub,
                Aabb::new([-8, 0, -8], [7, 31, 7]).unwrap(),
                Some("centre"),
            )
            .unwrap();
        store.chunk_edits().upsert(hub, 1, 0, 1, b"first").unwrap();
        store.chunk_edits().upsert(hub, 1, 0, 1, b"second").unwrap();
        store.chunk_edits().upsert(hub, -2, 0, 3, b"other").unwrap();
        store
            .audit()
            .record(
                server(),
                &AuditRecord {
                    action: "server.stop",
                    note: Some("clean shutdown"),
                    ..AuditRecord::default()
                },
            )
            .unwrap();

        // The WAL and shared-memory files exist while the store is open and must be as private
        // as the database itself.
        #[cfg(unix)]
        for suffix in ["-wal", "-shm"] {
            use std::os::unix::fs::PermissionsExt;
            let mut name = path.clone().into_os_string();
            name.push(suffix);
            let mode = std::fs::metadata(&name).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{suffix} file mode {mode:o}");
        }

        (
            account,
            hub,
            store.accounts().list().unwrap(),
            store.profile().canonical_json(account).unwrap(),
            store.cornerstones().latest(account, 0).unwrap(),
            store.cornerstones().revisions(account).unwrap(),
            store.chunk_edits().load_all(hub).unwrap(),
            store.worlds().protected_areas(hub).unwrap(),
            audit_rows(&mut store),
        )
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o077,
            0,
            "database must not be readable by group or others: {mode:o}"
        );
    }

    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.accounts().list().unwrap(), accounts);
    assert_eq!(
        store
            .accounts()
            .find_by_glyph_id(GLYPH_ID)
            .unwrap()
            .map(|a| a.id),
        Some(account)
    );
    assert_eq!(import_state(&mut store, account), ImportState::Imported);
    assert_eq!(
        store.profile().canonical_json(account).unwrap(),
        profile_json
    );
    assert!(store.profile().load(account).unwrap().characters[0].modified_locally);

    let reopened_latest = store.cornerstones().latest(account, 0).unwrap();
    assert_eq!(reopened_latest, latest);
    let reopened_latest = reopened_latest.unwrap();
    assert_eq!(
        (reopened_latest.revision, reopened_latest.voxel_blob),
        (4, vec![4; 128])
    );
    assert_eq!(store.cornerstones().revisions(account).unwrap(), revisions);

    let reopened_edits = store.chunk_edits().load_all(hub).unwrap();
    assert_eq!(reopened_edits, edits);
    let revs: Vec<_> = reopened_edits
        .iter()
        .map(|edit| ((edit.cx, edit.cz), edit.rev))
        .collect();
    assert_eq!(revs, [((-2, 3), 1), ((1, 1), 2)]);
    assert_eq!(
        store.chunk_edits().upsert(hub, 1, 0, 1, b"third").unwrap(),
        3,
        "revisions continue"
    );

    assert_eq!(store.worlds().protected_areas(hub).unwrap(), areas);
    assert!(store.worlds().is_protected(hub, 7, 31, 7).unwrap());
    assert_eq!(audit_rows(&mut store), audit);
    assert_eq!(audit.last().unwrap().action, "server.stop");

    // Ids keep increasing after a restart; the audit log stays append-only across reopens.
    store
        .audit()
        .record(
            server(),
            &AuditRecord {
                action: "server.start",
                ..AuditRecord::default()
            },
        )
        .unwrap();
    let rows = audit_rows(&mut store);
    assert!(rows.last().unwrap().id > audit.last().unwrap().id);
}
