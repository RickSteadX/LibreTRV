//! Two rules of every world the Radiant Ruins capture showed. A player who falls out of the world
//! is put back where it last stood (`libretrv_world::void_rescue`). The grass and dirt around the
//! players turn at their tuned rates (`libretrv_world::grow`).

use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::PaletteEntry;
use libretrv_store::{Store, WorldId};
use libretrv_world::void_rescue::VoidRescue;
use libretrv_world::{
    BlockCatalog, BlockPos, ClassCatalog, Position, Rotation, SessionId, WorldContent, WorldEvent,
};

use crate::columns::terrain_with;
use crate::common::*;

/// Player `session` reported at `at`: what it is told.
fn report(t: &mut Harness, session: u64, [x, y, z]: [f32; 3]) -> Vec<WorldEvent> {
    let at = Position::new(x, y, z);
    let told = t
        .registry
        .move_player(SessionId(session), at, Rotation::default(), [0.0; 3])
        .unwrap();
    to(&told, session)
}

/// Where the rescues among `told` put the player.
fn rescues(told: &[WorldEvent]) -> Vec<[f32; 3]> {
    told.iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerTaken { spawn, .. } => Some(spawn.to_array()),
            _ => None,
        })
        .collect()
}

#[test]
fn player_below_world_is_restored() {
    let mut t = Harness::new();
    let alice = t.account("alice");
    t.join(1, alice);
    let t0 = Instant::now();
    t.registry.tick(t0);
    // She stands on the ground, then jumps off: a whole height in the air is no standing.
    let stood = [50.5, (SURFACE + 1) as f32, 10.5];
    report(&mut t, 1, stood);
    report(&mut t, 1, [80.5, 40.0, 10.5]);
    // Below y 0 she is put back where she stood, the move dropped.
    let told = report(&mut t, 1, [90.5, -3.0, 10.5]);
    assert_eq!(rescues(&told), [stood]);
    assert_eq!(
        t.hub().player(SessionId(1)).unwrap().position.to_array(),
        stood
    );
    // While her client takes it, another report below is a move as any other ...
    assert!(rescues(&report(&mut t, 1, [90.5, -5.0, 10.5])).is_empty());
    // ... and once the wait is over she is put back again.
    t.registry.tick(t0 + tuning().void.again_after);
    assert_eq!(rescues(&report(&mut t, 1, [90.5, -8.0, 10.5])), [stood]);
    // Switched off, she falls on.
    t.registry.set_void_rescue(VoidRescue::Off);
    t.registry.tick(t0 + tuning().void.again_after * 3);
    assert!(rescues(&report(&mut t, 1, [90.5, -9.0, 10.5])).is_empty());
}

/// A Cursed Skylands world of level 8.
fn skylands() -> (Harness, WorldId) {
    use libretrv_world::worlds::adventure2::{SKYLANDS, WorldKey};
    use libretrv_world::worlds::{TierWorld, ZoneLevel};
    use libretrv_world::{AdventureGround, ColumnSet, ColumnTerrain, WorldFactory, WorldSpec};
    let key = WorldKey::of(SKYLANDS).unwrap();
    let made = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), 7);
    let content = content();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.tier.is_some() {
            let ground = AdventureGround::new(made, crate::worlds::template())?;
            let spawn = ground.spawn_column();
            let origin = libretrv_world::column_origin(spawn[0], spawn[1]);
            let set = ColumnSet::adventure(ground, [origin])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
        }
        Ok(setup)
    });
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let world = (t.registry)
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    (t, world)
}

