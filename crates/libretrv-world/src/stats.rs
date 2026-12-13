//! A player's stats and power rank
//! (docs/research/gear-items.md sections 7 and 8).
//!
//! The client computes a player's stats from its stats component 0x0E: a base array of
//! [`STAT_COUNT`] values (field 0), the modifiers the authority writes (field 1, a map), applied by
//! operation and filtered by the context mask (field 5) (FACT, `FUN_1408f35b0`,
//! docs/research/protocol-map/alive-and-stats.md section 3.2). A [`StatSheet`] is the same: the
//! base, the modifiers under the keys the player's client knows them by, and the context, and
//! [`StatSheet::value`] is the client's recompute. The power rank the HUD, the character sheet and
//! the world locks show is stat [`POWER_RANK`] as an integer (FACT, `FUN_1408146d0`,
//! `FUN_1408f2590`); its base is 0 officially, so it is the sum of the power rank modifiers, one
//! per source ([`power_rank_modifier`]).
//!
//! The sources trvd writes, each under its own [`Source`] (the modifiers keep the labels the
//! official server gave them):
//!
//! | Source | Label | Modifiers | FACT |
//! |---|---|---|---|
//! | [`Source::Class`] | `classmods` | the class file's stat records of every level up to the active class's ([`libretrv_content::tables::ClassGear`]) and 15 × the level in power rank | `FUN_140645890`, `FUN_140644b20`, `FUN_140814bd0` |
//! | [`Source::Subclass`] | `subclassmods` | the active class's subclass (another owned class, [`crate::Registry::set_subclass`]): that class file's subclass stat records of every subclass level up to its own level, summed, and 15 × the levels with records in power rank ([`subclass_modifiers`]); the Fae Trickster's Nullify rows of `UsedForUIOnly` are kept and, relabelled, nullify nothing | `FUN_140645dc0`, `FUN_140644b20`, `FUN_140814d10` |
//! | [`Source::Equipment`] | the slot type's name (`Hat`, `Face`, `Ring`, `Weapon`, `PVPBanner`, `Edible`) | each gear piece in the active class's six class inventory slots: its 0x82 field 1 and its power rank ([`item_modifiers`]) | `FUN_1407c13f0`, `FUN_140760d30`, `FUN_14078aa90` |
//! | [`Source::Gems`] | `GEM_USER_STATS` | each gem in the active class's twelve gem slots: its 0x82 field 1, then one power rank modifier of their gem power ranks' sum, 0 without gems ([`gem_modifiers`], [`crate::sockets::gem_power_rank`]) | `FUN_140690ef0`, `FUN_140692290` |
//! | [`Source::Bonuses`] | each collectable's own (`<collectable>_<stat>`, `<collectable>_powerrank`) | what the host grants beyond the world's knowledge: trvd's collection bonuses ([`collection_modifiers`]) | `FUN_14064dfe0` |
//! | [`Source::Chosen`] | the slot type's name (`Flask`, `Pet`, ...) | the collectables the player chose for its bar: their 0x82 field 1 and power rank key ([`chosen_modifiers`], the host's, [`Granted::Chosen`]) | gear-items.md section 6.1 |
//! | [`Source::Mastery`] | `metamods` | the power rank of the player's TRV mastery level and the stat records of its levels, summed: health, damage, Magic Find and the named levels' flasks, mining and crafting speed ([`mastery_modifiers`]) | `FUN_1406f6200`, `FUN_1406f63c0`, `FUN_1406f68e0` |
//! | [`Source::GeodeMastery`] | `geodemetamods` | the same of the player's Geode mastery level over the Geode track: +5 power rank and +10 Light a level ([`mastery_modifiers`]) | the same; the label FACT, an exe string beside `metamods` |
//! | [`Source::PvpMastery`] | `pvpmetamods` | the same of the player's Battle Level over the PvP track: +2 BattleFactor at six of its levels ([`mastery_modifiers`]) | the same; the label FACT, an exe string beside `metamods`, and 0x2C2's vtable's |
//! | [`Source::Cast`] | the install's own, `thrown` | a summon's cast modifiers (0x16E f12) from its begin to its end or cancel ([`crate::abilities`]), and a thrower's slow from its begin to its throw | `FUN_14079f120`, `FUN_1407aab30` |
//! | [`Source::Patron`] | the host's (trvd: the entitlement, `TROVE_PATRON`) | what the account's Patron adds and multiplies while it lasts ([`Granted::Patron`]) | the character sheet calls a Multiply of MagicFind or BattleFactor the Patron Multiplier, `FUN_1402fce30` |
//! | [`Source::DailyBonus`] | `dailybonusstats` | the day's stat rows of the weekday Daily Bonus, twice a Patron's ([`Granted::DailyBonus`]) | `FUN_140662a30` |
//! | [`Source::Rested`] | `rested` | the rested pool's step, an ExperienceBoost Add ([`Granted::Rested`], [`crate::rested`]) | ours |
//! | [`Source::ClubFixtures`] | each fixture effect's own (`armor1fixturemods`) | the 0x110 mods of the primary club's active fixtures' tiers, outside world types 10, 12 and 17 ([`Granted::ClubFixtures`], [`crate::club_fixtures`]) | the effects' 0x110 (FACT inst); INFERRED that the server adds them, as gear's |
//! | [`Source::Form`] | the mount's own (`ground_movespeed`) | the ground movement modifiers of the mount whose conveyance form its player holds ([`Granted::Form`], [`conveyance_modifiers`] of kind 0), as a ride would give them | ours: no conveyance holds the form's client on a mount, so nothing gives them there (the official dinomount's form gives its speed by an effect's 0x110 mods, `dinomount_effect_stats`, FACT inst) |
//! | [`Source::Progression`] | the upgrade's own (`fishing_tree_acceleration`) | the `stats` of the player's held progression upgrades ([`crate::progression::worn_stats`]), put on with their wear | ours: the official server's sheet unseen (the Depths of the Angler's stats 19 and 20, FACT the install) |
//! | [`Source::Effect`] | the effect's own (`iceward`, `icemagebasic`) | an effect's 0x110 or 0x106 mods while it holds ([`crate::effects`]), added plainly, never merged: each names a source entity, its f4, and the adder's merge takes only modifiers without one ([`merged`]) | `FUN_14079d470`, `FUN_1408f17e0`, docs/research/abilities-icemage.md sections 3.6 and 4.4 |
//!
//! The conveyance its player rides adds the movement modifiers of the kind it moves as
//! ([`conveyance_modifiers`]) in its own client's field 6, which is never sent (FACT
//! `FUN_1407717f0`, `FUN_1408f21a0`): the sheet holds them untold ([`StatSheet::ride`]), so that its
//! values are the client's, a Knight's ride Nullify of `ground_movespeed` among them.
//!
//! The rest of the rules:
//! - A held stat transmutation (0x3E6) adds untold copies ([`transmuted`],
//!   [`StatSheet::transmute`]; FACT the rule, `FUN_1407b4a10`; INFERRED that the client runs it on
//!   the effect it is told).
//! - The context ([`context`]) is the world's bits, 1 in every trvd world but a Delve's, whose
//!   players take [`DELVE_CONTEXT`] ([`Registry::world_context`]; FACT, `FUN_1408f5f70`), and
//!   bit 3 while the active class is owned (FACT, `FUN_140645890`); the bar items carry no 0x82
//!   modifier nor power rank key in 103-457 (FACT, the install).
//! - In a Delve world a modifier whose f7 is 1 counts f2 × the depth scale + f8, the scale
//!   `(depth × f6)²` within its bound ([`depth_scale`]; FACT, `FUN_1408f27f0`); the depth is the
//!   world's 0x3ac f7, which its sheet holds ([`StatSheet::set_depth`],
//!   [`Registry::set_delve_depth`]), none elsewhere, where the scale is 1.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    ArmorStat, ClassGear, CollectionBonus, ItemDef, MasteryTable, Modifier, PowerRankTable,
    StatRange, StatRoll, Transmute, slot_type,
};

use crate::WorldContent;
use crate::class::ClassId;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::gear::GEAR_TYPES;
use crate::inventory::{ContainerKind, Inventory, InventoryUpdate, Item, ItemData, class_slot};
use crate::progress::{Progress, Track};
use crate::registry::Registry;
use libretrv_store::{WorldId, WorldKind};

/// The stats of the base array, 0x0E field 0 (FACT, `FUN_1408f5c90` resizes it to 47).
pub const STAT_COUNT: usize = 47;

/// The client's constructor array of base stats: stats 11, 12, 24, 45 and 46 at 1, the rest 0
/// (FACT `FUN_1408f5610`).
#[must_use]
pub fn client_base_stats() -> [f32; STAT_COUNT] {
    let mut base = [0.0; STAT_COUNT];
    for multiplier in [11, 12, 24, 45, 46] {
        base[multiplier] = 1.0;
    }
    base
}

/// The power rank's stat (FACT, `FUN_1408146d0`).
pub const POWER_RANK: usize = 25;

/// The maximum health's stat (FACT, `FUN_1408c0ff0`).
pub const MAX_HEALTH: usize = 2;

/// The maximum energy's stat, `MaxEnergy` (FACT, the stat names of `FUN_140873600`).
pub const MAX_ENERGY: usize = 3;

/// The G.A.S. battery's stat, `MaxExploration`: the maximum health of an explorer, an entity with
/// 0x35C in a Discovery world (FACT `FUN_1408c0ff0`; [`StatSheet::explore`]).
pub const MAX_EXPLORATION: usize = 36;

/// The health's regeneration stat, `HealthRegen` (FACT, the stat names of `FUN_140873600`).
pub const HEALTH_REGEN: usize = 4;

/// The energy's regeneration stat, `EnergyRegen` (FACT, the stat names of `FUN_140873600`;
/// [`crate::energy`]).
pub const ENERGY_REGEN: usize = 5;

/// The cooldowns' rate stat, `CooldownSpeed`: a cooldown runs at it × 0.01, so 100 is the base
/// rate (FACT, the stat names of `FUN_140873600`, `FUN_14065ce70`; [`crate::cooldowns`]).
pub(crate) const COOLDOWN_SPEED: usize = 18;

/// The crafting rate stat, `CraftingSpeed`: an item takes its recipe's seconds over it × 0.01, at
/// least 1 (FACT, the stat names of `FUN_140873600`, `FUN_1407578d0`; [`crate::crafting`]).
pub const CRAFTING_SPEED: usize = 17;

/// The experience boost stat, `ExperienceBoost`: a kill's experience is × its modifiers' factor
/// ([`StatSheet::experience_factor`]) (FACT the name; the Patron's 50 for "+50% XP", OBSERVED and
/// FACT; the formula ours, the base left out so that a base stats file's own value changes nobody's
/// kills; [`crate::progress`]).
pub const EXPERIENCE_BOOST: usize = 21;

