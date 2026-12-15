//! The Shores of the Everdark, data/everdark.yaml: the official world's scenario and its four
//! zones (OBSERVED, c1101b conn 8, level 12), its levels and where players arrive. Its recipe is
//! [`super::Recipe::everdark`]; its ground the shapes of the file's `ground` block, one per biome
//! (`crate::adventure::shapes::shadow`).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use super::official::OfficialZone;
use super::{Biome, ZoneLevel, ZoneLook, ZoneRole};
use crate::data::DataError;
use crate::zones::{Placement, ZoneRule};

pub(crate) const EVERDARK_YAML: &str = include_str!("../../../../data/everdark.yaml");

/// The base of an Everdark world's store name, `everdark-<level>` (ours), with a number after
/// while another world holds the name.
pub const EVERDARK_WORLD_NAME: &str = "everdark";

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
    pub spawn_field: [i32; 3],
    #[serde(rename = "src")]
    _src: String,
}

/// Where players arrive: `at` into the start hex's site's square of `square` blocks.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arrival {
    /// The square's side, in blocks.
    pub square: i32,
    /// How far into the square, x and z.
    pub at: [f32; 2],
    #[serde(rename = "src")]
    _src: String,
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
    look: ZoneLook,
    #[serde(default)]
    dungeons: String,
    #[serde(default)]
    layers: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    sub_biomes: Vec<String>,
    #[serde(default)]
    f21: i32,
    f22: i32,
    #[serde(default)]
    f26: f32,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    levels: BTreeMap<u8, Level>,
    scenario: Scenario,
    arrival: Arrival,
    zones: Vec<Zone>,
    ground: serde_norway::Value,
    colosseum: Colosseum,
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

/// data/everdark.yaml, read and checked ([`Everdark::builtin`]).
#[derive(Debug)]
pub struct Everdark {
    /// The levels served.
    pub levels: Vec<ZoneLevel>,
    /// The scenario.
    pub scenario: Scenario,
    /// Where players arrive.
    pub arrival: Arrival,
    /// The zones in the client's order: each one, its placement and its role.
    pub zones: Vec<(OfficialZone, ZoneRule, ZoneRole)>,
    /// The `ground` block: the shapes' rows (`crate::adventure::shapes::shadow`).
    pub(crate) ground: serde_norway::Value,
    /// The Shadow Colosseum's quest and vault.
    pub colosseum: Colosseum,
}

impl Everdark {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the data's tests read it.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<Everdark> =
            LazyLock::new(|| Everdark::parse(EVERDARK_YAML).expect("built-in everdark data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, a level that is none, or zones without
    /// exactly one start, a fixed hex, and one edge, a ring.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let refuse = |why: String| DataError(format!("everdark.yaml: {why}"));
        let file: File = serde_norway::from_str(text).map_err(|e| refuse(e.to_string()))?;
        let levels = (file.levels.keys())
            .map(|&level| ZoneLevel::new(level).ok_or_else(|| refuse(format!("no level {level}"))))
            .collect::<Result<Vec<_>, _>>()?;
        let mut zones = Vec::new();
        for zone in file.zones {
            let (mode, a, b) = zone.place;
            let placement = match mode {
                Mode::Ring => Placement::Ring,
                Mode::Fixed => Placement::Fixed,
                Mode::Weighted => Placement::Weighted,
            };
            let role = match zone.role {
                Role::Start => ZoneRole::Start,
                Role::Biome => ZoneRole::Biome,
                Role::Edge => ZoneRole::Edge,
            };
            let fits = match role {
                ZoneRole::Start => placement == Placement::Fixed,
                ZoneRole::Edge => placement == Placement::Ring,
                ZoneRole::Biome => placement == Placement::Weighted,
            };
            if !fits || !zone.biome.is_everdark() {
                return Err(refuse(format!("{}: its role, place or biome", zone.key)));
            }
            super::official::listed(&zone.dungeons)
                .map_err(|why| refuse(format!("{}: {why}", zone.key)))?;
            let official = OfficialZone {
                key: zone.key,
                path: zone.path,
                biome: zone.biome,
                look: zone.look,
                on_map: true,
                dungeon_list: zone.dungeons,
                loot: Vec::new(),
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
            zones.push((official, ZoneRule::new(placement, a, b), role));
        }
        let count = |role| zones.iter().filter(|(_, _, r)| *r == role).count();
        if count(ZoneRole::Start) != 1 || count(ZoneRole::Edge) != 1 {
            return Err(refuse("not one start and one edge".to_owned()));
        }
        Ok(Self {
            levels,
            scenario: file.scenario,
            arrival: file.arrival,
            zones,
            ground: file.ground,
            colosseum: file.colosseum,
        })
    }

    /// Whether it serves `level`.
    #[must_use]
    pub fn serves(&self, level: ZoneLevel) -> bool {
        self.levels.contains(&level)
    }
}

/// The store name of the Everdark of `level`, before [`crate::Registry`]'s number.
#[must_use]
pub fn world_name(level: ZoneLevel) -> String {
    format!("{EVERDARK_WORLD_NAME}-{}", level.get())
}

/// The level of an Everdark world by its store name (`everdark-12`, `everdark-12-2`).
#[must_use]
pub fn level_of_name(name: &str) -> Option<ZoneLevel> {
    let rest = name.strip_prefix(EVERDARK_WORLD_NAME)?.strip_prefix('-')?;
    let digits = rest.split('-').next()?;
    let level = ZoneLevel::new(digits.parse().ok()?)?;
    Everdark::builtin().serves(level).then_some(level)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventure::AdventureGround;
    use crate::columns::ShellTemplate;
    use crate::worlds::{Realm, Recipe, TierWorld};
    use std::sync::Arc;

    use crate::zones::Hex;

    /// The captured world's seed (OBSERVED, c1101b conn 8 world f4).
    const SEED: u32 = 1_543_350_857;

    /// The zones, the start's site and the arrival of the captured world's seed, and each zone's
    /// ground by its own biome's study (notes/geodes/everdark-ground.md).
    #[test]
    fn the_everdark_lays_out_and_grounds_each_zone_by_its_biome() {
        let level = ZoneLevel::new(12).unwrap();
        let world = TierWorld::everdark(level, SEED);
        let recipe = world.recipe().unwrap();
        recipe.validate().unwrap();
        assert_eq!(recipe.realm, Realm::Everdark);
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
        assert!(Recipe::everdark(ZoneLevel::new(10).unwrap(), 1).is_err());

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
        let world = TierWorld::everdark(ZoneLevel::new(12).unwrap(), SEED);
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
}
