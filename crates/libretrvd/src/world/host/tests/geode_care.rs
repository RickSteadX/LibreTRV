//! The Geode caves' host tests of G7b (plan §2 G7b): a tend, a treasure critter and a subdue, run
//! on the 103-475 install's own chains (the cures, the needs, the killself delays and the fuel
//! managers are the prefabs', so these read them and are gated on `TRV_INSTALL`). The world ticks
//! at the store's 40 ms; a time below is from the event that starts it.

use std::sync::OnceLock;

use libretrv_world::geode::care::{apply_in, omni_hit, spawn_in};
use libretrv_world::geode::events::CareCause;
use libretrv_world::geode::gather::GatherEvent;
use libretrv_world::geode::spawners::bear_in;
use libretrv_world::geode::{CaveEvent, GeodeData};
use libretrv_world::mobs::TICK;
use libretrv_world::{WorldContent, WorldEvent};

use super::*;
use crate::world::host::geode::world::ARRIVAL;
use crate::world::host::geode::{Call, Route};
use crate::world::net_event::Param;

const FOOD: &str = "abilities/crafting/geode/cave_food_aoe_spawner";
const HEALER: &str = "abilities/crafting/geode/cave_healer_aoe_spawner";
const STUN_MINOR: &str = "abilities/discovery/barrier/stun_minor";
const HOPPET: &str = "npc/discovery/critter_hoppet";
const CACHE: &str = "item/lootbox/geode/crystal_lesser";
const CRYSTAL: &str = "item/crafting/crystal";
const ALICE: SessionId = SessionId(1);

/// The install's content, the cures and the barrier's smallest subdue its roots beside the
/// world's, read once; `None` without `TRV_INSTALL`.
fn content() -> Option<Arc<WorldContent>> {
    static CONTENT: OnceLock<Option<Arc<WorldContent>>> = OnceLock::new();
    let read = || {
        let root = std::env::var_os("TRV_INSTALL")?;
        let install = libretrv_content::Install::open(root).expect("the install opens");
        let roots = [FOOD, HEALER, STUN_MINOR].map(str::to_owned).to_vec();
        let content = WorldContent::from_install_with(&install, "en", roots);
        Some(Arc::new(content.expect("the content loads")))
    };
    CONTENT.get_or_init(read).clone()
}

/// A cave a-7 on `content`, Alice (session 1, entity 41) in it at the arrival, and the time its
/// ticks start from.
fn cave(content: Arc<WorldContent>) -> (Fixture, WorldId, Instant) {
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let cave = f.host.registry.open_cave(&mut f.store, 'a', 7).unwrap();
    let (hub, alice) = (f.hub, f.account("Alice"));
    f.hub = cave;
    let _joined = f.join(1, alice, 41);
    f.hub = hub;
    f.moved(1, ARRIVAL);
    (f, cave, Instant::now() + Duration::from_secs(5))
}

/// The arrival moved by `x`, `z`, where a critter stands.
fn spot(x: f32, z: f32) -> [f32; 3] {
    [ARRIVAL[0] + x, ARRIVAL[1].floor() + 0.001, ARRIVAL[2] + z]
}

/// A hoppet (it stands) of `tier` born at `at` at `now` whose need ends in `need`, among the first
/// 40 born there (the cave's seed fixes its draws), and its first tick of care.
fn hoppet(
    f: &mut Fixture,
    cave: WorldId,
    (at, tier): ([f32; 3], u8),
    need: &str,
    now: Instant,
) -> EntityId {
    for _ in 0..40 {
        let (id, _) = bear_in(&mut f.host.registry, cave, HOPPET, (at, 0.0), tier, now);
        let id = id.expect("a hoppet is born");
        let instance = f.host.registry().instance(cave).unwrap();
        let critter = instance.geode().unwrap().spawners.critter(id).unwrap();
        if critter.need().is_some_and(|drawn| drawn.ends_with(need)) {
            f.host.registry.tick(now);
            return id;
        }
    }
    panic!("no {need} hoppet in 40 births");
}

