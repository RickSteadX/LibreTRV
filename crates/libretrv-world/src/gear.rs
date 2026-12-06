//! Gear (docs/research/gear-items.md sections 2.1 and 2.4): rolled pieces, and equipping them as
//! the authority does.
//!
//! A made piece ([`make`], module `rolls`) is its equipment prefab with a rarity, a level, a look
//! and rolled stats (0x100 field 8), each also a modifier of its 0x82 field 1, by the rules the
//! official pieces showed; its values are the captures' where data/gear_values.yaml holds a row
//! (module `values`: Common to Shadow 2, Radiant and up), else trvd's own (tuning.yaml's
//! `gear.ranges`).
//!
//! The equip requests are 0x84's (field 4 = 66; FACT, its vtable `0x141140DC0`), each by global
//! slot (FACT the functions named):
//! - `EquipItem` ([`crate::Registry::equip`], [`check`]; `FUN_1407c13f0`, `FUN_1407c2400`,
//!   `FUN_1407c1910`) moves the item into its slot type's slot, binds 0x84 field 0 there, adds its
//!   modifiers under the slot type's name and refreshes `ArmorMods`;
//! - `UnequipItem` ([`crate::Registry::unequip`]; `FUN_1407c37f0`, `FUN_1407c3990`) unbinds the
//!   bound item and removes its modifiers, the item staying;
//! - `UnequipAndRemove` ([`crate::Registry::unequip_and_remove`]; `FUN_1407c33e0`) also moves it to
//!   the bag when the bag can take it.
//!
//! Only the class inventory's six slot types equip here ([`EquipRefusal::NoPlace`]); a refused
//! request changes and tells nothing (FACT, the client branch of `FUN_1407c13f0`).

use std::collections::BTreeSet;

use libretrv_content::tables::{ClassGear, ItemDef, item_type, slot_type};

use crate::class::ClassId;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::inventory::{
    ContainerKind, Inventory, InventoryRefusal, InventoryUpdate, ItemData, Slot, class_offset,
    class_slot, global_slot, resolve_global,
};
use crate::moves::inventory_events;
use crate::registry::Registry;
use crate::stats::{Restat, StatChange, rank_event};

/// The item types every class may equip (FACT, the list at `0x14110F360`: none, Face, Hat, the
/// four rings, PVPBanner, GeodeCompanion, Reliquary, Food).
pub const ANY_CLASS_TYPES: [i64; 11] = [
    -1,
    item_type::FACE,
    item_type::HAT,
    item_type::RING_MAX_HEALTH,
    16,
    17,
    18,
    item_type::PVP_BANNER,
    item_type::GEODE_COMPANION,
    item_type::RELIQUARY,
    item_type::FOOD,
];

/// A class's own item types count below this one (FACT, `FUN_140646110`).
const CLASS_TYPES_BELOW: i64 = 19;

/// The class level a rarity asks for (FACT, `FUN_1407eedb0`): 0 for Common and Uncommon, 4 Rare,
/// 6 Epic, 8 Legendary, 10 Relic to Stellar5, 20 Crystal, 30 Mystic, 1 for a value outside them.
#[must_use]
pub fn rarity_level(rarity: i64) -> i64 {
    match rarity {
        0 | 1 => 0,
        2 => 4,
        3 => 6,
        4 => 8,
        5..=21 => 10,
        22..=26 => 20,
        27..=31 => 30,
        _ => 1,
    }
}

/// The rarity that counts for an item: its prefab's 0x62 field 17 when that is not −1, else its
/// field 9, the item's own when it has one (FACT, `FUN_140768630`; [`ItemData::rarity`]).
#[must_use]
pub fn effective_rarity(def: &ItemDef, data: &ItemData) -> i64 {
    if def.rarity_override != -1 {
        return def.rarity_override;
    }
    data.rarity().unwrap_or(def.rarity)
}

