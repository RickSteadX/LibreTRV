//! The Shadow Tower: six floors, one Titan each, and a floor's plan of rooms (WIKI: three
//! dungeons, then the Titan's room, the Pinnacle). data/shadow_tower.yaml holds what no install
//! file holds ([`TowerData`]); floor_sets.binfab each floor's flux, levels and world tags by
//! difficulty ([`FloorSets`]). The rooms are kits: the dungeons a pool of them, each
//! Pinnacle and the lobby a folder of pieces read rooted at one
//! ([`libretrv_content::dungeon::load_rooted`]). A plan's draws are ours. The lobby's and the
//! Pinnacles' stations ([`Station`]) open portals ([`Portal`]) that the registry keeps while their
//! runs live.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use libretrv_content::dungeon::Kit;
use libretrv_content::tables::{FloorLevel, FloorSets, Recipe, RecipeBook};
use libretrv_store::{AccountId, TowerArrival, WorldId};
use serde::{Deserialize, Serialize};

use crate::data::{DataError, MobTiers};
use crate::dungeons::{Kits, Layout, PieceSource, Spot, assemble};
use crate::error::WorldError;
use crate::loot_tags::Roll;
use crate::objects::ObjectSpec;
use crate::pads::{Pads, Station};
use crate::worldgen::mix;
use crate::worlds::ZoneLevel;

/// The lobby's name in the store (ours).
pub const LOBBY_NAME: &str = "shadowtower_lobby";

/// How many seeds a plan assembles a room's kit with before it passes the kit over (ours).
pub const ROOM_DRAWS: u32 = 64;

/// The text of a station's opening refused short of the flux (FACT: "Not enough flux"; the client
/// never shows it, ours to send it).
pub const NO_FLUX: &str = "$ShadowTower_NoFlux";

/// The text of a station's opening refused for any other reason (FACT: "Can't enter the floor";
/// ours to send it).
pub const NO_FLOOR: &str = "$ShadowTower_NoFloor";

/// The difficulties' names, Normal, Hard, Ultra (FACT: "NORMAL", "HARD", "ULTRA").
pub const DIFFICULTIES: [&str; 3] = [
    "$ShadowTower_DifficultyNormal",
    "$ShadowTower_DifficultyHard",
    "$ShadowTower_DifficultyUltra",
];

/// A floor's difficulty, in floor_sets' order, which the data's lists follow (`as usize`).
#[allow(missing_docs)] // the client's names
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Difficulty {
    Normal,
    Hard,
    Ultra,
}

impl Difficulty {
    /// Normal, Hard and Ultra, in order.
    pub const ALL: [Self; 3] = [Self::Normal, Self::Hard, Self::Ultra];
}

/// A floor type: its first skulls' quest's name (0xC0 f21, [`crate::world_quests`]) and waves,
/// each prefab with its count.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloorType {
    pub quest: String,
    pub mobs: BTreeMap<String, u8>,
    pub mini_bosses: BTreeMap<String, u8>,
}

impl FloorType {
    /// Its two waves' prefabs ([`crate::skulls`]), its mobs' then its mini bosses', each as many
    /// times as its count.
    #[must_use]
    pub fn waves(&self) -> [Vec<String>; 2] {
        [&self.mobs, &self.mini_bosses].map(|mobs| {
            let mobs = mobs.iter();
            let mobs = mobs.flat_map(|(mob, &count)| std::iter::repeat_n(mob, count.into()));
            mobs.cloned().collect()
        })
    }
}

/// A run's room's kind ([`Pads::with_runs`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomKind {
    /// A dungeon of a floor type, by its index in [`TowerData::floor_types`].
    Dungeon(usize),
    /// A floor's Pinnacle, the floor from 1.
    Pinnacle(usize),
}

impl RoomKind {
    /// A dungeon's floor type of `tower`'s data; `None` for a Pinnacle.
    #[must_use]
    pub fn floor_type(self, tower: &TowerData) -> Option<&FloorType> {
        match self {
            Self::Dungeon(kind) => tower.floor_types.get(kind),
            Self::Pinnacle(_) => None,
        }
    }
}

/// A room's next portal: the closed prefab it stands as until the room's clear, and the open one.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Next {
    pub closed: String,
    pub open: String,
}

/// A kit folder without a `.dungeon` file and its root piece: a Titan's room, the lobby.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rooted {
    pub kit: String,
    pub root: String,
}

/// A Pinnacle's quest's own ([`crate::skulls`]): its text while its fight runs, and the size of
/// its region, a box over the arena, in blocks.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloorQuest {
    pub text: String,
    pub size: [i32; 3],
}

