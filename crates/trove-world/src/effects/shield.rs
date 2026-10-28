//! The shield (0x106 s2) in the instance's hit application (docs/abilities-plan.md step 5): each
//! shield its holder holds, in id order, clamps and counts the hits it acts on, and one used up
//! goes.

use std::cmp::Ordering;

use trove_content::tables::{DamageInfo, EffectDetail, Shield};

use super::EffectStore;
use crate::combat::NO_DAMAGE_FACTORS;
use crate::content::WorldContent;
use crate::events::{EntityId, Outgoing};
use crate::instance::Instance;

/// A hit as the holder's shields see it, after the modifiers and before its health.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Incoming {
    /// What it takes after the modifiers ([`crate::combat::damage_taken`]).
    pub(crate) amount: i64,
    /// Its `DamageParameters` f24: it passes every shield (FACT `FUN_14078c120`).
    pub(crate) passes_shields: bool,
    /// Its flags, f18; bit 2 ([`NO_DAMAGE_FACTORS`]) passes every shield (FACT `FUN_14078c120`).
    pub(crate) flags: i64,
    /// Where its attacker stands, its feet; `None` where that is not known.
    pub(crate) from: Option<[f32; 3]>,
    /// Where the holder stands, its feet.
    pub(crate) at: [f32; 3],
    /// The holder's maximum health.
    pub(crate) max_health: f64,
}

impl Incoming {
    /// A hit of `info` taking `amount`, from an attacker at `from` on a holder at `at` of
    /// `max_health`.
    pub(crate) fn of(
        info: &DamageInfo,
        amount: i64,
        from: Option<[f32; 3]>,
        at: [f32; 3],
        max_health: f64,
    ) -> Self {
        Self {
            amount,
            passes_shields: info.passes_shields,
            flags: info.flags,
            from,
            at,
            max_health,
        }
    }
}

/// What the holder's shields left of a hit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shielded {
    /// What the hit takes now.
    pub(crate) amount: i64,
    /// The shields it used up, which go after the hit ([`Instance::end_spent_shields`]).
    pub(crate) spent: Vec<EntityId>,
}

/// The shield of the prefab at `path` in `content`.
fn shield_of<'c>(content: &'c WorldContent, path: &str) -> Option<&'c Shield> {
    match &content.effects.get(path)?.effect.as_ref()?.detail {
        EffectDetail::Shield { shield, .. } => Some(shield),
        _ => None,
    }
}

/// Whether `shield` acts on an attacker at `from` hitting a holder at `at` (FACT `FUN_14078b910`):
/// within s2.f15 and beyond s2.f14, each where above 0, by the distance between their feet (ours);
/// an attacker whose place is unknown passes neither gate that is set (ours).
fn in_range(shield: &Shield, from: Option<[f32; 3]>, at: [f32; 3]) -> bool {
    if shield.min_distance <= 0 && shield.max_distance <= 0 {
        return true;
    }
    let Some(from) = from else {
        return false;
    };
    let away =
        ((from[0] - at[0]).powi(2) + (from[1] - at[1]).powi(2) + (from[2] - at[2]).powi(2)).sqrt();
    #[allow(clippy::cast_precision_loss)]
    let (near, far) = (shield.min_distance as f32, shield.max_distance as f32);
    (shield.max_distance <= 0 || away <= far) && (shield.min_distance <= 0 || away > near)
}

/// `amount` clamped between `low` and `high` (FACT `FUN_14078bbb0`), truncated, at least 0;
/// with `low` above `high`, `high` (ours).
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn clamp(amount: i64, low: f32, high: f32) -> i64 {
    ((amount as f32).max(low).min(high) as i64).max(0)
}

impl EffectStore {
    /// The shields `holder` holds on the hit `hit`: what the hit takes after them, and the shields
    /// it used up. A hit with f24 or flag bit 2 passes them all.
    pub(crate) fn shield(
        &mut self,
        content: &WorldContent,
        holder: EntityId,
        hit: &Incoming,
    ) -> Shielded {
        let mut shielded = Shielded {
            amount: hit.amount,
            spent: Vec::new(),
        };
        if hit.passes_shields || hit.flags & NO_DAMAGE_FACTORS != 0 {
            return shielded;
        }
        let registered: Vec<EntityId> = self
            .on(holder)
            .filter(|effect| effect.state.shield_hits.is_some())
            .map(|effect| effect.id)
            .collect();
        for id in registered {
            let Some(effect) = self.effects.get_mut(&id) else {
                continue;
            };
            let (Some(shield), Some(counted)) =
                (shield_of(content, &effect.prefab), effect.state.shield_hits)
            else {
                continue;
            };
            if !in_range(shield, hit.from, hit.at)
                || (shield.uses >= 0 && i64::from(counted) >= shield.uses)
            {
                continue;
            }
            // At least s2.f3 of the holder's maximum, where s2.f3 is 0 or more; a share that is
            // not a number (a maximum of 0) is not.
            #[allow(clippy::cast_precision_loss)]
            let share = shielded.amount as f64 / hit.max_health;
            let reaches = share.partial_cmp(&f64::from(shield.threshold));
            if shield.threshold < 0.0
                || !matches!(reaches, Some(Ordering::Greater | Ordering::Equal))
            {
                continue;
            }
            shielded.amount = clamp(shielded.amount, shield.clamp_min, shield.clamp_max);
            // Counted: s2.f6's filter is not read.
            let counted = counted.saturating_add(1);
            effect.state.shield_hits = Some(counted);
            if shield.consumed && shield.uses >= 0 && i64::from(counted) >= shield.uses {
                shielded.spent.push(id);
            }
        }
        shielded
    }
}

impl Instance {
    /// Ends the shields `spent`, used up by a hit, with their removals.
    pub(crate) fn end_spent_shields(&mut self, spent: Vec<EntityId>) -> Vec<Outgoing> {
        if spent.is_empty() {
            return Vec::new();
        }
        self.effect_parts().end_all(spent, true)
    }
}
