//! The club service: every club request of a player goes through
//! [`Clubs`], one at a time. The book judges it ([`Book::plan`]); its changes go to the store in
//! one transaction, then into the book; then the clients are told:
//!
//! - the asker gets the plan's answers first ([`answer`]), as the official server sends them before
//!   the state (OBSERVED: the accept's line, the grid's notices): install keys and their arguments,
//!   which the client fills in itself, as world notices on its world connection for a Club Card's,
//!   the permission grid's and a zone's (`Ask::in_world`; OBSERVED), as `#INFO` lines on the AS
//!   for the rest (OBSERVED, the accept's), a refusal's the same way with its one argument;
//! - every online member and invite of each club the request changed gets the club's state
//!   (`protocol::clubs::club_state`) on its AS connection, and whoever left or was removed the
//!   removal;
//! - every account whose 0x188 changed gets it on its world's thread
//!   (`WorldHost::club_badge_changed`);
//! - each changed zone goes to the players in its world, its record alone
//!   (`WorldHost::club_zone_changed`).
//!
//! The client keeps its clubs itself and drops, unasked, every club its own player is not a
//! member of; it prompts and purges only once its local player exists (FACT `FUN_1402357c0`,
//! `FUN_1402791f0`). So the login frames carry the clubs the account is in, as the official
//! server's do (OBSERVED, aw: before `NM_ACCOUNT_ID`; [`login_states`]), and every club and invite
//! goes again after each world entry's `WORLD_LOCAL_PLAYER_LOADED` ([`entered_world`]), where an
//! invite prompts. A member's first world entry of a session and its logout re-send its clubs'
//! states to the other members, for the online bit; a world change re-sends nothing to them. The
//! logout keeps the member's last time online, and the first entry hands each of its clubs whose
//! Master is gone `president_awol_s` to a PresidentialCandidate ([`awol`]).
//!
//! | Request | Arrives | Command |
//! |---|---|---|
//! | `/club join <club>`, `acceptinvite <club>`, `joinbyid <id>` | `CLUB_COMMAND` 1, 5, 11 | accept |
//! | `/club leave <club>` | `CLUB_COMMAND` 2 | leave |
//! | `/club new <name>` | `CLUB_COMMAND` 3 | create, with the first Club Card or Vault Club Card of the bag ([`create`]) |
//! | `/club invite <player> <club>` | `CLUB_COMMAND` 4 | invite |
//! | `/club promote\|demote\|kick <player> <club>` | `CLUB_COMMAND` 6, 7, 8 | one rank up or down, kick; the player among the club's members |
//! | `/club add\|remove\|clearrankpermissions "<club>" <rank> <permissions>` | `CLUB_COMMAND` 15, 16, 17 (the client rebuilds the text so) | the rank's permissions; each by id or name, apart by spaces or commas |
//! | `/club setrankname "<club>" <rank> "<name>"` | `CLUB_COMMAND` 14, the rank as its number (the client sends it only for privilege 1000 or more) | the rank's name; an empty one gives the rank its own again |
//! | `/club block\|unblock <club> <player>` | `CLUB_COMMAND` 18, 19 | the blocklist (the record's f19); the player is the last word; a blocked player standing in the club's world is told and sent to the hub ([`blocked_out`]) |
//! | `/club portalsoptout`, `portalsoptin`, `getportalsoptout` | `SetAllowInClubHQ`, `RequestClubHQOptOutStatus` on the own 0x188 | the Club HQ opt-out (the hub's club portals pass over the club, `crate::club_hq`), its status |
//! | `/renameworld <name>` | `WORLD_RENAME {0: name}` on the world connection (FACT, its builder `FUN_140476570` sends through the world connection's global) | the club world's name ([`rename_world`]), answered `RENAME_WORLD_RESULT` |
//! | `/club newworld` and any other word | `CLUB_COMMAND` 9 | refused as not served (`$ClubCommand_PlatformNotSupported`) |
//! | the invite prompt's answers | `CLUB_INVITE_ACCEPT`, `CLUB_INVITE_DECLINE`: the club is whichever field names a club the player is invited to (the map's field order is INFERRED) | accept, decline (a decline starts no cooldown) |
//! | a Club Card's name | `Consume (name, i64, i64)` on the card's 0x19E (`crate::world::game`) | create, with that card ([`create`]) |
//! | the club window | the own 0x188's events ([`window_event`]) | each its command; the order and join-chat events answer nothing, not even a refusal, and the fixture auto-pay nothing but the state (OBSERVED) |
//!
//! Club chat: each club has its channel, `|club<id>`
//! (`protocol::clubs::club_channel_name`). A session's channels follow the book
//! ([`sync_channels`]): from its first world entry on, its client is joined to the channel of each
//! club whose chat it hears (above an invite, its rank holding Listen, its join chat on), under the
//! club's name, and taken out when that no longer holds; a rename takes it out and joins it again
//! under the new name, since the client ties the channel to its club by that name (FACT
//! `FUN_140233970`). A removal sends nothing, as the client drops the club's chat with the club
//! (FACT `FUN_1402357c0`). A line on the channel ([`chat_listeners`]) needs the speaker's rank to
//! hold Speak and reaches every session in any world joined to the channel whose rank holds
//! Listen at that moment.
//!
//! Club fixtures (`libretrv_world::club_fixtures`) are done on the club world's thread
//! (`crate::world::host`'s `club_fixtures`), outside the gate: the store refuses a payment the
//! vault no longer holds, a period paid twice and a slot taken, whoever judged first. The blueprints
//! a fixture event may stamp are read here first ([`fixture_blueprints`]); the host then sends the
//! club's id back ([`serve_fixture_news`]), and its members are told its state and given their
//! fixture buffs wherever they are. The auto-pay of each club that has it on runs here, through
//! the gate, every second ([`auto_pay`]).
//!
//! A club is made in this order: a used card shown waiting on the bar
//! (`WorldHost::club_card_to_escrow`, OBSERVED), the plan, then, on the player's world thread, the
//! club's rows and the card's take in one commit (`WorldHost::create_with_club_card`), so that a
//! crash keeps both or neither; then the answer, and the card off the bar, or back in the bag for
//! a refusal. A disband, and the last member's leave, keep the club's row and its world in the
//! store.
//!
//! Club progress (`libretrv_world::clubs` modules `log` and `xp`): each request's plan logs its
//! own entries; a new club logs 1 Created and 6 MemberAdded; what the world hosts log (a club
//! chest's moves) and a club adventure's experience come as [`ClubPost`]s, each written and told
//! as a request's plan is ([`serve_posts`]); the experience's gain is counted on its player
//! (metric 50) and told it with `$GrantClubActivityXp` (ours the line's form and its `{1}`, the
//! club's name). A member's power rank is noted at its world entry
//! (`WorldHost::club_member_seen`), its last time online at its logout ([`logged_out`]).
//! `/clublog` is the client's own: it reads and filters the record's log (INFERRED: `clublog`
//! sits among the client's own commands in the exe, `version` and `copyclubid` beside it, and
//! its answers are in `commands`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError, RwLockReadGuard};

