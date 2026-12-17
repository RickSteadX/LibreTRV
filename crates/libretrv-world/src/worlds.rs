//! Adventure worlds of a tier: their zone levels and the recipes trvd makes them from.
//!
//! A tier is a zone level ([`ZoneLevel`]), 0 Novice to 15 Uber 12: the power rank and the Light the
//! atlas asks of a player, the level's name and its recommended levels (FACT, the exe's tables,
//! docs/research/w1-world-change-and-atlas.md section 4). There is one adventure world per tier,
//! made on first need and kept until an admin makes it anew
//! ([`crate::Registry::tier_world`], [`crate::Registry::admin_regenerate`]).
//! A world is its [`TierWorld`], and its [`Recipe`] the official world's of its tier from version 4
//! ([`official`], data/adventure_worlds.yaml: the official grid, the sea ring at 30 and the tier's
//! zone list, OBSERVED), players arriving on a starting hex of its arrival ring drawn by the seed
//! ([`Recipe::spawn_hex`]). The recipes of versions 1 to 3 were trvd's own: the sea's ring from
//! [`EDGE_RING`], the starting region of [`START_OBJECTIVE`] around the origin, and a weighted zone
//! for each of the tier's biomes, every number ours. A change to a built-in recipe
//! takes a new [`RECIPE_VERSION`], and [`Recipe::of`] builds every version a world may hold.
//!
//! The Sky Realm, the Radiant Ruins ([`Realm::Sky`]), is made the same way from its own recipe,
//! the official world's layout and zones ([`Recipe::sky`], OBSERVED), at zone level [`SKY_LEVEL`].
//! So is the tutorial world a new account begins in ([`Realm::Tutorial`], [`Recipe::tutorial`]):
//! the official `$Tutorial` world's seven zones (data/adventure_worlds.yaml `tutorial`, OBSERVED),
//! at zone level 0. The adventure2 worlds, the Shores of the Everdark among them, are made from
//! their files ([`adventure2`], [`Realm::Adventure2`], [`Recipe::adventure2`]).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::LazyLock;

use crate::adventure::BiomeGround;
use crate::adventure::decorations::{Growth, Plant};
use crate::zones::{
    CellSeeds, Hex, Placement, ScenarioSpec, Slot, ZoneLayout, ZoneOf, ZoneRule, ZoneTest,
    ground_slot,
};

pub mod adventure2;
pub mod official;

pub use adventure2::{Adventure2, WorldKey};
pub use official::OfficialZone;

/// A zone level: the tier of an adventure world, 0 (Novice) to 15 (Uber 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ZoneLevel(u8);

/// The power rank each zone level asks for (FACT, the table `FUN_140953a10` reads at
/// `0x141169270`): what a `ZoneRankPowerRank` requirement of the atlas compares the player's with.
const POWER_RANKS: [i64; 16] = [
    0, 60, 100, 160, 250, 400, 550, 700, 900, 1_200, 2_500, 5_000, 10_000, 15_000, 30_000, 42_500,
];

/// The Light each zone level asks for (FACT, the table `FUN_1409539f0` reads at `0x1411692b0`):
/// none to Uber 8, then 100, 2,125, 6,100 and 10,000. The official atlas asks the last three on
/// its items of levels 13 to 15 and the first on its Geode item of level 12 (OBSERVED, 11 copies).
const LIGHT_MINIMUMS: [i64; 16] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 100, 2_125, 6_100, 10_000,
];

/// The lowest zone level whose adventure items ask for their Light (OBSERVED: the official atlas's
/// tier items and other adventure worlds' items ask it from 13; 12's 100 is the Geode item's).
const LIGHT_GATE_FROM: u8 = 13;

/// Each zone level's name, a text key (FACT, the names at `0x1411692f0`).
const NAME_KEYS: [&str; 16] = [
    "$ZoneLevel_Novice",
    "$ZoneLevel_Adept",
    "$ZoneLevel_Elite",
    "$ZoneLevel_Master",
    "$ZoneLevel_Uber_1",
    "$ZoneLevel_Uber_2",
    "$ZoneLevel_Uber_3",
    "$ZoneLevel_Uber_4",
    "$ZoneLevel_Uber_5",
    "$ZoneLevel_Uber_6",
    "$ZoneLevel_Uber_7",
    "$ZoneLevel_Uber_8",
    "$ZoneLevel_Uber_9",
    "$ZoneLevel_Uber_10",
    "$ZoneLevel_Uber_11",
    "$ZoneLevel_Uber_12",
];

/// Each zone level's recommended class levels, as the client shows them (FACT, the strings
/// `FUN_140953a30` returns from `0x1411691f0`; levels 12 and 13 share one, as 14 and 15 do).
const RECOMMENDED_LEVELS: [&str; 16] = [
    "1-3", "4-5", "6-7", "8-9", "10-11", "12-14", "15-17", "18-20", "21-22", "23-24", "25-26",
    "27-28", "29-30", "29-30", "30+", "30+",
];

impl ZoneLevel {
    /// Zone level 0, Novice.
    pub const NOVICE: Self = Self(0);
    /// Zone level 15, Uber 12, the highest.
    pub const MAX: Self = Self(15);

    /// Zone level `level`; `None` past 15.
    #[must_use]
    pub const fn new(level: u8) -> Option<Self> {
        if level <= Self::MAX.0 {
            Some(Self(level))
        } else {
            None
        }
    }

    /// `level` clamped to 0 to 15, as the client clamps a level before it looks one up (FACT,
    /// `FUN_140953970`).
    #[must_use]
    pub fn clamped(level: i64) -> Self {
        Self(u8::try_from(level.clamp(0, i64::from(Self::MAX.0))).unwrap_or(Self::MAX.0))
    }

    /// Every zone level, from Novice up.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..=Self::MAX.0).map(Self)
    }

    /// The level, 0 to 15.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }

    /// The power rank a player needs for the level (FACT, the table `FUN_140953a10` reads).
    #[must_use]
    pub fn power_rank(self) -> i64 {
        POWER_RANKS[usize::from(self.0)]
    }

    /// The Light a player needs for the level (FACT, the table `FUN_1409539f0` reads): 0 below
    /// level 12.
    #[must_use]
    pub fn light_minimum(self) -> i64 {
        LIGHT_MINIMUMS[usize::from(self.0)]
    }

    /// The Light the level's adventure worlds ask for: [`ZoneLevel::light_minimum`] from level 13
    /// up, `None` below (OBSERVED, the official atlas's items).
    #[must_use]
    pub fn light_gate(self) -> Option<i64> {
        (self.0 >= LIGHT_GATE_FROM).then(|| self.light_minimum())
    }

    /// Whether a player of `power_rank` and `light` may enter an adventure world of the level: the
    /// atlas's `ZoneRankPowerRank` requirement of the level passes when the player's power rank
    /// reaches the level's (FACT: `FUN_140859c30` compares the player's power rank,
    /// `FUN_1408146d0`, with the bound `FUN_1408466e0` sets from [`ZoneLevel::power_rank`], by the
    /// comparison `Min`, which that function sets too), and its `Stat` requirement of Light, from
    /// level 13 ([`ZoneLevel::light_gate`]), when the player's Light, the computed stat unrounded,
    /// reaches it (FACT `FUN_1408596a0`, `Min`; WIKI 04.2025: exactly the minimum enters). The atlas draws the lock
    /// by this rule and trvd refuses a join by it ([`crate::Registry::tier_admission`]).
    ///
    /// # Errors
    ///
    /// [`TierRefusal::PowerRank`] when the power rank falls short, else [`TierRefusal::Light`]
    /// when the Light does.
    pub fn admits(self, power_rank: i64, light: f32) -> Result<(), TierRefusal> {
        if power_rank < self.power_rank() {
            return Err(TierRefusal::PowerRank {
                tier: self,
                needs: self.power_rank(),
            });
        }
        match self.light_gate() {
            Some(needs) if light < needs as f32 => Err(TierRefusal::Light { tier: self, needs }),
            _ => Ok(()),
        }
    }

    /// The level's name, a text key such as `$ZoneLevel_Novice` (FACT, the exe's names).
    #[must_use]
    pub fn name_key(self) -> &'static str {
        NAME_KEYS[usize::from(self.0)]
    }

    /// The class levels the client recommends for the level, such as `1-3` (FACT,
    /// the strings `FUN_140953a30` returns).
    #[must_use]
    pub fn recommended_levels(self) -> &'static str {
        RECOMMENDED_LEVELS[usize::from(self.0)]
    }

    /// The lowest class level the level is recommended for: the first number of
    /// [`ZoneLevel::recommended_levels`] ("12-14" gives 12, "30+" 30).
    #[must_use]
    fn lowest_recommended(self) -> u32 {
        let text = self.recommended_levels();
        let digits = text.split(|c: char| !c.is_ascii_digit()).next();
        digits.and_then(|digits| digits.parse().ok()).unwrap_or(1)
    }

    /// The highest zone level whose lowest recommended class level is at or below `class_level`
    /// (progression D7): the zone a class's experience counts at most. Novice for any class.
    #[must_use]
    pub fn highest_for_class(class_level: u32) -> Self {
        let open = Self::all().filter(|zone| zone.lowest_recommended() <= class_level);
        open.last().unwrap_or(Self::NOVICE)
    }

    /// The name of the level's world in the store and for admins: `novice`, `adept`, `elite`,
    /// `master`, `uber-1` to `uber-12` (ours, from [`ZoneLevel::name_key`]).
    #[must_use]
    pub fn world_name(self) -> String {
        let key = self.name_key().trim_start_matches("$ZoneLevel_");
        key.to_ascii_lowercase().replace('_', "-")
    }
}

impl fmt::Display for ZoneLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tier {}", self.0)
    }
}

/// The family word of an official zone's biome path, by the longest prefix of the path's last part
/// (OBSERVED in the captures' zones): [`Biome::name`]'s words.
pub const BIOME_WORDS: &[(&str, &str)] = &[
    ("highlands", "highlands"),
    ("highlands_undead", "undead"),
    ("peacefulhills", "peaceful"),
    ("faewilds", "fae"),
    ("frontier", "frontier"),
    ("tundra", "tundra"),
    ("candy", "candy"),
    ("dragon", "dragon"),
    ("dinosaur", "dino"),
    ("giantlands", "giantlands"),
    ("pirate", "pirate"),
    ("neoncity", "neoncity"),
    ("spires", "spires"),
    ("flood_highlands", "flood_highlands"),
    ("flood_undead", "flood_undead"),
    ("flood_fae", "flood_fae"),
    ("flood_isletreasure", "flood_isletreasure"),
    ("flood_ocean", "flood_ocean"),
    ("flood_dragonlair", "flood_dragonlair"),
    ("shadow_01", "shadow_01"),
    ("shadow_01_groundclutter", "shadow_01_groundclutter"),
    ("flood_ocean_02", "flood_ocean_02"),
    ("flood_ocean_lava_01", "flood_ocean_lava_01"),
];

