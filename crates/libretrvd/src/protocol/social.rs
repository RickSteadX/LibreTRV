//! The friends list, ignores, world invites and joins on the wire (`crate::friends`).
//!
//! Everything but the two 0x2F0 events goes on the AS in `NET_NM`: the client registers the
//! handlers of `SOCIAL_ENTRY`, `NM_SOCIAL_LIST`, `FRIEND_ERROR`, `WORLD_INVITE` and
//! `WORLD_JOIN_RESULT` on the dispatcher of `CHAT_MESSAGE` (FACT `DAT_1413c0b58`). An entry's
//! layout is FACT (`FUN_14024f7b0`, `FUN_14033af50`): f0 name, f1 social id (trvd's the local
//! account id, as in 0x00 s1 f3), f4 Mastery Rank, f5 world, f6 0 when JOIN may show, f7 0 online
//! and 1 offline, f8 the relationship. The login list carries an offline entry as f0, f1, f7 1 and
//! f8 alone (OBSERVED, 21 entries in aw, cl and tf).

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{RawMessage, Secret};

use super::auth::net_nm;
use super::events::net_event_message;
use crate::world::net_event::{self, Param};

/// An entry's relationship, SOCIAL_ENTRY f8 (FACT `FUN_14024f7b0`): a request the player got,
/// which opens its prompt when it comes alone.
pub(crate) const SOCIAL_INCOMING: u32 = 1;
/// A request the player sent ("Waiting for response...").
pub(crate) const SOCIAL_OUTGOING: u32 = 2;
/// A friend, which the client counts (the Friends Added badge, the boards' Friends filter).
pub(crate) const SOCIAL_FRIEND: u32 = 3;
/// The player's request declined: the entry goes, with `$FriendsList_RequestDeclined`.
pub(crate) const SOCIAL_DECLINED: u32 = 4;
/// The entry gone without a line (a removal, a cancel).
pub(crate) const SOCIAL_REMOVED: u32 = 5;
/// An ignored player, on the Ignored tab and in the client's own ignore set.
pub(crate) const SOCIAL_IGNORED: u32 = 6;

/// `FRIEND_ERROR` codes (FACT `FUN_14024e050`): `{0}` is in do not disturb mode and may not be
/// added as a friend.
pub(crate) const FRIEND_TARGET_DND: i32 = 0;
/// `{0}` does not exist.
pub(crate) const FRIEND_NO_SUCH_PLAYER: i32 = 1;
/// You must remove `{0}` to create a new friend request.
pub(crate) const FRIEND_RELATIONSHIP_EXISTS: i32 = 2;
/// You are already friends with `{0}`!
pub(crate) const FRIEND_ALREADY: i32 = 3;
/// You already have a pending friend request for `{0}`.
pub(crate) const FRIEND_PENDING: i32 = 4;
/// You are now ignoring `{0}`: the ignore's acknowledgement.
pub(crate) const FRIEND_IGNORED: i32 = 5;
/// One of six jokes picked at random: the player asked itself.
pub(crate) const FRIEND_SELF: i32 = 6;

/// `WORLD_JOIN_RESULT` codes (FACT `FUN_1402568e0`): `$AbilityCooldown` with f3 seconds, the
/// invite's pace.
pub(crate) const JOIN_COOLDOWN: i32 = 3;
/// `$FailForDND`: the invited player is in do not disturb mode.
pub(crate) const JOIN_DND: i32 = 4;
/// `$WorldAccessDenied_NotInvited`: a join of a player who is no friend and sent no invite.
pub(crate) const JOIN_NOT_INVITED: i32 = 12;
/// `$WorldAccessDenied_TutorialWorld`.
pub(crate) const JOIN_TUTORIAL: i32 = 19;

/// `OnRequestDenied` reasons (FACT `FUN_140259310`, the `$WorldInviteFail_` keys for an invite and
/// `$EnterWorldFail_` for a join): the Power Rank too low.
pub(crate) const DENIED_POWER_RANK: i64 = 1;
/// Can't find that player.
pub(crate) const DENIED_NOT_FOUND: i64 = 3;
/// The Light too low.
pub(crate) const DENIED_LIGHT: i64 = 8;
/// A restricted world.
pub(crate) const DENIED_RESTRICTED: i64 = 9;

/// Where an online friend is, as its entry shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Whereabouts {
    /// Its world's name, a language key the client looks up, or a club's name.
    pub(crate) world: String,
    /// Its Mastery Rank, shown from 1.
    pub(crate) mastery: i32,
    /// Whether JOIN may show for it (f6 0).
    pub(crate) joinable: bool,
}