use libretrv_store::{AccountId, Actor, StoreError};
use libretrv_world::club_world::{ClubTemplate, ClubZone};
use libretrv_world::clubs::lines::Line;
use libretrv_world::clubs::{
    Ask, Badge, Book, ClubId, ClubRefusal, Command, Invitee, ListWay, LogEntry, Permission, Plan,
    Rank, RankWay, SharedClubs, lines,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tracing::{debug, info, warn};

use crate::net::lock;
use crate::protocol::{self, clubs as wire};
use crate::server::Shared;
use crate::sessions::Session;
use crate::world::host::{CardTake, FixtureBlueprints, ItemRename};
use crate::world::net_event::{ClubEvent, FixtureEvent};

/// `CLUB_COMMAND` f0 of each `/club` word trvd serves (FACT `FUN_140485b90`).
pub(crate) mod words {
    /// `/club join <club>`.
    pub(crate) const JOIN: i32 = 1;
    /// `/club leave <club>`.
    pub(crate) const LEAVE: i32 = 2;
    /// `/club new <name>`.
    pub(crate) const NEW: i32 = 3;
    /// `/club invite <player> <club>`.
    pub(crate) const INVITE: i32 = 4;
    /// `/club acceptinvite <club>`.
    pub(crate) const ACCEPT_INVITE: i32 = 5;
    /// `/club promote <player> <club>`.
    pub(crate) const PROMOTE: i32 = 6;
    /// `/club demote <player> <club>`.
    pub(crate) const DEMOTE: i32 = 7;
    /// `/club kick <player> <club>`.
    pub(crate) const KICK: i32 = 8;
    /// `/club joinbyid <id>`.
    pub(crate) const JOIN_BY_ID: i32 = 11;
    /// `/club setrankname "<club>" <rank> "<name>"` (FACT `FUN_140484a20`: the client sends the
    /// rank's number, and only for an account of privilege 1000 or more, `FUN_140485b90`).
    pub(crate) const SET_RANK_NAME: i32 = 14;
    /// `/club addrankpermissions "<club>" <rank> <permissions>`.
    pub(crate) const ADD_RANK_PERMISSIONS: i32 = 15;
    /// `/club removerankpermissions "<club>" <rank> <permissions>`.
    pub(crate) const REMOVE_RANK_PERMISSIONS: i32 = 16;
    /// `/club clearrankpermissions "<club>" <rank>`.
    pub(crate) const CLEAR_RANK_PERMISSIONS: i32 = 17;
    /// `/club block <club> <player>`.
    pub(crate) const BLOCK: i32 = 18;
    /// `/club unblock <club> <player>`.
    pub(crate) const UNBLOCK: i32 = 19;
}

/// The club service of a server: the one book and the gate its requests pass one at a time.
pub(crate) struct Clubs {
    book: SharedClubs,
    gate: tokio::sync::Mutex<()>,
    /// The sessions whose first world entry re-sent their clubs to the other members.
    entered: Mutex<BTreeSet<u64>>,
}

impl Clubs {
    /// The service of `book`, loaded from the store at startup.
    pub(crate) fn new(book: SharedClubs) -> Self {
        Self {
            book,
            gate: tokio::sync::Mutex::new(()),
            entered: Mutex::new(BTreeSet::new()),
        }
    }

    pub(crate) fn read(&self) -> RwLockReadGuard<'_, Book> {
        self.book.read().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a request named, for `{0}` of its line: the club and the player as typed.
#[derive(Debug, Default, Clone)]
struct Named {
    club: String,
    player: String,
}

impl Named {
    fn club(club: &str) -> Self {
        Self {
            club: club.to_owned(),
            ..Self::default()
        }
    }

    /// `{0}` of `refusal`'s line: the player for the lines about a player, the cooldown's seconds,
    /// else the club (FACT the texts' arguments, ours the pick).
    fn argument(&self, refusal: ClubRefusal, book: &Book) -> String {
        use ClubRefusal as R;
        match refusal {
            R::TargetNotFound
            | R::TargetOffline
            | R::TargetNotMember
            | R::AlreadyMember
            | R::AlreadyRank
            | R::Blocked => self.player.clone(),
            R::Cooldown => book.data().invite_cooldown_s.to_string(),
            _ => self.club.clone(),
        }
    }
}

/// The online accounts (their world login done) and their sessions.
fn online(shared: &Shared) -> BTreeMap<AccountId, Arc<Session>> {
    let sessions = shared.registry.in_world_sessions().into_iter();
    sessions.map(|s| (s.account.id, s)).collect()
}

/// A name as typed: quotes around it taken off.
fn unquote(name: &str) -> String {
    name.trim().trim_matches('"').trim().to_owned()
}

/// `rest` as `<first word> <the rest>`.
fn first_word(rest: &str) -> (&str, &str) {
    rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
}

/// The member of `club` whose shown name is `name`, without regard to case.
fn member_named(book: &Book, club: ClubId, name: &str) -> Option<AccountId> {
    let members = &book.club(club)?.members;
    let named = |&(&account, member): &(&AccountId, &libretrv_world::clubs::Member)| {
        protocol::account_name(member.name.as_deref(), account.0).eq_ignore_ascii_case(name)
    };
    members.iter().find(named).map(|(&account, _)| account)
}

/// The shown name of `club`'s member `account`, empty for none.
fn member_name(book: &Book, club: ClubId, account: AccountId) -> String {
    let member = book.club(club).and_then(|club| club.members.get(&account));
    member.map_or_else(String::new, |member| {
        protocol::account_name(member.name.as_deref(), account.0)
    })
}

/// `"<club>" <rank> <permissions>` of `/club add|remove|clearrankpermissions`: the club, the rank
/// as typed and each permission's id, by id or name (an unknown one as 255, which the book
/// refuses).
fn rank_list(rest: &str) -> (String, Option<u8>, Vec<u8>) {
    let rest = rest.trim();
    let (club, after) = match rest.strip_prefix('"').and_then(|r| r.split_once('"')) {
        Some((club, after)) => (club, after),
        None => first_word(rest),
    };
    let (rank, permissions) = first_word(after.trim());
    let permissions = permissions.split(|c: char| c.is_whitespace() || c == ',');
    let permissions = (permissions.filter(|p| !p.is_empty()))
        .map(|p| Permission::parse(p).map_or(u8::MAX, Permission::id));
    (unquote(club), rank.parse().ok(), permissions.collect())
}

/// `"<club>" <rank> "<name>"` of `/club setrankname`, as the client rebuilds it (FACT
/// `FUN_140484a20`): the club, the rank's number (none for a word that is no number) and the name.
fn rank_name(rest: &str) -> (String, Option<u8>, String) {
    let rest = rest.trim();
    let (club, after) = match rest.strip_prefix('"').and_then(|r| r.split_once('"')) {
        Some((club, after)) => (club, after),
        None => first_word(rest),
    };
    let (rank, name) = first_word(after.trim());
    (unquote(club), rank.parse().ok(), unquote(name))
}

/// A `CLUB_COMMAND` of `session`'s player: `/club <word> <rest>` (module docs).
pub(crate) async fn command(shared: &Arc<Shared>, session: &Arc<Session>, word: i32, rest: &str) {
    let account = session.account.id;
    let rest = rest.trim();
    let found =
        |name: &str| (shared.clubs.read().find(account, name)).ok_or(ClubRefusal::NoSuchClub);
    let (asked, ask, named): (Result<Command, ClubRefusal>, Ask, Named) = match word {
        words::JOIN | words::ACCEPT_INVITE => {
            let named = Named::club(&unquote(rest));
            let club = found(&named.club);
            (
                club.map(|club| Command::Accept { club }),
                Ask::Accept,
                named,
            )
        }
        words::JOIN_BY_ID => {
            // An id that is no number names no club: the book refuses club 0.
            let club = ClubId(rest.parse().unwrap_or_default());
            (Ok(Command::Accept { club }), Ask::Accept, Named::club(rest))
        }
        words::LEAVE => {
            let named = Named::club(&unquote(rest));
            let club = found(&named.club);
            (club.map(|club| Command::Leave { club }), Ask::Leave, named)
        }
        words::NEW => return create(shared, session, None, &unquote(rest)).await,
        words::INVITE => {
            let (player, club) = first_word(rest);
            let named = Named {
                club: unquote(club),
                player: player.to_owned(),
            };
            let target = invitee(shared, player).await;
            let club = found(&named.club);
            (
                club.map(|club| Command::Invite { club, target }),
                Ask::Invite,
                named,
            )
        }
        words::PROMOTE | words::DEMOTE | words::KICK => {
            let (player, club) = first_word(rest);
            let named = Named {
                club: unquote(club),
                player: player.to_owned(),
            };
            let asked = found(&named.club).and_then(|club| {
                let book = shared.clubs.read();
                let target =
                    member_named(&book, club, player).ok_or(ClubRefusal::TargetNotMember)?;
                Ok(match word {
                    words::KICK => Command::Kick { club, target },
                    up => {
                        let way = if up == words::PROMOTE {
                            RankWay::Promote
                        } else {
                            RankWay::Demote
                        };
                        Command::SetRank {
                            club,
                            target,
                            rank: None,
                            way,
                        }
                    }
                })
            });
            let ask = match word {
                words::KICK => Ask::Kick,
                words::PROMOTE => Ask::SetRank(RankWay::Promote),
                _ => Ask::SetRank(RankWay::Demote),
            };
            (asked, ask, named)
        }
        words::ADD_RANK_PERMISSIONS
        | words::REMOVE_RANK_PERMISSIONS
        | words::CLEAR_RANK_PERMISSIONS => {
            let (club, rank, permissions) = rank_list(rest);
            let way = match word {
                words::ADD_RANK_PERMISSIONS => ListWay::Add,
                words::REMOVE_RANK_PERMISSIONS => ListWay::Remove,
                _ => ListWay::Clear,
            };
            let named = Named::club(&club);
            let asked = found(&club).map(|club| Command::RankPermissions {
                club,
                // A rank that is no number: 255, which the book refuses as no rank.
                rank: rank.unwrap_or(u8::MAX),
                permissions,
                way,
            });
            (asked, Ask::RankPermissions, named)
        }
        words::SET_RANK_NAME => {
            let (club, rank, name) = rank_name(rest);
            let named = Named::club(&club);
            let asked = found(&club).map(|club| Command::SetRankName {
                club,
                // A rank that is no number: 255, which the book refuses as no rank.
                rank: rank.unwrap_or(u8::MAX),
                name: Some(name),
            });
            (asked, Ask::RankName, named)
        }
        words::BLOCK | words::UNBLOCK => {
            let (club, player) = rest.rsplit_once(char::is_whitespace).unwrap_or(("", rest));
            let named = Named {
                club: unquote(club),
                player: player.to_owned(),
            };
            let target = account_named(shared, player).await;
            let asked = found(&named.club).and_then(|club| {
                let target = target.ok_or(ClubRefusal::TargetNotMember)?;
                Ok(if word == words::BLOCK {
                    Command::Block { club, target }
                } else {
                    Command::Unblock { club, target }
                })
            });
            (asked, Ask::Other, named)
        }
        other => {
            debug!(word = other, "a /club word trvd does not serve; refused");
            (Err(ClubRefusal::Unsupported), Ask::Other, Named::club(rest))
        }
    };
    match asked {
        Ok(asked) => ask_book(shared, session, asked, &named, Loud::Yes).await,
        // A club named by name that names none: the plain "does not exist" line.
        Err(ClubRefusal::NoSuchClub) => {
            refuse(shared, session, ClubRefusal::NoSuchClub, Ask::Other, &named);
        }
        Err(refusal) => refuse(shared, session, refusal, ask, &named),
    }
}

/// A club window event of `session`'s player (module docs).
pub(crate) async fn window_event(shared: &Arc<Shared>, session: &Arc<Session>, event: ClubEvent) {
    use ClubEvent as E;
    let club_of = |id: i64| ClubId(id);
    let target_of = |id: i64| AccountId(id);
    // A rank or permission past a u8 as 255, which the book refuses.
    let small = |n: i64| u8::try_from(n).unwrap_or(u8::MAX);
    let (asked, loud) = match event {
        E::ShowLast(club) => (
            Command::ShowLast {
                club: club_of(club),
            },
            Loud::No,
        ),
        E::ShowEarlier(club) => (
            Command::ShowEarlier {
                club: club_of(club),
            },
            Loud::No,
        ),
        E::Invite(club, player) => {
            let target = invitee(shared, &player).await;
            let command = Command::Invite {
                club: club_of(club),
                target,
            };
            let named = Named {
                club: club_name(shared, club_of(club)),
                player,
            };
            return ask_book(shared, session, command, &named, Loud::Yes).await;
        }
        E::Kick(club, member) => {
            let (club, target) = (club_of(club), target_of(member));
            (Command::Kick { club, target }, Loud::Yes)
        }
        E::Leave(club) => (
            Command::Leave {
                club: club_of(club),
            },
            Loud::Yes,
        ),
        E::Disband(club) => (
            Command::Disband {
                club: club_of(club),
            },
            Loud::Yes,
        ),
        E::Rename(club, name) => (
            Command::Rename {
                club: club_of(club),
                name,
            },
            Loud::Yes,
        ),
        E::MakePrimary(club) => {
            let club = (club != 0).then(|| club_of(club));
            (Command::MakePrimary { club }, Loud::Yes)
        }
        E::Promote(club, member, rank) | E::Demote(club, member, rank) => {
            let way = if matches!(event, E::Promote(..)) {
                RankWay::Promote
            } else {
                RankWay::Demote
            };
            let (club, target, rank) = (club_of(club), target_of(member), Some(small(rank)));
            (
                Command::SetRank {
                    club,
                    target,
                    rank,
                    way,
                },
                Loud::Yes,
            )
        }
        E::SetMotd(club, text) => (
            Command::SetMotd {
                club: club_of(club),
                text,
            },
            Loud::Yes,
        ),
        E::SetJoinChat(club, on) => (
            Command::SetJoinChat {
                club: club_of(club),
                on,
            },
            Loud::No,
        ),
        E::SetRankPermission(club, rank, permission, on) => {
            let (rank, permission) = (small(rank), small(permission));
            let club = club_of(club);
            (
                Command::SetRankPermission {
                    club,
                    rank,
                    permission,
                    on,
                },
                Loud::Yes,
            )
        }
        E::ResetRankPermission(club, rank) => {
            let (club, rank) = (club_of(club), small(rank));
            (Command::ResetRankPermissions { club, rank }, Loud::Yes)
        }
        E::RestrictZone(club, zone, mask, level) => {
            let club = club_of(club);
            let asked = Command::RestrictZone {
                club,
                zone,
                mask,
                level,
            };
            (asked, Loud::Yes)
        }
        E::SetZoneDamageable(club, zone, on) => {
            let club = club_of(club);
            (Command::SetZoneDamageable { club, zone, on }, Loud::Yes)
        }
        E::SetZoneRestrictType(club, zone, by_account) => {
            let club = club_of(club);
            let asked = Command::SetZoneRestrictType {
                club,
                zone,
                by_account,
            };
            (asked, Loud::Yes)
        }
        E::SetZoneRestrictPlayer(club, zone, account, on) => {
            let (club, target) = (club_of(club), target_of(account));
            let asked = Command::SetZoneBuilder {
                club,
                zone,
                target,
                on,
            };
            (asked, Loud::Yes)
        }
        E::SetFixtureAutoPay(club, on) => {
            let club = club_of(club);
            (Command::SetFixtureAutoPay { club, on }, Loud::Yes)
        }
        E::SetHqAllowed(club, allowed) => {
            let club = club_of(club);
            (Command::SetHqAllowed { club, allowed }, Loud::Yes)
        }
        E::HqStatus(club) => (
            Command::HqStatus {
                club: club_of(club),
            },
            Loud::Yes,
        ),
        E::SetWorldTextId(club, text) => (
            Command::SetWorldTextId {
                club: club_of(club),
                text,
            },
            Loud::Yes,
        ),
    };
    if let Command::RestrictZone { club, .. }
    | Command::SetZoneDamageable { club, .. }
    | Command::SetZoneRestrictType { club, .. }
    | Command::SetZoneBuilder { club, .. } = asked
        && standing_in(shared, session) != Some(club)
    {
        let named = Named::club(&club_name(shared, club));
        return refuse(
            shared,
            session,
            ClubRefusal::NotClubWorld,
            asked.ask(),
            &named,
        );
    }
    let named = named_of(shared, &asked);
    ask_book(shared, session, asked, &named, loud).await;
}

/// The club whose world `session`'s player stands in, if it is one's: a zone request names its own
/// world's club (FACT `FUN_14022d220`), and is refused anywhere else.
fn standing_in(shared: &Shared, session: &Session) -> Option<ClubId> {
    let world = session.assignment().world;
    let served = shared.worlds.all();
    served
        .into_iter()
        .find(|instance| instance.world.id == world)?
        .club
}

/// The name of `club`, empty for none.
fn club_name(shared: &Shared, club: ClubId) -> String {
    let book = shared.clubs.read();
    book.club(club)
        .map(|club| club.name.clone())
        .unwrap_or_default()
}

/// What a window event's command names, for its line: the club's name and the member's.
fn named_of(shared: &Shared, command: &Command) -> Named {
    let (club, target) = match command {
        Command::Kick { club, target }
        | Command::SetRank { club, target, .. }
        | Command::SetZoneBuilder { club, target, .. } => (*club, Some(*target)),
        Command::Leave { club }
        | Command::Disband { club }
        | Command::Rename { club, .. }
        | Command::ShowLast { club }
        | Command::ShowEarlier { club }
        | Command::SetMotd { club, .. }
        | Command::SetJoinChat { club, .. }
        | Command::SetRankPermission { club, .. }
        | Command::ResetRankPermissions { club, .. }
        | Command::RestrictZone { club, .. }
        | Command::SetZoneDamageable { club, .. }
        | Command::SetZoneRestrictType { club, .. }
        | Command::SetFixtureAutoPay { club, .. }
        | Command::SetHqAllowed { club, .. }
        | Command::HqStatus { club }
        | Command::MakePrimary { club: Some(club) } => (*club, None),
        _ => return Named::default(),
    };
    let player = target.map(|target| member_name(&shared.clubs.read(), club, target));
    Named {
        club: club_name(shared, club),
        player: player.unwrap_or_default(),
    }
}

/// Whether a refusal is answered with its line: the order and join-chat events answer nothing,
/// and the accept's own `AddToDisplayPriorityList` may come before
/// the accept is done.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Loud {
    Yes,
    No,
}

/// Makes a club named `name` with the Club Card `card` that `session`'s player used, or with
/// `None` (`/club new`) the first Club Card or Vault Club Card of its bag; the card's type is the
/// club's (module docs). The card is taken only once the store holds the club.
pub(crate) async fn create(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    card: Option<i64>,
    name: &str,
) {
    let clubs = &shared.clubs;
    let _gate = clubs.gate.lock().await;
    let account = session.account.id;
    let named = Named::club(name.trim());
    let host = shared.host_of(account);
    // A used card waits on the bar while its name is judged (module docs).
    let held = host.call_world(move |_, world| {
        let held = world.club_card(account, card);
        if let (Some(item), Some(_)) = (card, held) {
            world.club_card_to_escrow(account, item);
        }
        held
    });
    let held = held.await.ok().flatten();
    let escrowed = card.filter(|_| held.is_some());
    let back = |returned: bool| {
        if let Some(item) = escrowed {
            let account = session.account.id;
            let posted = shared
                .host_of(account)
                .post_world(move |_, world| world.club_card_from_escrow(account, item, returned));
            if !posted {
                debug!("a Club Card's wait found no world thread");
            }
        }
    };
    let command = Command::Create {
        name: name.to_owned(),
        card: held.map(|(_, kind)| kind),
        by_card: card.is_some(),
    };
    let ask = command.ask();
    // A refusal, then the card back in the bag.
    let refused = |refusal: ClubRefusal| {
        refuse(shared, session, refusal, ask, &named);
        back(true);
    };
    let planned = clubs
        .read()
        .plan(account, command, crate::travel::unix_now());
    let mut plan = match (planned, held) {
        (Ok(plan), Some(_)) if plan.create.is_some() => plan,
        (Err(refusal), _) => return refused(refusal),
        _ => return refused(ClubRefusal::NoCard),
    };
    let (Some(new), Some((item, _))) = (plan.create.clone(), held) else {
        return;
    };
    let made = host
        .call_world(move |store, world| world.create_with_club_card(store, account, item, &new));
    let record = match made.await {
        Ok(CardTake::Made(record)) => *record,
        Ok(CardTake::NameTaken) => return refused(ClubRefusal::NameTaken),
        Ok(CardTake::NoCard) => return refused(ClubRefusal::NoCard),
        Ok(CardTake::Failed) | Err(_) => {
            warn!("a club could not be stored; refused");
            let failed = Line::with(lines::failed(ask), named.club.clone());
            answer(shared, session, ask, &[failed]);
            return back(true);
        }
    };
    let club = record.club.id;
    clubs
        .book
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(record);
    plan.touched.insert(club);
    // Its log's first entries and the maker's join event (libretrv_world::clubs module `log`).
    let made = clubs
        .read()
        .plan_created(club, account, crate::travel::unix_now());
    if let Ok(made) = made {
        match write(shared, Actor::server(), &made).await {
            Ok(()) => {
                plan.changes.extend(made.changes);
                plan.events.extend(made.events);
            }
            Err(error) => warn!(%error, "a new club's log could not be stored"),
        }
    }
    info!(account = %account, %club, "club created");
    done(shared, session, &plan, ask);
    back(false);
}

/// What a world host asks of the club service ([`serve_posts`]).
#[derive(Debug)]
pub(crate) enum ClubPost {
    /// Entries for `club`'s log (`WorldHost::club_log`).
    Log {
        club: ClubId,
        entries: Vec<LogEntry>,
    },
    /// `amount` experience that `by`'s player earned for `club`.
    Experience {
        club: ClubId,
        by: AccountId,
        amount: i64,
    },
    /// `club`'s state again to its online members: a change the book took outside the club
    /// service (`WorldHost::rally_changed`, its heroes' f20).
    State { club: ClubId },
}

/// Carries out the world hosts' club posts one at a time, until trvd shuts down.
pub(crate) fn serve_posts(shared: &Arc<Shared>, mut posts: UnboundedReceiver<ClubPost>) {
    let served = Arc::clone(shared);
    shared.tracker.spawn(async move {
        loop {
            let post = tokio::select! {
                () = served.shutdown.cancelled() => break,
                post = posts.recv() => post,
            };
            match post {
                None => break,
                Some(ClubPost::Log { club, entries }) => {
                    log(&served, club, entries).await;
                }
                Some(ClubPost::Experience { club, by, amount }) => {
                    experience(&served, club, by, amount).await;
                }
                Some(ClubPost::State { club }) => {
                    send_state(&served, &online(&served), club, None);
                }
            }
        }
    });
}

/// Writes and tells a plan that `make` makes of the book through the gate, outside a player's
/// request: the plan when it went through.
async fn planned(
    shared: &Arc<Shared>,
    make: impl FnOnce(&Book) -> Result<Plan, ClubRefusal>,
) -> Option<Plan> {
    let clubs = &shared.clubs;
    let _gate = clubs.gate.lock().await;
    let made = make(&clubs.read());
    let plan = match made {
        Ok(plan) => plan,
        Err(refusal) => {
            debug!(%refusal, "a club post refused");
            return None;
        }
    };
    if let Err(error) = write(shared, Actor::server(), &plan).await {
        warn!(%error, "a club post could not be stored; dropped");
        return None;
    }
    if !plan.changes.is_empty() {
        clubs
            .book
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .apply(&plan);
        tell(shared, &plan);
    }
    Some(plan)
}

/// Logs `entries` in `club`'s log, its state told to its online members: the log API outside a
/// club request (`libretrv_world::clubs` module `log`). Whether they were stored.
pub(crate) async fn log(shared: &Arc<Shared>, club: ClubId, entries: Vec<LogEntry>) -> bool {
    let now = crate::travel::unix_now();
    planned(shared, |book| book.plan_log(club, entries, now))
        .await
        .is_some()
}

/// Gives `club` `amount` experience that `by`'s player earned, within the club's day's cap
/// (`libretrv_world::clubs` module `xp`): its gain counted on the player (metric 50) and told it.
/// The experience gained.
pub(crate) async fn experience(
    shared: &Arc<Shared>,
    club: ClubId,
    by: AccountId,
    amount: i64,
) -> i64 {
    let now = crate::tower::now_ms();
    let mut gained = 0;
    let made = planned(shared, |book| {
        let (plan, gain) = book.plan_experience(club, Some(by), amount, now)?;
        gained = gain;
        Ok(plan)
    })
    .await;
    if made.is_none() || gained == 0 {
        return 0;
    }
    info!(account = %by, %club, gained, "club experience earned");
    let host = shared.host_of(by);
    if !host.post_world(move |_, world| world.count_club_experience(by, gained)) {
        debug!("a club experience count found no world thread");
    }
    if let Some(session) = shared.registry.in_world(by) {
        let args = [gained.to_string(), club_name(shared, club)];
        session.post_line(wire::club_answer(session.id, GRANT_LINE, &args));
    }
    gained
}

/// The line of experience earned for a club (FACT the install's "You earned {0} club experience
/// for {1}.").
const GRANT_LINE: &str = "$GrantClubActivityXp";

/// Who `name` names for an invite: an online account of that name without regard to case, else
/// whether any account holds it.
async fn invitee(shared: &Shared, name: &str) -> Invitee {
    let named = |label: Option<&str>, id: AccountId| {
        protocol::account_name(label, id.0).eq_ignore_ascii_case(name)
    };
    let sessions = shared.registry.in_world_sessions();
    let found = (sessions.into_iter()).find(|s| named(s.account.label.as_deref(), s.account.id));
    if let Some(session) = found {
        let account = session.account.id;
        let name = session.account.label.clone();
        return Invitee::Online { account, name };
    }
    if account_named(shared, name).await.is_some() {
        Invitee::Offline
    } else {
        Invitee::Unknown
    }
}

/// The account whose shown name is `name`, without regard to case, online or not.
async fn account_named(shared: &Shared, name: &str) -> Option<AccountId> {
    let name = name.to_owned();
    shared
        .store
        .call(move |store| {
            let accounts = store.accounts().list().unwrap_or_default();
            let named = |a: &&libretrv_store::Account| {
                protocol::account_name(a.display_name.as_deref(), a.id.0)
                    .eq_ignore_ascii_case(&name)
            };
            accounts.iter().find(named).map(|account| account.id)
        })
        .await
        .ok()
        .flatten()
}

/// The invite prompt's answer, `CLUB_INVITE_ACCEPT` (`accept`) or `CLUB_INVITE_DECLINE`, with its
/// two fields: the club is whichever names a club `session`'s player is invited to (module docs).
/// A decline starts no invite cooldown.
pub(crate) async fn invite_answer(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    accept: bool,
    fields: [Option<i64>; 2],
) {
    let account = session.account.id;
    let club = {
        let book = shared.clubs.read();
        let invited = |club: ClubId| {
            let standing = book.standing(club, account);
            standing.is_some_and(|standing| standing.rank == Rank::INVITED)
        };
        fields
            .into_iter()
            .flatten()
            .map(ClubId)
            .find(|&club| invited(club))
    };
    let Some(club) = club else {
        debug!("an invite answer naming no club the player is invited to; refused");
        let refusal = ClubRefusal::NotInvited;
        return refuse(shared, session, refusal, Ask::Accept, &Named::default());
    };
    let named = Named::club(&club_name(shared, club));
    let asked = if accept {
        Command::Accept { club }
    } else {
        Command::Decline { club }
    };
    ask_book(shared, session, asked, &named, Loud::Yes).await;
}

/// Renames `club` to `name` with `session`'s player's Club Rename Tag `item` (`ResetName (i64
/// club, string name)` on the tag's 0x2EC): the book's plan of the Master's rename, as the club
/// window's own `Rename` plans it, stored with the tag's take in one commit
/// (`crate::world::host::WorldHost::rename_club_with_tag`), then the clients told. The answer is
/// the tag's own `OnNameChangeReponse (int)`, never the club window's line: 0x1D the rename, 0x1F
/// a name taken, 0x20 a name the rules refuse, else a failure that keeps the tag (FACT the codes,
/// `FUN_140231100`).
pub(crate) async fn rename_with_tag(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    item: i64,
    club: i64,
    name: &str,
) {
    use crate::world::net_event as ev;
    let clubs = &shared.clubs;
    let _gate = clubs.gate.lock().await;
    let account = session.account.id;
    let host = shared.host_of(account);
    let answer = |code: i32| {
        let params = [ev::Param::Int(code.into())];
        let component = ev::CLUB_RENAMER_COMPONENT;
        let posted =
            host.post_world(move |_, world| world.rename_answer(account, item, component, &params));
        if !posted {
            debug!("a Club Rename Tag's answer found no world thread");
        }
    };
    let command = Command::Rename {
        club: ClubId(club),
        name: name.trim().to_owned(),
    };
    let ask = command.ask();
    let planned = clubs
        .read()
        .plan(account, command, crate::travel::unix_now());
    let mut plan = match planned {
        Ok(plan) => plan,
        Err(refusal) => {
            shared.telemetry.refused(&refusal);
            info!(account = %account, %refusal, "a Club Rename Tag's rename refused");
            return answer(match refusal {
                ClubRefusal::NameTaken => ev::CLUB_RENAME_NAME_TAKEN,
                ClubRefusal::BadName => ev::CLUB_RENAME_BAD_NAME,
                _ => ev::CLUB_RENAME_FAILED,
            });
        }
    };
    let (by, changes) = (plan.by, plan.changes.clone());
    let taken = host.call_world(move |store, world| {
        world.rename_club_with_tag(store, account, item, by, &changes)
    });
    match taken.await {
        Ok(ItemRename::Done) => {}
        Ok(ItemRename::NoItem) => {
            return debug!("a Club Rename Tag's rename with no tag in the bag; ignored");
        }
        Ok(ItemRename::NameTaken) => {
            shared.telemetry.refused(&ClubRefusal::NameTaken);
            return answer(ev::CLUB_RENAME_NAME_TAKEN);
        }
        Ok(ItemRename::Refused(_) | ItemRename::Failed) | Err(_) => {
            return answer(ev::CLUB_RENAME_FAILED);
        }
    }
    info!(account = %account, club, "club renamed with a Club Rename Tag");
    plan.lines.clear();
    done(shared, session, &plan, ask);
}

/// `account`'s player now goes by `name` (`None` while it has none): its place in each club's
/// book, then each club's state sent again to its members online (`crate::renames`).
pub(crate) fn member_renamed(shared: &Shared, account: AccountId, name: Option<&str>) {
    let changed = shared
        .clubs
        .book
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .renamed(account, name);
    if changed.is_empty() {
        return;
    }
    let online = online(shared);
    for club in changed {
        send_state(shared, &online, club, None);
    }
}

/// Answers `refusal` of a request asking `ask`: counted, and its line to the asker, its one
/// argument the one its text names ([`Named::argument`]).
fn refuse(shared: &Shared, session: &Session, refusal: ClubRefusal, ask: Ask, named: &Named) {
    shared.telemetry.refused(&refusal);
    let argument = named.argument(refusal, &shared.clubs.read());
    info!(account = %session.account.id, %refusal, "club request refused");
    answer(
        shared,
        session,
        ask,
        &[Line::with(refusal.key(ask), argument)],
    );
}

/// Sends `session`'s player the answers `lines` of a request asking `ask`, in order: world
/// notices on its world connection when the ask's are ([`Ask::in_world`]), else `#INFO` lines on
/// the AS (module docs).
fn answer(shared: &Shared, session: &Session, ask: Ask, lines: &[Line]) {
    if lines.is_empty() {
        return;
    }
    if ask.in_world() {
        let notices: Vec<_> = (lines.iter())
            .map(|line| wire::club_notice(line.key, &line.args))
            .collect();
        let account = session.account.id;
        let host = shared.host_of(account);
        if !host.post_world(move |_, world| world.club_notices(account, notices)) {
            debug!("a club answer found no world thread");
        }
        return;
    }
    for line in lines {
        session.post_line(wire::club_answer(session.id, line.key, &line.args));
    }
}

/// One club request of `session`'s player through the gate: the book's plan, the store, the book,
/// then the clients (module docs); a refusal answered with its line when `loud`.
async fn ask_book(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    command: Command,
    named: &Named,
    loud: Loud,
) {
    let clubs = &shared.clubs;
    let _gate = clubs.gate.lock().await;
    let ask = command.ask();
    let account = session.account.id;
    let plan = clubs
        .read()
        .plan(account, command, crate::travel::unix_now());
    let plan = match plan {
        Ok(plan) => plan,
        Err(refusal) if loud == Loud::Yes => return refuse(shared, session, refusal, ask, named),
        Err(refusal) => {
            shared.telemetry.refused(&refusal);
            return debug!(%refusal, "a club window event refused; nothing answers it");
        }
    };
    // Only `create` makes clubs (the card is taken in the same step).
    if plan.create.is_some() {
        return warn!("a club creation planned outside `create`; dropped");
    }
    if let Err(error) = write(shared, Actor::server(), &plan).await {
        warn!(%error, "a club request could not be stored; refused");
        let failed = Line::with(lines::failed(ask), named.club.clone());
        return answer(shared, session, ask, &[failed]);
    }
    done(shared, session, &plan, ask);
}

/// Writes `plan`'s changes to the store in one transaction, audited as `actor`.
async fn write(shared: &Shared, actor: Actor, plan: &Plan) -> Result<(), String> {
    if plan.changes.is_empty() {
        return Ok(());
    }
    let (by, changes) = (plan.by, plan.changes.clone());
    let written = shared
        .store
        .call(move |store| store.clubs().write(actor, by, &changes))
        .await;
    written
        .map_err(|gone| gone.to_string())
        .and_then(|written| written.map_err(|error| error.to_string()))
}

/// `plan` of a request asking `ask` is stored: the book takes it, the asker gets its answers, then
/// the clients are told.
fn done(shared: &Arc<Shared>, session: &Session, plan: &Plan, ask: Ask) {
    shared
        .clubs
        .book
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .apply(plan);
    info!(account = %session.account.id, clubs = plan.touched.len(), "club request done");
    answer(shared, session, ask, &plan.lines);
    tell(shared, plan);
}

/// Tells the clients what `plan` changed (module docs).
fn tell(shared: &Arc<Shared>, plan: &Plan) {
    let online = online(shared);
    // A renamed club's or world's served world: its entry shows the new name to whoever enters
    // next. A blocked player standing in the club's world leaves it.
    for change in &plan.changes {
        use libretrv_store::ClubChange as C;
        match change {
            C::Rename { club, .. } | C::WorldName { club, .. } => {
                (shared.worlds.all().into_iter())
                    .filter(|instance| instance.club == Some(*club))
                    .for_each(|instance| instance.reshow_club(shared));
            }
            C::Block { club, account } => blocked_out(shared, *account, *club),
            _ => {}
        }
    }
    for &club in &plan.touched {
        send_state(shared, &online, club, None);
    }
    for &(club, account) in &plan.removed {
        if let Some(session) = online.get(&account) {
            session.post_line(wire::club_removed(session.id, club));
        }
        removed_from_world(shared, account, club);
    }
    for &(club, zone) in &plan.zoned {
        zone_changed(shared, club, zone);
    }
    let book = shared.clubs.read();
    for &account in &plan.badges {
        if online.contains_key(&account) {
            let badge = book.badge(account);
            badge_changed(shared, account, badge);
        }
    }
    let members = (plan.touched.iter())
        .filter_map(|&club| book.club(club))
        .flat_map(|club| club.members.keys().copied());
    let told: BTreeSet<AccountId> = members
        .chain(plan.removed.iter().map(|&(_, account)| account))
        .collect();
    drop(book);
    for session in told.iter().filter_map(|account| online.get(account)) {
        if lock(&shared.clubs.entered).contains(&session.id) {
            sync_channels(shared, session);
        }
    }
}

/// Brings the club chat channels of `session`'s client in step with the book (module docs): out
/// of each it no longer hears, or that was renamed, then into each it hears and is not in.
fn sync_channels(shared: &Shared, session: &Session) {
    let account = session.account.id;
    let joined = session.club_channels();
    let (heard, still_in) = {
        let book = shared.clubs.read();
        let still_in: BTreeSet<ClubId> = (joined.keys().copied())
            .filter(|&club| book.standing(club, account).is_some())
            .collect();
        (book.heard_channels(account), still_in)
    };
    for (&club, shown) in &joined {
        if heard.get(&club) == Some(shown) {
            continue;
        }
        session.leave_club_channel(club);
        // Out of the club: its client dropped the channel with the club's removal.
        if still_in.contains(&club) {
            session.post_line(wire::club_channel_left(session.id, club));
        }
    }
    for (club, shown) in heard {
        if joined.get(&club) != Some(&shown) {
            session.join_club_channel(club, &shown);
            session.post_line(wire::club_channel_joined(session.id, club, &shown));
        }
    }
}

/// Who hears `session`'s player's line on `club`'s chat channel, besides itself: every session
/// in a world joined to the channel whose player's rank holds Listen (module docs). `None`, the
/// refusal counted and its line sent, when the speaker's rank lacks Speak.
pub(crate) fn chat_listeners(
    shared: &Shared,
    session: &Session,
    club: ClubId,
) -> Option<Vec<Arc<Session>>> {
    let book = shared.clubs.read();
    if !book.chats(club, session.account.id, Permission::ClubChatSpeak) {
        drop(book);
        let named = Named::club(&club_name(shared, club));
        let refusal = ClubRefusal::NoPermission;
        refuse(shared, session, refusal, Ask::Other, &named);
        return None;
    }
    let hears = |listener: &Arc<Session>| {
        listener.id != session.id
            && listener.club_channels().contains_key(&club)
            && book.chats(club, listener.account.id, Permission::ClubChatListen)
    };
    let sessions = shared.registry.in_world_sessions().into_iter();
    Some(sessions.filter(hears).collect())
}

/// Sends `club`'s state to each of its online members and invites but `besides`, every member
/// shown online when `online` holds it.
fn send_state(
    shared: &Shared,
    online: &BTreeMap<AccountId, Arc<Session>>,
    club: ClubId,
    besides: Option<AccountId>,
) {
    let book = shared.clubs.read();
    let Some(found) = book.club(club) else {
        return;
    };
    let world = protocol::wire_world_id(found.world.0);
    let is_online = |account: AccountId| online.contains_key(&account);
    for account in found.members.keys().filter(|&&a| Some(a) != besides) {
        if let Some(session) = online.get(account) {
            let state = wire::club_state(session.id, found, book.data(), is_online, world);
            if !session.post_line(state) {
                debug!("a club state could not be queued; the next one carries it");
            }
        }
    }
}

/// `club` changed the zone `key` of its world: if the world is served, its host shows the players
/// there that record (`WorldHost::club_zone_changed`).
fn zone_changed(shared: &Shared, club: ClubId, key: u32) {
    let Some(world) = shared.clubs.read().club(club).map(|club| club.world) else {
        return;
    };
    let Some(instance) = shared.worlds.get(world) else {
        return;
    };
    let posted = (instance.host).post_world(move |_, host| host.club_zone_changed(world, key));
    if !posted {
        debug!("a club's zone change found no world thread");
    }
}

/// `account`'s 0x188 is `badge` now: its world's host tells its client and the players who see it.
fn badge_changed(shared: &Shared, account: AccountId, badge: Badge) {
    let host = shared.host_of(account);
    let posted = host.post_world(move |_, host| host.club_badge_changed(account, &badge));
    if !posted {
        debug!("a club badge change found no world thread");
    }
}

/// The states of `session`'s clubs for its login frames, before `NM_ACCOUNT_ID` (OBSERVED, aw's
/// login: the club window is filled before the first world loads). Invites stay out: the client
/// prompts only for a club new to it once its local player exists (FACT `FUN_1402357c0`), so
/// they come after the world entry ([`entered_world`]), as every state does again then. The
/// account counts as online.
pub(crate) fn login_states(shared: &Shared, session: &Session) -> Vec<libretrv_codec::RawMessage> {
    let account = session.account.id;
    let online = online(shared);
    let is_online = |member: AccountId| member == account || online.contains_key(&member);
    let book = shared.clubs.read();
    let joined = |club: &&libretrv_world::clubs::Club| {
        (club.members.get(&account)).is_some_and(|member| member.rank > Rank::INVITED)
    };
    let held = book.clubs_of(account).into_iter();
    let held = held.filter_map(|club| book.club(club)).filter(joined);
    held.map(|club| {
        let world = protocol::wire_world_id(club.world.0);
        wire::club_state(session.id, club, book.data(), is_online, world)
    })
    .collect()
}

/// `session`'s player has entered a world: once its `WORLD_LOCAL_PLAYER_LOADED` went out, every
/// club and invite of its account goes to it; at its first entry of the session its client is
/// joined to its clubs' chat channels after those states, and the other online members are sent
/// the clubs again, to show it online.
pub(crate) fn entered_world(shared: &Arc<Shared>, session: &Arc<Session>) {
    let account = session.account.id;
    let first = lock(&shared.clubs.entered).insert(session.id);
    let mut online = online(shared);
    online.insert(account, Arc::clone(session));
    let held = {
        let book = shared.clubs.read();
        let held = book.clubs_of(account);
        let is_online = |account: AccountId| online.contains_key(&account);
        for club in held.iter().filter_map(|&club| book.club(club)) {
            let world = protocol::wire_world_id(club.world.0);
            let state = wire::club_state(session.id, club, book.data(), is_online, world);
            session.post_line(state);
        }
        held
    };
    if first {
        sync_channels(shared, session);
        for &club in &held {
            send_state(shared, &online, club, Some(account));
        }
        if !held.is_empty() {
            tokio::spawn(awol(Arc::clone(shared), held));
        }
    }
}

/// Hands each of `clubs` whose Master is gone `president_awol_s` to a PresidentialCandidate
/// ([`Book::plan_awol`]), through the gate, as a request no one asked: stored, applied, logged and
/// told.
async fn awol(shared: Arc<Shared>, clubs: Vec<ClubId>) {
    let _gate = shared.clubs.gate.lock().await;
    let online = online(&shared);
    let now = crate::travel::unix_now();
    for club in clubs {
        let is_online = |account: AccountId| online.contains_key(&account);
        let Some(plan) = shared.clubs.read().plan_awol(club, is_online, now) else {
            continue;
        };
        if let Err(error) = write(&shared, Actor::server(), &plan).await {
            warn!(%club, %error, "an absent Master's club could not be handed over");
            continue;
        }
        (shared.clubs.book.write())
            .unwrap_or_else(PoisonError::into_inner)
            .apply(&plan);
        info!(%club, "an absent Master's club handed to a PresidentialCandidate");
        tell(&shared, &plan);
    }
}

/// `session` ended: if it had entered a world, its clubs' other online members are sent them
/// again, showing it offline.
pub(crate) fn logged_out(shared: &Shared, session: &Session) {
    if !lock(&shared.clubs.entered).remove(&session.id) {
        return;
    }
    let account = session.account.id;
    let held = shared.clubs.read().clubs_of(account);
    let mut online = online(shared);
    // A newer session of the account keeps it online.
    let offline = online
        .get(&account)
        .is_none_or(|other| other.id == session.id);
    if offline {
        online.remove(&account);
        // Its roster entry's last time online, in the same state as its online bit's clearing
        // (OBSERVED, research3 §2); stored beside, not audited.
        let now = crate::tower::now_ms();
        let book = &shared.clubs.book;
        let changed =
            (book.write().unwrap_or_else(PoisonError::into_inner)).seen(account, None, Some(now));
        if changed {
            let store = shared.store.clone();
            shared.tracker.spawn(async move {
                let stored = store
                    .call(move |store| store.clubs().seen(account, None, Some(now)))
                    .await;
                if !matches!(stored, Ok(Ok(()))) {
                    warn!(%account, "a member's last time online could not be stored");
                }
            });
        }
    }
    for club in held {
        send_state(shared, &online, club, Some(account));
    }
}

/// An admin's `club.restore`: the disbanded `club` live again with `master` its Master
/// ([`libretrv_store::Clubs::restore`]), refused when `master` holds `clubs_most` clubs already;
/// its Master and its badge told as for a new club.
///
/// # Errors
///
/// The refusal, or the store's error, as an admin error.
pub(crate) async fn restore_by_admin(
    shared: &Arc<Shared>,
    actor: Actor,
    club: ClubId,
    master: AccountId,
) -> Result<ClubId, libretrv_admin::AdminError> {
    use libretrv_admin::AdminError;
    let clubs = &shared.clubs;
    let _gate = clubs.gate.lock().await;
    let most = clubs.read().data().clubs_most;
    if clubs.read().clubs_of(master).len() >= most {
        let full = format!("account {master} holds {most} clubs already");
        return Err(AdminError::invalid_state(full));
    }
    let now = crate::travel::unix_now();
    let restored = shared
        .store
        .call(move |store| store.clubs().restore(actor, club, master, now));
    let record = match restored.await {
        Ok(Ok(record)) => record,
        Ok(Err(StoreError::ClubNameTaken)) => {
            return Err(AdminError::invalid_state("a live club holds its name now"));
        }
        Ok(Err(StoreError::ClubNotFound(_))) => {
            return Err(AdminError::not_found(format!("no club {club}")));
        }
        Ok(Err(StoreError::InvalidInput(message))) => {
            return Err(AdminError::invalid_state(message));
        }
        Ok(Err(StoreError::AccountNotFound(id))) => {
            return Err(AdminError::not_found(format!(
                "account #{id} does not exist"
            )));
        }
        Ok(Err(error)) => return Err(AdminError::internal(error.to_string())),
        Err(gone) => return Err(AdminError::internal(gone.to_string())),
    };
    (clubs.book.write())
        .unwrap_or_else(PoisonError::into_inner)
        .insert(record);
    info!(%club, %actor, "club restored by an admin");
    let mut plan = Plan::default();
    plan.touched.insert(club);
    plan.badges.insert(master);
    tell(shared, &plan);
    Ok(club)
}

/// `account` left `club` or was removed from it, or the club went, or blocked it: standing in the
/// club's world, it goes to the hub unless the world still admits it, as a visitor of a club's
/// world (ours: the entry's rule, [`Book::admits`]).
fn removed_from_world(shared: &Arc<Shared>, account: AccountId, club: ClubId) {
    let Some(session) = shared.registry.in_world(account) else {
        return;
    };
    let world = session.assignment().world;
    let in_club_world = (shared.worlds.all().into_iter())
        .any(|instance| instance.world.id == world && instance.club == Some(club));
    if !in_club_world || shared.clubs.read().admits(club, account, 0).is_ok() {
        return;
    }
    info!(account = %account, %club, "out of the club, out of its world: to the hub");
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        let to = crate::travel::Destination::Hub;
        let _ = crate::travel::change_world(&shared, &session, to).await;
    });
}

