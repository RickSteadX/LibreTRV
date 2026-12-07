//! A thrown sponge's pick-up: made-up forms of the Water Sponge's at the
//! install's paths, its shell stopping on liquids and its pop's 0x1A0 taking water, flowing water
//! and kind 179 as water, in an adventure world of generated ground (`AdventureGround`), with its
//! sea.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    AbilityUse, AbilityUses, ItemCatalog, ItemDef, PaletteEntry, Prefab, Prefabs, Projectile,
    Spawner, Sponge, Thrower, UseKind,
};
use libretrv_store::{Store, WorldKind};
use libretrv_world::abilities::AbilityInput;
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::adventure::SEA_LEVEL;
use libretrv_world::mobs::TICK;
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{
    AIR_CELL, AdventureGround, Block, BlockCatalog, BlockChange, BlockId, BlockPos, ClassCatalog,
    ColumnSet, ColumnTerrain, ContainerKind, Outgoing, PlayerSeed, Position, Rotation, SessionId,
    WorldContent, WorldEvent, WorldFactory, WorldSpec,
};

use crate::columns::{cell_in, decoded};
use crate::common::*;

pub(crate) const SPONGE: &str = "item/sponge/watersponge";
const SHELL: &str = "item/sponge/watersponge_projectile";
const POP: &str = "item/sponge/watersponge_explosion";
pub(crate) const WATER_ITEM: &str = "placeable/block/gameplay/water";
/// The made-up palette's water: kind 19, value 0, as the install's.
const WATER: Block = Block::Palette(BlockId(8));

/// The Water Sponge's made-up forms, and water at palette index 8 ([`WATER`]).
pub(crate) fn sponge_content() -> Arc<WorldContent> {
    let mut palette = palette();
    palette.entries.push(PaletteEntry {
        index: 8,
        path: WATER_ITEM.into(),
        block_type: None,
        flags: None,
        value: None,
        raw: [Some(38), Some(0), Some(0)],
    });
    let shell = Prefab {
        path: SHELL.into(),
        components: vec![0x2E, 0xAE, 0x146],
        projectile: Some(Box::new(Projectile {
            meets_liquids: true,
            ..Projectile::default()
        })),
        spawner: Some(Box::new(Spawner {
            prefab: POP.into(),
            owned: [true, true],
            ..Spawner::default()
        })),
        ..Prefab::default()
    };
    let pop = Prefab {
        path: POP.into(),
        components: vec![0x2E, 0x1A0],
        sponge: Some(Box::new(Sponge {
            radius: 0.3,
            liquids: vec![19],
            taken_as: vec![(65, 19), (179, 19)],
        })),
        ..Prefab::default()
    };
    let throw = AbilityUse {
        path: SPONGE.into(),
        components: vec![0x72],
        kind: UseKind::Thrower(Thrower {
            bullet: SHELL.into(),
            speed: 25.0,
            gravity: -28.0,
            consumes: true,
            slow: 0.5,
            cost: 0.0,
            predicted: true,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
            charge: None,
        }),
        ..AbilityUse::default()
    };
    let stack = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![stack(SPONGE, "Items"), stack(WATER_ITEM, "Blocks")]);
    let prefabs = Prefabs::from_prefabs([shell, pop]);
    let uses = AbilityUses::from_uses([throw]).with_readiness(&prefabs);
    let blocks = BlockCatalog::from_palette(&palette).unwrap();
    let classes = ClassCatalog::from_classes(&class_table()).unwrap();
    let content = WorldContent::new(blocks, classes).with_prefabs(prefabs);
    Arc::new(content.with_abilities(uses).with_items(items))
}

/// A harness whose adventure worlds stand on their generated ground, their bounds widened to
/// [`WIDE`] to reach the sea past the edge of their zones (trvd's own stop short of it, at
/// `provisional::ADVENTURE_BOUNDS`, so that its worlds hold no generated water a player reaches).
fn generated(content: Arc<WorldContent>) -> Harness {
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
            setup.config.bounds =
                libretrv_store::Aabb::from_corners([-WIDE, 0, -WIDE], [WIDE, 255, WIDE]);
        }
        Ok(setup)
    });
    Harness::with_factory(Store::open_in_memory().unwrap(), content, factory)
}

/// How far the test's adventure worlds reach from the origin, in blocks.
const WIDE: i32 = 2_560;

