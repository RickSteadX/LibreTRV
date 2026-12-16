//! The Leafy Archipelago's ground (`flood_highlands_01`; notes/water/plan.md D7,
//! notes/water/gen-flood-highlands.md): D1b's placeholder until its study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: highlands`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
