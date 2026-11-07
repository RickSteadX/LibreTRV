//! The game data that is ours or seen on the wire, read from the repository's `data/` files:
//! mobs.yaml (who), biomes.yaml (where), tuning.yaml (how strong and how quick) and traps.yaml
//! (the trap blocks). Each value's source is the comment beside it there, not here.
//!
//! [`Data::builtin`] is the copy built into the binary, the one the server and the tests read;
//! [`Data::parse`] reads any other. Mob names are resolved to [`MobId`]s as the files are read,
//! and data whose names do not resolve or whose numbers are not above 0 is refused.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use trove_content::tables::item_rarity;

use crate::dungeon_runs::Prop;
use crate::gear::{STAT_NAMES, StatKind};
use crate::mobs::sheet::MOVEMENT_SPEED;
use crate::spawner::SPAWN_CLEAR;
use crate::stats::STAT_COUNT;
use crate::worlds::Biome;

/// A mob of the roster, by its place there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MobId(usize);

/// A mob of the roster, with mobs.yaml's defaults filled in.
#[allow(missing_docs)] // mobs.yaml's keys
#[derive(Debug, Clone, PartialEq)]
pub struct Mob {
    pub name: String,
    pub prefab: String,
    pub health: u32,
    pub ability: String,
    pub attack_state: String,
    pub shot: Option<Shot>,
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
#[allow(missing_docs)] // biomes.yaml's keys
#[derive(Debug, Clone, PartialEq)]
pub struct BiomeMobs {
    pub open_ground: Vec<MobId>,
    pub boss: MobId,
    pub dungeon_mob: MobId,
}

/// What a tier's mob is scaled by (tuning.yaml; [`crate::mobs::TierStats::of`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tiers {
    pub(crate) top_level: u8,
    pub(crate) physical: f64,
    pub(crate) spell: f64,
    pub(crate) swing_step: f64,
    pub(crate) normal: Scale,
    pub(crate) elite: Scale,
    pub(crate) boss: Scale,
}

/// A rank's factors on a tier's health and swing.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scale {
    pub(crate) health: f64,
    pub(crate) swing: f64,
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
    #[serde(rename = "wander_think_ms", deserialize_with = "millis")]
    pub wander_think: Duration,
    pub p_start: f32,
    pub p_turn: f32,
    pub p_continue: f32,
    pub walk_speed: f32,
    pub walk_slow: f32,
    pub wander_tether: f32,
    pub aggro_radius: f32,
    #[serde(rename = "give_up_ms", deserialize_with = "millis")]
    pub give_up: Duration,
    #[serde(rename = "return_held_ms", deserialize_with = "millis")]
    pub return_held: Duration,
    pub leash_radius: f32,
    pub close_in: f32,
    #[serde(rename = "attack_period_ms", deserialize_with = "millis")]
    pub attack_period: Duration,
    pub hit_reach: f32,
    pub hit_height: f32,
    #[serde(rename = "transform_period_ms", deserialize_with = "millis")]
    pub transform_period: Duration,
    #[serde(rename = "steer_period_ms", deserialize_with = "millis")]
    pub steer_period: Duration,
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
    #[must_use]
    pub fn chasing_at(mut self, blocks: f32) -> Self {
        self.speed = blocks * 10.0;
        self.walk_speed = blocks * self.walk_slow;
        self
    }

    /// This mind of MovementSpeed `speed`, chasing at [`Ai::chase_speed`] and walking at that
    /// times its walking slow.
    #[must_use]
    pub fn at_speed(mut self, speed: f32) -> Self {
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
    pub awake_cap: usize,
}

/// The dungeons' runs (tuning.yaml's `dungeons`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dungeons {
    pub wake_reach: i32,
    #[serde(rename = "sleep_after_ms", deserialize_with = "millis")]
    pub sleep_after: Duration,
    #[serde(rename = "check_ms", deserialize_with = "millis")]
    pub check: Duration,
    pub enemies: usize,
    pub elites: usize,
    pub portals: usize,
    #[serde(rename = "break_removal_ms", deserialize_with = "millis")]
    pub break_removal: Duration,
    pub portal_reach: f32,
    pub teleporters: usize,
}

