//! Map streaming end to end: a trove-client enters a hub whose captured entry sends four map
//! columns, walks 400 blocks east, and is sent the columns along its way as flat ground at the
//! entry's height. The entry file and its columns are synthetic, built here.

mod support;

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use trove_client::{Event, Movement, Vec3};
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::wire::{put_varint, zigzag_encode};
use trove_codec::{Message, RawField, RawMessage};
use trove_content::kiwi::{self, Cell, ChunkCells, KiwiChunk, KiwiColumn};
use troved::MapStreamSettings;
use troved::world::content::CapturedEntryContent;

use support::e2e::{drain_until, login};
use support::*;

const OWN: u64 = 424_242;
const WORLD: i64 = -81_000;
/// The entry's ground: grass at this height over stone, sky above.
const GROUND: usize = 40;
/// The entry's columns, around the hub's spawn column (63, 64).
const ENTRY: [(i32, i32); 4] = [(48, 48), (64, 48), (48, 64), (64, 64)];

fn b64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut word = [0u8; 3];
        word[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from(word[0]) << 16 | u32::from(word[1]) << 8 | u32::from(word[2]);
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

fn line(phase: &str, message: &RawMessage, subst: &str) -> String {
    format!(
        r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}","subst":[{subst}]}}"#,
        message.type_id,
        b64(&message.encode().unwrap())
    )
}

