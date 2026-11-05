//! Community chests: a placed object's own storage, which every player of its world may use
//! (docs/gear-plan.md step 16, the owner's decision 9; docs/research/gear-inventory.md section
//! 4.2).
//!
//! The storage belongs to the placed object, not to a player. OBSERVED on the rig (2026-10-27):
//! the client's chest window shows, and its `GiveTo` names, the chest entity's `ServiceInventory`
//! (0x822, registry index 1041), not the prefab's FlatInventory (0x16, FACT the install); troved
//! keeps as many slots there as that FlatInventory holds (ours,
//! [`crate::WorldContent::chest_slots`]). The client moves items in with `GiveTo` naming the
//! object's entity and that index, and out with `TakeFrom` naming it as the source (the parameter
//! layouts are FACT, crates/troved/src/world/inventory.rs). The client opens the window only for a
//! player who meets the object's 0x1DE requirements (`MetaLevel` 20 and `PrivilegeLevel` 400,
//! staff, in 103-457; FACT the install and `FUN_1407354b0`) and whose `WORLD_PERMISSION_STATE`
//! opens chests (FACT `FUN_14026c0c0`). The registry
//! applies them as the player's own moves between containers are applied ([`Registry::chest_move`],
//! FACT `FUN_14074b920`: the count leaves the source, a clone under a new id arrives), keeps each
//! chest's slots per placed object ([`trove_store::ChestItems`], loaded at its first use and
//! written at the next flush), and tells the player its own containers' change and every player
//! of the world who is shown the chest the chest's ([`WorldEvent::ChestChanged`]). A chest that
//! holds items is not taken away (the store refuses).
//!
//! Personal chests are the player's own containers (step 5); their placed object only opens the
//! window (`crate::world::actions` in troved, an interaction with nothing to answer).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use tracing::warn;
use trove_store::{ChestRow, ObjectId, Store};

use crate::error::WorldError;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::inventory::{Container, ContainerKind, InventoryRefusal, ItemData, Slot};
use crate::registry::Registry;

/// Why a chest move was not made ([`Registry::chest_move`]); nothing changed.
#[derive(Debug, thiserror::Error)]
pub enum ChestError {
    /// The player is in no world.
    #[error("the player is in no world")]
    NotInWorld,
    /// The rules refuse it: no community chest of its world, out of reach, or the move's own.
    #[error("refused: {0}")]
    Refused(#[from] InventoryRefusal),
    /// The chest could not be read from the store.
    #[error(transparent)]
    Store(#[from] trove_store::StoreError),
}

/// The community chests' prefab (FACT, the install: the one community chest object).
pub const COMMUNITY_CHESTS: [&str; 1] = ["placeable/chest_community_interactive"];

/// Whether the placed object of prefab `path` is a community chest.
#[must_use]
pub fn is_community_chest(path: &str) -> bool {
    COMMUNITY_CHESTS
        .iter()
        .any(|chest| chest.eq_ignore_ascii_case(path))
}

/// A move into or out of a community chest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChestMove {
    /// `GiveTo` the chest: `count` of the item in slot `at` of the player's `from`, to the
    /// chest's slot `target`, or wherever it goes.
    Deposit {
        /// The player's container.
        from: ContainerKind,
        /// Its slot.
        at: usize,
        /// How many.
        count: u32,
        /// The chest's slot, `None` for wherever it goes.
        target: Option<usize>,
    },
    /// `TakeFrom` the chest: `count` of the item in the chest's slot `at`, to the player's `to`,
    /// its slot `target` or wherever it goes.
    Withdraw {
        /// The chest's slot.
        at: usize,
        /// How many.
        count: u32,
        /// The player's container.
        to: ContainerKind,
        /// Its slot, `None` for wherever it goes.
        target: Option<usize>,
    },
}

/// The chests the registry has loaded, and the slots it has yet to write.
#[derive(Debug, Default)]
pub(crate) struct Chests {
    held: BTreeMap<ObjectId, Container>,
    unsaved: BTreeMap<ObjectId, BTreeSet<usize>>,
    /// How many slots each holds.
    slots: usize,
}

impl Chests {
    /// No chest loaded yet, each of `slots` slots ([`crate::WorldContent::chest_slots`]).
    pub(crate) fn new(slots: usize) -> Self {
        Self {
            slots,
            ..Self::default()
        }
    }

