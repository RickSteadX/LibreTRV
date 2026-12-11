use super::*;
use libretrv_codec::wire::{Writer, zigzag_encode};

use libretrv_codec::{RawField, RawValue};

use crate::protocol::{
    CLASS_COMPONENT, EQUIPMENT_COMPONENT, MobState, ON_FOOT, TRANSFORM_COMPONENT, WINGS_KIND,
    WINGS_SLOT, cell_origin, entity_update, mob_motion_component, mob_state, object_activation,
    object_spawn, player_full_data_of, player_removed, transform_update, yaw_quaternion,
};

// Two of the fixtures of protocol's tests, the same bytes: OBSERVED forms of the official server
// already in the repository (s8-mob-motion section 3.3), not goldens.

/// 0x0E field 1: modifier 0 added, the `npcmovement` slow (×0.3 on stat 8).
const SLOW_ON: [u8; 41] = [
    0xce, 0x01, 0xae, 0x01, 0x02, 0x00, 0x10, 0x10, 0x08, 0x24, 0x9a, 0x99, 0x99, 0x3e, 0x38, 0x0b,
    b'n', b'p', b'c', b'm', b'o', b'v', b'e', b'm', b'e', b'n', b't', 0x46, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0x50, 0x66, 0x1e, 0x08, 0x1e,
];
/// 0x76: the state key (zigzag) in section 0, idle, and an empty patch of the states' entries in
/// section 1.
const AI_IDLE: [u8; 4] = [0x00, 0x02, 0x1e, 0x1e];

fn round_trip(message: &RawMessage) -> RawMessage {
    RawMessage::parse_hinted(message.encode().unwrap(), &wire::HINTS).unwrap()
}

/// `[uleb type][uleb body length][body]`, the builders' earlier framing of a component.
fn framed_as_before(kind: u64, body: &[u8]) -> Vec<u8> {
    let mut out = Writer::with_capacity(body.len() + 4);
    out.varint(kind).length_delimited(body);
    out.into_vec()
}

#[test]
fn class_updates_read_in_the_official_form_and_beside_the_ability_bar() {
    // `20 <zigzag 6>`: the official form of field 2 (wire type 0, zigzag value), after
    // another component, as a class switch's update has the ability bar first.
    let mut components = vec![0x10, 0x03, 0x00, 0x01, 0x1e];
    components.extend([0x14, 0x05, 0x20, 0x0c, 0x60, 0x04, 0x1e]);
    let update = RawMessage {
        type_id: wire::WorldEntityUpdate::TYPE_ID,
        fields: vec![
            RawField::new(0, RawValue::Varint(77)),
            RawField::bytes(1, components),
        ],
    };
    assert_eq!(parse_class_update(&update), Some((77, 6)));
}

