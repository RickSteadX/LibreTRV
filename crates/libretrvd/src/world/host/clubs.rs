//! The world host's part of clubs: a club's making, the Club Card the player uses, or the first of
//! its bag for `/club new`, taken in the commit that stores the club (`crate::clubs::create`); a
//! club's world's zone records, which its `worldpermissions` service shows at each entry and again
//! at each change; and its chests (`libretrv_world::chests`), the `clubchest` and `officerchest`
//! services its entry adds, which a Club Chest's or a Club Officer Chest's use shows whole and the
//! moves name.

use libretrv_store::{AccountId, Actor, ClubRecord, ItemRow, NewClub, Store, StoreError, WorldId};
use libretrv_world::chests::ChestKind;
use libretrv_world::clubs::ClubType;
use libretrv_world::inventory::Container;
use libretrv_world::{ContainerKind, EntityId, GrantError, SessionId, WorldError};
use tracing::{debug, error, warn};

use super::{CHEST_SERVICE, Delivery, WorldHost};
use crate::protocol::clubs::{
    WORLD_PERMISSIONS, club_chest_inventory, club_chest_service, world_permissions_body,
    world_permissions_update,
};
use crate::world::content::ServiceEntity;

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

    /// A club changed zones of its world `world` (`crate::clubs`): each player there is sent the
    /// world's `worldpermissions` service again, whole.
    pub(crate) fn club_zones_changed(&mut self, world: WorldId) {
        let Some(service) = self.entry.service_holding(WORLD_PERMISSIONS) else {
            return debug!("the entry holds no worldpermissions service; the zones go unshown");
        };
        let Some(zones) =
            (self.registry.instance(world)).and_then(libretrv_world::Instance::club_zones)
        else {
            return;
        };
        let update = world_permissions_update(service, &zones);
        let sessions: Vec<SessionId> = (self.members.keys().copied())
            .filter(|session| self.registry.world_of(*session) == Some(world))
            .collect();
        for session in sessions {
            self.deliver_frame(session, vec![update.clone()], Delivery::Reliable);
        }
    }

    /// The services the entry of the club's world `world` adds to the hub's: its `clubchest` and
    /// `officerchest`, each empty at the club's chest size (its chest's use shows what it holds),
    /// built on the hub entry's `gmworldinventory` service's 0x0; none for any other world, or
    /// when the hub entry holds no such service (the chests then open nothing).
    pub(crate) fn club_chest_services(&self, world: WorldId) -> Vec<ServiceEntity> {
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        let (Some(services), Some(kind)) = (instance.club_chest_services(), instance.club_kind())
        else {
            return Vec::new();
        };
        let base = self.entry.services().find_map(|service| {
            let named = service.name.as_deref() == Some(CHEST_SERVICE);
            let view = libretrv_entity::EntityView::parse(&service.entity).ok()?;
            named.then(|| view.component(0x0).map(|base| base.body().to_vec()))?
        });
        let Some(base) = base else {
            warn!(world = %world, "the hub entry holds no gmworldinventory service; a club's chests open nothing");
            return Vec::new();
        };
        let size = self.registry.content().data.clubs().chest_size(kind);
        let empty = Container::new(ContainerKind::ClubService, size);
        let items = &self.registry.content().items;
        let built = (services.into_iter())
            .map(|(kind, id)| club_chest_service(id.0, kind, &base, &empty, items));
        match built.collect::<Result<Vec<_>, _>>() {
            Ok(services) => services,
            Err(error) => {
                error!(%error, "a club's chest services could not be built");
                Vec::new()
            }
        }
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
    /// ([`WorldHost::club_chest_services`]).
    pub(super) fn club_chest_service(&self, session: SessionId, kind: ChestKind) -> Option<u64> {
        self.club_chest_service_ids(session)?
            .into_iter()
            .find_map(|(of, id)| (of == kind).then_some(id.0))
    }

    /// The ids of the club chest services of `session`'s player's world, which its entry holds
    /// only when the hub entry holds the `gmworldinventory` service they are built on
    /// ([`WorldHost::club_chest_services`]): no update names a service the client was not sent.
    fn club_chest_service_ids(&self, session: SessionId) -> Option<[(ChestKind, EntityId); 2]> {
        self.chest_service()?;
        let world = self.registry.world_of(session)?;
        self.registry.instance(world)?.club_chest_services()
    }

    /// Shows `session`'s player its club's chest of `kind`, `held`, as its service's whole 0x1A6
    /// (`libretrv_world::chests`).
    pub(super) fn show_club_chest(
        &mut self,
        session: SessionId,
        kind: ChestKind,
        held: &Container,
    ) {
        let Some(service) = self.club_chest_service(session, kind) else {
            return debug!(session = %session, "a club chest outside a club's world; nothing shown");
        };
        let items = &self.registry.content().items;
        match club_chest_inventory(service, held, kind == ChestKind::Officer, items) {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => error!(%error, "a club chest's slots could not be built"),
        }
    }
}