/// As captured, in the Cursed Skylands a fall is never rescued. A move reported below its kill
/// plane at `y` -50 dies at once. Its hit is an effect's named by no one with the cause 4, and
/// its dying effects face nowhere. The player comes back at its own arrival + 0.1.
#[test]
fn skylands_kill_plane_respawns() {
    use libretrv_world::{HitForm, HitKind, PlayerSeed};
    let (mut t, world) = skylands();
    let t0 = Instant::now();
    t.registry.tick(t0);
    let seed = PlayerSeed::new(t.account("faller"));
    (t.registry.join(&mut t.store, world, SessionId(1), seed)).unwrap();
    let arrived = t.instance(world).player(SessionId(1)).unwrap().position;
    let own = Position::new(arrived.x, arrived.y + 0.1, arrived.z);
    assert_eq!(t.instance(world).arrival_of(SessionId(1)), Some(own));
    let [x, z] = [arrived.x, arrived.z];
    // Nothing at y -20 nor at -50 (none for 45 s under y 0).
    for y in [-20.0, -50.0] {
        let told = report(&mut t, 1, [x, y, z]);
        assert!(rescues(&told).is_empty(), "{y}");
        assert!(
            !told
                .iter()
                .any(|e| matches!(e, WorldEvent::PlayerHurt { .. })),
            "{y}"
        );
    }
    let told = report(&mut t, 1, [x, -51.02, z]);
    let entity = t.instance(world).player(SessionId(1)).unwrap().entity;
    let hurt = told.iter().find_map(|event| match event {
        WorldEvent::PlayerHurt {
            victim,
            kind,
            health_after,
            form,
            ..
        } if *victim == entity => Some((*kind, *health_after, *form)),
        _ => None,
    });
    let form = HitForm::Effect {
        names_holder: false,
        flags: 4,
    };
    assert_eq!(hurt, Some((HitKind::Trap, 0.0, form)));
    let died = told.iter().find_map(|event| match event {
        WorldEvent::PlayerDied {
            victim,
            away,
            tombstone,
            ..
        } if *victim == entity => Some((*away, tombstone.is_some())),
        _ => None,
    });
    assert_eq!(died, Some(([0.0; 3], true)));
    // A late report of the fall does not kill again.
    assert!(
        report(&mut t, 1, [x, -60.0, z])
            .iter()
            .all(|e| !matches!(e, WorldEvent::PlayerHurt { .. }))
    );
    let mut now = t0;
    let mut back = None;
    for _ in 0..60 {
        now += Duration::from_millis(500);
        let mut events = t.registry.tick(now);
        events.extend(t.registry.respawn(SessionId(1), now).unwrap_or_default());
        for outgoing in events {
            if let WorldEvent::PlayerRespawned {
                entity: at, spawn, ..
            } = outgoing.event
            {
                back = back.or((at == entity).then_some(spawn));
            }
        }
    }
    assert_eq!(back, Some(own));
}

/// A mob that falls off the Cursed Skylands' islands dies at the bottom, the kill of the player it
/// was after.
#[test]
fn skylands_fall_kills_a_mob() {
    use libretrv_world::{EntityId, HitKind, PlayerSeed};
    let (mut t, world) = skylands();
    let mut now = Instant::now();
    t.registry.tick(now);
    let seed = PlayerSeed::new(t.account("lurer"));
    (t.registry.join(&mut t.store, world, SessionId(1), seed)).unwrap();
    // Off the islands, with nothing under her or around her.
    let ground = t.instance(world).adventure_ground().unwrap();
    let [sx, sz] = ground.spawn_column();
    let bare = |x: i32| {
        let mut around = (-12..=12).flat_map(|dx| (-12..=12).map(move |dz| (x + dx, sz + dz)));
        around.all(|(x, z)| ground.height(x, z) < 0)
    };
    let x = (sx..sx + 4_000).step_by(8).find(|&x| bare(x)).unwrap();
    report(&mut t, 1, [x as f32, 100.0, sz as f32]);
    let born = (t.registry)
        .spawn_mobs(SessionId(1), mob("fae", 1_100.0), 1, now)
        .unwrap();
    let mob = to(&born.events, 1).iter().find_map(|event| match event {
        WorldEvent::MobSpawned(shown) => Some(shown.entity),
        _ => None,
    });
    let mut told = Vec::new();
    for _ in 0..400 {
        now += Duration::from_millis(40);
        told.extend(to(&t.registry.tick(now), 1));
    }
    let deaths: Vec<_> = (told.iter())
        .filter_map(|event| match event {
            WorldEvent::MobHit {
                mob,
                attacker,
                kind,
                died: true,
                ..
            } => Some((*mob, *attacker, *kind)),
            _ => None,
        })
        .collect();
    assert_eq!(deaths, [(mob.unwrap(), EntityId(0), HitKind::Trap)]);
    let paid = |event: &WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    assert!(told.iter().any(paid), "her kill");
}