/// The family word of the official biome path `path` ([`BIOME_WORDS`], the longest prefix of its
/// last part); `None` for a path it lacks.
#[must_use]
pub fn official_biome_word(path: &str) -> Option<&'static str> {
    let last = path.rsplit('/').next().unwrap_or(path);
    BIOME_WORDS
        .iter()
        .filter(|(prefix, _)| last.starts_with(prefix))
        .max_by_key(|(prefix, _)| prefix.len())
        .map(|&(_, word)| word)
}

/// A biome of trvd's adventure worlds. Its names and assets are the game's: the zone name key in
/// the install's language table (`languages/en/objective.binfab`), a lighting and a weather prefab
/// of the install (FACT, research/w3-world-data-and-content.md section 2), its map sprite and music
/// (FACT, the exe's tables) and its map colour (OBSERVED, the official zones'). Which lighting and
/// weather go with which, and what grows there, are ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "lowercase")] // its name, as data/*.yaml give it
pub enum Biome {
    /// The sea around the land.
    Sea,
    /// Medieval Highlands.
    Highlands,
    /// Peaceful Hills.
    Peaceful,
    /// Cursed Vale.
    Undead,
    /// Fae Forest.
    Fae,
    /// Desert Frontier.
    Frontier,
    /// Permafrost.
    Tundra,
    /// Candoria.
    Candy,
    /// Dragonfire Peaks.
    Dragon,
    /// Radiant Ruins.
    Radiant,
    /// Saurian Swamp.
    Dino,
    /// Sundered Uplands: an upper level over a lower one, its sub-biome (docs/worldgen.md section
    /// 6).
    Giantlands,
    /// The Treasure Isles, `biome/pirate01` (the map's "The Lost Isles"): an ocean of small
    /// islands (OBSERVED, the adventure worlds' capture).
    #[serde(rename = "pirate")]
    Isles,
    /// The Forbidden Spires, `biome/spires01` and `biome/spires02` (Ancient Heights and Restless
    /// Range).
    Spires,
    /// Neon City, `biome/neoncity01`, its Data Spires and Luminopolis zones.
    #[serde(rename = "neoncity")]
    NeonCity,
    /// The Sky Realm's islands, `biome/radiant01` (OBSERVED, the Radiant Ruins capture): the
    /// floating islands and the arrival's hex. Radiant Ruins land ([`Biome::Radiant`]) stays the
    /// adventure worlds'.
    #[serde(rename = "radiant01")]
    RadiantIslands,
    /// The Sky Realm's big island, `biome/radiant_bigisland` (OBSERVED, as [`Biome::RadiantIslands`]).
    #[serde(rename = "radiant_bigisland")]
    RadiantBigIsland,
    /// The Shores of the Everdark's starting plateau, `biome/adventure2/shadow/shadow_01_groundclutter`
    /// (OBSERVED, c1101b; data/adventure2/everdark.yaml): only its file holds it
    /// ([`Recipe::adventure2`]).
    #[serde(rename = "shadow_01_groundclutter")]
    ShadowStart,
    /// The Everdark's land of three flats, `biome/adventure2/shadow/shadow_01` (as
    /// [`Biome::ShadowStart`]).
    #[serde(rename = "shadow_01")]
    Shadow,
    /// The Everdark's sea, `biome/adventure2/flood/flood_ocean_02` (as [`Biome::ShadowStart`]).
    #[serde(rename = "flood_ocean_02")]
    ShadowSea,
    /// The Everdark's lava ring, `biome/adventure2/flood/flood_ocean_lava_01` (as
    /// [`Biome::ShadowStart`]; never in a capture's view).
    #[serde(rename = "flood_ocean_lava_01")]
    ShadowLava,
    /// The Drowned World's open sea, `biome/adventure2/flood/flood_ocean_01` (its start and Open
    /// Seas zones; data/adventure2/drowned.yaml): only its file holds the Drowned World's biomes
    /// ([`Biome::DROWNED`]).
    #[serde(rename = "flood_ocean")]
    FloodOcean,
    /// The Drowned World's Leafy Archipelago, `flood_highlands_01`, its shallow ground
    /// `flood_highlands_shallow_01` a row of the same biome.
    #[serde(rename = "flood_highlands")]
    FloodHighlands,
    /// The Drowned World's Haunted Isles, `flood_undead_01` and its shallow ground.
    #[serde(rename = "flood_undead")]
    FloodUndead,
    /// The Drowned World's Magical Atoll, `flood_fae_01` and its shallow ground.
    #[serde(rename = "flood_fae")]
    FloodFae,
    /// The Drowned World's Treasure Isles, `flood_isletreasure`.
    #[serde(rename = "flood_isletreasure")]
    FloodIsles,
    /// The Drowned World's two lair zones, `flood_dragonlair` (Flakbeard's and the sea dragon's).
    #[serde(rename = "flood_dragonlair")]
    FloodDragonlair,
    /// The Drowned World's Sea of Regret, `biome/endoftheworld` there as in the adventure worlds,
    /// whose path stays [`Biome::Sea`]'s: its file names this biome.
    #[serde(rename = "flood_regret")]
    FloodRegret,
    /// The Cursed Skylands' highland big island, `islands_highlands_bigisland_01` (its three
    /// highland starts and the highland zones' alternate; data/adventure2/skylands.yaml): only
    /// its file holds the Skylands' own biomes ([`Biome::SKYLANDS`]), none of them a family word
    /// ([`BIOME_WORDS`]), so no prime biome's row reaches a Skylands zone.
    #[serde(rename = "islands_highlands_bigisland_01")]
    IslandsHighlandsBig,
    /// The Skylands' High Lands, `islands_highlands_01` (as [`Biome::IslandsHighlandsBig`]).
    #[serde(rename = "islands_highlands_01")]
    IslandsHighlands,
    /// The Skylands' High Lands of lakes, `islands_highlands_islandlakes_01`.
    #[serde(rename = "islands_highlands_islandlakes_01")]
    IslandsLakes,
    /// The Skylands' undead big island, `islands_undead_bigisland_01` (its three undead starts and
    /// the undead zones' alternate).
    #[serde(rename = "islands_undead_bigisland_01")]
    IslandsUndeadBig,
    /// The Skylands' Fractured Land, `islands_undead_01`.
    #[serde(rename = "islands_undead_01")]
    IslandsUndead,
    /// The Skylands' Cursed Islands, `islands_undead_small_01`.
    #[serde(rename = "islands_undead_small_01")]
    IslandsUndeadSmall,
    /// The Skylands' Abyss past ring 16, `biome/empty`: no ground.
    Empty,
}

impl Biome {
    /// Every biome.
    pub const ALL: [Self; 35] = [
        Self::Sea,
        Self::Highlands,
        Self::Peaceful,
        Self::Undead,
        Self::Fae,
        Self::Frontier,
        Self::Tundra,
        Self::Candy,
        Self::Dragon,
        Self::Radiant,
        Self::Dino,
        Self::Giantlands,
        Self::Isles,
        Self::Spires,
        Self::NeonCity,
        Self::RadiantIslands,
        Self::RadiantBigIsland,
        Self::ShadowStart,
        Self::Shadow,
        Self::ShadowSea,
        Self::ShadowLava,
        Self::FloodOcean,
        Self::FloodHighlands,
        Self::FloodUndead,
        Self::FloodFae,
        Self::FloodIsles,
        Self::FloodDragonlair,
        Self::FloodRegret,
        Self::IslandsHighlandsBig,
        Self::IslandsHighlands,
        Self::IslandsLakes,
        Self::IslandsUndeadBig,
        Self::IslandsUndead,
        Self::IslandsUndeadSmall,
        Self::Empty,
    ];

    /// The Shores of the Everdark's biomes, which only its file holds ([`adventure2`]).
    pub const EVERDARK: [Self; 4] = [
        Self::ShadowStart,
        Self::Shadow,
        Self::ShadowSea,
        Self::ShadowLava,
    ];

    /// Whether it is one of the Everdark's biomes ([`Biome::EVERDARK`]).
    #[must_use]
    pub fn is_everdark(self) -> bool {
        Self::EVERDARK.contains(&self)
    }

    /// The Drowned World's biomes, which only its file holds ([`adventure2`]).
    pub const DROWNED: [Self; 7] = [
        Self::FloodOcean,
        Self::FloodHighlands,
        Self::FloodUndead,
        Self::FloodFae,
        Self::FloodIsles,
        Self::FloodDragonlair,
        Self::FloodRegret,
    ];

    /// The Cursed Skylands' biomes, which only its file holds ([`adventure2`]), and the Sky
    /// Realm's two its Radiant Ruins zones name.
    pub const SKYLANDS: [Self; 9] = [
        Self::IslandsHighlandsBig,
        Self::IslandsHighlands,
        Self::IslandsLakes,
        Self::IslandsUndeadBig,
        Self::IslandsUndead,
        Self::IslandsUndeadSmall,
        Self::Empty,
        Self::RadiantBigIsland,
        Self::RadiantIslands,
    ];

    /// Whether only an adventure2 file holds it ([`Biome::EVERDARK`], [`Biome::DROWNED`], the
    /// Skylands' own): its zones show their file's looks and stand on their file's ground.
    #[must_use]
    pub fn is_adventure2(self) -> bool {
        Self::EVERDARK.contains(&self)
            || Self::DROWNED.contains(&self)
            || Self::SKYLANDS.contains(&self) && !self.is_sky()
    }

    /// The Sky Realm's biomes, which only its recipe holds ([`Recipe::sky`]).
    pub const SKY: [Self; 2] = [Self::RadiantIslands, Self::RadiantBigIsland];

    /// Whether it is one of the Sky Realm's biomes ([`Biome::SKY`]).
    #[must_use]
    pub fn is_sky(self) -> bool {
        Self::SKY.contains(&self)
    }

