//! The game data that is ours or seen on the wire, read from the repository's `data/` files:
//! mobs.yaml (who), biomes.yaml (where), tuning.yaml (how strong and how quick), mob_tiers.yaml
//! (a tiered mob's strength by zone level, role and prefab, [`MobTiers`]), traps.yaml (the trap
//! blocks), loot.yaml (what loot gives, [`LootRules`]), liquids.yaml (how each liquid flows,
//! [`crate::flow::Liquids`]), fishing.yaml (what fishing needs beyond the install,
//! [`crate::fishing::FishingData`]), clubs.yaml (clubs' numbers, rank defaults and world,
//! [`crate::clubs::ClubData`]) and kits.yaml (what a dungeon kit is, [`KitData`]). Each value's
//! source is the comment beside it there, not here.
//!
//! [`Data::builtin`] is the copy built into the binary, the one the server and the tests read;
//! [`Data::parse`] reads any other. Mob names are resolved to [`MobId`]s as the files are read,
//! and data whose names do not resolve or whose numbers are not above 0 is refused.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use libretrv_content::tables::item_rarity;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::dungeon_runs::Prop;
use crate::dungeons::{KitClass, OutOfDraw};
use crate::gear::{LEVEL_MAX, STAT_NAMES, StatKind};
use crate::gearcraft::VaultRoute;
use crate::mobs::sheet::MOVEMENT_SPEED;
use crate::stats::STAT_COUNT;
use crate::worlds::{Biome, ZoneLevel};

/// A mob of the roster, by its place there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MobId(usize);

/// A mob of the roster, with mobs.yaml's defaults filled in.
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, PartialEq)]
pub struct Mob {
    pub name: String,
    pub prefab: String,
    /// Whether an admin's spawn outside a tiered world takes its prefab's own MaxHealth (the
    /// piñatas' and Bobble Pods'; [`crate::WorldContent::own_health`]); every other birth takes its
    /// tier's ([`crate::mobs::TierStats`]).
    pub own_health: bool,
    pub ability: String,
    pub attack_state: String,
    pub shot: Option<Shot>,
    /// The language key a dungeon quest names it by where its prefab's file does not give it
    /// ([`crate::WorldContent::mob_name`]), and as a large dungeon's boss where that one's three-star
    /// name differs.
    pub name_key: Option<String>,
    pub large_name_key: Option<String>,
    /// Whether its kill pays experience (`xp: false` none; [`crate::kill_quests::pays`]).
    pub xp: bool,
}

/// A Good Karma NPC (mobs.yaml's `good_karma`): a noaggro collectible born like the open ground's
/// mobs, which a player does not fight; not a mob of the roster.
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoodKarma {
    pub name: String,
    pub prefab: String,
    /// The spawn layers whose zones bear it (`crate::npcs::good_karma`).
    #[serde(default)]
    pub layers: Vec<String>,
}

/// The hub's critters (mobs.yaml's `hub_critters`, `libretrv_world::critters`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubCritters {
    /// The row of data/hub_ground.yaml whose hub they live in, the season they were seen in.
    pub season: String,
    /// How long a killed critter's home bears none.
    #[serde(rename = "respawn_ms", deserialize_with = "millis")]
    pub respawn: Duration,
    /// Each critter's home.
    pub homes: Vec<CritterHome>,
}

/// One critter of the hub: its mob, a roster name, and where it lives.
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CritterHome {
    pub mob: String,
    pub at: [f32; 3],
}

/// How a mob that shoots fires (mobs.yaml); its bullet and life are its ability's shooter's
/// ([`crate::Ranged::of`]).
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    pub period_ms: u64,
    pub wind_up_ms: u64,
    pub walk_slow: f32,
    pub cast_ms: u64,
    pub cast_slow: f32,
}

/// A biome's mobs (biomes.yaml).
#[derive(Debug, Clone, PartialEq)]
pub struct BiomeMobs {
    /// Its open ground's mobs, which the spawner draws by index.
    pub open_ground: Vec<MobId>,
    /// A lair's boss, and a recipe lair's.
    pub bosses: MobDraw,
    /// A large dungeon's boss: `bosses` where the row names none.
    pub large_bosses: MobDraw,
    /// The mini bosses at a dungeon's lesser boss spots: `dungeon_mobs` where the row names none.
    pub mini_bosses: MobDraw,
    /// The mobs at a dungeon's enemy spots.
    pub dungeon_mobs: MobDraw,
    /// How its open-ground mobs live.
    pub residents: Residents,
}

/// Mobs drawn by weight (biomes.yaml's `bosses`, `large_bosses`, `mini_bosses` and
/// `dungeon_mobs`), in the roster's order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MobDraw(Vec<(MobId, u32)>);

impl MobDraw {
    /// The mob a draw of `unit` (0 to below 1) takes, each by its share of the weights; `None`
    /// from an empty draw.
    #[must_use]
    pub fn pick(&self, unit: f64) -> Option<MobId> {
        let total: u32 = self.0.iter().map(|(_, weight)| weight).sum();
        let mut left = (unit.clamp(0.0, 1.0) * f64::from(total)) as u32;
        for &(mob, weight) in &self.0 {
            if left < weight {
                return Some(mob);
            }
            left -= weight;
        }
        self.0.last().map(|&(mob, _)| mob)
    }

    /// Its mobs, in the roster's order.
    pub fn mobs(&self) -> impl Iterator<Item = MobId> + '_ {
        self.0.iter().map(|&(mob, _)| mob)
    }

    /// Whether it holds no mob.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `self`, or `other` where it holds no mob.
    #[must_use]
    pub fn or<'a>(&'a self, other: &'a Self) -> &'a Self {
        if self.is_empty() { other } else { self }
    }

    /// The draw of `names`' weights, each name a mob of the roster (`find`), in the roster's
    /// order; `key` of `file` names the list in a fault.
    ///
    /// # Errors
    ///
    /// A [`DataError`]: a name that is no mob, or a weight that is not above 0.
    pub(crate) fn from_weights(
        file: &str,
        key: &str,
        names: &BTreeMap<String, u32>,
        find: &dyn Fn(&str) -> Option<MobId>,
    ) -> Result<Self, DataError> {
        let fault = |what: String| DataError(format!("{file}: {key}: {what}"));
        let mut mobs = Vec::new();
        for (name, &weight) in names {
            let mob =
                find(name).ok_or_else(|| fault(format!("{name} is not a mob of mobs.yaml")))?;
            if weight == 0 {
                return Err(fault(format!("{name}'s weight is not above 0")));
            }
            mobs.push((mob, weight));
        }
        mobs.sort_unstable();
        Ok(Self(mobs))
    }
}

/// How a biome's open-ground mobs live (biomes.yaml's `residents`, [`crate::spawner`]): each value
/// the biome's own row's, or else the file's top row's.
#[derive(Debug, Clone, PartialEq)]
pub struct Residents {
    /// The share of its map columns that hold a group.
    pub share: f32,
    /// The most mobs of a group.
    pub most: u32,
    /// How far from a dungeon's footprint the nearest stands, in blocks.
    pub clear: i32,
    /// How long after its death a killed one comes back; `None`, never.
    pub respawn: Option<Duration>,
    /// Whether each is born with its zone's tags (WORLD_DATA f17).
    pub zone_tags: bool,
}

/// A `residents` row of biomes.yaml as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResidentsRow {
    share: Option<f32>,
    most: Option<u32>,
    clear: Option<i32>,
    respawn_s: Option<u64>,
    zone_tags: Option<bool>,
}

impl ResidentsRow {
    /// This row of `biome`, each value it leaves out `top`'s, the top row's.
    fn or(self, top: &Self, biome: &str) -> Result<Residents, DataError> {
        let missing = |key: &str| DataError(format!("biomes.yaml: residents.{key} is missing"));
        let share = self.share.or(top.share).ok_or_else(|| missing("share"))?;
        let most = self.most.or(top.most).ok_or_else(|| missing("most"))?;
        let clear = self.clear.or(top.clear).ok_or_else(|| missing("clear"))?;
        if !(0.0..=1.0).contains(&share) || most == 0 || clear < 0 {
            let what = format!("biomes.yaml: {biome} residents: a number out of range");
            return Err(DataError(what));
        }
        Ok(Residents {
            share,
            most,
            clear,
            respawn: self.respawn_s.or(top.respawn_s).map(Duration::from_secs),
            zone_tags: self.zone_tags.or(top.zone_tags).unwrap_or(false),
        })
    }
}

/// How a biome's hexes hold dungeons (biomes.yaml's `dungeons`, [`crate::adventure::dungeons`]):
/// each value the biome's own row's, or else the file's top row's, today's.
#[derive(Debug, Clone, PartialEq)]
pub struct DungeonRow {
    /// The weights of 0, 1, 2 and up to 5 lair sites in a hex.
    pub lairs: Vec<f64>,
    /// The share of its lair sites that are recipe lairs, from `from_tier` on; `None` draws the
    /// recipe designs among the lair designs.
    pub recipe: Option<f64>,
    /// The chance of a large dungeon in a hex, from `from_tier` on.
    pub large: f64,
    /// The first tier with large dungeons and recipe lairs.
    pub from_tier: ZoneLevel,
    /// Where its lairs stand in the air, with no floor or ramp: the heights of their records
    /// (their boss spots), as deciles from the lowest to the highest; `None` on the ground.
    pub air: Option<[f64; 11]>,
    /// Whether mobs stand at its dungeons' spots: its boss, elites and enemies.
    pub mobs: bool,
    /// How many times the weights' and the chance's dungeons a hex draws: its lair sites are this
    /// many draws by `lairs`, the last one at the factor's fraction, its large dungeon's chance and
    /// its most recipe lairs this many times theirs.
    pub density: f64,
    /// The shares of its dungeons' spots that hold Cursed Skulls in place of a boss
    /// ([`crate::skulls`]).
    pub skulls: SkullShares,
    /// The outposts its hexes stand, each on its level, before their lairs.
    pub outposts: Vec<OutpostRow>,
}

/// An outpost a biome's hexes stand (biomes.yaml's `dungeons.outposts`;
/// [`crate::adventure::dungeons`]): a lone blueprint of the dungeon archive, never drawn among
/// the lairs, with its NPCs and stations and no mob.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutpostRow {
    /// Its blueprint, a path in the archive's `poi` folder without the extension, which names
    /// the kit.
    pub kit: String,
    /// Whether it stands on a two-level zone's upper level, else on the ground under it.
    pub upper: bool,
    /// How many a hex holds: the whole part each time, one more at the fraction's chance.
    pub per_hex: f64,
    /// The dungeon lists (kits.yaml's `spawn_shrines.lists`, each a `lairs` one) of the zones it
    /// stands in; empty, every zone of its biome.
    #[serde(default)]
    pub lists: Vec<String>,
}

impl OutpostRow {
    /// Whether it stands in a zone of the dungeon list `list` (`biome/gen/` or not).
    #[must_use]
    pub fn stands_in(&self, list: &str) -> bool {
        let list = list.strip_prefix(GEN_LISTS).unwrap_or(list);
        self.lists.is_empty() || self.lists.iter().any(|own| own == list)
    }
}

/// The shares of a biome's dungeon spots that hold Cursed Skulls in place of a boss
/// (biomes.yaml's `dungeons.skulls`, [`crate::skulls`]): each spot draws once, with a seed of its
/// own, so a dungeon keeps them for its world's life. A recipe lair's boss and a large dungeon's
/// never hold them (OBSERVED, 0 of 45 each).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkullShares {
    /// Of its lairs' boss spots.
    pub lair: f64,
    /// Of its large dungeons' lesser boss spots (tag 3).
    pub lesser: f64,
}

impl SkullShares {
    /// No skulls at any spot.
    pub const NONE: Self = Self {
        lair: 0.0,
        lesser: 0.0,
    };
}

/// A `dungeons.skulls` of biomes.yaml as written, each share the top row's where it is left out.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkullsRow {
    lair: Option<f64>,
    lesser: Option<f64>,
}

/// A `dungeons` row of biomes.yaml as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DungeonsRow {
    lairs: Option<Vec<f64>>,
    recipe: Option<f64>,
    large: Option<f64>,
    from_tier: Option<u8>,
    air: Option<[f64; 11]>,
    mobs: Option<bool>,
    density: Option<f64>,
    skulls: Option<SkullsRow>,
    outposts: Option<Vec<OutpostRow>>,
}

impl DungeonsRow {
    /// This row of `biome`, each value it leaves out `today`'s, the top row's.
    fn or(self, today: &Self, biome: &str) -> Result<DungeonRow, DataError> {
        let missing = |key: &str| DataError(format!("biomes.yaml: dungeons.{key} is missing"));
        let no_tier = || {
            DataError(format!(
                "biomes.yaml: {biome} dungeons.from_tier is no tier"
            ))
        };
        let tier = self
            .from_tier
            .or(today.from_tier)
            .ok_or_else(|| missing("from_tier"))?;
        let lairs = self.lairs.or_else(|| today.lairs.clone());
        let row = DungeonRow {
            lairs: lairs.ok_or_else(|| missing("lairs"))?,
            recipe: self.recipe.or(today.recipe),
            large: self.large.or(today.large).ok_or_else(|| missing("large"))?,
            from_tier: ZoneLevel::new(tier).ok_or_else(no_tier)?,
            air: self.air.or(today.air),
            mobs: self.mobs.or(today.mobs).unwrap_or(true),
            density: self.density.or(today.density).unwrap_or(1.0),
            skulls: SkullShares {
                lair: (self.skulls.and_then(|own| own.lair))
                    .or(today.skulls.and_then(|top| top.lair))
                    .unwrap_or(0.0),
                lesser: (self.skulls.and_then(|own| own.lesser))
                    .or(today.skulls.and_then(|top| top.lesser))
                    .unwrap_or(0.0),
            },
            // A biome's own: the top row's would stand one biome's outposts in every one.
            outposts: self.outposts.unwrap_or_default(),
        };
        let rising = |air: &[f64; 11]| {
            let inside = air.iter().all(|y| (4.0..=255.0).contains(y));
            inside && air.windows(2).all(|pair| pair[0] <= pair[1])
        };
        if !row.air.as_ref().is_none_or(rising) {
            let what = format!("biomes.yaml: {biome} dungeons.air are no rising heights");
            return Err(DataError(what));
        }
        let share = |value: f64| (0.0..=1.0).contains(&value);
        // 0 to 5 sites: no official hex held more (OBSERVED).
        let weights = row.lairs.len() <= 6 && row.lairs.iter().all(|&w| w >= 0.0 && w.is_finite());
        if !weights || row.lairs.iter().sum::<f64>() <= 0.0 {
            let what = format!("biomes.yaml: {biome} dungeons.lairs are no weights");
            return Err(DataError(what));
        }
        if !(0.0..=10.0).contains(&row.density) {
            let what = format!("biomes.yaml: {biome} dungeons.density is no factor from 0 to 10");
            return Err(DataError(what));
        }
        if !share(row.large) || !row.recipe.is_none_or(share) {
            let what = format!("biomes.yaml: {biome} dungeons.large or recipe is not a share");
            return Err(DataError(what));
        }
        if !share(row.skulls.lair) || !share(row.skulls.lesser) {
            let what = format!("biomes.yaml: {biome} dungeons.skulls are not shares");
            return Err(DataError(what));
        }
        if !(row.outposts.iter()).all(|outpost| (0.0..=5.0).contains(&outpost.per_hex)) {
            let what = format!("biomes.yaml: {biome} dungeons.outposts.per_hex is not 0 to 5");
            return Err(DataError(what));
        }
        let shrines = &KitData::builtin().spawn_shrines;
        let lists = row.outposts.iter().flat_map(|outpost| &outpost.lists);
        if let Some(list) = lists
            .into_iter()
            .find(|list| !matches!(shrines.list(list), Some(ListUse::Lairs)))
        {
            let what = format!(
                "biomes.yaml: {biome} dungeons.outposts.lists: {list} is no lairs list of kits.yaml spawn_shrines.lists"
            );
            return Err(DataError(what));
        }
        Ok(row)
    }
}

/// A tiered mob's strength at one zone level (mob_tiers.yaml's `levels`; [`Data::mob_tier`],
/// [`crate::mobs::TierStats::of`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobTier {
    /// The zone level, 0 to 15.
    pub level: u8,
    /// An ordinary mob's MaxHealth, stat 2.
    pub health: f64,
    /// Its stat 12, which scales its every hit.
    pub outgoing: f32,
    /// Its stat 6, Stability.
    pub stability: f32,
    /// Its stats 0 and 1, PhysicalDamage and SpellDamage, the same.
    pub physical: f32,
    /// Its stat 40, Dark, 0 for none.
    pub dark: f32,
    /// Where the values come from (FACT, OBSERVED, WIKI, INFERRED or ours).
    pub source: String,
}

