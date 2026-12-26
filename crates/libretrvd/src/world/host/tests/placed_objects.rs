//! Placed objects: placing, breaking, portals, restarts and stamps.

use super::*;

const PLANT_ITEM: &str = tables::PLACEHOLDER_OBJECTS[1].0;

#[test]
fn owner_breaks_placed_object() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // Outside the protected plaza (x 47 to 79), on the flat ground (top at y 84).
    f.step(1, [40.0, 0.0, 0.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let cell = [105, 85, 64];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(STATION_ITEM, cell, 1),
        now,
    );
    // Its spawn reaches both, the placer too: the station's world entity on the cell's floor
    // centre, turned a quarter.
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1);
    let station = spawns[0].clone();
    assert_eq!(station.asset_path.as_deref(), Some(STATION));
    assert_eq!(station.position, Some([105.5, 85.0, 64.5]));
    let yaw = station.yaw.unwrap().rem_euclid(std::f32::consts::TAU);
    assert!(
        (yaw - 3.0 * std::f32::consts::FRAC_PI_2).abs() < 1e-5,
        "{yaw}"
    );
    assert_eq!(
        objects_in(&drain(&mut to_bob)).0,
        std::slice::from_ref(&station)
    );
    assert!(
        changed(&mut f, 1).is_empty(),
        "no block change for an object"
    );
    let stored = f.store.objects().list(f.hub).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        (stored[0].pos, stored[0].rotation, stored[0].owner),
        (cell, 1, Some(alice))
    );

    // Its cell is taken: a block placed there is refused, the editor gets air back.
    f.host.build(&mut f.store, SessionId(1), place(cell), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].0, cells[0].1.kind), (cell, 0));
    // Out of reach, in the plaza, or an item that places no object: refused alike, the
    // placer gets the cell back, nobody a spawn.
    for (item, pos) in [
        (STATION_ITEM, [140, 85, 64]),
        (STATION_ITEM, [64, 85, 66]),
        ("placeable/crafting/forge_basic", [106, 85, 64]),
    ] {
        f.host
            .build(&mut f.store, SessionId(1), place_object(item, pos, 0), now);
        let cells = changed(&mut f, 1);
        assert_eq!((cells.len(), cells[0].0), (1, pos), "{item}");
    }
    assert!(objects_in(&drain(&mut to_alice)).0.is_empty());

    // Bob may not take it: his break and his hit leave it.
    f.step(2, [41.0, 0.0, 1.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host.build(
        &mut f.store,
        SessionId(2),
        BuildRequest::Destroy { pos: cell },
        now,
    );
    f.host.build(
        &mut f.store,
        SessionId(2),
        BuildRequest::Damage {
            positions: vec![cell],
        },
        now,
    );
    assert!(objects_in(&drain(&mut to_alice)).1.is_empty());
    assert!(damaged(&mut f, 1).is_empty());
    assert_eq!(f.store.objects().list(f.hub).unwrap().len(), 1);

    // Alice wears it down with the block tool, both see the hits, and it goes when worn out
    // (200 of the tool's 100 a hit): a despawn on the world connections, air on the map-data
    // ones.
    let hits = tuning().wear.object_max_health / tool_damage().unsigned_abs();
    for _ in 1..hits {
        f.host.build(
            &mut f.store,
            SessionId(1),
            BuildRequest::Damage {
                positions: vec![cell],
            },
            now,
        );
        for session in [1, 2] {
            let hits = damaged(&mut f, session);
            assert_eq!(hits, [(cell, 100, Some(build::BLOCK_TOOL_POWER), Some(41))]);
        }
    }
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Damage {
            positions: vec![cell],
        },
        now,
    );
    for session in [1, 2] {
        let map = drain(f.maps.get_mut(&session).unwrap());
        assert!(
            map.iter()
                .any(|m| m.type_id == wire::MapdataBlockDamage::TYPE_ID)
        );
        let kinds: Vec<u16> = map
            .iter()
            .filter_map(reading::parse_block_change)
            .flat_map(|(_, cells)| cells.into_iter().map(|cell| cell.kind))
            .collect();
        assert_eq!(kinds, [0], "the cell as air");
    }
    for reader in [&mut to_alice, &mut to_bob] {
        assert_eq!(objects_in(&drain(reader)).1, [station.entity]);
    }
    assert!(f.store.objects().list(f.hub).unwrap().is_empty());
    assert_eq!(f.host.registry().instance(f.hub).unwrap().object_count(), 0);
    // A player's placement and pick-up are not audited.
    assert!(
        world_audit(&mut f.store)
            .iter()
            .all(|(action, _)| !action.contains("objects"))
    );
    // The cell is free again.
    f.host.build(&mut f.store, SessionId(1), place(cell), now);
    assert_eq!(changed(&mut f, 2).len(), 1);
}