/// The class level an item asks for (FACT, `FUN_140760c50`): its rarity's
/// ([`rarity_level`]) and its 0x100 field 1, a rolled piece's own when it has one; 0 for a block
/// (slot type 9) or an item without 0x82.
#[must_use]
pub fn required_level(def: &ItemDef, data: &ItemData) -> i64 {
    let own = match data {
        ItemData::Gear(gear) => gear.level_requirement,
        _ => None,
    };
    match &def.equip {
        Some(equip) if equip.slot_type != slot_type::PLACEABLE => {
            rarity_level(effective_rarity(def, data)) + level_offset(def, own)
        }
        _ => 0,
    }
}

/// An item's 0x100 field 1, `own` when it has one, else its prefab's.
#[must_use]
pub(crate) fn level_offset(def: &ItemDef, own: Option<i64>) -> i64 {
    own.unwrap_or_else(|| def.gear.as_ref().map_or(0, |gear| gear.level_requirement))
}

/// The tag trvd adds to a rolled piece of Uncommon or better, 0xD4 field 1's `Gear <slot>` by its
/// item type, which earns a mold at the Loot Collector from 3 stars: each a rule's tag (FACT,
/// `deconstruct_equipment`); OBSERVED on 10 of 10 Uncommon and Legendary loot pieces, none in the
/// install's prefabs (so the server added it). Common pieces get none (ours: the Common captures
/// had no 0xD4).
#[must_use]
pub fn server_tag(def: &ItemDef, data: &ItemData) -> Option<&'static str> {
    let ItemData::Gear(gear) = data else {
        return None;
    };
    if gear.rarity < libretrv_content::tables::item_rarity::UNCOMMON {
        return None;
    }
    Some(match def.item_type {
        item_type::HAT => "Gear Hat",
        item_type::FACE => "Gear Face",
        item_type::WEAPON_MELEE => "Gear Weapon Melee",
        item_type::WEAPON_PISTOL => "Gear Weapon Pistol",
        item_type::WEAPON_BOW => "Gear Weapon Bow",
        item_type::WEAPON_STAFF => "Gear Weapon Staff",
        item_type::WEAPON_SPEAR => "Gear Weapon Spear",
        item_type::WEAPON_FIST => "Gear Weapon Fist",
        _ => return None,
    })
}

/// Why an equip request changed nothing (module docs). The equip check's own reasons carry the
/// codes it gives them (FACT, `FUN_1407c1910`, [`EquipRefusal::code`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EquipRefusal {
    /// The player is in no world.
    #[error("the player is in no world")]
    NotInWorld,
    /// The slot holds nothing.
    #[error("that slot holds nothing")]
    NoItem,
    /// The item is not one trvd equips here (module docs).
    #[error("trvd equips no such item here")]
    NoPlace,
    /// The active class may not equip the item's type (code 0).
    #[error("the class may not equip that type")]
    WrongType,
    /// The item is bound to another class (code 0).
    #[error("the item is bound to another class")]
    WrongClass,
    /// The active class's level is below the item's requirement (code 1).
    #[error("the class needs level {needs}")]
    Level {
        /// The level the item asks for.
        needs: i64,
    },
    /// A geode item, which trvd does not equip (code 3).
    #[error("geode items are not equipped")]
    Geode,
    /// The item is not the one bound at its slot type.
    #[error("the item is not equipped")]
    NotBound,
    /// The inventory refused the move.
    #[error("refused: {0}")]
    Inventory(#[from] InventoryRefusal),
}

impl EquipRefusal {
    /// The equip check's code (FACT, `FUN_1407c1910`): 0 for a type or class the class may not
    /// equip, 1 for the level, 3 for a geode item; `None` for the others.
    #[must_use]
    pub fn code(self) -> Option<u32> {
        match self {
            Self::WrongType | Self::WrongClass => Some(0),
            Self::Level { .. } => Some(1),
            Self::Geode => Some(3),
            _ => None,
        }
    }
}

