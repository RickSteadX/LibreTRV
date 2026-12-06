//! The NPC stores of the install: every NPC and placeable prefab with the NPC store component
//! 0x218, by how many catalogs it holds inline (s1 f0).
//!
//! The client opens a store's window by itself at the player's E and reads its first catalog
//! without a check (FACT `FUN_1403537b0`: `catalogs[index]` with no bound), so a store shown with
//! none ends the game (OBSERVED on the rig, the Outpost Merchant). The prefabs of the adventure
//! outposts' stores name their catalog and hold none (FACT, 103-457: the Outpost Merchant
//! `adventure_outpost`, the catastrophe pentapod `catastrophe`, the armor forge `armor`); the
//! official server sent their offers in the spawn (OBSERVED, c1 and the hub-world golden).
//! trvd's world host fills those it knows and does not show the others.
//!
//! A store whose interaction requirement (0x1DE) asks `ClubMember` serves only a member of the club
//! whose world it stands in ([`NpcStores::members_only`]; FACT: the club merchants' prefabs, the
//! fixture merchants, the Travelling Club Merchant and the Club Merchant Prince, and none of the
//! hub's).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::recipes::Requirement;
use super::stations::INTERACTION_REQUIREMENT_COMPONENT;
use crate::binfab;
use crate::{Error, Install};

/// The NPC store component (FACT, index 268).
pub const NPC_STORE_COMPONENT: u64 = 0x218;

/// The prefab folders whose entities may hold a store: the NPCs and the placeables (the armor
/// forge is one).
const STORE_PREFABS: [&str; 2] = ["prefabs/npc/**.binfab", "prefabs/placeable/**.binfab"];

/// Every store prefab by path (`npc/outpost/adventurine_merchant`), ASCII case folded, with the
/// number of catalogs it holds inline.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NpcStores {
    by_path: BTreeMap<String, usize>,
    /// The stores whose 0x1DE asks `ClubMember`, by the same paths.
    members_only: BTreeSet<String>,
}

impl NpcStores {
    /// Reads every NPC and placeable prefab's store; empty where the install has none.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let (mut by_path, mut members_only) = (BTreeMap::new(), BTreeSet::new());
        for pattern in STORE_PREFABS {
            for (entry, data) in install.scan(install.entries(pattern)?) {
                let data = data?;
                if let Some(catalogs) = npc_store_catalogs(&data) {
                    let path = entry.path().trim_start_matches("prefabs/");
                    let path = path.trim_end_matches(".binfab").to_ascii_lowercase();
                    if asks_club_member(&data) {
                        members_only.insert(path.clone());
                    }
                    by_path.insert(path, catalogs);
                }
            }
        }
        Ok(Self {
            by_path,
            members_only,
        })
    }

    /// A table of the given `(path, catalogs)` pairs, paths as [`NpcStores::catalogs`] takes them.
    #[must_use]
    pub fn from_stores<P: AsRef<str>>(stores: impl IntoIterator<Item = (P, usize)>) -> Self {
        let by_path = stores
            .into_iter()
            .map(|(path, catalogs)| (path.as_ref().to_ascii_lowercase(), catalogs))
            .collect();
        Self {
            by_path,
            members_only: BTreeSet::new(),
        }
    }

    /// The table with the stores `paths` asking `ClubMember` too ([`NpcStores::members_only`]).
    #[must_use]
    pub fn with_members_only<P: AsRef<str>>(mut self, paths: impl IntoIterator<Item = P>) -> Self {
        let paths = paths
            .into_iter()
            .map(|path| path.as_ref().to_ascii_lowercase());
        self.members_only.extend(paths);
        self
    }

    /// Whether the store prefab `path` (as [`NpcStores::catalogs`] takes it) serves only the
    /// members of the club whose world it stands in: its 0x1DE asks `ClubMember` (module docs).
    #[must_use]
    pub fn members_only(&self, path: &str) -> bool {
        let path = path
            .trim_start_matches("prefabs/")
            .trim_end_matches(".binfab");
        self.members_only.contains(&path.to_ascii_lowercase())
    }

    /// How many catalogs the store prefab `path` (`prefabs/` and `.binfab` left out, ASCII case
    /// ignored) holds inline; `None` for a prefab that is no store.
    #[must_use]
    pub fn catalogs(&self, path: &str) -> Option<usize> {
        let path = path
            .trim_start_matches("prefabs/")
            .trim_end_matches(".binfab");
        self.by_path.get(&path.to_ascii_lowercase()).copied()
    }

    /// How many store prefabs the table holds.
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

/// Whether a prefab's bytes hold an interaction requirement (0x1DE) one of whose top nodes is
/// `ClubMember`.
fn asks_club_member(data: &[u8]) -> bool {
    let Ok(entity) = binfab::parse_entity(data) else {
        return false;
    };
    let body = entity.component(INTERACTION_REQUIREMENT_COMPONENT);
    let nodes = body.map(Requirement::list).unwrap_or_default();
    nodes.iter().any(|node| node.kind == "clubmember")
}

/// How many catalogs a prefab's bytes hold in their store's s1 f0; `None` for one without a
/// store.
#[must_use]
pub fn npc_store_catalogs(data: &[u8]) -> Option<usize> {
    let entity = binfab::parse_entity(data).ok()?;
    let store = binfab::parse_sections(entity.component(NPC_STORE_COMPONENT)?);
    let catalogs = store.sections.get(1).and_then(|own| own.items(0));
    Some(catalogs.map_or(0, <[_]>::len))
}
