//! The Geode caves' host tests of G10b (plan §2): the Thumper's reveal and a thrown consumable, over
//! the install's prefabs and the world's own content (no extra roots: the cure items reach their
//! aoe spawners themselves). The world ticks at the store's 40 ms; times are from the begin.
//!
//! Install-gated: `TRV_INSTALL=<a 103-475 install> cargo test -p libretrvd --lib geode_reveal`;
//! without it each test prints that it skipped.

use std::path::{Path, PathBuf};

use libretrv_store::ItemRow;
use libretrv_world::WorldEvent;
use libretrv_world::abilities::AbilityInput;
use libretrv_world::geode::CaveEvent;
use libretrv_world::geode::coins::lay_coin;
use libretrv_world::geode::events::CareCause;
use libretrv_world::geode::reveal::RevealEvent;
use libretrv_world::geode::spawners::bear_in;
use libretrv_world::inventory::ContainerKind;
use libretrv_world::mobs::TICK;

use super::*;
use crate::world::host::geode::world::ARRIVAL;
use crate::world::host::geode::{Call, Route, THROW_COMPONENT};
use crate::world::net_event::Param;

const VISION: &str = "abilities/discovery/vision";
const GLOW: &str = "abilities/discovery/vision/vision_entity_glow";
const HIDDEN: &str = "placeable/block/gameplay/pickup_coin_geode_crystal_small_hidden";
const CRYSTAL: &str = "item/crafting/crystal";
const FOOD: &str = "item/crafting/geode/cave_food";
const FOOD_AOE: &str = "abilities/crafting/geode/cave_food_aoe_spawner";
const HOPPET: &str = "npc/discovery/critter_hoppet";

/// The install, or `None` (the test skipped) without it.
fn install() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("TRV_INSTALL")?);
    root.join("manifest.txt").is_file().then_some(root)
}

/// A cave a-7 on the install's content and one player a row of `bags` (session n, entity 40 + n,
/// from 1), each with its stack (prefab, container, count), at the arrival in mode 3.
fn cave_of(root: &Path, bags: &[(&str, ContainerKind, u32)]) -> (Fixture, WorldId) {
    let content = tables::from_install(root).unwrap();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let cave = f.host.registry.open_cave(&mut f.store, 'a', 7).unwrap();
    for (n, (prefab, container, count)) in (1..).zip(bags) {
        let account = f.account(&format!("Player{n}"));
        let row = ItemRow {
            container: container.index(),
            slot: 0,
            prefab: (*prefab).into(),
            count: *count,
            data: None,
        };
        f.store.items().write(account, &[row], &[]).unwrap();
        let hub = f.hub;
        f.hub = cave;
        let _joined = f.join(n, account, 40 + n);
        f.hub = hub;
        f.moved(n, ARRIVAL);
        input(&mut f, n, AbilityInput::Mode(3), Instant::now());
    }
    (f, cave)
}

/// `input` of session `n` at `at`, drained at once as trvd's inbox is.
fn input(f: &mut Fixture, n: u64, input: AbilityInput, at: Instant) {
    assert!(f.host.inbox(SessionId(n)).unwrap().push(input, at));
    f.host.drain_inbox(&mut f.store, SessionId(n));
}

/// Session `n` moved to `to` at `at`, its move excused.
fn moved_at(f: &mut Fixture, n: u64, to: [f32; 3], at: Instant) {
    let mut tick = TickGate::default().tick(SessionId(n), &update(to)).unwrap();
    tick.arrived = at;
    f.host.tick(tick.excused(true));
}

/// The entity id of session `n`'s stack in `container`.
fn stack(f: &Fixture, n: u64, container: ContainerKind) -> u64 {
    let held = f.host.registry().inventory(SessionId(n)).unwrap();
    let container = held.container(container).unwrap();
    container.slots().flatten().next().unwrap().item.id.0
}

