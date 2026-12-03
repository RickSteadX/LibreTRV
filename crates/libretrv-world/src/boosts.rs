//! Timed boosts: a consumable (0x31C) whose use spawns a stat effect
//! (0x110) of a positive duration with an ExperienceBoost modifier ([`boost`]), on 103-457 the
//! Double Experience Potion's `effects/effect_xp_boost`, 3,600 s of stat 21 MultiplySum 1.0 (FACT),
//! or unique, the Adventurine Boost's `effects/effect_adventurine_50`, 3,600 s of stat 34
//! AdventurineGainBoost +50, and the Magic Find potions' and Lucky Clover's, of stat 13 (FACT,
//! the install: the four unique timed stat effects of its consumables but the mysticism potions'),
//! a claim modifier (0x39A) of a positive duration, the Dragon Coin Boosts'
//! `effects/effect_dragoncoin_double_*`, 72 h to 30 d (FACT), or a unique bare effect (0x1D2) of a
//! positive duration, the Gearcrafting Enhancer's `effects/gearcrafting/enhancer/gearcrafting_enhancer`,
//! 180 s, unique, holding the tag `gearcrafting_enhancer` that switches a gearcraft to its enhancer
//! tree (FACT; of the install's 0x31C items only the Enhancer spawns a unique bare one,
//! `crate::gearcraft`). The client's
//! active-boost test takes both alike: an item with 0x62 f23 and a 0x31C whose effect its player
//! holds (FACT `FUN_1407be580`). What a held claim modifier gives is the host's
//! ([`Registry::claim_modifiers`], [`Registry::end_boost`]).
//!
//! A use ([`Registry::use_boost`]) takes one of the stack and puts the effect on its player, cast
//! by itself as an applier's; a unique one held (f10, FACT) refuses it. The player keeps when each
//! of its boosts ends, and the time runs only while it is in a world (FACT, "Potions last 1 hour
//! of in-game time. If you exit the game, the effects will resume upon login!"): the host keeps
//! what is left at the leave ([`Registry::boosts`]) and puts it back at the join, and a respawn
//! puts back what the death ended. An effect put back starts as long before as it has run (ours),
//! so that the client counts it to its end from its start (f5) and duration (f4, FACT), and ends
//! when the player's boost does, also where the clock cannot go back so far. A Dragon Coin Boost's
//! time runs the same way (ours: its texts say only "This effect lasts 7 days").
//!
//! A mysticism potion (an item tagged [`POTION_TAG`], 27 of 103-457, FACT) drunk from the bag
//! ([`Registry::use_potion`]) takes one of the stack and puts on each effect its use spawns, cast
//! by its player as an applier's: the removal of the potions held (`remove_mysticism_potions`),
//! then its own 4-hour effect (FACT, the install), as a Marketplace buy's auto-use does.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{ClaimModifier, EffectDetail, ItemDef, Prefab, Prefabs};
use tracing::debug;

use crate::effects::{Outcome, Via, end_of};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Instance, Player};
use crate::inventory::InventoryRefusal;
use crate::moves::{InventoryError, inventory_events};
use crate::registry::Registry;
use crate::stats::EXPERIENCE_BOOST;

/// The boost an item of `def` gives (module docs): the first entity its use spawns that is an
/// effect of a positive duration, a stat effect with an ExperienceBoost modifier or a unique one,
/// a claim modifier or a unique bare effect; `None` for a mysticism potion ([`potion`]), whose
/// use puts on every effect it spawns, and for any other item.
#[must_use]
pub fn boost<'a>(prefabs: &'a Prefabs, def: &ItemDef) -> Option<&'a Prefab> {
    if potion(def) {
        return None;
    }
    let mut spawned = def.spawns.iter().filter_map(|path| prefabs.get(path));
    spawned.find(|prefab| {
        let Some(effect) = &prefab.effect else {
            return false;
        };
        let stat = i64::try_from(EXPERIENCE_BOOST).unwrap_or_default();
        let boosts = match &effect.detail {
            EffectDetail::Stats(stats) => {
                effect.base.unique || stats.modifiers.iter().any(|m| m.stat == stat)
            }
            EffectDetail::ClaimModifier(_) => true,
            EffectDetail::Bare => effect.base.unique,
            _ => false,
        };
        effect.base.duration > 0.0 && boosts
    })
}

