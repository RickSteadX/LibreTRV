//! The shield (0x106 s2) in the instance's hit application: each
//! shield its holder holds, in id order, clamps and counts the hits it acts on, and one used up
//! goes. Before them each damage modifier (0x20A) the holder holds, in id order, scales the hits
//! of the types it lists; one with a capacity (f5) counts the hits it took, their amounts before
//! its cut (INFERRED from the field's reading, `FUN_1406f89d0`), and goes with its removal once
//! they reach that share of the holder's most health (the Empyrean Barrier's 0.25, whose mode-2
//! intercept then explodes). A player's also scale a mob's push on it, its strength by their f3s, its floor by their
//! f4s, its threshold 0 and its knock-up as it is (FACT `FUN_1406f89d0`);
//! a mob takes no push here for them to scale. After them its damage shares (0x32C) move a part
//! of what is left to their casters (`Sim::land`).

use std::cmp::Ordering;

use libretrv_content::tables::{
    DAMAGE_MODIFIER_COMPONENT, DamageInfo, DamageModifier, EffectDetail, HIT_GATE_COMPONENT,
    REDIRECT_COMPONENT, Redirect, Shield,
};

/// The hit gate class that turns away a hit from beyond its distance ([`gated`]).
const RANGED_GATE: &str = "ranged";

/// Whether the hit gate (0x3B6) at `path` turns `hit` away: a `ranged` gate one from an attacker
/// farther than its f0, by the distance between their feet (INFERRED from its sign, "Distance
/// Shielded", and its 5.0; the exe's test `FUN_1407343c0` is unread, gap-2-7 §7.1). An attacker
/// whose place is unknown, and every other class, pass (ours).
fn gated(content: &WorldContent, path: &str, hit: &Incoming) -> bool {
    let found = content.prefabs.get(path);
    let detail = found.and_then(|found| Some(&found.effect.as_ref()?.detail));
    let Some(EffectDetail::Gate { class, value }) = detail else {
        return false;
    };
    let Some(from) = hit.from.filter(|_| class.eq_ignore_ascii_case(RANGED_GATE)) else {
        return false;
    };
    let away: f32 = (0..3).map(|k| (from[k] - hit.at[k]).powi(2)).sum();
    away > value * value
}

use super::EffectStore;
use crate::combat::NO_DAMAGE_FACTORS;
use crate::content::WorldContent;
use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;

/// A hit as the holder's shields see it, after the modifiers and before its health.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Incoming {
    /// What it takes after the modifiers ([`crate::combat::damage_taken`]).
    pub(crate) amount: i64,
    /// Its damage type, f11, a class-preferred one resolved by its dealer's class.
    pub(crate) damage_type: i64,
    /// Its `DamageParameters` f24: it passes every shield and damage modifier (FACT
    /// `FUN_14078c120`, `FUN_1406f89d0`).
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
    /// A hit of `info`, its type resolved, taking `amount`, from an attacker at `from` on a holder
    /// at `at` of `max_health`.
    pub(crate) fn of(
        info: &DamageInfo,
        amount: i64,
        from: Option<[f32; 3]>,
        at: [f32; 3],
        max_health: f64,
    ) -> Self {
        Self {
            amount,
            damage_type: info.damage_type,
            passes_shields: info.passes_shields,
            flags: info.flags,
            from,
            at,
            max_health,
        }
    }
}

/// What the holder's shields left of a hit.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shielded {
    /// What the hit takes now.
    pub(crate) amount: i64,
    /// The shields it used up, which go after the hit ([`Sim::end_spent_shields`]).
    pub(crate) spent: Vec<EntityId>,
    /// The damage modifiers that scaled it and show it ([`DamageModifier::shows`]).
    pub(crate) modified: Vec<EntityId>,
    /// The products of the f3s and the f4s of the damage modifiers that scaled it, its push's
    /// strength and floor factors; `None` where none did (module docs).
    pub(crate) push: Option<[f32; 2]>,
    /// The damage shares the holder holds, in id order, whatever the hit passes: each one's caster
    /// and its share of health (`Sim::share_out`).
    pub(crate) shares: Vec<(EntityId, f32)>,
}

