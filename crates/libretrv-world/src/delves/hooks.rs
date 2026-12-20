//! Defines the delve hooks the simulation calls, one signature each, every one pushing
//! `Outgoing`.

use std::time::Instant;

use super::events::{DelveEvent, Part};
use super::later::What;
use super::types::region_of;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;

/// The mob `mob` died, `killer`'s player credited (`None` for a trap's or a mob's), at `now`
/// (the room's clear and credit, the boss's death, the path drops).
pub fn on_mob_death(
    instance: &mut Instance,
    mob: EntityId,
    killer: Option<SessionId>,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = killer;
    let mut events = super::rooms::died(instance, mob, now);
    events.extend(super::lair::died(instance, mob, now));
    events
}

/// A player's hit, its root `attacker`, landed on the device `prop` at `now`, taking `amount`
/// (a chest's loss a hit; 0 for a device no hit breaks; the lair's trigger #2).
pub fn on_prop_hit(
    instance: &mut Instance,
    prop: EntityId,
    attacker: EntityId,
    amount: f64,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = amount;
    super::lair::hit(instance, prop, attacker, now)
}

/// `session`'s player began an interaction with the device `entity`, its request `seq`, at `now`
/// (the monolith, the checkpoint, the lair's trigger #2, the ready station, the portal, the
/// crafting stations).
pub fn on_interact(
    instance: &mut Instance,
    session: SessionId,
    entity: EntityId,
    seq: i64,
    now: Instant,
) -> Vec<Outgoing> {
    let used = super::monolith::interact(instance, session, entity, now)
        .or_else(|| super::checkpoint::interact(instance, session, entity, now))
        .or_else(|| super::lair::interact(instance, session, entity, now))
        .or_else(|| super::station::interact(instance, session, entity, now));
    used.unwrap_or_else(|| {
        let Some(player) = instance.sim.players.get(&session).map(|p| p.entity) else {
            return Vec::new();
        };
        let cancel = WorldEvent::InteractionCancelled {
            player,
            counter: seq,
            to: crate::abilities::CancelTo::Viewers,
        };
        instance.sim.to_viewers(player, &cancel)
    })
}

/// `session`'s player moved from `from` to `to` at `now` (the path's presence and crowd sample;
/// the coins).
pub fn on_move(
    instance: &mut Instance,
    session: SessionId,
    from: [f32; 3],
    to: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    super::presence::moved(instance, session, to);
    super::coins::moved(instance, session, from, to, now);
    Vec::new()
}

/// The world's heartbeat at `now`, every tick (the path's crowd; the lair's timers, f18; the
/// shutdown lines). Every tick the lair's first sights settle. On a beat come the path's part
/// and the timers' (with a seat's f4). Then the postpath when the path is done (the lair
/// calls `path::path_met` after `path::heartbeat`), then the shutdown's.
pub fn on_heartbeat(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let mut events = Vec::new();
    // A lair first seen streams its deltaliths.
    for n in super::lair::settle(instance, now) {
        events.extend(super::mods::ground_lair_signs(instance, n, now));
    }
    if super::path::heartbeat(instance, now) {
        events.extend(super::timers::beat(instance, now));
        super::dpd::beat(instance);
        events.extend(super::lair::beat(instance, now));
        events.extend(super::shutdown::beat(instance, now));
    }
    events
}

/// `session`'s client finished its teleport, standing at `at`, at `now` (the path's presence
/// stamp; Under Pressure; the column view's pass).
pub fn on_teleport_finished(
    instance: &mut Instance,
    session: SessionId,
    at: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let _ = (at, now);
    super::presence::teleported(instance, session);
    Vec::new()
}

/// `session`'s player came into tier region `n` at `now` (Under Pressure; the station's 0x37C and
/// laggards).
pub fn on_region_enter(
    instance: &mut Instance,
    session: SessionId,
    n: u32,
    now: Instant,
) -> Vec<Outgoing> {
    let mut events = super::mods::pressure(instance, session, n, now);
    events.extend(super::station::entered(instance, session, n, now));
    events
}

/// `session`'s player joined the world at `now` (the path's presence; the late joiner; the
/// station's f0; the records).
pub fn on_join(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    super::presence::joined(instance, session);
    let mut events = super::mods::joined(instance, session, now);
    events.extend(super::station::joined(instance, session));
    events.extend(super::shutdown::joined(instance, session, now));
    events
}

/// `session`'s player leaves the world at `now`, still in it (the path's presence; the station's
/// f0).
pub fn on_leave(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    super::presence::left(instance, session, now);
    let mut events = super::mods::left(instance, session, now);
    events.extend(super::station::left(instance, session));
    events
}

/// `session`'s player died at `at`, noticed at `now` (the path's presence; the gate, respawn and
/// respawn point are `Instance::respawn`'s and the tick's, `super::death`).
pub fn on_player_death(
    instance: &mut Instance,
    session: SessionId,
    at: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    super::presence::died(instance, session, at, now);
    Vec::new()
}