/// What a role adds to a mob's prefab's health factor and multiplies its stat 12 by
/// (mob_tiers.yaml's `roles`; [`crate::mobs::MobRole`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleFactors {
    /// Added to the prefab's health factor.
    pub health_add: f64,
    /// The stat 12 factor.
    pub damage: f32,
    /// The factor on its level's Dark (stat 40); 1 where the row gives none.
    #[serde(default = "no_factor")]
    pub dark: f32,
    /// Where the values come from.
    pub source: String,
}

/// A factor of 1, a row's default.
fn no_factor() -> f32 {
    1.0
}

/// The roles' factors (mob_tiers.yaml's `roles`), one for each [`crate::mobs::MobRole`].
#[allow(missing_docs)] // mob_tiers.yaml's keys, MobRole's variants
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobRoles {
    pub normal: RoleFactors,
    pub wave: RoleFactors,
    pub mini_boss: RoleFactors,
    pub boss: RoleFactors,
    pub dungeon_boss: RoleFactors,
    pub world_boss: RoleFactors,
    pub clone: RoleFactors,
    pub elite: RoleFactors,
    pub boss_minion: RoleFactors,
}

/// A prefab row of mob_tiers.yaml's `prefabs`: the prefabs it fits, by path (`*` any text) or by
/// behaviour host, and their factors.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrefabFactors {
    /// The paths it fits, `*` standing for any text.
    #[serde(default)]
    pub prefab: Option<String>,
    /// The behaviour host's class it fits (0xDE f0, ASCII case ignored).
    #[serde(default)]
    pub host: Option<String>,
    /// The health factor its role's `health_add` is added to (1 by default).
    #[serde(default = "one")]
    pub health: f64,
    /// Its stat 12 factor (1 by default).
    #[serde(default = "one_f32")]
    pub damage: f32,
    /// Whether it takes the level 0 row whatever its world's level.
    #[serde(default)]
    pub untiered: bool,
    /// Where the values come from.
    pub source: String,
}

impl PrefabFactors {
    /// Whether it fits the prefab at `path` whose behaviour host is `host`.
    fn fits(&self, path: &str, host: Option<&str>) -> bool {
        let by_path = (self.prefab.as_deref()).is_some_and(|pattern| glob(pattern, path));
        let by_host = (self.host.as_deref())
            .is_some_and(|class| host.is_some_and(|host| host.eq_ignore_ascii_case(class)));
        by_path || by_host
    }
}

/// Whether `text` fits `pattern`, each `*` of which stands for any text, ASCII case ignored.
pub fn glob(pattern: &str, text: &str) -> bool {
    matches(&pattern.to_ascii_lowercase(), &text.to_ascii_lowercase())
}

fn one() -> f64 {
    1.0
}

fn one_f32() -> f32 {
    1.0
}

/// A mob born at its own numbers whatever its world's level (mob_tiers.yaml's `fixed`): the level
/// its birth tells, its MaxHealth and the stats it tells, the affixes some of its births take and
/// the experience its kill gives.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedMob {
    /// The prefabs it fits, `*` standing for any text.
    pub prefab: String,
    /// The level its birth tells (0x56 f10).
    pub level: u8,
    /// Its MaxHealth.
    pub health: f64,
    /// The stats its birth tells, by index.
    pub stats: BTreeMap<usize, f32>,
    /// Its births' affixes.
    #[serde(default)]
    pub affixes: Option<Affixes>,
    /// The experience its kill gives before `xp.slowdown`, in place of its zone level's.
    #[serde(default)]
    pub experience: Option<f64>,
    /// Where the values come from.
    pub source: String,
}

/// The affixes of a [`FixedMob`]'s births.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Affixes {
    /// The share of its births that are affixed.
    pub share: f64,
    /// How much larger an affixed one is drawn.
    pub scale: f32,
    /// What some affixed ones are besides, each its share of the affixed.
    #[serde(default)]
    pub kinds: Vec<AffixKind>,
}

/// An affix that changes a [`FixedMob`]'s numbers: its share of the affixed births, and the
/// health and stats it takes in place of the row's.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AffixKind {
    /// Its share of the affixed births.
    pub share: f64,
    /// Its MaxHealth, else the row's.
    #[serde(default)]
    pub health: Option<f64>,
    /// Its stats over the row's, by index.
    #[serde(default)]
    pub stats: BTreeMap<usize, f32>,
}

impl FixedMob {
    /// Its numbers, with the affix `kind`'s over the row's.
    #[must_use]
    pub fn numbers(&self, kind: Option<&AffixKind>) -> crate::tower::MobNumbers {
        let mut stats = self.stats.clone();
        stats.extend(kind.iter().flat_map(|kind| kind.stats.clone()));
        let health = kind.and_then(|kind| kind.health).unwrap_or(self.health);
        crate::tower::MobNumbers { health, stats }
    }

    /// The affix of a birth whose two draws in `[0, 1)` are `draws`: how much larger it is drawn
    /// (1 unaffixed), and the kind it takes, if any.
    #[must_use]
    pub fn affix(&self, draws: [f64; 2]) -> (f32, Option<&AffixKind>) {
        let Some(affixes) = self.affixes.as_ref().filter(|a| draws[0] < a.share) else {
            return (1.0, None);
        };
        let mut left = draws[1];
        let kind = affixes.kinds.iter().find(|kind| {
            left -= kind.share;
            left < 0.0
        });
        (affixes.scale, kind)
    }
}

/// The most slots a [`BossMod`] fills (ours: a mob's 16 less its slot 0).
const MOD_SLOTS: usize = 15;

/// A boss modification (mob_tiers.yaml's `mods`; [`crate::mobs::affixes`]): what an affixed
/// birth that draws it takes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BossMod {
    /// Its name, the WIKI's in lower case.
    pub name: String,
    /// Its weight in the draw (1 by default).
    #[serde(default = "one")]
    pub share: f64,
    /// The tags its birth adds.
    #[serde(default)]
    pub tags: Vec<String>,
    /// What it adds to its boss's health factor, as a role's `health_add`.
    #[serde(default)]
    pub health_add: f64,
    /// Its MovementSpeed factor.
    #[serde(default = "one_f32")]
    pub speed: f32,
    /// What it adds to its boss's stat 12 factor.
    #[serde(default)]
    pub damage_add: f32,
    /// The effects it holds from its birth.
    #[serde(default)]
    pub held: Vec<String>,
    /// The effects it puts on itself each so often while it chases a target.
    #[serde(default)]
    pub every: Vec<ModCast>,
    /// The abilities it takes in its free slots.
    #[serde(default)]
    pub slots: Vec<String>,
    /// The effects its trigger sets off: on whoever's hit it took, a teleport there; with a
    /// trigger on hits it deals, on itself.
    #[serde(default)]
    pub struck: Vec<String>,
    /// What sets its `struck` off; none: every hit it takes.
    #[serde(default)]
    pub trigger: Option<ModTrigger>,
    /// Its 0x102 entries in an affixed birth's spawn, each counting one toward its level's count
    /// (spawn_layers.yaml's `affixes.count`); none counts one.
    #[serde(default)]
    pub entries: Vec<ModEntry>,
    /// The mods it never shares a boss with.
    #[serde(default)]
    pub apart: Vec<String>,
    /// Where the values come from.
    pub source: String,
}

/// What sets a [`BossMod`]'s `struck` off, as its entry's 0x12C s2 holds it: a hit it takes or
/// deals, at `chance`, no sooner than `cooldown` seconds after the last.
#[allow(missing_docs)] // mob_tiers.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModTrigger {
    pub dealt: bool,
    pub cooldown: f32,
    pub chance: f32,
}

/// One 0x102 entry a [`BossMod`] puts in its boss's spawn: an effect of prefab
/// `abilities/npc/affixes/affix` with its trigger component `comp` and its 0x14C, the
/// `particle` at `at` or a pulse's `tint` (its four bytes), and section 2 doubles of the trigger
/// component by field (`crate::mobs::affixes`).
#[allow(missing_docs)] // mob_tiers.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModEntry {
    pub comp: u64,
    pub particle: String,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub tint: Option<[u8; 4]>,
    #[serde(default)]
    pub s2: BTreeMap<u64, f64>,
}

/// An effect a [`BossMod`] puts on its boss each `seconds`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModCast {
    /// The effect's prefab.
    pub effect: String,
    /// Its period.
    pub seconds: f32,
}

impl BossMod {
    /// Whether its numbers change nothing.
    #[must_use]
    pub fn plain_numbers(&self) -> bool {
        self.health_add == 0.0 && self.speed == 1.0 && self.damage_add == 0.0
    }

    /// How much it counts toward its boss's entries: its entries, at least one.
    #[must_use]
    pub fn counts(&self) -> usize {
        self.entries.len().max(1)
    }
}

/// mob_tiers.yaml, read and checked ([`Data::mob_tiers`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MobTiers {
    levels: Vec<MobTier>,
    /// The roles' factors.
    pub roles: MobRoles,
    prefabs: Vec<PrefabFactors>,
    #[serde(default)]
    fixed: Vec<FixedMob>,
    #[serde(default)]
    mods: Vec<BossMod>,
}

impl MobTiers {
    /// The row of `level`.
    #[must_use]
    pub fn level(&self, level: ZoneLevel) -> &MobTier {
        &self.levels[usize::from(level.get())]
    }

    /// The first prefab row that fits the prefab at `path` whose behaviour host is `host`.
    #[must_use]
    pub fn prefab(&self, path: &str, host: Option<&str>) -> Option<&PrefabFactors> {
        self.prefabs.iter().find(|row| row.fits(path, host))
    }

    /// The first `fixed` row that fits the prefab at `path`.
    #[must_use]
    pub fn fixed(&self, path: &str) -> Option<&FixedMob> {
        self.fixed.iter().find(|row| glob(&row.prefab, path))
    }

    /// The boss modifications, in the file's order.
    #[must_use]
    pub fn mods(&self) -> &[BossMod] {
        &self.mods
    }

    /// The table of `text`, refused unless its levels are the 16 zone levels in order, and every
    /// row has a source and numbers in range: health, outgoing, physical and every factor above 0,
    /// stability, Dark and a role's `health_add` 0 or more; each prefab row fits by path or by
    /// host, not both.
    fn parse(text: &str) -> Result<Self, DataError> {
        let tiers: Self = read("mob_tiers.yaml", text)?;
        let fault = |what: String| DataError(format!("mob_tiers.yaml: {what}"));
        let levels = usize::from(ZoneLevel::MAX.get()) + 1;
        if tiers.levels.len() != levels {
            return Err(fault(format!(
                "{} levels, not {levels}",
                tiers.levels.len()
            )));
        }
        let above = |value: f64| value > 0.0 && value.is_finite();
        let from_zero = |value: f64| value >= 0.0 && value.is_finite();
        for (at, row) in tiers.levels.iter().enumerate() {
            if usize::from(row.level) != at {
                return Err(fault(format!("row {at} is level {}", row.level)));
            }
            let numbers = [row.health, row.outgoing.into(), row.physical.into()];
            if !numbers.into_iter().all(above)
                || ![row.stability, row.dark]
                    .map(f64::from)
                    .into_iter()
                    .all(from_zero)
            {
                return Err(fault(format!("level {at}: a number out of range")));
            }
        }
        let roles = &tiers.roles;
        let roles = [
            ("normal", &roles.normal),
            ("wave", &roles.wave),
            ("mini_boss", &roles.mini_boss),
            ("boss", &roles.boss),
            ("dungeon_boss", &roles.dungeon_boss),
            ("world_boss", &roles.world_boss),
            ("clone", &roles.clone),
            ("elite", &roles.elite),
            ("boss_minion", &roles.boss_minion),
        ];
        for (name, role) in roles {
            if !from_zero(role.health_add) || !above(role.damage.into()) {
                return Err(fault(format!("roles.{name}: a number out of range")));
            }
        }
        for (at, row) in tiers.prefabs.iter().enumerate() {
            if row.prefab.is_some() == row.host.is_some() {
                return Err(fault(format!(
                    "prefabs row {at}: not one of prefab and host"
                )));
            }
            if !above(row.health) || !above(row.damage.into()) {
                return Err(fault(format!("prefabs row {at}: a factor not above 0")));
            }
        }
        for row in &tiers.fixed {
            let share = |value: f64| (0.0..=1.0).contains(&value);
            let affixes = row.affixes.iter();
            let kinds = affixes.clone().flat_map(|affixes| &affixes.kinds);
            let stats = (row.stats.iter())
                .chain(kinds.clone().flat_map(|kind| &kind.stats))
                .all(|(&stat, &value)| stat < STAT_COUNT && value.is_finite());
            let healths = kinds.clone().filter_map(|kind| kind.health);
            let fits = usize::from(row.level) < levels
                && std::iter::once(row.health).chain(healths).all(above)
                && stats
                && affixes
                    .clone()
                    .all(|a| share(a.share) && above(a.scale.into()))
                && kinds.clone().all(|kind| share(kind.share))
                && affixes
                    .clone()
                    .all(|a| a.kinds.iter().map(|k| k.share).sum::<f64>() <= 1.0);
            if !fits {
                return Err(fault(format!(
                    "fixed {}: a number out of range",
                    row.prefab
                )));
            }
        }
        let mut names = BTreeSet::new();
        let known: BTreeSet<&str> = tiers.mods.iter().map(|row| row.name.as_str()).collect();
        for row in &tiers.mods {
            let adds = [row.health_add, row.damage_add.into()];
            let periods = row.every.iter().map(|cast| f64::from(cast.seconds));
            let parts = [&row.tags, &row.held, &row.slots, &row.struck]
                .into_iter()
                .flatten()
                .chain(row.every.iter().map(|cast| &cast.effect));
            let trigger = row.trigger.is_none_or(|trigger| {
                trigger.cooldown >= 0.0 && (0.0..=1.0).contains(&trigger.chance)
            });
            let entries = (row.entries.iter())
                .all(|entry| entry.comp > 0 && !entry.particle.trim().is_empty());
            let fits = !row.name.is_empty()
                && names.insert(row.name.as_str())
                && row.share >= 0.0
                && adds.into_iter().all(from_zero)
                && std::iter::once(row.speed.into()).chain(periods).all(above)
                && (parts.clone().next().is_some() || !row.plain_numbers())
                && parts.clone().all(|part| !part.trim().is_empty())
                && row.slots.len() < MOD_SLOTS
                && trigger
                && entries
                && row.apart.iter().all(|other| known.contains(other.as_str()));
            if !fits {
                return Err(fault(format!("mods {}: a part out of range", row.name)));
            }
        }
        let sources = (tiers.levels.iter().map(|row| &row.source))
            .chain(roles.iter().map(|(_, role)| &role.source))
            .chain(tiers.prefabs.iter().map(|row| &row.source))
            .chain(tiers.fixed.iter().map(|row| &row.source))
            .chain(tiers.mods.iter().map(|row| &row.source));
        if sources.into_iter().any(|source| source.trim().is_empty()) {
            return Err(fault("a row without a source".to_owned()));
        }
        Ok(tiers)
    }
}

/// A boss's move beside its basic attack (mobs.yaml's `boss_moves`).
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveTuning {
    pub reach: f32,
    pub area: f32,
    #[serde(rename = "delay_ms", deserialize_with = "millis")]
    pub delay: Duration,
    pub power: f32,
}

/// A boss's moves beside its basic attack (mobs.yaml's `boss_moves`).
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BossMoves {
    pub strong: MoveTuning,
    pub thrown: MoveTuning,
}

/// A mob's mind (tuning.yaml's `ai`), which each mob's seed carries ([`crate::mobs::MobSeed`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ai {
    #[serde(rename = "wake_ms", deserialize_with = "millis")]
    pub wake: Duration,
    /// A Pinnacle's Titan's `wake`.
    #[serde(rename = "titan_wake_ms", deserialize_with = "millis")]
    pub titan_wake: Duration,
    /// A Titan's summon's `wake`.
    #[serde(rename = "summon_wake_ms", deserialize_with = "millis")]
    pub summon_wake: Duration,
    #[serde(rename = "wander_think_ms", deserialize_with = "millis")]
    pub wander_think: Duration,
    pub p_start: f32,
    pub p_turn: f32,
    pub p_continue: f32,
    pub walk_speed: f32,
    pub walk_slow: f32,
    pub wander_tether: f32,
    #[serde(rename = "give_up_ms", deserialize_with = "millis")]
    pub give_up: Duration,
    #[serde(rename = "return_held_ms", deserialize_with = "millis")]
    pub return_held: Duration,
    pub leash_radius: f32,
    pub close_in: f32,
    #[serde(rename = "attack_period_ms", deserialize_with = "millis")]
    pub attack_period: Duration,
    pub hit_reach: f32,
    #[serde(rename = "transform_period_ms", deserialize_with = "millis")]
    pub transform_period: Duration,
    #[serde(rename = "steer_period_ms", deserialize_with = "millis")]
    pub steer_period: Duration,
    /// A Titan's `steer_period` (a `meleeBoss`'s).
    #[serde(rename = "titan_steer_period_ms", deserialize_with = "millis")]
    pub titan_steer_period: Duration,
    pub steer_angle: f32,
    pub surround_radius: f32,
    pub place_reached: f32,
    pub muzzle_height: f32,
    pub aim_height: f32,
    #[serde(rename = "engage_ms", deserialize_with = "millis")]
    pub engage: Duration,
    pub birth_rise: f32,
    pub birth_drop: f32,
    #[serde(rename = "boss_recovery_ms", deserialize_with = "millis")]
    pub boss_recovery: Duration,
    pub crowd_step: f32,
    pub transform_on_steer: bool,
    /// A mob's MovementSpeed: stat 8 of mobs.yaml's birth stats.
    #[serde(skip)]
    pub speed: f32,
}

