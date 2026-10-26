//! Gear (docs/gear-plan.md step 8; docs/research/gear-items.md sections 2.1 and 2.4): rolled
//! pieces, and equipping them as the authority does.
//!
//! A rolled piece ([`roll`]) is its equipment prefab with a rarity, a level and values for the
//! stats its roll definitions name (0x100 field 8), each also a modifier of its 0x82 field 1. The
//! official ranges live on the official server only; troved's are its own, by rarity and level
//! within the prefab's definitions (the owner's decision 4, [`RANGES`]).
//!
//! The equip requests are 0x84's (field 4 = 66; FACT, its vtable `0x141140DC0`):
//!
//! | Request | What the authority does | FACT |
//! |---|---|---|
//! | `EquipItem (global slot)` ([`crate::Registry::equip`]) | checks the item for the active class ([`check`]), moves it into the class inventory's slot of its slot type, what was there going back to the slot it came from, binds 0x84 field 0 at the slot type to it, adds its modifiers under the slot type's name and refreshes `ArmorMods` | `FUN_1407c13f0`, `FUN_1407c2400`, `FUN_1407c1910` |
//! | `UnequipItem (global slot)` ([`crate::Registry::unequip`]) | when the item is the one bound at its slot type: unbinds it, removes the slot type's modifiers and refreshes `ArmorMods`; the item stays | `FUN_1407c37f0`, `FUN_1407c3990` |
//! | `UnequipAndRemove (global slot)` ([`crate::Registry::unequip_and_remove`]) | when the bag can take it: unbinds it and moves it from the class inventory to the bag | `FUN_1407c33e0` |
//!
//! troved equips here the gear of the class inventory's six slot types; a request for any other
//! item changes nothing ([`EquipRefusal::NoPlace`]): the bar's items are chosen through the
//! collections, the build bag's blocks through `EquipItem`'s block path in troved's host, and the
//! modules, geode companions and allies wait for later steps. What a refused request changes:
//! nothing, and the client is told nothing, as it changed nothing itself (the client only asks;
//! FACT, the client branch of `FUN_1407c13f0`).

use std::collections::BTreeSet;

use trove_content::tables::{ClassGear, ItemDef, Modifier, StatRoll, item_type, slot_type};

use crate::events::{Outgoing, SessionId, WorldEvent};
use crate::inventory::{
    ContainerKind, GearData, InventoryRefusal, InventoryUpdate, ItemData, class_offset, class_slot,
    global_slot, resolve_global,
};
use crate::moves::inventory_events;
use crate::registry::Registry;
use crate::stats::Restat;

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
/// field 9, a rolled piece's own (FACT, `FUN_140768630`).
#[must_use]
pub fn effective_rarity(def: &ItemDef, data: &ItemData) -> i64 {
    if def.rarity_override != -1 {
        return def.rarity_override;
    }
    match data {
        ItemData::Gear(gear) => gear.rarity,
        _ => def.rarity,
    }
}

