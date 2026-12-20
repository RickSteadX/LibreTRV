//! Runs the crowd objective, sampled on the heartbeat.

use std::collections::BTreeSet;
use std::time::Instant;

use super::DelveData;
use super::path::{self, CrowdRule};
use crate::events::SessionId;
use crate::instance::Instance;

/// A tier's crowd: who counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Crowd {
    /// The players counted, for good.
    pub(crate) counted: BTreeSet<SessionId>,
}

/// How many must count for the shares' sum `eff`.
#[must_use]
pub fn required(eff: f64) -> usize {
    let data = DelveData::builtin();
    let fraction = f64::from(data.plan.objectives.crowd.fraction);
    let rule = &data.path.crowd;
    let wanted = (eff * fraction).round();
    wanted.clamp(f64::from(rule.min), f64::from(rule.max)) as usize
}

/// Whether a player standing at `feet` is within the crowd's reach of `lair`, P.
#[must_use]
pub fn within(feet: [f32; 3], lair: [f32; 3]) -> bool {
    let data = DelveData::builtin();
    let radius = data.plan.objectives.crowd.radius;
    let rule = &data.path.crowd;
    let (centre, reach) = match rule.rule {
        CrowdRule::FeetSlack => (lair, radius + rule.slack),
        CrowdRule::LiftedCentre => ([lair[0], lair[1] + rule.lift, lair[2]], radius),
    };
    let d2: f32 = (0..3).map(|i| (feet[i] - centre[i]).powi(2)).sum();
    d2 <= reach * reach
}

/// How many tier `n`'s crowd requires at `now` and how many count: `None` outside a delve or
/// before the tier began.
fn tally(instance: &Instance, n: u32, now: Instant) -> Option<(usize, usize)> {
    let delve = instance.delve()?;
    let tier = delve.path.tiers.get(&n)?;
    let record = delve.service().state().tiers.get(n as usize)?;
    let now_ms = path::unix_ms(delve, now);
    let eff: f64 = (record.players.iter())
        .map(|pd| super::presence::share(record, pd, now_ms))
        .sum();
    Some((required(eff), tier.crowd.counted.len()))
}

/// Tier `n`'s heartbeat sample at `now`.
pub(crate) fn sample(instance: &mut Instance, n: u32, now: Instant) {
    let Some((required, counted)) = tally(instance, n, now) else {
        return;
    };
    if counted >= required {
        return;
    }
    let Some(lair) = (instance.delve()).and_then(|delve| Some(delve.path.tiers.get(&n)?.lair))
    else {
        return;
    };
    let near: Vec<SessionId> = (instance.sim.players.iter())
        .filter(|(_, player)| within(player.position.to_array(), lair))
        .map(|(&session, _)| session)
        .collect();
    let tier = (instance.delve.as_mut()).and_then(|delve| delve.path.tiers.get_mut(&n));
    if let Some(tier) = tier {
        tier.crowd.counted.extend(near);
    }
}

/// Whether tier `n`'s crowd is met at `now`: as many count as it requires.
#[must_use]
pub fn met(instance: &Instance, n: u32, now: Instant) -> bool {
    tally(instance, n, now).is_some_and(|(required, counted)| counted >= required)
}
