//! Alkali Flats and the Abandoned Boneyard (biome/frontier01; survey-frontier 2 and 6.1), shape
//! `mesa_plain`:
//! - a near-flat plain whose regional swell moves it a few blocks either way, and shallow closed
//!   bowls in it, both in the blend ([`Shape::field`]);
//! - flat-topped mesas of desert rock on a jittered lattice thinned by a slow noise: vertical
//!   walls from the column's own plain to a flat top at an absolute 100 to 108, stone under the
//!   rock. A mesa is a column's height ([`Shape::settle`]) and its plain, which the planners read,
//!   is kept in its `extra`; within [`MesaPlain::keep_out`] blocks of a dungeon, a shrine or a lot
//!   the floors ease from the plain, so no mesa stands there (OBSERVED: none on a structure);
//! - a patchy desert-rock stratum at y 52 to 68, buried where the ground stands higher and the
//!   surface where it dips to it: the coast's rock beach, low flats, the floors of bowls;
//! - the cave layer ([`Caves`]), capped by the low plain.

use serde::Deserialize;

use super::caves::Caves;
use super::{Fractal, Ground, Plain, ROCK, clear_of_spawn, sea_distance};
use crate::adventure::Natural;
use crate::adventure::shapes::toolbox::lattice::Lattice;
use crate::adventure::shapes::{
    AltStone, Band, BandKind, Build, ComposeAt, Layers, SettleAt, Settled, Shape, ShapeRow,
};
use crate::columns::column_origin;
use crate::worldgen::{mix, smoothstep};

/// The salts of its noises and lattices (ours).
const PLAIN: u64 = 0xF2_01A1_0000;
const BOWLS: u64 = 0xF2_01B0_0001;
const MESAS: u64 = 0xF2_01E5_0001;
const REGION: u64 = 0xF2_01E5_0002;
const OUTLINE: u64 = 0xF2_01E5_0003;
const STRATUM: u64 = 0xF2_0157_0001;
const STRATUM_TOP: u64 = 0xF2_0157_0002;

/// The bit of a column's `extra` that says a mesa stands on it; its plain's height in bits 0
/// to 7.
const MESA: u32 = 1 << 16;

/// A row's `params` block (data/shapes/frontier.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    plain: Plain,
    bowls: Bowls,
    mesas: Mesas,
    stratum: Stratum,
    caves: Caves,
    /// How far around a footprint or a lot the floors ease from the plain, in blocks.
    keep_out: i32,
}

/// Closed bowls in the plain (survey 2.4, 6.1.2): one per cell of a jittered lattice at the
/// rate `presence`, `depth[0] + depth[1] u` deep at its point, `radius[0] + radius[1] u'`
/// across, a smoothstep dish; their depth faded in over `fade` blocks from another zone.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bowls {
    cell: i32,
    jitter: f64,
    presence: f64,
    radius: [f64; 2],
    depth: [f64; 2],
    fade: f64,
}

impl Bowls {
    /// How deep the bowls lower the block column `(x, z)`, in blocks.
    fn drop(&self, seed: u64, x: i32, z: i32) -> f64 {
        let lattice = Lattice {
            cell: self.cell,
            jitter: self.jitter,
            salt: mix(seed ^ BOWLS),
        };
        let widest = self.radius[0] + self.radius[1];
        let p = [f64::from(x) + 0.5, f64::from(z) + 0.5];
        // The widest bowl is a few blocks across: the conversion is exact.
        let near = lattice.cells_near(x, z, widest.ceil() as i32);
        near.fold(0.0, |drop: f64, cell| {
            if lattice.draw(cell, 2) >= self.presence {
                return drop;
            }
            let [px, pz] = lattice.point(cell);
            let radius = self.radius[0] + self.radius[1] * lattice.draw(cell, 3);
            let r = ((p[0] - px) * (p[0] - px) + (p[1] - pz) * (p[1] - pz)).sqrt();
            if r >= radius {
                return drop;
            }
            let depth = self.depth[0] + self.depth[1] * lattice.draw(cell, 4);
            drop.max(depth * smoothstep(1.0 - r / radius))
        })
    }
}

