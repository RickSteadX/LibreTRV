//! Block edits end to end (docs/showcase.md step W5): two players in the hub, the builder's
//! client sending the events the real client sends (`BeginOrQueueInteraction` with the held item,
//! then `SetPlacement`, `DamageBlocks` and `ConfirmBlockDestruction` item RPCs), and both map-data
//! connections receiving the block changes and the block damage; the protected plaza puts the
//! block back for the builder alone; a restart keeps the edits and a player who enters again is
//! sent them; `!probe` reaches its admin alone. Blocks come from the placeholder palette.

mod support;

use std::time::Duration;

use trove_codec::generated::exe_103_457 as wire;
use trove_codec::{Blob, Message, RawMessage};
use troved::world::net_event::{self, Param};
use troved::{protocol, reading};

use support::*;

const EMAIL_A: &str = "builder.a@example.invalid";
const EMAIL_B: &str = "watcher.b@example.invalid";
const BUILDER: u64 = 900_000_000_000_601;
const WATCHER: u64 = 900_000_000_000_602;

/// The builder's local account id: a fresh store gives the first account it allows id 1.
const BUILDER_ACCOUNT: i64 = 1;

/// The held item's entity id; troved does not read it.
const ITEM: i64 = 77_001;
/// The placeholder palette's colour block, as the held item names it.
const BLOCK_ITEM: &str = "placeable/block/color/placeholder_plaza";
/// Its cell: kind 24, and its value 0x808080 as the data word.
const BLOCK_CELL: (u16, u32, u16) = (24, 0x80_8080, 0);
/// Air as troved puts it back: sky light 15.
const AIR_CELL: (u16, u32, u16) = (0, 0, 15);

/// Where the builder stands outside the plaza (x 47 to 79), on the flat hub's ground (top y 84).
const OUTSIDE: [f32; 3] = [103.5, 85.0, 64.5];
/// The hub's spawn, in the plaza.
const SPAWN: [f32; 3] = [63.5, 85.0, 64.5];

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

/// `SetPlacement` of a block at `pos` (container 201, component 50), as S1 shows it.
fn place(actor: u64, counter: i64, pos: [i64; 3]) -> RawMessage {
    let payload = [
        Param::Vec3(pos),
        Param::Vec3(pos),
        Param::Int(0),
        Param::Int(0),
    ];
    item_rpc(actor, net_event::SET_PLACEMENT, 50, counter, &payload, 201)
}

/// One changed cell: its block, and its kind, data word and light.
type Changed = ([i32; 3], (u16, u32, u16));

/// The next `MAPDATA_BLOCK_CHANGE` on a map-data connection, cell by cell.
async fn expect_block_change(conn: &mut Client) -> Vec<Changed> {
    let message = conn.expect(wire::MapdataBlockChange::TYPE_ID).await;
    let (corner, cells) = reading::parse_block_change(&message).expect("a block change");
    cells
        .into_iter()
        .map(|cell| {
            let i = i32::from(cell.cell);
            let pos = [
                corner[0] + i % 16,
                corner[1] + i / 256,
                corner[2] + i / 16 % 16,
            ];
            (pos, (cell.kind, cell.data, cell.light))
        })
        .collect()
}

/// The next `MAPDATA_BLOCK_DAMAGE`: block, amount, maximum health and hitter.
async fn expect_block_damage(conn: &mut Client) -> ([i32; 3], i32, Option<u32>, Option<u64>) {
    let message = conn.expect(wire::MapdataBlockDamage::TYPE_ID).await;
    let damage = wire::MapdataBlockDamage::from_raw(&message).unwrap();
    (
        [damage.x, damage.y, damage.z].map(|v| v.unwrap_or(0)),
        damage.amount.unwrap_or(0),
        damage.max_health,
        damage.actor_entity_id,
    )
}

/// The next message on `player`'s world connection: an update of its own entity (its build bag).
async fn expect_own_update(player: &mut Player) {
    let update = player.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    let entity = update.field(0).and_then(|field| field.value.as_int());
    assert_eq!(entity, Some(i128::from(player.entity)));
}

/// Moves `player` to `at` and waits until `watcher` saw it, so the world has it there.
async fn move_to(player: &mut Player, watcher: &mut Player, at: [f32; 3], time: f64) {
    player
        .world
        .send(&movement_update(player.entity, at, time))
        .await;
    expect_confirm(&mut player.world, player.entity).await;
    let (entity, position, _) = expect_moved(&mut watcher.world).await;
    assert_eq!((entity, position), (player.entity, at));
}

/// Two players in the hub, each told of the other.
async fn two_players(harness: &Harness) -> (Player, Player) {
    harness.allow_and_skip(BUILDER, "Builder").await;
    harness.allow_and_skip(WATCHER, "Watcher").await;
    let mut a = enter(harness, BUILDER, EMAIL_A, 31).await;
    let mut b = enter(harness, WATCHER, EMAIL_B, 32).await;
    assert_eq!(expect_arrival(&mut b.world).await.0, a.entity);
    assert_eq!(expect_arrival(&mut a.world).await.0, b.entity);
    (a, b)
}

