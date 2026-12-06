//! Socketing gems (docs/research/gear-items.md sections 5.1 to 5.4).
//!
//! The gem inventory holds each class's twelve gem slots ([`crate::inventory::gem_slot`]); the
//! slots' definitions are `prefabs/gems/meta/gem_gemuserinfo`'s
//! (`libretrv_content::tables::GemSlots`).
//! The gem window asks with two events on the gems component 0x2D6 (FACT, `FUN_140691dc0`,
//! `FUN_140692aa0`): `Equip`, checked as the client does ([`check`], `FUN_140691180`), moved
//! (`FUN_14074b710`) and the gem stats recomputed (`FUN_140690ef0`, with each gem's Gem Gain,
//! [`gem_gain`]) ([`crate::Registry::socket_gem`]); and `Unequip`, which with `keep` moves the gem to the bag and
//! without it destroys it (FACT, `FUN_140692aa0`), charging nothing
//! ([`crate::Registry::unsocket_gem`]). The gem stats are [`crate::stats::Source::Gems`]
//! ([`gem_power_rank`]); their augments' swaps are [`crate::Registry::swaps`] and
//! [`crate::Registry::class_gems`], the slot swaps [`crate::Registry::slot_swaps`].

use libretrv_content::tables::{
    EffectDetail, Gem, GemSlot, GemTier, Modifier, Polymorph, PowerRankTable, Swap,
};

use crate::WorldContent;
use crate::events::{EntityId, Outgoing, SessionId};
use crate::gear::equipment_events;
use crate::inventory::{
    ContainerKind, GEM_SLOTS, GemData, Inventory, InventoryRefusal, InventoryUpdate, Item,
    ItemData, gem_slot,
};
use crate::moves::inventory_events;
use crate::registry::Registry;
use crate::stats::{Restat, StatSheet};

/// A gem's class (0x2D2 f2) when any class sockets it (FACT, `FUN_140691180`).
const ALL_CLASSES: i64 = -1;

/// A slot swap a player holds ([`Registry::slot_swaps`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldSwap {
    /// The effect.
    pub effect: EntityId,
    /// Its f9: the slot type of the picker it swaps.
    pub picker: i64,
    /// Its f8: the slot type that picker plays while it swaps.
    pub plays: i64,
    /// Its f2: a begin of what it plays gives the picker back.
    pub ends_at_begin: bool,
    /// Whether a begin of what it plays gave the picker back (its f2), so it swaps no more.
    pub given_back: bool,
}

/// Why a gem was not socketed or removed. The client's own codes, which its window shows
/// (FACT, `FUN_140691180`, `FUN_140312120`), come first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SocketRefusal {
    /// 1, `$GemDialog_WrongClass`: the gem is bound to another class.
    #[error("the gem is bound to another class")]
    WrongClass,
    /// 2, `$GemDialog_WrongColor`: the slot's colour is not among the gem's.
    #[error("the slot takes another colour")]
    WrongColour,
    /// 3, `$GemDialog_SlotLocked`: the active class's level is below the slot's.
    #[error("the slot is locked")]
    SlotLocked,
    /// 4, `$GemDialog_DuplicatePower`: another socketed gem gives the gem's ability augment.
    #[error("another gem gives the same power")]
    DuplicatePower,
    /// 5, `$GemDialog_RequiresEmpoweredSlot`: the gem's tier is above the slot's range.
    #[error("the gem needs an empowered slot")]
    NeedsEmpoweredSlot,
    /// 6, `$GemDialog_RequiresNormalSlot`: the gem's tier is below the slot's range.
    #[error("the gem needs a normal slot")]
    NeedsNormalSlot,
    /// No gem slot of that index.
    #[error("no such gem slot")]
    NoSlot,
    /// No gem where the request names one, or not the entity it names.
    #[error("no such gem there")]
    NoGem,
    /// The player is in no world.
    #[error("the player is in no world")]
    NotInWorld,
    /// The inventory refused the move.
    #[error("the inventory refused: {0}")]
    Inventory(#[from] InventoryRefusal),
}

