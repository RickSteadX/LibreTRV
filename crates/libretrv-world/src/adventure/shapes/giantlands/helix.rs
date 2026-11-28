//! The Sundered Uplands' helical stone ramps (design wg2 section 4, unit G2; the connectors survey,
//! section 6): the only terrain that joins the floor to the slab. Each is a helicoid of giantlands
//! stone standing in a round shaft cut through the slab, climbing from the floor to a head about
//! six blocks over the plate tops.
//!
//! - **Where** (OBSERVED: 45 of 47 wholly giantlands 128-cells hold exactly one, none holds two):
//!   one per world-aligned [`CELL`], its axis anywhere in the cell with its disc ([`Helix::disc`],
//!   the radius plus 2) inside it, so a column reads its own cell's ramp only. A cell keeps its
//!   ramp where the disc lies in giantlands zones (INFERRED: no official disc reaches another
//!   zone), off the spawn's plateau and off the starting hexes' shrine points (ours). Lots keep off
//!   the discs ([`reserved`]); dungeons ignore them, their cells going over everything (OBSERVED:
//!   15 of 80 official ramps meet a prefab).
//! - **Shape** (OBSERVED-fitted, 70 clean ramps): outer radius 8.5 to 14 and twist 6.8 to 10.2
//!   degrees a block of rise, each about uniform and independent; either hand; any phase. The
//!   tread is 1.5 either side of the mid-surface, tapering elliptically to the rim and to the open
//!   axis, its top and bottom jittered by up to half a block per column. The mid-surface ends a
//!   little over y 134 (OBSERVED: the head is at 135 in 52 % of ramps, 133-136 in 76 %); below the
//!   floor the ramp is buried.
//! - **The shaft**: the slab is cut within 1.5 blocks inside the tread's rim (OBSERVED, the shaft
//!   wall minus the rim's radius a median -1.48), so the tread's outer edge passes under the
//!   plates and meets them at their height.
//!
//! A cell's ramp reads the zone layout, the recipe's starting hexes and the spawn only, never a
//! height, a plan or a profile, so a settle or a planner may read it as safely as a compose (design
//! wg2 3.9). It is decided once per cell and kept in the stamp memo; a column then does arithmetic:
//! one distance and, inside the disc, one `atan2` and up to three turns.

use libretrv_content::kiwi::Cell;

use crate::adventure::shapes::toolbox::detmath;
use crate::adventure::shapes::toolbox::lattice::Lattice;
use crate::adventure::shapes::{Add, GroundCtx};
use crate::adventure::{PLATEAU_RADIUS, PLATEAU_RAMP};
use crate::worldgen::mix;
use crate::worlds::{Biome, ZoneRole};
use crate::zones::{Hex, Placement};

/// The side of the ramps' cells, in blocks, aligned on the world's origin (OBSERVED: the centres
/// modulo 128 leave an empty band 23-26 blocks wide across the multiples of 128).
pub(crate) const CELL: i32 = 128;

/// The outer radius's range: the farthest column centre with tread cells.
const RADIUS: [f64; 2] = [8.5, 14.0];
/// The twist's range, degrees of turn a block of rise (a turn rises 35 to 53 blocks).
const TWIST: [f64; 2] = [6.8, 10.2];
/// Half the tread's thickness, either side of its mid-surface (OBSERVED: 3 thick at 66 % of
/// columns between r 3 and R - 4, 2 at 16 %, 4 at 17 %).
const HALF: f64 = 1.5;
/// How far in from the rim and out from the axis the tread thins (OBSERVED: mean thickness 1.6 at
/// the rim, 3.0 six blocks in; about 2.1 at r 1).
const TAPER_RIM: f64 = 5.0;
const TAPER_AXIS: f64 = 2.0;
/// The open axis's radius: no tread nearer (OBSERVED fill 0.006 at r < 1).
const AXIS: f64 = 1.0;
/// How far a column's tread top and bottom stray, either way.
const JITTER: f64 = 0.5;
/// The mid-surface's highest `y`: the head (OBSERVED, 1-3 columns reach the head's cell, so the
/// end follows the mid-surface, not a flat cut). The survey's 134.0 puts the highest cell at 134
/// or 135 about evenly; a quarter block more makes 135 the mode at about 80 %, as the official
/// heads have it (52 %, the rest mostly lower).
const HEAD: f64 = 134.25;
/// The highest tread cell.
const HEAD_CELL: i32 = 135;
/// How far under the floor turns are still drawn: their tops may break through it.
const BURIED: f64 = 4.0;
/// The shaft's radius, this far inside the rim.
const SHAFT: f64 = 1.5;
/// The disc's radius, this far outside the rim: what lots keep off and what lies in its cell.
const DISC: f64 = 2.0;
/// The plates' middle: a tread top from here up takes the plate's top cell (OBSERVED: tread tops
/// at y >= 127 are grass or stone as the plate tops are).
const PLATE_TOP: i32 = 127;
/// How far a disc keeps from a starting hex's site and centre, where its shrine stands (ours: a
/// pad's footprint and its ramp).
const SHRINE_CLEAR: f64 = 40.0;
/// The lattice's salt, its key in the stamp memo.
const SALT: u64 = 0x5EA1_4E11_C000_0128;
/// The points on a disc's edge whose zones are read, and the turn between them: cos and sin of
/// 360° / 32.
const RING: usize = 32;
const RING_STEP: [f64; 2] = [0.980_785_280_403_230_4, 0.195_090_322_016_128_25];

