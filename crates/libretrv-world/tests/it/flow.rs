//! Liquid flow: water let in by a broken bank falls, then runs sideways down to level 1, and
//! drains when the bank is mended; water and lava step at the aw capture's times; a flow runs
//! over a plant and leaves it when it recedes; a pressed source turns off and on; a flow runs to
//! rest at once; a lava sheet seeks the nearest drop; a breached lake keeps to the flow's budget;
//! a sponge takes a flowed cell, and its source; a cornerstone picked up takes its lot's. On the
//! made-up hub columns of [`crate::columns`], stone up to y 20, except the last test on plotted
//! flat ground.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::PaletteEntry;
use libretrv_store::Store;
use libretrv_world::abilities::AbilityInput;
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::data::Data;
use libretrv_world::flow::FlowCounts;
use libretrv_world::mobs::TICK;
use libretrv_world::{
    Block, BlockCatalog, BlockId, BlockPos, ClassCatalog, ContainerKind, Position, Rotation,
    SessionId, WorldContent, WorldEvent,
};

use crate::columns::{cell_in, decoded, terrain, terrain_with};
use crate::common::*;
use crate::sponges::{SPONGE, WATER_ITEM, sponge_content};

/// The made-up palette's water: kind 19, value 0, as the install's `gameplay/water`.
const WATER: Block = Block::Palette(BlockId(8));

/// The made-up palette's water source: kind 66, value 0, as the install's `source/water`.
const SOURCE: Block = Block::Palette(BlockId(9));

/// The made-up palette's lava: kind 67, value 0.
const LAVA: Block = Block::Palette(BlockId(10));

/// A harness whose hub stands on the made-up columns, its liquids.yaml `liquids` when given,
/// Alice in it.
fn harness(liquids: Option<&str>) -> Harness {
    harness_of(water_content(liquids))
}

/// The made-up palette with water, a water source and lava, its liquids.yaml `liquids` when given.
fn water_content(liquids: Option<&str>) -> Arc<WorldContent> {
    let mut palette = palette();
    let liquids_of = [
        (8, "placeable/block/gameplay/water", 19),
        (9, "placeable/block/source/water", 66),
        (10, "placeable/block/gameplay/lava", 67),
    ];
    for (index, path, kind) in liquids_of {
        palette.entries.push(PaletteEntry {
            index,
            path: path.into(),
            block_type: None,
            flags: None,
            value: None,
            // The block type zigzagged, as the palette stores it.
            raw: [Some(kind * 2), Some(0), Some(0)],
        });
    }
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
    let factory = hub_on(&content.blocks, terrain());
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
    // The wake's tick, then a flowing cell's step, 7 ticks, for each of the nine that drain in
    // turn: the two falling, then the trench's seven.
    assert!(ticks <= 1 + 9 * 7, "drained in {ticks} ticks");
}

/// A channel one wide on the ground, walled on both sides and at its head: its head, where a
/// liquid goes, and its twelve cells past it.
fn channel(t: &mut Harness) -> (BlockPos, Vec<BlockPos>) {
    let at = |x, z| BlockPos::new(x, 21, z);
    let walls = (33..47)
        .flat_map(|x| [at(x, 39), at(x, 41)])
        .chain([at(33, 40)]);
    for pos in walls {
        t.edit(1, pos, RED).unwrap();
    }
    (at(34, 40), (35..47).map(|x| at(x, 40)).collect())
}

/// The ticks from the first after `liquid` goes in at the head of a fresh channel until each
/// of its first `cells` cells shows it, and the channel.
fn steps_of(liquid: Block, cells: usize) -> (Vec<u32>, Vec<BlockPos>) {
    let mut t = harness(None);
    let (head, run) = channel(&mut t);
    let mut now = Instant::now();
    t.edit(1, head, liquid).unwrap();
    let mut first = vec![None; cells];
    for at in 1..=2_000u32 {
        tick(&mut t, &mut now);
        for (cell, &pos) in first.iter_mut().zip(&run) {
            if cell.is_none() && shown(&t, pos).0 != 0 {
                *cell = Some(at);
            }
        }
        if first.iter().all(Option::is_some) {
            break;
        }
    }
    (first.into_iter().map(Option::unwrap).collect(), run)
}

/// Water steps 4 ticks from a still cell and 7 from a flowing one, lava 1.5 to 4.5 s (OBSERVED
/// aw, data/liquids.yaml).
#[test]
fn water_and_lava_step_at_the_aw_times() {
    let ms = |ticks: u32| ticks * TICK.as_millis() as u32;
    let (water, _) = steps_of(WATER, 5);
    // Woken at the first tick, the cell beside the still water a step of 160 ms after it.
    assert_eq!(water[0], 1 + 4, "{water:?}");
    let gaps: Vec<u32> = water.windows(2).map(|w| ms(w[1] - w[0])).collect();
    assert_eq!(gaps, [280; 4], "a flowing cell's next");

    let (lava, _) = steps_of(LAVA, 4);
    let gaps: Vec<u32> = lava.windows(2).map(|w| ms(w[1] - w[0])).collect();
    assert!(
        gaps.iter().all(|gap| (1_500..=4_540).contains(gap)),
        "{gaps:?}"
    );
    assert!(ms(lava[0] - 1) <= 4_540, "{lava:?}");
}