/// A floor: its floor set, its Titan, its Pinnacle's quest, and its vault's items and weekly souls
/// by difficulty (its Titan's phases are its prefab's 0x270).
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Floor {
    pub set: String,
    pub titan: String,
    /// Its Titan's 0x56 f6 in place of its prefab's, told in its birth's frame; `None` keeps the
    /// prefab's, untold ([`crate::mobs::MobSeed::searching`]).
    #[serde(default)]
    pub search: Option<f32>,
    pub quest: FloorQuest,
    /// The list its clear's `OnFloorSetCompleted` carries.
    pub clear_list: Vec<i64>,
    pub pinnacle: Rooted,
    /// The zone name its Pinnacle shows (FACT, the zone keys).
    #[serde(default = "pinnacle_zone")]
    pub zone: String,
    /// The lighting its Pinnacle's zone shows (OBSERVED, the 103-463 capture's six Pinnacles).
    #[serde(default = "pinnacle_lighting")]
    pub lighting: String,
    pub loot: [String; 3],
    pub souls: BTreeMap<String, [u32; 3]>,
}

/// A Pinnacle's zone name unless its floor names another (FACT, the language's "Shadow Pinnacle").
pub const PINNACLE_ZONE: &str = "$Objective_ShadowPinnacle";

fn pinnacle_zone() -> String {
    PINNACLE_ZONE.to_owned()
}

/// A Pinnacle's zone lighting unless its floor names another (OBSERVED: 5 of the 6 Pinnacles of
/// the 103-463 capture; the Altar of the Moon's `lunar`).
pub const PINNACLE_LIGHTING: &str = "prefabs/zonelighting/undead";

fn pinnacle_lighting() -> String {
    PINNACLE_LIGHTING.to_owned()
}

/// A run's Pinnacle as its world's definition shows it ([`crate::pads::Pads::pinnacle_zone`]):
/// its pad, and its floor's zone name and lighting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnacleZone {
    /// The pad of its room, the run's last.
    pub pad: usize,
    /// Its zone's name ([`Floor::zone`]).
    pub name: String,
    /// Its zone's lighting ([`Floor::lighting`]).
    pub lighting: String,
}

/// The Titans' and their summons' numbers by prefab, which take the place of the tiers' for them
/// ([`TitanStats::at`]).
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TitanStats {
    /// Every row's stats, by index.
    pub shared: BTreeMap<usize, f32>,
    pub rows: BTreeMap<String, TitanRow>,
}

/// A prefab's numbers at the level they were seen at.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TitanRow {
    pub level: u8,
    /// MaxHealth.
    pub health: f64,
    /// OutgoingDamageMod, stat 12.
    pub outgoing: f32,
    /// Stability, stat 6.
    pub stability: f32,
    /// Its other stats, by index.
    #[serde(default)]
    pub more: BTreeMap<usize, f32>,
}

/// A mob's numbers at its level ([`TitanStats::at`]): its MaxHealth, and its stats by index.
#[derive(Debug, Clone, PartialEq)]
pub struct MobNumbers {
    /// Its MaxHealth, its health at birth.
    pub health: f64,
    /// Its stats by index, which its sheet holds and its birth tells.
    pub stats: BTreeMap<usize, f32>,
}

impl TitanStats {
    /// The numbers of a mob of `prefab` at `level`: its row's, its health and stat 12 grown from
    /// its row's level to `level` as an ordinary mob's grow in `tiers` (mob_tiers.yaml: health
    /// times health(`level`) over health(row level), stat 12 times outgoing(`level`) over
    /// outgoing(row level); ours, INFERRED).
    /// At its row's level both ratios are 1, so the OBSERVED row holds exactly. `None` for a
    /// prefab without a row.
    #[must_use]
    pub fn at(&self, tiers: &MobTiers, prefab: &str, level: u8) -> Option<MobNumbers> {
        let row = self.rows.get(prefab)?;
        let tier = |level: u8| tiers.level(ZoneLevel::clamped(level.into()));
        let (to, from) = (tier(level), tier(row.level));
        let health = to.health / from.health;
        let outgoing = f64::from(to.outgoing) / f64::from(from.outgoing);
        let mut stats = self.shared.clone();
        stats.extend(&row.more);
        stats.insert(crate::combat::STABILITY, row.stability);
        let outgoing = (f64::from(row.outgoing) * outgoing) as f32;
        stats.insert(crate::combat::OUTGOING_DAMAGE, outgoing);
        Some(MobNumbers {
            health: (row.health * health).round(),
            stats,
        })
    }
}

/// The vault's reach and answer ([`crate::locks`]).
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vault {
    pub reach: f32,
    pub answer_ms: u64,
}

/// How a run's elites drop its key's fragments: at `chance` percent, `counts` of each
/// ingredient of the recipe that makes the run's key ([`TowerData::with_recipes`]).
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fragments {
    pub chance: f32,
    pub counts: [u32; 2],
}

/// The key molds, and the category under which they list the keys' recipes
/// ([`TowerData::key_recipes`]) beside their own.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Molds {
    pub prefabs: Vec<String>,
    pub category: String,
}

