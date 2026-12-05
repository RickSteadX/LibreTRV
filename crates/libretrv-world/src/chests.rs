//! Community chests: a placed object's own storage, which every player of its world may use
//! (docs/research/gear-inventory.md section 4.2).
//!
//! The storage belongs to the placed object: the client's chest window shows, and its `GiveTo`
//! names, the chest entity's `ServiceInventory` (0x822, registry index 1041; OBSERVED on the rig),
//! not the prefab's FlatInventory (0x16, FACT the install), whose size trvd keeps
//! ([`crate::WorldContent::chest_slots`]). A move is a `GiveTo` naming the object's entity and that
//! index, or a `TakeFrom` naming it as the source (the parameter layouts are FACT,
//! crates/libretrvd/src/world/inventory.rs). The client opens it only for a player meeting its 0x1DE
//! (`MetaLevel` 20 and `PrivilegeLevel` 400, staff, in 103-457; FACT the install and
//! `FUN_1407354b0`) whose `WORLD_PERMISSION_STATE` opens chests (FACT `FUN_14026c0c0`).
//! [`Registry::chest_move`] applies a move as the player's own (FACT `FUN_14074b920`: the count
//! leaves the source, a clone under a new id arrives), the slots kept per object
//! ([`libretrv_store::ChestItems`]) and told
//! ([`WorldEvent::ChestChanged`]); a chest holding items is not taken away. Personal chests are the
//! player's own containers.
//!
//! Club chests: a placed object whose prefab's 0xD8 f0 is 1 (the Club
//! Chest) or 2 (the Club Officer Chest) is a [`ChestKind::Club`] or [`ChestKind::Officer`] (FACT,
//! the install; the window's branch `FUN_14026c0c0`). Its storage is its club's, one for each kind
//! however many are placed, kept per club ([`libretrv_store::ClubChestItems`]) at the club data's size
//! ([`crate::clubs::ClubData::chest_size`]); the window shows and the moves name the world service
//! `clubchest` or `officerchest` and its 0x1A6 (index 211, [`ContainerKind::ClubService`]; FACT
//! `FUN_14073bdd0`). Only in its club's world, and only for a rank holding ClubChest or OfficerChest
//! ([`ChestError::Rank`]; the client asks the same, FACT `FUN_14073bcf0`); every player of the world
//! is shown both at its entry ([`Registry::club_chest_held`]) and told each move
//! ([`WorldEvent::ClubChestChanged`]), whatever its rank (OBSERVED). Taking a club chest away keeps
//! what its club stored. The moves' form is the community chest's with 211 (OBSERVED 2).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use libretrv_store::{ChestRow, ObjectId, Store};
use tracing::warn;

use crate::clubs::{ClubId, Permission};
use crate::error::WorldError;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::inventory::{Container, ContainerKind, InventoryRefusal, Slot, row_data, row_item};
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
    /// A club chest outside its club's world, or for a player whose rank there lacks the chest's
    /// permission (ClubChest, OfficerChest).
    #[error("the player's club rank does not open this chest")]
    Rank,
    /// The chest could not be read from the store.
    #[error(transparent)]
    Store(#[from] libretrv_store::StoreError),
}

/// The community chests' prefab (FACT, the install: the one community chest object).
pub const COMMUNITY_CHESTS: [&str; 1] = ["placeable/chest_community_interactive"];

/// Whether the placed object of prefab `path` is a community chest.
#[must_use]
pub(crate) fn is_community_chest(path: &str) -> bool {
    COMMUNITY_CHESTS
        .iter()
        .any(|chest| chest.eq_ignore_ascii_case(path))
}

/// The club chests' interactives (FACT, the install), whose kind their 0xD8 gives
/// ([`ChestKind::of_number`]).
pub const CLUB_CHESTS: [&str; 2] = [
    "placeable/chest_club_interactive",
    "placeable/chest_club_officer_interactive",
];

/// What a placed chest is, its prefab's 0xD8 f0 (FACT, the install: 0, 1 and 2 on the three chest
/// interactives; [`crate::WorldContent::chest_kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChestKind {
    /// 0: a community chest, its own storage.
    Community,
    /// 1: a Club Chest, its club's storage.
    Club,
    /// 2: a Club Officer Chest, its club's officers' storage.
    Officer,
}

