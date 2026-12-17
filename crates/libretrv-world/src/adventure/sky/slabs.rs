//! The Cursed Skylands' slabs (notes/sky/plan.md U5, gems G32): the highland and the undead big
//! islands, on their start hexes and on the zones' odd-odd alternates, and the radiant home island
//! (zone 11). Each is one slab per warped hex, its numbers the file's `ground` block (`fields`,
//! `ramps`, `rows.<biome>`).
//!
//! - **The big islands** (OBSERVED, gap-1-4 §3, one rim rule for both). The stone top is the
//!   family's field right up to the outline, never lowered. A column's thickness T is
//!   smin(T_full·d/20, T_full, 0.135·T_full), at least 1, with d the distance from its corner to
//!   its hex's warped outline ([`Outline::distance`]). Grass 1 on top, the dirt under it, stone
//!   under that.
//!   - Highland: stone top S; T_full = S_in + D_in + 1, S_in 68 to 70 in patches and D_in its own
//!     smooth field; the dirt round(D_in·clamp((d − 2.4)/18, 0, 1)).
//!   - Undead: stone top H − 3; T_full 37; the dirt 0 → 1 → 2 by d, drawn against a smooth noise.
//! - **The radiant home** (OBSERVED, gen-radiant_bigisland §4 and §10). Three independent world
//!   fields: the stone level S (terraces at 92 and 101), the grass G over it and the underside A
//!   under a core of 21, each a fractal's rank through the capture's histogram ([`Ranked`]).
//!   The stone's 22 + A cells and the grass's G scale by r: stone from S − round((22 + A)·r) + 1
//!   to S, grass from S + 1 to S + max(1, round(G·r)), none where G is 0. r = clamp(d/20, 0, 1)
//!   towards every other hex, the clump's other hexes too, but 1 in a map column more than 44
//!   from every foreign zone's column: the bridge. A column is empty where both products round
//!   to 0.
//!
//! Ours in the home: the notes scale U = 21 + A on the column distance d_col, r = (d_col −
//! 0.5)/20. Here the whole stone count scales, so the outermost columns thin to 1 or 2 cells as
//! §4.3's do, and r runs on the outline distance, which lies about a quarter block under d_col.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use libretrv_content::kiwi::Cell;

use super::super::fractal;
use super::fields::{self, Field, Outline};
use super::land::{Land, Shape, Spec};
use crate::columns::COLUMN_EDGE;
use crate::worldgen::mix;
use crate::zones::Hex;

/// The rims' numbers, the file's `ground.ramps` (sky plan U5), shared with the discs.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ramps {
    /// The big islands' rim, the radiant home's width too.
    pub(crate) slab: SlabRamp,
    /// The discs' ramp ([`fields::ramp`]) on the foreign-column distance.
    pub(crate) disc: DiscRamp,
    /// How far a map column's box lies from every foreign zone's column to be bridged
    /// ([`fields::bridged`]).
    pub(crate) bridge_box: f64,
}

/// A slab's rim ([`fields::slab_ramp`]): full `width` blocks in, its knee `smin_k` of the full
/// thickness.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SlabRamp {
    pub(crate) width: f64,
    pub(crate) smin_k: f64,
}

/// A disc's ramp ([`fields::ramp`]): 0 at `start`, full `width` further.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiscRamp {
    pub(crate) start: f64,
    pub(crate) width: f64,
}

/// A field drawn through a histogram (ours, as gen-radiant_bigisland §10.3 maps its fields): the
/// uniform rank of the fractal of `wave` ([`fields::fractal_rank`]) falls in one value's share of
/// the cumulative `shares`, the values rising from `from`. Flat on a pile, smooth between.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ranked {
    /// The fractal's longest wavelength, in blocks.
    pub(crate) wave: f64,
    /// The first share's value.
    pub(crate) from: i32,
    /// Each value's share, rising from `from`: counts or percents, any scale.
    pub(crate) shares: Vec<f64>,
}

