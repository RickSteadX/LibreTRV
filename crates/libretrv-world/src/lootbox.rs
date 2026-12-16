//! Lockboxes: an item with 0x1E2 ([`Lockbox`]) whose use opens the client's
//! LOOT BOX window, each click of which sends `Upgrade (int rule kind)` for one open (FACT;
//! OBSERVED 44 of 44). The install gives each box its rules and one loot tag per tier; the tables
//! behind the tags were the server's, and trvd's are data/lootboxes.yaml's ([`LootboxData`]),
//! checked against the item catalog at load ([`LootboxBook::load`]).
//!
//! An open ([`Registry::open_box`]) takes the box's first rule of the kind asked (FACT, the client
//! finds a rule by its kind), refused with nothing changed ([`WorldEvent::LockboxRefused`]) unless
//! the player holds its costs and has room; else it draws a tier, a row ([`Row`]) and its reward
//! ([`WorldEvent::LockboxOpened`]). Free opens fill the Karma bar ([`Karma`],
//! [`LOCKBOX_KARMA_BAR`]). Ring boxes ([`Registry::use_ring_box`], [`RingRule`]), donations
//! (`donation`), recipe stashes ([`draw_evenly`]), piñatas ([`thrown_creatures`],
//! [`PinataRule`]) and an effect tag's rolls ([`LootboxBook::roll_tag`]) are here too.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use libretrv_content::tables::{
    AbilityUses, Appearance, ClassGear, EffectDetail, GemTiers, ItemCatalog, ItemDef, Lockbox,
    Prefab, Prefabs, UnlockRule, UseKind, lockbox_rule, rarity_tag,
};
use serde::Deserialize;
use tracing::{debug, info, warn};

use crate::data::DataError;
use crate::events::{EntityId, EntityIds, Outgoing, SessionId, WorldEvent};
use crate::gear::Dice;
use crate::gearcraft::Subject;
use crate::gems::{GemChoice, GemElement, GemName, GemSpec};
use crate::geom::Position;
use crate::inventory::{ContainerKind, Inventory, InventoryRefusal, InventoryUpdate, ItemData};
use crate::loot::{ItemStack, LootCube};
use crate::loot_tags::Drawn;
use crate::moves::{InventoryError, inventory_events};
use crate::registry::Registry;
use crate::{WorldContent, ability_entities};

/// Whether a use of `def` gives what its drop names (`donation`), its begin then served: its
/// use (0x10E) puts on a drop (0x1D4 with its 0x4E). FACT the install: the donations, the weekly
/// and daily boxes, the beacons and 15 other items (`item/consumable/donation/*`, the Depths'
/// weekly net boxes among them).
#[must_use]
pub fn donated(prefabs: &Prefabs, def: &ItemDef) -> bool {
    let effects = def
        .use_effects
        .iter()
        .filter_map(|effect| prefabs.get(effect));
    let mut drops = effects.filter_map(|prefab| prefab.effect.as_ref());
    drops.any(|effect| matches!(effect.detail, EffectDetail::Drop(_)))
}

/// What a use of the item `prefab` gives, drawn from `seed`, when its use (0x10E) puts on a drop
/// (0x1D4 with its 0x4E): f0 of the drop's f5 item, else the first stack data/loot_tags.yaml gives
/// its 0xD4 tag (FACT the install: the Nautical Assembler's donations,
/// `item_consumable_donation_auto_fishing_progression_coin` and its siblings; the weekly net
/// boxes, `item_lootbox_weekly_fishing_net`); `None` for any other item or a tag the file lacks,
/// whose use is refused and keeps the item.
pub(crate) fn donation(content: &WorldContent, prefab: &str, seed: u64) -> Option<ItemStack> {
    let def = content.items.get(prefab)?;
    def.use_effects.iter().find_map(|effect| {
        let prefab = content.prefabs.get(effect)?;
        let Some(EffectDetail::Drop(drop)) = prefab.effect.as_ref().map(|effect| &effect.detail)
        else {
            return None;
        };
        if !drop.item.is_empty() && drop.count > 0 {
            return Some(ItemStack::new(drop.item.clone(), drop.count));
        }
        let at = crate::loot_tags::RollAt::new(0, 0);
        let drawn = crate::loot_tags::LootTags::builtin().roll(&prefab.tags, at, seed, content);
        drawn.items.into_iter().next()
    })
}

/// A percent's weight in a draw, so that the smallest source row, 0.00012 %, still weighs.
const WEIGHT_PER_PERCENT: f64 = 1_000_000.0;

/// How many rows one draw follows: past them it finds nothing, a loop of `table:` rows.
const NESTING: usize = 4;

/// The quality the answer gives a made gem or piece (OBSERVED 2 on 3 of 3 gems; ours for a piece).
const GENERATED_QUALITY: i64 = 2;

/// The start of the gem boxes' tags ([`GemTierRule`]; FACT, the install's).
const GEM_TAGS: &str = "lockbox_gems_";

/// The start of the ring boxes' tags ([`RingRule`]; FACT, the install's).
const RING_TAGS: &str = "ring";

/// The karma bar of a box with a Karma rule, which the window draws and the rule tests (FACT, the
/// constant at `0x141358b80`); DOC-OFFICIAL "a guaranteed rare result every 70 boxes".
pub const LOCKBOX_KARMA_BAR: i64 = 70;

/// A player's lockbox karma: each box's count by its path, its own 0x2A4 entries (FACT,
/// `FUN_1406ec090`).
pub type Karma = BTreeMap<String, i64>;

/// One of `of`, each as likely, drawn with `seed`: a recipe stash's pick among the recipes of its
/// groups its player lacks (FACT, the install's odds string gives each group
/// the share of its size); `None` when it is empty.
#[must_use]
pub fn draw_evenly<T>(of: &[T], seed: u64) -> Option<&T> {
    Dice(seed).pick(of)
}

/// data/lootboxes.yaml, read: the tables behind the lockboxes' loot tags, each naming its source.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootboxData {
    /// The tiers' shares, percents, where a rule reaches more than one.
    pub split: Tiers<f64>,
    /// The amounts of the rows that give none.
    pub amounts: Amounts,
    /// The tables, by the loot tag that names them.
    pub tables: BTreeMap<String, Table>,
    /// The rule that makes the gem boxes' tables from their tags.
    #[serde(default)]
    pub gem_tiers: GemTierRule,
    /// The tables made at load of every item a tag of theirs marks, one of each alike
    /// ([`TaggedTable`]), by the loot tag that names them; a table of the file's of that name
    /// wins.
    #[serde(default)]
    pub tagged: BTreeMap<String, TaggedTable>,
    /// The rule that makes the ring boxes' rings from their tags.
    #[serde(default)]
    pub rings: RingRule,
    /// The piñatas' rolls.
    #[serde(default)]
    pub pinatas: PinataRule,
    /// The loot rolls of an effect's 0xD4 tag that is no piñata's, by tag
    /// ([`LootboxBook::roll_tag`]): each row its own roll, as a piñata's.
    #[serde(default)]
    pub rolls: BTreeMap<String, Vec<Row>>,
}

/// A table of every item of the catalog whose tags hold `tag`, each one of them at a weight of 1
/// (the title boxes': `lockbox_titles_rare` of the items tagged `lootbox_title_rare`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaggedTable {
    /// Its source.
    pub src: Source,
    /// The item tag.
    pub tag: String,
    /// The items left out, by path.
    #[serde(default)]
    pub except: Vec<String>,
}

impl TaggedTable {
    /// The table of `items` it makes; `None` when no item holds its tag.
    fn table(&self, items: &ItemCatalog) -> Option<Table> {
        let tagged = (items.items.iter())
            .filter(|def| def.tags.contains(&self.tag) && !self.except.contains(&def.path));
        let rows: Vec<Row> = tagged
            .map(|def| Row {
                p: 1.0,
                item: Some(def.path.clone()),
                ..Row::default()
            })
            .collect();
        (!rows.is_empty()).then_some(Table {
            src: self.src,
            rows,
        })
    }
}

