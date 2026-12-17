//! The isles' islands (survey-pirate 2.5, 4.2): elliptical stamps on a jittered lattice, laid over
//! the sea floor by `max`. Each breaks the sea: a flat top at y 60 to 64, rising a block every few
//! blocks in from its shore, then a flank down to the deep floor within about 25 blocks. Their
//! sizes, shapes and turns are drawn per lattice cell from the world's seed; nothing reads the
//! zones, so the field stays a pure function of the block column.

use serde::Deserialize;

use crate::adventure::shapes::toolbox::detmath;
use crate::adventure::shapes::toolbox::lattice::Lattice;
use crate::worldgen::mix;

/// The salt of the islands' lattice (ours).
const LATTICE: u64 = 0x1_51E5_0010;

/// The draws of a lattice cell past its point's two.
const PRESENT: u64 = 2;
const AREA: u64 = 3;
const ASPECT: u64 = 4;
/// The first of the turn's draws, two a try.
const TURN: u64 = 5;

/// How many pairs of draws a turn tries before it takes none (ours: one in 10^9 needs more).
const TURN_TRIES: u64 = 16;

/// A row's islands.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adventure::shapes) struct Params {
    /// The lattice's side, in blocks: one island at most a cell, anywhere in it.
    pub(in crate::adventure::shapes) cell: i32,
    /// The share of cells holding one.
    pub(in crate::adventure::shapes) chance: f64,
    /// Its area in block columns, drawn evenly on a log scale between the two.
    pub(in crate::adventure::shapes) area: [f64; 2],
    /// The ratio of its long axis to its short one, drawn evenly between the two.
    pub(in crate::adventure::shapes) aspect: [f64; 2],
    pub(in crate::adventure::shapes) top: Top,
    /// The flank's height by distance from the shore, `[distance, y]` pairs, the distances rising:
    /// linear between them, nothing past the last.
    pub(in crate::adventure::shapes) flank: Vec<[f64; 2]>,
}

/// An island's top: `level` at its shore, a block more every `every` blocks in (`lead` blocks of
/// it reached at the shore), at most `rise` more.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::adventure::shapes) struct Top {
    pub(in crate::adventure::shapes) level: f64,
    pub(in crate::adventure::shapes) rise: f64,
    pub(in crate::adventure::shapes) every: f64,
    pub(in crate::adventure::shapes) lead: f64,
}

/// One island: its centre, its semi-axes and its long axis's direction.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Island {
    centre: [f64; 2],
    a: f64,
    b: f64,
    turn: [f64; 2],
}

impl Island {
    /// The signed distance of the point `(dx, dz)` from its centre to its shore, estimated to the
    /// first order (exact on its axes): negative inside, never deeper than its short semi-axis, the
    /// deepest any of its points lies. Near the centre the first order reads the long semi-axis
    /// along the long axis and the short one beside it, a needle of tops a level or two over the
    /// columns around (the Drowned World's lone pillars, none in its capture).
    fn shore_distance(&self, dx: f64, dz: f64) -> f64 {
        let [cos, sin] = self.turn;
        let (u, v) = (dx * cos + dz * sin, dz * cos - dx * sin);
        let (ua, vb) = (u / self.a, v / self.b);
        let r = (ua * ua + vb * vb).sqrt();
        let (ga, gb) = (ua / self.a, vb / self.b);
        let gradient = (ga * ga + gb * gb).sqrt();
        let deepest = -self.a.min(self.b);
        if gradient > 0.0 {
            ((r - 1.0) * r / gradient).max(deepest)
        } else {
            deepest
        }
    }
}

/// The long semi-axis of an ellipse of `area` block columns whose axes are `aspect` to 1.
fn longest(area: f64, aspect: f64) -> f64 {
    (area * aspect / std::f64::consts::PI).sqrt()
}

/// The islands of one row in one world.
#[derive(Debug, Clone)]
pub(in crate::adventure::shapes) struct Islands {
    lattice: Lattice,
    chance: f64,
    /// The area's log range.
    area: [f64; 2],
    aspect: [f64; 2],
    top: Top,
    flank: Vec<[f64; 2]>,
    /// How far past an island's long semi-axis its flank reaches.
    reach: f64,
    /// How far from a cell's island's centre its flank may reach, at most, in whole blocks.
    far: i32,
}

