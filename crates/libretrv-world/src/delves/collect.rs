//! Runs the loot objective, `loot` {f0 keys, f1 per player, f2 name, f3 done, f4 target, f5
//! collected}. Its line is "Collect {0}: {1}/{2}" with f2, f5 and f4 (the class DelveLoot).
//! Its text key is a guess. plan.yaml `objectives.loot` holds its draw weight and goals.

use std::collections::BTreeMap;
use std::time::Instant;

use super::DelveData;
use super::plan::Objective;
use super::service::{Requirement, SVal};
use crate::instance::Instance;

/// Key of the loot node in f3.
const KEY: &str = "loot";

/// A tier's loot objective tally.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    /// Each accomplishment's count, T.f7's.
    pub counts: BTreeMap<String, i64>,
    /// f3: met, for good.
    pub done: bool,
}

/// The `loot` node of the goal `key` shown as `name`, `per_player` a player, with
/// `(done, target, collected)`.
#[must_use]
pub fn leaf(
    key: &str,
    name: &str,
    per_player: i64,
    (done, target, collected): (bool, i64, i64),
) -> Requirement {
    Requirement::leaf(
        KEY,
        vec![
            (0, SVal::Strs(vec![key.to_owned()])),
            (1, SVal::Int(per_player)),
            (2, SVal::Str(name.to_owned())),
            (3, SVal::Bool(done)),
            (4, SVal::Int(target)),
            (5, SVal::Int(collected)),
        ],
    )
}

/// The target of `per_player` for the presence shares' sum `eff`.
#[must_use]
pub fn target(per_player: i64, eff: f64) -> i64 {
    let wanted = per_player as f32 * (eff as f32).max(1.0);
    wanted.round() as i64
}

/// A player claimed the coin `coin` at `now`.
pub(crate) fn credit(instance: &mut Instance, coin: &str, now: Instant) {
    let data = DelveData::builtin();
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let scalars = &delve.service().state().scalars;
    let Ok(n) = u32::try_from(scalars.index) else {
        return;
    };
    if !scalars.path_phase {
        return;
    }
    let Some(Objective::Loot { key, .. }) = delve.plans.made(n).map(|plan| &plan.objective) else {
        return;
    };
    let goals = &data.plan.objectives.loot.goals;
    let Some(goal) = goals.iter().find(|goal| &goal.key == key) else {
        return;
    };
    let drops = data
        .coins
        .coins
        .get(coin)
        .map_or(&[][..], |row| &row.drops[..]);
    let count: i64 = (drops.iter())
        .filter(|drop| goal.items.contains(&drop.item))
        .map(|drop| i64::from(drop.count))
        .sum();
    if count == 0 {
        return;
    }
    let tally = delve.path.collected.entry(n).or_default();
    *tally.counts.entry(key.clone()).or_default() += count;
    refresh(instance, n, now);
}

/// Tier `n`'s loot node at `now`: its target, count and f3 written to the tier's
/// requirement while its path runs. Nothing for another objective or once met.
pub(crate) fn refresh(instance: &mut Instance, n: u32, now: Instant) {
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let objective = delve.plans.made(n).map(|plan| &plan.objective);
    let Some(Objective::Loot {
        key,
        name,
        per_player,
    }) = objective.cloned()
    else {
        return;
    };
    let tally = delve.path.collected.entry(n).or_default();
    if tally.done {
        return;
    }
    let collected = tally.counts.get(&key).copied().unwrap_or(0);
    let now_ms = super::path::unix_ms(delve, now);
    let state = delve.service().state();
    let eff: f64 = (state.tiers.get(n as usize))
        .map(|record| {
            (record.players.iter())
                .map(|pd| super::presence::share(record, pd, now_ms))
                .sum()
        })
        .unwrap_or(0.0);
    let target = target(per_player, eff);
    let done = collected >= target;
    if let Some(tally) = delve.path.collected.get_mut(&n) {
        tally.done = done;
    }
    let state = delve.service_mut().state_mut();
    if state.scalars.index != i64::from(n) || !state.scalars.path_phase {
        return;
    }
    let node = leaf(&key, &name, per_player, (done, target, collected));
    if let Some(tree) = state.requirement.as_mut() {
        let slot = tree.children.iter_mut().find(|child| child.key == KEY);
        if let Some(slot) = slot {
            *slot = node;
        }
    }
}
