//! The taunt (0x296) on its holder (knight step KN6; FACT `FUN_1407a2840`, `FUN_1407a2780`,
//! `FUN_1407a2ba0`): at each tick a mob holds one, its chase takes the taunt's caster wherever that
//! is a valid target, one the mobs may take ([`crate::mobs`]); the newest held whose caster is
//! valid wins (INFERRED: the last to run). Its end clears the mob's target, so that it picks anew
//! by its own rule, unless another taunt still holds it. On a player it does nothing.

use std::collections::BTreeMap;

use super::Effect;
use crate::events::EntityId;
use crate::instance::Sim;

impl Sim {
    /// The taunter each mob chases at this tick, of those `quarry` holds (`Sim::quarry`): the
    /// caster of the newest taunt it holds whose caster is there.
    pub(crate) fn taunters(&self, quarry: &[(EntityId, [f32; 3])]) -> BTreeMap<EntityId, EntityId> {
        let valid = |caster: EntityId| quarry.iter().any(|&(id, _)| id == caster);
        let mut newest: BTreeMap<EntityId, &Effect> = BTreeMap::new();
        let held =
            (self.effects.iter()).filter(|effect| effect.state.taunts && valid(effect.caster));
        for effect in held.filter(|effect| self.ents.brain.contains_key(&effect.holder)) {
            let last = newest.entry(effect.holder).or_insert(effect);
            if (effect.start, effect.id) > (last.start, last.id) {
                *last = effect;
            }
        }
        (newest.into_iter())
            .map(|(holder, effect)| (holder, effect.caster))
            .collect()
    }

    /// The end of the taunt `effect`, already out of the store: a mob that holds no other picks
    /// anew at its next chase tick.
    pub(super) fn end_taunt(&mut self, effect: &Effect) {
        let held = self
            .effects
            .on(effect.holder)
            .any(|other| other.state.taunts);
        if let Some(mind) = self.ents.brain.get_mut(&effect.holder).filter(|_| !held) {
            mind.ai.untaunt();
        }
    }
}