    /// A short name, for zone keys and logs: its official paths' family word ([`BIOME_WORDS`]),
    /// a Sky Realm biome's its official path's.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Sea => "sea",
            Self::Highlands => "highlands",
            Self::Peaceful => "peaceful",
            Self::Undead => "undead",
            Self::Fae => "fae",
            Self::Frontier => "frontier",
            Self::Tundra => "tundra",
            Self::Candy => "candy",
            Self::Dragon => "dragon",
            Self::Radiant => "radiant",
            Self::Dino => "dino",
            Self::Giantlands => "giantlands",
            Self::Isles => "pirate",
            Self::Spires => "spires",
            Self::NeonCity => "neoncity",
            Self::RadiantIslands => "radiant01",
            Self::RadiantBigIsland => "radiant_bigisland",
            Self::ShadowStart => "shadow_01_groundclutter",
            Self::Shadow => "shadow_01",
            Self::ShadowSea => "flood_ocean_02",
            Self::ShadowLava => "flood_ocean_lava_01",
            Self::FloodOcean => "flood_ocean",
            Self::FloodHighlands => "flood_highlands",
            Self::FloodUndead => "flood_undead",
            Self::FloodFae => "flood_fae",
            Self::FloodIsles => "flood_isletreasure",
            Self::FloodDragonlair => "flood_dragonlair",
            Self::FloodRegret => "flood_regret",
            Self::IslandsHighlandsBig => "islands_highlands_bigisland_01",
            Self::IslandsHighlands => "islands_highlands_01",
            Self::IslandsLakes => "islands_highlands_islandlakes_01",
            Self::IslandsUndeadBig => "islands_undead_bigisland_01",
            Self::IslandsUndead => "islands_undead_01",
            Self::IslandsUndeadSmall => "islands_undead_small_01",
            Self::Empty => "empty",
        }
    }

    /// The biome an official biome path names (`biome/highlands01`, `biome/faewilds_tombs`), by
    /// its family word ([`official_biome_word`]) taken as a [`Biome::name`]; `None` for a word
    /// trvd has no biome of or a path it lacks.
    #[must_use]
    pub fn of_official_path(path: &str) -> Option<Self> {
        let word = official_biome_word(path)?;
        Self::ALL.into_iter().find(|biome| biome.name() == word)
    }

    /// Its row of data/biomes.yaml's `worldgen`, the `default` row's values where its own leaves
    /// them out, a block's keys one by one.
    ///
    /// # Panics
    ///
    /// Never: every biome's row is read by the tests.
    #[must_use]
    pub fn row(self) -> &'static BiomeGen {
        // Each biome's row sits at its place in [`Biome::ALL`], which is its declaration order.
        const _: () = {
            let mut at = 0;
            while at < Biome::ALL.len() {
                assert!(Biome::ALL[at] as usize == at);
                at += 1;
            }
        };
        &rows().biomes[self as usize]
    }
}

/// data/biomes.yaml's `worldgen` rows, read ([`rows`]).
struct Rows {
    /// Each biome's, in [`Biome::ALL`]'s order.
    biomes: Vec<BiomeGen>,
    /// Each biome path's, by its path's last part, with its family's biome.
    paths: BTreeMap<String, (Biome, BiomeGen)>,
}

/// data/biomes.yaml's `worldgen` rows: each biome's over the `default` row, and each biome
/// path's (a key naming no biome: `dinosaur_forest_01`) over its family's biome's, a block's keys
/// one by one at every depth.
fn rows() -> &'static Rows {
    static ROWS: LazyLock<Rows> = LazyLock::new(|| {
        use serde_norway::{Mapping, Value};
        #[derive(serde::Deserialize)]
        struct File {
            worldgen: BTreeMap<String, Mapping>,
        }
        /// `row` with what `under` holds that it leaves out, block by block.
        fn over(mut row: Mapping, under: &Mapping) -> Mapping {
            for (key, value) in under {
                match (row.get_mut(key), value) {
                    (None, _) => {
                        row.insert(key.clone(), value.clone());
                    }
                    (Some(Value::Mapping(held)), Value::Mapping(value)) => {
                        *held = over(std::mem::take(held), value);
                    }
                    (Some(_), _) => {}
                }
            }
            row
        }
        let read = |name: &str, row: Mapping| -> BiomeGen {
            serde_norway::from_value(Value::Mapping(row))
                .unwrap_or_else(|error| panic!("biomes.yaml: {name}: {error}"))
        };
        let file: File = serde_norway::from_str(crate::data::BIOMES_YAML).expect("biomes.yaml");
        let default = &file.worldgen["default"];
        let own = |biome: Biome| over(file.worldgen[biome.name()].clone(), default);
        let biomes = Biome::ALL
            .map(|biome| read(biome.name(), own(biome)))
            .to_vec();
        let mut paths = BTreeMap::new();
        for (key, row) in &file.worldgen {
            if key == "default" || Biome::ALL.iter().any(|biome| biome.name() == key) {
                continue;
            }
            let family = Biome::of_official_path(key)
                .unwrap_or_else(|| panic!("biomes.yaml: {key} is no biome and no biome's path"));
            let row = read(key, over(row.clone(), &own(family)));
            paths.insert(key.clone(), (family, row));
        }
        Rows { biomes, paths }
    });
    &ROWS
}

impl BiomeGen {
    /// The row of data/biomes.yaml's `worldgen` for the official biome path `path`
    /// (`biome/dinosaur_forest_01`): its own, by the path's last part, where the official ground
    /// of the path differs from its family's (docs/worldgen.md section 6), with its biome; `None`
    /// for a path that has none, which takes its biome's.
    #[must_use]
    pub fn of_path(path: &str) -> Option<(Biome, &'static BiomeGen)> {
        let last = path.rsplit('/').next().unwrap_or(path);
        rows().paths.get(last).map(|(biome, row)| (*biome, row))
    }

    /// Every biome path's row ([`BiomeGen::of_path`]), by its key.
    pub fn paths() -> impl Iterator<Item = (&'static str, Biome, &'static BiomeGen)> {
        (rows().paths.iter()).map(|(key, (biome, row))| (key.as_str(), *biome, row))
    }
}

/// A biome's row of data/biomes.yaml's `worldgen` ([`Biome::row`]): what the client shows of its
/// zones, its ground, what grows there and what lies under it. Each value's source is the comment
/// beside it there.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BiomeGen {
    /// What the client shows of its zones.
    pub look: ZoneLook,
    /// Whether its ground has two levels, one over the other: the map then draws its zones'
    /// dungeons with a marker per level (f29).
    pub two_levels: bool,
    /// Its ground.
    pub ground: BiomeGround,
    /// Its plants ([`crate::adventure::decorations`]).
    pub plants: Vec<Plant>,
    /// What grows there ([`crate::adventure::decorations`]).
    pub growth: Growth,
    /// How wide its caves run: the radius of its tunnels in the fields' units, 0 for none.
    pub caves: f64,
    /// The ore layers of a zone of trvd's own recipes (data/ore_layers.yaml,
    /// [`crate::adventure::ore`]); an official zone's own layers name its ore.
    pub ore: Vec<String>,
    /// A Sky Realm biome's natural ground ([`crate::adventure::sky::land`]); `None` elsewhere.
    #[serde(default)]
    pub sky: Option<crate::adventure::sky::land::SkyLand>,
}

/// What the client shows of a biome's zones ([`BiomeGen::look`]).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneLook {
    /// The zone name the map shows (f0), an `$Objective_*` key of the install's language table.
    pub objective: String,
    /// The zone's lighting (f6), a `prefabs/zonelighting` prefab.
    pub lighting: String,
    /// The zone's weather (f15), a `prefabs/zonefx` prefab, or none.
    pub weather: Option<String>,
    /// The zone's colour on the map (f11), as `0xRRGGBBAA`.
    pub colour: u32,
    /// The zone's sprite on the map (f13), a `KWorldMapSpriteType`.
    pub sprite: i32,
    /// The zone's music (f5), a state of the exe's music table.
    pub music: String,
    /// The zone's clouds (f18), a `prefabs/zoneclouds` prefab, or none (left out).
    #[serde(default)]
    pub clouds: Option<String>,
}

impl fmt::Display for Biome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The newest version of the built-in recipes, the one a world of a tier is made with: 4, the
/// official worlds' ([`official`]).
pub const RECIPE_VERSION: u32 = 4;

/// Salt of the arrival hex's draw ([`Recipe::spawn_hex`], ours).
const ARRIVAL_SALT: u64 = 0xA5_5171_0000_0008;

/// The ring of hexes from which the sea takes every hex outward in trvd's own recipes (versions 1
/// to 3): the world's edge (ours).
pub const EDGE_RING: i32 = 9;

/// The rings of trvd's own recipes' starting region around the origin's hex (ours): the hex and
/// its six neighbours.
pub const START_RINGS: i32 = 1;

/// The starting zone's name in trvd's own recipes, an `$Objective_*` key of the install
/// ("Journey's Beginning"; FACT, the key; the choice ours).
pub const START_OBJECTIVE: &str = "$Objective_JourneysBeginning";

/// The starting zone's tags in trvd's own recipes (OBSERVED, the tags an official Novice starting
/// zone carries, research/w2-zone-layout-and-map.md section 2).
const START_TAGS: [&str; 2] = [official::STARTING_TAG, "peaceful"];

/// The hex size of trvd's own recipes' grid, and the club worlds', in blocks, x and z (ours).
pub(crate) const HEX_SIZE: [f32; 2] = [128.0, 128.0];

/// The jitter factor of its cells' sites (ours).
const JITTER_FACTOR: f32 = 0.8;

/// The scale of its weighted zones' noise (ours).
pub(crate) const NOISE_SCALE: [f32; 2] = [256.0, 256.0];

/// A biome zone's weight (ours: the tier's biomes alike; from version 2 the first and the last
/// take one less and one more, [`Recipe::of`]).
const BIOME_WEIGHT: i32 = 2;

/// The tier's biomes in the recipes of version 3, in the order a recipe lists them (ours): those
/// of version 2 but the radiant ruins, which belong to the Radiant Ruins world alone.
fn biomes_of_version_3(tier: ZoneLevel) -> &'static [Biome] {
    use Biome as B;
    match tier.get() {
        0..=2 => biomes_of_version_1(tier),
        3 => &[B::Frontier, B::Tundra, B::Candy, B::Dragon, B::Dino],
        4..=11 => &[
            B::Highlands,
            B::Undead,
            B::Fae,
            B::Frontier,
            B::Tundra,
            B::Candy,
            B::Dragon,
            B::Dino,
        ],
        _ => &[
            B::Highlands,
            B::Undead,
            B::Fae,
            B::Frontier,
            B::Tundra,
            B::Candy,
            B::Dragon,
            B::Dino,
            B::Giantlands,
        ],
    }
}

