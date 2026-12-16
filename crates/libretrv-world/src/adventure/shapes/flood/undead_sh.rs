//! The Haunted Isles' shallows, its zone's odd-odd hexes (`flood_undead_shallow_01`;
//! notes/water/plan.md D8, notes/water/gen-flood-undead-shallow.md): D1b's placeholder until its
//! study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: undead_sh`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
