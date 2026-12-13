//! Friends, ignores, world invites and joins (docs/flows.md, "Friends").
//!
//! The store keeps each account's list, one row per side ([`libretrv_store::friends`]); a session
//! keeps whom its player ignores, the invites it got and whom it reported
//! ([`crate::sessions::Social`]). Everything goes on the AS ([`crate::protocol::social_entry`] and
//! the rest), but an invite's and a join's answers on the world's own 0x2F0.
//!
//! - **The list.** `NM_SOCIAL_LIST` once per login, in a frame of its own after the world's
//!   (OBSERVED). A friend's entry shows it online, with its world, Mastery Rank and whether it
//!   may be joined, while it is in a world and not hidden; every other entry is offline (ours: a
//!   request or an ignore shows no presence, as the client prints a log-on line for any entry
//!   turning online, FACT `FUN_14024f7b0`).
//! - **Presence.** A friend's entry goes to each friend in a world when the player enters a world,
//!   hides or shows itself, and logs out: its turn online prints `$FriendLoggedOnFormat`, offline
//!   `$FriendLoggedOffFormat` (FACT); a hidden player shows as logged off (WIKI).
//! - **Requests** (`FRIEND_ADD`): refused with `FRIEND_ERROR` 1 for no such player, 6 for itself,
//!   3 for a friend, 4 for a request already sent, 2 for an ignore of either side (INFERRED for
//!   the sender's, ours for the target's), 0 for a target in do not disturb, and by a line past
//!   [`MOST_ENTRIES`] (ours). A request to a player who asked first accepts its request (ours).
//!   Otherwise the asker's entry turns outgoing and the target's incoming, which prompts it.
//! - **Answers** (`FRIEND_SET_STATE`): 3 accepts, 4 declines (the asker's entry turns declined,
//!   its line) or cancels, 5 removes a friend or an ignore; both sides' entries follow. An accept
//!   marks both players' badges due (the Friends Added badge).
//! - **Ignores** (`IGNORE_BY_NAME`): answered `FRIEND_ERROR` 5 and an ignored entry; a friendship
//!   or request with the player ends (its side's entry removed). An ignored player's whispers are
//!   refused as offline (`crate::chat`), its invites and joins as no such player.
//! - **Spam reports** (`REPORT_SPAM`): an audit row `chat.report_spam` once per reported account
//!   and session, no text kept (ours); answered `CHAT_ERROR` 5 `$ChatError_SpamReported` (FACT).
//! - **Invites** (`InvitePlayer`): at most one per data/chat_spam.yaml's `invites.gap_s` (WIKI,
//!   the 3 ours; `WORLD_JOIN_RESULT` 3 with the seconds left); refused from a run, a coin game, a
//!   cornerstone or a tutorial (`OnRequestDenied` 9), for a player not online, hidden or ignoring
//!   the inviter (3), one in do not disturb (`WORLD_JOIN_RESULT` 4), one below the world's Power
//!   Rank or Light (1, 8).
//!   Otherwise the target gets `WORLD_INVITE`, which it may answer with a join within
//!   [`INVITE_LIFETIME`] (ours), and the inviter `NotifyIniviteSent`.
//! - **Joins** (`JoinPlayer`): of a friend or of a player whose invite the joiner holds, else
//!   `WORLD_JOIN_RESULT` 12; refused as an invite is (`OnRequestDenied` with invite false, 19 for
//!   a tutorial), a club's world by its admission. The joiner arrives where the other stands: a
//!   teleport within its world, else a world change with the arrival set (as an admin's
//!   `world.tp`). Do not disturb does not refuse a join (ours).

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_store::{AccountId, Actor, Relation, Store, WorldKind};
use libretrv_world::worlds::{Realm, TierRefusal, TierWorld, ZoneLevel};
use tracing::{debug, info, warn};

use crate::net::lock;
use crate::protocol::{self, SocialView, Whereabouts};
use crate::server::Shared;
use crate::sessions::Session;
use crate::travel::{self, Destination};
use crate::world::Instance;

/// Most entries a list holds, friends, requests and ignores together (ours: no official limit
/// was found).
pub(crate) const MOST_ENTRIES: usize = 200;

/// How long an invite may be answered with a join (ours).
pub(crate) const INVITE_LIFETIME: Duration = Duration::from_secs(300);

/// The line a request past [`MOST_ENTRIES`] gets (ours: the client has no key for it).
const LIST_FULL: &str = "That friends list is full.";

