//! How many dungeons a hex draws, and how far apart they stand (the owner's 2026-12-04 rule).

use std::sync::Arc;

use libretrv_content::blueprint::BoundingBox;
use libretrv_content::dungeon::{Kit, KitKind, PieceShape};

use super::{MAP_RINGS, Refusal, far_apart, site_count, unit, weighted};
use crate::adventure::AdventureGround;
use crate::adventure::tests::made_up_kits_named;
use crate::adventure::tests::{ground, made_up_kits};
use crate::data::{Data, DungeonRow, SkullShares};
use crate::dungeons::{KitClass, Kits, PlacedDungeon};
use crate::worldgen::mix;
use crate::worlds::{Biome, ZoneLevel};
use crate::zones::Hex;

/// A row of `lairs` weights, a large dungeon at `large`, drawn `density` times.
fn row(lairs: Vec<f64>, large: f64, density: f64) -> DungeonRow {
    DungeonRow {
        lairs,
        recipe: None,
        large,
        from_tier: ZoneLevel::new(0).unwrap(),
        air: None,
        mobs: true,
        density,
        skulls: SkullShares::NONE,
        outposts: Vec::new(),
    }
}

/// The made-up room as every biome's kits: six lair designs 31 blocks across and a large hall
/// 121 across, so that a hex's lairs and its neighbours' crowd one another.
fn crowded() -> Kits {
    let rooms = made_up_kits();
    let sized = |name: &str, half: i32, kind: KitKind| {
        let mut kit = Kit::clone(&rooms.list()[0]);
        kit.name = name.into();
        kit.kind = kind;
        let bounds = BoundingBox {
            min: [-half, -1, -half],
            max: [half, 3, half],
        };
        let shape = PieceShape::clone(&kit.pieces[0].shape);
        kit.pieces[0].shape = Arc::new(PieceShape { bounds, ..shape });
        (kit, Biome::ALL.to_vec())
    };
    let mut kits: Vec<_> = ["den", "nook", "cell", "crypt", "lodge", "grotto"]
        .map(|name| sized(name, 15, KitKind::Lair))
        .into();
    kits.push(sized("hall", 60, KitKind::Dungeon));
    Kits::with_biomes(kits, Arc::clone(rooms.source()))
}

