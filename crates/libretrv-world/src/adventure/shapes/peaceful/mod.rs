//! The peaceful family's shapes: peacefulhills_falltrees_caves (design wg2 section 5).
//! Its unit builds them; until then its data file holds no row and its zones keep the legacy
//! shape.

use std::sync::Arc;

use super::{Build, Shape};

/// The shape its row `build.row` names.
pub(super) fn build(build: &Build) -> Result<Arc<dyn Shape>, String> {
    Err(format!(
        "{}: no peaceful shape named {}",
        build.key, build.row.shape
    ))
}