/// Placing takes the held item from the build bag, and with none left the placement is refused;
/// an object its owner breaks comes back, its cube trvd's.
#[test]
fn placing_uses_build_bag() {
    use libretrv_content::tables::{
        ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacementMaterial,
    };
    use libretrv_world::ItemStack;
    use libretrv_world::block_kinds::Primal;

    // Primal Blue and the workbench as the install names them, the colour made up.
    const WORKBENCH: &str = "placeable/crafting/workbench";
    let blue = Primal::Blue.item();
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let primal = PlaceableItem {
        path: blue.into(),
        material: PlacementMaterial {
            block_type: 24,
            flags: 0,
            value: 0x1638,
        },
        places: None,
        record: Vec::new(),
    };
    let items = PlaceableItems {
        items: vec![primal],
    };
    content.blocks = std::mem::take(&mut content.blocks)
        .with_items(&items)
        .unwrap();
    let spawn = format!("{WORKBENCH}_interactive");
    content.objects = libretrv_world::ObjectCatalog::from_pairs([(WORKBENCH.to_owned(), spawn)]);
    let def = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    content.items =
        ItemCatalog::from_items(vec![def(blue, "Blocks"), def(WORKBENCH, "Building")]).into();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let one_each = [ItemStack::new(blue, 1), ItemStack::new(WORKBENCH, 1)];
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &one_each,
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();
    let held = |f: &Fixture, item| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        inventory.count_of(item)
    };
    let block = |pos| BuildRequest::Place {
        pos,
        item: bytes::Bytes::from_static(blue.as_bytes()),
        to: None,
        tool: 0,
    };

    // Placing the primal takes it from the build bag in one delta; with none left the next is
    // refused, the editor alone getting the cell back as air.
    f.host
        .build(&mut f.store, SessionId(1), block([105, 85, 64]), now);
    assert_eq!(deltas(&drain(&mut to_alice), 41, 0x192).len(), 1);
    assert_eq!(held(&f, blue), 0);
    assert_eq!(changed(&mut f, 2).len(), 1);
    f.host
        .build(&mut f.store, SessionId(1), block([106, 85, 64]), now);
    let cells = changed(&mut f, 1);
    assert_eq!(cells.len(), 2);
    assert_eq!((cells[1].0, cells[1].1.kind), ([106, 85, 64], 0));
    assert!(changed(&mut f, 2).is_empty());
    assert!(deltas(&drain(&mut to_alice), 41, 0x192).is_empty());

    // The workbench: placing takes it, and broken by its owner it is back in the bag, its cube
    // flying to her for both to see.
    let cell = [105, 85, 66];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(WORKBENCH, cell, 0),
        now,
    );
    assert_eq!(held(&f, WORKBENCH), 0);
    drain(&mut to_alice);
    drain(&mut to_bob);
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: cell },
        now,
    );
    assert_eq!(held(&f, WORKBENCH), 1);
    let cubes = |messages: &[RawMessage]| {
        let item = WORKBENCH.as_bytes();
        messages
            .iter()
            .filter_map(|message| wire::WorldSpawnEntity::from_raw(message).ok())
            .filter(|spawn| spawn.entity.windows(item.len()).any(|bytes| bytes == item))
            .count()
    };
    let (seen_by_alice, seen_by_bob) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(deltas(&seen_by_alice, 41, 0x192).len(), 1);
    assert_eq!((cubes(&seen_by_alice), cubes(&seen_by_bob)), (1, 1));
}

