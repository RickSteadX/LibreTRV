//! The Blazing Emberlands (biome/dragon01; survey-dragon 3 and 7.1), shape `ember`:
//! - a near-flat grass plain at 69 ± 1.5, one-block terraces hundreds of blocks wide, in the
//!   blend ([`Shape::field`]);
//! - a meandering network of lava channels whose still lava stands at a fixed y 69 over a bed at
//!   68, whatever the plain's height there: flush where it lies at 69, a block or three under the
//!   banks where it lies higher, and running over the banks where they lie at 68 (S's settle at
//!   load flows it, as the official's arrives flowed);
//! - hexagonal pillars of plain stone on a fixed lattice that repeats every 100 blocks, six to a
//!   100 x 100 tile, each from the ground (or the lava) up to a tilted top at 77 to 81. A pillar is
//!   its columns' height ([`Shape::settle`]), the ground under it kept in their `extra` for the
//!   planners; within [`Shape::keep_out`] blocks of a dungeon, a shrine or a lot the floors ease
//!   from that ground, so no pillar stands there (OBSERVED: the only empty slots are on pads).
//!
//! No caves.

use libretrv_content::kiwi::Cell;
use serde::Deserialize;

use super::Ground;
use super::relief::{Channels, Term};
use crate::adventure::Natural;
use crate::adventure::shapes::toolbox::wedge;
use crate::adventure::shapes::{
    AltStone, Band, BandKind, Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape,
    ShapeRow,
};
use crate::adventure::solid;
use crate::worldgen::{mix, smoothstep};

/// The pillars' cell: plain stone (OBSERVED, survey 3.3).
const PILLAR_STONE: Cell = solid(3, 0);

/// The lattice's tile, in blocks (OBSERVED: the slots repeat every 100 blocks along x and z).
const TILE: i32 = 100;

/// The slots' centres within a tile, `x` and `z` (OBSERVED, survey 3.3: lattice cells (0,0),
/// (0,2), (2,-2), (3,0), (4,-3), (4,-1) of `x = 20.75 + 12.5 i`, `z = 25 + 25/3 i + 50/3 j`).
const SLOTS: [[f64; 2]; 6] = [
    [20.75, 25.0],
    [20.75, 58.333_333_333_333_336],
    [45.75, 8.333_333_333_333_334],
    [58.25, 50.0],
    [70.75, 8.333_333_333_333_334],
    [70.75, 41.666_666_666_666_664],
];

/// A pillar's footprint: `max(|dz|, |dx| + |dz| / 2) <= 25 / 3`, so the lattice's hexagons tile
/// the plane (OBSERVED, IoU 0.977 over 58 pillars).
const HEX: f64 = 25.0 / 3.0;

/// The salts of its noises and draws (ours).
const PLAIN: u64 = 0xD1_0001_0000;
const LAVA: u64 = 0xD1_0001_0001;
const PILLARS: u64 = 0xD1_0001_0002;

/// The bit of a column's `extra` that says a pillar stands on it, the ground's height under it in
/// bits 0 to 7, and a bit that says lava lies between the two.
const PILLAR: u32 = 1 << 16;
const LAVA_UNDER: u32 = 1 << 17;

/// A row's `params` block (data/shapes/dragon.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    plain: Plain,
    channels: Channels,
    lava: Lava,
    pillars: Pillars,
    /// How far from another zone the channels narrow to nothing, in blocks.
    fade: f64,
    /// How far around a footprint or a lot the floors ease from the ground under a pillar.
    keep_out: i32,
}

/// The plain: `base` plus its terms.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plain {
    base: f64,
    terms: Vec<Term>,
}

/// The channels' levels: the bed's top and the lava's (OBSERVED: lava top 69 in 85 % of lava
/// columns, the bed 68 whatever the plain's height), and the plain they run in: none where the
/// blended ground stands outside `range` (a neighbour's slope).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lava {
    bed: i32,
    top: i32,
    range: [f64; 2],
}