/// The tier's biomes in the recipes of version 2: the classic four at Novice; each tier after
/// Master every land biome but the peaceful hills, whose ground the starting region keeps; and
/// from Uber 9 (tier 12) the two-level biome too, as the official Uber 9 world of a capture
/// holds it (OBSERVED, the only world read that does).
fn biomes_of_version_2(tier: ZoneLevel) -> &'static [Biome] {
    use Biome as B;
    match tier.get() {
        12.. => &[
            B::Highlands,
            B::Undead,
            B::Fae,
            B::Frontier,
            B::Tundra,
            B::Candy,
            B::Dragon,
            B::Radiant,
            B::Dino,
            B::Giantlands,
        ],
        _ => biomes_of_version_1(tier),
    }
}

/// The tier's biomes in the recipes of version 1.
fn biomes_of_version_1(tier: ZoneLevel) -> &'static [Biome] {
    use Biome as B;
    match tier.get() {
        0 => &[B::Highlands, B::Peaceful, B::Undead, B::Fae],
        1 => &[B::Highlands, B::Undead, B::Fae, B::Frontier, B::Tundra],
        2 => &[B::Fae, B::Frontier, B::Tundra, B::Candy, B::Dragon],
        3 => &[
            B::Frontier,
            B::Tundra,
            B::Candy,
            B::Dragon,
            B::Radiant,
            B::Dino,
        ],
        _ => &[
            B::Highlands,
            B::Undead,
            B::Fae,
            B::Frontier,
            B::Tundra,
            B::Candy,
            B::Dragon,
            B::Radiant,
            B::Dino,
        ],
    }
}

/// The starting region's hexes: the spawn's and those within [`START_RINGS`] of it.
fn start_region() -> impl Iterator<Item = Hex> {
    std::iter::once(Hex::ORIGIN)
        .chain((1..=START_RINGS.unsigned_abs()).flat_map(|n| Hex::ORIGIN.ring(n)))
}

/// What a zone of a recipe is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZoneRole {
    /// The sea from the edge ring outward.
    Edge,
    /// A starting zone: a fixed hex of an official world's starting zones, or of trvd's own
    /// recipes' starting region.
    Start,
    /// Any other zone: a biome's, weighted or a ring.
    Biome,
}

/// One zone of a recipe: its placement and what the client shows of it.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneRecipe {
    /// What the zone is.
    pub role: ZoneRole,
    /// Its placement (scenario zone f3, f4, f19).
    pub rule: ZoneRule,
    /// Its biome: its ground, mobs and growth, and, in trvd's own recipes, what the client shows.
    pub biome: Biome,
    /// Its name, an `$Objective_*` key (f0): an official zone's own, else the biome's, or
    /// [`START_OBJECTIVE`].
    pub name: &'static str,
    /// Its tags (f17).
    pub tags: Vec<&'static str>,
    /// Its own zone level (f2): the recipe's tier, as every zone of an official world of a tier
    /// holds it (OBSERVED, research/w2-zone-layout-and-map.md section 7).
    pub level: ZoneLevel,
    /// The official zone it copies ([`official`], the Sky Realm's [`SKY_ZONES`]); `None` for a zone
    /// of trvd's own recipes, which leaves the fields it holds beyond the rest at the client's
    /// defaults. What the client does with f8, f9, f10, f22 and f26 is UNKNOWN, so they go as the
    /// official server sent them.
    pub official: Option<&'static OfficialZone>,
    /// Its generation layers (f9): the official zone's, with the live events' swaps
    /// ([`Recipe::with_events`]).
    pub layers: Vec<&'static str>,
    /// What a live event appends to its key ([`Recipe::with_events`]), or nothing.
    pub key_suffix: &'static str,
    /// Its dungeon list (f8), or empty: the official zone's, an adventure2 file's event list
    /// where its world was made during that event ([`Recipe::made_during`]).
    pub dungeon_list: &'static str,
}

impl ZoneRecipe {
    /// A zone of trvd's own recipes, or of the Sky Realm's when `official` is given.
    fn new(
        (role, rule, biome): (ZoneRole, ZoneRule, Biome),
        name: &'static str,
        tags: &[&'static str],
        level: ZoneLevel,
        official: Option<&'static OfficialZone>,
    ) -> Self {
        Self {
            role,
            rule,
            biome,
            name,
            tags: tags.to_vec(),
            level,
            official,
            layers: (official.into_iter())
                .flat_map(|official| official.layers.iter().map(String::as_str))
                .collect(),
            key_suffix: "",
            dungeon_list: official.map_or("", |official| official.dungeon_list.as_str()),
        }
    }

    /// Its row of data/biomes.yaml's `worldgen`: its ground, what grows there and its caves; an
    /// official zone's path's where it has one ([`BiomeGen::of_path`]), else its biome's.
    #[must_use]
    pub fn row(&self) -> &'static BiomeGen {
        self.path_row()
            .map_or_else(|| self.biome.row(), |(_, row)| row)
    }

    /// Its row's name, which seeds its noises: its path's last part where its path has a row,
    /// else its biome's name.
    #[must_use]
    pub fn row_name(&self) -> &str {
        match self.path_row() {
            Some((path, _)) => path,
            None => self.biome.name(),
        }
    }

    /// Its official path's row and its key, if it has one.
    fn path_row(&self) -> Option<(&'static str, &'static BiomeGen)> {
        let official = self.official?;
        let last = official.path.rsplit('/').next()?;
        let (key, (biome, row)) = rows().paths.get_key_value(last)?;
        (*biome == self.biome).then_some((key.as_str(), row))
    }

    /// What the client shows of the zone: an official zone's own look, else its biome's.
    #[must_use]
    pub fn look(&self) -> &'static ZoneLook {
        match self.official {
            Some(official) => &official.look,
            None => &self.biome.row().look,
        }
    }

    /// Whether the map labels and marks the zone (f14): an official zone's own flag; every other
    /// zone of a recipe but the sea at its edge, as the official sea zones are not (OBSERVED).
    #[must_use]
    pub fn on_map(&self) -> bool {
        match self.official {
            Some(official) => official.on_map,
            None => self.role != ZoneRole::Edge,
        }
    }

    /// Whether the map draws the zone's dungeons with a marker per level (f29): an official
    /// zone's own flag, else its biome's.
    #[must_use]
    pub fn two_levels(&self) -> bool {
        self.official
            .map_or(self.biome.row().two_levels, |official| official.two_levels)
    }

    /// The zone's biome path (f1), which the client only prints (FACT, its `getbiome` debug
    /// command): an official zone's own, else `biome/<name>` (ours).
    #[must_use]
    pub fn biome_path(&self) -> String {
        match self.official {
            Some(official) => official.path.clone(),
            None => format!("biome/{}", self.biome),
        }
    }

    /// The zone's key (f24): an official zone's own, with what a live event appends;
    /// `adventure/<biome>`, `adventure/start` for the starting zone (ours, in the official form).
    #[must_use]
    pub fn key(&self) -> String {
        if let Some(official) = self.official {
            return format!("{}{}", official.key, self.key_suffix);
        }
        match self.role {
            ZoneRole::Start => "adventure/start".to_owned(),
            ZoneRole::Edge | ZoneRole::Biome => format!("adventure/{}", self.biome),
        }
    }

    /// The word of its pads where its dungeon list stands a spawn shrine or points of interest
    /// ([`ZoneRecipe::stands`], [`crate::adventure::shrines`]); `None` for a zone of trvd's own
    /// recipes.
    #[must_use]
    pub fn outpost(&self) -> Option<&'static str> {
        match self.stands()? {
            crate::data::ListUse::Spawn(word) | crate::data::ListUse::Targets(word) => Some(word),
            _ => None,
        }
    }

    /// What data/kits.yaml stands for its dungeon list ([`ZoneRecipe::dungeon_list`], the event's
    /// where its world was made during one); `None` for a zone of trvd's own recipes or one
    /// without a list. An adventure2 file's own rows come first where its world reads them
    /// ([`official::KitList::of`]).
    #[must_use]
    pub fn stands(&self) -> Option<&'static crate::data::ListUse> {
        self.official?;
        crate::data::KitData::builtin()
            .spawn_shrines
            .list(self.dungeon_list)
    }
}

/// Why a player may not enter the adventure world of a tier ([`crate::Registry::tier_admission`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TierRefusal {
    /// The player is in no world, so its power rank and Light are not known.
    #[error("the player is in no world")]
    NotInWorld,
    /// The player's power rank falls short of the tier's ([`ZoneLevel::admits`]).
    #[error("{tier} asks for a power rank of {needs}")]
    PowerRank {
        /// The tier.
        tier: ZoneLevel,
        /// The power rank it asks for.
        needs: i64,
    },
    /// The player's Light falls short of the tier's ([`ZoneLevel::light_gate`]).
    #[error("{tier} asks for a Light of {needs}")]
    Light {
        /// The tier.
        tier: ZoneLevel,
        /// The Light it asks for.
        needs: i64,
    },
}

/// Why a recipe cannot make a world.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RecipeError {
    /// No built-in recipe has this version.
    #[error("no built-in recipe of version {version} for {tier}")]
    UnknownVersion {
        /// The tier.
        tier: ZoneLevel,
        /// The version asked for.
        version: u32,
    },
    /// The grid's size, jitter or noise scale is not a positive finite number.
    #[error("the recipe's grid is not positive and finite")]
    Grid,
    /// The recipe has not exactly one sea ring zone, the edge, past every other zone's ring,
    /// fixed hex and least distance.
    #[error("the recipe's edge is not one sea ring past its land")]
    Edge,
    /// A starting zone is not a fixed hex or a fixed hex not a starting zone; trvd's own recipes:
    /// the starting region is not the origin's hex and its neighbours; the official ones: no
    /// starting hex lies on the arrival ring.
    #[error("the starting zones are not fixed hexes around the arrival")]
    Start,
    /// Two fixed zones take one hex.
    #[error("zone {zone} takes a hex another fixed zone takes")]
    Fixed {
        /// The zone's index.
        zone: usize,
    },
    /// A weighted zone without a positive weight, or one placed inside trvd's own starting
    /// region.
    #[error("zone {zone} has no positive weight or lies inside the starting region")]
    Weight {
        /// The zone's index.
        zone: usize,
    },
    /// No zone takes the hexes at this distance from the origin.
    #[error("no zone takes the hexes {distance} from the origin")]
    Gap {
        /// The hex distance.
        distance: i32,
    },
    /// A zone's name, lighting or weather is not of its kind of key or path, or its level is
    /// not the recipe's.
    #[error("zone {zone} names an asset or level of the wrong kind")]
    Asset {
        /// The zone's index.
        zone: usize,
    },
    /// The recipe has a zone the client lays out by a placement trvd does not use.
    #[error("zone {zone} has a placement recipes do not use")]
    Placement {
        /// The zone's index.
        zone: usize,
    },
}