/// A Hub Portal placed in its owner's world holds its item's material cell, kind 5 with its turn,
/// which the block tool targets: anyone else's break gets the cell back, its owner's takes it
/// with the item back. Its interaction is a world change to the hub, not cancelled.
#[test]
fn hub_portal_leads_to_hub() {
    use libretrv_content::tables::{
        HUB_PORTAL, ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacedPortal,
        PlacementMaterial, PortalBook,
    };
    use libretrv_world::ItemStack;

    // The install's Hub Portal: a kind-5 material placing `hub_interactive`, a type-4 portal.
    const PORTAL: &str = "placeable/portal/hub";
    const SPAWN: &str = "placeable/portal/hub_interactive";
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let items = PlaceableItems {
        items: vec![PlaceableItem {
            path: PORTAL.into(),
            material: PlacementMaterial {
                block_type: 5,
                flags: 0,
                value: 0,
            },
            places: Some(SPAWN.into()),
            record: Vec::new(),
        }],
    };
    content.objects = libretrv_world::ObjectCatalog::from_items(&items, &content.blocks, |_| true);
    let hub = PlacedPortal {
        kind: HUB_PORTAL,
        level: 0,
        hub: -1,
        key: None,
    };
    content.portals = PortalBook::from_portals([(SPAWN.to_owned(), hub)]);
    let def = ItemDef {
        category: "Building".into(),
        stackable: true,
        ..ItemDef::new(PORTAL)
    };
    content.items = ItemCatalog::from_items(vec![def]).into();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (trips, mut asked) = tokio::sync::mpsc::unbounded_channel();
    f.host.set_trips(trips);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let portal = [ItemStack::new(PORTAL, 1)];
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            alice,
            &portal,
            "test",
        )
        .unwrap();
    drain(&mut to_alice);
    drain(&mut to_bob);
    let now = Instant::now();

    // Placed turned once, Bob is shown its cell, kind 5 with the turn in bits 27 and 28, then it.
    let cell = [105, 85, 66];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(PORTAL, cell, 1),
        now,
    );
    let cells = changed(&mut f, 2);
    assert_eq!(cells.len(), 1);
    assert_eq!(
        (cells[0].0, cells[0].1.kind, cells[0].1.data),
        (cell, 5, 1 << 27)
    );
    let entity = objects_in(&drain(&mut to_bob)).0[0].entity;
    drain(&mut to_alice);
    changed(&mut f, 1);

    // Its use asks for the hub, and the interaction is not cancelled.
    f.host
        .world_interaction(&mut f.store, SessionId(1), entity as i64, 7);
    let to_hub = crate::travel::Trip {
        account: alice,
        to: crate::travel::Destination::Hub,
    };
    assert_eq!(asked.try_recv().ok(), Some(to_hub));
    assert!(!names(&drain(&mut to_alice)).contains(&"CancelInteractionRPC".into()));

    // Bob's break leaves it and gives him the cell back; Alice's takes it, the item hers again
    // and the cell air for Bob.
    let destroy = BuildRequest::Destroy { pos: cell };
    f.host
        .build(&mut f.store, SessionId(2), destroy.clone(), now);
    let back = changed(&mut f, 2);
    assert_eq!((back.len(), back[0].1.kind), (1, 5));
    f.host.build(&mut f.store, SessionId(1), destroy, now);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(PORTAL), 1);
    let gone = changed(&mut f, 2);
    assert_eq!((gone.len(), gone[0].0, gone[0].1.kind), (1, cell, 0));
    assert_eq!(objects_in(&drain(&mut to_bob)).1, [entity]);
}

