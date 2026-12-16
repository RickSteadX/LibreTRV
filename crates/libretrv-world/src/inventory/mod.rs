//! A player's inventory: its containers, their slots and the moves the client's inventory makes,
//! with the authority's rules (docs/research/gear-inventory.md sections 2 and 3).
//!
//! Every held item is an entity of its own ([`Item`]) that keeps its id while it stays in its
//! container; a move to another container, a split and a pick-up make a clone under a new id, as
//! the official server's did (FACT `FUN_1408c5e00`, `FUN_14074b920`; OBSERVED, section 3.1). An
//! operation returns what it changed ([`InventoryUpdate`]), which goes out as deltas of those
//! slots alone. The operations follow the authority's code (FACT): [`Inventory::swap_within`]
//! `FUN_1408d0c20`, [`Inventory::give_to`] `FUN_14074b920`, [`Inventory::add`] `FUN_140744150`,
//! [`Inventory::take_prefab`] `FUN_1407ec9c0` (which bags, and their order, INFERRED),
//! [`Inventory::trash`] `FUN_140749ea0`, [`Inventory::sort`] `FUN_140746080` and
//! [`Inventory::set_quick_slot`] `FUN_1407896f0`.

mod container;
mod decay;
mod escrow;
mod item;
mod rows;
mod slots;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use libretrv_content::tables::{GemTiers, ItemCatalog, ItemDef, item_type};

pub use container::{Container, ContainerKind, ESCROW_SLOTS, Trashed};
pub use decay::{DecayStatus, Expired, Sweep, decay_runs};
pub use item::{
    FishData, GearData, GemData, GemRoll, Item, ItemData, ReliquaryData, Slot, Upgrades,
};
pub use rows::{QUICK_SLOTS_KEY, RowRefusal, local_slot, row_of, stored_slot};
pub(crate) use rows::{row_data, row_item};
pub use slots::{
    CLASS_COUNT, CLASS_SLOTS, GEM_SLOTS, Hotbar, QuickSlotChange, QuickSlotMode, QuickSlots,
    class_offset, class_slot, gem_slot, gem_slot_id, global_slot, resolve_global,
};

use crate::events::{EntityId, EntityIds};
use crate::loot::ItemStack;

/// The reason the Deleted list notes for a trash (FACT, `FUN_140749ea0` passes 2 to
/// `FUN_140706860`).
pub const TRASH_REASON: i64 = 2;

/// The reason the Deleted list notes for an item the Loot Collector took (OBSERVED 1 of 1, the
/// copy's `DeletedMetaData`). Such a copy never leaves the list (ours: else every collect could be
/// had again for free).
pub const DECONSTRUCT_REASON: i64 = 1;

/// The age past which the Deleted list, when full, gives up its oldest item whatever its rarity
/// (FACT, `FUN_140706460`; the 168 is FACT, its unit, hours, INFERRED from the call that makes
/// the duration).
pub const DELETED_KEEP_SECS: u64 = 168 * 3600;

/// The least time between two sorts of a container (FACT, `FUN_140746080`).
pub const SORT_GAP: Duration = Duration::from_secs(1);

/// Why an operation changed nothing. The client's result codes are [`InventoryRefusal::code`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InventoryRefusal {
    /// A slot outside the container (result 1, `FUN_140744a60`).
    #[error("no such slot")]
    InvalidSlot,
    /// No item where the request names one (result 3, `FUN_14074b920`, `FUN_140745f60`).
    #[error("no item there")]
    NoItem,
    /// A count below 1 or above the stack, or a stack of another item or one that does not stack
    /// (result 6).
    #[error("a count or a stack the slot does not take")]
    BadCount,
    /// No room for the count (result 7).
    #[error("no room")]
    NoRoom,
    /// The target cannot hold the item: its category belongs elsewhere, or no rule lets it move
    /// between these containers (result 0xD, `FUN_14074b920`, `FUN_140749530`).
    #[error("the target cannot hold the item")]
    CannotHold,
    /// The owner may not use the container ([`Container::is_open`]; `FUN_1408d0c20`'s `& 2`).
    #[error("the container is closed to its owner")]
    NoAccess,
    /// The inventory has no such container.
    #[error("no such container")]
    NoContainer,
    /// The item's prefab is not in the item catalog.
    #[error("an item the install does not have")]
    UnknownItem,
    /// A sort within [`SORT_GAP`] of the container's last.
    #[error("sorted less than a second ago")]
    TooSoon,
    /// A sort range outside the container or empty (`FUN_140746080`).
    #[error("a sort range outside the container")]
    InvalidRange,
    /// A quick slot of a mode that does not take the item ([`QuickSlotMode::takes`]): the
    /// authority leaves the index as it was and answers nothing (FACT, `FUN_1407896f0`).
    #[error("the quick slot does not take the item")]
    NotForQuickSlot,
    /// More than the item's carry limit lets the player hold ([`crate::item_limits`]; ours, with
    /// no result code).
    #[error("past the item's carry limit")]
    OverLimit,
}

impl InventoryRefusal {
    /// The client's result code of this refusal, when it has one.
    #[must_use]
    pub fn code(self) -> Option<u32> {
        match self {
            Self::InvalidSlot => Some(1),
            Self::NoItem => Some(3),
            Self::BadCount => Some(6),
            Self::NoRoom => Some(7),
            Self::CannotHold => Some(0xD),
            _ => None,
        }
    }
}

/// The slots of one container that an operation changed, each with what it holds now, in slot
/// order.
#[derive(Clone, Debug, PartialEq)]
pub struct InventoryChange {
    /// The container.
    pub container: ContainerKind,
    /// Its size, which a delta of it carries (docs/research/gear-inventory.md section 3.1).
    pub size: usize,
    /// Each changed slot and what it holds now.
    pub slots: Vec<(usize, Option<Slot>)>,
    /// The changed slots that still hold the entity they held before, whose count or values
    /// changed in place: the client keeps that entity (a split's rest, a merge's target).
    pub kept: Vec<usize>,
    /// The kept slots whose item's values changed in place, its count as it was (an upgrade's,
    /// [`Inventory::replace_data`]).
    pub patched: Vec<usize>,
    /// For the Deleted list, when the item of each changed slot that holds one came, and why
    /// ([`Container::trashed`]).
    pub trashed: Vec<(usize, Trashed)>,
}

impl InventoryChange {
    /// The change of `slots` of `container`, `before` the entity each slot held before it: the
    /// slots that still hold that entity are kept.
    #[must_use]
    pub fn of(container: &Container, slots: &[usize], before: &[(usize, EntityId)]) -> Self {
        let mut slots: Vec<usize> = slots.to_vec();
        slots.sort_unstable();
        slots.dedup();
        let now: Vec<(usize, Option<Slot>)> = slots
            .iter()
            .map(|at| (*at, container.get(*at).cloned()))
            .collect();
        let kept = now
            .iter()
            .filter(|(at, slot)| {
                slot.as_ref().is_some_and(|slot| {
                    before
                        .iter()
                        .any(|(was, id)| was == at && *id == slot.item.id)
                })
            })
            .map(|(at, _)| *at)
            .collect();
        Self {
            container: container.kind(),
            size: container.len(),
            slots: now,
            kept,
            patched: Vec::new(),
            trashed: Vec::new(),
        }
    }
}

/// The entity each filled slot of `container` holds.
fn ids_of(container: &Container) -> Vec<(usize, EntityId)> {
    container
        .slots()
        .enumerate()
        .filter_map(|(at, slot)| Some((at, slot.as_ref()?.item.id)))
        .collect()
}

/// What an operation changed; empty when nothing did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InventoryUpdate {
    /// The changed slots, a container at a time, in [`ContainerKind`] order.
    pub changes: Vec<InventoryChange>,
    /// The quick slots that changed, in mode and index order.
    pub quick_slots: Vec<QuickSlotChange>,
}

