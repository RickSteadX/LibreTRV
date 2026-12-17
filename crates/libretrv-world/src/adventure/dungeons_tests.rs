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

/// U3 test 3: a hex holds a Large by its zone's flags and its parity alone, on its square's centre.
#[test]
fn the_large_rule_reads_the_zones_flags() {
    use super::gem::{LargeFlags, holds_large, square_centre};
    let flags = |weighted, f22, listed| LargeFlags {
        weighted,
        f22,
        listed,
    };
    // Six zones a band of q: two that hold Larges (the second of f21 0, which the rule does not
    // read), one of f22 1, a fixed one, one whose list has no Large row, and a ring's.
    let zones = [
        flags(true, 2, true),
        flags(true, 2, true),
        flags(true, 1, true),
        flags(false, 2, true),
        flags(true, 2, false),
        flags(false, 1, false),
    ];
    let mut held = Vec::new();
    for q in 0..6 {
        for r in 0..6 {
            if holds_large(Hex::new(q, r), zones[q as usize]) {
                held.push((q, r));
            }
        }
    }
    assert_eq!(held, [(1, 1), (1, 3), (1, 5)]);
    let more: Vec<i32> = (-3..3)
        .filter(|&r| holds_large(Hex::new(-1, r), zones[0]))
        .collect();
    assert_eq!(more, [-3, -1, 1]);
    // OBSERVED: the c4 seed's (-3,-1) and (-3,1), their sites' squares' centres.
    assert_eq!(square_centre([-1001.3, -170.9]), [-960, -192]);
    assert_eq!(square_centre([-801.0, 255.9]), [-832, 192]);
}

/// The Drowned World of the raw seed `seed`, at Uber 9 (zone level 12).
fn drowned(seed: u32) -> AdventureGround {
    let key = crate::worlds::WorldKey::of("drowned").unwrap();
    let world = crate::worlds::TierWorld::adventure2(key, ZoneLevel::new(12).unwrap(), seed);
    AdventureGround::new(world, crate::adventure::tests::template()).unwrap()
}

/// The three seeds captured: c6, c4 and c1101a (notes/water/gap-2-10.md section 1).
const C6: u32 = 2_832_657_604;
const C4: u32 = 2_058_216_969;
const C1101A: u32 = 865_423_899;

/// D10 test 1: the seed alone sets the Larges' and the dragon lair's columns, the start pad's
/// plug, and the lairs' anchors (OBSERVED, notes/water/gap-1-4.md section 5, gap-2-10 section 2).
#[test]
fn a_drowned_worlds_structures_stand_where_its_seed_says() {
    type Larges = &'static [((i32, i32), [i32; 2])];
    let observed: [(u32, Larges); 2] = [
        (
            C6,
            &[
                ((-5, -1), [-1600, -192]),
                ((-7, -1), [-2240, -192]),
                ((-7, -3), [-2496, -832]),
                ((-5, -7), [-2496, -1728]),
            ],
        ),
        (
            C4,
            &[
                ((-3, -1), [-960, -192]),
                ((-3, 1), [-832, 192]),
                ((-5, 5), [-704, 1216]),
                ((-7, 7), [-960, 1856]),
                ((-7, 9), [-704, 2368]),
                ((-9, 11), [-1088, 2752]),
                ((-9, 13), [-832, 3392]),
                ((-9, 15), [-448, 3776]),
            ],
        ),
    ];
    for (seed, larges) in observed {
        let g = drowned(seed);
        for &((q, r), at) in larges {
            assert_eq!(
                g.gem_large_column(Hex::new(q, r)),
                Some(at),
                "{seed} ({q},{r})"
            );
        }
        let even = (1..=8)
            .flat_map(|ring| Hex::ORIGIN.ring(ring))
            .filter(|h| h.q % 2 == 0);
        assert!(
            even.into_iter()
                .all(|hex| g.gem_large_column(hex).is_none())
        );
    }
    for (seed, plug) in [
        (C6, [-1216, 101, -64]),
        (C4, [-1088, 101, -64]),
        (C1101A, [-1216, 101, 64]),
    ] {
        let g = drowned(seed);
        let [x, z] = g.spawn_column();
        assert_eq!([x, g.plateau() + 1, z], plug, "{seed}");
    }
    let g = drowned(C6);
    assert_eq!(g.gem_dragon_column(Hex::new(-4, -9)), Some([-2496, -2368]));
    // Every anchor on its ring, 26 or more inside its hex's straight cell.
    let rules = &g.gem_rules().unwrap().lairs;
    let mut anchors = 0;
    for hex in (1..=4).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
        for n in 0..64_u64 {
            let words = [0, 1, 2].map(|k| mix(n * 3 + k));
            let Some([x, z]) = g.gem_anchor(hex, rules, words) else {
                continue;
            };
            anchors += 1;
            let [px, pz] = [x, z].map(|v| v as f32 + 0.5);
            assert!(super::gem::on_ring(rules.ring, [x, z]), "{x},{z}");
            assert_eq!(g.layout().cell_at(px, pz), hex);
            assert!(g.layout().border_distance(hex, px, pz) >= 26.0);
        }
    }
    assert!(anchors > 100, "{anchors}");
}

