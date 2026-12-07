//! The crafting stations and the professions.
//!
//! FACT, the 103-457 exe: a station is an entity with the crafting station component 0x98 (field
//! 2, the profession whose tiers it lists, −1 for none) and the crafting component 0x7A, whose
//! field 14 lists its categories `{0 name, 1 recipe ids}` and field 16 holds its
//! `KFeaturedCraftingType`: a station with a profession whose field 16 is 0 lists that
//! profession's tiers, any other its own categories (`FUN_140758490`). The client checks the
//! station's interaction requirement, component 0x1DE, before the player may use it
//! (`FUN_140759cb0`). The seven professions load from `prefabs/professions/{name}`, each with
//! tiers of a required skill and recipe ids (`FUN_140815940`).
//!
//! OBSERVED, the 103-457 install: 214 prefabs carry 0x98 (213 in 103-475, which drops
//! `forever_home_interactive`), all with 0x7A, 0x98's fields in its
//! second section; two vendors carry a 0x7A with no categories, which is no station. A profession
//! file's root field 0 lists its tiers `{0 name key, 1 skill, 2 recipe ids}`, the skill a zigzag
//! int as the format's ints are (INFERRED). The 15 upgrade stations, forges and deconstructors,
//! carry 0x124 and neither ([`UpgradeStation`]). The Rejuvenation Station
//! (`placeable/refiller_healthflask_interactive`) is the one prefab with a refiller 0x176
//! ([`Refiller`]). The five progression benches, the Grand Orrery among them, carry 0x7EC `{s1: {0:
//! title, 1: system}}` and none of those (FACT, the install): the system their window opens is
//! [`Station::progression`].

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{int, objects, strings, text};
use super::effects::TAGS_COMPONENT;
use super::enums::profession;
use super::recipes::{Requirement, merged};
use super::upgrades::{UPGRADE_STATION_COMPONENT, UpgradeStation};
use crate::binfab::{self, Entity};
use crate::{Error, Install};

/// The crafting station component.
pub const STATION_COMPONENT: u64 = 0x98;

/// The crafting component: a station's categories, a player's crafting state.
pub const CRAFTING_COMPONENT: u64 = 0x7A;

/// The interaction requirement component.
pub const INTERACTION_REQUIREMENT_COMPONENT: u64 = 0x1DE;

/// The refiller component, the Rejuvenation Station's ([`Refiller`]).
pub const REFILLER_COMPONENT: u64 = 0x176;

/// The progression bench component: s1 f0 the window's title, f1 the system it opens.
pub const PROGRESSION_BENCH_COMPONENT: u64 = 0x7EC;

/// The folder of the profession files.
pub const PROFESSION_DIR: &str = "prefabs/professions";

/// A station's category: 0x7A field 14's entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Category {
    /// Field 0: its name key.
    pub name: String,
    /// Field 1: its recipe ids, as written.
    pub recipes: Vec<String>,
}

/// A crafting station (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Station {
    /// 0x98 field 2, [`profession`]: the profession whose tiers it lists; −1 for none, and
    /// without 0x98.
    pub profession: i64,
    /// 0x7A field 14: its categories.
    pub categories: Vec<Category>,
    /// 0x7A field 16: its `KFeaturedCraftingType` (−1 None, 0 MostRecent, 1 AllCurrent).
    pub featured: i64,
    /// Its interaction requirement, component 0x1DE's body as written; empty without one.
    pub requirement: Vec<u8>,
    /// Component 0x124, an upgrade station's; `None` without one.
    pub upgrades: Option<UpgradeStation>,
    /// Component 0x176, a refiller's; `None` without one.
    pub refiller: Option<Refiller>,
    /// Component 0x7EC's f1, the progression system a bench's window opens; `None` without one.
    pub progression: Option<String>,
    /// 0xD4: its base tags (f0), then its added tags (f1), which a `recipe` requirement with field
    /// 1 tests of it (FACT `FUN_140758870`; the Luxion benches' `luxions_lair_access_bench`).
    pub tags: Vec<String>,
}

/// The refiller 0x176 (s1; FACT `FUN_140733640`): a use of it fills every item at its slot types
/// that holds charges to its capacity (`libretrv_world::flask`), and its user's health to full with
/// f1 and its energy with f2. Its f0 and f3 to f5 are what the client plays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Refiller {
    /// Field 6: the slot types it fills (the station's `[7]`, the flask's).
    pub slot_types: Vec<i64>,
    /// Field 1: it heals its user to full.
    pub health: bool,
    /// Field 2: it fills its user's energy.
    pub energy: bool,
}

