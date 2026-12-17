use super::*;
use libretrv_codec::wire::Writer;

use std::time::Duration;

use bytes::Bytes;
use libretrv_codec::{RawField, RawValue};
use libretrv_entity::{Body, Obj, UpdateView, Val, wires};
use libretrv_store::WorldKind;

use super::entities::transform;
use crate::reading::{
    ActionUpdate, PlayerLine, ShownObject, WorldAssignment, parse_action_update,
    parse_block_change, parse_health_update, parse_mob_position, parse_object_activation,
    parse_object_despawn, parse_object_spawn, parse_override_lists, parse_player_full_data,
    parse_player_line, parse_player_removed, parse_system_line, parse_transform_update,
    parse_transform_yaw, parse_world_assignment, read_zlib_unfinished,
};
use crate::world::net_event::{self, Param};

/// The data's walking slow.
fn walk_slow() -> f32 {
    libretrv_world::data::Data::builtin().tuning().ai.walk_slow
}

// The byte constants the builders wrote before they built their bodies
// with libretrv-entity, kept as fixtures: OBSERVED forms of the official server already in the
// repository (s1-gameplay-messages sections 3.2 and 12.3, s7-net-events section 8,
// s8-mob-motion section 3.3), not goldens.

/// 0x2E: field 0 (the position) and field 1 (the velocity), each a fixed array of three f32,
/// field 6 (the rotation) of four; the END of a body.
const TRANSFORM_POSITION: [u8; 2] = [0x0c, 0x34];
const TRANSFORM_VELOCITY: [u8; 2] = [0x1c, 0x34];
const TRANSFORM_ROTATION: [u8; 2] = [0x6c, 0x44];
const OBJECT_END: u8 = 0x1e;
/// 0xA2 fields 1 and 2: zigzag scalars.
const CONVEYANCE_SLOT_FIELD: u8 = 0x10;
const CONVEYANCE_KIND_FIELD: u8 = 0x20;
/// 0x84 field 2, a vector of 53 type-0 elements, and the index token of element 0; the
/// vector's end.
const HIDE_MASK_VECTOR: [u8; 5] = [0xbe, 0x02, 0xd0, 0x06, 0x04];
const VECTOR_END: u8 = 0x08;
/// 0x58 section 0 field 0, raw: a mob that moves, one that stands.
const MOB_MOVING: u8 = 4;
const MOB_STANDING: u8 = 16;
/// 0x0E field 1: modifier 0 added, the `npcmovement` slow (×0.3 on stat 8), and removed.
const SLOW_ON: [u8; 41] = [
    0xce, 0x01, 0xae, 0x01, 0x02, 0x00, 0x10, 0x10, 0x08, 0x24, 0x9a, 0x99, 0x99, 0x3e, 0x38, 0x0b,
    b'n', b'p', b'c', b'm', b'o', b'v', b'e', b'm', b'e', b'n', b't', 0x46, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0x50, 0x66, 0x1e, 0x08, 0x1e,
];
const SLOW_OFF: [u8; 6] = [0xce, 0x01, 0x2e, 0x06, 0x08, 0x1e];
/// 0x76: the state key (zigzag) in section 0, and the patch of the states' entries in section
/// 1.
const AI_IDLE: [u8; 4] = [0x00, 0x02, 0x1e, 0x1e];
const AI_CHASE: [u8; 13] = [
    0x00, 0x04, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x08, 0x1e,
];
const AI_RETURN: [u8; 18] = [
    0x00, 0x0c, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x64, 0xae, 0x01, 0x1e, 0x1e,
    0x08, 0x1e,
];
const AI_DEAD: [u8; 13] = [
    0x00, 0x08, 0x1e, 0x4e, 0xae, 0x04, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x08, 0x1e,
];

