//! Players' chat lines and admin chat commands. Every line is first held to `limits.chat_line`
//! and the session's pace ([`refusal`]); one refused gets `CHAT_ERROR` and goes no further. A
//! chat line the client sends on the AS
//! (`SD_SEND_CHAT`) that starts with `!` and comes from an account in `admin.chat_accounts` is a
//! command: trvd carries it out and answers with a system line on the same AS connection
//! ([`protocol::system_line`]). An empty `admin.chat_accounts`, the default, turns commands off.
//!
//! `!floor N` while trvd has a tower is answered the same way: an admin's opens floor N at the
//! lobby station it stands at, any other player's is refused (`crate::tower::floor_line`). Every
//! other line, a `!` line of any other account included, is
//! relayed ([`relay`]) as the official server relayed lines: a player's line
//! ([`protocol::player_line`]) to each listener's AS connection, and the same line back to the
//! speaker, whose client shows its own line only so (OBSERVED,
//! docs/research/s7-spawn-and-chat.md section 6.2). Who hears it goes by its channel:
//!
//! | Channel | Who gets the line |
//! |---|---|
//! | the say channel of the speaker's world | the players of its world shown the speaker; their clients show it over the speaker's head within 40 blocks and drop it farther away (FACT, [`protocol::player_line`]) |
//! | the world channel of the speaker's world | the players of its world shown the speaker |
//! | a global channel the speaker joined | every player in a world who joined a global channel of the same language (the part of its name after `#`), each on its own channel's name: S1's client got the other players' global lines on the name it had joined, 27 of 27 (OBSERVED, s7-spawn-and-chat section 6.2), and a name holds the player's own name (INFERRED) |
//! | the trade channel, "Trade" (`/join trade`, Settings' "Join Trade Chat"; [`protocol::TRADE_CHANNEL`]) | every player in a world who joined it; no Mastery gate (ours, plan decision 9: a small server), a mute of the global channels mutes it too (ours) |
//! | a club's channel the speaker's client was joined to (`crate::clubs`), when the speaker's rank holds Speak | every player in any world joined to that channel whose rank holds Listen ([`crate::clubs::chat_listeners`]); a speaker without Speak gets the refusal's line instead |
//!
//! A line on any other channel, and a line from a player in no world, is not relayed; one that
//! repeats a line of the speaker's soon after is refused (`crate::chat_spam`). A line is never
//! logged, nor a channel's name: the relay logs the channel's kind and how many heard it.
//!
//! A whisper (`/whisper` and its aliases w, t and tell, FACT `FUN_1401f7e60`) is a line on
//! [`protocol::WHISPER_CHANNEL`] with its addressee's name in `CHAT_MESSAGE` field 5: it goes to
//! the player online of that name, without regard to case, as a player's line on that channel,
//! and back to the sender as its copy, which the client shows as `To: <name>: <text>`
//! ([`whisper`]; FACT `FUN_1404bf2c0`). A name online nowhere gets `$ChatError_PlayerOffline`.
//! The addressee's session notes the sender, whom its `/reply` answers ([`reply`], crate::slash).
//! A player marked offline (`/hide`, `SD_SET_PRESENCE {0: 0}`, answered `$LS_MarkedOffline`) is
//! offline to whispers and lists; one in do-not-disturb mode (`/dnd`) refuses them with
//! `$ChatError_TargetDND` (WIKI: "players cannot whisper or invite you"). A player who ignores
//! the whisperer (`crate::friends`) is offline to it.
//!
//! `/chatlist` lists the players on a channel ([`channel_list`]), `/leave` leaves a global one or
//! the trade channel ([`leave`]).
//!
//! | Command | What it does |
//! |---|---|
//! | `!help` | lists the commands and the names `!spawn` takes |
//! | `!where` | the admin's world and position |
//! | `!spawn <name> [count]` | brings 1 to [`max_spawn_count`] mobs `name` of the data's roster (data/mobs.yaml) into being beside the admin (a floor's Titan as `!titan` bears it, at Normal), for every player of its world and for those who enter later ([`crate::world::host::WorldHost::spawn_objects`]) |
//! | `!despawn` | takes every mob spawned in the admin's world away ([`crate::world::host::WorldHost::despawn_objects`]) |
//! | `!titan <floor> [normal\|hard\|ultra] [health %]` | brings the Titan of that Shadow Tower floor into being beside the admin, a boss at its floor set's level for the difficulty (Normal without one), at that share of its health (whole without one), as `!spawn`'s mobs ([`crate::world::host::WorldHost::spawn_titan`]) |
//! | `!dungeon [kit] [normal\|hard\|ultra]` | takes the admin into a run of one room of that Shadow Tower kit at the difficulty (Normal without one), free; without a kit it lists them ([`crate::tower::dungeon_line`]) |
//! | `!arrival [list\|drop <kit>]` | marks the cell the admin stands in, in a tower run's room, as its kit's arrival for the runs made afterwards, and answers with its line for shadow_tower.yaml; lists the marks, or drops a kit's stored one; stored and audited as the server, naming the account ([`crate::tower::arrival_line`]) |
//! | `!pvp [on\|off]` | says whether every player of the admin's world can damage every other, or switches it; a switch is stored and audited as the server, naming the admin's account ([`crate::world::host::WorldHost::switch_command`]) |
//! | `!protection [on\|off]` | says whether the official protection of the admin's world holds, or switches it; off, every block of the captured hub can be mined and its players get their map columns again; a switch is stored and audited as the server, naming the admin's account ([`crate::world::host::WorldHost::switch_command`]) |
//! | `!probe <kind> <hi> <light>` | sends the admin alone a block change of one cell 2 blocks in front of it and 1 above its feet: kind `kind`, the data word `hi`, light `light` (each 0 to 65535), to see a cell the override lists carry ([`protocol::override_lists`]; [`crate::world::host::WorldHost::probe`]); nothing is stored |
//! | `!stamp <name> [0\|90\|180\|270]` | stamps the game's blueprint `name` (its file stem) into the admin's world as blocks and its entities as placed objects of the server, in front of the admin, turned by the given degrees or else with the admin's facing; every block and object goes through the world's guard, the stamp is stored like any edit and audited as the server, naming the account ([`crate::world::host::WorldHost::stamp`], [`crate::world::stamp`]) |
//! | `!unstamp` | takes the admin's last stamp back, block by block where nobody changed it since, and its objects still there; audited the same way ([`crate::world::host::WorldHost::unstamp`]) |
//! | `!pickup` | takes the placed object nearest the admin within reach away, whoever placed it; audited as the server, naming the account; the inventory is not credited ([`crate::world::host::WorldHost::pickup`]) |
//! | `!blueprints <prefix>` | lists at most [`MAX_LISTED`] blueprint names that start with `prefix` |
//! | `!drop <prefab> [count]` | drops 1 to [`libretrv_admin::GRANT_MAX`] of the item `prefab` as loot 3 blocks ahead of the admin's player, for it alone: a cube that collects itself, or for gear, gems and what finds no room one that waits for the player's `Loot`; audited as the server, naming the account ([`crate::world::host::WorldHost::drop_items`]) |
//! | `!give <prefab> [count]` | gives the admin's player 1 to [`libretrv_admin::GRANT_MAX`] (1 without a count) of the item `prefab`, into the container its category names, all of it or nothing; audited as the server, naming the account ([`crate::world::host::WorldHost::grant_items`]) |
//!
//! Blueprint names are ASCII letters, digits, `_`, `-` and `.`, at most [`MAX_BLUEPRINT_NAME`]
//! long (the few stems with spaces or brackets cannot be named). The install's blueprints are
//! indexed on the first `!stamp` or `!blueprints`, and each blueprint is read off the async
//! runtime. The last stamp of each admin is kept in memory only: after a restart the stamped
//! blocks and objects stay and `!unstamp` has nothing to take back. A blueprint entity whose
//! prefab the install lacks is not placed.
//!
//! Command and mob names are matched without regard to case; an unknown command or a bad argument
//! gets a short system line saying so. Chat text is never logged: a command is logged by its name.

use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, LazyLock};

use libretrv_admin::{PrefabPath, TowerDifficulty};
use libretrv_codec::RawMessage;
use libretrv_content::kiwi::Cell;
use libretrv_store::{AccountId, Actor, MuteChannel};
use libretrv_world::clubs::ClubId;
use libretrv_world::data::{Data, MobId};
use libretrv_world::inventory::InventoryRefusal;
use libretrv_world::tower::{Difficulty, TowerData};
use libretrv_world::{GrantError, ItemStack};
use tracing::{debug, info, warn};

use crate::net::{Conn, ConnError};
use crate::protocol;
use crate::server::Shared;
use crate::sessions::{Session, channel_language};
use crate::tower::ArrivalLine;
use crate::world::host::{
    ObjectRefusal, ObjectsSpawned, PickupRefusal, StampRefusal, Stamped, SwitchRefusal,
    Whereabouts, WorldSwitch,
};
use crate::world::stamp::{BlueprintError, MAX_STAMP_VOXELS, QuarterTurn};

/// Most mobs one `!spawn` places: one per offset of the data's `admin_spawn` (data/tuning.yaml).
pub(crate) fn max_spawn_count(data: &Data) -> usize {
    data.tuning().admin_spawn.offsets.len()
}

