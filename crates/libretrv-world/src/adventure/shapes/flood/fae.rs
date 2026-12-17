//! The Magical Atoll's ground (`flood_fae_01`, zone 3 but its odd-odd hexes;
//! notes/water/plan.md D8, notes/water/gen-flood-fae.md section 16): islands of stone plateaus on
//! the sea.
//!
//! - **Field.** The exe's simplex, two octaves at the row's `land.wave` (OBSERVED fit: scale about
//!   400), mapped onto the capture's interior tops, its land over 102 roughened by a simplex at 40
//!   ([`Land`]); under it the world's floor ([`super::Pieces`]) through the row's quantiles, one
//!   map in both states (INFERRED).
//! - **Domes.** Rare round hills on the plateaus, about one a 90,000 land columns ([`Domes`]);
//!   OBSERVED two, one hollow (not made here).
//! - **Caps** as the highlands' ([`Caps`]): sand two cells under 102.6, fae stone 3:3 two under
//!   149.5, grass 2:4 one above, wet tops sand; dirt 1:3 to the soil tree's depth, stone 3:0
//!   below. No caves but the domes' (OBSERVED).
//! - **Plants** by the top's cap: the fae grasses 8:6 to 8:8 and the sea anemone 8:9 on sand.

use std::sync::Arc;

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::super::toolbox::quantiles::Quantiles;
use super::super::{Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow};
use super::Pieces;
use super::highlands::{Caps, CapsRow};
use super::ocean::FloorMaps;
use super::undead::{BAND, Land, LandRow, compose};
use crate::adventure::underground::unit;
use crate::worldgen::mix;

/// The salt of the domes' draws (ours).
const DOMES: u64 = 0xF1_0D41;

/// The row's `params` block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    land: LandRow,
    floor: FloorMaps,
    domes: DomeRow,
    caps: CapsRow,
    #[serde(rename = "src")]
    _src: String,
}

/// The domes: in each square of `cell` blocks a spot at random, a dome on it at `chance` where
/// the land there reaches `least`, `rise` over it at the centre (a draw between the two), its
/// `profile` `[d, share of the rise]` out to its radius, distances rising.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DomeRow {
    cell: i32,
    chance: f64,
    least: f64,
    rise: (f64, f64),
    profile: Vec<(f64, f64)>,
    #[serde(rename = "src")]
    _src: String,
}

/// The domes of a world ([`DomeRow`]).
#[derive(Debug)]
struct Domes {
    row: DomeRow,
    seed: u64,
}

impl Domes {
    fn new(row: DomeRow, seed: u64) -> Result<Self, String> {
        let profile = &row.profile;
        let rising = profile.windows(2).all(|w| w[0].0 < w[1].0);
        if row.cell < 64 || profile.len() < 2 || !rising {
            return Err("domes: a square of 64 or more, a profile of distances rising".to_owned());
        }
        Ok(Self { row, seed })
    }

    /// The radius of a dome: its profile's last distance.
    fn radius(&self) -> f64 {
        self.row.profile.last().map_or(0.0, |&(d, _)| d)
    }

    /// The share of the rise `d` from a dome's centre.
    fn share(&self, d: f64) -> f64 {
        let profile = &self.row.profile;
        let at = profile.partition_point(|&(pd, _)| pd <= d);
        if at == 0 {
            return profile[0].1;
        }
        let Some(&(d1, s1)) = profile.get(at) else {
            return 0.0;
        };
        let (d0, s0) = profile[at - 1];
        s0 + (s1 - s0) * (d - d0) / (d1 - d0)
    }