/// `account` was blocked from `club`: standing in the club's world, it is told so and goes to the
/// hub (FACT the install's `$PlayerCommand_Club_Blocklist_KickedFromClubworld`).
fn blocked_out(shared: &Arc<Shared>, account: AccountId, club: ClubId) {
    let Some(session) = shared.registry.in_world(account) else {
        return;
    };
    let world = session.assignment().world;
    let in_club_world = (shared.worlds.all().into_iter())
        .any(|instance| instance.world.id == world && instance.club == Some(club));
    if in_club_world {
        session.post_line(wire::club_answer(session.id, lines::BLOCKED_OUT, &[]));
        removed_from_world(shared, account, club);
    }
}

/// `/renameworld <name>` of `session`'s player: the club world it stands in named `name`
/// ([`Command::RenameWorld`]), stored, logged (type 3) and shown to whoever enters next. The
/// name as stored, or the key of the refusal's text, which `RENAME_WORLD_RESULT` carries (FACT
/// `FUN_140441550`: the success line with the name, else the text it is sent).
pub(crate) async fn rename_world(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    name: &str,
) -> Result<String, &'static str> {
    let clubs = &shared.clubs;
    let _gate = clubs.gate.lock().await;
    let account = session.account.id;
    let club = standing_in(shared, session);
    let asked = Command::RenameWorld {
        club,
        name: name.to_owned(),
    };
    let plan = clubs.read().plan(account, asked, crate::travel::unix_now());
    let plan = plan.map_err(|refusal| {
        shared.telemetry.refused(&refusal);
        info!(%account, %refusal, "a world rename refused");
        match refusal {
            ClubRefusal::NoPermission | ClubRefusal::NotMember => {
                "$SlashCommand_RenameWorld_InsufficientPrivilege"
            }
            ClubRefusal::BadName => "$SlashCommand_RenameWorld_UnacceptableName",
            _ => "$SlashCommand_RenameWorld_OtherError",
        }
    })?;
    if let Err(error) = write(shared, Actor::server(), &plan).await {
        warn!(%error, "a world rename could not be stored");
        return Err("$SlashCommand_RenameWorld_OtherError");
    }
    clubs
        .book
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .apply(&plan);
    tell(shared, &plan);
    let book = clubs.read();
    let shown = club
        .and_then(|club| book.club(club))
        .map(|club| club.world_name().to_owned());
    Ok(shown.unwrap_or_default())
}

