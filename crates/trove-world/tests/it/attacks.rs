//! Attacks and mounts on blocks (`trove_world::attack`, `Registry::attack_blocks`): a basic
//! attack breaks the plants it reaches and not the stone, a shot wears the first block on its
//! line, a mount tramples plants, and a broken block's primal reaches the breaker's build bag
//! with no cube. The columns are the made-up ones of `columns.rs` (stone up to height 20, every
//! column owned by entity 1, Alice), with a grass tuft and a dirt block of their own.

use std::sync::Arc;
use std::time::Instant;

use trove_content::kiwi::Cell;
use trove_content::tables::{ItemCatalog, ItemDef};

use trove_store::{Store, WorldKind};
use trove_world::attack::{AttackReach, TRAMPLE};
use trove_world::block_kinds::Primal;
use trove_world::inventory::ContainerKind;
use trove_world::wear::BlockTool;
use trove_world::{
    Block, BlockPos, EntityId, Position, Rotation, SessionId, WorldContent, WorldEvent,
    WorldFactory, WorldSpec,
};

use crate::columns::terrain_with;
use crate::common::*;

/// The knight's basic attack: power 100, 12 a block (the install's `abilities/knight/basic_melee`).
const MELEE: BlockTool = BlockTool {
    power: 100,
    damage: 12,
    damage_type: 0,
};
/// The ice mage's shot: power 200, 20 a block.
const SHOT: BlockTool = BlockTool {
    power: 200,
    damage: 20,
    damage_type: 1,
};

/// A grass tuft (kind 8, 1 to wear) on the ground of the column (32, 32), before Alice.
const TUFT: BlockPos = BlockPos::new(36, 21, 37);
/// A highlands dirt block (kind 1, variant 0, 150 to wear) in the ground under the tuft's
/// neighbour.
const DIRT: BlockPos = BlockPos::new(40, 20, 36);
/// The dirt block's primal (mining.md section 2.1).
const DIRT_ITEM: &str = "placeable/block/primal/orange";

fn harness() -> Harness {
    let tuft = Cell {
        kind: 8,
        data: 0,
        light: 0,
    };
    let dirt = Cell {
        kind: 1,
        data: 0,
        light: 0,
    };
    let terrain = terrain_with(&[([4, 21, 5], tuft), ([8, 20, 4], dirt)]);
    let base = content();
    let blocks = base.blocks.clone();
    let items = ItemCatalog::from_items(vec![ItemDef {
        category: "Blocks".into(),
        stackable: true,
        ..ItemDef::new(DIRT_ITEM)
    }]);
    let content = Arc::new(WorldContent::new(blocks, base.classes.clone()).with_items(items));
    let flat = flat_worlds(&content.blocks);
    let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
        let mut setup = flat.setup(spec)?;
        if spec.kind == WorldKind::Hub {
            setup.generator = Box::new(terrain.clone());
        }
        Ok(setup)
    });
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, factory);
    let alice = t.account("Alice");
    assert_eq!(joined_entity(&t.join(1, alice), 1), EntityId(1));
    t
}

fn stand(t: &mut Harness, at: [f32; 3]) {
    t.registry
        .move_player(
            SessionId(1),
            Position::new(at[0], at[1], at[2]),
            Rotation::default(),
            [0.0; 3],
        )
        .unwrap();
}

