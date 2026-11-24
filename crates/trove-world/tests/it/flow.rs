//! Liquid flow (fishing and liquid flow steps FI1 and FI2a): water let in by a broken bank falls,
//! then runs sideways down to level 1, and drains when the bank is mended; a breached lake keeps to
//! the flow's budget; a sponge takes a flowed cell, and its source; a cornerstone picked up takes
//! its lot's. On the made-up hub columns of [`crate::columns`], stone up to y 20, but the last
//! test's, on the plotted flat ground.

use std::sync::Arc;
use std::time::Instant;

use trove_content::kiwi::Cell;
use trove_content::tables::PaletteEntry;
use trove_store::{Store, WorldKind};
use trove_world::abilities::AbilityInput;
use trove_world::ability_entities::ShotHit;
use trove_world::data::Data;
use trove_world::flow::FlowCounts;
use trove_world::mobs::TICK;
use trove_world::{
    Block, BlockCatalog, BlockId, BlockPos, ClassCatalog, ContainerKind, Position, Rotation,
    SessionId, WorldContent, WorldEvent, WorldFactory, WorldSpec,
};

use crate::columns::{cell_in, decoded, terrain};
use crate::common::*;
use crate::sponges::{SPONGE, WATER_ITEM, sponge_content};

/// The made-up palette's water: kind 19, value 0, as the install's `gameplay/water`.
const WATER: Block = Block::Palette(BlockId(8));

/// A harness whose hub stands on the made-up columns, its liquids.yaml `liquids` when given,
/// Alice in it.
fn harness(liquids: Option<&str>) -> Harness {
    harness_of(water_content(liquids))
}

/// The made-up palette with water, its liquids.yaml `liquids` when given.
fn water_content(liquids: Option<&str>) -> Arc<WorldContent> {
    let mut palette = palette();
    palette.entries.push(PaletteEntry {
        index: 8,
        path: "placeable/block/gameplay/water".into(),
        block_type: None,
        flags: None,
        value: None,
        raw: [Some(38), Some(0), Some(0)],
    });
    let blocks = BlockCatalog::from_palette(&palette).unwrap();
    let classes = ClassCatalog::from_classes(&class_table()).unwrap();
    let mut content = WorldContent::new(blocks, classes);
    if let Some(text) = liquids {
        content.data = Arc::new(Data::clone(Data::builtin()).with_liquids(text).unwrap());
    }
    Arc::new(content)
}

/// A harness of `content` whose hub stands on the made-up columns, Alice in it.
fn harness_of(content: Arc<WorldContent>) -> Harness {
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Hub {
            setup.generator = Box::new(terrain());
        }
        Ok(setup)
    });
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    t
}

/// One tick of the world a tick after `now`: the cells it told Alice changed, and its flow's
/// counts.
fn tick(t: &mut Harness, now: &mut Instant) -> (usize, FlowCounts) {
    *now += TICK;
    let told = to(&t.registry.tick(*now), 1);
    let changed = told.iter().map(|event| match event {
        WorldEvent::BlocksChanged(changes) => changes.len(),
        _ => 0,
    });
    (changed.sum(), t.hub().flow_counts())
}

/// The cell shown at `pos`, as its kind and data word.
fn shown(t: &Harness, pos: BlockPos) -> (u16, u32) {
    let Cell { kind, data, .. } = t.hub().cell_at(pos, false).unwrap();
    (kind, data)
}

