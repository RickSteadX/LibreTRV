//! Records what happens in a cave that others count: the outbox of [`super::Cave`]
//! (`Cave::tell`, `Cave::take_events`), each event with its player, read by the guild, the
//! threads and the metrics alone.

use crate::events::SessionId;

/// One thing that happened to a player in a cave; each variant's doc names its fields.
#[derive(Debug, Clone, PartialEq)]
pub enum CaveEvent {
    /// The player entered cave `letter`, `fresh` when the cave was made for it.
    Entered { letter: char, fresh: bool },
    /// The player reached tier `tier`.
    TierReached { tier: u8 },
    /// The player gathered `count` of `item` from `source`, a block's or an object's key.
    Gathered {
        item: String,
        count: u32,
        source: String,
    },
    /// A critter of `species` died by `cause`, `by`'s doing.
    CritterDied {
        species: String,
        cause: CareCause,
        by: SessionId,
    },
    /// A cache spawned for the player.
    CacheSpawned,
    /// The player found the egg `prefab`.
    EggFound { prefab: String },
    /// The player used the tool `prefab`.
    ToolUsed { prefab: String },
    /// The player died of `cause`, the killing module's key (`gas`, `fall`, `hit`, ...).
    Died { cause: String },
    /// The player left the cave by `exit`.
    Left { exit: CaveExit },
    /// The player upgraded `module` to `level`.
    ModuleUpgraded { module: String, level: u32 },
    /// The player trained companion `key` to `level`.
    CompanionTrained { key: String, level: u32 },
    /// The player's reliquary filled.
    ReliquaryFull,
}

/// How a critter's care ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CareCause {
    /// Tended to its end.
    Tend,
    /// Opened for its treasure.
    Treasure,
}

/// How a player left a cave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaveExit {
    Recall,
    /// Its death (the explorer's death frames).
    Death,
    /// A portal or a world change it asked for.
    Portal,
    /// Its connection ended.
    Disconnect,
}

/// Puts `event` of `session`'s player in the outbox of cave `world`, as its module would: the
/// guild's tests' door; `false` outside a cave.
pub fn tell_in(
    registry: &mut crate::Registry,
    world: libretrv_store::WorldId,
    (session, event): (SessionId, CaveEvent),
) -> bool {
    let cave = registry.instance_mut(world).and_then(|i| i.geode.as_mut());
    cave.map(|cave| cave.tell(session, event)).is_some()
}
