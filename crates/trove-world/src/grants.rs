//! The server's own changes of a player's items (docs/gear-plan.md step 6): an admin's grants and
//! removals, and what an account holds.
//!
//! Each goes through the inventory's rules ([`crate::inventory`]) wherever the account's items
//! are. For a player in a world, its live inventory changes: the player is told every slot that
//! changed and the other players of its world the slots of the containers they are shown
//! ([`WorldEvent::InventoryChanged`]), its stats follow a change of its class's gear
//! ([`crate::stats`]), and the change is written at the next flush. For an account
//! in no world, its stored items are loaded as a join loads them, a new account's starter items
//! placed first ([`crate::PlayerSeed::starter_items`]), and the change is written at once, or at
//! the next flush when that fails. Who asked, and the audit row, are the caller's. Items that
//! decay go the same way ([`Registry::decay`]).

use std::sync::Arc;
use std::time::Instant;

use crate::error::WorldError;
use crate::events::{EntityId, EntityIds, Outgoing, SessionId};
use crate::instance::Instance;
use crate::inventory::{
    ContainerKind, Inventory, InventoryRefusal, InventoryUpdate, ItemData, Sweep,
};
use crate::loot::ItemStack;
use crate::registry::Registry;
use trove_content::tables::Material;
use trove_store::{AccountId, ItemRow, Store};

/// What a grant or a removal changed.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldChange {
    /// Whether the account's player was in a world, so that the change reached it at once.
    pub online: bool,
    /// The slots that changed.
    pub update: InventoryUpdate,
    /// What the players present are told; none for an account in no world.
    pub events: Vec<Outgoing>,
}

/// What [`Registry::grant_items_with`] gives: the item it first takes one of, the stacks, and
/// what it puts in an empty slot of its own.
pub type Given<'a> = (
    Option<EntityId>,
    &'a [ItemStack],
    &'a [(ContainerKind, usize, ItemStack)],
);

