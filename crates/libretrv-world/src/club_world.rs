//! A club's world: the template it is made of.
//!
//! The install holds no club-world template (FACT), so the ground is ours. A world row keeps the
//! template version it was made with (`libretrv_store::World::recipe`, data/clubs.yaml
//! `world.template` for a new one), and [`ClubTemplate::of`] keeps every version's numbers, so a
//! later template never moves an existing club's builds; [`served_version`] says which template a
//! stored version is served with.
//!
//! - **Template 1** (ours): flat ground of data/clubs.yaml's `world.biome` cells, its surface at
//!   the biome's base height, on a grid of the adventure recipes' hex size with no jitter and one
//!   ring zone of the biome's look, the spawn on the grid's origin.
//! - **Template 2**, the official club worlds' grid and zones (OBSERVED, the 2026-12-05 capture's
//!   three club world entries, [`CLUB_ZONES`], [`VAULT_ZONES`]): hexes of 75 (a vault club's 375),
//!   jitter 1, noise 100 and the float cell seeds (world definition f13 false). A club's world is
//!   one hex of highlands at the origin in a sea that is not modifiable; its ground is trvd's
//!   adventure world-gen over that recipe ([`ClubTemplate::land`]), no residents, dungeons or
//!   lots; players arrive on the origin hex's site (OBSERVED: the new club's spawn is its origin
//!   site's block with these seeds). A vault club's world is a small island at the origin on empty
//!   sky (ours, [`ClubTemplate::island`]), its floor at `y` 17 and its spawn at (64, 64), as the
//!   official vault's objects and spawn stand (OBSERVED).
//!
//! In every template the client finds a block's zone on the template's grid with the club's id as
//! the world's seed (FACT `FUN_140953170`), as trvd's building rights do ([`ClubTemplate::zone_grid`]).
//! A template-2 club world's terraformed zones follow its own ([`ClubTemplate::terraformed`],
//! [`crate::terraform`]): each a fixed zone, which takes its hex before any ring zone does.
//! A vault club's world holds objects around its spawn: template 2's data/clubs.yaml
//! `vault_objects`, the official vault's seven, template 1's its own three chests.

use crate::BlockPos;
use crate::adventure::{AdventureGround, BEDROCK, FLOOR_TOP, SOIL_DEPTH};
use crate::clubs::{ClubData, ClubId, VaultObject};
use crate::columns::{AIR_CELL, COLUMN_EDGE, ColumnData, ShellTemplate};
use crate::error::WorldError;
use crate::objects::ObjectSpec;
use crate::worlds::{
    Biome, HEX_SIZE, NOISE_SCALE, Realm, Recipe, TierWorld, ZoneLevel, ZoneRecipe, ZoneRole,
};
use crate::zones::{CellSeeds, Hex, Placement, ScenarioSpec, ZoneLayout, ZoneRule, ZoneTest};
use libretrv_content::kiwi::Cell;

/// The template a club world whose row holds `stored` is served with: its own. Decision 2 (ours
/// until the owner answers): club worlds made before template 2 keep their flat template 1, so
/// their builds stay where they stand. Regenerating them as template 2 is this one line,
/// `stored.max(2)`; their edits then stand on the new ground.
#[must_use]
pub const fn served_version(stored: u32) -> u32 {
    stored
}

/// How a club's world is named and served, every template alike (OBSERVED, the capture's
/// `WORLD_DATA` and `WORLD_TRANSFER`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClubScenario {
    /// Scenario f0.
    pub name: &'static str,
    /// Scenario f19, the display key.
    pub display: &'static str,
    /// World definition f10 and the world change's portal key (`WORLD_TRANSFER` f6).
    pub portal_key: &'static str,
    /// Scenario f6: its respawn service, by name and kind.
    pub respawn: (&'static str, &'static str),
}

/// A club's world's scenario (OBSERVED 2 worlds, 3 entries).
pub const CLUB_SCENARIO: ClubScenario = ClubScenario {
    name: "First Scenario",
    display: "$FirstScenario",
    portal_key: "clubworld_deepsea",
    respawn: ("respawn_controller", "respawn_clubworld"),
};