/// The world's ticks from `from` for `ms`, `pulse` called at each 0.25 s from `from` + 20 ms
/// before the tick it falls in: Alice's events, each with its time from `from`.
fn run(
    f: &mut Fixture,
    from: Instant,
    ms: u64,
    mut pulse: impl FnMut(&mut Fixture, Instant) -> Vec<Outgoing>,
) -> Vec<(u64, WorldEvent)> {
    let mut told = Vec::new();
    let mut keep = |at: Instant, events: Vec<Outgoing>| {
        let ms = u64::try_from((at - from).as_millis()).unwrap();
        let own = events.into_iter().filter(|out| out.to == ALICE);
        told.extend(own.map(|out| (ms, out.event)));
    };
    let (mut tick, mut next) = (from, from + Duration::from_millis(20));
    while tick < from + Duration::from_millis(ms) {
        tick += TICK;
        while next <= tick {
            keep(next, pulse(f, next));
            next += Duration::from_millis(250);
        }
        let events = f.host.registry.tick(tick);
        keep(tick, events);
    }
    told
}

/// When an effect ending in `prefab` was added to `holder` among `told`.
fn added(told: &[(u64, WorldEvent)], holder: EntityId, prefab: &str) -> Vec<u64> {
    let on = |(at, event): &(u64, WorldEvent)| match event {
        WorldEvent::EffectAdded {
            holder: on,
            prefab: path,
            ..
        } => (*on == holder && path.ends_with(prefab)).then_some(*at),
        _ => None,
    };
    told.iter().filter_map(on).collect()
}

/// When `mob` died among `told`.
fn death(told: &[(u64, WorldEvent)], mob: EntityId) -> Option<u64> {
    let died = |(at, event): &(u64, WorldEvent)| {
        matches!(event, WorldEvent::MobHit { mob: hit, died: true, .. } if *hit == mob)
            .then_some(*at)
    };
    told.iter().find_map(died)
}

/// The cubes for Alice among `told` (each collects itself) that fell within 1.5 blocks (x, z) of
/// `at`, a critter's birth spot (a hoppet steps a little before it is rooted): time, prefab, count.
fn cubes(told: &[(u64, WorldEvent)], at: [f32; 3]) -> Vec<(u64, String, u32)> {
    let mine = |(ms, event): &(u64, WorldEvent)| match event {
        WorldEvent::LootCollected(cube) | WorldEvent::LootSpawned(cube)
            if cube.owner == EntityId(41)
                && (cube.at.x - at[0]).abs() < 1.5
                && (cube.at.z - at[2]).abs() < 1.5 =>
        {
            Some((*ms, cube.prefab.clone(), cube.count))
        }
        _ => None,
    };
    told.iter().filter_map(mine).collect()
}

/// The tome charges of Alice's claims among `told`: time and charge.
fn charges(told: &[(u64, WorldEvent)]) -> Vec<(u64, u32)> {
    let charge = |(ms, event): &(u64, WorldEvent)| match event {
        WorldEvent::Gather(GatherEvent::Claimed { tome, .. }) if *tome > 0 => Some((*ms, *tome)),
        _ => None,
    };
    told.iter().filter_map(charge).collect()
}

/// The cave's events so far.
fn cave_events(f: &Fixture, cave: WorldId) -> Vec<(SessionId, CaveEvent)> {
    let instance = f.host.registry().instance(cave).unwrap();
    instance.geode().unwrap().events().to_vec()
}

