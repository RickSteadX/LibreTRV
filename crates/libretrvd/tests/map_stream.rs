//! Map streaming end to end. A libretrv-client enters a hub whose shared entry sends four map
//! columns (trvd builds its players into it). It walks east and is sent the columns along its way.
//! By default these are the plaza's columns as captured and generated ground behind them
//! (`world.map_beyond: generated`). With `world.map_beyond: captured`, they are flat ground at the
//! entry's height, or the captured columns of a map-column file where it has them, as before world
//! generation.

mod support;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use libretrv_admin::results::WorldProtectionReport;
use libretrv_admin::{Request, WorldName, WorldProtectionParams, WorldRef};
use libretrv_client::{Event, Movement, Vec3};
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_content::kiwi::{self, Cell, KiwiColumn};
use libretrv_world::stream::stream_offsets;
use libretrvd::{CapturedColumns, MapBeyond, MapStreamSettings};

use support::columns::{
    PLAZA_CELL, ground_blob, plaza_blob, write_captured, write_shared_entry,
    write_shared_entry_columns,
};
use support::e2e::{drain_until, login};
use support::*;

/// The entry's ground: grass at this height over stone, sky above.
const GROUND: usize = 40;
/// The entry's columns, around the hub's spawn column (63, 64).
const ENTRY: [(i32, i32); 4] = [(48, 48), (64, 48), (48, 64), (64, 64)];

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
async fn walk_east_gets_flat_ground() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_shared_entry(&path, &ENTRY, GROUND);
    let radius = 64;
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&path)),
        map_stream: Some(MapStreamSettings { radius }),
        map_beyond: Some(MapBeyond::Captured),
        ..Options::default()
    })
    .await;
    // libretrv-world stands players on the entry's ground.
    assert_eq!(harness.server().worlds()[0].spawn, [63, 41, 64]);
    let glyph = 900_000_000_000_401;
    harness.allow_and_skip(glyph, "Walker").await;
    let mut walker = login(&harness, glyph).await;

    // Movement updates as the real client sends them, moving or not. A few stand at the spawn
    // while the first columns come. Then 8 blocks a step for 400 blocks east (much faster than
    // a run), then a few standing again.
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
    assert_eq!(
        notices, 0,
        "nothing tells the client a column was forgotten"
    );

    // Every column along the way, within the circle of the radius around a column of the path,
    // came once; the entry's did not, and nothing past the circles came.
    let origins: Vec<(i32, i32)> = got.iter().map(|(origin, _)| *origin).collect();
    let distinct: HashSet<(i32, i32)> = origins.iter().copied().collect();
    assert_eq!(distinct.len(), origins.len(), "no column twice");
    assert!(ENTRY.iter().all(|c| !distinct.contains(c)));
    let end_column: i32 = 448; // the walk ends at x 463.5
    let reach = i32::try_from(radius).unwrap();
    let on_the_way: HashSet<(i32, i32)> = (48..=end_column)
        .step_by(16)
        .flat_map(|here| {
            stream_offsets(radius)
                .into_iter()
                .map(move |[dx, dz]| (here + 16 * dx, 64 + 16 * dz))
        })
        .filter(|origin| !ENTRY.contains(origin))
        .collect();
    assert_eq!(distinct, on_the_way);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn walk_east_gets_captured_columns() {
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join("entry.jsonl");
    write_shared_entry(&entry, &ENTRY, GROUND);
    // Captured columns east of the entry, their ground 10 higher, and one at an entry origin,
    // which the entry's own column keeps.
    const CAPTURED_GROUND: usize = 50;
    let captured: Vec<(i32, i32)> = vec![(80, 48), (80, 64), (96, 48), (96, 64), (112, 64)];
    let mut file: Vec<(i32, i32, usize)> = captured
        .iter()
        .map(|&(x, z)| (x, z, CAPTURED_GROUND))
        .collect();
    file.push((64, 64, 70));
    let columns_path = dir.path().join("hub.map-columns.jsonl");
    write_captured(&columns_path, &file);
    let columns = CapturedColumns::load(&columns_path).unwrap();
    assert_eq!(columns.summary().columns, 6);

    let radius = 32;
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&entry)),
        map_stream: Some(MapStreamSettings { radius }),
        map_columns: Some(Arc::new(columns)),
        map_beyond: Some(MapBeyond::Captured),
        ..Options::default()
    })
    .await;
    // The spawn stays on the entry's ground.
    assert_eq!(harness.server().worlds()[0].spawn, [63, 41, 64]);
    let glyph = 900_000_000_000_402;
    harness.allow_and_skip(glyph, "Strider").await;
    let mut walker = login(&harness, glyph).await;

    let mut got = Vec::new();
    let mut notices = 0;
    let start = Vec3::new(63.5, 41.0, 64.5);
    let steps: i32 = 12;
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

    let by_origin: HashMap<(i32, i32), Vec<u8>> = got.iter().cloned().collect();
    assert_eq!(by_origin.len(), got.len(), "no column twice");
    assert!(
        ENTRY.iter().all(|c| !by_origin.contains_key(c)),
        "the entry's own stay sent once"
    );
    let captured_blob = ground_blob(CAPTURED_GROUND);
    for origin in &captured {
        let blob = by_origin
            .get(origin)
            .unwrap_or_else(|| panic!("captured column {origin:?} streamed"));
        assert_eq!(
            kiwi::inflate_column(blob).unwrap(),
            kiwi::inflate_column(&captured_blob).unwrap(),
            "{origin:?} as captured"
        );
    }
    // Everywhere else the flat column at the entry's height.
    let flat: Vec<&(i32, i32)> = by_origin
        .keys()
        .filter(|origin| !captured.contains(origin))
        .collect();
    assert!(!flat.is_empty());
    for origin in flat {
        let column =
            KiwiColumn::decode(&kiwi::inflate_column(&by_origin[origin]).unwrap()).unwrap();
        assert_eq!(column.top_solid_y(4, 4), Some(GROUND), "{origin:?} flat");
    }
    walker.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn draw_distance_bounds_stream() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_shared_entry(&path, &ENTRY, GROUND);
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&path)),
        map_stream: Some(MapStreamSettings { radius: 160 }),
        map_beyond: Some(MapBeyond::Captured),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_409;
    harness.allow_and_skip(glyph, "Shortsighted").await;
    let mut walker = login(&harness, glyph).await;
    // Standing at the spawn, in the column (48, 64), every column due comes.
    async fn stand(walker: &mut libretrv_client::Session) -> Vec<((i32, i32), Vec<u8>)> {
        let (mut got, mut notices) = (Vec::new(), 0);
        for _ in 0..12 {
            let step = Movement {
                position: Vec3::new(63.5, 41.0, 64.5),
                velocity: Vec3::new(0.0, 0.0, 0.0),
            };
            walker.send_movement(&step).await.unwrap();
            let deadline = tokio::time::Instant::now() + Duration::from_millis(60);
            columns_in(&drain_until(walker, deadline).await, &mut got, &mut notices);
        }
        got
    }
    let square = |(x, z): (i32, i32)| ((x - 48) / 16).pow(2) + ((z - 64) / 16).pow(2);
    // The client tells 96 (the radius is 160): six columns, not ten.
    walker.set_draw_distance(96).await.unwrap();
    let near = stand(&mut walker).await;
    assert!(near.iter().all(|&(origin, _)| square(origin) <= 36));
    assert!(near.iter().any(|&(origin, _)| origin == (144, 64)));
    // 128: the ring out to eight columns, nothing twice.
    walker.set_draw_distance(128).await.unwrap();
    let ring = stand(&mut walker).await;
    assert!(ring.iter().any(|&(origin, _)| square(origin) == 64));
    assert!(ring.iter().all(|&(origin, _)| square(origin) <= 64));
    let mut all: Vec<(i32, i32)> = near
        .iter()
        .chain(&ring)
        .map(|(origin, _)| *origin)
        .collect();
    let count = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), count, "no column twice");
    walker.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn later_columns_are_compressed() {
    use libretrv_frame::Flag::{Deflated, Plain};
    use support::e2e::{Dir, Leg, Tap, client_config, login_with, untouched};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_shared_entry(&path, &ENTRY, GROUND);
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&path)),
        map_stream: Some(MapStreamSettings { radius: 32 }),
        map_beyond: Some(MapBeyond::Captured),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_408;
    harness.allow_and_skip(glyph, "Squeezed").await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut walker = login_with(tap.as_addr(), client_config(glyph)).await;
    let (mut got, mut notices) = (Vec::new(), 0);
    for n in 0..8 {
        let step = Movement {
            position: Vec3::new(63.5 + 16.0 * n as f32, 41.0, 64.5),
            velocity: Vec3::new(40.0, 0.0, 0.0),
        };
        walker.send_movement(&step).await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(80);
        columns_in(
            &drain_until(&mut walker, deadline).await,
            &mut got,
            &mut notices,
        );
    }
    // The entry plain, as the official server sent its columns; every frame after it
    // compressed (world.map_deflate), and the client read the columns in them.
    let framing = tap.framing(Leg::MapData, Dir::ToClient);
    let column = |flag| (flag, vec!["WORLD_MAP_DATA".to_owned()]);
    let mut entry = vec![(Plain, vec!["WORLD_POST_LOGIN_ACK_ACK".to_owned()])];
    entry.extend(ENTRY.iter().map(|_| column(Plain)));
    assert_eq!(framing[..entry.len()], entry);
    let after = &framing[entry.len()..];
    assert!(after.iter().all(|frame| frame.0 == Deflated), "{after:?}");
    let names = after.iter().flat_map(|frame| frame.1.iter());
    assert!(names.clone().all(|name| name == "WORLD_MAP_DATA"));
    assert_eq!(names.count(), got.len());
    // A batch shares a frame, as the official server sent 12 to 25 columns a frame.
    assert!(after.iter().any(|frame| frame.1.len() > 1));
    assert!(got.len() > 8);
    for (origin, blob) in &got {
        let column = KiwiColumn::decode(&kiwi::inflate_column(blob).unwrap()).unwrap();
        assert_eq!(column.top_solid_y(4, 4), Some(GROUND), "{origin:?}");
    }
    walker.close().await;
}

