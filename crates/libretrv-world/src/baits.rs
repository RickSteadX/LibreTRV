//! Fishing bait: a consumable (0x31C) whose use spawns a bait
//! effect, one holding 0x7F2 ([`bait`]), on 103-457 the Lure's `effects/fishingbait/bait_default`:
//! 7,200 s, 100 uses, rarity key 0, trophy key 0, speed key 3 (FACT, the install). Without one a
//! catch is a boot (FACT, the tutorial's text; `crate::fishing`).
//!
//! A use ([`Registry::use_bait`]) takes one of the stack, ends the bait its player holds (a bait
//! replaces a bait: FACT, the consumables' exclusive group `fishingbait`, which every bait effect
//! carries) and puts the new effect on, cast by itself as an applier's. The effect is held for its
//! base's time with nothing run: 0x7F2 is read as [`EffectDetail::Other`], and the client shows its
//! icon (s0 f16) from the add. A tier-3 bait (`rarity_03`, `speed_03`, `trophy_03`) spawns a 0x5C
//! instead, whose list names four variants of its bait, each with a 0x1DE over the tags
//! `trophy_bait_recipe_04_tag` and `_05_tag` that exactly one meets (FACT the install,
//! `bait_trophy_03_splitter`); the effects engine puts that one on, and nothing trvd holds gives
//! those tags, so it is the plain one. The player keeps [`HeldBait`]: the keys and uses of the bait
//! that went on, from the install's [`libretrv_content::tables::FishingBook`], and when it ends. It ends at its last use (the reel's),
//! at its end, or at logout (WIKI: the regular Lure lasts until disconnect; ours for the others):
//! the host keeps it across world changes within one login ([`Registry::kept_bait`],
//! [`Registry::resume_bait`]), and a respawn puts back what the death ended, as boosts do
//! (`crate::boosts`).
//!
//! [`EffectDetail::Other`]: libretrv_content::tables::EffectDetail::Other

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    BAIT_COMPONENT, Bait, EffectDetail, ItemDef, Prefab, Prefabs, prefab_key,
};
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::effects::{Outcome, Via};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Instance, Player};
use crate::inventory::InventoryRefusal;
use crate::moves::{InventoryError, inventory_events};
use crate::registry::Registry;

/// The effect an item of `def` puts on for its bait (module docs): the first entity its use spawns
/// that holds 0x7F2, or a 0x5C whose list holds one; `None` for any other item.
#[must_use]
pub fn bait<'a>(prefabs: &'a Prefabs, def: &ItemDef) -> Option<&'a Prefab> {
    let mut spawned = def.spawns.iter().filter_map(|path| prefabs.get(path));
    spawned.find(|prefab| is_bait(prefab) || listed(prefabs, prefab).any(is_bait))
}

/// Whether `prefab` is a bait effect, one holding 0x7F2.
fn is_bait(prefab: &Prefab) -> bool {
    prefab.effect.is_some() && prefab.has(BAIT_COMPONENT)
}

/// The effects a 0x5C `prefab` lists; none for another.
fn listed<'a>(prefabs: &'a Prefabs, prefab: &'a Prefab) -> impl Iterator<Item = &'a Prefab> {
    let list = match prefab.effect.as_ref().map(|effect| &effect.detail) {
        Some(EffectDetail::Apply(list)) => list.effects.as_slice(),
        _ => &[],
    };
    list.iter().filter_map(|path| prefabs.get(path))
}

/// The bait a player holds (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldBait {
    /// Its effect's path.
    pub effect: String,
    /// Its keys, as the install's book holds them.
    pub keys: Bait,
    /// The catches it has left.
    pub uses_left: i64,
    /// When its effect ends.
    pub ends: Instant,
}

impl HeldBait {
    /// Whether it still works at `now`: a use left and its time not run out.
    #[must_use]
    pub fn holds(&self, now: Instant) -> bool {
        self.uses_left > 0 && self.ends > now
    }
}

/// A held bait as the host keeps it across a world change (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptBait {
    /// Its effect's path.
    pub effect: String,
    /// The catches it has left.
    pub uses_left: i64,
    /// The milliseconds it has left.
    pub left_ms: u64,
}

impl Player {
    /// The bait it holds at `now` (module docs); `None` for none, one used up or one run out.
    pub(crate) fn held_bait(&self, now: Instant) -> Option<&HeldBait> {
        self.bait.as_ref().filter(|bait| bait.holds(now))
    }
}

impl Registry {
    /// The effect ([`bait`]) of the item `item` that `session`'s player holds out of the Deleted
    /// list and the overflow, when the install's book has the keys of its bait or of one its list
    /// names; `None` for another item or one it does not hold.
    #[must_use]
    pub fn bait_of(&self, session: SessionId, item: i64) -> Option<String> {
        let def = self.kept_item_def(session, item)?;
        let content = self.content();
        let effect = bait(&content.prefabs, def)?;
        let known = |prefab: &Prefab| content.fishing.bait(&prefab.path).is_some();
        let known = known(effect) || listed(&content.prefabs, effect).any(known);
        known.then(|| effect.path.clone())
    }

