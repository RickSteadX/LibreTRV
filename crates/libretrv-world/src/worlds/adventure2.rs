//! The adventure2 worlds, one file each, `data/adventure2/<key>.yaml`: the official world's scenario
//! and zones, its levels, where players arrive and the blocks the later parts of its generation
//! read. The Shores of the Everdark (`everdark`: OBSERVED, c1101b conn 8, level 12), the Drowned
//! World (`drowned`: OBSERVED, the 2026-12-16 capture, levels 6 and 12) and the Cursed Skylands
//! (`skylands`: OBSERVED, the 2026-12-16 capture, level 8). A world's recipe is
//! [`super::Recipe::adventure2`], its key in its realm ([`super::Realm::Adventure2`]); its ground
//! the shapes of the file's `ground` block, one per biome (`crate::adventure::shapes::shadow` for
//! the Everdark's, `crate::adventure::shapes::flood` for the Drowned World's), or the sky's where
//! it says `kind: sky` (`crate::adventure::sky::land`, the Skylands').

use std::collections::BTreeMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::LazyLock;

use serde::Deserialize;

use super::official::OfficialZone;
use super::{Biome, ZoneLevel, ZoneLook, ZoneRole};
use crate::data::DataError;
use crate::zones::{Placement, ZoneRule, ZoneTest};

/// data/adventure2/everdark.yaml.
pub(crate) const EVERDARK_YAML: &str = include_str!("../../../../data/adventure2/everdark.yaml");

/// data/adventure2/drowned.yaml.
pub(crate) const DROWNED_YAML: &str = include_str!("../../../../data/adventure2/drowned.yaml");

/// data/adventure2/skylands.yaml.
pub(crate) const SKYLANDS_YAML: &str = include_str!("../../../../data/adventure2/skylands.yaml");

/// The Shores of the Everdark's key.
pub const EVERDARK: &str = "everdark";

/// The Drowned World's key.
pub const DROWNED: &str = "drowned";

/// The Cursed Skylands' key.
pub const SKYLANDS: &str = "skylands";

/// The built-in files: each its key, its text and the biomes its zones may name (ours: no prime
/// biome's row reaches an adventure2 zone through its name).
const FILES: [(&str, &str, &[Biome]); 3] = [
    (EVERDARK, EVERDARK_YAML, &Biome::EVERDARK),
    (DROWNED, DROWNED_YAML, &Biome::DROWNED),
    (SKYLANDS, SKYLANDS_YAML, &Biome::SKYLANDS),
];

/// The built-in files, read and checked, in [`FILES`]' order.
fn builtin() -> &'static [Adventure2] {
    static BUILTIN: LazyLock<Vec<Adventure2>> = LazyLock::new(|| {
        (FILES.iter())
            .map(|&(key, text, own)| {
                Adventure2::parse(key, text, own).expect("built-in adventure2 data")
            })
            .collect()
    });
    &BUILTIN
}

/// An adventure2 world's key, its file's (`everdark`), which its realm holds
/// ([`super::Realm::Adventure2`]). Two keys are equal when their files' keys are.
#[derive(Clone, Copy)]
pub struct WorldKey(&'static Adventure2);

impl WorldKey {
    /// The key of the built-in file `key`.
    #[must_use]
    pub fn of(key: &str) -> Option<Self> {
        builtin().iter().find(|file| file.key == key).map(Self)
    }

    /// The Shores of the Everdark's.
    ///
    /// # Panics
    ///
    /// Never: the Everdark's file is built in.
    #[must_use]
    pub fn everdark() -> Self {
        Self::of(EVERDARK).expect("the Everdark's file is built in")
    }

    /// Every built-in file's key.
    pub fn all() -> impl Iterator<Item = Self> {
        builtin().iter().map(Self)
    }

    /// The key of `file`, a file not built in (a test's).
    #[must_use]
    pub fn of_file(file: &'static Adventure2) -> Self {
        Self(file)
    }

    /// The key's text.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        &self.0.key
    }

    /// Its file.
    #[must_use]
    pub fn file(self) -> &'static Adventure2 {
        self.0
    }
}

impl PartialEq for WorldKey {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for WorldKey {}

impl Hash for WorldKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl fmt::Debug for WorldKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("WorldKey").field(&self.as_str()).finish()
    }
}

impl fmt::Display for WorldKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The scenario's fields beyond its grid (scenario f0, f1, f6, f13, f19; world f7, f10, f15).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// f0.
    pub name: String,
    /// World f7 and scenario f19.
    pub display: String,
    /// World f10, the atlas item's portal key.
    pub portal_key: String,
    /// Scenario f10.
    pub mode: i32,
    /// f5.
    pub hex_size: [f32; 2],
    /// f7.
    pub noise_scale: [f32; 2],
    /// f12.
    pub jitter: f32,
    /// f3.
    pub ring_random: bool,
    /// f13, meaning UNKNOWN.
    pub f13: bool,
    /// f1.
    pub loot: Vec<String>,
    /// f6: each service's name and kind.
    pub services: Vec<(String, String)>,
    /// World f15.
    pub spawn_field: SpawnField,
    /// The `worldnpctags` service's tags and their share (its 0x3FE body), where it lists one.
    #[serde(default)]
    pub npc_tags: Option<NpcTags>,
    /// Whether its entry holds the prime worlds' Crystal gear service.
    #[serde(default)]
    pub crystal_gear: bool,
    /// What its info's f6 reads (the Drowned World's `level`; meaning UNKNOWN).
    #[serde(default)]
    pub info_f6: Option<String>,
    /// World f28, which [`Adventure2::world`] holds once read.
    #[serde(default)]
    f28: Option<WorldF28>,
    #[serde(default, rename = "src")]
    _src: Option<String>,
}

/// World f15: a fixed column, or the centre of the `square`-block square that holds hex (0, 0)'s
/// site at `y` (OBSERVED in 43 of 43 laid-out worlds, notes/sky/gap-1-8.md section 2).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum SpawnField {
    /// The column as given.
    Fixed([i32; 3]),
    /// The square's centre.
    Square(SquareField),
}

/// [`SpawnField::Square`]'s numbers.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SquareField {
    /// The square's side, in blocks.
    pub square: i32,
    /// The column's `y`.
    pub y: i32,
}

/// The `worldnpctags` service's body (its 0x3FE): the tags the world's mobs draw and the share
/// that draws one.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpcTags {
    /// The share of mobs that draw a tag.
    pub share: f32,
    /// The tags.
    pub tags: Vec<String>,
}

/// World f28 (`class_140934340`, meaning UNKNOWN): every value the schema's default in the
/// official adventure2 worlds, its f1 and f3 empty (OBSERVED, notes/sky/gap-1-8.md section 1).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldF28 {
    /// f0.
    pub f0: f32,
    /// f1, an empty object array: no other form is known.
    #[serde(default)]
    f1: Vec<serde_norway::Value>,
    /// f2.
    pub f2: i32,
    /// f3, an empty bigmap (`{}`, or `bigmap_clear`): no other form is known.
    #[serde(default)]
    f3: serde_norway::Value,
    /// f4.
    pub f4: f32,
    /// f5 to f9, int64s.
    pub f5: i64,
    /// See f5.
    pub f6: i64,
    /// See f5.
    pub f7: i64,
    /// See f5.
    pub f8: i64,
    /// See f5.
    pub f9: i64,
    /// f10.
    pub f10: i32,
}

impl WorldF28 {
    /// Whether f1 and f3 are empty, the one form known of them.
    fn empty_lists(&self) -> bool {
        let f3_empty = match &self.f3 {
            serde_norway::Value::Null => true,
            serde_norway::Value::Mapping(map) => map.is_empty(),
            serde_norway::Value::String(word) => word == "bigmap_clear",
            _ => false,
        };
        self.f1.is_empty() && f3_empty
    }
}

/// The world definition's own fields a file sets (`world`; notes/sky/gap-1-8.md section 1), each
/// written as given.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldFields {
    /// f13, the integer cell seed: true, as every adventure2 world takes it.
    #[serde(default)]
    pub f13: Option<bool>,
    /// f19, meaning UNKNOWN.
    #[serde(default)]
    pub f19: Option<i32>,
    /// f24, meaning UNKNOWN.
    #[serde(default)]
    pub f24: Option<[i32; 3]>,
    /// f27, a `timepoint`.
    #[serde(default)]
    pub f27: Option<Timepoint>,
    /// f28 (or the scenario's `f28`).
    #[serde(default)]
    pub f28: Option<WorldF28>,
}

