//! Captured world-entry content end to end: a shared entry file in the format `trvcap
//! world-entry --without-own-entity` writes (`trv-world-entry/2`), loaded into trvd with
//! players it builds, reaches a client through a real world login with trvd's world id, entity
//! id and account id put in and the player's own entity built into it. The file is synthetic;
//! every value is made up.

mod support;

use std::io::Write;
use std::net::SocketAddr;
use std::path::Path;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::wire::{Reader, put_varint, zigzag_encode};
use libretrv_codec::{Message, RawField, RawMessage};
use libretrvd::reading;
use libretrvd::world::content::CapturedEntryContent;

use support::*;

const EMAIL: &str = "captured@example.invalid";
/// The capture's own entity and world id, a non-player entity and a world service.
const OWN: u64 = 424_242;
const WORLD: i64 = -81_000;
const NPC: u64 = 7_001;
const SERVICE: u64 = 1;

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

/// An entity blob: kind byte, zigzag id, then `rest`.
fn blob(kind: u8, id: u64, rest: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    put_varint(&mut out, zigzag_encode(id as i64));
    out.extend_from_slice(rest);
    out
}

fn header_id(bytes: &[u8]) -> u64 {
    u64::try_from(Reader::new(&bytes[1..]).read_zigzag().unwrap()).unwrap()
}

fn line(phase: &str, message: &RawMessage, subst: &str) -> String {
    format!(
        r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}","subst":[{subst}]}}"#,
        message.type_id,
        b64(&message.encode().unwrap())
    )
}

