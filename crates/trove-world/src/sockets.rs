//! Socketing gems (docs/gear-plan.md step 11; docs/research/gear-items.md sections 5.1 to 5.4).
//!
//! The gem inventory holds each class's twelve gem slots ([`crate::inventory::gem_slot`]); the
//! slots' definitions are `prefabs/gems/meta/gem_gemuserinfo`'s (`trove_content::tables::GemSlots`).
//! The gem window asks with two events on the gems component 0x2D6 (FACT, `FUN_140691dc0`,
//! `FUN_140692aa0`):
//!
//! - `Equip (gem slot, source slot, source container)`: the authority checks the gem as the client
//!   does ([`check`], `FUN_140691180`), moves it from the source into the active class's gem slot,
//!   what the slot held going back to the source (`FUN_14074b710`, the inventory's move), and
//!   recomputes the gem stats (`FUN_140690ef0`) ([`crate::Registry::socket_gem`]).
//! - `Unequip (gem slot, gem entity, keep, target slot)`: with `keep` the authority charges the
//!   gem's removal cost and moves it to the bag's target slot; without it the gem is destroyed
//!   (FACT, `FUN_140692aa0`: the gem inventory's remove of the slot). troved charges nothing, the
//!   owner's decision 5 ([`crate::Registry::unsocket_gem`]).
//!
//! The gem stats are [`crate::stats::Source::Gems`]: each socketed gem's 0x82 field 1 and one power
//! rank modifier of the sum of their gem power ranks ([`gem_power_rank`]); their augments' ability
//! swaps are [`crate::Registry::swaps`], and a class gem's augments go on as a worn item's
//! effects ([`crate::Registry::class_gems`]). The slot swaps a player holds are
//! [`crate::Registry::slot_swaps`].

use trove_content::tables::{
    EffectDetail, Gem, GemSlot, GemTier, Modifier, Polymorph, PowerRankTable, Swap,
};

use crate::WorldContent;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::inventory::{
    ContainerKind, GEM_SLOTS, Inventory, InventoryRefusal, InventoryUpdate, Item, ItemData,
    gem_slot,
};
use crate::moves::inventory_events;
use crate::registry::Registry;
use crate::stats::Restat;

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
    held: &[&String],
    replaced: &[String],
) -> Result<(), SocketRefusal> {
    if level < slot.unlock_level {
        return Err(SocketRefusal::SlotLocked);
    }
    if gem.class != -1 && gem.class != class {
        return Err(SocketRefusal::WrongClass);
    }
    if slot.colour != -1 && !gem.colours.contains(&slot.colour) {
        return Err(SocketRefusal::WrongColour);
    }
    let duplicate = gem.augments.iter().any(|augment| held.contains(&augment));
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
/// float `PR[3]` instead), the running sum truncated after each roll; the whole times 0x2D2 field
/// 10 + 1, which troved leaves at 0. `rolls` holds each roll's list. OBSERVED on the rig
/// (2026-10-27, gdb at
/// `FUN_1407ddde0`): the record's keys sit at +0x68, +0x98, +0xC8, +0xF8 and +0x128 as fields 4,
/// 0, 1, 2 and 3, and a tier-3 gem of three rolls and one float of 1.0 counted 21, `PR[1] +
/// (PR[2] − PR[1])`, as the gem window showed.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub fn gem_power_rank(tier: &GemTier, ranks: &PowerRankTable, rolls: &[&[f32]]) -> i64 {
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
    i64::from((total as f32 * 1.0) as i32)
}

