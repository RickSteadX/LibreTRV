//! The quest framework's signals (C3, target/agents/notes/quests2/plan.md): what a request puts in
//! a bag or takes from it is told to the objectives from the bag, by its cause (`bag`); every
//! binding of a slot type, whatever request made it, raises `Equipped`; each served world is
//! entered as the official server named it (`identity`); a begin on a wild plant names its
//! interactive.

use std::collections::BTreeMap;

use libretrv_content::tables::{Activities, Activity, Objective};
use libretrv_store::{World, WorldKind};
use libretrv_world::adventures::Held;
use libretrv_world::inventory::ContainerKind;
use libretrv_world::worlds::ZoneLevel;

use super::*;
use crate::world::host::BagCause;
use crate::world::host::identity::{WorldIdentity, world_identity};

/// The catch-all steps [`watch`] holds: every item used, every item come, every loot come.
const WATCHED: [(&str, &str); 3] = [
    ("signals_used", "itemconsumed"),
    ("signals_came", "itemacquired"),
    ("signals_looted", "itemLooted"),
];

/// A step of `kind` no play completes.
fn step(kind: &str) -> Objective {
    Objective {
        kind: kind.into(),
        count: 1_000_000,
        ..Objective::default()
    }
}

/// Puts `steps` in the host's book and holds them on `session`'s player.
fn hold(f: &mut Fixture, session: SessionId, steps: &[(&str, Objective)]) {
    let mut content = libretrv_world::WorldContent::clone(f.host.registry.content());
    let mut book = Activities::clone(&content.activities);
    for (id, objective) in steps {
        let activity = Activity {
            id: (*id).into(),
            name: format!("{id}_name"),
            category: 1,
            duration: -1.0,
            objective: objective.clone(),
            ..Activity::default()
        };
        book.by_id.insert((*id).into(), activity);
    }
    content.activities = Arc::new(book);
    f.host.registry.set_content(Arc::new(content));
    f.host.with_record(session, |record| {
        for (id, _) in steps {
            record.held.push(Held {
                id: (*id).into(),
                category: 1,
                ..Held::default()
            });
        }
    });
}

/// The progress of `session`'s player's step `id`.
fn progress(f: &Fixture, session: SessionId, id: &str) -> i64 {
    let record = f.host.quest_record(session).unwrap();
    record.get(id).map_or(0, |held| held.progress)
}

/// Holds the steps [`WATCHED`] names on `session`'s player.
fn watch(f: &mut Fixture, session: SessionId) {
    let steps = WATCHED.map(|(id, kind)| (id, step(kind)));
    hold(f, session, &steps);
}

/// `session`'s bag by prefab: every container but the ability bar.
fn bag(f: &Fixture, session: SessionId) -> BTreeMap<String, i64> {
    let inventory = f.host.registry.inventory(session).unwrap();
    let mut counts = BTreeMap::<String, i64>::new();
    for (kind, _, slot) in inventory.items() {
        if kind != ContainerKind::Bar {
            *counts.entry(slot.item.prefab.clone()).or_default() += i64::from(slot.count);
        }
    }
    counts
}

/// What `request` did to `session`'s bag once the store thread reported it at the job's end,
/// and what the watched steps counted: `[left, came]` and `[used, came, looted]`.
fn told(
    f: &mut Fixture,
    session: SessionId,
    request: impl FnOnce(&mut Fixture),
) -> ([i64; 2], [i64; 3]) {
    let counted = |f: &Fixture| WATCHED.map(|(id, _)| progress(f, session, id));
    let (before, was) = (bag(f, session), counted(f));
    request(f);
    // The store thread's report after the job (`crate::store_actor`).
    f.host.bag_moved(&mut f.store, BagCause::Play);
    let (after, now) = (bag(f, session), counted(f));
    let prefabs: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let (mut left, mut came) = (0, 0);
    for prefab in prefabs {
        let of = |held: &BTreeMap<String, i64>| held.get(prefab).copied().unwrap_or(0);
        let by = of(&after) - of(&before);
        if by < 0 {
            left -= by;
        } else {
            came += by;
        }
    }
    let delta = [0, 1, 2].map(|at| now[at] - was[at]);
    ([left, came], delta)
}