/// A ramp: its axis, its radius, its twist in degrees a block, its hand (1: the angle grows with
/// `y`; -1), its phase (the mid-surface's `y` at angle 0, modulo a turn's rise) and the salt of its
/// columns' jitter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Helix {
    pub(crate) centre: [f64; 2],
    pub(crate) radius: f64,
    pub(crate) twist: f64,
    pub(crate) hand: i8,
    pub(crate) phase: f64,
    salt: u64,
}

/// The ramp of the cell `cell`, if it holds one: decided once and kept in the stamp memo.
pub(crate) fn helix_of_cell(ctx: &GroundCtx<'_>, cell: [i32; 2]) -> Option<Helix> {
    let made = ctx.stamp(SALT, cell, || {
        let helix = Helix::drawn(ctx.ground.seed, cell);
        helix.fits(ctx).then_some(helix)
    });
    made.map(|helix| *helix)
}

/// The ramp of the block column `(x, z)`'s cell, if it holds one.
pub(crate) fn helix_at(ctx: &GroundCtx<'_>, x: i32, z: i32) -> Option<Helix> {
    helix_of_cell(ctx, [x.div_euclid(CELL), z.div_euclid(CELL)])
}

/// Whether a ramp's disc meets the box of block columns from `low` to `high` (lots keep off).
pub(crate) fn reserved(ctx: &GroundCtx<'_>, low: [i32; 2], high: [i32; 2]) -> bool {
    let cells = |axis: usize| low[axis].div_euclid(CELL)..=high[axis].div_euclid(CELL);
    cells(0).any(|i| {
        cells(1).any(|j| helix_of_cell(ctx, [i, j]).is_some_and(|helix| helix.meets(low, high)))
    })
}

impl Helix {
    /// The cell `cell`'s candidate in the world of the ground seed `seed` (connectors survey 6.1).
    fn drawn(seed: u64, cell: [i32; 2]) -> Self {
        let lattice = Lattice {
            cell: CELL,
            jitter: 1.0,
            salt: mix(seed ^ SALT),
        };
        let draw = |k| lattice.draw(cell, k);
        let radius = RADIUS[0] + draw(2) * (RADIUS[1] - RADIUS[0]);
        let twist = TWIST[0] + draw(3) * (TWIST[1] - TWIST[0]);
        // The disc and its margin inside the cell, the axis uniform over the rest.
        let (side, margin) = (f64::from(CELL), radius + DISC);
        let along = |n: i32, draw: f64| f64::from(n) * side + margin + draw * (side - 2.0 * margin);
        Self {
            centre: [along(cell[0], draw(0)), along(cell[1], draw(1))],
            radius,
            twist,
            hand: if draw(4) < 0.5 { 1 } else { -1 },
            phase: draw(5) * 360.0 / twist,
            // The two's complement bits of the cell's indices.
            salt: mix(lattice.salt ^ mix(cell[0] as u64 ^ mix(cell[1] as u64))),
        }
    }

    /// Whether it stands where a ramp may: its disc in giantlands, off the plateau and the shrines.
    fn fits(&self, ctx: &GroundCtx<'_>) -> bool {
        let reach = self.radius + DISC;
        let clear_of = |[x, z]: [f64; 2], clear: f64| {
            let (dx, dz) = (self.centre[0] - x, self.centre[1] - z);
            dx * dx + dz * dz > (reach + clear) * (reach + clear)
        };
        if !clear_of(ctx.spawn(), PLATEAU_RADIUS + PLATEAU_RAMP) {
            return false;
        }
        let ground = ctx.ground;
        let zones = &ground.recipe().zones;
        let mut shrines = (zones.iter())
            .filter(|zone| zone.role == ZoneRole::Start && zone.rule.placement == Placement::Fixed)
            .flat_map(|zone| {
                let hex = Hex::new(zone.rule.a, zone.rule.b);
                [
                    ground.layout.site(hex),
                    hex.centre(ground.layout.hex_size()),
                ]
            });
        if shrines.any(|point| !clear_of(point.map(f64::from), SHRINE_CLEAR)) {
            return false;
        }
        // Within the world's few rings of hexes: the conversions are exact after the floor.
        let giantlands = |x: f64, z: f64| {
            let zone = ctx.zone_at(x.floor() as i32, z.floor() as i32);
            zone.is_some_and(|zone| zones[zone].biome == Biome::Giantlands)
        };
        let mut way = [1.0, 0.0];
        for _ in 0..RING {
            let [x, z] = [0, 1].map(|axis| self.centre[axis] + reach * way[axis]);
            if !giantlands(x, z) {
                return false;
            }
            way = [
                way[0] * RING_STEP[0] - way[1] * RING_STEP[1],
                way[0] * RING_STEP[1] + way[1] * RING_STEP[0],
            ];
        }
        giantlands(self.centre[0], self.centre[1])
    }