/// The power rank of the socketed gem `item` ([`gem_power_rank`]): its own tier and rolls, else
/// its prefab's tier without rolls; 0 for a tier the game lacks.
#[must_use]
pub fn item_power_rank(item: &Item, content: &WorldContent) -> i64 {
    let (tier, rolls) = match &item.data {
        ItemData::Gem(gem) => {
            let ups = |stat: &Modifier| gem.roll(stat.stat, stat.op).map_or(&[][..], |r| &r.ups);
            (gem.tier, gem.stats.iter().map(ups).collect())
        }
        _ => (
            content
                .items
                .get(&item.prefab)
                .and_then(|def| def.gem.as_ref())
                .map_or(0, |gem| gem.tier),
            Vec::new(),
        ),
    };
    content.gem_tiers.get(tier).map_or(0, |record| {
        gem_power_rank(record, &content.power_ranks, &rolls)
    })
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
    /// `Equip (gem slot, source slot, source container)` on the gems component (module docs): the
    /// gem in `source_slot` of the container of registry index `source` goes, checked as the
    /// client checks it ([`check`]), into the active class's gem slot `index`, what that held
    /// going back to the source; every player present is told the change and the stats it made
    /// ([`WorldEvent::EquipmentChanged`]), the player its power rank when it changed.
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
        let held_augments: Vec<&String> = socketed(&player.inventory, block)
            .flat_map(|(_, item)| augments(item, &content))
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

    /// `Unequip (gem slot, gem entity, keep, target slot)` on the gems component (module docs):
    /// the gem `gem` in the active class's gem slot `index` goes to the bag, into `target` when
    /// that slot is free, else anywhere the bag has room, free of cost (the owner's decision 5),
    /// or, without `keep`, is destroyed, as officially. Every player present is told, as for
    /// [`Registry::socket_gem`].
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

    /// The ability swaps of `session`'s player, which troved puts on the bar
    /// (docs/abilities-plan.md step 11): the 0x282 pairs ([`EffectDetail::Swap`]) of the augments
    /// of the gems socketed in its active class's slots, in slot order, then those of the effects
    /// it holds, in id order (Empowered Growth's, chloromancer step C9), each pair once (a worn gem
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

    /// The slot swaps (0x12E, [`trove_content::tables::SlotSwap`]) `session`'s player holds, in id
    /// order, so the newest last (the neon ninja's step NN4); none for a player in no world.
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

    /// The polymorph `session`'s player wears ([`trove_content::tables::Polymorph`], the
    /// Dracolyte's step DR7), whose look troved tells; none for a player in no world.
    #[must_use]
    pub fn polymorph(&self, session: SessionId) -> Option<Polymorph> {
        let (_, instance) = self.located(session).ok()?;
        let player = instance.player_state(session)?;
        instance.sim.form(player.entity).cloned()
    }

    /// The class gems socketed in `session`'s player's active class's slots, those bound to it
    /// (0x2D2 f2), each by its id and prefab, in slot order: items it wears ([`Registry::wear`],
    /// chloromancer step C9; the all-class gems wait until each is checked); none for a player in
    /// no world.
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
            gem.is_some_and(|gem| usize::try_from(gem.class) == Ok(block))
        };
        socketed(&player.inventory, block)
            .filter(|(_, item)| bound(item))
            .map(|(_, item)| (item.id.0, item.prefab.clone()))
            .collect()
    }

    /// What a change of `session`'s player's gems, `update`, tells the players present: one
    /// [`WorldEvent::EquipmentChanged`] each, without bindings, with the gems' stats
    /// ([`crate::stats::Source::Gems`]), then the player's power rank when it changed; a change
    /// of nothing tells nothing. An upgrade's change of a piece tells the same (`crate::forge`),
    /// as an equip whenever the piece is `worn`, whose look may have changed.
    pub(crate) fn gem_outcome(
        &mut self,
        session: SessionId,
        update: InventoryUpdate,
        worn: bool,
    ) -> Vec<Outgoing> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let Some(entity) = instance.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        let others: Vec<SessionId> = instance.sessions().filter(|&to| to != session).collect();
        let (stats, power_rank) = self.restat_change(
            session,
            Restat {
                class: false,
                equipment: true,
            },
        );
        if stats.is_empty() && !worn {
            return inventory_events(session, entity, update, others);
        }
        let shown = update.for_others();
        let mut events = vec![Outgoing::new(
            session,
            WorldEvent::EquipmentChanged {
                player: entity,
                update,
                bindings: Vec::new(),
                stats: stats.clone(),
            },
        )];
        events.extend(others.into_iter().map(|to| {
            Outgoing::new(
                to,
                WorldEvent::EquipmentChanged {
                    player: entity,
                    update: shown.clone(),
                    bindings: Vec::new(),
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

#[cfg(test)]
mod tests;