/// Whether the active class, numbered `class` on the wire, at `level`, with the gear table `gear`,
/// may equip the item of `def` and `data` (FACT, `FUN_1407c1910`; [`ANY_CLASS_TYPES`],
/// [`required_level`]); geode items never.
///
/// # Errors
///
/// The first [`EquipRefusal`] that applies.
pub fn check(
    def: &ItemDef,
    data: &ItemData,
    gear: Option<&ClassGear>,
    class: i64,
    level: u32,
) -> Result<(), EquipRefusal> {
    let equip = def.equip.as_ref().ok_or(EquipRefusal::NoPlace)?;
    if (22..=24).contains(&def.item_type) {
        return Err(EquipRefusal::Geode);
    }
    let listed = def.item_type < CLASS_TYPES_BELOW
        && gear.is_some_and(|gear| gear.item_types.contains(&def.item_type));
    if !ANY_CLASS_TYPES.contains(&def.item_type) && !listed {
        return Err(EquipRefusal::WrongType);
    }
    if equip.class != -1 && equip.class != class {
        return Err(EquipRefusal::WrongClass);
    }
    let needs = required_level(def, data);
    if i64::from(level) < needs {
        return Err(EquipRefusal::Level { needs });
    }
    Ok(())
}

/// What the player's active class wears, for the equip requests and a vault piece: its
/// number (its class inventory block), its level, its gear table, and the slot types it unbound.
pub(crate) struct Wearer {
    pub(crate) class: i64,
    level: u32,
    pub(crate) gear: Option<ClassGear>,
    unbound: BTreeSet<i64>,
}

#[cfg(test)]
impl Wearer {
    /// A level-30 class that may wear `item_types` besides any class's.
    pub(crate) fn of_types(item_types: &[i64]) -> Self {
        let gear = ClassGear {
            item_types: item_types.to_vec(),
            ..ClassGear::default()
        };
        Self {
            class: 0,
            level: 30,
            gear: Some(gear),
            unbound: BTreeSet::new(),
        }
    }
}

impl Registry {
    /// The slot types whose class inventory piece `session`'s player unbound
    /// ([`Registry::unequip`]); `None` when it is in no world. A class switch binds them all
    /// again but those the class may not wear ([`check`]).
    #[must_use]
    pub fn unbound_gear(&self, session: SessionId) -> Option<&BTreeSet<i64>> {
        self.player(session).map(|player| &player.unbound)
    }

    pub(crate) fn wearer(&self, session: SessionId) -> Result<Wearer, EquipRefusal> {
        let player = self.player(session).ok_or(EquipRefusal::NotInWorld)?;
        let content = self.content();
        let gear = content
            .classes
            .get(player.class)
            .and_then(|entry| content.class_gear.get(&entry.key))
            .cloned();
        Ok(Wearer {
            class: i64::try_from(self.class_block(player.class)).unwrap_or(-1),
            level: player
                .progress
                .get(&player.class)
                .copied()
                .unwrap_or_default()
                .level,
            gear,
            unbound: player.unbound.clone(),
        })
    }

    /// `EquipItem` of the item in global inventory slot `global` (module docs): checked, moved
    /// into the active class's slot of its slot type, bound, its stats added.
    ///
    /// # Errors
    ///
    /// The [`EquipRefusal`] why nothing changed.
    pub fn equip(
        &mut self,
        session: SessionId,
        global: i64,
    ) -> Result<Vec<Outgoing>, EquipRefusal> {
        let wearer = self.wearer(session)?;
        let (kind, at) = resolve_global(global).ok_or(EquipRefusal::NoItem)?;
        let held = self
            .inventory(session)
            .and_then(|inventory| inventory.container(kind)?.get(at))
            .cloned()
            .ok_or(EquipRefusal::NoItem)?;
        let def = self
            .content()
            .items
            .get(&held.item.prefab)
            .cloned()
            .ok_or(EquipRefusal::NoPlace)?;
        let slot_type = def.equip.as_ref().map_or(-1, |equip| equip.slot_type);
        class_offset(slot_type).ok_or(EquipRefusal::NoPlace)?;
        check(
            &def,
            &held.item.data,
            wearer.gear.as_ref(),
            wearer.class,
            wearer.level,
        )?;
        let block = usize::try_from(wearer.class).map_err(|_| EquipRefusal::NoPlace)?;
        let target = class_slot(block, slot_type).ok_or(EquipRefusal::NoPlace)?;
        let count = if def.stackable { 1 } else { held.count };
        let ids = self.entity_ids().clone();
        let account = self
            .player(session)
            .ok_or(EquipRefusal::NotInWorld)?
            .account;
        let wall = self.wall_ms(std::time::Instant::now());
        let update = if (kind, at) == (ContainerKind::Class, target) {
            InventoryUpdate::default()
        } else {
            let player = self.player_mut(session).ok_or(EquipRefusal::NotInWorld)?;
            // An equipped food's clock follows it in and the swapped piece's out (`decay`).
            let inventory = &mut player.inventory;
            if kind != ContainerKind::Class {
                inventory.follow_equipped((ContainerKind::Class, target), wall, false);
                inventory.follow_equipped((kind, at), wall, true);
            }
            inventory.move_across((kind, at), (ContainerKind::Class, target), count, &ids)?
        };
        if let Some(player) = self.player_mut(session) {
            player.unbound.remove(&slot_type);
        }
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        Ok(self.gear_outcome(session, update, &[slot_type]))
    }

