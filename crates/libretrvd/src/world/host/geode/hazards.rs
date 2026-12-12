//! Blastflowers, turrets, clouds and milk on the wire (G6; `libretrv_world::geode::flowers`,
//! `turrets` and `clouds` keep their state): the frames of [`HazardEvent`]. The rest of their
//! frames are the engine's events (`MinionTargeted`, `MobHit`, `EffectAdded`, the explosion's
//! `AbilityEntitySpawned`, `BlockDamaged`, `BlocksChanged`).

use libretrv_codec::RawMessage;
use libretrv_entity::UpdateBuilder;
use libretrv_world::geode::flowers::HazardEvent;

use crate::protocol;
use crate::world::host::{Delivery, Via};

/// The ability slots (0x16).
const ABILITY_SLOTS: u64 = 0x16;

/// The flower's 0x16 at its trigger: slot 0 of its 16 touched (OBSERVED, the same 11 bytes on every
/// trigger of the cave captures, gap-2-10 §2).
const LIT_SLOTS: [u8; 11] = [
    0x3e, 0xae, 0x10, 0x04, 0x5e, 0x02, 0x01, 0x00, 0x1e, 0x08, 0x1e,
];

/// The frames of `event`, to every player present on the world connection.
pub(in crate::world::host) fn frames(event: &HazardEvent) -> Vec<(Vec<RawMessage>, Via)> {
    let messages = match event {
        // [SetRotationLocal], UseItemInSlot (0), the 0x16 touch (gap-2-10 §2).
        HazardEvent::Lit { flower, yaw } => {
            let mut touched = UpdateBuilder::new();
            touched.push_raw(ABILITY_SLOTS, LIT_SLOTS.to_vec());
            let turn = yaw.map(|yaw| protocol::rotation_local(flower.0, yaw));
            let used = protocol::mob_attack(flower.0, 0);
            let update = protocol::entity_update(flower.0, &[touched.bytes()]);
            turn.into_iter().chain([used, update]).collect()
        }
        HazardEvent::Energy { entity, energy } => {
            vec![protocol::set_combat_energy_local(
                entity.0,
                i64::from(*energy),
            )]
        }
        HazardEvent::Health { entity, health } => vec![protocol::health_update(entity.0, *health)],
    };
    vec![(messages, Via::World(Delivery::Reliable))]
}
