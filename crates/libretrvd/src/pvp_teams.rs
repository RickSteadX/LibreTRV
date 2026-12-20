//! PvP teams made by invite ("PvP match"): the Friends window's invite to a PvP
//! team, its answer, and the team carried into a team match.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{RawMessage, Secret};
use libretrv_store::AccountId;
use tracing::{debug, info};

use crate::friends;
use crate::net::lock;
use crate::protocol;
use crate::server::Shared;
use crate::sessions::Session;
use crate::travel::{self, Destination};
use crate::world::content::{MinigamesData, PvpTeam};
use crate::world::net_event::{self, Param};

/// `PVP_INVITE` codes (`FUN_140255610`).
pub(crate) const ACCEPTED: i32 = 0;
pub(crate) const NOT_FOUND: i32 = 2;
pub(crate) const BUSY: i32 = 3;
pub(crate) const DO_NOT_DISTURB: i32 = 4;
pub(crate) const REJECTED: i32 = 12;
pub(crate) const IN_PVP: i32 = 13;
pub(crate) const LEFT_TEAM: i32 = 15;
/// `PVP_INVITE_EXPIRED`'s code that shows `$PVPInviteExpired` (`FUN_1402560e0`).
const EXPIRED: i32 = 3;

/// The next invite's id (a count from 1).
static NEXT_INVITE: AtomicI64 = AtomicI64::new(1);

/// Why a PvP team invite was refused (data/telemetry.yaml `refusals`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PvpInviteRefusal {
    #[error("asked again within the invite gap")]
    TooSoon,
    #[error("the player is not online")]
    NotFound,
    #[error("the invited player is in do not disturb mode")]
    DoNotDisturb,
    #[error("the invited player is in a match's world")]
    InPvp,
    #[error("the invited player is on another team, or the team is full")]
    Busy,
    /// Either player is in a delve queue: told and counted as the Delves' refusal
    /// (`crate::delves::public::pvp_refused`).
    #[error("a player is in a delve queue")]
    DelveQueued,
}

impl PvpInviteRefusal {
    /// Its `PVP_INVITE` code; none for one the client is not told of.
    fn code(self) -> Option<i32> {
        match self {
            Self::TooSoon | Self::DelveQueued => None,
            Self::NotFound => Some(NOT_FOUND),
            Self::DoNotDisturb => Some(DO_NOT_DISTURB),
            Self::InPvp => Some(IN_PVP),
            Self::Busy => Some(BUSY),
        }
    }
}

/// data/minigames.yaml's `pvp.team`, the built-in file's for a server without the dungeon archive.
fn rules(shared: &Shared) -> PvpTeam {
    let builtin = || MinigamesData::builtin().pvp.team;
    (shared.minigames.as_ref()).map_or_else(builtin, |m| m.data.pvp.team)
}

/// `InvitePlayerToPVPTeam (name)` of `session`'s player, `entity` its own entity: the answers
/// for its world connection.
pub(crate) async fn invite(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    entity: u64,
    name: &str,
) -> Vec<RawMessage> {
    match invited(shared, session, name).await {
        Ok(shown) => {
            info!(session = session.id, "a PvP team invite sent");
            vec![invite_sent(entity, &shown)]
        }
        Err(refusal) => {
            info!(session = session.id, %refusal, "a PvP team invite refused");
            if refusal != PvpInviteRefusal::DelveQueued {
                shared.telemetry.refused(&refusal);
            }
            if let Some(code) = refusal.code() {
                session.post_line(result(session.id, code, name));
            }
            Vec::new()
        }
    }
}

