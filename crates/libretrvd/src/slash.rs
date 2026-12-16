//! The server's slash commands. The client runs most `/` lines itself; a line whose command it has
//! none of its own for goes to the world server as `SLASH_COMMAND {0: the name, lowercased, 1: the
//! rest of the line, trimmed}`, on the world connection (FACT, its wildcard command
//! `FUN_14043f280`). The chat's autocomplete asks once for the server's names with
//! `SLASH_COMMAND_LIST_REQUEST {0: 0}` and adds those of `SLASH_COMMAND_LIST {0: names}` to its own
//! (FACT, `FUN_1403077f0`, `FUN_1403076f0`). Both arrive on the world connection
//! (crate::world::game); no capture holds either.
//!
//! [`COMMANDS`] is the table: a row's names (the first is listed, the others are aliases) and its
//! handler. A module joins by adding one row whose handler takes the [`Ask`] and returns a boxed
//! future of the [`Answer`]; the list and `/apropos` take it up. Unknown names get [`UNKNOWN`].
//!
//! | Command | What trvd does | Source |
//! |---|---|---|
//! | `/say <text>`, `/s` | relays the text on the say channel of the player's world, as a chat line there ([`crate::chat::spread`]) | WIKI: to players within 40 blocks |
//! | `/reply <text>`, `/r` | whispers the text to the last player who whispered to this one ([`crate::chat::reply`]) | WIKI |
//! | `/joinworld <id or club>`, `/gotoworld` | a world change to the world of that id as `/getworldid` gives it, where a player may go: the hub, a tier's world (its rank gate), the tower lobby, the Sky Realm, the geode hub, a club's world the club admits (`crate::clubs::admits`: a visitor too, unless blocked, `$WorldAccessDenied_Blocked`, or the world is full, `$WorldFullError`); else to the world of the club of that name, then of that world text ID (`SetWorldTextId`), its case ignored; `$WorldNotFound` for any other, `$WorldAccessDenied` for a run, a coin game, a tutorial, a cornerstone world or a delve ([`crate::travel`]) | WIKI (patches 08/26/14 and 05/05/15: `/joinworld [clubname]`); the refusals FACT |
//! | `/clubworld <club>` | as `/joinworld` of a club's name; with none, `$PlayerCommand_Clubworld_HowTo` | the install's key, unused by the exe; ours that it is `/joinworld`'s |
//! | `/respawn` | a dead player respawns; a living one goes to its world's spawn; in a run or a coin game `$Respawn_NotAllowed` | WIKI "forces your character to respawn"; the key is the install's, unused by the exe |
//! | `/kick <name>` | in a Shadow Tower run, by the player who opened it: the player of that name there leaves the run for the lobby and is no longer one of its members (it enters again only while the run has room); `$SlashCommand_Kick_KickedPlayer` to the opener, `_KickedFromWorld` to the player; in a club's world, by a member whose rank holds Kick, of a player of a lower rank: the player goes to the hub (ours, `/club kick`'s rule), the same lines, else `_Error_NotOfficer` for a rank without Kick or a visitor, `_Error_InsufficientRank` for a member not below; elsewhere `_Error_Generic`, and `_Error_PlayerNotFound`, `_Error_Self`, `_Error_GM` | WIKI; the keys are the install's, unused by the exe |
//! | `/region` | answers the line `libretrv` | WIKI shows live-us or live-eu; the answer is ours |
//! | `apropos_server <part>` | one line `- <name>` per listed name holding `part` | FACT, `/apropos` sends it after its own matches, which it prints so |
//! | `wadd <prefab> [count]` | for an account of `admin.chat_accounts`, `!give`'s grant; refused for any other | FACT, `/sadd`, `/waddpath` and `/geodeloot` send it |
//! | `/buycoins` | refused: real money | the install's `$BuyCoinsUsage` |
//! | `clear<tab>inventorynoconfirm` (tab `adventure`, `build`, `currency`, `geode`, `discovery` or `all`) | for an account of `admin.chat_accounts`, every stack of that inventory tab (all five with `all`) taken for good, audited `inventory.clear`; refused for any other | FACT: the client's `/clear<tab>inventory` (privilege over 999, `trvctl account privilege <account> developer`) asks `$ClearInventoryConfirm`, then runs the line `clear{0}inventorynoconfirm` (`FUN_140468000`); INFERRED that it comes as `SLASH_COMMAND`, no command of that name being registered |
//! | `/redeem <code>` | a live redeem code (`trvctl redeem create`) the account has not redeemed puts its claim in the player's Claims window ([`crate::world::host::WorldHost::redeem_code`]); one try in data/rewards.yaml's `codes.redeem_every_ms`; the answers are ours | ours: the 475 client has no redeem path (FACT, no redeem string in the exe); WIKI the official codes were redeemed on the publisher's site and landed as claims |
//! | `delve <depth> [public]` | for an account of `admin.chat_accounts`, a delve of that depth, private or public, made now with no stepper and the player taken in ([`crate::delves`]); refused for any other, counted as `delves::Refusal::Admin` | ours (plan D0a): the official server had no such command |
//! | `/chaosfactor` | `$ChaosFactorFormat` with the player's Chaos Factor, the rewards earned today and those left (`crate::world::host`'s `chaos_factor`) | FACT, `$Stat_ChaosFactor_Description` names it; the exe has no command of that name |
//! | `/delve rating <private\|public> <path> <boss> [class]` | for an account of `admin.chat_accounts`, sets its own delve rating pair, the private one or the public one of the class (wire number; the active class without one), in its delve record (`libretrv_world::delves::store`), and answers the pair's score and depth; refused for any other | ours (the delve plan's seed of the owner's captured ratings) |
//! | `/cave <a\|b\|c>` | for an account of `admin.chat_accounts`, a world change into cave a, b or c as its portal makes it (the newest open world of the cave with room, else one made now; `crate::world::host::geode::travel`); refused for any other | ours (plan G1) |
//!
//! Answers go on the world connection as system lines ([`protocol::world_line`]), which the
//! client shows in its language when they are keys (INFERRED, as the quest notice; no capture
//! holds an answer); chat lines and whispers go on the AS as every chat line does. A line's text
//! is never logged.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage, Secret};
use libretrv_store::WorldKind;
use libretrv_world::DelveKind;
use libretrv_world::delves::rating::{Pair, RatingData};
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::inventory::ContainerKind;
use libretrv_world::worlds::ZoneLevel;
use tracing::{debug, info};

