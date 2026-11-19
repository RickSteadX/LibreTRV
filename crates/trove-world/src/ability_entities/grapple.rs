//! A player's grapple ([`crate::abilities`]; the Lunar Lancer's step LL8): the 0x27E its hook's
//! impact holds starts on that entity, and holds its owner's live grapple to where the entity
//! stands, the point stored once, so a mob that moves is not followed (FACT `FUN_1406e0bc0`,
//! `FUN_1406e3d40`). Its told entry is the official's: the carrier prefab `GRAPPLE_CARRIER` with
//! the 0x27E over it (OBSERVED 4 of 4, troved's encoder). The hold keeps the entity, which goes at
//! the grapple's end, and starts the pull from its player's distance (step LL9).

use std::time::Instant;

use trove_content::tables::{EffectDetail, GRAPPLE_ATTACH_COMPONENT, GrappleAttach};

use super::root_of;
use crate::abilities::{HOLD_SLACK, Hold};
use crate::effects::Effect;
use crate::instance::Sim;

impl Sim {
    /// The start of `effect` on its holder at `now`, when it is a 0x27E (module docs).
    pub(crate) fn hold_grapple(&mut self, effect: &Effect, now: Instant) {
        if effect.component != GRAPPLE_ATTACH_COMPONENT {
            return;
        }
        let found = self.content.prefabs.get(&effect.prefab);
        let Some(EffectDetail::GrappleAttach(GrappleAttach { slot_types, .. })) =
            found.and_then(|found| Some(&found.effect.as_ref()?.detail))
        else {
            return;
        };
        let owner = root_of(&self.ents, effect.holder);
        let (Some(at), Some(&session)) =
            (self.at(effect.holder, now), self.ents.session.get(&owner))
        else {
            return;
        };
        let abilities = &self.content.abilities;
        let Some(player) = self.players.get_mut(&session) else {
            return;
        };
        let feet = player.position.to_array();
        let way: f32 = (0..3).map(|k| (at[k] - feet[k]).powi(2)).sum();
        let hold = Hold {
            at,
            attach: effect.holder,
            last: way.sqrt() + HOLD_SLACK,
            pulled: now,
        };
        if player
            .interaction_mut()
            .hold_grapple(abilities, slot_types, hold)
        {
            tracing::trace!(%owner, "a grapple held");
        }
    }
}
