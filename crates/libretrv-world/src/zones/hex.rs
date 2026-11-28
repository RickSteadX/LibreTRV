//! The zone grid's hexes: axial coordinates, the rounding of a position to a hex, a hex's centre,
//! hex distance and the two ring walks of the client (FACT, docs/research/w2-zone-layout-and-map.md
//! section 4.1).
//!
//! Every float is an `f32` computed in the order of the exe's instructions, so that a position
//! rounds to the hex the client rounds it to.

use std::cmp::Ordering;

/// √3 as the exe holds it (`0x141362ea0`).
pub(crate) const SQRT3: f32 = f32::from_bits(0x3FDD_B3D7);

/// One third (`0x140fe8754`).
const THIRD: f32 = f32::from_bits(0x3EAA_AAAB);

/// Two thirds (`0x141158cd0`).
const TWO_THIRDS: f32 = f32::from_bits(0x3F2A_AAAB);

/// A hex of the zone grid in axial coordinates: pointy-top hexes whose axes are the world's x and
/// z (FACT, `FUN_14088a4a0`). Hex (0, 0) is centred on the world's origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hex {
    /// The axis along x.
    pub q: i32,
    /// The axis along z.
    pub r: i32,
}

impl Hex {
    /// The hex centred on the world's origin, from which zones count their rings.
    pub const ORIGIN: Self = Self { q: 0, r: 0 };

    /// The hex (q, r).
    #[must_use]
    pub const fn new(q: i32, r: i32) -> Self {
        Self { q, r }
    }

    /// The hex distance to `other`: `(|dq + dr| + |dq| + |dr|) / 2` (FACT, `FUN_14088a5c0`).
    #[must_use]
    pub fn distance(self, other: Self) -> i32 {
        let dq = self.q - other.q;
        let dr = self.r - other.r;
        ((dq + dr).abs() + dq.abs() + dr.abs()) / 2
    }

    /// The key the client stores a cell under, `(r << 16) | (q & 0xFFFF)` with each half an
    /// `i16` (FACT, `FUN_140952c30`): the keys of the `worldmapdungeon` service's map.
    #[must_use]
    pub fn key(self) -> u32 {
        (u32::from(self.r as u16) << 16) | u32::from(self.q as u16)
    }

    /// The hex a key names (the inverse of [`Hex::key`]).
    #[must_use]
    pub(crate) fn from_key(key: u32) -> Self {
        Self {
            q: i32::from(key as u16 as i16),
            r: i32::from((key >> 16) as u16 as i16),
        }
    }

    /// The hex's centre in blocks for a hex size of `size` (x, z): `x = √3 (r/2 + q) s_x` and
    /// `z = 1.5 r s_z` (FACT, `FUN_140951bc0`; `FUN_140952800` gives the same values).
    #[must_use]
    pub fn centre(self, size: [f32; 2]) -> [f32; 2] {
        let r = self.r as f32;
        let q = self.q as f32;
        [(SQRT3 * (r * 0.5 + q)) * size[0], (1.5 * r) * size[1]]
    }

    /// The hex holding the position (x, z) for a hex size of `size`, as the client rounds it
    /// (FACT, `FUN_14088a4a0`): the fractional axial coordinates, then cube rounding.
    #[must_use]
    pub fn at(x: f32, z: f32, size: [f32; 2]) -> Self {
        round(x / size[0], z / size[1])
    }

    /// The cells at distance `n` in the order the client's map and its scattered zones walk a ring
    /// (FACT, `FUN_1409051a0`): ring 0 is the hex itself; otherwise the walk starts at `(q + n, r)`
    /// and takes `n` steps along each of `(0, -1)`, `(-1, 0)`, `(-1, 1)`, `(0, 1)`, `(1, 0)` and
    /// `(1, -1)`, keeping the cell after each step, so the start comes last.
    #[must_use]
    pub fn ring(self, n: u32) -> Vec<Self> {
        const SIDES: [(i32, i32); 6] = [(0, -1), (-1, 0), (-1, 1), (0, 1), (1, 0), (1, -1)];
        if n == 0 {
            return vec![self];
        }
        let n = n as i32;
        let mut cell = Self::new(self.q + n, self.r);
        let mut out = Vec::with_capacity(6 * n as usize);
        for (dq, dr) in SIDES {
            for _ in 0..n {
                cell = Self::new(cell.q + dq, cell.r + dr);
                out.push(cell);
            }
        }
        out
    }

