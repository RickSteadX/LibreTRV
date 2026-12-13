//! The critters' behaviour frames (G7c; `libretrv_world::geode::behaviours`): a critter's hit that
//! dealt a player nothing, to that player in one frame: the critter's `OnDamageDealt` of 0, the
//! push (`AddExternalVelocityLocal`) where its hit's knockback gives one, and `CancelFishing`
//! (OBSERVED mobs-critters §4, the gleemur's and the cragglepod's frames). The rest of a critter's
//! frames are the engine's (its states on 0x21A or 0x76, `EffectAdded`, `BulletFired`,
//! `BlocksChanged`).

use libretrv_codec::RawMessage;
use libretrv_world::geode::behaviours::CritterEvent;

use crate::protocol;
use crate::world::host::{Delivery, Via};

/// The frame of `event` on the world connection.
pub(in crate::world::host) fn frames(event: &CritterEvent) -> Vec<(Vec<RawMessage>, Via)> {
    let CritterEvent::Grazed {
        victim,
        critter,
        push,
    } = *event;
    let mut frame = vec![protocol::on_damage_dealt(critter.0, victim.0, 0)];
    frame.extend(push.map(|velocity| protocol::add_external_velocity(victim.0, velocity)));
    frame.push(protocol::cancel_fishing(victim.0));
    vec![(frame, Via::World(Delivery::Reliable))]
}
