//! Jittered lattices of stamps (design wg2 3.9): one stamp at most per square cell of `cell`
//! blocks, its point the cell's centre moved by a draw. Ramps, mesas, bowls, islands, pillars and
//! plots each take one; a stamp decision that reads zones, the layout or footprints is made once
//! per cell and kept (`GroundCtx::stamp`), so a column reads arithmetic only.

use crate::worldgen::mix;

/// A lattice of `cell`-block squares, aligned on the world's origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Lattice {
    /// The side of its squares, in blocks.
    pub(crate) cell: i32,
    /// How far a stamp's point strays from its square's centre: 0 none, 1 anywhere in the square.
    pub(crate) jitter: f64,
    /// Its draws' salt: a seed of its shape's, mixed with the lattice's own constant.
    pub(crate) salt: u64,
}

impl Lattice {
    /// The square holding the block column `(x, z)`.
    #[cfg(test)]
    pub(crate) fn cell_of(&self, x: i32, z: i32) -> [i32; 2] {
        [x.div_euclid(self.cell), z.div_euclid(self.cell)]
    }

    /// The squares that come within `reach` blocks of the block column `(x, z)`: those whose
    /// stamps, a radius of `reach` at most, may cover it.
    pub(crate) fn cells_near(&self, x: i32, z: i32, reach: i32) -> impl Iterator<Item = [i32; 2]> {
        let cell = self.cell;
        let (i0, i1) = ((x - reach).div_euclid(cell), (x + reach).div_euclid(cell));
        let (j0, j1) = ((z - reach).div_euclid(cell), (z + reach).div_euclid(cell));
        (i0..=i1).flat_map(move |i| (j0..=j1).map(move |j| [i, j]))
    }

    /// The `k`th draw of the square `[i, j]`, in 0 to 1 (the top 53 bits of a `mix`, exact in an
    /// `f64`). Draws 0 and 1 place its point ([`Lattice::point`]); a shape takes 2 and up.
    pub(crate) fn draw(&self, [i, j]: [i32; 2], k: u64) -> f64 {
        // The two's complement bits of the square's indices.
        let word = mix(self.salt ^ mix(k ^ mix(i as u64 ^ mix(j as u64))));
        (word >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The point of the square `[i, j]`'s stamp, in blocks.
    pub(crate) fn point(&self, at: [i32; 2]) -> [f64; 2] {
        let side = f64::from(self.cell);
        let along = |n: i32, draw: f64| (f64::from(n) + 0.5 + self.jitter * (draw - 0.5)) * side;
        [
            along(at[0], self.draw(at, 0)),
            along(at[1], self.draw(at, 1)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_point_stays_in_its_square_and_the_squares_near_reach_it() {
        let lattice = Lattice {
            cell: 128,
            jitter: 1.0,
            salt: 0xA11_7ACE,
        };
        for (x, z) in [(0, 0), (-1, -1), (300, -900), (-12_345, 6_789)] {
            let at = lattice.cell_of(x, z);
            let [px, pz] = lattice.point(at);
            let low = at.map(|n| f64::from(n * 128));
            assert!((low[0]..low[0] + 128.0).contains(&px), "{at:?} {px}");
            assert!((low[1]..low[1] + 128.0).contains(&pz), "{at:?} {pz}");
            assert_eq!(lattice.point(at), [px, pz], "the same every read");
            // Every square with a point within 20 blocks of the column is among those near.
            let near: Vec<[i32; 2]> = lattice.cells_near(x, z, 20).collect();
            for dx in -20..=20 {
                for dz in -20..=20 {
                    assert!(near.contains(&lattice.cell_of(x + dx, z + dz)));
                }
            }
            assert!(near.len() <= 4, "{near:?}");
        }
    }
}