#[test]
fn a_broken_bank_lets_the_water_in_down_then_sideways_to_level_one_and_back() {
    let mut t = harness(None);
    let at = |x, y| BlockPos::new(x, y, 40);
    // A water block on the ground, walled round; past the wall a drop two deep onto the floor of
    // a trench ten long under the ground's top.
    let (water, wall) = (at(34, 21), at(35, 21));
    let walls = [
        at(33, 21),
        BlockPos::new(34, 21, 39),
        BlockPos::new(34, 21, 41),
        wall,
    ];
    for pos in walls {
        t.edit(1, pos, RED).unwrap();
    }
    t.edit(1, water, WATER).unwrap();
    let drop = [at(35, 20), at(35, 19)];
    let trench: Vec<BlockPos> = (36..46).map(|x| at(x, 19)).collect();
    for &pos in drop.iter().chain(&trench) {
        t.edit(1, pos, Block::Air).unwrap();
    }
    let mut now = Instant::now();
    for _ in 0..20 {
        tick(&mut t, &mut now);
    }
    assert_eq!(t.hub().flow_counts().layer, 0, "still water stands still");

    t.edit(1, wall, Block::Air).unwrap();
    let mut told = Vec::new();
    while told.len() < 200 && (told.is_empty() || t.hub().flow_counts().queued > 0) {
        told.push(tick(&mut t, &mut now).0);
    }
    assert!(told.iter().all(|&cells| cells <= 64), "{told:?}");
    assert_eq!(shown(&t, wall), (65, 8), "beside still water");
    assert_eq!(drop.map(|pos| shown(&t, pos)), [(65, 0x18); 2], "falling");
    let levels: Vec<(u16, u32)> = (1..=7).rev().map(|level| (65, level)).collect();
    let run: Vec<(u16, u32)> = trench[..7].iter().map(|&pos| shown(&t, pos)).collect();
    assert_eq!(run, levels, "7 down to 1 from the landing");
    assert_eq!(shown(&t, trench[7]).0, 0, "the next cell stays air");
    assert_eq!(shown(&t, at(36, 21)).0, 0, "nothing beside the fall");
    let sent = t.hub().column([32, 32], false).unwrap().unwrap();
    let column = decoded(&sent.column);
    for &pos in [wall].iter().chain(&drop).chain(&trench[..7]) {
        let cell = t.hub().cell_at(pos, false);
        assert_eq!(
            cell_in(&column, [32, 32], pos.to_array()),
            cell,
            "{pos} to a late joiner"
        );
    }

    // Mended: a 1-wide trench has no two still sides to hold any of it.
    t.edit(1, wall, RED).unwrap();
    let mut ticks = 0;
    while t.hub().flow_counts().layer > 0 && ticks < 200 {
        tick(&mut t, &mut now);
        ticks += 1;
    }
    let flowed = drop.iter().chain(&trench).map(|&pos| shown(&t, pos).0);
    assert!(flowed.into_iter().all(|kind| kind == 0));
    // The wake's tick and a step, then a step for each level at most.
    assert!(ticks <= 1 + 4 + 8 * 4, "drained in {ticks} ticks");
}