/// Longest mob name `!spawn` takes; ours (the roster's longest is 33).
const MAX_NAME: usize = 48;

/// Longest blueprint name or prefix `!stamp` and `!blueprints` take; ours (the install's longest
/// stem has 67 characters).
pub(crate) const MAX_BLUEPRINT_NAME: usize = 80;

/// Most names one `!blueprints` lists; ours.
pub(crate) const MAX_LISTED: usize = 10;

const SPAWN_USAGE: &str = "Usage: !spawn <name> [count 1-5]; !help lists the names.";

/// `!titan`'s usage, its floors shadow_tower.yaml's.
static TITAN_USAGE: LazyLock<String> = LazyLock::new(|| {
    let floors = TowerData::builtin().floors.len();
    format!("Usage: !titan <floor 1-{floors}> [normal|hard|ultra] [health % 1-100]")
});

const DUNGEON_USAGE: &str =
    "Usage: !dungeon [kit] [normal|hard|ultra]; without a kit it lists them.";

const ARRIVAL_USAGE: &str =
    "Usage: !arrival (in a tower room), !arrival list or !arrival drop <kit>";

const PVP_USAGE: &str = "Usage: !pvp, !pvp on or !pvp off";

const PROTECTION_USAGE: &str = "Usage: !protection, !protection on or !protection off";

const PROBE_USAGE: &str = "Usage: !probe <kind> <hi> <light>, each 0 to 65535";

const STAMP_USAGE: &str =
    "Usage: !stamp <blueprint> [0|90|180|270]; !blueprints <prefix> lists the names.";

const BLUEPRINTS_USAGE: &str = "Usage: !blueprints <prefix>, for example !blueprints e_f_";

/// The accounts whose `!` lines are commands (`admin.chat_accounts`); a reload sets them anew
/// (`crate::reload`).
#[derive(Debug, Default)]
pub(crate) struct ChatAccounts(std::sync::RwLock<BTreeSet<AccountId>>);

impl ChatAccounts {
    pub(crate) fn new(accounts: impl IntoIterator<Item = AccountId>) -> Self {
        Self(std::sync::RwLock::new(accounts.into_iter().collect()))
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, BTreeSet<AccountId>> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The accounts from now on.
    pub(crate) fn set(&self, accounts: impl IntoIterator<Item = AccountId>) {
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = accounts.into_iter().collect();
    }

    /// Whether `account` is one of them: an admin's account.
    pub(crate) fn contains(&self, account: AccountId) -> bool {
        self.read().contains(&account)
    }

    /// Whether chat commands are off.
    pub(crate) fn is_empty(&self) -> bool {
        self.read().is_empty()
    }

    /// The accounts, in id order.
    pub(crate) fn ids(&self) -> impl Iterator<Item = AccountId> + use<> {
        self.read().iter().copied().collect::<Vec<_>>().into_iter()
    }

    /// The command in a chat line of `account`, its mob names `data`'s: `None` when the line holds
    /// none, and for every line of an account that may not give commands (that line is like any
    /// other).
    pub(crate) fn command(
        &self,
        account: AccountId,
        text: &str,
        data: &Data,
    ) -> Option<Result<Command, CommandError>> {
        if self.contains(account) {
            parse(text, data)
        } else {
            None
        }
    }
}

/// A command trvd carries out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Help,
    Where,
    Spawn {
        mob: MobId,
        count: usize,
    },
    Despawn,
    /// `!titan`: the Titan of floor `floor` (from 1) at `difficulty`, at `health` percent.
    Titan {
        floor: usize,
        difficulty: TowerDifficulty,
        health: u8,
    },
    /// `!dungeon`: a run of the tower kit `kit` at `difficulty`, or the kits' names.
    Dungeon {
        kit: Option<String>,
        difficulty: TowerDifficulty,
    },
    /// `!arrival`: a tower room's arrival marked, the marks listed, or a kit's dropped.
    Arrival(ArrivalLine),
    /// `!pvp`: report the switch (`None`) or set it.
    Pvp(Option<bool>),
    /// `!protection`: report the switch (`None`) or set it.
    Protection(Option<bool>),
    /// `!probe`: one cell's override lists.
    Probe {
        kind: u16,
        hi: u16,
        light: u16,
    },
    /// `!stamp`: the blueprint `name` (it passed [`blueprint_name`]), turned by `rotation` or
    /// with the admin's facing.
    Stamp {
        name: String,
        rotation: Option<QuarterTurn>,
    },
    /// `!unstamp`: the admin's last stamp taken back.
    Unstamp,
    /// `!pickup`: the placed object nearest the admin taken away.
    Pickup,
    /// `!blueprints`: names that start with `prefix` (it passed [`blueprint_name`]).
    Blueprints {
        prefix: String,
    },
    /// `!give`: `count` of the item `prefab` for the admin's player.
    Give {
        prefab: PrefabPath,
        count: u32,
    },
    /// `!drop`: `count` of the item `prefab` dropped as loot for the admin's player.
    Drop {
        prefab: PrefabPath,
        count: u32,
    },
}

impl Command {
    /// The command's name, for logs.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::Where => "where",
            Self::Spawn { .. } => "spawn",
            Self::Despawn => "despawn",
            Self::Titan { .. } => "titan",
            Self::Dungeon { .. } => "dungeon",
            Self::Arrival(_) => "arrival",
            Self::Pvp(_) => "pvp",
            Self::Protection(_) => "protection",
            Self::Probe { .. } => "probe",
            Self::Stamp { .. } => "stamp",
            Self::Unstamp => "unstamp",
            Self::Pickup => "pickup",
            Self::Blueprints { .. } => "blueprints",
            Self::Give { .. } => "give",
            Self::Drop { .. } => "drop",
        }
    }
}

/// Why a `!` line is no command trvd carries out; each is answered with a system line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommandError {
    /// No command of that name.
    Unknown,
    /// The arguments do not fit the command.
    Usage {
        command: &'static str,
        usage: &'static str,
    },
    /// `!spawn` names no mob. The name passed the name check, so it may be echoed.
    UnknownName(String),
}

impl CommandError {
    /// The command's name, for logs (`unknown` for a name trvd does not know, never the text).
    fn command(&self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Usage { command, .. } => command,
            Self::UnknownName(_) => "spawn",
        }
    }

    fn reply(&self, data: &Data) -> Reply {
        match self {
            Self::Unknown => Reply::new("unknown command", "Unknown command; !help lists them."),
            Self::Usage { usage, .. } => Reply::new("bad arguments", *usage),
            Self::UnknownName(name) => Reply::new(
                "unknown name",
                format!("Nothing is called {name}; {}", names_line(data)),
            ),
        }
    }
}

/// The command a chat line holds, its mob names `data`'s: `None` for a line that does not start
/// with `!`.
fn parse(text: &str, data: &Data) -> Option<Result<Command, CommandError>> {
    let line = text.strip_prefix('!')?;
    // The name follows the `!` directly.
    let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let args: Vec<&str> = rest.split_whitespace().collect();
    let is = |command: &str| name.eq_ignore_ascii_case(command);
    let bare = |command: Command, usage: &'static str| {
        if args.is_empty() {
            Ok(command)
        } else {
            Err(CommandError::Usage {
                command: command.name(),
                usage,
            })
        }
    };
    Some(if is("help") {
        bare(Command::Help, "Usage: !help")
    } else if is("where") {
        bare(Command::Where, "Usage: !where")
    } else if is("spawn") {
        parse_spawn(&args, data)
    } else if is("despawn") {
        bare(Command::Despawn, "Usage: !despawn")
    } else if is("titan") {
        parse_titan(&args)
    } else if is("dungeon") {
        parse_dungeon(&args)
    } else if is("arrival") {
        parse_arrival(&args)
    } else if is("pvp") {
        parse_switch(&args, Command::Pvp, "pvp", PVP_USAGE)
    } else if is("protection") {
        parse_switch(&args, Command::Protection, "protection", PROTECTION_USAGE)
    } else if is("probe") {
        parse_probe(&args)
    } else if is("stamp") {
        parse_stamp(&args)
    } else if is("unstamp") {
        bare(Command::Unstamp, "Usage: !unstamp")
    } else if is("pickup") {
        bare(Command::Pickup, "Usage: !pickup")
    } else if is("blueprints") {
        parse_blueprints(&args)
    } else if is("give") {
        parse_give(&args)
    } else if is("drop") {
        parse_items(&args, "drop", DROP_USAGE)
            .map(|(prefab, count)| Command::Drop { prefab, count })
    } else {
        Err(CommandError::Unknown)
    })
}

const GIVE_USAGE: &str = "Usage: !give <prefab> [count]";

const DROP_USAGE: &str = "Usage: !drop <prefab> [count]";

fn parse_give(args: &[&str]) -> Result<Command, CommandError> {
    parse_items(args, "give", GIVE_USAGE).map(|(prefab, count)| Command::Give { prefab, count })
}

