//! Delve modifiers on the wire: a deltalith's components, each its prefab's values. In run 1
//! frame 7, 0x2E has f0, f4 0.5 and f6 (0, 1, 0, ~0), and 0x60 is empty. 0x4A has f0 the
//! blueprint, f1 0.166666 and f2 1. 0xCE has f0 the title key, f1 the content key and f2 0.
//! 0x2C has f0 the particle and f8 1.0. The trigger marker is an effect change
//! (`EffectChange::Marked`).

use libretrv_codec::RawMessage;
use libretrv_entity::{Delta, Val, wires};
use libretrv_world::EntityId;
use libretrv_world::delves::mods::ModsPart;
use tracing::error;

/// 0x60, the interactable deco's (sent empty).
const INTERACTABLE: u64 = 0x60;
/// 0x4A, the model.
const MODEL: u64 = 0x4A;
/// 0xCE, the sign text.
const SIGN: u64 = 0xCE;
/// 0x2C, the particle effect.
const PARTICLE: u64 = 0x2C;

/// Sets `field` of `delta` to the whole `value` in whichever integer form its schema holds.
fn set_whole(delta: &mut Delta, field: u64, value: i64) -> Result<(), String> {
    let tries = [Val::Int(value), Val::I64(value), Val::Bool(value != 0)];
    for value in tries {
        if delta.set(field, value).is_ok() {
            return Ok(());
        }
    }
    Err(format!("field {field} holds no whole"))
}

/// The component of `part`, or the reason it could not be built.
fn build(part: &ModsPart) -> Result<(u64, Vec<u8>), String> {
    let error = |e: libretrv_entity::BuildError| e.to_string();
    let delta = match part {
        ModsPart::Transform { at, scale, yaw } => {
            let mut delta = Delta::new(wires::TRANSFORM).map_err(error)?;
            delta.set(0, Val::Floats(at.to_vec())).map_err(error)?;
            if let Some(scale) = scale {
                delta.set(4, Val::F32(*scale)).map_err(error)?;
            }
            let turn = crate::protocol::yaw_quaternion(yaw.to_radians());
            delta.set(6, Val::Floats(turn.to_vec())).map_err(error)?;
            delta
        }
        ModsPart::Interactable => Delta::new(INTERACTABLE).map_err(error)?,
        ModsPart::Model { blueprint, scale } => {
            let mut delta = Delta::new(MODEL).map_err(error)?;
            delta.set(0, Val::Str(blueprint.clone())).map_err(error)?;
            delta.set(1, Val::F32(*scale)).map_err(error)?;
            set_whole(&mut delta, 2, 1)?;
            delta
        }
        ModsPart::Sign { titles, contents } => {
            let mut delta = Delta::new(SIGN).map_err(error)?;
            let list = |keys: &[String]| Val::List(keys.iter().cloned().map(Val::Str).collect());
            delta.set(0, list(titles)).map_err(error)?;
            delta.set(1, list(contents)).map_err(error)?;
            delta
        }
        ModsPart::Particle { path, scale } => {
            let mut delta = Delta::new(PARTICLE).map_err(error)?;
            delta.set(0, Val::Str(path.clone())).map_err(error)?;
            delta.set(8, Val::F32(*scale)).map_err(error)?;
            delta
        }
    };
    Ok((delta.wire(), delta.encode()))
}

/// The component `part` writes, its wire and body; `None` for one the schema refuses (logged).
#[must_use]
pub fn component(part: &ModsPart) -> Option<(u64, Vec<u8>)> {
    build(part)
        .inspect_err(|reason| error!(%reason, ?part, "a deltalith's component could not be built"))
        .ok()
}

/// The net event `part` on `entity`; none of the modifiers' parts is one.
#[must_use]
pub fn net(entity: EntityId, part: &ModsPart) -> Option<RawMessage> {
    let _ = (entity, part);
    None
}
