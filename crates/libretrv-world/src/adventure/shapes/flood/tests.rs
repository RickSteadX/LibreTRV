//! The flood grounds' shared rules (notes/water/plan.md D4d tests 1 to 3): the bedrock's top, the
//! border band and the world's floor, on Drowned World grounds of the captures' seeds.

use super::super::toolbox::band::{Band, BandRow, home};
use super::super::toolbox::bedrock::simplex50;
use super::super::toolbox::floor::{self, Floor, FloorRow};
use super::super::{Family, GroundCtx, data};
use crate::adventure::pools::PoolGround;
use crate::adventure::{AdventureGround, BEDROCK, FLOOR_TOP};
use crate::columns::ShellTemplate;
use crate::worldgen::mix;
use crate::worlds::{TierWorld, WorldKey, ZoneLevel};
use crate::zones::Hex;

/// The 2026-12-16 capture's level 6 seed (OBSERVED, world f4).
const SEED: u32 = 2_058_216_969;

/// The Drowned World of `seed` at level 6.
fn drowned(seed: u32) -> AdventureGround {
    let key = WorldKey::of(crate::worlds::adventure2::DROWNED).unwrap();
    let world = TierWorld::adventure2(key, ZoneLevel::new(6).unwrap(), seed);
    AdventureGround::new(world, ShellTemplate::blank()).unwrap()
}

/// The family file's `shared` row `key` as `T`.
fn shared<T: serde::de::DeserializeOwned>(key: &str) -> T {
    let shared = data::file(Family::Flood).shared.as_ref().unwrap();
    serde_norway::from_value(shared.get(key).unwrap().clone()).unwrap()
}

/// A 64 × 64 sample of block columns over 2,600 blocks.
fn sample() -> impl Iterator<Item = (i32, i32)> {
    (0..64).flat_map(|i| (0..64).map(move |j| (i * 41 - 1_300, j * 43 - 1_350)))
}

#[test]
fn the_bedrock_reaches_y_2_by_the_simplex_on_every_seed() {
    // y 2 is bedrock where the bilinear simplex is 0 or more, on 46.9 to 51.5 % of the columns
    // (OBSERVED per ground), the same under two seeds; kind 35 lies on the top bedrock cell.
    let (a, b) = (drowned(SEED), drowned(7));
    let (mut deep, mut all) = (0, 0);
    for (x, z) in sample() {
        let cells = |g: &AdventureGround| [0, 1, 2].map(|y| g.cell(x, y, z));
        let here = cells(&a);
        assert_eq!(here, cells(&b), "{x} {z}: another seed");
        assert_eq!(here[..2], [BEDROCK; 2]);
        let reaches = here[2] == BEDROCK;
        assert_eq!(reaches, simplex50(x, z) >= 0.0, "{x} {z}");
        let top = if reaches { 2 } else { 1 };
        assert_eq!(a.cell(x, top + 1, z), FLOOR_TOP, "{x} {z}: kind 35");
        deep += usize::from(reaches);
        all += 1;
    }
    let share = deep as f64 * 100.0 / f64::from(all);
    assert!((46.9..=51.5).contains(&share), "{share:.2} % at y 2");
}

/// The grounds of a highlands zone of `g`: its main one and its shallow one.
fn highlands(g: &AdventureGround) -> (usize, usize) {
    let zone = (g.recipe.zones.iter())
        .position(|zone| {
            zone.official
                .is_some_and(|o| o.path.ends_with("flood_highlands_01"))
        })
        .unwrap();
    (zone, g.alternates[zone].1.start)
}

/// The first wet column of `g` near a hex border whose warped hex is not its home hex, `d` from
/// the other hex within `within`, its two hexes' grounds as `grounds` wants them.
fn side(
    g: &AdventureGround,
    within: std::ops::RangeInclusive<f64>,
    grounds: impl Fn(Option<usize>, Option<usize>) -> bool,
) -> (i32, i32) {
    let ctx = GroundCtx::new(g, None);
    let rings = (1..=8u32).flat_map(|ring| Hex::ORIGIN.ring(ring));
    for hex in rings {
        let [sx, sz] = g.layout.site(hex);
        // A box around the site, in steps of a column.
        for dx in (-100..100).step_by(3) {
            for dz in (-100..100).step_by(3) {
                // Within a world's coordinates: the conversions are exact.
                let (x, z) = (sx as i32 + dx, sz as i32 + dz);
                let (own, plain) = (g.layout.column_hex(x, z), home(g, x, z));
                if own == plain || !grounds(g.ground_of(own), g.ground_of(plain)) {
                    continue;
                }
                let d = ctx.borders(x, z).warped_hex + 0.5;
                if within.contains(&d) && g.height(x, z) < g.sea_level() {
                    return (x, z);
                }
            }
        }
    }
    panic!("no such column");
}

