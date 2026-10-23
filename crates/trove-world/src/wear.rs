//! The wear of damaged blocks, per world (docs/refactor.md step 5.2 moved it here from troved),
//! and the hits of the block tool that cause it (step 5.4).
//!
//! The registry decides every hit of the block tool as the client does (FACT,
//! docs/research/protocol-map/mining.md sections 1 and 2; [`crate::Registry::hit_blocks`]): it
//! takes no hit the client's gates refuse (a block harder than the tool's power, a cell with wire
//! bit 30, a column another entity owns, in the variant the world's protection switch puts in
//! force), a hit does at most what the block has left of the maximum health of its kind
//! ([`crate::block_kinds::max_health`]), and a block whose wear reaches that maximum is worn out
//! and goes, as the authority's own tally makes it go (section 1.5). A placed object wears the same
//! way against [`OBJECT_MAX_HEALTH`], for its owner or an admin
//! ([`crate::Registry::hit_objects`]). A block the client confirms broken
//! goes with one last hit of the rest of its health ([`crate::Registry::break_block`]). The host
//! names the tool ([`BlockTool`]: troved's has the power its prefab holds and does the amount the
//! client works out from the hitter's stat 14) and turns the events into messages
//! ([`crate::WorldEvent::BlockDamaged`]).
//!
//! A block placed or taken away, or a placed object's cell, ends its wear without a regrowth
//! ([`crate::Registry::forget_wear`]). [`REGROW_AFTER`] after its last hit, a block that still
//! stands regrows ([`crate::Registry::tick`], [`crate::WorldEvent::BlockRegrown`]): OBSERVED delay,
//! docs/research/s1-gameplay-messages.md section 6.2, where the official server sometimes split the
//! regrowth in steps. Wear is kept in memory with its instance, at most [`MAX_WORN_BLOCKS`] blocks
//! per world.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::geom::BlockPos;

/// A damaged block regrows this long after its last hit (OBSERVED about 5 s).
pub const REGROW_AFTER: Duration = Duration::from_secs(5);

/// Most damaged blocks one world keeps; a hit on another block beyond them does its damage but is
/// not kept, so that block does not regrow (ours).
pub const MAX_WORN_BLOCKS: usize = 256;

/// A placed object's health against the block tool, until capture D5 shows the official pick-up
/// (docs/research/s9-map-columns.md section 14); ours, the older single maximum of every block.
pub const OBJECT_MAX_HEALTH: u32 = 200;

/// The block tool of a hit, as the host knows it ([`crate::Registry::hit_blocks`],
/// [`crate::Registry::hit_objects`], [`crate::Registry::break_block`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockTool {
    /// The tool's power: a block whose kind is harder takes no damage (FACT, mining.md section
    /// 2.2; troved: 300, OBSERVED in the tool's prefab).
    pub power: u32,
    /// What one hit does (troved: the client's amount from the hitter's stat 14, mining.md section
    /// 1.1, 100 at troved's base stats). A hit of 0 does nothing.
    pub damage: u32,
}

/// One damaged block.
#[derive(Debug, Clone, Copy)]
struct Wear {
    damage: u32,
    last_hit: Instant,
}

/// The damaged blocks of one world (module docs).
#[derive(Debug, Default)]
pub(crate) struct BlockWear {
    blocks: HashMap<BlockPos, Wear>,
}

impl BlockWear {
    /// A hit of `damage` at `now` on the block at `pos`, whose maximum health is `max`: the damage
    /// it does, at most what the block has left (0 when it is worn out already, or `damage` is 0,
    /// and then nothing is kept).
    pub(crate) fn hit(&mut self, pos: BlockPos, max: u32, damage: u32, now: Instant) -> u32 {
        if damage == 0 {
            return 0;
        }
        let full = self.blocks.len() >= MAX_WORN_BLOCKS;
        let wear = match self.blocks.get_mut(&pos) {
            Some(wear) => wear,
            None if full => return damage.min(max),
            None => self.blocks.entry(pos).or_insert(Wear {
                damage: 0,
                last_hit: now,
            }),
        };
        let amount = damage.min(max.saturating_sub(wear.damage));
        wear.damage += amount;
        wear.last_hit = now;
        amount
    }

