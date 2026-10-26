//! Command-line definition.

use std::ffi::OsStr;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::str::FromStr;

use clap::builder::TypedValueParser;
use clap::error::ErrorKind;
use clap::{Parser, Subcommand, ValueEnum};
use trove_admin::{
    AUDIT_TAIL_MAX, AccountRef, AreaId, ChatChannel, ChatText, ClassName, ContainerName,
    DEFAULT_SOCKET_PATH, DisplayName, Emote, EntityRef, GEAR_LEVEL_MAX, GEM_LEVEL_MAX,
    GEM_TIER_MAX, GRANT_MAX, GlyphAccountId, InvalidValue, MergeMode, MobName, PUPPET_SPAWN_MAX,
    PendingToken, PrefabPath, PuppetAction, RARITY_MAX, StyleName, WorldKind, WorldName, WorldRef,
};

const AFTER_HELP: &str = "\
ACCOUNT is a local account id (3, or '#3' quoted for the shell) or, failing that, the account's
display name (matched without regard to case; quote it if it has spaces), WORLD a world id or name,
PUPPET a puppet id from `puppet add` or `puppet list`, PREFAB an item's prefab path below prefabs/
without the extension (placeable/block/primal/yellow), CONTAINER one of bag, build, class, currency,
geode, discovery, modules, gems, chest1 to chest6, deleted, overflow.

Exit codes: 0 success, 1 RPC error or import apply not confirmed, 2 usage error,
3 cannot connect to troved.";

/// Admin CLI for troved: account allow-list, profile re-import, worlds, protected areas, test
/// puppets and the audit log.
#[derive(Debug, Parser)]
#[command(name = "trovectl", version, after_help = AFTER_HELP)]
pub struct Cli {
    /// troved's admin socket.
    #[arg(
        long,
        global = true,
        env = "TROVED_ADMIN_SOCK",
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
    /// Show troved's version, uptime, roles and connected players.
    Status,
    /// Manage the account allow-list.
    #[command(subcommand)]
    Account(AccountCommand),
    /// Inspect and re-run the one-time profile import (admin only).
    #[command(subcommand)]
    Import(ImportCommand),
    /// Manage worlds and their protected areas.
    #[command(subcommand)]
    World(WorldCommand),
    /// Run puppets: players troved runs itself, for tests (in memory only).
    #[command(subcommand)]
    Puppet(PuppetCommand),
    /// Give, take and list a player's items (a player in a world sees a change at once).
    #[command(subcommand)]
    Item(ItemCommand),
    /// Give a player gear.
    #[command(subcommand)]
    Gear(GearCommand),
    /// Give a player gems.
    #[command(subcommand)]
    Gem(GemCommand),
    /// Read the audit log.
    #[command(subcommand)]
    Audit(AuditCommand),
}

/// `item` verbs.
#[derive(Debug, Subcommand)]
pub enum ItemCommand {
    /// Give a player items, into the container their category names, all or nothing.
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The item's prefab.
        #[arg(value_parser = quiet::<PrefabPath>())]
        prefab: PrefabPath,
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
        /// The container.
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
}

/// `gear` verbs.
#[derive(Debug, Subcommand)]
pub enum GearCommand {
    /// Give a player a piece of gear rolled at a rarity and a level (troved's ranges).
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The equipment prefab.
        #[arg(value_parser = quiet::<PrefabPath>())]
        prefab: PrefabPath,
        /// The rarity: 0 Common, 1 Uncommon, 2 Rare, 3 Epic, 4 Legendary, 5 Relic, 6
        /// Resplendent, 7 to 11 Shadow1 to 5, 12 to 21 Radiant and Stellar, 22 to 26 Crystal,
        /// 27 to 31 Mystic.
        #[arg(
            long,
            value_name = "R",
            value_parser = clap::value_parser!(u32).range(0..=i64::from(RARITY_MAX))
        )]
        rarity: u32,
        /// The level.
        #[arg(
            long,
            value_name = "L",
            default_value_t = 0,
            value_parser = clap::value_parser!(u32).range(0..=i64::from(GEAR_LEVEL_MAX))
        )]
        level: u32,
    },
}

