//! Loot: what falls for a player, and how it reaches the player (the gear plan's seam with the
//! worlds work, docs/gear-plan.md).
//!
//! Worlds' drop tables (`trove_world::drops`) decide what a mob, a boss, a chest, an ore or a
//! plant gives and to whom, as a [`LootDrop`] of [`ItemStack`]s, and hand it to
//! [`Registry::drop_loot`]. Until gear step 13 the items go straight into the owner's inventory
//! ([`crate::Inventory::add`]); from step 13 they fall as loot cubes (kind 46) that the owner
//! collects (docs/research/gear-inventory.md section 5), with the same call and the same types.

use std::sync::Arc;
use std::time::Instant;

use tracing::warn;
use trove_store::WorldId;

use crate::error::WorldError;
use crate::events::{Outgoing, SessionId};
use crate::geom::Position;
use crate::inventory::{InventoryRefusal, InventoryUpdate, ItemData};
use crate::registry::Registry;

/// Items of one kind that are not yet anyone's: what a drop, a grant or a chest gives. It becomes
/// an entity, under a new id from the registry's counter, when it goes into an inventory.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemStack {
    /// The item's prefab path, relative to `prefabs/` and without the extension, as the item
    /// catalog names it (`trove_content::tables::ItemCatalog`; ASCII case ignored).
    pub prefab: String,
    /// How many, at least 1.
    pub count: u32,
    /// What the item holds beyond its prefab: [`ItemData::Plain`] for everything but rolled gear
    /// and gems.
    pub data: ItemData,
}

impl ItemStack {
    /// `count` of the prefab `prefab`, with nothing beyond the prefab.
    pub fn new(prefab: impl Into<String>, count: u32) -> Self {
        Self {
            prefab: prefab.into(),
            count,
            data: ItemData::Plain,
        }
    }

    /// This stack holding `data` (a rolled piece of gear, a gem).
    #[must_use]
    pub fn with_data(mut self, data: ItemData) -> Self {
        self.data = data;
        self
    }
}

/// Loot for one player, falling at one place.
#[derive(Clone, Debug, PartialEq)]
pub struct LootDrop {
    /// The player it is for, who must be in the world it falls in. From gear step 13 it is the
    /// cubes' owner, the one player who may collect them (the cube's field 2, FACT,
    /// `FUN_14076af20`).
    pub owner: SessionId,
    /// Where it falls: from step 13, where its cubes appear. Unused until then.
    pub at: Position,
    /// The items, in the order they fall.
    pub items: Vec<ItemStack>,
}

/// What a drop did.
#[derive(Clone, Debug, PartialEq)]
pub struct LootOutcome {
    /// For the players present: to the owner, [`crate::WorldEvent::InventoryChanged`] with every
    /// slot the drop filled; to each other player, the same event with the slots of the
    /// containers they are shown ([`InventoryUpdate::for_others`]), when there are any.
    pub events: Vec<Outgoing>,
    /// The stacks that went into the owner's inventory, in order.
    pub given: Vec<ItemStack>,
    /// The stacks that did not, each with the reason: no room, or a prefab the item catalog
    /// lacks. Until step 13 they are lost (and logged); from then they wait in the world as cubes.
    pub left: Vec<(ItemStack, InventoryRefusal)>,
}

impl Registry {
    /// Gives `drop` to its owner in `world`, at `now`: each stack goes into the owner's inventory
    /// in turn, all of it or nothing ([`crate::Inventory::add`]: into the container its category
    /// names, onto a stack of the same item first), and the outcome says which went and what the
    /// players present are told. The registry writes the change to the store at its next flush
    /// ([`Registry::flush_due`]).
    ///
    /// The contract for worlds' drop tables, which holds from step 13 on as well: call it when the
    /// source gives its loot (a mob or a boss at its death, a chest or an ore when it breaks), with
    /// stacks of prefabs the item catalog has; send [`LootOutcome::events`] like any other events;
    /// the call never fails for a stack, which is reported in [`LootOutcome::left`] instead. From
    /// step 13 the items wait as cubes at [`LootDrop::at`] until the owner collects them, so the
    /// inventory events come at the pick-up rather than here, and `now` times the cubes.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownWorld`] when `world` is not loaded, [`WorldError::UnknownSession`]
    /// when the owner is not in it; nothing changes then.
    pub fn drop_loot(
        &mut self,
        world: WorldId,
        drop: LootDrop,
        now: Instant,
    ) -> Result<LootOutcome, WorldError> {
        // The cubes of gear step 13 appear at `now`; until then the drop is given at once.
        let _ = now;
        let (entity, account, update, given, left, others) = {
            let instance = self
                .instance_mut(world)
                .ok_or(WorldError::UnknownWorld(world))?;
            let content = Arc::clone(instance.content());
            let ids = instance.ids().clone();
            let player = instance
                .player_mut(drop.owner)
                .ok_or(WorldError::UnknownSession(drop.owner))?;
            let (entity, account) = (player.entity, player.account);
            let mut update = InventoryUpdate::default();
            let mut given = Vec::new();
            let mut left = Vec::new();
            for stack in drop.items {
                match player.inventory.add(&stack, &content.items, &ids) {
                    Ok(change) => {
                        update.merge(change);
                        given.push(stack);
                    }
                    Err(refusal) => {
                        warn!(
                            world = %world,
                            session = %drop.owner,
                            prefab = %stack.prefab,
                            count = stack.count,
                            %refusal,
                            "loot did not go into its owner's inventory and is lost"
                        );
                        left.push((stack, refusal));
                    }
                }
            }
            let others: Vec<SessionId> =
                instance.sessions().filter(|&to| to != drop.owner).collect();
            (entity, account, update, given, left, others)
        };
        self.note_inventory(account, &update, None);
        let events = crate::moves::inventory_events(drop.owner, entity, update, others);
        Ok(LootOutcome {
            events,
            given,
            left,
        })
    }
}
