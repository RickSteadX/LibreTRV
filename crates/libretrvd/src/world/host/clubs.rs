//! The world host's part of clubs: a club's making, the Club Card the player uses, or the first of
//! its bag for `/club new`, taken in the commit that stores the club (`crate::clubs::create`); a
//! club's world's zone records, which its `worldpermissions` service shows at each entry and
//! each changed one after; the club answers that are world notices; and its services
//! (`crate::protocol::clubs::ClubWorldServices`): the `clubchest` and `officerchest` of its chests
//! (`libretrv_world::chests`), which each player's entry shows filled, a move's change to every
//! player of the world, and the moves name; in a club's world a new club's vault, fixtures,
//! fixture places and adventure board.
//!
//! A used Club Card waits on the bar while its name is judged, as the official server shows it
//! (OBSERVED 3): its client is sent the card out of the bag and on bar slot
//! [`CARD_ESCROW_SLOT`] under a fresh id, then, once answered, the bar slot empty and, for a
//! refusal, the card back where it was. Only the client sees this; the card stays in the bag
//! until the commit that makes the club takes it.

use std::sync::PoisonError;
use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_store::{
    AccountId, Actor, ClubRecord, ItemRow, NewClub, Store, StoreError, WorldId, WorldKind,
};
use libretrv_world::chests::ChestKind;
use libretrv_world::clubs::ClubType;
use libretrv_world::inventory::{InventoryChange, InventoryUpdate, Slot};
use libretrv_world::{ContainerKind, EntityId, GrantError, SessionId, WorldError};
use tracing::{debug, error, warn};

use super::{CHEST_SERVICE, Delivery, WorldHost};
use crate::protocol::clubs::{
    ClubWorldServices, FixtureServices, WORLD_PERMISSIONS, club_entry_bodies,
    world_permissions_body, world_permissions_delta,
};
use crate::world::content::ServiceEntity;

/// The bar slot a used Club Card waits on while its name is judged (OBSERVED 3; the capture's bar
/// holds nothing else there).
pub(crate) const CARD_ESCROW_SLOT: usize = 29;

/// Where a player holds a Club Card ([`WorldHost::club_card_to_escrow`]).
struct HeldCard {
    session: SessionId,
    entity: u64,
    kind: ContainerKind,
    at: usize,
    /// Its container's size.
    size: usize,
    /// What its slot holds.
    slot: Slot,
}

impl HeldCard {
    /// Its slot holding `now`: the same entity kept when a count is left of the card's stack.
    fn change(&self, now: Option<Slot>) -> InventoryChange {
        let kept = match &now {
            Some(slot) if slot.count > 1 => vec![self.at],
            _ => Vec::new(),
        };
        InventoryChange {
            container: self.kind,
            size: self.size,
            slots: vec![(self.at, now)],
            kept,
            patched: Vec::new(),
            trashed: Vec::new(),
        }
    }
}

/// What [`WorldHost::create_with_club_card`] did.
pub(crate) enum CardTake {
    /// The club, stored with the card's take.
    Made(Box<ClubRecord>),
    /// The player holds the card no more.
    NoCard,
    /// A live club took the name meanwhile.
    NameTaken,
    /// The store failed; nothing changed.
    Failed,
}

impl WorldHost {
    /// The Club Card `item` that `account`'s player holds where a use may take it
    /// ([`libretrv_world::inventory::Inventory::usable`]), or with `None` the first Club Card or
    /// Vault Club Card of its bag, and the type of club it makes (0x19E s1 f0, FACT).
    pub(crate) fn club_card(
        &self,
        account: AccountId,
        item: Option<i64>,
    ) -> Option<(i64, ClubType)> {
        let session = self.session_of_account(account)?;
        let inventory = self.registry.inventory(session)?;
        let items = &self.registry.content().items;
        let card = |prefab: &str| items.get(prefab)?.club_card;
        if let Some(item) = item {
            let (_, _, slot) = inventory.usable(EntityId(u64::try_from(item).ok()?))?;
            return Some((item, card(&slot.item.prefab)?));
        }
        let mut bag = inventory.items().filter_map(|(kind, _, slot)| {
            let id = i64::try_from(slot.item.id.0).ok()?;
            (kind == ContainerKind::Adventure).then_some((id, card(&slot.item.prefab)?))
        });
        bag.next()
    }