    /// The damage the block at `pos` has taken (0 when it is not worn, or the hit on it was not
    /// kept).
    pub(crate) fn damage(&self, pos: BlockPos) -> u32 {
        self.blocks.get(&pos).map_or(0, |wear| wear.damage)
    }

    /// The block at `pos` was placed or taken away: its wear ends without a regrowth.
    pub(crate) fn forget(&mut self, pos: BlockPos) {
        self.blocks.remove(&pos);
    }

    /// The blocks whose last hit was [`REGROW_AFTER`] before `now`, with the damage they regrow,
    /// in position order; they are forgotten.
    pub(crate) fn regrown(&mut self, now: Instant) -> Vec<(BlockPos, u32)> {
        let mut due: Vec<(BlockPos, u32)> = self
            .blocks
            .iter()
            .filter(|(_, wear)| now.saturating_duration_since(wear.last_hit) >= REGROW_AFTER)
            .map(|(pos, wear)| (*pos, wear.damage))
            .collect();
        due.sort_unstable();
        for (pos, _) in &due {
            self.blocks.remove(pos);
        }
        due.retain(|(_, damage)| *damage > 0);
        due
    }

    /// Whether no block is worn.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worn_blocks_regrow_after_their_last_hit() {
        let start = Instant::now();
        let mut wear = BlockWear::default();
        let pos = BlockPos::new(1, 2, 3);
        // Dirt: 150 (mining.md section 2.1), 60 a hit.
        let (max, hit) = (150, 60);
        assert_eq!(wear.hit(pos, max, hit, start), hit);
        let later = start + Duration::from_secs(3);
        assert_eq!(wear.hit(pos, max, hit, later), hit);
        // Worn out: the last hit does what is left, then nothing.
        assert_eq!(wear.hit(pos, max, hit, later), max - 2 * hit);
        assert_eq!(wear.damage(pos), max);
        assert_eq!(wear.hit(pos, max, hit, later), 0);
        // Five seconds after the first hit is not five after the last.
        assert!(wear.regrown(start + REGROW_AFTER).is_empty());
        assert_eq!(wear.regrown(later + REGROW_AFTER), [(pos, max)]);
        assert!(wear.is_empty());
        // A hit of nothing keeps nothing.
        assert_eq!(wear.hit(pos, max, 0, start), 0);
        assert!(wear.is_empty());
        // A destroyed or replaced block does not regrow.
        wear.hit(pos, max, hit, start);
        wear.forget(pos);
        assert!(wear.regrown(start + REGROW_AFTER).is_empty());
        // Bounded: hits beyond the kept blocks do damage but are not kept.
        for i in 0..MAX_WORN_BLOCKS as i32 + 10 {
            assert_eq!(wear.hit(BlockPos::new(i, 0, 0), max, hit, start), hit);
        }
        assert_eq!(wear.regrown(start + REGROW_AFTER).len(), MAX_WORN_BLOCKS);
        // A grass block of 50 takes a hit of 100 as 50.
        let mut wear = BlockWear::default();
        assert_eq!(wear.hit(pos, 50, 100, start), 50);
        assert_eq!(wear.damage(pos), 50);
    }

    #[test]
    fn regrowths_come_in_position_order() {
        let start = Instant::now();
        let mut wear = BlockWear::default();
        let blocks = [
            BlockPos::new(5, 1, 0),
            BlockPos::new(-3, 9, 2),
            BlockPos::new(5, 0, 7),
        ];
        for pos in blocks {
            wear.hit(pos, 600, 100, start);
        }
        let due: Vec<BlockPos> = wear
            .regrown(start + REGROW_AFTER)
            .into_iter()
            .map(|(pos, _)| pos)
            .collect();
        assert_eq!(
            due,
            [
                BlockPos::new(-3, 9, 2),
                BlockPos::new(5, 0, 7),
                BlockPos::new(5, 1, 0)
            ]
        );
    }
}