fn round_trip(message: &RawMessage) -> RawMessage {
    RawMessage::parse_hinted(message.encode().unwrap(), &wire::HINTS).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Field 1 of a `WORLD_ENTITY_UPDATE`: its component run.
fn run_of(update: &RawMessage) -> Vec<u8> {
    update.field(1).unwrap().value.as_bytes().unwrap().to_vec()
}

/// `[uleb type][uleb body length][body]`, as the builders framed a component before they used
/// libretrv-entity.
fn framed_as_before(kind: u64, body: &[u8]) -> Vec<u8> {
    let mut out = Writer::with_capacity(body.len() + 4);
    out.varint(kind).length_delimited(body);
    out.into_vec()
}

/// A body of `prefix`, the zigzag `value` and `suffix`, as the builders wrote their scalar
/// fields before they used libretrv-entity.
fn zigzag_between(prefix: &[u8], value: i64, suffix: &[u8]) -> Vec<u8> {
    let mut body = Writer::with_capacity(prefix.len() + suffix.len() + 10);
    body.bytes(prefix).zigzag(value).bytes(suffix);
    body.into_vec()
}

/// The transform as `transform_component` wrote it before libretrv-entity: the old tokens with the
/// values' little-endian bytes between them.
fn transform_as_before(
    position: [f32; 3],
    velocity: Option<[f32; 3]>,
    yaw: Option<f32>,
) -> Vec<u8> {
    let le = |values: &[f32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let mut body = [&TRANSFORM_POSITION[..], &le(&position)].concat();
    if let Some(velocity) = velocity {
        body.extend(TRANSFORM_VELOCITY);
        body.extend(le(&velocity));
    }
    if let Some(yaw) = yaw {
        body.extend(TRANSFORM_ROTATION);
        body.extend(le(&yaw_quaternion(yaw)));
    }
    body.push(OBJECT_END);
    framed_as_before(0x2e, &body)
}

#[test]
fn builders_reproduce_the_observed_bytes() {
    // The builders' outputs at commit 1ba4ff7, for inputs
    // whose bytes do not hang on the platform's sine: every component builder and the
    // messages around them.
    let (p, v) = ([63.5f32, 85.0, 64.5], [0.5f32, -9.8, 0.0]);
    let odd = [-0.0f32, f32::from_bits(1), f32::MAX];
    let wild = [f32::INFINITY, f32::NEG_INFINITY, f32::NAN];
    let message = |message: RawMessage| message.encode().unwrap();
    let pinned: Vec<(Vec<u8>, &str)> = vec![
        (
            transform_component([0.0; 3], None, None),
            "2e 0f 0c 34 00 00 00 00 00 00 00 00 00 00 00 00 1e",
        ),
        (
            transform_component(p, None, None),
            "2e 0f 0c 34 00 00 7e 42 00 00 aa 42 00 00 81 42 1e",
        ),
        (
            transform_component([1.0, 2.0, 3.0], Some(v), None),
            "2e 1d 0c 34 00 00 80 3f 00 00 00 40 00 00 40 40 1c 34 00 00 00 3f cd cc 1c c1 00 \
             00 00 00 1e",
        ),
        (
            transform_component(p, None, Some(0.0)),
            "2e 21 0c 34 00 00 7e 42 00 00 aa 42 00 00 81 42 6c 44 00 00 00 00 00 00 00 00 00 \
             00 00 00 00 00 80 3f 1e",
        ),
        (
            transform_component([66.5, 87.0, 3.5], Some([0.5, 0.0, -1.25]), Some(0.0)),
            "2e 2f 0c 34 00 00 85 42 00 00 ae 42 00 00 60 40 1c 34 00 00 00 3f 00 00 00 00 00 \
             00 a0 bf 6c 44 00 00 00 00 00 00 00 00 00 00 00 00 00 00 80 3f 1e",
        ),
        (
            transform_component(odd, Some(wild), None),
            "2e 1d 0c 34 00 00 00 80 01 00 00 00 ff ff 7f 7f 1c 34 00 00 80 7f 00 00 80 ff 00 \
             00 c0 7f 1e",
        ),
        (
            mob_transform_component(p, v, 0.0),
            "2e 2f 0c 34 00 00 7e 42 00 00 aa 42 00 00 81 42 1c 34 00 00 00 3f cd cc 1c c1 00 \
             00 00 00 6c 44 00 00 00 00 00 00 00 00 00 00 00 00 00 00 80 3f 1e",
        ),
        (conveyance_component(0, None), "a2 01 03 20 00 1e"),
        (conveyance_component(0, Some(12)), "a2 01 05 10 18 20 00 1e"),
        (conveyance_component(1, Some(22)), "a2 01 05 10 2c 20 02 1e"),
        (conveyance_component(2, Some(13)), "a2 01 05 10 1a 20 04 1e"),
        (conveyance_component(-1, None), "a2 01 03 20 01 1e"),
        (
            conveyance_component(300, Some(-70)),
            "a2 01 07 10 8b 01 20 d8 04 1e",
        ),
        (
            message(conveyance_update(70_000, 2, Some(13), 9)),
            "1e 00 00 00 38 46 81 0c 03 f0 a2 04 0e 13 a2 01 05 10 1a 20 04 1e 84 01 08 be 02 \
             d0 06 04 12 08 1e 0f",
        ),
        (hide_mask_component(0), "84 01 08 be 02 d0 06 04 00 08 1e"),
        (hide_mask_component(9), "84 01 08 be 02 d0 06 04 12 08 1e"),
        (
            hide_mask_component(64),
            "84 01 09 be 02 d0 06 04 80 01 08 1e",
        ),
        (
            hide_mask_component(1000),
            "84 01 09 be 02 d0 06 04 d0 0f 08 1e",
        ),
        (hide_mask_component(-1), "84 01 08 be 02 d0 06 04 01 08 1e"),
        (
            message(hide_mask_update(5, 9)),
            "14 00 00 00 38 46 81 0c 03 05 0e 0b 84 01 08 be 02 d0 06 04 12 08 1e 0f",
        ),
        (
            message(build_mode_update(70_000, 0)),
            "10 00 00 00 38 46 81 0c 03 f0 a2 04 0e 05 5e 03 10 00 1e 0f",
        ),
        (
            message(build_mode_update(70_000, 3)),
            "10 00 00 00 38 46 81 0c 03 f0 a2 04 0e 05 5e 03 10 06 1e 0f",
        ),
        (
            message(build_mode_update(70_000, -1)),
            "10 00 00 00 38 46 81 0c 03 f0 a2 04 0e 05 5e 03 10 01 1e 0f",
        ),
        (
            health_component(0.0),
            "02 0b e6 02 00 00 00 00 00 00 00 00 1e",
        ),
        (
            health_component(250.5),
            "02 0b e6 02 00 00 00 00 00 50 6f 40 1e",
        ),
        (
            health_component(-0.0),
            "02 0b e6 02 00 00 00 00 00 00 00 80 1e",
        ),
        (
            health_component(f64::MAX),
            "02 0b e6 02 ff ff ff ff ff ff ef 7f 1e",
        ),
        (
            health_component(f64::from_bits(1)),
            "02 0b e6 02 01 00 00 00 00 00 00 00 1e",
        ),
        (
            message(health_update(70_000, 250.5)),
            "18 00 00 00 38 46 81 0c 03 f0 a2 04 0e 0d 02 0b e6 02 00 00 00 00 00 50 6f 40 1e \
             0f",
        ),
        (mob_motion_component(2), "58 04 00 04 1e 1e"),
        (mob_motion_component(8), "58 04 00 10 1e 1e"),
        (
            message(mob_state(70_000, MobState::Idle)),
            "11 00 00 00 38 46 81 0c 03 f0 a2 04 0e 06 76 04 00 02 1e 1e 0f",
        ),
        (
            message(mob_state(70_000, MobState::Chase { target: 4242 })),
            "32 00 00 00 38 46 81 0c 03 f0 a2 04 0e 27 56 0e 86 01 92 10 00 00 00 00 00 00 a0 \
             02 02 1e 0e 06 ce 01 2e 06 08 1e 76 0d 00 04 1e 4e ae 04 24 ae 01 1e 1e 08 1e 0f",
        ),
        (
            message(mob_state(70_000, MobState::Dead)),
            "27 00 00 00 38 46 81 0c 03 f0 a2 04 0e 1c 56 0b 86 01 00 00 00 00 00 00 00 00 1e \
             76 0d 00 08 1e 4e ae 04 24 ae 01 1e 1e 08 1e 0f",
        ),
    ];
    for (built, old) in &pinned {
        assert_eq!(hex(built), *old);
    }

    // For any input, the old forms: the old constants with the values' bytes between them, the
    // facing's quaternion as `yaw_quaternion` gives it.
    let positions = [
        [0.0f32; 3],
        p,
        [-2.5, 85.0, 20.5],
        odd,
        [1e-42, -1e30, 7.25],
    ];
    let velocities = [None, Some(v), Some([0.0; 3]), Some(wild)];
    let yaws = [
        None,
        Some(0.0f32),
        Some(-0.0),
        Some(-2.0),
        Some(1.25),
        Some(std::f32::consts::PI),
        Some(3.0 * std::f32::consts::FRAC_PI_2),
        Some(-100.0),
    ];
    for position in positions {
        for velocity in velocities {
            for yaw in yaws {
                let old = transform_as_before(position, velocity, yaw);
                assert_eq!(
                    transform_component(position, velocity, yaw),
                    old,
                    "{position:?} {velocity:?} {yaw:?}"
                );
                let update = transform_update(70_000, position, velocity, yaw);
                assert_eq!(run_of(&update), old);
                let (Some(velocity), Some(yaw)) = (velocity, yaw) else {
                    continue;
                };
                assert_eq!(mob_transform_component(position, velocity, yaw), old);
                assert_eq!(run_of(&mob_position(70_000, position, velocity, yaw)), old);
            }
        }
    }
    let ints = [
        0i64,
        1,
        -1,
        7,
        17,
        300,
        -70,
        i64::from(i32::MAX),
        i64::MIN,
        i64::MAX,
    ];
    for value in ints {
        let mask = zigzag_between(&HIDE_MASK_VECTOR, value, &[VECTOR_END, OBJECT_END]);
        assert_eq!(hide_mask_component(value), framed_as_before(0x84, &mask));
        let mode = zigzag_between(&[0x10], value, &[OBJECT_END]);
        assert_eq!(
            run_of(&build_mode_update(70_000, value)),
            framed_as_before(0x5e, &mode)
        );
        for slot in [None, Some(12), Some(-1), Some(i64::MIN)] {
            let kind = zigzag_between(&[CONVEYANCE_KIND_FIELD], value, &[OBJECT_END]);
            let body = match slot {
                Some(slot) => [zigzag_between(&[CONVEYANCE_SLOT_FIELD], slot, &[]), kind].concat(),
                None => kind,
            };
            assert_eq!(
                conveyance_component(value, slot),
                framed_as_before(0xa2, &body)
            );
        }
    }
    for health in [
        1100.0f64,
        -1.0,
        f64::INFINITY,
        f64::NAN,
        f64::MIN_POSITIVE,
        1e300,
    ] {
        let body = [&[0xe6, 0x02][..], &health.to_le_bytes(), &[OBJECT_END]].concat();
        assert_eq!(health_component(health), framed_as_before(0x02, &body));
    }
    for (moving, raw) in [(true, MOB_MOVING), (false, MOB_STANDING)] {
        let motion = framed_as_before(0x58, &[0x00, raw, OBJECT_END, OBJECT_END]);
        assert_eq!(mob_motion_component(if moving { 2 } else { 8 }), motion);
        let velocity = if moving { v } else { [0.0; 3] };
        assert_eq!(
            run_of(&mob_motion(70_000, p, 1.25, 1.25, velocity)[2]),
            motion
        );
    }
    // The AI states from the old constants, each target's eight bytes as they are.
    let target = |id: u64, flag: Option<u8>| {
        let mut body = vec![0x86, 0x01];
        body.extend(id.to_le_bytes());
        if let Some(flag) = flag {
            body.extend([0xa0, 0x02, flag]);
        }
        body.push(OBJECT_END);
        framed_as_before(0x56, &body)
    };
    let mut states = vec![
        (MobState::Idle, framed_as_before(0x76, &AI_IDLE)),
        (
            MobState::GiveUp { slow: walk_slow() },
            [
                target(0, Some(0)),
                framed_as_before(0x0e, &SLOW_ON),
                framed_as_before(0x76, &AI_RETURN),
            ]
            .concat(),
        ),
        (
            MobState::Dead,
            [target(0, None), framed_as_before(0x76, &AI_DEAD)].concat(),
        ),
    ];
    for id in [0, 4242, 70_001, 1 << 40, u64::MAX] {
        let chase = [
            target(id, Some(2)),
            framed_as_before(0x0e, &SLOW_OFF),
            framed_as_before(0x76, &AI_CHASE),
        ];
        states.push((MobState::Chase { target: id }, chase.concat()));
    }
    for (state, components) in states {
        let update = mob_state(70_000, state);
        assert_eq!(update.type_id, wire::WorldEntityUpdate::TYPE_ID);
        assert_eq!(run_of(&update), components, "{state:?}");
    }
    // Every new form reads back through libretrv-entity's reader as the parsers read it.
    let update = |components: &[Vec<u8>]| round_trip(&entity_update(70_000, components));
    assert_eq!(
        parse_action_update(&round_trip(&conveyance_update(70_000, 2, Some(13), 9))),
        Some(ActionUpdate {
            entity: 70_000,
            conveyance: Some((2, Some(13))),
            hide_mask: Some(9),
        })
    );
    assert_eq!(
        parse_health_update(&update(&[health_component(250.5)])),
        Some((70_000, 250.5))
    );
    assert_eq!(
        parse_mob_position(&round_trip(&mob_position(70_000, p, v, 1.25))),
        Some((70_000, p, v))
    );
    for state in [
        MobState::Idle,
        MobState::Chase { target: 4242 },
        MobState::GiveUp { slow: walk_slow() },
        MobState::Dead,
    ] {
        let message = round_trip(&mob_state(70_000, state));
        let run = message.field(1).unwrap().value.as_bytes().unwrap();
        let view = UpdateView::parse(run).unwrap();
        let behaviour = view.component(wires::BEHAVIOUR).unwrap();
        assert!(behaviour.get(0, 0).is_some(), "{state:?}");
    }
}

#[test]
fn the_component_ids_keep_their_values() {
    // The wire ids this module once named, now libretrv-entity's.
    assert_eq!(
        [
            QUICK_SLOT_COMPONENT,
            TRANSFORM_COMPONENT,
            CLASS_COMPONENT,
            CONVEYANCE_COMPONENT,
            EQUIPMENT_COMPONENT,
            MOB_MOTION_COMPONENT,
            HEALTH_COMPONENT,
            ABILITY_BAR_COMPONENT,
        ],
        [0x5E, 0x2E, 0x14, 0xA2, 0x84, 0x58, 0x02, 0x194]
    );
    // The ones it kept to itself, `MOB_TARGET_COMPONENT`, `STATS_COMPONENT` and
    // `AI_COMPONENT`, by their names in libretrv-entity.
    assert_eq!(
        [wires::AI, wires::STATS, wires::BEHAVIOUR],
        [0x56, 0x0E, 0x76]
    );
}

#[test]
fn the_client_constant_is_never_decoded() {
    // A negative constant (zigzag) or one that is no integer: the schema's u64 refuses both,
    // trvd reads the logins without them.
    for constant in [
        RawField::int(0, -0x7E57_C0DE),
        RawField::bytes(0, vec![1, 2]),
    ] {
        let login = RawMessage {
            type_id: wire::AuthLogin::TYPE_ID,
            fields: vec![
                RawField::text(0, "<ticket/>"),
                RawField::text(1, "signature"),
                RawField::uint(2, 900_000_000_000_001),
                RawField {
                    num: 3,
                    ..constant.clone()
                },
                RawField::uint(4, 1),
            ],
        };
        assert!(wire::AuthLogin::from_raw(&login).is_err());
        let read = wire::AuthLogin::from_raw(&without_client_constant(login)).unwrap();
        assert_eq!(
            (read.account_id, read.client_constant),
            (900_000_000_000_001, None)
        );
        let world = RawMessage {
            type_id: wire::WorldLogin::TYPE_ID,
            fields: vec![
                RawField::uint(0, 900_000_000_000_001),
                RawField::int(1, 5),
                RawField::uint(2, 1),
                RawField { num: 4, ..constant },
                RawField::int(5, -9),
                RawField::text(6, "signature"),
                RawField::text(7, "<ticket/>"),
            ],
        };
        assert!(wire::WorldLogin::from_raw(&world).is_err());
        let read = wire::WorldLogin::from_raw(&without_client_constant(world)).unwrap();
        assert_eq!((read.session_nonce, read.client_constant), (-9, None));
    }
    let other = RawMessage {
        type_id: wire::WorldPostLoginAck::TYPE_ID,
        fields: vec![RawField::uint(3, 1), RawField::uint(4, 1)],
    };
    assert_eq!(without_client_constant(other.clone()).fields, other.fields);
}

/// The nonce is read as i64: a client that writes it as an unsigned 32-bit varint still logs in.
#[test]
fn a_nonce_above_i32_max_decodes() {
    let nonce = u64::from(u32::MAX);
    let world = RawMessage {
        type_id: wire::WorldLogin::TYPE_ID,
        fields: vec![
            RawField::uint(0, 900_000_000_000_001),
            RawField::int(1, 5),
            RawField::uint(2, 1),
            RawField::uint(5, nonce),
            RawField::text(6, "signature"),
            RawField::text(7, "<ticket/>"),
        ],
    };
    let read = wire::WorldLogin::from_raw(&world).unwrap();
    assert_eq!(read.session_nonce, i64::from(u32::MAX));
    let ack = RawMessage {
        type_id: wire::WorldPostLoginAck::TYPE_ID,
        fields: vec![
            RawField::uint(0, 900_000_000_000_001),
            RawField::uint(1, nonce),
            RawField::int(2, 7),
        ],
    };
    let read = wire::WorldPostLoginAck::from_raw(&ack).unwrap();
    assert_eq!(read.session_nonce, i64::from(u32::MAX));
}

#[test]
fn version_check_ignores_case_and_whitespace() {
    assert!(version_matches("STABLE-103-455", "STABLE-103-455"));
    assert!(version_matches(" stable-103-455\n", "STABLE-103-455"));
    assert!(!version_matches("STABLE-103-453", "STABLE-103-455"));
    assert!(!version_matches("", "STABLE-103-455"));
}

#[test]
fn the_handshake_acks_are_the_official_bytes() {
    // s2b-s7a sections 2.1 and 5.
    assert_eq!(
        hex(&auth_handshake_accepted().encode().unwrap()),
        "06 00 00 00 93 58 91 0b 01 0f"
    );
    assert_eq!(
        hex(&world_handshake_accepted().encode().unwrap()),
        "06 00 00 00 4f af 66 0c 01 0f"
    );
    assert!(round_trip(&auth_handshake_rejected()).field(0).is_none());
    assert!(round_trip(&world_handshake_rejected()).field(0).is_none());
}

#[test]
fn the_world_entry_constants_are_the_official_bytes() {
    // s2b-s7a section 5.
    let pre = pre_challenge_bytes();
    assert_eq!(
        hex(&pre),
        "1b 00 00 00 93 72 6a 09 06 14 3e 50 00 04 00 14 02 24 0a 34 12 44 14 08 be 01 00 00 \
         08 1e 0f"
    );
    assert_eq!(pre.len(), 31, "31 B in S1");
    assert_eq!(
        hex(&post_login_ack_ack().encode().unwrap()),
        "06 00 00 00 c3 c0 4a 05 01 0f"
    );
}

fn pre_challenge_bytes() -> Vec<u8> {
    world_pre_challenge().encode().unwrap()
}

#[test]
fn resp2_carries_two_fields_and_leads_with_a_ten_byte_one() {
    let token = RESP2_TOKEN_MIN + 12_345;
    let bytes = auth_resp2(token, 99).encode().unwrap();
    assert_eq!(bytes[8], 0x0b, "field 1, wire 3");
    // P1 copies the 10 bytes after the header: field 1 whole.
    let echoed = &bytes[8..18];
    let fields = libretrv_codec::parse_fields(&Bytes::from([echoed, &[0x0f]].concat())).unwrap();
    assert_eq!(fields, vec![RawField::new(1, RawValue::Varint(token))]);
    let typed = wire::AuthResp2::from_raw(&round_trip(&auth_resp2(token, 99))).unwrap();
    assert_eq!(
        (typed.followup_token, typed.unknown_2),
        (Some(token), Some(99))
    );
}

fn info(host: &str, kind: WorldKind) -> WorldInfo {
    WorldInfo {
        host: host.to_owned(),
        port: 37001,
        world_id: wire_world_id(1),
        kind,
        level: None,
    }
}

#[test]
fn world_info_has_the_official_fields() {
    let hub = round_trip(&net_nm(7, world_info(&info("10.0.1.12", WorldKind::Hub))));
    let nm = wire::NetNm::from_raw(&hub).unwrap();
    assert_eq!(nm.unknown_0, Some(7));
    assert_eq!(nm.inner_type, wire::NmWorldInfo::TYPE_ID);
    // Field numbers and wires in order: 1 (w6), 2 (zigzag), 3 (w6), 4 (w3), 6 (zigzag), 7 (w3).
    let fields = nm.body.parse_hinted(nm.inner_type, &wire::HINTS).unwrap();
    let layout: Vec<(u32, u8)> = fields.iter().map(|field| (field.num, field.wire)).collect();
    assert_eq!(layout, [(1, 6), (2, 2), (3, 6), (4, 3), (6, 2), (7, 3)]);
    assert_eq!(
        parse_world_assignment(&hub),
        Some(WorldAssignment {
            address: "10.0.1.12".to_owned(),
            port: 37001,
            world_id: -80_001,
            kind: Some(10),
        })
    );
    // The adventure world has no field 6; a host name and an IPv6 literal both read back.
    let adventure = net_nm(
        7,
        world_info(&info("game.example.invalid", WorldKind::Adventure)),
    );
    let nm = wire::NetNm::from_raw(&adventure).unwrap();
    let fields = nm.body.parse_hinted(nm.inner_type, &wire::HINTS).unwrap();
    assert!(fields.iter().all(|field| field.num != 6));
    let parsed = parse_world_assignment(&adventure).unwrap();
    assert_eq!(
        (parsed.address.as_str(), parsed.kind),
        ("game.example.invalid", Some(12))
    );
    let v6 = round_trip(&net_nm(7, world_info(&info("fd00::5", WorldKind::Hub))));
    assert!(String::from_utf8_lossy(&v6.encode().unwrap()).contains("[fd00::5]:37001"));
    let parsed = parse_world_assignment(&v6).unwrap();
    assert_eq!((parsed.address.as_str(), parsed.port), ("fd00::5", 37001));
    assert!(parse_world_assignment(&keepalive()).is_none());
}

#[test]
fn the_world_info_body_matches_the_official_layout() {
    // The S1 hub body is `0e 2b <43-byte host:port> 12 b3 f9 09 1e 01 2a 23 0a 32 01 3b 20 0f`
    // for world -81498 (s2b-s7a section 3.1); the same with a fake host here.
    let body = world_info(&WorldInfo {
        host: "game.example.invalid".to_owned(),
        port: 37000,
        world_id: -81_498,
        kind: WorldKind::Hub,
        level: None,
    })
    .to_raw();
    let encoded = body.encode().unwrap();
    let tail = &encoded[encoded.len() - 14..];
    assert_eq!(hex(tail), "12 b3 f9 09 1e 01 2a 23 0a 32 01 3b 20 0f");
}

#[test]
fn the_login_notices_follow_the_official_order() {
    let world = info("10.0.1.12", WorldKind::Hub);
    let frames = login_notices(&LoginNotices {
        connection: 3,
        glyph: 12_345_678,
        name: "Tester",
        named: false,
        created_ms: Some(1_796_700_000_000),
        world: &world,
        clubs: &[],
        muted: [false; 2],
    });
    let inner: Vec<Vec<u32>> = frames
        .iter()
        .map(|frame| {
            frame
                .iter()
                .map(|message| wire::NetNm::from_raw(message).unwrap().inner_type)
                .collect()
        })
        .collect();
    assert_eq!(
        inner,
        [
            vec![
                wire::NmRequestName::TYPE_ID,
                wire::NmLoginQueue::TYPE_ID,
                wire::NmRecvLogin::TYPE_ID
            ],
            vec![wire::NmUsername::TYPE_ID, wire::NmAck::TYPE_ID],
            vec![wire::NmAccountId::TYPE_ID],
            vec![
                wire::ChannelJoin::TYPE_ID,
                wire::ChannelJoin::TYPE_ID,
                wire::NmWorldInfo::TYPE_ID
            ],
        ]
    );
    // The constants are the official bytes: NM_REQUEST_NAME {0: 3}, NM_LOGIN_QUEUE
    // {0: 1 (wire 1), 2: -1 (zigzag)}.
    let body = |message: &RawMessage| wire::NetNm::from_raw(message).unwrap().body.0;
    assert_eq!(hex(&body(&frames[0][0])), "03 03 0f");
    assert_eq!(hex(&body(&frames[0][1])), "01 12 01 0f");
    // NM_USERNAME f1: when the account was made, Unix ms, which picks its global chat channel.
    let nm = wire::NetNm::from_raw(&frames[1][0]).unwrap();
    let wire::NetNmInner::NmUsername(user) = nm.inner().unwrap() else {
        panic!("not NM_USERNAME");
    };
    assert_eq!(user.unknown_1, Some(1_796_700_000_000));
    let channels: Vec<(String, Option<String>)> = frames[3][..2]
        .iter()
        .map(|message| {
            let nm = wire::NetNm::from_raw(message).unwrap();
            let wire::NetNmInner::ChannelJoin(join) = nm.inner().unwrap() else {
                panic!("not a channel join");
            };
            (join.channel_name, join.channel_class)
        })
        .collect();
    assert_eq!(
        channels,
        [
            (
                "$Channel_World#-80001".to_owned(),
                Some("$Channel_World".to_owned())
            ),
            (
                "$Channel_Say#-80001".to_owned(),
                Some("$Channel_Say".to_owned())
            ),
        ]
    );
    let assignment = parse_world_assignment(&frames[3][2]).unwrap();
    assert_eq!(assignment.world_id, wire_world_id(1));
    // Every message carries the connection number in field 0.
    for message in frames.iter().flatten() {
        assert_eq!(wire::NetNm::from_raw(message).unwrap().unknown_0, Some(3));
    }
}

#[test]
fn world_ids_are_negative_on_the_wire() {
    assert_eq!(wire_world_id(1), -80_001);
    assert_eq!(wire_world_id(0), -80_000);
    assert!(wire_world_id(i64::MAX) < 0);
    assert_eq!(world_kind_number(WorldKind::Hub), Some(10));
    assert_eq!(world_kind_number(WorldKind::Adventure), Some(12));
    assert_eq!(world_kind_number(WorldKind::Cornerstone), None);
}

#[test]
fn every_entered_kind_has_a_wire_number() {
    // A world players enter must name its type in NM_WORLD_INFO f4, but a tutorial world, whose
    // kind 0 is the field left out (OBSERVED).
    for &kind in WorldKind::ALL {
        let entered = ![WorldKind::Cornerstone, WorldKind::Tutorial].contains(&kind);
        assert_eq!(world_kind_number(kind).is_some(), entered, "{kind}");
    }
    assert_eq!(world_kind_number(WorldKind::Club), Some(11));
    assert_eq!(world_kind_number(WorldKind::VaultClub), Some(15));
}

#[test]
fn the_auth_ping_answer_adds_ten_milliseconds() {
    let answer = round_trip(&auth_ping_answer(110_000.25));
    let ping = wire::AuthPing::from_raw(&answer).unwrap();
    assert!((ping.clock.to_f64() - 110_000.26).abs() < 1e-6);
    assert_eq!(answer.encoded_len(), 18, "18 B, as every official ping");
    assert_eq!(logout_reason(Some(1)), "game exit");
    assert_eq!(logout_reason(Some(2)), "log off");
    assert_eq!(logout_reason(None), "unknown reason");
}

#[test]
fn map_data_pings_are_empty_first_then_carry_an_f32_round_trip() {
    let first = mapdata_ping(None).encode().unwrap();
    assert_eq!(hex(&first), "05 00 00 00 71 66 5e 0d 0f", "9 B in S1");
    let later = round_trip(&mapdata_ping(Some(Duration::from_millis(110))));
    assert_eq!(later.encoded_len(), 18);
    let seconds = wire::MapdataPing::from_raw(&later)
        .unwrap()
        .seconds
        .unwrap()
        .to_f64();
    assert_eq!(seconds, f64::from(0.11f32), "exactly an f32, as in S1");
}

#[test]
fn transform_updates_have_the_official_sizes() {
    // s1-gameplay-messages section 3.2: position-only updates are 32 B (a three-byte id).
    let update = transform_update(70_000, [63.5, 85.0, 64.5], None, None);
    assert_eq!(update.encoded_len(), 32);
    assert_eq!(
        parse_transform_update(&round_trip(&update)),
        Some((70_000, [63.5, 85.0, 64.5], None))
    );
    let moving = transform_update(5, [1.0, 2.0, 3.0], Some([0.5, -9.8, 0.0]), None);
    assert_eq!(
        parse_transform_update(&round_trip(&moving)),
        Some((5, [1.0, 2.0, 3.0], Some([0.5, -9.8, 0.0])))
    );
    assert_eq!(
        hex(&transform_component([0.0; 3], None, None)),
        "2e 0f 0c 34 00 00 00 00 00 00 00 00 00 00 00 00 1e"
    );
    let other = entity_update(5, &[vec![0x2f, 0x01, 0x1e]]);
    assert!(parse_transform_update(&other).is_none());
}

#[test]
fn a_players_facing_rides_in_its_transform() {
    // A turn adds field 6 after the velocity, as in the mobs' 49-byte form: 18 bytes more.
    let turned = transform_update(70_000, [63.5, 85.0, 64.5], None, Some(1.25));
    assert_eq!(turned.encoded_len(), 32 + 18);
    let moving = round_trip(&transform_update(
        5,
        [1.0, 2.0, 3.0],
        Some([0.5, -9.8, 0.0]),
        Some(-2.0),
    ));
    assert_eq!(
        parse_transform_update(&moving),
        Some((5, [1.0, 2.0, 3.0], Some([0.5, -9.8, 0.0])))
    );
    let component = moving.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(
        component,
        mob_transform_component([1.0, 2.0, 3.0], [0.5, -9.8, 0.0], -2.0).as_slice(),
        "the same bytes as a mob's transform"
    );
    let yaw = parse_transform_yaw(component).unwrap();
    assert!((yaw + 2.0).abs() < 1e-5, "{yaw}");
    assert_eq!(
        parse_transform_yaw(&transform_component([0.0; 3], None, None)),
        None
    );
}

#[test]
fn map_data_builders_give_the_schema_examples() {
    // The fake examples of protocol/schemas/exe-103-457/messages/mapdata.yaml, built.
    let cell = CellOverride {
        cell: 1878,
        kind: 1,
        data: 1,
        light: 0,
    };
    let change = block_change([16, 80, 112], &[cell]);
    assert_eq!(
        hex(&change.encode().unwrap()),
        "25 00 00 00 fa 50 1c 0f 03 10 0b 50 13 70 d7 01 df ba 94 2a 1f 01 03 d6 0e 5f 01 01 9f 01 \
         01 01 df 01 01 00 9f 02 00 0f 0f"
    );
    assert_eq!(
        parse_block_change(&round_trip(&change)),
        Some(([16, 80, 112], vec![cell]))
    );
    assert_eq!(
        hex(&column_manifest(&[(16, 0), (0, 16)]).encode().unwrap()),
        "17 00 00 00 f2 c5 88 06 1f 02 17 d8 eb be 3f 03 10 0f 17 d8 eb be 3f 13 10 0f 0f"
    );
    let empty_zlib = Bytes::from_static(&[0x78, 0x01, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
    assert_eq!(
        hex(&map_column(16, -32, empty_zlib.clone(), None, false)
            .encode()
            .unwrap()),
        "13 00 00 00 98 d0 44 07 03 10 0a 3f 16 08 78 01 03 00 00 00 00 01 0f"
    );
    let entry = map_column(16, -32, empty_zlib, Some(vec![override_lists(&[])]), true);
    assert_eq!(
        hex(&entry.encode().unwrap()),
        "21 00 00 00 98 d0 44 07 03 10 0a 3f 16 08 78 01 03 00 00 00 00 01 df 01 01 17 df ba 94 2a \
         9f 02 00 0f 21 29 0f"
    );
    assert_eq!(
        hex(&column_owner(160, -32, None).encode().unwrap()),
        "0a 00 00 00 4a 2a 29 00 03 a0 01 0a 3f 0f"
    );
    let owned = wire::MapdataColumnNotice::from_raw(&column_owner(160, -32, Some(7))).unwrap();
    assert_eq!(owned.unknown_2, Some(7));
    assert_eq!(
        column_owner(160, -32, Some(0)),
        column_owner(160, -32, None)
    );
    assert_eq!(
        hex(&block_damage([12, 85, -3], 40, Some((100, 4242)))
            .encode()
            .unwrap()),
        "13 00 00 00 4c 4d fc 04 03 0c 0b 55 12 05 1b 28 23 64 29 3b 92 21 0f"
    );
    // A regrowth carries neither the maximum nor the actor.
    let regrowth =
        wire::MapdataBlockDamage::from_raw(&block_damage([12, 85, -3], -40, None)).unwrap();
    assert_eq!(
        (
            regrowth.amount,
            regrowth.max_health,
            regrowth.actor_entity_id
        ),
        (Some(-40), None, None)
    );
}

#[test]
fn an_encoded_column_is_world_map_data_without_cell_overrides() {
    let blob: std::sync::Arc<[u8]> = vec![0x78, 0x01, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01].into();
    let column = |owner, apply_owner| libretrv_world::EncodedColumn {
        x: 16,
        z: -32,
        column: std::sync::Arc::clone(&blob),
        owner,
        apply_owner,
    };
    let bytes = Bytes::copy_from_slice(&blob);
    // Owned by 1 without field 5, as the captured entry's columns: byte for byte the same.
    let owned = encoded_column(&column(Some(1), false));
    assert_eq!(owned, map_column(16, -32, bytes.clone(), None, true));
    assert_eq!(
        owned.encode().unwrap(),
        map_column(16, -32, bytes.clone(), None, true)
            .encode()
            .unwrap()
    );
    // Without an owner or field 5, as a streamed column.
    assert_eq!(
        encoded_column(&column(None, false)),
        map_column(16, -32, bytes, None, false)
    );
    let numbers = |message: &RawMessage| -> Vec<u32> {
        message.fields.iter().map(|field| field.num).collect()
    };
    // An owner wider than 32 bits goes before field 5, by the value rule; never field 3.
    let wide = encoded_column(&column(Some(1 << 40), true));
    assert_eq!(numbers(&wide), [0, 1, 2, 4, 5]);
    let owner = wide.field(4).unwrap();
    assert_eq!(
        (owner.value.as_int(), owner.wire),
        (Some(1 << 40), RawValue::Varint(0).wire())
    );
    assert_eq!(wide.field(5).unwrap().value.as_int(), Some(1));
    assert_eq!(round_trip(&wide), wide);
    // Released: field 5 alone, so that the client sets the owner to 0.
    assert_eq!(numbers(&encoded_column(&column(None, true))), [0, 1, 2, 5]);
    // At the origin fields 0 and 1 are left out.
    let at_origin = libretrv_world::EncodedColumn {
        x: 0,
        z: 0,
        ..column(None, false)
    };
    assert_eq!(numbers(&encoded_column(&at_origin)), [2]);
    // Block-entity updates go in field 3, before the owner, as captured.
    let update = wire::MapdataChunkOverrides {
        cells: None,
        kinds: None,
        data_high: None,
        light: None,
        unknown_4: Some(vec![RawValue::Varint(7)]),
        unknown_fields: Vec::new(),
    };
    let owned = encoded_column_with(
        &column(Some(1 << 40), true),
        Some(std::slice::from_ref(&update)),
    );
    assert_eq!(numbers(&owned), [0, 1, 2, 3, 4, 5]);
    assert_eq!(round_trip(&owned), owned);
    let released = encoded_column_with(&column(None, true), Some(std::slice::from_ref(&update)));
    assert_eq!(numbers(&released), [0, 1, 2, 3, 5]);
    let data = wire::WorldMapData::from_raw(&released).unwrap();
    assert_eq!(data.overrides, Some(vec![update]));
    assert_eq!(
        encoded_column_with(&column(None, false), None),
        encoded_column(&column(None, false))
    );
}

#[test]
fn override_lists_carry_whole_words_and_read_back() {
    let cells = [
        // Air lit by the sky, and a solid block in the dark.
        CellOverride {
            cell: 0,
            kind: 0,
            data: 0,
            light: 15,
        },
        CellOverride {
            cell: 4095,
            kind: 24,
            data: 0xf81f_6000,
            light: 0,
        },
    ];
    let lists = override_lists(&cells);
    assert_eq!(lists.cells, Some(vec![0, 4095]));
    assert_eq!(lists.kinds, Some(vec![0, 24]));
    assert_eq!(lists.data_high, Some(vec![0, 0xf81f_6000]));
    assert_eq!(lists.light, Some(vec![15, 0]));
    // The whole data word travels.
    assert_eq!(parse_override_lists(&lists), Some(cells.to_vec()));
    // Lists that do not line up are refused.
    let mut uneven = lists;
    uneven.kinds = Some(vec![0]);
    assert_eq!(parse_override_lists(&uneven), None);
    // No cells: list 4 alone, as most column overrides are.
    let none = override_lists(&[]);
    assert_eq!(
        (none.cells, none.kinds, none.unknown_4),
        (None, None, Some(Vec::new()))
    );
}

#[test]
fn set_mode_is_answered_with_the_quick_slot_mode() {
    for (mode, tail) in [(1, "5e 03 10 02 1e"), (0, "5e 03 10 00 1e")] {
        let update = round_trip(&build_mode_update(70_000, mode));
        assert_eq!(update.type_id, wire::WorldEntityUpdate::TYPE_ID);
        let components = update.field(1).unwrap().value.as_bytes().unwrap();
        assert_eq!(hex(components), tail);
    }
}

/// A player entity of a transform with the facing and, when given, the class progression with
/// the active class alone, framed by libretrv-entity as the builder frames a player's.
fn shown_entity(id: i64, position: [f32; 3], yaw: f32, class: Option<i64>) -> Vec<u8> {
    let mut shown = libretrv_entity::EntityBuilder::new(0x00, id);
    shown.push(&transform(position, None, Some(yaw)));
    if let Some(class) = class {
        let mut progress = Body::new(wires::CLASS).unwrap();
        progress.set(2, Val::Int(class)).unwrap();
        shown.push(&progress);
    }
    shown.assemble()
}

#[test]
fn players_arrive_as_full_data_and_leave_as_removed() {
    let full = round_trip(&player_full_data_of(
        42,
        &shown_entity(42, [63.5, 85.0, 64.5], 0.5, Some(7)),
    ));
    assert_eq!(full.type_id, 0x0E3E_4612);
    let stream = full.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(&stream[..2], [0x78, 0x01], "level-1 zlib header");
    assert_eq!(
        &stream[stream.len() - 4..],
        [0x00, 0x00, 0xff, 0xff],
        "sync flush"
    );
    let shown = parse_player_full_data(&full).unwrap();
    assert_eq!(
        (shown.entity, shown.position, shown.class),
        (42, Some([63.5, 85.0, 64.5]), Some(7))
    );
    assert!((shown.yaw.unwrap() - 0.5).abs() < 1e-5, "{shown:?}");
    // The entity: [00][zigzag 42][length][transform with the facing][class].
    let entity = read_zlib_unfinished(stream).unwrap();
    assert_eq!(&entity[..3], [0x00, 0x54, 0x28]);
    assert_eq!(hex(&entity[entity.len() - 5..]), "14 03 20 0e 1e");
    let yaw = parse_transform_yaw(&entity[3..entity.len() - 5]).unwrap();
    assert!((yaw - 0.5).abs() < 1e-5, "{yaw}");
    let classless = player_full_data_of(42, &shown_entity(42, [0.0; 3], 0.0, None));
    assert_eq!(parse_player_full_data(&classless).unwrap().class, None);
    // 13 B with a three-byte entity id, as in S1.
    let removed = round_trip(&player_removed(70_000));
    assert_eq!(removed.type_id, 0x0AA4_01B5);
    assert_eq!(removed.encoded_len(), 13);
    assert_eq!(parse_player_removed(&removed), Some(70_000));
    assert_eq!(parse_player_removed(&full), None);
    // Large data: deflated (smaller than the data), level 1, sync-flushed, never finished, and
    // it reads back.
    let data: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
    let stream = zlib_unfinished(&data);
    assert!(stream.len() < data.len() / 4, "{} bytes", stream.len());
    assert_eq!(&stream[..2], [0x78, 0x01]);
    assert_eq!(&stream[stream.len() - 4..], [0x00, 0x00, 0xff, 0xff]);
    let inflated =
        libretrv_content::inflate::inflate_zlib(&stream, data.len(), data.len()).unwrap();
    assert!(!inflated.finished, "no final block");
    assert_eq!(inflated.data, data);
    assert_eq!(read_zlib_unfinished(&stream).as_deref(), Some(&data[..]));
    assert_eq!(
        zlib_unfinished(&[]).len(),
        7,
        "header and an empty sync flush"
    );
    assert_eq!(
        read_zlib_unfinished(&zlib_unfinished(&[])),
        Some(Vec::new())
    );
    // Broken streams: a reserved block type, no zlib header, nothing at all.
    assert_eq!(read_zlib_unfinished(&[0x78, 0x01, 0xff, 0xff]), None);
    assert_eq!(read_zlib_unfinished(&[0x00, 0x01, 0x02]), None);
    assert_eq!(read_zlib_unfinished(&[]), None);
}

#[test]
fn system_lines_are_chat_messages_on_the_info_channel() {
    let line = round_trip(&system_line(7, "Spawned 2 dummy beside you."));
    let nm = wire::NetNm::from_raw(&line).unwrap();
    assert_eq!(
        (nm.unknown_0, nm.inner_type),
        (Some(7), wire::ChatMessage::TYPE_ID)
    );
    let wire::NetNmInner::ChatMessage(chat) = nm.inner().unwrap() else {
        panic!("not a chat line");
    };
    assert_eq!(chat.line_kind, Some(-65_536));
    assert_eq!(chat.channel, "#INFO");
    assert_eq!(chat.text.expose(), "Spawned 2 dummy beside you.");
    // Only fields 0, 7 and 9, as the official system lines: no sender, no field 10. The body
    // and envelope byte for byte as in s7-spawn-and-chat section 6.2.
    assert_eq!(
        hex(&nm.body.0),
        format!(
            "02 ff ff 07 3e 1b {} 4e 05 23 49 4e 46 4f 0f",
            hex(b"Spawned 2 dummy beside you.")
        )
    );
    let envelope: Vec<(u32, u8)> = line.fields.iter().map(|f| (f.num, f.wire)).collect();
    assert_eq!(envelope, [(0, 3), (1, 6), (2, 3)]);
    assert_eq!(
        line.field(2).unwrap().value.as_int(),
        Some(0x0838_0FE1),
        "the inner type"
    );
    assert_eq!(
        parse_system_line(&line).as_deref(),
        Some("Spawned 2 dummy beside you.")
    );
    assert_eq!(
        parse_system_line(&global_channel_joined(7, "x", false)),
        None
    );
    assert_eq!(parse_system_line(&keepalive()), None);
    // A world connection's: the same line at top level, as the official dungeon clear's.
    let world = round_trip(&world_line("Spawned 2 dummy beside you."));
    let top = wire::ChatMessage::from_raw(&world).unwrap();
    assert_eq!((world.type_id, top), (wire::ChatMessage::TYPE_ID, chat));
}

#[test]
fn player_lines_have_the_echo_form_on_a_world_channel() {
    let channel = world_channel_name(SAY_CHANNEL, -80_001);
    assert_eq!(channel, "$Channel_Say#-80001");
    let line = round_trip(&player_line(7, "Dummy", "hello there", &channel));
    let nm = wire::NetNm::from_raw(&line).unwrap();
    assert_eq!(
        (nm.unknown_0, nm.inner_type),
        (Some(7), wire::ChatMessage::TYPE_ID)
    );
    // Fields 0, 1, 7, 9 and 10 in this order, as the official player lines (s7-spawn-and-chat
    // section 6.2): `02 ff 03`, the sender, the text, the channel and `51`.
    assert_eq!(
        hex(&nm.body.0),
        format!(
            "02 ff 03 0e 05 {} 3e 0b {} 4e 13 {} 51 0f",
            hex(b"Dummy"),
            hex(b"hello there"),
            hex(channel.as_bytes())
        )
    );
    assert_eq!(
        parse_player_line(&line),
        Some(PlayerLine {
            sender: "Dummy".to_owned(),
            text: "hello there".to_owned(),
            channel,
        })
    );
    assert_eq!(parse_system_line(&line), None);
    assert_eq!(parse_player_line(&system_line(7, "x")), None);
}

#[test]
fn movement_keys_reach_the_others_as_input_and_locomotion_state() {
    // The pairs of the hub capture: no key stands, the four keys and their diagonals.
    for (keys, state) in [
        (0, 8),
        (1, 2),
        (2, 6),
        (4, 4),
        (5, 3),
        (6, 5),
        (8, 0),
        (9, 1),
        (10, 7),
        (16, 8),
        (17, 2),
        (13, 2),
        (14, 6),
    ] {
        assert_eq!(locomotion_state(keys), state, "keys {keys}");
    }
    // `24 03 00 02 1e` and `58 04 00 04 1e 1e`, the official bodies of forward.
    let update = round_trip(&input_update(41, 1));
    let run = update.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(hex(run), "24 03 00 02 1e 58 04 00 04 1e 1e");
    let stand = input_update(41, 0);
    let run = stand.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(hex(run), "24 03 00 00 1e 58 04 00 10 1e 1e");
    assert_eq!(
        crate::reading::parse_input_update(&input_update(41, 9)),
        Some((41, 9, 1))
    );
}

#[test]
fn an_emote_is_start_emote_on_the_locomotion_component() {
    let emote = round_trip(&start_emote(41, 5));
    let event = wire::WorldNetEvent::from_raw(&emote).unwrap();
    assert_eq!(event.event_name, "StartEmote");
    assert_eq!(event.entity_id, 41);
    assert_eq!(event.event_constant, Some(44));
    assert_eq!(
        net_event::parse_params(&event.params.bytes).unwrap(),
        [Param::Int(5)]
    );
    let names: Vec<&str> = EMOTES.iter().map(|(_, name)| *name).collect();
    assert_eq!(names[..3], ["sit", "stand", "wave"]);
    assert!(EMOTES.iter().zip(1..).all(|((number, _), n)| *number == n));
}

#[test]
fn cells_are_the_16_aligned_origins() {
    assert_eq!(cell_origin([63.5, 85.0, 64.5]), [48, 80, 64]);
    assert_eq!(cell_origin([0.0, 15.9, 16.0]), [0, 0, 16]);
    assert_eq!(cell_origin([-0.5, -16.0, -16.5]), [-16, -16, -32]);
    assert_eq!(
        cell_origin([f32::NAN, f32::MAX, f32::MIN]),
        [0, i32::MAX, i32::MIN]
    );
}

#[test]
fn mobs_are_born_in_form_a_activated_and_removed() {
    // A made-up override list: a transform at (66.5, 85, 3.5) and one other component.
    let mut transform = vec![0x2e, 0x0f, 0x0c, 0x34];
    for value in [66.5f32, 85.0, 3.5] {
        transform.extend(value.to_le_bytes());
    }
    transform.push(0x1e);
    let overrides = [transform, vec![0xd4, 0x01, 0x02, 0x00, 0x1e]].concat();
    let spawn = round_trip(&object_spawn(
        70_000,
        "npc/tortoise_giant",
        overrides.clone(),
        [66.5, 85.0, 3.5],
    ));
    assert_eq!(spawn.type_id, 0x0C31_A170);
    assert_eq!(
        parse_object_spawn(&spawn),
        Some(ShownObject {
            entity: 70_000,
            asset_path: Some("npc/tortoise_giant".to_owned()),
            cell: [64, 80, 0],
            position: Some([66.5, 85.0, 3.5]),
            yaw: None,
            overrides: overrides.len(),
        })
    );
    // Fields 0 to 4 as the official form-A spawn writes them: the id as wire 3, the bare
    // override list, the path, the cell with z (0) left out.
    let layout: Vec<(u32, u8)> = spawn.fields.iter().map(|f| (f.num, f.wire)).collect();
    assert_eq!(layout, [(0, 3), (1, 6), (2, 6), (3, 3), (4, 3)]);
    assert_eq!(
        spawn.field(1).unwrap().value.as_bytes().unwrap(),
        &overrides
    );
    let below = object_spawn(70_000, "npc/x", overrides, [-0.5, 85.0, -20.0]);
    let cells: Vec<(u32, u8)> = below.fields[3..].iter().map(|f| (f.num, f.wire)).collect();
    assert_eq!(cells, [(3, 2), (4, 3), (5, 2)], "negative cells as zigzag");

    // The activation: the four components, on the mob's id as wire 3.
    let activation = [
        vec![0x58, 0x02, 0x00, 0x1e],
        vec![0x26, 0x01, 0x1e],
        vec![0x0e, 0x01, 0x1e],
        vec![0x76, 0x02, 0x00, 0x1e],
    ]
    .concat();
    let update = round_trip(&object_activation(70_000, activation.clone()));
    assert_eq!(update.type_id, wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(update.field(0).unwrap().wire, 3);
    assert_eq!(
        parse_object_activation(&update),
        Some((70_000, activation.len()))
    );
    assert_eq!(
        parse_object_activation(&transform_update(1, [0.0; 3], None, None)),
        None
    );
    assert_eq!(ACTIVATION_DELAY, Duration::from_millis(40));

    let gone = round_trip(&object_despawn(70_000, [66.5, 85.0, 3.5]));
    assert_eq!(gone.type_id, 0x0460_DFBC);
    let typed = wire::WorldEntityPosition::from_raw(&gone).unwrap();
    assert_eq!(
        (typed.cell_x, typed.cell_y, typed.cell_z),
        (Some(64), Some(80), None)
    );
    assert_eq!(gone.field(0).unwrap().wire, 3);
    assert_eq!(gone.encoded_len(), 17, "14 to 22 B in S1");
    assert_eq!(parse_object_despawn(&gone), Some(70_000));
    assert_eq!(parse_object_despawn(&spawn), None);
    assert_eq!(parse_object_spawn(&gone), None);
}

/// A station's open portal spawns with its 0x134 over its prefab's, as
/// the exe's fill writes it: the floor set, floor 0, the difficulty, the levels and the opener.
#[test]
fn an_open_station_spawns_with_its_portals_floor_difficulty_levels_and_opener() {
    use libretrv_world::tower::{Difficulty, Portal};
    let portal = Portal {
        run: Some(libretrv_store::WorldId(9)),
        floor: 3,
        difficulty: Difficulty::Hard,
        levels: [6, 7],
        opener: "Zq".into(),
        members: std::collections::BTreeSet::new(),
        closed: String::new(),
    };
    let spawn = open_portal_spawn(70_003, "zq_open", [1, 2, 3], 0, &portal).unwrap();
    let overrides = spawn.field(1).unwrap().value.as_bytes().unwrap();
    let overrides = UpdateView::parse_lenient(overrides).unwrap();
    let placed = overrides
        .component(super::entities::PLACED_OBJECT_COMPONENT)
        .unwrap();
    let ints = [15, 16, 17, 1, 21].map(|field| placed.get(1, field));
    assert_eq!(ints, [2, 0, 1, 6, 7].map(|value| Some(Val::Int(value))));
    assert_eq!(placed.get(1, 25), Some(Val::Str("Zq".into())));
}

#[test]
fn placed_objects_spawn_from_their_prefab_with_a_transform_alone() {
    // A quarter turn: the 33-byte transform of S1's placed station, its facing the quaternion
    // (0, 0.707, 0, -0.707) (docs/research/s9-map-columns.md section 14).
    let spawn = round_trip(&placed_object_spawn(
        70_001,
        "placeable/crafting/forge_interactive",
        [-3, 85, 20],
        1,
    ));
    let overrides = spawn.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    assert_eq!(&overrides[..4], [0x2e, 0x21, 0x0c, 0x34]);
    assert_eq!(overrides.len(), 2 + 33);
    assert_eq!(&overrides[16..18], [0x6c, 0x44]);
    let quaternion: Vec<f32> = overrides[18..34]
        .chunks(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    let half = std::f32::consts::FRAC_1_SQRT_2;
    for (got, want) in quaternion.iter().zip([0.0, half, 0.0, -half]) {
        assert!((got - want).abs() < 1e-6, "{quaternion:?}");
    }
    let shown = parse_object_spawn(&spawn).unwrap();
    assert_eq!(
        shown.asset_path.as_deref(),
        Some("placeable/crafting/forge_interactive")
    );
    assert_eq!(shown.position, Some([-2.5, 85.0, 20.5]));
    assert_eq!(shown.cell, [-16, 80, 16]);
    let yaw = shown.yaw.unwrap();
    assert!(
        (yaw.rem_euclid(std::f32::consts::TAU) - 3.0 * std::f32::consts::FRAC_PI_2).abs() < 1e-5
    );
    // Unturned: the 15-byte transform, position only.
    let plain = placed_object_spawn(70_002, "placeable/deco/plant", [0, 85, 0], 0);
    let overrides = plain.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(&overrides[..2], [0x2e, 0x0f]);
    assert_eq!(parse_object_spawn(&plain).unwrap().yaw, None);
    // Each turn is another quarter, all four apart.
    let yaws: Vec<f32> = (0..4).map(placed_object_yaw).collect();
    assert_eq!(yaws[0], 0.0);
    assert!((yaws[2] - std::f32::consts::PI).abs() < 1e-6);
    assert!((yaws[3] - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert_eq!(placed_object_yaw(5), yaws[1]);
}

#[test]
fn the_class_switch_reply_has_the_official_sizes() {
    // s1-gameplay-messages section 4.3: 34, 40 and 45 B with a three-byte entity id.
    let entity = 70_000;
    let reply = class_switch_reply(entity, 7, -1);
    let sizes: Vec<usize> = reply.iter().map(RawMessage::encoded_len).collect();
    assert_eq!(sizes, [34, 40, 45]);
    let names: Vec<String> = reply
        .iter()
        .map(|message| {
            let event = wire::WorldNetEvent::from_raw(message).unwrap();
            assert_eq!(event.entity_id, entity);
            assert_eq!(event.event_constant, Some(10));
            assert_eq!(message.field(0).unwrap().wire, 3);
            event.event_name
        })
        .collect();
    assert_eq!(
        names,
        [
            "PlayInitSound",
            "OnClassChangeComplete",
            "OnSubclassChangeComplete"
        ]
    );
    let sound = wire::WorldNetEvent::from_raw(&reply[0]).unwrap();
    assert_eq!(
        net_event::parse_params(&sound.params.bytes).unwrap(),
        [Param::Int(7)]
    );
    // Confirm is 35 B with a three-byte entity id (s1-gameplay-messages section 3.1).
    let confirm = confirm_event(entity, 1234.5);
    assert_eq!(confirm.encoded_len(), 35);
    let event = wire::WorldNetEvent::from_raw(&confirm).unwrap();
    assert_eq!(
        (event.event_name.as_str(), event.event_constant),
        ("Confirm", Some(28))
    );
    assert_eq!(
        net_event::parse_params(&event.params.bytes).unwrap(),
        [Param::F64(1234.5)]
    );
}

#[test]
fn the_parse_limits_are_strict_before_login() {
    assert_eq!(PRE_AUTH_LIMITS, ParseLimits::PRE_AUTH);
    let (pre, game) = (PRE_AUTH_LIMITS, IN_GAME_LIMITS);
    assert!(pre.max_fields < game.max_fields);
    assert!(pre.max_messages < game.max_messages);
    assert!(pre.max_depth <= game.max_depth);
    // Every login message fits the strict preset: WORLD_LOGIN has the most fields.
    let ticket = libretrv_codec::mint_local_ticket(
        12_345_678,
        "marker@example.invalid",
        time::macros::datetime!(2099-01-01 0:00 UTC),
    );
    let login = wire::WorldLogin {
        account_id: 12_345_678,
        resp1_token: 1 << 40,
        unknown_2: 1,
        client_constant: Some(20_000_004),
        session_nonce: -5,
        signature: ticket.signature().clone(),
        ticket_xml: ticket.xml().clone(),
        ..Default::default()
    }
    .to_raw();
    assert!(wire::WorldLogin::from_raw_with(&login, pre).is_ok());
}

/// A net event's name, actor, field 4 and parameters.
fn event_parts(message: &RawMessage) -> (String, u64, Option<u32>, Vec<Param>) {
    let event = wire::WorldNetEvent::from_raw(&round_trip(message)).unwrap();
    (
        event.event_name.clone(),
        event.entity_id,
        event.event_constant,
        net_event::parse_params(&event.params.bytes).unwrap(),
    )
}

#[test]
fn a_players_death_and_respawn_events_have_the_stubs_forms() {
    // docs/research/ps4-stub.md section 4: the names and components FACT, the forms the stub's.
    assert_eq!(
        event_parts(&on_death_save(41)),
        ("OnDeathSave".to_owned(), 41, Some(1), vec![])
    );
    assert_eq!(
        event_parts(&on_player_death(41)),
        ("OnPlayerDeath".to_owned(), 41, None, vec![])
    );
    assert_eq!(
        event_parts(&on_player_resurrect(41)),
        ("OnPlayerResurrect".to_owned(), 41, None, vec![])
    );
    // Every PC death's ends 4.0 (OBSERVED: the club world's, the minigame's, the Pinnacle's).
    assert_eq!(
        event_parts(&player_dying_effects(41, [0.6, 0.0, 0.8])),
        (
            "PlayDyingEffects".to_owned(),
            41,
            Some(32),
            vec![
                Param::Uint(2),
                Param::Vec3f([0.6, 0.0, 0.8]),
                Param::F32(1.0),
                Param::F32(4.0),
            ]
        )
    );
}

/// A mob's lost parts each detach on 0x1B2, then one update sets its list and its rig.
#[test]
fn a_mobs_lost_parts_detach_then_update_its_list_and_rig() {
    use libretrv_content::tables::{PartEntry, RigPiece};
    use libretrv_entity::Change;
    let part = |name: &str, key| PartEntry {
        attach: name.into(),
        share: 0.5,
        sound: format!("zq_{name}_pop"),
        piece: Some(RigPiece {
            key,
            model: format!("zq_{name}"),
        }),
    };
    let parts = [(1, part("a", 3)), (4, part("b", 7))];
    let frame = parts_lost(41, &parts, (6, 9), true);
    for (message, name) in frame.iter().zip(["a", "b"]) {
        let sides = vec![Param::text(name), Param::text(format!("zq_{name}_pop"))];
        assert_eq!(
            event_parts(message),
            ("DetachPart".to_owned(), 41, Some(217), sides)
        );
    }
    let update = round_trip(&frame[2]);
    let view = UpdateView::parse(update.field(1).unwrap().value.as_bytes().unwrap()).unwrap();
    let (list, rig) = (
        view.component(0x1B2).unwrap(),
        view.component(0x50).unwrap(),
    );
    let (list, rig) = (list.patch(0, 0).unwrap(), rig.patch(0, 1).unwrap());
    let model = |model: &str| Change::Update(Val::Obj(Obj::new().with(1, Val::Str(model.into()))));
    assert_eq!(list.count, 6);
    assert_eq!(list.entries, [(1, model("zq_a")), (4, model("zq_b"))]);
    assert_eq!((rig.count, rig.removed), (9, vec![3, 7]));
    let later = parts_lost(41, &parts, (6, 9), false);
    assert_eq!((frame.len(), later.len()), (3, 1));
    assert_eq!(round_trip(&later[0]), update);
}

/// A mob's leap tells its velocity and a dash its aim as item RPCs, in the schema's kinds.
#[test]
fn a_mobs_leap_tells_its_velocity_and_a_dash_its_aim_in_the_schemas_kinds() {
    use libretrv_codec::generated::exe_103_457::net_events::SIGNATURES;
    let ([target, start], velocity) = ([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]], [0.5, 10.0, -0.5]);
    let mob_slots = net_event::MOB_SLOTS_COMPONENT_ID;
    let aim_rpc = net_event::SET_POSITION_TARGET;
    let rpcs = [
        (
            leap_velocity(41, 9, velocity),
            net_event::SET_LEAP_VELOCITY,
            mob_slots,
        ),
        (dash_aim(41, 9, target, start), aim_rpc, 202),
    ];
    let mut told = Vec::new();
    for (message, rpc, field_4) in rpcs {
        let (name, mob, slots, params) = event_parts(&message);
        assert_eq!(
            (name.as_str(), mob, slots),
            ("ReceiveItemRPC", 41, Some(field_4))
        );
        let [
            Param::Int64(9),
            Param::Text(called),
            Param::Int(on),
            Param::Text(payload),
        ] = &params[..]
        else {
            panic!("{params:?}");
        };
        assert!(called.expose() == rpc.as_bytes() && *on == i64::from(net_event::LEAP_COMPONENT));
        let (zero, payload) = payload.expose().split_last().unwrap();
        let sent = SIGNATURES
            .iter()
            .find(|event| event.name == rpc)
            .unwrap()
            .sent;
        let params = net_event::parse_params_as(payload, sent[0]).unwrap();
        assert!(*zero == 0 && params.len() == sent[0].len());
        told.push(params);
    }
    let aim = vec![Param::Vec3f(target), Param::Vec3f(start)];
    assert_eq!(told, [vec![Param::Vec3f(velocity)], aim]);
}

#[test]
fn the_death_update_and_the_respawn_gate_read_back_through_the_schema() {
    let read = |message: &RawMessage| {
        let message = round_trip(message);
        assert_eq!(message.field(0).unwrap().value.as_int(), Some(41));
        message.field(1).unwrap().value.as_bytes().unwrap().to_vec()
    };
    // A save's: 0x02 f11 alone, in the 13 bytes of its OBSERVED form.
    let mut saved = vec![0x02, 0x0b, 0xb6, 0x01];
    saved.extend(12.5f64.to_le_bytes());
    saved.push(0x1e);
    assert_eq!(read(&death_save_update(41, 12.5)), saved);
    // The own client's: the stub's four components in its order, read without notes.
    let own = read(&death_update(41, true));
    let view = UpdateView::parse(&own).unwrap();
    assert_eq!(
        view.wires().collect::<Vec<_>>(),
        [
            wires::RESPAWN_GATE,
            wires::EQUIPMENT,
            wires::HEALTH,
            wires::RIGID_BODY
        ]
    );
    let get = |wire, num| view.component(wire).and_then(|c| c.get(0, num));
    assert_eq!(get(wires::RESPAWN_GATE, 0), Some(Val::F64(-1.0)));
    assert_eq!(get(wires::HEALTH, 11), Some(Val::F64(-10.0)));
    assert_eq!(
        get(wires::RIGID_BODY, 11),
        Some(Val::Int(DEAD_COLLISION_MASK))
    );
    assert!(view.components().iter().all(|c| c.notes().is_empty()));
    // The stub's bytes of the respawn gate (less the stray zero its hex holds), the hide mask,
    // health f11 and the collision mask (ps4-stub.md section 4).
    assert!(
        hex(&own).starts_with("36 0a 06 00 00 00 00 00 00 f0 bf 1e"),
        "{}",
        hex(&own)
    );
    assert!(
        hex(&own).contains("84 01 08 be 02 d0 06 04 20 08 1e"),
        "{}",
        hex(&own)
    );
    assert!(hex(&own).ends_with("0a 04 b0 01 60 1e"), "{}", hex(&own));
    // The others': the shared two.
    let others = read(&death_update(41, false));
    assert_eq!(
        UpdateView::parse(&others)
            .unwrap()
            .wires()
            .collect::<Vec<_>>(),
        [wires::EQUIPMENT, wires::RIGID_BODY]
    );
    // The gate as an entry opens it, a hold closes it and a respawn resets the death's f0, each
    // alone (OBSERVED: an entry's `10 02 1e`, the respawn's f0 0.0).
    assert_eq!(hex(&read(&respawn_gate_open(41))), "36 03 10 02 1e");
    assert_eq!(hex(&read(&respawn_gate_held(41))), "36 03 10 00 1e");
    assert_eq!(
        hex(&read(&respawn_gate_reset(41))),
        "36 0a 06 00 00 00 00 00 00 00 00 1e"
    );
    // What a respawn puts back: the hide mask, then the collision mask 0xF0 (OBSERVED 3 of 3).
    let alive = read(&alive_update(41));
    let view = UpdateView::parse(&alive).unwrap();
    assert_eq!(
        view.component(wires::RIGID_BODY).and_then(|c| c.get(0, 11)),
        Some(Val::Int(RESPAWN_COLLISION_MASK))
    );
    assert!(
        hex(&alive).starts_with("84 01 08 be 02 d0 06 04 00 08 1e"),
        "{}",
        hex(&alive)
    );
    assert!(
        hex(&alive).ends_with("0a 05 b0 01 e0 03 1e"),
        "{}",
        hex(&alive)
    );
    // The tombstone, in the 47 bytes of the club world's (OBSERVED, these values made up): its
    // place and facing, then its owner.
    let spawn = round_trip(&tombstone_spawn(
        186_747,
        20_446,
        [-45.1, 4.0, 94.95],
        1.0,
        None,
    ));
    let prefab = spawn.field(2).unwrap().value.as_bytes().unwrap().to_vec();
    assert_eq!(prefab, TOMBSTONE_PREFAB.as_bytes());
    let overrides = spawn.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    assert_eq!(overrides.len(), 47);
    assert!(
        hex(&overrides).starts_with("2e 21 0c 34"),
        "{}",
        hex(&overrides)
    );
    assert!(
        hex(&overrides).ends_with("0c 0a 06 de 4f 00 00 00 00 00 00 1e"),
        "{}",
        hex(&overrides)
    );
}

#[test]
fn experience_and_level_ups_go_on_the_class_progression() {
    assert_eq!(
        event_parts(&grant_experience(41, 6)),
        (
            "GrantExperience".to_owned(),
            41,
            Some(10),
            vec![Param::Int(6)]
        )
    );
    // 36 B with a three-byte entity id, as S1's grants (s1-gameplay-messages section 2).
    assert_eq!(grant_experience(100_000, 6).encode().unwrap().len(), 36);
    assert_eq!(
        event_parts(&apply_level_up_effects(41, 4)),
        (
            "ApplyLevelUpEffects".to_owned(),
            41,
            Some(10),
            vec![Param::Int(4), Param::Uint(0)]
        )
    );
}

/// The firefly's bullet and its life, as its shooter holds them.
fn firefly_shot() -> (String, Duration) {
    let shooter = libretrv_world::mobs::firefly_shooter();
    let life = Duration::from_secs_f32(shooter.life);
    (shooter.bullets[0].clone(), life)
}

#[test]
fn a_mobs_pace_is_the_slow_of_its_chase_or_its_give_up() {
    // The 0x0E component of an update; a pace's update holds it alone.
    let stats = |message: &RawMessage| {
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        view.component(wires::STATS).unwrap().body().to_vec()
    };
    for (slow, size) in [(None, 0), (Some(0.4), 2)] {
        let run = run_of(&mob_pace(9, slow, size));
        let view = UpdateView::parse(&run).unwrap();
        assert_eq!(view.wires().collect::<Vec<_>>(), [wires::STATS]);
    }
    // Running and walking at the give-up's slow are the chase's and the give-up's deltas.
    let chase = mob_state(9, MobState::Chase { target: 7 });
    let slow = walk_slow();
    let give_up = mob_state(9, MobState::GiveUp { slow });
    assert_eq!(stats(&mob_pace(9, None, 0)), stats(&chase));
    assert_eq!(stats(&mob_pace(9, Some(slow), 1)), stats(&give_up));
    // A shooter's ×0.4 (`cd cc cc 3e`) beside a shot's slow: the map holds two after it, as the
    // official server's did.
    let mut walking = SLOW_ON.to_vec();
    walking[2..4].copy_from_slice(&[0xae, 0x02]);
    walking[10..14].copy_from_slice(&0.4f32.to_le_bytes());
    assert_eq!(&walking[10..14], &[0xcd, 0xcc, 0xcc, 0x3e]);
    assert_eq!(stats(&mob_pace(9, Some(0.4), 2)), walking);
    // Running in a shot: the walking slow goes, the shot's stays.
    assert_eq!(
        stats(&mob_pace(9, None, 1)),
        [0xce, 0x01, 0xae, 0x01, 0x06, 0x08, 0x1e]
    );
}

#[test]
fn a_shot_slows_its_mob_from_its_ability_as_the_official_server_sent_it() {
    let stats = |message: &RawMessage| {
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        assert_eq!(view.wires().collect::<Vec<_>>(), [wires::STATS]);
        view.component(wires::STATS).unwrap().body().to_vec()
    };
    let ability: u64 = 0x0001_2345;
    // Added beside the walking slow: `ce 01 ae 02 12 00 10 10 08 24 <0.6> 46 <ability> 1e 08 1e`.
    let mut on = vec![0xce, 0x01, 0xae, 0x02, 0x12, 0x00, 0x10, 0x10, 0x08, 0x24];
    on.extend(0.6f32.to_le_bytes());
    on.push(0x46);
    on.extend(ability.to_le_bytes());
    on.extend([0x1e, 0x08, 0x1e]);
    assert_eq!(&on[10..14], &[0x9a, 0x99, 0x19, 0x3f]);
    assert_eq!(stats(&mob_cast(9, ability, Some(0.6), 2)), on);
    // Removed with the walking slow left: `ce 01 ae 01 16 08 1e`, as 0.85 s after each shot.
    assert_eq!(
        stats(&mob_cast(9, ability, None, 1)),
        [0xce, 0x01, 0xae, 0x01, 0x16, 0x08, 0x1e]
    );
    // Without the walking slow the map holds one, then none.
    let mut alone = on.clone();
    alone[3] = 0x01;
    assert_eq!(stats(&mob_cast(9, ability, Some(0.6), 1)), alone);
    assert_eq!(
        stats(&mob_cast(9, ability, None, 0)),
        [0xce, 0x01, 0x2e, 0x16, 0x08, 0x1e]
    );
}

#[test]
fn a_mobs_first_use_of_a_slot_touches_its_item_as_the_official_server_did() {
    // Slot 2 of 16, its 0x6C's f19 group taking the item's own id: s8-mob-attacks section 2.2's
    // bytes, the slot's token `24`.
    let item: u64 = 0x0001_2345;
    let run = run_of(&slot_touch(9, (2, 16), item, (0x6c, 19)));
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(view.wires().collect::<Vec<_>>(), [wires::ABILITY_SLOTS]);
    let mut touch = vec![0x3e, 0xae, 0x10, 0x24, 0x5e, 0x12, 0x01, 0x00, 0x6c, 0x0e];
    touch.extend([0x1e, 0xae, 0x13, 0x26]);
    touch.extend(item.to_le_bytes());
    touch.extend([0x1e, 0x1e, 0x1e, 0x08, 0x1e]);
    let body = view
        .component(wires::ABILITY_SLOTS)
        .unwrap()
        .body()
        .to_vec();
    assert_eq!(body, touch, "{}", hex(&body));
}

#[test]
fn a_mobs_locomotion_state_is_where_it_looks_against_its_facing() {
    use std::f32::consts::{FRAC_PI_2, PI};

    let walking = [0.0, 0.0, 2.04];
    // Facing +z (yaw 0): looking ahead, to +x (yaw +90°), behind and to -x; standing, and a fall
    // alone, whatever it looks at.
    assert_eq!(mob_locomotion(0.0, 0.0, walking), 2);
    assert_eq!(mob_locomotion(0.0, FRAC_PI_2, walking), 4);
    assert_eq!(mob_locomotion(0.0, PI, walking), 6);
    assert_eq!(mob_locomotion(0.0, -FRAC_PI_2, walking), 0);
    assert_eq!(mob_locomotion(0.0, FRAC_PI_2, [0.0; 3]), 8);
    assert_eq!(mob_locomotion(0.0, PI, [0.0, -5.0, 0.0]), 8);
    // The same against any facing, the diagonals between: the angle the client takes a state
    // for, `state × 45° − 90°` (FUN_140778750).
    for yaw in [-PI, -1.0, 0.3, FRAC_PI_2, 3.0] {
        for state in 0..8i64 {
            let a = (state as f32).mul_add(PI / 4.0, -FRAC_PI_2);
            assert_eq!(
                mob_locomotion(yaw, yaw + a, walking),
                state,
                "yaw {yaw} state {state}"
            );
        }
    }
    // The official firefly's circling (S1): facing its way with its target 92° to its left, and
    // 90° to its right.
    let degrees = f32::to_radians;
    assert_eq!(mob_locomotion(degrees(131.0), degrees(39.1), walking), 0);
    assert_eq!(mob_locomotion(degrees(336.8), degrees(67.2), walking), 4);
    // A mob that looks ahead moves with 2, the state of every official chase and wander.
    assert_eq!(
        run_of(&mob_motion(1, [0.0; 3], 1.25, 1.25, [1.25f32.sin(), 0.0, 1.25f32.cos()])[2]),
        mob_motion_component(2)
    );
}

// The world data

/// A made-up world: a ring zone to the edge, a fixed starting cell and two weighted zones, with a
/// seed above `i32::MAX`.
fn made_up_world() -> WorldDefinition {
    use libretrv_world::zones::{CellSeeds, Placement, ZoneRule};
    let zone = |rule: ZoneRule, name: &str, colour: u32| Zone {
        rule,
        name: format!("$Objective_Zq{name}"),
        biome: format!("biome/zq_{name}"),
        level: 2,
        lighting: "prefabs/zonelighting/zq".to_owned(),
        music: format!("Set_State_mus_zq_{name}"),
        colour,
        sprite: if name == "Edge" { 4 } else { 19 },
        on_map: name != "Edge",
        effects: String::new(),
        tags: if name == "Start" {
            vec!["startingzone".to_owned(), "peaceful".to_owned()]
        } else {
            Vec::new()
        },
        key: format!("adventure/zq_{name}"),
        two_levels: name == "Desert",
        // An official zone's extras on the start alone, as the Sky Realm's arrival holds them.
        sub_biomes: (Vec::new(), 0),
        dungeon_list: if name == "Start" { "biome/gen/zq" } else { "" }.to_owned(),
        layers: if name == "Start" {
            vec!["biome/gen/zq_a".to_owned(), "biome/gen/zq_b".to_owned()]
        } else {
            Vec::new()
        },
        loot: if name == "Start" {
            vec!["LootTable_Zq".to_owned()]
        } else {
            Vec::new()
        },
        clouds: if name == "Forest" {
            "prefabs/zoneclouds/zq"
        } else {
            ""
        }
        .to_owned(),
        unknown: (name == "Start").then_some((1, 1.0)),
        invaders: Vec::new(),
        player_effects: Vec::new(),
    };
    WorldDefinition {
        id: wire_world_id(7),
        name: "$Zq_world".to_owned(),
        scenario_name: "zq_scenario_2".to_owned(),
        seed: 0x9000_0001,
        cell_seeds: CellSeeds::Integer,
        level: 2,
        spawn: [12, -1, -30],
        requirement_level: 2,
        club: 0,
        map: String::new(),
        fields: libretrv_world::worlds::adventure2::WorldFields::default(),
        scenario: Scenario {
            name: "ZqWorld".to_owned(),
            loot_tables: vec!["LootTable_Zq".to_owned()],
            services: vec![("respawn_controller".to_owned(), "respawn_zq".to_owned())],
            display: "$Zq_world".to_owned(),
            mode: ADVENTURE_MODE,
            hex_size: [120.0, 120.0],
            jitter_factor: 0.75,
            noise_scale: [250.0, 250.0],
            ring_random: false,
            f13: None,
            zones: vec![
                zone(ZoneRule::new(Placement::Ring, 9, 9), "Edge", 0xff00_0000),
                zone(ZoneRule::new(Placement::Fixed, 0, 0), "Start", 0xff20_a040),
                zone(
                    ZoneRule::new(Placement::Weighted, 3, 1),
                    "Forest",
                    0xff10_6020,
                ),
                zone(
                    ZoneRule::new(Placement::Weighted, 2, 2),
                    "Desert",
                    0xffd0_b060,
                ),
            ],
            combat: 0,
        },
    }
}

/// An Uplands zone's invaders (f27) and player effects (f28) go as the official server wrote
/// them, byte for byte (OBSERVED aw, both Uplands templates), and read back.
#[test]
fn an_uplands_zones_invaders_and_player_effects_go_as_the_official_wrote_them() {
    let mut world = made_up_world();
    let admiral = "npc/giantlands/giant_radiant_admiral".to_owned();
    let periodic = "effects/giantlands/periodic_glide_reduction".to_owned();
    let zone = &mut world.scenario.zones[1];
    zone.invaders = vec![(admiral, vec!["nokillcredit".to_owned()])];
    zone.player_effects = vec![(vec![periodic], false)];
    let captured: &[u8] = b"\xbe\x1b\xae\x01\x00\x04\x08$npc/giantlands/giant_radiant_admiral\xbe\x01\x18\x00\x04\x0cnokillcredit\x08\x1e\x08\xbe\x1c\xae\x01\x00\x04\x08\rplayereffects\xae\x01>\x18\x00\x04+effects/giantlands/periodic_glide_reduction\x08\x10\x00\x1e\x1e\x08\xd0\x03";
    let bytes = world.encode();
    assert!(bytes.windows(captured.len()).any(|w| w == captured));
    let read = crate::reading::parse_world_data(&world_data(&world)).unwrap();
    assert_eq!(read.scenario.zones[1], world.scenario.zones[1]);
}

#[test]
fn world_data_carries_the_world_definition() {
    use libretrv_entity::ObjectView;
    use libretrv_world::zones::ZoneLayout;

    let world = made_up_world();
    let message = round_trip(&world_data(&world));
    let data = wire::WorldData::from_raw(&message).unwrap();
    assert_eq!(data.world_id, Some(world.id));
    assert_eq!(data.unknown_2, None);

    // The object reads back against the schema's classes without a note, field by field.
    let view = ObjectView::parse(WORLD_DEFINITION_CLASS, &data.world).unwrap();
    assert_eq!(view.notes(), []);
    assert_eq!(view.fields(0), [0, 4, 7, 8, 10, 13, 14, 15, 25]);
    assert_eq!(view.get(0, 25), Some(Val::Int(2)));
    assert_eq!(view.get(0, 0), Some(Val::I64(world.id)));
    assert_eq!(view.get(0, 13), Some(Val::Bool(true)));
    assert_eq!(view.get(0, 14), Some(Val::Int(2)));
    assert_eq!(view.get(0, 15), Some(Val::Ints(vec![12, -1, -30])));
    let Some(Val::Obj(scenario)) = view.get(0, 8) else {
        panic!("f8 is the scenario");
    };
    assert_eq!(scenario.get(0, 10), Some(&Val::Int(12)));
    assert_eq!(scenario.get(0, 5), Some(&Val::Floats(vec![120.0, 120.0])));
    let Some(Val::List(zones)) = scenario.get(0, 2) else {
        panic!("f2 is the zones");
    };
    let Val::Obj(start) = &zones[1] else {
        panic!("a zone is an object");
    };
    assert_eq!(start.get(0, 4), Some(&Val::Int(1)));
    assert_eq!(start.get(0, 3), Some(&Val::Ints(vec![0, 0])));
    assert_eq!(start.get(0, 11), Some(&Val::Color(0xff20_a040)));
    assert_eq!(start.get(0, 13), Some(&Val::Int(19)));
    assert_eq!(
        start.get(0, 5),
        Some(&Val::Str("Set_State_mus_zq_Start".to_owned()))
    );
    assert_eq!(start.get(0, 29), Some(&Val::Int(0)));
    let Val::Obj(desert) = &zones[3] else {
        panic!("a zone is an object");
    };
    assert_eq!(desert.get(0, 29), Some(&Val::Int(TWO_LEVELS)));

    // The seed travels plain on wire 1, as the official server writes it, its 32 bits whole in
    // the client's 32-bit reader: f4's token, then five bytes.
    let mut token = Writer::with_capacity(8);
    token.bytes(&[0x42]).varint(0x9000_0001);
    let token = token.into_vec();
    assert_eq!(token.len(), 6);
    assert!(data.world.windows(token.len()).any(|w| w == token));

    // The reader gives the definition back, and its layout is the client's: the starting cell
    // holds the spawn's centre, the edge ring the far cells.
    assert_eq!(
        crate::reading::parse_world_data(&message),
        Some(world.clone())
    );
    let layout = ZoneLayout::new(&world.layout(), world.seed);
    assert_eq!(layout.zone_at(0.0, 0.0), Some(1));
    assert_eq!(layout.zone_at(20_000.0, 0.0), Some(0));
}

#[test]
fn world_data_reads_what_it_leaves_out_as_the_client_does() {
    use libretrv_content::binfab::{self, Field, Object, Value};
    use libretrv_world::zones::{CellSeeds, Placement};

    // A world object holding only its seed, plain as the official server writes a uint, and a
    // scenario of one zone with only its name: every other field at the client's default.
    let zone = Object {
        fields: vec![Field {
            number: 0,
            value: Value::Bytes(b"$Objective_Zq"),
        }],
    };
    let scenario = Object {
        fields: vec![Field {
            number: 2,
            value: Value::Vector {
                items: vec![Value::Object(zone)],
                element: binfab::Element::Composite(2),
                header_extra: 0,
            },
        }],
    };
    let seed = 0x9000_0001u64;
    let world = Object {
        fields: vec![
            Field {
                number: 4,
                value: Value::Signed(libretrv_content::varint::unzigzag(seed)),
            },
            Field {
                number: 8,
                value: Value::Object(scenario),
            },
        ],
    };
    let message = wire::WorldData {
        world_id: Some(-81_000),
        world: binfab::encode_sections(&[world]).into(),
        ..Default::default()
    }
    .to_raw();
    let read = crate::reading::parse_world_data(&message).unwrap();
    assert_eq!(read.id, 0);
    assert_eq!(read.seed, 0x9000_0001);
    assert_eq!(read.cell_seeds, CellSeeds::Float);
    assert_eq!(read.level, NO_ZONE_LEVEL);
    assert_eq!(read.requirement_level, NO_ZONE_LEVEL);
    assert_eq!(read.spawn, [0, 0, 0]);
    let scenario = &read.scenario;
    assert_eq!(scenario.mode, 11);
    assert_eq!(scenario.hex_size, [290.0, 290.0]);
    assert_eq!(scenario.noise_scale, [100.0, 100.0]);
    assert!((scenario.jitter_factor - 1.0).abs() < f32::EPSILON);
    let zone = &scenario.zones[0];
    assert_eq!(zone.name, "$Objective_Zq");
    assert_eq!(zone.rule.placement, Placement::Ring);
    assert_eq!((zone.rule.a, zone.rule.b, zone.rule.count), (0, 0, 1));
    assert_eq!(zone.colour, 0xff2a_c4b1);
    assert_eq!((zone.sprite, zone.music.as_str()), (4, ""));
    assert!(zone.on_map);
    assert!(!zone.two_levels);
    // Another message, or a world object that does not parse, reads as nothing.
    assert_eq!(crate::reading::parse_world_data(&keepalive()), None);
    let broken = wire::WorldData {
        world_id: Some(-81_000),
        world: vec![0x0e].into(),
        ..Default::default()
    }
    .to_raw();
    assert_eq!(crate::reading::parse_world_data(&broken), None);
}

#[test]
fn an_adventure_world_of_a_tier_is_defined_by_its_recipe() {
    use libretrv_world::worlds::{Biome, TierWorld, ZoneLevel};
    use libretrv_world::zones::ZoneLayout;

    // An Uber 9 world, the official one's eight mixed starting zones and the two-level biome.
    let world = TierWorld::new(ZoneLevel::new(12).unwrap(), 0x8000_0007);
    let recipe = world.recipe().unwrap();
    let definition = WorldDefinition::adventure(wire_world_id(9), &world, &recipe, [3, -4]);
    // The official worlds' forms (OBSERVED).
    assert_eq!(definition.name, "$ZoneLevel_Uber_9 $AdventureWorld");
    assert_eq!(definition.scenario_name, "adventureportal_zonelevel_12");
    assert_eq!(definition.scenario.display, ADVENTURE_DISPLAY);
    assert_eq!(definition.scenario.mode, ADVENTURE_MODE);
    assert_eq!((definition.level, definition.requirement_level), (12, 12));
    assert_eq!(definition.spawn, [3, -1, -4]);
    assert_eq!(definition.seed, world.seed);
    assert_eq!(definition.scenario.hex_size, [115.0; 2]);
    // The zones are the recipe's, in its order, each with every field of its official template.
    assert_eq!(definition.scenario.zones.len(), recipe.zones.len());
    for (zone, made) in recipe.zones.iter().zip(&definition.scenario.zones) {
        let official = zone.official.unwrap();
        assert_eq!(made.rule, zone.rule);
        assert_eq!((made.name.as_str(), made.level), (zone.name, 12));
        assert_eq!((&made.key, &made.biome), (&official.key, &official.path));
        assert_eq!(made.two_levels, zone.biome == Biome::Giantlands);
        assert_eq!(
            (made.colour, made.sprite),
            (official.look.colour, official.look.sprite)
        );
        assert_eq!(
            (&made.music, &made.lighting),
            (&official.look.music, &official.look.lighting)
        );
        assert_eq!(
            (&made.loot, &made.layers),
            (&official.loot, &official.layers)
        );
        assert_eq!(made.on_map, official.on_map);
        assert_eq!(made.unknown, Some((official.f22, official.f26)));
    }
    let sea = &definition.scenario.zones[0];
    assert_eq!(
        (sea.key.as_str(), sea.on_map),
        ("adventure/seaofregret", false)
    );
    assert_eq!(sea.loot, ["LootTable_Biome_Highlands"]);
    assert!(definition.scenario.zones.iter().any(|zone| zone.two_levels));
    // The layout the client computes is the recipe's, and the message reads back whole.
    assert_eq!(definition.layout(), recipe.layout());
    let message = round_trip(&world_data(&definition));
    assert_eq!(
        crate::reading::parse_world_data(&message),
        Some(definition.clone())
    );
    let ours = ZoneLayout::new(&recipe.layout(), world.seed);
    let theirs = ZoneLayout::new(&definition.layout(), definition.seed);
    for (x, z) in [(0.0, 0.0), (700.5, -300.5), (-1_000.5, 1_200.5)] {
        assert_eq!(ours.zone_at(x, z), theirs.zone_at(x, z));
    }
}

#[test]
fn the_sky_realm_lays_out_the_official_worlds_zones() {
    use libretrv_world::worlds::{SKY_SPAWN, TierWorld};
    use libretrv_world::zones::{Hex, Placement, ZoneLayout};

    let world = TierWorld::sky(0x7654_3210);
    let recipe = world.recipe().unwrap();
    recipe.validate().unwrap();
    let spawn = SKY_SPAWN.map(|v| v.floor() as i32);
    let definition = WorldDefinition::adventure(wire_world_id(9), &world, &recipe, spawn);
    let message = round_trip(&world_data(&definition));
    let read = crate::reading::parse_world_data(&message).unwrap();
    assert_eq!(read, definition);
    // The official world's names, level and spawn column (OBSERVED, the Radiant Ruins capture).
    let names = (read.name.as_str(), read.scenario_name.as_str());
    assert_eq!(names, ("$SkyRealm", "skyrealm"));
    assert_eq!((read.level, read.requirement_level), (4, 4));
    assert_eq!(read.spawn, [64, -1, -64]);
    let scenario = &read.scenario;
    assert_eq!(
        (scenario.name.as_str(), scenario.display.as_str()),
        ("SkyRealm", "$SkyRealm")
    );
    assert_eq!(
        (scenario.mode, scenario.ring_random),
        (ADVENTURE_MODE, true)
    );
    assert_eq!(
        (scenario.hex_size, scenario.noise_scale),
        ([115.0; 2], [300.0; 2])
    );
    assert_eq!(scenario.loot_tables.len(), 5);
    let respawn = (
        "respawn_controller".to_owned(),
        "respawn_releasable".to_owned(),
    );
    assert_eq!(scenario.services, [respawn]);
    // The big island weighted 1 and the islands 10 at every distance, the arrival's hex fixed,
    // no ring: the world has no edge.
    let rules: Vec<_> = (scenario.zones.iter())
        .map(|zone| (zone.rule.placement, zone.rule.a, zone.rule.b))
        .collect();
    let (weighted, fixed) = (Placement::Weighted, Placement::Fixed);
    assert_eq!(rules, [(weighted, 1, 0), (weighted, 10, 0), (fixed, 0, 0)]);
    let shown: Vec<_> = (scenario.zones.iter())
        .map(|zone| {
            (
                zone.biome.as_str(),
                zone.key.as_str(),
                zone.on_map,
                zone.unknown,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (
                "biome/radiant_bigisland",
                "adventure/radiant_homeisland",
                true,
                Some((2, 0.0))
            ),
            (
                "biome/radiant01",
                "adventure/radiant01",
                false,
                Some((2, 0.0))
            ),
            (
                "biome/radiant01",
                "adventure/startingzone_radiant",
                true,
                Some((1, 1.0))
            ),
        ]
    );
    assert!(scenario.zones.iter().all(|zone| zone.level == 4
        && zone.clouds == "prefabs/zoneclouds/radiant"
        && zone.tags == ["radiant"]));
    assert_eq!(scenario.zones[1].layers.len(), 9);
    assert_eq!(
        scenario.zones[2].dungeon_list,
        "biome/gen/target_adventure_radiant"
    );
    // The client's layout: the arrival's hex is the start, every other hex one of the two
    // weighted zones, the big island about 2 of the walk's 11 values.
    let layout = ZoneLayout::new(&read.layout(), read.seed);
    assert_eq!(layout.zone_of(Hex::ORIGIN), Some(2));
    let hexes: Vec<Hex> = (1..=30).flat_map(|ring| Hex::ORIGIN.ring(ring)).collect();
    let big = hexes
        .iter()
        .filter(|hex| layout.zone_of(**hex) == Some(0))
        .count();
    let islands = hexes
        .iter()
        .filter(|hex| layout.zone_of(**hex) == Some(1))
        .count();
    assert_eq!(big + islands, hexes.len());
    let share = big as f64 / hexes.len() as f64;
    assert!((0.08..0.3).contains(&share), "{share}");
    // Its assignment names its kind and level as the official one did (OBSERVED: 12 and 4).
    let info = world_info(&info("10.0.1.12", WorldKind::SkyRealm));
    assert_eq!((info.world_kind, info.unknown_6), (Some(12), Some(4)));
}

/// A new club's world and a new vault club's, as the 2026-12-05 capture shows the official ones
/// (OBSERVED, three `WORLD_DATA`, four `WORLD_TRANSFER` and four `NM_WORLD_INFO`): the club's
/// name, its portal key and scenario, the template-2 grid and zones, the spawn on the land's site,
/// and the assignment's 60.
#[test]
fn club_world_entry_has_the_official_form() {
    use libretrv_world::club_world::{ClubTemplate, UNMODIFIABLE};
    use libretrv_world::clubs::ClubId;
    use libretrv_world::zones::{CellSeeds, Hex, Placement, ZoneLayout, ZoneRule};

    let data = libretrv_world::data::Data::builtin();
    let clubs = data.clubs();
    // The world a new club gets: the data's template.
    let entered = |club: ClubId, kind: WorldKind| {
        let vault = kind == WorldKind::VaultClub;
        let template = ClubTemplate::of(clubs, clubs.world.template, vault).unwrap();
        let mode = i32::try_from(world_kind_number(kind).unwrap()).unwrap();
        let spawn = template.spawn_column(club);
        let id = wire_world_id(40 + club.0);
        let definition =
            WorldDefinition::club(id, club.0, mode, "Zq Crew".to_owned(), &template, spawn);
        let read = crate::reading::parse_world_data(&round_trip(&world_data(&definition)));
        assert_eq!(read.as_ref(), Some(&definition));
        let transfer = world_transfer(WorldKind::Hub, kind, &definition.scenario_name);
        let transfer = wire::WorldTransfer::from_raw(&round_trip(&transfer)).unwrap();
        let info = world_info(&WorldInfo {
            host: "10.0.1.12".to_owned(),
            port: 37001,
            world_id: id,
            kind,
            level: None,
        });
        (definition, transfer, info)
    };

    let club = ClubId(7);
    let (world, transfer, info) = entered(club, WorldKind::Club);
    assert_eq!((world.name.as_str(), world.club), ("Zq Crew", 7));
    assert_eq!(world.scenario_name, "clubworld_deepsea");
    assert_eq!(
        (transfer.to_world_kind, transfer.portal_key.as_str()),
        (Some(11), "clubworld_deepsea")
    );
    assert_eq!(
        (info.world_kind, info.unknown_6, info.unknown_7),
        (Some(11), None, Some(60))
    );
    assert_eq!((world.level, world.requirement_level), (0, -1));
    assert_eq!(world.cell_seeds, CellSeeds::Float);
    let scenario = &world.scenario;
    let shown = (
        scenario.name.as_str(),
        scenario.display.as_str(),
        scenario.mode,
    );
    assert_eq!(shown, ("First Scenario", "$FirstScenario", 11));
    let respawn = (
        "respawn_controller".to_owned(),
        "respawn_clubworld".to_owned(),
    );
    assert_eq!(scenario.services, [respawn]);
    assert_eq!(scenario.loot_tables.len(), 5);
    let grid = (
        scenario.hex_size,
        scenario.jitter_factor,
        scenario.noise_scale,
    );
    assert_eq!(grid, ([75.0; 2], 1.0, [100.0; 2]));
    // The highlands on the origin hex, the sea on ring 1 and past it, not modifiable.
    let zones: Vec<(ZoneRule, &str, &str)> = (scenario.zones.iter())
        .map(|zone| (zone.rule, zone.name.as_str(), zone.biome.as_str()))
        .collect();
    assert_eq!(
        zones,
        [
            (
                ZoneRule::new(Placement::Ring, 0, 0),
                "$Objective_MedievalHighlands",
                "biome/homeworld/highlands02"
            ),
            (
                ZoneRule::new(Placement::Ring, 1, 1),
                "$Objective_SeaofDeepRegret",
                "biome/homeworld/seaofdeepregret"
            ),
        ]
    );
    assert_eq!(scenario.zones[1].layers, [UNMODIFIABLE]);
    assert_eq!(scenario.zones[1].loot, ["LootTable_Biome_Highlands"]);
    // Players arrive on the origin hex's site, in the highlands, as the client lays the zones
    // out, whichever club; the sea lies around it.
    for id in 1..=200 {
        let (world, ..) = entered(ClubId(id), WorldKind::Club);
        let layout = ZoneLayout::new(&world.layout(), world.seed);
        let [x, _, z] = world.spawn.map(|at| at as f32 + 0.5);
        assert_eq!(
            layout.zone_of(layout.warped_cell_at(x, z)),
            Some(0),
            "club {id}"
        );
        assert_eq!(layout.cell_at(x, z), Hex::ORIGIN);
        assert_eq!(layout.zone_at(x + 300.0, z), Some(1));
    }
    // The official new club's spawn is its origin site's block with these seeds (OBSERVED).
    let official = ZoneLayout::new(&world.layout(), 2_175_358_493).site(Hex::ORIGIN);
    assert_eq!(official.map(|at| at.floor() as i32), [-12, -21]);

    // A vault club's world: Storage, hexes of 375, empty sky around the island's fixed hex.
    let (vault, transfer, info) = entered(ClubId(8), WorldKind::VaultClub);
    assert_eq!(vault.scenario_name, "clubworld_storage");
    assert_eq!(transfer.portal_key, "clubworld_storage");
    assert_eq!((info.world_kind, info.unknown_7), (Some(15), Some(60)));
    let scenario = &vault.scenario;
    let shown = (
        scenario.name.as_str(),
        scenario.display.as_str(),
        scenario.mode,
    );
    assert_eq!(shown, ("Storage Club", "$StorageClub", 15));
    assert_eq!(scenario.hex_size, [375.0; 2]);
    let rules: Vec<ZoneRule> = scenario.zones.iter().map(|zone| zone.rule).collect();
    let island = ZoneRule::new(Placement::Fixed, 0, 0);
    assert_eq!(rules, [ZoneRule::new(Placement::Ring, 1, 1), island]);
    assert_eq!(scenario.zones[1].name, "$Objective_StorageClub");
    assert_eq!(vault.spawn, [64, -1, 64]);
}

#[test]
fn the_tutorial_world_lays_out_the_official_tutorials_zones() {
    use libretrv_world::worlds::{TUTORIAL_SPAWN, TierWorld};
    use libretrv_world::zones::{Hex, Placement, ZoneLayout};

    let world = TierWorld::tutorial(1_007_535_458);
    let recipe = world.recipe().unwrap();
    recipe.validate().unwrap();
    let spawn = TUTORIAL_SPAWN.map(|v| v.floor() as i32);
    let definition = WorldDefinition::adventure(wire_world_id(9), &world, &recipe, spawn);
    let message = round_trip(&world_data(&definition));
    let read = crate::reading::parse_world_data(&message).unwrap();
    assert_eq!(read, definition);
    // The official world's names, mode, level and spawn column (OBSERVED, the new-account
    // capture's $Tutorial WORLD_DATA).
    let names = (read.name.as_str(), read.scenario_name.as_str());
    assert_eq!(names, ("$Tutorial", "adventureportal_tutorial"));
    assert_eq!((read.level, read.requirement_level), (0, 0));
    assert_eq!(read.spawn, [64, -1, -64]);
    let scenario = &read.scenario;
    let shown = (scenario.name.as_str(), scenario.display.as_str());
    assert_eq!(shown, ("Adventure World", "$AdventureWorld"));
    assert_eq!((scenario.mode, scenario.ring_random), (0, true));
    let grid = (
        scenario.hex_size,
        scenario.noise_scale,
        scenario.jitter_factor,
    );
    assert_eq!(grid, ([115.0; 2], [300.0; 2], 0.85));
    assert_eq!(
        scenario.loot_tables,
        [
            "LootTable_GlobalDrops",
            "LootTable_Cubits",
            "LootTable_NPCType",
            "LootTable_GlobalHarvesting"
        ]
    );
    let respawn = ("respawn_controller", "respawn_releasable");
    let services: Vec<_> = (scenario.services.iter())
        .map(|(name, kind)| (name.as_str(), kind.as_str()))
        .collect();
    assert_eq!(services, [respawn]);
    // The seven zones in the client's order with their placements and keys.
    let (ring, fixed, weighted) = (Placement::Ring, Placement::Fixed, Placement::Weighted);
    let zones: Vec<_> = (scenario.zones.iter())
        .map(|zone| {
            let key = zone.key.trim_start_matches("adventure/");
            (key, zone.rule.placement, zone.rule.a, zone.rule.b)
        })
        .collect();
    assert_eq!(
        zones,
        [
            ("seaofregret", ring, 6, 100),
            ("startingzone_tutorial", fixed, 0, 0),
            ("highlands_fireflyparty_tutorial", weighted, 10, 6),
            ("highlands_deepforest_tutorial", weighted, 10, 6),
            ("peaceful_tutorial", weighted, 1, 0),
            ("highlands_deepforest_tutorial", weighted, 4, 2),
            ("highlands_fireflyparty_tutorial", weighted, 4, 2),
        ]
    );
    let start = &scenario.zones[1];
    assert_eq!(
        (
            start.dungeon_list.as_str(),
            start.unknown,
            start.layers.len()
        ),
        (
            "biome/gen/target_adventure_start_tutorial",
            Some((1, 1.0)),
            5
        )
    );
    assert!(scenario.zones.iter().all(|zone| zone.level == 0));
    // The client's layout: the start village's hex at the origin, the sea from ring 6.
    let layout = ZoneLayout::new(&read.layout(), read.seed);
    assert_eq!(layout.zone_of(Hex::ORIGIN), Some(1));
    assert!(
        Hex::ORIGIN
            .ring(7)
            .iter()
            .all(|hex| layout.zone_of(*hex) == Some(0))
    );
    // Its assignment leaves the kind and field 6 out, kind 0, as the official one did.
    let info = world_info(&info("10.0.1.12", WorldKind::Tutorial));
    assert_eq!((info.world_kind, info.unknown_6), (None, None));
}

// The world change

#[test]
fn leaving_the_geode_hub_sends_world_transfer_f1_1() {
    // Out of the geode hub to the hub: {0: 3, 1: 1, 3: 10, 4: 10, 6: "hub"} (OBSERVED, the
    // new-account capture); into it field 2 instead, and neither between other worlds.
    let out =
        wire::WorldTransfer::from_raw(&world_transfer(WorldKind::GeodeHub, WorldKind::Hub, "hub"))
            .unwrap();
    assert_eq!(
        (out.unknown_0, out.unknown_1, out.unknown_2),
        (Some(TRANSFER_KIND), Some(TRANSFER_FROM_GEODE_HUB), None)
    );
    assert_eq!(
        (out.from_world_kind, out.to_world_kind),
        (Some(10), Some(10))
    );
    let into = wire::WorldTransfer::from_raw(&world_transfer(
        WorldKind::Adventure,
        WorldKind::GeodeHub,
        GEODE_PORTAL_KEY,
    ))
    .unwrap();
    assert_eq!(
        (into.unknown_1, into.unknown_2),
        (None, Some(TRANSFER_GEODE_HUB))
    );
    let plain = world_transfer(WorldKind::Hub, WorldKind::Adventure, "");
    assert!(plain.field(1).is_none() && plain.field(2).is_none());
}

#[test]
fn a_world_change_takes_the_official_forms() {
    // WORLD_TRANSFER {0: 3, 3: 10, 4: 12, 6: key}, fields 1, 2 and 5 left out (OBSERVED form).
    let transfer = round_trip(&world_transfer(
        WorldKind::Hub,
        WorldKind::Adventure,
        "adventureportal_zonelevel_0",
    ));
    let read = wire::WorldTransfer::from_raw(&transfer).unwrap();
    assert_eq!(read.unknown_0, Some(TRANSFER_KIND));
    assert_eq!(
        (read.from_world_kind, read.to_world_kind),
        (Some(10), Some(12))
    );
    assert_eq!(read.portal_key, "adventureportal_zonelevel_0");
    let numbers: Vec<u32> = transfer.fields.iter().map(|field| field.num).collect();
    assert_eq!(numbers, [0, 3, 4, 6]);
    // Back to the hub.
    let back =
        wire::WorldTransfer::from_raw(&world_transfer(WorldKind::Adventure, WorldKind::Hub, ""))
            .unwrap();
    assert_eq!(
        (back.from_world_kind, back.to_world_kind),
        (Some(12), Some(10))
    );

    // The AS: the old world channel left, then the old say channel left, the new channels
    // joined and the new assignment, each NET_NM with the connection number.
    let new = WorldInfo {
        host: "10.0.0.7".to_owned(),
        port: 21_001,
        world_id: wire_world_id(3),
        kind: WorldKind::Adventure,
        level: None,
    };
    let frames = world_change_notices(7, wire_world_id(1), &new, [false; 2]);
    let inner = |message: &RawMessage| wire::NetNm::from_raw(message).unwrap().inner().unwrap();
    let names: Vec<Vec<String>> = frames
        .iter()
        .map(|frame| {
            frame
                .iter()
                .map(|message| match inner(message) {
                    wire::NetNmInner::NmChannelLeft(left) => format!("left {}", left.channel_name),
                    wire::NetNmInner::ChannelJoin(join) => format!("joined {}", join.channel_name),
                    wire::NetNmInner::NmWorldInfo(info) => format!("world {}", info.address),
                    _ => "other".to_owned(),
                })
                .collect()
        })
        .collect();
    assert_eq!(
        names,
        [
            vec!["left $Channel_World#-80001".to_owned()],
            vec![
                "left $Channel_Say#-80001".to_owned(),
                "joined $Channel_World#-80003".to_owned(),
                "joined $Channel_Say#-80003".to_owned(),
                "world 10.0.0.7:21001".to_owned(),
            ],
        ]
    );
    for message in frames.iter().flatten() {
        assert_eq!(wire::NetNm::from_raw(message).unwrap().unknown_0, Some(7));
    }
    let assignment = parse_world_assignment(&frames[1][3]).unwrap();
    assert_eq!(assignment.world_id, wire_world_id(3));

    // A refusal: NM_WORLD_INFO {0: code}, no address.
    let refused = world_change_refused(7, WORLD_NOT_FOUND);
    let wire::NetNmInner::NmWorldInfo(info) = inner(&round_trip(&refused)) else {
        panic!("not a world assignment");
    };
    assert_eq!(info.unknown_0, Some(5));
    assert!(info.address.is_empty());
    assert_eq!(info.world_id, None);
}

#[test]
fn an_ally_spawns_from_its_npc_prefab_with_its_player_and_a_mobs_stats() {
    use libretrv_entity::Change;
    let data = libretrv_world::data::Data::builtin();
    let health = data.tuning().allies.health;
    let spawn = round_trip(&ally_spawn(
        70_020,
        41,
        "collections/pet/zq_npc",
        [65.0, 85.0, 64.5],
        0.5,
        data.birth_stats(),
        health,
    ));
    assert_eq!(
        &spawn.field(2).unwrap().value.as_bytes().unwrap()[..],
        b"collections/pet/zq_npc"
    );
    let run = spawn.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let overrides = UpdateView::parse(&run).unwrap();
    let wires: Vec<u64> = overrides.wires().collect();
    assert_eq!(wires, [0x2e, 0x0c, 0xd4, 0x0e, 0x02]);
    let component = |wire| overrides.component(wire).unwrap();
    assert_eq!(component(0x0c).field(0), Some(Val::I64(41)));
    assert_eq!(component(0x02).field(22), Some(Val::F64(f64::from(health))));
    // MovementSpeed, which caps its speed, is a mob's.
    let stats = component(0x0e).patch(0, 0).unwrap().entries;
    let speed = data.birth_stats()[&8];
    assert!(
        stats.contains(&(8, Change::Update(Val::F32(speed)))),
        "{stats:?}"
    );
}

/// An ally's pace changes only its MovementSpeed modifiers that change, in the official shapes.
#[test]
fn an_allys_pace_changes_its_modifiers_as_the_official_server_did() {
    use libretrv_world::allies::Pace;
    /// The entries' keys and amounts, the keys removed and the count.
    type Shape = (Vec<(u64, Option<Val>)>, Vec<u64>, u64);
    let slow = walk_slow();
    let patch = |was, pace| -> Option<libretrv_entity::Patch> {
        let message = round_trip(&ally_pace(70_020, was, pace, slow)?);
        let run = message.field(1).unwrap().value.as_bytes().unwrap();
        let view = UpdateView::parse(run).unwrap();
        view.component(wires::STATS).unwrap().patch(0, 1)
    };
    let shape = |was, pace| -> Option<Shape> {
        let patch = patch(was, pace)?;
        let entries = patch.entries.iter().map(|(key, change)| {
            let libretrv_entity::Change::Replace(Val::Obj(entry)) = change else {
                panic!("{change:?}");
            };
            (*key, entry.get(0, 2).cloned())
        });
        Some((entries.collect(), patch.removed, patch.count))
    };
    let matched = Some(Val::F32(70.0));
    let walk = Some(Val::F32(slow));
    assert_eq!(
        shape(Pace::Walk, Pace::Match(7.0)),
        Some((vec![(1, matched.clone())], vec![], 2))
    );
    assert_eq!(
        shape(Pace::Match(7.0), Pace::Walk),
        Some((vec![], vec![1], 1))
    );
    assert_eq!(
        shape(Pace::Walk, Pace::Stand),
        Some((vec![(0, None)], vec![], 1))
    );
    assert_eq!(
        shape(Pace::Match(7.0), Pace::Stand),
        Some((vec![(0, None)], vec![1], 1))
    );
    assert_eq!(
        shape(Pace::Stand, Pace::Match(7.0)),
        Some((vec![(0, walk.clone()), (1, matched)], vec![], 2))
    );
    assert_eq!(
        shape(Pace::Stand, Pace::Walk),
        Some((vec![(0, walk)], vec![], 1))
    );
    assert_eq!(
        shape(Pace::Match(7.0), Pace::Match(8.0)),
        Some((vec![(1, Some(Val::F32(80.0)))], vec![], 2))
    );
    assert_eq!(shape(Pace::Walk, Pace::Walk), None);
    assert_eq!(shape(Pace::Match(7.0), Pace::Match(7.0)), None);
    // Key 1 in full: on MovementSpeed, a Set labelled MatchOwnerSpeed, the ally its source, in the
    // ally's context.
    let set = patch(Pace::Walk, Pace::Match(7.0)).unwrap();
    let [(1, libretrv_entity::Change::Replace(Val::Obj(entry)))] = &set.entries[..] else {
        panic!("{:?}", set.entries);
    };
    assert_eq!(entry.get(0, 0), Some(&Val::Int(8)));
    assert_eq!(
        entry.get(0, 1),
        Some(&Val::Int(libretrv_world::stats::op::SET))
    );
    assert_eq!(
        entry.get(0, 3),
        Some(&Val::Str("MatchOwnerSpeed".to_owned()))
    );
    assert_eq!(entry.get(0, 4), Some(&Val::I64(70_020)));
    assert_eq!(entry.get(0, 5), Some(&Val::Int(51)));
}

#[test]
fn a_dungeons_props_spawn_in_the_official_form() {
    use libretrv_world::dungeon_runs::Prop;
    use libretrv_world::skulls::Stage;
    use libretrv_world::worlds::Biome;
    let data = libretrv_world::data::Data::builtin();
    // A completion portal: its transform alone, as S1's (OBSERVED: `2e 0f 0c 34 <x y z> 1e`).
    let at = [-1752.0f32, 134.0, 341.5];
    let portal = data.prop_prefab(Prop::Completion);
    let portal = round_trip(&prop_spawn(90_001, portal, Prop::Completion, at, 0, None));
    let shown = parse_object_spawn(&portal).unwrap();
    assert_eq!(shown.entity, 90_001);
    assert_eq!(shown.asset_path.as_deref(), Some("portal_questcompleted"));
    assert_eq!(shown.position, Some(at));
    assert_eq!(shown.cell, [-1760, 128, 336]);
    let mut transform = vec![0x2e, 0x0f, 0x0c, 0x34];
    for value in at {
        transform.extend(value.to_le_bytes());
    }
    transform.push(0x1e);
    assert_eq!(shown.overrides, transform.len());
    // The chest: its transform, its biome's tag and its health, 3.0 as S1's (`02 0b e6 02 <f64
    // 3.0> 1e`; its prefab's own is -1, a dead chest the client does not draw).
    let chest = Prop::Chest(Biome::Highlands, libretrv_world::dungeons::KitClass::Lair);
    let asset = data.prop_prefab(chest);
    let chest = round_trip(&prop_spawn(90_002, asset, chest, at, 3, None));
    let field = chest
        .fields
        .iter()
        .find(|field| field.num == 1)
        .and_then(|field| field.value.as_bytes())
        .unwrap()
        .to_vec();
    let view = UpdateView::parse(&field).unwrap();
    let tags = view.component(0xD4).unwrap().field(1);
    assert_eq!(tags, Some(Val::List(vec![Val::Str("highlands".into())])));
    assert_eq!(view.component(0x02).unwrap().field(22), Some(Val::F64(3.0)));
    assert!(view.component(0x166).is_none(), "a chest names no quest");
    let mut health = vec![0x02, 0x0b, 0xe6, 0x02];
    health.extend(3.0f64.to_le_bytes());
    health.push(0x1e);
    assert!(field.windows(health.len()).any(|w| w == health.as_slice()));
    assert_eq!(
        parse_object_spawn(&chest).unwrap().asset_path.as_deref(),
        Some("gameplay/chest_quest_standard_small")
    );
    // A Shadow Tower room's chest and a quest's: their health, and no tags.
    for chest in [Prop::ShadowChest, Prop::QuestChest] {
        let asset = data.prop_prefab(chest);
        let chest = round_trip(&prop_spawn(90_003, asset, chest, at, 3, None));
        let field = chest.fields.iter().find(|field| field.num == 1);
        let field = field.and_then(|field| field.value.as_bytes()).unwrap();
        let view = UpdateView::parse(field).unwrap();
        assert!(view.component(0xD4).is_none());
        assert_eq!(view.component(0x02).unwrap().field(22), Some(Val::F64(3.0)));
        assert!(view.component(0x166).is_none(), "a chest names no quest");
    }
    // A Shadow Tower room's Cursed Skulls: S1's lair's totem (OBSERVED), naming its quest in 0x166
    // s1 f0, the id the client looks up at the Loot key (FACT).
    let (totem_id, quest_id) = (90_004, 90_005);
    let skulls = data.prop_prefab(Prop::Skulls);
    let skulls = prop_spawn(totem_id, skulls, Prop::Skulls, at, 0, Some(quest_id));
    let skulls = round_trip(&skulls);
    let shown = parse_object_spawn(&skulls).unwrap();
    assert_eq!(shown.asset_path.as_deref(), Some("quest_assault_trigger"));
    assert_eq!(shown.position, Some(at));
    let field = skulls.fields.iter().find(|field| field.num == 1);
    let view = UpdateView::parse(field.and_then(|field| field.value.as_bytes()).unwrap()).unwrap();
    let link = view.component(0x166).unwrap().get(1, 0);
    assert_eq!(link, Some(Val::I64(quest_id.cast_signed())));
    // Its quest, whole: kind 0x4E, the official components in their order, its trigger, its cell
    // and its waves, not started (s1 f1 left at the client's -1).
    let [mob, boss] = ["npc/zq_mob", "npc/zq_boss"].map(String::from);
    let waves = [vec![mob; 2], vec![boss]];
    let shown = super::Assaulted {
        name: Some("quest_assault_zq"),
        waves: &waves,
        titan: None,
    };
    let quest = quest_spawn(quest_id, "quest_assault_trigger", [-1752, 134, 341], &shown);
    let quest = round_trip(&quest);
    let fields: Vec<u32> = quest.fields.iter().map(|f| f.num).collect();
    assert_eq!(fields, [0, 1, 3, 4, 5], "no prefab");
    let id = quest.field(0).unwrap().value.as_int();
    assert_eq!(id, Some(i128::from(quest_id)), "the id the totem names");
    let blob = quest.field(1).unwrap().value.as_bytes().unwrap();
    let entity = libretrv_entity::EntityView::parse(blob).unwrap();
    assert_eq!((entity.kind(), entity.id()), (0x4e, quest_id.cast_signed()));
    let wires: Vec<u64> = entity
        .components()
        .iter()
        .map(libretrv_entity::ComponentView::wire)
        .collect();
    assert_eq!(wires, [0x00, 0x2e, 0xc0, 0xee, 0x0c, 0xd4]);
    // Its name in 0xC0 f21, as the official quests carry theirs.
    let name = entity.component(0xc0).unwrap().get(0, 21);
    assert_eq!(name, Some(Val::Str("quest_assault_zq".into())));
    let assault = entity.component(0xee).unwrap();
    let trigger = Some(Val::Str("quest_assault_trigger".into()));
    assert_eq!((assault.get(0, 0), assault.get(1, 1)), (trigger, None));
    assert_eq!(assault.get(0, 2), Some(Val::Ints(vec![-1752, 134, 341])));
    let item = |mob: &&str| Val::Obj(Obj::new().with(0, Val::Str((*mob).into())));
    let wave = |mobs: &[&str]| {
        let mobs = Val::List(mobs.iter().map(item).collect());
        Val::Obj(Obj::new().with(0, mobs))
    };
    let waves = vec![(0, wave(&["npc/zq_mob"; 2])), (1, wave(&["npc/zq_boss"]))];
    assert_eq!(assault.get(1, 0), Some(Val::Map(waves)));
    // Its texts, every official assault's (OBSERVED: 29 of 29 in the Drowned World's map data,
    // 0xEE s1 f7 to f9): the HUD's "Activate the cursed skulls" until its totem starts it.
    let texts = [
        (7, "$Quest_ActivateSkulls"),
        (8, "$Quest_Assault_Active"),
        (9, "$Quest_OutOfRange"),
    ];
    for (num, text) in texts {
        assert_eq!(assault.get(1, num), Some(Val::Str(text.into())), "f{num}");
    }
    // Its first wave: the quest's s1 f1 0, the totem's mask 0 and its sign on; a wipe: -1, which
    // takes the Loot key again, the prefab's mask, 209 (FACT), and the sign off; its end: 0xC0 f12,
    // -1 again.
    let changes = |stage| {
        let frame = quest_change(quest_id, totem_id, &stage, Some(209)).into_iter();
        let entities = frame.map(|update| {
            let run = update.field(1).unwrap().value.as_bytes().unwrap().to_vec();
            (update.field(0).unwrap().value.as_int().unwrap(), run)
        });
        entities.collect::<Vec<_>>()
    };
    let wave = |index| Stage::Wave {
        index,
        mobs: Vec::new(),
    };
    let started = changes(wave(0));
    let ids = (i128::from(quest_id), i128::from(totem_id));
    assert_eq!((started[0].0, started[1].0), ids);
    let field = |run: &[u8], wire, section, num| {
        let update = UpdateView::parse_lenient(run).unwrap();
        update.component(wire).and_then(|c| c.get(section, num))
    };
    assert_eq!(field(&started[0].1, 0xee, 1, 1), Some(Val::Int(0)));
    assert_eq!(field(&started[1].1, 0x0a, 0, 11), Some(Val::Int(0)));
    assert_eq!(field(&started[1].1, 0xce, 0, 2), Some(Val::Bool(true)));
    let next = changes(wave(1));
    assert_eq!(field(&next[0].1, 0xee, 1, 1), Some(Val::Int(1)));
    let waiting = changes(Stage::Waiting);
    assert_eq!(field(&waiting[0].1, 0xee, 1, 1), Some(Val::Int(-1)));
    assert_eq!(field(&waiting[1].1, 0x0a, 0, 11), Some(Val::Int(209)));
    assert_eq!(field(&waiting[1].1, 0xce, 0, 2), Some(Val::Bool(false)));
    let ended = changes(Stage::Ended { granted: None });
    assert_eq!(ended.len(), 1);
    assert_eq!(field(&ended[0].1, 0xc0, 0, 12), Some(Val::Bool(true)));
    assert_eq!(field(&ended[0].1, 0xee, 1, 1), Some(Val::Int(-1)));

    // A floor's vault, as boom's Everdark vault spawned (OBSERVED): its health 1, its
    // sign, and its lock with its keys and f4's members, `ae 04 ae 01 3e 16 00 04 <id> 08 1e 1e`.
    let member = libretrv_world::EntityId(278_607);
    let id = hex(&member.0.to_le_bytes());
    let mut lock = libretrv_world::locks::Lock {
        keys: vec!["item/key/zq_key".into()],
        loot: "item/zq_loot".into(),
        sign: ["$zq_title", "$zq_text"].map(String::from),
        reserved: vec![member],
        ..Default::default()
    };
    let vault = round_trip(&vault_spawn(90_006, "gameplay/zq_vault", at, &lock, &[]));
    let run = vault.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let view = UpdateView::parse(&run).unwrap();
    assert_eq!(view.component(0x02).unwrap().field(22), Some(Val::F64(1.0)));
    let text = |key: &str| Val::List(vec![Val::Str(key.into())]);
    let sign = view.component(0xce).unwrap();
    assert_eq!(
        sign.field(0).zip(sign.field(1)),
        Some((text("$zq_title"), text("$zq_text")))
    );
    let key = Obj::new().with(0, Val::Str("item/key/zq_key".into()));
    let key = Val::Obj(key.with(1, text("item/zq_loot")));
    assert_eq!(
        view.component(0x172).unwrap().field(12),
        Some(Val::List(vec![key]))
    );
    assert!(hex(&run).contains(&format!("ae 04 ae 01 3e 16 00 04 {id} 08 1e 1e")));
    // Opening: f10 as the official answer to the begin. Through: f4 empty, its element still
    // int64 (`3e 06`), and f11 as the official end's.
    let update = |lock: &libretrv_world::locks::Lock, begun: &[f64]| {
        let update = round_trip(&lock_update(90_006, lock, begun));
        hex(update.field(1).unwrap().value.as_bytes().unwrap())
    };
    lock.opening = vec![(member, std::time::Instant::now())];
    let clock = hex(&594.509f64.to_le_bytes());
    let opening = update(&lock, &[594.509]);
    assert!(opening.contains(&format!("be 0a ae 01 00 04 06 {id} 16 {clock} 1e 08")));
    (lock.reserved, lock.opening, lock.opened) = (Vec::new(), Vec::new(), vec![member]);
    let through = update(&lock, &[]);
    assert!(through.contains("ae 04 ae 01 3e 06 "), "{through}");
    assert!(through.contains(&format!("be 0b 16 00 04 {id} 08")));
}

/// A totem's quest goes out in boom's official forms, which the HUD's quest line reads (FACT).
#[test]
fn a_totems_quest_shows_its_region_its_waves_kills_and_end_as_the_official_server_sent_them() {
    use libretrv_world::EntityId;
    use libretrv_world::skulls::Stage;

    let (totem, quest, cell) = (90_004u64, 90_005u64, [-1752, 134, 341]);
    let unnamed = |titan| super::Assaulted {
        name: None,
        waves: &[],
        titan,
    };
    let spawn = round_trip(&quest_spawn(
        quest,
        "quest_assault_trigger",
        cell,
        &unnamed(None),
    ));
    let blob = spawn.field(1).unwrap().value.as_bytes().unwrap();
    let entity = libretrv_entity::EntityView::parse(blob).unwrap();
    let region = entity.component(0xc0).unwrap().get(0, 9);
    let centre = Val::Floats(vec![-1752.0, 134.0, 341.0]);
    let region_of = Obj::new().with(2, Val::Int(2)).with(3, centre);
    assert_eq!(region, Some(Val::Obj(region_of)));
    // A Pinnacle's (OBSERVED 103-463 capture): its floor's text, s1 f2 128, no circle,
    // and a box of its floor's size over the arena, from the floor under the totem up.
    let titan = libretrv_world::tower::FloorQuest {
        text: "$Quest_zq".into(),
        size: [55, 39, 55],
    };
    let spawn = round_trip(&quest_spawn(
        quest,
        "quest_assault_trigger",
        cell,
        &unnamed(Some(&titan)),
    ));
    let blob = spawn.field(1).unwrap().value.as_bytes().unwrap();
    let entity = libretrv_entity::EntityView::parse(blob).unwrap();
    let pinnacle = entity.component(0xee).unwrap();
    let texts = [2, 4, 8].map(|num| pinnacle.get(1, num));
    let text = Some(Val::Str("$Quest_zq".into()));
    assert_eq!(texts, [Some(Val::F32(128.0)), None, text]);
    let corners = [[-1779, 133, 314], [-1724, 172, 369]].map(|cell| Val::Ints(cell.to_vec()));
    let [low, high] = corners;
    let region_of = Obj::new().with(0, low).with(1, high).with(2, Val::Int(5));
    let region = entity.component(0xc0).unwrap().get(0, 9);
    assert_eq!(region, Some(Val::Obj(region_of)));
    // The 0xEE body of the quest's update in the frame of `stage`.
    let assault = |stage: Stage| {
        let run = run_of(&quest_change(quest, totem, &stage, None)[0]);
        let update = UpdateView::parse_lenient(&run).unwrap();
        hex(update.component(0xee).unwrap().body())
    };
    let mobs = vec![(EntityId(0x0102), false), (EntityId(0x0304), false)];
    let start = "1e 10 00 30 00 ce 0b ae 01 02 3e ae 02 00 04 06 02 01 00 00 00 00 00 00 1e 14 06 \
        04 03 00 00 00 00 00 00 1e 08 1e 08 1e";
    let wave = |index| Stage::Wave {
        index,
        mobs: mobs.clone(),
    };
    assert_eq!(assault(wave(0)), start);
    // Wave 1's start: s1 f1 1, its statuses in entry 1 and the map's count 2.
    let next = "1e 10 02 30 00 ce 0b ae 02 12 3e ae 02 00 04 06 02 01 00 00 00 00 00 00 1e 14 06 \
        04 03 00 00 00 00 00 00 1e 08 1e 08 1e";
    assert_eq!(assault(wave(1)), next);
    // The fourth of wave 1's four died: boom's own bytes.
    let killed = Stage::Killed {
        index: 1,
        count: 4,
        places: vec![3],
    };
    let death = "1e ce 0b ae 02 14 3e ae 04 34 10 02 1e 08 1e 08 1e";
    assert_eq!(assault(killed), death);
    let granted = [-1751.5, 134.0, 341.5];
    let ended = Stage::Ended {
        granted: Some(granted),
    };
    let end = quest_change(quest, totem, &ended, None);
    let event = <wire::WorldNetEvent as libretrv_codec::typed::Message>::from_raw(&end[0]).unwrap();
    assert_eq!((event.entity_id, event.event_constant), (quest, Some(96)));
    assert_eq!(event.event_name, "QuestRewardsGranted");
    let params = net_event::parse_params(&event.params.bytes).unwrap();
    assert_eq!(params, [Param::Vec3f(granted)]);
    assert_eq!(end.len(), 2, "then the quest's update");
}

/// The Shadow Colosseum's quest goes in the official invasion form, 0x2DC (OBSERVED c1101b conn
/// 8), in place of the assault's: its spawn names its trigger and cell, its invaders, its golem,
/// three of them, 60 s and its texts, the HUD's "Survive" and the golems' count; its start sets
/// s0 f4 (which hides the skull on the client) and the skull's body and sign; each call its time,
/// each birth an invader added fresh to f10 and each death one removed, a golem's with the count
/// in f16; a wipe s0 f4 -1 and the skull back; its end no trigger cell and s1 f13.
#[test]
fn the_colosseums_quest_is_the_official_invasion_form() {
    use libretrv_world::EntityId;
    use libretrv_world::dungeon_runs::Prop;
    use libretrv_world::invasions::{InvasionChange, InvasionQuest};
    use libretrv_world::kill_quests::{KillQuest, Objective, QuestRole};
    use std::time::Instant;
    let invasion = InvasionQuest {
        others: vec!["npc/zq_boot".into(), "npc/zq_eye".into()],
        golem: "npc/zq_golem".into(),
        golems: 3,
        survive_s: 60,
    };
    let mut quest = KillQuest {
        quest: EntityId(0x0a0b),
        role: QuestRole::Boss,
        name: Some("quest_invasion_zq".into()),
        at: [-1216, 135, 576],
        region: ([-1273, 76, 519], [-1160, 210, 632]),
        objective: Objective::Invasion(invasion),
        chest: Prop::InvasionVault,
        chest_prefab: None,
        record: [-1216, 128, 576],
        portals: Vec::new(),
        traps: Vec::new(),
        ended: false,
    };
    let blob_of = |spawn: &RawMessage| spawn.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let blob = blob_of(&kill_spawn(
        &quest,
        "gameplay/zq_chest",
        "quest_assault_trigger",
    ));
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let spawned = entity.component(0x2dc).unwrap();
    let invader = |prefab: &str| Val::Obj(Obj::new().with(0, Val::Str(prefab.into())));
    let want = [
        ((0, 0), Val::Str("quest_assault_trigger".into())),
        ((0, 2), Val::Ints(vec![-1216, 135, 576])),
        ((0, 4), Val::F64(-1.0)),
        (
            (1, 0),
            Val::List(vec![invader("npc/zq_boot"), invader("npc/zq_eye")]),
        ),
        ((1, 1), Val::F64(60.0)),
        ((1, 3), Val::F32(40.0)),
        ((1, 8), Val::Str("$Quest_Invasion_Active".into())),
        ((1, 11), Val::Bool(true)),
        ((1, 13), Val::Bool(false)),
        ((1, 14), invader("npc/zq_golem")),
        ((1, 15), Val::Int(3)),
        ((1, 16), Val::Int(0)),
        (
            (1, 19),
            Val::Str("$quest_invasion_shadow_targetname".into()),
        ),
    ];
    for ((section, num), value) in want {
        assert_eq!(spawned.get(section, num), Some(value), "s{section} f{num}");
    }
    let base = Instant::now();
    let time = |at: Instant| 500.0 + (at - base).as_secs_f64();
    let change = |change: InvasionChange| {
        let frame = invasion_change((0x0a0b, 0x0c0d), &change, time, Some(209));
        frame.iter().map(run_of).collect::<Vec<_>>()
    };
    let field = |run: &[u8], wire, section, num| {
        let update = UpdateView::parse_lenient(run).unwrap();
        update.component(wire).and_then(|c| c.get(section, num))
    };
    // Its start: the time, the skull's mask copied, the fight on; the skull passing hits, its sign.
    let at = base + Duration::from_millis(1_500);
    let started = change(InvasionChange::Started { at });
    assert_eq!(started.len(), 2);
    assert_eq!(field(&started[0], 0x2dc, 0, 4), Some(Val::F64(501.5)));
    assert_eq!(field(&started[0], 0x2dc, 0, 6), Some(Val::Int(209)));
    assert_eq!(field(&started[0], 0x2dc, 1, 11), Some(Val::Bool(false)));
    assert_eq!(field(&started[1], 0x0a, 0, 11), Some(Val::Int(0)));
    assert_eq!(field(&started[1], 0xce, 0, 2), Some(Val::Bool(true)));
    // A golem's call: both times; another's: f12 alone.
    let golem = change(InvasionChange::Called { at, golem: true });
    assert_eq!(field(&golem[0], 0x2dc, 1, 12), Some(Val::F64(501.5)));
    assert_eq!(field(&golem[0], 0x2dc, 1, 17), Some(Val::F64(501.5)));
    let other = change(InvasionChange::Called { at, golem: false });
    assert_eq!(field(&other[0], 0x2dc, 1, 17), None);
    // A birth, a death and a golem's death, in the official bytes' form.
    let invasion = |change: InvasionChange| {
        let run = run_of(&invasion_change((0x0a0b, 0x0c0d), &change, time, None)[0]);
        let update = UpdateView::parse_lenient(&run).unwrap();
        hex(update.component(0x2dc).unwrap().body())
    };
    let born = InvasionChange::Born {
        invader: EntityId(0x0102),
        prefab: "npc/zq_golem".into(),
    };
    let prefab = hex(b"npc/zq_golem");
    assert_eq!(
        invasion(born),
        format!("1e ce 0a ae 01 a2 20 08 0c {prefab} 1e 08 1e")
    );
    let died = |golems| InvasionChange::Gone {
        invaders: vec![EntityId(0x0102)],
        golems,
    };
    assert_eq!(invasion(died(None)), "1e ce 0a 2e a6 20 08 1e");
    assert_eq!(invasion(died(Some(1))), "1e ce 0a 2e a6 20 08 80 02 02 1e");
    // A wipe: waiting again, the skull back.
    let waiting = change(InvasionChange::Waiting);
    assert_eq!(field(&waiting[0], 0x2dc, 0, 4), Some(Val::F64(-1.0)));
    assert_eq!(field(&waiting[0], 0x2dc, 1, 11), Some(Val::Bool(true)));
    assert_eq!(field(&waiting[0], 0x2dc, 1, 16), Some(Val::Int(0)));
    assert_eq!(field(&waiting[1], 0x0a, 0, 11), Some(Val::Int(209)));
    assert_eq!(field(&waiting[1], 0xce, 0, 2), Some(Val::Bool(false)));
    // Its end: no trigger cell, s1 f13; an ended quest's spawn the same.
    let end = kill_end(&quest, [-1215.5, 135.0, 575.5]);
    let none = Some(Val::Ints(vec![i64::from(i32::MAX); 3]));
    assert_eq!(field(&run_of(&end[1]), 0x2dc, 0, 2), none);
    assert_eq!(field(&run_of(&end[1]), 0x2dc, 1, 13), Some(Val::Bool(true)));
    quest.ended = true;
    let blob = blob_of(&kill_spawn(
        &quest,
        "gameplay/zq_chest",
        "quest_assault_trigger",
    ));
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let ended = entity.component(0x2dc).unwrap();
    assert_eq!(
        (ended.get(0, 2), ended.get(1, 13)),
        (none, Some(Val::Bool(true)))
    );
}

/// G27: a lair's swarm quest goes in the official form (OBSERVED DW, every swarm controller's
/// spawn): 0x2AC in place of 0xC2, section 0 its totem's prefab and cell, section 1 its mob, its
/// 30/10/10, radius, circle, texts, out of range and count 0, then its tag `swarmer`. Its change
/// (INFERRED) lists an entry per mob alive in s1 f4, f7 false while it runs and its count in f13,
/// the totem passing hits with its sign on, and a wipe empties them and arms the totem; its end
/// (G5's frame) leaves no trigger cell, no mob alive and its count at its kills, the client's own
/// test of the end; an ended quest's spawn the same.
#[test]
fn a_swarm_quest_is_the_official_form_and_ends_at_its_kills() {
    use libretrv_world::EntityId;
    use libretrv_world::dungeon_runs::Prop;
    use libretrv_world::dungeons::KitClass;
    use libretrv_world::kill_quests::{KillQuest, Objective, QuestRole};
    use libretrv_world::skulls::Stage;
    use libretrv_world::world_quests::Swarm;
    use libretrv_world::worlds::Biome;
    let swarm = Swarm {
        quest: "quest_swarm_zq".into(),
        mob: "biped_zq".into(),
        kills: 30,
        live: 10,
        call: 10,
    };
    let at = [-797, 77, 1505];
    let mut quest = KillQuest {
        quest: EntityId(0x0a0b),
        role: QuestRole::Lair,
        name: Some(swarm.quest.clone()),
        at,
        region: ([-816, 76, 1488], [-780, 131, 1522]),
        objective: Objective::Swarm(swarm),
        chest: Prop::Chest(Biome::FloodIsles, KitClass::Lair),
        chest_prefab: None,
        record: at,
        portals: Vec::new(),
        traps: Vec::new(),
        ended: false,
    };
    let blob_of = |quest: &KillQuest| {
        let spawn = kill_spawn(quest, "gameplay/zq_chest", "quest_assault_trigger");
        spawn.field(1).unwrap().value.as_bytes().unwrap().to_vec()
    };
    let blob = blob_of(&quest);
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    assert!(entity.component(0xc2).is_none() && entity.component(0xee).is_none());
    let body = entity.component(0x2ac).unwrap();
    let text = |text: &str| Val::Str(text.into());
    let want = [
        ((0, 0), text("quest_assault_trigger")),
        ((0, 2), Val::Ints(at.map(i64::from).to_vec())),
        ((0, 4), Val::F64(-1.0)),
        ((0, 7), Val::F64(-1.0)),
        ((1, 0), text("npc/biped_zq")),
        ((1, 1), Val::Int(30)),
        ((1, 2), Val::Int(10)),
        ((1, 3), Val::Int(10)),
        ((1, 5), Val::F32(18.0)),
        (
            (1, 6),
            text("Particles/gameplay_quest_assault_radius_lrg_01.pkfx"),
        ),
        ((1, 7), Val::Bool(true)),
        ((1, 10), text("$Quest_ActivateSkulls")),
        ((1, 11), text("$Quest_AssaultDescription")),
        ((1, 12), text("$Quest_OutOfRange")),
        ((1, 13), Val::Int(0)),
    ];
    for ((section, num), value) in want {
        assert_eq!(body.get(section, num), Some(value), "s{section} f{num}");
    }
    let tags = entity.component(0xd4).unwrap().get(0, 0);
    assert_eq!(tags, Some(Val::List(vec![text("swarmer")])));
    // Its change: the mobs alive, in range, its count; the totem passing hits, its sign on.
    let field = |run: &[u8], wire, section, num| {
        let update = UpdateView::parse_lenient(run).unwrap();
        update.component(wire).and_then(|c| c.get(section, num))
    };
    let change = |live: usize, killed, running| {
        let live = vec![EntityId(0x0102); live];
        let stage = Stage::Swarm {
            live,
            killed,
            running,
        };
        let frame = quest_change(0x0a0b, 0x0a0c, &stage, Some(209));
        frame.iter().map(run_of).collect::<Vec<_>>()
    };
    let running = change(4, 12, true);
    let alive = field(&running[0], 0x2ac, 1, 4);
    assert!(
        matches!(&alive, Some(Val::List(mobs)) if mobs.len() == 4),
        "{alive:?}"
    );
    assert_eq!(field(&running[0], 0x2ac, 1, 7), Some(Val::Bool(false)));
    assert_eq!(field(&running[0], 0x2ac, 1, 13), Some(Val::Int(12)));
    assert_eq!(field(&running[1], 0x0a, 0, 11), Some(Val::Int(0)));
    assert_eq!(field(&running[1], 0xce, 0, 2), Some(Val::Bool(true)));
    let waiting = change(0, 0, false);
    assert_eq!(field(&waiting[0], 0x2ac, 1, 4), Some(Val::List(Vec::new())));
    assert_eq!(field(&waiting[0], 0x2ac, 1, 13), Some(Val::Int(0)));
    assert_eq!(field(&waiting[1], 0x0a, 0, 11), Some(Val::Int(209)));
    assert_eq!(field(&waiting[1], 0xce, 0, 2), Some(Val::Bool(false)));
    // Its end in G5's frame: the rewards, then no trigger cell, none alive, its count at 30.
    let end = kill_end(&quest, [-796.5, 77.0, 1504.5]);
    let event = <wire::WorldNetEvent as libretrv_codec::typed::Message>::from_raw(&end[0]).unwrap();
    assert_eq!(event.event_name, "QuestRewardsGranted");
    let none = Some(Val::Ints(vec![i64::from(i32::MAX); 3]));
    let run = run_of(&end[1]);
    assert_eq!(field(&run, 0xc0, 0, 12), Some(Val::Bool(true)));
    assert_eq!(field(&run, 0x2ac, 0, 2), none);
    assert_eq!(field(&run, 0x2ac, 1, 4), Some(Val::List(Vec::new())));
    assert_eq!(field(&run, 0x2ac, 1, 13), Some(Val::Int(30)));
    quest.ended = true;
    let blob = blob_of(&quest);
    let ended = libretrv_entity::EntityView::parse(&blob).unwrap();
    let ended = ended.component(0x2ac).unwrap();
    assert_eq!(
        (ended.get(0, 2), ended.get(1, 13)),
        (none, Some(Val::Int(30)))
    );
}

#[test]
fn the_zone_state_is_the_official_form() {
    use libretrv_world::explored::Region;
    let mut mask = [0u8; 32];
    mask[30] = 0x81;
    let message = zone_state(&[Region {
        origin: [1024, 0],
        mask,
    }]);
    let bytes = message.encode().unwrap();
    // `1f 01`, a list of one; `17 <0x0A39720B>` the element, `17 <0x07EFB5D8> 03 80 08 0f` its
    // corner (x 1024, z left out), `0e 20 <32 bytes>` its mask, `0f` its end (OBSERVED form).
    let mut expected = vec![0x1f, 0x01, 0x17, 0x8b, 0xe4, 0xe5, 0x51];
    expected.extend([
        0x17, 0xd8, 0xeb, 0xbe, 0x3f, 0x03, 0x80, 0x08, 0x0f, 0x0e, 0x20,
    ]);
    expected.extend(mask);
    expected.push(0x0f);
    let at = bytes
        .windows(4)
        .position(|w| w == [0xa2, 0x37, 0x78, 0x08])
        .unwrap();
    assert_eq!(&bytes[at + 4..at + 4 + expected.len()], expected.as_slice());
}

/// A mob's bullet as trvd's own mob form wrote it before trvd
/// generalised it to players' bullets: the whole message.
const MOB_BULLET: &str = "9c 00 00 00 70 a1 31 0c 03 fa a2 04 0e 59 2e 2f 0c 34 00 00 85 42 66 66 ab \
    42 00 00 60 c0 1c 34 00 00 d8 41 66 66 66 bf 00 00 10 42 6c 44 00 00 00 00 6d 4e 97 3e 00 00 \
    00 00 ef 90 74 3f 1e ae 01 0b 14 00 20 97 43 24 00 00 80 3f 1e 0c 13 06 70 11 01 00 00 00 00 \
    00 16 02 00 00 00 00 00 00 00 1e 28 03 00 02 1e 16 22 61 62 69 6c 69 74 69 65 73 2f 6e 70 63 \
    2f 66 69 72 65 66 6c 79 5f 73 68 6f 6f 74 5f 62 75 6c 6c 65 74 1b 40 23 50 2a 1f 33 f0 a2 04 \
    3b 81 87 a3 df a8 b2 da cf 47 0f";

#[test]
fn a_mobs_bullet_keeps_its_bytes() {
    let (bullet, life) = firefly_shot();
    // Bullet 70,010's number of its own (libretrv-world's).
    let spawn = bullet_spawn_of(&BulletSpawn {
        bullet: 70_010,
        owner: 70_000,
        team: MOB_TEAM,
        draw: 5_160_959_776_123_306_881,
        path: &bullet,
        origin: [66.5, 85.7, -3.5],
        velocity: [27.0, -0.9, 36.0],
        gravity: None,
        yaw: 0.6,
        pitch: None,
        world_time: 302.25,
        lifetime: life,
        mask: None,
        returner: None,
        unclaimed: false,
    });
    let expected: String = MOB_BULLET.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(hex(&spawn.encode().unwrap()), expected);
}

#[test]
fn a_players_bullet_names_its_owner_its_draw_and_team_1() {
    // A made-up shot of player 70,000: a draw above i64::MAX, as half the official ones were.
    let shot = BulletSpawn {
        bullet: 70_020,
        owner: 70_000,
        team: PLAYER_TEAM,
        draw: 0xF123_4567_89AB_CDEF,
        path: "abilities/zq/made_up_bullet",
        origin: [66.5, 86.25, -3.5],
        velocity: [0.0, 0.0, 170.0],
        gravity: None,
        yaw: 0.25,
        pitch: None,
        world_time: 4100.5,
        lifetime: Duration::from_millis(170),
        mask: None,
        returner: None,
        unclaimed: false,
    };
    let spawn = round_trip(&bullet_spawn_of(&shot));
    assert_eq!(spawn.type_id, wire::WorldSpawnEntity::TYPE_ID);
    let numbers: Vec<u32> = spawn.fields.iter().map(|field| field.num).collect();
    assert_eq!(numbers, [0, 1, 2, 3, 4, 5, 6, 7]);
    let typed = wire::WorldSpawnEntity::from_raw(&spawn).unwrap();
    assert_eq!(typed.owner_entity_id, Some(70_000));
    // Field 7 by the value rule: the draw's eight bytes as the schema's int64, here a zigzag.
    assert_eq!(spawn.field(7).unwrap().wire, 2);
    assert_eq!(typed.unknown_7, Some(0xF123_4567_89AB_CDEF_u64 as i64));
    let run = spawn.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let overrides = UpdateView::parse(&run).unwrap();
    assert_eq!(
        overrides.wires().collect::<Vec<_>>(),
        [0x2e, 0xae, 0x0c, 0x28]
    );
    let component = |wire| overrides.component(wire).unwrap();
    assert_eq!(component(0x2e).fields(0), [0, 1, 6]);
    assert_eq!(
        component(0x2e).field(0),
        Some(Val::Floats(vec![66.5, 86.25, -3.5]))
    );
    assert_eq!(
        (component(0xae).field(1), component(0xae).field(2)),
        (Some(Val::F32(4100.5)), Some(Val::F32(0.17)))
    );
    assert_eq!(
        (component(0x0c).field(0), component(0x0c).field(1)),
        (Some(Val::I64(70_000)), Some(Val::I64(1)))
    );
    assert_eq!(component(0x28).field(0), Some(Val::Bool(true)));
    // A draw below i64::MAX goes as a plain varint, as the mob's number does.
    let low = bullet_spawn_of(&BulletSpawn {
        draw: 12_345,
        ..shot
    });
    assert_eq!(low.field(7).unwrap().value, RawValue::Varint(12_345));
}

#[test]
fn a_returners_spawn_holds_0x22a_with_its_turn_and_its_turn_tells_one_update_and_no_velocity() {
    let spawn = round_trip(&bullet_spawn_of(&BulletSpawn {
        bullet: 70_021,
        owner: 70_000,
        team: PLAYER_TEAM,
        draw: 12_345,
        path: "abilities/zq/made_up_returner",
        origin: [66.5, 86.25, -3.5],
        velocity: [0.0, 0.0, 7.0],
        gravity: None,
        yaw: 0.25,
        pitch: None,
        world_time: 4100.5,
        lifetime: Duration::from_millis(4200),
        mask: None,
        returner: Some(libretrv_world::ability_entities::ReturnerSpawn {
            pierce: 0x40E,
            turns_on: 0x40F,
            start: [66.5, 86.25, -3.5],
        }),
        unclaimed: false,
    }));
    let run = spawn.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let overrides = UpdateView::parse(&run).unwrap();
    assert_eq!(
        overrides.wires().collect::<Vec<_>>(),
        [0x2e, wires::RETURNER, 0x0c, 0x28]
    );
    let returner = overrides.component(wires::RETURNER).unwrap();
    assert_eq!(returner.fields(0), [1, 2, 7, 11]);
    assert_eq!(returner.get(0, 2), Some(Val::F32(4.2)));
    assert_eq!(returner.get(0, 7), Some(Val::Int(0x40E)));
    assert_eq!(returner.get(0, 11), Some(Val::Int(0x40F)));
    assert_eq!(
        returner.get(1, 2),
        Some(Val::Floats(vec![66.5, 86.25, -3.5]))
    );
    let hit = |flat| libretrv_content::tables::DamageInfo {
        flat,
        ..libretrv_content::tables::DamageInfo::DEFAULT
    };
    let run = |from, to| {
        let update = round_trip(&bullet_turned(70_021, -2, &hit(from), &hit(to)));
        let update = wire::WorldEntityUpdate::from_raw(&update).unwrap();
        update.state.to_vec()
    };
    let told = run(50, 20);
    let view = UpdateView::parse(&told).unwrap();
    assert_eq!(view.wires().collect::<Vec<_>>(), [wires::RETURNER]);
    let turned = view.component(wires::RETURNER).unwrap();
    assert_eq!(turned.fields(0), [3, 4, 7]);
    assert_eq!(turned.get(0, 7), Some(Val::Int(-2)));
    assert_eq!(
        turned.get(0, 3),
        Some(Val::Obj(Obj::new().with(32, Val::I64(20))))
    );
    // Hits alike: no f3.
    let told = run(0, 0);
    let view = UpdateView::parse(&told).unwrap();
    assert_eq!(view.component(wires::RETURNER).unwrap().fields(0), [4, 7]);
}

/// 0xA6 f15's element is written in the form a store catalog's limits map holds in the hub entry
/// (OBSERVED, the Celestial's `NPCStoreCatalog` f1, forms only:
/// `fe 01 ae 0d 00 00 (01 <len> <key> 00 <zigzag limit> 1e)×13 04 00`). This is a synthetic copy
/// of that form for one key, under f15's own field key.
#[test]
fn npc_purchase_counts_write_the_catalog_limits_form() {
    let key = b"purchase_nodes_free";
    // f15, a string map (kind 7): (15 << 7) | (7 << 4) | 0xE; one object element (kind 2).
    let mut form = vec![0xfe, 0x0f, 0xae, 0x01, 0x00, 0x00, 0x01, key.len() as u8];
    form.extend_from_slice(key);
    // `{0: 1}`: field 0 on wire 0, zigzag 1, the object's end; then the map's end.
    form.extend_from_slice(&[0x00, 0x02, OBJECT_END, 0x04, 0x00]);
    let counts = [("purchase_nodes_free".to_owned(), 1)].into();
    let mut body = Body::new(STORE_COMPONENT).unwrap();
    body.set(NPC_PURCHASES_FIELD, npc_purchase_counts(&counts))
        .unwrap();
    form.push(OBJECT_END);
    assert_eq!(body.encode(), form);
    // The update reads back as the same counts.
    let update = round_trip(&npc_purchases_update(41, &counts).unwrap());
    let update = wire::WorldEntityUpdate::from_raw(&update).unwrap();
    let state = update.state.to_vec();
    let view = UpdateView::parse(&state).unwrap();
    let store = view.component(STORE_COMPONENT).unwrap();
    let element = Val::Obj(Obj::new().with(0, Val::Int(1)));
    assert_eq!(
        store.get(0, NPC_PURCHASES_FIELD),
        Some(Val::StrMap(vec![("purchase_nodes_free".into(), element)]))
    );
}

/// A Dark Heart's quest spawns whole in the official order of its components, a refuge's with
/// its portals; its start sets its 0x1EE s0 f4 and its trigger's sign, its end grants its rewards
/// and sets the flags; a prism is born turned with its zone's tag, its health 1 and its lifetime.
#[test]
fn a_dark_hearts_quest_and_prisms_spawn_in_the_official_form() {
    use libretrv_world::dark_hearts::HeartQuest;
    let quest = HeartQuest {
        quest: libretrv_world::EntityId(90_010),
        trigger: libretrv_world::EntityId(90_009),
        at: [220, 121, -35],
        region: ([210, 97, -50], [240, 188, -20]),
        prisms: vec![([229, 138, -35], 0), ([221, 138, -35], 3)],
        portals: vec![[213, 181, -47], [237, 181, -47]],
    };
    let entity_of =
        |message: &RawMessage| message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    for portals in [true, false] {
        let quest = HeartQuest {
            portals: if portals {
                quest.portals.clone()
            } else {
                Vec::new()
            },
            ..quest.clone()
        };
        let spawn = round_trip(&heart_spawn(
            &quest,
            "quest_spawn_trigger_radiant",
            "gameplay/radiantprism",
            45.0,
        ));
        let blob = entity_of(&spawn);
        let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
        assert_eq!((entity.kind(), entity.id()), (0x4e, 90_010));
        let wires: Vec<u64> = (entity.components().iter())
            .map(libretrv_entity::ComponentView::wire)
            .collect();
        let mut wanted = vec![0x00, 0x2e, 0xc0, 0x1ee, 0x0c, 0xd4, 0x180, 0x266, 0x1a8];
        wanted.extend(portals.then_some(0x17e));
        assert_eq!(wires, wanted);
        let spawned = entity.component(0x1ee).unwrap();
        let cells = Val::List(vec![
            Val::Ints(vec![229, 138, -35]),
            Val::Ints(vec![221, 138, -35]),
        ]);
        assert_eq!(spawned.get(1, 3), Some(cells));
        assert_eq!(
            spawned.get(1, 4),
            Some(Val::List(vec![Val::Int(0), Val::Int(3)]))
        );
        assert_eq!(spawned.get(1, 2), Some(Val::F64(45.0)));
        let ended = heart_change(
            90_010,
            90_009,
            (None, true),
            Some((Some([220.5, 121.0, -35.5]), portals)),
        );
        assert_eq!(ended.len(), 2, "the rewards, then the flags");
        let flags = entity_of(&round_trip(&ended[1]));
        let flags = UpdateView::parse(&flags).unwrap();
        assert_eq!(flags.component(0x17e).is_some(), portals);
        assert_eq!(
            flags.component(0x180).unwrap().field(1),
            Some(Val::Bool(true))
        );
    }
    // A player who comes after the end sees the trigger as those present saw it.
    let late = heart_change(90_010, 90_009, (None, true), Some((None, false)));
    assert_eq!(late.len(), 2, "the flags, then the trigger");
    let started = heart_change(90_010, 90_009, (Some(117.16), true), None);
    let quest_run = entity_of(&round_trip(&started[0]));
    let quest_run = UpdateView::parse(&quest_run).unwrap();
    assert_eq!(
        quest_run.component(0x1ee).unwrap().get(0, 4),
        Some(Val::F64(117.16))
    );
    let trigger_run = entity_of(&round_trip(&started[1]));
    let trigger_run = UpdateView::parse(&trigger_run).unwrap();
    assert_eq!(
        trigger_run.component(0xce).unwrap().field(2),
        Some(Val::Bool(true))
    );
    assert_eq!(
        trigger_run.component(0x0a).unwrap().field(11),
        Some(Val::Int(0))
    );

    let at = [229.5f32, 138.0, -34.5];
    let prism = round_trip(&prism_spawn(
        90_011,
        "gameplay/radiantprism",
        at,
        std::f32::consts::PI,
    ));
    let shown = parse_object_spawn(&prism).unwrap();
    assert_eq!(shown.asset_path.as_deref(), Some("gameplay/radiantprism"));
    let view = entity_of(&prism);
    let view = UpdateView::parse(&view).unwrap();
    let wires: Vec<u64> = view.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x2e, 0xd4, 0x02]);
    let tags = view.component(0xd4).unwrap().field(1);
    assert_eq!(tags, Some(Val::List(vec![Val::Str("radiant".into())])));
    assert_eq!(view.component(0x02).unwrap().field(22), Some(Val::F64(1.0)));
    let life = entity_of(&round_trip(&prism_lifetime(90_011, 45.0)));
    let life = UpdateView::parse(&life).unwrap();
    assert_eq!(
        life.component(0x142).unwrap().field(0),
        Some(Val::F64(45.0))
    );
}

/// A run's world data names its Pinnacle's pad by its floor's zone, the rest of the run the Shadow
/// Dungeon, as the client finds a position's zone, with one to five rooms before it, on hexes no
/// deeper than twice their width; the Pinnacle's zone has the official biome, music and its
/// floor's lighting; a run of a Pinnacle alone is its zone throughout, and the Daughter's floor
/// names the Altar of the Moon, lit `lunar`.
#[test]
fn the_pinnacles_world_data_names_its_zone() {
    use libretrv_world::pads::PAD;
    use libretrv_world::tower::{PINNACLE_LIGHTING, PINNACLE_ZONE, PinnacleZone, TowerData};
    use libretrv_world::worlds::ZoneLevel;
    use libretrv_world::zones::ZoneLayout;

    let level = ZoneLevel::new(8);
    let at = |pad, name: &str| PinnacleZone {
        pad,
        name: name.to_owned(),
        lighting: PINNACLE_LIGHTING.to_owned(),
    };
    // Runs of one to five rooms before their Pinnacle.
    for last in 1..=5 {
        let pinnacle = at(last, PINNACLE_ZONE);
        let run = WorldDefinition::tower(-81_000, WorldKind::Run, [16, 16], level, Some(&pinnacle));
        let run = run.unwrap();
        let zone = &run.scenario.zones[1];
        assert_eq!(
            (
                zone.biome.as_str(),
                zone.music.as_str(),
                zone.lighting.as_str()
            ),
            (PINNACLE_BIOME, PINNACLE_MUSIC, PINNACLE_LIGHTING)
        );
        assert!(run.scenario.zones[0].music.is_empty());
        let message = round_trip(&world_data(&run));
        let read = crate::reading::parse_world_data(&message).unwrap();
        assert_eq!(read, run);
        let [wide, deep] = read.scenario.hex_size;
        assert!(wide <= deep && deep <= 2.0 * wide, "{wide} x {deep}");
        let layout = ZoneLayout::new(&read.layout(), read.seed);
        let named = |x: i32, z: i32| {
            let at = layout.warped_zone_at(x as f32, z as f32).unwrap();
            read.scenario.zones[at].name.as_str()
        };
        // Each pad's middle and its corners, 8 blocks in.
        for pad in 0..=last as i32 {
            let (low, high) = (pad * PAD + 8, (pad + 1) * PAD - 8);
            let wanted = if pad == last as i32 {
                PINNACLE_ZONE
            } else {
                RUN_SCENARIO.1
            };
            for (x, z) in [(low, 8), (low, PAD - 8), (high, 8), (high, PAD - 8)] {
                assert_eq!(named(x, z), wanted, "pad {pad} of {last} at ({x}, {z})");
            }
            assert_eq!(named((low + high) / 2, PAD / 2), wanted);
        }
        assert_eq!(
            read.scenario.zones.iter().map(|zone| zone.level).max(),
            Some(8)
        );
    }

    let alone = at(0, "$Zq");
    let alone = WorldDefinition::tower(-81_000, WorldKind::Run, [16, 16], level, Some(&alone));
    let alone = alone.unwrap();
    assert_eq!(alone.scenario.zones[0].name, "$Zq");
    assert_eq!(alone.scenario.zones[0].music, PINNACLE_MUSIC);
    let daughter = TowerData::builtin()
        .floors
        .iter()
        .find(|f| f.titan.ends_with("luna"))
        .unwrap();
    assert_eq!(daughter.zone, "$Objective_AltaroftheMoon");
    assert_eq!(daughter.lighting, "prefabs/zonelighting/lunar");
}
