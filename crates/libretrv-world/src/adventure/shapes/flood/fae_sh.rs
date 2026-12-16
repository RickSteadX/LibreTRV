//! The Magical Atoll's shallows, its zone's odd-odd hexes (`flood_fae_shallow_01`;
//! notes/water/plan.md D8, notes/water/gen-flood-fae-shallow.md): D1b's placeholder until its study
//! lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: fae_sh`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