/// The invite of `name` by `session`'s player: the name shown.
async fn invited(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    name: &str,
) -> Result<String, PvpInviteRefusal> {
    let now = Instant::now();
    {
        let mut social = lock(&session.social);
        if social.next_invite.is_some_and(|at| at > now) {
            return Err(PvpInviteRefusal::TooSoon);
        }
        social.next_invite = Some(now + crate::chat_spam::invite_gap());
    }
    let inviter = session.account.id;
    let (target, shown) =
        (friends::reachable(shared, inviter, name).await).ok_or(PvpInviteRefusal::NotFound)?;
    if target.dnd() {
        return Err(PvpInviteRefusal::DoNotDisturb);
    }
    if crate::delves::public::pvp_refused(shared, inviter, Some(target.account.id)) {
        return Err(PvpInviteRefusal::DelveQueued);
    }
    if travel::holds_match(shared, target.assignment().world).await {
        return Err(PvpInviteRefusal::InPvp);
    }
    let rules = rules(shared);
    let team = lock(&session.social).pvp_mates.len() + 1;
    let taken = !lock(&target.social).pvp_mates.is_empty();
    if taken || team >= rules.size {
        return Err(PvpInviteRefusal::Busy);
    }
    let invite = NEXT_INVITE.fetch_add(1, Ordering::Relaxed);
    let lapse = Duration::from_secs_f64(rules.invite_s.max(0.0));
    {
        let mut social = lock(&target.social);
        social
            .pvp_invites
            .retain(|(_, from, until)| *from != inviter && *until > now);
        social.pvp_invites.push((invite, inviter, now + lapse));
    }
    let mine = friends::own_name(shared, session).await;
    target.post_line(invitation(target.id, invite, &mine, inviter));
    // Unanswered, it lapses.
    let (target, waiting) = (Arc::clone(&target), mine);
    tokio::spawn(async move {
        tokio::time::sleep(lapse).await;
        let lapsed = {
            let mut social = lock(&target.social);
            let before = social.pvp_invites.len();
            social.pvp_invites.retain(|(id, _, _)| *id != invite);
            social.pvp_invites.len() < before
        };
        if lapsed {
            target.post_line(expired(target.id, &waiting));
        }
    });
    Ok(shown)
}

/// `RespondToPVPInvite (invite, code)` of `session`'s player.
pub(crate) async fn respond(shared: &Arc<Shared>, session: &Arc<Session>, invite: i64, code: i64) {
    let now = Instant::now();
    let inviter = {
        let mut social = lock(&session.social);
        let found = social
            .pvp_invites
            .iter()
            .position(|(id, _, _)| *id == invite);
        let found = found.map(|at| social.pvp_invites.remove(at));
        found
            .filter(|(_, _, until)| *until > now)
            .map(|(_, from, _)| from)
    };
    let Some(inviter) = inviter else {
        debug!(
            session = session.id,
            "a PvP invite's answer for no invite; ignored"
        );
        return;
    };
    let Some(other) = friends::shown_online(shared, inviter) else {
        session.post_line(result(session.id, NOT_FOUND, ""));
        return;
    };
    let mine = friends::own_name(shared, session).await;
    if code != i64::from(ACCEPTED) {
        // The client's own answers name its reason, told on.
        let told = match i32::try_from(code) {
            Ok(own @ (BUSY | IN_PVP)) => own,
            _ => REJECTED,
        };
        other.post_line(result(other.id, told, &mine));
        info!(
            session = session.id,
            code, "a PvP team invite refused by its player"
        );
        return;
    }
    let size = rules(shared).size;
    let mut team: Vec<AccountId> = lock(&other.social).pvp_mates.iter().copied().collect();
    team.push(inviter);
    if team.len() >= size || !lock(&session.social).pvp_mates.is_empty() {
        other.post_line(result(other.id, BUSY, &mine));
        return;
    }
    let joiner = session.account.id;
    for mate in &team {
        if let Some(mate) = shared.registry.in_world(*mate) {
            lock(&mate.social).pvp_mates.insert(joiner);
        }
    }
    {
        let mut social = lock(&session.social);
        social.pvp_mates.extend(team);
        social.pvp_accepted = Some((invite, inviter));
    }
    let theirs = friends::own_name(shared, &other).await;
    let accepted = wire::PvpInvite {
        code: Some(ACCEPTED),
        name: Some(Secret::new(theirs)),
        invite: Some(invite),
        player: Some(social_id(joiner)),
        ..wire::PvpInvite::default()
    };
    session.post_line(protocol::net_nm(session.id, accepted));
    info!(session = session.id, "joined a PvP team");
}

