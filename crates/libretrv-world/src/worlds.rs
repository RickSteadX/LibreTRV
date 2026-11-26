//! Adventure worlds of a tier: their zone levels and the recipes trvd makes them from.
//!
//! A tier is a zone level ([`ZoneLevel`]), 0 Novice to 15 Uber 12: the power rank and the Light the
//! atlas asks of a player, the level's name and its recommended levels (FACT, the exe's tables,
//! docs/research/w1-world-change-and-atlas.md section 4). There is one adventure world per tier,
//! made on first need and kept until an admin makes it anew
//! ([`crate::Registry::tier_world`], [`crate::Registry::admin_regenerate`]).
//! A world is its [`TierWorld`], and a [`Recipe`] is trvd's own: the sea's ring from
//! [`EDGE_RING`], the starting region of [`START_OBJECTIVE`] around [`Recipe::spawn`], and a
//! weighted zone for each of the tier's biomes ([`biomes_of`]); the names and assets are the game's
//! ([`Biome`], FACT from the install), every number ours. A change to a built-in recipe takes a new
//! [`RECIPE_VERSION`], and [`Recipe::of`] builds every version a world may hold.
//!
//! The Sky Realm, the Radiant Ruins ([`Realm::Sky`]), is made the same way from its own recipe,
//! the official world's layout and zones ([`Recipe::sky`], OBSERVED), at zone level [`SKY_LEVEL`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::LazyLock;

use crate::adventure::BiomeGround;
use crate::adventure::decorations::{Growth, Plant};
use crate::zones::{CellSeeds, Hex, Placement, ScenarioSpec, ZoneLayout, ZoneRule};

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
/// (OBSERVED in the captures' zones): [`Biome::name`]'s words, and their own for the Lost Isles,
/// Neon City and the Forbidden Spires.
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
    ("flood_highlands", "highlands"),
    ("flood_undead", "undead"),
    ("flood_fae", "fae"),
    ("flood_isletreasure", "pirate"),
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
    /// The Sky Realm's islands, `biome/radiant01` (OBSERVED, the Radiant Ruins capture): the
    /// floating islands and the arrival's hex. Radiant Ruins land ([`Biome::Radiant`]) stays the
    /// adventure worlds'.
    #[serde(rename = "radiant01")]
    RadiantIslands,
    /// The Sky Realm's big island, `biome/radiant_bigisland` (OBSERVED, as [`Biome::RadiantIslands`]).
    #[serde(rename = "radiant_bigisland")]
    RadiantBigIsland,
}

impl Biome {
    /// Every biome.
    pub const ALL: [Self; 14] = [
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
        Self::RadiantIslands,
        Self::RadiantBigIsland,
    ];

    /// The Sky Realm's biomes, which only its recipe holds ([`Recipe::sky`]).
    pub const SKY: [Self; 2] = [Self::RadiantIslands, Self::RadiantBigIsland];

    /// Whether it is one of the Sky Realm's biomes ([`Biome::SKY`]).
    #[must_use]
    pub fn is_sky(self) -> bool {
        Self::SKY.contains(&self)
    }

    /// A short name, for zone keys and logs (ours); a Sky Realm biome's is its official path's.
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
            Self::RadiantIslands => "radiant01",
            Self::RadiantBigIsland => "radiant_bigisland",
        }
    }

    /// The biome an official biome path names (`biome/highlands01`, `biome/faewilds_tombs`), by
    /// its family word ([`official_biome_word`]) taken as a [`Biome::name`]; `None` for a word
    /// trvd has no biome of (Neon City, the Lost Isles, the Forbidden Spires) or a path it
    /// lacks.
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
        static ROWS: LazyLock<[BiomeGen; Biome::ALL.len()]> = LazyLock::new(|| {
            #[derive(serde::Deserialize)]
            struct File {
                worldgen: BTreeMap<String, serde_norway::Mapping>,
            }
            let file: File = serde_norway::from_str(crate::data::BIOMES_YAML).expect("biomes.yaml");
            let default = &file.worldgen["default"];
            let row = |biome: Biome| {
                let mut row = file.worldgen[biome.name()].clone();
                for (key, value) in default {
                    let held = row.entry(key.clone()).or_insert_with(|| value.clone());
                    // A block the row gives in part takes the rest from the default's.
                    if let (Some(held), Some(value)) = (held.as_mapping_mut(), value.as_mapping()) {
                        for (key, value) in value {
                            held.entry(key.clone()).or_insert_with(|| value.clone());
                        }
                    }
                }
                serde_norway::from_value(serde_norway::Value::Mapping(row))
                    .unwrap_or_else(|error| panic!("biomes.yaml: {biome}: {error}"))
            };
            Biome::ALL.map(row)
        });
        &ROWS[self as usize]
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
    /// Its ore ([`crate::adventure::ore`]).
    pub ore: crate::adventure::ore::OreRow,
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

