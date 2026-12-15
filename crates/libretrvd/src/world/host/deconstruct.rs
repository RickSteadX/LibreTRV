//! A player's collect at a Loot Collector: the window's `Deconstruct` names its station by its
//! entity id, which [`WorldHost::station_at`] resolves as a forge's, kept when it is one of the
//! [`crafting::DECONSTRUCTORS`] whose interaction requirement (0x1DE) the player meets, as a
//! craft's station's. libretrv-world checks and collects each item
//! ([`libretrv_world::Registry::deconstruct`]); the player and the others of its world are told as of
//! any inventory change, and the player alone of the items that failed (the encode table's
//! `DeconstructFailed` row). A row's lock is kept the same way ([`WorldHost::set_lock`]), and a
//! `BuyBack` is done at the station found the same way ([`libretrv_world::Registry::buy_back`]). Each
//! piece collected gives its player its style, its own look's model, else its prefab's (FACT quest
//! text "Collect All ... unlock styles"; OBSERVED style grants beside `Deconstruct`; the key
//! INFERRED), kept as its row
//! (`super::collections`), which pays its mastery: 10 points for a Helmet's, 1 for any other's
//! (`super::progress`). A fish collected joins its player's Fish collection (0x1BC field 13) by its
//! item path, the first of a species paying the Fish source's mastery (FACT the texts "Loot Collect
//! it to gain resources and add it to your collection", "New Fish Species!").

use std::sync::Arc;

use libretrv_content::tables::collection_type::{EQUIPMENT_APPEARANCE, FISH};
use libretrv_content::tables::{RecipeItem, Requirement, Station, item_type};
use libretrv_store::Store;
use libretrv_world::deconstruct::DeconstructRecord;
use libretrv_world::{InventoryError, Outgoing, WorldEvent};
use tracing::warn;

use super::{SessionId, WorldHost, crafting, unlocks};

/// A Loot Collector window's `Deconstruct` or `BuyBack`, as the client sends it.
#[derive(Debug, Clone)]
pub(crate) struct Deconstruct {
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

/// The records of the items a collect among `events` took.
fn collected_records(events: &[Outgoing]) -> impl Iterator<Item = &DeconstructRecord> {
    let logs = events.iter().filter_map(|out| match &out.event {
        WorldEvent::Deconstructed { log, .. } => Some(log),
        _ => None,
    });
    logs.flatten().filter_map(|(_, record)| record.as_ref())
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
        // Its yields are gained for what it took, a buy-back gives back (`bag`).
        let events = match request.operation {
            Operation::Collect => self.moved_by(super::BagCause::Exchanged, |host| {
                host.registry.deconstruct(session, items, station, now)
            })?,
            Operation::BuyBack => self.moved_by(super::BagCause::Moved, |host| {
                host.registry.buy_back(session, items, station, now)
            })?,
        };
        let (styles, fish) = match request.operation {
            Operation::Collect => (self.styles_collected(&events), self.fish_collected(&events)),
            Operation::BuyBack => (Vec::new(), Vec::new()),
        };
        self.route(events, None);
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return Ok(());
        };
        let given = (styles.iter()).map(|style| (EQUIPMENT_APPEARANCE, style.as_str()));
        let given = given.chain(fish.iter().map(|fish| (FISH, fish.as_str())));
        match self.collect(store, account, given) {
            Ok(new) => self.show_collected(store, session, &new, true),
            Err(error) => warn!(%error, "a style collected was not stored"),
        }
        Ok(())
    }

    /// The styles of the pieces a collect among `events` took: each record's item's model
    /// (0x4A), its own look's, else its prefab's, which the player now owns as its style (module
    /// docs).
    fn styles_collected(&self, events: &[Outgoing]) -> Vec<String> {
        let content = self.registry.content();
        let models = collected_records(events).filter_map(|record| {
            let item = &record.item;
            let own = item.data.look().map(|look| look.blueprint.clone());
            own.or_else(|| content.items.get(&item.prefab)?.blueprint.clone())
        });
        models.collect()
    }

    /// The fish a collect among `events` took, by their item paths (item type Fish, whatever
    /// their version): each joins its player's Fish collection, which pays its mastery the first
    /// time (module docs).
    fn fish_collected(&self, events: &[Outgoing]) -> Vec<String> {
        let content = self.registry.content();
        let fish = collected_records(events).filter(|record| {
            let def = content.items.get(&record.item.prefab);
            def.is_some_and(|def| def.item_type == item_type::FISH)
        });
        fish.map(|record| record.item.prefab.clone()).collect()
    }

    /// `SetDeconstructLocked` of `session`'s player: `item` locked or unlocked
    /// ([`libretrv_world::Registry::set_lock`]), which moves its `deconstructlocked` objectives.
    pub(crate) fn set_lock(
        &mut self,
        session: SessionId,
        item: i64,
        locked: bool,
    ) -> Result<(), InventoryError> {
        let events = self.registry.set_lock(session, item, locked)?;
        self.route(events, None);
        let event = libretrv_world::adventures::Event::DeconstructLocked;
        self.adventure_event(session, &event);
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
        let wall = self.registry.wall_ms(std::time::Instant::now());
        let (completed, tagged, host) = super::golden_thread::player_tests(member, &content, wall);
        self.registry.meets_with(
            session,
            &requirements,
            (&lacks, &completed, &tagged),
            (mastery, &host),
        )
    }
}