/// The class level an item asks for (FACT, `FUN_140760c50`): its rarity's
/// ([`rarity_level`]) and its 0x100 field 1; 0 for a block (slot type 9) or an item without 0x82.
#[must_use]
pub fn required_level(def: &ItemDef, data: &ItemData) -> i64 {
    match &def.equip {
        Some(equip) if equip.slot_type != slot_type::PLACEABLE => {
            rarity_level(effective_rarity(def, data))
                + def.gear.as_ref().map_or(0, |gear| gear.level_requirement)
        }
        _ => 0,
    }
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
    /// The item is not one troved equips here (module docs).
    #[error("troved equips no such item here")]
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
    /// A geode item, which troved does not equip (code 3).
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
/// may equip the item of `def` and `data` (FACT, `FUN_1407c1910`): a geode item (types 22 to 24)
/// is refused, troved having no geode; else its type must be one any class equips
/// ([`ANY_CLASS_TYPES`]) or, below 19, one the class lists (its weapon types); its 0x82 field 4
/// must be −1 or the class; and the level must reach [`required_level`].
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

/// troved's range of a rolled stat (module docs): its value at the rarity's tier 1, which each
/// tier (the rarity + 1) and each level (10 % a level) raise; a roll lands in the top tenth.
/// Ours; the official values are on the official server.
pub const RANGES: [(i64, f32); 15] = [
    (0, 20.0),
    (1, 20.0),
    (2, 100.0),
    (3, 2.0),
    (4, 5.0),
    (5, 1.0),
    (6, 2.0),
    (7, 2.0),
    (8, 0.5),
    (9, 0.2),
    (13, 5.0),
    (15, 1.0),
    (21, 1.0),
    (22, 1.0),
    (39, 5.0),
];

/// The tier-1 value of a stat without a range of its own ([`RANGES`]).
const DEFAULT_UNIT: f32 = 1.0;

/// A rolled piece of `def` at `rarity` and `level` (0 to 5), its values drawn from `seed`
/// (module docs): each of the prefab's roll definitions gets a value in its range's top tenth
/// and the top of the range, no boost, and a modifier that adds the value to its stat (the
/// `ModData` class's default flags, as the prefabs' own modifiers). `None` for an item that is no
/// gear (no 0x100).
#[must_use]
pub fn roll(def: &ItemDef, rarity: i64, level: i64, seed: u64) -> Option<GearData> {
    let gear = def.gear.as_ref()?;
    let mut dice = SplitMix(seed);
    // The tier times ten plus the level, a tenth taken last so whole values stay whole.
    #[allow(clippy::cast_precision_loss)]
    let scale = ((rarity.max(0) + 1) * (10 + level.clamp(0, 5))) as f32;
    let rolls: Vec<StatRoll> = gear
        .rolls
        .iter()
        .map(|definition| {
            let unit = RANGES
                .iter()
                .find(|(stat, _)| *stat == definition.stat)
                .map_or(DEFAULT_UNIT, |(_, unit)| *unit);
            let top = unit * scale / 10.0;
            let value = top * (0.9 + 0.1 * dice.unit());
            StatRoll {
                stat: definition.stat,
                boosts: 0,
                value,
                top,
            }
        })
        .collect();
    let stats = rolls
        .iter()
        .map(|roll| Modifier {
            stat: roll.stat,
            op: crate::stats::op::ADD,
            amount: roll.value,
            label: String::new(),
            flags: Modifier::DEFAULT_FLAGS,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        })
        .collect();
    Some(GearData {
        rarity,
        level: level.clamp(0, 5),
        rolls,
        stats,
        look: None,
    })
}

/// A small generator for [`roll`] (splitmix64).
struct SplitMix(u64);

impl SplitMix {
    /// The next value in `[0, 1)`.
    #[allow(clippy::cast_precision_loss)]
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// What the player's active class wears, for the equip requests: its number (its class inventory
/// block), its level, its gear table, and the slot types it unbound.
struct Wearer {
    class: i64,
    level: u32,
    gear: Option<ClassGear>,
    unbound: BTreeSet<i64>,
}

impl Registry {
    /// The slot types whose class inventory piece `session`'s player unbound
    /// ([`Registry::unequip`]); `None` when it is in no world. A class switch binds them all
    /// again.
    #[must_use]
    pub fn unbound_gear(&self, session: SessionId) -> Option<&BTreeSet<i64>> {
        self.player(session).map(|player| &player.unbound)
    }

    fn wearer(&self, session: SessionId) -> Result<Wearer, EquipRefusal> {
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
    /// into the active class's slot of its slot type, bound, its stats added. Every player present
    /// is told the change in place ([`WorldEvent::EquipmentChanged`]), the player its power rank
    /// when it changed.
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
        let update = if (kind, at) == (ContainerKind::Class, target) {
            InventoryUpdate::default()
        } else {
            let player = self.player_mut(session).ok_or(EquipRefusal::NotInWorld)?;
            player
                .inventory
                .move_across((kind, at), (ContainerKind::Class, target), count, &ids)?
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
        let player = self.player_mut(session).ok_or(EquipRefusal::NotInWorld)?;
        let update = player.inventory.return_to_bag(kind, at, &items, &ids)?;
        player.unbound.remove(&slot_type);
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        Ok(self.gear_outcome(session, update, &[slot_type]))
    }

    /// The slot type of the piece in global slot `global` when it is bound: in the active class's
    /// slot of its slot type, and not unbound.
    fn bound_at(&self, session: SessionId, global: i64) -> Result<i64, EquipRefusal> {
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

    /// The quick slots as the store keeps them, when `update` changed them.
    fn quick_slots_of(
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
    /// it changed; else [`WorldEvent::InventoryChanged`] (`moves::inventory_events`).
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
        let (stats, power_rank) = self.restat_change(
            session,
            Restat {
                class: false,
                equipment: true,
            },
        );
        let shown = update.for_others();
        let mut events = vec![Outgoing::new(
            session,
            WorldEvent::EquipmentChanged {
                player: entity,
                update,
                bindings: bindings.clone(),
                stats: stats.clone(),
            },
        )];
        events.extend(others.into_iter().map(|to| {
            Outgoing::new(
                to,
                WorldEvent::EquipmentChanged {
                    player: entity,
                    update: shown.clone(),
                    bindings: bindings.clone(),
                    stats: stats.clone(),
                },
            )
        }));
        if let Some(power_rank) = power_rank {
            events.push(Outgoing::new(
                session,
                WorldEvent::PowerRankChanged {
                    player: entity,
                    power_rank,
                },
            ));
        }
        events
    }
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

#[cfg(test)]
mod tests;