impl Ai {
    /// A mob's running speed in a chase, in blocks a second: its MovementSpeed times 0.1, the
    /// client's blocks a second for one point of it (INFERRED, mobs/sheet.rs's module docs).
    #[must_use]
    pub fn chase_speed(&self) -> f32 {
        self.speed * 0.1
    }

    /// This mind chasing at `blocks` a second, its MovementSpeed set to match, and walking at that
    /// times its walking slow.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn chasing_at(mut self, blocks: f32) -> Self {
        self.speed = blocks * 10.0;
        self.walk_speed = blocks * self.walk_slow;
        self
    }

    /// This mind of MovementSpeed `speed`, chasing at [`Ai::chase_speed`] and walking at that
    /// times its walking slow.
    #[must_use]
    pub(crate) fn at_speed(mut self, speed: f32) -> Self {
        self.speed = speed;
        self.walk_speed = self.chase_speed() * self.walk_slow;
        self
    }
}

/// An admin's `!spawn` (tuning.yaml's `admin_spawn`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminSpawn {
    pub offsets: Vec<[f32; 3]>,
    pub ahead: f32,
}

/// Every world's mobs (tuning.yaml's `world`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldMobs {
    pub max_mobs: usize,
    pub titan_summons: usize,
    pub mob_view_enter: f32,
    pub mob_view_leave: f32,
}

/// The columns' residents (tuning.yaml's `spawner`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spawner {
    #[serde(rename = "check_ms", deserialize_with = "millis")]
    pub check: Duration,
    pub wake_radius: f32,
    pub sleep_radius: f32,
    #[serde(rename = "sleep_after_ms", deserialize_with = "millis")]
    pub sleep_after: Duration,
    pub awake_per_player: usize,
    pub awake_cap: usize,
    pub populate_per_tick: usize,
}

/// The dungeons' runs, where a hex's lairs may stand and the cells of them a ground keeps
/// (tuning.yaml's `dungeons`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dungeons {
    pub site_tries: u32,
    pub gap: i32,
    pub air_tries: u32,
    pub air_gap: i32,
    pub large_gap: i32,
    pub site_spread: i32,
    pub recipe_most: usize,
    pub wake_reach: i32,
    pub kit_wake_reach: i32,
    pub standing_reach: i32,
    #[serde(rename = "sleep_after_ms", deserialize_with = "millis")]
    pub sleep_after: Duration,
    #[serde(rename = "check_ms", deserialize_with = "millis")]
    pub check: Duration,
    pub enemies: usize,
    pub elites: usize,
    #[serde(rename = "break_removal_ms", deserialize_with = "millis")]
    pub break_removal: Duration,
    pub portal_reach: f32,
    #[serde(rename = "teleporter_delay_ms", deserialize_with = "millis")]
    pub teleporter_delay: Duration,
    #[serde(rename = "quest_portal_delay_ms", deserialize_with = "millis")]
    pub quest_portal_delay: Duration,
    pub interact_reach: f32,
    pub cells_budget: usize,
    pub skull_reach: i32,
}

/// Hits and health (tuning.yaml's `combat`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Combat {
    pub player_damage: f64,
    pub ability_factor: f64,
    #[serde(rename = "remove_after_death_ms", deserialize_with = "millis")]
    pub remove_after_death: Duration,
    #[serde(rename = "regen_period_ms", deserialize_with = "millis")]
    pub regen_period: Duration,
    #[serde(rename = "respawn_delay_ms", deserialize_with = "millis")]
    pub respawn_delay: Duration,
    #[serde(rename = "hit_window_ms", deserialize_with = "millis")]
    pub hit_window: Duration,
    pub respawn_protection: String,
}

/// A player's allies (tuning.yaml's `allies`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allies {
    pub health: f32,
    pub keep_near: f32,
    pub start_after: f32,
    pub speed_step: f32,
    pub follow_margin: f32,
    pub catch_up: f32,
    pub beside: [f32; 2],
    pub behind: f32,
    pub turn: f32,
    pub ground_drop: f32,
    pub grounded_within: f32,
}

/// Loot cubes and the community chests (tuning.yaml's `loot`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loot {
    #[serde(rename = "notice_after_ms", deserialize_with = "millis")]
    pub notice_after: Duration,
    pub notice_items: usize,
    #[serde(rename = "notice_every_ms", deserialize_with = "millis")]
    pub notice_every: Duration,
    #[serde(rename = "lifetime_ms", deserialize_with = "millis")]
    pub lifetime: Duration,
    pub chest_reach: f32,
    #[serde(rename = "pickup_after_ms", deserialize_with = "millis")]
    pub pickup_after: Duration,
    pub pickup_toss_out: f32,
    pub magic_find: MagicFind,
}

/// Magic Find's trigger on a dropped gear piece (tuning.yaml's `loot.magic_find`,
/// [`crate::drops`]): each step's chance is the looter's MagicFind times `per_point`,
/// at most `most_chance`.
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagicFind {
    pub per_point: f32,
    pub most_chance: f32,
}

impl MagicFind {
    /// The chance of each step for a looter of `magic_find`, from 0 to `most_chance`.
    #[must_use]
    pub fn chance(&self, magic_find: f32) -> f32 {
        (magic_find * self.per_point).clamp(0.0, self.most_chance)
    }
}

/// Experience (tuning.yaml's `xp`): `kill` and `lair` hold one amount
/// for each zone level.
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Xp {
    pub slowdown: f64,
    pub kill: [u32; 16],
    pub lair: [u32; 16],
    pub dungeon_factor: f64,
    pub boss: BossKills,
    pub level_cap: bool,
    pub cap_clears: bool,
    pub above: Above,
    pub rested: crate::rested::Rested,
}

/// Difficulty pay (tuning.yaml's `xp.above`, ours): a grant counted at a zone level below its
/// world's, as a capped kill's or clear's, is multiplied by (the ordinary mob's health at the
/// world's level ÷ at the counted one) ^ `exponent` (mob_tiers.yaml), the world's level taken at
/// most `tiers` above the counted one, the factor at most `most`.
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Above {
    pub exponent: f64,
    pub tiers: u8,
    pub most: f64,
}

impl Above {
    /// The factor of a grant in a world of zone level `zone` counted at `counted`, by `tiers`'
    /// healths; 1 where `counted` is `zone` or above.
    #[must_use]
    pub fn factor(&self, zone: ZoneLevel, counted: ZoneLevel, tiers: &MobTiers) -> f64 {
        if zone <= counted {
            return 1.0;
        }
        let top = zone.get().min(counted.get().saturating_add(self.tiers));
        let top = ZoneLevel::new(top).unwrap_or(zone);
        let ratio = tiers.level(top).health / tiers.level(counted).health;
        ratio.powf(self.exponent).clamp(1.0, self.most)
    }
}

/// What a boss's death pays, in kills (tuning.yaml's `xp.boss`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BossKills {
    pub lair: f64,
    pub dungeon: f64,
}

impl Xp {
    /// What a grant of `official` experience, its boosts in, pays: divided by `slowdown`,
    /// rounded, at least 1 when it is above 0.
    #[must_use]
    pub fn slowed(&self, official: f64) -> u32 {
        if official <= 0.0 {
            return 0;
        }
        let amount = (official / self.slowdown).round().min(f64::from(u32::MAX)) as u32;
        amount.max(1)
    }

    /// The zone level a grant of a class at `class_level` counts in a world of zone level `zone`:
    /// with `capped`, at most the highest one the class level is recommended for
    /// ([`ZoneLevel::highest_for_class`]).
    #[must_use]
    pub fn counted(zone: ZoneLevel, class_level: u32, capped: bool) -> ZoneLevel {
        if capped {
            zone.min(ZoneLevel::highest_for_class(class_level))
        } else {
            zone
        }
    }
}

/// TRV mastery (tuning.yaml's `mastery`): every grant of play is the
/// files' points divided by `slowdown` (`libretrv_content::tables::MasteryTable::grant`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MasteryPace {
    pub slowdown: f64,
}

/// A player's scale, trvd's player base stats and the effects a jump and a placed block put on
/// a player (tuning.yaml's `player`, [`Data::player_scale`], [`Data::player_base_stats`],
/// [`Data::player_jump_effects`], [`Data::player_place_effects`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    scale: f32,
    #[serde(deserialize_with = "unique")]
    base_stats: BTreeMap<u64, f32>,
    jump_effects: Vec<String>,
    place_effects: Vec<String>,
}

/// Rolled gear (tuning.yaml's `gear`): each stat's value at its rarity's tier 1, in the order of
/// [`STAT_NAMES`], where a roll lands in its range, and what a level adds to a new piece's roll.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "GearFile")]
pub struct Gear {
    pub(crate) ranges: Vec<(StatKind, f32)>,
    pub(crate) roll_floor: f32,
    pub(crate) level_gain: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GearFile {
    #[serde(deserialize_with = "unique")]
    ranges: BTreeMap<String, f32>,
    roll_floor: f32,
    level_gain: f64,
}

impl TryFrom<GearFile> for Gear {
    type Error = String;

    /// Each of [`STAT_NAMES`] takes its range; a name missing or of no stat is refused.
    fn try_from(file: GearFile) -> Result<Self, String> {
        let mut ranges = file.ranges;
        let resolved = STAT_NAMES
            .iter()
            .map(|(kind, name)| match ranges.remove(*name) {
                Some(unit) => Ok((*kind, unit)),
                None => Err(format!("gear.ranges lacks {name}")),
            })
            .collect::<Result<_, _>>()?;
        if let Some(name) = ranges.keys().next() {
            return Err(format!("gear.ranges.{name} is not a stat of gear"));
        }
        Ok(Self {
            ranges: resolved,
            roll_floor: file.roll_floor,
            level_gain: file.level_gain,
        })
    }
}

/// Worn blocks and placed objects (tuning.yaml's `wear`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wear {
    #[serde(rename = "regrow_after_ms", deserialize_with = "millis")]
    pub regrow_after: Duration,
    pub regrow_share: f64,
    pub object_max_health: u32,
    pub max_worn_blocks: usize,
    pub trample_power: u32,
}

/// Crafting at a station (tuning.yaml's `crafting`, [`crate::crafting`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Crafting {
    pub station_reach: f32,
}

/// A cornerstone's claim (tuning.yaml's `cornerstones`, crate::cornerstone).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cornerstones {
    #[serde(rename = "layer_step_ms", deserialize_with = "millis")]
    pub layer_step: Duration,
    #[serde(rename = "ready_after_ms", deserialize_with = "millis")]
    pub ready_after: Duration,
    #[serde(rename = "light_step_ms", deserialize_with = "millis")]
    pub light_step: Duration,
}

/// Gardening on a cornerstone (tuning.yaml's `gardening`, [`crate::garden`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gardening {
    pub sweep_ms: i64,
    pub see_through: Vec<u16>,
    pub max_plants_per_lot: usize,
    pub facing: u32,
    pub hold_slack_ms: u64,
    pub max_sweep_steps: u32,
    pub badge_recipe: String,
    pub badge_tag: String,
}

/// A trap block's row (traps.yaml's `kinds`, [`crate::traps`]): its behaviour.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "behaviour", rename_all = "snake_case")]
pub enum Trap {
    /// It acts on a player whose box meets its cell.
    Touch(Touch),
    /// It shoots out of its front while its dungeon is awake ([`crate::traps`]).
    Line(Line),
    /// It lobs at the nearest player while its dungeon is awake ([`crate::traps`]).
    Aimed(Aimed),
    /// It drops on a player under it while its dungeon is awake ([`crate::traps`]).
    Falling(Falling),
    /// It stands until its dungeon is cleared or its part's quests end, then turns to air
    /// ([`crate::traps`]).
    Gate,
}

/// A line row's shot (traps.yaml): its `prefab` out of its cell's front once a `period`, in its
/// value's slot, value × `step`, at `speed` along its front and for `life` seconds when it flies.
#[allow(missing_docs)] // traps.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub prefab: String,
    #[serde(rename = "period_ms", deserialize_with = "millis")]
    pub period: Duration,
    #[serde(rename = "step_ms", deserialize_with = "millis")]
    pub step: Duration,
    #[serde(default)]
    pub speed: f32,
    pub life: Option<f32>,
}

/// An aimed row's shots (traps.yaml): the entry of `shots` that names its cell's value, its
/// `prefab` once its `period`, in its value's slot, (value & 3) × `step`, at `speed` under the
/// entry's `gravity` for `life` seconds: lobbed when its path comes within `near` of where its
/// target will be, or with no gravity shot straight at where its target will be.
#[allow(missing_docs)] // traps.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aimed {
    pub shots: Vec<AimedShot>,
    #[serde(rename = "step_ms", deserialize_with = "millis")]
    pub step: Duration,
    pub speed: f32,
    pub life: f32,
    pub near: f32,
}

impl Aimed {
    /// The entry of the cell value `value`; `None` for a value no entry names.
    #[must_use]
    pub fn shot(&self, value: u32) -> Option<&AimedShot> {
        self.shots.iter().find(|shot| shot.values.contains(&value))
    }
}

/// One of an aimed row's entries (traps.yaml): the cell values it is for, its `prefab`, its
/// `gravity` (0 a straight shot), its `period` and its `speed` over the row's.
#[allow(missing_docs)] // traps.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AimedShot {
    pub values: Vec<u32>,
    pub prefab: String,
    pub gravity: f32,
    #[serde(rename = "period_ms", deserialize_with = "millis")]
    pub period: Duration,
    #[serde(default)]
    pub speed: Option<f32>,
}

impl AimedShot {
    /// Its speed: its own, else its row's `aimed`.
    #[must_use]
    pub fn speed_in(&self, aimed: &Aimed) -> f32 {
        self.speed.unwrap_or(aimed.speed)
    }
}

/// A falling row's drop (traps.yaml): with a player in its cell's box grown `side` in x and z and
/// `below` down, its value goes to 1, and `drop_after` later its cell to air as its `prefab` drops
/// drifting `drift` along its front; with a player near but none in it, it looks again `look`
/// later.
#[allow(missing_docs)] // traps.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Falling {
    pub prefab: String,
    #[serde(rename = "look_ms", deserialize_with = "millis")]
    pub look: Duration,
    #[serde(rename = "drop_after_ms", deserialize_with = "millis")]
    pub drop_after: Duration,
    pub side: f32,
    pub below: f32,
    pub drift: f32,
}

/// What every trap that shoots or drops shares (traps.yaml's `shared`, [`crate::traps`]).
#[allow(missing_docs)] // traps.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrapShared {
    pub reach: f32,
    #[serde(rename = "idle_look_ms", deserialize_with = "millis")]
    pub idle_look: Duration,
    pub muzzle: f32,
    pub mask: i64,
}