/// `gem` verbs.
#[derive(Debug, Subcommand)]
pub enum GemCommand {
    /// Give a player a gem of a tier and a level (its stats come with gear step 11).
    Grant {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// The gem prefab.
        #[arg(value_parser = quiet::<PrefabPath>())]
        prefab: PrefabPath,
        /// The tier; the prefab's when left out.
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
            default_value_t = 1,
            value_parser = clap::value_parser!(u32).range(1..=i64::from(GEM_LEVEL_MAX))
        )]
        level: u32,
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
    /// Wipe an account's profile (characters, inventory, collections and owned classes,
    /// profile metadata, held items) after snapshotting it; its next login starts from the
    /// generic profile with the starter class. Cornerstones are kept; refused while the account
    /// is online. Requires --yes.
    ResetProfile {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Confirm the reset.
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
    /// Re-import on the account's next login: it is relayed to the official servers and its
    /// profile lands in staging only.
    Arm {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Disarm a re-import, or discard staged rows (getting them back takes another relayed
    /// login on the official servers).
    Cancel {
        /// Local account id, or else its display name.
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
    },
    /// Skip an account's first-entrance import: mark it imported with an empty profile, so its
    /// next login is local. For test accounts, or to reach the local hub before the import relay
    /// exists; a real import can follow with `import arm` and `import apply`. Requires --yes.
    Skip {
        /// Local account id, or else its display name (import state `never`).
        #[arg(value_parser = quiet::<AccountRef>())]
        account: AccountRef,
        /// Confirm the skip.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Apply staged rows to the account. Shows a dry run first and asks for confirmation.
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
        /// Generation seed (troved picks one when omitted).
        #[arg(long)]
        seed: Option<u64>,
        /// The tier, 0 (Novice) to 15 (Uber 12): one world per tier.
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=15))]
        tier: Option<u8>,
    },
    /// Send an account's next logins straight to a world, until troved restarts (for tests;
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

/// A switch's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    /// On.
    On,
    /// Off.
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
    /// Use a class ability once.
    Ability,
    /// Shoot once where it faces.
    Shoot,
    /// Fight the nearest living mob it sees, then the next, until told to stop.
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
    /// Jump where it stands.
    Jump,
    /// Play an emote: sit, stand, wave, sleep, dance, laugh, shrug, cry, pose or bow.
    Emote {
        /// The emote.
        #[arg(value_name = "EMOTE", value_parser = quiet::<Emote>())]
        emote: Emote,
    },
    /// Switch to a class, by its file stem (knight, icemage, ...), granting it to the account
    /// first when it does not own it.
    Class {
        /// The class.
        #[arg(value_name = "CLASS", value_parser = quiet::<ClassName>())]
        class: ClassName,
    },
    /// Walk about at random near where it stands, until told otherwise.
    Wander {
        /// How far from its spot, in blocks (above 0, at most 32).
        #[arg(value_name = "BLOCKS", default_value_t = 6.0)]
        radius: f32,
    },
    /// Equip the first piece of a prefab it holds, as a player's equip.
    Equip {
        /// The piece's prefab.
        #[arg(value_name = "PREFAB", value_parser = quiet::<PrefabPath>())]
        prefab: PrefabPath,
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
}

impl From<ActionArg> for PuppetAction {
    fn from(action: ActionArg) -> Self {
        match action {
            ActionArg::Goto { x, y, z } => Self::Goto { x, y, z },
            ActionArg::Teleport { x, y, z } => Self::Teleport { x, y, z },
            ActionArg::Face { degrees } => Self::Face {
                yaw_degrees: degrees,
            },
            ActionArg::Stop => Self::Stop,
            ActionArg::Attack { seconds } => Self::Attack { seconds },
            ActionArg::Ability => Self::Ability,
            ActionArg::Shoot => Self::Shoot,
            ActionArg::Fight => Self::Fight,
            ActionArg::Follow { entity } => Self::Follow { entity },
            ActionArg::Spawn { mob, count } => Self::Spawn { mob, count },
            ActionArg::Despawn => Self::Despawn,
            ActionArg::Say { text, world } => Self::Say {
                text,
                channel: if world {
                    ChatChannel::World
                } else {
                    ChatChannel::Say
                },
            },
            ActionArg::Jump => Self::Jump,
            ActionArg::Emote { emote } => Self::Emote { emote },
            ActionArg::Class { class } => Self::Class { class },
            ActionArg::Wander { radius } => Self::Wander { radius },
            ActionArg::Equip { prefab } => Self::Equip { prefab },
            ActionArg::World { world } => Self::World { world },
            ActionArg::Style { style } => Self::Style { style },
            ActionArg::Unstyle { style } => Self::Unstyle { style },
        }
    }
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

/// A value parser whose errors never repeat the rejected value, for Glyph ids and names, and for
/// account and token arguments where a Glyph id or an email may be pasted by mistake: none of
/// them may be echoed into terminals or logs.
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
    fn coordinates_parse() {
        assert_eq!(parse_xyz("-10,0,10").unwrap(), [-10, 0, 10]);
        assert_eq!(parse_xyz(" 1, 2 ,3").unwrap(), [1, 2, 3]);
        assert!(parse_xyz("1,2").is_err());
        assert!(parse_xyz("1,2,3,4").is_err());
        assert!(parse_xyz("1,b,3").is_err());
    }