/// The id of the first stack of `prefab` in `session`'s bag, and its container's index.
fn stack_of(f: &Fixture, session: SessionId, prefab: &str) -> (i64, u32) {
    let inventory = f.host.registry.inventory(session).unwrap();
    let (kind, _, slot) = (inventory.items())
        .find(|(.., slot)| slot.item.prefab == prefab)
        .unwrap();
    (i64::try_from(slot.item.id.0).unwrap(), kind.index())
}

/// F3, F14: a box opened under its Key rule takes the box and its key, both uses; what it holds
/// comes. An admin's grant of them is no play.
#[test]
fn a_boxs_key_and_contents_are_told_from_the_bag() {
    use libretrv_content::tables::{ItemCatalog, ItemDef, Material, lockbox_rule};
    const KEY: &str = "item/key/zq_heap_key";
    let key = ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(KEY)
    };
    let mut f = heap_fixture_with(synthetic(), vec![key], |content| {
        let mut items: Vec<ItemDef> = content.items.under("").cloned().collect();
        for item in items.iter_mut().filter(|item| item.path == HEAP) {
            let rules = &mut item.lockbox.as_mut().unwrap().rules;
            rules[0].kind = lockbox_rule::KEY;
            rules[0].costs = vec![Material {
                prefab: KEY.into(),
                count: 1,
            }];
        }
        let lockbox = items.iter().find(|item| item.path == HEAP);
        assert!(lockbox.and_then(|item| item.lockbox.as_ref()).is_some());
        *content = content.clone().with_items(ItemCatalog::from_items(items));
    });
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let session = SessionId(1);
    watch(&mut f, session);
    let stacks = [HEAP, KEY].map(|prefab| libretrv_world::ItemStack::new(prefab, 1));
    let granted = told(&mut f, session, |f| {
        let store = &mut f.store;
        let given = f
            .host
            .grant_items(store, Actor::server(), "test", alice, &stacks, "test");
        given.unwrap();
    });
    assert_eq!(granted, ([0, 2], [0, 0, 0]), "an admin's grant is no play");
    let (heap, bag) = stack_of(&f, session, HEAP);
    let opened = told(&mut f, session, |f| {
        let store = &mut f.store;
        let opened = f
            .host
            .open_box(store, session, heap, bag, lockbox_rule::KEY);
        opened.unwrap();
    });
    drain(&mut to_alice);
    let ([left, came], [used, got, looted]) = opened;
    assert_eq!((left, used), (2, 2), "the box and its key");
    assert!(came > 0 && got == came && looted == 0, "{opened:?}");
}

/// F5 and crafts: a lesson learnt is a use; a craft's materials are used and its results come.
#[test]
fn a_lesson_learnt_and_a_craft_are_told_from_the_bag() {
    let mut f = crafting_fixture(bench(&["recipe_zq_lamp"]));
    let (station, mut to_alice, _) = at_station(&mut f, 3);
    let session = SessionId(1);
    watch(&mut f, session);
    let lesson = give_lesson(&mut f);
    let learnt = told(&mut f, session, |f| {
        f.host.consume_item(&mut f.store, session, lesson);
    });
    assert_eq!(learnt.0[0], 1, "the lesson left");
    assert_eq!((learnt.1[0], learnt.1[1]), (learnt.0[0], learnt.0[1]));
    let crafted = told(&mut f, session, |f| {
        let (station, at) = (station as i64, Instant::now());
        f.host
            .begin_craft(&mut f.store, session, "recipe_zq_lamp", 1, station, at);
        f.host.think(&mut f.store, at);
    });
    drain(&mut to_alice);
    let ([left, came], [used, got, looted]) = crafted;
    assert!(left > 0 && came > 0, "{crafted:?}");
    assert_eq!((used, got, looted), (left, came, 0));
}