impl Refiller {
    fn read(object: &binfab::Object<'_>) -> Self {
        let items = object.items(6).unwrap_or_default();
        Self {
            slot_types: items.iter().filter_map(binfab::Value::as_zigzag).collect(),
            health: int(object, 1).is_some_and(|v| v != 0),
            energy: int(object, 2).is_some_and(|v| v != 0),
        }
    }
}

impl Station {
    /// The station an entity is from its own components (an install prefab, or a spawn that
    /// carries them inline): one with 0x98, 0x124, 0x176, 0x7EC, or a 0x7A that lists
    /// categories; `None` for any other, a vendor's empty 0x7A among them.
    #[must_use]
    pub fn of<B: AsRef<[u8]>>(entity: &Entity<B>) -> Option<Self> {
        let station = entity.component(STATION_COMPONENT);
        let crafting = merged(entity.component(CRAFTING_COMPONENT).unwrap_or_default());
        let category = |object| Category {
            name: text(object, 0),
            recipes: strings(object, 1),
        };
        let categories: Vec<Category> = objects(&crafting, 14).map(category).collect();
        let upgrades = entity.component(UPGRADE_STATION_COMPONENT);
        let upgrades = upgrades.map(|body| UpgradeStation::read(&merged(body)));
        let refiller = entity.component(REFILLER_COMPONENT);
        let refiller = refiller.map(|body| Refiller::read(&merged(body)));
        let bench = entity.component(PROGRESSION_BENCH_COMPONENT);
        let progression = bench.map(|body| text(&merged(body), 1));
        let none = categories.is_empty() && upgrades.is_none() && refiller.is_none();
        if station.is_none() && none && progression.is_none() {
            return None;
        }
        let station = merged(station.unwrap_or_default());
        let tags = merged(entity.component(TAGS_COMPONENT).unwrap_or_default());
        Some(Self {
            profession: int(&station, 2).unwrap_or(profession::NONE),
            categories,
            featured: int(&crafting, 16).unwrap_or_default(),
            requirement: entity
                .component(INTERACTION_REQUIREMENT_COMPONENT)
                .unwrap_or_default()
                .to_vec(),
            upgrades,
            refiller,
            progression,
            tags: [strings(&tags, 0), strings(&tags, 1)].concat(),
        })
    }

    /// Whether it lists its profession's tiers rather than its own categories.
    #[must_use]
    pub fn lists_tiers(&self) -> bool {
        self.profession != profession::NONE && self.featured == 0
    }

    /// Whether one of its categories lists `recipe` (ASCII case ignored).
    #[must_use]
    pub fn lists(&self, recipe: &str) -> bool {
        self.categories
            .iter()
            .flat_map(|category| &category.recipes)
            .any(|id| id.eq_ignore_ascii_case(recipe))
    }
}

/// The interaction requirements (component 0x1DE) of the entity prefab at `path`, relative to
/// `prefabs/` without extension: what its user must meet, as the client tests it (FACT
/// `FUN_1407354b0`); empty when the install lacks the prefab, it does not parse or has none. The
/// trading post's, which is no item and no station, is read so.
///
/// # Errors
///
/// [`Error`] when the prefab is there but cannot be read.
pub fn interaction_requirements(install: &Install, path: &str) -> Result<Vec<Requirement>, Error> {
    let file = format!("prefabs/{path}.binfab");
    if install.entry(&file).is_none() {
        return Ok(Vec::new());
    }
    let data = install.read(&file)?;
    let entity = binfab::parse_entity(&data).ok();
    let body = entity
        .as_ref()
        .and_then(|e| e.component(INTERACTION_REQUIREMENT_COMPONENT));
    Ok(body.map(Requirement::list).unwrap_or_default())
}

/// The stations of the install by prefab path (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StationBook {
    /// The stations by lower-cased path, relative to `prefabs/` without extension.
    stations: BTreeMap<String, Station>,
}