/// The mesas (survey 2.2, 6.1.3): at most one per cell of a jittered lattice, present at the rate
/// `presence · smoothstep((region − level) / width)` (so whole stretches hold none); an ellipse
/// of radius `radius[0] + radius[1] u^1.5`, axis ratio `aspect[0] + aspect[1] u'`, any
/// direction, its outline wobbled `wobble` by a fine noise; a flat top at `top[0] +
/// floor(top[1] (u'' + u'''))`; standing only where the top is `least` over the plain.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mesas {
    cell: i32,
    jitter: f64,
    presence: f64,
    region: Fractal,
    level: f64,
    width: f64,
    radius: [f64; 2],
    aspect: [f64; 2],
    wobble: f64,
    outline: Fractal,
    top: [f64; 2],
    least: i32,
}

impl Mesas {
    /// The longest a mesa reaches from its point, in blocks.
    fn reach(&self) -> f64 {
        (self.radius[0] + self.radius[1])
            * (self.aspect[0] + self.aspect[1]).sqrt()
            * (1.0 + self.wobble)
    }

    /// The top of the highest mesa over the column `at`, if one covers it; none whose reach
    /// comes within [`super::SPAWN_CLEAR`] of the spawn.
    fn top(&self, seed: u64, at: &SettleAt<'_>) -> Option<i32> {
        let lattice = Lattice {
            cell: self.cell,
            jitter: self.jitter,
            salt: mix(seed ^ MESAS),
        };
        let p = [f64::from(at.x) + 0.5, f64::from(at.z) + 0.5];
        let mut wobble = None;
        let mut best: Option<i32> = None;
        // The farthest reach is a few dozen blocks: the conversion is exact.
        for cell in lattice.cells_near(at.x, at.z, self.reach().ceil() as i32) {
            let [cx, cz] = lattice.point(cell);
            let (dx, dz) = (p[0] - cx, p[1] - cz);
            let u = lattice.draw(cell, 2);
            let radius = self.radius[0] + self.radius[1] * u * u.sqrt();
            let stretch = (self.aspect[0] + self.aspect[1] * lattice.draw(cell, 3)).sqrt();
            let long = radius * stretch * (1.0 + self.wobble);
            if dx * dx + dz * dz >= long * long || !clear_of_spawn(&at.ctx, cx, cz, long) {
                continue;
            }
            let region = self.region.at(seed, REGION, cx, cz);
            let rate = self.presence * smoothstep((region - self.level) / self.width);
            if lattice.draw(cell, 4) >= rate {
                continue;
            }
            let (cos, sin) = turn(lattice.draw(cell, 5));
            let along = (dx * cos + dz * sin) / (radius * stretch);
            let across = (dz * cos - dx * sin) * stretch / radius;
            let w = *wobble.get_or_insert_with(|| {
                1.0 + self.wobble * self.outline.at(seed, OUTLINE, p[0], p[1])
            });
            if along * along + across * across >= w * w {
                continue;
            }
            let spread = self.top[1] * (lattice.draw(cell, 6) + lattice.draw(cell, 7));
            // A few blocks over 100: the conversion is exact.
            let top = (self.top[0] + spread.floor()) as i32;
            best = best.max(Some(top));
        }
        best
    }
}

/// The desert-rock stratum (survey 2.3, 6.1.4): where `field` runs over a level that falls by
/// `coast` within `near` blocks of the sea, easing back over `far`, every ground cell from `B`
/// to `T` is rock: `T = top + top_relief · top_field`, `B = T − 1 − round(depth ·
/// smoothstep((field − level) / ramp))`. Where the plain dips under `T`, the rock holds it up
/// to `T` ([`MesaPlain::settle`]).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stratum {
    field: Fractal,
    level: f64,
    coast: f64,
    near: f64,
    far: f64,
    top: f64,
    top_relief: f64,
    top_field: Fractal,
    depth: f64,
    ramp: f64,
    /// How far from another zone's warped outline the rock holds the plain up fully, in blocks.
    fade: f64,
}