impl ChestKind {
    /// A club's two, the Club Chest's and the officers'.
    pub(crate) const CLUBS: [Self; 2] = [Self::Club, Self::Officer];

    /// The kind of 0xD8 f0 `number`.
    #[must_use]
    pub fn of_number(number: i64) -> Option<Self> {
        match number {
            0 => Some(Self::Community),
            1 => Some(Self::Club),
            2 => Some(Self::Officer),
            _ => None,
        }
    }

    /// The club permission that opens it; `None` for a community chest.
    #[must_use]
    pub fn permission(self) -> Option<Permission> {
        match self {
            Self::Community => None,
            Self::Club => Some(Permission::ClubChest),
            Self::Officer => Some(Permission::OfficerChest),
        }
    }

    /// The world service the client's window shows it in, for a club's (FACT `FUN_14073bdd0`).
    #[must_use]
    pub fn service(self) -> Option<&'static str> {
        match self {
            Self::Community => None,
            Self::Club => Some("clubchest"),
            Self::Officer => Some("officerchest"),
        }
    }
}

/// Whose storage a chest shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Storage {
    /// A community chest's own.
    Placed(ObjectId),
    /// A club's chest of a kind, the officer chest's with `officer`.
    Club { club: ClubId, officer: bool },
}

impl Storage {
    /// The store's name for it ([`libretrv_store::Held`]).
    pub(crate) fn stored(self) -> libretrv_store::ChestStorage {
        match self {
            Self::Placed(object) => libretrv_store::ChestStorage::Placed(object),
            Self::Club { club, officer } => libretrv_store::ChestStorage::Club { club, officer },
        }
    }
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

/// A chest's slots not yet written, as the store writes them ([`Chests::unsaved_of`]).
#[derive(Debug)]
pub(crate) struct UnsavedChest {
    /// Whose storage.
    pub(crate) key: Storage,
    /// What the filled slots hold.
    pub(crate) filled: Vec<ChestRow>,
    /// The emptied slots.
    pub(crate) emptied: Vec<u32>,
}

/// The chests the registry has loaded, community and club, and the slots it has yet to write.
#[derive(Debug, Default)]
pub(crate) struct Chests {
    held: BTreeMap<Storage, Container>,
    unsaved: BTreeMap<Storage, BTreeSet<usize>>,
    /// How many slots a community chest holds.
    slots: usize,
}

impl Chests {
    /// Whether a slot waits to be written.
    pub(crate) fn is_unsaved(&self) -> bool {
        !self.unsaved.is_empty()
    }

    /// No chest loaded yet, a community chest of `slots` slots
    /// ([`crate::WorldContent::chest_slots`]).
    pub(crate) fn new(slots: usize) -> Self {
        Self {
            slots,
            ..Self::default()
        }
    }

    /// The storage of `key`, of `slots` slots, loaded from the store the first time.
    fn load(
        &mut self,
        store: &mut Store,
        key: Storage,
        slots: usize,
        ids: &crate::events::EntityIds,
        tiers: &libretrv_content::tables::GemTiers,
    ) -> Result<&mut Container, libretrv_store::StoreError> {
        let vacant = match self.held.entry(key) {
            Entry::Occupied(held) => return Ok(held.into_mut()),
            Entry::Vacant(vacant) => vacant,
        };
        let (kind, rows) = match key {
            Storage::Placed(object) => (ContainerKind::Service, store.chest_items().load(object)?),
            Storage::Club { club, officer } => (
                ContainerKind::ClubService,
                store.club_chest_items().load(club, officer)?,
            ),
        };
        let mut chest = Container::new(kind, slots);
        for row in rows {
            let Ok(at) = usize::try_from(row.slot) else {
                continue;
            };
            let item = chest
                .valid(at)
                .then(|| row_item(&row.prefab, row.data.as_ref(), ids));
            match item.flatten() {
                Some((item, _)) => chest.put(
                    at,
                    Some(Slot {
                        item,
                        count: row.count,
                    }),
                ),
                None => {
                    warn!(chest = ?key, slot = row.slot, "a chest's stored slot does not read; left in the store")
                }
            }
        }
        chest.settle(tiers);
        Ok(vacant.insert(chest))
    }

