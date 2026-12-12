//! Spawners, births and the creatures' view (G7a). G0's stubs do nothing.
use std::time::Instant;

use crate::delves::events::Part;
use crate::events::EntityId;
use crate::events::{Outgoing, SessionId};
use crate::instance::Instance;

/// data/geode/spawners.yaml (G7a): no value yet.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnersData {}

/// A cave's spawners at run time (G7a).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spawners {}

/// `session`'s player joined at `now`: the spawners near its arrival.
pub fn first_check(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, session, now);
    Vec::new()
}

/// `session`'s player moved to `to` at `now`: the spawners it wakes.
pub fn moved(
    instance: &mut Instance,
    session: SessionId,
    to: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let _ = (instance, session, to, now);
    Vec::new()
}

/// `entity` first sent to `session`: a creature's re-send.
pub fn first_sent(instance: &mut Instance, entity: EntityId, session: SessionId) -> Vec<Outgoing> {
    let _ = (instance, entity, session);
    Vec::new()
}

/// The parts of a creature's device send: none.
#[must_use]
pub fn view_parts(instance: &Instance, entity: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let _ = (instance, entity, awake, woke);
    Vec::new()
}

/// The spawners' clock at `now`.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, now);
    Vec::new()
}
