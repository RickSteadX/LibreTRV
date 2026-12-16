//! A player's inventory in the registry, loot given to its owner ([`Registry::drop_loot`]) and the
//! power rank ([`Registry::power_rank`]).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{Equip, ItemCatalog, ItemDef, item_rarity, item_type, slot_type};
use libretrv_store::{Store, WorldId, WorldKind};
use libretrv_world::inventory::{QuickSlotMode, Trashed};
use libretrv_world::{
    ContainerKind, EntityId, GrantError, Inventory, InventoryError, InventoryRefusal,
    InventoryRequest, ItemStack, LootDrop, LootPick, PlayerSeed, Position, Registry, SessionId,
    WorldContent, WorldError, WorldEvent, WorldTarget,
};

use crate::common::{Harness, content, flat_worlds, joined_entity, recipients, to};

const POTION: &str = "item/zq_potion";
/// A scroll, another item the adventure mode's quick slots take.
const SCROLL: &str = "item/zq_scroll";
const BLOCK: &str = "placeable/zq_block";
/// A Shadow hat: equipment above Resplendent, which a trash keeps in the Deleted list.
const HAT: &str = "equipment/zq_hat";
/// A sword, equipment of no 0x68 as the install's.
const SWORD: &str = "equipment/zq_sword";
/// A mysticism potion, drunk from the bag.
const DRINK: &str = "item/consumable/mysticism/potion/zq_drink";
/// Gear that waits for its owner's `Loot`: a common ring and an epic one.
const RING: &str = "equipment/zq_ring";
const EPIC_RING: &str = "equipment/zq_epic_ring";

/// The items, their components as the install's: 0x62 and 0x68 on the potion and the block, the
/// placement tool 0x64 on the block, neither 0x68 nor 0x64 on equipment.
fn items() -> ItemCatalog {
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        name_key: format!("{}_name", path.rsplit('/').next().unwrap_or(path)),
        components: if category == "Blocks" {
            vec![0x00, 0x62, 0x68, 0x64]
        } else {
            vec![0x00, 0x62, 0x68]
        },
        ..ItemDef::new(path)
    };
    let hat = ItemDef {
        category: "Equipment".into(),
        rarity: item_rarity::SHADOW1,
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(HAT)
    };
    let gear = |path: &str, rarity| ItemDef {
        category: "Equipment".into(),
        rarity,
        item_type: item_type::RING_MAX_HEALTH,
        gear: Some(libretrv_content::tables::Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        name_key: format!("{}_name", path.rsplit('/').next().unwrap_or(path)),
        ..ItemDef::new(path)
    };
    let sword = ItemDef {
        category: "Equipment".into(),
        item_type: item_type::WEAPON_MELEE,
        equip: Some(Equip {
            slot_type: slot_type::WEAPON,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(SWORD)
    };
    let drink = ItemDef {
        tags: vec![libretrv_world::boosts::POTION_TAG.into()],
        spawns: vec!["effects/mysticism/potion/zq_drink_apply".into()],
        ..item(DRINK, "Items")
    };
    ItemCatalog::from_items(vec![
        item(POTION, "Items"),
        item(SCROLL, "Items"),
        item(BLOCK, "Blocks"),
        hat,
        sword,
        drink,
        gear(RING, item_rarity::COMMON),
        gear(EPIC_RING, item_rarity::EPIC),
    ])
}

/// A harness whose content has [`items`] and the community chest's prefab, 16 slots as the
/// install's (FACT, its FlatInventory).
fn harness() -> Harness {
    let chest = libretrv_content::tables::Prefab {
        path: libretrv_world::chests::COMMUNITY_CHESTS[0].to_owned(),
        slots: Some(16),
        ..Default::default()
    };
    let prefabs = libretrv_content::tables::Prefabs::from_prefabs([chest]);
    let content = Arc::unwrap_or_clone(content()).with_items(items());
    let content = Arc::new(content.with_prefabs(prefabs));
    let factory = flat_worlds(&content.blocks);
    Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory))
}

fn drop_for(owner: u64, items: Vec<ItemStack>) -> LootDrop {
    LootDrop {
        owner: SessionId(owner),
        at: Position::new(1.0, 2.0, 3.0),
        items,
    }
}

fn hub(registry: &Registry) -> WorldId {
    registry.hub().unwrap()
}

#[test]
fn loot_goes_into_its_owners_inventory_and_others_see_the_bag() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let alice_entity = joined_entity(&t.join(1, alice), 1);
    t.join(2, bob);
    let world = hub(&t.registry);
    let outcome = t
        .registry
        .drop_loot(
            world,
            drop_for(
                1,
                vec![
                    ItemStack::new(POTION, 3),
                    ItemStack::new(BLOCK, 5),
                    ItemStack::new("item/zq_unknown", 1),
                ],
            ),
            Instant::now(),
        )
        .unwrap();
    assert_eq!(
        outcome.given,
        [ItemStack::new(POTION, 3), ItemStack::new(BLOCK, 5)]
    );
    assert_eq!(
        outcome.left,
        [(
            ItemStack::new("item/zq_unknown", 1),
            InventoryRefusal::UnknownItem
        )]
    );
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(POTION), 3);
    assert_eq!(inventory.count_of(BLOCK), 5);
    let held = inventory
        .container(ContainerKind::Build)
        .unwrap()
        .get(0)
        .unwrap();
    assert_eq!(held.count, 5);
    // Alice is told of both slots; Bob of the bag's alone, the build bag being hers.
    let containers = |event: &WorldEvent| match event {
        WorldEvent::InventoryChanged { player, update } => {
            assert_eq!(*player, alice_entity);
            update
                .changes
                .iter()
                .map(|change| change.container)
                .collect::<Vec<_>>()
        }
        other => panic!("not an inventory change: {other:?}"),
    };
    let changed = |session| -> Vec<WorldEvent> {
        to(&outcome.events, session)
            .into_iter()
            .filter(|event| !matches!(event, WorldEvent::LootCollected(_)))
            .collect()
    };
    let own = changed(1);
    assert_eq!(own.len(), 1);
    assert_eq!(
        containers(&own[0]),
        [ContainerKind::Adventure, ContainerKind::Build]
    );
    let seen = changed(2);
    assert_eq!(seen.len(), 1);
    assert_eq!(containers(&seen[0]), [ContainerKind::Adventure]);
}

