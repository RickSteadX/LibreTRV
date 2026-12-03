//! Frigga's Fjord's ground (biome/highlands_oxbow; survey-highlands 2 and 4.2): a flat plain at
//! 110 to 112; uplands where a broad envelope rises, tiled by flat-topped hexagonal columns
//! (37.5 blocks apart along x, 50 along z) each lifted or sunk by an offset that grows with its
//! height over the plain, so their edges are walls; and meandering rivers in steep channels, their
//! water's top at y 106 on a bed that steps down from the bank, vaulted over to y 122, tunnels
//! under the uplands.
//!
//! The blend takes the plain and the envelope (no hex offset, no river); the column's settle adds
//! its hex's offset and carves its river, both faded to nothing at the warped zone border and the
//! spawn's plateau (design wg2 3.11). A river column keeps in its `extra` what its compose needs:
//! an open one the top it was carved from, a covered one its bed and its vault's top.

use serde::Deserialize;

use super::{Ground, octaves};
use crate::adventure::shapes::{
    Add, Band, BandKind, Build, ComposeAt, Layers, LiquidKind, SettleAt, Settled, Shape, ShapeRow,
};
use crate::adventure::{MAX_GROUND, Natural};
use crate::worldgen::{mix, smoothstep};

/// The salts of its noises and draws (ours).
const PLAIN: u64 = 0x41_7000_0001;
const UPLANDS: u64 = 0x41_7000_0002;
const WOBBLE: u64 = 0x41_7000_0003;
const HEXES: u64 = 0x41_7000_0004;
const ORIGIN: u64 = 0x41_7000_0005;
const WARP: u64 = 0x41_7000_0006;
const RIVER: u64 = 0x41_7000_0007;
const WIDTH: u64 = 0x41_7000_0008;

/// A column's `extra`: bits 0-1 its river (none, open, covered), bits 2-9 an open one's top before
/// the carve or a covered one's vault top, bits 10-17 a covered one's bed, bit 18 a top the
/// world's ceiling cut.
const KIND: u32 = 0b11;
const OPEN: u32 = 1;
const COVERED: u32 = 2;
const CUT: u32 = 1 << 18;

/// A row's `params` block (data/shapes/highlands.yaml).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    plain: Plain,
    uplands: Uplands,
    hexes: Hexes,
    rivers: Rivers,
}

/// The plain: `base` plus `[weight, wavelength]` octaves of value noise.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plain {
    base: f64,
    octaves: Vec<[f64; 2]>,
}

/// The uplands' envelope over the plain: `height · max(0, (m - level) / (1 - level))^power`, `m`
/// its octaves' sum over their weights', faded in from the zone's border over `fade` of `inner`
/// (twice the distance to the border), so uplands keep off the borders.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Uplands {
    octaves: Vec<[f64; 2]>,
    level: f64,
    height: f64,
    power: f64,
    fade: f64,
}

/// The hex columns: a flat-top hex lattice `across` blocks between columns along x, `down`
/// between rows along z (alternate columns shifted half a row), its origin drawn per world, its
/// edges moved by `wobble[0] · v(wobble[1])`; each hex's offset `spread · u · max(0, F - from)`,
/// `u` drawn per hex in -1 to 1 and `F` the plain and envelope at its centre, faded in from the
/// warped border over `fade`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hexes {
    across: f64,
    down: f64,
    wobble: [f64; 2],
    spread: f64,
    from: f64,
    fade: f64,
}

/// The rivers: within the half-width of the zero line of a noise taken at warped coordinates
/// (`warp[0] · v(warp[1])` along each axis), the half-width being
/// `width[0] + width[1] · (v(width[2]) + 1) / 2`; none within `fade[0]` blocks of the warped
/// border, faded in over `fade[1]` more, and faded out where the ground nears the water
/// (`ground[0]`, over `ground[1]`). Water to `water`; the bed `beds[k][1]` where the column lies
/// less than `beds[k][0]` in from the bank, else `deep`; air over the water to `vaults[k][1]` the
/// same way, else `vault`: the bank's lip hangs low over the shallows, the vault is high over the
/// deep water.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rivers {
    warp: [f64; 2],
    octaves: Vec<[f64; 2]>,
    width: [f64; 3],
    fade: [f64; 2],
    ground: [f64; 2],
    water: i32,
    beds: Vec<[f64; 2]>,
    deep: i32,
    vaults: Vec<[f64; 2]>,
    vault: i32,
}

