//! The exe's noise nodes the families and the Drowned World's tint use (design wg2 3.14): the 2D
//! and 3D simplex kernels, the `simplex` node's summed octaves on the plane and in space, the
//! `sampler` with its linear ramp (offset, scale, output range), the `smoothtwostep2x` ramp's
//! curve, `bomb` (rotated copies of a child stamped around jittered points) and the `parametric`
//! `spiral`. Ported from the worldgen probe's port of the 103-457 exe
//! (target/agents/worldgen-probe/src/noise.rs, itself checked bit for bit against the exe's own
//! code), in the exe's operation order and `f32`/`f64` split. The other node types, modes and
//! ramps are left out: no family takes them.
//!
//! The kernels are exact arithmetic and stay bit-exact with the exe. Where the exe calls the C
//! runtime (`sinf`/`cosf` in `bomb`, `atan2f`, `sinf` and `powf` in `spiral`), this port calls
//! [`super::detmath32`], so those nodes are the same on every machine but not bit-exact with the
//! exe's. No node takes a seed: a shape moves its input by a seeded offset.

use super::detmath32::{atan2f, cosf, powf, sinf};

/// Perlin's permutation, which the exe reads twice over (FACT, `0x141364580`).
const PERM: [u8; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69,
    142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148, 247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219,
    203, 117, 35, 11, 32, 57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122, 60, 211, 133, 230,
    220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54, 65, 25, 63, 161, 1, 216, 80, 73, 209, 76,
    132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173,
    186, 3, 64, 52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206,
    59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183, 170, 213, 119, 248, 152, 2, 44, 154, 163,
    70, 221, 153, 101, 155, 167, 43, 172, 9, 129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232,
    178, 185, 112, 104, 218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162,
    241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157, 184, 84, 204,
    176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141,
    128, 195, 78, 66, 215, 61, 156, 180,
];

