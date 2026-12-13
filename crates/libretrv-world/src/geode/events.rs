//! What happens in a cave that others count (plan §1.2): the outbox of [`super::Cave`]
//! (`Cave::tell`, `Cave::take_events`), each event with its player, read by the guild, the
//! threads and the metrics (G12) alone.

use crate::events::SessionId;

/// One thing that happened to a player in a cave; each variant's doc names its fields.
#[derive(Debug, Clone, PartialEq)]
#[allow(missing_docs)]
pub enum CaveEvent {
    /// The player entered cave `letter`, `fresh` when the cave was made for it (G1).
    Entered { letter: char, fresh: bool },
    /// The player reached tier `tier` (G2b).
    TierReached { tier: u8 },
    /// The player gathered `count` of `item` from `source`, a block's or an object's key (G5).
    Gathered {
        item: String,
        count: u32,
        source: String,
    },
    /// A critter of `species` died by `cause`, `by`'s doing (G7b).
    CritterDied {
        species: String,
        cause: CareCause,
        by: SessionId,
    },
    /// A cache spawned for the player (G5).
    CacheSpawned,
    /// The player found the egg `prefab` (G7b).
    EggFound { prefab: String },
    /// The player used the tool `prefab` (G10a, G10b).
    ToolUsed { prefab: String },
    /// The player died of `cause`, its owner's key (`gas`, `fall`, `hit`, ...) (G2a).
    Died { cause: String },
    /// The player left the cave by `exit` (G1).
    Left { exit: CaveExit },
    /// The player upgraded `module` to `level` (G9a).
    ModuleUpgraded { module: String, level: u32 },
    /// The player trained companion `key` to `level` (G9a).
    CompanionTrained { key: String, level: u32 },
    /// The player's reliquary filled (G9b).
    ReliquaryFull,
}

/// How a critter's care ended (G7b).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CareCause {
    /// Tended to its end.
    Tend,
    /// Opened for its treasure.
    Treasure,
}

/// How a player left a cave (G1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaveExit {
    /// Its recall.
    Recall,
    /// Its death (G2a's death frames).
    Death,
    /// A portal or a world change it asked for.
    Portal,
    /// Its connection ended.
    Disconnect,
}

/// Tells `event` of `session`'s player to the outbox of cave `world`, as its owner would: the
/// guild's tests' door (G12); `false` outside a cave.
pub fn tell_in(
    registry: &mut crate::Registry,
    world: libretrv_store::WorldId,
    (session, event): (SessionId, CaveEvent),
) -> bool {
    let cave = registry.instance_mut(world).and_then(|i| i.geode.as_mut());
    cave.map(|cave| cave.tell(session, event)).is_some()
}
