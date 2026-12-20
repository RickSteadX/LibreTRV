//! Runs the path, boss and shutdown timers.

use std::time::Instant;

use super::DelveData;
use super::events::DelveEvent;
use super::ground::GroundIndex;
use super::path;
use super::plan;
use super::rating::{self, RatingData};
use crate::ColumnTerrain;
use crate::events::{Outgoing, WorldEvent};
use crate::instance::Instance;

/// What the heartbeat writes of f4 and f14 while a pause tracks the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Track {
    /// Tier n's postpath: f14 now + `boss_s`, f4 now + B.
    PostPath(u32),
    /// Tier n's record appended, its start due: f14 now + `path_s`, f4 now + P.
    Next(u32),
}

/// The timers' part of a heartbeat at `now`: the tracked f4 and f14, then the
/// deadline's test.
pub fn beat(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let timers = &DelveData::builtin().world.timers;
    let Some(delve) = instance.delve() else {
        return Vec::new();
    };
    let world = path::world_s(delve, now);
    let track = delve.lair.track;
    let written = match track {
        Some(Track::PostPath(n)) => Some((timers.boss_s, super::lair::boss_target(instance, n))),
        Some(Track::Next(n)) => Some((timers.path_s, path_target(instance, n))),
        None => None,
    };
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let scalars = &mut delve.service_mut().state_mut().scalars;
    if let Some((span, target)) = written {
        scalars.deadline = world + span;
        scalars.timer = world + f64::from(target);
    }
    let running = scalars.path_phase || scalars.boss_phase;
    if !running || world < scalars.deadline {
        return Vec::new();
    }
    let on_path = scalars.path_phase;
    let challenge = scalars.mode == DelveData::builtin().lair.lines.challenge_mode;
    let first = std::mem::replace(&mut scalars.f18, false);
    let n = u32::try_from(scalars.index).unwrap_or(0);
    if let Some(tier) = delve.lair.tiers.get_mut(&n) {
        tier.late = true;
    }
    if !first || !challenge {
        return Vec::new();
    }
    let lines = &DelveData::builtin().lair.lines;
    let key = if on_path {
        &lines.late_on_path
    } else {
        &lines.late_in_lair
    };
    let line = WorldEvent::Delve(DelveEvent::Info {
        key: key.clone(),
        args: Vec::new(),
    });
    instance.to_all(&line)
}

/// P of tier `n`: the path part's DSVC f4 offset for the mean path rating of its record's players
/// (recomputed at the tier's start).
pub(crate) fn path_target(instance: &mut Instance, n: u32) -> u32 {
    let depth = plan::plan_of(instance, n).map_or(0, |plan| plan.depth);
    let state = instance.delve().map(|delve| delve.service().state());
    let record = state.and_then(|state| state.tiers.get(n as usize));
    let ratings: Vec<f32> = record.map_or_else(Vec::new, |record| {
        record.players.iter().map(|pd| pd.f3).collect()
    });
    RatingData::builtin().target_at(rating::Part::Path, depth, mean(&ratings))
}

/// The mean of `ratings`, the records' default 1500 for none.
pub(crate) fn mean(ratings: &[f32]) -> f32 {
    if ratings.is_empty() {
        return super::service::PlayerData::default().f3;
    }
    let sum: f64 = ratings.iter().map(|&rating| f64::from(rating)).sum();
    (sum / ratings.len() as f64) as f32
}

/// The delve ground's index of region `n`; `None` without the ground or past its cap.
pub(crate) fn ground_index(instance: &Instance, n: u32) -> Option<GroundIndex> {
    let ground = (instance.column_terrain())
        .and_then(ColumnTerrain::set)
        .and_then(|set| set.beyond().delve())?;
    ground.index(n).cloned()
}