/// How a Titan's ability plays its states' keys where the official server differs from trvd's
/// rule (`crate::mobs`'s `played`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRule {
    /// The keys that never fire.
    #[serde(default)]
    pub skip: Vec<String>,
    /// Whether its keys at 0 s fire though a draw began its use.
    #[serde(default)]
    pub fire_at_0: bool,
}

impl KeyRule {
    /// Whether `key` is one it never fires.
    #[must_use]
    pub fn skips(&self, key: &str) -> bool {
        self.skip.iter().any(|skip| skip.eq_ignore_ascii_case(key))
    }
}

/// data/shadow_tower.yaml, read and checked.
#[allow(missing_docs)] // shadow_tower.yaml's keys
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TowerData {
    pub rooms: usize,
    /// Seconds a run's world stays after its last player leaves.
    pub linger: u64,
    /// Most players in a run.
    pub party: usize,
    /// What opening a run costs, floor_sets' count of it.
    pub flux: String,
    /// How far around its Cursed Skulls a wave's mobs stand ([`crate::skulls`]).
    pub wave_reach: i32,
    /// Where a Cursed Skulls quest leaves its rewards, its chest among them, from its totem's cell
    /// ([`crate::skulls`]).
    pub rewards: [f32; 3],
    /// Seconds after a Pinnacle's last death that its wipe comes ([`crate::skulls`]).
    pub wipe_after: f32,
    /// By difficulty, the percents a member's damage gains when their class is alone in the run,
    /// then when it is one of two, and on ([`Pads::class_bonus`]).
    pub class_bonus: [Vec<u8>; 3],
    pub lobby: Rooted,
    /// The open prefabs of the lobby's stations, by difficulty.
    pub portals: [String; 3],
    pub next: Next,
    /// The prefabs of the objects a room's kit places that its world leaves out.
    pub left_out: Vec<String>,
    /// How far above a room's root plug its developers' spawn point lies
    /// ([`crate::pads::RoomRun::arrival`]).
    pub spawn_height: i32,
    pub kits: Vec<String>,
    pub floor_types: Vec<FloorType>,
    pub dream_monster: String,
    pub vault: Vault,
    /// How many of a member's openings of a floor's vault at a difficulty pay its souls in a tower
    /// week ([`crate::locks::Souls`]); 1 without the key, the official count.
    #[serde(default = "official_souls_per_week")]
    pub souls_per_week: u32,
    /// By difficulty, the key its vault takes beside its prefab's, and its sign's two keys.
    pub keys: [String; 3],
    pub signs: [[String; 2]; 3],
    /// How a run's elites drop its key's fragments ([`TowerData::drops`]).
    pub fragments: Fragments,
    pub molds: Molds,
    pub floors: Vec<Floor>,
    /// The Titans' and their summons' health and stats ([`TitanStats::at`]).
    pub titan_stats: TitanStats,
    /// How many seconds after a Titan's death its live summons leave with what they cast
    /// (`Sim::summons_leave`).
    pub summons_leave_after: f64,
    /// The Titans that crowd, with their zone spawns' mobs, where their 0x56 f16 says so
    /// ([`crate::mobs::crowding`]).
    pub crowding: Vec<String>,
    /// By ability prefab, the Titans' abilities whose keys play by their own rule ([`KeyRule`]).
    #[serde(default)]
    pub ability_keys: BTreeMap<String, KeyRule>,
    /// By creature prefab, the factor on its chase speed in blocks a second its walk plays at
    /// (`crate::mobs`'s `played`); any other's walk plays at speed 1.
    #[serde(default)]
    pub walk_rates: BTreeMap<String, f32>,
    /// Kits' arrivals, which win over the rule ([`crate::pads::RoomRun::arrival`]).
    pub arrivals: Vec<TowerArrival>,
    /// Whether a `!titan` birth's spot takes a stationary target ([`crate::MobSeed::marked`]).
    #[serde(default)]
    pub titan_marker: bool,
    /// What each player in a room gets at the death of a mob of a wave of its mini bosses or its
    /// Dream Monster ([`crate::skulls`]), rolled at the run's difficulty: the install's fragments
    /// ([`TowerData::with_recipes`]), none before.
    #[serde(skip)]
    pub drops: Vec<Roll>,
}

const TOWER_YAML: &str = include_str!("../../../data/shadow_tower.yaml");

/// A floor's souls once a week (WIKI, the Titans' pages: "for the first time each week").
fn official_souls_per_week() -> u32 {
    1
}

