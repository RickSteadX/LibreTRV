//! Synthetic map columns: flat ground columns built with libretrv-content's kiwi codec. A shared
//! hub entry file (`trv-world-entry/2`, without the player's own entity, which trvd builds) sends
//! some of them. Also a captured map-column file (`trv-map-columns/1`) in the form `trvcap
//! map-columns` writes. Every value is made up, and nothing comes from a capture.

use std::path::Path;

use bytes::Bytes;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawField, RawMessage};
use libretrv_content::kiwi::{self, Cell, ChunkCells, KiwiChunk, KiwiColumn};

use super::base64;
use super::entry::write_lines;

/// The own entity and the world of the synthetic entry.
pub const OWN: u64 = 424_242;
pub const WORLD: i64 = -81_000;

/// A made-up fixed part: sixteen floats, the colour varint, the word 11 and the cell count.
pub fn fixed(k: usize, solid: usize) -> [u8; kiwi::CHUNK_FIXED_LEN] {
    let mut out = kiwi::BLANK_FIXED;
    for i in 0..16 {
        let value = 0.2 + ((k + i * 3) % 13) as f32 * 0.05;
        out[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    out[64..69].copy_from_slice(&[0x81, 0x80, 0xB4, 0xF7, 0x05]);
    out[70..74].copy_from_slice(&11u32.to_le_bytes());
    out[74..78].copy_from_slice(&(solid as u32).to_le_bytes());
    out
}

/// A column of stone up to `ground - 1` and grass at `ground`, sky light above.
pub fn ground_column(ground: usize) -> KiwiColumn {
    let chunks = (0..kiwi::COLUMN_CHUNKS)
        .map(|k| {
            let low = k * kiwi::CHUNK_EDGE;
            if low > ground {
                return KiwiChunk::empty(fixed(k, 0));
            }
            let mut cells = ChunkCells::filled(Cell {
                kind: 0,
                data: 0,
                light: 15,
            });
            for y in 0..kiwi::CHUNK_EDGE {
                let kind = match low + y {
                    h if h < ground => 3,
                    h if h == ground => 2,
                    _ => continue,
                };
                for z in 0..kiwi::CHUNK_EDGE {
                    for x in 0..kiwi::CHUNK_EDGE {
                        let cell = Cell {
                            kind,
                            data: 0x0001_0000,
                            light: 0,
                        };
                        cells.set(ChunkCells::index(x, y, z).unwrap(), cell);
                    }
                }
            }
            let solid = cells.solid_count();
            KiwiChunk {
                version: kiwi::KIWI_VERSION,
                fixed: fixed(k, solid),
                cells: Some(cells),
                tail: kiwi::NO_RECORDS.to_vec(),
            }
        })
        .collect();
    KiwiColumn {
        version: kiwi::KIWI_VERSION,
        stamp: 1,
        reserved: 0,
        anchors: Vec::new(),
        anchor_pad: [0; 4],
        chunks,
    }
}

/// The zlib blob of [`ground_column`].
pub fn ground_blob(ground: usize) -> Bytes {
    Bytes::from(kiwi::deflate_column(&ground_column(ground).encode().unwrap()).unwrap())
}

/// The plaza cell of [`plaza_blob`]: kind 23 (hardness 500) with wire bit 30 in its data word,
/// as the official plaza's cells hold 0x60xxxxxx words.
pub const PLAZA_CELL: Cell = Cell {
    kind: 23,
    data: 0x6012_3456,
    light: 0,
};

/// The zlib blob of [`ground_column`] with its ground layer made of [`PLAZA_CELL`].
pub fn plaza_blob(ground: usize) -> Bytes {
    let mut column = ground_column(ground);
    let cells = column.chunks[ground / kiwi::CHUNK_EDGE]
        .cells
        .as_mut()
        .unwrap();
    for z in 0..kiwi::CHUNK_EDGE {
        for x in 0..kiwi::CHUNK_EDGE {
            let index = ChunkCells::index(x, ground % kiwi::CHUNK_EDGE, z).unwrap();
            cells.set(index, PLAZA_CELL);
        }
    }
    Bytes::from(kiwi::deflate_column(&column.encode().unwrap()).unwrap())
}

fn message_line(phase: &str, message: &RawMessage, subst: &str) -> String {
    format!(
        r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}","subst":[{subst}]}}"#,
        message.type_id,
        base64(&message.encode().unwrap())
    )
}

/// The shared hub entry file (`trv-world-entry/2`) of ground columns at `ground` on `origins`
/// (with owner 1 in field 4, without field 5), as [`write_shared_entry_columns`] writes it.
pub fn write_shared_entry(path: &Path, origins: &[(i32, i32)], ground: usize) {
    write_shared_entry_columns(path, &ground_columns(origins, ground));
}

/// Ground columns at `ground` on `origins`, with owner 1 in field 4, without field 5.
fn ground_columns(origins: &[(i32, i32)], ground: usize) -> Vec<RawMessage> {
    let column = ground_blob(ground);
    origins
        .iter()
        .map(|&(x, z)| libretrvd::protocol::map_column(x, z, column.clone(), None, true))
        .collect()
}

/// The shared hub entry file (`trv-world-entry/2`) of the map columns `columns`, as `trvcap
/// world-entry --without-own-entity` writes it: the columns, the world object, then the own
/// `WORLD_LOCAL_PLAYER_LOADED` without its entity, marked as built by trvd.
pub fn write_shared_entry_columns(path: &Path, columns: &[RawMessage]) {
    write_lines(path, &entry_lines(columns, &[], &[]));
}

/// [`write_shared_entry_columns`] with the form-B spawns `spawns` after the world object, their
/// entity ids marked as captured ones.
pub fn write_shared_entry_spawns(path: &Path, columns: &[RawMessage], spawns: &[RawMessage]) {
    write_lines(path, &entry_lines(columns, spawns, &[]));
}

/// [`write_shared_entry`] with the `WORLD_SERVICE_STATE`s `services` after the player's own
/// entity's `WORLD_LOCAL_PLAYER_LOADED`, their ids kept.
pub fn write_shared_entry_services(
    path: &Path,
    origins: &[(i32, i32)],
    ground: usize,
    services: &[RawMessage],
) {
    write_lines(
        path,
        &entry_lines(&ground_columns(origins, ground), &[], services),
    );
}

/// The lines of the shared hub entry file of `columns`, `spawns` and `services`.
fn entry_lines(
    columns: &[RawMessage],
    spawns: &[RawMessage],
    services: &[RawMessage],
) -> Vec<String> {
    let mut lines = vec![format!(
        r#"{{"type":"meta","format":"trv-world-entry/2","own_entity":{OWN},"own_entity_source":"built","complete":true,"missing":[]}}"#
    )];
    for message in columns {
        lines.push(message_line("map_data", message, ""));
    }
    let mut object = vec![0x04];
    object.extend(WORLD.to_le_bytes());
    object.extend(b"\x04$Hub");
    let world_data = RawMessage {
        type_id: wire::WorldData::TYPE_ID,
        fields: vec![RawField::int(0, WORLD), RawField::bytes(1, object)],
    };
    lines.push(message_line(
        "world_data",
        &world_data,
        r#"{"field":0,"kind":"world"},{"field":1,"kind":"world_fixed64","at":1}"#,
    ));
    for spawn in spawns {
        lines.push(message_line(
            "world_data",
            spawn,
            r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"}"#,
        ));
    }
    let loaded = RawMessage {
        type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
        fields: vec![RawField::uint(0, OWN)],
    };
    let mut line = message_line("player_loaded", &loaded, r#"{"field":0,"kind":"entity"}"#);
    line.pop();
    line.push_str(r#","own_entity":"built"}"#);
    lines.push(line);
    for service in services {
        lines.push(message_line("player_loaded", service, ""));
    }
    lines.push(format!(
        r#"{{"type":"end","messages":{},"bytes":0}}"#,
        lines.len() - 1
    ));
    lines
}

/// The `column` line of a captured ground column at `ground` on `(x, z)`, as `trvcap
/// map-columns` writes it (no field 4).
fn captured_line(x: i32, z: i32, ground: usize) -> String {
    let message = libretrvd::protocol::map_column(x, z, ground_blob(ground), None, false);
    format!(
        r#"{{"type":"column","x":{x},"z":{z},"bytes":"{}"}}"#,
        base64(&message.encode().unwrap())
    )
}

/// The lines of a captured map-column file of ground columns: `(x, z, ground)` each.
pub fn captured_lines(columns: &[(i32, i32, usize)]) -> Vec<String> {
    let mut lines = vec![
        r#"{"type":"meta","format":"trv-map-columns/1","created_utc":"2026-10-22T00:00:00.000000Z","tool":"test","source":{"session":"synthetic","file":"synthetic.redacted.session.jsonl","conn":2,"mapdata_conn":3},"counts":{"columns":0,"undecodable":1,"block_changes":2,"messages":0,"dropped":0}}"#
            .to_owned(),
    ];
    lines.extend(
        columns
            .iter()
            .map(|&(x, z, ground)| captured_line(x, z, ground)),
    );
    lines.push(format!(
        r#"{{"type":"end","columns":{},"bytes":0}}"#,
        columns.len()
    ));
    lines
}

/// Writes [`captured_lines`] to `path`, mode 0600.
pub fn write_captured(path: &Path, columns: &[(i32, i32, usize)]) {
    write_lines(path, &captured_lines(columns));
}
