//! Cornerstone lots in an adventure world's ground (docs/worldgen.md section 10): the map columns
//! its plots stand on ([`crate::PlotSpec`]), each a pit filled with the cornerstone base. The
//! counts are the goldens' adventure worlds' (seven worlds, 144 lots, 82 plots on them),
//! per zone.
//!
//! - A map column is a lot by a draw of its own and its zone's share, biomes.yaml's (OBSERVED: each
//!   zone's `cornerstones` layer fills some 9 % in the starting zones, 0.9 to 2.4 % in the biomes,
//!   none in Sundered Uplands), only the lower of two that share an edge (`threshold`). The
//!   starting zones fit that (OBSERVED: another lot within a column of 19 of their 60 lots and
//!   within two of 56; the rule gives 19 and 50); the biomes' spacing is INFERRED (`cornerstones01`
//!   lots within two columns 6 of 59, within three 17; the rule 14 and 25). None lies on the
//!   spawn's plateau, near a dungeon or a spawn shrine or on its ramp.
//! - Its floor lies at the median of its ground's surface (OBSERVED: the floor less the median
//!   ground just outside is 0 at 27 of the 82 plots, its median, −19 to −1 at 29, 1 at 24 and 2 at
//!   2), over [`LOT_DEPTH`] cells of [`LOT_BASE`] (OBSERVED, every lot), air above but for
//!   decorations beside it (OBSERVED: 25 of the 81 free plots' lots, in at most 64 of their 256
//!   block columns; 15 of 23 in the highlands, 5 of 46 in the starting zones, 5 of 12 elsewhere).
//! - On a slope or a cliff's edge the floor sinks to `RISE` over the ground just outside its
//!   lowest side, so the base never stands out of the ground there; a lot that would sink more
//!   than `SUNK` under the ground around is none. OBSERVED in the 582 lots of a 12-world
//!   capture, read as here: the floor stands 1 over its lowest side at 61 %, 2 at 23 %, more at
//!   10 % (up to 9 over the side's whole edge); under the ground around at 40 %, down to 31.
//! - Its plot stands on the edge over the lowest ground outside, facing in (OBSERVED: 58 of 79
//!   plots), a tie going by `FACINGS`.
//! - In the Sky Realm (docs/worldgen.md section 11) lots lie on the big island alone (OBSERVED:
//!   only its zone names a `cornerstones` layer, 164 lots on 9.9 % of its columns), the arrival's
//!   hex none, within the slab row's `lot_reach` of the spawn, each on ground at every column
//!   read, its floor the slab row's `lot_sink` under its ground's median.
//! - None lies where its zone's shape keeps the ground clear (`Shape::reserved`: a ramp's disc).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use libretrv_content::kiwi::Cell;

use super::dungeons::CLEAR_MARGIN;
use super::shapes::GroundCtx;
use super::underground::unit;
use super::{AdventureGround, PLATEAU_RADIUS, PLATEAU_RAMP, solid};
use crate::columns::{COLUMN_EDGE, FNV_START, column_origin, fnv};
use crate::cornerstone::PlotSpec;
use crate::data::Data;
use crate::worldgen::mix;
use crate::worlds::{Realm, ZoneRole};

/// The cells of the cornerstone base under a lot's floor (OBSERVED: 51-cell stacks in every lot
/// of the goldens).
pub const LOT_DEPTH: i32 = 51;

/// The version of where lots lie and stand, in their digest and so in the terrain's profile id:
/// stored edits sit on them (2: floors sink on slopes).
const LOTS_VERSION: u32 = 2;

/// The cornerstone base, kind 6 value 0 (OBSERVED: all but 50 of the goldens' 1.6 million).
pub const LOT_BASE: Cell = solid(6, 0);

/// Where a lot's ground is read, along each axis of its column: its quarters and middle.
const SAMPLES: [i32; 3] = [4, 8, 11];

/// How far out of a lot's edge the ground outside is read, in blocks (ours).
const OUTSIDE: i32 = 2;

/// How far a lot's floor may stand over the ground just outside its lowest side, in blocks: the
/// goldens' bound on the floor less the median ground outside (module docs), held on every side.
const RISE: i32 = 2;

