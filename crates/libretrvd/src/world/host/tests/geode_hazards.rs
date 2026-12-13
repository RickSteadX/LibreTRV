//! The Geode caves' host tests of G6 (plan §2): a blastflower's aggro, gate, fuse and blast, and a
//! wall turret's muzzle, shot and cloud. The prefabs mirror the 103-475 install's under its paths
//! (libretrv-content's gated test reads the real ones).

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::{
    Applies, AtSpawn, DamageInfo, DamageOverTime, DamageParameters, Effect, EffectBase,
    EffectDetail, Explosion, Filter, Finder, InlineEffect, ItemCatalog, MeleeShape, Prefab,
    Prefabs, Projectile, Pulse, Spawner,
};
use libretrv_world::BlockPos;
use libretrv_world::effects::EffectMap;
use libretrv_world::geode::explorer::{ExplorerEvent, take_gas};
use libretrv_world::geode::flowers::{HazardEvent, drops_in, spawn_in};
use libretrv_world::geode::ground::sites::TurretSite;
use libretrv_world::geode::turrets::{add_site, due_in};
use libretrv_world::geode::{clouds, gather::DropRequest, ncharge};

use super::*;
use crate::world::host::geode::world::ARRIVAL;

const FLOWER: &str = "npc/discovery/blastflower_purplecave";
const EXPLODE: &str = "abilities/npc/discovery/blastflower_explode";
const FUSE: &str = "abilities/npc/discovery/blastflower_kill_self";
const EXPLOSION: &str = "abilities/npc/discovery/blastflower_effect_green_explosion";
const SHOT: &str = "abilities/environment/geode_trap_aimed_bomb_projectile_green";
const CLOUD: &str = "abilities/environment/geode_trap_aimed_cloud_area_green";
const CLOUD_DAMAGE: &str = "abilities/environment/geode_trap_aimed_cloud_damage";
const ORE: &str = "item/crafting/ore_common";

fn hit(info: DamageInfo) -> DamageParameters {
    DamageParameters {
        hit: info,
        on_hit: String::new(),
        second_effect: String::new(),
    }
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

fn over_time(start: DamageInfo, tick: DamageInfo, interval: f64) -> EffectDetail {
    EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(start),
        end: hit(DamageInfo::DEFAULT),
        tick: hit(tick),
        interval,
        modifiers: Vec::new(),
        growth: 0.0,
        pvp_only: false,
    }))
}