/// A vault club's world's scenario (OBSERVED 1).
pub const VAULT_SCENARIO: ClubScenario = ClubScenario {
    name: "Storage Club",
    display: "$StorageClub",
    portal_key: "clubworld_storage",
    respawn: ("respawn_controller", "respawn_storageclub"),
};

/// The generation layer of a zone that cannot be modified (OBSERVED, f9 of the sea and of both
/// vault zones).
pub const UNMODIFIABLE: &str = "biome/homeworld/gen/unmodifiable";

/// A zone of a template-2 club world, as the official `WORLD_DATA` writes it (OBSERVED), and the
/// ground trvd makes of it. Its level is 0, its tags none and its f26 0.0, as there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClubZone {
    /// Its placement (f3, f4, f19).
    pub rule: ZoneRule,
    /// f0, its name key; empty for none.
    pub name: &'static str,
    /// f1, its biome path.
    pub path: &'static str,
    /// f5, its music.
    pub music: &'static str,
    /// f6, its lighting.
    pub lighting: &'static str,
    /// f8, its dungeon list, or empty.
    pub dungeon_list: &'static str,
    /// f9, its generation layers.
    pub layers: &'static [&'static str],
    /// f10, its loot tables.
    pub loot: &'static [&'static str],
    /// f11, its map colour.
    pub colour: u32,
    /// f13, its map sprite.
    pub sprite: i32,
    /// f14, whether the map labels it.
    pub on_map: bool,
    /// f15, its effects, or empty.
    pub effects: &'static str,
    /// f18, its clouds, or empty.
    pub clouds: &'static str,
    /// f22, UNKNOWN.
    pub f22: i32,
    /// f24, its key, or empty.
    pub key: &'static str,
    /// trvd's world-gen biome of its ground (ours); `None` for a vault's zone.
    pub ground: Option<Biome>,
}

impl ClubZone {
    /// Whether its blocks cannot be changed: its layers hold [`UNMODIFIABLE`].
    #[must_use]
    pub fn unmodifiable(&self) -> bool {
        self.layers.contains(&UNMODIFIABLE)
    }
}

/// A club's world's zones in template 2: the Medieval Highlands on the origin hex, the Sea of
/// Deep Regret on ring 1, the outermost ring zone, so every hex past it (OBSERVED).
pub const CLUB_ZONES: [ClubZone; 2] = [
    ClubZone {
        rule: ZoneRule::new(Placement::Ring, 0, 0),
        name: "$Objective_MedievalHighlands",
        path: "biome/homeworld/highlands02",
        music: "Set_State_mus_biome_01",
        lighting: "prefabs/zonelighting/forest",
        dungeon_list: "",
        layers: &["biome/homeworld/gen/highlands01"],
        loot: &[],
        colour: 0xA9AE_1C00,
        sprite: 0,
        on_map: true,
        effects: "",
        clouds: "",
        f22: 2,
        key: "",
        ground: Some(Biome::Highlands),
    },
    ClubZone {
        rule: ZoneRule::new(Placement::Ring, 1, 1),
        name: "$Objective_SeaofDeepRegret",
        path: "biome/homeworld/seaofdeepregret",
        music: "Set_State_mus_biome_01",
        lighting: "prefabs/zonelighting/forest",
        dungeon_list: "",
        layers: &[UNMODIFIABLE],
        loot: &["LootTable_Biome_Highlands"],
        colour: 0x0080_9600,
        sprite: 4,
        on_map: false,
        effects: "",
        clouds: "",
        f22: 2,
        key: "",
        ground: Some(Biome::Sea),
    },
];

/// A vault club's world's zones in template 2: empty sky on ring 1 and past it, the storage island
/// a fixed zone on the origin hex (OBSERVED).
pub const VAULT_ZONES: [ClubZone; 2] = [
    ClubZone {
        rule: ZoneRule::new(Placement::Ring, 1, 1),
        name: "",
        path: "biome/empty",
        music: "Set_State_mus_biome_09",
        lighting: "prefabs/zonelighting/tutorial",
        dungeon_list: "",
        layers: &[UNMODIFIABLE],
        loot: &["LootTable_Biome_Highlands"],
        colour: 0x9191_E600,
        sprite: 4,
        on_map: false,
        effects: "",
        clouds: "",
        f22: 2,
        key: "storageclub/emptysky",
        ground: None,
    },
    ClubZone {
        rule: ZoneRule::new(Placement::Fixed, 0, 0),
        name: "$Objective_StorageClub",
        path: "biome/empty",
        music: "Set_State_mus_biome_09",
        lighting: "prefabs/zonelighting/tutorial",
        dungeon_list: "biome/gen/target_storageclub_island",
        layers: &[UNMODIFIABLE],
        loot: &[],
        colour: 0x9191_E600,
        sprite: 10,
        on_map: true,
        effects: "prefabs/zonefx/pollen",
        clouds: "",
        f22: 1,
        key: "storageclub/storageisland",
        ground: None,
    },
];

