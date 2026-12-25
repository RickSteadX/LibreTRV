//! Player caps end to end. A full hub sends the next login to another hub made beside it
//! (`limits.world_players`, `crate::travel`). A full server keeps the next login in the login
//! queue, sent its place, until a player leaves (`limits.max_players`, `crate::queue`).

mod support;

use std::time::Duration;

use libretrv_admin::results::{IssuedTicket, Sanctioned, ServerState};
use libretrv_admin::{AccountParams, AccountRef, BanParams, LockParams, Request};
use libretrv_client::TestIdentity;
use libretrv_codec::Message;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_store::auth::{CodeKind, NewCode, digest};
use libretrv_store::{Actor, Store};
use libretrvd::reading;

use support::e2e::{config_for, login_with};
use support::web::post;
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
async fn full_hub_overflows_to_next() {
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
async fn full_server_queues_logins() {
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

/// A new player's sign-up outlives a queue longer than `auth.signup_window`: its code is taken
/// once its turn comes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_sign_up_does_not_lapse() {
    let key = [9; libretrv_codec::SIGNING_KEY_LEN];
    let window = time::Duration::seconds(3);
    let harness = Harness::start_with(Options {
        auth: Some(libretrvd::AuthSettings::libre(&key).with_signup_window(window)),
        prepare: Some(Box::new(|store| {
            accounts(store);
            let invite = NewCode {
                kind: CodeKind::Invite,
                code: digest("ABCDE23456"),
                account: None,
                uses: 1,
                expires_at: None,
                note: None,
                inviter: None,
                claim: None,
            };
            let admin = Actor::Admin { uid: 1, pid: 1 };
            store.auth().create_code(admin, &invite).unwrap();
        })),
        ..harness_with(libretrvd::Limits {
            max_players: Some(1),
            ..libretrvd::Limits::default()
        })
    })
    .await;
    let mut admin = harness.admin().await;
    let issued: IssuedTicket = admin
        .call_as(&Request::AuthTicket(AccountParams {
            account: AccountRef::Id(libretrv_admin::AccountId(1)),
        }))
        .await
        .unwrap();
    let a = config_for(TestIdentity::issued(&issued.ticket).unwrap());
    let a = login_with(harness.as_addr(), a).await;
    let leave = async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        a.close().await;
    };
    let body = "username=Newbie&password=correct+horse&channel=131";
    let asked = post(harness.auth_addr(), "/auth/v1_2", body).await;
    assert_eq!(asked.status, 200, "a new name begins a sign-up");
    let mut b = config_for(TestIdentity::issued(&asked.body).unwrap());
    b.timeouts.stage = Duration::from_secs(20);
    // One entry ahead of the box's answers.
    b.names = ["ABCDE23456", "Newbie", "spare"].map(str::to_owned).into();
    let (b, ()) = tokio::join!(login_with(harness.as_addr(), b), leave);
    b.close().await;
}

/// B's login up to its place in the queue.
async fn queue_b(harness: &Harness) -> Client {
    let ticket = ticket(GLYPH_B, EMAIL_B);
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, VERSION).await);
    conn.send_login(&auth_login(GLYPH_B, &ticket)).await;
    conn.expect(wire::AuthResp1::TYPE_ID).await;
    let resp2 = conn.expect(wire::AuthResp2::TYPE_ID).await;
    let resp2 = wire::AuthResp2::from_raw(&resp2).unwrap();
    conn.send_raw_pair(&login_followup(GLYPH_B, resp2.followup_token.unwrap()))
        .await;
    let place = told(&mut conn, |inner| {
        matches!(inner, wire::NetNmInner::NmLoginQueue(_))
    });
    place.await;
    conn
}

/// Reads on until the AS sends a `NET_NM` that `wanted` takes; a world assignment never comes.
async fn told(conn: &mut Client, wanted: impl Fn(&wire::NetNmInner) -> bool) {
    loop {
        let message = conn.expect(wire::NetNm::TYPE_ID).await;
        assert!(reading::parse_world_assignment(&message).is_none());
        if wanted(&wire::NetNm::from_raw(&message).unwrap().inner().unwrap()) {
            return;
        }
    }
}

/// A login waiting in the queue hears at once that the servers were locked; one whose account
/// was banned meanwhile is refused at its turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queue_keeps_locked_and_banned_out() {
    let harness = Harness::start_with(harness_with(libretrvd::Limits {
        max_players: Some(1),
        ..libretrvd::Limits::default()
    }))
    .await;
    let mut admin = harness.admin().await;
    let a = enter(&harness, GLYPH_A, EMAIL_A, 94).await;

    let mut b = queue_b(&harness).await;
    let lock = |on| Request::ServerLock(LockParams { on });
    let _: ServerState = admin.call_as(&lock(true)).await.unwrap();
    let locked = |inner: &wire::NetNmInner| match inner {
        wire::NetNmInner::NmWorldInfo(info) => {
            info.unknown_0 == Some(libretrvd::protocol::SERVERS_LOCKED)
        }
        _ => false,
    };
    told(&mut b, locked).await;
    drop(b);
    let _: ServerState = admin.call_as(&lock(false)).await.unwrap();

    let mut b = queue_b(&harness).await;
    let ban = Request::AccountBan(BanParams {
        account: AccountRef::Id(libretrv_admin::AccountId(2)),
        reason: "spam".to_owned(),
        minutes: None,
    });
    let _: Sanctioned = admin.call_as(&ban).await.unwrap();
    drop(a);
    let refused = |inner: &wire::NetNmInner| match inner {
        wire::NetNmInner::NmRequestName(name) => name.unknown_0 == Some(2),
        _ => false,
    };
    told(&mut b, refused).await;
}