    #[test]
    fn rejected_glyph_ids_are_not_echoed() {
        let error = Cli::try_parse_from(["trovectl", "account", "allow", "someone@example.com"])
            .unwrap_err();
        let text = error.render().to_string();
        assert!(!text.contains("someone@example.com"), "{text}");
        assert!(text.contains("email"), "{text}");

        let error = Cli::try_parse_from([
            "trovectl",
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
            let argv = std::iter::once("trovectl").chain(args.iter().copied());
            let error = Cli::try_parse_from(argv).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::ValueValidation, "{args:?}");
            let text = error.render().to_string();
            assert!(!text.contains("someone@example.com"), "{text}");
        }
        // The accepted forms still parse.
        let cli = Cli::try_parse_from(["trovectl", "import", "arm", "#3"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Import(ImportCommand::Arm { account }) if account.id().unwrap().0 == 3
        ));
    }

    fn puppet(args: &[&str]) -> Result<PuppetCommand, clap::Error> {
        let argv = ["trovectl", "puppet"]
            .into_iter()
            .chain(args.iter().copied());
        Cli::try_parse_from(argv).map(|cli| match cli.command {
            Command::Puppet(command) => command,
            other => panic!("unexpected {other:?}"),
        })
    }

    fn action(args: &[&str]) -> Result<ActionArg, clap::Error> {
        let argv: Vec<&str> = ["act", "7"]
            .into_iter()
            .chain(args.iter().copied())
            .collect();
        puppet(&argv).map(|command| match command {
            PuppetCommand::Act { puppet: 7, action } => action,
            other => panic!("unexpected {other:?}"),
        })
    }

