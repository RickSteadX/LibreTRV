//! The PvP and minigame stat ranges, `prefabs/pvp/data/stats/*_statranges.binfab`: what a
//! `SetStatRescaler` mode does to a player's stats (FACT 103-457 `FUN_14072f450`, `FUN_14081cb20`,
//! `FUN_14081d3b0`).
//!
//! Each file's root field 0 is a row per stat: f0 the stat (zigzag), f2 its floor and soft cap,
//! f4 where its square-root curve starts and f5 its factor, f6 whether the curve runs, f7 whether
//! a value below the curve's start rises to it, f8 the limit the soft cap eases to (FACT the row's
//! properties, `FUN_14081ba40`: the curve's start of default 0, its factor of default 1 and a pair
//! of default (0, 1) it does not read sit between f2 and f6; a minigame row's untouched f3, f4
//! and f5 hold (0, 1), 0 and 1). A stat with a
//! row goes, after its first stage and its set: through the curve, then up to the floor, then past
//! the soft cap toward the limit, `cap + (limit − cap)(1 − e^−((v − cap)/(limit − cap)))`, or down
//! to the cap with no limit above it. Field 1 holds the movement rows by PvP class role, which no
//! class of the install has (`pvp_classes` is empty), so they are not read.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::binfab::{self, Value};
use crate::{Error, Install};

/// Each `SetStatRescaler` mode and its file (FACT, the names `FUN_14072f450` swaps by mode).
pub const STAT_RANGE_PATHS: [(i64, &str); 4] = [
    (1, "prefabs/pvp/data/stats/pvp_statranges.binfab"),
    (2, "prefabs/pvp/data/stats/minigame_statranges.binfab"),
    (3, "prefabs/pvp/data/stats/pvp_bloodstone_statranges.binfab"),
    (
        4,
        "prefabs/pvp/data/stats/pvp_battleroyale_statranges.binfab",
    ),
];

/// One stat's row (module docs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct StatRange {
    /// The stat.
    pub stat: usize,
    /// Its floor.
    pub floor: f32,
    /// Its soft cap.
    pub cap: f32,
    /// Where its curve starts and its factor, when its curve runs.
    pub curve: Option<(f32, f32)>,
    /// Whether a value below the curve's start rises to it.
    pub raise: bool,
    /// What the soft cap eases toward; at or below the cap, the cap holds.
    pub limit: f32,
}

impl StatRange {
    /// `v` rescaled (module docs; FACT `FUN_14081d3b0`).
    #[must_use]
    pub fn rescale(&self, v: f32) -> f32 {
        let mut v = match self.curve {
            Some((start, _)) if v < start => {
                if self.raise {
                    start
                } else {
                    v
                }
            }
            Some((start, factor)) => (v - start).sqrt() * factor + start,
            None => v,
        };
        v = v.max(self.floor);
        if v > self.cap {
            let room = self.limit - self.cap;
            v = if room > 0.0 {
                self.cap + room * (1.0 - (-(v - self.cap) / room).exp())
            } else {
                self.cap
            };
        }
        v
    }
}

/// Every mode's rows, by mode.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StatRanges {
    /// Each mode's rows, by stat.
    pub modes: BTreeMap<i64, BTreeMap<usize, StatRange>>,
}

impl StatRanges {
    /// The rows of one file (module docs).
    #[must_use]
    pub fn parse(data: &[u8]) -> BTreeMap<usize, StatRange> {
        let doc = binfab::parse_sections(data);
        let rows = doc
            .root()
            .and_then(|root| root.items(0))
            .unwrap_or_default();
        let pair = |row: &binfab::Object<'_>, number| -> Option<[f32; 2]> {
            let items = row.items(number)?;
            Some([items.first()?.as_f32()?, items.get(1)?.as_f32()?])
        };
        let flag = |row: &binfab::Object<'_>, number| {
            row.get(number)
                .and_then(Value::as_varint)
                .is_some_and(|v| v != 0)
        };
        let float = |row: &binfab::Object<'_>, number| {
            row.get(number).and_then(Value::as_f32).unwrap_or_default()
        };
        let row = |row: &binfab::Object<'_>| -> Option<StatRange> {
            let stat = usize::try_from(row.get(0)?.as_zigzag()?).ok()?;
            let [floor, cap] = pair(row, 2)?;
            Some(StatRange {
                stat,
                floor,
                cap,
                curve: flag(row, 6).then(|| (float(row, 4), float(row, 5))),
                raise: flag(row, 7),
                limit: float(row, 8),
            })
        };
        let rows = rows.iter().filter_map(Value::as_object).filter_map(row);
        rows.map(|row| (row.stat, row)).collect()
    }

    /// Reads [`STAT_RANGE_PATHS`]; a file the install lacks leaves its mode out.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file it holds cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut modes = BTreeMap::new();
        for (mode, path) in STAT_RANGE_PATHS {
            if install.entry(path).is_some() {
                modes.insert(mode, Self::parse(&install.read(path)?));
            }
        }
        Ok(Self { modes })
    }

    /// Mode `mode`'s rows; none for 0 or a mode the install lacks.
    #[must_use]
    pub fn mode(&self, mode: i64) -> Option<&BTreeMap<usize, StatRange>> {
        self.modes.get(&mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installs_pvp_and_minigame_ranges() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let ranges = StatRanges::load(&Install::open(root).unwrap()).unwrap();
        assert_eq!(ranges.modes.len(), 4);
        // PvP's MaxHealth: from 15,000 at 5.8, capped at 40,000 easing to 52,000.
        let health = ranges.mode(1).unwrap()[&2];
        assert_eq!(
            (health.floor, health.cap, health.limit),
            (0.0, 40_000.0, 52_000.0)
        );
        assert_eq!(health.curve, Some((15_000.0, 5.8)));
        assert!(health.raise);
        // The minigames' movement speed is 55 whatever the player's.
        assert_eq!(ranges.mode(2).unwrap()[&8].rescale(130.0), 55.0);
        assert_eq!(ranges.mode(0), None);
    }
}
