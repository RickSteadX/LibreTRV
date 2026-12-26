//! The community chest.

use super::*;

/// A community chest is shared and shown to a newcomer with what it holds.
#[test]
fn chest_shows_shared_contents() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_world::chests::ChestMove;
    use libretrv_world::inventory::ContainerKind;

    const POTION: &str = "item/zq_potion";
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(POTION)
    }]);
    let content = Arc::new(Arc::unwrap_or_clone(tables::placeholder()).with_items(items));
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    f.step(2, [40.0, 0.0, 2.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let chest_item = tables::PLACEHOLDER_OBJECTS[2].0;
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(chest_item, cell, 0),
        now,
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    let chest = EntityId(spawns[0].entity);
    drain(&mut to_bob);
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &[libretrv_world::ItemStack::new(POTION, 5)],
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    let chest_updates = |frames: &[Vec<RawMessage>]| -> usize {
        frames
            .iter()
            .flatten()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
            .filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(chest.0)))
            .count()
    };
    f.host
        .chest_move(
            &mut f.store,
            SessionId(1),
            chest,
            ChestMove::Deposit {
                from: ContainerKind::Adventure,
                at: 0,
                count: 3,
                target: None,
            },
            now,
        )
        .unwrap();
    assert_eq!(chest_updates(&drain_frames(&mut to_alice)), 1);
    assert_eq!(chest_updates(&drain_frames(&mut to_bob)), 1);
    f.host
        .chest_move(
            &mut f.store,
            SessionId(2),
            chest,
            ChestMove::Withdraw {
                at: 0,
                count: 1,
                // A right click: to its category's bag.
                to: None,
                target: None,
            },
            now,
        )
        .unwrap();
    assert_eq!(
        f.host
            .registry()
            .inventory(SessionId(2))
            .unwrap()
            .count_of(POTION),
        1
    );
    drain(&mut to_alice);
    // A refused move changes nothing and tells nobody.
    assert!(
        f.host
            .chest_move(
                &mut f.store,
                SessionId(2),
                chest,
                ChestMove::Withdraw {
                    at: 5,
                    count: 1,
                    to: Some(ContainerKind::Adventure),
                    target: None,
                },
                now,
            )
            .is_err()
    );
    assert!(drain(&mut to_alice).is_empty());
    // Carol is shown the chest holding its two potions: its ServiceInventory (0x822).
    let (_, direct) = f.join(3, carol, 43);
    let shown = direct
        .iter()
        .find(|m| {
            m.type_id == wire::WorldSpawnEntity::TYPE_ID
                && m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(chest.0))
        })
        .expect("the chest's spawn");
    let run = shown.field(1).unwrap().value.as_bytes().unwrap();
    let held = libretrv_entity::UpdateView::parse(run)
        .unwrap()
        .component(0x822)
        .map(|c| c.body().to_vec())
        .expect("its ServiceInventory");
    let held = libretrv_entity::ComponentView::parse(0x822, &held).unwrap();
    let Some(libretrv_entity::Val::List(slots)) = held.get(0, 0) else {
        panic!("its slots");
    };
    assert_eq!(slots.len(), tables::placeholder().chest_slots());
    // Its interaction stands; another world entity's is cancelled for the player and the others.
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host.world_interaction(
        &mut f.store,
        SessionId(1),
        i64::try_from(chest.0).unwrap(),
        7,
    );
    assert!(drain(&mut to_alice).is_empty());
    f.host
        .world_interaction(&mut f.store, SessionId(1), 99_999, 8);
    let cancel = protocol::cancel_interaction(41, 8);
    assert_eq!(drain(&mut to_alice), std::slice::from_ref(&cancel));
    assert_eq!(drain(&mut to_bob), [cancel]);
}

/// A community chest is used through the `gmworldinventory` service.
#[test]
fn chest_uses_chest_service() {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    use libretrv_world::chests::ChestMove;
    use libretrv_world::inventory::ContainerKind;

    const POTION: &str = "item/zq_potion";
    const SERVICE: u64 = 35;
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(POTION)
    }]);
    let content = Arc::new(Arc::unwrap_or_clone(tables::placeholder()).with_items(items));
    let entry = Arc::new(
        HubEntry::synthetic(None)
            .unwrap()
            .with_service(SERVICE, "gmworldinventory"),
    );
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, content);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    f.step(2, [40.0, 0.0, 2.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(tables::PLACEHOLDER_OBJECTS[2].0, cell, 0),
        now,
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    let chest = spawns[0].entity;
    drain(&mut to_bob);
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &[libretrv_world::ItemStack::new(POTION, 5)],
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    let service_slots = |frames: &[RawMessage]| -> Vec<usize> {
        frames
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
            .filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(i128::from(SERVICE)))
            .filter_map(|m| {
                let run = m.field(1)?.value.as_bytes()?;
                let update = libretrv_entity::UpdateView::parse(run).ok()?;
                let body = update.component(0x822)?.body().to_vec();
                Some(body.len())
            })
            .collect()
    };
    let deposit = ChestMove::Deposit {
        from: ContainerKind::Adventure,
        at: 0,
        count: 3,
        target: None,
    };
    // Nothing open: a move naming the service is refused.
    assert!(
        f.host
            .chest_move(&mut f.store, SessionId(1), EntityId(SERVICE), deposit, now)
            .is_err()
    );
    // Opening the chest shows its slots in the service's ServiceInventory.
    f.host
        .world_interaction(&mut f.store, SessionId(1), i64::try_from(chest).unwrap(), 7);
    assert_eq!(service_slots(&drain(&mut to_alice)).len(), 1);
    // A deposit naming the service goes to the open chest; only Alice, who has it open, is told.
    f.host
        .chest_move(&mut f.store, SessionId(1), EntityId(SERVICE), deposit, now)
        .unwrap();
    assert_eq!(service_slots(&drain(&mut to_alice)).len(), 1);
    assert!(service_slots(&drain(&mut to_bob)).is_empty());
    // Bob opens it, sees it, and takes one out through the service.
    f.host
        .world_interaction(&mut f.store, SessionId(2), i64::try_from(chest).unwrap(), 9);
    assert_eq!(service_slots(&drain(&mut to_bob)).len(), 1);
    let (_, held) = f
        .host
        .registry
        .chest(&mut f.store, SessionId(2), EntityId(chest))
        .unwrap()
        .unwrap();
    assert_eq!(held.get(0).map(|slot| slot.count), Some(3));
    f.host
        .chest_move(
            &mut f.store,
            SessionId(2),
            EntityId(SERVICE),
            ChestMove::Withdraw {
                at: 0,
                count: 1,
                to: Some(ContainerKind::Adventure),
                target: None,
            },
            now,
        )
        .unwrap();
    assert_eq!(service_slots(&drain(&mut to_alice)).len(), 1);
    assert_eq!(service_slots(&drain(&mut to_bob)).len(), 1);
}