/// The kits of a gem world: `TRV_DUNGEONS`' large dungeons, `TRV_DUNGEON_ARCHIVE`'s lairs and
/// pads (its poi folder); `None` where either is not set.
fn gem_kits() -> Option<(Kits, super::super::shrines::ShrinePads)> {
    use libretrv_content::dungeon::{KitLimits, load_archive, load_kits};
    let (Some(dungeons), Some(archive)) = (
        std::env::var_os("TRV_DUNGEONS"),
        std::env::var_os("TRV_DUNGEON_ARCHIVE"),
    ) else {
        eprintln!("TRV_DUNGEONS or TRV_DUNGEON_ARCHIVE is not set: skipped");
        return None;
    };
    let limits = KitLimits::DEFAULT;
    let files = || Arc::new(crate::dungeons::FilePieces::new(limits));
    let (large, _) = load_kits(std::path::Path::new(&dungeons), &limits).unwrap();
    let kinds = &crate::data::KitData::builtin().kinds;
    let (lairs, _) = load_archive(std::path::Path::new(&archive), kinds, &limits).unwrap();
    let kits = Kits::new(large, files(), &[]).join(Kits::archive(lairs, files(), &[]));
    let data = &crate::data::KitData::builtin().spawn_shrines;
    let path = std::path::Path::new(&archive);
    let (pads, failed) = super::super::shrines::ShrinePads::load(path, data, &limits);
    assert!(failed.is_empty(), "{failed:?}");
    Some((kits, pads))
}

/// U3 tests 1, 2 and 4 (archive): thorvianmound's record and quest box, thor_crypt's boss room,
/// the pads' records and beams (OBSERVED, notes/sky/gap-1-1.md sections 2 and 7, gap-1-6 section
/// 3.8; FACT, the blueprints).
#[test]
fn an_adventure2_kits_record_box_and_beam_are_its_blueprints() {
    use super::super::shrines::beam_rise;
    use crate::dungeons::assemble;
    let Some((kits, pads)) = gem_kits() else {
        return;
    };
    // The Skylands' (-5,3): T1 at (-1088, 95, 704).
    let mound = kits.named("thorvianmound").unwrap();
    let layout = (0..64)
        .filter_map(|seed| assemble(mound, seed))
        .find(|layout| layout.placed[0].turns == 1)
        .unwrap();
    let placed = PlacedDungeon::new(Arc::clone(mound), layout, [-1088, 95, 704]);
    assert_eq!(placed.union_box(), ([-1149, 45, 642], [-1031, 170, 765]));
    assert_eq!(placed.with_box_record().record_spot(), [-1090, 107, 703]);
    // thor_crypt's [Peice6] is no piece: it draws its boss room.
    let crypt = kits.named("lair/undead/thor_crypt").unwrap();
    assert!(crypt.skipped.is_empty(), "{:?}", crypt.skipped);
    let names = |seed| {
        let layout = assemble(crypt, seed).unwrap();
        let parts = layout.placed.into_iter();
        parts
            .map(|p| crypt.pieces[p.piece].shape.name.clone())
            .collect::<Vec<_>>()
    };
    assert!((0..8).all(|seed| names(seed).contains(&"thor_crypt_boss_room".to_owned())));
    // The islands pad at turn 2, its blueprint's origin at (-1088, 89, 64), its plug 5 over it:
    // its record origin + (-1, 22, -1), its beam 25 over its plug; the Highlands pad's 27.
    let islands = pads.kit("shrine/islands/spawn_pad_01").unwrap();
    let plug = super::gem::lone_layout(islands, 2).unwrap();
    let pad = PlacedDungeon::new(Arc::clone(islands), plug, [-1088, 94, 64]);
    assert_eq!(pad.with_box_record().record_spot(), [-1089, 111, 63]);
    assert_eq!(beam_rise(islands, pads.source().as_ref()), 25);
    let highlands = pads.kit("shrine/highlands/spawn_pad_01").unwrap();
    assert_eq!(beam_rise(highlands, pads.source().as_ref()), 27);
}

