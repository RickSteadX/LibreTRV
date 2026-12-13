//! Critter care on the wire (G7b): the omni tool's `OnPulseDamage` on an entity (a critter's, or
//! another creature's of the cave), carried out by `libretrv_world::geode::care::omni_hit`. Care's
//! other frames are the engine's events.
use std::time::Instant;

use libretrv_store::Store;
use libretrv_world::geode::care;
use libretrv_world::{EntityId, SessionId};

use super::super::WorldHost;
use super::{Call, Route};

use crate::world::net_event::Param;

/// The omni tool's hit RPC (FACT exe.md §7.2).
const ON_PULSE_DAMAGE: &str = "OnPulseDamage";

/// An omni tool RPC on 437 aimed at an entity (`call`, `([v3f hit], i64 entity)`): a pulse on a
/// creature of the cave. Any other entity's, or any other RPC, is not care's.
pub(crate) fn omni_on_critter(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let _ = store;
    if call.name != ON_PULSE_DAMAGE {
        return Route::NotHandled;
    }
    let target = call.params.iter().rev().find_map(Param::as_i64);
    let Some(target) = target.and_then(|target| u64::try_from(target).ok()) else {
        return Route::NotHandled;
    };
    match care::omni_hit(&mut world.registry, session, EntityId(target), now) {
        Some(events) => {
            world.route(events, None);
            Route::Handled(())
        }
        None => Route::NotHandled,
    }
}
