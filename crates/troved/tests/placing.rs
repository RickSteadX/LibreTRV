//! Placed objects end to end (docs/showcase.md step W7): the placer's client sends what the real
//! client sends for a crafting station from its inventory (`BeginOrQueueInteraction` with the held
//! item, then a `SetPlacement` item RPC), and the station's spawn reaches the placer's world
//! connection and a trove-client watching in the same hub. A restart keeps it: entering again,
//! both are shown it after their entry. The placer breaks it with the block tool, and both see it
//! go; an admin's `!pickup` takes the nearest object. Items and prefabs are the placeholder
//! content's.

mod support;

use std::time::Duration;

use trove_client::Event;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Blob, Message, RawMessage};
use trove_store::Store;
use troved::reading;
use troved::world::net_event::{self, Param};
use troved::world::tables::PLACEHOLDER_OBJECTS;

use support::e2e::{drain_until, login};
use support::*;

const EMAIL_A: &str = "placer.a@example.invalid";
const PLACER: u64 = 900_000_000_000_801;
const WATCHER: u64 = 900_000_000_000_802;
/// The placer's local account id: a fresh store gives the first account it allows id 1.
const PLACER_ACCOUNT: i64 = 1;

/// The held item's entity id; troved does not read it.
const ITEM: i64 = 78_001;
/// The placeholder's crafting station item, and the world entity its object is spawned from.
const STATION_ITEM: &str = PLACEHOLDER_OBJECTS[0].0;
const STATION: &str = PLACEHOLDER_OBJECTS[0].1;
/// The placeholder's decoration item, spawned from itself.
const PLANT_ITEM: &str = PLACEHOLDER_OBJECTS[1].0;

/// Where the placer stands, outside the plaza (x 47 to 79), on the flat hub's ground (top y 84).
const OUTSIDE: [f32; 3] = [103.5, 85.0, 64.5];
/// The station's cell, and where it stands: the centre of the cell's floor.
const CELL: [i32; 3] = [105, 85, 64];
const STANDS: [f32; 3] = [105.5, 85.0, 64.5];
/// Air as troved puts it back: sky light 15.
const AIR_CELL: (u16, u32, u16) = (0, 0, 15);

/// A net event as the real client sends it, field 4 the handling component (`None` for 0).
fn client_event(actor: u64, name: &str, params: &[Param], component: Option<u32>) -> RawMessage {
    wire::WorldNetEvent {
        entity_id: actor,
        params: Blob::new("NetEventParams", net_event::encode_params(params)),
        event_name: name.to_owned(),
        event_constant: component,
        ..Default::default()
    }
    .to_raw()
}

/// `BeginOrQueueInteraction (item, counter, path)`, no field 4.
fn begin(actor: u64, counter: i64, path: &str) -> RawMessage {
    client_event(
        actor,
        net_event::BEGIN_OR_QUEUE_INTERACTION,
        &[
            Param::Int64(ITEM),
            Param::Int64(counter),
            Param::Text(path.as_bytes().to_vec().into()),
        ],
        None,
    )
}

/// `ReceiveItemRPCFromClient (item, rpc, component, counter, payload·00)`, field 4 the container.
fn item_rpc(
    actor: u64,
    rpc: &str,
    component: i64,
    counter: i64,
    payload: &[Param],
    container: u32,
) -> RawMessage {
    let mut bytes = net_event::encode_params(payload);
    bytes.push(0x00);
    client_event(
        actor,
        net_event::RECEIVE_ITEM_RPC_FROM_CLIENT,
        &[
            Param::Int64(ITEM),
            Param::Text(rpc.as_bytes().to_vec().into()),
            Param::Int(component),
            Param::Int64(counter),
            Param::Text(bytes.into()),
        ],
        Some(container),
    )
}

/// `SetPlacement` at `pos` (container 201, component 50) with the S1 station's ints, (0, 1).
fn place(actor: u64, counter: i64, pos: [i64; 3]) -> RawMessage {
    let payload = [
        Param::Vec3(pos),
        Param::Vec3(pos),
        Param::Int(0),
        Param::Int(1),
    ];
    item_rpc(actor, net_event::SET_PLACEMENT, 50, counter, &payload, 201)
}

/// The next placed object spawned on a world connection: its entity, prefab and position.
async fn expect_object(conn: &mut Client) -> (u64, String, [f32; 3]) {
    let message = conn.expect(wire::WorldSpawnEntity::TYPE_ID).await;
    let shown = reading::parse_object_spawn(&message).expect("a placed object");
    (
        shown.entity,
        shown.asset_path.unwrap_or_default(),
        shown.position.expect("a position"),
    )
}

/// The next entity taken away on a world connection.
async fn expect_gone(conn: &mut Client) -> u64 {
    let message = conn.expect(wire::WorldEntityPosition::TYPE_ID).await;
    reading::parse_object_despawn(&message).expect("an entity taken away")
}

/// The next spawn a trove-client reports, skipping its other events: entity, prefab, position.
async fn watched_spawn(session: &mut trove_client::Session) -> (u64, String, [f32; 3]) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        match session.poll_event(deadline).await {
            Ok(Some(Event::EntitySpawned {
                entity_id: Some(entity),
                asset_path: Some(path),
                position: Some(at),
                is_self: false,
            })) => return (entity, path, [at.x, at.y, at.z]),
            Ok(Some(_)) => {}
            other => panic!("no spawn for the watcher: {other:?}"),
        }
    }
}

/// The next entity a trove-client reports gone, skipping its other events.
async fn watched_gone(session: &mut trove_client::Session) -> u64 {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        match session.poll_event(deadline).await {
            Ok(Some(Event::EntityLeft { entity_id, .. })) => return entity_id,
            Ok(Some(_)) => {}
            other => panic!("nothing gone for the watcher: {other:?}"),
        }
    }
}