    /// `UnequipItem` of the item in global inventory slot `global` (module docs): when it is the
    /// piece bound at its slot type, unbound, its stats removed; it stays where it is.
    ///
    /// # Errors
    ///
    /// [`EquipRefusal::NotBound`] for an item not bound, and the others of
    /// [`Registry::equip`]'s that apply.
    pub fn unequip(
        &mut self,
        session: SessionId,
        global: i64,
    ) -> Result<Vec<Outgoing>, EquipRefusal> {
        let slot_type = self.bound_at(session, global)?;
        if let Some(player) = self.player_mut(session) {
            player.unbound.insert(slot_type);
        }
        Ok(self.gear_outcome(session, InventoryUpdate::default(), &[slot_type]))
    }

    /// `UnequipAndRemove` of the item in global inventory slot `global` (module docs): when the
    /// bag can take it, the piece of the active class's slot is unbound and goes to the bag.
    ///
    /// # Errors
    ///
    /// [`EquipRefusal::NoPlace`] for an item outside the active class's slots,
    /// [`EquipRefusal::Inventory`] with [`InventoryRefusal::NoRoom`] when the bag is full, and the
    /// others of [`Registry::equip`]'s that apply.
    pub fn unequip_and_remove(
        &mut self,
        session: SessionId,
        global: i64,
    ) -> Result<Vec<Outgoing>, EquipRefusal> {
        let wearer = self.wearer(session)?;
        let (kind, at) = resolve_global(global).ok_or(EquipRefusal::NoItem)?;
        let held = self
            .inventory(session)
            .and_then(|inventory| inventory.container(kind)?.get(at))
            .cloned()
            .ok_or(EquipRefusal::NoItem)?;
        let slot_type = self
            .content()
            .items
            .get(&held.item.prefab)
            .and_then(|def| def.equip.as_ref())
            .map_or(-1, |equip| equip.slot_type);
        let block = usize::try_from(wearer.class).map_err(|_| EquipRefusal::NoPlace)?;
        if kind != ContainerKind::Class || class_slot(block, slot_type) != Some(at) {
            return Err(EquipRefusal::NoPlace);
        }
        let items = self.content().items.clone();
        let ids = self.entity_ids().clone();
        let account = self
            .player(session)
            .ok_or(EquipRefusal::NotInWorld)?
            .account;
        let wall = self.wall_ms(std::time::Instant::now());
        let player = self.player_mut(session).ok_or(EquipRefusal::NotInWorld)?;
        player.inventory.follow_equipped((kind, at), wall, false);
        let update = player.inventory.return_to_bag(kind, at, &items, &ids)?;
        player.unbound.remove(&slot_type);
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        Ok(self.gear_outcome(session, update, &[slot_type]))
    }

