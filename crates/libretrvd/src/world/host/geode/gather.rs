//! Gathering on the wire (G5): the omni tool's block pulses and confirms on 437, carried out by
//! `libretrv_world::geode::gather`, and each cave claim's own update with its tome charge
//! ([`claimed`]). The omni tool's Begin is today's path, its End its hold's (G10a, `module_tools`).
use std::sync::Arc;
use std::time::Instant;

use libretrv_store::Store;
use libretrv_store::WorldId;
use libretrv_world::geode::gather::{self as world_gather, Confirmed, GatherEvent};
use libretrv_world::{Outgoing, SessionId, WorldEvent};
use tracing::warn;

use super::super::{Delivery, WorldHost};
use super::{Call, Route};

use crate::protocol;
use crate::world::actions::{Answer, Context};
use crate::world::net_event::{CONFIRM_BLOCK_DESTRUCTION, Param};

/// The omni tool's block hit RPC (FACT exe.md §7.2; OBSERVED tools-explorer §4.1).
const ON_PULSE_DAMAGE: &str = "OnPulseDamage";

/// The omni tool's `BeginOrQueueInteraction` ([`super::tools::begin`]): today's path, whose
/// `Other` the world takes for its hold (G10a).
pub(in crate::world) fn omni_begin(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let _ = (context, params);
    Route::NotHandled
}

/// Its `EndOrQueueInteraction` ([`super::tools::end`]): its hold's end (G10a).
pub(in crate::world) fn omni_end(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    super::module_tools::omni_end(context, params)
}

/// The hit points and the target of `OnPulseDamage ([v3f hit], i64 entity)`.
fn pulse_of(params: &[Param]) -> (Vec<[f32; 3]>, Option<i64>) {
    let mut hits = Vec::new();
    for param in params {
        match param {
            Param::Vec3f(hit) => hits.push(*hit),
            Param::List(list) => hits.extend(list.iter().filter_map(|value| match value {
                Param::Vec3f(hit) => Some(*hit),
                _ => None,
            })),
            _ => {}
        }
    }
    let target = params.iter().rev().find_map(Param::as_i64);
    (hits, target)
}

/// An item RPC on 437: an `OnPulseDamage` on blocks (entity 0) is G5's, and so is its
/// `ConfirmBlockDestruction (list[vec3])`, each cell confirmed ([`confirm`]); the rest, an
/// entity's pulse among them (G7b), are not.
pub(crate) fn omni_rpc(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    call: &Call,
    now: Instant,
) -> Route<()> {
    if call.name == CONFIRM_BLOCK_DESTRUCTION {
        return confirm_all(world, store, session, &call.params, now);
    }
    if call.name != ON_PULSE_DAMAGE {
        return Route::NotHandled;
    }
    let (hits, target) = pulse_of(&call.params);
    if target != Some(0) {
        return Route::NotHandled;
    }
    let events = world_gather::pulse(&mut world.registry, session, &hits, now);
    world.route(events, None);
    Route::Handled(())
}

/// The omni tool's `ConfirmBlockDestruction (list[vec3])` of `session`'s player (OBSERVED: on 437,
/// one to two cells a call, exe.md §7.2): each cell confirmed in its cave ([`confirm`]); outside
/// a cave, or with no cell, not the cave's.
fn confirm_all(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    params: &[Param],
    now: Instant,
) -> Route<()> {
    let Some(cave) = world.registry.world_of(session) else {
        return Route::NotHandled;
    };
    let cells: Vec<[i32; 3]> = (params.iter())
        .flat_map(|param| match param {
            Param::List(list) => list.clone(),
            other => vec![other.clone()],
        })
        .filter_map(|param| match param {
            Param::Vec3(cell) => {
                let [x, y, z] = cell.map(i32::try_from);
                Some([x.ok()?, y.ok()?, z.ok()?])
            }
            _ => None,
        })
        .collect();
    let mut served = Route::NotHandled;
    for pos in cells {
        if confirm(world, store, (cave, session), pos, now) == Route::Handled(()) {
            served = Route::Handled(());
        }
    }
    served
}

/// `ConfirmBlockDestruction (vec3)` of `session`'s player in the cave `cave`, the block at `pos`
/// (`WorldHost::build`): it breaks on the cave's clock, or is refused and shown again.
pub(crate) fn confirm(
    world: &mut WorldHost,
    store: &mut Store,
    (cave, session): (WorldId, SessionId),
    pos: [i32; 3],
    now: Instant,
) -> Route<()> {
    let _ = store;
    match world_gather::confirm(&mut world.registry, session, pos, now) {
        None => Route::NotHandled,
        Some(Confirmed::Breaks) => Route::Handled(()),
        Some(Confirmed::Refused) => {
            world.show_cells(&[session], cave, &[pos]);
            Route::Handled(())
        }
    }
}

/// The cave claims' own updates ([`GatherEvent::Claimed`], the engine pass's): each its player's
/// bag deltas, then its tome's charge and a fill's claim, in one update; a sleeping tome's
/// `TomeXPNag` or a fill's `ApplyLootEffects` before it (OBSERVED gap-1-10 §4-§5).
pub(crate) fn claimed(world: &mut WorldHost, store: &mut Store, claims: Vec<Outgoing>) {
    for Outgoing { to, event } in claims {
        let WorldEvent::Gather(GatherEvent::Claimed {
            player,
            update,
            tome,
        }) = event
        else {
            continue;
        };
        let (mut frame, deltas) = world.cave_tome(store, to, tome);
        let content = Arc::clone(world.registry.content());
        match protocol::inventory_update_with(player.0, &update, &content.items, &deltas) {
            Ok(update) => frame.extend(update),
            Err(error) => warn!(%error, "a cave claim's update could not be built"),
        }
        if !frame.is_empty() {
            world.deliver_frame(to, frame, Delivery::Reliable);
        }
    }
}
