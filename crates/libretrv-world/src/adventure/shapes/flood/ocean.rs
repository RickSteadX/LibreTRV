//! The open sea's ground, the start's and the open ocean's (`flood_ocean_01`; notes/water/plan.md
//! D7, notes/water/gen-flood-ocean.md): D1b's placeholder until its study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: ocean`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