/// How far a sunk lot's floor may lie under the median ground just outside it, in blocks
/// (OBSERVED: the deepest of the capture's 582 lots, module docs).
const SUNK: i32 = 31;

/// The facings in the order a tie of the ground outside goes, the most common first (OBSERVED:
/// 40, 25, 18 and 8 of the goldens' 91 adventure plots).
const FACINGS: [u8; 4] = [1, 3, 0, 2];

/// A lot: its plot's floor and facing ([`PlotSpec`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lot {
    pub(super) floor: i32,
    pub(super) facing: u8,
}

/// The lots of a ground by their columns' origins, and the digest of their version and the shares
/// drawn with.
#[derive(Debug, Default)]
pub(super) struct Lots {
    by_origin: BTreeMap<[i32; 2], Lot>,
    digest: Option<u64>,
}

impl Lots {
    /// The digest of their version and the shares, `None` for a ground without lots drawn.
    pub(super) fn digest(&self) -> Option<u64> {
        self.digest
    }
}

impl AdventureGround {
    /// The ground with its cornerstone lots, by `data`'s shares (module docs). It reads the
    /// dungeons, so it comes after [`AdventureGround::with_dungeons`] and
    /// [`AdventureGround::with_placed`].
    #[must_use]
    pub fn with_lots(mut self, data: &Data) -> Self {
        let shares: Vec<f64> = self
            .recipe
            .zones
            .iter()
            .map(|zone| match zone.role {
                ZoneRole::Start if self.recipe.realm != Realm::Sky => data.starting_lots(),
                _ => data.lots(zone.biome),
            })
            .collect();
        let mut digest = FNV_START;
        fnv(&mut digest, &LOTS_VERSION.to_le_bytes());
        for share in &shares {
            fnv(&mut digest, &share.to_bits().to_le_bytes());
        }
        let thresholds: Vec<f64> = shares.iter().map(|&share| threshold(share)).collect();
        // The map columns of the cells of a zone with a share, two hexes wide around their sites.
        let size = self.layout.hex_size().map(|edge| 2.0 * edge);
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (&hex, &zone) in &self.zones {
            if zone.is_some_and(|zone| shares[zone] > 0.0) {
                let site = self.layout.site(hex);
                for axis in 0..2 {
                    low[axis] = low[axis].min(site[axis] - size[axis]);
                    high[axis] = high[axis].max(site[axis] + size[axis]);
                }
            }
        }
        // The Sky Realm's zones run on without end: its lots lie within its reach of the spawn.
        if self.sky.is_some() {
            let reach = self
                .sky_slabs()
                .map(|slab| slab.lot_reach)
                .max()
                .unwrap_or(0) as f32;
            let spawn = self.spawn.map(|v| v as f32);
            low = [spawn[0] - reach, spawn[1] - reach];
            high = [spawn[0] + reach, spawn[1] + reach];
        }
        // Within the zones' few rings: the conversions are exact after the floor.
        let [low, high] = [low, high].map(|at| at.map(|v| column_origin(v.floor() as i32, 0)[0]));
        let mut drawn = HashMap::new();
        for x in (low[0]..=high[0]).step_by(COLUMN_EDGE as usize) {
            for z in (low[1]..=high[1]).step_by(COLUMN_EDGE as usize) {
                if let Some(draw) = self.lot_draw([x, z], &thresholds) {
                    drawn.insert([x, z], draw);
                }
            }
        }
        let beside = |[x, z]: [i32; 2]| {
            let e = COLUMN_EDGE;
            [[x - e, z], [x + e, z], [x, z - e], [x, z + e]]
        };
        let by_origin = drawn
            .iter()
            .filter(|&(&origin, draw)| {
                beside(origin)
                    .iter()
                    .all(|n| drawn.get(n).is_none_or(|other| other > draw))
            })
            .filter_map(|(&origin, _)| Some((origin, self.lot_at(origin)?)))
            .collect::<BTreeMap<[i32; 2], Lot>>();
        if let Some(sky) = &self.sky {
            let floors = by_origin.iter().map(|(&at, lot)| (at, lot.floor)).collect();
            self.sky = Some(Arc::new(
                super::sky::SkyGround::clone(sky).with_lots(floors),
            ));
        }
        self.lots = Arc::new(Lots {
            by_origin,
            digest: Some(digest),
        });
        self.forget();
        self
    }