    /// The slot type of the piece in global slot `global` when it is bound: in the active class's
    /// slot of its slot type, and not unbound.
    pub(crate) fn bound_at(&self, session: SessionId, global: i64) -> Result<i64, EquipRefusal> {
        let wearer = self.wearer(session)?;
        let (kind, at) = resolve_global(global).ok_or(EquipRefusal::NoItem)?;
        let held = self
            .inventory(session)
            .and_then(|inventory| inventory.container(kind)?.get(at))
            .ok_or(EquipRefusal::NoItem)?;
        let slot_type = self
            .content()
            .items
            .get(&held.item.prefab)
            .and_then(|def| def.equip.as_ref())
            .map_or(-1, |equip| equip.slot_type);
        let block = usize::try_from(wearer.class).map_err(|_| EquipRefusal::NotBound)?;
        let bound = kind == ContainerKind::Class
            && class_slot(block, slot_type) == Some(at)
            && !wearer.unbound.contains(&slot_type);
        if bound {
            Ok(slot_type)
        } else {
            Err(EquipRefusal::NotBound)
        }
    }

    /// What `session`'s player's active class wears at `slot_type`: the piece in its class
    /// inventory slot, bound; `None` for a player in no world.
    #[must_use]
    pub fn worn(&self, session: SessionId, slot_type: i64) -> Option<&Slot> {
        let player = self.player(session)?;
        let at = class_slot(self.class_block(player.class), slot_type)?;
        let held = player.inventory.container(ContainerKind::Class)?.get(at)?;
        (!player.unbound.contains(&slot_type)).then_some(held)
    }

    /// The slot types of `class`'s gear in `inventory` whose piece the class may not wear at
    /// `level` ([`check`]). The authority unbinds a worn piece that fails the check after an
    /// upgrade (FACT, `FUN_14078a8c0` → `FUN_1407c0fe0`), so a join and a class switch leave these
    /// unbound too.
    pub(crate) fn unwearable(
        &self,
        class: ClassId,
        level: u32,
        inventory: &Inventory,
    ) -> BTreeSet<i64> {
        let content = self.content();
        let gear = content
            .classes
            .get(class)
            .and_then(|entry| content.class_gear.get(&entry.key));
        let block = self.class_block(class);
        let number = i64::try_from(block).unwrap_or(-1);
        let container = inventory.container(ContainerKind::Class);
        let refused = |slot_type: &i64| {
            let held = class_slot(block, *slot_type).and_then(|at| container?.get(at));
            held.is_some_and(|held| {
                let def = content.items.get(&held.item.prefab);
                def.is_some_and(|def| check(def, &held.item.data, gear, number, level).is_err())
            })
        };
        GEAR_TYPES.into_iter().filter(refused).collect()
    }

    /// [`Registry::unwearable`] of `session`'s player's active class at its level; none for a
    /// player in no world.
    pub(crate) fn unwearable_of(&self, session: SessionId) -> BTreeSet<i64> {
        let Some(player) = self.player(session) else {
            return BTreeSet::new();
        };
        let progress = player.progress.get(&player.class).copied();
        let level = progress.unwrap_or_default().level;
        self.unwearable(player.class, level, &player.inventory)
    }

    /// When the piece bound at `slot_type` is one the active class may no longer wear
    /// ([`Registry::unwearable`]), as after an upgrade: unbound as by `UnequipItem`; whether it
    /// was.
    pub(crate) fn unbind_unwearable(&mut self, session: SessionId, slot_type: i64) -> bool {
        if !self.unwearable_of(session).contains(&slot_type) {
            return false;
        }
        let Some(player) = self.player_mut(session) else {
            return false;
        };
        player.unbound.insert(slot_type);
        true
    }

    /// The quick slots as the store keeps them, when `update` changed them.
    pub(crate) fn quick_slots_of(
        &self,
        session: SessionId,
        update: &InventoryUpdate,
    ) -> Option<serde_json::Value> {
        if update.quick_slots.is_empty() {
            return None;
        }
        self.inventory(session)
            .map(crate::inventory::Inventory::quick_slots_json)
    }