impl Ranked {
    /// Its value at the block column (x, z), its noise of `seed`.
    pub(crate) fn at(&self, seed: u64, x: i32, z: i32) -> i32 {
        let total: f64 = self.shares.iter().sum();
        let mut left = fields::fractal_rank(fractal(seed, x, z, self.wave)) * total;
        let last = self.shares.len().saturating_sub(1);
        let index = (self.shares.iter())
            .position(|&share| {
                left -= share;
                left < 0.0
            })
            .unwrap_or(last);
        // A histogram of tens of values: the conversion is exact.
        self.from + index as i32
    }
}

/// The highland big island's row (gen-highlands_bigisland §3 and §6, gap-1-4 §3).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct HighlandRow {
    /// Its stone top's field, a key of `ground.fields`.
    field: String,
    /// The interior's stone depth S_in.
    stone_in: Ranked,
    /// The interior's dirt depth D_in.
    dirt_in: Field,
    /// The dirt's rim: none up to `[0]` blocks in, D_in `[1]` further.
    dirt_ramp: [f64; 2],
}

/// The undead big island's row (gap-1-4 §3 and §9.4).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct UndeadRow {
    /// Its top's field, a key of `ground.fields`; the stone top lies [`fields::UNDEAD_SOIL`] under.
    field: String,
    /// T_full: the interior's stone, dirt and grass.
    thickness: i32,
    /// The wavelength of the noise the dirt is drawn against.
    dirt_wave: f64,
    /// Per dirt cell, the share of the columns holding it by d, (d, share) points.
    dirt: Vec<Vec<[f64; 2]>>,
}

/// The radiant home's row (gen-radiant_bigisland §4 and §10).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RadiantRow {
    /// The stone level S.
    stone: Ranked,
    /// The grass G over S.
    grass: Ranked,
    /// The underside A under the core.
    under: Ranked,
    /// The core: the stone cells from S − core to S, under A's.
    core: i32,
}

/// The slabs' own noises' salts (ours).
const STONE_IN: u64 = 0x534C_5349;
const DIRT_IN: u64 = 0x534C_4449;
const UNDEAD_DIRT: u64 = 0x534C_5544;
const LEVEL: u64 = 0x5248_534C;
const GRASS: u64 = 0x5248_4752;
const UNDER: u64 = 0x5248_554E;

/// The bridge tests kept so far before they start anew (ours).
const MEMO: usize = 4_096;

/// `islands_highlands_bigisland_01`'s model: the highland big island.
pub(super) fn highland(spec: Spec<'_>) -> Arc<dyn Shape> {
    let row: HighlandRow = read(spec, &["rows", spec.biome.name()]);
    let field = row.field.clone();
    big_island(spec, &field, Family::Highland(row))
}

/// `islands_undead_bigisland_01`'s model: the undead big island.
pub(super) fn undead(spec: Spec<'_>) -> Arc<dyn Shape> {
    let row: UndeadRow = read(spec, &["rows", spec.biome.name()]);
    let field = row.field.clone();
    big_island(spec, &field, Family::Undead(row))
}

/// The radiant home island's model (`radiant_bigisland`, zone 11).
pub(super) fn radiant_home(spec: Spec<'_>) -> Arc<dyn Shape> {
    let ramps: Ramps = read(spec, &["ramps"]);
    Arc::new(RadiantHome {
        row: read(spec, &["rows", spec.biome.name()]),
        width: ramps.slab.width,
        bridge_box: ramps.bridge_box,
        outlines: Outlines::default(),
        bridges: Bridges::default(),
    })
}

fn big_island(spec: Spec<'_>, field: &str, family: Family) -> Arc<dyn Shape> {
    let ramps: Ramps = read(spec, &["ramps"]);
    Arc::new(BigIsland {
        family,
        field: read(spec, &["fields", field]),
        ramp: ramps.slab,
        outlines: Outlines::default(),
    })
}