/// The stats by the exe's names, in stat order (FACT, the enum table at `0x141326b40`), as the
/// store's stat grants name them.
#[rustfmt::skip]
pub const NAMES: [&str; STAT_COUNT] = [
    "PhysicalDamage", "SpellDamage", "MaxHealth", "MaxEnergy", "HealthRegen", "EnergyRegen",
    "Stability", "CriticalHitChance", "MovementSpeed", "Jump", "Superstition",
    "IncomingDamageMod", "OutgoingDamageMod", "MagicFind", "Mining", "AttackSpeed", "MaxFlasks",
    "CraftingSpeed", "CooldownSpeed", "Acceleration", "TurningRate", "ExperienceBoost",
    "CriticalHitDamage", "BattleFactor", "ActionTimeMod", "PowerRank", "Glide",
    "ShootProjectileSpeedMultiplier", "RedGemStatBoost", "BlueGemStatBoost", "YellowGemStatBoost",
    "DoubleHitChance", "JackpotExperience", "GemEfficiency", "AdventurineGainBoost",
    "ClubExperienceBoost", "MaxExploration", "JumpSpeedMultiplier", "GreenGemStatBoost", "Light",
    "Dark", "OpalGemStatBoost", "MaxNCharge", "NChargeRegen", "MaxArmor", "HealDoneMultiplier",
    "HealReceiveMultiplier",
];

/// The gem dust saving stat, `GemEfficiency`: a gem level's dust and amber cost less its percent
/// (FACT, `FUN_140682c20`; [`crate::forge`]).
pub(crate) const GEM_EFFICIENCY: usize = 33;

/// The TRV mastery's label (FACT, the 0x1C4 class's vtable name, `FUN_140227100`; OBSERVED on
/// the official entities).
pub const MASTERY_LABEL: &str = "metamods";

/// The Geode mastery's label (FACT, the exe string beside [`MASTERY_LABEL`] and `pvpmetamods`;
/// INFERRED that the 0x360 class names it as the 0x1C4 class names its own).
pub const GEODE_MASTERY_LABEL: &str = "geodemetamods";

/// Battle Level's label (FACT, the exe string, which 0x2C2's vtable names).
pub const PVP_MASTERY_LABEL: &str = "pvpmetamods";

/// The class progression's label (FACT, `FUN_140645890`).
pub const CLASS_LABEL: &str = "classmods";

/// The subclass's label: every subclass record goes under it, the file's own labels dropped (FACT,
/// `FUN_140645dc0`; OBSERVED, one modifier per stat in the goldens).
pub const SUBCLASS_LABEL: &str = "subclassmods";

/// The gems' label (FACT, `FUN_140690ef0`, the string at `0x141357a50`).
pub const GEM_LABEL: &str = "GEM_USER_STATS";

/// A power rank modifier's flags (FACT, `FUN_1408142c0`).
const POWER_RANK_FLAGS: i64 = 0x33;

/// The context bit of an owned active class, and the flag that makes a modifier need it: the
/// collection bonuses carry it (FACT, `FUN_140645890`, `FUN_14064dfe0`).
pub const OWNED_CLASS: i64 = 8;

/// The context bits of a trvd world: 1 (FACT, `FUN_1408f5f70`: no combat mode, neither a
/// Discovery nor a Delve world).
pub const WORLD_CONTEXT: i64 = 1;

/// The context bits of a player in a Delve world: `DelvingModes`, 49 = 0x31, PVE, Discovery and
/// Delve (FACT, `FUN_1408f5f70` for entity kind 0; the exe's stat-mode flags). A mob's birth keeps
/// its own 0x33 (OBSERVED, 0x0E f5 102).
pub const DELVE_CONTEXT: i64 = 0x31;

/// The world type of a Delve world, whose players take [`DELVE_CONTEXT`] and whose depth scales
/// modifiers (FACT, `FUN_1408f5f70`, `FUN_1408f27f0`: type 0x11).
pub const DELVE_WORLD_TYPE: i64 = 17;

/// The context bits of a player in a Discovery world, a geode cave: 0x10, Discovery alone, no PvE
/// bit (FACT, `FUN_1408f5f70`; OBSERVED 0x0E f5 24 = 0x10 + [`OWNED_CLASS`] in all six caves).
pub const DISCOVERY_CONTEXT: i64 = 0x10;

/// The world type of a Discovery world, a geode cave, whose players take [`DISCOVERY_CONTEXT`]
/// (FACT, the exe's world types: 16).
pub const DISCOVERY_WORLD_TYPE: i64 = 16;

/// The depth scale's bound for stat 2 on a creature, entity kind 44, 9.223372e18; every other
/// is [`BOUND`] (FACT, `FUN_1408f27f0`).
const CREATURE_HEALTH_BOUND: f32 = 9.223_372e18;

/// The stats every context counts (FACT, `FUN_140873970`).
const ACCOUNT_WIDE: [usize; 14] = [17, 21, 23, 25, 28, 29, 30, 32, 33, 34, 35, 36, 38, 41];

/// The bound of every running value (FACT, `FUN_1408f35b0`).
const BOUND: f32 = 1e9;

/// The context bit of a PvP world: a player in the PvP state ([`Registry::pvp_state`]) has it
/// (FACT `FUN_1408f5f70`, the world's combat mode).
pub const PVP: i64 = 2;

/// The class level whose rows a player in the PvP state has at least (FACT `FUN_140645890`: in
/// that state the rows of every level above the player's up to 30 are added too).
pub const PVP_CLASS_LEVEL: u32 = 30;

/// A modifier flag: applies only outside PvP (bit 7, while the context lacks bit 1).
const NOT_IN_PVP: i64 = 0x80;

/// A modifier flag: applies in the second stage (bit 6).
const STAGE_B: i64 = 0x40;

/// The operations of a modifier's field 1 (FACT, `FUN_1408f35b0`).
pub mod op {
    /// Adds to `1 +` the sum's factor.
    pub const MULTIPLY_SUM: i64 = 0;
    /// Adds.
    pub const ADD: i64 = 1;
    /// Sets, the smallest of several.
    pub const SET: i64 = 2;
    /// Drops the modifiers of the same stat and label.
    pub const NULLIFY: i64 = 3;
    /// Multiplies.
    pub const MULTIPLY: i64 = 4;
    /// A floor, the largest of several.
    pub const MINIMUM: i64 = 5;
    /// A ceiling, the smallest of several.
    pub const MAXIMUM: i64 = 6;
}

/// Where a group of modifiers comes from: the sheet replaces a source's modifiers as a whole
/// (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// The class progression.
    Class,
    /// The active class's subclass ([`subclass_modifiers`]).
    Subclass,
    /// The gear piece in the active class's slot of this slot type.
    Equipment(i64),
    /// What the host grants (trvd: the collection bonuses).
    Bonuses,
    /// The collectables the player chose for its bar, each under its slot type's name (`Flask`,
    /// `Pet`, ...): their 0x82 field 1 and their power rank key's (FACT, docs/research/
    /// gear-items.md section 6.1); the host gives them ([`Granted::Chosen`]).
    Chosen,
    /// The TRV mastery.
    Mastery,
    /// The Geode mastery.
    GeodeMastery,
    /// Battle Level, the PvP track.
    PvpMastery,
    /// The gems socketed in the active class's twelve gem slots ([`GEM_LABEL`]).
    Gems,
    /// The armor stat, which follows the others ([`armor_modifiers`]).
    Armor,
    /// What the account's Patron adds while it lasts; the host gives it ([`Granted::Patron`]).
    Patron,
    /// The day's Daily Bonus stat rows; the host gives them ([`Granted::DailyBonus`]).
    DailyBonus,
    /// The rested pool's step ([`crate::rested`]); the host gives it ([`Granted::Rested`]).
    Rested,
    /// The buffs of the player's primary club's active fixtures; the host gives them
    /// ([`Granted::ClubFixtures`], [`crate::club_fixtures::buffs_of`]).
    ClubFixtures,
    /// The `stats` of its held progression upgrades, put on with their wear
    /// ([`crate::progression::worn_stats`]).
    Progression,
    /// The ground movement modifiers of the mount of the conveyance form its player holds; the
    /// host gives them ([`Granted::Form`], `libretrv_world::conveyance_forms`).
    Form,
    // The interaction:
    /// A summon's cast modifiers (0x16E f12) while it casts, under its item's entity id: the
    /// authority adds them at the begin with the item as source and removes them at the end or
    /// the cancel (FACT `FUN_14079f120`, note section 4.2; [`crate::abilities`]); a thrower's slow
    /// the same way, until its throw.
    Cast(u64),
    /// The explorer's own rows, `discoverymod`, while its player explores a Discovery world
    /// ([`crate::geode::explorer`]).
    Explorer,
    /// The `stats` of the upgrades of the suit modules its player has bound
    /// ([`crate::geode::loadout`]): each node's rows its own, as each came under a source of its
    /// own (OBSERVED 152 and 153, `nchargeupgrademods`), so never merged.
    Modules,
    /// The rows of the companion its player keeps in 0x3AA slot 0 while it explores a cave
    /// ([`crate::geode::companion`]): its levels' `stats` and its node effects' 0x110 mods, each
    /// its own (OBSERVED 150 and 151, f5 20 and 16), so never merged.
    Companion,
    /// The 0x110 or 0x106 mods of the effect of this id while it holds ([`crate::effects`]),
    /// each with a source entity (the effect, or the holder), so never merged
    /// ([`Source::merges`]). Its changes go out as [`crate::WorldEvent::EffectStatsChanged`],
    /// and a restat leaves them alone.
    Effect(u64),
}

impl Source {
    /// Whether the authority's adder merges this source's modifiers ([`merged`]): only a modifier
    /// without a source entity (f4 −1; FACT `FUN_1408f17e0`), as every source's is but an
    /// effect's, whose f4 names the effect or its holder (FACT `FUN_1408f1fe0`), and a summon's
    /// cast modifiers, whose source is the item (FACT `FUN_14079f120`). Every variant is named,
    /// so a new one decides how it merges.
    #[must_use]
    pub fn merges(self) -> bool {
        match self {
            Self::Class
            | Self::Subclass
            | Self::Equipment(_)
            | Self::Bonuses
            | Self::Chosen
            | Self::Mastery
            | Self::GeodeMastery
            | Self::PvpMastery
            | Self::Gems
            | Self::Armor
            | Self::Patron
            | Self::DailyBonus
            | Self::Rested
            | Self::ClubFixtures
            | Self::Progression
            | Self::Form
            | Self::Explorer => true,
            Self::Cast(_) | Self::Effect(_) | Self::Modules | Self::Companion => false,
        }
    }
}