impl TowerData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the tower's test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<TowerData> =
            LazyLock::new(|| TowerData::parse(TOWER_YAML).expect("built-in tower data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`]: a text that does not parse, a `linger` of 0, a `wipe_after` that is no
    /// time, no floor type or one without mobs, a `titan_stats` stat past the sheet, or a
    /// `summons_leave_after` below 0.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let refused = |what: &str| DataError(format!("shadow_tower.yaml: {what}"));
        let data: Self =
            serde_norway::from_str(text).map_err(|error| refused(&error.to_string()))?;
        if data.linger == 0 {
            // The run watch would end a run before its opener got there.
            return Err(refused("linger is 0"));
        }
        if Duration::try_from_secs_f32(data.wipe_after).is_err() {
            return Err(refused("wipe_after is no time"));
        }
        let types = &data.floor_types;
        if types.is_empty() || types.iter().any(|kind| kind.mobs.is_empty()) {
            return Err(refused("a floor type has no mobs, or there is none"));
        }
        let numbers = &data.titan_stats;
        let rows = numbers.rows.values();
        let mut indices = rows
            .flat_map(|row| row.more.keys())
            .chain(numbers.shared.keys());
        if indices.any(|&stat| stat >= crate::stats::STAT_COUNT) {
            return Err(refused("a titan_stats stat is past the sheet"));
        }
        if Duration::try_from_secs_f64(data.summons_leave_after).is_err() {
            return Err(refused("summons_leave_after is not 0 or more"));
        }
        Ok(data)
    }

    /// Whether `prefab` is a floor's Titan.
    #[must_use]
    pub(crate) fn is_titan(&self, prefab: &str) -> bool {
        self.floors.iter().any(|floor| floor.titan == prefab)
    }

    /// Whether the tower places the kit `name` itself: one of its `kits`, a floor's Pinnacle or the
    /// lobby, by exact name as [`Tower::new`]'s pool takes them.
    #[must_use]
    pub fn places(&self, name: &str) -> bool {
        let pinnacles = self.floors.iter().map(|floor| &floor.pinnacle.kit);
        let mut kits = self.kits.iter().chain(pinnacles);
        kits.any(|kit| kit == name) || self.lobby.kit == name
    }

    /// How long after a Titan's death its live summons leave ([`TowerData::summons_leave_after`]).
    #[must_use]
    pub fn summons_leave(&self) -> Duration {
        Duration::try_from_secs_f64(self.summons_leave_after).unwrap_or_default()
    }

    /// By difficulty, the recipe of `recipes` that makes its key ([`TowerData::keys`]), the first
    /// by id whose results hold it (FACT: `recipe_item_shadowkey`, `_hard` and `_ultra`); `None`
    /// where none does.
    #[must_use]
    pub fn key_recipes<'a>(&self, recipes: &'a RecipeBook) -> [Option<&'a Recipe>; 3] {
        let makes = |key: &String| {
            recipes
                .iter()
                .find(|recipe| crate::crafting::makes(recipe, key))
        };
        self.keys.each_ref().map(makes)
    }

    /// This data with its [`TowerData::drops`]: at each difficulty, `fragments`' counts of each
    /// ingredient of its key's recipe of `recipes` ([`TowerData::key_recipes`]), at its chance.
    #[must_use]
    pub fn with_recipes(mut self, recipes: &RecipeBook) -> Self {
        let Fragments { chance, counts } = self.fragments;
        let made = self.key_recipes(recipes).into_iter().enumerate();
        let drops = made.filter_map(|(difficulty, recipe)| {
            let items = recipe?.inputs.iter();
            let items = items.map(|input| (input.prefab.clone(), counts));
            Some(Roll {
                difficulty: Some(difficulty),
                zones: None,
                biomes: Vec::new(),
                table: None,
                chance,
                gear: Vec::new(),
                items: items.collect(),
                step: 1,
                gem_box: None,
                found: None,
                days: Vec::new(),
                daily: None,
            })
        });
        self.drops = drops.collect();
        self
    }

    /// Every prefab it names: the mobs, the Titans, the vaults' items and keys, the souls, the
    /// numbers' mobs, the flux, the portals, the molds, those left out, the abilities whose keys
    /// play by their own rule and the walkers of their own rate.
    pub fn prefabs(&self) -> impl Iterator<Item = &str> {
        let mobs = self
            .floor_types
            .iter()
            .flat_map(|kind| kind.mobs.keys().chain(kind.mini_bosses.keys()));
        let floors = self.floors.iter().flat_map(|floor| {
            std::iter::once(&floor.titan)
                .chain(&floor.loot)
                .chain(floor.souls.keys())
        });
        mobs.chain(floors)
            .chain(self.titan_stats.rows.keys())
            .chain([&self.dream_monster, &self.flux])
            .chain(&self.keys)
            .chain(&self.portals)
            .chain([&self.next.closed, &self.next.open])
            .chain(&self.molds.prefabs)
            .chain(&self.left_out)
            .chain(&self.crowding)
            .chain(self.ability_keys.keys())
            .chain(self.walk_rates.keys())
            .map(String::as_str)
    }
}

