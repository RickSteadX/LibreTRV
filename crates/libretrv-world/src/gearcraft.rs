//! Gearcrafting's completion effects: what a gearcraft gives, rolled at each item made for the
//! player making it.
//!
//! FACT, the 103-457 install: each `recipe_gearcrafting_<slot>_<tier>` names three effects in its
//! field 19 ([`libretrv_content::tables::Recipe::completion`]): the plain chooser
//! `crafted/<slot>/chooser_<tier>` (it needs `setnone(tags(gearcrafting_enhancer))`), its enhancer
//! twin (it needs that tag) and `progression/gearcraft_<tier>`. A chooser is a 0x5C list of
//! power-rank bands, a band a list of class nodes (`ActiveClass`), a class node a 0x226 weighted
//! pick of leaves, and a leaf a 0x1D4 with its 0x4E and a tag.
//!
//! [`resolve`] walks them as the exe walks a 0x5C and a 0x226 (FACT `FUN_140792c10`,
//! `FUN_140832690`): every child of a list whose requirements [`Subject`] meets, one entry of a
//! pick by weight. At a leaf:
//! - a tag `item_lootbox_gearcrafting_vault_<slot>_<rarity>` with a 0x4E f25 of
//!   `gearcrafting_crafted_*` or `gearcrafting_vault_*` and an item type in f27 is one piece
//!   ([`Outcome::Piece`]): that rarity (INFERRED: the leaves differ only there), at loot.yaml's
//!   crafted or vault stars;
//! - any other tag is rolled from loot_tags.yaml ([`Outcome::Tag`]): the `progression` tree's
//!   `gearcrafting_lootbox_oncraft_default`, a Gearcrafter's Vault at times (FACT text).
//!
//! A piece is a loot piece of the leaf's item type that the player's active class wears
//! ([`crate::gear::check`], its level aside), made by [`crate::drops::piece`].
//!
//! The Gearcrafter's Vault's Lucky! piece (`vault_piece`) runs
//! `effects/gearcrafting/vault/<slot>_chooser_splitter` the same way: its six choosers each pass at
//! one Gearcrafting tier, `Profession(6, n, n, 2)`, and list power-rank bands up to that tier's
//! (FACT).
//!
//! A gearcraft item used from the bag ([`Registry::use_gearcraft_item`]) runs the effects
//! [`item_roots`] names: a Pureforged item (`item/consumable/gearcrafting/vault/<slot>`) its slot's
//! splitter, a crafted gearcraft consumable its recipe's field 19 (FACT: its own use is
//! `effects/emptyeffect`, so the tree is trvd's, ours); a crafted item whose own use runs an
//! effect is none of them (a mysticism potion's field 19 is its crafting payout). A Pureforged
//! item's use runs `effects/gearcrafting/progression/vault_bonus` too (FACT). The item goes and its
//! pieces come together, or nothing
//! changes: a 0x31C item is then answered `OnBlocked` (ours: officially it was probably used up for
//! nothing, INFERRED), a 0x10E item refused.
//!
//! The Gearcrafting progression's vault chances (FACT, the install's trees and their texts):
//! - a craft's `progression/gearcraft_anyrecipe` lists `lootbox_prog_01` to `_03`, each a leaf
//!   that needs its upgrade's tag `gearcrafting_lootbox_oncraft_<n>` (held upgrades' tags are the
//!   subject's, [`crate::progression::Held`]), whose own tag loot_tags.yaml rolls: +2 %, +1 % and
//!   +0.5 % a Vault (FACT text);
//! - a Lucky! open of a Vault (the Rare tier's piece, `vault_piece`) and a Pureforged item's use
//!   run `progression/vault_bonus` ([`VAULT_BONUS`]): its leaves need `gearcrafting_lootbox_lootbox_<n>`
//!   and give 1, 1 more and 2 more Vaults (FACT text);
//! - the upgrade `lootbox_dungeon_1` grants `progression/dungeon_listener`, whose 0x814 lists, for
//!   a chest tagged `lairchest` or `dungeonchest`, `lootbox_dungeon_01` to `_03` (FACT, its
//!   strings); the engine does not run a 0x814, so a broken chest's looter that holds it runs them
//!   (`dungeon_bonus`), the last two needing `gearcrafting_lootbox_dungeon_<n>`: +2 %, +1 % and
//!   +0.5 % for "1 or more" Vaults (FACT text; ours 1 or 2).
//!
//! The Gearcrafting level the trees test is the vault route's ([`VaultRoute`], loot.yaml's
//! `vault.route`), so a route's cap holds for the vault, its items and every enhancer twin alike.
//! A recipe's own requirement goes through `crate::requirements` as any recipe's, untouched.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    CONSUMABLE_COMPONENT, ClassGear, Condition, EffectDetail, ItemCatalog, ItemDef, RecipeBook,
    item_rarity, item_type, profession,
};
use serde::Deserialize;
use tracing::debug;

