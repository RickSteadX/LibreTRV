//! The module tools' frames: Vaca-matic, Pathpainter, Climbing Claw, Barrier, Rocket Boots
//! (G10a). G0's stubs serve nothing.
use std::time::Instant;

use libretrv_store::Store;
use libretrv_world::SessionId;

use super::super::WorldHost;
use super::{Call, Route};

use crate::world::actions::{Answer, Context};
use crate::world::net_event::Param;

/// A module tool's `BeginOrQueueInteraction` ([`super::tools::begin`]).
pub(in crate::world) fn begin(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let _ = (context, params);
    Route::NotHandled
}

/// A module tool's `EndOrQueueInteraction` ([`super::tools::end`]).
pub(in crate::world) fn end(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let _ = (context, params);
    Route::NotHandled
}

/// An item RPC on 318, the Climbing Claw's `SetProjectileOrigin`.
pub(crate) fn claw_rpc(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let _ = (world, store, session, call, now);
    Route::NotHandled
}
