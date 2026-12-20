//! The leech (0x232; `FUN_1406eceb0`). A landing its holder deals that takes health heals the
//! holder int(its damage * s1.f3). The damage is as dealt, before the target's health caps it, and
//! the heal is sent as any heal ([`Sim::heal`]). With s1.f2, once its one use is spent, it heals no
//! more until it ends or is refreshed. Without it, it heals every landing.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{EffectDetail, HealingParameters};

use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;

impl Sim {
    /// The leeches `holder` holds unspent at `now`, by id, with their share and whether a fire
    /// spends them, one of a single use without a cooldown, whose cooldown spends it instead.
    pub(crate) fn unspent_leeches(
        &self,
        holder: EntityId,
        now: Instant,
    ) -> Vec<(EntityId, f32, bool)> {
        let content = &self.content;
        (self.effects.on(holder))
            .filter(|held| !held.state.leeched && held.end.is_none_or(|end| end > now))
            .filter_map(
                |held| match &content.prefabs.get(&held.prefab)?.effect.as_ref()?.detail {
                    EffectDetail::Leech(leech) if leech.cooldown > 0.0 => {
                        let cooled = !self.cooling(holder, &held.prefab, now);
                        cooled.then_some((held.id, leech.health, false))
                    }
                    EffectDetail::Leech(leech) => Some((held.id, leech.health, leech.once)),
                    _ => None,
                },
            )
            .collect()
    }

    /// The heals at `now` of the leeches `holder` holds, those of `only` alone when given, for a
    /// landing of its that dealt `taken`.
    pub(crate) fn leech(
        &mut self,
        holder: EntityId,
        taken: f64,
        now: Instant,
        only: Option<&[EntityId]>,
    ) -> Vec<Outgoing> {
        let mut leeches = self.unspent_leeches(holder, now);
        leeches.retain(|(id, ..)| only.is_none_or(|only| only.contains(id)));
        let content = Arc::clone(&self.content);
        let mut events = Vec::new();
        for (id, share, once) in leeches {
            let path = self.effects.get_mut(id).map(|held| {
                held.state.leeched = once;
                held.prefab.clone()
            });
            let health = (taken * f64::from(share)) as i64;
            if health >= 1 {
                let heal = HealingParameters {
                    health,
                    ..HealingParameters::default()
                };
                events.extend(self.heal(holder, holder, &heal, now));
            }
            // Its fire starts its cooldown again, where it has one, without its ready sound.
            if let Some(path) = path
                && let Some(found) = content.prefabs.get(&path)
            {
                self.cool(holder, (&path, found), now, false, &mut events);
            }
        }
        events
    }
}