/// The twelve gradients of the 2D and 3D kernels (FACT, `0x1413642f0`).
const GRAD3: [[f64; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

/// The 2D kernel's skew `(√3 − 1)/2`, unskew `(3 − √3)/6`, third corner `1 − 2·unskew` and scale
/// (FACT, `0x141164f78`, `0x141164f70`, `0x141164f88`, `0x141164f90`).
const S2_F2: f64 = f64::from_bits(0x3FD7_6CF5_D0B0_9954);
const S2_G2: f64 = f64::from_bits(0x3FCB_0CB1_74DF_99C8);
const S2_X2: f64 = f64::from_bits(0x3FE2_79A7_4590_331C);
const S2_SCALE: f64 = 70.0;

/// The 3D kernel's skew 1/3, unskew 1/6, corner radius 0.6 and scale (FACT, `0x14108a1e0`,
/// `0x141156b10`, `0x141082e90`, `0x141156b28`).
const S3_F3: f64 = f64::from_bits(0x3FD5_5555_5555_5555);
const S3_G3: f64 = f64::from_bits(0x3FC5_5555_5555_5555);
const S3_T: f64 = f64::from_bits(0x3FE3_3333_3333_3333);
const S3_SCALE: f64 = 32.0;

/// The `simplex` node's default amplitude divisor (1.88) and lacunarity (2.1379) (FACT, its
/// constructor).
const DIVISOR: f32 = f32::from_bits(0x3FF0_A3D7);
const LACUNARITY: f32 = f32::from_bits(0x4008_D3AF);

/// The xorshift's float step 2^-32 and half step 2^-33, and `bomb`'s angle scale 2π (FACT,
/// `0x1410e77b4`, `0x1410e77b0`, `0x141235130`).
const RNG_STEP: f32 = f32::from_bits(0x2F80_0000);
const RNG_HALF: f32 = f32::from_bits(0x2F00_0000);
const TWO_PI: f32 = f32::from_bits(0x40C9_0FDB);

/// `bomb`'s default radius √2 (FACT, its constructor).
const BOMB_RADIUS: f32 = f32::from_bits(0x3FB5_04F3);

/// `spiral`'s 1/π (FACT, `0x141147740`).
const INV_PI: f32 = f32::from_bits(0x3EA2_F983);

/// `CVTTSD2SI`: truncation, `i32::MIN` when the result does not fit or the input is NaN.
fn cvtt(v: f64) -> i32 {
    if v > -2_147_483_649.0 && v < 2_147_483_648.0 {
        v as i32
    } else {
        i32::MIN
    }
}

/// The kernels' floor: truncation, one less when it came out above.
fn fastfloor(v: f64) -> i32 {
    let i = cvtt(v);
    if f64::from(i) > v {
        i.wrapping_sub(1)
    } else {
        i
    }
}

fn perm(i: i32) -> i32 {
    i32::from(PERM[(i & 0xFF) as usize])
}

/// The exe's clamp to 0..1: 0 for NaN.
pub(crate) fn clamp01(v: f32) -> f32 {
    let x = if v > 0.0 { v } else { 0.0 };
    if x < 1.0 { x } else { 1.0 }
}

/// 2D simplex, `FUN_140907e10` (Gustavson's), in -1 to 1.
pub(crate) fn simplex2(x: f64, y: f64) -> f64 {
    let s = (x + y) * S2_F2;
    let i = fastfloor(s + x);
    let j = fastfloor(s + y);
    let t = f64::from(i.wrapping_add(j)) * S2_G2;
    let x0 = x - (f64::from(i) - t);
    let y0 = y - (f64::from(j) - t);
    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let x1 = (x0 - f64::from(i1)) + S2_G2;
    let y1 = (y0 - f64::from(j1)) + S2_G2;
    let x2 = x0 - S2_X2;
    let y2 = y0 - S2_X2;
    let (ii, jj) = (i & 0xFF, j & 0xFF);
    let corner = |t: f64, gi: i32, x: f64, y: f64| {
        if t >= 0.0 {
            let t = t * t;
            let t = t * t;
            let [gx, gy, _] = GRAD3[gi as usize];
            (gy * y + gx * x) * t
        } else {
            0.0
        }
    };
    let n0 = corner((0.5 - x0 * x0) - y0 * y0, perm(perm(jj) + ii) % 12, x0, y0);
    let gi1 = perm(perm(jj + j1) + ii + i1) % 12;
    let n1 = corner((0.5 - x1 * x1) - y1 * y1, gi1, x1, y1);
    let gi2 = perm(perm(jj + 1) + 1 + ii) % 12;
    let n2 = corner((0.5 - x2 * x2) - y2 * y2, gi2, x2, y2);
    ((n1 + n0) + n2) * S2_SCALE
}

/// 3D simplex, `FUN_140908110` (Gustavson's), in -1 to 1.
pub(crate) fn simplex3(x: f64, y: f64, z: f64) -> f64 {
    let s = ((x + y) + z) * S3_F3;
    let i = fastfloor(s + x);
    let j = fastfloor(s + y);
    let k = fastfloor(s + z);
    let t = f64::from(k.wrapping_add(j).wrapping_add(i)) * S3_G3;
    let x0 = x - (f64::from(i) - t);
    let y0 = y - (f64::from(j) - t);
    let z0 = z - (f64::from(k) - t);
    // The second and third corners' offsets, the comparisons in the exe's order.
    let (i1, j1, k1, i2, j2, k2) = if x0 >= y0 {
        if y0 >= z0 {
            (1, 0, 0, 1, 1, 0)
        } else if x0 >= z0 {
            (1, 0, 0, 1, 0, 1)
        } else {
            (0, 0, 1, 1, 0, 1)
        }
    } else if y0 >= z0 {
        if x0 >= z0 {
            (0, 1, 0, 1, 1, 0)
        } else {
            (0, 1, 0, 0, 1, 1)
        }
    } else {
        (0, 0, 1, 0, 1, 1)
    };
    let x1 = (x0 - f64::from(i1)) + S3_G3;
    let y1 = (y0 - f64::from(j1)) + S3_G3;
    let z1 = (z0 - f64::from(k1)) + S3_G3;
    let x2 = (x0 - f64::from(i2)) + S3_F3;
    let y2 = (y0 - f64::from(j2)) + S3_F3;
    let z2 = (z0 - f64::from(k2)) + S3_F3;
    let (x3, y3, z3) = (x0 - 0.5, y0 - 0.5, z0 - 0.5);
    let (ii, jj, kk) = (i & 0xFF, j & 0xFF, k & 0xFF);
    let gi = |a: i32, b: i32, c: i32| perm(perm(perm(kk + c) + jj + b) + ii + a) % 12;
    let corner = |x: f64, y: f64, z: f64, g: i32| {
        let t = ((S3_T - x * x) - y * y) - z * z;
        if t >= 0.0 {
            let t = t * t;
            let t = t * t;
            let [gx, gy, gz] = GRAD3[g as usize];
            ((gy * y + gx * x) + gz * z) * t
        } else {
            0.0
        }
    };
    let n0 = corner(x0, y0, z0, gi(0, 0, 0));
    let n1 = corner(x1, y1, z1, gi(i1, j1, k1));
    let n2 = corner(x2, y2, z2, gi(i2, j2, k2));
    let n3 = corner(x3, y3, z3, gi(1, 1, 1));
    (((n1 + n0) + n2) + n3) * S3_SCALE
}

/// The `simplex` node: `octaves` octaves of the kernel, each at `lacunarity` times the last's
/// frequency and its amplitude divided by `divisor` once more, summed (`KOctaveMode` sum); in -1 to
/// 1 whatever the count (the exe does not normalise the sum, so more octaves overshoot a little).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Simplex {
    pub(crate) octaves: i32,
    pub(crate) divisor: f32,
    pub(crate) lacunarity: f32,
}

impl Default for Simplex {
    /// The exe's defaults: one octave, divisor 1.88, lacunarity 2.1379.
    fn default() -> Self {
        Self {
            octaves: 1,
            divisor: DIVISOR,
            lacunarity: LACUNARITY,
        }
    }
}

impl Simplex {
    /// `octaves` octaves at the exe's defaults otherwise.
    pub(crate) fn octaves(octaves: i32) -> Self {
        Self {
            octaves,
            ..Self::default()
        }
    }

    pub(crate) fn eval2(&self, x: f32, y: f32) -> f32 {
        let (mut x, mut y) = (x, y);
        let (mut acc, mut amp) = (0.0f64, 1.0f64);
        for _ in 0..self.octaves.max(0) {
            let v = (simplex2(f64::from(x), f64::from(y)) / amp) as f32;
            acc += f64::from(v);
            (x, y) = (x * self.lacunarity, y * self.lacunarity);
            amp *= f64::from(self.divisor);
        }
        acc as f32
    }

    /// In space (FACT, vtable slot 12 `140908f50`; the client's chunk tint takes one octave,
    /// worldgen-probe/exe-noise.md section 5.2).
    pub(crate) fn eval3(&self, x: f32, y: f32, z: f32) -> f32 {
        let (mut x, mut y, mut z) = (x, y, z);
        let (mut acc, mut amp) = (0.0f64, 1.0f64);
        for _ in 0..self.octaves.max(0) {
            let v = (simplex3(f64::from(x), f64::from(y), f64::from(z)) / amp) as f32;
            acc += f64::from(v);
            (x, y, z) = (
                x * self.lacunarity,
                y * self.lacunarity,
                z * self.lacunarity,
            );
            amp *= f64::from(self.divisor);
        }
        acc as f32
    }
}

/// The `sampler` ramp `smoothtwostep2x` (`KRampShape`, `FUN_140905fa0`): a quintic over each half
/// of 0..1.
pub(crate) fn smooth_two_step_2x(t: f32) -> f32 {
    let high = t > 0.5;
    let u = if high { (t + t) - 1.0 } else { t + t };
    let v = (((u * 3.0 - 7.5) * u) + 5.0) * ((u * u) * u);
    if high { v + 0.5 } else { v }
}

/// A node of the trees the families build.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    Simplex(Simplex),
    Spiral(Spiral),
}

