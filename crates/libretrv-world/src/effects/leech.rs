//! The leech (0x232; FACT `FUN_1406eceb0`): a landing its holder deals that takes health heals the
//! holder int(its damage × s1.f3), the damage as dealt, before the target's health caps it, told as
//! any heal ([`Sim::heal`]); with s1.f2 its one use spent, it heals no more until it ends or is
//! refreshed (INFERRED: a vampiric gem's every critical hit arms the next hit, its text says), and
//! without it heals every landing. One whose base f9 is above 0 heals at a landing only while its
//! holder's cooldown of its path does not run, at full health too, and each fire starts that
//! cooldown again, told as an apply's (OBSERVED, the Delve's vampirism mutator: once per 2 s, none
//! in the 2 s after its add, whose apply starts the cooldown; INFERRED that f9 is the fire's
//! cooldown too) but without its ready sound: the entry's f4 `$SFX_COOLDOWN`, and so its
//! `CooldownComplete`'s sound, came after the add's start alone (OBSERVED, delve runs 1, 2 and 4:
//! 4 of 4 adds, none of the 269 fires' completions; INFERRED that the fire starts it without the
//! apply's wrapper `FUN_14065ccf0`, which names the sound). It hears only a landing the exe names
//! its holder the attacker of: no effect hit on another holder, so no damage over time's tick on a
//! foe, but its holder's
//! own (INFERRED from `FUN_1406699a0`'s +0x38). A leech the f20 of a pass of hits adds, or
//! refreshes from spent, hears that pass's landings after it, in order (INFERRED: trvd puts f20
//! on after the landings, the exe before the hit), so a beam's tick leeches its first landing; one
//! unspent when the pass began heard them already (`Sim::land_all`). Readiness keeps off a leech of
//! energy ([`libretrv_content::tables::Leech::unread`]).

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{EffectDetail, HealingParameters};

use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;

impl Sim {
    /// The leeches `holder` holds unspent at `now`, by id, with their share and whether a fire
    /// spends them, one of a single use without a cooldown, whose cooldown spends it instead
    /// (module docs).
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
            // Its fire starts its cooldown again, where it has one, without its ready sound
            // (module docs).
            if let Some(path) = path
                && let Some(found) = content.prefabs.get(&path)
            {
                self.cool(holder, (&path, found), now, false, &mut events);
            }
        }
        events
    }
}