/// What a touch trap does to a player whose box meets its cell (traps.yaml's `on_touch`).
#[allow(missing_docs)] // traps.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "on_touch", rename_all = "snake_case", deny_unknown_fields)]
pub enum Touch {
    /// It hurts it by a `share` of its most health, picked by the cell's value & 7 (none past the
    /// list), and again every `repeat` while it touches one.
    Hit {
        share: Vec<f32>,
        #[serde(rename = "repeat_ms", deserialize_with = "millis")]
        repeat: Duration,
    },
    /// Its cell turns to air `after` its first touch.
    Vanish {
        #[serde(rename = "after_ms", deserialize_with = "millis")]
        after: Duration,
    },
    /// It gives it the effect of `effects` its cell's value & `value_mask` picks, when it first
    /// meets the cell and every `repeat` while it meets one, unless it holds that effect.
    Effect {
        value_mask: u32,
        effects: BTreeMap<u32, String>,
        #[serde(rename = "repeat_ms", deserialize_with = "millis")]
        repeat: Duration,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrapsFile {
    shared: TrapShared,
    #[serde(deserialize_with = "unique")]
    kinds: BTreeMap<u16, Trap>,
}

/// tuning.yaml, read and checked ([`Data::tuning`]).
#[allow(missing_docs)] // tuning.yaml's sections
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tuning {
    pub ai: Ai,
    pub admin_spawn: AdminSpawn,
    pub world: WorldMobs,
    pub spawner: Spawner,
    pub dungeons: Dungeons,
    pub combat: Combat,
    pub player: Player,
    pub allies: Allies,
    pub loot: Loot,
    pub xp: Xp,
    pub mastery: MasteryPace,
    pub gear: Gear,
    pub wear: Wear,
    pub crafting: Crafting,
    pub cornerstones: Cornerstones,
    pub gardening: Gardening,
    pub walks: Walks,
    pub flask: Flask,
    pub ore: OreTuning,
    pub dark_heart: DarkHeart,
    pub void: VoidTuning,
    pub turf: TurfTuning,
    pub sky_water: SkyWaterTuning,
    pub land_pools: LandPoolsTuning,
    pub caches: Caches,
    pub tether: TetherTuning,
    pub flakbeard: FlakbeardTuning,
}

/// Flakbeard, the Drowned World's open-isles world boss, a mini-boss in dragon form (tuning.yaml's
/// `flakbeard`; [`crate::spawner::flakbeard`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlakbeardTuning {
    pub world_rate: f32,
    pub mob: String,
    pub ground: crate::worlds::Biome,
    pub lair_gap: f32,
    pub rings: u32,
    pub open_radius: i32,
    pub open_rise: i32,
    pub tries: u32,
}

/// The tether groups (tuning.yaml's `tether`; libretrvd's `world/host/tether.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TetherTuning {
    /// The most players a group holds.
    pub size: usize,
    /// How near, in blocks, an invite's target stands.
    pub reach: f32,
    /// The refusals of one inviter's invites that hold its next ones back.
    pub declines: u32,
    /// How long, in seconds, those refusals count.
    pub declines_s: f64,
}

/// The most trvd's caches keep (tuning.yaml's `caches`): what each drops it remakes when it is
/// read again, the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Caches {
    /// The cells of dungeon pieces read from their files, every kit source's together
    /// (`crate::dungeons::FilePieces`).
    pub piece_cells: usize,
    /// The MiB of encoded map columns a world keeps.
    pub column_memo_mib: usize,
    /// The map columns whose cell classes a world keeps; `None` keeps every one.
    pub kept_class_columns: Option<usize>,
}

impl Caches {
    /// [`Caches::column_memo_mib`] in bytes.
    #[must_use]
    pub fn column_memo_bytes(&self) -> usize {
        self.column_memo_mib.saturating_mul(1 << 20)
    }
}

/// The Sky Realm's water at generation (tuning.yaml's `sky_water`,
/// [`crate::adventure::sky::water`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkyWaterTuning {
    pub reach: i32,
    pub seek: i32,
    pub cells_most: usize,
    pub pool_share: f64,
    pub pool: String,
}

/// The land worlds' fishing pools at generation (tuning.yaml's `land_pools`,
/// [`crate::adventure::pools`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LandPoolsTuning {
    pub spacing: f64,
    pub reach: i32,
    pub layers: BTreeMap<String, PoolLayerRow>,
    /// The families under `placeable/fishingpools/<liquid>/`, each with its weight.
    pub pools: Vec<(String, u32)>,
}

/// One `fishingpools_*` layer of tuning.yaml's `land_pools`.
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolLayerRow {
    pub liquid: String,
    /// Its pools per 10,000 surface columns of a biome path `rates` does not name (none when
    /// left out).
    #[serde(default)]
    pub rate: f64,
    /// A biome path's own rule, by the path's last part.
    #[serde(default)]
    pub rates: BTreeMap<String, PathPoolsRow>,
    #[serde(default)]
    pub reach: Option<i32>,
    /// The surfaces its pools stand on.
    #[serde(default)]
    pub on: PoolSurface,
    /// Its families where a path's rule names none, in place of `land_pools.pools`.
    #[serde(default)]
    pub families: Option<BTreeMap<String, u32>>,
    #[serde(default, rename = "src")]
    pub source: Option<String>,
}

/// A biome path's own pools in a layer of tuning.yaml's `land_pools`: its rate per 10,000 surface
/// columns (0 for none), and in place of the layer's, its spacing, its families and the least
/// distance of a pool from any column that does not hold the surface (none when left out).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathPoolsRow {
    pub rate: f64,
    #[serde(default)]
    pub spacing: Option<f64>,
    #[serde(default)]
    pub families: Option<BTreeMap<String, u32>>,
    #[serde(default)]
    pub shore: Option<i32>,
    #[serde(default, rename = "src")]
    pub source: Option<String>,
}

/// The surfaces a pool layer's pools stand on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolSurface {
    /// Any surface of the layer's liquid.
    #[default]
    Any,
    /// Only the sea's top: a surface at the ground's sea level.
    SeaTop,
}

/// A player below the world (tuning.yaml's `void`, [`crate::void_rescue`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoidTuning {
    pub below: f32,
    pub below_map: f32,
    pub stand_slack: f32,
    #[serde(rename = "again_after_ms", deserialize_with = "millis")]
    pub again_after: Duration,
}

/// The grass and dirt tick around the players (tuning.yaml's `turf`, `libretrv_world::grow`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurfTuning {
    #[serde(rename = "every_ms", deserialize_with = "millis")]
    pub every: Duration,
    pub reach: f32,
    pub height: i32,
    pub to_dirt: f64,
    pub to_grass: f64,
}

/// A Sky Realm lair's Dark Heart (tuning.yaml's `dark_heart`, [`crate::dark_hearts`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DarkHeart {
    #[serde(rename = "last_ms", deserialize_with = "millis")]
    pub last: Duration,
    #[serde(rename = "removal_ms", deserialize_with = "millis")]
    pub removal: Duration,
    pub experience: f64,
    pub reach: f32,
}

/// The ore (tuning.yaml's `ore`, [`crate::adventure::ore`]).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OreTuning {
    /// The size of every ore node against the official one ([`crate::adventure::ore::NodeScale`]).
    pub node_scale: crate::adventure::ore::NodeScale,
}

/// The flask (tuning.yaml's `flask`, [`crate::flask`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flask {
    /// A vial's use cooldown in seconds by its key, in place of its 0x10E f3: by Q and by its own
    /// trigger alike. A vial with no row keeps its file's (0 on every vial, FACT).
    pub use_cooldowns: BTreeMap<String, f64>,
}

/// The walks brains ask of the terrain (tuning.yaml's `walks`, [`crate::walks`]).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Walks {
    pub pops_per_tick: usize,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Props {
    chests: Chests,
    chest_per_hit: u8,
    completion: String,
    outside: String,
    teleporter: String,
    shadow_chest: String,
    quest_chest: String,
    skulls: String,
    dark_heart: String,
    prism: String,
    vault: String,
}

/// A dungeon boss's chest by its kit's class (biomes.yaml `props.chests`), and the chests a kill
/// row may name in place of its class's (`own`, [`Prop::OwnChest`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Chests {
    lair: String,
    recipe: String,
    large: String,
    #[serde(default)]
    own: Vec<String>,
}

/// data/loot.yaml: what loot gives.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootRules {
    /// Who gets a source's loot.
    pub near: LootNear,
    /// Its gear rules.
    pub gear: LootGear,
    /// The gem box of a `gem_box` roll by zone level, under `item/lootbox/gems/`: the generic
    /// box, `tier<N>_generic`.
    pub gem_boxes: BTreeMap<u8, String>,
    /// A gem world's colour of its gem boxes, by its adventure2 file's key ([`LootRules::gem_box`]).
    #[serde(default)]
    pub gem_box_colours: BTreeMap<String, String>,
    /// The Gearcrafter's Vault's.
    pub vault: LootVault,
    /// What a broken block gives beside its own item.
    pub blocks: BlockLoot,
    /// The rows of the weekday Daily Bonus's loot tables ([`crate::loot_tags`]).
    #[serde(default)]
    pub daily_bonus: crate::loot_tags::DailyLoot,
}

impl LootRules {
    /// The gem box a `gem_box` roll gives at zone level `zone` in the world of the adventure2 file
    /// `world` (its key): its tier, in the world's colour where `gem_box_colours` names one (the
    /// Drowned World's `tier9_blue` at level 12), else the generic box; `None` at a level of none.
    #[must_use]
    pub fn gem_box(&self, zone: u8, world: Option<&str>) -> Option<String> {
        let generic = self.gem_boxes.get(&zone)?;
        let colour = world.and_then(|world| self.gem_box_colours.get(world));
        let tier = generic.strip_suffix(GENERIC_GEM_BOX).unwrap_or(generic);
        Some(match colour {
            Some(colour) => format!("item/lootbox/gems/{tier}{colour}"),
            None => format!("item/lootbox/gems/{generic}"),
        })
    }
}

/// The end of a generic gem box's name, which a world's colour takes the place of.
const GENERIC_GEM_BOX: &str = "generic";

/// loot.yaml's `blocks`: what a broken block gives beside its own item ([`crate::drops::of_break`]),
/// each a list of loot_tags.yaml rolls.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockLoot {
    /// The plant kinds whose break rolls its biome's `plants`.
    pub plant_kinds: Vec<u16>,
    /// A broken plant's rolls by the biome it grew in.
    pub plants: BTreeMap<Biome, Vec<crate::loot_tags::Roll>>,
    /// A broken plant's rolls in a biome `plants` leaves out.
    #[serde(default)]
    pub plants_elsewhere: Vec<crate::loot_tags::Roll>,
    /// A broken ore's rolls beside its own item, by its model's name.
    pub ores: BTreeMap<String, Vec<crate::loot_tags::Roll>>,
    /// Every broken ore's rolls beside its model's.
    pub any_ore: Vec<crate::loot_tags::Roll>,
    /// The item an ore value gives where its model's name names none ([`crate::drops::of_ore`]).
    #[serde(default)]
    pub ore_items: BTreeMap<u32, String>,
}

impl BlockLoot {
    /// Its first fault: an ore that is no ore model, or a roll's ([`crate::loot_tags::Roll`]).
    fn fault(&self) -> Option<String> {
        let models = crate::adventure::underground::ORE_MODELS;
        let unknown = (self.ores.keys()).find(|ore| !models.iter().any(|(_, name)| name == ore));
        if let Some(ore) = unknown {
            return Some(format!("blocks.ores: {ore} is no ore model"));
        }
        let plants =
            (self.plants.iter()).map(|(biome, rolls)| (format!("plants.{biome:?}"), rolls));
        let ores = (self.ores.iter()).map(|(ore, rolls)| (format!("ores.{ore}"), rolls));
        let any = std::iter::once(("any_ore".to_owned(), &self.any_ore));
        let elsewhere = std::iter::once(("plants_elsewhere".to_owned(), &self.plants_elsewhere));
        let mut rolls = plants.chain(ores).chain(any).chain(elsewhere);
        rolls.find_map(|(key, rolls)| {
            let fault = rolls.iter().find_map(crate::loot_tags::Roll::fault)?;
            Some(format!("blocks.{key}: {fault}"))
        })
    }
}

/// loot.yaml's `near`: each player near a source gets its own loot.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootNear {
    /// The most players who get one source's loot, its own player first.
    pub most: usize,
    /// How near a player must stand to a source with no 0x4E, in blocks.
    pub reach: f32,
}

/// Where a row of loot.yaml comes from: an evidence marker, one of the wiki's two sources, or ours.
#[allow(missing_docs)] // the markers
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Marker {
    #[serde(rename = "FACT")]
    Fact,
    #[serde(rename = "OBSERVED")]
    Observed,
    #[serde(rename = "WIKI-x")]
    WikiX,
    #[serde(rename = "WIKI-pn")]
    WikiPn,
    #[serde(rename = "INFERRED")]
    Inferred,
    #[serde(rename = "ours")]
    Ours,
}

/// A weighted draw of loot.yaml: each key's weight, beside its row's `src`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(bound(deserialize = "K: Deserialize<'de> + Ord"))]
pub struct Weights<K: Ord> {
    /// Where its weights come from.
    pub src: Marker,
    /// Each key's weight.
    #[serde(flatten)]
    pub weights: BTreeMap<K, u32>,
}

impl<K: Ord + Copy> Weights<K> {
    /// Its weights' sum.
    fn total(&self) -> u32 {
        self.weights.values().sum()
    }

    /// One key drawn by weight; `None` when the weights sum to 0.
    pub(crate) fn draw(&self, dice: &mut crate::gear::Dice) -> Option<K> {
        let mut at = u32::try_from(dice.below(i64::from(self.total()))).ok()?;
        for (&key, &weight) in &self.weights {
            if at < weight {
                return Some(key);
            }
            at -= weight;
        }
        None
    }
}

/// A rarity of loot.yaml's `gear.rarity` and `gear.shadow`, a rarity's name, or `Shadow`, a draw
/// of `gear.shadow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DropRarity {
    /// That rarity ([`item_rarity`]).
    Is(i64),
    /// A draw of `gear.shadow`.
    Shadow,
}

impl<'de> Deserialize<'de> for DropRarity {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        if name == "Shadow" {
            return Ok(Self::Shadow);
        }
        let found = item_rarity::ALL.iter().find(|(_, known)| *known == name);
        let refused = || serde::de::Error::custom(format!("{name} is not a rarity"));
        found.map(|(value, _)| Self::Is(*value)).ok_or_else(refused)
    }
}

/// A star count of loot.yaml's `gear.stars`, a key of a flattened map, which serde hands over as
/// text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stars(pub i64);

impl<'de> Deserialize<'de> for Stars {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let refused = |_| serde::de::Error::custom(format!("{text} is not a star count"));
        text.parse().map(Self).map_err(refused)
    }
}

/// A row of loot.yaml's `gear.rarity`: the zone levels it holds at, both inclusive, and its
/// weights.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RarityRow {
    /// Its lowest and highest zone level.
    pub zones: [u8; 2],
    /// The highest rarity Magic Find raises a piece to there ([`crate::drops`]).
    pub most: DropRarity,
    /// Its rarities' weights.
    #[serde(flatten)]
    pub weights: Weights<DropRarity>,
}

/// loot.yaml's `vault`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootVault {
    /// Which Gearcrafting tier its Lucky! piece and every gearcraft tree see, `official` or
    /// `souls`; any other word refuses the file.
    pub route: VaultRoute,
}

/// loot.yaml's `gear`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootGear {
    /// A 0x4E f7 under 1 is the chance of a piece times this ([`crate::drops::piece_count`]).
    pub mob_scale: f32,
    /// A dropped piece's rarity by zone level, every level in one row, in order.
    pub rarity: Vec<RarityRow>,
    /// A world kind's own row (its store name), in place of its zone level's.
    #[serde(default)]
    pub worlds: BTreeMap<String, Weights<DropRarity>>,
    /// The Shadow tier of a `Shadow` draw.
    pub shadow: Weights<DropRarity>,
    /// A dropped piece's stars.
    pub stars: Weights<Stars>,
    /// The stars of a gearcraft's crafted piece ([`crate::gearcraft`]).
    pub crafted_stars: i64,
    /// The stars of a gearcraft's vault piece.
    pub vault_stars: i64,
    /// The loot pool groups a made piece's look comes from.
    pub looks: LootLooks,
    /// Crystal gear's chances ([`crate::drops`]).
    #[serde(default)]
    pub crystal: LootCrystal,
}

/// loot.yaml's `gear.crystal`: the chance that a piece made in an adventure world is a Crystal
/// piece instead ([`crate::drops`]), and the pieces it is one of.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootCrystal {
    /// A piece's item path, `<slot>` one of `slots` and `<level>` its Crystal level, 1 to 5.
    pub piece: String,
    /// The slots of `piece`.
    pub slots: Vec<String>,
    /// The lowest zone level whose adventure worlds list the `crystal_gear_generator` service.
    pub service_from: u8,
    /// The chances, each of one Crystal level.
    pub rows: Vec<CrystalRow>,
}

/// A row of loot.yaml's `gear.crystal.rows`: a percent chance per piece made where it holds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrystalRow {
    /// Crystal1 to Crystal5.
    pub rarity: DropRarity,
    /// Its percent chance per piece.
    pub chance: f32,
    /// Its lowest and highest zone level.
    pub zones: [u8; 2],
    /// The biomes it holds in, any when left out.
    #[serde(default)]
    pub biomes: Vec<Biome>,
    /// The sources it holds for, any when left out.
    #[serde(default)]
    pub from: Vec<crate::loot_tags::Source>,
    /// Where its chance comes from.
    pub src: Marker,
}

impl CrystalRow {
    /// Its rarity, a `KItemRarity`.
    #[must_use]
    pub fn level(&self) -> i64 {
        match self.rarity {
            DropRarity::Is(rarity) => rarity,
            DropRarity::Shadow => item_rarity::NONE,
        }
    }