impl Node {
    /// The range a parent `sampler` maps to 0..1 (slot 10).
    pub(crate) fn range(&self) -> (f32, f32) {
        match self {
            Self::Simplex(_) => (-1.0, 1.0),
            Self::Spiral(_) => (0.0, 1.0),
        }
    }

    /// Its value on the plane (slot 13: the world's x and z).
    pub(crate) fn eval2(&self, a: f32, b: f32) -> f32 {
        match self {
            Self::Simplex(n) => n.eval2(a, b),
            Self::Spiral(n) => n.eval2(a, b),
        }
    }
}

/// The `sampler` node with a linear ramp: its child read at `(p + offset) / scale` (each axis),
/// mapped from the child's range to 0..1, then to `min` to `max`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sampler {
    pub(crate) min: f32,
    pub(crate) max: f32,
    pub(crate) offset: [f32; 2],
    pub(crate) scale: [f32; 2],
    child: Node,
    /// The child's range, kept when it is set (as the exe's holder does).
    child_range: (f32, f32),
}

impl Sampler {
    /// A sampler of `child` with the exe's defaults: output 0..1, offset 0, scale 100.
    pub(crate) fn new(child: Node) -> Self {
        Self {
            min: 0.0,
            max: 1.0,
            offset: [0.0; 2],
            scale: [100.0; 2],
            child_range: child.range(),
            child,
        }
    }

