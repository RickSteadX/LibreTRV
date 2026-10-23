//! A world's PvP and protection switches: stored and audited by trove-store, then in force in the
//! loaded instance at once (docs/refactor.md step 5.1). The protection switch's re-send to a hub of
//! map columns is in `columns.rs`.

use trove_store::{NewWorld, StoreError, WorldId, WorldKind};
use trove_world::{BlockPos, ProtectionSwitch, WorldError};

use crate::common::{BLUE, Harness, SURFACE, admin, server};

/// The notes of the audit rows of exactly `action`, oldest first.
fn notes(t: &mut Harness, action: &str) -> Vec<String> {
    t.store
        .audit()
        .tail(usize::MAX, Some(action))
        .unwrap()
        .into_iter()
        .filter(|row| row.action == action)
        .map(|row| row.note.unwrap_or_default())
        .collect()
}

#[test]
fn the_pvp_switch_is_stored_audited_and_in_force_at_once() {
    let mut t = Harness::new();
    let hub = t.hub;
    assert!(!t.hub().world().pvp, "off by default");
    let note = Some("asked in chat by account:1");
    assert!(
        t.registry
            .set_pvp(&mut t.store, server(), hub, true, note)
            .unwrap()
    );
    assert!(t.hub().world().pvp);
    assert!(t.store.worlds().get(hub).unwrap().unwrap().pvp);
    // The same switch again changes nothing and writes no row.
    assert!(
        !t.registry
            .set_pvp(&mut t.store, admin(), hub, true, None)
            .unwrap()
    );
    assert!(
        t.registry
            .set_pvp(&mut t.store, admin(), hub, false, None)
            .unwrap()
    );
    assert!(!t.hub().world().pvp);
    assert_eq!(
        notes(&mut t, "world.pvp"),
        ["pvp on; asked in chat by account:1", "pvp off"]
    );

    // A world not loaded takes the switch from the store when it loads.
    let adventure = t
        .store
        .worlds()
        .create(admin(), &NewWorld::new("adventure-1", WorldKind::Adventure))
        .unwrap()
        .id;
    assert!(t.registry.instance(adventure).is_none());
    assert!(
        t.registry
            .set_pvp(&mut t.store, admin(), adventure, true, None)
            .unwrap()
    );
    t.registry.load(&mut t.store, adventure).unwrap();
    assert!(t.instance(adventure).world().pvp);
    assert!(!t.hub().world().pvp, "each world its own");
    // A world the store does not hold is refused, and nothing changes.
    assert!(matches!(
        t.registry
            .set_pvp(&mut t.store, admin(), WorldId(404), true, None),
        Err(WorldError::Store(StoreError::WorldNotFound(WorldId(404))))
    ));
}

#[test]
fn the_protection_switch_is_kept_live_and_names_nobody_on_flat_terrain() {
    let mut t = Harness::new();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let hub = t.hub;
    assert!(t.hub().world().protection, "on by default");
    // The flat hub's terrain carries no protection: nobody's columns go again.
    assert_eq!(
        t.registry
            .set_protection(&mut t.store, server(), hub, false, None)
            .unwrap(),
        ProtectionSwitch {
            changed: true,
            resend: Vec::new()
        }
    );
    assert!(!t.hub().world().protection);
    assert!(!t.store.worlds().get(hub).unwrap().unwrap().protection);
    assert_eq!(
        t.registry
            .set_protection(&mut t.store, admin(), hub, false, None)
            .unwrap(),
        ProtectionSwitch::default()
    );
    assert_eq!(notes(&mut t, "world.protection"), ["protection off"]);
    // The protected areas refuse edits either way.
    assert!(matches!(
        t.edit(1, BlockPos::new(0, SURFACE + 1, 0), BLUE),
        Err(WorldError::EditRejected(_))
    ));
    assert!(matches!(
        t.registry
            .set_protection(&mut t.store, admin(), WorldId(404), true, None),
        Err(WorldError::Store(StoreError::WorldNotFound(WorldId(404))))
    ));
}