/// The profile `extra` key of the TRV mastery (`crate::world::host::progress`).
const MASTERY_KEY: &str = "mastery";

/// The geode hub's name in a list: the Geode collection's (FACT, the language's "Geode").
const GEODE_DISPLAY: &str = "$CollectionName_Geode";

fn now_secs() -> i64 {
    travel::unix_now()
}

/// The `relation` as SOCIAL_ENTRY f8 has it.
fn code_of(relation: Relation) -> u32 {
    match relation {
        Relation::Incoming => protocol::SOCIAL_INCOMING,
        Relation::Outgoing => protocol::SOCIAL_OUTGOING,
        Relation::Friend => protocol::SOCIAL_FRIEND,
        Relation::Ignored => protocol::SOCIAL_IGNORED,
    }
}

/// The name `account` goes by, `Player<id>` when the store has none for it.
fn name_in(store: &mut Store, account: AccountId) -> String {
    let names = store.friends().names(&[account]).ok();
    names
        .and_then(|names| names.into_iter().next().flatten())
        .unwrap_or_else(|| protocol::account_name(None, account.0))
}

/// `account`'s Mastery Rank as the store keeps it, 1 at least (the entry's floor).
fn mastery_in(store: &mut Store, account: AccountId) -> i32 {
    let stored = store.profile().extra(account, MASTERY_KEY).ok().flatten();
    let level = stored.and_then(|value| value.get("level").and_then(serde_json::Value::as_i64));
    i32::try_from(level.unwrap_or(1).max(1)).unwrap_or(i32::MAX)
}

/// The name a list shows for `instance`'s world: a language key, or a club's own name.
fn world_shown(shared: &Shared, instance: &Instance) -> String {
    let world = &instance.world;
    match world.kind {
        WorldKind::Hub | WorldKind::Minigame => "$Hub".to_owned(),
        WorldKind::Adventure => match TierWorld::of_row(world) {
            Some(made) if made.realm == Realm::Everdark => {
                libretrv_world::worlds::Everdark::builtin()
                    .scenario
                    .display
                    .clone()
            }
            _ => (world.tier.and_then(ZoneLevel::new))
                .map_or(protocol::ADVENTURE_DISPLAY, ZoneLevel::name_key)
                .to_owned(),
        },
        WorldKind::TowerLobby | WorldKind::Run => protocol::TOWER_DISPLAY.to_owned(),
        WorldKind::SkyRealm => protocol::SKY_DISPLAY.to_owned(),
        // A cave shows as the geode hub until G1 names it (ours, placeholder).
        WorldKind::GeodeHub | WorldKind::GeodeCave => GEODE_DISPLAY.to_owned(),
        WorldKind::Tutorial => protocol::TUTORIAL_DISPLAY.to_owned(),
        WorldKind::Delve => crate::world::host::delves::data().world.display.clone(),
        WorldKind::Club | WorldKind::VaultClub | WorldKind::Cornerstone => {
            let book = shared.clubs.read();
            let club = book
                .club_of_world(world.id)
                .and_then(|club| book.club(club));
            club.map_or_else(|| world.name.clone(), |club| club.name.clone())
        }
    }
}

/// Whether a world of `kind` takes nobody through an invite or a join.
fn restricted(kind: WorldKind) -> bool {
    matches!(
        kind,
        WorldKind::Run
            | WorldKind::Minigame
            | WorldKind::Cornerstone
            | WorldKind::Tutorial
            | WorldKind::Delve
            | WorldKind::GeodeCave
    )
}

/// The zone level whose gates a world of `instance` keeps, for the tier admission.
fn gate_of(instance: &Instance) -> Option<ZoneLevel> {
    match instance.world.kind {
        // A world of a tier, or the Everdark of its level.
        WorldKind::Adventure => TierWorld::of_row(&instance.world).map(|made| made.tier),
        WorldKind::TowerLobby => Some(crate::world::content::LOBBY_LEVEL),
        WorldKind::SkyRealm => Some(libretrv_world::worlds::SKY_LEVEL),
        _ => None,
    }
}

/// `session`'s player's session in a world when it is there and shows itself.
pub(crate) fn shown_online(shared: &Shared, account: AccountId) -> Option<Arc<Session>> {
    shared
        .registry
        .in_world(account)
        .filter(|session| !session.hidden())
}