/// How a club's world is shown ([`crate::world::adventure_entry`]).
pub(crate) struct WorldShown {
    pub(crate) club: ClubId,
    /// Its world type, the scenario's mode.
    pub(crate) mode: i32,
    /// World definition f7: the club's name (OBSERVED), or its world's own (`/renameworld`).
    pub(crate) name: String,
    pub(crate) template: ClubTemplate,
}

/// How the club's world `world` is shown, when it is one of a live club, its template with its
/// zones `terraformed` (`libretrv_world::terraform`).
pub(crate) fn world_shown(
    shared: &Shared,
    world: &libretrv_store::World,
    terraformed: &[ClubZone],
) -> Option<WorldShown> {
    club_shown(&shared.clubs.read(), world, terraformed)
}

/// [`world_shown`] by `book`.
pub(crate) fn club_shown(
    book: &Book,
    world: &libretrv_store::World,
    terraformed: &[ClubZone],
) -> Option<WorldShown> {
    if !world.kind.is_club() {
        return None;
    }
    let club = book.club(book.club_of_world(world.id)?)?;
    let version = world.recipe.unwrap_or_default();
    let vault = world.kind == libretrv_store::WorldKind::VaultClub;
    let template = ClubTemplate::of(book.data(), version, vault)
        .inspect_err(
            |error| warn!(world = %world.id, %error, "a club's world without its template"),
        )
        .ok()?
        .with_terraformed(terraformed.iter().copied());
    let mode = protocol::world_kind_number(world.kind).and_then(|n| i32::try_from(n).ok())?;
    Some(WorldShown {
        club: club.id,
        mode,
        name: club.world_name().to_owned(),
        template,
    })
}