use crate::content::WorldContent;
use crate::crafting::PROFESSIONS;
use crate::effects::{in_band, pick_entry};
use crate::events::{EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::gear::Dice;
use crate::instance::Player;
use crate::inventory::{ContainerKind, Inventory, InventoryRefusal, InventoryUpdate, ItemData};
use crate::loot::ItemStack;
use crate::moves::{InventoryError, inventory_events, owner_and_others};
use crate::registry::Registry;

/// The Gearcrafting tier Shadeweaver, the third (FACT, `prefabs/professions/gearcrafting`; the
/// number INFERRED, as [`libretrv_content::tables::Professions::level`] counts the tiers reached).
pub const SHADEWEAVER: usize = 3;

/// The tag of a leaf that gives a piece, before its slot and rarity (FACT, the install's leaves).
const PIECE_TAG: &str = "item_lootbox_gearcrafting_vault_";

/// The field 25 of a crafted leaf, and of a vault leaf (FACT, the install's leaves).
const CRAFTED_TABLE: &str = "gearcrafting_crafted_";
const VAULT_TABLE: &str = "gearcrafting_vault_";

/// A Pureforged item's path before its slot's `KItemType` name (FACT, the install's eight
/// `item/consumable/gearcrafting/vault/<slot>`, whose use applies that slot's splitter).
const PUREFORGED: &str = "item/consumable/gearcrafting/vault/";

/// The tree a Lucky! Vault and a Pureforged item's use run for the Vaunted Vaulter upgrades
/// (FACT, the Pureforged items' use lists).
pub const VAULT_BONUS: &str = "effects/gearcrafting/progression/vault_bonus";

/// The effect the upgrade `lootbox_dungeon_1` grants (FACT, the gearcrafting progression).
pub const DUNGEON_LISTENER: &str = "effects/gearcrafting/progression/dungeon_listener";

/// The chest tags the dungeon listener hears and what it runs at one (FACT, its 0x814's
/// strings: three entries, each `lairchest` or `dungeonchest` and one effect).
const LISTENED: [&str; 2] = ["lairchest", "dungeonchest"];
const DUNGEON_ROOTS: [&str; 3] = [
    "effects/gearcrafting/progression/lootbox_dungeon_01",
    "effects/gearcrafting/progression/lootbox_dungeon_02",
    "effects/gearcrafting/progression/lootbox_dungeon_03",
];

/// The effect that does nothing: a crafted gearcraft consumable's own use (FACT, the install).
pub(crate) const EMPTY_EFFECT: &str = "effects/emptyeffect";

/// A leaf's field 27 before its `KItemType` name (FACT, the install's leaves).
const TYPE_TABLE: &str = "LootTable_";

/// The most lists and picks a walk goes down (ours: the install's trees are four deep).
const DEPTH: usize = 12;

/// The weapon types a vault's splitter is named after, its slots beside hat and face (FACT, the
/// install's `effects/gearcrafting/vault/weapon_*_chooser_splitter`).
const VAULT_WEAPONS: [i64; 6] = [
    item_type::WEAPON_PISTOL,
    item_type::WEAPON_BOW,
    item_type::WEAPON_STAFF,
    item_type::WEAPON_SPEAR,
    item_type::WEAPON_FIST,
    item_type::WEAPON_MELEE,
];

/// Which Gearcrafting tier the trees see (loot.yaml `vault.route`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VaultRoute {
    /// The player's own tier (the official route).
    #[default]
    Official,
    /// At most [`SHADEWEAVER`]: the vault's best is Shadow, and Radiant comes only from the
    /// Radiant gearcraft's Forged Radiant Soul.
    Souls,
}

impl VaultRoute {
    /// The Gearcrafting tier the trees see of a player at `tier`.
    #[must_use]
    pub fn gearcrafting_tier(self, tier: usize) -> usize {
        match self {
            Self::Official => tier,
            Self::Souls => tier.min(SHADEWEAVER),
        }
    }
}

