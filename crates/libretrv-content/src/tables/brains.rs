//! The brain classes of the NPC prefabs: each creature of [`CREATURE_PREFABS`] by the class its
//! behaviour host (0xDE) names in f0 (`immobile`, `wanderer`, `scriptable`, ...). The install files
//! its creatures in two places: `npc/`, and `placeable/block/npc/`, the NPCs a world's blocks
//! stand (55 of its 58 creatures `scriptable`, FACT 103-475; OBSERVED: the geode hub's Amberine,
//! Gabbro, Lazul, Th'lan and their Sunseekers, all `placeable/block/npc/scriptable_npc_*`).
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

/// Where the install files its creatures (module docs).
const CREATURE_PREFABS: [&str; 2] = [NPC_PREFABS, "prefabs/placeable/block/npc/**"];

/// The brain class of every NPC creature prefab by path (`npc/outpost/adventurine_merchant`),
/// ASCII case folded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NpcBrains {
    by_path: BTreeMap<String, String>,
}

impl NpcBrains {
    /// Reads the brain class of every creature the install files in `npc/` and
    /// `placeable/block/npc/` (module docs); empty where the install has none.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut brains = Self::default();
        for prefabs in CREATURE_PREFABS {
            for entry in install.entries(prefabs)? {
                if let Some(class) = brain_of(&install.read_entry(entry)?) {
                    let path = entry.path().trim_start_matches("prefabs/");
                    let path = path.trim_end_matches(".binfab").to_ascii_lowercase();
                    brains.by_path.insert(path, class);
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::write_install;

    /// A creature prefab whose behaviour host names `class` (the install's form: f0 the class's
    /// object, f1 -1).
    fn creature(class: &str) -> Vec<u8> {
        let mut host = vec![0x2e, 0x08, u8::try_from(class.len()).unwrap()];
        host.extend_from_slice(class.as_bytes());
        host.extend_from_slice(&[0xae, 0x01, 0x1e, 0x1e, 0x10, 0x01, 0x1e]);
        let mut components = vec![0xde, 0x01, u8::try_from(host.len()).unwrap()];
        components.extend(host);
        let mut entity = vec![CREATURE, 0x00, u8::try_from(components.len()).unwrap()];
        entity.extend(components);
        entity
    }

    /// The geode hub's Amberine stands as a block's NPC: her brain is read beside the `npc/`
    /// creatures', so her begin stands as a `scriptable` one's (trvd's world host, `golden_thread`).
    #[test]
    fn the_creatures_a_worlds_blocks_stand_have_their_brains_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        let amberine = "placeable/block/npc/scriptable_npc_pebble_amberine_interactive";
        let files = vec![
            (
                "prefabs/npc/hub/qubesly_scriptable_01.binfab",
                creature("scriptable"),
            ),
            (
                "prefabs/npc/merchant_granny_hub.binfab",
                creature("wanderer"),
            ),
            (
                "prefabs/placeable/block/npc/scriptable_npc_pebble_amberine_interactive.binfab",
                creature("scriptable"),
            ),
            (
                "prefabs/placeable/block/sign.binfab",
                creature("scriptable"),
            ),
        ];
        write_install(dir.path(), &files);
        let install = Install::open(dir.path()).expect("open");
        let brains = NpcBrains::load(&install).expect("brains");
        assert_eq!(brains.brain(amberine), Some("scriptable"));
        assert_eq!(
            brains.brain(&format!("prefabs/{amberine}.binfab")),
            Some("scriptable")
        );
        assert_eq!(
            brains.brain("npc/hub/qubesly_scriptable_01"),
            Some("scriptable")
        );
        assert_eq!(brains.brain("npc/merchant_granny_hub"), Some("wanderer"));
        assert_eq!(brains.brain("placeable/block/sign"), None);
        assert_eq!(brains.len(), 3);
    }
}
