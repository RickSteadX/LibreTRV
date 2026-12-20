//! The world map's fog: which parts of an adventure world a player has seen, and so which
//! dungeon markers the map draws.

use std::collections::BTreeMap;

/// A map cell's edge, in blocks.
pub(crate) const CELL: i32 = 64;

/// A region's edge, in blocks.
pub const REGION: i32 = 1024;

/// How near a cell's centre a player must come to see it, in blocks (from the capture's
/// distances).
pub const EXPLORE_REACH: f32 = 144.0;

/// [`EXPLORE_REACH`] in an adventure2 world (from the Drowned World's
/// later zone states).
pub const ADVENTURE2_REACH: f32 = 160.0;

/// An adventure2 world's first reveal: the cells whose offset from the player's cell has
/// dx^2 + dz^2 at most this ([`Explored::reveal_disc`]).
pub const ENTRY_DISC: i32 = 5;

/// The cell of the point `at`, in cells.
fn cell_of(at: [f32; 3]) -> (i32, i32) {
    let (px, pz) = (at[0].floor() as i32, at[2].floor() as i32);
    (px.div_euclid(CELL), pz.div_euclid(CELL))
}

/// Whether the block column `(x, z)` lies in the cells an adventure2 world's first reveal at `at`
/// shows ([`Explored::reveal_disc`]): the world map's records its entry lists. The official
/// entry's 0x264 holds only the records inside the explored cells.
#[must_use]
pub fn in_entry_disc(at: [f32; 3], x: i32, z: i32) -> bool {
    let (cx, cz) = cell_of(at);
    let (dx, dz) = (x.div_euclid(CELL) - cx, z.div_euclid(CELL) - cz);
    dx * dx + dz * dz <= ENTRY_DISC
}

/// One region's cells: its corner's x and z, and the 256 bits of its cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    /// The x and z of its corner, multiples of [`REGION`].
    pub origin: [i32; 2],
    /// Its cells' bits.
    pub mask: [u8; 32],
}

/// The bit of the cell that holds the block column (`x`, `z`) in its region, and the region's
/// corner.
#[must_use]
pub(crate) fn bit_of(x: i32, z: i32) -> ([i32; 2], usize) {
    let origin = [x & !(REGION - 1), z & !(REGION - 1)];
    let (dx, dz) = (x - origin[0], z - origin[1]);
    let index = (15 - dz / CELL) * 16 + dx / CELL;
    (origin, usize::try_from(index).unwrap_or_default())
}

/// What the players of one world have seen of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Explored {
    regions: BTreeMap<[i32; 2], [u8; 32]>,
}

impl Explored {
    /// Marks the cells within [`EXPLORE_REACH`] of `at` as seen; returns each region that changed,
    /// whole.
    pub fn reveal(&mut self, at: [f32; 3]) -> Vec<Region> {
        self.reveal_within(at, EXPLORE_REACH)
    }

    /// [`Explored::reveal`] with the reach `reach` ([`ADVENTURE2_REACH`] in an adventure2 world).
    pub fn reveal_within(&mut self, at: [f32; 3], reach: f32) -> Vec<Region> {
        let (cx, cz) = cell_of(at);
        let cells = (reach as i32) / CELL + 1;
        let near = (cx - cells..=cx + cells)
            .flat_map(|gx| (cz - cells..=cz + cells).map(move |gz| [gx, gz]))
            .filter(|&[gx, gz]| {
                let centre = |g: i32| (g * CELL) as f32 + 32.0;
                (centre(gx) - at[0]).hypot(centre(gz) - at[2]) <= reach
            });
        self.mark(near.collect())
    }

