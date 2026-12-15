//! The world data: `WORLD_DATA` and the world definition its field 1 carries
//! (docs/research/w2-zone-layout-and-map.md sections 1 and 2).
//!
//! The client lays out a world's zones from this object alone, the seed, the hex grid and the
//! zones' rules (FACT, w2 sections 3 and 4), and its world map draws that layout (w2 section 5).
//! [`WorldDefinition::layout`] gives libretrv-world's [`ScenarioSpec`] of the same numbers, so the
//! zones trvd generates its ground from ([`libretrv_world::zones::ZoneLayout`]) are the zones the
//! client computes and draws.
//!
//! The object is built field by field against the component schema's classes
//! ([`WORLD_DEFINITION_CLASS`], [`SCENARIO_CLASS`], [`ZONE_CLASS`]), FACT from the exe's
//! constructors and visitors. trvd writes the fields below and leaves every other at the
//! client's constructor default, since the reader leaves a field the stream lacks as it is (FACT,
//! docs/research/protocol-map/encoding.md section 3). The official server writes every field
//! (OBSERVED). Of those trvd leaves out, the layout and the map read only the scenario's f26 and
//! f27, whose role is UNKNOWN and whose default (0, 0) S1's worlds hold too (FACT, w2 sections 1
//! to 5; OBSERVED); what the others do is UNKNOWN.
//!
//! | Class | Field | trvd writes | Basis |
//! |---|---|---|---|
//! | world | f0 | the world id, as `WORLD_DATA` field 0 | OBSERVED |
//! | world | f4 | the seed | FACT |
//! | world | f7, f10 | the world's name key, the scenario's name | OBSERVED forms; FACT for f10 |
//! | world | f13 | the cell-seed mode | FACT |
//! | world | f14, f15 | the zone level, the spawn column | FACT; INFERRED for f15 |
//! | world | f25 | the zone level a requirement of the world takes, the tier | FACT; OBSERVED the tier |
//! | world | f17 | a club's world's club, left out elsewhere | FACT |
//! | world | f8 | the scenario | FACT |
//! | scenario | f2, f3, f5, f7, f12 | the zones, the ring split, the hex size, the noise scale, the jitter | FACT |
//! | scenario | f10, f19 | the world mode, the display key | OBSERVED |
//! | zone | f3, f4, f19 | the placement | FACT |
//! | zone | f0, f1, f2, f6, f11, f14, f15, f17, f24 | name, biome, level, lighting, colour, map flag, effects, tags, key | FACT and OBSERVED, as the schema marks each |
//! | zone | f5, f13 | music, map sprite | FACT, the exe's tables; OBSERVED forms |
//! | zone | f29 | 1 for a zone whose dungeons stand on two levels | FACT; OBSERVED in the two-level biome |
//! | zone | f27, f28 | an official zone's invaders (`InvaderData`) and `playereffects` objects, its template's; left out elsewhere | OBSERVED (the Uplands') |
//! | zone | f8, f9, f10, f18, f22, f26 | an official zone's: its dungeon list, layers, loot tables, clouds and two UNKNOWN numbers; left out in trvd's own recipes | OBSERVED |
//! | scenario | f0, f1, f6 | the Sky Realm's, the tutorial's, a coin game's and a club world's: its name, the global loot tables and its services; left out elsewhere | OBSERVED |
//! | scenario | f18 | a coin game's combat mode, 2 Minigame; left out elsewhere | FACT, OBSERVED |
//! | world | f26 | a coin game's map; left out elsewhere | OBSERVED |
//!
//! An adventure world of a tier gets its definition from its recipe
//! ([`WorldDefinition::adventure`]), in the forms the official worlds of a tier hold (OBSERVED,
//! a capture of three worlds of levels 0, 3 and 12): its name key
//! `<the level's key> $AdventureWorld`, the scenario's name `adventureportal_zonelevel_<level>`,
//! the display key `$AdventureWorld`, mode 12, the level in f14 and f25 and the spawn's `y` -1.
//! From recipe version 4 its zones are the official world's of its tier, each with every field
//! of its template (data/adventure_worlds.yaml) and the live events' layers
//! ([`libretrv_world::worlds::Recipe::with_events`]).
//!
//! The Shadow Tower's lobby and a run's world get one zone over the whole world, but a run's
//! Pinnacle, whose pad is a fixed zone of its floor's name (`$Objective_ShadowPinnacle`, the
//! Daughter's `$Objective_AltaroftheMoon`; FACT the keys) ([`WorldDefinition::tower`]): mode 12, which the client takes (OBSERVED), the tower's keys
//! (FACT keys; INFERRED slots), the hubs' levels in the lobby and the floor's in a run (its floor
//! set's, INFERRED a zone level) where a world of a tier has its tier's; the Pinnacle's zone the
//! official one's biome, music and lighting, its floor's ([`PINNACLE_BIOME`], [`PINNACLE_MUSIC`],
//! OBSERVED 103-463), the lobby its music, the rooms before a Pinnacle none (UNKNOWN).
//!
//! The Sky Realm gets its definition from its recipe too ([`WorldDefinition::adventure`]), in the
//! official world's forms (OBSERVED, the Radiant Ruins capture's whole `WORLD_DATA`): `$SkyRealm`
//! in f7 and the display key, `skyrealm` its scenario's name and the world change's portal key,
//! `SkyRealm` the scenario's f0, the five global loot tables in f1, the respawn service
//! `respawn_releasable` in f6, mode 12, level 4, and each zone's f8, f9, f18, f22 and f26
//! ([`libretrv_world::worlds::SKY_ZONES`]).
//!
//! A tutorial world gets its definition from its recipe as well ([`WorldDefinition::adventure`]),
//! in the official `$Tutorial` world's forms (OBSERVED, the new-account capture's whole
//! `WORLD_DATA`): `$Tutorial` in f7, `adventureportal_tutorial` its scenario's name and portal
//! key, `Adventure World` the scenario's f0, the four global loot tables but the holiday's in f1,
//! the respawn service `respawn_releasable` in f6, the display key `$AdventureWorld`, mode 0 (the
//! world type Tutorial, FACT the exe's table), level 0, and each zone's template's fields. The
//! zones' f28 (`playereffects`, the tutorial's block hints) is left out (ours: no class of it is
//! built).
//!
//! A coin game's world ([`WorldDefinition::minigame`]) is the official one's (OBSERVED, the
//! captured game's whole `WORLD_DATA`): `$Minigame` in f7 and the display key, the portal key
//! `minigame_pickup` its scenario name, `Minigame` the scenario's f0, the global loot tables, its
//! five services, mode 14, level 0 with no requirement level, hexes of 200, its three empty zones,
//! combat mode 2 and its map in f26.
//!
//! A club's world ([`WorldDefinition::club`]) is the official one's (OBSERVED, the 2026-12-05
//! capture's three club world entries): the club's name in f7, its club in f17, which the
//! client's club checks compare (FACT), `clubworld_deepsea` its scenario name and portal key
//! (a vault club's `clubworld_storage`), `First Scenario` the scenario's f0 and `$FirstScenario`
//! its display (`Storage Club`, `$StorageClub`), the global loot tables, its respawn service, mode
//! 11 Home (15 Storage), level 0 with no requirement level, and the float cell seeds (f13 false).
//! Its grid and zones are its template's ([`libretrv_world::club_world`]): template 2's the
//! official ones, each zone with every field the capture shows; template 1's (ours) one ring zone
//! of its biome on hexes of 128 with no jitter and the integer cell seeds.

