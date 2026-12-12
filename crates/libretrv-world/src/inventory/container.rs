//! A player's containers: what each is, and the slot moves the client's inventory class makes.
//!
//! FACT for the kinds, registry indices, global slots and stack limits (docs/research/gear-inventory.md
//! section 2.1, the component YAML); the sizes are OBSERVED or ours
//! ([`ContainerKind::default_size`]).

use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::InventoryRefusal;
use super::item::{Item, ItemData, Slot};
use crate::events::EntityIds;

/// The Escrow's slots, the stacks a side the trade window shows (FACT, `FUN_140394840` opens it
/// with 16 a side; data/trading.yaml's `trade.escrow_slots`, client-fixed).
pub const ESCROW_SLOTS: usize = 16;

/// A container of a player's (docs/research/gear-inventory.md section 2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContainerKind {
    /// `AdventureInventory`, the bag: gear, gems, consumables, most items.
    Adventure,
    /// `BuildInventory`: blocks, decorations, placeables.
    Build,
    /// The ability bar (`Transient`): abilities and the chosen collectables. trvd's player
    /// builder fills it; [`super::Inventory::new`] leaves it out.
    Bar,
    /// `ClassInventory`: each class's gear, six slots a class ([`super::class_slot`]); the equip
    /// requests fill it, no plain move ([`ContainerKind::takes_plain_moves`]).
    Class,
    /// `CurrencyInventory`: currencies and crafting materials.
    Currency,
    /// `GeodeInventory`.
    Geode,
    /// `DiscoveryInventory`.
    Discovery,
    /// `EquippedModuleInventory`.
    Modules,
    /// `GemInventory`: each class's socketed gems ([`super::gem_slot`]); the socket requests
    /// fill it, no plain move ([`ContainerKind::takes_plain_moves`]).
    Gems,
    /// `PersonalChest1`.
    PersonalChest1,
    /// `PersonalChest2`.
    PersonalChest2,
    /// `PersonalChest3`.
    PersonalChest3,
    /// `PersonalChest4`.
    PersonalChest4,
    /// `PersonalChest5`.
    PersonalChest5,
    /// `PersonalChest6`.
    PersonalChest6,
    /// `Deleted`: the items trashed last ([`super::Inventory::trash`]).
    Deleted,
    /// `OverflowInventory` (INFERRED: items that did not fit).
    Overflow,
    /// `Escrow` (0xE2, index 113): what the player offers in a trade, 16 stacks (FACT the
    /// component and its 9,999 stack limit). Others are shown it, as the partner's
    /// window reads it. Only the trade's moves fill and empty it
    /// ([`super::Inventory::into_escrow`], [`super::Inventory::out_of_escrow`],
    /// [`super::Inventory::pour_escrow`]); every other operation refuses it. Kept compact from
    /// slot 0 (ours; the official deltas named one element of a 16-slot vector, OBSERVED).
    Escrow,
    /// `ServiceInventory` (0x822): a community chest's storage, which the chest window shows and
    /// its `GiveTo` and `TakeFrom` name (registry index 1041, OBSERVED on the rig; FACT the
    /// component). The chest prefab's own `FlatInventory` (0x16) is not what the window uses.
    /// Never a player's: [`ContainerKind::ALL`] leaves it out, and the chests keep it
    /// (`crate::chests`).
    Service,
    /// The club chests' `ServiceInventory` (0x1A6, registry index 211; FACT `FUN_14073bdd0`, its
    /// slots in section 0 field 0 as 0x822's, the component schema): the `clubchest` and
    /// `officerchest` world services' storage, which the window shows and the moves name.
    /// Never a player's, as [`ContainerKind::Service`].
    ClubService,
}

impl ContainerKind {
    /// Every kind, in this order.
    pub const ALL: [Self; 18] = [
        Self::Adventure,
        Self::Build,
        Self::Bar,
        Self::Class,
        Self::Currency,
        Self::Geode,
        Self::Discovery,
        Self::Modules,
        Self::Gems,
        Self::PersonalChest1,
        Self::PersonalChest2,
        Self::PersonalChest3,
        Self::PersonalChest4,
        Self::PersonalChest5,
        Self::PersonalChest6,
        Self::Deleted,
        Self::Overflow,
        Self::Escrow,
    ];

    /// The six personal chests.
    pub const PERSONAL_CHESTS: [Self; 6] = [
        Self::PersonalChest1,
        Self::PersonalChest2,
        Self::PersonalChest3,
        Self::PersonalChest4,
        Self::PersonalChest5,
        Self::PersonalChest6,
    ];