#[test]
fn loot_falls_as_cubes_that_fly_to_their_owner_go_and_are_noticed() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let alice_entity = joined_entity(&t.join(1, alice), 1);
    t.join(2, bob);
    let world = hub(&t.registry);
    let standing = t
        .registry
        .instance(world)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    // Two blocks from where she stands: a flight of a tenth of a second.
    let at = Position::new(standing.x + 2.0, standing.y, standing.z);
    let now = Instant::now();
    let outcome = t
        .registry
        .drop_loot(
            world,
            LootDrop {
                owner: SessionId(1),
                at,
                items: vec![ItemStack::new(POTION, 3), ItemStack::new(POTION, 2)],
            },
            now,
        )
        .unwrap();
    // A cube per stack, each with an item entity of its own, owned by Alice, flying the distance
    // to her at 20 blocks a second; both players see each, before the inventory's change.
    let cubes = outcome.cubes.clone();
    assert_eq!(cubes.len(), 2);
    let ids: BTreeSet<EntityId> = cubes.iter().flat_map(|c| [c.cube, c.item]).collect();
    assert_eq!(ids.len(), 4);
    let flight = 0.1;
    for cube in &cubes {
        assert_eq!((cube.owner, cube.prefab.as_str()), (alice_entity, POTION));
        assert_eq!(cube.at, at);
        assert!((cube.flight - flight).abs() < 1e-4, "{cube:?}");
        let speed = cube.toss.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!(
            (speed - 11.0).abs() < 1e-3 && cube.toss[1] > 0.0,
            "{cube:?}"
        );
    }
    assert_eq!((cubes[0].count, cubes[1].count), (3, 2));
    for session in [1, 2] {
        let events = to(&outcome.events, session);
        assert_eq!(
            events[..2],
            [
                WorldEvent::LootCollected(cubes[0].clone()),
                WorldEvent::LootCollected(cubes[1].clone())
            ]
        );
        assert!(matches!(events[2], WorldEvent::InventoryChanged { .. }));
    }
    // The cubes go to both players when their flight is over; Alice's notice at her cadence's
    // next tick (the hub's), the two stacks of one item as one entry.
    assert!(t.registry.tick(now).iter().all(|out| !matches!(
        out.event,
        WorldEvent::LootGone { .. } | WorldEvent::LootNoticed { .. }
    )));
    let later = now + Duration::from_secs_f32(flight + 0.01);
    let gone = t
        .registry
        .tick(later)
        .into_iter()
        .filter(|out| match out.event {
            WorldEvent::LootGone { at: gone_at, .. } => {
                assert_eq!(gone_at, at);
                true
            }
            _ => false,
        })
        .count();
    assert_eq!(gone, 4);
    let noticed: Vec<(SessionId, Vec<_>)> = t
        .registry
        .tick(now + crate::common::tuning().loot.notice_every)
        .into_iter()
        .filter_map(|out| match out.event {
            WorldEvent::LootNoticed { items } => Some((out.to, items)),
            _ => None,
        })
        .collect();
    assert_eq!(
        noticed,
        [(SessionId(1), vec![("zq_potion_name".to_owned(), 5, false)])]
    );
    // Told once.
    assert!(
        t.registry
            .tick(now + Duration::from_secs(3))
            .iter()
            .all(|out| !matches!(out.event, WorldEvent::LootNoticed { .. }))
    );
}

#[test]
fn loot_without_room_waits_as_a_cube_until_there_is_room() {
    let mut t = harness();
    let alice = t.account("Alice");
    let full = Inventory::empty().with(libretrv_world::inventory::Container::new(
        ContainerKind::Adventure,
        0,
    ));
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(alice).with_inventory(full.clone()),
        )
        .unwrap();
    let world = hub(&t.registry);
    let at = standing(&t, 1);
    let now = Instant::now();
    let outcome = t
        .registry
        .drop_loot(
            world,
            LootDrop {
                owner: SessionId(1),
                at,
                items: vec![ItemStack::new(POTION, 1)],
            },
            now,
        )
        .unwrap();
    assert!(outcome.given.is_empty());
    assert_eq!(outcome.left[0].1, InventoryRefusal::NoRoom);
    assert_eq!(outcome.waiting.len(), 1);
    assert!(!outcome.waiting[0].collects_itself);
    assert_eq!(
        to(&outcome.events, 1),
        [WorldEvent::LootSpawned(outcome.waiting[0].clone())]
    );
    assert_eq!(t.registry.inventory(SessionId(1)), Some(&full));
    // Looting it without room leaves it there, unanswered.
    let tried = t
        .registry
        .loot(SessionId(1), LootPick::All { min_rarity: 0 }, now)
        .unwrap();
    assert!(tried.events.is_empty() && tried.cubes.is_empty());
    assert_eq!(t.registry.waiting_loot(world).len(), 1);
}

#[test]
fn a_cube_looted_with_a_full_bag_still_goes_at_the_end_of_its_lifetime() {
    let mut t = harness();
    let alice = t.account("Alice");
    let full = Inventory::empty().with(libretrv_world::inventory::Container::new(
        ContainerKind::Adventure,
        0,
    ));
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(alice).with_inventory(full),
        )
        .unwrap();
    let world = hub(&t.registry);
    let at = standing(&t, 1);
    let born = Instant::now();
    let drop = LootDrop {
        owner: SessionId(1),
        at,
        items: vec![ItemStack::new(POTION, 1)],
    };
    let cube = t.registry.drop_loot(world, drop, born).unwrap().waiting[0].cube;
    let lifetime = crate::common::tuning().loot.lifetime;
    let gone = |events: Vec<libretrv_world::Outgoing>| {
        events
            .iter()
            .any(|out| matches!(out.event, WorldEvent::LootGone { cube: c, .. } if c == cube))
    };
    // Tries at a third and two thirds of its lifetime, each refused for room.
    for third in [1, 2] {
        let now = born + lifetime * third / 3;
        assert!(!gone(t.registry.tick(now)));
        let tried = t
            .registry
            .loot(SessionId(1), LootPick::All { min_rarity: 0 }, now)
            .unwrap();
        assert!(tried.cubes.is_empty());
    }
    // It goes when its own lifetime ends.
    assert!(gone(t.registry.tick(born + lifetime)));
    assert!(t.registry.waiting_loot(world).is_empty());
}

/// Where the player of `session` stands.
fn standing(t: &Harness, session: u64) -> Position {
    t.registry
        .instance(hub(&t.registry))
        .unwrap()
        .player(SessionId(session))
        .unwrap()
        .position
}

#[test]
fn gear_waits_for_its_owners_loot_within_reach_and_then_flies_to_it() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let alice_entity = joined_entity(&t.join(1, alice), 1);
    t.join(2, bob);
    let world = hub(&t.registry);
    let here = standing(&t, 1);
    // Ten blocks away: out of reach.
    let at = Position::new(here.x + 10.0, here.y, here.z);
    let now = Instant::now();
    let outcome = t
        .registry
        .drop_loot(
            world,
            LootDrop {
                owner: SessionId(1),
                at,
                items: vec![ItemStack::new(RING, 1), ItemStack::new(POTION, 2)],
            },
            now,
        )
        .unwrap();
    // The potion collects itself; the ring waits, which both players see.
    assert_eq!(outcome.given, [ItemStack::new(POTION, 2)]);
    let [ring] = &outcome.waiting[..] else {
        panic!("one waiting cube: {outcome:?}");
    };
    assert_eq!(
        (ring.owner, ring.prefab.as_str(), ring.flight),
        (alice_entity, RING, 0.0)
    );
    for session in [1, 2] {
        assert!(to(&outcome.events, session).contains(&WorldEvent::LootSpawned(ring.clone())));
    }
    assert_eq!(
        t.registry.inventory(SessionId(1)).unwrap().count_of(RING),
        0
    );
    // Bob cannot loot Alice's cube, and Alice cannot from ten blocks.
    let none = |o: &libretrv_world::loot::LootOutcome| o.events.is_empty() && o.cubes.is_empty();
    assert!(none(
        &t.registry
            .loot(SessionId(2), LootPick::One(ring.cube), now)
            .unwrap()
    ));
    assert!(none(
        &t.registry
            .loot(SessionId(1), LootPick::One(ring.cube), now)
            .unwrap()
    ));
    // Within seven blocks she loots it: it flies to her, both see it, her bag holds it.
    t.registry
        .move_player(
            SessionId(1),
            Position::new(here.x + 4.0, here.y, here.z),
            libretrv_world::Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    let looted = t
        .registry
        .loot(SessionId(1), LootPick::One(ring.cube), now)
        .unwrap();
    let flight = 6.0 / libretrv_world::loot::CUBE_FLIGHT_SPEED;
    for session in [1, 2] {
        let told = to(&looted.events, session);
        let WorldEvent::LootPickedUp {
            cube,
            collector,
            flight: flew,
        } = told[0]
        else {
            panic!("no pick-up: {told:?}");
        };
        assert_eq!((cube, collector), (ring.cube, alice_entity));
        assert!((flew - flight).abs() < 1e-4);
    }
    assert!(matches!(
        to(&looted.events, 1)[1],
        WorldEvent::InventoryChanged { .. }
    ));
    assert_eq!(
        t.registry.inventory(SessionId(1)).unwrap().count_of(RING),
        1
    );
    assert!(t.registry.waiting_loot(world).is_empty());
    // It goes after its flight, and the notice names it.
    let later = t
        .registry
        .tick(now + Duration::from_secs_f32(flight + 0.01));
    assert!(
        later
            .iter()
            .any(|out| matches!(out.event, WorldEvent::LootGone { cube, .. } if cube == ring.cube))
    );
    let noticed: Vec<Vec<(String, u32, bool)>> = t
        .registry
        .tick(now + crate::common::tuning().loot.notice_every)
        .into_iter()
        .filter_map(|out| match out.event {
            WorldEvent::LootNoticed { items } => Some(items),
            _ => None,
        })
        .collect();
    assert_eq!(
        noticed,
        [vec![
            ("zq_potion_name".to_owned(), 2, false),
            ("zq_ring_name".to_owned(), 1, false)
        ]]
    );
}

