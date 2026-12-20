//! The column view's own wire items: the turn a woken send goes after, and the
//! awake form's 0x00.

use libretrv_codec::RawMessage;
use libretrv_entity::{Delta, Val, wires};
use libretrv_world::EntityId;

/// 0x00's f2 on a prefab entity (2), as `forms` writes it.
const ENTITY_F2: i64 = 2;

/// `SetRotationLocal` of `entity` turned by `yaw` radians.
#[must_use]
pub fn turn(entity: EntityId, yaw: f32) -> RawMessage {
    crate::protocol::rotation_local(entity.0, yaw)
}

/// The awake form's 0x00 of `path`: {f0 `path`, f1 FLT_MAX, f2 2}.
#[must_use]
pub fn awake_entity(path: &str) -> (u64, Vec<u8>) {
    const IN_SCHEMA: &str = "0x00's fields are in the component schema, of their types, f1 \
                             an observed never-sent one";
    let mut delta = Delta::new(wires::ENTITY).expect(IN_SCHEMA);
    delta
        .set_in(0, 0, Val::Str(path.to_owned()))
        .and_then(|d| d.set_observed(0, 1, Val::F64(f64::from(f32::MAX))))
        .and_then(|d| d.set_in(0, 2, Val::Int(ENTITY_F2)))
        .expect(IN_SCHEMA);
    (delta.wire(), delta.encode())
}

#[cfg(test)]
mod tests {
    use libretrv_codec::generated::exe_103_457 as wire;
    use libretrv_codec::{Message, RawValue};
    use libretrv_world::delves::events::{CommonPart, Part};
    use libretrv_world::delves::types::{SpawnForm, SpawnRecord};

    use super::*;
    use crate::protocol::delves::forms;

    /// The deltalith's woken send turns it first by its spawn's quaternion (`12` + x y z w, f4
    /// 23). Its awake send carries 0x00 f1 FLT_MAX, and its woken one leaves it out. Both are the
    /// full form of its kind with the cell.
    #[test]
    fn woken_send_turns_first() {
        let entity = EntityId(142_102);
        let yaw = 180.0_f32;
        let turned = turn(entity, yaw.to_radians());
        assert_eq!(turned.type_id, wire::WorldNetEvent::TYPE_ID);
        let event =
            <wire::WorldNetEvent as libretrv_codec::typed::Message>::from_raw(&turned).unwrap();
        assert_eq!(event.event_name, "SetRotationLocal");
        assert_eq!(event.event_constant, Some(23));
        let quaternion = crate::protocol::yaw_quaternion(yaw.to_radians());
        let mut params = vec![0x12];
        params.extend(quaternion.iter().flat_map(|v| v.to_le_bytes()));
        assert_eq!(&event.params.bytes[..], params.as_slice());

        let at = [975.5, 16.0, 31.5];
        // No prefab for the record: the full form is its parts alone, whose 0x00 is compared.
        let record = |form| SpawnRecord {
            kind: None,
            prefab: String::new(),
            tier: 1,
            at,
            yaw: Some(yaw),
            form,
            parts: vec![Part::Common(CommonPart::Entity {
                path: "placeable/deco/delve/deltalith".to_owned(),
            })],
        };
        let flt_max = [0x16, 0x00, 0x00, 0x00, 0xe0, 0xff, 0xff, 0xef, 0x47];
        let body = |message: &RawMessage| match &message.fields[1].value {
            RawValue::Bytes(bytes) => bytes.to_vec(),
            other => panic!("f1 is the whole entity: {other:?}"),
        };
        let holds = |bytes: &[u8]| bytes.windows(flt_max.len()).any(|w| w == flt_max);
        let awake = forms::spawn(entity, &record(SpawnForm::Awake { kind: 39 }), None);
        let woken = forms::spawn(entity, &record(SpawnForm::Full { kind: 39 }), None);
        assert!(holds(&body(&awake)), "awake: {:02x?}", body(&awake));
        assert!(!holds(&body(&woken)), "woken: {:02x?}", body(&woken));
        for message in [&awake, &woken] {
            assert_eq!(message.type_id, wire::WorldSpawnEntity::TYPE_ID);
            // The kind byte zigzagged first, then the cell f3 f4 f5.
            assert_eq!(body(message)[0], 39 << 1);
            let cell: Vec<_> = message.fields[2..].iter().map(|f| f.num).collect();
            assert_eq!(cell, [3, 4, 5]);
        }
        // Only 0x00 differs: the awake form is the woken one with f1 put in.
        assert_eq!(body(&awake).len(), body(&woken).len() + flt_max.len());
    }
}