    /// The containers a craft counts and takes its ingredients from: the client counts its
    /// PlayerInventory and the six personal chests (FACT, `FUN_1407ec9c0`), and PlayerInventory
    /// is taken to be the currency bag, the build bag, the bag and the Geode bag (INFERRED; the
    /// Geode bag holds the Geode category's materials, crystal among them, which the Module
    /// Workbench's recipes, Thundros' prices and the hub's upgrades take: OBSERVED an upgrade took
    /// crystal and Ancient Gears from 0x368). The Deleted list, the overflow, the class inventory,
    /// the gems and the module bags are left out (INFERRED).
    pub const CRAFTING: [Self; 10] = [
        Self::Currency,
        Self::Build,
        Self::Adventure,
        Self::Geode,
        Self::PersonalChest1,
        Self::PersonalChest2,
        Self::PersonalChest3,
        Self::PersonalChest4,
        Self::PersonalChest5,
        Self::PersonalChest6,
    ];

    /// The component's registry index, by which the client's requests name a container
    /// (`SwapItemsWithinInventory`'s and `GiveTo`'s container index; FACT). Its wire id is twice
    /// it.
    #[must_use]
    pub const fn index(self) -> u32 {
        match self {
            Self::Adventure => 203,
            Self::Build => 201,
            Self::Bar => 202,
            Self::Class => 224,
            Self::Currency => 144,
            Self::Geode => 436,
            Self::Discovery => 442,
            Self::Modules => 469,
            Self::Gems => 364,
            Self::PersonalChest1 => 121,
            Self::PersonalChest2 => 122,
            Self::PersonalChest3 => 123,
            Self::PersonalChest4 => 124,
            Self::PersonalChest5 => 456,
            Self::PersonalChest6 => 1047,
            Self::Deleted => 341,
            Self::Overflow => 168,
            Self::Escrow => 113,
            Self::Service => 1041,
            Self::ClubService => 211,
        }
    }

    /// The kind of a registry index.
    #[must_use]
    pub fn from_index(index: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.index() == index)
    }

    /// Its global slots, when it has any: the first and the end, exclusive (FACT, the table of
    /// `FUN_1408d3cc0` and `FUN_1408d5060` at `0x14115BCA0`). Requests that name an item in more
    /// than one container take a global slot ([`super::global_slot`]).
    #[must_use]
    pub const fn global_range(self) -> Option<(i64, i64)> {
        match self {
            Self::Adventure => Some((0, 200)),
            Self::Build => Some((200, 400)),
            Self::Bar => Some((400, 700)),
            Self::Class => Some((700, 1000)),
            Self::Currency => Some((1000, 1600)),
            Self::Geode => Some((1600, 1900)),
            Self::Discovery => Some((1900, 2100)),
            Self::Modules => Some((2100, 2200)),
            _ => None,
        }
    }

    /// How many of an item one slot holds: 1,000,000,000 in the currency bag, 9,999 elsewhere
    /// (FACT, each class's vtable slot 25; the auction's 2^31 − 1 is not modelled).
    #[must_use]
    pub const fn stack_limit(self) -> u32 {
        match self {
            Self::Currency => 1_000_000_000,
            _ => 9_999,
        }
    }

    /// Whether other players are shown its slots: the bag, the bar, the class inventory, the
    /// geode bag, the discovery bag and the modules (FACT, each class's predicate at vtable +0x218;
    /// OBSERVED on the strangers of S1), and the Escrow (FACT, its public section 0; OBSERVED, a
    /// bystander was sent a trader's Escrow).
    #[must_use]
    pub const fn shown_to_others(self) -> bool {
        matches!(
            self,
            Self::Adventure
                | Self::Bar
                | Self::Class
                | Self::Geode
                | Self::Discovery
                | Self::Modules
                | Self::Escrow
        )
    }

    /// Whether the plain moves (`SwapItemsWithinInventory`, `GiveTo` and `TakeFrom`,
    /// `ReorderAndCleanUp`, a chest's deposit and withdrawal, an offer) may fill or empty it: not
    /// the Escrow, which only the trade's own moves change, nor the class gear and the gems, which
    /// only the equip and socket paths change, after their checks (`crate::gear::check`,
    /// `crate::sockets::check`).
    #[must_use]
    pub const fn takes_plain_moves(self) -> bool {
        !matches!(self, Self::Escrow | Self::Class | Self::Gems)
    }

    /// Whether it is one of the six personal chests.
    #[must_use]
    pub const fn is_personal_chest(self) -> bool {
        matches!(
            self,
            Self::PersonalChest1
                | Self::PersonalChest2
                | Self::PersonalChest3
                | Self::PersonalChest4
                | Self::PersonalChest5
                | Self::PersonalChest6
        )
    }

    /// Its size in [`super::Inventory::new`]: the bag 150 and the geode bag the same (ours;
    /// the geode bag is the bag's size in every player of the goldens, OBSERVED), the
    /// build bag 55, the class inventory 18 classes × 6, the currency bag 500, the discovery bag
    /// and the modules 25, each personal chest 50, the Deleted list 100, the overflow 1 (OBSERVED
    /// in the goldens), the gems 18 classes × 12 ([`super::GEM_SLOTS`]), the bar 60 (FACT, its
    /// constructor) and the Escrow [`ESCROW_SLOTS`].
    #[must_use]
    pub const fn default_size(self) -> usize {
        match self {
            Self::Adventure | Self::Geode => 150,
            Self::Build => 55,
            Self::Bar => 60,
            Self::Class => super::CLASS_COUNT * super::CLASS_SLOTS,
            Self::Currency => 500,
            Self::Discovery | Self::Modules => 25,
            Self::Gems => super::CLASS_COUNT * super::GEM_SLOTS,
            Self::PersonalChest1
            | Self::PersonalChest2
            | Self::PersonalChest3
            | Self::PersonalChest4
            | Self::PersonalChest5
            | Self::PersonalChest6 => 50,
            Self::Deleted => 100,
            Self::Overflow => 1,
            Self::Escrow => ESCROW_SLOTS,
            // A chest's: as many as its prefab or its club holds (`crate::chests`).
            Self::Service | Self::ClubService => 0,
        }
    }

    /// The container an item of the display category `category` (0x62 field 2) goes to when it
    /// is added by path: Adventure, Equipment, Items, Style and Gems to the bag; Building,
    /// Decoration and Blocks to the build bag; Currency and Crafting to the currency bag; Geode
    /// and Discovery to theirs; anything else to the bar (FACT, `FUN_1408d4bd0`).
    #[must_use]
    pub fn for_category(category: &str) -> Self {
        match category {
            "Adventure" | "Equipment" | "Items" | "Style" | "Gems" => Self::Adventure,
            "Building" | "Decoration" | "Blocks" => Self::Build,
            "Currency" | "Crafting" => Self::Currency,
            "Geode" => Self::Geode,
            "Discovery" => Self::Discovery,
            _ => Self::Bar,
        }
    }
}