/// Tier `n` began at `now` (the lair; the mutators; the start room's deltaliths on the ground's
/// slots; the records; the castle plugins' objects).
pub fn on_tier_start(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    super::lair::stand(instance, n);
    super::objects::stand(instance, n);
    let mut events = super::mods::tier_started(instance, n, now);
    events.extend(super::mods::ground_entry_signs(instance, n, now));
    events
}

/// Tier `n`'s path ended at `now`, its record's f1 and f8 set (the presence stamp; the mods; the
/// path rating and the path end's experience).
pub fn on_postpath(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let _ = now;
    super::presence::at_postpath(instance, n);
    let mut events = super::xp::path_end(instance, n);
    events.extend(super::dpd::postpath(instance, n));
    events
}

/// Tier `n`'s boss phase began at `now` (the flask mod; the phase's end rules).
pub fn on_bossphase(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, n, now);
    Vec::new()
}

/// Tier `n`'s boss `boss` was born at `now` (the mutators).
pub fn on_boss_birth(
    instance: &mut Instance,
    n: u32,
    boss: EntityId,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = (n, boss);
    super::mods::boss_born(instance, now)
}

/// Tier `n`'s boss `boss` died at `now` (the chests; the records; the boss rating and DPD; its
/// experience is the kill's, `xp::kill`).
pub fn on_boss_death(
    instance: &mut Instance,
    n: u32,
    boss: EntityId,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = boss;
    // The chest stands in the death's frame, the mutator comes off, and the records'
    // step runs in this tick's `run_due`.
    let mut events = super::chests::boss_died(instance, n, now);
    events.extend(super::mods::boss_died(instance, n, now));
    events.extend(super::dpd::boss_died(instance, n, now));
    events.extend(super::records::boss_died(instance, n, now));
    events
}

/// Tier `n`'s record was appended to 0x3AC f1 at `now` (the records; the seats' copies are
/// `dpd::carried`).
pub fn on_record_appended(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, n, now);
    Vec::new()
}

/// The device `entity` was sent to `session`'s client for the first time, by the column view or as
/// made in view (the lair's T.f5 and the lazy lair). It runs after the send's events, in the same
/// tick (a join's at the next, after the host's `show_mobs` sent them).
pub fn first_sent(instance: &mut Instance, entity: EntityId, session: SessionId) -> Vec<Outgoing> {
    super::lair::first_sent(instance, entity, session);
    Vec::new()
}

/// The device `entity` went to `session`'s client at `now` from a column that slept. It goes in
/// the woken form, or in the awake form as the player's arrival column at a join or a teleport.
/// The checkpoint's 0x3BC f1 and 0xCE text are reset in that send. An update 0.03-1.13 s later on
/// `later` restores them (the join's +1.40 s).
pub fn woken_sent(
    instance: &mut Instance,
    entity: EntityId,
    session: SessionId,
    now: Instant,
) -> Vec<Outgoing> {
    super::checkpoint::woken(instance, entity, session, now);
    Vec::new()
}

/// The parts the column view's send of the device `entity` carries after its 0x00, in wire order.
/// They are those of the module that runs its kind, from its state. The checkpoint and monolith,
/// the controller and triggers, the station and portal, and the deltaliths each add their kind's
/// arm. So do the chests, the crafting stations and the plugins' chests.
pub fn view_parts(instance: &Instance, entity: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let mut parts = super::checkpoint::view_parts(instance, entity, awake, woke);
    parts.extend(super::monolith::view_parts(instance, entity, awake, woke));
    parts.extend(super::mods::view_parts(instance, entity));
    parts.extend(super::lair::view_parts(instance, entity, awake, woke));
    parts.extend(super::chests::view_parts(instance, entity));
    parts.extend(super::objects::view_parts(instance, entity));
    parts.extend(super::station::view_parts(instance, entity));
    parts
}

/// Where `session`'s player stands.
fn position_of(instance: &Instance, session: SessionId) -> Option<[f32; 3]> {
    (instance.sim.players.get(&session)).map(|player| player.position.to_array())
}

/// `session`'s player stood at `from` before a move at `now`: [`on_move`], then
/// [`on_region_enter`] when its region changed. Nothing outside a delve's world.
pub(crate) fn moved(
    instance: &mut Instance,
    session: SessionId,
    from: Option<[f32; 3]>,
    now: Instant,
) -> Vec<Outgoing> {
    if instance.delve.is_none() {
        return Vec::new();
    }
    let Some(to) = position_of(instance, session) else {
        return Vec::new();
    };
    let mut events = on_move(instance, session, from.unwrap_or(to), to, now);
    events.extend(entered(instance, session, to, now));
    events
}

