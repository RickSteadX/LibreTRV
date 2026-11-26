//! The placed portals: the placeable objects that carry the placed-object component 0x134, read
//! for where they lead.
//!
//! FACT, the 103-457 exe: 0x134's second section, field 0, is the object's type, which the
//! client keeps at component +0xD8 and reads in its tooltip (`FUN_14038de40`): 4 a hub portal
//! (`$Portal_HubWorld`), 1, 14 and 15 an adventure portal (`FUN_14038d360`, its rank and
//! owner), 3 a return or specific-world portal (`$Portal_PreviousWorld`, `$Portal_SpecificWorld`)
//! and 6, 8, 9 and 10 a world portal (`$Portal_EnterWorld`). The ints are zigzag, as the
//! format's are. Field 1 is the portal's zone level, which the atlas's join copies from an
//! item's portal data (docs/research/w1-world-change-and-atlas.md section 3.1), and field 28 the
//! hub the portal names, the atlas's `SD_JOIN_WORLD` field 5: 0 the hub, 1 the geode hub
//! (OBSERVED, a captured atlas).
//!
//! OBSERVED, the 103-457 install: `placeable/portal/hub_interactive` and its tutorial twin hold
//! type 4 and hub −1, `hub_trove_interactive` type 4 and hub 0, `hub_geode_interactive` type 4
//! and hub 1; `adventure_rank0_interactive` type 1 at level 0; `sky_interactive` type 14 at level
//! 4, the Radiant Ruins' (its name says Uber (4)).

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::int;
use crate::binfab::{self, Entity};
use crate::{Error, Install};

/// The placed-object component.
pub const PLACED_OBJECT_COMPONENT: u64 = 0x134;

/// Type 1: an adventure world's portal (module docs).
pub const ADVENTURE_PORTAL: i64 = 1;

/// Type 4: a hub portal (module docs).
pub const HUB_PORTAL: i64 = 4;

/// Type 14: the Radiant Ruins' portal (module docs).
pub const SKY_PORTAL: i64 = 14;

/// Field 28 of a portal to the geode hub (module docs).
pub const GEODE_HUB: i64 = 1;

/// A placed portal's data: 0x134's second section (module docs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct PlacedPortal {
    /// Field 0: its type.
    pub kind: i64,
    /// Field 1: its zone level.
    pub level: i64,
    /// Field 28: the hub it names, −1 for none.
    pub hub: i64,
}

impl PlacedPortal {
    /// The data of `entity`'s 0x134, if it carries one.
    #[must_use]
    pub fn of<B: AsRef<[u8]>>(entity: &Entity<B>) -> Option<Self> {
        let body = entity.component(PLACED_OBJECT_COMPONENT)?;
        let doc = binfab::parse_sections(body);
        let data = doc.sections.get(1)?;
        Some(Self {
            kind: int(data, 0).unwrap_or_default(),
            level: int(data, 1).unwrap_or_default(),
            hub: int(data, 28).unwrap_or(-1),
        })
    }
}

/// The placed portals of the install by prefab path (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PortalBook {
    /// The portals by lower-cased path, relative to `prefabs/` without extension.
    portals: BTreeMap<String, PlacedPortal>,
}

impl PortalBook {
    /// Reads every entity prefab under `prefabs/placeable/` that carries 0x134.
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        let mut portals = BTreeMap::new();
        for (entry, data) in install.scan(install.entries("prefabs/placeable/**.binfab")?) {
            let data = data?;
            let path = entry.path().strip_prefix("prefabs/");
            let Some(path) = path.and_then(|path| path.strip_suffix(".binfab")) else {
                continue;
            };
            let portal = binfab::parse_entity(&data)
                .ok()
                .and_then(|entity| PlacedPortal::of(&entity));
            if let Some(portal) = portal {
                portals.insert(path.to_ascii_lowercase(), portal);
            }
        }
        Ok(Self { portals })
    }

    /// A book of these portals by path, relative to `prefabs/` without extension.
    #[must_use]
    pub fn from_portals(portals: impl IntoIterator<Item = (String, PlacedPortal)>) -> Self {
        let portals = portals
            .into_iter()
            .map(|(path, portal)| (path.to_ascii_lowercase(), portal))
            .collect();
        Self { portals }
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
    fn the_installs_hub_portals_when_one_is_named() {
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
        let novice = book
            .get("placeable/portal/adventure_rank0_interactive")
            .unwrap();
        assert_eq!((novice.kind, novice.level), (ADVENTURE_PORTAL, 0));
    }
}