#[test]
fn class_updates_carry_the_active_class_in_component_0x14() {
    // s1-gameplay-messages section 12.3: active_class_id = unzig(0x14.f2), `20 <zigzag>` in
    // the official form.
    let update = round_trip(&entity_update(
        70_000,
        &[vec![0x14, 0x03, 0x20, 0x16, 0x1e]],
    ));
    assert_eq!(update.type_id, wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(update.field(0).unwrap().wire, 3);
    assert_eq!(parse_class_update(&update), Some((70_000, 11)));
    assert_eq!(
        parse_class_update(&transform_update(1, [0.0; 3], None, None)),
        None
    );
    assert_eq!(parse_transform_update(&update), None);
    let bad: [&[u8]; 3] = [
        &[0x14, 0x03, 0x12, 0x0e, 0x1e],
        &[0x14, 0x02, 0x22, 0x0e],
        &[0x2e, 0x01, 0x1e],
    ];
    for bytes in bad {
        let update = entity_update(70_000, &[bytes.to_vec()]);
        assert_eq!(parse_class_update(&update), None, "{bytes:?}");
        assert_eq!(parse_own_class_update(&update), None, "{bytes:?}");
    }
    // Field 2 as trvd wrote it before it followed the official form, `22 <zigzag>`, and
    // after field 0's vector, as libretrv-entity's Body writes the built player's class
    // progression (`content::built`).
    let old = entity_update(70_000, &[vec![0x14, 0x03, 0x22, 0x0e, 0x1e]]);
    assert_eq!(parse_class_update(&old), Some((70_000, 7)));
    assert_eq!(parse_own_class_update(&old), Some((70_000, 7, None)));
    let mut progress = libretrv_entity::Body::new(wires::CLASS).unwrap();
    progress
        .set(0, Val::List(vec![Val::Int(1); 18]))
        .unwrap()
        .set(2, Val::Int(11))
        .unwrap();
    let built = entity_update(
        70_000,
        &[framed_as_before(CLASS_COMPONENT, &progress.encode())],
    );
    assert_eq!(parse_class_update(&built), Some((70_000, 11)));
    assert_eq!(parse_own_class_update(&built), Some((70_000, 11, None)));
}

#[test]
fn parsers_accept_the_official_delta_forms() {
    // The forms the official server sent, as docs/research quotes them byte for byte
    // (OBSERVED), with made-up values. Each parser reads its fields wherever the body holds
    // them, and none takes another's form.
    let le = |values: &[f32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let update = |components: &[Vec<u8>]| round_trip(&entity_update(70_000, components));
    let (p, v, q) = (
        [66.5f32, 87.0, 3.5],
        [0.5f32, 0.0, -1.25],
        yaw_quaternion(1.25),
    );
    let turned = |yaw: Option<f32>| yaw.is_some_and(|yaw| (yaw - 1.25).abs() < 1e-5);

    // 0x2E as moving and turning mobs got it (s8-mob-motion section 3.2): position, velocity
    // and rotation (49 B), the rotation alone (21 B), the position or the velocity alone
    // (17 B), both (31 B), the velocity and the rotation (35 B).
    let moving = [
        &[0x2e, 0x2f, 0x0c, 0x34][..],
        &le(&p),
        &[0x1c, 0x34],
        &le(&v),
        &[0x6c, 0x44],
        &le(&q),
        &[0x1e],
    ]
    .concat();
    let turn = [&[0x2e, 0x13, 0x6c, 0x44][..], &le(&q), &[0x1e]].concat();
    let at = [&[0x2e, 0x0f, 0x0c, 0x34][..], &le(&p), &[0x1e]].concat();
    let drift = [&[0x2e, 0x0f, 0x1c, 0x34][..], &le(&v), &[0x1e]].concat();
    let walk = [
        &[0x2e, 0x1d, 0x0c, 0x34][..],
        &le(&p),
        &[0x1c, 0x34],
        &le(&v),
        &[0x1e],
    ]
    .concat();
    let veer = [
        &[0x2e, 0x21, 0x1c, 0x34][..],
        &le(&v),
        &[0x6c, 0x44],
        &le(&q),
        &[0x1e],
    ]
    .concat();
    let read = |run: &Vec<u8>| {
        let message = update(std::slice::from_ref(run));
        (
            run.len(),
            parse_transform_update(&message),
            parse_mob_position(&message),
            turned(parse_transform_yaw(run)),
        )
    };
    assert_eq!(
        read(&moving),
        (49, Some((70_000, p, Some(v))), Some((70_000, p, v)), true)
    );
    assert_eq!(read(&turn), (21, None, None, true));
    assert_eq!(read(&at), (17, Some((70_000, p, None)), None, false));
    assert_eq!(read(&drift), (17, None, None, false));
    assert_eq!(read(&walk), (31, Some((70_000, p, Some(v))), None, false));
    assert_eq!(read(&veer), (35, None, None, true));

    // A whole transform as entities hold it (form B, s7-spawn-and-chat section 3.4, 59 B: f0,
    // f1, f3 −29, f4 0.6, f5 true, f6): in another player's entity beside a stranger's class
    // component (f2 and f6, protocol-map/entities.md section 2), and leading an update.
    let whole = [
        &[0x0c, 0x34][..],
        &le(&p),
        &[0x1c, 0x34],
        &le(&v),
        &[0x34],
        &le(&[-29.0]),
        &[0x44],
        &le(&[0.6]),
        &[0x50, 0x02, 0x6c, 0x44],
        &le(&q),
        &[0x1e],
    ]
    .concat();
    assert_eq!(whole.len(), 59);
    let mut entity = libretrv_entity::EntityBuilder::new(0x00, 42);
    entity
        .push_raw(wires::TRANSFORM, whole.clone())
        .push_raw(wires::CLASS, vec![0x20, 0x0e, 0x60, 0x01, 0x1e]);
    let full = round_trip(&player_full_data_of(42, &entity.assemble()));
    let shown = parse_player_full_data(&full).unwrap();
    assert_eq!(
        (shown.entity, shown.position, shown.class),
        (42, Some(p), Some(7))
    );
    assert!(turned(shown.yaw), "{shown:?}");
    let run = framed_as_before(TRANSFORM_COMPONENT, &whole);
    assert_eq!(
        parse_transform_update(&update(std::slice::from_ref(&run))),
        Some((70_000, p, Some(v)))
    );
    assert!(turned(parse_transform_yaw(&run)));

    // 0x02 as the own health travelled (s8-mob-attacks section 5): f22 alone, after the
    // energy (f5), and the energy alone.
    let health = 250.5f64.to_le_bytes();
    let energy = le(&[80.0]);
    let alone = [&[0x02, 0x0b, 0xe6, 0x02][..], &health, &[0x1e]].concat();
    let after = [
        &[0x02, 0x10, 0x54][..],
        &energy,
        &[0xe6, 0x02],
        &health,
        &[0x1e],
    ]
    .concat();
    let neither = [&[0x02, 0x06, 0x54][..], &energy, &[0x1e]].concat();
    assert_eq!(
        parse_health_update(&update(&[alone])),
        Some((70_000, 250.5))
    );
    assert_eq!(
        parse_health_update(&update(&[after])),
        Some((70_000, 250.5))
    );
    assert_eq!(parse_health_update(&update(&[neither])), None);

    // 0xA2 and 0x84 as a conveyance's answer carried them (s7-net-events section 8): the
    // others' wings with their slot beside the hide mask's vector delta, a dismount alone.
    let wings = vec![0xa2, 0x01, 0x05, 0x10, 0x1a, 0x20, 0x04, 0x1e];
    let mask = vec![0xbe, 0x02, 0xd0, 0x06, 0x04, 0x02, 0x08, 0x1e];
    assert_eq!(
        parse_action_update(&update(&[
            wings,
            framed_as_before(EQUIPMENT_COMPONENT, &mask)
        ])),
        Some(ActionUpdate {
            entity: 70_000,
            conveyance: Some((WINGS_KIND, Some(WINGS_SLOT))),
            hide_mask: Some(1),
        })
    );
    assert_eq!(
        parse_action_update(&update(&[vec![0xa2, 0x01, 0x03, 0x20, 0x01, 0x1e]])),
        Some(ActionUpdate {
            entity: 70_000,
            conveyance: Some((ON_FOOT, None)),
            hide_mask: None,
        })
    );

    // A form-A mob birth (s7-spawn-and-chat section 3.2: 241 B with the template's varint
    // widths), every body a delta that reads to its end: the transform, one ability slot
    // built from its prefab with an override, the home block and yaw, the biome tag, eight
    // base stats, the health, the behaviour host and the four AI states.
    let mut pointer = Writer::with_capacity(43);
    pointer
        .bytes(&[0x00, 0x20])
        .bytes(b"abilities/npc/basic_attack_melee")
        .varint(zigzag_encode(70_001))
        .bytes(&[0x62, 0x04, 0xe0, 0x02, 0x02, 0x1e]);
    let pointer = pointer.into_vec();
    assert_eq!(pointer.len(), 0x2b);
    let slots = [
        &[0x16, 0x36, 0x3e, 0xae, 0x10, 0x04, 0x5e, 0x2b][..],
        &pointer,
        &[0x10, 0x02, 0x1e, 0x08, 0x1e],
    ]
    .concat();
    let home = [
        &[
            0x56, 0x0f, 0xfc, 0x01, 0x30, 0x84, 0x01, 0xae, 0x01, 0x06, 0xa4, 0x03,
        ][..],
        &le(&[1.25]),
        &[0x1e],
    ]
    .concat();
    let tags = [
        &[0xd4, 0x01, 0x0b, 0xbe, 0x01, 0x18, 0x00, 0x04, 0x03][..],
        b"hub",
        &[0x08, 0x1e],
    ]
    .concat();
    let mut stats = Writer::with_capacity(51);
    stats.bytes(&[0x0e, 0x31, 0x3e, 0xf4, 0x05]);
    for (index, value) in [
        (0u64, 6.0f32),
        (1, 6.0),
        (2, 1100.0),
        (6, 5.0),
        (8, 68.0),
        (12, 0.95),
        (18, 100.0),
        (27, 1.0),
    ] {
        stats.varint((index << 4) | 4).bytes(&value.to_le_bytes());
    }
    stats.bytes(&[0x08, 0x1e]);
    let mob_health = [
        &[0x02, 0x0b, 0xe6, 0x02][..],
        &1100.0f64.to_le_bytes(),
        &[0x1e],
    ]
    .concat();
    let host = vec![0xde, 0x01, 0x03, 0x10, 0x76, 0x1e];
    let mut states = vec![0x76, 0x41, 0x1e, 0x4e, 0xae, 0x04];
    for (key, name) in [
        (1u8, "idlewander"),
        (2, "meleeattack"),
        (3, "heal"),
        (6, "return"),
    ] {
        states.extend([(key << 4) | 2, 0x08, name.len() as u8]);
        states.extend(name.as_bytes());
        states.extend([0xae, 0x01, 0x1e, 0x1e]);
    }
    states.extend([0x08, 0x1e]);
    let rest = [
        slots,
        home,
        tags,
        stats.into_vec(),
        mob_health,
        host,
        states,
    ]
    .concat();
    let list = [&at[..], &rest[..]].concat();
    assert_eq!(list.len(), 241);
    let birth = UpdateView::parse(&list).unwrap();
    assert_eq!(
        birth.wires().collect::<Vec<_>>(),
        [0x2e, 0x16, 0x56, 0xd4, 0x0e, 0x02, 0xde, 0x76]
    );
    let fae = libretrv_world::data::Data::builtin()
        .named("fae")
        .unwrap()
        .prefab
        .as_str();
    let spawn = round_trip(&object_spawn(70_000, fae, list, p));
    assert_eq!(
        parse_object_spawn(&spawn),
        Some(ShownObject {
            entity: 70_000,
            asset_path: Some(fae.to_owned()),
            cell: cell_origin(p),
            position: Some(p),
            yaw: None,
            overrides: 241,
        })
    );
    // Turned, as 34 of 97 births were: the rotation before the transform's END.
    let faced = [
        &[0x2e, 0x21, 0x0c, 0x34][..],
        &le(&p),
        &[0x6c, 0x44],
        &le(&q),
        &[0x1e],
    ]
    .concat();
    let shown = parse_object_spawn(&object_spawn(70_000, fae, [faced, rest].concat(), p)).unwrap();
    assert_eq!((shown.position, shown.overrides), (Some(p), 259));
    assert!(turned(shown.yaw), "{shown:?}");

    // The activation after the birth (s7-spawn-and-chat section 4.1, s8-mob-motion section
    // 3.3; 60 B): 0x58 standing, 0x26 f1 = 0, the slow on, 0x76 idle.
    let activation = [
        &[0x58, 0x04, 0x00, 0x10, 0x1e, 0x1e][..],
        &[0x26, 0x03, 0x10, 0x00, 0x1e],
        &[0x0e, 0x29],
        &SLOW_ON,
        &[0x76, 0x04],
        &AI_IDLE,
    ]
    .concat();
    assert!(UpdateView::parse(&activation).is_ok());
    let activated = round_trip(&object_activation(70_000, activation));
    assert_eq!(parse_object_activation(&activated), Some((70_000, 60)));
    // One whose brain stands, without the slow.
    let standing = crate::world::content::MobCatalog::standing_activation(false, None);
    let standing = round_trip(&object_activation(70_001, standing));
    assert_eq!(
        parse_object_activation(&standing).map(|read| read.0),
        Some(70_001)
    );

    // None reads another's form: not the activation, a motion flip, the AI state changes,
    // nor a transform as an activation.
    let slow = libretrv_world::data::Data::builtin().tuning().ai.walk_slow;
    let others = [
        activated,
        entity_update(70_000, &[mob_motion_component(2)]),
        mob_state(70_000, MobState::Chase { target: 4242 }),
        mob_state(70_000, MobState::GiveUp { slow }),
        mob_state(70_000, MobState::Dead),
    ];
    for message in &others {
        assert_eq!(parse_transform_update(message), None);
        assert_eq!(parse_mob_position(message), None);
        assert_eq!(parse_health_update(message), None);
        assert_eq!(parse_action_update(message), None);
        assert_eq!(parse_class_update(message), None);
        assert_eq!(parse_own_class_update(message), None);
    }
    for message in &others[1..] {
        assert_eq!(parse_object_activation(message), None);
    }
    assert_eq!(parse_object_activation(&update(&[moving])), None);
}

#[test]
fn local_player_loaded_names_its_entity_in_a_wire_3_varint() {
    let message = round_trip(
        &wire::WorldLocalPlayerLoaded {
            entity_id: 1,
            ..wire::WorldLocalPlayerLoaded::default()
        }
        .to_raw(),
    );
    assert_eq!(message.fields[0].wire, 3, "P1 only accepts wire 3");
    assert_eq!(parse_local_player_loaded(&message), Some(1));
    assert_eq!(parse_local_player_loaded(&player_removed(1)), None);
}