impl Stratum {
    /// The rock's lowest and highest `y` at the block column `(x, z)`, if it holds any;
    /// `sea()` its distance to the sea's border.
    fn rock(&self, seed: u64, x: i32, z: i32, sea: impl FnOnce() -> f64) -> Option<(i32, i32)> {
        let (x, z) = (f64::from(x), f64::from(z));
        let f = self.field.at(seed, STRATUM, x, z);
        if f <= self.level - self.coast {
            return None;
        }
        let coast = 1.0 - smoothstep((sea() - self.near) / (self.far - self.near));
        let level = self.level - self.coast * coast;
        if f <= level {
            return None;
        }
        let top = (self.top + self.top_relief * self.top_field.at(seed, STRATUM_TOP, x, z)).round();
        let bottom = top - 1.0 - (self.depth * smoothstep((f - level) / self.ramp)).round();
        // Within a column's heights: the conversions are exact.
        Some((bottom as i32, top as i32))
    }
}

/// The shape: frontier01's ground.
#[derive(Debug)]
pub(in crate::adventure::shapes) struct MesaPlain {
    row: &'static ShapeRow,
    plain: Plain,
    bowls: Bowls,
    mesas: Mesas,
    stratum: Stratum,
    caves: Caves,
    keep_out: i32,
    /// The row key's seed: its noises and lattices, the same in every zone of the path.
    seed: u64,
    ground: Ground,
}

impl MesaPlain {
    pub(super) fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        Ok(Self {
            row: build.row,
            plain: params.plain,
            bowls: params.bowls,
            mesas: params.mesas,
            stratum: params.stratum,
            caves: params.caves,
            keep_out: params.keep_out,
            seed: build.seeds.key,
            ground: Ground::of(build)?,
        })
    }

    /// The plain under a mesa column's top, if a mesa stands on the column.
    pub(super) fn plain_under(natural: &Natural) -> Option<i32> {
        // A byte: the conversion is exact.
        (natural.extra & MESA != 0).then_some((natural.extra & 0xFF) as i32)
    }
}

impl Shape for MesaPlain {
    /// The plain with its bowls.
    fn field(&self, x: i32, z: i32, inner: f64) -> f64 {
        let fade = smoothstep(inner / (2.0 * self.bowls.fade));
        let bowl = if fade > 0.0 {
            fade * self.bowls.drop(self.seed, x, z)
        } else {
            0.0
        };
        self.plain.at(self.seed, PLAIN, x, z) - bowl
    }

