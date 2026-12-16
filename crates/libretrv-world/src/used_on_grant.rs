//! Items used the moment they reach a player, never held (data/used_on_grant.yaml): the day's
//! login crystal, an adventure's or a Clubit mint's donation, a crafted ring box or weekly box,
//! the tutorial's goal items, the donations. The install marks none of them (FACT); the official
//! server put each in the claim's receipt and in no bag (OBSERVED), so the data names them and
//! [`UsedOnGrant::apply`] marks their items (`ItemDef::used_on_grant`).
//!
//! The rule is one, whatever gives the item (a claim, a quest's pay, a craft, loot, an admin's
//! grant, the inbox): [`crate::inventory::Inventory::add`] puts it in no slot and its bag's next
//! report has it to use ([`crate::inventory::BagReport::used`]), counted as came, so the
//! objectives hear of it first. Then trvd's world host runs its use, [`use_of`]'s, the world's
//! part here ([`Registry::use_on_grant`]). One held from before is taken out of the bag at the
//! join ([`crate::inventory::Inventory::divert_held`]) and used at the first report.

use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use libretrv_content::tables::{AdventureSource, EffectDetail, ItemCatalog, ItemDef, StoreItem};
use serde::Deserialize;
use tracing::{debug, warn};

use crate::WorldContent;
use crate::adventures::{AdventuresData, Bonus};
use crate::data::DataError;
use crate::events::{Outgoing, SessionId};
use crate::gearcraft::EMPTY_EFFECT;
use crate::inventory::InventoryUpdate;
use crate::loot::ItemStack;
use crate::registry::Registry;

const USED_ON_GRANT_YAML: &str = include_str!("../../../data/used_on_grant.yaml");

/// The sources a group may give.
const SOURCES: [&str; 4] = ["FACT", "OBSERVED", "INFERRED", "ours"];

/// data/used_on_grant.yaml, read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsedOnGrant {
    /// The groups, in file order.
    pub groups: Vec<Group>,
}

/// The items of one source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// FACT, OBSERVED, INFERRED or ours.
    pub src: String,
    /// Why trvd does not serve its items' use, which [`use_of`] finds [`Use::Unserved`]; they are
    /// taken all the same.
    #[serde(default)]
    pub unserved: Option<String>,
    /// The item prefabs (`item/...`).
    pub items: Vec<String>,
}

impl UsedOnGrant {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: its test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<UsedOnGrant> = LazyLock::new(|| {
            UsedOnGrant::parse(USED_ON_GRANT_YAML).expect("built-in used-on-grant items")
        });
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, a source not FACT, OBSERVED, INFERRED or ours, an empty
    /// group, an `unserved` with no reason, or an item named twice (ASCII case ignored).
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let data: Self = serde_norway::from_str(text)
            .map_err(|error| DataError(format!("used_on_grant.yaml: {error}")))?;
        let bad = |why: String| Err(DataError(format!("used_on_grant.yaml: {why}")));
        let mut seen = BTreeSet::new();
        for group in &data.groups {
            if !SOURCES.contains(&group.src.as_str()) {
                return bad(format!("source {:?} is not one of {SOURCES:?}", group.src));
            }
            if group.items.is_empty() {
                return bad(format!("a {} group names no item", group.src));
            }
            if group
                .unserved
                .as_ref()
                .is_some_and(|why| why.trim().is_empty())
            {
                return bad(format!("a {} group's unserved gives no reason", group.src));
            }
            for item in &group.items {
                if !seen.insert(item.to_ascii_lowercase()) {
                    return bad(format!("{item} is named twice"));
                }
            }
        }
        Ok(data)
    }

    /// Every item it names, in file order.
    pub fn items(&self) -> impl Iterator<Item = &str> {
        (self.groups.iter()).flat_map(|group| group.items.iter().map(String::as_str))
    }

    /// `catalog` with its items marked used on grant (`ItemDef::used_on_grant`); one the catalog
    /// lacks is left out with a warning.
    #[must_use]
    pub fn apply(&self, mut catalog: ItemCatalog) -> ItemCatalog {
        for item in self.items() {
            match catalog.get_mut(item) {
                Some(def) => def.used_on_grant = true,
                None => warn!(%item, "an item used on grant is not in the install; left out"),
            }
        }
        catalog
    }
}

