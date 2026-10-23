//! How the client numbers classes on the wire, mapped to trove-world's [`ClassId`]s: one table,
//! replaceable in one place.
//!
//! `SetClass` carries an integer class (P1's hotkeys send `int class, uint 0`;
//! docs/research/p1-message-layer.md section 3.2). The number is the class's value in the
//! client's class enum, which the exe holds as a reflected table: 18 classes, `Knight` 0 to
//! `Solarion` 17, whose names lowercased are the class file stems (OBSERVED,
//! docs/research/s7-action-content.md section 2.5). The two `_ultimate` class files are not in
//! it. The table agrees with every class number the S1 capture showed
//! (docs/research/s1-gameplay-messages.md section 4.2). trove-world numbers its catalog by
//! position in the class table sorted by file stem (`trove_world::ClassCatalog`), which does not
//! match, so this table translates.
//!
//! The default is [`ClassNumbering::observed`], the pairs of [`CLASS_NUMBERS`] whose class the
//! content has. A number it does not name is refused: troved leaves the class as it is and logs
//! the number. For a build whose enum differs, update [`CLASS_NUMBERS`], or build a table with
//! [`ClassNumbering::from_stems`] and hand it to [`crate::ServerBuilder::class_numbering`].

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

/// The `(wire number, class file stem)` pairs of the client's class enum (OBSERVED in the exes of
/// builds 103-455 and 103-457, s7-action-content section 2.5: the reflected table of 24-byte
/// records `{name pointer, value, 0}` at file offset 0x13275F0 in 103-457, ending with `Invalid`
/// = 0xFFFFFFFF; the names lowercased).
pub const CLASS_NUMBERS: [(i64, &str); 18] = [
    (0, "knight"),
    (1, "gunslinger"),
    (2, "faetrickster"),
    (3, "dracolyte"),
    (4, "neonninja"),
    (5, "candybarbarian"),
    (6, "icemage"),
    (7, "shadowhunter"),
    (8, "piratelord"),
    (9, "adventurer"),
    (10, "tombraiser"),
    (11, "lunarlancer"),
    (12, "spirittank"),
    (13, "chloromancer"),
    (14, "dinotamer"),
    (15, "crimefighter"),
    (16, "bard"),
    (17, "solarion"),
];

/// The names of the exe's class enum `KPlayerClass`, in the order of [`CLASS_NUMBERS`] (FACT: the
/// strings at `0x14106dbe4` onward in the 103-457 exe). Lowercased, each is the class file stem
/// beside it in [`CLASS_NUMBERS`]. The store's class page grants a class by this name
/// (docs/research/showcase-store.md section 8, [`crate::world::content::ClassPage`]).
pub const CLASS_ENUM_NAMES: [&str; 18] = [
    "Knight",
    "GunSlinger",
    "FaeTrickster",
    "Dracolyte",
    "NeonNinja",
    "CandyBarbarian",
    "IceMage",
    "ShadowHunter",
    "PirateLord",
    "Adventurer",
    "TombRaiser",
    "LunarLancer",
    "SpiritTank",
    "Chloromancer",
    "DinoTamer",
    "CrimeFighter",
    "Bard",
    "Solarion",
];

/// The name the exe's class enum gives the class of file stem `stem` ([`CLASS_ENUM_NAMES`]);
/// `None` for a stem the enum does not name, such as the `_ultimate` variants.
#[must_use]
pub fn enum_name(stem: &str) -> Option<&'static str> {
    CLASS_ENUM_NAMES
        .iter()
        .copied()
        .find(|name| name.eq_ignore_ascii_case(stem))
}

/// Wire class numbers and trove-world classes, both ways.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassNumbering {
    to_class: BTreeMap<i64, ClassId>,
    to_wire: BTreeMap<ClassId, i64>,
}

impl ClassNumbering {
    /// The numbers of the exe's class enum ([`CLASS_NUMBERS`]) for the classes `catalog` has; the
    /// others, such as the `_ultimate` variants, have no wire number.
    #[must_use]
    pub fn observed(catalog: &ClassCatalog) -> Self {
        let mut numbering = Self {
            to_class: BTreeMap::new(),
            to_wire: BTreeMap::new(),
        };
        for (wire, stem) in CLASS_NUMBERS {
            if let Some(entry) = catalog.by_key(stem) {
                numbering.to_class.insert(wire, entry.id);
                numbering.to_wire.insert(entry.id, wire);
            }
        }
        numbering
    }