use crate::protocol;
use crate::server::Shared;
use crate::sessions::Session;
use crate::travel::{self, Destination};
use crate::world::Instance;

/// One command typed on the world connection of `session`'s player, in `world`.
pub(crate) struct Ask<'a> {
    pub(crate) shared: &'a Arc<Shared>,
    pub(crate) session: &'a Arc<Session>,
    pub(crate) world: &'a Arc<Instance>,
    /// The rest of the line after the command's name, trimmed.
    pub(crate) args: &'a str,
}

/// What goes back on the world connection.
pub(crate) type Answer = Vec<RawMessage>;

/// A row's handler.
pub(crate) type Handler =
    for<'a> fn(&'a Ask<'a>) -> Pin<Box<dyn Future<Output = Answer> + Send + 'a>>;

/// A row of [`COMMANDS`].
pub(crate) struct Row {
    /// Its names, lowercase: the first is the one the list gives, the others its aliases.
    pub(crate) names: &'static [&'static str],
    /// Whether the list gives it: the names the exe composes itself are left out.
    pub(crate) listed: bool,
    pub(crate) run: Handler,
}

/// The server's commands (module docs).
pub(crate) const COMMANDS: &[Row] = &[
    Row {
        names: &["say", "s"],
        listed: true,
        run: |ask| Box::pin(say(ask)),
    },
    Row {
        names: &["reply", "r"],
        listed: true,
        run: |ask| Box::pin(reply(ask)),
    },
    Row {
        names: &["joinworld", "gotoworld"],
        listed: true,
        run: |ask| Box::pin(join_world(ask)),
    },
    Row {
        names: &["clubworld"],
        listed: true,
        run: |ask| Box::pin(club_world(ask)),
    },
    Row {
        names: &["respawn"],
        listed: true,
        run: |ask| Box::pin(respawn(ask)),
    },
    Row {
        names: &["kick"],
        listed: true,
        run: |ask| Box::pin(kick(ask)),
    },
    Row {
        names: &["region"],
        listed: true,
        run: |_| Box::pin(async { line(REGION) }),
    },
    Row {
        names: &["apropos_server"],
        listed: false,
        run: |ask| Box::pin(std::future::ready(apropos(ask.args))),
    },
    Row {
        names: &["wadd"],
        listed: false,
        run: |ask| Box::pin(wadd(ask)),
    },
    Row {
        names: &["buycoins"],
        listed: false,
        run: |ask| Box::pin(buy_coins(ask)),
    },
    Row {
        names: &["redeem"],
        listed: true,
        run: |ask| Box::pin(redeem(ask)),
    },
    Row {
        names: &["delve"],
        listed: false,
        run: |ask| Box::pin(delve(ask)),
    },
    Row {
        names: &["cave"],
        listed: false,
        run: |ask| Box::pin(cave(ask)),
    },
    Row {
        names: &["chaosfactor"],
        listed: true,
        run: |ask| Box::pin(chaos_factor(ask)),
    },
    Row {
        names: &["clearadventureinventorynoconfirm"],
        listed: false,
        run: |ask| Box::pin(clear_inventory(ask, &[ContainerKind::Adventure])),
    },
    Row {
        names: &["clearbuildinventorynoconfirm"],
        listed: false,
        run: |ask| Box::pin(clear_inventory(ask, &[ContainerKind::Build])),
    },
    Row {
        names: &["clearcurrencyinventorynoconfirm"],
        listed: false,
        run: |ask| Box::pin(clear_inventory(ask, &[ContainerKind::Currency])),
    },
    Row {
        names: &["cleargeodeinventorynoconfirm"],
        listed: false,
        run: |ask| Box::pin(clear_inventory(ask, &[ContainerKind::Geode])),
    },
    Row {
        names: &["cleardiscoveryinventorynoconfirm"],
        listed: false,
        run: |ask| Box::pin(clear_inventory(ask, &[ContainerKind::Discovery])),
    },
    Row {
        names: &["clearallinventorynoconfirm"],
        listed: false,
        run: |ask| Box::pin(clear_inventory(ask, &CLEAR_ALL)),
    },
];

