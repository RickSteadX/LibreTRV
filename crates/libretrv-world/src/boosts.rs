//! Timed boosts: a consumable (0x31C) whose use spawns a timed effect. One kind is a stat effect
//! (0x110) of a positive duration with an ExperienceBoost modifier ([`boost`]). On 103-457 that is
//! the Double Experience Potion's `effects/effect_xp_boost`, 3,600 s of stat 21 MultiplySum 1.0. Or
//! the stat effect is unique. They are the Adventurine Boost's `effects/effect_adventurine_50`,
//! 3,600 s of stat 34 AdventurineGainBoost +50, and the Magic Find potions' and Lucky Clover's, of
//! stat 13. In the install these are the four unique timed stat effects of its consumables but the
//! mysticism potions'. Another kind is a claim modifier (0x39A) of a positive duration, the Dragon
//! Coin Boosts' `effects/effect_dragoncoin_double_*`, 72 h to 30 d. The last is a unique bare
//! effect (0x1D2) of a positive duration. That is the Gearcrafting Enhancer's
//! `effects/gearcrafting/enhancer/gearcrafting_enhancer`, 180 s, unique. It holds the tag
//! `gearcrafting_enhancer` that switches a gearcraft to its enhancer tree. Of the install's 0x31C
//! items only the Enhancer spawns a unique bare one (`crate::gearcraft`).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    ClaimModifier, Effect, EffectDetail, Finder, ItemDef, Prefab, Prefabs,
};
use tracing::debug;

use crate::effects::{Outcome, Via, end_of, use_refusal};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::gearcraft::EMPTY_EFFECT;
use crate::instance::{Instance, Player};
use crate::inventory::InventoryRefusal;
use crate::loot_tags::LootTags;
use crate::moves::{InventoryError, inventory_events};
use crate::registry::Registry;
use crate::stats::EXPERIENCE_BOOST;

/// The boost an item of `def` gives: the first entity its use spawns that is an effect of a
/// positive duration. That is a stat effect with an ExperienceBoost modifier or a unique one, a
/// claim modifier, or a unique bare effect. It may also be a unique loot modifier whose tables
/// `tables` all serve. It is `None` for a mysticism potion ([`potion`]), whose use puts on every
/// effect it spawns, and for any other item.
#[must_use]
pub fn boost<'a>(prefabs: &'a Prefabs, tables: &LootTags, def: &ItemDef) -> Option<&'a Prefab> {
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
            EffectDetail::LootModifier(entries) => effect.base.unique && served(tables, entries),
            _ => false,
        };
        effect.base.duration > 0.0 && boosts
    })
}

/// Whether `tables` serve every table of a loot modifier's `entries`.
fn served(tables: &LootTags, entries: &[libretrv_content::tables::LootModifier]) -> bool {
    entries
        .iter()
        .all(|entry| !tables.rolls(&entry.table).is_empty())
}

/// The starts of the paths of the effects whose time runs online or offline
/// (the 24 `item/consumable/giantlands/scroll_*` texts and the `effects/giantlands/scroll_*` they
/// put on).
pub const OFFLINE_EFFECTS: [&str; 1] = ["effects/giantlands/scroll_"];

/// Whether the effect at `path` runs online or offline ([`OFFLINE_EFFECTS`]).
#[must_use]
pub fn runs_offline(path: &str) -> bool {
    OFFLINE_EFFECTS.iter().any(|start| path.starts_with(start))
}

/// How deep [`runs_alone`] follows lists.
const LIST_DEPTH: u8 = 8;