/// The dungeons standing in the hexes within the map's rings of `g`'s spawn, by hex.
fn standing(g: &AdventureGround) -> Vec<(Hex, Arc<PlacedDungeon>)> {
    (0..=MAP_RINGS)
        .flat_map(|ring| g.spawn_hex().ring(ring))
        .flat_map(|hex| {
            g.dungeons_of(hex)
                .iter()
                .map(move |d| (hex, Arc::clone(d)))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn no_two_dungeons_stand_within_the_gap_in_one_hex_or_two() {
    let gap = Data::builtin().tuning().dungeons.gap;
    // Hexes drawing five lair sites twice and a large dungeon at 0.6: more than fit.
    let g = ground(1, 77).with_dungeons(crowded());
    let g = g.with_placing(|rows, _| {
        for biome in Biome::ALL {
            rows.insert(biome, row(vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0], 0.3, 2.0));
        }
    });
    let found = standing(&g);
    assert!(found.len() >= 150, "{}", found.len());
    let mut across = 0;
    for (n, (hex, dungeon)) in found.iter().enumerate() {
        for (other_hex, other) in &found[n + 1..] {
            assert!(
                far_apart(dungeon, other, gap),
                "{} of {hex:?} and {} of {other_hex:?}",
                dungeon.kit.name,
                other.kit.name
            );
            across += usize::from(hex != other_hex && !far_apart(dungeon, other, gap + 10));
        }
    }
    // Hexes' dungeons stand that near across their borders, and the ranks decided between
    // dungeons drawn nearer: lairs and large dungeons gave way.
    assert!(across > 0);
    let hexes = || (0..=MAP_RINGS).flat_map(|ring| g.spawn_hex().ring(ring));
    let outranked: usize = hexes()
        .map(|hex| {
            g.refusals_of(hex)
                .get(&Refusal::Outranked)
                .copied()
                .unwrap_or(0)
        })
        .sum();
    assert!(outranked > 0);
    assert!(hexes().any(|hex| {
        g.large_sited(hex)
            .is_some_and(|large| g.gives_way(hex, &large))
    }));
}

#[test]
fn a_hex_draws_its_rows_sites_density_times() {
    let lairs = vec![0.5, 0.25, 0.25];
    let draws = |hex: u64| move |salt: u64| mix(hex ^ mix(salt));
    // Density 1 draws as the row alone does (the Sky Realm's count).
    for hex in 0..500 {
        let alone = weighted(&lairs, unit(draws(hex)(0x517E))) as u64;
        assert_eq!(site_count(&row(lairs.clone(), 0.0, 1.0), draws(hex)), alone);
    }
    // 2.5 draws two or three times, on average 2.5 times the row's 0.75 sites.
    let sites: Vec<u64> = (0..4_000)
        .map(|hex| site_count(&row(lairs.clone(), 0.0, 2.5), draws(hex)))
        .collect();
    let mean = sites.iter().sum::<u64>() as f64 / sites.len() as f64;
    assert!((mean - 1.875).abs() < 0.08, "{mean}");
    assert!(sites.iter().all(|&n| n <= 6));
}

/// Luminopolis' kami outposts (G6) stand in the Luminopolis zones of the worlds that hold them
/// and in no Data Spires zone of the same biome: a row's `lists` keeps them to its zones.
#[test]
fn the_kami_outposts_stand_in_luminopolis_alone() {
    // A Neon City lair by its name's word (kits.yaml `name_words`).
    let rooms = made_up_kits_named(&["luminopolis"]);
    let row = &Data::builtin().dungeon_row(Biome::NeonCity);
    // Each its own design, its plug moved off the lair's (`Kits::join`).
    let outposts = row.outposts.iter().map(|outpost| {
        let mut kit = Kit::clone(&rooms.list()[0]);
        let shape = PieceShape::clone(&kit.pieces[0].shape);
        let plug = libretrv_content::dungeon::Joint {
            pos: [0, 2, 0],
            ..shape.plug
        };
        kit.pieces[0].shape = Arc::new(PieceShape { plug, ..shape });
        (outpost.kit.clone(), kit, Biome::NeonCity)
    });
    let outposts = Kits::outposts(outposts.collect(), Arc::clone(rooms.source()));
    let (mut lumino, mut kami, mut spires) = (0, 0, 0);
    for tier in [12, 15] {
        let kits = rooms.clone().join(outposts.clone());
        let g = ground(tier, 0x5eed).with_dungeons(kits);
        for hex in (0..=MAP_RINGS).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
            let Some(zone) = g.zone_of(hex).map(|zone| &g.recipe().zones[zone]) else {
                continue;
            };
            let list = zone
                .official
                .map_or("", |official| official.dungeon_list.as_str());
            let luminopolis = list.ends_with("dungeonlist_neoncity_luminopolis");
            lumino += usize::from(luminopolis);
            spires += usize::from(zone.biome == Biome::NeonCity && !luminopolis);
            for dungeon in g.dungeons_of(hex).iter() {
                if dungeon.class == KitClass::Outpost {
                    assert!(luminopolis, "{hex:?}: {} in {list}", dungeon.kit.name);
                    kami += 1;
                }
            }
        }
    }
    assert!(
        lumino >= 10 && spires >= 1,
        "{lumino} Luminopolis, {spires} other"
    );
    assert!(kami >= 2, "{kami} kami outposts in {lumino} hexes");
}

#[test]
fn an_uplands_hex_stands_its_shroom_outposts_on_their_levels() {
    // The made-up room as the giantlands' lair and as its two outposts, the outposts' plug two
    // cells over their blueprints' origin.
    let rooms = made_up_kits_named(&["giantlands"]);
    let outpost = |name: &str| {
        let mut kit = Kit::clone(&rooms.list()[0]);
        let shape = PieceShape::clone(&kit.pieces[0].shape);
        let plug = libretrv_content::dungeon::Joint {
            pos: [0, 2, 0],
            ..shape.plug
        };
        kit.pieces[0].shape = Arc::new(PieceShape { plug, ..shape });
        (format!("shrine/giantlands/{name}"), kit, Biome::Giantlands)
    };
    let names = [
        "e_giantlands_outpost_shroom_topside",
        "e_giantlands_outpost_shroom_underside",
    ];
    let outposts = Kits::outposts(names.map(outpost).into(), Arc::clone(rooms.source()));
    let g = ground(15, 0xdead_beef).with_dungeons(rooms.join(outposts));
    let (mut hexes, mut tops, mut unders) = (0, 0, 0);
    for hex in (1..=8).flat_map(|ring| g.spawn_hex().ring(ring)) {
        let zone = g.zone_of(hex).map(|zone| &g.recipe().zones[zone]);
        let uplands = zone.is_some_and(|zone| zone.two_levels());
        hexes += usize::from(uplands);
        for dungeon in g.dungeons_of(hex).iter() {
            if dungeon.class != KitClass::Outpost {
                continue;
            }
            assert!(uplands, "{hex:?}: an outpost outside the Uplands");
            let top = dungeon.kit.name.ends_with("topside");
            // Each on its own level: the plates over 100, the floor under them.
            assert_eq!(dungeon.upper(), top, "{}", dungeon.kit.name);
            assert_eq!(dungeon.floor() > 100, top, "{:?}", dungeon.origin);
            // Its map record at its blueprint's origin (OBSERVED, 42 of 42).
            let [x, y, z] = dungeon.origin;
            let turned = dungeon.layout.placed[0].offset;
            assert_eq!(dungeon.record_spot(), [x + turned[0], y - 2, z + turned[2]]);
            (tops, unders) = (tops + usize::from(top), unders + usize::from(!top));
        }
    }
    // About a quarter of the hexes stand one on the plates and half one on the floor; a point
    // the ground refuses leaves a few out.
    assert!(hexes >= 12, "{hexes} Uplands hexes");
    assert!(
        tops >= 1 && tops * 4 <= hexes + 4,
        "{tops} topside of {hexes}"
    );
    assert!(
        unders * 4 >= hexes && unders * 2 <= hexes + 4,
        "{unders} underside of {hexes}"
    );
}
