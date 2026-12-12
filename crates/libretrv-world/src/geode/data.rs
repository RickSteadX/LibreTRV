//! The geode data files (`data/geode/`, plan §1.3), built into the binary: one field of
//! [`GeodeData`] per file, each typed by its owner. A file with no value yet (comments only)
//! gives its type's `Default`.

use std::sync::LazyLock;

use serde::de::DeserializeOwned;

use crate::data::DataError;

/// Every geode data file, each unit's under its own field.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeodeData {
    /// world.yaml (G1).
    pub world: super::visits::WorldData,
    /// explorer.yaml (G2a).
    pub explorer: super::explorer::ExplorerData,
    /// drain.yaml (G2b).
    pub drain: super::drain::DrainData,
    /// ncharge.yaml (G2c).
    pub ncharge: super::ncharge::NchargeData,
    /// caves/cave_a.yaml (G3), cave_b.yaml and cave_c.yaml (G4), in letter order.
    pub caves: [super::ground::CaveData; 3],
    /// gathering.yaml (G5).
    pub gathering: super::gather::GatheringData,
    /// hazards.yaml (G6).
    pub hazards: super::flowers::HazardsData,
    /// spawners.yaml (G7a).
    pub spawners: super::spawners::SpawnersData,
    /// care.yaml (G7b).
    pub care: super::care::CareData,
    /// loadout.yaml (G8a).
    pub loadout: super::loadout::LoadoutData,
    /// companion.yaml (G8b).
    pub companion: super::companion::CompanionData,
    /// stations.yaml (G9a).
    pub stations: super::stations::StationsData,
    /// timed_loot.yaml (G9b).
    pub timed_loot: super::timed_loot::TimedLootData,
    /// tools.yaml (G10a).
    pub tools: super::tools::ToolsData,
    /// reveal.yaml (G10b).
    pub reveal: super::reveal::RevealData,
}

/// The files by name, as `include_str!` builds them in.
const FILES: [(&str, &str); 17] = [
    ("world", include_str!("../../../../data/geode/world.yaml")),
    (
        "explorer",
        include_str!("../../../../data/geode/explorer.yaml"),
    ),
    ("drain", include_str!("../../../../data/geode/drain.yaml")),
    (
        "ncharge",
        include_str!("../../../../data/geode/ncharge.yaml"),
    ),
    (
        "caves/cave_a",
        include_str!("../../../../data/geode/caves/cave_a.yaml"),
    ),
    (
        "caves/cave_b",
        include_str!("../../../../data/geode/caves/cave_b.yaml"),
    ),
    (
        "caves/cave_c",
        include_str!("../../../../data/geode/caves/cave_c.yaml"),
    ),
    (
        "gathering",
        include_str!("../../../../data/geode/gathering.yaml"),
    ),
    (
        "hazards",
        include_str!("../../../../data/geode/hazards.yaml"),
    ),
    (
        "spawners",
        include_str!("../../../../data/geode/spawners.yaml"),
    ),
    ("care", include_str!("../../../../data/geode/care.yaml")),
    (
        "loadout",
        include_str!("../../../../data/geode/loadout.yaml"),
    ),
    (
        "companion",
        include_str!("../../../../data/geode/companion.yaml"),
    ),
    (
        "stations",
        include_str!("../../../../data/geode/stations.yaml"),
    ),
    (
        "timed_loot",
        include_str!("../../../../data/geode/timed_loot.yaml"),
    ),
    ("tools", include_str!("../../../../data/geode/tools.yaml")),
    ("reveal", include_str!("../../../../data/geode/reveal.yaml")),
];

impl GeodeData {
    /// The data files built into the binary.
    ///
    /// # Panics
    ///
    /// Never: [`GeodeData::parse`] of them is tested.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<GeodeData> =
            LazyLock::new(|| GeodeData::parse().expect("built-in geode data"));
        &BUILTIN
    }

    /// The built-in files read.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming the file that does not parse.
    pub fn parse() -> Result<Self, DataError> {
        let text = |name: &str| {
            FILES
                .iter()
                .find(|(file, _)| *file == name)
                .map_or("", |(_, text)| text)
        };
        Ok(Self {
            world: file("world", text("world"))?,
            explorer: file("explorer", text("explorer"))?,
            drain: file("drain", text("drain"))?,
            ncharge: file("ncharge", text("ncharge"))?,
            caves: [
                file("caves/cave_a", text("caves/cave_a"))?,
                file("caves/cave_b", text("caves/cave_b"))?,
                file("caves/cave_c", text("caves/cave_c"))?,
            ],
            gathering: file("gathering", text("gathering"))?,
            hazards: file("hazards", text("hazards"))?,
            spawners: file("spawners", text("spawners"))?,
            care: file("care", text("care"))?,
            loadout: file("loadout", text("loadout"))?,
            companion: file("companion", text("companion"))?,
            stations: file("stations", text("stations"))?,
            timed_loot: file("timed_loot", text("timed_loot"))?,
            tools: file("tools", text("tools"))?,
            reveal: file("reveal", text("reveal"))?,
        })
    }

    /// The data of cave `letter` (`a`, `b` or `c`).
    #[must_use]
    pub fn cave(&self, letter: char) -> Option<&super::ground::CaveData> {
        let index = (letter as u32).checked_sub('a' as u32)?;
        self.caves.get(usize::try_from(index).ok()?)
    }
}

/// The file `data/geode/{name}.yaml` of `text` read: its type's `Default` when it holds no value.
fn file<T: DeserializeOwned + Default>(name: &str, text: &str) -> Result<T, DataError> {
    let error = |error: serde_norway::Error| DataError(format!("geode/{name}.yaml: {error}"));
    let value: serde_norway::Value = serde_norway::from_str(text).map_err(error)?;
    if value.is_null() {
        return Ok(T::default());
    }
    serde_norway::from_str(text).map_err(error)
}