/// The begin of an interaction is shown to the other player, and nothing else of it.
async fn expect_begun(watcher: &mut Player, actor: u64) {
    let (who, name, _) = server_event(&watcher.world.expect(wire::WorldNetEvent::TYPE_ID).await);
    assert_eq!((who, name.as_str()), (actor, net_event::BEGIN_INTERACTION));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocks_placed_and_broken_reach_both_players_and_the_plaza_puts_them_back() {
    let mut harness = Harness::start().await;
    let (mut a, mut b) = two_players(&harness).await;
    move_to(&mut a, &mut b, OUTSIDE, 1.0).await;

    // A block from the inventory: the begin is shown, never cancelled; SetPlacement places it,
    // both map-data connections get the change, and one leaves the builder's build bag.
    a.world.send(&begin(a.entity, 1, BLOCK_ITEM)).await;
    expect_begun(&mut b, a.entity).await;
    let placed = [105, 85, 64];
    a.world.send(&place(a.entity, 1, [105, 85, 64])).await;
    for player in [&mut a, &mut b] {
        assert_eq!(
            expect_block_change(&mut player.mapdata).await,
            [(placed, BLOCK_CELL)]
        );
    }
    expect_own_update(&mut a).await;

    // The block tool wears it down and takes it away: the colour block holds 50 (FACT,
    // docs/research/protocol-map/mining.md section 2.1), less than one hit of the tool (100 at
    // troved's stat 14), so both see the hit of its 50 with the tool's power, then air.
    a.world
        .send(&begin(a.entity, 2, net_event::DELETE_BLOCK_ITEM))
        .await;
    expect_begun(&mut b, a.entity).await;
    let hit = [Param::List(vec![Param::Vec3([105, 85, 64])])];
    a.world
        .send(&item_rpc(a.entity, "DamageBlocks", 69, 2, &hit, 202))
        .await;
    let builder = a.entity;
    for player in [&mut a, &mut b] {
        let damage = expect_block_damage(&mut player.mapdata).await;
        assert_eq!(damage, (placed, 50, Some(300), Some(builder)));
        assert_eq!(
            expect_block_change(&mut player.mapdata).await,
            [(placed, AIR_CELL)]
        );
    }
    // The client's own confirm then finds air: the builder gets the cell again, nothing breaks
    // twice.
    let target = [Param::Vec3([105, 85, 64])];
    a.world
        .send(&item_rpc(
            a.entity,
            "ConfirmBlockDestruction",
            69,
            2,
            &target,
            202,
        ))
        .await;
    assert_eq!(
        expect_block_change(&mut a.mapdata).await,
        [(placed, AIR_CELL)]
    );

    // In the protected plaza: the builder alone gets the cell back, air where it placed, the
    // floor where it broke one.
    move_to(&mut a, &mut b, SPAWN, 2.0).await;
    a.world.send(&begin(a.entity, 3, BLOCK_ITEM)).await;
    expect_begun(&mut b, a.entity).await;
    a.world.send(&place(a.entity, 3, [64, 85, 66])).await;
    assert_eq!(
        expect_block_change(&mut a.mapdata).await,
        [([64, 85, 66], AIR_CELL)]
    );
    a.world
        .send(&item_rpc(
            a.entity,
            "ConfirmBlockDestruction",
            69,
            2,
            &[Param::Vec3([64, 84, 66])],
            202,
        ))
        .await;
    let floor = expect_block_change(&mut a.mapdata).await;
    assert_eq!(floor.len(), 1);
    assert_eq!(floor[0].0, [64, 84, 66]);
    assert_ne!(floor[0].1.0, 0, "the plaza's floor comes back");
    b.mapdata.stays_open(Duration::from_millis(300)).await;

    // A block that stays: kept through a restart, and sent to a player who enters again.
    move_to(&mut a, &mut b, OUTSIDE, 3.0).await;
    a.world.send(&place(a.entity, 1, [104, 85, 66])).await;
    for player in [&mut a, &mut b] {
        assert_eq!(
            expect_block_change(&mut player.mapdata).await,
            [([104, 85, 66], BLOCK_CELL)]
        );
    }
    drop((a, b));
    harness.restart().await;
    // Both stored edits share a chunk: the block taken away (air, stored as an edit too) and the
    // block that stays, in cell order.
    let mut again = enter(&harness, WATCHER, EMAIL_B, 33).await;
    assert_eq!(
        expect_block_change(&mut again.mapdata).await,
        [(placed, AIR_CELL), ([104, 85, 66], BLOCK_CELL)]
    );
    again.mapdata.stays_open(Duration::from_millis(200)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_mode_and_a_probe_answer_their_player() {
    let harness = Harness::start_with(Options {
        chat_accounts: vec![BUILDER_ACCOUNT],
        ..Options::default()
    })
    .await;
    let (mut a, mut b) = two_players(&harness).await;

    // Build mode: the quick-slot component with the mode, to the player and the other.
    a.world
        .send(&client_event(
            a.entity,
            net_event::SET_MODE,
            &[Param::Int(1)],
            Some(net_event::QUICK_SLOT_COMPONENT_ID),
        ))
        .await;
    let expected = protocol::build_mode_update(a.entity, 1).encode().unwrap();
    for player in [&mut a, &mut b] {
        let update = player.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
        assert_eq!(update.encode().unwrap(), expected);
    }

    // !probe 2 1 0: one cell 2 blocks ahead (facing +z, no SetInput yet) and 1 up, to the admin
    // alone; nothing stored.
    a.as_conn.send(&chat_line("!probe 2 1 0")).await;
    let reply = expect_system_line(&mut a.as_conn).await;
    assert!(reply.starts_with("Probe at 63, 86, 66"), "{reply}");
    assert_eq!(
        expect_block_change(&mut a.mapdata).await,
        [([63, 86, 66], (2, 1, 0))]
    );
    b.mapdata.stays_open(Duration::from_millis(300)).await;
    // The other player may not.
    b.as_conn.send(&chat_line("!probe 2 1 0")).await;
    a.mapdata.stays_open(Duration::from_millis(300)).await;
}