impl Islands {
    pub(in crate::adventure::shapes) fn new(params: Params, seed: u64) -> Result<Self, String> {
        let Params {
            cell,
            chance,
            area,
            aspect,
            top,
            flank,
        } = params;
        let rising = flank.windows(2).all(|pair| pair[0][0] < pair[1][0]);
        if cell < 1 || area[0] < 1.0 || area[1] < area[0] || aspect[0] < 1.0 || !rising {
            return Err("islands: a cell, areas, aspects or a flank out of order".to_owned());
        }
        let reach = flank.last().map_or(0.0, |&[d, _]| d);
        Ok(Self {
            lattice: Lattice {
                cell,
                jitter: 1.0,
                salt: mix(seed ^ LATTICE),
            },
            chance,
            area: area.map(detmath::ln),
            aspect,
            top,
            flank,
            reach,
            // A few hundred blocks: the conversion is exact.
            far: (longest(area[1], aspect[1]) + reach).ceil() as i32,
        })
    }

    /// The island of the lattice cell `at` whose flank may reach the point `(px, pz)`, if the cell
    /// holds one.
    fn island(&self, at: [i32; 2], px: f64, pz: f64) -> Option<Island> {
        let lattice = &self.lattice;
        if lattice.draw(at, PRESENT) >= self.chance {
            return None;
        }
        let centre = lattice.point(at);
        let (dx, dz) = (px - centre[0], pz - centre[1]);
        let [low, high] = self.area;
        let area = detmath::exp(low + lattice.draw(at, AREA) * (high - low));
        let far = longest(area, self.aspect[1]) + self.reach;
        if dx * dx + dz * dz > far * far {
            return None;
        }
        let [least, most] = self.aspect;
        let aspect = least + lattice.draw(at, ASPECT) * (most - least);
        let b = (area / (std::f64::consts::PI * aspect)).sqrt();
        Some(Island {
            centre,
            a: aspect * b,
            b,
            turn: self.turn(at),
        })
    }

    /// The direction of the long axis of the cell `at`'s island, even over the turns: a point
    /// drawn in the unit disc, scaled to the circle.
    fn turn(&self, at: [i32; 2]) -> [f64; 2] {
        for k in 0..TURN_TRIES {
            let u = 2.0 * self.lattice.draw(at, TURN + 2 * k) - 1.0;
            let v = 2.0 * self.lattice.draw(at, TURN + 2 * k + 1) - 1.0;
            let r2 = u * u + v * v;
            if r2 > 0.0 && r2 <= 1.0 {
                let r = r2.sqrt();
                return [u / r, v / r];
            }
        }
        [1.0, 0.0]
    }

    /// The flank's height `d` blocks off the shore, none past its last point.
    fn flank(&self, d: f64) -> Option<f64> {
        let at = self.flank.partition_point(|&[from, _]| from <= d);
        if at == 0 {
            return self.flank.first().map(|&[_, y]| y);
        }
        let [d0, y0] = self.flank[at - 1];
        let [d1, y1] = *self.flank.get(at)?;
        Some(y0 + (d - d0) / (d1 - d0) * (y1 - y0))
    }

    /// The islands' ground at the block column `(x, z)`: the highest top or flank there, none
    /// where no island reaches.
    pub(in crate::adventure::shapes) fn height(&self, x: i32, z: i32) -> Option<f64> {
        let (px, pz) = (f64::from(x) + 0.5, f64::from(z) + 0.5);
        let mut highest: Option<f64> = None;
        for at in self.lattice.cells_near(x, z, self.far) {
            let Some(island) = self.island(at, px, pz) else {
                continue;
            };
            let e = island.shore_distance(px - island.centre[0], pz - island.centre[1]);
            let top = self.top;
            let y = if e <= 0.0 {
                let rise = ((top.lead - e) / top.every).round().min(top.rise);
                Some(top.level + rise)
            } else {
                self.flank(e + 0.5)
            };
            highest = match (highest, y) {
                (Some(h), Some(y)) => Some(h.max(y)),
                (h, y) => h.or(y),
            };
        }
        highest
    }
}
