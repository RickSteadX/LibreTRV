//! Critter care's frames (G7b). G0's stub serves nothing.
use std::time::Instant;

use libretrv_store::Store;
use libretrv_world::SessionId;

use super::super::WorldHost;
use super::{Call, Route};

/// An omni tool RPC on 437 aimed at an entity (`call`): a critter's care.
pub(crate) fn omni_on_critter(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let _ = (world, store, session, call, now);
    Route::NotHandled
}