/// Where `session`'s player is, as its friends' lists show it, with its `mastery`.
fn whereabouts(shared: &Shared, session: &Session, mastery: i32) -> Option<Whereabouts> {
    let instance = shared.worlds.get(session.assignment().world)?;
    Some(Whereabouts {
        world: world_shown(shared, &instance),
        mastery,
        joinable: !restricted(instance.world.kind),
    })
}

/// The entry a friend's list shows of `account` now: online with its whereabouts when it is.
fn friend_view(shared: &Shared, account: AccountId, name: String, mastery: i32) -> SocialView {
    let online =
        shown_online(shared, account).and_then(|session| whereabouts(shared, &session, mastery));
    SocialView {
        name,
        id: account.0,
        relation: protocol::SOCIAL_FRIEND,
        online,
    }
}

/// An entry of `relation` with no presence.
fn plain_view(account: AccountId, name: String, relation: u32) -> SocialView {
    SocialView {
        name,
        id: account.0,
        relation,
        online: None,
    }
}

/// Posts `message` to `account`'s session in a world, if it has one.
fn post_to(shared: &Shared, account: AccountId, message: impl FnOnce(u64) -> RawMessage) {
    if let Some(session) = shared.registry.in_world(account)
        && !session.post_line(message(session.id))
    {
        debug!("a social entry could not be queued for a player's AS connection");
    }
}

/// The login's list of `session`'s player (module docs), and its ignores kept on the session.
pub(crate) async fn login_list(shared: &Arc<Shared>, session: &Arc<Session>) -> RawMessage {
    let account = session.account.id;
    let read = shared
        .store
        .call(move |store| {
            let rows = store.friends().list(account)?;
            let ids: Vec<AccountId> = rows.iter().map(|row| row.other).collect();
            let names = store.friends().names(&ids)?;
            let masteries = rows
                .iter()
                .map(|row| (row.relation == Relation::Friend).then(|| mastery_in(store, row.other)))
                .collect::<Vec<_>>();
            Ok::<_, libretrv_store::StoreError>((rows, names, masteries))
        })
        .await;
    let (rows, names, masteries) = match read {
        Ok(Ok(read)) => read,
        Ok(Err(error)) => {
            warn!(%error, "the friends list did not read; an empty one is sent");
            Default::default()
        }
        Err(gone) => {
            warn!(%gone, "the store is gone at the friends list");
            Default::default()
        }
    };
    let mut views = Vec::with_capacity(rows.len());
    let mut ignored = std::collections::BTreeSet::new();
    for ((row, name), mastery) in rows.iter().zip(names).zip(masteries) {
        let Some(name) = name else { continue };
        if row.relation == Relation::Ignored {
            ignored.insert(row.other);
        }
        views.push(match (row.relation, mastery) {
            (Relation::Friend, Some(mastery)) => friend_view(shared, row.other, name, mastery),
            (relation, _) => plain_view(row.other, name, code_of(relation)),
        });
    }
    lock(&session.social).ignored = ignored;
    protocol::social_list(session.id, &views)
}

/// Tells `session`'s player's friends in a world where it is now, or that it went offline when
/// `online` is false or it hides itself (module docs).
pub(crate) fn announce(shared: &Arc<Shared>, session: &Arc<Session>, online: bool) {
    let shared = Arc::clone(shared);
    let session = Arc::clone(session);
    let tracker = shared.tracker.clone();
    tracker.spawn(async move {
        let account = session.account.id;
        let read = shared
            .store
            .call(move |store| {
                let holders = store.friends().holders(account, Relation::Friend)?;
                Ok::<_, libretrv_store::StoreError>((
                    holders,
                    name_in(store, account),
                    mastery_in(store, account),
                ))
            })
            .await;
        let Ok(Ok((holders, name, mastery))) = read else {
            warn!("a player's friends did not read; its presence is not told");
            return;
        };
        let online = (online && !session.hidden())
            .then(|| whereabouts(&shared, &session, mastery))
            .flatten();
        let view = SocialView {
            name,
            id: account.0,
            relation: protocol::SOCIAL_FRIEND,
            online,
        };
        for holder in holders {
            post_to(&shared, holder, |connection| {
                protocol::social_entry(connection, &view)
            });
        }
    });
}

