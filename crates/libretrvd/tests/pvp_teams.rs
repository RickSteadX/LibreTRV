//! PvP team invites end to end (crate::pvp_teams), with three test clients: an invite by name
//! with its acknowledgement and prompt, a refusal for nobody, the accept and its answer, a busy
//! player's refusal, and the team, a mate in appear offline too, told of a mate's logout.

mod support;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrvd::protocol;
use libretrvd::world::net_event::Param;

use support::*;

const ALPHA: u64 = 900_000_000_000_801;
const BETA: u64 = 900_000_000_000_802;
const GAMMA: u64 = 900_000_000_000_803;

/// 0x2F0's index (FACT).
const SOCIAL: u32 = 376;

/// The next `NET_NM` inner on the AS.
async fn as_inner(conn: &mut Client) -> wire::NetNmInner {
    let message = conn.expect(wire::NetNm::TYPE_ID).await;
    wire::NetNm::from_raw(&message).unwrap().inner().unwrap()
}

/// The next `PVP_INVITE` on the AS: `(code, name)`.
async fn pvp_invite(conn: &mut Client) -> (i32, String) {
    let wire::NetNmInner::PvpInvite(answer) = as_inner(conn).await else {
        panic!("not a PvP invite's answer");
    };
    let name = answer.name.map(|name| name.expose().clone());
    (answer.code.unwrap(), name.unwrap_or_default())
}

fn invite(entity: u64, name: &str) -> RawMessage {
    let params = [Param::text(name.as_bytes().to_vec())];
    protocol::net_event_message(entity, "InvitePlayerToPVPTeam", &params, SOCIAL)
}

fn respond(entity: u64, invite: i64, code: i64) -> RawMessage {
    let params = [Param::Int64(invite), Param::Int(code)];
    protocol::net_event_message(entity, "RespondToPVPInvite", &params, SOCIAL)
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pvp_team_forms_by_invite_and_hears_of_a_mates_logout() {
    let harness = Harness::start().await;
    let alpha_id = harness.allow_and_skip(ALPHA, "Alpha").await;
    let beta_id = harness.allow_and_skip(BETA, "Beta").await;
    harness.allow_and_skip(GAMMA, "Gamma").await;
    let mut alpha = enter(&harness, ALPHA, "a@example.invalid", 1).await;
    let mut beta = enter(&harness, BETA, "b@example.invalid", 2).await;
    let mut gamma = enter(&harness, GAMMA, "c@example.invalid", 3).await;

    // Alpha invites Beta by name: acknowledged as a PvP invite, Beta prompted with Alpha.
    alpha.world.send(&invite(alpha.entity, "beta")).await;
    let sent = world_event(&mut alpha.world, "NotifyIniviteSent").await;
    assert_eq!(sent, [Param::text(b"Beta".to_vec()), Param::Uint(1)]);
    let wire::NetNmInner::PvpInviteResult(prompt) = as_inner(&mut beta.as_conn).await else {
        panic!("not a PvP invite");
    };
    assert_eq!(prompt.inviter_name.unwrap().expose(), "Alpha");
    assert_eq!(prompt.unknown_3, Some(alpha_id as i64));
    let id = prompt.invite.unwrap();

    // Nobody by that name: code 2 (Beta's own invite; Gamma's waits out no gap).
    beta.world.send(&invite(beta.entity, "Nobody")).await;
    assert_eq!(
        pvp_invite(&mut beta.as_conn).await,
        (2, "Nobody".to_owned())
    );

    // Beta accepts: code 0 with the inviter's name, the invite and Beta's own id.
    beta.world.send(&respond(beta.entity, id, 0)).await;
    let wire::NetNmInner::PvpInvite(accepted) = as_inner(&mut beta.as_conn).await else {
        panic!("not a PvP invite's answer");
    };
    assert_eq!(accepted.code, Some(0));
    assert_eq!(accepted.name.unwrap().expose(), "Alpha");
    assert_eq!(
        (accepted.invite, accepted.player),
        (Some(id), Some(beta_id as i64))
    );

    // Beta is on a team now: Gamma's invite finds it busy.
    gamma.world.send(&invite(gamma.entity, "Beta")).await;
    assert_eq!(pvp_invite(&mut gamma.as_conn).await, (3, "Beta".to_owned()));

    // Alpha appears offline; still on the team, it hears Beta's logout.
    let hide = wire::SdSetPresence {
        unknown_0: Some(false),
        ..Default::default()
    };
    alpha.as_conn.send(&session_data(hide)).await;
    while !matches!(
        as_inner(&mut alpha.as_conn).await,
        wire::NetNmInner::ChatMessage(_)
    ) {}

    // Beta logs out: Alpha hears it left the team.
    let quit = wire::AuthLogout {
        reason: Some(1),
        ..Default::default()
    };
    beta.as_conn.send(&quit.to_raw()).await;
    drop(beta);
    loop {
        if let wire::NetNmInner::PvpInvite(left) = as_inner(&mut alpha.as_conn).await {
            assert_eq!(left.code, Some(15));
            assert_eq!(left.name.unwrap().expose(), "Beta");
            break;
        }
    }
}