    /// The chest of `object`, loaded from the store the first time.
    fn load(
        &mut self,
        store: &mut Store,
        object: ObjectId,
        ids: &crate::events::EntityIds,
        tiers: &trove_content::tables::GemTiers,
    ) -> Result<&mut Container, trove_store::StoreError> {
        if let std::collections::btree_map::Entry::Vacant(vacant) = self.held.entry(object) {
            let mut chest = Container::new(ContainerKind::Service, self.slots);
            for row in store.chest_items().load(object)? {
                let Ok(at) = usize::try_from(row.slot) else {
                    continue;
                };
                let data = match &row.data {
                    None => Some(ItemData::Plain),
                    Some(value) => serde_json::from_value(value.clone()).ok(),
                };
                match data {
                    Some(data) if chest.valid(at) => chest.put(
                        at,
                        Some(Slot {
                            item: crate::inventory::Item {
                                id: ids.next(),
                                prefab: row.prefab,
                                data,
                                locked: None,
                            },
                            count: row.count,
                        }),
                    ),
                    _ => {
                        warn!(object = %object, slot = row.slot, "a chest's stored slot does not read; left in the store")
                    }
                }
            }
            chest.settle(tiers);
            vacant.insert(chest);
        }
        Ok(self.held.get_mut(&object).expect("inserted above"))
    }

    /// Loads the chest of `object` from the store (its world's load).
    pub(crate) fn preload(
        &mut self,
        store: &mut Store,
        object: ObjectId,
        ids: &crate::events::EntityIds,
        tiers: &trove_content::tables::GemTiers,
    ) -> Result<(), trove_store::StoreError> {
        self.load(store, object, ids, tiers).map(|_| ())
    }

    /// The chest of `object` as loaded, if it is.
    pub(crate) fn held(&self, object: ObjectId) -> Option<&Container> {
        self.held.get(&object)
    }

    /// Writes the slots not yet written; what fails stays unsaved. Returns how many chests it
    /// wrote and the first error.
    pub(crate) fn flush(&mut self, store: &mut Store) -> (usize, Option<WorldError>) {
        let mut written = 0;
        let mut failure = None;
        let pending = std::mem::take(&mut self.unsaved);
        for (object, slots) in pending {
            let Some(chest) = self.held.get(&object) else {
                continue;
            };
            let mut filled = Vec::new();
            let mut emptied = Vec::new();
            for &at in &slots {
                let Ok(slot) = u32::try_from(at) else {
                    continue;
                };
                match chest.get(at) {
                    Some(held) => filled.push(ChestRow {
                        slot,
                        prefab: held.item.prefab.clone(),
                        count: held.count,
                        data: match &held.item.data {
                            ItemData::Plain => None,
                            data => serde_json::to_value(data).ok(),
                        },
                    }),
                    None => emptied.push(slot),
                }
            }
            match store.chest_items().write(object, &filled, &emptied) {
                Ok(()) => written += 1,
                Err(error) => {
                    warn!(object = %object, %error, "writing a chest failed; it stays unsaved");
                    self.unsaved.entry(object).or_default().extend(slots);
                    failure.get_or_insert(WorldError::from(error));
                }
            }
        }
        (written, failure)
    }