    /// The cells at distance `n` in the order of the client's site neighbourhood
    /// ([`Hex::within_two`]'s walk). Ring 0 is empty here.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn site_ring(self, n: u32) -> Vec<Self> {
        let n = n as i32;
        let mut cell = Self::new(self.q - n, self.r + n);
        let mut out = Vec::with_capacity(6 * n.max(0) as usize);
        for (dq, dr) in SITE_SIDES {
            for _ in 0..n {
                out.push(cell);
                cell = Self::new(cell.q + dq, cell.r + dr);
            }
        }
        out
    }

    /// The hex and the cells of its site rings 1 and 2, in the order of the client's site
    /// neighbourhood (FACT, `FUN_14088a600`): ring `n`'s walk starts at `(q - n, r + n)`, keeps
    /// the cell and then steps, `n` times along each of `(1, 0)`, `(1, -1)`, `(0, -1)`,
    /// `(-1, 0)`, `(-1, 1)` and `(0, 1)`.
    #[must_use]
    pub(crate) fn within_two(self) -> [Self; NEIGHBOURHOOD] {
        let mut out = [self; NEIGHBOURHOOD];
        let mut at = 1;
        for n in 1..=2 {
            let mut cell = Self::new(self.q - n, self.r + n);
            for (dq, dr) in SITE_SIDES {
                for _ in 0..n {
                    out[at] = cell;
                    at += 1;
                    cell = Self::new(cell.q + dq, cell.r + dr);
                }
            }
        }
        out
    }
}

/// The hexes of [`Hex::within_two`]: the hex, 6 of ring 1 and 12 of ring 2.
pub(crate) const NEIGHBOURHOOD: usize = 19;

/// The steps of a site ring's walk ([`Hex::within_two`]).
const SITE_SIDES: [(i32, i32); 6] = [(1, 0), (1, -1), (0, -1), (-1, 0), (-1, 1), (0, 1)];