    /// The output range `min` to `max`.
    pub(crate) fn out(self, min: f32, max: f32) -> Self {
        Self { min, max, ..self }
    }

    /// The same scale on both axes.
    pub(crate) fn scale(self, scale: f32) -> Self {
        Self {
            scale: [scale; 2],
            ..self
        }
    }

    pub(crate) fn offset(self, offset: [f32; 2]) -> Self {
        Self { offset, ..self }
    }

    pub(crate) fn eval2(&self, a: f32, b: f32) -> f32 {
        let a = (a + self.offset[0]) / self.scale[0];
        let b = (b + self.offset[1]) / self.scale[1];
        let (low, high) = self.child_range;
        let t = (self.child.eval2(a, b) - low) / (high - low);
        (self.max - self.min) * t + self.min
    }
}

/// Marsaglia's xorshift128 as the exe steps it (`FUN_140554670`), `bomb`'s per-cell draws.
struct XorShift128 {
    x: u32,
    y: u32,
    z: u32,
    w: u32,
}

impl XorShift128 {
    fn new(w: u32) -> Self {
        Self {
            x: 123_456_789,
            y: 362_436_069,
            z: 521_288_629,
            w,
        }
    }

    fn next(&mut self) -> u32 {
        let t = self.x ^ (self.x << 11);
        (self.x, self.y, self.z) = (self.y, self.z, self.w);
        self.w = (((self.w >> 11) ^ t) >> 8) ^ self.w ^ t;
        self.w
    }
}

/// The `bomb` node (`140800320`, plane only): for each of the four unit cells around the point, a
/// copy of its child centred on a jittered point and turned by an angle (both from the cell's
/// FNV hash, no seed), weighted by `1 − distance / radius`; the largest of the four.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Bomb {
    pub(crate) child: Node,
    pub(crate) jitter: f32,
    pub(crate) radius: f32,
    /// The scale of the turned offset along x and along z.
    pub(crate) scale: [f32; 2],
}

impl Bomb {
    /// A bomb of `child` at the exe's defaults: jitter 1, radius √2, scale 1.
    pub(crate) fn new(child: Node) -> Self {
        Self {
            child,
            jitter: 1.0,
            radius: BOMB_RADIUS,
            scale: [1.0; 2],
        }
    }

    pub(crate) fn eval2(&self, a: f32, b: f32) -> f32 {
        let round = |v: f32| {
            let v = f64::from(v);
            cvtt(if v > 0.0 { v + 0.5 } else { v - 0.5 })
        };
        let (ix, iy) = (round(a), round(b));
        let inv_radius = 1.0 / self.radius;
        let stamp = |cx: i32, cy: i32| {
            let hash = (((cx as u32 ^ 0x811C_9DC5).wrapping_mul(0x0100_0193) ^ cy as u32)
                .wrapping_mul(0x0100_0193))
            .wrapping_mul(0x0100_0193);
            let mut draw = XorShift128::new(hash);
            let u1 = draw.next() as f32 * RNG_STEP;
            let u2 = draw.next() as f32 * RNG_STEP - 0.5;
            let angle = (draw.next() as f32 * RNG_STEP + RNG_HALF) * TWO_PI;
            let px = u2 * self.jitter + (cx as f32 + 0.5);
            let pz = (u1 - 0.5) * self.jitter + (cy as f32 + 0.5);
            let (ex, ez) = (px - a, pz - b);
            let distance = (ez * ez + ex * ex).sqrt();
            let (dx, dz) = (a - px, b - pz);
            let (sin, cos) = (sinf(angle), cosf(angle));
            let rx = (dx * cos - dz * sin) * self.scale[0];
            let rz = (dz * cos + dx * sin) * self.scale[1];
            clamp01((self.radius - distance) * inv_radius) * self.child.eval2(rx, rz)
        };
        let out = [
            stamp(ix - 1, iy - 1),
            stamp(ix, iy - 1),
            stamp(ix - 1, iy),
            stamp(ix, iy),
        ];
        // The exe's compares: the second operand wins ties.
        let m23 = if out[2] > out[3] { out[2] } else { out[3] };
        let m01 = if out[0] > out[1] { out[0] } else { out[1] };
        if m23 >= m01 { m23 } else { m01 }
    }
}