/// A drop's stacks are play (`Act::Gained`), now or when its waiting cubes are looted; an admin's
/// grant of the same, through `grant_loot`, is not.
#[test]
fn a_drop_counts_as_play_and_an_admins_grant_does_not() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    let at = standing(&t, 1);
    let now = Instant::now();
    let stacks = || vec![ItemStack::new(RING, 1), ItemStack::new(POTION, 2)];
    let gained = |t: &mut Harness| -> Vec<libretrv_world::Act> {
        t.registry
            .take_acts()
            .into_iter()
            .map(|(_, act)| act)
            .collect()
    };
    let looted = |t: &mut Harness| {
        t.registry
            .loot(SessionId(1), LootPick::All { min_rarity: 0 }, now)
            .unwrap()
    };
    let drop = LootDrop {
        owner: SessionId(1),
        at,
        items: stacks(),
    };
    t.registry.drop_loot(world, drop.clone(), now).unwrap();
    let potion = libretrv_world::Act::Gained(POTION.to_owned(), 2);
    assert_eq!(gained(&mut t), [potion]);
    assert_eq!(looted(&mut t).given, [ItemStack::new(RING, 1)]);
    assert_eq!(
        gained(&mut t),
        [libretrv_world::Act::Gained(RING.to_owned(), 1)]
    );

    t.registry.grant_loot(world, drop, now).unwrap();
    assert_eq!(looted(&mut t).given, [ItemStack::new(RING, 1)]);
    assert_eq!(gained(&mut t), []);
    assert_eq!(
        t.registry.inventory(SessionId(1)).unwrap().count_of(POTION),
        4
    );
}

#[test]
fn loot_all_takes_gear_from_the_loot_all_rarity_up_and_waiting_cubes_go_in_time() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let world = hub(&t.registry);
    let at = standing(&t, 1);
    let now = Instant::now();
    let drop = |owner, items| LootDrop {
        owner: SessionId(owner),
        at,
        items,
    };
    t.registry
        .drop_loot(
            world,
            drop(
                1,
                vec![ItemStack::new(RING, 1), ItemStack::new(EPIC_RING, 1)],
            ),
            now,
        )
        .unwrap();
    let bobs = t
        .registry
        .drop_loot(world, drop(2, vec![ItemStack::new(RING, 1)]), now)
        .unwrap()
        .waiting[0]
        .clone();
    // From Epic up: the epic ring alone; the common one stays.
    let looted = t
        .registry
        .loot(
            SessionId(1),
            LootPick::All {
                min_rarity: item_rarity::EPIC,
            },
            now,
        )
        .unwrap();
    assert_eq!(looted.given, [ItemStack::new(EPIC_RING, 1)]);
    let all = t
        .registry
        .loot(SessionId(1), LootPick::All { min_rarity: 0 }, now)
        .unwrap();
    assert_eq!(all.given, [ItemStack::new(RING, 1)]);
    assert_eq!(t.registry.waiting_loot(world), std::slice::from_ref(&bobs));
    // Bob's goes when he leaves; one dropped for Alice goes after its lifetime.
    t.registry.leave(&mut t.store, SessionId(2)).unwrap();
    let left = t.registry.tick(now);
    assert!(
        left.iter()
            .any(|out| matches!(out.event, WorldEvent::LootGone { cube, .. } if cube == bobs.cube))
    );
    let late = t
        .registry
        .drop_loot(world, drop(1, vec![ItemStack::new(RING, 1)]), now)
        .unwrap()
        .waiting[0]
        .cube;
    let lifetime = crate::common::tuning().loot.lifetime;
    assert!(
        !t.registry
            .tick(now + lifetime / 2)
            .iter()
            .any(|out| matches!(out.event, WorldEvent::LootGone { cube, .. } if cube == late))
    );
    assert!(
        t.registry
            .tick(now + lifetime)
            .iter()
            .any(|out| matches!(out.event, WorldEvent::LootGone { cube, .. } if cube == late))
    );
    assert!(t.registry.waiting_loot(world).is_empty());
}

#[test]
fn loot_needs_its_owner_in_its_world() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    assert!(matches!(
        t.registry.drop_loot(
            world,
            drop_for(2, vec![ItemStack::new(POTION, 1)]),
            Instant::now()
        ),
        Err(WorldError::UnknownSession(SessionId(2)))
    ));
    assert!(matches!(
        t.registry.drop_loot(
            WorldId(world.0 + 100),
            drop_for(1, vec![ItemStack::new(POTION, 1)]),
            Instant::now()
        ),
        Err(WorldError::UnknownWorld(_))
    ));
    assert_eq!(t.registry.inventory(SessionId(1)), Some(&Inventory::new()));
}

/// The power rank is the base's and the class level's, 15 at level 1, with no class records,
/// item or bonus in this content.
#[test]
fn the_power_rank_is_the_base_and_the_class_level_s() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(alice).with_base_power_rank(100),
        )
        .unwrap();
    t.join(2, bob);
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(115));
    assert_eq!(
        t.registry.power_rank(SessionId(2)),
        Some(15),
        "the client's own base of 0"
    );
    assert_eq!(t.registry.power_rank(SessionId(3)), None, "in no world");
}

#[test]
fn the_inventory_and_power_rank_go_with_the_player_to_another_world() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.registry
        .create_world(&mut t.store, "adventure-1", WorldKind::Adventure, Some(7))
        .unwrap();
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(alice).with_base_power_rank(100),
        )
        .unwrap();
    let world = hub(&t.registry);
    t.registry
        .drop_loot(
            world,
            drop_for(1, vec![ItemStack::new(POTION, 4)]),
            Instant::now(),
        )
        .unwrap();
    let held = t.registry.inventory(SessionId(1)).cloned().unwrap();
    let decision = t
        .registry
        .request_world_change(
            &mut t.store,
            SessionId(1),
            &WorldTarget::Name("adventure-1".into()),
        )
        .unwrap();
    t.registry.transfer(&mut t.store, &decision).unwrap();
    assert_eq!(t.registry.inventory(SessionId(1)), Some(&held));
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(115));
}

/// With the install's item catalog, an item of each category goes to its container, and the
/// knight's starter weapon to the bag.
#[test]
fn the_installs_items_go_where_their_category_says() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(&root).unwrap();
    let content = WorldContent::from_install(&install, "en").unwrap();
    let ids = crate::common::ids();
    for (category, kind) in [
        ("Equipment", ContainerKind::Adventure),
        ("Items", ContainerKind::Adventure),
        ("Gems", ContainerKind::Adventure),
        ("Building", ContainerKind::Build),
        ("Blocks", ContainerKind::Build),
        ("Decoration", ContainerKind::Build),
        ("Currency", ContainerKind::Currency),
        ("Crafting", ContainerKind::Currency),
        ("Geode", ContainerKind::Geode),
        ("Discovery", ContainerKind::Discovery),
    ] {
        let item = content
            .items
            .items
            .iter()
            .find(|item| item.category == category)
            .unwrap_or_else(|| panic!("no {category} item"));
        let (mut inventory, stack) = (Inventory::new(), ItemStack::new(item.path.clone(), 1));
        let update = inventory.add(&stack, &content.items, &ids, 0).unwrap();
        assert_eq!(
            update
                .changes
                .iter()
                .map(|change| change.container)
                .collect::<Vec<_>>(),
            [kind],
            "{category}: {}",
            item.path
        );
    }
    let mut inventory = Inventory::new();
    inventory
        .add(
            &ItemStack::new("equipment/starterweapon_knight", 1),
            &content.items,
            &ids,
            0,
        )
        .unwrap();
    assert_eq!(inventory.count_of("equipment/starterweapon_knight"), 1);
}