/// The tag of the mysticism potions (FACT, 27 items of 103-457), which a Marketplace buy also
/// uses at once (`$Marketplace_PurchaseConfirmAutoConsumeTagged`).
pub const POTION_TAG: &str = "auctionautoconsume";

/// Whether an item of `def` is a mysticism potion (module docs).
#[must_use]
pub fn potion(def: &ItemDef) -> bool {
    def.tags.iter().any(|tag| tag == POTION_TAG) && !def.spawns.is_empty()
}

/// A claim modifier a player holds ([`Registry::claim_modifiers`]).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldModifier {
    /// Its effect's id, which `SetQuantityGained` goes to.
    pub effect: EntityId,
    /// Its effect's path, its boost's ([`Registry::boosts`]).
    pub path: String,
    /// What it gives.
    pub modifier: ClaimModifier,
}

/// Whether `player` runs at `now` a boost of the kind of the effect `path`: the path without the
/// digits it ends in, as the client's active-boost test compares them (FACT `FUN_1407be580`).
fn runs(player: &Player, path: &str, now: Instant) -> bool {
    let digit = |c: char| c.is_ascii_digit();
    let mut running = player.boosts.iter().filter(|(_, end)| **end > now);
    running.any(|(held, _)| held.trim_end_matches(digit) == path.trim_end_matches(digit))
}

impl Registry {
    /// The effect of the boost `item` that `session`'s player holds where a use may take it
    /// ([`crate::inventory::Inventory::usable`]); `None` for another item or one it does not hold
    /// there.
    #[must_use]
    pub fn boost_of(&self, session: SessionId, item: i64) -> Option<String> {
        let def = self.kept_item_def(session, item)?;
        Some(boost(&self.content().prefabs, def)?.path.clone())
    }

    /// The definition of the item `item` that `session`'s player holds where a use may take it
    /// ([`crate::inventory::Inventory::usable`]); `None` for one it does not hold there.
    pub(crate) fn kept_item_def(&self, session: SessionId, item: i64) -> Option<&ItemDef> {
        let player = self.player(session)?;
        let id = EntityId(u64::try_from(item).ok()?);
        let (_, _, slot) = player.inventory.usable(id)?;
        self.content().items.get(&slot.item.prefab)
    }

    /// Whether `session`'s player runs at `now` a boost of the kind the item at `prefab` gives: a
    /// purchase of it is refused (FACT, `$Store_Error_CurrentlyActive`).
    #[must_use]
    pub fn boosting(&self, session: SessionId, prefab: &str, now: Instant) -> bool {
        let content = self.content();
        let def = content.items.get(prefab);
        let effect = def.and_then(|def| boost(&content.prefabs, def));
        let player = self.player(session);
        effect
            .zip(player)
            .is_some_and(|(effect, p)| runs(p, &effect.path, now))
    }

