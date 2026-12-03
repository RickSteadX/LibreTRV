//! What stands on each level of a column of two (design wg2 3.5): mobs, plants, ore and dungeons.

use std::sync::Arc;

use libretrv_content::kiwi::Cell;

use super::*;
use crate::adventure::dungeons::UPPER_SHARE;
use crate::adventure::harvest::{HarvestGround, Spot};
use crate::adventure::shapes::tests::two_level_ground;
use crate::adventure::shapes::{Band, BandKind, ComposeAt, DEFAULT_REACH, Layers, Shape};
use crate::adventure::tests::{ground, made_up_kits_named, made_up_pads};
use crate::adventure::{Natural, ore};
use crate::spawner::{Ground, OpenGround, Place};
use crate::worlds::Biome;

/// A made-up crust over a cavern, the form of dragon03's (design wg2 section 5): ground to
/// [`CRUST`] everywhere over a void band whose floor, its lower level, lies at [`CAVERN`].
#[derive(Debug)]
struct Crust;

/// The crust's top and the cavern floor's.
const CRUST: i32 = 90;
const CAVERN: i32 = 49;

impl Shape for Crust {
    fn field(&self, _: i32, _: i32, _: f64) -> f64 {
        f64::from(CRUST)
    }

    fn compose(&self, _: &mut ComposeAt<'_, '_>) -> Layers {
        let stone = Biome::Dragon.row().ground.stone;
        let mut layers = Layers::plain(stone, stone, 1, stone);
        layers.push_band(Band {
            low: (CAVERN + 1) as u8,
            high: (CRUST - 10) as u8,
            kind: BandKind::Air,
        });
        layers
    }

    fn lower(&self, _: &Natural) -> Option<i32> {
        Some(CAVERN)
    }

    fn reach(&self) -> f64 {
        DEFAULT_REACH
    }

    fn base(&self) -> f64 {
        f64::from(CRUST)
    }

    fn version(&self) -> u32 {
        0
    }

    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        0.0
    }
}

/// The world's bounds of every test here.
fn bounds() -> libretrv_store::Aabb {
    libretrv_store::Aabb::new([-100_000, 0, -100_000], [100_000, 255, 100_000]).unwrap()
}

#[test]
fn a_draw_picks_among_the_levels_that_suit_and_one_alone_whatever_it_is() {
    let levels = Levels {
        base: 60,
        upper: Some(130),
        lower: Some(40),
    };
    let rising: Vec<i32> = levels.tops().map(|top| top.y).collect();
    assert_eq!(rising, [40, 60, 130]);
    let all = |_: &Top| true;
    let picked: Vec<i32> = (0..3)
        .map(|draw| chosen(levels.tops(), draw, all).unwrap().y)
        .collect();
    assert_eq!(picked, [40, 60, 130]);
    let upper = |top: &Top| top.level == Level::Upper;
    assert!((0..8).all(|draw| chosen(levels.tops(), draw, upper).unwrap().y == 130));
    assert_eq!(chosen(levels.tops(), 5, |_| false), None);
}

#[test]
fn mobs_stand_on_the_level_their_band_names_and_an_unbanded_one_on_either() {
    let bounds = bounds();
    let two = two_level_ground(15, 0xdead_beef);
    let open = OpenGround {
        ground: &two,
        bounds: &bounds,
    };
    let [sx, sz] = two.spawn_column();
    let (mut floor, mut slab) = (0, 0);
    for k in 0..600 {
        let (x, z) = (sx + 200 + k % 30 * 7, sz - 300 + k / 30 * 7);
        let levels = two.levels(x, z);
        let Some(upper) = levels.upper else {
            continue;
        };
        let Some(lower) = open.floor(x, z, 0, Place::Ground, [0, 100]) else {
            continue;
        };
        assert_eq!(lower, levels.base + 1, "({x}, {z})");
        let high = open.floor(x, z, 0, Place::Ground, [100, 256]);
        assert_eq!(high, Some(upper + 1), "({x}, {z})");
        match open.floor(x, z, 0, Place::Ground, [i32::MIN, i32::MAX]) {
            Some(y) if y == lower => floor += 1,
            Some(y) if y == upper + 1 => slab += 1,
            other => panic!("({x}, {z}): {other:?}"),
        }
    }
    // Either level, evenly by the column's draw.
    assert!(
        floor >= 100 && slab >= 100,
        "{floor} on the floor, {slab} on the slab"
    );
    // A cavern floor under a crust is a level of its own where the shape names it.
    let crust = ground(8, 3).with_shapes(|_, _| Some(Arc::new(Crust) as Arc<dyn Shape>));
    let open = OpenGround {
        ground: &crust,
        bounds: &bounds,
    };
    let (mut cavern, mut top) = (0, 0);
    for k in 0..200 {
        let (x, z) = (300 + k * 3, -250 + k);
        assert_eq!(crust.levels(x, z).lower, Some(CAVERN));
        let low = open.floor(x, z, 0, Place::Ground, [0, 60]);
        assert_eq!(low, Some(CAVERN + 1), "({x}, {z})");
        match open.floor(x, z, 0, Place::Ground, [i32::MIN, i32::MAX]) {
            Some(y) if y == CAVERN + 1 => cavern += 1,
            Some(y) if y == CRUST + 1 => top += 1,
            other => panic!("({x}, {z}): {other:?}"),
        }
    }
    assert!(
        cavern >= 50 && top >= 50,
        "{cavern} in the cavern, {top} on the crust"
    );
}

