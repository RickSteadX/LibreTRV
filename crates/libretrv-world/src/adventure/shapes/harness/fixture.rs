//! A family's acceptance fixture (design wg2 6.3): `tests/fixtures/biome_acceptance/<name>.yaml`,
//! OBSERVED statistics of the official columns with their tolerances, keyed by path, then by
//! metric name (the toolkit's, or the family's own). No cut column, map or position: numbers only.
//!
//! ```yaml
//! giantlands_01:
//!   status: active              # or pending: not checked yet
//!   tiers: [10, 13]             # the official columns' tiers, the sample's
//!   official_pure: 5724         # the official pure map columns, the full sample's size
//!   exclude: [spawn_plateau]    # block columns left out, by names the harness or family knows
//!   quick:                      # rules every column keeps: checked with every cargo test
//!     slope_2_31_pct: {official: 2.0, max: 3.0}
//!   full:                       # distributions: checked under TRV_BIOME_FULL=1
//!     covered_pct: {official: 66.1, range: [60, 71]}
//!     layers_major: {official: [33.9, 63.6, 2.5], tol: [5, 5, "<= 5"]}
//! ```
//!
//! An adventure2 ground's rows name its world's file and the seeds of the visits their numbers
//! came from, one a level of `tiers` in order (notes/water/plan.md D4b):
//! `adventure2: {key: drowned, seeds: [2058216969, 2832657604]}` beside `tiers: [6, 12]`; its path
//! is a ground's (`flood_highlands_shallow_01`), sampled by zone and slot. A flood ground's rows
//! may name each visit's floor cap (D4d), `floor_capped: [true, false]`, which the sample's worlds
//! then take in place of their seeds' draws.
//!
//! A row bounds its metric by `min`, `max`, `range` (each on every value of a list) or `tol`
//! around `official` (one for all, or one per value: a number, or `"<= x"` / `">= x"` for a bound
//! of its own); an `official` list shorter than the metric's covers its first values. `pending`
//! rows wait for the unit they name. `decorated` rows read the sample with its decorations
//! standing, read from the install `TRV_INSTALL` names, and are skipped without one. `where`,
//! `source` and `note` are words for the reader; `within` is a parameter a family's metric reads.

use std::collections::BTreeMap;
use std::path::PathBuf;

/// How close a value must come for a bound to hold: the fixtures' numbers are rounded to 0.1.
const SLACK: f64 = 1e-9;

/// A fixture file.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(transparent)]
pub(crate) struct Fixture {
    pub(crate) paths: BTreeMap<String, PathRows>,
}

/// Whether a path's rows are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Active,
    Pending,
}

/// A path's rows.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PathRows {
    pub(crate) status: Status,
    pub(crate) tiers: Vec<u8>,
    pub(crate) official_pure: usize,
    #[serde(default)]
    pub(crate) exclude: Vec<String>,
    #[serde(default)]
    pub(crate) quick: BTreeMap<String, Row>,
    #[serde(default)]
    pub(crate) full: BTreeMap<String, Row>,
    /// An adventure2 ground's world and visits ([`super::sample::take_adventure2`]).
    #[serde(default)]
    pub(crate) adventure2: Option<Adventure2Rows>,
}

/// An adventure2 ground's world: its file's key and its visits' seeds, one a level of `tiers`.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Adventure2Rows {
    pub(crate) key: String,
    pub(crate) seeds: Vec<u32>,
    /// Each visit's floor cap, as its capture showed it.
    #[serde(default)]
    pub(crate) floor_capped: Option<Vec<bool>>,
}

/// One number or a list of them.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(untagged)]
pub(crate) enum Numbers {
    One(f64),
    Many(Vec<f64>),
}

impl Numbers {
    fn values(&self) -> &[f64] {
        match self {
            Self::One(v) => std::slice::from_ref(v),
            Self::Many(vs) => vs,
        }
    }
}

/// A tolerance: a distance from the official value, or a bound of its own (`"<= 5"`).
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(untagged)]
pub(crate) enum Tol {
    By(f64),
    Bound(String),
}

/// One tolerance for all values, or one per value.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(untagged)]
pub(crate) enum Tols {
    One(Tol),
    Many(Vec<Tol>),
}

