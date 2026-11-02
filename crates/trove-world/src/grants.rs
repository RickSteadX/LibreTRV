//! The server's own changes of a player's items (docs/gear-plan.md step 6): an admin's grants and
//! removals, and what an account holds.
//!
//! Each goes through the inventory's rules ([`crate::inventory`]) wherever the account's items
//! are. For a player in a world, its live inventory changes: the player is told every slot that
//! changed and the other players of its world the slots of the containers they are shown
//! ([`WorldEvent::InventoryChanged`]), its stats follow a change of its class's gear
//! ([`crate::stats`]), and the change is written at the next flush. For an account
//! in no world, its stored items are loaded as a join loads them, a new account's starter items
//! placed first ([`crate::PlayerSeed::starter_items`]), and the change is written at once. Who
//! asked, and the audit row, are the caller's.

use crate::error::WorldError;
use crate::events::{Outgoing, SessionId};
use crate::inventory::{ContainerKind, Inventory, InventoryRefusal, InventoryUpdate};
use crate::loot::ItemStack;
use crate::registry::Registry;
use trove_store::{AccountId, Store};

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

impl Registry {
    /// Gives `stacks` to `account`'s player, each stack all of it or nothing and the whole grant
    /// all or nothing ([`Inventory::add`]: into the container its category names, onto a stack
    /// of the same item first). `starter` is what a new account holds (module docs).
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
        let items = self.content().items.clone();
        let ids = self.entity_ids().clone();
        self.change_items(store, account, starter, |inventory| {
            let mut tried = inventory.clone();
            let mut update = InventoryUpdate::default();
            for stack in stacks {
                update.merge(tried.add(stack, &items, &ids)?);
            }
            *inventory = tried;
            Ok(update)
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
        self.change_items(store, account, starter, |inventory| {
            Ok(inventory.take(kind, at, count)?)
        })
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
        self.change_items(store, account, starter, |inventory| {
            Ok(inventory.take_prefab(prefab, count, &items)?)
        })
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

    /// Applies `change` to `account`'s items, live or stored (module docs).
    fn change_items(
        &mut self,
        store: &mut Store,
        account: AccountId,
        starter: &[(ContainerKind, usize, ItemStack)],
        change: impl FnOnce(&mut Inventory) -> Result<InventoryUpdate, GrantError>,
    ) -> Result<HeldChange, GrantError> {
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
            let update = change(&mut player.inventory)?;
            let quick_slots =
                (!update.quick_slots.is_empty()).then(|| player.inventory.quick_slots_json());
            self.note_inventory(account, &update, quick_slots);
            let events = self.gear_outcome(session, update.clone(), &[]);
            return Ok(HeldChange {
                online: true,
                update,
                events,
            });
        }
        let mut inventory = self.stored_inventory(store, account, Inventory::new(), starter)?;
        let update = change(&mut inventory)?;
        let quick_slots = (!update.quick_slots.is_empty()).then(|| inventory.quick_slots_json());
        self.note_inventory(account, &update, quick_slots);
        self.write_items(store, account)?;
        Ok(HeldChange {
            online: false,
            update,
            events: Vec::new(),
        })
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