/// The piñatas' loot: up to `others` of the other players within its creature's 0x4E f19
/// (loot.yaml's `near.reach` for one with none) and a broken piñata's thrower each roll the
/// `anyone` rows of its creature's first tag the rule names, the thrower its `thrower` rows too, a
/// throw of an item the tag does not list being cancelled. Each row is its own roll: its `p` a percent chance, then its item,
/// piece or one row of its table by weight, of the drawn row's `n`, else the roll's, else one.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinataRule {
    /// The rule's source.
    pub src: Source,
    /// How many of the other players roll.
    pub others: usize,
    /// Each tag's rolls.
    pub tags: BTreeMap<String, PinataRolls>,
}

/// One piñata's rolls.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinataRolls {
    /// Their source.
    pub src: Source,
    /// The bag items whose throws drop them; another item's throw of the creature is cancelled.
    pub items: Vec<String>,
    /// Every player's.
    pub anyone: Vec<Row>,
    /// The thrower's own.
    #[serde(default)]
    pub thrower: Vec<Row>,
    /// Every player's too, of a piñata whose creature also carries the tag with `_hat` after it
    /// (the eight hatted Bobble Pods).
    #[serde(default)]
    pub hatted: Vec<Row>,
}

/// A piñata born of a throw: its thrower, its creature's tag ([`LootboxBook::pinata_tag`]),
/// whether the creature also carries the tag's `_hat` ([`PinataRolls::hatted`]) and how near the
/// other players stand to roll, its creature's 0x4E f19 (FACT 45 on `npc/pinata_prestige`;
/// INFERRED pinatas §5.2, loot at 20 to 30 blocks, none at 48), loot.yaml's `near.reach` for one
/// with no 0x4E.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pinata {
    pub(crate) thrower: SessionId,
    pub(crate) tag: String,
    pub(crate) hatted: bool,
    pub(crate) reach: Option<f32>,
}

/// The ring boxes' rings: a box whose use spawns an entity of the tag
/// `ring<Rarity><Stat>` of a rarity word the rule names gives a generated ring of the stat's item
/// type ([`crate::gear::generated_ring`]), rolled at the rule's level at the word's rarity, else
/// at the box's own. Its look is the word's blueprint, and its names
/// `$prefabs_loot_<item type>_<n>_<quality>_name` and `_desc`, n the word's `name` plus its
/// rarity's level less one, the quality drawn alike.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RingRule {
    /// The rule's source.
    pub src: Source,
    /// Every ring's level.
    pub level: i64,
    /// The names' qualities.
    pub qualities: Vec<String>,
    /// The item type of each stat word's rings.
    pub stats: BTreeMap<String, i64>,
    /// Each rarity word's rings.
    pub rarities: BTreeMap<String, RingRarity>,
}

/// A rarity word's rings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RingRarity {
    /// Its source.
    pub src: Source,
    /// Their names' n at their rarity's level 1.
    pub name: i64,
    /// Their blueprint, `{stat}` the stat word in lower case and `{level}` their rarity's level.
    pub blueprint: String,
    /// Their rarity, when not their box's.
    #[serde(default)]
    pub rarity: Option<i64>,
}

/// The gem boxes' tables, made at load from each tag `lockbox_gems_<colour>_tier<N>[_<M>_Mix]
/// [_nodust]` of a colour it names that the file has no table of: a plain
/// gem of 0x2D2 tier N, or N or M alike, of each of the colour's elements; without `_nodust`
/// each element's dust too, `dust`'s amount for tier N, and its sparks from the
/// colour's `sparks` tier on. The gems take `split.gem` of the weight, the dust and the sparks
/// `split.dust`, each row of a share alike. A tier with no plain gem of an element takes its
/// concentrated gems ([`GemRow::concentrated`]); one with neither gets no table.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GemTierRule {
    /// The tables' source.
    pub src: Source,
    /// The gems' share and the dust's.
    pub split: GemSplit,
    /// A dust row's amount by the tag's tier N, the row of the highest tier at or below it; the
    /// material default ([`Amounts`]) below every row.
    pub dust: BTreeMap<i64, u32>,
    /// Each element's dust and sparks.
    pub elements: BTreeMap<GemElement, Dusts>,
    /// The tags' colours, by the word the tags name them by.
    pub colours: BTreeMap<String, Colour>,
}

/// [`GemTierRule::split`]: the weights of a gem box's gems and of its dust and sparks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GemSplit {
    /// The gems'.
    pub gem: f64,
    /// The dust's and the sparks'.
    pub dust: f64,
}

/// An element's dust and sparks, their items.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dusts {
    /// The dust.
    pub dust: String,
    /// The sparks.
    pub sparks: String,
}

/// A gem box tag's colour.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colour {
    /// Its elements.
    pub elements: Vec<GemElement>,
    /// The lowest tier N whose tags give sparks.
    pub sparks: i64,
}

/// Where a figure comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING-KEBAB-CASE")]
pub enum Source {
    /// The exe or the install.
    Fact,
    /// The goldens.
    Observed,
    /// The odds document, its OFFICIAL tables.
    DocOfficial,
    /// The odds document, COMMUNITY.
    DocCommunity,
    /// The odds document, ESTIMATE.
    DocEstimate,
    /// A wiki page.
    Wiki,
    /// Read from what the sources say.
    Inferred,
    /// trvd's own choice.
    #[default]
    #[serde(rename = "ours")]
    Ours,
}

/// A figure for each tier.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tiers<T> {
    /// Its source, when not its parent's.
    #[serde(default)]
    pub src: Option<Source>,
    /// Tier 0's.
    pub common: T,
    /// Tier 1's.
    pub uncommon: T,
    /// Tier 2's.
    pub rare: T,
}

impl<T> Tiers<T> {
    /// Tier `tier`'s.
    fn of(&self, tier: i64) -> Option<&T> {
        match tier {
            0 => Some(&self.common),
            1 => Some(&self.uncommon),
            2 => Some(&self.rare),
            _ => None,
        }
    }
}

/// The amounts, lowest and highest, of the rows that give none (the defaults by kind and
/// tier, ours).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Amounts {
    /// Their source.
    pub src: Source,
    /// A material's: a stackable item, neither a lockbox nor a collectable's unlock (0x1BE), of the
    /// category Crafting, Currency or Geode (FACT, 0x62 field 2).
    pub material: Tiers<[u32; 2]>,
    /// An item's own, over a material's.
    #[serde(default)]
    pub items: BTreeMap<String, Tiers<[u32; 2]>>,
    /// Any other item's.
    pub other: [u32; 2],
}

impl Amounts {
    /// The amount of `def` at `tier`.
    fn of(&self, def: &ItemDef, tier: i64) -> [u32; 2] {
        let material = def.stackable
            && def.lockbox.is_none()
            && def.collection.is_none()
            && ["Crafting", "Currency", "Geode"].contains(&def.category.as_str());
        let tiers = self.items.get(&def.path);
        let tiers = tiers.or_else(|| material.then_some(&self.material));
        tiers
            .and_then(|tiers| tiers.of(tier))
            .copied()
            .unwrap_or(self.other)
    }
}

/// One table: the rows a tier of a box draws one of.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// Its source.
    pub src: Source,
    /// Its rows.
    pub rows: Vec<Row>,
}

/// One row of a table: an item, a gem, a piece or another table.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// Its weight within the table: a percent as its source writes it.
    pub p: f64,
    /// The item it gives, a stack of it.
    #[serde(default)]
    pub item: Option<String>,
    /// The gem it gives one of, made.
    #[serde(default)]
    pub gem: Option<GemRow>,
    /// The piece it gives, rolled.
    #[serde(default)]
    pub gear: Option<GearRow>,
    /// The table it draws from in turn.
    #[serde(default)]
    pub table: Option<String>,
    /// The item of the opener's active class it gives a stack of: the path with `{class}` its
    /// class's key (`item/currency/prestige/{class}`, a Primal Loop); nothing in a piñata's roll.
    #[serde(default)]
    pub class_item: Option<String>,
    /// How many, lowest and highest; the defaults ([`Amounts`]) when left out.
    #[serde(default)]
    pub n: Option<[u32; 2]>,
    /// The step its `n` goes up by from its lowest (1 when left out): the Neon City Scrap Case's
    /// "in increments of 100" (WIKI). One that does not reach the highest is left out at load.
    #[serde(default)]
    pub step: Option<u32>,
    /// Its source, when not its table's.
    #[serde(default)]
    pub src: Option<Source>,
    /// A roll's row only ([`PinataRule`], [`LootboxData::rolls`]): what it gives falls as stacks
    /// of one (OBSERVED pinatas §6.3: the Primal Paragon thrower's "2 Mount" as two cubes of 1).
    #[serde(default)]
    pub apart: bool,
}

