//! Blueprint stamps end to end (docs/showcase.md steps W6 and W7): an admin's `!stamp` of a
//! synthetic blueprint, its `!unstamp` and a second stamp, which outlives a restart (a player who
//! enters again is sent its blocks and its object, while `!unstamp` has nothing to take back), with
//! the chat replies and the audit rows; and without blueprints or rights nothing is stamped. Blocks
//! come from the placeholder palette; the blueprint is built here.

mod support;

use std::sync::Arc;
use std::time::Duration;

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_content::blueprint::{Blueprint, BlueprintEntity, Colour, Voxel};
use trove_store::Store;
use troved::{Blueprints, reading};

use support::*;

const EMAIL_ADMIN: &str = "stamper.a@example.invalid";
const EMAIL_AGAIN: &str = "stamper.b@example.invalid";
const ADMIN: u64 = 900_000_000_000_701;
const WATCHER: u64 = 900_000_000_000_702;
/// The admin's local account id: a fresh store gives the first account it allows id 1.
const ADMIN_ACCOUNT: i64 = 1;

/// Where the admin stands, outside the plaza (x 47 to 79), on the flat hub's ground (top y 84);
/// without a facing it looks along +z.
const OUTSIDE: [f32; 3] = [103.5, 85.0, 64.5];

/// The placeholder palette's cells as the overrides carry them: kind, the whole data word (the
/// material's value as it is) and light 0. Its colour block is 0x808080, its glass 0x2d3b92, its
/// metal 0xc0c0c0.
const COLOUR: (u16, u32, u16) = (24, 0x80_8080, 0);
const GLASS: (u16, u32, u16) = (18, 0x2d_3b92, 0);
const METAL: (u16, u32, u16) = (24, 0xc0_c0c0, 0);
const AIR: (u16, u32, u16) = (0, 0, 15);

fn voxel(pos: [i32; 3], block_type: u16, [r, g, b]: [u8; 3], flags: u8) -> Voxel {
    Voxel {
        pos,
        block_type,
        colour: Colour { r, g, b },
        flags,
    }
}

/// The prefab the hut's placed object names: the placeholder station's world entity.
const STATION: &str = troved::world::tables::PLACEHOLDER_OBJECTS[0].1;

/// The record of a placed object naming `path` in its field 6, the usual form.
fn record(pos: [i32; 3], path: &str) -> BlueprintEntity {
    let mut data = vec![0x68, u8::try_from(path.len()).unwrap()];
    data.extend_from_slice(path.as_bytes());
    data.push(0x1E);
    BlueprintEntity { pos, data }
}

/// A small hut: two solid red voxels, a glass one above, a metal one behind, an anchor (left out
/// as a block) and two entity records on it, a bare one and one naming the station, which
/// becomes a placed object.
fn hut() -> Blueprint {
    Blueprint {
        version: 5,
        origin: Some([0, 0, 0]),
        bounds: None,
        voxels: vec![
            voxel([0, 0, 0], 21, [200, 30, 30], 0),
            voxel([1, 0, 0], 21, [200, 30, 30], 0),
            voxel([0, 0, 1], 21, [190, 190, 200], 1),
            voxel([0, 1, 0], 18, [40, 60, 150], 4),
            voxel([1, 1, 0], 5, [0, 0, 0], 8),
        ],
        entities: vec![
            BlueprintEntity {
                pos: [1, 1, 0],
                data: vec![0x1E],
            },
            record([1, 1, 0], STATION),
        ],
    }
}

/// The next placed object spawned on a world connection: its entity, prefab and position.
async fn expect_object(conn: &mut Client) -> (u64, String, [f32; 3]) {
    let message = conn.expect(wire::WorldSpawnEntity::TYPE_ID).await;
    let shown = reading::parse_object_spawn(&message).expect("a placed object");
    let at = shown.position.expect("a position");
    (shown.entity, shown.asset_path.unwrap_or_default(), at)
}

/// The next entity taken away on a world connection.
async fn expect_gone(conn: &mut Client) -> u64 {
    let message = conn.expect(wire::WorldEntityPosition::TYPE_ID).await;
    reading::parse_object_despawn(&message).expect("an entity taken away")
}

/// One changed cell: its block, and its kind, data word and light.
type Changed = ([i32; 3], (u16, u32, u16));

/// The admin's feet are at (103, 85, 64); the hut's voxels span x 0 to 1 and z 0 to 1, so its
/// origin goes 2 blocks ahead, at (103, 85, 66), centred across. In position order.
const HUT: [Changed; 4] = [
    ([103, 85, 66], COLOUR),
    ([103, 85, 67], METAL),
    ([103, 86, 66], GLASS),
    ([104, 85, 66], COLOUR),
];

/// The cells of the next `MAPDATA_BLOCK_CHANGE` on a map-data connection, in position order.
async fn expect_block_change(conn: &mut Client) -> Vec<Changed> {
    let message = conn.expect(wire::MapdataBlockChange::TYPE_ID).await;
    let ([x, y, z], cells) = reading::parse_block_change(&message).expect("a block change");
    let mut cells: Vec<Changed> = (cells.into_iter())
        .map(|cell| {
            let i = i32::from(cell.cell);
            let block = [x + i % 16, y + i / 256, z + i / 16 % 16];
            (block, (cell.kind, cell.data, cell.light))
        })
        .collect();
    cells.sort_unstable();
    cells
}

async fn say(player: &mut Player, line: &str) -> String {
    player.as_conn.send(&chat_line(line)).await;
    expect_system_line(&mut player.as_conn).await
}