    /// The bait `session`'s player holds at `now`; `None` for none ([`HeldBait::holds`]).
    #[must_use]
    pub fn held_bait(&self, session: SessionId, now: Instant) -> Option<HeldBait> {
        self.player(session)?.held_bait(now).cloned()
    }

    /// `session`'s player's use at `now` of its bait `item` (module docs): one taken, a quick slot
    /// naming its emptied slot cleared, the bait it held ended and the new one put on with all its
    /// uses.
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`]; [`InventoryRefusal::NoItem`] when it holds no such bait out
    /// of the Deleted list and the overflow, or no bait the book knows goes on.
    pub fn use_bait(
        &mut self,
        session: SessionId,
        item: i64,
        now: Instant,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let effect = self
            .bait_of(session, item)
            .ok_or(InventoryRefusal::NoItem)?;
        let content = Arc::clone(self.content());
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let used = EntityId(u64::try_from(item).unwrap_or_default());
        let (bag, at, slot) = player
            .inventory
            .usable(used)
            .ok_or(InventoryRefusal::NoItem)?;
        let path = slot.item.prefab.clone();
        let mut tried = player.inventory.clone();
        let mut update = tried.take(bag, at, 1)?;
        update.merge(tried.clear_quick_slots(bag, at));
        let (entity, account) = (player.entity, player.account);
        let instance = self
            .located_mut(session)
            .map_err(|_| InventoryError::NotInWorld)?;
        // A bait replaces the one held (module docs).
        let held = instance.sim.effects.on(entity);
        let held = held.filter(|held| content.fishing.bait(&held.prefab).is_some());
        let ended = held.map(|held| held.id).collect();
        let mut effect_events = instance.sim.end_effects(ended, true);
        let applied = instance
            .sim
            .apply((entity, entity, None), &effect, Via::Applier, now);
        // The bait that went on: the effect itself, or the one of its list whose 0x1DE its holder
        // meets (module docs).
        let put_on = applied.steps.iter().find_map(|step| match step.outcome {
            Outcome::Added(id) | Outcome::Refreshed(id) => {
                let keys = content.fishing.bait(&step.prefab)?;
                Some((id, step.prefab.as_str(), *keys))
            }
            _ => None,
        });
        let Some((id, bait, keys)) = put_on else {
            return Err(InventoryRefusal::NoItem.into());
        };
        let bait = prefab_key(bait);
        effect_events.extend(applied.events);
        let ends = instance.sim.effects.get(id).and_then(|added| added.end);
        let others = instance.sessions().filter(|&to| to != session).collect();
        let player = instance
            .player_mut(session)
            .ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        debug!(prefab = %path, bait = %bait, "a bait used");
        player.bait = Some(HeldBait {
            effect: bait,
            keys,
            uses_left: keys.uses,
            // One that never ends lasts as long as an Instant goes (ours).
            ends: ends
                .or_else(|| now.checked_add(Duration::from_secs(u64::from(u32::MAX))))
                .unwrap_or(now),
        });
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        let consumed = WorldEvent::ConsumableUsed {
            player: entity,
            container: bag.index(),
            item: used,
            path,
            update: update.clone(),
        };
        let mut events = inventory_events(session, entity, update, others);
        match events.first_mut() {
            Some(first) => first.event = consumed,
            None => events.push(Outgoing::new(session, consumed)),
        }
        events.extend(effect_events);
        Ok(events)
    }

    /// The bait `session`'s player holds at `now`, as the host keeps it at a leave (module docs);
    /// `None` for none.
    #[must_use]
    pub fn kept_bait(&self, session: SessionId, now: Instant) -> Option<KeptBait> {
        let bait = self.player(session)?.held_bait(now)?;
        let left = bait.ends.saturating_duration_since(now).as_millis();
        Some(KeptBait {
            effect: bait.effect.clone(),
            uses_left: bait.uses_left,
            left_ms: u64::try_from(left).unwrap_or(u64::MAX),
        })
    }

    /// Puts on `session`'s player at its join at `now` the bait `kept` keeps (module docs); nothing
    /// for a bait the install's book does not hold, used up or run out.
    pub fn resume_bait(
        &mut self,
        session: SessionId,
        kept: &KeptBait,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(keys) = content.fishing.bait(&kept.effect).copied() else {
            return Vec::new();
        };
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_mut(session) else {
            return Vec::new();
        };
        let ends = now.checked_add(Duration::from_millis(kept.left_ms));
        let bait = HeldBait {
            effect: prefab_key(&kept.effect),
            keys,
            uses_left: kept.uses_left,
            ends: ends.unwrap_or(now),
        };
        if !bait.holds(now) {
            return Vec::new();
        }
        player.bait = Some(bait);
        instance.put_on_bait(session, now)
    }
}

impl Instance {
    /// Puts on `session`'s player at `now` the bait it holds, started as long before as it has run
    /// and ending with it (module docs): at its join and its respawn.
    pub(crate) fn put_on_bait(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let holder = player.entity;
        let Some(bait) = player.held_bait(now).cloned() else {
            return Vec::new();
        };
        self.put_on_until(holder, &bait.effect, bait.ends, now)
    }
}