/// What a change of a sheet changed, for the player's 0x0E delta: the keys of field 1 it removed
/// and the entries it added, and the context when it changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatChange {
    /// The removed keys, in key order.
    pub removed: Vec<u64>,
    /// The added entries, in key order.
    pub added: Vec<(u64, Modifier)>,
    /// The context mask, field 5, when it changed.
    pub context: Option<i64>,
    /// How many modifiers the sheet holds after the change, the map's count.
    pub size: usize,
}

impl StatChange {
    /// Whether nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty() && self.context.is_none()
    }

    /// This change followed by `later` ([`StatChange`]'s order: removals, then additions).
    pub(crate) fn merge(&mut self, later: Self) {
        for key in later.removed {
            if let Some(at) = self.added.iter().position(|(added, _)| *added == key) {
                self.added.remove(at);
            } else {
                self.removed.push(key);
            }
        }
        self.added.extend(later.added);
        self.removed.sort_unstable();
        self.added.sort_by_key(|(key, _)| *key);
        self.context = later.context.or(self.context);
        self.size = later.size;
    }
}

/// A player's stats (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct StatSheet {
    base: [f32; STAT_COUNT],
    modifiers: BTreeMap<u64, Modifier>,
    sources: BTreeMap<Source, Vec<u64>>,
    next_key: u64,
    context: i64,
    /// The held stat transmutations by effect id, each with the copies it makes now (module
    /// docs).
    transmutes: BTreeMap<u64, (Transmute, Vec<Modifier>)>,
    /// The movement modifiers of the conveyance its player rides ([`StatSheet::ride`]).
    conveyance: Vec<Modifier>,
    /// The stat ranges of its `SetStatRescaler` mode ([`StatSheet::rescale`]).
    ranges: Option<Arc<BTreeMap<usize, StatRange>>>,
    /// Its world's Delve depth, `None` outside a Delve world ([`StatSheet::set_depth`]).
    depth: Option<i64>,
    /// The stat of its maximum health: [`MAX_HEALTH`], or [`MAX_EXPLORATION`] while it explores
    /// ([`StatSheet::explore`]).
    health_stat: usize,
}

impl StatSheet {
    /// The context mask's class default (FACT, the schema's default of 0x0E field 5).
    const DEFAULT_CONTEXT: i64 = 0x33;

    /// A sheet of `base` with no modifier and the default context.
    #[must_use]
    pub fn new(base: [f32; STAT_COUNT]) -> Self {
        Self {
            base,
            modifiers: BTreeMap::new(),
            sources: BTreeMap::new(),
            next_key: 0,
            context: Self::DEFAULT_CONTEXT,
            transmutes: BTreeMap::new(),
            conveyance: Vec::new(),
            ranges: None,
            depth: None,
            health_stat: MAX_HEALTH,
        }
    }

    /// Makes it an explorer's (`on`), whose maximum health is the G.A.S. battery, stat
    /// [`MAX_EXPLORATION`], or a player's again, stat [`MAX_HEALTH`] (FACT `FUN_1408c0ff0`: stat 36
    /// for an entity with 0x35C in a type-16 world; [`crate::geode::explorer`]). Nothing is told:
    /// its own entity's 0x35C says it.
    pub fn explore(&mut self, on: bool) {
        self.health_stat = if on { MAX_EXPLORATION } else { MAX_HEALTH };
    }

    /// Whether it is an explorer's ([`StatSheet::explore`]).
    #[must_use]
    pub fn explorer(&self) -> bool {
        self.health_stat == MAX_EXPLORATION
    }

    /// Sets stat `stat` of its base array to `value` (an explorer's G.A.S. and N-Charge bases,
    /// `data/geode/explorer.yaml`); a stat past the array changes nothing.
    pub fn set_base(&mut self, stat: usize, value: f32) {
        if let Some(base) = self.base.get_mut(stat) {
            *base = value;
        }
    }

    /// Stat `stat` as [`StatSheet::value`] gives it without the modifiers of `keys`: what a change
    /// that added them read between its removals and its additions (the explorer's rescale,
    /// [`crate::geode::explorer`]).
    #[must_use]
    pub fn value_without(&self, stat: usize, keys: &[u64]) -> f32 {
        let mut before = self.clone();
        for key in keys {
            before.modifiers.remove(key);
        }
        before.value(stat)
    }

    /// The base array.
    #[must_use]
    pub fn base(&self) -> &[f32; STAT_COUNT] {
        &self.base
    }

    /// The modifiers, by the key the player's client holds each under.
    #[must_use]
    pub fn modifiers(&self) -> &BTreeMap<u64, Modifier> {
        &self.modifiers
    }

    /// The context mask.
    #[must_use]
    pub fn context(&self) -> i64 {
        self.context
    }

    /// Whether `source` holds `modifiers` as [`StatSheet::set`] would set them.
    #[must_use]
    pub fn holds(&self, source: Source, modifiers: &[Modifier]) -> bool {
        let modifiers = if source.merges() {
            merged(modifiers.to_vec())
        } else {
            modifiers.to_vec()
        };
        let held = self.sources.get(&source).into_iter().flatten();
        let held: Vec<&Modifier> = held.filter_map(|key| self.modifiers.get(key)).collect();
        held.len() == modifiers.len() && held.iter().zip(&modifiers).all(|(a, b)| *a == b)
    }

    /// `source`'s modifiers told again, as the class armor's refresh re-adds them at every suit
    /// rebind (FACT `FUN_140647fc0`; [`crate::geode::loadout`]): with `fresh`, under new keys from
    /// one above the highest held, the old ones removed (OBSERVED 149 deleted, 157 added at a
    /// visit's first choice); else under their own keys again (OBSERVED op 1 on 157 at the later
    /// ones). Nothing for a source that holds none.
    #[must_use]
    pub fn renew(&mut self, source: Source, fresh: bool) -> StatChange {
        let Some(keys) = self.sources.get(&source).cloned() else {
            return self.unchanged();
        };
        if !fresh {
            let held = keys
                .iter()
                .filter_map(|key| Some((*key, self.modifiers.get(key)?.clone())));
            return StatChange {
                added: held.collect(),
                size: self.modifiers.len(),
                ..StatChange::default()
            };
        }
        let mut next = self.modifiers.keys().next_back().map_or(0, |last| last + 1);
        let mut added = Vec::with_capacity(keys.len());
        for key in &keys {
            if let Some(modifier) = self.modifiers.remove(key) {
                added.push((next, modifier));
                next += 1;
            }
        }
        for (key, modifier) in &added {
            self.modifiers.insert(*key, modifier.clone());
        }
        self.next_key = self.next_key.max(next);
        self.sources
            .insert(source, added.iter().map(|(key, _)| *key).collect());
        StatChange {
            removed: keys,
            added,
            context: None,
            size: self.modifiers.len(),
        }
    }

    /// Replaces `source`'s modifiers with `modifiers`, merged as the authority's adder merges them
    /// ([`merged`]) where it does ([`Source::merges`]) and as they are where it does not, under
    /// fresh keys; nothing changes when they are the ones it holds. The keys of the other sources
    /// stay.
    pub fn set(&mut self, source: Source, modifiers: Vec<Modifier>) -> StatChange {
        let modifiers = if source.merges() {
            merged(modifiers)
        } else {
            modifiers
        };
        let held: Vec<&Modifier> = self
            .sources
            .get(&source)
            .into_iter()
            .flatten()
            .filter_map(|key| self.modifiers.get(key))
            .collect();
        if held.len() == modifiers.len() && held.iter().zip(&modifiers).all(|(a, b)| *a == b) {
            return self.unchanged();
        }
        let removed = self.sources.remove(&source).unwrap_or_default();
        for key in &removed {
            self.modifiers.remove(key);
        }
        let mut added = Vec::with_capacity(modifiers.len());
        for modifier in modifiers {
            let key = self.next_key;
            self.next_key += 1;
            self.modifiers.insert(key, modifier.clone());
            added.push((key, modifier));
        }
        if !added.is_empty() {
            self.sources
                .insert(source, added.iter().map(|(key, _)| *key).collect());
        }
        if let Source::Equipment(slot) = source {
            self.retransmute(slot);
        }
        StatChange {
            removed,
            added,
            context: None,
            size: self.modifiers.len(),
        }
    }

    /// Holds the stat transmutation `rule` of the effect `effect`, or drops it with `None`: its
    /// copies of the modifiers of the gear at its slot type ([`transmuted`]) count in the values
    /// and follow that gear, but are no change the client is told (module docs).
    pub fn transmute(&mut self, effect: u64, rule: Option<&Transmute>) {
        match rule {
            Some(rule) => {
                let copies = transmuted(rule, self.of(Source::Equipment(rule.slot_type)));
                self.transmutes.insert(effect, (rule.clone(), copies));
            }
            None => {
                self.transmutes.remove(&effect);
            }
        }
    }

    /// Makes again the copies of the transmutations of slot type `slot` (FACT `FUN_1407b50f0`: at
    /// each change of the item there).
    fn retransmute(&mut self, slot: i64) {
        let gear: Vec<Modifier> = self.of(Source::Equipment(slot)).cloned().collect();
        for (rule, copies) in self.transmutes.values_mut() {
            if rule.slot_type == slot {
                *copies = transmuted(rule, &gear);
            }
        }
    }

    /// The modifiers `source` holds.
    fn of(&self, source: Source) -> impl Iterator<Item = &Modifier> {
        let keys = self.sources.get(&source).into_iter().flatten();
        keys.filter_map(|key| self.modifiers.get(key))
    }

    /// Every modifier that counts in the values: the keyed map's, the transmutations', then the
    /// conveyance's.
    fn counting(&self) -> impl Iterator<Item = &Modifier> {
        let copies = self.transmutes.values().flat_map(|(_, copies)| copies);
        self.modifiers
            .values()
            .chain(copies)
            .chain(&self.conveyance)
    }

    /// Holds `modifiers` as those of the conveyance its player rides ([`conveyance_modifiers`]),
    /// in place of the ones held, none on foot: its own client adds them to its field 6 and tells
    /// no one (FACT `FUN_1407717f0`, `FUN_1408f21a0`), so they count in the values as the
    /// recompute counts field 6 (a Set the smallest, dropped by a Nullify of their label; FACT
    /// `FUN_1408f35b0`) and are no change to tell.
    pub fn ride(&mut self, modifiers: Vec<Modifier>) {
        self.conveyance = modifiers;
    }

    /// Drops every effect's modifiers ([`Source::Effect`]) and transmutations, the other sources'
    /// keys kept: whether it dropped any.
    pub(crate) fn clear_effects(&mut self) -> bool {
        let transmuted = !self.transmutes.is_empty();
        self.transmutes.clear();
        let effects: Vec<Source> = self
            .sources
            .keys()
            .copied()
            .filter(|source| matches!(source, Source::Effect(_)))
            .collect();
        let mut change = self.unchanged();
        for source in effects {
            change.merge(self.set(source, Vec::new()));
        }
        transmuted || !change.is_empty()
    }