impl Row {
    /// Whether its `step`, if any, is above 0 and goes from its `n`'s lowest to its highest.
    fn steps_fit(&self) -> bool {
        self.step.is_none_or(|step| {
            let span = self
                .n
                .and_then(|[lowest, highest]| highest.checked_sub(lowest));
            step > 0 && span.is_some_and(|span| span % step == 0)
        })
    }

    /// The tables it may draw from in turn: its `table`, and its vault's `otherwise`.
    fn tables(&self) -> impl Iterator<Item = &String> {
        let otherwise = self.gear.as_ref().and_then(|gear| gear.otherwise.as_ref());
        self.table.iter().chain(otherwise)
    }
}

/// A `gem` row's gems: the install's of its element, size, rarity and tier, one drawn as an
/// admin's gem is, its element, then its ability, then its prefab.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GemRow {
    /// The element; any when left out.
    #[serde(default)]
    pub element: Option<GemElement>,
    /// Empowered (`item/gem/large`) or plain.
    pub empowered: bool,
    /// The rarity's word, the first of the tag the game matches it by ([`rarity_tag`]): Radiant,
    /// Stellar, Crystal or Mystic for an empowered gem; any when left out.
    #[serde(default)]
    pub rarity: Option<String>,
    /// The tier, 0x2D2 field 0; any when left out.
    #[serde(default)]
    pub tier: Option<i64>,
    /// A plain gem's concentrated forms (`<colour>_t<n>_concat<k>`) in place of the plain ones:
    /// the gem tier rule's for a tier no plain gem is of (the cosmic 49 to 52, ours).
    #[serde(default)]
    pub concentrated: bool,
}

/// A `gear` row's piece: a gear prefab at its own rarity and level 0, its rolls at 0 when blank,
/// or the Gearcrafter's Vault's Lucky! piece for the opener (`gearcraft::vault_piece`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GearRow {
    /// The prefab.
    #[serde(default)]
    pub item: Option<String>,
    /// Whether the prefab's piece holds its rolls at 0, at every level (OBSERVED: the Radiant
    /// Corona from a Radiant Cache).
    #[serde(default)]
    pub blank: bool,
    /// Instead the vault's piece: by the opener's class, power rank and Gearcrafting tier at the
    /// open, through loot.yaml's vault route.
    #[serde(default)]
    pub vault: bool,
    /// The table drawn instead when the vault gives the opener no piece, so the open still gives
    /// something (ours).
    #[serde(default)]
    pub otherwise: Option<String>,
}

/// Who opens a box, for a vault piece: as the gearcraft trees see it, and what its active class
/// wears; and its active class's key, for a class item ([`Row::class_item`]).
struct Opener {
    subject: Option<Subject>,
    gear: Option<ClassGear>,
    class: Option<String>,
    /// A table drawn as one item instead ([`crate::Registry::set_featured`]).
    featured: Option<(String, String)>,
}

impl Opener {
    /// The row a `table:` row to `name` becomes: one of the featured item, for its table.
    fn featured(&self, name: &str) -> Option<Row> {
        let (_, item) = self.featured.as_ref().filter(|(table, _)| table == name)?;
        Some(Row {
            p: 1.0,
            item: Some(item.clone()),
            n: Some([1, 1]),
            ..Row::default()
        })
    }
}

/// What an open gives, as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reward {
    /// The item.
    pub prefab: String,
    /// How many.
    pub count: u32,
    /// The tier drawn, 0 common to 2 rare.
    pub tier: i64,
    /// The item's rarity, a made piece's own ([`crate::gear::effective_rarity`]).
    pub rarity: i64,
    /// Its quality, 0 but for a made gem or piece.
    pub quality: i64,
}

const LOOTBOXES_YAML: &str = include_str!("../../../data/lootboxes.yaml");

impl LootboxData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the lockbox tests read it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<LootboxData> =
            LazyLock::new(|| LootboxData::parse(LOOTBOXES_YAML).expect("built-in lootbox data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        serde_norway::from_str(text).map_err(|error| DataError(format!("lootboxes.yaml: {error}")))
    }
}

/// The tables of [`LootboxData`] an install's items fill ([`LootboxBook::load`]); empty by
/// default, when every box is refused.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LootboxBook {
    data: LootboxData,
}

impl LootboxBook {
    /// `data`'s tables checked against `items` and the gem tiers' `records`,
    /// its gem tier rule's tables joining the file's: a row of no weight, that gives nothing or
    /// names no table, is left out with a warning, as is an item's amount one slot does not hold;
    /// a table a row's leaving empties is dropped with the rows that draw from it, and a table no
    /// box's tag and no row names is warned of; one line says how many boxes open.
    #[must_use]
    pub fn load(items: &ItemCatalog, records: &GemTiers, data: &LootboxData) -> Self {
        let mut tables = data.tables.clone();
        for (name, rule) in &data.tagged {
            if !tables.contains_key(name)
                && let Some(table) = rule.table(items)
            {
                tables.insert(name.clone(), table);
            }
        }
        let tags = items.items.iter().filter_map(|i| i.lockbox.as_ref());
        for tag in tags.flat_map(|lockbox| &lockbox.tiers) {
            if !tables.contains_key(tag)
                && let Some(table) = gem_tier_table((items, records), &data.gem_tiers, tag)
            {
                tables.insert(tag.clone(), table);
            }
        }
        let names: BTreeSet<String> = tables.keys().cloned().collect();
        let fits = |row: &Row| {
            let fits = row.p > 0.0
                && row.steps_fit()
                && match &row.table {
                    Some(table) => {
                        let alone = row.item.is_none() && row.gem.is_none() && row.gear.is_none();
                        let alone = alone && row.class_item.is_none();
                        alone && row.n.is_none() && names.contains(table)
                    }
                    None => !gives((items, records), row).is_empty(),
                };
            if !fits {
                warn!(?row, "a lootbox row of nothing to give, left out");
            }
            fits
        };
        for table in tables.values_mut() {
            table.rows.retain(fits);
        }
        while let Some(name) = tables.iter().find(|(_, table)| table.rows.is_empty()) {
            let name = name.0.clone();
            warn!(table = %name, "a lootbox table of no row, left out");
            tables.remove(&name);
            for table in tables.values_mut() {
                table.rows.retain(|row| row.table.as_ref() != Some(&name));
            }
        }
        // A vault's `otherwise` of no table is dropped: its open gives the piece or nothing.
        let kept: BTreeSet<String> = tables.keys().cloned().collect();
        let rows = tables.values_mut().flat_map(|table| &mut table.rows);
        for gear in rows.filter_map(|row| row.gear.as_mut()) {
            if gear
                .otherwise
                .as_ref()
                .is_some_and(|name| !kept.contains(name))
            {
                warn!(table = ?gear.otherwise, "a vault's otherwise of no table, left out");
                gear.otherwise = None;
            }
        }
        // A piñata's roll may give what it draws its amount.
        let mut pinatas = data.pinatas.clone();
        let fits = |row: &Row| {
            let alone = row.item.is_none() && row.gem.is_none() && row.gear.is_none();
            let alone = alone && row.class_item.is_none();
            let fits = row.p > 0.0
                && match &row.table {
                    Some(table) => alone && tables.contains_key(table),
                    None => !gives((items, records), row).is_empty(),
                };
            if !fits {
                warn!(?row, "a piñata's roll of nothing to give, left out");
            }
            fits
        };
        for rolls in pinatas.tags.values_mut() {
            rolls.anyone.retain(fits);
            rolls.hatted.retain(fits);
            rolls.thrower.retain(fits);
        }
        let mut rolls = data.rolls.clone();
        for rows in rolls.values_mut() {
            rows.retain(fits);
        }
        let boxes: Vec<_> = items
            .items
            .iter()
            .filter_map(|i| i.lockbox.as_ref())
            .collect();
        let rolled = pinatas.tags.values();
        let rolled = rolled.flat_map(|r| r.anyone.iter().chain(&r.hatted).chain(&r.thrower));
        let rolled = rolled.chain(rolls.values().flatten());
        let rows = tables.values().flat_map(|table| &table.rows).chain(rolled);
        for name in tables.keys() {
            let drawn = rows
                .clone()
                .any(|row| row.tables().any(|table| table == name));
            if !drawn && !boxes.iter().any(|lockbox| lockbox.tiers.contains(name)) {
                warn!(table = %name, "a lootbox table no box names");
            }
        }
        let mut amounts = data.amounts.clone();
        amounts.items.retain(|path, tiers| {
            let ranges = [tiers.common, tiers.uncommon, tiers.rare];
            let one = |def: &ItemDef| ranges.into_iter().all(|n| stacked(def, Some(n)));
            let fits = items.get(path).is_some_and(one);
            if !fits {
                warn!(item = %path, "a lootbox amount one slot does not hold, left out");
            }
            fits
        });
        let split = data.split.clone();
        let book = Self {
            data: LootboxData {
                split,
                amounts,
                tables,
                gem_tiers: GemTierRule::default(),
                tagged: BTreeMap::new(),
                rings: data.rings.clone(),
                pinatas,
                rolls,
            },
        };
        let open = boxes.iter().filter(|lockbox| book.opens(lockbox)).count();
        info!(open, boxes = boxes.len(), "lootboxes read");
        book
    }