    /// An adventure2 world's first reveal at `at`: the cells within [`ENTRY_DISC`] of `at`'s cell,
    /// counted in cells (21 cells).
    pub fn reveal_disc(&mut self, at: [f32; 3]) -> Vec<Region> {
        let (cx, cz) = cell_of(at);
        let k = ENTRY_DISC.isqrt();
        let disc = (-k..=k)
            .flat_map(|dx| (-k..=k).map(move |dz| [dx, dz]))
            .filter(|&[dx, dz]| dx * dx + dz * dz <= ENTRY_DISC)
            .map(|[dx, dz]| [cx + dx, cz + dz]);
        self.mark(disc.collect())
    }

    /// Marks `cells` (cell coordinates) as seen; returns each region that changed, whole.
    fn mark(&mut self, cells: Vec<[i32; 2]>) -> Vec<Region> {
        let mut changed: Vec<[i32; 2]> = Vec::new();
        for [gx, gz] in cells {
            let (origin, index) = bit_of(gx * CELL, gz * CELL);
            let mask = self.regions.entry(origin).or_insert([0; 32]);
            let bit = 1u8 << (index & 7);
            if mask[index >> 3] & bit == 0 {
                mask[index >> 3] |= bit;
                if !changed.contains(&origin) {
                    changed.push(origin);
                }
            }
        }
        changed.sort_unstable();
        changed
            .into_iter()
            .map(|origin| Region {
                origin,
                mask: self.regions[&origin],
            })
            .collect()
    }

    /// Every region with a cell seen, in order.
    #[must_use]
    pub fn regions(&self) -> Vec<Region> {
        self.regions
            .iter()
            .map(|(&origin, &mask)| Region { origin, mask })
            .collect()
    }

    /// Whether the cell holding the block column (`x`, `z`) was seen.
    #[must_use]
    pub fn has(&self, x: i32, z: i32) -> bool {
        let (origin, index) = bit_of(x, z);
        self.regions
            .get(&origin)
            .is_some_and(|mask| mask[index >> 3] & (1 << (index & 7)) != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_bit_matches_client() {
        // The region's corner masks with !0x3FF; rows run from the far z edge (FUN_140935690).
        assert_eq!(bit_of(0, 0), ([0, 0], 240));
        assert_eq!(bit_of(63, 63), ([0, 0], 240));
        assert_eq!(bit_of(64, 0), ([0, 0], 241));
        assert_eq!(bit_of(0, 1023), ([0, 0], 0));
        assert_eq!(bit_of(1023, 960), ([0, 0], 15));
        assert_eq!(bit_of(-1, -1), ([-1024, -1024], 15));
        assert_eq!(bit_of(1100, -1024), ([1024, -1024], 241));
    }

    #[test]
    fn player_sees_nearby_cells_once() {
        let mut seen = Explored::default();
        let first = seen.reveal([32.0, 80.0, 32.0]);
        assert_eq!(
            first.len(),
            4,
            "the cells around the origin lie in four regions"
        );
        assert!(seen.has(0, 0) && seen.has(64 + 63, 0) && seen.has(-64, -64));
        assert!(!seen.has(200, 0), "farther than the reach");
        // The same place again changes nothing; a step into new ground changes one region.
        assert!(seen.reveal([32.0, 80.0, 32.0]).is_empty());
        let next = seen.reveal([500.0, 80.0, 500.0]);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].origin, [0, 0]);
        assert!(seen.has(500, 500));
        let total: u32 = seen
            .regions()
            .iter()
            .flat_map(|region| region.mask)
            .map(u8::count_ones)
            .sum();
        // Two discs of about π * (144 / 64)^2 cells each.
        assert!((25..=40).contains(&total), "{total}");
    }

    /// The Drowned World's first reveals: 21 cells each, in four regions at one captured arrival
    /// and two at another.
    #[test]
    fn entry_reveals_arrival_disc() {
        for (x, regions) in [(-1087.5, 4), (-1215.5, 2)] {
            let mut seen = Explored::default();
            let first = seen.reveal_disc([x, 128.5, -63.5]);
            let count: u32 = (first.iter().flat_map(|region| region.mask))
                .map(u8::count_ones)
                .sum();
            assert_eq!((count, first.len()), (21, regions), "{x}");
        }
    }
}