/// When an item went into the Deleted list, and why (its second section; FACT, `FUN_140706860`
/// writes reason 2 for a trash).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trashed {
    /// Seconds since the Unix epoch.
    pub at: u64,
    /// The reason: 2 for a trash.
    pub reason: i64,
}

/// One container: its slots, the owner's access and, for the Deleted list, when each item came.
#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    kind: ContainerKind,
    /// A pointer a slot, each item boxed: a player's 1,646 slots are mostly empty.
    slots: Vec<Option<Box<Slot>>>,
    /// Whether its owner may put into it and take from it: field 1, which gives the owner the
    /// access mask 7 (FACT, `FUN_1405f3330`); without it requests that need access 2 fail.
    open: bool,
    /// Per slot of the Deleted list, when its item came.
    trashed: Vec<Option<Trashed>>,
    /// When its last sort ran (the client's gate of one a second, FACT, `FUN_140746080`).
    pub(super) last_sort: Option<Instant>,
}

impl Container {
    /// An empty, open container of `size` slots.
    #[must_use]
    pub fn new(kind: ContainerKind, size: usize) -> Self {
        Self {
            kind,
            slots: vec![None; size],
            open: true,
            trashed: if kind == ContainerKind::Deleted {
                vec![None; size]
            } else {
                Vec::new()
            },
            last_sort: None,
        }
    }

    /// The same container with nothing in it: its kind, size and access.
    #[must_use]
    pub fn emptied(&self) -> Self {
        let mut empty = Self::new(self.kind, self.slots.len());
        empty.open = self.open;
        empty
    }

    /// Its kind.
    #[must_use]
    pub fn kind(&self) -> ContainerKind {
        self.kind
    }