    /// The tables, by tag.
    #[must_use]
    pub fn tables(&self) -> &BTreeMap<String, Table> {
        &self.data.tables
    }

    /// Whether `lockbox`'s `rule` can be served: every tier it reaches has a table.
    #[must_use]
    pub fn serves(&self, lockbox: &Lockbox, rule: &UnlockRule) -> bool {
        let (lowest, highest) = rule.tiers;
        let tag = |tier| lockbox.tiers.get(usize::try_from(tier).ok()?);
        let filled = |tier| tag(tier).is_some_and(|tag| self.data.tables.contains_key(tag));
        lowest <= highest && (lowest..=highest).all(filled)
    }

    /// Whether `lockbox` opens: its first Free or its first Key rule, the window's OPEN and Use
    /// Key, is served.
    #[must_use]
    pub fn opens(&self, lockbox: &Lockbox) -> bool {
        let rule = |kind| lockbox.rules.iter().find(|rule| rule.kind == kind);
        let served = |kind| rule(kind).is_some_and(|rule| self.serves(lockbox, rule));
        served(lockbox_rule::FREE) || served(lockbox_rule::KEY)
    }

    /// The containers `lockbox`'s `rule` can give to: those of every item its tiers' tables draw,
    /// through `table:` rows and vaults' `otherwise`: the rule's route set.
    fn routes(
        &self,
        items: &ItemCatalog,
        (lockbox, rule): (&Lockbox, &UnlockRule),
        opener: &Opener,
    ) -> BTreeSet<ContainerKind> {
        let (lowest, highest) = rule.tiers;
        let tag = |tier| lockbox.tiers.get(usize::try_from(tier).ok()?);
        let mut names: Vec<&String> = (lowest..=highest).filter_map(tag).collect();
        let (mut seen, mut kinds) = (BTreeSet::new(), BTreeSet::new());
        while let Some(name) = names.pop() {
            if let Some(row) = opener.featured(name) {
                let item = row.item.as_ref().and_then(|item| items.get(item));
                kinds.extend(item.map(|def| ContainerKind::for_category(&def.category)));
                continue;
            }
            let Some(table) = self.data.tables.get(name).filter(|_| seen.insert(name)) else {
                continue;
            };
            for row in &table.rows {
                names.extend(row.tables());
                let item = row.item.as_ref().and_then(|item| items.get(item));
                kinds.extend(item.map(|def| ContainerKind::for_category(&def.category)));
                // A made gem or piece goes to the bag.
                if row.gem.is_some() || row.gear.is_some() {
                    kinds.insert(ContainerKind::Adventure);
                }
            }
        }
        kinds
    }

    /// A draw of `lockbox`'s served `rule` from `seed`: the stack it gives, the answer's reward
    /// and whether it is a Gearcrafter's Vault's Lucky! piece; `None` only for a split of no weight
    /// over the rule's tiers, a loop of `table:` rows or a gem or piece that cannot be made, a
    /// vault's with no `otherwise`.
    fn draw(
        &self,
        content: &WorldContent,
        lockbox: &Lockbox,
        rule: &UnlockRule,
        opener: &Opener,
        seed: u64,
    ) -> Option<(ItemStack, Reward, bool)> {
        let mut dice = Dice(seed);
        let (lowest, highest) = rule.tiers;
        let tiers: Vec<i64> = (lowest..=highest).collect();
        let split = |tier: &i64| self.data.split.of(*tier).copied().unwrap_or(0.0);
        let tier = *pick(&mut dice, &tiers, split)?;
        let tag = lockbox.tiers.get(usize::try_from(tier).ok()?)?;
        let mut table = self.data.tables.get(tag)?;
        for _ in 0..NESTING {
            let row = pick(&mut dice, &table.rows, |row| row.p)?;
            let featured = row.table.as_ref().and_then(|name| opener.featured(name));
            let row = match (&row.table, &featured) {
                (_, Some(featured)) => featured,
                (Some(name), None) => {
                    table = self.data.tables.get(name)?;
                    continue;
                }
                (None, None) => row,
            };
            let amount = |def: &ItemDef| self.data.amounts.of(def, tier);
            let values = seed.rotate_left(31);
            let Some(stack) = self.given(content, row, &amount, Some(opener), &mut dice, values)
            else {
                // A vault with no piece for the opener draws its `otherwise` at the same tier.
                let otherwise = row.gear.as_ref().and_then(|gear| gear.otherwise.as_ref());
                table = self.data.tables.get(otherwise?)?;
                continue;
            };
            let def = content.items.get(&stack.prefab)?;
            let made = !matches!(stack.data, ItemData::Plain);
            let reward = Reward {
                prefab: def.path.clone(),
                count: stack.count,
                tier,
                rarity: crate::gear::effective_rarity(def, &stack.data),
                quality: if made { GENERATED_QUALITY } else { 0 },
            };
            let lucky = row.gear.as_ref().is_some_and(|gear| gear.vault);
            return Some((stack, reward, lucky));
        }
        None
    }