/// The tower: its data, each floor's row of floor_sets and Pinnacle, the pool's kits, where
/// their pieces' cells come from, and the lobby on its pad with the objects it places.
#[derive(Clone)]
pub struct Tower {
    data: TowerData,
    levels: Vec<Vec<FloorLevel>>,
    pinnacles: Vec<Arc<Kit>>,
    pool: Vec<Arc<Kit>>,
    source: Arc<dyn PieceSource>,
    lobby: Arc<Pads>,
    lobby_objects: Vec<ObjectSpec>,
}

impl Tower {
    /// `data`'s tower: each floor's row of `sets` by its boss scenario, its Pinnacle and the lobby
    /// as `read` reads a rooted folder (the lobby assembled by seed 0, so that it stands the same
    /// at every load), and the pool's kits that `kits` holds, their cells all from its source.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for a floor that `sets` lacks, or holds with other than three
    /// difficulties, a Pinnacle or lobby that does not read, a lobby that does not assemble, a
    /// floor type's mob or mini boss or the Dream Monster that data/mobs.yaml's roster lacks, an
    /// arrival of a kit the data names neither in its pool nor as a Pinnacle, or of a piece its kit,
    /// when found, lacks.
    pub fn new(
        data: TowerData,
        sets: &FloorSets,
        kits: &Kits,
        read: impl Fn(&Rooted) -> Result<Kit, String>,
    ) -> Result<Self, WorldError> {
        let invalid = |what: String| WorldError::InvalidContent(format!("shadow tower: {what}"));
        let rooted = |rooted: &Rooted| {
            let kit = read(rooted).map_err(|error| invalid(format!("{}: {error}", rooted.kit)));
            kit.map(Arc::new)
        };
        let mut levels = Vec::new();
        let mut pinnacles = Vec::new();
        for floor in &data.floors {
            let set = sets.set(&floor.set).filter(|set| set.levels.len() == 3);
            let set = set.ok_or_else(|| invalid(format!("floor_sets holds no {}", floor.set)))?;
            levels.push(set.levels.clone());
            pinnacles.push(rooted(&floor.pinnacle)?);
        }
        let roster = crate::data::Data::builtin();
        let kinds = data.floor_types.iter();
        let mobs = kinds.flat_map(|kind| kind.mobs.keys().chain(kind.mini_bosses.keys()));
        let mut mobs = mobs.chain(std::iter::once(&data.dream_monster));
        if let Some(mob) = mobs.find(|mob| roster.by_prefab(mob).is_none()) {
            return Err(invalid(format!("data/mobs.yaml's roster holds no {mob}")));
        }
        let named = |kit: &&Arc<Kit>| data.kits.contains(&kit.name);
        let pool: Vec<Arc<Kit>> = kits.list().iter().filter(named).cloned().collect();
        for TowerArrival { kit, piece, .. } in &data.arrivals {
            let is = |name: &String| name.eq_ignore_ascii_case(kit);
            let rows = data.floors.iter().map(|floor| &floor.pinnacle.kit);
            if !data.kits.iter().chain(rows).any(is) {
                return Err(invalid(format!("arrivals: {kit} is no kit of the tower's")));
            }
            let found = pool.iter().chain(&pinnacles).find(|found| is(&found.name));
            let holds =
                |found: &Arc<Kit>| found.pieces.iter().any(|held| held.shape.name == *piece);
            if found.is_some_and(|found| !holds(found)) {
                return Err(invalid(format!("arrivals: {kit} holds no {piece}")));
            }
        }
        let source = Arc::clone(kits.source());
        let lobby = rooted(&data.lobby)?;
        let layout = assemble(&lobby, 0).ok_or_else(|| invalid("its lobby".into()))?;
        let lobby =
            Pads::new([(lobby, layout)], source.as_ref())?.with_stations(source.as_ref(), 0)?;
        let lobby_objects = lobby.objects();
        Ok(Self {
            data,
            levels,
            pinnacles,
            pool,
            source,
            lobby: Arc::new(lobby),
            lobby_objects,
        })
    }

    /// The lobby on its pad.
    #[must_use]
    pub fn lobby(&self) -> &Arc<Pads> {
        &self.lobby
    }

    /// The objects the lobby places, its stations' closed.
    #[must_use]
    pub fn lobby_objects(&self) -> &[ObjectSpec] {
        &self.lobby_objects
    }

    /// The lobby's stations.
    #[must_use]
    pub fn stations(&self) -> &[Station] {
        self.lobby.stations()
    }

    /// The difficulty of the floor portal `prefab`, a station's open form, if it is one (ASCII
    /// case ignored).
    #[must_use]
    pub fn portal(&self, prefab: &str) -> Option<Difficulty> {
        let mut portals = self.data.portals.iter();
        let at = portals.position(|portal| portal.eq_ignore_ascii_case(prefab))?;
        Difficulty::ALL.get(at).copied()
    }

    /// floor_sets' row of floor `floor` (from 1) at `difficulty`.
    #[must_use]
    pub fn level(&self, floor: usize, difficulty: Difficulty) -> Option<&FloorLevel> {
        let levels = self.levels.get(floor.checked_sub(1)?)?;
        levels.get(difficulty as usize)
    }