/// Template 2's hex size of a club's world and of a vault club's (OBSERVED, scenario f5).
pub const HEX: f32 = 75.0;
/// See [`HEX`].
pub const VAULT_HEX: f32 = 375.0;

/// Template 2's jitter factor and noise scale (OBSERVED, scenario f12 and f7).
const JITTER: f32 = 1.0;
/// See [`JITTER`].
const NOISE: [f32; 2] = [100.0, 100.0];

/// A vault club's world's spawn column in template 2 (OBSERVED, world definition f15).
pub const VAULT_SPAWN: [i32; 2] = [64, 64];

/// The top of a vault club's island in template 2: its objects stand on `y` 18 (OBSERVED).
pub const VAULT_FLOOR: i32 = 17;

/// The island's mean radius in blocks, and how far its rim waves (ours: wide enough for the
/// vault's objects, the portal 16 blocks from the spawn).
const ISLAND_RADIUS: f64 = 24.0;
/// See [`ISLAND_RADIUS`].
const ISLAND_RIM: [f64; 2] = [2.0, 1.5];
/// Its depth under the floor at the rim and at the centre (ours).
const ISLAND_DEPTH: [f64; 2] = [2.0, 15.0];

/// A template-1 vault's objects, each an offset in blocks from the spawn column (ours, as
/// data/clubs.yaml held them before template 2): kept so that such a vault stays as it was made.
pub const TEMPLATE_1_VAULT_OBJECTS: [(&str, [i32; 3]); 3] = [
    ("placeable/chest_club_interactive", [-3, 0, 2]),
    ("placeable/chest_club_officer_interactive", [3, 0, 2]),
    ("placeable/chest_personal_basic_interactive", [0, 0, 3]),
];

/// The ground a template makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    /// Template 1's flat ground ([`ClubTemplate::column`]).
    Flat,
    /// Template 2's land and sea from the world-gen ([`ClubTemplate::land`]).
    Land,
    /// Template 2's vault island on empty sky ([`ClubTemplate::island`]).
    Island,
}

/// What a club's world of one template version is made of (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct ClubTemplate {
    /// The version.
    pub version: u32,
    /// Whether it is a vault club's world.
    pub vault: bool,
    /// Template 1: the look of its zone and the cells of its ground.
    pub biome: Biome,
    /// Template 1: the rings its one zone names.
    pub rings: i32,
    /// Template 2's terraformed zones, each fixed on its hex, in the order their hexes were first
    /// terraformed (the official definition appends each, OBSERVED); a hex terraformed again keeps
    /// its place ([`ClubTemplate::terraform`]).
    pub terraformed: Vec<ClubZone>,
}

impl ClubTemplate {
    /// The template a world of a club (a vault club's when `vault`) whose row holds the version
    /// `stored` is served with ([`served_version`]), with `data`'s `world`.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidConfig`] for a version trvd has no template of.
    pub fn of(data: &ClubData, stored: u32, vault: bool) -> Result<Self, WorldError> {
        match served_version(stored) {
            version @ (1 | 2) => Ok(Self {
                version,
                vault,
                biome: data.world.biome,
                rings: i32::try_from(data.world.rings).unwrap_or(i32::MAX),
                terraformed: Vec::new(),
            }),
            other => Err(WorldError::InvalidConfig(format!(
                "no club world template of version {other}"
            ))),
        }
    }

    /// The ground it makes.
    #[must_use]
    pub fn ground(&self) -> Ground {
        match (self.version, self.vault) {
            (1, _) => Ground::Flat,
            (_, false) => Ground::Land,
            (_, true) => Ground::Island,
        }
    }

