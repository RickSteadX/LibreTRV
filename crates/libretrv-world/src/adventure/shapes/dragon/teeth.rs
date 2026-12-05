//! Dragon's Teeth (biome/dragon02, and trvd's own recipes' dragon zones; survey-dragon 4 and
//! 7.2), shape `teeth`:
//! - a faceted plain at 72 ± 3, flat polygons with 1-block steps, and stone hills on ridges, in
//!   the blend ([`Shape::field`]);
//! - a dark cover of colour blocks from the natural top up: a skin 1 to 3 thick in patches, on a
//!   few of the low columns and all from 78 up, and spikes, mounds 8 to 24 high along short
//!   crests, standing on any ground and thicker on the hills. Its first cell is the natural top's
//!   own, so a skin one thick lies level with the bare ground beside it (OBSERVED, notes wg2
//!   f.md: at the cover's edges 73 % of the one-thick columns stand level with their bare
//!   neighbours, 59 % of the two-thick one higher). The cover is its columns' height
//!   ([`Shape::settle`]), its thickness kept in their `extra` so the planners read the ground
//!   under it; within [`Shape::keep_out`] blocks of a footprint the floors ease from that ground;
//! - lava springs on the hills, one still cell or a few side by side, each on a dirt bed raised
//!   level with the cover around it (S's settle at load runs them down the slopes, as the
//!   official's arrive flowed);
//! - cave lenses under the plain, floor about 47 and roof about 58, rounded at their ends, with
//!   a few support pillars.

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::Ground;
use super::relief::{Facets, Ranked, Ridges, Spikes, Supports, Term};
use crate::adventure::Natural;
use crate::adventure::shapes::toolbox::lattice::Lattice;
use crate::adventure::shapes::toolbox::wedge;
use crate::adventure::shapes::{
    AltStone, Band, BandKind, Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape,
    ShapeRow,
};
use crate::worldgen::{mix, smoothstep};

/// The colour blocks' kind (FACT, block_kinds: 21).
const COLOUR: u16 = 21;

/// The salts of its noises and draws (ours).
const COVER: u64 = 0xD2_0002_0000;
const SPRINGS: u64 = 0xD2_0002_0001;
const LENS: u64 = 0xD2_0002_0002;
const SKIN: u64 = 0xD2_0002_0003;

/// The bit of a column's `extra` that says a cover lies on its ground, the cover's thickness in
/// bits 0 to 7: its natural top's cell and the cells over it.
const COVERED: u32 = 1 << 16;
/// A spring's column: its ground raised as the same bits' cover would raise it, as a bed level
/// with the cover around it.
const BED: u32 = 1 << 17;

/// A row's `params` block (data/shapes/dragon.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    base: f64,
    facets: Facets,
    ridges: Ridges,
    cover: Cover,
    springs: Springs,
    lens: Lens,
    supports: Supports,
    /// How far around a footprint or a lot the floors ease from the ground under the cover.
    keep_out: i32,
}

/// The cover (survey 4.2, 7.2): a skin 1 to 3 thick in patches, its share and thickness by the
/// natural top's height (`levels`); spikes standing on any ground, and more on the hills, from a
/// natural top of `hills_from` up (smoothed over `hills_span`). Its colours: near-black, brown or
/// #262021 by `colours`' shares.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cover {
    patches: Ranked,
    sizes: Ranked,
    levels: Vec<Level>,
    spikes: Spikes,
    hills: Spikes,
    hills_from: f64,
    hills_span: f64,
    colours: [f64; 2],
    /// The ground's dirt skin under the cover, in cells, from this natural top up (OBSERVED: the
    /// hills are stone mounds under 1 to 2 cells of dirt).
    skin_from: i32,
}

/// The skin from a natural top of `from` up: on the share `share` of the columns, 1 thick on
/// the share `sizes[0]` of those, 2 on `sizes[1]`, 3 on the rest.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Level {
    from: i32,
    share: f64,
    sizes: [f64; 2],
}

/// The springs: one at the point of a lattice cell of `cell` blocks at the rate `rate`, where
/// the natural top stands at `above` or higher, its still cells the first of [`SPRING_CELLS`]
/// round the point, as many as a draw by `sizes`' shares of 1, 2, ... cells gives.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Springs {
    cell: i32,
    rate: f64,
    above: f64,
    sizes: Vec<f64>,
}

/// A spring's cells from its point, as its size takes them: a block of 4 x 4 at most, grown
/// round the point (ours; OBSERVED clusters of 7 or more span 2 to 7 blocks a side).
const SPRING_CELLS: [[i32; 2]; 16] = [
    [0, 0],
    [1, 0],
    [0, 1],
    [1, 1],
    [-1, 0],
    [-1, 1],
    [0, -1],
    [1, -1],
    [-1, -1],
    [2, 0],
    [2, 1],
    [0, 2],
    [1, 2],
    [2, 2],
    [-1, 2],
    [2, -1],
];