/// Hits and health (tuning.yaml's `combat`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Combat {
    pub player_damage: f64,
    pub ability_factor: f64,
    #[serde(rename = "remove_after_death_ms", deserialize_with = "millis")]
    pub remove_after_death: Duration,
    pub mob_hit_share: f64,
    pub regen_share: f64,
    #[serde(rename = "regen_period_ms", deserialize_with = "millis")]
    pub regen_period: Duration,
    #[serde(rename = "respawn_delay_ms", deserialize_with = "millis")]
    pub respawn_delay: Duration,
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
    pub catch_up: f32,
    pub beside: [f32; 2],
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
    #[serde(rename = "lifetime_ms", deserialize_with = "millis")]
    pub lifetime: Duration,
    pub chest_reach: f32,
    #[serde(rename = "pickup_after_ms", deserialize_with = "millis")]
    pub pickup_after: Duration,
    pub pickup_toss_out: f32,
}

/// Experience (tuning.yaml's `xp`).
#[allow(missing_docs)] // tuning.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Xp {
    pub kill: u32,
    pub boss_kill_share: u32,
}

/// A player's scale and troved's player base stats (tuning.yaml's `player`,
/// [`Data::player_scale`], [`Data::player_base_stats`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Player {
    scale: f32,
    #[serde(deserialize_with = "unique")]
    base_stats: BTreeMap<u64, f32>,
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

/// An aimed row's shot (traps.yaml): for a cell of a value below `values_below`, its `prefab` once
/// a `period`, in its value's slot, (value & 3) × `step`, lobbed at `speed` under the prefab's
/// gravity for `life` seconds, when its path comes within `near` of where its target will be.
#[allow(missing_docs)] // traps.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aimed {
    pub prefab: String,
    pub values_below: u32,
    #[serde(rename = "period_ms", deserialize_with = "millis")]
    pub period: Duration,
    #[serde(rename = "step_ms", deserialize_with = "millis")]
    pub step: Duration,
    pub speed: f32,
    pub life: f32,
    pub near: f32,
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
    pub(crate) tiers: Tiers,
    #[serde(deserialize_with = "rarities")]
    chest_rarity: Vec<i64>,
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
    pub gear: Gear,
    pub wear: Wear,
    pub crafting: Crafting,
    pub cornerstones: Cornerstones,
    pub gardening: Gardening,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Props {
    chest: String,
    chest_per_hit: u8,
    completion: String,
    teleporter: String,
    shadow_chest: String,
    quest_chest: String,
    skulls: String,
    vault: String,
}