impl InventoryUpdate {
    /// Whether nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.quick_slots.is_empty()
    }

    /// The changes others are shown: those of the containers whose slots they see
    /// ([`ContainerKind::shown_to_others`]); quick slots are their owner's alone.
    #[must_use]
    pub fn for_others(&self) -> Self {
        Self {
            changes: self
                .changes
                .iter()
                .filter(|change| change.container.shown_to_others())
                .cloned()
                .collect(),
            quick_slots: Vec::new(),
        }
    }

    /// This update followed by `later`, each slot with what it holds last.
    pub fn merge(&mut self, later: Self) {
        for change in later.changes {
            match self
                .changes
                .iter_mut()
                .find(|mine| mine.container == change.container)
            {
                Some(mine) => {
                    // A slot keeps its entity across both when each kept it, or the earlier did
                    // not touch it.
                    let touched: Vec<usize> = mine.slots.iter().map(|(at, _)| *at).collect();
                    let kept_before = std::mem::take(&mut mine.kept);
                    let mut kept: Vec<usize> = kept_before
                        .iter()
                        .copied()
                        .filter(|at| !change.slots.iter().any(|(slot, _)| slot == at))
                        .collect();
                    kept.extend(
                        change
                            .kept
                            .iter()
                            .copied()
                            .filter(|at| !touched.contains(at) || kept_before.contains(at)),
                    );
                    // A slot the later change touched has its note, or none.
                    mine.trashed
                        .retain(|(at, _)| !change.slots.iter().any(|(slot, _)| slot == at));
                    mine.trashed.extend(change.trashed);
                    mine.trashed.sort_by_key(|(at, _)| *at);
                    for (at, now) in change.slots {
                        match mine.slots.iter_mut().find(|(slot, _)| *slot == at) {
                            Some((_, held)) => *held = now,
                            None => mine.slots.push((at, now)),
                        }
                    }
                    mine.slots.sort_by_key(|(at, _)| *at);
                    kept.sort_unstable();
                    // A slot patched by either stays patched while it keeps its entity.
                    let patched_before = std::mem::take(&mut mine.patched);
                    mine.patched = kept
                        .iter()
                        .copied()
                        .filter(|at| patched_before.contains(at) || change.patched.contains(at))
                        .collect();
                    mine.kept = kept;
                    mine.size = change.size;
                }
                None => self.changes.push(change),
            }
        }
        self.changes.sort_by_key(|change| change.container);
        for quick in later.quick_slots {
            match self
                .quick_slots
                .iter_mut()
                .find(|mine| mine.mode == quick.mode && mine.index == quick.index)
            {
                Some(mine) => *mine = quick,
                None => self.quick_slots.push(quick),
            }
        }
        self.quick_slots
            .sort_by_key(|quick| (quick.mode, quick.index));
    }
}

/// The slots an operation touched, read back into an [`InventoryUpdate`] once it is done, and the
/// entity each filled slot held when it began. When it is done, the quick slots follow the touched
/// slots' items ([`Touched::settle_quick_slots`]).
struct Touched {
    slots: BTreeMap<ContainerKind, BTreeSet<usize>>,
    quick: BTreeSet<(QuickSlotMode, usize)>,
    before: HashMap<(ContainerKind, usize), EntityId>,
    /// The slots whose item's values changed in place.
    patched: BTreeSet<(ContainerKind, usize)>,
}

impl Touched {
    /// Nothing touched yet in `inventory`, as it is before the operation.
    fn of(inventory: &Inventory) -> Self {
        Self {
            slots: BTreeMap::new(),
            quick: BTreeSet::new(),
            before: inventory
                .items()
                .map(|(kind, at, slot)| ((kind, at), slot.item.id))
                .collect(),
            patched: BTreeSet::new(),
        }
    }

    /// The quick slots after the touched slots' items changed, as the authority's 0x5E hears of
    /// each slot whose entity changed (FACT: every container's `FUN_14074ca90` tells the 0x10
    /// PlayerInventory's listeners, which tell its own with the global slot, `FUN_1408d5900`,
    /// `FUN_1408d59c0`): the item that left clears every index of every mode naming the slot
    /// (`FUN_140789050`, `FUN_140788960`); the item that came fills the current mode's first
    /// empty index that takes it (`FUN_140789010`, `FUN_1407887e0`, [`QuickSlots::fill`]). A
    /// count change of the same entity does nothing (its listener's +0x18 does nothing), nor do a
    /// swap's own notices: a swap is its two slots' changes. trvd clears every slot's indices
    /// before it fills any, in slot order (ours: the authority takes one slot at a time).
    fn settle_quick_slots(&mut self, inventory: &mut Inventory) {
        let mut changed = Vec::new();
        for (&kind, slots) in &self.slots {
            for &at in slots {
                let Some(global) = global_slot(kind, at) else {
                    continue;
                };
                let was = self.before.get(&(kind, at)).copied();
                let now = inventory.container(kind).and_then(|held| held.get(at));
                let now = now.map(|slot| (slot.item.id, slot.item.prefab.clone()));
                if was != now.as_ref().map(|(id, _)| *id) {
                    changed.push((global, was.is_some(), now.map(|(_, prefab)| prefab)));
                }
            }
        }
        let left: Vec<i64> = (changed.iter())
            .filter(|(_, left, _)| *left)
            .map(|(global, ..)| *global)
            .collect();
        for mode in QuickSlotMode::ALL {
            for (index, named) in inventory.quick_slots.of_mut(mode).iter_mut().enumerate() {
                if left.contains(named) {
                    *named = -1;
                    self.quick.insert((mode, index));
                }
            }
        }
        for (global, _, came) in changed {
            let filled = came.and_then(|prefab| inventory.quick_slots.fill(global, &prefab));
            self.quick.extend(filled);
        }
    }

    fn slot(&mut self, kind: ContainerKind, at: usize) {
        self.slots.entry(kind).or_default().insert(at);
    }

    fn finish(mut self, inventory: &mut Inventory) -> InventoryUpdate {
        self.settle_quick_slots(inventory);
        let (before, patched) = (&self.before, &self.patched);
        let changes = self
            .slots
            .into_iter()
            .filter_map(|(kind, slots)| {
                let container = inventory.containers.get(&kind)?;
                let slots: Vec<(usize, Option<Slot>)> = slots
                    .into_iter()
                    .map(|at| (at, container.get(at).cloned()))
                    .collect();
                let kept: Vec<usize> = slots
                    .iter()
                    .filter(|(at, slot)| {
                        slot.as_ref()
                            .is_some_and(|slot| before.get(&(kind, *at)) == Some(&slot.item.id))
                    })
                    .map(|(at, _)| *at)
                    .collect();
                let patched = kept
                    .iter()
                    .copied()
                    .filter(|at| patched.contains(&(kind, *at)))
                    .collect();
                let trashed = slots
                    .iter()
                    .filter(|(_, slot)| slot.is_some())
                    .filter_map(|(at, _)| Some((*at, container.trashed(*at)?)))
                    .collect();
                Some(InventoryChange {
                    container: kind,
                    size: container.len(),
                    slots,
                    kept,
                    patched,
                    trashed,
                })
            })
            .collect();
        let quick_slots = self
            .quick
            .into_iter()
            .map(|(mode, index)| QuickSlotChange {
                mode,
                index,
                global: inventory.quick_slots.of(mode)[index],
            })
            .collect();
        InventoryUpdate {
            changes,
            quick_slots,
        }
    }
}

/// A player's inventory: its containers and quick slots.
#[derive(Clone, Debug)]
pub struct Inventory {
    containers: Held,
    quick_slots: QuickSlots,
    /// What it held at its last report ([`Inventory::take_report`]).
    reported: Reported,
}

impl PartialEq for Inventory {
    /// What it holds and its quick slots; its report's state is no part of it.
    fn eq(&self, other: &Self) -> bool {
        self.containers.map == other.containers.map && self.quick_slots == other.quick_slots
    }
}

/// The containers, counting each mutable access: what an inventory holds changes only through
/// one, so a report that finds no new access has nothing to count ([`Inventory::take_report`]).
#[derive(Clone, Debug, Default)]
struct Held {
    map: BTreeMap<ContainerKind, Container>,
    touched: u64,
}

impl std::ops::Deref for Held {
    type Target = BTreeMap<ContainerKind, Container>;

    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.touched = self.touched.wrapping_add(1);
        &mut self.map
    }
}

impl FromIterator<(ContainerKind, Container)> for Held {
    fn from_iter<I: IntoIterator<Item = (ContainerKind, Container)>>(iter: I) -> Self {
        Self {
            map: iter.into_iter().collect(),
            touched: 0,
        }
    }
}

/// What an inventory held at its last report: each prefab's count and the access it was read
/// at (`None` before the first report, which only reads), and what it was told of the items that
/// came since ([`Inventory::mark_looted`], [`Inventory::mark_unplayed`]); the items used on grant
/// that it took in no slot since, to use ([`Inventory::add`], [`Inventory::divert_held`]), and how
/// many of each of those came.
#[derive(Clone, Debug, Default)]
struct Reported {
    at: Option<u64>,
    counts: BTreeMap<String, u64>,
    looted: BTreeMap<String, u64>,
    unplayed: BTreeMap<String, u64>,
    used: Vec<ItemStack>,
    came: BTreeMap<String, u64>,
}