/// The lenses (survey 4.4, 7.2): a roof's underside at `roof`, following `follow` of the ground's
/// rise over the plain's base and raised in domes up to `dome` blocks, by the cube of a ranked
/// noise's share (OBSERVED: the roof's median 55 under ground at 68, 64 under 84, its tenth
/// percentile 3 under the median, its ninetieth 9 to 20 over); a floor at `floor` that rises
/// `rise` blocks outside the share `share` of the plane the `region` ranks lowest (smoothed over
/// `width`); a void between where the floor lies under the roof.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lens {
    roof: f64,
    follow: f64,
    roof_term: Term,
    domes: Ranked,
    dome: f64,
    floor: f64,
    floor_term: Term,
    rise: f64,
    region: Ranked,
    share: f64,
    width: f64,
}

impl Lens {
    /// The void's lowest and highest `y` at `(x, z)` under ground `over` blocks over the plain's
    /// base, if one lies there.
    fn at(&self, seed: u64, x: i32, z: i32, over: f64) -> Option<(i32, i32)> {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let region = self.region.at(mix(seed ^ LENS), fx, fz);
        let lift = self.rise * smoothstep((region - self.share) / self.width);
        let floor = self.floor + self.floor_term.at(mix(seed ^ LENS ^ 1), fx, fz) + lift;
        let dome = self.dome * self.domes.at(mix(seed ^ LENS ^ 3), fx, fz).powi(3);
        let roof =
            self.roof + self.follow * over + self.roof_term.at(mix(seed ^ LENS ^ 2), fx, fz) + dome;
        // Within a column: the conversions are exact.
        let (floor, roof) = (floor.round() as i32, roof.round() as i32);
        (floor + 1 < roof).then_some((floor + 1, roof - 1))
    }
}

/// Dragon's Teeth's ground.
#[derive(Debug)]
pub(super) struct Teeth {
    row: &'static ShapeRow,
    ground: Ground,
    base: f64,
    facets: Facets,
    ridges: Ridges,
    cover: Cover,
    springs: Springs,
    lens: Lens,
    supports: Supports,
    keep_out: i32,
    seed: u64,
}

