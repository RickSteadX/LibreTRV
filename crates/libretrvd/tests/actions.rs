//! The game actions end to end, with the small protocol client and two players in the hub: the
//! world ping and clock, a mount the other player sees, jumps, glides and facing relayed, and
//! interactions cancelled or carried out (docs/research/s7-net-events.md;
//! `crates/libretrvd/src/world/actions.rs`).

mod support;

use std::time::{Duration, Instant};

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Blob, Message, RawMessage};
use libretrvd::Timeouts;
use libretrvd::protocol;
use libretrvd::reading::{self, ActionUpdate};
use libretrvd::world::net_event::{self, Param};

use support::*;

const EMAIL_A: &str = "actor.a@example.invalid";
const EMAIL_B: &str = "actor.b@example.invalid";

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

fn text(value: &str) -> Param {
    Param::Text(value.as_bytes().to_vec().into())
}

/// A server net event: `(actor, name, field 4, params)`.
fn event_of(message: &RawMessage) -> (u64, String, Option<u32>, Vec<Param>) {
    assert_eq!(message.type_id, wire::WorldNetEvent::TYPE_ID, "a net event");
    let typed = wire::WorldNetEvent::from_raw(message).unwrap();
    let (actor, name, params) = server_event(message);
    (actor, name, typed.event_constant, params)
}

/// The next net event on `conn`.
async fn expect_event(conn: &mut Client) -> (u64, String, Option<u32>, Vec<Param>) {
    event_of(&conn.expect(wire::WorldNetEvent::TYPE_ID).await)
}

/// The next conveyance or hide-mask update on `conn`.
async fn expect_action_update(conn: &mut Client) -> ActionUpdate {
    let message = conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    reading::parse_action_update(&message).expect("a conveyance or hide-mask update")
}

/// The next `actions` conveyance or hide-mask updates and `rigs` rig updates of `conn`, in whatever
/// order they come: the world host's rig update goes after the action's own frames on the
/// rider's connection, and between its relays on the others'.
async fn updates_and_rigs(
    conn: &mut Client,
    actions: usize,
    rigs: usize,
) -> (Vec<ActionUpdate>, Vec<(Vec<u64>, Vec<u64>)>) {
    let (mut updates, mut changes) = (Vec::new(), Vec::new());
    while updates.len() < actions || changes.len() < rigs {
        let message = conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
        match reading::parse_action_update(&message) {
            Some(update) => updates.push(update),
            None => changes.push(rig_change(&message)),
        }
    }
    (updates, changes)
}

/// What an update of the rig alone does: the keys of the parts it removes and of those it puts in.
fn rig_change(message: &RawMessage) -> (Vec<u64>, Vec<u64>) {
    let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let update = libretrv_entity::UpdateView::parse(&run).unwrap();
    let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x50]);
    let parts = update.component(0x50).unwrap().patch(0, 1).unwrap();
    (
        parts.removed,
        parts.entries.iter().map(|(key, _)| *key).collect(),
    )
}