/// The tabs `clearallinventorynoconfirm` empties: the inventory window's five (`$Mode_*`).
const CLEAR_ALL: [ContainerKind; 5] = [
    ContainerKind::Adventure,
    ContainerKind::Build,
    ContainerKind::Currency,
    ContainerKind::Geode,
    ContainerKind::Discovery,
];

/// The answer to a name no row holds (ours).
pub(crate) const UNKNOWN: &str = "Unknown command.";

/// `/region`'s answer (ours).
pub(crate) const REGION: &str = "libretrv";

/// `/buycoins`'s answer (ours): trvd takes no real money.
pub(crate) const NO_COINS: &str = "Coins cannot be bought on this server.";

/// `wadd`'s answer to an account outside `admin.chat_accounts` (ours).
pub(crate) const ADMINS_ONLY: &str = "Only an admin may do that.";

/// The key `/respawn` is refused with, "Respawning is not allowed in this location." (the
/// install's language file; the exe never names it).
pub(crate) const RESPAWN_NOT_ALLOWED: &str = "$Respawn_NotAllowed";

/// `/kick`'s keys (the install's language file; the exe never names them).
const KICKED_PLAYER: &str = "$SlashCommand_Kick_KickedPlayer";
const KICKED_FROM_WORLD: &str = "$SlashCommand_Kick_KickedFromWorld";
const KICK_GENERIC: &str = "$SlashCommand_Kick_Error_Generic";
/// "You must be an appropriate rank to kick players from the club world."
const KICK_NOT_OFFICER: &str = "$SlashCommand_Kick_Error_NotOfficer";
/// "You must outrank club members to kick them from the club world."
const KICK_RANK: &str = "$SlashCommand_Kick_Error_InsufficientRank";
const KICK_NOT_FOUND: &str = "$SlashCommand_Kick_Error_PlayerNotFound";
const KICK_SELF: &str = "$SlashCommand_Kick_Error_Self";
const KICK_GM: &str = "$SlashCommand_Kick_Error_GM";

/// `/clubworld`'s answer with no club named, "Format: /clubworld [clubname]" (the install's
/// language file; the exe never names it).
const CLUB_WORLD_HOW_TO: &str = "$PlayerCommand_Clubworld_HowTo";

/// Why a command was refused, for the telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlashRefusal {
    /// No row holds its name.
    Unknown,
    /// An admin's command of another account.
    NotAdmin,
    /// A real-money command.
    RealMoney,
    /// A respawn where none is allowed, a kick by another than a run's opener or a club rank that
    /// may kick.
    NotAllowedHere,
    /// A kick of nobody there, of the kicker itself or of an admin.
    BadTarget,
}

/// `SLASH_COMMAND_LIST {0: the listed names}`, the answer to `SLASH_COMMAND_LIST_REQUEST`. The
/// official list was never captured: these are trvd's (ours), each name the wiki's.
#[must_use]
pub(crate) fn list() -> RawMessage {
    let names = COMMANDS
        .iter()
        .filter(|row| row.listed)
        .map(|row| row.names[0]);
    wire::SlashCommandList {
        commands: Some(names.map(|name| Secret::new(name.to_owned())).collect()),
        ..wire::SlashCommandList::default()
    }
    .to_raw()
}