#[test]
fn objects_outlive_restart() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    let now = Instant::now();
    let plant = [105, 85, 64];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(PLANT_ITEM, plant, 0),
        now,
    );
    f.host.leave(&mut f.store, SessionId(1));
    // A new host on the same store, as after a restart, its entity ids from 500,000 on; Bob
    // is an admin.
    let content = tables::placeholder();
    let classes = ClassNumbering::observed(&content.classes);
    let (host, _) = WorldHost::start(
        &mut f.store,
        content,
        synthetic(),
        classes,
        None,
        None,
        AdventureGrounds::blank(),
        None,
        EntityIds::new(500_000),
    )
    .unwrap();
    f.host = host;
    f.host.set_admins([bob]);
    assert!(matches!(
        f.host.pickup(&mut f.store, bob),
        Err(PickupRefusal::NotInWorld)
    ));
    // Entering, Bob is shown the plant after the players present: as its placer turned it, from its item.
    let (mut to_bob, direct) = f.join(2, bob, 42);
    let (spawns, _) = objects_in(&direct);
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0].asset_path.as_deref(), Some(PLANT_ITEM));
    assert_eq!(spawns[0].position, Some([105.5, 85.0, 64.5]));
    assert_eq!(spawns[0].yaw, Some(std::f32::consts::PI));
    let plant_id = 500_000 + f.starters();
    assert_eq!(
        spawns[0].entity, plant_id,
        "from the shared counter, after Bob's starter items"
    );

    // !pickup takes the nearest within reach, audited as the server naming the account.
    assert!(matches!(
        f.host.pickup(&mut f.store, bob),
        Err(PickupRefusal::NothingNear)
    ));
    f.step(2, [40.0, 0.0, 2.0]);
    drain(&mut to_bob);
    let picked = f.host.pickup(&mut f.store, bob).unwrap();
    assert_eq!(
        picked,
        PickedUp {
            path: PLANT_ITEM.to_owned(),
            cell: plant,
        }
    );
    assert_eq!(objects_in(&drain(&mut to_bob)).1, [plant_id]);
    assert!(f.store.objects().list(f.hub).unwrap().is_empty());
    let picked_note = format!(
        "picked up in chat by account:{}; 1 removed, 0 missing",
        bob.0
    );
    assert_eq!(
        world_audit(&mut f.store).pop(),
        Some(("world.remove_objects".to_owned(), picked_note))
    );

    // Alice places a station again; Bob, an admin, breaks it with the block tool.
    let (mut to_alice, _) = f.join(1, alice, 43);
    f.step(1, [40.0, 0.0, 0.0]);
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(STATION_ITEM, plant, 2),
        now,
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1);
    // Alice's held items took new ids at her join, as every stored item does.
    let station_id = plant_id + 1 + f.starters();
    assert_eq!(spawns[0].entity, station_id, "a new id for a new object");
    f.host.build(
        &mut f.store,
        SessionId(2),
        BuildRequest::Destroy { pos: plant },
        now,
    );
    assert_eq!(objects_in(&drain(&mut to_alice)).1, [station_id]);
    let broken_note = format!(
        "broken with the block tool by account:{}; 1 removed, 0 missing",
        bob.0
    );
    assert_eq!(
        world_audit(&mut f.store).pop(),
        Some(("world.remove_objects".to_owned(), broken_note))
    );
}

