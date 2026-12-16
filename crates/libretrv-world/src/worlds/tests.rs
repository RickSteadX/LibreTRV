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
        for version in 1..=RECIPE_VERSION {
            let recipe = Recipe::of(tier, version).unwrap();
            assert_eq!(recipe.validate(), Ok(()), "{tier} version {version}");
            assert!(recipe.zones.iter().all(|zone| zone.level == tier));
        }
        let recipe = Recipe::newest(tier);
        assert_eq!(Recipe::of(tier, RECIPE_VERSION), Ok(recipe.clone()));
        assert_eq!((recipe.version, recipe.tier), (RECIPE_VERSION, tier));
        // The official world's grid and list: the sea ring at 30, players on ring 8.
        let data = official::AdventureWorlds::builtin();
        assert_eq!(recipe.zones.len(), data.zones(tier).count(), "{tier}");
        assert_eq!((recipe.hex_size, recipe.jitter_factor), ([115.0; 2], 0.85));
        assert_eq!((recipe.noise_scale, recipe.ring_random), ([300.0; 2], true));
        assert_eq!(recipe.zones[0].rule, ZoneRule::new(Placement::Ring, 30, 30));
        assert_eq!(recipe.layout().cell_seeds, CellSeeds::Integer);
    }
    assert_eq!(
        Recipe::of(ZoneLevel::NOVICE, RECIPE_VERSION + 1),
        Err(RecipeError::UnknownVersion {
            tier: ZoneLevel::NOVICE,
            version: RECIPE_VERSION + 1
        })
    );
}

#[test]
fn a_world_keeps_the_recipe_of_its_version() {
    // Version 1: every biome of weight 2, no two-level biome.
    for tier in ZoneLevel::all() {
        let old = Recipe::of(tier, 1).unwrap();
        assert_eq!(old.version, 1);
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
        // Version 3 makes version 2's biomes but the radiant ruins, in their order.
        let third = Recipe::of(tier, 3).unwrap();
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
        assert_eq!(biomes(&third), kept, "{tier}");
        // Their players arrive at the origin, in a starting zone of trvd's own.
        assert_eq!(
            (third.spawn(7), third.spawn_hex(7)),
            ([0.0, 0.0], Hex::ORIGIN)
        );
        let start = &third.zones[1];
        assert_eq!((start.role, start.name), (ZoneRole::Start, START_OBJECTIVE));
        assert_eq!(
            (start.tags.as_slice(), start.key()),
            (&START_TAGS[..], "adventure/start".to_owned())
        );
    }
}