/// F1: the Reliquary Revealer's slot takes its reliquary, a use; the Space Expander that opens a
/// slot too.
#[test]
fn a_timed_loot_slot_takes_its_item_as_a_use() {
    use super::geode_timed_loot::{GLOWING, UNLOCKER, at, call, row, timed_fixture};
    use crate::world::host::geode::REVEALER_COMPONENT;
    use crate::world::host::timed_loot;
    let rows = [row(0, GLOWING, 1, Some(150)), row(1, UNLOCKER, 1, None)];
    let (mut f, mut to_alice) = timed_fixture(&rows);
    let (session, start) = (SessionId(1), Instant::now());
    watch(&mut f, session);
    let ask = |name: &str, params: &[i64]| call(name, REVEALER_COMPONENT, params);
    let ((global, item), unlocker) = (at(&f, 0), at(&f, 1));
    let slotted = told(&mut f, session, |f| {
        let set = ask("SetSlot", &[0, global, item]);
        timed_loot::set_slot(&mut f.host, &mut f.store, session, &set, start);
    });
    assert_eq!(slotted, ([1, 0], [1, 0, 0]));
    let unlocked = told(&mut f, session, |f| {
        let unlock = ask("UnlockNextSlot", &[unlocker.0]);
        timed_loot::unlock_next_slot(&mut f.host, &mut f.store, session, &unlock, start);
    });
    drain(&mut to_alice);
    assert_eq!(unlocked, ([1, 0], [1, 0, 0]));
}

/// F4, loot: a block placed from the bag is a use of it; broken, its item comes back as loot.
#[test]
fn a_block_placed_is_a_use_and_broken_comes_back_as_loot() {
    use libretrv_content::tables::{
        ItemCatalog, ItemDef, PlaceableItem, PlaceableItems, PlacementMaterial,
    };
    use libretrv_world::block_kinds::Primal;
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
    };
    let items = PlaceableItems {
        items: vec![primal],
    };
    content.blocks = std::mem::take(&mut content.blocks)
        .with_items(&items)
        .unwrap();
    let def = ItemDef {
        category: "Blocks".into(),
        stackable: true,
        ..ItemDef::new(blue)
    };
    content.items = ItemCatalog::from_items(vec![def]).into();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.step(1, [40.0, 0.0, 0.0]);
    let session = SessionId(1);
    watch(&mut f, session);
    let granted = told(&mut f, session, |f| {
        let stack = [libretrv_world::ItemStack::new(blue, 2)];
        let actor = Actor::server();
        let store = &mut f.store;
        (f.host
            .grant_items(store, actor, "inventory.grant", alice, &stack, "test"))
        .unwrap();
    });
    assert_eq!(granted, ([0, 2], [0, 0, 0]), "an admin's grant");
    let cell = [105, 85, 64];
    let placed = told(&mut f, session, |f| {
        let place = BuildRequest::Place {
            pos: cell,
            item: bytes::Bytes::from_static(blue.as_bytes()),
            to: None,
            tool: 0,
        };
        f.host.build(&mut f.store, session, place, Instant::now());
    });
    assert_eq!(placed, ([1, 0], [1, 0, 0]));
    let broken = told(&mut f, session, |f| {
        let destroy = BuildRequest::Destroy { pos: cell };
        f.host.build(&mut f.store, session, destroy, Instant::now());
    });
    drain(&mut to_alice);
    assert_eq!(broken, ([0, 1], [0, 1, 1]));
}