    /// Rescales its stats by `ranges`, a `SetStatRescaler` mode's, or stops with `None` (FACT
    /// `FUN_14072f450`: the stats component's rescaler; [`libretrv_content::tables::StatRanges`]):
    /// no modifier changes, so nothing is told but the mode.
    pub fn rescale(&mut self, ranges: Option<Arc<BTreeMap<usize, StatRange>>>) {
        self.ranges = ranges;
    }

    /// Sets its world's Delve depth, `None` outside a Delve world (module docs): its client reads
    /// the depth from the world's 0x3ac f7, so nothing is told here.
    pub fn set_depth(&mut self, depth: Option<i64>) {
        self.depth = depth;
    }

    /// Its world's Delve depth ([`StatSheet::set_depth`]).
    #[must_use]
    pub fn depth(&self) -> Option<i64> {
        self.depth
    }

    /// What `modifier` counts in its recompute: f2 × its [`depth_scale`] + f8, a player's (FACT,
    /// `FUN_1408f35b0`).
    fn amount(&self, modifier: &Modifier) -> f32 {
        modifier.amount * depth_scale(modifier, self.depth, false) + modifier.added
    }

    /// Sets the context mask.
    pub fn set_context(&mut self, context: i64) -> StatChange {
        if context == self.context {
            return self.unchanged();
        }
        self.context = context;
        StatChange {
            context: Some(context),
            ..self.unchanged()
        }
    }

    fn unchanged(&self) -> StatChange {
        StatChange {
            size: self.modifiers.len(),
            ..StatChange::default()
        }
    }

    /// Whether `modifier` counts for `stat` in this sheet's context (FACT, `FUN_1408f35b0` step
    /// 3).
    fn applies(&self, stat: usize, modifier: &Modifier) -> bool {
        let flags = modifier.flags;
        let ctx = self.context;
        if flags & OWNED_CLASS != 0 && ctx & OWNED_CLASS == 0 {
            return false;
        }
        if flags & NOT_IN_PVP != 0 && ctx & PVP != 0 {
            return false;
        }
        ctx & flags & !OWNED_CLASS != 0 || ACCOUNT_WIDE.contains(&stat)
    }

    /// Stat `stat` as the client computes it (FACT, `FUN_1408f35b0`; docs/research/protocol-map/
    /// alive-and-stats.md section 3.2): the base, then the modifiers that count, each its f2 ×
    /// its Delve depth scale + f8 ([`depth_scale`]), the first stage's adds, factors and sums,
    /// the floor and ceiling, a set, then the second stage's. Field 3's providers are left out:
    /// trvd sends none. 0 for a stat past the array.
    #[must_use]
    pub fn value(&self, stat: usize) -> f32 {
        let Some(&base) = self.base.get(stat) else {
            return 0.0;
        };
        self.recompute(stat, base)
    }

    /// Stat `stat` recomputed over `base` as [`StatSheet::value`] does, in f64 and with no bound:
    /// the server's own number, a mob's most health (ours; OBSERVED 103-463 capture: the Hard
    /// Dreadnought's 0x02 f22 was its MaxHealth × 3, 1,737,150,000, past the client's bound).
    #[must_use]
    pub fn unbounded(&self, stat: usize, base: f64) -> f64 {
        self.recompute(stat, base)
    }

    /// [`StatSheet::value`]'s steps over `base`, in the running number `T`.
    fn recompute<T: Running>(&self, stat: usize, base: T) -> T {
        let stat_number = i64::try_from(stat).unwrap_or(i64::MAX);
        let counted: Vec<&Modifier> = self
            .counting()
            .filter(|m| m.stat == stat_number && self.applies(stat, m))
            .collect();
        let nullified: Vec<&str> = counted
            .iter()
            .filter(|m| m.op == op::NULLIFY)
            .map(|m| m.label.as_str())
            .collect();
        let mut a = Stage::new(base.bound());
        let mut b = Stage::new(T::of(0.0));
        let mut floor: Option<T> = None;
        let mut ceiling: Option<T> = None;
        let mut set: Option<T> = None;
        for m in counted {
            if m.op != op::NULLIFY && nullified.contains(&m.label.as_str()) {
                continue;
            }
            let amount = T::of(self.amount(m));
            let stage = if m.flags & STAGE_B == 0 {
                &mut a
            } else {
                &mut b
            };
            match m.op {
                op::ADD => stage.add = (stage.add + amount).bound(),
                op::MULTIPLY => stage.mul = (stage.mul * amount).bound(),
                op::MULTIPLY_SUM => stage.sum = (stage.sum + amount).bound(),
                op::SET => set = Some(set.map_or(amount, |s| s.min(amount))),
                op::MINIMUM => floor = Some(floor.map_or(amount, |f| f.max(amount))),
                op::MAXIMUM => ceiling = Some(ceiling.map_or(amount, |c| c.min(amount))),
                _ => {}
            }
        }
        let limit = |v: T| {
            let v = floor.map_or(v, |f| v.max(f));
            ceiling.map_or(v, |c| v.min(c))
        };
        let mut v = limit((a.add * a.mul * a.sum).bound());
        if let Some(set) = set {
            v = set;
        }
        // Its rescaler's range, between the set and the second stage (FACT `FUN_1408f35b0`).
        if let Some(range) = self.ranges.as_ref().and_then(|ranges| ranges.get(&stat)) {
            v = T::of(range.rescale(v.single()));
        }
        limit(((v + b.add) * b.mul * b.sum).bound())
    }

    /// Every stat ([`StatSheet::value`]).
    #[must_use]
    pub fn values(&self) -> [f32; STAT_COUNT] {
        std::array::from_fn(|stat| self.value(stat))
    }

    /// Stat `stat` as the client's integer getter gives it: `floor(v + 0.5)` (FACT,
    /// `FUN_1408f2590`).
    #[must_use]
    pub fn integer(&self, stat: usize) -> i64 {
        (self.value(stat) + 0.5).floor() as i64
    }

    /// The power rank: stat [`POWER_RANK`] as an integer.
    #[must_use]
    pub fn power_rank(&self) -> i64 {
        self.integer(POWER_RANK)
    }

    /// The maximum health: stat [`MAX_HEALTH`], an explorer's stat [`MAX_EXPLORATION`]
    /// ([`StatSheet::explore`]).
    #[must_use]
    pub fn max_health(&self) -> f64 {
        f64::from(self.value(self.health_stat))
    }

    /// The maximum energy, stat [`MAX_ENERGY`].
    #[must_use]
    pub fn max_energy(&self) -> f32 {
        self.value(MAX_ENERGY)
    }

    /// The factor of a kill's experience ([`EXPERIENCE_BOOST`]): 1 plus each ExperienceBoost
    /// modifier that counts, read with its operation, an Add's amount ÷ 100 (the Patron's 50, "+50%
    /// XP") and a MultiplySum's as it is (the Double Experience Potion's 1.0, "double XP"); the
    /// base and the other operations left out (ours).
    #[must_use]
    pub fn experience_factor(&self) -> f64 {
        let stat = i64::try_from(EXPERIENCE_BOOST).unwrap_or_default();
        let counted = self.counting();
        let counted = counted.filter(|m| m.stat == stat && self.applies(EXPERIENCE_BOOST, m));
        let added = counted.map(|m| match m.op {
            op::ADD => f64::from(self.amount(m)) / 100.0,
            op::MULTIPLY_SUM => f64::from(self.amount(m)),
            _ => 0.0,
        });
        (1.0 + added.sum::<f64>()).max(1.0)
    }

    /// The source whose modifier the sheet holds under `key`, if it holds one: a host writes a
    /// cast's modifiers with their item as source ([`Source::Cast`]).
    #[must_use]
    pub fn source_of(&self, key: u64) -> Option<Source> {
        self.sources
            .iter()
            .find(|(_, keys)| keys.contains(&key))
            .map(|(source, _)| *source)
    }
}

/// `modifiers` as the authority's adder leaves them in the map (FACT, `FUN_1408f17e0`, for a
/// modifier without a source entity, [`Source::merges`]): one matching an earlier one is combined
/// into it by its operation (OBSERVED, the goldens' class records, counts only).
#[must_use]
pub fn merged(modifiers: Vec<Modifier>) -> Vec<Modifier> {
    let mut out: Vec<Modifier> = Vec::with_capacity(modifiers.len());
    for modifier in modifiers {
        let held = out.iter_mut().find(|held| {
            held.stat == modifier.stat
                && held.op == modifier.op
                && held.label == modifier.label
                && held.flags == modifier.flags
                && held.depth_mode == modifier.depth_mode
        });
        let Some(held) = held else {
            out.push(modifier);
            continue;
        };
        match modifier.op {
            op::MULTIPLY_SUM | op::ADD => held.amount += modifier.amount,
            op::SET | op::NULLIFY => held.amount = modifier.amount,
            op::MULTIPLY => held.amount *= modifier.amount,
            _ => {}
        }
    }
    out
}

/// The copies the stat transmutation `rule` makes of `gear`, its slot's modifiers (FACT
/// `FUN_1407b4a10`, `FUN_1407b4db0`): each modifier of an entry's `from` stat moves to its `to`,
/// and in mode 0 a second copy stays on `from` that cancels it, an Add's amount negated and any
/// other operation's inverted.
#[must_use]
pub fn transmuted<'a>(
    rule: &Transmute,
    gear: impl IntoIterator<Item = &'a Modifier>,
) -> Vec<Modifier> {
    let mut copies = Vec::new();
    for modifier in gear {
        let entries = rule.entries.iter();
        for entry in entries.filter(|entry| entry.from == modifier.stat) {
            if entry.mode == 0 {
                let whole = modifier.amount + modifier.added;
                let (amount, added) = match modifier.op {
                    op::ADD => (-modifier.amount, -modifier.added),
                    _ if whole != 0.0 => (1.0 / whole, 0.0),
                    _ => (0.0, 0.0),
                };
                copies.push(Modifier {
                    amount,
                    added,
                    ..modifier.clone()
                });
            }
            copies.push(Modifier {
                stat: entry.to,
                ..modifier.clone()
            });
        }
    }
    copies
}

/// One stage's running values: the first stage's add starts at the base.
struct Stage<T> {
    add: T,
    mul: T,
    sum: T,
}

impl<T: Running> Stage<T> {
    fn new(add: T) -> Self {
        Self {
            add,
            mul: T::of(1.0),
            sum: T::of(1.0),
        }
    }
}

