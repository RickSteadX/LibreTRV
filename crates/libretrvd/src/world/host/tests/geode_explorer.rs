//! The Geode caves' host tests of G2a (plan §1.1): the explorer's entry and SetMode, its G.A.S. as
//! health and its deaths.

use libretrv_content::tables::{Equip, ItemCatalog, Modifier, Prefabs, RecipeBook};
use libretrv_entity::{Body, Delta, EntityView, Val};
use libretrv_store::{ItemRow, NewWorld};
use libretrv_world::geode::CaveEvent;
use libretrv_world::geode::explorer::take_gas;
use libretrv_world::inventory::ContainerKind;
use libretrv_world::loot_tags::LootTags;
use libretrv_world::lootbox::LootboxBook;
use libretrv_world::stats::Granted;
use libretrv_world::{BlockCatalog, ObjectCatalog};

use super::*;
use crate::world::actions::{Context, EngineAbilities, WorldClock};
use crate::world::classes::CLASS_NUMBERS;
use crate::world::content::{PlayerBuilder, SYNTHETIC_MARK};
use crate::world::host::geode::{Route, explorer};

/// The modules in the discovery bag, shuffled: (prefab, 0x82 slot type).
const DISCOVERY: [(&str, i64); 5] = [
    ("abilities/discovery/battery", 45),
    ("abilities/discovery/jump_thruster", 40),
    ("abilities/discovery/barrier", 43),
    ("abilities/discovery/omni_tool", 41),
    ("abilities/discovery/ncharge", 47),
];
/// The equipped modules: the reliquary first, then the companion.
const EQUIPPED: [(&str, i64); 2] = [
    ("item/reliquary/adventure_rare", 48),
    ("item/companion/qubrik_common", 46),
];

/// A host whose content holds the modules, and a cave b-1 it loaded.
fn cave_fixture() -> (Fixture, WorldId) {
    cave_fixture_with(Vec::new())
}

