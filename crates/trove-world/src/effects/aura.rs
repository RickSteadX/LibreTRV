//! The aura (0x240; FACT `FUN_140600970`, `FUN_140600b60`, `FUN_140600ae0`, the Lunar Lancer's
//! map-exe section 4): a held 0x5C of its s1.f0 to f3, its list its children, told as a held 0x5C
//! is. CanApply refuses a new copy beside a held one of its prefab, of any caster, or with s1.f6
//! of the same caster. It ends when its source goes, which troved takes as the 0x108 that applied
//! it (INFERRED, the Lunar Lancer's D21: every install aura's s1.f4 is 1, not a reach in blocks):
//! it is held while that 0x108's fires find its holder, and ends at the first fire that does not,
//! or with that 0x108, whatever its s1.f11. So the Blessing of the Moon's buff and damage over
//! time hold while their holder stands in its area and go within a fire of its leaving.

use trove_content::tables::{AURA_COMPONENT, Applies};

use crate::events::{EntityId, Outgoing};
use crate::instance::Sim;

impl Sim {
    /// Whether what a 0x108 applies, `applies`, is an aura.
    pub(super) fn spreads_aura(&self, applies: &Applies) -> bool {
        let found = self.content.prefabs.get(&applies.effect);
        found
            .and_then(|found| found.effect.as_ref())
            .is_some_and(|effect| effect.component == AURA_COMPONENT)
    }

    /// Ends, told, the auras the 0x108 `pulse` applied whose holders its fire did not find, of
    /// `found` (module docs).
    pub(super) fn end_unfound(
        &mut self,
        pulse: EntityId,
        found: &[EntityId],
        events: &mut Vec<Outgoing>,
    ) {
        let left: Vec<EntityId> = (self.effects.iter())
            .filter(|held| held.parent == Some(pulse) && held.component == AURA_COMPONENT)
            .filter(|held| !found.contains(&held.holder))
            .map(|held| held.id)
            .collect();
        for aura in left {
            self.end_effect(aura, true, events);
        }
    }
}