use libretrv_codec::{Message, RawMessage};
use libretrv_entity::{Obj, ObjectBuilder, POLYMORPHIC, Val};
use libretrv_store::WorldKind;
use libretrv_world::club_world::{ClubTemplate, ClubZone, Ground};
use libretrv_world::tower::PinnacleZone;
use libretrv_world::worlds::{Realm, Recipe, TierWorld, ZoneLevel};
use libretrv_world::zones::{CellSeeds, Placement, ScenarioSpec, ZoneRule};

use super::wire;

/// The world definition's class in the component schema. It has no name of its own in the exe
/// (FACT: its vtable's name slot is the generic `FUN_140920e80`), so it takes the export's form,
/// its constructor's address.
pub const WORLD_DEFINITION_CLASS: &str = "class_14094d980";

/// The scenario's class (FACT, the exe's name).
pub const SCENARIO_CLASS: &str = "Scenario";

/// A zone's class (FACT, the exe's name).
pub const ZONE_CLASS: &str = "ScenarioObjective";

/// The class of a zone's invaders, f27's elements (FACT, the schema).
pub const INVADER_CLASS: &str = "InvaderData";

/// The class f28's polymorphic objects name, the zone's player effects (FACT, a scheduled event
/// class of the exe; OBSERVED as f28's f0).
pub const PLAYER_EFFECTS_CLASS: &str = "playereffects";

/// Scenario f10 of an adventure world (OBSERVED in S1; a hub's is 10, the kind `NM_WORLD_INFO`
/// field 4 carries for it).
pub const ADVENTURE_MODE: i32 = 12;

/// The zone level of a world that has none: world definition f14's default (FACT, the
/// constructor), which makes a position's level its zone's (`FUN_14092d250`), and f25's.
pub const NO_ZONE_LEVEL: i32 = -1;

/// Scenario f19 of an adventure world, and the end of its world definition's f7 (OBSERVED).
pub const ADVENTURE_DISPLAY: &str = "$AdventureWorld";

/// Zone f29 of a zone whose dungeons stand on two levels (FACT, the map's marker pick
/// `FUN_1407cd070`, research/w2-zone-layout-and-map.md section 6).
pub const TWO_LEVELS: i64 = 1;

/// The Shadow Tower's name and display key, world definition f7 and scenario f19 (FACT, the
/// language's "Shadow Tower").
pub const TOWER_DISPLAY: &str = "$ShadowTower";

/// The scenario name and the zone of the Shadow Tower's lobby: the lobby portal's world key
/// (FACT) and the atlas item's name.
pub const LOBBY_SCENARIO: (&str, &str) = (
    "shadowtower_lobby",
    "$prefabs_placeable_portal_shadowtower_lobby_name",
);

/// The scenario name and the zone of a run's world: the floors' scenario of floor_sets and the
/// tower's portals (FACT), and the objective of a Shadow Dungeon (FACT).
pub const RUN_SCENARIO: (&str, &str) = ("shadow_dungeon", "$Objective_ShadowDungeon");

/// A Pinnacle's zone's biome, zone f1 (OBSERVED, 103-463: 6 of 6).
pub const PINNACLE_BIOME: &str = "biome/endoftheworld_higher";

/// A Pinnacle's zone's music, zone f5, the lobby's too (OBSERVED, 103-463: the lobby and 6 of 6
/// Pinnacles, no other music cue).
pub const PINNACLE_MUSIC: &str = "Set_State_mus_dungeon_shadow_arena";

/// The least depth of a run's hexes when its Pinnacle has a zone of its own, in pads: with it,
/// every block of the row of pads is nearest a site of the row of hexes at r = 0 (ours).
const PINNACLE_HEX_MIN_DEPTH: f32 = 2.0;

/// The Sky Realm's name and display key, world definition f7 and scenario f19 (OBSERVED).
pub const SKY_DISPLAY: &str = "$SkyRealm";

/// The Sky Realm's scenario name, world definition f10 and the world change's portal key
/// (OBSERVED, `WORLD_TRANSFER` f6 and the atlas item's key).
pub const SKY_SCENARIO: &str = "skyrealm";

/// The Sky Realm's scenario f0 (OBSERVED; the hub's is `Hub`).
const SKY_SCENARIO_NAME: &str = "SkyRealm";

/// The Sky Realm's scenario f1: the global loot tables (OBSERVED, the same five as the hub's).
const GLOBAL_LOOT_TABLES: [&str; 5] = [
    "LootTable_GlobalDrops",
    "LootTable_Cubits",
    "LootTable_NPCType",
    "LootTable_GlobalHarvesting",
    "LootTable_GlobalHoliday",
];