    /// Loads the community chest of `object` from the store (its world's load).
    pub(crate) fn preload(
        &mut self,
        store: &mut Store,
        object: ObjectId,
        ids: &crate::events::EntityIds,
        tiers: &libretrv_content::tables::GemTiers,
    ) -> Result<(), libretrv_store::StoreError> {
        let slots = self.slots;
        (self.load(store, Storage::Placed(object), slots, ids, tiers)).map(|_| ())
    }

    /// The community chest of `object` as loaded, if it is.
    pub(crate) fn held(&self, object: ObjectId) -> Option<&Container> {
        self.held.get(&Storage::Placed(object))
    }

    /// The store's rows of `slots` of the loaded chest of `object`: what the filled ones hold and
    /// the emptied ones; `None` for a chest not loaded.
    fn rows_of(&self, key: Storage, slots: &BTreeSet<usize>) -> Option<UnsavedChest> {
        let chest = self.held.get(&key)?;
        let mut filled = Vec::new();
        let mut emptied = Vec::new();
        for &at in slots {
            let Ok(slot) = u32::try_from(at) else {
                continue;
            };
            match chest.get(at) {
                Some(held) => filled.push(ChestRow {
                    slot,
                    prefab: held.item.prefab.clone(),
                    count: held.count,
                    data: row_data(&held.item, None).flatten(),
                }),
                None => emptied.push(slot),
            }
        }
        Some(UnsavedChest {
            key,
            filled,
            emptied,
        })
    }

    /// The unsaved slots of the storage among `keys` (what a world's players reach: its placed
    /// community chests and its club's two), as the store writes them: what a move between owners
    /// writes with it ([`crate::Registry::commit_held`]).
    pub(crate) fn unsaved_of(&self, keys: impl IntoIterator<Item = Storage>) -> Vec<UnsavedChest> {
        keys.into_iter()
            .filter_map(|key| self.rows_of(key, self.unsaved.get(&key)?))
            .collect()
    }

    /// Forgets the unsaved slots of `written`'s chests, which the store holds now: nothing
    /// changed them since [`Chests::unsaved_of`] read them.
    pub(crate) fn mark_written(&mut self, written: &[UnsavedChest]) {
        for chest in written {
            self.unsaved.remove(&chest.key);
        }
    }

    /// Writes the slots not yet written; what fails stays unsaved. Returns how many chests it
    /// wrote and the first error.
    pub(crate) fn flush(&mut self, store: &mut Store) -> (usize, Option<WorldError>) {
        self.flush_where(store, |_| true)
    }

    /// [`Chests::flush`] of the storage `chosen` picks, each chest in its own transaction.
    pub(crate) fn flush_where(
        &mut self,
        store: &mut Store,
        chosen: impl Fn(&Storage) -> bool,
    ) -> (usize, Option<WorldError>) {
        let mut written = 0;
        let mut failure = None;
        let (pending, kept): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut self.unsaved)
            .into_iter()
            .partition(|(key, _)| chosen(key));
        self.unsaved = kept;
        for (key, slots) in pending {
            let Some(UnsavedChest {
                filled, emptied, ..
            }) = self.rows_of(key, &slots)
            else {
                continue;
            };
            let wrote = match key {
                Storage::Placed(object) => store.chest_items().write(object, &filled, &emptied),
                Storage::Club { club, officer } => {
                    (store.club_chest_items()).write(club, officer, &filled, &emptied)
                }
            };
            match wrote {
                Ok(()) => written += 1,
                Err(error) => {
                    warn!(chest = ?key, %error, "writing a chest failed; it stays unsaved");
                    self.unsaved.entry(key).or_default().extend(slots);
                    failure.get_or_insert(WorldError::from(error));
                }
            }
        }
        (written, failure)
    }

    /// Reads every loaded chest from the store again, each at its size: after a change of the
    /// store's rows (`crate::gear::restat`), with nothing unsaved. A chest that does not read is
    /// forgotten, to be loaded at its next use.
    pub(crate) fn reload(
        &mut self,
        store: &mut Store,
        ids: &crate::events::EntityIds,
        tiers: &libretrv_content::tables::GemTiers,
    ) -> Result<(), WorldError> {
        if let (_, Some(error)) = self.flush(store) {
            return Err(error);
        }
        let held = std::mem::take(&mut self.held);
        for (key, chest) in held {
            if let Err(error) = self.load(store, key, chest.len(), ids, tiers) {
                warn!(chest = ?key, %error, "a chest did not read again; it loads at its next use");
            }
        }
        Ok(())
    }

