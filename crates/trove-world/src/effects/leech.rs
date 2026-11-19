//! The leech (0x232; FACT `FUN_1406eceb0`, the Tomb Raiser's map-exe section 4 and step TR9): a
//! landing its holder deals that takes health heals the holder int(its damage × s1.f3), the damage
//! as dealt, before the target's health caps it, told as any heal ([`Sim::heal`]); with s1.f2 its
//! one use spent, it heals no more until it ends or is refreshed (INFERRED: a vampiric gem's every
//! critical hit arms the next hit, its text says), and without it heals every landing. It hears
//! only a landing the exe names its holder the attacker of: no effect hit on another holder, so no
//! damage over time's tick on a foe, but its holder's own (INFERRED from `FUN_1406699a0`'s +0x38;
//! the Revenant's design, 2.1). A leech the f20 of a pass of hits adds, or refreshes from
//! spent, hears that pass's landings after it, in order (INFERRED, the design's D9: troved puts f20
//! on after the landings, the exe before the hit), so a beam's tick leeches its first landing; one
//! unspent when the pass began heard them already (`Sim::land_all`). Readiness keeps off a leech of
//! energy or of a cooldown ([`trove_content::tables::Leech::unread`]).

use std::time::Instant;

use trove_content::tables::{EffectDetail, HealingParameters};

use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;

impl Sim {
    /// The leeches `holder` holds unspent at `now`, by id, with their share and whether they heal
    /// once (module docs).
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
                    EffectDetail::Leech(leech) => Some((held.id, leech.health, leech.once)),
                    _ => None,
                },
            )
            .collect()
    }

    /// The heals at `now` of the leeches `holder` holds, those of `only` alone when given, for a
    /// landing of its that dealt `taken` (module docs).
    pub(crate) fn leech(
        &mut self,
        holder: EntityId,
        taken: f64,
        now: Instant,
        only: Option<&[EntityId]>,
    ) -> Vec<Outgoing> {
        let mut leeches = self.unspent_leeches(holder, now);
        leeches.retain(|(id, ..)| only.is_none_or(|only| only.contains(id)));
        let mut events = Vec::new();
        for (id, share, once) in leeches {
            if let Some(held) = self.effects.get_mut(id) {
                held.state.leeched = once;
            }
            #[allow(clippy::cast_possible_truncation)]
            let health = (taken * f64::from(share)) as i64;
            if health >= 1 {
                let heal = HealingParameters {
                    health,
                    ..HealingParameters::default()
                };
                events.extend(self.heal(holder, holder, &heal, now));
            }
        }
        events
    }
}