/// A recipe for an adventure world of a tier: the hex grid and the zones, in the order the
/// client's layout takes them (ours, module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    /// Which world it makes.
    pub realm: Realm,
    /// The version the recipe is of.
    pub version: u32,
    /// The tier.
    pub tier: ZoneLevel,
    /// The hex size in blocks, x and z (scenario f5).
    pub hex_size: [f32; 2],
    /// The jitter factor of the cells' sites (scenario f12).
    pub jitter_factor: f32,
    /// The scale of the weighted zones' noise (scenario f7).
    pub noise_scale: [f32; 2],
    /// Whether ring zones share a ring by a random draw (scenario f3).
    pub ring_random: bool,
    /// The zones (scenario f2).
    pub zones: Vec<ZoneRecipe>,
    /// The ring whose starting hexes players arrive on, one drawn by the world's seed
    /// ([`Recipe::spawn_hex`]); `None` for trvd's own recipes, whose players arrive at the origin.
    pub arrival_ring: Option<i32>,
    /// How its hexes' seeds are made (world definition f13): [`CellSeeds::Integer`], as in every
    /// official adventure world (research/w2-zone-layout-and-map.md section 2); a club's world's
    /// recipe the official club worlds' [`CellSeeds::Float`] ([`crate::club_world`]).
    pub cell_seeds: CellSeeds,
}

impl Recipe {
    /// The built-in recipe of `version` for `tier`.
    ///
    /// # Errors
    ///
    /// [`RecipeError::UnknownVersion`] for a version no built-in recipe has.
    pub fn of(tier: ZoneLevel, version: u32) -> Result<Self, RecipeError> {
        match version {
            1 => Ok(Self::made(tier, 1, biomes_of_version_1(tier))),
            2 => Ok(Self::made(tier, 2, biomes_of_version_2(tier))),
            3 => Ok(Self::made(tier, 3, biomes_of_version_3(tier))),
            4 => Ok(Self::official(tier, 4)),
            _ => Err(RecipeError::UnknownVersion { tier, version }),
        }
    }

    /// The newest built-in recipe for `tier` ([`RECIPE_VERSION`]).
    #[must_use]
    pub fn newest(tier: ZoneLevel) -> Self {
        Self::official(tier, RECIPE_VERSION)
    }

    /// The official world's recipe for `tier` ([`official`]): its grid and its zone list, each
    /// zone its template's; a zone tagged [`official::STARTING_TAG`] a starting zone, the
    /// outermost ring zone the edge, every other zone a biome's.
    fn official(tier: ZoneLevel, version: u32) -> Self {
        let data = official::AdventureWorlds::builtin();
        let edge = (data.zones(tier))
            .filter(|(_, rule)| rule.placement == Placement::Ring)
            .map(|(_, rule)| rule.b)
            .max();
        let zones = data.zones(tier).map(|(template, rule)| {
            let role = if template.is_start() {
                ZoneRole::Start
            } else if rule.placement == Placement::Ring && Some(rule.b) == edge {
                ZoneRole::Edge
            } else {
                ZoneRole::Biome
            };
            let tags: Vec<&'static str> = template.tags.iter().map(String::as_str).collect();
            let name = template.look.objective.as_str();
            ZoneRecipe::new(
                (role, rule, template.biome),
                name,
                &tags,
                tier,
                Some(template),
            )
        });
        let grid = &data.grid;
        Self {
            realm: Realm::Adventure,
            version,
            tier,
            hex_size: grid.hex_size,
            jitter_factor: grid.jitter_factor,
            noise_scale: grid.noise_scale,
            ring_random: grid.ring_random,
            zones: zones.collect(),
            arrival_ring: Some(grid.arrival_ring),
            cell_seeds: CellSeeds::Integer,
        }
    }

    /// The recipe with the events of `live` trvd knows (data/adventure_worlds.yaml `events`) in
    /// force: each, in the data's order, swaps its layers in the zones it changes and appends its
    /// key to theirs. An adventure2 world's events are those of its making instead
    /// ([`Recipe::made_during`]).
    #[must_use]
    pub fn with_events(mut self, live: &[String]) -> Self {
        if self.file().is_some() {
            return self;
        }
        let events = official::AdventureWorlds::builtin().live(live);
        for zone in &mut self.zones {
            let Some(template) = zone.official else {
                continue;
            };
            for event in &events {
                if !event.zones.is_empty() && !event.zones.contains(&template.key) {
                    continue;
                }
                let swapped = zone
                    .layers
                    .iter()
                    .filter_map(|&layer| match event.swap.get(layer) {
                        Some(to) => to.as_deref(),
                        None => Some(layer),
                    });
                zone.layers = swapped.collect();
                if !event.key.is_empty() {
                    zone.key_suffix = event.key.as_str();
                }
            }
        }
        self
    }

    /// The recipe of `version` for `tier` with the biomes `biomes`: the sea from ring
    /// [`EDGE_RING`] outward, the starting region's seven hexes, and one weighted zone for each
    /// biome, from the first ring past the region. The versions differ in their biomes and, from
    /// version 2, their weights.
    fn made(tier: ZoneLevel, version: u32, biomes: &[Biome]) -> Self {
        let zone = |role, rule, biome: Biome, name, tags: &[&'static str]| {
            ZoneRecipe::new((role, rule, biome), name, tags, tier, None)
        };
        let mut zones = vec![zone(
            ZoneRole::Edge,
            ZoneRule::new(Placement::Ring, EDGE_RING, EDGE_RING),
            Biome::Sea,
            Biome::Sea.row().look.objective.as_str(),
            &[][..],
        )];
        for hex in start_region() {
            zones.push(zone(
                ZoneRole::Start,
                ZoneRule::new(Placement::Fixed, hex.q, hex.r),
                Biome::Peaceful,
                START_OBJECTIVE,
                &START_TAGS[..],
            ));
        }
        for (index, &biome) in biomes.iter().enumerate() {
            // From version 2 the weights make up for the client's walk, which gives the first
            // weighted zone one value more than its weight and the last one value less (FACT,
            // research/w2-zone-layout-and-map.md section 3): every biome then takes as much.
            let weight = match version {
                1 => BIOME_WEIGHT,
                _ if biomes.len() < 2 => BIOME_WEIGHT,
                _ if index == 0 => BIOME_WEIGHT - 1,
                _ if index + 1 == biomes.len() => BIOME_WEIGHT + 1,
                _ => BIOME_WEIGHT,
            };
            zones.push(zone(
                ZoneRole::Biome,
                ZoneRule::new(Placement::Weighted, weight, START_RINGS + 1),
                biome,
                biome.row().look.objective.as_str(),
                &[][..],
            ));
        }
        Self {
            realm: Realm::Adventure,
            version,
            tier,
            hex_size: HEX_SIZE,
            jitter_factor: JITTER_FACTOR,
            noise_scale: NOISE_SCALE,
            ring_random: false,
            zones,
            arrival_ring: None,
            cell_seeds: CellSeeds::Integer,
        }
    }

    /// The layout the client computes from the recipe ([`crate::zones::ZoneLayout`]): its numbers,
    /// the zones' placements and its cell seeds ([`Recipe::cell_seeds`]).
    #[must_use]
    pub fn layout(&self) -> ScenarioSpec {
        ScenarioSpec {
            hex_size: self.hex_size,
            jitter_factor: self.jitter_factor,
            noise_scale: self.noise_scale,
            ring_random: self.ring_random,
            cell_seeds: self.cell_seeds,
            zones: self.zones.iter().map(|zone| zone.rule).collect(),
            zone_test: self.file().map_or(ZoneTest::Centre, |file| file.zone_test),
        }
    }

    /// The hex players arrive in: for an official recipe a draw of the world's `seed` among its
    /// starting hexes on [`Recipe::arrival_ring`] (OBSERVED, the ring; the draw ours), for an
    /// adventure2 world its first start ([`Recipe::starts`]), else the origin.
    #[must_use]
    pub fn spawn_hex(&self, seed: u32) -> Hex {
        if let Realm::Adventure2(_) = self.realm {
            return self.starts().first().copied().unwrap_or(Hex::ORIGIN);
        }
        let Some(ring) = self.arrival_ring.filter(|_| self.realm == Realm::Adventure) else {
            return Hex::ORIGIN;
        };
        let starts: Vec<Hex> = (self.zones.iter())
            .filter(|zone| zone.role == ZoneRole::Start && zone.rule.placement == Placement::Fixed)
            .map(|zone| Hex::new(zone.rule.a, zone.rule.b))
            .filter(|hex| hex.distance(Hex::ORIGIN) == ring)
            .collect();
        let draw = crate::worldgen::mix(u64::from(seed) ^ ARRIVAL_SALT);
        // Fewer than 2^32 hexes: the conversions are exact.
        let pick = |len: usize| (draw % len as u64) as usize;
        starts
            .get(pick(starts.len().max(1)))
            .copied()
            .unwrap_or(Hex::ORIGIN)
    }

    /// Where players arrive in the world of `seed`, x and z in blocks: the centre of the spawn's
    /// hex ([`Recipe::spawn_hex`]); in the Sky Realm, its arrival's column ([`SKY_SPAWN`]); in the
    /// tutorial world, its spawn column ([`TUTORIAL_SPAWN`]); in an adventure2 world, its first
    /// start's arrival ([`Recipe::arrival_of`]).
    #[must_use]
    pub fn spawn(&self, seed: u32) -> [f32; 2] {
        match self.realm {
            Realm::Adventure => self.spawn_hex(seed).centre(self.hex_size),
            Realm::Sky => SKY_SPAWN,
            Realm::Tutorial => TUTORIAL_SPAWN,
            Realm::Adventure2(_) => self.arrival_of(seed, 0),
        }
    }