/// `session`'s player logged out: its friends see it offline, unless a newer session of its
/// account is in a world.
pub(crate) fn logged_out(shared: &Arc<Shared>, session: &Arc<Session>) {
    let newer = shared
        .registry
        .in_world(session.account.id)
        .is_some_and(|other| other.id != session.id);
    if !newer {
        announce(shared, session, false);
    }
}

/// What a request or an ignore found of a name: the account and its name as spelt.
type Found = Option<(AccountId, String)>;

async fn find(shared: &Shared, name: &str) -> Found {
    let name = name.to_owned();
    match shared
        .store
        .call(move |store| store.friends().named(&name))
        .await
    {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => {
            warn!(%error, "a player's name did not read");
            None
        }
        Err(gone) => {
            warn!(%gone, "the store is gone at a name");
            None
        }
    }
}

/// Counts `refusal` and gives the `FRIEND_ERROR` of `code` about `name`.
fn friend_refused(shared: &Shared, session: &Session, refusal: FriendRefusal) -> RawMessage {
    info!(session = session.id, %refusal, "a friend request refused");
    shared.telemetry.refused(&refusal);
    let (code, name) = match &refusal {
        FriendRefusal::NoSuchPlayer(name) => (protocol::FRIEND_NO_SUCH_PLAYER, name),
        FriendRefusal::Itself(name) => (protocol::FRIEND_SELF, name),
        FriendRefusal::AlreadyFriends(name) => (protocol::FRIEND_ALREADY, name),
        FriendRefusal::Pending(name) => (protocol::FRIEND_PENDING, name),
        FriendRefusal::Ignore(name) => (protocol::FRIEND_RELATIONSHIP_EXISTS, name),
        FriendRefusal::DoNotDisturb(name) => (protocol::FRIEND_TARGET_DND, name),
        FriendRefusal::ListFull => return protocol::system_line(session.id, LIST_FULL),
    };
    protocol::friend_error(session.id, code, name)
}

/// Why a friend request or an ignore was refused (data/telemetry.yaml `refusals`); the names
/// are never shown in the log (the `Display` leaves them out, the telemetry's key reads the
/// variant alone).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum FriendRefusal {
    #[error("no player of that name")]
    NoSuchPlayer(String),
    #[error("the player asked itself")]
    Itself(String),
    #[error("already friends")]
    AlreadyFriends(String),
    #[error("a request already pending")]
    Pending(String),
    #[error("an ignore of either side")]
    Ignore(String),
    #[error("the target is in do not disturb mode")]
    DoNotDisturb(String),
    #[error("a list holds the most entries")]
    ListFull,
}

/// `FRIEND_ADD {0: name}` of `session`'s player (module docs): the asker's answers.
pub(crate) async fn add(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    name: &str,
) -> Vec<RawMessage> {
    let asker = session.account.id;
    let Some((target, shown)) = find(shared, name).await else {
        let refusal = FriendRefusal::NoSuchPlayer(name.to_owned());
        return vec![friend_refused(shared, session, refusal)];
    };
    if target == asker {
        return vec![friend_refused(
            shared,
            session,
            FriendRefusal::Itself(shown),
        )];
    }
    let dnd = shared.registry.in_world(target).is_some_and(|s| s.dnd());
    let now = now_secs();
    let asked = shared
        .store
        .call(move |store| {
            let mut friends = store.friends();
            let own = friends.relation(asker, target)?;
            let theirs = friends.relation(target, asker)?;
            let refusal = match (own, theirs) {
                (Some(Relation::Friend), _) => Some(Asked::Refused(Refused::AlreadyFriends)),
                (Some(Relation::Ignored), _) | (_, Some(Relation::Ignored)) => {
                    Some(Asked::Refused(Refused::Ignore))
                }
                (Some(Relation::Outgoing), _) => Some(Asked::Refused(Refused::Pending)),
                (Some(Relation::Incoming), _) => {
                    return Ok(if friends.accept(asker, target, now)? {
                        Asked::Accepted
                    } else {
                        Asked::Refused(Refused::Pending)
                    });
                }
                (None, _) if dnd => Some(Asked::Refused(Refused::DoNotDisturb)),
                (None, _) => None,
            };
            if let Some(refusal) = refusal {
                return Ok(refusal);
            }
            let full = |account| {
                let all = friends.list(account)?;
                Ok::<_, libretrv_store::StoreError>(all.len() >= MOST_ENTRIES)
            };
            if full(asker)? || full(target)? {
                return Ok(Asked::Refused(Refused::ListFull));
            }
            friends.request(asker, target, now)?;
            Ok::<_, libretrv_store::StoreError>(Asked::Sent)
        })
        .await;
    let asked = match asked {
        Ok(Ok(asked)) => asked,
        Ok(Err(error)) => {
            warn!(%error, "a friend request was not written");
            return Vec::new();
        }
        Err(gone) => {
            warn!(%gone, "the store is gone at a friend request");
            return Vec::new();
        }
    };
    let refusal = match asked {
        Asked::Sent => {
            info!(session = session.id, "a friend request sent");
            let mine = own_name(shared, session).await;
            post_to(shared, target, |connection| {
                let view = plain_view(asker, mine, protocol::SOCIAL_INCOMING);
                protocol::social_entry(connection, &view)
            });
            let view = plain_view(target, shown, protocol::SOCIAL_OUTGOING);
            return vec![protocol::social_entry(session.id, &view)];
        }
        Asked::Accepted => return accepted(shared, session, target, shown).await,
        Asked::Refused(Refused::AlreadyFriends) => FriendRefusal::AlreadyFriends(shown),
        Asked::Refused(Refused::Ignore) => FriendRefusal::Ignore(shown),
        Asked::Refused(Refused::Pending) => FriendRefusal::Pending(shown),
        Asked::Refused(Refused::DoNotDisturb) => FriendRefusal::DoNotDisturb(shown),
        Asked::Refused(Refused::ListFull) => FriendRefusal::ListFull,
    };
    vec![friend_refused(shared, session, refusal)]
}