/// D10 tests 2 to 5 (archive): the Larges and lairs on the sea at 101 (on land over it, at their
/// ground's middle top), lairs' records apart and the isles' at their pins, the outposts' rules,
/// the start pad's fake air, and the entry's records.
#[test]
fn a_drowned_worlds_structures_keep_its_rules() {
    use crate::dungeons::FAKE_AIR;
    let Some((kits, pads)) = gem_kits() else {
        return;
    };
    // OBSERVED record heights of the isles' lairs on the sea (notes/water/gap-1-4.md section 6).
    let pins: [(&str, [i32; 2]); 11] = [
        ("qbthulhu_shrine", [78, 78]),
        ("lighthouse", [78, 78]),
        ("palmtreeisland", [77, 77]),
        ("shackisland", [86, 86]),
        ("skullisland", [87, 87]),
        ("sandcastle", [90, 91]),
        ("davyjones", [91, 92]),
        ("anchor", [95, 97]),
        ("turtle_small", [101, 101]),
        ("turtleisland", [111, 111]),
        ("treasurechest", [111, 111]),
    ];
    for seed in [C6, C4] {
        let g = drowned(seed)
            .with_shrines(&pads)
            .with_dungeons(kits.clone());
        let mut counts = [0; 3];
        for hex in (0..=6).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
            let found = g.dungeons_of(hex);
            let lairs = found.iter().filter(|d| d.class == KitClass::Lair);
            let records: Vec<[i32; 3]> = lairs.clone().map(|d| d.record_spot()).collect();
            for (a, b) in records
                .iter()
                .enumerate()
                .flat_map(|(i, a)| records[i + 1..].iter().map(move |b| (a, b)))
            {
                assert!(f64::from(a[0] - b[0]).hypot(f64::from(a[2] - b[2])) >= 33.0);
            }
            // A dragon lair stands buried in its ground, alone in its hex.
            let afloat = g.gem_dragon_column(hex).is_none();
            // Ships ride 101 to 103 and props on their ground (their own tests).
            for d in found.iter().filter(|d| afloat && !d.class.unmapped()) {
                assert!(d.origin[1] >= 101, "{} {hex:?} {}", d.kit.name, d.origin[1]);
                match d.class {
                    KitClass::Large => counts[0] += 1,
                    KitClass::Lair => counts[1] += 1,
                    _ => counts[2] += 1,
                }
            }
            for lair in lairs.filter(|lair| lair.origin[1] == 101) {
                let name = lair.kit.name.rsplit('/').next().unwrap();
                if let Some(&(_, [low, high])) = pins.iter().find(|(kit, _)| *kit == name) {
                    let y = lair.record_spot()[1];
                    assert!((low..=high).contains(&y), "{name} {y}");
                }
            }
            for outpost in found.iter().filter(|d| d.class == KitClass::Outpost) {
                assert_eq!(outpost.record_spot()[1], 98);
                assert!((1..=4).contains(&g.zone_of(hex).unwrap()));
            }
        }
        assert!(counts[0] >= 8 && counts[1] >= 60, "{counts:?}");
        if seed == C6 {
            // The sea dragon's lair: `_base_pinzo` alone, its record the box's centre, 23 under
            // its plug (OBSERVED: plug y 64, record (-2496, 41, -2370); the blueprint 91 x 51 x
            // 91).
            let found = g.dungeons_of(Hex::new(-4, -9));
            let [lair] = &found[..] else {
                panic!("{found:?}")
            };
            let shape = &lair.kit.pieces[0].shape;
            assert!(shape.name.ends_with("_base_pinzo"), "{}", shape.name);
            let (low, high) = lair.union_box();
            let size: Vec<i32> = (0..3).map(|a| high[a] - low[a]).collect();
            assert_eq!(size, [91, 51, 91]);
            let ([x, y, z], record) = (lair.origin, lair.record_spot());
            assert_eq!(([x, z], record[1] - y), ([-2496, -2368], -23));
            // On the map as a Large once a player comes near (OBSERVED: its record 250 away).
            let near = g.dungeons_near(x, z);
            assert!(near.iter().any(|(_, d)| d.kit.name == lair.kit.name));
        }
        // Flakbeard has no lair (the owner, 2026-12-17): the zone named for him, on the sea
        // dragon's ground, stands no Large, its isle layers' lairs and ships alone.
        let mut flakbeards = 0;
        for hex in (0..=15).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
            let zone = g.zone_of(hex).map(|zone| &g.recipe().zones[zone]);
            if zone.is_none_or(|zone| zone.biome != Biome::FloodDragonlair)
                || g.gem_dragon_column(hex).is_some()
            {
                continue;
            }
            flakbeards += 1;
            let found = g.dungeons_of(hex);
            let large = found.iter().find(|d| d.class == KitClass::Large);
            assert!(
                large.is_none(),
                "{seed} {hex:?}: {:?}",
                large.map(|d| &d.kit.name)
            );
        }
        assert!(flakbeards > 0, "{seed}");
        // A hex's outposts a Poisson draw of its zone's rate: two at times (OBSERVED (-8,9)).
        assert_eq!(super::gem::poisson(0.67, 0.95), 2);
        // The start pad: its record the box's centre, its carves fake air in one plane.
        let start = &g.shrines()[0];
        let [x, y, z] = start.dungeon.origin;
        assert_eq!(start.record_spot(), [x, y + 20, z - 2]);
        let cells = start.dungeon.cells(pads.source().as_ref(), true).unwrap();
        let fake = cells.of_kind(0);
        let fake: Vec<&[i32; 3]> = (fake.iter())
            .filter(|&&[x, y, z]| cells.at(x, y, z) == Some(Some(FAKE_AIR)))
            .collect();
        assert_eq!(fake.len(), 834);
        assert!(fake.iter().all(|at| at[1] == 143));
        assert!(cells.of_kind(57).is_empty());
        // The entry lists only the records of the cells it reveals; the rest come as a player
        // walks.
        let [sx, sz] = g.spawn_column().map(|v| v as f32 + 0.5);
        let mapped = g.mapped_dungeons();
        let entry = |[x, _, z]: [i32; 3]| crate::explored::in_entry_disc([sx, 0.0, sz], x, z);
        assert!(mapped.iter().all(|(_, d)| entry(d.record_spot())));
        let near = g.dungeons_near(sx as i32, sz as i32);
        assert!(!near.is_empty());
        assert!(near.iter().all(|(_, d)| !entry(d.record_spot())));
    }
}

