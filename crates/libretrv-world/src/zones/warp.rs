//! The client's warp of zone borders (FACT, the 103-457 exe; ported and checked bit for bit
//! against the exe's own code in the worldgen probe, 250,000 inputs).
//!
//! A hex cell's outline is its Voronoi cell (`FUN_140951bc0`), whose every edge the client cuts
//! into points at most 20 blocks apart (`FUN_140952f00`) and moves each point by a seed-free
//! simplex warp of up to 10 blocks along x and along z, with features of about 70 blocks
//! (`FUN_140952c40`). The warped outline is the polygon the client tests a position against
//! (`FUN_140953170`), so every zone border is a wavy line, in every world. Two neighbours cut
//! their shared edge at the same points, so their outlines meet.
//!
//! Not ported: the exe's f32 Voronoi clip (`FUN_1408ad050`), which this module does in f64; the
//! points it warps can then differ in the last bits, which moves a border by a hair at most
//! (INFERRED).

/// Perlin's permutation, which the exe's simplex reads twice over (FACT, `0x141364580`).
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

/// The x and z of the simplex's twelve gradients (FACT, `0x1413642f0`).
const GRAD: [(f64, f64); 12] = [
    (1.0, 1.0),
    (-1.0, 1.0),
    (1.0, -1.0),
    (-1.0, -1.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.0, 1.0),
    (0.0, -1.0),
];

/// The skew `(√3 − 1)/2`, the unskew `(3 − √3)/6`, the third corner's `1 − 2·unskew` and the
/// scale 70 (FACT, `0x141164f78`, `0x141164f70`, `0x141164f88`, `0x141164f90`).
const F2: f64 = f64::from_bits(0x3FD7_6CF5_D0B0_9954);
const G2: f64 = f64::from_bits(0x3FCB_0CB1_74DF_99C8);
const X2: f64 = f64::from_bits(0x3FE2_79A7_4590_331C);
const SCALE: f64 = 70.0;

/// The warp's frequency, 1/70 as an f32 (FACT, `0x141169130`), its two offsets (FACT,
/// `0x1413664b0` to `0x1413664bc`) and its reach in blocks along each axis (FACT, `0x141235120`).
const WARP_K: f32 = f32::from_bits(0x3C6A_0EA1);
const WARP_A: [f32; 2] = [-127.0, -57.0];
const WARP_B: [f32; 2] = [127.0, 57.0];
const WARP_REACH: f64 = 10.0;

/// The longest piece an outline's edge is cut into (FACT, `FUN_140951bc0` passes 20.0).
const STEP: f32 = 20.0;

/// How far a warped border may lie from the straight one, in blocks: the reach along x and along
/// z together, with a margin.
pub(crate) const BORDER_REACH: f64 = 15.0;

fn perm(i: i32) -> i32 {
    i32::from(PERM[(i & 0xFF) as usize])
}

fn fastfloor(v: f64) -> i32 {
    // Truncation, as the exe's `cvttsd2si`: a world's positions lie well within an i32.
    let i = v as i32;
    if f64::from(i) > v { i - 1 } else { i }
}

/// 2D simplex noise, `FUN_140907e10` (Gustavson's, in the exe's order of operations).
#[must_use]
pub(crate) fn simplex2(x: f64, y: f64) -> f64 {
    let s = (x + y) * F2;
    let i = fastfloor(s + x);
    let j = fastfloor(s + y);
    let t = f64::from(i.wrapping_add(j)) * G2;
    let x0 = x - (f64::from(i) - t);
    let y0 = y - (f64::from(j) - t);
    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let x1 = (x0 - f64::from(i1)) + G2;
    let y1 = (y0 - f64::from(j1)) + G2;
    let x2 = x0 - X2;
    let y2 = y0 - X2;
    let (ii, jj) = (i & 0xFF, j & 0xFF);
    let corner = |t: f64, gi: i32, x: f64, y: f64| {
        if t >= 0.0 {
            let t = t * t;
            let (gx, gy) = GRAD[gi as usize];
            (gy * y + gx * x) * (t * t)
        } else {
            0.0
        }
    };
    let n0 = corner(0.5 - x0 * x0 - y0 * y0, perm(perm(jj) + ii) % 12, x0, y0);
    let gi1 = perm(perm(jj + j1) + ii + i1) % 12;
    let n1 = corner((0.5 - x1 * x1) - y1 * y1, gi1, x1, y1);
    let gi2 = perm(perm(jj + 1) + 1 + ii) % 12;
    let n2 = corner((0.5 - x2 * x2) - y2 * y2, gi2, x2, y2);
    ((n1 + n0) + n2) * SCALE
}

/// The warp of an outline's point, `FUN_140952c40`: its whole block's simplex at 1/70, twice,
/// times 10, added to x and to z.
#[must_use]
pub fn warp(x: f32, z: f32) -> [f32; 2] {
    let xs = x.floor() * WARP_K;
    let zs = z.floor() * WARP_K;
    let along = |offset: [f32; 2]| {
        let v = simplex2(f64::from(xs + offset[0]), f64::from(zs + offset[1]));
        (v * WARP_REACH) as f32
    };
    [along(WARP_A) + x, along(WARP_B) + z]
}