/// Frigga's Fjord's shape.
#[derive(Debug)]
pub(super) struct Fjord {
    row: &'static ShapeRow,
    ground: Ground,
    plain: Plain,
    uplands: Uplands,
    hexes: Hexes,
    rivers: Rivers,
    seed: u64,
    /// The hex lattice's origin, `x` and `z`.
    origin: [f64; 2],
}

/// A river's carve of a column: its bed's top and its vault's top.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Carve {
    bed: i32,
    vault: i32,
}

impl Fjord {
    pub(super) fn new(build: &Build) -> Result<Self, String> {
        let params: Params = build.row.params()?;
        let seed = build.seeds.key;
        let draw = |k: u64| (mix(seed ^ ORIGIN ^ k) >> 11) as f64 / (1u64 << 53) as f64;
        let hexes = params.hexes;
        if hexes.across <= 0.0 || hexes.down <= 0.0 {
            return Err(format!("{}: the hex lattice's spacing", build.key));
        }
        Ok(Self {
            row: build.row,
            ground: Ground::of(build)?,
            plain: params.plain,
            uplands: params.uplands,
            origin: [2.0 * hexes.across * draw(0), hexes.down * draw(1)],
            hexes,
            rivers: params.rivers,
            seed,
        })
    }

    fn plain_at(&self, x: f64, z: f64) -> f64 {
        self.plain.base + octaves(mix(self.seed ^ PLAIN), &self.plain.octaves, x, z)
    }

    /// The envelope at `(x, z)` before its fade from the border.
    fn uplands_at(&self, x: f64, z: f64) -> f64 {
        let u = &self.uplands;
        let total: f64 = u.octaves.iter().map(|[weight, _]| weight).sum();
        let m = octaves(mix(self.seed ^ UPLANDS), &u.octaves, x, z) / total;
        let over = (m - u.level) / (1.0 - u.level);
        if over <= 0.0 {
            return 0.0;
        }
        u.height * crate::adventure::shapes::toolbox::detmath::pow(over, u.power)
    }

    /// The hex of the block column `(x, z)`: its axial `q` and `r` and its centre.
    pub(super) fn hex_at(&self, x: i32, z: i32) -> ([i64; 2], [f64; 2]) {
        let h = &self.hexes;
        let (fx, fz) = (f64::from(x), f64::from(z));
        let wobble = |salt: u64| {
            h.wobble[0]
                * crate::worldgen::value_noise(
                    mix(self.seed ^ WOBBLE ^ salt),
                    0,
                    fx,
                    fz,
                    h.wobble[1],
                )
        };
        // A regular hex of circumradius 1 in (u, w): the lattice scaled to its spacing.
        let u = (fx + wobble(0) - self.origin[0]) * 1.5 / h.across;
        let w = (fz + wobble(1) - self.origin[1]) * 3f64.sqrt() / h.down;
        let q = 2.0 / 3.0 * u;
        let r = -u / 3.0 + 3f64.sqrt() / 3.0 * w;
        let [q, r] = cube_round(q, r);
        // Lattice indices of a world's hexes: the conversions are exact.
        let (qf, rf) = (q as f64, r as f64);
        let centre = [
            self.origin[0] + h.across * qf,
            self.origin[1] + h.down * (rf + qf / 2.0),
        ];
        ([q, r], centre)
    }