/// D13b test 1 (archive): the c4 seed's trader ships, each on its ring anchor at the sea (101),
/// apart, in an isle hex but the odd/odd ones, its merchants at their pinned offsets, and none on
/// the map; ship_vendor's hulls in thirds, a base_03 holding its capacitor (OBSERVED,
/// notes/water/ships-traders.md section 4, gap-2-5 section 3).
#[test]
fn a_drowned_worlds_trader_ships_stand_on_the_ring_with_their_merchants() {
    use crate::dungeons::{assemble, turn};
    let g = drowned(C4);
    let rules = g
        .gem_rules()
        .unwrap()
        .ships
        .clone()
        .expect("its ships' rules");
    let Some((kits, pads)) = gem_kits() else {
        return;
    };
    let plus = |[x, y, z]: [i32; 3], [a, b, c]: [i32; 3]| [x + a, y + b, z + c];
    let cell = |object: &crate::ObjectSpec| [object.cell.x, object.cell.y, object.cell.z];
    let hull = |ship: &PlacedDungeon| {
        let piece = ship.layout.placed[0].piece;
        ship.kit.pieces[piece].shape.name.clone()
    };
    // The hulls in thirds (base_03 by data/kits.yaml's pieces_added); base_03's capacitor.
    let vendor = kits.named("lair/isletreasure/ship_vendor").unwrap();
    let mut thirds = std::collections::BTreeMap::new();
    let mut base_03 = None;
    for seed in 0..300 {
        let layout = assemble(vendor, seed).unwrap();
        let ship = PlacedDungeon::new(Arc::clone(vendor), layout, [0, 101, 0]);
        *thirds.entry(hull(&ship)).or_insert(0) += 1;
        if hull(&ship) == "ship_base_03_template" {
            base_03 = Some(ship);
        }
    }
    assert!(
        thirds.len() == 3 && thirds.values().all(|&n| (70..=130).contains(&n)),
        "{thirds:?}"
    );
    let ship = base_03.unwrap();
    let objects = ship.objects(kits.source().as_ref()).unwrap();
    let capacitor = (objects.iter())
        .find(|o| o.path.ends_with("wings_neon/capacitor_interactive"))
        .expect("its capacitor");
    let turns = ship.layout.placed[0].turns;
    assert_eq!(
        cell(capacitor),
        plus(ship.origin, turn([-10, 5, -12], turns))
    );

    let g = g.with_shrines(&pads).with_dungeons(kits.clone());
    let mut ships = Vec::new();
    for hex in (0..=10).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
        let found = g.dungeons_of(hex);
        let here: Vec<_> = (found.iter())
            .filter(|d| d.class == KitClass::Ship)
            .cloned()
            .collect();
        for (i, a) in here.iter().enumerate() {
            for b in &here[i + 1..] {
                let apart = f64::from(a.origin[0] - b.origin[0])
                    .hypot(f64::from(a.origin[2] - b.origin[2]));
                assert!(apart >= f64::from(rules.anchors.spacing), "{hex:?} {apart}");
            }
        }
        ships.extend(here.into_iter().map(|ship| (hex, ship)));
    }
    assert!(ships.len() >= 4, "{}", ships.len());
    let afloat = ships.iter().filter(|(_, s)| s.origin[1] == 101).count();
    assert!(afloat * 4 >= ships.len() * 3, "{afloat} of {}", ships.len());
    let (mut wonders, mut merchants) = (0, 0);
    for (hex, ship) in &ships {
        let [x, y, z] = ship.origin;
        assert!(super::gem::on_ring(rules.anchors.ring, [x, z]), "{x},{z}");
        assert!((101..=103).contains(&y), "{hex:?} {y}");
        assert!(
            !(hex.q.rem_euclid(2) == 1 && hex.r.rem_euclid(2) == 1),
            "{hex:?}"
        );
        let zone = &g.recipe().zones[g.zone_of(*hex).unwrap()];
        assert!(zone.layers.contains(&"biome/gen/lair_isletreasure_vendor"));
        let pins: &[(&str, [i32; 3])] = match hull(ship).as_str() {
            "ship_wonder" => &[("wondertrove", [-4, 6, -5]), ("wonderfragment", [4, 6, -5])],
            "ship_base_01_template" => &[("shippirate", [0, 8, 6])],
            _ => &[("shippirate", [-6, 10, 5])],
        };
        wonders += usize::from(hull(ship) == "ship_wonder");
        let objects = g.dungeon_objects(ship).unwrap();
        let turns = ship.layout.placed[0].turns;
        for (name, pin) in pins {
            let merchant = (objects.iter())
                .find(|o| o.path.starts_with("npc/merchant_") && o.path.contains(name))
                .unwrap_or_else(|| panic!("{} {name}: {objects:?}", ship.kit.name));
            assert_eq!(
                cell(merchant),
                plus(ship.origin, turn(*pin, turns)),
                "{name}"
            );
            merchants += 1;
        }
        let near = g.dungeons_near(x, z);
        assert!(near.iter().all(|(_, d)| d.class != KitClass::Ship));
    }
    assert!(
        wonders > 0 && wonders < ships.len(),
        "{wonders} of {}",
        ships.len()
    );
    assert!(merchants > ships.len());
    assert!(
        g.mapped_dungeons()
            .iter()
            .all(|(_, d)| d.class != KitClass::Ship)
    );
}

