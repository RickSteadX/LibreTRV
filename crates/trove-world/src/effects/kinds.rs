//! Where the kinds' own rules meet the store (docs/abilities-plan.md step 5): the state each kind
//! keeps on a held effect, and the start and end of a stun ([`super::stun`]) and of a damage over
//! time ([`super::dot`]) at the store's add and end. A shield ([`super::shield`]) needs no start of
//! its own beyond its state: it acts in the instance's hit application.

use std::time::Instant;

use trove_content::tables::EffectDetail;

use super::{Effect, Held, KindState, Parts};
use crate::events::{EntityId, Outgoing};

impl KindState {
    /// The state of an effect of kind `detail` added at `start`: a damage over time's first tick
    /// ([`super::dot::first_tick`]), a stun holding, a shield registered with no hit counted.
    #[must_use]
    pub(crate) fn starting(detail: &EffectDetail, start: Instant) -> Self {
        match detail {
            EffectDetail::Damage(damage) => Self {
                next_tick: super::dot::first_tick(damage, start),
                ..Self::default()
            },
            EffectDetail::Stun(_) => Self {
                stunned: true,
                ..Self::default()
            },
            EffectDetail::Shield { .. } => Self {
                shield_hits: Some(0),
                ..Self::default()
            },
            _ => Self::default(),
        }
    }
}

impl Parts<'_> {
    /// The kind's start of the effect `id` just added to the holder at `held`, at `now`.
    pub(super) fn kind_started(
        &mut self,
        id: EntityId,
        held: Held,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) {
        let Some(effect) = self.store.get(id).cloned() else {
            return;
        };
        if effect.state.stunned {
            self.start_stun(id, held, now, events);
        }
        if effect.component == super::dot::DAMAGE_OVER_TIME {
            self.start_damage(&effect);
        }
    }

    /// The kind's end of `effect`, just taken from the store, told or silent.
    pub(super) fn kind_ended(&mut self, effect: &Effect, told: bool, events: &mut Vec<Outgoing>) {
        if effect.state.stunned {
            self.end_stun(effect, told, events);
        }
        if effect.component == super::dot::DAMAGE_OVER_TIME {
            self.end_damage(effect, told);
        }
    }
}

#[cfg(test)]
mod tests;