    /// Forgets the community chest of `object`, taken away.
    pub(crate) fn forget(&mut self, object: ObjectId) {
        self.held.remove(&Storage::Placed(object));
        self.unsaved.remove(&Storage::Placed(object));
    }

    /// Forgets `club`'s chests, written first, its world unloaded: the next load of its world,
    /// maybe on another thread, reads them from the store. Returns the first write error; the
    /// chests stay held then.
    pub(crate) fn release_club(
        &mut self,
        store: &mut Store,
        club: ClubId,
    ) -> Result<(), WorldError> {
        if let (_, Some(error)) = self.flush(store) {
            return Err(error);
        }
        self.held
            .retain(|key, _| !matches!(key, Storage::Club { club: of, .. } if *of == club));
        Ok(())
    }
}

/// A chest a move or a look names: its object, where it stands, and whose storage it shows.
struct Named {
    cell: crate::geom::BlockPos,
    kind: ChestKind,
    key: Storage,
    slots: usize,
}

impl Registry {
    /// The chest shown as `chest` in `session`'s player's world: a community chest, or a club's
    /// in its club's world for a rank that opens it (module docs).
    fn named_chest(&self, session: SessionId, chest: EntityId) -> Result<Named, ChestError> {
        let world = self.world_of(session).ok_or(ChestError::NotInWorld)?;
        let instance = self.instance(world).ok_or(ChestError::NotInWorld)?;
        let content = instance.content();
        let (object, cell, kind) = (instance.objects())
            .find(|view| view.entity == Some(chest))
            .and_then(|view| Some((view.id, view.cell, content.chest_kind(&view.path)?)))
            .ok_or(InventoryRefusal::NoAccess)?;
        let Some(permission) = kind.permission() else {
            let (key, slots) = (Storage::Placed(object), self.chests.slots);
            return Ok(Named {
                cell,
                kind,
                key,
                slots,
            });
        };
        let account = instance
            .player(session)
            .ok_or(ChestError::NotInWorld)?
            .account;
        let club = instance.club().ok_or(ChestError::Rank)?;
        let standing = instance.club_standing(account);
        if !standing.is_some_and(|standing| standing.has(permission)) {
            return Err(ChestError::Rank);
        }
        let club_kind = instance.club_kind().ok_or(ChestError::Rank)?;
        let officer = kind == ChestKind::Officer;
        Ok(Named {
            cell,
            kind,
            key: Storage::Club { club, officer },
            slots: content.data.clubs().chest_size(club_kind),
        })
    }

    /// `session`'s player moves items into or out of the chest shown as `chest`, at `now`, within
    /// tuning.yaml's loot `chest_reach`: a community chest's own storage
    /// ([`WorldEvent::ChestChanged`] to the players holding its column) or its club's
    /// ([`WorldEvent::ClubChestChanged`] to every player of the world); written at the next
    /// flush.
    ///
    /// # Errors
    ///
    /// [`ChestError::NotInWorld`] for a player in no world, [`ChestError::Rank`] for a club chest
    /// its rank does not open, [`ChestError::Refused`] with the refusal, [`ChestError::Store`] when
    /// the chest cannot be read; nothing changed then.
    pub fn chest_move(
        &mut self,
        store: &mut Store,
        session: SessionId,
        chest: EntityId,
        request: ChestMove,
        _now: Instant,
    ) -> Result<Vec<Outgoing>, ChestError> {
        let named = self.named_chest(session, chest)?;
        let world = self.world_of(session).ok_or(ChestError::NotInWorld)?;
        let instance = self.instance(world).ok_or(ChestError::NotInWorld)?;
        let content = Arc::clone(instance.content());
        let ids = instance.ids().clone();
        let standing = instance
            .player(session)
            .ok_or(ChestError::NotInWorld)?
            .position;
        let centre = crate::geom::Position::centre_of(named.cell);
        if standing.distance_squared(centre).sqrt()
            > f64::from(content.data.tuning().loot.chest_reach)
        {
            return Err(InventoryRefusal::NoAccess.into());
        }
        let club = named.kind.permission().is_some();
        let sessions: Vec<SessionId> = instance
            .sessions()
            .filter(|other| club || instance.has_column(*other, named.cell))
            .collect();
        let mut chests = std::mem::take(&mut self.chests);
        let moved = (|| -> Result<_, ChestError> {
            let container = chests.load(store, named.key, named.slots, &ids, &content.gem_tiers)?;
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
                .entry(named.key)
                .or_default()
                .extend(change.slots.iter().map(|(at, _)| *at));
            Ok((account, update, change))
        })();
        self.chests = chests;
        let (account, update, change) = moved?;
        self.note_inventory(account, &update, None);
        let mut events = self.gear_outcome(session, update, &[]);
        let event = if club {
            WorldEvent::ClubChestChanged {
                kind: named.kind,
                change,
            }
        } else {
            WorldEvent::ChestChanged { chest, change }
        };
        events.extend(
            sessions
                .into_iter()
                .map(|to| Outgoing::new(to, event.clone())),
        );
        Ok(events)
    }