/// The flower (aggro 14), its explode ability (a finder sphere of 4.0), its fuse (0x138: 10 s, a
/// tick of 1/6 each 0.5 s) and its explosion (0xB2: sphere 4.0 at (0, 1.3, 0), power 500, a
/// quarter); the turret's shot (0xAE group 64, its 0x146 the cloud), the cloud (0x142 6 s, its
/// 0x140 a 0.5 s pulse of radius 3.0 of the damage) and the damage (start hit flat 2, energy 6).
fn prefabs() -> Prefabs {
    let flower = Prefab {
        path: FLOWER.into(),
        kind: 88,
        components: vec![0x2E, 0x56],
        search: Some(14.0),
        team: Some(2),
        ..Prefab::default()
    };
    let finder = Finder {
        count: 1,
        source: "chunk".into(),
        shape: Some(MeleeShape::Sphere { radius: 4.0 }),
        bone: None,
        offset: [0.0; 3],
        types: vec![0, 44],
        everywhere: false,
        filter: Filter::default(),
        sort: "random".into(),
        sort_types: Vec::new(),
    };
    let explode = Prefab {
        path: EXPLODE.into(),
        kind: 54,
        components: vec![0x68, 0x62, 0x10E, 0x11E],
        brain_use: Some("finder".into()),
        gate_finder: Some(Box::new(finder)),
        ..Prefab::default()
    };
    let sixth = DamageInfo {
        health_share: 0.166_666_7,
        ..DamageInfo::DEFAULT
    };
    let fuse = effect(
        FUSE,
        0x138,
        10.0,
        over_time(DamageInfo::DEFAULT, sixth, 0.5),
    );
    let quarter = DamageInfo {
        health_share: 0.25,
        power: Some(500),
        block_damage: 130,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    };
    let explosion = Prefab {
        path: EXPLOSION.into(),
        kind: 78,
        components: vec![0x2E, 0xB2],
        explosion: Some(Box::new(Explosion {
            hit: hit(quarter),
            shape: Some(MeleeShape::Sphere { radius: 4.0 }),
            offset: [0.0, 1.3, 0.0],
            max_targets: 100,
            removes: true,
        })),
        team: Some(2),
        ..Prefab::default()
    };
    let shot = Prefab {
        path: SHOT.into(),
        kind: 78,
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(Projectile {
            life: 10.0,
            mask: 1039,
            group: 64,
            impact_at_contact: true,
            ..Projectile::default()
        })),
        spawner: Some(Box::new(Spawner {
            prefab: CLOUD.into(),
            owned: [true, true],
            ..Spawner::default()
        })),
        team: Some(2),
        ..Prefab::default()
    };
    let pulse = Pulse {
        applies: Applies {
            effect: CLOUD_DAMAGE.into(),
            by_holder: true,
            ..Applies::default()
        },
        period: 0.5,
        shape: Some(MeleeShape::Sphere { radius: 3.0 }),
        bone: String::new(),
        offset: [0.0; 3],
        at_holder: false,
        keeps_holder: false,
        delay: 0.0,
    };
    let inline = effect(
        &format!("{CLOUD}#0"),
        0x108,
        f32::MIN,
        EffectDetail::Pulse(pulse),
    );
    let cloud = Prefab {
        path: CLOUD.into(),
        kind: 78,
        components: vec![0x2E, 0x140, 0x142],
        lifetime: Some(6.0),
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: "aoeeffectspawner".into(),
                prefab: Some(Box::new(inline)),
                ..InlineEffect::default()
            }],
            effects: Vec::new(),
        }),
        team: Some(0),
        ..Prefab::default()
    };
    let start = DamageInfo {
        flat: 2,
        factor: 0.5,
        energy: 6,
        ..DamageInfo::DEFAULT
    };
    let damage = effect(
        CLOUD_DAMAGE,
        0x138,
        0.1,
        over_time(start, DamageInfo::DEFAULT, 1.0),
    );
    Prefabs::from_prefabs(vec![flower, explode, fuse, explosion, shot, cloud, damage])
}

/// A host with the hazards' content, a cave b-1 it loaded with `cells` put in it and `turret`'s
/// site added, Alice (session 1, entity 41) standing at its arrival, and her start's G.A.S.
fn cave_fixture(cells: &[([i32; 3], Cell)], turret: Option<TurretSite>) -> (Fixture, WorldId) {
    let world = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(ItemCatalog::from_items(vec![ItemDef::new(ORE)]))
        .with_prefabs(prefabs());
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(world));
    // As G1 opens a cave: the column view on.
    let cave = f.host.registry.open_cave(&mut f.store, 'b', 7).unwrap();
    assert!(clouds::put_cells(&mut f.host.registry, cave, cells).is_empty());
    if let Some(site) = turret {
        assert!(add_site(&mut f.host.registry, cave, site));
    }
    let (hub, alice) = (f.hub, f.account("Alice"));
    f.hub = cave;
    f.join(1, alice, 41);
    f.hub = hub;
    f.moved_at(1, ARRIVAL, [0.0; 3]);
    (f, cave)
}

/// What Alice is told at each tick of `ticks` (ms from `t0`).
fn run(f: &mut Fixture, t0: Instant, ticks: impl Iterator<Item = u64>) -> Vec<(u64, WorldEvent)> {
    let mut told = Vec::new();
    for at in ticks {
        let events = f.host.registry.tick(t0 + Duration::from_millis(at));
        let to_alice = events.into_iter().filter(|out| out.to == SessionId(1));
        told.extend(to_alice.map(|out| (at, out.event)));
    }
    told
}

