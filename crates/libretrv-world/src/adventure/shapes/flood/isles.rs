//! The Treasure Isles' ground (`flood_isletreasure`; notes/water/plan.md D9a,
//! notes/water/gen-flood-isletreasure.md): D1b's placeholder until its study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: isles`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