    /// What `row` gives: a stack of its item of its amount, else of `amount`'s; one of its gems
    /// ([`gems`]) made at level 1, as the forge
    /// makes a gem with no values of its own (ours); or its piece rolled at the prefab's rarity and
    /// level 0; its draws with `dice`, a gem's or piece's values from `seed`. A vault piece is
    /// `opener`'s ([`crate::gearcraft::vault_piece`]); none without an opener.
    fn given(
        &self,
        content: &WorldContent,
        row: &Row,
        amount: &dyn Fn(&ItemDef) -> [u32; 2],
        opener: Option<&Opener>,
        dice: &mut Dice,
        seed: u64,
    ) -> Option<ItemStack> {
        let items = &content.items;
        if let Some(gem) = &row.gem {
            let gems = gems((items, &content.gem_tiers), gem);
            let def = crate::gems::draw(dice, gems, &GemChoice::default())?;
            let own = def.gem.as_ref()?.tier;
            let first = GemSpec {
                level: Some(1),
                ..GemSpec::default()
            };
            let record = content.gem_tiers.get(own);
            let made = crate::gems::make(def, own, record, &first, seed).ok()?;
            return Some(ItemStack::new(def.path.clone(), 1).with_data(ItemData::Gem(made)));
        }
        if let Some(gear) = &row.gear {
            if gear.vault {
                let opener = opener?;
                let wearer = (opener.subject.as_ref()?, opener.gear.as_ref());
                return crate::gearcraft::vault_piece(content, wearer, seed);
            }
            let def = items.get(gear.item.as_ref()?)?;
            let tuning = &content.data.tuning().gear;
            let mut made = crate::gear::roll(def, def.effective_rarity(), 0, seed, tuning)?;
            if gear.blank {
                for roll in &mut made.rolls {
                    (roll.value, roll.top) = (0.0, 0.0);
                }
                made.restat();
            }
            return Some(ItemStack::new(def.path.clone(), 1).with_data(ItemData::Gear(made)));
        }
        let classed = row
            .class_item
            .as_ref()
            .zip(opener.and_then(|o| o.class.as_ref()));
        let classed = classed.map(|(path, class)| path.replace("{class}", class));
        let def = items.get(classed.as_ref().or(row.item.as_ref())?)?;
        let [lowest, highest] = row.n.unwrap_or_else(|| amount(def));
        let step = row.step.unwrap_or(1).max(1);
        let steps = dice.below(i64::from(highest.saturating_sub(lowest) / step) + 1);
        let count = lowest + u32::try_from(steps).ok()? * step;
        Some(ItemStack::new(def.path.clone(), count))
    }
}

impl LootboxBook {
    /// The first of `tags` the rule holds a piñata's rolls of ([`PinataRule`]).
    #[must_use]
    pub fn pinata_tag<'a>(&self, tags: &'a [String]) -> Option<&'a str> {
        let rolled = |tag: &&str| self.data.pinatas.tags.contains_key(*tag);
        tags.iter().map(String::as_str).find(rolled)
    }

    /// Whether the rolls of `tag` are the bag item `item`'s ([`PinataRolls::items`]).
    fn pinata_thrown(&self, tag: &str, item: &str) -> bool {
        let rolls = self.data.pinatas.tags.get(tag);
        rolls.is_some_and(|rolls| rolls.items.iter().any(|i| i.eq_ignore_ascii_case(item)))
    }

    /// How many players near a piñata roll besides its thrower ([`PinataRule`]).
    pub(crate) fn pinata_others(&self) -> usize {
        self.data.pinatas.others
    }

    /// What one player of `pinata` rolls with `seed` ([`PinataRule`]): its tag's anyone rows,
    /// its hatted rows for a hatted one, and its `thrower`'s rows for its thrower. A list's rows
    /// through its last sure one (`p` 100) roll first, the anyone list's then the thrower's, then
    /// the rest alike (OBSERVED pinatas §5.2, 118 of 118: an egg, the anyone common, the thrower
    /// common, then the others).
    pub(crate) fn roll_pinata(
        &self,
        content: &WorldContent,
        pinata: &Pinata,
        thrower: bool,
        seed: u64,
    ) -> Drawn {
        let Some(rolls) = self.data.pinatas.tags.get(&pinata.tag) else {
            return Drawn::default();
        };
        let own: &[Row] = if thrower { &rolls.thrower } else { &[] };
        let hatted: &[Row] = if pinata.hatted { &rolls.hatted } else { &[] };
        let lead =
            |rows: &[Row]| (rows.iter().rposition(|row| row.p >= 100.0)).map_or(0, |at| at + 1);
        let (anyone, own) = (
            rolls.anyone.split_at(lead(&rolls.anyone)),
            own.split_at(lead(own)),
        );
        let rows = (anyone.0.iter().chain(own.0))
            .chain(anyone.1.iter().chain(hatted))
            .chain(own.1);
        Drawn {
            items: self.rolled(content, rows, None, seed),
            ..Drawn::default()
        }
    }

    /// What the rolls of the effect tag `tag` ([`LootboxData::rolls`]) give with `seed`, a class
    /// item's of the active class `class`; nothing for a tag the file lacks.
    #[must_use]
    pub fn roll_tag(
        &self,
        content: &WorldContent,
        tag: &str,
        class: Option<&str>,
        seed: u64,
    ) -> Vec<ItemStack> {
        let Some(rows) = self.data.rolls.get(tag) else {
            return Vec::new();
        };
        let opener = Opener {
            subject: None,
            gear: None,
            class: class.map(str::to_owned),
            featured: None,
        };
        self.rolled(content, rows.iter(), Some(&opener), seed)
    }

    /// What `rows` give, each its own roll with `seed` ([`PinataRule`]).
    fn rolled<'r>(
        &self,
        content: &WorldContent,
        rows: impl Iterator<Item = &'r Row>,
        opener: Option<&Opener>,
        seed: u64,
    ) -> Vec<ItemStack> {
        let mut dice = Dice(seed);
        let mut items = Vec::new();
        for (turn, roll) in (0_u64..).zip(rows) {
            let [chance, whole] = [roll.p, 100.0].map(|p| (p * WEIGHT_PER_PERCENT).round() as i64);
            if dice.below(whole) >= chance {
                continue;
            }
            let mut row = roll;
            for _ in 0..NESTING {
                let table = row.table.as_ref().and_then(|t| self.data.tables.get(t));
                match table.and_then(|table| pick(&mut dice, &table.rows, |row| row.p)) {
                    Some(drawn) => row = drawn,
                    None => break,
                }
            }
            let amount = |_: &ItemDef| roll.n.unwrap_or([1, 1]);
            let values = seed.rotate_left(17).wrapping_add(turn);
            match self.given(content, row, &amount, opener, &mut dice, values) {
                Some(stack) if roll.apart => {
                    let one = ItemStack { count: 1, ..stack };
                    items.extend(std::iter::repeat_n(one, stack.count as usize));
                }
                given => items.extend(given),
            }
        }
        items
    }

    /// Whether `def` is a ring box ([`RingRule`]): an entity of `prefabs` its use spawns carries a
    /// tag of a stat and a rarity word the rule names. Another item with 0x31C (a booster, a
    /// potion) is not.
    #[must_use]
    pub fn ring_box(&self, prefabs: &Prefabs, def: &ItemDef) -> bool {
        self.ring_named(prefabs, def).is_some()
    }

    /// The rarity word, the stat word and the ring item type that the tag of an entity of
    /// `prefabs` a use of `def` spawns names ([`RingRule`]).
    fn ring_named(&self, prefabs: &Prefabs, def: &ItemDef) -> Option<(&RingRarity, &str, i64)> {
        let rule = &self.data.rings;
        let spawned = def.spawns.iter().filter_map(|path| prefabs.get(path));
        spawned.flat_map(|prefab| &prefab.tags).find_map(|tag| {
            let named = tag.strip_prefix(RING_TAGS)?;
            rule.stats.iter().find_map(|(stat, item_type)| {
                let word = rule.rarities.get(named.strip_suffix(stat.as_str())?)?;
                Some((word, stat.as_str(), *item_type))
            })
        })
    }

    /// The ring a use of `def` gives ([`RingRule`]), drawn and rolled from `seed`; `None` when it
    /// is no ring box ([`LootboxBook::ring_box`]).
    pub(crate) fn ring(
        &self,
        content: &WorldContent,
        def: &ItemDef,
        seed: u64,
    ) -> Option<ItemStack> {
        let rule = &self.data.rings;
        let (word, stat, item_type) = self.ring_named(&content.prefabs, def)?;
        let rarity = word.rarity.unwrap_or_else(|| def.effective_rarity());
        // The level of a rarity whose tag names one (`Stellar Level 2`), else 1.
        let tag = rarity_tag(rarity);
        let level = tag
            .rsplit_once(" Level ")
            .and_then(|(_, level)| level.parse().ok());
        let level: i64 = level.unwrap_or(1);
        let ring = content
            .items
            .get(&crate::gear::generated_ring_path(item_type)?)?;
        let tuning = &content.data.tuning().gear;
        let mut made = crate::gear::roll(ring, rarity, rule.level, seed.rotate_left(17), tuning)?;
        let qualities = i64::try_from(rule.qualities.len()).ok()?;
        let quality = rule
            .qualities
            .get(usize::try_from(Dice(seed).below(qualities)).ok()?)?;
        let (name, n) = (
            libretrv_content::tables::item_type::name(item_type)?,
            word.name + level - 1,
        );
        let key = |end| format!("$prefabs_loot_{name}_{n}_{quality}_{end}");
        let blueprint = word.blueprint.replace("{stat}", &stat.to_ascii_lowercase());
        made.look = Some(Appearance {
            blueprint: blueprint.replace("{level}", &level.to_string()),
            name_key: key("name"),
            description_key: key("desc"),
            appearance_type: -1,
            tags: Vec::new(),
            prefab: String::new(),
        });
        Some(ItemStack::new(ring.path.clone(), 1).with_data(ItemData::Gear(made)))
    }
}

