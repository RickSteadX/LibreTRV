//! Every refusal of the Geode caves, in both crates (plan §1.2): one type, so that
//! data/telemetry.yaml classes each variant under `refusal::Refusal`. What the client is shown of
//! one is its owner's (G1 the doors, G8a the loadout, G9a the stations, G9b the timers); none of
//! them names a player.

/// Why a geode request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum Refusal {
    /// A cave's call from a player in another world (G1, G2a).
    #[error("the player is in no cave")]
    NotInCave,
    /// A cave world that takes nobody more (G1).
    #[error("the cave is full")]
    CaveFull,
    /// Too many caves made too soon (G1).
    #[error("too many caves made too soon")]
    CaveThrottled,
    /// A join or an invite into a cave from outside its portal (G1).
    #[error("a cave is entered by its portal alone")]
    CaveInvite,
    /// A cave asked for while trvd has no archive to make one of (G1, G3).
    #[error("no dungeon archive to make a cave of")]
    NoArchive,
    /// A suit slot whose module is fixed (G8a).
    #[error("the slot's module is fixed")]
    SlotFixed,
    /// A suit slot not unlocked yet (G8a).
    #[error("the slot is locked")]
    SlotLocked,
    /// An item that is no module (G8a).
    #[error("the item is no module")]
    NotModule,
    /// A module upgrade other than the next level (G9a).
    #[error("the upgrade is not the next")]
    UpgradeNotNext,
    /// A module upgrade the bag cannot pay (G9a).
    #[error("the upgrade costs more than the bag holds")]
    UpgradeCost,
    /// A timed-loot slot that holds something already (G9b).
    #[error("the timer slot is taken")]
    TimerSlotBusy,
    /// A timed-loot slot whose time has not run out (G9b).
    #[error("the timer is not done")]
    TimerNotReady,
    /// An item that unlocks no slot (G8a, G9b).
    #[error("the item unlocks no slot")]
    NotUnlocker,
    /// An influence the bag holds too little for (G9b).
    #[error("no influencer for the slot")]
    NoInfluencer,
    /// An item that shortens no timer of the slot (G9b).
    #[error("the item shortens no timer of the slot")]
    NotReducible,
}
