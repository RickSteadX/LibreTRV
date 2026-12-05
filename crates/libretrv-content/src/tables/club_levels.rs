//! The club levels, `prefabs/club/levels.binfab` (FACT, 103-457 and 103-475 alike): root f0 500
//! (UNKNOWN; not the member cap, a club of 707 members was OBSERVED), f1 the rows by number 0 to 11,
//! each `{0: experience, 1: [{0: KFixtureType, 1: count}]}`, and f4 the Clubit vault's caps by the
//! Union's tier, -1 for none. Every number is zigzag.
//!
//! A new club is at level 0 and holds row 1's fixture places already (OBSERVED: 2 Base and 1 Event
//! in three new clubs' records), so row `level + 1` describes level `level`: the places it opens
//! and the experience it takes to the next level (INFERRED; row 0 is 0 and opens none). The last
//! row's level is the highest.

use super::effects::{whole, wholes};
use crate::binfab::{self, Value};
use crate::{Error, Install};

/// The levels file.
pub const CLUB_LEVELS_PATH: &str = "prefabs/club/levels.binfab";

/// One row of the levels file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClubLevelRow {
    /// f0: the experience the level before it takes to reach it (module docs).
    pub experience: i64,
    /// f1: the fixture places it opens, `(KFixtureType, count)`.
    pub places: Vec<(i64, i64)>,
}

/// The club levels (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClubLevels {
    /// The rows, by number from 0.
    pub rows: Vec<ClubLevelRow>,
    /// f4: the vault's caps by the Union's tier, -1 for none.
    pub vault_caps: Vec<i64>,
}

impl ClubLevels {
    /// Levels of the given rows, row 0 first.
    #[must_use]
    pub fn from_rows(rows: Vec<ClubLevelRow>) -> Self {
        Self {
            rows,
            vault_caps: Vec::new(),
        }
    }

    /// Reads the file; no rows when its root does not parse.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let Some(root) = doc.root() else {
            return Self::default();
        };
        let mut rows: Vec<(u64, ClubLevelRow)> = Vec::new();
        if let Some(Value::Map { entries, .. }) = root.get(1) {
            for (number, value) in entries {
                let Some(row) = value.as_object() else {
                    continue;
                };
                let places = (row.items(1).unwrap_or_default().iter())
                    .filter_map(Value::as_object)
                    .filter_map(|place| Some((whole(place, 0)?, whole(place, 1)?)))
                    .collect();
                let experience = whole(row, 0).unwrap_or(0);
                rows.push((*number, ClubLevelRow { experience, places }));
            }
        }
        rows.sort_by_key(|(number, _)| *number);
        Self {
            rows: rows.into_iter().map(|(_, row)| row).collect(),
            vault_caps: wholes(root, 4),
        }
    }

    /// Reads [`CLUB_LEVELS_PATH`]; none when the install lacks it.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file is there and cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        if install.entry(CLUB_LEVELS_PATH).is_none() {
            return Ok(Self::default());
        }
        Ok(Self::parse(&install.read(CLUB_LEVELS_PATH)?))
    }

    /// The experience level `level` takes to the next: row `level + 1`'s; `None` at the highest
    /// level (module docs).
    #[must_use]
    pub fn to_next(&self, level: u32) -> Option<i64> {
        let row = usize::try_from(level).ok()?.checked_add(1)?;
        self.rows.get(row).map(|row| row.experience.max(1))
    }

    /// The highest level: the last row's number less one, 0 with none.
    #[must_use]
    pub fn highest(&self) -> u32 {
        u32::try_from(self.rows.len().saturating_sub(1)).unwrap_or(u32::MAX)
    }
}