/// The world's ticks from `from` (exclusive) to `to`, each event with its session and its time
/// from `t0`.
fn ticks(
    f: &mut Fixture,
    t0: Instant,
    (from, to): (u64, u64),
) -> Vec<(u64, SessionId, WorldEvent)> {
    let mut told = Vec::new();
    let mut at = from + TICK.as_millis() as u64;
    while at <= to {
        let events = f.host.registry.tick(t0 + Duration::from_millis(at));
        told.extend(events.into_iter().map(|out| (at, out.to, out.event)));
        at += TICK.as_millis() as u64;
    }
    told
}

/// The cave's events so far.
fn cave_events(f: &Fixture, cave: WorldId) -> Vec<(SessionId, CaveEvent)> {
    let instance = f.host.registry().instance(cave).unwrap();
    instance.geode().unwrap().events().to_vec()
}

/// The Thumper: two players, the second far off; its throw down lands its totem at the thrower's
/// feet, which reveals the hidden coin 7 blocks off (base radius 10) to both in one body change,
/// its glow's 0x316 true for both, and not the one 13 off; the thrower's take turns its own entry
/// false and gives 2 crystals; the second can still take it; the glow goes with the totem 20 s on.
#[test]
fn the_thumper_reveals_to_every_player_and_its_glow_follows_their_takes() {
    let Some(root) = install() else {
        eprintln!("skipped: TRV_INSTALL unset");
        return;
    };
    let bags = [
        (VISION, ContainerKind::Discovery, 1),
        (VISION, ContainerKind::Discovery, 1),
    ];
    let (mut f, cave) = cave_of(&root, &bags);
    let [x, y, z] = ARRIVAL.map(|v| v.floor() as i32);
    let (near, far) = ([x + 7, y, z], [x + 13, y, z]);
    for cell in [near, far] {
        lay_coin(&mut f.host.registry, cave, cell, HIDDEN, true);
    }
    let t0 = Instant::now();
    moved_at(&mut f, 2, [ARRIVAL[0], ARRIVAL[1], ARRIVAL[2] + 64.0], t0);
    let item = stack(&f, 1, ContainerKind::Discovery);
    input(&mut f, 1, begin(item, 1, VISION), t0);
    let fire = Call {
        name: "SetAimDirectionAndFire".into(),
        component: Some(THROW_COMPONENT),
        item: Some(item as i64),
        params: vec![Param::Vec3f([0.0, -1.0, 0.0])],
        in_cave: true,
    };
    let routed = f.host.geode_call(&mut f.store, SessionId(1), &fire);
    assert!(matches!(routed, Route::Handled(())));
    let mut told = ticks(&mut f, t0, (0, 3_000));
    let entry = |f: &Fixture, cell, entity| {
        let instance = f.host.registry().instance(cave).unwrap();
        instance
            .geode()
            .unwrap()
            .coins
            .entry(cell, EntityId(entity))
    };
    let both = [41, 42].map(|e| entry(&f, near, e));
    assert_eq!(both, [Some((true, true)); 2]);
    assert_eq!([41, 42].map(|e| entry(&f, far, e)), [None; 2]);
    // One body change, to each player.
    for session in [SessionId(1), SessionId(2)] {
        let changes = told.iter().filter(|(_, to, event)| {
            *to == session && matches!(event, WorldEvent::PlantsChanged(_))
        });
        assert_eq!(changes.count(), 1);
    }
    // The totem, and one glow for the near coin whose entries are true for both.
    let instance = f.host.registry().instance(cave).unwrap();
    let totems: Vec<EntityId> = instance
        .geode()
        .unwrap()
        .totems
        .shown
        .keys()
        .copied()
        .collect();
    let [totem] = totems[..] else {
        panic!("not one totem: {totems:?}");
    };
    let born_ms = told.iter().find_map(|(at, _, event)| match event {
        WorldEvent::MinionSpawned(view) if view.entity == totem => Some(*at),
        WorldEvent::AbilityEntitySpawned(view) if view.entity == totem => Some(*at),
        _ => None,
    });
    let glows: Vec<EntityId> = (told.iter())
        .filter_map(|(_, to, event)| match event {
            WorldEvent::AbilityEntitySpawned(view)
                if view.prefab == GLOW && *to == SessionId(1) =>
            {
                Some(view.entity)
            }
            _ => None,
        })
        .collect();
    let [glow] = glows[..] else {
        panic!("not one glow: {glows:?}");
    };
    let sees = |told: &[(u64, SessionId, WorldEvent)], sees: bool| -> Vec<(SessionId, u64)> {
        let on = |(_, to, event): &(u64, SessionId, WorldEvent)| match event {
            WorldEvent::Reveal(RevealEvent::Sees {
                glow: on,
                viewer,
                sees: shown,
                ..
            }) if *on == glow && *shown == sees => Some((*to, viewer.0)),
            _ => None,
        };
        told.iter().filter_map(on).collect()
    };
    let shown = sees(&told, true);
    for (to, viewer) in [(1, 41), (1, 42), (2, 41), (2, 42)] {
        assert!(shown.contains(&(SessionId(to), viewer)), "{shown:?}");
    }
    let frame = super::super::geode::throws::frames(&RevealEvent::Sees {
        glow,
        viewer: EntityId(41),
        sees: true,
        first: true,
    });
    assert_eq!(
        frame[0].0,
        [protocol::visibility_update(glow.0, 41, true, true)]
    );

    // The thrower's take: its entry false, its glow's too, 2 crystals.
    let feet = [near[0] as f32 + 0.5, near[1] as f32, near[2] as f32 + 0.5];
    moved_at(&mut f, 1, feet, t0 + Duration::from_millis(3_000));
    told = ticks(&mut f, t0, (3_000, 4_000));
    assert_eq!(entry(&f, near, 41), Some((false, false)));
    assert_eq!(entry(&f, near, 42), Some((true, true)));
    assert!(sees(&told, false).contains(&(SessionId(2), 41)));
    let crystals = |f: &Fixture, session| -> u32 {
        let gathered = cave_events(f, cave)
            .into_iter()
            .filter_map(|(by, event)| match event {
                CaveEvent::Gathered { item, count, .. } if by == session && item == CRYSTAL => {
                    Some(count)
                }
                _ => None,
            });
        gathered.sum()
    };
    assert_eq!(crystals(&f, SessionId(1)), 2);
    // The second player can still take it.
    moved_at(&mut f, 2, feet, t0 + Duration::from_millis(4_000));
    let mut rest = ticks(&mut f, t0, (4_000, 21_000));
    assert_eq!(entry(&f, near, 42), Some((false, false)));
    assert_eq!(crystals(&f, SessionId(2)), 2);

    // Everything goes 20 s after the totem's birth; the entries stay.
    rest.retain(|(_, to, _)| *to == SessionId(1));
    let gone = |entity: EntityId| {
        rest.iter().find_map(|(at, _, event)| match event {
            WorldEvent::AbilityEntityGone { entity: on, .. } if *on == entity => Some(*at),
            _ => None,
        })
    };
    let born_ms = born_ms.expect("the totem's birth told");
    let at = gone(glow).expect("the glow goes");
    assert!(
        (20_000..=20_100).contains(&(at - born_ms)),
        "{at} from {born_ms}"
    );
    let instance = f.host.registry().instance(cave).unwrap();
    assert!(instance.geode().unwrap().totems.shown.is_empty());
    assert_eq!(entry(&f, near, 42), Some((false, false)));
}