/// Runs `command`, typed by `session`'s player in `world` (module docs), and returns its answer.
pub(crate) async fn run(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    world: &Arc<Instance>,
    command: &wire::SlashCommand,
) -> Answer {
    let name = command.command.as_ref().map_or("", |name| name.expose());
    let name = name.to_ascii_lowercase();
    let args = command
        .arguments
        .as_ref()
        .map_or("", |args| args.expose().trim());
    let row = COMMANDS
        .iter()
        .find(|row| row.names.contains(&name.as_str()));
    let Some(row) = row else {
        debug!(session = session.id, "an unknown server command");
        shared.telemetry.refused(&SlashRefusal::Unknown);
        return line(UNKNOWN);
    };
    info!(
        session = session.id,
        command = row.names[0],
        "server command"
    );
    let ask = Ask {
        shared,
        session,
        world,
        args,
    };
    (row.run)(&ask).await
}

fn line(text: &str) -> Answer {
    vec![protocol::world_line(text)]
}

fn refused(shared: &Shared, refusal: SlashRefusal, text: &str) -> Answer {
    debug!(?refusal, "a server command refused");
    shared.telemetry.refused(&refusal);
    line(text)
}

/// A chat line's refusal, held to the pace and length any chat line is (`crate::chat::refusal`):
/// its `CHAT_ERROR` goes on the AS.
fn chat_refused(ask: &Ask<'_>, text: &str) -> bool {
    let Some(code) = crate::chat::refusal(ask.shared, ask.session, text) else {
        return false;
    };
    ask.session
        .post_line(protocol::chat_error(ask.session.id, code));
    true
}

async fn say(ask: &Ask<'_>) -> Answer {
    if chat_refused(ask, ask.args) {
        return Vec::new();
    }
    let world = protocol::wire_world_id(ask.session.assignment().world.0);
    let channel = protocol::world_channel_name(protocol::SAY_CHANNEL, world);
    if let Some(echo) = crate::chat::spread(ask.shared, ask.session, ask.args, &channel).await {
        ask.session.post_line(echo);
    }
    Vec::new()
}

async fn reply(ask: &Ask<'_>) -> Answer {
    if !ask.args.is_empty() && !chat_refused(ask, ask.args) {
        ask.session
            .post_line(crate::chat::reply(ask.shared, ask.session, ask.args));
    }
    Vec::new()
}

async fn join_world(ask: &Ask<'_>) -> Answer {
    let id = ask.args.parse::<i64>().ok();
    if id == Some(ask.world.wire_world_id()) {
        return Vec::new();
    }
    let by_id = id.map_or(Err(protocol::WORLD_NOT_FOUND), |id| {
        destination(ask.shared, id)
    });
    // A club's name, digits too (the wiki's `/joinworld 1984`), when no world has that id.
    let to = match by_id {
        Err(protocol::WORLD_NOT_FOUND) => by_club_name(ask),
        found => found,
    };
    go(ask, to).await
}

async fn club_world(ask: &Ask<'_>) -> Answer {
    if ask.args.is_empty() {
        return vec![protocol::keyed_world_line(CLUB_WORLD_HOW_TO, &[])];
    }
    go(ask, by_club_name(ask)).await
}

/// The world change to `to`, or its refusal; nothing when the player stands in that club's world.
async fn go(ask: &Ask<'_>, to: Result<Destination, i32>) -> Answer {
    match to {
        Ok(Destination::Club(club)) if ask.world.club == Some(club) => {}
        Ok(to) => {
            let _ = travel::change_world(ask.shared, ask.session, to).await;
        }
        Err(code) => travel::refuse(ask.session, code),
    }
    Vec::new()
}

/// The world of the live club `ask`'s arguments name, or `WORLD_NOT_FOUND`.
fn by_club_name(ask: &Ask<'_>) -> Result<Destination, i32> {
    club_named(&ask.shared.clubs.read(), ask.args)
        .map(Destination::Club)
        .ok_or(protocol::WORLD_NOT_FOUND)
}

/// The live club named `name`, else the one whose world's text ID it is (`SetWorldTextId`), its
/// case ignored (club names and text IDs are ASCII).
pub(crate) fn club_named(
    book: &libretrv_world::clubs::Book,
    name: &str,
) -> Option<libretrv_world::clubs::ClubId> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let named = |club: &&libretrv_world::clubs::Club| club.name.eq_ignore_ascii_case(name);
    let text_id = |club: &&libretrv_world::clubs::Club| {
        (club.world_text_id.as_deref()).is_some_and(|id| id.eq_ignore_ascii_case(name))
    };
    let found = book.clubs().find(named);
    found
        .or_else(|| book.clubs().find(text_id))
        .map(|club| club.id)
}

