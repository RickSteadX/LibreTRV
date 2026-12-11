//! The delve hooks the simulation calls, one signature each, every one pushing `Outgoing` (D0b;
//! plan §1.5).
//!
//! Each hook takes the world's [`Instance`] (its sim and its [`super::Delve`]) and returns what
//! it tells, in order, into the world's one output: a frame's existing events first, then the
//! hook's. The stubs here push nothing; each user adds its call to the hook's body. Outside a
//! delve's world the drivers call none of them.
//!
//! | hook | called from |
//! |---|---|
//! | [`on_mob_death`] | `Registry::settle_deaths`, after the kill path's own events |
//! | [`on_prop_hit`] | `Sim::land` notes a player's hit on a device (`Sim::device_hits`); the tick runs it (`tick`) |
//! | [`on_interact`] | trvd's `BeginOrQueueInteraction` route, `Registry::delve_interaction` |
//! | [`on_move`] | `Registry::move_player` and `move_player_at` (`moved`) |
//! | [`on_heartbeat`] | `Registry::tick` (`tick`), after the delayed steps (`run_due`) |
//! | [`on_teleport_finished`] | trvd's `FinishTeleport`, `Registry::teleport_finished` (`teleported`) |
//! | [`on_region_enter`] | `moved` and `teleported`, when floor(x / 832) changes |
//! | [`on_join`], [`on_leave`] | `Registry::join`, `Registry::leave` (before the player goes) |
//! | [`on_player_death`] | `Sim::fell` notes a player's death; the tick runs it (`tick`) |
//! | the phase hooks | the phase machine (D3a, D3b, D4) |
//! | [`first_sent`], [`woken_sent`] | the column view (D9, `instance::sight`): a device's first send to a client, each send after its column slept |
//!
//! [`view_parts`] is no hook but the owners' side of the column view: the parts a device's sends
//! carry, from its state.
//!
//! The tick ends by flushing the 0x3AC model ([`flush_service`]): what the hooks changed of it goes
//! out as its deltas, to every player of the world.

use std::time::Instant;

use super::events::{DelveEvent, Part};
use super::later::What;
use super::types::region_of;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;

/// The mob `mob` died, `killer`'s player credited (`None` for a trap's or a mob's), at `now`
/// (D3a room clear and credit; D3b boss death; D6a path drops).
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
/// (a chest's loss a hit; 0 for a device no hit breaks) (D3b: trigger #2).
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
/// (D3a monolith, checkpoint; D3b trigger #2; D4 station, portal; D10 stations). A device no part
/// serves, the cannot-advance sign among them, has its begin cancelled as trvd cancels any
/// entity's it does not serve: `CancelInteractionRPC (seq)` to the player and those who see it
/// (ours, the world host's rule; docs/research/s7-net-events.md, "Interaction plumbing"). The sign holds no function
/// component, only its hover text 0xCE (FACT, the install's prefab), and no capture used one
/// (OBSERVED run 3), so what the official server answered is UNKNOWN.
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

/// `session`'s player moved from `from` to `to` at `now` (D3a presence and crowd sample; D6b
/// coins).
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

/// The world's heartbeat at `now`, every tick (D3a crowd; D3b timers, f18; D3c shutdown lines):
/// every tick the lair's first sights settle; on a beat the path's part, the timers' (with a
/// seat's f4, D3c), the postpath when the path is done (D3b calls `path::path_met` after
/// `path::heartbeat`), then the shutdown's.
pub fn on_heartbeat(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let mut events = Vec::new();
    // A lair first seen streams its deltaliths (D10).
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

/// `session`'s client finished its teleport, standing at `at`, at `now` (D3a presence stamp;
/// D5b Under Pressure; D9 pass).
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

/// `session`'s player came into tier region `n` at `now` (D5b Under Pressure; D4 0x37C, laggards).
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

/// `session`'s player joined the world at `now` (D3a presence; D3c late joiner; D4 station f0;
/// D6c).
pub fn on_join(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    super::presence::joined(instance, session);
    let mut events = super::mods::joined(instance, session, now);
    events.extend(super::station::joined(instance, session));
    events.extend(super::shutdown::joined(instance, session, now));
    events
}

/// `session`'s player leaves the world at `now`, still in it (D3a presence; D4 station f0).
pub fn on_leave(instance: &mut Instance, session: SessionId, now: Instant) -> Vec<Outgoing> {
    super::presence::left(instance, session, now);
    let mut events = super::mods::left(instance, session, now);
    events.extend(super::station::left(instance, session));
    events
}

/// `session`'s player died at `at`, noticed at `now` (D3a presence; D3c's gate, respawn and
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

/// Tier `n` began at `now` (D3b lair; D5b mutators; D10 the start room's deltaliths on the
/// ground's slots; D6c; the castle plugins' objects, D1c's).
pub fn on_tier_start(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    super::lair::stand(instance, n);
    super::objects::stand(instance, n);
    let mut events = super::mods::tier_started(instance, n, now);
    events.extend(super::mods::ground_entry_signs(instance, n, now));
    events
}

/// Tier `n`'s path ended at `now`, its record's f1 and f8 set (D3a presence stamp; D5b; D3c path
/// rating and the path end's experience).
pub fn on_postpath(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let _ = now;
    super::presence::at_postpath(instance, n);
    let mut events = super::xp::path_end(instance, n);
    events.extend(super::dpd::postpath(instance, n));
    events
}

/// Tier `n`'s boss phase began at `now` (D5b flask; D3c).
pub fn on_bossphase(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, n, now);
    Vec::new()
}