impl StationBook {
    /// Reads every entity prefab under `prefabs/` that is a station ([`Station::of`]).
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut stations = BTreeMap::new();
        for (entry, data) in install.scan(install.entries("prefabs/**.binfab")?) {
            let data = data?;
            let path = entry.path().strip_prefix("prefabs/");
            let Some(path) = path.and_then(|path| path.strip_suffix(".binfab")) else {
                continue;
            };
            let station = binfab::parse_entity(&data)
                .ok()
                .and_then(|e| Station::of(&e));
            if let Some(station) = station {
                stations.insert(path.to_ascii_lowercase(), station);
            }
        }
        Ok(Self { stations })
    }

    /// A book of these stations by path, relative to `prefabs/` without extension.
    #[must_use]
    pub fn from_stations(stations: impl IntoIterator<Item = (String, Station)>) -> Self {
        let stations = stations
            .into_iter()
            .map(|(path, station)| (path.to_ascii_lowercase(), station))
            .collect();
        Self { stations }
    }

    /// The station at `path`, relative to `prefabs/` without extension (ASCII case ignored).
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&Station> {
        self.stations.get(&path.to_ascii_lowercase())
    }

    /// Every station with its path.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Station)> {
        self.stations.iter().map(|(p, s)| (p.as_str(), s))
    }

    /// Number of stations.
    #[must_use]
    pub fn len(&self) -> usize {
        self.stations.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stations.is_empty()
    }
}

/// A profession's tier.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProfessionTier {
    /// Field 0: its name key.
    pub name: String,
    /// Field 1: the skill it needs.
    pub skill: i64,
    /// Field 2: its recipe ids.
    pub recipes: Vec<String>,
}

/// The professions' tiers (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Professions {
    /// Each profession's tiers, by [`profession`] value from 0.
    tiers: Vec<Vec<ProfessionTier>>,
    /// The profession and tier of each recipe a tier lists, by lower-cased id.
    by_recipe: BTreeMap<String, (usize, usize)>,
}

impl Professions {
    /// Reads the file of each [`profession`] from [`PROFESSION_DIR`].
    ///
    /// # Errors
    ///
    /// [`Error`] when a file is missing or cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let names = profession::ALL.iter().filter(|(value, _)| *value >= 0);
        let tiers = names
            .map(|(_, name)| {
                let path = format!("{PROFESSION_DIR}/{}.binfab", name.to_ascii_lowercase());
                let data = install.read(&path)?;
                let doc = binfab::parse_sections(&data);
                Ok(doc.root().map(read_tiers).unwrap_or_default())
            })
            .collect::<Result<_, Error>>()?;
        Ok(Self::from_tiers(tiers))
    }

    /// These tiers, by [`profession`] value from 0; a recipe two tiers list is the first's.
    #[must_use]
    pub fn from_tiers(tiers: Vec<Vec<ProfessionTier>>) -> Self {
        let mut by_recipe = BTreeMap::new();
        for (at, profession) in tiers.iter().enumerate() {
            for (level, tier) in profession.iter().enumerate() {
                for id in &tier.recipes {
                    by_recipe
                        .entry(id.to_ascii_lowercase())
                        .or_insert((at, level));
                }
            }
        }
        Self { tiers, by_recipe }
    }

    /// The level of a player of skill `skill` in `profession`: the tiers it reached (INFERRED: the
    /// client calls a profession requirement's value a level, "{1} level {2}+", and each such
    /// value of the install is within its profession's tiers).
    #[must_use]
    pub fn level(&self, profession: i64, skill: u32) -> usize {
        let tiers = usize::try_from(profession)
            .ok()
            .and_then(|at| self.tiers.get(at));
        tiers.map_or(0, |tiers| {
            tiers
                .iter()
                .filter(|tier| tier.skill <= i64::from(skill))
                .count()
        })
    }

    /// The profession and tier that list `recipe` (ASCII case ignored), if one does.
    #[must_use]
    pub fn of(&self, recipe: &str) -> Option<(i64, &ProfessionTier)> {
        let &(at, level) = self.by_recipe.get(&recipe.to_ascii_lowercase())?;
        Some((i64::try_from(at).ok()?, self.tiers.get(at)?.get(level)?))
    }
}

fn read_tiers(root: &binfab::Object<'_>) -> Vec<ProfessionTier> {
    objects(root, 0)
        .map(|tier| ProfessionTier {
            name: text(tier, 0),
            skill: int(tier, 1).unwrap_or_default(),
            recipes: strings(tier, 2),
        })
        .collect()
}