/// The number a recompute runs in: the client's f32, each running value within [`BOUND`]
/// ([`StatSheet::value`]), or f64 with no bound ([`StatSheet::unbounded`]).
trait Running: Copy + std::ops::Add<Output = Self> + std::ops::Mul<Output = Self> {
    fn of(amount: f32) -> Self;
    fn bound(self) -> Self;
    fn min(self, other: Self) -> Self;
    fn max(self, other: Self) -> Self;
    fn single(self) -> f32;
}

impl Running for f32 {
    fn of(amount: f32) -> Self {
        amount
    }
    fn bound(self) -> Self {
        self.clamp(-BOUND, BOUND)
    }
    fn min(self, other: Self) -> Self {
        f32::min(self, other)
    }
    fn max(self, other: Self) -> Self {
        f32::max(self, other)
    }
    fn single(self) -> f32 {
        self
    }
}

impl Running for f64 {
    fn of(amount: f32) -> Self {
        f64::from(amount)
    }
    fn bound(self) -> Self {
        self
    }
    fn min(self, other: Self) -> Self {
        f64::min(self, other)
    }
    fn max(self, other: Self) -> Self {
        f64::max(self, other)
    }
    #[allow(clippy::cast_possible_truncation)]
    fn single(self) -> f32 {
        self as f32
    }
}

/// The context mask of a player in a trvd world: [`WORLD_CONTEXT`], with [`OWNED_CLASS`] while
/// its active class is owned.
#[must_use]
pub fn context(owned: bool) -> i64 {
    WORLD_CONTEXT | if owned { OWNED_CLASS } else { 0 }
}

/// The world bits of a world of type `world_type`: [`DELVE_CONTEXT`] in a Delve world,
/// [`DISCOVERY_CONTEXT`] in a Discovery world, else [`WORLD_CONTEXT`] (FACT, `FUN_1408f5f70`).
#[must_use]
pub fn world_bits(world_type: i64) -> i64 {
    match world_type {
        DELVE_WORLD_TYPE => DELVE_CONTEXT,
        DISCOVERY_WORLD_TYPE => DISCOVERY_CONTEXT,
        _ => WORLD_CONTEXT,
    }
}

/// `context` with its world bits (those [`DELVE_CONTEXT`] holds) replaced by `bits`, its other
/// bits kept.
#[must_use]
pub fn in_world(context: i64, bits: i64) -> i64 {
    (context & !DELVE_CONTEXT) | bits
}

/// The factor of `modifier`'s f2 in a recompute (FACT, `FUN_1408f27f0`): 1 but for an f7 of 1 in
/// a Delve world of depth `depth`, where it is `(depth × f6)²` in f32, at most 1e9, or 9.223372e18
/// for stat 2 on a `creature` (entity kind 44); never below 0, so the sign is f2's.
#[must_use]
pub fn depth_scale(modifier: &Modifier, depth: Option<i64>, creature: bool) -> f32 {
    let Some(depth) = depth.filter(|_| modifier.depth_mode == 1) else {
        return 1.0;
    };
    let scale = depth as f32 * modifier.depth_factor;
    let health = usize::try_from(modifier.stat).ok() == Some(MAX_HEALTH);
    let bound = if health && creature {
        CREATURE_HEALTH_BOUND
    } else {
        BOUND
    };
    (scale * scale).min(bound)
}

/// `context` with [`PVP`] set in the PvP state, cleared out of it, its other bits kept.
#[must_use]
pub fn pvp_context(context: i64, pvp: bool) -> i64 {
    if pvp { context | PVP } else { context & !PVP }
}

/// `context` with [`OWNED_CLASS`] set while the active class is `owned`, cleared on a trial
/// (`crate::class`; FACT `FUN_140645890`), its other bits kept.
#[must_use]
pub fn owned_context(context: i64, owned: bool) -> i64 {
    if owned {
        context | OWNED_CLASS
    } else {
        context & !OWNED_CLASS
    }
}

/// A power rank modifier of `amount` under `label`: `{f0 25, f1 Add, f2 amount, f3 label, f5
/// 0x33}` (FACT, `FUN_1408142c0`).
#[must_use]
pub fn power_rank_modifier(amount: i64, label: &str) -> Modifier {
    let amount = amount as f32;
    Modifier {
        stat: POWER_RANK as i64,
        op: op::ADD,
        amount,
        label: label.to_owned(),
        flags: POWER_RANK_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// The class progression's modifiers at `level`: the power rank of the level, 15 × it, then the
/// stat records of every level from 1 to it, all labelled [`CLASS_LABEL`] (FACT,
/// `FUN_140645890`); in the PvP state `pvp` the records of every level up to
/// [`PVP_CLASS_LEVEL`] at least (FACT, the same), the power rank the level's still (PVP_RANK).
#[must_use]
pub fn class_modifiers(gear: Option<&ClassGear>, level: u32, pvp: bool) -> Vec<Modifier> {
    let mut modifiers = vec![power_rank_modifier(15 * i64::from(level), CLASS_LABEL)];
    let rows = if pvp {
        level.max(PVP_CLASS_LEVEL)
    } else {
        level
    };
    modifiers.extend(
        gear.into_iter()
            .flat_map(|gear| gear.stats_at(u64::from(rows)))
            .map(|record| Modifier {
                label: CLASS_LABEL.to_owned(),
                ..record.clone()
            }),
    );
    modifiers
}

/// A subclass's modifiers, the class of `gear` at its own `level` (FACT, `FUN_140645dc0`,
/// `FUN_140814d10`): its subclass stat records of every subclass level up to it, labelled
/// [`SUBCLASS_LABEL`] and summed as the adder merges them ([`merged`]), then 15 × the subclass
/// levels with records in power rank under the same label; none for a class with no records (ours:
/// no zero row).
#[must_use]
pub fn subclass_modifiers(gear: &ClassGear, level: u32) -> Vec<Modifier> {
    let level = u64::from(level.max(1));
    let rows = gear.subclass_stats_at(level).map(|record| Modifier {
        label: SUBCLASS_LABEL.to_owned(),
        ..record.clone()
    });
    let mut modifiers = merged(rows.collect());
    let levels = i64::try_from(gear.subclass_levels_at(level)).unwrap_or_default();
    if levels > 0 {
        modifiers.push(power_rank_modifier(15 * levels, SUBCLASS_LABEL));
    }
    modifiers
}

/// A gear piece's power rank (FACT, `FUN_14078aa90`, in the client's single precision): its
/// rarity's power rank `base`; `n` the sum of its rolls' boosts, twice the number of rolls for a
/// ring; `p = base × (1 + 0.0375 n)`; `k` its level; `round(max(p × (1 + 0.06 k), p + k))`.
#[must_use]
pub fn gear_power_rank(base: i64, rolls: &[StatRoll], ring: bool, level: i64) -> i64 {
    let n = if ring {
        2 * rolls.len() as i64
    } else {
        rolls.iter().map(|roll| roll.boosts).sum()
    };
    let p = base as f32 * (n as f32 * 0.0375 + 1.0);
    let k = level as f32;
    let scaled = (k * 0.06 + 1.0) * p;
    (scaled.max(k + p) + 0.5) as i64
}

/// What an equipped item adds under `label`, its slot type's name (FACT, `FUN_1407c13f0` with
/// `FUN_140760d30`): its 0x82 field 1 (a rolled item's own, else its prefab's), then a power rank
/// modifier of its 0x82 field 3's key when it names one, then one of its gear power rank when it
/// is gear ([`gear_power_rank`]).
#[must_use]
pub fn item_modifiers(
    def: &ItemDef,
    data: &ItemData,
    ranks: &PowerRankTable,
    label: &str,
) -> Vec<Modifier> {
    let prefab_stats = def.equip.as_ref().map(|equip| equip.modifiers.as_slice());
    let stats = match data {
        ItemData::Gear(gear) => gear.stats.as_slice(),
        ItemData::Gem(gem) => gem.stats.as_slice(),
        ItemData::Plain | ItemData::Fish(_) | ItemData::Reliquary(_) | ItemData::Upgraded(_) => {
            prefab_stats.unwrap_or_default()
        }
    };
    let mut modifiers: Vec<Modifier> = stats
        .iter()
        .map(|m| Modifier {
            label: label.to_owned(),
            ..m.clone()
        })
        .collect();
    let key = def.equip.as_ref().map_or(0, |equip| equip.power_rank_key);
    if key != 0 {
        modifiers.push(power_rank_modifier(ranks.get(key), label));
    }
    if let Some(gear) = &def.gear {
        let ring = def
            .equip
            .as_ref()
            .is_some_and(|equip| equip.slot_type == slot_type::RING);
        let (rarity, rolls, level) = match data {
            ItemData::Gear(own) => (own.rarity, own.rolls.as_slice(), own.level),
            _ => (def.rarity, gear.rolls.as_slice(), gear.level),
        };
        let rank = gear_power_rank(ranks.of_rarity(rarity), rolls, ring, level);
        modifiers.push(power_rank_modifier(rank, label));
    }
    modifiers
}

/// What owning a collectable with a bonus adds (FACT, `FUN_14064c000`, `FUN_14064dfe0`): its
/// modifiers under their own labels with [`OWNED_CLASS`] added to their flags, then a power rank
/// modifier of its key under its power rank label, flags `0x33 | 8`, when it names a key.
#[must_use]
pub fn collection_modifiers(bonus: &CollectionBonus, ranks: &PowerRankTable) -> Vec<Modifier> {
    let mut modifiers: Vec<Modifier> = bonus
        .modifiers
        .iter()
        .map(|m| Modifier {
            flags: m.flags | OWNED_CLASS,
            ..m.clone()
        })
        .collect();
    if bonus.power_rank_key != 0 {
        let mut rank =
            power_rank_modifier(ranks.get(bonus.power_rank_key), &bonus.power_rank_label);
        rank.flags |= OWNED_CLASS;
        modifiers.push(rank);
    }
    modifiers
}

/// What owning a badge with a bonus adds (FACT, `FUN_14064ded0`, its list built by
/// `FUN_14060fa20` and `FUN_14060f470`): its 0x256 modifiers with their own flags, then a power
/// rank modifier of its key with an empty label, when it names a key. Unlike a collection
/// bonus, nothing adds [`OWNED_CLASS`]: `FUN_1408f1fe0` ORs in 0 for a badge, 8 for a collectable.
#[must_use]
pub fn badge_modifiers(bonus: &CollectionBonus, ranks: &PowerRankTable) -> Vec<Modifier> {
    let mut modifiers = bonus.modifiers.clone();
    if bonus.power_rank_key != 0 {
        let rank = ranks.get(bonus.power_rank_key);
        modifiers.push(power_rank_modifier(rank, &bonus.power_rank_label));
    }
    modifiers
}

/// What the gems socketed in a class's slots add (FACT, `FUN_140690ef0`): each gem's 0x82 field 1
/// under [`GEM_LABEL`], in slot order, then one power rank modifier of `power_rank`, the sum of
/// their gem power ranks (`FUN_140692290`), which the authority adds even when it is 0.
#[must_use]
pub fn gem_modifiers<'a>(
    stats: impl IntoIterator<Item = &'a Modifier>,
    power_rank: i64,
) -> Vec<Modifier> {
    let mut modifiers: Vec<Modifier> = stats
        .into_iter()
        .map(|m| Modifier {
            label: GEM_LABEL.to_owned(),
            ..m.clone()
        })
        .collect();
    modifiers.push(power_rank_modifier(power_rank, GEM_LABEL));
    modifiers
}

/// The authority's rebuild of the gems' stats (FACT, `FUN_140690ef0`): each gem's Gem Gain from
/// `sheet` first ([`crate::sockets::follow_gains`], `FUN_1406914d0`), then the gems' source of
/// class block `block` ([`gem_source`]), none while the sheet's context holds [`PVP`] (FACT
/// `FUN_140690e00` skips the gems in the PvP state). Its change, and the gems patched.
pub(crate) fn rebuild_gems(
    content: &WorldContent,
    block: usize,
    inventory: &mut Inventory,
    sheet: &mut StatSheet,
) -> (StatChange, InventoryUpdate) {
    let gains = crate::sockets::follow_gains(inventory, block, sheet, content);
    let gems = if sheet.context() & PVP == 0 {
        gem_source(content, block, inventory)
    } else {
        Vec::new()
    };
    let change = sheet.set(Source::Gems, gems);
    (change, gains)
}

/// The gems' modifiers of class block `block` in `inventory` ([`gem_modifiers`]): the stats of
/// each gem in its slots, unscaled, and the sum of their power ranks, each with its Gem Gain
/// ([`crate::sockets::item_power_rank`]; FACT, `FUN_140690ef0`).
fn gem_source(content: &WorldContent, block: usize, inventory: &Inventory) -> Vec<Modifier> {
    let gems: Vec<_> = crate::sockets::socketed(inventory, block)
        .map(|(_, item)| item)
        .collect();
    let power_rank = gems
        .iter()
        .map(|item| crate::sockets::item_power_rank(item, content))
        .sum();
    let stats = gems.iter().flat_map(|item| match &item.data {
        ItemData::Gem(gem) => gem.stats.as_slice(),
        _ => &[],
    });
    gem_modifiers(stats, power_rank)
}

/// Which sources a restat recomputes ([`Registry::restat`]); the armor follows every restat.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Restat {
    /// The class progression and the subclass: a class switch, a level up, a subclass chosen.
    pub(crate) class: bool,
    /// The active class's gear and gems: a class switch, an equip, a change of the class
    /// inventory, a gem socketed or removed.
    pub(crate) equipment: bool,
}

