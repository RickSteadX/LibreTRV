//! A cave's births on the wire (G7a; `libretrv_world::geode::spawners` bears them).
//!
//! A cave creature, a blastflower or a critter, is born over its own prefab as a delve's asset
//! birth is (`WorldHost::mob_birth` → `delve_mob_birth`, its `MobView::delve` set): 0x2E, 0x16,
//! 0x56, 0xD4 f1 its tags (a critter's `tierN`), 0x0E f0 its told stats and f1 its own effects'
//! mods (MAX HEALTH 100, NO HEAL), 0x02 f22 its health, 0xDE f1 and its states' component. A
//! `skittish` or `wanderer` brain's states run on 0x21A, 0xDE f1 269, and its activation and
//! state changes name 0x21A too; every other one's, and a standing one's, on 0x76, 59 (OBSERVED
//! gap-1-9 §5; `content::own_states_wire`).
//! The column view removes a creature at view exit and sends it whole again at entry
//! (`Instance::shown_mob`), in the same form.

use libretrv_entity::wires;
use libretrv_world::{EntityId, SessionId};

use crate::world::host::WorldHost;

impl WorldHost {
    /// The component the states of the mob `mob` of `to`'s world run on: its own prefab's brain's
    /// for an own-prefab birth that walks (`content::own_states_wire`), else 0x76.
    pub(in crate::world::host) fn states_wire(&self, to: SessionId, mob: EntityId) -> u64 {
        let world = self.registry.world_of(to);
        let view = world.and_then(|world| self.registry.instance(world)?.mob(mob));
        let own = view.filter(|view| view.delve.is_some() && view.stance.walks());
        let prefab = own.and_then(|view| self.registry.content().prefabs.get(&view.kind));
        prefab.map_or(wires::BEHAVIOUR, crate::world::content::own_states_wire)
    }
}