/// What the use of an item used on grant is ([`use_of`]), the first that applies.
#[derive(Debug, Clone)]
pub enum Use<'a> {
    /// 0x336: an adventure crystal's, whose adventure is held from no giver (the world host's).
    Adventure(&'a AdventureSource),
    /// data/welcome_back.yaml's crate: one of its pool the player lacks (the world host's).
    Crate(&'a [(i64, String)]),
    /// 0x26C: an unlocker's store product (the world host's).
    Product(&'a str),
    /// data/adventures.yaml `bonus`: its pick, rolled.
    Pick(&'a Bonus),
    /// A ring box's ring ([`crate::lootbox::RingRule`]).
    Ring,
    /// What it puts on: its 0x10E drop's give (`lootbox::donation`), and the effects
    /// that run alone ([`crate::boosts`]).
    Puts {
        /// Whether its drop gives.
        drop: bool,
        /// The effects put on the player.
        effects: Vec<&'a str>,
    },
    /// Nothing: its install use is empty or absent, and it is simply gone.
    Gone,
    /// The install names what trvd does not serve: these effects. It is gone too.
    Unserved(Vec<&'a str>),
}

impl Use<'_> {
    /// Whether trvd serves it ([`Use::Unserved`] does not).
    #[must_use]
    pub fn served(&self) -> bool {
        !matches!(self, Self::Unserved(_))
    }
}

/// The use of `def` on grant (module docs): its adventure (0x336), data/welcome_back.yaml's crate,
/// its store product (0x26C), data/adventures.yaml's pick, its ring box rule, else what its 0x10E
/// and 0x31C put on: a drop and the effects that run alone, the empty effects aside.
#[must_use]
pub fn use_of<'a>(content: &'a WorldContent, def: &'a ItemDef) -> Use<'a> {
    if let Some(source) = &def.adventure {
        return Use::Adventure(source);
    }
    if let Some(pool) = content.welcome_crates.get(&def.path) {
        return Use::Crate(pool);
    }
    if let Some(StoreItem::Unlocker { product, .. }) = &def.store_item {
        return Use::Product(product);
    }
    if let Some(pick) = AdventuresData::builtin().picks(&def.path) {
        return Use::Pick(pick);
    }
    if content.lootboxes.ring_box(&content.prefabs, def) {
        return Use::Ring;
    }
    let paths = (def.use_effects.iter().chain(&def.spawns)).map(String::as_str);
    let (mut drop, mut effects, mut unserved) = (false, Vec::new(), Vec::new());
    for path in paths.filter(|path| !inert(content, path)) {
        let effect = content.prefabs.get(path).and_then(|p| p.effect.as_ref());
        let drops = effect.is_some_and(|effect| matches!(effect.detail, EffectDetail::Drop(_)));
        if drops && crate::lootbox::donation(content, &def.path, 0).is_some() {
            drop = true;
        } else if crate::boosts::runs_alone(&content.prefabs, &content.loot_tags, path, 0) {
            effects.push(path);
        } else {
            unserved.push(path);
        }
    }
    if !unserved.is_empty() {
        Use::Unserved(unserved)
    } else if drop || !effects.is_empty() {
        Use::Puts { drop, effects }
    } else {
        Use::Gone
    }
}

/// Whether the effect at `path` does nothing: the empty effect, or a bare one that never lasts
/// and carries no tag for the server to read (FACT, `effects/effect_empty`).
fn inert(content: &WorldContent, path: &str) -> bool {
    if path.eq_ignore_ascii_case(EMPTY_EFFECT) {
        return true;
    }
    let Some(prefab) = content.prefabs.get(path) else {
        return false;
    };
    let bare = prefab.effect.as_ref().is_some_and(|effect| {
        matches!(effect.detail, EffectDetail::Bare) && effect.base.duration <= 0.0
    });
    bare && prefab.tags.is_empty()
}

impl Registry {
    /// Runs at `now` the world's part of the use of one `prefab` used on grant by `session`'s
    /// player ([`use_of`]): a pick rolled from its world's dice, its give and its piñata, where its
    /// world type lets it; a ring box's ring; a drop's give; the effects that run alone, put on.
    /// What it gives goes to the bag (a give that does not fit is lost, as a craft's tag rolls
    /// are). What the players are told; nothing for the world host's uses, an item it does not
    /// serve, or a player in no world.
    pub fn use_on_grant(
        &mut self,
        session: SessionId,
        prefab: &str,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(def) = content.items.get(prefab) else {
            return Vec::new();
        };
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let (seed, world) = (instance.sim.dice.roll(), instance.sim.world_type);
        let mut events = Vec::new();
        let gives = match use_of(&content, def) {
            Use::Pick(_) => {
                let pick = AdventuresData::builtin()
                    .bonus_of(&def.path, seed)
                    .flatten();
                let pick = pick.filter(|pick| pick.gives_in(world));
                if let Some(pinata) = pick.and_then(|pick| pick.spawns.as_ref()) {
                    events.extend(self.give_pinata(session, pinata, now));
                }
                let given = pick.and_then(|pick| Some((pick.gives.clone()?, pick.count())));
                let given = given.filter(|(gives, _)| content.items.get(gives).is_some());
                given.map(|(gives, n)| ItemStack::new(gives, n))
            }
            Use::Ring => content.lootboxes.ring(&content, def, seed),
            Use::Puts { drop, effects } => {
                let effects: Vec<String> = effects.into_iter().map(str::to_owned).collect();
                events.extend(self.use_effects(session, &effects, now));
                drop.then(|| crate::lootbox::donation(&content, &def.path, seed))
                    .flatten()
            }
            Use::Unserved(paths) => {
                debug!(%prefab, ?paths, "an item used on grant whose use trvd does not serve");
                None
            }
            Use::Adventure(_) | Use::Crate(_) | Use::Product(_) | Use::Gone => None,
        };
        debug!(%prefab, gives = ?gives.as_ref().map(|g| &g.prefab), "an item used on grant");
        if let Some(stack) = gives {
            events.extend(self.give_used(session, &stack, now));
        }
        events
    }

    /// Puts `stack`, what a use on grant gives, in `session`'s player's bag at `now`: told as a
    /// grant is, written at the next flush; lost when it does not fit.
    fn give_used(&mut self, session: SessionId, stack: &ItemStack, now: Instant) -> Vec<Outgoing> {
        let (content, ids) = (Arc::clone(self.content()), self.entity_ids().clone());
        let wall = self.wall_ms(now);
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let account = player.account;
        let update = match player.inventory.add(stack, &content.items, &ids, wall) {
            Ok(update) => update,
            Err(refusal) => {
                debug!(prefab = %stack.prefab, ?refusal, "a use on grant's give did not fit; lost");
                InventoryUpdate::default()
            }
        };
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        if update.is_empty() {
            return Vec::new();
        }
        self.gear_outcome(session, update, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_file_parses_and_refuses_a_twice_named_item() {
        assert!(UsedOnGrant::builtin().items().count() > 0);
        let twice = "groups:\n  - {src: ours, items: [item/a, item/A]}\n";
        assert!(UsedOnGrant::parse(twice).is_err());
        let no_reason = "groups:\n  - {src: ours, unserved: ' ', items: [item/a]}\n";
        assert!(UsedOnGrant::parse(no_reason).is_err());
    }
}
