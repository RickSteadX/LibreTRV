//! Adventure worlds of a tier: their zone levels and the recipes troved makes them from
//! (docs/worlds-plan.md step W3).
//!
//! A tier is a zone level ([`ZoneLevel`]), 0 Novice to 15 Uber 12: the power rank the atlas asks of
//! a player, the level's name and its recommended levels (FACT, the exe's tables,
//! docs/research/w1-world-change-and-atlas.md section 4). There is one adventure world per tier,
//! made on first need and kept until an admin makes it anew (the owner's choice;
//! [`crate::Registry::tier_world`], [`crate::Registry::admin_regenerate`]).
//!
//! A world of a tier is its [`TierWorld`]: the tier, the seed and the version of the built-in
//! [`Recipe`] it was made with, the three the store keeps. A recipe is troved's own: the hex grid
//! and the zones of the client's layout ([`crate::zones`]), each with its placement and what the
//! client shows of it, its name, biome, colour, lighting, weather and tags. The names and assets
//! are the game's ([`Biome`], FACT from the install); every number is ours. Each recipe has:
//!
//! - the world's edge: a ring zone of [`Biome::Sea`] from ring [`EDGE_RING`] outward;
//! - the starting region: the spawn's hex and its six neighbours, each a fixed zone of the
//!   starting zone ([`START_OBJECTIVE`], tagged `startingzone` and `peaceful`), so the spawn
//!   ([`Recipe::spawn`]) is in it whatever the seed;
//! - between them, a weighted zone for each of the tier's biomes ([`biomes_of`]).
//!
//! The same [`TierWorld`] gives the same layout every time. A change to a built-in recipe takes a
//! new version ([`RECIPE_VERSION`]): a world keeps the version it was made with until an admin
//! makes it anew, and [`Recipe::of`] builds every version a world may hold.

use std::fmt;

use crate::zones::{CellSeeds, Hex, Placement, ScenarioSpec, ZoneLayout, ZoneRule};

/// A zone level: the tier of an adventure world, 0 (Novice) to 15 (Uber 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ZoneLevel(u8);

/// The power rank each zone level asks for (FACT, the table `FUN_140953a10` reads at
/// `0x141169270`): what a `ZoneRankPowerRank` requirement of the atlas compares the player's with.
const POWER_RANKS: [i64; 16] = [
    0, 60, 100, 160, 250, 400, 550, 700, 900, 1_200, 2_500, 5_000, 10_000, 15_000, 30_000, 42_500,
];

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

    /// Whether a player of `power_rank` may enter a world of the level: the atlas's
    /// `ZoneRankPowerRank` requirement of the level passes when the player's power rank reaches
    /// the level's (FACT: `FUN_140859c30` compares the player's power rank, `FUN_1408146d0`, with
    /// the bound `FUN_1408466e0` sets from [`ZoneLevel::power_rank`], by the comparison `Min`,
    /// which that function sets too). The atlas draws the lock by this rule and troved refuses a
    /// join by it ([`crate::Registry::tier_admission`]).
    #[must_use]
    pub fn admits(self, power_rank: i64) -> bool {
        power_rank >= self.power_rank()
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

/// A biome of troved's adventure worlds. Its names and assets are the game's: the zone name key in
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
}

impl Biome {
    /// Every biome.
    pub const ALL: [Self; 12] = [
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
    ];

