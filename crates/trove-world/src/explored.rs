//! The world map's fog: which parts of an adventure world a player has seen (docs/worlds-plan.md
//! step W11, the map's dungeon markers).
//!
//! FACT, the client's code: `WORLD_ZONE_STATE` (0x087837A2, handler `0x1404ec560` →
//! `FUN_140527620`) fills a set the world keeps at +0x2B8: per region of 1,024 × 1,024 blocks
//! (the key masks x and z with `!0x3FF`, `FUN_140935740`) 32 bytes, a bit per cell of 64 × 64
//! blocks (`FUN_140935700` copies at most 32). A cell's bit is `(15 − dz / 64) × 16 + dx / 64` of
//! the region, `dx` and `dz` the block's offsets from the region's corner, bit `i & 7` of byte
//! `i >> 3` (`FUN_140935690`). The map draws its fog from the set (`FUN_1402a8d60`, the
//! `FogOfWarSampleEffect`), and a dungeon of `worldmapdungeon` only where its position's bit is
//! set (`FUN_14052cf50` → `FUN_1405275a0`), which is why troved's dungeons showed on the compass
//! but not on the map until troved sent the set.
//!
//! OBSERVED, the capture of 2026-10-26 (forms and counts only): the hub's entry holds the message
//! empty, once. An adventure world's entry holds every region the player has seen, each element
//! `{0: MAPDATA_COLUMN_REF {0: x, 2: z} of the region's corner, each left out when 0, 1: the 32
//! bytes}`, after `WORLD_DATA`; then, as the player goes, one message per change holding the whole
//! mask of each region that changed, most of them one cell more (148 changes in 13 minutes).
//! A cell was set when the player came within 100 to 200 blocks of its centre, most often 110
//! to 150.
//!
//! Ours: a cell is seen when the player comes within [`EXPLORE_REACH`] of its centre; what a
//! player has seen of a world is kept while the world is loaded, per account, so that it comes
//! back with the player.

use std::collections::BTreeMap;

/// A map cell's edge, in blocks (FACT, module docs).
pub const CELL: i32 = 64;

/// A region's edge, in blocks (FACT, module docs).
pub const REGION: i32 = 1024;

/// How near a cell's centre a player must come to see it, in blocks (ours, from the capture's
/// distances, module docs).
pub const EXPLORE_REACH: f32 = 144.0;

/// One region's cells: its corner's x and z, and the 256 bits of its cells (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    /// The x and z of its corner, multiples of [`REGION`].
    pub origin: [i32; 2],
    /// Its cells' bits.
    pub mask: [u8; 32],
}

/// The bit of the cell that holds the block column (`x`, `z`) in its region, and the region's
/// corner (FACT, module docs).
#[must_use]
pub fn bit_of(x: i32, z: i32) -> ([i32; 2], usize) {
    let origin = [x & !(REGION - 1), z & !(REGION - 1)];
    let (dx, dz) = (x - origin[0], z - origin[1]);
    let index = (15 - dz / CELL) * 16 + dx / CELL;
    (origin, usize::try_from(index).unwrap_or_default())
}

/// What one player has seen of one world.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Explored {
    regions: BTreeMap<[i32; 2], [u8; 32]>,
}

impl Explored {
    /// Marks the cells within [`EXPLORE_REACH`] of `at` as seen; returns each region that changed,
    /// whole.
    pub fn reveal(&mut self, at: [f32; 3]) -> Vec<Region> {
        #[allow(clippy::cast_possible_truncation)]
        let (px, pz) = (at[0].floor() as i32, at[2].floor() as i32);
        let reach = EXPLORE_REACH;
        #[allow(clippy::cast_possible_truncation)]
        let cells = (reach as i32) / CELL + 1;
        let (cx, cz) = (px.div_euclid(CELL), pz.div_euclid(CELL));
        let mut changed: Vec<[i32; 2]> = Vec::new();
        for gx in cx - cells..=cx + cells {
            for gz in cz - cells..=cz + cells {
                let (x, z) = (gx * CELL, gz * CELL);
                #[allow(clippy::cast_precision_loss)]
                let (mx, mz) = (x as f32 + 32.0, z as f32 + 32.0);
                if (mx - at[0]).hypot(mz - at[2]) > reach {
                    continue;
                }
                let (origin, index) = bit_of(x, z);
                let mask = self.regions.entry(origin).or_insert([0; 32]);
                let bit = 1u8 << (index & 7);
                if mask[index >> 3] & bit == 0 {
                    mask[index >> 3] |= bit;
                    if !changed.contains(&origin) {
                        changed.push(origin);
                    }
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
    fn a_cell_s_bit_is_the_client_s() {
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
    fn a_player_sees_the_cells_around_it_once() {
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
        // Two discs of about π × (144 / 64)² cells each.
        assert!((25..=40).contains(&total), "{total}");
    }
}