/// `cave_food` thrown at a hungry hoppet: one taken from the stack at the fire, the 'thrown' row
/// (×0.5, f5 51) until the throw 95 ms after the fire, the aoe spawner at its impact, the tend done
/// (the hoppet dies tended), CooldownComplete about 1.1 s after the fire, `ToolUsed` once.
#[test]
fn a_thrown_cave_food_tends_a_hungry_critter_and_cools_about_1_1_s_after_its_fire() {
    let Some(root) = install() else {
        eprintln!("skipped: TRV_INSTALL unset");
        return;
    };
    let (mut f, cave) = cave_of(&root, &[(FOOD, ContainerKind::Geode, 3)]);
    let t0 = Instant::now() + Duration::from_secs(5);
    let at = |ms| t0 + Duration::from_millis(ms);
    let spot = [ARRIVAL[0] + 2.0, ARRIVAL[1].floor() + 0.001, ARRIVAL[2]];
    let hungry = (0..40)
        .find_map(|_| {
            let (id, _) = bear_in(&mut f.host.registry, cave, HOPPET, (spot, 0.0), 1, t0);
            let id = id.expect("a hoppet is born");
            let instance = f.host.registry().instance(cave).unwrap();
            let critter = instance.geode().unwrap().spawners.critter(id).unwrap();
            critter
                .need()
                .is_some_and(|need| need.ends_with("_hungry"))
                .then_some(id)
        })
        .expect("a hungry hoppet in 40 births");
    let held = |f: &Fixture| {
        let inventory = f.host.registry().inventory(SessionId(1)).unwrap();
        inventory.count_of(FOOD)
    };
    let thrown = |f: &Fixture| -> Vec<(i64, i64, f32, i64)> {
        let sheet = f.host.registry().stats(SessionId(1)).unwrap();
        let rows = sheet.modifiers().values().filter(|m| m.label == "thrown");
        rows.map(|m| (m.stat, m.op, m.amount, m.flags)).collect()
    };
    let item = stack(&f, 1, ContainerKind::Geode);
    input(&mut f, 1, begin(item, 1, FOOD), at(0));
    let throw = AbilityInput::Throw {
        item,
        counter: 1,
        direction: [1.0, 0.0, 0.0],
        container: ContainerKind::Geode.index(),
    };
    input(&mut f, 1, throw, at(75));
    let end = AbilityInput::End {
        counter: 1,
        path: FOOD.into(),
        until: None,
    };
    input(&mut f, 1, end, at(75));
    assert_eq!(held(&f), 2, "one taken at the fire");
    assert_eq!(thrown(&f), [(8, 4, 0.5, 51)]);
    let mut told = ticks(&mut f, t0, (0, 160));
    assert_eq!(thrown(&f).len(), 1, "the row until the throw");
    told.extend(ticks(&mut f, t0, (160, 240)));
    assert!(thrown(&f).is_empty(), "the row ends at the throw");
    told.extend(ticks(&mut f, t0, (240, 9_000)));
    let own = told.iter().filter(|(_, to, _)| *to == SessionId(1));
    let landed = own.clone().find_map(|(ms, _, event)| match event {
        WorldEvent::AbilityEntitySpawned(view) if view.prefab == FOOD_AOE => Some(*ms),
        _ => None,
    });
    assert!(landed.is_some(), "the aoe at its impact");
    let cooled: Vec<u64> = own
        .filter_map(|(ms, _, event)| match event {
            WorldEvent::CooldownCompleted { completion, .. } if completion.path == FOOD => {
                Some(*ms)
            }
            _ => None,
        })
        .collect();
    let [cooled] = cooled[..] else {
        panic!("not one CooldownComplete: {cooled:?}");
    };
    assert!((1_060..=1_200).contains(&(cooled - 75)), "{cooled}");
    let events = cave_events(&f, cave);
    let tended = CaveEvent::CritterDied {
        species: "hoppet".into(),
        cause: CareCause::Tend,
        by: SessionId(1),
    };
    assert!(
        events.iter().any(|(_, event)| *event == tended),
        "{hungry:?} tended"
    );
    let used = CaveEvent::ToolUsed {
        prefab: FOOD.into(),
    };
    assert_eq!(events.iter().filter(|(_, e)| *e == used).count(), 1);
}
