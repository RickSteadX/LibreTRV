//! A cave's ways out (G1; gap-2-4 §9, gap-1-12 §7-9): the recall's (`ability_homeworld`, its
//! 2100 ms channel the game's) and a death's (`libretrv_world::geode::visits::cave_exit`, its
//! transfer 124-142 ms after the death frame, data/geode/world.yaml `exits.death_ms`) both lead
//! to the geode hub, `WORLD_TRANSFER {0: 3, 1: 1, 2: 1, 3: 16, 4: 10, 6: "geode_hub"}`.

use libretrv_store::{AccountId, WorldId, WorldKind};

use super::Route;
use crate::travel::Destination;

/// Where the recall of `account`'s player in `world` of `kind` leads: from a cave, the geode hub.
pub(crate) fn recall_target(
    kind: WorldKind,
    account: AccountId,
    world: WorldId,
) -> Route<Destination> {
    let _ = (account, world);
    match kind {
        WorldKind::GeodeCave => Route::Handled(Destination::GeodeHub),
        _ => Route::NotHandled,
    }
}

/// Where a cave's death exit (a `DelveEvent::Transfer` to no world from a world of `kind`) leads:
/// from a cave, the geode hub after the death's wait.
pub(crate) fn death_target(kind: WorldKind) -> Route<Destination> {
    match kind {
        WorldKind::GeodeCave => Route::Handled(Destination::CaveDeath),
        _ => Route::NotHandled,
    }
}