impl Restat {
    /// Every source of the world's knowledge.
    pub(crate) const ALL: Self = Self {
        class: true,
        equipment: true,
    };
}

/// A source of modifiers the host gives rather than the world works out
/// ([`Registry::set_granted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granted {
    /// The collection bonuses of what the account owns ([`Source::Bonuses`]).
    Bonuses,
    /// The collectables the player chose ([`Source::Chosen`]).
    Chosen,
    /// What its Patron adds ([`Source::Patron`]).
    Patron,
    /// The day's Daily Bonus ([`Source::DailyBonus`]).
    DailyBonus,
    /// The rested pool's step ([`Source::Rested`]).
    Rested,
    /// The primary club's fixture buffs ([`Source::ClubFixtures`]).
    ClubFixtures,
    /// The speed of a conveyance form's mount while the form holds ([`Source::Form`]).
    Form,
}

impl Granted {
    fn source(self) -> Source {
        match self {
            Self::Bonuses => Source::Bonuses,
            Self::Chosen => Source::Chosen,
            Self::Patron => Source::Patron,
            Self::DailyBonus => Source::DailyBonus,
            Self::Rested => Source::Rested,
            Self::ClubFixtures => Source::ClubFixtures,
            Self::Form => Source::Form,
        }
    }
}

/// What a chosen collectable adds under its slot type's name (FACT, docs/research/gear-items.md
/// section 6.1: the authority applies a chosen collectable as an equipped item of its slot): its
/// 0x82 field 1 and its power rank key's power rank ([`item_modifiers`]); nothing for one whose
/// slot type has no name.
#[must_use]
pub fn chosen_modifiers(
    def: &ItemDef,
    ranks: &PowerRankTable,
    bar_slot_type: i64,
) -> Vec<Modifier> {
    slot_type::name(bar_slot_type)
        .map(|label| item_modifiers(def, &ItemData::Plain, ranks, label))
        .unwrap_or_default()
}

/// The movement modifiers the conveyance `def` gives the client of its rider moving as `moving`
/// (the ride's conveyance kind: 2 through a glide, 3 on a boat), as that client picks them every
/// frame (FACT `FUN_1406f9af0`, `FUN_140773030`): the kind is `moving` when it is 2 or 3 and the
/// conveyance lists it (0xA0 s1 f5), else 1 when it lists 1 but not 0, else 0, and the modifiers
/// are f6's element of that kind, none without one. The client's glide also needs the air and its
/// boat the water, and its magrider's 1 a flag with 0 listed (INFERRED: the ride's kind follows
/// them, from `EnableWingsMovement` and the boat's mount).
#[must_use]
pub fn conveyance_modifiers(def: &ItemDef, moving: i64) -> Vec<Modifier> {
    let lists = |kind: i64| def.conveyance_kinds.contains(&kind);
    let kind = match moving {
        2 | 3 if lists(moving) => moving,
        _ if lists(1) && !lists(0) => 1,
        _ => 0,
    };
    let element = def.movement.iter().find(|element| element.kind == kind);
    element
        .map(|element| element.modifiers.clone())
        .unwrap_or_default()
}

/// The armor stat's label (FACT, `FUN_140647fc0`).
pub const ARMOR_LABEL: &str = "ArmorMods";

/// The armor stat (FACT, `FUN_140647fc0`).
pub const ARMOR: i64 = 44;

/// The armor modifiers of a class with the gear table `gear`, from `sheet`'s stats and the item
/// type of the bound weapon (FACT, `FUN_140647fc0`; [`libretrv_content::tables::ArmorStat`]): per
/// entry whose weapon types are none or hold the weapon's, an `EquippedStats` entry's stat (its
/// square root with mode 1) times its factor, a `Profession` entry's profession level times it, 0
/// in trvd, which has no profession; each above 0 an Add on [`ARMOR`] labelled [`ARMOR_LABEL`]
/// with the class default flags.
#[must_use]
pub fn armor_modifiers(
    gear: Option<&ClassGear>,
    sheet: &StatSheet,
    weapon: Option<i64>,
) -> Vec<Modifier> {
    let Some(gear) = gear else {
        return Vec::new();
    };
    gear.armor
        .iter()
        .filter(|entry| {
            entry.weapon_types.is_empty()
                || weapon.is_some_and(|weapon| entry.weapon_types.contains(&weapon))
        })
        .filter(|entry| entry.kind == ArmorStat::EQUIPPED_STATS)
        .filter_map(|entry| {
            let value = usize::try_from(entry.stat)
                .ok()
                .map(|stat| sheet.value(stat))?;
            let value = match entry.mode {
                0 => value,
                1 => value.max(0.0).sqrt(),
                _ => 0.0,
            } * entry.factor;
            (value > 0.0).then(|| Modifier {
                stat: ARMOR,
                op: op::ADD,
                amount: value,
                label: ARMOR_LABEL.to_owned(),
                flags: Modifier::DEFAULT_FLAGS,
                depth_factor: 0.0,
                depth_mode: 0,
                added: 0.0,
            })
        })
        .collect()
}

/// The modifiers of mastery `level` of a track (FACT, `FUN_1406f68e0`, `FUN_1406f6200`): its
/// power rank ([`MasteryTable::power_rank`]) as one power rank modifier, none at 0, then the stat
/// records of its levels ([`MasteryTable::stats`]) summed as the adder merges them ([`merged`]),
/// all labelled `label`, [`MASTERY_LABEL`] or [`GEODE_MASTERY_LABEL`] (INFERRED for the records,
/// as the class's take [`CLASS_LABEL`]).
#[must_use]
pub fn mastery_modifiers(
    level: u32,
    table: &MasteryTable,
    ranks: &PowerRankTable,
    label: &str,
) -> Vec<Modifier> {
    let power_rank = table.power_rank(level, ranks);
    let power_rank = (power_rank > 0).then(|| power_rank_modifier(power_rank, label));
    let stats = table.stats(level).map(|record| Modifier {
        label: label.to_owned(),
        ..record.clone()
    });
    merged(power_rank.into_iter().chain(stats).collect())
}

impl Registry {
    /// The modifiers of `track`'s `level` ([`mastery_modifiers`]) from the world's content.
    pub(crate) fn mastery_source(&self, track: Track, level: u32) -> Vec<Modifier> {
        let content = self.content();
        let table = track.table(content);
        mastery_modifiers(level, table, &content.power_ranks, track.label())
    }

    /// Sets `session`'s player's TRV mastery `level` in its stats ([`Registry::set_track`]).
    ///
    /// # Errors
    ///
    /// [`crate::WorldError::UnknownSession`] for a player in no world.
    pub fn set_mastery(
        &mut self,
        session: SessionId,
        level: u32,
    ) -> Result<Vec<Outgoing>, crate::WorldError> {
        self.set_track(session, Track::Trv, level)
    }

    /// Sets `session`'s player's `track` mastery `level` in its stats (an admin's change, a grant
    /// of play; [`mastery_modifiers`]): every player of its world is told the change
    /// ([`WorldEvent::StatsChanged`]) and the player its power rank when it changed
    /// ([`WorldEvent::PowerRankChanged`]), as a restat tells them.
    ///
    /// # Errors
    ///
    /// [`crate::WorldError::UnknownSession`] for a player in no world.
    pub fn set_track(
        &mut self,
        session: SessionId,
        track: Track,
        level: u32,
    ) -> Result<Vec<Outgoing>, crate::WorldError> {
        let modifiers = self.mastery_source(track, level);
        let (_, instance) = self.located(session)?;
        let sessions: Vec<SessionId> = instance.sessions().collect();
        let player = self
            .player_mut(session)
            .ok_or(crate::WorldError::UnknownSession(session))?;
        let entity = player.entity;
        let before = player.stats.power_rank();
        let mut change = StatChange {
            size: player.stats.modifiers().len(),
            ..StatChange::default()
        };
        change.merge(player.stats.set(track.source(), modifiers));
        let after = player.stats.power_rank();
        if change.is_empty() {
            return Ok(Vec::new());
        }
        let power_rank = (after != before).then_some(after);
        let mut events = stats_events(sessions, session, entity, change, power_rank);
        events.extend(self.follow_subclass(session, Instant::now()));
        Ok(events)
    }

