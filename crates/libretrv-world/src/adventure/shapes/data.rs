//! The shape rows of `data/shapes/<family>.yaml` (design wg2 3.13). A row is keyed by a biome
//! path's last part (`faewilds03`) or its family's biome name (`fae`, trvd's own recipes' zones);
//! it names its shape and the overrides the foundation reads, and its `params` block is its family
//! module's alone. A family's fields that all its paths share (one surface across its borders) sit
//! in the file's `shared:` block; its `blend`, the law of the blend at its zones' borders, its
//! `bedrock`, the rule of the bedrock's top ([`super::Blend`],
//! [`super::toolbox::bedrock::Bedrock`]), and its `covered_deep`, the value of its sea's top cell
//! under a solid, are the foundation's, not its module's.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::toolbox::bedrock::Bedrock;
use super::{Blend, Family};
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
    /// Its `shared.blend`, taken out of the block; the exponential law where it sets none.
    #[serde(skip)]
    pub(crate) blend: Blend,
    /// Its `shared.bedrock`, taken out of the block; the hash where it sets none.
    #[serde(skip)]
    pub(crate) bedrock: Bedrock,
    /// Its `shared.covered_deep`, taken out of the block: whether its sea's top water cell under
    /// a solid is deep water.
    #[serde(skip)]
    pub(crate) covered_deep: bool,
    /// Its `shared.coast`, taken out of the block: how its land falls toward its seas' grounds;
    /// none where it sets none.
    #[serde(skip)]
    pub(crate) coast: Option<CoastRow>,
}

/// A family file's `shared.coast` ([`super::Coast`]).
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CoastRow {
    /// How far from a sea's outline a land keeps all of its quantile, in blocks.
    pub(crate) reach: f64,
    /// The rows whose grounds are open sea.
    pub(crate) seas: Vec<String>,
    /// The rows whose land falls, each with the share of its quantile it keeps on a sea's outline.
    pub(crate) keep: BTreeMap<String, f64>,
    #[serde(rename = "src")]
    _src: String,
}

/// A family file's `shared.blend`.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BlendRow {
    kind: BlendLaw,
    /// The exponential law's falls by `e` over the reach.
    #[serde(default)]
    fall: Option<f64>,
    /// The linear law's reach, in blocks.
    #[serde(default)]
    half: Option<f64>,
    #[serde(rename = "src")]
    _src: String,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum BlendLaw {
    Exponential,
    Linear,
}

impl FamilyFile {
    /// The file with its `shared.blend`, `shared.bedrock` and `shared.covered_deep` read and taken
    /// out of `shared`.
    fn with_foundation(mut self) -> Result<Self, String> {
        let mut take = |key: &str| {
            (self.shared.as_mut())
                .and_then(serde_norway::Value::as_mapping_mut)
                .and_then(|shared| shared.remove(key))
        };
        let (row, bedrock, covered) = (take("blend"), take("bedrock"), take("covered_deep"));
        if let Some(coast) = take("coast") {
            let coast: CoastRow = serde_norway::from_value(coast)
                .map_err(|error| format!("shared.coast: {error}"))?;
            let shares = coast.keep.values().all(|keep| (0.0..=1.0).contains(keep));
            if !(shares && coast.reach > 0.0) {
                return Err("shared.coast: keeps from 0 to 1 and a positive reach".to_owned());
            }
            let rows = coast.seas.iter().chain(coast.keep.keys());
            if let Some(row) = rows.into_iter().find(|row| !self.rows.contains_key(*row)) {
                return Err(format!("shared.coast: {row} is no row of the file"));
            }
            self.coast = Some(coast);
        }
        if let Some(bedrock) = bedrock {
            self.bedrock = serde_norway::from_value(bedrock)
                .map_err(|error| format!("shared.bedrock: {error}"))?;
        }
        if let Some(covered) = covered {
            self.covered_deep = (covered.as_bool()).ok_or("shared.covered_deep: true or false")?;
        }
        let Some(row) = row else {
            return Ok(self);
        };
        let row: BlendRow =
            serde_norway::from_value(row).map_err(|error| format!("shared.blend: {error}"))?;
        let positive = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
        self.blend = match (row.kind, positive(row.fall), positive(row.half)) {
            (BlendLaw::Exponential, Some(fall), None) => Blend::exponential(fall),
            (BlendLaw::Linear, None, Some(half)) => Blend::Linear { half },
            _ => {
                return Err(
                    "shared.blend: exponential with a fall, or linear with a half".to_owned(),
                );
            }
        };
        Ok(self)
    }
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
/// Why it does not read: its YAML, a row's keys or its blend.
pub(crate) fn parse(family: Family, text: &str) -> Result<FamilyFile, String> {
    let refuse =
        |error: &dyn std::fmt::Display| format!("data/shapes/{}.yaml: {error}", family.name());
    let file: FamilyFile = serde_norway::from_str(text).map_err(|error| refuse(&error))?;
    file.with_foundation().map_err(|error| refuse(&error))
}

/// The file of `family`, as the crate embeds it.
///
/// # Panics
///
/// When one does not read: the shapes' tests read every one.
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

/// The adventure2 file whose `ground` block is `family`'s file, its key and text, if one is: the
/// Everdark's and the Drowned World's.
fn adventure2(family: Family) -> Option<(&'static str, &'static str)> {
    use crate::worlds::adventure2::{DROWNED, DROWNED_YAML, EVERDARK, EVERDARK_YAML};
    match family {
        Family::Shadow => Some((EVERDARK, EVERDARK_YAML)),
        Family::Flood => Some((DROWNED, DROWNED_YAML)),
        _ => None,
    }
}

/// The file of `family`: its own text's, an adventure2 family's the `ground` block of its world's
/// file, whose `family`, where it names one, is this one's.
fn read(family: Family) -> Result<FamilyFile, String> {
    let Some((key, _)) = adventure2(family) else {
        return parse(family, text(family));
    };
    let refuse = |error: &dyn std::fmt::Display| format!("adventure2/{key}.yaml: ground: {error}");
    let file = crate::worlds::WorldKey::of(key).ok_or_else(|| refuse(&"not built in"))?;
    let mut ground = file.file().ground.clone();
    if let Some(map) = ground.as_mapping_mut()
        && let Some(named) = map.remove("family")
        && named.as_str() != Some(family.name())
    {
        return Err(refuse(&"another family"));
    }
    // Through its text: a value's map does not read as a tagged enum (the soil's form).
    let text = serde_norway::to_string(&ground).map_err(|error| refuse(&error))?;
    let file: FamilyFile = serde_norway::from_str(&text).map_err(|error| refuse(&error))?;
    file.with_foundation().map_err(|error| refuse(&error))
}

/// The embedded text of `family`'s file (its adventure2 world's file for the Everdark's and the
/// Drowned World's).
pub(crate) fn text(family: Family) -> &'static str {
    if let Some((_, text)) = adventure2(family) {
        return text;
    }
    let at = Family::ALL
        .iter()
        .position(|&f| f == family)
        .unwrap_or_default();
    crate::data::SHAPES_YAML[at].1
}

/// FNV-1a of the 13 files' texts in [`Family::ALL`]'s order: the adventure2 families' aside,
/// which their shapes' versions hold, so that no other world's profile follows them.
pub(crate) fn digest() -> u64 {
    let mut digest = FNV_START;
    for family in Family::ALL.into_iter().filter(|&f| adventure2(f).is_none()) {
        fnv(&mut digest, text(family).as_bytes());
    }
    digest
}