/// An inventory's own moves and trashes, and an admin's grant and take, tell nothing.
#[test]
fn moves_trashes_and_admin_changes_tell_nothing() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let session = SessionId(1);
    watch(&mut f, session);
    let swap = InventoryRequest::Swap {
        container: ContainerKind::Build,
        from: 0,
        to: 1,
        count: 9_999,
    };
    let trash = InventoryRequest::Trash {
        container: ContainerKind::Build,
        at: 0,
        count: 1,
    };
    for request in [swap, trash] {
        let asked = format!("{request:?}");
        let moved = told(&mut f, session, |f| {
            (f.host.inventory_request(session, request, Instant::now())).unwrap();
        });
        assert_eq!(moved.1, [0, 0, 0], "{asked}");
    }
    let taken = told(&mut f, session, |f| {
        let store = &mut f.store;
        let taken = f.host.take_items(
            store,
            Actor::server(),
            alice,
            ContainerKind::Build,
            1,
            Some(1),
        );
        taken.unwrap();
    });
    drain(&mut to_alice);
    assert_eq!(taken, ([1, 0], [0, 0, 0]));
}

/// F2: each slot type bound by its own path raises `Equipped`: gear by an equip, a collectable
/// chosen, the geode loadout's module.
#[test]
fn each_slot_type_bound_by_its_own_path_raises_equipped() {
    use crate::world::content::SYNTHETIC_MARK;
    let equipped = |slot: i64| Objective {
        slots: vec![slot],
        ..step("equipped")
    };
    // Gear: a weapon equipped, unbound, equipped again by its request (the class gear's types).
    let (mut f, mut to_alice, _) = picker_fixture();
    let session = SessionId(1);
    let gear = Objective {
        slots: (0..7).collect(),
        ..step("equipped")
    };
    hold(&mut f, session, &[("weapon", gear)]);
    let weapon = PICKER_WEAPONS[0].0;
    f.host.equip_prefab(&mut f.store, session, weapon).unwrap();
    assert_eq!(progress(&f, session, "weapon"), 1);
    let slot = 700 + 16 * 6 + 3;
    f.host
        .equip_request(&mut f.store, session, slot, EquipRequest::Unequip)
        .unwrap();
    assert_eq!(progress(&f, session, "weapon"), 1, "an unbinding is none");
    f.host
        .equip_request(&mut f.store, session, slot, EquipRequest::Equip)
        .unwrap();
    assert_eq!(progress(&f, session, "weapon"), 2);
    drain(&mut to_alice);

    // A collectable chosen binds its kind's bar slot (a mount's 12).
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    f.collect(alice, &[(2, mount.clone())]);
    let (mut to_alice, _) = f.join(1, alice, 41);
    hold(&mut f, session, &[("mount", equipped(12))]);
    f.host.equip(&mut f.store, session, 2, &mount).unwrap();
    assert_eq!(progress(&f, session, "mount"), 1);
    drain(&mut to_alice);

    // The geode loadout: a module bound by its own request (the barrier for slot type 43).
    use super::geode_loadout::{join_in, loadout_fixture, select, write_rows};
    let (mut f, cave) = loadout_fixture();
    let alice = f.account("Alice");
    write_rows(&mut f, alice);
    let mut to_alice = join_in(&mut f, cave, 1, alice);
    hold(&mut f, session, &[("module", equipped(43))]);
    let t0 = Instant::now();
    select(&mut f, 1, (1906, 43), t0);
    f.host.think(&mut f.store, t0 + Duration::from_millis(91));
    drain(&mut to_alice);
    assert_eq!(progress(&f, session, "module"), 1);
}

