//! The trvctl command line, defined with clap. The doc comments here are the `--help` text.

use std::ffi::OsStr;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::str::FromStr;

use clap::builder::TypedValueParser;
use clap::error::ErrorKind;
use clap::{Parser, Subcommand, ValueEnum};
use libretrv_admin::{
    AUDIT_TAIL_MAX, AccountRef, AreaId, CLASS_LEVEL_MAX, ChatChannel, ChatText, ClassName,
    CollectableKey, CollectionKindName, ContainerName, DEFAULT_SOCKET_PATH, DisplayName, Emote,
    EntityRef, GARDEN_AGE_MAX, GEAR_LEVEL_MAX, GEM_LEVEL_MAX, GEM_TIER_MAX, GRANT_MAX, GearType,
    GlyphAccountId, ITEM_SEARCH_MAX, InvalidValue, ItemQuery, ItemSearchKind, MASTERY_GRANT_MAX,
    MASTERY_LEVEL_MAX, MergeMode, MobName, PUPPET_SPAWN_MAX, PendingToken, PrefabPath,
    PuppetAction, StatGiven, StyleName, TelemetryWindow, TowerDifficulty, WALLET_GRANT_MAX,
    WorldKind, WorldName, WorldRef, XP_GRANT_MAX, parse_rarity,
};
use libretrv_admin::{BENCH_MINUTES_MAX, BENCH_PLAYERS_MAX, BENCH_SECONDS_MAX, BenchActivity};

/// The help's word on ITEM, for the top level and each command that takes an item.
macro_rules! item_help {
    () => {
        "\
ITEM is an item's prefab path below prefabs/ without the extension (placeable/block/primal/yellow),
taken as it is, or else words of its name or prefab, quoted if more than one ('party hat',
hat_party), matched without regard to case: one match is taken at once, as is the one exact match
(the whole name or prefab); several exact matches, or else up to 30 matches, give a numbered list
to choose from on a terminal, and are an error that lists them otherwise. `item find` shows what
words match."
    };
}

/// The help's word on the gear and gem grants.
macro_rules! grants_help {
    () => {
        "\
GRANTS of gear and gems take what is given and roll the rest by the game's rules, which trvd
checks what is given against, saying why when it refuses. A piece: its rarity (a loot piece's;
any other piece exists at its own), its level 0 to 5, its stats and, for a random piece, its style
(from the loot pool of its type; a piece named keeps its own look unless --style). Its stats: the
primary first, light second from Crystal on, then the secondary stats, as many as the rarity
drops with (0 Common, 1 Uncommon and Rare, 2 Epic to Crystal, 3 Mystic; 1 a ring) or up to 3 when
more are given, each from its type's groups. A gem: its element, size, ability and tier, its
level, and its tier's number of stats, drawn by weight from those its prefab names. STAT is NAME
or NAME=AMOUNT, the amount within the stat's range at that rarity and level (for gear where the
captures show the official value, Common to Shadow 2 and Radiant up, only that value at that
level; else trvd's ranges; the install's for gems): physical_damage, magic_damage, maximum_health,
maximum_health_percent (0.2 is 20 %), health_regen, energy_regen, stability, critical_hit,
movement_speed, jump, magic_find, lasermancy, attack_speed, critical_damage, light; also
physical, magic, health, health_percent, crit, crit_damage."
    };
}

const AFTER_HELP: &str = concat!(
    "\
ACCOUNT is a local account id (3, or '#3' quoted for the shell) or, failing that, the account's
display name (matched without regard to case; quote it if it has spaces), WORLD a world id or name,
PUPPET a puppet id from `puppet add` or `puppet list`, CONTAINER one of bag, build, class, currency,
geode, discovery, modules, gems, chest1 to chest6, deleted, overflow.

",
    item_help!(),
    "

",
    grants_help!(),
    "

A moderator connects to the moderator socket (admin.mod_socket, --socket /run/trvd/mod.sock or
TRVD_ADMIN_SOCK), which serves the moderation verbs alone; `trvctl whoami` lists them.

Exit codes: 0 success, 1 RPC error or import apply not confirmed, 2 usage error,
3 cannot connect to trvd."
);

/// The help of the commands that take an item.
const ITEM_HELP: &str = item_help!();

/// The help of the gear and gem grants.
const GRANT_HELP: &str = concat!(item_help!(), "\n\n", grants_help!());

/// LibreTRV admin CLI for trvd: account allow-list, profile re-import, worlds, protected areas, test
/// puppets and the audit log.
#[derive(Debug, Parser)]
#[command(name = "trvctl", version = concat!(env!("CARGO_PKG_VERSION"), " (LibreTRV)"), after_help = AFTER_HELP)]
pub struct Cli {
    /// trvd's admin socket.
    #[arg(
        long,
        global = true,
        env = "TRVD_ADMIN_SOCK",
        default_value = DEFAULT_SOCKET_PATH,
        value_name = "PATH"
    )]
    pub socket: PathBuf,

    /// Print raw JSON results instead of tables.
    #[arg(long, global = true)]
    pub json: bool,

    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// Command groups.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show trvd's version, uptime, roles and connected players.
    Status,
    /// Show this socket's role (admin or moderator) and the methods it serves.
    Whoami,
    /// Run a `!` chat command line as an online player, as its admin would in chat
    /// (`!drop`, `!probe`, `!stamp`, `!unstamp`, `!pickup`, `!blueprints` ...).
    Command {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The line, `!` first, quoted.
        #[arg(value_parser = quiet::<ChatText>())]
        line: ChatText,
    },
    /// Show trvd's measurements of its own work.
    #[command(subcommand)]
    Server(ServerCommand),
    /// Show the bytes each player's connections moved on the wire, their round trips and
    /// resends, the totals and the budget (network.budget) with its projection; it only reads.
    Net,
    /// Read trvd's telemetry: the client calls it left unanswered, its potential issues and
    /// what players use, over a window; it only reads.
    #[command(subcommand)]
    Telemetry(TelemetryCommand),
    /// Manage the account allow-list.
    #[command(subcommand)]
    Account(AccountCommand),
    /// Moderation: bans, chat mutes and kicks, an account's history, the spam reports players
    /// filed.
    #[command(subcommand)]
    Mod(ModCommand),
    /// trvd's own accounts (auth.mode libre): the sign-up switch, live tickets, issuing and
    /// revoking them.
    #[command(subcommand)]
    Auth(AuthCommand),
    /// Invite codes for sign-up (auth.mode libre): make, list, revoke.
    #[command(subcommand)]
    Invite(InviteCommand),
    /// Redeem codes: each drops a claim in the Claims window of every player who types
    /// `/redeem CODE`, once a player: make, list, revoke.
    #[command(subcommand)]
    Redeem(RedeemCommand),
    /// Inspect and re-run the one-time profile import (admin only).
    #[command(subcommand)]
    Import(ImportCommand),
    /// Manage worlds and their protected areas.
    #[command(subcommand)]
    World(WorldCommand),
    /// Run puppets: players trvd runs itself, for tests (in memory only).
    #[command(subcommand)]
    Puppet(PuppetCommand),
    /// Load-test a world of the running trvd with players trvd plays itself: how many it bears.
    #[command(subcommand)]
    Bench(BenchCommand),
    /// Give, take and list a player's items (a player in a world sees a change at once).
    #[command(subcommand)]
    Item(ItemCommand),
    /// Give a player gear.
    #[command(subcommand)]
    Gear(GearCommand),
    /// Give a player gems.
    #[command(subcommand)]
    Gem(GemCommand),
    /// Give a player's class experience (a player in a world sees it as a kill's).
    #[command(subcommand)]
    Xp(XpCommand),
    /// Set a player's class level (a player in a world sees it as a level up, or the level go
    /// down).
    #[command(subcommand)]
    Level(LevelCommand),
    /// Give a player's class another class it owns as its subclass, or none (a player in a world
    /// sees it at once).
    #[command(subcommand)]
    Subclass(SubclassCommand),
    /// Show a player's progression systems (the star chart is `standard`), or unlock, upgrade or
    /// clear one node of one (a player in a world sees it at once).
    #[command(subcommand)]
    Progression(ProgressionCommand),
    /// Give a player TRV mastery experience or set its mastery level (a player in a world sees
    /// it at once, its power rank with it).
    #[command(subcommand)]
    Mastery(MasteryCommand),
    /// Give a player credits or cubits, or take them back (a player in a world sees the store's
    /// balance change at once).
    #[command(subcommand)]
    Wallet(WalletCommand),
    /// Give a player a store product, packs and products no tab lists included (a player in a
    /// world sees it at once).
    #[command(subcommand)]
    Store(StoreCommand),
    /// Give or take away a player's collectables (mounts, wings, styles, ...), or unlock and
    /// lock its recipes, or list what it owns. A player owns what the game gives every player
    /// and what it earned, or every one while `account collections` has its test switch on. A
    /// player in a world sees its collections, bar and power rank change at once.
    #[command(subcommand)]
    Collection(CollectionCommand),
    /// Put a build into a player's cornerstone slot.
    #[command(subcommand)]
    Cornerstone(CornerstoneCommand),
    /// List a player's Claims window, or give it a claim that waits there.
    #[command(subcommand)]
    Claims(ClaimsCommand),
    /// Kill the mobs near a player, as its hits would (a dungeon's boss clears its dungeon).
    #[command(subcommand)]
    Mob(MobCommand),
    /// Show or set a player's counters (kills, deaths, blocks, boxes, ...).
    #[command(subcommand)]
    Metrics(MetricsCommand),
    /// List a player's badges: the tiers paid and the next goal of each group.
    #[command(subcommand)]
    Badges(BadgesCommand),
    /// List, give or take a player's titles and name colours.
    #[command(subcommand)]
    Titles(TitlesCommand),
    /// Show a player's adventures, give one, or complete one it holds.
    #[command(subcommand)]
    Adventures(AdventuresCommand),
    /// Show a player's golden thread (the Qubesly quests), set it past a step, or give it back.
    #[command(subcommand, name = "goldenthread")]
    GoldenThread(GoldenThreadCommand),
    /// Show a leaderboard, or clear its scores of this period.
    #[command(subcommand)]
    Boards(BoardsCommand),
    /// Show or set a player's Star Bar.
    #[command(subcommand)]
    Daily(DailyCommand),
    /// Show or set a player's tome bars.
    #[command(subcommand)]
    Tome(TomeCommand),
    /// Show or set a player's rested pool, its burst of Experience Gain (xp.rested).
    #[command(subcommand)]
    Rested(RestedCommand),
    /// Show, start or stop the hourly challenge.
    #[command(subcommand)]
    Challenge(ChallengeCommand),
    /// Open a PvP match, or show the matches on now.
    #[command(subcommand)]
    Pvp(PvpCommand),
    /// Count a player's plants, or make them grow.
    #[command(subcommand)]
    Garden(GardenCommand),
    /// Set a player's crafting skill.
    #[command(subcommand)]
    Crafting(CraftingCommand),
    /// List, show or disband clubs; list, restore or purge disbanded ones.
    #[command(subcommand)]
    Club(ClubCommand),
    /// List the trades running at trading posts, or the finished ones.
    #[command(subcommand)]
    Trade(TradeCommand),
    /// Show an account's newest item and currency moves, newest first: each item's rise or fall
    /// as a write stored it (a world's save, a trade, the Marketplace, the store, a claim, a
    /// restore), and each balance change. It only reads.
    Economy {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Only this item's moves.
        #[arg(long, value_name = "PREFAB", value_parser = quiet::<PrefabPath>())]
        item: Option<PrefabPath>,
        /// How many of each kind (1 to 1000; 50 without it).
        #[arg(long, value_name = "N")]
        limit: Option<u32>,
    },
    /// List the Marketplace's listings, or cancel one.
    #[command(subcommand)]
    Market(MarketCommand),
    /// Read the audit log.
    #[command(subcommand)]
    Audit(AuditCommand),
}

