//! What every player owns and what owning a collectable brings, `prefabs/collections/unlocks.binfab`.

use serde::Serialize;

use super::catalog::objects;
use super::recipes::Collectable;
use crate::binfab;
use crate::{Error, Install};

/// Where the table lives.
pub const UNLOCKS_PATH: &str = "prefabs/collections/unlocks.binfab";

/// The defaults and the child rules, in file order.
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
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(UNLOCKS_PATH)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_gives_defaults_and_children() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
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