/// Whether the engine runs all of the effect at `path` with nothing left to its caller (module
/// docs). It does for stats, a scale, a bare effect of a positive duration, a removal, a loot
/// modifier `tables` serve, or a list of those. It doesn't for a spawn, a drop or a kind it
/// doesn't read, among others.
pub(crate) fn runs_alone(prefabs: &Prefabs, tables: &LootTags, path: &str, depth: u8) -> bool {
    let prefab = prefabs.get(path);
    // A metric increment of a counter the client knows, told to the host (`Registry::use_effects`).
    if prefab.and_then(metric_of).is_some() {
        return true;
    }
    let effect = prefab.and_then(|prefab| prefab.effect.as_ref());
    let Some(effect) = effect.filter(|_| depth <= LIST_DEPTH) else {
        return false;
    };
    match &effect.detail {
        // A pulse of a positive duration that finds its player's allies, putting on them what runs
        // alone or a random pick of those: Ally Up's.
        EffectDetail::Pulse(pulse) => {
            let finder = prefab.and_then(|prefab| prefab.finder.as_deref());
            let put = &pulse.applies.effect;
            let picks = match prefabs.get(put).and_then(|put| put.effect.as_ref()) {
                Some(Effect {
                    detail: EffectDetail::Random(random),
                    ..
                }) => random
                    .entries
                    .iter()
                    .map(|(path, _)| path.as_str())
                    .collect(),
                _ => vec![put.as_str()],
            };
            finder.is_some_and(Finder::finds_allies)
                && effect.base.duration > 0.0
                && (picks.into_iter()).all(|path| runs_alone(prefabs, tables, path, depth + 1))
        }
        EffectDetail::Stats(_)
        | EffectDetail::Scale(_)
        | EffectDetail::Resize { .. }
        | EffectDetail::Remove(_) => true,
        EffectDetail::Bare => effect.base.duration > 0.0,
        EffectDetail::LootModifier(entries) => served(tables, entries),
        EffectDetail::Apply(list) => {
            (list.effects.iter()).all(|path| runs_alone(prefabs, tables, path, depth + 1))
        }
        // A periodic or a trigger of what runs alone. The Uplands' Jump++ and Defense++ scrolls
        // have 1.5 s periodics, and their Physical and Magic Damage++ scrolls hit triggers.
        EffectDetail::Periodic(periodic) => {
            runs_alone(prefabs, tables, &periodic.applies.effect, depth + 1)
        }
        EffectDetail::Trigger(trigger) => {
            runs_alone(prefabs, tables, &trigger.applies.effect, depth + 1)
        }
        _ => false,
    }
}

/// The counter and the amount of `prefab`'s metric increment (0x810), one without an effect that
/// adds a positive amount to one of the client's counters.
fn metric_of(prefab: &Prefab) -> Option<(usize, i64)> {
    let &(metric, amount) = prefab
        .metric_increment
        .as_deref()
        .filter(|_| prefab.effect.is_none())?;
    let metric = usize::try_from(metric).ok()?;
    let known = (1..libretrv_content::tables::PLAYER_METRICS.len()).contains(&metric);
    (known && amount > 0).then_some((metric, amount))
}

/// Whether an item of `def` is used by its effects alone. It is a 0x31C item that is no boost
/// ([`boost`]) nor mysticism potion ([`potion`]). The engine runs each of its spawns whole
/// (`runs_alone`). None is the empty effect, which only the official server's code behind it gave
/// a meaning (the Litany's).
#[must_use]
pub fn effect_use(prefabs: &Prefabs, tables: &LootTags, def: &ItemDef) -> bool {
    let whole = |path: &String| {
        !path.eq_ignore_ascii_case(EMPTY_EFFECT) && runs_alone(prefabs, tables, path, 0)
    };
    !def.spawns.is_empty()
        && !potion(def)
        && boost(prefabs, tables, def).is_none()
        && def.spawns.iter().all(whole)
}

/// The tag of the mysticism potions (27 items of 103-457), which a Marketplace buy also
/// uses at once (`$Marketplace_PurchaseConfirmAutoConsumeTagged`).
pub const POTION_TAG: &str = "auctionautoconsume";