/// Why a grant or a removal changed nothing.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GrantError {
    /// The inventory's rules refuse it: a prefab the item catalog lacks, no room, no item there.
    #[error("refused: {0}")]
    Refused(#[from] InventoryRefusal),
    /// The store failed.
    #[error(transparent)]
    World(#[from] WorldError),
}

/// Puts each of `placed` in its slot of `inventory` under a new id from `ids` when the slot is
/// empty; a filled slot keeps what it holds.
pub(crate) fn put_empty(
    inventory: &mut Inventory,
    placed: &[(ContainerKind, usize, ItemStack)],
    ids: &EntityIds,
) -> InventoryUpdate {
    let mut update = InventoryUpdate::default();
    for (kind, at, stack) in placed {
        // A filled slot refuses (`NoRoom`).
        if let Ok(put) = inventory.put_new(*kind, *at, stack, ids) {
            update.merge(put);
        }
    }
    update
}

impl Registry {
    /// Gives `stacks` to `account`'s player, each stack all of it or nothing and the whole grant
    /// all or nothing ([`Inventory::add`]: into the container its category names, onto a stack
    /// of the same item first). A fish given without catch data comes as a fresh one
    /// ([`crate::fishing::given`]). `starter` is what a new account holds (module docs).
    ///
    /// # Errors
    ///
    /// [`GrantError::Refused`] with the first stack's reason (an unknown prefab, no room), and
    /// [`GrantError::World`] when the store fails; nothing changes then.
    pub fn grant_items(
        &mut self,
        store: &mut Store,
        account: AccountId,
        stacks: &[ItemStack],
        starter: &[(ContainerKind, usize, ItemStack)],
    ) -> Result<HeldChange, GrantError> {
        let done = |_: &mut Store, _: &[ItemRow], _: &[(u32, u32)]| Ok(());
        // A fish given plain is a fresh one, not "Fermented" ([`crate::fishing::given`]).
        let book = &self.content().fishing;
        let fresh = |stack: &ItemStack| match crate::fishing::given(book, &stack.prefab) {
            Some(fish) if stack.data == ItemData::Plain => {
                stack.clone().with_data(ItemData::Fish(fish))
            }
            _ => stack.clone(),
        };
        let stacks: Vec<ItemStack> = stacks.iter().map(fresh).collect();
        let given = (None, &stacks[..], &[][..]);
        let (change, ()) = self.grant_items_with(store, account, given, starter, done)?;
        Ok(change)
    }

    /// Gives `stacks` as [`Registry::grant_items`] does once `commit` has stored the rows it fills
    /// and empties, first taking one of the item `spent` names (a Credit Pouch's use) and putting
    /// each of `placed` in its slot when that is empty (the starter weapon of a class a product
    /// grants, as [`Registry::grant_class`] puts it; a filled slot keeps what it holds); returns
    /// `commit`'s result beside the change.
    ///
    /// # Errors
    ///
    /// As [`Registry::grant_items`], [`InventoryRefusal::NoItem`] when the account holds no item
    /// `spent` outside the deleted and overflow lists, and `commit`'s error; nothing changes then.
    pub fn grant_items_with<T>(
        &mut self,
        store: &mut Store,
        account: AccountId,
        (spent, stacks, placed): Given<'_>,
        starter: &[(ContainerKind, usize, ItemStack)],
        commit: impl FnOnce(&mut Store, &[ItemRow], &[(u32, u32)]) -> Result<T, GrantError>,
    ) -> Result<(HeldChange, T), GrantError> {
        let items = self.content().items.clone();
        let ids = self.entity_ids().clone();
        let now = self.wall_ms(Instant::now());
        let add = |inventory: &mut Inventory| {
            let mut update = InventoryUpdate::default();
            if let Some(spent) = spent {
                let held = inventory.find(spent).map(|(kind, at, _)| (kind, at));
                let trashed =
                    |kind| matches!(kind, ContainerKind::Deleted | ContainerKind::Overflow);
                let held = held.filter(|(kind, _)| !trashed(*kind));
                let (kind, at) = held.ok_or(InventoryRefusal::NoItem)?;
                update.merge(inventory.take(kind, at, 1)?);
                update.merge(inventory.clear_quick_slots(kind, at));
            }
            update.merge(put_empty(inventory, placed, &ids));
            for stack in stacks {
                update.merge(inventory.add(stack, &items, &ids, now)?);
            }
            Ok(update)
        };
        self.change_items(store, account, starter, add, |store, update| {
            let (filled, emptied) = update.rows();
            commit(store, &filled, &emptied)
        })
    }

    /// Takes `count` of the item in slot `at` of `kind` from `account`'s player for good
    /// ([`Inventory::take`]). `starter` is what a new account holds (module docs).
    ///
    /// # Errors
    ///
    /// As [`Registry::grant_items`]: no such container, no item there, a count above its stack.
    pub fn take_items(
        &mut self,
        store: &mut Store,
        account: AccountId,
        kind: ContainerKind,
        at: usize,
        count: u32,
        starter: &[(ContainerKind, usize, ItemStack)],
    ) -> Result<HeldChange, GrantError> {
        let take = |inventory: &mut Inventory| Ok(inventory.take(kind, at, count)?);
        let (change, ()) = self.change_items(store, account, starter, take, |_, _| Ok(()))?;
        Ok(change)
    }

    /// Takes `count` of the prefab `prefab` from `account`'s player as a craft takes an
    /// ingredient ([`Inventory::take_prefab`]): a fee of the game's, such as the Shadow Tower's
    /// flux. `starter` is what a new account holds (module docs).
    ///
    /// # Errors
    ///
    /// As [`Registry::grant_items`]: fewer held.
    pub fn take_prefab(
        &mut self,
        store: &mut Store,
        account: AccountId,
        prefab: &str,
        count: u64,
        starter: &[(ContainerKind, usize, ItemStack)],
    ) -> Result<HeldChange, GrantError> {
        let items = self.content().items.clone();
        let take = |inventory: &mut Inventory| Ok(inventory.take_prefab(prefab, count, &items)?);
        let (change, ()) = self.change_items(store, account, starter, take, |_, _| Ok(()))?;
        Ok(change)
    }

    /// Takes `take` from `account`'s player as a craft takes its ingredients
    /// ([`Inventory::take_prefab`]), then gives it `give` ([`Inventory::add`]), all of it or
    /// nothing, once `commit` has stored what goes with it: a progression request's cost and
    /// refund ([`crate::progression`]). `starter` is what a new account holds (module docs).
    ///
    /// # Errors
    ///
    /// As [`Registry::grant_items`]: fewer held, no room; and `commit`'s error. Nothing changes
    /// then.
    pub fn exchange_items<T>(
        &mut self,
        store: &mut Store,
        account: AccountId,
        (take, give): (&[Material], &[ItemStack]),
        starter: &[(ContainerKind, usize, ItemStack)],
        commit: impl FnOnce(&mut Store) -> Result<T, GrantError>,
    ) -> Result<(HeldChange, T), GrantError> {
        let items = self.content().items.clone();
        let ids = self.entity_ids().clone();
        let now = self.wall_ms(Instant::now());
        let exchange = |inventory: &mut Inventory| {
            let mut update = InventoryUpdate::default();
            for material in take {
                let count = u64::try_from(material.count).unwrap_or_default();
                update.merge(inventory.take_prefab(&material.prefab, count, &items)?);
            }
            for stack in give {
                update.merge(inventory.add(stack, &items, &ids, now)?);
            }
            Ok(update)
        };
        self.change_items(store, account, starter, exchange, |store, _| commit(store))
    }

    /// What `account`'s player holds: its live inventory in a world, else its stored items as a
    /// join would load them, a new account's starter items included (written then, as a join
    /// writes them). `starter` is what a new account holds.
    ///
    /// # Errors
    ///
    /// [`WorldError`] when the store fails.
    pub fn held_items(
        &mut self,
        store: &mut Store,
        account: AccountId,
        starter: &[(ContainerKind, usize, ItemStack)],
    ) -> Result<Inventory, WorldError> {
        if let Some(session) = self.session_of(account) {
            return Ok(self.inventory(session).cloned().unwrap_or_default());
        }
        let inventory = self.stored_inventory(store, account, Inventory::new(), starter)?;
        self.write_items(store, account)?;
        Ok(inventory)
    }

    /// Applies `change` to `account`'s items, live or stored (module docs), once `commit` took
    /// its update; nothing changes when either refuses.
    fn change_items<T>(
        &mut self,
        store: &mut Store,
        account: AccountId,
        starter: &[(ContainerKind, usize, ItemStack)],
        change: impl FnOnce(&mut Inventory) -> Result<InventoryUpdate, GrantError>,
        commit: impl FnOnce(&mut Store, &InventoryUpdate) -> Result<T, GrantError>,
    ) -> Result<(HeldChange, T), GrantError> {
        if let Some(session) = self.session_of(account) {
            let world = self
                .world_of(session)
                .ok_or(WorldError::UnknownAccount(account))?;
            let instance = self
                .instance_mut(world)
                .ok_or(WorldError::UnknownWorld(world))?;
            let player = instance
                .player_mut(session)
                .ok_or(WorldError::UnknownSession(session))?;
            let mut tried = player.inventory.clone();
            let update = change(&mut tried)?;
            let committed = commit(store, &update)?;
            player.inventory = tried;
            let quick_slots =
                (!update.quick_slots.is_empty()).then(|| player.inventory.quick_slots_json());
            self.note_inventory(account, &update, quick_slots);
            let events = self.gear_outcome(session, update.clone(), &[]);
            let change = HeldChange {
                online: true,
                update,
                events,
            };
            return Ok((change, committed));
        }
        let mut inventory = self.stored_inventory(store, account, Inventory::new(), starter)?;
        let update = change(&mut inventory)?;
        let committed = commit(store, &update)?;
        let quick_slots = (!update.quick_slots.is_empty()).then(|| inventory.quick_slots_json());
        self.note_inventory(account, &update, quick_slots);
        // Committed and noted: what fails to be written now waits for the next flush.
        if let Err(error) = self.write_items(store, account) {
            tracing::warn!(account = %account, %error, "an item change stays unsaved");
        }
        let change = HeldChange {
            online: false,
            update,
            events: Vec::new(),
        };
        Ok((change, committed))
    }

    /// Takes from each player in a world what decayed by `now` ([`Inventory::decay`], the tick's
    /// sweep), once a second of the wall clock, the rules' least unit: it is told the slots as of
    /// a grant, and the change is written at the next flush.
    pub fn decay(&mut self, now: Instant) -> Vec<Outgoing> {
        let wall = self.wall_ms(now);
        let second = wall.div_euclid(1000);
        if self.decayed.replace(second) == Some(second) {
            return Vec::new();
        }
        let (content, ids) = (Arc::clone(self.content()), self.entity_ids().clone());
        let sessions: Vec<SessionId> = self.instances().flat_map(Instance::sessions).collect();
        let mut events = Vec::new();
        for session in sessions {
            let Some(player) = self.player_mut(session) else {
                continue;
            };
            let update = player
                .inventory
                .decay(&content.items, &ids, wall, Sweep::Tick);
            if update.is_empty() {
                continue;
            }
            let quick_slots =
                (!update.quick_slots.is_empty()).then(|| player.inventory.quick_slots_json());
            let account = player.account;
            self.note_inventory(account, &update, quick_slots);
            events.extend(self.gear_outcome(session, update, &[]));
        }
        events
    }

    /// The session of `account`'s player, when it is in a world.
    fn session_of(&self, account: AccountId) -> Option<SessionId> {
        let world = self.world_of_account(account)?;
        self.instance(world)?
            .players()
            .find(|(_, view)| view.account == account)
            .map(|(session, _)| session)
    }
}