    /// Whether it holds for a piece of `source` made at zone level `level` in `biome`.
    #[must_use]
    pub fn holds(
        &self,
        level: u8,
        biome: Option<Biome>,
        source: Option<crate::loot_tags::Source>,
    ) -> bool {
        let [low, high] = self.zones;
        let biome = self.biomes.is_empty() || biome.is_some_and(|b| self.biomes.contains(&b));
        let from = self.from.is_empty() || source.is_some_and(|s| self.from.contains(&s));
        (low..=high).contains(&level) && biome && from
    }
}

impl LootCrystal {
    /// The item paths of its pieces of the Crystal `rarity`, one per slot.
    pub fn pieces(&self, rarity: i64) -> impl Iterator<Item = String> + '_ {
        let level = rarity - item_rarity::CRYSTAL1 + 1;
        self.slots.iter().map(move |slot| {
            (self.piece.replace("<slot>", slot)).replace("<level>", &level.to_string())
        })
    }

    /// The first fault: a row of no Crystal level, a chance off 0 to 100, zones past the highest
    /// or backwards, or rows with no piece.
    fn fault(&self) -> Option<String> {
        let crystal = item_rarity::CRYSTAL1..=item_rarity::CRYSTAL5;
        let max = ZoneLevel::MAX.get();
        let fault = self.rows.iter().find_map(|row| {
            let [low, high] = row.zones;
            if !crystal.contains(&row.level()) {
                Some(format!("{:?} is no Crystal level", row.rarity))
            } else if !(0.0..=100.0).contains(&row.chance) {
                Some(format!("chance {} is not from 0 to 100", row.chance))
            } else if low > high || high > max {
                Some(format!("zones {low} to {high} run backwards or past {max}"))
            } else {
                None
            }
        });
        let pieceless =
            !self.rows.is_empty() && (self.slots.is_empty() || !self.piece.contains("<level>"));
        let fault = fault.or_else(|| pieceless.then(|| "rows with no piece".to_owned()));
        fault.map(|fault| format!("gear.crystal: {fault}"))
    }
}

/// loot.yaml's `gear.looks`: the groups of the loot pools (`prefabs/loot/<item type>`) a made
/// piece's look is drawn from ([`crate::drops::look_of`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootLooks {
    /// The percent chance that a piece which fell in a biome of `biomes` takes that biome's
    /// group rather than its rarity's.
    pub biome_share: f32,
    /// The group of each rarity row, a rarity taking the highest row at or below it (the first
    /// row below them all).
    pub rarities: BTreeMap<DropRarity, String>,
    /// The group of each biome that has one.
    pub biomes: BTreeMap<Biome, String>,
    /// A gearcraft's piece's groups.
    pub crafted: Vec<String>,
}

impl LootLooks {
    /// The group of a piece drawn at `rarity`: the highest row's at or below it, else the
    /// first's; `None` with no rows.
    #[must_use]
    pub fn of_rarity(&self, rarity: i64) -> Option<&str> {
        let rows = self.rarities.iter().filter_map(|(key, group)| match key {
            DropRarity::Is(own) => Some((*own, group.as_str())),
            DropRarity::Shadow => None,
        });
        let below = rows.clone().rfind(|(own, _)| *own <= rarity);
        below
            .or_else(|| rows.clone().next())
            .map(|(_, group)| group)
    }

    /// The first fault: a share off 0 to 100, a `Shadow` row, no rarity row, no crafted group.
    fn fault(&self) -> Option<String> {
        if !(0.0..=100.0).contains(&self.biome_share) {
            return Some(String::from("gear.looks.biome_share is not from 0 to 100"));
        }
        if self.rarities.contains_key(&DropRarity::Shadow) {
            return Some(String::from("gear.looks.rarities: Shadow is no rarity"));
        }
        if self.rarities.is_empty() || self.crafted.is_empty() {
            return Some(String::from(
                "gear.looks: no rarity row or no crafted group",
            ));
        }
        None
    }
}

impl LootGear {
    /// A dropped piece's rarity in a world of `kind` at zone level `level`, drawn with `dice`:
    /// the draw of the kind's own row, else of the level's, a `Shadow` one's of `shadow`; `None`
    /// only for data [`Data::check`] refuses.
    pub(crate) fn rarity_at(
        &self,
        kind: libretrv_store::WorldKind,
        level: u8,
        dice: &mut crate::gear::Dice,
    ) -> Option<i64> {
        let own = self.worlds.get(kind.as_str());
        let row = own.or_else(|| {
            let row = self.rarity.iter().find(|row| row.zones[1] >= level);
            row.map(|row| &row.weights)
        });
        match row?.draw(dice)? {
            DropRarity::Is(rarity) => Some(rarity),
            DropRarity::Shadow => match self.shadow.draw(dice)? {
                DropRarity::Is(rarity) => Some(rarity),
                DropRarity::Shadow => None,
            },
        }
    }

    /// The highest rarity Magic Find raises a piece dropped at zone level `level` to: its row's
    /// `most`.
    pub(crate) fn most_at(&self, level: u8) -> i64 {
        let row = self.rarity.iter().find(|row| row.zones[1] >= level);
        match row.map(|row| row.most) {
            Some(DropRarity::Is(rarity)) => rarity,
            _ => 0,
        }
    }

    /// The first fault of its rarities and stars: a row past the highest zone level, a zone level
    /// with no row or with two, a `most` that is no rarity, a world row of no world kind, a
    /// `shadow` key that is no Shadow tier, a star count off a piece's levels, weights that sum
    /// to 0.
    fn fault(&self) -> Option<String> {
        let kinds = self.worlds.keys();
        if let Some(kind) = kinds
            .into_iter()
            .find(|kind| kind.parse::<libretrv_store::WorldKind>().is_err())
        {
            return Some(format!("gear.worlds: {kind} is no world kind"));
        }
        let (mut next, max) = (0, ZoneLevel::MAX.get());
        for &RarityRow {
            zones: [low, high],
            most,
            ..
        } in &self.rarity
        {
            if most == DropRarity::Shadow {
                return Some(format!(
                    "gear.rarity: zones {low} to {high}: most is no rarity"
                ));
            }
            if high > max {
                return Some(format!("gear.rarity: zones {low} to {high} go past {max}"));
            }
            if low != next || high < low {
                return Some(format!(
                    "gear.rarity: zones {low} to {high} leave a gap or overlap"
                ));
            }
            next = high.saturating_add(1);
        }
        if next != max + 1 {
            return Some(format!("gear.rarity: zone {next} has no row"));
        }
        let shadow = item_rarity::SHADOW1..=item_rarity::SHADOW5;
        let tier = |key: &&DropRarity| matches!(key, DropRarity::Is(r) if shadow.contains(r));
        if let Some(key) = self.shadow.weights.keys().find(|key| !tier(key)) {
            return Some(format!("gear.shadow: {key:?} is not a Shadow tier"));
        }
        let mut stars = self.stars.weights.keys().map(|stars| stars.0);
        if let Some(stars) = stars.find(|stars| !(0..=LEVEL_MAX).contains(stars)) {
            return Some(format!("gear.stars: {stars} is not from 0 to {LEVEL_MAX}"));
        }
        let rows = self
            .rarity
            .iter()
            .map(|row| ("gear.rarity", row.weights.total()));
        let worlds = self.worlds.values().map(|row| ("gear.worlds", row.total()));
        let mut sums = rows.chain(worlds).chain([
            ("gear.shadow", self.shadow.total()),
            ("gear.stars", self.stars.total()),
        ]);
        let empty = sums.find(|(_, total)| *total == 0);
        let empty = empty.map(|(key, _)| format!("{key}: weights that sum to 0"));
        (empty.or_else(|| self.looks.fault())).or_else(|| self.crystal.fault())
    }
}

/// The data files, read and checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Data {
    mobs: Vec<Mob>,
    good_karma: Vec<GoodKarma>,
    hub_critters: HubCritters,
    birth_stats: BTreeMap<u64, f32>,
    biomes: BTreeMap<Biome, BiomeMobs>,
    lots: BTreeMap<Biome, f64>,
    dungeons: BTreeMap<Biome, DungeonRow>,
    starting_lots: f64,
    props: Props,
    boss_moves: BossMoves,
    tuning: Tuning,
    mob_tiers: MobTiers,
    liquids: crate::flow::Liquids,
    fishing: crate::fishing::FishingData,
    clubs: crate::clubs::ClubData,
    traps: BTreeMap<u16, Trap>,
    trap_shared: TrapShared,
    loot: LootRules,
    spawn_layers: crate::spawner::SpawnLayers,
}

/// Why data files were refused: the file, and what is wrong (serde gives the line and column).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct DataError(pub(crate) String);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MobsFile {
    defaults: Defaults,
    boss_moves: BossMoves,
    roster: Vec<Row>,
    good_karma: Vec<GoodKarma>,
    hub_critters: HubCritters,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    ability: String,
    attack_state: String,
    #[serde(deserialize_with = "unique")]
    birth_stats: BTreeMap<u64, f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    name: String,
    prefab: String,
    #[serde(default)]
    own_health: bool,
    ability: Option<String>,
    attack_state: Option<String>,
    shot: Option<Shot>,
    name_key: Option<String>,
    large_name_key: Option<String>,
    #[serde(default = "yes")]
    xp: bool,
}