/// The flow's budget for [`a_breached_lake_keeps_to_its_flow_budget`], small enough to reach, with
/// the built-in water row.
const SMALL_BUDGET: &str = "
liquids:
  water: {still: 19, flowing: 65, sources: [66], reach: 8, step_ms: [160, 160], levels: true, falls: true, src: the test's}
budget: {evals_per_tick: 16, writes_per_tick: 4, queue_most: 64, cells_most: 40, layer_most: 65536, src: the test's}
";

#[test]
fn a_breached_lake_keeps_to_its_flow_budget() {
    let mut t = harness(Some(SMALL_BUDGET));
    let on_ground = |x, z| BlockPos::new(x, 21, z);
    // A lake of still water on the ground, its x and z from `low` to `high`, walled round.
    let lake = |t: &mut Harness, low: [i32; 2], high: [i32; 2]| -> Vec<BlockPos> {
        let (xs, zs) = (low[0] - 1..=high[0] + 1, low[1] - 1..=high[1] + 1);
        let cells = xs.flat_map(|x| zs.clone().map(move |z| (x, z)));
        let (mut water, mut walls) = (Vec::new(), Vec::new());
        for (x, z) in cells {
            let inside = (low[0]..=high[0]).contains(&x) && (low[1]..=high[1]).contains(&z);
            if inside { &mut water } else { &mut walls }.push(on_ground(x, z));
        }
        for &pos in &walls {
            t.edit(1, pos, RED).unwrap();
        }
        for &pos in &water {
            t.edit(1, pos, WATER).unwrap();
        }
        water
    };
    let mut now = Instant::now();
    let far = lake(&mut t, [34, 56], [35, 57]);
    while tick(&mut t, &mut now).1.queued > 0 {}
    lake(&mut t, [50, 50], [52, 53]);
    while tick(&mut t, &mut now).1.queued > 0 {}
    let counts = t.hub().flow_counts();
    assert_eq!(
        (counts.layer, counts.dropped),
        (0, 0),
        "the lakes stand still"
    );
    // Breached on two sides, two disturbances, whose floods fill the queue.
    t.edit(1, on_ground(53, 51), Block::Air).unwrap();
    t.edit(1, on_ground(49, 52), Block::Air).unwrap();

    let (far_breach, beyond) = (on_ground(36, 56), on_ground(37, 56));
    let mut dropped = None;
    let (mut writes, mut evaluated) = (Vec::new(), Vec::new());
    for _ in 0..200 {
        let (cells, counts) = tick(&mut t, &mut now);
        writes.push(cells);
        evaluated.push(counts.evaluated);
        if dropped.is_none() && counts.queued >= 64 {
            t.edit(1, far_breach, Block::Air).unwrap();
            dropped = Some(t.hub().flow_counts().dropped);
        }
    }
    assert_eq!(writes.iter().max(), Some(&4), "{writes:?}");
    assert_eq!(evaluated.iter().max(), Some(&16), "{evaluated:?}");
    let counts = t.hub().flow_counts();
    assert_eq!(
        (counts.laid_most, counts.layer),
        (40, 80),
        "each breach's flood stops at 40"
    );
    assert_eq!(
        dropped,
        Some(7),
        "the far breach and its six neighbours, at a queue of 64"
    );
    assert_eq!([far_breach, beyond].map(|pos| shown(&t, pos).0), [0, 0]);
    assert!(
        far.iter().all(|&pos| shown(&t, pos) == (19, 0)),
        "the far lake stands"
    );
}

/// Alice throws a sponge straight down from over the cell at `pos`, at `now`, then the world ticks
/// to the throw's pop; the cells it told her changed.
fn sponge_at(t: &mut Harness, pos: BlockPos, counter: i64, now: &mut Instant) -> usize {
    // Her throw leaves the default bone 0.75 ahead along her yaw (crate::sponges).
    let feet = Position::new(pos.x as f32 + 0.5, (pos.y + 1) as f32, pos.z as f32 - 0.25);
    let alice = SessionId(1);
    t.registry
        .move_player_at(alice, feet, Rotation::default(), [0.0; 3], *now)
        .unwrap();
    let (item, path, hit) = (9_000, SPONGE.to_owned(), ShotHit::Full);
    let begin = AbilityInput::Begin {
        item,
        counter,
        path,
        hit,
    };
    let (direction, container) = ([0.0, -1.0, 0.0], 0);
    let thrown = AbilityInput::Throw {
        item,
        counter,
        direction,
        container,
    };
    t.registry.ability_input(alice, begin, *now);
    t.registry.ability_input(alice, thrown, *now);
    (0..3).map(|_| tick(t, now).0).sum()
}

/// The water blocks in Alice's build bag.
fn water_held(t: &Harness) -> u32 {
    let held = t.registry.inventory(SessionId(1)).unwrap();
    let water = held
        .items()
        .filter(|(bag, _, slot)| *bag == ContainerKind::Build && slot.item.prefab == WATER_ITEM);
    water.map(|(.., slot)| slot.count).sum()
}

#[test]
fn a_sponge_takes_flowed_water_and_the_sheet_recedes() {
    let mut t = harness_of(sponge_content());
    let mut now = Instant::now();
    let at = |x, z| BlockPos::new(x, 21, z);
    // A placed water block on the ground at the head of a channel one wide, walled on both sides.
    let (source, channel): (BlockPos, Vec<BlockPos>) =
        (at(34, 40), (35..47).map(|x| at(x, 40)).collect());
    let walls = (33..47)
        .flat_map(|x| [at(x, 39), at(x, 41)])
        .chain([at(33, 40)]);
    for pos in walls {
        t.edit(1, pos, RED).unwrap();
    }
    t.edit(1, source, WATER).unwrap();
    while tick(&mut t, &mut now).1.queued > 0 {}
    let levels = |t: &Harness| -> Vec<u32> {
        let cell = |pos| match shown(t, pos) {
            (65, level) => level,
            (0, _) => 0,
            other => panic!("{other:?} in the channel"),
        };
        channel.iter().map(|&pos| cell(pos)).collect()
    };
    let sheet = vec![8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 0, 0];
    assert_eq!(levels(&t), sheet, "8 down to 1 from the placed water");
    let flowed = t.hub().flow_counts().layer;
    assert_eq!(flowed, 8);

    // A flowed cell taken: its entry goes and Alice gets its water. Fed from its level-7 side, the
    // hole fills again (no cell remembers it was taken), and the sheet past it stands as it was.
    assert!(
        sponge_at(&mut t, channel[2], 1, &mut now) > 0,
        "the take told"
    );
    assert_eq!(water_held(&t), 1, "one gameplay/water for the flowed cell");
    while tick(&mut t, &mut now).1.queued > 0 {}
    assert_eq!(levels(&t), sheet, "the hole refilled from its feeding side");
    assert_eq!(t.hub().flow_counts().layer, flowed);

    // The source taken: nothing feeds the sheet, which recedes to the last cell.
    sponge_at(&mut t, source, 2, &mut now);
    assert_eq!(water_held(&t), 2, "one gameplay/water for the placed one");
    assert_eq!(shown(&t, source).0, 0);
    let mut ticks = 0;
    while t.hub().flow_counts().queued > 0 && ticks < 400 {
        tick(&mut t, &mut now);
        ticks += 1;
    }
    assert_eq!(levels(&t), vec![0; 12], "drained in {ticks} ticks");
    assert_eq!(shown(&t, source).0, 0);
    assert_eq!(t.hub().flow_counts().layer, 0);
}

/// A cornerstone picked up takes the water its lot flowed with it, the still cells held up by
/// each other too, and its batch shows them gone.
#[test]
fn a_cornerstone_picked_up_takes_its_lots_flowed_water() {
    let content = water_content(None);
    let factory = Box::new(plotted_worlds(&content.blocks));
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    t.place(1, EAST).unwrap();
    let at = |x, z| BlockPos::new(x, SURFACE + 1, z);
    // Two water blocks corner to corner: the two cells beside both are still between them.
    t.edit(1, at(60, 60), WATER).unwrap();
    t.edit(1, at(61, 61), WATER).unwrap();
    let mut now = Instant::now();
    for _ in 0..400 {
        if tick(&mut t, &mut now).1.queued == 0 {
            break;
        }
    }
    let held = [at(61, 60), at(60, 61)];
    assert_eq!(held.map(|pos| shown(&t, pos)), [(19, 0); 2]);
    assert!(t.hub().flow_counts().layer > 2);

    let removal = t
        .registry
        .remove_cornerstone(&mut t.store, SessionId(1))
        .unwrap();
    assert_eq!(t.hub().flow_counts().layer, 0);
    let told = removal.events.iter().filter_map(|out| match &out.event {
        WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| c.pos)),
        _ => None,
    });
    let told: Vec<BlockPos> = told.flatten().collect();
    assert!(held.iter().all(|pos| told.contains(pos)), "{told:?}");
    for _ in 0..40 {
        tick(&mut t, &mut now);
    }
    assert_eq!(
        held.map(|pos| shown(&t, pos).0),
        [0; 2],
        "nothing floats in the plot"
    );
}
