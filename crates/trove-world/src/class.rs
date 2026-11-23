//! The class catalog: the classes a player can switch to.
//!
//! The classes come from trove-content's class table, one entry per `prefabs/class/*.binfab` (20 on
//! build 103-455: 18 full classes and two `_ultimate` variants; docs/research/s6-content-census.md
//! §4). PLAN.md MVP 4 makes every class available whatever its unlock state, so the catalog is also
//! the list of classes a player may switch to; the `_ultimate` variants are kept and flagged,
//! though the client's class enum does not name them (troved's world/classes.rs).
//!
//! [`ClassId`] numbering is INFERRED ([`crate::provisional`]): the position in the table sorted by
//! file stem, from 0. The wire's class numbers differ, and troved's world/classes.rs translates
//! them; [`ClassCatalog::with_ids`] takes other numbers where a host wants them.

use std::collections::HashSet;
use std::fmt;

use trove_content::tables::ClassInfo;

use crate::error::WorldError;

/// A class number (INFERRED numbering, see the module notes). The same value is stored in
/// trove-store's `profile_meta.active_class_id`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClassId(pub u32);

impl fmt::Display for ClassId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// One class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassEntry {
    /// Its number.
    pub id: ClassId,
    /// The prefab file stem, e.g. `gunslinger` or `dracolyte_ultimate`.
    pub key: String,
    /// Display text from the language table, when resolved (e.g. `Gunslinger`).
    pub display_name: Option<String>,
    /// Whether the file is a variant of a base class (the `_ultimate` files).
    pub is_variant: bool,
}

/// Every class, in id order.
#[derive(Clone, Debug, Default)]
pub struct ClassCatalog {
    entries: Vec<ClassEntry>,
}

impl ClassCatalog {
    /// The catalog of a class table (as returned by `trove_content::tables::load_classes`), sorted
    /// by file stem and numbered from 0. Fails on an empty table or a stem listed twice.
    pub fn from_classes(classes: &[ClassInfo]) -> Result<Self, WorldError> {
        let mut sorted: Vec<&ClassInfo> = classes.iter().collect();
        sorted.sort_by(|a, b| a.id.cmp(&b.id));
        let numbered = sorted
            .into_iter()
            .enumerate()
            .map(|(position, class)| {
                let id = u32::try_from(position).map_err(|_| {
                    WorldError::InvalidContent("class table has too many entries".into())
                })?;
                Ok((ClassId(id), class))
            })
            .collect::<Result<Vec<_>, WorldError>>()?;
        Self::with_ids(numbered)
    }

    /// A catalog with explicit numbers, for when the protocol's class numbering is known. Fails on
    /// an empty list, a stem or number listed twice, or an empty stem.
    pub fn with_ids<'a>(
        classes: impl IntoIterator<Item = (ClassId, &'a ClassInfo)>,
    ) -> Result<Self, WorldError> {
        let mut entries: Vec<ClassEntry> = Vec::new();
        let mut stems = HashSet::new();
        let mut ids = HashSet::new();
        for (id, class) in classes {
            if class.id.is_empty() {
                return Err(WorldError::InvalidContent(
                    "class table has an entry without a name".into(),
                ));
            }
            if !stems.insert(class.id.clone()) {
                return Err(WorldError::InvalidContent(format!(
                    "class table lists {:?} twice",
                    class.id
                )));
            }
            if !ids.insert(id) {
                return Err(WorldError::InvalidContent(format!(
                    "class number {id} is used twice"
                )));
            }
            entries.push(ClassEntry {
                id,
                key: class.id.clone(),
                display_name: class.display_name.clone(),
                is_variant: class.is_variant,
            });
        }
        if entries.is_empty() {
            return Err(WorldError::InvalidContent(
                "the class table is empty".into(),
            ));
        }
        entries.sort_by_key(|entry| entry.id);
        Ok(Self { entries })
    }