    /// Reads every chest this registry loaded from the store again, its unsaved slots written
    /// first: after the admin's restat of stored gear changed the store's rows
    /// (`crate::gear::restat`).
    ///
    /// # Errors
    ///
    /// [`WorldError::Store`] when the unsaved slots cannot be written; nothing is read again then.
    pub fn reload_chests(&mut self, store: &mut Store) -> Result<(), WorldError> {
        let content = std::sync::Arc::clone(self.content());
        let ids = self.entity_ids().clone();
        self.chests.reload(store, &ids, &content.gem_tiers)
    }

    /// The slots of the loaded community chest of `object`, for its spawn's ServiceInventory; `None`
    /// for an object that is no community chest or a chest with nothing loaded yet (an empty
    /// one).
    #[must_use]
    pub fn chest_of(&self, object: ObjectId) -> Option<&Container> {
        self.chests.held(object)
    }

    /// The kind of the chest shown as `chest` in `session`'s player's world and its slots, loaded
    /// from the store the first time (for the window's ServiceInventory); `None` for an entity
    /// that is no chest there, or a club chest the player's rank does not open (module docs).
    ///
    /// # Errors
    ///
    /// [`WorldError::Store`] when the chest cannot be read.
    pub fn chest(
        &mut self,
        store: &mut Store,
        session: SessionId,
        chest: EntityId,
    ) -> Result<Option<(ChestKind, Container)>, WorldError> {
        let Ok(named) = self.named_chest(session, chest) else {
            return Ok(None);
        };
        let instance = self.located_mut(session)?;
        let (ids, content) = (instance.ids().clone(), Arc::clone(instance.content()));
        let held = (self.chests)
            .load(store, named.key, named.slots, &ids, &content.gem_tiers)
            .map_err(WorldError::from)?;
        Ok(Some((named.kind, held.clone())))
    }

    /// The slots of the club chest of `kind` of the club whose world `world` is, loaded from the
    /// store the first time, whatever chests stand there: what every player entering the world
    /// is shown in its service (OBSERVED: both chests filled at a new member's entry); `None`
    /// outside a club's world and for a community chest's kind.
    ///
    /// # Errors
    ///
    /// [`WorldError::Store`] when the chest cannot be read.
    pub fn club_chest_held(
        &mut self,
        store: &mut Store,
        world: libretrv_store::WorldId,
        kind: ChestKind,
    ) -> Result<Option<Container>, WorldError> {
        let Some(instance) = self.instance(world) else {
            return Ok(None);
        };
        let (Some(club), Some(club_kind)) = (instance.club(), instance.club_kind()) else {
            return Ok(None);
        };
        if kind.permission().is_none() {
            return Ok(None);
        }
        let (ids, content) = (instance.ids().clone(), Arc::clone(instance.content()));
        let key = Storage::Club {
            club,
            officer: kind == ChestKind::Officer,
        };
        let slots = content.data.clubs().chest_size(club_kind);
        let held = (self.chests)
            .load(store, key, slots, &ids, &content.gem_tiers)
            .map_err(WorldError::from)?;
        Ok(Some(held.clone()))
    }

    /// The kind of the chest shown as `chest` in `session`'s player's world, whatever its rank;
    /// `None` for an entity that is no chest there.
    #[must_use]
    pub fn chest_kind(&self, session: SessionId, chest: EntityId) -> Option<ChestKind> {
        let instance = self.instance(self.world_of(session)?)?;
        let view = instance.objects().find(|view| view.entity == Some(chest))?;
        instance.content().chest_kind(&view.path)
    }
}
