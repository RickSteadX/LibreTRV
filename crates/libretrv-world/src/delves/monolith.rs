//! Monolith tiers (D3a; gap-2-10 §4.1, gap-2-9 §5.4, gap-2-12 §1.4).
//!
//! - A monolith room's mobs are not born at the tier's start. Its monolith stands on a tag-16
//!   slot of the room (`stand`), sent by the column view: 0x3C0 s1 {f0 false, f1
//!   `$DelvePathCreature_X`, f2 `$DelveCreatureMod_Y`, f3 ""}, 0x52 f2 4 in the awake form, and
//!   the 0x2C beam ([`view_parts`]).
//! - A player's `BeginOrQueueInteraction` (`interact`) wakes it 85-129 ms later (`wake`), in
//!   one frame: the room's pack born in the asset form on the homes drawn at the tier start
//!   (`births::spawn`), then each one's activation, then the monolith's update 0x3C0 {f0 true} +
//!   0x2C {f0 ""}. The next frame each takes the player that woke it (`aggro`).
//! - The pack's last death clears the room ([`super::rooms`]): f11 − 1, the god strike at the
//!   monolith's cell.
//! - Later sends keep 0x3C0 f0 true. A woken one brings the beam back only with view.yaml's
//!   `wake_restores_beam` (the official bug, §3 Q9; ours fixes it).

use std::time::Instant;

use super::DelveData;
use super::births::{self, Birth};
use super::devices::{DelveDevice, DeviceKind, DeviceState};
use super::events::{DelveEvent, Part};
use super::path::{self, PathPart, PathStep};
use super::types::SpawnForm;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::mobs::MobState;

/// A monolith's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MonolithState {
    /// Its room, k.
    pub room: usize,
    /// 0x3C0 f1, its room's `$DelvePathCreature_` key.
    pub creature: String,
    /// 0x3C0 f2, its room's `$DelveCreatureMod_` key.
    pub modifier: String,
    /// Where its pack is born, drawn at the tier's start.
    pub pack: Vec<[i32; 3]>,
    /// Whether a use woke it (0x3C0 f0).
    pub done: bool,
    /// Whether a use's reply is due.
    pub waking: bool,
}

/// Tier `n`'s monolith of room `room` stands on the slot `slot`, its pack to be born at
/// `pack`.
pub(crate) fn stand(
    instance: &mut Instance,
    n: u32,
    room: usize,
    slot: [i32; 3],
    pack: Vec<[i32; 3]>,
) {
    let data = &DelveData::builtin().path.monolith;
    let rooms = instance
        .delve()
        .map(|delve| &delve.service().state().rooms.rooms);
    let keys = rooms.and_then(|rooms| rooms.get(room));
    let (creature, modifier) = keys.map_or_else(Default::default, |row| {
        (row.creature.clone(), row.modifier.clone())
    });
    let state = MonolithState {
        room,
        creature,
        modifier,
        pack,
        ..MonolithState::default()
    };
    let at = [0, 1, 2].map(|i| slot[i] as f32 + data.offset[i]);
    let device = DelveDevice::new(DeviceKind::Monolith, data.prefab.clone(), n);
    let id = path::place(instance, device, DeviceState::Monolith(state), at);
    let tier = (instance.delve.as_mut()).and_then(|delve| delve.path.tiers.get_mut(&n));
    if let Some(slot) = tier.and_then(|tier| tier.rooms.get_mut(room)) {
        slot.monolith = Some(id);
    }
}

/// The monolith `id`'s state, if it is one.
fn state_of(instance: &Instance, id: EntityId) -> Option<&MonolithState> {
    match &instance.sim.ents.device.get(&id)?.state {
        DeviceState::Monolith(state) => Some(state),
        _ => None,
    }
}

/// The monolith `id`'s state, to change.
fn state_mut(instance: &mut Instance, id: EntityId) -> Option<&mut MonolithState> {
    match &mut instance.sim.ents.device.get_mut(&id)?.state {
        DeviceState::Monolith(state) => Some(state),
        _ => None,
    }
}

