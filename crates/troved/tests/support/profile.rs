//! Synthetic generic-profile files: a shared hub entry (`troveps-world-entry/2`) and a profile
//! template (`troveps-profile-template/1`) in the formats `trovecap profile-template` writes, with
//! made-up component bodies in the binfab grammar; and readers for what troved renders from them.
//! Nothing here comes from a capture.

use std::path::{Path, PathBuf};

use trove_codec::generated::p1_103_455 as wire;
use trove_codec::typed::Message;
use trove_codec::{RawField, RawMessage};
use trove_content::binfab::{self, Element, Entity, Field, Object, Pointer, Value};
use trove_content::varint;

use super::base64;

/// The capture's own entity id the synthetic pair names.
pub const CAPTURED_OWN: u64 = 0x0001_0203_0405;
/// The template's starter class (a wire number: gunslinger).
pub const STARTER: i64 = 1;
/// The template's health (f22 of 0x02).
pub const HEALTH: f64 = 2500.0;
/// The template's ability entity ids (the second ability embeds the third entity).
pub const ABILITY_IDS: [i64; 3] = [7_700_001, 7_700_002, 7_700_003];

fn field(number: u64, value: Value<'_>) -> Field<'_> {
    Field { number, value }
}

fn object(fields: Vec<Field<'_>>) -> Object<'_> {
    Object { fields }
}

/// The components of a synthetic own entity, in order: the name (empty slot), health, the class
/// progression (the starter at level 1), the transform, the ability bar with two abilities, a
/// component holding the captured own id as eight bytes at offset 1, and one kept component whose
/// string is `marker`.
pub fn template_components(marker: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let name = binfab::encode_sections(&[
        object(vec![field(0, Value::Varint(4))]),
        object(vec![
            field(1, Value::Varint(2)),
            field(2, Value::Bytes(b"")),
        ]),
    ]);
    let mut health = vec![0xe6, 0x02];
    health.extend(HEALTH.to_le_bytes());
    health.push(0x1e);
    let mut levels = vec![Value::Varint(0); 18];
    levels[STARTER as usize] = Value::Varint(varint::zigzag(1));
    let class = binfab::encode_sections(&[object(vec![
        field(2, Value::Varint(varint::zigzag(STARTER))),
        field(
            4,
            Value::Vector {
                items: levels,
                element: Element::Scalar(0),
                header_extra: 0,
            },
        ),
    ])]);
    let transform = binfab::encode_sections(&[object(vec![field(
        0,
        Value::FixedArray {
            items: vec![Value::Fixed32(0); 3],
            element: Element::Scalar(4),
        },
    )])]);
    // The embedded entities' bodies, then the bar that points to them.
    let inner = binfab::encode_sections(&[object(vec![field(3, Value::Varint(7))])]);
    let inner_ref = Value::Pointer(Pointer::Entity(Entity {
        kind: 0x36,
        id: ABILITY_IDS[2],
        components: vec![(0x10, inner.as_slice())],
    }));
    let first =
        binfab::encode_sections(&[object(vec![field(0, Value::Bytes(b"abilities/zq_first"))])]);
    let second = binfab::encode_sections(&[object(vec![
        field(0, Value::Bytes(b"abilities/zq_second")),
        field(1, inner_ref),
    ])]);
    fn ability(id: i64, body: &[u8]) -> Value<'_> {
        Value::Pointer(Pointer::Entity(Entity {
            kind: 0x58,
            id,
            components: vec![(0, body)],
        }))
    }
    let bar = binfab::encode_sections(&[object(vec![field(
        1,
        Value::Vector {
            items: vec![
                ability(ABILITY_IDS[0], &first),
                ability(ABILITY_IDS[1], &second),
                Value::Pointer(Pointer::Null),
            ],
            element: Element::Composite(5),
            header_extra: 0,
        },
    )])]);
    let mut owner = vec![0x06];
    owner.extend(CAPTURED_OWN.to_le_bytes());
    owner.push(0x1e);
    let kept = binfab::encode_sections(&[object(vec![field(0, Value::Bytes(marker))])]);
    vec![
        (0x00, name),
        (0x02, health),
        (0x14, class),
        (0x2e, transform),
        (0x194, bar),
        (0x30, owner),
        (0x84, kept),
    ]
}

/// The ids of the entities embedded in a body's pointers, depth first in document order (as
/// trovecap records them).
pub fn embedded_ids(body: &[u8]) -> Vec<i64> {
    fn walk(value: &Value<'_>, ids: &mut Vec<i64>) {
        match value {
            Value::Pointer(Pointer::Entity(entity)) => {
                ids.push(entity.id);
                for (_, body) in &entity.components {
                    let doc = binfab::parse_sections(body);
                    for field in doc.sections.iter().flat_map(|s| &s.fields) {
                        walk(&field.value, ids);
                    }
                }
            }
            Value::FixedArray { items, .. } | Value::Vector { items, .. } => {
                for item in items {
                    walk(item, ids);
                }
            }
            Value::Tagged { object, .. } | Value::Object(object) => {
                for field in &object.fields {
                    walk(&field.value, ids);
                }
            }
            Value::Sections(sections) => {
                for field in sections.iter().flat_map(|s| &s.fields) {
                    walk(&field.value, ids);
                }
            }
            Value::Map { entries, .. } | Value::IntMap { entries, .. } => {
                for (_, item) in entries {
                    walk(item, ids);
                }
            }
            Value::StringMap { entries, .. } => {
                for (_, item) in entries {
                    walk(item, ids);
                }
            }
            _ => {}
        }
    }
    let doc = binfab::parse_sections(body);
    let mut ids = Vec::new();
    for field in doc.sections.iter().flat_map(|s| &s.fields) {
        walk(&field.value, &mut ids);
    }
    ids
}

/// The template file of `components`, as `trovecap profile-template` writes it.
pub fn template_lines(components: &[(u64, Vec<u8>)], scrubbed: bool) -> Vec<String> {
    let mut lines = vec![format!(
        r#"{{"type":"meta","format":"troveps-profile-template/1","created_utc":"2026-10-21T00:00:00Z","tool":"synthetic","scrubbed":{scrubbed},"policy_version":1,"scan_exempt":[],"source":{{}},"own_entity":{CAPTURED_OWN},"entity_kind":0,"starter_class":{STARTER},"keep":[],"counts":{{}}}}"#
    )];
    let mut bytes = 0;
    for (seq, (kind, body)) in components.iter().enumerate() {
        bytes += body.len();
        let own: Vec<String> = body
            .windows(8)
            .enumerate()
            .filter(|(_, w)| *w == CAPTURED_OWN.to_le_bytes())
            .map(|(at, _)| at.to_string())
            .collect();
        let ids: Vec<String> = embedded_ids(body).iter().map(ToString::to_string).collect();
        lines.push(format!(
            r#"{{"type":"component","seq":{seq},"component":{kind},"rule":"keep","reason":"synthetic","body":"{}","own_fixed64":[{}],"pointer_ids":[{}]}}"#,
            base64(body),
            own.join(","),
            ids.join(",")
        ));
    }
    lines.push(format!(
        r#"{{"type":"end","components":{},"bytes":{bytes}}}"#,
        components.len()
    ));
    lines
}

fn message_line(phase: &str, message: &RawMessage, extra: &str) -> String {
    format!(
        r#"{{"type":"message","seq":0,"phase":"{phase}","at_ms":1,"type_id":"0x{:08X}","bytes":"{}"{extra}}}"#,
        message.type_id,
        base64(&message.encode().unwrap())
    )
}

/// A shared hub entry for the template's capture: `WORLD_DATA` with the world id, then the own
/// `WORLD_LOCAL_PLAYER_LOADED` without field 2, marked as the template's. `format` is
/// `troveps-world-entry/2`, or `/1` for a file that must be refused with a template (the own line
/// is then unmarked and keeps a field 2 of its own).
pub fn shared_lines(format: &str) -> Vec<String> {
    shared_lines_for(format, CAPTURED_OWN)
}

/// [`shared_lines`] of a capture whose own entity was `own`.
pub fn shared_lines_for(format: &str, own: u64) -> Vec<String> {
    let shared = format.ends_with("/2");
    let mut object = vec![0x04];
    object.extend((-81_000i64).to_le_bytes());
    object.extend(b"\x04$Hub");
    let data = RawMessage {
        type_id: wire::WorldData::TYPE_ID,
        fields: vec![RawField::int(0, -81_000), RawField::bytes(1, object)],
    };
    let mut fields = vec![RawField::uint(0, own)];
    if !shared {
        let mut entity = vec![0x00];
        trove_codec::wire::put_varint(&mut entity, trove_codec::wire::zigzag_encode(own as i64));
        entity.push(0x00);
        fields.push(RawField::bytes(2, entity));
    }
    let loaded = RawMessage {
        type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
        fields,
    };
    let (meta_extra, marking) = if shared {
        (
            r#","own_entity_source":"profile-template","profile_template":"synthetic.profile-template.jsonl""#,
            r#","own_entity":"template""#,
        )
    } else {
        ("", "")
    };
    vec![
        format!(
            r#"{{"type":"meta","format":"{format}","own_entity":{own},"complete":true,"missing":[]{meta_extra}}}"#
        ),
        message_line(
            "world_data",
            &data,
            r#","subst":[{"field":0,"kind":"world"},{"field":1,"kind":"world_fixed64","at":1}]"#,
        ),
        message_line(
            "player_loaded",
            &loaded,
            &format!(r#","subst":[{{"field":0,"kind":"entity"}}]{marking}"#),
        ),
        r#"{"type":"end","messages":2,"bytes":0}"#.to_owned(),
    ]
}

/// Writes `lines`, one per line, mode 0600.
pub fn write_lines(path: &Path, lines: &[String]) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// Writes the synthetic pair into `dir` (a `/2` entry and a template, scrubbed or not, whose kept
/// component holds `marker`); returns their paths.
pub fn write_pair(dir: &Path, marker: &[u8], scrubbed: bool) -> (PathBuf, PathBuf) {
    let shared = dir.join("synthetic.world-shared.jsonl");
    let template = dir.join("synthetic.profile-template.jsonl");
    write_lines(&shared, &shared_lines("troveps-world-entry/2"));
    write_lines(
        &template,
        &template_lines(&template_components(marker), scrubbed),
    );
    (shared, template)
}

/// What a rendered own entity shows: its id, the name in its name slot, its active class and its
/// embedded entities' ids.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnEntity {
    pub id: i64,
    pub name: String,
    pub class: i64,
    pub embedded: Vec<i64>,
}

/// Reads field 2 of a `WORLD_LOCAL_PLAYER_LOADED` rendered from the synthetic template.
pub fn own_entity(loaded: &RawMessage) -> OwnEntity {
    let blob = loaded
        .field(2)
        .and_then(|f| f.value.as_bytes())
        .expect("field 2 holds the own entity");
    let entity = binfab::parse_entity(blob).expect("the own entity frames");
    let name = binfab::parse_sections(entity.component(0x00).expect("a name component"));
    let class = binfab::parse_sections(entity.component(0x14).expect("a class component"));
    OwnEntity {
        id: entity.id,
        name: name.sections[1]
            .get(2)
            .and_then(Value::as_str)
            .expect("a name slot")
            .to_owned(),
        class: class
            .root()
            .and_then(|root| root.get(2))
            .and_then(Value::as_zigzag)
            .expect("an active class"),
        embedded: embedded_ids(entity.component(0x194).expect("an ability bar")),
    }
}

/// A component stub file (`troveps-component-stubs/1`, as `trovecap entity-census` writes it)
/// holding `stubs`: `(component, body, modal)`.
pub fn stub_lines(stubs: &[(u64, Vec<u8>, bool)]) -> Vec<String> {
    let mut lines = vec![
        r#"{"type":"meta","format":"troveps-component-stubs/1","created_utc":"2026-10-21T00:00:00Z","tool":"synthetic","source":{},"min_players":3,"counts":{}}"#
            .to_owned(),
    ];
    let mut bytes = 0;
    for (component, body, modal) in stubs {
        bytes += body.len();
        lines.push(format!(
            r#"{{"type":"stub","component":{component},"size":{},"players":3,"of":3,"modal":{modal},"own_identical":false,"body":"{}"}}"#,
            body.len(),
            base64(body)
        ));
    }
    lines.push(format!(
        r#"{{"type":"end","stubs":{},"bytes":{bytes}}}"#,
        stubs.len()
    ));
    lines
}

/// Stubs for the synthetic template: 0x30 (which holds the captured own id) and 0x84 (which holds
/// the template's marker) cut to strangers' bodies, 0x84's holding `marker`.
pub fn synthetic_stubs(marker: &[u8]) -> Vec<(u64, Vec<u8>, bool)> {
    let stub = binfab::encode_sections(&[object(vec![field(0, Value::Bytes(marker))])]);
    vec![(0x30, vec![0x1e], true), (0x84, stub, true)]
}

/// Writes the stub file of [`synthetic_stubs`] into `dir`; returns its path.
pub fn write_stubs(dir: &Path, marker: &[u8]) -> PathBuf {
    let path = dir.join("synthetic.component-stubs.jsonl");
    write_lines(&path, &stub_lines(&synthetic_stubs(marker)));
    path
}

/// What another player's entity in a `WORLD_PLAYER_FULL_DATA` shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownEntity {
    pub id: i64,
    /// The component types, in order.
    pub components: Vec<u64>,
    /// The name in the name slot, when the entity has the name component.
    pub name: Option<String>,
    pub class: Option<i64>,
    pub position: Option<[f32; 3]>,
    pub yaw: Option<f32>,
    /// f22 of 0x02, when the entity has the health component.
    pub health: Option<f64>,
    /// The ids of the ability bar's embedded entities.
    pub embedded: Vec<i64>,
    /// Every component body parses completely in the binfab grammar and writes back the same.
    pub parses: bool,
}