/// A captured column as trvd sends it, its column inflated ([`content`]): the same, but its
/// field 3 in its cells. The entry's overrides here change no cell, so the column stays the
/// captured one.
fn as_the_model_sends(captured: &RawMessage) -> RawMessage {
    let mut message = content(captured);
    message.fields.retain(|field| field.num != 3);
    message
}

/// `message` with its column inflated: trvd compresses the hub's own columns at zlib's best
/// level, so their content, not their bytes, is the captured one.
fn content(message: &RawMessage) -> RawMessage {
    let mut message = message.clone();
    for field in &mut message.fields {
        if let (2, Some(blob)) = (field.num, field.value.as_bytes()) {
            *field = libretrv_codec::RawField::bytes(2, kiwi::inflate_column(blob).unwrap());
        }
    }
    message
}

/// The ground cell of a `WORLD_MAP_DATA`'s column at local (3, 3), its owner fields 4 and 5.
fn ground_of(message: &RawMessage) -> (Cell, Option<i128>, Option<i128>) {
    let mut typed = message.clone();
    typed.fields.retain(|field| field.num != 4);
    let data = wire::WorldMapData::from_raw(&typed).unwrap();
    let column = KiwiColumn::decode(&kiwi::inflate_column(&data.column).unwrap()).unwrap();
    let int = |n| message.field(n).and_then(|field| field.value.as_int());
    (column.cell(3, GROUND, 3).unwrap(), int(4), int(5))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protection_switch_reaches_all() {
    // The entry: ground columns owned by 1 without field 5, and a plaza at (48, 64), kind 23 with
    // bit 30, owned by 1 with field 5, as the official hub centre.
    let mut columns: Vec<RawMessage> = ENTRY
        .iter()
        .map(|&(x, z)| libretrvd::protocol::map_column(x, z, ground_blob(GROUND), None, true))
        .collect();
    let overrides = (0..16)
        .map(|_| libretrvd::protocol::override_lists(&[]))
        .collect();
    columns[2] = libretrvd::protocol::map_column(48, 64, plaza_blob(GROUND), Some(overrides), true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_shared_entry_columns(&path, &columns);
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&path)),
        map_stream: Some(MapStreamSettings { radius: 16 }),
        map_beyond: Some(MapBeyond::Captured),
        ..Options::default()
    })
    .await;
    let (first, second) = (900_000_000_000_403, 900_000_000_000_404);
    harness.allow_and_skip(first, "Present").await;
    harness.allow_and_skip(second, "Later").await;

    // Protection on: the entry as captured (`enter` read its first column).
    let mut present = enter(&harness, first, "present@example.invalid", 41).await;
    for column in &columns[1..] {
        assert_eq!(
            content(&present.mapdata.expect(wire::WorldMapData::TYPE_ID).await),
            as_the_model_sends(column)
        );
    }

    // Protection off: the player present gets the entry's columns again, opened.
    let mut admin = harness.admin().await;
    let hub = WorldRef::Name(WorldName::new("hub").unwrap());
    let report: WorldProtectionReport = admin
        .call_as(&Request::WorldProtection(WorldProtectionParams {
            world: hub.clone(),
            enabled: false,
        }))
        .await
        .unwrap();
    assert!(report.changed && !report.world.protection);
    let mut again = HashMap::new();
    for _ in 0..ENTRY.len() {
        let message = present.mapdata.expect(wire::WorldMapData::TYPE_ID).await;
        let data = wire::WorldMapData::from_raw(&message).unwrap();
        again.insert((data.x.unwrap_or(0), data.z.unwrap_or(0)), message);
    }
    assert_eq!(again.len(), ENTRY.len());
    let opened = Cell {
        kind: 24,
        data: 0x2012_3456,
        light: 0,
    };
    assert_eq!(ground_of(&again[&(48, 64)]), (opened, None, Some(1)));
    let (grass, owner, set) = ground_of(&again[&(64, 48)]);
    assert_eq!((grass.kind, owner, set), (2, None, Some(1)));

    // A player who enters now gets the entry opened too.
    let mut later = enter(&harness, second, "later@example.invalid", 42).await;
    let entry: Vec<RawMessage> = next_columns(&mut later, ENTRY.len() - 1).await;
    assert_eq!(entry[1], again[&(48, 64)]);
    assert!(entry.iter().all(|m| m.field(4).is_none()));

    // Protection on again: the player present gets the plaza as captured.
    let report: WorldProtectionReport = admin
        .call_as(&Request::WorldProtection(WorldProtectionParams {
            world: hub,
            enabled: true,
        }))
        .await
        .unwrap();
    assert!(report.changed && report.world.protection);
    let mut back = HashMap::new();
    for _ in 0..ENTRY.len() {
        let message = present.mapdata.expect(wire::WorldMapData::TYPE_ID).await;
        let data = wire::WorldMapData::from_raw(&message).unwrap();
        back.insert((data.x.unwrap_or(0), data.z.unwrap_or(0)), message);
    }
    assert_eq!(content(&back[&(48, 64)]), as_the_model_sends(&columns[2]));
    assert_eq!(ground_of(&back[&(48, 64)]), (PLAZA_CELL, Some(1), Some(1)));
}

