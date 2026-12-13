//! The Thumper and the thrown consumables in a cave on the wire (G10b). The Thumper is a module
//! tool the engine runs (G10a's tools.yaml): its Begin and End go to it as the other tools' do,
//! and its `SetAimDirectionAndFire` on 57, which names no counter here, is its Throw under the
//! counter its begin holds (`libretrv_world::geode::throws::thumper_counter`), through the inbox
//! (its bar check, its take, the cave's answer). A consumable from the 0x368 stack goes today's
//! engine path (`crate::world::actions`: its begin held, its fire the inbox's Throw, the take one
//! of its stack). A totem's glow entries go out as 0x316 updates (`libretrv_world::geode::reveal`).
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_store::Store;
use libretrv_world::SessionId;
use libretrv_world::abilities::AbilityInput;
use libretrv_world::geode::reveal::RevealEvent;
use libretrv_world::geode::throws::thumper_counter;

use super::super::{Delivery, Via, WorldHost};
use super::{Call, Route};

use crate::protocol;
use crate::world::actions::{Answer, Context};
use crate::world::net_event::{Param, SET_AIM_DIRECTION_AND_FIRE};

/// The Thumper's or a consumable's `BeginOrQueueInteraction` ([`super::tools::begin`]): the
/// Thumper's to the engine as a module tool's; a consumable's today's.
pub(in crate::world) fn begin(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    super::module_tools::begin(context, params)
}

/// Its `EndOrQueueInteraction` ([`super::tools::end`]), as its begin.
pub(in crate::world) fn end(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    super::module_tools::end(context, params)
}

/// An item RPC on 57, `SetAimDirectionAndFire (aim)`: the Thumper's Throw (module docs); a
/// consumable's, or one of no Thumper begin, today's.
pub(crate) fn fire(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let (Some(item), [Param::Vec3f(direction), ..]) = (call.item, call.params.as_slice()) else {
        return Route::NotHandled;
    };
    if call.name != SET_AIM_DIRECTION_AND_FIRE {
        return Route::NotHandled;
    }
    // The id's eight bytes as they are.
    let item = item as u64;
    let Some(counter) = thumper_counter(&world.registry, session, item) else {
        return Route::NotHandled;
    };
    let held = world.registry.inventory(session);
    let held = held.and_then(|held| held.usable(libretrv_world::EntityId(item)));
    let (Some((kind, ..)), Some(inbox)) = (held, world.inbox(session)) else {
        return Route::NotHandled;
    };
    let throw = AbilityInput::Throw {
        item,
        counter,
        direction: *direction,
        container: kind.index(),
    };
    if !inbox.push(throw, now) {
        return Route::NotHandled;
    }
    world.drain_inbox(store, session);
    Route::Handled(())
}

/// A totem's glow entry as its 0x316 update ([`protocol::visibility_update`]).
pub(in crate::world::host) fn frames(event: &RevealEvent) -> Vec<(Vec<RawMessage>, Via)> {
    let RevealEvent::Sees {
        glow,
        viewer,
        sees,
        first,
    } = *event;
    let update = protocol::visibility_update(glow.0, viewer.0, sees, first);
    vec![(vec![update], Via::World(Delivery::Reliable))]
}
