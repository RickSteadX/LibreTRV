//! The noises the fae ground is drawn with (survey-fae 4): the exe's 2D simplex moved by a
//! world's offset, and its spiral stamps, `bomb` over a `parametric spiral` (survey 2.4 and 4.D):
//! one crescent with a curled head and a tapering tail per jittered lattice cell, turned at
//! random. The surface's curls, fae03's caverns, fae01's scoops and fae02's gorges are each a
//! stamp field of their own.

use serde::Deserialize;

use crate::adventure::shapes::toolbox::noise::{
    Bomb, Node, Simplex, Spiral, SpiralStyle, simplex2,
};
use crate::worldgen::mix;

/// A world's offset of a noise, `salt` its own: two whole numbers of blocks within ±32,768, so
/// two worlds' fields differ and one world's fields do not line up (ours: the official offsets
/// are UNKNOWN, survey 6).
pub(super) fn offset(seed: u64, salt: u64) -> [f64; 2] {
    let word = mix(seed ^ salt);
    // 16 bits each: the conversions are exact.
    let along = |bits: u64| f64::from((bits & 0xFFFF) as u16) - 32_768.0;
    [along(word), along(word >> 16)]
}

/// One octave of the exe's 2D simplex at `scale` blocks, `amp` times (-amp to amp).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Octave {
    pub(super) scale: f64,
    #[serde(default = "one")]
    pub(super) amp: f64,
}

fn one() -> f64 {
    1.0
}

/// A noise of a world: an [`Octave`] at its offset.
#[derive(Debug, Clone, Copy)]
pub(super) struct Noise {
    octave: Octave,
    offset: [f64; 2],
}

impl Noise {
    pub(super) fn new(octave: Octave, seed: u64, salt: u64) -> Self {
        Self {
            octave,
            offset: offset(seed, salt),
        }
    }

    /// Its value at the block column `(x, z)`.
    pub(super) fn at(&self, x: i32, z: i32) -> f64 {
        let Octave { scale, amp } = self.octave;
        let [ox, oz] = self.offset;
        amp * simplex2((f64::from(x) + ox) / scale, (f64::from(z) + oz) / scale)
    }
}

/// The exe's `simplex` node of `octaves` octaves (divisor 1.88, lacunarity 2.1379) at `scale`
/// blocks, at a world's offset: fae01's hall plan (survey 4.F).
#[derive(Debug, Clone, Copy)]
pub(super) struct Fractal {
    simplex: Simplex,
    scale: f32,
    offset: [f32; 2],
}

impl Fractal {
    pub(super) fn new(octaves: i32, scale: f32, seed: u64, salt: u64) -> Self {
        // Within ±32,768: exact in an f32.
        let [ox, oz] = offset(seed, salt).map(|v| v as f32);
        Self {
            simplex: Simplex::octaves(octaves),
            scale,
            offset: [ox, oz],
        }
    }

    pub(super) fn at(&self, x: i32, z: i32) -> f32 {
        // Block coordinates of a world are well within an f32's whole numbers.
        let (x, z) = (x as f32 + self.offset[0], z as f32 + self.offset[1]);
        self.simplex.eval2(x / self.scale, z / self.scale)
    }
}

/// How a stamp's spiral runs across its arms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Style {
    /// A smooth crest along each arm (`sin`): the caverns' and gorges' rounded walls.
    Sin,
    /// A sawtooth (`inwards`): a vertical wall on one side of an arm and a ramp on the other,
    /// fae01's scoops (survey 2.4, INFERRED).
    Inwards,
}

/// A stamp field's row: its lattice in blocks, its spiral's turns a lattice unit (`radial`), its
/// style and its arms (the exe's default 2; one arm draws a single crescent).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StampsRow {
    pub(super) cell: f32,
    pub(super) radial: f32,
    pub(super) style: Style,
    #[serde(default = "two")]
    pub(super) arms: f32,
}

fn two() -> f32 {
    2.0
}

/// A stamp field of a world: `bomb` over `spiral` at its lattice, at its offset; 0 to 1, 1 on an
/// arm's crest at a stamp's centre, 0 a lattice unit and a half from every stamp.
#[derive(Debug, Clone)]
pub(super) struct Stamps {
    bomb: Bomb,
    cell: f32,
    offset: [f32; 2],
}

impl Stamps {
    pub(super) fn new(row: StampsRow, seed: u64, salt: u64) -> Self {
        let style = match row.style {
            Style::Sin => SpiralStyle::Sin,
            Style::Inwards => SpiralStyle::Inwards,
        };
        let spiral = Spiral {
            radial: row.radial,
            style,
            arms: row.arms,
            ..Spiral::default()
        };
        // Within ±32,768: exact in an f32.
        let [ox, oz] = offset(seed, salt).map(|v| v as f32);
        Self {
            bomb: Bomb::new(Node::Spiral(spiral)),
            cell: row.cell,
            offset: [ox, oz],
        }
    }

    /// Its value at the block column `(x, z)`.
    pub(super) fn at(&self, x: i32, z: i32) -> f32 {
        // Block coordinates of a world are well within an f32's whole numbers.
        let (x, z) = (x as f32 + self.offset[0], z as f32 + self.offset[1]);
        self.bomb.eval2(x / self.cell, z / self.cell)
    }
}