/// A made-up fixed part: sixteen floats, the colour varint, the word 11 and the cell count.
fn fixed(k: usize, solid: usize) -> [u8; kiwi::CHUNK_FIXED_LEN] {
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

/// A column of stone up to `GROUND - 1` and grass at `GROUND`, sky light above.
fn ground_column() -> KiwiColumn {
    let chunks = (0..kiwi::COLUMN_CHUNKS)
        .map(|k| {
            let low = k * kiwi::CHUNK_EDGE;
            if low > GROUND {
                return KiwiChunk::empty(fixed(k, 0));
            }
            let mut cells = ChunkCells::filled(Cell {
                kind: 0,
                data: 0,
                light: 15,
            });
            for y in 0..kiwi::CHUNK_EDGE {
                let kind = match low + y {
                    h if h < GROUND => 3,
                    h if h == GROUND => 2,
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

/// An entity blob: kind byte, zigzag id, then `rest`.
fn blob(kind: u8, id: u64, rest: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    put_varint(&mut out, zigzag_encode(id as i64));
    out.extend_from_slice(rest);
    out
}

/// A hub entry: the four columns, the world object, the own entity.
fn write_content(path: &Path) {
    let column = Bytes::from(kiwi::deflate_column(&ground_column().encode().unwrap()).unwrap());
    let mut lines = vec![format!(
        r#"{{"type":"meta","format":"troveps-world-entry/1","own_entity":{OWN},"complete":true,"missing":[]}}"#
    )];
    for (x, z) in ENTRY {
        let message = troved::protocol::map_column(x, z, column.clone(), None, true);
        lines.push(line("map_data", &message, ""));
    }
    let mut object = vec![0x04];
    object.extend(WORLD.to_le_bytes());
    object.extend(b"\x04$Hub");
    let data = RawMessage {
        type_id: wire::WorldData::TYPE_ID,
        fields: vec![RawField::int(0, WORLD), RawField::bytes(1, object)],
    };
    lines.push(line(
        "world_data",
        &data,
        r#"{"field":0,"kind":"world"},{"field":1,"kind":"world_fixed64","at":1}"#,
    ));
    let mut own = blob(0x00, OWN, b"\x09");
    let at = own.len();
    own.extend(OWN.to_le_bytes());
    own.push(0x1e);
    let loaded = RawMessage {
        type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
        fields: vec![RawField::uint(0, OWN), RawField::bytes(2, own)],
    };
    lines.push(line(
        "player_loaded",
        &loaded,
        &format!(
            r#"{{"field":0,"kind":"entity"}},{{"field":2,"kind":"entity_header"}},{{"field":2,"kind":"entity_fixed64","at":{at}}}"#
        ),
    ));
    lines.push(format!(
        r#"{{"type":"end","messages":{},"bytes":0}}"#,
        lines.len() - 1
    ));
    let mut file = std::fs::File::create(path).unwrap();
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
}

/// The columns streamed in `events` (not the entry's), by origin, with their blobs.
fn columns_in(events: &[Event], into: &mut Vec<((i32, i32), Vec<u8>)>, notices: &mut usize) {
    for event in events {
        match event {
            Event::MapColumn {
                x,
                z,
                column,
                entry: false,
                ..
            } => into.push(((*x, *z), column.as_bytes().to_vec())),
            Event::ColumnNotice { .. } => *notices += 1,
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_walk_east_is_sent_flat_ground_at_the_entrys_height() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_content(&path);
    let content = CapturedEntryContent::load(&path).unwrap();
    let radius = 64;
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(content)),
        map_stream: Some(MapStreamSettings {
            radius,
            unload: false,
        }),
        ..Options::default()
    })
    .await;
    // trove-world stands players on the entry's ground.
    assert_eq!(harness.server().worlds()[0].spawn, [63, 41, 64]);
    let glyph = 900_000_000_000_401;
    harness.allow_and_skip(glyph, "Walker").await;
    let mut walker = login(&harness, glyph).await;

    // Movement updates as the real client sends them, moving or not: a few standing at the
    // spawn while the first columns come, then 8 blocks a step for 400 blocks east (much faster
    // than a run), then a few standing again. Columns behind a player that leave the radius
    // before their turn are not sent, so the walk starts once the first ones are in.
    let mut got = Vec::new();
    let mut notices = 0;
    let start = Vec3::new(63.5, 41.0, 64.5);
    let steps: i32 = 50;
    for n in -8..=steps + 8 {
        let x = start.x + 8.0 * n.clamp(0, steps) as f32;
        let step = Movement {
            position: Vec3::new(x, start.y, start.z),
            velocity: Vec3::new(40.0, 0.0, 0.0),
        };
        walker.send_movement(&step).await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(60);
        columns_in(
            &drain_until(&mut walker, deadline).await,
            &mut got,
            &mut notices,
        );
    }
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    columns_in(
        &drain_until(&mut walker, deadline).await,
        &mut got,
        &mut notices,
    );
    assert_eq!(notices, 0, "unloading is off");

    // Every column along the way, within the radius of the path, came once; the entry's did not.
    let origins: Vec<(i32, i32)> = got.iter().map(|(origin, _)| *origin).collect();
    let distinct: HashSet<(i32, i32)> = origins.iter().copied().collect();
    assert_eq!(distinct.len(), origins.len(), "no column twice");
    assert!(ENTRY.iter().all(|c| !distinct.contains(c)));
    let end_column: i32 = 448; // the walk ends at x 463.5
    let reach = i32::try_from(radius).unwrap();
    for x in (0..=end_column + reach).step_by(16) {
        for z in (0..=128).step_by(16) {
            let origin = (x, z);
            if !ENTRY.contains(&origin) {
                assert!(distinct.contains(&origin), "column {origin:?} on the way");
            }
        }
    }
    assert!(
        distinct
            .iter()
            .all(|&(x, z)| (-16..=end_column + reach).contains(&x) && (0..=128).contains(&z)),
        "nothing past the radius"
    );

    // The blobs are one flat column at the entry's height: grass on stone, sky above.
    let blobs: HashMap<Vec<u8>, usize> = got.iter().fold(HashMap::new(), |mut acc, (_, b)| {
        *acc.entry(b.clone()).or_default() += 1;
        acc
    });
    assert_eq!(
        blobs.len(),
        1,
        "every generated column carries the same bytes"
    );
    let flat = KiwiColumn::decode(&kiwi::inflate_column(&got[0].1).unwrap()).unwrap();
    assert!(flat.anchors.is_empty());
    for (x, z) in [(0, 0), (8, 3), (15, 15)] {
        assert_eq!(flat.top_solid_y(x, z), Some(GROUND));
        assert_eq!(flat.cell(x, GROUND, z).unwrap().kind, 2);
        assert_eq!(flat.cell(x, GROUND - 1, z).unwrap().kind, 3);
        assert_eq!(flat.cell(x, GROUND + 1, z).map(|c| c.kind), Some(0));
        assert_eq!(flat.cell(x, GROUND + 1, z).unwrap().light & 0x0F, 15);
    }
    walker.close().await;
}
