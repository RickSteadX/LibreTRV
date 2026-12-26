//! Generated liquids settled at load: in an adventure world of
//! generated ground (`AdventureGround`), streamed, the sea that pours over a step near the spawn.

use std::time::Instant;

use libretrv_content::kiwi::Cell;
use libretrv_store::{Store, WorldId, WorldKind};
use libretrv_world::mobs::TICK;
use libretrv_world::stream::StreamSettings;
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{
    AdventureGround, BlockPos, ColumnSet, ColumnTerrain, PlayerSeed, Rotation, SessionId,
    WorldEvent, WorldFactory, WorldSpec,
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
/// the spawn, and player 1 in it at the spawn, looking at the spill and sent every column due: its
/// column goes among the first, while the tick still has looks to settle it with.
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
    let yaw = ((origin[0] + 8 - sx) as f32).atan2((origin[1] + 8 - sz) as f32);
    t.registry
        .set_facing(SessionId(1), Rotation::new(yaw, 0.0))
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
/// change near it. The sea's water is laid over the open cells beside and under it, flowing or
/// still between still sides. The official server's flows run so on its load.
#[test]
fn generated_flows_settle_at_load() {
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
        // Its light is worked out as it is sent.
        let sent = cell_in(&column, origin, [pos.x, pos.y, pos.z]).unwrap();
        assert_eq!((sent.kind, sent.data), (shown.kind, shown.data));
    }
}

/// A generated spill stays when a block beside it changes: its flowed cells are
/// fed by the still cells the ground holds, which the flow never lowers.
#[test]
fn generated_spill_survives_edits() {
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

/// The land worlds' fishing pools (`libretrv_world::adventure::pools`, tuning.yaml `land_pools`).
/// Uber 12's world of seed 0, whose catalog holds a made-up `normal_mix` pool item of each liquid
/// but lava, lays pools no two within the spacing. Each stands at its liquid's surface with air
/// over it. Its column holds the pool's cell and body there, as a cell read alone does.
#[test]
fn fishing_pools_on_liquid_surfaces() {
    use libretrv_content::tables::{PlaceableItem, PlaceableItems, PlacementMaterial};
    use libretrv_world::adventure::pools::LandPools;
    use libretrv_world::worlds::TierWorld;
    use libretrv_world::{BlockCatalog, data::Data};

    let liquids = ["chocolate", "plasma", "water"];
    let paths = liquids.map(|liquid| format!("placeable/fishingpools/{liquid}/normal_mix"));
    let items = (paths.iter()).map(|path| PlaceableItem {
        path: path.clone(),
        material: PlacementMaterial {
            block_type: 179,
            flags: 0,
            value: 0,
        },
        places: None,
        record: Vec::new(),
    });
    let items = PlaceableItems {
        items: items.collect(),
    };
    let bodies: Vec<Vec<u8>> = (paths.iter())
        .map(|path| libretrv_world::adventure::decorations::prefab_body(path))
        .collect();
    let bodied = paths.iter().zip(&bodies).map(|(p, b)| (p.as_str(), &b[..]));
    let blocks = BlockCatalog::from_palette(&palette()).unwrap();
    let blocks = blocks.with_items(&items).unwrap();
    let blocks = blocks.with_bodies(bodied, &items).unwrap();
    let world = TierWorld::new(ZoneLevel::MAX, 0);
    let ground = AdventureGround::new(world, crate::worlds::template()).unwrap();
    let ground = ground.with_pools(LandPools::of(Data::builtin(), &blocks));
    let pools = ground.pools_in([-3_072, -3_072], [3_071, 3_071]);
    assert!(pools.len() >= 20, "{} pools", pools.len());
    for (at, pool) in pools.iter().enumerate() {
        let near = pools[at + 1..].iter().any(|other| {
            let (dx, dz) = (other.at[0] - pool.at[0], other.at[2] - pool.at[2]);
            dx * dx + dz * dz < 100
        });
        assert!(!near, "{:?} has a pool within 10", pool.at);
    }
    for pool in pools.iter().step_by(pools.len() / 6) {
        let [x, y, z] = pool.at;
        let under = ground.cell(x, y - 1, z).kind;
        assert_eq!(ground.cell(x, y + 1, z).kind, 0, "{:?}", pool.at);
        assert_eq!(ground.cell(x, y, z).kind, 179);
        let beside = ground.cell(x + 1, y, z).kind;
        assert!(
            [19, 70, 80].contains(&beside),
            "{:?}: {beside} beside",
            pool.at
        );
        assert!(under != 0, "{:?} floats", pool.at);
        let origin = libretrv_world::column_origin(x, z);
        let column = ground.column(origin).unwrap();
        let local = |v: i32, o: i32| usize::try_from(v - o).unwrap();
        let held = column.cell(local(x, origin[0]), local(y, 0), local(z, origin[1]));
        assert_eq!(held.map(|cell| cell.kind), Some(179));
        let records = column.records(local(y, 0) / 16).unwrap();
        let pos = [x - origin[0], y % 16, z - origin[1]];
        let body = records.block_entities.iter().find(|r| r.pos == pos);
        assert_eq!(body.map(|r| &r.body[..]), Some(&pool.body[..]));
    }
}
