//! data/gear_values.yaml: the official values of new gear rolls, by rarity, class of piece and
//! stat, each row naming its source. A row fixes a new roll's 0-star value and, when it gives one,
//! its 5-star value ([`super::range`]); a row without a 5-star value takes its star gain from
//! forge.yaml as an unlisted roll does. A roll without a row takes tuning.yaml's ours ranges.

use std::sync::LazyLock;

use serde::Deserialize;

use super::{GearKind, RARITY_MAX, StatKind};
use crate::data::DataError;

/// The classes of piece a row is for (OBSERVED: the goldens' rolls are one range per class).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slots {
    /// Weapons ([`GearKind::Weapon`]).
    Weapon,
    /// Hats and faces.
    HatFace,
    /// Rings ([`GearKind::Ring`]).
    Ring,
}

impl Slots {
    /// The class of a piece of `kind`.
    #[must_use]
    pub fn of(kind: GearKind) -> Self {
        match kind {
            GearKind::Weapon => Self::Weapon,
            GearKind::Hat | GearKind::Face => Self::HatFace,
            GearKind::Ring => Self::Ring,
        }
    }
}

/// One row: a new roll of `stat` and `op` on a piece of `slots` at `rarity` holds `low` as its
/// 0-star value and `high`, when given, as its 5-star value.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// The `KItemRarity`.
    pub rarity: i64,
    /// The class of piece.
    pub slots: Slots,
    /// The stat.
    pub stat: i64,
    /// Its operation.
    pub op: i64,
    /// The 0-star value, 0x100 field 8's f8.
    pub low: f64,
    /// The 5-star value, its f9; `None` where the official one is not known, the star gain then
    /// forge.yaml's or tuning's.
    #[serde(default)]
    pub high: Option<f64>,
    /// Where the values come from (FACT, OBSERVED, INFERRED or ours).
    pub source: String,
}

impl Row {
    /// The stat it names.
    #[must_use]
    pub fn kind(&self) -> StatKind {
        StatKind {
            stat: self.stat,
            op: self.op,
        }
    }
}

/// data/gear_values.yaml, read.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GearValues {
    /// Every row, at most one a rarity, class and stat.
    pub rows: Vec<Row>,
}

const GEAR_VALUES_YAML: &str = include_str!("../../../../data/gear_values.yaml");

impl GearValues {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the gear's tests read it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<GearValues> =
            LazyLock::new(|| GearValues::parse(GEAR_VALUES_YAML).expect("built-in gear values"));
        &BUILTIN
    }

    /// The data of the file's text: a rarity outside the game's, a source left empty, a 0-star
    /// value of 0 or less, a 5-star value given below it, or a second row of one rarity, class
    /// and stat is refused.
    ///
    /// # Errors
    ///
    /// A [`DataError`] naming the first fault.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let fault = |what: String| DataError(format!("gear_values.yaml: {what}"));
        let values: Self =
            serde_norway::from_str(text).map_err(|error| fault(error.to_string()))?;
        for (at, row) in values.rows.iter().enumerate() {
            let name = format!("{} at {} on {:?}", row.kind(), row.rarity, row.slots);
            if !(0..=RARITY_MAX).contains(&row.rarity) {
                return Err(fault(format!("{name}: no such rarity")));
            }
            if row.source.trim().is_empty() {
                return Err(fault(format!("{name}: no source")));
            }
            if row.low <= 0.0 || row.high.is_some_and(|high| high < row.low) {
                return Err(fault(format!("{name}: {} to {:?}", row.low, row.high)));
            }
            let twice = values.rows[..at].iter().any(|other| {
                (other.rarity, other.slots, other.kind()) == (row.rarity, row.slots, row.kind())
            });
            if twice {
                return Err(fault(format!("{name}: twice")));
            }
        }
        Ok(values)
    }

    /// The row of `kind` on a piece of `item_type` at `rarity`, `None` where the file has none.
    #[must_use]
    pub fn row(&self, kind: StatKind, item_type: i64, rarity: i64) -> Option<&Row> {
        let slots = Slots::of(GearKind::of(item_type)?);
        self.rows
            .iter()
            .find(|row| (row.rarity, row.slots, row.kind()) == (rarity, slots, kind))
    }
}
