//! A player's stats and power rank (the gear plan's seam with the worlds work, docs/gear-plan.md;
//! docs/research/gear-items.md sections 7 and 8).
//!
//! The client computes a player's stats from its stats component 0x0E: a base array of
//! [`STAT_COUNT`] values and the modifiers the authority writes, applied by operation (FACT,
//! docs/research/protocol-map/alive-and-stats.md section 3.2). The power rank it shows, and the one
//! the atlas locks worlds by, is stat [`POWER_RANK`]: the sum of the power rank modifiers, one per
//! source (the class level, the equipped items, the gems, the collections, mastery), each from the
//! install's power rank table (FACT, `FUN_1408146d0`, `FUN_1408142c0`). Until gear step 7 troved
//! writes none of them, so the power rank its players' clients show is the base value of stat 25
//! that troved sends, which the host gives each player's seed
//! ([`crate::PlayerSeed::base_power_rank`]).

use crate::events::SessionId;
use crate::registry::Registry;

/// The stats of the base array, 0x0E field 0 (FACT, `FUN_1408f5c90` resizes it to 47).
pub const STAT_COUNT: usize = 47;

/// The power rank's stat (FACT, `FUN_1408146d0`).
pub const POWER_RANK: usize = 25;

impl Registry {
    /// The power rank of `session`'s player as its client computes it from what it is sent, stat
    /// [`POWER_RANK`]; `None` when it is in no world.
    ///
    /// The contract for worlds' admission, which holds from gear step 7 on as well: read it when a
    /// player joins or transfers to a world whose tier asks for a power rank, and again on
    /// [`crate::WorldEvent::PowerRankChanged`]. Until step 7 it is the player's base
    /// ([`crate::PlayerSeed::base_power_rank`], troved's base stats' stat 25) and never changes;
    /// from step 7 it is the sum of the power rank modifiers troved writes for what the player
    /// has, and the event follows each change.
    #[must_use]
    pub fn power_rank(&self, session: SessionId) -> Option<i64> {
        self.player(session).map(|player| player.base_power_rank)
    }
}