/// A world of each kind trvd serves, as the store holds it, and a delve's current zone level: an
/// adventure world of a tier, the Everdark at both its levels, the Sky Realm, the tutorial world,
/// the Shadow Tower's lobby and a run, a delve at level 2, a cave, the others of their kinds.
pub(super) fn served_worlds() -> Vec<(World, Option<ZoneLevel>)> {
    let everdark = |n| {
        let key = libretrv_world::worlds::WorldKey::everdark();
        libretrv_world::worlds::adventure2::world_name(key, ZoneLevel::new(n).unwrap())
    };
    let drowned = |n| {
        let key =
            libretrv_world::worlds::WorldKey::of("drowned").expect("the Drowned World's file");
        libretrv_world::worlds::adventure2::world_name(key, ZoneLevel::new(n).unwrap())
    };
    let rows = [
        world_row(WorldKind::Hub, "hub", None),
        world_row(WorldKind::GeodeHub, "geode_hub", None),
        world_row(WorldKind::Adventure, "adventure-5", Some(5)),
        world_row(WorldKind::Adventure, &everdark(11), None),
        world_row(WorldKind::Adventure, &everdark(12), None),
        world_row(WorldKind::Adventure, &drowned(12), None),
        world_row(WorldKind::SkyRealm, "sky", None),
        world_row(WorldKind::Tutorial, "tutorial", None),
        world_row(WorldKind::TowerLobby, "shadowtower_lobby", None),
        world_row(WorldKind::Run, "run-1", Some(3)),
        world_row(WorldKind::Delve, "delve-1", None),
        world_row(WorldKind::GeodeCave, "geode_cave_a-1", None),
        world_row(WorldKind::Cornerstone, "home", None),
        world_row(WorldKind::Club, "club", None),
        world_row(WorldKind::VaultClub, "vault", None),
        world_row(WorldKind::Minigame, "coins", None),
    ];
    let delve = |row: &World| {
        (row.kind == WorldKind::Delve)
            .then(|| ZoneLevel::new(2))
            .flatten()
    };
    rows.into_iter()
        .map(|row| (row.clone(), delve(&row)))
        .collect()
}

/// A store row of `kind` named `name`, of `tier` and generated from a seed.
fn world_row(kind: WorldKind, name: &str, tier: Option<u8>) -> World {
    World {
        id: libretrv_store::WorldId(1),
        name: name.into(),
        kind,
        seed: Some(7),
        profile_id: None,
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        pvp: false,
        protection: true,
        tier,
        recipe: Some(1),
        overflow: false,
    }
}

/// F10: every served world kind's identity is the official server's: its world type's name, its
/// zone level and its portal key (the Everdark `Adventure` at adventure2portal_shadow, 11 or 12,
/// FACT expertise_gems_42 and data/adventure2/everdark.yaml); entered, it moves the
/// `requestWorld` steps that name it.
#[test]
fn each_served_world_kind_is_entered_as_the_official_server_named_it() {
    let expected = [
        ("Hub", None, None),
        ("Hub", None, Some("geode_hub")),
        (
            "Adventure",
            ZoneLevel::new(5),
            Some("adventureportal_zonelevel_5"),
        ),
        (
            "Adventure",
            ZoneLevel::new(11),
            Some("adventure2portal_shadow"),
        ),
        (
            "Adventure",
            ZoneLevel::new(12),
            Some("adventure2portal_shadow"),
        ),
        (
            "Adventure",
            ZoneLevel::new(12),
            Some("adventure2portal_flood"),
        ),
        (
            "Adventure",
            Some(libretrv_world::worlds::SKY_LEVEL),
            Some("skyrealm"),
        ),
        (
            "Tutorial",
            Some(ZoneLevel::NOVICE),
            Some("adventureportal_tutorial"),
        ),
        ("Adventure", None, Some("shadowtower_lobby")),
        ("Adventure", ZoneLevel::new(3), Some("shadow_dungeon")),
        ("Delve", ZoneLevel::new(2), Some("geode_delve")),
        ("Discovery", None, Some("geode_cave_a")),
        ("Home", None, None),
        ("Home", None, None),
        ("Storage", None, None),
        ("PVP", None, None),
    ];
    let served = served_worlds();
    let kinds: std::collections::BTreeSet<&str> =
        served.iter().map(|(row, _)| row.kind.as_str()).collect();
    assert_eq!(kinds.len(), WorldKind::ALL.len(), "every served kind");
    assert_eq!(served.len(), expected.len());
    for ((row, delve), (world, zone, place)) in served.iter().zip(expected) {
        let expected = WorldIdentity {
            world,
            zone,
            place: place.map(str::to_owned),
        };
        assert_eq!(world_identity(row, *delve), expected, "{}", row.name);
    }

    // Entered: the hub's `requestWorld` steps move, another world's do not.
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let session = SessionId(1);
    let asks = |world: &str| Objective {
        world: Some(world.into()),
        ..step("requestWorld")
    };
    hold(
        &mut f,
        session,
        &[("hub", asks("Hub")), ("adventure", asks("Adventure"))],
    );
    f.host.client_loaded(&mut f.store, session);
    assert_eq!(progress(&f, session, "hub"), 1);
    assert_eq!(progress(&f, session, "adventure"), 0);
}