/// A `timepoint` object: its uint64.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timepoint {
    /// f0.
    pub f0: u64,
}

/// The day clock, world f9 (notes/sky/gap-1-8.md section 1).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    /// f1, a day's length in seconds.
    pub day_s: f64,
    /// f4, the clock's rate.
    pub rate: f64,
}

/// Which fixed start a joining player gets (`starts`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Starts {
    /// The start by the world's age, where the file gives the rule; else the first.
    #[serde(default)]
    pub pick: Option<StartPick>,
}

/// The start of a world's age: index = floor(age / `slot_s`) mod the starts (INFERRED, each of 25
/// joins OBSERVED; notes/sky/gap-1-8.md section 4).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartPick {
    /// One start's slot, in seconds.
    pub slot_s: f64,
}

impl Starts {
    /// The index among `count` starts of a player joining a world `age_s` seconds old.
    #[must_use]
    pub fn index(&self, age_s: f64, count: usize) -> usize {
        match self.pick {
            // A world's age and its slots are whole seconds well within a u64.
            Some(pick) if count > 0 && pick.slot_s > 0.0 => {
                ((age_s.max(0.0) / pick.slot_s).floor() as u64 % count as u64) as usize
            }
            _ => 0,
        }
    }
}

/// Where players arrive: `at` into the start hex's site's square of `square` blocks.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arrival {
    /// The square's side, in blocks.
    pub square: i32,
    /// How far into the square, x and z.
    pub at: [f32; 2],
    /// The arrival's height rule, for the travel's part (kept as written).
    #[serde(default)]
    pub y: Option<serde_norway::Value>,
    /// How far over the arrival a respawn stands.
    #[serde(default)]
    pub respawn_plus: Option<f32>,
    /// The respawn's s1 `y`.
    #[serde(default)]
    pub s1_y: Option<f32>,
    #[serde(default, rename = "src")]
    _src: Option<String>,
}

/// What a player's entry into the world sends otherwise than the hub's entry (`entry`;
/// notes/gems/build.md C7, C8); the hub's form where not given.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryRules {
    /// The entry frame's services by name, in this order, `~` the unnamed one; any other after
    /// them in the hub's order. Empty: the hub's order.
    #[serde(default)]
    pub services: Vec<Option<String>>,
    /// Where the 16 localized notices go.
    #[serde(default)]
    pub notices: Notices,
    /// Whether the entry opens the Welcome screen (`OnLoginBonus` after the own line).
    #[serde(default = "yes")]
    pub welcome: bool,
    /// Whether the frame after the own line holds the own 0x36 {f1 true} and 0x2F0 with the recent
    /// worlds, this one appended when it was made for the join.
    #[serde(default)]
    pub touch: bool,
    #[serde(default, rename = "src")]
    _src: Option<String>,
}

impl Default for EntryRules {
    fn default() -> Self {
        Self {
            services: Vec::new(),
            notices: Notices::default(),
            welcome: true,
            touch: false,
            _src: None,
        }
    }
}

/// `serde`'s default of a flag that is on.
fn yes() -> bool {
    true
}

/// Where an entry's localized notices go (`entry.notices`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Notices {
    /// Before the permission state, as the hub's entry sends them.
    #[default]
    Before,
    /// After the own line for an arrival from another world, before the permission state for one
    /// from another level of the same file.
    BySource,
}

/// How the file's zones are tested (`layout`).
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    #[serde(default)]
    zone_test: ZoneTest,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Level {
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Ring,
    Fixed,
    Weighted,
    Scattered,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    Start,
    Biome,
    Edge,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Zone {
    key: String,
    path: String,
    biome: Biome,
    role: Role,
    place: (Mode, i32, i32),
    /// f19, the hexes a scattered zone takes.
    #[serde(default)]
    count: Option<i32>,
    look: ZoneLook,
    #[serde(default)]
    dungeons: String,
    /// f8 in a world made during an event, by the event's name (`snowfest`).
    #[serde(default)]
    events: BTreeMap<String, ZoneEvent>,
    #[serde(default)]
    layers: Vec<String>,
    /// f10.
    #[serde(default)]
    loot: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    sub_biomes: Vec<String>,
    #[serde(default)]
    f21: i32,
    f22: i32,
    #[serde(default)]
    f26: f32,
    /// f14, true unless given.
    #[serde(default)]
    on_map: Option<bool>,
    #[serde(rename = "src")]
    _src: String,
}

/// A zone's own dungeon list (f8) in a world made during an event.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneEvent {
    dungeons: String,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    key: Option<String>,
    levels: BTreeMap<u8, Level>,
    #[serde(default)]
    atlas_node: Option<String>,
    #[serde(default)]
    sub_biomes: bool,
    scenario: Scenario,
    #[serde(default)]
    layout: Layout,
    #[serde(default)]
    world: WorldFields,
    #[serde(default)]
    clock: Option<Clock>,
    #[serde(default)]
    starts: Starts,
    arrival: Arrival,
    #[serde(default)]
    entry: EntryRules,
    #[serde(default)]
    lists: BTreeMap<String, serde_norway::Value>,
    #[serde(default)]
    placement: Option<crate::adventure::dungeons::gem::GemRules>,
    #[serde(default)]
    kits: Option<crate::dungeon_runs::KitBook>,
    zones: Vec<Zone>,
    ground: serde_norway::Value,
    #[serde(default)]
    ore: serde_norway::Value,
    #[serde(default)]
    plants: serde_norway::Value,
    #[serde(default)]
    decor: serde_norway::Value,
    #[serde(default)]
    layers: serde_norway::Value,
    #[serde(default)]
    void: serde_norway::Value,
    #[serde(default)]
    colosseum: Option<Colosseum>,
    #[serde(default)]
    xp: FileXp,
    #[serde(default)]
    tint: Option<crate::worldgen::FamilyTable>,
    #[serde(default)]
    end_mark: Option<FileEndMark>,
    #[serde(default = "yes")]
    quest_elites: bool,
}

/// Where a file's Larges' quest ends stamp the quest marker (`end_mark`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEndMark {
    at: crate::dungeon_runs::MarkAt,
    #[serde(rename = "src")]
    _src: String,
}

/// A file's own experience rules (`xp`).
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileXp {
    #[serde(default)]
    lair_per_kill: Option<f64>,
    #[serde(default, rename = "src")]
    _src: Option<String>,
}

/// The Shadow Colosseum's invasion quest and its vault (`colosseum`; [`crate::invasions`]).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colosseum {
    /// The kit, by its archive name.
    pub kit: String,
    /// The quest's name, its 0xC0 f21.
    pub quest: String,
    /// From one warning to the next, in ms.
    pub every_ms: u64,
    /// From a warning to its invader's birth, in ms.
    pub warning_ms: u64,
    /// Where on its arena's circle the points warned of lie: this share of the arena's radius
    /// from its centre, the skull ([`crate::invasions`]).
    pub ring: f32,
    /// The Darknik Warbot.
    pub golem: String,
    /// How many golems must die.
    pub golems: usize,
    /// The invaders a wave, its first a golem while golems are due.
    pub wave: usize,
    /// The other invaders, in turn.
    pub others: Vec<String>,
    /// How long after the start the quest may be won, in seconds.
    pub survive_s: u64,
    /// The prefab born with each invader.
    pub explosion: String,
    /// The vault.
    pub chest: String,
    /// The tiny quest offer born beside it.
    pub offer: String,
    /// Where the offer stands from the vault.
    pub offer_at: [f32; 3],
    /// The vault's keys, each with its loot item.
    pub lock: Vec<KeyLoot>,
    #[serde(rename = "src")]
    _src: String,
}

/// A key the Everdark Vault takes and the loot item it gives.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyLoot {
    /// The key item.
    pub key: String,
    /// Its loot item.
    pub loot: String,
}