/// [`cave_fixture`] whose content and players' builder hold `more` items too.
fn cave_fixture_with(more: Vec<ItemDef>) -> (Fixture, WorldId) {
    let module = |(path, slot_type): (&str, i64), category: &str| ItemDef {
        category: category.into(),
        equip: Some(Equip {
            slot_type,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(path)
    };
    let mut items: Vec<ItemDef> = DISCOVERY.map(|m| module(m, "Discovery")).into();
    items.extend(EQUIPPED.map(|m| module(m, "Geode")));
    items.extend(more);
    let catalog = ItemCatalog::from_items(items);
    let players = PlayerBuilder::synthetic().with_items(Arc::new(catalog.clone()));
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let world = Arc::unwrap_or_clone(tables::placeholder()).with_items(catalog);
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(world));
    let new = NewWorld {
        seed: Some(7),
        ..NewWorld::new("geode_cave_b-1", WorldKind::GeodeCave)
    };
    let cave = f.store.worlds().create(Actor::server(), &new).unwrap().id;
    f.host.registry.load(&mut f.store, cave).unwrap();
    (f, cave)
}

/// `account`'s player joins `world` as session `n`, entity `40 + n`.
fn join_in(f: &mut Fixture, world: WorldId, n: u64, account: AccountId) -> OutboxReader {
    let hub = f.hub;
    f.hub = world;
    let (reader, _) = f.join(n, account, 40 + n);
    f.hub = hub;
    reader
}

/// The own entity session `n`'s player gets at its entry.
fn own_entity(f: &mut Fixture, n: u64) -> Vec<u8> {
    let profile = f.host.own_profile(&mut f.store, SessionId(n)).unwrap();
    let ids = OwnIds {
        entity: 40 + n,
        embedded: Vec::new(),
    };
    f.host.entry.players().own(&profile, &ids, 7).unwrap()
}

/// The own updates of `player` among `messages`, each as its components.
fn own_updates(messages: &[RawMessage], player: u64) -> Vec<Vec<(u64, Vec<u8>)>> {
    let updates = messages.iter().filter(|m| {
        wire::WorldEntityUpdate::from_raw(m)
            .is_ok_and(|update| update.entity_or_container_id as u64 == player)
    });
    updates.map(update_components).collect()
}

/// A body's bytes as an update carries it.
fn body(body: &Body) -> Vec<u8> {
    body.encode()
}

/// An explorer enters with its parts, its fixed module slots bound by item wherever its modules
/// lie; SetMode 3 is answered once, 66-164 ms later, any other refused; a hub entry builds
/// without them.
#[test]
fn an_explorer_enters_with_its_parts_and_keeps_mode_three() {
    let (mut f, cave) = cave_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let row = |kind: ContainerKind, slot: u32, (prefab, _): (&str, i64)| ItemRow {
        container: kind.index(),
        slot,
        prefab: prefab.into(),
        count: 1,
        data: None,
    };
    let mut held: Vec<ItemRow> = (0..)
        .zip(DISCOVERY)
        .map(|(n, m)| row(ContainerKind::Discovery, 2 * n + 1, m))
        .collect();
    held.extend(
        (0..)
            .zip(EQUIPPED)
            .map(|(n, m)| row(ContainerKind::Modules, n, m)),
    );
    f.store.items().write(alice, &held, &[]).unwrap();
    let mut to_alice = join_in(&mut f, cave, 1, alice);
    f.join(2, bob, 42);
    assert!(
        f.host
            .own_profile(&mut f.store, SessionId(2))
            .unwrap()
            .explorer
            .is_none()
    );

    let blob = own_entity(&mut f, 1);
    let entity = EntityView::parse(&blob).unwrap();
    let field = |wire, num| entity.component(wire).unwrap().get(0, num);
    let ints = |values: &[i64]| Some(Val::List(values.iter().map(|&v| Val::Int(v)).collect()));
    // G.A.S. whole at 900, N-Charge 100 (no module rows yet), f12 8, energy 100.
    assert_eq!(field(0x02, 22), Some(Val::F64(900.0)));
    assert_eq!(field(0x02, 21), Some(Val::F32(100.0)));
    assert_eq!(field(0x02, 12), Some(Val::Int(8)));
    assert_eq!(field(0x02, 5), Some(Val::F32(100.0)));
    assert_eq!(field(0x22, 2), Some(Val::Int(0)));
    assert_eq!(field(0xA2, 6), ints(&[4, 4, 4, 4]));
    assert_eq!(field(0x35C, 0), Some(Val::Bool(true)));
    assert_eq!(field(0x35C, 5), Some(Val::Int(1)));
    assert_eq!(
        (field(0x37C, 0), field(0x37C, 1)),
        (Some(Val::Int(1)), Some(Val::Int(-1)))
    );
    let Some(Val::Map(locked)) = field(0x14, 7) else {
        panic!("0x14 f7 is a map");
    };
    let locked: Vec<u64> = locked.iter().map(|(key, _)| *key).collect();
    assert_eq!(
        locked,
        [
            1, 2, 3, 7, 11, 15, 17, 18, 19, 23, 28, 30, 31, 34, 39, 51, 52
        ]
    );
    // The stats: context 24, the two discoverymod rows.
    assert_eq!(field(0x0E, 5), Some(Val::Int(24)));
    let sheet = f.host.registry().stats(SessionId(1)).unwrap();
    let rows: Vec<(i64, i64, f32)> = (sheet.modifiers().values())
        .filter(|m| m.label == "discoverymod")
        .map(|m| (m.stat, m.op, m.amount))
        .collect();
    assert_eq!(rows, [(4, 2, 0.0), (9, 1, -1.0)]);
    // Slot types 40-49: battery at discovery slot 1, thruster 3, omni 7, ncharge 9; the
    // companion at module slot 1, the reliquary 0; 42-44 and 49 the loadout's (G8a): 43 filled
    // with the barrier at slot 5, no module of type 42.
    let Some(Val::List(bound)) = field(0x84, 0) else {
        panic!("0x84 f0 is a list");
    };
    let expected = [1903, 1907, -1, 1905, -1, 1901, 2101, 1909, 2100, -1].map(Val::Int);
    assert_eq!(bound[40..50], expected);

    // SetMode in the cave: 3 goes to the inbox, 0 is refused.
    let clock = WorldClock::new(std::time::Instant::now());
    let (objects, blocks, keys) = (
        ObjectCatalog::default(),
        BlockCatalog::default(),
        Vec::new(),
    );
    let (items, prefabs) = (ItemCatalog::default(), Prefabs::default());
    let (lootboxes, recipes) = (LootboxBook::default(), RecipeBook::default());
    let engine = EngineAbilities::default();
    let context = Context {
        entity: 41,
        clock: &clock,
        home: None,
        now: Instant::now().into(),
        objects: &objects,
        blocks: &blocks,
        keys: &keys,
        items: &items,
        prefabs: &prefabs,
        lootboxes: &lootboxes,
        recipes: &recipes,
        loot_tags: LootTags::builtin(),
        engine: &engine,
        component: None,
        catalog: None,
        kind: WorldKind::GeodeCave,
    };
    let asked = |mode| match explorer::set_mode(&context, &[Param::Int(mode)]) {
        Route::Handled(answer) => (answer.own.len(), answer.others.len(), answer.inputs),
        Route::NotHandled => panic!("a cave's SetMode is its own"),
    };
    assert_eq!(asked(0), (0, 0, Vec::new()));
    assert_eq!(asked(3), (0, 0, vec![AbilityInput::Mode(3)]));
    drain(&mut to_alice);
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    assert!(
        f.host
            .inbox(SessionId(1))
            .unwrap()
            .push(AbilityInput::Mode(3), t0)
    );
    let mut answers = Vec::new();
    for at in [10, 50, 90, 130, 170, 210] {
        f.host.think(&mut f.store, ms(at));
        let told = drain(&mut to_alice);
        answers.extend(
            own_updates(&told, 41)
                .into_iter()
                .map(|update| (at, update)),
        );
    }
    let mut removed = Delta::new(0x50).unwrap();
    for key in [0, 1, 2] {
        removed.remove_entry(1, key).unwrap();
    }
    let mut mode = Body::new(0x5E).unwrap();
    mode.set(1, Val::Int(3)).unwrap();
    let hide = update_components(&protocol::hide_mask_update(41, 64)).remove(0);
    let answer = vec![(0x50, removed.encode()), hide, (0x5E, body(&mode))];
    let at: Vec<u64> = answers.iter().map(|(at, _)| *at).collect();
    assert_eq!(at, [90], "one answer, 66-164 ms after the request");
    assert_eq!(answers[0].1, answer);
}

/// G.A.S. is the explorer's health: stat 36 and its rows, rescaled in two steps by a swap,
/// published on its tick only after a change; a drain to 0 is the drain's death and its tail,
/// another kind's the hit's, no tombstone, the cave told.
/// An explorer without Rocket Boots keeps the jump its bar binds at slot type 40, as the exe's
/// re-registration binds only the discovery items it finds (FACT `FUN_14066ff10`); its other
/// fixed modules are bound by item.
#[test]
fn an_explorer_without_rocket_boots_keeps_its_jump() {
    let (mut f, cave) = cave_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let held: Vec<ItemRow> = (0..)
        .zip(DISCOVERY)
        .filter(|(_, (_, slot_type))| *slot_type != 40)
        .map(|(n, (prefab, _))| ItemRow {
            container: ContainerKind::Discovery.index(),
            slot: n,
            prefab: prefab.into(),
            count: 1,
            data: None,
        })
        .collect();
    f.store.items().write(alice, &held, &[]).unwrap();
    let _to_alice = join_in(&mut f, cave, 1, alice);
    f.join(2, bob, 42);
    let bound = |blob: &[u8]| match EntityView::parse(blob).unwrap().component(0x84) {
        Some(equipment) => match equipment.get(0, 0) {
            Some(Val::List(slots)) => slots,
            _ => panic!("0x84 f0 is a list"),
        },
        None => panic!("the own entity has 0x84"),
    };
    let (cave_slots, hub_slots) = (bound(&own_entity(&mut f, 1)), bound(&own_entity(&mut f, 2)));
    assert_ne!(hub_slots[40], Val::Int(-1), "the bar binds a jump");
    assert_eq!(cave_slots[40], hub_slots[40]);
    assert_eq!(cave_slots[41], Val::Int(1903));
    assert_eq!(cave_slots[45], Val::Int(1900));
    assert_eq!(cave_slots[47], Val::Int(1904));
}

#[test]
fn gas_is_health_rescaled_published_and_its_end_is_the_caves_death() {
    let (mut f, cave) = cave_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let mut to_alice = join_in(&mut f, cave, 1, alice);
    let mut to_bob = join_in(&mut f, cave, 2, bob);
    let (a, b) = (SessionId(1), SessionId(2));
    let sheet = f.host.registry().stats(a).unwrap();
    assert!(sheet.explorer());
    assert_eq!((sheet.max_health(), sheet.value(4)), (900.0, 0.0));
    drain(&mut to_alice);
    drain(&mut to_bob);
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let route =
        |f: &mut Fixture, events: Vec<Outgoing>, at| f.host.route_engine(&mut f.store, events, at);
    let health_of = |messages: &[RawMessage]| -> Vec<(u64, i64)> {
        messages.iter().filter_map(set_health).collect()
    };

    // A drain tick: SetHealthLocal alone, to both.
    let events = take_gas(&mut f.host.registry, a, 100.0, 4, ms(0));
    route(&mut f, events, ms(0));
    let told = drain(&mut to_alice);
    assert_eq!(names(&told), ["SetHealthLocal"]);
    assert_eq!(health_of(&told), [(41, 800)]);
    assert_eq!(health_of(&drain(&mut to_bob)), [(41, 800)]);

    // Stat 36 +300, then swapped for +400: 800 -> 1066; 1066 -> 799 -> 1154, one frame.
    let gas = |amount| Modifier {
        stat: 36,
        op: 1,
        amount,
        label: "companion".into(),
        flags: 16,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let events = (f.host.registry)
        .set_granted(a, Granted::Bonuses, vec![gas(300.0)])
        .unwrap();
    route(&mut f, events, ms(1));
    assert_eq!(health_of(&drain(&mut to_alice)), [(41, 1066)]);
    let events = (f.host.registry)
        .set_granted(a, Granted::Bonuses, vec![gas(400.0)])
        .unwrap();
    route(&mut f, events, ms(2));
    let frames = drain_frames(&mut to_alice);
    let steps: Vec<Vec<(u64, i64)>> = frames
        .iter()
        .map(|frame| health_of(frame))
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(steps, [vec![(41, 799), (41, 1154)]]);
    assert_eq!(f.host.registry().stats(a).unwrap().max_health(), 1300.0);

    // The publish: own 0x02 f22 on the 1.05 s tick, only after a change.
    let gas_told = |messages: &[RawMessage]| -> Vec<Vec<(u64, Vec<u8>)>> {
        own_updates(messages, 41)
            .into_iter()
            .filter(|u| u.iter().any(|(wire, _)| *wire == 0x02))
            .collect()
    };
    let mut published = Body::new(0x02).unwrap();
    published.set(22, Val::F64(1154.0)).unwrap();
    let mut told = Vec::new();
    for at in [1100, 2200] {
        f.host.think(&mut f.store, ms(at));
        told.extend(
            gas_told(&drain(&mut to_alice))
                .into_iter()
                .map(|update| (at, update)),
        );
    }
    // At 2200 the tick is due again, but nothing changed.
    assert_eq!(told, [(1100, vec![(0x02, body(&published))])]);

    // SetMode 3, answered: the hide mask is 64.
    assert!(
        f.host
            .inbox(a)
            .unwrap()
            .push(AbilityInput::Mode(3), ms(2300))
    );
    for at in [2300, 2400] {
        f.host.think(&mut f.store, ms(at));
    }
    drain(&mut to_alice);
    drain(&mut to_bob);

    // The drain's death: one frame, then the tail 38 ms on; no tombstone, the cave told.
    let events = take_gas(&mut f.host.registry, a, 5000.0, 4, ms(2500));
    route(&mut f, events, ms(2500));
    let frames = drain_frames(&mut to_alice);
    assert_eq!(frames.len(), 1);
    let entity_update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    let death = [
        "SetHealthLocal",
        "DamageReceived",
        "SetHitInvincibility",
        "CancelFishing",
        entity_update.as_str(),
    ];
    assert_eq!(names(&frames[0]), death);
    assert_eq!(health_of(&frames[0]), [(41, 0)]);
    let mut f12 = Body::new(0x02).unwrap();
    f12.set(12, Val::Int(8)).unwrap();
    assert_eq!(own_updates(&frames[0], 41), [vec![(0x02, body(&f12))]]);
    let mut rigid = Body::new(0x0A).unwrap();
    rigid.set(11, Val::Int(48)).unwrap();
    let tail = |hide| {
        vec![
            update_components(&protocol::hide_mask_update(41, hide)).remove(0),
            (0x0A, body(&rigid)),
        ]
    };
    f.host.think(&mut f.store, ms(2510));
    assert!(
        own_updates(&drain(&mut to_alice), 41)
            .iter()
            .all(|u| u != &tail(80)),
        "not before 38 ms"
    );
    f.host.think(&mut f.store, ms(2540));
    let next = drain(&mut to_alice);
    assert!(own_updates(&next, 41).contains(&tail(80)));
    assert!(!names(&next).iter().any(|name| name == "OnPlayerDeath"));
    let bobs = drain(&mut to_bob);
    assert_eq!(health_of(&bobs), [(41, 0)]);
    assert!(
        own_updates(&bobs, 41).is_empty(),
        "the own parts are Alice's"
    );

    // Bob killed by another kind: the hit's one frame with its tail, no invincibility.
    let events = take_gas(&mut f.host.registry, b, 5000.0, 1, ms(2600));
    route(&mut f, events, ms(2600));
    let frames = drain_frames(&mut to_bob);
    assert_eq!(frames.len(), 1);
    assert_eq!(
        names(&frames[0]),
        [
            "SetHealthLocal",
            "DamageReceived",
            "CancelFishing",
            entity_update.as_str()
        ]
    );
    let bob_tail = vec![
        update_components(&protocol::hide_mask_update(42, 16)).remove(0),
        (0x0A, body(&rigid)),
    ];
    assert_eq!(own_updates(&frames[0], 42), [bob_tail]);
    let instance = f.host.registry().instance(cave).unwrap();
    let died: Vec<&CaveEvent> = (instance.geode().unwrap().events().iter())
        .map(|(_, event)| event)
        .filter(|event| matches!(event, CaveEvent::Died { .. }))
        .collect();
    let cause = |cause: &str| CaveEvent::Died {
        cause: cause.into(),
    };
    assert_eq!(died, [&cause("gas"), &cause("hit")]);
    assert!(
        take_gas(&mut f.host.registry, b, 1.0, 1, ms(2700)).is_empty(),
        "dead"
    );
}

/// Each item of the 0x194 bar of the own entity `blob`: its prefab and whether its item core's
/// lock is set (0x68 f1 true over the prefab).
fn bar_locks(blob: &[u8]) -> Vec<(String, bool)> {
    let mut lock = Body::new(0x68).unwrap();
    lock.set(1, Val::Bool(true)).unwrap();
    let lock = (0x68, lock.encode());
    let entity = EntityView::parse(blob).unwrap();
    let Some(Val::List(slots)) = entity.component(0x194).unwrap().field(0) else {
        panic!("the bar");
    };
    let item = |slot: &Val| match slot {
        Val::Obj(slot) => match slot.get(0, 0) {
            Some(Val::Prefab {
                path, overrides, ..
            }) => Some((path.clone(), overrides.contains(&lock))),
            _ => None,
        },
        _ => None,
    };
    slots.iter().filter_map(item).collect()
}

/// An explorer's bar locks the slot types of its 0x14 f7: the basic attack (17), whose prefab has
/// an item core, shows its lock, the passive (15), which has none, does not, the dodge (20) is
/// free; neither is begun or worn, nor the class's own effects. A hub player keeps them all.
#[test]
fn an_explorer_goes_without_its_class_and_shows_its_bar_locked() {
    // Every synthetic class's basic attack with an item core, its passive without (FACT, the
    // install's ability items: all but the passive carry 0x68).
    let ability = |stem: &str, name: &str, slot_type: i64, components: Vec<u64>| ItemDef {
        equip: Some(Equip {
            slot_type,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        components,
        ..ItemDef::new(&format!("abilities/{SYNTHETIC_MARK}/{stem}/{name}"))
    };
    let abilities = CLASS_NUMBERS.iter().flat_map(|(_, stem)| {
        [
            ability(stem, "basic", 17, vec![0x62, 0x68, 0x82]),
            ability(stem, "passive", 15, vec![0x62, 0x82]),
        ]
    });
    let (mut f, cave) = cave_fixture_with(abilities.collect());
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    join_in(&mut f, cave, 1, alice);
    f.join(2, bob, 42);
    let shown = |locks: Vec<(String, bool)>, name: &str| {
        let found = locks.iter().find(|(path, _)| path.ends_with(name));
        found.map(|(_, locked)| *locked)
    };

    // The entry's bar: the basic attack locked in the cave alone.
    let (cave_bar, hub_bar) = (
        bar_locks(&own_entity(&mut f, 1)),
        bar_locks(&own_entity(&mut f, 2)),
    );
    assert_eq!(shown(cave_bar.clone(), "/basic"), Some(true));
    assert_eq!(shown(cave_bar.clone(), "/passive"), Some(false));
    assert_eq!(shown(cave_bar, "ability_dodge"), Some(false));
    assert_eq!(shown(hub_bar, "/basic"), Some(false));

    // What it may begin and wears: neither, nor the class's own.
    let usable = |f: &Fixture, n| -> Vec<String> {
        let bar = f.host.usable_bar(SessionId(n)).unwrap();
        bar.into_iter().map(|(path, _)| path).collect()
    };
    let class_items = |paths: &[String]| {
        let class = paths
            .iter()
            .filter(|p| p.ends_with("/basic") || p.ends_with("/passive"));
        class.count()
    };
    let (in_cave, in_hub) = (usable(&f, 1), usable(&f, 2));
    assert_eq!((class_items(&in_cave), class_items(&in_hub)), (0, 2));
    assert!(in_cave.iter().any(|path| path.ends_with("ability_dodge")));
    let own = |f: &Fixture, n| {
        let worn = f.host.worn(SessionId(n));
        worn.iter()
            .any(|(item, _)| *item == libretrv_world::abilities::CLASS_WORN)
    };
    assert_eq!((own(&f, 1), own(&f, 2)), (false, true));
}
