//! A player's collect at a Loot Collector (lc/design-lc-final.md section 2): the window's
//! `Deconstruct` names its station by its entity id, which [`WorldHost::station_at`] resolves as a
//! forge's, kept when it is one of the [`crafting::DECONSTRUCTORS`] whose interaction requirement
//! (0x1DE) the player meets, as a craft's station's. trove-world checks and collects each item
//! ([`trove_world::Registry::deconstruct`]); the player and the others of its world are told as of
//! any inventory change, and the player alone of the items that failed (the encode table's
//! `DeconstructFailed` row). A row's lock is kept the same way ([`WorldHost::set_lock`]), and a
//! `BuyBack` is done at the station found the same way ([`trove_world::Registry::buy_back`]).

use std::sync::Arc;

use trove_content::tables::{RecipeItem, Requirement, Station};
use trove_store::Store;
use trove_world::InventoryError;

use super::{SessionId, WorldHost, crafting, unlocks};

/// A Loot Collector window's `Deconstruct` or `BuyBack`, as the client sends it.
#[derive(Debug, Clone)]
pub(crate) struct Deconstruct {
    /// Which of the two.
    pub(crate) operation: Operation,
    /// Each item's global slot and count, or of a Buy Back each record's key and count, in the
    /// window's order.
    pub(crate) items: Vec<(i64, i64)>,
    /// The station's entity id.
    pub(crate) station: i64,
}

/// What a [`Deconstruct`] asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    /// `Deconstruct`: the items collected.
    Collect,
    /// `BuyBack`: the records bought back.
    BuyBack,
}

/// The wall clock's Unix milliseconds, which the Loot Collector's records note.
pub(super) fn unix_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

impl WorldHost {
    /// `session`'s player's `Deconstruct` or `BuyBack` (module docs).
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`].
    pub(crate) fn deconstruct(
        &mut self,
        store: &mut Store,
        session: SessionId,
        request: &Deconstruct,
    ) -> Result<(), InventoryError> {
        let station = self.station_at(session, request.station);
        let station = station.and_then(|(at, station)| {
            let kind = station.upgrades.as_ref()?.kind;
            let served = crafting::DECONSTRUCTORS.contains(&kind);
            (served && self.meets(store, session, &station)).then_some((at, kind))
        });
        let (items, now) = (&request.items, unix_ms());
        let events = match request.operation {
            Operation::Collect => self.registry.deconstruct(session, items, station, now)?,
            Operation::BuyBack => self.registry.buy_back(session, items, station, now)?,
        };
        self.route(events, None);
        Ok(())
    }

    /// `SetDeconstructLocked` of `session`'s player: `item` locked or unlocked
    /// ([`trove_world::Registry::set_lock`]).
    pub(crate) fn set_lock(
        &mut self,
        session: SessionId,
        item: i64,
        locked: bool,
    ) -> Result<(), InventoryError> {
        let events = self.registry.set_lock(session, item, locked)?;
        self.route(events, None);
        Ok(())
    }

    /// Whether `session`'s player meets `station`'s interaction requirement, as a craft's.
    fn meets(&self, store: &mut Store, session: SessionId, station: &Station) -> bool {
        let Some(member) = self.members.get(&session) else {
            return false;
        };
        let owned = store.profile().owned_classes(member.account);
        let (owned, players) = (owned.unwrap_or_default(), self.entry.players());
        let content = Arc::clone(self.registry.content());
        let lacks = |result: &RecipeItem| unlocks::lacks(&content, players, member, &owned, result);
        let requirements = Requirement::list(&station.requirement);
        let mastery = member.mastery.level;
        self.registry.meets(session, &requirements, &lacks, mastery)
    }
}