    /// The power rank of `session`'s player's class `class`: its sheet with `class`'s own sources
    /// in place of the active class's (its level, its gear in its six class inventory slots, none
    /// unbound but the active class's, and its gems) and no subclass, every account-wide source
    /// kept. INFERRED to be the exe's per-class power rank, which the subclass passives' tier gates
    /// read (`FUN_140814910`: the class's own parts and the account-wide share). `None` when it is
    /// in no world.
    #[must_use]
    pub fn class_power_rank(&self, session: SessionId, class: ClassId) -> Option<i64> {
        let player = self.player(session)?;
        let none = BTreeSet::new();
        let unbound = if class == player.class {
            &player.unbound
        } else {
            &none
        };
        let mut sheet = player.stats.clone();
        let mut sources = vec![
            (
                Source::Class,
                self.class_source(class, &player.progress, false),
            ),
            (Source::Subclass, Vec::new()),
            (Source::Gems, self.gem_source(class, &player.inventory)),
        ];
        sources.extend(self.equipment_sources(class, &player.inventory, unbound));
        for (source, modifiers) in sources {
            sheet.set(source, modifiers);
        }
        Some(sheet.power_rank())
    }

    /// The class progression's modifiers of `class` at the level `progress` gives it, in the PvP
    /// state `pvp` or not ([`class_modifiers`]).
    fn class_source(
        &self,
        class: ClassId,
        progress: &BTreeMap<ClassId, Progress>,
        pvp: bool,
    ) -> Vec<Modifier> {
        let level = progress.get(&class).copied().unwrap_or_default().level;
        class_modifiers(self.class_gear(class), level, pvp)
    }

    /// The modifiers of the subclass of `class` among `subclasses`, at that class's level in
    /// `progress` ([`subclass_modifiers`]); none without one, and none in the PvP state `pvp`
    /// ([`Registry::pvp_state`]), as the authority skips them there (FACT `FUN_140645dc0`).
    fn subclass_source(
        &self,
        class: ClassId,
        subclasses: &BTreeMap<ClassId, ClassId>,
        progress: &BTreeMap<ClassId, Progress>,
        pvp: bool,
    ) -> Vec<Modifier> {
        let Some(&subclass) = subclasses.get(&class).filter(|_| !pvp) else {
            return Vec::new();
        };
        let level = progress.get(&subclass).copied().unwrap_or_default().level;
        (self.class_gear(subclass)).map_or_else(Vec::new, |gear| subclass_modifiers(gear, level))
    }

    /// Whether a player who enters `world` is in the PvP state, the byte +0x190 of its 0x248 the
    /// subclass's rows test (FACT `FUN_140645dc0`): the exe sets it at a world's entry from the
    /// world's combat mode and clears it at the leave (FACT `FUN_14072f840` → `FUN_14072f0f0`,
    /// `FUN_14092d550`: the world's +0x610, the test that also gives a world's stats the PvP
    /// context bit, `FUN_1408f5f70`). In trvd: a world whose PvP switch is on, and a coin game's
    /// (INFERRED: its PvP teams and the minigame stat rescaler, OBSERVED aw). A switch turned in a
    /// world counts from its players' next restat (ours). Off for a world not loaded.
    #[must_use]
    pub fn pvp_state(&self, world: WorldId) -> bool {
        self.instance(world).is_some_and(|instance| {
            let world = instance.world();
            world.pvp || world.kind == WorldKind::Minigame
        })
    }

    /// The world bits of a player's context in `world` ([`world_bits`] of its world type):
    /// [`DELVE_CONTEXT`] in a Delve world, [`WORLD_CONTEXT`] elsewhere and for a world not loaded.
    #[must_use]
    pub fn world_context(&self, world: WorldId) -> i64 {
        self.instance(world).map_or(WORLD_CONTEXT, |instance| {
            world_bits(crate::converters::world_type(instance.world().kind))
        })
    }

    /// Sets the Delve depth `depth` of every player's sheet in `world`, a Delve world's
    /// ([`StatSheet::set_depth`]), each one's most health following stat 2; nothing elsewhere.
    /// Its caller tells the world's 0x3ac f7 in the same tick, no later than any modifier whose
    /// f7 is 1, as the client scales by the f7 it holds (FACT, `FUN_1408f27f0`), and calls it
    /// again after a join, whose sheet starts with none.
    pub fn set_delve_depth(&mut self, world: WorldId, depth: i64) {
        if let Some(instance) = self.instance_mut(world) {
            crate::delves::plan::set_depth(instance, depth);
        }
    }

    /// The gear table of `class`.
    fn class_gear(&self, class: ClassId) -> Option<&ClassGear> {
        let content = self.content();
        content
            .classes
            .get(class)
            .and_then(|entry| content.class_gear.get(&entry.key))
    }

    /// The modifiers of each slot of `class`'s gear in `inventory`, empty for an empty slot, an
    /// unbound one or an item the catalog lacks.
    fn equipment_sources(
        &self,
        class: ClassId,
        inventory: &Inventory,
        unbound: &BTreeSet<i64>,
    ) -> Vec<(Source, Vec<Modifier>)> {
        let content = self.content();
        let block = self.class_block(class);
        let container = inventory.container(ContainerKind::Class);
        GEAR_TYPES
            .into_iter()
            .map(|slot_type| {
                let modifiers = class_slot(block, slot_type)
                    .filter(|_| !unbound.contains(&slot_type))
                    .and_then(|at| container?.get(at))
                    .and_then(|slot| {
                        let def = content.items.get(&slot.item.prefab)?;
                        let label = slot_type::name(slot_type)?;
                        Some(item_modifiers(
                            def,
                            &slot.item.data,
                            &content.power_ranks,
                            label,
                        ))
                    })
                    .unwrap_or_default();
                (Source::Equipment(slot_type), modifiers)
            })
            .collect()
    }

    /// The gems' modifiers of `class` in `inventory` ([`gem_source`]).
    fn gem_source(&self, class: ClassId, inventory: &Inventory) -> Vec<Modifier> {
        gem_source(self.content(), self.class_block(class), inventory)
    }

    /// The item type of what `session`'s player binds at slot type `slot` in its class.
    #[must_use]
    pub fn bound_item_type(&self, session: SessionId, slot: i64) -> Option<i64> {
        let player = self.player(session)?;
        self.bound_type(player.class, &player.inventory, &player.unbound, slot)
    }

    /// The entity of what `session`'s player binds at slot type `slot` in its class.
    #[must_use]
    pub fn bound_item_id(&self, session: SessionId, slot: i64) -> Option<EntityId> {
        let player = self.player(session)?;
        let held = self.bound_piece(player.class, &player.inventory, &player.unbound, slot)?;
        Some(held.id)
    }

    /// The item type of `class`'s piece bound at slot type `slot` in `inventory`.
    fn bound_type(
        &self,
        class: ClassId,
        inventory: &Inventory,
        unbound: &BTreeSet<i64>,
        slot: i64,
    ) -> Option<i64> {
        let held = self.bound_piece(class, inventory, unbound, slot)?;
        self.content()
            .items
            .get(&held.prefab)
            .map(|def| def.item_type)
    }

    /// The equipment `session`'s player's active class has bound in its gear slots whose effect
    /// list its wearer wears ([`libretrv_content::tables::AbilityUses::gear`]; FACT
    /// `FUN_1406cf620`), each by its id and prefab: items it wears ([`Registry::wear`]); none for a
    /// player in no world.
    #[must_use]
    pub fn gear_worn(&self, session: SessionId) -> Vec<(u64, String)> {
        let Some(player) = self.player(session) else {
            return Vec::new();
        };
        let abilities = &self.content().abilities;
        let (class, inventory, unbound) = (player.class, &player.inventory, &player.unbound);
        (GEAR_TYPES.into_iter())
            .filter_map(|slot| self.bound_piece(class, inventory, unbound, slot))
            .filter(|item| abilities.gear(&item.prefab))
            .map(|item| (item.id.0, item.prefab.clone()))
            .collect()
    }

