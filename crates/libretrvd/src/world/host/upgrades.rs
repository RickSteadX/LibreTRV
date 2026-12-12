//! The hub upgrade stations' calls (G9a): `UpgradeItem` of four parameters at the Module Forge
//! and the Companion Trainer (stations 6 and 5), and the `ResetUpgradeSlot` that follows. Never
//! `forge.rs`'s: an item in another container, and a reset with no upgrade of ours shown, are not
//! handled and go on to the gear forge's path.
//!
//! libretrv-world checks and does the upgrade at once ([`stations::upgrade`]); its answer goes
//! out `upgrade.answer_ms` later (data/geode/stations.yaml, OBSERVED 131 ms) in one frame: the
//! mastery both tracks pay (`GrantExperience` on 0x1C4 and 0x360, under the source the file names
//! and detail the item's level, each track's points its own table's; `ApplyLevelUpEffects` for a
//! level gained; the tracks' updates), the bags' changes (the costs, the item's 0x370 field 1),
//! and the player's 0x372 `{0: slot}`, the slot just upgraded, which its world mates are shown too
//! (OBSERVED: three others' upgrades at the forge were seen). A refusal is counted and answers
//! nothing. The player's own `ResetUpgradeSlot` then clears it to −1, `upgrade.ack_clear_ms`
//! later (OBSERVED 126 ms), for the player and its mates; the client repeats the reset until it
//! sees −1, and the repeats are swallowed. A reset naming another player's entity, which a client
//! sends while it sees that player's slot set, is not answered (game.rs). Several messages go in
//! the frame where the official server sent one own update (ours).
//!
//! Each upgrade is told to the stations' outbox as a [`CaveEvent`] (`ModuleUpgraded`,
//! `CompanionTrained`: the item's prefab and its level), which [`Upgrades::take_events`] empties,
//! as a cave's outbox is (G12). The node's mods go on at the module's next bind (G8a).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_entity::{Delta, UpdateBuilder, Val};
use libretrv_store::Store;
use libretrv_world::SessionId;
use libretrv_world::geode::stations::{self, Done, StationsData, UpgradeAsk, Upgraded};
use libretrv_world::geode::{CaveEvent, GeodeData};
use libretrv_world::inventory::ContainerKind;
use libretrv_world::progress::Track;
use tracing::debug;

use super::geode::Route;
use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::net_event::UPGRADE_SLOT_WIRE;

/// `UpgradeItem (int slot, int container, string node, i64 station)` (modules-suit §8; OBSERVED
/// `(8, 442, 'vacuum_04', 150)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModuleUpgrade {
    /// The item's slot.
    pub(crate) slot: i64,
    /// Its container.
    pub(crate) container: i64,
    /// The upgrade tree's node.
    pub(crate) node: String,
    /// The station.
    pub(crate) station: i64,
}

/// The stations' upgrades under way (module docs), on the world host.
#[derive(Debug, Default)]
pub(crate) struct Upgrades {
    /// What is due, and when, in the order asked.
    due: Vec<(Instant, SessionId, Due)>,
    /// The slot each player's 0x372 shows since an upgrade's answer, until its reset clears it.
    shown: BTreeMap<SessionId, i64>,
    /// The upgrades done, in order, for G12.
    events: Vec<(SessionId, CaveEvent)>,
}

/// What an [`Upgrades`] entry sends when it is due.
#[derive(Debug)]
enum Due {
    /// An upgrade's answer, the slot it upgraded and what it did.
    Answer { slot: i64, done: Done },
    /// A reset's clear.
    Clear,
}

impl Upgrades {
    /// The upgrades done since the last call, in order (module docs).
    #[cfg_attr(not(test), allow(dead_code, reason = "G12 empties it"))]
    pub(crate) fn take_events(&mut self) -> Vec<(SessionId, CaveEvent)> {
        std::mem::take(&mut self.events)
    }
}

/// stations.yaml.
fn data() -> &'static StationsData {
    &GeodeData::builtin().stations
}