    /// A run of floor `floor` at `difficulty`, by the draws of `seed` ([`TowerPlan::of`]), its
    /// rooms on their pads as a run's ([`Pads::with_runs`], with `marks`) of their kinds, at
    /// floor_sets' level (INFERRED a zone level, equal in every row), its Pinnacle with its
    /// stations ([`Pads::with_stations`]); their pieces are read now.
    ///
    /// # Errors
    ///
    /// As [`TowerPlan::of`] and [`Pads::new`].
    pub fn run(
        &self,
        floor: usize,
        difficulty: Difficulty,
        seed: u64,
        marks: &[TowerArrival],
    ) -> Result<Pads, WorldError> {
        let plan = TowerPlan::of(self, floor, difficulty, seed)?;
        let level = u8::try_from(plan.level.levels[0]).unwrap_or(0);
        let kinds = plan.rooms.iter().map(|room| room.kind).collect();
        let rooms = plan.rooms.into_iter().map(|room| (room.kit, room.layout));
        let pads = Pads::new(rooms, self.source.as_ref())?;
        let pinnacle = pads.rooms().len() - 1;
        let pads = pads.with_runs(level, kinds, &self.data, marks);
        let pads = pads.with_stations(self.source.as_ref(), pinnacle)?;
        Ok(pads.of_floor(floor, difficulty, &self.data))
    }

