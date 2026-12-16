//! The sea dragon's and Flakbeard's lairs' ground (`flood_dragonlair`; notes/water/plan.md D9a,
//! notes/water/gen-flood-dragonlair.md): D1b's placeholder until its study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: dragonlair`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