/// A sponge thrown into water takes its top block into the build bag, and at dry ground nothing.
#[test]
fn a_sponge_thrown_into_water_takes_its_top_block_into_the_build_bag_and_at_dry_ground_nothing() {
    let mut t = generated(sponge_content());
    let world = t
        .registry
        .fixed_tier_world(&mut t.store, ZoneLevel::NOVICE)
        .unwrap();
    for (session, name) in [(1, "Alice"), (2, "Bob")] {
        let seed = PlayerSeed::new(t.account(name));
        t.registry
            .join(&mut t.store, world, SessionId(session), seed)
            .unwrap();
    }
    let ground = t.instance(world).adventure_ground().unwrap();
    let ([x, z], plateau) = (ground.spawn_column(), ground.plateau());
    let top = BlockPos::new(x, plateau, z + 1);
    for pos in [BlockPos::new(x, plateau - 1, z + 1), top] {
        t.edit(1, pos, WATER).unwrap();
    }
    // The sea east of the spawn, two deep at least.
    let mut east = x..WIDE - 16;
    let sea =
        |sx: i32| ground.height(sx, z) < SEA_LEVEL - 1 && ground.water_top(sx, z) == SEA_LEVEL;
    let sx = east.find(|&sx| sea(sx));
    let surface = BlockPos::new(sx.expect("the sea"), SEA_LEVEL, z);
    let shown = t.instance(world);
    let sea = shown.cell_at(surface, false).map(|cell| cell.kind);
    assert_eq!(sea, Some(19), "the sea's top cell, generated");
    assert_eq!(shown.block_at(surface), Block::Air, "water is no block");
    let throw = |t: &mut Harness, feet: Position, counter: i64, now: Instant| -> Vec<Outgoing> {
        t.registry
            .move_player_at(SessionId(1), feet, Rotation::default(), [0.0; 3], now)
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
        let mut events = t.registry.ability_input(SessionId(1), begin, now);
        events.extend(t.registry.ability_input(SessionId(1), thrown, now));
        for tick in 1..=5 {
            events.extend(t.registry.tick(now + TICK * tick));
        }
        events
    };
    let changed = |events: &[Outgoing], session| -> Vec<BlockChange> {
        let told = to(events, session).into_iter();
        let changes = told.filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes),
            _ => None,
        });
        changes.flatten().collect()
    };
    let water = |t: &Harness| -> Vec<(ContainerKind, u32)> {
        let held = t.registry.inventory(SessionId(1)).unwrap();
        let found = held
            .items()
            .filter(|(.., slot)| slot.item.prefab == WATER_ITEM);
        found.map(|(bag, _, slot)| (bag, slot.count)).collect()
    };
    let now = Instant::now();
    // Her throw leaves the default bone at her scale, 0.75 ahead along her yaw: where she stands to
    // throw over the middle of the cell at `pos`.
    let over =
        |pos: BlockPos| Position::new(pos.x as f32 + 0.5, (pos.y + 1) as f32, pos.z as f32 - 0.25);
    let air = |pos| {
        vec![BlockChange {
            pos,
            block: Block::Air,
        }]
    };
    let events = throw(&mut t, over(top), 1, now);
    assert_eq!(
        (changed(&events, 1), changed(&events, 2)),
        (air(top), air(top))
    );
    assert_eq!(water(&t), [(ContainerKind::Build, 1)]);

    // The sea, generated: its air is written, as no edit changes no block to air.
    let events = throw(&mut t, over(surface), 2, now + Duration::from_secs(1));
    assert_eq!(
        (changed(&events, 1), changed(&events, 2)),
        (air(surface), air(surface))
    );
    assert_eq!(water(&t), [(ContainerKind::Build, 2)]);
    let origin = [surface.x, surface.z].map(|v| v.div_euclid(16) * 16);
    let sent = t.instance(world).column(origin, false).unwrap().unwrap();
    let pos = [surface.x, surface.y, surface.z];
    assert_eq!(cell_in(&decoded(&sent.column), origin, pos), Some(AIR_CELL));

    // Meanwhile the sea's hole fills again from the water round it (crate::flow).
    let dry = BlockPos::new(x + 3, plateau, z + 1);
    let events = throw(&mut t, over(dry), 3, now + Duration::from_secs(2));
    let refilled = |session| -> Vec<BlockPos> {
        let changes = changed(&events, session).into_iter();
        changes.map(|change| change.pos).collect()
    };
    assert_eq!((refilled(1), refilled(2)), (vec![surface], vec![surface]));
    let sea = t.instance(world).cell_at(surface, false);
    assert_eq!(
        sea.map(|cell| cell.kind),
        Some(19),
        "the sea's top, still again"
    );
    assert_eq!(water(&t), [(ContainerKind::Build, 2)]);
}