/// Reads field 1 of a `WORLD_PLAYER_FULL_DATA`: inflated, framed and parsed with trove-content.
pub fn shown_entity(full: &RawMessage) -> ShownEntity {
    assert_eq!(full.type_id, wire::WorldPlayerFullData::TYPE_ID);
    let stream = full
        .field(1)
        .and_then(|f| f.value.as_bytes())
        .expect("field 1 holds the entity");
    assert_eq!(&stream[..2], [0x78, 0x01], "level-1 zlib");
    assert_eq!(
        &stream[stream.len() - 4..],
        [0x00, 0x00, 0xff, 0xff],
        "sync flush"
    );
    let blob = troved::protocol::read_zlib_unfinished(stream).expect("the stream inflates");
    let entity = binfab::parse_entity(&blob).expect("the entity frames");
    let parses = entity.components.iter().all(|(_, body)| {
        let doc = binfab::parse_sections(body);
        doc.is_complete() && binfab::encode_document(&doc) == *body
    });
    let doc_of = |kind: u64| entity.component(kind).map(binfab::parse_sections);
    let floats = |doc: &binfab::Document<'_>, number: u64| -> Option<Vec<f32>> {
        doc.root()?
            .items(number)?
            .iter()
            .map(Value::as_f32)
            .collect()
    };
    let transform = doc_of(0x2e);
    ShownEntity {
        id: entity.id,
        components: entity.components.iter().map(|(kind, _)| *kind).collect(),
        name: doc_of(0x00).and_then(|doc| {
            doc.sections
                .get(1)
                .and_then(|section| section.str(2))
                .map(str::to_owned)
        }),
        class: doc_of(0x14).and_then(|doc| match doc.root()?.get(2)? {
            Value::Signed(class) => Some(*class),
            other => other.as_zigzag(),
        }),
        position: transform
            .as_ref()
            .and_then(|doc| floats(doc, 0))
            .and_then(|v| v.try_into().ok()),
        yaw: transform
            .as_ref()
            .and_then(|doc| floats(doc, 6))
            .filter(|q| q.len() == 4)
            .map(|q| 2.0 * q[1].atan2(q[3])),
        health: doc_of(0x02).and_then(|doc| {
            doc.sections
                .iter()
                .find_map(|section| section.get(22)?.as_f64())
        }),
        embedded: entity
            .component(0x194)
            .map(embedded_ids)
            .unwrap_or_default(),
        parses,
    }
}