/// Whether `session`'s player may enter `club`'s world ([`Book::admits`]): anyone the club did
/// not block, a visitor under rank 0 when it holds no place in the club, a vault club's members
/// alone, while the world holds fewer than `world.capacity` players in it or on their way
/// (`members_over` more for a member); and any admin (`admin.chat_accounts`). A refusal is
/// counted; `Err` holds its `NM_WORLD_INFO` code ([`entry_code`]).
pub(crate) fn admits(shared: &Shared, session: &Session, club: ClubId) -> Result<(), i32> {
    let account = session.account.id;
    let world = shared.clubs.read().club(club).map(|found| found.world);
    let present = world.map_or(0, |world| shared.registry.assigned_count(world));
    let admitted = shared.clubs.read().admits(club, account, present);
    match admitted {
        Ok(rank) => {
            if !rank.is_member() {
                info!(%account, %club, rank = rank.get(), "a visitor enters a club's world");
            }
            Ok(())
        }
        Err(_) if shared.chat_accounts.contains(account) => {
            info!(%account, %club, "an admin visits a club's world");
            Ok(())
        }
        Err(refusal) => {
            info!(%account, %club, %refusal, "a club's world refused");
            shared.telemetry.refused(&refusal);
            Err(entry_code(refusal))
        }
    }
}

