//! The Geode caves' host tests of G10a (plan §2): the module tools on the abilities engine, over
//! the install's prefabs (their chains are the install's, so the tests read them there).
//!
//! Install-gated: `TRV_INSTALL=<a 103-475 install> cargo test -p libretrvd --lib geode_tools`;
//! without it each test prints that it skipped.

use std::path::{Path, PathBuf};

use libretrv_store::{ItemRow, NewWorld};
use libretrv_world::abilities::AbilityInput;
use libretrv_world::geode::CaveEvent;
use libretrv_world::geode::coins::lay_coin;
use libretrv_world::geode::drain::put_on_player;
use libretrv_world::geode::ncharge::current;
use libretrv_world::geode::tools::claw_shot;
use libretrv_world::inventory::ContainerKind;

use super::*;
use crate::world::host::geode::world::ARRIVAL;
use crate::world::net_event::{Param, parse_params};

const VACUUM: &str = "abilities/discovery/vacuum";
const PATHPAINTER: &str = "abilities/discovery/pathpainter";
const BARRIER: &str = "abilities/discovery/barrier";
const CLAW: &str = "abilities/discovery/hookshot";
const OMNI: &str = "abilities/discovery/omni_tool";
const COIN: &str = "placeable/block/gameplay/pickup_coin_geode_crystal_small";

/// The install, or `None` (the test skipped) without it.
fn install() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("TRV_INSTALL")?);
    root.join("manifest.txt").is_file().then_some(root)
}

/// A host on the install's content, a cave b-1 it loaded, and one player a entry of `players`
/// (session n, entity 40 + n, from 1), each with its module and its upgrade nodes in the
/// DiscoveryInventory, standing at ARRIVAL in mode 3: the cave and each player's outbox.
fn cave_of(root: &Path, players: &[(&str, &[&str])]) -> (Fixture, WorldId, Vec<OutboxReader>) {
    let content = tables::from_install(root).unwrap();
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let new = NewWorld {
        seed: Some(7),
        ..NewWorld::new("geode_cave_b-1", WorldKind::GeodeCave)
    };
    let cave = f.store.worlds().create(Actor::server(), &new).unwrap().id;
    f.host.registry.load(&mut f.store, cave).unwrap();
    let mut readers = Vec::new();
    for (n, (module, nodes)) in (1..).zip(players) {
        let account = f.account(&format!("Player{n}"));
        let data = (!nodes.is_empty()).then(|| serde_json::json!({"upgraded": {"nodes": nodes}}));
        let row = ItemRow {
            container: ContainerKind::Discovery.index(),
            slot: 0,
            prefab: (*module).into(),
            count: 1,
            data,
        };
        f.store.items().write(account, &[row], &[]).unwrap();
        let hub = f.hub;
        f.hub = cave;
        let (reader, _) = f.join(n, account, 40 + n);
        f.hub = hub;
        f.moved(n, ARRIVAL);
        let now = Instant::now();
        assert!(
            f.host
                .inbox(SessionId(n))
                .unwrap()
                .push(AbilityInput::Mode(3), now)
        );
        f.host.drain_inbox(&mut f.store, SessionId(n));
        readers.push(reader);
    }
    f.host.think(&mut f.store, Instant::now());
    for reader in &mut readers {
        drain(reader);
    }
    (f, cave, readers)
}

/// The entity id of session `n`'s module, its DiscoveryInventory's slot 0.
fn module(f: &Fixture, n: u64) -> u64 {
    let held = f.host.registry().inventory(SessionId(n)).unwrap();
    let container = held.container(ContainerKind::Discovery).unwrap();
    container.slots().flatten().next().unwrap().item.id.0
}