/// `<prefab> [count]`, the count 1 to [`libretrv_admin::GRANT_MAX`], 1 when left out.
fn parse_items(
    args: &[&str],
    command: &'static str,
    usage: &'static str,
) -> Result<(PrefabPath, u32), CommandError> {
    let usage = || CommandError::Usage { command, usage };
    let (prefab, count) = match args {
        [prefab] => (*prefab, 1),
        [prefab, count] => (*prefab, count.parse::<u32>().map_err(|_| usage())?),
        _ => return Err(usage()),
    };
    if !(1..=libretrv_admin::GRANT_MAX).contains(&count) {
        return Err(usage());
    }
    let prefab = PrefabPath::new(prefab).map_err(|_| usage())?;
    Ok((prefab, count))
}

/// Whether `name` may name a blueprint, or start one's name (module docs).
fn blueprint_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_BLUEPRINT_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

/// `!stamp <name> [0|90|180|270]`.
fn parse_stamp(args: &[&str]) -> Result<Command, CommandError> {
    let usage = || CommandError::Usage {
        command: "stamp",
        usage: STAMP_USAGE,
    };
    let (name, rotation) = match *args {
        [name] => (name, None),
        [name, degrees] => {
            let rotation = degrees
                .parse::<u32>()
                .ok()
                .and_then(QuarterTurn::from_degrees)
                .ok_or_else(usage)?;
            (name, Some(rotation))
        }
        _ => return Err(usage()),
    };
    if !blueprint_name(name) {
        return Err(usage());
    }
    Ok(Command::Stamp {
        name: name.to_owned(),
        rotation,
    })
}

/// `!blueprints <prefix>`.
fn parse_blueprints(args: &[&str]) -> Result<Command, CommandError> {
    match *args {
        [prefix] if blueprint_name(prefix) => Ok(Command::Blueprints {
            prefix: prefix.to_owned(),
        }),
        _ => Err(CommandError::Usage {
            command: "blueprints",
            usage: BLUEPRINTS_USAGE,
        }),
    }
}

/// `!pvp [on|off]`, `!protection [on|off]`: a switch, reported or set.
fn parse_switch(
    args: &[&str],
    command: fn(Option<bool>) -> Command,
    name: &'static str,
    usage: &'static str,
) -> Result<Command, CommandError> {
    match args {
        [] => Ok(command(None)),
        [word] if word.eq_ignore_ascii_case("on") => Ok(command(Some(true))),
        [word] if word.eq_ignore_ascii_case("off") => Ok(command(Some(false))),
        _ => Err(CommandError::Usage {
            command: name,
            usage,
        }),
    }
}

/// `!probe <kind> <hi> <light>`.
fn parse_probe(args: &[&str]) -> Result<Command, CommandError> {
    let usage = || CommandError::Usage {
        command: "probe",
        usage: PROBE_USAGE,
    };
    let [kind, hi, light] = args else {
        return Err(usage());
    };
    let number = |word: &str| word.parse::<u16>().map_err(|_| usage());
    Ok(Command::Probe {
        kind: number(kind)?,
        hi: number(hi)?,
        light: number(light)?,
    })
}

/// `!titan <floor> [normal|hard|ultra] [health %]`, the floor one of shadow_tower.yaml's.
fn parse_titan(args: &[&str]) -> Result<Command, CommandError> {
    let usage = || CommandError::Usage {
        command: "titan",
        usage: TITAN_USAGE.as_str(),
    };
    let (floor, difficulty, health) = match *args {
        [floor] => (floor, "normal", "100"),
        [floor, difficulty] => (floor, difficulty, "100"),
        [floor, difficulty, health] => (floor, difficulty, health),
        _ => return Err(usage()),
    };
    let floors = 1..=TowerData::builtin().floors.len();
    let floor = floor.parse().ok().filter(|floor| floors.contains(floor));
    let difficulty = difficulty.to_ascii_lowercase().parse().ok();
    let health = health
        .parse()
        .ok()
        .filter(|health| (1..=100).contains(health));
    match (floor, difficulty, health) {
        (Some(floor), Some(difficulty), Some(health)) => Ok(Command::Titan {
            floor,
            difficulty,
            health,
        }),
        _ => Err(usage()),
    }
}

/// `!dungeon [kit] [normal|hard|ultra]`.
fn parse_dungeon(args: &[&str]) -> Result<Command, CommandError> {
    let usage = || CommandError::Usage {
        command: "dungeon",
        usage: DUNGEON_USAGE,
    };
    let (kit, difficulty) = match *args {
        [] => (None, "normal"),
        [kit] => (Some(kit), "normal"),
        [kit, difficulty] => (Some(kit), difficulty),
        _ => return Err(usage()),
    };
    let difficulty = difficulty.to_ascii_lowercase().parse();
    let difficulty = difficulty.map_err(|_| usage())?;
    let kit = kit.map(str::to_owned);
    Ok(Command::Dungeon { kit, difficulty })
}

/// `!arrival`, `!arrival list`, `!arrival drop <kit>`.
fn parse_arrival(args: &[&str]) -> Result<Command, CommandError> {
    match *args {
        [] => Ok(Command::Arrival(ArrivalLine::Mark)),
        [list] if list.eq_ignore_ascii_case("list") => Ok(Command::Arrival(ArrivalLine::List)),
        [drop, kit] if drop.eq_ignore_ascii_case("drop") && blueprint_name(kit) => {
            Ok(Command::Arrival(ArrivalLine::Drop(kit.to_owned())))
        }
        _ => Err(CommandError::Usage {
            command: "arrival",
            usage: ARRIVAL_USAGE,
        }),
    }
}

/// `!spawn <name> [count]`.
fn parse_spawn(args: &[&str], data: &Data) -> Result<Command, CommandError> {
    let usage = || CommandError::Usage {
        command: "spawn",
        usage: SPAWN_USAGE,
    };
    let (name, count) = match *args {
        [name] => (name, 1),
        [name, count] => {
            let count = count
                .parse::<usize>()
                .ok()
                .filter(|count| (1..=max_spawn_count(data)).contains(count))
                .ok_or_else(usage)?;
            (name, count)
        }
        _ => return Err(usage()),
    };
    let valid = name.len() <= MAX_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    if !valid {
        return Err(usage());
    }
    let name = name.to_ascii_lowercase();
    let mob = data.find(&name).ok_or(CommandError::UnknownName(name))?;
    Ok(Command::Spawn { mob, count })
}

/// A command's answer: the text of the system line, and the outcome for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reply {
    outcome: &'static str,
    text: String,
}

impl Reply {
    fn new(outcome: &'static str, text: impl Into<String>) -> Self {
        Self {
            outcome,
            text: text.into(),
        }
    }
}

fn names_line(data: &Data) -> String {
    let names: Vec<&str> = data.roster().map(|(_, mob)| mob.name.as_str()).collect();
    format!("!spawn takes {}.", names.join(", "))
}

fn help_text(data: &Data) -> String {
    format!(
        "Commands: !help, !where, !spawn <name> [count 1-{}], !despawn, \
         !titan <floor> [normal|hard|ultra] [health %], !floor <1-{}>, \
         !dungeon [kit] [normal|hard|ultra], !arrival [list|drop <kit>], !pvp [on|off], \
         !protection [on|off], !probe <kind> <hi> <light>, !stamp <blueprint> [0|90|180|270], \
         !unstamp, !blueprints <prefix>, !pickup, !give <prefab> [count], \
         !drop <prefab> [count]; moderation: {}, {}. {}",
        max_spawn_count(data),
        TowerData::builtin().floors.len(),
        crate::chat_moderation::USAGE,
        crate::chat_moderation::SAY_USAGE,
        names_line(data)
    )
}

const NOT_IN_WORLD: &str = "You are not in a world.";
/// `!spawn` without a mob catalog: trvd runs without the install's files.
const NO_PREFABS: &str = "No mobs can be spawned here: trvd builds them from the game's files \
     (world.content: install), and this server runs without them.";
const SHUTTING_DOWN: &str = "trvd is shutting down.";
const NO_BLUEPRINTS: &str = "No blueprints are loaded (trvd reads them from the install).";
const BLUEPRINTS_UNREADABLE: &str = "The blueprints cannot be read; see trvd's log.";

/// Carries out a command of `account`'s player.
async fn run(shared: &Arc<Shared>, account: AccountId, command: Command) -> Reply {
    match command {
        Command::Help => Reply::new("listed", help_text(&shared.world_content.get().data)),
        Command::Where => {
            let found = shared
                .host_of(account)
                .call_world(move |_, world| world.whereabouts(account))
                .await;
            match found {
                Ok(Some(at)) => Reply::new("reported", where_text(&at)),
                Ok(None) => Reply::new("not in a world", NOT_IN_WORLD),
                Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
            }
        }
        Command::Spawn { mob, count } => spawn(shared, account, mob, count).await,
        Command::Titan {
            floor,
            difficulty,
            health,
        } => titan(shared, account, floor, difficulty, health).await,
        Command::Dungeon { kit, difficulty } => {
            let difficulty = tower_difficulty(difficulty);
            let (outcome, text) =
                crate::tower::dungeon_line(shared, account, kit, difficulty).await;
            Reply::new(outcome, text)
        }
        Command::Arrival(line) => {
            let (outcome, text) = crate::tower::arrival_line(shared, account, line).await;
            Reply::new(outcome, text)
        }
        Command::Pvp(on) => pvp(shared, account, on).await,
        Command::Protection(on) => protection(shared, account, on).await,
        Command::Probe { kind, hi, light } => probe(shared, account, kind, hi, light).await,
        Command::Stamp { name, rotation } => stamp(shared, account, name, rotation).await,
        Command::Unstamp => unstamp(shared, account).await,
        Command::Pickup => pickup(shared, account).await,
        Command::Blueprints { prefix } => list_blueprints(shared, prefix).await,
        Command::Give { prefab, count } => give(shared, account, prefab, count).await,
        Command::Drop { prefab, count } => drop_loot(shared, account, prefab, count).await,
        Command::Despawn => {
            let removed = shared
                .host_of(account)
                .call_world(move |_, world| world.despawn_objects(account))
                .await;
            match removed {
                Ok(Ok(0)) => Reply::new("nothing to remove", "No spawned mobs here."),
                Ok(Ok(removed)) => {
                    Reply::new("removed", format!("Removed {removed} spawned mob(s)."))
                }
                Ok(Err(refusal)) => refused(&refusal),
                Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
            }
        }
    }
}

