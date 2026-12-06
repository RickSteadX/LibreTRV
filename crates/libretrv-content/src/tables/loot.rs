//! The appearance pools generated gear takes its look from: `prefabs/loot/<pool>.binfab`.
//!
//! FACT, the 103-457 install (docs/research/s7-action-content.md section 4.1): 14 files, one per
//! kind of gear (`hat`, `face`, `weapon_<type>` for the six weapon types, `ring_<type>` for the four
//! rings, `pvpbanner`) and `dailybonus`. A file's root field 0 is a list of groups, each `{0: name,
//! 1: appearances}`, named after a status, a biome, an event or a costume set (`InProgress`,
//! `ReadyForGame`, `GearcraftingPhysical`, ...); an appearance is the class of 0x1BA field 0
//! ([`Appearance`]), and 114 of the 183 in `pvpbanner` name a banner prefab in field 6 instead of a
//! blueprint. The root's fields 1 to 3 are floats (UNKNOWN). The ring pools and `dailybonus` have
//! groups but no appearances. A style is a blueprint name (docs/research/gear-items.md section 4.2),
//! which [`AppearancePools::find`] looks up here. `dailybonus`'s days are read as
//! [`DailyBonuses`] too.

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{float, int, objects, strings, text};
use super::{Appearance, Modifier};
use crate::binfab;
use crate::{Error, Install};

/// Directory of the pools.
pub const LOOT_DIR: &str = "prefabs/loot";

/// One group of a pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppearanceGroup {
    /// Field 0: the group's name.
    pub name: String,
    /// Field 1: its appearances.
    pub appearances: Vec<Appearance>,
}

/// One pool file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppearancePool {
    /// The file stem (`hat`, `weapon_bow`, ...).
    pub name: String,
    /// Its groups, in file order.
    pub groups: Vec<AppearanceGroup>,
}

impl AppearancePool {
    /// Every appearance of the pool, group by group.
    pub fn appearances(&self) -> impl Iterator<Item = &Appearance> {
        self.groups.iter().flat_map(|group| &group.appearances)
    }
}

/// Reads one pool file named `name`; `None` when its root has no groups field.
#[must_use]
pub fn appearance_pool(name: &str, data: &[u8]) -> Option<AppearancePool> {
    let doc = binfab::parse_sections(data);
    let root = doc.root()?;
    root.items(0)?;
    let groups = objects(root, 0)
        .map(|group| AppearanceGroup {
            name: text(group, 0),
            appearances: objects(group, 1).map(Appearance::read).collect(),
        })
        .collect();
    Some(AppearancePool {
        name: name.to_owned(),
        groups,
    })
}

/// The pools of an install, sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AppearancePools {
    /// The pools, sorted by name.
    pub pools: Vec<AppearancePool>,
}

impl AppearancePools {
    /// Reads every binfab directly in [`LOOT_DIR`]; files without groups are skipped.
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let selected = install
            .entries_in_dir(LOOT_DIR)
            .filter(|entry| entry.extension() == Some("binfab"));
        let mut pools = Vec::new();
        for (entry, data) in install.scan(selected) {
            let data = data?;
            let name = entry.name().strip_suffix(".binfab").unwrap_or(entry.name());
            pools.extend(appearance_pool(name, &data));
        }
        pools.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self { pools })
    }

    /// The pool named `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&AppearancePool> {
        self.pools.iter().find(|pool| pool.name == name)
    }

    /// The first appearance of any pool whose blueprint is `blueprint` (ASCII case ignored).
    #[must_use]
    pub fn find(&self, blueprint: &str) -> Option<&Appearance> {
        self.pools
            .iter()
            .flat_map(AppearancePool::appearances)
            .find(|appearance| appearance.blueprint.eq_ignore_ascii_case(blueprint))
    }
}

/// The weekday Daily Bonus's data.
pub const DAILY_BONUS_PATH: &str = "prefabs/loot/dailybonus.binfab";

/// The stat rows, claim factors and loot tables of each weekday's Daily Bonus,
/// [`DAILY_BONUS_PATH`] (FACT, 103-457 and 103-475: root field 0 holds a day `{0: weekday,
/// Monday 0, ..., 4: its global loot table, 7: its world loot tables, 8: effects}`, an effect
/// `{0: kind, 1: its data}`, a `stats` effect's data the `ModData`s of its field 0; a `claim`
/// effect's data `{0: factor, 1: claim key}`, Friday's doubling the challenge claims). The
/// tables are names alone (`LootTable_Global_Mon`, ..., Wednesday's `LootTable_World_*`): their
/// rows were the official server's, which data/loot.yaml's `daily_bonus` gives.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DailyBonuses {
    /// The stat rows by weekday, the days with any.
    pub stats: BTreeMap<i64, Vec<Modifier>>,
    /// The claim factors by weekday, `(claim key, factor)` in file order, the days with any.
    pub claims: BTreeMap<i64, Vec<(String, f32)>>,
    /// The loot tables by weekday, its global one (f4) then its world ones (f7), the days with
    /// any.
    pub tables: BTreeMap<i64, Vec<String>>,
}