/// What reached or left a player's bag since its last report ([`Inventory::take_report`]), the
/// one account of its items that the quest framework's objectives read (C3): each prefab whose
/// count changed in every container but the ability bar, and by how much, and the loot among
/// what came.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BagReport {
    /// Each prefab whose count changed, and by how much, in prefab order.
    pub moved: Vec<(String, i64)>,
    /// How many of each prefab that came were loot ([`Inventory::mark_looted`]), never more
    /// than came.
    pub looted: BTreeMap<String, u64>,
    /// How many of each prefab that came were no play ([`Inventory::mark_unplayed`]), never
    /// more than came.
    pub unplayed: BTreeMap<String, u64>,
    /// The items used on grant that reached it and took no slot, or that it held from before,
    /// in their order: each to use now (`ItemDef::used_on_grant`, [`Inventory::add`]). Those that
    /// reached it are in `moved` too, as came.
    pub used: Vec<ItemStack>,
}

impl BagReport {
    /// Whether nothing moved and nothing waits to be used.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.used.is_empty()
    }
}

impl Default for Inventory {
    fn default() -> Self {
        Self::new()
    }
}

impl Inventory {
    /// The standard layout, empty and open: every kind but the ability bar, at its
    /// [`ContainerKind::default_size`].
    #[must_use]
    pub fn new() -> Self {
        let containers = ContainerKind::ALL
            .into_iter()
            .filter(|kind| *kind != ContainerKind::Bar)
            .map(|kind| (kind, Container::new(kind, kind.default_size())))
            .collect();
        Self {
            containers,
            quick_slots: QuickSlots::default(),
            reported: Reported::default(),
        }
    }

    /// An inventory without containers, to lay out with [`Inventory::with`].
    #[must_use]
    pub fn empty() -> Self {
        Self {
            containers: Held::default(),
            quick_slots: QuickSlots::default(),
            reported: Reported::default(),
        }
    }

    /// This inventory with `container` in place of its kind's.
    #[must_use]
    pub fn with(mut self, container: Container) -> Self {
        self.containers.insert(container.kind(), container);
        self
    }

    /// What the other players are shown of it: each container whose slots they see
    /// ([`ContainerKind::shown_to_others`]) as it is, every other one emptied
    /// ([`Container::emptied`]). The others' entity of a player builds the same from it as from
    /// the whole, at a fraction of a copy's memory.
    #[must_use]
    pub fn seen_by_others(&self) -> Self {
        let seen = |(kind, held): (&ContainerKind, &Container)| {
            let held = if kind.shown_to_others() {
                held.clone()
            } else {
                held.emptied()
            };
            (*kind, held)
        };
        Self {
            containers: self.containers.iter().map(seen).collect(),
            quick_slots: self.quick_slots.clone(),
            reported: Reported::default(),
        }
    }

    /// The container of `kind`.
    #[must_use]
    pub fn container(&self, kind: ContainerKind) -> Option<&Container> {
        self.containers.get(&kind)
    }

    /// The container of `kind`, to change it outside the operations (a store's load, a test's
    /// setup).
    pub fn container_mut(&mut self, kind: ContainerKind) -> Option<&mut Container> {
        self.containers.get_mut(&kind)
    }

    /// Every container, in [`ContainerKind`] order.
    pub fn containers(&self) -> impl Iterator<Item = &Container> {
        self.containers.values()
    }

    /// Puts each item's stored values in the current form ([`ItemData::settle`]), after a load.
    pub(crate) fn settle(&mut self, tiers: &GemTiers) {
        for container in self.containers.values_mut() {
            container.settle(tiers);
        }
    }

    /// The quick slots.
    #[must_use]
    pub fn quick_slots(&self) -> &QuickSlots {
        &self.quick_slots
    }

    /// The quick slots, to set outside the operations (a store's load).
    pub fn quick_slots_mut(&mut self) -> &mut QuickSlots {
        &mut self.quick_slots
    }

    /// The slot a global slot names ([`resolve_global`]), when it is filled.
    #[must_use]
    pub fn at_global(&self, global: i64) -> Option<&Slot> {
        let (kind, at) = resolve_global(global)?;
        self.containers.get(&kind)?.get(at)
    }

    /// Every filled slot: its container, its index and what it holds.
    pub fn items(&self) -> impl Iterator<Item = (ContainerKind, usize, &Slot)> {
        self.containers.values().flat_map(|container| {
            container
                .slots()
                .enumerate()
                .filter_map(move |(at, slot)| Some((container.kind(), at, slot?)))
        })
    }

    /// How many of the prefab `prefab` the inventory holds, in every container.
    #[must_use]
    pub fn count_of(&self, prefab: &str) -> u64 {
        self.items()
            .filter(|(_, _, slot)| slot.item.prefab == prefab)
            .map(|(_, _, slot)| u64::from(slot.count))
            .sum()
    }

    /// Tells its next report that `count` of `prefab` that reached it were loot: a drop's or a
    /// chest's, picked up or credited, as play counts it (`crate::Act::Gained`).
    pub fn mark_looted(&mut self, prefab: &str, count: u32) {
        let looted = self.reported.looted.entry(prefab.to_owned()).or_default();
        *looted = looted.saturating_add(u64::from(count));
    }

    /// Tells its next report that `count` of `prefab` that reached it were no play: an admin's
    /// drop looted.
    pub fn mark_unplayed(&mut self, prefab: &str, count: u32) {
        let unplayed = self.reported.unplayed.entry(prefab.to_owned()).or_default();
        *unplayed = unplayed.saturating_add(u64::from(count));
    }

    /// What reached or left it since its last report ([`BagReport`]); the first report only reads
    /// what it holds (a join takes it, so that what a player brings is never news). Cheap when
    /// nothing changed: a container's change needs a mutable access, which the report counts.
    ///
    /// The items used on grant it took since are reported apart, to use, and those that reached it
    /// count as came; the first report leaves them to the next, which a join's held ones wait for
    /// ([`Inventory::divert_held`]).
    pub fn take_report(&mut self) -> BagReport {
        let touched = self.containers.touched;
        let Some(at) = self.reported.at else {
            self.reported.looted.clear();
            self.reported.unplayed.clear();
            self.reported.came.clear();
            self.reported.counts = self.bag_counts();
            self.reported.at = Some(touched);
            return BagReport::default();
        };
        let looted = std::mem::take(&mut self.reported.looted);
        let unplayed = std::mem::take(&mut self.reported.unplayed);
        let used = std::mem::take(&mut self.reported.used);
        let came = std::mem::take(&mut self.reported.came);
        if at == touched && used.is_empty() {
            return BagReport::default();
        }
        let counts = self.bag_counts();
        let was = std::mem::replace(&mut self.reported.counts, counts);
        self.reported.at = Some(touched);
        let now = &self.reported.counts;
        let to_i64 = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let mut moved: Vec<(String, i64)> = (now.iter())
            .filter_map(|(prefab, &n)| {
                let before = was.get(prefab).copied().unwrap_or(0);
                (n != before).then(|| (prefab.clone(), to_i64(n) - to_i64(before)))
            })
            .collect();
        moved.extend(
            (was.iter())
                .filter(|(prefab, _)| !now.contains_key(*prefab))
                .map(|(prefab, &n)| (prefab.clone(), -to_i64(n))),
        );
        for (prefab, n) in came {
            match moved.iter_mut().find(|(of, _)| *of == prefab) {
                Some((_, by)) => *by = by.saturating_add(to_i64(n)),
                None => moved.push((prefab, to_i64(n))),
            }
        }
        moved.retain(|(_, by)| *by != 0);
        moved.sort_unstable();
        let came = |marks: BTreeMap<String, u64>| -> BTreeMap<String, u64> {
            (marks.into_iter())
                .filter_map(|(prefab, marked)| {
                    let came = moved.iter().find(|(of, _)| *of == prefab)?.1;
                    let came = u64::try_from(came).ok().filter(|&came| came > 0)?;
                    Some((prefab, marked.min(came)))
                })
                .collect()
        };
        let (looted, unplayed) = (came(looted), came(unplayed));
        BagReport {
            moved,
            looted,
            unplayed,
            used,
        }
    }

    /// Takes every item used on grant it holds out of its slots, to use at the next report
    /// ([`Inventory::take_report`]): those a join brings from before the rule, or that an offline
    /// grant kept ([`Inventory::keep_diverted`]). The slots it emptied.
    pub fn divert_held(&mut self, items: &ItemCatalog) -> InventoryUpdate {
        let held: Vec<(ContainerKind, usize, ItemStack)> = self
            .items()
            .filter(|(kind, _, _)| *kind != ContainerKind::Bar)
            .filter(|(_, _, slot)| {
                items
                    .get(&slot.item.prefab)
                    .is_some_and(|def| def.used_on_grant)
            })
            .map(|(kind, at, slot)| {
                let stack = ItemStack::new(slot.item.prefab.clone(), slot.count)
                    .with_data(slot.item.data.clone());
                (kind, at, stack)
            })
            .collect();
        let mut update = InventoryUpdate::default();
        for (kind, at, stack) in held {
            if let Ok(taken) = self.take(kind, at, stack.count) {
                update.merge(taken);
                self.reported.used.push(stack);
            }
        }
        update
    }

