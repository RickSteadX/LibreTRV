//! Appends the next tier record.

use std::time::Instant;

use super::DelveData;
use super::path;
use super::plan;
use super::service::PlayerData;
use super::timers::{self, Track};
use crate::events::Outgoing;
use crate::instance::Instance;

/// Tier `n + 1`'s record appended at `now`.
pub(crate) fn append(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let timers_data = &DelveData::builtin().world.timers;
    let next = n + 1;
    let Some(delve) = instance.delve() else {
        return Vec::new();
    };
    let state = delve.service().state();
    if state.tiers.len() > next as usize {
        return Vec::new();
    }
    let zone = state.scalars.zone_level.clone();
    let players: Vec<PlayerData> = (state.tiers.get(n as usize))
        .map(|record| record.players.clone())
        .unwrap_or_default();
    plan::announce(instance, next);
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let state = delve.service_mut().state_mut();
    if let Some(record) = state.tiers.get_mut(next as usize) {
        for pd in players {
            if record.players.iter().all(|had| had.player != pd.player) {
                record.players.push(super::dpd::carried(pd));
            }
        }
    }
    let changed = state.scalars.zone_level != zone;
    let target = timers::path_target(instance, next);
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let world = path::world_s(delve, now);
    let scalars = &mut delve.service_mut().state_mut().scalars;
    scalars.deadline = world + timers_data.path_s;
    scalars.timer = world + f64::from(target);
    delve.lair.track = Some(Track::Next(next));
    let mut events = super::hooks::flush_service(instance);
    if changed {
        let level = plan::plan_of(instance, next).map_or(0, |plan| plan.level);
        let spawn = timers::ground_index(instance, n).map(|index| index.lair.respawn);
        let point = (instance.delve().and_then(|delve| delve.lair.tiers.get(&n)))
            .map(|tier| tier.point.map(|v| v.floor() as i32));
        let level = i32::try_from(level).unwrap_or(i32::MAX);
        let spawn = spawn.or(point).unwrap_or_default();
        events.extend(super::Delve::blob(instance, level, spawn, world));
    }
    events.extend(super::hooks::on_record_appended(instance, next, now));
    events
}
