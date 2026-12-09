//! Path rooms, their kill credit and their clears (D3a; gap-1-10 §1, gap-2-12 §4).
//!
//! Each path mob born in a room joins it ([`join`]); D5b's clones may join one too, crediting
//! nothing. A death ([`died`], the `on_mob_death` hook, after the kill path's own events):
//! - credit by prefab to the first spawn row of its tier of that prefab that is not full (f0
//!   f3), but for a `nokillcredit` mob (the boss is no room's);
//! - the room's last one clears it: 0x3ac f10 + 1, f11 − 1 on a monolith room, f17\[k\].f7 true
//!   (flushed at the tick's end), and the god strike in the same tick at the room's tag-15 cell,
//!   or a monolith room's at the monolith's cell; the tier's first clear activates its
//!   checkpoint (`checkpoint::cleared`).

use std::collections::BTreeSet;
use std::time::Instant;

use super::DelveData;
use super::ground::chevrons;
use crate::events::{EntityId, Outgoing};
use crate::instance::Instance;

/// The tag of a mob that gives no kill credit (FACT, `_spawnclone` f18).
pub const NO_KILL_CREDIT: &str = "nokillcredit";

/// A living mob of a room.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    /// Its tier.
    pub tier: u32,
    /// Its room, k.
    pub room: usize,
    /// Its prefab, which its kill credits.
    pub prefab: String,
    /// Whether its kill credits a row.
    pub credit: bool,
}

/// One path room.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoomPath {
    /// Its living mobs.
    pub(crate) living: BTreeSet<EntityId>,
    /// Whether it was cleared.
    pub(crate) cleared: bool,
    /// Its room point, the tag-15 cell.
    pub(crate) point: [i32; 3],
    /// Its monolith, on a monolith room.
    pub(crate) monolith: Option<EntityId>,
}

impl RoomPath {
    /// A room whose room point is `point`.
    #[must_use]
    pub(crate) fn at(point: [i32; 3]) -> Self {
        Self {
            point,
            ..Self::default()
        }
    }
}

/// The mob `mob` of prefab `prefab` joins room `room` of tier `tier`, crediting its prefab's row
/// at its death but when it carries `nokillcredit`.
pub fn join(instance: &mut Instance, mob: EntityId, tier: u32, room: usize, prefab: &str) {
    let tags = (instance.sim.ents.brain.get(&mob)).map(|mind| mind.view.tags.clone());
    let credit =
        !(tags.unwrap_or_default().iter()).any(|tag| tag.eq_ignore_ascii_case(NO_KILL_CREDIT));
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let Some(path) = delve.path.tiers.get_mut(&tier) else {
        return;
    };
    let Some(slot) = path.rooms.get_mut(room) else {
        return;
    };
    slot.living.insert(mob);
    let member = Member {
        tier,
        room,
        prefab: prefab.to_owned(),
        credit,
    };
    delve.path.mobs.insert(mob, member);
}

/// The mob `mob` died at `now` (module docs); nothing for a mob of no room.
pub fn died(instance: &mut Instance, mob: EntityId, now: Instant) -> Vec<Outgoing> {
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let Some(member) = delve.path.mobs.remove(&mob) else {
        return Vec::new();
    };
    let tier = i64::from(member.tier);
    let state = delve.service_mut().state_mut();
    if member.credit {
        let open = (state.spawns.iter_mut()).find(|row| {
            row.tier == tier && !row.boss && row.prefab == member.prefab && row.killed < row.total
        });
        if let Some(row) = open {
            row.killed += 1;
        }
    }
    let Some(path) = delve.path.tiers.get_mut(&member.tier) else {
        return Vec::new();
    };
    let first = !path.rooms.iter().any(|room| room.cleared);
    let Some(room) = path.rooms.get_mut(member.room) else {
        return Vec::new();
    };
    room.living.remove(&mob);
    if !room.living.is_empty() || room.cleared {
        return Vec::new();
    }
    room.cleared = true;
    let (point, monolith) = (room.point, room.monolith);
    let checkpoint = path.checkpoint;
    let state = delve.service_mut().state_mut();
    if state.scalars.index == tier {
        state.scalars.rooms_cleared += 1;
        if monolith.is_some() {
            state.scalars.monoliths_left = (state.scalars.monoliths_left - 1).max(0);
        }
        if let Some(room) = state.rooms.rooms.get_mut(member.room) {
            room.cleared = true;
        }
    }
    let at = monolith
        .and_then(|monolith| instance.sim.ents.place.get(&monolith))
        .map_or(point, |place| chevrons::strike_cell(place.at));
    let mut events = chevrons::god_strike(instance, at, &DelveData::builtin().ground.god_strike);
    if first && let Some(checkpoint) = checkpoint {
        events.extend(super::checkpoint::cleared(instance, checkpoint, now));
    }
    events
}