/// The Sky Realm's scenario f6: its respawn controller, `respawn_releasable` (OBSERVED; the hub's
/// is `respawn_hub`).
pub const SKY_RESPAWN: (&str, &str) = ("respawn_controller", "respawn_releasable");

/// The tutorial world's name key, world definition f7 (OBSERVED).
pub const TUTORIAL_DISPLAY: &str = "$Tutorial";

/// The tutorial world's scenario name, world definition f10, and its world change's portal key
/// (OBSERVED).
pub const TUTORIAL_SCENARIO: &str = "adventureportal_tutorial";

/// The tutorial world's scenario f0 (OBSERVED).
const TUTORIAL_SCENARIO_NAME: &str = "Adventure World";

/// Scenario f10 of the tutorial world: the world type Tutorial (FACT, the exe's world types;
/// OBSERVED 0).
pub const TUTORIAL_MODE: i32 = 0;

/// A coin game's name and display key, world definition f7 and scenario f19 (OBSERVED).
pub const MINIGAME_DISPLAY: &str = "$Minigame";

/// A coin game's scenario name, world definition f10 and the world change's portal key
/// (OBSERVED: `WORLD_TRANSFER` f6 and the portal's 0x134 f20).
pub const MINIGAME_SCENARIO: &str = "minigame_pickup";

/// A coin game's scenario f0 (OBSERVED).
const MINIGAME_SCENARIO_NAME: &str = "Minigame";

/// Scenario f10 of a coin game's world, the world type Minigame (OBSERVED 14).
pub const MINIGAME_MODE: i32 = 14;

/// Scenario f18 of a coin game: the combat mode Minigame (FACT: the scenario visitor
/// `FUN_140948080` keeps it as the combat mode, 0 None, 1 PVP, 2 Minigame; OBSERVED 2).
const MINIGAME_COMBAT: i32 = 2;

/// Scenario f18 of a PvP match: the combat mode PVP (FACT, as [`MINIGAME_COMBAT`]).
const PVP_COMBAT: i32 = 1;

/// A PvP match's scenario f0 (ours).
const PVP_SCENARIO_NAME: &str = "PVP";

/// A PvP match's scenario f6: the coin game's respawn and scoreboard services (ours: a match
/// plays no pickups).
const PVP_SERVICES: [(&str, &str); 2] = [
    ("respawn_controller", "respawn_minigame"),
    ("scoreboard", "scoreboard"),
];

/// A coin game's scenario f6: its services by name and kind (OBSERVED).
const MINIGAME_SERVICES: [(&str, &str); 5] = [
    ("respawn_controller", "respawn_minigame"),
    ("minigame_pickup", "minigame_pickup"),
    ("minigame_rules_pickup", "minigame_rules_pickup"),
    ("minigame_arena_pickup", "minigame_arena_pickup"),
    ("scoreboard", "scoreboard"),
];

/// A coin game's zones: name, placement mode, its numbers, map sprite and key (OBSERVED: the
/// centre a ring zone, two plains of one hex each, all `biome/empty` with the battle lighting
/// and clouds, the coin music and the tag `pvp`).
const MINIGAME_ZONES: [(&str, ZoneRule, i32, &str); 3] = [
    (
        "$Objective_CTFBattlefield",
        ZoneRule::new(Placement::Fixed, 0, 0),
        36,
        "minigame/minigame_center",
    ),
    (
        "$Objective_OpenPlains",
        ZoneRule::new(Placement::Ring, 1, 1),
        10,
        "minigame/minigame_plains",
    ),
    (
        "$Objective_OpenPlains",
        ZoneRule::new(Placement::Ring, 2, 2),
        10,
        "minigame/minigame_plains",
    ),
];

/// A coin game's zones' look: biome, lighting, music, clouds, map colour (`0xRRGGBBAA`) and tag
/// (OBSERVED).
const MINIGAME_LOOK: [&str; 5] = [
    "biome/empty",
    "prefabs/zonelighting/battle",
    "Set_state_music_type_minigame_coin",
    "prefabs/zoneclouds/battle",
    "pvp",
];

/// See [`MINIGAME_LOOK`].
const MINIGAME_COLOUR: u32 = 0x45B7_BF00;

/// A coin game's zones' f22 and f26 (OBSERVED 1 and 0.0, UNKNOWN meaning).
const MINIGAME_ZONE_UNKNOWN: (i32, f32) = (1, 0.0);

/// A coin game's grid: hexes of 200, noise of 300, no jitter, ring zones drawn (OBSERVED).
const MINIGAME_GRID: (f32, f32) = (200.0, 300.0);

/// The world service class of scenario f6's elements (FACT, the exe's name).
const SERVICE_CLASS: &str = "ScenarioService";

/// Why a body here is never refused.
const IN_SCHEMA: &str = "the world definition's fields are in the component schema, of their types";

/// The world definition trvd sends: what the client lays the world out from and what its world
/// map shows (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldDefinition {
    /// f0: the world's id on the wire, as `WORLD_DATA` field 0 carries it.
    pub id: i64,
    /// f7: a text key naming the world (OBSERVED: `$Hub` in the hub, as its scenario's f19).
    pub name: String,
    /// f10: the scenario's name, which a debug command prints (FACT `FUN_140471f60`).
    pub scenario_name: String,
    /// f4: the seed of the zone grid and of the scenario (FACT `FUN_140952ef0`).
    pub seed: u32,
    /// f13: how a hex's seed is made, [`CellSeeds::Integer`] written as true (FACT `FUN_1409530e0`).
    pub cell_seeds: CellSeeds,
    /// f14: the world's zone level; [`NO_ZONE_LEVEL`] for none.
    pub level: i32,
    /// f15: INFERRED the spawn column, `y` -1 for on the ground (w2 section 2).
    pub spawn: [i32; 3],
    /// f25: the zone level a requirement takes when its by-world flag is set (FACT
    /// `FUN_140858ac0`); OBSERVED the tier in a world of a tier, [`NO_ZONE_LEVEL`] in the hub.
    pub requirement_level: i32,
    /// f17: a club's world's club, 0 for none (and left out).
    pub club: i64,
    /// f26: a coin game's map, empty for none (and left out).
    pub map: String,
    /// f8: the scenario.
    pub scenario: Scenario,
}