/// Tier `n`'s boss `boss` was born at `now` (D5b mutators).
pub fn on_boss_birth(
    instance: &mut Instance,
    n: u32,
    boss: EntityId,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = (n, boss);
    super::mods::boss_born(instance, now)
}

/// Tier `n`'s boss `boss` died at `now` (D6a chests; D6c records; D3c boss rating and DPD; its
/// experience is the kill's, `xp::kill`).
pub fn on_boss_death(
    instance: &mut Instance,
    n: u32,
    boss: EntityId,
    now: Instant,
) -> Vec<Outgoing> {
    let _ = boss;
    // The chest stands in the death's frame (D6a), the mutator comes off (D5b), and the records'
    // step runs in this tick's `run_due` (D6c).
    let mut events = super::chests::boss_died(instance, n, now);
    events.extend(super::mods::boss_died(instance, n, now));
    events.extend(super::dpd::boss_died(instance, n, now));
    events.extend(super::records::boss_died(instance, n, now));
    events
}

/// Tier `n`'s record was appended to 0x3AC f1 at `now` (D6c; D3c's copies are `dpd::carried`).
pub fn on_record_appended(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let _ = (instance, n, now);
    Vec::new()
}

/// The device `entity` was sent to `session`'s client for the first time, by the column view or as
/// made in view (D3b: T.f5 and the lazy lair). It runs after the send's events, in the same tick
/// (a join's at the next, after the host's `show_mobs` sent them).
pub fn first_sent(instance: &mut Instance, entity: EntityId, session: SessionId) -> Vec<Outgoing> {
    super::lair::first_sent(instance, entity, session);
    Vec::new()
}

/// The device `entity` went to `session`'s client at `now` from a column that slept: in the woken
/// form, or in the awake form as the player's arrival column at a join or a teleport (D3a: the
/// checkpoint's 0x3BC f1 and 0xCE text, reset in that send, restored by an update 0.03-1.13 s
/// later on `later`, gap-2-9 §5.4; the join's +1.40 s). It runs after the column's sends, a join's
/// at the next tick.
pub fn woken_sent(
    instance: &mut Instance,
    entity: EntityId,
    session: SessionId,
    now: Instant,
) -> Vec<Outgoing> {
    super::checkpoint::woken(instance, entity, session, now);
    Vec::new()
}

/// The parts the column view's send of the device `entity` carries after its 0x00, in wire order:
/// its owner's, from its state (D3a checkpoint and monolith, D3b controller and triggers, D4
/// station and portal, D5b deltaliths, D6a chests, D10 stations, the plugins' chests each add
/// their kind's arm).
/// `awake` for the awake form, whose extra default fields the owner adds too (gap-2-9 §5.3: the
/// checkpoint's and monolith's 0x52 f2 4, the controller's 0xC0 f13 false and 0xEE f3). `woke`
/// when its column slept (every woken send, and the arrival column's awake one, §5.4): the
/// checkpoint's 0x3BC s1 f1 false and 0xCE f1 `$DelveCheckpoint_Text` (restored by its
/// [`woken_sent`]); a cleared monolith's beam back only with view.yaml's `wake_restores_beam`
/// (§3 Q9).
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
/// was (or in its first); also D4's server-side teleports.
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

/// [`on_leave`] of `session` at `now`, then everything its client holds told gone to it unless its
/// transfer told it already ([`Instance::view_left`]), and what the delve keeps of it forgotten;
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
    // The storage chest, the stations and the forge are the host's (D10).
    if device.kind.hosted() {
        return None;
    }
    Some(on_interact(instance, session, entity, seq, now))
}

/// The delve's part of the world's tick at `now`: the device hits and player deaths noted since
/// the last ([`on_prop_hit`], [`on_player_death`]), the dead whose gate opened back
/// (`death::tick`), the delayed steps due (`run_due`), the room members gone without a death
/// (`rooms::gone`), the heartbeat ([`on_heartbeat`]), then the 0x3AC model's flush
/// ([`flush_service`]). Outside a
/// delve's world it only lets the notes go.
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

/// The delayed steps due at `now` ([`super::later`]), each by its unit's arm of `step`.
pub(crate) fn run_due(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let due = delve.later_mut().take_due(now);
    due.into_iter()
        .flat_map(|what| step(instance, what, now))
        .collect()
}

/// One delayed step: its unit's arm (each unit adds its [`What`] variant and its arm here).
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
/// world ([`super::service::DelveService::take_deltas`]). With no player in the world it waits:
/// the first to join holds the entry's values and takes what changed since (D3a: tier 0's start
/// comes before anyone).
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