/// `server` verbs.
#[derive(Debug, Subcommand)]
pub enum ServerCommand {
    /// Show how busy the world thread was since trvd started, and on what; it only reads.
    Metrics,
    /// Read trvd.yaml and the data files of world.data_dir again. The keys that may change live
    /// take effect (access.allowed_cidrs, admin.chat_accounts, store.item_log_days,
    /// world.chaos_forge_event, world.data_dir). The others are listed as taking a restart. The
    /// worlds made from now on run with the new data, and a patched client build is let in.
    Reload,
    /// Show the maintenance lock, the message of the day, a shutdown counting down and the open
    /// spam reports; it only reads.
    State,
    /// Put a line in every player's chat, or in one world's.
    Say {
        /// The line, quoted.
        #[arg(value_parser = quiet::<ChatText>())]
        text: ChatText,
        /// Only this world's players (id or name).
        #[arg(long)]
        world: Option<WorldRef>,
    },
    /// Set the message of the day, the line every player reads at login, or clear it.
    Motd {
        /// The line, quoted; leave it out with --clear.
        #[arg(value_parser = quiet::<ChatText>(), required_unless_present = "clear")]
        text: Option<ChatText>,
        /// Clear it.
        #[arg(long, conflicts_with = "text")]
        clear: bool,
    },
    /// Allow logins only for staff (privilege 400 or more) and admin.chat_accounts; everyone else
    /// is told the servers are locked. The lock survives a restart, and players already online
    /// stay.
    Lock,
    /// Open logins again.
    Unlock,
    /// Count down to a stop with the official lines in chat (4 h, 2 h, 1 h, 30, 15, 10, 5, 3, 2
    /// and 1 min, 30 and 15 s), lock logins at the last minute, then stop trvd. Requires --yes,
    /// but for --cancel.
    Shutdown {
        /// Seconds until the stop, 0 to 86400.
        #[arg(long = "in", value_name = "SECONDS", default_value_t = libretrv_admin::SHUTDOWN_SECONDS_DEFAULT)]
        seconds: u32,
        /// Exit with status 75, so that systemd's Restart=on-failure starts trvd again.
        #[arg(long)]
        restart: bool,
        /// Call a countdown off instead.
        #[arg(long, conflicts_with_all = ["restart", "yes"])]
        cancel: bool,
        /// Confirm the shutdown.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Write a checked copy of the database while trvd runs, keeping the newest store.backup_keep
    /// (docs/runbooks/backups.md restores one).
    Backup,
}

/// `mod` verbs.
#[derive(Debug, Subcommand)]
pub enum ModCommand {
    /// Keep an account from logging in, for good or for some minutes; a player online leaves at
    /// once and the client shows the official "Your account has been banned" text.
    Ban {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Why (admins only), quoted.
        #[arg(long)]
        reason: String,
        /// Minutes it lasts; for good without.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(libretrv_admin::SANCTION_MINUTES_MAX)))]
        minutes: Option<u32>,
    },
    /// Lift an account's bans.
    Unban {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Keep a player from speaking in chat, every kind or one, for good or for some minutes; it
    /// still reads chat.
    Mute {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Why, quoted.
        #[arg(long)]
        reason: String,
        /// Minutes it lasts; for good without.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(libretrv_admin::SANCTION_MINUTES_MAX)))]
        minutes: Option<u32>,
        /// The one kind of chat it covers; every kind without.
        #[arg(long, value_enum)]
        channel: Option<MuteChannelArg>,
    },
    /// Lift an account's chat mutes.
    Unmute {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Show an account's bans, mutes and kicks, newest first, and the spam reports against it.
    History {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Tell a player online a line, then log it off (or send it to the hub with --hub); it may
    /// come back at once.
    Kick {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Send it to the hub instead.
        #[arg(long)]
        hub: bool,
        /// The line; the official "You have been kicked from world" without.
        #[arg(long, value_parser = quiet::<ChatText>())]
        line: Option<ChatText>,
    },
    /// List the spam reports players filed, open ones (or all), newest first.
    Reports {
        /// Resolved ones too.
        #[arg(long)]
        all: bool,
    },
    /// Close a spam report with what came of it.
    Resolve {
        /// The report's id.
        id: u64,
        /// What came of it, quoted.
        #[arg(long)]
        outcome: String,
    },
    /// Stop an account from trading at trading posts and in the Marketplace, permanently or for
    /// some minutes. The player sees "your account has been blocked from trading".
    TradeBlock {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Why, quoted.
        #[arg(long)]
        reason: String,
        /// Minutes it lasts; for good without.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(libretrv_admin::SANCTION_MINUTES_MAX)))]
        minutes: Option<u32>,
    },
    /// Lift an account's trade blocks.
    TradeUnblock {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Show what moderation knows of an account: last login, sanctions, reports, notes and the
    /// accounts that logged in from one of its addresses (alts).
    Record {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Write a note on an account, for the other admins and moderators.
    Note {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The note, quoted.
        text: String,
    },
    /// Refuse every connection from an address or network (admins), or from each address an
    /// account logged in from; players online from one are logged off.
    Deny {
        /// An address or a network (`192.0.2.7`, `192.0.2.0/24`).
        #[arg(long, conflicts_with = "account", required_unless_present = "account")]
        network: Option<String>,
        /// Every address this account logged in from (local id or display name).
        #[arg(long, value_parser = quiet::<AccountRef>())]
        account: Option<AccountRef>,
        /// Why, quoted.
        #[arg(long)]
        reason: String,
        /// Minutes it lasts; for good without.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(libretrv_admin::SANCTION_MINUTES_MAX)))]
        minutes: Option<u32>,
    },
    /// Lift an address ban.
    Undeny {
        /// The ban's id (`mod denied`).
        id: u64,
    },
    /// List the address bans in force (or all).
    Denied {
        /// Lifted and ended ones too.
        #[arg(long)]
        all: bool,
    },
}

/// A kind of chat a mute covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MuteChannelArg {
    /// The say channel.
    Say,
    /// The world channel.
    World,
    /// Global channels.
    Global,
    /// Club channels.
    Club,
    Whisper,
}

/// `item` verbs.
#[derive(Debug, Subcommand)]
pub enum ItemCommand {
    /// Give a player items, into the container their category names, all or nothing.
    #[command(after_help = ITEM_HELP)]
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The item: its prefab, or words of its name (see ITEM below).
        #[arg(value_name = "ITEM", value_parser = quiet::<ItemQuery>())]
        item: ItemQuery,
        /// How many.
        #[arg(
            default_value_t = 1,
            value_parser = clap::value_parser!(u32).range(1..=i64::from(GRANT_MAX))
        )]
        count: u32,
    },
    /// Take items from a slot of a player's for good.
    Remove {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        #[arg(value_parser = quiet::<ContainerName>())]
        container: ContainerName,
        /// The slot, from 0.
        slot: u32,
        /// How many; the whole stack without it.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        count: Option<u32>,
    },
    /// List what a player holds.
    List {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// List the items words of a name or prefab match, exact ones first.
    #[command(after_help = ITEM_HELP)]
    Find {
        /// The words, quoted if more than one.
        #[arg(value_name = "WORDS", value_parser = quiet::<ItemQuery>())]
        query: ItemQuery,
        /// Only items of this kind.
        #[arg(long, value_enum, default_value_t = ItemKindArg::Any)]
        kind: ItemKindArg,
        /// At most this many.
        #[arg(
            long,
            value_name = "N",
            default_value_t = 50,
            value_parser = clap::value_parser!(u32).range(1..=i64::from(ITEM_SEARCH_MAX))
        )]
        limit: u32,
    },
}

/// The kinds of items `item find` looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ItemKindArg {
    /// Every item.
    Any,
    /// Gear `gear grant` rolls.
    Gear,
    Gem,
    /// What a player equips.
    Equipment,
    /// What a player's bags hold, which `item grant` gives.
    Holdable,
}

impl From<ItemKindArg> for ItemSearchKind {
    fn from(kind: ItemKindArg) -> Self {
        match kind {
            ItemKindArg::Any => Self::Any,
            ItemKindArg::Gear => Self::Gear,
            ItemKindArg::Gem => Self::Gem,
            ItemKindArg::Equipment => Self::Equipment,
            ItemKindArg::Holdable => Self::Holdable,
        }
    }
}