/// The `NM_WORLD_INFO` code a club world's entry is refused with: 8 `$WorldAccessDenied_Blocked`
/// for a blocked player, 1 `$WorldFullError` for a full world (FACT the client's table,
/// `FUN_1404406a0`), else 5 `$WorldNotFound`, as before visitors came in.
pub(crate) fn entry_code(refusal: ClubRefusal) -> i32 {
    match refusal {
        ClubRefusal::Blocked => protocol::WORLD_BLOCKED,
        ClubRefusal::WorldFull => protocol::WORLD_FULL,
        _ => protocol::WORLD_NOT_FOUND,
    }
}

/// The live club `club` names: by id, else by name without regard to case (admin `club.*`).
pub(crate) fn find(shared: &Shared, club: &str) -> Option<ClubId> {
    let book = shared.clubs.read();
    let by_id = club
        .parse()
        .ok()
        .map(ClubId)
        .filter(|&id| book.club(id).is_some());
    by_id.or_else(|| {
        let named =
            |found: &&libretrv_world::clubs::Club| found.name.eq_ignore_ascii_case(club.trim());
        book.clubs().find(named).map(|found| found.id)
    })
}

/// An admin's disband of `club` (`club.disband`), audited as `actor`: its members and invites
/// told as for a Master's, its rows and its world kept in the store.
///
/// # Errors
///
/// The refusal or the store's error, as text.
pub(crate) async fn disband_by_admin(
    shared: &Arc<Shared>,
    actor: Actor,
    club: ClubId,
) -> Result<(), String> {
    let clubs = &shared.clubs;
    let _gate = clubs.gate.lock().await;
    let plan = clubs.read().plan_disband(club, crate::travel::unix_now());
    let plan = plan.map_err(|refusal| refusal.to_string())?;
    write(shared, actor, &plan).await?;
    clubs
        .book
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .apply(&plan);
    info!(%club, %actor, "club disbanded by an admin");
    tell(shared, &plan);
    Ok(())
}