/// A metric's acceptance.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Row {
    #[serde(default)]
    pub(crate) official: Option<Numbers>,
    #[serde(default)]
    pub(crate) min: Option<f64>,
    #[serde(default)]
    pub(crate) max: Option<f64>,
    #[serde(default)]
    pub(crate) range: Option<[f64; 2]>,
    #[serde(default)]
    pub(crate) tol: Option<Tols>,
    /// The unit whose work the row waits for: skipped until then.
    #[serde(default)]
    pub(crate) pending: Option<String>,
    /// Whether it reads the sample with its decorations standing ([`super::sample::take`]).
    #[serde(default)]
    pub(crate) decorated: bool,
    #[serde(default)]
    pub(crate) within: Option<f64>,
    #[serde(default, rename = "where")]
    pub(crate) place: Option<String>,
    #[serde(default)]
    pub(crate) source: Option<String>,
    #[serde(default)]
    pub(crate) note: Option<String>,
}

impl Row {
    /// Whether `value` (a metric's) meets the row; why not when it does not.
    pub(crate) fn check(&self, value: &[f64]) -> Result<(), String> {
        if self.min.is_none() && self.max.is_none() && self.range.is_none() && self.tol.is_none() {
            return Err("the row bounds nothing".to_owned());
        }
        if value.is_empty() || value.iter().any(|v| v.is_nan()) {
            return Err(format!("no value to check: {value:?}"));
        }
        let fails = |what: String| Err(format!("{value:?} {what}"));
        for &v in value {
            if self.min.is_some_and(|min| v < min - SLACK) {
                return fails(format!("under min {}", self.min.unwrap_or_default()));
            }
            if self.max.is_some_and(|max| v > max + SLACK) {
                return fails(format!("over max {}", self.max.unwrap_or_default()));
            }
            if let Some([low, high]) = self.range
                && !(low - SLACK..=high + SLACK).contains(&v)
            {
                return fails(format!("outside {low}..{high}"));
            }
        }
        let Some(tols) = &self.tol else {
            return Ok(());
        };
        let official = (self.official.as_ref())
            .ok_or("a tol without an official value")?
            .values();
        if official.len() > value.len() {
            return fails(format!("shorter than the official {official:?}"));
        }
        for (n, (&o, &v)) in official.iter().zip(value).enumerate() {
            let tol = match tols {
                Tols::One(tol) => tol,
                Tols::Many(tols) => tols
                    .get(n)
                    .ok_or_else(|| format!("no tol for value {n} of {official:?}"))?,
            };
            let holds = match tol {
                Tol::By(by) => (v - o).abs() <= by + SLACK,
                Tol::Bound(bound) => bounded(bound, v)?,
            };
            if !holds {
                return fails(format!(
                    "value {n} off the official {official:?} by {tols:?}"
                ));
            }
        }
        Ok(())
    }
}

/// Whether `v` keeps the bound `"<= x"` or `">= x"`.
fn bounded(bound: &str, v: f64) -> Result<bool, String> {
    let bound = bound.trim();
    let number = |rest: &str| {
        (rest.trim().parse::<f64>()).map_err(|_| format!("tol {bound:?}: not a bound"))
    };
    if let Some(rest) = bound.strip_prefix("<=") {
        Ok(v <= number(rest)? + SLACK)
    } else if let Some(rest) = bound.strip_prefix(">=") {
        Ok(v >= number(rest)? - SLACK)
    } else {
        Err(format!("tol {bound:?}: not <= or >= a number"))
    }
}

/// The file of the fixture `name`.
fn file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/biome_acceptance")
        .join(format!("{name}.yaml"))
}

/// The fixture `name`, `None` while its family has written none.
///
/// # Panics
///
/// When it does not read: a fixture is the crate's own data.
pub(crate) fn load(name: &str) -> Option<Fixture> {
    let text = std::fs::read_to_string(file(name)).ok()?;
    Some(parse(&text).unwrap_or_else(|error| panic!("biome_acceptance/{name}.yaml: {error}")))
}

/// A fixture's text, read.
pub(crate) fn parse(text: &str) -> Result<Fixture, String> {
    serde_norway::from_str(text).map_err(|error| error.to_string())
}
