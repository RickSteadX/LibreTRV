//! The next tier record (D3b; plan D3b "Next record", gap-1-3 §3, gap-1-6 §7).
//!
//! 0.11-1.21 s after a boss's death, a continued or a stopped tier alike (OBSERVED run 3 fr
//! 10287): tier n + 1's record appended to 0x3AC f1 with its music and a copy of each player's
//! record but f2 ([`super::plan::announce`] writes f2, f5 and f7, f6 where the zone changes), f14
//! now + 450 and f4 now + P(next), which the heartbeat then tracks ([`super::timers::Track::Next`];
//! recomputed at the tier's start). Where the zone level changes, the respawn blob goes in the same
//! frame. Then the record hook.

use std::time::Instant;

use super::DelveData;
use super::events::DelveEvent;
use super::path;
use super::plan;
use super::service::PlayerData;
use super::timers::{self, Track};
use crate::events::{Outgoing, WorldEvent};
use crate::instance::Instance;

/// Tier `n + 1`'s record appended at `now` (module docs).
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
                record.players.push(PlayerData {
                    entered_ms: 0,
                    ..pd
                });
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
        let blob = WorldEvent::Delve(DelveEvent::Blob {
            level: i32::try_from(level).unwrap_or(i32::MAX),
            spawn: spawn.or(point).unwrap_or_default(),
            clock: world,
        });
        events.extend(instance.to_all(&blob));
    }
    events.extend(super::hooks::on_record_appended(instance, next, now));
    events
}