    /// `session`'s player's use at `now` of its boost `item` (module docs): one taken, a quick slot
    /// naming its emptied slot cleared, its effect put on.
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`]; [`InventoryRefusal::NoItem`] when it holds no such boost out
    /// of the Deleted list and the overflow, or its effect does not go on.
    pub fn use_boost(
        &mut self,
        session: SessionId,
        item: i64,
        now: Instant,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let effect = self
            .boost_of(session, item)
            .ok_or(InventoryRefusal::NoItem)?;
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
        let applied = instance
            .sim
            .apply((entity, entity, None), &effect, Via::Applier, now);
        let Some(&(Outcome::Added(id) | Outcome::Refreshed(id))) = applied.outcome() else {
            return Err(InventoryRefusal::NoItem.into());
        };
        let end = instance.sim.effects.get(id).and_then(|added| added.end);
        let others = instance.sessions().filter(|&to| to != session).collect();
        let player = instance
            .player_mut(session)
            .ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        player.boosts.insert(effect, end.unwrap_or(now));
        debug!(prefab = %path, "a boost used");
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        let boosted = WorldEvent::ConsumableUsed {
            player: entity,
            container: bag.index(),
            item: used,
            path,
            update: update.clone(),
        };
        let mut events = inventory_events(session, entity, update, others);
        match events.first_mut() {
            Some(first) => first.event = boosted,
            None => events.push(Outgoing::new(session, boosted)),
        }
        events.extend(applied.events);
        Ok(events)
    }

    /// Whether `session`'s player holds the mysticism potion `item` where a use may take it.
    #[must_use]
    pub fn potion_of(&self, session: SessionId, item: i64) -> bool {
        self.kept_item_def(session, item).is_some_and(potion)
    }

    /// `session`'s player drinks at `now` its mysticism potion `item` (module docs): one taken, a
    /// quick slot naming its emptied slot cleared, each effect its use spawns put on.
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`]; [`InventoryRefusal::NoItem`] when it holds no such potion
    /// out of the Deleted list and the overflow.
    pub fn use_potion(
        &mut self,
        session: SessionId,
        item: i64,
        now: Instant,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let def = self.kept_item_def(session, item).filter(|def| potion(def));
        let spawns = def.ok_or(InventoryRefusal::NoItem)?.spawns.clone();
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let used = EntityId(u64::try_from(item).unwrap_or_default());
        let (bag, at, slot) = (player.inventory.usable(used)).ok_or(InventoryRefusal::NoItem)?;
        let path = slot.item.prefab.clone();
        let mut tried = player.inventory.clone();
        let mut update = tried.take(bag, at, 1)?;
        update.merge(tried.clear_quick_slots(bag, at));
        let (entity, account) = (player.entity, player.account);
        let effect_events = self.use_effects(session, &spawns, now);
        let instance = (self.located_mut(session)).map_err(|_| InventoryError::NotInWorld)?;
        let others = instance.sessions().filter(|&to| to != session).collect();
        let player = instance
            .player_mut(session)
            .ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        debug!(prefab = %path, "a potion drunk");
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        let drunk = WorldEvent::ConsumableUsed {
            player: entity,
            container: bag.index(),
            item: used,
            path,
            update: update.clone(),
        };
        let mut events = inventory_events(session, entity, update, others);
        match events.first_mut() {
            Some(first) => first.event = drunk,
            None => events.push(Outgoing::new(session, drunk)),
        }
        events.extend(effect_events);
        Ok(events)
    }

    /// Puts on `session`'s player at `now` what a use of an item spawning `spawns` puts on: each
    /// of them that is an effect, cast by the player itself as an applier's, as a boost's use
    /// does ([`crate::boosts`]). A mysticism potion's are two (FACT, the install): one that
    /// removes the effects tagged `mysticism_potion`, then its own, applied 0.1 s later, for 4 h.
    pub(crate) fn use_effects(
        &mut self,
        session: SessionId,
        spawns: &[String],
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(entity) = self.player(session).map(|player| player.entity) else {
            return Vec::new();
        };
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let effects = spawns.iter().filter(|path| {
            let prefab = content.prefabs.get(path);
            prefab.is_some_and(|prefab| prefab.effect.is_some())
        });
        let mut events = Vec::new();
        for path in effects {
            let applied = instance
                .sim
                .apply((entity, entity, None), path, Via::Applier, now);
            events.extend(applied.events);
        }
        debug!(%session, "an item's use put its effects on");
        events
    }

    /// The time left of each boost `session`'s player runs at `now`, in milliseconds, by its
    /// effect's path: what the host keeps (module docs); `None` when it kept none since its join.
    #[must_use]
    pub fn boosts(&self, session: SessionId, now: Instant) -> Option<BTreeMap<String, u64>> {
        let player = self.player(session).filter(|p| !p.boosts.is_empty())?;
        let left = player.boosts.iter().filter_map(|(path, end)| {
            let left = end.checked_duration_since(now)?.as_millis();
            Some((path.clone(), u64::try_from(left).ok().filter(|ms| *ms > 0)?))
        });
        Some(left.collect())
    }

    /// The claim modifiers `session`'s player holds, in the order they went on (FACT: the exe runs
    /// its holder's list, `FUN_1405d43f0`, filled at each one's start, `FUN_1405d4360`); none out of
    /// a world.
    #[must_use]
    pub fn claim_modifiers(&self, session: SessionId) -> Vec<HeldModifier> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let Some(holder) = instance.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        let prefabs = &self.content().prefabs;
        let mut held: Vec<HeldModifier> = (instance.sim.effects.on(holder))
            .filter_map(|effect| {
                let found = prefabs.get(&effect.prefab)?.effect.as_ref()?;
                let EffectDetail::ClaimModifier(modifier) = &found.detail else {
                    return None;
                };
                Some(HeldModifier {
                    effect: effect.id,
                    path: effect.prefab.clone(),
                    modifier: modifier.clone(),
                })
            })
            .collect();
        held.sort_by_key(|held| held.effect.0);
        held
    }

    /// Ends `session`'s player's boost `path`: kept no more, and its held effects ended and told,
    /// as a timed end is (a claim modifier's whose count ran out, FACT `FUN_1405d4810`).
    pub fn end_boost(&mut self, session: SessionId, path: &str) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_mut(session) else {
            return Vec::new();
        };
        player
            .boosts
            .retain(|held, _| !held.eq_ignore_ascii_case(path));
        let holder = player.entity;
        let held = instance.sim.effects.on(holder);
        let held = held.filter(|effect| effect.prefab.eq_ignore_ascii_case(path));
        let ids = held.map(|effect| effect.id).collect();
        instance.sim.end_effects(ids, true)
    }

    /// Puts on `session`'s player at its join at `now` the boosts `left` keeps, each with its
    /// milliseconds left (module docs).
    pub fn resume_boosts(
        &mut self,
        session: SessionId,
        left: &BTreeMap<String, u64>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_mut(session) else {
            return Vec::new();
        };
        for (path, ms) in left {
            let end = now.checked_add(std::time::Duration::from_millis(*ms));
            player.boosts.insert(path.clone(), end.unwrap_or(now));
        }
        instance.put_on_boosts(session, now)
    }
}