/// The scenario: the hex grid, the zones and how the client names the world.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    /// f0: the scenario's own name, or empty (left out).
    pub name: String,
    /// f1: the loot tables, or none (left out).
    pub loot_tables: Vec<String>,
    /// f6: the world services by name, each with its kind (`respawn_controller`,
    /// `respawn_releasable`), or none (left out).
    pub services: Vec<(String, String)>,
    /// f19: the world's display key (OBSERVED: `$Hub`, `$AdventureWorld`).
    pub display: String,
    /// f10: the world mode, 10 for a hub or [`ADVENTURE_MODE`].
    pub mode: i32,
    /// f5: the hex size in blocks along x and z.
    pub hex_size: [f32; 2],
    /// f12: the jitter factor of the cells' sites.
    pub jitter_factor: f32,
    /// f7: the scale of the weighted zones' noise along x and z.
    pub noise_scale: [f32; 2],
    /// f3: whether ring zones share a ring by a random draw (true) or by angle.
    pub ring_random: bool,
    /// f2: the zones, in the order the layout takes them.
    pub zones: Vec<Zone>,
    /// f18: the combat mode, 0 for none (and left out).
    pub combat: i32,
    /// f13, UNKNOWN: the Everdark's false (OBSERVED; the adventure worlds' true), left out
    /// elsewhere.
    pub f13: Option<bool>,
}

/// A zone: its placement and how the client shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    /// f4, f3 and f19: the placement mode, its numbers and a scattered zone's count.
    pub rule: ZoneRule,
    /// f0: the zone's name, a `$Objective_*` text key (OBSERVED), the map's label.
    pub name: String,
    /// f1: a `biome/...` path, which the client only prints (FACT `FUN_140471910`).
    pub biome: String,
    /// f2: the zone's own level (FACT `FUN_14092d250`).
    pub level: i32,
    /// f6: a `prefabs/zonelighting/...` path (OBSERVED form).
    pub lighting: String,
    /// f5: the zone's music, a state of the exe's music table (OBSERVED form,
    /// `Set_State_mus_biome_<nn>`).
    pub music: String,
    /// f11: the zone's colour on the map, `0xRRGGBBAA` (OBSERVED form).
    pub colour: u32,
    /// f13: the zone's sprite on the map, a `KWorldMapSpriteType` (FACT, the exe's enum).
    pub sprite: i32,
    /// f14: whether the map labels the zone and marks it with its sprite (FACT, w2 section 5).
    pub on_map: bool,
    /// f15: a `prefabs/zonefx/...` path, or empty (OBSERVED forms).
    pub effects: String,
    /// f17: tags (OBSERVED: `peaceful`, `startingzone`, `hub`).
    pub tags: Vec<String>,
    /// f24: the zone's key, a path (OBSERVED form).
    pub key: String,
    /// f29: whether the map draws the zone's dungeons with a sprite pair per level
    /// ([`TWO_LEVELS`]); OBSERVED only in the zones of the two-level biome.
    pub two_levels: bool,
    /// f8: a `biome/gen/...` dungeon list, or empty (left out).
    pub dungeon_list: String,
    /// f9: `biome/gen/...` generation layers, or none (left out).
    pub layers: Vec<String>,
    /// f10: loot tables (`LootTable_Biome_*`), or none (left out).
    pub loot: Vec<String>,
    /// f18: a `prefabs/zoneclouds/...` path, or empty (left out).
    pub clouds: String,
    /// f22 and f26, UNKNOWN: an official zone's values, left out for trvd's own.
    pub unknown: Option<(i32, f32)>,
    /// f27: its invaders, each a prefab and its tags, or none (left out).
    pub invaders: Vec<(String, Vec<String>)>,
    /// f28: its `playereffects` objects, each its effects and its f1, or none (left out).
    pub player_effects: Vec<(Vec<String>, bool)>,
    /// f20 and f21, UNKNOWN: an official zone's sub-biomes and the number beside them (OBSERVED,
    /// the Everdark's `shadow_01` zone), left out when it has none.
    pub sub_biomes: (Vec<String>, i32),
}

impl Zone {
    /// A template-2 club world's zone `zone` with every field the official one holds (OBSERVED).
    fn of_club(zone: &ClubZone) -> Self {
        let strings = |list: &[&str]| list.iter().map(|&item| item.to_owned()).collect();
        Self {
            biome: zone.path.to_owned(),
            music: zone.music.to_owned(),
            lighting: zone.lighting.to_owned(),
            colour: zone.colour,
            sprite: zone.sprite,
            on_map: zone.on_map,
            effects: zone.effects.to_owned(),
            key: zone.key.to_owned(),
            dungeon_list: zone.dungeon_list.to_owned(),
            layers: strings(zone.layers),
            loot: strings(zone.loot),
            clouds: zone.clouds.to_owned(),
            unknown: Some((zone.f22, 0.0)),
            ..Self::bare(zone.rule, zone.name.to_owned())
        }
    }

    /// A zone named `name` of the placement `rule` and nothing else, every other field left
    /// out or at its default.
    fn bare(rule: ZoneRule, name: String) -> Self {
        Self {
            rule,
            name,
            biome: String::new(),
            level: 0,
            lighting: String::new(),
            music: String::new(),
            colour: 0,
            sprite: 0,
            on_map: false,
            effects: String::new(),
            tags: Vec::new(),
            key: String::new(),
            two_levels: false,
            dungeon_list: String::new(),
            layers: Vec::new(),
            loot: Vec::new(),
            clouds: String::new(),
            unknown: None,
            invaders: Vec::new(),
            player_effects: Vec::new(),
            sub_biomes: (Vec::new(), 0),
        }
    }
}