/// The creatures of `prefabs` a throw of the bag item at `path` of `abilities` may bear where it
/// lands: its bullet's 0x146 (a piñata's), else the creatures of the 0x11A
/// effects the 0x146's 0x140 applies, through 0x226 picks (a Bobble Pod's: FACT, one of ten
/// spawns of its nine pods); none for any other item, a class's throw too.
#[must_use]
pub fn thrown_creatures<'a>(
    abilities: &AbilityUses,
    prefabs: &'a Prefabs,
    path: &str,
) -> Vec<&'a Prefab> {
    // A bag item never equips (0x82 f0 none, 0 or −1).
    let bag = abilities
        .get(path)
        .filter(|a| a.slot_type.is_none_or(|slot| slot <= 0));
    let Some(UseKind::Thrower(throw)) = bag.map(|ability| &ability.kind) else {
        return Vec::new();
    };
    let bullet = prefabs.get(&throw.bullet);
    let Some(impact) = bullet.and_then(|bullet| prefabs.get(&bullet.spawner.as_deref()?.prefab))
    else {
        return Vec::new();
    };
    let creature = |own: &&Prefab| own.kind == crate::mobs::CREATURE_KIND;
    if creature(&impact) {
        return vec![impact];
    }
    let at_spawn = impact.at_spawn.as_ref();
    let applied = at_spawn.map_or_else(Vec::new, |at| ability_entities::spawn_effects(at, false));
    // An inline spawn list is a 0x5C of its own: what it lists is the impact's.
    let listed = |path: &'a String| {
        let list = prefabs.get(path).and_then(Prefab::inline_list);
        list.unwrap_or(std::slice::from_ref(path))
    };
    let mut applied: Vec<&String> = applied.into_iter().flat_map(listed).collect();
    let mut creatures = Vec::new();
    for _ in 0..NESTING {
        let effects = applied
            .iter()
            .filter_map(|path| prefabs.get(path)?.effect.as_ref());
        let mut picked = Vec::new();
        for effect in effects {
            match &effect.detail {
                EffectDetail::Random(random) => picked.extend(random.entries.iter().map(|e| &e.0)),
                EffectDetail::Spawn(spawn) => {
                    let spawned = spawn.prefabs.iter().filter_map(|path| prefabs.get(path));
                    creatures.extend(spawned.filter(creature));
                }
                _ => {}
            }
        }
        applied = picked;
    }
    creatures
}

/// Whether a throw of the bag item at `path` of `content` bears piñatas: each creature it may
/// bear ([`thrown_creatures`]) is a mob of the roster, which a birth needs (data/mobs.yaml), and
/// its tags name a piñata's rolls of the item; `None` for an item whose throw bears no creature.
/// The engine bears them where the item's world types allow (`Instance::bears_pinata`), else
/// cancels the throw, and the shop sells such an item.
#[must_use]
pub fn thrown_pinatas(content: &WorldContent, path: &str) -> Option<bool> {
    let creatures = thrown_creatures(&content.abilities, &content.prefabs, path);
    if creatures.is_empty() {
        return None;
    }
    let book = &content.lootboxes;
    let born = |own: &&Prefab| {
        let tag = book.pinata_tag(&own.tags);
        let rolled = tag.is_some_and(|tag| book.pinata_thrown(tag, path));
        rolled && content.data.by_prefab(&own.path).is_some()
    };
    Some(creatures.iter().all(born))
}

/// The items of the piñatas' rolls (data/lootboxes.yaml) whose throw `content` does not bear
/// ([`thrown_pinatas`]), each with its throw's creatures the roster lacks.
#[must_use]
pub fn unborn_pinatas(content: &WorldContent) -> Vec<(&str, Vec<&str>)> {
    let tags = content.lootboxes.data.pinatas.tags.values();
    let items: BTreeSet<&str> = tags.flat_map(|r| &r.items).map(String::as_str).collect();
    let unborn = items
        .into_iter()
        .filter(|item| thrown_pinatas(content, item) != Some(true));
    let lacked = |item: &str| {
        let creatures = thrown_creatures(&content.abilities, &content.prefabs, item);
        let lacked = creatures
            .into_iter()
            .filter(|c| content.data.by_prefab(&c.path).is_none());
        let lacked: BTreeSet<&str> = lacked.map(|c| c.path.as_str()).collect();
        lacked.into_iter().collect()
    };
    unborn.map(|item| (item, lacked(item))).collect()
}

impl crate::Instance {
    /// Whether the world bears as piñatas the creatures a throw of the bag item at `path` may bear:
    /// they are piñatas of the item ([`thrown_pinatas`]) and the item's own 0x1DE world types
    /// allow the world ([`crate::requirements::world_allows`]); `None` for an item whose throw
    /// bears no creature.
    pub(crate) fn bears_pinata(&self, path: &str) -> Option<bool> {
        let content = self.content();
        let pinatas = thrown_pinatas(content, path)?;
        let world = crate::converters::world_type(self.kind());
        let allows = |def: &ItemDef| crate::requirements::world_allows(&def.requirements, world);
        Some(pinatas && content.items.get(path).is_some_and(allows))
    }
}

/// The items `row` gives one of, a `table:` row's not followed: its `item`, given as a stack
/// ([`stacked`]); its `gem`'s gems ([`gems`]); its `gear` prefab, which must be gear; none when
/// it gives none of these or gives an amount of a gem or piece; a vault piece's, every loot
/// piece.
fn gives<'a>((items, records): (&'a ItemCatalog, &GemTiers), row: &Row) -> Vec<&'a ItemDef> {
    let one = |def: Option<&'a ItemDef>| def.into_iter().collect();
    match (&row.item, &row.gem, &row.gear) {
        (Some(item), None, None) => one(items.get(item).filter(|def| stacked(def, row.n))),
        (None, Some(gem), None) if row.n.is_none() => gems((items, records), gem)
            .into_iter()
            .map(|(def, _)| def)
            .collect(),
        (None, None, Some(gear)) if row.n.is_none() => match (&gear.item, gear.vault) {
            (Some(item), false) => one(items.get(item).filter(|def| def.gear.is_some())),
            (None, true) => crate::gear::loot_pieces(items).collect(),
            _ => Vec::new(),
        },
        (None, None, None) => row.class_item.as_deref().map_or_else(Vec::new, |path| {
            let classed = class_items(items, path).into_iter();
            classed.filter(|def| stacked(def, row.n)).collect()
        }),
        _ => Vec::new(),
    }
}

/// The items `path` of a [`Row::class_item`] names, one per class key in place of `{class}`: those
/// of its folder whose name, past its start, ends as it does.
fn class_items<'a>(items: &'a ItemCatalog, path: &str) -> Vec<&'a ItemDef> {
    let Some((start, end)) = path.split_once("{class}") else {
        return Vec::new();
    };
    let named = |def: &&ItemDef| {
        let begins = def.path.get(..start.len());
        let begins = begins.is_some_and(|begins| begins.eq_ignore_ascii_case(start));
        let rest = def.path.get(start.len()..).filter(|_| begins);
        let key = rest
            .and_then(|rest| rest.strip_suffix(end))
            .unwrap_or_default();
        !key.is_empty() && !key.contains('/')
    };
    items.items.iter().filter(named).collect()
}