/// A shared hub entry: one map column, the world object and a spawn, then a world service with
/// entity id 1, an account-bearing message and the own `WORLD_LOCAL_PLAYER_LOADED` without its
/// entity, marked for trvd's builder.
fn write_content(path: &Path) {
    let column = RawMessage {
        type_id: wire::WorldMapData::TYPE_ID,
        fields: vec![
            RawField::uint(0, 16),
            RawField::uint(1, 32),
            RawField::bytes(2, vec![0x78, 0x01, 0x03, 0x00]),
        ],
    };
    let mut object = vec![0x04];
    object.extend(WORLD.to_le_bytes());
    object.extend(b"\x04$Hub");
    let data = RawMessage {
        type_id: wire::WorldData::TYPE_ID,
        fields: vec![RawField::int(0, WORLD), RawField::bytes(1, object)],
    };
    let spawn = RawMessage {
        type_id: wire::WorldSpawnEntity::TYPE_ID,
        fields: vec![
            RawField::uint(0, NPC),
            RawField::bytes(1, blob(0x4e, NPC, b"\x02\x2e\x00")),
            RawField::uint(3, 48),
        ],
    };
    let service = RawMessage {
        type_id: wire::WorldServiceState::TYPE_ID,
        fields: vec![
            RawField::uint(0, SERVICE),
            RawField::bytes(1, blob(0x36, SERVICE, b"\x00\x1e")),
            RawField::text(2, "exampleservice"),
        ],
    };
    let permission = RawMessage {
        type_id: wire::WorldPermissionState::TYPE_ID,
        fields: vec![RawField::uint(0, 10_000_001), RawField::uint(1, 3)],
    };
    let loaded = RawMessage {
        type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
        fields: vec![RawField::uint(0, OWN)],
    };
    let mut own_line = line("player_loaded", &loaded, r#"{"field":0,"kind":"entity"}"#);
    own_line.pop();
    own_line.push_str(r#","own_entity":"built"}"#);
    let lines = [
        format!(
            r#"{{"type":"meta","format":"trv-world-entry/2","own_entity":{OWN},"own_entity_source":"built","complete":true,"missing":[]}}"#
        ),
        line("map_data", &column, ""),
        line(
            "world_data",
            &data,
            r#"{"field":0,"kind":"world"},{"field":1,"kind":"world_fixed64","at":1}"#,
        ),
        line(
            "world_data",
            &spawn,
            r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"}"#,
        ),
        line(
            "player_loaded",
            &service,
            r#"{"field":0,"kind":"entity"},{"field":1,"kind":"entity_header"}"#,
        ),
        line(
            "player_loaded",
            &permission,
            r#"{"field":0,"kind":"account"}"#,
        ),
        own_line,
        r#"{"type":"end","messages":6,"bytes":0}"#.to_owned(),
    ];
    let mut file = std::fs::File::create(path).unwrap();
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn captured_content_reaches_the_client_with_trvds_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.jsonl");
    write_content(&path);
    let content = CapturedEntryContent::load(&path).unwrap();
    assert_eq!(content.summary().player_loaded, 3);
    assert!(content.is_shared());
    let harness = Harness::start_with(Options {
        content: Some(support::entry::built(&path)),
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_301;
    let account = harness.allow_and_skip(glyph, "Captured").await;
    let session = as_login(&harness, glyph, EMAIL).await.ok().unwrap();
    let world_id = session.assignment.world_id;
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let world = world_login_flow(addr, glyph, EMAIL, session.resp1, 9)
        .await
        .ok()
        .unwrap();

    // Map data: trvd's own ack-ack at once, the captured column only after WORLD_DATA.
    let mut mapdata = Client::connect(addr).await;
    mapdata
        .send(&post_login_ack(glyph, 9, world.login_finished))
        .await;
    mapdata.expect(wire::WorldPostLoginAckAck::TYPE_ID).await;

    // The channel join: the world object names the world id of the assignment.
    let mut conn = world.conn;
    conn.send(&RawMessage {
        type_id: wire::WorldChannelJoin::TYPE_ID,
        fields: vec![RawField::int(0, world_id)],
    })
    .await;
    let data = conn.expect(wire::WorldData::TYPE_ID).await;
    assert_eq!(
        data.field(0).unwrap().value.as_int(),
        Some(i128::from(world_id))
    );
    let object = data.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!(object[1..9], world_id.to_le_bytes());
    assert_eq!(&object[9..], b"\x04$Hub");
    let spawn = conn.expect(wire::WorldSpawnEntity::TYPE_ID).await;
    assert_eq!(
        spawn.field(0).unwrap().value.as_int(),
        Some(i128::from(NPC))
    );
    let column = mapdata.expect(wire::WorldMapData::TYPE_ID).await;
    assert_eq!(column.field(0).unwrap().value.as_int(), Some(16));

    // After WORLD_READY: the world's clock before the service, the permission state keyed by
    // the own entity's social id (the local account id, which the client XORs its access levels
    // with), and the own entity trvd built, under its id, which lies above every captured id.
    conn.send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    conn.expect(wire::World004dba16::TYPE_ID).await;
    let service = conn.expect(wire::WorldServiceState::TYPE_ID).await;
    let permission = conn.expect(wire::WorldPermissionState::TYPE_ID).await;
    assert_eq!(
        permission.field(0).unwrap().value.as_int(),
        Some(i128::from(account))
    );
    let loaded = conn.expect(wire::WorldLocalPlayerLoaded::TYPE_ID).await;
    let entity = reading::parse_local_player_loaded(&loaded).unwrap();
    assert!(
        entity > OWN,
        "player entity {entity} not above the captured ids"
    );
    let own = loaded.field(2).unwrap().value.as_bytes().unwrap();
    assert_eq!(header_id(own), entity);
    assert_eq!(libretrv_entity::rules::check_own_player(own), []);
    assert!(!own.windows(8).any(|w| w == OWN.to_le_bytes()));
    // The service keeps its captured id: trvd's players never take one.
    let service_id = u64::try_from(service.field(0).unwrap().value.as_int().unwrap()).unwrap();
    let service_blob = service.field(1).unwrap().value.as_bytes().unwrap();
    assert_eq!((service_id, header_id(service_blob)), (SERVICE, SERVICE));
    // The respawn gate open, then `OnLoginBonus`.
    conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    conn.stays_open(std::time::Duration::from_millis(100)).await;
    drop(session);
}