/// The blueprints the fixture event `event` in `club`'s world may stamp or take away, read off the
/// async runtime with the prefabs each names that the install lacks (`!stamp`'s reading); none
/// without blueprints, outside a club's world, or for one that does not read (the host then
/// refuses the event).
pub(crate) async fn fixture_blueprints(
    shared: &Shared,
    club: Option<ClubId>,
    event: &FixtureEvent,
) -> FixtureBlueprints {
    let wanted = club.map_or_else(Vec::new, |club| {
        let book = shared.clubs.read();
        let found = book.club(club);
        found.map_or_else(Vec::new, |found| {
            crate::world::host::wanted_fixture_blueprints(found, event)
        })
    });
    let Some(blueprints) = shared.blueprints.clone().filter(|_| !wanted.is_empty()) else {
        return FixtureBlueprints::default();
    };
    let read = tokio::task::spawn_blocking(move || {
        let mut read = FixtureBlueprints::default();
        let Ok(_held) = blueprints.hold() else {
            return read;
        };
        for name in wanted {
            let blueprint = match blueprints.load(&name) {
                Ok(blueprint) => blueprint,
                Err(error) => {
                    warn!(?error, name, "a fixture's blueprint does not read");
                    continue;
                }
            };
            let missing = (blueprint.entities.iter())
                .filter_map(|entity| entity.prefab_path())
                .filter(|path| !blueprints.has_prefab(path))
                .map(str::to_owned)
                .collect();
            read.insert(name, blueprint, missing);
        }
        read
    });
    read.await.unwrap_or_default()
}