/// The client's check of a gem `gem` of tier `tier` for gem slot `slot` (FACT, `FUN_140691180`,
/// `FUN_140692580`, `FUN_1406923f0`, `FUN_140692490`), in its order: the slot locked below the
/// active class's level `level` (a slot with field 3 also needs a condition, UNKNOWN, taken as
/// met: no 103-457 slot sets it, the install), a gem bound to a class other than `class`, a colour
/// the gem lacks, a power (ability augment) the player already has from `held` (the augments of
/// the gems socketed in the active class's slots) unless the gem in the slot, `replaced`, gives
/// every one of the gem's, then the tier below or above the slot's range.
///
/// # Errors
///
/// The [`SocketRefusal`] the client would show.
pub fn check(
    slot: &GemSlot,
    gem: &Gem,
    tier: i64,
    class: i64,
    level: i64,
    held: &[&str],
    replaced: &[String],
) -> Result<(), SocketRefusal> {
    if level < slot.unlock_level {
        return Err(SocketRefusal::SlotLocked);
    }
    if gem.class != ALL_CLASSES && gem.class != class {
        return Err(SocketRefusal::WrongClass);
    }
    if slot.colour != -1 && !gem.colours.contains(&slot.colour) {
        return Err(SocketRefusal::WrongColour);
    }
    let duplicate = gem
        .augments
        .iter()
        .any(|augment| held.contains(&augment.as_str()));
    let same = !replaced.is_empty() && gem.augments.iter().all(|a| replaced.contains(a));
    if duplicate && !same {
        return Err(SocketRefusal::DuplicatePower);
    }
    if tier < slot.min_tier {
        return Err(SocketRefusal::NeedsNormalSlot);
    }
    if tier > slot.max_tier {
        return Err(SocketRefusal::NeedsEmpoweredSlot);
    }
    Ok(())
}

/// A gem's power rank (FACT, `FUN_140682b00` through `FUN_140682bd0`, with `FUN_1407ddde0`, in
/// the client's arithmetic): with `PR[n]` the power rank of the tier record's field 4, field `n`
/// ([`GemTier::power_rank_keys`]: 0 `Stat`, 1 `StatUpgradeMin`, 2 `StatUpgradeMax`, 3
/// `StatUpgradeFixed`, 4 the tier's own key), `PR[4]`, plus per stat roll (0x2D2 field 5's
/// entries, one per modifier) `PR[0]` and per float of its list, a fraction or −1 for a level
/// step ([`crate::inventory::GemRoll::ups`]), `PR[1] + (PR[2] − PR[1]) × the float` (a negative
/// float `PR[3]` instead), the running sum truncated after each roll; the whole times `gain` + 1,
/// truncated (`FUN_140682bd0`: 0x2D2 field 10, the gem's Gem Gain, [`gem_gain`]). `rolls`
/// holds each roll's list. OBSERVED on the rig (gdb at `FUN_1407ddde0`): the record's keys sit
/// at +0x68, +0x98, +0xC8, +0xF8 and +0x128 as fields 4, 0, 1, 2 and 3, and a tier-3 gem of three
/// rolls and one float of 1.0 counted 21, `PR[1] + (PR[2] − PR[1])`, as the gem window showed.
#[must_use]
pub fn gem_power_rank(tier: &GemTier, ranks: &PowerRankTable, rolls: &[&[f32]], gain: f32) -> i64 {
    let pr = |n: usize| ranks.get(tier.power_rank_keys[n]) as i32;
    let mut sum: i32 = 0;
    for ups in rolls {
        sum = sum.wrapping_add(pr(0));
        let mut part = 0.0_f32;
        for &x in *ups {
            part += if x < 0.0 {
                pr(3) as f32
            } else {
                (pr(2) - pr(1)) as f32 * x + pr(1) as f32
            };
        }
        sum = (sum as f32 + part) as i32;
    }
    let total = pr(4).wrapping_add(sum);
    i64::from((total as f32 * (gain + 1.0)) as i32)
}

