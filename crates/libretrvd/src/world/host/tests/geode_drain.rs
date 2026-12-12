//! The Geode caves' host tests of G2b (plan §2): the battery's managers walk the tiers and their
//! drains take G.A.S. in the tier frame, an upgrade's intercept blocks its list, and the omni
//! tool's mining boost holds while its gate does. The prefabs mirror the 103-475 install's under
//! its paths (the content's gated test reads the real ones).

use std::collections::BTreeMap;

use libretrv_content::tables::{
    Applies, ApplyEffects, Condition, Drain, Effect, EffectBase, EffectDetail, Equip, Intercept,
    InterceptEntry, ItemCatalog, ItemEffects, Modifier, Periodic, Prefab, Prefabs, Requirements,
    StatEffect, TierManager,
};
use libretrv_entity::{Body, Val};
use libretrv_store::{ItemRow, NewWorld};
use libretrv_world::geode::CaveEvent;
use libretrv_world::geode::drain::{put_on_player, set_cave_tiers};
use libretrv_world::geode::explorer::take_gas;
use libretrv_world::geode::tiers::{CaveTiers, SLOT_EDGE};
use libretrv_world::inventory::ContainerKind;
use libretrv_world::stats::Granted;

use super::*;
use crate::world::host::geode::world::ARRIVAL;

const BATTERY: &str = "abilities/discovery/battery";
const UPGRADE: &str = "abilities/discovery/battery/intercept_debuff_tier3";
const SPAWNER: &str = "abilities/discovery/omnitool/mining_boost_spawner";
const BOOST: &str = "abilities/discovery/omnitool/mining_boost_effect";
/// Made up: a drain of the whole energy, the test's way below the boost's gate.
const SINK: &str = "test/energy_sink";
const PROTECTION: &str = "effects/effect_spawn_protection";
const NEVER: f32 = f32::MIN;

fn battery(name: &str) -> String {
    format!("{BATTERY}/{name}")
}