#[test]
fn plants_and_ore_stand_on_the_level_their_heights_name() {
    // Long Shade starts in the Sundered Uplands: its plates are its upper level, its floor its
    // lower one (data/harvest.yaml: the powercell's heights 100 to 256, the fern's none;
    // data/ore_layers.yaml: Irradium (29) from 100, the floor's ores under it).
    let g = ground(15, 0xdead_beef);
    let [sx, sz] = g.spawn_column();
    let (low, high) = ([sx - 600, sz - 600], [sx + 600, sz + 600]);
    let uplands = |x: i32, z: i32| {
        let zone = g.zone_at(x, z);
        zone.is_some_and(|zone| g.recipe().zones[zone].biome == Biome::Giantlands)
    };
    let mut fern = [0; 2];
    let mut powercells = 0;
    for plant in g.harvest_in(low, high) {
        let [x, y, z] = plant.at;
        if !uplands(x, z) {
            continue;
        }
        let upper = g.levels(x, z).upper == Some(y - 1);
        assert!(upper || y == g.height(x, z) + 1, "{:?}", plant.at);
        match plant.plant.path.as_str() {
            "plant/harvesting_irradiant_powercell" => {
                assert!(upper, "{:?}", plant.at);
                powercells += 1;
            }
            "plant/harvesting_ashen_fern" => fern[usize::from(upper)] += 1,
            _ => {}
        }
    }
    assert!(
        powercells >= 5 && fern[0] >= 5 && fern[1] >= 5,
        "{powercells} powercells, ferns {fern:?} on the floor and the plates"
    );
    let mut ore = [0; 2];
    for node in g.ore_nodes_near(low, high) {
        let [x, y, z] = node.seed;
        if !uplands(x, z) || node.place != ore::Place::Surface {
            continue;
        }
        let upper = g.levels(x, z).upper == Some(y);
        assert_eq!(upper, node.value == 29, "{:?} of {}", node.seed, node.value);
        ore[usize::from(upper)] += 1;
    }
    assert!(
        ore[0] >= 5 && ore[1] >= 5,
        "{ore:?} nodes on the floor and the plates"
    );
    // A seat asked for the upper level's heights finds it where the column has one.
    let (mut seats, mut tried) = (0, 0);
    for k in 0..400 {
        let (x, z) = (sx + 150 + k % 20 * 9, sz + 150 + k / 20 * 9);
        let Some(upper) = (g.levels(x, z).upper).filter(|_| uplands(x, z)) else {
            continue;
        };
        tried += 1;
        let seat = g.seat(Spot::Top, k.unsigned_abs().into(), [x, z], Some([100, 256]));
        seats += usize::from(seat.is_some_and(|seat| seat.y == upper + 1));
    }
    assert!(tried >= 50 && seats * 10 >= tried * 9, "{seats} of {tried}");
}

#[test]
fn two_level_zones_stand_lairs_on_both_levels_and_upper_ones_on_their_plates() {
    let g = ground(15, 0xdead_beef)
        .with_dungeons(made_up_kits_named(&["giantlands"]))
        .with_shrines(&made_up_pads());
    let uplands = |hex| {
        let zone = g.zone_of(hex);
        zone.is_some_and(|zone| g.recipe().zones[zone].two_levels())
    };
    let hexes = (1..=8).flat_map(|ring| g.spawn_hex().ring(ring));
    let (mut floor, mut plates) = (0, 0);
    for hex in hexes.filter(|&hex| uplands(hex)) {
        for dungeon in g.dungeons_of(hex).iter() {
            let [x, y, z] = dungeon.origin;
            // Its level flat at its floor over its footprints, whatever other floors reach them;
            // a ramp's shaft opens a plate under a lair (ramps ignore dungeons, design wg2 3.9).
            let level = |x: i32, z: i32| match dungeon.upper() {
                true => g.levels(x, z).upper,
                false => Some(g.height(x, z)),
            };
            for &(low, high) in dungeon.footprints() {
                let columns =
                    (low[0]..=high[0]).flat_map(|x| (low[1]..=high[1]).map(move |z| (x, z)));
                for (x, z) in columns {
                    let at = level(x, z);
                    let shaft = dungeon.upper() && at.is_none();
                    assert!(at == Some(dungeon.floor()) || shaft, "({x}, {z}): {at:?}");
                }
            }
            if !dungeon.upper() {
                assert!(dungeon.floor() < 100, "{:?}", dungeon.origin);
                floor += 1;
                continue;
            }
            plates += 1;
            // On the plate, open air between it and the floor.
            let natural = g.natural_at(x, z);
            assert!(g.solid(x, y - 1, z), "{:?}", dungeon.origin);
            assert!((natural.height + 1..110).any(|y| !g.solid(x, y, z)));
            // A plate under most of the ring its floor was read from.
            let ring = g.levels_around(dungeon);
            let plated = ring.iter().filter(|levels| levels.upper.is_some()).count();
            assert!(plated as f64 >= UPPER_SHARE * ring.len() as f64);
        }
    }
    assert!(
        floor >= 3 && plates >= 3,
        "{floor} on the floor, {plates} on the plates"
    );
    // Shrines on a plate are marked so, as the map's records read them.
    for shrine in g.shrines() {
        assert_eq!(
            shrine.dungeon.upper(),
            shrine.level == Level::Upper,
            "{:?}",
            shrine.hex
        );
    }
    // Elsewhere lairs stand on the ground: a two-level shape in zones of one level on the map.
    let one = two_level_ground(0, 31).with_dungeons(made_up_kits_named(&["castle", "treefort"]));
    let mapped = one.mapped_dungeons();
    assert!(mapped.len() >= 5, "{}", mapped.len());
    assert!(mapped.iter().all(|(_, dungeon)| !dungeon.upper()));
}
