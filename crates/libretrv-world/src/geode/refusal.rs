//! Lists every refusal of the Geode caves, in both crates: one type, so that data/telemetry.yaml
//! classes each variant under `refusal::Refusal`.

/// Why a geode request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum Refusal {
    /// A cave's call from a player in another world.
    #[error("the player is in no cave")]
    NotInCave,
    /// A cave world that takes nobody more.
    #[error("the cave is full")]
    CaveFull,
    /// Too many caves made too soon.
    #[error("too many caves made too soon")]
    CaveThrottled,
    /// A join or an invite into a cave from outside its portal.
    #[error("a cave is entered by its portal alone")]
    CaveInvite,
    /// A cave asked for while trvd has no archive to make one of.
    #[error("no dungeon archive to make a cave of")]
    NoArchive,
    /// A suit slot whose module is fixed.
    #[error("the slot's module is fixed")]
    SlotFixed,
    /// A suit slot not unlocked yet.
    #[error("the slot is locked")]
    SlotLocked,
    /// An item that is no module.
    #[error("the item is no module")]
    NotModule,
    /// A module upgrade other than the next level.
    #[error("the upgrade is not the next")]
    UpgradeNotNext,
    /// A module upgrade the bag cannot pay.
    #[error("the upgrade costs more than the bag holds")]
    UpgradeCost,
    /// A timed-loot slot that holds something already.
    #[error("the timer slot is taken")]
    TimerSlotBusy,
    /// A timed-loot slot whose time has not run out.
    #[error("the timer is not done")]
    TimerNotReady,
    /// An item that unlocks no slot.
    #[error("the item unlocks no slot")]
    NotUnlocker,
    /// An influence the bag holds too little for.
    #[error("no influencer for the slot")]
    NoInfluencer,
    /// An item that shortens no timer of the slot.
    #[error("the item shortens no timer of the slot")]
    NotReducible,
}
