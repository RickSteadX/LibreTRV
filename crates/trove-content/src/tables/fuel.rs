//! The fuel definitions, `prefabs/fuel/<name>.binfab`, one per fuel type 1 to 15 by the exe's
//! name table (FACT `FUN_1407dc7c0`, the table at 0x141329cc0; the ninja design's section 2.1),
//! each `{0: type, 1: max, 2: mode, 3: rate, 4: [flags]}` (OBSERVED, the install).
//! `prefabs/fuel/none` names type 2 too, but no type's name is `none`, so it is never read.

use std::collections::BTreeMap;

use super::catalog::float;
use super::effects::{whole, wholes};
use crate::binfab;
use crate::{Error, Install};

/// The fuel types' names, type 1 first (FACT, the exe's table).
pub const FUEL_NAMES: [&str; 15] = [
    "dragonpower",
    "shuriken",
    "flask",
    "upgrade",
    "bloodstone",
    "minion",
    "lunarmadness",
    "spiritcharge",
    "crimefighterstance",
    "crimefighterflight",
    "npcsubdue",
    "omnitool",
    "grapple",
    "melody",
    "divineradiance",
];

/// What a pool does by itself on the authority's tick (FACT `FUN_1406dc2f0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FuelMode {
    /// Mode 0: nothing.
    Keep,
    /// Mode 1: spends `rate` a second while above 0.
    Drain,
    /// Mode 2: back to 0 once `rate` seconds pass with no change.
    Reset,
}

/// One fuel type's definition.
#[derive(Debug, Clone, PartialEq)]
pub struct FuelDef {
    /// f1: the most a pool holds.
    pub max: f32,
    /// f2.
    pub mode: FuelMode,
    /// f3: the drain a second, or the quiet seconds before the reset.
    pub rate: f32,
    /// f4: 1 resets the pool at a class switch (FACT `FUN_1406469c0`), 2 puts it in 0x1CC's field
    /// 0 map (FACT `FUN_1406dbf10`).
    pub flags: Vec<i64>,
}

impl FuelDef {
    /// Whether a class switch resets the pool.
    #[must_use]
    pub fn resets_at_switch(&self) -> bool {
        self.flags.contains(&1)
    }

    /// The field of 0x1CC's object whose map holds the pool: 0 when f4 holds 2, else 1 (FACT;
    /// OBSERVED, each flask entry of the goldens in field 0, each shuriken one in field 1).
    #[must_use]
    pub fn map(&self) -> u64 {
        if self.flags.contains(&2) { 0 } else { 1 }
    }

    /// Reads a definition file; `None` when its root does not parse.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let root = doc.root()?;
        let mode = match whole(root, 2) {
            Some(1) => FuelMode::Drain,
            Some(2) => FuelMode::Reset,
            _ => FuelMode::Keep,
        };
        Some(Self {
            max: float(root, 1).unwrap_or(0.0),
            mode,
            rate: float(root, 3).unwrap_or(0.0),
            flags: wholes(root, 4),
        })
    }
}

/// The definitions, by fuel type.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FuelDefs(BTreeMap<u32, FuelDef>);

impl FuelDefs {
    /// Definitions given by type.
    #[must_use]
    pub fn from_defs(defs: impl IntoIterator<Item = (u32, FuelDef)>) -> Self {
        Self(defs.into_iter().collect())
    }

    /// Reads each name's file ([`FUEL_NAMES`]); a type whose file is missing or does not parse
    /// has no definition.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file that is there cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut defs = BTreeMap::new();
        for (kind, name) in (1..).zip(FUEL_NAMES) {
            let path = format!("prefabs/fuel/{name}.binfab");
            if install.entry(&path).is_some()
                && let Some(def) = FuelDef::parse(&install.read(&path)?)
            {
                defs.insert(kind, def);
            }
        }
        Ok(Self(defs))
    }

    /// The definition of type `kind`.
    #[must_use]
    pub fn get(&self, kind: u32) -> Option<&FuelDef> {
        self.0.get(&kind)
    }

    /// Every definition, by rising type.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &FuelDef)> {
        self.0.iter().map(|(kind, def)| (*kind, def))
    }
}