/// The parts of the monolith `id`'s send (module docs); none for another entity.
#[must_use]
pub fn view_parts(instance: &Instance, id: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let Some(state) = state_of(instance, id) else {
        return Vec::new();
    };
    let data = DelveData::builtin();
    let keys = Some((state.creature.clone(), state.modifier.clone()));
    let mut parts = vec![Part::Path(PathPart::Monolith {
        done: state.done,
        keys,
    })];
    if awake {
        parts.push(Part::Path(PathPart::Animation(
            data.path.monolith.animation_awake,
        )));
    }
    let lit = !state.done || (woke && data.view.wake_restores_beam);
    let beam = if lit {
        data.path.monolith.beam.clone()
    } else {
        String::new()
    };
    parts.push(Part::Path(PathPart::Beam(beam)));
    parts
}

/// `session`'s use of the monolith `id` at `now`: its reply waits 85-129 ms (module docs);
/// nothing more for one woken or waking; `None` when `id` is no monolith.
pub(crate) fn interact(
    instance: &mut Instance,
    session: SessionId,
    id: EntityId,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    let state = state_mut(instance, id)?;
    if state.done || state.waking {
        return Some(Vec::new());
    }
    state.waking = true;
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    let range = DelveData::builtin().path.monolith.reply_ms;
    let wait = path::delay(path::draw(seed, &[id.0, session.0, 6]), range);
    let step = PathStep::Wake {
        monolith: id,
        session,
    };
    path::later(instance, now + wait, step);
    Some(Vec::new())
}

/// The monolith `id` wakes at `now` for `session`'s use (module docs).
pub(crate) fn wake(
    instance: &mut Instance,
    id: EntityId,
    session: SessionId,
    now: Instant,
) -> Vec<Outgoing> {
    let data = DelveData::builtin();
    let Some((_, tier)) = path::device_of(instance, id) else {
        return Vec::new();
    };
    let Some(state) = state_mut(instance, id) else {
        return Vec::new();
    };
    if state.done {
        return Vec::new();
    }
    (state.done, state.waking) = (true, false);
    let (room, pack) = (state.room, state.pack.clone());
    let plan = super::plan::plan_of(instance, tier);
    let birth = plan.and_then(|plan| Birth::path(&data.plan, &plan, room));
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    let mut events = Vec::new();
    let mut mobs = Vec::new();
    if let Some(birth) = &birth {
        for (i, home) in pack.iter().enumerate() {
            let yaw = path::yaw_of(path::draw(seed, &[id.0, i as u64, 7]));
            let at = home.map(|v| v as f32);
            let (mob, told) = births::spawn(instance, birth, at, yaw, SpawnForm::Asset, now);
            events.extend(told);
            super::rooms::join(instance, mob, tier, room, &birth.prefab);
            mobs.push(mob);
        }
    }
    for &mob in &mobs {
        events.extend(path::activated(instance, mob));
    }
    let parts = vec![
        Part::Path(PathPart::Monolith {
            done: true,
            keys: None,
        }),
        Part::Path(PathPart::Beam(String::new())),
    ];
    let update = WorldEvent::Delve(DelveEvent::DeviceUpdate { entity: id, parts });
    events.extend(instance.sim.to_all(&update));
    let target = (instance.sim.players.get(&session)).map(|player| player.entity);
    if let Some(target) = target {
        path::later(instance, now, PathStep::Aggro { mobs, target });
    }
    events
}

/// A woken pack's next frame at `now`: each of `mobs` still alive takes `target` (its chase,
/// 0x56 f8 and f18, 0x76 in its attack state).
pub(crate) fn aggro(
    instance: &mut Instance,
    mobs: &[EntityId],
    target: EntityId,
    now: Instant,
) -> Vec<Outgoing> {
    let mut events = Vec::new();
    for &mob in mobs {
        if instance.sim.ents.dead(mob) {
            continue;
        }
        let Some(mind) = instance.sim.ents.brain.get_mut(&mob) else {
            continue;
        };
        if !mind.ai.provoke(target, now) {
            continue;
        }
        let mut event = WorldEvent::MobState {
            mob,
            state: MobState::Chase { target },
        };
        mind.sheet.follow(&mut event);
        events.extend(instance.sim.to_all(&event));
    }
    events
}