#[test]
fn a_tend_heals_to_full_then_dances_drops_its_cache_charges_and_dies() {
    let Some(content) = content() else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let (mut f, cave, t0) = cave(content);
    let (fed, cured) = (spot(2.0, 6.0), spot(-12.0, 6.0));
    let hungry = hoppet(&mut f, cave, (fed, 1), "_hungry", t0);
    let other = hoppet(&mut f, cave, (cured, 1), "_hungry", t0);
    spawn_in(&mut f.host.registry, cave, FOOD, fed, ALICE, t0);
    spawn_in(&mut f.host.registry, cave, HEALER, cured, ALICE, t0);
    let told = run(&mut f, t0, 6_500, |_, _| Vec::new());

    // The cure's heal: +50 from 1, then to the most one period later (FACT 0x1D6 50, 0x13C 0.5 s).
    let healed = |(ms, event): &(u64, WorldEvent)| match event {
        WorldEvent::Healed {
            target,
            health_after,
            ..
        } if *target == hungry => Some((*ms, *health_after)),
        _ => None,
    };
    let heals: Vec<(u64, f64)> = told.iter().filter_map(healed).collect();
    assert_eq!(
        heals.iter().map(|h| h.1).collect::<Vec<_>>(),
        [51.0, 100.0],
        "{heals:?}"
    );
    let t100 = heals[1].0;
    assert!((480..=560).contains(&(t100 - heals[0].0)), "{heals:?}");
    // The heal goes on again each period until the death (OBSERVED every 0.527 s).
    let again = added(&told, hungry, "cave_food_heal");
    assert!(again.len() >= 8, "{again:?}");
    assert!(
        again
            .windows(2)
            .all(|w| (480..=560).contains(&(w[1] - w[0]))),
        "{again:?}"
    );

    // The on-heal list at the next tick: killself and the dance (OBSERVED + 0.017-0.045).
    let killself = added(&told, hungry, "/killself_delay_effect");
    assert_eq!(killself.len(), 1, "{killself:?}");
    assert!(
        (17..=45).contains(&(killself[0] - t100)),
        "{killself:?} after {t100}"
    );

    // The loot frame (OBSERVED T100 + 0.302-0.327): 1-2 caches, 1 karma, maybe the egg, Alice's,
    // and +5 of charge (gathering.yaml reliquaryxplegendary) beside it.
    let loot = cubes(&told, fed);
    assert!(!loot.is_empty());
    assert!(
        loot.iter()
            .all(|(ms, _, count)| (300..=330).contains(&(ms - t100)) && *count == 1),
        "{loot:?}"
    );
    let count = |prefab: &str| loot.iter().filter(|cube| cube.1 == prefab).count();
    assert!((1..=2).contains(&count(CACHE)), "{loot:?}");
    assert_eq!(
        count("item/currency/martialarts/karma_positive"),
        1,
        "{loot:?}"
    );
    let eggs = count("item/egg/family/hoppet");
    assert_eq!(loot.len(), count(CACHE) + 1 + eggs, "{loot:?}");
    let points = GeodeData::builtin().gathering.charge.points["reliquaryxplegendary"];
    let tome = points * GeodeData::builtin().gathering.charge.tome_per_point;
    assert_eq!(charges(&told), [(loot[0].0, tome)]);

    // Its death 4 s after the killself (FACT), the cave told who tended it.
    let died = death(&told, hungry).expect("the tended critter dies");
    assert!(
        (4_040..=4_120).contains(&(died - t100)),
        "{died} after {t100}"
    );
    let events = cave_events(&f, cave);
    let tended = CaveEvent::CritterDied {
        species: "hoppet".into(),
        cause: CareCause::Tend,
        by: ALICE,
    };
    assert_eq!(
        events.iter().filter(|(_, event)| *event == tended).count(),
        1
    );
    let caches = events
        .iter()
        .filter(|(_, event)| *event == CaveEvent::CacheSpawned);
    assert_eq!(caches.count(), count(CACHE));
    let found = events
        .iter()
        .filter(|(_, event)| matches!(event, CaveEvent::EggFound { .. }));
    assert_eq!(found.count(), eggs);

    // The healer's cure on a hungry critter: nothing (its periodic's tag, FACT).
    let on_other = |(_, event): &&(u64, WorldEvent)| match event {
        WorldEvent::EffectAdded { holder, .. } => *holder == other,
        WorldEvent::Healed { target, .. } => *target == other,
        _ => false,
    };
    assert_eq!(told.iter().filter(on_other).count(), 0);
    assert_eq!(death(&told, other), None);
}

