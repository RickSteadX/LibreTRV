//! How the client numbers classes on the wire, mapped to trove-world's [`ClassId`]s: one table,
//! replaceable in one place.
//!
//! `SetClass` carries an integer class (P1's hotkeys send `int class, uint 0`, example value 11;
//! docs/research/p1-message-layer.md section 3.2), but nothing local says which class a number
//! names; spike S7c reads it from a capture. trove-world numbers its catalog by position in the
//! class table sorted by file stem (`trove_world::ClassCatalog`, INFERRED there as well).
//!
//! INFERRED until S7c: [`ClassNumbering::table_positions`], wire number `n` names the class at
//! position `n` of that table (0 is `adventurer` on build 103-455, 19 `tombraiser`), and back.
//! When a capture shows the real numbering, either build this table from the observed pairs with
//! [`ClassNumbering::from_stems`] and hand it to [`crate::ServerBuilder::class_numbering`], or
//! build trove-world's catalog with `ClassCatalog::with_ids` so its ids are the wire numbers and
//! keep [`ClassNumbering::table_positions`]. A number the table does not name is refused: troved
//! leaves the class as it is and logs the refusal.

use std::collections::BTreeMap;

use trove_world::{ClassCatalog, ClassId};

/// Why a class numbering cannot be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClassNumberingError {
    /// A pair names a class file stem the catalog does not have.
    #[error("class {0:?} is not in the class table")]
    UnknownClass(String),
    /// A wire number is listed twice.
    #[error("class number {0} is listed twice")]
    DuplicateNumber(i64),
    /// A class is listed twice.
    #[error("class {0:?} is listed twice")]
    DuplicateClass(String),
    /// A numbering names a class the catalog does not have (it was built for another catalog).
    #[error("class {0} of the numbering is not in the class table")]
    NotInCatalog(ClassId),
}

/// Wire class numbers and trove-world classes, both ways.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassNumbering {
    to_class: BTreeMap<i64, ClassId>,
    to_wire: BTreeMap<ClassId, i64>,
}

impl ClassNumbering {
    /// The INFERRED numbering (module docs): every class of `catalog` under its own id.
    #[must_use]
    pub fn table_positions(catalog: &ClassCatalog) -> Self {
        let pairs: Vec<(i64, ClassId)> = catalog
            .iter()
            .map(|entry| (i64::from(entry.id.0), entry.id))
            .collect();
        Self {
            to_class: pairs.iter().copied().collect(),
            to_wire: pairs.iter().map(|&(wire, class)| (class, wire)).collect(),
        }
    }

    /// A numbering from `(wire number, class file stem)` pairs, for a numbering read from a
    /// capture. Classes the pairs leave out have no wire number.
    ///
    /// # Errors
    ///
    /// [`ClassNumberingError`] for an unknown stem or a number or class listed twice.
    pub fn from_stems<'a>(
        catalog: &ClassCatalog,
        pairs: impl IntoIterator<Item = (i64, &'a str)>,
    ) -> Result<Self, ClassNumberingError> {
        let mut numbering = Self {
            to_class: BTreeMap::new(),
            to_wire: BTreeMap::new(),
        };
        for (wire, stem) in pairs {
            let class = catalog
                .by_key(stem)
                .ok_or_else(|| ClassNumberingError::UnknownClass(stem.to_owned()))?
                .id;
            if numbering.to_class.insert(wire, class).is_some() {
                return Err(ClassNumberingError::DuplicateNumber(wire));
            }
            if numbering.to_wire.insert(class, wire).is_some() {
                return Err(ClassNumberingError::DuplicateClass(stem.to_owned()));
            }
        }
        Ok(numbering)
    }

    /// Checks that every class the numbering names is in `catalog`.
    ///
    /// # Errors
    ///
    /// [`ClassNumberingError::NotInCatalog`] for the first one that is not.
    pub fn check(&self, catalog: &ClassCatalog) -> Result<(), ClassNumberingError> {
        match self.to_wire.keys().find(|class| !catalog.contains(**class)) {
            Some(class) => Err(ClassNumberingError::NotInCatalog(*class)),
            None => Ok(()),
        }
    }

    /// The class a wire number names; `None` for a number outside the table.
    #[must_use]
    pub fn class(&self, wire: i64) -> Option<ClassId> {
        self.to_class.get(&wire).copied()
    }

    /// The wire number of a class; `None` for a class the table leaves out.
    #[must_use]
    pub fn wire(&self, class: ClassId) -> Option<i64> {
        self.to_wire.get(&class).copied()
    }

    /// Every `(wire number, class)` pair, by wire number.
    pub fn iter(&self) -> impl Iterator<Item = (i64, ClassId)> + '_ {
        self.to_class.iter().map(|(wire, class)| (*wire, *class))
    }

    /// Number of classes with a wire number.
    #[must_use]
    pub fn len(&self) -> usize {
        self.to_class.len()
    }

    /// Whether no class has a wire number.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.to_class.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use trove_content::tables::ClassInfo;

    use super::*;

    fn catalog() -> ClassCatalog {
        let classes: Vec<ClassInfo> = ["knight", "bard", "gunslinger"]
            .into_iter()
            .map(|stem| ClassInfo {
                id: stem.to_owned(),
                display_key: None,
                display_name: None,
                is_variant: false,
            })
            .collect();
        ClassCatalog::from_classes(&classes).unwrap()
    }

    #[test]
    fn table_positions_name_each_class_by_its_id() {
        let catalog = catalog();
        let numbering = ClassNumbering::table_positions(&catalog);
        assert_eq!(numbering.len(), 3);
        // Sorted by stem: bard 0, gunslinger 1, knight 2.
        assert_eq!(numbering.class(2), catalog.by_key("knight").map(|c| c.id));
        assert_eq!(numbering.wire(ClassId(0)), Some(0));
        for out_of_range in [-1, 3, i64::MAX, i64::MIN] {
            assert_eq!(numbering.class(out_of_range), None, "{out_of_range}");
        }
        assert!(numbering.check(&catalog).is_ok());
    }

    #[test]
    fn a_captured_numbering_replaces_the_table() {
        let catalog = catalog();
        let numbering =
            ClassNumbering::from_stems(&catalog, [(11, "knight"), (4, "bard")]).unwrap();
        let knight = catalog.by_key("knight").unwrap().id;
        assert_eq!(numbering.class(11), Some(knight));
        assert_eq!(numbering.wire(knight), Some(11));
        assert_eq!(
            numbering.class(2),
            None,
            "the table positions no longer apply"
        );
        assert_eq!(
            numbering.wire(catalog.by_key("gunslinger").unwrap().id),
            None
        );
        assert_eq!(
            ClassNumbering::from_stems(&catalog, [(1, "paladin")]),
            Err(ClassNumberingError::UnknownClass("paladin".to_owned()))
        );
        assert_eq!(
            ClassNumbering::from_stems(&catalog, [(1, "bard"), (1, "knight")]),
            Err(ClassNumberingError::DuplicateNumber(1))
        );
        assert_eq!(
            ClassNumbering::from_stems(&catalog, [(1, "bard"), (2, "bard")]),
            Err(ClassNumberingError::DuplicateClass("bard".to_owned()))
        );
        let other = ClassCatalog::from_classes(&[ClassInfo {
            id: "bard".to_owned(),
            display_key: None,
            display_name: None,
            is_variant: false,
        }])
        .unwrap();
        assert!(numbering.check(&other).is_err());
    }
}