    /// What a change of `session`'s player's inventory, `update`, tells the players present: when
    /// it touched the active class's gear slots, or `rebound` names slot types whose binding
    /// changed, one [`WorldEvent::EquipmentChanged`] each, with the bindings of those slot types
    /// and the stats the gear now gives ([`Registry::restat`]), then the player's power rank when
    /// it changed; when it touched the gems, what a gem's removal tells
    /// (`Registry::gem_outcome`); else [`WorldEvent::InventoryChanged`]
    /// (`moves::inventory_events`).
    pub(crate) fn gear_outcome(
        &mut self,
        session: SessionId,
        update: InventoryUpdate,
        rebound: &[i64],
    ) -> Vec<Outgoing> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_state(session) else {
            return Vec::new();
        };
        let entity = player.entity;
        let others: Vec<SessionId> = instance.sessions().filter(|&to| to != session).collect();
        let block = self.class_block(player.class);
        let mut types: BTreeSet<i64> = rebound.iter().copied().collect();
        for change in &update.changes {
            if change.container != ContainerKind::Class {
                continue;
            }
            for (at, _) in &change.slots {
                if let Some(t) = GEAR_TYPES
                    .into_iter()
                    .find(|&t| class_slot(block, t) == Some(*at))
                {
                    types.insert(t);
                }
            }
        }
        if types.is_empty() {
            // A gem that left its slot (a trash) takes its stats with it, as a removal does.
            let gems =
                (update.changes.iter()).any(|change| change.container == ContainerKind::Gems);
            if gems {
                return self.gem_outcome(session, update, false);
            }
            return inventory_events(session, entity, update, others);
        }
        let bindings: Vec<(i64, i64)> = types
            .iter()
            .map(|&t| {
                let at = class_slot(block, t);
                let held =
                    at.and_then(|at| player.inventory.container(ContainerKind::Class)?.get(at));
                let bound = held.is_some() && !player.unbound.contains(&t);
                let global = at
                    .filter(|_| bound)
                    .and_then(|at| global_slot(ContainerKind::Class, at))
                    .unwrap_or(-1);
                (t, global)
            })
            .collect();
        let (stats, power_rank, gains) = self.restat_change(
            session,
            Restat {
                class: false,
                equipment: true,
            },
        );
        let mut update = update;
        update.merge(gains);
        equipment_events(session, entity, update, bindings, stats, others, power_rank)
    }
}

/// What the players present are told of `update`, a change of `owner`'s equipment, whose player
/// entity is `entity`: [`WorldEvent::EquipmentChanged`] with every slot to the owner and with the
/// slots they are shown ([`InventoryUpdate::for_others`]) to each of `others`, each with
/// `bindings` and `stats`, then the owner its `power_rank` when it changed
/// ([`crate::stats::rank_event`]).
pub(crate) fn equipment_events(
    owner: SessionId,
    entity: EntityId,
    update: InventoryUpdate,
    bindings: Vec<(i64, i64)>,
    stats: StatChange,
    others: Vec<SessionId>,
    power_rank: Option<i64>,
) -> Vec<Outgoing> {
    let shown = update.for_others();
    let told = |update| WorldEvent::EquipmentChanged {
        player: entity,
        update,
        bindings: bindings.clone(),
        stats: stats.clone(),
    };
    let mut events = vec![Outgoing::new(owner, told(update))];
    events.extend(Outgoing::each(others, &told(shown)));
    events.extend(rank_event(owner, entity, power_rank));
    events
}

/// The slot types of the class inventory's six slots (FACT, `FUN_1406492a0`): hat, face, ring,
/// weapon, banner and food.
pub const GEAR_TYPES: [i64; 6] = [
    slot_type::HAT,
    slot_type::FACE,
    slot_type::RING,
    slot_type::WEAPON,
    slot_type::PVP_BANNER,
    slot_type::EDIBLE,
];

pub mod restat;
mod rolls;
pub mod values;

pub(crate) use rolls::{Dice, SECONDARIES_MAX, draw, generated_ring_path, generated_rings};
pub use rolls::{
    GearKind, GivenStat, LEVEL_MAX, PieceRefusal, PieceSpec, RARITY_MAX, STAT_NAMES, StatKind,
    amount, generated_ring, is_loot, loot_pieces, make, primary, range, roll, secondary_groups,
    stat_kind, top_of,
};
pub use values::GearValues;

#[cfg(test)]
mod tests;