/// The points an edge from `a` to `b` is cut into, `FUN_140952f00`: `n = ceil(|b − a| / 20)`
/// points `a + (b − a)·i/n` for `i` in `0..n`, `b` left out.
fn subdivide(a: [f32; 2], b: [f32; 2]) -> impl Iterator<Item = [f32; 2]> {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let length = (dx * dx + dz * dz).sqrt();
    // A few points for an edge of a cell: the conversion is exact.
    let n = (length * (1.0 / STEP)).ceil() as i32;
    let inverse = 1.0 / n.max(1) as f32;
    let (sx, sz) = (inverse * dx, inverse * dz);
    (0..n.max(0)).map(move |i| [sx * i as f32 + a[0], sz * i as f32 + a[1]])
}

/// The outline of the Voronoi cell of `site` among `others`, clipped to the box `low` to `high`,
/// each edge cut and every point warped.
#[must_use]
pub(crate) fn outline(
    site: [f32; 2],
    others: &[[f32; 2]],
    low: [f32; 2],
    high: [f32; 2],
) -> Outline {
    let edges = edges(site, others, low, high);
    Outline {
        points: edges.into_iter().flat_map(|(points, _)| points).collect(),
    }
}

/// The edges of [`outline`]'s polygon in order, each its warped points (its far corner left out:
/// the next edge's first point) and the index in `others` of the site whose bisector it runs
/// along, `None` for the box's.
pub(crate) fn edges(
    site: [f32; 2],
    others: &[[f32; 2]],
    low: [f32; 2],
    high: [f32; 2],
) -> Vec<(Vec<[f32; 2]>, Option<usize>)> {
    let mut polygon: Vec<([f64; 2], Option<usize>)> = vec![
        ([f64::from(low[0]), f64::from(low[1])], None),
        ([f64::from(high[0]), f64::from(low[1])], None),
        ([f64::from(high[0]), f64::from(high[1])], None),
        ([f64::from(low[0]), f64::from(high[1])], None),
    ];
    let s = [f64::from(site[0]), f64::from(site[1])];
    for (index, other) in others.iter().enumerate() {
        let o = [f64::from(other[0]), f64::from(other[1])];
        // Kept: the side of the bisector nearer the site, (p − m)·(o − s) <= 0.
        let normal = [o[0] - s[0], o[1] - s[1]];
        let middle = [(o[0] + s[0]) * 0.5, (o[1] + s[1]) * 0.5];
        let side = |p: [f64; 2]| (p[0] - middle[0]) * normal[0] + (p[1] - middle[1]) * normal[1];
        polygon = clip(&polygon, side, Some(index));
        if polygon.is_empty() {
            break;
        }
    }
    let corners: Vec<([f32; 2], Option<usize>)> = (polygon.iter())
        .map(|&(p, along)| ([p[0] as f32, p[1] as f32], along))
        .collect();
    let mut edges = Vec::with_capacity(corners.len());
    for (at, &(a, along)) in corners.iter().enumerate() {
        let (b, _) = corners[(at + 1) % corners.len()];
        edges.push((subdivide(a, b).map(|p| warp(p[0], p[1])).collect(), along));
    }
    edges
}

/// One pass of Sutherland and Hodgman: the part of `polygon` where `side` is at most 0, each
/// corner with the line its edge to the next runs along, `line` this pass's.
fn clip(
    polygon: &[([f64; 2], Option<usize>)],
    side: impl Fn([f64; 2]) -> f64,
    line: Option<usize>,
) -> Vec<([f64; 2], Option<usize>)> {
    let mut out: Vec<([f64; 2], Option<usize>)> = Vec::with_capacity(polygon.len() + 1);
    let mut push = |p: [f64; 2], along: Option<usize>| match out.last_mut() {
        // A corner a hair from the last: the last stays, the edge on from it is this one's.
        Some((last, last_along))
            if (p[0] - last[0]).abs() < 1e-9 && (p[1] - last[1]).abs() < 1e-9 =>
        {
            *last_along = along;
        }
        _ => out.push((p, along)),
    };
    for (at, &(a, along)) in polygon.iter().enumerate() {
        let (b, _) = polygon[(at + 1) % polygon.len()];
        let (sa, sb) = (side(a), side(b));
        if sa <= 0.0 {
            push(a, along);
        }
        if (sa <= 0.0) != (sb <= 0.0) {
            let t = sa / (sa - sb);
            let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            // Leaving, the edge on runs along the clip's line; entering, along a's edge.
            push(p, if sa <= 0.0 { line } else { along });
        }
    }
    out
}

/// A hex cell's warped outline ([`outline`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Outline {
    points: Vec<[f32; 2]>,
}

impl Outline {
    /// Whether the outline holds the position `(x, z)`: an even number of its edges cross the
    /// line from it towards +x.
    #[must_use]
    pub(crate) fn holds(&self, x: f32, z: f32) -> bool {
        let (px, pz) = (f64::from(x), f64::from(z));
        let mut inside = false;
        let n = self.points.len();
        for at in 0..n {
            let a = self.points[at].map(f64::from);
            let b = self.points[(at + 1) % n].map(f64::from);
            if (a[1] > pz) != (b[1] > pz) {
                let cross = a[0] + (pz - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if px < cross {
                    inside = !inside;
                }
            }
        }
        inside
    }
}