    /// Forgets the chest of `object`, taken away.
    pub(crate) fn forget(&mut self, object: ObjectId) {
        self.held.remove(&object);
        self.unsaved.remove(&object);
    }
}

impl Registry {
    /// `session`'s player moves items into or out of the community chest shown as `chest`
    /// (module docs), at `now`: refused when the entity is no community chest of its world, when
    /// the player stands farther than tuning.yaml's loot `chest_reach` from it, or by the rules of
    /// the move (the item, the count, room, a container it lacks). The player is told its
    /// containers' change as any inventory change, and every player of the world who is shown the
    /// chest the chest's slots ([`WorldEvent::ChestChanged`]). The chest is written at the next
    /// flush.
    ///
    /// # Errors
    ///
    /// [`ChestError::NotInWorld`] for a player in no world, [`ChestError::Refused`] with the
    /// refusal, [`ChestError::Store`] when the chest cannot be read; nothing changed then.
    pub fn chest_move(
        &mut self,
        store: &mut Store,
        session: SessionId,
        chest: EntityId,
        request: ChestMove,
        _now: Instant,
    ) -> Result<Vec<Outgoing>, ChestError> {
        let world = self.world_of(session).ok_or(ChestError::NotInWorld)?;
        let instance = self.instance(world).ok_or(ChestError::NotInWorld)?;
        let content = Arc::clone(instance.content());
        let ids = instance.ids().clone();
        let (object, cell) = instance
            .objects()
            .find(|view| view.entity == Some(chest) && is_community_chest(&view.path))
            .map(|view| (view.id, view.cell))
            .ok_or(InventoryRefusal::NoAccess)?;
        let standing = instance
            .player(session)
            .ok_or(ChestError::NotInWorld)?
            .position;
        let centre = crate::geom::Position::centre_of(cell);
        if standing.distance_squared(centre).sqrt()
            > f64::from(content.data.tuning().loot.chest_reach)
        {
            return Err(InventoryRefusal::NoAccess.into());
        }
        let sessions: Vec<SessionId> = instance
            .sessions()
            .filter(|other| instance.has_column(*other, cell))
            .collect();
        let mut chests = std::mem::take(&mut self.chests);
        let moved = (|| -> Result<_, ChestError> {
            let container = chests.load(store, object, &ids, &content.gem_tiers)?;
            let player = self.player_mut(session).ok_or(ChestError::NotInWorld)?;
            let account = player.account;
            let (update, change) = match request {
                ChestMove::Deposit {
                    from,
                    at,
                    count,
                    target,
                } => player.inventory.give_to_container(
                    from,
                    at,
                    count,
                    container,
                    target,
                    &content.items,
                    &ids,
                )?,
                ChestMove::Withdraw {
                    at,
                    count,
                    to,
                    target,
                } => player.inventory.take_from_container(
                    container,
                    at,
                    count,
                    to,
                    target,
                    &content.items,
                    &ids,
                )?,
            };
            chests
                .unsaved
                .entry(object)
                .or_default()
                .extend(change.slots.iter().map(|(at, _)| *at));
            Ok((account, update, change))
        })();
        self.chests = chests;
        let (account, update, change) = moved?;
        self.note_inventory(account, &update, None);
        let mut events = self.gear_outcome(session, update, &[]);
        let event = WorldEvent::ChestChanged { chest, change };
        events.extend(
            sessions
                .into_iter()
                .map(|to| Outgoing::new(to, event.clone())),
        );
        Ok(events)
    }

    /// The slots of the loaded community chest of `object`, for its spawn's ServiceInventory; `None`
    /// for an object that is no community chest or a chest with nothing loaded yet (an empty
    /// one).
    #[must_use]
    pub fn chest_of(&self, object: ObjectId) -> Option<&Container> {
        self.chests.held(object)
    }

    /// The slots of the community chest shown as `chest` in `session`'s player's world, loaded
    /// from the store the first time (for its spawn's ServiceInventory); `None` for an entity that
    /// is no community chest there.
    ///
    /// # Errors
    ///
    /// [`WorldError::UnknownSession`] for a player in no world, [`WorldError::Store`] when the
    /// chest cannot be read.
    pub fn chest(
        &mut self,
        store: &mut Store,
        session: SessionId,
        chest: EntityId,
    ) -> Result<Option<Container>, WorldError> {
        let instance = self.located_mut(session)?;
        let (ids, content) = (instance.ids().clone(), Arc::clone(instance.content()));
        let Some(object) = instance
            .objects()
            .find(|view| view.entity == Some(chest) && is_community_chest(&view.path))
            .map(|view| view.id)
        else {
            return Ok(None);
        };
        Ok(Some(
            self.chests
                .load(store, object, &ids, &content.gem_tiers)
                .map_err(WorldError::from)?
                .clone(),
        ))
    }
}