/// A flow runs over a plant as over air (OBSERVED aw: 114 flows into tufts, flowers and reeds),
/// and the plant shows again where the flow recedes (ours).
#[test]
fn a_flow_leaves_plant_cells_as_aw() {
    // A tuft (kind 8) on the ground two cells down the channel, the columns' own cell.
    let tuft = Cell {
        kind: 8,
        data: 0,
        light: 0,
    };
    let content = water_content(None);
    let factory = hub_on(&content.blocks, terrain_with(&[([4, 21, 8], tuft)]));
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let alice = t.account("Alice");
    t.join(1, alice);
    let (head, run) = channel(&mut t);
    assert_eq!(run[1], BlockPos::new(36, 21, 40));
    assert_eq!(shown(&t, run[1]), (8, 0), "the tuft");
    let mut now = Instant::now();
    t.edit(1, head, WATER).unwrap();
    while tick(&mut t, &mut now).1.queued > 0 {}
    let levels: Vec<(u16, u32)> = run[..8].iter().map(|&pos| shown(&t, pos)).collect();
    let sheet: Vec<(u16, u32)> = (1..=8).rev().map(|level| (65, level)).collect();
    assert_eq!(levels, sheet, "on over the tuft, down to level 1");

    t.edit(1, head, Block::Air).unwrap();
    while tick(&mut t, &mut now).1.queued > 0 {}
    assert_eq!(shown(&t, run[1]), (8, 0), "the tuft again");
    assert!(run.iter().all(|&pos| shown(&t, pos).0 != 65));
}

/// A press turns a source off: it shows bit 0 clear at once and its flow recedes; a second turns
/// it on, and it runs again (FACT `FUN_1405857b0`).
#[test]
fn pressing_a_source_twice_turns_it_off_then_on_and_the_flow_recedes() {
    let mut t = harness(None);
    let (head, run) = channel(&mut t);
    let mut now = Instant::now();
    t.edit(1, head, SOURCE).unwrap();
    while tick(&mut t, &mut now).1.queued > 0 {}
    let levels = |t: &Harness| -> Vec<u32> {
        let cell = |pos| match shown(t, pos) {
            (65, level) => level,
            (0, _) => 0,
            other => panic!("{other:?} in the channel"),
        };
        run[..9].iter().map(|&pos| cell(pos)).collect()
    };
    let sheet = vec![8, 7, 6, 5, 4, 3, 2, 1, 0];
    assert_eq!(shown(&t, head), (66, 1), "a placed source shows on");
    assert_eq!(levels(&t), sheet);

    let pressed = t.registry.press_source(SessionId(1), head, now).unwrap();
    let told = to(&pressed, 1);
    assert!(
        told.iter().any(|event| matches!(event,
            WorldEvent::BlocksChanged(changes) if changes.iter().any(|c| c.pos == head))),
        "the source told at once"
    );
    assert_eq!(shown(&t, head), (66, 0), "off");
    while tick(&mut t, &mut now).1.queued > 0 {}
    assert_eq!(levels(&t), vec![0; 9], "receded");
    assert_eq!(t.hub().flow_counts().layer, 0);

    t.registry.press_source(SessionId(1), head, now).unwrap();
    assert_eq!(shown(&t, head), (66, 1), "on again");
    while tick(&mut t, &mut now).1.queued > 0 {}
    assert_eq!(levels(&t), sheet, "running again");
    assert!(
        t.registry.press_source(SessionId(1), run[0], now).is_none(),
        "no source there"
    );
}

/// A flow run to rest at once lays, before any tick, the cells its ticks would.
#[test]
fn a_flow_run_to_rest_at_once_lays_what_its_ticks_lay() {
    let mut t = harness(None);
    let (head, run) = channel(&mut t);
    t.edit(1, head, WATER).unwrap();
    let changed = t.registry.flow_to_rest(t.hub, &[head]);
    let sheet: Vec<(u16, u32)> = (1..=8).rev().map(|level| (65, level)).collect();
    let levels: Vec<(u16, u32)> = run[..8].iter().map(|&pos| shown(&t, pos)).collect();
    assert_eq!(levels, sheet);
    assert_eq!(changed, run[..8].to_vec());
    assert!(t.hub().flow_counts().queued == 0);
}

/// A lava sheet runs toward the nearest drop within four blocks and no other way, and fans out
/// every way where none lies so near (OBSERVED aw, data/liquids.yaml's `seeks`).
#[test]
fn a_lava_sheet_seeks_the_nearest_drop_and_fans_out_where_none_lies_near() {
    let at = |x, y| BlockPos::new(x, y, 40);
    let lava = at(34, 21);
    // The ground beside the lava but east, and beside the cells east of it.
    let others = [
        at(33, 21),
        BlockPos::new(34, 21, 39),
        BlockPos::new(34, 21, 41),
        BlockPos::new(35, 21, 39),
        BlockPos::new(36, 21, 41),
    ];
    // A pit two deep three blocks east of the lava, then six.
    for pit in [37, 40] {
        let mut t = harness(None);
        for y in [19, 20] {
            t.edit(1, at(pit, y), Block::Air).unwrap();
        }
        t.edit(1, lava, LAVA).unwrap();
        t.registry.flow_to_rest(t.hub, &[lava]);
        let dry: Vec<bool> = others.iter().map(|&pos| shown(&t, pos).0 == 0).collect();
        if pit == 37 {
            let run: Vec<(u16, u32)> = (35..=37).map(|x| shown(&t, at(x, 21))).collect();
            assert_eq!(run, [(69, 8), (69, 7), (69, 6)], "toward the drop");
            assert_eq!(shown(&t, at(37, 19)), (69, 0x18), "into it");
            assert_eq!(dry, [true; 5], "no other way");
        } else {
            assert_eq!(dry, [false; 5], "every way");
            assert_eq!(shown(&t, at(33, 21)), (69, 8));
        }
    }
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