/// What the store made of a request.
enum Asked {
    Sent,
    Accepted,
    Refused(Refused),
}

/// A request's refusal, before the name is put in.
enum Refused {
    AlreadyFriends,
    Ignore,
    Pending,
    DoNotDisturb,
    ListFull,
}

/// The name `session`'s player goes by.
pub(crate) async fn own_name(shared: &Shared, session: &Session) -> String {
    let account = session.account.id;
    let label = session.account.label.clone();
    let named = shared
        .store
        .call(move |store| name_in(store, account))
        .await;
    named.unwrap_or_else(|_| protocol::account_name(label.as_deref(), account.0))
}

/// Both sides became friends: each gets the other's entry as a friend, and their badges are
/// due. The answers for `session`'s player.
async fn accepted(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    other: AccountId,
    other_name: String,
) -> Vec<RawMessage> {
    let own = session.account.id;
    info!(session = session.id, "friends made");
    let masteries = shared
        .store
        .call(move |store| (mastery_in(store, own), mastery_in(store, other)))
        .await
        .unwrap_or((1, 1));
    let mine = own_name(shared, session).await;
    let view = friend_view(shared, own, mine, masteries.0);
    post_to(shared, other, |connection| {
        protocol::social_entry(connection, &view)
    });
    for account in [own, other] {
        let host = shared.host_of(account);
        _ = host.post_world(move |_, host| host.friends_badges_due(account));
    }
    let theirs = friend_view(shared, other, other_name, masteries.1);
    vec![protocol::social_entry(session.id, &theirs)]
}

/// `FRIEND_SET_STATE {0: account, 1: state}` of `session`'s player (module docs).
pub(crate) async fn set_state(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    other: i64,
    state: i32,
) -> Vec<RawMessage> {
    let own = session.account.id;
    let other = AccountId(other);
    if other == own {
        return Vec::new();
    }
    let relation = shared
        .store
        .call(move |store| {
            let relation = store.friends().relation(own, other)?;
            Ok::<_, libretrv_store::StoreError>((relation, name_in(store, other)))
        })
        .await;
    let Ok(Ok((relation, name))) = relation else {
        warn!("a relationship did not read; the answer is dropped");
        return Vec::new();
    };
    let Some(relation) = relation else {
        debug!(
            state,
            "a relationship's change for a player not on the list; ignored"
        );
        return Vec::new();
    };
    match (i64::from(state), relation) {
        (3, Relation::Incoming) => {
            let now = now_secs();
            let accept = shared
                .store
                .call(move |store| store.friends().accept(own, other, now))
                .await;
            if matches!(accept, Ok(Ok(true))) {
                return accepted(shared, session, other, name).await;
            }
            Vec::new()
        }
        (4 | 5, _) => {
            let removed = shared
                .store
                .call(move |store| store.friends().remove(own, other))
                .await;
            let Ok(Ok(removed)) = removed else {
                warn!("a relationship's removal was not written");
                return Vec::new();
            };
            if relation == Relation::Ignored {
                lock(&session.social).ignored.remove(&other);
            }
            // The other side's entry: a declined request gets its line.
            if let Some(theirs) = removed.other.filter(|r| *r != Relation::Ignored) {
                let code = if theirs == Relation::Outgoing && relation == Relation::Incoming {
                    protocol::SOCIAL_DECLINED
                } else {
                    protocol::SOCIAL_REMOVED
                };
                let mine = own_name(shared, session).await;
                post_to(shared, other, |connection| {
                    protocol::social_entry(connection, &plain_view(own, mine, code))
                });
            }
            info!(session = session.id, state, "a list entry removed");
            let view = plain_view(other, name, protocol::SOCIAL_REMOVED);
            vec![protocol::social_entry(session.id, &view)]
        }
        _ => {
            debug!(
                state,
                "a relationship's change that does not apply; ignored"
            );
            Vec::new()
        }
    }
}

