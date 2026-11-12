//! Cornerstone lots in an adventure world's ground (docs/worldgen.md section 10): the map columns
//! its plots stand on ([`crate::PlotSpec`]), each a pit filled with the cornerstone base. The
//! counts are the goldens' adventure worlds' (seven worlds, 144 lots, 82 plots on them,
//! 2026-11-01), per zone.
//!
//! - A map column is a lot by a draw of its own and its zone's share, biomes.yaml's: the starting
//!   zones' or the biome's (OBSERVED: each zone's `cornerstones` layer fills a share of its
//!   columns, some 9 % in the starting zones, 0.9 to 2.4 % in the biomes, none in Sundered
//!   Uplands). Of two that share an edge only the lower draw is one, and the draws are taken
//!   against the threshold that keeps the share (`threshold`). The starting zones fit that
//!   (OBSERVED: another lot within a column of 19 of their 60 lots and within two of 56; the rule
//!   over the same captured columns gives 19 and 50). The biomes' spacing is INFERRED: their
//!   `cornerstones01` zones hold lots a little apart (within two columns 6 of 59, within three
//!   17; the rule 14 and 25, and no wider gap fits: one of two columns gives 12 and 24, one of
//!   three none within two), the highlands' `cornerstones03` zones closer (two pairs share an
//!   edge, within three columns 20 of 22; the rule 14). None lies on the spawn's plateau or near
//!   a dungeon.
//! - Its floor, the plot's, lies at the median of its ground's surface, so that its base lies a
//!   block under the ground around it (OBSERVED: the floor less the median ground just outside is
//!   0 at 27 of the 82 plots, its median, −19 to −1 at 29, 1 at 24 and 2 at 2); a lot whose floor
//!   would lie on the shore or in the sea is none.
//! - Under the floor lie [`LOT_DEPTH`] cells of [`LOT_BASE`] (OBSERVED, every lot); no cave opens
//!   it, and nothing grows or stands in it. Over it lies air, but for the decorations standing
//!   beside it, which may reach over it (OBSERVED: 25 of the 81 free plots' lots hold such cells,
//!   in at most 64 of their 256 block columns; 15 of 23 in the highlands, 5 of 46 in the starting
//!   zones and 5 of 12 elsewhere).
//! - Its plot stands on the edge over the lowest ground outside, facing in (OBSERVED: 58 of 79
//!   plots, where a draw would give a quarter), a tie going by `FACINGS`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use trove_content::kiwi::Cell;

use super::dungeons::CLEAR_MARGIN;
use super::underground::unit;
use super::{AdventureGround, PLATEAU_RADIUS, PLATEAU_RAMP, SEA_LEVEL, solid};
use crate::columns::{COLUMN_EDGE, FNV_START, column_origin, fnv};
use crate::cornerstone::PlotSpec;
use crate::data::Data;
use crate::worldgen::mix;
use crate::worlds::ZoneRole;

/// The cells of the cornerstone base under a lot's floor (OBSERVED: 51-cell stacks in every lot
/// of the goldens).
pub const LOT_DEPTH: i32 = 51;

/// The cornerstone base, kind 6 value 0 (OBSERVED: all but 50 of the goldens' 1.6 million).
pub const LOT_BASE: Cell = solid(6, 0);

/// Where a lot's ground is read, along each axis of its column: its quarters and middle.
const SAMPLES: [i32; 3] = [4, 8, 11];

/// How far out of a lot's edge the ground outside is read, in blocks (ours).
const OUTSIDE: i32 = 2;

/// The facings in the order a tie of the ground outside goes, the most common first (OBSERVED:
/// 40, 25, 18 and 8 of the goldens' 91 adventure plots).
const FACINGS: [u8; 4] = [1, 3, 0, 2];

/// A lot: its plot's floor and facing ([`PlotSpec`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lot {
    pub(super) floor: i32,
    pub(super) facing: u8,
}

/// The lots of a ground by their columns' origins, and the digest of the shares drawn with.
#[derive(Debug, Default)]
pub(super) struct Lots {
    by_origin: BTreeMap<[i32; 2], Lot>,
    digest: Option<u64>,
}

impl Lots {
    /// The digest of the shares, `None` for a ground without lots drawn.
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
                ZoneRole::Start => data.starting_lots(),
                ZoneRole::Edge | ZoneRole::Biome => data.lots(zone.biome),
            })
            .collect();
        let mut digest = FNV_START;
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
            .collect();
        self.lots = Arc::new(Lots {
            by_origin,
            digest: Some(digest),
        });
        self.cells = super::CellMemo::default();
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

    /// The lot of the map column at `origin`, drawn as one: none on the spawn's plateau, near a
    /// dungeon, or on the shore or in the sea (module docs).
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
        let (m, last) = (CLEAR_MARGIN, COLUMN_EDGE - 1);
        let near_dungeon = self.dungeons_by_column([x, z]).iter().any(|dungeon| {
            let ([x0, z0], [x1, z1]) = dungeon.extent();
            x0 - m <= x + last && x1 + m >= x && z0 - m <= z + last && z1 + m >= z
        });
        if near_dungeon {
            return None;
        }
        let median = |mut heights: Vec<i32>| {
            heights.sort_unstable();
            heights[heights.len() / 2]
        };
        let ground = SAMPLES
            .iter()
            .flat_map(|&i| SAMPLES.map(|j| self.unpadded_height(x + i, z + j)))
            .collect();
        let floor = median(ground);
        if floor <= SEA_LEVEL + 2 {
            return None;
        }
        let outside = |facing: u8| {
            let (out, end) = (-OUTSIDE, last + OUTSIDE);
            median(
                SAMPLES
                    .map(|i| match facing {
                        0 => self.unpadded_height(x + i, z + out),
                        1 => self.unpadded_height(x + out, z + i),
                        2 => self.unpadded_height(x + i, z + end),
                        _ => self.unpadded_height(x + end, z + i),
                    })
                    .to_vec(),
            )
        };
        let facing = FACINGS.into_iter().min_by_key(|&facing| outside(facing))?;
        Some(Lot { floor, facing })
    }
}

/// The draw under which a map column of a zone of `share` is a candidate: the `t` at which the
/// columns whose draw lies under `t` and under each of their four neighbours' that does, `(1 - (1 -
/// t)^5) / 5` of them, are `share` of all (bisection, exact on every machine); 1 past a fifth, 0
/// for none.
fn threshold(share: f64) -> f64 {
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
