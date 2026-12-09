//! Every refusal of the Delves, in both crates (plan §1.6): one type, so that data/telemetry.yaml
//! classes each variant under `delves::Refusal`. The keys are the install's language rows (FACT,
//! their English in the doc of each variant); none of them names a player.

/// Why a delve request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum Refusal {
    /// "That is a closed delve world.": the world takes nobody more.
    #[error("the delve is closed")]
    Closed,
    /// "That delve world is already locked to 8 players."
    #[error("the delve is full")]
    Full,
    /// "You are already in a delve world."
    #[error("the player is in a delve already")]
    AlreadyInDelve,
    /// "Players may not join a public delve after it was created."
    #[error("a public delve takes nobody after its making")]
    PublicRestriction,
    /// "You are already queued to delve."
    #[error("the player is queued already")]
    AlreadyQueued,
    /// "There is no more space in that delve queue."
    #[error("the queue is full")]
    MatchmakerFull,
    /// "The matchmaker was not able to update the new depth."
    #[error("the depth cannot be changed")]
    UpdateQueue,
    /// "You cannot update a public queue's depth."
    #[error("a public queue's depth cannot be changed")]
    UpdateQueuePublic,
    /// "Failed to rush the queue."
    #[error("the queue cannot be rushed")]
    ForcedQueue,
    /// "You cannot enter PvP while queued for Delve."
    #[error("the player is queued for a delve")]
    PvpWhileQueued,
    /// "That player is queued for a delve, and cannot join you in PvP."
    #[error("the target is queued for a delve")]
    TargetPvpWhileQueued,
    /// "No room has been completely cleared of enemies yet on the current tier."
    #[error("no checkpoint is set")]
    CheckpointNotSet,
    /// "You are not eligible for loot in this world. Requires power rank {0} or greater."
    #[error("the player's power rank is below the delve's loot level")]
    LootLevel,
    /// "{0} has created too many worlds recently. ...": the world-creation throttle.
    #[error("the owner made too many worlds recently")]
    Throttled,
    /// A placement in a delve world: refused with no text (OBSERVED none).
    #[error("nothing is placed in a delve")]
    PlaceInDelve,
    /// A mount in a delve world: the item's own "Mounts Delve Restricted" line.
    #[error("no mount in a delve")]
    MountInDelve,
    /// An admin command that could not be carried out.
    #[error("the admin command was refused")]
    Admin,
}

impl Refusal {
    /// The language key the client shows for it, `None` for one shown by the client itself or
    /// not at all (plan §1.6). [`Refusal::Admin`]'s is trvd's own line.
    #[must_use]
    pub const fn key(self) -> Option<&'static str> {
        Some(match self {
            Self::Closed => "$EnterWorldFail_ClosedDelve",
            Self::Full => "$EnterWorldFail_FullDelve",
            Self::AlreadyInDelve => "$EnterWorldFail_PlayerAlreadyInDelve",
            Self::PublicRestriction => "$WorldPublicDelveRestriction",
            Self::AlreadyQueued => "$Matchmaker_Delve_AlreadyQueued",
            Self::MatchmakerFull => "$Matchmaker_Delve_MatchmakerFull",
            Self::UpdateQueue => "$Matchmaker_UpdateQueue_Failure",
            Self::UpdateQueuePublic => "$Matchmaker_UpdateQueue_Failure_Public",
            Self::ForcedQueue => "$Matchmaker_ForcedQueueFailure",
            Self::PvpWhileQueued => "$Delve_YouCannotPvPWhileDelveQueued",
            Self::TargetPvpWhileQueued => "$Delve_TargetCannotPvPWhileDelveQueued",
            Self::CheckpointNotSet => "$DelveCheckpoint_NotSet",
            Self::LootLevel => "$Requirement_LootLevelDetailed",
            Self::Throttled => "$WorldAccessDenied_Throttled_DelveMatchmaker",
            Self::Admin => "delve_admin_refused",
            Self::PlaceInDelve | Self::MountInDelve => return None,
        })
    }

    /// The reason of `OnRequestDenied (int reason, bool invite)` on the own 0x2F0 that shows it,
    /// `$EnterWorldFail_<reason>` for a join and `$WorldInviteFail_<reason>` for an invite (FACT,
    /// the client's table `FUN_140259310`: 4 ClosedDelve, 7 PlayerAlreadyInDelve); `None` for the
    /// others, which that event cannot show.
    #[must_use]
    pub const fn denied_reason(self) -> Option<i64> {
        match self {
            Self::Closed | Self::Full | Self::PublicRestriction => Some(4),
            Self::AlreadyInDelve => Some(7),
            _ => None,
        }
    }
}