/// How a `spiral` turns its phase into a value (`KSpiralStyle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SpiralStyle {
    /// `sin(phase)`.
    #[default]
    Sin,
    /// A sawtooth rising across each arm: `frac(phase / π)`.
    Inwards,
}

/// The `parametric` node's `spiral` (`140802380`): phase `θ · arms/2 + r · radial` around the
/// origin, through its style, `^exponent`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spiral {
    pub(crate) radial: f32,
    /// `|v|^exponent` (no `max` factor, as the exe) in place of `max · v^exponent` where `v > 0`.
    pub(crate) abs: bool,
    pub(crate) exponent: f32,
    pub(crate) max: f32,
    pub(crate) min: f32,
    pub(crate) arms: f32,
    pub(crate) style: SpiralStyle,
}

impl Default for Spiral {
    /// The exe's defaults: radial 1, exponent 1, 0..1, two arms, sine.
    fn default() -> Self {
        Self {
            radial: 1.0,
            abs: false,
            exponent: 1.0,
            max: 1.0,
            min: 0.0,
            arms: 2.0,
            style: SpiralStyle::Sin,
        }
    }
}

impl Spiral {
    fn core(&self, r: f32, theta: f32) -> f32 {
        let phase = theta * (self.arms * 0.5) + r * self.radial;
        let v = match self.style {
            SpiralStyle::Sin => sinf(phase),
            SpiralStyle::Inwards => {
                let w = phase * INV_PI;
                w - fastfloor(f64::from(w)) as f32
            }
        };
        let o = if self.abs {
            powf(v.abs(), self.exponent)
        } else if v > 0.0 {
            powf(v, self.exponent) * self.max
        } else {
            0.0
        };
        o * (self.max - self.min) + self.min
    }

    pub(crate) fn eval2(&self, x: f32, y: f32) -> f32 {
        self.core((x * x + y * y).sqrt(), atan2f(y, x))
    }
}