/// The pillars' tops: `tops` the levels and their weights (OBSERVED: 77 13 %, 78 24 %, 79 32 %,
/// 80 15 %, 81 9 %), tilted along a drawn direction by up to `slope` a block.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pillars {
    tops: Vec<[f64; 2]>,
    slope: f64,
}

/// The Blazing Emberlands' ground.
#[derive(Debug)]
pub(super) struct Ember {
    row: &'static ShapeRow,
    ground: Ground,
    plain: Plain,
    channels: Channels,
    lava: Lava,
    pillars: Pillars,
    fade: f64,
    keep_out: i32,
    seed: u64,
}

impl Ember {
    pub(super) fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        if params.pillars.tops.is_empty() {
            return Err(format!("{}: pillars need a top", build.key));
        }
        if params.lava.bed >= params.lava.top {
            return Err(format!("{}: the lava stands over its bed", build.key));
        }
        Ok(Self {
            row: build.row,
            ground: Ground::of(build)?,
            plain: params.plain,
            channels: params.channels,
            lava: params.lava,
            pillars: params.pillars,
            fade: params.fade,
            keep_out: params.keep_out,
            seed: build.seeds.key,
        })
    }

    /// The top of the pillar over the block column `(x, z)`, if a slot's hexagon holds it.
    fn pillar_top(&self, x: i32, z: i32) -> Option<i32> {
        let (lx, lz) = (f64::from(x.rem_euclid(TILE)), f64::from(z.rem_euclid(TILE)));
        let tile = f64::from(TILE);
        // The offset from a slot's centre, wrapped into the tile around it.
        let wrapped = |v: f64, c: f64| (v - c + tile * 0.5).rem_euclid(tile) - tile * 0.5;
        let (slot, dx, dz) = (SLOTS.iter().zip(0u64..)).find_map(|(&[cx, cz], slot)| {
            let (dx, dz) = (wrapped(lx, cx), wrapped(lz, cz));
            (dz.abs().max(dx.abs() + dz.abs() * 0.5) <= HEX).then_some((slot, dx, dz))
        })?;
        // The slot's tile, by its centre's world position: whole numbers, the conversions exact.
        let ti = ((f64::from(x) - dx) / tile).floor() as i64;
        let tj = ((f64::from(z) - dz) / tile).floor() as i64;
        let key = mix(self.seed ^ PILLARS ^ mix(ti as u64 ^ mix(tj as u64 ^ mix(slot))));
        let draw = |k: u64| (mix(key ^ k) >> 11) as f64 / (1u64 << 53) as f64;
        let total: f64 = self.pillars.tops.iter().map(|[_, w]| w).sum();
        let mut pick = draw(1) * total;
        let mut level = self.pillars.tops[0][0];
        for &[top, weight] in &self.pillars.tops {
            level = top;
            if pick < weight {
                break;
            }
            pick -= weight;
        }
        // A tilt along a drawn direction, its length made 1 by an exactly rounded root.
        let (ux, uz) = (2.0 * draw(2) - 1.0, 2.0 * draw(3) - 1.0);
        let length = (ux * ux + uz * uz).sqrt().max(1e-9);
        let tilt = self.pillars.slope * draw(4) * (dx * ux + dz * uz) / length;
        // About 80: the conversion is exact.
        Some((level + tilt + 0.5).floor() as i32)
    }

    /// The ground under a pillar a column's `extra` holds, and whether lava lies on it.
    fn under_pillar(extra: u32) -> Option<(i32, bool)> {
        // Eight bits: the conversion is exact.
        (extra & PILLAR != 0).then_some(((extra & 0xFF) as i32, extra & LAVA_UNDER != 0))
    }

    /// The layers of a pillar from over the ground at `under` (lava on it when `lava`) to the
    /// column's height: plain stone over the ground's own cells, the lava kept under the stone.
    fn pillar(&self, at: &mut ComposeAt<'_, '_>, under: i32, lava: bool) -> Layers {
        let soil = self.ground.depth(at.x, at.z);
        let over = at.height - under;
        let mut layers = Layers::plain(PILLAR_STONE, PILLAR_STONE, over, self.ground.stone);
        // The ground's top: grass kept under a pillar, dirt under lava (OBSERVED, survey 2, 3.3).
        let top = if lava {
            self.ground.dirt
        } else {
            self.ground.grass
        };
        layers.alt[0] = Some(AltStone {
            from_depth: over,
            to_depth: over,
            cell: top,
        });
        layers.alt[1] = Some(AltStone {
            from_depth: over + 1,
            to_depth: over + soil - 1,
            cell: self.ground.dirt,
        });
        if let Some(rule) = &self.ground.wedge
            && let Some(wedge) = wedge::of(at, rule, self.ground.world, soil)
        {
            // The wedge under the ground's top, not under the pillar's: a band of its own.
            let (low, high) = (under - wedge.to_depth, under - soil);
            if let (Ok(low), Ok(high)) = (u8::try_from(low.max(4)), u8::try_from(high))
                && low <= high
            {
                layers.push_band(Band {
                    low,
                    high,
                    kind: BandKind::Solid(wedge.cell),
                });
            }
        }
        if lava
            && let (Ok(low), Ok(high)) = (u8::try_from(under + 1), u8::try_from(self.lava.top))
            && low <= high
        {
            layers.push_band(Band {
                low,
                high,
                kind: BandKind::Liquid {
                    top: high,
                    kind: LiquidKind::Lava,
                },
            });
        }
        layers.plantless = true;
        layers
    }
}