/// `xp` verbs.
#[derive(Debug, Subcommand)]
pub enum XpCommand {
    /// Give a class experience, its levels gained as a kill's are, none kept past level 30.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// How much experience.
        #[arg(value_parser = clap::value_parser!(u32).range(1..=i64::from(XP_GRANT_MAX)))]
        amount: u32,
        /// The class, by its file stem (knight, gunslinger, ...); the active class without it.
        #[arg(long, value_name = "NAME", value_parser = quiet::<ClassName>())]
        class: Option<ClassName>,
    },
}

/// `level` verbs.
#[derive(Debug, Subcommand)]
pub enum LevelCommand {
    /// Set a class to a level, up or down, with no experience into it.
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The level, 1 to 30.
        #[arg(value_parser = clap::value_parser!(u32).range(1..=i64::from(CLASS_LEVEL_MAX)))]
        level: u32,
        /// The class, by its file stem (knight, gunslinger, ...); the active class without it.
        #[arg(long, value_name = "NAME", value_parser = quiet::<ClassName>())]
        class: Option<ClassName>,
    },
}

/// `subclass` verbs.
#[derive(Debug, Subcommand)]
pub enum SubclassCommand {
    /// Set a class's subclass, `none` to clear it; both classes must be owned, nothing is paid.
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The class, by its file stem (knight, gunslinger, ...).
        #[arg(value_parser = quiet::<ClassName>())]
        class: ClassName,
        /// The subclass, by its file stem, or `none`.
        #[arg(value_parser = quiet::<ClassName>())]
        subclass: ClassName,
    },
}

/// `progression` verbs.
#[derive(Debug, Subcommand)]
pub enum ProgressionCommand {
    /// A player's statuses: each system's upgrades held, nodes unlocked and claims paid.
    Show {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Unlock, upgrade or clear one node of a system trvd serves; nothing is taken, given
    /// back or paid, and a status is made with its roots first.
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The system (`standard`, the star chart).
        system: String,
        /// The node's id (`gl.pve.b.0`).
        node: String,
        /// What to do with it.
        action: ProgressionVerb,
    },
}

/// What `progression set` does with its node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProgressionVerb {
    /// Unlocked, as its keys would unlock it.
    Unlock,
    /// Upgraded, as a sphere would light it, its effects worn; no gate is asked.
    Upgrade,
    /// Neither, with the upgrades held under it; a creation root is refused.
    Clear,
}

impl From<ProgressionVerb> for libretrv_admin::ProgressionAction {
    fn from(verb: ProgressionVerb) -> Self {
        match verb {
            ProgressionVerb::Unlock => Self::Unlock,
            ProgressionVerb::Upgrade => Self::Upgrade,
            ProgressionVerb::Clear => Self::Clear,
        }
    }
}

/// `collection` verbs.
#[derive(Debug, Subcommand)]
pub enum CollectionCommand {
    /// Give a collectable, or with --kind alone every one of the kind.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The collectable: its prefab path below prefabs/ (collections/mount/...), a style's
        /// blueprint name, whole or short (`equipment_helm_neon_ninja_lunar` for
        /// `equipment_helm_neon_ninja_lunar[Thelgmo].blueprint`), or a skin's stem.
        #[arg(value_parser = quiet::<CollectableKey>())]
        prefab: Option<CollectableKey>,
        /// The kind: every collectable of it without PREFAB.
        #[arg(long, value_name = "KIND", value_parser = quiet::<CollectionKindName>())]
        kind: Option<CollectionKindName>,
    },
    /// Take a collectable away, or with --kind alone every one of the kind; one on the bar leaves
    /// its slot empty.
    Remove {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The collectable, as grant names it.
        #[arg(value_parser = quiet::<CollectableKey>())]
        prefab: Option<CollectableKey>,
        /// The kind: every collectable of it without PREFAB.
        #[arg(long, value_name = "KIND", value_parser = quiet::<CollectionKindName>())]
        kind: Option<CollectionKindName>,
    },
    /// What the player owns of each kind, or of one.
    List {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        #[arg(long, value_name = "KIND", value_parser = quiet::<CollectionKindName>())]
        kind: Option<CollectionKindName>,
    },
}

/// `cornerstone` verbs.
#[derive(Debug, Subcommand)]
pub enum CornerstoneCommand {
    /// Save a trv-cornerstone/1 file  as a new revision of a player's
    /// slot, which is built the next time the slot is claimed. Refused while that slot's
    /// cornerstone is placed in a world. trvctl reads the file and sends its text.
    Import {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        file: PathBuf,
        /// The slot, 0 to 3; the player's selected slot without it.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(0..=3))]
        slot: Option<u8>,
    },
}

/// `mob` verbs.
#[derive(Debug, Subcommand)]
pub enum MobCommand {
    /// Kill the live mobs near a player, or a dungeon's bosses alone, each as a hit of the
    /// player's would: its kill, its loot and a boss's dungeon cleared, as in play.
    Kill {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// How near the player, in blocks [default: 32].
        #[arg(long)]
        reach: Option<f32>,
        /// A dungeon's bosses alone.
        #[arg(long)]
        bosses: bool,
    },
}

