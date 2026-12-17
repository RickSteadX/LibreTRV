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
//!
//! A gem world whose file gives `placement.lots` ([`LotRules`], the Drowned World's) lays its lots
//! by those instead (notes/water/plan.md D13a; OBSERVED, notes/water/gap-2-5.md section 8):
//! - Its lowest side is the edge whose 32 block columns 1 to 2 outside it have the lowest median
//!   top, the sea's top where it covers them, a tie going by `FACINGS`; the plot stands on it.
//! - Its base's top is that median clamped to the rules' `top`, the plot's floor one over it; a
//!   map column whose lowest side lies over the most is none, as is one whose ring (the block
//!   columns 1 to 2 around it) is all sea.
//! - A map column is a lot by a draw of its own under its zone's share, the sum of its f9 layers'
//!   rows: their `dry` share where its ring holds no sea, their `wet` share where it does. Of two
//!   that touch, corners too, only the lower draw stands, the shares made up for that
//!   (`kept_threshold` over 8 neighbours).
//! - Its centre lies the rules' `inset` inside its hex's straight cell, `large_clear` from a
//!   Large's square's centre (Chebyshev) and `record_clear` from a dungeon's record; none on the
//!   spawn's plateau, near a dungeon or a spawn shrine.
//!
//! An island world whose file gives `placement.island_lots` ([`IslandLots`], the Cursed
//! Skylands') reads each map column's row from its ground's zone's cornerstone layer, by the
//! ground's biome, an alternate ground's from the layer's `alt` rows (notes/sky/plan.md U9):
//! - A map column is a lot by a draw under its row's `share`: a point of the row's lattice, every
//!   second map column of every second row, each row shifted one (INFERRED, the start's nearest
//!   lots 32 and 35.8 apart), else only the lower of two that share an edge (`threshold`).
//! - Its ground is its natural top, the low ground under a pond plate for a row that lays lots
//!   through plates (OBSERVED, gen-highlands_lakes section 16: none on a plate); its block columns
//!   and those `margin` around it all land of its own ground (ours: no other ground is read); at
//!   least `ring_land` of its ring so.
//! - Its base's top is the row's `stat` of the tops `ring` blocks around it, plus an offset drawn
//!   by the row's weights (OBSERVED per row); the plot on the side whose ground just outside is the
//!   lowest, the void lowest of all, a tie going by `FACINGS`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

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

/// The version of where a gem world's lots lie and stand, in their digest ([`LotRules`]).
const GEM_LOTS_VERSION: u32 = 1;

/// How far out of a gem world's lot its ring and sides are read, in blocks (OBSERVED: the 1 to 2
/// block ring, notes/water/gap-2-5.md section 8.2).
const GEM_RING: i32 = 2;

/// The neighbours a gem world's lot keeps clear of: none touches another, corners too.
const GEM_NEIGHBOURS: i32 = 8;

/// Where a gem world's cornerstone lots lie (its file's `placement.lots`; module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LotRules {
    /// The shares of a zone's map columns each of its f9 layers makes lots of, by the layer's
    /// path.
    pub layers: BTreeMap<String, LotShares>,
    /// The least and the most top of a lot's base.
    pub top: [i32; 2],
    /// How far inside its hex's straight cell a lot's centre lies at least.
    pub inset: f64,
    /// How far from a Large's square's centre a lot's centre lies at least, the larger of x and z.
    pub large_clear: i32,
    /// How far from a dungeon's map record a lot's centre lies at least.
    pub record_clear: f64,
    #[serde(rename = "src")]
    _src: String,
}

/// The shares of the low map columns a lot layer makes lots of (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LotShares {
    /// Of those whose ring holds no sea.
    #[serde(default)]
    pub dry: f64,
    /// Of those whose ring holds some.
    #[serde(default)]
    pub wet: f64,
    #[serde(rename = "src")]
    _src: String,
}

/// The version of where an island world's lots lie and stand, in their digest ([`IslandLots`]).
const ISLAND_LOTS_VERSION: u32 = 1;

