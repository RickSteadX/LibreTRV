//! The stun (0x1E4) on its holder (docs/abilities-plan.md step 5): its own mod, `stuneffect`, on
//! the holder's stats or sheet, and on a mob its mind stopped ([`crate::mobs`]) with the AI's stun
//! bit told.

use std::time::Instant;

use trove_content::tables::{Modifier, StatEffect};

use super::{Effect, Held, Parts, find};
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::mobs::sheet::MOVEMENT_SPEED;

/// The label of the stun's own mod (FACT: the stun's constructor `FUN_14079d970` adds it; OBSERVED
/// `stuneffect` in the mobs' 0x0E at 20 of 20 first iceshards hits and with 6 of 6 freezeblast
/// stuns, the note's sections 4.1 and 4.3).
pub(crate) const STUN_EFFECT_LABEL: &str = "stuneffect";

/// The stun's bit in the mob AI's 0x56 f17 (+0x3a0), the value 2 (FACT `FUN_14079dda0`: `|= 2`,
/// replicated; OBSERVED f17 2 at 13 of the 20 first iceshards hits, 3 at one, and 2 on 5 of the 6
/// freezeblast targets, the note's sections 4.1 and 4.3).
pub(crate) const STUN_AI_FLAG: i64 = 2;

/// The stun's own mod: MovementSpeed (stat 8) op 4, Multiply, by 0, labelled `stuneffect`, with
/// the default flags (FACT `FUN_14079d970`; the note's section 3.6: "stat 8, op 4, 0"). Its source
/// is the stun (`mods_source` without s1.f9).
fn stun_effect() -> StatEffect {
    StatEffect {
        modifiers: vec![Modifier {
            stat: MOVEMENT_SPEED as i64,
            op: crate::stats::op::MULTIPLY,
            amount: 0.0,
            label: STUN_EFFECT_LABEL.to_owned(),
            flags: Modifier::DEFAULT_FLAGS,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        }],
        holder_is_source: false,
    }
}

impl Parts<'_> {
    /// The start of the stun `id` on the holder at `held`, at `now`: `stuneffect` on it with the
    /// stun as its source, and on a mob its mind stopped, the stun bit told when no stun held it
    /// before.
    pub(super) fn start_stun(
        &mut self,
        id: EntityId,
        held: Held,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) {
        self.put_mods(id, held, id, &stun_effect(), events);
        let Held::Mob(index) = held else {
            return;
        };
        let Some(mob) = self.mobs.get_mut(index) else {
            return;
        };
        let was = mob.brain.stunned();
        mob.brain.stun(now);
        if !was {
            let event = WorldEvent::MobAiFlags {
                mob: mob.view.entity,
                flags: ai_flags(true),
            };
            self.tell(&event, events);
        }
    }

    /// The end of the stun `effect`, already out of the store, told or silent: on a mob that holds
    /// no other stun its mind goes on, the bit's clearing told with a told end. Its `stuneffect`
    /// goes with the effect's mods (the parent's `end`).
    pub(super) fn end_stun(&mut self, effect: &Effect, told: bool, events: &mut Vec<Outgoing>) {
        if self
            .store
            .on(effect.holder)
            .any(|other| other.state.stunned)
        {
            return;
        }
        let Some(Held::Mob(index)) = find(self.store, self.players, self.mobs, effect.holder)
        else {
            return;
        };
        let Some(mob) = self.mobs.get_mut(index) else {
            return;
        };
        if !mob.brain.stunned() {
            return;
        }
        mob.brain.release_stun();
        if told {
            let event = WorldEvent::MobAiFlags {
                mob: mob.view.entity,
                flags: ai_flags(false),
            };
            self.tell(&event, events);
        }
    }
}

/// A mob's 0x56 f17 as troved holds it: the stun's bit while `stunned`, else none (the only flag
/// troved sets, [`WorldEvent::MobAiFlags`]).
pub(crate) fn ai_flags(stunned: bool) -> i64 {
    if stunned { STUN_AI_FLAG } else { 0 }
}