/// `input` of session `n` at `at`, drained at once as trvd's inbox is.
fn input(f: &mut Fixture, n: u64, input: AbilityInput, at: Instant) {
    assert!(f.host.inbox(SessionId(n)).unwrap().push(input, at));
    f.host.drain_inbox(&mut f.store, SessionId(n));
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

/// Session `n`'s N-Charge, whole.
fn ncharge(f: &Fixture, cave: WorldId, n: u64) -> i64 {
    current(f.host.registry().instance(cave).unwrap(), SessionId(n)) as i64
}

/// The cave cell `dx` east of ARRIVAL.
fn cell_east(dx: i32) -> [i32; 3] {
    let [x, y, z] = ARRIVAL.map(|v| v.floor() as i32);
    [x + dx, y, z]
}

/// The Vaca-matic: 80 off N-Charge 95 ms after its begin (60 with `vacuum_07`'s useCost), the
/// coins in its radius claimed and the far one left; the refund once a use, +40 with
/// `vacuum_upgrade_02`, +30 with `_07` too, none without `_02`, about 0.6 s on; CooldownComplete
/// 20 s on with `vacuum_03`'s −20; each use told as `ToolUsed`.
#[test]
fn the_vacamatic_costs_harvests_its_radius_and_refunds_once_by_its_upgrades() {
    let Some(root) = install() else {
        eprintln!("skipped: TRV_INSTALL unset");
        return;
    };
    let players: [(&str, &[&str]); 3] = [
        (VACUUM, &["vacuum_01", "vacuum_02", "vacuum_03"]),
        (VACUUM, &["vacuum_01", "vacuum_03"]),
        (VACUUM, &["vacuum_02", "vacuum_07"]),
    ];
    let (mut f, cave, mut readers) = cave_of(&root, &players);
    let (near, near2, far) = (cell_east(3), cell_east(-4), cell_east(25));
    for cell in [near, near2, far] {
        lay_coin(&mut f.host.registry, cave, cell, COIN, false);
    }
    let full = ncharge(&f, cave, 1);
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    for n in 1..=3 {
        let item = module(&f, n);
        input(&mut f, n, begin(item, 1, VACUUM), ms(0));
    }
    let mut told: [Vec<(u64, i64)>; 3] = Default::default();
    let mut completed = Vec::new();
    let complete = protocol::cooldown_complete(41, bytes::Bytes::from(VACUUM), "", "");
    let steps = (0..=1500).step_by(20).chain((1600..=20_400).step_by(20));
    for at in steps {
        f.host.think(&mut f.store, ms(at));
        for (n, reader) in readers.iter_mut().enumerate() {
            let messages = drain(reader);
            if n == 0 && messages.contains(&complete) {
                completed.push(at);
            }
            told[n].extend(ncharge_sets(&messages).into_iter().map(|v| (at, v)));
        }
    }
    // The cost at the first tick past 95 ms: 80, Carol's 60.
    assert_eq!(told[0].first(), Some(&(100, full - 80)), "{:?}", told[0]);
    assert_eq!(told[1].first(), Some(&(100, full - 80)), "{:?}", told[1]);
    assert_eq!(told[2].first(), Some(&(100, full - 60)), "{:?}", told[2]);
    // The refund once, about 0.6 s on, over what regen added untold.
    let after = |n: usize| -> Vec<(u64, i64)> {
        let rest = told[n].iter().skip(1).filter(|(at, _)| *at <= 1500);
        rest.map(|&(at, v)| (at, v - told[n][0].1)).collect()
    };
    let refund = |n: usize, amount: i64| {
        let steps = after(n);
        let [(at, up)] = steps[..] else {
            panic!("not one refund: {steps:?}");
        };
        assert!((500..=800).contains(&at), "refund at {at}");
        assert!((amount..=amount + 8).contains(&up), "refund {up}");
    };
    refund(0, 40);
    refund(2, 30);
    assert_eq!(after(1), [], "no refund without vacuum_upgrade_02");
    // The two coins in its radius claimed for each, the far one left.
    let instance = f.host.registry().instance(cave).unwrap();
    let coins = &instance.geode().unwrap().coins;
    for entity in [41, 42, 43] {
        let entry = |cell| coins.entry(cell, EntityId(entity));
        let taken = Some((false, false));
        assert_eq!(
            [entry(near), entry(near2), entry(far)],
            [taken, taken, None]
        );
    }
    // Its cooldown, 40 − 20, from its answer.
    let [at] = completed[..] else {
        panic!("not one CooldownComplete: {completed:?}");
    };
    assert!((20_080..=20_200).contains(&at), "{at}");
    let used = (instance.geode().unwrap().events().iter())
        .filter(|(_, event)| {
            *event
                == CaveEvent::ToolUsed {
                    prefab: VACUUM.into(),
                }
        })
        .count();
    assert_eq!(used, 3);
}

/// The other tools: the Pathpainter 80 off with its jump and speed rows for 5 s; the Barrier 60
/// off holding `shield_effect_00` 4 s, no cooldown told; the Climbing Claw 40 off at its attach,
/// nothing with `hookshot_effect_free` held (its Set 0); the omni tool's hold ×0.5 speed until its
/// end, its CooldownComplete once about 0.33 s on.
#[test]
fn the_claw_pays_at_its_attach_the_pathpainter_boosts_and_the_barrier_shields() {
    let Some(root) = install() else {
        eprintln!("skipped: TRV_INSTALL unset");
        return;
    };
    let players: [(&str, &[&str]); 5] = [
        (PATHPAINTER, &["pathpainter_02"]),
        (BARRIER, &[]),
        (CLAW, &[]),
        (CLAW, &[]),
        (OMNI, &[]),
    ];
    let (mut f, cave, mut readers) = cave_of(&root, &players);
    let full = ncharge(&f, cave, 1);
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let free = ["abilities/discovery/hookshot/hookshot_effect_free".to_owned()];
    let events = put_on_player(&mut f.host.registry, SessionId(4), &free, ms(0));
    f.host.route_engine(&mut f.store, events, ms(0));
    let item = module(&f, 1);
    input(&mut f, 1, begin(item, 1, PATHPAINTER), ms(0));
    let item = module(&f, 2);
    input(&mut f, 2, begin(item, 1, BARRIER), ms(0));
    for n in [3, 4] {
        let item = module(&f, n);
        input(&mut f, n, begin(item, 1, CLAW), ms(0));
    }
    // The omni's begin is today's Other (`actions.rs`), a tick in: the cooldowns run by the
    // ticks' steps, and the first step here is the setup's.
    let held = AbilityInput::Other {
        counter: 1,
        path: OMNI.into(),
        slot_type: None,
    };
    let slowed = |f: &Fixture| {
        let sheet = f.host.registry().stats(SessionId(5)).unwrap();
        let rows = sheet.modifiers().values();
        rows.filter(|m| (m.stat, m.op, m.amount) == (8, 4, 0.5))
            .count()
    };
    let rows = |f: &Fixture| -> Vec<(i64, i64, f32)> {
        let sheet = f.host.registry().stats(SessionId(1)).unwrap();
        let rows = sheet.modifiers().values();
        let rows = rows.filter(|m| m.label == "pathpaintermods");
        let mut rows: Vec<_> = rows.map(|m| (m.stat, m.op, m.amount)).collect();
        rows.sort_by_key(|row| row.0);
        rows
    };
    let mut told: [Vec<(u64, i64)>; 5] = Default::default();
    let mut all: [Vec<RawMessage>; 5] = Default::default();
    let mut omni_done = Vec::new();
    let complete = protocol::cooldown_complete(45, bytes::Bytes::from(OMNI), "", "");
    for at in (0..=5600).step_by(20) {
        if at == 300 {
            // The claws' release: the origin and the end in one tick, at the floor ahead of them.
            for n in [3, 4] {
                let origin = [ARRIVAL[0], ARRIVAL[1] + 1.0, ARRIVAL[2]];
                let aim = (origin, [1.0, -1.0, 0.0]);
                let item = module(&f, n) as i64;
                let shot = claw_shot(&mut f.host.registry, SessionId(n), item, aim, ms(at));
                f.host.route_engine(&mut f.store, shot.unwrap(), ms(at));
                let end = AbilityInput::End {
                    counter: 1,
                    path: CLAW.into(),
                    until: None,
                };
                input(&mut f, n, end, ms(at));
            }
        }
        if at == 20 {
            input(&mut f, 5, held.clone(), ms(at));
        }
        if at == 1000 {
            let end = AbilityInput::End {
                counter: 1,
                path: OMNI.into(),
                until: None,
            };
            assert_eq!(slowed(&f), 1, "the omni's hold slows");
            input(&mut f, 5, end, ms(at));
            assert_eq!(slowed(&f), 0, "its end frees");
        }
        f.host.think(&mut f.store, ms(at));
        if at == 1000 {
            assert_eq!(rows(&f), [(8, 0, 0.25), (37, 0, 0.25)]);
        }
        for (n, reader) in readers.iter_mut().enumerate() {
            let messages = drain(reader);
            if n == 4 && messages.contains(&complete) {
                omni_done.push(at);
            }
            told[n].extend(ncharge_sets(&messages).into_iter().map(|v| (at, v)));
            all[n].extend(messages);
        }
    }
    assert!(rows(&f).is_empty(), "the boost's rows gone by 5.6 s");
    assert_eq!(told[0].first(), Some(&(100, full - 80)));
    assert_eq!(told[1].first(), Some(&(120, full - 60)));
    // The shield in 0x102 from the answer, gone 4 s on; no cooldown for the barrier.
    let shield = "abilities/discovery/barrier/shield_effect_00";
    let (adds, gone): (Vec<_>, Vec<_>) = [0, 1]
        .map(|map| map_patches(&all[1], 42, map))
        .into_iter()
        .unzip();
    let added: Vec<u64> = (adds.iter().flatten())
        .filter(|(_, path, _)| path == shield)
        .map(|(id, ..)| *id)
        .collect();
    let [id] = added[..] else {
        panic!("not one shield: {adds:?}");
    };
    assert!(gone.iter().flatten().any(|gone| *gone == id));
    assert!(!names(&all[1]).iter().any(|name| name == "CooldownComplete"));
    // The claw: 40 at its attach after the release; the free claw nothing, though it attached.
    let [(at, value)] = told[2][..] else {
        panic!("not one claw cost: {:?}", told[2]);
    };
    // Its hook flies about 1.4 blocks to the floor here, so it attaches a few ticks on.
    assert!((320..=1400).contains(&at), "{at}");
    assert!((full - 40..=full - 40 + 8).contains(&value), "{value}");
    assert_eq!(told[3], [], "the free claw pays nothing");
    let destination = "abilities/discovery/hookshot/hookshot_destination";
    let attached = |messages: &[RawMessage]| {
        let spawns = messages
            .iter()
            .filter_map(|m| wire::WorldSpawnEntity::from_raw(m).ok());
        spawns
            .filter(|spawn| spawn.asset_path.as_deref() == Some(destination))
            .count()
    };
    assert!(attached(&all[3]) >= 1, "the free claw attached");
    let [at] = omni_done[..] else {
        panic!("not one omni CooldownComplete: {omni_done:?}");
    };
    assert!((340..=420).contains(&at), "{at}");
}
