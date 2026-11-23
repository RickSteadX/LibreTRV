//! A player's own inventory requests: the moves its client asks for (docs/research/gear-inventory.md
//! section 3, docs/gear-plan.md step 5), applied by the authority's rules of [`crate::inventory`]
//! and told as [`WorldEvent::InventoryChanged`].
//!
//! | Request | Client event | Rules |
//! |---|---|---|
//! | [`InventoryRequest::Swap`] | `SwapItemsWithinInventory` | [`Inventory::swap_within`] |
//! | [`InventoryRequest::Give`] | `GiveTo`, `TakeFrom` | [`Inventory::give_to`] |
//! | [`InventoryRequest::Trash`] | `TrashItem` | [`Inventory::trash`] |
//! | [`InventoryRequest::Sort`] | `ReorderAndCleanUp` | [`Inventory::sort`] |
//! | [`InventoryRequest::QuickSlot`] | `SetQuickSlot` | [`Inventory::set_quick_slot`] |
//!
//! A request the rules refuse changes nothing and tells nobody: the client changes nothing of its
//! own (FACT, the client only asks), so it keeps showing what it held. One that changes something
//! tells its player every slot that changed and the other players of its world the slots of the
//! containers they are shown, as the official answers did (OBSERVED, section 3.1), and the
//! registry writes the change at its next flush ([`Registry::flush_due`]).

use std::time::Instant;

use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::inventory::{ContainerKind, InventoryRefusal, InventoryUpdate, QuickSlotMode};
use crate::registry::Registry;

/// One of a player's inventory requests (module docs), its containers named by kind and its slots
/// local to them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InventoryRequest {
    /// `SwapItemsWithinInventory`: `count` from slot `from` of `container` to slot `to`.
    Swap {
        /// The container.
        container: ContainerKind,
        /// The source slot.
        from: usize,
        /// The destination slot.
        to: usize,
        /// How many.
        count: u32,
    },
    /// `GiveTo` and `TakeFrom` between two of the player's containers: `count` from slot `at` of
    /// `from` to slot `target` of `to`, or with `None` wherever it goes there.
    Give {
        /// The source container.
        from: ContainerKind,
        /// The source slot.
        at: usize,
        /// How many.
        count: u32,
        /// The target container.
        to: ContainerKind,
        /// The target slot; `None` for the client's −1.
        target: Option<usize>,
    },
    /// `TrashItem`: `count` of slot `at` of `container` goes.
    Trash {
        /// The container.
        container: ContainerKind,
        /// The slot.
        at: usize,
        /// How many.
        count: u32,
    },
    /// `ReorderAndCleanUp`: the slots `first..end` of `container` sorted, `order` the client's
    /// wish, each a slot and the entity id of the item it wants there.
    Sort {
        /// The container.
        container: ContainerKind,
        /// The range's first slot.
        first: usize,
        /// The range's end, exclusive.
        end: usize,
        /// The client's order.
        order: Vec<(usize, EntityId)>,
    },
    /// `SetQuickSlot`: index `index` of mode `mode` names the global slot `global`, −1 for none.
    QuickSlot {
        /// The quick slot mode.
        mode: QuickSlotMode,
        /// The index within the mode.
        index: usize,
        /// The global slot, or −1.
        global: i64,
    },
}

/// Why a request changed nothing.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InventoryError {
    /// The player is in no world.
    #[error("the player is in no world")]
    NotInWorld,
    /// The authority's rules refuse it.
    #[error("refused: {0}")]
    Refused(#[from] InventoryRefusal),
}

impl Registry {
    /// Applies `request` of `session`'s player (module docs) at `now`, `unix_secs` the wall clock's
    /// seconds, which the Deleted list notes for a kept item. Returns the events for the players
    /// present: to the player its [`WorldEvent::InventoryChanged`] with every slot that changed,
    /// to the others the slots of the containers they are shown, when there are any; none when
    /// nothing changed (a quick slot set to what it named).
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`], and [`InventoryError::Refused`] with the rules' reason;
    /// nothing changes then.
    pub fn inventory_request(
        &mut self,
        session: SessionId,
        request: InventoryRequest,
        now: Instant,
        unix_secs: u64,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let world = self.world_of(session).ok_or(InventoryError::NotInWorld)?;
        let (account, update, quick_slots) = {
            let instance = self.instance_mut(world).ok_or(InventoryError::NotInWorld)?;
            let content = std::sync::Arc::clone(instance.content());
            let ids = instance.ids().clone();
            let player = instance
                .player_mut(session)
                .ok_or(InventoryError::NotInWorld)?;
            let items = &content.items;
            let inventory = &mut player.inventory;
            let update = match request {
                InventoryRequest::Swap {
                    container,
                    from,
                    to,
                    count,
                } => inventory.swap_within(container, from, to, count, items, &ids)?,
                InventoryRequest::Give {
                    from,
                    at,
                    count,
                    to,
                    target,
                } => inventory.give_to(from, at, count, to, target, items, &ids)?,
                InventoryRequest::Trash {
                    container,
                    at,
                    count,
                } => inventory.trash(container, at, count, items, &ids, unix_secs)?,
                InventoryRequest::Sort {
                    container,
                    first,
                    end,
                    order,
                } => inventory.sort(container, first, end, &order, items, now)?,
                InventoryRequest::QuickSlot {
                    mode,
                    index,
                    global,
                } => inventory.set_quick_slot(mode, index, global)?,
            };
            let quick_slots =
                (!update.quick_slots.is_empty()).then(|| inventory.quick_slots_json());
            (player.account, update, quick_slots)
        };
        self.note_inventory(account, &update, quick_slots);
        Ok(self.gear_outcome(session, update, &[]))
    }
}

/// What the players present are told of `update`, a change of `owner`'s inventory, whose player
/// entity is `entity`: the owner every slot, each of `others` the slots of the containers they are
/// shown ([`InventoryUpdate::for_others`]) when there are any; nothing for an empty update.
pub(crate) fn inventory_events(
    owner: SessionId,
    entity: EntityId,
    update: InventoryUpdate,
    others: Vec<SessionId>,
) -> Vec<Outgoing> {
    if update.is_empty() {
        return Vec::new();
    }
    let shown = update.for_others();
    let told = WorldEvent::InventoryChanged {
        player: entity,
        update,
    };
    owner_and_others(owner, told, entity, shown, others)
}

/// `owner` told `told`, then each of `others` `shown`, the slots of `entity`'s update it is shown
/// ([`InventoryUpdate::for_others`]), when there are any.
pub(crate) fn owner_and_others(
    owner: SessionId,
    told: WorldEvent,
    entity: EntityId,
    shown: InventoryUpdate,
    others: Vec<SessionId>,
) -> Vec<Outgoing> {
    let mut events = vec![Outgoing::new(owner, told)];
    if !shown.is_empty() {
        let event = WorldEvent::InventoryChanged {
            player: entity,
            update: shown,
        };
        events.extend(Outgoing::each(others, &event));
    }
    events
}