    /// The names of the kits a run's room may be of, the pool's and the Pinnacles', by name.
    #[must_use]
    pub fn kit_names(&self) -> Vec<&str> {
        let kits = self.pool.iter().chain(&self.pinnacles);
        let mut names: Vec<&str> = kits.map(|kit| kit.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// A run of one room of the kit `name` ([`Tower::kit_names`], ASCII case ignored) for an admin,
    /// drawn by `seed` as [`TowerPlan::of`] draws a room's, at `difficulty`
    /// ([`Pads::at_difficulty`]).
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for a kit the tower lacks or one that gives no room, and as
    /// [`Pads::new`].
    pub fn kit_run(
        &self,
        name: &str,
        difficulty: Difficulty,
        seed: u64,
        marks: &[TowerArrival],
    ) -> Result<Pads, WorldError> {
        let invalid = |what: &str| WorldError::InvalidContent(format!("tower kit {name}: {what}"));
        let named = |kit: &&Arc<Kit>| kit.name.eq_ignore_ascii_case(name);
        let pool = self.pool.iter().find(named);
        let floor = self.pinnacles.iter().position(|kit| named(&kit));
        let kit = pool.or_else(|| self.pinnacles.get(floor?));
        let kit = kit.ok_or_else(|| invalid("not the tower's"))?;
        let mut draw = draws(seed);
        let layout = drawn_layout(kit, &mut draw, usize::from(pool.is_some()));
        let layout = layout.ok_or_else(|| invalid("gives no room"))?;
        let types = self.data.floor_types.len() as u64;
        let kind = match (pool, floor) {
            (None, Some(floor)) => RoomKind::Pinnacle(floor + 1),
            _ => RoomKind::Dungeon(draw().checked_rem(types).map_or(0, |kind| kind as usize)),
        };
        let level = self.level(1, difficulty).map(|level| level.levels[0]);
        let level = level
            .and_then(|level| u8::try_from(level).ok())
            .unwrap_or(0);
        let pads = Pads::new([(Arc::clone(kit), layout)], self.source.as_ref())?;
        let pads = pads.with_runs(level, vec![kind], &self.data, marks);
        let pads = pads.at_difficulty(difficulty, &self.data);
        if pool.is_some() {
            Ok(pads)
        } else {
            pads.with_stations(self.source.as_ref(), 0)
        }
    }

    /// A run of floor `floor` at `difficulty` whose one dungeon is of the pool's kit `name` (ASCII
    /// case ignored), drawn by `seed` as [`TowerPlan::of`] draws a room's, then the floor's
    /// Pinnacle, as [`Tower::run`] makes a floor's run: the dungeon sweep's (`tower.run`).
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for a kit the pool lacks, a floor the tower lacks, or a kit
    /// or Pinnacle that gives no room, and as [`Pads::new`].
    pub fn kit_floor_run(
        &self,
        name: &str,
        floor: usize,
        difficulty: Difficulty,
        seed: u64,
        marks: &[TowerArrival],
    ) -> Result<Pads, WorldError> {
        let invalid = |what: &str| WorldError::InvalidContent(format!("tower kit {name}: {what}"));
        let kit = self
            .pool
            .iter()
            .find(|kit| kit.name.eq_ignore_ascii_case(name));
        let kit = kit.ok_or_else(|| invalid("not the pool's"))?;
        let at = floor.checked_sub(1).filter(|&at| at < self.pinnacles.len());
        let at = at.ok_or_else(|| invalid("no such floor"))?;
        let mut draw = draws(seed);
        let layout = drawn_layout(kit, &mut draw, 1).ok_or_else(|| invalid("gives no room"))?;
        let types = self.data.floor_types.len() as u64;
        let kind = draw().checked_rem(types).map_or(0, |kind| kind as usize);
        let pinnacle = &self.pinnacles[at];
        let top = drawn_layout(pinnacle, &mut draw, 0);
        let top = top.ok_or_else(|| invalid("its floor's Pinnacle gives no room"))?;
        let level = self.levels[at][difficulty as usize].levels[0];
        let level = u8::try_from(level).unwrap_or(0);
        let rooms = [(Arc::clone(kit), layout), (Arc::clone(pinnacle), top)];
        let pads = Pads::new(rooms, self.source.as_ref())?;
        let kinds = vec![RoomKind::Dungeon(kind), RoomKind::Pinnacle(floor)];
        let pads = pads.with_runs(level, kinds, &self.data, marks);
        let pads = pads.with_stations(self.source.as_ref(), 1)?;
        Ok(pads.of_floor(floor, difficulty, &self.data))
    }

    /// The arrival a player at `at` in a room of `pads`, a run of this tower's, marks
    /// ([`Pads::mark`]).
    #[must_use]
    pub fn mark(&self, pads: &Pads, at: [f32; 3]) -> Option<Result<TowerArrival, String>> {
        pads.mark(at, self.source.as_ref())
    }

    /// Its data.
    #[must_use]
    pub fn data(&self) -> &TowerData {
        &self.data
    }

    /// The pool's kits it found, by name.
    #[must_use]
    pub fn pool(&self) -> &[Arc<Kit>] {
        &self.pool
    }
}

/// A room of a plan: a kit's layout and its kind.
#[derive(Debug, Clone)]
pub struct Room {
    /// The kit.
    pub kit: Arc<Kit>,
    /// Its layout.
    pub layout: Layout,
    /// A dungeon of its floor type, or the floor's Pinnacle.
    pub kind: RoomKind,
}

/// A floor's run, planned: its difficulty's row of floor_sets and its rooms, the dungeons first,
/// the Pinnacle last.
#[derive(Debug, Clone)]
pub struct TowerPlan {
    /// The floor, from 1.
    pub floor: usize,
    /// Its difficulty.
    pub difficulty: Difficulty,
    /// floor_sets' row.
    pub level: FloorLevel,
    /// The rooms.
    pub rooms: Vec<Room>,
}

impl TowerPlan {
    /// Floor `floor` (from 1) at `difficulty`, by the draws of `seed` (ours): the data's count of
    /// kits, each a layout with a tag 3 and one tag 4 (OBSERVED: some kits' layouts hold no tag 3),
    /// then the floor's Pinnacle.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidContent`] for a floor the tower lacks, or when too few kits give such
    /// a layout within [`ROOM_DRAWS`] seeds.
    pub fn of(
        tower: &Tower,
        floor: usize,
        difficulty: Difficulty,
        seed: u64,
    ) -> Result<Self, WorldError> {
        let invalid =
            |what: &str| WorldError::InvalidContent(format!("tower floor {floor}: {what}"));
        let at = floor
            .checked_sub(1)
            .filter(|&at| at < tower.pinnacles.len());
        let at = at.ok_or_else(|| invalid("no such floor"))?;
        let mut draw = draws(seed);
        let mut order: Vec<(u64, &Arc<Kit>)> = tower.pool.iter().map(|kit| (draw(), kit)).collect();
        order.sort_unstable_by_key(|(key, _)| *key);
        let types = tower.data.floor_types.len() as u64;
        let mut rooms = Vec::new();
        for (_, kit) in order {
            if rooms.len() == tower.data.rooms {
                break;
            }
            if let Some(layout) = drawn_layout(kit, &mut draw, 1) {
                let kind = draw().checked_rem(types).map_or(0, |kind| kind as usize);
                rooms.push(Room {
                    kit: Arc::clone(kit),
                    layout,
                    kind: RoomKind::Dungeon(kind),
                });
            }
        }
        if rooms.len() < tower.data.rooms {
            return Err(invalid("too few of the pool's kits give a room"));
        }
        let pinnacle = &tower.pinnacles[at];
        let layout = drawn_layout(pinnacle, &mut draw, 0);
        rooms.push(Room {
            kit: Arc::clone(pinnacle),
            layout: layout.ok_or_else(|| invalid("its Pinnacle gives no room"))?,
            kind: RoomKind::Pinnacle(floor),
        });
        Ok(Self {
            floor,
            difficulty,
            level: tower.levels[at][difficulty as usize].clone(),
            rooms,
        })
    }
}

/// A plan's draws from `seed` (ours).
fn draws(seed: u64) -> impl FnMut() -> u64 {
    let mut state = mix(seed);
    move || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix(state)
    }
}

/// The first of [`ROOM_DRAWS`] drawn seeds whose layout of `kit` holds at least `quests` tags 3
/// and exactly one tag 4.
fn drawn_layout(kit: &Kit, draw: &mut impl FnMut() -> u64, quests: usize) -> Option<Layout> {
    (0..ROOM_DRAWS).find_map(|_| {
        let layout = assemble(kit, draw())?;
        let tags = layout.tags(kit);
        let count = |spot| {
            let spots = tags.iter().filter(|(tag, _)| Spot::of(*tag) == Some(spot));
            spots.count()
        };
        (count(Spot::Quest) >= quests && count(Spot::Boss) == 1).then_some(layout)
    })
}

/// The reset kind of a week (FACT, `FUN_140758d60`: 2, weekly; [`crate::crafting::next_reset`]).
const WEEKLY: i64 = 2;

/// When the tower's week that holds `now` ends, Unix milliseconds: at crafting's weekly reset,
/// Monday 11:00 UTC (OBSERVED for crafting; the tower's own is UNKNOWN).
#[must_use]
pub fn week_end(now: i64) -> i64 {
    crate::crafting::next_reset(WEEKLY, now).unwrap_or_default()
}

/// The floors a player cleared (WIKI, the Pinata God's page: a floor opens once the one
/// below was cleared "in the current week on an equal or greater difficulty"): by floor, from 1,
/// and difficulty, when the week of its last clear ends ([`week_end`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clears(BTreeMap<usize, [i64; 3]>);

impl Clears {
    /// Floor `floor` cleared at `difficulty` at `now`.
    pub fn record(&mut self, floor: usize, difficulty: Difficulty, now: i64) {
        self.0.entry(floor).or_default()[difficulty as usize] = week_end(now);
    }