    /// A short name, for zone keys and logs (ours).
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
        }
    }

    /// The zone name the map shows, an `$Objective_*` key of the install's language table (FACT,
    /// the keys; the choice ours).
    #[must_use]
    pub fn objective(self) -> &'static str {
        match self {
            Self::Sea => "$Objective_SeaofRegret",
            Self::Highlands => "$Objective_MedievalHighlands",
            Self::Peaceful => "$Objective_PeacefulHills",
            Self::Undead => "$Objective_CursedVale",
            Self::Fae => "$Objective_FaeForest",
            Self::Frontier => "$Objective_DesertFrontier",
            Self::Tundra => "$Objective_Permafrost",
            Self::Candy => "$Objective_Candoria",
            Self::Dragon => "$Objective_DragonfirePeaks",
            Self::Radiant => "$Objective_RadiantRuins",
            Self::Dino => "$Objective_SaurianSwamp",
            Self::Giantlands => "$Objective_Giantlands",
        }
    }

    /// The zone's lighting, one of the install's 36 `prefabs/zonelighting` prefabs (FACT, the
    /// prefabs; the choice ours, for the two-level biome the official one's, OBSERVED in the
    /// capture of 2026-10-26).
    #[must_use]
    pub fn lighting(self) -> &'static str {
        match self {
            Self::Sea => "prefabs/zonelighting/default",
            Self::Highlands => "prefabs/zonelighting/forest",
            Self::Peaceful => "prefabs/zonelighting/peaceful",
            Self::Undead => "prefabs/zonelighting/undead",
            Self::Fae => "prefabs/zonelighting/fae",
            Self::Frontier => "prefabs/zonelighting/desert",
            Self::Tundra => "prefabs/zonelighting/frost",
            Self::Candy => "prefabs/zonelighting/candy",
            Self::Dragon => "prefabs/zonelighting/dragon",
            Self::Radiant => "prefabs/zonelighting/radiant",
            Self::Dino | Self::Giantlands => "prefabs/zonelighting/dinosaur",
        }
    }

    /// The zone's weather, one of the install's 15 `prefabs/zonefx` prefabs, or none (FACT, the
    /// prefabs; the choice ours).
    #[must_use]
    pub fn weather(self) -> Option<&'static str> {
        match self {
            Self::Sea => Some("prefabs/zonefx/rain"),
            Self::Fae => Some("prefabs/zonefx/pollen"),
            Self::Frontier => Some("prefabs/zonefx/duststorm"),
            Self::Tundra => Some("prefabs/zonefx/snow"),
            Self::Dragon => Some("prefabs/zonefx/embers"),
            Self::Highlands
            | Self::Peaceful
            | Self::Undead
            | Self::Candy
            | Self::Radiant
            | Self::Dino
            | Self::Giantlands => None,
        }
    }

    /// The zone's colour on the map (f11), as `0xRRGGBBAA`: red in the high byte, the form the
    /// official zones hold, some with alpha 0, which the map's fill drops (OBSERVED, the zones of
    /// the official adventure worlds of four goldens, each biome's alike; FACT, the fill takes
    /// three bytes and an opaque alpha, research/w2-zone-layout-and-map.md section 5). The radiant
    /// ruins' is ours: no golden holds the biome.
    #[must_use]
    pub fn colour(self) -> u32 {
        match self {
            Self::Sea => 0x3b89_a200,
            Self::Highlands => 0x49ad_12ff,
            Self::Peaceful => 0x4761_00ff,
            Self::Undead => 0x3f48_74ff,
            Self::Fae => 0x0c33_25ff,
            Self::Frontier => 0xff4a_24ff,
            Self::Tundra => 0xdae8_f0ff,
            Self::Candy => 0xefa7_c300,
            Self::Dragon => 0x5325_1000,
            Self::Radiant => 0xe8c5_5aff,
            Self::Dino => 0x2174_34ff,
            Self::Giantlands => 0x289b_85ff,
        }
    }

    /// The zone's sprite on the map (f13), a `KWorldMapSpriteType` (FACT, the enum's names in the
    /// exe at `0x141365a98`: 18 `biome_forest`, 19 `biome_candy`, 20 `biome_fae`, 21
    /// `biome_frontier`, 24 `biome_tundra`, 25 `biome_peaceful`, 26 `biome_dragon`, 27
    /// `biome_undead`, 28 `biome_radiant`, 29 `biome_dinosaur`, 35 `biome_giantland`; the map draws
    /// a biome's sprite at each of its zone's cells, `FUN_14052e530`). The sea keeps the field's
    /// default, 4 (`tower`), as the official sea zones do, which the map does not mark (OBSERVED).
    #[must_use]
    pub fn sprite(self) -> i32 {
        match self {
            Self::Sea => 4,
            Self::Highlands => 18,
            Self::Candy => 19,
            Self::Fae => 20,
            Self::Frontier => 21,
            Self::Tundra => 24,
            Self::Peaceful => 25,
            Self::Dragon => 26,
            Self::Undead => 27,
            Self::Radiant => 28,
            Self::Dino => 29,
            Self::Giantlands => 35,
        }
    }

    /// The zone's music (f5), a state of the exe's music table (FACT, the table at `0x1410cea20`
    /// names each state's biome: 01 Highlands, 02 Frontier, 03 Tundra, 04 Fae, 05 Undead, 06
    /// Dragon, 08 Candoria, 09 Radiant, 10 Dinosaur, 12 Giantlands). The official peaceful hills
    /// hold the highlands' and the sea the undead's (OBSERVED).
    #[must_use]
    pub fn music(self) -> &'static str {
        match self {
            Self::Highlands | Self::Peaceful => "Set_State_mus_biome_01",
            Self::Frontier => "Set_State_mus_biome_02",
            Self::Tundra => "Set_State_mus_biome_03",
            Self::Fae => "Set_State_mus_biome_04",
            Self::Sea | Self::Undead => "Set_State_mus_biome_05",
            Self::Dragon => "Set_State_mus_biome_06",
            Self::Candy => "Set_State_mus_biome_08",
            Self::Radiant => "Set_State_mus_biome_09",
            Self::Dino => "Set_State_mus_biome_10",
            Self::Giantlands => "Set_State_mus_biome_12",
        }
    }

    /// Whether the biome's ground has two levels, one over the other: the map then draws its
    /// dungeons' markers from a second set of sprites, one per level (zone f29; FACT,
    /// `FUN_1407cd070`; OBSERVED only in the zones of the official two-level biome,
    /// research/w2-zone-layout-and-map.md section 6).
    #[must_use]
    pub fn two_levels(self) -> bool {
        self == Self::Giantlands
    }
}