fn effect(path: &str, component: u64, duration: f32, detail: EffectDetail) -> Prefab {
    let base = EffectBase {
        world_check: true,
        duration,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    Prefab {
        path: path.to_owned(),
        components: vec![component],
        effect: Some(Effect {
            component,
            base,
            detail,
        }),
        ..Prefab::default()
    }
}

/// `prefab` as the battery's own: types 16 and 17 alone, transient.
fn in_caves(mut prefab: Prefab) -> Prefab {
    prefab.requirements = Some(Requirements {
        conditions: vec![Condition::WorldType {
            only: vec![16, 17],
            never: Vec::new(),
        }],
        of_controller: false,
    });
    prefab.tags = vec!["transient".into()];
    prefab
}

/// The battery item, its delay, its two managers, their drains (`cave_damage_*`: the quarters
/// {4 s, 1}, the halves {2 s, 1}, tier N {1 s, 4, 9, 14, 19}), the upgrade intercept of tier 3,
/// the omni tool's boost, the spawn protection, and the test's energy sink.
fn prefabs() -> Prefabs {
    let drain = |path: &str, period: f32, health: i64| {
        let drain = Drain {
            period,
            health,
            health_share: 0.0,
            energy: (0, 0.0, false),
        };
        let mut prefab = in_caves(effect(path, 0x25E, -1.0, EffectDetail::Drain(drain)));
        prefab.refreshes.refreshable = true;
        prefab
    };
    let quarters =
        |tier: u8| [1, 2].map(|n| battery(&format!("cave_damage_tier{tier}_25_percent_{n}")));
    let mut lower: Vec<Vec<String>> = vec![Vec::new()];
    lower.extend((1..=4).map(|tier| quarters(tier).to_vec()));
    lower.push(vec![battery("cave_damage_tier5_50_percent")]);
    let mut upper = vec![Vec::new(), vec![battery("cave_damage_50_percent")]];
    upper.extend((2..=5).map(|tier| vec![battery(&format!("cave_damage_tier{tier}"))]));
    let manager = |name: &str, tiers, cumulative| {
        let manager = TierManager { tiers, cumulative };
        in_caves(effect(
            &battery(name),
            0x37E,
            NEVER,
            EffectDetail::TierManager(manager),
        ))
    };
    let delay = ApplyEffects {
        effects: vec![
            battery("battery_lower_debuff_manager"),
            battery("battery_upper_debuff_manager"),
        ],
        held: true,
        ends_children: true,
        delay: 2.0,
        ..ApplyEffects::default()
    };
    let blocked = [
        "cave_damage_tier2",
        "cave_damage_tier1_25_percent_1",
        "cave_damage_tier3",
    ];
    let upgrade = Intercept {
        mode: 1,
        removes: false,
        own_caster: false,
        entries: vec![InterceptEntry {
            into: String::new(),
            intercepts: blocked.map(battery).to_vec(),
        }],
        cast: true,
        sourced: false,
    };
    let boost_row = Modifier {
        stat: 14,
        op: 0,
        amount: 0.5,
        label: "omnitoolupgrades".into(),
        flags: 16,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let mut boost = effect(
        BOOST,
        0x110,
        2.0,
        EffectDetail::Stats(StatEffect {
            modifiers: vec![boost_row],
            holder_is_source: false,
        }),
    );
    boost.refreshes.refreshable = true;
    boost.requirements = Some(Requirements {
        conditions: vec![Condition::EnergyPercent {
            low: 0.5,
            high: 0.0,
            mode: 0,
        }],
        of_controller: false,
    });
    let spawner = Periodic {
        applies: Applies {
            effect: BOOST.into(),
            by_holder: true,
            transient: false,
            removed_at_end: false,
        },
        period: 1.0,
        always: true,
        at_once: false,
    };
    let sink = Drain {
        period: 0.0,
        health: 0,
        health_share: 0.0,
        energy: (100, 0.0, false),
    };
    let mut all = vec![
        Prefab {
            path: BATTERY.into(),
            kind: 0x36,
            components: vec![0x62, 0x82, 0x12A],
            item_effects: Some(Box::new(ItemEffects {
                effects: vec![battery("battery_debuff_delay")],
                casts: false,
            })),
            ..Prefab::default()
        },
        effect(
            &battery("battery_debuff_delay"),
            0x5C,
            NEVER,
            EffectDetail::Apply(delay),
        ),
        manager("battery_lower_debuff_manager", lower, false),
        manager("battery_upper_debuff_manager", upper, true),
        in_caves(effect(
            UPGRADE,
            0x1B4,
            NEVER,
            EffectDetail::Intercept(upgrade),
        )),
        effect(SPAWNER, 0x13C, NEVER, EffectDetail::Periodic(spawner)),
        boost,
        effect(SINK, 0x25E, NEVER, EffectDetail::Drain(sink)),
        effect(
            PROTECTION,
            0x110,
            3.0,
            EffectDetail::Stats(StatEffect {
                modifiers: Vec::new(),
                holder_is_source: false,
            }),
        ),
    ];
    for tier in 1..=4 {
        all.extend(quarters(tier).map(|path| drain(&path, 4.0, 1)));
    }
    for half in ["cave_damage_50_percent", "cave_damage_tier5_50_percent"] {
        all.push(drain(&battery(half), 2.0, 1));
    }
    for (tier, health) in [(2, 4), (3, 9), (4, 14), (5, 19)] {
        all.push(drain(
            &battery(&format!("cave_damage_tier{tier}")),
            1.0,
            health,
        ));
    }
    Prefabs::from_prefabs(all)
}

/// A host whose content holds the battery and its chain, and a cave b-1 it loaded on fixed tiers:
/// the arrival's room 1, the next two in z 2 and 4.
fn cave_fixture() -> (Fixture, WorldId) {
    let battery = ItemDef {
        category: "Discovery".into(),
        equip: Some(Equip {
            slot_type: 45,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(BATTERY)
    };
    let world = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(ItemCatalog::from_items(vec![battery]))
        .with_prefabs(prefabs());
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(world));
    let new = NewWorld {
        seed: Some(7),
        ..NewWorld::new("geode_cave_b-1", WorldKind::GeodeCave)
    };
    let cave = f.store.worlds().create(Actor::server(), &new).unwrap().id;
    f.host.registry.load(&mut f.store, cave).unwrap();
    let [x, y, z] = ARRIVAL.map(|v| (v.floor() as i32).div_euclid(SLOT_EDGE));
    let slots = BTreeMap::from([([x, y, z], 1), ([x, y, z + 1], 2), ([x, y, z + 2], 4)]);
    assert!(set_cave_tiers(
        &mut f.host.registry,
        cave,
        CaveTiers::fixed(slots)
    ));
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

/// The arrival moved `rooms` rooms on in z.
fn room(rooms: f32) -> [f32; 3] {
    let [x, y, z] = ARRIVAL;
    [x, y, z + rooms * SLOT_EDGE as f32]
}

/// The own 0x37C bodies of `player`'s own updates among `messages`, each update with its parts.
fn tier_updates(messages: &[RawMessage], player: u64) -> Vec<Vec<(u64, Vec<u8>)>> {
    let updates = messages.iter().filter(|m| {
        wire::WorldEntityUpdate::from_raw(m)
            .is_ok_and(|update| update.entity_or_container_id as u64 == player)
    });
    let updates = updates.map(update_components);
    updates
        .filter(|parts| parts.iter().any(|(wire, _)| *wire == 0x37C))
        .collect()
}

fn tiers(new: i64, old: i64) -> (u64, Vec<u8>) {
    let mut body = Body::new(0x37C).unwrap();
    body.set(0, Val::Int(new))
        .unwrap()
        .set(1, Val::Int(old))
        .unwrap();
    (0x37C, body.encode())
}

/// The battery goes on at the first tick: its managers 2.0 s on, in 0x102 f1, consecutive, lower
/// first, in the frame of the first takes (1199, 1198 with the tier-3 upgrade's quarter blocked);
/// tier 1 takes 1 and 2 by turns every 2.0 s; a room of tier 2 is checked within 1.3 s, its frame
/// two quarters then 0x37C {2, 1}; tier 4 takes 14 a second; a walk back follows the room; a lethal
/// tier change puts 0x37C in the death's own update. The upgrade blocks its three alone; no drain
/// is ever in 0x102.
#[test]
fn the_battery_drains_by_tier_in_the_tier_frame() {
    let (mut f, cave) = cave_fixture();
    let alice = f.account("Alice");
    let row = ItemRow {
        container: ContainerKind::Discovery.index(),
        slot: 1,
        prefab: BATTERY.into(),
        count: 1,
        data: None,
    };
    f.store.items().write(alice, &[row], &[]).unwrap();
    let mut to_alice = join_in(&mut f, cave, 1, alice);
    let a = SessionId(1);
    let gas = Modifier {
        stat: 36,
        op: 1,
        amount: 300.0,
        label: "companion".into(),
        flags: 20,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let mut events = (f.host.registry)
        .set_granted(a, Granted::Bonuses, vec![gas])
        .unwrap();
    events.extend(put_on_player(
        &mut f.host.registry,
        a,
        &[UPGRADE.into()],
        ms(0),
    ));
    f.host.route_engine(&mut f.store, events, ms(0));
    drain(&mut to_alice);

    // Each think's frames, Alice's health in them, her map adds and the 0x37C updates.
    let mut told: BTreeMap<u64, Vec<Vec<RawMessage>>> = BTreeMap::new();
    let mut run = |f: &mut Fixture, from: u64, to: u64, to_alice: &mut OutboxReader| {
        for at in (from..=to).step_by(100) {
            f.host.think(&mut f.store, ms(at));
            let frames = drain_frames(to_alice);
            if !frames.is_empty() {
                told.insert(at, frames);
            }
        }
    };
    let health = |frames: &[Vec<RawMessage>]| -> Vec<i64> {
        frames
            .iter()
            .flatten()
            .filter_map(set_health)
            .map(|(_, h)| h)
            .collect()
    };
    run(&mut f, 0, 6400, &mut to_alice);
    f.moved_at(1, room(1.0), [0.0; 3]);
    run(&mut f, 6500, 7400, &mut to_alice);
    f.moved_at(1, room(2.0), [0.0; 3]);
    run(&mut f, 7500, 9400, &mut to_alice);
    f.moved_at(1, room(1.0), [0.0; 3]);
    run(&mut f, 9500, 10400, &mut to_alice);
    let events = take_gas(&mut f.host.registry, a, 1129.0, 4, ms(10450));
    f.host.route_engine(&mut f.store, events, ms(10450));
    drain(&mut to_alice);
    f.moved_at(1, room(2.0), [0.0; 3]);
    run(&mut f, 10500, 11000, &mut to_alice);

    let takes: Vec<(u64, Vec<i64>)> = (told.iter())
        .map(|(at, frames)| (*at, health(frames)))
        .filter(|(_, health)| !health.is_empty())
        .collect();
    let expected: Vec<(u64, Vec<i64>)> = vec![
        (2000, vec![1199, 1198]),
        (4000, vec![1197]),
        (6000, vec![1196, 1195]),
        (7000, vec![1194, 1193]),
        (8000, vec![1192, 1191, 1190, 1176]),
        (9000, vec![1162]),
        (10000, vec![1161, 1147, 1146, 1145]),
        (11000, vec![15, 14, 0]),
    ];
    assert_eq!(takes, expected);

    // The T0 frame: the two managers in f1, consecutive, lower first, with its takes.
    let t0_frames = &told[&2000];
    let with_both: Vec<&Vec<RawMessage>> = (t0_frames.iter())
        .filter(|frame| {
            !map_patches(frame, 41, 1).0.is_empty() && !health(&[frame.to_vec()]).is_empty()
        })
        .collect();
    assert_eq!(with_both.len(), 1, "one frame holds the adds and the takes");
    let all: Vec<RawMessage> = told.values().flatten().flatten().cloned().collect();
    let (f1_adds, _) = map_patches(&all, 41, 1);
    let adds: Vec<(u64, &str)> = f1_adds
        .iter()
        .map(|(id, path, _)| (*id, path.as_str()))
        .collect();
    assert_eq!(adds.len(), 2, "no drain in f1: {adds:?}");
    assert_eq!(adds[0].1, battery("battery_lower_debuff_manager"));
    assert_eq!(adds[1].1, battery("battery_upper_debuff_manager"));
    assert_eq!(adds[1].0, adds[0].0 + 1);
    // f0 holds the spawn protection alone, from the first tick to its 3 s.
    let (f0_adds, f0_gone) = map_patches(&all, 41, 0);
    let f0: Vec<&str> = f0_adds.iter().map(|(_, path, _)| path.as_str()).collect();
    assert_eq!(f0, [PROTECTION]);
    assert_eq!(f0_gone, [f0_adds[0].0]);
    let gone_at = told.iter().find(|(_, frames)| {
        let messages: Vec<RawMessage> = frames.iter().flatten().cloned().collect();
        !map_patches(&messages, 41, 0).1.is_empty()
    });
    assert_eq!(gone_at.map(|(at, _)| *at), Some(3100));

    // The tier frames: 0x37C after the takes, {2, 1}, {4, 2}, {2, 4}; the lethal one in the
    // death's own update with f12, after its DamageReceived, SetHitInvincibility and CancelFishing.
    let updates_at = |at: u64| -> Vec<Vec<(u64, Vec<u8>)>> {
        let messages: Vec<RawMessage> = told[&at].iter().flatten().cloned().collect();
        tier_updates(&messages, 41)
    };
    let alone = |new, old| vec![vec![tiers(new, old)]];
    assert_eq!(updates_at(7000), alone(2, 1));
    assert_eq!(updates_at(8000), alone(4, 2));
    assert_eq!(updates_at(10000), alone(2, 4));
    let mut f12 = Body::new(0x02).unwrap();
    f12.set(12, Val::Int(8)).unwrap();
    assert_eq!(updates_at(11000), [vec![(0x02, f12.encode()), tiers(4, 2)]]);
    let death: Vec<RawMessage> = told[&11000].iter().flatten().cloned().collect();
    let order = names(&death);
    let lethal = order
        .iter()
        .position(|name| name == "DamageReceived")
        .unwrap();
    assert_eq!(
        order[lethal..lethal + 3],
        ["DamageReceived", "SetHitInvincibility", "CancelFishing"]
    );
    let frame_of = |at: u64| {
        told[&at]
            .iter()
            .filter(|frame| !tier_updates(frame, 41).is_empty())
            .count()
    };
    assert_eq!((frame_of(7000), frame_of(8000)), (1, 1));
    let instance = f.host.registry().instance(cave).unwrap();
    let reached: Vec<&CaveEvent> = (instance.geode().unwrap().events().iter())
        .map(|(_, event)| event)
        .filter(|event| matches!(event, CaveEvent::TierReached { .. }))
        .collect();
    let tier = |tier| CaveEvent::TierReached { tier };
    assert_eq!(reached, [&tier(2), &tier(4), &tier(4)]);
}

/// The indices of the `ResetActivationTime`s among `messages`.
fn resets(messages: &[RawMessage]) -> Vec<i64> {
    let index = |message: &RawMessage| {
        let event = wire::WorldNetEvent::from_raw(message).ok()?;
        (event.event_name == "ReceiveEffectRPC").then_some(())?;
        let params = crate::world::net_event::parse_params(&event.params.bytes).ok()?;
        match params.get(2)? {
            Param::Int(index) => Some(*index),
            _ => None,
        }
    };
    messages.iter().filter_map(index).collect()
}

/// The mining boost put on as the server's own: its row 1.0 s on in 0x0E alone, then index 136
/// every 1.0 s while the gate holds; below it no reset, the row gone when its 2 s run out.
#[test]
fn the_mining_boost_resets_while_its_gate_holds() {
    let (mut f, cave) = cave_fixture();
    let alice = f.account("Alice");
    let mut to_alice = join_in(&mut f, cave, 1, alice);
    let a = SessionId(1);
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    assert!(f.host.inbox(a).unwrap().push(AbilityInput::Mode(3), ms(0)));
    let events = put_on_player(&mut f.host.registry, a, &[SPAWNER.into()], ms(0));
    f.host.route_engine(&mut f.store, events, ms(0));
    drain(&mut to_alice);
    let boost_rows = |f: &Fixture| {
        let sheet = f.host.registry().stats(a).unwrap();
        let rows = sheet.modifiers().values();
        let rows = rows.filter(|m| m.label == "omnitoolupgrades");
        rows.map(|m| (m.stat, m.op, m.amount, m.flags))
            .collect::<Vec<_>>()
    };
    let mut seen = Vec::new();
    for at in (100..=6000).step_by(100) {
        if at == 3500 {
            let events = put_on_player(&mut f.host.registry, a, &[SINK.into()], ms(at));
            f.host.route_engine(&mut f.store, events, ms(at));
        }
        f.host.think(&mut f.store, ms(at));
        let told = drain(&mut to_alice);
        let (mods, reset) = (deltas(&told, 41, 0x0E).len(), resets(&told));
        if mods > 0 || !reset.is_empty() {
            seen.push((at, mods, reset));
        }
        if at == 1000 {
            assert_eq!(boost_rows(&f), [(14, 0, 0.5, 16)]);
        }
    }
    let (mod_on, mod_off) = (1, 1);
    assert_eq!(
        seen,
        [
            (1000, mod_on, vec![]),
            (2000, 0, vec![136]),
            (3000, 0, vec![136]),
            (5100, mod_off, vec![]),
        ]
    );
    assert!(boost_rows(&f).is_empty());
}