/// Runs the command line `line` for `account`'s player and returns the reply's text, without the
/// `admin.chat_accounts` check: for the admin endpoint's puppets (`crate::world::puppets`), whose
/// caller is the admin already.
pub(crate) async fn run_line(shared: &Arc<Shared>, account: AccountId, line: &str) -> String {
    let data = &shared.world_content.get().data;
    let reply = match parse(line, data) {
        None => Reply::new("no command", "Not a command; commands start with !."),
        Some(Err(error)) => error.reply(data),
        Some(Ok(command)) => run(shared, account, command).await,
    };
    reply.text
}

/// `!pvp`: the switch of the admin's world, set when `on` is given (module docs).
async fn pvp(shared: &Shared, account: AccountId, on: Option<bool>) -> Reply {
    let answered = shared
        .host_of(account)
        .call_world(move |store, world| world.switch_command(store, account, WorldSwitch::Pvp, on))
        .await;
    match answered {
        Ok(Ok((name, state))) => {
            let state = if state { "on" } else { "off" };
            let outcome = if on.is_some() { "switched" } else { "reported" };
            Reply::new(outcome, format!("PvP is {state} in {name}."))
        }
        Ok(Err(SwitchRefusal::NotInWorld)) => Reply::new("not in a world", NOT_IN_WORLD),
        Ok(Err(SwitchRefusal::Store(error))) => {
            warn!(%error, "the PvP switch could not be stored");
            Reply::new(
                "not stored",
                "The switch could not be stored; see trvd's log.",
            )
        }
        Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// `!protection`: the switch of the admin's world, set when `on` is given (module docs).
async fn protection(shared: &Shared, account: AccountId, on: Option<bool>) -> Reply {
    let answered = shared
        .host_of(account)
        .call_world(move |store, world| {
            world.switch_command(store, account, WorldSwitch::Protection, on)
        })
        .await;
    match answered {
        Ok(Ok((name, true))) => Reply::new(
            if on.is_some() { "switched" } else { "reported" },
            format!("Protection is on in {name}: the official protection holds."),
        ),
        Ok(Ok((name, false))) => Reply::new(
            if on.is_some() { "switched" } else { "reported" },
            format!("Protection is off in {name}: every block can be mined."),
        ),
        Ok(Err(SwitchRefusal::NotInWorld)) => Reply::new("not in a world", NOT_IN_WORLD),
        Ok(Err(SwitchRefusal::Store(error))) => {
            warn!(%error, "the protection switch could not be stored");
            Reply::new(
                "not stored",
                "The switch could not be stored; see trvd's log.",
            )
        }
        Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// `!probe`: one cell for the admin's client alone (module docs).
async fn probe(shared: &Shared, account: AccountId, kind: u16, hi: u16, light: u16) -> Reply {
    let cell = Cell {
        kind,
        data: u32::from(hi),
        light,
    };
    let sent = shared
        .host_of(account)
        .call_world(move |_, world| world.probe(account, cell))
        .await;
    match sent {
        Ok(Some([x, y, z])) => Reply::new(
            "sent",
            format!(
                "Probe at {x}, {y}, {z}: list 1 (kind) {kind}, list 2 (data word) {hi}, \
                 list 3 (light) {light}. Nothing is stored."
            ),
        ),
        Ok(None) => Reply::new("not in a world", NOT_IN_WORLD),
        Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// The answer to a blueprint that could not be had; the reason goes to the log, not the chat.
fn blueprint_unavailable(name: &str, error: &BlueprintError) -> Reply {
    match error {
        BlueprintError::NotFound => Reply::new(
            "unknown blueprint",
            format!("No blueprint is called {name}; !blueprints <prefix> lists the names."),
        ),
        BlueprintError::Unavailable(reason) | BlueprintError::Undecodable(reason) => {
            warn!(%reason, "a blueprint could not be read");
            Reply::new("unreadable", BLUEPRINTS_UNREADABLE)
        }
    }
}

/// `!stamp`: the blueprint read off the async runtime, then stamped by the world host (module
/// docs).
async fn stamp(
    shared: &Shared,
    account: AccountId,
    name: String,
    rotation: Option<QuarterTurn>,
) -> Reply {
    let Some(blueprints) = shared.blueprints.clone() else {
        return Reply::new("no blueprints", NO_BLUEPRINTS);
    };
    let wanted = name.clone();
    // The blueprint, and the prefabs its entities name that the install lacks (not placed).
    let loaded = tokio::task::spawn_blocking(move || {
        // The install stays open for the prefab checks, and is dropped after them.
        let _held = blueprints.hold()?;
        let blueprint = blueprints.load(&wanted)?;
        let missing: HashSet<String> = blueprint
            .entities
            .iter()
            .filter_map(|entity| entity.prefab_path())
            .filter(|path| !blueprints.has_prefab(path))
            .map(str::to_owned)
            .collect();
        Ok::<_, BlueprintError>((blueprint, missing))
    })
    .await;
    let (blueprint, missing) = match loaded {
        Ok(Ok(loaded)) => loaded,
        Ok(Err(error)) => return blueprint_unavailable(&name, &error),
        Err(error) => {
            warn!(%error, "reading a blueprint failed");
            return Reply::new("unreadable", BLUEPRINTS_UNREADABLE);
        }
    };
    let stamped_name = name.clone();
    let stamped = shared
        .host_of(account)
        .call_world(move |store, world| {
            let spawnable = |path: &str| !missing.contains(path);
            world.stamp(
                store,
                account,
                &stamped_name,
                &blueprint,
                rotation,
                &spawnable,
            )
        })
        .await;
    match stamped {
        Ok(Ok(stamped)) => Reply::new("stamped", stamped_text(&name, &stamped)),
        Ok(Err(refusal)) => stamp_refused(&name, &refusal),
        Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

fn stamped_text(name: &str, stamped: &Stamped) -> String {
    let [x, y, z] = stamped.origin;
    let mut text = format!(
        "Stamped {name} at {x}, {y}, {z}, turned {}: {} blocks placed",
        stamped.rotation.degrees(),
        stamped.changed
    );
    for (count, what) in [
        (stamped.unchanged, "already there"),
        (
            stamped.refused,
            "refused (protected, outside the world or in a cornerstone)",
        ),
        (stamped.skipped, "anchors and markers left out"),
        (stamped.unmapped, "without a matching block"),
        (stamped.objects, "objects placed"),
        (
            stamped.objects_left,
            "objects not placed (refused, on a taken cell or without a prefab)",
        ),
    ] {
        if count > 0 {
            text.push_str(&format!(", {count} {what}"));
        }
    }
    text.push_str(&format!(
        "; shown to {} player(s). !unstamp takes it back.",
        stamped.players
    ));
    text
}

fn stamp_refused(name: &str, refusal: &StampRefusal) -> Reply {
    match refusal {
        StampRefusal::NotInWorld => Reply::new("not in a world", NOT_IN_WORLD),
        StampRefusal::Empty => Reply::new(
            "empty blueprint",
            format!("{name} has no blocks or objects to place."),
        ),
        StampRefusal::TooLarge { voxels } => Reply::new(
            "too large",
            format!(
                "{name} has {voxels} blocks, more than the {MAX_STAMP_VOXELS} one stamp places."
            ),
        ),
        StampRefusal::OutOfRange => Reply::new(
            "out of range",
            "The stamp would lie outside the world's coordinates.",
        ),
        StampRefusal::NothingToTakeBack => {
            Reply::new("nothing to take back", "You have no stamp to take back.")
        }
        StampRefusal::NotLoaded => Reply::new(
            "world not loaded",
            "The world of your last stamp is not loaded.",
        ),
        StampRefusal::World(error) => {
            warn!(%error, "a stamp could not be carried out");
            Reply::new(
                "not stored",
                "The stamp could not be carried out; see trvd's log.",
            )
        }
    }
}

/// `!unstamp`: the admin's last stamp taken back (module docs).
async fn unstamp(shared: &Shared, account: AccountId) -> Reply {
    let taken = shared
        .host_of(account)
        .call_world(move |store, world| world.unstamp(store, account))
        .await;
    match taken {
        Ok(Ok(unstamped)) => {
            let mut text = format!(
                "Took {} back: {} blocks restored",
                unstamped.name, unstamped.restored
            );
            if unstamped.kept > 0 {
                text.push_str(&format!(", {} changed since and kept", unstamped.kept));
            }
            if unstamped.refused > 0 {
                text.push_str(&format!(
                    ", {} not restored (protected or in a cornerstone now)",
                    unstamped.refused
                ));
            }
            if unstamped.objects > 0 {
                text.push_str(&format!(", {} objects removed", unstamped.objects));
            }
            text.push('.');
            Reply::new("taken back", text)
        }
        Ok(Err(refusal)) => stamp_refused("", &refusal),
        Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// `!pickup`: the placed object nearest the admin taken away (module docs).
async fn pickup(shared: &Shared, account: AccountId) -> Reply {
    let taken = shared
        .host_of(account)
        .call_world(move |store, world| world.pickup(store, account))
        .await;
    match taken {
        Ok(Ok(picked)) => {
            let [x, y, z] = picked.cell;
            Reply::new(
                "picked up",
                format!(
                    "Picked up {} at {x}, {y}, {z}. Your inventory is not credited.",
                    picked.path
                ),
            )
        }
        Ok(Err(PickupRefusal::NotInWorld)) => Reply::new("not in a world", NOT_IN_WORLD),
        Ok(Err(PickupRefusal::NothingNear)) => {
            Reply::new("nothing near", "No placed object is within reach.")
        }
        Ok(Err(PickupRefusal::World(error))) => {
            warn!(%error, "a pick-up could not be carried out");
            Reply::new(
                "not stored",
                "The pick-up could not be carried out; see trvd's log.",
            )
        }
        Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// `!give`: `count` of `prefab` for the admin's player (module docs).
async fn give(shared: &Shared, account: AccountId, prefab: PrefabPath, count: u32) -> Reply {
    let stack = ItemStack::new(prefab.as_str(), count);
    // The store's form for an account in the audit log.
    let note = format!(
        "given in chat by account:{}: {count} of {prefab}",
        account.0
    );
    let given = shared
        .host_of(account)
        .call_world(move |store, world| {
            world.grant_items(
                store,
                Actor::server(),
                "inventory.grant",
                account,
                &[stack],
                &note,
            )
        })
        .await;
    match given {
        Ok(Ok(_)) => Reply::new("given", format!("Gave you {count} of {prefab}.")),
        Ok(Err(GrantError::Refused(InventoryRefusal::UnknownItem))) => {
            Reply::new("unknown item", format!("The game has no item {prefab}."))
        }
        Ok(Err(GrantError::Refused(InventoryRefusal::NoRoom))) => {
            Reply::new("no room", "Your inventory has no room for it.")
        }
        Ok(Err(GrantError::Refused(refusal))) => {
            Reply::new("refused", format!("Nothing given: {refusal}."))
        }
        Ok(Err(error)) => {
            warn!(%error, "a gift could not be stored");
            Reply::new("not stored", "Nothing given; see trvd's log.")
        }
        Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// `!drop`: `count` of the item `prefab` as loot ahead of the admin's player.
async fn drop_loot(shared: &Shared, account: AccountId, prefab: PrefabPath, count: u32) -> Reply {
    let stack = ItemStack::new(prefab.as_str(), count);
    let note = format!(
        "dropped in chat by account:{}: {count} of {prefab}",
        account.0
    );
    let dropped = shared
        .host_of(account)
        .call_world(move |store, world| {
            world.drop_items(
                store,
                Actor::server(),
                account,
                vec![stack],
                &note,
                std::time::Instant::now(),
            )
        })
        .await;
    match dropped {
        Ok(Ok(outcome)) if !outcome.waiting.is_empty() => Reply::new(
            "dropped",
            format!("Dropped {count} of {prefab}; loot it to pick it up."),
        ),
        Ok(Ok(outcome)) if !outcome.cubes.is_empty() => {
            Reply::new("dropped", format!("Dropped {count} of {prefab}."))
        }
        Ok(Ok(_)) => Reply::new("unknown item", format!("The game has no item {prefab}.")),
        Ok(Err(_)) => Reply::new("not in a world", NOT_IN_WORLD),
        Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// `!blueprints`: at most [`MAX_LISTED`] names starting with `prefix`.
async fn list_blueprints(shared: &Shared, prefix: String) -> Reply {
    let Some(blueprints) = shared.blueprints.clone() else {
        return Reply::new("no blueprints", NO_BLUEPRINTS);
    };
    let wanted = prefix.clone();
    let listed = tokio::task::spawn_blocking(move || blueprints.names(&wanted, MAX_LISTED)).await;
    match listed {
        Ok(Ok((names, 0))) if names.is_empty() => {
            Reply::new("none", format!("No blueprint name starts with {prefix}."))
        }
        Ok(Ok((names, total))) => {
            let more = if total > names.len() {
                "; type more of the name to see the rest"
            } else {
                ""
            };
            Reply::new(
                "listed",
                format!("{} ({} of {total}{more}).", names.join(", "), names.len()),
            )
        }
        Ok(Err(error)) => blueprint_unavailable(&prefix, &error),
        Err(error) => {
            warn!(%error, "listing blueprints failed");
            Reply::new("unreadable", BLUEPRINTS_UNREADABLE)
        }
    }
}

/// `!spawn`: the mob's prefab from the mob catalog, the births with fresh ids from libretrv-world's
/// one counter of them, then the activations [`protocol::ACTIVATION_DELAY`] later.
async fn spawn(shared: &Shared, account: AccountId, mob: MobId, count: usize) -> Reply {
    let name = shared.world_content.get().data.mob(mob).name.clone();
    match spawn_mobs(
        shared,
        account,
        mob,
        count,
        libretrv_world::mobs::MobRole::Normal,
    )
    .await
    {
        Ok(spawned) => Reply::new(
            "spawned",
            format!(
                "Spawned {} {name} near you, shown to {} player(s) here.",
                spawned.placed, spawned.told
            ),
        ),
        Err(SpawnFailure::NoPrefabs) => Reply::new("no prefabs", NO_PREFABS),
        Err(SpawnFailure::Unusable(refusal)) => Reply::new(
            "unusable prefab",
            format!("{name} cannot be spawned: {refusal}."),
        ),
        Err(SpawnFailure::Refused(refusal)) => refused(&refusal),
        Err(SpawnFailure::ShuttingDown) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// `!titan`: as `!spawn`, the Titan of floor `floor` at `difficulty`, at `health` percent.
async fn titan(
    shared: &Shared,
    account: AccountId,
    floor: usize,
    difficulty: TowerDifficulty,
    health: u8,
) -> Reply {
    match spawn_titan(shared, account, floor, difficulty, health).await {
        Ok(spawned) => Reply::new(
            "spawned",
            format!(
                "Spawned floor {floor}'s {difficulty} Titan near you, shown to {} player(s) here.",
                spawned.told
            ),
        ),
        Err(SpawnFailure::NoPrefabs) => Reply::new("no prefabs", NO_PREFABS),
        Err(SpawnFailure::Unusable(refusal)) => Reply::new("unusable prefab", refusal),
        Err(SpawnFailure::Refused(refusal)) => refused(&refusal),
        Err(SpawnFailure::ShuttingDown) => Reply::new("shutting down", SHUTTING_DOWN),
    }
}

/// What a spawn of [`spawn_mobs`] brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MobsSpawned {
    /// The world they were born in.
    pub(crate) world: libretrv_store::WorldId,
    /// How many were born.
    pub(crate) placed: usize,
    /// How many players were shown them.
    pub(crate) told: usize,
}

/// Why [`spawn_mobs`] brought none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SpawnFailure {
    /// trvd runs without the install's mob prefabs.
    NoPrefabs,
    /// The mob's prefab cannot be used; the catalog's reason.
    Unusable(String),
    /// The world host refused.
    Refused(ObjectRefusal),
    /// The store thread is gone.
    ShuttingDown,
}

/// `count` mobs of `mob` of `role` beside `account`'s player, as `!spawn` (an ordinary one) and
/// the admin's `mob.spawn` bring them: the births, then the activations
/// [`protocol::ACTIVATION_DELAY`] later to the same players (module docs).
pub(crate) async fn spawn_mobs(
    shared: &Shared,
    account: AccountId,
    mob: MobId,
    count: usize,
    role: libretrv_world::mobs::MobRole,
) -> Result<MobsSpawned, SpawnFailure> {
    let Some(mobs) = shared.mobs.as_deref() else {
        return Err(SpawnFailure::NoPrefabs);
    };
    if let Err(refusal) = mobs.prefab(mob) {
        return Err(SpawnFailure::Unusable(refusal.to_string()));
    }
    let spawned = shared
        .host_of(account)
        .call_world(move |_, world| world.spawn_objects(account, mob, count, role))
        .await;
    activated(shared, spawned).await
}

/// The Titan of floor `floor` at `difficulty` beside `account`'s player at `health` percent, as
/// `!titan` and the admin's `mob.titan` bring it: as [`spawn_mobs`], one.
pub(crate) async fn spawn_titan(
    shared: &Shared,
    account: AccountId,
    floor: usize,
    difficulty: TowerDifficulty,
    health: u8,
) -> Result<MobsSpawned, SpawnFailure> {
    if shared.mobs.is_none() {
        return Err(SpawnFailure::NoPrefabs);
    }
    let difficulty = tower_difficulty(difficulty);
    let spawned = shared
        .host_of(account)
        .call_world(move |_, world| world.spawn_titan(account, floor, difficulty, health))
        .await;
    activated(shared, spawned).await
}

/// The tower's difficulty an admin named.
pub(crate) fn tower_difficulty(difficulty: TowerDifficulty) -> Difficulty {
    match difficulty {
        TowerDifficulty::Normal => Difficulty::Normal,
        TowerDifficulty::Hard => Difficulty::Hard,
        TowerDifficulty::Ultra => Difficulty::Ultra,
    }
}

/// The mobs a world host's spawn brought (`spawned`), activated [`protocol::ACTIVATION_DELAY`]
/// after their births to the same players.
async fn activated<E>(
    shared: &Shared,
    spawned: Result<Result<ObjectsSpawned, ObjectRefusal>, E>,
) -> Result<MobsSpawned, SpawnFailure> {
    let spawned = spawned
        .map_err(|_| SpawnFailure::ShuttingDown)?
        .map_err(SpawnFailure::Refused)?;
    let placed = spawned.entities.len();
    let told = spawned.told.len();
    tokio::time::sleep(protocol::ACTIVATION_DELAY).await;
    let entities: Vec<u64> = spawned.entities.iter().map(|(entity, _)| *entity).collect();
    let (world, sessions) = (spawned.world, spawned.told);
    shared
        .worlds
        .get(world)
        .ok_or(SpawnFailure::ShuttingDown)?
        .host
        .call_world(move |_, host| host.activate_objects(world, &entities, &sessions))
        .await
        .map_err(|_| SpawnFailure::ShuttingDown)?;
    Ok(MobsSpawned {
        world,
        placed,
        told,
    })
}

fn refused(refusal: &ObjectRefusal) -> Reply {
    match refusal {
        ObjectRefusal::NotInWorld => Reply::new("not in a world", NOT_IN_WORLD),
        ObjectRefusal::Full { held } => Reply::new(
            "world full",
            format!("This world holds {held} spawned mobs, the most it keeps; !despawn first."),
        ),
        ObjectRefusal::Unspawnable { mob } => Reply::new(
            "unusable prefab",
            format!("{mob} cannot be spawned: its prefab cannot be used."),
        ),
        ObjectRefusal::NoTitan { floor } => Reply::new(
            "no titan",
            format!(
                "Floor {floor}'s Titan cannot be born: trvd reads it and the floor sets from the \
                 game's files (world.content: install)."
            ),
        ),
    }
}

fn where_text(at: &Whereabouts) -> String {
    let position = at.position;
    format!(
        "You are in {} (world {}) at {:.1}, {:.1}, {:.1}; {} player(s) and {} spawned mob(s) \
         here.",
        at.name, at.world, position.x, position.y, position.z, at.players, at.objects
    )
}

/// Who hears a player's chat line, by the channel it came on (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Audience {
    /// The say channel of the speaker's world.
    Say,
    /// The world channel of the speaker's world.
    World,
    /// A global channel the speaker joined, of this language.
    Global(String),
    /// The trade channel, which the speaker joined.
    Trade,
    /// The chat channel of this club, which the speaker's client was joined to.
    Club(ClubId),
}

impl Audience {
    /// The kind of chat a mute of it names (`crate::moderation`).
    fn mute_channel(&self) -> MuteChannel {
        match self {
            Self::Say => MuteChannel::Say,
            Self::World => MuteChannel::World,
            Self::Global(_) | Self::Trade => MuteChannel::Global,
            Self::Club(_) => MuteChannel::Club,
        }
    }

    /// The channel's kind, for logs.
    fn name(&self) -> &'static str {
        match self {
            Self::Say => "say",
            Self::World => "world",
            Self::Global(_) => "global",
            Self::Trade => "trade",
            Self::Club(_) => "club",
        }
    }
}

/// Who hears a line `session` sent on `channel`: `None` for a channel that is neither the say nor
/// the world channel of its world, nor a global, trade or club channel its client joined.
fn audience(session: &Session, channel: &str) -> Option<Audience> {
    let world = protocol::wire_world_id(session.assignment().world.0);
    let club = protocol::clubs::club_of_channel(channel);
    if let Some(club) = club {
        session
            .club_channels()
            .contains_key(&club)
            .then_some(Audience::Club(club))
    } else if channel == protocol::world_channel_name(protocol::SAY_CHANNEL, world) {
        Some(Audience::Say)
    } else if channel == protocol::world_channel_name(protocol::WORLD_CHANNEL, world) {
        Some(Audience::World)
    } else if channel.starts_with(protocol::GLOBAL_CHANNEL_PREFIX) && session.joined(channel) {
        Some(Audience::Global(channel_language(channel).to_owned()))
    } else if channel == protocol::TRADE_CHANNEL && session.joined(channel) {
        Some(Audience::Trade)
    } else {
        None
    }
}

/// The `CHAT_ERROR` code that refuses `session`'s chat line `text` before anything else reads it,
/// a command included: `$ChatError_TooManyMessages` past its pace, `$ChatError_TextTooLong` over
/// `limits.chat_line` UTF-16 units ([`crate::ChatLimits`]); `None` for a line that may go on.
pub(crate) fn refusal(shared: &Shared, session: &Session, text: &str) -> Option<i32> {
    let limits = &shared.chat_limits;
    if !shared.chat_accounts.contains(session.account.id) && !session.pace_chat_line(limits) {
        debug!(session = session.id, "a chat line past the pace; refused");
        return Some(protocol::CHAT_TOO_MANY_MESSAGES);
    }
    let longest = usize::try_from(limits.line).unwrap_or(usize::MAX);
    if text.encode_utf16().nth(longest).is_some() {
        debug!(
            session = session.id,
            "a chat line over limits.chat_line; refused"
        );
        return Some(protocol::CHAT_TEXT_TOO_LONG);
    }
    None
}

/// Relays `session`'s chat line `text`, which holds no command, on `channel` to those who hear it
/// and echoes it to the speaker (module docs). Never logs the text or the channel's name.
pub(crate) async fn relay(
    shared: &Shared,
    conn: &mut Conn,
    session: &Session,
    text: &str,
    channel: &str,
) -> Result<(), ConnError> {
    if let Some(audience) = audience(session, channel)
        && session.muted(audience.mute_channel()).is_some()
    {
        debug!(session = session.id, "a muted player's chat line; refused");
        return conn
            .send(&protocol::chat_error(session.id, protocol::CHAT_MUTED))
            .await;
    }
    match spread(shared, session, text, channel).await {
        Some(echo) => conn.send(&echo).await,
        None => Ok(()),
    }
}

/// [`relay`]'s line to those who hear it; returns the speaker's copy, `None` for a line not
/// relayed. A line that repeats one of the speaker's last relayed within data/chat_spam.yaml's
/// `repeat.window_s` (`crate::chat_spam`) goes nowhere, and the speaker gets the system line of
/// its `repeat.answer` instead (the accounts of `admin.chat_accounts` spared).
pub(crate) async fn spread(
    shared: &Shared,
    session: &Session,
    text: &str,
    channel: &str,
) -> Option<RawMessage> {
    if text.trim().is_empty() {
        debug!("an empty chat line; not relayed");
        return None;
    }
    let Some(audience) = audience(session, channel) else {
        debug!("a chat line on a channel trvd does not relay");
        return None;
    };
    if !shared.chat_accounts.contains(session.account.id) && session.repeats_line(text) {
        debug!(session = session.id, "a chat line repeated; refused");
        let refusal = crate::chat_spam::SpamRefusal::Repeated;
        shared.telemetry.refused(&refusal);
        let answer = &crate::chat_spam::data().repeat.answer;
        return Some(protocol::keyed_system_line(session.id, answer, &[]));
    }
    let account = session.account.id;
    let speaker = shared
        .host_of(account)
        .call_world(move |_, host| {
            host.session_of_account(account)
                .and_then(|player| host.listeners(player))
        })
        .await;
    let Ok(Some(speaker)) = speaker else {
        debug!("a chat line from a player in no world; not relayed");
        return None;
    };
    let mut heard = 0;
    match &audience {
        Audience::Say | Audience::World => {
            let class = if audience == Audience::Say {
                protocol::SAY_CHANNEL
            } else {
                protocol::WORLD_CHANNEL
            };
            for account in &speaker.accounts {
                let Some(listener) = shared.registry.in_world(*account) else {
                    continue;
                };
                let name = protocol::world_channel_name(
                    class,
                    protocol::wire_world_id(listener.assignment().world.0),
                );
                if listener.post_line(protocol::player_line(
                    listener.id,
                    &speaker.name,
                    text,
                    &name,
                )) {
                    heard += 1;
                }
            }
        }
        Audience::Global(language) => {
            for listener in shared.registry.in_world_sessions() {
                if listener.id == session.id {
                    continue;
                }
                let Some(name) = listener.global_channel(language) else {
                    continue;
                };
                if listener.post_line(protocol::player_line(
                    listener.id,
                    &speaker.name,
                    text,
                    &name,
                )) {
                    heard += 1;
                }
            }
        }
        Audience::Trade => {
            let listeners = shared.registry.in_world_sessions().into_iter();
            let listeners = listeners.filter(|listener| listener.id != session.id);
            for listener in listeners.filter(|listener| listener.joined(protocol::TRADE_CHANNEL)) {
                if listener.post_line(protocol::player_line(
                    listener.id,
                    &speaker.name,
                    text,
                    protocol::TRADE_CHANNEL,
                )) {
                    heard += 1;
                }
            }
        }
        Audience::Club(club) => {
            let listeners = crate::clubs::chat_listeners(shared, session, *club)?;
            for listener in listeners {
                if listener.post_line(protocol::player_line(
                    listener.id,
                    &speaker.name,
                    text,
                    channel,
                )) {
                    heard += 1;
                }
            }
        }
    }
    debug!(
        session = session.id,
        channel = audience.name(),
        heard,
        "chat line relayed"
    );
    session.keep_line(text);
    Some(protocol::player_line(
        session.id,
        &speaker.name,
        text,
        channel,
    ))
}

/// `session`'s whisper `text` to the player online named `to` (module docs): the addressee's
/// client gets it, and this returns what the sender's gets, its copy or
/// `$ChatError_PlayerOffline`. Never logs the text or the names.
pub(crate) fn whisper(shared: &Shared, session: &Session, to: &str, text: &str) -> RawMessage {
    let named = |other: &Arc<Session>| shown_name(other).eq_ignore_ascii_case(to.trim());
    let addressee = shared.registry.in_world_sessions().into_iter().find(named);
    match addressee {
        Some(addressee) => whisper_to(session, &addressee, text),
        None => {
            debug!(session = session.id, "a whisper to nobody online");
            protocol::chat_error(session.id, protocol::CHAT_PLAYER_OFFLINE)
        }
    }
}

/// `/reply`'s whisper `text` (crate::slash): to the account whose whisper reached `session`'s
/// client last, while it is online; else `$ChatError_PlayerOffline` (ours: the wiki's "will
/// begin a new whisper" has no form trvd knows).
pub(crate) fn reply(shared: &Shared, session: &Session, text: &str) -> RawMessage {
    let addressee =
        (session.last_whisperer()).and_then(|account| shared.registry.in_world(account));
    match addressee {
        Some(addressee) => whisper_to(session, &addressee, text),
        None => {
            debug!(session = session.id, "a reply to nobody online");
            protocol::chat_error(session.id, protocol::CHAT_PLAYER_OFFLINE)
        }
    }
}

fn whisper_to(session: &Session, addressee: &Session, text: &str) -> RawMessage {
    if session.muted(MuteChannel::Whisper).is_some() {
        debug!(session = session.id, "a muted player's whisper; refused");
        return protocol::chat_error(session.id, protocol::CHAT_MUTED);
    }
    let own = shown_name(session);
    let name = shown_name(addressee);
    if addressee.id != session.id {
        // A player who ignores the whisperer is offline to it (crate::friends; WIKI the block,
        // INFERRED the answer).
        if addressee.hidden() || crate::friends::ignores(addressee, session.account.id) {
            debug!(
                session = session.id,
                "a whisper to a player marked offline or ignoring"
            );
            return protocol::chat_error(session.id, protocol::CHAT_PLAYER_OFFLINE);
        }
        if addressee.dnd() {
            debug!(
                session = session.id,
                "a whisper to a player in do-not-disturb mode"
            );
            return protocol::chat_error_about(session.id, protocol::CHAT_TARGET_DND, &name);
        }
        let line = protocol::player_line(addressee.id, &own, text, protocol::WHISPER_CHANNEL);
        if !addressee.post_line(line) {
            debug!(
                session = session.id,
                "a whisper could not be queued; dropped"
            );
        }
        addressee.whispered_by(session.account.id);
    }
    debug!(session = session.id, "whisper delivered");
    protocol::whisper_echo(session.id, &own, &name, text)
}

/// `/chatlist`'s answer for `channel` (`CHAT_CHANNEL_LIST_REQUEST`, module docs): the names of
/// the players online on it, by name, those marked offline left out but the asker; its world's
/// say and world channels hold every player of its world (ours: the official reach of say is
/// UNKNOWN). A club's channel gets `$ChatError_InvalidForChannel` (ours), one trvd does not relay
/// for the player `$ChatError_ChannelDoesNotExist`.
pub(crate) fn channel_list(shared: &Shared, session: &Session, channel: &str) -> RawMessage {
    let Some(audience) = audience(session, channel) else {
        return protocol::chat_error_about(session.id, protocol::CHAT_NO_CHANNEL, channel);
    };
    let world = session.assignment().world;
    let on = |other: &Session| match &audience {
        Audience::Say | Audience::World => other.assignment().world == world,
        Audience::Global(language) => other.global_channel(language).is_some(),
        Audience::Trade => other.joined(protocol::TRADE_CHANNEL),
        Audience::Club(_) => false,
    };
    if matches!(audience, Audience::Club(_)) {
        return protocol::chat_error(session.id, protocol::CHAT_INVALID_FOR_CHANNEL);
    }
    let online = shared.registry.in_world_sessions().into_iter();
    let shown = online.filter(|other| other.id == session.id || !other.hidden());
    let mut names: Vec<String> = shown
        .filter(|other| on(other))
        .map(|o| shown_name(&o))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    protocol::channel_list(session.id, channel, names)
}

/// `/leave`'s answer for `channel` (`NM_CHANNEL_LEFT`): a global channel or the trade channel
/// (whatever the case) the player joined is left and confirmed as a world change confirms one
/// (module docs); its world's channels and a club's get `$ChatError_InvalidForChannel` (ours), any
/// other `$ChatError_ChannelDoesNotExist`.
pub(crate) fn leave(session: &Session, channel: &str) -> RawMessage {
    let channel = if channel.eq_ignore_ascii_case(protocol::TRADE_CHANNEL) {
        protocol::TRADE_CHANNEL
    } else {
        channel
    };
    if session.leave_channel(channel) {
        debug!(session = session.id, "global chat channel left");
        return protocol::left_channel(session.id, channel);
    }
    match audience(session, channel) {
        Some(_) => protocol::chat_error(session.id, protocol::CHAT_INVALID_FOR_CHANNEL),
        None => protocol::chat_error_about(session.id, protocol::CHAT_NO_CHANNEL, channel),
    }
}

/// The name `session`'s player goes by, as `NM_USERNAME` gave it to its client.
pub(crate) fn shown_name(session: &Session) -> String {
    protocol::account_name(session.account.label.as_deref(), session.account.id.0)
}

/// Answers a `!` line of an account in `admin.chat_accounts`: carries the command out, logs its
/// name and outcome, and sends the answer as a system line on the AS connection.
pub(crate) async fn answer(
    shared: &Arc<Shared>,
    conn: &mut Conn,
    session: &Session,
    parsed: Result<Command, CommandError>,
) -> Result<(), ConnError> {
    let account = session.account.id;
    let (command, reply) = match parsed {
        Ok(command) => (command.name(), run(shared, account, command).await),
        Err(error) => (
            error.command(),
            error.reply(&shared.world_content.get().data),
        ),
    };
    info!(
        session = session.id,
        account = %account,
        command,
        outcome = reply.outcome,
        "admin chat command"
    );
    conn.send(&protocol::system_line(session.id, &reply.text))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Option<Result<Command, CommandError>> {
        super::parse(text, Data::builtin())
    }

    fn spawn(name: &str, count: usize) -> Option<Result<Command, CommandError>> {
        Some(Ok(Command::Spawn {
            mob: Data::builtin().find(name).unwrap(),
            count,
        }))
    }

    fn usage(command: &'static str) -> Option<Result<Command, CommandError>> {
        let usage = match command {
            "spawn" => SPAWN_USAGE,
            "probe" => PROBE_USAGE,
            "stamp" => STAMP_USAGE,
            "blueprints" => BLUEPRINTS_USAGE,
            "unstamp" => "Usage: !unstamp",
            "pickup" => "Usage: !pickup",
            "give" => GIVE_USAGE,
            "drop" => DROP_USAGE,
            "protection" => PROTECTION_USAGE,
            "help" => "Usage: !help",
            "where" => "Usage: !where",
            _ => "Usage: !despawn",
        };
        Some(Err(CommandError::Usage { command, usage }))
    }

    /// Each line, without regard to case: its command, its usage, an unknown command, or no
    /// command at all.
    #[test]
    fn each_line_parses_to_its_command_or_its_answer() {
        let ok = |command| Some(Ok(command));
        let prefab = |path| PrefabPath::new(path).unwrap();
        let give = |path, count| {
            ok(Command::Give {
                prefab: prefab(path),
                count,
            })
        };
        let drop = |path, count| {
            ok(Command::Drop {
                prefab: prefab(path),
                count,
            })
        };
        let probe = |kind, hi, light| ok(Command::Probe { kind, hi, light });
        let stamp = |name: &str, rotation| {
            let name = name.to_owned();
            ok(Command::Stamp { name, rotation })
        };
        let max = format!("!give item/zq {}", libretrv_admin::GRANT_MAX);
        let rows = [
            (
                "!give placeable/block/primal/yellow",
                give("placeable/block/primal/yellow", 1),
            ),
            ("!GIVE item/zq_potion 40", give("item/zq_potion", 40)),
            (&max, give("item/zq", libretrv_admin::GRANT_MAX)),
            ("!drop equipment/zq_hat 2", drop("equipment/zq_hat", 2)),
            ("!Drop item/zq", drop("item/zq", 1)),
            ("!help", ok(Command::Help)),
            ("!WHERE", ok(Command::Where)),
            ("!despawn  ", ok(Command::Despawn)),
            ("!spawn fae", spawn("fae", 1)),
            ("!Spawn  Tortoise_Small   5", spawn("tortoise_small", 5)),
            ("!spawn trex 3\n", spawn("trex", 3)),
            ("!pvp", ok(Command::Pvp(None))),
            ("!PvP On", ok(Command::Pvp(Some(true)))),
            ("!protection", ok(Command::Protection(None))),
            ("!Protection OFF", ok(Command::Protection(Some(false)))),
            ("!protection on", ok(Command::Protection(Some(true)))),
            ("!probe 2 1 0", probe(2, 1, 0)),
            ("!PROBE 24 65535 15", probe(24, 65_535, 15)),
            ("!stamp e_f_castle_01", stamp("e_f_castle_01", None)),
            (
                "!STAMP  E_F_Castle_01  90",
                stamp("E_F_Castle_01", Some(QuarterTurn::R90)),
            ),
            (
                "!stamp v1.2-tower 270",
                stamp("v1.2-tower", Some(QuarterTurn::R270)),
            ),
            ("!stamp hut 0", stamp("hut", Some(QuarterTurn::R0))),
            ("!stamp hut 180", stamp("hut", Some(QuarterTurn::R180))),
            ("!unstamp", ok(Command::Unstamp)),
            ("!PickUp", ok(Command::Pickup)),
            (
                "!blueprints E_F_",
                ok(Command::Blueprints {
                    prefix: "E_F_".to_owned(),
                }),
            ),
            (
                "!spawn Nobody 2",
                Some(Err(CommandError::UnknownName("nobody".to_owned()))),
            ),
            ("!protect on", Some(Err(CommandError::Unknown))),
        ];
        for (line, command) in rows {
            assert_eq!(parse(line), command, "{line:?}");
        }
        for line in ["!", "! help", "!helpme", "!spawnx fae", "!\u{1b}[31m"] {
            assert_eq!(parse(line), Some(Err(CommandError::Unknown)), "{line:?}");
        }
        for line in ["hello", "", " !help", "help!", "¡help"] {
            assert_eq!(parse(line), None, "{line:?}");
        }
        let long_spawn = format!("!spawn {}", "a".repeat(MAX_NAME + 1));
        let long_stamp = format!("!stamp {}", "a".repeat(MAX_BLUEPRINT_NAME + 1));
        for (command, line) in [
            ("give", "!give"),
            ("give", "!give item/zq 0"),
            ("give", "!give item/zq -1"),
            ("give", "!give item/zq many"),
            ("give", "!give item/zq 1000001"),
            ("give", "!give ../item 1"),
            ("give", "!give item/zq 1 2"),
            ("drop", "!drop"),
            ("drop", "!drop item/zq 0"),
            ("drop", "!drop ../item"),
            ("drop", "!drop item/zq 1 2"),
            ("protection", "!protection maybe"),
            ("protection", "!protection on off"),
            ("help", "!help me"),
            ("where", "!where now"),
            ("despawn", "!despawn all"),
            ("spawn", "!spawn"),
            ("spawn", "!spawn fae 0"),
            ("spawn", "!spawn fae 6"),
            ("spawn", "!spawn fae -1"),
            ("spawn", "!spawn fae two"),
            ("spawn", "!spawn fae 1 2"),
            ("spawn", "!spawn np/c"),
            ("spawn", "!spawn fäe"),
            ("spawn", &long_spawn),
            ("probe", "!probe"),
            ("probe", "!probe 1 2"),
            ("probe", "!probe 1 2 3 4"),
            ("probe", "!probe -1 0 0"),
            ("probe", "!probe 1 65536 0"),
            ("probe", "!probe a b c"),
            ("stamp", "!stamp"),
            ("stamp", "!stamp hut 45"),
            ("stamp", "!stamp hut -90"),
            ("stamp", "!stamp hut 360"),
            ("stamp", "!stamp hut ninety"),
            ("stamp", "!stamp hut 90 1"),
            ("stamp", "!stamp ../hut"),
            ("stamp", "!stamp blue/prints"),
            ("stamp", "!stamp hüt"),
            ("stamp", &long_stamp),
            ("unstamp", "!unstamp now"),
            ("pickup", "!pickup all"),
            ("blueprints", "!blueprints"),
            ("blueprints", "!blueprints a b"),
            ("blueprints", "!blueprints a*"),
        ] {
            assert_eq!(parse(line), usage(command), "{line:?}");
        }
        let stamp = |name: &str| Command::Stamp {
            name: name.to_owned(),
            rotation: None,
        };
        let blueprints = Command::Blueprints {
            prefix: String::new(),
        };
        for (command, name) in [
            (Command::Protection(None), "protection"),
            (
                Command::Probe {
                    kind: 0,
                    hi: 0,
                    light: 0,
                },
                "probe",
            ),
            (Command::Pickup, "pickup"),
            (stamp(""), "stamp"),
            (Command::Unstamp, "unstamp"),
            (blueprints, "blueprints"),
        ] {
            assert_eq!(command.name(), name);
        }
    }

    #[test]
    fn errors_are_logged_by_command_name_only() {
        assert_eq!(CommandError::Unknown.command(), "unknown");
        let Some(Err(error)) = parse("!spawn nobody") else {
            panic!("an unknown name");
        };
        assert_eq!(error.command(), "spawn");
        let reply = error.reply(Data::builtin());
        assert_eq!(reply.outcome, "unknown name");
        assert!(reply.text.contains("nobody"), "{}", reply.text);
        assert!(
            reply
                .text
                .contains("fae, spider, tortoise, tortoise_small, hoppet, howlug, trex"),
            "{}",
            reply.text
        );
        let reply = CommandError::Unknown.reply(Data::builtin());
        assert_eq!(reply.text, "Unknown command; !help lists them.");
    }

    #[test]
    fn only_the_listed_accounts_give_commands() {
        let admins = ChatAccounts::new([AccountId(3), AccountId(1)]);
        assert!(!admins.is_empty());
        assert_eq!(
            admins.ids().collect::<Vec<_>>(),
            [AccountId(1), AccountId(3)]
        );
        assert_eq!(
            admins.command(AccountId(3), "!where", Data::builtin()),
            Some(Ok(Command::Where))
        );
        assert_eq!(
            admins.command(AccountId(1), "!nonsense", Data::builtin()),
            Some(Err(CommandError::Unknown))
        );
        assert_eq!(admins.command(AccountId(1), "hello", Data::builtin()), None);
        // Anyone else's `!` lines are chat like any other, unknown commands included.
        for line in ["!where", "!spawn fae 5", "!nonsense"] {
            assert_eq!(
                admins.command(AccountId(2), line, Data::builtin()),
                None,
                "{line}"
            );
        }
        // Empty: commands are off.
        let off = ChatAccounts::default();
        assert!(off.is_empty());
        assert_eq!(off.command(AccountId(1), "!help", Data::builtin()), None);
    }

    #[test]
    fn stamp_replies_name_what_happened() {
        let stamped = Stamped {
            origin: [100, 85, 66],
            rotation: QuarterTurn::R90,
            changed: 38_000,
            unchanged: 0,
            refused: 12,
            skipped: 0,
            unmapped: 0,
            objects: 5,
            objects_left: 3,
            players: 2,
        };
        assert_eq!(
            stamped_text("e_f_castle_01", &stamped),
            "Stamped e_f_castle_01 at 100, 85, 66, turned 90: 38000 blocks placed, 12 refused \
             (protected, outside the world or in a cornerstone), 5 objects placed, 3 objects not \
             placed (refused, on a taken cell or without a prefab); shown to 2 player(s). \
             !unstamp takes it back."
        );
        let reply = stamp_refused("big", &StampRefusal::TooLarge { voxels: 70_000 });
        assert_eq!(reply.outcome, "too large");
        assert!(reply.text.contains("70000") && reply.text.contains("65536"));
        let reply = blueprint_unavailable("nope", &BlueprintError::NotFound);
        assert_eq!(
            reply.text,
            "No blueprint is called nope; !blueprints <prefix> lists the names."
        );
        let reply = blueprint_unavailable("x", &BlueprintError::Unavailable("secret".into()));
        assert!(
            !reply.text.contains("secret"),
            "the reason stays in the log"
        );
    }

    #[test]
    fn the_help_lists_every_command_and_name() {
        let help = help_text(Data::builtin());
        for word in [
            "!help",
            "!where",
            "!spawn <name> [count 1-5]",
            "!despawn",
            "!pvp [on|off]",
            "!protection [on|off]",
            "!probe <kind> <hi> <light>",
            "!stamp <blueprint> [0|90|180|270]",
            "!unstamp",
            "!blueprints <prefix>",
            "!pickup",
            "!floor <1-6>",
            "!dungeon [kit] [normal|hard|ultra]",
            "!arrival [list|drop <kit>]",
        ] {
            assert!(help.contains(word), "{help}");
        }
        for (_, mob) in Data::builtin().roster() {
            assert!(help.contains(&mob.name), "{help}");
        }
    }
}