    /// Hands `used`, items used on grant a report had, to its next report, unused yet: they came
    /// already.
    pub fn keep_used(&mut self, used: Vec<ItemStack>) {
        self.reported.used.splice(0..0, used);
    }

    /// Puts the items used on grant it took in no slot since its last report into their
    /// containers after all, as [`Inventory::add`] would put any item: an inventory no world
    /// holds keeps them for its player's next join ([`Inventory::divert_held`]), whose report uses
    /// them. All of them or nothing.
    ///
    /// # Errors
    ///
    /// As [`Inventory::add`]: no room among them.
    pub fn keep_diverted(
        &mut self,
        items: &ItemCatalog,
        ids: &EntityIds,
        now: i64,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let used = std::mem::take(&mut self.reported.used);
        self.reported.came.clear();
        let mut tried = self.clone();
        let mut update = InventoryUpdate::default();
        for stack in &used {
            update.merge(tried.put_anywhere(stack, items, ids, now)?);
        }
        *self = tried;
        Ok(update)
    }

    /// Each prefab's count in every container but the ability bar, whose abilities and chosen
    /// collectables are no items held.
    fn bag_counts(&self) -> BTreeMap<String, u64> {
        let mut counts = BTreeMap::<String, u64>::new();
        let bags = self.containers.values();
        for container in bags.filter(|held| held.kind() != ContainerKind::Bar) {
            for slot in container.slots().flatten() {
                match counts.get_mut(&slot.item.prefab) {
                    Some(n) => *n = n.saturating_add(u64::from(slot.count)),
                    None => {
                        counts.insert(slot.item.prefab.clone(), u64::from(slot.count));
                    }
                }
            }
        }
        counts
    }

    /// The item whose entity id is `id`, with its container and slot.
    #[must_use]
    pub fn find(&self, id: EntityId) -> Option<(ContainerKind, usize, &Slot)> {
        self.items().find(|(_, _, slot)| slot.item.id == id)
    }

    /// The item whose entity id is `id` where a use may take it (an open, a boost, a bait, a key,
    /// a pouch, a consume): not in the Deleted list or the overflow, which hold what went, nor in
    /// the Escrow, whose offer stays as the partner accepted it ([`ContainerKind::Escrow`]).
    #[must_use]
    pub fn usable(&self, id: EntityId) -> Option<(ContainerKind, usize, &Slot)> {
        let unusable = [
            ContainerKind::Deleted,
            ContainerKind::Overflow,
            ContainerKind::Escrow,
        ];
        self.find(id).filter(|(kind, ..)| !unusable.contains(kind))
    }

    fn open(&self, kind: ContainerKind) -> Result<&Container, InventoryRefusal> {
        let container = self
            .containers
            .get(&kind)
            .ok_or(InventoryRefusal::NoContainer)?;
        if container.is_open() {
            Ok(container)
        } else {
            Err(InventoryRefusal::NoAccess)
        }
    }

    fn open_mut(&mut self, kind: ContainerKind) -> Result<&mut Container, InventoryRefusal> {
        self.open(kind)?;
        self.containers
            .get_mut(&kind)
            .ok_or(InventoryRefusal::NoContainer)
    }

    /// Swaps two slots of `kind` (FACT, `FUN_1407468c0`): each slot's item changes, which the quick
    /// slots follow when the operation is done ([`Touched::settle_quick_slots`]; OBSERVED: a quick
    /// slot pointed at a stack moved to an empty slot, docs/research/gear-inventory.md section 2.6).
    fn swap_slots(&mut self, kind: ContainerKind, a: usize, b: usize, touched: &mut Touched) {
        if a == b {
            return;
        }
        let Some(container) = self.containers.get_mut(&kind) else {
            return;
        };
        container.swap(a, b);
        touched.slot(kind, a);
        touched.slot(kind, b);
    }

    /// `SwapItemsWithinInventory` on `kind` (FACT, `FUN_1408d0c20`): the count moves to `to` where
    /// it may (`Container::can_place`), else the two slots swap, each stack keeping its entity, the
    /// quick slots following. In the Deleted list a part keeps its slot's note, onto an empty slot
    /// or a stack noted for the same reason only (ours: a collected copy stays one).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::NoAccess`],
    /// [`InventoryRefusal::BadCount`] for a count of 0 and [`InventoryRefusal::InvalidSlot`],
    /// where the client's authority does nothing; [`InventoryRefusal::CannotHold`] in a container
    /// that takes no plain move ([`ContainerKind::takes_plain_moves`]).
    pub fn swap_within(
        &mut self,
        kind: ContainerKind,
        from: usize,
        to: usize,
        count: u32,
        items: &ItemCatalog,
        ids: &EntityIds,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let container = self.open(kind)?;
        if !kind.takes_plain_moves() {
            return Err(InventoryRefusal::CannotHold);
        }
        if count < 1 {
            return Err(InventoryRefusal::BadCount);
        }
        if !container.valid(from) || !container.valid(to) {
            return Err(InventoryRefusal::InvalidSlot);
        }
        let mut touched = Touched::of(self);
        let empty = container.get(to).is_none();
        let moves_part = match container.get(from) {
            Some(held)
                if count <= held.count
                    && (count != held.count || !empty)
                    && (empty || container.same_reason(from, to)) =>
            {
                let stackable = stacks(items, &held.item.prefab);
                container
                    .can_place(to, &held.item.prefab, &held.item.data, stackable, count)
                    .is_ok()
                    .then(|| held.item.clone())
            }
            _ => None,
        };
        match moves_part {
            Some(item) => {
                let container = self.open_mut(kind)?;
                let note = container.trashed(from).filter(|_| empty);
                let clone = if empty {
                    item.clone_as(ids.next())
                } else {
                    item
                };
                container.add_at(to, clone, count);
                if let Some(note) = note {
                    container.note_trashed(to, note);
                }
                container.remove(from, count);
                touched.slot(kind, from);
                touched.slot(kind, to);
            }
            None => self.swap_slots(kind, from, to, &mut touched),
        }
        Ok(touched.finish(self))
    }