/// The power rank of the socketed gem `item` ([`gem_power_rank`]): its own tier, rolls and Gem
/// Gain, else its prefab's tier without rolls or gain; 0 for a tier the game lacks.
#[must_use]
pub fn item_power_rank(item: &Item, content: &WorldContent) -> i64 {
    let (tier, rolls, gain) = match &item.data {
        ItemData::Gem(gem) => {
            let ups = |stat: &Modifier| gem.roll(stat.stat, stat.op).map_or(&[][..], |r| &r.ups);
            (gem.tier, gem.stats.iter().map(ups).collect(), gem.gain)
        }
        _ => (
            content
                .items
                .get(&item.prefab)
                .and_then(|def| def.gem.as_ref())
                .map_or(0, |gem| gem.tier),
            Vec::new(),
            0.0,
        ),
    };
    content.gem_tiers.get(tier).map_or(0, |record| {
        gem_power_rank(record, &content.power_ranks, &rolls, gain)
    })
}

/// The owner's stat each gem colour's Gem Gain is (FACT, `FUN_1406914d0`, in its order): red 0
/// RedGemStatBoost, blue 1 BlueGemStatBoost, yellow 3 YellowGemStatBoost, green 2
/// GreenGemStatBoost (no 103-457 gem or source has it) and opal 5 OpalGemStatBoost. The gem dragons
/// give 0.1 of their colour's (FACT, their 0x2E2; the opal one's text "grants 10% increased power
/// rank from Cosmic Gems").
const GAIN_STATS: [(i64, usize); 5] = [(0, 28), (1, 29), (3, 30), (2, 38), (5, 41)];

/// The Gem Gain of a gem of `gem` socketed in the active class's slots (FACT, `FUN_1406914d0`,
/// which the authority's rebuild of the gems' stats `FUN_140690ef0` runs first): the owner's
/// `stats`, in its context, of each of the gem's colours, summed. The exe adds the slot's field 5
/// when its field 4 is not −1 (and the gem fits it); every 103-457 slot has −1 and 0.0 (FACT,
/// `gem_gemuserinfo`), so the slots add nothing and trvd reads neither.
#[must_use]
pub fn gem_gain(gem: &Gem, stats: &StatSheet) -> f32 {
    let listed = GAIN_STATS
        .iter()
        .filter(|(colour, _)| gem.colours.contains(colour));
    listed.map(|(_, stat)| stats.value(*stat)).sum()
}

/// Sets each gem's Gem Gain in `inventory` ([`crate::inventory::GemData::gain`]) to what it is
/// now: [`gem_gain`] by `stats` for a gem in class block `block`'s slots, 0 for every other gem
/// (a plain item with no gem data has none to set). What changed is the update of those slots,
/// each patched in place, which the client reads into the gem it holds (docs/research/
/// client-crashes.md section 8: never a new entity for a gem the gems window shows).
pub(crate) fn follow_gains(
    inventory: &mut Inventory,
    block: usize,
    stats: &StatSheet,
    content: &WorldContent,
) -> InventoryUpdate {
    let active: Vec<usize> = (0..GEM_SLOTS)
        .filter_map(|at| gem_slot(block, at))
        .collect();
    let changed: Vec<(ContainerKind, usize, GemData)> = inventory
        .items()
        .filter_map(|(kind, at, slot)| {
            let ItemData::Gem(gem) = &slot.item.data else {
                return None;
            };
            let made = content.items.get(&slot.item.prefab)?.gem.as_ref()?;
            let socketed = kind == ContainerKind::Gems && active.contains(&at);
            let gain = if socketed { gem_gain(made, stats) } else { 0.0 };
            (gain.to_bits() != gem.gain.to_bits()).then(|| {
                (
                    kind,
                    at,
                    GemData {
                        gain,
                        ..gem.clone()
                    },
                )
            })
        })
        .collect();
    let mut update = InventoryUpdate::default();
    for (kind, at, gem) in changed {
        if let Ok(patched) = inventory.replace_data(kind, at, ItemData::Gem(gem)) {
            update.merge(patched);
        }
    }
    update
}

/// The gems socketed in the slots of class block `block` (the class's number), by slot index.
pub fn socketed(inventory: &Inventory, block: usize) -> impl Iterator<Item = (usize, &Item)> {
    let container = inventory.container(ContainerKind::Gems);
    (0..GEM_SLOTS).filter_map(move |index| {
        let at = gem_slot(block, index)?;
        Some((index, &container?.get(at)?.item))
    })
}