impl fmt::Display for Biome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The newest version of the built-in recipes, the one a world of a tier is made with. Version 2
/// adds the two-level biome to the tiers from Uber 9 up and gives every biome of a tier the same
/// share of the weighted cells; version 3 takes the radiant ruins out of every tier, as the
/// owner chose: the biome is the Radiant Ruins world's alone.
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
pub const START_TAGS: [&str; 2] = ["startingzone", "peaceful"];

/// The hex size of a recipe's grid in blocks, x and z (ours).
const HEX_SIZE: [f32; 2] = [128.0, 128.0];

/// The jitter factor of its cells' sites (ours).
const JITTER_FACTOR: f32 = 0.8;

/// The scale of its weighted zones' noise (ours).
const NOISE_SCALE: [f32; 2] = [256.0, 256.0];

/// A biome zone's weight (ours: the tier's biomes alike; from version 2 the first and the last
/// take one less and one more, [`Recipe::of`]).
const BIOME_WEIGHT: i32 = 2;

/// The tier's biomes in the newest recipes, in the order a recipe lists them (ours): those of
/// version 2 but the radiant ruins, which belong to the Radiant Ruins world alone (the owner's
/// choice of 2026-10-26).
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
/// from Uber 9 (tier 12) the two-level biome too, as the official Uber 9 world of the capture of
/// 2026-10-26 holds it (OBSERVED, the only world read that does).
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
}

