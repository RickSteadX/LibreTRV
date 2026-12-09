//! The tier checkpoint (D3a; gap-1-10 §2, gap-2-4 §4, gap-2-9 §5.4).
//!
//! - It stands at the start's tag-14 cell + (0.5, 0, 0.5) facing 180° (`stand`), sent by the
//!   column view: 0x3BC s1 {f0 active, f1 its first tick seen}, 0x52 f2 4 in the awake form,
//!   0xCE {f0 `$DelveCheckpoint_Title`, f1 the text} ([`view_parts`]).
//! - A woken send carries f1 false and `$DelveCheckpoint_Text`; 0.03-1.13 s later an update to
//!   that client restores f1 true and `_Inactive` or `_Active` (`woken`, `restore`).
//! - The tier's first clear activates it 0.24-1.25 s later (`cleared`, `activate`): f0 true
//!   and `_Active` to each client shown it (f1 too where its restore is still due). It never
//!   deactivates.
//! - A use (`interact`) before any clear tells `$DelveCheckpoint_NotSet` (a system LOC);
//!   after one, the next frame moves the player to the highest cleared room's tag-15 cell +
//!   (0.5, 0, 0.5) facing π/2: `TeleportTo` (`teleport`), the client's FinishTeleport after.

use std::collections::BTreeMap;
use std::time::Instant;

use super::DelveData;
use super::devices::{DelveDevice, DeviceKind, DeviceState};
use super::events::{DelveEvent, Part};
use super::path::{self, PathPart, PathStep};
use super::refusal::Refusal;
use crate::Position;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;

/// The LOC's field 3 of a system line (OBSERVED −65536).
const SYSTEM_LINE: i32 = -65536;

/// A checkpoint's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckpointState {
    /// 0x3BC s1 f0: activated by its tier's first clear.
    pub active: bool,
    /// Per client shown it, whether it holds f1 true (its restore after a woken send done).
    pub ticked: BTreeMap<SessionId, bool>,
}

/// Tier `n`'s checkpoint stands on the start's tag-14 cell `cell` (module docs).
pub(crate) fn stand(instance: &mut Instance, n: u32, cell: [i32; 3]) {
    let data = &DelveData::builtin().path.checkpoint;
    let at = [0, 1, 2].map(|i| cell[i] as f32 + data.offset[i]);
    let device = DelveDevice::new(DeviceKind::Checkpoint, data.prefab.clone(), n).facing(data.yaw);
    let state = DeviceState::Checkpoint(CheckpointState::default());
    let id = path::place(instance, device, state, at);
    if let Some(tier) = (instance.delve.as_mut()).and_then(|delve| delve.path.tiers.get_mut(&n)) {
        tier.checkpoint = Some(id);
    }
}

/// The checkpoint `id`'s state, if it is one.
fn state_of(instance: &Instance, id: EntityId) -> Option<&CheckpointState> {
    match &instance.sim.ents.device.get(&id)?.state {
        DeviceState::Checkpoint(state) => Some(state),
        _ => None,
    }
}

/// The checkpoint `id`'s state, to change.
fn state_mut(instance: &mut Instance, id: EntityId) -> Option<&mut CheckpointState> {
    match &mut instance.sim.ents.device.get_mut(&id)?.state {
        DeviceState::Checkpoint(state) => Some(state),
        _ => None,
    }
}

/// The text its sign shows: `$DelveCheckpoint_Text` before its first tick seen, then `_Active` or
/// `_Inactive`.
fn text(active: bool, ticked: bool) -> String {
    let data = &DelveData::builtin().path.checkpoint;
    let key = match (ticked, active) {
        (false, _) => &data.text,
        (true, true) => &data.active,
        (true, false) => &data.inactive,
    };
    key.clone()
}

/// The parts of the checkpoint `id`'s send (module docs); none for another entity.
#[must_use]
pub fn view_parts(instance: &Instance, id: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let Some(state) = state_of(instance, id) else {
        return Vec::new();
    };
    let data = &DelveData::builtin().path.checkpoint;
    let ticked = !woke;
    let mut parts = vec![Part::Path(PathPart::Checkpoint {
        active: Some(state.active),
        ticked: Some(ticked),
    })];
    if awake {
        parts.push(Part::Path(PathPart::Animation(data.animation_awake)));
    }
    parts.push(Part::Path(PathPart::Sign {
        title: Some(data.title.clone()),
        text: text(state.active, ticked),
    }));
    parts
}

/// The checkpoint `id` went to `session` from a column that slept at `now`: its restore waits
/// 0.03-1.13 s (module docs). Nothing for another entity.
pub(crate) fn woken(instance: &mut Instance, id: EntityId, session: SessionId, now: Instant) {
    let Some(state) = state_mut(instance, id) else {
        return;
    };
    state.ticked.insert(session, false);
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    let range = DelveData::builtin().path.checkpoint.restore_ms;
    let wait = path::delay(path::draw(seed, &[id.0, session.0, 4]), range);
    let step = PathStep::Restore {
        checkpoint: id,
        session,
    };
    path::later(instance, now + wait, step);
}