impl DailyBonuses {
    /// The days of a dailybonus file.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let Some(root) = doc.root() else {
            return Self::default();
        };
        let mut bonuses = Self::default();
        for day in objects(root, 0) {
            let Some(weekday) = int(day, 0) else {
                continue;
            };
            let data = |kind: &'static str| {
                objects(day, 8)
                    .filter(move |effect| effect.str(0) == Some(kind))
                    .filter_map(|effect| effect.get(1)?.as_object())
            };
            let rows: Vec<Modifier> = data("stats")
                .flat_map(|data| objects(data, 0).map(Modifier::read))
                .collect();
            let claims: Vec<(String, f32)> = data("claim")
                .filter_map(|data| Some((data.str(1)?.to_owned(), float(data, 0)?)))
                .collect();
            if !rows.is_empty() {
                bonuses.stats.insert(weekday, rows);
            }
            if !claims.is_empty() {
                bonuses.claims.insert(weekday, claims);
            }
            let global = Some(text(day, 4)).filter(|table| !table.is_empty());
            let tables: Vec<String> = global.into_iter().chain(strings(day, 7)).collect();
            if !tables.is_empty() {
                bonuses.tables.insert(weekday, tables);
            }
        }
        bonuses
    }

    /// Reads [`DAILY_BONUS_PATH`]; none when the install lacks it.
    ///
    /// # Errors
    ///
    /// [`Error`] when it cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        if install.entry(DAILY_BONUS_PATH).is_none() {
            return Ok(Self::default());
        }
        Ok(Self::parse(&install.read(DAILY_BONUS_PATH)?))
    }

    /// The stat rows of `weekday` (Monday 0), none for a day without.
    #[must_use]
    pub fn on(&self, weekday: i64) -> &[Modifier] {
        self.stats.get(&weekday).map_or(&[], Vec::as_slice)
    }

    /// The loot tables of `weekday` (Monday 0), its global one first; none for a day without.
    #[must_use]
    pub fn tables_on(&self, weekday: i64) -> &[String] {
        self.tables.get(&weekday).map_or(&[], Vec::as_slice)
    }

    /// The factor of claim `key` on `weekday` (Monday 0), 1.0 when the day names none.
    #[must_use]
    pub fn claim_factor(&self, weekday: i64, key: &str) -> f32 {
        self.claims
            .get(&weekday)
            .and_then(|claims| claims.iter().find(|(claim, _)| claim == key))
            .map_or(1.0, |(_, factor)| *factor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::{field, list};
    use crate::binfab::{Element, Object, Value, encode_sections};

    fn appearance(blueprint: &'static str, kind: u64) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                field(0, Value::Bytes(blueprint.as_bytes())),
                field(1, Value::Bytes(b"$zq_name")),
                field(2, Value::Bytes(b"")),
                field(3, Value::Varint(kind)),
                field(
                    4,
                    list(
                        vec![Value::Bytes(b"$CollectableTag_Zq")],
                        Element::Scalar(8),
                    ),
                ),
                field(5, Value::Bytes(b"")),
                field(6, Value::Bytes(b"")),
            ],
        })
    }

    fn group(name: &'static str, appearances: Vec<Value<'static>>) -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                field(0, Value::Bytes(name.as_bytes())),
                field(1, list(appearances, Element::Composite(2))),
            ],
        })
    }

    #[test]
    fn a_pool_lists_its_groups_appearances() {
        let file = encode_sections(&[Object {
            fields: vec![
                field(
                    0,
                    list(
                        vec![
                            group(
                                "InProgress",
                                vec![
                                    appearance("zq_hat_a.blueprint", 2),
                                    appearance("zq_helm_b.blueprint", 4),
                                ],
                            ),
                            group("ReadyForGame", Vec::new()),
                        ],
                        Element::Composite(2),
                    ),
                ),
                field(1, Value::Fixed32(0.6f32.to_bits())),
            ],
        }]);
        let pool = appearance_pool("hat", &file).expect("a pool");
        assert_eq!(pool.name, "hat");
        assert_eq!(pool.groups.len(), 2);
        assert_eq!(pool.groups[1].name, "ReadyForGame");
        let first = &pool.groups[0].appearances[0];
        assert_eq!(first.blueprint, "zq_hat_a.blueprint");
        assert_eq!(first.name_key, "$zq_name");
        // Zigzag 2 and 4: the appearance types Hat and Helmet.
        assert_eq!(first.appearance_type, 1);
        assert_eq!(pool.groups[0].appearances[1].appearance_type, 2);
        assert_eq!(first.tags, ["$CollectableTag_Zq"]);
        let pools = AppearancePools { pools: vec![pool] };
        assert_eq!(
            pools.find("ZQ_HELM_B.blueprint").map(|a| a.appearance_type),
            Some(2)
        );
        assert!(pools.find("zq_none.blueprint").is_none());
        assert!(pools.get("hat").is_some());
        // A root without groups is no pool.
        assert_eq!(
            appearance_pool("x", &encode_sections(&[Object::default()])),
            None
        );
    }
}