    /// `class`'s piece bound at slot type `slot` in `inventory`.
    fn bound_piece<'a>(
        &self,
        class: ClassId,
        inventory: &'a Inventory,
        unbound: &BTreeSet<i64>,
        slot: i64,
    ) -> Option<&'a Item> {
        if unbound.contains(&slot) {
            return None;
        }
        let at = class_slot(self.class_block(class), slot)?;
        let held = inventory.container(ContainerKind::Class)?.get(at)?;
        Some(&held.item)
    }

    /// The stats of a player joining with `base` and `bonuses` as its class `class` with the
    /// subclasses `subclasses`, at the levels of `progress`, holding `inventory`, its class's gear
    /// bound but for the slot types of `unbound`, in `world`, whose PvP state and world bits its
    /// context takes ([`Registry::pvp_state`], [`Registry::world_context`]). Its active class
    /// counts as owned: a join takes an owned class or the starter, and without a starter class
    /// every class is available ([`crate::RegistryOptions::starter_class`]).
    pub(crate) fn joining_stats(
        &self,
        base: &[f32; STAT_COUNT],
        (bonuses, chosen): (Vec<Modifier>, Vec<Modifier>),
        (class, subclasses, world): (ClassId, &BTreeMap<ClassId, ClassId>, WorldId),
        progress: &BTreeMap<ClassId, Progress>,
        (inventory, unbound): (&Inventory, &BTreeSet<i64>),
    ) -> StatSheet {
        let pvp = self.pvp_state(world);
        let mut sheet = StatSheet::new(*base);
        sheet.set(Source::Bonuses, bonuses);
        sheet.set(Source::Chosen, chosen);
        sheet.set(Source::Class, self.class_source(class, progress, pvp));
        let subclass = self.subclass_source(class, subclasses, progress, pvp);
        sheet.set(Source::Subclass, subclass);
        for (source, modifiers) in self.equipment_sources(class, inventory, unbound) {
            sheet.set(source, modifiers);
        }
        if !pvp {
            sheet.set(Source::Gems, self.gem_source(class, inventory));
        }
        let bits = self.world_context(world);
        sheet.set_context(pvp_context(in_world(context(true), bits), pvp));
        let armor = armor_modifiers(
            self.class_gear(class),
            &sheet,
            self.bound_type(class, inventory, unbound, slot_type::WEAPON),
        );
        sheet.set(Source::Armor, armor);
        sheet
    }

    /// Recomputes `what` of `session`'s player's stats, then its gems and armor: what changed,
    /// its power rank when that changed, and the gems patched for their Gem Gain. Its maximum
    /// health follows stat 2; its health stays, within the new maximum. Nothing for a player in
    /// no world.
    pub(crate) fn restat_change(
        &mut self,
        session: SessionId,
        what: Restat,
    ) -> (StatChange, Option<i64>, InventoryUpdate) {
        self.restat_change_with(session, what, Vec::new())
    }

    /// [`Registry::restat_change`] with `given`'s sources set first, the host's; the gems
    /// follow every restat ([`rebuild_gems`]: a collection earned changes their Gem Gain), and
    /// the gems patched come last.
    fn restat_change_with(
        &mut self,
        session: SessionId,
        what: Restat,
        given: Vec<(Source, Vec<Modifier>)>,
    ) -> (StatChange, Option<i64>, InventoryUpdate) {
        let Some(player) = self.player(session) else {
            return (StatChange::default(), None, InventoryUpdate::default());
        };
        let mut sources = given;
        let pvp = self
            .world_of(session)
            .is_some_and(|world| self.pvp_state(world));
        if what.class {
            sources.push((
                Source::Class,
                self.class_source(player.class, &player.progress, pvp),
            ));
            let subclass =
                self.subclass_source(player.class, &player.subclasses, &player.progress, pvp);
            sources.push((Source::Subclass, subclass));
        }
        if what.equipment {
            sources.extend(self.equipment_sources(
                player.class,
                &player.inventory,
                &player.unbound,
            ));
        }
        let block = self.class_block(player.class);
        let content = Arc::clone(self.content());
        let gear = self.class_gear(player.class).cloned();
        let weapon = self.bound_type(
            player.class,
            &player.inventory,
            &player.unbound,
            slot_type::WEAPON,
        );
        let nothing = || (StatChange::default(), None, InventoryUpdate::default());
        let Ok(instance) = self.located_mut(session) else {
            return nothing();
        };
        let Some(player) = instance.player_mut(session) else {
            return nothing();
        };
        let before = player.stats.power_rank();
        let mut change = StatChange {
            size: player.stats.modifiers().len(),
            ..StatChange::default()
        };
        if what.class {
            let context = owned_context(player.stats.context(), !player.trial);
            change.merge(player.stats.set_context(pvp_context(context, pvp)));
        }
        for (source, modifiers) in sources {
            change.merge(player.stats.set(source, modifiers));
        }
        let (gems, gains) = rebuild_gems(&content, block, &mut player.inventory, &mut player.stats);
        change.merge(gems);
        let armor = armor_modifiers(gear.as_ref(), &player.stats, weapon);
        change.merge(player.stats.set(Source::Armor, armor));
        let after = player.stats.power_rank();
        instance.sim.follow_max_health(session);
        (change, (after != before).then_some(after), gains)
    }

    /// Rescales `session`'s player's stats by `SetStatRescaler` mode `mode`, 0 for none
    /// ([`StatSheet::rescale`]; a mode the install lacks is none): its most health follows, a
    /// rise raising its health by as much. Its sheet lives as long as its world, so leaving drops
    /// it.
    pub fn set_stat_rescaler(&mut self, session: SessionId, mode: i64) {
        let ranges = self.content().stat_ranges.mode(mode).cloned().map(Arc::new);
        let Ok(instance) = self.located_mut(session) else {
            return;
        };
        let Some(player) = instance.player_mut(session) else {
            return;
        };
        player.stats.rescale(ranges);
        instance.sim.grow_max_health(session);
    }

    /// Recomputes `what` of `session`'s player's stats ([`Registry::restat_change`]): every player
    /// of its world is told the change ([`WorldEvent::StatsChanged`]), and the player its new
    /// power rank when it changed ([`WorldEvent::PowerRankChanged`]). Nothing for a player in no
    /// world or a change of nothing.
    pub(crate) fn restat(&mut self, session: SessionId, what: Restat) -> Vec<Outgoing> {
        self.restat_with(session, what, Vec::new())
    }

    /// Sets the host's source `granted` of `session`'s player's stats to `modifiers` (trvd: the
    /// collection bonuses of what its account owns, the collectables it chose), then its armor: as
    /// a restat, every player of its world is told the change ([`WorldEvent::StatsChanged`]) and
    /// the player its power rank when it changed ([`WorldEvent::PowerRankChanged`]).
    ///
    /// # Errors
    ///
    /// [`crate::WorldError::UnknownSession`] for a player in no world.
    pub fn set_granted(
        &mut self,
        session: SessionId,
        granted: Granted,
        modifiers: Vec<Modifier>,
    ) -> Result<Vec<Outgoing>, crate::WorldError> {
        self.set_granted_all(session, vec![(granted, modifiers)])
    }

    /// `session`'s player's [`Source::Progression`] as its worn progression upgrades give it, told
    /// as a restat when it changed.
    pub(crate) fn wear_progression_stats(&mut self, session: SessionId) -> Vec<Outgoing> {
        let Some(player) = self.player(session) else {
            return Vec::new();
        };
        let worn = player.worn.iter();
        let worn = worn.filter(|on| on.item == crate::abilities::PROGRESSION_WORN);
        let paths = worn.map(|on| on.path.as_str());
        let modifiers = crate::progression::worn_stats(&self.content().progression, paths);
        if player.stats.holds(Source::Progression, &modifiers) {
            return Vec::new();
        }
        let what = Restat {
            class: false,
            equipment: false,
        };
        self.restat_with(session, what, vec![(Source::Progression, modifiers)])
    }

    /// [`Registry::set_granted`] of each source of `given`, told as one restat.
    ///
    /// # Errors
    ///
    /// [`crate::WorldError::UnknownSession`] for a player in no world.
    pub fn set_granted_all(
        &mut self,
        session: SessionId,
        given: Vec<(Granted, Vec<Modifier>)>,
    ) -> Result<Vec<Outgoing>, crate::WorldError> {
        self.located(session)?;
        let given = given.into_iter();
        let given = given.map(|(granted, modifiers)| (granted.source(), modifiers));
        Ok(self.restat_with(
            session,
            Restat {
                class: false,
                equipment: false,
            },
            given.collect(),
        ))
    }

    /// [`Registry::restat`] with `given`'s sources set first, the host's.
    fn restat_with(
        &mut self,
        session: SessionId,
        what: Restat,
        given: Vec<(Source, Vec<Modifier>)>,
    ) -> Vec<Outgoing> {
        let Ok((_, instance)) = self.located(session) else {
            return Vec::new();
        };
        let sessions: Vec<SessionId> = instance.sessions().collect();
        let Some(entity) = instance.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        // An explorer's G.A.S. and N-Charge follow their maximums (crate::geode::explorer).
        let explorer = crate::geode::explorer::before_restat(instance, session);
        let (change, power_rank, gains) = self.restat_change_with(session, what, given);
        let others = sessions
            .iter()
            .copied()
            .filter(|&to| to != session)
            .collect();
        let mut events = crate::moves::inventory_events(session, entity, gains, others);
        let rescaled = match (explorer, self.located_mut(session)) {
            (Some(before), Ok(instance)) => {
                crate::geode::explorer::restated(instance, session, before, &change, Instant::now())
            }
            _ => Vec::new(),
        };
        if !change.is_empty() {
            events.extend(stats_events(sessions, session, entity, change, power_rank));
        }
        events.extend(rescaled);
        events.extend(self.follow_subclass(session, Instant::now()));
        events
    }

    /// [`Registry::restat`] of the class progression after each level up among `events`, the
    /// outcome of `session`'s player's strike ([`WorldEvent::ExperienceGained`]).
    pub(crate) fn restat_levels(
        &mut self,
        session: SessionId,
        events: &[Outgoing],
    ) -> Vec<Outgoing> {
        let Some(entity) = self.player(session).map(|player| player.entity) else {
            return Vec::new();
        };
        let levelled = events.iter().any(|out| {
            out.to == session
                && matches!(out.event, WorldEvent::ExperienceGained { player, levels, .. }
                    if player == entity && levels > 0)
        });
        if levelled {
            self.restat(
                session,
                Restat {
                    class: true,
                    equipment: false,
                },
            )
        } else {
            Vec::new()
        }
    }

    /// The power rank of `session`'s player as its client computes it from what it is sent, stat
    /// [`POWER_RANK`] of its sheet ([`StatSheet::power_rank`]); `None` when it is in no world.
    ///
    /// The contract for worlds' admission: read it when a player joins or transfers to a world
    /// whose tier asks for a power rank, and again on [`crate::WorldEvent::PowerRankChanged`],
    /// which follows every change: a class switch or a level up, a change of the active class's
    /// gear, a class granted, a TRV mastery level ([`Registry::set_mastery`]). It is
    /// the base's stat 25 ([`crate::PlayerSeed::with_base_power_rank`], 0 in trvd) and the sum
    /// of the power rank modifiers the sheet holds for what the player has (module docs), the
    /// mastery's among them ([`Source::Mastery`], from the mastery track).
    #[must_use]
    pub fn power_rank(&self, session: SessionId) -> Option<i64> {
        self.stats(session).map(StatSheet::power_rank)
    }

    /// The stats of `session`'s player; `None` when it is in no world.
    #[must_use]
    pub fn stats(&self, session: SessionId) -> Option<&StatSheet> {
        self.player(session).map(|player| &player.stats)
    }

    /// `session`'s player rides with its conveyance's movement `modifiers`
    /// ([`conveyance_modifiers`]), none on foot: its sheet holds them untold
    /// ([`StatSheet::ride`]); nothing for a player in no world.
    pub fn ride_stats(&mut self, session: SessionId, modifiers: Vec<Modifier>) {
        if let Some(player) = self.player_mut(session) {
            player.stats.ride(modifiers);
        }
    }
}

/// What the players `to` of `entity`'s world are told of its stats' `change`:
/// [`WorldEvent::StatsChanged`] each, then `owner` its `power_rank` when it changed
/// ([`rank_event`]).
pub(crate) fn stats_events(
    to: Vec<SessionId>,
    owner: SessionId,
    entity: EntityId,
    change: StatChange,
    power_rank: Option<i64>,
) -> Vec<Outgoing> {
    let event = WorldEvent::StatsChanged {
        player: entity,
        change,
    };
    let mut events: Vec<Outgoing> = Outgoing::each(to, &event).collect();
    events.extend(rank_event(owner, entity, power_rank));
    events
}

/// `owner`'s [`WorldEvent::PowerRankChanged`] of its player `entity`, when its `power_rank`
/// changed.
pub(crate) fn rank_event(
    owner: SessionId,
    entity: EntityId,
    power_rank: Option<i64>,
) -> Option<Outgoing> {
    let event = |power_rank| WorldEvent::PowerRankChanged {
        player: entity,
        power_rank,
    };
    power_rank.map(|power_rank| Outgoing::new(owner, event(power_rank)))
}

#[cfg(test)]
mod tests;
