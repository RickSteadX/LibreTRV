//! A player's upgrade at a forge.

use libretrv_content::tables::collection_type;
use libretrv_world::{ForgeRefusal, UpgradeRequest, WorldEvent};

use super::{SessionId, WorldHost, crafting};
use crate::world::content::Collected;

/// A forge window's `UpgradeItem`, as the client sends it (`libretrv_world::forge`), or its
/// `PreviewUpgradeItem`, station 0 and arg -1.
#[derive(Debug, Clone)]
pub(crate) struct UpgradeItem {
    pub(crate) slot: i64,
    /// The container's registry index, or `libretrv_world::forge::PLAYER_INVENTORY` for a global
    /// slot.
    pub(crate) container: i64,
    pub(crate) upgrade: i64,
    /// The station's entity id, 0 for none.
    pub(crate) station: i64,
    /// The booster's prefab, or empty.
    pub(crate) booster: String,
    /// The gem roll, or -1.
    pub(crate) arg: i64,
}

impl WorldHost {
    /// `session`'s player's `UpgradeItem`, its rolls seeded from the clock.
    pub(crate) fn upgrade_item(
        &mut self,
        session: SessionId,
        item: &UpgradeItem,
    ) -> Result<(), ForgeRefusal> {
        let station = self
            .station_at(session, item.station)
            .filter(|(_, station)| {
                station.upgrades.is_some() && crafting::serves(station, self.registry.content())
            });
        let (none, players) = (Collected::default(), self.entry.players());
        let collected = (self.members.get(&session)).map_or(&none, |member| &member.collected);
        let owns_aura = |key: &str| players.owns_of(collected, collection_type::AURA, key);
        let request = UpgradeRequest {
            slot: item.slot,
            container: item.container,
            upgrade: item.upgrade,
            station: station.as_ref().map(|(at, station)| (*at, station)),
            booster: &item.booster,
            arg: item.arg,
            seed: crate::admin::roll_seed(),
            owns_aura: &owns_aura,
            chaos_event: self.chaos_event(),
        };
        let materials = self.registry.upgrade_materials(session, &request);
        let events = self.registry.upgrade_item(session, &request)?;
        // A gem's upgrade is told with its result and counted as it is routed (`count`); a piece
        // of gear's at a station is a forging.
        let gem =
            (events.iter()).any(|out| matches!(out.event, WorldEvent::UpgradeFinished { .. }));
        let forged = !gem && station.is_some();
        self.route(events, None);
        if forged {
            self.count_forged(session);
        }
        let upgraded = libretrv_world::adventures::Event::Upgraded {
            kind: item.upgrade,
            materials: &materials,
        };
        self.adventure_event(session, &upgraded);
        Ok(())
    }

    /// `session`'s player's `PreviewUpgradeItem`, answered with its own 0x126; the window names
    /// no station.
    pub(crate) fn preview_upgrade(
        &mut self,
        session: SessionId,
        item: &UpgradeItem,
    ) -> Result<(), ForgeRefusal> {
        let (none, players) = (Collected::default(), self.entry.players());
        let collected = (self.members.get(&session)).map_or(&none, |member| &member.collected);
        let owns_aura = |key: &str| players.owns_of(collected, collection_type::AURA, key);
        let request = UpgradeRequest {
            slot: item.slot,
            container: item.container,
            upgrade: item.upgrade,
            station: None,
            booster: &item.booster,
            arg: item.arg,
            seed: crate::admin::roll_seed(),
            owns_aura: &owns_aura,
            chaos_event: self.chaos_event(),
        };
        let events = self.registry.preview_upgrade(session, &request)?;
        self.route(events, None);
        Ok(())
    }

    /// `session`'s player's `ClearStoredItem`: its preview forgotten, nothing sent.
    pub(crate) fn clear_stored_item(&mut self, session: SessionId) {
        self.registry.clear_stored_item(session);
    }
}
