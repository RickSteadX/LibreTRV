//! The Volcanic Fields (biome/dragon03; survey-dragon 5 and 7.3), shape `volcanic`: two layers.
//! - A crust: a faceted surface at about 86 with sharp ridges to 102 to 118, in the blend
//!   ([`Shape::field`]); grass up to 88, dirt on the ridges and the steep steps.
//! - Under it a cavern whose flat floor stands at an absolute 50 to 53 under three quarters of
//!   the zone, its roof at about 78. Where a slow floor field rises past the crust's underside
//!   the crust ends in an overhang over a trench, and the ground climbs back to crust height
//!   inside ([`Shape::settle`]: such a column's height is the floor's own).
//! - The cavern floor carries the Emberlands' channel network as a groove at a fixed height: bed
//!   48, still lava at 49, air to 51 or 52; open into the cavern where its floor lies low, a
//!   tunnel through solid ground.
//! - A few support pillars stand from the floor to the roof.
//!
//! The cavern floor is a level of its own ([`Shape::lower`]): the spawner stands bodies on it as
//! on the crust. A column's `extra` holds its floor field's height, whether it lies under the
//! crust or in a solid region, and its groove.

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::Ground;
use super::relief::{Channels, Facets, Ranked, Ridges, Supports, Term};
use crate::adventure::Natural;
use crate::adventure::shapes::{
    Band, BandKind, Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape, ShapeRow,
};
use crate::worldgen::{mix, smoothstep};

/// The salts of its noises and draws (ours).
const FLOOR: u64 = 0xD3_0003_0000;
const ROOF: u64 = 0xD3_0003_0001;
const GROOVE: u64 = 0xD3_0003_0002;
const DIRT: u64 = 0xD3_0003_0003;

/// A column's `extra`: its cavern's lowest and highest `y` in bits 0 to 7 and 8 to 15 under a bit
/// that says it opens there, a bit for the groove and a bit for its taller air.
const CAVERN: u32 = 1 << 16;
const GROOVED: u32 = 1 << 17;
const TALL: u32 = 1 << 18;

/// A row's `params` block (data/shapes/dragon.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    base: f64,
    facets: Facets,
    ridges: Ridges,
    roof: Roof,
    floor: Floor,
    channels: Channels,
    groove: Groove,
    supports: Supports,
    dirt: Dirt,
    /// How far from another zone a solid region's ground comes back to the crust's, in blocks.
    fade: f64,
}

/// The crust's underside: `base + follow (S - top) + term`, within `range` (survey 5.1: it
/// follows the surface only weakly).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roof {
    base: f64,
    top: f64,
    follow: f64,
    term: Term,
    range: [f64; 2],
}

/// The floor field: `base + term`, risen `rise` blocks outside the share `share` of the plane the
/// `region` ranks lowest (smoothed over `width`); a crust over it where it lies under
/// `crust_below`, a solid region where it does not (survey 5.1, 7.3).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Floor {
    base: f64,
    term: Term,
    rise: f64,
    region: Ranked,
    share: f64,
    width: f64,
    crust_below: i32,
}

/// The groove's levels: its bed, its lava, and its air's top, one of two by a draw (OBSERVED:
/// headroom 2 in 25 %, 3 in 26 % of the lava columns with a roof).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Groove {
    bed: i32,
    lava: i32,
    air: [i32; 2],
}

/// Bare dirt on the crust: with the chance `smoothstep((S - from) / span)`, and `steep` where a
/// neighbour stands 2 or more off (OBSERVED, survey 5.3).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dirt {
    from: f64,
    span: f64,
    steep: f64,
}

/// The Volcanic Fields' ground.
#[derive(Debug)]
pub(super) struct Volcanic {
    row: &'static ShapeRow,
    ground: Ground,
    base: f64,
    facets: Facets,
    ridges: Ridges,
    roof: Roof,
    floor: Floor,
    channels: Channels,
    groove: Groove,
    supports: Supports,
    dirt: Dirt,
    fade: f64,
    seed: u64,
}