/// True, a flag's default.
fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BiomesFile {
    starting_lots: f64,
    dungeons: DungeonsRow,
    residents: ResidentsRow,
    #[serde(deserialize_with = "unique")]
    biomes: BTreeMap<String, BiomeRow>,
    props: Props,
    /// Read by [`Biome::row`].
    #[serde(rename = "worldgen")]
    _worldgen: serde::de::IgnoredAny,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BiomeRow {
    open_ground: Vec<String>,
    #[serde(deserialize_with = "unique")]
    bosses: BTreeMap<String, u32>,
    #[serde(default, deserialize_with = "unique")]
    large_bosses: BTreeMap<String, u32>,
    #[serde(default, deserialize_with = "unique")]
    mini_bosses: BTreeMap<String, u32>,
    #[serde(deserialize_with = "unique")]
    dungeon_mobs: BTreeMap<String, u32>,
    lots: f64,
    dungeons: DungeonsRow,
    #[serde(default)]
    residents: ResidentsRow,
}

const MOBS_YAML: &str = include_str!("../../../data/mobs.yaml");
pub(crate) const BIOMES_YAML: &str = include_str!("../../../data/biomes.yaml");
/// The ground shapes' files (`crate::adventure::shapes`), in `Family::ALL`'s order.
pub(crate) const SHAPES_YAML: [(&str, &str); 13] = [
    (
        "giantlands",
        include_str!("../../../data/shapes/giantlands.yaml"),
    ),
    (
        "highlands",
        include_str!("../../../data/shapes/highlands.yaml"),
    ),
    (
        "peaceful",
        include_str!("../../../data/shapes/peaceful.yaml"),
    ),
    ("undead", include_str!("../../../data/shapes/undead.yaml")),
    ("fae", include_str!("../../../data/shapes/fae.yaml")),
    (
        "frontier",
        include_str!("../../../data/shapes/frontier.yaml"),
    ),
    ("tundra", include_str!("../../../data/shapes/tundra.yaml")),
    ("candy", include_str!("../../../data/shapes/candy.yaml")),
    ("dragon", include_str!("../../../data/shapes/dragon.yaml")),
    ("dino", include_str!("../../../data/shapes/dino.yaml")),
    ("isles", include_str!("../../../data/shapes/isles.yaml")),
    ("spires", include_str!("../../../data/shapes/spires.yaml")),
    ("neon", include_str!("../../../data/shapes/neon.yaml")),
];
const TUNING_YAML: &str = include_str!("../../../data/tuning.yaml");
const TRAPS_YAML: &str = include_str!("../../../data/traps.yaml");
const LOOT_YAML: &str = include_str!("../../../data/loot.yaml");
const MOB_TIERS_YAML: &str = include_str!("../../../data/mob_tiers.yaml");
const LIQUIDS_YAML: &str = include_str!("../../../data/liquids.yaml");
const FISHING_YAML: &str = include_str!("../../../data/fishing.yaml");
const CLUBS_YAML: &str = include_str!("../../../data/clubs.yaml");
const SPAWN_LAYERS_YAML: &str = include_str!("../../../data/spawn_layers.yaml");

impl Data {
    /// The files this data is read from, which trvd's `world.data_dir` may hold in place of the
    /// built-in ones.
    pub const FILES: [&'static str; 10] = [
        "mobs.yaml",
        "biomes.yaml",
        "tuning.yaml",
        "traps.yaml",
        "loot.yaml",
        "mob_tiers.yaml",
        "liquids.yaml",
        "fishing.yaml",
        "clubs.yaml",
        "spawn_layers.yaml",
    ];

    /// The data files built into the binary.
    ///
    /// # Panics
    ///
    /// Never: they are checked by this module's test.
    pub fn builtin() -> &'static Arc<Self> {
        static BUILTIN: LazyLock<Arc<Data>> = LazyLock::new(|| {
            let data = Data::parse(MOBS_YAML, BIOMES_YAML, TUNING_YAML, TRAPS_YAML);
            Arc::new(data.expect("built-in data"))
        });
        &BUILTIN
    }

    /// The data of the four files' texts, with the built-in loot.yaml, mob_tiers.yaml,
    /// liquids.yaml, fishing.yaml and clubs.yaml.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming the file: a text that does not parse, a name that resolves to
    /// nothing, or a number that is not above 0.
    pub fn parse(mobs: &str, biomes: &str, tuning: &str, traps: &str) -> Result<Self, DataError> {
        Self::parse_files(&|file| match file {
            "mobs.yaml" => mobs,
            "biomes.yaml" => biomes,
            "tuning.yaml" => tuning,
            "traps.yaml" => traps,
            file => Self::builtin_text(file).unwrap_or_default(),
        })
    }

    /// The text built into the binary of `file`, one of [`Data::FILES`].
    #[must_use]
    pub fn builtin_text(file: &str) -> Option<&'static str> {
        Some(match file {
            "mobs.yaml" => MOBS_YAML,
            "biomes.yaml" => BIOMES_YAML,
            "tuning.yaml" => TUNING_YAML,
            "traps.yaml" => TRAPS_YAML,
            "loot.yaml" => LOOT_YAML,
            "mob_tiers.yaml" => MOB_TIERS_YAML,
            "liquids.yaml" => LIQUIDS_YAML,
            "fishing.yaml" => FISHING_YAML,
            "clubs.yaml" => CLUBS_YAML,
            "spawn_layers.yaml" => SPAWN_LAYERS_YAML,
            _ => return None,
        })
    }

    /// The data of each of [`Data::FILES`]' texts as `text` gives it.
    ///
    /// # Errors
    ///
    /// As [`Data::parse`].
    pub fn parse_files<'t>(text: &dyn Fn(&str) -> &'t str) -> Result<Self, DataError> {
        let (mobs, biomes, tuning, traps) = (
            text("mobs.yaml"),
            text("biomes.yaml"),
            text("tuning.yaml"),
            text("traps.yaml"),
        );
        let (mobs_text, tuning_text) = (mobs, tuning);
        let mobs: MobsFile = read("mobs.yaml", mobs)?;
        let biomes: BiomesFile = read("biomes.yaml", biomes)?;
        let mut tuning: Tuning = read("tuning.yaml", tuning)?;
        let moves: serde_norway::Value = read("mobs.yaml", mobs_text)?;
        above_zero_all("mobs.yaml", "boss_moves", &moves["boss_moves"])?;
        above_zero_all("tuning.yaml", "", &read("tuning.yaml", tuning_text)?)?;
        above_zero_all("traps.yaml", "", &read("traps.yaml", traps)?)?;
        let traps: TrapsFile = read("traps.yaml", traps)?;
        let defaults = mobs.defaults;
        let roster: Vec<Mob> = mobs
            .roster
            .into_iter()
            .map(|row| Mob {
                name: row.name,
                prefab: row.prefab,
                own_health: row.own_health,
                ability: row.ability.unwrap_or_else(|| defaults.ability.clone()),
                attack_state: row
                    .attack_state
                    .unwrap_or_else(|| defaults.attack_state.clone()),
                shot: row.shot,
                name_key: row.name_key,
                large_name_key: row.large_name_key,
                xp: row.xp,
            })
            .collect();
        let by_name = |name: &str| roster.iter().position(|mob| mob.name == name).map(MobId);
        let find = |name: &String| {
            by_name(name)
                .ok_or_else(|| DataError(format!("biomes.yaml: {name} is not a mob of mobs.yaml")))
        };
        let mut rows = biomes.biomes;
        let mut by_biome = BTreeMap::new();
        let mut lots = BTreeMap::new();
        let mut dungeons = BTreeMap::new();
        for biome in Biome::ALL {
            let row = rows
                .remove(biome.name())
                .ok_or_else(|| DataError(format!("biomes.yaml: {} is missing", biome.name())))?;
            // A draw by weight, in the roster's order; `bosses` and `dungeon_mobs` hold a mob.
            let draw = |key: &str, names: &BTreeMap<String, u32>, needed: bool| {
                let key = format!("{} {key}", biome.name());
                if needed && names.is_empty() {
                    return Err(DataError(format!("biomes.yaml: {key}: no mob")));
                }
                MobDraw::from_weights("biomes.yaml", &key, names, &by_name)
            };
            let mobs = BiomeMobs {
                open_ground: row.open_ground.iter().map(find).collect::<Result<_, _>>()?,
                bosses: draw("bosses", &row.bosses, true)?,
                large_bosses: draw("large_bosses", &row.large_bosses, false)?,
                mini_bosses: draw("mini_bosses", &row.mini_bosses, false)?,
                dungeon_mobs: draw("dungeon_mobs", &row.dungeon_mobs, true)?,
                residents: row.residents.or(&biomes.residents, biome.name())?,
            };
            by_biome.insert(biome, mobs);
            lots.insert(biome, row.lots);
            let row = row.dungeons.or(&biomes.dungeons, biome.name())?;
            dungeons.insert(biome, row);
        }
        if let Some(name) = rows.keys().next() {
            return Err(DataError(format!("biomes.yaml: {name} is not a biome")));
        }
        let speed = defaults.birth_stats.get(&(MOVEMENT_SPEED as u64));
        tuning.ai.speed = *speed.ok_or_else(|| {
            DataError("mobs.yaml: defaults.birth_stats.8 (MovementSpeed) is missing".to_owned())
        })?;
        let spawn_layers = crate::spawner::SpawnLayers::parse(text("spawn_layers.yaml"), &by_name)?;
        let data = Self {
            mobs: roster,
            good_karma: mobs.good_karma,
            hub_critters: mobs.hub_critters,
            birth_stats: defaults.birth_stats,
            biomes: by_biome,
            lots,
            dungeons,
            starting_lots: biomes.starting_lots,
            props: biomes.props,
            boss_moves: mobs.boss_moves,
            tuning,
            mob_tiers: MobTiers::parse(text("mob_tiers.yaml"))?,
            liquids: crate::flow::Liquids::parse(text("liquids.yaml"))?,
            fishing: crate::fishing::FishingData::parse(text("fishing.yaml"))?,
            clubs: crate::clubs::ClubData::parse(text("clubs.yaml"))?,
            traps: traps.kinds,
            trap_shared: traps.shared,
            loot: read("loot.yaml", text("loot.yaml"))?,
            spawn_layers,
        };
        data.check()?;
        Ok(data)
    }

    /// The first problem: a mob name `!spawn` could not take or that comes twice, a Good Karma
    /// NPC's name that comes twice or is a mob's, a number not above 0, a birth stat the client
    /// lacks or that is the health, a player's base stat the client lacks, a walk speed that is
    /// not the chase speed times the walking slow, an aggro that reaches past the spawn's clear
    /// ground, no `!spawn` offset, a lots share out of 0 to 1, a gearcraft's stars out of a
    /// piece's levels, or loot.yaml's gear rarities and stars
    /// ([`LootGear`]'s faults) or a gem box of no zone level.
    fn check(&self) -> Result<(), DataError> {
        let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
        for (index, mob) in self.mobs.iter().enumerate() {
            let name = &mob.name;
            let taken = self.mobs[..index].iter().any(|other| other.name == *name);
            if name.is_empty() || !name.bytes().all(fits) || taken {
                let what = format!("mobs.yaml: {name:?} is not a !spawn name of its own");
                return Err(DataError(what));
            }
            if let Some(shot) = &mob.shot {
                for (key, value) in [
                    ("period_ms", shot.period_ms as f64),
                    ("wind_up_ms", shot.wind_up_ms as f64),
                    ("walk_slow", f64::from(shot.walk_slow)),
                    ("cast_ms", shot.cast_ms as f64),
                    ("cast_slow", f64::from(shot.cast_slow)),
                ] {
                    above_zero("mobs.yaml", &format!("roster.{name}.shot.{key}"), value)?;
                }
            }
        }
        for (index, npc) in self.good_karma.iter().enumerate() {
            let name = &npc.name;
            let taken = self.good_karma[..index]
                .iter()
                .any(|other| other.name == *name);
            if !name.bytes().all(fits) || taken || self.find(name).is_some() {
                let what = format!("mobs.yaml: good_karma {name:?} is not a name of its own");
                return Err(DataError(what));
            }
        }
        for home in &self.hub_critters.homes {
            if self.find(&home.mob).is_none() || !home.at.iter().all(|v| v.is_finite()) {
                let what = format!(
                    "mobs.yaml: hub_critters {:?} is not a mob at a point",
                    home.mob
                );
                return Err(DataError(what));
            }
        }
        for (&stat, &value) in &self.birth_stats {
            let key = format!("defaults.birth_stats.{stat}");
            if stat == crate::stats::MAX_HEALTH as u64 || stat >= crate::stats::STAT_COUNT as u64 {
                let what = format!("mobs.yaml: {key} is not a stat a birth sets");
                return Err(DataError(what));
            }
            above_zero("mobs.yaml", &key, f64::from(value))?;
        }
        let tuning = &self.tuning;
        let stats = &tuning.player.base_stats;
        if let Some(stat) = stats.keys().find(|&&stat| stat >= STAT_COUNT as u64) {
            let what = format!("tuning.yaml: player.base_stats.{stat} is not a stat");
            return Err(DataError(what));
        }
        // A mob walks and an ally keeps its walk at this speed, which the client gives both from
        // MovementSpeed and the slow (crate::allies::walk_speed).
        let ai = &tuning.ai;
        if (ai.walk_speed - ai.chase_speed() * ai.walk_slow).abs() > 1e-3 {
            let what = "tuning.yaml: ai.walk_speed is not the chase speed times ai.walk_slow";
            return Err(DataError(what.to_owned()));
        }
        // A walk runs only while its query's whole limit is left (crate::walks::Budget).
        if tuning.walks.pops_per_tick < crate::walks::Query::chase(true).limit {
            let what = "tuning.yaml: walks.pops_per_tick is below a chase walk's limit";
            return Err(DataError(what.to_owned()));
        }
        let chest_per_hit = f64::from(self.props.chest_per_hit);
        above_zero("biomes.yaml", "props.chest_per_hit", chest_per_hit)?;
        let shares = self
            .lots
            .iter()
            .map(|(biome, &share)| (biome.name(), share));
        let start = std::iter::once(("starting", self.starting_lots));
        if let Some((name, _)) = start
            .chain(shares)
            .find(|(_, share)| !(0.0..=1.0).contains(share))
        {
            return Err(DataError(format!(
                "biomes.yaml: {name} lots is not a share"
            )));
        }
        if tuning.admin_spawn.offsets.is_empty() {
            let what = "tuning.yaml: admin_spawn.offsets is empty";
            return Err(DataError(what.to_owned()));
        }
        // xp's rows hold 16 amounts by their type; a slowdown under 1 would speed the official
        // pace up.
        if tuning.xp.slowdown < 1.0 {
            let what = "tuning.yaml: xp.slowdown is under 1";
            return Err(DataError(what.to_owned()));
        }
        if tuning.mastery.slowdown < 1.0 {
            let what = "tuning.yaml: mastery.slowdown is under 1";
            return Err(DataError(what.to_owned()));
        }
        // Difficulty pay never takes from a grant, nor looks past the highest zone level.
        let above = &tuning.xp.above;
        if !(above.exponent.is_finite() && above.exponent >= 0.0)
            || !(above.most.is_finite() && above.most >= 1.0)
            || above.tiers > ZoneLevel::MAX.get()
        {
            let what =
                "tuning.yaml: xp.above has an exponent under 0, a most under 1 or tiers past 15";
            return Err(DataError(what.to_owned()));
        }
        if let Some(fault) = tuning.xp.rested.fault() {
            return Err(DataError(format!("tuning.yaml: xp.rested: {fault}")));
        }
        let gear = &self.loot.gear;
        let stars = [
            ("crafted_stars", gear.crafted_stars),
            ("vault_stars", gear.vault_stars),
        ];
        if let Some((key, _)) = (stars.iter()).find(|(_, stars)| !(0..=LEVEL_MAX).contains(stars)) {
            return Err(DataError(format!(
                "loot.yaml: gear.{key} is not from 0 to {LEVEL_MAX}"
            )));
        }
        let daily = || self.loot.daily_bonus.fault();
        if let Some(fault) = (gear.fault().or_else(|| self.loot.blocks.fault())).or_else(daily) {
            return Err(DataError(format!("loot.yaml: {fault}")));
        }
        let boxes = self.loot.gem_boxes.keys();
        if let Some(zone) = boxes.copied().find(|&zone| ZoneLevel::new(zone).is_none()) {
            return Err(DataError(format!(
                "loot.yaml: gem_boxes.{zone} is no zone level"
            )));
        }
        let mut boxes = self.loot.gem_boxes.values();
        if let Some(name) = boxes.find(|name| !name.ends_with(GENERIC_GEM_BOX)) {
            return Err(DataError(format!(
                "loot.yaml: gem_boxes: {name} is no generic box"
            )));
        }
        let worlds = self.loot.gem_box_colours.keys();
        let mut unknown = worlds.filter(|key| crate::worlds::WorldKey::of(key).is_none());
        if let Some(key) = unknown.next() {
            return Err(DataError(format!(
                "loot.yaml: gem_box_colours.{key} is no adventure2 world"
            )));
        }
        Ok(())
    }

    /// The roster in its order, each mob with its id.
    pub fn roster(&self) -> impl Iterator<Item = (MobId, &Mob)> {
        self.mobs
            .iter()
            .enumerate()
            .map(|(index, mob)| (MobId(index), mob))
    }

    /// The mob `id` of this data's roster.
    ///
    /// # Panics
    ///
    /// For an id of other data with a longer roster.
    #[must_use]
    pub fn mob(&self, id: MobId) -> &Mob {
        &self.mobs[id.0]
    }

    /// The id of the mob named `name`, exactly.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<MobId> {
        self.mobs.iter().position(|mob| mob.name == name).map(MobId)
    }

    /// The id of the mob whose prefab is `prefab`, exactly, the first in the roster.
    #[must_use]
    pub fn by_prefab(&self, prefab: &str) -> Option<MobId> {
        let of = |mob: &Mob| mob.prefab == prefab;
        self.mobs.iter().position(of).map(MobId)
    }

    /// The mob named `name`, exactly.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&Mob> {
        self.mobs.iter().find(|mob| mob.name == name)
    }

    /// The Good Karma NPCs, in mobs.yaml's order.
    #[must_use]
    pub fn good_karma(&self) -> &[GoodKarma] {
        &self.good_karma
    }

    /// The hub's critters (`libretrv_world::critters`).
    #[must_use]
    pub fn hub_critters(&self) -> &HubCritters {
        &self.hub_critters
    }

    /// The stats a mob's birth sets, by index, but its MaxHealth (its health).
    #[must_use]
    pub fn birth_stats(&self) -> &BTreeMap<u64, f32> {
        &self.birth_stats
    }

    /// The mobs of `biome`.
    #[must_use]
    pub fn biome(&self, biome: Biome) -> &BiomeMobs {
        &self.biomes[&biome]
    }

    /// The open ground's spawn layers (data/spawn_layers.yaml).
    #[must_use]
    pub fn spawn_layers(&self) -> &crate::spawner::SpawnLayers {
        &self.spawn_layers
    }

    /// The share of `biome`'s map columns that are cornerstone lots.
    #[must_use]
    pub fn lots(&self, biome: Biome) -> f64 {
        self.lots[&biome]
    }

    /// How `biome`'s hexes hold dungeons.
    #[must_use]
    pub fn dungeon_row(&self, biome: Biome) -> &DungeonRow {
        &self.dungeons[&biome]
    }

    /// The data with its mobs' minds waking `wake` after their births (tuning.yaml `ai.wake_ms`):
    /// for tests whose mobs stand through their first ticks.
    #[must_use]
    pub fn with_mob_wake(mut self, wake: Duration) -> Self {
        self.tuning.ai.wake = wake;
        self
    }

    /// Every biome's outposts' blueprints (`dungeons.outposts`), each with its biome.
    pub fn outposts(&self) -> impl Iterator<Item = (Biome, &OutpostRow)> {
        (self.dungeons.iter()).flat_map(|(biome, row)| row.outposts.iter().map(|o| (*biome, o)))
    }

    /// The data with `shares` of Cursed Skulls in every biome's dungeons: [`SkullShares::NONE`]
    /// keeps every boss a boss.
    #[must_use]
    pub fn with_skulls(mut self, shares: SkullShares) -> Self {
        for row in self.dungeons.values_mut() {
            row.skulls = shares;
        }
        self
    }

    /// The share of the starting zones' map columns that are cornerstone lots.
    #[must_use]
    pub fn starting_lots(&self) -> f64 {
        self.starting_lots
    }

    /// The prefab of a dungeon's prop.
    #[must_use]
    pub fn prop_prefab(&self, prop: Prop) -> &str {
        match prop {
            Prop::Chest(_, KitClass::Recipe) => &self.props.chests.recipe,
            Prop::Chest(_, KitClass::Large) => &self.props.chests.large,
            // A crowd lair's, an outpost's and a shrine's: a lair's (ours).
            Prop::Chest(..) => &self.props.chests.lair,
            Prop::OwnChest(.., n) => self
                .props
                .chests
                .own
                .get(usize::from(n))
                .map_or("", |own| own),
            Prop::Completion => &self.props.completion,
            Prop::Outside => &self.props.outside,
            Prop::Teleporter => &self.props.teleporter,
            Prop::ShadowChest => &self.props.shadow_chest,
            Prop::QuestChest => &self.props.quest_chest,
            Prop::Skulls => &self.props.skulls,
            Prop::DarkHeart => &self.props.dark_heart,
            Prop::Prism => &self.props.prism,
            Prop::Vault => &self.props.vault,
            Prop::InvasionVault => {
                (crate::worlds::adventure2::colosseum()).map_or("", |colosseum| &colosseum.chest)
            }
            Prop::Offer => {
                (crate::worlds::adventure2::colosseum()).map_or("", |colosseum| &colosseum.offer)
            }
            // A delve device's prefab is its device record's
            // (`crate::delves::devices::DelveDevice::prefab`), never biomes.yaml's.
            Prop::Delve(_) => "",
        }
    }

    /// A boss's moves beside its basic attack.
    #[must_use]
    pub fn boss_moves(&self) -> &BossMoves {
        &self.boss_moves
    }

    /// How strong and how quick things are (tuning.yaml).
    #[must_use]
    pub fn tuning(&self) -> &Tuning {
        &self.tuning
    }

    /// A tiered mob's strength at `level` (mob_tiers.yaml).
    #[must_use]
    pub fn mob_tier(&self, level: ZoneLevel) -> &MobTier {
        self.mob_tiers.level(level)
    }

    /// A tiered mob's strength by level, role and prefab (mob_tiers.yaml).
    #[must_use]
    pub fn mob_tiers(&self) -> &MobTiers {
        &self.mob_tiers
    }

    /// This data with `text` as its mob_tiers.yaml.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming mob_tiers.yaml, as the built-in one is checked.
    pub fn with_mob_tiers(mut self, text: &str) -> Result<Self, DataError> {
        self.mob_tiers = MobTiers::parse(text)?;
        Ok(self)
    }

    /// How each liquid flows, and the flow's budget (liquids.yaml).
    #[must_use]
    pub fn liquids(&self) -> &crate::flow::Liquids {
        &self.liquids
    }

    /// This data with `text` as its liquids.yaml.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming liquids.yaml, as the built-in one is checked.
    pub fn with_liquids(mut self, text: &str) -> Result<Self, DataError> {
        self.liquids = crate::flow::Liquids::parse(text)?;
        Ok(self)
    }

    /// Clubs' numbers, rank defaults and world (clubs.yaml).
    pub fn clubs(&self) -> &crate::clubs::ClubData {
        &self.clubs
    }

    /// What fishing needs beyond the install (fishing.yaml).
    #[must_use]
    pub fn fishing(&self) -> &crate::fishing::FishingData {
        &self.fishing
    }

    /// What loot gives (loot.yaml).
    #[must_use]
    pub fn loot(&self) -> &LootRules {
        &self.loot
    }

    /// The Gearcrafter's Vault's route ([`VaultRoute`], loot.yaml `vault.route`).
    #[must_use]
    pub(crate) fn vault_route(&self) -> VaultRoute {
        self.loot.vault.route
    }

    /// This data with `loot` in place of loot.yaml's, for a test of another route.
    ///
    /// # Errors
    ///
    /// What a load of the data files refuses of the result, as a gearcraft's stars out of a
    /// piece's levels.
    pub fn with_loot(mut self, loot: LootRules) -> Result<Self, DataError> {
        self.loot = loot;
        self.check()?;
        Ok(self)
    }

    /// This data with `xp` in place of tuning.yaml's, for a test of another pace.
    ///
    /// # Errors
    ///
    /// What a load of the data files refuses of the result, as a slowdown under 1.
    pub fn with_xp(mut self, xp: Xp) -> Result<Self, DataError> {
        self.tuning.xp = xp;
        self.check()?;
        Ok(self)
    }

    /// This data with `tuning` in place of its own, for tests.
    #[cfg(test)]
    pub(crate) fn with_tuning(mut self, tuning: Tuning) -> Self {
        self.tuning = tuning;
        self
    }

    /// The row of the trap cells of `kind` (traps.yaml); `None` for a kind that is no trap.
    #[must_use]
    pub fn trap(&self, kind: u16) -> Option<&Trap> {
        self.traps.get(&kind)
    }

    /// What every trap that shoots or drops shares (traps.yaml's `shared`).
    #[must_use]
    pub(crate) fn trap_shared(&self) -> &TrapShared {
        &self.trap_shared
    }

    /// trvd's base stats of a player when no base-stats file is given: the client's constructor
    /// array ([`crate::stats::client_base_stats`]) with tuning.yaml's player base stats over it.
    #[must_use]
    pub fn player_base_stats(&self) -> [f32; STAT_COUNT] {
        let mut base = crate::stats::client_base_stats();
        for (&stat, &value) in &self.tuning.player.base_stats {
            // Below STAT_COUNT, checked at the load.
            base[stat as usize] = value;
        }
        base
    }

    /// A player's scale: the transform's (0x2E) field 4, at which the client draws it (FACT,
    /// `FUN_14027c260` takes it for the model's node); the client's default is 1.
    #[must_use]
    pub fn player_scale(&self) -> f32 {
        self.tuning.player.scale
    }

    /// The effects the server puts on a jumping player, its own caster (FACT `FUN_140687230`).
    #[must_use]
    pub fn player_jump_effects(&self) -> &[String] {
        &self.tuning.player.jump_effects
    }

    /// The effects the server puts on a player for each block or seed it places (FACT
    /// `FUN_14077f560`; INFERRED that the tool's `+0xA8` is the placer).
    #[must_use]
    pub fn player_place_effects(&self) -> &[String] {
        &self.tuning.player.place_effects
    }

    /// What one hit takes from a dungeon's chest.
    #[must_use]
    pub fn chest_per_hit(&self) -> u8 {
        self.props.chest_per_hit
    }

    /// The chest of the prefab `prefab` a kill row names, as biomes.yaml's `props.chests.own`
    /// holds it ([`Prop::OwnChest`]), of a dungeon of `biome` and `class`; `None` for one it
    /// lacks.
    #[must_use]
    pub fn own_chest(&self, prefab: &str, biome: Biome, class: KitClass) -> Option<Prop> {
        let mut own = self.props.chests.own.iter();
        let n = own.position(|own| own.eq_ignore_ascii_case(prefab))?;
        Some(Prop::OwnChest(biome, class, u8::try_from(n).ok()?))
    }

    /// biomes.yaml's `props.chests.own` ([`Data::own_chest`]).
    #[must_use]
    pub fn own_chests(&self) -> &[String] {
        &self.props.chests.own
    }
}

