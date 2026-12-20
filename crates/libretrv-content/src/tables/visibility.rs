//! The visibility gates: every NPC and placeable prefab whose interaction requirement (0x1DE)
//! also decides whether a player sees it. It does so through its per-player flag 0x316, which
//! almost every gated prefab holds. Its f0 is a map of player entity id to an entry whose f0 is
//! the flag. f1 is the flag of a player with no entry, true in every prefab.

use std::collections::BTreeMap;

use super::recipes::Requirement;
use super::stations::INTERACTION_REQUIREMENT_COMPONENT;
use crate::binfab;
use crate::{Error, Install};

/// The per-player flag component (index 395).
pub const VISIBILITY_FLAG_COMPONENT: u64 = 0x316;

/// The flag driver component, whose holder's flags its own logic writes.
const FLAG_DRIVER_COMPONENT: u64 = 0x808;

/// The prefab folders whose entities may be gated: the NPCs and the placeables.
const GATED_PREFABS: [&str; 2] = ["prefabs/npc/**.binfab", "prefabs/placeable/**.binfab"];

/// Every gated prefab by path (`npc/noncombat/merchant_pentapod_catastrophe`), ASCII case folded,
/// with its 0x1DE's requirements.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VisibilityGates {
    by_path: BTreeMap<String, Vec<Requirement>>,
}

impl VisibilityGates {
    /// Reads every NPC and placeable prefab's gate; empty where the install has none.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut by_path = BTreeMap::new();
        for pattern in GATED_PREFABS {
            for (entry, data) in install.scan(install.entries(pattern)?) {
                if let Some(gate) = gate_of(&data?) {
                    by_path.insert(key(entry.path()), gate);
                }
            }
        }
        Ok(Self { by_path })
    }

    /// A table of the given `(path, requirements)` pairs, for tests.
    #[must_use]
    pub fn from_gates<P: AsRef<str>>(
        gates: impl IntoIterator<Item = (P, Vec<Requirement>)>,
    ) -> Self {
        let by_path = gates
            .into_iter()
            .map(|(path, gate)| (key(path.as_ref()), gate))
            .collect();
        Self { by_path }
    }

    /// The requirements that decide who sees the prefab `path` (`prefabs/`, `.binfab` and a
    /// leading `!` left out, ASCII case ignored); `None` for one that is not gated.
    #[must_use]
    pub fn gate(&self, path: &str) -> Option<&[Requirement]> {
        self.by_path.get(&key(path)).map(Vec::as_slice)
    }

    /// How many gated prefabs the table holds.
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

/// A prefab path as the table keys it.
fn key(path: &str) -> String {
    let path = path.trim_start_matches('!').trim_start_matches("prefabs/");
    path.trim_end_matches(".binfab").to_ascii_lowercase()
}

/// The requirements of a prefab's bytes that gate who sees it: those of its 0x1DE when it holds
/// the flag 0x316 and no driver 0x808.
fn gate_of(data: &[u8]) -> Option<Vec<Requirement>> {
    let entity = binfab::parse_entity(data).ok()?;
    entity.component(VISIBILITY_FLAG_COMPONENT)?;
    if entity.component(FLAG_DRIVER_COMPONENT).is_some() {
        return None;
    }
    let gate = Requirement::list(entity.component(INTERACTION_REQUIREMENT_COMPONENT)?);
    (!gate.is_empty()).then_some(gate)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The install's gates, where `TRV_INSTALL` names one. Fiona's asks `tags
    /// visibility_catastrophe`, and the driven flags of `biped_fluxion` are left out. The
    /// Catastrophe banner is equipment whose worn list holds `catastrophe_vision_banner`, which
    /// carries that tag. Its kill trigger's grave, `gameplay/catastrophe_grave`, is not run yet.
    #[test]
    fn gravesight_banner_reveals_fiona() {
        use super::super::{AbilityUses, ItemCatalog, Param};
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let gates = VisibilityGates::load(&install).unwrap();
        assert!(gates.len() > 300, "{} gates", gates.len());
        let fiona = gates
            .gate("npc/noncombat/merchant_pentapod_catastrophe")
            .unwrap();
        let tags = fiona.iter().find(|node| node.kind == "tags").unwrap();
        let gravesight = vec!["visibility_catastrophe".to_owned()];
        assert_eq!(tags.param(0), Some(&Param::Texts(gravesight)));
        assert!(gates.gate("prefabs/npc/biped_fluxion.binfab").is_none());
        let catalog = ItemCatalog::load(&install).unwrap();
        let (uses, prefabs) = AbilityUses::load(&install, &catalog, Vec::new()).unwrap();
        let banner = "equipment/banner/banner_catastrophe";
        assert!(uses.gear(banner));
        let vision = "abilities/equipment/catastrophe_vision_banner";
        let list = uses
            .get(banner)
            .and_then(|banner| banner.worn_effects())
            .unwrap();
        assert!(
            list.effects.iter().any(|effect| effect == vision),
            "{list:?}"
        );
        let tagged = prefabs
            .get(vision)
            .unwrap()
            .tags
            .iter()
            .any(|tag| tag == "visibility_catastrophe");
        assert!(tagged);
    }
}
