//! The cave hooks the simulation calls (plan §1.2), each calling its owners' stubs in a fixed
//! order and returning what they tell, in that order, into the world's one output. Outside a
//! cave's world the drivers (`joined`, `moved`, ...) call none of them.
//!
//! | hook | called from | owners, in order |
//! |---|---|---|
//! | [`on_join`] | `Registry::join` | G1 entry state, G2a explorer state, G8a bind, G8b follower, G7a first check |
//! | [`on_leave`] | `Registry::leave`, before the player goes | G1 `left_last`, G8b follower removal |
//! | [`on_move`] | `Registry::moved` | G2b tier check, G2c fall start, G5 coin walk-over, G7a activation |
//! | [`on_teleport_finished`] | `Registry::teleport_finished` | G2c fall start |
//! | [`on_interact`] | `Registry::delve_interaction`, after the delve's | G8a Pell |
//! | [`on_mob_death`] | `Registry::settle_deaths` | G6 flower blast, G7b `CritterDied` |
//! | `on_player_death` | `Sim::fell` | G2a: `Handled` in a cave, else `Default` |
//! | [`on_landed`] | `Actions::landed` through `Registry::geode_landed` | G2c falls |
//! | [`on_column_view`] | the column view's pass (`instance::sight::columns`) | G6 turret arming |
//! | [`first_sent`], [`view_parts`] | the column view's sends | G7a creature re-send, G8b follower audience |
//! | [`on_tick`] | `Registry::tick`, before the delve's | G2a deaths and clock, G2b, G2c, G5, G6, G7a, G7b, G9b, G10b, G10a, G8a, G8b |

use std::time::Instant;

use crate::delves::events::Part;
use crate::events::{EntityId, Outgoing, SessionId};
use crate::instance::{Instance, Sim};

/// What a player's death in a world does (`on_player_death`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeathHandling {
    /// The world's own: a tombstone where it fell and the respawn.
    Default,
    /// The cave's: no tombstone, no respawn; its owner's frames at the next tick (G2a).
    Handled,
}

/// `session`'s player joined the cave at `now`.
pub fn on_join(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let mut events = super::visits::joined(instance, session, now);
    events.extend(super::explorer::joined(instance, session, now));
    events.extend(super::loadout::bind(instance, session, now));
    events.extend(super::companion::joined(instance, session, now));
    events.extend(super::spawners::first_check(instance, session, now));
    events
}

/// `session`'s player leaves the cave at `now`, before it goes.
pub fn on_leave(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    let mut events = super::visits::left(instance, session, now);
    events.extend(super::companion::left(instance, session, now));
    events
}

/// `session`'s player moved from `from` to `to` at `now`.
pub fn on_move(
    instance: &mut Instance,
    session: SessionId,
    from: [f32; 3],
    to: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let mut events = super::drain::moved(instance, session, to, now);
    events.extend(super::falls::moved(instance, session, from, to, now));
    events.extend(super::coins::walked(instance, session, to, now));
    events.extend(super::spawners::moved(instance, session, to, now));
    events
}

/// `session`'s client finished its teleport to `at` at `now`.
pub fn on_teleport_finished(
    instance: &mut Instance,
    session: SessionId,
    at: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    super::falls::teleported(instance, session, at, now)
}

/// `session`'s player began an interaction with `entity`, its request `seq`, at `now`: `None` when
/// no owner serves `entity`, whose interaction is the world's own.
pub fn on_interact(
    instance: &mut Instance,
    session: SessionId,
    entity: EntityId,
    seq: i64,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    super::loadout::interact(instance, session, entity, seq, now)
}

/// The mob `mob` died, `killer`'s player credited, at `now`.
pub fn on_mob_death(
    instance: &mut Instance,
    mob: EntityId,
    killer: Option<SessionId>,
    now: Instant,
) -> Vec<Outgoing> {
    let mut events = super::flowers::died(instance, mob, killer, now);
    events.extend(super::care::died(instance, mob, killer, now));
    events
}

/// `session`'s player was killed where it stood, `at`: whether the world's death or the cave's
/// follows. `Default` outside a cave's world.
pub(crate) fn on_player_death(sim: &mut Sim, session: SessionId, at: [f32; 3]) -> DeathHandling {
    if sim.world_type != super::WORLD_TYPE {
        return DeathHandling::Default;
    }
    super::explorer::death_handling(sim, session, at)
}

/// `session`'s player landed at `now` after being in the air.
pub fn on_landed(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    super::falls::landed(instance, session, now)
}

/// The column of origin `origin` (its minimum block corner) came into the view of `session`'s
/// player (`entered`) or left it, at `now`.
pub fn on_column_view(
    instance: &mut Instance,
    origin: [i32; 2],
    session: SessionId,
    entered: bool,
    now: Instant,
) -> Vec<Outgoing> {
    super::turrets::column_view(instance, origin, session, entered, now)
}

/// The entity `entity` was sent to `session`'s client for the first time by the column view.
pub fn first_sent(instance: &mut Instance, entity: EntityId, session: SessionId) -> Vec<Outgoing> {
    let mut events = super::spawners::first_sent(instance, entity, session);
    events.extend(super::companion::first_sent(instance, entity, session));
    events
}

/// The parts the column view's send of the device `entity` carries after the delve owners', in
/// wire order, `awake` and `woke` as `crate::delves::hooks::view_parts` takes them.
#[must_use]
pub fn view_parts(instance: &Instance, entity: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let mut parts = super::spawners::view_parts(instance, entity, awake, woke);
    parts.extend(super::companion::view_parts(instance, entity, awake, woke));
    parts
}