/// The prefab and position of the hut's object: the anchor's cell (104, 86, 66).
const OBJECT: (&str, [f32; 3]) = (STATION, [104.5, 86.0, 66.5]);

/// Stamps the hut in front of the admin, the only player there, and returns its object's entity.
async fn stamp_hut(admin: &mut Player) -> u64 {
    assert_eq!(
        say(admin, "!stamp E_TEST_HUT").await,
        "Stamped E_TEST_HUT at 103, 85, 66, turned 0: 4 blocks placed, 1 anchors and markers left \
         out, 1 objects placed, 1 objects not placed (refused, on a taken cell or without a \
         prefab); shown to 1 player(s). !unstamp takes it back."
    );
    assert_eq!(expect_block_change(&mut admin.mapdata).await, HUT);
    let (entity, path, at) = expect_object(&mut admin.world).await;
    assert_eq!((path.as_str(), at), OBJECT);
    entity
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stamp_outlives_a_restart() {
    let mut harness = Harness::start_with(Options {
        chat_accounts: vec![ADMIN_ACCOUNT],
        blueprints: Some(Arc::new(Blueprints::from_blueprints([(
            "e_test_hut",
            hut(),
        )]))),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(ADMIN, "Stamper").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_ADMIN, 41).await;
    let moved = movement_update(admin.entity, OUTSIDE, 1.0);
    admin.world.send(&moved).await;
    expect_confirm(&mut admin.world, admin.entity).await;
    assert_eq!(
        say(&mut admin, "!blueprints E_TEST").await,
        "e_test_hut (1 of 1)."
    );
    let entity = stamp_hut(&mut admin).await;

    // Taken back: the ground as it was (air above the flat floor), then the object's cell (air
    // already).
    assert_eq!(
        say(&mut admin, "!unstamp").await,
        "Took E_TEST_HUT back: 4 blocks restored, 1 objects removed."
    );
    assert_eq!(expect_gone(&mut admin.world).await, entity);
    let air: Vec<Changed> = HUT.iter().map(|&(pos, _)| (pos, AIR)).collect();
    assert_eq!(expect_block_change(&mut admin.mapdata).await, air);
    assert_eq!(
        expect_block_change(&mut admin.mapdata).await,
        [([104, 86, 66], AIR)]
    );
    stamp_hut(&mut admin).await;
    drop(admin);

    // A restart keeps the stamp: entering again, the stored blocks follow the map data. The last
    // stamp itself is not kept.
    harness.restart().await;
    let mut again = enter(&harness, ADMIN, EMAIL_ADMIN, 42).await;
    assert_eq!(expect_block_change(&mut again.mapdata).await, HUT);
    let (_, path, at) = expect_object(&mut again.world).await;
    assert_eq!((path.as_str(), at), OBJECT);
    assert_eq!(
        say(&mut again, "!unstamp").await,
        "You have no stamp to take back."
    );
    drop(again);
    harness.stop().await;

    // Each stamp and take-back left one row for its blocks and one for its objects, as the
    // server, naming the account.
    let mut store = Store::open(&harness.db_path).unwrap();
    let rows = store.audit().tail(20, Some("world.")).unwrap();
    let notes = |kind: &str| -> Vec<String> {
        (rows.iter())
            .filter(|row| row.action.contains(kind))
            .inspect(|row| assert_eq!(row.actor.kind_str(), "server"))
            .map(|row| format!("{} {}", row.action, row.note.as_deref().unwrap_or_default()))
            .collect()
    };
    let by = "asked in chat by account:1";
    let stamped = format!("E_TEST_HUT at 103, 85, 66 turned 0; {by}");
    let taken = format!("E_TEST_HUT taken back; {by}");
    let blocks = format!("world.stamp {stamped}; 4 changed, 0 unchanged, 0 refused");
    let unstamp = format!("world.unstamp {taken}; 4 restored, 0 kept, 0 refused");
    assert_eq!(notes("stamp"), [blocks.clone(), unstamp, blocks]);
    let placed = format!("world.place_objects {stamped}; 1 placed, 0 refused");
    let removed = format!("world.remove_objects {taken}; 1 removed, 0 missing");
    assert_eq!(notes("objects"), [placed.clone(), removed, placed]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_blueprints_or_rights_nothing_is_stamped() {
    let harness = Harness::start_with(Options {
        chat_accounts: vec![ADMIN_ACCOUNT],
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(ADMIN, "Stamper").await;
    harness.allow_and_skip(WATCHER, "Watcher").await;
    let mut admin = enter(&harness, ADMIN, EMAIL_ADMIN, 43).await;
    let mut other = enter(&harness, WATCHER, EMAIL_AGAIN, 44).await;
    expect_arrival(&mut admin.world).await;
    expect_arrival(&mut other.world).await;
    assert_eq!(
        say(&mut admin, "!stamp e_test_hut").await,
        "No blueprints are loaded (troved reads them from the install)."
    );
    assert_eq!(
        say(&mut admin, "!blueprints e_").await,
        "No blueprints are loaded (troved reads them from the install)."
    );
    assert_eq!(
        say(&mut admin, "!stamp e_test_hut 45").await,
        "Usage: !stamp <blueprint> [0|90|180|270]; !blueprints <prefix> lists the names."
    );
    // Another account's `!` line is no command: chat, which comes back as its line, and no
    // blocks.
    other.as_conn.send(&chat_line("!stamp e_test_hut")).await;
    assert_eq!(
        expect_player_line(&mut other.as_conn).await,
        said("Watcher", "!stamp e_test_hut", HUB_SAY)
    );
    other.as_conn.stays_open(Duration::from_millis(300)).await;
    admin.mapdata.stays_open(Duration::from_millis(100)).await;
}