    /// The plots of its lots, by their columns' origins.
    #[must_use]
    pub fn plots(&self) -> Vec<PlotSpec> {
        self.lots
            .by_origin
            .iter()
            .map(|(&origin, lot)| PlotSpec {
                origin,
                floor: lot.floor,
                facing: lot.facing,
            })
            .collect()
    }

    /// Whether it has no lot.
    pub(super) fn plots_empty(&self) -> bool {
        self.lots.by_origin.is_empty()
    }

    /// The lot whose column holds the block column `(x, z)`.
    pub(super) fn lot_of(&self, x: i32, z: i32) -> Option<Lot> {
        self.lots.by_origin.get(&column_origin(x, z)).copied()
    }

    /// The cornerstone base, where the block column `(x, z)` holds a lot's at `y`.
    pub(super) fn lot_cell(&self, x: i32, y: i32, z: i32) -> Option<Cell> {
        let lot = self.lot_of(x, z)?;
        (lot.floor - LOT_DEPTH..lot.floor)
            .contains(&y)
            .then_some(LOT_BASE)
    }

    /// The draw of the map column at `origin` when it is under its zone's threshold.
    fn lot_draw(&self, [x, z]: [i32; 2], thresholds: &[f64]) -> Option<f64> {
        let middle = COLUMN_EDGE / 2;
        let threshold = thresholds[self.zone_at(x + middle, z + middle)?];
        let draw = unit(mix(
            self.seed ^ mix(0x10_7500 ^ mix((x as u64) ^ mix(z as u64)))
        ));
        (draw < threshold).then_some(draw)
    }

    /// The Sky Realm's slab rows of its zones' biomes.
    fn sky_slabs(&self) -> impl Iterator<Item = &'static super::sky::land::Slab> + '_ {
        self.recipe
            .zones
            .iter()
            .filter_map(|zone| zone.biome.row().sky.as_ref()?.slab.as_ref())
    }

    /// The ground's height a lot reads at the block column `(x, z)`: the land's before the
    /// dungeons' floors, the Sky Realm's natural ground's (-1 over the void).
    fn lot_ground(&self, x: i32, z: i32) -> i32 {
        match &self.sky {
            Some(sky) => sky.land_top(x, z),
            None => self.unpadded_height(x, z),
        }
    }

