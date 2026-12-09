//! The Shadow Tower's floor sets, `prefabs/tower/floor_sets.binfab` (FACT, the same decode in
//! 103-455, 103-457 and 103-459; the exe loads it as `TowerFloorSetData`).
//!
//! The root's field 0 maps each set to `{0: its floors' scenarios, 1: [{0: its boss scenario, 1:
//! the boss's name key}], 2: its difficulties, Normal, Hard and Ultra}`, each difficulty `{0: the
//! flux, 1: a level, 2: [], 3: [a world tag], 4: a level, 5: a leaderboard icon, 6: a portrait}`.
//! INFERRED: field 0 is what opening the floor costs, fields 1 and 4 are zone levels, and the
//! world tag is the one the Titans' abilities check. The root's field 1 maps a delve vault's index
//! in its week, 0 to 5, to `{0: [{0: [{0: count, 1: item}…]}, {0: []}, {0: []}]}`: the vault's fixed
//! part, the first list's items (FACT the file; OBSERVED rows 0-2 item for item, gap-2-8 §6.1).

use serde::Serialize;

use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// Where the floor sets live.
pub const FLOOR_SETS_PATH: &str = "prefabs/tower/floor_sets.binfab";

/// One difficulty of a floor set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FloorLevel {
    /// Field 0: the flux.
    pub flux: i64,
    /// Fields 1 and 4: the levels (equal in every row the installs hold).
    pub levels: [i64; 2],
    /// Field 3: the world tags.
    pub world_tags: Vec<String>,
}

/// A floor set: its boss and its difficulties.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FloorSet {
    /// The boss scenario, `shadow_tower_boss_<boss>`.
    pub boss: String,
    /// The boss's name key.
    pub name: String,
    /// Normal, Hard and Ultra, in the file's order.
    pub levels: Vec<FloorLevel>,
}

/// The floor sets, by key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FloorSets {
    /// The sets in key order.
    pub sets: Vec<FloorSet>,
    /// Field 1: a delve vault's fixed part by its index in the week, each item with its count.
    pub vaults: Vec<Vec<(String, i64)>>,
}

/// The object of a vector element or map value, of one section or the first of several.
fn object<'a, 'b>(value: &'b Value<'a>) -> Option<&'b Object<'a>> {
    value
        .as_object()
        .or_else(|| value.as_sections().and_then(<[_]>::first))
}

fn level(entry: &Object<'_>) -> FloorLevel {
    let int = |field| {
        entry
            .get(field)
            .and_then(Value::as_zigzag)
            .unwrap_or_default()
    };
    FloorLevel {
        flux: int(0),
        levels: [int(1), int(4)],
        world_tags: entry
            .items(3)
            .unwrap_or_default()
            .iter()
            .filter_map(|tag| Some(tag.as_str()?.to_owned()))
            .collect(),
    }
}

/// The root's field 1 (module docs): each index's first list, in key order.
fn vaults(root: &Object<'_>) -> Vec<Vec<(String, i64)>> {
    let Some(Value::Map { entries, .. }) = root.get(1) else {
        return Vec::new();
    };
    let mut entries: Vec<&(u64, Value<'_>)> = entries.iter().collect();
    entries.sort_by_key(|(key, _)| *key);
    let row = |value: &Value<'_>| {
        let lists = object(value)
            .and_then(|row| row.items(0))
            .unwrap_or_default();
        let first = lists.first().and_then(object);
        let items = first.and_then(|first| first.items(0)).unwrap_or_default();
        let item = |item: &Value<'_>| {
            let item = object(item)?;
            Some((item.str(1)?.to_owned(), item.get(0)?.as_zigzag()?))
        };
        items.iter().filter_map(item).collect()
    };
    entries.into_iter().map(|(_, value)| row(value)).collect()
}

impl FloorSets {
    /// Parses the file; `None` when its root has no map in field 0.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let Some(Value::Map { entries, .. }) = doc.root()?.get(0) else {
            return None;
        };
        let mut entries: Vec<&(u64, Value<'_>)> = entries.iter().collect();
        entries.sort_by_key(|(key, _)| *key);
        let sets = entries
            .into_iter()
            .filter_map(|(_, value)| object(value))
            .map(|set| {
                let boss = set.items(1).and_then(<[_]>::first).and_then(object);
                let text = |field| boss.and_then(|boss| boss.str(field)).unwrap_or_default();
                FloorSet {
                    boss: text(0).to_owned(),
                    name: text(1).to_owned(),
                    levels: set
                        .items(2)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(object)
                        .map(level)
                        .collect(),
                }
            })
            .collect();
        Some(Self {
            sets,
            vaults: doc.root().map(vaults).unwrap_or_default(),
        })
    }

    /// Reads [`FLOOR_SETS_PATH`]; no set when the file does not parse.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file is missing or cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(FLOOR_SETS_PATH)?).unwrap_or_default())
    }

    /// The set whose boss scenario is `boss`.
    #[must_use]
    pub fn set(&self, boss: &str) -> Option<&FloorSet> {
        self.sets.iter().find(|set| set.boss == boss)
    }
}