    /// Its slots in order, empty ones as `None`.
    pub fn slots(
        &self,
    ) -> impl DoubleEndedIterator<Item = Option<&Slot>> + ExactSizeIterator + Clone + '_ {
        self.slots.iter().map(Option::as_deref)
    }

    /// Its size.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether it has no slots.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// The slot `at`, `None` when it is empty or outside.
    #[must_use]
    pub fn get(&self, at: usize) -> Option<&Slot> {
        self.slots.get(at).and_then(Option::as_deref)
    }

    /// Grows it to `size` slots, the new ones empty (a bag expansion); whether it grew. A size
    /// it holds already leaves it as it is.
    pub fn extend_to(&mut self, size: usize) -> bool {
        if size <= self.slots.len() {
            return false;
        }
        self.slots.resize(size, None);
        if self.kind == ContainerKind::Deleted {
            self.trashed.resize(size, None);
        }
        true
    }

    /// Whether its owner may use it ([`Container::set_open`]).
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens or closes it to its owner (a personal chest the account has not unlocked is closed).
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// For the Deleted list, when the item at `at` came.
    #[must_use]
    pub fn trashed(&self, at: usize) -> Option<Trashed> {
        self.trashed.get(at).copied().flatten()
    }

    /// Puts `slot` at `at`, replacing what was there (a store's load, a test's setup).
    ///
    /// # Panics
    ///
    /// When `at` lies outside the container.
    pub fn put(&mut self, at: usize, slot: Option<Slot>) {
        self.slots[at] = slot.map(Box::new);
    }

    /// The item at `at`, to change its values in place.
    pub(super) fn item_mut(&mut self, at: usize) -> Option<&mut Item> {
        Some(&mut self.slots.get_mut(at)?.as_mut()?.item)
    }

    /// Puts each item's stored values in the current form ([`super::ItemData::settle`]), after a
    /// load.
    pub(crate) fn settle(&mut self, tiers: &libretrv_content::tables::GemTiers) {
        for slot in self.slots.iter_mut().flatten() {
            slot.item.data.settle(tiers);
        }
    }

    pub(crate) fn valid(&self, at: usize) -> bool {
        at < self.slots.len()
    }

    /// Whether `count` of the item may go to `at`: an empty slot, or a stack of the same item
    /// that stacks and has room within the stack limit (FACT, `FUN_140744a60`, vtable +0x100).
    pub(super) fn can_place(
        &self,
        at: usize,
        prefab: &str,
        data: &ItemData,
        stackable: bool,
        count: u32,
    ) -> Result<(), InventoryRefusal> {
        if !self.valid(at) || count < 1 {
            return Err(InventoryRefusal::InvalidSlot);
        }
        match &self.slots[at] {
            None => Ok(()),
            Some(held) if !stackable || !held.item.same_as(prefab, data) => {
                Err(InventoryRefusal::BadCount)
            }
            Some(held) if held.count.saturating_add(count) > self.kind.stack_limit() => {
                Err(InventoryRefusal::NoRoom)
            }
            Some(_) => Ok(()),
        }
    }

    /// The first stack of the same item, when it stacks, with room for `count` more (FACT,
    /// `FUN_140745600`).
    fn stack_with_room(
        &self,
        prefab: &str,
        data: &ItemData,
        stackable: bool,
        count: u32,
    ) -> Option<usize> {
        if !stackable {
            return None;
        }
        let limit = self.kind.stack_limit();
        self.slots.iter().position(|slot| {
            slot.as_ref().is_some_and(|held| {
                held.item.same_as(prefab, data) && held.count.saturating_add(count) <= limit
            })
        })
    }

    /// How [`Container::add_anywhere`] places `count` of the item: the part below a whole stack
    /// onto the first stack of the same item with room for it, and each whole stack, with that
    /// part when no stack takes it, into a slot of its own (FACT, `FUN_140744710`).
    fn plan(
        &self,
        prefab: &str,
        data: &ItemData,
        stackable: bool,
        count: u32,
    ) -> (Option<usize>, u32) {
        let limit = self.kind.stack_limit();
        let (whole, rest) = (count / limit, count % limit);
        if rest == 0 {
            return (None, whole);
        }
        match self.stack_with_room(prefab, data, stackable, rest) {
            Some(stack) => (Some(stack), whole),
            None => (None, whole + 1),
        }
    }

    /// Whether `count` of the item fits ([`Container::add_anywhere`]): no room is
    /// [`InventoryRefusal::NoRoom`] (FACT, `FUN_140744710`, `FUN_140745ce0`).
    pub(super) fn fits(
        &self,
        prefab: &str,
        data: &ItemData,
        stackable: bool,
        count: u32,
    ) -> Result<(), InventoryRefusal> {
        let (_, slots) = self.plan(prefab, data, stackable, count);
        let free = self.slots.iter().filter(|slot| slot.is_none()).count();
        if u64::from(slots) <= free as u64 {
            Ok(())
        } else {
            Err(InventoryRefusal::NoRoom)
        }
    }

    /// Adds `count` of `item` wherever it goes, which [`Container::fits`] allowed (FACT,
    /// `FUN_140744150`, vtable +0xD8): the part below a whole stack onto the first stack of the
    /// same item with room for it, which keeps its entity, then each whole stack into the first
    /// empty slot. The last stack placed in a slot of its own is `item`, the ones before it clones
    /// under ids from `ids`. Returns the slots it changed, in order.
    pub(super) fn add_anywhere(
        &mut self,
        item: Item,
        stackable: bool,
        count: u32,
        ids: &EntityIds,
    ) -> Vec<usize> {
        let limit = self.kind.stack_limit();
        let (stack, slots) = self.plan(&item.prefab, &item.data, stackable, count);
        let mut changed = Vec::new();
        let mut left = count;
        if let Some(at) = stack {
            let rest = count % limit;
            if let Some(held) = &mut self.slots[at] {
                held.count += rest;
            }
            left -= rest;
            changed.push(at);
        }
        for placed in 0..slots {
            let Some(at) = self.slots.iter().position(Option::is_none) else {
                break;
            };
            let n = left.min(limit);
            let this = if placed + 1 == slots {
                item.clone()
            } else {
                item.clone_as(ids.next())
            };
            self.slots[at] = Some(Box::new(Slot {
                item: this,
                count: n,
            }));
            left -= n;
            changed.push(at);
        }
        changed
    }

    /// Adds `count` of `item` at `at`, which [`Container::can_place`] allowed: the item itself in
    /// an empty slot, or the count onto the stack there, which keeps its entity (FACT,
    /// `FUN_1407444c0`, vtable +0xF8).
    pub(super) fn add_at(&mut self, at: usize, item: Item, count: u32) {
        match &mut self.slots[at] {
            Some(held) => held.count += count,
            empty @ None => *empty = Some(Box::new(Slot { item, count })),
        }
    }

    /// Adds `count` to the stack at `at` (a merge of a sort's).
    pub(super) fn grow(&mut self, at: usize, count: u32) {
        if let Some(Some(held)) = self.slots.get_mut(at) {
            held.count += count;
        }
    }

    /// Takes `count` from the stack at `at`, which empties the slot when nothing is left (FACT,
    /// `FUN_140745f60`, vtable +0x128). `false` for an empty slot, a count of 0 or more than the
    /// stack.
    pub(super) fn remove(&mut self, at: usize, count: u32) -> bool {
        let Some(Some(held)) = self.slots.get_mut(at) else {
            return false;
        };
        if count < 1 || count > held.count {
            return false;
        }
        held.count -= count;
        if held.count == 0 {
            self.slots[at] = None;
            if let Some(note) = self.trashed.get_mut(at) {
                *note = None;
            }
        }
        true
    }

    /// Swaps two slots, each stack keeping its entity (FACT, `FUN_1407468c0`, vtable +0x138).
    pub(super) fn swap(&mut self, a: usize, b: usize) {
        self.slots.swap(a, b);
        if !self.trashed.is_empty() {
            self.trashed.swap(a, b);
        }
    }

    /// Empties slot `at` and moves every later slot one back, each stack keeping its entity: the
    /// Escrow's compaction ([`ContainerKind::Escrow`]).
    pub(super) fn close_gap(&mut self, at: usize) {
        if at < self.slots.len() {
            self.slots.remove(at);
            self.slots.push(None);
        }
    }

    /// The slot after the last filled one, 0 for an empty container.
    pub(super) fn after_last(&self) -> usize {
        self.slots
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |at| at + 1)
    }

    /// Whether the Deleted list notes the slots `a` and `b` for the same reason (any other
    /// container notes none): part of a stack joins another only then, so that a collected copy
    /// ([`super::DECONSTRUCT_REASON`]) never joins a trashed one and leaves with it (ours).
    pub(super) fn same_reason(&self, a: usize, b: usize) -> bool {
        let reason = |at| self.trashed(at).map(|note| note.reason);
        reason(a) == reason(b)
    }

    /// Notes when the item at `at` came into the Deleted list.
    pub(super) fn note_trashed(&mut self, at: usize, note: Trashed) {
        if let Some(slot) = self.trashed.get_mut(at) {
            *slot = Some(note);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_slot_costs_a_pointer() {
        // 344 bytes a slot when slots held their items inline: 566 KB for a new player's 1,646.
        let bag = Container::new(ContainerKind::Currency, 500);
        assert_eq!(size_of_val(bag.slots.as_slice()), 500 * size_of::<usize>());
    }
}