    /// Whether floor `floor` was cleared in the week of `now` at `difficulty` or higher.
    #[must_use]
    pub fn cleared(&self, floor: usize, difficulty: Difficulty, now: i64) -> bool {
        let weeks = self.0.get(&floor).copied().unwrap_or_default();
        weeks[difficulty as usize..].iter().any(|&week| week > now)
    }

    /// Whether floor `floor` opens at `difficulty` at `now`: floor 1 always, another once the one
    /// below was cleared this week at `difficulty` or higher.
    #[must_use]
    pub fn opens(&self, floor: usize, difficulty: Difficulty, now: i64) -> bool {
        floor <= 1 || self.cleared(floor - 1, difficulty, now)
    }
}

/// A station's portal, opening or open (ours, in memory only): the run it opens on,
/// what the open object's 0x134 carries (FACT, the exe's fill `FUN_140563a80`), the accounts that
/// went in, and the closed prefab it turns back to once its run's world ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Portal {
    /// The run's world; `None` while it opens.
    pub run: Option<WorldId>,
    /// The floor, from 1.
    pub floor: usize,
    /// Its difficulty.
    pub difficulty: Difficulty,
    /// floor_sets' levels f1 and f4 of the floor at the difficulty.
    pub levels: [i64; 2],
    /// The opener's name.
    pub opener: String,
    /// The accounts that went in.
    pub members: BTreeSet<AccountId>,
    /// The station's closed prefab.
    pub closed: String,
}

/// The best times of a player's floor clears (ours), beside its [`Clears`]: by floor,
/// from 1, and difficulty, when the week of the clear ends ([`week_end`]) and its best seconds
/// that week.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Times(BTreeMap<usize, [(i64, f32); 3]>);

impl Times {
    /// Floor `floor` cleared at `difficulty` in `seconds` at `now`: kept when it is the week's
    /// first or best.
    pub fn record(&mut self, floor: usize, difficulty: Difficulty, seconds: f32, now: i64) {
        let week = week_end(now);
        let kept = &mut self.0.entry(floor).or_default()[difficulty as usize];
        if kept.0 != week || seconds < kept.1 {
            *kept = (week, seconds);
        }
    }

    /// What the tower window reads of `clears` in the week of `now` (its 0x272 f0, FACT
    /// `FUN_1407b0650`): each floor of 1 to `floors` cleared at a difficulty or higher, and each of
    /// floors 1 to `open` at every difficulty, with the week's best seconds there, else at the
    /// nearest difficulty above, else 0 (ours).
    #[must_use]
    pub fn shown(
        &self,
        clears: &Clears,
        floors: usize,
        open: usize,
        now: i64,
    ) -> Vec<(usize, Difficulty, f32)> {
        let mut shown = Vec::new();
        for floor in 1..=floors {
            let kept = self.0.get(&floor).copied().unwrap_or_default();
            for difficulty in Difficulty::ALL {
                if floor > open && !clears.cleared(floor, difficulty, now) {
                    continue;
                }
                let best = kept[difficulty as usize..].iter().find(|kept| kept.0 > now);
                shown.push((floor, difficulty, best.map_or(0.0, |kept| kept.1)));
            }
        }
        shown
    }
}
