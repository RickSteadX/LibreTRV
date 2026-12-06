//! Friends, ignores, spam reports, world invites and joins end to end (crate::friends), with two
//! and three test clients: a request by name and its refusals, an accept and its online entries,
//! presence on hiding and on logging out, the login list of a player asked while offline and its
//! decline; an ignore with its whisper, request and invite blocks, the unignore and a spam report;
//! an invite with its pace and refusals, and a join beside the inviter.

mod support;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage, Secret};
use libretrvd::protocol;
use libretrvd::world::net_event::Param;

use support::*;

const ALPHA: u64 = 900_000_000_000_701;
const BETA: u64 = 900_000_000_000_702;
const GAMMA: u64 = 900_000_000_000_703;

/// The world invites' component, 0x2F0's index (FACT).
const SOCIAL: u32 = 376;

/// The next `NET_NM` inner on the AS.
async fn as_inner(conn: &mut Client) -> wire::NetNmInner {
    let message = conn.expect(wire::NetNm::TYPE_ID).await;
    wire::NetNm::from_raw(&message).unwrap().inner().unwrap()
}

/// The next `SOCIAL_ENTRY` on the AS: `(name, id, relationship, presence, world)`.
async fn entry(conn: &mut Client) -> (String, u64, u32, i32, Option<String>) {
    let wire::NetNmInner::SocialEntry(entry) = as_inner(conn).await else {
        panic!("not a social entry");
    };
    (
        entry.name.expose().clone(),
        entry.id.unwrap(),
        entry.unknown_8.unwrap(),
        entry.unknown_7.unwrap(),
        entry.unknown_5.map(|name| name.expose().clone()),
    )
}

/// The next `FRIEND_ERROR` on the AS: `(code, name)`.
async fn friend_error(conn: &mut Client) -> (i32, String) {
    let wire::NetNmInner::FriendError(error) = as_inner(conn).await else {
        panic!("not a friend error");
    };
    (error.code.unwrap(), error.name.unwrap().expose().clone())
}

fn add(name: &str) -> RawMessage {
    session_data(wire::FriendAdd {
        name: Some(Secret::new(name.to_owned())),
        ..Default::default()
    })
}

fn set_state(account: u64, state: i32) -> RawMessage {
    session_data(wire::FriendSetState {
        account: Some(account as i64),
        state: Some(state),
        ..Default::default()
    })
}

fn ignore(name: &str) -> RawMessage {
    session_data(wire::IgnoreByName {
        name: Some(Secret::new(name.to_owned())),
        ..Default::default()
    })
}

fn presence(online: bool) -> RawMessage {
    session_data(wire::SdSetPresence {
        unknown_0: Some(online),
        ..Default::default()
    })
}

fn whisper(to: &str, text: &str) -> RawMessage {
    session_data(wire::SdSendChat {
        chat: wire::ChatMessage {
            unknown_5: Some(Secret::new(to.to_owned())),
            text: Secret::new(text.to_owned()),
            channel: "#WHISPER".to_owned(),
            unknown_10: Some(true),
            ..wire::ChatMessage::default()
        },
        unknown_fields: Vec::new(),
    })
}

/// `InvitePlayer (name, 0)` or `JoinPlayer (name)` on `entity`'s 0x2F0.
fn social_event(entity: u64, event: &str, name: &str) -> RawMessage {
    let mut params = vec![Param::text(name.as_bytes().to_vec())];
    if event == "InvitePlayer" {
        params.push(Param::Int(0));
    }
    protocol::net_event_message(entity, event, &params, SOCIAL)
}

/// The params of the next net event named `name` on the world connection, others skipped.
async fn world_event(conn: &mut Client, name: &str) -> Vec<Param> {
    loop {
        let message = conn.next().await;
        if message.type_id == wire::WorldNetEvent::TYPE_ID {
            let (_, event, params) = server_event(&message);
            if event == name {
                return params;
            }
        }
    }
}

fn friend(name: &str, id: u64) -> (String, u64, u32, i32, Option<String>) {
    (name.to_owned(), id, 3, 0, Some("$Hub".to_owned()))
}