/// `player`'s level in `of`, the tiers it reached
/// ([`libretrv_content::tables::Professions::level`]), Gearcrafting's through `route`.
pub(crate) fn level(content: &WorldContent, player: &Player, of: i64, route: VaultRoute) -> usize {
    let level = content.professions.level(of, player.crafting.skill(of));
    if of == profession::GEARCRAFTING {
        route.gearcrafting_tier(level)
    } else {
        level
    }
}

/// Whether a profession `level`, the tiers reached, lies in a condition's band of tiers
/// ([`in_band`]): the one reading of a `Profession` condition, the effect engine's and a
/// gearcraft's.
pub(crate) fn in_level_band(mode: i64, low: f32, high: f32, level: usize) -> bool {
    in_band(
        mode,
        low,
        high,
        f32::from(u16::try_from(level).unwrap_or(u16::MAX)),
    )
}

/// Who a gearcraft's effects are rolled for (module docs). `Subject::of` builds it through the
/// vault route; one built by hand, as the tests' are, takes its Gearcrafting level as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// Its active class, the client's number of it (knight 0 to solarion 17).
    pub class: i64,
    /// Its power rank, stat 25 (FACT `FUN_1408146d0`).
    pub power_rank: i64,
    /// Its level in each profession, by [`profession`] value from 0.
    pub professions: [usize; PROFESSIONS],
    /// The tags it holds, its effects', its bar items' and its held upgrades'
    /// ([`crate::progression::Held`]), in small letters.
    pub tags: BTreeSet<String>,
}

impl Subject {
    /// `session`'s player as it stands, its Gearcrafting level through `route`; `None` when it
    /// is in no world.
    pub(crate) fn of(registry: &Registry, session: SessionId, route: VaultRoute) -> Option<Self> {
        let (_, instance) = registry.located(session).ok()?;
        let player = instance.player_state(session)?;
        let content = registry.content();
        let effects = instance.sim.effects.on(player.entity);
        let bar = player
            .bar
            .iter()
            .filter_map(|path| content.abilities.get(path));
        let tags = effects
            .flat_map(|effect| &effect.tags)
            .chain(bar.flat_map(|item| &item.tags))
            .chain(&player.held.tags)
            .map(|tag| tag.to_ascii_lowercase());
        let of = |at: usize| i64::try_from(at).map_or(0, |of| level(content, player, of, route));
        Some(Self {
            class: i64::try_from(registry.class_block(player.class)).unwrap_or(-1),
            power_rank: player.stats.power_rank(),
            professions: std::array::from_fn(of),
            tags: tags.collect(),
        })
    }

    /// Whether it meets `condition`: a power rank or profession band, as the effect engine reads
    /// one, an active class, tags it holds, and `setnone`, `setall` and `none` over those; any
    /// other condition does not hold.
    #[must_use]
    pub fn meets(&self, condition: &Condition) -> bool {
        match condition {
            Condition::PowerRank { low, high, mode } => {
                in_band(*mode, *low, *high, self.power_rank)
            }
            Condition::ActiveClass(classes) => classes.contains(&self.class),
            Condition::Profession {
                profession,
                low,
                high,
                mode,
            } => {
                let at = usize::try_from(*profession).ok();
                let level = at.and_then(|at| self.professions.get(at)).copied();
                level.is_some_and(|level| in_level_band(*mode, *low, *high, level))
            }
            Condition::Tags(tags) => {
                (tags.iter()).all(|tag| self.tags.contains(&tag.to_ascii_lowercase()))
            }
            // Fails closed over a condition not read, as the effect engine's.
            Condition::SetNone(inner) => {
                (inner.iter()).all(|inner| inner.is_read() && !self.meets(inner))
            }
            Condition::SetAll(inner) => inner.iter().all(|inner| self.meets(inner)),
            Condition::Always => true,
            _ => false,
        }
    }
}

/// What a gearcraft's effects give (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// One piece of `item_type` at `rarity` and `stars`.
    Piece {
        /// Its `KItemType`.
        item_type: i64,
        /// Its `KItemRarity`.
        rarity: i64,
        /// Its stars, its level.
        stars: i64,
    },
    /// A loot tag, rolled from loot_tags.yaml.
    Tag(String),
}

/// What the effects `roots` give `subject`, their picks drawn from `seed` (module docs).
#[must_use]
pub fn resolve(
    roots: &[String],
    subject: &Subject,
    content: &WorldContent,
    seed: u64,
) -> Vec<Outcome> {
    let mut dice = Dice(seed);
    let mut outcomes = Vec::new();
    for root in roots {
        walk(root, subject, content, &mut dice, &mut outcomes, 0);
    }
    outcomes
}