/// The next `count` map columns on `player`'s map-data connection.
async fn next_columns(player: &mut Player, count: usize) -> Vec<RawMessage> {
    let mut columns = Vec::with_capacity(count);
    for _ in 0..count {
        columns.push(player.mapdata.expect(wire::WorldMapData::TYPE_ID).await);
    }
    columns
}

/// A map column a client was sent: its origin, its blob, whether it carried an owner and field 3.
type Sent = ((i32, i32), Vec<u8>, bool, bool);

/// Every map column in `events`.
fn every_column(events: &[Event], into: &mut Vec<Sent>) {
    for event in events {
        if let Event::MapColumn {
            x,
            z,
            column,
            overrides,
            entry,
        } = event
        {
            into.push(((*x, *z), column.as_bytes().to_vec(), *entry, *overrides));
        }
    }
}

/// Walks `walker` from the hub's spawn `steps` steps of 8 blocks east, standing a while before and
/// after, and returns every column it was sent on the way.
async fn walk_east(walker: &mut libretrv_client::Session, steps: i32) -> Vec<Sent> {
    let mut got = Vec::new();
    let start = Vec3::new(63.5, 41.0, 64.5);
    for n in -8..=steps + 8 {
        let x = start.x + 8.0 * n.clamp(0, steps) as f32;
        let step = Movement {
            position: Vec3::new(x, start.y, start.z),
            velocity: Vec3::new(40.0, 0.0, 0.0),
        };
        walker.send_movement(&step).await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(60);
        every_column(&drain_until(walker, deadline).await, &mut got);
    }
    // Standing at the end until the last columns are in.
    for _ in 0..10 {
        let end = Movement {
            position: Vec3::new(start.x + 8.0 * steps as f32, start.y, start.z),
            velocity: Vec3::new(0.0, 0.0, 0.0),
        };
        walker.send_movement(&end).await.unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(100);
        every_column(&drain_until(walker, deadline).await, &mut got);
    }
    got
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn walk_east_gets_generated_ground() {
    // The entry: a plaza of two columns around the spawn, (48, 64) and (64, 64), owned by 1 with
    // field 5 as the official hub centre is. Their ground is grass at 40. North of it are two
    // columns owned by 1 without field 5, which protects nothing: generated over.
    let overrides = || {
        (0..16)
            .map(|_| libretrvd::protocol::override_lists(&[]))
            .collect()
    };
    let columns: Vec<RawMessage> = ENTRY
        .iter()
        .map(|&(x, z)| {
            if z == 64 {
                libretrvd::protocol::map_column(x, z, ground_blob(GROUND), Some(overrides()), true)
            } else {
                libretrvd::protocol::map_column(x, z, ground_blob(GROUND), None, true)
            }
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_shared_entry_columns(&path, &columns);
    let radius = 64;
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&path)),
        map_stream: Some(MapStreamSettings { radius }),
        ..Options::default()
    })
    .await;
    // libretrv-world stands players on the plaza's ground.
    assert_eq!(harness.server().worlds()[0].spawn, [63, 41, 64]);

    // The entry: the plaza's columns as the model encodes them (the captured ones without their
    // field 3, which changes no cell), the other two generated, without an owner. `enter` read
    // the first, (48, 48).
    let (raw, walker_glyph, second_glyph) = (
        900_000_000_000_405,
        900_000_000_000_406,
        900_000_000_000_407,
    );
    harness.allow_and_skip(raw, "Arrival").await;
    let mut arrival = enter(&harness, raw, "arrival@example.invalid", 43).await;
    let entry = next_columns(&mut arrival, ENTRY.len() - 1).await;
    let generated = &entry[0];
    let typed = wire::WorldMapData::from_raw(generated).unwrap();
    assert_eq!((typed.x, typed.z), (Some(64), Some(48)));
    assert!(generated.field(3).is_none() && generated.field(4).is_none());
    assert!(generated.field(5).is_none());
    assert_ne!(
        typed.column,
        ground_blob(GROUND),
        "generated, not the captured ground"
    );
    assert_eq!(content(&entry[1]), as_the_model_sends(&columns[2]));
    assert_eq!(content(&entry[2]), as_the_model_sends(&columns[3]));

    // A walk east: every column generated, none twice, none of the entry's again.
    harness.allow_and_skip(walker_glyph, "Wanderer").await;
    let mut walker = login(&harness, walker_glyph).await;
    let got = walk_east(&mut walker, 50).await;
    let by_origin: HashMap<(i32, i32), Vec<u8>> = got
        .iter()
        .map(|(origin, blob, _, _)| (*origin, blob.clone()))
        .collect();
    assert_eq!(by_origin.len(), got.len(), "no column twice");
    assert!(ENTRY.iter().all(|c| !by_origin.contains_key(c)));
    assert!(
        got.iter().all(|(_, _, owned, field_3)| !owned && !field_3),
        "no owner, no field 3"
    );
    let end_column: i32 = 448; // the walk ends at x 463.5
    let reach = i32::try_from(radius).unwrap();
    for [dx, dz] in stream_offsets(radius) {
        let (x, z) = (end_column + 16 * dx, 64 + 16 * dz);
        assert!(by_origin.contains_key(&(x, z)), "column {x},{z} at the end");
    }
    assert!(
        by_origin
            .keys()
            .all(|&(x, z)| (-16..=end_column + reach).contains(&x) && (0..=128).contains(&z)),
        "nothing past the radius"
    );
    // Rolling ground: the heights vary and keep within 16 of the plaza's edge, 40; right
    // behind the plaza's east side the ground meets it.
    let column_of = |origin: (i32, i32)| {
        KiwiColumn::decode(&kiwi::inflate_column(&by_origin[&origin]).unwrap()).unwrap()
    };
    let mut tops = std::collections::BTreeSet::new();
    for &origin in by_origin.keys() {
        let column = column_of(origin);
        assert!(column.anchors.is_empty());
        for (x, z) in [(0, 0), (8, 8), (15, 3)] {
            let top = column.top_solid_y(x, z).unwrap();
            assert!((24..=56).contains(&top), "{origin:?} {x},{z}: {top}");
            assert_eq!(column.cell(x, top, z).unwrap().kind, 2, "grass on top");
            assert_eq!(column.cell(x, top, z).unwrap().data & 0x4000_0000, 0);
            tops.insert(top);
        }
    }
    assert!(tops.len() > 6, "rolling ground: {tops:?}");
    let seam = column_of((80, 64));
    for z in 0..16 {
        let top = seam.top_solid_y(0, z).unwrap();
        assert!((39..=41).contains(&top), "the seam at 80,{}: {top}", 64 + z);
    }
    let blobs: HashSet<&Vec<u8>> = by_origin.values().collect();
    assert!(blobs.len() > by_origin.len() / 2, "columns of their own");

    // The client asks for a column it was sent, as the real one asks for a gap: it comes again,
    // alone and the same; one it was never sent does not come.
    let gap = (end_column, 64);
    walker.request_column(gap.0, gap.1).await.unwrap();
    walker.request_column(4096, 4096).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    let mut asked = Vec::new();
    every_column(&drain_until(&mut walker, deadline).await, &mut asked);
    assert_eq!(
        asked.len(),
        1,
        "{:?}",
        asked.iter().map(|c| c.0).collect::<Vec<_>>()
    );
    assert_eq!(asked[0].0, gap);
    assert_eq!(asked[0].1, by_origin[&gap]);

    // A second player walking part of the way gets the same bytes.
    harness.allow_and_skip(second_glyph, "Follower").await;
    let mut follower = login(&harness, second_glyph).await;
    let again = walk_east(&mut follower, 16).await;
    assert!(!again.is_empty());
    for (origin, blob, _, _) in &again {
        if let Some(first) = by_origin.get(origin) {
            assert_eq!(first, blob, "{origin:?} the same on a second connection");
        }
    }
    let shared = again
        .iter()
        .filter(|(origin, _, _, _)| by_origin.contains_key(origin))
        .count();
    assert!(shared > 50, "the walks share {shared} columns");
    walker.close().await;
    follower.close().await;
}