    /// The solid runs of its treads in the block column `(x, z)` over a floor at `floor`, rising:
    /// each turn of the mid-surface that crosses the column, from `floor - 4` to the head, gives the
    /// cells between its jittered bottom and top, above the floor and at the head's cell at most.
    /// Where more than three turns would show (a floor under about y 30), the highest three.
    pub(crate) fn treads(&self, x: i32, z: i32, floor: i32) -> [Option<(i32, i32)>; 3] {
        let mut runs = [None; 3];
        let [dx, dz] = self.offset(x, z);
        let r = (dx * dx + dz * dz).sqrt();
        if !(AXIS..=self.radius).contains(&r) {
            return runs;
        }
        let half = self.half_thickness(r);
        let degrees = detmath::atan2(dz, dx) * (180.0 / std::f64::consts::PI);
        let theta = if degrees < 0.0 {
            degrees + 360.0
        } else {
            degrees
        };
        // The mid-surface crosses the column at `base + k * rise` for every whole k.
        let rise = 360.0 / self.twist;
        let base = self.phase + f64::from(self.hand) * theta / self.twist;
        let lowest = f64::from(floor) - BURIED;
        // A few turns either side of the phase: the conversions are exact.
        let (first, last) = (
            ((lowest - base) / rise).ceil() as i32,
            ((HEAD - base) / rise).floor() as i32,
        );
        let mut found = 0;
        for k in (first..=last).rev() {
            if found == runs.len() {
                break;
            }
            let mid = base + f64::from(k) * rise;
            let [up, down] = self.jitter(x, z, k);
            let (top, bottom) = (mid + half + up, mid - half + down);
            // Cells whose centres lie between the bottom and the top: within the column's
            // heights, so the conversions are exact.
            let low = ((bottom - 0.5).ceil() as i32).max(floor + 1);
            let high = ((top - 0.5).floor() as i32).min(HEAD_CELL);
            if low <= high {
                runs[found] = Some((low, high));
                found += 1;
            }
        }
        runs[..found].reverse();
        runs
    }

    /// [`Helix::treads`] as runs of `stone` above the column's height, not walked on as a level
    /// (no seats, no upper plants), a top at the plates' height taking the plates' top cell `top`.
    pub(crate) fn adds(
        &self,
        x: i32,
        z: i32,
        floor: i32,
        stone: Cell,
        top: Cell,
    ) -> [Option<Add>; 3] {
        self.treads(x, z, floor).map(|run| {
            let (low, high) = run?;
            let mut add = Add::of(low, high, stone, false)?;
            if high >= PLATE_TOP {
                add.top = top;
            }
            Some(add)
        })
    }

    /// Whether the column lies in its shaft, where the slab is removed.
    pub(crate) fn shaft(&self, x: i32, z: i32) -> bool {
        self.distance(x, z) <= self.radius - SHAFT
    }

    /// Whether the column lies in its disc, which lots keep off.
    pub(crate) fn disc(&self, x: i32, z: i32) -> bool {
        self.distance(x, z) <= self.radius + DISC
    }

    /// Whether its disc meets the box of block columns from `low` to `high`: the box's column
    /// nearest the axis lies in it.
    fn meets(&self, low: [i32; 2], high: [i32; 2]) -> bool {
        // Inside its cell: the conversions are exact after the floor.
        let nearest = |axis: usize| (self.centre[axis].floor() as i32).clamp(low[axis], high[axis]);
        self.disc(nearest(0), nearest(1))
    }

    /// The tread's half-thickness at `r` from the axis: [`HALF`], pinched elliptically to the rim
    /// and the axis.
    fn half_thickness(&self, r: f64) -> f64 {
        let (rim, axis) = (self.radius + 0.5 - r, r - AXIS);
        let pinch = (1.0 - rim / TAPER_RIM)
            .max(1.0 - axis / TAPER_AXIS)
            .max(0.0);
        HALF * (1.0 - pinch * pinch).sqrt()
    }

    /// The jitter of the column `(x, z)`'s tread top and bottom on turn `k`, each within
    /// [`JITTER`] either way.
    fn jitter(&self, x: i32, z: i32, k: i32) -> [f64; 2] {
        // The two's complement bits of the column and the turn.
        let word = mix(self.salt ^ mix(k as u64 ^ mix(x as u64 ^ mix(z as u64))));
        let unit = |bits: u64| (bits & 0xFF_FFFF) as f64 / f64::from(1 << 24);
        [word, word >> 32].map(|bits| JITTER * (2.0 * unit(bits) - 1.0))
    }

    /// The column's centre less the axis.
    fn offset(&self, x: i32, z: i32) -> [f64; 2] {
        [
            f64::from(x) + 0.5 - self.centre[0],
            f64::from(z) + 0.5 - self.centre[1],
        ]
    }

    /// The column's centre's distance from its axis.
    fn distance(&self, x: i32, z: i32) -> f64 {
        let [dx, dz] = self.offset(x, z);
        (dx * dx + dz * dz).sqrt()
    }
}

#[cfg(test)]
#[path = "helix_tests.rs"]
mod tests;
