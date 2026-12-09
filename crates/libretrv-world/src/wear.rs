//! The wear of damaged blocks, per world,
//! and the hits of the block tool that cause it.
//!
//! The registry decides every hit of the block tool as the client does (FACT,
//! docs/research/protocol-map/mining.md sections 1 and 2; [`crate::Registry::hit_blocks`]): it
//! takes no hit the client's gates refuse, does at most what the block has left of its kind's
//! maximum ([`crate::block_kinds::max_health`], scaled by a delve's block tier as the client
//! scales it, `crate::delves::ground`), and a block worn out goes; a placed object wears
//! against `wear.object_max_health` ([`crate::Registry::hit_objects`]). A block still standing
//! heals in steps ([`crate::WorldEvent::BlockRegrown`]): the first `wear.regrow_after_ms` after
//! its last hit, then one every `regrow_after_ms`, each `min(damage left, max × regrow_share)`
//! (OBSERVED, the Radiant Ruins capture: 1,269 of 1,269 heals, a fifth of the kind's maximum
//! every 5.0 s; docs/research/s1-gameplay-messages.md section 6.2 for the delay). A hit in between
//! starts the wait again. Wear is kept in memory, at most `wear.max_worn_blocks` blocks per world.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::events::{EntityId, WorldEvent};
use crate::geom::BlockPos;

/// The block tool of a hit, as the host knows it ([`crate::Registry::hit_blocks`],
/// [`crate::Registry::hit_objects`], [`crate::Registry::break_block`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockTool {
    /// The tool's power: a block whose kind is harder takes no damage (FACT, mining.md section
    /// 2.2; trvd: 300, OBSERVED in the tool's prefab).
    pub power: u32,
    /// What one hit does (trvd: the client's amount from the hitter's stat 14, mining.md section
    /// 1.1, 100 at trvd's base stats). A hit of 0 does nothing.
    pub damage: u32,
    /// The hit's damage type (`DamageParameters` f11), which a plot's policy reads
    /// ([`crate::EditCause::Damage`]; trvd: the block tool's 3, FACT, mining.md).
    pub damage_type: i64,
}

/// One damaged block.
#[derive(Debug, Clone, Copy)]
struct Wear {
    damage: u32,
    /// Its kind's maximum health, which sizes its heals.
    max: u32,
    /// Its last hit or heal.
    last: Instant,
}

/// The damaged blocks of one world (module docs).
#[derive(Debug)]
pub(crate) struct BlockWear {
    blocks: HashMap<BlockPos, Wear>,
    /// The most blocks it keeps (tuning.yaml's `wear.max_worn_blocks`): a hit on another block
    /// beyond them does its damage but is not kept, so that block does not regrow; one that wears
    /// the block out is kept for its break to find.
    max_blocks: usize,
}

impl BlockWear {
    /// No damaged block, keeping at most `max_blocks`.
    pub(crate) fn new(max_blocks: usize) -> Self {
        Self {
            blocks: HashMap::new(),
            max_blocks,
        }
    }

    /// A hit of `damage` at `now` on the block at `pos`, whose maximum health is `max`: the damage
    /// it does, at most what the block has left (0 when it is worn out already, or `damage` is 0,
    /// and then nothing is kept).
    pub(crate) fn hit(&mut self, pos: BlockPos, max: u32, damage: u32, now: Instant) -> u32 {
        if damage == 0 {
            return 0;
        }
        let full = self.blocks.len() >= self.max_blocks;
        let wear = match self.blocks.get_mut(&pos) {
            Some(wear) => wear,
            // Past the cap, a hit that wears the block out is kept for its break to find.
            None if full && damage < max => return damage,
            None => self.blocks.entry(pos).or_insert(Wear {
                damage: 0,
                max,
                last: now,
            }),
        };
        let amount = damage.min(max.saturating_sub(wear.damage));
        wear.damage += amount;
        wear.max = max;
        wear.last = now;
        amount
    }