/// Tells the members of each club whose fixtures a world host changed (the hosts'
/// `club_news`): its state to each online member, and to each member's world host its fixture
/// buffs, until trvd shuts down.
pub(crate) fn serve_fixture_news(
    shared: &Arc<Shared>,
    mut news: tokio::sync::mpsc::UnboundedReceiver<ClubId>,
) {
    let served = Arc::clone(shared);
    shared.tracker.spawn(async move {
        loop {
            let club = tokio::select! {
                () = served.shutdown.cancelled() => break,
                club = news.recv() => club,
            };
            let Some(club) = club else {
                break;
            };
            fixtures_told(&served, club);
        }
    });
}

/// `club`'s fixtures changed: its online members get its state, and their hosts their buffs.
fn fixtures_told(shared: &Arc<Shared>, club: ClubId) {
    let plan = Plan {
        touched: [club].into(),
        ..Plan::default()
    };
    tell(shared, &plan);
    let online = online(shared);
    let members: Vec<AccountId> = {
        let book = shared.clubs.read();
        let found = book.club(club);
        found.map_or_else(Vec::new, |found| found.members.keys().copied().collect())
    };
    for account in members
        .into_iter()
        .filter(|account| online.contains_key(account))
    {
        let posted = shared
            .host_of(account)
            .post_world(|_, host| host.give_club_buffs());
        if !posted {
            debug!("a member's fixture buffs found no world thread");
        }
    }
}

/// Pays the rent of each club with auto-pay on whose placed fixtures' period ended by `now` (Unix
/// ms; `libretrv_world::club_fixtures::auto_pay`), through the gate: the store, the book, then
/// its world's players, its members and their buffs.
pub(crate) async fn auto_pay(shared: &Arc<Shared>, now: i64) {
    let due: Vec<ClubId> = {
        let book = shared.clubs.read();
        (book.clubs())
            .filter(|club| !libretrv_world::club_fixtures::auto_pay(&book, club, now).is_empty())
            .map(|club| club.id)
            .collect()
    };
    if due.is_empty() {
        return;
    }
    let clubs = &shared.clubs;
    let _gate = clubs.gate.lock().await;
    for club in due {
        let changes = {
            let book = clubs.read();
            let found = book.club(club);
            found.map_or_else(Vec::new, |found| {
                libretrv_world::club_fixtures::auto_pay(&book, found, now)
            })
        };
        let plan = Plan {
            at: now.div_euclid(1000),
            changes,
            touched: [club].into(),
            ..Plan::default()
        };
        if plan.changes.is_empty() {
            continue;
        }
        if let Err(error) = write(shared, Actor::server(), &plan).await {
            warn!(%error, %club, "a club's fixture auto-pay could not be stored");
            continue;
        }
        clubs
            .book
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .apply(&plan);
        info!(%club, "a club's fixtures auto-paid");
        let world = clubs.read().club(club).map(|found| found.world);
        if let Some(instance) = world.and_then(|world| shared.worlds.get(world)) {
            let posted =
                (instance.host).post_world(move |_, host| host.club_fixtures_changed(club));
            if !posted {
                debug!("a club's world found no world thread for its auto-pay");
            }
        }
        fixtures_told(shared, club);
    }
}