    /// How the world is named and served ([`CLUB_SCENARIO`], [`VAULT_SCENARIO`]).
    #[must_use]
    pub fn scenario(&self) -> &'static ClubScenario {
        if self.vault {
            &VAULT_SCENARIO
        } else {
            &CLUB_SCENARIO
        }
    }

    /// Template 2's zones, its own then the terraformed ones ([`ClubTemplate::terraformed`]), in
    /// the order the definition lists them; none in template 1, whose one zone is
    /// [`ClubTemplate::zone`].
    pub fn zones(&self) -> impl Iterator<Item = &ClubZone> + '_ {
        self.own_zones().iter().chain(&self.terraformed)
    }

    /// Template 2's own zones, without the terraformed ones.
    fn own_zones(&self) -> &'static [ClubZone] {
        match self.ground() {
            Ground::Flat => &[],
            Ground::Land => &CLUB_ZONES,
            Ground::Island => &VAULT_ZONES,
        }
    }

    /// The zone of index `index` of [`ClubTemplate::zones`].
    #[must_use]
    pub fn zone_at(&self, index: usize) -> Option<&ClubZone> {
        let own = self.own_zones();
        own.get(index)
            .or_else(|| self.terraformed.get(index.checked_sub(own.len())?))
    }

    /// With the zones `terraformed`, each fixed on its hex ([`ClubTemplate::terraform`]); only
    /// template 2's land takes any ([`ClubTemplate::terraformable`]).
    #[must_use]
    pub fn with_terraformed(mut self, terraformed: impl IntoIterator<Item = ClubZone>) -> Self {
        if !self.terraformable() {
            return self;
        }
        for zone in terraformed {
            self.terraform(zone);
        }
        self
    }

    /// Whether its zones may be terraformed: template 2's land, a club's world's; never template 1's
    /// one zone or a vault club's world (ours: the official terraforms were in a club's world).
    #[must_use]
    pub fn terraformable(&self) -> bool {
        self.ground() == Ground::Land
    }

    /// Takes the fixed zone `zone` (a terraform's, [`crate::terraform::zone`]): in place of the one
    /// its hex held, else after the others. The client takes a hex's first fixed zone
    /// (FACT `FUN_140947320`), so a hex holds one.
    pub fn terraform(&mut self, zone: ClubZone) {
        let same_hex = |held: &ClubZone| (held.rule.a, held.rule.b) == (zone.rule.a, zone.rule.b);
        match self.terraformed.iter_mut().find(|held| same_hex(held)) {
            Some(held) => *held = zone,
            None => self.terraformed.push(zone),
        }
    }

    /// The hex size of its grid (scenario f5).
    #[must_use]
    pub fn hex_size(&self) -> [f32; 2] {
        match self.ground() {
            Ground::Flat => HEX_SIZE,
            Ground::Land => [HEX; 2],
            Ground::Island => [VAULT_HEX; 2],
        }
    }

    /// The layout the client computes from its definition: template 1's grid with no jitter and
    /// one ring zone, template 2's official one.
    #[must_use]
    pub fn layout(&self) -> ScenarioSpec {
        if self.ground() == Ground::Flat {
            return ScenarioSpec {
                hex_size: HEX_SIZE,
                jitter_factor: 0.0,
                noise_scale: NOISE_SCALE,
                ring_random: false,
                cell_seeds: CellSeeds::Integer,
                zones: vec![self.zone()],
                zone_test: ZoneTest::Centre,
            };
        }
        ScenarioSpec {
            hex_size: self.hex_size(),
            jitter_factor: JITTER,
            noise_scale: NOISE,
            ring_random: false,
            cell_seeds: CellSeeds::Float,
            zones: self.zones().map(|zone| zone.rule).collect(),
            zone_test: ZoneTest::Centre,
        }
    }

    /// Template 1's one zone: the rings from the origin to `rings`, and every hex past them
    /// (FACT, the outermost ring zone's rule).
    #[must_use]
    pub fn zone(&self) -> ZoneRule {
        ZoneRule::new(Placement::Ring, 0, self.rings)
    }

    /// The zone grid the client finds a club's world's zones on (FACT `FUN_140953170`): its
    /// layout with the club's id as the world's seed, as its definition gives them.
    #[must_use]
    pub fn zone_grid(&self, club: ClubId) -> ZoneLayout {
        ZoneLayout::new(&self.layout(), seed_of(club))
    }

    /// The spawn's block column, x and z: template 1's the grid origin's centre, a club's world's
    /// in template 2 its origin hex's site, a vault's [`VAULT_SPAWN`] (module docs).
    #[must_use]
    pub fn spawn_column(&self, club: ClubId) -> [i32; 2] {
        match self.ground() {
            Ground::Flat => Hex::ORIGIN.centre(HEX_SIZE).map(|at| at.floor() as i32),
            Ground::Land => {
                let site = self.zone_grid(club).site(Hex::ORIGIN);
                site.map(|at| at.floor() as i32)
            }
            Ground::Island => VAULT_SPAWN,
        }
    }

    /// The ground's top `y` where the objects stand: template 1's the biome's base height, a
    /// vault's [`VAULT_FLOOR`]; template 2's land has none of its own (the ground's).
    #[must_use]
    pub fn surface_y(&self) -> i32 {
        match self.ground() {
            Ground::Island => VAULT_FLOOR,
            Ground::Flat | Ground::Land => self.biome.row().ground.base.round() as i32,
        }
    }

    /// Template 1's cell at height `y`, the same in every block column.
    #[must_use]
    pub fn cell(&self, y: i32) -> Cell {
        let ground = &self.biome.row().ground;
        let surface = self.surface_y();
        match y {
            0 | 1 => BEDROCK,
            2 => FLOOR_TOP,
            y if y == surface => ground.surface,
            y if y < surface - SOIL_DEPTH => ground.stone,
            y if y < surface => ground.soil,
            _ => AIR_CELL,
        }
    }

    /// Template 1's map column, every origin's, its chunks' fixed parts from `template`.
    ///
    /// # Errors
    ///
    /// As [`ColumnData::generated`].
    pub fn column(&self, template: &ShellTemplate) -> Result<ColumnData, WorldError> {
        ColumnData::generated([0, 0], template, None, |_, y, _| {
            self.cell(i32::try_from(y).unwrap_or(i32::MAX))
        })
    }

    /// Template 2's land of the club `club`: the adventure world-gen over [`ClubTemplate::recipe`]
    /// with the club's id as the seed, at zone level 0, players arriving on the spawn column
    /// ([`ClubTemplate::spawn_column`]), its chunks' fixed parts from `template`.
    #[must_use]
    pub fn land(&self, club: ClubId, template: ShellTemplate) -> AdventureGround {
        let world = TierWorld {
            tier: ZoneLevel::NOVICE,
            seed: seed_of(club),
            recipe: self.version,
            realm: Realm::Adventure,
        };
        let spawn = self.spawn_column(club).map(|at| at as f32 + 0.5);
        AdventureGround::of_recipe(world, self.recipe(), spawn, template)
    }

    /// Template 2's recipe of a club's world's land: its grid and zones, each zone's ground its
    /// [`ClubZone::ground`] biome's (the highlands a biome zone, the sea the edge), of no official
    /// zone, so no dungeon list or harvest layer of the official ones is read.
    #[must_use]
    pub fn recipe(&self) -> Recipe {
        let layout = self.layout();
        let zones = (self.zones())
            .map(|zone| {
                let biome = zone.ground.unwrap_or(Biome::Sea);
                let role = if biome == Biome::Sea {
                    ZoneRole::Edge
                } else {
                    ZoneRole::Biome
                };
                ZoneRecipe {
                    role,
                    rule: zone.rule,
                    biome,
                    name: zone.name,
                    tags: Vec::new(),
                    level: ZoneLevel::NOVICE,
                    official: None,
                    layers: Vec::new(),
                    key_suffix: "",
                    dungeon_list: "",
                }
            })
            .collect();
        Recipe {
            realm: Realm::Adventure,
            version: self.version,
            tier: ZoneLevel::NOVICE,
            hex_size: layout.hex_size,
            jitter_factor: layout.jitter_factor,
            noise_scale: layout.noise_scale,
            ring_random: layout.ring_random,
            zones,
            arrival_ring: None,
            cell_seeds: layout.cell_seeds,
        }
    }

    /// Template 2's vault island ([`ClubTemplate::island_cell`]): the map columns that hold it,
    /// their chunks' fixed parts from `template`. Every other column is [`ClubTemplate::sky`].
    ///
    /// # Errors
    ///
    /// As [`ColumnData::generated`].
    pub fn island(&self, template: &ShellTemplate) -> Result<Vec<ColumnData>, WorldError> {
        let reach = (ISLAND_RADIUS + ISLAND_RIM[0] + ISLAND_RIM[1]).ceil() as i32;
        let [x, z] = VAULT_SPAWN;
        let first = |at: i32| (at - reach).div_euclid(COLUMN_EDGE) * COLUMN_EDGE;
        let last = |at: i32| (at + reach).div_euclid(COLUMN_EDGE) * COLUMN_EDGE;
        let mut columns = Vec::new();
        for ox in (first(x)..=last(x)).step_by(COLUMN_EDGE as usize) {
            for oz in (first(z)..=last(z)).step_by(COLUMN_EDGE as usize) {
                columns.push(ColumnData::generated(
                    [ox, oz],
                    template,
                    None,
                    |cx, y, cz| {
                        // Column-local, below 256: the conversions are exact.
                        let at = |o: i32, c: usize| o + c as i32;
                        self.island_cell(at(ox, cx), y as i32, at(oz, cz))
                    },
                )?);
            }
        }
        Ok(columns)
    }

    /// The vault island's cell at block `(x, y, z)` (ours): a disc about [`VAULT_SPAWN`] with a
    /// wavy rim, its top at [`VAULT_FLOOR`] of the peaceful hills' surface, soil and stone,
    /// deepest at its centre; air elsewhere.
    #[must_use]
    pub fn island_cell(&self, x: i32, y: i32, z: i32) -> Cell {
        let [cx, cz] = VAULT_SPAWN.map(f64::from);
        let (dx, dz) = (f64::from(x) + 0.5 - cx, f64::from(z) + 0.5 - cz);
        let angle = dz.atan2(dx);
        let radius = ISLAND_RADIUS
            + ISLAND_RIM[0] * (3.0 * angle).sin()
            + ISLAND_RIM[1] * (5.0 * angle).cos();
        let reach = dx.hypot(dz) / radius;
        if reach > 1.0 || y > VAULT_FLOOR {
            return AIR_CELL;
        }
        let [rim, centre] = ISLAND_DEPTH;
        let depth = (rim + (centre - rim) * (1.0 - reach * reach)).round() as i32;
        let ground = &Biome::Peaceful.row().ground;
        match VAULT_FLOOR - y {
            0 => ground.surface,
            below if below > depth => AIR_CELL,
            below if below <= 3 => ground.soil,
            _ => ground.stone,
        }
    }

    /// Template 2's map column of empty sky, every origin's but the island's: air, its chunks'
    /// fixed parts from `template`.
    ///
    /// # Errors
    ///
    /// As [`ColumnData::generated`].
    pub fn sky(template: &ShellTemplate) -> Result<ColumnData, WorldError> {
        ColumnData::generated([0, 0], template, None, |_, _, _| AIR_CELL)
    }

    /// Whether the block column at `(x, z)` of a world of this template, whose zones `zones`
    /// lays out, may not be changed: the zone of its warped cell, the one the ground follows, is
    /// [`ClubZone::unmodifiable`]. Template 1 has none.
    #[must_use]
    pub fn unmodifiable(&self, zones: &ZoneLayout, x: f32, z: f32) -> bool {
        let zone = zones.zone_of(zones.warped_cell_at(x, z));
        zone.and_then(|zone| self.zone_at(zone))
            .is_some_and(ClubZone::unmodifiable)
    }

    /// A vault club's world's objects where they stand: template 2's `objects` (data/clubs.yaml
    /// `vault_objects`), template 1's its own three chests ([`TEMPLATE_1_VAULT_OBJECTS`]), each
    /// offset from the spawn column, on the ground, turned its quarter turns.
    #[must_use]
    pub fn objects(&self, club: ClubId, objects: &[VaultObject]) -> Vec<ObjectSpec> {
        let [x, z] = self.spawn_column(club);
        let floor = self.surface_y() + 1;
        let place = |path: &str, at: [i32; 3], turns: u8| ObjectSpec {
            path: path.to_owned(),
            cell: BlockPos::new(x + at[0], floor + at[1], z + at[2]),
            rotation: turns,
        };
        if self.ground() == Ground::Flat {
            return (TEMPLATE_1_VAULT_OBJECTS.iter())
                .map(|&(path, at)| place(path, at, 0))
                .collect();
        }
        (objects.iter())
            .map(|object| place(&object.prefab, object.at, object.turns))
            .collect()
    }
}