impl Teeth {
    pub(super) fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        let cover = params.cover;
        if !cover.levels.is_sorted_by_key(|level| level.from) {
            return Err(format!("{}: the cover's levels rise by `from`", build.key));
        }
        let sizes = &params.springs.sizes;
        if sizes.is_empty() || sizes.len() > SPRING_CELLS.len() || sizes.iter().any(|&s| s < 0.0) {
            return Err(format!(
                "{}: a spring's sizes are 1 to 16 cells' shares",
                build.key
            ));
        }
        Ok(Self {
            row: build.row,
            ground: Ground::of(build)?,
            base: params.base,
            facets: params.facets,
            ridges: params.ridges,
            cover,
            springs: params.springs,
            lens: params.lens,
            supports: params.supports,
            keep_out: params.keep_out,
            seed: build.seeds.key,
        })
    }

    /// A draw of the block column `(x, z)` for `salt`, in 0 to 1.
    fn draw(&self, salt: u64, x: i32, z: i32) -> f64 {
        // The two's complement bits of the coordinates.
        let word = mix(self.seed ^ salt ^ mix(x as u64 ^ mix(z as u64)));
        (word >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Whether a spring's still cell stands at the block column `(x, z)`: it is one of the
    /// cells of a spring round a lattice cell's point, at the cells' rate.
    fn spring(&self, x: i32, z: i32) -> bool {
        let springs = &self.springs;
        let lattice = Lattice {
            cell: springs.cell,
            jitter: 1.0,
            salt: mix(self.seed ^ SPRINGS),
        };
        lattice.cells_near(x, z, 2).any(|cell| {
            if lattice.draw(cell, 2) >= springs.rate {
                return false;
            }
            // Within a lattice cell: the conversions are exact.
            let [px, pz] = lattice.point(cell).map(|v| v.floor() as i32);
            let total: f64 = springs.sizes.iter().sum();
            let mut draw = lattice.draw(cell, 3) * total;
            let size = 1
                + (springs.sizes.iter())
                    .take_while(|&&share| {
                        draw -= share;
                        draw >= 0.0
                    })
                    .count();
            SPRING_CELLS[..size.min(SPRING_CELLS.len())].contains(&[x - px, z - pz])
        })
    }

    /// The cover's thicknesses on a natural top at `top` at `(x, z)`, 0 for none: its skin's, and
    /// the tallest of its spikes and hills.
    fn cover_at(&self, x: i32, z: i32, top: i32) -> (i32, i32) {
        let cover = &self.cover;
        let (fx, fz) = (f64::from(x), f64::from(z));
        let skin = cover
            .levels
            .iter()
            .rfind(|level| level.from <= top)
            .filter(|level| cover.patches.at(mix(self.seed ^ COVER), fx, fz) < level.share)
            .map_or(0, |level| {
                let size = cover.sizes.at(mix(self.seed ^ COVER ^ 1), fx, fz);
                1 + i32::from(size >= level.sizes[0])
                    + i32::from(size >= level.sizes[0] + level.sizes[1])
            });
        let spike = cover.spikes.at(self.seed, x, z);
        let hill = smoothstep((f64::from(top) - cover.hills_from) / cover.hills_span);
        let hill = if hill > 0.0 {
            hill * cover.hills.at(mix(self.seed ^ COVER ^ 2), x, z)
        } else {
            0.0
        };
        // A few dozen blocks at most: the conversion is exact.
        (skin, spike.max(hill).round() as i32)
    }

    /// The cover's colour at `(x, z)`, its `k`th cell: near-black with its red jittered, brown
    /// with its three channels jittered together, or #262021 (OBSERVED, survey 4.2).
    fn colour(&self, x: i32, z: i32, k: u64) -> Cell {
        let pick = self.draw(COVER ^ 2, x, z);
        let jitter = mix(self.seed ^ COVER ^ 3 ^ k ^ mix(x as u64 ^ mix(z as u64)));
        let rgb = if pick < self.cover.colours[0] {
            (0x1c + (jitter % 9) as u32) << 16 | 0x1515
        } else if pick < self.cover.colours[0] + self.cover.colours[1] {
            // 0 to 11, moved by -5: the brown's channels, each 0x2a or more.
            let d = (jitter % 12) as u32;
            (0x4b + d) << 16 | (0x3b + d) << 8 | (0x2a + d)
        } else {
            0x26_2021
        };
        Cell {
            kind: COLOUR,
            data: rgb,
            light: self.ground.stone.light,
        }
    }

    /// A cover's thickness a column's `extra` holds.
    fn covered(extra: u32) -> Option<i32> {
        // Eight bits: the conversion is exact.
        (extra & COVERED != 0).then_some((extra & 0xFF) as i32)
    }
}

impl Shape for Teeth {
    /// The faceted plain and the ridges' hills.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        self.base + self.facets.at(self.seed, x, z) + self.ridges.at(self.seed, x, z)
    }

    /// The cover on the natural top, or under a spring's still lava its bed as high; neither on
    /// the plateau.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        if at.plateau < 1.0 {
            return settled;
        }
        let (skin, stack) = self.cover_at(at.x, at.z, settled.height);
        // A spring rises from the skin, not from a spike or a hill's crest: its bed stands level
        // with its neighbours (OBSERVED on 74 %, survey 4.3).
        let spring = stack <= skin && at.blended >= self.springs.above && self.spring(at.x, at.z);
        let thickness = skin.max(stack);
        if thickness > 0 && settled.height + thickness < 255 {
            // At most 255 cells: the conversion is exact. The cover's first cell is the natural
            // top's.
            settled.extra = if spring { BED } else { COVERED } | thickness as u32;
            settled.height += thickness - 1;
        }
        if spring {
            settled.liquid = Some((settled.height + 1, LiquidKind::Lava));
        }
        settled
    }

    /// The cover's colour blocks over a dirt skin and the ground under it; elsewhere grass (dirt
    /// under a spring) over the tree's dirt over the dragon stone; the lens as covered air.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let own = at.height == at.natural.height;
        let mut layers = match Self::covered(at.natural.extra).filter(|_| own) {
            Some(cover) => {
                let top = at.height - cover + 1;
                let skin = if top >= self.cover.skin_from {
                    1 + i32::from(self.draw(SKIN, at.x, at.z) < 0.5)
                } else {
                    self.ground.depth(at.x, at.z)
                };
                let mut layers = Layers::plain(
                    self.colour(at.x, at.z, 0),
                    self.colour(at.x, at.z, 1),
                    cover,
                    self.ground.stone,
                );
                layers.alt[0] = Some(AltStone {
                    from_depth: cover,
                    to_depth: cover + skin - 1,
                    cell: self.ground.dirt,
                });
                if let Some(rule) = &self.ground.wedge
                    && let Some(mut wedge) = wedge::of(at, rule, self.ground.world, skin)
                {
                    // The wedge under the ground's top, not the cover's.
                    wedge.from_depth += cover;
                    wedge.to_depth += cover;
                    layers.alt[1] = Some(wedge);
                }
                layers.plantless = true;
                layers
            }
            // A spring's bed is the dirt under its lava (OBSERVED: dirt or stone, level with
            // its neighbours on 74 %, survey 4.3).
            None => self.ground.layers(at),
        };
        if !at.cleared
            && let over = f64::from(self.plan_height(&at.natural)) - self.base
            && let Some((low, high)) = self.lens.at(self.seed, at.x, at.z, over)
            && !self.supports.at(self.seed, at.x, at.z)
            && let (Ok(low), Ok(high)) = (u8::try_from(low), u8::try_from(high))
        {
            layers.push_band(Band {
                low,
                high,
                kind: BandKind::Air,
            });
        }
        layers
    }

    /// The natural top under the cover, which the floors and lairs stand on.
    fn plan_height(&self, natural: &Natural) -> i32 {
        // Eight bits: the conversion is exact.
        let raised =
            (natural.extra & (COVERED | BED) != 0).then_some((natural.extra & 0xFF) as i32 - 1);
        natural.height - raised.unwrap_or(0)
    }

    fn keep_out(&self) -> i32 {
        self.keep_out
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.base
    }

    /// Facets step by a block, spikes by whole walls.
    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        super::VERSION
    }

    /// No water of its own: its liquid is the springs' lava (OBSERVED, survey 2).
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