/// The portal key of a generated world of `realm` at zone level `tier`: its world definition's
/// f10, its world change's key, and the place its `requestWorld` objectives name
/// (`crate::world::host`'s world identity). An adventure world's names its level (OBSERVED), the
/// Sky Realm's, the tutorial's and the Everdark's are their own (OBSERVED each).
#[must_use]
pub fn portal_key(realm: Realm, tier: ZoneLevel) -> String {
    match realm {
        Realm::Adventure => format!("adventureportal_zonelevel_{}", tier.get()),
        Realm::Sky => SKY_SCENARIO.to_owned(),
        Realm::Tutorial => TUTORIAL_SCENARIO.to_owned(),
        Realm::Everdark => (libretrv_world::worlds::Everdark::builtin()
            .scenario
            .portal_key)
            .clone(),
    }
}

impl WorldDefinition {
    /// The definition of the adventure world `world` of a tier or the Sky Realm, whose id on the
    /// wire is `id`, from its recipe `recipe` (module docs): the recipe's grid and zones, the
    /// world's seed, the tier's level and key, and the spawn's column at `spawn` (x and z).
    #[must_use]
    pub fn adventure(id: i64, world: &TierWorld, recipe: &Recipe, spawn: [i32; 2]) -> Self {
        let level = i32::from(world.tier.get());
        let zones = recipe
            .zones
            .iter()
            .map(|zone| {
                let look = zone.look();
                let official = zone.official;
                Zone {
                    rule: zone.rule,
                    name: zone.name.to_owned(),
                    biome: zone.biome_path(),
                    level: i32::from(zone.level.get()),
                    lighting: look.lighting.clone(),
                    music: look.music.clone(),
                    colour: look.colour,
                    sprite: look.sprite,
                    on_map: zone.on_map(),
                    effects: look.weather.clone().unwrap_or_default(),
                    tags: zone.tags.iter().map(|&tag| tag.to_owned()).collect(),
                    key: zone.key(),
                    two_levels: zone.two_levels(),
                    dungeon_list: official.map_or("", |o| &o.dungeon_list).to_owned(),
                    layers: zone.layers.iter().map(|&layer| layer.to_owned()).collect(),
                    loot: official.map_or(Vec::new(), |o| o.loot.clone()),
                    clouds: look.clouds.clone().unwrap_or_default(),
                    unknown: official.map(|o| (o.f22, o.f26)),
                    invaders: (official.into_iter())
                        .flat_map(|o| &o.invaders)
                        .map(|invader| (invader.npc.clone(), invader.tags.clone()))
                        .collect(),
                    player_effects: (official.into_iter())
                        .flat_map(|o| &o.player_effects)
                        .map(|worn| (worn.effects.clone(), worn.f1))
                        .collect(),
                    sub_biomes: official.map_or((Vec::new(), 0), |o| (o.sub_biomes.clone(), o.f21)),
                }
            })
            .collect();
        let everdark = &libretrv_world::worlds::Everdark::builtin().scenario;
        let scenario_name = portal_key(recipe.realm, world.tier);
        let (name, display) = match recipe.realm {
            Realm::Adventure => (
                format!("{} {ADVENTURE_DISPLAY}", world.tier.name_key()),
                ADVENTURE_DISPLAY,
            ),
            Realm::Sky => (SKY_DISPLAY.to_owned(), SKY_DISPLAY),
            Realm::Tutorial => (TUTORIAL_DISPLAY.to_owned(), ADVENTURE_DISPLAY),
            Realm::Everdark => (everdark.display.clone(), everdark.display.as_str()),
        };
        // The Sky Realm's scenario names itself, lists the global loot tables and its respawn
        // service; the tutorial world's alike, without the holiday's table (OBSERVED both); the
        // Everdark's its own (data/everdark.yaml, OBSERVED).
        let strings = |list: &[&str]| list.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
        let pair = |(name, kind): (&str, &str)| vec![(name.to_owned(), kind.to_owned())];
        let (own_name, tables, services) = match recipe.realm {
            Realm::Adventure => (String::new(), Vec::new(), Vec::new()),
            Realm::Sky => (
                SKY_SCENARIO_NAME.to_owned(),
                strings(&GLOBAL_LOOT_TABLES),
                pair(SKY_RESPAWN),
            ),
            Realm::Tutorial => (
                TUTORIAL_SCENARIO_NAME.to_owned(),
                strings(&GLOBAL_LOOT_TABLES[..4]),
                pair(SKY_RESPAWN),
            ),
            Realm::Everdark => (
                everdark.name.clone(),
                everdark.loot.clone(),
                everdark.services.clone(),
            ),
        };
        let mode = match recipe.realm {
            Realm::Tutorial => TUTORIAL_MODE,
            Realm::Everdark => everdark.mode,
            Realm::Adventure | Realm::Sky => ADVENTURE_MODE,
        };
        // The Everdark's spawn field is the data's (OBSERVED, its own column's elsewhere).
        let spawn = match recipe.realm {
            Realm::Everdark => everdark.spawn_field,
            _ => [spawn[0], -1, spawn[1]],
        };
        Self {
            id,
            name,
            scenario_name,
            seed: world.seed,
            cell_seeds: recipe.layout().cell_seeds,
            level,
            spawn,
            requirement_level: level,
            club: 0,
            map: String::new(),
            scenario: Scenario {
                name: own_name,
                loot_tables: tables,
                services,
                display: display.to_owned(),
                mode,
                hex_size: recipe.hex_size,
                jitter_factor: recipe.jitter_factor,
                noise_scale: recipe.noise_scale,
                ring_random: recipe.ring_random,
                zones,
                combat: 0,
                f13: (recipe.realm == Realm::Everdark).then_some(everdark.f13),
            },
        }
    }