/// The shield of the prefab at `path` in `content`.
fn shield_of<'c>(content: &'c WorldContent, path: &str) -> Option<&'c Shield> {
    match &content.prefabs.get(path)?.effect.as_ref()?.detail {
        EffectDetail::Shield { shield, .. } => Some(shield),
        _ => None,
    }
}

/// The damage modifier of the prefab at `path` in `content`.
fn modifier_of<'c>(content: &'c WorldContent, path: &str) -> Option<&'c DamageModifier> {
    match &content.prefabs.get(path)?.effect.as_ref()?.detail {
        EffectDetail::DamageModifier(modifier) => Some(modifier),
        _ => None,
    }
}

/// The damage share of the prefab at `path` in `content`.
fn redirect_of<'c>(content: &'c WorldContent, path: &str) -> Option<&'c Redirect> {
    match &content.prefabs.get(path)?.effect.as_ref()?.detail {
        EffectDetail::Redirect(share) => Some(share),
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
    let (near, far) = (shield.min_distance as f32, shield.max_distance as f32);
    (shield.max_distance <= 0 || away <= far) && (shield.min_distance <= 0 || away > near)
}

/// `amount` clamped between `low` and `high` (FACT `FUN_14078bbb0`), truncated, at least 0;
/// with `low` above `high`, `high` (ours).
fn clamp(amount: i64, low: f32, high: f32) -> i64 {
    ((amount as f32).max(low).min(high) as i64).max(0)
}

impl EffectStore {
    /// The damage modifiers and shields `holder` holds on the hit `hit` (module docs): what the hit
    /// takes after them, the shields it used up, the modifiers that show it and the damage shares
    /// it holds. A hit with f24 passes them all but the shares, one with flag bit 2 every shield.
    pub(crate) fn shield(
        &mut self,
        content: &WorldContent,
        holder: EntityId,
        hit: &Incoming,
    ) -> Shielded {
        let mut shielded = Shielded {
            amount: hit.amount,
            spent: Vec::new(),
            modified: Vec::new(),
            push: None,
            shares: Vec::new(),
        };
        let mut modifiers = Vec::new();
        for effect in self.on(holder) {
            if effect.component == HIT_GATE_COMPONENT && gated(content, &effect.prefab, hit) {
                // The gate sits on the holder's combat input, before every modifier (FACT, its
                // hook on 0x35; gap-2-7 §7.1).
                shielded.amount = 0;
                return shielded;
            }
            if effect.component == REDIRECT_COMPONENT
                && let Some(share) = redirect_of(content, &effect.prefab)
            {
                shielded.shares.push((effect.caster, share.health));
            } else if effect.component == DAMAGE_MODIFIER_COMPONENT
                && let Some(modifier) = modifier_of(content, &effect.prefab)
                && modifier.takes(hit.damage_type)
            {
                modifiers.push((effect.id, modifier));
            }
        }
        if hit.passes_shields {
            return shielded;
        }
        for (id, modifier) in modifiers {
            let taken = shielded.amount;
            // Truncated, as the clamp's (ours).
            let amount = (shielded.amount as f64 * f64::from(modifier.damage)) as i64;
            shielded.amount = amount.max(0);
            let [strength, floor] = shielded.push.unwrap_or([1.0; 2]);
            shielded.push = Some([strength * modifier.push, floor * modifier.push_floor]);
            if modifier.shows {
                shielded.modified.push(id);
            }
            // One with a capacity counts the hits it took, before its cut, and is used up at its
            // share of its holder's most (module docs).
            let held = self.effects.get_mut(&id);
            if let Some(effect) = held.filter(|_| modifier.capacity > 0.0)
                && let Some(absorbed) = effect.state.absorbed
            {
                let absorbed = absorbed + taken as f64;
                effect.state.absorbed = Some(absorbed);
                if absorbed >= f64::from(modifier.capacity) * hit.max_health {
                    shielded.spent.push(id);
                }
            }
        }
        if hit.flags & NO_DAMAGE_FACTORS != 0 {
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

impl Sim {
    /// Ends the shields `spent`, used up by a hit, with their removals.
    pub(crate) fn end_spent_shields(&mut self, spent: Vec<EntityId>) -> Vec<Outgoing> {
        if spent.is_empty() {
            return Vec::new();
        }
        self.end_effects(spent, true)
    }
}