    /// The offset of the hex `hex` with its centre at `centre`, `envelope` the envelope's fade
    /// there (0 to 1).
    fn offset(&self, [q, r]: [i64; 2], centre: [f64; 2], envelope: f64) -> f64 {
        let h = &self.hexes;
        let f =
            self.plain_at(centre[0], centre[1]) + envelope * self.uplands_at(centre[0], centre[1]);
        let hash = mix(self.seed ^ HEXES ^ mix(q as u64 ^ mix(r as u64)));
        let u = (hash >> 11) as f64 / (1u64 << 52) as f64 - 1.0;
        h.spread * u * (f - h.from).max(0.0)
    }

    /// The river's carve of the block column `(x, z)` whose ground would stand at `top`, `fade`
    /// how far its width is kept (0 to 1), where a river runs.
    fn carve(&self, x: i32, z: i32, top: i32, fade: f64) -> Option<Carve> {
        let rv = &self.rivers;
        if fade <= 0.0 || top <= rv.water {
            return None;
        }
        let (fx, fz) = (f64::from(x), f64::from(z));
        let half = rv.width[0]
            + rv.width[1]
                * (crate::worldgen::value_noise(mix(self.seed ^ WIDTH), 0, fx, fz, rv.width[2])
                    + 1.0)
                / 2.0;
        let half = half * fade;
        let (n, gradient) = self.centreline(fx, fz);
        let d = crate::adventure::shapes::toolbox::contour::distance(n, gradient);
        let e = half - d;
        if e <= 0.0 {
            return None;
        }
        // Levels within the column: the conversions are exact.
        let step = |steps: &[[f64; 2]], or: i32| {
            (steps.iter())
                .find(|[within, _]| e < *within)
                .map_or(or, |&[_, y]| y as i32)
        };
        Some(Carve {
            bed: step(&rv.beds, rv.deep),
            vault: step(&rv.vaults, rv.vault),
        })
    }

    /// A bank where the ground beside a river lies under its water (a steep coast's blend beside
    /// the channel): the column's soil raised to the water's level, so no river runs out of its
    /// channel. Most columns stand over the water and read no neighbour.
    fn bank(&self, at: &mut ComposeAt<'_, '_>, layers: &mut Layers) {
        let water = self.rivers.water;
        if at.height >= water {
            return;
        }
        let zone = at.natural.zone;
        let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .any(|(dx, dz)| {
                let near = at.heights.natural(at.x + dx, at.z + dz);
                near.zone == zone && near.extra & KIND != 0
            });
        if beside && let Some(mut add) = Add::of(at.height + 1, water, self.ground.dirt, false) {
            add.top = self.ground.grass;
            layers.push_add(add);
            layers.plantless = true;
        }
    }

    /// The rivers' field and its gradient at `(x, z)`: the noise at warped coordinates, its
    /// gradient through the warp.
    fn centreline(&self, x: f64, z: f64) -> (f64, [f64; 2]) {
        let rv = &self.rivers;
        let [amp, wave] = rv.warp;
        let (wx, gwx) = noise_grad(mix(self.seed ^ WARP), 0, x, z, wave);
        let (wz, gwz) = noise_grad(mix(self.seed ^ WARP), 1, x, z, wave);
        let (px, pz) = (x + amp * wx, z + amp * wz);
        let seed = mix(self.seed ^ RIVER);
        let (mut n, mut g) = (0.0, [0.0; 2]);
        for (k, &[weight, wave]) in rv.octaves.iter().enumerate() {
            // A handful of octaves: the conversion is exact.
            let (v, gv) = noise_grad(seed, k as u32, px, pz, wave);
            n += weight * v;
            g[0] += weight * gv[0];
            g[1] += weight * gv[1];
        }
        // d(px, pz) / d(x, z).
        let gradient = [
            g[0] * (1.0 + amp * gwx[0]) + g[1] * amp * gwz[0],
            g[0] * amp * gwx[1] + g[1] * (1.0 + amp * gwz[1]),
        ];
        (n, gradient)
    }
}