/// `IGNORE_BY_NAME {0: name}` of `session`'s player (module docs).
pub(crate) async fn ignore(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    name: &str,
) -> Vec<RawMessage> {
    let own = session.account.id;
    let Some((other, shown)) = find(shared, name).await else {
        let refusal = FriendRefusal::NoSuchPlayer(name.to_owned());
        return vec![friend_refused(shared, session, refusal)];
    };
    if other == own {
        return vec![friend_refused(
            shared,
            session,
            FriendRefusal::Itself(shown),
        )];
    }
    let now = now_secs();
    let ignored = shared
        .store
        .call(move |store| {
            let mut friends = store.friends();
            if friends.relation(own, other)? != Some(Relation::Ignored)
                && friends.list(own)?.len() >= MOST_ENTRIES
            {
                return Ok(None);
            }
            friends.ignore(own, other, now).map(Some)
        })
        .await;
    let before = match ignored {
        Ok(Ok(Some(before))) => before,
        Ok(Ok(None)) => return vec![friend_refused(shared, session, FriendRefusal::ListFull)],
        _ => {
            warn!("an ignore was not written");
            return Vec::new();
        }
    };
    lock(&session.social).ignored.insert(other);
    info!(session = session.id, "a player ignored");
    if before.is_some_and(|before| before != Relation::Ignored) {
        let mine = own_name(shared, session).await;
        post_to(shared, other, |connection| {
            protocol::social_entry(connection, &plain_view(own, mine, protocol::SOCIAL_REMOVED))
        });
    }
    vec![
        protocol::friend_error(session.id, protocol::FRIEND_IGNORED, &shown),
        protocol::social_entry(
            session.id,
            &plain_view(other, shown, protocol::SOCIAL_IGNORED),
        ),
    ]
}

/// Whether `addressee`'s player ignores `account` (`crate::chat`'s whispers).
pub(crate) fn ignores(addressee: &Session, account: AccountId) -> bool {
    lock(&addressee.social).ignored.contains(&account)
}

/// `REPORT_SPAM {0: name, 1: line}` of `session`'s player (module docs): `CHAT_ERROR` 5 whatever
/// the name, an audit row the first time per reported account and session.
pub(crate) async fn report_spam(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    name: &str,
) -> RawMessage {
    if let Some((reported, _)) = find(shared, name).await
        && reported != session.account.id
        && lock(&session.social).reported.insert(reported)
    {
        let reporter = session.account.id;
        let written = shared
            .store
            .call(move |store| {
                store
                    .moderation()
                    .report(Actor::server(), reporter, reported)
            })
            .await;
        if let Ok(Ok(report)) = written {
            info!(
                session = session.id,
                report = report.id,
                "a spam report written"
            );
            // The chat admins online hear of it (crate::moderation; ours): the accounts by id.
            let line = format!(
                "Spam report {}: account {} reported account {} (trvctl mod reports).",
                report.id, reporter, reported
            );
            crate::moderation::tell_admins(shared, &line);
        } else {
            warn!("a spam report was not written");
        }
    }
    protocol::chat_error(session.id, protocol::CHAT_SPAM_REPORTED)
}

