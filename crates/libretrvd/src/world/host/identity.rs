//! Each served world as the official server named it (C3 of the quest framework,
//! target/agents/notes/quests2/plan.md): the one table a `requestWorld` objective, the zone level
//! a quest credit carries and the world's portal key read ([`world_identity`]).
//!
//! | kind | world (FACT, the exe's world types, `libretrv_world::world_type`) | zone level | place (world definition f10, the world change's key) |
//! |---|---|---|---|
//! | adventure world of a tier | `Adventure` | its tier | `adventureportal_zonelevel_<tier>` (OBSERVED) |
//! | an adventure2 world (an adventure world of no tier: the Everdark, the Drowned World) | `Adventure` | its level (its data/adventure2 file's `levels`) | its file's portal key, `adventure2portal_shadow` and `adventure2portal_flood` (FACT, `expertise_gems_42` and `_13`; OBSERVED the Drowned World's transfer) |
//! | the Sky Realm | `Adventure` | `SKY_LEVEL` | `skyrealm` (OBSERVED) |
//! | the tutorial world | `Tutorial` | 0 | `adventureportal_tutorial` (OBSERVED) |
//! | the Shadow Tower's lobby | `Adventure` | none | `shadowtower_lobby` (FACT, `expertise_gems_18`) |
//! | a Shadow Tower run | `Adventure` | its floor's tier | `shadow_dungeon` (FACT) |
//! | the hub | `Hub` | none | its captured entry's |
//! | the geode hub | `Hub` | none | `geode_hub` (OBSERVED; FACT `rundown_timer_geodianthread_06`) |
//! | a delve | `Delve` | its current tier's (`libretrv_world::delves::births::level`) | `geode_delve` (data/delves/world.yaml, OBSERVED) |
//! | a geode cave | `Discovery` | none | `geode_cave_<letter>` (data/geode/world.yaml; FACT the Geodian thread's steps) |
//! | a cornerstone, a club's world | `Home` | none | its entry's |
//! | a vault club's world | `Storage` | none | its entry's |
//! | a coin game's world | `PVP` | none | its entry's |

use libretrv_store::{World, WorldKind};
use libretrv_world::SessionId;
use libretrv_world::worlds::{TierWorld, ZoneLevel};

use super::WorldHost;

/// A served world as the official server named it (module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorldIdentity {
    /// The world a `requestWorld` names: its type's name in the exe's table.
    pub(crate) world: &'static str,
    /// Its zone level, which its quest credits carry; `None` for a world of none.
    pub(crate) zone: Option<ZoneLevel>,
    /// Its portal key, the place a `requestWorld` names; `None` where its entry alone holds it.
    pub(crate) place: Option<String>,
}

impl WorldIdentity {
    /// Its zone level as an objective reads it, 0 for none.
    pub(crate) fn zone_level(&self) -> i64 {
        self.zone.map_or(0, |zone| i64::from(zone.get()))
    }
}

/// `world`'s identity (module docs); a delve's zone level is `delve_level`, its current tier's,
/// which only its live world knows.
pub(crate) fn world_identity(world: &World, delve_level: Option<ZoneLevel>) -> WorldIdentity {
    let kind = world.kind;
    let name = libretrv_world::world_type_name(libretrv_world::world_type(kind));
    let tiered = TierWorld::of_row(world);
    let stored = world.tier.map(|tier| ZoneLevel::clamped(i64::from(tier)));
    let zone = match kind {
        WorldKind::Delve => delve_level,
        _ => tiered.map(|tiered| tiered.tier).or(stored),
    };
    let place = match kind {
        WorldKind::GeodeHub => Some(crate::protocol::GEODE_PORTAL_KEY.to_owned()),
        WorldKind::TowerLobby => Some(crate::protocol::LOBBY_SCENARIO.0.to_owned()),
        WorldKind::Run => Some(crate::protocol::RUN_SCENARIO.0.to_owned()),
        WorldKind::Delve => Some(super::delves::data().world.enter_key.clone()),
        WorldKind::GeodeCave => libretrv_world::geode::Cave::letter_of(&world.name)
            .and_then(|letter| super::geode::entry::data().cave(letter))
            .map(|row| row.key.clone()),
        _ => tiered.map(|tiered| crate::protocol::portal_key(tiered.realm, tiered.tier)),
    };
    WorldIdentity {
        world: name.unwrap_or("Other"),
        zone,
        place,
    }
}

impl WorldHost {
    /// The identity of `session`'s player's world ([`world_identity`]), a delve's at its current
    /// tier; `None` out of a world.
    pub(super) fn identity_of(&self, session: SessionId) -> Option<WorldIdentity> {
        let world = self.registry.world_of(session)?;
        let instance = self.registry.instance(world)?;
        let delve = self.registry.delve(world).and_then(|delve| {
            let depth = u32::try_from(delve.depth()).ok()?;
            let level = libretrv_world::delves::births::level(depth);
            Some(ZoneLevel::clamped(i64::from(level)))
        });
        Some(world_identity(instance.world(), delve))
    }
}