/// A file-backed harness whose content has [`items`].
fn reopen(path: &std::path::Path) -> Harness {
    let content = Arc::new(Arc::unwrap_or_clone(content()).with_items(items()));
    let factory = flat_worlds(&content.blocks);
    Harness::with_factory(Store::open(path).unwrap(), content, Box::new(factory))
}

#[test]
fn held_items_are_stored_and_come_back_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trvd.db");
    let alice;
    let before;
    {
        let mut t = reopen(&path);
        alice = t.account("Alice");
        t.join(1, alice);
        let world = hub(&t.registry);
        t.registry
            .drop_loot(
                world,
                drop_for(1, vec![ItemStack::new(POTION, 3), ItemStack::new(BLOCK, 5)]),
                Instant::now(),
            )
            .unwrap();
        // Written at the next flush, a row per filled slot.
        assert!(t.store.items().load(alice).unwrap().is_empty());
        let report = t.registry.flush_due(&mut t.store, Instant::now()).unwrap();
        assert_eq!(report.items_written, 2);
        let rows = t.store.items().load(alice).unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| (row.container, row.slot, row.prefab.as_str(), row.count))
                .collect::<Vec<_>>(),
            [(201, 0, BLOCK, 5), (203, 0, POTION, 3)]
        );
        // A change before the leave is written by it.
        t.registry
            .drop_loot(
                world,
                drop_for(1, vec![ItemStack::new(POTION, 2)]),
                Instant::now(),
            )
            .unwrap();
        before = t.registry.inventory(SessionId(1)).cloned().unwrap();
        let departure = t.registry.leave(&mut t.store, SessionId(1)).unwrap();
        assert_eq!(departure.saved.unwrap().items_written, 1);
    }
    let mut t = reopen(&path);
    t.join(2, alice);
    let after = t.registry.inventory(SessionId(2)).unwrap();
    assert_eq!(after.count_of(POTION), 5);
    assert_eq!(after.count_of(BLOCK), 5);
    // The same items in the same slots; their ids are new.
    let slots = |inventory: &Inventory| {
        inventory
            .items()
            .map(|(kind, at, slot)| (kind, at, slot.item.prefab.clone(), slot.count))
            .collect::<Vec<_>>()
    };
    assert_eq!(slots(after), slots(&before));
}

#[test]
fn a_stored_item_the_layout_does_not_hold_stays_in_the_store() {
    let mut t = harness();
    let alice = t.account("Alice");
    let row = |slot| libretrv_store::ItemRow {
        container: ContainerKind::Adventure.index(),
        slot,
        prefab: POTION.into(),
        count: 1,
        data: None,
    };
    t.store
        .items()
        .write(alice, &[row(4), row(150), row(199)], &[])
        .unwrap();
    t.join(1, alice);
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(POTION), 1, "the bag holds 150 slots");
    assert!(
        inventory
            .container(ContainerKind::Adventure)
            .unwrap()
            .get(4)
            .is_some()
    );
    // The others wait in the store for a layout that holds them.
    assert_eq!(t.store.items().load(alice).unwrap().len(), 3);
}

#[test]
fn unsaved_changes_discarded_before_a_reset_are_not_written() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    t.registry
        .drop_loot(
            world,
            drop_for(1, vec![ItemStack::new(POTION, 3)]),
            Instant::now(),
        )
        .unwrap();
    assert!(t.registry.discard_unsaved_items(alice));
    assert!(!t.registry.discard_unsaved_items(alice));
    let report = t.registry.flush_due(&mut t.store, Instant::now()).unwrap();
    assert_eq!(report.items_written, 0);
    assert!(t.store.items().load(alice).unwrap().is_empty());
}

#[test]
fn a_new_player_gets_its_starter_items_once() {
    let mut t = harness();
    let alice = t.account("Alice");
    let starter = vec![
        (
            ContainerKind::Class,
            3,
            ItemStack::new("equipment/zq_sword", 1),
        ),
        (ContainerKind::Build, 0, ItemStack::new(BLOCK, 9_999)),
        (
            ContainerKind::Class,
            999,
            ItemStack::new("equipment/zq_far", 1),
        ),
    ];
    let join = |t: &mut Harness, session| {
        t.registry
            .join_hub(
                &mut t.store,
                SessionId(session),
                PlayerSeed::new(alice).with_starter_items(starter.clone()),
            )
            .unwrap();
    };
    join(&mut t, 1);
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of("equipment/zq_sword"), 1);
    assert_eq!(inventory.count_of(BLOCK), 9_999);
    assert_eq!(inventory.count_of("equipment/zq_far"), 0, "no such slot");
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    assert_eq!(t.store.items().load(alice).unwrap().len(), 2);
    // The sword given away, the account still holds items: the next join gives no other.
    t.store
        .items()
        .write(alice, &[], &[(ContainerKind::Class.index(), 3)])
        .unwrap();
    join(&mut t, 2);
    let inventory = t.registry.inventory(SessionId(2)).unwrap();
    assert_eq!(inventory.count_of("equipment/zq_sword"), 0);
    assert_eq!(inventory.count_of(BLOCK), 9_999);
}

/// The containers an [`WorldEvent::InventoryChanged`] names, each with its changed slots.
fn changed(event: &WorldEvent) -> Vec<(ContainerKind, Vec<usize>)> {
    match event {
        WorldEvent::InventoryChanged { update, .. } => update
            .changes
            .iter()
            .map(|change| {
                (
                    change.container,
                    change.slots.iter().map(|(at, _)| *at).collect(),
                )
            })
            .collect(),
        other => panic!("not an inventory change: {other:?}"),
    }
}

/// The prefab and count of slot `at` of `kind` of `session`'s player.
fn held(
    registry: &Registry,
    session: u64,
    kind: ContainerKind,
    at: usize,
) -> Option<(String, u32)> {
    let slot = registry
        .inventory(SessionId(session))?
        .container(kind)?
        .get(at)?;
    Some((slot.item.prefab.clone(), slot.count))
}

#[test]
fn a_players_moves_tell_it_every_slot_and_the_others_the_bags() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let world = hub(&t.registry);
    t.registry
        .drop_loot(
            world,
            drop_for(1, vec![ItemStack::new(POTION, 6), ItemStack::new(BLOCK, 8)]),
            Instant::now(),
        )
        .unwrap();
    let request = |t: &mut Harness, request| {
        t.registry
            .inventory_request(SessionId(1), request, Instant::now(), 1_000)
    };
    let bag = ContainerKind::Adventure;
    // A split: two of the six to slot 4.
    let events = request(
        &mut t,
        InventoryRequest::Swap {
            container: bag,
            from: 0,
            to: 4,
            count: 2,
        },
    )
    .unwrap();
    assert_eq!(held(&t.registry, 1, bag, 0), Some((POTION.into(), 4)));
    assert_eq!(held(&t.registry, 1, bag, 4), Some((POTION.into(), 2)));
    assert_eq!(changed(&to(&events, 1)[0]), [(bag, vec![0, 4])]);
    assert_eq!(changed(&to(&events, 2)[0]), [(bag, vec![0, 4])]);
    // A merge back: slot 4 empties into slot 0.
    request(
        &mut t,
        InventoryRequest::Swap {
            container: bag,
            from: 4,
            to: 0,
            count: 2,
        },
    )
    .unwrap();
    assert_eq!(held(&t.registry, 1, bag, 0), Some((POTION.into(), 6)));
    assert_eq!(held(&t.registry, 1, bag, 4), None);
    // A move in the build bag: Alice alone is told, the build bag being hers.
    let events = request(
        &mut t,
        InventoryRequest::Swap {
            container: ContainerKind::Build,
            from: 0,
            to: 9,
            count: 8,
        },
    )
    .unwrap();
    assert_eq!(
        held(&t.registry, 1, ContainerKind::Build, 9),
        Some((BLOCK.into(), 8))
    );
    assert_eq!(recipients(&events), [1].into());
    // A refusal changes nothing and tells nobody.
    let before = t.registry.inventory(SessionId(1)).cloned();
    assert_eq!(
        request(
            &mut t,
            InventoryRequest::Swap {
                container: bag,
                from: 0,
                to: 4,
                count: 0,
            },
        ),
        Err(InventoryError::Refused(InventoryRefusal::BadCount))
    );
    assert_eq!(
        request(
            &mut t,
            InventoryRequest::Swap {
                container: bag,
                from: 0,
                to: 150,
                count: 1,
            },
        ),
        Err(InventoryError::Refused(InventoryRefusal::InvalidSlot))
    );
    assert_eq!(t.registry.inventory(SessionId(1)).cloned(), before);
    assert_eq!(
        t.registry.inventory_request(
            SessionId(3),
            InventoryRequest::QuickSlot {
                mode: QuickSlotMode::Adventure,
                index: 0,
                global: -1,
            },
            Instant::now(),
            1_000,
        ),
        Err(InventoryError::NotInWorld)
    );
}

