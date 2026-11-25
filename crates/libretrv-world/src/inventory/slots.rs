//! Slot numbers across containers: global slots, the class inventory's and the gem inventory's
//! layouts, and the quick slots.

use super::container::ContainerKind;

/// The classes, numbered as the client numbers them (FACT: a class number is below 18,
/// `FUN_1406469c0`).
pub const CLASS_COUNT: usize = 18;

/// The class inventory's slots per class (FACT, `FUN_1406492a0`).
pub const CLASS_SLOTS: usize = 6;

/// The gem inventory's slots per class: four groups of three in 103-457 (FACT, the install's
/// `prefabs/gems/meta/gem_gemuserinfo`, `libretrv_content::tables::GemSlots`).
pub const GEM_SLOTS: usize = 12;

/// The global slot of local slot `at` of `kind`: the container's first global slot plus `at`
/// (FACT, `FUN_1408d3cc0`); `None` for a container without global slots or a slot past its range.
#[must_use]
pub fn global_slot(kind: ContainerKind, at: usize) -> Option<i64> {
    let (first, end) = kind.global_range()?;
    let global = first.checked_add(i64::try_from(at).ok()?)?;
    (global < end).then_some(global)
}

/// The container and local slot of a global slot (FACT, `FUN_1408d5060`).
#[must_use]
pub fn resolve_global(global: i64) -> Option<(ContainerKind, usize)> {
    ContainerKind::ALL.into_iter().find_map(|kind| {
        let (first, end) = kind.global_range()?;
        if (first..end).contains(&global) {
            Some((kind, usize::try_from(global - first).ok()?))
        } else {
            None
        }
    })
}

/// The class inventory's offset of an equipment slot type (0x82 field 0): Hat 0, Face 1, Ring 2,
/// Weapon 3, PVPBanner 4, Edible 5 (FACT, `FUN_1406492a0`); `None` for the others, which have no
/// place there.
#[must_use]
pub fn class_offset(slot_type: i64) -> Option<usize> {
    use libretrv_content::tables::slot_type;
    match slot_type {
        slot_type::HAT => Some(0),
        slot_type::FACE => Some(1),
        slot_type::RING => Some(2),
        slot_type::WEAPON => Some(3),
        slot_type::PVP_BANNER => Some(4),
        slot_type::EDIBLE => Some(5),
        _ => None,
    }
}

/// The class inventory slot of the class number `class`'s gear of `slot_type`: `class × 6 +`
/// [`class_offset`] (FACT, `FUN_1406491f0`, `FUN_1406492a0`). The class number is the client's
/// (trvd: its wire number), not a [`crate::ClassId`].
#[must_use]
pub fn class_slot(class: usize, slot_type: i64) -> Option<usize> {
    if class >= CLASS_COUNT {
        return None;
    }
    class_offset(slot_type).map(|offset| class * CLASS_SLOTS + offset)
}

/// The gem inventory's local slot of gem slot `index` of the class number `class`: this model
/// keeps the classes' twelve slots one after the other.
#[must_use]
pub fn gem_slot(class: usize, index: usize) -> Option<usize> {
    (class < CLASS_COUNT && index < GEM_SLOTS).then_some(class * GEM_SLOTS + index)
}

/// The id the client gives gem slot `index` of the class number `class`: `class × 0x10000 +
/// index` (FACT, `FUN_140693a30`).
#[must_use]
pub fn gem_slot_id(class: usize, index: usize) -> Option<i64> {
    let class = i64::try_from(class).ok()?;
    let index = i64::try_from(index).ok()?;
    Some(class * 0x10000 + index)
}

/// A quick slot mode, the client's hotbar modes (FACT, component 0x5E, table `0x14132B748`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum QuickSlotMode {
    /// Mode 0, field 2.
    Adventure,
    /// Mode 1, field 3.
    Build,
    /// Mode 2, field 5.
    Pvp,
    /// Mode 3, field 7.
    Discovery,
}

impl QuickSlotMode {
    /// Every mode, in number order.
    pub const ALL: [Self; 4] = [Self::Adventure, Self::Build, Self::Pvp, Self::Discovery];

    /// The mode of the client's number.
    #[must_use]
    pub fn from_number(number: i64) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| i64::from(mode.number()) == number)
    }

    /// The client's number.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::Adventure => 0,
            Self::Build => 1,
            Self::Pvp => 2,
            Self::Discovery => 3,
        }
    }

    /// How many quick slots the mode has: 2, 8, 0 and 3 (FACT, the constructor `FUN_140788060`
    /// and the check `FUN_140788f10`).
    #[must_use]
    pub const fn slot_count(self) -> usize {
        match self {
            Self::Adventure => 2,
            Self::Build => 8,
            Self::Pvp => 0,
            Self::Discovery => 3,
        }
    }
}

/// Each mode's quick slots: the global slot each names, −1 for none (FACT, every slot −1 at
/// first, `FUN_140788060`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickSlots {
    modes: [Vec<i64>; 4],
}

impl Default for QuickSlots {
    fn default() -> Self {
        Self {
            modes: QuickSlotMode::ALL.map(|mode| vec![-1; mode.slot_count()]),
        }
    }
}

impl QuickSlots {
    /// The global slots of `mode`, in index order.
    #[must_use]
    pub fn of(&self, mode: QuickSlotMode) -> &[i64] {
        &self.modes[usize::from(mode.number())]
    }

    pub(super) fn of_mut(&mut self, mode: QuickSlotMode) -> &mut [i64] {
        &mut self.modes[usize::from(mode.number())]
    }

    /// Sets `mode`'s slot `index` to the global slot `global` (a store's load, a test's setup);
    /// `false` when the mode has no such index.
    pub fn set(&mut self, mode: QuickSlotMode, index: usize, global: i64) -> bool {
        match self.of_mut(mode).get_mut(index) {
            Some(slot) => {
                *slot = global;
                true
            }
            None => false,
        }
    }
}

/// A quick slot that changed: its mode, its index and the global slot it names now, −1 for none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickSlotChange {
    /// The mode.
    pub mode: QuickSlotMode,
    /// The index.
    pub index: usize,
    /// The global slot it names now.
    pub global: i64,
}