impl Colosseum {
    /// The invaders its quest names, as one wave: the golem, then the others.
    #[must_use]
    pub fn invaders(&self) -> Vec<String> {
        std::iter::once(self.golem.clone())
            .chain(self.others.iter().cloned())
            .collect()
    }

    /// The prefab of the `index`th invader (from 0) of a run that called `golems` golems before
    /// it: each wave's first a golem while golems are due, else the others in turn.
    #[must_use]
    pub fn invader(&self, index: usize, golems: usize) -> &str {
        if golems < self.golems && index.is_multiple_of(self.wave.max(1)) {
            return &self.golem;
        }
        let others = index - golems.min(index);
        self.others
            .get(others % self.others.len().max(1))
            .unwrap_or(&self.golem)
    }
}

/// `data/adventure2/<key>.yaml`, read and checked ([`WorldKey::file`]).
#[derive(Debug)]
pub struct Adventure2 {
    /// Its key, its file's name.
    pub key: String,
    /// The levels served.
    pub levels: Vec<ZoneLevel>,
    /// Its atlas node (`atlas_node`), where the file names it.
    pub atlas_node: Option<String>,
    /// Whether an odd-odd hex of a zone with alternates takes one (`sub_biomes`;
    /// [`super::Recipe::zone_of_hex`]): off unless the file says so.
    pub sub_biomes: bool,
    /// The scenario.
    pub scenario: Scenario,
    /// Where its block columns are tested for their zone (`layout.zone_test`).
    pub zone_test: ZoneTest,
    /// The world definition's own fields it sets (`world`).
    pub world: WorldFields,
    /// The day clock (`clock`), where given.
    pub clock: Option<Clock>,
    /// Which start a joining player gets (`starts`).
    pub starts: Starts,
    /// Where players arrive.
    pub arrival: Arrival,
    /// What a player's entry sends otherwise than the hub's (`entry`).
    pub entry: EntryRules,
    /// The dungeon lists (zone f8) and lair layers (f9) only its zones name, by their path under
    /// `biome/gen/`, each what stands for it as written (`lists`; `none` until the kits' part):
    /// a zone's list is looked up here, then in data/kits.yaml.
    pub lists: BTreeMap<String, serde_norway::Value>,
    /// Where its kits stand, a gem world's (`crate::adventure::dungeons::gem`); `None` keeps
    /// the adventure rules (the Everdark's).
    pub placement: Option<crate::adventure::dungeons::gem::GemRules>,
    /// What its kits stand, a gem world's (`kits`; [`crate::dungeon_runs::KitPlan`]).
    pub kits: Option<crate::dungeon_runs::KitBook>,
    /// The zones in the client's order: each one, its placement and its role.
    pub zones: Vec<(OfficialZone, ZoneRule, ZoneRole)>,
    /// Each zone's dungeon list in a world made during an event, by the event's name, in the
    /// names' order ([`super::Recipe::made_during`]); none for most.
    pub zone_events: Vec<Vec<(String, String)>>,
    /// Each zone's alternate grounds, its f20's biomes where it has f21 2 and the file
    /// [`Adventure2::sub_biomes`]; none elsewhere.
    pub alternates: Vec<Vec<Biome>>,
    /// The `ground` block: the shapes' rows (`crate::adventure::shapes::shadow`).
    pub(crate) ground: serde_norway::Value,
    /// The `ore` block, as written, for the ore's part.
    pub ore: serde_norway::Value,
    /// The `plants` block, as written, for the top layer's part.
    pub plants: serde_norway::Value,
    /// The `decor` block, as written, for the top layer's part.
    pub decor: serde_norway::Value,
    /// The `layers` block, as written: each f9 layer's own rows.
    pub layers: serde_norway::Value,
    /// The `void` block, as written, for the void's part.
    pub void: serde_norway::Value,
    /// The Shadow Colosseum's quest and vault, where the world has it (the Everdark's).
    pub colosseum: Option<Colosseum>,
    /// What a lair clear pays in kills of the zone's `xp.kill` (`xp.lair_per_kill`), in place of
    /// tuning.yaml's `xp.lair` row, where the file gives it (gems/build.md C20: the Skylands'
    /// 3,276 at L8 is 34.85 kills, the DW's 2,520 at L12 20, and no one row holds both).
    pub lair_per_kill: Option<f64>,
    /// The chunk tint per ground family (`tint`), where the file gives it
    /// ([`crate::TintField`]).
    pub(crate) tint: Option<crate::worldgen::FamilyTable>,
    /// Where its Larges' quest ends stamp the quest marker (`end_mark.at`;
    /// [`crate::dungeon_runs::end_marks`]); `None`: they stamp none.
    pub end_mark: Option<crate::dungeon_runs::MarkAt>,
    /// Whether its open ground's births are promoted to kill-quest elites (`quest_elites`, by
    /// default; data/spawn_layers.yaml `ranks.quest_elite`).
    pub quest_elites: bool,
}

impl Adventure2 {
    /// The file `key`'s text `text`, its zones' biomes among `own`.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, another `key`, a level that is none, a
    /// zone whose role, place or biome do not fit (a start a fixed hex, an edge a ring, any other
    /// weighted or scattered), not one edge or no start, a world f28 given twice or of a form not
    /// known, or a `tint` table that does not read.
    pub fn parse(key: &str, text: &str, own: &[Biome]) -> Result<Self, DataError> {
        let refuse = |why: String| DataError(format!("adventure2/{key}.yaml: {why}"));
        let mut file: File = serde_norway::from_str(text).map_err(|e| refuse(e.to_string()))?;
        if file.key.as_deref().is_some_and(|named| named != key) {
            return Err(refuse("another key".to_owned()));
        }
        let levels = (file.levels.keys())
            .map(|&level| ZoneLevel::new(level).ok_or_else(|| refuse(format!("no level {level}"))))
            .collect::<Result<Vec<_>, _>>()?;
        // An f20 path's biome: the one its last part names, else its family word's (the Drowned
        // World's `flood_highlands_shallow_01` a row of its zone's own biome).
        let biome_named = |path: &str| {
            let last = path.rsplit('/').next().unwrap_or(path);
            (Biome::ALL.into_iter())
                .find(|biome| biome.name() == last)
                .or_else(|| Biome::of_official_path(path))
        };
        let lists = &file.lists;
        let listed = |zone: &str, list: &str| {
            super::official::listed(Some(lists), list)
                .map_err(|why| refuse(format!("{zone}: {why}")))
        };
        let (mut zones, mut alternates, mut zone_events) = (Vec::new(), Vec::new(), Vec::new());
        for zone in file.zones {
            let (mode, a, b) = zone.place;
            let placement = match mode {
                Mode::Ring => Placement::Ring,
                Mode::Fixed => Placement::Fixed,
                Mode::Weighted => Placement::Weighted,
                Mode::Scattered => Placement::Scattered,
            };
            let role = match zone.role {
                Role::Start => ZoneRole::Start,
                Role::Biome => ZoneRole::Biome,
                Role::Edge => ZoneRole::Edge,
            };
            let count = zone.count.unwrap_or(1);
            let fits = match role {
                ZoneRole::Start => placement == Placement::Fixed,
                ZoneRole::Edge => placement == Placement::Ring,
                ZoneRole::Biome => {
                    placement == Placement::Weighted
                        || placement == Placement::Scattered && count >= 1
                }
            };
            if !fits || !own.contains(&zone.biome) {
                return Err(refuse(format!("{}: its role, place or biome", zone.key)));
            }
            listed(&zone.key, &zone.dungeons)?;
            let mut events = Vec::new();
            for (event, row) in zone.events {
                listed(&zone.key, &row.dungeons)?;
                events.push((event, row.dungeons));
            }
            let alternate = match (file.sub_biomes, zone.f21) {
                (true, 2) => (zone.sub_biomes.iter())
                    .map(|path| biome_named(path).filter(|biome| own.contains(biome)))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| refuse(format!("{}: an f20 biome not its own", zone.key)))?,
                _ => Vec::new(),
            };
            let official = OfficialZone {
                key: zone.key,
                path: zone.path,
                biome: zone.biome,
                look: zone.look,
                on_map: zone.on_map.unwrap_or(true),
                dungeon_list: zone.dungeons,
                loot: zone.loot,
                tags: zone.tags,
                layers: zone.layers,
                f22: zone.f22,
                f26: zone.f26,
                two_levels: false,
                invaders: Vec::new(),
                player_effects: Vec::new(),
                sub_biomes: zone.sub_biomes,
                f21: zone.f21,
            };
            let rule = ZoneRule {
                count,
                ..ZoneRule::new(placement, a, b)
            };
            zones.push((official, rule, role));
            alternates.push(alternate);
            zone_events.push(events);
        }
        let count = |role| zones.iter().filter(|(_, _, r)| *r == role).count();
        if count(ZoneRole::Start) == 0 || count(ZoneRole::Edge) != 1 {
            return Err(refuse("no start, or not one edge".to_owned()));
        }
        // World f28 in either block (the plans' two forms), once.
        let f28 = match (file.scenario.f28.take(), file.world.f28.take()) {
            (Some(_), Some(_)) => return Err(refuse("world f28 given twice".to_owned())),
            (scenario, world) => scenario.or(world),
        };
        if f28.as_ref().is_some_and(|f28| !f28.empty_lists()) || file.world.f13 == Some(false) {
            return Err(refuse("world: a form not known".to_owned()));
        }
        file.world.f28 = f28;
        let per_kill = file.xp.lair_per_kill;
        if per_kill.is_some_and(|kills| !(kills.is_finite() && kills > 0.0)) {
            return Err(refuse("xp.lair_per_kill not above 0".to_owned()));
        }
        if let Some(tint) = &file.tint {
            tint.check().map_err(refuse)?;
        }
        Ok(Self {
            key: key.to_owned(),
            levels,
            atlas_node: file.atlas_node,
            sub_biomes: file.sub_biomes,
            scenario: file.scenario,
            zone_test: file.layout.zone_test,
            world: file.world,
            clock: file.clock,
            starts: file.starts,
            arrival: file.arrival,
            entry: file.entry,
            lists: file.lists,
            placement: file.placement,
            kits: file.kits,
            zones,
            zone_events,
            alternates,
            ground: file.ground,
            ore: file.ore,
            plants: file.plants,
            decor: file.decor,
            layers: file.layers,
            void: file.void,
            colosseum: file.colosseum,
            lair_per_kill: per_kill,
            tint: file.tint,
            end_mark: file.end_mark.map(|mark| mark.at),
            quest_elites: file.quest_elites,
        })
    }

    /// Whether it serves `level`.
    #[must_use]
    pub fn serves(&self, level: ZoneLevel) -> bool {
        self.levels.contains(&level)
    }

    /// Whether its scenario lists a service named `name` (scenario f6).
    #[must_use]
    pub fn lists(&self, name: &str) -> bool {
        self.scenario.services.iter().any(|(own, _)| own == name)
    }

    /// The kind of its service named `name`, if it lists one.
    #[must_use]
    pub fn service_kind(&self, name: &str) -> Option<&str> {
        (self.scenario.services.iter())
            .find(|(own, _)| own == name)
            .map(|(_, kind)| kind.as_str())
    }

    /// Whether its ground is the sky's (`ground.kind: sky`, the Skylands';
    /// `crate::adventure::sky::land`), not its shapes'.
    #[must_use]
    pub fn sky_ground(&self) -> bool {
        self.ground
            .get("kind")
            .and_then(serde_norway::Value::as_str)
            == Some("sky")
    }
}

