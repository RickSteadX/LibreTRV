//! Player caps end to end: a full hub sends the next login to another hub made beside it
//! (`limits.world_players`, `crate::travel`), and a full server keeps the next login in the login
//! queue, told its place, until a player leaves (`limits.max_players`, `crate::queue`).

mod support;

use std::time::Duration;

use libretrv_codec::Message;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_store::{Actor, Store};

use support::*;

const GLYPH_A: u64 = 900_000_000_000_961;
const GLYPH_B: u64 = 900_000_000_000_962;
const EMAIL_A: &str = "zqcap.a@example.invalid";
const EMAIL_B: &str = "zqcap.b@example.invalid";

/// A (1) and B (2).
fn accounts(store: &mut Store) {
    let admin = Actor::Admin { uid: 1, pid: 1 };
    for (glyph, name) in [(GLYPH_A, "Zqa"), (GLYPH_B, "Zqb")] {
        let account = store
            .accounts()
            .allow(admin, &glyph.to_string(), Some(name))
            .unwrap();
        store.import().skip(admin, account.id).unwrap();
    }
}

fn harness_with(limits: libretrvd::Limits) -> Options {
    Options {
        limits,
        prepare: Some(Box::new(accounts)),
        ..Options::default()
    }
}

/// One player a world: B's login goes to a second hub on a port of its own, where it plays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_hub_sends_the_next_login_to_a_hub_beside_it() {
    let limits = libretrvd::Limits {
        world_players: Some(1),
        ..libretrvd::Limits::default()
    };
    let harness = Harness::start_with(harness_with(limits)).await;
    let a = enter(&harness, GLYPH_A, EMAIL_A, 91).await;
    let b = enter(&harness, GLYPH_B, EMAIL_B, 92).await;
    assert_ne!(a.assignment.world_id, b.assignment.world_id);
    assert_ne!(a.assignment.port, b.assignment.port);
    assert_eq!(a.assignment.kind, b.assignment.kind, "both hubs");
    drop((a, b));
    harness.wait_for_sessions(0).await;
}

/// One player a server: B waits at place 1, its login done once A has left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_server_queues_the_next_login_until_a_player_leaves() {
    let limits = libretrvd::Limits {
        max_players: Some(1),
        ..libretrvd::Limits::default()
    };
    let harness = Harness::start_with(harness_with(limits)).await;
    let a = enter(&harness, GLYPH_A, EMAIL_A, 93).await;
    let leave = async move {
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        drop(a);
    };
    let (b, ()) = tokio::join!(as_login(&harness, GLYPH_B, EMAIL_B), leave);
    let b = b.unwrap_or_else(|_| panic!("the queued login was refused"));
    let inner =
        |message: &libretrv_codec::RawMessage| wire::NetNm::from_raw(message).unwrap().inner();
    // Its first frame: "LS: Added to Login Queue" and its place, the login not yet taken.
    let first = &b.notices[0];
    assert!(matches!(
        inner(&first[0]),
        Ok(wire::NetNmInner::NmRequestName(name)) if name.unknown_0 == Some(3)
    ));
    assert!(matches!(
        inner(&first[1]),
        Ok(wire::NetNmInner::NmLoginQueue(queue)) if queue.unknown_0 == Some(1)
    ));
    assert_eq!(first.len(), 2, "no NM_RECV_LOGIN while it waits");
    // Its turn: the login taken, then its world.
    let taken = b.notices[1..].iter().flatten();
    assert!(
        taken
            .into_iter()
            .any(|m| matches!(inner(m), Ok(wire::NetNmInner::NmRecvLogin(_))))
    );
    drop(b);
    harness.wait_for_sessions(0).await;
}
