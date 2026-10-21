//! Map streaming end to end: a trove-client enters a hub whose captured entry sends four map
//! columns, walks east, and is sent the columns along its way: flat ground at the entry's height,
//! or the captured columns of a map-column file where it has them. The entry file, the map-column
//! file and their columns are synthetic, built here ([`support::columns`]). The protection switch
//! sends the hub entry's columns opened, to the players present and to those who enter.

mod support;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use trove_admin::results::WorldProtectionReport;
use trove_admin::{Request, WorldName, WorldProtectionParams, WorldRef};
use trove_client::{Event, Movement, Vec3};
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::{Message, RawMessage};
use trove_content::kiwi::{self, Cell, KiwiColumn};
use troved::world::content::CapturedEntryContent;
use troved::{CapturedColumns, MapStreamSettings};

use support::columns::{
    PLAZA_CELL, ground_blob, plaza_blob, write_captured, write_entry, write_entry_columns,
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
async fn a_walk_east_is_sent_flat_ground_at_the_entrys_height() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_entry(&path, &ENTRY, GROUND);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_walk_east_is_sent_the_captured_columns_where_the_file_has_them() {
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join("entry.jsonl");
    write_entry(&entry, &ENTRY, GROUND);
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
        content: Some(Arc::new(CapturedEntryContent::load(&entry).unwrap())),
        map_stream: Some(MapStreamSettings {
            radius,
            unload: false,
        }),
        map_columns: Some(Arc::new(columns)),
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
            blob.as_slice(),
            captured_blob.as_ref(),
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
async fn the_protection_switch_reaches_the_players_present_and_those_who_enter() {
    // The entry: ground columns owned by 1 without field 5, and a plaza at (48, 64), kind 23 with
    // bit 30, owned by 1 with field 5, as the official hub centre.
    let mut columns: Vec<RawMessage> = ENTRY
        .iter()
        .map(|&(x, z)| troved::protocol::map_column(x, z, ground_blob(GROUND), None, true))
        .collect();
    let overrides = (0..16)
        .map(|_| troved::protocol::override_lists(&[]))
        .collect();
    columns[2] = troved::protocol::map_column(48, 64, plaza_blob(GROUND), Some(overrides), true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_entry_columns(&path, &columns);
    let harness = Harness::start_with(Options {
        content: Some(Arc::new(CapturedEntryContent::load(&path).unwrap())),
        map_stream: Some(MapStreamSettings {
            radius: 16,
            unload: false,
        }),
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
            &present.mapdata.expect(wire::WorldMapData::TYPE_ID).await,
            column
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
    assert_eq!(back[&(48, 64)], columns[2]);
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