/// A club world's seed, its layout's and its ground's: the club's id (ours), as its world row's
/// seed.
fn seed_of(club: ClubId) -> u32 {
    u32::try_from(club.0).unwrap_or_default()
}

/// Every club world's bounds in blocks, inclusive: the hub's streamed bounds (trvd's
/// `HUB_STREAM_BOUNDS`); ours.
pub const BOUNDS: ([i32; 3], [i32; 3]) = ([-4096, 0, -4096], [4095, 255, 4095]);

/// Whether the zone `key` names (the client's `/zonerestrict`, FACT `FUN_140953270`) is one of a
/// club world's: a hex of a club's world's grid of any template that reaches into [`BOUNDS`]. A
/// key past them names ground no club world has, and is refused, so a club's zone records stay as
/// few as its world's hexes.
#[must_use]
pub fn holds_zone(key: u32) -> bool {
    let (min, max) = BOUNDS;
    let hex = Hex::from_key(key);
    [HEX_SIZE, [HEX; 2]]
        .into_iter()
        .any(|size| overlaps(hex, size, [min[0], min[2]], [max[0], max[2]]))
}

/// The hexes of a grid of hexes `size` that reach into the block columns `min` to `max` (x and
/// z, inclusive): every zone a world of those bounds holds, its edge hexes too, whose cells within
/// the bounds the client's build policy looks up as any other's.
#[must_use]
pub(crate) fn hexes_within(size: [f32; 2], min: [i32; 2], max: [i32; 2]) -> Vec<Hex> {
    // Centres sit at x = √3 (r/2 + q) s_x and z = 1.5 r s_z (Hex::centre): every r and q whose
    // hex may reach in, each kept when it does.
    let span = |low: f32, high: f32| low.floor() as i32 - 2..=high.ceil() as i32 + 2;
    let [low, high] = [min, max].map(|corner| corner.map(|at| at as f32));
    let (width, height) = (3f32.sqrt() * size[0], 1.5 * size[1]);
    let mut hexes = Vec::new();
    for r in span(low[1] / height, high[1] / height) {
        let shift = r as f32 * 0.5;
        for q in span(low[0] / width - shift, high[0] / width - shift) {
            let hex = Hex::new(q, r);
            if overlaps(hex, size, min, max) {
                hexes.push(hex);
            }
        }
    }
    hexes
}

