//! The Public Delve Queue on the wire.

use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_entity::{BuildError, Delta, UpdateBuilder, Val};

use crate::protocol::{
    EffectAdd, EffectChange, EffectMap, EffectMapChange, SYSTEM_LINE_KIND, effects_delta,
    entity_update,
};

/// The join's notice (lang: "You have been queued to enter a delve.").
pub const QUEUED: &str = "$Matchmaker_Delve_Queued";

/// The leave's, the launch's and every removal's notice (lang: "You have been removed from the
/// delve queue.").
pub const REMOVED: &str = "$Matchmaker_Delve_RemovedFromQueue";

/// The launch's AS line (lang: "Get ready, delve world generating...").
pub const GENERATING: &str = "$Delve_WorldGenerating";

/// A launch whose world couldn't be made (lang: "Delve generation failure, please wait and
/// try again.").
pub const GENERATION_FAILED: &str = "$Matchmaker_Delve_WorldGenerationFailure";

/// The player's queue flags (index 1003: f0 PvP queued, f1 delve queued).
const QUEUE_FLAGS: u64 = 0x7D6;

/// 0x7D6's delve flag.
const DELVE_QUEUED: u64 = 1;

/// A matchmaker notice of `key`.
#[must_use]
pub fn notice(key: &str) -> RawMessage {
    use libretrv_codec::Message;
    wire::WorldLocNotification {
        unknown_0: Some(true),
        key: key.to_owned(),
        unknown_3: Some(SYSTEM_LINE_KIND),
        unknown_4: Some(Vec::new()),
        ..wire::WorldLocNotification::default()
    }
    .to_raw()
}

/// What a queue change does to the queue effect of 0x102 f2.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown<'a> {
    /// Op 1: the effect added (the queued player's).
    Added(Box<EffectAdd<'a>>),
    /// Op 3: the effect of this id removed.
    Removed(u64),
    /// No effect to show or take away (none in the install, or none was shown).
    Unchanged,
}

/// `WORLD_ENTITY_UPDATE` of `holder`: the queue effect's change, then 0x7D6 f1 `queued` (module
/// docs). The f2 map holds the queue effect alone (no other f2 effect on a player).
pub fn queue_update(
    holder: u64,
    effect: Shown<'_>,
    queued: bool,
) -> Result<RawMessage, BuildError> {
    let change = match effect {
        Shown::Added(add) => Some((EffectChange::Added(*add), 1)),
        Shown::Removed(id) => Some((EffectChange::Removed(id), 0)),
        Shown::Unchanged => None,
    };
    let mut run = UpdateBuilder::new();
    if let Some((change, size)) = change {
        let map = EffectMapChange {
            map: EffectMap::F2,
            changes: vec![change],
            size,
        };
        run.push_delta(&effects_delta(&[map])?);
    }
    let mut flags = Delta::new(QUEUE_FLAGS)?;
    flags.set(DELVE_QUEUED, Val::Bool(queued))?;
    run.push_delta(&flags);
    Ok(entity_update(holder, &[run.bytes()]))
}