/// Where `/joinworld` of the world with wire id `id` goes (module docs), or the refusal's code.
fn destination(shared: &Shared, id: i64) -> Result<Destination, i32> {
    if let Some(club) = travel::club_of_wire_world(shared, id) {
        return Ok(Destination::Club(club));
    }
    let instance = (shared.worlds.all().into_iter())
        .find(|instance| instance.wire_world_id() == id)
        .ok_or(protocol::WORLD_NOT_FOUND)?;
    let world = &instance.world;
    match world.kind {
        WorldKind::Hub => Ok(Destination::Hub),
        WorldKind::Adventure => match libretrv_world::worlds::TierWorld::of_row(world) {
            Some(libretrv_world::worlds::TierWorld {
                realm: libretrv_world::worlds::Realm::Adventure2(key),
                tier,
                ..
            }) => Ok(Destination::Adventure2(key, tier)),
            _ => (world.tier.and_then(ZoneLevel::new))
                .map(Destination::Tier)
                .ok_or(protocol::WORLD_ACCESS_DENIED),
        },
        WorldKind::TowerLobby => Ok(Destination::Lobby),
        WorldKind::SkyRealm => Ok(Destination::SkyRealm),
        WorldKind::GeodeHub => Ok(Destination::GeodeHub),
        WorldKind::Club | WorldKind::VaultClub => Err(protocol::WORLD_NOT_FOUND),
        WorldKind::Run
        | WorldKind::Minigame
        | WorldKind::Tutorial
        | WorldKind::Cornerstone
        | WorldKind::Delve
        | WorldKind::GeodeCave => Err(protocol::WORLD_ACCESS_DENIED),
    }
}

async fn respawn(ask: &Ask<'_>) -> Answer {
    if matches!(ask.world.world.kind, WorldKind::Run | WorldKind::Minigame) {
        return refused(
            ask.shared,
            SlashRefusal::NotAllowedHere,
            RESPAWN_NOT_ALLOWED,
        );
    }
    let account = ask.session.account.id;
    let host = ask.shared.host_of(account);
    let _ = host
        .call_world(move |_, host| host.respawn_command(account))
        .await;
    Vec::new()
}

async fn chaos_factor(ask: &Ask<'_>) -> Answer {
    let account = ask.session.account.id;
    let host = ask.shared.host_of(account);
    let answer = host.call_world(move |_, host| host.chaos_factor_line(account));
    answer.await.ok().flatten().into_iter().collect()
}

async fn kick(ask: &Ask<'_>) -> Answer {
    let shared = ask.shared;
    let refuse = |refusal, key: &str, args: &[String]| {
        debug!(?refusal, "a kick refused");
        shared.telemetry.refused(&refusal);
        vec![protocol::keyed_world_line(key, args)]
    };
    let run = &ask.world.world;
    let club = ask.world.club.filter(|_| run.kind == WorldKind::Club);
    if run.kind != WorldKind::Run && club.is_none() {
        return refuse(SlashRefusal::NotAllowedHere, KICK_GENERIC, &[]);
    }
    let name = ask.args.to_owned();
    let named = |other: &Arc<Session>| {
        crate::chat::shown_name(other).eq_ignore_ascii_case(&name)
            && other.assignment().world == run.id
    };
    let Some(target) = shared.registry.in_world_sessions().into_iter().find(named) else {
        return refuse(SlashRefusal::BadTarget, KICK_NOT_FOUND, &[name]);
    };
    if target.id == ask.session.id {
        return refuse(SlashRefusal::BadTarget, KICK_SELF, &[]);
    }
    if shared.chat_accounts.contains(target.account.id) {
        return refuse(SlashRefusal::BadTarget, KICK_GM, &[]);
    }
    if let Some(club) = club {
        let (kicker, kicked) = (ask.session.account.id, target.account.id);
        let allowed = club_kick_allowed(&shared.clubs.read(), club, kicker, kicked);
        let world_name = match allowed {
            Ok(world_name) => world_name,
            Err(key) => return refuse(SlashRefusal::NotAllowedHere, key, &[]),
        };
        info!(
            session = ask.session.id,
            kicked = target.id,
            "a player kicked from a club world"
        );
        target.post_line(protocol::keyed_system_line(
            target.id,
            KICKED_FROM_WORLD,
            &[world_name],
        ));
        let _ = travel::change_world(shared, &target, Destination::Hub).await;
        return vec![protocol::keyed_world_line(
            KICKED_PLAYER,
            &[crate::chat::shown_name(&target)],
        )];
    }
    let opener = crate::chat::shown_name(ask.session);
    let (world, account) = (run.id, target.account.id);
    let stations =
        |instance: &Instance| matches!(instance.world.kind, WorldKind::TowerLobby | WorldKind::Run);
    let mut dropped = None;
    for host in shared.worlds.hosts_of(stations) {
        let opener = opener.clone();
        let asked = host.call_world(move |_, host| host.drop_run_member(world, &opener, account));
        if let Ok(Some(by_opener)) = asked.await {
            dropped = Some(by_opener);
            break;
        }
    }
    if dropped != Some(true) {
        return refuse(SlashRefusal::NotAllowedHere, KICK_GENERIC, &[]);
    }
    info!(
        session = ask.session.id,
        kicked = target.id,
        "a player kicked from a run"
    );
    let tower = shared
        .world_content
        .get()
        .names
        .get("$ShadowTower")
        .cloned();
    let tower = tower.unwrap_or_else(|| "Shadow Tower".to_owned());
    target.post_line(protocol::keyed_system_line(
        target.id,
        KICKED_FROM_WORLD,
        &[tower],
    ));
    let _ = travel::change_world(shared, &target, Destination::Lobby).await;
    vec![protocol::keyed_world_line(
        KICKED_PLAYER,
        &[crate::chat::shown_name(&target)],
    )]
}