    /// The definition of the Shadow Tower's world `kind` (its lobby or a run's), whose id on the
    /// wire is `id`, with its spawn's column at `spawn` and, for a run, its floor's zone level
    /// `level` and its Pinnacle's pad and zone name `pinnacle` (module docs); `None` for another
    /// kind.
    #[must_use]
    pub fn tower(
        id: i64,
        kind: WorldKind,
        spawn: [i32; 2],
        level: Option<ZoneLevel>,
        pinnacle: Option<&PinnacleZone>,
    ) -> Option<Self> {
        let (scenario_name, zone) = match kind {
            WorldKind::TowerLobby => LOBBY_SCENARIO,
            WorldKind::Run => RUN_SCENARIO,
            _ => return None,
        };
        let level = level.map(|level| i32::from(level.get()));
        // The hubs' zones hold 0 under their worlds' -1 (OBSERVED, w2 section 7).
        let zone_level = level.unwrap_or(0);
        let named = |rule, name: &str| Zone {
            level: zone_level,
            ..Zone::bare(rule, name.to_owned())
        };
        // The lobby's music is the Pinnacles' (OBSERVED, 103-463: in the lobby and all six).
        let room = |rule| match kind {
            WorldKind::TowerLobby => Zone {
                music: PINNACLE_MUSIC.to_owned(),
                ..named(rule, zone)
            },
            _ => named(rule, zone),
        };
        // A Pinnacle's zone looks and sounds as the official ones (OBSERVED, 103-463: 6 of 6).
        let pinnacle_zone = |rule, pinnacle: &PinnacleZone| Zone {
            biome: PINNACLE_BIOME.to_owned(),
            music: PINNACLE_MUSIC.to_owned(),
            lighting: pinnacle.lighting.clone(),
            ..named(rule, &pinnacle.name)
        };
        // The first zone takes every hex no rule gives another (FACT, w2 section 4).
        let first = ZoneRule::new(Placement::Ring, 0, 0);
        let pinnacle = pinnacle.filter(|_| kind == WorldKind::Run);
        let (zones, hex_size) = match pinnacle {
            // A run of a Pinnacle alone: the world is its zone.
            Some(pinnacle) if pinnacle.pad == 0 => {
                (vec![pinnacle_zone(first, pinnacle)], [290.0; 2])
            }
            // The rooms stand in a row of pads along x from 0 (`libretrv_world::pads::PAD`). Hexes
            // two Pinnacle offsets wide put the rooms before it in hex (0, 0) and its pad in hex
            // (1, 0), a fixed zone's (ours; FACT the cells, w2 section 3). They are as deep as wide,
            // as every official world's (OBSERVED 115 and 150), and two pads deep at least: the
            // client cuts each cell from the sites around it in f32 (FUN_1408ad050), and hexes
            // far deeper than wide come out of it with edges missing or doubled (INFERRED).
            Some(pinnacle) => {
                let pad_size = libretrv_world::pads::PAD as f32;
                let wide = 2.0 * pinnacle.pad as f32 * pad_size / 3f32.sqrt();
                let fixed = ZoneRule::new(Placement::Fixed, 1, 0);
                let zones = vec![room(first), pinnacle_zone(fixed, pinnacle)];
                (zones, [wide, wide.max(PINNACLE_HEX_MIN_DEPTH * pad_size)])
            }
            // One zone: the grid's numbers do not matter (ours).
            None => (vec![room(first)], [290.0; 2]),
        };
        Some(Self {
            id,
            name: TOWER_DISPLAY.to_owned(),
            scenario_name: scenario_name.to_owned(),
            seed: 0,
            cell_seeds: CellSeeds::Integer,
            level: level.unwrap_or(NO_ZONE_LEVEL),
            spawn: [spawn[0], -1, spawn[1]],
            requirement_level: level.unwrap_or(NO_ZONE_LEVEL),
            club: 0,
            map: String::new(),
            scenario: Scenario {
                name: String::new(),
                loot_tables: Vec::new(),
                services: Vec::new(),
                display: TOWER_DISPLAY.to_owned(),
                mode: ADVENTURE_MODE,
                hex_size,
                jitter_factor: 0.0,
                noise_scale: [1.0; 2],
                ring_random: false,
                zones,
                combat: 0,
                f13: None,
            },
        })
    }

    /// The definition of the world of the club `club`, whose id on the wire is `id`, made of
    /// `template`, of world type `mode`, named `name`, with its spawn's column at `spawn` (module
    /// docs).
    #[must_use]
    pub fn club(
        id: i64,
        club: i64,
        mode: i32,
        name: String,
        template: &ClubTemplate,
        spawn: [i32; 2],
    ) -> Self {
        let zones = match template.ground() {
            Ground::Flat => {
                let look = &template.biome.row().look;
                vec![Zone {
                    biome: format!("biome/{}", template.biome),
                    lighting: look.lighting.clone(),
                    music: look.music.clone(),
                    colour: look.colour,
                    sprite: look.sprite,
                    on_map: true,
                    effects: look.weather.clone().unwrap_or_default(),
                    key: format!("club/{}", template.biome),
                    ..Zone::bare(template.zone(), look.objective.clone())
                }]
            }
            Ground::Land | Ground::Island => template.zones().map(Zone::of_club).collect(),
        };
        let layout = template.layout();
        let scenario = template.scenario();
        let (respawn, kind) = scenario.respawn;
        Self {
            id,
            name,
            scenario_name: scenario.portal_key.to_owned(),
            // The club's id, as the store's world row holds it (ours).
            seed: u32::try_from(club).unwrap_or_default(),
            cell_seeds: layout.cell_seeds,
            level: 0,
            spawn: [spawn[0], -1, spawn[1]],
            requirement_level: NO_ZONE_LEVEL,
            club,
            map: String::new(),
            scenario: Scenario {
                name: scenario.name.to_owned(),
                loot_tables: GLOBAL_LOOT_TABLES.iter().map(|&t| t.to_owned()).collect(),
                services: vec![(respawn.to_owned(), kind.to_owned())],
                display: scenario.display.to_owned(),
                mode,
                hex_size: layout.hex_size,
                jitter_factor: layout.jitter_factor,
                noise_scale: layout.noise_scale,
                ring_random: layout.ring_random,
                zones,
                combat: 0,
                f13: None,
            },
        }
    }