    /// `GiveTo (target, slot, count, target container, requester, target slot)` from `from`'s
    /// slot `at` to `to`, both the player's own (FACT, `FUN_14074b920`): `count` of the item goes
    /// to `target`, or with `None` (the client's −1) wherever it goes (`Container::fits`,
    /// `Container::add_anywhere`), as a clone under a new id or onto a stack of the same item,
    /// which keeps its entity; the source keeps the rest. `TakeFrom` is the same move started from
    /// the target (`FUN_14074b710`).
    ///
    /// The item may go when one of the two is a personal chest, the Deleted list (but for a
    /// collected item's copy, [`DECONSTRUCT_REASON`]) or the overflow, or a crafting material goes
    /// from the bag to the currency bag (FACT, the same-owner cases of `FUN_140749530`); and a
    /// target bag takes only what its category puts there: the build, geode and discovery bags
    /// their own, the bag its own and the currency bag's (FACT, `FUN_14074b920`). Neither side may
    /// be the class gear or the gems ([`ContainerKind::takes_plain_moves`]): the equip and socket
    /// requests change those, with their checks. Not modelled: items that may move anywhere.
    /// Another entity's containers go through [`Inventory::give_to_container`].
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoItem`], [`InventoryRefusal::BadCount`],
    /// [`InventoryRefusal::CannotHold`], [`InventoryRefusal::NoAccess`],
    /// [`InventoryRefusal::NoContainer`], and what the target slot refuses
    /// (`Container::can_place`) or [`InventoryRefusal::NoRoom`].
    #[allow(clippy::too_many_arguments)] // the request's own fields, then the catalog and the ids
    pub fn give_to(
        &mut self,
        from: ContainerKind,
        at: usize,
        count: u32,
        to: ContainerKind,
        target: Option<usize>,
        items: &ItemCatalog,
        ids: &EntityIds,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let source = self.open(from)?;
        let held = source.get(at).ok_or(InventoryRefusal::NoItem)?;
        if count < 1 || count > held.count {
            return Err(InventoryRefusal::BadCount);
        }
        let item = held.item.clone();
        let def = items.get(&item.prefab);
        let destination = self.open(to)?;
        if from == to || !may_move(from, to, def) || self.collected(from, at) {
            return Err(InventoryRefusal::CannotHold);
        }
        let stackable = def.is_some_and(|def| def.stackable);
        match target {
            Some(slot) => {
                destination.can_place(slot, &item.prefab, &item.data, stackable, count)?;
            }
            None => destination.fits(&item.prefab, &item.data, stackable, count)?,
        }
        let mut touched = Touched::of(self);
        let clone = item.clone_as(ids.next());
        self.open_mut(from)?.remove(at, count);
        touched.slot(from, at);
        let destination = self.open_mut(to)?;
        match target {
            Some(slot) => {
                destination.add_at(slot, clone, count);
                touched.slot(to, slot);
            }
            None => {
                for slot in destination.add_anywhere(clone, stackable, count, ids) {
                    touched.slot(to, slot);
                }
            }
        }
        Ok(touched.finish(self))
    }

    /// Moves `count` of the item in slot `at` of `from` into `chest`, another entity's storage
    /// (`crate::chests`), as [`Inventory::give_to`] moves it (FACT, `FUN_14074b920`;
    /// `FUN_140749530`'s rules unread, ours); returns the player's change and the chest's.
    ///
    /// # Errors
    ///
    /// As [`Inventory::give_to`].
    #[allow(clippy::too_many_arguments)] // as give_to
    pub fn give_to_container(
        &mut self,
        from: ContainerKind,
        at: usize,
        count: u32,
        chest: &mut Container,
        target: Option<usize>,
        items: &ItemCatalog,
        ids: &EntityIds,
    ) -> Result<(InventoryUpdate, InventoryChange), InventoryRefusal> {
        let source = self.open(from)?;
        let held = source.get(at).ok_or(InventoryRefusal::NoItem)?;
        if count < 1 || count > held.count {
            return Err(InventoryRefusal::BadCount);
        }
        if self.collected(from, at) || !from.takes_plain_moves() {
            return Err(InventoryRefusal::CannotHold);
        }
        let item = held.item.clone();
        let stackable = items.get(&item.prefab).is_some_and(|def| def.stackable);
        match target {
            Some(slot) => chest.can_place(slot, &item.prefab, &item.data, stackable, count)?,
            None => chest.fits(&item.prefab, &item.data, stackable, count)?,
        }
        let before = ids_of(chest);
        let mut touched = Touched::of(self);
        self.open_mut(from)?.remove(at, count);
        touched.slot(from, at);
        let clone = item.clone_as(ids.next());
        let slots = match target {
            Some(slot) => {
                chest.add_at(slot, clone, count);
                vec![slot]
            }
            None => chest.add_anywhere(clone, stackable, count, ids),
        };
        Ok((
            touched.finish(self),
            InventoryChange::of(chest, &slots, &before),
        ))
    }

    /// Moves `count` of the item in slot `at` of `chest` into the player's `to`, at `target` or
    /// wherever it goes ([`Inventory::give_to_container`]'s way back): the player's container
    /// takes only what its category allows, as a move between its own containers.
    ///
    /// # Errors
    ///
    /// As [`Inventory::give_to`].
    #[allow(clippy::too_many_arguments)] // as give_to
    pub fn take_from_container(
        &mut self,
        chest: &mut Container,
        at: usize,
        count: u32,
        to: ContainerKind,
        target: Option<usize>,
        items: &ItemCatalog,
        ids: &EntityIds,
    ) -> Result<(InventoryUpdate, InventoryChange), InventoryRefusal> {
        let held = chest.get(at).ok_or(InventoryRefusal::NoItem)?;
        if count < 1 || count > held.count {
            return Err(InventoryRefusal::BadCount);
        }
        let item = held.item.clone();
        let def = items.get(&item.prefab);
        if !may_move(chest.kind(), to, def) {
            return Err(InventoryRefusal::CannotHold);
        }
        let stackable = def.is_some_and(|def| def.stackable);
        let destination = self.open(to)?;
        match target {
            Some(slot) => {
                destination.can_place(slot, &item.prefab, &item.data, stackable, count)?
            }
            None => destination.fits(&item.prefab, &item.data, stackable, count)?,
        }
        let before = ids_of(chest);
        let mut touched = Touched::of(self);
        chest.remove(at, count);
        let clone = item.clone_as(ids.next());
        let destination = self.open_mut(to)?;
        match target {
            Some(slot) => {
                destination.add_at(slot, clone, count);
                touched.slot(to, slot);
            }
            None => {
                for slot in destination.add_anywhere(clone, stackable, count, ids) {
                    touched.slot(to, slot);
                }
            }
        }
        Ok((
            touched.finish(self),
            InventoryChange::of(chest, &[at], &before),
        ))
    }

    /// Puts a stack into the container its category names (FACT, `FUN_1408d4bd0`), wherever it
    /// goes there (`Container::add_anywhere`, FACT, `FUN_140744150`), all of it or nothing (FACT,
    /// `FUN_140744710`); `now` in Unix milliseconds. An item used on grant
    /// (`ItemDef::used_on_grant`) takes no slot and always fits: the next report has it to use
    /// ([`Inventory::take_report`]), and the update is empty, as the official server sends no bag
    /// add of one (OBSERVED, data/used_on_grant.yaml).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::UnknownItem`] for a prefab the catalog lacks,
    /// [`InventoryRefusal::BadCount`] for a count of 0, [`InventoryRefusal::NoContainer`] when the
    /// category's container is not here (an item of the bar's), and
    /// [`InventoryRefusal::NoRoom`].
    pub fn add(
        &mut self,
        stack: &ItemStack,
        items: &ItemCatalog,
        ids: &EntityIds,
        now: i64,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let def = self.fitting(stack, items)?;
        if def.used_on_grant {
            // Used the moment it comes, never held: no slot, its use the next report's.
            let came = self.reported.came.entry(def.path.clone()).or_default();
            *came = came.saturating_add(u64::from(stack.count));
            let mut used = stack.clone();
            used.prefab.clone_from(&def.path);
            self.reported.used.push(used);
            return Ok(InventoryUpdate::default());
        }
        self.put_anywhere(stack, items, ids, now)
    }

    /// [`Inventory::add`]'s put, the item used on grant or not.
    fn put_anywhere(
        &mut self,
        stack: &ItemStack,
        items: &ItemCatalog,
        ids: &EntityIds,
        now: i64,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let def = items
            .get(&stack.prefab)
            .ok_or(InventoryRefusal::UnknownItem)?;
        if stack.count < 1 {
            return Err(InventoryRefusal::BadCount);
        }
        let kind = ContainerKind::for_category(&def.category);
        (self.containers.get(&kind))
            .ok_or(InventoryRefusal::NoContainer)?
            .fits(&def.path, &stack.data, def.stackable, stack.count)?;
        let kept = (!stack.decay.is_empty()).then(|| stack.decay.clone());
        let item = Item {
            id: ids.next(),
            prefab: def.path.clone(),
            data: stack.data.clone(),
            locked: None,
            decay: kept.unwrap_or_else(|| decay::fresh(def, now)),
        };
        let mut touched = Touched::of(self);
        let container = self
            .containers
            .get_mut(&kind)
            .ok_or(InventoryRefusal::NoContainer)?;
        for slot in container.add_anywhere(item, def.stackable, stack.count, ids) {
            touched.slot(kind, slot);
        }
        Ok(touched.finish(self))
    }

    /// Whether [`Inventory::add`] would take `stack`, with its refusals.
    ///
    /// # Errors
    ///
    /// As [`Inventory::add`].
    pub fn fits(&self, stack: &ItemStack, items: &ItemCatalog) -> Result<(), InventoryRefusal> {
        self.fitting(stack, items).map(|_| ())
    }

    fn fitting<'a>(
        &self,
        stack: &ItemStack,
        items: &'a ItemCatalog,
    ) -> Result<&'a ItemDef, InventoryRefusal> {
        let def = items
            .get(&stack.prefab)
            .ok_or(InventoryRefusal::UnknownItem)?;
        if stack.count < 1 {
            return Err(InventoryRefusal::BadCount);
        }
        if def.used_on_grant {
            return Ok(def);
        }
        self.containers
            .get(&ContainerKind::for_category(&def.category))
            .ok_or(InventoryRefusal::NoContainer)?
            .fits(&def.path, &stack.data, def.stackable, stack.count)?;
        Ok(def)
    }

    /// How many of the prefab `prefab` (ASCII case ignored) a craft may take: those in the open
    /// containers of [`ContainerKind::CRAFTING`].
    #[must_use]
    pub fn crafting_count(&self, prefab: &str) -> u64 {
        self.count_in(prefab, &ContainerKind::CRAFTING)
    }

    /// How many of the prefab `prefab` (ASCII case ignored) the open containers of `kinds` hold.
    #[must_use]
    pub fn count_in(&self, prefab: &str, kinds: &[ContainerKind]) -> u64 {
        kinds
            .iter()
            .filter_map(|kind| self.containers.get(kind))
            .filter(|container| container.is_open())
            .flat_map(Container::slots)
            .flatten()
            .filter(|slot| slot.item.prefab.eq_ignore_ascii_case(prefab))
            .map(|slot| u64::from(slot.count))
            .sum()
    }

    /// Takes `count` of the prefab `prefab` (ASCII case ignored) for a craft, all of it or nothing,
    /// from the open containers of [`ContainerKind::CRAFTING`]: the one its category names first,
    /// then the others in their order, each from its first slot (INFERRED).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoItem`] when they hold fewer ([`Inventory::crafting_count`]).
    pub fn take_prefab(
        &mut self,
        prefab: &str,
        count: u64,
        items: &ItemCatalog,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        if self.crafting_count(prefab) < count {
            return Err(InventoryRefusal::NoItem);
        }
        let first = items
            .get(prefab)
            .map(|def| ContainerKind::for_category(&def.category))
            .filter(|kind| ContainerKind::CRAFTING.contains(kind));
        let order = first.into_iter().chain(
            ContainerKind::CRAFTING
                .into_iter()
                .filter(|kind| Some(*kind) != first),
        );
        let mut touched = Touched::of(self);
        let mut left = count;
        for kind in order {
            let Some(container) = self.containers.get_mut(&kind) else {
                continue;
            };
            if !container.is_open() {
                continue;
            }
            for at in 0..container.len() {
                if left == 0 {
                    break;
                }
                let Some(held) = container.get(at) else {
                    continue;
                };
                if !held.item.prefab.eq_ignore_ascii_case(prefab) {
                    continue;
                }
                let taken = held.count.min(u32::try_from(left).unwrap_or(u32::MAX));
                container.remove(at, taken);
                touched.slot(kind, at);
                left -= u64::from(taken);
            }
        }
        Ok(touched.finish(self))
    }

    /// Takes `count` of the item in slot `at` of `kind` away for good, the Deleted list keeping
    /// nothing: an admin's removal (the client has no such request), or what a placement or a use
    /// takes. Never from the Escrow, which only the trade's own moves empty
    /// (`Inventory::take_offer`).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::NoItem`],
    /// [`InventoryRefusal::BadCount`] and [`InventoryRefusal::CannotHold`] for the Escrow.
    pub fn take(
        &mut self,
        kind: ContainerKind,
        at: usize,
        count: u32,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        if kind == ContainerKind::Escrow {
            return Err(InventoryRefusal::CannotHold);
        }
        self.take_any(kind, at, count)
    }

    /// [`Inventory::take`] from any container, the Escrow too.
    fn take_any(
        &mut self,
        kind: ContainerKind,
        at: usize,
        count: u32,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let container = self
            .containers
            .get(&kind)
            .ok_or(InventoryRefusal::NoContainer)?;
        let held = container.get(at).ok_or(InventoryRefusal::NoItem)?;
        if count < 1 || count > held.count {
            return Err(InventoryRefusal::BadCount);
        }
        let mut touched = Touched::of(self);
        if let Some(container) = self.containers.get_mut(&kind) {
            container.remove(at, count);
        }
        touched.slot(kind, at);
        Ok(touched.finish(self))
    }

    /// Moves the item in slot `from` into slot `to` of another container, and what `to` held, if
    /// anything, back into `from`: an equip's move (FACT, the PlayerInventory's vtable +0x138 from
    /// `FUN_1407c2400`, docs/research/gear-items.md section 2.4). Each item moved becomes a new
    /// entity under an id from `ids`, as every move between containers does (OBSERVED, section
    /// 3.4), the quick slots following the two slots' items, as every operation's do.
    /// Of a stack, `count` goes alone into an empty `to`, the rest staying.
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::InvalidSlot`],
    /// [`InventoryRefusal::NoItem`], [`InventoryRefusal::BadCount`] for a count of 0 or above the
    /// stack, [`InventoryRefusal::NoRoom`] for part of a stack onto a filled slot and
    /// [`InventoryRefusal::CannotHold`] for a collected item's copy ([`DECONSTRUCT_REASON`]).
    pub fn move_across(
        &mut self,
        from: (ContainerKind, usize),
        to: (ContainerKind, usize),
        count: u32,
        ids: &EntityIds,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let source = self
            .containers
            .get(&from.0)
            .ok_or(InventoryRefusal::NoContainer)?;
        let target = self
            .containers
            .get(&to.0)
            .ok_or(InventoryRefusal::NoContainer)?;
        if from.0 == to.0 || !source.valid(from.1) || !target.valid(to.1) {
            return Err(InventoryRefusal::InvalidSlot);
        }
        if self.collected(from.0, from.1) || [from.0, to.0].contains(&ContainerKind::Escrow) {
            return Err(InventoryRefusal::CannotHold);
        }
        let held = source.get(from.1).ok_or(InventoryRefusal::NoItem)?.clone();
        if count < 1 || count > held.count {
            return Err(InventoryRefusal::BadCount);
        }
        let back = target.get(to.1).cloned();
        if count < held.count && back.is_some() {
            return Err(InventoryRefusal::NoRoom);
        }
        let mut touched = Touched::of(self);
        let moved = held.item.clone_as(ids.next());
        if let Some(source) = self.containers.get_mut(&from.0) {
            source.remove(from.1, count);
        }
        if let Some(back) = back {
            let returned = back.item.clone_as(ids.next());
            if let Some(source) = self.containers.get_mut(&from.0) {
                source.add_at(from.1, returned, back.count);
            }
        }
        if let Some(target) = self.containers.get_mut(&to.0) {
            target.put(to.1, None);
            target.add_at(to.1, moved, count);
        }
        touched.slot(from.0, from.1);
        touched.slot(to.0, to.1);
        Ok(touched.finish(self))
    }

    /// Moves the whole stack in slot `at` of `kind` into the bag wherever it goes, under an id from
    /// `ids` or onto a stack: an unequip's return of a piece (FACT, `FUN_1407c33e0`).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::NoItem`] and
    /// [`InventoryRefusal::NoRoom`] when the bag cannot take it.
    pub fn return_to_bag(
        &mut self,
        kind: ContainerKind,
        at: usize,
        items: &ItemCatalog,
        ids: &EntityIds,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        if kind == ContainerKind::Escrow {
            return Err(InventoryRefusal::CannotHold);
        }
        let held = self
            .containers
            .get(&kind)
            .ok_or(InventoryRefusal::NoContainer)?
            .get(at)
            .ok_or(InventoryRefusal::NoItem)?
            .clone();
        let stackable = stacks(items, &held.item.prefab);
        self.containers
            .get(&ContainerKind::Adventure)
            .ok_or(InventoryRefusal::NoContainer)?
            .fits(&held.item.prefab, &held.item.data, stackable, held.count)?;
        let mut touched = Touched::of(self);
        if let Some(source) = self.containers.get_mut(&kind) {
            source.remove(at, held.count);
        }
        touched.slot(kind, at);
        if let Some(bag) = self.containers.get_mut(&ContainerKind::Adventure) {
            let clone = held.item.clone_as(ids.next());
            for slot in bag.add_anywhere(clone, stackable, held.count, ids) {
                touched.slot(ContainerKind::Adventure, slot);
            }
        }
        Ok(touched.finish(self))
    }

    /// Puts `data` in place of the values of the item in slot `at` of `kind`, which keeps its
    /// entity and count: an upgrade's change, sent as a patch of that entity (OBSERVED, S1's gem
    /// upgrade).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`] and [`InventoryRefusal::NoItem`].
    pub fn replace_data(
        &mut self,
        kind: ContainerKind,
        at: usize,
        data: ItemData,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        self.patch(kind, at, |item| item.data = data)
    }

    /// Sets the Loot Collector lock of the item in slot `at` of `kind` (`SetDeconstructLocked`),
    /// kept only when it is not the item's default ([`crate::deconstruct::lock_default`] by its
    /// prefab in `items`), so a default is never taken for a choice; sent as a patch of that
    /// entity (OBSERVED, its 0x62 field 22 alone).
    ///
    /// # Errors
    ///
    /// As [`Inventory::replace_data`].
    pub fn set_locked(
        &mut self,
        kind: ContainerKind,
        at: usize,
        locked: bool,
        items: &ItemCatalog,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        self.patch(kind, at, |item| {
            let default = crate::deconstruct::lock_default(items.get(&item.prefab), &item.data);
            item.locked = (locked != default).then_some(locked);
        })
    }

    /// `change` made to the item in slot `at` of `kind` in place ([`Inventory::replace_data`]).
    fn patch(
        &mut self,
        kind: ContainerKind,
        at: usize,
        change: impl FnOnce(&mut Item),
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        // An offered item stays as the partner saw it (ContainerKind::Escrow).
        if kind == ContainerKind::Escrow {
            return Err(InventoryRefusal::CannotHold);
        }
        let mut touched = Touched::of(self);
        let item = self
            .containers
            .get_mut(&kind)
            .ok_or(InventoryRefusal::NoContainer)?
            .item_mut(at)
            .ok_or(InventoryRefusal::NoItem)?;
        change(item);
        touched.slot(kind, at);
        touched.patched.insert((kind, at));
        Ok(touched.finish(self))
    }

    /// Puts `stack` into the empty slot `at` of `kind` as a new entity under an id from `ids`: the
    /// server's own placements, a new player's starter items among them
    /// ([`crate::PlayerSeed::starter_items`]).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::InvalidSlot`],
    /// [`InventoryRefusal::BadCount`] for a count of 0 and [`InventoryRefusal::NoRoom`] for a
    /// filled slot.
    pub fn put_new(
        &mut self,
        kind: ContainerKind,
        at: usize,
        stack: &ItemStack,
        ids: &EntityIds,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let container = self
            .containers
            .get(&kind)
            .ok_or(InventoryRefusal::NoContainer)?;
        if !container.valid(at) {
            return Err(InventoryRefusal::InvalidSlot);
        }
        if stack.count < 1 {
            return Err(InventoryRefusal::BadCount);
        }
        if container.get(at).is_some() {
            return Err(InventoryRefusal::NoRoom);
        }
        let mut touched = Touched::of(self);
        let item = Item {
            id: ids.next(),
            prefab: stack.prefab.clone(),
            data: stack.data.clone(),
            locked: None,
            decay: Vec::new(),
        };
        if let Some(container) = self.containers.get_mut(&kind) {
            container.add_at(at, item, stack.count.min(kind.stack_limit()));
        }
        touched.slot(kind, at);
        Ok(touched.finish(self))
    }

    /// Grows the container of `kind` to `size` slots, the new ones empty (a bag expansion): the
    /// update names them, so that the client's copy takes the new size. Nothing for a container
    /// that holds `size` already, or none of that kind.
    pub fn grow(&mut self, kind: ContainerKind, size: usize) -> InventoryUpdate {
        let mut touched = Touched::of(self);
        let Some(container) = self.containers.get_mut(&kind) else {
            return InventoryUpdate::default();
        };
        let before = container.len();
        if !container.extend_to(size) {
            return InventoryUpdate::default();
        }
        for at in before..size {
            touched.slot(kind, at);
        }
        touched.finish(self)
    }

    /// `TrashItem (slot, count)` on `kind` (FACT, `FUN_140749ea0`): [`Inventory::destroy`] for
    /// [`TRASH_REASON`].
    ///
    /// # Errors
    ///
    /// As [`Inventory::destroy`].
    pub fn trash(
        &mut self,
        kind: ContainerKind,
        at: usize,
        count: u32,
        items: &ItemCatalog,
        ids: &EntityIds,
        now: u64,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        self.destroy(kind, at, count, TRASH_REASON, items, ids, now)
    }

    /// `count` of the item in slot `at` of `kind` goes, a trash's or the Loot Collector's. An
    /// equippable item (with 0x82) of a rarity above Resplendent, or a geode companion, waits in
    /// the Deleted list as a clone of that count under a new id, noted with `now` (seconds since
    /// the Unix epoch) and `reason` (FACT, `FUN_140706860`), in its first empty slot. A full list
    /// first gives up its oldest item when that one is older than [`DELETED_KEEP_SECS`], else the
    /// oldest of its lowest rarity (FACT, `FUN_140705d40`, `FUN_140706460`).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::NoItem`] and
    /// [`InventoryRefusal::BadCount`].
    #[allow(clippy::too_many_arguments)] // a trash's fields, the reason, the catalog and the ids
    pub fn destroy(
        &mut self,
        kind: ContainerKind,
        at: usize,
        count: u32,
        reason: i64,
        items: &ItemCatalog,
        ids: &EntityIds,
        now: u64,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let container = self
            .containers
            .get(&kind)
            .ok_or(InventoryRefusal::NoContainer)?;
        if kind == ContainerKind::Escrow {
            return Err(InventoryRefusal::CannotHold);
        }
        let held = container.get(at).ok_or(InventoryRefusal::NoItem)?;
        if count < 1 || count > held.count {
            return Err(InventoryRefusal::BadCount);
        }
        let item = held.item.clone();
        let mut touched = Touched::of(self);
        if kind != ContainerKind::Deleted && kept_when_trashed(&item, items.get(&item.prefab)) {
            let note = Trashed { at: now, reason };
            self.keep_trashed(item.clone_as(ids.next()), count, items, note, &mut touched);
        }
        if let Some(container) = self.containers.get_mut(&kind) {
            container.remove(at, count);
        }
        touched.slot(kind, at);
        Ok(touched.finish(self))
    }

    /// Puts a trashed item into the Deleted list (`FUN_140705d40`).
    fn keep_trashed(
        &mut self,
        item: Item,
        count: u32,
        items: &ItemCatalog,
        note: Trashed,
        touched: &mut Touched,
    ) {
        let Some(deleted) = self.containers.get_mut(&ContainerKind::Deleted) else {
            return;
        };
        let free = deleted.slots().position(|slot| slot.is_none());
        let at = match free {
            Some(at) => Some(at),
            None => {
                let given_up = given_up(deleted, items, note.at);
                if let Some(at) = given_up {
                    let count = deleted.get(at).map_or(0, |slot| slot.count);
                    deleted.remove(at, count);
                }
                given_up
            }
        };
        let Some(at) = at else {
            return;
        };
        let limit = ContainerKind::Deleted.stack_limit();
        deleted.add_at(at, item, count.min(limit));
        deleted.note_trashed(at, note);
        touched.slot(ContainerKind::Deleted, at);
    }

    /// Whether slot `at` of `kind` holds a collected item's copy, which stays in the Deleted list
    /// ([`DECONSTRUCT_REASON`]).
    fn collected(&self, kind: ContainerKind, at: usize) -> bool {
        let note = self.containers.get(&kind).and_then(|held| held.trashed(at));
        kind == ContainerKind::Deleted && note.is_some_and(|note| note.reason == DECONSTRUCT_REASON)
    }

    /// `ReorderAndCleanUp (first, end, order)` on `kind` (FACT, `FUN_140746080`), at most once a
    /// [`SORT_GAP`]: `order`'s swaps (`FUN_140746200`; INFERRED the pair's meaning), then the
    /// merges (`FUN_140744e80`) and the close-up (`FUN_140744d80`).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoContainer`], [`InventoryRefusal::TooSoon`],
    /// [`InventoryRefusal::InvalidRange`] and [`InventoryRefusal::CannotHold`] for a container that
    /// takes no plain move ([`ContainerKind::takes_plain_moves`]).
    pub fn sort(
        &mut self,
        kind: ContainerKind,
        first: usize,
        end: usize,
        order: &[(usize, EntityId)],
        items: &ItemCatalog,
        now: Instant,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        let container = self
            .containers
            .get(&kind)
            .ok_or(InventoryRefusal::NoContainer)?;
        if !kind.takes_plain_moves() {
            return Err(InventoryRefusal::CannotHold);
        }
        if container
            .last_sort
            .is_some_and(|last| now.saturating_duration_since(last) <= SORT_GAP)
        {
            return Err(InventoryRefusal::TooSoon);
        }
        if first >= end || end > container.len() {
            return Err(InventoryRefusal::InvalidRange);
        }
        let mut touched = Touched::of(self);
        // The client's order: a map of entity id to slot, kept as the swaps go.
        let mut where_is: HashMap<EntityId, usize> = container
            .slots()
            .enumerate()
            .filter_map(|(at, slot)| Some((slot.as_ref()?.item.id, at)))
            .collect();
        for &(slot, id) in order {
            let Some(&from) = where_is.get(&id) else {
                continue;
            };
            let valid = self
                .containers
                .get(&kind)
                .is_some_and(|container| container.valid(slot));
            if !valid {
                continue;
            }
            self.swap_slots(kind, from, slot, &mut touched);
            let container = &self.containers[&kind];
            for at in [from, slot] {
                if let Some(held) = container.get(at) {
                    where_is.insert(held.item.id, at);
                }
            }
        }
        self.merge_stacks(kind, first, end, items, &mut touched);
        // Close up: each item goes to the first empty slot before it.
        let mut free = first;
        for at in first..end {
            if self.containers[&kind].get(at).is_none() {
                continue;
            }
            while free < at && self.containers[&kind].get(free).is_some() {
                free += 1;
            }
            if free < at && self.containers[&kind].get(free).is_none() {
                self.swap_slots(kind, at, free, &mut touched);
            }
        }
        if let Some(container) = self.containers.get_mut(&kind) {
            container.last_sort = Some(now);
        }
        Ok(touched.finish(self))
    }

    /// The range's stacks of each stackable item, the first ones filled from the later ones up to
    /// the stack limit, in slot order (FACT, `FUN_140744e80`); in the Deleted list only stacks
    /// noted for the same reason (`Container::same_reason`).
    fn merge_stacks(
        &mut self,
        kind: ContainerKind,
        first: usize,
        end: usize,
        items: &ItemCatalog,
        touched: &mut Touched,
    ) {
        let Some(container) = self.containers.get_mut(&kind) else {
            return;
        };
        let limit = kind.stack_limit();
        let mut grouped = BTreeSet::new();
        for start in first..end {
            if grouped.contains(&start) {
                continue;
            }
            let Some(head) = container.get(start) else {
                continue;
            };
            if !stacks(items, &head.item.prefab) {
                continue;
            }
            let head = &head.item;
            let group: Vec<usize> = (start..end)
                .filter(|&at| {
                    let same = container
                        .get(at)
                        .is_some_and(|slot| slot.item.same_as(&head.prefab, &head.data));
                    same && container.same_reason(start, at)
                })
                .collect();
            grouped.extend(group.iter().copied());
            for (i, &into) in group.iter().enumerate() {
                for &from in &group[i + 1..] {
                    let have = container.get(into).map_or(0, |slot| slot.count);
                    let room = limit.saturating_sub(have);
                    let there = container.get(from).map_or(0, |slot| slot.count);
                    if have == 0 || room == 0 {
                        break;
                    }
                    let moved = there.min(room);
                    if moved > 0 && container.remove(from, moved) {
                        container.grow(into, moved);
                        touched.slot(kind, from);
                        touched.slot(kind, into);
                    }
                }
            }
        }
    }

    /// `SetQuickSlot (mode, index, global slot)` (FACT, `FUN_1407896f0`): −1 clears the index, else
    /// the mode's other indices naming that slot clear and the index takes it, when the mode takes
    /// the item there (`FUN_140788f10`, [`QuickSlotMode::takes`]). The authority clears the other
    /// indices before its check; trvd checks first, so that a refusal changes nothing (ours: they
    /// differ only where a quick slot already names an item the check refuses, which every world
    /// entry clears, [`Inventory::check_quick_slots`]).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::InvalidSlot`] for an index the mode lacks, [`InventoryRefusal::NoItem`]
    /// for a global slot that holds nothing, [`InventoryRefusal::NotForQuickSlot`] for an item the
    /// mode does not take.
    pub fn set_quick_slot(
        &mut self,
        mode: QuickSlotMode,
        index: usize,
        global: i64,
        items: &ItemCatalog,
    ) -> Result<InventoryUpdate, InventoryRefusal> {
        if index >= mode.slot_count() {
            return Err(InventoryRefusal::InvalidSlot);
        }
        if global != -1 {
            let held = self.at_global(global).ok_or(InventoryRefusal::NoItem)?;
            let def = items.get(&held.item.prefab);
            if !def.is_some_and(|def| mode.takes(def)) {
                return Err(InventoryRefusal::NotForQuickSlot);
            }
        }
        let mut touched = Touched::of(self);
        let slots = self.quick_slots.of_mut(mode);
        if global != -1 {
            for (other, named) in slots.iter_mut().enumerate() {
                if other != index && *named == global {
                    *named = -1;
                    touched.quick.insert((mode, other));
                }
            }
        }
        if slots[index] != global || mode.echoes_unchanged() {
            slots[index] = global;
            touched.quick.insert((mode, index));
        }
        Ok(touched.finish(self))
    }

    /// The quick slots checked as the authority checks them when its player enters a world (FACT,
    /// `FUN_140789b50`, the 0x5E component's slot 17): each index that names a slot holding
    /// nothing, or an item its mode does not take ([`QuickSlotMode::takes`]), clears.
    pub fn check_quick_slots(&mut self, items: &ItemCatalog) -> InventoryUpdate {
        let mut touched = Touched::of(self);
        for mode in QuickSlotMode::ALL {
            for index in 0..mode.slot_count() {
                let global = self.quick_slots.of(mode)[index];
                let held = (global != -1).then(|| self.at_global(global)).flatten();
                let def = held.and_then(|held| items.get(&held.item.prefab));
                if global != -1 && !def.is_some_and(|def| mode.takes(def)) {
                    self.quick_slots.of_mut(mode)[index] = -1;
                    touched.quick.insert((mode, index));
                }
            }
        }
        touched.finish(self)
    }
}