/// The Shadow Colosseum's quest and vault: the first built-in file's that has one (the
/// Everdark's; [`crate::invasions`]).
#[must_use]
pub fn colosseum() -> Option<&'static Colosseum> {
    builtin().iter().find_map(|file| file.colosseum.as_ref())
}

/// The store name of the world of `key` at `level`, `<key>-<level>` (ours), before
/// [`crate::Registry`]'s number.
#[must_use]
pub fn world_name(key: WorldKey, level: ZoneLevel) -> String {
    format!("{key}-{}", level.get())
}

/// The key and level of an adventure2 world by its store name (`everdark-12`, `everdark-12-2`).
#[must_use]
pub fn of_name(name: &str) -> Option<(WorldKey, ZoneLevel)> {
    WorldKey::all().find_map(|key| {
        let rest = name.strip_prefix(key.as_str())?.strip_prefix('-')?;
        let digits = rest.split('-').next()?;
        let level = ZoneLevel::new(digits.parse().ok()?)?;
        key.file().serves(level).then_some((key, level))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::AdventureGround;
    use crate::columns::ShellTemplate;
    use crate::worlds::{ADVENTURE2_RECIPE_VERSION, Realm, Recipe, TierWorld};
    use std::sync::Arc;

    use crate::zones::{Hex, Slot, ZoneOf, ground_slot};

    /// The captured world's seed (OBSERVED, c1101b conn 8 world f4).
    const SEED: u32 = 1_543_350_857;

    /// The zones, the start's site and the arrival of the captured world's seed, and each zone's
    /// ground by its own biome's study (notes/geodes/everdark-ground.md).
    #[test]
    fn the_everdark_lays_out_and_grounds_each_zone_by_its_biome() {
        let level = ZoneLevel::new(12).unwrap();
        let world = TierWorld::adventure2(WorldKey::everdark(), level, SEED);
        let recipe = world.recipe().unwrap();
        recipe.validate().unwrap();
        assert_eq!(recipe.realm, Realm::Adventure2(WorldKey::everdark()));
        let keys: Vec<String> = recipe.zones.iter().map(|zone| zone.key()).collect();
        assert_eq!(
            keys[0],
            "adventure2/shadow/shadow_startingarea_groundclutter"
        );
        assert_eq!(keys[3], "adventure2/shadow/shadow_sea");
        // OBSERVED: the start hex (-4, 0)'s site at (-1229.3, 11.4), the spawn at (-1215.5, 64.5).
        let layout = world.layout().unwrap();
        let site = layout.site(Hex::new(-4, 0));
        assert!(
            (site[0] + 1229.3).abs() < 0.1 && (site[1] - 11.4).abs() < 0.1,
            "{site:?}"
        );
        assert_eq!(recipe.spawn(SEED), [-1215.5, 64.5]);
        assert_eq!(recipe.spawn_hex(SEED), Hex::new(-4, 0));
        // OBSERVED: the zone under the player's track, the start then shadow_01 and the sea.
        assert_eq!(layout.warped_zone_at(-1215.5, 64.5), Some(0));
        let level_10 = ZoneLevel::new(10).unwrap();
        let version = ADVENTURE2_RECIPE_VERSION;
        assert!(Recipe::adventure2(WorldKey::everdark(), level_10, version).is_err());

        let ground = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
        // Columns 24 or more from another zone, per zone.
        let mut by_zone: Vec<Vec<[i32; 2]>> = vec![Vec::new(); 4];
        for i in -40..40 {
            for j in -40..40 {
                let (x, z) = (-1216 + i * 23, 64 + j * 23);
                let zone = ground.zone_at(x, z);
                let clear = [
                    [24, 0],
                    [-24, 0],
                    [0, 24],
                    [0, -24],
                    [17, 17],
                    [-17, -17],
                    [17, -17],
                    [-17, 17],
                ]
                .iter()
                .all(|[dx, dz]| ground.zone_at(x + dx, z + dz) == zone);
                if let (Some(zone), true) = (zone, clear) {
                    by_zone[zone].push([x, z]);
                }
            }
        }
        let quantiles = |columns: &[[i32; 2]]| {
            let mut heights: Vec<i32> = columns.iter().map(|&[x, z]| ground.height(x, z)).collect();
            heights.sort_unstable();
            let at = |q: f64| heights[((heights.len() - 1) as f64 * q) as usize];
            [at(0.01), at(0.1), at(0.5), at(0.9), at(0.99)]
        };
        let grass = 104;
        // The start: a plateau of 105 to 125, grass its soil 4 or more deep (trenches aside).
        let start = quantiles(&by_zone[0]);
        eprintln!("start {start:?} of {}", by_zone[0].len());
        assert!(
            start[0] >= 102 && start[4] <= 125 && (119..=124).contains(&start[2]),
            "{start:?}"
        );
        // shadow_01: three flats from 90 to 125, grass one cell over dirt 1:4.
        let flats = quantiles(&by_zone[1]);
        eprintln!("shadow_01 {flats:?} of {}", by_zone[1].len());
        assert!(
            flats[0] >= 87 && flats[4] <= 125 && (100..=118).contains(&flats[2]),
            "{flats:?}"
        );
        // The sea: its floor about 76 under water to 90, grass over dirt 1:7.
        let sea = quantiles(&by_zone[2]);
        eprintln!("sea {sea:?} of {}", by_zone[2].len());
        assert!((74..=78).contains(&sea[2]) && sea[4] <= 90, "{sea:?}");
        let column = |&[x, z]: &[i32; 2]| {
            let top = ground.height(x, z);
            (
                top,
                ground.cell(x, top, z),
                ground.cell(x, top - 1, z),
                ground.cell(x, top + 1, z),
            )
        };
        let plain = |columns: &[[i32; 2]], soil: (u16, u32)| {
            columns
                .iter()
                .map(column)
                .filter(|(_, top, under, over)| {
                    top.kind == grass && (under.kind, under.data) == soil && over.kind != 150
                })
                .count()
                * 100
                / columns.len()
        };
        assert!(plain(&by_zone[0], (grass, 0)) >= 85);
        assert!(plain(&by_zone[1], (1, 4)) >= 85);
        assert!(plain(&by_zone[2], (1, 7)) >= 95);
        let sea_column = by_zone[2][0];
        let top = ground.height(sea_column[0], sea_column[1]);
        assert_eq!(ground.cell(sea_column[0], 90, sea_column[1]).kind, 19);
        assert_eq!(ground.cell(sea_column[0], 91, sea_column[1]).kind, 0);
        assert_eq!(ground.cell(sea_column[0], top + 1, sea_column[1]).kind, 19);
        // Spike trenches in both land biomes, none in the sea.
        let spikes = |columns: &[[i32; 2]]| {
            columns
                .iter()
                .map(column)
                .filter(|c| c.3.kind == 150)
                .count()
        };
        assert!(spikes(&by_zone[0]) > 0 && spikes(&by_zone[1]) > 0 && spikes(&by_zone[2]) == 0);
        // Each a model cell the client draws from the empty block entity on it, of light 11
        // (OBSERVED: 6,379 of 6,379 with the record; FACT the chunk reader draws from it).
        let mut drawn = 0;
        for &[x, z] in by_zone[0].iter().chain(&by_zone[1]) {
            let (top, .., over) = column(&[x, z]);
            if over.kind != 150 || drawn == 40 {
                continue;
            }
            assert_eq!((over.data, over.light), (1 | 1 << 29, 11), "{x} {z}");
            let origin = [x & !15, z & !15];
            let k = usize::try_from((top + 1) / 16).unwrap();
            let records = ground.column(origin).unwrap().records(k).unwrap();
            let local = [x - origin[0], (top + 1) % 16, z - origin[1]];
            let record = (records.block_entities.iter()).find(|record| record.pos == local);
            assert_eq!(
                record.map(|record| &record.body[..]),
                Some(&crate::adventure::PLANT_BODY[..]),
                "{x} {z}"
            );
            drawn += 1;
        }
        assert_eq!(drawn, 40);
        // Bombplants on shadow_01 alone (OBSERVED: none in the start biome or the sea).
        let bombplants = |zone: usize| {
            let origins: std::collections::BTreeSet<[i32; 2]> = by_zone[zone]
                .iter()
                .map(|&[x, z]| [x & !15, z & !15])
                .collect();
            (origins
                .iter()
                .flat_map(|&origin| ground.harvest_objects(origin)))
            .filter(|object| object.path == "gameplay/bombplant/bombplant")
            .count()
        };
        assert!(bombplants(1) > 0 && bombplants(0) == 0 && bombplants(2) == 0);
        // The lava ring: lava to the sea level.
        let far = (0..)
            .map(|k| [-1216 - 2600 - k * 16, 64])
            .find(|&[x, z]| ground.zone_at(x, z) == Some(3))
            .unwrap();
        assert_eq!(ground.cell(far[0], 90, far[1]).kind, 67);
    }

    /// With the dungeon archive (`TRV_DUNGEON_ARCHIVE`, its `poi` folder): the start's pad is the
    /// archive's `spawn_pad_ruins_01` on the start hex with the four stations seen spawn
    /// (OBSERVED), and shadow_01's hexes near the spawn hold the archive's Colosseum and obelisk
    /// lairs, no other zone a dungeon.
    #[test]
    fn private_the_everdark_stands_its_pad_and_its_shadow_kits() {
        use std::path::Path;

        use libretrv_content::dungeon::{KitLimits, load_archive};

        use crate::adventure::shrines::ShrinePads;
        use crate::data::KitData;
        use crate::dungeons::{FilePieces, Kits};
        let Ok(root) = std::env::var("TRV_DUNGEON_ARCHIVE") else {
            return eprintln!("TRV_DUNGEON_ARCHIVE is not set: skipped");
        };
        let root = Path::new(&root);
        let limits = KitLimits::DEFAULT;
        let data = KitData::builtin();
        let (pads, failed) = ShrinePads::load(root, &data.spawn_shrines, &limits);
        assert!(failed.is_empty(), "{failed:?}");
        let (kits, _) = load_archive(root, &data.kinds, &limits).expect("the archive reads");
        let kits = Kits::archive(kits, Arc::new(FilePieces::new(limits)), &[]);
        let world = TierWorld::adventure2(WorldKey::everdark(), ZoneLevel::new(12).unwrap(), SEED);
        let ground = AdventureGround::new(world, ShellTemplate::blank())
            .unwrap()
            .with_shrines(&pads)
            .with_dungeons(kits);
        let shrines = ground.shrines();
        assert_eq!(shrines.len(), 1);
        assert_eq!(
            (shrines[0].hex, shrines[0].pad.as_str()),
            (Hex::new(-4, 0), "spawn_pad_ruins_01")
        );
        let objects: Vec<&str> = (ground.shrine_objects().iter())
            .map(|o| o.path.as_str())
            .collect();
        for station in [
            "friendstone",
            "refiller_healthflask",
            "chest_personal_basic",
            "crafting/deconstructor",
        ] {
            assert!(
                objects.iter().any(|path| path.contains(station)),
                "{station}: {objects:?}"
            );
        }
        let (mut colosseums, mut obelisks) = (0, 0);
        let near = (1..=4).flat_map(|ring| Hex::new(-4, 0).ring(ring));
        for hex in near {
            let zone = ground.layout().zone_of(hex);
            for dungeon in ground.dungeons_of(hex).iter() {
                assert_eq!(zone, Some(1), "{}", dungeon.kit.name);
                match dungeon.kit.name.as_str() {
                    "lair/shadow/shadowcollosseum" => colosseums += 1,
                    "lair/shadow/lair_everdark_obelisk" => obelisks += 1,
                    other => panic!("{other} in the Everdark"),
                }
            }
        }
        eprintln!("colosseums {colosseums}, obelisks {obelisks}");
        assert!(colosseums > 0 && obelisks > 0);
    }

    /// The Drowned World's seeds (OBSERVED, world f4 read plain, notes/water/gap-2-4.md section
    /// 3.1, gap-2-10.md section 1): the 2026-12-16 capture's level 6 and level 12, c1101a's.
    const DROWNED_SEEDS: [u32; 3] = [2_058_216_969, 2_832_657_604, 865_423_899];

    /// The Drowned World (notes/water/plan.md D1b tests 2 and 4, the world's part): every level
    /// validates; the start hex's site, world f15 and the scattered lair zones of each captured
    /// seed are the official ones; zone 4's list is the one of the events at its making; the
    /// Drowned biomes have both rows and its paths name them, the adventure worlds' Sea of Regret
    /// unchanged; and its ground stands on the placeholder, a floor at 67 under water to 100.
    #[test]
    fn the_drowned_world_lays_out_as_the_official_one() {
        let drowned = WorldKey::of(DROWNED).unwrap();
        for level in (6..=15).map(|level| ZoneLevel::new(level).unwrap()) {
            let recipe = Recipe::adventure2(drowned, level, ADVENTURE2_RECIPE_VERSION).unwrap();
            recipe.validate().unwrap();
            assert!(recipe.zones.iter().all(|zone| zone.level == level));
        }
        let level = ZoneLevel::new(12).unwrap();
        assert!(Recipe::adventure2(drowned, ZoneLevel::new(5).unwrap(), 1).is_err());
        // OBSERVED: the start hex's site (gap-2-10 section 2), f15 (each the 128-square centre of
        // hex (0, 0)'s site), and the scattered zones' hexes (gap-1-6 section 2.3, gap-2-10).
        let sites = [[-1142.5, -6.0], [-1161.6, -89.1], [-1214.8, 10.6]];
        let fields = [[-64, -1, -64], [-64, -1, 64], [64, -1, -64]];
        let scattered: [[[i32; 2]; 4]; 3] = [
            [[5, -1], [15, 0], [15, -2], [2, -15]],
            [[13, -1], [7, -3], [-4, -9], [2, -7]],
            [[13, -15], [14, -3], [2, -13], [7, 5]],
        ];
        for (at, seed) in DROWNED_SEEDS.into_iter().enumerate() {
            let world = TierWorld::adventure2(drowned, level, seed);
            let (recipe, layout) = (world.recipe().unwrap(), world.layout().unwrap());
            let site = layout.site(Hex::new(-4, 0));
            let [x, z] = sites[at];
            assert!(
                (site[0] - x).abs() < 0.1 && (site[1] - z).abs() < 0.1,
                "{seed}: {site:?}"
            );
            assert_eq!(recipe.spawn_field(seed), Some(fields[at]), "{seed}");
            let mut lairs: Vec<(usize, [i32; 2])> = hexes(15)
                .filter_map(|hex| Some((layout.zone_of(hex)?, [hex.q, hex.r])))
                .filter(|&(zone, _)| zone >= 7)
                .collect();
            let mut expected: Vec<(usize, [i32; 2])> = (scattered[at].iter().enumerate())
                .map(|(n, &hex)| (7 + n / 2, hex))
                .collect();
            lairs.sort_unstable();
            expected.sort_unstable();
            assert_eq!(lairs, expected, "{seed}");
        }
        // Zone 4's list by the events of the world's making, kept by the recipe; the others'.
        let recipe = Recipe::adventure2(drowned, level, ADVENTURE2_RECIPE_VERSION).unwrap();
        let lists = |recipe: &Recipe| -> Vec<&str> {
            recipe.zones.iter().map(|zone| zone.dungeon_list).collect()
        };
        let snowfest = recipe.clone().made_during(&["snowfest".to_owned()]);
        let plain = recipe.clone().made_during(&["shadowseve".to_owned()]);
        assert_eq!(
            lists(&snowfest)[4],
            "biome/gen/dungeonlist_isletreasure_snowfest_master_2022"
        );
        assert_eq!(lists(&plain)[4], "biome/gen/dungeonlist_isletreasure");
        assert_eq!(lists(&plain), lists(&recipe));
        let (a, b) = (lists(&snowfest), lists(&plain));
        assert!((0..9).all(|zone| zone == 4 || a[zone] == b[zone]));
        assert_eq!(
            snowfest.clone().with_events(&["shadowseve".to_owned()]),
            snowfest
        );
        // The biomes: both rows each, the paths' and the f20 grounds' biomes, the Sea of Regret.
        let data = crate::data::Data::builtin();
        for biome in Biome::DROWNED {
            let _ = (biome.row(), data.dungeon_row(biome));
            assert!(biome.is_adventure2() && !biome.is_everdark(), "{biome}");
        }
        for path in ["flood_highlands_01", "flood_highlands_shallow_01"] {
            let path = format!("biome/adventure2/flood/{path}");
            assert_eq!(Biome::of_official_path(&path), Some(Biome::FloodHighlands));
        }
        assert_eq!(
            Biome::of_official_path("biome/adventure2/flood/flood_ocean_02"),
            Some(Biome::ShadowSea)
        );
        let novice = Recipe::newest(ZoneLevel::NOVICE);
        let regret = (novice.zones.iter()).find(|zone| zone.key() == "adventure/seaofregret");
        assert_eq!(regret.map(|zone| zone.biome), Some(Biome::Sea));
        let zones = &drowned.file().zones;
        assert_eq!(
            (zones[6].0.biome, zones[6].0.path.as_str()),
            (Biome::FloodRegret, "biome/endoftheworld")
        );
        assert_eq!(drowned.file().alternates[1], [Biome::FloodHighlands]);
        // The ground: water to 100 over every wet column, none over it.
        let world = TierWorld::adventure2(drowned, level, DROWNED_SEEDS[1]);
        let ground = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
        assert!(
            ground.profile().contains(" realm=drowned "),
            "{}",
            ground.profile()
        );
        let mut seen = std::collections::BTreeSet::new();
        for i in -30..30 {
            let (x, z) = (-1216 + i * 97, -64 + i * 61);
            let Some(zone) = ground.zone_at(x, z) else {
                continue;
            };
            seen.insert(zone);
            if i == 0 {
                // The start's plateau, level with the sea (notes/water/plan.md D4a).
                assert_eq!((ground.height(x, z), ground.plateau()), (100, 100));
                continue;
            }
            let height = ground.height(x, z);
            assert!((2..=195).contains(&height), "{x} {z}: {height}");
            if zone == 6 {
                // The Sea of Regret: painwater to 60 (D9b), the sea over it only at its rim.
                if height < 60 {
                    assert_eq!(ground.cell(x, 60, z).kind, 68, "{x} {z}");
                }
            } else if height < 100 {
                assert_eq!(ground.cell(x, 100, z).kind, 19, "{x} {z}");
            }
            assert_ne!(ground.cell(x, 101, z).kind, 19, "{x} {z}");
        }
        assert!(seen.len() >= 3, "{seen:?}");
    }

    /// The Cursed Skylands' captured seed (OBSERVED, conn 4 world f4 read plain).
    const SKYLANDS_SEED: u32 = 676_893_758;

    /// The Cursed Skylands (notes/sky/plan.md U1 tests 1 and 3): every level validates and a
    /// second fixed zone on a start's hex fails; at the captured seed and level 8 the starts, the
    /// site and arrival of (-4, 0), world f15, the zone-11 clump, (-5, 3)'s alternate and the Abyss
    /// are the official ones (notes/sky/layout.md sections 3 and 4); the start by the world's age;
    /// its own biomes reach no prime row; and its ground is the sky's, each start on its ground.
    #[test]
    fn the_cursed_skylands_lay_out_as_the_official_one() {
        let skylands = WorldKey::of(SKYLANDS).unwrap();
        for level in (8..=15).map(|level| ZoneLevel::new(level).unwrap()) {
            let recipe = Recipe::adventure2(skylands, level, ADVENTURE2_RECIPE_VERSION).unwrap();
            recipe.validate().unwrap();
        }
        assert!(Recipe::adventure2(skylands, ZoneLevel::new(7).unwrap(), 1).is_err());
        let level = ZoneLevel::new(8).unwrap();
        let world = TierWorld::adventure2(skylands, level, SKYLANDS_SEED);
        let (recipe, layout) = (world.recipe().unwrap(), world.layout().unwrap());
        let starts = [(4, 0), (-4, 0), (0, 4), (0, -4), (4, -4), (-4, 4)];
        assert_eq!(recipe.starts(), starts.map(|(q, r)| Hex::new(q, r)));
        let [x, z] = layout.site(Hex::new(-4, 0));
        assert!(
            (x + 1125.37).abs() < 0.1 && (z - 55.78).abs() < 0.1,
            "{x} {z}"
        );
        assert_eq!(recipe.arrival_of(SKYLANDS_SEED, 1), [-1087.5, 64.5]);
        assert_eq!(recipe.spawn_field(SKYLANDS_SEED), Some([64, -1, -64]));
        let clump = [Hex::new(-5, 2), Hex::new(-6, 3)];
        for hex in clump {
            assert_eq!(layout.zone_of(hex), Some(11), "{hex:?}");
            for other in hex
                .ring(1)
                .into_iter()
                .filter(|other| !clump.contains(other))
            {
                assert_ne!(layout.zone_of(other), Some(11), "{other:?}");
            }
        }
        let alternate = ZoneOf {
            host: 8,
            ground: Biome::IslandsUndeadBig,
            alt: true,
        };
        assert_eq!(
            recipe.zone_of_hex(&layout, Hex::new(-5, 3)),
            Some(alternate)
        );
        assert_eq!(layout.zone_of(Hex::new(-11, 18)), Some(13));
        let pick = skylands.file().starts;
        assert_eq!(
            [1.0, 360.0, 1_300.0].map(|age| pick.index(age, 6)),
            [0, 1, 0]
        );
        let text = SKYLANDS_YAML.replace("place: [fixed, -4, 0]", "place: [fixed, 4, 0]");
        let file = Adventure2::parse(SKYLANDS, &text, &Biome::SKYLANDS).unwrap();
        let key = WorldKey::of_file(Box::leak(Box::new(file)));
        let twice = Recipe::adventure2(key, level, ADVENTURE2_RECIPE_VERSION).unwrap();
        assert_eq!(
            twice.validate(),
            Err(crate::worlds::RecipeError::Fixed { zone: 1 })
        );
        // Its own biomes: both rows each, and no family word (no prime row reaches them).
        let data = crate::data::Data::builtin();
        for biome in Biome::SKYLANDS {
            let _ = (biome.row(), data.dungeon_row(biome));
            let path = &skylands
                .file()
                .zones
                .iter()
                .find(|(z, _, _)| z.biome == biome);
            let path = path.map_or("biome/x", |(zone, _, _)| zone.path.as_str());
            assert_eq!(crate::worlds::official_biome_word(path), None, "{path}");
        }
        // The sky's ground, each start's arrival on its slab, the Abyss bare.
        let ground = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
        let land = ground.sky().expect("the sky's ground").land();
        for index in 0..starts.len() {
            let [x, z] = recipe
                .arrival_of(SKYLANDS_SEED, index)
                .map(|v| v.floor() as i32);
            assert!(land.natural_top(x, z).is_some(), "start {index}");
        }
        let [x, z] = layout.site(Hex::new(-11, 18)).map(|v| v.floor() as i32);
        assert_eq!((land.zone_at(x, z), land.column(x, z).len()), (Some(13), 0));
    }

    /// The corner zone test on the Skylands (notes/sky/plan.md U1 test 2): on every column within
    /// 16 of three warped borders, one an alternate's edge ((-5, 3) | (-5, 4)), the land's zone
    /// and ground, the ground's and the land's biome are those of the layout's corner hex
    /// ([`crate::zones::ZoneLayout::column_hex`], the decorations' footprint test too), and the
    /// land's inside measure is near 0 at each corner-tested border; some of those columns lie in
    /// another hex than their centres.
    #[test]
    fn the_skylands_test_each_column_at_its_corner() {
        let skylands = WorldKey::of(SKYLANDS).unwrap();
        let world = TierWorld::adventure2(skylands, ZoneLevel::new(8).unwrap(), SKYLANDS_SEED);
        let (recipe, layout) = (world.recipe().unwrap(), world.layout().unwrap());
        let ground = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
        let land = ground.sky().unwrap().land();
        // The first column of `b`'s on the line from `a`'s site to `b`'s.
        let border = |a: Hex, b: Hex| {
            let ([ax, az], [bx, bz]) = (layout.site(a), layout.site(b));
            (0..=400)
                .map(|i| {
                    let t = i as f32 / 400.0;
                    let at = |from: f32, to: f32| (from + (to - from) * t).floor() as i32;
                    [at(ax, bx), at(az, bz)]
                })
                .find(|&[x, z]| layout.column_hex(x, z) == b)
                .unwrap()
        };
        let foreign = |hex: Hex| {
            let zone = layout.zone_of(hex);
            (hex.ring(1).into_iter())
                .find(|&n| layout.zone_of(n) != zone)
                .unwrap()
        };
        let (east, west) = (Hex::new(4, 0), Hex::new(-4, 0));
        let borders = [
            border(east, foreign(east)),
            border(west, foreign(west)),
            border(Hex::new(-5, 3), Hex::new(-5, 4)),
        ];
        let (mut columns, mut moved, mut edges) = (0, 0, 0);
        let mut worst = 0.0_f64;
        for [bx, bz] in borders {
            for (x, z) in (bx - 16..=bx + 16).flat_map(|x| (bz - 16..=bz + 16).map(move |z| (x, z)))
            {
                let hex = layout.column_hex(x, z);
                let of = recipe.zone_of_hex(&layout, hex).unwrap();
                assert_eq!(land.zone_at(x, z), Some(of.host), "{x} {z}");
                assert_eq!(ground.zone_at(x, z), Some(of.host), "{x} {z}");
                assert_eq!(land.ground_at(x, z), ground.ground_at(x, z), "{x} {z}");
                assert_eq!(land.biome_at(x, z), Some(of.ground), "{x} {z}");
                let sides = [(1, 0), (-1, 0), (0, 1), (0, -1)];
                if sides
                    .iter()
                    .any(|(dx, dz)| land.ground_at(x + dx, z + dz) != land.ground_at(x, z))
                {
                    worst = worst.max(land.inside_at(x, z));
                    edges += 1;
                }
                columns += 1;
                moved += usize::from(hex != layout.warped_cell_at(x as f32 + 0.5, z as f32 + 0.5));
            }
        }
        assert!(
            moved > 0 && moved < columns && edges > 0,
            "{moved} {edges} of {columns}"
        );
        // The inside measure un-warps its test point in one step: off by some blocks (ours).
        assert!(worst < 6.0, "{worst}");
    }

    /// Joins of the Skylands (notes/sky/plan.md U4 tests 1 and 2, the world's part): its 27
    /// entry services the Drowned World's order; a player joining a fresh world stands on the
    /// first start's arrival, a second joining at 215 s on the second's, each coming back 0.1
    /// over its own; the second, dead in a third start's slot, comes back at its own.
    #[test]
    fn a_skylands_player_arrives_and_comes_back_at_its_own_start() {
        use crate::test_rig::{account, flat_hub, palette, registry};
        use crate::{
            BlockCatalog, ClassCatalog, ColumnSet, ColumnTerrain, PlayerSeed, WorldContent,
            WorldFactory, WorldSpec, events::SessionId,
        };
        use libretrv_store::Store;
        use std::time::{Duration, Instant};

        let skylands = WorldKey::of(SKYLANDS).unwrap();
        let drowned = WorldKey::of(DROWNED).unwrap();
        assert_eq!(skylands.file().entry.services.len(), 27);
        assert_eq!(
            skylands.file().entry.services,
            drowned.file().entry.services
        );
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[crate::test_rig::class("knight")]).unwrap();
        let content = Arc::new(WorldContent::new(blocks, classes));
        let flat = flat_hub(&content.blocks);
        let blocks = content.blocks.clone();
        let factory = move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(spec)?;
            if let Some(world) = spec.tier {
                let ground = AdventureGround::new(world, ShellTemplate::blank())?;
                let spawn = ground.spawn_column();
                let entry = [crate::column_origin(spawn[0], spawn[1])];
                let set = ColumnSet::adventure(ground, entry)?;
                setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            }
            Ok(setup)
        };
        let mut registry = registry(content, factory);
        let mut store = Store::open_in_memory().unwrap();
        let level = ZoneLevel::new(8).unwrap();
        let world = registry.adventure2_world(&mut store, skylands, level, 0, SKYLANDS_SEED);
        let world = world.unwrap();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let recipe = TierWorld::adventure2(skylands, level, SKYLANDS_SEED)
            .recipe()
            .unwrap();
        let (one, two) = (SessionId(1), SessionId(2));
        let join = |registry: &mut crate::Registry, store: &mut Store, session: SessionId| {
            let seed = PlayerSeed::new(account(store, session.0));
            registry.join(store, world, session, seed).unwrap();
        };
        join(&mut registry, &mut store, one);
        registry.tick(at(215));
        join(&mut registry, &mut store, two);
        let instance = registry.instance(world).unwrap();
        let standing = |session: SessionId| instance.sim.players[&session].position;
        for (session, index) in [(one, 0), (two, 1)] {
            let [x, z] = recipe.arrival_of(SKYLANDS_SEED, index);
            let at = standing(session);
            assert_eq!([at.x, at.z], [x, z], "{session:?}");
            let top = instance
                .generator
                .columns()
                .unwrap()
                .top_solid_y(x as i32, z as i32);
            assert_eq!(at.y, top.unwrap() as f32 + 1.0, "{session:?}");
            let back = instance.arrival_of(session).unwrap();
            assert_eq!([back.x, back.y, back.z], [at.x, at.y + 0.1, at.z]);
        }
        let own = instance.arrival_of(two).unwrap();
        registry.kill_player(two, at(430)).unwrap();
        registry.tick(at(431));
        registry.tick(at(440));
        registry.respawn(two, at(440)).unwrap();
        let instance = registry.instance(world).unwrap();
        assert_eq!(instance.sim.players[&two].position, own);
    }

    /// The made-up file of the loader's tests (tests/fixtures/adventure2.yaml).
    fn synthetic() -> WorldKey {
        static FILE: LazyLock<Adventure2> =
            LazyLock::new(|| Adventure2::parse("synthetic", SYNTHETIC, &Biome::EVERDARK).unwrap());
        WorldKey::of_file(&FILE)
    }

    const SYNTHETIC: &str = include_str!("../../tests/fixtures/adventure2.yaml");

    /// Hex `(0, 0)` and the hexes of the rings 1 to `rings` around it.
    fn hexes(rings: u32) -> impl Iterator<Item = Hex> {
        std::iter::once(Hex::ORIGIN).chain((1..=rings).flat_map(|d| Hex::ORIGIN.ring(d)))
    }

    /// Whether `hex`'s q and r are both odd.
    fn odd(hex: Hex) -> bool {
        hex.q.rem_euclid(2) == 1 && hex.r.rem_euclid(2) == 1
    }

    /// The corner zone test (notes/sky/plan.md U1 test 2, on the made-up file that asks for it):
    /// the ground's zone of a column and the land's are the zone of the layout's corner hex on
    /// every column within 16 of three borders, one of them an alternate's edge, and some of those
    /// columns lie in another hex than their centres.
    #[test]
    fn a_corner_file_tests_each_column_at_its_corner() {
        let world = TierWorld::adventure2(synthetic(), ZoneLevel::new(12).unwrap(), SEED);
        let recipe = world.recipe().unwrap();
        let layout = world.layout().unwrap();
        let land = crate::adventure::sky::land::Land::new(&recipe, layout.clone(), 7);
        let ground = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
        // The first column of `b`'s on the line from `a`'s site to `b`'s.
        let border = |a: Hex, b: Hex| {
            let ([ax, az], [bx, bz]) = (layout.site(a), layout.site(b));
            (0..=400)
                .map(|i| {
                    let t = i as f32 / 400.0;
                    let at = |from: f32, to: f32| (from + (to - from) * t).floor() as i32;
                    [at(ax, bx), at(az, bz)]
                })
                .find(|&[x, z]| layout.column_hex(x, z) == b)
                .unwrap()
        };
        let foreign = |hex: Hex| {
            let zone = layout.zone_of(hex);
            hex.ring(1)
                .into_iter()
                .find(|&n| layout.zone_of(n) != zone)
                .unwrap()
        };
        let alternate = hexes(8)
            .filter(|&hex| odd(hex) && layout.zone_of(hex) == Some(2))
            .find_map(|hex| {
                let plain =
                    (hex.ring(1).into_iter()).find(|&n| !odd(n) && layout.zone_of(n) == Some(2))?;
                Some((hex, plain))
            })
            .unwrap();
        let (east, west) = (Hex::new(4, 0), Hex::new(-4, 0));
        let borders = [
            border(east, foreign(east)),
            border(west, foreign(west)),
            border(alternate.0, alternate.1),
        ];
        let (mut columns, mut moved) = (0, 0);
        for [bx, bz] in borders {
            for (x, z) in (bx - 16..=bx + 16).flat_map(|x| (bz - 16..=bz + 16).map(move |z| (x, z)))
            {
                let hex = layout.column_hex(x, z);
                let zone = layout.zone_of(hex);
                assert_eq!(ground.zone_at(x, z), zone, "{x} {z}");
                assert_eq!(land.zone_at(x, z), zone, "{x} {z}");
                columns += 1;
                moved += usize::from(hex != layout.warped_cell_at(x as f32 + 0.5, z as f32 + 0.5));
            }
        }
        assert!(moved > 0 && moved < columns, "{moved} of {columns}");
    }

    /// The ground slot (notes/water/plan.md D1b test 5): with f21 2 an odd-odd hex takes its
    /// zone's f20 ground and every other hex the main one; with f21 0, or in a file without
    /// `sub_biomes` (the Everdark, whose shadow_01 has f21 2), every hex the main ground.
    #[test]
    fn an_odd_odd_hex_takes_its_zones_alternate() {
        for hex in hexes(6) {
            let slot = if odd(hex) {
                Slot::Alternate(0)
            } else {
                Slot::Main
            };
            assert_eq!(ground_slot(hex, 2, 1), slot, "{hex:?}");
            assert_eq!(ground_slot(hex, 0, 1), Slot::Main, "{hex:?}");
        }
        let level = ZoneLevel::new(12).unwrap();
        let world = TierWorld::adventure2(synthetic(), level, SEED);
        let (recipe, layout) = (world.recipe().unwrap(), world.layout().unwrap());
        let mut seen = [false; 2];
        for hex in hexes(8) {
            let of = recipe.zone_of_hex(&layout, hex).unwrap();
            let main = recipe.zones[of.host].biome;
            if of.host != 2 {
                assert_eq!((of.ground, of.alt), (main, false), "{hex:?}");
                continue;
            }
            let ground = if odd(hex) { Biome::ShadowStart } else { main };
            let expected = ZoneOf {
                host: 2,
                ground,
                alt: odd(hex),
            };
            assert_eq!(of, expected, "{hex:?}");
            seen[usize::from(odd(hex))] = true;
        }
        assert_eq!(seen, [true, true]);
        let everdark = TierWorld::adventure2(WorldKey::everdark(), level, SEED);
        let (recipe, layout) = (everdark.recipe().unwrap(), everdark.layout().unwrap());
        assert!(hexes(8).all(|hex| !recipe.zone_of_hex(&layout, hex).unwrap().alt));
    }

    /// A file's starts (notes/sky/plan.md U1 tests 1 and 3, on the made-up file): its two fixed
    /// starts in its order, each one's arrival in its site's square, the first the spawn; the
    /// start by the world's age (notes/sky/gap-1-8.md section 4); and a file with two fixed zones
    /// on one hex fails.
    #[test]
    fn a_file_validates_its_starts_and_picks_one_by_age() {
        let level = ZoneLevel::new(12).unwrap();
        let world = TierWorld::adventure2(synthetic(), level, SEED);
        let (recipe, layout) = (world.recipe().unwrap(), world.layout().unwrap());
        recipe.validate().unwrap();
        assert_eq!(recipe.starts(), [Hex::new(4, 0), Hex::new(-4, 0)]);
        let square = |v: f32| (v / 128.0).floor() * 128.0 + 64.5;
        for (index, hex) in recipe.starts().into_iter().enumerate() {
            let [sx, sz] = layout.site(hex);
            assert_eq!(recipe.arrival_of(SEED, index), [square(sx), square(sz)]);
        }
        assert_eq!(recipe.spawn(SEED), recipe.arrival_of(SEED, 0));
        assert_eq!(recipe.spawn_hex(SEED), Hex::new(4, 0));
        let starts = synthetic().file().starts;
        assert_eq!(
            [1.0, 360.0, 1_300.0].map(|age| starts.index(age, 6)),
            [0, 1, 0]
        );
        let text = SYNTHETIC.replace("place: [fixed, -4, 0]", "place: [fixed, 4, 0]");
        let file = Adventure2::parse("synthetic", &text, &Biome::EVERDARK).unwrap();
        let key = WorldKey::of_file(Box::leak(Box::new(file)));
        let twice = Recipe::adventure2(key, level, ADVENTURE2_RECIPE_VERSION).unwrap();
        assert_eq!(
            twice.validate(),
            Err(crate::worlds::RecipeError::Fixed { zone: 1 })
        );
    }
}