/// The restore of the checkpoint `id` for `session`: f1 true and its text, when it is still due.
pub(crate) fn restore(instance: &mut Instance, id: EntityId, session: SessionId) -> Vec<Outgoing> {
    let Some(state) = state_mut(instance, id) else {
        return Vec::new();
    };
    if state.ticked.get(&session) != Some(&false) {
        return Vec::new();
    }
    state.ticked.insert(session, true);
    let active = state.active;
    let parts = vec![
        Part::Path(PathPart::Checkpoint {
            active: None,
            ticked: Some(true),
        }),
        Part::Path(PathPart::Sign {
            title: None,
            text: text(active, true),
        }),
    ];
    let update = WorldEvent::Delve(DelveEvent::DeviceUpdate { entity: id, parts });
    vec![Outgoing::new(session, update)]
}

/// The tier of the checkpoint `id` had its first clear at `now`: its activation waits
/// 0.24-1.25 s (module docs).
pub(crate) fn cleared(instance: &mut Instance, id: EntityId, now: Instant) -> Vec<Outgoing> {
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    let range = DelveData::builtin().path.checkpoint.activate_ms;
    let wait = path::delay(path::draw(seed, &[id.0, 5]), range);
    path::later(instance, now + wait, PathStep::Activate { checkpoint: id });
    Vec::new()
}

/// The checkpoint `id` activates: f0 true and `_Active` to each client shown it, with f1 where
/// its restore was still due.
pub(crate) fn activate(instance: &mut Instance, id: EntityId) -> Vec<Outgoing> {
    let seers = path::seers(instance, id);
    let Some(state) = state_mut(instance, id) else {
        return Vec::new();
    };
    if state.active {
        return Vec::new();
    }
    state.active = true;
    let mut events = Vec::new();
    for session in seers {
        let Some(ticked) = state.ticked.insert(session, true) else {
            continue;
        };
        let parts = vec![
            Part::Path(PathPart::Checkpoint {
                active: Some(true),
                ticked: (!ticked).then_some(true),
            }),
            Part::Path(PathPart::Sign {
                title: None,
                text: text(true, true),
            }),
        ];
        let update = WorldEvent::Delve(DelveEvent::DeviceUpdate { entity: id, parts });
        events.push(Outgoing::new(session, update));
    }
    events
}

/// `session`'s use of the checkpoint `id` at `now` (module docs); `None` when `id` is no
/// checkpoint.
pub(crate) fn interact(
    instance: &mut Instance,
    session: SessionId,
    id: EntityId,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    let (kind, tier) = path::device_of(instance, id)?;
    if kind != DeviceKind::Checkpoint {
        return None;
    }
    if highest_cleared(instance, tier).is_none() {
        let key = Refusal::CheckpointNotSet
            .key()
            .unwrap_or_default()
            .to_owned();
        let line = DelveEvent::Loc {
            key,
            f0: SYSTEM_LINE,
            args: Vec::new(),
        };
        return Some(vec![Outgoing::new(session, WorldEvent::Delve(line))]);
    }
    path::later(instance, now, PathStep::Teleport { session, tier });
    Some(Vec::new())
}

/// The tag-15 cell of tier `tier`'s highest cleared room.
fn highest_cleared(instance: &Instance, tier: u32) -> Option<[i32; 3]> {
    let path = instance.delve()?.path.tiers.get(&tier)?;
    let rooms = path.rooms.iter().rev();
    rooms
        .filter(|room| room.cleared)
        .map(|room| room.point)
        .next()
}

/// `session`'s use of tier `tier`'s checkpoint takes it to the highest cleared room's cell:
/// its player moved there and `TeleportTo` to its client.
pub(crate) fn teleport(instance: &mut Instance, session: SessionId, tier: u32) -> Vec<Outgoing> {
    let data = &DelveData::builtin().path.checkpoint;
    let Some(cell) = highest_cleared(instance, tier) else {
        return Vec::new();
    };
    let at = [0, 1, 2].map(|i| cell[i] as f32 + data.arrive[i]);
    let Some(player) = instance.sim.players.get_mut(&session) else {
        return Vec::new();
    };
    player.position = Position::new(at[0], at[1], at[2]);
    player.velocity = [0.0; 3];
    let part = Part::Path(PathPart::TeleportTo {
        at,
        yaw: data.arrive_yaw,
    });
    let net = DelveEvent::Net {
        entity: player.entity,
        part,
    };
    vec![Outgoing::new(session, WorldEvent::Delve(net))]
}
