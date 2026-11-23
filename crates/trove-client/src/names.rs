//! Names of the top-level message types of the schema set, for traces and events.

use crate::choices::msgs;

/// The schema name of a top-level type id.
#[must_use]
pub fn type_name(type_id: u32) -> Option<&'static str> {
    msgs::type_name(type_id)
}