    /// Checks that the recipe makes a world: a positive grid; one sea ring at the edge, past every
    /// other zone; the starting zones fixed hexes and every fixed hex a starting zone, distinct;
    /// weighted zones with positive weights; a zone for every ring of hexes inside the edge;
    /// names, lightings and weathers of their kinds, at the recipe's level. trvd's own recipes:
    /// the starting region the origin's hex and its neighbours, the weighted zones outside it; an
    /// official one: a starting hex on its arrival ring.
    ///
    /// # Errors
    ///
    /// The first [`RecipeError`] found.
    pub fn validate(&self) -> Result<(), RecipeError> {
        match self.realm {
            Realm::Sky => return self.validate_sky(),
            Realm::Tutorial => return self.validate_tutorial(),
            Realm::Adventure2(_) => return self.validate_adventure2(),
            Realm::Adventure => {}
        }
        let positive = |v: f32| v.is_finite() && v > 0.0;
        if !self
            .hex_size
            .into_iter()
            .chain(self.noise_scale)
            .all(positive)
            || !positive(self.jitter_factor)
        {
            return Err(RecipeError::Grid);
        }
        let edges: Vec<&ZoneRecipe> = (self.zones.iter())
            .filter(|zone| zone.role == ZoneRole::Edge)
            .collect();
        let edge = match edges.as_slice() {
            [edge]
                if edge.rule.placement == Placement::Ring
                    && edge.rule.a == edge.rule.b
                    && edge.biome == Biome::Sea =>
            {
                edge.rule.a
            }
            _ => return Err(RecipeError::Edge),
        };
        // trvd's own recipes: the start region, rings 0 and 1, and nothing weighted in it.
        let least = if self.arrival_ring.is_some() {
            0
        } else {
            START_RINGS + 1
        };
        let mut fixed = Vec::new();
        for (index, zone) in self.zones.iter().enumerate() {
            let rule = zone.rule;
            let reach = match rule.placement {
                Placement::Ring if zone.role == ZoneRole::Edge => 0,
                Placement::Ring => rule.b,
                Placement::Fixed => {
                    let hex = Hex::new(rule.a, rule.b);
                    if fixed.contains(&hex) {
                        return Err(RecipeError::Fixed { zone: index });
                    }
                    fixed.push(hex);
                    hex.distance(Hex::ORIGIN)
                }
                Placement::Weighted => {
                    if rule.a <= 0 || rule.b < least || zone.role != ZoneRole::Biome {
                        return Err(RecipeError::Weight { zone: index });
                    }
                    rule.b
                }
                Placement::Scattered | Placement::Other(_) => {
                    return Err(RecipeError::Placement { zone: index });
                }
            };
            if reach >= edge || (rule.placement == Placement::Ring && rule.a > rule.b) {
                return Err(RecipeError::Edge);
            }
            if (rule.placement == Placement::Fixed) != (zone.role == ZoneRole::Start) {
                return Err(RecipeError::Start);
            }
            let look = zone.look();
            let weather = look.weather.as_ref();
            let weather_ok = weather.is_none_or(|path| path.starts_with("prefabs/zonefx/"));
            if !zone.name.starts_with("$Objective_")
                || !look.lighting.starts_with("prefabs/zonelighting/")
                || !weather_ok
                || zone.level != self.tier
            {
                return Err(RecipeError::Asset { zone: index });
            }
        }
        let arrives = match self.arrival_ring {
            Some(ring) => fixed.iter().any(|hex| hex.distance(Hex::ORIGIN) == ring),
            None => {
                let region: Vec<Hex> = start_region().collect();
                region.iter().all(|hex| fixed.contains(hex))
                    && fixed.iter().all(|hex| region.contains(hex))
            }
        };
        if !arrives {
            return Err(RecipeError::Start);
        }
        for distance in 0..edge {
            let ring = |d: i32| {
                if d == 0 {
                    vec![Hex::ORIGIN]
                } else {
                    Hex::ORIGIN.ring(d.unsigned_abs())
                }
            };
            let taken = self.zones.iter().any(|zone| {
                let rule = zone.rule;
                match rule.placement {
                    Placement::Weighted => rule.b <= distance,
                    Placement::Ring => (rule.a..=rule.b).contains(&distance),
                    _ => false,
                }
            });
            if !taken && !ring(distance).iter().all(|hex| fixed.contains(hex)) {
                return Err(RecipeError::Gap { distance });
            }
        }
        Ok(())
    }
}

/// Which world a recipe makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Realm {
    /// An adventure world of a tier: land and sea, trvd's own recipe ([`Recipe::of`]).
    Adventure,
    /// The Sky Realm, the Radiant Ruins: islands over the void, the official world's layout
    /// ([`Recipe::sky`]).
    Sky,
    /// The tutorial world: land and sea around the start village, the official world's layout
    /// ([`Recipe::tutorial`]).
    Tutorial,
    /// An adventure2 world, the Shores of the Everdark among them: its file's layout and zones at
    /// its level ([`Recipe::adventure2`]).
    Adventure2(WorldKey),
}

impl Realm {
    /// Whether it is the Shores of the Everdark.
    #[must_use]
    pub fn is_everdark(self) -> bool {
        matches!(self, Self::Adventure2(key) if key.as_str() == adventure2::EVERDARK)
    }
}

/// The newest version of the tutorial world's recipe.
pub const TUTORIAL_RECIPE_VERSION: u32 = 1;

/// Where players arrive in the tutorial world, x and z in blocks: the middle of its spawn column
/// `[64, -1, -64]` (OBSERVED, the `$Tutorial` `WORLD_DATA` f15), in the start village.
pub const TUTORIAL_SPAWN: [f32; 2] = [64.5, -63.5];

/// The Sky Realm's zone level, Uber 1: its `WORLD_DATA` f14 and f25 and every zone's f2
/// (OBSERVED), and the atlas item's (FACT, `ZoneRankPowerRank {4}`), which admits by its power
/// rank.
pub const SKY_LEVEL: ZoneLevel = ZoneLevel(4);

/// The newest version of the Sky Realm's recipe.
pub const SKY_RECIPE_VERSION: u32 = 1;

/// Where players arrive in the Sky Realm, x and z in blocks: the middle of its spawn column
/// `[64, -1, -64]` (OBSERVED, `WORLD_DATA` f15; the player appeared at x 64.5, z -63.5).
pub const SKY_SPAWN: [f32; 2] = [64.5, -63.5];

/// The Sky Realm's hex size (OBSERVED, scenario f5).
const SKY_HEX_SIZE: [f32; 2] = [115.0, 115.0];

/// The Sky Realm's jitter factor (OBSERVED, scenario f12).
const SKY_JITTER_FACTOR: f32 = 1.0;

/// The Sky Realm's noise scale (OBSERVED, scenario f7).
const SKY_NOISE_SCALE: [f32; 2] = [300.0, 300.0];

/// The name of every zone of the Sky Realm (OBSERVED, f0; FACT "Radiant Ruins").
const SKY_OBJECTIVE: &str = "$Objective_RadiantRuins";

/// The tags of every zone of the Sky Realm (OBSERVED, f17), which its prisms carry too (OBSERVED,
/// 0xD4 f1 one 7-character tag on all 185).
pub const SKY_TAGS: [&str; 1] = ["radiant"];

/// The fishing pools' layer, twice in the islands' zone (OBSERVED).
const FISHING_LAYER: &str = "biome/gen/fishingpools_water_levelbanded";

/// The Sky Realm's three zones, in the client's order: the big island, the islands, the
/// arrival's hex (OBSERVED, the Radiant Ruins capture's `WORLD_DATA`), each showing its biome's
/// look (data/biomes.yaml).
pub static SKY_ZONES: LazyLock<[OfficialZone; 3]> = LazyLock::new(|| {
    let zone = |key: &str, biome: Biome, on_map, dungeon_list: &str, layers: &[&str], f22, f26| {
        OfficialZone {
            key: key.to_owned(),
            path: format!("biome/{biome}"),
            biome,
            look: biome.row().look.clone(),
            on_map,
            dungeon_list: dungeon_list.to_owned(),
            loot: Vec::new(),
            tags: SKY_TAGS.map(str::to_owned).to_vec(),
            layers: layers.iter().map(|&layer| layer.to_owned()).collect(),
            f22,
            f26,
            two_levels: biome.row().two_levels,
            invaders: Vec::new(),
            player_effects: Vec::new(),
            sub_biomes: Vec::new(),
            f21: 0,
        }
    };
    [
        zone(
            "adventure/radiant_homeisland",
            Biome::RadiantBigIsland,
            true,
            "",
            &[
                "biome/gen/cornerstones08",
                "biome/gen/radiant01",
                "biome/gen/radiant01_harvesting",
                FISHING_LAYER,
                "biome/gen/radiant_generic_event_empty",
            ],
            2,
            0.0,
        ),
        zone(
            "adventure/radiant01",
            Biome::RadiantIslands,
            false,
            "",
            &[
                "biome/gen/empty_event_overland_harvests",
                "biome/gen/ore_sky",
                "biome/gen/radiant_spawns",
                "biome/gen/radiant01",
                "biome/gen/lair_radiant",
                "biome/gen/radiant01_harvesting",
                FISHING_LAYER,
                FISHING_LAYER,
                "biome/gen/radiant_generic_event_empty",
            ],
            2,
            0.0,
        ),
        zone(
            "adventure/startingzone_radiant",
            Biome::RadiantIslands,
            true,
            "biome/gen/target_adventure_radiant",
            &["biome/gen/radiant_spawns", "biome/gen/radiant01"],
            1,
            1.0,
        ),
    ]
});

impl Recipe {
    /// The Sky Realm's recipe of `version` (OBSERVED, the Radiant Ruins capture): its grid, its
    /// ring pick by draw, and three zones, the big island weighted 1 and the islands weighted 10
    /// at every distance (the client's walk gives them 2 and 9 of its 11 values), and the
    /// arrival's hex fixed at the origin. No ring zone: the world has no edge.
    ///
    /// # Errors
    ///
    /// [`RecipeError::UnknownVersion`] for a version no built-in sky recipe has.
    pub fn sky(version: u32) -> Result<Self, RecipeError> {
        if version != SKY_RECIPE_VERSION {
            return Err(RecipeError::UnknownVersion {
                tier: SKY_LEVEL,
                version,
            });
        }
        let zone = |role, rule, biome, official| {
            ZoneRecipe::new(
                (role, rule, biome),
                SKY_OBJECTIVE,
                &SKY_TAGS,
                SKY_LEVEL,
                Some(official),
            )
        };
        let [big, islands, arrival] = LazyLock::force(&SKY_ZONES);
        Ok(Self {
            realm: Realm::Sky,
            version,
            tier: SKY_LEVEL,
            hex_size: SKY_HEX_SIZE,
            jitter_factor: SKY_JITTER_FACTOR,
            noise_scale: SKY_NOISE_SCALE,
            ring_random: true,
            zones: vec![
                zone(
                    ZoneRole::Biome,
                    ZoneRule::new(Placement::Weighted, 1, 0),
                    Biome::RadiantBigIsland,
                    big,
                ),
                zone(
                    ZoneRole::Biome,
                    ZoneRule::new(Placement::Weighted, 10, 0),
                    Biome::RadiantIslands,
                    islands,
                ),
                zone(
                    ZoneRole::Start,
                    ZoneRule::new(Placement::Fixed, 0, 0),
                    Biome::RadiantIslands,
                    arrival,
                ),
            ],
            arrival_ring: None,
            cell_seeds: CellSeeds::Integer,
        })
    }