#[test]
fn a_zone_shows_its_official_template() {
    let recipe = Recipe::newest(ZoneLevel::new(2).unwrap());
    let edge = &recipe.zones[0];
    assert_eq!((edge.role, edge.biome), (ZoneRole::Edge, Biome::Sea));
    assert_eq!(edge.name, "$Objective_SeaofRegret");
    assert_eq!(edge.key(), "adventure/seaofregret");
    assert_eq!(edge.biome_path(), "biome/endoftheworld");
    assert_eq!(edge.look().lighting, "prefabs/zonelighting/forest");
    assert!(!edge.on_map());
    // Elite's starting zones: the Cursed Vale's, with its outpost.
    let start = recipe
        .zones
        .iter()
        .find(|zone| zone.role == ZoneRole::Start)
        .unwrap();
    assert_eq!(start.key(), "adventure/undead_cursedvale_startingzone");
    assert_eq!(
        (start.biome, start.outpost()),
        (Biome::Undead, Some("death"))
    );
    assert_eq!(start.tags, ["undead", official::STARTING_TAG]);
    let tundra = recipe
        .zones
        .iter()
        .find(|zone| zone.biome == Biome::Tundra)
        .unwrap();
    assert_eq!(tundra.name, "$Objective_Permafrost");
    let look = tundra.look();
    assert_eq!(look.weather.as_deref(), Some("prefabs/zonefx/snow"));
    assert_eq!(
        (look.sprite, look.music.as_str()),
        (24, "Set_State_mus_biome_03")
    );
    assert_eq!(tundra.official.unwrap().loot, ["LootTable_Biome_Tundra"]);
    assert!(
        tundra
            .layers
            .iter()
            .all(|layer| layer.starts_with("biome/gen/"))
    );
    // Every adventure biome its own name and colour; every land biome its own biome sprite (the
    // exe's 18 to 35), the sea the field's default. The Sky Realm's take the Radiant Ruins' name
    // and sprite, each with its own colour (OBSERVED); an adventure2 world's show their zones'
    // looks (data/adventure2).
    let adventure: Vec<Biome> = (Biome::ALL.into_iter())
        .filter(|b| !b.is_sky() && !b.is_adventure2())
        .collect();
    let names: BTreeSet<&str> = adventure
        .iter()
        .map(|biome| biome.row().look.objective.as_str())
        .collect();
    let colours: BTreeSet<u32> = (Biome::ALL.iter())
        .filter(|biome| !biome.is_adventure2())
        .map(|biome| biome.row().look.colour)
        .collect();
    let land = &adventure[1..];
    let sprites: BTreeSet<i32> = land.iter().map(|biome| biome.row().look.sprite).collect();
    assert_eq!(
        (names.len(), colours.len(), sprites.len()),
        (
            adventure.len(),
            Biome::ALL.len() - Biome::EVERDARK.len() - Biome::DROWNED.len(),
            land.len()
        )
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

#[test]
fn a_live_event_swaps_its_layers_in() {
    let recipe = Recipe::newest(ZoneLevel::new(8).unwrap());
    let live = ["turkeytopia", "wild_mana_dragon", "zq_none"].map(str::to_owned);
    let lively = recipe.clone().with_events(&live);
    let path = |name: &str| format!("biome/gen/{name}");
    let has = |zone: &ZoneRecipe, name: &str| zone.layers.contains(&path(name).as_str());
    let field = |recipe: &Recipe| -> Vec<ZoneRecipe> {
        let key = "adventure/dragon_volcanicfields";
        recipe
            .zones
            .iter()
            .filter(|z| z.official.unwrap().key == key)
            .cloned()
            .collect()
    };
    for (base, event) in field(&recipe).iter().zip(&field(&lively)) {
        assert_eq!(base.key(), "adventure/dragon_volcanicfields");
        assert!(has(base, "dragon_spawns") && has(base, "fishingpools_lava"));
        assert!(has(base, "mana_dragon_inactive") && !has(base, "mana_active"));
        // The event's key, its spawns and no lava pools; the mana in.
        assert_eq!(event.key(), "adventure/dragon_volcanicfields_turkeytopia");
        assert!(has(event, "dragon_turkeytopia_spawns") && !has(event, "dragon_spawns"));
        assert!(!has(event, "fishingpools_lava") && has(event, "mana_active"));
        assert_eq!(event.layers.len(), base.layers.len() - 1);
    }
    // The starting zones keep their spawns (OBSERVED).
    let start = lively
        .zones
        .iter()
        .find(|zone| zone.role == ZoneRole::Start)
        .unwrap();
    assert!(has(start, "dragon_spawns") && start.key_suffix.is_empty());
    assert_eq!(recipe.clone().with_events(&[]), recipe);
}

/// Seeds of every kind: small, with the top bit, all ones.
const SEEDS: [u32; 6] = [0, 1, 77, 0x8000_0000, 0xdead_beef, u32::MAX];

#[test]
fn a_zone_takes_its_paths_row_where_the_official_ground_differs() {
    // Every path row names a path of the official zones, with its family's biome.
    let paths: BTreeSet<String> = (ZoneLevel::all().flat_map(|level| Recipe::newest(level).zones))
        .filter_map(|zone| Some(zone.official?.path.rsplit('/').next()?.to_owned()))
        .collect();
    for (key, biome, _) in BiomeGen::paths() {
        assert!(paths.contains(key), "{key}");
        assert_eq!(Biome::of_official_path(key), Some(biome), "{key}");
    }
    // Uber 4's swamp keeps the dinosaurs' row, its Primal Preserve takes its own, dirt for its
    // floor; each seeds its noises by its own name.
    let recipe = Recipe::newest(ZoneLevel::new(7).unwrap());
    let zone = |key: &str| recipe.zones.iter().find(|zone| zone.key() == key).unwrap();
    let (swamp, forest) = (
        zone("adventure/dinosaur_swamplands"),
        zone("adventure/dinosaur_forest"),
    );
    assert_eq!((swamp.biome, forest.biome), (Biome::Dino, Biome::Dino));
    assert!(std::ptr::eq(swamp.row(), Biome::Dino.row()));
    assert_eq!(forest.row().ground.surface.kind, 1);
    assert_eq!(
        (swamp.row_name(), forest.row_name()),
        ("dino", "dinosaur_forest_01")
    );
    // A path row takes what it leaves out from its family's: the forest's look and its stone.
    assert_eq!(forest.row().look, Biome::Dino.row().look);
    assert_eq!(forest.row().ground.stone, Biome::Dino.row().ground.stone);
}

#[test]
fn players_arrive_on_a_starting_hex_of_ring_8() {
    let mut drawn = BTreeSet::new();
    for tier in ZoneLevel::all() {
        let recipe = Recipe::newest(tier);
        for seed in SEEDS.into_iter().chain(1000..1010) {
            let hex = recipe.spawn_hex(seed);
            assert_eq!(hex.distance(Hex::ORIGIN), 8, "{tier} seed {seed:#x}");
            drawn.insert((hex.q, hex.r));
            // The spawn lies in its hex's cell, a starting zone's.
            let [x, z] = recipe.spawn(seed);
            let layout = TierWorld::new(tier, seed).layout().unwrap();
            assert_eq!(layout.cell_at(x, z), hex);
            let zone = &recipe.zones[layout.zone_at(x, z).unwrap()];
            assert_eq!(
                (zone.role, zone.rule.placement),
                (ZoneRole::Start, Placement::Fixed)
            );
        }
    }
    // The draw reaches each of the six.
    assert_eq!(drawn.len(), 6);
}

#[test]
fn the_sea_rings_the_land_and_the_featured_biome_rings_the_start() {
    // Novice's highlands, Uber 3's Neon City, Uber 9's mixed eight.
    for (tier, featured) in [
        (0, Some(Biome::Highlands)),
        (6, Some(Biome::NeonCity)),
        (12, None),
    ] {
        let tier = ZoneLevel::new(tier).unwrap();
        let recipe = Recipe::newest(tier);
        for seed in SEEDS {
            let layout = ZoneLayout::new(&recipe.layout(), seed);
            let (mut ringed, mut featured_hexes) = (0, 0);
            for d in 0..33 {
                let hexes = if d == 0 {
                    vec![Hex::ORIGIN]
                } else {
                    Hex::ORIGIN.ring(d)
                };
                for hex in hexes {
                    let zone = &recipe.zones[layout.zone_of(hex).unwrap()];
                    assert_eq!(zone.role == ZoneRole::Edge, d >= 30, "{tier} {hex:?}");
                    let fixed = zone.rule.placement == Placement::Fixed;
                    assert_eq!(zone.role == ZoneRole::Start, fixed, "{tier} {hex:?}");
                    if (7..=9).contains(&d) && !fixed {
                        ringed += 1;
                        featured_hexes += usize::from(Some(zone.biome) == featured);
                    }
                }
            }
            // OBSERVED: 83 to 100 % of rings 7 to 9 are the featured biome's (the port gives
            // Novice 84 to 100 %, Uber 3 68 to 89 % over 46 seeds).
            if featured.is_some() {
                assert!(featured_hexes * 3 >= ringed * 2, "{tier} seed {seed:#x}");
            }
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
    // The edge: none, two, not one ring, inside the starting hexes.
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
        with(&|r| r.zones[0].rule = ZoneRule::new(Placement::Ring, 8, 8)),
        Err(RecipeError::Edge)
    );
    // The starting hexes: none on the arrival ring, two on one hex, one not fixed.
    assert_eq!(with(&|r| r.arrival_ring = Some(5)), Err(RecipeError::Start));
    let start = base
        .zones
        .iter()
        .position(|zone| zone.role == ZoneRole::Start)
        .unwrap();
    assert_eq!(
        with(&|r| r.zones[start + 1].rule = r.zones[start].rule),
        Err(RecipeError::Fixed { zone: start + 1 })
    );
    assert_eq!(
        with(&|r| r.zones[start].rule.placement = Placement::Weighted),
        Err(RecipeError::Weight { zone: start })
    );
    let weighted = (base.zones.iter())
        .position(|zone| zone.rule.placement == Placement::Weighted)
        .unwrap();
    assert_eq!(
        with(&|r| r.zones[weighted].rule.a = 0),
        Err(RecipeError::Weight { zone: weighted })
    );
    assert_eq!(
        with(&|r| {
            for zone in &mut r.zones {
                if zone.rule.placement == Placement::Weighted {
                    zone.rule.b += 3;
                }
            }
        }),
        Err(RecipeError::Gap { distance: 0 })
    );
    assert_eq!(
        with(&|r| r.zones[weighted].name = "$Zq_name"),
        Err(RecipeError::Asset { zone: weighted })
    );
    assert_eq!(
        with(&|r| r.zones[weighted].level = ZoneLevel::MAX),
        Err(RecipeError::Asset { zone: weighted })
    );
    assert_eq!(
        with(&|r| r.zones[weighted].rule.placement = Placement::Scattered),
        Err(RecipeError::Placement { zone: weighted })
    );
    // trvd's own recipes keep their starting region.
    let mut old = Recipe::of(ZoneLevel::new(1).unwrap(), 3).unwrap();
    old.zones[3].rule.a = 5;
    assert_eq!(old.validate(), Err(RecipeError::Start));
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