/// D13a test 2 (archive): the c4 and c6 seeds' UGC props, each of its zone's props layer, on a
/// ring anchor 26 or more inside its hex's cell, 106 or more from a Large's square's centre and 32
/// or more from any record, its lowest layer at the median top around it, and none on the map
/// (OBSERVED, notes/water/gap-2-5.md section 6).
#[test]
fn a_drowned_worlds_props_keep_off_the_larges_and_the_records() {
    let Some((kits, pads)) = gem_kits() else {
        return;
    };
    let (mut props, mut shallow) = (0, 0);
    for seed in [C4, C6] {
        let g = drowned(seed)
            .with_shrines(&pads)
            .with_dungeons(kits.clone());
        let rules = g
            .gem_rules()
            .unwrap()
            .props
            .clone()
            .expect("its props' rules");
        for hex in (0..=10).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
            let found = g.dungeons_of(hex);
            for prop in found.iter().filter(|d| d.class == KitClass::Prop) {
                let [x, y, z] = prop.origin;
                assert!(super::gem::on_ring(rules.anchors.ring, [x, z]), "{x},{z}");
                let [px, pz] = [x, z].map(|v| v as f32 + 0.5);
                assert_eq!(g.layout().cell_at(px, pz), hex);
                assert!(g.layout().border_distance(hex, px, pz) >= 26.0);
                for near in hex.within_two() {
                    if let Some([cx, cz]) = g.gem_large_column(near) {
                        assert!((x - cx).abs().max((z - cz).abs()) >= 106, "{hex:?} {x},{z}");
                    }
                    for d in g.dungeons_of(near).iter().filter(|d| !d.class.unmapped()) {
                        let [rx, _, rz] = d.record_spot();
                        let apart = f64::from(rx - x).hypot(f64::from(rz - z));
                        assert!(apart >= 32.0, "{hex:?} {} {apart}", d.kit.name);
                    }
                }
                let zone = &g.recipe().zones[g.zone_of(hex).unwrap()];
                let listed = |layer: &&str| {
                    (rules.layers.get(*layer)).is_some_and(|pool| pool.contains_key(&prop.kit.name))
                };
                assert!(zone.layers.iter().any(listed), "{}", prop.kit.name);
                let mut tops: Vec<i32> = (g.rings_of(prop, &[2]).into_iter())
                    .map(|[x, z]| g.sea_top(x, z))
                    .collect();
                tops.sort_unstable();
                let (low, _) = prop.layout.bounds(&prop.kit);
                assert_eq!(y + low[1], tops[tops.len() / 2], "{}", prop.kit.name);
                assert!(
                    g.dungeons_near(x, z)
                        .iter()
                        .all(|(_, d)| d.class != KitClass::Prop)
                );
                props += 1;
                shallow += usize::from(g.ground_of(hex) != g.zone_of(hex));
            }
        }
        assert!(
            g.mapped_dungeons()
                .iter()
                .all(|(_, d)| d.class != KitClass::Prop)
        );
    }
    assert!(
        props >= 4 && shallow * 2 >= props,
        "{props} props, {shallow} shallow"
    );
}