/// A quick slot takes only what its mode takes (FACT, `FUN_140788f10`): the adventure mode's the
/// potion, never the hat, which the authority refuses with nothing changed and no answer (FACT,
/// `FUN_1407896f0`), nor the build mode the potion; and a quick slot a store kept naming the hat
/// clears at the next world entry, as the authority's entry check clears it (FACT,
/// `FUN_140789b50`).
#[test]
fn a_quick_slot_refuses_equipment_and_a_world_entry_clears_one_naming_it() {
    use libretrv_world::inventory::QUICK_SLOTS_KEY;
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    let loot = vec![ItemStack::new(POTION, 2), ItemStack::new(HAT, 1)];
    t.registry
        .drop_loot(world, drop_for(1, loot), Instant::now())
        .unwrap();
    // The potion in the bag's slot 0, the hat in its slot 1: globals 0 and 1.
    let quick = |mode, global| InventoryRequest::QuickSlot {
        mode,
        index: 0,
        global,
    };
    let before = t.registry.inventory(SessionId(1)).cloned();
    for (mode, global) in [(QuickSlotMode::Adventure, 1), (QuickSlotMode::Build, 0)] {
        let asked =
            t.registry
                .inventory_request(SessionId(1), quick(mode, global), Instant::now(), 0);
        let refused = InventoryError::Refused(InventoryRefusal::NotForQuickSlot);
        assert_eq!(asked, Err(refused), "{mode:?}");
    }
    assert_eq!(t.registry.inventory(SessionId(1)).cloned(), before);
    // The potion took the first adventure index as it came; the second
    // takes it too.
    let adventure = before
        .unwrap()
        .quick_slots()
        .of(QuickSlotMode::Adventure)
        .to_vec();
    assert_eq!(adventure, [0, -1]);
    let second = InventoryRequest::QuickSlot {
        mode: QuickSlotMode::Adventure,
        index: 1,
        global: 0,
    };
    let events = (t.registry).inventory_request(SessionId(1), second, Instant::now(), 0);
    assert_eq!(recipients(&events.unwrap()), [1].into());
    // A store written before the rule: the adventure mode's second index names the hat.
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let mut meta = t.store.profile().load(alice).unwrap().meta.unwrap().value;
    let extra = meta.extra.get_or_insert_with(|| serde_json::json!({}));
    extra[QUICK_SLOTS_KEY]["0"] = serde_json::json!([0, 1]);
    t.store
        .profile()
        .upsert_profile_meta_local(alice, &meta)
        .unwrap();
    t.join(2, alice);
    let after = t.registry.inventory(SessionId(2)).unwrap();
    assert_eq!(after.quick_slots().of(QuickSlotMode::Adventure), [0, -1]);
}

/// An item that comes into a bag slot fills the current mode's first empty quick slot when the
/// mode takes it (FACT: the authority's 0x5E hears it, `FUN_140789010`, and fills the index,
/// `FUN_1407887e0`), told to its player in the same update as the bag's change: a potion picked
/// up takes the adventure mode's first index; a sword none; more potions onto the stack, a count
/// change alone, nothing; a drink the second index; a scroll, with both taken, none.
#[test]
fn a_potion_picked_up_fills_the_first_empty_adventure_slot_and_a_sword_or_a_full_bar_none() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    let mut pick_up = |prefab, count| {
        let loot = drop_for(1, vec![ItemStack::new(prefab, count)]);
        let outcome = t.registry.drop_loot(world, loot, Instant::now()).unwrap();
        let told = to(&outcome.events, 1)
            .into_iter()
            .find_map(|event| match event {
                WorldEvent::InventoryChanged { update, .. } => Some(update.quick_slots),
                _ => None,
            });
        let inventory = t.registry.inventory(SessionId(1)).unwrap();
        let adventure = inventory
            .quick_slots()
            .of(QuickSlotMode::Adventure)
            .to_vec();
        (told.unwrap_or_default(), adventure)
    };
    let filled = |index, global| {
        vec![libretrv_world::inventory::QuickSlotChange {
            mode: QuickSlotMode::Adventure,
            index,
            global,
        }]
    };
    assert_eq!(pick_up(POTION, 1), (filled(0, 0), vec![0, -1]));
    assert_eq!(pick_up(SWORD, 1), (Vec::new(), vec![0, -1]));
    assert_eq!(pick_up(POTION, 4), (Vec::new(), vec![0, -1]));
    assert_eq!(pick_up(DRINK, 1), (filled(1, 2), vec![0, 2]));
    assert_eq!(pick_up(SCROLL, 1), (Vec::new(), vec![0, 2]));
}

/// The current mode is the one the player's last `SetMode` named, the adventure mode at its join
/// (FACT, `FUN_140789550`; 0x5E field 1's default 0): in the build mode a block picked up fills
/// the build mode's first quick slot and a potion none.
#[test]
fn in_the_build_mode_a_block_picked_up_fills_the_build_bar_and_a_potion_none() {
    use libretrv_world::abilities::AbilityInput;
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    let mode = |t: &Harness| {
        let inventory = t.registry.inventory(SessionId(1)).unwrap();
        inventory.quick_slots().mode()
    };
    assert_eq!(mode(&t), QuickSlotMode::Adventure);
    (t.registry).ability_input(SessionId(1), AbilityInput::Mode(1), Instant::now());
    assert_eq!(mode(&t), QuickSlotMode::Build);
    let loot = vec![ItemStack::new(BLOCK, 5), ItemStack::new(POTION, 1)];
    t.registry
        .drop_loot(world, drop_for(1, loot), Instant::now())
        .unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let quick = inventory.quick_slots();
    assert_eq!(quick.of(QuickSlotMode::Build)[..2], [200, -1]);
    assert_eq!(quick.of(QuickSlotMode::Adventure), [-1, -1]);
}