impl Shape for Ember {
    /// The plain.
    fn field(&self, x: i32, z: i32, _: f64) -> f64 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        (self.plain.terms.iter().zip(0u64..)).fold(self.plain.base, |h, (term, k)| {
            h + term.at(mix(self.seed ^ PLAIN ^ k), fx, fz)
        })
    }

    /// The channels cut to their bed under the lava's level, narrowing to nothing toward other
    /// zones and the plateau (design wg2 3.11); the pillars over the ground or the lava, none on
    /// the plateau.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut settled = Settled::plain(at.blended);
        let [low, high] = self.lava.range;
        if (low..=high).contains(&at.blended) && at.plateau > 0.0 {
            let fade = || at.plateau * smoothstep(at.border() / self.fade);
            if self
                .channels
                .holds(mix(self.seed ^ LAVA), at.x, at.z, fade())
            {
                settled.height = settled.height.min(self.lava.bed);
                settled.liquid = Some((self.lava.top, LiquidKind::Lava));
            }
        }
        if at.plateau < 1.0 {
            return settled;
        }
        let Some(top) = self.pillar_top(at.x, at.z) else {
            return settled;
        };
        let lava = settled.liquid.is_some();
        let floor = if lava { self.lava.top } else { settled.height };
        if top <= floor || !(0..256).contains(&settled.height) {
            return settled;
        }
        Settled {
            height: top,
            liquid: None,
            // A ground under 256: the conversion is exact.
            extra: PILLAR | if lava { LAVA_UNDER } else { 0 } | settled.height as u32,
        }
    }

    /// Grass over the tree's dirt over the dragon stone, a dirt bed under the lava; a pillar's
    /// stone over the ground it stands on. A column a floor moved keeps the plain stack.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let own = at.height == at.natural.height;
        if own && let Some((under, lava)) = Self::under_pillar(at.natural.extra) {
            return self.pillar(at, under, lava);
        }
        self.ground.layers(at)
    }

    /// The ground under a pillar, which the floors and lairs stand on.
    fn plan_height(&self, natural: &Natural) -> i32 {
        Self::under_pillar(natural.extra).map_or(natural.height, |(under, _)| under)
    }

    fn keep_out(&self) -> i32 {
        self.keep_out
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.plain.base
    }

    /// The pillars stand as walls.
    #[cfg(test)]
    fn stepped(&self) -> bool {
        true
    }

    /// A pillar one block over the lava keeps it (its only bands are a pillar's ground).
    fn min_roof(&self) -> i32 {
        1
    }

    fn version(&self) -> u32 {
        super::VERSION
    }

    /// No water of its own: its liquid is the channels' lava (OBSERVED: water under 0.3 % of
    /// the liquid, survey 2).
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
