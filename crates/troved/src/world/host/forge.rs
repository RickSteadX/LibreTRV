//! A player's upgrade at a forge (gear upgrade design section 3): the forge windows'
//! `UpgradeItem` names its station by its entity id, which [`WorldHost::station_at`] resolves as a
//! crafting station's, kept only where troved serves its window ([`crafting::serves`]).
//! trove-world checks the upgrade and does it ([`trove_world::Registry::upgrade_item`]); the
//! player and the others of its world are told as of an item changed in place (the encode
//! table's `InventoryChanged` and `EquipmentChanged` rows), and a refusal answers nothing. A
//! preview goes to the player alone (its `UpgradePreviewed` row). Change Aura puts on only the
//! auras the player owns (`super::collections`).

use trove_content::tables::collection_type;
use trove_world::{ForgeRefusal, UpgradeRequest};

use super::{SessionId, WorldHost, crafting};
use crate::world::content::Collected;

/// A forge window's `UpgradeItem`, as the client sends it (`trove_world::forge`), or its
/// `PreviewUpgradeItem`, station 0 and arg −1.
#[derive(Debug, Clone)]
pub(crate) struct UpgradeItem {
    /// The item's slot.
    pub(crate) slot: i64,
    /// The container's registry index, or `trove_world::forge::PLAYER_INVENTORY` for a global
    /// slot.
    pub(crate) container: i64,
    /// The upgrade type.
    pub(crate) upgrade: i64,
    /// The station's entity id, 0 for none.
    pub(crate) station: i64,
    /// The booster's prefab, or empty.
    pub(crate) booster: String,
    /// The gem roll, or −1.
    pub(crate) arg: i64,
}

impl WorldHost {
    /// `session`'s player's `UpgradeItem` (module docs), its rolls seeded from the clock.
    ///
    /// # Errors
    ///
    /// The [`ForgeRefusal`] why nothing changed.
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
        };
        let events = self.registry.upgrade_item(session, &request)?;
        self.route(events, None);
        Ok(())
    }

    /// `session`'s player's `PreviewUpgradeItem`, answered with its own 0x126 (the encode table's
    /// `UpgradePreviewed` row); the window names no station.
    ///
    /// # Errors
    ///
    /// The [`ForgeRefusal`] why nothing is sent.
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