/// Rounds fractional grid coordinates (a position divided by the hex size) to a hex, as
/// `FUN_14088a4a0` does: `q = (√3/3) x − z/3`, `r = (2/3) z`, `s = −q − r`, each rounded half
/// away from zero; the coordinate with the largest error is then made the sum of the other two,
/// q when its error beats both others, else r unless s's error beats r's.
fn round(x: f32, z: f32) -> Hex {
    let qf = (SQRT3 * THIRD) * x - z * THIRD;
    let rf = z * TWO_THIRDS;
    let sf = -qf - rf;
    let mut q = qf.round();
    let s = sf.round();
    let mut r = rf.round();
    let dq = (q - qf).abs();
    let ds = (s - sf).abs();
    let dr = (r - rf).abs();
    if dq > ds && dq > dr {
        q = -s - r;
    } else if ds.partial_cmp(&dr) != Some(Ordering::Greater) {
        // Kept for anything but an ordered "greater", as the exe's `JA` keeps r.
        r = -q - s;
    }
    Hex::new(q as i32, r as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [115.0, 115.0];

    #[test]
    fn every_centre_rounds_to_its_own_hex() {
        for q in -40..=40 {
            for r in -40..=40 {
                let hex = Hex::new(q, r);
                let [x, z] = hex.centre(SIZE);
                assert_eq!(Hex::at(x, z, SIZE), hex, "{hex:?}");
            }
        }
    }

    #[test]
    fn the_hexes_are_pointy_top_on_the_world_axes() {
        // Neighbours along q sit √3 sizes apart on x at the same z; along r, 1.5 sizes on z.
        let a = Hex::new(0, 0).centre(SIZE);
        let b = Hex::new(1, 0).centre(SIZE);
        let c = Hex::new(0, 1).centre(SIZE);
        assert!((b[0] - a[0] - SQRT3 * 115.0).abs() < 1e-3 && b[1] == a[1]);
        assert!((c[1] - a[1] - 172.5).abs() < 1e-3);
        assert!((c[0] - a[0] - SQRT3 * 57.5).abs() < 1e-3);
        // The top corner of a pointy-top hex is one size above its centre.
        assert_eq!(Hex::at(1.0, 114.0, SIZE), Hex::ORIGIN);
        assert_eq!(Hex::at(1.0, 116.0, SIZE), Hex::new(0, 1));
    }

    #[test]
    fn a_position_rounds_to_the_hex_of_the_nearest_centre() {
        // Hex cells are the Voronoi cells of their centres, so cube rounding must agree with the
        // nearest centre wherever the two nearest are not within a hair of each other.
        let mut checked = 0;
        for i in -300..300 {
            for j in -300..300 {
                let (x, z) = (i as f32 * 3.7 + 0.13, j as f32 * 4.1 - 0.29);
                let hex = Hex::at(x, z, SIZE);
                let mut near: Vec<(f64, Hex)> = std::iter::once(hex)
                    .chain(hex.ring(1))
                    .chain(hex.ring(2))
                    .map(|h| {
                        let [cx, cz] = h.centre(SIZE);
                        let d = (f64::from(cx) - f64::from(x)).hypot(f64::from(cz) - f64::from(z));
                        (d, h)
                    })
                    .collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                if near[1].0 - near[0].0 > 1e-3 {
                    assert_eq!(hex, near[0].1, "at ({x}, {z})");
                    checked += 1;
                }
            }
        }
        assert!(checked > 350_000);
    }

    #[test]
    fn distance_is_symmetric_and_counts_rings() {
        let a = Hex::new(3, -7);
        let b = Hex::new(-2, 4);
        assert_eq!(a.distance(b), b.distance(a));
        assert_eq!(Hex::new(4, -4).distance(Hex::ORIGIN), 4);
        assert_eq!(Hex::new(4, 4).distance(Hex::ORIGIN), 8);
        for n in 0..6 {
            for hex in Hex::ORIGIN.ring(n) {
                assert_eq!(hex.distance(Hex::ORIGIN), n as i32);
            }
        }
    }

    #[test]
    fn the_map_ring_walks_from_the_q_axis_and_ends_there() {
        assert_eq!(Hex::ORIGIN.ring(0), vec![Hex::ORIGIN]);
        let ring = Hex::ORIGIN.ring(2);
        assert_eq!(ring.len(), 12);
        assert_eq!(ring[0], Hex::new(2, -1));
        assert_eq!(ring[1], Hex::new(2, -2));
        assert_eq!(ring[2], Hex::new(1, -2));
        assert_eq!(*ring.last().unwrap(), Hex::new(2, 0));
        let mut sorted = ring.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), 12);
    }

    #[test]
    fn the_site_ring_walks_from_the_other_corner() {
        assert!(Hex::ORIGIN.site_ring(0).is_empty());
        let ring = Hex::new(5, 5).site_ring(1);
        assert_eq!(
            ring,
            vec![
                Hex::new(4, 6),
                Hex::new(5, 6),
                Hex::new(6, 5),
                Hex::new(6, 4),
                Hex::new(5, 4),
                Hex::new(4, 5),
            ]
        );
        let chained: Vec<Hex> = std::iter::once(ring[0])
            .chain(ring[0].site_ring(1))
            .chain(ring[0].site_ring(2))
            .collect();
        assert_eq!(ring[0].within_two().to_vec(), chained);
        let mut a = Hex::ORIGIN.site_ring(3);
        let mut b = Hex::ORIGIN.ring(3);
        a.sort();
        b.sort();
        assert_eq!(a, b);
    }

    #[test]
    fn keys_pack_two_signed_halves() {
        for hex in [
            Hex::new(8, 0),
            Hex::new(-9, 0),
            Hex::new(-3, 7),
            Hex::new(0, -1),
        ] {
            assert_eq!(Hex::from_key(hex.key()), hex);
        }
        assert_eq!(Hex::new(8, 0).key(), 8);
        assert_eq!(Hex::new(-9, 0).key(), 0xFFF7);
        assert_eq!(Hex::new(0, -1).key(), 0xFFFF_0000);
    }
}