/// QF5: a gems step that asks for Everdark (data/golden_thread.yaml `waits: world.everdark`)
/// completes as soon as held while trvd serves no Everdark, and waits for its world while it does.
#[test]
fn an_everdark_step_completes_at_once_only_while_everdark_is_off() {
    use libretrv_world::golden_thread::Switch;
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let session = SessionId(1);
    let everdark = "expertise_gems_42";
    let asks = Objective {
        world: Some("Adventure".into()),
        ..step("requestWorld")
    };
    hold(&mut f, session, &[(everdark, asks)]);
    assert_eq!(f.host.due_now(session), [everdark]);
    f.host.switches.insert(Switch::Everdark);
    assert!(f.host.due_now(session).is_empty());
}

/// D2: a begin on a wild plant (its id computed from its cell, no object) moves the `interacted`
/// steps that name its interactive.
#[test]
fn a_wild_plants_begin_moves_the_interacted_steps_of_its_interactive() {
    use libretrv_world::adventure::harvest::{Form, wild_entity};
    let grounds = AdventureGrounds::blank();
    let content = tables::placeholder();
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, level_one(), Some(42));
    f.hub = hosted.unwrap().world.id;
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let session = SessionId(1);
    let instance = f.host.registry.instance(f.hub).unwrap();
    let ground = instance.adventure_ground().unwrap();
    let [sx, sz] = ground.spawn_column();
    let wild = (0..24)
        .flat_map(|ring: i32| {
            let side = -ring..=ring;
            side.flat_map(move |a| [(a, -ring), (a, ring), (-ring, a), (ring, a)])
        })
        .find_map(|(dx, dz)| {
            let (x, z) = (sx + dx * 96, sz + dz * 96);
            let grown = ground.harvest_in([x, z], [x + 95, z + 95]);
            grown.into_iter().find_map(|plant| match &plant.plant.form {
                Form::Wild { interactive, .. } => Some((plant.at, interactive.clone())),
                _ => None,
            })
        });
    let (at, interactive) = wild.expect("a wild plant near the spawn");
    let names = Objective {
        targets: vec![interactive.clone()],
        ..step("interacted")
    };
    hold(&mut f, session, &[("weeds", names)]);
    let subject = i64::try_from(wild_entity(at)).unwrap();
    assert_eq!(f.host.subject_prefab(session, subject), Some(interactive));
    f.host.world_interaction(&mut f.store, session, subject, 1);
    assert_eq!(progress(&f, session, "weeds"), 1);
}

/// Zone level 1, Adept.
fn level_one() -> ZoneLevel {
    ZoneLevel::new(1).unwrap()
}

