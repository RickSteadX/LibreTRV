//! What every player owns and what owning a collectable brings, `prefabs/collections/unlocks.binfab`.
//!
//! FACT (the 103-457 exe): the authority unlocks each collectable of the root's field 1 for every
//! player at every world join, with the reason `DefaultUnlock` (the collections component's join
//! hook, `0x140651ef0`), and on each new key the collectables of the field 0 rule it triggers, with
//! the reason `ChildUnlock` (`0x1405a45f0`). Field 0 is a vector of rules `{0: the trigger, 1: the
//! collectables it gives}`, field 1 a vector of collectables, each `{0: KCollectionType, 1: key}`.
//! OBSERVED (the 103-457 install): 73 defaults and 69 rules, one of them with no trigger (kind −1,
//! an empty key), which no unlock can meet and is left out.

use serde::Serialize;

use super::catalog::objects;
use super::recipes::Collectable;
use crate::binfab;
use crate::{Error, Install};

/// Where the table lives.
pub const UNLOCKS_PATH: &str = "prefabs/collections/unlocks.binfab";

/// The defaults and the child rules (module docs), in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Unlocks {
    /// What every player owns: the root's field 1.
    pub defaults: Vec<Collectable>,
    /// Each trigger with what owning it brings: the root's field 0.
    pub children: Vec<(Collectable, Vec<Collectable>)>,
}

impl Unlocks {
    /// Parses the table file; empty when its root does not read.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let Some(root) = doc.root() else {
            return Self::default();
        };
        let children = objects(root, 0)
            .filter_map(|rule| {
                let trigger = rule
                    .get(0)
                    .and_then(|value| value.as_sections()?.first())
                    .map(Collectable::read)?;
                let given = objects(rule, 1).map(Collectable::read).collect();
                (trigger.kind >= 0 && !trigger.key.is_empty()).then_some((trigger, given))
            })
            .collect();
        Self {
            defaults: objects(root, 1).map(Collectable::read).collect(),
            children,
        }
    }

    /// Reads [`UNLOCKS_PATH`].
    ///
    /// # Errors
    ///
    /// [`Error`] when the file is missing or cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(UNLOCKS_PATH)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_install_gives_its_defaults_and_child_rules() {
        let Some(root) = std::env::var_os("TROVE_INSTALL") else {
            return;
        };
        let unlocks = Unlocks::load(&Install::open(root).unwrap()).unwrap();
        assert_eq!((unlocks.defaults.len(), unlocks.children.len()), (73, 68));
        let flask = Collectable {
            kind: 6,
            key: "collections/flask/vial_basic".into(),
        };
        assert!(unlocks.defaults.contains(&flask));
        let (_, given) = (unlocks.children.iter())
            .find(|(trigger, _)| trigger.key == "collections/mount/dragon_newyear")
            .unwrap();
        assert_eq!(given[0].key, "collections/badge/dragon_newyear_bronze");
    }
}