/// `claims` verbs.
#[derive(Debug, Subcommand)]
pub enum ClaimsCommand {
    /// A player's claims: each its template's key, state and times, nothing of what it holds.
    List {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Give a player a claim that waits in its Claims window: a template's, or an item's.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The template's key (`tome_flux`), when not `--item`.
        #[arg(required_unless_present = "item", conflicts_with = "item")]
        key: Option<String>,
        /// The item of the claim.
        #[arg(long, value_name = "PREFAB", value_parser = quiet::<PrefabPath>())]
        item: Option<PrefabPath>,
        /// How many of the item.
        #[arg(long, value_name = "N", requires = "item")]
        count: Option<u32>,
        /// Its text, the end of an `$AdHocClaim_` text (`GiftFromTrove` without it).
        #[arg(long, requires = "item")]
        text: Option<String>,
    },
    /// Give every allowed account one claim of up to 10 stacks, which waits in its Claims window
    /// until it expires: those in a world see it at once, the others at their next login.
    /// Requires --yes.
    GrantAll {
        /// Each stack, PREFAB or PREFAB:COUNT.
        #[arg(required = true, value_name = "PREFAB[:COUNT]")]
        items: Vec<String>,
        /// Its text, the end of an `$AdHocClaim_` text (`GiftFromOperationsTeam` without it).
        #[arg(long)]
        text: Option<String>,
        /// The days it waits (1 to 365; 14 without it).
        #[arg(long, value_name = "DAYS")]
        days: Option<u32>,
        /// Confirm the gift.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// `metrics` verbs.
#[derive(Debug, Subcommand)]
pub enum MetricsCommand {
    /// A player's counters that are not 0, by name, as of now.
    Show {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Set one of a player's counters, shown at once in a world.
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The counter's name, such as BoxesOpened or DragonSouls4, or its number.
        metric: String,
        value: i64,
    },
}

/// `badges` verbs.
#[derive(Debug, Subcommand)]
pub enum BadgesCommand {
    /// A player's badge groups: the highest tier paid, any waiting in Claims, and the next goal.
    List {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Pay a player a group's next badge tier as play would; any other is refused.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The badge group, such as boxesopened_badge.
        group: String,
        /// The tier's rank, 0 Bronze to 6 Trovium.
        rank: i64,
    },
}

/// `titles` verbs.
#[derive(Debug, Subcommand)]
pub enum TitlesCommand {
    /// A player's titles, where each is worn, and its name colours with their expiry.
    List {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Give a player a title of the world's TitleService (or all), a name colour, or both.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The title's id, such as metric_enemykills_1, or all.
        #[arg(long)]
        title: Option<String>,
        /// A name colour, 1 Loyalty to 9 FishyBlue.
        #[arg(long)]
        colour: Option<i64>,
        /// How many days the name colour lasts (7 when not given).
        #[arg(long)]
        days: Option<u32>,
        /// Take the title and the colour instead.
        #[arg(long)]
        remove: bool,
    },
}

/// `adventures` verbs.
#[derive(Debug, Subcommand)]
pub enum AdventuresCommand {
    /// A player's adventures: those held with their progress, those done, today's counts.
    Show {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Give a player in a world an adventure as its giver would, under the client's limits.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The adventure, such as adv_geode_gabbro_interact_critter.
        id: String,
    },
    /// Complete an adventure a player in a world holds and pay it as play would.
    Complete {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The adventure.
        id: String,
    },
}

/// `goldenthread` verbs.
#[derive(Debug, Subcommand)]
pub enum GoldenThreadCommand {
    /// A player's golden thread: the step it holds and how many are done.
    Show {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Mark a player's golden thread done up to a step and hold the next (the whole thread at
    /// its last step).
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The last step done: its id, or its number as the ids spell it (09).
        step: String,
    },
    /// Give a player's golden thread back from its start, as a new account begins it.
    Reset {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
}

/// `boards` verbs.
#[derive(Debug, Subcommand)]
pub enum BoardsCommand {
    /// A leaderboard's rank, name and score of each player in this period.
    Show {
        /// The board's id, such as 3 (Enemies Killed) or -1 (a Shadow Tower floor).
        #[arg(allow_negative_numbers = true)]
        board: i64,
        /// Show the period that ended last.
        #[arg(long)]
        last: bool,
    },
    /// Remove a leaderboard's scores for the current period, for every player or for one.
    Clear {
        /// The board's id.
        #[arg(allow_negative_numbers = true)]
        board: i64,
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: Option<AccountRef>,
    },
}

/// `daily` verbs.
#[derive(Debug, Subcommand)]
pub enum DailyCommand {
    /// A player's Star Bar on today; with a flag, set it, shown at once in a world.
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Its stars, 0 to 50.
        #[arg(long, value_name = "N")]
        stars: Option<u32>,
        /// Its fills done today, 0 to 5.
        #[arg(long, value_name = "N")]
        fills: Option<u32>,
        /// Start its day anew first, as at 11:00 UTC.
        #[arg(long)]
        new_day: bool,
        /// Its New Player day, 1 to 7, unlocked and waiting; 0 starts the days anew.
        #[arg(long, value_name = "N")]
        login_day: Option<u32>,
    },
}

/// `challenge` verbs.
#[derive(Debug, Subcommand)]
pub enum ChallengeCommand {
    /// The runs on now and where, the next scheduled start and the rotation.
    Show,
    /// Run a challenge of the rotation now in every hub and adventure world, new ones too.
    Start {
        /// Its key, e.g. candy_quest (`challenge show` lists the rotation).
        key: String,
        /// How long it runs, 1 to 120; 20 without it.
        #[arg(long, value_name = "N")]
        minutes: Option<u32>,
    },
    /// End the current run. A scheduled run stays off until its scheduled end.
    Stop,
}

/// `pvp` verbs.
#[derive(Debug, Subcommand)]
pub enum PvpCommand {
    /// The matches on now: their phase, players and kills.
    Show,
    /// Open a match whose lobby takes players through the hub's portal of its mode.
    Open {
        /// Its mode: dm_10, dm_2, teamdm_3v3 or teamdm_5v5 (data/minigames.yaml).
        mode: String,
        /// A PvP map of the dungeon archive, a file stem such as `e_g_pvp_arena[teekaym]`.
        #[arg(long, value_name = "MAP")]
        map: Option<String>,
        /// The kills that win, 1 to 500; the mode's without it.
        #[arg(long, value_name = "N")]
        kills: Option<u32>,
        /// The longest play, 1 to 60 minutes; 5 without it.
        #[arg(long, value_name = "N")]
        minutes: Option<u32>,
    },
}

/// `tome` verbs.
#[derive(Debug, Subcommand)]
pub enum TomeCommand {
    /// A player's tome bars in this week; with a flag, set them, shown at once in a world.
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The charge of the tome on its bar, 0 to 100,000.
        #[arg(long, value_name = "N")]
        charge: Option<u32>,
        /// The auto-use item's charge, 0 to 100,000.
        #[arg(long, value_name = "N")]
        auto: Option<u32>,
        /// Wake every tome asleep until the week's turn.
        #[arg(long)]
        clear: bool,
    },
}

/// `rested` verbs.
#[derive(Debug, Subcommand)]
pub enum RestedCommand {
    /// A player's rested pool: its minutes, its step's Experience Gain and whether its world
    /// pauses it.
    Show {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Set a player's rested pool to `minutes` (at most its full size), shown at once in a world.
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Its minutes, 0 to 1,440 (held to the pool's size, 60 as shipped).
        minutes: u32,
    },
}

/// `garden` verbs.
#[derive(Debug, Subcommand)]
pub enum GardenCommand {
    /// How many plants of each kind and state a player's garden holds: its standing
    /// cornerstone's, else its selected slot's.
    List {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Move every time of a player's standing garden back, so that it grows within a second.
    Age {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// How many hours.
        #[arg(value_parser = clap::value_parser!(u32).range(1..=i64::from(GARDEN_AGE_MAX)))]
        hours: u32,
    },
}

/// `club` verbs. A club is named by its id or else its name, case aside.
#[derive(Debug, Subcommand)]
pub enum ClubCommand {
    /// Every live club: its members, invites and world.
    List,
    /// A club's members by account and rank, and what each rank may do.
    Show {
        /// The club's id, or else its name.
        club: String,
    },
    /// Disband a club as its Master would. Its members are notified, and its rows and world stay
    /// in the store.
    Disband {
        /// The club's id, or else its name.
        club: String,
    },
    /// Every disbanded club the store keeps: its world and the filled slots of its chests.
    Detached,
    /// Bring a disbanded club back under a Master, its world, chests and name as they were (its
    /// ranks, zones and blocks the defaults); refused while a live club holds its name.
    Restore {
        /// The disbanded club's id (`club detached`).
        club: u64,
        /// Its Master: local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        master: AccountRef,
    },
    /// Delete a disbanded club and its world for good; refused while its chests, or a chest in
    /// its world, hold an item, or while its world is loaded.
    Purge {
        /// The disbanded club's id (`club detached`).
        club: u64,
    },
}

/// `crafting` verbs.
#[derive(Debug, Subcommand)]
pub enum CraftingCommand {
    /// Set a player's skill in one profession; a player in a world sees it at once.
    Skill {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The profession: gardening, ringcrafting, runecrafting, crystallogy, mysticism,
        /// martial_arts or gearcrafting.
        profession: String,
        skill: u32,
    },
}

/// `trade` verbs.
#[derive(Debug, Subcommand)]
pub enum TradeCommand {
    /// Each trading post in use: how many players wait at it, and each trade's two accounts,
    /// their states, the stacks each offers and the seconds since the last change. It only reads.
    List,
    /// The newest finished trades, of one account or all: when, the two accounts and what each
    /// gave. It only reads.
    History {
        /// Only this account's (local id, or else its display name).
        #[arg(value_parser = quiet::<AccountRef>())]
        account: Option<AccountRef>,
        /// How many (1 to 1000; 50 without it).
        #[arg(long, value_name = "N")]
        limit: Option<u32>,
    },
}

/// `market` verbs.
#[derive(Debug, Subcommand)]
pub enum MarketCommand {
    /// The listings, by seller, then slot; it only reads.
    List {
        /// Only this seller's: local account id, or else its display name.
        #[arg(long, value_parser = quiet::<AccountRef>())]
        account: Option<AccountRef>,
        /// Only listings in this state (an open listing past its end is expired).
        #[arg(long)]
        state: Option<ListingStateArg>,
    },
    /// Cancel an open listing: its seller claims the stack back from the slot, with the fee.
    /// A sold or cancelled listing is refused.
    Cancel {
        /// The listing's id, as `market list` shows it.
        listing: String,
    },
}

/// A listing's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ListingStateArg {
    /// Up for sale.
    Open,
    /// Ended unsold.
    Expired,
    /// Bought.
    Sold,
    /// Cancelled by an admin.
    Revoked,
}

/// `mastery` verbs.
#[derive(Debug, Subcommand)]
pub enum MasteryCommand {
    /// Give TRV mastery experience, its levels gained in turn by the game's mastery track.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// How much experience.
        #[arg(value_parser = clap::value_parser!(u32).range(1..=i64::from(MASTERY_GRANT_MAX)))]
        amount: u32,
        /// Geode mastery instead.
        #[arg(long, conflicts_with = "battle")]
        geode: bool,
        /// Battle Level, the PvP track, instead.
        #[arg(long)]
        battle: bool,
    },
    /// Set the TRV mastery level, up or down, with no experience into it (0: no mastery).
    Set {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The level, 0 to 1000 (Geode: 0 to 100, Battle: 0 to 50).
        #[arg(value_parser = clap::value_parser!(u32).range(0..=i64::from(MASTERY_LEVEL_MAX)))]
        level: u32,
        /// Geode mastery instead.
        #[arg(long, conflicts_with = "battle")]
        geode: bool,
        /// Battle Level, the PvP track, instead.
        #[arg(long)]
        battle: bool,
    },
}

/// `wallet` verbs.
#[derive(Debug, Subcommand)]
pub enum WalletCommand {
    /// Give credits or cubits, or take them back with an amount below 0, never past 0.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        currency: Currency,
        /// How much; below 0 takes it back.
        #[arg(
            allow_negative_numbers = true,
            value_parser = clap::value_parser!(i64).range(-WALLET_GRANT_MAX..=WALLET_GRANT_MAX)
        )]
        amount: i64,
    },
}

/// `store` verbs.
#[derive(Debug, Subcommand)]
pub enum StoreCommand {
    /// Give a product, or with --entitlement a named list, as a purchase gives it: the classes it
    /// lacks (not switched to), the items and the credits, all or nothing.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The product's id (TROVE_SOLARION_FLARE_PACK).
        product: Option<String>,
        /// A named list of the store's data or file instead (TROVE_PATRON).
        #[arg(long, value_name = "ID")]
        entitlement: Option<String>,
    },
}

/// `gear` verbs.
#[derive(Debug, Subcommand)]
pub enum GearCommand {
    /// Give a player a piece of gear, the one named or a random loot piece; what is left out is
    /// rolled by the game's rules (see GRANTS below).
    #[command(after_help = GRANT_HELP)]
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The piece: its prefab, or words of its name (see ITEM below); left out with --random.
        #[arg(
            value_name = "ITEM",
            value_parser = quiet::<ItemQuery>(),
            required_unless_present = "random",
            conflicts_with = "random"
        )]
        item: Option<ItemQuery>,
        /// A random loot piece instead, of --type when given.
        #[arg(long)]
        random: bool,
        /// The random piece's type: hat, face, melee (sword), pistol (gun), staff, bow, spear or
        /// fist.
        #[arg(
            long = "type",
            value_name = "TYPE",
            conflicts_with = "item",
            value_parser = quiet::<GearType>()
        )]
        item_type: Option<GearType>,
        /// The rarity, 0 to 31 or its name (common, uncommon, rare, epic, legendary, relic,
        /// resplendent, shadow1 to 5, radiant1 to 5, stellar1 to 5, crystal1 to 5, mystic1 to 5).
        #[arg(long, value_name = "R", value_parser = quiet::<Rarity>())]
        rarity: Option<Rarity>,
        /// The level, 0 to 5.
        #[arg(
            long,
            value_name = "L",
            value_parser = clap::value_parser!(u32).range(0..=i64::from(GEAR_LEVEL_MAX))
        )]
        level: Option<u32>,
        /// A stat, NAME or NAME=AMOUNT (see GRANTS below); once for each.
        #[arg(long = "stat", value_name = "STAT", value_parser = quiet::<StatGiven>())]
        stats: Vec<StatGiven>,
        /// The style, a look of the loot pool of the piece's type, by its blueprint, whole (as
        /// `puppet act style` takes it) or short, without its folder, `[author]` and `.blueprint`.
        #[arg(long, value_name = "STYLE", value_parser = quiet::<StyleName>())]
        style: Option<StyleName>,
        /// Skip the game's rules (an admin's override): a stat the piece does not roll, an amount
        /// outside its range, a fixed piece's rarity, light below Crystal, another type's style,
        /// more stats than it holds.
        #[arg(long)]
        force: bool,
    },
    /// Raise every stored piece from Radiant up whose rolls lie below the official values
    /// (data/gear_values.yaml) to them, in the players' bags and the chests: a dry run that lists
    /// them, unless --apply. A run is refused while anyone is in a world.
    Restat {
        /// Write the changes (audited); without it nothing changes.
        #[arg(long)]
        apply: bool,
    },
}