/// A quick slot names a bag slot, not an item: when its item leaves the slot the quick slot
/// clears, as the authority's (FACT: `FUN_14074ca90` tells the PlayerInventory's listeners an item
/// left a slot, and the 0x5E's clears every index naming it, `FUN_140789050`, `FUN_140788960`), so
/// a sword that drops into the slot of a potion drunk to its last, or of one trashed, is in no
/// quick slot.
#[test]
fn a_quick_slot_clears_when_its_potion_is_used_up_or_trashed_and_names_no_sword_dropped_there() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    let bag = ContainerKind::Adventure;
    let drop = |t: &mut Harness, prefab| {
        let loot = drop_for(1, vec![ItemStack::new(prefab, 1)]);
        t.registry.drop_loot(world, loot, Instant::now()).unwrap();
    };
    let request = |t: &mut Harness, request| {
        (t.registry)
            .inventory_request(SessionId(1), request, Instant::now(), 0)
            .unwrap();
    };
    let quick = |index, global| InventoryRequest::QuickSlot {
        mode: QuickSlotMode::Adventure,
        index,
        global,
    };
    let adventure = |t: &Harness| {
        let inventory = t.registry.inventory(SessionId(1)).unwrap();
        inventory
            .quick_slots()
            .of(QuickSlotMode::Adventure)
            .to_vec()
    };
    // Drunk to its last.
    drop(&mut t, DRINK);
    request(&mut t, quick(0, 0));
    assert_eq!(adventure(&t), [0, -1]);
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let drink = inventory.container(bag).unwrap().get(0).unwrap().item.id;
    let drink = i64::try_from(drink.0).unwrap();
    (t.registry)
        .use_potion(SessionId(1), drink, Instant::now())
        .unwrap();
    assert_eq!(adventure(&t), [-1, -1]);
    drop(&mut t, SWORD);
    assert_eq!(held(&t.registry, 1, bag, 0), Some((SWORD.into(), 1)));
    assert_eq!(adventure(&t), [-1, -1]);
    // Trashed.
    drop(&mut t, POTION);
    request(&mut t, quick(1, 1));
    let trash = InventoryRequest::Trash {
        container: bag,
        at: 1,
        count: 1,
    };
    request(&mut t, trash);
    assert_eq!(adventure(&t), [-1, -1]);
    drop(&mut t, SWORD);
    assert_eq!(held(&t.registry, 1, bag, 1), Some((SWORD.into(), 1)));
    assert_eq!(adventure(&t), [-1, -1]);
}

/// A swap of a potion with a sword: the potion leaves its slot, so the quick slot naming it
/// clears, and the authority puts the potion, come into the sword's slot, in its mode's first
/// empty index that takes it (FACT, `FUN_140789010`, `FUN_1407887e0`): the quick slot goes with
/// the potion and never names the sword.
#[test]
fn a_potions_quick_slot_goes_with_it_in_a_swap_and_never_names_the_sword() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    let loot = vec![ItemStack::new(POTION, 2), ItemStack::new(SWORD, 1)];
    t.registry
        .drop_loot(world, drop_for(1, loot), Instant::now())
        .unwrap();
    let bag = ContainerKind::Adventure;
    let mut request = |request| {
        t.registry
            .inventory_request(SessionId(1), request, Instant::now(), 0)
            .unwrap()
    };
    request(InventoryRequest::QuickSlot {
        mode: QuickSlotMode::Adventure,
        index: 0,
        global: 0,
    });
    request(InventoryRequest::Swap {
        container: bag,
        from: 0,
        to: 1,
        count: 2,
    });
    assert_eq!(held(&t.registry, 1, bag, 0), Some((SWORD.into(), 1)));
    assert_eq!(held(&t.registry, 1, bag, 1), Some((POTION.into(), 2)));
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(
        inventory.quick_slots().of(QuickSlotMode::Adventure),
        [1, -1]
    );
}

#[test]
fn moves_trashes_chests_and_quick_slots_stay_after_a_rejoin() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    t.registry
        .drop_loot(
            world,
            drop_for(
                1,
                vec![
                    ItemStack::new(POTION, 6),
                    ItemStack::new(HAT, 1),
                    ItemStack::new(POTION, 9_999),
                ],
            ),
            Instant::now(),
        )
        .unwrap();
    let bag = ContainerKind::Adventure;
    let chest = ContainerKind::PersonalChest1;
    let mut request = |request| {
        t.registry
            .inventory_request(SessionId(1), request, Instant::now(), 5_000)
            .unwrap()
    };
    // Three of the potions into the first personal chest, wherever they go there.
    request(InventoryRequest::Give {
        from: bag,
        at: 0,
        count: 3,
        to: chest,
        target: None,
    });
    // The hat thrown away: a Shadow hat waits in the Deleted list, noted.
    request(InventoryRequest::Trash {
        container: bag,
        at: 1,
        count: 1,
    });
    // The quick slot of adventure mode 1 names the bag's slot 0, which the potions took the
    // first index of as they came: that one clears.
    let events = request(InventoryRequest::QuickSlot {
        mode: QuickSlotMode::Adventure,
        index: 1,
        global: 0,
    });
    match &to(&events, 1)[0] {
        WorldEvent::InventoryChanged { update, .. } => {
            assert!(update.changes.is_empty());
            assert_eq!(update.quick_slots.len(), 2);
        }
        other => panic!("{other:?}"),
    }
    let before = t.registry.inventory(SessionId(1)).cloned().unwrap();
    assert_eq!(
        before.container(ContainerKind::Deleted).unwrap().trashed(0),
        Some(Trashed {
            at: 5_000,
            reason: 2
        })
    );
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    t.join(2, alice);
    let after = t.registry.inventory(SessionId(2)).unwrap();
    let slots = |inventory: &Inventory| {
        inventory
            .items()
            .map(|(kind, at, slot)| (kind, at, slot.item.prefab.clone(), slot.count))
            .collect::<Vec<_>>()
    };
    assert_eq!(slots(after), slots(&before));
    assert_eq!(after.count_of(POTION), 6 + 9_999);
    assert_eq!(held(&t.registry, 2, chest, 0), Some((POTION.into(), 3)));
    assert_eq!(after.quick_slots().of(QuickSlotMode::Adventure)[1], 0);
    assert_eq!(
        after.container(ContainerKind::Deleted).unwrap().trashed(0),
        Some(Trashed {
            at: 5_000,
            reason: 2
        })
    );
}

#[test]
fn a_sort_follows_the_clients_order_and_merges_the_stacks() {
    let mut t = harness();
    let alice = t.account("Alice");
    t.join(1, alice);
    let world = hub(&t.registry);
    t.registry
        .drop_loot(
            world,
            drop_for(1, vec![ItemStack::new(POTION, 4), ItemStack::new(HAT, 1)]),
            Instant::now(),
        )
        .unwrap();
    let bag = ContainerKind::Adventure;
    let mut request = |request| {
        t.registry
            .inventory_request(SessionId(1), request, Instant::now(), 1_000)
    };
    // A split leaves two stacks of potions, slots 0 and 7, the hat at 1.
    request(InventoryRequest::Swap {
        container: bag,
        from: 0,
        to: 7,
        count: 1,
    })
    .unwrap();
    let hat = t
        .registry
        .inventory(SessionId(1))
        .unwrap()
        .container(bag)
        .unwrap()
        .get(1)
        .unwrap()
        .item
        .id;
    // The client wants the hat first: the potions merge and close up behind it.
    let events = t
        .registry
        .inventory_request(
            SessionId(1),
            InventoryRequest::Sort {
                container: bag,
                first: 0,
                end: 150,
                order: vec![(0, hat)],
            },
            Instant::now(),
            1_000,
        )
        .unwrap();
    assert_eq!(held(&t.registry, 1, bag, 0), Some((HAT.into(), 1)));
    assert_eq!(held(&t.registry, 1, bag, 1), Some((POTION.into(), 4)));
    assert_eq!(held(&t.registry, 1, bag, 7), None);
    assert_eq!(changed(&to(&events, 1)[0]), [(bag, vec![0, 1, 7])]);
    // Another sort within a second is refused.
    assert_eq!(
        t.registry.inventory_request(
            SessionId(1),
            InventoryRequest::Sort {
                container: bag,
                first: 0,
                end: 150,
                order: Vec::new(),
            },
            Instant::now(),
            1_000,
        ),
        Err(InventoryError::Refused(InventoryRefusal::TooSoon))
    );
}