/// Why an invite or a join was refused (data/telemetry.yaml `refusals`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum JoinRefusal {
    #[error("asked again within the invite gap")]
    TooSoon,
    #[error("the world takes nobody by invite or join")]
    Restricted,
    #[error("a tutorial world")]
    Tutorial,
    #[error("the player is not online")]
    NotFound,
    #[error("the invited player is in do not disturb mode")]
    DoNotDisturb,
    #[error("the Power Rank is below the world's")]
    PowerRank,
    #[error("the Light is below the world's")]
    Light,
    #[error("neither a friend nor an invite")]
    NotInvited,
    #[error("the world is full")]
    Full,
    #[error("a cave is entered by its portal alone")]
    Cave,
}

/// `OnRequestDenied` f0 of a join or an invite into a cave: `$EnterWorldFail_DiscoveryWorld`,
/// `$WorldInviteFail_DiscoveryWorld` (FACT, gap-2-6; the client has no other check).
const DENIED_CAVE: i64 = 6;

/// What a refused invite or join answers: on the world connection (the 0x2F0 event), or on the AS.
pub(crate) enum Answer {
    /// Messages for the world connection.
    World(Vec<RawMessage>),
    /// Done: anything to say went on the AS.
    Told,
}

/// The answer to `refusal` of an invite (`invite`) or a join, by `entity` of `session`.
fn refused(
    shared: &Shared,
    session: &Session,
    entity: u64,
    refusal: JoinRefusal,
    invite: bool,
) -> Answer {
    info!(session = session.id, %refusal, invite, "a world invite or join refused");
    match refusal {
        JoinRefusal::Cave => {
            (shared.telemetry).refused(&libretrv_world::geode::Refusal::CaveInvite)
        }
        refusal => shared.telemetry.refused(&refusal),
    }
    let denied = |reason| Answer::World(vec![protocol::request_denied(entity, reason, invite)]);
    let result = |code, seconds| {
        session.post_line(protocol::world_join_result(session.id, code, seconds));
        Answer::Told
    };
    match refusal {
        JoinRefusal::TooSoon => {
            let left = lock(&session.social)
                .next_invite
                .map_or(Duration::ZERO, |at| {
                    at.saturating_duration_since(Instant::now())
                });
            let seconds = i32::try_from(left.as_secs() + 1).unwrap_or(i32::MAX);
            result(protocol::JOIN_COOLDOWN, seconds)
        }
        JoinRefusal::Restricted => denied(protocol::DENIED_RESTRICTED),
        JoinRefusal::Cave => denied(DENIED_CAVE),
        JoinRefusal::Tutorial => result(protocol::JOIN_TUTORIAL, 0),
        JoinRefusal::NotFound => denied(protocol::DENIED_NOT_FOUND),
        JoinRefusal::DoNotDisturb => result(protocol::JOIN_DND, 0),
        JoinRefusal::PowerRank => denied(protocol::DENIED_POWER_RANK),
        JoinRefusal::Light => denied(protocol::DENIED_LIGHT),
        JoinRefusal::NotInvited => result(protocol::JOIN_NOT_INVITED, 0),
        // `$WorldFullError`, as a full club world refuses (`limits.world_players`).
        JoinRefusal::Full => {
            travel::refuse(session, protocol::WORLD_FULL);
            Answer::Told
        }
    }
}

/// The online player named `name` other than `asker` who does not ignore it, and its name.
pub(crate) async fn reachable(
    shared: &Shared,
    asker: AccountId,
    name: &str,
) -> Option<(Arc<Session>, String)> {
    let (account, shown) = find(shared, name).await?;
    let session = shown_online(shared, account).filter(|_| account != asker)?;
    (!ignores(&session, asker)).then_some((session, shown))
}

/// Whether `account`'s player passes the gates of `level`, through the host of its world.
async fn admitted(
    shared: &Shared,
    account: AccountId,
    level: ZoneLevel,
) -> Result<(), JoinRefusal> {
    let admission = shared
        .host_of(account)
        .call_world(move |_, host| host.tier_admission(account, level))
        .await
        .map_err(|_| JoinRefusal::NotFound)?;
    admission.map_err(|refusal| match refusal {
        TierRefusal::PowerRank { .. } => JoinRefusal::PowerRank,
        TierRefusal::Light { .. } => JoinRefusal::Light,
        TierRefusal::NotInWorld => JoinRefusal::NotFound,
    })
}