#[test]
fn unsent_objects_follow_column() {
    let settings = MapStreamSettings { radius: 64 };
    let mut f = Fixture::streaming(settings);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    // Alice streams every column within 64 blocks and walks east, out of the plaza.
    for _ in 0..12 {
        f.step(1, [0.0, 0.0, 0.0]);
    }
    f.step(1, [25.0, 0.0, 0.0]);
    drain(&mut to_alice);
    drain(&mut to_bob);
    // On the entry's ground (top at 40), in the column (80, 64): Bob has only the entry's.
    let cell = [90, 41, 64];
    f.host.build(
        &mut f.store,
        SessionId(1),
        place_object(STATION_ITEM, cell, 0),
        Instant::now(),
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1);
    assert!(
        objects_in(&drain(&mut to_bob)).0.is_empty(),
        "not Bob's column yet"
    );
    // Bob's columns stream in: the station follows its column.
    let mut shown = Vec::new();
    for _ in 0..12 {
        f.step(2, [0.0, 0.0, 0.0]);
        shown.extend(objects_in(&drain(&mut to_bob)).0);
    }
    assert_eq!(shown, spawns);
}

#[test]
fn stamp_entities_become_objects() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    drain(&mut to_alice);
    let voxel = |pos, block_type, flags| libretrv_content::blueprint::Voxel {
        pos,
        block_type,
        colour: libretrv_content::blueprint::Colour {
            r: 200,
            g: 30,
            b: 30,
        },
        flags,
    };
    let hut = Blueprint {
        version: 5,
        origin: Some([0, 0, 0]),
        bounds: None,
        voxels: vec![
            voxel([0, 0, 0], 21, 0),
            voxel([1, 0, 0], 5, 8),
            voxel([0, 0, 1], 4, 0),
        ],
        entities: vec![
            record([1, 0, 0], STATION),
            record([0, 0, 1], "placeable/deco/not_installed"),
            libretrv_content::blueprint::BlueprintEntity {
                pos: [0, 0, 0],
                data: vec![0x1E],
            },
        ],
    };
    let installed = |path: &str| path != "placeable/deco/not_installed";
    let stamped = f
        .host
        .stamp(
            &mut f.store,
            alice,
            "hut",
            &hut,
            Some(QuarterTurn::R0),
            &installed,
        )
        .unwrap();
    // The admin's feet at (103, 85, 64): the hut 2 blocks ahead, from (103, 85, 66).
    assert_eq!(stamped.origin, [103, 85, 66]);
    assert_eq!(
        (stamped.changed, stamped.objects, stamped.objects_left),
        (1, 1, 2)
    );
    let (spawns, _) = objects_in(&drain(&mut to_alice));
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0].asset_path.as_deref(), Some(STATION));
    // On its anchor's cell, turned by the anchor's w bits 3 and 4 (1).
    assert_eq!(spawns[0].position, Some([104.5, 85.0, 66.5]));
    assert!(spawns[0].yaw.is_some());
    let stored = f.store.objects().list(f.hub).unwrap();
    assert_eq!((stored.len(), stored[0].owner), (1, None), "the server's");

    let unstamped = f.host.unstamp(&mut f.store, alice).unwrap();
    assert_eq!((unstamped.restored, unstamped.objects), (1, 1));
    assert_eq!(objects_in(&drain(&mut to_alice)).1, [spawns[0].entity]);
    assert!(f.store.objects().list(f.hub).unwrap().is_empty());
    let actions: Vec<String> = world_audit(&mut f.store)
        .into_iter()
        .map(|(action, _)| action)
        .filter(|action| action.contains("stamp") || action.contains("objects"))
        .collect();
    assert_eq!(
        actions,
        [
            "world.stamp",
            "world.place_objects",
            "world.unstamp",
            "world.remove_objects"
        ]
    );
}

/// The facing of an object is what its placer saw: the client turns it 180 degrees and 90 more a
/// quarter turn.
#[test]
fn placed_object_faces_its_preview() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    for turns in 0..4_u8 {
        drain(&mut to_alice);
        let cell = [103 + i32::from(turns), 85, 64];
        let request = place_object(STATION_ITEM, cell, i64::from(turns));
        (f.host).build(&mut f.store, SessionId(1), request, Instant::now());
        let (spawns, _) = objects_in(&drain(&mut to_alice));
        let yaw = spawns[0].yaw.unwrap_or(0.0).to_degrees();
        let seen = (180.0 + 90.0 * f32::from(turns)).rem_euclid(360.0);
        assert!(
            (yaw.rem_euclid(360.0) - seen).abs() < 1e-3,
            "{turns}: {yaw}"
        );
    }
}