    /// [`Recipe::validate`] of a Sky Realm: a positive grid; the spawn's hex the one fixed zone,
    /// its start; weighted zones of positive weights for every other hex; no ring zone; names,
    /// lightings and weathers of their kinds, at the recipe's level.
    fn validate_sky(&self) -> Result<(), RecipeError> {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        let grid = self.hex_size.into_iter().chain(self.noise_scale);
        if !grid.into_iter().all(positive) || !positive(self.jitter_factor) {
            return Err(RecipeError::Grid);
        }
        let mut start = false;
        for (index, zone) in self.zones.iter().enumerate() {
            match zone.rule.placement {
                Placement::Fixed => {
                    let origin = Hex::new(zone.rule.a, zone.rule.b) == Hex::ORIGIN;
                    if !origin || zone.role != ZoneRole::Start || start {
                        return Err(RecipeError::Start);
                    }
                    start = true;
                }
                Placement::Weighted => {
                    if zone.rule.a <= 0 || zone.rule.b > 1 || zone.role != ZoneRole::Biome {
                        return Err(RecipeError::Weight { zone: index });
                    }
                }
                Placement::Ring => return Err(RecipeError::Edge),
                Placement::Scattered | Placement::Other(_) => {
                    return Err(RecipeError::Placement { zone: index });
                }
            }
            let row = zone.look();
            let weather_ok =
                (row.weather.as_ref()).is_none_or(|p| p.starts_with("prefabs/zonefx/"));
            if !zone.name.starts_with("$Objective_")
                || !row.lighting.starts_with("prefabs/zonelighting/")
                || !weather_ok
                || zone.level != self.tier
            {
                return Err(RecipeError::Asset { zone: index });
            }
        }
        if !start {
            return Err(RecipeError::Start);
        }
        if !self
            .zones
            .iter()
            .any(|z| z.rule.placement == Placement::Weighted)
        {
            return Err(RecipeError::Gap { distance: 1 });
        }
        Ok(())
    }
}

impl Recipe {
    /// The tutorial world's recipe of `version` (OBSERVED, the new-account capture's `$Tutorial`
    /// world): the adventure worlds' grid and the seven zones of data/adventure_worlds.yaml's
    /// `tutorial` list at zone level 0, the fixed hex at the origin its start, the sea ring its
    /// edge.
    ///
    /// # Errors
    ///
    /// [`RecipeError::UnknownVersion`] for a version no built-in tutorial recipe has.
    pub fn tutorial(version: u32) -> Result<Self, RecipeError> {
        let level = ZoneLevel::NOVICE;
        if version != TUTORIAL_RECIPE_VERSION {
            return Err(RecipeError::UnknownVersion {
                tier: level,
                version,
            });
        }
        let data = official::AdventureWorlds::builtin();
        let zones = data.tutorial_zones().map(|(template, rule)| {
            let role = match rule.placement {
                Placement::Fixed => ZoneRole::Start,
                Placement::Ring => ZoneRole::Edge,
                _ => ZoneRole::Biome,
            };
            let tags: Vec<&'static str> = template.tags.iter().map(String::as_str).collect();
            let name = template.look.objective.as_str();
            ZoneRecipe::new(
                (role, rule, template.biome),
                name,
                &tags,
                level,
                Some(template),
            )
        });
        let grid = &data.grid;
        Ok(Self {
            realm: Realm::Tutorial,
            version,
            tier: level,
            hex_size: grid.hex_size,
            jitter_factor: grid.jitter_factor,
            noise_scale: grid.noise_scale,
            ring_random: grid.ring_random,
            zones: zones.collect(),
            arrival_ring: None,
            cell_seeds: CellSeeds::Integer,
        })
    }

    /// [`Recipe::validate`] of a tutorial world: a positive grid; one fixed zone, the start, at
    /// the origin; one ring zone, the sea at the edge, past the origin; weighted zones of positive
    /// weights; names, lightings and weathers of their kinds, at the recipe's level.
    fn validate_tutorial(&self) -> Result<(), RecipeError> {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        let grid = self.hex_size.into_iter().chain(self.noise_scale);
        if !grid.into_iter().all(positive) || !positive(self.jitter_factor) {
            return Err(RecipeError::Grid);
        }
        let (mut start, mut edge) = (false, false);
        for (index, zone) in self.zones.iter().enumerate() {
            let rule = zone.rule;
            match rule.placement {
                Placement::Fixed => {
                    let origin = Hex::new(rule.a, rule.b) == Hex::ORIGIN;
                    if !origin || zone.role != ZoneRole::Start || start {
                        return Err(RecipeError::Start);
                    }
                    start = true;
                }
                Placement::Ring => {
                    let sea = zone.role == ZoneRole::Edge && zone.biome == Biome::Sea;
                    if !sea || edge || rule.a < 1 || rule.a > rule.b {
                        return Err(RecipeError::Edge);
                    }
                    edge = true;
                }
                Placement::Weighted => {
                    if rule.a <= 0 || zone.role != ZoneRole::Biome {
                        return Err(RecipeError::Weight { zone: index });
                    }
                }
                Placement::Scattered | Placement::Other(_) => {
                    return Err(RecipeError::Placement { zone: index });
                }
            }
            let look = zone.look();
            let weather_ok =
                (look.weather.as_ref()).is_none_or(|p| p.starts_with("prefabs/zonefx/"));
            if !zone.name.starts_with("$Objective_")
                || !look.lighting.starts_with("prefabs/zonelighting/")
                || !weather_ok
                || zone.level != self.tier
            {
                return Err(RecipeError::Asset { zone: index });
            }
        }
        if !start {
            return Err(RecipeError::Start);
        }
        if !edge {
            return Err(RecipeError::Edge);
        }
        Ok(())
    }
}

/// The newest version of an adventure2 world's recipe. The store keeps none for it (an adventure2
/// world is an adventure world without a tier, its key and level in its name,
/// [`adventure2::of_name`]): a new version must still make the worlds of this one.
pub const ADVENTURE2_RECIPE_VERSION: u32 = 1;

impl Recipe {
    /// The recipe of `version` of the adventure2 world `key` at `level` (its file, data/adventure2;
    /// the Everdark's OBSERVED at 12): its grid and its zones, each at the level.
    ///
    /// # Errors
    ///
    /// [`RecipeError::UnknownVersion`] for a version or a level the file does not serve.
    pub fn adventure2(key: WorldKey, level: ZoneLevel, version: u32) -> Result<Self, RecipeError> {
        let data = key.file();
        if version != ADVENTURE2_RECIPE_VERSION || !data.serves(level) {
            return Err(RecipeError::UnknownVersion {
                tier: level,
                version,
            });
        }
        let scenario = &data.scenario;
        let zones = data.zones.iter().map(|(zone, rule, role)| {
            let tags: Vec<&'static str> = zone.tags.iter().map(String::as_str).collect();
            let name = zone.look.objective.as_str();
            ZoneRecipe::new((*role, *rule, zone.biome), name, &tags, level, Some(zone))
        });
        Ok(Self {
            realm: Realm::Adventure2(key),
            version,
            tier: level,
            hex_size: scenario.hex_size,
            jitter_factor: scenario.jitter,
            noise_scale: scenario.noise_scale,
            ring_random: scenario.ring_random,
            zones: zones.collect(),
            arrival_ring: None,
            cell_seeds: CellSeeds::Integer,
        })
    }

    /// The recipe of an adventure2 world made while the events `live` ran (the calendar's at the
    /// world's making, kept so that a restart cannot change them): each zone takes its file's list
    /// for the first of them by name it lists (`events`; notes/water/plan.md D1b, the Drowned World's
    /// Treasure Isles in Snowfest), its own list otherwise ([`ZoneRecipe::dungeon_list`], which
    /// its WORLD_DATA writes and its kits' placement is to read). Any other recipe as it is.
    #[must_use]
    pub fn made_during(mut self, live: &[String]) -> Self {
        let Some(file) = self.file() else {
            return self;
        };
        for (zone, events) in self.zones.iter_mut().zip(&file.zone_events) {
            let chosen = events.iter().find(|(event, _)| live.contains(event));
            if let Some((_, list)) = chosen {
                zone.dungeon_list = list.as_str();
            }
        }
        self
    }