/// The value at `path` in the file's `ground` block.
///
/// # Panics
///
/// Where it is missing or does not read: the built-in file's (the tests build its ground).
fn read<T: serde::de::DeserializeOwned>(spec: Spec<'_>, path: &[&str]) -> T {
    let at = || format!("ground.{}", path.join("."));
    let value = (path.iter()).try_fold(spec.ground, |value, key| value.get(key));
    let value = value.unwrap_or_else(|| panic!("{} is missing", at()));
    serde_norway::from_value(value.clone()).unwrap_or_else(|error| panic!("{}: {error}", at()))
}

/// The share at `d` of the curve through `points` ((d, share), d rising): in a line between two,
/// the nearer end's outside them.
fn share(points: &[[f64; 2]], d: f64) -> f64 {
    let after = points.partition_point(|point| point[0] <= d);
    match (after.checked_sub(1).map(|i| points[i]), points.get(after)) {
        (Some([d0, s0]), Some(&[d1, s1])) => s0 + (s1 - s0) * (d - d0) / (d1 - d0),
        (Some([_, s]), None) | (None, Some(&[_, s])) => s,
        (None, None) => 0.0,
    }
}

/// The warped outlines of the hexes measured so far, by hex (some hundreds in a world).
#[derive(Default)]
struct Outlines(Mutex<HashMap<Hex, Arc<Outline>>>);

impl std::fmt::Debug for Outlines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Outlines")
    }
}

impl Outlines {
    /// d at the block column (x, z): its corner's distance to its own hex's warped outline, 0 at
    /// least (where the corner test and the outline part by a hair).
    fn depth(&self, land: &Land, x: i32, z: i32) -> f64 {
        let layout = land.layout();
        let hex = layout.column_hex(x, z);
        let lock = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = lock().get(&hex).cloned();
        let outline = found.unwrap_or_else(|| {
            let outline = Arc::new(Outline::of(layout, hex));
            lock().insert(hex, Arc::clone(&outline));
            outline
        });
        outline.distance(x, z).max(0.0)
    }
}

/// A big island's family and its row.
#[derive(Debug)]
enum Family {
    Highland(HighlandRow),
    Undead(UndeadRow),
}

/// A big island's model (module docs).
#[derive(Debug)]
struct BigIsland {
    family: Family,
    /// Its stone top's field (the undead's top's).
    field: Field,
    ramp: SlabRamp,
    outlines: Outlines,
}

impl Shape for BigIsland {
    fn column(&self, land: &Land, ground: usize, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let seed = land.seed();
        let d = self.outlines.depth(land, x, z);
        let (stone_top, full, dirt) = match &self.family {
            Family::Highland(row) => {
                let stone_in = row.stone_in.at(mix(seed ^ STONE_IN), x, z);
                let dirt_in = row.dirt_in.at(mix(seed ^ DIRT_IN), x, z);
                let [start, width] = row.dirt_ramp;
                let dirt = f64::from(dirt_in) * fields::ramp(d, start, width);
                let top = fields::highland(&self.field, seed, x, z);
                // At most a few blocks: the conversion is exact.
                (top, stone_in + dirt_in + 1, dirt.round() as i32)
            }
            Family::Undead(row) => {
                let noise = fractal(mix(seed ^ UNDEAD_DIRT), x, z, row.dirt_wave);
                let rank = fields::fractal_rank(noise);
                let dirt = (row.dirt.iter()).filter(|curve| rank < share(curve, d));
                let top = fields::undead(&self.field, seed, x, z) - fields::UNDEAD_SOIL;
                // A curve or two: the conversion is exact.
                (top, row.thickness, dirt.count() as i32)
            }
        };
        let thickness = fields::slab_ramp(d, f64::from(full), self.ramp.width, self.ramp.smin_k);
        // Under a hundred: the conversion is exact.
        let thickness = (thickness.round() as i32).max(1);
        let dirt = dirt.min(thickness - 1);
        let top = stone_top + dirt + 1;
        let cells = land.cells(ground);
        (top - thickness + 1..=top)
            .map(|y| match top - y {
                0 => (y, cells.grass),
                depth if depth <= dirt => (y, cells.dirt),
                _ => (y, cells.stone),
            })
            .collect()
    }
}

