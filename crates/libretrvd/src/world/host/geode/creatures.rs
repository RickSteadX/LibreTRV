//! A cave's births on the wire (`libretrv_world::geode::spawners` bears them).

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