#[test]
fn a_treasure_critter_drops_a_batch_each_fuel_cycle_then_its_cache_and_dies() {
    let Some(content) = content() else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let (mut f, cave, t0) = cave(content);
    let (rich, poor) = (spot(2.0, 0.0), spot(-2.0, 0.0));
    let plentiful = hoppet(&mut f, cave, (rich, 1), "_plentiful", t0);
    let hungry = hoppet(&mut f, cave, (poor, 1), "_hungry", t0);
    // The omni held on both, a pulse every 0.25 s (OBSERVED, FACT 0x36A f9).
    let told = run(&mut f, t0, 7_000, |f, at| {
        let mut events = omni_hit(&mut f.host.registry, ALICE, plentiful, at).unwrap_or_default();
        events.extend(omni_hit(&mut f.host.registry, ALICE, hungry, at).unwrap_or_default());
        events
    });
    let dealt = |(_, event): &&(u64, WorldEvent)| matches!(event, WorldEvent::NothingDealt { target, .. } if *target == plentiful);
    assert!(told.iter().filter(dealt).count() >= 20);

    // Fuel 12 rises 0.5 s after the pulse that started it (FACT; OBSERVED 0.506-0.618 s), here at
    // the first tick after, no second waiting while one does; so the cycles take 0.72-0.76 s
    // (OBSERVED 0.728-0.774).
    let fuel = |mob: EntityId| {
        let changed = |(ms, event): &(u64, WorldEvent)| match event {
            WorldEvent::FuelChanged {
                entity,
                kind: 12,
                old,
                new,
                ..
            } if *entity == mob => Some((*ms, *old, *new)),
            _ => None,
        };
        told.iter().filter_map(changed).collect::<Vec<_>>()
    };
    let rises: Vec<u64> = (fuel(plentiful).into_iter())
        .filter(|(_, old, new)| *old < 1.0 && *new >= 1.0)
        .map(|(ms, _, _)| ms)
        .collect();
    let first = rises[0];
    assert!((500..=540).contains(&(first - 20)), "{rises:?}");
    assert!(
        rises
            .windows(2)
            .all(|w| (720..=760).contains(&(w[1] - w[0]))),
        "{rises:?}"
    );

    // A batch of 3 × 1 crystal at each rise, at the next tick (G5's queue), until the death.
    let loot = cubes(&told, rich);
    let died = death(&told, plentiful).expect("the treasure critter dies");
    let batches: Vec<u64> = rises.iter().copied().filter(|rise| *rise <= died).collect();
    for rise in &batches {
        let batch: Vec<_> = loot
            .iter()
            .filter(|(ms, prefab, _)| prefab == CRYSTAL && *ms > *rise && *ms - *rise <= 40)
            .collect();
        assert_eq!(batch.len(), 3, "{rise}: {loot:?}");
        assert!(batch.iter().all(|cube| cube.2 == 1));
    }
    assert!((7..=8).contains(&batches.len()), "{batches:?}");

    // The cache 4.75 s after the first batch's list (FACT), with its charge; the death 5 s after.
    let cache: Vec<u64> = (loot.iter())
        .filter(|cube| cube.1 == CACHE)
        .map(|cube| cube.0)
        .collect();
    assert_eq!(cache.len(), 1, "{loot:?}");
    assert!(
        (4_750..=4_790).contains(&(cache[0] - first)),
        "{cache:?} after {first}"
    );
    let points = GeodeData::builtin().gathering.charge.points["reliquaryxplegendary"];
    let tome = points * GeodeData::builtin().gathering.charge.tome_per_point;
    assert_eq!(charges(&told), [(cache[0], tome)]);
    assert!(
        (5_000..=5_040).contains(&(died - first)),
        "{died} after {first}"
    );
    let treasure = CaveEvent::CritterDied {
        species: "hoppet".into(),
        cause: CareCause::Treasure,
        by: ALICE,
    };
    let events = cave_events(&f, cave);
    assert_eq!(
        events
            .iter()
            .filter(|(_, event)| *event == treasure)
            .count(),
        1
    );

    // The hungry one: fuel 0 → 1, then 1 → 1 at each cycle, nothing else.
    let cycles = fuel(hungry);
    assert_eq!((cycles[0].1, cycles[0].2), (0.0, 1.0), "{cycles:?}");
    assert!(
        cycles.len() >= 8 && cycles[1..].iter().all(|c| (c.1, c.2) == (1.0, 1.0)),
        "{cycles:?}"
    );
    assert!(cubes(&told, poor).is_empty());
    assert_eq!(death(&told, hungry), None);

    // The wire: a pulse on a critter is care's, on anything else not.
    let pulse = |target: i64| Call {
        name: "OnPulseDamage".into(),
        component: Some(437),
        item: Some(1),
        params: vec![Param::List(vec![Param::Vec3f(poor)]), Param::Int64(target)],
        in_cave: true,
    };
    let call = pulse(i64::try_from(hungry.0).unwrap());
    assert_eq!(
        f.host.geode_call(&mut f.store, ALICE, &call),
        Route::Handled(())
    );
    assert_eq!(
        f.host.geode_call(&mut f.store, ALICE, &pulse(41)),
        Route::NotHandled
    );
}

