//! The Haunted Isles' ground (`flood_undead_01`; notes/water/plan.md D8,
//! notes/water/gen-flood-undead.md): D1b's placeholder until its study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: undead`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