/// Whether an item of `def` is a mysticism potion.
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
/// digits it ends in, as the client's active-boost test compares them (`FUN_1407be580`).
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
        let content = self.content();
        Some(
            boost(&content.prefabs, &content.loot_tags, def)?
                .path
                .clone(),
        )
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
    /// purchase of it is refused (`$Store_Error_CurrentlyActive`).
    #[must_use]
    pub fn boosting(&self, session: SessionId, prefab: &str, now: Instant) -> bool {
        let content = self.content();
        let def = content.items.get(prefab);
        let effect = def.and_then(|def| boost(&content.prefabs, &content.loot_tags, def));
        let player = self.player(session);
        effect
            .zip(player)
            .is_some_and(|(effect, p)| runs(p, &effect.path, now))
    }

    /// `session`'s player's use at `now` of its boost `item`: one taken, a quick slot
    /// naming its emptied slot cleared, its effect put on.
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
        let update = tried.take(bag, at, 1)?;
        let (entity, account) = (player.entity, player.account);
        let spawns = [effect.clone()];
        if let Some(blocked) = self.blocked_use(session, (bag.index(), used), &spawns, now) {
            debug!(prefab = %path, "a boost's use refused");
            return Ok(vec![blocked]);
        }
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

    /// The failure texts of each effect among `spawns`, what an item's use spawns, that CanApply
    /// refuses `session`'s player at `now`. Empty when all would go on, or out of a world.
    pub(crate) fn refusals(
        &self,
        session: SessionId,
        spawns: &[String],
        now: Instant,
    ) -> Vec<Vec<String>> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let Some(entity) = instance.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        let prefabs = &instance.content().prefabs;
        (spawns.iter())
            .filter(|path| prefabs.get(path).is_some_and(|p| p.effect.is_some()))
            .filter_map(|path| use_refusal(instance, entity, path, now))
            .map(|(_, texts)| texts)
            .collect()
    }

    /// The `OnBlocked` answer to `session`'s player's use at `now` of the 0x31C item `used` in the
    /// container of registry index `container`. Its use spawns `spawns`, and the answer comes when
    /// CanApply refuses any of them. It is `None` when all would go on, or out of a world.
    fn blocked_use(
        &self,
        session: SessionId,
        (container, used): (u32, EntityId),
        spawns: &[String],
        now: Instant,
    ) -> Option<Outgoing> {
        let (_, instance) = self.located(session).ok()?;
        let entity = instance.player_state(session)?.entity;
        let refusals = self.refusals(session, spawns, now);
        if refusals.is_empty() {
            return None;
        }
        let mut held = instance.sim.effects.on(entity);
        let applied =
            held.any(|effect| (spawns.iter()).any(|path| effect.prefab.eq_ignore_ascii_case(path)));
        // The texts joined by a space. The exe's separator, `DAT_141234a8c`, is unread.
        let reason = refusals.concat().join(" ");
        let blocked = WorldEvent::ConsumableBlocked {
            player: entity,
            container,
            item: used,
            applied,
            reason,
        };
        Some(Outgoing::new(session, blocked))
    }

    /// Whether `session`'s player holds where a use may take it the item `item`, used by its
    /// effects alone ([`effect_use`]).
    #[must_use]
    pub fn effect_use_of(&self, session: SessionId, item: i64) -> bool {
        let content = self.content();
        self.kept_item_def(session, item)
            .is_some_and(|def| effect_use(&content.prefabs, &content.loot_tags, def))
    }

    /// `session`'s player's use at `now` of its item `item`, used by its effects alone (module
    /// docs). One is taken, a quick slot naming its emptied slot is cleared, and each effect its
    /// use spawns is put on. When CanApply refuses any of them, nothing is taken and `OnBlocked`
    /// is answered.
    pub fn use_effect_item(
        &mut self,
        session: SessionId,
        item: i64,
        now: Instant,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let content = Arc::clone(self.content());
        let def = self.kept_item_def(session, item);
        let def = def.filter(|def| effect_use(&content.prefabs, &content.loot_tags, def));
        let spawns = def.ok_or(InventoryRefusal::NoItem)?.spawns.clone();
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let used = EntityId(u64::try_from(item).unwrap_or_default());
        let (bag, at, slot) = (player.inventory.usable(used)).ok_or(InventoryRefusal::NoItem)?;
        let path = slot.item.prefab.clone();
        let mut tried = player.inventory.clone();
        let update = tried.take(bag, at, 1)?;
        let (entity, account) = (player.entity, player.account);
        if let Some(blocked) = self.blocked_use(session, (bag.index(), used), &spawns, now) {
            debug!(prefab = %path, "an item's use refused");
            return Ok(vec![blocked]);
        }
        let effect_events = self.use_effects(session, &spawns, now);
        let instance = (self.located_mut(session)).map_err(|_| InventoryError::NotInWorld)?;
        instance.keep_offline(session, now);
        let others = instance.sessions().filter(|&to| to != session).collect();
        let player = instance
            .player_mut(session)
            .ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        debug!(prefab = %path, "an item used for its effects");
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

    /// Whether `session`'s player holds the mysticism potion `item` where a use may take it.
    #[must_use]
    pub fn potion_of(&self, session: SessionId, item: i64) -> bool {
        self.kept_item_def(session, item).is_some_and(potion)
    }

    /// `session`'s player drinks at `now` its mysticism potion `item`: one taken, a
    /// quick slot naming its emptied slot cleared, each effect its use spawns put on. Refused as
    /// [`Registry::use_effect_item`] is.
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
        let update = tried.take(bag, at, 1)?;
        let (entity, account) = (player.entity, player.account);
        if let Some(blocked) = self.blocked_use(session, (bag.index(), used), &spawns, now) {
            debug!(prefab = %path, "a potion's use refused");
            return Ok(vec![blocked]);
        }
        let effect_events = self.use_effects(session, &spawns, now);
        let instance = (self.located_mut(session)).map_err(|_| InventoryError::NotInWorld)?;
        instance.keep_offline(session, now);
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
    /// does ([`crate::boosts`]).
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
        let added = spawns
            .iter()
            .filter_map(|path| content.prefabs.get(path).and_then(metric_of));
        let mut events: Vec<Outgoing> = added
            .map(|(metric, amount)| {
                let added = WorldEvent::MetricAdded {
                    player: entity,
                    metric,
                    amount,
                };
                Outgoing::new(session, added)
            })
            .collect();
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
    /// effect's path: what the host keeps; `None` when it kept none since its join.
    #[must_use]
    pub fn boosts(&self, session: SessionId, now: Instant) -> Option<BTreeMap<String, u64>> {
        let player = self.player(session).filter(|p| !p.boosts.is_empty())?;
        let left = player.boosts.iter().filter_map(|(path, end)| {
            let left = end.checked_duration_since(now)?.as_millis();
            Some((path.clone(), u64::try_from(left).ok().filter(|ms| *ms > 0)?))
        });
        Some(left.collect())
    }

    /// The claim modifiers `session`'s player holds, in the order they went on (the exe runs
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
    /// as a timed end is (a claim modifier's whose count ran out, `FUN_1405d4810`).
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
    /// milliseconds left.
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

impl Registry {
    /// Puts on `session`'s player at `now` the calendar's effects `paths` (trvd's season, event
    /// and visit effects, `effects/seasonal_<season>` and the like). Each is an effect prefab of
    /// the install, cast by the player itself as an applier's. So it is told to its world with
    /// its tags. There is one of each (a path it already wears is not put on again), and each is
    /// put on again at its respawn.
    pub fn put_on_calendar(
        &mut self,
        session: SessionId,
        paths: &[String],
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let effects = paths.iter().filter(|path| {
            let prefab = content.prefabs.get(path);
            prefab.is_some_and(|prefab| prefab.effect.is_some())
        });
        let effects: Vec<String> = effects.cloned().collect();
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_mut(session) else {
            return Vec::new();
        };
        let gone = std::mem::replace(&mut player.calendar, effects);
        let gone: Vec<String> = (gone.into_iter())
            .filter(|path| !player.calendar.contains(path))
            .collect();
        let holder = player.entity;
        let ids = (instance.sim.effects.on(holder))
            .filter(|effect| gone.contains(&effect.prefab))
            .map(|effect| effect.id)
            .collect();
        let mut events = instance.sim.end_effects(ids, true);
        events.extend(instance.put_on_calendar(session, now));
        events
    }
}

impl Instance {
    /// Keeps as boosts the effects running offline ([`runs_offline`]) that `session`'s player
    /// holds, each to its end, and ends at `now` those it no longer holds: kept as ended, they
    /// overwrite what the store holds ([`Registry::boosts`]).
    pub(crate) fn keep_offline(&mut self, session: SessionId, now: Instant) {
        // The dead hold none, and get theirs back at the respawn.
        let player = (self.player_state(session)).filter(|player| player.death.is_none());
        let Some(holder) = player.map(|player| player.entity) else {
            return;
        };
        let held: BTreeMap<String, Instant> = (self.sim.effects.on(holder))
            .filter(|effect| runs_offline(&effect.prefab))
            .filter_map(|effect| Some((effect.prefab.clone(), effect.end?)))
            .collect();
        if let Some(player) = self.player_mut(session) {
            for (path, end) in &mut player.boosts {
                if runs_offline(path) {
                    *end = (*end).min(now);
                }
            }
            player.boosts.extend(held);
        }
    }

    /// The tables the loot modifiers (0x394) `holder` holds add to loot from a source tagged
    /// `tags`: each entry's whose tag is empty or one of them, once for each copy
    /// held, in the order they went on.
    pub(crate) fn modifier_tables(&self, holder: EntityId, tags: &[String]) -> Vec<String> {
        let content = Arc::clone(self.content());
        let mut held: Vec<_> = self.sim.effects.on(holder).collect();
        held.sort_by_key(|effect| effect.id.0);
        let details = held.into_iter().filter_map(|effect| {
            let prefab = content.prefabs.get(&effect.prefab)?;
            Some(&prefab.effect.as_ref()?.detail)
        });
        let mut tables = Vec::new();
        for detail in details {
            let EffectDetail::LootModifier(entries) = detail else {
                continue;
            };
            let heard = |entry: &&libretrv_content::tables::LootModifier| {
                entry.tag.is_empty() || tags.iter().any(|tag| tag.eq_ignore_ascii_case(&entry.tag))
            };
            tables.extend(
                entries
                    .iter()
                    .filter(heard)
                    .map(|entry| entry.table.clone()),
            );
        }
        tables
    }

    /// Puts on `session`'s player at `now` each calendar effect it keeps that it does not wear
    /// ([`Registry::put_on_calendar`]): at its join and its respawn.
    pub(crate) fn put_on_calendar(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.sim.players.get(&session) else {
            return Vec::new();
        };
        let (holder, paths) = (player.entity, player.calendar.clone());
        let mut events = Vec::new();
        for path in paths {
            if self
                .sim
                .effects
                .on(holder)
                .any(|effect| effect.prefab == path)
            {
                continue;
            }
            let applied = (self.sim).apply((holder, holder, None), &path, Via::Applier, now);
            events.extend(applied.events);
        }
        events
    }

    /// Puts on `session`'s player at `now` each boost it keeps that has time left, started as long
    /// before as it has run and ending with it: at its join and its respawn.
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
    /// has run to end at `end`, and ending then: a boost's or a bait's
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