/// `session`'s `request` at `now` (module docs): handled for an item of the stations' containers.
pub(crate) fn module_upgrade(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    request: &ModuleUpgrade,
    now: Instant,
) -> Route<()> {
    let _ = store;
    let container = u32::try_from(request.container).ok();
    let container = container.and_then(ContainerKind::from_index);
    if !container.is_some_and(|kind| stations::CONTAINERS.contains(&kind)) {
        return Route::NotHandled;
    }
    let station = world.station_at(session, request.station);
    let station = station.and_then(|(at, station)| Some((at, station.upgrades?.kind)));
    let ask = UpgradeAsk {
        slot: request.slot,
        container: request.container,
        node: &request.node,
        station,
    };
    match stations::upgrade(&mut world.registry, session, &ask) {
        Ok(Some(done)) => {
            let at = now + Duration::from_millis(data().upgrade.answer_ms);
            let answer = Due::Answer {
                slot: request.slot,
                done,
            };
            world.upgrades.due.push((at, session, answer));
        }
        Ok(None) => debug!(session = %session, "an upgrade at no station of the item; ignored"),
        Err(refusal) => {
            debug!(session = %session, %refusal, "an upgrade refused");
            world.count_refused(&refusal);
        }
    }
    Route::Handled(())
}

/// `session`'s own `ResetUpgradeSlot ()` at `now` (module docs): handled while an upgrade of ours
/// is shown in its slot.
pub(crate) fn reset_slot(
    world: &mut WorldHost,
    store: &mut Store,
    session: SessionId,
    now: Instant,
) -> Route<()> {
    let _ = store;
    if !world.upgrades.shown.contains_key(&session) {
        return Route::NotHandled;
    }
    let due = &world.upgrades.due;
    let clearing = (due.iter()).any(|(_, to, due)| *to == session && matches!(due, Due::Clear));
    if !clearing {
        let at = now + Duration::from_millis(data().upgrade.ack_clear_ms);
        world.upgrades.due.push((at, session, Due::Clear));
    }
    Route::Handled(())
}

/// Sends what is due by `now`, each tick (module docs).
pub(crate) fn follow(world: &mut WorldHost, store: &mut Store, now: Instant) {
    let members = &world.members;
    world
        .upgrades
        .shown
        .retain(|session, _| members.contains_key(session));
    if world.upgrades.due.is_empty() {
        return;
    }
    let all = std::mem::take(&mut world.upgrades.due);
    let (due, later): (Vec<_>, Vec<_>) = all.into_iter().partition(|(at, ..)| *at <= now);
    world.upgrades.due = later;
    for (_, session, due) in due {
        match due {
            Due::Answer { slot, done } => answer(world, store, session, slot, done),
            Due::Clear => clear(world, session),
        }
    }
}

/// An upgrade's answer to `session`'s player, in one frame (module docs).
fn answer(world: &mut WorldHost, store: &mut Store, session: SessionId, slot: i64, done: Done) {
    let Some(entity) = world.members.get(&session).map(|member| member.entity.0) else {
        return;
    };
    let content = Arc::clone(world.registry.content());
    let (source, slowdown) = (
        data().upgrade.mastery_source,
        content.data.tuning().mastery.slowdown,
    );
    world.end_pass();
    world.pass = Some(BTreeMap::new());
    for track in [Track::Trv, Track::Geode] {
        let grant = track
            .table(&content)
            .grant(source, done.level.into(), "", 1.0, slowdown);
        world.earn_track(store, session, track, &Vec::from_iter(grant));
    }
    world.route(done.events, None);
    let shown = [slot_update(entity, slot)];
    world.deliver_frame(session, shown.to_vec(), Delivery::Reliable);
    world.deliver_to_mates(session, &shown, Delivery::Reliable);
    world.end_pass();
    world.upgrades.shown.insert(session, slot);
    let event = match done.what {
        Upgraded::Module => CaveEvent::ModuleUpgraded {
            module: done.prefab,
            level: done.level,
        },
        Upgraded::Companion => CaveEvent::CompanionTrained {
            key: done.prefab,
            level: done.level,
        },
    };
    world.upgrades.events.push((session, event));
}

/// A reset's clear of `session`'s player's slot, to it and its mates (module docs).
fn clear(world: &mut WorldHost, session: SessionId) {
    if world.upgrades.shown.remove(&session).is_none() {
        return;
    }
    let Some(entity) = world.members.get(&session).map(|member| member.entity.0) else {
        return;
    };
    let cleared = [slot_update(entity, -1)];
    world.deliver_frame(session, cleared.to_vec(), Delivery::Reliable);
    world.deliver_to_mates(session, &cleared, Delivery::Reliable);
}

/// The update of `entity`'s 0x372 to `slot`.
fn slot_update(entity: u64, slot: i64) -> RawMessage {
    let mut delta = Delta::new(UPGRADE_SLOT_WIRE).expect("0x372 is in the component schema");
    delta.set(0, Val::Int(slot)).expect("0x372 f0 is an int");
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    protocol::entity_update(entity, &[run.bytes()])
}