/// The radiant grass and dirt (the install's `placeable/block/natural/` items).
const GRASS: (u16, u32) = (2, 9);
const DIRT: (u16, u32) = (1, 8);

/// The fixture content with the radiant grass and dirt in its palette.
fn turf_content() -> std::sync::Arc<WorldContent> {
    let mut palette = palette();
    for (index, (path, (kind, value))) in [
        ("placeable/block/natural/radiantgrass", GRASS),
        ("placeable/block/natural/radiantdirt", DIRT),
    ]
    .into_iter()
    .enumerate()
    {
        palette.entries.push(PaletteEntry {
            index: 8 + index as u32,
            path: path.into(),
            block_type: None,
            flags: None,
            value: None,
            // Zigzag varints, as the palette stores them.
            raw: [
                Some(u64::from(kind) * 2),
                Some(0),
                Some(u64::from(value) * 2),
            ],
        });
    }
    let blocks = BlockCatalog::from_palette(&palette).unwrap();
    let classes = ClassCatalog::from_classes(&class_table()).unwrap();
    std::sync::Arc::new(WorldContent::new(blocks, classes))
}

#[test]
fn grass_dirt_swap_by_cover() {
    // On the made-up stone (up to y 20) of the four entry columns: in each column's western half
    // three layers of grass, the lower two covered; in its eastern half a layer of dirt under air.
    let cell = |(kind, data)| Cell {
        kind,
        data,
        light: 0,
    };
    let mut extra = Vec::new();
    for z in 0..16 {
        for x in 0..8 {
            for y in 21..=23 {
                extra.push(([x, y, z], cell(GRASS)));
            }
            extra.push(([x + 8, 21, z], cell(DIRT)));
        }
    }
    let content = turf_content();
    let factory = hub_on(&content.blocks, terrain_with(&extra));
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let alice = t.account("alice");
    t.join(1, alice);
    report(&mut t, 1, [48.5, 24.0, 48.5]);
    // Three minutes of ticks.
    let minutes = 3.0;
    let mut now = Instant::now();
    let end = now + Duration::from_secs_f64(minutes * 60.0);
    let mut told = 0;
    while now < end {
        now += Duration::from_millis(50);
        for event in to(&t.registry.tick(now), 1) {
            if let WorldEvent::BlocksChanged(changes) = event {
                told += changes.len();
            }
        }
    }
    let shown = |pos: BlockPos| {
        let Cell { kind, data, .. } = t.hub().cell_at(pos, false).unwrap();
        (kind, data & 0x00FF_FFFF)
    };
    // The cells of the half `east` of each column at the heights `ys` that show `want`.
    let count = |east: bool, ys: std::ops::RangeInclusive<i32>, want: (u16, u32)| {
        let mut n = 0;
        for x in (32..64).filter(|x| (x % 16 >= 8) == east) {
            for z in 32..64 {
                for y in ys.clone() {
                    n += usize::from(shown(BlockPos::new(x, y, z)) == want);
                }
            }
        }
        n
    };
    let (to_dirt, to_grass) = (count(false, 21..=22, DIRT), count(true, 21..=21, GRASS));
    // Each cell's chance over the time, of the 1,024 covered grass cells and the 512 bare dirt
    // ones.
    let tuned = tuning().turf;
    let expected = |cells: f64, rate: f64| cells * (1.0 - (-rate * minutes).exp());
    let want_dirt = expected(1024.0, tuned.to_dirt);
    let want_grass = expected(512.0, tuned.to_grass);
    for (got, want) in [(to_dirt, want_dirt), (to_grass, want_grass)] {
        let got = got as f64;
        assert!(
            (got - want).abs() <= want * 0.25,
            "{got} turned, {want:.0} expected"
        );
    }
    // The top grass, under air, stays; every turn was told, and kept as the world's edits (the
    // flat ground beyond the columns, their layers again, turns too).
    assert_eq!(count(false, 23..=23, GRASS), 512);
    assert!(told > to_dirt + to_grass);
    assert_eq!(t.hub().edit_count(), told);
}
