//! The Geode caves' skeleton (G0, plan §1.2): the data files read as their defaults, and a cave's
//! world that opens through the factory's cave line on the stub ground, where a player joins,
//! moves, lands, teleports, begins an interaction and leaves, every hook of those running and
//! nothing told of the cave but the entry.

use libretrv_store::NewWorld;
use libretrv_world::geode::GeodeData;
use libretrv_world::geode::ground::STUB_TOP;

use super::*;
use crate::world::actions::Actions;
use crate::world::host::geode::Ask;
use crate::world::host::geode::world::ARRIVAL;

#[test]
fn a_cave_opens_on_the_stub_ground_and_runs_its_hooks_quietly() {
    assert!(GeodeData::parse().is_ok());

    let mut f =
        Fixture::start_with_content(None, synthetic(), None, FIRST_ID, tables::placeholder());
    let alice = f.account("Alice");
    let new = NewWorld {
        seed: Some(7),
        ..NewWorld::new("geode_cave_b-1", WorldKind::GeodeCave)
    };
    let cave = f.store.worlds().create(Actor::server(), &new).unwrap().id;
    f.host.registry.load(&mut f.store, cave).unwrap();
    let instance = f.host.registry().instance(cave).unwrap();
    assert_eq!(
        instance.geode().map(|cave| (cave.letter, cave.seed)),
        Some(('b', 7))
    );
    let [x, _, z] = ARRIVAL.map(|v| v.floor() as i32);
    assert!(!instance.block_at(BlockPos::new(x, STUB_TOP, z)).is_air());
    assert!(
        instance
            .block_at(BlockPos::new(x, STUB_TOP + 1, z))
            .is_air()
    );
    let tier_at = libretrv_world::geode::tiers::tier_at;
    assert_eq!(tier_at(instance, ARRIVAL), Some(1));
    assert_eq!(
        tier_at(f.host.registry().instance(f.hub).unwrap(), ARRIVAL),
        None
    );

    let hub = f.hub;
    f.hub = cave;
    f.join(1, alice, 41);
    f.hub = hub;
    let [x, y, z] = ARRIVAL;
    f.moved_at(1, [x, y + 12.0, z], [0.0, -6.0, 0.0]);
    f.moved_at(1, ARRIVAL, [0.0; 3]);
    // The actions layer asks for the landing after the update in the air (`Actions::landed`).
    let mut actions = Actions::default();
    assert!(actions.landed(41, [0.0, -6.0, 0.0], true).is_none());
    assert_eq!(
        actions.landed(41, [0.0; 3], true).unwrap().geode,
        [Ask::Landed]
    );
    assert!(actions.landed(41, [0.0; 3], true).is_none());
    f.host.geode_ask(SessionId(1), Ask::Landed);
    f.host.delve_teleport_finished(SessionId(1));
    let begun = f
        .host
        .registry
        .delve_interaction(SessionId(1), EntityId(999), 1, Instant::now());
    assert!(begun.is_none(), "no owner serves the entity yet");
    f.host.think(&mut f.store, Instant::now());
    f.host.leave(&mut f.store, SessionId(1));

    let cave = f.host.registry().instance(cave).unwrap().geode().unwrap();
    let called: Vec<&str> = cave.hooks_called().iter().copied().collect();
    let ran = [
        "on_interact",
        "on_join",
        "on_landed",
        "on_leave",
        "on_move",
        "on_teleport_finished",
        "on_tick",
    ];
    assert_eq!(called, ran);
    // G1's entry the one thing told (`libretrv_world::geode::visits`).
    let entered = libretrv_world::geode::events::CaveEvent::Entered {
        letter: 'b',
        fresh: true,
    };
    assert_eq!(cave.events(), [(SessionId(1), entered)]);
}
