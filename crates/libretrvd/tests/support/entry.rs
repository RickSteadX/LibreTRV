//! Synthetic hub entries: the lines of an entry file in the form `trvcap world-entry` writes
//! them, players trvd builds into a shared entry file (`trv-world-entry/2`) with the
//! synthetic builder, and a reader for the entity other players are shown. Nothing here comes from
//! a capture or an install.

use std::path::Path;
use std::sync::Arc;

use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_content::binfab::{self, Pointer, Value};
use libretrvd::world::content::{CapturedEntryContent, HubEntry, PlayerBuilder};

use super::base64;

/// The wire number of a starter class: the knight.
pub const STARTER: i64 = 0;

/// Whether every mark of the synthetic class bodies (`SYNTHETIC_MARK`) in `bytes`, a store's
/// files or one of its values, begins the prefab path of an item a new player holds, its starter
/// weapons and blocks (`PlayerBuilder::starter_items`), whole or as much as a page of the store
/// kept of it: the store keeps those paths by design, and the class bodies' other strings never
/// reach it.
pub fn marks_only_held_items(bytes: &[u8]) -> bool {
    let mark = libretrvd::world::content::SYNTHETIC_MARK.as_bytes();
    let dirs: Vec<String> = PlayerBuilder::synthetic()
        .starter_items(None)
        .into_iter()
        .filter_map(|(_, _, stack)| {
            let at = stack
                .prefab
                .find(libretrvd::world::content::SYNTHETIC_MARK)?;
            Some(stack.prefab[..at].to_owned())
        })
        .collect();
    !dirs.is_empty()
        && bytes
            .windows(mark.len())
            .enumerate()
            .filter(|(_, window)| *window == mark)
            .all(|(at, _)| dirs.iter().any(|dir| bytes[..at].ends_with(dir.as_bytes())))
}

/// The `message` record of an entry file holding `message` in `phase`, `extra` added to it
/// (substitutions, an own-entity marking), as `trvcap world-entry` writes it.
pub fn message_line(phase: &str, message: &RawMessage, extra: &str) -> String {
    format!(
        r#"{{"type":"message","seq":0,"phase":"{phase}","at_ms":1,"type_id":"0x{:08X}","bytes":"{}"{extra}}}"#,
        message.type_id,
        base64(&message.encode().unwrap())
    )
}

/// Writes `lines`, one per line, mode 0600.
pub fn write_lines(path: &Path, lines: &[String]) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// Players trvd builds into the shared entry file at `path` (`trv-world-entry/2`) with the
/// synthetic builder (`PlayerBuilder::synthetic`), every class available, as the harness's own
/// entry has them (`super::synthetic_entry`).
pub fn built(path: &Path) -> Arc<HubEntry> {
    let shared = CapturedEntryContent::load(path).unwrap();
    let players = Arc::new(PlayerBuilder::synthetic());
    Arc::new(HubEntry::new(&shared, players, None).unwrap())
}

/// The ids of the entities embedded in a body's pointers, depth first in document order.
fn embedded_ids(body: &[u8]) -> Vec<i64> {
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

/// Reads field 1 of a `WORLD_PLAYER_FULL_DATA`: inflated, framed and parsed with libretrv-content.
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
    let blob = libretrvd::reading::read_zlib_unfinished(stream).expect("the stream inflates");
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