/// The first number of a file's `value`, at `key`, that is not above 0, but for the places
/// (tuning.yaml's `admin_spawn.offsets` and `allies.beside`), which may be any, the player's
/// base stats, which may be 0 as the client's constructor array's are, the garden hold's slack,
/// a Pinnacle's Titan's wake and the respawn delay, which are 0 as the official server's are, the
/// void's floor, a height, and an aimed trap's entries' cell values and gravity (traps.yaml).
fn above_zero_all(file: &str, key: &str, value: &serde_norway::Value) -> Result<(), DataError> {
    use serde_norway::Value;
    match value {
        Value::Number(number) => above_zero(file, key, number.as_f64().unwrap_or(0.0)),
        Value::Sequence(items) => items
            .iter()
            .try_for_each(|item| above_zero_all(file, key, item)),
        Value::Mapping(map) => map.iter().try_for_each(|(name, item)| {
            let name = match name {
                Value::String(name) => name.clone(),
                Value::Number(number) => number.to_string(),
                _ => String::new(),
            };
            let key = if key.is_empty() {
                name
            } else {
                format!("{key}.{name}")
            };
            let any = [
                "admin_spawn.offsets",
                "allies.beside",
                "player.base_stats",
                "gardening.hold_slack_ms",
                "ai.titan_wake_ms",
                "combat.respawn_delay_ms",
                "void.below",
            ];
            let shot = key.ends_with(".shots.values") || key.ends_with(".shots.gravity");
            // A pool layer's rate of 0 lays none (a flood ground's shallows).
            let pools = key.starts_with("land_pools.layers.") && key.ends_with(".rate");
            if any.contains(&key.as_str()) || shot || pools {
                Ok(())
            } else {
                above_zero_all(file, &key, item)
            }
        }),
        _ => Ok(()),
    }
}

fn above_zero(file: &str, key: &str, value: f64) -> Result<(), DataError> {
    if value > 0.0 {
        Ok(())
    } else {
        Err(DataError(format!("{file}: {key} is not above 0")))
    }
}

/// data/kits.yaml, read: what trvd makes of a kit folder ([`crate::dungeons::Kits`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KitData {
    /// The folders of the dungeon archive trvd reads.
    pub kinds: Vec<String>,
    /// A land word's biomes.
    #[serde(deserialize_with = "unique")]
    pub folders: BTreeMap<String, Biomes>,
    /// A world.dungeons kit's biome, where `kit_biomes` lacks its name, by a word its name holds,
    /// the first that matches winning ([`crate::dungeons::kit_biome`]).
    pub name_words: Vec<(String, Biome)>,
    /// A world.dungeons kit's biome by its exact name: its official land
    /// ([`crate::dungeons::kit_biome`]).
    #[serde(deserialize_with = "unique")]
    pub kit_biomes: BTreeMap<String, Biome>,
    /// A captured lair's biome by its first word, where that names no biome of trvd's
    /// ([`crate::dungeons::lair_biome`]).
    pub lair_words: Vec<(String, Biome)>,
    /// An archive path's class, by pattern, the first that matches winning.
    pub classes: Vec<ClassRow>,
    /// The kits never drawn, by pattern, with why: [`OutOfDraw::Owner`] or [`OutOfDraw::Test`].
    #[serde(deserialize_with = "unique")]
    pub left_out: BTreeMap<String, OutOfDraw>,
    /// The events trvd knows, each with its kits, by pattern, drawn only while it is live.
    #[serde(deserialize_with = "unique")]
    pub events: BTreeMap<String, Vec<String>>,
    /// Where an event's kit stands, by its exact name, where its folder or name says otherwise.
    #[serde(deserialize_with = "unique")]
    pub event_biomes: BTreeMap<String, EventBiome>,
    /// The pieces a kit's `.dungeon` file leaves out, by the kit's exact name, each read from its
    /// folder as a section of the file would be ([`crate::dungeons::Kits::new`]).
    #[serde(deserialize_with = "unique")]
    pub pieces_added: BTreeMap<String, Vec<AddedPiece>>,
    /// How a captured lair finds the kit it was cut from.
    pub cut_lairs: CutLairs,
    /// The spawn shrines of the starting zones ([`crate::adventure::shrines`]).
    pub spawn_shrines: SpawnShrines,
    /// The large dungeons of an adventure2 dungeon list (zone f8) both gem worlds name, by the
    /// list's path under `biome/gen/`: each kit's weight ([`crate::adventure::dungeons`]).
    #[serde(default)]
    pub large_pools: BTreeMap<String, BTreeMap<String, f64>>,
    /// The lairs of an adventure2 lair layer (zone f9) both gem worlds name, by the layer's path
    /// under `biome/gen/`: each kit's weight, where its folder's draw is not the official's.
    #[serde(default)]
    pub layer_pools: BTreeMap<String, BTreeMap<String, f64>>,
}

/// Where a zone's dungeon list lies that names no folder of its own (OBSERVED, the official zones'
/// f8): data/kits.yaml's `spawn_shrines.lists` names those under it by the rest.
const GEN_LISTS: &str = "biome/gen/";

/// data/kits.yaml's `spawn_shrines`: the dungeon archive's spawn pad of each starting zone
/// ([`crate::adventure::shrines`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnShrines {
    /// The world spawn's shrine's quarter turns.
    pub turns: u8,
    /// The outpost whose pad a starting zone takes whose outpost names none.
    pub fallback: String,
    /// An outpost's pad, by the word of a starting zone's dungeon list `target_outpost_<word>`
    /// (or `target_<word>`, the tutorial's start village): its path under the archive's `poi`
    /// folder, without `.blueprint`, and its own turn and record where it has them.
    pub pads: BTreeMap<String, PadRow>,
    /// A biome zone's points of interest, by the word its dungeon list's row names
    /// ([`ListUse::Targets`]): their pads, as `pads`, each `count` times in each of the zone's
    /// hexes near the spawn, the first on the hex's site (the tutorial's Sebastian and mining pits
    /// in the peaceful tutorial zone).
    #[serde(default)]
    pub targets: BTreeMap<String, Vec<TargetPad>>,
    /// What stands for each dungeon list (zone f8) of the world recipes, by the list's path under
    /// `biome/gen/` ([`SpawnShrines::list`]). A recipe naming a list this lacks does not load.
    pub lists: BTreeMap<String, ListUse>,
    /// The pads' objects not placed, by pattern (`*` any run of characters).
    pub left_out: Vec<String>,
}

/// A pad of data/kits.yaml's `spawn_shrines.pads`: its path alone, or with its own rules.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "PadEntry")]
pub struct PadRow {
    /// Its path under the archive's `poi` folder, without `.blueprint`.
    pub path: String,
    /// Its quarter turns, where they are its own (the world spawn's shrine's plug faces
    /// `spawn_shrines.turns` otherwise).
    pub turn: Option<u8>,
    /// Where its map record stands.
    pub record: PadRecord,
    /// Whether it has a row of its own, whose beam is read from its blueprint
    /// (`crate::adventure::shrines`); a path alone keeps the one rise.
    pub own: bool,
}

/// Where a pad's map record stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadRecord {
    /// At its beam's cell (trvd's, the prime worlds').
    #[default]
    Beam,
    /// At its union box's centre ([`crate::dungeons::PlacedDungeon::box_centre`]).
    BoxCentre,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PadEntry {
    Path(String),
    Row(PadFields),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PadFields {
    path: String,
    #[serde(default)]
    turn: Option<u8>,
    #[serde(default)]
    record: PadRecord,
    #[serde(rename = "src")]
    _src: String,
}

impl From<PadEntry> for PadRow {
    fn from(entry: PadEntry) -> Self {
        match entry {
            PadEntry::Path(path) => Self {
                path,
                turn: None,
                record: PadRecord::Beam,
                own: false,
            },
            PadEntry::Row(row) => Self {
                path: row.path,
                turn: row.turn,
                record: row.record,
                own: true,
            },
        }
    }
}

/// What stands for a zone's dungeon list (data/kits.yaml `spawn_shrines.lists`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ListRow")]
pub enum ListUse {
    /// A starting zone's spawn pad, by its word in `pads`.
    Spawn(String),
    /// A biome zone's points of interest near the spawn, by their word in `targets`.
    Targets(String),
    /// Outposts in the zones naming the list: the pad of `pads`' `word`, `count` times in the
    /// world, each in a hex of its own, the hexes nearest the spawn first
    /// ([`crate::adventure::shrines`]).
    Outposts {
        /// The pad's word in `pads`.
        word: String,
        /// How many stand in the world.
        count: u32,
    },
    /// The zone's hexes draw their biome's dungeons and outposts (data/biomes.yaml `dungeons`);
    /// nothing else stands for the list.
    Lairs,
    /// Nothing stands for it (the row's `none` says why).
    Nothing,
}

/// A row of data/kits.yaml's `spawn_shrines.lists`: one of its uses, with its source.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListRow {
    #[serde(default)]
    spawn: Option<String>,
    #[serde(default)]
    targets: Option<String>,
    #[serde(default)]
    outposts: Option<String>,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    lairs: Option<String>,
    #[serde(default)]
    none: Option<String>,
    #[serde(rename = "src")]
    _src: String,
}

impl TryFrom<ListRow> for ListUse {
    type Error = String;

    fn try_from(row: ListRow) -> Result<Self, String> {
        let uses = match (row.spawn, row.targets, row.outposts, row.lairs, row.none) {
            (Some(word), None, None, None, None) => Self::Spawn(word),
            (None, Some(word), None, None, None) => Self::Targets(word),
            (None, None, Some(word), None, None) => {
                let count = row.count.filter(|&count| count > 0);
                let count = count.ok_or("outposts needs a count above 0")?;
                return Ok(Self::Outposts { word, count });
            }
            (None, None, None, Some(_), None) => Self::Lairs,
            (None, None, None, None, Some(_)) => Self::Nothing,
            _ => return Err("one of spawn, targets, outposts, lairs or none".to_owned()),
        };
        match row.count {
            Some(_) => Err("count goes with outposts only".to_owned()),
            None => Ok(uses),
        }
    }
}

/// A point of interest of a biome zone ([`SpawnShrines::targets`]).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetPad {
    /// Its pad, a path under the archive's `poi` folder without `.blueprint`.
    pub pad: String,
    /// How many stand in each hex.
    pub count: u32,
    #[serde(rename = "src")]
    _src: String,
}

impl SpawnShrines {
    /// The pad of a starting zone whose outpost is `outpost` (`highlands`, `death`): its own,
    /// else the fallback's.
    #[must_use]
    pub fn pad_of(&self, outpost: &str) -> &str {
        (self.pads.get(outpost))
            .or_else(|| self.pads.get(&self.fallback))
            .map_or("", |row| row.path.as_str())
    }

    /// The row of the pad whose path is `path`, if one names it.
    #[must_use]
    pub fn pad_row(&self, path: &str) -> Option<&PadRow> {
        self.pads.values().find(|row| row.path == path)
    }

    /// Whether the pads' object `prefab` is left out.
    #[must_use]
    pub fn leaves_out(&self, prefab: &str) -> bool {
        self.left_out.iter().any(|pattern| matches(pattern, prefab))
    }

    /// The points of interest of the word `word` ([`SpawnShrines::targets`]): none when the data
    /// names none.
    #[must_use]
    pub fn target_pads(&self, word: &str) -> &[TargetPad] {
        self.targets.get(word).map_or(&[], Vec::as_slice)
    }

    /// What stands for the dungeon list `list` (a zone's f8, `biome/gen/` and all): its row of
    /// `lists`; `None` for an empty list or one the data lacks.
    #[must_use]
    pub fn list(&self, list: &str) -> Option<&ListUse> {
        self.lists.get(list.strip_prefix(GEN_LISTS).unwrap_or(list))
    }

    /// Every pad named, the targets' among them, each once.
    pub fn named(&self) -> impl Iterator<Item = &str> {
        let targets = self.targets.values().flatten().map(|target| &target.pad);
        let pads: std::collections::BTreeSet<&str> = (self.pads.values())
            .map(|row| &row.path)
            .chain(targets)
            .map(String::as_str)
            .collect();
        pads.into_iter()
    }
}

/// data/kits.yaml's `cut_lairs` ([`crate::dungeons::Kits::linked`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CutLairs {
    /// The least share of a kit's piece's cells a lair must hold to be cut from it.
    pub share: f64,
    /// The fewest and the most cells of a piece compared.
    pub piece_cells: [usize; 2],
    /// The cells of a piece that vote for where it lies.
    pub samples: usize,
    /// The most votes they cast a turn; a piece whose rarest cell alone would cast more scores 0.
    pub votes: usize,
    /// The most votes a lair's match casts.
    pub work: usize,
    /// The most cells of a lair's box that is matched.
    pub box_cells: usize,
    /// Kinds compared as one, each list as its first.
    pub same: Vec<Vec<u16>>,
}

/// A value of data/kits.yaml's `folders`: a biome, or a list of them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "OneOrMore")]
pub struct Biomes(pub Vec<Biome>);

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMore {
    One(Biome),
    More(Vec<Biome>),
}

impl From<OneOrMore> for Biomes {
    fn from(value: OneOrMore) -> Self {
        match value {
            OneOrMore::One(biome) => Self(vec![biome]),
            OneOrMore::More(biomes) => Self(biomes),
        }
    }
}