/// The newest version of the built-in recipes, the one a world of a tier is made with.
pub const RECIPE_VERSION: u32 = 3;

/// The ring of hexes from which the sea takes every hex outward: the world's edge (ours).
pub const EDGE_RING: i32 = 9;

/// The rings of the starting region around the spawn's hex (ours): the hex and its six
/// neighbours.
pub const START_RINGS: i32 = 1;

/// The starting zone's name, an `$Objective_*` key of the install ("Journey's Beginning"; FACT,
/// the key; the choice ours).
pub const START_OBJECTIVE: &str = "$Objective_JourneysBeginning";

/// The starting zone's tags (OBSERVED, the tags an official starting zone carries,
/// research/w2-zone-layout-and-map.md section 2).
const START_TAGS: [&str; 2] = ["startingzone", "peaceful"];

/// The hex size of a recipe's grid in blocks, x and z (ours).
pub(crate) const HEX_SIZE: [f32; 2] = [128.0, 128.0];

/// The jitter factor of its cells' sites (ours).
const JITTER_FACTOR: f32 = 0.8;

/// The scale of its weighted zones' noise (ours).
pub(crate) const NOISE_SCALE: [f32; 2] = [256.0, 256.0];

/// A biome zone's weight (ours: the tier's biomes alike; from version 2 the first and the last
/// take one less and one more, [`Recipe::of`]).
const BIOME_WEIGHT: i32 = 2;

/// The tier's biomes in the newest recipes, in the order a recipe lists them (ours): those of
/// version 2 but the radiant ruins, which belong to the Radiant Ruins world alone.
#[must_use]
pub fn biomes_of(tier: ZoneLevel) -> &'static [Biome] {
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
    /// A hex of the starting region.
    Start,
    /// A biome's weighted zone.
    Biome,
}

/// One zone of a recipe: its placement and what the client shows of it.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneRecipe {
    /// What the zone is.
    pub role: ZoneRole,
    /// Its placement (scenario zone f3, f4, f19).
    pub rule: ZoneRule,
    /// Its biome: its ground, lighting, weather and colour.
    pub biome: Biome,
    /// Its name, an `$Objective_*` key (f0): the biome's, or [`START_OBJECTIVE`].
    pub name: &'static str,
    /// Its tags (f17).
    pub tags: &'static [&'static str],
    /// Its own zone level (f2): the recipe's tier, as every zone of an official world of a tier
    /// holds it (OBSERVED, research/w2-zone-layout-and-map.md section 7).
    pub level: ZoneLevel,
    /// What an official zone it copies holds beyond the rest (the Sky Realm's, [`SKY_ZONES`]);
    /// `None` for a zone of trvd's own recipes, which leaves those fields at the client's defaults.
    pub official: Option<&'static OfficialZone>,
}

/// What a zone copied from an official world holds that trvd's own recipes leave at the client's
/// defaults (OBSERVED, the Radiant Ruins capture's `WORLD_DATA`; what the client does with f8, f9,
/// f22 and f26 is UNKNOWN, so they go as the official server sent them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OfficialZone {
    /// The zone's key (f24).
    pub key: &'static str,
    /// Whether the map labels and marks the zone (f14).
    pub on_map: bool,
    /// A `biome/gen/...` dungeon list (f8), or empty.
    pub dungeon_list: &'static str,
    /// Its `biome/gen/...` generation layers (f9).
    pub layers: &'static [&'static str],
    /// f22, UNKNOWN (the client's default is 2).
    pub f22: i32,
    /// f26, UNKNOWN (the client's default is 0.0).
    pub f26: f32,
}

impl ZoneRecipe {
    /// Whether the map labels and marks the zone (f14): an official zone's own flag; every other
    /// zone of a recipe but the sea at its edge, as the official sea zones are not (OBSERVED).
    #[must_use]
    pub fn on_map(&self) -> bool {
        match self.official {
            Some(official) => official.on_map,
            None => self.role != ZoneRole::Edge,
        }
    }