    /// The file of an adventure2 world's recipe.
    fn file(&self) -> Option<&'static Adventure2> {
        match self.realm {
            Realm::Adventure2(key) => Some(key.file()),
            _ => None,
        }
    }

    /// The hexes of its fixed starting zones, in the client's zone order (the order the start of a
    /// player's join counts in, notes/sky/gap-1-8.md section 4).
    #[must_use]
    pub fn starts(&self) -> Vec<Hex> {
        (self.zones.iter())
            .filter(|zone| zone.role == ZoneRole::Start && zone.rule.placement == Placement::Fixed)
            .map(|zone| Hex::new(zone.rule.a, zone.rule.b))
            .collect()
    }

    /// Where players arrive on the `index`th start (from 0, [`Recipe::starts`]) of the world of
    /// `seed`: an adventure2 world's file's `arrival` into the 128-block square of that start's
    /// site (OBSERVED, 30 of 30 first entries, notes/sky/gap-1-8.md section 2); any other world's
    /// [`Recipe::spawn`].
    #[must_use]
    pub fn arrival_of(&self, seed: u32, index: usize) -> [f32; 2] {
        let Some(file) = self.file() else {
            return self.spawn(seed);
        };
        let arrival = &file.arrival;
        let start = self.starts().get(index).copied().unwrap_or(Hex::ORIGIN);
        let site = ZoneLayout::new(&self.layout(), seed).site(start);
        // Sites lie well within an i32's blocks; the square's corner is a whole number.
        let square = arrival.square as f32;
        let corner = |v: f32| (v / square).floor() * square;
        [
            corner(site[0]) + arrival.at[0],
            corner(site[1]) + arrival.at[1],
        ]
    }

    /// World definition f15 of an adventure2 world of `seed`: its file's column, or the centre of
    /// the square that holds hex (0, 0)'s site ([`adventure2::SpawnField`]); `None` for any other
    /// world.
    #[must_use]
    pub fn spawn_field(&self, seed: u32) -> Option<[i32; 3]> {
        match self.file()?.scenario.spawn_field {
            adventure2::SpawnField::Fixed(column) => Some(column),
            adventure2::SpawnField::Square(field) => {
                let site = ZoneLayout::new(&self.layout(), seed).site(Hex::ORIGIN);
                // Sites lie well within an i32's blocks.
                let centre = |v: f32| (v / field.square as f32).floor() as i32 * field.square;
                let half = field.square / 2;
                Some([centre(site[0]) + half, field.y, centre(site[1]) + half])
            }
        }
    }

    /// The zone of `hex` in `layout` (the recipe's) and the ground it takes there ([`ZoneOf`]):
    /// an alternate on an odd-odd hex of a zone with f21 2 and f20 alternates in a file with
    /// `sub_biomes` ([`ground_slot`]), else its zone's biome; `None` for a layout of no zones.
    #[must_use]
    pub fn zone_of_hex(&self, layout: &ZoneLayout, hex: Hex) -> Option<ZoneOf> {
        let host = layout.zone_of(hex)?;
        let main = self.zones.get(host)?.biome;
        let alternates = (self.file())
            .and_then(|file| file.alternates.get(host))
            .map_or(&[][..], Vec::as_slice);
        let f21 = (self.zones[host].official).map_or(0, |official| official.f21);
        Some(match ground_slot(hex, f21, alternates.len()) {
            Slot::Alternate(at) => ZoneOf {
                host,
                ground: alternates[at],
                alt: true,
            },
            Slot::Main => ZoneOf {
                host,
                ground: main,
                alt: false,
            },
        })
    }

    /// Whether the world lists the adventure worlds' `worldnpctags` service, which promotes its
    /// layers' births: an adventure2 world's scenario f6 says (the Everdark's does not, OBSERVED
    /// c1101b), every other world does.
    #[must_use]
    pub fn lists_npc_tags(&self) -> bool {
        self.file().is_none_or(|file| file.lists(NPC_TAGS_SERVICE))
    }

    /// Whether its layers' births are promoted to kill-quest elites too, where they are promoted
    /// at all ([`Recipe::lists_npc_tags`]): an adventure2 world's file says, every other world
    /// does.
    #[must_use]
    pub fn promotes_quest_elites(&self) -> bool {
        self.file().is_none_or(|file| file.quest_elites)
    }

    /// The share of its layers' births promoted to world bosses where its file gives one: its
    /// `worldnpctags` service's (scenario `npc_tags.share`, the service's 0x3FE body), in place of
    /// data/spawn_layers.yaml's by level. OBSERVED both gem worlds' 0.025: the Drowned World's
    /// open births 16 of 651 world bosses (2.5 %), the Skylands' 8 of 223 (3.6 %).
    #[must_use]
    pub fn world_boss_share(&self) -> Option<f32> {
        let file = self.file()?;
        let tags = file.scenario.npc_tags.as_ref();
        tags.filter(|_| file.lists(NPC_TAGS_SERVICE))
            .map(|tags| tags.share)
    }

    /// Whether the world lists the adventure worlds' standard invasion (`invasion_standard`),
    /// which lays the shadow invasion: an adventure2 world's scenario f6 says (the Everdark's
    /// invasion is its Colosseum's, `invasion_shadow`), every other world does.
    #[must_use]
    pub fn lists_invasion(&self) -> bool {
        self.file()
            .is_none_or(|file| file.service_kind(INVASION_SERVICE) == Some(STANDARD_INVASION))
    }

    /// [`Recipe::validate`] of an adventure2 world: a positive grid; one or more fixed zones, the
    /// starts, on distinct hexes; one ring zone, the edge; weighted zones of positive weights and
    /// scattered ones of a count; names, lightings and weathers of their kinds, at the recipe's
    /// level.
    fn validate_adventure2(&self) -> Result<(), RecipeError> {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        let grid = self.hex_size.into_iter().chain(self.noise_scale);
        if !grid.into_iter().all(positive) || !positive(self.jitter_factor) {
            return Err(RecipeError::Grid);
        }
        let (mut starts, mut edge) = (Vec::new(), 0);
        for (index, zone) in self.zones.iter().enumerate() {
            let rule = zone.rule;
            match (rule.placement, zone.role) {
                (Placement::Fixed, ZoneRole::Start) => {
                    let hex = Hex::new(rule.a, rule.b);
                    if starts.contains(&hex) {
                        return Err(RecipeError::Fixed { zone: index });
                    }
                    starts.push(hex);
                }
                (Placement::Ring, ZoneRole::Edge) => edge += 1,
                (Placement::Weighted, ZoneRole::Biome) if rule.a > 0 => {}
                (Placement::Scattered, ZoneRole::Biome) if rule.count > 0 => {}
                (Placement::Weighted | Placement::Scattered, _) => {
                    return Err(RecipeError::Weight { zone: index });
                }
                _ => return Err(RecipeError::Placement { zone: index }),
            }
            let look = zone.look();
            let weather_ok =
                (look.weather.as_ref()).is_none_or(|p| p.starts_with("prefabs/zonefx/"));
            if !zone.name.starts_with("$Objective_")
                || !look.lighting.starts_with("prefabs/zonelighting/")
                || !weather_ok
                || zone.level != self.tier
            {
                return Err(RecipeError::Asset { zone: index });
            }
        }
        if starts.is_empty() {
            return Err(RecipeError::Start);
        }
        if edge != 1 {
            return Err(RecipeError::Edge);
        }
        Ok(())
    }
}

/// The service that promotes a world's births (scenario f6's name; OBSERVED from Elite).
const NPC_TAGS_SERVICE: &str = "worldnpctags";

/// The invasion service's name (scenario f6).
const INVASION_SERVICE: &str = "invasion";

/// The adventure worlds' invasion's kind (OBSERVED aw), as against the Everdark's
/// `invasion_shadow`.
const STANDARD_INVASION: &str = "invasion_standard";

/// An adventure world of a tier or the Sky Realm, as the store keeps it: its tier (the Sky Realm's
/// zone level, [`SKY_LEVEL`]), its seed and the version of the recipe it was made with. The same
/// four give the same world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TierWorld {
    /// The tier.
    pub tier: ZoneLevel,
    /// The seed of its layout and its ground (world definition f4).
    pub seed: u32,
    /// The version of its recipe.
    pub recipe: u32,
    /// Which world it is.
    pub realm: Realm,
}

impl TierWorld {
    /// A world of `tier` from `seed` and the newest recipe.
    #[must_use]
    pub fn new(tier: ZoneLevel, seed: u32) -> Self {
        Self {
            tier,
            seed,
            recipe: RECIPE_VERSION,
            realm: Realm::Adventure,
        }
    }

    /// A Sky Realm from `seed` and the newest sky recipe ([`SKY_RECIPE_VERSION`]).
    #[must_use]
    pub fn sky(seed: u32) -> Self {
        Self {
            tier: SKY_LEVEL,
            seed,
            recipe: SKY_RECIPE_VERSION,
            realm: Realm::Sky,
        }
    }

    /// A tutorial world from `seed` and the newest tutorial recipe
    /// ([`TUTORIAL_RECIPE_VERSION`]), at zone level 0.
    #[must_use]
    pub fn tutorial(seed: u32) -> Self {
        Self {
            tier: ZoneLevel::NOVICE,
            seed,
            recipe: TUTORIAL_RECIPE_VERSION,
            realm: Realm::Tutorial,
        }
    }

    /// The adventure2 world `key` of `level` from `seed` and the newest adventure2 recipe
    /// ([`ADVENTURE2_RECIPE_VERSION`]).
    #[must_use]
    pub fn adventure2(key: WorldKey, level: ZoneLevel, seed: u32) -> Self {
        Self {
            tier: level,
            seed,
            recipe: ADVENTURE2_RECIPE_VERSION,
            realm: Realm::Adventure2(key),
        }
    }

    /// The seed a new world of `tier` gets from a base seed (ours: splitmix64 of the two, its low
    /// 32 bits), so that one base gives each tier its own world and the same worlds on every run.
    #[must_use]
    pub fn seed_for(base: u64, tier: ZoneLevel) -> u32 {
        let mut z = base ^ (u64::from(tier.get()) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) as u32
    }

    /// The world a store row describes: an adventure world with a tier, a seed and a recipe
    /// version, or a Sky Realm with a seed and a recipe version, the seed one a `u32` holds;
    /// `None` for any other row.
    #[must_use]
    pub fn of_row(world: &libretrv_store::World) -> Option<Self> {
        let seed = u32::try_from(world.seed?).ok()?;
        match world.kind {
            // An adventure2 world: an adventure world of no tier, its key and level in its name.
            libretrv_store::WorldKind::Adventure if world.tier.is_none() => {
                let (key, level) = adventure2::of_name(&world.name)?;
                Some(Self::adventure2(key, level, seed))
            }
            libretrv_store::WorldKind::Adventure => Some(Self {
                recipe: world.recipe?,
                ..Self::new(ZoneLevel::new(world.tier?)?, seed)
            }),
            libretrv_store::WorldKind::SkyRealm => Some(Self {
                recipe: world.recipe?,
                ..Self::sky(seed)
            }),
            libretrv_store::WorldKind::Tutorial => Some(Self {
                recipe: world.recipe?,
                ..Self::tutorial(seed)
            }),
            _ => None,
        }
    }

    /// Its recipe.
    ///
    /// # Errors
    ///
    /// [`RecipeError::UnknownVersion`] for a version no built-in recipe has (a store written by
    /// a newer trvd).
    pub fn recipe(&self) -> Result<Recipe, RecipeError> {
        match self.realm {
            Realm::Adventure => Recipe::of(self.tier, self.recipe),
            Realm::Sky => Recipe::sky(self.recipe),
            Realm::Tutorial => Recipe::tutorial(self.recipe),
            Realm::Adventure2(key) => Recipe::adventure2(key, self.tier, self.recipe),
        }
    }

    /// The store's kind of the world.
    #[must_use]
    pub fn kind(&self) -> libretrv_store::WorldKind {
        match self.realm {
            Realm::Adventure | Realm::Adventure2(_) => libretrv_store::WorldKind::Adventure,
            Realm::Sky => libretrv_store::WorldKind::SkyRealm,
            Realm::Tutorial => libretrv_store::WorldKind::Tutorial,
        }
    }

    /// The store's tier of the world: its tier for an adventure world, none for the Sky Realm,
    /// whose zone level would be taken for a tier's world.
    #[must_use]
    pub fn stored_tier(&self) -> Option<u8> {
        (self.realm == Realm::Adventure).then_some(self.tier.get())
    }

    /// The store's recipe version of the world: none for an adventure2 world, which the store
    /// keeps as an adventure world of no tier ([`TierWorld::of_row`]).
    #[must_use]
    pub fn stored_recipe(&self) -> Option<u32> {
        (!matches!(self.realm, Realm::Adventure2(_))).then_some(self.recipe)
    }

    /// The layout of its zones, as the client computes it.
    ///
    /// # Errors
    ///
    /// As [`TierWorld::recipe`].
    pub fn layout(&self) -> Result<ZoneLayout, RecipeError> {
        Ok(ZoneLayout::new(&self.recipe()?.layout(), self.seed))
    }
}

#[cfg(test)]
mod tests;