/// D17's real-ground checks, deferred from D10 (archive): on the c4 and c6 grounds a Large's plug
/// is its square's median top + 1 clamped to 101..105 and a lair's its ring-2 median top + 1 (the
/// sea's 100 where it covers), many of them on land; the Larges of the squares OBSERVED as land
/// (medians 115 to 137) plug at 105 and those OBSERVED as sea (59 to 90) at 101; and c6's sea
/// dragon lair is buried at the seabed + 1, 64 (OBSERVED, notes/water/gap-1-4.md sections 3, 5
/// and 6). c6's (-5,-7), frogpond at 105 over an OBSERVED median of 108, is no pin: the ground
/// is a statistical fit, and ours lies lower there.
#[test]
fn a_drowned_worlds_plugs_sit_on_its_real_ground() {
    /// A Large's hex and its OBSERVED plug.
    type Pin = ((i32, i32), i32);
    let Some((kits, pads)) = gem_kits() else {
        return;
    };
    let larges: [(u32, &[Pin]); 2] = [
        (
            C4,
            &[
                ((-3, -1), 101),
                ((-3, 1), 105),
                ((-5, 5), 105),
                ((-7, 9), 101),
                ((-9, 13), 105),
                ((-9, 15), 105),
            ],
        ),
        (C6, &[((-5, -1), 101), ((-7, -1), 101), ((-7, -3), 101)]),
    ];
    for (seed, observed) in larges {
        let g = drowned(seed)
            .with_shrines(&pads)
            .with_dungeons(kits.clone());
        let mut land = [0, 0];
        // The lairs to ring 8, the Larges to 15.
        let near = |hex: Hex| hex.distance(Hex::ORIGIN) <= 8;
        let rings = (0..=15).flat_map(|ring| Hex::ORIGIN.ring(ring));
        for hex in rings.filter(|&hex| near(hex) || g.gem_large_column(hex).is_some()) {
            let found = g.dungeons_of(hex);
            for d in found.iter().filter(|d| d.afloat()) {
                let top = |at: [i32; 2]| g.sea_top(at[0], at[1]);
                let (tops, least, most): (Vec<i32>, _, _) = match d.class {
                    KitClass::Large if g.gem_dragon_column(hex).is_none() => {
                        let [x, z] = g.gem_large_column(hex).unwrap();
                        let steps = (0..16).map(|k| 8 * k + 4 - 64);
                        let square = steps
                            .clone()
                            .flat_map(|dx| steps.clone().map(move |dz| [x + dx, z + dz]));
                        (square.map(top).collect(), 101, 105)
                    }
                    KitClass::Lair if near(hex) => {
                        // A land lair stands on land, its ring 2 at most half sea; an isle lair
                        // on the sea.
                        let ring = g.rings_of(d, &[2]);
                        let wet = ring.iter().filter(|&&[x, z]| g.under_sea(x, z)).count();
                        let isle = d.kit.name.starts_with("lair/isletreasure/");
                        let at = (seed, hex, &d.kit.name, wet, ring.len());
                        assert!(
                            isle || 2 * wet <= ring.len(),
                            "{at:?}: a land lair on the sea"
                        );
                        (ring.into_iter().map(top).collect(), i32::MIN, i32::MAX)
                    }
                    _ => continue,
                };
                let mut tops = tops;
                tops.sort_unstable();
                let plug = (tops[tops.len() / 2] + 1).clamp(least, most);
                assert_eq!(d.origin[1], plug, "{seed} {hex:?} {}", d.kit.name);
                land[usize::from(d.class == KitClass::Lair)] += usize::from(plug > 101);
            }
        }
        assert!(
            land[0] >= 1 && land[1] >= 10,
            "{seed}: land Larges, lairs {land:?}"
        );
        for &((q, r), plug) in observed {
            let found = g.dungeons_of(Hex::new(q, r));
            let large = found.iter().find(|d| d.class == KitClass::Large);
            let large = large.unwrap_or_else(|| panic!("{seed} ({q},{r}): no Large"));
            assert_eq!(large.origin[1], plug, "{seed} ({q},{r}) {}", large.kit.name);
        }
    }
    let g = drowned(C6).with_dungeons(kits);
    let found = g.dungeons_of(Hex::new(-4, -9));
    assert_eq!(found[0].origin, [-2496, 64, -2368], "the sea dragon's lair");
}

/// The Cursed Skylands' capture seed (notes/sky/plan.md, L8).
const SKY: u32 = 676_893_758;

/// A level-8 Cursed Skylands of `seed`, its kits and lots not yet placed.
fn skylands(seed: u32) -> AdventureGround {
    let key = crate::worlds::WorldKey::of("skylands").unwrap();
    let world = crate::worlds::TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), seed);
    AdventureGround::new(world, crate::adventure::tests::template()).unwrap()
}