/// The next message on `player`'s world connection: an update of its own entity (its build bag).
async fn expect_own_update(player: &mut Player) {
    let update = player.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    let entity = update.field(0).and_then(|field| field.value.as_int());
    assert_eq!(entity, Some(i128::from(player.entity)));
}

/// Moves `player` to `at` and waits for the confirmation, so the world has it there.
async fn move_to(player: &mut Player, at: [f32; 3], time: f64) {
    player
        .world
        .send(&movement_update(player.entity, at, time))
        .await;
    expect_confirm(&mut player.world, player.entity).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_placed_object_reaches_both_players_outlives_a_restart_and_breaks() {
    let mut harness = Harness::start_with(Options {
        chat_accounts: vec![PLACER_ACCOUNT],
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(PLACER, "Placer").await;
    harness.allow_and_skip(WATCHER, "Watcher").await;
    let mut a = enter(&harness, PLACER, EMAIL_A, 51).await;
    let mut watcher = login(&harness, WATCHER).await;
    expect_arrival(&mut a.world).await;
    move_to(&mut a, OUTSIDE, 1.0).await;

    // A station from the inventory: never cancelled; SetPlacement places it, its spawn reaches
    // the placer and the watcher alike, turned by the fourth parameter, and one leaves the
    // placer's build bag.
    a.world.send(&begin(a.entity, 1, STATION_ITEM)).await;
    a.world.send(&place(a.entity, 1, [105, 85, 64])).await;
    let (station, path, at) = expect_object(&mut a.world).await;
    assert_eq!((path.as_str(), at), (STATION, STANDS));
    expect_own_update(&mut a).await;
    assert_eq!(
        watched_spawn(&mut watcher).await,
        (station, STATION.to_owned(), STANDS)
    );
    let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
    drain_until(&mut watcher, deadline).await;
    watcher.close().await;
    drop(a);

    // A restart keeps it: entering again, the placer is shown it after its entry (a new entity
    // id, as ids are not kept), and so is the watcher.
    harness.restart().await;
    let mut a = enter(&harness, PLACER, EMAIL_A, 52).await;
    let (station, path, at) = expect_object(&mut a.world).await;
    assert_eq!((path.as_str(), at), (STATION, STANDS));
    let mut watcher = login(&harness, WATCHER).await;
    assert_eq!(
        watched_spawn(&mut watcher).await,
        (station, STATION.to_owned(), STANDS)
    );
    expect_arrival(&mut a.world).await;

    // The block tool breaks it: both see it go, and the cell is air.
    move_to(&mut a, OUTSIDE, 2.0).await;
    a.world
        .send(&begin(a.entity, 2, net_event::DELETE_BLOCK_ITEM))
        .await;
    a.world
        .send(&item_rpc(
            a.entity,
            net_event::CONFIRM_BLOCK_DESTRUCTION,
            69,
            2,
            &[Param::Vec3([105, 85, 64])],
            202,
        ))
        .await;
    assert_eq!(expect_gone(&mut a.world).await, station);
    assert_eq!(watched_gone(&mut watcher).await, station);
    let message = a.mapdata.expect(wire::MapdataBlockChange::TYPE_ID).await;
    let (corner, cells) = reading::parse_block_change(&message).expect("a block change");
    assert_eq!(cells.len(), 1);
    let i = i32::from(cells[0].cell);
    assert_eq!(
        [
            corner[0] + i % 16,
            corner[1] + i / 256,
            corner[2] + i / 16 % 16
        ],
        CELL
    );
    assert_eq!((cells[0].kind, cells[0].data, cells[0].light), AIR_CELL);

    // A decoration, taken by the admin's !pickup; the inventory is not credited.
    a.world.send(&begin(a.entity, 3, PLANT_ITEM)).await;
    a.world.send(&place(a.entity, 3, [104, 85, 66])).await;
    let (plant, path, _) = expect_object(&mut a.world).await;
    assert_eq!(path, PLANT_ITEM);
    expect_own_update(&mut a).await;
    a.as_conn.send(&chat_line("!pickup")).await;
    assert_eq!(
        expect_system_line(&mut a.as_conn).await,
        format!("Picked up {PLANT_ITEM} at 104, 85, 66. Your inventory is not credited.")
    );
    assert_eq!(expect_gone(&mut a.world).await, plant);
    a.as_conn.send(&chat_line("!pickup")).await;
    assert_eq!(
        expect_system_line(&mut a.as_conn).await,
        "No placed object is within reach."
    );
    let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
    drain_until(&mut watcher, deadline).await;
    watcher.close().await;
    drop(a);
    harness.stop().await;

    // Nothing is stored any more; the player's own placing and breaking left no audit row, the
    // admin's pick-up one, as the server naming the account.
    let mut store = Store::open(&harness.db_path).unwrap();
    let hub = store.worlds().list().unwrap()[0].id;
    assert!(store.objects().list(hub).unwrap().is_empty());
    let rows = store.audit().tail(20, Some("world.")).unwrap();
    let objects: Vec<(&str, &str)> = rows
        .iter()
        .filter(|row| row.action.contains("objects"))
        .map(|row| (row.action.as_str(), row.note.as_deref().unwrap_or_default()))
        .collect();
    assert_eq!(
        objects,
        [(
            "world.remove_objects",
            "picked up in chat by account:1; 1 removed, 0 missing"
        )]
    );
    assert!(
        rows.iter()
            .filter(|row| row.action.contains("objects"))
            .all(|row| row.actor.kind_str() == "server")
    );
}
