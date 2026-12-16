//! The Magical Atoll's ground (`flood_fae_01`; notes/water/plan.md D8,
//! notes/water/gen-flood-fae.md): D1b's placeholder until its study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: fae`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
