//! The linked portals of a world ([`libretrv_content::tables::LINKED_PORTAL_COMPONENT`]): the geode
//! hub's transit portals, two blue and two green in its entry (its 0x29C service holds
//! two collections of two portals).

use libretrv_world::{EntityId, SessionId};

use super::WorldHost;
use crate::protocol;
use crate::world::content::{spawn_position, spawn_prefab};

impl WorldHost {
    /// Where a begin on `subject` takes `session`'s player when it is a linked portal of the
    /// player's world; `None` for any other entity.
    pub(super) fn linked_portal(&self, session: SessionId, subject: i64) -> Option<[f32; 3]> {
        let subject = EntityId(u64::try_from(subject).ok()?);
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let book = &self.registry.content().portals;
        let spawns = (self.shown_entry(session).into_iter())
            .flat_map(|entry| entry.spawn_burst())
            .filter_map(|spawn| {
                let colour = book.linked(spawn_prefab(spawn)?.trim_start_matches('!'))?;
                let entity = spawn.entity_id.map(EntityId);
                Some((entity, colour, spawn_position(spawn)?))
            });
        let objects = instance.objects().filter_map(|object| {
            let at = protocol::placed_object_position(object.cell.to_array());
            Some((object.entity, book.linked(&object.path)?, at))
        });
        let portals: Vec<_> = spawns.chain(objects).collect();
        let at = (portals.iter()).position(|(entity, ..)| *entity == Some(subject))?;
        let colour = portals[at].1;
        let after = portals[at + 1..].iter().chain(&portals[..at]);
        let (_, _, to) = after.into_iter().find(|(_, other, _)| *other == colour)?;
        Some(*to)
    }
}
