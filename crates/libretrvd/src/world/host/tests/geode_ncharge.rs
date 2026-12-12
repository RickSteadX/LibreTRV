//! The Geode caves' host tests of G2c (plan §1.1): N-Charge, the Rocket Boots' thrust and the
//! falls.

use libretrv_content::tables::{Equip, ItemCatalog, Modifier, PlacementMaterial, Thruster};
use libretrv_store::{ItemRow, NewWorld};
use libretrv_world::geode::explorer::take_gas;
use libretrv_world::geode::ncharge::{change_in, current, thrust};
use libretrv_world::stats::Granted;
use libretrv_world::{Block, BlockCatalog, BlockKey, BlockPos};

use super::*;
use crate::world::host::geode::ncharge::energy_set;
use crate::world::host::geode::world::ARRIVAL;
use crate::world::net_event::{Param, parse_params};

/// The Rocket Boots.
const BOOTS: &str = "abilities/discovery/jump_thruster";

/// A host whose placeholder content has water and the boots' rate, a cave b-1 it loaded, and
/// Alice's outbox there (session 1, entity 41).
fn cave_fixture() -> (Fixture, WorldId, OutboxReader) {
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let keys = tables::PLACEHOLDER_BLOCKS
        .iter()
        .zip(tables::PLACEHOLDER_MATERIALS)
        .map(|(path, (block_type, flags, value))| {
            let material = PlacementMaterial {
                block_type,
                flags,
                value,
            };
            BlockKey::with_material(*path, material)
        });
    let water = PlacementMaterial {
        block_type: 19,
        flags: 0,
        value: 0,
    };
    let water = BlockKey::with_material("placeable/block/gameplay/water", water);
    content.blocks = BlockCatalog::from_keys(keys.chain([water])).unwrap();
    // The 475 jump thruster's 0x35E f5, as libretrv-content's gated test reads it.
    content.thruster = Some(Thruster {
        energy_per_second: 18.0,
    });
    // Alice's boots, without which a thrust spends nothing (G8a).
    let boots = ItemDef {
        category: "Discovery".into(),
        equip: Some(Equip {
            slot_type: 40,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(BOOTS)
    };
    let content = content.with_items(ItemCatalog::from_items(vec![boots]));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let new = NewWorld {
        seed: Some(7),
        ..NewWorld::new("geode_cave_b-1", WorldKind::GeodeCave)
    };
    let cave = f.store.worlds().create(Actor::server(), &new).unwrap().id;
    f.host.registry.load(&mut f.store, cave).unwrap();
    let (hub, alice) = (f.hub, f.account("Alice"));
    let boots = ItemRow {
        container: libretrv_world::inventory::ContainerKind::Discovery.index(),
        slot: 5,
        prefab: BOOTS.into(),
        count: 1,
        data: None,
    };
    f.store.items().write(alice, &[boots], &[]).unwrap();
    f.hub = cave;
    let (to_alice, _) = f.join(1, alice, 41);
    f.hub = hub;
    (f, cave, to_alice)
}

/// The values of the `SetNChargeLocal`s among `messages`.
fn ncharge_sets(messages: &[RawMessage]) -> Vec<i64> {
    let set = |message: &RawMessage| {
        let event = wire::WorldNetEvent::from_raw(message).ok()?;
        (event.event_name == "SetNChargeLocal").then_some(())?;
        match parse_params(&event.params.bytes).ok()?[..] {
            [Param::Int(value)] => Some(value),
            _ => None,
        }
    };
    messages.iter().filter_map(set).collect()
}

/// N-Charge is energy in mode 3, changed by whole points and told only then, regenerated
/// untold; the boots spend 18 a second from Begin + 0.143 s to End + 0.1 s, a ground hop
/// nothing, and the steps run on through a death.
#[test]
fn ncharge_changes_by_whole_points_and_the_boots_spend_it_while_they_thrust() {
    let (mut f, cave, mut to_alice) = cave_fixture();
    let a = SessionId(1);
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let name = |message: RawMessage| names(&[message]).remove(0);
    assert_eq!(
        name(energy_set(&f.host.registry, a, 41, 5)),
        "SetCombatEnergyLocal"
    );
    assert!(f.host.inbox(a).unwrap().push(AbilityInput::Mode(3), ms(0)));
    f.host.think(&mut f.store, ms(0));
    f.host.think(&mut f.store, ms(100));
    assert_eq!(
        name(energy_set(&f.host.registry, a, 41, 5)),
        "SetNChargeLocal"
    );
    drain(&mut to_alice);

    // From 100: −80 is 20, −80 again −60; then 8 a second (stat 43 80) that nobody is told.
    let mut events = change_in(&mut f.host.registry, a, -80.0, ms(200));
    events.extend(change_in(&mut f.host.registry, a, -80.0, ms(200)));
    f.host.route_engine(&mut f.store, events, ms(200));
    assert_eq!(ncharge_sets(&drain(&mut to_alice)), [20, -60]);
    f.host.think(&mut f.store, ms(1200));
    assert!(ncharge_sets(&drain(&mut to_alice)).is_empty());
    let now = current(f.host.registry().instance(cave).unwrap(), a);
    assert!((now + 52.0).abs() < 1e-3, "{now}");
    let events = change_in(&mut f.host.registry, a, 500.0, ms(1200));
    f.host.route_engine(&mut f.store, events, ms(1200));
    assert_eq!(
        ncharge_sets(&drain(&mut to_alice)),
        [100],
        "at most stat 42"
    );

    // A second's thrust from the air, the ticks every 40 ms.
    let mut steps = Vec::new();
    let run =
        |f: &mut Fixture, to: &mut OutboxReader, span: [u64; 2], steps: &mut Vec<(u64, i64)>| {
            for at in (span[0]..=span[1]).step_by(40) {
                f.host.think(&mut f.store, ms(at));
                let told = ncharge_sets(&drain(to));
                steps.extend(told.into_iter().map(|value| (at, value)));
            }
        };
    thrust(&mut f.host.registry, a, true, ms(2000));
    run(&mut f, &mut to_alice, [2000, 2960], &mut steps);
    thrust(&mut f.host.registry, a, false, ms(3000));
    run(&mut f, &mut to_alice, [3000, 3400], &mut steps);
    assert!((17..=18).contains(&steps.len()), "{steps:?}");
    let values: Vec<i64> = steps.iter().map(|&(_, value)| value).collect();
    let whole: Vec<i64> = (0..steps.len() as i64).map(|n| 99 - n).collect();
    assert_eq!(
        values, whole,
        "one point a set, regen eaten by the truncation"
    );
    let (first, last) = (steps[0].0, steps[steps.len() - 1].0);
    assert!((2143..2183).contains(&first), "{first}");
    assert!((3100..3140).contains(&last), "{last}");

    // A 0.2 s hop from the ground costs nothing.
    f.moved(1, ARRIVAL);
    drain(&mut to_alice);
    let mut hop = Vec::new();
    thrust(&mut f.host.registry, a, true, ms(4000));
    run(&mut f, &mut to_alice, [4000, 4160], &mut hop);
    thrust(&mut f.host.registry, a, false, ms(4200));
    run(&mut f, &mut to_alice, [4200, 4600], &mut hop);
    assert_eq!(hop, []);

    // Held from the ground it pays from its start; a death does not stop it.
    let mut held = Vec::new();
    thrust(&mut f.host.registry, a, true, ms(5000));
    run(&mut f, &mut to_alice, [5000, 5480], &mut held);
    let paid = held.len();
    assert!(paid >= 6, "{held:?}");
    let _ = take_gas(&mut f.host.registry, a, 5000.0, 1, ms(5500));
    run(&mut f, &mut to_alice, [5520, 5960], &mut held);
    assert!(held.len() >= paid + 7, "{held:?}");
}

/// A fall costs from 20 blocks on (30 is 168 of 1200, kind 0), counted from the highest report
/// since the ground or from a teleport's end, and nothing into water.
#[test]
fn a_fall_of_twenty_blocks_or_more_costs_gas_but_not_after_a_teleport_or_into_water() {
    let (mut f, _, mut to_alice) = cave_fixture();
    let a = SessionId(1);
    let gas = Modifier {
        stat: 36,
        op: 1,
        amount: 300.0,
        label: "companion".into(),
        flags: 16,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let events = (f.host.registry)
        .set_granted(a, Granted::Bonuses, vec![gas])
        .unwrap();
    f.host.route_engine(&mut f.store, events, Instant::now());
    f.host.think(&mut f.store, Instant::now());
    let blocks = &f.host.registry.content().blocks;
    let (ground, water) = (
        Block::Palette(blocks.palette_block(10, 0, 1).unwrap()),
        Block::Palette(blocks.palette_block(19, 0, 0).unwrap()),
    );
    for (pos, block) in [
        ([36, 246, 31], ground),
        ([34, 235, 31], ground),
        ([44, 217, 31], water),
        ([44, 218, 31], water),
    ] {
        let [x, y, z] = pos;
        let placed = f.host.registry.edit_block(a, BlockPos::new(x, y, z), block);
        f.host.route_joined(placed.unwrap().events);
    }
    f.moved(1, ARRIVAL);
    drain(&mut to_alice);
    let fall = |f: &mut Fixture, to: &mut OutboxReader, path: &[[f32; 3]]| {
        for &at in path {
            f.moved(1, at);
        }
        drain(to)
    };

    // Off a ledge 30 up: 168, the hit kind 0's frame.
    let ledge = [
        [36.5, 247.001, 31.5],
        [37.5, 240.0, 31.5],
        [37.5, 217.001, 31.5],
    ];
    let told = fall(&mut f, &mut to_alice, &ledge);
    assert_eq!(
        names(&told),
        ["SetHealthLocal", "DamageReceived", "CancelFishing"]
    );
    assert_eq!(set_health(&told[0]), Some((41, 1032)));
    let event = wire::WorldNetEvent::from_raw(&told[1]).unwrap();
    let params = parse_params(&event.params.bytes).unwrap();
    assert_eq!(params.last(), Some(&Param::Int(0)));

    // 19 up: nothing.
    let ledge = [
        [34.5, 236.001, 31.5],
        [35.5, 228.0, 31.5],
        [35.5, 217.001, 31.5],
    ];
    let told = fall(&mut f, &mut to_alice, &ledge);
    assert!(
        told.iter().all(|m| set_health(m).is_none()),
        "{:?}",
        names(&told)
    );

    // 43 up, but a teleport ended at 230: 13.
    f.moved(1, [37.5, 260.0, 31.5]);
    f.moved(1, [37.5, 230.0, 31.5]);
    f.host.delve_teleport_finished(a);
    let told = fall(&mut f, &mut to_alice, &[[37.5, 217.001, 31.5]]);
    assert!(
        told.iter().all(|m| set_health(m).is_none()),
        "{:?}",
        names(&told)
    );

    // 43 up into water: nothing.
    let pool = [[44.5, 260.0, 31.5], [44.5, 217.001, 31.5]];
    let told = fall(&mut f, &mut to_alice, &pool);
    assert!(
        told.iter().all(|m| set_health(m).is_none()),
        "{:?}",
        names(&told)
    );
}
