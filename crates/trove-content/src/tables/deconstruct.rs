//! The Loot Collector's yields (lc/design-lc-final.md section 4; FACT, the 103-457 exe and
//! install). The client previews them from these tables and never asks the server, so troved
//! reads the same ones and gives what the window showed.
//!
//! `prefabs/crafting/deconstruct` routes an item to a rule table by station kind
//! ([`upgrade_station`]): its root field 0 by item type, field 1 by collection type and field 2 by
//! prefab path, each entry `{0 key, 1 table, 2 kind}` (loader `FUN_1405af8e0`). An item without a
//! collectable (0x1BE) goes by its path at the kind, else by its type at the kind, else by its
//! type at AnyDeconstructor, where the first entry of its type counts; a collectable by its path,
//! else by its collection type (`FUN_1405ad700`, `FUN_1405af0e0`). A route counts only when its
//! table loaded. A table's root field 0 lists rules `{0 tags, 1 materials, 2 map of level → {0
//! materials}}`: each rule whose tags the item holds all of adds its materials and those of the
//! item's level, in rule order, skipping a count ≤ 0 or an empty path (`FUN_1405ad3d0`); a prefab
//! given twice is summed (INFERRED). No chance is involved. `prefabs/crafting/blacklist` names the
//! items the window never lists (`FUN_14066d490`).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::catalog::{int, objects, strings, text};
use super::enums::{item_rarity, upgrade_station};
use super::gems::int_map;
use super::upgrades::Material;
use crate::binfab::{self, Object};
use crate::{Error, Install};

/// Where the routes live.
pub const DECONSTRUCT_PATH: &str = "prefabs/crafting/deconstruct";

/// Where the items the window never lists live.
pub const BLACKLIST_PATH: &str = "prefabs/crafting/blacklist";

/// One rule of a table (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct YieldRule {
    /// Field 0: every tag the item must hold; none matches every item.
    pub tags: Vec<String>,
    /// Field 1: the materials it always gives.
    pub fixed: Vec<Material>,
    /// Field 2: the materials it gives at each level.
    pub by_level: BTreeMap<i64, Vec<Material>>,
}

/// What an item is looked up by, as the client sees it (`trove_world::deconstruct` builds it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deconstructable<'a> {
    /// Its prefab path, relative to `prefabs/`.
    pub path: &'a str,
    /// Its item type ([`super::item_type`]).
    pub item_type: i64,
    /// Its collection type when it is a collectable (`ItemDef::collection`).
    pub collection: Option<i64>,
    /// Its tag set: its tags, its rarity's ([`rarity_tag`]), a piece's stat bonus, a gem's tier and
    /// colour.
    pub tags: Vec<String>,
    /// Its level: a piece's stars, a gem's level, else −1.
    pub level: i64,
}

/// The routes, the rule tables and the blacklist (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DeconstructBook {
    /// Root field 0, in file order: (item type, kind, table).
    by_type: Vec<(i64, i64, String)>,
    /// Root field 1: (collection type, kind, table).
    by_collection: Vec<(i64, i64, String)>,
    /// Root field 2: (prefab path, kind, table).
    by_path: Vec<(String, i64, String)>,
    /// The rules of each table a route names, by its path.
    tables: BTreeMap<String, Vec<YieldRule>>,
    /// The blacklisted prefab paths.
    blacklist: BTreeSet<String>,
}