/// The axial hex holding the fractional axial point `(q, r)`, by cube rounding.
fn cube_round(q: f64, r: f64) -> [i64; 2] {
    let s = -q - r;
    let (mut rq, mut rr, rs) = (q.round(), r.round(), s.round());
    let (dq, dr, ds) = ((rq - q).abs(), (rr - r).abs(), (rs - s).abs());
    if dq > dr && dq > ds {
        rq = -rr - rs;
    } else if dr > ds {
        rr = -rq - rs;
    }
    // Lattice indices of a world's hexes: the conversions are exact.
    [rq as i64, rr as i64]
}

/// trvd's value noise ([`crate::worldgen::value_noise`], the same value bit for bit) and its
/// gradient.
fn noise_grad(seed: u64, octave: u32, x: f64, z: f64, wave: f64) -> (f64, [f64; 2]) {
    let lattice = |ix: i64, iz: i64| {
        // The two's complement bits of the coordinates.
        let hash = mix(seed ^ mix(u64::from(octave) ^ mix(ix as u64 ^ mix(iz as u64))));
        (hash >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    };
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let slope = |t: f64| 30.0 * t * t * (t - 1.0) * (t - 1.0);
    let (fx, fz) = (x / wave, z / wave);
    let (cx, cz) = (fx.floor(), fz.floor());
    let (sx, sz) = (fx - cx, fz - cz);
    let (tx, tz) = (fade(sx), fade(sz));
    // Whole numbers far inside the range of an i64: the conversion is exact.
    let (ix, iz) = (cx as i64, cz as i64);
    let (a, b) = (lattice(ix, iz), lattice(ix + 1, iz));
    let (c, d) = (lattice(ix, iz + 1), lattice(ix + 1, iz + 1));
    let near = a + (b - a) * tx;
    let far = c + (d - c) * tx;
    let value = near + (far - near) * tz;
    let along_x = ((b - a) + ((d - c) - (b - a)) * tz) * slope(sx) / wave;
    let along_z = (far - near) * slope(sz) / wave;
    (value, [along_x, along_z])
}

impl Shape for Fjord {
    /// The plain and the envelope, faded in from the border: no hex offset, no river.
    fn field(&self, x: i32, z: i32, inner: f64) -> f64 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let fade = smoothstep(inner / self.uplands.fade);
        let uplands = if fade > 0.0 {
            fade * self.uplands_at(fx, fz)
        } else {
            0.0
        };
        self.plain_at(fx, fz) + uplands
    }

    /// The hex's offset and the river's carve on the blended height, both faded to nothing at
    /// the warped border and the plateau.
    fn settle(&self, at: &SettleAt<'_>) -> Settled {
        let border = at.border();
        let mut height = at.blended;
        let fade = smoothstep(border / self.hexes.fade) * at.plateau;
        if fade > 0.0 {
            let (hex, centre) = self.hex_at(at.x, at.z);
            // The envelope's fade at the column, as the field's (`inner` is about twice the
            // straight distance to the zone's border).
            let envelope = smoothstep(2.0 * at.borders().zone / self.uplands.fade);
            height += fade * self.offset(hex, centre, envelope);
            // A hex sinks to the plain at most: the uplands stand on it (OBSERVED, survey 2.1).
            let plain = self.plain_at(f64::from(at.x), f64::from(at.z));
            height = height.max(at.blended.min(plain));
        }
        // Within the column's height after the clamp: the conversion is exact.
        let uncut = height.round() as i32;
        let top = uncut.min(self.ceiling());
        let cut = if uncut > top { CUT } else { 0 };
        let rv = &self.rivers;
        // Clear of the border by `rv.fade[0]`, so a lower neighbour's ground never meets the water.
        let fade = smoothstep((border - rv.fade[0]) / rv.fade[1])
            * at.plateau
            * smoothstep((at.blended - rv.ground[0]) / rv.ground[1]);
        let Some(carve) = self.carve(at.x, at.z, top, fade) else {
            return Settled {
                height: top,
                liquid: None,
                extra: cut,
            };
        };
        // Each within the column, 8 bits: the conversions are exact.
        let [top_bits, bed_bits, vault_bits] =
            [top, carve.bed, carve.vault].map(|y| y as u32 & 0xFF);
        if carve.vault >= top {
            Settled {
                height: carve.bed,
                liquid: Some((rv.water, LiquidKind::Water)),
                extra: OPEN | top_bits << 2,
            }
        } else {
            Settled {
                height: top,
                liquid: None,
                extra: COVERED | vault_bits << 2 | bed_bits << 10 | cut,
            }
        }
    }

    /// The ground's cells; an open river's bed from the column it was carved from; a covered
    /// river's water and vault as a band under the roof.
    fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
        let (x, z, height) = (at.x, at.z, at.height);
        let natural = &at.natural;
        // Eight bits each: the conversions are exact.
        let a = ((natural.extra >> 2) & 0xFF) as i32;
        let bed = ((natural.extra >> 10) & 0xFF) as i32;
        match natural.extra & KIND {
            OPEN if height == natural.height => {
                self.ground.carved(x, z, a, height, self.rivers.deep)
            }
            COVERED => {
                let mut layers = self.ground.layers(x, z, height, at.water);
                // The shallow bed's dirt, as an open river's.
                if let (Ok(low), Ok(high)) = (u8::try_from(self.rivers.deep + 1), u8::try_from(bed))
                    && high >= low
                {
                    layers.push_band(Band {
                        low,
                        high,
                        kind: BandKind::Solid(self.ground.dirt),
                    });
                }
                if let (Ok(low), Ok(high)) = (u8::try_from(bed + 1), u8::try_from(a)) {
                    let top = u8::try_from(self.rivers.water).unwrap_or(u8::MAX);
                    layers.push_band(Band {
                        low,
                        high,
                        kind: BandKind::Liquid {
                            top,
                            kind: LiquidKind::Water,
                        },
                    });
                }
                layers
            }
            _ => {
                let mut layers = self.ground.layers(x, z, height, at.water);
                // The ceiling cut the grass off (OBSERVED, survey 2.1).
                if natural.extra & CUT != 0 && height == natural.height {
                    layers.surface = self.ground.dirt;
                }
                self.bank(at, &mut layers);
                layers
            }
        }
    }

    fn plan_height(&self, natural: &Natural) -> i32 {
        natural.height
    }

    fn reach(&self) -> f64 {
        self.row.reach()
    }

    fn base(&self) -> f64 {
        self.plain.base
    }

    /// Hex edges are walls, river banks drops.
    fn stepped(&self) -> bool {
        true
    }

    /// A lip of one block may hang over a river's water (OBSERVED, survey 2.2).
    fn min_roof(&self) -> i32 {
        1
    }

    fn ceiling(&self) -> i32 {
        MAX_GROUND
    }

    fn version(&self) -> u32 {
        super::VERSION
    }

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

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn the_noises_gradient_matches_its_values_and_trvds_noise() {
        for (x, z) in [(0.0, 0.0), (17.5, -300.25), (-1234.0, 987.0), (55.5, 55.5)] {
            let (v, [gx, gz]) = noise_grad(42, 3, x, z, 72.0);
            assert_eq!(v, crate::worldgen::value_noise(42, 3, x, z, 72.0));
            let at = |x: f64, z: f64| crate::worldgen::value_noise(42, 3, x, z, 72.0);
            let h = 1e-4;
            assert!((gx - (at(x + h, z) - at(x - h, z)) / (2.0 * h)).abs() < 1e-6);
            assert!((gz - (at(x, z + h) - at(x, z - h)) / (2.0 * h)).abs() < 1e-6);
        }
        // Cube rounding keeps a hex's centre in it and picks a corner's nearest.
        assert_eq!(cube_round(0.2, -0.1), [0, 0]);
        assert_eq!(cube_round(1.0, 0.0), [1, 0]);
        assert_eq!(cube_round(0.45, 0.45), [0, 1]);
    }
}
