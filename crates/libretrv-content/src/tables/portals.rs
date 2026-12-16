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
//! (OBSERVED, a captured atlas). Field 3 lists the world keys the portal names, its first the
//! key a type-14 portal leads by (OBSERVED `adventure2portal_flood` on the Drowned World's rank
//! portals, f0 14, f1 = f21 the rank; the atlas item's f3 the same key, FACT).
//!
//! OBSERVED, the 103-457 install: `placeable/portal/hub_interactive` and its tutorial twin hold
//! type 4 and hub −1, `hub_trove_interactive` type 4 and hub 0, `hub_geode_interactive` type 4
//! and hub 1; `adventure_rank0_interactive` type 1 at level 0; `sky_interactive` type 14 at level
//! 4, the Radiant Ruins' (its name says Uber (4)). FACT, the 103-475 install: type 23 is held by
//! `placeable/portal/tutorial_interactive` and the Potion of Learning's portal alone (INFERRED:
//! the tutorial's). Field 2 is how long the portal stands, in seconds: −1 on every placed one, 600
//! on a bottle world's ([`OpenPortal`]).
//!
//! A linked portal holds 0x29A instead ([`LINKED_PORTAL_COMPONENT`]): its second section's f1 is
//! its colour (FACT, the 475 install: 0 on `linked_red` and `linked_hub`, 1 on the blue ones, 2 on
//! the green ones, 3 on `linked_yellow`), and a world's portals of one colour lead to each other
//! (OBSERVED: the geode hub's `LinkedPortalService` 0x29C holds two collections of two portals,
//! the entry's two blue and two green ones).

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

/// Type 23: the tutorial's portal (module docs).
pub const TUTORIAL_PORTAL: i64 = 23;

/// Field 28 of a portal to the geode hub (module docs).
pub const GEODE_HUB: i64 = 1;

/// The linked portal component (index 333; module docs).
pub const LINKED_PORTAL_COMPONENT: u64 = 0x29A;

/// A portal an ability opens, its entity a portal itself (a bottle world's): 0x134 read whole
/// (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct OpenPortal {
    /// Where it leads.
    pub portal: PlacedPortal,
    /// Field 2: how long it stands, in seconds; `None` for good (−1, or none given).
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

/// The colour of `entity`'s linked portal, 0x29A's s1 f1 (module docs), if it is one.
#[must_use]
pub fn linked_colour<B: AsRef<[u8]>>(entity: &Entity<B>) -> Option<i64> {
    let body = entity.component(LINKED_PORTAL_COMPONENT)?;
    let doc = binfab::parse_sections(body);
    Some(int(doc.sections.get(1)?, 1).unwrap_or_default())
}

/// A placed portal's data: 0x134's second section (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PlacedPortal {
    /// Field 0: its type.
    pub kind: i64,
    /// Field 1: its zone level.
    pub level: i64,
    /// Field 28: the hub it names, −1 for none.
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

/// The placed portals of the install by prefab path (module docs).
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
    ///
    /// # Errors
    ///
    /// [`Error`] when an archive entry cannot be read.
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

    /// The colour of the linked portal at `path` (module docs; ASCII case ignored).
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
        // The Drowned World's rank 9 portal leads by its key (FACT, notes/water/plan.md D1b).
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