/// One entry of a player's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SocialView {
    /// The other player's name.
    pub(crate) name: String,
    /// The other player's social id, its local account id.
    pub(crate) id: i64,
    /// [`SOCIAL_INCOMING`] to [`SOCIAL_IGNORED`].
    pub(crate) relation: u32,
    /// Where it is when online and a friend; `None` offline.
    pub(crate) online: Option<Whereabouts>,
}

fn entry(view: &SocialView) -> wire::SocialEntry {
    let mut entry = wire::SocialEntry {
        name: Secret::new(view.name.clone()),
        id: u64::try_from(view.id).ok(),
        unknown_7: Some(1),
        unknown_8: Some(view.relation),
        ..wire::SocialEntry::default()
    };
    if let Some(online) = &view.online {
        entry.unknown_7 = Some(0);
        entry.unknown_4 = Some(online.mastery);
        entry.unknown_5 = Some(Secret::new(online.world.clone()));
        entry.unknown_6 = Some(i32::from(!online.joinable));
    }
    entry
}

/// `NM_SOCIAL_LIST {0: [SOCIAL_ENTRY]}`, the whole list at login (OBSERVED form; FACT the handler
/// `FUN_14024e9e0`, which counts the friends and prompts no request).
#[must_use]
pub(crate) fn social_list(connection: u64, views: &[SocialView]) -> RawMessage {
    net_nm(
        connection,
        wire::NmSocialList {
            entries: views.iter().map(entry).collect(),
            ..wire::NmSocialList::default()
        },
    )
}

/// One `SOCIAL_ENTRY` alone in `NET_NM`: an entry added or changed (FACT `FUN_14024e580`); a
/// friend's turn to online prints `$FriendLoggedOnFormat`, to offline `$FriendLoggedOffFormat`.
#[must_use]
pub(crate) fn social_entry(connection: u64, view: &SocialView) -> RawMessage {
    net_nm(connection, entry(view))
}

/// `FRIEND_ERROR {0: code, 1: name}` (FACT `FUN_14024e050`).
#[must_use]
pub(crate) fn friend_error(connection: u64, code: i32, name: &str) -> RawMessage {
    net_nm(
        connection,
        wire::FriendError {
            code: Some(code),
            name: Some(Secret::new(name.to_owned())),
            ..wire::FriendError::default()
        },
    )
}

/// `WORLD_INVITE {0: inviter, 1: its name, 2: its world, 4: the world's wire id}` (FACT
/// `FUN_140256690`, `FUN_140254a30`: the prompt `$JoinInvitationFormat`, whose JOIN sends
/// `JoinPlayer` with f1; f4 INFERRED the world's id).
#[must_use]
pub(crate) fn world_invite(
    connection: u64,
    inviter: i64,
    name: &str,
    world: &str,
    world_id: i64,
) -> RawMessage {
    net_nm(
        connection,
        wire::WorldInvite {
            inviter: Some(inviter),
            inviter_name: Some(Secret::new(name.to_owned())),
            world_name: Some(Secret::new(world.to_owned())),
            unknown_4: Some(world_id),
            ..wire::WorldInvite::default()
        },
    )
}

/// `WORLD_JOIN_RESULT {0: code, 3: seconds}` (FACT `FUN_1402568e0`); `seconds` only for
/// [`JOIN_COOLDOWN`].
#[must_use]
pub(crate) fn world_join_result(connection: u64, code: i32, seconds: i32) -> RawMessage {
    net_nm(
        connection,
        wire::WorldJoinResult {
            code: Some(code),
            unknown_3: (seconds > 0).then_some(seconds),
            ..wire::WorldJoinResult::default()
        },
    )
}

/// `NotifyIniviteSent (string name, bool pvp)` on the inviter's own 0x2F0: with `pvp` false,
/// `$InviteAcknowledgement` "You invite {0} to join in your adventures." (FACT `FUN_140258f80`).
#[must_use]
pub(crate) fn invite_sent(entity: u64, name: &str) -> RawMessage {
    let params = [
        Param::Text(Secret::new(name.as_bytes().to_vec())),
        Param::Uint(0),
    ];
    net_event_message(
        entity,
        net_event::NOTIFY_INVITE_SENT,
        &params,
        net_event::SOCIAL_COMPONENT_ID,
    )
}

/// `OnRequestDenied (int reason, bool invite)` on the player's own 0x2F0 (FACT `FUN_140259310`):
/// `$WorldInviteFail_<reason>` for an invite, `$EnterWorldFail_<reason>` for a join.
#[must_use]
pub(crate) fn request_denied(entity: u64, reason: i64, invite: bool) -> RawMessage {
    let params = [Param::Int(reason), Param::Uint(u64::from(invite))];
    net_event_message(
        entity,
        net_event::ON_REQUEST_DENIED,
        &params,
        net_event::SOCIAL_COMPONENT_ID,
    )
}