/// Items used on grant (data/used_on_grant.yaml) are never held, whatever gives them, and the
/// client hears of none in a bag (OBSERVED, no bag add): a donation an admin grants is used at the
/// job's end, its drop's give come; a tutorial goal item a craft makes counts as come, then is
/// gone, its use empty; a donation granted offline is kept in the stored bag, taken out at the
/// join and used at its first report.
#[test]
fn items_used_on_grant_are_counted_used_and_never_held() {
    use libretrv_content::tables::{
        Effect, EffectBase, EffectDetail, ItemCatalog, ItemDef, PickupDrop, Prefab, Prefabs,
        Recipe, RecipeItem, recipe_item_type,
    };
    const GOAL: &str = "item/tutorial/zq_goal";
    const DONATION: &str = "item/consumable/donation/zq_donation";
    const DROP: &str = "effects/zq_donation_drop";
    let row = |prefab: &str| RecipeItem {
        prefab: prefab.into(),
        count: 1,
        kind: recipe_item_type::PREFAB,
        ..RecipeItem::default()
    };
    let goal = Recipe {
        id: "recipe_zq_goal".into(),
        inputs: vec![row(ZQ_ORE)],
        results: vec![row(GOAL)],
        needs_station: true,
        batch_max: 1,
        ..Recipe::default()
    };
    let mut content = crafting_content(bench(&["recipe_zq_goal"]), vec![goal]);
    let used = |path: &str, use_effects: Vec<String>| ItemDef {
        category: "Items".into(),
        used_on_grant: true,
        use_effects,
        ..ItemDef::new(path)
    };
    let more = [used(GOAL, Vec::new()), used(DONATION, vec![DROP.into()])];
    let items: Vec<ItemDef> = content.items.under("").cloned().chain(more).collect();
    content = content.with_items(ItemCatalog::from_items(items));
    let base = EffectBase {
        world_check: true,
        duration: 0.0,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let drop = PickupDrop {
        count: 2,
        item: ZQ_RING.into(),
        ..PickupDrop::default()
    };
    let effect = Prefab {
        path: DROP.into(),
        components: vec![0x1D4],
        effect: Some(Effect {
            component: 0x1D4,
            base,
            detail: EffectDetail::Drop(drop),
        }),
        ..Prefab::default()
    };
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([effect]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let carol = f.account("Carol");
    let donation = [libretrv_world::ItemStack::new(DONATION, 1)];
    let store = &mut f.store;
    let kept = f
        .host
        .grant_items(store, Actor::server(), "test", carol, &donation, "test");
    kept.unwrap();
    let (station, mut to_alice, _) = at_station(&mut f, 3);
    let session = SessionId(1);
    let alice = f.host.members[&session].account;
    watch(&mut f, session);
    // Whether any entity update `frames` hold names `path`.
    let named = |frames: &[RawMessage], path: &str| {
        (frames.iter())
            .filter(|message| wire::WorldEntityUpdate::from_raw(message).is_ok())
            .flat_map(update_components)
            .any(|(_, body)| body.windows(path.len()).any(|w| w == path.as_bytes()))
    };

    let granted = told(&mut f, session, |f| {
        let store = &mut f.store;
        let given = f
            .host
            .grant_items(store, Actor::server(), "test", alice, &donation, "test");
        given.unwrap();
    });
    let frames = drain(&mut to_alice);
    assert_eq!(granted, ([0, 2], [0, 2, 0]), "its give comes, it does not");
    assert!(!named(&frames, DONATION) && named(&frames, ZQ_RING));

    let crafted = told(&mut f, session, |f| {
        let (station, at) = (station as i64, Instant::now());
        f.host
            .begin_craft(&mut f.store, session, "recipe_zq_goal", 1, station, at);
        f.host.think(&mut f.store, at);
    });
    let frames = drain(&mut to_alice);
    assert_eq!(crafted, ([1, 0], [1, 1, 0]), "the ore used, the goal come");
    assert!(!named(&frames, GOAL));

    let (mut to_carol, _) = f.join(3, carol, 43);
    assert!(!named(&drain(&mut to_carol), DONATION));
    f.host.bag_moved(&mut f.store, BagCause::Play);
    let carols = bag(&f, SessionId(3));
    assert_eq!(carols.get(DONATION), None);
    assert_eq!(carols.get(ZQ_RING), Some(&2), "{carols:?}");
}