/// The bridge tests of the map columns worked out so far, by least corner.
#[derive(Default)]
struct Bridges(Mutex<HashMap<[i32; 2], bool>>);

impl std::fmt::Debug for Bridges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bridges")
    }
}

/// The radiant home's model (module docs).
#[derive(Debug)]
struct RadiantHome {
    row: RadiantRow,
    /// How far in from its hex's outline it reaches its full depth.
    width: f64,
    /// [`Ramps::bridge_box`].
    bridge_box: f64,
    outlines: Outlines,
    bridges: Bridges,
}

impl RadiantHome {
    /// Whether the map column holding the block column (x, z) is bridged ([`fields::bridged`]):
    /// its box lies more than [`RadiantHome::bridge_box`] from every column of another zone.
    fn bridged(&self, land: &Land, x: i32, z: i32) -> bool {
        let corner = [x, z].map(|v| v.div_euclid(COLUMN_EDGE) * COLUMN_EDGE);
        let lock = || {
            self.bridges
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        if let Some(&bridged) = lock().get(&corner) {
            return bridged;
        }
        let zone = land.zone_at(x, z);
        let bridged = fields::bridged(corner[0], corner[1], self.bridge_box, |cx, cz| {
            land.zone_at(cx, cz) != zone
        });
        let mut bridges = lock();
        if bridges.len() >= MEMO {
            bridges.clear();
        }
        bridges.insert(corner, bridged);
        bridged
    }
}

impl Shape for RadiantHome {
    fn column(&self, land: &Land, ground: usize, x: i32, z: i32) -> Vec<(i32, Cell)> {
        let seed = land.seed();
        let level = self.row.stone.at(mix(seed ^ LEVEL), x, z);
        let grass = self.row.grass.at(mix(seed ^ GRASS), x, z);
        let under = self.row.core + self.row.under.at(mix(seed ^ UNDER), x, z);
        let mut r = fields::ramp(self.outlines.depth(land, x, z), 0.0, self.width);
        if r < 1.0 && self.bridged(land, x, z) {
            r = 1.0;
        }
        let (stone, over) = (f64::from(under + 1) * r, f64::from(grass) * r);
        if stone < 0.5 && over < 0.5 {
            return Vec::new();
        }
        // Under a hundred: the conversions are exact.
        let stone = stone.round() as i32;
        let over = if grass == 0 {
            0
        } else {
            (over.round() as i32).max(1)
        };
        let cells = land.cells(ground);
        (level - stone + 1..=level)
            .map(|y| (y, cells.stone))
            .chain((level + 1..=level + over).map(|y| (y, cells.grass)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::AdventureGround;
    use crate::columns::ShellTemplate;
    use crate::worlds::adventure2::SKYLANDS;
    use crate::worlds::{Biome, TierWorld, WorldKey, ZoneLevel};
    use crate::zones::ZoneLayout;

    /// The Cursed Skylands' captured seed (OBSERVED, conn 4 world f4 read plain).
    const SEED: u32 = 676_893_758;

    /// The captured world's ground at level 8.
    fn ground() -> AdventureGround {
        let key = WorldKey::of(SKYLANDS).unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), SEED);
        AdventureGround::new(world, ShellTemplate::blank()).unwrap()
    }

    /// The least and the greatest block column of the warped cells of `hexes`, `margin` out.
    fn bounds(layout: &ZoneLayout, hexes: &[Hex], margin: i32) -> [[i32; 2]; 2] {
        let points: Vec<[f32; 2]> = (hexes.iter())
            .flat_map(|&hex| layout.warped_edges(hex))
            .flat_map(|(points, _)| points)
            .collect();
        let end = |i: usize, f: fn(f32, f32) -> f32, start: f32| {
            points.iter().map(|point| point[i]).fold(start, f) as i32
        };
        [
            [
                end(0, f32::min, f32::MAX) - margin,
                end(1, f32::min, f32::MAX) - margin,
            ],
            [
                end(0, f32::max, f32::MIN) + margin,
                end(1, f32::max, f32::MIN) + margin,
            ],
        ]
    }

    /// The block columns the corner test puts in `hex` within 26 of its warped outline, each with
    /// its d.
    fn rim(layout: &ZoneLayout, hex: Hex) -> Vec<(i32, i32, f64)> {
        let outline = Outline::of(layout, hex);
        let [low, high] = bounds(layout, &[hex], 2);
        (low[0]..=high[0])
            .flat_map(|x| (low[1]..=high[1]).map(move |z| (x, z)))
            .map(|(x, z)| (x, z, outline.distance(x, z)))
            .filter(|&(x, z, d)| d.abs() < 26.0 && layout.column_hex(x, z) == hex)
            .map(|(x, z, d)| (x, z, d.max(0.0)))
            .collect()
    }

    /// The mean of `values` per bin.
    fn means(bins: &HashMap<i32, Vec<f64>>, at: &[i32]) -> Vec<f64> {
        at.iter()
            .map(|bin| {
                let values = &bins[bin];
                values.iter().sum::<f64>() / values.len() as f64
            })
            .collect()
    }

    /// Sky plan U5 test 1 (gap-1-4 §3 and §9): at the captured seed, the highland slab's mean
    /// stone count by floor(d) over its five captured hexes and the undead slab's mean thickness
    /// by half-block bin of d over its four are the capture's within 0.5, over the columns holding
    /// stone; the undead alternate (−5, 3) is land on 0.97 or more of its columns at every floor(d)
    /// from 0 to 6.
    #[test]
    fn the_slab_rims_match_the_capture() {
        let ground = ground();
        let land = ground.sky().unwrap().land();
        let layout = land.layout();
        let measure = |hexes: &[(i32, i32)], biome: Biome, bin: fn(f64) -> i32, stone: bool| {
            let (mut bins, mut land_share) = (HashMap::<i32, Vec<f64>>::new(), [[0.0; 2]; 7]);
            for hex in hexes.iter().map(|&(q, r)| Hex::new(q, r)) {
                for (x, z, d) in rim(layout, hex) {
                    let ground = land.ground_at(x, z).unwrap();
                    assert_eq!(land.biome_at(x, z), Some(biome), "{hex:?}");
                    let column = land.column(x, z);
                    let count = (column.iter())
                        .filter(|(_, cell)| *cell == land.cells(ground).stone)
                        .count();
                    if let Some(share) = land_share.get_mut(d as usize) {
                        share[0] += f64::from(u8::from(!column.is_empty()));
                        share[1] += 1.0;
                    }
                    if count > 0 {
                        let value = if stone { count } else { column.len() };
                        bins.entry(bin(d)).or_default().push(value as f64);
                    }
                }
            }
            (bins, land_share.map(|[land, all]| land / all))
        };
        let highland = [(-4, 0), (-7, 7), (-9, 9), (-9, 11), (-11, 15)];
        let (bins, _) = measure(&highland, Biome::IslandsHighlandsBig, |d| d as i32, true);
        let got = means(&bins, &[0, 1, 2, 5, 10, 20, 24]);
        let want = [1.83, 4.61, 8.09, 18.44, 35.73, 67.03, 68.57];
        let near =
            |got: &[f64], want: &[f64]| (got.iter().zip(want)).all(|(g, w)| (g - w).abs() <= 0.5);
        assert!(near(&got, &want), "highland stone {got:.2?}");
        let undead = [(-5, 3), (-5, 1), (-7, 5), (-9, 13)];
        let half = |d: f64| (d * 2.0) as i32;
        let (bins, _) = measure(&undead, Biome::IslandsUndeadBig, half, false);
        let got = means(&bins, &[2, 8, 20, 40, 47]);
        let want = [2.68, 7.85, 19.16, 35.91, 37.0];
        assert!(near(&got, &want), "undead thickness {got:.2?}");
        let (_, share) = measure(&[(-5, 3)], Biome::IslandsUndeadBig, half, false);
        assert!(share.iter().all(|&s| s >= 0.97), "(-5, 3) land {share:.3?}");
    }

    /// Sky plan U5 test 2 (gen-radiant_bigisland §4): the radiant home on the captured two-hex
    /// clump (−5, 2) + (−6, 3). Pooled over noise seeds on the captured layout (one clump's
    /// patches are too few for a share): its interior's stone level is 92 on 44 % and 101 on
    /// 35 %, ±3 points; off the inner edge's pinch, its median thickness by the distance to
    /// another zone's column (the capture's chamfer, floored) tracks §4.3's within 2 from 1 to 20.
    /// At the captured seed, on the inner edge, a map column more than 44 from every foreign
    /// column is full (U = S − bottom ≥ 21), and some map column there is not (the pinch).
    #[test]
    fn the_radiant_home_stands_on_its_two_hex_clump() {
        let key = WorldKey::of(SKYLANDS).unwrap();
        let world = TierWorld::adventure2(key, ZoneLevel::new(8).unwrap(), SEED);
        let (recipe, layout) = (world.recipe().unwrap(), world.layout().unwrap());
        let clump = [Hex::new(-5, 2), Hex::new(-6, 3)];
        let home = layout.zone_of(clump[0]);
        assert_eq!((home, layout.zone_of(clump[1])), (Some(11), Some(11)));
        // The block columns around the clump, by hex.
        let [low, high] = bounds(&layout, &clump, 64);
        let nz = high[1] - low[1] + 1;
        let index = |x: i32, z: i32| ((x - low[0]) * nz + z - low[1]) as usize;
        let hexes: Vec<Hex> = (low[0]..=high[0])
            .flat_map(|x| (low[1]..=high[1]).map(move |z| (x, z)))
            .map(|(x, z)| layout.column_hex(x, z))
            .collect();
        let foreign = |x: i32, z: i32| layout.zone_of(hexes[index(x, z)]) != home;
        // Each column's distance to the nearest column whose hex `source` takes, by the capture's
        // 8-neighbour chamfer (1, √2): a pass down the grid, then one back up.
        let inner: Vec<(i32, i32)> = (low[0] + 1..high[0])
            .flat_map(|x| (low[1] + 1..high[1]).map(move |z| (x, z)))
            .collect();
        let chamfer = |source: &dyn Fn(Hex) -> bool| {
            let mut d: Vec<f64> = (hexes.iter())
                .map(|&hex| if source(hex) { 0.0 } else { f64::INFINITY })
                .collect();
            let diagonal = 2_f64.sqrt();
            let steps = [
                (-1, -1, diagonal),
                (-1, 0, 1.0),
                (-1, 1, diagonal),
                (0, -1, 1.0),
            ];
            for sign in [1, -1] {
                for k in 0..inner.len() {
                    let (x, z) = inner[if sign == 1 { k } else { inner.len() - 1 - k }];
                    for (dx, dz, step) in steps {
                        let from = d[index(x + sign * dx, z + sign * dz)] + step;
                        let at = &mut d[index(x, z)];
                        *at = at.min(from);
                    }
                }
            }
            d
        };
        let zone = chamfer(&|hex| layout.zone_of(hex) != home);
        let to = clump.map(|hex| chamfer(&|other| other == hex));
        let other = |i: usize| to[usize::from(hexes[i] == clump[0])][i];
        // The rim's columns, every third each way, and the interior's, every ninth.
        let samples: Vec<(i32, i32, usize)> = (low[0]..=high[0])
            .step_by(3)
            .flat_map(|x| (low[1]..=high[1]).step_by(3).map(move |z| (x, z)))
            .map(|(x, z)| (x, z, index(x, z)))
            .filter(|&(_, _, i)| clump.contains(&hexes[i]))
            .filter(|&(x, z, i)| {
                let sparse = (x - low[0]) % 9 == 0 && (z - low[1]) % 9 == 0;
                zone[i] < 21.0 || (zone[i].min(other(i)) >= 22.0 && sparse)
            })
            .collect();
        let (mut levels, mut thick) = ([0_u32; 3], vec![Vec::new(); 21]);
        for seed in 0..48 {
            let land = Land::new(&recipe, layout.clone(), seed);
            for &(x, z, i) in &samples {
                if let Some(bin) = thick.get_mut(zone[i] as usize) {
                    let column = (seed < 12 && other(i) >= 21.0).then(|| land.column(x, z));
                    bin.extend(column.filter(|c| !c.is_empty()).map(|c| c.len()));
                    continue;
                }
                let column = land.column(x, z);
                let stone = land.cells(land.ground_at(x, z).unwrap()).stone;
                let level = (column.iter().rev()).find(|(_, cell)| *cell == stone);
                levels[0] += u32::from(level.is_some_and(|&(y, _)| y == 92));
                levels[1] += u32::from(level.is_some_and(|&(y, _)| y == 101));
                levels[2] += 1;
            }
        }
        let share = |n: u32| f64::from(n) / f64::from(levels[2]);
        let (at_92, at_101) = (share(levels[0]), share(levels[1]));
        assert!(
            (at_92 - 0.44).abs() <= 0.03 && (at_101 - 0.35).abs() <= 0.03,
            "S {at_92:.3} {at_101:.3}"
        );
        let at = [1, 2, 3, 4, 5, 6, 8, 10, 12, 14, 16, 18, 20];
        let want = [2, 4, 6, 8, 10, 12, 16, 22, 26, 31, 36, 42, 44];
        let medians: Vec<usize> = (at.iter())
            .map(|&d| {
                let bin = &mut thick[d];
                bin.sort_unstable();
                bin[bin.len() / 2]
            })
            .collect();
        assert!(
            (medians.iter().zip(want)).all(|(&got, want)| got.abs_diff(want) <= 2),
            "thickness p50 {medians:?}"
        );
        // The map columns on the inner edge at the captured seed: bridged ones full, some pinched.
        let ground = ground();
        let land = ground.sky().unwrap().land();
        let (mut bridged, mut pinched) = (0, 0);
        for x0 in (low[0]..=high[0] - COLUMN_EDGE).filter(|x| x.rem_euclid(COLUMN_EDGE) == 0) {
            for z0 in (low[1]..=high[1] - COLUMN_EDGE).filter(|z| z.rem_euclid(COLUMN_EDGE) == 0) {
                let inside: Vec<(i32, i32)> = (x0..x0 + COLUMN_EDGE)
                    .flat_map(|x| (z0..z0 + COLUMN_EDGE).map(move |z| (x, z)))
                    .filter(|&(x, z)| clump.contains(&hexes[index(x, z)]))
                    .collect();
                let holds = |hex: &Hex| inside.iter().any(|&(x, z)| hexes[index(x, z)] == *hex);
                if !clump.iter().all(holds) {
                    continue;
                }
                if !fields::bridged(x0, z0, 44.0, foreign) {
                    pinched += 1;
                    continue;
                }
                bridged += 1;
                for (x, z) in inside {
                    let column = land.column(x, z);
                    let stone = land.cells(land.ground_at(x, z).unwrap()).stone;
                    let level = (column.iter().rev()).find(|(_, cell)| *cell == stone);
                    let under = level.zip(column.first()).map(|(s, bottom)| s.0 - bottom.0);
                    assert!(under >= Some(21), "{x} {z}: {under:?}");
                }
            }
        }
        assert!(bridged > 0 && pinched > 0, "{bridged} {pinched}");
    }
}