impl ZoneRecipe {
    /// The zone's lighting (f6).
    #[must_use]
    pub fn lighting(&self) -> &'static str {
        self.biome.lighting()
    }

    /// The zone's weather (f15), or none.
    #[must_use]
    pub fn weather(&self) -> Option<&'static str> {
        self.biome.weather()
    }

    /// The zone's colour on the map (f11).
    #[must_use]
    pub fn colour(&self) -> u32 {
        self.biome.colour()
    }

    /// The zone's sprite on the map (f13).
    #[must_use]
    pub fn sprite(&self) -> i32 {
        self.biome.sprite()
    }

    /// The zone's music (f5).
    #[must_use]
    pub fn music(&self) -> &'static str {
        self.biome.music()
    }

    /// Whether the map draws the zone's dungeons with a marker per level (f29): a zone of a
    /// two-level biome ([`Biome::two_levels`]).
    #[must_use]
    pub fn two_levels(&self) -> bool {
        self.biome.two_levels()
    }

    /// Whether the map labels and marks the zone (f14): every zone of a recipe but the sea at its
    /// edge, as the official sea zones are not (OBSERVED).
    #[must_use]
    pub fn on_map(&self) -> bool {
        self.role != ZoneRole::Edge
    }

    /// The zone's biome path (f1), which the client only prints (FACT, its `getbiome` debug
    /// command): `biome/<name>` (ours).
    #[must_use]
    pub fn biome_path(&self) -> String {
        format!("biome/{}", self.biome)
    }

    /// The zone's key (f24): `adventure/<biome>`, `adventure/start` for the starting zone (ours,
    /// in the official form).
    #[must_use]
    pub fn key(&self) -> String {
        match self.role {
            ZoneRole::Start => "adventure/start".to_owned(),
            ZoneRole::Edge | ZoneRole::Biome => format!("adventure/{}", self.biome),
        }
    }
}

/// Why a player may not enter the adventure world of a tier ([`crate::Registry::tier_admission`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TierRefusal {
    /// The player is in no world, so its power rank is not known.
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
    /// The recipe has a zone the client lays out by a placement troved does not use.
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
        };
        let mut zones = vec![zone(
            ZoneRole::Edge,
            ZoneRule::new(Placement::Ring, EDGE_RING, EDGE_RING),
            Biome::Sea,
            Biome::Sea.objective(),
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
                biome.objective(),
                &[][..],
            ));
        }
        Self {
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

    /// Where players arrive, x and z in blocks: the centre of the spawn's hex, the origin.
    #[must_use]
    pub fn spawn(&self) -> [f32; 2] {
        Hex::ORIGIN.centre(self.hex_size)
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
            let weather_ok = zone
                .weather()
                .is_none_or(|path| path.starts_with("prefabs/zonefx/"));
            if !zone.name.starts_with("$Objective_")
                || !zone.lighting().starts_with("prefabs/zonelighting/")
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

/// An adventure world of a tier, as the store keeps it: its tier, its seed and the version of the
/// recipe it was made with. The same three give the same world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TierWorld {
    /// The tier.
    pub tier: ZoneLevel,
    /// The seed of its layout and its ground (world definition f4).
    pub seed: u32,
    /// The version of its recipe.
    pub recipe: u32,
}

impl TierWorld {
    /// A world of `tier` from `seed` and the newest recipe.
    #[must_use]
    pub fn new(tier: ZoneLevel, seed: u32) -> Self {
        Self {
            tier,
            seed,
            recipe: RECIPE_VERSION,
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

    /// The world of a tier a store row describes: an adventure world with a tier, a seed and a
    /// recipe version, the seed one a `u32` holds; `None` for any other row.
    #[must_use]
    pub fn of_row(world: &trove_store::World) -> Option<Self> {
        if world.kind != trove_store::WorldKind::Adventure {
            return None;
        }
        Some(Self {
            tier: ZoneLevel::new(world.tier?)?,
            seed: u32::try_from(world.seed?).ok()?,
            recipe: world.recipe?,
        })
    }

    /// Its recipe.
    ///
    /// # Errors
    ///
    /// [`RecipeError::UnknownVersion`] for a version no built-in recipe has (a store written by
    /// a newer troved).
    pub fn recipe(&self) -> Result<Recipe, RecipeError> {
        Recipe::of(self.tier, self.recipe)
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