/// Whether the prefab's stacks merge (0x62 field 8; an item the catalog lacks does not stack).
fn stacks(items: &ItemCatalog, prefab: &str) -> bool {
    items.get(prefab).is_some_and(|def| def.stackable)
}

/// Whether an item may go from `from` to `to` of one owner ([`Inventory::give_to`]).
fn may_move(from: ContainerKind, to: ContainerKind, def: Option<&ItemDef>) -> bool {
    // Only the trade's own moves change the Escrow (Inventory::into_escrow), and only the equip
    // and socket requests the class gear and the gems.
    if !from.takes_plain_moves() || !to.takes_plain_moves() {
        return false;
    }
    let category = def.map_or("", |def| def.category.as_str());
    let home = ContainerKind::for_category(category);
    // A target bag takes what its category puts there (FUN_14074b920).
    let takes = match to {
        ContainerKind::Build | ContainerKind::Geode | ContainerKind::Discovery => home == to,
        ContainerKind::Adventure => {
            matches!(home, ContainerKind::Adventure | ContainerKind::Currency)
        }
        _ => true,
    };
    // The pairs FUN_140749530 lets through for one owner; a community chest's storage as a
    // personal chest (ours: the rules for another entity's storage were not read).
    let pair = [from, to].into_iter().any(|kind| {
        kind.is_personal_chest()
            || matches!(
                kind,
                ContainerKind::Deleted
                    | ContainerKind::Overflow
                    | ContainerKind::Service
                    | ContainerKind::ClubService
            )
    }) || (category == "Crafting"
        && from == ContainerKind::Adventure
        && to == ContainerKind::Currency);
    takes && pair
}