#[test]
fn a_grant_reaches_a_player_in_a_world_at_once_and_all_or_nothing() {
    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let change = t
        .registry
        .grant_items(
            &mut t.store,
            alice,
            &[ItemStack::new(POTION, 12), ItemStack::new(BLOCK, 3)],
            &[],
        )
        .unwrap();
    assert!(change.online);
    assert_eq!(changed(&to(&change.events, 1)[0]).len(), 2);
    assert_eq!(
        changed(&to(&change.events, 2)[0]),
        [(ContainerKind::Adventure, vec![0])]
    );
    let held = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!((held.count_of(POTION), held.count_of(BLOCK)), (12, 3));
    // A grant with a prefab the catalog lacks gives nothing, the good stack before it included.
    let before = t.registry.inventory(SessionId(1)).cloned();
    assert!(matches!(
        t.registry.grant_items(
            &mut t.store,
            alice,
            &[
                ItemStack::new(POTION, 1),
                ItemStack::new("item/zq_unknown", 1)
            ],
            &[],
        ),
        Err(GrantError::Refused(InventoryRefusal::UnknownItem))
    ));
    assert_eq!(t.registry.inventory(SessionId(1)).cloned(), before);
    // A removal: five of the potions.
    let change = t
        .registry
        .take_items(&mut t.store, alice, ContainerKind::Adventure, 0, 5, &[])
        .unwrap();
    assert_eq!(
        changed(&to(&change.events, 1)[0]),
        [(ContainerKind::Adventure, vec![0])]
    );
    assert_eq!(
        t.registry.inventory(SessionId(1)).unwrap().count_of(POTION),
        7
    );
    assert!(matches!(
        t.registry
            .take_items(&mut t.store, alice, ContainerKind::Adventure, 0, 8, &[]),
        Err(GrantError::Refused(InventoryRefusal::BadCount))
    ));
    // Written at the next flush, as the player's own changes are.
    t.registry.flush_due(&mut t.store, Instant::now()).unwrap();
    let rows = t.store.items().load(alice).unwrap();
    assert_eq!(rows.len(), 2);
}

#[test]
fn a_grant_to_an_account_in_no_world_is_stored_beside_its_starter_items() {
    let mut t = harness();
    let alice = t.account("Alice");
    let starter = vec![(ContainerKind::Build, 0, ItemStack::new(BLOCK, 100))];
    // A new account: its starter items first, then the grant, written at once.
    let change = t
        .registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(POTION, 4)], &starter)
        .unwrap();
    assert!(!change.online && change.events.is_empty());
    let rows = t.store.items().load(alice).unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| (row.container, row.slot, row.prefab.as_str(), row.count))
            .collect::<Vec<_>>(),
        [(201, 0, BLOCK, 100), (203, 0, POTION, 4)]
    );
    let held = t
        .registry
        .held_items(&mut t.store, alice, &starter)
        .unwrap();
    assert_eq!((held.count_of(POTION), held.count_of(BLOCK)), (4, 100));
    // A full bag refuses; the store keeps what it held.
    let full = vec![ItemStack::new(POTION, 9_999); 150];
    assert!(matches!(
        t.registry.grant_items(&mut t.store, alice, &full, &starter),
        Err(GrantError::Refused(InventoryRefusal::NoRoom))
    ));
    assert_eq!(t.store.items().load(alice).unwrap().len(), 2);
    // A removal offline, and the join finds the rest without new starter items.
    t.registry
        .take_items(
            &mut t.store,
            alice,
            ContainerKind::Adventure,
            0,
            1,
            &starter,
        )
        .unwrap();
    t.registry
        .join_hub(
            &mut t.store,
            SessionId(1),
            PlayerSeed::new(alice).with_starter_items(starter.clone()),
        )
        .unwrap();
    let held = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!((held.count_of(POTION), held.count_of(BLOCK)), (3, 100));
}

/// A community chest is shared, stored at the flush, and kept while it holds items.
#[test]
fn a_community_chest_is_shared_stored_and_kept_while_it_holds_items() {
    use libretrv_world::chests::{COMMUNITY_CHESTS, ChestError, ChestMove};
    use libretrv_world::{BlockPos, Rotation};

    let mut t = harness();
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    t.join(1, alice);
    t.join(2, bob);
    let surface = libretrv_world::provisional::FLAT_SURFACE_Y;
    let near = Position::new(40.5, surface as f32 + 1.0, 42.5);
    for session in [1, 2] {
        t.registry
            .move_player(SessionId(session), near, Rotation::default(), [0.0; 3])
            .unwrap();
    }
    let cell = BlockPos::new(40, surface + 1, 40);
    let placed = t
        .registry
        .place_object(&mut t.store, SessionId(1), COMMUNITY_CHESTS[0], cell, 0)
        .unwrap();
    let chest = placed.object.entity.unwrap();
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(POTION, 5)], &[])
        .unwrap();
    let now = Instant::now();
    let deposit = ChestMove::Deposit {
        from: ContainerKind::Adventure,
        at: 0,
        count: 3,
        target: None,
    };
    let events = t
        .registry
        .chest_move(&mut t.store, SessionId(1), chest, deposit, now)
        .unwrap();
    for session in [1, 2] {
        assert!(to(&events, session).iter().any(|event| matches!(
            event,
            WorldEvent::ChestChanged { chest: c, change }
                if *c == chest && change.slots[0].1.as_ref().map(|s| s.count) == Some(3)
        )));
    }
    assert_eq!(
        t.registry.inventory(SessionId(1)).unwrap().count_of(POTION),
        2
    );
    // Bob takes two of them into his bag.
    let withdraw = |count| ChestMove::Withdraw {
        at: 0,
        count,
        to: ContainerKind::Adventure,
        target: None,
    };
    t.registry
        .chest_move(&mut t.store, SessionId(2), chest, withdraw(2), now)
        .unwrap();
    assert_eq!(
        t.registry.inventory(SessionId(2)).unwrap().count_of(POTION),
        2
    );
    // Too many, no chest, or out of reach: refused.
    assert!(matches!(
        t.registry
            .chest_move(&mut t.store, SessionId(2), chest, withdraw(5), now),
        Err(ChestError::Refused(InventoryRefusal::BadCount))
    ));
    assert!(matches!(
        t.registry.chest_move(
            &mut t.store,
            SessionId(2),
            EntityId(99_999),
            withdraw(1),
            now
        ),
        Err(ChestError::Refused(InventoryRefusal::NoAccess))
    ));
    t.registry
        .move_player(
            SessionId(2),
            Position::new(90.5, surface as f32 + 1.0, 90.5),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
    assert!(matches!(
        t.registry
            .chest_move(&mut t.store, SessionId(2), chest, withdraw(1), now),
        Err(ChestError::Refused(InventoryRefusal::NoAccess))
    ));
    // Stored at the flush: one potion in slot 0.
    t.registry.flush_due(&mut t.store, now).unwrap();
    let rows = t.store.chest_items().load(placed.object.id).unwrap();
    assert_eq!(
        rows.iter().map(|r| (r.slot, r.count)).collect::<Vec<_>>(),
        [(0, 1)]
    );
    // Holding it, the chest stays; emptied, its owner takes it away.
    assert!(
        t.registry
            .remove_object(&mut t.store, SessionId(1), cell, now)
            .is_err()
    );
    t.registry
        .chest_move(&mut t.store, SessionId(1), chest, withdraw(1), now)
        .unwrap();
    t.registry
        .remove_object(&mut t.store, SessionId(1), cell, now)
        .unwrap();
}