    /// Makes the club `new` with the Club Card `item` of `account`'s player: the club's rows and
    /// the card's take in one commit, so that a crash keeps both or neither; the player's own
    /// update in place. [`CardTake::NoCard`] when the player holds the card no more.
    pub(crate) fn create_with_club_card(
        &mut self,
        store: &mut Store,
        account: AccountId,
        item: i64,
        new: &NewClub,
    ) -> CardTake {
        if self.club_card(account, Some(item)).is_none() {
            return CardTake::NoCard;
        }
        let found = self.session_of_account(account).and_then(|session| {
            let id = EntityId(u64::try_from(item).ok()?);
            let (kind, at, _) = self.registry.inventory(session)?.usable(id)?;
            Some((kind, at))
        });
        let Some((kind, at)) = found else {
            return CardTake::NoCard;
        };
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let made = store
                .clubs()
                .create_with_items(Actor::server(), new, (filled, emptied));
            made.map_err(|error| GrantError::World(error.into()))
        };
        let taken =
            (self.registry).take_items_with(store, account, (kind, at, 1), &starter, commit);
        match taken {
            Ok((change, record)) => {
                self.route(change.events, None);
                CardTake::Made(Box::new(record))
            }
            Err(GrantError::World(WorldError::Store(StoreError::ClubNameTaken))) => {
                CardTake::NameTaken
            }
            Err(GrantError::Refused(_)) => CardTake::NoCard,
            Err(error) => {
                warn!(%error, "a club and its Club Card could not be stored");
                CardTake::Failed
            }
        }
    }

    /// The `worldpermissions` service's 0xE4 for `session`'s player's entry: its world's zone
    /// records when it is a club's ([`libretrv_world::Instance::club_zones`]); `None`, the captured
    /// service, in any other world.
    pub(crate) fn world_permissions(&self, session: SessionId) -> Option<Vec<u8>> {
        let world = self.registry.world_of(session)?;
        let zones = self.registry.instance(world)?.club_zones()?;
        Some(world_permissions_body(&zones))
    }

    /// A club changed the zone `key` of its world `world` (`crate::clubs`): each player there is
    /// sent that record, the `worldpermissions` service's one-zone delta
    /// ([`world_permissions_delta`]).
    pub(crate) fn club_zone_changed(&mut self, world: WorldId, key: u32) {
        let Some(service) = self.entry.service_holding(WORLD_PERMISSIONS) else {
            return debug!("the entry holds no worldpermissions service; the zones go unshown");
        };
        let Some(zones) =
            (self.registry.instance(world)).and_then(libretrv_world::Instance::club_zones)
        else {
            return;
        };
        let Some((_, zone)) = zones.iter().find(|(at, _)| *at == key) else {
            return debug!(key, "a changed zone the world holds no record of; unshown");
        };
        let update = world_permissions_delta(service, key, zone, zones.len());
        let sessions: Vec<SessionId> = (self.members.keys().copied())
            .filter(|session| self.registry.world_of(*session) == Some(world))
            .collect();
        for session in sessions {
            self.deliver_frame(session, vec![update.clone()], Delivery::Reliable);
        }
    }

    /// Sends `account`'s client `notices`, club answers on its world connection
    /// (`crate::clubs`), in order.
    pub(crate) fn club_notices(&mut self, account: AccountId, notices: Vec<RawMessage>) {
        if let Some(session) = self.session_of_account(account) {
            self.deliver_frame(session, notices, Delivery::Reliable);
        }
    }

    /// Shows `account`'s client its used Club Card `item` waiting on the bar (module docs): one
    /// update, the card's bag slot without it, then bar slot [`CARD_ESCROW_SLOT`] holding it under
    /// a fresh id. Nothing when the player holds the card no more.
    pub(crate) fn club_card_to_escrow(&mut self, account: AccountId, item: i64) {
        let Some(held) = self.held_card(account, item) else {
            return;
        };
        let rest = (held.slot.count > 1).then(|| Slot {
            count: held.slot.count - 1,
            ..held.slot.clone()
        });
        let mut waiting = held.slot.clone();
        waiting.item.id = self.registry.next_entity_id();
        waiting.count = 1;
        let changes = vec![held.change(rest), Self::escrow_change(Some(waiting))];
        self.send_card_changes(held.session, held.entity, changes);
    }

    /// Ends the wait of `account`'s Club Card `item` (module docs): one update, bar slot
    /// [`CARD_ESCROW_SLOT`] empty and, when `returned`, the card's bag slot as the player holds it.
    pub(crate) fn club_card_from_escrow(&mut self, account: AccountId, item: i64, returned: bool) {
        let Some(session) = self.session_of_account(account) else {
            return;
        };
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let mut changes = Vec::new();
        if returned && let Some(held) = self.held_card(account, item) {
            changes.push(held.change(Some(held.slot.clone())));
        }
        changes.push(Self::escrow_change(None));
        self.send_card_changes(session, entity, changes);
    }

    /// Where `account`'s player holds its Club Card `item`.
    fn held_card(&self, account: AccountId, item: i64) -> Option<HeldCard> {
        let session = self.session_of_account(account)?;
        let entity = self.members.get(&session)?.entity.0;
        let inventory = self.registry.inventory(session)?;
        let (kind, at, slot) = inventory.usable(EntityId(u64::try_from(item).ok()?))?;
        let size = inventory.container(kind)?.len();
        let slot = slot.clone();
        Some(HeldCard {
            session,
            entity,
            kind,
            at,
            size,
            slot,
        })
    }

    /// Bar slot [`CARD_ESCROW_SLOT`] holding `now`.
    fn escrow_change(now: Option<Slot>) -> InventoryChange {
        InventoryChange {
            container: ContainerKind::Bar,
            size: ContainerKind::Bar.default_size(),
            slots: vec![(CARD_ESCROW_SLOT, now)],
            kept: Vec::new(),
            patched: Vec::new(),
            trashed: Vec::new(),
        }
    }

    fn send_card_changes(
        &mut self,
        session: SessionId,
        entity: u64,
        changes: Vec<InventoryChange>,
    ) {
        let update = InventoryUpdate {
            changes,
            ..InventoryUpdate::default()
        };
        let items = &self.registry.content().items;
        match crate::protocol::inventory_update(entity, &update, items) {
            Ok(Some(update)) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Ok(None) => {}
            Err(error) => error!(%error, "a Club Card's wait could not be shown"),
        }
    }

    /// The services the entry of the club's world `world` adds to the hub's
    /// ([`crate::protocol::clubs::ClubWorldServices`]): its `clubchest` and `officerchest`, each
    /// empty at the club's chest size (each player's entry fills them,
    /// [`WorldHost::club_entry_bodies`]), and in a club's world, not a vault club's, a new club's
    /// `clubvault`, `clubfixtures`, `fixtureservice` and `adventureservice`; all built on the hub
    /// entry's `gmworldinventory` service's 0x0. None for any other world, or when the hub entry
    /// holds no such service (the chests then open nothing).
    pub(crate) fn club_services(&self, world: WorldId) -> Vec<ServiceEntity> {
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        let (Some(chests), Some(kind)) = (instance.club_chest_services(), instance.club_kind())
        else {
            return Vec::new();
        };
        let base = self.entry.services().find_map(|service| {
            let named = service.name.as_deref() == Some(CHEST_SERVICE);
            let view = libretrv_entity::EntityView::parse(&service.entity).ok()?;
            named.then(|| view.component(0x0).map(|base| base.body().to_vec()))?
        });
        let Some(base) = base else {
            warn!(world = %world, "the hub entry holds no gmworldinventory service; a club's services are left out");
            return Vec::new();
        };
        let ids = || [(); 2].map(|()| self.registry.next_entity_id().0);
        let others = (instance.club_world_services())
            .filter(|_| instance.kind() == WorldKind::Club)
            .map(|services| (services.map(|id| id.0), ids()));
        let services = ClubWorldServices {
            chests: chests.map(|(kind, id)| (kind, id.0)),
            chest_size: self.registry.content().data.clubs().chest_size(kind),
            others,
            base: &base,
        };
        let now = self.registry.wall_ms(Instant::now());
        match services.build(now, &self.registry.content().items) {
            Ok(services) => services,
            Err(error) => {
                error!(%error, "a club's world services could not be built");
                Vec::new()
            }
        }
    }

    /// What `session`'s player's entry of its world shows in the club services' place
    /// ([`crate::protocol::clubs::club_entry_bodies`]): the club's two chests as the club holds
    /// them, whatever the player's rank (OBSERVED: a member of two minutes was sent both filled),
    /// and its vault, fixtures and fixture places as it holds them now (`club_fixtures`); nothing
    /// outside a club's world, or when its services were left out (`WorldHost::club_services`).
    pub(crate) fn club_entry_bodies(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) -> Vec<(u64, u64, Vec<u8>)> {
        let Some(services) = self.club_chest_service_ids(session) else {
            return Vec::new();
        };
        let Some(world) = self.registry.world_of(session) else {
            return Vec::new();
        };
        let mut chests = Vec::new();
        for (kind, service) in services {
            match self.registry.club_chest_held(store, world, kind) {
                Ok(Some(held)) => chests.push((kind, service.0, held)),
                Ok(None) => {}
                Err(error) => {
                    warn!(%error, "a club chest could not be read; its entry shows it empty")
                }
            }
        }
        let instance = self.registry.instance(world);
        let services = instance
            .filter(|instance| instance.kind() == WorldKind::Club)
            .and_then(|instance| Some((instance.club()?, instance.club_world_services()?)));
        let book = self
            .clubs
            .as_ref()
            .map(|book| book.read().unwrap_or_else(PoisonError::into_inner));
        let fixtures = services.and_then(|(club, [vault, held, places, _])| {
            let found = book.as_ref()?.club(club)?;
            Some(FixtureServices {
                ids: [vault.0, held.0, places.0],
                fixtures: &found.fixtures,
                level: libretrv_world::club_fixtures::club_level(found),
            })
        });
        let now = self.registry.wall_ms(Instant::now());
        let items = &self.registry.content().items;
        let mut next_id = || self.registry.next_entity_id().0;
        let mut bodies = club_entry_bodies(&chests, fixtures.as_ref(), now, &mut next_id, items)
            .unwrap_or_else(|error| {
                error!(%error, "a club world's entry bodies could not be built");
                Vec::new()
            });
        // Its Rally's heroes (`club_heroes`) and its garden (`garden`).
        bodies.extend(self.hero_entry_body(session));
        bodies.extend(self.garden_entry_body(world));
        bodies
    }

    /// The kind of chest whose window the world service `service` is in `session`'s player's
    /// world: the community chests' `gmworldinventory`, or its club's `clubchest` or
    /// `officerchest`; `None` for any other entity.
    pub(super) fn chest_service_kind(&self, session: SessionId, service: u64) -> Option<ChestKind> {
        if self.chest_service() == Some(service) {
            return Some(ChestKind::Community);
        }
        self.club_chest_service_ids(session)?
            .into_iter()
            .find_map(|(kind, id)| (id.0 == service).then_some(kind))
    }

    /// The service of `session`'s player's world that shows its club's chest of `kind`
    /// ([`WorldHost::club_services`]).
    pub(super) fn club_chest_service(&self, session: SessionId, kind: ChestKind) -> Option<u64> {
        self.club_chest_service_ids(session)?
            .into_iter()
            .find_map(|(of, id)| (of == kind).then_some(id.0))
    }

    /// The ids of the club chest services of `session`'s player's world, which its entry holds
    /// only when the hub entry holds the `gmworldinventory` service they are built on
    /// ([`WorldHost::club_services`]): no update names a service the client was not sent.
    fn club_chest_service_ids(&self, session: SessionId) -> Option<[(ChestKind, EntityId); 2]> {
        self.chest_service()?;
        let world = self.registry.world_of(session)?;
        self.registry.instance(world)?.club_chest_services()
    }
}