/// A rarity on the command line: its number or its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rarity(pub u32);

impl FromStr for Rarity {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        parse_rarity(text).map(Self)
    }
}

/// `gem` verbs.
#[derive(Debug, Subcommand)]
pub enum GemCommand {
    /// Give a player a gem, of the element and size given or the one named; what is left out is
    /// rolled by the game's rules (see GRANTS below).
    #[command(after_help = GRANT_HELP)]
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The gem: ELEMENT or ELEMENT_SIZE (fire, water, air or cosmic; small, or big for an
        /// empowered gem: water, fire_small, air_big), its prefab, or words of its name (see
        /// ITEM below); any gem when left out.
        #[arg(value_name = "GEM", value_parser = quiet::<ItemQuery>())]
        gem: Option<ItemQuery>,
        /// An empowered gem's ability, by words of its name (stunburst) or of its prefabs'
        /// (nova_stun); with ELEMENT or no GEM.
        #[arg(long, value_name = "WORDS", value_parser = quiet::<ItemQuery>())]
        ability: Option<ItemQuery>,
        /// The tier: with ELEMENT or no GEM, the gem's (1 to 12 for plain gems, 109 to 112 for
        /// empowered ones). A cosmic gem's tier 11 is also its 53. Else the tier the gem gets
        /// instead of its own.
        #[arg(
            long,
            value_name = "T",
            value_parser = clap::value_parser!(u32).range(0..=i64::from(GEM_TIER_MAX))
        )]
        tier: Option<u32>,
        /// The level, from 1 to the tier's highest.
        #[arg(
            long,
            value_name = "L",
            value_parser = clap::value_parser!(u32).range(1..=i64::from(GEM_LEVEL_MAX))
        )]
        level: Option<u32>,
        /// A stat, NAME or NAME=AMOUNT (see GRANTS below); once for each.
        #[arg(long = "stat", value_name = "STAT", value_parser = quiet::<StatGiven>())]
        stats: Vec<StatGiven>,
        /// Skip the game's rules (an admin's override): a stat the gem does not roll, an amount
        /// outside its range, a level past the tier's highest, both damages, more stats than it
        /// holds. Only what is given skips them; what is rolled still follows them.
        #[arg(long)]
        force: bool,
    },
}

/// `invite` verbs.
#[derive(Debug, Subcommand)]
pub enum InviteCommand {
    /// Make an invite code; it is shown this once.
    Create {
        /// Sign-ups it takes.
        #[arg(long, default_value_t = 1, value_name = "N")]
        uses: u32,
        /// Days it lives; 0 for no end.
        #[arg(long, default_value_t = 7, value_name = "D")]
        days: u32,
        /// Who it is for.
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        /// The account that invites: each account the code signs up is its referral, counted
        /// toward its Refer-A-Friend badge once that player reaches mastery 20.
        #[arg(long, value_name = "ACCOUNT", value_parser = quiet::<AccountRef>())]
        inviter: Option<AccountRef>,
    },
    /// List the invite and setup codes (without the codes).
    List,
    /// Make a code stop working.
    Revoke {
        /// The code's id (`invite list`).
        id: i64,
    },
}

/// `redeem` verbs.
#[derive(Debug, Subcommand)]
pub enum RedeemCommand {
    /// Make a redeem code for a claim of a template or of items; it is shown this once.
    Create {
        /// Each stack, PREFAB or PREFAB:COUNT, when not --template.
        #[arg(value_name = "PREFAB[:COUNT]", required_unless_present = "template")]
        items: Vec<String>,
        /// A claim template's key (`tome_flux`) in place of items.
        #[arg(long, value_name = "KEY", conflicts_with_all = ["items", "text"])]
        template: Option<String>,
        /// The items' claim text, the end of an `$AdHocClaim_` text (`SpecialCampaignItem`
        /// without it).
        #[arg(long)]
        text: Option<String>,
        /// Players who may redeem it, each once.
        #[arg(long, default_value_t = 1, value_name = "N")]
        uses: u32,
        /// Days it lives; 0 for no end.
        #[arg(long, default_value_t = 14, value_name = "D")]
        days: u32,
        /// The code itself, 4 to 24 letters and digits (a word players share); made when absent.
        #[arg(long, value_name = "CODE")]
        code: Option<String>,
        /// Who or what it is for.
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
    },
    /// List every code, the redeem codes with the invites and setup codes (without the codes),
    /// as `invite list` does.
    List,
    /// Make a redeem code stop working.
    Revoke {
        /// The code's id (`redeem list`).
        id: i64,
    },
}

/// `auth` verbs.
#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Show the auth mode, the sign-up rules in force, the key exchange and the counts.
    Status,
    /// Switch sign-up to open, by invite or off, and approval of each sign-up on or off; the
    /// switch is kept over trvd.yaml's auth.signup and auth.approval.
    Signup {
        /// open: anyone may sign up; invite: a code is needed; off: nobody signs up.
        #[arg(value_enum)]
        mode: SignupArg,
        /// Each new sign-up waits for `account allow-pending signup-<id>`.
        #[arg(long, value_enum, value_name = "on|off")]
        approval: Option<OnOff>,
    },
    /// List the live tickets, of one account or all.
    Sessions {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: Option<AccountRef>,
    },
    /// Issue a ticket for an account as the login endpoint signs one, bound to no address, and
    /// write it to a file (mode 0600) for a test client's -T. It logs in as the account until it
    /// expires or is revoked.
    Ticket {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The file the ticket goes to.
        #[arg(long, short = 'o', value_name = "FILE")]
        output: PathBuf,
    },
    /// Revoke every live ticket of an account and end its session.
    Revoke {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
}