/// The hits of `events` to Alice, by position: (pos, amount, power).
fn hits(events: &[trove_world::Outgoing]) -> Vec<(BlockPos, u32, u32)> {
    to(events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::BlockDamaged {
                pos, amount, power, ..
            } => Some((pos, amount, power)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_swing_breaks_the_plants_it_reaches_and_not_the_stone() {
    let mut t = harness();
    stand(&mut t, [36.5, 21.0, 36.5]);
    let now = Instant::now();
    // Facing +z: the tuft before Alice takes 1, all it has, at the attack's power; the stone of
    // the ground is harder than 100.
    let swing = t
        .registry
        .attack_blocks(
            SessionId(1),
            AttackReach::Swing { yaw: Some(0.0) },
            MELEE,
            now,
        )
        .unwrap();
    assert_eq!(hits(&swing.events), [(TUFT, 1, 100)]);
    assert_eq!(swing.worn_out, [TUFT]);
    // The caller takes it away; a tuft gives nothing.
    let gone = t
        .registry
        .break_block(SessionId(1), TUFT, MELEE, now)
        .unwrap();
    assert!(gone.change.is_some());
    assert_eq!(
        t.registry
            .inventory(SessionId(1))
            .unwrap()
            .count_of(DIRT_ITEM),
        0
    );
    // Another swing reaches nothing it can hit.
    let again = t
        .registry
        .attack_blocks(
            SessionId(1),
            AttackReach::Swing { yaw: Some(0.0) },
            MELEE,
            now,
        )
        .unwrap();
    assert!(again.events.is_empty() && again.worn_out.is_empty());
}

#[test]
fn a_mount_tramples_plants_with_its_own_hit() {
    let mut t = harness();
    stand(&mut t, [37.5, 21.0, 37.5]);
    let trampled = t
        .registry
        .attack_blocks(SessionId(1), AttackReach::Trample, TRAMPLE, Instant::now())
        .unwrap();
    assert_eq!(hits(&trampled.events), [(TUFT, 1, 1000)]);
    assert_eq!(trampled.worn_out, [TUFT]);
}

#[test]
fn a_shot_wears_the_first_block_and_a_broken_block_goes_to_the_build_bag() {
    let mut t = harness();
    stand(&mut t, [40.5, 21.0, 35.5]);
    let now = Instant::now();
    // Straight down onto the dirt: 20 a shot, 150 to wear, so the eighth wears it out.
    let shot = AttackReach::Shot {
        origin: [40.5, 22.0, 36.5],
        direction: [0.0, -1.0, 0.0],
    };
    for n in 1..=7 {
        let hit = t
            .registry
            .attack_blocks(SessionId(1), shot.clone(), SHOT, now)
            .unwrap();
        assert_eq!(hits(&hit.events), [(DIRT, 20, 200)], "shot {n}");
        assert!(hit.worn_out.is_empty());
    }
    let last = t
        .registry
        .attack_blocks(SessionId(1), shot.clone(), SHOT, now)
        .unwrap();
    assert_eq!(hits(&last.events), [(DIRT, 10, 200)]);
    assert_eq!(last.worn_out, [DIRT]);
    let gone = t
        .registry
        .break_block(SessionId(1), DIRT, SHOT, now)
        .unwrap();
    assert_eq!(gone.change.map(|change| change.block), Some(Block::Air));
    // Its primal reached the build bag, with no cube: Alice's client draws its own.
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(DIRT_ITEM), 1);
    let build = inventory.container(ContainerKind::Build).unwrap();
    assert!(
        build
            .slots()
            .iter()
            .flatten()
            .any(|slot| slot.item.prefab == DIRT_ITEM)
    );
    assert!(to(&gone.events, 1).iter().all(|event| !matches!(
        event,
        WorldEvent::LootCollected(_) | WorldEvent::LootSpawned(_)
    )));
    // A stone hit by a shot regrows when no more come; a shot from afar hits nothing.
    let far = t
        .registry
        .attack_blocks(
            SessionId(1),
            AttackReach::Shot {
                origin: [44.5, 22.0, 44.5],
                direction: [0.0, -1.0, 0.0],
            },
            SHOT,
            now,
        )
        .unwrap();
    assert!(far.events.is_empty());
    stand(&mut t, [44.5, 21.0, 43.5]);
    let stone = AttackReach::Shot {
        origin: [44.5, 22.0, 44.5],
        direction: [0.0, -1.0, 0.0],
    };
    let hit = t
        .registry
        .attack_blocks(SessionId(1), stone, SHOT, now)
        .unwrap();
    assert_eq!(hits(&hit.events), [(BlockPos::new(44, 20, 44), 20, 200)]);
    let regrown = t.registry.tick(now + tuning().wear.regrow_after);
    assert!(to(&regrown, 1).contains(&WorldEvent::BlockRegrown {
        pos: BlockPos::new(44, 20, 44),
        damage: 20
    }));
}

/// With the install's blocks and items: highlands dirt, grass and stone give their primals, which
/// the build bag takes; voxels of hue 80° and 20° give green and red by the primals' own colours;
/// every palette entry, as the client holds its cell, gives itself, so the palette holds them all
/// (the binfab reader loses the last entry of some other tables).
#[test]
fn the_installs_terrain_gives_primals_and_its_palette_blocks_themselves() {
    let Some(root) = install_root() else {
        return;
    };
    let install = trove_content::Install::open(&root).unwrap();
    let content = WorldContent::from_install(&install, "en").unwrap();
    let item = |kind, data| {
        let cell = Cell {
            kind,
            data,
            light: 0,
        };
        trove_world::drops::block_item(cell, &content.blocks)
    };
    let cells = [(1, 0), (2, 0), (3, 0), (21, 0xAA_FF00), (21, 0xFF_5500)];
    let drawn = [
        Primal::Orange,
        Primal::Green,
        Primal::Grey,
        Primal::Green,
        Primal::Red,
    ];
    for ((kind, data), primal) in cells.into_iter().zip(drawn) {
        assert_eq!(item(kind, data), Some(primal.item()), "{kind}/{data:#x}");
        let def = content.items.get(primal.item()).unwrap();
        assert_eq!(def.category, "Blocks", "{}", primal.item());
    }
    let palette = trove_content::tables::load_block_palette(&install).unwrap();
    assert_eq!(palette.len(), 329);
    for entry in &palette.entries {
        let material = (entry.block_type, entry.flags, entry.value);
        let (Some(kind), Some(flags), Some(value)) = material else {
            panic!("{}", entry.path);
        };
        let data = (flags as u32) << 24 | value as u32 & 0x00FF_FFFF;
        assert_eq!(
            item(kind as u16, data),
            Some(entry.path.as_str()),
            "{}",
            entry.path
        );
    }
}