impl Instance {
    /// Puts on `session`'s player at `now` each boost it keeps that has time left, started as long
    /// before as it has run and ending with it (module docs): at its join and its respawn.
    pub(crate) fn put_on_boosts(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let (holder, boosts) = (player.entity, player.boosts.clone());
        let mut events = Vec::new();
        for (path, end) in boosts.into_iter().filter(|(_, end)| *end > now) {
            events.extend(self.put_on_until(holder, &path, end, now));
        }
        events
    }

    /// Puts the effect `path` on `holder` at `now` as an applier's, started as long before as it
    /// has run to end at `end`, and ending then (module docs): a boost's or a bait's
    /// (`crate::baits`) put back.
    pub(crate) fn put_on_until(
        &mut self,
        holder: EntityId,
        path: &str,
        end: Instant,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let effect = content.prefabs.get(path).and_then(|p| p.effect.as_ref());
        let lasts = effect.and_then(|effect| end_of(&effect.base, true, now));
        let ran = lasts.map(|lasts| lasts.saturating_duration_since(end));
        let started = ran.and_then(|ran| now.checked_sub(ran)).unwrap_or(now);
        let applied = self
            .sim
            .apply((holder, holder, None), path, Via::Applier, started);
        if let Some(&(Outcome::Added(id) | Outcome::Refreshed(id))) = applied.outcome()
            && let Some(effect) = self.sim.effects.get_mut(id)
        {
            effect.end = effect.end.map(|lasts| lasts.min(end));
        }
        applied.events
    }
}