    /// The definition of a coin game's world, whose id on the wire is `id` and seed `seed`, on the
    /// map `map` (the table's path), its spawn's column at `spawn` (module docs).
    #[must_use]
    pub fn minigame(id: i64, seed: u32, map: &str, spawn: [i32; 2]) -> Self {
        let [biome, lighting, music, clouds, tag] = MINIGAME_LOOK;
        let zones = MINIGAME_ZONES
            .iter()
            .map(|&(name, rule, sprite, key)| Zone {
                biome: biome.to_owned(),
                lighting: lighting.to_owned(),
                music: music.to_owned(),
                colour: MINIGAME_COLOUR,
                sprite,
                on_map: true,
                tags: vec![tag.to_owned()],
                key: key.to_owned(),
                clouds: clouds.to_owned(),
                unknown: Some(MINIGAME_ZONE_UNKNOWN),
                ..Zone::bare(rule, name.to_owned())
            })
            .collect();
        let (hex, noise) = MINIGAME_GRID;
        Self {
            id,
            name: MINIGAME_DISPLAY.to_owned(),
            scenario_name: MINIGAME_SCENARIO.to_owned(),
            seed,
            cell_seeds: CellSeeds::Integer,
            level: 0,
            spawn: [spawn[0], -1, spawn[1]],
            requirement_level: NO_ZONE_LEVEL,
            club: 0,
            map: map.to_owned(),
            scenario: Scenario {
                name: MINIGAME_SCENARIO_NAME.to_owned(),
                loot_tables: GLOBAL_LOOT_TABLES.iter().map(|&t| t.to_owned()).collect(),
                services: (MINIGAME_SERVICES.iter())
                    .map(|&(name, kind)| (name.to_owned(), kind.to_owned()))
                    .collect(),
                display: MINIGAME_DISPLAY.to_owned(),
                mode: MINIGAME_MODE,
                hex_size: [hex; 2],
                jitter_factor: 0.0,
                noise_scale: [noise; 2],
                ring_random: true,
                zones,
                combat: MINIGAME_COMBAT,
                f13: None,
            },
        }
    }

    /// The definition of a PvP match's world: a coin game's ([`WorldDefinition::minigame`]) of
    /// world type 14 (FACT `PVP` in the exe's world types) whose scenario is the mode's `scenario`
    /// (FACT, the mode's portal's 0x134 f20, as a coin game's is its portal's), named `display`,
    /// combat mode PVP, with the respawn and scoreboard services (ours).
    #[must_use]
    pub fn pvp(id: i64, seed: u32, map: &str, spawn: [i32; 2], look: [&str; 2]) -> Self {
        let [scenario, display] = look;
        let mut definition = Self::minigame(id, seed, map, spawn);
        definition.name = display.to_owned();
        definition.scenario_name = scenario.to_owned();
        let played = &mut definition.scenario;
        played.name = PVP_SCENARIO_NAME.to_owned();
        played.display = display.to_owned();
        played.combat = PVP_COMBAT;
        played.services = (PVP_SERVICES.iter())
            .map(|&(name, kind)| (name.to_owned(), kind.to_owned()))
            .collect();
        definition
    }

    /// The layout the client computes from this definition, for [`libretrv_world::zones::ZoneLayout`]
    /// with [`WorldDefinition::seed`].
    #[must_use]
    pub fn layout(&self) -> ScenarioSpec {
        let scenario = &self.scenario;
        ScenarioSpec {
            hex_size: scenario.hex_size,
            jitter_factor: scenario.jitter_factor,
            noise_scale: scenario.noise_scale,
            ring_random: scenario.ring_random,
            cell_seeds: self.cell_seeds,
            zones: scenario.zones.iter().map(|zone| zone.rule).collect(),
        }
    }

    /// The object's bytes, `WORLD_DATA` field 1.
    ///
    /// The seed, a uint, travels plain on wire 1 as the official server writes it (OBSERVED), its
    /// 32 bits whole in the client's 32-bit reader (FACT `FUN_1409f9c90`).
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut world = ObjectBuilder::new(WORLD_DEFINITION_CLASS).expect(IN_SCHEMA);
        world
            .set(0, Val::I64(self.id))
            .expect(IN_SCHEMA)
            .set(4, Val::Int(i64::from(self.seed)))
            .expect(IN_SCHEMA)
            .set(7, Val::Str(self.name.clone()))
            .expect(IN_SCHEMA)
            .set(8, self.scenario.object())
            .expect(IN_SCHEMA)
            .set(10, Val::Str(self.scenario_name.clone()))
            .expect(IN_SCHEMA)
            .set(13, Val::Bool(self.cell_seeds == CellSeeds::Integer))
            .expect(IN_SCHEMA)
            .set(14, Val::Int(i64::from(self.level)))
            .expect(IN_SCHEMA)
            .set(
                15,
                Val::Ints(self.spawn.iter().copied().map(i64::from).collect()),
            )
            .expect(IN_SCHEMA)
            .set(25, Val::Int(i64::from(self.requirement_level)))
            .expect(IN_SCHEMA);
        if self.club != 0 {
            world.set(17, Val::I64(self.club)).expect(IN_SCHEMA);
        }
        if !self.map.is_empty() {
            world.set(26, Val::Str(self.map.clone())).expect(IN_SCHEMA);
        }
        world.encode()
    }
}

impl Scenario {
    /// The scenario as world definition f8.
    fn object(&self) -> Val {
        let zones = self.zones.iter().map(Zone::object).collect();
        let mut scenario = ObjectBuilder::new(SCENARIO_CLASS).expect(IN_SCHEMA);
        if !self.name.is_empty() {
            scenario
                .set(0, Val::Str(self.name.clone()))
                .expect(IN_SCHEMA);
        }
        if !self.loot_tables.is_empty() {
            let tables = self.loot_tables.iter().cloned().map(Val::Str).collect();
            scenario.set(1, Val::List(tables)).expect(IN_SCHEMA);
        }
        if !self.services.is_empty() {
            let services = (self.services.iter())
                .map(|(name, kind)| {
                    let mut service = ObjectBuilder::new(SERVICE_CLASS).expect(IN_SCHEMA);
                    service
                        .set(0, Val::Str(name.clone()))
                        .and_then(|service| service.set(1, Val::Str(kind.clone())))
                        .expect(IN_SCHEMA);
                    service.into_val()
                })
                .collect();
            scenario.set(6, Val::List(services)).expect(IN_SCHEMA);
        }
        if let Some(f13) = self.f13 {
            scenario.set(13, Val::Bool(f13)).expect(IN_SCHEMA);
        }
        if self.combat != 0 {
            scenario
                .set(18, Val::Int(i64::from(self.combat)))
                .expect(IN_SCHEMA);
        }
        scenario
            .set(2, Val::List(zones))
            .expect(IN_SCHEMA)
            .set(3, Val::Bool(self.ring_random))
            .expect(IN_SCHEMA)
            .set(5, Val::Floats(self.hex_size.to_vec()))
            .expect(IN_SCHEMA)
            .set(7, Val::Floats(self.noise_scale.to_vec()))
            .expect(IN_SCHEMA)
            .set(10, Val::Int(i64::from(self.mode)))
            .expect(IN_SCHEMA)
            .set(12, Val::F32(self.jitter_factor))
            .expect(IN_SCHEMA)
            .set(19, Val::Str(self.display.clone()))
            .expect(IN_SCHEMA);
        scenario.into_val()
    }
}