/// Alice's G.A.S. among `told`, with when.
fn gas(told: &[(u64, WorldEvent)]) -> Vec<(u64, i64)> {
    let health = |(at, event): &(u64, WorldEvent)| match event {
        WorldEvent::Explorer(ExplorerEvent::Health {
            player: EntityId(41),
            health,
        }) => Some((*at, *health)),
        _ => None,
    };
    told.iter().filter_map(health).collect()
}

fn ore_cell() -> Cell {
    Cell {
        kind: 27,
        data: 0,
        light: 0,
    }
}

/// A purple flower 2 blocks off Alice takes her at once, lights at the gate's 0.25 s, takes 183
/// each 0.5 s to its seventh tick, its death; the tick after, its green explosion; 50 ms on, the
/// flower and the explosion go, the ore beside it takes what it has left, actor the flower, goes
/// to air in the same frame and is asked of G5 for Alice, and Alice loses a quarter of her most
/// G.A.S. The trigger's frame is the official's: UseItemInSlot (0) and the 0x16 touch.
#[test]
fn a_blastflower_lights_burns_and_its_blast_breaks_ore_and_takes_a_quarter_of_the_gas() {
    let base = ARRIVAL.map(|v| v.floor() as i32);
    let foot = [ARRIVAL[0], ARRIVAL[1], ARRIVAL[2] + 2.0];
    let ore = [base[0] + 1, base[1], base[2] + 2];
    let (mut f, cave) = cave_fixture(&[(ore, ore_cell())], None);
    let t0 = Instant::now();
    let a = SessionId(1);
    let first = take_gas(&mut f.host.registry, a, 1.0, 4, t0);
    let most = first.iter().find_map(|out| match &out.event {
        WorldEvent::Explorer(ExplorerEvent::Health { health, .. }) => Some(health + 1),
        _ => None,
    });
    let most = most.expect("Alice explores");
    let (flower, _) = spawn_in(&mut f.host.registry, cave, FLOWER, (foot, 0.0), t0);
    let flower = flower.expect("a flower");

    let told = run(&mut f, t0, (0..=4000).step_by(50));
    let targeted: Vec<(u64, Option<EntityId>)> = (told.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::MinionTargeted { minion, target } if *minion == flower => {
                Some((*at, *target))
            }
            _ => None,
        })
        .collect();
    assert_eq!(targeted, [(0, Some(EntityId(41)))]);
    let lit: Vec<(u64, &WorldEvent)> = (told.iter())
        .filter(|(_, event)| match event {
            WorldEvent::Hazard(HazardEvent::Lit { flower: lit, .. }) => *lit == flower,
            WorldEvent::EffectAdded { holder, map, .. } => {
                *holder == flower && *map == EffectMap::F1
            }
            _ => false,
        })
        .map(|(at, event)| (*at, event))
        .collect();
    assert_eq!(lit.len(), 2, "{lit:?}");
    assert_eq!((lit[0].0, lit[1].0), (250, 250));
    let WorldEvent::EffectAdded { prefab, .. } = lit[1].1 else {
        panic!("{lit:?}");
    };
    assert_eq!(prefab, FUSE);
    let ticks: Vec<(u64, f64, f64, bool)> = (told.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::MobHit {
                mob,
                amount,
                health_after,
                died,
                ..
            } if *mob == flower => Some((*at, *amount, *health_after, *died)),
            _ => None,
        })
        .collect();
    let expected: Vec<(u64, f64, f64, bool)> = [917.0, 734.0, 551.0, 368.0, 185.0, 2.0, 0.0]
        .into_iter()
        .enumerate()
        .map(|(n, health)| (750 + 500 * n as u64, 183.0, health, n == 6))
        .collect();
    assert_eq!(ticks, expected);

    let at_of = |wanted: &dyn Fn(&WorldEvent) -> bool| -> Vec<u64> {
        (told.iter())
            .filter(|(_, event)| wanted(event))
            .map(|(at, _)| *at)
            .collect()
    };
    let born = at_of(&|event| {
        matches!(event, WorldEvent::AbilityEntitySpawned(view)
            if view.prefab == EXPLOSION)
    });
    assert_eq!(born, [3800]);
    let gone = at_of(&|event| matches!(event, WorldEvent::AbilityEntityGone { .. }));
    let removed =
        at_of(&|event| matches!(event, WorldEvent::MobRemoved { mob, .. } if *mob == flower));
    assert_eq!((gone, removed), (vec![3850], vec![3850]));
    let pos = BlockPos::new(ore[0], ore[1], ore[2]);
    let damaged = at_of(&|event| {
        matches!(event, WorldEvent::BlockDamaged { pos: at, amount: 35, power: 500, hitter }
            if *at == pos && *hitter == flower)
    });
    let aired = at_of(&|event| {
        matches!(event, WorldEvent::BlocksChanged(changes)
            if changes.iter().any(|change| change.pos == pos && change.block.is_air()))
    });
    assert_eq!((damaged, aired), (vec![3850], vec![3850]));
    let middle = ore.map(|v| v as f32 + 0.5);
    let drop = DropRequest {
        at: middle,
        item: ORE.into(),
        count: 1,
        by: Some(a),
    };
    assert_eq!(drops_in(&f.host.registry, cave), [drop]);
    assert_eq!(gas(&told), [(3850, most - 1 - most / 4)]);

    // The trigger on the wire: [SetRotationLocal], UseItemInSlot (0), its 0x16 in an update.
    let frames = f.host.encode(
        &WorldEvent::Hazard(HazardEvent::Lit { flower, yaw: None }),
        a,
        &Default::default(),
        None,
    );
    let [(frame, Via::World(Delivery::Reliable))] = &frames[..] else {
        panic!("{frames:?}");
    };
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(names(frame), ["UseItemInSlot", update.as_str()]);
    assert_eq!(update_components(&frame[1])[0].0, 0x16);
}

