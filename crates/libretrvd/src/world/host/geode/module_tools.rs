//! The module tools on the wire (G10a): a cave's Begin and End of the Vaca-matic, the Pathpainter,
//! the Barrier Generator and the Climbing Claw go to the abilities engine, which runs them
//! (`libretrv_world::geode::tools`); the claw's `SetProjectileOrigin` on 318 is its grapple's Shot.
//! The omni tool's Begin goes today's path (its `Other` starts the world's hold), its End as
//! today's with the world told (G5's routes, [`super::gather`]). The Rocket Boots have no Begin
//! (G2c's jumps).
use std::time::Instant;

use libretrv_content::tables::prefab_key;
use libretrv_store::Store;
use libretrv_world::SessionId;
use libretrv_world::abilities::AbilityInput;
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::geode::tools::{claw_shot, engine_tool, holds};

use super::super::{Delivery, WorldHost};
use super::{Call, Route};

use crate::protocol;
use crate::world::actions::{Answer, Context};
use crate::world::net_event::{Param, SET_PROJECTILE_ORIGIN};

/// The `(subject, counter, path)` of a `BeginOrQueueInteraction`.
fn begin_of(params: &[Param]) -> Option<(i64, i64, String)> {
    let [subject, counter, path, ..] = params else {
        return None;
    };
    let path = String::from_utf8_lossy(path.as_text()?).into_owned();
    Some((subject.as_i64()?, counter.as_i64()?, path))
}

/// The `(counter, path)` of an `EndOrQueueInteraction`.
fn end_of(params: &[Param]) -> Option<(i64, String)> {
    let [counter, path, ..] = params else {
        return None;
    };
    let path = String::from_utf8_lossy(path.as_text()?).into_owned();
    Some((counter.as_i64()?, path))
}

/// A module tool's `BeginOrQueueInteraction` ([`super::tools::begin`]): to the engine.
pub(in crate::world) fn begin(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let _ = context;
    match begin_of(params).filter(|(.., path)| engine_tool(path)) {
        Some((item, counter, path)) => Route::Handled(Answer {
            inputs: vec![AbilityInput::Begin {
                // The id's eight bytes as they are.
                item: item as u64,
                counter,
                path: prefab_key(&path),
                hit: ShotHit::Full,
            }],
            ..Answer::default()
        }),
        None => Route::NotHandled,
    }
}

/// A module tool's `EndOrQueueInteraction` ([`super::tools::end`]): to the engine.
pub(in crate::world) fn end(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let _ = context;
    match end_of(params).filter(|(_, path)| engine_tool(path)) {
        Some((counter, path)) => Route::Handled(Answer {
            inputs: vec![AbilityInput::End {
                counter,
                path: prefab_key(&path),
                until: None,
            }],
            ..Answer::default()
        }),
        None => Route::NotHandled,
    }
}

/// The omni tool's `EndOrQueueInteraction` ([`super::gather::omni_end`]): today's relay, and its end
/// to the world, which takes its hold's slow off and passes the engine nothing, as today.
pub(in crate::world) fn omni_end(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let Some((counter, path)) = end_of(params) else {
        return Route::NotHandled;
    };
    let relay = protocol::end_interaction(context.entity);
    Route::Handled(Answer {
        others: vec![(vec![relay], Delivery::Lossy)],
        inputs: vec![AbilityInput::End {
            counter,
            path: prefab_key(&path),
            until: None,
        }],
        ..Answer::default()
    })
}

/// An item RPC on 318, the Climbing Claw's `SetProjectileOrigin (origin, direction)`: its grapple's
/// Shot ([`claw_shot`]).
pub(crate) fn claw_rpc(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    let (Some(item), [Param::Vec3f(origin), Param::Vec3f(direction), ..]) =
        (call.item, call.params.as_slice())
    else {
        return Route::NotHandled;
    };
    if call.name != SET_PROJECTILE_ORIGIN {
        return Route::NotHandled;
    }
    match claw_shot(
        &mut world.registry,
        session,
        item,
        (*origin, *direction),
        now,
    ) {
        Some(events) => {
            world.route_engine(store, events, now);
            Route::Handled(())
        }
        None => Route::NotHandled,
    }
}

impl WorldHost {
    /// Whether the begin of `item` at `path` is of a module tool `session`'s player holds in a
    /// cave that runs them, which the inbox's bar check lets by ([`libretrv_world::geode::tools::holds`]).
    pub(in crate::world) fn module_tool(&self, session: SessionId, item: u64, path: &str) -> bool {
        let world = self.registry.world_of(session);
        let instance = world.and_then(|world| self.registry.instance(world));
        instance.is_some_and(|instance| holds(instance, session, item, path))
    }
}