/// The ability augments of the gem `item`.
fn augments<'a>(item: &Item, content: &'a WorldContent) -> &'a [String] {
    content
        .items
        .get(&item.prefab)
        .and_then(|def| def.gem.as_ref())
        .map_or(&[], |gem| gem.augments.as_slice())
}

impl Registry {
    /// `Equip (gem slot, source slot, source container)` (module docs): the gem in `source_slot` of
    /// registry index `source` goes, checked ([`check`]), into the active class's gem slot `index`
    /// ([`crate::WorldEvent::EquipmentChanged`]).
    ///
    /// # Errors
    ///
    /// The [`SocketRefusal`] why nothing changed.
    pub fn socket_gem(
        &mut self,
        session: SessionId,
        index: i64,
        source_slot: i64,
        source: i64,
    ) -> Result<Vec<Outgoing>, SocketRefusal> {
        let player = self.player(session).ok_or(SocketRefusal::NotInWorld)?;
        let content = self.content().clone();
        let index = usize::try_from(index).map_err(|_| SocketRefusal::NoSlot)?;
        let slot = content.gem_slots.get(index).ok_or(SocketRefusal::NoSlot)?;
        let kind = u32::try_from(source)
            .ok()
            .and_then(ContainerKind::from_index)
            .filter(|kind| *kind != ContainerKind::Gems)
            .ok_or(SocketRefusal::NoGem)?;
        let from = usize::try_from(source_slot).map_err(|_| SocketRefusal::NoGem)?;
        let held = player
            .inventory
            .container(kind)
            .and_then(|container| container.get(from))
            .ok_or(SocketRefusal::NoGem)?;
        let gem = content
            .items
            .get(&held.item.prefab)
            .and_then(|def| def.gem.as_ref())
            .ok_or(SocketRefusal::NoGem)?;
        let tier = match &held.item.data {
            ItemData::Gem(data) => data.tier,
            _ => gem.tier,
        };
        let block = self.class_block(player.class);
        let class = i64::try_from(block).unwrap_or(-1);
        let level = i64::from(
            player
                .progress
                .get(&player.class)
                .copied()
                .unwrap_or_default()
                .level,
        );
        let replaced: Vec<String> = socketed(&player.inventory, block)
            .find(|(at, _)| *at == index)
            .map(|(_, item)| augments(item, &content).to_vec())
            .unwrap_or_default();
        let held_augments: Vec<&str> = socketed(&player.inventory, block)
            .flat_map(|(_, item)| augments(item, &content))
            .map(String::as_str)
            .collect();
        check(slot, gem, tier, class, level, &held_augments, &replaced)?;
        let target = gem_slot(block, index).ok_or(SocketRefusal::NoSlot)?;
        let account = player.account;
        let ids = self.entity_ids().clone();
        let player = self.player_mut(session).ok_or(SocketRefusal::NotInWorld)?;
        let update =
            player
                .inventory
                .move_across((kind, from), (ContainerKind::Gems, target), 1, &ids)?;
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        Ok(self.gem_outcome(session, update, false))
    }

    /// `Unequip (gem slot, gem entity, keep, target slot)`: the gem `gem` in gem slot
    /// `index` goes to the bag, `target` when free, at no cost, or without
    /// `keep` is destroyed.
    ///
    /// # Errors
    ///
    /// The [`SocketRefusal`] why nothing changed.
    pub fn unsocket_gem(
        &mut self,
        session: SessionId,
        index: i64,
        gem: i64,
        keep: bool,
        target: i64,
    ) -> Result<Vec<Outgoing>, SocketRefusal> {
        let player = self.player(session).ok_or(SocketRefusal::NotInWorld)?;
        let index = usize::try_from(index)
            .ok()
            .filter(|&index| index < GEM_SLOTS)
            .ok_or(SocketRefusal::NoSlot)?;
        let block = self.class_block(player.class);
        let at = gem_slot(block, index).ok_or(SocketRefusal::NoSlot)?;
        let held = player
            .inventory
            .container(ContainerKind::Gems)
            .and_then(|container| container.get(at))
            .filter(|held| i64::try_from(held.item.id.0).ok() == Some(gem))
            .ok_or(SocketRefusal::NoGem)?;
        let free = usize::try_from(target).ok().filter(|&slot| {
            player
                .inventory
                .container(ContainerKind::Adventure)
                .is_some_and(|bag| bag.valid(slot) && bag.get(slot).is_none())
        });
        let count = held.count;
        let account = player.account;
        let items = self.content().items.clone();
        let ids = self.entity_ids().clone();
        let player = self.player_mut(session).ok_or(SocketRefusal::NotInWorld)?;
        let update = match (keep, free) {
            (false, _) => player.inventory.take(ContainerKind::Gems, at, count)?,
            (true, Some(slot)) => player.inventory.move_across(
                (ContainerKind::Gems, at),
                (ContainerKind::Adventure, slot),
                count,
                &ids,
            )?,
            (true, None) => {
                player
                    .inventory
                    .return_to_bag(ContainerKind::Gems, at, &items, &ids)?
            }
        };
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        Ok(self.gem_outcome(session, update, false))
    }