/// The effect `path`'s outcomes into `outcomes` when `subject` meets its requirements.
fn walk(
    path: &str,
    subject: &Subject,
    content: &WorldContent,
    dice: &mut Dice,
    outcomes: &mut Vec<Outcome>,
    depth: usize,
) {
    let Some(prefab) = content.prefabs.get(path).filter(|_| depth < DEPTH) else {
        return;
    };
    let mut conditions = prefab.requirements.iter().flat_map(|r| &r.conditions);
    if !conditions.all(|condition| subject.meets(condition)) {
        return;
    }
    match prefab.effect.as_ref().map(|effect| &effect.detail) {
        Some(EffectDetail::Apply(list)) => {
            for child in &list.effects {
                walk(child, subject, content, dice, outcomes, depth + 1);
            }
        }
        Some(EffectDetail::Random(random)) => {
            if let Some(entry) = pick_entry(random, dice.unit()) {
                walk(entry, subject, content, dice, outcomes, depth + 1);
            }
        }
        Some(EffectDetail::Drop(drop)) => {
            let gear = &content.data.loot().gear;
            let stars = if drop.table.starts_with(CRAFTED_TABLE) {
                Some(gear.crafted_stars)
            } else if drop.table.starts_with(VAULT_TABLE) {
                Some(gear.vault_stars)
            } else {
                None
            };
            let kind = drop.item_type.strip_prefix(TYPE_TABLE).and_then(named_type);
            for tag in &prefab.tags {
                let piece = stars.zip(kind).zip(piece_rarity(tag));
                outcomes.push(match piece {
                    Some(((stars, item_type), rarity)) => Outcome::Piece {
                        item_type,
                        rarity,
                        stars,
                    },
                    None => Outcome::Tag(tag.clone()),
                });
            }
        }
        _ => {}
    }
}

/// The `KItemType` named `name` (ASCII case ignored).
fn named_type(name: &str) -> Option<i64> {
    let mut all = item_type::ALL.iter();
    all.find(|(_, own)| own.eq_ignore_ascii_case(name))
        .map(|(value, _)| *value)
}

/// The rarity a piece tag names (module docs): its last word, or its last two run together
/// (`radiant_5` for Radiant5), as a `KItemRarity` from Uncommon to Crystal5.
fn piece_rarity(tag: &str) -> Option<i64> {
    let head = tag.get(..PIECE_TAG.len())?;
    if !head.eq_ignore_ascii_case(PIECE_TAG) {
        return None;
    }
    let words: Vec<&str> = tag[PIECE_TAG.len()..].rsplitn(3, '_').collect();
    let last = *words.first()?;
    let name = match words.get(1) {
        Some(word) if last.bytes().all(|b| b.is_ascii_digit()) => format!("{word}{last}"),
        _ => last.to_owned(),
    };
    let mut all = item_rarity::ALL.iter();
    let found = all.find(|(_, own)| own.eq_ignore_ascii_case(&name));
    let rarity = found.map(|(value, _)| *value)?;
    (item_rarity::UNCOMMON..=item_rarity::CRYSTAL5)
        .contains(&rarity)
        .then_some(rarity)
}

/// What one item of a gearcraft whose effects are `roots` gives `subject`, whose active class
/// wears by `gear`, drawn from `seed`: its pieces ([`crate::drops::piece`]) and what its other
/// tags roll ([`crate::loot_tags::LootTags::roll`]).
pub(crate) fn made(
    content: &WorldContent,
    roots: &[String],
    (subject, gear): (&Subject, Option<&ClassGear>),
    seed: u64,
) -> (Vec<ItemStack>, Vec<ItemStack>) {
    let mut pieces = Vec::new();
    let mut tags = Vec::new();
    for (turn, outcome) in (0u64..).zip(resolve(roots, subject, content, seed)) {
        let seed = crate::worldgen::mix(seed.wrapping_add(turn + 1));
        match outcome {
            Outcome::Piece {
                item_type,
                rarity,
                stars,
            } => {
                let wears = |def: &ItemDef| {
                    def.item_type == item_type
                        && crate::gear::check(def, &ItemData::Plain, gear, subject.class, u32::MAX)
                            .is_ok()
                };
                let def = content.pick_piece_of(wears, seed);
                let made = def.and_then(|def| {
                    let from = crate::drops::LookFrom::Crafted;
                    crate::drops::piece(content, def, (rarity, stars), from, seed.rotate_left(17))
                });
                pieces.extend(made);
            }
            Outcome::Tag(tag) => tags.push(tag),
        }
    }
    // A craft's leaves roll at no difficulty and no zone: their rows name neither.
    let at = crate::loot_tags::RollAt::new(0, 0);
    let rolled = content.loot_tags.roll(&tags, at, seed, content);
    (pieces, rolled.items)
}