    /// A numbering from `(wire number, class file stem)` pairs, for a build whose class enum
    /// differs from [`CLASS_NUMBERS`]. Classes the pairs leave out have no wire number.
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
    use crate::world::tables;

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
    fn the_table_is_the_exe_enum_in_order() {
        for (position, (wire, stem)) in CLASS_NUMBERS.into_iter().enumerate() {
            assert_eq!(usize::try_from(wire).ok(), Some(position), "{stem}");
            assert_eq!(stem, stem.to_ascii_lowercase(), "a lowercased enum name");
            assert!(tables::PLACEHOLDER_CLASS_STEMS.contains(&stem), "{stem}");
            assert!(!stem.ends_with("_ultimate"), "{stem}");
        }
        assert_eq!(CLASS_NUMBERS[0], (0, "knight"));
        assert_eq!(CLASS_NUMBERS[1], (1, "gunslinger"));
        assert_eq!(CLASS_NUMBERS[17], (17, "solarion"));
    }

    #[test]
    fn the_enum_names_are_the_stems_in_the_enums_capitals() {
        for ((_, stem), name) in CLASS_NUMBERS.into_iter().zip(CLASS_ENUM_NAMES) {
            assert_eq!(name.to_ascii_lowercase(), stem);
            assert_ne!(name, stem, "{stem} keeps the enum's capitals");
            assert_eq!(enum_name(stem), Some(name));
        }
        assert_eq!(enum_name("gunslinger"), Some("GunSlinger"));
        assert_eq!(enum_name("icemage"), Some("IceMage"));
        assert_eq!(enum_name("dracolyte_ultimate"), None);
        assert_eq!(enum_name(""), None);
    }

    #[test]
    fn the_default_numbers_every_full_class_of_build_103_455() {
        let content = tables::placeholder();
        let catalog = &content.classes;
        let numbering = ClassNumbering::observed(catalog);
        assert_eq!(numbering.len(), 18);
        assert!(numbering.check(catalog).is_ok());
        for stem in tables::PLACEHOLDER_CLASS_STEMS {
            let class = catalog.by_key(stem).unwrap().id;
            assert_eq!(
                numbering.wire(class).is_some(),
                !stem.ends_with("_ultimate"),
                "{stem}"
            );
        }
        for (wire, stem) in CLASS_NUMBERS {
            assert_eq!(
                numbering.class(wire),
                catalog.by_key(stem).map(|entry| entry.id),
                "{stem}"
            );
        }
        // Not the alphabetical table positions trove-world numbers its catalog by.
        let knight = catalog.by_key("knight").unwrap().id;
        assert_eq!(numbering.wire(knight), Some(0));
        assert_ne!(knight, ClassId(0));
        for out_of_range in [-1, 18, i64::MAX, i64::MIN] {
            assert_eq!(numbering.class(out_of_range), None, "{out_of_range}");
        }
    }

    #[test]
    fn the_default_leaves_out_the_classes_a_catalog_lacks() {
        let catalog = catalog();
        let numbering = ClassNumbering::observed(&catalog);
        let knight = catalog.by_key("knight").unwrap().id;
        assert_eq!(numbering.len(), 3);
        assert_eq!(numbering.class(0), Some(knight));
        assert_eq!(numbering.wire(knight), Some(0));
        assert_eq!(
            numbering.class(1),
            catalog.by_key("gunslinger").map(|c| c.id)
        );
        assert_eq!(numbering.class(16), catalog.by_key("bard").map(|c| c.id));
        assert_eq!(
            numbering.class(2),
            None,
            "faetrickster is not in this catalog"
        );
        assert!(numbering.check(&catalog).is_ok());
    }

    #[test]
    fn another_numbering_replaces_the_table() {
        let catalog = catalog();
        let numbering =
            ClassNumbering::from_stems(&catalog, [(11, "knight"), (4, "bard")]).unwrap();
        let knight = catalog.by_key("knight").unwrap().id;
        assert_eq!(numbering.class(11), Some(knight));
        assert_eq!(numbering.wire(knight), Some(11));
        assert_eq!(
            numbering.class(0),
            None,
            "the enum's numbers no longer apply"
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