fn plain(name: &str, id: u64, relation: u32) -> (String, u64, u32, i32, Option<String>) {
    (name.to_owned(), id, relation, 1, None)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn friends_ask_accept_see_each_other_and_part() {
    let harness = Harness::start().await;
    let alpha_id = harness.allow_and_skip(ALPHA, "Alpha").await;
    let beta_id = harness.allow_and_skip(BETA, "Beta").await;
    let gamma_id = harness.allow_and_skip(GAMMA, "Gamma").await;
    let mut alpha = enter(&harness, ALPHA, "a@example.invalid", 1).await;
    let mut beta = enter(&harness, BETA, "b@example.invalid", 2).await;
    assert!(alpha.social.entries.is_empty());

    // A request by name in any case: outgoing for Beta, incoming (the prompt) for Alpha.
    beta.as_conn.send(&add("alpha")).await;
    assert_eq!(entry(&mut beta.as_conn).await, plain("Alpha", alpha_id, 2));
    assert_eq!(entry(&mut alpha.as_conn).await, plain("Beta", beta_id, 1));
    // Refused: pending, no such player, itself.
    for (name, refusal) in [
        ("Alpha", (4, "Alpha")),
        ("Nobody", (1, "Nobody")),
        ("BETA", (6, "Beta")),
    ] {
        beta.as_conn.send(&add(name)).await;
        assert_eq!(
            friend_error(&mut beta.as_conn).await,
            (refusal.0, refusal.1.to_owned())
        );
    }

    // Alpha accepts: each sees the other a friend, online in the hub.
    alpha.as_conn.send(&set_state(beta_id, 3)).await;
    assert_eq!(entry(&mut alpha.as_conn).await, friend("Beta", beta_id));
    assert_eq!(entry(&mut beta.as_conn).await, friend("Alpha", alpha_id));
    beta.as_conn.send(&add("Alpha")).await;
    assert_eq!(
        friend_error(&mut beta.as_conn).await,
        (3, "Alpha".to_owned())
    );

    // Alpha hides: Beta sees it log off; and shows itself again.
    alpha.as_conn.send(&presence(false)).await;
    assert!(matches!(
        as_inner(&mut alpha.as_conn).await,
        wire::NetNmInner::ChatMessage(_)
    ));
    assert_eq!(entry(&mut beta.as_conn).await, plain("Alpha", alpha_id, 3));
    alpha.as_conn.send(&presence(true)).await;
    assert!(matches!(
        as_inner(&mut alpha.as_conn).await,
        wire::NetNmInner::ChatMessage(_)
    ));
    assert_eq!(entry(&mut beta.as_conn).await, friend("Alpha", alpha_id));

    // Gamma, offline, is asked; its login list holds the request, and it declines.
    beta.as_conn.send(&add("gamma")).await;
    assert_eq!(entry(&mut beta.as_conn).await, plain("Gamma", gamma_id, 2));
    let mut gamma = enter(&harness, GAMMA, "c@example.invalid", 3).await;
    let listed: Vec<_> = (gamma.social.entries.iter())
        .map(|e| (e.name.expose().clone(), e.id, e.unknown_8, e.unknown_7))
        .collect();
    assert_eq!(
        listed,
        [("Beta".to_owned(), Some(beta_id), Some(1), Some(1))]
    );
    gamma.as_conn.send(&set_state(beta_id, 4)).await;
    assert_eq!(entry(&mut gamma.as_conn).await, plain("Beta", beta_id, 5));
    assert_eq!(entry(&mut beta.as_conn).await, plain("Gamma", gamma_id, 4));

    // Alpha logs out: Beta sees it offline. Beta removes it, which its next login keeps.
    let quit = wire::AuthLogout {
        reason: Some(1),
        ..Default::default()
    };
    alpha.as_conn.send(&quit.to_raw()).await;
    drop(alpha);
    assert_eq!(entry(&mut beta.as_conn).await, plain("Alpha", alpha_id, 3));
    beta.as_conn.send(&set_state(alpha_id, 5)).await;
    assert_eq!(entry(&mut beta.as_conn).await, plain("Alpha", alpha_id, 5));
    let alpha = enter(&harness, ALPHA, "a@example.invalid", 4).await;
    assert!(alpha.social.entries.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ignore_blocks_whispers_requests_and_invites_and_spam_is_reported() {
    let harness = Harness::start().await;
    harness.allow_and_skip(ALPHA, "Alpha").await;
    let beta_id = harness.allow_and_skip(BETA, "Beta").await;
    let mut alpha = enter(&harness, ALPHA, "a@example.invalid", 1).await;
    let mut beta = enter(&harness, BETA, "b@example.invalid", 2).await;

    // Alpha ignores Beta: acknowledged, and Beta on the Ignored tab.
    alpha.as_conn.send(&ignore("BETA")).await;
    assert_eq!(
        friend_error(&mut alpha.as_conn).await,
        (5, "Beta".to_owned())
    );
    assert_eq!(entry(&mut alpha.as_conn).await, plain("Beta", beta_id, 6));
    // Beta's whisper finds Alpha offline, its request an ignore, its invite nobody.
    beta.as_conn.send(&whisper("Alpha", "hi")).await;
    let wire::NetNmInner::ChatError(error) = as_inner(&mut beta.as_conn).await else {
        panic!("not a chat error");
    };
    assert_eq!(error.code, Some(1));
    beta.as_conn.send(&add("Alpha")).await;
    assert_eq!(
        friend_error(&mut beta.as_conn).await,
        (2, "Alpha".to_owned())
    );
    beta.world
        .send(&social_event(beta.entity, "InvitePlayer", "Alpha"))
        .await;
    let denied = world_event(&mut beta.world, "OnRequestDenied").await;
    assert_eq!(denied, [Param::Int(3), Param::Uint(1)]);

    // The unignore: the entry goes, and Beta's whisper reaches Alpha.
    alpha.as_conn.send(&set_state(beta_id, 5)).await;
    assert_eq!(entry(&mut alpha.as_conn).await, plain("Beta", beta_id, 5));
    beta.as_conn.send(&whisper("Alpha", "hi")).await;
    let heard = expect_player_line(&mut alpha.as_conn).await;
    assert_eq!(heard.text, "hi");

    // A spam report, of anyone: "Report submitted."
    for name in ["Beta", "Beta", "Nobody"] {
        let report = session_data(wire::ReportSpam {
            name: Some(Secret::new(name.to_owned())),
            line: Some(Secret::new("line".to_owned())),
            ..Default::default()
        });
        alpha.as_conn.send(&report).await;
        let wire::NetNmInner::ChatError(error) = as_inner(&mut alpha.as_conn).await else {
            panic!("not a chat error");
        };
        assert_eq!(error.code, Some(5));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invite_reaches_its_target_and_a_join_lands_beside_the_inviter() {
    let harness = Harness::start().await;
    let alpha_id = harness.allow_and_skip(ALPHA, "Alpha").await;
    harness.allow_and_skip(BETA, "Beta").await;
    harness.allow_and_skip(GAMMA, "Gamma").await;
    let mut alpha = enter(&harness, ALPHA, "a@example.invalid", 1).await;
    let mut beta = enter(&harness, BETA, "b@example.invalid", 2).await;
    let mut gamma = enter(&harness, GAMMA, "c@example.invalid", 3).await;

    // Alpha invites Beta: told it on the world, Beta prompted on the AS with Alpha's world.
    alpha
        .world
        .send(&social_event(alpha.entity, "InvitePlayer", "beta"))
        .await;
    let sent = world_event(&mut alpha.world, "NotifyIniviteSent").await;
    assert_eq!(sent, [Param::text(b"Beta".to_vec()), Param::Uint(0)]);
    let wire::NetNmInner::WorldInvite(invite) = as_inner(&mut beta.as_conn).await else {
        panic!("not a world invite");
    };
    assert_eq!(invite.inviter, Some(alpha_id as i64));
    assert_eq!(invite.inviter_name.unwrap().expose(), "Alpha");
    assert_eq!(invite.world_name.unwrap().expose(), "$Hub");
    assert_eq!(invite.unknown_4, Some(alpha.assignment.world_id));
    // At once again: the invite's pace, with its seconds.
    alpha
        .world
        .send(&social_event(alpha.entity, "InvitePlayer", "Beta"))
        .await;
    let wire::NetNmInner::WorldJoinResult(paced) = as_inner(&mut alpha.as_conn).await else {
        panic!("not a join result");
    };
    assert_eq!(paced.code, Some(3));
    assert!(paced.unknown_3.is_some_and(|s| (1..=3).contains(&s)));

    // Beta joins Alpha: within the hub, a teleport beside it.
    beta.world
        .send(&social_event(beta.entity, "JoinPlayer", "Alpha"))
        .await;
    world_event(&mut beta.world, "TeleportTo").await;
    // Gamma, neither a friend nor invited, may not join; nor invite one in do not disturb.
    gamma
        .world
        .send(&social_event(gamma.entity, "JoinPlayer", "Alpha"))
        .await;
    let wire::NetNmInner::WorldJoinResult(refused) = as_inner(&mut gamma.as_conn).await else {
        panic!("not a join result");
    };
    assert_eq!(refused.code, Some(12));
    let dnd = session_data(wire::DoNotDisturb {
        on: Some(true),
        ..Default::default()
    });
    beta.as_conn.send(&dnd).await;
    as_inner(&mut beta.as_conn).await;
    gamma
        .world
        .send(&social_event(gamma.entity, "InvitePlayer", "Beta"))
        .await;
    let wire::NetNmInner::WorldJoinResult(refused) = as_inner(&mut gamma.as_conn).await else {
        panic!("not a join result");
    };
    assert_eq!(refused.code, Some(4));
}
