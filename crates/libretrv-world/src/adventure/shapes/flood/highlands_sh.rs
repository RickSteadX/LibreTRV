//! The Leafy Archipelago's shallows, its zone's odd-odd hexes (`flood_highlands_shallow_01`;
//! notes/water/plan.md D7, notes/water/gen-flood-highlands-shallow.md): D1b's placeholder until its
//! study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: highlands_sh`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