/// The cave's part of the world's tick at `now`: the deaths noted since the last
/// (`on_player_death`), then each owner's clock.
pub fn on_tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let deaths = instance.sim.player_deaths.clone();
    let mut events = Vec::new();
    for (session, at) in deaths {
        events.extend(super::explorer::died(instance, session, at, now));
    }
    events.extend(super::explorer::tick(instance, now));
    events.extend(super::drain::tick(instance, now));
    events.extend(super::ncharge::tick(instance, now));
    events.extend(super::coins::tick(instance, now));
    events.extend(super::turrets::tick(instance, now));
    events.extend(super::flowers::tick(instance, now));
    events.extend(super::spawners::tick(instance, now));
    events.extend(super::care::tick(instance, now));
    events.extend(super::behaviours::tick(instance, now));
    events.extend(super::timed_loot::tick(instance, now));
    events.extend(super::reveal::tick(instance, now));
    events.extend(super::tools::tick(instance, now));
    events.extend(super::loadout::tick(instance, now));
    events.extend(super::companion::tick(instance, now));
    events
}

// The drivers: each a hook in a cave's world, nothing elsewhere.

/// Whether `instance` is a cave's world, noting that `hook` ran when it is.
fn in_cave(instance: &mut Instance, hook: &'static str) -> bool {
    let Some(cave) = instance.geode.as_mut() else {
        return false;
    };
    cave.hooks.insert(hook);
    true
}

fn position_of(instance: &Instance, session: SessionId) -> Option<[f32; 3]> {
    (instance.sim.players.get(&session)).map(|player| player.position.to_array())
}

/// [`on_join`] of `session` at `now`.
pub(crate) fn joined(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    if !in_cave(instance, "on_join") {
        return Vec::new();
    }
    on_join(instance, session, now)
}

/// [`on_leave`] of `session` at `now`, then what the cave keeps of it forgotten.
pub(crate) fn leaving(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    if !in_cave(instance, "on_leave") {
        return Vec::new();
    }
    let events = on_leave(instance, session, now);
    if let Some(cave) = instance.geode.as_mut() {
        cave.sent.retain(|&(_, to)| to != session);
    }
    events
}

/// [`on_move`] of `session`, which stood at `from` (where it stands now when unknown).
pub(crate) fn moved(
    instance: &mut Instance,
    session: SessionId,
    from: Option<[f32; 3]>,
    now: Instant,
) -> Vec<Outgoing> {
    if !in_cave(instance, "on_move") {
        return Vec::new();
    }
    let Some(to) = position_of(instance, session) else {
        return Vec::new();
    };
    on_move(instance, session, from.unwrap_or(to), to, now)
}

/// [`on_teleport_finished`] where `session`'s player stands.
pub(crate) fn teleported(
    instance: &mut Instance,
    session: SessionId,
    now: Instant,
) -> Vec<Outgoing> {
    if !in_cave(instance, "on_teleport_finished") {
        return Vec::new();
    }
    let Some(at) = position_of(instance, session) else {
        return Vec::new();
    };
    on_teleport_finished(instance, session, at, now)
}

/// [`on_interact`] of `session` with `entity`; `None` outside a cave or for no owner's entity.
pub(crate) fn interacted(
    instance: &mut Instance,
    session: SessionId,
    entity: EntityId,
    seq: i64,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    if !in_cave(instance, "on_interact") {
        return None;
    }
    on_interact(instance, session, entity, seq, now)
}

/// [`on_mob_death`] of each of `mobs`, its killer credited.
pub(crate) fn mobs_died(
    instance: &mut Instance,
    mobs: &[(EntityId, Option<SessionId>)],
    now: Instant,
) -> Vec<Outgoing> {
    if mobs.is_empty() || !in_cave(instance, "on_mob_death") {
        return Vec::new();
    }
    let mut events = Vec::new();
    for &(mob, killer) in mobs {
        events.extend(on_mob_death(instance, mob, killer, now));
    }
    events
}

/// [`on_landed`] of `session`.
pub(crate) fn landed(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    if !in_cave(instance, "on_landed") {
        return Vec::new();
    }
    on_landed(instance, session, now)
}

/// [`on_column_view`] of each column of `origins` that entered `session`'s view (`entered`) or
/// left it.
pub(crate) fn columns_viewed(
    instance: &mut Instance,
    session: SessionId,
    origins: &[[i32; 2]],
    entered: bool,
    now: Instant,
) -> Vec<Outgoing> {
    if !in_cave(instance, "on_column_view") {
        return Vec::new();
    }
    let mut events = Vec::new();
    for &origin in origins {
        events.extend(on_column_view(instance, origin, session, entered, now));
    }
    events
}

/// [`first_sent`] of `entity` to `session`, the first time only.
pub(crate) fn first_send(
    instance: &mut Instance,
    entity: EntityId,
    session: SessionId,
) -> Vec<Outgoing> {
    let Some(cave) = instance.geode.as_mut() else {
        return Vec::new();
    };
    cave.hooks.insert("first_sent");
    if !cave.sent.insert((entity, session)) {
        return Vec::new();
    }
    first_sent(instance, entity, session)
}

/// The entity `entity` is gone: its first sends forgotten.
pub(crate) fn forget(instance: &mut Instance, entity: EntityId) {
    if let Some(cave) = instance.geode.as_mut() {
        cave.sent.retain(|&(sent, _)| sent != entity);
    }
}

/// [`view_parts`] in a cave's world, none elsewhere.
pub(crate) fn parts(instance: &Instance, entity: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    if instance.geode.is_none() {
        return Vec::new();
    }
    view_parts(instance, entity, awake, woke)
}

/// [`on_tick`] in a cave's world.
pub(crate) fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    if !in_cave(instance, "on_tick") {
        return Vec::new();
    }
    on_tick(instance, now)
}