#[test]
fn the_band_holds_where_r2_says_and_never_on_dry_ground() {
    let g = drowned(SEED);
    let band = Band::new(&shared::<BandRow>("band"), 1).unwrap();
    let ctx = GroundCtx::new(&g, None);
    // A highlands | highlands_sh side bands at d 5 (OBSERVED: 89 % of the sides of two
    // generators), on the main side and the shallow one alike; never dry.
    let (main, shallow) = highlands(&g);
    let pair = |a: Option<usize>, b: Option<usize>| {
        let mut both = [a, b];
        both.sort_unstable();
        both == [Some(main), Some(shallow)]
    };
    let (x, z) = side(&g, 4.5..=5.5, pair);
    assert!(band.holds(&ctx, x, z, 67, 67), "{x} {z}");
    assert!(
        band.holds(&ctx, x, z, 67, 90),
        "{x} {z}: whatever its own top"
    );
    assert!(!band.holds(&ctx, x, z, g.sea_level(), 67), "{x} {z}: dry");
    assert!(!band.holds(&ctx, x, z, 120, 120), "{x} {z}: dry");
    // A shallow column's pools are its own path's (tuning.yaml land_pools).
    let mut rings = (1..=8u32).flat_map(|ring| Hex::ORIGIN.ring(ring));
    let hex = rings
        .find(|&hex| g.ground_of(hex) == Some(shallow))
        .unwrap();
    let [sx, sz] = g.layout.site(hex);
    // Within a world's coordinates: the conversions are exact.
    let (_, path) = g.zone_layers(sx as i32, sz as i32).unwrap();
    assert!(path.ends_with("flood_highlands_shallow_01"), "{path}");
    // A side of one generator bands only where the blend lowers the column under its own top.
    let (x, z) = side(&g, 1.0..=7.5, |a, b| a == b);
    assert!(band.holds(&ctx, x, z, 66, 67), "{x} {z}");
    assert!(!band.holds(&ctx, x, z, 67, 67), "{x} {z}: level");
    assert!(!band.holds(&ctx, x, z, 68, 67), "{x} {z}: above");
    // Past the fade, no column bands.
    let (x, z) = side(&g, 10.5..=14.0, pair);
    assert!(!band.holds(&ctx, x, z, 67, 67), "{x} {z}: d over 10");
}

#[test]
fn the_floor_is_one_seeded_world_field_capped_in_two_worlds_of_three() {
    let row: FloorRow = shared("floor");
    let g = drowned(SEED);
    let family = mix(17);
    let field = Floor::new(&row, family, false).unwrap();
    // A ground's map (an ocean-like spread, 62 to 72): one field, so the floor differs by at most
    // 1 between neighbours across every hex border, whichever grounds meet there.
    let map = field.map(vec![(0.0, 62.0), (1.0, 72.0)], vec![]).unwrap();
    let floor = |x: i32, z: i32| field.height(&map, x, z).round();
    let mut borders = 0;
    for z in (0..16).map(|j| j * 97 - 800) {
        for x in -800..800 {
            if g.layout.column_hex(x, z) != g.layout.column_hex(x + 1, z) {
                borders += 1;
                assert!((floor(x, z) - floor(x + 1, z)).abs() <= 1.0, "{x} {z}");
            }
        }
    }
    assert!(borders > 50, "{borders} borders");
    // Its grounds share it: the capped map is the open one's switch, not another field.
    let capped = Floor::new(&row, family, true).unwrap();
    assert!(capped.capped() && !field.capped());
    assert_eq!(capped.value(310.0, -95.0), field.value(310.0, -95.0));
    // Seeded: another seed's field differs.
    let other = Floor::new(&row, mix(18), false).unwrap();
    let differ = sample()
        .filter(|&(x, z)| other.value(x as f32, z as f32) != field.value(x as f32, z as f32))
        .count();
    assert!(differ > 4_000, "{differ} differ");
    // About two worlds in three cap theirs (INFERRED p 0.667).
    let capped = (0..300u64)
        .filter(|&seed| floor::drawn(Family::Flood, mix(seed)) == Some(true))
        .count();
    assert!((180..=219).contains(&capped), "{capped} of 300 capped");
    assert_eq!(floor::drawn(Family::Shadow, 1), None);
}