    #[test]
    fn puppet_verbs_parse() {
        match puppet(&[
            "add",
            "--account",
            "#3",
            "--world",
            "hub",
            "--name",
            "Dummy",
            "--visible",
        ])
        .unwrap()
        {
            PuppetCommand::Add {
                account,
                world,
                name,
                visible,
            } => {
                assert_eq!(account.id().unwrap().0, 3);
                assert_eq!(world, Some("hub".parse().unwrap()));
                assert_eq!(name.unwrap().as_str(), "Dummy");
                assert!(visible);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            puppet(&["add", "--account", "3"]).unwrap(),
            PuppetCommand::Add {
                world: None,
                name: None,
                visible: false,
                ..
            }
        ));
        assert!(matches!(puppet(&["list"]).unwrap(), PuppetCommand::List));
        assert!(matches!(
            puppet(&["status", "4"]).unwrap(),
            PuppetCommand::Status { puppet: 4 }
        ));
        assert!(matches!(
            puppet(&["remove", "4"]).unwrap(),
            PuppetCommand::Remove { puppet: 4 }
        ));
        for bad in [
            &["add"][..],
            &["add", "--account", "someone@example.com"],
            &["add", "--account", "3", "--name", "me@example.com"],
            &["status"],
            &["status", "-1"],
            &["remove", "#4"],
            &["act", "4"],
        ] {
            let error = puppet(bad).unwrap_err();
            assert!(
                !error.render().to_string().contains("example.com"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn puppet_actions_parse_with_defaults_and_negative_numbers() {
        assert_eq!(
            action(&["goto", "-10.5", "64", "-3"]).unwrap(),
            ActionArg::Goto {
                x: -10.5,
                y: 64.0,
                z: -3.0
            }
        );
        assert_eq!(
            action(&["teleport", "1", "-2", "3"]).unwrap(),
            ActionArg::Teleport {
                x: 1.0,
                y: -2.0,
                z: 3.0
            }
        );
        assert_eq!(
            action(&["face", "-90"]).unwrap(),
            ActionArg::Face { degrees: -90.0 }
        );
        assert_eq!(
            action(&["attack"]).unwrap(),
            ActionArg::Attack { seconds: 3.0 }
        );
        assert_eq!(
            action(&["attack", "0.5"]).unwrap(),
            ActionArg::Attack { seconds: 0.5 }
        );
        assert_eq!(
            action(&["follow", "70001"]).unwrap(),
            ActionArg::Follow {
                entity: EntityRef::Id(70_001)
            }
        );
        assert_eq!(
            action(&["follow", "Rick"]).unwrap(),
            ActionArg::Follow {
                entity: EntityRef::Name(DisplayName::new("Rick").unwrap())
            }
        );
        assert_eq!(
            action(&["spawn", "tortoise_small"]).unwrap(),
            ActionArg::Spawn {
                mob: MobName::new("tortoise_small").unwrap(),
                count: 1
            }
        );
        assert_eq!(
            action(&["spawn", "trex", "5"]).unwrap(),
            ActionArg::Spawn {
                mob: MobName::new("trex").unwrap(),
                count: 5
            }
        );
        assert_eq!(
            action(&["say", "hello there"]).unwrap(),
            ActionArg::Say {
                text: ChatText::new("hello there").unwrap(),
                world: false
            }
        );
        assert_eq!(
            action(&["say", "--world", "hi"]).unwrap(),
            ActionArg::Say {
                text: ChatText::new("hi").unwrap(),
                world: true
            }
        );
        assert_eq!(
            action(&["emote", "wave"]).unwrap(),
            ActionArg::Emote { emote: Emote::Wave }
        );
        assert_eq!(
            action(&["class", "icemage"]).unwrap(),
            ActionArg::Class {
                class: ClassName::new("icemage").unwrap()
            }
        );
        assert_eq!(
            action(&["wander"]).unwrap(),
            ActionArg::Wander { radius: 6.0 }
        );
        assert_eq!(
            action(&["equip", "equipment/zq_hat"]).unwrap(),
            ActionArg::Equip {
                prefab: PrefabPath::new("equipment/zq_hat").unwrap()
            }
        );
        assert_eq!(
            action(&["world", "novice"]).unwrap(),
            ActionArg::World {
                world: "novice".parse().unwrap()
            }
        );
        assert_eq!(
            action(&["style", "zq_hat_style.blueprint"]).unwrap(),
            ActionArg::Style {
                style: StyleName::new("zq_hat_style.blueprint").unwrap()
            }
        );
        assert_eq!(
            action(&["unstyle", "zq_hat_style.blueprint"]).unwrap(),
            ActionArg::Unstyle {
                style: StyleName::new("zq_hat_style.blueprint").unwrap()
            }
        );
        // A refused line or emote is not echoed back.
        for bad in [
            &["say", "   "][..],
            &["emote", "zqmoonwalk"],
            &["class", "ZqKnight"],
        ] {
            let error = action(bad).unwrap_err().render().to_string();
            assert!(!error.contains("zq") && !error.contains("Zq"), "{error}");
        }
        for (args, expected) in [
            (&["jump"][..], ActionArg::Jump),
            (&["stop"][..], ActionArg::Stop),
            (&["ability"], ActionArg::Ability),
            (&["shoot"], ActionArg::Shoot),
            (&["fight"], ActionArg::Fight),
            (&["despawn"], ActionArg::Despawn),
        ] {
            assert_eq!(action(args).unwrap(), expected);
        }

        for bad in [
            &["dance"][..],
            &["goto", "1", "2"],
            &["goto", "1", "2", "z"],
            &["face"],
            &["follow", "-1"],
            &["spawn"],
            &["spawn", "T-Rex"],
            &["spawn", "trex", "0"],
            &["spawn", "trex", "6"],
            &["stop", "now"],
        ] {
            assert!(action(bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn world_pvp_takes_a_world_and_on_or_off() {
        for (word, state) in [("on", OnOff::On), ("off", OnOff::Off)] {
            let cli = Cli::try_parse_from(["trovectl", "world", "pvp", "hub", word]).unwrap();
            match cli.command {
                Command::World(WorldCommand::Pvp { world, state: got }) => {
                    assert_eq!(world.to_string(), "hub");
                    assert_eq!(got, state);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(Cli::try_parse_from(["trovectl", "world", "pvp", "hub"]).is_err());
        assert!(Cli::try_parse_from(["trovectl", "world", "pvp", "hub", "maybe"]).is_err());
    }

    #[test]
    fn world_protection_takes_a_world_and_on_or_off() {
        for (word, state) in [("on", OnOff::On), ("off", OnOff::Off)] {
            let cli = Cli::try_parse_from(["trovectl", "world", "protection", "1", word]).unwrap();
            match cli.command {
                Command::World(WorldCommand::Protection { world, state: got }) => {
                    assert_eq!(world.to_string(), "#1");
                    assert_eq!(got, state);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(Cli::try_parse_from(["trovectl", "world", "protection", "hub"]).is_err());
        assert!(Cli::try_parse_from(["trovectl", "world", "protection", "hub", "half"]).is_err());
    }

    #[test]
    fn negative_coordinates_and_global_flags_parse() {
        let cli = Cli::try_parse_from([
            "trovectl", "world", "protect", "hub", "--min", "-8,0,-8", "--max", "8,64,8", "--json",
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
