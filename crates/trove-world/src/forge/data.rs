//! data/forge.yaml: the forges' rules no install table holds (gear upgrade design section 3.7),
//! each row naming its source.

use std::sync::LazyLock;

use serde::Deserialize;

use super::AuraLists;
use crate::data::DataError;

/// data/forge.yaml, read.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForgeData {
    /// The Enchanted Forge's auras ([`super::AuraBook`]).
    pub auras: AuraLists,
}

const FORGE_YAML: &str = include_str!("../../../../data/forge.yaml");

impl ForgeData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the forge's test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<ForgeData> =
            LazyLock::new(|| ForgeData::parse(FORGE_YAML).expect("built-in forge data"));
        &BUILTIN
    }

    /// The data of the file's text.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        serde_norway::from_str(text).map_err(|error| DataError(format!("forge.yaml: {error}")))
    }
}
