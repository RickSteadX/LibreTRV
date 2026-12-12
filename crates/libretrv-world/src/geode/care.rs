//! Critter care: tend, treasure, critter loot, subdue (G7b). G0's stubs do nothing.
use std::time::Instant;

use crate::events::EntityId;
use crate::events::{Outgoing, SessionId};
use crate::instance::Instance;

/// data/geode/care.yaml (G7b): no value yet.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CareData {}

/// A critter's care, the entity store `critter_care` (G7b).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CritterCare {}

/// The mob `mob` died at `now`: a critter's `CritterDied`.
pub fn died(
    instance: &mut Instance,
    mob: EntityId,
    killer: Option<SessionId>,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = (instance, mob, killer, now);
    Vec::new()
}

/// The care's clock at `now`.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, now);
    Vec::new()
}
