//! The Thumper's totems and glow (G10b). G0's stubs do nothing.
use std::time::Instant;

use crate::events::Outgoing;
use crate::instance::Instance;

/// data/geode/reveal.yaml (G10b): no value yet.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevealData {}

/// A cave's Thumper totems (G10b).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totems {}

/// A totem, the entity store `reveal_totem` (G10b).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totem {}

/// The totems' clock at `now`.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, now);
    Vec::new()
}
