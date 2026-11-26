use std::collections::BTreeSet;

use super::*;

#[test]
fn zone_levels_follow_the_exe_tables() {
    let levels: Vec<ZoneLevel> = ZoneLevel::all().collect();
    assert_eq!(levels.len(), 16);
    assert_eq!(levels[0], ZoneLevel::NOVICE);
    assert_eq!(levels[15], ZoneLevel::MAX);
    assert_eq!(ZoneLevel::new(15), Some(ZoneLevel::MAX));
    assert_eq!(ZoneLevel::new(16), None);
    // FACT, research/w1-world-change-and-atlas.md section 4.
    let ranks: Vec<i64> = levels.iter().map(|level| level.power_rank()).collect();
    assert_eq!(
        ranks,
        [
            0, 60, 100, 160, 250, 400, 550, 700, 900, 1_200, 2_500, 5_000, 10_000, 15_000, 30_000,
            42_500
        ]
    );
    assert!(ranks.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(ZoneLevel::NOVICE.name_key(), "$ZoneLevel_Novice");
    assert_eq!(ZoneLevel::new(4).unwrap().name_key(), "$ZoneLevel_Uber_1");
    assert_eq!(ZoneLevel::MAX.name_key(), "$ZoneLevel_Uber_12");
    assert_eq!(ZoneLevel::NOVICE.recommended_levels(), "1-3");
    assert_eq!(ZoneLevel::new(13).unwrap().recommended_levels(), "29-30");
    assert_eq!(ZoneLevel::MAX.recommended_levels(), "30+");
    // The client clamps a level before it looks one up.
    assert_eq!(ZoneLevel::clamped(-1), ZoneLevel::NOVICE);
    assert_eq!(ZoneLevel::clamped(99), ZoneLevel::MAX);
    assert_eq!(ZoneLevel::clamped(7).get(), 7);
    let names: Vec<String> = levels.iter().map(|level| level.world_name()).collect();
    assert_eq!(
        &names[..5],
        ["novice", "adept", "elite", "master", "uber-1"]
    );
    assert_eq!(names[15], "uber-12");
    assert_eq!(names.iter().collect::<BTreeSet<_>>().len(), 16);
    assert_eq!(ZoneLevel::new(3).unwrap().to_string(), "tier 3");
}

#[test]
fn a_level_admits_the_power_rank_it_asks_for_and_more() {
    // The atlas's comparison is Min: the level's power rank or more passes.
    for level in ZoneLevel::all() {
        let (needs, light) = (level.power_rank(), level.light_minimum() as f32);
        assert!(level.admits(needs, light).is_ok(), "{level}");
        assert!(level.admits(needs + 1, light).is_ok(), "{level}");
        assert!(level.admits(needs - 1, light).is_err(), "{level}");
    }
    assert!(ZoneLevel::NOVICE.admits(0, 0.0).is_ok());
    assert!(ZoneLevel::new(1).unwrap().admits(59, 0.0).is_err());
    assert!(ZoneLevel::MAX.admits(42_500, 10_000.0).is_ok());
    assert!(ZoneLevel::MAX.admits(42_499, 10_000.0).is_err());
    // The Light is compared unrounded, as the atlas does: 9,999.5 rounds to 10,000 but is short.
    assert!(ZoneLevel::MAX.admits(42_500, 9_999.5).is_err());
}

#[test]
fn every_built_in_recipe_makes_a_world() {
    for tier in ZoneLevel::all() {
        let recipe = Recipe::newest(tier);
        assert_eq!(recipe.validate(), Ok(()), "{tier}");
        assert_eq!(Recipe::of(tier, RECIPE_VERSION), Ok(recipe.clone()));
        assert_eq!((recipe.version, recipe.tier), (RECIPE_VERSION, tier));
        // The sea, the seven hexes of the start and one zone per biome of the tier.
        assert_eq!(recipe.zones.len(), 1 + 7 + biomes_of(tier).len(), "{tier}");
        assert!(recipe.zones.iter().all(|zone| zone.level == tier));
        assert_eq!(recipe.spawn(), [0.0, 0.0]);
        let layout = recipe.layout();
        assert_eq!(layout.cell_seeds, CellSeeds::Integer);
        assert_eq!(layout.zones.len(), recipe.zones.len());
    }
    assert_eq!(
        Recipe::of(ZoneLevel::NOVICE, RECIPE_VERSION + 1),
        Err(RecipeError::UnknownVersion {
            tier: ZoneLevel::NOVICE,
            version: RECIPE_VERSION + 1
        })
    );
    // Every land biome but the radiant ruins, the Radiant Ruins world's alone, is in some tier,
    // and the tiers after Master hold all but those and the peaceful hills, whose ground the
    // starting region keeps; the Sky Realm's biomes are its recipe's alone.
    let land = Biome::ALL.len() - Biome::SKY.len();
    let used: BTreeSet<Biome> = ZoneLevel::all()
        .flat_map(|tier| biomes_of(tier).to_vec())
        .collect();
    assert_eq!(used.len(), land - 2);
    assert!(!used.contains(&Biome::Sea));
    assert!(!used.contains(&Biome::Radiant));
    assert!(!used.iter().any(|biome| biome.is_sky()));
    let uber: BTreeSet<Biome> = biomes_of(ZoneLevel::MAX).iter().copied().collect();
    assert_eq!(uber.len(), land - 3);
    assert!(!uber.contains(&Biome::Peaceful));
}

#[test]
fn a_world_keeps_the_recipe_of_its_version() {
    // Version 1: every biome of weight 2, no two-level biome.
    for tier in ZoneLevel::all() {
        let old = Recipe::of(tier, 1).unwrap();
        assert_eq!(old.version, 1);
        assert_eq!(old.validate(), Ok(()), "{tier}");
        let biomes: Vec<&ZoneRecipe> = old
            .zones
            .iter()
            .filter(|zone| zone.role == ZoneRole::Biome)
            .collect();
        assert!(biomes.iter().all(|zone| zone.rule.a == BIOME_WEIGHT));
        assert!(biomes.iter().all(|zone| !zone.biome.row().two_levels));
        assert_eq!(biomes.len(), biomes_of_version_1(tier).len());
        // Version 2 makes the same zones but for the weights and, from Uber 9, the two-level
        // biome last.
        let new = Recipe::of(tier, 2).unwrap();
        assert_eq!(new.validate(), Ok(()), "{tier}");
        let added = usize::from(tier.get() >= 12);
        assert_eq!(new.zones.len(), old.zones.len() + added, "{tier}");
        for (a, b) in old.zones.iter().zip(&new.zones) {
            assert_eq!(
                (a.role, a.biome, a.rule.placement, a.rule.b),
                (b.role, b.biome, b.rule.placement, b.rule.b)
            );
        }
        let weights: Vec<i32> = new
            .zones
            .iter()
            .filter(|zone| zone.role == ZoneRole::Biome)
            .map(|zone| zone.rule.a)
            .collect();
        let last = weights.len() - 1;
        assert_eq!(
            (weights[0], weights[last]),
            (BIOME_WEIGHT - 1, BIOME_WEIGHT + 1)
        );
        assert!(weights[1..last].iter().all(|&w| w == BIOME_WEIGHT));
        let two_levels: Vec<Biome> = new
            .zones
            .iter()
            .filter(|zone| zone.biome.row().two_levels)
            .map(|zone| zone.biome)
            .collect();
        assert_eq!(two_levels, vec![Biome::Giantlands; added], "{tier}");
        // Version 3 makes version 2's biomes but the radiant ruins, in their order.
        let newest = Recipe::of(tier, 3).unwrap();
        assert_eq!(newest, Recipe::newest(tier));
        let biomes = |recipe: &Recipe| -> Vec<Biome> {
            recipe
                .zones
                .iter()
                .filter(|zone| zone.role == ZoneRole::Biome)
                .map(|zone| zone.biome)
                .collect()
        };
        let mut kept = biomes(&new);
        kept.retain(|&biome| biome != Biome::Radiant);
        assert_eq!(biomes(&newest), kept, "{tier}");
    }
    let giantlands = Biome::Giantlands.row();
    assert_eq!(giantlands.look.objective, "$Objective_Giantlands");
    assert_eq!(giantlands.look.lighting, "prefabs/zonelighting/dinosaur");
}

#[test]
fn a_zone_shows_its_biome() {
    let recipe = Recipe::newest(ZoneLevel::new(2).unwrap());
    let edge = &recipe.zones[0];
    assert_eq!(edge.role, ZoneRole::Edge);
    assert_eq!(edge.name, "$Objective_SeaofRegret");
    assert_eq!(edge.key(), "adventure/sea");
    assert_eq!(edge.biome_path(), "biome/sea");
    let start = &recipe.zones[1];
    assert_eq!((start.role, start.name), (ZoneRole::Start, START_OBJECTIVE));
    assert_eq!(start.tags, START_TAGS);
    assert_eq!(start.key(), "adventure/start");
    assert_eq!(
        start.biome.row().look.lighting,
        "prefabs/zonelighting/peaceful"
    );
    let tundra = recipe
        .zones
        .iter()
        .find(|zone| zone.biome == Biome::Tundra)
        .unwrap();
    assert_eq!(tundra.name, "$Objective_Permafrost");
    let row = &tundra.biome.row().look;
    assert_eq!(row.weather.as_deref(), Some("prefabs/zonefx/snow"));
    assert_eq!(
        (row.sprite, row.music.as_str()),
        (24, "Set_State_mus_biome_03")
    );
    // The map labels and marks every zone but the sea's.
    assert!(!edge.on_map());
    assert!(recipe.zones[1..].iter().all(ZoneRecipe::on_map));
    // Every adventure biome its own name and colour; every land biome its own biome sprite (the
    // exe's 18 to 35), the sea the field's default. The Sky Realm's take the Radiant Ruins' name
    // and sprite, each with its own colour (OBSERVED).
    let adventure: Vec<Biome> = Biome::ALL.into_iter().filter(|b| !b.is_sky()).collect();
    let names: BTreeSet<&str> = adventure
        .iter()
        .map(|biome| biome.row().look.objective.as_str())
        .collect();
    let colours: BTreeSet<u32> = Biome::ALL
        .iter()
        .map(|biome| biome.row().look.colour)
        .collect();
    let land = &adventure[1..];
    let sprites: BTreeSet<i32> = land.iter().map(|biome| biome.row().look.sprite).collect();
    assert_eq!(
        (names.len(), colours.len(), sprites.len()),
        (adventure.len(), Biome::ALL.len(), land.len())
    );
    for sky in Biome::SKY {
        let (look, radiant) = (&sky.row().look, &Biome::Radiant.row().look);
        assert_eq!(
            (&look.objective, look.sprite),
            (&radiant.objective, radiant.sprite)
        );
    }
    assert!(sprites.iter().all(|sprite| (18..=35).contains(sprite)));
    assert_eq!(Biome::Sea.row().look.sprite, 4);
    assert!(!names.contains(START_OBJECTIVE));
}

/// Seeds of every kind: small, with the top bit, all ones.
const SEEDS: [u32; 6] = [0, 1, 77, 0x8000_0000, 0xdead_beef, u32::MAX];

#[test]
fn the_spawn_lies_in_the_starting_zone_whatever_the_seed() {
    for tier in ZoneLevel::all() {
        let recipe = Recipe::newest(tier);
        let [x0, z0] = recipe.spawn();
        for seed in SEEDS {
            let layout = TierWorld::new(tier, seed).layout().unwrap();
            // A disc of half a hex around the spawn, every 8 blocks.
            let reach = recipe.hex_size[0] / 2.0;
            let steps = (reach / 8.0) as i32;
            for i in -steps..=steps {
                for j in -steps..=steps {
                    let (dx, dz) = (i as f32 * 8.0, j as f32 * 8.0);
                    if dx * dx + dz * dz > reach * reach {
                        continue;
                    }
                    let zone = layout.zone_at(x0 + dx, z0 + dz).unwrap();
                    assert_eq!(
                        recipe.zones[zone].role,
                        ZoneRole::Start,
                        "{tier} seed {seed:#x} at ({dx}, {dz})"
                    );
                }
            }
        }
    }
}

#[test]
fn the_sea_rings_the_land_and_every_biome_of_the_tier_grows() {
    for tier in [
        ZoneLevel::NOVICE,
        ZoneLevel::new(3).unwrap(),
        ZoneLevel::MAX,
    ] {
        let recipe = Recipe::newest(tier);
        for seed in SEEDS {
            let layout = ZoneLayout::new(&recipe.layout(), seed);
            let mut grown = BTreeSet::new();
            for d in 0..EDGE_RING + 3 {
                let hexes = if d == 0 {
                    vec![Hex::ORIGIN]
                } else {
                    Hex::ORIGIN.ring(d.unsigned_abs())
                };
                for hex in hexes {
                    let zone = &recipe.zones[layout.zone_of(hex).unwrap()];
                    let expected = if d <= START_RINGS {
                        ZoneRole::Start
                    } else if d >= EDGE_RING {
                        ZoneRole::Edge
                    } else {
                        ZoneRole::Biome
                    };
                    assert_eq!(zone.role, expected, "{tier} seed {seed:#x} hex {hex:?}");
                    if zone.role == ZoneRole::Biome {
                        grown.insert(zone.biome);
                    }
                }
            }
            let biomes: BTreeSet<Biome> = biomes_of(tier).iter().copied().collect();
            assert_eq!(grown, biomes, "{tier} seed {seed:#x}");
        }
    }
}

#[test]
fn a_recipe_that_makes_no_world_is_refused() {
    let base = Recipe::newest(ZoneLevel::new(1).unwrap());
    let with = |change: &dyn Fn(&mut Recipe)| {
        let mut recipe = base.clone();
        change(&mut recipe);
        recipe.validate()
    };
    assert_eq!(with(&|r| r.hex_size[0] = 0.0), Err(RecipeError::Grid));
    assert_eq!(
        with(&|r| r.jitter_factor = f32::NAN),
        Err(RecipeError::Grid)
    );
    assert_eq!(
        with(&|r| {
            r.zones.remove(0);
        }),
        Err(RecipeError::Edge)
    );
    assert_eq!(
        with(&|r| {
            let edge = r.zones[0].clone();
            r.zones.push(edge);
        }),
        Err(RecipeError::Edge)
    );
    assert_eq!(with(&|r| r.zones[0].rule.b += 1), Err(RecipeError::Edge));
    assert_eq!(
        with(&|r| r.zones[0].rule = ZoneRule::new(Placement::Ring, 2, 2)),
        Err(RecipeError::Edge)
    );
    // The starting region: a hex missing, one out of place, two on one hex.
    assert_eq!(
        with(&|r| {
            r.zones.remove(3);
        }),
        Err(RecipeError::Start)
    );
    assert_eq!(with(&|r| r.zones[3].rule.a = 5), Err(RecipeError::Start));
    assert_eq!(
        with(&|r| r.zones[3].rule = r.zones[2].rule),
        Err(RecipeError::Fixed { zone: 3 })
    );
    let first_biome = 8;
    assert_eq!(base.zones[first_biome].role, ZoneRole::Biome);
    assert_eq!(
        with(&|r| r.zones[first_biome].rule.a = 0),
        Err(RecipeError::Weight { zone: first_biome })
    );
    assert_eq!(
        with(&|r| r.zones[first_biome].rule.b = START_RINGS),
        Err(RecipeError::Weight { zone: first_biome })
    );
    assert_eq!(
        with(&|r| {
            for zone in &mut r.zones[first_biome..] {
                zone.rule.b = START_RINGS + 3;
            }
        }),
        Err(RecipeError::Gap {
            distance: START_RINGS + 1
        })
    );
    assert_eq!(
        with(&|r| r.zones[first_biome].name = "$Zq_name"),
        Err(RecipeError::Asset { zone: first_biome })
    );
    assert_eq!(
        with(&|r| r.zones[first_biome].level = ZoneLevel::MAX),
        Err(RecipeError::Asset { zone: first_biome })
    );
    assert_eq!(
        with(&|r| r.zones[first_biome].rule.placement = Placement::Scattered),
        Err(RecipeError::Placement { zone: first_biome })
    );
}

#[test]
fn a_tier_world_is_its_store_row() {
    use libretrv_store::{Actor, NewWorld, Store, WorldKind};
    let mut store = Store::open_in_memory().unwrap();
    let mut row = |name: &str, kind, seed: Option<i64>, tier: Option<u8>| {
        store
            .worlds()
            .create(
                Actor::server(),
                &NewWorld {
                    seed,
                    tier,
                    recipe: tier.map(|_| RECIPE_VERSION),
                    ..NewWorld::new(name, kind)
                },
            )
            .unwrap()
    };
    let top = row(
        "zq-a",
        WorldKind::Adventure,
        Some(i64::from(u32::MAX)),
        Some(15),
    );
    assert_eq!(
        TierWorld::of_row(&top),
        Some(TierWorld::new(ZoneLevel::MAX, u32::MAX))
    );
    // A world without a tier, or with a seed no u32 holds, is none.
    for refused in [
        row("zq-b", WorldKind::Hub, Some(1), None),
        row("zq-c", WorldKind::Adventure, Some(1), None),
        row("zq-d", WorldKind::Adventure, Some(-1), Some(1)),
        row("zq-e", WorldKind::Adventure, Some(1 << 32), Some(2)),
        row("zq-f", WorldKind::Adventure, None, Some(3)),
    ] {
        assert_eq!(TierWorld::of_row(&refused), None, "{refused:?}");
    }
    let world = TierWorld::new(ZoneLevel::new(5).unwrap(), 9);
    assert_eq!(world.recipe, RECIPE_VERSION);
    assert_eq!(world.recipe().unwrap(), Recipe::newest(world.tier));
}

#[test]
fn each_tier_gets_its_own_seed_from_one_base() {
    for base in [0, 1, u64::MAX] {
        let seeds: BTreeSet<u32> = ZoneLevel::all()
            .map(|tier| TierWorld::seed_for(base, tier))
            .collect();
        assert_eq!(seeds.len(), 16, "{base}");
    }
    assert_eq!(
        TierWorld::seed_for(42, ZoneLevel::NOVICE),
        TierWorld::seed_for(42, ZoneLevel::NOVICE)
    );
    assert_ne!(
        TierWorld::seed_for(42, ZoneLevel::NOVICE),
        TierWorld::seed_for(43, ZoneLevel::NOVICE)
    );
}