/// A green wall turret 5 blocks off Alice, facing her, is armed when its column enters her view,
/// its first look its slot (4 s) in the cave's next 15 s period; that look finds an ore in its
/// muzzle, which takes what it has left from power 500, actor 0, and goes to air in the same
/// frame, no shot; the next, 15 s on, shoots at 7 from 0.6 out of its face. The shot's cloud
/// takes Alice's 2 G.A.S. and 6 N-Charge at its birth and each 0.527 s after, the damage effect
/// shown 0.2 s each time.
#[test]
fn a_wall_turret_clears_its_muzzle_then_shoots_and_its_cloud_takes_gas_and_ncharge() {
    let base = ARRIVAL.map(|v| v.floor() as i32);
    let cell = [base[0], base[1], base[2] + 5];
    let muzzle = [cell[0], cell[1], cell[2] - 1];
    let turret = Cell {
        kind: 155,
        data: 6 | 2 << 27,
        light: 0,
    };
    let site = TurretSite { cell, facing: 2 };
    let (mut f, cave) = cave_fixture(&[(cell, turret), (muzzle, ore_cell())], Some(site));
    let created = f
        .host
        .registry()
        .instance(cave)
        .unwrap()
        .geode()
        .unwrap()
        .created;
    let t0 = Instant::now();
    let full = ncharge::current(f.host.registry().instance(cave).unwrap(), SessionId(1));
    run(&mut f, t0, [0].into_iter());
    let due = due_in(&f.host.registry, cave, cell).expect("armed");
    let clock = due.duration_since(created).as_millis();
    assert_eq!(clock % 15_000, 4_000, "{clock}");
    // The first 20 ms tick at or after the due instant: the slot is timed on the cave's clock, so
    // the due time from t0 has a fraction of a millisecond.
    let first = due.duration_since(t0).as_nanos() as u64;
    let looked = first.div_ceil(20_000_000) * 20;

    let told = run(&mut f, t0, (20..=looked + 35_000).step_by(20));
    let pos = BlockPos::new(muzzle[0], muzzle[1], muzzle[2]);
    let cleared: Vec<(u64, u32, EntityId)> = (told.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::BlockDamaged {
                pos: hit,
                amount,
                power: 500,
                hitter,
            } if *hit == pos => Some((*at, *amount, *hitter)),
            _ => None,
        })
        .collect();
    assert_eq!(cleared, [(looked, 35, EntityId(0))]);
    let shots: Vec<(u64, [f32; 3], [f32; 3])> = (told.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::AbilityEntitySpawned(view) if view.prefab == SHOT => {
                Some((*at, view.position, view.velocity?))
            }
            _ => None,
        })
        .collect();
    let [(shot_at, from, velocity), (again, ..)] = shots[..] else {
        panic!("two shots: {shots:?}");
    };
    assert_eq!(again - shot_at, 15_000);
    assert!(
        shot_at >= looked + 15_000 && shot_at < looked + 15_040,
        "{shot_at}"
    );
    let centre = cell.map(|v| v as f32 + 0.5);
    assert_eq!(from, [centre[0], centre[1], centre[2] - 0.6]);
    let speed = velocity.iter().map(|v| v * v).sum::<f32>().sqrt();
    assert!(
        (speed - 7.0).abs() < 1e-3 && velocity[2] < 0.0,
        "{velocity:?}"
    );

    let clouds: Vec<u64> = (told.iter())
        .filter(|(_, event)| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.prefab == CLOUD))
        .map(|(at, _)| *at)
        .collect();
    let [born, ..] = clouds[..] else {
        panic!("no cloud: {clouds:?}");
    };
    assert!(born > shot_at && born < shot_at + 1_000, "{clouds:?}");
    let pulses: Vec<(u64, i64)> = gas(&told)
        .into_iter()
        .filter(|(at, _)| *at >= born)
        .collect();
    assert!(pulses.len() >= 3, "{pulses:?}");
    let steps: Vec<i64> = pulses.windows(2).map(|w| w[0].1 - w[1].1).collect();
    assert!(steps.iter().take(3).all(|step| *step == 2), "{pulses:?}");
    let gaps: Vec<u64> = pulses.windows(2).map(|w| w[1].0 - w[0].0).collect();
    assert!(
        gaps.iter().take(3).all(|gap| (520..=540).contains(gap)),
        "{gaps:?}"
    );
    let ncharge: Vec<(u64, i32)> = (told.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::NChargeSet { ncharge, .. } if *at >= born => Some((*at, *ncharge)),
            _ => None,
        })
        .collect();
    assert!(ncharge.len() >= 3, "{ncharge:?}");
    assert_eq!(
        ncharge[0],
        (pulses[0].0, full.trunc() as i32 - 6),
        "{ncharge:?}"
    );
    let shown: Vec<(u64, bool)> = (told.iter())
        .filter_map(|(at, event)| match event {
            WorldEvent::EffectAdded {
                holder: EntityId(41),
                prefab,
                ..
            } if prefab == CLOUD_DAMAGE => Some((*at, true)),
            WorldEvent::EffectRemoved {
                holder: EntityId(41),
                map: EffectMap::F0,
                ..
            } if *at >= born => Some((*at, false)),
            _ => None,
        })
        .collect();
    assert_eq!(shown[0], (pulses[0].0, true));
    assert!(!shown[1].1, "{shown:?}");
    assert!(
        (200..=220).contains(&(shown[1].0 - shown[0].0)),
        "{shown:?}"
    );
}