/// `account` verbs.
#[derive(Debug, Subcommand)]
pub enum AccountCommand {
    /// List known accounts (Glyph ids are masked).
    List,
    /// Allow a Glyph account to log in; creates its local account on first use.
    Allow {
        /// Glyph account id from the login ticket.
        #[arg(value_name = "GLYPH_ACCOUNT_ID", value_parser = quiet::<GlyphAccountId>())]
        glyph_account_id: GlyphAccountId,
        /// Display name for tables and logs (never an email).
        #[arg(long, value_name = "N", value_parser = quiet::<DisplayName>())]
        name: Option<DisplayName>,
    },
    /// Take an account off the allow-list (its local data is kept).
    Deny {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Rename an account's player by the game's name rules: 3 to 19 letters, digits or '_', held
    /// by no other account whatever the letter case. Or with --next-login free its name for the
    /// player to choose at its next login.
    Rename {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The new name.
        #[arg(required_unless_present = "next_login", conflicts_with = "next_login")]
        name: Option<String>,
        /// Free the name; the player chooses one at its next login.
        #[arg(long)]
        next_login: bool,
    },
    /// List the names of accounts not logged in for --days (365 by default, the official "Name
    /// Reclaim"), and with --apply free them for their players to choose again. Audited.
    ReclaimNames {
        /// Days without a login, 30 and up.
        #[arg(long, default_value_t = libretrv_admin::RECLAIM_DAYS_DEFAULT, value_name = "D")]
        days: u32,
        /// Free the names; without it they are listed only.
        #[arg(long)]
        apply: bool,
    },
    /// Show recent logins refused because the account is unknown.
    Pending,
    /// Allow the account behind a pending login.
    AllowPending {
        /// Token from `account pending`.
        #[arg(value_parser = quiet::<PendingToken>())]
        token: PendingToken,
        /// Display name for tables and logs (never an email).
        #[arg(long, value_name = "N", value_parser = quiet::<DisplayName>())]
        name: Option<DisplayName>,
    },
    /// Make a one-use code that sets an existing account's login (a Glyph-era account's first).
    /// Its player types a new login name and password in the game's login window, then this code
    /// in the box that opens. It keeps the account's profile. Shown this once.
    SetupCode {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Days it lives; 0 for no end.
        #[arg(long, default_value_t = 7, value_name = "D")]
        days: u32,
    },
    /// Make a one-use reset code for an account whose player forgot its password. The player
    /// types its login name and a new password in the game's login window, then this code in the
    /// box that opens. The new password is set. Shown this once.
    PasswordReset {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Days it lives; 0 for no end.
        #[arg(long, default_value_t = 1, value_name = "D")]
        days: u32,
    },
    /// Make an account's player staff (privilege 400, which the client needs to open a community
    /// chest). Or make it a developer (1000, which its extended `/club` commands need) or a
    /// player again (100). Audited, and seen at once by a player in a world.
    Privilege {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Staff, developer or player.
        #[arg(value_enum)]
        level: Privilege,
    },
    /// Turn an account's all-collections test switch on (`all`: every collectable except recipes
    /// and the badges earned through play) or off (`earned`, the default: what the game gives
    /// every player plus what the account earned).
    Collections {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// All or earned.
        #[arg(value_enum)]
        mode: CollectionsMode,
    },
    /// Wipe an account's profile (characters, inventory, collections and owned classes,
    /// profile metadata, held items) after snapshotting it; its next login starts from the
    /// generic profile with the starter class.
    ResetProfile {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Confirm the reset.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// List the snapshots of an account's profile the store took (before an import, a reset or
    /// a restore); it only reads.
    Snapshots {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Put an account's profile back as one of its snapshots holds it, after snapshotting the
    /// profile it replaces (so a restore is undone by restoring that one). Refused while the
    /// account is online. Requires --yes.
    Restore {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The snapshot's id (`account snapshots`).
        snapshot: i64,
        /// Confirm the restore.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Write everything the store holds of an account, as JSON, but its login secrets (for a
    /// request for its data); the export is audited.
    Export {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The file it goes to (mode 0600) instead of the output.
        #[arg(long, short = 'o', value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Erase an account on request: its rows deleted, its name freed and its logins refused;
    /// the currency, trade and Marketplace ledgers and the clubs' records stay under its bare
    /// id. Refused while the account is online. It cannot be undone. Requires --yes.
    Delete {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Confirm the erasure.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// `import` verbs.
#[derive(Debug, Subcommand)]
pub enum ImportCommand {
    /// Show an account's import state and staged rows.
    Status {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Re-import on the account's next login through the import relay. trvd refuses it: this build
    /// has no relay.
    Arm {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Disarm a re-import, which refuses the account's logins in this build, or discard staged
    /// rows. They do not come back: this build has no import relay.
    Cancel {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Skip an account's first-entrance import: mark it imported with an empty profile, so that it
    /// can log in. Needed once for an account `account allow` made; an account made by a sign-up
    /// never needs it. Requires --yes.
    Skip {
        /// Local account id, or else its display name (import state `never`).
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Confirm the skip.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Apply the rows an earlier import staged to the account (this build stages none). Shows a
    /// dry run first and asks for confirmation.
    Apply {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// How staged rows meet local ones.
        #[arg(long, value_enum, default_value_t = ModeArg::Merge)]
        mode: ModeArg,
        /// Also apply parts that are protected by default.
        #[arg(long, value_enum, value_name = "PART", value_delimiter = ',')]
        include: Vec<IncludeArg>,
        /// Only show what would change.
        #[arg(long)]
        dry_run: bool,
        /// Apply without asking (still prints the dry run first).
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// Merge modes of `import apply`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ModeArg {
    /// Keep rows modified locally; never touch cornerstones, world state or local unlocks.
    Merge,
    /// Staged rows replace local ones (cornerstones only with --include cornerstone).
    RemoteWins,
}

impl From<ModeArg> for MergeMode {
    fn from(mode: ModeArg) -> Self {
        match mode {
            ModeArg::Merge => Self::Merge,
            ModeArg::RemoteWins => Self::RemoteWins,
        }
    }
}

/// Parts of `import apply` that are excluded unless named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum IncludeArg {
    /// Staged cornerstones.
    Cornerstone,
}

/// `world dungeon`.
#[derive(Debug, Subcommand)]
pub enum DungeonCommand {
    /// List an adventure world's dungeons.
    List {
        /// World id or name.
        world: WorldRef,
    },
    /// Place a dungeon kit in an adventure world at a column, or near its spawn; the ground is
    /// cut around it and the players there get its columns again.
    Place {
        /// World id or name.
        world: WorldRef,
        /// A kit's name (as `world dungeon list` shows, or an archive's path such as
        /// `lair/candy/cookie`), or `lair`, `recipe` or `dungeon` for one of that class in the
        /// biome's draw.
        kit: String,
        /// East-west coordinate (with Z).
        #[arg(allow_negative_numbers = true, requires = "z")]
        x: Option<i32>,
        /// North-south coordinate.
        #[arg(allow_negative_numbers = true, requires = "x")]
        z: Option<i32>,
    },
}

/// `world` verbs.
#[derive(Debug, Subcommand)]
pub enum WorldCommand {
    /// List worlds.
    List,
    /// Create a world: a named one of a kind, or the adventure world of a tier, made from the
    /// tier's recipe and named after it.
    Create {
        /// Unique world name (letters, digits, '-', '_'; starts with a letter); left out with
        /// --tier.
        #[arg(required_unless_present = "tier", conflicts_with = "tier")]
        name: Option<WorldName>,
        /// Hub or adventure world (adventure with --tier).
        #[arg(long, value_enum, required_unless_present = "tier")]
        kind: Option<KindArg>,
        /// Generation seed (trvd picks one when omitted).
        #[arg(long)]
        seed: Option<u64>,
        /// The tier, 0 (Novice) to 15 (Uber 12): one world per tier.
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=15))]
        tier: Option<u8>,
    },
    /// Send an account's next logins straight to a world, until trvd restarts (for tests;
    /// without a world, back to the hub).
    Assign {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// World id or name; the hub when omitted.
        world: Option<WorldRef>,
    },
    /// Move a player in a world to another world (a world change: its client loads the new
    /// world), or within its world to a point; at the world's spawn without one.
    Tp {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// World id or name.
        world: WorldRef,
        /// East-west coordinate (with Y and Z).
        #[arg(allow_negative_numbers = true, requires_all = ["y", "z"])]
        x: Option<f32>,
        /// Height.
        #[arg(allow_negative_numbers = true, requires_all = ["x", "z"])]
        y: Option<f32>,
        /// North-south coordinate.
        #[arg(allow_negative_numbers = true, requires_all = ["x", "y"])]
        z: Option<f32>,
    },
    /// The zone, biome and level of an adventure world's column, its ground's height and the
    /// dungeon standing there.
    Zone {
        /// World id or name.
        world: WorldRef,
        /// East-west coordinate.
        #[arg(allow_negative_numbers = true)]
        x: i32,
        /// North-south coordinate.
        #[arg(allow_negative_numbers = true)]
        z: i32,
    },
    /// An adventure world's dungeons: list them, or place one.
    Dungeon {
        /// What to do with them.
        #[command(subcommand)]
        command: DungeonCommand,
    },
    /// Place an object as the server's, at a block cell of a loaded world: a placeable item's
    /// object (placeable/chest_community) or the object itself, through the protection checks a
    /// stamp passes, audited.
    Place {
        /// World id or name.
        world: WorldRef,
        /// The placeable item or its object, as a prefab path below prefabs/.
        prefab: String,
        /// East-west coordinate.
        #[arg(allow_negative_numbers = true)]
        x: i32,
        /// Height.
        #[arg(allow_negative_numbers = true)]
        y: i32,
        /// North-south coordinate.
        #[arg(allow_negative_numbers = true)]
        z: i32,
        /// Quarter turns, 0 to 3.
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=3))]
        rotation: u8,
    },
    /// Make an adventure world's ground anew from its recipe with another seed: its block edits
    /// and placed dungeons go. The world must be empty: trvd refuses while a player is in it.
    /// Requires --yes.
    Regen {
        /// World id or name.
        world: WorldRef,
        /// The new seed; drawn by trvd when omitted.
        #[arg(long)]
        seed: Option<u64>,
        /// Confirm the regeneration.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Discard every block edit of a world. Requires --yes.
    Reset {
        /// World id or name.
        world: WorldRef,
        /// Confirm the reset.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Turn PvP on or off in a world: every player there can damage every other.
    Pvp {
        /// World id or name.
        world: WorldRef,
        /// On or off.
        #[arg(value_enum)]
        state: OnOff,
    },
    /// Turn a world's official protection on or off. Off, every block of the captured hub can be
    /// mined, the plaza included; the players there get their map columns again.
    Protection {
        /// World id or name.
        world: WorldRef,
        /// On (the official state) or off.
        #[arg(value_enum)]
        state: OnOff,
    },
    /// Protect a box of a world from edits.
    Protect {
        /// World id or name.
        world: WorldRef,
        /// Corner with the smallest coordinates, in blocks (inclusive).
        #[arg(long, value_name = "X,Y,Z", value_parser = parse_xyz, allow_hyphen_values = true)]
        min: [i32; 3],
        /// Corner with the largest coordinates, in blocks (inclusive).
        #[arg(long, value_name = "X,Y,Z", value_parser = parse_xyz, allow_hyphen_values = true)]
        max: [i32; 3],
        /// Free-text label.
        #[arg(long, value_name = "L")]
        label: Option<String>,
    },
    /// Remove a protected area.
    Unprotect {
        /// World id or name.
        world: WorldRef,
        /// Area id (from `world areas`).
        area_id: AreaId,
    },
    /// List a world's protected areas.
    Areas {
        /// World id or name.
        world: WorldRef,
    },
}

/// A privilege an admin gives an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Privilege {
    /// A player's (100).
    Player,
    /// Staff (400).
    Staff,
    /// A developer (1000): the client's extended `/club` commands.
    Developer,
}

/// Whether an account owns every collectable, for testing, or what it earned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CollectionsMode {
    /// What the game gives every player and what it earned.
    Earned,
    /// Every collectable but the recipes and the badges play earns.
    All,
}

/// A currency of the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Currency {
    Credits,
    Cubits,
}

/// A switch's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    /// On.
    On,
    Off,
}

/// How players sign up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SignupArg {
    /// Anyone may sign up.
    Open,
    /// A sign-up needs an invite code.
    Invite,
    /// Nobody signs up; setup codes still work.
    Off,
}

/// World kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum KindArg {
    /// The shared hub.
    Hub,
    /// An adventure world.
    Adventure,
}

impl From<KindArg> for WorldKind {
    fn from(kind: KindArg) -> Self {
        match kind {
            KindArg::Hub => Self::Hub,
            KindArg::Adventure => Self::Adventure,
        }
    }
}

/// `bench` verbs.
#[derive(Debug, Subcommand)]
pub enum BenchCommand {
    /// Step through head counts and print how the world bears each, then take the players out
    /// (Ctrl-C does too).
    Run {
        /// World id or name.
        world: WorldRef,
        /// The head counts, in turn.
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "N,N,...",
            default_value = "8,16,32,64",
            value_parser = clap::value_parser!(u32).range(1..=i64::from(BENCH_PLAYERS_MAX))
        )]
        players: Vec<u32>,
        /// Seconds measured at each.
        #[arg(
            long,
            value_name = "SECS",
            default_value_t = 20,
            value_parser = clap::value_parser!(u32).range(1..=i64::from(BENCH_SECONDS_MAX))
        )]
        hold: u32,
        #[command(flatten)]
        crowd: CrowdArgs,
    },
    /// Put that many players into a world, or change how many there are.
    Set {
        /// How many, 0 to stop.
        #[arg(value_parser = clap::value_parser!(u32).range(0..=i64::from(BENCH_PLAYERS_MAX)))]
        players: u32,
        /// World id or name, to start a test.
        #[arg(long)]
        world: Option<WorldRef>,
        /// Minutes until they leave by themselves (30 when a test starts).
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(BENCH_MINUTES_MAX)))]
        minutes: Option<u32>,
        #[command(flatten)]
        crowd: CrowdArgs,
    },
    /// Show the test's players and how the world bore them lately.
    Show {
        /// The last seconds to measure.
        #[arg(
            long,
            value_name = "SECS",
            value_parser = clap::value_parser!(u32).range(1..=i64::from(BENCH_SECONDS_MAX))
        )]
        seconds: Option<u32>,
    },
    /// Take the players out.
    Stop,
}