/// Two players in the hub, each told of the other.
async fn two_players(harness: &Harness, glyphs: (u64, u64)) -> (Player, Player) {
    harness.allow_and_skip(glyphs.0, "Rider").await;
    harness.allow_and_skip(glyphs.1, "Watcher").await;
    let mut a = enter(harness, glyphs.0, EMAIL_A, 31).await;
    let mut b = enter(harness, glyphs.1, EMAIL_B, 32).await;
    assert_eq!(expect_arrival(&mut b.world).await.0, a.entity);
    assert_eq!(expect_arrival(&mut a.world).await.0, b.entity);
    (a, b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_world_ping_is_answered_and_the_world_clock_resent() {
    let period = Duration::from_millis(400);
    let harness = Harness::start_with(Options {
        timeouts: Timeouts {
            world_time_sync: period,
            ..timeouts()
        },
        ..Options::default()
    })
    .await;
    let glyph = 900_000_000_000_301;
    harness.allow_and_skip(glyph, "Pinger").await;
    let mut a = enter(&harness, glyph, EMAIL_A, 41).await;
    let entered = Instant::now();

    // The first MovementUpdate in the empty hub shows the clock the entry gave the client; the
    // world clock continues from it.
    let start = 2640.0;
    a.world
        .send(&movement_update(a.entity, [63.5, 85.0, 64.5], start))
        .await;
    a.world
        .send(&client_event(
            a.entity,
            net_event::PING,
            &[Param::F64(77.25), Param::F64(0.0)],
            Some(84),
        ))
        .await;
    // FinishPing closes the server's ping and gets nothing.
    a.world
        .send(&client_event(
            a.entity,
            net_event::FINISH_PING,
            &[Param::F64(1.0), Param::F64(0.5)],
            Some(84),
        ))
        .await;

    let mut confirmed = false;
    let mut pinged = None;
    let mut syncs = Vec::new();
    while !(confirmed && pinged.is_some() && syncs.len() >= 2) {
        let (actor, name, component, params) = expect_event(&mut a.world).await;
        match name.as_str() {
            "Confirm" => confirmed = true,
            // {0: own, 1: (the client's time, the world clock), 4: 84}.
            "Ping" => {
                assert_eq!((actor, component), (a.entity, Some(84)));
                let [Param::F64(client), Param::F64(world)] = params[..] else {
                    panic!("Ping params {params:?}");
                };
                assert_eq!(client, 77.25, "the client's time, echoed");
                pinged = Some(world);
            }
            // {0: 12, 1: (world seconds), 4: 359}, every period after the entry.
            "ReceiveWorldTimeSynchronization" => {
                assert_eq!((actor, component), (12, Some(359)));
                let [Param::F64(world)] = params[..] else {
                    panic!("sync params {params:?}");
                };
                syncs.push((world, entered.elapsed()));
            }
            other => panic!("unexpected {other}"),
        }
    }
    let world = pinged.unwrap();
    assert!((start..start + 5.0).contains(&world), "{world}");
    let (first, at) = syncs[0];
    assert!(
        at >= period / 2,
        "a period after the entry, not at once: {at:?}"
    );
    assert!((start..start + 5.0).contains(&first), "{first}");
    let step = syncs[1].0 - first;
    assert!((0.2..1.5).contains(&step), "one period apart: {step}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mount_is_shown_to_the_rider_and_the_other_player() {
    use libretrvd::world::content::SYNTHETIC_MARK;

    // The real client's mount, all in one frame: the interaction on the mount item (the one the
    // rider chose, the first), then SetClientMounted (2, slot 12) and HideEquipmentSlot (0, 2,
    // reason 1).
    let path = format!("collections/mount/{SYNTHETIC_MARK}_1");
    let harness = Harness::start_with(Options {
        world_content: Some(conveyance(&path)),
        ..Options::default()
    })
    .await;
    let (mut a, mut b) = two_players(&harness, (900_000_000_000_302, 900_000_000_000_303)).await;
    let used = Instant::now();
    for message in [
        client_event(
            a.entity,
            net_event::BEGIN_OR_QUEUE_INTERACTION,
            &[Param::Int64(4242), Param::Int64(1), text(&path)],
            None,
        ),
        client_event(
            a.entity,
            net_event::SET_CLIENT_MOUNTED,
            &[Param::Uint(2), Param::Int(12)],
            Some(81),
        ),
        client_event(
            a.entity,
            net_event::HIDE_EQUIPMENT_SLOT,
            &[Param::Int(0), Param::Uint(2), Param::Int(1)],
            Some(66),
        ),
    ] {
        a.world.send(&message).await;
    }
    // The rider: the mask 1 without a kind (its client picks its own), then the mask, then the
    // mount's CooldownComplete 0.6 s after the use; the world host's update taking the sword
    // off its rig, from its key, comes between them in either order.
    let (updates, rigs) = updates_and_rigs(&mut a.world, 2, 1).await;
    assert_eq!(
        updates[0],
        ActionUpdate {
            entity: a.entity,
            conveyance: None,
            hide_mask: Some(1),
        }
    );
    assert_eq!(updates[1].hide_mask, Some(1));
    assert_eq!(rigs, [(vec![0], vec![])]);
    let (actor, name, component, params) = expect_event(&mut a.world).await;
    assert_eq!(
        (actor, name.as_str(), component),
        (a.entity, "CooldownComplete", Some(137))
    );
    assert_eq!(params, [text(&path), text(""), text("")]);
    assert!(
        used.elapsed() >= Duration::from_millis(550),
        "{:?}",
        used.elapsed()
    );

    // The other player: the interaction's begin, then the same deltas with the slot.
    assert_eq!(
        expect_event(&mut b.world).await,
        (
            a.entity,
            "BeginInteraction".to_owned(),
            None,
            vec![Param::Int64(4242)]
        )
    );
    let (updates, rigs) = updates_and_rigs(&mut b.world, 2, 1).await;
    assert_eq!(
        updates[0],
        ActionUpdate {
            entity: a.entity,
            conveyance: Some((0, Some(12))),
            hide_mask: Some(1),
        }
    );
    assert_eq!(updates[1].hide_mask, Some(1));
    assert_eq!(rigs, [(vec![0], vec![])]);

    // Riding, the mount's launcher begins on the engine, which tells the other player; the rider
    // gets no cancel.
    let begin = [Param::Int64(4343), Param::Int64(2), text(LAUNCHER)];
    a.world
        .send(&client_event(
            a.entity,
            net_event::BEGIN_OR_QUEUE_INTERACTION,
            &begin,
            None,
        ))
        .await;
    assert_eq!(
        expect_event(&mut b.world).await,
        (
            a.entity,
            "BeginInteraction".to_owned(),
            None,
            vec![Param::Int64(4343)]
        )
    );

    // Dismounting: the mask cleared, to both, the other also on foot (-1), and the sword back
    // at its key.
    a.world
        .send(&client_event(
            a.entity,
            net_event::SET_CLIENT_MOUNTED,
            &[Param::Uint(0), Param::Int(12)],
            Some(81),
        ))
        .await;
    let off = |conveyance| ActionUpdate {
        entity: a.entity,
        conveyance,
        hide_mask: Some(0),
    };
    for (conn, told) in [(&mut a.world, None), (&mut b.world, Some((-1, None)))] {
        let (updates, rigs) = updates_and_rigs(conn, 1, 1).await;
        assert_eq!(updates, [off(told)]);
        assert_eq!(rigs, [(vec![], vec![0])]);
    }
    a.world.stays_open(Duration::from_millis(200)).await;
    b.world.stays_open(Duration::from_millis(10)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jumps_glides_and_facing_are_relayed_to_the_other_player() {
    let harness = Harness::start().await;
    let (mut a, mut b) = two_players(&harness, (900_000_000_000_304, 900_000_000_000_305)).await;

    // A jump: DisableWingsMovement and BeginJumpWithId; B gets both in one frame, A nothing.
    a.world
        .send(&client_event(
            a.entity,
            net_event::DISABLE_WINGS_MOVEMENT,
            &[],
            Some(294),
        ))
        .await;
    a.world
        .send(&client_event(
            a.entity,
            net_event::BEGIN_JUMP_WITH_ID,
            &[Param::Int64(1)],
            None,
        ))
        .await;
    let frame = b
        .world
        .read_frame_messages(TIMEOUT)
        .await
        .expect("the jump's frame");
    let relayed: Vec<_> = frame.iter().map(event_of).collect();
    assert_eq!(
        relayed,
        [
            (
                a.entity,
                "DisableWingsMovement".to_owned(),
                Some(294),
                vec![]
            ),
            (
                a.entity,
                "BeginJumpWithId".to_owned(),
                None,
                vec![Param::Int64(1)]
            ),
        ]
    );
    a.world
        .send(&client_event(
            a.entity,
            net_event::END_JUMP_WITH_ID,
            &[Param::Int64(1)],
            None,
        ))
        .await;
    assert_eq!(
        expect_event(&mut b.world).await,
        (
            a.entity,
            "EndJumpWithId".to_owned(),
            None,
            vec![Param::Int64(1)]
        )
    );

    // A glide: A is told no kind, its client picks its own; B gets the wing event, then kind
    // 2 with slot 13.
    a.world
        .send(&client_event(
            a.entity,
            net_event::ENABLE_WINGS_MOVEMENT,
            &[],
            Some(294),
        ))
        .await;
    assert_eq!(expect_action_update(&mut a.world).await.conveyance, None);
    assert_eq!(
        expect_event(&mut b.world).await,
        (
            a.entity,
            "EnableWingsMovement".to_owned(),
            Some(294),
            vec![]
        )
    );
    assert_eq!(
        expect_action_update(&mut b.world).await.conveyance,
        Some((2, Some(13)))
    );
    // The next jump ends the glide: A is on foot again, B sees the wings go.
    a.world
        .send(&client_event(
            a.entity,
            net_event::DISABLE_WINGS_MOVEMENT,
            &[],
            Some(294),
        ))
        .await;
    assert_eq!(expect_action_update(&mut a.world).await.conveyance, None);
    assert_eq!(
        expect_event(&mut b.world).await.1,
        "DisableWingsMovement".to_owned()
    );
    assert_eq!(
        expect_action_update(&mut b.world).await.conveyance,
        Some((-1, None))
    );

    // Facing: SetInput's yaw reaches B as SetRotationLocal, a quaternion about y.
    let input = |yaw: f32| {
        client_event(
            a.entity,
            net_event::SET_INPUT,
            &[
                Param::F32(0.0),
                Param::F32(yaw),
                Param::Int(1),
                Param::F32(1.0),
                Param::F32(0.0),
            ],
            Some(18),
        )
    };
    a.world.send(&input(1.5)).await;
    // Its keys first, forward (1), with the locomotion state they select (2), then the facing.
    let keys = b.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    assert_eq!(reading::parse_input_update(&keys), Some((a.entity, 1, 2)));
    assert_eq!(
        expect_event(&mut b.world).await,
        (
            a.entity,
            "SetRotationLocal".to_owned(),
            Some(23),
            vec![Param::Quat(protocol::yaw_quaternion(1.5))]
        )
    );
    // The same yaw again is not relayed.
    a.world.send(&input(1.5)).await;
    b.world.stays_open(Duration::from_millis(300)).await;
    // Nothing went back to the jumper.
    a.world.stays_open(Duration::from_millis(10)).await;

    // The facing is kept: A's next movement update carries it in the transform, as S1's
    // rotation-carrying updates did.
    a.world
        .send(&movement_update(a.entity, [62.5, 85.0, 63.5], 1.0))
        .await;
    // Its velocity first, as the official relay (SetVelocity), then the transform.
    let velocity = b.world.expect(wire::WorldNetEvent::TYPE_ID).await;
    assert_eq!(
        wire::WorldNetEvent::from_raw(&velocity).unwrap().event_name,
        net_event::SET_VELOCITY
    );
    let moved = b.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    let transform = moved.field(1).unwrap().value.as_bytes().unwrap();
    let yaw = reading::parse_transform_yaw(transform).expect("a facing");
    assert!((yaw - 1.5).abs() < 1e-5, "{yaw}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interactions_are_cancelled_unless_trvd_carries_them_out() {
    let harness = Harness::start().await;
    let (mut a, mut b) = two_players(&harness, (900_000_000_000_306, 900_000_000_000_307)).await;
    let hub_spawn = harness.server().worlds()[0].spawn;

    // A merchant (a world entity, empty path): A's interaction is cancelled at once; B sees it
    // begin, the cancel and its end.
    a.world
        .send(&client_event(
            a.entity,
            net_event::BEGIN_OR_QUEUE_INTERACTION,
            &[Param::Int64(9000), Param::Int64(1), text("")],
            None,
        ))
        .await;
    assert_eq!(
        expect_event(&mut a.world).await,
        (
            a.entity,
            "CancelInteractionRPC".to_owned(),
            None,
            vec![Param::Int64(1)]
        )
    );
    assert_eq!(
        expect_event(&mut b.world).await,
        (
            a.entity,
            "BeginInteraction".to_owned(),
            None,
            vec![Param::Int64(9000)]
        )
    );
    assert_eq!(
        expect_event(&mut b.world).await.1,
        "CancelInteractionRPC".to_owned()
    );
    a.world
        .send(&client_event(
            a.entity,
            net_event::END_OR_QUEUE_INTERACTION,
            &[Param::Int64(1), text("")],
            None,
        ))
        .await;
    assert_eq!(
        expect_event(&mut b.world).await,
        (a.entity, "EndInteraction".to_owned(), None, vec![])
    );

    // The recall to the hub: TeleportTo the spawn 2.1 s after the begin, then the client's
    // FinishTeleport, which gets nothing.
    let begun = Instant::now();
    a.world
        .send(&client_event(
            a.entity,
            net_event::BEGIN_OR_QUEUE_INTERACTION,
            &[Param::Int64(5), Param::Int64(2), text("ability_homeworld")],
            None,
        ))
        .await;
    let (actor, name, component, params) = expect_event(&mut a.world).await;
    assert!(
        begun.elapsed() >= Duration::from_millis(2_000),
        "{:?}",
        begun.elapsed()
    );
    assert_eq!(
        (actor, name.as_str(), component),
        (a.entity, "TeleportTo", None)
    );
    let [Param::Vec3f(to), Param::F32(zero)] = params[..] else {
        panic!("TeleportTo params {params:?}");
    };
    assert_eq!(to.map(|value| value.floor() as i32), hub_spawn);
    assert_eq!(zero, 0.0);
    a.world
        .send(&client_event(
            a.entity,
            net_event::FINISH_TELEPORT,
            &[Param::Vec3f(to)],
            None,
        ))
        .await;
    assert_eq!(
        expect_event(&mut b.world).await.1,
        "BeginInteraction".to_owned()
    );
    a.world.stays_open(Duration::from_millis(200)).await;
    b.world.stays_open(Duration::from_millis(10)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hostile_game_actions_change_nothing_and_close_nothing() {
    let harness = Harness::start().await;
    let (mut a, mut b) = two_players(&harness, (900_000_000_000_308, 900_000_000_000_309)).await;
    let hostile = [
        // Parameters that do not read, or not in the event's layout.
        client_event(a.entity, net_event::PING, &[text("x")], Some(84)),
        client_event(
            a.entity,
            net_event::SET_CLIENT_MOUNTED,
            &[Param::Uint(2)],
            Some(81),
        ),
        client_event(
            a.entity,
            net_event::SET_CLIENT_MOUNTED,
            &[Param::Uint(2), Param::Int(99)],
            Some(81),
        ),
        client_event(
            a.entity,
            net_event::HIDE_EQUIPMENT_SLOT,
            &[Param::Int(0), Param::Uint(2), Param::Int(3)],
            Some(66),
        ),
        client_event(a.entity, net_event::BEGIN_JUMP_WITH_ID, &[], None),
        client_event(
            a.entity,
            net_event::SET_INPUT,
            &[Param::F32(0.0), Param::F32(f32::INFINITY)],
            Some(18),
        ),
        client_event(
            a.entity,
            net_event::BEGIN_OR_QUEUE_INTERACTION,
            &[Param::Int64(1), Param::Int64(2)],
            None,
        ),
        RawMessage {
            type_id: wire::WorldNetEvent::TYPE_ID,
            fields: vec![libretrv_codec::RawField::text(2, "Ping")],
        },
        wire::WorldNetEvent {
            entity_id: a.entity,
            params: Blob::new("NetEventParams", vec![0x16, 0x02, 0xff, 0xff, 0x0f]),
            event_name: "EndJumpWithId".to_owned(),
            event_constant: None,
            ..Default::default()
        }
        .to_raw(),
        // An event trvd does not know, logged by its parameter kinds.
        client_event(
            a.entity,
            "SetAimDirection",
            &[Param::Uint(7), text("seed")],
            Some(1),
        ),
    ];
    for message in &hostile {
        a.world.send(message).await;
    }
    // Nothing was answered or relayed, and both stay connected and in the hub.
    a.world.stays_open(Duration::from_millis(300)).await;
    b.world.stays_open(Duration::from_millis(10)).await;
    harness.wait_for_players(2).await;
    // A valid ping still gets its answer.
    a.world
        .send(&client_event(
            a.entity,
            net_event::PING,
            &[Param::F64(3.0), Param::F64(0.0)],
            Some(84),
        ))
        .await;
    assert_eq!(expect_event(&mut a.world).await.1, "Ping".to_owned());
}

/// The net events on `conn` up to and with the first that `last` names, skipping every other
/// message; their names.
async fn events_until(conn: &mut Client, last: &str) -> Vec<(u64, String, Vec<Param>)> {
    let mut seen = Vec::new();
    loop {
        let message = conn.next().await;
        if message.type_id != wire::WorldNetEvent::TYPE_ID {
            continue;
        }
        let event = server_event(&message);
        let done = event.1 == last;
        seen.push(event);
        if done {
            return seen;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_player_killed_in_pvp_respawns_when_its_client_asks() {
    use libretrv_admin::results::WorldPvpReport;
    use libretrv_admin::{Request, WorldName, WorldPvpParams, WorldRef};

    let harness = Harness::start().await;
    let (mut a, mut b) = two_players(&harness, (900_000_000_000_331, 900_000_000_000_332)).await;
    // B's client has loaded the world, which its first movement says, at the spawn: no strike
    // hurts a player still loading. A sees it move once the world heard it.
    let [x, y, z] = harness.server().worlds()[0].spawn.map(|axis| axis as f32);
    b.world
        .send(&movement_update(b.entity, [x + 0.5, y, z + 0.5], 1.0))
        .await;
    events_until(&mut a.world, net_event::SET_VELOCITY).await;
    let pvp: WorldPvpReport = harness
        .admin()
        .await
        .call_as(&Request::WorldPvp(WorldPvpParams {
            world: WorldRef::Name(WorldName::new("hub").unwrap()),
            enabled: true,
        }))
        .await
        .unwrap();
    assert!(pvp.world.pvp);

    // A's class abilities hit B, who stands beside it at the spawn, until B dies. A lethal hit
    // first leaves it at 1: 0, then 1, then OnDeathSave. Only the next shows 0 alone, with no
    // OnDeathSave, then the dying effects, its death screen and OnPlayerDeath.
    let mut saved = false;
    let mut died = None;
    for counter in 1..=12 {
        a.world
            .send(&client_event(
                a.entity,
                net_event::BEGIN_OR_QUEUE_INTERACTION,
                &[
                    Param::Int64(9001),
                    Param::Int64(counter),
                    text("abilities/knight/shieldbash"),
                ],
                None,
            ))
            .await;
        let hit = events_until(&mut b.world, "CancelFishing").await;
        let healths: Vec<&[Param]> = hit
            .iter()
            .filter(|(_, name, _)| name == "SetHealthLocal")
            .map(|(_, _, params)| &params[..])
            .collect();
        if healths == [[Param::Int64(0)], [Param::Int64(1)]] {
            assert_eq!(events_until(&mut b.world, "OnDeathSave").await.len(), 1);
            saved = true;
        } else if healths == [[Param::Int64(0)]] {
            died = Some(Instant::now());
            break;
        }
    }
    assert!(saved, "B died unsaved");
    let died = died.expect("B still lives after twelve abilities");
    let death: Vec<String> = events_until(&mut b.world, "OnPlayerDeath")
        .await
        .into_iter()
        .map(|(actor, name, _)| {
            assert_eq!(actor, b.entity);
            name
        })
        .collect();
    assert_eq!(
        death[death.len() - 3..],
        ["PlayDyingEffects", "ShowDeathUI", "OnPlayerDeath"]
    );

    // The respawn gate opens respawn_delay later; B's client then asks, as its death screen's key
    // does, and comes back at the spawn with its health whole; A sees it live again.
    let combat = libretrv_world::data::Data::builtin()
        .tuning()
        .combat
        .clone();
    let gate = loop {
        let message = b.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
        if reading::parse_respawn_gate(&message) == Some(true) {
            break Instant::now();
        }
    };
    assert!(
        gate - died >= combat.respawn_delay - Duration::from_millis(100),
        "{:?}",
        gate - died
    );
    b.world
        .send(&client_event(
            b.entity,
            net_event::REQUEST_IMMEDIATE_RESPAWN,
            &[],
            Some(27),
        ))
        .await;
    let back = events_until(&mut b.world, "ShowDeathUI").await;
    let names: Vec<&str> = back.iter().map(|(_, name, _)| name.as_str()).collect();
    assert_eq!(
        names[names.len() - 4..],
        [
            "TeleportTo",
            "OnPlayerResurrect",
            "SetHealthLocal",
            "ShowDeathUI"
        ]
    );
    let spawn = harness.server().worlds()[0].spawn;
    let Param::Vec3f(to) = &back[names.len() - 4].2[0] else {
        panic!("TeleportTo's position: {:?}", back[names.len() - 4]);
    };
    assert_eq!(to.map(|value| value.floor() as i32), spawn);
    assert!(matches!(back[names.len() - 2].2[..], [Param::Int64(health)] if health > 0));
    assert_eq!(back[names.len() - 1].2, [Param::Uint(0)]);
    let seen = events_until(&mut a.world, "OnPlayerResurrect").await;
    assert_eq!(seen.last().unwrap().0, b.entity);
}

/// The mount `entity_blob`'s collections 0x1BC hold chosen for the class at `class`, and how many
/// mounts they own.
fn chosen_mount(blob: &[u8], class: usize) -> (Option<String>, usize) {
    use libretrv_entity::{EntityView, Val};
    let entity = EntityView::parse(blob).unwrap();
    let Some(Val::Obj(mounts)) = entity.component(0x1bc).and_then(|c| c.get(0, 2)) else {
        return (None, 0);
    };
    let owned = match mounts.get(0, 0) {
        Some(Val::List(owned)) => owned.len(),
        _ => 0,
    };
    let chosen = match mounts.get(0, 1) {
        Some(Val::List(chosen)) => match chosen.get(class) {
            Some(Val::Str(key)) => Some(key.clone()),
            _ => None,
        },
        _ => None,
    };
    (chosen, owned)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chosen_mount_is_on_the_next_entry_too() {
    use libretrvd::world::content::SYNTHETIC_MARK;

    let harness = Harness::start().await;
    let glyph = 900_000_000_000_341;
    let id = harness.allow_and_skip(glyph, "Rider").await;
    harness
        .collect(id, &format!("collections/mount/{SYNTHETIC_MARK}_2"))
        .await;
    let mut a = enter(&harness, glyph, EMAIL_A, 31).await;
    let own = |player: &Player| {
        player
            .loaded
            .field(2)
            .and_then(|f| f.value.as_bytes())
            .unwrap()
            .to_vec()
    };
    // The harness's starter class is wire number 9; the default mount stands on the bar, the
    // second earned.
    let first = format!("collections/mount/{SYNTHETIC_MARK}_1");
    let second = format!("collections/mount/{SYNTHETIC_MARK}_2");
    assert_eq!(chosen_mount(&own(&a), 9), (Some(first), 2));
    // The collections window's Equip (kind 2, the key): the own update holds the choice.
    a.world
        .send(&client_event(
            a.entity,
            net_event::EQUIP,
            &[Param::Int(2), text(&second)],
            Some(222),
        ))
        .await;
    let update = loop {
        let message = a.world.expect(wire::WorldEntityUpdate::TYPE_ID).await;
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = libretrv_entity::UpdateView::parse(&run).unwrap();
        if view.component(0x1bc).is_some() {
            break view.component(0x1bc).unwrap().get(0, 2);
        }
    };
    let Some(libretrv_entity::Val::Obj(mounts)) = update else {
        panic!("the mounts in the update");
    };
    assert_eq!(
        mounts.get(0, 1),
        Some(&libretrv_entity::Val::List(vec![
            libretrv_entity::Val::Str(
                second.clone()
            );
            18
        ]))
    );
    drop(a);
    harness.wait_for_sessions(0).await;
    // Back in: the choice is kept.
    let again = enter(&harness, glyph, EMAIL_A, 32).await;
    assert_eq!(chosen_mount(&own(&again), 9), (Some(second), 2));
}