/// The gems of `gem`: the install's gems its prefab names ([`GemName`]) of its element, plain or
/// empowered as it says, whose rarity's tag (FACT, [`rarity_tag`] of
/// [`ItemDef::effective_rarity`]) begins with its rarity's word and of its tier, a tier `records`
/// holds, so that each can be made.
fn gems<'a>(
    (items, records): (&'a ItemCatalog, &GemTiers),
    gem: &GemRow,
) -> Vec<(&'a ItemDef, GemName)> {
    let fits = |(def, name): &(&ItemDef, GemName)| {
        let tier = def.gem.as_ref().map(|own| own.tier);
        let made = tier.is_some_and(|tier| records.get(tier).is_some());
        let rarity = |word| rarity_tag(def.effective_rarity()).split(' ').next() == Some(word);
        gem.element.is_none_or(|element| name.element == element)
            && name.ability.is_some() == gem.empowered
            && gem.tier.is_none_or(|wanted| tier == Some(wanted))
            && gem.rarity.as_deref().is_none_or(rarity)
            && made
    };
    let named = items.under("item/gem/").filter(|def| def.gem.is_some());
    let named = named.filter_map(|def| {
        let path = if gem.concentrated {
            let (plain, k) = def.path.rsplit_once("_concat")?;
            k.bytes().all(|b| b.is_ascii_digit()).then_some(plain)?
        } else {
            def.path.as_str()
        };
        Some((def, GemName::of(path)?))
    });
    named.filter(fits).collect()
}

/// The table `rule` makes of the gem box tag `tag` ([`GemTierRule`]), of plain gems, or the
/// concentrated ones of a tier no plain gem is of: `None` for a tag of no colour of the rule's, or
/// of a tier no gem of `items` of one of the colour's elements that `records` holds is of, which
/// leaves a tier mixed of two closed too.
fn gem_tier_table(
    (items, records): (&ItemCatalog, &GemTiers),
    rule: &GemTierRule,
    tag: &str,
) -> Option<Table> {
    let (colour, tiers) = tag.strip_prefix(GEM_TAGS)?.split_once("_tier")?;
    let colour = rule.colours.get(colour)?;
    let (tiers, dust) = match tiers.strip_suffix("_nodust") {
        Some(tiers) => (tiers, false),
        None => (tiers, true),
    };
    let tiers: Vec<i64> = match tiers.strip_suffix("_Mix") {
        Some(mix) => {
            let (low, high) = mix.split_once('_')?;
            vec![low.parse().ok()?, high.parse().ok()?]
        }
        None => vec![tiers.parse().ok()?],
    };
    let mut gems = Vec::new();
    for &element in &colour.elements {
        for &tier in &tiers {
            // A tier of no plain gem gives the concentrated ones of it.
            let gem = |concentrated| Row {
                gem: Some(GemRow {
                    element: Some(element),
                    empowered: false,
                    rarity: None,
                    tier: Some(tier),
                    concentrated,
                }),
                ..Row::default()
            };
            let fills = |row: &Row| !gives((items, records), row).is_empty();
            let gem = [gem(false), gem(true)].into_iter().find(fills)?;
            gems.push(gem);
        }
    }
    let item = |item: &str, n| Row {
        item: Some(item.to_owned()),
        n,
        ..Row::default()
    };
    let amount = rule.dust.range(..=tiers[0]).next_back();
    let amount = amount.map(|(_, &amount)| [amount, amount]);
    let dusts = colour.elements.iter().filter_map(|e| rule.elements.get(e));
    let mut others: Vec<Row> = Vec::new();
    if dust {
        others.extend(dusts.clone().map(|dusts| item(&dusts.dust, amount)));
    }
    if dust && tiers[0] >= colour.sparks {
        others.extend(dusts.map(|dusts| item(&dusts.sparks, None)));
    }
    // Each share by the split, each row of a share alike; the gems all of it without dust.
    let gem_share = if others.is_empty() {
        100.0
    } else {
        rule.split.gem
    };
    let mut rows = Vec::new();
    for (share, part) in [(gem_share, &gems), (rule.split.dust, &others)] {
        let p = share / part.len().max(1) as f64;
        rows.extend(part.iter().map(|row| Row { p, ..row.clone() }));
    }
    Some(Table {
        src: rule.src,
        rows,
    })
}

/// Whether `def` is given as a stack of at most `n`, which one slot of a bag holds (not the bar's,
/// which no player inventory holds): neither gear nor a gem, which are rolled.
fn stacked(def: &ItemDef, n: Option<[u32; 2]>) -> bool {
    let kind = ContainerKind::for_category(&def.category);
    let most = if def.stackable { kind.stack_limit() } else { 1 };
    let fits = n.is_none_or(|[lowest, highest]| (1..=highest).contains(&lowest) && highest <= most);
    let rolled = def.gem.is_some() || def.gear.is_some();
    fits && kind != ContainerKind::Bar && !rolled
}

/// One of `of` drawn by its weight, a percent; `None` when none weighs.
fn pick<'a, T>(dice: &mut Dice, of: &'a [T], percent: impl Fn(&T) -> f64) -> Option<&'a T> {
    let weight = |item: &T| (percent(item) * WEIGHT_PER_PERCENT).round() as i64;
    let mut left = dice.below(of.iter().map(weight).sum());
    of.iter().find(|item| {
        left -= weight(item);
        left < 0
    })
}

/// An open of `lockbox`, held in slot `at` of `bag` of `inventory`, by its served `rule`:
/// the box taken, the quick slots naming its slot cleared when it empties (OBSERVED 2 of
/// 44), and the rule's costs taken, the room checked, the reward drawn with `seed` and given;
/// `None`, to refuse, when a cost is not held or a container has no free slot. The reward is given
/// at `now` ([`Inventory::add`]).
fn open(
    inventory: &mut Inventory,
    (bag, at): (ContainerKind, usize),
    (lockbox, rule): (&Lockbox, &UnlockRule),
    (content, ids, now): (&WorldContent, &EntityIds, i64),
    opener: &Opener,
    seed: u64,
) -> Option<(InventoryUpdate, Reward)> {
    let (items, book) = (&content.items, &content.lootboxes);
    let mut update = inventory.take(bag, at, 1).ok()?;
    for cost in &rule.costs {
        let count = u64::try_from(cost.count).ok()?;
        update.merge(inventory.take_prefab(&cost.prefab, count, items).ok()?);
    }
    let free = |kind| {
        let held = inventory.container(kind);
        held.is_some_and(|held| held.slots().any(|slot| slot.is_none()))
    };
    if !book
        .routes(items, (lockbox, rule), opener)
        .into_iter()
        .all(free)
    {
        return None;
    }
    let given = book.draw(content, lockbox, rule, opener, seed);
    let given = given.and_then(|(stack, reward, lucky)| {
        Some((inventory.add(&stack, items, ids, now).ok()?, reward, lucky))
    });
    let Some((added, reward, lucky)) = given else {
        warn!(tags = ?lockbox.tiers, "a lockbox open that drew nothing it could give, refused");
        return None;
    };
    update.merge(added);
    // A Lucky! Vault's bonus Vaults go to the bag beside the reward, the window showing the
    // reward alone; one that finds no room is not given (ours).
    if lucky {
        let subject = opener.subject.as_ref();
        let bonus = subject
            .map(|subject| crate::gearcraft::vault_bonus(content, subject, seed.rotate_left(7)));
        for stack in bonus.into_iter().flatten() {
            match inventory.add(&stack, items, ids, now) {
                Ok(added) => update.merge(added),
                Err(refusal) => debug!(?refusal, "a Lucky! Vault's bonus not given"),
            }
        }
    }
    Some((update, reward))
}

