//! The pull (0x23E) on a mob (the Vanguardian's step CF1; FACT `FUN_1406f3e80`, `FUN_1406f3910`):
//! at each tick each pull a mob holds gives it a velocity toward the pull's caster, 0x0C f0, of
//! `speed` × clamp(age ÷ `ramp`, 0, 1), its age from its add or its last refresh (INFERRED), while
//! `inner` ≤ d ≤ `outer`, d between their positions; one tagged [`Pull::IMMUNE`] is not moved.
//! Each pulls along the 3-D way to its caster, the mob taking its ground part (ours: a pull lifts
//! no mob), so a caster above brings it under them, not past. Several pulls add up (INFERRED: each
//! moves its holder on its own), the sum capped so that one tick takes the mob no further than the
//! ground part of the nearest one's d − `inner` (FACT: the exe steps min(d − `inner`, `speed` ×
//! dt) along the way). The mob takes it as its own term in its velocity ([`crate::mobs`]). A mob's
//! pull whose caster is gone ends at the next effects' tick, with its removal. A pull on a player
//! is its client's, and one not run ([`Pull::unread`]) moves nothing.

use std::collections::BTreeMap;
use std::time::Instant;

use trove_content::tables::{EffectDetail, PULL_COMPONENT, Pull};

use super::Effect;
use crate::events::EntityId;
use crate::instance::Sim;
use crate::mobs::{TICK, distance_3d};

impl Sim {
    /// The pull each pulled mob takes at `now`, `[x, z]` (module docs).
    pub(crate) fn pulls(&self, now: Instant) -> BTreeMap<EntityId, [f32; 2]> {
        // Each mob's pulls' sum, and the nearest it may come.
        let mut pulled: BTreeMap<EntityId, ([f32; 2], f32)> = BTreeMap::new();
        for effect in self.effects.iter() {
            let Some(pull) = self.mob_pull(effect) else {
                continue;
            };
            let holder = effect.holder;
            let (Some(from), Some(to)) = (self.at(holder, now), self.at(effect.caster, now)) else {
                continue;
            };
            let d = distance_3d(from, to);
            let flat = (to[0] - from[0]).hypot(to[2] - from[2]);
            if !(pull.inner..=pull.outer).contains(&d) || flat <= f32::EPSILON {
                continue;
            }
            if self.holds_tag(holder, Pull::IMMUNE) {
                continue;
            }
            let age = now.saturating_duration_since(effect.start).as_secs_f32();
            let ramp = if pull.ramp > 0.0 {
                (age / pull.ramp).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let speed = pull.speed * ramp;
            let (sum, room) = pulled.entry(holder).or_insert(([0.0; 2], f32::MAX));
            sum[0] += (to[0] - from[0]) / d * speed;
            sum[1] += (to[2] - from[2]) / d * speed;
            *room = room.min((d - pull.inner) * flat / d);
        }
        let most = |(sum, room): ([f32; 2], f32)| {
            let (speed, cap) = (sum[0].hypot(sum[1]), room / TICK.as_secs_f32());
            let share = if speed > cap { cap / speed } else { 1.0 };
            sum.map(|axis| axis * share)
        };
        (pulled.into_iter())
            .map(|(mob, pull)| (mob, most(pull)))
            .collect()
    }

    /// Whether `effect` is a mob's pull whose caster is gone, which ends (module docs).
    pub(super) fn pull_lost(&self, effect: &Effect) -> bool {
        self.mob_pull(effect).is_some() && !self.ents.holder.contains_key(&effect.caster)
    }

    /// The pull `effect` is, when it is one a mob holds that runs.
    fn mob_pull(&self, effect: &Effect) -> Option<Pull> {
        if effect.component != PULL_COMPONENT || !self.ents.brain.contains_key(&effect.holder) {
            return None;
        }
        let found = self.content.prefabs.get(&effect.prefab)?;
        match found.effect.as_ref()?.detail {
            EffectDetail::Pull(pull) if !pull.unread() => Some(pull),
            _ => None,
        }
    }
}
