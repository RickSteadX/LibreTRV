//! The path, boss and shutdown timers (D3b; plan D3b "Timers", gap-1-6 §6-7, gap-2-4 §1,
//! gap-2-11 §1.2).
//!
//! 0x3AC f14 is the phase's deadline and f4 the HUD's target, both world seconds; f4 travels with
//! f14. Each phase writes them once, and the heartbeat ([`beat`]) writes them anew while a pause
//! tracks the clock:
//!
//! | phase | f14 | f4 | on the heartbeat |
//! |---|---|---|---|
//! | path (D3a's tier start) | start + 450 | start + P | fixed |
//! | postpath | now + 180 | now + B | tracks now ([`Track::PostPath`]) |
//! | bossphase | W_b + 180 | W_b + B | fixed, also past the deadline |
//! | boss death | not written | not written | fixed |
//! | the next record, after a continued or a stopped tier | now + 450 | now + P(next) | tracks now ([`Track::Next`]) |
//!
//! The model sends what changed only, so a fixed phase's beats send nothing (plan D3b, run 4 T116).
//!
//! The first heartbeat at or after f14 while f16 or f15 is set marks the tier late and clears f18,
//! silently but in challenge mode, where `#INFO $DelveChallengeFailed_OnPath` (or `_InLair`) goes
//! with it (gap-2-4 §1, ours). The tier carries on; its boss's death ends it stopped
//! ([`super::lair`]).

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

/// The timers' part of a heartbeat at `now` (module docs): the tracked f4 and f14, then the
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
/// (D0c; recomputed at the tier's start, D3a).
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

/// The delve ground's index of region `n` (D1a); `None` without the ground or past its cap.
pub(crate) fn ground_index(instance: &Instance, n: u32) -> Option<GroundIndex> {
    let ground = (instance.column_terrain())
        .and_then(ColumnTerrain::set)
        .and_then(|set| set.beyond().delve())?;
    ground.index(n).cloned()
}
