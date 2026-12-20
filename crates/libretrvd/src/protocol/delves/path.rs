//! The path's wire items: the checkpoint's
//! 0x3BC and 0xCE, the monolith's 0x3C0 and its 0x2C beam, the awake form's 0x52 f2, and the
//! checkpoint's `TeleportTo`.

use libretrv_codec::RawMessage;
use libretrv_entity::{Delta, Val};
use libretrv_world::EntityId;
use libretrv_world::delves::path::PathPart;

use crate::world::net_event::{self, Param};

const IN_SCHEMA: &str = "the path's fields are in the component schema, of their types";

/// The checkpoint's component (registry index 478).
pub const CHECKPOINT: u64 = 0x3BC;
/// The monolith's component (registry index 480).
pub const MONOLITH: u64 = 0x3C0;
/// The sign text.
pub const SIGN: u64 = 0xCE;
/// The particle effect.
pub const PARTICLE: u64 = 0x2C;
/// The animation player.
pub const ANIMATION: u64 = 0x52;

/// The component `part` writes, its wire and body; `None` for a net event alone.
#[must_use]
pub fn component(part: &PathPart) -> Option<(u64, Vec<u8>)> {
    let delta = match part {
        PathPart::Checkpoint { active, ticked } => {
            let mut delta = Delta::new(CHECKPOINT).expect(IN_SCHEMA);
            for (num, value) in [(0, active), (1, ticked)] {
                if let Some(value) = value {
                    delta.set_in(1, num, Val::Bool(*value)).expect(IN_SCHEMA);
                }
            }
            delta
        }
        PathPart::Sign { title, text } => {
            let mut delta = Delta::new(SIGN).expect(IN_SCHEMA);
            let key = |key: &str| Val::List(vec![Val::Str(key.to_owned())]);
            if let Some(title) = title {
                delta.set(0, key(title)).expect(IN_SCHEMA);
            }
            delta.set(1, key(text)).expect(IN_SCHEMA);
            delta
        }
        PathPart::Monolith { done, keys } => {
            let mut delta = Delta::new(MONOLITH).expect(IN_SCHEMA);
            delta.set_in(1, 0, Val::Bool(*done)).expect(IN_SCHEMA);
            if let Some((creature, modifier)) = keys {
                for (num, text) in [(1, creature.as_str()), (2, modifier.as_str()), (3, "")] {
                    delta
                        .set_in(1, num, Val::Str(text.to_owned()))
                        .expect(IN_SCHEMA);
                }
            }
            delta
        }
        PathPart::Beam(particle) => {
            let mut delta = Delta::new(PARTICLE).expect(IN_SCHEMA);
            delta.set(0, Val::Str(particle.clone())).expect(IN_SCHEMA);
            delta
        }
        PathPart::Animation(value) => {
            let mut delta = Delta::new(ANIMATION).expect(IN_SCHEMA);
            delta.set_observed(0, 2, Val::Int(*value)).expect(IN_SCHEMA);
            delta
        }
        PathPart::TeleportTo { .. } => return None,
    };
    Some((delta.wire(), delta.encode()))
}

/// The net event `part` on `entity`; `None` for a component alone.
#[must_use]
pub fn net(entity: EntityId, part: &PathPart) -> Option<RawMessage> {
    let PathPart::TeleportTo { at, yaw } = part else {
        return None;
    };
    let params = [Param::Vec3f(*at), Param::F32(*yaw)];
    Some(crate::protocol::events::action_event(
        entity.0,
        net_event::TELEPORT_TO,
        &params,
        0,
    ))
}