/// Whether `kicker` may kick `target` out of `club`'s world, the club's kick rule (ours, as
/// `/club kick`'s: the kicker's rank holds Kick and the target's, a member's, is lower; a
/// visitor's always is, WIKI): the world's shown name when it may, else the refusal's key,
/// [`KICK_NOT_OFFICER`] for a kicker without Kick, [`KICK_RANK`] for a target not below.
fn club_kick_allowed(
    book: &libretrv_world::clubs::Book,
    club: libretrv_world::clubs::ClubId,
    kicker: libretrv_store::AccountId,
    target: libretrv_store::AccountId,
) -> Result<String, &'static str> {
    let standing = book.standing(club, kicker);
    let standing = standing
        .filter(|standing| standing.has(libretrv_world::clubs::Permission::Kick))
        .ok_or(KICK_NOT_OFFICER)?;
    let kicked = book.standing(club, target).map(|standing| standing.rank);
    if kicked.is_some_and(|rank| rank >= standing.rank) {
        return Err(KICK_RANK);
    }
    let found = book.club(club).ok_or(KICK_GENERIC)?;
    Ok(found.world_name().to_owned())
}

/// `apropos_server`'s answer (a plain function: a future of it would hold [`COMMANDS`] in its
/// own type).
fn apropos(part: &str) -> Answer {
    let part = part.to_ascii_lowercase();
    let listed = COMMANDS.iter().filter(|row| row.listed);
    let names = listed
        .flat_map(|row| row.names.iter())
        .filter(|name| name.contains(&*part));
    names
        .map(|name| protocol::world_line(&format!("- {name}")))
        .collect()
}

async fn wadd(ask: &Ask<'_>) -> Answer {
    let account = ask.session.account.id;
    if !ask.shared.chat_accounts.contains(account) {
        return refused(ask.shared, SlashRefusal::NotAdmin, ADMINS_ONLY);
    }
    let answer = crate::chat::run_line(ask.shared, account, &format!("!give {}", ask.args)).await;
    line(&answer)
}

/// `delve`'s answer to a line it cannot read (ours).
pub(crate) const DELVE_USAGE: &str = "Usage: /delve <depth> [public]";

/// `delve`'s answer when the delve could not be made (ours).
pub(crate) const DELVE_NOT_MADE: &str = "The delve could not be made.";

/// An admin's `delve <depth> [public]` (module docs): the desk launches it and takes the player in.
/// `delve rating …` goes to [`delve_rating`].
async fn delve(ask: &Ask<'_>) -> Answer {
    use libretrv_world::DelveKind;
    use libretrv_world::delves::{DelveOrder, Refusal};

    let account = ask.session.account.id;
    if !ask.shared.chat_accounts.contains(account) {
        ask.shared.telemetry.refused(&Refusal::Admin);
        return line(ADMINS_ONLY);
    }
    let rating = ask.args.split_whitespace().next();
    if rating.is_some_and(|word| word.eq_ignore_ascii_case("rating")) {
        return delve_rating(ask).await;
    }
    let mut words = ask.args.split_whitespace();
    let depth = words.next().and_then(|depth| depth.parse::<u32>().ok());
    let mode = match words.next() {
        None => Some(DelveKind::Private),
        Some(word) if word.eq_ignore_ascii_case("public") => Some(DelveKind::Public),
        Some(_) => None,
    };
    let (Some(depth), Some(mode), None) = (depth.filter(|depth| *depth > 0), mode, words.next())
    else {
        return line(DELVE_USAGE);
    };
    let data = crate::world::host::delves::data();
    let mut order = DelveOrder::private(data, depth, vec![account]);
    order.mode = mode;
    order.hub = (ask.world.world.kind == WorldKind::Hub).then_some(ask.world.world.id);
    let (done, made) = tokio::sync::oneshot::channel();
    let launch = crate::delves::Launch {
        order,
        done: Some(done),
    };
    if !ask
        .shared
        .delves
        .ask(crate::delves::Ask::Launch(Box::new(launch)))
    {
        return line(DELVE_NOT_MADE);
    }
    match made.await {
        Ok(Ok(world)) => {
            info!(%account, %world, depth, ?mode, "an admin's delve");
            Vec::new()
        }
        _ => line(DELVE_NOT_MADE),
    }
}