    /// A hit of `tool` by `hitter` at `now` on the block at `pos` of maximum health `max`, the
    /// block tool's or a projectile's: what every player is told, and whether it
    /// wore the block out; `None` for a hit of 0, which the client takes as the end of the block's
    /// crack. Neither meets a placed object's cell: objects stand in air, and no edit fills one.
    pub(crate) fn strike(
        &mut self,
        pos: BlockPos,
        max: u32,
        tool: BlockTool,
        hitter: EntityId,
        now: Instant,
    ) -> Option<(WorldEvent, bool)> {
        let amount = self.hit(pos, max, tool.damage, now);
        let damaged = WorldEvent::BlockDamaged {
            pos,
            amount,
            power: tool.power,
            hitter,
        };
        (amount > 0).then(|| (damaged, self.damage(pos) >= max))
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

    /// The heals due at `now` (module docs): each block whose last hit or heal was `after` before
    /// `now` heals `share` of its maximum, at least 1 and at most its damage left, in position
    /// order; a block healed whole is forgotten.
    pub(crate) fn regrown(
        &mut self,
        now: Instant,
        after: Duration,
        share: f64,
    ) -> Vec<(BlockPos, u32)> {
        let mut due: Vec<(BlockPos, u32)> = Vec::new();
        for (pos, wear) in &mut self.blocks {
            if now.saturating_duration_since(wear.last) < after {
                continue;
            }
            let step = (f64::from(wear.max) * share).round().max(1.0) as u32;
            let heal = step.min(wear.damage);
            wear.damage -= heal;
            wear.last = now;
            if heal > 0 {
                due.push((*pos, heal));
            }
        }
        self.blocks.retain(|_, wear| wear.damage > 0);
        due.sort_unstable();
        due
    }

    /// Whether no block is worn.
    pub(crate) fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The most blocks a test's wear keeps (made up).
    const KEPT: usize = 8;

    fn regrow() -> Duration {
        crate::data::Data::builtin().tuning().wear.regrow_after
    }

    fn share() -> f64 {
        crate::data::Data::builtin().tuning().wear.regrow_share
    }

    #[test]
    fn worn_blocks_heal_in_fifths_from_their_last_hit() {
        let start = Instant::now();
        let mut wear = BlockWear::new(KEPT);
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
        // Five seconds after the first hit is not five after the last; then a fifth of the
        // maximum every five seconds, 30 of dirt's 150, until it is whole.
        assert!(wear.regrown(start + regrow(), regrow(), share()).is_empty());
        let mut at = later;
        for left in [120, 90, 60, 30, 0] {
            at += regrow();
            assert!(
                wear.regrown(at - Duration::from_millis(1), regrow(), share())
                    .is_empty()
            );
            assert_eq!(wear.regrown(at, regrow(), share()), [(pos, 30)]);
            assert_eq!(wear.damage(pos), left);
        }
        assert!(wear.is_empty());
        // A hit between two heals starts the wait again; the last heal is what is left.
        wear.hit(pos, max, 40, start);
        assert_eq!(
            wear.regrown(start + regrow(), regrow(), share()),
            [(pos, 30)]
        );
        wear.hit(pos, max, 5, start + regrow() * 2);
        assert!(
            wear.regrown(start + regrow() * 2, regrow(), share())
                .is_empty()
        );
        assert_eq!(
            wear.regrown(start + regrow() * 3, regrow(), share()),
            [(pos, 15)]
        );
        assert!(wear.is_empty());
        // A hit of nothing keeps nothing.
        assert_eq!(wear.hit(pos, max, 0, start), 0);
        assert!(wear.is_empty());
        // A destroyed or replaced block does not regrow.
        wear.hit(pos, max, hit, start);
        wear.forget(pos);
        assert!(wear.regrown(start + regrow(), regrow(), share()).is_empty());
        // Bounded: hits beyond the kept blocks do damage but are not kept.
        for i in 0..KEPT as i32 + 10 {
            assert_eq!(wear.hit(BlockPos::new(i, 0, 0), max, hit, start), hit);
        }
        assert_eq!(
            wear.regrown(start + regrow(), regrow(), share()).len(),
            KEPT
        );
        // A grass block of 50 takes a hit of 100 as 50.
        let mut wear = BlockWear::new(KEPT);
        assert_eq!(wear.hit(pos, 50, 100, start), 50);
        assert_eq!(wear.damage(pos), 50);
    }

    #[test]
    fn regrowths_come_in_position_order() {
        let start = Instant::now();
        let mut wear = BlockWear::new(KEPT);
        let blocks = [
            BlockPos::new(5, 1, 0),
            BlockPos::new(-3, 9, 2),
            BlockPos::new(5, 0, 7),
        ];
        for pos in blocks {
            wear.hit(pos, 600, 100, start);
        }
        let due: Vec<BlockPos> = wear
            .regrown(start + regrow(), regrow(), share())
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