impl DeconstructBook {
    /// Reads [`DECONSTRUCT_PATH`], each table it names and [`BLACKLIST_PATH`]; an empty book when
    /// the install lacks the routes, a table or blacklist it lacks left out.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file the install lists cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let read = |path: &str| -> Result<Option<_>, Error> {
            let path = format!("{path}.binfab");
            install
                .entry(&path)
                .map(|_| install.read(&path))
                .transpose()
        };
        let Some(routes) = read(DECONSTRUCT_PATH)? else {
            return Ok(Self::default());
        };
        let mut book = Self::routes(&routes);
        let names: BTreeSet<String> = (book.by_type.iter().map(|(_, _, table)| table))
            .chain(book.by_collection.iter().map(|(_, _, table)| table))
            .chain(book.by_path.iter().map(|(_, _, table)| table))
            .cloned()
            .collect();
        for name in names {
            if let Some(data) = read(&name)? {
                book.tables.insert(name, rules(&data));
            }
        }
        if let Some(data) = read(BLACKLIST_PATH)? {
            let doc = binfab::parse_sections(&data);
            let blacklist = doc.root().map(|root| strings(root, 0)).unwrap_or_default();
            book.blacklist = blacklist.into_iter().collect();
        }
        Ok(book)
    }

    /// The routes of a `deconstruct` file, with no tables yet.
    fn routes(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let Some(root) = doc.root() else {
            return Self::default();
        };
        let kind = |route: &Object<'_>| int(route, 2).unwrap_or(-1);
        let keyed = |field| {
            objects(root, field)
                .map(|route| (int(route, 0).unwrap_or(-1), kind(route), text(route, 1)))
                .collect()
        };
        Self {
            by_type: keyed(0),
            by_collection: keyed(1),
            by_path: objects(root, 2)
                .map(|route| (text(route, 0), kind(route), text(route, 1)))
                .collect(),
            ..Self::default()
        }
    }

    /// This book with the table `table` of `rules`, which items of `item_type` are routed to at a
    /// station of `kind`: a hand-made book (tests).
    #[must_use]
    pub fn with_table(
        mut self,
        item_type: i64,
        kind: i64,
        table: &str,
        rules: Vec<YieldRule>,
    ) -> Self {
        self.by_type.push((item_type, kind, table.to_owned()));
        self.tables.insert(table.to_owned(), rules);
        self
    }

    /// Whether it holds no table: the install lacks them.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    /// Whether the window never lists the prefab at `path`.
    #[must_use]
    pub fn blacklisted(&self, path: &str) -> bool {
        self.blacklist.contains(path)
    }

    /// What `item` gives at a station of `kind`, per unit, in rule order (module docs).
    #[must_use]
    pub fn yields(&self, item: &Deconstructable<'_>, kind: i64) -> Vec<Material> {
        let rules = self.table(item, kind).map_or(&[][..], Vec::as_slice);
        let mut out: Vec<Material> = Vec::new();
        for rule in rules {
            if !rule.tags.iter().all(|tag| item.tags.contains(tag)) {
                continue;
            }
            let level = rule
                .by_level
                .get(&item.level)
                .map_or(&[][..], Vec::as_slice);
            for material in rule.fixed.iter().chain(level) {
                if material.count <= 0 || material.prefab.is_empty() {
                    continue;
                }
                match out.iter_mut().find(|had| had.prefab == material.prefab) {
                    Some(had) => had.count += material.count,
                    None => out.push(material.clone()),
                }
            }
        }
        out
    }

    /// The rules `item` is looked up in at `kind` (module docs).
    fn table(&self, item: &Deconstructable<'_>, kind: i64) -> Option<&Vec<YieldRule>> {
        let loaded = |table: &String| self.tables.get(table);
        let at = |routes: &[(i64, i64, String)], key, kind| {
            let mut routes = routes
                .iter()
                .filter(|route| route.0 == key && route.1 == kind);
            routes.find_map(|route| loaded(&route.2))
        };
        let mut by_path = self.by_path.iter();
        let by_path = by_path.find(|route| route.0 == item.path && route.1 == kind);
        if let Some(rules) = by_path.and_then(|route| loaded(&route.2)) {
            return Some(rules);
        }
        if let Some(collection) = item.collection {
            return at(&self.by_collection, collection, kind);
        }
        let any = upgrade_station::ANY_DECONSTRUCTOR;
        if kind == any {
            let mut routes = self
                .by_type
                .iter()
                .filter(|route| route.0 == item.item_type);
            return routes.find_map(|route| loaded(&route.2));
        }
        at(&self.by_type, item.item_type, kind).or_else(|| at(&self.by_type, item.item_type, any))
    }
}

/// The rules of a table file.
fn rules(data: &[u8]) -> Vec<YieldRule> {
    let doc = binfab::parse_sections(data);
    let Some(root) = doc.root() else {
        return Vec::new();
    };
    let materials = |object: &Object<'_>, field| {
        let material = |material: &Object<'_>| Material {
            prefab: text(material, 0),
            count: int(material, 1).unwrap_or_default(),
        };
        objects(object, field).map(material).collect()
    };
    let rule = |rule: &Object<'_>| {
        let levels = rule.get(2).and_then(int_map).unwrap_or_default().iter();
        let levels = levels.filter_map(|(level, held)| {
            Some((i64::try_from(*level).ok()?, materials(held.as_object()?, 0)))
        });
        YieldRule {
            tags: strings(rule, 0),
            fixed: materials(rule, 1),
            by_level: levels.collect(),
        }
    };
    objects(root, 0).map(rule).collect()
}

/// The tag of a rarity the rules match (FACT `FUN_1407eee40`): `Shadow Level n` for Shadow1 to 5,
/// `Radiant` and `Stellar Level n` for their alternating values, `Crystal` and `Mystic Level n`,
/// else the exe's name of the rarity ("Invalid" for none it names).
#[must_use]
pub fn rarity_tag(rarity: i64) -> String {
    use item_rarity::{CRYSTAL1, MYSTIC1, RADIANT1, SHADOW1, STELLAR1};
    let level = |first: i64, step: i64| (rarity - first) / step + 1;
    match rarity {
        SHADOW1..=11 => format!("Shadow Level {}", level(SHADOW1, 1)),
        RADIANT1..=20 if (rarity - RADIANT1) % 2 == 0 => {
            format!("Radiant Level {}", level(RADIANT1, 2))
        }
        STELLAR1..=21 if (rarity - STELLAR1) % 2 == 0 => {
            format!("Stellar Level {}", level(STELLAR1, 2))
        }
        CRYSTAL1..=26 => format!("Crystal Level {}", level(CRYSTAL1, 1)),
        MYSTIC1..=31 => format!("Mystic Level {}", level(MYSTIC1, 1)),
        _ => item_rarity::name(rarity).unwrap_or("Invalid").to_owned(),
    }
}
