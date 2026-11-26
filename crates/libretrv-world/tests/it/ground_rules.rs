//! Two rules of every world the Radiant Ruins capture showed: a player who falls out of the world
//! is put back where it last stood (`libretrv_world::void_rescue`), and the grass and dirt around
//! the players turn at their tuned rates (`libretrv_world::grow`). On the flat hub and the made-up
//! columns of `columns.rs`.

use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::PaletteEntry;
use libretrv_store::Store;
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
fn a_player_below_the_world_is_put_back_where_it_last_stood() {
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

/// The radiant grass and dirt (FACT, the install's `placeable/block/natural/` items).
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
fn covered_grass_turns_to_dirt_and_bare_dirt_to_grass_at_the_tuned_rates() {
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