/// A decoration is its cell and its item's record alone, no entity: hung on a wall over water, it
/// shows so to the others, and its owner's break gives the water back.
#[test]
fn decoration_stands_as_its_cell() {
    use libretrv_content::tables::{
        ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacementMaterial,
    };
    use libretrv_world::ItemStack;

    const BANNER: &str = "placeable/deco/zq_banner";
    const WATER: &str = "placeable/block/gameplay/water";
    let material = |block_type| PlacementMaterial {
        block_type,
        flags: 0,
        value: 0,
    };
    // Field 6 names what the client draws: the banner itself.
    let names = |path: &str| [&[0x68, path.len() as u8], path.as_bytes(), &[0x1E]].concat();
    let banner = PlaceableItem {
        path: BANNER.into(),
        material: material(4),
        places: Some(BANNER.into()),
        record: names(BANNER),
    };
    let water = PlaceableItem {
        path: WATER.into(),
        material: material(19),
        places: None,
        record: vec![0x1E],
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let items = PlaceableItems {
        items: vec![water, banner],
    };
    content.blocks = content.blocks.clone().with_items(&items).unwrap();
    content.objects = libretrv_world::ObjectCatalog::from_items(&items, &content.blocks, |_| true);
    let water = content.blocks.item_block(WATER).unwrap();
    let mut defs = content.items.items.clone();
    defs.push(ItemDef {
        category: "Decoration".into(),
        stackable: true,
        ..ItemDef::new(BANNER)
    });
    content.items = ItemCatalog::from_items(defs).into();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.step(1, [40.0, 0.0, 0.0]);
    let one = [ItemStack::new(BANNER, 1)];
    (f.host)
        .grant_items(&mut f.store, Actor::server(), "test", alice, &one, "test")
        .unwrap();
    let (cell, now) = ([105, 85, 66], Instant::now());
    let wet = [libretrv_world::BlockChange {
        pos: build::block_pos(cell),
        block: Block::Palette(water),
    }];
    (f.host.registry)
        .admin_stamp(&mut f.store, Actor::server(), f.hub, &wet, None)
        .unwrap();
    changed(&mut f, 1);
    drain(&mut to_bob);
    drain(f.maps.get_mut(&2).unwrap());

    let mut request = place_object(BANNER, cell, 3);
    if let BuildRequest::PlaceObject { tilt, .. } = &mut request {
        *tilt = 1;
    }
    f.host.build(&mut f.store, SessionId(1), request, now);
    let told = drain(f.maps.get_mut(&2).unwrap());
    let change = wire::MapdataBlockChange::from_raw(&told[0]).unwrap();
    let bodies = change.overrides.unknown_4.unwrap();
    let [libretrv_codec::RawValue::Struct(body)] = &bodies[..] else {
        panic!("one block entity: {bodies:?}");
    };
    let body = wire::Exe0e356d17::from_raw(body).unwrap().unknown_1;
    assert_eq!(body.unwrap().expose()[..], names(BANNER)[..]);
    let cells = reading::parse_block_change(&told[0]).unwrap().1;
    assert_eq!((cells[0].kind, cells[0].data), (4, 3 << 27 | 1 << 24));
    assert_eq!(cells[0].light, 0, "lit as the water it covers");
    assert!(objects_in(&drain(&mut to_bob)).0.is_empty(), "no entity");

    let destroy = BuildRequest::Destroy { pos: cell };
    f.host.build(&mut f.store, SessionId(1), destroy, now);
    let back = changed(&mut f, 2);
    assert_eq!((back.len(), back[0].1.kind), (1, 19));
    // A block goes over water too.
    f.host.build(&mut f.store, SessionId(1), place(cell), now);
    assert_ne!(changed(&mut f, 2)[0].1.kind, 19);
}
