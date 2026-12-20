//! The placed portals: the placeable objects that carry the placed-object component 0x134, read
//! for where they lead.

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::int;
use crate::binfab::{self, Entity};
use crate::{Error, Install};

pub const PLACED_OBJECT_COMPONENT: u64 = 0x134;

/// Type 1: an adventure world's portal.
pub const ADVENTURE_PORTAL: i64 = 1;

/// Type 4: a hub portal.
pub const HUB_PORTAL: i64 = 4;

/// Type 14: the Radiant Ruins' portal.
pub const SKY_PORTAL: i64 = 14;

/// Type 23: the tutorial's portal.
pub const TUTORIAL_PORTAL: i64 = 23;

/// Field 28 of a portal to the geode hub.
pub const GEODE_HUB: i64 = 1;

/// The linked portal component (index 333).
pub const LINKED_PORTAL_COMPONENT: u64 = 0x29A;

/// A portal an ability opens, its entity a portal itself (a bottle world's): 0x134 read whole.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct OpenPortal {
    /// Where it leads.
    pub portal: PlacedPortal,
    /// Field 2: how long the portal lasts, in seconds; `None` when it is permanent (-1, or no
    /// value given).
    pub seconds: Option<f64>,
    /// Field 3: the worlds it names (`adventureportal_fae`, `event_saminator`), lower-cased.
    pub worlds: Vec<String>,
}

impl OpenPortal {
    /// The portal `entity` is, if it carries 0x134.
    #[must_use]
    pub fn of<B: AsRef<[u8]>>(entity: &Entity<B>) -> Option<Self> {
        let portal = PlacedPortal::of(entity)?;
        let body = entity.component(PLACED_OBJECT_COMPONENT)?;
        let doc = binfab::parse_sections(body);
        let data = doc.sections.get(1);
        let seconds = data.and_then(|data| data.get(2)?.as_f32());
        let seconds = seconds.filter(|seconds| seconds.is_finite() && *seconds >= 0.0);
        let worlds = data.and_then(|data| data.items(3)).unwrap_or_default();
        let worlds = (worlds.iter())
            .filter_map(|world| Some(world.as_str()?.to_ascii_lowercase()))
            .collect();
        Some(Self {
            portal,
            seconds: seconds.map(f64::from),
            worlds,
        })
    }
}

/// The colour of `entity`'s linked portal, 0x29A's s1 f1, if it is one.
#[must_use]
pub fn linked_colour<B: AsRef<[u8]>>(entity: &Entity<B>) -> Option<i64> {
    let body = entity.component(LINKED_PORTAL_COMPONENT)?;
    let doc = binfab::parse_sections(body);
    Some(int(doc.sections.get(1)?, 1).unwrap_or_default())
}

/// A placed portal's data: 0x134's second section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PlacedPortal {
    /// Field 0: its type.
    pub kind: i64,
    /// Field 1: its zone level.
    pub level: i64,
    /// Field 28: the hub it names, -1 for none.
    pub hub: i64,
    /// Field 3's first key, lower-cased: the world it leads to by key; `None` for none.
    pub key: Option<String>,
}

impl PlacedPortal {
    /// The data of `entity`'s 0x134, if it carries one.
    #[must_use]
    pub fn of<B: AsRef<[u8]>>(entity: &Entity<B>) -> Option<Self> {
        let body = entity.component(PLACED_OBJECT_COMPONENT)?;
        let doc = binfab::parse_sections(body);
        let data = doc.sections.get(1)?;
        let keys = data.items(3).unwrap_or_default();
        let key = (keys.iter()).find_map(|key| Some(key.as_str()?.to_ascii_lowercase()));
        Some(Self {
            kind: int(data, 0).unwrap_or_default(),
            level: int(data, 1).unwrap_or_default(),
            hub: int(data, 28).unwrap_or(-1),
            key,
        })
    }
}