impl Zone {
    /// The zone as an element of scenario f2.
    fn object(&self) -> Val {
        let rule = self.rule;
        let tags = self.tags.iter().cloned().map(Val::Str).collect();
        let mut zone = ObjectBuilder::new(ZONE_CLASS).expect(IN_SCHEMA);
        zone.set(0, Val::Str(self.name.clone()))
            .expect(IN_SCHEMA)
            .set(1, Val::Str(self.biome.clone()))
            .expect(IN_SCHEMA)
            .set(2, Val::Int(i64::from(self.level)))
            .expect(IN_SCHEMA)
            .set(3, Val::Ints(vec![i64::from(rule.a), i64::from(rule.b)]))
            .expect(IN_SCHEMA)
            .set(4, Val::Int(i64::from(rule.placement.mode())))
            .expect(IN_SCHEMA)
            .set(5, Val::Str(self.music.clone()))
            .expect(IN_SCHEMA)
            .set(6, Val::Str(self.lighting.clone()))
            .expect(IN_SCHEMA)
            .set(11, Val::Color(self.colour))
            .expect(IN_SCHEMA)
            .set(13, Val::Int(i64::from(self.sprite)))
            .expect(IN_SCHEMA)
            .set(14, Val::Bool(self.on_map))
            .expect(IN_SCHEMA)
            .set(15, Val::Str(self.effects.clone()))
            .expect(IN_SCHEMA)
            .set(17, Val::List(tags))
            .expect(IN_SCHEMA)
            .set(19, Val::Int(i64::from(rule.count)))
            .expect(IN_SCHEMA)
            .set(24, Val::Str(self.key.clone()))
            .expect(IN_SCHEMA)
            .set(29, Val::Int(if self.two_levels { TWO_LEVELS } else { 0 }))
            .expect(IN_SCHEMA);
        if !self.dungeon_list.is_empty() {
            zone.set(8, Val::Str(self.dungeon_list.clone()))
                .expect(IN_SCHEMA);
        }
        if !self.layers.is_empty() {
            let layers = self.layers.iter().cloned().map(Val::Str).collect();
            zone.set(9, Val::List(layers)).expect(IN_SCHEMA);
        }
        if !self.loot.is_empty() {
            let loot = self.loot.iter().cloned().map(Val::Str).collect();
            zone.set(10, Val::List(loot)).expect(IN_SCHEMA);
        }
        if !self.clouds.is_empty() {
            zone.set(18, Val::Str(self.clouds.clone()))
                .expect(IN_SCHEMA);
        }
        let (sub_biomes, f21) = &self.sub_biomes;
        if !sub_biomes.is_empty() {
            let paths = sub_biomes.iter().cloned().map(Val::Str).collect();
            zone.set(20, Val::List(paths))
                .and_then(|zone| zone.set(21, Val::Int(i64::from(*f21))))
                .expect(IN_SCHEMA);
        }
        if let Some((f22, f26)) = self.unknown {
            zone.set(22, Val::Int(i64::from(f22)))
                .and_then(|zone| zone.set(26, Val::F32(f26)))
                .expect(IN_SCHEMA);
        }
        if !self.invaders.is_empty() {
            let invaders = (self.invaders.iter())
                .map(|(npc, tags)| {
                    let mut invader = ObjectBuilder::new(INVADER_CLASS).expect(IN_SCHEMA);
                    let tags = tags.iter().cloned().map(Val::Str).collect();
                    invader
                        .set(0, Val::Str(npc.clone()))
                        .and_then(|invader| invader.set(1, Val::List(tags)))
                        .expect(IN_SCHEMA);
                    invader.into_val()
                })
                .collect();
            zone.set(27, Val::List(invaders)).expect(IN_SCHEMA);
        }
        if !self.player_effects.is_empty() {
            let worn = (self.player_effects.iter())
                .map(|(effects, f1)| {
                    // `playereffects`, a class the schema lacks: its fields as the official
                    // server writes them (OBSERVED, f0 the paths, f1 a bool).
                    let effects = effects.iter().cloned().map(Val::Str).collect();
                    let held = Obj::new()
                        .with(0, Val::List(effects))
                        .with(1, Val::Bool(*f1));
                    let mut holder = ObjectBuilder::new(POLYMORPHIC).expect(IN_SCHEMA);
                    holder
                        .set(0, Val::Str(PLAYER_EFFECTS_CLASS.to_owned()))
                        .and_then(|holder| holder.set(1, Val::Obj(held)))
                        .expect(IN_SCHEMA);
                    holder.into_val()
                })
                .collect();
            zone.set(28, Val::List(worn)).expect(IN_SCHEMA);
        }
        zone.into_val()
    }
}

/// `WORLD_DATA {0: world id, 1: the world definition}`, the form S1's descriptors have
/// (OBSERVED, docs/research/s2b-s7a-login-anatomy.md section 5); field 2, a result, is left out,
/// so the client reads field 1 (FACT, the receive handler `FUN_140443510`, w2 section 1).
#[must_use]
pub fn world_data(definition: &WorldDefinition) -> RawMessage {
    wire::WorldData {
        world_id: Some(definition.id),
        world: definition.encode().into(),
        ..Default::default()
    }
    .to_raw()
}
