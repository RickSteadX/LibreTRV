//! The taunt (0x296) on its holder (knight step KN6; FACT `FUN_1407a2840`, `FUN_1407a2780`,
//! `FUN_1407a2ba0`): at each tick a mob holds one, its chase takes the taunt's caster wherever that
//! is a valid target, one the mobs may take ([`crate::mobs`]); the newest held whose caster is
//! valid wins (INFERRED: the last to run). Its end clears the mob's target, so that it picks anew
//! by its own rule, unless another taunt still holds it. On a player it does nothing. One naming
//! its parent (f3 1) is a minion's swing's, whose caster is the minion (the Dino Tamer's step DT1).
//!
//! One with a finder of its own (the Solarion's step SO7; FACT the same functions) runs it about
//! its caster at its add and every [`FIND_PERIOD`] after, and keeps the minds found, the mobs and
//! the walking minions ([`crate::ability_entities`]'s walker). At each tick each of them takes the
//! taunt's holder as its target where that is a valid one for it, the newest such taunt winning,
//! and a walker's picks wait meanwhile. The holder's own target is left alone until the end, which
//! clears it as above; what was found keeps its target then.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::Effect;
use crate::ability_entities::finder;
use crate::events::EntityId;
use crate::instance::Sim;

/// How often a taunt's finder runs anew (FACT `FUN_1407a2840`, its period at +0x6C0).
pub const FIND_PERIOD: Duration = Duration::from_secs(1);

impl Sim {
    /// The taunter each mob chases at this tick, of those `quarry` holds (`Sim::quarry`): the
    /// newest taunt's whose taunter is there (module docs).
    pub(crate) fn taunters(&self, quarry: &[(EntityId, [f32; 3])]) -> BTreeMap<EntityId, EntityId> {
        let valid = |taunter: EntityId| quarry.iter().any(|&(id, _)| id == taunter);
        let mut newest: BTreeMap<EntityId, (&Effect, EntityId)> = BTreeMap::new();
        let held = self
            .taunts()
            .filter(|&(_, mind, taunter)| valid(taunter) && self.ents.brain.contains_key(&mind));
        for (effect, mind, taunter) in held {
            let last = newest.entry(mind).or_insert((effect, taunter));
            if (effect.start, effect.id) > (last.0.start, last.0.id) {
                *last = (effect, taunter);
            }
        }
        (newest.into_iter())
            .map(|(mind, (_, taunter))| (mind, taunter))
            .collect()
    }

    /// The holders each walking minion's taunts turn it to at this tick, the newest taunt's first
    /// (module docs): `Sim::walker` takes the first of its foes.
    pub(crate) fn walker_taunts(&self) -> BTreeMap<EntityId, Vec<EntityId>> {
        let mut held: BTreeMap<EntityId, Vec<(&Effect, EntityId)>> = BTreeMap::new();
        let walks = |mind: &EntityId| {
            (self.ents.minion.get(mind)).is_some_and(|minion| minion.walker.is_some())
        };
        for (effect, mind, taunter) in self.taunts().filter(|(_, mind, _)| walks(mind)) {
            held.entry(mind).or_default().push((effect, taunter));
        }
        let newest_first = |(mind, mut taunts): (EntityId, Vec<(&Effect, EntityId)>)| {
            taunts.sort_by_key(|(effect, _)| Reverse((effect.start, effect.id)));
            (mind, taunts.into_iter().map(|(_, holder)| holder).collect())
        };
        held.into_iter().map(newest_first).collect()
    }

    /// Each held taunt with a mind it turns and to whom: its holder to its caster, or what its
    /// finder found to its holder.
    fn taunts(&self) -> impl Iterator<Item = (&Effect, EntityId, EntityId)> {
        self.effects.iter().flat_map(|effect| {
            let own = effect
                .state
                .taunts
                .then_some((effect, effect.holder, effect.caster));
            let found = effect.state.turned.iter().flatten();
            own.into_iter()
                .chain(found.map(move |&mind| (effect, mind, effect.holder)))
        })
    }

    /// The find at `now` of the held taunt `id`'s finder about its caster (module docs): the minds
    /// it keeps, its next a period on.
    pub(super) fn find_turned(&mut self, id: EntityId, now: Instant) {
        let content = Arc::clone(&self.content);
        let Some(effect) = self.effects.get(id) else {
            return;
        };
        let found = content.prefabs.get(&effect.prefab);
        let Some(finder) = found.and_then(|found| found.finder.as_ref()) else {
            return;
        };
        let caster = effect.caster;
        let minded = |sim: &Sim, mind: &EntityId| {
            let walks = sim
                .ents
                .minion
                .get(mind)
                .is_some_and(|m| m.walker.is_some());
            walks || sim.ents.brain.contains_key(mind)
        };
        let mut minds = finder::find(self, caster, finder, now);
        minds.retain(|mind| minded(self, mind));
        if let Some(effect) = self.effects.get_mut(id) {
            effect.state.turned = Some(minds);
            effect.state.next_fire = now.checked_add(FIND_PERIOD);
        }
    }

    /// The end of the taunt `effect`, already out of the store: a mob that holds no other of its
    /// caster picks anew at its next chase tick.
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