/// `InvitePlayer (string name, int)` of `session`'s player, `entity` its own entity, in
/// `instance` (module docs).
pub(crate) async fn invite(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    entity: u64,
    instance: &Arc<Instance>,
    name: &str,
) -> Answer {
    let now = Instant::now();
    let soon = lock(&session.social).next_invite.is_some_and(|at| at > now);
    if soon {
        return refused(shared, session, entity, JoinRefusal::TooSoon, true);
    }
    lock(&session.social).next_invite = Some(now + crate::chat_spam::invite_gap());
    if instance.world.kind == WorldKind::GeodeCave {
        return refused(shared, session, entity, JoinRefusal::Cave, true);
    }
    if restricted(instance.world.kind) {
        return refused(shared, session, entity, JoinRefusal::Restricted, true);
    }
    let inviter = session.account.id;
    let Some((target, shown)) = reachable(shared, inviter, name).await else {
        return refused(shared, session, entity, JoinRefusal::NotFound, true);
    };
    if target.dnd() {
        return refused(shared, session, entity, JoinRefusal::DoNotDisturb, true);
    }
    if let Some(level) = gate_of(instance)
        && let Err(refusal) = admitted(shared, target.account.id, level).await
    {
        return refused(shared, session, entity, refusal, true);
    }
    let mine = own_name(shared, session).await;
    let world = world_shown(shared, instance);
    let message = protocol::world_invite(
        target.id,
        inviter.0,
        &mine,
        &world,
        instance.wire_world_id(),
    );
    {
        let mut social = lock(&target.social);
        social
            .invites
            .retain(|(from, until)| *from != inviter && *until > now);
        social.invites.push((inviter, now + INVITE_LIFETIME));
    }
    if !target.post_line(message) {
        debug!("a world invite could not be queued for the target's AS connection");
    }
    info!(session = session.id, "a world invite sent");
    Answer::World(vec![protocol::invite_sent(entity, &shown)])
}

/// `JoinPlayer (string name)` of `session`'s player, `entity` its own entity (module docs).
pub(crate) async fn join(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    entity: u64,
    name: &str,
) -> Answer {
    let joiner = session.account.id;
    let Some((target, _)) = reachable(shared, joiner, name).await else {
        return refused(shared, session, entity, JoinRefusal::NotFound, false);
    };
    let other = target.account.id;
    let now = Instant::now();
    let invited = {
        let mut social = lock(&session.social);
        social.invites.retain(|(_, until)| *until > now);
        social.invites.iter().any(|(from, _)| *from == other)
    };
    let friends = shared
        .store
        .call(move |store| store.friends().relation(joiner, other))
        .await;
    let friends = matches!(friends, Ok(Ok(Some(Relation::Friend))));
    if !invited && !friends {
        return refused(shared, session, entity, JoinRefusal::NotInvited, false);
    }
    let Some(instance) = shared.worlds.get(target.assignment().world) else {
        return refused(shared, session, entity, JoinRefusal::NotFound, false);
    };
    match instance.world.kind {
        WorldKind::Tutorial => {
            return refused(shared, session, entity, JoinRefusal::Tutorial, false);
        }
        WorldKind::GeodeCave => {
            return refused(shared, session, entity, JoinRefusal::Cave, false);
        }
        kind if restricted(kind) => {
            return refused(shared, session, entity, JoinRefusal::Restricted, false);
        }
        _ => {}
    }
    if let Some(level) = gate_of(&instance)
        && let Err(refusal) = admitted(shared, joiner, level).await
    {
        return refused(shared, session, entity, refusal, false);
    }
    let at = shared
        .host_of(other)
        .call_world(move |_, host| host.whereabouts(other))
        .await
        .ok()
        .flatten()
        .map(|found| found.position.to_array());
    lock(&session.social)
        .invites
        .retain(|(from, _)| *from != other);
    let world = instance.world.id;
    if session.assignment().world == world {
        if let Some(at) = at {
            let host = shared.host_of(joiner);
            _ = host
                .call_world(move |_, host| host.teleport(joiner, at))
                .await;
        }
        info!(session = session.id, "joined a player in its own world");
        return Answer::Told;
    }
    if travel::full(shared, &instance) {
        return refused(shared, session, entity, JoinRefusal::Full, false);
    }
    let club = shared.clubs.read().club_of_world(world);
    let to = club.map_or(Destination::World(world), Destination::Club);
    session.set_arrival(at);
    if travel::change_world(shared, session, to).await.is_err() {
        session.set_arrival(None);
    } else {
        info!(session = session.id, "joining a player's world");
    }
    Answer::Told
}