/// What the Vaunted Vaulter upgrades give `subject` at a Lucky! Vault or a Pureforged item's use
/// ([`VAULT_BONUS`]), drawn from `seed`: the Vaults its leaves' tags roll.
pub(crate) fn vault_bonus(content: &WorldContent, subject: &Subject, seed: u64) -> Vec<ItemStack> {
    made(content, &[VAULT_BONUS.to_owned()], (subject, None), seed).1
}

/// What a chest tagged `tags` gives `subject` by the dungeon listener ([`DUNGEON_LISTENER`]) of
/// `held` effects, drawn from `seed`: nothing without it or for another chest.
pub(crate) fn dungeon_bonus(
    content: &WorldContent,
    (subject, held): (&Subject, &BTreeSet<String>),
    tags: &[String],
    seed: u64,
) -> Vec<ItemStack> {
    let heard = tags
        .iter()
        .any(|tag| LISTENED.iter().any(|own| tag.eq_ignore_ascii_case(own)));
    if !heard || !held.contains(DUNGEON_LISTENER) {
        return Vec::new();
    }
    let roots = DUNGEON_ROOTS.map(str::to_owned);
    made(content, &roots, (subject, None), seed).1
}

/// The vault splitter of the slot of item type `slot`:
/// `effects/gearcrafting/vault/<its KItemType name>_chooser_splitter`.
fn splitter(slot: i64) -> Option<String> {
    let name = item_type::name(slot)?.to_ascii_lowercase();
    Some(format!(
        "effects/gearcrafting/vault/{name}_chooser_splitter"
    ))
}

/// The item types a vault splitter is named after: hat, face and each weapon's.
fn vault_slots() -> impl Iterator<Item = i64> {
    [item_type::HAT, item_type::FACE]
        .into_iter()
        .chain(VAULT_WEAPONS)
}

/// Every vault splitter ([`vault_slots`]), which the world's prefabs load.
pub(crate) fn splitters() -> impl Iterator<Item = String> {
    vault_slots().filter_map(splitter)
}

/// The effects a use of the item at `path` runs (module docs): a Pureforged item's, its slot's
/// vault splitter; a crafted gearcraft consumable's, the field 19 of the recipe that makes it;
/// `None` for any other item, and for an item of `items` whose own use runs an effect
/// (`EMPTY_EFFECT` aside), which that use does instead: a mysticism potion's recipe completes
/// with its crafting payout (FACT, the install).
#[must_use]
pub fn item_roots(recipes: &RecipeBook, items: &ItemCatalog, path: &str) -> Option<Vec<String>> {
    let lower = path.to_ascii_lowercase();
    if let Some(slot) = lower.strip_prefix(PUREFORGED) {
        let slot = named_type(slot).filter(|slot| vault_slots().any(|own| own == *slot))?;
        return splitter(slot).map(|splitter| vec![splitter]);
    }
    let own_use =
        |def: &ItemDef| (def.spawns.iter()).any(|spawn| !spawn.eq_ignore_ascii_case(EMPTY_EFFECT));
    if items.get(path).is_some_and(own_use) {
        return None;
    }
    recipes
        .completing(&lower)
        .map(|recipe| recipe.completion.clone())
}

/// A Gearcrafter's Vault's Lucky! piece for `subject`, whose active class wears by `gear`, drawn
/// from `seed`: a slot evenly among hat, face and the class's weapon types (ours), then the first
/// piece its splitter gives ([`made`]), the next slot's when it gives none, and so round; `None`
/// when no slot's gives one.
pub(crate) fn vault_piece(
    content: &WorldContent,
    (subject, gear): (&Subject, Option<&ClassGear>),
    seed: u64,
) -> Option<ItemStack> {
    let weapons = gear.into_iter().flat_map(|gear| &gear.item_types);
    let weapons = weapons.filter(|kind| VAULT_WEAPONS.contains(kind)).copied();
    let mut slots: Vec<i64> = [item_type::HAT, item_type::FACE]
        .into_iter()
        .chain(weapons)
        .collect();
    let first = Dice(seed).below(i64::try_from(slots.len()).ok()?);
    slots.rotate_left(usize::try_from(first).ok()?);
    slots.into_iter().find_map(|slot| {
        let roots = [splitter(slot)?];
        let seed = crate::worldgen::mix(seed);
        let (pieces, _) = made(content, &roots, (subject, gear), seed);
        pieces.into_iter().next()
    })
}