    /// Where the plain dips under the stratum, the rock holds it up to the stratum's top (the
    /// coast's rock beach at 63 to 68, rock floors in deep bowls; OBSERVED: no natural ground
    /// under 60), faded toward another zone's warped outline and the plateau (design wg2 3.11).
    /// Then a mesa over the column, where one covers it and its top stands far enough over the
    /// plain: the top is the column's height, the plain kept in `extra`. A mesa's walls are its
    /// own: the zone's warped outline cuts it like any other wall.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let mut plain = Settled::plain(at.blended);
        let sea = || {
            let ground = at.ctx.ground;
            let origin = column_origin(at.x, at.z);
            let sites = at
                .sites
                .copied()
                .unwrap_or_else(|| ground.naturals.sites(origin, || ground.sites(origin)));
            sea_distance(ground, &sites, at.x, at.z)
        };
        if let Some((_, top)) = self.stratum.rock(self.seed, at.x, at.z, sea)
            && plain.height < top
        {
            let fade = at.plateau * smoothstep(at.border() / self.stratum.fade);
            // Between the plain and the rock's top: the conversion is exact.
            plain.height = (at.blended + fade * (f64::from(top) - at.blended)).round() as i32;
        }
        match self.mesas.top(self.seed, at) {
            Some(top) if top >= plain.height + self.mesas.least => Settled {
                height: top,
                // A plain under 256: the conversion is exact.
                extra: MESA | plain.height as u32,
                ..plain
            },
            _ => plain,
        }
    }

    /// A mesa column is desert rock from its plain to its top over the stone, where no floor
    /// moved it; a plain column the frontier's soil, the stratum's rock where it reaches the
    /// column (its top where the column dips to it); the cave layer under both.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let mesa = Self::plain_under(&at.natural).filter(|_| at.height == at.natural.height);
        let plain = mesa.unwrap_or(at.height);
        let mut layers = if mesa.is_some() {
            let rock = at.height - plain + 1;
            let mut layers = Layers::plain(ROCK, ROCK, rock, self.ground.stone);
            // The wedge as under the plain, its depths from the mesa's top.
            if let Some(rule) = &self.ground.wedge {
                let under = super::wedge::of(at, rule, self.ground.world, 1);
                layers.alt[0] = under
                    .map(|alt| alt.to_depth + rock - 1)
                    .filter(|&to_depth| to_depth >= rock)
                    .map(|to_depth| AltStone {
                        from_depth: rock,
                        to_depth,
                        cell: super::wedge::STONE,
                    });
            }
            layers
        } else {
            self.ground.layers(at)
        };
        let clear = clear_of_spawn(&at.ctx(), f64::from(at.x) + 0.5, f64::from(at.z) + 0.5, 0.0);
        if clear && let Some((low, high)) = self.caves.void(self.seed, at.x, at.z, plain, 0.0) {
            // Both under 256: the conversions are exact.
            layers.push_band(Band {
                low: low as u8,
                high: high as u8,
                kind: BandKind::Air,
            });
        }
        let (x, z, ground) = (at.x, at.z, at.heights.ground);
        let heights = &mut *at.heights;
        let sea = move || sea_distance(ground, heights.sites(column_origin(x, z)), x, z);
        if let Some((bottom, top)) = self.stratum.rock(self.seed, x, z, sea) {
            let mesa = mesa.is_some();
            if !mesa && (bottom..=top).contains(&at.height) {
                // The column dips to it: its top is the rock, over what is left of its soil
                // (OBSERVED: rock over dirt over stone on most low-rock columns, the beach).
                let (rock, soil) = (at.height - bottom + 1, layers.soil_depth);
                layers.alt[1] = (soil > rock).then_some(AltStone {
                    from_depth: rock,
                    to_depth: soil - 1,
                    cell: self.ground.dirt,
                });
                layers.alt.swap(0, 1);
                layers.surface = ROCK;
                layers.soil = ROCK;
                layers.soil_depth = rock;
            } else if mesa || at.height > top {
                // Buried: under 256 and over 0, the conversions are exact.
                layers.push_band(Band {
                    low: bottom.max(1) as u8,
                    high: top as u8,
                    kind: BandKind::Solid(ROCK),
                });
            }
        }
        layers
    }

    /// The plain under a mesa: dungeons, lots and shrines stand on it.
    fn plan_height(&self, natural: &Natural) -> i32 {
        Self::plain_under(natural).unwrap_or(natural.height)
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

    /// Mesa walls step by design.
    fn stepped(&self) -> bool {
        true
    }

    fn version(&self) -> u32 {
        super::VERSION
    }

    /// No water of its own (OBSERVED: its water is structures' and neighbours' spill).
    fn floods(&self) -> bool {
        false
    }

    fn shore(&self) -> Option<libretrv_content::kiwi::Cell> {
        None
    }

    fn tunnels(&self) -> f64 {
        self.row.tunnels()
    }
}

/// The cosine and sine of the turn `π·(u − ½)`, an ellipse's axis anywhere in a half turn, by
/// their Taylor polynomials (within 5e-7 over the half turn; exactly rounded operations only).
/// A copy of the giantlands slab's (design wg2 section 5: shared code stays the family's).
fn turn(u: f64) -> (f64, f64) {
    let t = std::f64::consts::PI * (u - 0.5);
    let t2 = t * t;
    let sin = t
        * (1.0
            - t2 / 6.0
                * (1.0 - t2 / 20.0 * (1.0 - t2 / 42.0 * (1.0 - t2 / 72.0 * (1.0 - t2 / 110.0)))));
    let cos = 1.0
        - t2 / 2.0 * (1.0 - t2 / 12.0 * (1.0 - t2 / 30.0 * (1.0 - t2 / 56.0 * (1.0 - t2 / 90.0))));
    (cos, sin)
}