    /// The zone's biome path (f1), which the client only prints (FACT, its `getbiome` debug
    /// command): `biome/<name>` (ours).
    #[must_use]
    pub fn biome_path(&self) -> String {
        format!("biome/{}", self.biome)
    }

    /// The zone's key (f24): an official zone's own; `adventure/<biome>`, `adventure/start` for
    /// the starting zone (ours, in the official form).
    #[must_use]
    pub fn key(&self) -> String {
        if let Some(official) = self.official {
            return official.key.to_owned();
        }
        match self.role {
            ZoneRole::Start => "adventure/start".to_owned(),
            ZoneRole::Edge | ZoneRole::Biome => format!("adventure/{}", self.biome),
        }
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
    /// The recipe has not exactly one ring zone, the edge, or its ring is not one ring from
    /// [`EDGE_RING`] past the starting region.
    #[error("the recipe's edge is not one sea ring past its land")]
    Edge,
    /// The spawn's hex or a hex of the starting region is not a fixed starting zone, or the
    /// starting region holds another zone.
    #[error("the starting region is not the spawn's hex and its neighbours")]
    Start,
    /// Two fixed zones take one hex.
    #[error("zone {zone} takes a hex another fixed zone takes")]
    Fixed {
        /// The zone's index.
        zone: usize,
    },
    /// A weighted zone without a positive weight, or one placed inside the starting region.
    #[error("zone {zone} has no positive weight or lies inside the starting region")]
    Weight {
        /// The zone's index.
        zone: usize,
    },
    /// No zone takes the hexes at this distance from the spawn.
    #[error("no zone takes the hexes {distance} from the spawn")]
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
            3 => Ok(Self::made(tier, 3, biomes_of(tier))),
            _ => Err(RecipeError::UnknownVersion { tier, version }),
        }
    }

    /// The newest built-in recipe for `tier` ([`RECIPE_VERSION`]).
    #[must_use]
    pub fn newest(tier: ZoneLevel) -> Self {
        Self::made(tier, RECIPE_VERSION, biomes_of(tier))
    }

    /// The recipe of `version` for `tier` with the biomes `biomes`: the sea from ring
    /// [`EDGE_RING`] outward, the starting region's seven hexes, and one weighted zone for each
    /// biome, from the first ring past the region. The versions differ in their biomes and, from
    /// version 2, their weights.
    fn made(tier: ZoneLevel, version: u32, biomes: &[Biome]) -> Self {
        let zone = |role, rule, biome: Biome, name, tags| ZoneRecipe {
            role,
            rule,
            biome,
            name,
            tags,
            level: tier,
            official: None,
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
        }
    }

    /// The layout the client computes from the recipe ([`crate::zones::ZoneLayout`]): its numbers
    /// and the zones' placements, with the integer cell seed (world definition f13 true, as in
    /// every official world, research/w2-zone-layout-and-map.md section 2).
    #[must_use]
    pub fn layout(&self) -> ScenarioSpec {
        ScenarioSpec {
            hex_size: self.hex_size,
            jitter_factor: self.jitter_factor,
            noise_scale: self.noise_scale,
            ring_random: self.ring_random,
            cell_seeds: CellSeeds::Integer,
            zones: self.zones.iter().map(|zone| zone.rule).collect(),
        }
    }

    /// Where players arrive, x and z in blocks: the centre of the spawn's hex, the origin; in the
    /// Sky Realm, its arrival's column ([`SKY_SPAWN`]).
    #[must_use]
    pub fn spawn(&self) -> [f32; 2] {
        match self.realm {
            Realm::Adventure => Hex::ORIGIN.centre(self.hex_size),
            Realm::Sky => SKY_SPAWN,
        }
    }

    /// Checks that the recipe makes a world: a positive grid; one sea ring at the edge, past the
    /// land; the spawn's hex and its neighbours fixed starting zones, and no other zone among
    /// them; weighted zones with positive weights outside the region; a zone for every ring of
    /// hexes inside the edge; names, lightings and weathers of their kinds, at the recipe's level.
    ///
    /// # Errors
    ///
    /// The first [`RecipeError`] found.
    pub fn validate(&self) -> Result<(), RecipeError> {
        if self.realm == Realm::Sky {
            return self.validate_sky();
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
        let rings: Vec<&ZoneRecipe> = self
            .zones
            .iter()
            .filter(|zone| zone.rule.placement == Placement::Ring)
            .collect();
        let edge_ok = matches!(rings.as_slice(), [edge]
            if edge.role == ZoneRole::Edge
                && edge.rule.a == edge.rule.b
                && edge.rule.a > START_RINGS + 1
                && edge.biome == Biome::Sea);
        if !edge_ok {
            return Err(RecipeError::Edge);
        }
        let edge = rings[0].rule.a;
        let mut fixed = Vec::new();
        for (index, zone) in self.zones.iter().enumerate() {
            match zone.rule.placement {
                Placement::Ring => {}
                Placement::Fixed => {
                    let hex = Hex::new(zone.rule.a, zone.rule.b);
                    if fixed.contains(&hex) {
                        return Err(RecipeError::Fixed { zone: index });
                    }
                    let inside = hex.distance(Hex::ORIGIN) <= START_RINGS;
                    if inside != (zone.role == ZoneRole::Start) {
                        return Err(RecipeError::Start);
                    }
                    fixed.push(hex);
                }
                Placement::Weighted => {
                    if zone.rule.a <= 0
                        || zone.rule.b <= START_RINGS
                        || zone.role != ZoneRole::Biome
                    {
                        return Err(RecipeError::Weight { zone: index });
                    }
                }
                Placement::Scattered | Placement::Other(_) => {
                    return Err(RecipeError::Placement { zone: index });
                }
            }
            let row = &zone.biome.row().look;
            let weather = row.weather.as_ref();
            let weather_ok = weather.is_none_or(|path| path.starts_with("prefabs/zonefx/"));
            if !zone.name.starts_with("$Objective_")
                || !row.lighting.starts_with("prefabs/zonelighting/")
                || !weather_ok
                || zone.level != self.tier
            {
                return Err(RecipeError::Asset { zone: index });
            }
        }
        for hex in start_region() {
            if !fixed.contains(&hex) {
                return Err(RecipeError::Start);
            }
        }
        for distance in START_RINGS + 1..edge {
            let weighted = self
                .zones
                .iter()
                .any(|zone| zone.rule.placement == Placement::Weighted && zone.rule.b <= distance);
            if !weighted {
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
}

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

/// The Sky Realm's three zones beyond their biome and placement, in the client's order: the big
/// island, the islands, the arrival's hex (OBSERVED, the Radiant Ruins capture's `WORLD_DATA`).
pub static SKY_ZONES: [OfficialZone; 3] = [
    OfficialZone {
        key: "adventure/radiant_homeisland",
        on_map: true,
        dungeon_list: "",
        layers: &[
            "biome/gen/cornerstones08",
            "biome/gen/radiant01",
            "biome/gen/radiant01_harvesting",
            FISHING_LAYER,
            "biome/gen/radiant_generic_event_empty",
        ],
        f22: 2,
        f26: 0.0,
    },
    OfficialZone {
        key: "adventure/radiant01",
        on_map: false,
        dungeon_list: "",
        layers: &[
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
        f22: 2,
        f26: 0.0,
    },
    OfficialZone {
        key: "adventure/startingzone_radiant",
        on_map: true,
        dungeon_list: "biome/gen/target_adventure_radiant",
        layers: &["biome/gen/radiant_spawns", "biome/gen/radiant01"],
        f22: 1,
        f26: 1.0,
    },
];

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
        let zone = |role, rule, biome, official| ZoneRecipe {
            role,
            rule,
            biome,
            name: SKY_OBJECTIVE,
            tags: &SKY_TAGS[..],
            level: SKY_LEVEL,
            official: Some(official),
        };
        let [big, islands, arrival] = &SKY_ZONES;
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
            let row = &zone.biome.row().look;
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
            libretrv_store::WorldKind::Adventure => Some(Self {
                recipe: world.recipe?,
                ..Self::new(ZoneLevel::new(world.tier?)?, seed)
            }),
            libretrv_store::WorldKind::SkyRealm => Some(Self {
                recipe: world.recipe?,
                ..Self::sky(seed)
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
        }
    }

    /// The store's kind of the world.
    #[must_use]
    pub fn kind(&self) -> libretrv_store::WorldKind {
        match self.realm {
            Realm::Adventure => libretrv_store::WorldKind::Adventure,
            Realm::Sky => libretrv_store::WorldKind::SkyRealm,
        }
    }

    /// The store's tier of the world: its tier for an adventure world, none for the Sky Realm,
    /// whose zone level would be taken for a tier's world.
    #[must_use]
    pub fn stored_tier(&self) -> Option<u8> {
        (self.realm == Realm::Adventure).then_some(self.tier.get())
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