/// `inventory` with one item of `bag` at `at` taken and `pieces` added, made at the wall time
/// `wall`: what it changed.
fn swapped(
    inventory: &mut Inventory,
    (bag, at): (ContainerKind, usize),
    pieces: &[ItemStack],
    (items, ids, wall): (&ItemCatalog, &EntityIds, i64),
) -> Result<InventoryUpdate, InventoryRefusal> {
    let mut update = inventory.take(bag, at, 1)?;
    for piece in pieces {
        update.merge(inventory.add(piece, items, ids, wall)?);
    }
    Ok(update)
}

impl Registry {
    /// The effects `session`'s player's use of its gearcraft item `item` runs ([`item_roots`]);
    /// `None` when it holds no such item where a use may take it
    /// ([`crate::inventory::Inventory::usable`]).
    #[must_use]
    pub fn gearcraft_of(&self, session: SessionId, item: i64) -> Option<Vec<String>> {
        let id = EntityId(u64::try_from(item).ok()?);
        let (_, _, slot) = self.player(session)?.inventory.usable(id)?;
        let content = self.content();
        item_roots(&content.recipes, &content.items, &slot.item.prefab)
    }

    /// `session`'s player's use at `now` of its gearcraft item `item` (module docs), its pieces
    /// drawn from `seed` for the player as it stands, through the vault route
    /// (`Subject::of`): one item taken and every piece added, or nothing changed.
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`]; [`InventoryRefusal::NoItem`] when it holds no such item, or
    /// a use of an item without 0x31C gives nothing.
    pub fn use_gearcraft_item(
        &mut self,
        session: SessionId,
        item: i64,
        seed: u64,
        now: Instant,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let (content, ids) = (Arc::clone(self.content()), self.entity_ids().clone());
        let roots = self
            .gearcraft_of(session, item)
            .ok_or(InventoryRefusal::NoItem)?;
        let subject = Subject::of(self, session, content.data.vault_route());
        let subject = subject.ok_or(InventoryError::NotInWorld)?;
        let wearer = self
            .wearer(session)
            .map_err(|_| InventoryError::NotInWorld)?;
        let (mut pieces, _) = made(&content, &roots, (&subject, wearer.gear.as_ref()), seed);
        let wall = self.wall_ms(now);
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let used = EntityId(u64::try_from(item).unwrap_or_default());
        let (bag, at, slot) = player
            .inventory
            .usable(used)
            .ok_or(InventoryRefusal::NoItem)?;
        let path = slot.item.prefab.clone();
        let consumable = content
            .items
            .get(&path)
            .is_some_and(|def| def.has(CONSUMABLE_COMPONENT));
        // The tags a craft's tree rolls are the craft's, rolled when it was made (ours); a
        // Pureforged item's Vault bonus comes with its pieces.
        let pureforged = path.to_ascii_lowercase().starts_with(PUREFORGED);
        if pureforged && !pieces.is_empty() {
            pieces.extend(vault_bonus(&content, &subject, seed.rotate_left(23)));
        }
        let mut tried = player.inventory.clone();
        let given = (!pieces.is_empty())
            .then(|| swapped(&mut tried, (bag, at), &pieces, (&content.items, &ids, wall)).ok())
            .flatten();
        let pieces = pieces.len();
        debug!(prefab = %path, pieces, given = given.is_some(), "a gearcraft item used");
        let (entity, account) = (player.entity, player.account);
        let container = bag.index();
        let Some(update) = given else {
            if !consumable {
                return Err(InventoryRefusal::NoItem.into());
            }
            let blocked = WorldEvent::ConsumableBlocked {
                player: entity,
                container,
                item: used,
                applied: false,
                reason: String::new(),
            };
            return Ok(vec![Outgoing::new(session, blocked)]);
        };
        let others = self.located(session).map_or_else(
            |_| Vec::new(),
            |(_, instance)| instance.sessions().filter(|&to| to != session).collect(),
        );
        let player = self.player_mut(session).ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        if !consumable {
            return Ok(inventory_events(session, entity, update, others));
        }
        let shown = update.for_others();
        let consumed = WorldEvent::ConsumableUsed {
            player: entity,
            container,
            item: used,
            path,
            update,
        };
        Ok(owner_and_others(session, consumed, entity, shown, others))
    }
}