/// Whether a trashed item waits in the Deleted list (FACT, `FUN_140706860`): it is equippable
/// (0x82) and of a rarity above Resplendent (0x62 field 9, its own when it has one), or a geode
/// companion.
fn kept_when_trashed(item: &Item, def: Option<&ItemDef>) -> bool {
    let Some(def) = def else {
        return false;
    };
    let rarity = item.data.rarity().unwrap_or(def.rarity);
    def.equip.is_some()
        && (rarity > libretrv_content::tables::item_rarity::RESPLENDENT
            || def.item_type == item_type::GEODE_COMPANION)
}

/// The slot a full Deleted list gives up (FACT, `FUN_140706460`): its oldest item when that one is
/// older than [`DELETED_KEEP_SECS`], else the oldest of those of its lowest rarity; the first of
/// equals.
fn given_up(deleted: &Container, items: &ItemCatalog, now: u64) -> Option<usize> {
    let rarity_of = |slot: &Slot| {
        let prefab = || items.get(&slot.item.prefab).map_or(0, |def| def.rarity);
        slot.item.data.rarity().unwrap_or_else(prefab)
    };
    let held: Vec<(usize, u64, i64)> = deleted
        .slots()
        .enumerate()
        .filter_map(|(at, slot)| {
            let slot = slot.as_ref()?;
            let when = deleted.trashed(at).map_or(now, |note| note.at);
            Some((at, when, rarity_of(slot)))
        })
        .collect();
    let oldest = held.iter().min_by_key(|(at, when, _)| (*when, *at))?;
    if now.saturating_sub(oldest.1) > DELETED_KEEP_SECS {
        return Some(oldest.0);
    }
    let lowest = held.iter().map(|(_, _, rarity)| *rarity).min()?;
    held.iter()
        .filter(|(_, _, rarity)| *rarity == lowest)
        .min_by_key(|(at, when, _)| (*when, *at))
        .map(|(at, _, _)| *at)
}

#[cfg(test)]
mod tests;
