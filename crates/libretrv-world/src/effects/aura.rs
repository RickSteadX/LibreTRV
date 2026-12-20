//! The aura (0x240; `FUN_140600970`, `FUN_140600b60`, `FUN_140600ae0`): a held 0x5C of its
//! s1.f0 to f3, its list its children, sent as a held 0x5C is.

use libretrv_content::tables::{AURA_COMPONENT, Applies};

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
    /// `found`.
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
