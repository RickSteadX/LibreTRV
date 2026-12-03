//! Generated liquids settled at load (design wg2 3.10, backlog CS5 G10): in an adventure world of
//! generated ground (`AdventureGround`), streamed, the sea that pours over a step near the spawn.

use std::time::Instant;

use libretrv_content::kiwi::Cell;
use libretrv_store::{Store, WorldId, WorldKind};
use libretrv_world::mobs::TICK;
use libretrv_world::stream::StreamSettings;
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{
    AdventureGround, BlockPos, ColumnSet, ColumnTerrain, PlayerSeed, SessionId, WorldEvent,
    WorldFactory, WorldSpec,
};

use crate::columns::{cell_in, decoded};
use crate::common::*;

/// A harness whose adventure worlds stand on their generated ground, streamed within
/// [`RADIUS`] blocks.
fn generated() -> Harness {
    let content = content();
    let flat = flat_worlds(&content.blocks);
    let blocks = content.blocks.clone();
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if let Some(world) = spec.tier.filter(|_| spec.kind == WorldKind::Adventure) {
            let ground = AdventureGround::new(world, crate::worlds::template())?;
            let spawn = ground.spawn_column();
            let set =
                ColumnSet::adventure(ground, [libretrv_world::column_origin(spawn[0], spawn[1])])?;
            setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            setup.config.stream = Some(StreamSettings { radius: RADIUS });
            setup.config.column_views = true;
        }
        Ok(setup)
    });
    Harness::with_factory(Store::open_in_memory().unwrap(), content, factory)
}

/// How far a player's map columns reach, in blocks.
const RADIUS: u32 = 96;

/// The settle of the test's world: the column sent, and each cell the flow changed in it with
/// the ground's cell there and the cell shown.
struct Settled {
    world: WorldId,
    origin: [i32; 2],
    flowed: Vec<(BlockPos, Cell, Cell)>,
}

/// Uber 12's world of seed 0, whose Giantlands sea pours over lower ground some 70 blocks from
/// the spawn, and player 1 in it at the spawn, sent every column due.
fn settled(t: &mut Harness) -> Settled {
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, ZoneLevel::MAX)
        .unwrap();
    let ground = t.instance(world).adventure_ground().unwrap();
    let [sx, sz] = ground.spawn_column();
    let reach = (RADIUS / 16) as i32 - 1;
    let mut near: Vec<(i32, [i32; 2])> = Vec::new();
    for (dx, dz) in (-reach..=reach).flat_map(|dx| (-reach..=reach).map(move |dz| (dx, dz))) {
        let origin = libretrv_world::column_origin(sx + dx * 16, sz + dz * 16);
        let far = dx * dx + dz * dz;
        if far <= reach * reach && !ground.loose_liquids(origin).is_empty() {
            near.push((far, origin));
        }
    }
    let &(_, origin) = near.iter().min().expect("a sea that pours near the spawn");
    let layer = t.instance(world).flow_counts().layer;
    assert_eq!(layer, 0, "nothing flowed before a send");

    let seed = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), seed)
        .unwrap();
    let due: Vec<[i32; 2]> = (t.registry.columns_due(SessionId(1), 1_000).iter())
        .flat_map(|event| match &event.event {
            WorldEvent::ColumnsDue { origins, .. } => origins.clone(),
            _ => Vec::new(),
        })
        .collect();
    assert!(due.contains(&origin), "{origin:?} sent");

    let instance = t.instance(world);
    let ground = instance.adventure_ground().unwrap();
    let mut flowed = Vec::new();
    for x in origin[0]..origin[0] + 16 {
        for z in origin[1]..origin[1] + 16 {
            for y in 1..256 {
                let pos = BlockPos::new(x, y, z);
                let (made, shown) = (ground.cell(x, y, z), instance.cell_at(pos, false).unwrap());
                if made != shown {
                    flowed.push((pos, made, shown));
                }
            }
        }
    }
    Settled {
        world,
        origin,
        flowed,
    }
}

/// A map column of generated ground goes out with its world-gen liquid flowed, with no player's
/// change near it: the sea's water laid over the open cells beside and under it, flowing or still
/// between still sides, as the official server's flows run on its load (OBSERVED aw).
#[test]
fn world_gen_flows_settle_at_load_as_aw() {
    let mut t = generated();
    let Settled {
        world,
        origin,
        flowed,
    } = settled(&mut t);
    assert!(!flowed.is_empty(), "the sea poured into {origin:?}");
    for &(pos, made, shown) in &flowed {
        assert_eq!(made.kind, 0, "{pos:?} open in the ground");
        assert!([19, 65].contains(&shown.kind), "{pos:?} water: {shown:?}");
    }
    assert!(flowed.iter().any(|(_, _, shown)| shown.kind == 65));
    let column = t.instance(world).column(origin, false).unwrap().unwrap();
    let column = decoded(&column.column);
    for &(pos, _, shown) in &flowed {
        assert_eq!(cell_in(&column, origin, [pos.x, pos.y, pos.z]), Some(shown));
    }
}

/// A generated spill stays when a block beside it changes (design wg2 3.10): its flowed cells are
/// fed by the still cells the ground holds, which the flow never lowers.
#[test]
fn a_generated_spill_stays_when_a_block_beside_it_changes() {
    let mut t = generated();
    let Settled { world, flowed, .. } = settled(&mut t);
    let shown = |t: &Harness, pos| t.instance(world).cell_at(pos, false).unwrap();
    let around = |pos: BlockPos| {
        let sides = [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1), (0, 1, 0)];
        sides.map(|(dx, dy, dz)| BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz))
    };
    let open = (flowed.iter())
        .flat_map(|&(pos, ..)| around(pos))
        .find(|&pos| shown(&t, pos).kind == 0)
        .expect("an open cell beside the spill or over it");
    t.edit(1, open, RED).unwrap();
    assert!(
        t.instance(world).flow_counts().queued > 0,
        "the change woke the spill"
    );
    let mut now = Instant::now();
    loop {
        now += TICK;
        t.registry.tick(now);
        if t.instance(world).flow_counts().queued == 0 {
            break;
        }
    }
    for &(pos, _, was) in &flowed {
        assert_eq!(shown(&t, pos), was, "{pos:?} stays");
    }
}