impl Registry {
    /// Births the piñata creature `prefab` at `session`'s player's feet at `now`, theirs as one
    /// they threw is, its loot their tag's when it breaks ([`PinataRule`]): what the players are
    /// told. Nothing when the player is in no world or `prefab` is no piñata.
    pub fn give_pinata(&mut self, session: SessionId, prefab: &str, now: Instant) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let Some(player) = instance.player_state(session) else {
            return Vec::new();
        };
        let (entity, position) = (player.entity, player.position);
        let (at, yaw) = ([position.x, position.y, position.z], player.rotation.yaw);
        let (sim, blocks) = instance.sim_and_blocks();
        sim.pinata_given(&blocks, prefab, entity, (at, yaw), now)
    }

    /// The type of the world `session`'s player is in, as requirements' `WorldType` reads it
    /// (`crate::converters::world_type`); `None` in no world.
    #[must_use]
    pub fn world_type_of(&self, session: SessionId) -> Option<i64> {
        let (_, instance) = self.located(session).ok()?;
        Some(instance.sim.world_type)
    }

    /// `session`'s player's open of its lockbox `item` in the container of registry index
    /// `container` with the box's rule of `kind`, its draws from `seed`, its `karma`
    /// as a Patron's when `patron`.
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`], and [`InventoryRefusal::NoItem`] when that container holds
    /// no lockbox of that id: the client would drop any answer (FACT, `FUN_14074aca0`).
    pub fn open_box(
        &mut self,
        session: SessionId,
        item: i64,
        container: u32,
        kind: i64,
        (karma, patron): (&mut Karma, bool),
        seed: u64,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let (content, ids) = (Arc::clone(self.content()), self.entity_ids().clone());
        let wall = self.wall_ms(Instant::now());
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let held = u64::try_from(item).ok().map(EntityId);
        let held = held.and_then(|id| player.inventory.find(id));
        let held = held.filter(|(bag, ..)| bag.index() == container);
        let (bag, at, slot) = held.ok_or(InventoryRefusal::NoItem)?;
        let def = content.items.get(&slot.item.prefab);
        let lockbox = def.and_then(|def| def.lockbox.as_ref());
        let lockbox = lockbox.ok_or(InventoryRefusal::NoItem)?;
        // A Free open of a box with a served Karma rule counts; one that fills the bar runs that
        // rule, which the window never asks for (FACT).
        let path = slot.item.prefab.clone();
        let pity = lockbox
            .rules
            .iter()
            .find(|rule| rule.kind == lockbox_rule::KARMA);
        let book = &content.lootboxes;
        let pity = pity.filter(|pity| kind == lockbox_rule::FREE && book.serves(lockbox, pity));
        let count = karma.get(&path).copied().unwrap_or(0);
        let factor = |pity: &UnlockRule| if patron { pity.patron.max(1) } else { 1 };
        let counted = pity.map(|pity| count.saturating_add(pity.step * factor(pity)));
        let due = pity.filter(|_| counted.is_some_and(|counted| counted >= LOCKBOX_KARMA_BAR));
        let rule = lockbox.rules.iter().find(|rule| rule.kind == kind);
        let rule = due.or(rule.filter(|rule| rule.kind != lockbox_rule::KARMA));
        // A trashed box, one in the overflow or an offered one is refused (ours).
        let usable = player.inventory.usable(slot.item.id).is_some();
        let rule = rule.filter(|rule| usable && book.serves(lockbox, rule));
        let wearer = self.wearer(session);
        let subject = Subject::of(self, session, content.data.vault_route());
        let class = content
            .classes
            .get(player.class)
            .map(|entry| entry.key.clone());
        let opener = Opener {
            subject: Some(subject.ok_or(InventoryError::NotInWorld)?),
            gear: wearer.map_err(|_| InventoryError::NotInWorld)?.gear,
            class,
            featured: self.featured.clone(),
        };
        let mut tried = player.inventory.clone();
        let opened = rule.and_then(|rule| {
            open(
                &mut tried,
                (bag, at),
                (lockbox, rule),
                (&content, &ids, wall),
                &opener,
                seed,
            )
        });
        debug!(prefab = %path, opened = opened.is_some(), "a lockbox open");
        let (entity, account, item) = (player.entity, player.account, slot.item.id);
        let Some((update, reward)) = opened else {
            let refused = WorldEvent::LockboxRefused {
                player: entity,
                container,
                item,
            };
            return Ok(vec![Outgoing::new(session, refused)]);
        };
        let player = self.player_mut(session).ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        let mut changed = false;
        if let Some(counted) = counted {
            // A rare empties the bar (INFERRED), anything else adds the step (OBSERVED +1).
            let counted = if reward.tier == 2 { 0 } else { counted };
            changed = karma.insert(path, counted) != Some(counted);
        }
        let opened = WorldEvent::LockboxOpened {
            player: entity,
            container,
            item,
            reward,
            update: update.clone(),
            karma: changed.then(|| karma.clone()),
        };
        let others = self.located(session).map_or_else(
            |_| Vec::new(),
            |(_, instance)| instance.sessions().filter(|&to| to != session).collect(),
        );
        let mut events = inventory_events(session, entity, update, others);
        match events.first_mut() {
            Some(first) => first.event = opened,
            None => events.push(Outgoing::new(session, opened)),
        }
        Ok(events)
    }

    /// `session`'s player's use at `now` of its ring box `item`, its ring from
    /// `seed`, given by a cube that flies to it at once (OBSERVED 5 of 5, S1).
    ///
    /// # Errors
    ///
    /// [`InventoryError::NotInWorld`]; [`InventoryRefusal::NoItem`] when it holds no such box out
    /// of the Deleted list and the overflow, or the box gives no ring; the bag's refusal for want
    /// of room.
    pub fn use_ring_box(
        &mut self,
        session: SessionId,
        item: i64,
        seed: u64,
        now: Instant,
    ) -> Result<Vec<Outgoing>, InventoryError> {
        let (content, ids) = (Arc::clone(self.content()), self.entity_ids().clone());
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let held = u64::try_from(item).ok().map(EntityId);
        let held = held.and_then(|id| player.inventory.usable(id));
        let (bag, at, slot) = held.ok_or(InventoryRefusal::NoItem)?;
        let def = content.items.get(&slot.item.prefab);
        let ring = def.and_then(|def| content.lootboxes.ring(&content, def, seed));
        let ring = ring.or_else(|| donation(&content, &slot.item.prefab, seed));
        let ring = ring.ok_or(InventoryRefusal::NoItem)?;
        let mut tried = player.inventory.clone();
        let mut update = tried.take(bag, at, 1)?;
        update.merge(tried.add(&ring, &content.items, &ids, self.wall_ms(now))?);
        let (entity, account, standing) = (player.entity, player.account, player.position);
        let (used, path) = (slot.item.id, slot.item.prefab.clone());
        debug!(prefab = %path, "a ring box used");
        let born = Position::new(standing.x, standing.y + 1.0, standing.z);
        let id = ids.next();
        let cube = LootCube {
            cube: id,
            item: ids.next(),
            owner: entity,
            prefab: ring.prefab,
            count: ring.count,
            data: ring.data,
            collects_itself: true,
            at: born,
            toss: crate::loot::toss(id),
            flight: crate::loot::flight(standing, born),
            particles: String::new(),
            sound: String::new(),
        };
        let player = self.player_mut(session).ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        let instance = self
            .located_mut(session)
            .map_err(|_| InventoryError::NotInWorld)?;
        let until = now + std::time::Duration::from_secs_f32(cube.flight);
        instance.loot_clock().fly(cube.cube, cube.at, until);
        let others: Vec<SessionId> = instance.sessions().filter(|&to| to != session).collect();
        let flying = WorldEvent::LootCollected(cube.clone());
        let flying: Vec<_> = others
            .iter()
            .map(|&to| Outgoing::new(to, flying.clone()))
            .collect();
        let used = WorldEvent::BoxUsed {
            player: entity,
            container: bag.index(),
            item: used,
            path,
            cube,
            update: update.clone(),
        };
        let mut events = inventory_events(session, entity, update, others);
        match events.first_mut() {
            Some(first) => first.event = used,
            None => events.push(Outgoing::new(session, used)),
        }
        events.extend(flying);
        Ok(events)
    }
}
