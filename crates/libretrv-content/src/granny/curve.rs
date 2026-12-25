//! Granny animation curves: the 19 curve data formats, decoded to knots and controls, and their
//! evaluation as the 103-457 exe evaluates them.
//!
//! A curve is a B-spline of degree 0 to 2 (the install has no other) with one control per knot. In
//! the exe the knot used at time t is the first one after t, the last one when none is
//! (`FUN_1400d0d10`). A window of 2 * degree knots and controls about it is built. It copies the
//! first knot and control before the curve's start and the last ones after its end
//! (`FUN_1400de5b0`, a curve that does not loop). Then the samplers of `FUN_1400d7740`'s tables
//! blend the controls. Degree 0 takes control i, degree 1 (`FUN_1400d5130`) is linear between i-1
//! and i, and degree 2 (`FUN_1400d57f0`) is:
//!
//! ```text
//! a = (t - k[i-2]) / (k[i] - k[i-2])    b = (t - k[i-1]) / (k[i] - k[i-1])
//! w = a + b - a * b                       c = b * (t - k[i-1]) / (k[i+1] - k[i-1])
//! value = (1 - w) * p[i-2] + (w - c) * p[i-1] + c * p[i]
//! ```
//!
//! A quaternion curve's controls are first put in one hemisphere, each turned towards the one
//! before it (`FUN_1400ba020`). The result is then normalised (see the normalising sampler table at
//! `0x141230ae0`). The `D4n*` scale and offset pairs are the exe's table at `0x1412324c0`.
//!
//! The formats' layouts are read through the member names the file's own type definitions give.
//! The encodings follow LSLib (Norbyte, MIT License, `LSLib/Granny/Model/CurveData`, as
//! knowledge). Knots of the quantised formats are `k / OneOverKnotScale`, and controls `c *
//! scale + offset`. The 15- and 7-bit quaternions of `D4n*` go through the scale and offset
//! tables below.

use super::{GrannyError, Kind, Object};

/// How many knots one curve may have (the install's longest swing curves have under 100).
pub const MAX_KNOTS: usize = 4096;

/// The `D4n*` formats' scale table (LSLib's restatement of Granny's).
const QUAT_SCALES: [f32; 16] = [
    std::f32::consts::SQRT_2,
    0.707_106_77,
    0.353_553_38,
    0.353_553_38,
    0.353_553_38,
    0.176_776_69,
    0.176_776_69,
    0.176_776_69,
    -std::f32::consts::SQRT_2,
    -0.707_106_77,
    -0.353_553_38,
    -0.353_553_38,
    -0.353_553_38,
    -0.176_776_69,
    -0.176_776_69,
    -0.176_776_69,
];

/// The `D4n*` formats' offset table.
const QUAT_OFFSETS: [f32; 16] = [
    -0.707_106_77,
    -0.353_553_38,
    -0.530_330_06,
    -0.176_776_69,
    0.176_776_69,
    -0.176_776_69,
    -0.088_388_346,
    0.0,
    0.707_106_77,
    0.353_553_38,
    0.530_330_06,
    0.176_776_69,
    -0.176_776_69,
    0.176_776_69,
    0.088_388_346,
    -0.0,
];

/// What a curve animates; sets its dimension and its identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// A position, 3 values.
    Position,
    /// An orientation quaternion, x y z w.
    Orientation,
    /// A 3x3 scale-shear matrix, row major.
    ScaleShear,
}

impl Channel {
    /// How many values a sample has.
    #[must_use]
    pub fn dimension(self) -> usize {
        match self {
            Self::Position => 3,
            Self::Orientation => 4,
            Self::ScaleShear => 9,
        }
    }