/// A value of data/kits.yaml's `event_biomes`: a biome, or `none`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum EventBiome {
    /// In no biome.
    #[serde(rename = "none")]
    Nowhere,
    /// In this one.
    #[serde(untagged)]
    In(Biome),
}

/// A row of data/kits.yaml's `classes`.
#[allow(missing_docs)] // kits.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassRow {
    pub path: String,
    pub class: KitClass,
}

/// A piece of data/kits.yaml's `pieces_added`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddedPiece {
    /// The piece file's name without `.blueprint`.
    pub blueprint: String,
    /// How often it may be used.
    pub quantity: u32,
    /// Its weight, 1 when left out (as a section without one).
    #[serde(default)]
    pub weight: Option<f32>,
    #[serde(rename = "src")]
    _src: String,
}

const KITS_YAML: &str = include_str!("../../../data/kits.yaml");

impl KitData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the data's test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<KitData> =
            LazyLock::new(|| KitData::parse(KITS_YAML).expect("built-in kits data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, a kit left out for another reason, an
    /// `event_biomes` kit of no event or a `cut_lairs.share` that is no share.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let data: Self = read("kits.yaml", text)?;
        if !(data.cut_lairs.share > 0.0 && data.cut_lairs.share <= 1.0) {
            return Err(DataError(
                "kits.yaml: cut_lairs.share is no share".to_owned(),
            ));
        }
        let shrines = &data.spawn_shrines;
        let turns = (shrines.pads.values()).filter_map(|row| row.turn);
        if shrines.turns > 3 || turns.chain([0]).max() > Some(3) {
            return Err(DataError(
                "kits.yaml: a spawn_shrines turn is no quarter turn".to_owned(),
            ));
        }
        let mut pools = data.large_pools.iter().chain(&data.layer_pools);
        let weighed = |weight: &f64| weight.is_finite() && *weight > 0.0;
        if let Some((list, _)) =
            pools.find(|(_, kits)| kits.is_empty() || !kits.values().all(weighed))
        {
            return Err(DataError(format!(
                "kits.yaml: the pool {list} is empty or weighs a kit at 0 or less"
            )));
        }
        if !shrines.pads.contains_key(&shrines.fallback) {
            return Err(DataError(format!(
                "kits.yaml: spawn_shrines.fallback: {} has no pad",
                shrines.fallback
            )));
        }
        for (list, uses) in &shrines.lists {
            let missing = match uses {
                ListUse::Spawn(word) | ListUse::Outposts { word, .. } => {
                    (!shrines.pads.contains_key(word)).then_some(("pad", word))
                }
                ListUse::Targets(word) => {
                    (!shrines.targets.contains_key(word)).then_some(("target", word))
                }
                ListUse::Lairs | ListUse::Nothing => None,
            };
            if let Some((what, word)) = missing {
                return Err(DataError(format!(
                    "kits.yaml: spawn_shrines.lists.{list}: {word} has no {what}"
                )));
            }
        }
        let named = |word: &String| {
            (shrines.lists.values()).any(|uses| *uses == ListUse::Targets(word.clone()))
        };
        if let Some(word) = shrines.targets.keys().find(|word| !named(word)) {
            return Err(DataError(format!(
                "kits.yaml: spawn_shrines.targets.{word} is no list's"
            )));
        }
        let reason = |why: &OutOfDraw| matches!(why, OutOfDraw::Owner | OutOfDraw::Test);
        if let Some((kit, why)) = data.left_out.iter().find(|(_, why)| !reason(why)) {
            return Err(DataError(format!("kits.yaml: left_out.{kit} is {why:?}")));
        }
        let stray = |kit: &&String| data.event_of(kit).is_none();
        match data.event_biomes.keys().find(stray) {
            Some(kit) => Err(DataError(format!(
                "kits.yaml: event_biomes.{kit} is no event's"
            ))),
            None => Ok(data),
        }
    }

    /// The class of the archive path `name`: its first row's that matches, [`KitClass::Unused`]
    /// without one.
    #[must_use]
    pub fn class_of(&self, name: &str) -> KitClass {
        let row = self.classes.iter().find(|row| matches(&row.path, name));
        row.map_or(KitClass::Unused, |row| row.class)
    }

    /// Why the kit `name` is left out, if it is.
    #[must_use]
    pub(crate) fn left_out_of(&self, name: &str) -> Option<OutOfDraw> {
        let row = self
            .left_out
            .iter()
            .find(|(pattern, _)| matches(pattern, name));
        row.map(|(_, &why)| why)
    }

    /// The event whose kits `name` is one of, if any.
    #[must_use]
    pub fn event_of(&self, name: &str) -> Option<&str> {
        let mut events = self.events.iter();
        let found = events.find(|(_, kits)| kits.iter().any(|kit| matches(kit, name)));
        found.map(|(event, _)| event.as_str())
    }

    /// The biomes the kit `name`, of `biomes` by its folder or name, stands in: `event_biomes`'
    /// where that names it.
    #[must_use]
    pub(crate) fn event_biomes(&self, name: &str, biomes: Vec<Biome>) -> Vec<Biome> {
        match self.event_biomes.get(name) {
            Some(EventBiome::In(biome)) => vec![*biome],
            Some(EventBiome::Nowhere) => Vec::new(),
            None => biomes,
        }
    }
}

/// Whether `name` matches `pattern`, whose `*` stands for any run of characters, `/` included.
fn matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = name.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

pub(crate) fn read<T: DeserializeOwned>(file: &str, text: &str) -> Result<T, DataError> {
    serde_norway::from_str(text).map_err(|error| DataError(format!("{file}: {error}")))
}

/// Rarity names, each resolved to its value ([`item_rarity`]).
pub(crate) fn rarities<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<i64>, D::Error> {
    let names = Vec::<String>::deserialize(deserializer)?;
    let value = |name: &String| {
        let found = item_rarity::ALL.iter().find(|(_, known)| known == name);
        let refused = || serde::de::Error::custom(format!("{name} is not a rarity"));
        found.map(|(value, _)| *value).ok_or_else(refused)
    };
    names.iter().map(value).collect()
}

/// A duration written as whole milliseconds, a `*_ms` key.
fn millis<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
    u64::deserialize(deserializer).map(Duration::from_millis)
}

/// A map that refuses a key written twice; serde would keep the last one without a word.
pub(crate) fn unique<'de, D, K, V>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    K: Deserialize<'de> + Ord + std::fmt::Display,
    V: Deserialize<'de>,
{
    struct Unique<K, V>(std::marker::PhantomData<(K, V)>);

    impl<'de, K, V> serde::de::Visitor<'de> for Unique<K, V>
    where
        K: Deserialize<'de> + Ord + std::fmt::Display,
        V: Deserialize<'de>,
    {
        type Value = BTreeMap<K, V>;

        fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
            out.write_str("a map whose keys come once")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<K, V>()? {
                if out.contains_key(&key) {
                    return Err(serde::de::Error::custom(format!("{key} comes twice")));
                }
                out.insert(key, value);
            }
            Ok(out)
        }
    }

    deserializer.deserialize_map(Unique(std::marker::PhantomData))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draw_takes_each_mob_by_its_share_of_the_weights() {
        let draw = MobDraw(vec![(MobId(0), 3), (MobId(1), 1)]);
        let picks = [0.0, 0.74, 0.75, 0.999].map(|unit| draw.pick(unit));
        assert_eq!(picks, [0, 0, 1, 1].map(|id| Some(MobId(id))));
        assert_eq!(MobDraw::default().pick(0.5), None);
    }

    #[test]
    fn the_built_in_data_reads_and_a_broken_name_is_refused() {
        let data = Data::builtin();
        // Every prefab an `npc/` one but the Sawblade's, a creature filed among abilities (FACT).
        let filed = |mob: &Mob| mob.prefab.starts_with("npc/") || mob.name == "moon_disk";
        assert!(data.roster().all(|(_, mob)| filed(mob)));
        assert_eq!(data.find("Fae"), None, "names are exact");
        let broken = BIOMES_YAML.replacen("trog_dinoboss: 3", "trog_dinosaur: 3", 1);
        assert_eq!(
            Data::parse(MOBS_YAML, &broken, TUNING_YAML, TRAPS_YAML),
            Err(DataError(
                "biomes.yaml: dino mini_bosses: trog_dinosaur is not a mob of mobs.yaml".to_owned()
            ))
        );
        // A spawn layer as another that is no row, and a mob no roster holds.
        let find = |name: &str| data.find(name);
        let parse = |text: &str| {
            crate::spawner::SpawnLayers::parse(text, &find)
                .unwrap_err()
                .0
        };
        let lost = SPAWN_LAYERS_YAML.replacen("{same_as: fae_spawns}", "{same_as: fae}", 1);
        assert!(parse(&lost).contains("fae_spawns_october2026: same_as names no row"));
        let unknown = SPAWN_LAYERS_YAML.replacen("{fae: 1}", "{fairy: 1}", 1);
        assert!(
            parse(&unknown).contains("fairy is not a mob"),
            "{}",
            parse(&unknown)
        );
        let none = BIOMES_YAML.replacen("{beetle_jade_boss: 3}", "{beetle_jade_boss: 0}", 1);
        let refused = Data::parse(MOBS_YAML, &none, TUNING_YAML, TRAPS_YAML).unwrap_err();
        let wanted = "biomes.yaml: spires bosses: beetle_jade_boss's weight is not above 0";
        assert_eq!(refused.0, wanted);
        let taken = MOBS_YAML.replacen("name: pebble_piratehat", "name: fae", 1);
        let refused = Data::parse(&taken, BIOMES_YAML, TUNING_YAML, TRAPS_YAML).unwrap_err();
        assert_eq!(
            refused.0,
            "mobs.yaml: good_karma \"fae\" is not a name of its own"
        );
        let twice = MOBS_YAML.replacen("    6: 5.0", "    8: 5.0", 1);
        let refused = Data::parse(&twice, BIOMES_YAML, TUNING_YAML, TRAPS_YAML).unwrap_err();
        assert!(refused.0.contains("8 comes twice"), "{refused}");
        let none = TUNING_YAML.replacen("awake_cap: 128", "awake_cap: 0", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, &none, TRAPS_YAML).unwrap_err();
        assert_eq!(refused.0, "tuning.yaml: spawner.awake_cap is not above 0");
        // xp: a row of 15 zone levels, a slowdown that would speed experience up.
        let short = TUNING_YAML.replacen("134, 142, 150]", "134, 142]", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, &short, TRAPS_YAML).unwrap_err();
        assert!(refused.0.contains("length 16"), "{refused}");
        let fast = TUNING_YAML.replacen("slowdown: 3 ", "slowdown: 0.5 ", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, &fast, TRAPS_YAML).unwrap_err();
        assert_eq!(refused.0, "tuning.yaml: xp.slowdown is under 1");
        let fast = TUNING_YAML.replacen("slowdown: 1 ", "slowdown: 0.5 ", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, &fast, TRAPS_YAML).unwrap_err();
        assert_eq!(refused.0, "tuning.yaml: mastery.slowdown is under 1");
        // Difficulty pay that would take from a grant, a rested step past 10,000 %.
        let less = TUNING_YAML.replacen("most: 3.0}", "most: 0.5}", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, &less, TRAPS_YAML).unwrap_err();
        assert!(refused.0.starts_with("tuning.yaml: xp.above"), "{refused}");
        let more = TUNING_YAML.replacen("steps: [200,", "steps: [20000,", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, &more, TRAPS_YAML).unwrap_err();
        assert_eq!(
            refused.0,
            "tuning.yaml: xp.rested: a step is not from 0 to 10000"
        );
        let over = BIOMES_YAML.replacen("recipe: 0.21", "recipe: 1.21", 1);
        let refused = Data::parse(MOBS_YAML, &over, TUNING_YAML, TRAPS_YAML).unwrap_err();
        assert_eq!(
            refused.0,
            "biomes.yaml: highlands dungeons.large or recipe is not a share"
        );
        let six = BIOMES_YAML.replacen("0.03, 0.01]", "0.03, 0.01, 0.01]", 1);
        let refused = Data::parse(MOBS_YAML, &six, TUNING_YAML, TRAPS_YAML).unwrap_err();
        assert_eq!(
            refused.0,
            "biomes.yaml: highlands dungeons.lairs are no weights"
        );
        let typo = TRAPS_YAML.replacen("repeat_ms", "repeats_ms", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, TUNING_YAML, &typo).unwrap_err();
        assert!(refused.0.contains("repeats_ms"), "{refused}");
        // loot.yaml: a rarity that is none, a zone level with no row, weights that sum to 0.
        let typo = LOOT_YAML.replacen("Rare: 15", "Rar: 15", 1);
        let refused = read::<LootRules>("loot.yaml", &typo).unwrap_err();
        assert!(refused.0.contains("Rar is not a rarity"), "{refused}");
        let mut gap = data.loot().clone();
        gap.gear.rarity[1].zones = [2, 2];
        let refused = Data::clone(data).with_loot(gap).unwrap_err();
        let wanted = "loot.yaml: gear.rarity: zones 2 to 2 leave a gap or overlap";
        assert_eq!(refused.0, wanted);
        let mut past = data.loot().clone();
        past.gear.rarity.last_mut().unwrap().zones[1] = 20;
        let refused = Data::clone(data).with_loot(past).unwrap_err();
        assert!(refused.0.ends_with("to 20 go past 15"), "{refused}");
        // loot_tags.yaml: zones that run backwards.
        let tags = "zq: [{zones: [15, 4], gem_box: [1, 1]}]";
        let refused = crate::loot_tags::LootTags::parse(tags).unwrap_err();
        assert_eq!(refused.0, "loot_tags.yaml: zq: zones: 15 is above 4");
        let mut none = data.loot().clone();
        none.gear
            .stars
            .weights
            .values_mut()
            .for_each(|weight| *weight = 0);
        let refused = Data::clone(data).with_loot(none).unwrap_err();
        assert_eq!(refused.0, "loot.yaml: gear.stars: weights that sum to 0");
        // clubs.yaml: the official lists (OBSERVED), the Master's the 24 named permissions and the
        // deprecated 1, in the official order.
        use crate::clubs::{ClubData, Permissions, Rank};
        let clubs = data.clubs();
        let master = clubs.default_permissions(Rank::MASTER);
        assert_eq!(master.iter().count(), 24);
        assert_eq!(master.bits(), Permissions::ALL.bits() | 1 << 1);
        let order = [
            0, 1, 25, 2, 5, 10, 13, 14, 11, 9, 8, 7, 6, 3, 15, 4, 12, 16, 17, 18, 19, 21, 26, 27,
            23,
        ];
        assert_eq!(clubs.permission_order(Rank::MASTER, master), order);
        let member = clubs.default_permissions(Rank::MEMBER);
        assert_eq!(
            clubs.permission_order(Rank::MEMBER, member),
            [1, 25, 2, 5, 10, 13, 26, 27, 17]
        );
        // An added permission goes on the end, a removed one closes the gap (OBSERVED).
        let edited = member
            .with(crate::clubs::Permission::Invite, true)
            .with(crate::clubs::Permission::Craft, false);
        assert_eq!(
            clubs.permission_order(Rank::MEMBER, edited),
            [1, 25, 2, 10, 13, 26, 27, 17, 6]
        );
        let typo = CLUBS_YAML.replacen("Gardening,", "Gardenin,", 1);
        let refused = ClubData::parse(&typo).unwrap_err();
        assert_eq!(refused.0, "clubs.yaml: ranks.3: Gardenin is no permission");
        let kits = KitData::builtin();
        assert_eq!(
            kits.class_of("shrine/luminopolis/outpost/redjinja"),
            KitClass::Outpost
        );
        // A starting zone takes its outpost's pad, an outpost without one the fallback's; every
        // official starting zone's outpost has its own.
        let shrines = &kits.spawn_shrines;
        assert_eq!(shrines.pad_of("death"), "shrine/death/spawn_pad_01");
        assert_eq!(shrines.pad_of("zq"), "shrine/highlands/spawn_pad_01");
        let official = crate::worlds::official::AdventureWorlds::builtin();
        for tier in crate::worlds::ZoneLevel::all() {
            for (zone, _) in official.zones(tier).filter(|(zone, _)| zone.is_start()) {
                let outpost = zone.outpost().unwrap();
                assert!(shrines.pads.contains_key(outpost), "{tier}: {outpost}");
            }
        }
        assert!(shrines.leaves_out("sign_tutorial_tip") && !shrines.leaves_out("npc/x"));
        let lamp = KITS_YAML.replacen("snowfest_tree_dino:", "lamp:", 1);
        let refused = KitData::parse(&lamp).unwrap_err();
        assert_eq!(refused.0, "kits.yaml: event_biomes.lamp is no event's");
    }
}