/// U9 test 1 and the lairs' part of test 3 (archive; OBSERVED notes/sky/gap-1-6.md section 3):
/// in the capture's seed, every odd-odd hex of zones 6-10 holds one Large on its square's centre,
/// its plug 82 to 95 over land; lairs of their host layer's pool alone, none in zones 0-5, 11 or
/// 13, their anchors 31 or more apart (the larger of x and z), a land lair's anchor over land
/// and an air lair's record within the deciles' 54 to 181; no outpost but the pads; lots only
/// where a cornerstones row is; each start's islands pad turned 180°, its record its origin +
/// (-1, 22, -1) and its seven stations 8 over its origin.
#[test]
fn the_skylands_structures_keep_its_rules() {
    use super::gem::square_centre;
    use crate::worlds::official::KitList;
    let Some((kits, pads)) = gem_kits() else {
        return;
    };
    let g = skylands(SKY)
        .with_shrines(&pads)
        .with_dungeons(kits)
        .with_lots(Data::builtin());
    let land = g.sky().unwrap().land();
    // Zone 7's UGC prop reads from the pads (G37's top layer; data/kits.yaml `ugc_updrafthouse`).
    let prop = "shrine/highlands/e_higlands_updrafthouse_succoz";
    assert!(g.ugc_prop(prop).is_some(), "{prop} unread");
    let zones = &g.recipe().zones;
    let (mut larges, mut anchors, mut air) = (0, Vec::new(), 0);
    for hex in (0..=10).flat_map(|ring| Hex::ORIGIN.ring(ring)) {
        let Some(zone) = g.zone_of(hex) else {
            continue;
        };
        let found = g.dungeons_of(hex);
        let odd = hex.q.rem_euclid(2) == 1 && hex.r.rem_euclid(2) == 1;
        let large: Vec<_> = found
            .iter()
            .filter(|d| d.class == KitClass::Large)
            .collect();
        if odd && (6..=10).contains(&zone) {
            let [large] = &large[..] else {
                panic!("{hex:?}: {} Larges", large.len());
            };
            let [x, y, z] = large.origin;
            assert_eq!([x, z], square_centre(g.layout().site(hex)), "{hex:?}");
            assert!(
                (82..=95).contains(&y) && land.natural_top(x, z).is_some(),
                "{hex:?} {y}"
            );
            larges += 1;
        } else {
            assert!(large.is_empty(), "{hex:?}");
        }
        assert!(
            found
                .iter()
                .all(|d| matches!(d.class, KitClass::Large | KitClass::Lair))
        );
        for lair in found.iter().filter(|d| d.class == KitClass::Lair) {
            assert!(
                (6..=10).contains(&zone) || zone == 12,
                "{hex:?} zone {zone}"
            );
            let pool = zones[zone]
                .layers
                .iter()
                .filter_map(|layer| match g.list_of(layer) {
                    Some(KitList::Lairs(pool)) => Some(pool),
                    _ => None,
                });
            let named = |(name, _): &(String, f64)| *name == lair.kit.name;
            assert!(pool.flatten().any(|row| named(&row)), "{}", lair.kit.name);
            let [x, _, z] = lair.origin;
            if lair.in_air() {
                assert!(
                    (54..=181).contains(&lair.record_spot()[1]),
                    "{}",
                    lair.record_spot()[1]
                );
                air += 1;
            } else {
                assert!(land.natural_top(x, z).is_some(), "{hex:?} {x} {z}");
            }
            anchors.push([x, z]);
        }
    }
    for (i, a) in anchors.iter().enumerate() {
        for b in &anchors[i + 1..] {
            assert!(
                (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) >= 31,
                "{a:?} {b:?}"
            );
        }
    }
    eprintln!(
        "{larges} Larges, {} lairs ({air} in the air)",
        anchors.len()
    );
    assert!(larges >= 30 && anchors.len() >= 300 && air >= 10);
    // Lots only where a cornerstones layer is.
    for plot in g.plots() {
        let [x, z] = plot.origin.map(|v| v + 8);
        let zone = land.zone_at(x, z).unwrap();
        assert!(
            zones[zone]
                .layers
                .iter()
                .any(|layer| layer.contains("cornerstones")),
            "{zone}"
        );
    }
    // The pads: one a start, its stations' local spots (blueprint, turn 0) turned 180°.
    let stations = [
        [7, 7],
        [-9, -9],
        [-9, -6],
        [-6, -9],
        [-9, 6],
        [-6, 9],
        [7, -7],
    ];
    let mut turned: Vec<[i32; 3]> = stations.iter().map(|&[x, z]| [-x, 8, -z]).collect();
    turned.sort_unstable();
    let starts = zones
        .iter()
        .filter(|zone| zone.role == crate::worlds::ZoneRole::Start);
    assert_eq!(g.shrines().len(), starts.count());
    for shrine in g.shrines() {
        assert_eq!(shrine.pad, "shrine/islands/spawn_pad_01");
        let [x, y, z] = shrine.dungeon.origin;
        assert_eq!([x, z], square_centre(g.layout().site(shrine.hex)));
        let origin = [x, y - 5, z];
        assert_eq!(shrine.record_spot(), [x - 1, origin[1] + 22, z - 1]);
        let mut near: Vec<[i32; 3]> = (g.shrine_objects().iter())
            .map(|object| {
                let cell = object.cell;
                [cell.x - origin[0], cell.y - origin[1], cell.z - origin[2]]
            })
            .filter(|at| at[0].abs().max(at[2].abs()) <= 16)
            .collect();
        near.sort_unstable();
        assert_eq!(near, turned, "{:?}", shrine.hex);
        eprintln!("{:?}: origin {origin:?}", shrine.hex);
    }
}