/// `cave`'s answer to a line it cannot read (ours).
pub(crate) const CAVE_USAGE: &str = "Usage: /cave <a|b|c>";

/// An admin's `cave <a|b|c>` (module docs): the world change a cave portal makes, from anywhere.
async fn cave(ask: &Ask<'_>) -> Answer {
    let account = ask.session.account.id;
    if !ask.shared.chat_accounts.contains(account) {
        return refused(ask.shared, SlashRefusal::NotAdmin, ADMINS_ONLY);
    }
    let letter = match ask.args.trim().to_ascii_lowercase().as_str() {
        "a" => 'a',
        "b" => 'b',
        "c" => 'c',
        _ => return line(CAVE_USAGE),
    };
    let trip = crate::world::host::geode::travel::CaveTrip {
        letter,
        asked: std::time::Instant::now(),
    };
    match travel::change_world(ask.shared, ask.session, Destination::Cave(trip)).await {
        Ok(()) => {
            info!(%account, %letter, "an admin's cave");
            Vec::new()
        }
        Err(_) => Vec::new(),
    }
}

/// A GM's `clear<tab>inventorynoconfirm` (module docs): a chat admin's alone (ours, as `wadd`).
async fn clear_inventory(ask: &Ask<'_>, kinds: &'static [ContainerKind]) -> Answer {
    let account = ask.session.account.id;
    if !ask.shared.chat_accounts.contains(account) {
        return refused(ask.shared, SlashRefusal::NotAdmin, ADMINS_ONLY);
    }
    let host = ask.shared.host_of(account);
    let cleared = host
        .call_world(move |store, host| host.clear_containers(store, account, kinds))
        .await;
    match cleared {
        Ok(Ok(stacks)) => line(&format!("Cleared {stacks} stacks.")),
        Ok(Err(error)) => line(&format!("Not cleared: {error}.")),
        Err(_) => line("trvd is shutting down."),
    }
}

/// `/redeem`'s answer without a code (ours).
const REDEEM_HOW_TO: &str = "Format: /redeem CODE";

/// `/redeem <code>` (module docs): the code is never logged.
async fn redeem(ask: &Ask<'_>) -> Answer {
    if ask.args.is_empty() {
        return line(REDEEM_HOW_TO);
    }
    let account = ask.session.account.id;
    let code = crate::identity::codes::redeem_digest(ask.args);
    let at = std::time::Instant::now();
    let host = ask.shared.host_of(account);
    let redeemed = host
        .call_world(move |store, host| host.redeem_code(store, account, code, at))
        .await;
    match redeemed {
        Ok(Ok(())) => {
            info!(session = ask.session.id, "a code redeemed");
            line(crate::world::host::REDEEMED)
        }
        Ok(Err(refusal)) => {
            debug!(?refusal, "a redeem refused");
            ask.shared.telemetry.refused(&refusal);
            line(refusal.line())
        }
        Err(_) => line("trvd is shutting down."),
    }
}

async fn buy_coins(ask: &Ask<'_>) -> Answer {
    refused(ask.shared, SlashRefusal::RealMoney, NO_COINS)
}

/// `/delve`'s answer to a line it does not take (ours).
const DELVE_HOW_TO: &str = "Format: /delve rating <private|public> <path> <boss> [class]";

