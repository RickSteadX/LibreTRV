//! The shape rows of `data/shapes/<family>.yaml` (design wg2 3.13). A row is keyed by a biome
//! path's last part (`faewilds03`) or its family's biome name (`fae`, trvd's own recipes' zones);
//! it names its shape and the overrides the foundation reads, and its `params` block is its family
//! module's alone. A family's fields that all its paths share (one surface across its borders) sit
//! in the file's `shared:` block.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::Family;
use crate::adventure::Plant;
use crate::columns::{FNV_START, fnv};

/// A family's file.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FamilyFile {
    /// The fields its paths share, read by its module.
    #[serde(default)]
    pub(crate) shared: Option<serde_norway::Value>,
    #[serde(default)]
    pub(crate) rows: BTreeMap<String, ShapeRow>,
}

/// A shape row.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShapeRow {
    /// The shape its family's module builds.
    pub(crate) shape: String,
    /// How far its neighbours' fields reach into its side of a border, in blocks
    /// ([`super::DEFAULT_REACH`] when left out).
    #[serde(default)]
    pub(crate) blend: Option<f64>,
    /// The radius of its tunnels in the cave fields' units (0 when left out: no official path
    /// has tunnels, design wg2 2.4).
    #[serde(default)]
    pub(crate) tunnels: Option<f64>,
    #[serde(default)]
    pub(crate) soil: Soil,
    /// The 3:0 hex-border wedge (design wg2 2.2), off when left out.
    #[serde(default)]
    pub(crate) wedge: Option<Wedge>,
    /// Its plants by level, in place of its biomes.yaml row's.
    #[serde(default)]
    pub(crate) plants: Option<LevelPlants>,
    /// The shape's own parameters.
    #[serde(default)]
    pub(crate) params: Option<serde_norway::Value>,
}

impl ShapeRow {
    /// Its reach ([`ShapeRow::blend`]).
    pub(crate) fn reach(&self) -> f64 {
        self.blend.unwrap_or(super::DEFAULT_REACH)
    }

    /// Its tunnels' radius ([`ShapeRow::tunnels`]).
    pub(crate) fn tunnels(&self) -> f64 {
        self.tunnels.unwrap_or(0.0)
    }

    /// Its parameters as `T`, the family module's own block.
    ///
    /// # Errors
    ///
    /// Why they do not read as `T`.
    pub(crate) fn params<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
        let value = self.params.clone().unwrap_or(serde_norway::Value::Null);
        serde_norway::from_value(value).map_err(|error| format!("params: {error}"))
    }
}

/// How a row's soil (grass and dirt, the tundra's snow and permafrost, the isles' sand) runs under
/// its top (design wg2 2.1).
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Soil {
    /// The exact tree: `floor(simplex at scale 100, out 4..12)` at absolute `(x, z)`, no seed.
    #[default]
    Tree,
    /// The tree's value moved by this before the floor (the spires' `floor(v + 0.77)`).
    TreeOffset(f64),
    /// The legacy soil depth (7 give or take 2 by a noise).
    Legacy,
}

/// The 3:0 hex-border wedge (design wg2 2.2): to `depth[0] - depth[1] * e` blocks under the top,
/// `e` the distance to the hex border, at least `least` near it; drawn on borders between zones
/// always, between two hexes of one zone at the rate `same_zone`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Wedge {
    pub(crate) depth: [f64; 2],
    pub(crate) same_zone: f64,
    #[serde(default)]
    pub(crate) least: f64,
}

/// A row's plants by level.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LevelPlants {
    #[serde(default)]
    pub(crate) upper: Vec<Plant>,
    #[serde(default)]
    pub(crate) lower: Vec<Plant>,
}

/// `text`, the file of `family`, read.
///
/// # Errors
///
/// Why it does not read: its YAML or a row's keys.
pub(crate) fn parse(family: Family, text: &str) -> Result<FamilyFile, String> {
    serde_norway::from_str(text)
        .map_err(|error| format!("data/shapes/{}.yaml: {error}", family.name()))
}

/// The file of `family`, as the crate embeds it.
///
/// # Panics
///
/// When one of the 13 does not read: the shapes' tests read every one.
pub(crate) fn file(family: Family) -> &'static FamilyFile {
    static FILES: LazyLock<Vec<FamilyFile>> = LazyLock::new(|| {
        Family::ALL
            .map(|family| read(family).unwrap_or_else(|error| panic!("{error}")))
            .into_iter()
            .collect()
    });
    let at = Family::ALL
        .iter()
        .position(|&f| f == family)
        .unwrap_or_default();
    &FILES[at]
}

/// The file of `family`: its own text's, the Everdark's the `ground` block of data/everdark.yaml.
fn read(family: Family) -> Result<FamilyFile, String> {
    if family == Family::Shadow {
        // Through its text: a value's map does not read as a tagged enum (the soil's form).
        let ground = &crate::worlds::Everdark::builtin().ground;
        let text = serde_norway::to_string(ground)
            .map_err(|error| format!("data/everdark.yaml: ground: {error}"))?;
        return serde_norway::from_str(&text)
            .map_err(|error| format!("data/everdark.yaml: ground: {error}"));
    }
    parse(family, text(family))
}

/// The embedded text of `family`'s file (data/everdark.yaml for the Everdark's).
pub(crate) fn text(family: Family) -> &'static str {
    if family == Family::Shadow {
        return crate::worlds::everdark::EVERDARK_YAML;
    }
    let at = Family::ALL
        .iter()
        .position(|&f| f == family)
        .unwrap_or_default();
    crate::data::SHAPES_YAML[at].1
}

/// FNV-1a of the 13 files' texts in [`Family::ALL`]'s order: the Everdark's aside, which its
/// shapes' version holds, so that no other world's profile follows it.
pub(crate) fn digest() -> u64 {
    let mut digest = FNV_START;
    for family in Family::ALL.into_iter().filter(|&f| f != Family::Shadow) {
        fnv(&mut digest, text(family).as_bytes());
    }
    digest
}
