//! The experience a delve pays (D3c; plan D3c "XP", gap-2-3 §1, gap-2-8 §1).
//!
//! Each amount is the official one ([`XpData`], data/delves/run.yaml), granted as a fixed mob's or
//! a quest's is (`Sim::fixed_experience`: times the player's boosts, divided by tuning.yaml's
//! `xp.slowdown`, ours):
//!
//! - a path kill (`kill`, from `Registry::settle_deaths`): floor(the prefab's 0x4E f11 × run.yaml's
//!   `xp.kill[zone]`) plus a bonus drawn per kill and sharer, the zone the tier
//!   region's planned level; a prefab with no 0x4E gives none, nor a kill without credit;
//! - a boss's kill (the tier's boss, the same death): the zone's row of `boss`, geometric between
//!   the rows;
//! - the path's end (`path_end`, `hooks::on_postpath`): `share` × the class's experience to its
//!   next level, its Paragon step at the cap, from zone `zone_from` up.
//!
//! The host tells a batch's grants in one own 0x14, after the last (`WorldHost::route_gains`).

use std::collections::BTreeMap;

use serde::Deserialize;

use super::DelveData;
use super::path;
use crate::events::{EntityId, Outgoing, SessionId};
use crate::instance::Instance;
use crate::progress::{PARAGON_XP, Progress};

/// run.yaml `xp` (its comments give each value's source).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct XpData {
    /// The kill a path kill takes its share of, by zone level (the delves' own row).
    pub kill: [u32; 16],
    /// By zone level, each bonus a path kill may draw and its share; the rest draw none.
    pub kill_bonus: BTreeMap<u32, BTreeMap<u32, f64>>,
    /// A boss's kill at the zone levels seen.
    pub boss: BTreeMap<u32, f64>,
    /// The path's end.
    pub path_end: PathEnd,
}

/// run.yaml `xp.path_end`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathEnd {
    /// The share of the class's step.
    pub share: f64,
    /// The lowest zone level that pays it.
    pub zone_from: u32,
}

impl XpData {
    /// The bonus a path kill at zone `zone` draws with `roll` in [0, 1): the nearest row's
    /// bonuses in turn, each over its share; 0 past them.
    #[must_use]
    pub fn kill_bonus(&self, zone: u32, roll: f64) -> u32 {
        let Some(row) = nearest(&self.kill_bonus, zone) else {
            return 0;
        };
        let mut edge = 0.0;
        for (&bonus, &share) in row {
            edge += share;
            if roll < edge {
                return bonus;
            }
        }
        0
    }

    /// A path kill's experience: floor(`share` × `kill`) plus the bonus `roll` draws at `zone`.
    #[must_use]
    pub fn path_kill(&self, share: f32, kill: u32, zone: u32, roll: f64) -> u32 {
        let base = (f64::from(share) * f64::from(kill)).floor().max(0.0) as u32;
        base + self.kill_bonus(zone, roll)
    }

    /// A boss's experience at zone `zone`: its row, geometric between two rows, the end rows'
    /// past them; 0 without rows.
    #[must_use]
    pub fn boss(&self, zone: u32) -> f64 {
        let below = self.boss.range(..=zone).next_back();
        let above = self.boss.range(zone..).next();
        match (below, above) {
            (Some((&low, &a)), Some((&high, &b))) if high > low => {
                let t = f64::from(zone - low) / f64::from(high - low);
                (a * (b / a).powf(t)).round()
            }
            (Some((_, &value)), _) | (None, Some((_, &value))) => value,
            (None, None) => 0.0,
        }
    }

    /// The path end's experience at zone `zone` for a class at `progress`; `None` below
    /// `zone_from`.
    #[must_use]
    pub fn path_end(&self, zone: u32, progress: Progress) -> Option<f64> {
        let step = Progress::needed(progress.level).unwrap_or(PARAGON_XP);
        (zone >= self.path_end.zone_from).then(|| self.path_end.share * f64::from(step))
    }
}

/// The row of `rows` nearest `zone`, the lower on a tie.
fn nearest<T>(rows: &BTreeMap<u32, T>, zone: u32) -> Option<&T> {
    let below = rows.range(..=zone).next_back();
    let above = rows.range(zone..).next();
    match (below, above) {
        (Some((&low, a)), Some((&high, b))) => Some(if zone - low <= high - zone { a } else { b }),
        (Some((_, row)), None) | (None, Some((_, row))) => Some(row),
        (None, None) => None,
    }
}

fn data() -> &'static XpData {
    &DelveData::builtin().run.xp
}

/// The official experience `sharer`'s player gets of the kill of `mob`, of prefab `prefab`, at
/// zone `zone` (module docs): a tier's boss's row, else a path kill's; 0 for a prefab without a
/// 0x4E.
#[must_use]
pub fn official_kill(
    instance: &Instance,
    sharer: SessionId,
    mob: EntityId,
    prefab: &str,
    zone: u8,
) -> f64 {
    let Some(delve) = instance.delve() else {
        return 0.0;
    };
    let zone = u32::from(zone);
    if (delve.lair.tiers.values()).any(|tier| tier.boss == Some(mob)) {
        return data().boss(zone);
    }
    let content = instance.content();
    let Some(share) = (content.prefabs.get(prefab)).and_then(|prefab| prefab.xp_share) else {
        return 0.0;
    };
    let table = &data().kill;
    let kill = table[(zone as usize).min(table.len() - 1)];
    let seed = delve.plans.run().seed;
    let draw = path::draw(seed, &[mob.0, sharer.0, 0x3c]);
    let roll = (draw >> 11) as f64 / (1_u64 << 53) as f64;
    f64::from(data().path_kill(share, kill, zone, roll))
}

/// `sharer`'s grant of the kill of `mob` (`prefab`) at zone `zone`, `kills` its own
/// ([`official_kill`] through `Sim::fixed_experience`).
pub(crate) fn kill(
    instance: &mut Instance,
    sharer: SessionId,
    mob: EntityId,
    prefab: &str,
    zone: u8,
    kills: u32,
) -> Vec<Outgoing> {
    let official = official_kill(instance, sharer, mob, prefab, zone);
    instance.sim.fixed_experience(sharer, official, kills)
}

/// Tier `n`'s path ended: each player present gets the path end's grant at the tier's zone
/// level (module docs); nothing below `zone_from`.
pub(crate) fn path_end(instance: &mut Instance, n: u32) -> Vec<Outgoing> {
    let Some(plan) = super::plan::plan_of(instance, n) else {
        return Vec::new();
    };
    let grants: Vec<(SessionId, f64)> = (instance.sim.players.iter())
        .filter_map(|(&session, player)| {
            let progress = player.progress.get(&player.class).copied();
            let official = data().path_end(plan.level, progress.unwrap_or_default())?;
            Some((session, official))
        })
        .collect();
    let mut events = Vec::new();
    for (session, official) in grants {
        events.extend(instance.sim.fixed_experience(session, official, 0));
    }
    events
}