/// `/delve rating` (module docs): a chat admin's own delve rating pair, as the store keeps it.
async fn delve_rating(ask: &Ask<'_>) -> Answer {
    let account = ask.session.account.id;
    if !ask.shared.chat_accounts.contains(account) {
        return refused(ask.shared, SlashRefusal::NotAdmin, ADMINS_ONLY);
    }
    let Some((kind, pair, class)) = rating_seed(ask.args) else {
        return line(DELVE_HOW_TO);
    };
    let host = ask.shared.host_of(account);
    let seeded = host.call_world(move |store, host| {
        let active = || {
            let session = host.session_of_account(account)?;
            let world = host.registry().world_of(session)?;
            let view = host.registry().instance(world)?.player(session)?;
            host.classes().wire(view.class)
        };
        let class = match (kind, class) {
            (_, Some(class)) => class,
            (DelveKind::Public, None) => active().ok_or("no active class; name one")?,
            (_, None) => 0,
        };
        let mut record = DelveRecord::load(store, account).map_err(|_| "the store refused")?;
        record.set_pair(kind, class, pair);
        record
            .save(store, account)
            .map_err(|_| "the store refused")?;
        Ok::<_, &'static str>(class)
    });
    let class = match seeded.await {
        Ok(Ok(class)) => class,
        Ok(Err(why)) => return line(&format!("Not set: {why}.")),
        Err(_) => return line("trvd is shutting down."),
    };
    info!(account = %account, ?kind, class, "a delve rating seeded");
    let data = RatingData::builtin();
    let score = data.score(pair);
    let (which, depth) = match kind {
        DelveKind::Public => (
            format!("public, class {class}"),
            data.public_start(&[pair], 0)
                .map_or(0, |start| data.depth(start)),
        ),
        _ => ("private".to_owned(), data.depth(score)),
    };
    line(&format!(
        "Delve rating ({which}) set to path {}, boss {}: score {score}, depth {depth}.",
        pair.path, pair.boss
    ))
}

/// `/delve rating`'s arguments: the kind, the pair and the class, the class a public pair's alone.
fn rating_seed(args: &str) -> Option<(DelveKind, Pair, Option<i64>)> {
    let mut words = args.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("rating") {
        return None;
    }
    let kind = match words.next()?.to_ascii_lowercase().as_str() {
        "private" => DelveKind::Private,
        "public" => DelveKind::Public,
        _ => return None,
    };
    let mut rating = || {
        words
            .next()?
            .parse::<f32>()
            .ok()
            .filter(|rating| rating.is_finite())
    };
    let pair = Pair::new(rating()?, rating()?);
    let class = words.next().map(str::parse::<i64>).transpose().ok()?;
    let fits = words.next().is_none() && (kind == DelveKind::Public || class.is_none());
    fits.then_some((kind, pair, class))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name is lowercase and held by one row alone, as the client sends it lowercased.
    #[test]
    fn names_are_lowercase_and_unique() {
        let mut names: Vec<&str> = COMMANDS
            .iter()
            .flat_map(|row| row.names.iter().copied())
            .collect();
        assert!(names.iter().all(|name| *name == name.to_ascii_lowercase()));
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    /// A club world's `/kick`: a rank holding Kick, of a lower member or a visitor; never by a
    /// rank without it, of a higher rank, or by a visitor.
    #[test]
    fn a_club_world_kick_follows_the_club_kick_rule() {
        use libretrv_store::{Actor, ClubChange, MemberRow, NewClub, Store};
        use libretrv_world::clubs::Book;

        let mut store = Store::open_in_memory().unwrap();
        let operator = Actor::Admin { uid: 1, pid: 1 };
        let mut allow = |glyph: &str| store.accounts().allow(operator, glyph, None).unwrap().id;
        let [master, officer, manager, visitor] = ["zq-a", "zq-b", "zq-c", "zq-d"].map(&mut allow);
        let new = NewClub {
            name: "Zq Crew".to_owned(),
            kind: 0,
            creator: master,
            primary: true,
            position: 0,
            joined_at: 1_000,
            template: 2,
        };
        let club = store.clubs().create(Actor::server(), &new).unwrap().club.id;
        let members = [(officer, 6), (manager, 5)].map(|(account, rank)| {
            ClubChange::Member(MemberRow {
                club,
                account,
                name: None,
                rank,
                joined_at: 1_000,
                join_chat: true,
                position: 0,
                primary: true,
                power_rank: 0,
                last_online: None,
            })
        });
        store
            .clubs()
            .write(Actor::server(), None, &members)
            .unwrap();
        let data = libretrv_world::data::Data::builtin().clubs().clone();
        let book = Book::load(&mut store, data).unwrap();

        let kick = |kicker, target| club_kick_allowed(&book, club, kicker, target);
        let named = Ok("Zq Crew".to_owned());
        assert_eq!(kick(officer, manager), named);
        assert_eq!(kick(officer, visitor), named);
        assert_eq!(kick(master, officer), named);
        assert_eq!(
            kick(manager, visitor),
            Err(KICK_NOT_OFFICER),
            "rank 5 holds no Kick"
        );
        assert_eq!(kick(officer, master), Err(KICK_RANK));
        assert_eq!(kick(visitor, manager), Err(KICK_NOT_OFFICER));
    }
}