    /// The height the domes add at the block column `(x, z)`, `land` the land field's.
    fn rise(&self, x: i32, z: i32, land: impl Fn(i32, i32) -> f64) -> f64 {
        let (cell, radius) = (self.row.cell, self.radius());
        let (gx, gz) = (x.div_euclid(cell), z.div_euclid(cell));
        let mut rise: f64 = 0.0;
        for sx in gx - 1..=gx + 1 {
            for sz in gz - 1..=gz + 1 {
                // The sign extensions are the hash's own.
                let draw = |salt: u64| {
                    mix(self.seed ^ mix(DOMES ^ salt ^ mix((sx as u64) ^ mix(sz as u64))))
                };
                // Under the square's edge: the conversions are exact.
                let at = |salt: u64| (draw(salt) % cell as u64) as i32;
                let (cx, cz) = (sx * cell + at(1), sz * cell + at(2));
                let d = f64::from(x - cx).hypot(f64::from(z - cz));
                if d >= radius || unit(draw(3)) >= self.row.chance || land(cx, cz) < self.row.least
                {
                    continue;
                }
                let (low, high) = self.row.rise;
                let top = low + (high - low) * unit(draw(4));
                rise = rise.max(top * self.share(d));
            }
        }
        rise
    }
}

/// The shape of its row (`shape: fae`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Ok(Arc::new(Fae::new(build)?))
}

/// The Magical Atoll.
#[derive(Debug)]
struct Fae {
    row: &'static ShapeRow,
    pieces: Pieces,
    land: Land,
    floor: Quantiles,
    domes: Domes,
    caps: Caps,
}

impl Fae {
    fn new(build: &Build) -> Result<Self, String> {
        let pieces = Pieces::of(build)?;
        let params: Params = build.row.params()?;
        let seed = build.seeds.key;
        let floor = pieces.floor.map(params.floor.open, params.floor.capped)?;
        Ok(Self {
            row: build.row,
            land: Land::new(params.land, seed)?,
            floor,
            domes: Domes::new(params.domes, seed)?,
            caps: Caps::new(params.caps, &pieces, build)?,
            pieces,
        })
    }
}

impl Shape for Fae {
    fn fallen(&self, x: i32, z: i32, kept: f64) -> Option<f64> {
        let floor = self.pieces.floor.height(&self.floor, x, z);
        let land = |x, z| self.land.kept(x, z, kept);
        Some((land(x, z) + self.domes.rise(x, z, land)).max(floor))
    }

    /// The land's field and its domes over the world's floor.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let floor = self.pieces.floor.height(&self.floor, x, z);
        let land = self.land.height(x, z);
        let dome = self.domes.rise(x, z, |x, z| self.land.height(x, z));
        (land + dome).max(floor)
    }

    /// The blended height, a wet border band column noted; the sea over it.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        // Within the column's heights: the conversion is exact.
        let own = self.field(at.x, at.z, 0.0).round() as i32;
        if (self.pieces.band).holds(&at.ctx, at.x, at.z, settled.height, own) {
            settled.extra = BAND;
        }
        settled.liquid = self.pieces.sea.over(settled.height);
        settled
    }

    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        compose(at, self.row, &self.caps, None)
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.land.median()
    }

    fn version(&self) -> u32 {
        super::version()
    }

    /// The sea level's water is the shape's own ([`super::super::toolbox::sea::Sea`]).
    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        self.row.tunnels()
    }
}

#[cfg(test)]
mod tests {
    use super::super::undead::tests::Flooded;
    use crate::adventure::shapes::harness;

    /// The quantiles the fae notes' height tables share.
    const QS: [f64; 13] = [
        0.01, 0.05, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95, 0.99,
    ];

    #[test]
    fn the_magical_atoll_and_its_shallows_match_the_capture() {
        // notes/water/plan.md D8 tests 3 and 4: the interior tables, the caps by height, no caves
        // but the shallows' rare ones.
        let fae = Flooded {
            caps: [(20, 1), (3, 3), (2, 4)],
            qs: &QS,
            grass_ys: &[113, 115, 117, 119, 121, 123, 125],
            floor: 62..=70,
        };
        harness::check("flood-fae", &fae);
    }
}
