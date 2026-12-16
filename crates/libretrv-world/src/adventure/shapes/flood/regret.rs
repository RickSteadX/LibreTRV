//! The Sea of Regret's ground, the world's edge (`endoftheworld`; notes/water/plan.md D9b,
//! notes/water/gen-endoftheworld.md): D1b's placeholder until its study lands.

use std::sync::Arc;

use super::super::{Build, Shape};

/// The shape of its row (`shape: regret`).
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    super::placeholder(build)
}