/// What a test's players do and who sees them, chosen when it starts.
#[derive(Debug, Clone, clap::Args)]
pub struct CrowdArgs {
    /// mix (half fight, a quarter walk, a quarter roam), walk (out on foot and back, in sight of one
    /// another), fight (the same, with the mobs on the way), or roam (far out on mounts and back).
    #[arg(long = "do", value_name = "WHAT", value_parser = quiet::<BenchActivity>())]
    pub activity: Option<BenchActivity>,
    /// Keep them from the real players' sight.
    #[arg(long)]
    pub hidden: bool,
}

/// `puppet` verbs.
#[derive(Debug, Subcommand)]
pub enum PuppetCommand {
    /// Put a puppet into a world, playing an allowed local account that is not in a world.
    Add {
        /// Local account id the puppet plays, or else its display name.
        #[arg(long, value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// World id or name (the hub when omitted).
        #[arg(long)]
        world: Option<WorldRef>,
        /// Name shown to the players when --visible (the account's display name when omitted).
        #[arg(long, value_name = "N", value_parser = quiet::<DisplayName>())]
        name: Option<DisplayName>,
        /// Show the puppet to the real players of its world (hidden by default).
        #[arg(long)]
        visible: bool,
    },
    /// List puppets.
    List,
    /// Show a puppet's state, the mobs it sees and the messages it received.
    Status {
        /// Puppet id.
        puppet: u32,
    },
    /// Have a puppet do something.
    #[command(subcommand_value_name = "ACTION", subcommand_help_heading = "Actions")]
    Act {
        /// Puppet id.
        puppet: u32,
        /// What it does.
        #[command(subcommand)]
        action: ActionArg,
    },
    /// Take a puppet out of its world.
    Remove {
        /// Puppet id.
        puppet: u32,
    },
}

/// What `puppet act` has a puppet do. Points are in blocks; yaw is in degrees, 0 facing +z and 90
/// facing +x.
#[derive(Debug, Clone, PartialEq, Subcommand)]
pub enum ActionArg {
    /// Walk to a point.
    Goto {
        /// East-west coordinate.
        #[arg(allow_negative_numbers = true)]
        x: f32,
        /// Height.
        #[arg(allow_negative_numbers = true)]
        y: f32,
        /// North-south coordinate.
        #[arg(allow_negative_numbers = true)]
        z: f32,
    },
    /// Stand at a point at once.
    Teleport {
        /// East-west coordinate.
        #[arg(allow_negative_numbers = true)]
        x: f32,
        /// Height.
        #[arg(allow_negative_numbers = true)]
        y: f32,
        /// North-south coordinate.
        #[arg(allow_negative_numbers = true)]
        z: f32,
    },
    /// Turn to a yaw.
    Face {
        /// Yaw in degrees.
        #[arg(value_name = "DEG", allow_negative_numbers = true)]
        degrees: f32,
    },
    /// Stop walking, attacking and fighting.
    Stop,
    /// Hold the basic attack for a while, swinging where it faces.
    Attack {
        /// How long, 0.1 to 60 seconds.
        #[arg(value_name = "SECS", default_value_t = 3.0)]
        seconds: f32,
    },
    /// Use a class ability once: without PATH the bar's class ability, struck at once; with
    /// PATH the inputs a real client sends for that ability of its bar, refused when locked.
    Ability {
        /// The ability's prefab path, as its bar names it (abilities/icemage/...).
        #[arg(value_name = "PATH", value_parser = quiet::<PrefabPath>())]
        path: Option<PrefabPath>,
        /// Aim at this point (ahead of it when not given); needs PATH.
        #[arg(
            long,
            num_args = 3,
            action = clap::ArgAction::Set,
            value_names = ["X", "Y", "Z"],
            allow_negative_numbers = true,
            requires = "path"
        )]
        aim: Option<Vec<f32>>,
    },
    /// Shoot once where it faces.
    Shoot,
    /// Fight the nearest living mob the puppet sees, then the next one, until stopped.
    Fight,
    /// Walk after an entity (a player or a mob), or a player by name.
    Follow {
        /// Entity id in the puppet's world (see `puppet status`), or else the name a player there
        /// is shown under.
        #[arg(value_name = "ENTITY", value_parser = quiet::<EntityRef>())]
        entity: EntityRef,
    },
    /// Spawn mobs beside it, as an admin's `!spawn`.
    Spawn {
        /// Mob name, as `!spawn` takes it (e.g. tortoise_small).
        mob: MobName,
        /// How many, 1 to 5.
        #[arg(
            default_value_t = 1,
            value_parser = clap::value_parser!(u32).range(1..=i64::from(PUPPET_SPAWN_MAX))
        )]
        count: u32,
    },
    /// Remove the spawned mobs of its world, as `!despawn`.
    Despawn,
    /// Bring a Shadow Tower floor's Titan beside it, as an admin's `!titan`.
    Titan {
        /// The floor, from 1.
        #[arg(value_parser = clap::value_parser!(u8).range(1..))]
        floor: u8,
        /// normal, hard or ultra.
        #[arg(default_value_t, value_parser = quiet::<TowerDifficulty>())]
        difficulty: TowerDifficulty,
    },
    /// Say a chat line to the real players it is shown to; on the say channel it shows over its
    /// head for those within 40 blocks.
    Say {
        /// The line, quoted: 1 to 200 characters.
        #[arg(value_name = "TEXT", value_parser = quiet::<ChatText>())]
        text: ChatText,
        /// Say it on the world channel (in every player's chat, never over its head).
        #[arg(long)]
        world: bool,
    },
    /// Jump in place.
    Jump,
    /// Play an emote: sit, stand, wave, sleep, dance, laugh, shrug, cry, pose or bow.
    Emote {
        #[arg(value_name = "EMOTE", value_parser = quiet::<Emote>())]
        emote: Emote,
    },
    /// Switch to a class, by its file stem (knight, icemage, ...), granting it to the account
    /// first when it does not own it.
    Class {
        #[arg(value_name = "CLASS", value_parser = quiet::<ClassName>())]
        class: ClassName,
    },
    /// Walk around at random near the current position, until given another action.
    Wander {
        /// How far from its spot, in blocks (above 0, at most 32).
        #[arg(value_name = "BLOCKS", default_value_t = 6.0)]
        radius: f32,
    },
    /// Equip the first piece of an item it holds, as a player's equip.
    #[command(after_help = ITEM_HELP)]
    Equip {
        /// The piece: its prefab, or words of its name (see ITEM below).
        #[arg(value_name = "ITEM", value_parser = quiet::<ItemQuery>())]
        item: ItemQuery,
    },
    /// Go to another world, as a world change takes a player there, keeping its id.
    World {
        /// World id or name.
        world: WorldRef,
    },
    /// Put a style over its gear, at its class and the style's item type.
    Style {
        /// The style's name (its blueprint).
        #[arg(value_name = "STYLE", value_parser = quiet::<StyleName>())]
        style: StyleName,
    },
    /// Take a style off its gear.
    Unstyle {
        /// The style's name (its blueprint).
        #[arg(value_name = "STYLE", value_parser = quiet::<StyleName>())]
        style: StyleName,
    },
    /// Put a costume of its class or a secondary skin on.
    Costume {
        /// The skin's name (its prefab's stem, as `knight_lvl3`).
        #[arg(value_name = "SKIN", value_parser = quiet::<StyleName>())]
        costume: StyleName,
    },
    /// Take a costume or a secondary skin off.
    Uncostume {
        /// The skin's name.
        #[arg(value_name = "SKIN", value_parser = quiet::<StyleName>())]
        costume: StyleName,
    },
    /// Choose a collectable for its bar: an ally (KIND ally), a mount, a flask, ...; an emblem
    /// goes into the flask's first empty slot.
    Choose {
        /// The kind: ally, mount, magrider, flask, emblem, wings, tome, boat, sail, fishing_pole.
        #[arg(value_name = "KIND", value_parser = quiet::<CollectionKindName>())]
        collection: CollectionKindName,
        /// The collectable, by its prefab path below prefabs/ (collections/pet/...).
        #[arg(value_name = "PREFAB", value_parser = quiet::<PrefabPath>())]
        prefab: PrefabPath,
    },
    /// Take a collectable off its bar.
    Unchoose {
        /// The kind.
        #[arg(value_name = "KIND", value_parser = quiet::<CollectionKindName>())]
        collection: CollectionKindName,
        /// The collectable, by its prefab path below prefabs/.
        #[arg(value_name = "PREFAB", value_parser = quiet::<PrefabPath>())]
        prefab: PrefabPath,
    },
}