    /// The value that changes nothing, as a [`Sample`].
    #[must_use]
    pub fn identity(self) -> Sample {
        match self {
            Self::Position => [0.0; 9],
            Self::Orientation => [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            Self::ScaleShear => [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        }
    }
}

/// A curve's value: the values of its channel's dimension, then zeros.
pub type Sample = [f32; 9];

/// `values`, of a channel's dimension, as a [`Sample`].
fn padded(values: &[f32]) -> Sample {
    let mut sample = [0.0; 9];
    sample[..values.len()].copy_from_slice(values);
    sample
}

/// A decoded curve.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    /// The channel's identity at every time.
    Identity,
    /// One value at every time.
    Constant(Vec<f32>),
    /// A B-spline.
    Spline {
        /// 0, 1 or 2.
        degree: u8,
        /// Non-decreasing times.
        knots: Vec<f32>,
        /// `knots.len()` controls of the channel's dimension, one after another.
        controls: Vec<f32>,
    },
}

/// The curve formats, by the number in their header (LSLib's `CurveFormat`; the exe names
/// each in its curve table at `0x14138f2d8`, `DaK32fC32f`, `DaIdentity`... `D4nK8uC7u`).
const FORMATS: [&str; 19] = [
    "DaKeyframes32f",
    "DaK32fC32f",
    "DaIdentity",
    "DaConstant32f",
    "D3Constant32f",
    "D4Constant32f",
    "DaK16uC16u",
    "DaK8uC8u",
    "D4nK16uC15u",
    "D4nK8uC7u",
    "D3K16uC16u",
    "D3K8uC8u",
    "D9I1K16uC16u",
    "D9I3K16uC16u",
    "D9I1K8uC8u",
    "D9I3K8uC8u",
    "D3I1K32fC32f",
    "D3I1K16uC16u",
    "D3I1K8uC8u",
];

fn inline_reals(object: &Object<'_>, name: &'static str, n: u32) -> Result<Vec<f32>, GrannyError> {
    let field = object.expect(name, Kind::Real32)?;
    if field.member.count.max(1) != n {
        return Err(GrannyError::Curve("unexpected inline array size"));
    }
    (0..n)
        .map(|i| {
            object.file().f32(super::Ref {
                section: field.at.section,
                offset: field
                    .at
                    .offset
                    .checked_add(i * 4)
                    .ok_or(GrannyError::Bounds("offset overflow"))?,
            })
        })
        .collect()
}

fn short(object: &Object<'_>, name: &'static str) -> Result<u16, GrannyError> {
    let field = object.expect(name, Kind::Short)?;
    let bytes = object.file().bytes(field.at, 2)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// `OneOverKnotScaleTrunc`: the high 16 bits of an `f32`.
fn trunc_scale(object: &Object<'_>) -> Result<f32, GrannyError> {
    Ok(f32::from_bits(
        u32::from(short(object, "OneOverKnotScaleTrunc")?) << 16,
    ))
}

fn knots_controls(object: &Object<'_>, width: u32) -> Result<Vec<u32>, GrannyError> {
    let values = object
        .expect("KnotsControls", Kind::ReferenceToArray)?
        .as_scalars(width)?;
    Ok(values)
}

fn reals_array(object: &Object<'_>, name: &'static str) -> Result<Vec<f32>, GrannyError> {
    object.expect(name, Kind::ReferenceToArray)?.as_reals()
}

impl Curve {
    /// Decodes the curve whose `CurveData` object (the variant a `curve2` points to) is `data`,
    /// for `channel`; a null curve is the identity.
    pub fn read(data: Option<Object<'_>>, channel: Channel) -> Result<Self, GrannyError> {
        let Some(data) = data else {
            return Ok(Self::Identity);
        };
        let fields = data.fields()?;
        let header = fields
            .first()
            .filter(|f| f.member.name.starts_with("CurveDataHeader_"))
            .ok_or(GrannyError::Curve("no curve data header"))?
            .as_inline()?;
        let header_fields = header.fields()?;
        let byte = |i: usize| -> Result<u8, GrannyError> {
            let f = header_fields
                .get(i)
                .ok_or(GrannyError::Curve("short curve header"))?;
            Ok(data.file().bytes(f.at, 1)?[0])
        };
        let (format, degree) = (byte(0)?, byte(1)?);
        let name = FORMATS
            .get(usize::from(format))
            .copied()
            .ok_or(GrannyError::Curve("unknown curve format"))?;
        if fields[0].member.name[16..] != *name {
            return Err(GrannyError::Curve("curve header names another format"));
        }
        if degree > 2 {
            return Err(GrannyError::Curve("curve degree above 2"));
        }
        let dim = channel.dimension();
        let curve = match format {
            // DaKeyframes32f: one key a frame, knots 0, 1, 2... (degree 0 in the install).
            0 => {
                let controls = reals_array(&data, "Controls")?;
                let n = controls.len() / dim;
                if usize::from(short(&data, "Dimension")?) != dim || n * dim != controls.len() {
                    return Err(GrannyError::Curve("keyframes of another dimension"));
                }
                let knots = (0..n).map(|i| i as f32).collect();
                Self::spline(degree, knots, controls, dim)?
            }
            1 => {
                let knots = reals_array(&data, "Knots")?;
                let controls = reals_array(&data, "Controls")?;
                Self::spline(degree, knots, controls, dim)?
            }
            2 => Self::Identity,
            3 => Self::constant(reals_array(&data, "Controls")?, dim)?,
            4 => Self::constant(inline_reals(&data, "Controls", 3)?, dim)?,
            5 => Self::constant(inline_reals(&data, "Controls", 4)?, dim)?,
            6 | 7 => {
                let width = if format == 6 { 2 } else { 1 };
                let scale = trunc_scale(&data)?;
                let scale_offsets = reals_array(&data, "ControlScaleOffsets")?;
                if scale_offsets.len() != 2 * dim {
                    return Err(GrannyError::Curve("scale-offsets of another dimension"));
                }
                let raw = knots_controls(&data, width)?;
                let n = raw.len() / (dim + 1);
                if n * (dim + 1) != raw.len() {
                    return Err(GrannyError::Curve("knots and controls do not divide"));
                }
                let knots = raw[..n].iter().map(|&k| k as f32 / scale).collect();
                let controls = raw[n..]
                    .iter()
                    .enumerate()
                    .map(|(i, &c)| c as f32 * scale_offsets[i % dim] + scale_offsets[dim + i % dim])
                    .collect();
                Self::spline(degree, knots, controls, dim)?
            }
            8 | 9 => {
                if channel != Channel::Orientation {
                    return Err(GrannyError::Curve("a quaternion curve on another channel"));
                }
                let (width, bits, unit) = if format == 8 {
                    (2, 15, 1.0 / 32_767.0)
                } else {
                    (1, 7, 1.0 / 127.0)
                };
                let selector = short(&data, "ScaleOffsetTableEntries")?;
                let scale = data.real("OneOverKnotScale")?;
                let raw = knots_controls(&data, width)?;
                let n = raw.len() / 4;
                if n * 4 != raw.len() {
                    return Err(GrannyError::Curve("knots and controls do not divide"));
                }
                let table = |k: usize| {
                    let entry = usize::from((selector >> (4 * k)) & 0xF);
                    (QUAT_SCALES[entry] * unit, QUAT_OFFSETS[entry])
                };
                let tables = [table(0), table(1), table(2), table(3)];
                let knots = raw[..n].iter().map(|&k| k as f32 / scale).collect();
                let mut controls = Vec::with_capacity(n * 4);
                for c in raw[n..].as_chunks::<3>().0 {
                    controls.extend(quaternion(c[0], c[1], c[2], bits, &tables));
                }
                Self::spline(degree, knots, controls, dim)?
            }
            10..=18 => {
                // Three scales and offsets (one for the I1 scale formats), and per knot three
                // values (D3, D9I3) or one (I1).
                let (width, per_knot) = match format {
                    10 => (2, 3),
                    11 => (1, 3),
                    13 => (2, 3),
                    15 => (1, 3),
                    16 => (4, 1),
                    17 | 12 => (2, 1),
                    _ => (1, 1),
                };
                let (scales, offsets) = if matches!(format, 12 | 14) {
                    (
                        vec![data.real("ControlScale")?],
                        vec![data.real("ControlOffset")?],
                    )
                } else {
                    (
                        inline_reals(&data, "ControlScales", 3)?,
                        inline_reals(&data, "ControlOffsets", 3)?,
                    )
                };
                let knot_scale = if format == 16 {
                    1.0
                } else {
                    trunc_scale(&data)?
                };
                let raw = knots_controls(&data, width)?;
                let value = |v: u32| {
                    if format == 16 {
                        f32::from_bits(v)
                    } else {
                        v as f32
                    }
                };
                let n = raw.len() / (per_knot + 1);
                if n * (per_knot + 1) != raw.len() {
                    return Err(GrannyError::Curve("knots and controls do not divide"));
                }
                let knots = raw[..n].iter().map(|&k| value(k) / knot_scale).collect();
                let mut controls = Vec::with_capacity(n * dim);
                for c in raw[n..].chunks_exact(per_knot) {
                    // Three values: x y z of a position or the diagonal of a scale; one: the
                    // same value through each of the three scales (D3I1) or the one scale
                    // (D9I1).
                    let xyz: [f32; 3] = std::array::from_fn(|i| {
                        let raw = value(c[i.min(per_knot - 1)]);
                        let k = i.min(scales.len() - 1);
                        raw * scales[k] + offsets[k]
                    });
                    match (channel, format) {
                        (Channel::Position, 10 | 11 | 16 | 17 | 18) => controls.extend(xyz),
                        (Channel::ScaleShear, 12..=15) => {
                            controls.extend([xyz[0], 0.0, 0.0, 0.0, xyz[1], 0.0, 0.0, 0.0, xyz[2]])
                        }
                        _ => return Err(GrannyError::Curve("a curve format on another channel")),
                    }
                }
                Self::spline(degree, knots, controls, dim)?
            }
            _ => return Err(GrannyError::Curve("unknown curve format")),
        };
        Ok(curve)
    }

    fn constant(values: Vec<f32>, dim: usize) -> Result<Self, GrannyError> {
        if values.len() != dim || !values.iter().all(|v| v.is_finite()) {
            return Err(GrannyError::Curve("constant of another dimension"));
        }
        Ok(Self::Constant(values))
    }

    fn spline(
        degree: u8,
        knots: Vec<f32>,
        controls: Vec<f32>,
        dim: usize,
    ) -> Result<Self, GrannyError> {
        if knots.is_empty() || knots.len() > MAX_KNOTS {
            return Err(GrannyError::Curve("knot count out of range"));
        }
        if controls.len() != knots.len() * dim {
            return Err(GrannyError::Curve("controls do not match the knots"));
        }
        if !knots.iter().chain(&controls).all(|v| v.is_finite())
            || knots.windows(2).any(|w| w[1] < w[0])
        {
            return Err(GrannyError::Curve(
                "knots out of order or values not finite",
            ));
        }
        Ok(Self::Spline {
            degree,
            knots,
            controls,
        })
    }

    /// The value at time `t` (seconds), clamped to the curve's knots.
    #[must_use]
    pub fn sample(&self, t: f32, channel: Channel) -> Sample {
        let dim = channel.dimension();
        let (degree, knots, controls) = match self {
            Self::Identity => return channel.identity(),
            Self::Constant(v) => return padded(v),
            Self::Spline {
                degree,
                knots,
                controls,
            } => ((*degree).min(2), knots, controls),
        };
        let n = knots.len();
        let last = knots[n - 1];
        let t = if t.is_finite() {
            t.clamp(knots[0].min(0.0), last)
        } else {
            0.0
        };
        // The first knot after t, else the last (FUN_1400d0d10).
        let i = knots.partition_point(|&k| k <= t).min(n - 1);
        let at = |j: isize| -> usize {
            usize::try_from(j.clamp(0, isize::try_from(n - 1).unwrap_or(isize::MAX))).unwrap_or(0)
        };
        let i = isize::try_from(i).unwrap_or(0);
        let k = |j: isize| knots[at(i + j)];
        // The degree + 1 controls blended, in order.
        let mut p = [[0.0f32; 9]; 3];
        let p = &mut p[..=usize::from(degree)];
        for (q, j) in p.iter_mut().zip(-isize::from(degree)..=0) {
            let from = at(i + j) * dim;
            *q = padded(&controls[from..from + dim]);
        }
        if channel == Channel::Orientation {
            // One hemisphere: each control turned towards the one before it, as aligned
            // (FUN_1400ba020).
            for j in 1..p.len() {
                let dot: f32 = (p[j][..dim].iter().zip(&p[j - 1]))
                    .map(|(a, b)| a * b)
                    .sum();
                if dot < 0.0 {
                    p[j].iter_mut().for_each(|v| *v = -*v);
                }
            }
        }
        let ratio = |num: f32, den: f32| if den == 0.0 { 0.0 } else { num / den };
        let weights = match degree {
            0 => [1.0, 0.0, 0.0],
            1 => {
                let f = ratio(t - k(-1), k(0) - k(-1));
                [1.0 - f, f, 0.0]
            }
            _ => {
                let a = ratio(t - k(-2), k(0) - k(-2));
                let b = ratio(t - k(-1), k(0) - k(-1));
                let w = a + b - a * b;
                let c = ratio(t - k(-1), k(1) - k(-1)) * b;
                [1.0 - w, w - c, c]
            }
        };
        let mut out = [0.0f32; 9];
        for (w, q) in weights.iter().zip(p.iter()) {
            for (o, v) in out[..dim].iter_mut().zip(q) {
                *o += w * v;
            }
        }
        if channel == Channel::Orientation {
            let len = out[..dim].iter().map(|v| v * v).sum::<f32>().sqrt();
            if len > 0.0 {
                for v in &mut out[..dim] {
                    *v /= len;
                }
            } else {
                return channel.identity();
            }
        }
        out
    }
}

/// A `D4n*` control's quaternion: three `bits`-bit values, the sign of the fourth in the first
/// word's top bit and the fourth's place in the other two words' top bits (LSLib).
fn quaternion(a: u32, b: u32, c: u32, bits: u32, tables: &[(f32, f32); 4]) -> [f32; 4] {
    let mask = (1 << bits) - 1;
    let top = |v: u32| (v >> bits) & 1;
    let missing = usize::try_from((top(b) << 1) | top(c)).unwrap_or(0);
    let s2 = (missing + 1) & 3;
    let s3 = (s2 + 1) & 3;
    let s4 = (s3 + 1) & 3;
    let value = |v: u32, s: usize| (v & mask) as f32 * tables[s].0 + tables[s].1;
    let (da, db, dc) = (value(a, s2), value(b, s3), value(c, s4));
    let mut dd = (1.0 - (da * da + db * db + dc * dc)).max(0.0).sqrt();
    if top(a) == 1 {
        dd = -dd;
    }
    let mut q = [0.0f32; 4];
    q[s2] = da;
    q[s3] = db;
    q[s4] = dc;
    q[missing] = dd;
    q
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spline(degree: u8, knots: &[f32], controls: &[f32]) -> Curve {
        Curve::Spline {
            degree,
            knots: knots.to_vec(),
            controls: controls.to_vec(),
        }
    }

    #[test]
    fn degree_one_is_linear_between_knots() {
        let c = spline(
            1,
            &[0.0, 1.0, 2.0],
            &[0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0],
        );
        let v = c.sample(0.5, Channel::Position);
        assert!((v[0] - 0.5).abs() < 1e-6 && (v[1] - 1.0).abs() < 1e-6);
        // Clamped at both ends.
        assert_eq!(c.sample(-1.0, Channel::Position), padded(&[0.0, 0.0, 0.0]));
        assert_eq!(c.sample(9.0, Channel::Position), padded(&[3.0, 3.0, 3.0]));
    }

    #[test]
    fn degree_two_matches_the_exe_formula() {
        // Knots 0..4, controls x = 0, 1, 4, 9, 16 (in a 3-vector).
        let knots = [0.0, 1.0, 2.0, 3.0, 4.0];
        let controls: Vec<f32> = [0.0f32, 1.0, 4.0, 9.0, 16.0]
            .iter()
            .flat_map(|&x| [x, 0.0, 0.0])
            .collect();
        let c = spline(2, &knots, &controls);
        // t = 2.5: i = 3; a = (2.5-1)/(3-1) = 0.75, b = 0.5, w = 0.875, c = 0.5 * 0.5/2 = 0.125.
        let expect = 0.125 * 1.0 + 0.75 * 4.0 + 0.125 * 9.0;
        assert!((c.sample(2.5, Channel::Position)[0] - expect).abs() < 1e-5);
        // At a knot the curve is continuous.
        let left = c.sample(2.0 - 1e-4, Channel::Position)[0];
        let right = c.sample(2.0, Channel::Position)[0];
        assert!((left - right).abs() < 1e-2);
    }

    #[test]
    fn quaternions_blend_same_hemisphere() {
        let c = spline(1, &[0.0, 1.0], &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0]);
        // q and -q are one rotation: the blend stays the identity.
        let v = c.sample(0.5, Channel::Orientation);
        assert!((v[3].abs() - 1.0).abs() < 1e-6);
        let c = spline(1, &[0.0, 1.0], &[0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0]);
        let v = c.sample(0.5, Channel::Orientation);
        let len: f32 = v.iter().map(|x| x * x).sum();
        assert!((len - 1.0).abs() < 1e-5);
        assert!((v[1] - v[3]).abs() < 1e-6);
    }

    #[test]
    fn packed_quaternions_unpack() {
        // Selector 0 everywhere: scale sqrt(2)/32767, offset -sqrt(2)/2. Values of half range are 0.
        let t = [(QUAT_SCALES[0] / 32_767.0, QUAT_OFFSETS[0]); 4];
        let mid = 16_384;
        // Missing component 3 (w): b and c top bits 1, 1; positive.
        let q = quaternion(mid, mid | 0x8000, mid | 0x8000, 15, &t);
        assert!(q[0].abs() < 1e-3 && q[1].abs() < 1e-3 && q[2].abs() < 1e-3);
        assert!((q[3] - 1.0).abs() < 1e-3);
        let q = quaternion(mid | 0x8000, mid | 0x8000, mid | 0x8000, 15, &t);
        assert!((q[3] + 1.0).abs() < 1e-3);
    }

    #[test]
    fn bad_splines_are_errors() {
        assert!(Curve::spline(1, vec![], vec![], 3).is_err());
        assert!(Curve::spline(1, vec![1.0, 0.0], vec![0.0; 6], 3).is_err());
        assert!(Curve::spline(1, vec![0.0, 1.0], vec![0.0; 5], 3).is_err());
        assert!(Curve::spline(1, vec![0.0, f32::NAN], vec![0.0; 6], 3).is_err());
        assert!(Curve::constant(vec![0.0; 2], 3).is_err());
    }
}