/// U9 test 2: the capture seed's lots, one 16-aligned map column each: the highland start (-4,
/// 0) holds 0.113 ± 0.02 of its whole map columns (OBSERVED 34 of 301), the starts' nearest-lot
/// distances most often 32 and 35.8 (OBSERVED 17 and 14 of 34: the lattice), zone 11's lots
/// share no edge (OBSERVED 0 of 34); each carved: kind 6 under its floor, none of the natural
/// ground over it.
#[test]
fn the_skylands_lots_stand_on_their_lattice_and_carve_their_ground() {
    use std::collections::{BTreeMap, BTreeSet};
    let g = skylands(SKY).with_lots(Data::builtin());
    let plots = g.plots();
    let origins: BTreeSet<[i32; 2]> = plots.iter().map(|plot| plot.origin).collect();
    assert_eq!(origins.len(), plots.len());
    assert!(origins.iter().flatten().all(|v| v.rem_euclid(16) == 0));
    let layout = g.layout();
    let hex_of = |[x, z]: [i32; 2]| layout.column_hex(x + 8, z + 8);
    // The highland start's whole map columns.
    let start = Hex::new(-4, 0);
    let [sx, sz] = layout.site(start).map(|v| v.floor() as i32);
    let corners = |v: i32| (v - 320).div_euclid(16) * 16..v + 320;
    let whole: Vec<[i32; 2]> = (corners(sx).step_by(16))
        .flat_map(|x| corners(sz).step_by(16).map(move |z| [x, z]))
        .filter(|&[x, z]| {
            (0..16).all(|a| (0..16).all(|b| layout.column_hex(x + a, z + b) == start))
        })
        .collect();
    let share = whole.iter().filter(|at| origins.contains(*at)).count() as f64 / whole.len() as f64;
    eprintln!(
        "(-4, 0): {share:.3} of {} whole map columns lots",
        whole.len()
    );
    assert!((share - 0.113).abs() <= 0.02);
    // The nearest lot of each start's lot.
    let mut nearest: BTreeMap<i64, usize> = BTreeMap::new();
    let starts = (origins.iter()).filter(|&&at| {
        let zone = g.zone_of(hex_of(at));
        zone.is_some_and(|zone| g.recipe().zones[zone].role == crate::worlds::ZoneRole::Start)
    });
    for a in starts {
        let squared = |b: &[i32; 2]| i64::from(a[0] - b[0]).pow(2) + i64::from(a[1] - b[1]).pow(2);
        let near = origins
            .iter()
            .filter(|b| *b != a)
            .map(squared)
            .min()
            .unwrap();
        *nearest.entry(near).or_default() += 1;
    }
    let mut ranked: Vec<(usize, i64)> = nearest.iter().map(|(&d, &n)| (n, d)).collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    let top: BTreeSet<i64> = ranked.iter().take(2).map(|&(_, d)| d).collect();
    eprintln!("nearest (count, squared) {ranked:?}");
    assert_eq!(top, BTreeSet::from([32 * 32, 32 * 32 + 16 * 16]));
    // Zone 11's lots share no edge.
    for &[x, z] in origins
        .iter()
        .filter(|&&at| g.zone_of(hex_of(at)) == Some(11))
    {
        assert!(
            !origins.contains(&[x + 16, z]) && !origins.contains(&[x, z + 16]),
            "{x} {z}"
        );
    }
    // Carved: its base under its floor, the natural ground over it gone.
    let land = g.sky().unwrap().land();
    for plot in plots.iter().step_by(97) {
        let [x, z] = plot.origin.map(|v| v + 8);
        assert_eq!(g.cell(x, plot.floor - 1, z).kind, 6, "{plot:?}");
        assert_eq!(g.cell(x, plot.floor - 51, z).kind, 6, "{plot:?}");
        let natural = land.column(x, z);
        let over = natural.iter().filter(|&&(y, _)| y >= plot.floor);
        assert!(
            over.clone().all(|&(y, cell)| g.cell(x, y, z) != cell),
            "{plot:?}"
        );
    }
}

/// U9 test 3's rule: a lair's ground under stacked islands is the natural segment nearest its
/// anchor's top, water no segment, a tie the higher (notes/sky/gap-1-6.md section 3.3).
#[test]
fn a_lair_reads_the_island_nearest_its_anchor() {
    use super::gem::nearest_top;
    use libretrv_content::kiwi::Cell;
    let cell = |kind| Cell {
        kind,
        data: 0,
        light: 0,
    };
    // Water (kind 19, a liquid).
    let water = 19;
    // An island 60-70 under a pond 71-72, a plate 100-110 over it.
    let column: Vec<(i32, Cell)> = (60..=70)
        .map(|y| (y, cell(1)))
        .chain([(71, cell(water)), (72, cell(water))])
        .chain((100..=110).map(|y| (y, cell(1))))
        .collect();
    assert_eq!(nearest_top(&column, 72), Some(70));
    assert_eq!(nearest_top(&column, 66), Some(70));
    assert_eq!(nearest_top(&column, 95), Some(110));
    assert_eq!(nearest_top(&column, 85), Some(110));
    assert_eq!(nearest_top(&[], 85), None);
}