/// A `sampler` of a default `simplex` (one octave at scale 100) to `min`..`max`: the form the
/// soil tree and most fitted fields take.
pub(crate) fn simplex_sampler(octaves: i32, scale: f32, min: f32, max: f32) -> Sampler {
    Sampler::new(Node::Simplex(Simplex::octaves(octaves)))
        .scale(scale)
        .out(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values of the worldgen probe's port (`noise.rs`, checked bit for bit against the exe) at
    /// the same inputs, their bits as it prints them: `simplex2`, `simplex3`, the `simplex` node
    /// on the plane (three octaves) and in space (one and three), and a `smoothtwostep2x` sampler.
    #[test]
    fn the_kernels_and_samplers_give_the_exe_ports_bits() {
        for (x, y, bits) in SIMPLEX2 {
            assert_eq!(simplex2(x, y).to_bits(), bits, "simplex2 {x} {y}");
        }
        for (x, y, z, bits) in SIMPLEX3 {
            assert_eq!(simplex3(x, y, z).to_bits(), bits, "simplex3 {x} {y} {z}");
        }
        let octaves = Simplex::octaves(3);
        // The fae surface's sampler: 76 to 116 through `smoothtwostep2x`, as fae takes it.
        let unit = simplex_sampler(1, 280.0, 0.0, 1.0);
        let fae = |x, z| (116.0 - 76.0) * smooth_two_step_2x(unit.eval2(x, z)) + 76.0;
        for (x, z, [a, c]) in NODES {
            assert_eq!(octaves.eval2(x, z).to_bits(), a, "octaves {x} {z}");
            assert_eq!(fae(x, z).to_bits(), c, "sampler {x} {z}");
        }
        for (x, y, z, [one, three]) in NODES3 {
            let at = |node: Simplex| node.eval3(x, y, z).to_bits();
            assert_eq!(at(Simplex::default()), one, "one octave {x} {y} {z}");
            assert_eq!(at(octaves), three, "three octaves {x} {y} {z}");
        }
    }

    /// `bomb` over `spiral` against the probe port, which calls libm where this one calls
    /// `detmath32`: the same within a few `f32` units.
    #[test]
    fn a_bomb_of_spirals_matches_the_exe_port_within_its_transcendentals() {
        let spiral = |style| Spiral {
            radial: 8.0,
            style,
            ..Spiral::default()
        };
        let sin = Bomb::new(Node::Spiral(spiral(SpiralStyle::Sin)));
        let inwards = Bomb::new(Node::Spiral(spiral(SpiralStyle::Inwards)));
        for (a, b, [s, i]) in BOMBS {
            assert!((sin.eval2(a, b) - s).abs() < 1e-5, "sin {a} {b}");
            assert!((inwards.eval2(a, b) - i).abs() < 1e-5, "inwards {a} {b}");
        }
    }

    // Printed by a scratch program over the probe port (outside the repository).
    const SIMPLEX2: [(f64, f64, u64); 7] = [
        (0.0, 0.0, 0x0000_0000_0000_0000),
        (0.37, -1.25, 0x3FA0_D9C9_16AD_D79D),
        (12.5, 7.75, 0x3FC2_89DB_AAAB_55B4),
        (-103.21, 44.9, 0x3FB9_6EED_885B_B4F0),
        (1234.5678, -987.65, 0xBFAB_A46A_774E_2560),
        (0.01, 0.99, 0xBFDE_7989_B5FD_FEB4),
        (77.7, 3.0, 0xBFE1_49D9_C914_4470),
    ];
    const SIMPLEX3: [(f64, f64, f64, u64); 5] = [
        (0.37, -1.25, 2.5, 0xBFD5_2D8C_80AE_5EC9),
        (12.5, 7.75, -3.1, 0xBFDA_FC3C_2F37_31F9),
        (-103.21, 44.9, 0.05, 0x3FC1_80E9_A6D6_55CE),
        (5.0, 3.5, 9.25, 0x3FE3_D8F4_F597_689C),
        (-0.4, 0.6, -0.8, 0xBFB3_C4EC_ED92_A92F),
    ];
    const NODES: [(f32, f32, [u32; 2]); 6] = [
        (0.3, 0.7, [0x3E97_9AB1, 0x42BF_FFFD]),
        (12.4, -3.3, [0x3F1D_3F76, 0x42BD_F6D8]),
        (-50.25, 81.5, [0xBE94_7815, 0x42CD_744F]),
        (1000.0, -1000.0, [0x3ED6_BA58, 0x42D0_4444]),
        (-1234.0, 567.0, [0x3EF2_8234, 0x42B3_8D72]),
        (89.0, -4410.0, [0x3F2D_E7CA, 0x42E0_A27B]),
    ];
    const NODES3: [(f32, f32, f32, [u32; 2]); 6] = [
        (0.37, -1.25, 2.5, [0xBEA9_6C64, 0x3C83_3588]),
        (12.5, 7.75, -3.1, [0xBED7_E1D7, 0xBE46_931C]),
        (-103.21, 44.9, 0.05, [0x3E0C_0896, 0x3F00_8491]),
        (-1.5, 3.5, 0.6, [0xBF29_3731, 0xBF14_177A]),
        (-0.4, 0.6, -0.8, [0xBDA0_7271, 0xBEDC_9C93]),
        (-6.6, 3.6, -1.5, [0x3EB9_68CB, 0x3EFF_0074]),
    ];
    const BOMBS: [(f32, f32, [f32; 2]); 6] = [
        (0.3, 0.4, [0.148_343_95, 0.532_328_5]),
        (2.7, -1.2, [0.547_491_25, 0.558_253_17]),
        (-5.5, 3.25, [0.515_377, 0.180_432_47]),
        (10.1, 10.9, [0.090_848_26, 0.439_287_28]),
        (0.5, 0.5, [0.132_451_58, 0.042_325_66]),
        (-17.3, -2.05, [0.0, 0.175_254_36]),
    ];
}