/// `OnJoinPVPResponse (invite, _, _, go)` of `session`'s player: with `go`, into the match of
/// the inviter of `invite`, else of the first mate in one, while its lobby has a seat (module
/// docs).
pub(crate) async fn join_response(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    invite: Option<i64>,
    go: bool,
) {
    if !go || crate::delves::public::pvp_refused(shared, session.account.id, None) {
        return;
    }
    let (inviter, mates) = {
        let social = lock(&session.social);
        let accepted = social.pvp_accepted.filter(|(id, _)| Some(*id) == invite);
        (accepted.map(|(_, from)| from), social.pvp_mates.clone())
    };
    let others = mates.into_iter().filter(|&mate| Some(mate) != inviter);
    let mut in_match = None;
    for mate in inviter.into_iter().chain(others) {
        let Some(world) = shared.registry.in_world(mate).map(|m| m.assignment().world) else {
            continue;
        };
        if travel::holds_match(shared, world).await {
            in_match = Some(world);
            break;
        }
    }
    let Some(world) = in_match else {
        return;
    };
    if session.assignment().world == world {
        return;
    }
    if travel::change_world(shared, session, Destination::Pvp(world))
        .await
        .is_err()
    {
        debug!(session = session.id, "a PvP team's match had no seat");
    }
}

/// `session`'s player logged out: off its team, its mates told.
pub(crate) fn logged_out(shared: &Arc<Shared>, session: &Arc<Session>) {
    let mates = std::mem::take(&mut lock(&session.social).pvp_mates);
    let gone = session.account.id;
    let online: Vec<Arc<Session>> = (mates.iter())
        .filter_map(|mate| shared.registry.in_world(*mate))
        .collect();
    for mate in &online {
        lock(&mate.social).pvp_mates.remove(&gone);
    }
    if online.is_empty() {
        return;
    }
    let (shared, session) = (Arc::clone(shared), Arc::clone(session));
    tokio::spawn(async move {
        let mine = friends::own_name(&shared, &session).await;
        for mate in online {
            mate.post_line(result(mate.id, LEFT_TEAM, &mine));
        }
    });
}

/// The PvP team mates of `account`'s player online.
pub(crate) fn mates_of(shared: &Shared, account: AccountId) -> Vec<AccountId> {
    shared
        .registry
        .in_world(account)
        .map(|session| lock(&session.social).pvp_mates.iter().copied().collect())
        .unwrap_or_default()
}

/// The social id the client compares with its own player's, probably the account's, as the
/// friends list's f1.
fn social_id(account: AccountId) -> i64 {
    account.0
}

/// `PVP_INVITE {0: code, 1: name}` on `connection`'s AS.
fn result(connection: u64, code: i32, name: &str) -> RawMessage {
    let inner = wire::PvpInvite {
        code: Some(code),
        name: Some(Secret::new(name.to_owned())),
        ..wire::PvpInvite::default()
    };
    protocol::net_nm(connection, inner)
}

/// `PVP_INVITE_RESULT {0: invite, 1: inviter's name, 3: inviter}`: the invitee's prompt.
fn invitation(connection: u64, invite: i64, name: &str, inviter: AccountId) -> RawMessage {
    let inner = wire::PvpInviteResult {
        invite: Some(invite),
        inviter_name: Some(Secret::new(name.to_owned())),
        unknown_3: Some(social_id(inviter)),
        ..wire::PvpInviteResult::default()
    };
    protocol::net_nm(connection, inner)
}

/// `PVP_INVITE_EXPIRED {0: 3, 1: inviter's name}`.
fn expired(connection: u64, name: &str) -> RawMessage {
    let inner = wire::PvpInviteExpired {
        code: Some(EXPIRED),
        name: Some(Secret::new(name.to_owned())),
        ..wire::PvpInviteExpired::default()
    };
    protocol::net_nm(connection, inner)
}

/// `NotifyIniviteSent (name, true)` on the inviter's own 0x2F0: `$PVPInviteAcknowledgement`
/// (`FUN_140258f80`).
fn invite_sent(entity: u64, name: &str) -> RawMessage {
    let params = [
        Param::Text(Secret::new(name.as_bytes().to_vec())),
        Param::Uint(1),
    ];
    protocol::net_event_message(
        entity,
        net_event::NOTIFY_INVITE_SENT,
        &params,
        net_event::SOCIAL_COMPONENT_ID,
    )
}
