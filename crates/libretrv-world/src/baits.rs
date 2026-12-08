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
//! `bait_trophy_03_splitter`); the effects engine puts that one on, the tags those of the player's
//! worn Depths upgrades (`crate::effects`' `Tags`). A catch may give uses back by the bait's own
//! bonus ([`libretrv_content::tables::BaitBonus`], `Registry::bait_restore`): the uses its field
//! 3 names, at its chance, its cooldown apart, while the fisher's Depths give its tag (Better
//! Lures' `bonus_bait_proc_tag`), never past the bait's uses. The player keeps [`HeldBait`]: the keys and uses of the bait
//! that went on, from the install's [`libretrv_content::tables::FishingBook`], and when it ends. It ends at its last use (the reel's),
//! at its end, or at logout (WIKI: the regular Lure lasts until disconnect; ours for the others):
//! the host keeps it across world changes within one login ([`Registry::kept_bait`],
//! [`Registry::resume_bait`]), and a respawn puts back what the death ended, as boosts do
//! (`crate::boosts`).
//!
//! A bait used while its player holds one is asked about first ([`Registry::use_asks`]): its
//! 0x31C names `fishingbait` as the tag of the effects it replaces, and the client then shows
//! `$EffectConsumable_Confirm` and sends `SpawnEffects` on a Yes, `Cancel` on a No, the use
//! waiting for it (FACT, 103-475 `0x1406a5710`, `0x140143160`, `0x140142e40`).
//!
//! [`EffectDetail::Other`]: libretrv_content::tables::EffectDetail::Other

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    BAIT_COMPONENT, Bait, BaitBonus, EffectDetail, ItemDef, Prefab, Prefabs, prefab_key,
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

    /// Whether `session`'s player's use of its item `item` waits for its answer to the client's
    /// question (module docs): the item's 0x31C names the tag
    /// ([`libretrv_content::tables::ItemDef::replaces`]) of an effect its player holds.
    #[must_use]
    pub fn use_asks(&self, session: SessionId, item: i64) -> bool {
        let Some(def) = self.kept_item_def(session, item) else {
            return false;
        };
        let (Some(player), Ok((_, instance))) = (self.player(session), self.located(session))
        else {
            return false;
        };
        let prefabs = &self.content().prefabs;
        let tags = |held: &crate::effects::Effect| {
            prefabs
                .get(&held.prefab)
                .map_or(&[][..], |prefab| &prefab.tags[..])
        };
        instance
            .sim
            .effects
            .on(player.entity)
            .any(|held| tags(held).iter().any(|tag| def.replaces.contains(tag)))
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
        let update = tried.take(bag, at, 1)?;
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

    /// The uses the bait `session`'s player holds at `now` gives back at a catch of a fish by its
    /// own bonus (module docs), drawn from its world's dice; 0 for none: no bonus, its tag not
    /// given by the player's Depths, its cooldown running or its chance missed.
    pub(crate) fn bait_restore(&mut self, session: SessionId, now: Instant) -> i64 {
        let content = Arc::clone(self.content());
        let Some(bait) = self
            .player(session)
            .and_then(|player| player.held_bait(now))
        else {
            return 0;
        };
        let Some(bonus) = content.fishing.bait_bonus(&bait.effect) else {
            return 0;
        };
        let key = bait.effect.clone();
        if !self
            .progression_tags(session)
            .contains(&bonus.tag.to_ascii_lowercase())
        {
            return 0;
        }
        let Ok(instance) = self.located_mut(session) else {
            return 0;
        };
        let Some(player) = instance.sim.players.get_mut(&session) else {
            return 0;
        };
        let cooling = player.angler_cooling.entry(key);
        let restored = bonus_uses(bonus, cooling, now, &mut instance.sim.dice);
        if restored > 0 {
            debug!(%session, restored, "a bait's bonus gave uses back");
        }
        restored
    }
}

/// The uses `bonus` gives back at a catch at `now`, its cooldown's end in `cooling` (module docs):
/// at its chance and past its cooldown, which then starts, an even draw in its field 3; else 0.
fn bonus_uses(
    bonus: &BaitBonus,
    cooling: std::collections::btree_map::Entry<'_, String, Instant>,
    now: Instant,
    dice: &mut crate::combat::Dice,
) -> i64 {
    use std::collections::btree_map::Entry;
    if let Entry::Occupied(until) = &cooling
        && now < *until.get()
    {
        return 0;
    }
    if f64::from(dice.unit()) >= bonus.chance {
        return 0;
    }
    if bonus.cooldown > 0.0 {
        let wait = Duration::from_secs_f64(bonus.cooldown.min(86_400.0));
        match cooling {
            Entry::Occupied(mut until) => {
                until.insert(now + wait);
            }
            Entry::Vacant(until) => {
                until.insert(now + wait);
            }
        }
    }
    let [least, most] = bonus.uses;
    let span = u64::try_from(most - least + 1).unwrap_or(1).max(1);
    least + i64::try_from(dice.roll() % span).unwrap_or(0)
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// A crafted bait's own bonus (FACT its s2: uses [1, 1], 60 s, 15 %) gives one use back at
    /// about its chance, never twice inside its cooldown; the Lure's ([1, 3], 30 s, sure) one to
    /// three.
    #[test]
    fn a_baits_own_bonus_gives_uses_back_at_its_chance_its_cooldown_apart() {
        let crafted = BaitBonus {
            uses: [1, 1],
            tag: "bonus_bait_proc_tag".into(),
            cooldown: 60.0,
            chance: 0.15,
        };
        let (mut dice, start) = (crate::combat::Dice::default(), Instant::now());
        let mut given = 0;
        for catch in 0..4_000_u64 {
            let mut cooling = BTreeMap::new();
            let now = start + Duration::from_secs(catch);
            given += bonus_uses(&crafted, cooling.entry("bait".to_owned()), now, &mut dice);
        }
        assert!((450..=750).contains(&given), "{given} of 4,000 at 15 %");
        let mut cooling = BTreeMap::new();
        let sure = BaitBonus {
            uses: [1, 3],
            cooldown: 30.0,
            chance: 1.0,
            ..crafted
        };
        let at = |secs| start + Duration::from_secs(secs);
        let mut seen = std::collections::BTreeSet::new();
        for (secs, gives) in [(0, true), (29, false), (30, true), (45, false), (60, true)] {
            let back = bonus_uses(&sure, cooling.entry("bait".to_owned()), at(secs), &mut dice);
            assert_eq!(back > 0, gives, "at {secs} s");
            seen.extend((back > 0).then_some(back));
        }
        for secs in 0..300 {
            let mut fresh = BTreeMap::new();
            seen.insert(bonus_uses(
                &sure,
                fresh.entry("bait".to_owned()),
                at(secs),
                &mut dice,
            ));
        }
        assert_eq!(seen, std::collections::BTreeSet::from([1, 2, 3]));
    }
}
