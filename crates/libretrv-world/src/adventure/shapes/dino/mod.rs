//! The dino family's shapes: dinosaur_swamp_01, dinosaur_forest_01 (design wg2 section 5).
//! Its unit builds them; until then its data file holds no row and its zones keep the legacy
//! shape.

use std::sync::Arc;

use super::{Build, Shape};

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Err(format!(
        "{}: no dino shape named {}",
        build.key, build.row.shape
    ))
}