/// The placed portals of the install by prefab path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PortalBook {
    /// The portals by lower-cased path, relative to `prefabs/` without extension.
    portals: BTreeMap<String, PlacedPortal>,
    /// The linked portals' colours, by the same paths ([`linked_colour`]).
    linked: BTreeMap<String, i64>,
}

impl PortalBook {
    /// Reads every entity prefab under `prefabs/placeable/` that carries 0x134, and the linked
    /// portals there.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let (mut portals, mut linked) = (BTreeMap::new(), BTreeMap::new());
        for (entry, data) in install.scan(install.entries("prefabs/placeable/**.binfab")?) {
            let data = data?;
            let path = entry.path().strip_prefix("prefabs/");
            let Some(path) = path.and_then(|path| path.strip_suffix(".binfab")) else {
                continue;
            };
            let Ok(entity) = binfab::parse_entity(&data) else {
                continue;
            };
            if let Some(portal) = PlacedPortal::of(&entity) {
                portals.insert(path.to_ascii_lowercase(), portal);
            }
            if let Some(colour) = linked_colour(&entity) {
                linked.insert(path.to_ascii_lowercase(), colour);
            }
        }
        Ok(Self { portals, linked })
    }

    /// A book of these portals by path, relative to `prefabs/` without extension.
    #[must_use]
    pub fn from_portals(portals: impl IntoIterator<Item = (String, PlacedPortal)>) -> Self {
        let portals = portals
            .into_iter()
            .map(|(path, portal)| (path.to_ascii_lowercase(), portal))
            .collect();
        Self {
            portals,
            linked: BTreeMap::new(),
        }
    }

    /// The book with these linked portals' colours, by path as [`PortalBook::from_portals`].
    #[must_use]
    pub fn with_linked(mut self, linked: impl IntoIterator<Item = (String, i64)>) -> Self {
        let linked = linked.into_iter();
        (self.linked).extend(linked.map(|(path, colour)| (path.to_ascii_lowercase(), colour)));
        self
    }

    /// The colour of the linked portal at `path` (ASCII case ignored).
    #[must_use]
    pub fn linked(&self, path: &str) -> Option<i64> {
        self.linked.get(&path.to_ascii_lowercase()).copied()
    }

    /// The portal at `path`, relative to `prefabs/` without extension (ASCII case ignored).
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&PlacedPortal> {
        self.portals.get(&path.to_ascii_lowercase())
    }

    /// Number of portals.
    #[must_use]
    pub fn len(&self) -> usize {
        self.portals.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.portals.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_reads_named_hub_portals() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let book = PortalBook::load(&Install::open(root).unwrap()).unwrap();
        let hub = book.get("placeable/portal/hub_interactive").unwrap();
        assert_eq!((hub.kind, hub.hub), (HUB_PORTAL, -1));
        let geode = book.get("placeable/portal/hub_geode_interactive").unwrap();
        assert_eq!((geode.kind, geode.hub), (HUB_PORTAL, GEODE_HUB));
        let sky = book.get("placeable/portal/sky_interactive").unwrap();
        assert_eq!((sky.kind, sky.level), (SKY_PORTAL, 4));
        // The Drowned World's rank 9 portal leads by its key.
        let flood = book
            .get("placeable/portal/adventure2_flood_rank9_interactive")
            .unwrap();
        assert_eq!(
            (flood.kind, flood.level, flood.key.as_deref()),
            (SKY_PORTAL, 9, Some("adventure2portal_flood"))
        );
        let novice = book
            .get("placeable/portal/adventure_rank0_interactive")
            .unwrap();
        assert_eq!((novice.kind, novice.level), (ADVENTURE_PORTAL, 0));
        let tutorial = book.get("placeable/portal/tutorial_interactive").unwrap();
        assert_eq!(tutorial.kind, TUTORIAL_PORTAL);
        // The geode hub's transit portals, by colour.
        let colour = |path: &str| book.linked(&format!("placeable/portal/linked_geode_{path}"));
        assert_eq!(colour("blue_interactive"), Some(1));
        assert_eq!(colour("green_interactive"), Some(2));
    }
}