/// The archive hub (`TRV_DUNGEON_ARCHIVE`): trvd builds its entry and stamps the winter kit whole
/// on generated ground. A player entering it is sent the kit's columns, the spawn's first, the
/// hub's definition and its services, and stands on the kit's floor.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_archive_hub_serves_its_kit() {
    use libretrv_world::hub_plaza::{HUB_KIT_ORIGIN, hub_origins};
    use libretrvd::world::content::{HubData, PlayerBuilder, archive_hub_entry};
    let Some(archive) = std::env::var_os("TRV_DUNGEON_ARCHIVE") else {
        return;
    };
    let data = HubData::builtin();
    let kit = data.pinned("2020_winter");
    let folder = std::path::Path::new(&archive)
        .join(&data.folder)
        .join(&kit.folder);
    let limits = libretrv_content::dungeon::KitLimits::DEFAULT;
    let read = libretrv_content::dungeon::load_named(&folder, &kit.pieces, &limits).unwrap();
    let origins = hub_origins(&read, HUB_KIT_ORIGIN).unwrap();
    let (content, _) = archive_hub_entry(data, &kit, &origins, None).unwrap();
    let players = Arc::new(PlayerBuilder::synthetic());
    let entry = libretrvd::HubEntry::new(&content, players, None).unwrap();
    let plaza = libretrvd::world::columns::HubPlaza {
        kit: Arc::new(read),
        known: Arc::default(),
        archive: Some(libretrv_world::hub_ground::HubGround::named(&kit.ground)),
    };
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(entry)),
        hub_plaza: Some(plaza),
        map_stream: Some(MapStreamSettings { radius: 64 }),
        ..Options::default()
    })
    .await;
    assert_eq!(harness.server().worlds()[0].spawn, [63, 85, 64]);

    let glyph = 900_000_000_000_411;
    harness.allow_and_skip(glyph, "Visitor").await;
    let session = as_login(&harness, glyph, "visitor@example.invalid")
        .await
        .ok()
        .unwrap();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let world = world_login_flow(addr, glyph, "visitor@example.invalid", session.resp1, 47)
        .await
        .ok()
        .unwrap();
    let mut mapdata = mapdata_flow(addr, glyph, 47, world.login_finished)
        .await
        .ok()
        .unwrap();
    let mut conn = world.conn;
    conn.send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    let world_data = conn.expect(wire::WorldData::TYPE_ID).await;
    let definition = libretrvd::reading::parse_world_data(&world_data).expect("a definition");
    assert_eq!(
        (definition.name.as_str(), definition.scenario.mode),
        ("$Hub", 10)
    );
    let wanted = data.zones["2020_winter"]
        .iter()
        .map(|zone| zone.key.as_str());
    let keys = definition
        .scenario
        .zones
        .iter()
        .map(|zone| zone.key.as_str());
    assert!(keys.eq(wanted));

    // Every column of the manifest, the spawn's first, each with its cells.
    let mut sent = Vec::new();
    while sent.len() < origins.len() {
        let message = mapdata.next().await;
        if message.type_id == wire::WorldMapData::TYPE_ID {
            let column = wire::WorldMapData::from_raw(&message).unwrap();
            assert!(!column.column.is_empty(), "a column without its cells");
            sent.push([column.x.unwrap_or(0), column.z.unwrap_or(0)]);
        }
    }
    assert_eq!(sent[0], [48, 64]);
    sent.sort_unstable();
    assert_eq!(sent, origins);

    // The services, then the own line.
    let mut services = 0;
    loop {
        let message = conn.next().await;
        match message.type_id {
            wire::WorldServiceState::TYPE_ID => services += 1,
            wire::WorldLocalPlayerLoaded::TYPE_ID => break,
            _ => {}
        }
    }
    assert_eq!(services, data.services.len());
    drop(session);
}