/// The Ego Potion's use (FACT, the install: `item/consumable/head_big` spawns
/// `effects/effect_head_big`, a unique 0x156 of factor 3 with s1 f6 for 60 s): it takes one and
/// scales its player's head, not its body, until its time runs out; a second use while it runs is
/// answered `OnBlocked (true, "")` and takes nothing (FACT `FUN_140675090`, `FUN_140138e00`).
#[test]
fn an_ego_potion_scales_the_head_for_its_time_and_a_second_use_while_it_runs_is_blocked() {
    use libretrv_content::tables::{Effect, EffectBase, EffectDetail, Prefab, Prefabs, prefab_key};
    const EGO: &str = "item/consumable/zq_head_big";
    const BIG_HEAD: &str = "effects/zq_effect_head_big";
    let base = EffectBase {
        world_check: true,
        duration: 60.0,
        player_factor: 1.0,
        unique: true,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let detail = EffectDetail::Resize {
        factor: 3.0,
        other_parts: true,
    };
    let big_head = Prefab {
        path: prefab_key(BIG_HEAD),
        components: vec![0x156, 0x104],
        effect: Some(Effect {
            component: 0x156,
            base,
            detail,
        }),
        ..Prefab::default()
    };
    let ego = ItemDef {
        category: "Items".into(),
        stackable: true,
        components: vec![0x00, 0x62, 0x68, 0x31C],
        spawns: vec![BIG_HEAD.into()],
        ..ItemDef::new(EGO)
    };
    let mut items = items().items;
    items.push(ego);
    let content = Arc::unwrap_or_clone(content()).with_items(ItemCatalog::from_items(items));
    let content = Arc::new(content.with_prefabs(Prefabs::from_prefabs([big_head])));
    let factory = flat_worlds(&content.blocks);
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory));
    let alice = t.account("Alice");
    let entity = joined_entity(&t.join(1, alice), 1);
    let world = hub(&t.registry);
    let start = Instant::now();
    let loot = drop_for(1, vec![ItemStack::new(EGO, 2)]);
    t.registry.drop_loot(world, loot, start).unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let potion = inventory.container(ContainerKind::Adventure).unwrap();
    let potion = i64::try_from(potion.get(0).unwrap().item.id.0).unwrap();
    assert!(t.registry.effect_use_of(SessionId(1), potion));
    let head = |events: &[libretrv_world::Outgoing]| {
        events.iter().find_map(|out| match out.event {
            WorldEvent::PlayerHeadResized { player, factor } if player == entity => Some(factor),
            _ => None,
        })
    };
    let resized = |events: &[libretrv_world::Outgoing]| {
        (events.iter()).any(|out| matches!(out.event, WorldEvent::PlayerResized { .. }))
    };
    let used = (t.registry)
        .use_effect_item(SessionId(1), potion, start)
        .unwrap();
    assert_eq!(head(&used), Some(3.0));
    assert!(!resized(&used), "the body keeps its size");
    let count = |t: &Harness| t.registry.inventory(SessionId(1)).unwrap().count_of(EGO);
    assert_eq!(count(&t), 1);
    let again = start + Duration::from_secs(30);
    let blocked = (t.registry)
        .use_effect_item(SessionId(1), potion, again)
        .unwrap();
    let answers: Vec<_> = (blocked.iter())
        .filter_map(|out| match &out.event {
            WorldEvent::ConsumableBlocked {
                applied, reason, ..
            } => Some((*applied, reason.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(answers, [(true, String::new())]);
    assert_eq!(head(&blocked), None);
    assert_eq!(count(&t), 1, "the item stays");
    assert_eq!(
        head(&t.registry.tick(start + Duration::from_secs(59))),
        None
    );
    assert_eq!(
        head(&t.registry.tick(start + Duration::from_secs(61))),
        Some(1.0)
    );
}

/// The Inert Geode's cap and Monday Delve Day (U38). A Volatile Geode at the Loot Collector
/// yields its Inert Geodes up to the cap (0x3C2 f0, 600) and no further: one whose yield would
/// pass it stays whole and the window is told the bag is full, until a wallet's expansion (0x3C4,
/// +200) makes room. On a Monday the day's `LootTable_Global_Mon` doubles a kill's Inert Geodes,
/// Crystals and Shadow Shards, a Patron's three times; on a Tuesday they come as rolled.
#[test]
fn an_inert_geode_stack_stops_at_its_cap_and_a_monday_sets_the_delve_multipliers() {
    use libretrv_content::tables::{DeconstructBook, Material, YieldRule, upgrade_station};
    use libretrv_world::deconstruct::UNLOCKED_TAG;
    use libretrv_world::inventory::global_slot;
    use libretrv_world::item_limits::ItemLimits;
    use libretrv_world::loot_tags::{RollAt, Source};

    const GEODE: &str = "item/currency/delve_basic";
    const VOLATILE: &str = "item/delve/zq_volatile_geode";
    const CRYSTAL: &str = "item/crafting/crystal";
    const SHARD: &str = "item/crafting/shadowshard";
    let item = |path: &str, category: &str, tags: Vec<String>| ItemDef {
        category: category.into(),
        stackable: true,
        tags,
        ..ItemDef::new(path)
    };
    let volatile_tags = vec!["zq_volatile".to_owned(), UNLOCKED_TAG.to_owned()];
    let volatile = ItemDef {
        item_type: 0,
        ..item(VOLATILE, "Items", volatile_tags)
    };
    let defs = vec![item(GEODE, "Currency", Vec::new()), volatile];
    let mut content = Arc::unwrap_or_clone(content()).with_items(ItemCatalog::from_items(defs));
    let rule = YieldRule {
        tags: vec!["zq_volatile".into()],
        fixed: vec![Material {
            prefab: GEODE.into(),
            count: 200,
        }],
        ..YieldRule::default()
    };
    let kind = upgrade_station::DECONSTRUCTOR;
    content.deconstruct = DeconstructBook::default().with_table(0, kind, "items", vec![rule]);
    // The install names Monday's global table (FACT, prefabs/loot/dailybonus f4).
    content.daily_bonus.tables = [(0, vec!["LootTable_Global_Mon".to_owned()])].into();
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let alice = t.account("Alice");
    t.join(1, alice);
    let stacks = [ItemStack::new(GEODE, 200), ItemStack::new(VOLATILE, 3)];
    t.registry
        .grant_items(&mut t.store, alice, &stacks, &[])
        .unwrap();
    t.registry
        .set_item_limits(ItemLimits::new([(GEODE.to_owned(), 600, 800)]));
    let standing = t.hub().player(SessionId(1)).unwrap().position;
    // Collects one Volatile Geode: whether the window was told the bag is full.
    let collect = |registry: &mut Registry| {
        let held = registry.inventory(SessionId(1)).unwrap().items();
        let held = held.filter(|(.., slot)| slot.item.prefab == VOLATILE);
        let (bag, at, _) = held.into_iter().next().expect("a Volatile Geode");
        let slot = global_slot(bag, at).unwrap();
        let told = registry
            .deconstruct(SessionId(1), &[(slot, 1)], Some((standing, kind)), 1_000)
            .unwrap();
        told.iter()
            .any(|out| matches!(out.event, WorldEvent::DeconstructFailed { full: true, .. }))
    };
    let count =
        |registry: &Registry, prefab| registry.inventory(SessionId(1)).unwrap().count_of(prefab);
    assert!(!collect(&mut t.registry));
    assert!(!collect(&mut t.registry));
    assert_eq!(
        (count(&t.registry, GEODE), count(&t.registry, VOLATILE)),
        (600, 1)
    );
    assert!(collect(&mut t.registry), "past the cap: refused, full");
    assert_eq!(
        (count(&t.registry, GEODE), count(&t.registry, VOLATILE)),
        (600, 1)
    );
    let wallet = [(GEODE.to_owned(), 200)].into();
    t.registry.set_expansions(alice, wallet);
    assert!(!collect(&mut t.registry));
    assert_eq!(
        (count(&t.registry, GEODE), count(&t.registry, VOLATILE)),
        (800, 0)
    );

    // A kill's loot on a Monday (bit 0) and a Tuesday (bit 1), a Patron's and not.
    let kill = |days: u8, patron: bool| {
        let mut at = RollAt::new(0, 8);
        (at.days, at.source, at.patron) = (days, Some(Source::Kill), patron);
        let mut loot = [GEODE, CRYSTAL, SHARD].map(|path| ItemStack::new(path, 5));
        at.boost(&content, &mut loot, 7);
        loot.map(|stack| stack.count)
    };
    assert_eq!(kill(1, false), [10, 10, 10]);
    assert_eq!(kill(1, true), [15, 15, 15]);
    assert_eq!(kill(2, true), [5, 5, 5]);
}