impl ActionArg {
    /// The action, or for `equip` the item it names, which the caller resolves to a prefab
    /// first.
    pub fn into_action(self) -> Result<PuppetAction, ItemQuery> {
        Ok(match self {
            ActionArg::Goto { x, y, z } => PuppetAction::Goto { x, y, z },
            ActionArg::Teleport { x, y, z } => PuppetAction::Teleport { x, y, z },
            ActionArg::Face { degrees } => PuppetAction::Face {
                yaw_degrees: degrees,
            },
            ActionArg::Stop => PuppetAction::Stop,
            ActionArg::Attack { seconds } => PuppetAction::Attack { seconds },
            ActionArg::Ability { path, aim } => PuppetAction::Ability {
                path,
                // clap takes exactly three values, once.
                aim: aim.and_then(|aim| <[f32; 3]>::try_from(aim).ok()),
            },
            ActionArg::Shoot => PuppetAction::Shoot,
            ActionArg::Fight => PuppetAction::Fight,
            ActionArg::Follow { entity } => PuppetAction::Follow { entity },
            ActionArg::Spawn { mob, count } => PuppetAction::Spawn { mob, count },
            ActionArg::Despawn => PuppetAction::Despawn,
            ActionArg::Titan { floor, difficulty } => PuppetAction::Titan { floor, difficulty },
            ActionArg::Say { text, world } => PuppetAction::Say {
                text,
                channel: if world {
                    ChatChannel::World
                } else {
                    ChatChannel::Say
                },
            },
            ActionArg::Jump => PuppetAction::Jump,
            ActionArg::Emote { emote } => PuppetAction::Emote { emote },
            ActionArg::Class { class } => PuppetAction::Class { class },
            ActionArg::Wander { radius } => PuppetAction::Wander { radius },
            ActionArg::Equip { item } => return Err(item),
            ActionArg::World { world } => PuppetAction::World { world },
            ActionArg::Style { style } => PuppetAction::Style { style },
            ActionArg::Unstyle { style } => PuppetAction::Unstyle { style },
            ActionArg::Costume { costume } => PuppetAction::Costume { costume },
            ActionArg::Uncostume { costume } => PuppetAction::Uncostume { costume },
            ActionArg::Choose { collection, prefab } => PuppetAction::Choose { collection, prefab },
            ActionArg::Unchoose { collection, prefab } => {
                PuppetAction::Unchoose { collection, prefab }
            }
        })
    }
}

/// `telemetry` verbs.
#[derive(Debug, Subcommand)]
pub enum TelemetryCommand {
    /// The window in short: runs, sessions, the most players in one world, the calls left
    /// unanswered, the top issues and the think times.
    Summary(TelemetryWindowArg),
    /// Every client call by kind, with its outcomes, shapes and answer times.
    Calls {
        /// How far back.
        #[command(flatten)]
        window: TelemetryWindowArg,
        /// Also list the calls the client can send that the window never saw.
        #[arg(long)]
        all: bool,
        /// Only the calls trvd left unanswered: no arm, no decode, not served, read and
        /// dropped, cancelled by default, and the requests never answered.
        #[arg(long)]
        unanswered: bool,
    },
    /// Potential issues by class: refusals, errors, panics, pressure, desyncs, disconnects.
    Issues(TelemetryWindowArg),
    /// What players use, where and for how long, and how the worlds run.
    Usage(TelemetryWindowArg),
    /// All of it as one JSON document to hand on: times to the hour, runs numbered, nothing
    /// that names a player, an account or an address.
    Export {
        /// How far back: 1h, 24h, 7d, 30d or all.
        #[arg(long, value_name = "WINDOW", default_value = "7d", value_parser = parse_window)]
        window: TelemetryWindow,
        /// Write it to FILE (mode 0600) instead of printing it.
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: Option<PathBuf>,
    },
}

/// The window of a `telemetry` verb.
#[derive(Debug, Clone, Copy, clap::Args)]
pub struct TelemetryWindowArg {
    /// How far back: 1h, 24h, 7d, 30d or all.
    #[arg(long, value_name = "WINDOW", default_value = "24h", value_parser = parse_window)]
    pub window: TelemetryWindow,
}

/// Parses a telemetry window: 1h, 24h, 7d, 30d or all.
fn parse_window(text: &str) -> Result<TelemetryWindow, String> {
    serde_json::from_value(serde_json::Value::String(text.to_owned()))
        .map_err(|_| "must be 1h, 24h, 7d, 30d or all".to_owned())
}

/// `audit` verbs.
#[derive(Debug, Subcommand)]
pub enum AuditCommand {
    /// Show the latest audit rows, oldest first.
    Tail {
        /// Number of rows.
        #[arg(
            short = 'n',
            value_name = "N",
            default_value_t = 20,
            value_parser = clap::value_parser!(u32).range(1..=i64::from(AUDIT_TAIL_MAX))
        )]
        n: u32,
        /// Only actions starting with this prefix (e.g. `import.`).
        #[arg(long, value_name = "PREFIX")]
        action: Option<String>,
    },
}

/// Parses `X,Y,Z` block coordinates.
fn parse_xyz(text: &str) -> Result<[i32; 3], String> {
    let parts: Vec<&str> = text.split(',').collect();
    let [x, y, z] = parts.as_slice() else {
        return Err("expected X,Y,Z: three integers separated by commas".to_owned());
    };
    let coordinate = |part: &str| {
        part.trim()
            .parse::<i32>()
            .map_err(|_| format!("{part:?} is not an integer block coordinate"))
    };
    Ok([coordinate(x)?, coordinate(y)?, coordinate(z)?])
}

/// A value parser whose errors never repeat the rejected value. It is for Glyph ids and names,
/// and for account and token arguments where a Glyph id or an email may be pasted by mistake.
/// None of them may be echoed into terminals or logs.
#[derive(Debug)]
pub struct Quiet<T>(PhantomData<fn() -> T>);

impl<T> Clone for Quiet<T> {
    fn clone(&self) -> Self {
        Self(PhantomData)
    }
}

/// A [`Quiet`] parser for `T`.
pub fn quiet<T>() -> Quiet<T> {
    Quiet(PhantomData)
}

impl<T> TypedValueParser for Quiet<T>
where
    T: FromStr<Err = InvalidValue> + Clone + Send + Sync + 'static,
{
    type Value = T;

    fn parse_ref(
        &self,
        cmd: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &OsStr,
    ) -> Result<T, clap::Error> {
        let what = arg.map_or_else(|| "value".to_owned(), ToString::to_string);
        let Some(text) = value.to_str() else {
            return Err(cmd
                .clone()
                .error(ErrorKind::InvalidUtf8, format!("{what} is not valid UTF-8")));
        };
        text.parse().map_err(|invalid: InvalidValue| {
            cmd.clone().error(
                ErrorKind::ValueValidation,
                format!("invalid {what}: {invalid}"),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn clap_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn privilege_is_staff_or_player() {
        let parsed = Cli::try_parse_from(["trvctl", "account", "privilege", "3", "staff"]).unwrap();
        assert!(matches!(
            parsed.command,
            Command::Account(AccountCommand::Privilege {
                level: Privilege::Staff,
                ..
            })
        ));
        assert!(Cli::try_parse_from(["trvctl", "account", "privilege", "3", "god"]).is_err());
    }

    #[test]
    fn coordinates_parse() {
        assert_eq!(parse_xyz("-10,0,10").unwrap(), [-10, 0, 10]);
        assert_eq!(parse_xyz(" 1, 2 ,3").unwrap(), [1, 2, 3]);
        assert!(parse_xyz("1,2").is_err());
        assert!(parse_xyz("1,2,3,4").is_err());
        assert!(parse_xyz("1,b,3").is_err());
    }

    #[test]
    fn rejected_glyph_ids_are_not_echoed() {
        let error =
            Cli::try_parse_from(["trvctl", "account", "allow", "someone@example.com"]).unwrap_err();
        let text = error.render().to_string();
        assert!(!text.contains("someone@example.com"), "{text}");
        assert!(text.contains("email"), "{text}");

        let error = Cli::try_parse_from([
            "trvctl",
            "account",
            "allow",
            "12345678",
            "--name",
            "me@example.com",
        ])
        .unwrap_err();
        assert!(!error.render().to_string().contains("me@example.com"));
    }

    #[test]
    fn misplaced_emails_are_not_echoed() {
        for args in [
            &["account", "deny", "someone@example.com"][..],
            &["account", "allow-pending", "someone@example.com"],
            &["import", "status", "someone@example.com"],
            &["import", "arm", "someone@example.com"],
            &["import", "cancel", "someone@example.com"],
            &["import", "skip", "someone@example.com", "--yes"],
            &["import", "apply", "someone@example.com", "--dry-run"],
        ] {
            let argv = std::iter::once("trvctl").chain(args.iter().copied());
            let error = Cli::try_parse_from(argv).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::ValueValidation, "{args:?}");
            let text = error.render().to_string();
            assert!(!text.contains("someone@example.com"), "{text}");
        }
        // The accepted forms still parse.
        let cli = Cli::try_parse_from(["trvctl", "import", "arm", "#3"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Import(ImportCommand::Arm { account }) if account.id().unwrap().0 == 3
        ));
    }

    #[test]
    fn parses_world_pvp() {
        for (word, state) in [("on", OnOff::On), ("off", OnOff::Off)] {
            let cli = Cli::try_parse_from(["trvctl", "world", "pvp", "hub", word]).unwrap();
            match cli.command {
                Command::World(WorldCommand::Pvp { world, state: got }) => {
                    assert_eq!(world.to_string(), "hub");
                    assert_eq!(got, state);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(Cli::try_parse_from(["trvctl", "world", "pvp", "hub"]).is_err());
        assert!(Cli::try_parse_from(["trvctl", "world", "pvp", "hub", "maybe"]).is_err());
    }

    #[test]
    fn parses_world_protection() {
        for (word, state) in [("on", OnOff::On), ("off", OnOff::Off)] {
            let cli = Cli::try_parse_from(["trvctl", "world", "protection", "1", word]).unwrap();
            match cli.command {
                Command::World(WorldCommand::Protection { world, state: got }) => {
                    assert_eq!(world.to_string(), "#1");
                    assert_eq!(got, state);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(Cli::try_parse_from(["trvctl", "world", "protection", "hub"]).is_err());
        assert!(Cli::try_parse_from(["trvctl", "world", "protection", "hub", "half"]).is_err());
    }

    #[test]
    fn negative_coordinates_and_global_flags_parse() {
        let cli = Cli::try_parse_from([
            "trvctl", "world", "protect", "hub", "--min", "-8,0,-8", "--max", "8,64,8", "--json",
        ])
        .unwrap();
        assert!(cli.json);
        match cli.command {
            Command::World(WorldCommand::Protect { min, max, .. }) => {
                assert_eq!(min, [-8, 0, -8]);
                assert_eq!(max, [8, 64, 8]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
