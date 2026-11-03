//! Where the kinds' own rules meet the store (docs/abilities-plan.md step 5): the state each kind
//! keeps on a held effect, and the start and end of a stun ([`super::stun`]) and of a damage over
//! time ([`super::dot`]) at the store's add and end. A shield ([`super::shield`]) needs no start of
//! its own beyond its state: it acts in the instance's hit application.

use std::time::Instant;

use trove_content::tables::{EffectDetail, SlotHide, TextKey};

use super::{Effect, KindState};
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;

impl KindState {
    /// The state of an effect of kind `detail` added at `start`: a damage over time's first tick
    /// ([`super::dot::first_tick`]), a stun holding, a shield registered with no hit counted, a
    /// periodic self-apply's, spawner's or converter's first fire ([`super::periodic`]), a scale by
    /// health's factor (`super::scale`).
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
            EffectDetail::Periodic(periodic) => Self {
                next_fire: super::periodic::first_fire(periodic, start),
                ..Self::default()
            },
            EffectDetail::Pulse(pulse) => Self {
                next_fire: super::periodic::first_pulse(pulse, start),
                ..Self::default()
            },
            EffectDetail::Convert(_) => Self {
                next_fire: Some(start),
                ..Self::default()
            },
            EffectDetail::Scale(scale) => Self {
                scale: Some(scale.factor),
                ..Self::default()
            },
            EffectDetail::Resize { factor, .. } => Self {
                scale: Some(*factor),
                ..Self::default()
            },
            _ => Self::default(),
        }
    }
}

impl Sim {
    /// The text keys `holder`'s held 0x278s name, in the order they went on.
    pub(crate) fn worn_keys(&self, holder: EntityId) -> Vec<TextKey> {
        self.effects
            .on(holder)
            .filter_map(|effect| self.content.prefabs.get(&effect.prefab)?.effect.as_ref())
            .filter_map(|found| match &found.detail {
                EffectDetail::Keys(keys) => Some(keys.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// The reason bits `holder`'s held 0x298s set in its slot type `slot`'s hide flags.
    pub(crate) fn hide_mask(&self, holder: EntityId, slot: i64) -> i64 {
        self.effects
            .on(holder)
            .filter_map(|effect| self.slot_hide(effect))
            .filter(|hide| hide.slot == slot)
            .fold(0, |mask, hide| mask | hide.reason)
    }

    /// The hide `effect` is, if it is one.
    fn slot_hide(&self, effect: &Effect) -> Option<SlotHide> {
        match self
            .content
            .prefabs
            .get(&effect.prefab)?
            .effect
            .as_ref()?
            .detail
        {
            EffectDetail::SlotHide(hide) => Some(hide),
            _ => None,
        }
    }

    /// Tells every player the hide flags that the 0x298 `effect` just changed on its player.
    fn tell_slot_hide(&self, effect: &Effect, events: &mut Vec<Outgoing>) {
        let Some(hide) = self.slot_hide(effect) else {
            return;
        };
        if self.ents.session.contains_key(&effect.holder) {
            let event = WorldEvent::SlotHidden {
                player: effect.holder,
                slot: hide.slot,
                mask: self.hide_mask(effect.holder, hide.slot),
            };
            events.extend(self.to_all(&event));
        }
    }

    /// The kind's start of the effect `id` just added to its holder, at `now`.
    pub(super) fn kind_started(&mut self, id: EntityId, now: Instant, events: &mut Vec<Outgoing>) {
        let Some(effect) = self.effects.get(id).cloned() else {
            return;
        };
        if effect.state.stunned {
            self.start_stun(id, effect.holder, now, events);
        }
        if effect.component == super::dot::DAMAGE_OVER_TIME {
            self.start_damage(&effect);
        }
        self.tell_slot_hide(&effect, events);
        self.tell_resized(&effect, events);
    }

    /// The kind's end of `effect`, just taken from the store, told or silent.
    pub(super) fn kind_ended(&mut self, effect: &Effect, told: bool, events: &mut Vec<Outgoing>) {
        if effect.state.stunned {
            self.end_stun(effect, told, events);
        }
        if effect.component == super::dot::DAMAGE_OVER_TIME {
            self.end_damage(effect, told);
        }
        if told {
            self.tell_slot_hide(effect, events);
            self.tell_resized(effect, events);
        }
    }
}

#[cfg(test)]
mod tests;