/// The data files, read and checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Data {
    mobs: Vec<Mob>,
    pub(crate) mob_health: u32,
    birth_stats: BTreeMap<u64, f32>,
    biomes: BTreeMap<Biome, BiomeMobs>,
    lots: BTreeMap<Biome, f64>,
    starting_lots: f64,
    props: Props,
    boss_moves: BossMoves,
    tuning: Tuning,
    traps: BTreeMap<u16, Trap>,
    trap_shared: TrapShared,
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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    health: u32,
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
    health: Option<u32>,
    ability: Option<String>,
    attack_state: Option<String>,
    shot: Option<Shot>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BiomesFile {
    starting_lots: f64,
    #[serde(deserialize_with = "unique")]
    biomes: BTreeMap<String, BiomeRow>,
    props: Props,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BiomeRow {
    open_ground: Vec<String>,
    boss: String,
    dungeon_mob: String,
    lots: f64,
}

const MOBS_YAML: &str = include_str!("../../../data/mobs.yaml");
const BIOMES_YAML: &str = include_str!("../../../data/biomes.yaml");
const TUNING_YAML: &str = include_str!("../../../data/tuning.yaml");
const TRAPS_YAML: &str = include_str!("../../../data/traps.yaml");

impl Data {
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

    /// The data of the four files' texts.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming the file: a text that does not parse, a name that resolves to
    /// nothing, or a number that is not above 0.
    pub fn parse(mobs: &str, biomes: &str, tuning: &str, traps: &str) -> Result<Self, DataError> {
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
                health: row.health.unwrap_or(defaults.health),
                ability: row.ability.unwrap_or_else(|| defaults.ability.clone()),
                attack_state: row
                    .attack_state
                    .unwrap_or_else(|| defaults.attack_state.clone()),
                shot: row.shot,
            })
            .collect();
        let find = |name: &String| {
            let found = roster.iter().position(|mob| mob.name == *name);
            found
                .map(MobId)
                .ok_or_else(|| DataError(format!("biomes.yaml: {name} is not a mob of mobs.yaml")))
        };
        let mut rows = biomes.biomes;
        let mut by_biome = BTreeMap::new();
        let mut lots = BTreeMap::new();
        for biome in Biome::ALL {
            let row = rows
                .remove(biome.name())
                .ok_or_else(|| DataError(format!("biomes.yaml: {} is missing", biome.name())))?;
            let mobs = BiomeMobs {
                open_ground: row.open_ground.iter().map(find).collect::<Result<_, _>>()?,
                boss: find(&row.boss)?,
                dungeon_mob: find(&row.dungeon_mob)?,
            };
            by_biome.insert(biome, mobs);
            lots.insert(biome, row.lots);
        }
        if let Some(name) = rows.keys().next() {
            return Err(DataError(format!("biomes.yaml: {name} is not a biome")));
        }
        let speed = defaults.birth_stats.get(&(MOVEMENT_SPEED as u64));
        tuning.ai.speed = *speed.ok_or_else(|| {
            DataError("mobs.yaml: defaults.birth_stats.8 (MovementSpeed) is missing".to_owned())
        })?;
        let data = Self {
            mobs: roster,
            mob_health: defaults.health,
            birth_stats: defaults.birth_stats,
            biomes: by_biome,
            lots,
            starting_lots: biomes.starting_lots,
            props: biomes.props,
            boss_moves: mobs.boss_moves,
            tuning,
            traps: traps.kinds,
            trap_shared: traps.shared,
        };
        data.check()?;
        Ok(data)
    }

    /// The first problem: a mob name `!spawn` could not take or that comes twice, a number not
    /// above 0, a birth stat the client lacks or that is the health, a player's base stat the
    /// client lacks, a walk speed that is not the chase speed times the walking slow, an aggro
    /// that reaches past the spawn's clear ground, no `!spawn` offset, no chest rarity, or a lots
    /// share out of 0 to 1.
    fn check(&self) -> Result<(), DataError> {
        let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
        for (index, mob) in self.mobs.iter().enumerate() {
            let name = &mob.name;
            let taken = self.mobs[..index].iter().any(|other| other.name == *name);
            if name.is_empty() || !name.bytes().all(fits) || taken {
                let what = format!("mobs.yaml: {name:?} is not a !spawn name of its own");
                return Err(DataError(what));
            }
            let health = f64::from(mob.health);
            above_zero("mobs.yaml", &format!("roster.{name}.health"), health)?;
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
        above_zero("mobs.yaml", "defaults.health", f64::from(self.mob_health))?;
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
        if tuning.ai.aggro_radius >= SPAWN_CLEAR {
            let what =
                format!("tuning.yaml: ai.aggro_radius is not below SPAWN_CLEAR ({SPAWN_CLEAR})");
            return Err(DataError(what));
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
        let empty = [
            ("admin_spawn.offsets", tuning.admin_spawn.offsets.is_empty()),
            ("chest_rarity", tuning.chest_rarity.is_empty()),
        ];
        if let Some((key, _)) = empty.iter().find(|(_, empty)| *empty) {
            return Err(DataError(format!("tuning.yaml: {key} is empty")));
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

    /// The share of `biome`'s map columns that are cornerstone lots.
    #[must_use]
    pub fn lots(&self, biome: Biome) -> f64 {
        self.lots[&biome]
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
            Prop::Chest(_) => &self.props.chest,
            Prop::Completion => &self.props.completion,
            Prop::Teleporter => &self.props.teleporter,
            Prop::ShadowChest => &self.props.shadow_chest,
            Prop::QuestChest => &self.props.quest_chest,
            Prop::Skulls => &self.props.skulls,
            Prop::Vault => &self.props.vault,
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

    /// The row of the trap cells of `kind` (traps.yaml); `None` for a kind that is no trap.
    #[must_use]
    pub fn trap(&self, kind: u16) -> Option<&Trap> {
        self.traps.get(&kind)
    }

    /// What every trap that shoots or drops shares (traps.yaml's `shared`).
    #[must_use]
    pub fn trap_shared(&self) -> &TrapShared {
        &self.trap_shared
    }

    /// troved's base stats of a player when no base-stats file is given: the client's constructor
    /// array ([`crate::stats::client_base_stats`]) with tuning.yaml's player base stats over it.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // below STAT_COUNT, checked at the load
    pub fn player_base_stats(&self) -> [f32; STAT_COUNT] {
        let mut base = crate::stats::client_base_stats();
        for (&stat, &value) in &self.tuning.player.base_stats {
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

    /// What one hit takes from a dungeon's chest.
    #[must_use]
    pub fn chest_per_hit(&self) -> u8 {
        self.props.chest_per_hit
    }

    /// The rarity of a dungeon chest's gear in a world of zone level `level`
    /// ([`item_rarity`]).
    #[must_use]
    pub fn chest_rarity(&self, level: u8) -> i64 {
        let rarity = &self.tuning.chest_rarity;
        rarity[usize::from(level).min(rarity.len() - 1)]
    }
}

/// The first number of a file's `value`, at `key`, that is not above 0, but for the places
/// (tuning.yaml's `admin_spawn.offsets` and `allies.beside`), which may be any, and the player's
/// base stats, which may be 0 as the client's constructor array's are.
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
            if ["admin_spawn.offsets", "allies.beside", "player.base_stats"].contains(&key.as_str())
            {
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

fn read<T: DeserializeOwned>(file: &str, text: &str) -> Result<T, DataError> {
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
fn unique<'de, D, K, V>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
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
    fn the_built_in_data_reads_and_a_broken_name_is_refused() {
        let data = Data::builtin();
        // Every prefab an `npc/` one but the Sawblade's, a creature filed among abilities (FACT).
        let filed = |mob: &Mob| mob.prefab.starts_with("npc/") || mob.name == "moon_disk";
        assert!(data.roster().all(|(_, mob)| filed(mob)));
        assert_eq!(data.find("Fae"), None, "names are exact");
        let broken = BIOMES_YAML.replacen("boss: boss_dino", "boss: boss_dinosaur", 1);
        assert_eq!(
            Data::parse(MOBS_YAML, &broken, TUNING_YAML, TRAPS_YAML),
            Err(DataError(
                "biomes.yaml: boss_dinosaur is not a mob of mobs.yaml".to_owned()
            ))
        );
        let twice = MOBS_YAML.replacen("    6: 5.0", "    8: 5.0", 1);
        let refused = Data::parse(&twice, BIOMES_YAML, TUNING_YAML, TRAPS_YAML).unwrap_err();
        assert!(refused.0.contains("8 comes twice"), "{refused}");
        let none = TUNING_YAML.replacen("awake_cap: 40", "awake_cap: 0", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, &none, TRAPS_YAML).unwrap_err();
        assert_eq!(refused.0, "tuning.yaml: spawner.awake_cap is not above 0");
        let typo = TRAPS_YAML.replacen("repeat_ms", "repeats_ms", 1);
        let refused = Data::parse(MOBS_YAML, BIOMES_YAML, TUNING_YAML, &typo).unwrap_err();
        assert!(refused.0.contains("repeats_ms"), "{refused}");
    }
}