/// Where an island world's cornerstone lots lie (its file's `placement.island_lots`; module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IslandLots {
    /// Each cornerstone layer's rows, by the layer's path.
    pub layers: BTreeMap<String, IslandLayer>,
    #[serde(rename = "src")]
    _src: String,
}

/// A cornerstone layer's rows, by the biome of the ground they lie on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IslandLayer {
    /// On a zone's own ground.
    #[serde(default)]
    pub rows: BTreeMap<String, IslandRow>,
    /// On an alternate ground.
    #[serde(default)]
    pub alt: BTreeMap<String, IslandRow>,
}

/// How an island ground's lots lie and stand (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IslandRow {
    /// The chance a map column is a lot, a point of the lattice on a lattice.
    pub share: f64,
    /// Whether its lots lie on the lattice.
    #[serde(default)]
    pub lattice: bool,
    /// How far around a lot its ground holds land at least, in blocks.
    #[serde(default)]
    pub margin: i32,
    /// How far around a lot its tops are read, in blocks.
    pub ring: i32,
    /// The share of those tops under its base's top before the offset (0.5 their median).
    pub stat: f64,
    /// The offsets of its base's top from the stat, each with its weight.
    pub offsets: BTreeMap<i32, f64>,
    /// The least share of its ring on land.
    #[serde(default)]
    pub ring_land: f64,
    /// Whether its lots lie on the low ground under a pond plate.
    #[serde(default)]
    pub through_plates: bool,
    #[serde(rename = "src")]
    _src: String,
}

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
        if let Some(rules) = self
            .gem_rules()
            .and_then(|rules| rules.island_lots.as_ref())
        {
            return self.with_island_lots(rules);
        }
        if let Some(rules) = self.gem_rules().and_then(|rules| rules.lots.as_ref()) {
            return self.with_gem_lots(rules);
        }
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
        let (mut low, mut high) = self.lot_area(|zone| shares[zone] > 0.0);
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

    /// The ground with a gem world's lots by `rules` (module docs).
    fn with_gem_lots(mut self, rules: &LotRules) -> Self {
        let shares: Vec<[f64; 2]> = (self.recipe.zones.iter())
            .map(|zone| {
                (zone.layers.iter())
                    .filter_map(|layer| rules.layers.get(*layer))
                    .fold([0.0, 0.0], |[dry, wet], row| [dry + row.dry, wet + row.wet])
            })
            .collect();
        let mut digest = FNV_START;
        fnv(&mut digest, &GEM_LOTS_VERSION.to_le_bytes());
        fnv(&mut digest, format!("{rules:?}").as_bytes());
        let thresholds: Vec<[f64; 2]> = (shares.iter())
            .map(|pair| pair.map(|share| kept_threshold(share, GEM_NEIGHBOURS)))
            .collect();
        let (low, high) = self.lot_area(|zone| shares[zone].iter().any(|&share| share > 0.0));
        let [low, high] = [low, high].map(|at| at.map(|v| column_origin(v.floor() as i32, 0)[0]));
        let middle = COLUMN_EDGE / 2;
        let most = thresholds.iter().flatten().fold(0.0, |a: f64, &b| a.max(b));
        let mut drawn: HashMap<[i32; 2], (f64, Lot)> = HashMap::new();
        for x in (low[0]..=high[0]).step_by(COLUMN_EDGE as usize) {
            for z in (low[1]..=high[1]).step_by(COLUMN_EDGE as usize) {
                let draw = unit(mix(
                    self.seed ^ mix(0x10_7501 ^ mix((x as u64) ^ mix(z as u64)))
                ));
                if draw >= most {
                    continue;
                }
                let Some(zone) = self.zone_at(x + middle, z + middle) else {
                    continue;
                };
                let [dry, wet] = thresholds[zone];
                if draw >= dry.max(wet) {
                    continue;
                }
                if let Some(lot) = self.gem_lot_at([x, z], rules, [dry, wet], draw) {
                    drawn.insert([x, z], (draw, lot));
                }
            }
        }
        let e = COLUMN_EDGE;
        let around = |[x, z]: [i32; 2]| {
            [-e, 0, e]
                .into_iter()
                .flat_map(move |dx| [-e, 0, e].map(|dz| [x + dx, z + dz]))
                .filter(move |&at| at != [x, z])
        };
        let by_origin = (drawn.iter())
            .filter(|&(&origin, &(draw, _))| {
                around(origin).all(|n| drawn.get(&n).is_none_or(|&(other, _)| other > draw))
            })
            .map(|(&origin, &(_, lot))| (origin, lot))
            .collect();
        self.lots = Arc::new(Lots {
            by_origin,
            digest: Some(digest),
        });
        self.forget();
        self
    }

    /// The ground with an island world's lots by `rules` (module docs).
    fn with_island_lots(mut self, rules: &IslandLots) -> Self {
        let Some(sky) = self.sky.clone() else {
            return self;
        };
        let land = sky.land();
        let mut digest = FNV_START;
        fnv(&mut digest, &ISLAND_LOTS_VERSION.to_le_bytes());
        fnv(&mut digest, format!("{rules:?}").as_bytes());
        let listed = |zone: usize| {
            let layers = self.recipe.zones[zone].layers.iter();
            layers
                .filter(|layer| rules.layers.contains_key(**layer))
                .count()
                > 0
        };
        let (low, high) = self.lot_area(listed);
        let [low, high] = [low, high].map(|at| at.map(|v| column_origin(v.floor() as i32, 0)[0]));
        let (e, middle) = (COLUMN_EDGE, COLUMN_EDGE / 2);
        // The row of the map column at `[x, z]`: its middle's ground's, in its zone's layer.
        let row_at = |[x, z]: [i32; 2]| {
            let ground = land.ground_at(x + middle, z + middle)?;
            let zone = self.hosts[ground];
            let biome = land.biome_at(x + middle, z + middle)?;
            let layers = self.recipe.zones[zone].layers.iter();
            layers
                .filter_map(|layer| rules.layers.get(*layer))
                .find_map(|layer| {
                    let rows = if ground == zone {
                        &layer.rows
                    } else {
                        &layer.alt
                    };
                    rows.get(biome.name())
                })
        };
        // The highest draw a map column off the lattices may be a lot under: no other's row is read.
        let rows = rules
            .layers
            .values()
            .flat_map(|layer| layer.rows.values().chain(layer.alt.values()));
        let most = rows
            .filter(|row| !row.lattice)
            .fold(0.0, |most: f64, row| most.max(threshold(row.share)));
        let mut drawn: HashMap<[i32; 2], (f64, bool)> = HashMap::new();
        for x in (low[0]..=high[0]).step_by(COLUMN_EDGE as usize) {
            for z in (low[1]..=high[1]).step_by(COLUMN_EDGE as usize) {
                let draw = unit(mix(
                    self.seed ^ mix(0x10_7502 ^ mix((x as u64) ^ mix(z as u64)))
                ));
                let (i, j) = (x.div_euclid(e), z.div_euclid(e));
                let on = j.rem_euclid(2) == 0 && (i + j.div_euclid(2)).rem_euclid(2) == 0;
                if draw >= most && !on {
                    continue;
                }
                let Some(row) = row_at([x, z]) else {
                    continue;
                };
                let under = if row.lattice {
                    on && draw < row.share
                } else {
                    draw < threshold(row.share)
                };
                if under {
                    drawn.insert([x, z], (draw, row.lattice));
                }
            }
        }
        let beside = |[x, z]: [i32; 2]| [[x - e, z], [x + e, z], [x, z - e], [x, z + e]];
        let kept: Vec<[i32; 2]> = (drawn.iter())
            .filter(|&(&origin, &(draw, lattice))| {
                lattice
                    || beside(origin)
                        .iter()
                        .all(|n| drawn.get(n).is_none_or(|o| o.0 > draw))
            })
            .map(|(&origin, _)| origin)
            .collect();
        // Each lot reads only the land: the map columns split among threads (the radiant home's
        // bridge tests take most of it).
        let lot_at =
            |origin: [i32; 2]| Some((origin, self.island_lot_at(&sky, origin, row_at(origin)?)?));
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let by_origin: BTreeMap<[i32; 2], Lot> = std::thread::scope(|scope| {
            let share = kept.len().div_ceil(threads).max(1);
            let parts: Vec<_> = (kept.chunks(share))
                .map(|part| {
                    scope.spawn(|| {
                        part.iter()
                            .filter_map(|&origin| lot_at(origin))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            let parts = parts
                .into_iter()
                .map(|part| part.join().expect("a lot pass"));
            parts.flatten().collect()
        });
        let floors = by_origin.iter().map(|(&at, lot)| (at, lot.floor)).collect();
        self.sky = Some(Arc::new(
            super::sky::SkyGround::clone(&sky).with_lots(floors),
        ));
        self.lots = Arc::new(Lots {
            by_origin,
            digest: Some(digest),
        });
        self.forget();
        self
    }

    /// The lot of the map column at `origin` in an island world by `row` (module docs).
    fn island_lot_at(
        &self,
        sky: &super::sky::SkyGround,
        [x, z]: [i32; 2],
        row: &IslandRow,
    ) -> Option<Lot> {
        let land = sky.land();
        let (last, middle) = (COLUMN_EDGE - 1, COLUMN_EDGE / 2);
        let own = land.ground_at(x + middle, z + middle);
        // The ground's top at a block column of its own ground, liquids aside: the low ground's
        // under a plate where the row lays through plates (the plate's lowest cell over the first
        // gap down); none over the void, on another ground (ours: a lot stands in its own, and
        // reads no other's) or on a plate otherwise.
        let ground = |x: i32, z: i32| -> Option<i32> {
            if land.ground_at(x, z) != own {
                return None;
            }
            let column = land.column(x, z);
            let solid = column
                .iter()
                .filter(|(_, cell)| !crate::block_kinds::liquid(cell.kind));
            let solid: Vec<i32> = solid.map(|&(y, _)| y).collect();
            if !land.plated(x, z) {
                return solid.last().copied();
            }
            let gap = solid.windows(2).rev().find(|pair| pair[1] > pair[0] + 1);
            gap.filter(|_| row.through_plates).map(|pair| pair[0])
        };
        let inside = SAMPLES
            .iter()
            .flat_map(|&i| SAMPLES.map(|j| [x + i, z + j]));
        if !inside.into_iter().all(|[x, z]| ground(x, z).is_some()) {
            return None;
        }
        // The square `out` blocks outside it: each side's points every 4 blocks from the side's
        // first column to its last, its corners apart.
        let square = |out: i32| {
            let along = (0..COLUMN_EDGE).step_by(4).chain([last]);
            along.flat_map(move |i| {
                [
                    [x + i, z - out],
                    [x - out, z + i],
                    [x + i, z + last + out],
                    [x + last + out, z + i],
                ]
            })
        };
        if !self.lot_site_clear([x, z]) {
            return None;
        }
        // The ring `margin` out on land, read at its corners and its sides' middles (ours: a
        // block column near an outline is the dearest to read).
        let (m0, m1, m) = (-row.margin, last + row.margin, middle);
        let mut margin = [
            [m0, m0],
            [m0, m1],
            [m1, m0],
            [m1, m1],
            [m0, m],
            [m1, m],
            [m, m0],
            [m, m1],
        ]
        .into_iter()
        .map(|[dx, dz]| [x + dx, z + dz]);
        if row.margin > 0 && !margin.all(|[x, z]| ground(x, z).is_some()) {
            return None;
        }
        // The ring `ring` wide (at 1 and 2, then every other block out), its points' tops by side.
        let outs = [1, 2].into_iter().chain((4..=row.ring).step_by(2));
        let mut by_side: [Vec<i32>; 4] = Default::default();
        let (mut tops, mut read) = (Vec::new(), 0);
        for out in outs.filter(|&out| out <= row.ring.max(2)) {
            for (k, [px, pz]) in square(out).enumerate() {
                let top = ground(px, pz);
                by_side[k % 4].push(top.unwrap_or(-1));
                if out <= row.ring {
                    read += 1;
                    tops.extend(top);
                }
            }
        }
        // A ring of a few dozen points: the conversions are exact.
        if tops.is_empty() || (tops.len() as f64) < row.ring_land * f64::from(read) {
            return None;
        }
        tops.sort_unstable();
        let stat = tops[((tops.len() - 1) as f64 * row.stat).round() as usize];
        let total: f64 = row.offsets.values().sum();
        let mut left = total
            * unit(mix(
                self.seed ^ mix(0x10_7503 ^ mix((x as u64) ^ mix(z as u64)))
            ));
        let offset = (row.offsets.iter()).find_map(|(&offset, &weight)| {
            left -= weight;
            (left < 0.0).then_some(offset)
        });
        let top = stat + offset.unwrap_or(0);
        // Each side's median just outside it (by facing: low z, low x, high z, high x), the void
        // lowest, in `FACINGS`' order.
        let sides = FACINGS.map(|facing| {
            let side = &mut by_side[usize::from(facing)];
            side.sort_unstable();
            side[side.len() / 2]
        });
        let (side, _) = sides.iter().enumerate().min_by_key(|&(_, &y)| y)?;
        let floor = top + 1;
        (LOT_DEPTH..256).contains(&floor).then_some(Lot {
            floor,
            facing: FACINGS[side],
        })
    }

    /// The block columns of the cells of a zone that `lots` holds, two hexes wide around their
    /// sites: its lowest corner and its highest.
    fn lot_area(&self, lots: impl Fn(usize) -> bool) -> ([f32; 2], [f32; 2]) {
        let size = self.layout.hex_size().map(|edge| 2.0 * edge);
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (&hex, &ground) in &self.zones {
            if ground.is_some_and(|ground| lots(self.hosts[ground])) {
                let site = self.layout.site(hex);
                for axis in 0..2 {
                    low[axis] = low[axis].min(site[axis] - size[axis]);
                    high[axis] = high[axis].max(site[axis] + size[axis]);
                }
            }
        }
        (low, high)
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

    /// Whether the map column at `origin` lies off the spawn's plateau, every dungeon's and spawn
    /// shrine's ramp and what its zone's shape keeps clear.
    fn lot_site_clear(&self, [x, z]: [i32; 2]) -> bool {
        let (edge, far) = (f64::from(COLUMN_EDGE), PLATEAU_RADIUS + PLATEAU_RAMP);
        let gap =
            |spawn: f64, low: i32| (f64::from(low) - spawn).max(spawn - f64::from(low) - edge);
        let (dx, dz) = (
            gap(self.spawn[0], x).max(0.0),
            gap(self.spawn[1], z).max(0.0),
        );
        if dx * dx + dz * dz <= far * far {
            return false;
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
            return false;
        }
        // Off what its zone's shape keeps clear (a ramp's disc).
        let middle = COLUMN_EDGE / 2;
        let ground = self.ground_at(x + middle, z + middle);
        let ctx = GroundCtx::new(self, ground);
        !(self.shape_of(ground)).reserved(&ctx, [x, z], [x + last, z + last])
    }

    /// The lot of the map column at `origin` in a gem world by `rules`, where `draw` lies under its
    /// zone's `thresholds` of a dry ring and a wet one, as its ring is (module docs).
    fn gem_lot_at(
        &self,
        [x, z]: [i32; 2],
        rules: &LotRules,
        [dry, wet]: [f64; 2],
        draw: f64,
    ) -> Option<Lot> {
        let (last, middle) = (COLUMN_EDGE - 1, COLUMN_EDGE / 2);
        let [cx, cz] = [x + middle, z + middle];
        let [px, pz] = [cx, cz].map(|v| v as f32);
        let hex = self.layout.cell_at(px, pz);
        if self.layout.border_distance(hex, px, pz) < rules.inset {
            return None;
        }
        let larges = hex.within_two().into_iter();
        let mut larges = larges.filter_map(|hex| self.gem_large_column(hex));
        if larges.any(|[lx, lz]| (cx - lx).abs().max((cz - lz).abs()) < rules.large_clear) {
            return None;
        }
        // Its ring: none all sea, its threshold by whether it holds any.
        let span = -GEM_RING..=last + GEM_RING;
        let inside = |v: i32, low: i32| (low..=low + last).contains(&v);
        let ring = span
            .clone()
            .flat_map(|dx| span.clone().map(move |dz| [x + dx, z + dz]));
        let ring = ring.filter(|&[rx, rz]| !inside(rx, x) || !inside(rz, z));
        let (mut sea, mut all) = (0, 0);
        for [rx, rz] in ring {
            all += 1;
            if self.under_sea(rx, rz) {
                sea += 1;
                if draw >= wet {
                    return None;
                }
            }
        }
        if sea == all || (sea == 0 && draw >= dry) {
            return None;
        }
        let near = self.dungeons_by_column([x, z]);
        let close = near.iter().filter(|d| !d.class.unmapped()).any(|d| {
            let [rx, _, rz] = d.record_spot();
            f64::from(rx - cx).hypot(f64::from(rz - cz)) < rules.record_clear
        });
        if close || !self.lot_site_clear([x, z]) {
            return None;
        }
        let median = |mut tops: Vec<i32>| {
            tops.sort_unstable();
            tops[tops.len() / 2]
        };
        // Each side's block columns 1 to 2 outside it, in `FACINGS`' order.
        let sides = FACINGS.map(|facing| {
            let tops = (1..=GEM_RING).flat_map(|out| {
                (0..COLUMN_EDGE).map(move |i| match facing {
                    0 => [x + i, z - out],
                    1 => [x - out, z + i],
                    2 => [x + i, z + last + out],
                    _ => [x + last + out, z + i],
                })
            });
            median(tops.map(|[x, z]| self.sea_top(x, z)).collect())
        });
        let (side, &lowest) = sides.iter().enumerate().min_by_key(|&(_, &y)| y)?;
        (lowest <= rules.top[1]).then(|| Lot {
            floor: lowest.clamp(rules.top[0], rules.top[1]) + 1,
            facing: FACINGS[side],
        })
    }

    /// The lot of the map column at `origin`, drawn as one: none on the spawn's plateau, near a
    /// dungeon or a spawn shrine, or on the shore or in the sea, nor over the void (module docs).
    fn lot_at(&self, [x, z]: [i32; 2]) -> Option<Lot> {
        if !self.lot_site_clear([x, z]) {
            return None;
        }
        let (last, middle) = (COLUMN_EDGE - 1, COLUMN_EDGE / 2);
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
    kept_threshold(share, 4)
}

/// [`threshold`] for a candidate kept where its draw lies under each of its `neighbours`' that is
/// one: `(1 - (1 - t)^(n + 1)) / (n + 1)` of all are kept.
pub(crate) fn kept_threshold(share: f64, neighbours: i32) -> f64 {
    let kept = |t: f64| {
        let rest = 1.0 - t;
        let mut power = rest;
        for _ in 0..neighbours {
            power *= rest;
        }
        (1.0 - power) / f64::from(neighbours + 1)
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

    /// D13a test 1: the Drowned World's lots on the c4 seed (notes/water/gap-2-5.md section 8):
    /// each base's top its lowest side's median top clamped to 100..104, its plot on that side's
    /// middle 0.1 inside at the top + 1, a tie going low-x, high-x, low-z, high-z; the isles' only
    /// on dry rings; none touching another; only in the zones listing a lot layer.
    #[test]
    fn a_drowned_worlds_lots_clamp_their_tops_and_stand_their_plots_on_the_lowest_side() {
        let key = crate::worlds::WorldKey::of("drowned").unwrap();
        let level = crate::worlds::ZoneLevel::new(12).unwrap();
        let world = crate::worlds::TierWorld::adventure2(key, level, 2_058_216_969);
        let g = AdventureGround::new(world, crate::adventure::tests::template()).unwrap();
        let g = g.with_lots(Data::builtin());
        let rules = (key.file().placement.as_ref())
            .and_then(|placement| placement.lots.as_ref())
            .unwrap();
        let plots = g.plots();
        let lots: std::collections::BTreeSet<[i32; 2]> = plots.iter().map(|p| p.origin).collect();
        let median = |mut tops: Vec<i32>| {
            tops.sort_unstable();
            tops[tops.len() / 2]
        };
        let (mut isles, mut wet, mut tops) = (0, 0, [0; 2]);
        for plot in &plots {
            let [x, z] = plot.origin;
            let side = |at: &dyn Fn(i32, i32) -> [i32; 2]| {
                let columns = (1..=2).flat_map(|out| (0..16).map(move |i| at(out, i)));
                median(columns.map(|[x, z]| g.sea_top(x, z)).collect())
            };
            // Low-x, high-x, low-z and high-z, each with its facing and its plot's spot.
            let sides = [
                (side(&|out, i| [x - out, z + i]), 1, [0.1, 8.0]),
                (side(&|out, i| [x + 15 + out, z + i]), 3, [15.9, 8.0]),
                (side(&|out, i| [x + i, z - out]), 0, [8.0, 0.1]),
                (side(&|out, i| [x + i, z + 15 + out]), 2, [8.0, 15.9]),
            ];
            let lowest = sides.iter().map(|&(y, _, _)| y).min().unwrap();
            let &(_, facing, [ex, ez]) = sides.iter().find(|side| side.0 == lowest).unwrap();
            assert!(lowest <= rules.top[1], "{plot:?}");
            let top = lowest.clamp(rules.top[0], rules.top[1]);
            assert_eq!((plot.floor, plot.facing), (top + 1, facing), "{sides:?}");
            assert_eq!(
                plot.stand(),
                [x as f32 + ex, (top + 1) as f32, z as f32 + ez]
            );
            assert_eq!(g.lot_cell(x, top - 50, z), Some(LOT_BASE));
            assert_eq!(g.lot_cell(x, top + 1, z), None);
            tops[usize::from(top > 100)] += 1;
            let zone = &g.recipe().zones[g.zone_at(x + 8, z + 8).unwrap()];
            assert!(
                zone.layers
                    .iter()
                    .any(|layer| rules.layers.contains_key(*layer))
            );
            let ring = (-2..18).flat_map(|dx| (-2..18).map(move |dz| [x + dx, z + dz]));
            let ring =
                ring.filter(|&[a, b]| !(x..x + 16).contains(&a) || !(z..z + 16).contains(&b));
            let sea = ring.filter(|&[a, b]| g.under_sea(a, b)).count();
            wet += usize::from(sea > 0);
            if zone.biome.name() == "flood_isletreasure" {
                isles += 1;
                assert_eq!(sea, 0, "{plot:?}");
            }
            let around = [-16, 0, 16].map(|dx| [-16, 0, 16].map(|dz| [x + dx, z + dz]));
            let touching = around
                .as_flattened()
                .iter()
                .filter(|n| lots.contains(*n))
                .count();
            assert_eq!(touching, 1, "{plot:?}");
        }
        assert!(
            isles > 0 && wet > 0,
            "{} lots: {isles} isle, {wet} wet",
            plots.len()
        );
        assert!(tops[0] > 0 && tops[1] > 0, "{tops:?}");
    }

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
