//! The harvest layers' plants in an adventure world of generated ground (`AdventureGround`,
//! libretrv_world::adventure::harvest): a wild plant harvested once through its interactive, a
//! resource plant broken for its tag's loot.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{ItemCatalog, ItemDef, Plants, ResourcePlant};
use libretrv_store::{Store, WorldKind};
use libretrv_world::adventure::harvest::{Form, Grown, HarvestTable, wild_entity};
use libretrv_world::wear::BlockTool;
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{
    AdventureGround, BlockCatalog, BlockPos, ClassCatalog, ColumnSet, ColumnTerrain, EntityId,
    Outgoing, PlayerSeed, Position, Rotation, SessionId, WorldContent, WorldEvent, WorldFactory,
    WorldSpec,
};

use crate::common::*;

/// A made-up resource plant's loot tag (the install's are data/loot_tags.yaml's).
const TAG: &str = "harvestingsun";

/// A world content of the made-up palette whose every generated resource plant breaks for
/// [`TAG`], with the items the tags give.
fn content(resource: &[String]) -> Arc<WorldContent> {
    let blocks = BlockCatalog::from_palette(&palette()).unwrap();
    let classes = ClassCatalog::from_classes(&class_table()).unwrap();
    let mut content = WorldContent::new(blocks, classes);
    content.plants = Plants {
        plants: (resource.iter())
            .map(|plant| ResourcePlant {
                plant: plant.clone(),
                tag: TAG.to_owned(),
            })
            .collect(),
        ..Plants::default()
    };
    let items = [
        "item/crafting/bulb_sun",
        "item/currency/martialarts/karma_positive",
    ];
    let items = items.map(|path| ItemDef {
        stackable: true,
        ..ItemDef::new(path)
    });
    Arc::new(content.with_items(ItemCatalog::from_items(items.to_vec())))
}

/// A harness whose adventure worlds stand on their generated ground, as the sponges' does.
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
const WIDE: i32 = 3_072;

/// The first standing plant of the kind `wanted` takes in boxes spreading from the spawn.
fn find(ground: &AdventureGround, wanted: impl Fn(&Grown) -> bool) -> Grown {
    let [sx, sz] = ground.spawn_column();
    for ring in 0..24 {
        for (dx, dz) in (-ring..=ring).flat_map(|a| [(a, -ring), (a, ring), (-ring, a), (ring, a)])
        {
            let (x, z) = (sx + dx * 96, sz + dz * 96);
            let grown = ground.harvest_in([x, z], [x + 95, z + 95]);
            let standing = grown.into_iter().filter(|plant| {
                let [px, py, pz] = plant.at;
                plant.cell() == Some(ground.cell(px, py, pz))
            });
            if let Some(plant) = standing.into_iter().find(&wanted) {
                return plant;
            }
        }
    }
    panic!("no such plant near the spawn");
}

fn standing_at(t: &mut Harness, at: [i32; 3]) {
    let feet = Position::new(at[0] as f32 + 1.5, at[1] as f32, at[2] as f32 + 0.5);
    let now = Instant::now();
    (t.registry)
        .move_player_at(SessionId(1), feet, Rotation::default(), [0.0; 3], now)
        .unwrap();
}

fn drops(events: &[Outgoing], prefab: &str) -> u32 {
    let dropped = events.iter().filter_map(|out| match &out.event {
        WorldEvent::LootSpawned(cube) if cube.prefab == prefab => Some(cube.count),
        _ => None,
    });
    dropped.sum()
}

#[test]
fn a_wild_plant_is_harvested_once_by_its_interactive_and_a_resource_plant_breaks_for_its_tag() {
    let tier = ZoneLevel::new(7).unwrap();
    let resource: Vec<String> = (HarvestTable::builtin().layers())
        .flat_map(|layer| layer.plants())
        .filter(|plant| plant.form == Form::Resource)
        .map(|plant| plant.path.clone())
        .collect();
    let mut t = generated(content(&resource));
    let world = t.registry.fixed_tier_world(&mut t.store, tier).unwrap();
    let seed = PlayerSeed::new(t.account("Alice"));
    t.registry
        .join(&mut t.store, world, SessionId(1), seed)
        .unwrap();
    let ground = t.instance(world).adventure_ground().unwrap();

    // Karma weeds: the interactive harvests the plant, its cell to air and the interactive gone,
    // its tag's Good Karma (or none, by its chance) for the player; once only.
    let weeds = find(&ground, |plant| {
        matches!(plant.plant.form, Form::Wild { .. })
    });
    let [x, y, z] = weeds.at;
    let (pos, entity) = (BlockPos::new(x, y, z), EntityId(wild_entity(weeds.at)));
    standing_at(&mut t, weeds.at);
    let events = (t
        .registry
        .harvest_wild(SessionId(1), entity, Instant::now()))
    .expect("harvested");
    let cleared = events.iter().any(|out| match &out.event {
        WorldEvent::BlocksChanged(changes) => {
            changes.iter().any(|c| c.pos == pos && c.block.is_air())
        }
        _ => false,
    });
    let gone = (events.iter()).any(|out| matches!(&out.event, WorldEvent::ObjectRemoved { entity: Some(e), .. } if *e == entity));
    assert!(cleared && gone, "{events:?}");
    assert_eq!(
        t.instance(world).cell_at(pos, false).map(|cell| cell.kind),
        Some(0)
    );
    assert!(
        t.registry
            .harvest_wild(SessionId(1), entity, Instant::now())
            .is_none(),
        "once"
    );
    // Too far, or an entity no plant's: nothing.
    let other = find(&ground, |plant| {
        matches!(plant.plant.form, Form::Wild { .. }) && plant.at != weeds.at
    });
    let far = EntityId(wild_entity(other.at));
    if (other.at[0] - x).abs() + (other.at[2] - z).abs() > 40 {
        assert!(
            t.registry
                .harvest_wild(SessionId(1), far, Instant::now())
                .is_none(),
            "too far"
        );
    }
    assert!(
        t.registry
            .harvest_wild(SessionId(1), EntityId(12_345), Instant::now())
            .is_none()
    );

    // A resource plant broken: its tag's Sunlight Bulb at its cell.
    let plant = find(&ground, |plant| {
        plant.plant.form == Form::Resource && !plant.cave
    });
    let [x, y, z] = plant.at;
    standing_at(&mut t, plant.at);
    let tool = BlockTool {
        power: 300,
        damage: 100,
        damage_type: 3,
    };
    let broken =
        (t.registry
            .break_block(SessionId(1), BlockPos::new(x, y, z), tool, Instant::now()))
        .unwrap();
    assert_eq!(
        drops(&broken.events, "item/crafting/bulb_sun"),
        1,
        "{:?}",
        broken.events
    );
}
