//! Companions in caves and the follower NPC (G8b). G0's stubs do nothing.
use std::time::Instant;

use crate::delves::events::Part;
use crate::events::EntityId;
use crate::events::{Outgoing, SessionId};
use crate::instance::Instance;

/// data/geode/companion.yaml (G8b): no value yet.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanionData {}

/// A companion's follower NPC, the entity store `companion_follower` (G8b).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Follower {}

/// `session`'s player joined at `now`: its follower.
pub fn joined(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, session, now);
    Vec::new()
}

/// `session`'s player leaves at `now`: its follower's removal.
pub fn left(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, session, now);
    Vec::new()
}

/// `entity` first sent to `session`: a follower's audience.
pub fn first_sent(instance: &mut Instance, entity: EntityId, session: SessionId) -> Vec<Outgoing> {
    let _ = (instance, entity, session);
    Vec::new()
}

/// The parts of a follower's device send: none.
#[must_use]
pub fn view_parts(instance: &Instance, entity: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let _ = (instance, entity, awake, woke);
    Vec::new()
}
