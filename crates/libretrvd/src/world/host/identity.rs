//! Each served world as the official server named it: the one table a `requestWorld` objective, the
//! zone level a quest credit carries and the world's portal key read ([`world_identity`]).

use libretrv_store::{World, WorldKind};
use libretrv_world::SessionId;
use libretrv_world::worlds::{TierWorld, ZoneLevel};

use super::WorldHost;

/// A served world as the official server named it.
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

/// `world`'s identity; a delve's zone level is `delve_level`, its current tier's,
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
