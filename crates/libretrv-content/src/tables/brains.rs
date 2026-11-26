//! The brain classes of the NPC prefabs: each creature of [`NPC_PREFABS`] by the class its
//! behaviour host (0xDE) names in f0 (`immobile`, `wanderer`, `scriptable`, ...).
//!
//! The prefabs leave the host's f1, the component that runs the brain, at -1 (FACT, the install),
//! and the client does not fill it on a spawned NPC (OBSERVED, the rig): the server does, adding
//! that component with the brain's states (FACT, the brain classes' builders `FUN_14074de00`,
//! `FUN_14074f530`; OBSERVED, c1's outpost NPCs). A creature spawned from its prefab alone
//! therefore runs no brain on the client, and an NPC store's begin, which sets the brain's state 7,
//! reads through the missing component and ends the game (FACT `FUN_1406fe2a0`; OBSERVED on the
//! rig). trvd's world host adds them to a placed creature's spawn by this table.

use std::collections::BTreeMap;

use serde::Serialize;

use super::activities::NPC_PREFABS;
use super::catalog::text;
use crate::binfab::{self, Value};
use crate::{Error, Install};

/// The behaviour host's component type.
const BEHAVIOUR_HOST: u64 = 0xDE;

/// The entity kind of a creature, 44 (`0x58` zigzag; FACT).
const CREATURE: u8 = 0x58;

/// The brain class of every NPC creature prefab by path (`npc/outpost/adventurine_merchant`),
/// ASCII case folded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NpcBrains {
    by_path: BTreeMap<String, String>,
}

impl NpcBrains {
    /// Reads the brain class of every creature of [`NPC_PREFABS`]; empty where the install has
    /// none.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut brains = Self::default();
        for entry in install.entries(NPC_PREFABS)? {
            if let Some(class) = brain_of(&install.read_entry(entry)?) {
                let path = entry.path().trim_start_matches("prefabs/");
                let path = path.trim_end_matches(".binfab").to_ascii_lowercase();
                brains.by_path.insert(path, class);
            }
        }
        Ok(brains)
    }

    /// A table of the given `(path, class)` pairs, paths as [`NpcBrains::brain`] takes them.
    #[must_use]
    pub fn from_brains<P: AsRef<str>, C: Into<String>>(
        brains: impl IntoIterator<Item = (P, C)>,
    ) -> Self {
        let by_path = brains
            .into_iter()
            .map(|(path, class)| (path.as_ref().to_ascii_lowercase(), class.into()))
            .collect();
        Self { by_path }
    }

    /// The brain class of the creature prefab `path` (`prefabs/` and `.binfab` left out), ASCII
    /// case ignored; `None` for one that is no creature with a brain.
    #[must_use]
    pub fn brain(&self, path: &str) -> Option<&str> {
        let path = path
            .trim_start_matches("prefabs/")
            .trim_end_matches(".binfab");
        self.by_path
            .get(&path.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// How many creatures the table holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }
}

/// The brain class of a creature prefab's bytes: its behaviour host's f0, a polymorphic object
/// whose type name is the class; `None` for another kind or a creature without one.
#[must_use]
pub fn brain_of(data: &[u8]) -> Option<String> {
    let entity = binfab::parse_entity(data).ok()?;
    if entity.kind != CREATURE {
        return None;
    }
    let host = binfab::parse_sections(entity.component(BEHAVIOUR_HOST)?);
    let definition = host.sections.first()?.get(0).and_then(Value::as_object)?;
    let class = text(definition, 0);
    (!class.is_empty()).then_some(class)
}