    /// Number of classes.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the catalog is empty (never true for a catalog built by this module).
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The class with this number.
    pub fn get(&self, id: ClassId) -> Option<&ClassEntry> {
        self.entries
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()
            .and_then(|index| self.entries.get(index))
    }

    /// Whether the number names a class.
    pub fn contains(&self, id: ClassId) -> bool {
        self.get(id).is_some()
    }

    /// The class with this file stem (ASCII case ignored).
    pub fn by_key(&self, key: &str) -> Option<&ClassEntry> {
        self.entries
            .iter()
            .find(|entry| entry.key.eq_ignore_ascii_case(key))
    }

    /// Every class in id order.
    pub fn iter(&self) -> impl Iterator<Item = &ClassEntry> {
        self.entries.iter()
    }

    /// The class of a player with no stored class: the first full class (not a variant) in id
    /// order, else the first class. Ours ([`crate::provisional`]).
    pub fn default_class(&self) -> Option<ClassId> {
        self.entries
            .iter()
            .find(|entry| !entry.is_variant)
            .or_else(|| self.entries.first())
            .map(|entry| entry.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, name: Option<&str>) -> ClassInfo {
        ClassInfo {
            id: id.into(),
            display_key: None,
            display_name: name.map(str::to_owned),
            is_variant: id.ends_with("_ultimate"),
        }
    }

    #[test]
    fn numbers_by_sorted_stem() {
        let table = [
            info("knight", Some("Knight")),
            info("dracolyte_ultimate", None),
            info("adventurer", Some("Boomeranger")),
            info("dracolyte", Some("Dracolyte")),
        ];
        let catalog = ClassCatalog::from_classes(&table).unwrap();
        let keys: Vec<_> = catalog.iter().map(|c| (c.id.0, c.key.as_str())).collect();
        assert_eq!(
            keys,
            [
                (0, "adventurer"),
                (1, "dracolyte"),
                (2, "dracolyte_ultimate"),
                (3, "knight")
            ]
        );
        assert_eq!(catalog.by_key("KNIGHT").map(|c| c.id), Some(ClassId(3)));
        assert_eq!(
            catalog.get(ClassId(1)).unwrap().display_name.as_deref(),
            Some("Dracolyte")
        );
        assert!(catalog.get(ClassId(2)).unwrap().is_variant);
        assert!(!catalog.contains(ClassId(4)));
        assert_eq!(catalog.default_class(), Some(ClassId(0)));
    }

    #[test]
    fn default_class_skips_variants() {
        let catalog =
            ClassCatalog::from_classes(&[info("a_ultimate", None), info("b", None)]).unwrap();
        assert_eq!(catalog.default_class(), Some(ClassId(1)));
        let only_variants = ClassCatalog::from_classes(&[info("a_ultimate", None)]).unwrap();
        assert_eq!(only_variants.default_class(), Some(ClassId(0)));
    }

    #[test]
    fn explicit_numbers_are_kept() {
        let knight = info("knight", None);
        let bard = info("bard", None);
        let catalog =
            ClassCatalog::with_ids([(ClassId(11), &knight), (ClassId(4), &bard)]).unwrap();
        let ids: Vec<_> = catalog.iter().map(|c| (c.id.0, c.key.as_str())).collect();
        assert_eq!(ids, [(4, "bard"), (11, "knight")]);
        assert_eq!(
            catalog.get(ClassId(11)).map(|c| c.key.as_str()),
            Some("knight")
        );
        assert!(ClassCatalog::with_ids([(ClassId(1), &knight), (ClassId(1), &bard)]).is_err());
    }

    #[test]
    fn rejects_empty_and_duplicate_tables() {
        assert!(ClassCatalog::from_classes(&[]).is_err());
        assert!(ClassCatalog::from_classes(&[info("knight", None), info("knight", None)]).is_err());
        assert!(ClassCatalog::from_classes(&[info("", None)]).is_err());
    }
}