    /// The lot of the map column at `origin`, drawn as one: none on the spawn's plateau, near a
    /// dungeon or a spawn shrine, or on the shore or in the sea, nor over the void (module docs).
    fn lot_at(&self, [x, z]: [i32; 2]) -> Option<Lot> {
        let (edge, far) = (f64::from(COLUMN_EDGE), PLATEAU_RADIUS + PLATEAU_RAMP);
        let gap =
            |spawn: f64, low: i32| (f64::from(low) - spawn).max(spawn - f64::from(low) - edge);
        let (dx, dz) = (
            gap(self.spawn[0], x).max(0.0),
            gap(self.spawn[1], z).max(0.0),
        );
        if dx * dx + dz * dz <= far * far {
            return None;
        }
        // Off each dungeon's ramp, where the ground eases back to its floor.
        let last = COLUMN_EDGE - 1;
        let near = self.dungeons_by_column([x, z]);
        let shrines = self.shrines().iter().map(|shrine| &shrine.dungeon);
        let near_dungeon = near.iter().chain(shrines).any(|dungeon| {
            let m = dungeon.ramp().max(CLEAR_MARGIN);
            let ([x0, z0], [x1, z1]) = dungeon.extent();
            x0 - m <= x + last && x1 + m >= x && z0 - m <= z + last && z1 + m >= z
        });
        if near_dungeon {
            return None;
        }
        // Off what its zone's shape keeps clear (a ramp's disc).
        let middle = COLUMN_EDGE / 2;
        let ground = self.ground_at(x + middle, z + middle);
        let ctx = GroundCtx::new(self, ground);
        if (self.shape_of(ground)).reserved(&ctx, [x, z], [x + last, z + last]) {
            return None;
        }
        let median = |mut heights: Vec<i32>| {
            heights.sort_unstable();
            heights[heights.len() / 2]
        };
        let ground: Vec<i32> = SAMPLES
            .iter()
            .flat_map(|&i| SAMPLES.map(|j| self.lot_ground(x + i, z + j)))
            .collect();
        if ground.iter().any(|&y| y < 0) {
            return None;
        }
        let sink = self
            .zone_at(x + middle, z + middle)
            .and_then(|zone| {
                self.recipe.zones[zone]
                    .biome
                    .row()
                    .sky
                    .as_ref()?
                    .slab
                    .as_ref()
            })
            .map_or(0, |slab| slab.lot_sink);
        let (out, end) = (-OUTSIDE, last + OUTSIDE);
        let outside = FACINGS.map(|facing| {
            SAMPLES.map(|i| match facing {
                0 => self.lot_ground(x + i, z + out),
                1 => self.lot_ground(x + out, z + i),
                2 => self.lot_ground(x + i, z + end),
                _ => self.lot_ground(x + end, z + i),
            })
        });
        let sides = outside.map(|side| median(side.to_vec()));
        let (side, _) = sides.iter().enumerate().min_by_key(|&(_, &y)| y)?;
        // Sunk to the lowest side's ground but for the void's, unless deeper than the official's.
        let mut floor = median(ground) - sink;
        if let Some(&low) = sides.iter().filter(|&&y| y >= 0).min() {
            floor = floor.min(low + RISE);
        }
        if median(outside.concat()) - floor > SUNK {
            return None;
        }
        let sea = self.sea_level();
        let liquid = (self.liquid_top(x + middle, z + middle)).map_or(sea, |(top, _)| top);
        if floor <= sea.max(liquid) + 2 {
            return None;
        }
        Some(Lot {
            floor,
            facing: FACINGS[side],
        })
    }
}

/// The draw under which a map column of a zone of `share` is a candidate: the `t` at which the
/// columns whose draw lies under `t` and under each of their four neighbours' that does, `(1 - (1 -
/// t)^5) / 5` of them, are `share` of all (bisection, exact on every machine); 1 past a fifth, 0
/// for none.
pub(crate) fn threshold(share: f64) -> f64 {
    let kept = |t: f64| {
        let rest = 1.0 - t;
        (1.0 - rest * rest * rest * rest * rest) / 5.0
    };
    if share <= 0.0 {
        return 0.0;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..64 {
        let middle = (low + high) / 2.0;
        if kept(middle) < share {
            low = middle;
        } else {
            high = middle;
        }
    }
    high
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::tests::ground;

    /// A Novice world's lots in its dells, on its highlands' slopes and by its spires' cliffs: the
    /// base never stands out of the ground just outside its lowest side; on a slope the floor
    /// sinks instead, never deeper than the official's (wg2 rig, wave 2: grey towers out of
    /// dells).
    #[test]
    fn a_lot_sinks_into_a_slope_instead_of_standing_out_of_it() {
        let bare = ground(0, 31);
        let g = ground(0, 31).with_lots(Data::builtin());
        let median = |mut heights: Vec<i32>| {
            heights.sort_unstable();
            heights[heights.len() / 2]
        };
        let mut sunk = 0;
        for plot in g.plots() {
            let [x, z] = plot.origin;
            let (out, end) = (-OUTSIDE, COLUMN_EDGE - 1 + OUTSIDE);
            let read = |[dx, dz]: [i32; 2]| bare.height(x + dx, z + dz);
            let outside = [0, 1, 2, 3]
                .map(|side| SAMPLES.map(|i| read([[i, out], [out, i], [i, end], [end, i]][side])));
            let lowest = outside.iter().map(|side| median(side.to_vec())).min();
            assert!(
                plot.floor <= lowest.unwrap() + RISE,
                "{plot:?} over {outside:?}"
            );
            let around = median(outside.concat());
            assert!(plot.floor >= around - SUNK, "{plot:?} under {outside:?}");
            let inside = SAMPLES.iter().flat_map(|&i| SAMPLES.map(|j| read([i, j])));
            sunk += usize::from(plot.floor < median(inside.collect()));
        }
        assert!(sunk > 0, "no lot on a slope");
    }
}