#[test]
fn a_subdue_past_its_tier_level_stuns_and_kills_nothing() {
    let Some(content) = content() else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let (mut f, cave, t0) = cave(content);
    let low = hoppet(&mut f, cave, (spot(3.0, 3.0), 1), "", t0);
    let high = hoppet(&mut f, cave, (spot(-3.0, 3.0), 3), "", t0);
    // The barrier's smallest, fuel 11 +5: past tier 1's level 5, under tier 3's 99 (FACT).
    let mut told = Vec::new();
    for mob in [low, high] {
        let events = apply_in(&mut f.host.registry, cave, STUN_MINOR, (mob, ALICE), t0);
        told.extend(
            events
                .into_iter()
                .filter(|out| out.to == ALICE)
                .map(|out| (0, out.event)),
        );
    }
    told.extend(run(&mut f, t0, 1_000, |_, _| Vec::new()));
    assert_eq!(
        added(&told, low, "gameplay_subdue_persist").len(),
        1,
        "{told:?}"
    );
    assert!(added(&told, high, "gameplay_subdue_persist").is_empty());
    assert_eq!((death(&told, low), death(&told, high)), (None, None));
    let died = |(_, event): &(SessionId, CaveEvent)| matches!(event, CaveEvent::CritterDied { .. });
    assert!(!cave_events(&f, cave).iter().any(died));
}

/// An omni pulse on a blastflower, no critter, is answered as the official answers it: `OnDamageDealt
/// (flower, 0)` and the pulse's N-Charge, with no care and no fuel put on it; an id no creature
/// has is not care's.
#[test]
fn an_omni_pulse_on_a_flower_deals_nothing_and_costs_its_use() {
    let Some(content) = content() else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let (mut f, cave, now) = cave(content);
    let prefab = &GeodeData::builtin()
        .cave('a')
        .unwrap()
        .spawners
        .flowers
        .prefab;
    let (flower, _) = libretrv_world::geode::flowers::spawn_in(
        &mut f.host.registry,
        cave,
        prefab,
        (spot(2.0, 0.0), 0.0),
        now,
    );
    let flower = flower.expect("a flower is born");
    f.host.registry.tick(now);
    let events = omni_hit(&mut f.host.registry, ALICE, flower, now).expect("a creature's");
    let dealt = events.iter().any(
        |out| matches!(out.event, WorldEvent::NothingDealt { target, .. } if target == flower),
    );
    let paid = events
        .iter()
        .any(|out| matches!(out.event, WorldEvent::NChargeSet { .. }));
    assert!(dealt && paid, "{events:?}");
    let instance = f.host.registry().instance(cave).unwrap();
    assert!(instance.geode().unwrap().spawners.critter(flower).is_none());
    let fuel = events.iter().any(
        |out| matches!(&out.event, WorldEvent::EffectAdded { holder, .. } if *holder == flower),
    );
    assert!(!fuel, "no care's effect on a flower");
    assert!(omni_hit(&mut f.host.registry, ALICE, EntityId(999_999), now).is_none());
}