impl Volcanic {
    pub(super) fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        let groove = params.groove;
        if !(groove.bed < groove.lava
            && groove.lava < groove.air[0]
            && groove.air[0] <= groove.air[1])
        {
            return Err(format!("{}: the groove's levels", build.key));
        }
        Ok(Self {
            row: build.row,
            ground: Ground::of(build)?,
            base: params.base,
            facets: params.facets,
            ridges: params.ridges,
            roof: params.roof,
            floor: params.floor,
            channels: params.channels,
            groove,
            supports: params.supports,
            dirt: params.dirt,
            fade: params.fade,
            seed: build.seeds.key,
        })
    }

    /// A draw of the block column `(x, z)` for `salt`, in 0 to 1.
    fn draw(&self, salt: u64, x: i32, z: i32) -> f64 {
        // The two's complement bits of the coordinates.
        let word = mix(self.seed ^ salt ^ mix(x as u64 ^ mix(z as u64)));
        (word >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The floor field's height at `(x, z)`.
    fn floor_at(&self, x: i32, z: i32) -> i32 {
        let f = &self.floor;
        let (fx, fz) = (f64::from(x), f64::from(z));
        let region = f.region.at(mix(self.seed ^ FLOOR), fx, fz);
        let rise = f.rise * smoothstep((region - f.share) / f.width);
        // Within a column: the conversion is exact.
        (f.base + f.term.at(mix(self.seed ^ FLOOR ^ 1), fx, fz) + rise).round() as i32
    }

    /// The crust's underside's lowest `y` at `(x, z)` under a surface at `top`.
    fn roof_at(&self, x: i32, z: i32, top: i32) -> i32 {
        let r = &self.roof;
        let (fx, fz) = (f64::from(x), f64::from(z));
        let under =
            r.base + r.follow * (f64::from(top) - r.top) + r.term.at(mix(self.seed ^ ROOF), fx, fz);
        // Within a column: the conversion is exact.
        under.clamp(r.range[0], r.range[1]).round() as i32
    }

    /// The cavern's lowest and highest `y` a column's `extra` holds, where it opens.
    fn cavern_in(extra: u32) -> Option<(u8, u8)> {
        // Eight bits each: the conversions are exact.
        (extra & CAVERN != 0).then_some(((extra & 0xFF) as u8, ((extra >> 8) & 0xFF) as u8))
    }

    /// The cavern's void at `(x, z)` under a crust whose top is `height`: its lowest and highest
    /// `y`, none where a support stands or the floor meets the roof.
    fn cavern(&self, x: i32, z: i32, floor: i32, height: i32) -> Option<(i32, i32)> {
        let roof = self.roof_at(x, z, height);
        (floor + 1 < roof && !self.supports.at(self.seed, x, z)).then_some((floor + 1, roof - 1))
    }

    /// Whether a crust column at `(x, z)` shows bare dirt: high, or a step of 2 or more beside it
    /// at the chance `steep`.
    fn bare(&self, at: &mut ComposeAt<'_, '_>) -> bool {
        let (x, z) = (at.x, at.z);
        let high = smoothstep((f64::from(at.height) - self.dirt.from) / self.dirt.span);
        if self.draw(DIRT, x, z) < high {
            return true;
        }
        if self.draw(DIRT ^ 1, x, z) >= self.dirt.steep {
            return false;
        }
        let height = at.height;
        [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .any(|(dx, dz)| (at.height_at(x + dx, z + dz) - height).abs() >= 2)
    }
}

impl Shape for Volcanic {
    /// The crust's faceted surface and its ridges.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        self.base + self.facets.at(self.seed, x, z) + self.ridges.at(self.seed, x, z)
    }

    /// Where the floor field rises past the crust, the ground is the floor's own, with the
    /// crust's facet detail and no ridge, faded back to the crust's toward other zones and the
    /// plateau (design wg2 3.11); elsewhere the crust over the cavern, kept in `extra`. The
    /// groove is the channels' network.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        let floor = self.floor_at(at.x, at.z);
        let mut extra = 0;
        if floor >= self.floor.crust_below {
            let own = f64::from(floor) + self.facets.detail(self.seed, at.x, at.z);
            let fade = at.plateau * smoothstep(at.border() / self.fade);
            let ground = at.blended + fade * (own.min(at.blended) - at.blended);
            settled.height = Settled::plain(ground).height;
        } else if let Some((low, high)) = self.cavern(at.x, at.z, floor, settled.height)
            && let (Ok(low), Ok(high)) = (u8::try_from(low), u8::try_from(high))
        {
            extra |= CAVERN | u32::from(low) | u32::from(high) << 8;
        }
        if self
            .channels
            .holds(mix(self.seed ^ GROOVE), at.x, at.z, 1.0)
        {
            extra |= GROOVED;
            if self.draw(GROOVE, at.x, at.z) < 0.5 {
                extra |= TALL;
            }
        }
        settled.extra = extra;
        settled
    }

    /// Grass over the tree's dirt over the dragon stone, bare dirt high up and on the steps; the
    /// groove's lava and air and the cavern's void as bands under the crust.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let mut layers = self.ground.layers(at);
        if at.height >= at.water && self.bare(at) {
            layers.surface = self.ground.dirt;
        }
        if at.cleared {
            return layers;
        }
        let extra = at.natural.extra;
        if extra & GROOVED != 0 {
            let top = self.groove.air[usize::from(extra & TALL != 0)];
            if let (Ok(low), Ok(high), Ok(lava)) = (
                u8::try_from(self.groove.lava),
                u8::try_from(top),
                u8::try_from(self.groove.lava),
            ) {
                layers.push_band(Band {
                    low,
                    high,
                    kind: BandKind::Liquid {
                        top: lava,
                        kind: LiquidKind::Lava,
                    },
                });
            }
        }
        if let Some((low, high)) = Self::cavern_in(extra) {
            layers.push_band(Band {
                low,
                high,
                kind: BandKind::Air,
            });
        }
        layers
    }

    /// The cavern's floor under the crust, where its void opens and no groove runs in it.
    fn lower(&self, natural: &Natural) -> Option<i32> {
        let (low, _) = Self::cavern_in(natural.extra).filter(|_| natural.extra & GROOVED == 0)?;
        Some(i32::from(low) - 1)
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.base
    }

    /// The crust's edge overhangs its trench.
    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        super::VERSION
    }

    /// No water of its own: its liquid is the groove's lava (OBSERVED, survey 2).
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