/// Whether `hex` of a grid of hexes `size` reaches into the block columns `min` to `max` (x and
/// z, inclusive): its box, √3 s_x wide and 2 s_z deep about its centre (a pointy hex,
/// [`Hex::centre`]), meets theirs.
fn overlaps(hex: Hex, size: [f32; 2], min: [i32; 2], max: [i32; 2]) -> bool {
    let [x, z] = hex.centre(size);
    let half = [3f32.sqrt() * 0.5 * size[0], size[1]];
    let meets = |at: f32, half: f32, low: i32, high: i32| {
        at + half > low as f32 && at - half < (high + 1) as f32
    };
    meets(x, half[0], min[0], max[0]) && meets(z, half[1], min[1], max[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zone key is a club world's only for a hex that reaches into its bounds, edge hexes too,
    /// on template 1's grid and on template 2's.
    #[test]
    fn zone_keys_are_the_worlds_hexes() {
        let (min, max) = BOUNDS;
        for size in [HEX_SIZE, [HEX; 2]] {
            let hexes = hexes_within(size, [min[0], min[2]], [max[0], max[2]]);
            assert!(hexes.iter().all(|hex| holds_zone(hex.key())));
            // The cell at a corner of the bounds lies in one of them.
            let corner = Hex::at(max[0] as f32 + 0.5, max[2] as f32 + 0.5, size);
            assert!(hexes.contains(&corner));
        }
        assert!(holds_zone(Hex::ORIGIN.key()));
        assert!(!holds_zone(Hex::new(1000, 0).key()));
        assert!(!holds_zone(Hex::new(0, -20000).key()));
    }
}