/// `session`'s client finished its teleport at `now`: [`on_teleport_finished`] where its player
/// stands, [`on_region_enter`] as for a move, then the column view's pass at once
/// ([`Instance::view_arrived`]). Nothing outside a delve's world.
pub(crate) fn teleported(
    instance: &mut Instance,
    session: SessionId,
    now: Instant,
) -> Vec<Outgoing> {
    if instance.delve.is_none() {
        return Vec::new();
    }
    let Some(at) = position_of(instance, session) else {
        return Vec::new();
    };
    let mut events = on_teleport_finished(instance, session, at, now);
    events.extend(entered(instance, session, at, now));
    events.extend(instance.view_arrived(session, now));
    events
}

/// [`on_region_enter`] when `session`'s player, standing at `at`, is in another region than it
/// was (or in its first); also the station's server-side teleports.
pub(super) fn entered(
    instance: &mut Instance,
    session: SessionId,
    at: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    let n = region_of(at[0]);
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    if delve.regions.insert(session, n) == Some(n) {
        return Vec::new();
    }
    on_region_enter(instance, session, n, now)
}

/// [`on_join`] of `session` at `now`; nothing outside a delve's world.
pub(crate) fn joined(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    if instance.delve.is_none() {
        return Vec::new();
    }
    on_join(instance, session, now)
}

/// [`on_leave`] of `session` at `now`, then everything its client holds sent as gone unless its
/// transfer did so already ([`Instance::view_left`]), and what the delve keeps of it forgotten;
/// nothing outside a delve's world.
pub(crate) fn leaving(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    if instance.delve.is_none() {
        return Vec::new();
    }
    let mut events = on_leave(instance, session, now);
    events.extend(instance.view_left(session, now));
    if let Some(delve) = instance.delve.as_mut() {
        delve.sent.retain(|&(_, to)| to != session);
        delve.regions.remove(&session);
    }
    events
}

/// [`on_interact`] of `session` with `entity`, its request `seq`, at `now`: `None` when `entity`
/// is no delve device, whose interaction is the world's own.
pub(crate) fn interacted(
    instance: &mut Instance,
    session: SessionId,
    entity: EntityId,
    seq: i64,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    let device = instance
        .delve
        .as_ref()
        .and(instance.sim.ents.device.get(&entity))?;
    // The storage chest, the stations and the forge are the host's.
    if device.kind.hosted() {
        return None;
    }
    Some(on_interact(instance, session, entity, seq, now))
}

/// The delve's part of the world's tick at `now`. First the device hits and player deaths noted
/// since the last ([`on_prop_hit`], [`on_player_death`]). Then the dead whose gate opened back
/// (`death::tick`) and the delayed steps due (`run_due`). Then the room members gone without a
/// death (`rooms::gone`) and the heartbeat ([`on_heartbeat`]). Last, the 0x3AC model's flush
/// ([`flush_service`]). Outside a delve's world it only lets the notes go.
pub(crate) fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let hits = std::mem::take(&mut instance.sim.device_hits);
    let deaths = std::mem::take(&mut instance.sim.player_deaths);
    if instance.delve.is_none() {
        return Vec::new();
    }
    let mut events = Vec::new();
    for hit in hits {
        events.extend(on_prop_hit(
            instance,
            hit.prop,
            hit.attacker,
            hit.amount,
            hit.at,
        ));
    }
    for (session, at) in deaths {
        events.extend(on_player_death(instance, session, at, now));
    }
    events.extend(super::death::tick(instance, now));
    events.extend(super::mods::bear_summons(instance, now));
    events.extend(run_due(instance, now));
    events.extend(super::rooms::gone(instance, now));
    events.extend(on_heartbeat(instance, now));
    events.extend(flush_service(instance));
    events
}

/// The delayed steps due at `now` ([`super::later`]), each by its arm of `step`.
pub(crate) fn run_due(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let due = delve.later_mut().take_due(now);
    due.into_iter()
        .flat_map(|what| step(instance, what, now))
        .collect()
}

/// One delayed step: its module's arm (each module adds its [`What`] variant and its arm here).
fn step(instance: &mut Instance, what: What, now: Instant) -> Vec<Outgoing> {
    match what {
        What::Path(step) => super::path::step(instance, step, now),
        What::Mods(step) => super::mods::step(instance, step, now),
        What::Records(step) => super::records::step(instance, step, now),
        What::Lair(step) => super::lair::step(instance, step, now),
        What::Loot(step) => super::chests::step(instance, step, now),
        What::Station(step) => super::station::step(instance, step, now),
    }
}

/// What changed of the 0x3AC model since its last flush, as its deltas to every player of the
/// world ([`super::service::DelveService::take_deltas`]).
pub fn flush_service(instance: &mut Instance) -> Vec<Outgoing> {
    if instance.sim.players.is_empty() {
        return Vec::new();
    }
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let deltas = delve.service_mut().take_deltas();
    let events = deltas
        .into_iter()
        .map(|delta| WorldEvent::Delve(DelveEvent::Service(delta)));
    events.flat_map(|event| instance.to_all(&event)).collect()
}