    /// The ability swaps of `session`'s player, which trvd puts on the bar:
    /// the 0x282 pairs ([`EffectDetail::Swap`]) of the augments
    /// of the gems socketed in its active class's slots, in slot order, then those of the effects
    /// it holds, in id order (Empowered Growth's), each pair once (a worn gem
    /// holds its own too); none for a player in no world.
    #[must_use]
    pub fn swaps(&self, session: SessionId) -> Vec<Swap> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_state(session) else {
            return Vec::new();
        };
        let content = self.content();
        let effect = |path: &String| content.prefabs.get(path)?.effect.as_ref();
        let held = instance
            .effects()
            .on(player.entity)
            .map(|held| &held.prefab);
        let mut swaps: Vec<Swap> = Vec::new();
        let pairs = socketed(&player.inventory, self.class_block(player.class))
            .flat_map(|(_, item)| augments(item, content))
            .chain(held)
            .filter_map(effect)
            .filter_map(|effect| match &effect.detail {
                EffectDetail::Swap(pairs) => Some(pairs),
                _ => None,
            })
            .flatten();
        for pair in pairs {
            if !swaps.contains(pair) {
                swaps.push(pair.clone());
            }
        }
        swaps
    }

    /// The slot swaps (0x12E, [`libretrv_content::tables::SlotSwap`]) `session`'s player holds, in id
    /// order, so the newest last; none for a player in no world.
    #[must_use]
    pub fn slot_swaps(&self, session: SessionId) -> Vec<HeldSwap> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_state(session) else {
            return Vec::new();
        };
        let content = self.content();
        let held = instance.effects().on(player.entity);
        held.filter_map(|held| {
            let swap = content.prefabs.get(&held.prefab)?.slot_swap()?;
            Some(HeldSwap {
                effect: held.id,
                picker: swap.picker,
                plays: swap.plays,
                ends_at_begin: swap.ends_at_begin,
                given_back: held.state.given_back,
            })
        })
        .collect()
    }

    /// The polymorph `session`'s player wears ([`libretrv_content::tables::Polymorph`]),
    /// whose look trvd tells; none for a player in no world.
    #[must_use]
    pub fn polymorph(&self, session: SessionId) -> Option<Polymorph> {
        let (_, instance) = self.located(session).ok()?;
        let player = instance.player_state(session)?;
        instance.sim.form(player.entity).cloned()
    }

    /// Whether `session`'s player holds every effect its conveyance form put on
    /// ([`Registry::form_effects`]): false with none, and once its death or any end took one.
    #[must_use]
    pub fn holds_form(&self, session: SessionId) -> bool {
        let Ok((_, instance)) = self.located(session) else {
            return false;
        };
        let Some(player) = instance.player_state(session) else {
            return false;
        };
        let held = &player.form.1;
        !held.is_empty()
            && held
                .iter()
                .all(|id| instance.sim.effects.get(*id).is_some())
    }

    /// The gems with a power socketed in `session`'s player's active class's slots, those bound
    /// to it (0x2D2 f2) and the empowered all-class ones (f2 −1: the elemental and cosmic powers,
    /// FACT the install's large gems), each by its id and prefab, in slot order: items it wears
    /// ([`Registry::wear`], which keeps those the engine runs); none for a player in no world.
    #[must_use]
    pub fn class_gems(&self, session: SessionId) -> Vec<(u64, String)> {
        let Some(player) = self.player(session) else {
            return Vec::new();
        };
        let block = self.class_block(player.class);
        let content = self.content();
        let bound = |item: &Item| {
            let gem = content
                .items
                .get(&item.prefab)
                .and_then(|def| def.gem.as_ref());
            gem.is_some_and(|gem| {
                gem.class == ALL_CLASSES || usize::try_from(gem.class) == Ok(block)
            })
        };
        socketed(&player.inventory, block)
            .filter(|(_, item)| bound(item))
            .map(|(_, item)| (item.id.0, item.prefab.clone()))
            .collect()
    }

    /// The food `session`'s player's active class has equipped, its class inventory's Edible slot
    /// ([`crate::inventory::class_slot`]), by its id and prefab: an item it wears
    /// ([`Registry::wear`]; its 0x12A, Alchemystic's Insight's reveal tag); none for an empty slot
    /// or a player in no world.
    #[must_use]
    pub fn class_food(&self, session: SessionId) -> Option<(u64, String)> {
        let player = self.player(session)?;
        let block = self.class_block(player.class);
        let edible = libretrv_content::tables::slot_type::EDIBLE;
        let at = crate::inventory::class_slot(block, edible)?;
        let slot = player.inventory.container(ContainerKind::Class)?.get(at)?;
        Some((slot.item.id.0, slot.item.prefab.clone()))
    }

    /// Whether what `session`'s player wears of foods is not its equipped food with item effects
    /// ([`Registry::class_food`]): one equipped and not worn, or one worn that left the slot (an
    /// unequip, or its clock used it up); false in no world.
    #[must_use]
    pub fn food_changed(&self, session: SessionId) -> bool {
        let Ok((_, instance)) = self.located(session) else {
            return false;
        };
        let Some(player) = instance.player_state(session) else {
            return false;
        };
        let content = self.content();
        let edible = libretrv_content::tables::slot_type::EDIBLE;
        let food = |path: &str| {
            let def = content.items.get(path);
            def.and_then(|def| def.equip.as_ref())
                .is_some_and(|equip| equip.slot_type == edible)
        };
        let eats = |path: &str| {
            let ability = content.abilities.get(path);
            ability.is_some_and(|ability| ability.worn_effects().is_some())
        };
        let worn = player.worn.iter().filter(|on| food(&on.path));
        let worn: Vec<(u64, &str)> = worn.map(|on| (on.item, on.path.as_str())).collect();
        let equipped = self.class_food(session);
        let equipped = equipped.as_ref().filter(|(_, path)| eats(path));
        let wanted: Vec<(u64, &str)> = equipped
            .map(|(id, p)| (*id, p.as_str()))
            .into_iter()
            .collect();
        worn != wanted
    }

    /// What a change of `session`'s player's gems, `update`, tells the players present: one
    /// [`crate::WorldEvent::EquipmentChanged`] each, without bindings, with the gems' stats
    /// ([`crate::stats::Source::Gems`]) and the gems whose Gem Gain changed ([`follow_gains`]),
    /// then the player's power rank when it changed; a change of nothing tells nothing. An
    /// upgrade's change of a piece tells the same (`crate::forge`), as an equip whenever the
    /// piece is `worn`, whose look may have changed.
    pub(crate) fn gem_outcome(
        &mut self,
        session: SessionId,
        mut update: InventoryUpdate,
        worn: bool,
    ) -> Vec<Outgoing> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let Some(entity) = instance.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        let others: Vec<SessionId> = instance.sessions().filter(|&to| to != session).collect();
        let (stats, power_rank, gains) = self.restat_change(
            session,
            Restat {
                class: false,
                equipment: true,
            },
        );
        update.merge(gains);
        if stats.is_empty() && !worn {
            return inventory_events(session, entity, update, others);
        }
        equipment_events(
            session,
            entity,
            update,
            Vec::new(),
            stats,
            others,
            power_rank,
        )
    }
}

#[cfg(test)]
mod tests;
