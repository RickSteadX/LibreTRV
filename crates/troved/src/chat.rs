//! Admin chat commands. A chat line the client sends on the AS (`SD_SEND_CHAT`) that starts with
//! `!` and comes from an account in `admin.chat_accounts` is a command: troved carries it out and
//! answers with a system line on the same AS connection ([`protocol::system_line`]). Every other
//! line, a `!` line of any other account included, is not relayed, as before. An empty
//! `admin.chat_accounts`, the default, turns commands off.
//!
//! | Command | What it does |
//! |---|---|
//! | `!help` | lists the commands and the names `!spawn` takes |
//! | `!where` | the admin's world and position |
//! | `!spawn <name> [count]` | brings 1 to [`MAX_SPAWN_COUNT`] mobs `name` of the mob table ([`protocol::mobs`]) into being beside the admin, for every player of its world and for those who enter later ([`crate::world::host::WorldHost::spawn_objects`]) |
//! | `!despawn` | takes every mob spawned in the admin's world away ([`crate::world::host::WorldHost::despawn_objects`]) |
//!
//! A mob is a copy of a birth the official server sent, from the templates of
//! `world.spawn_templates` ([`crate::SpawnTemplates`]); without them `!spawn` says that none are
//! loaded. Each mob gets a fresh entity id and one for each of its abilities, numbered after it as
//! the official server did, and its activation update follows [`protocol::ACTIVATION_DELAY`]
//! after the births. Command and mob names are matched without regard to case. An unknown command
//! or a bad argument gets a short system line saying so. Chat text is never logged: a command is
//! logged by its name (`unknown` for any other) and its outcome.

use std::collections::BTreeSet;

use tracing::info;
use trove_store::AccountId;

use crate::net::{Conn, ConnError};
use crate::protocol::{self, Mob};
use crate::server::Shared;
use crate::sessions::Session;
use crate::world::host::{OBJECT_OFFSETS, ObjectIds, ObjectRefusal, Whereabouts};

/// Most mobs one `!spawn` places: one per offset of [`OBJECT_OFFSETS`].
pub(crate) const MAX_SPAWN_COUNT: usize = OBJECT_OFFSETS.len();

/// Longest mob name `!spawn` takes; ours.
const MAX_NAME: usize = 32;

const SPAWN_USAGE: &str = "Usage: !spawn <name> [count 1-5]; !help lists the names.";

/// The accounts whose `!` lines are commands (`admin.chat_accounts`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ChatAccounts(BTreeSet<AccountId>);

impl ChatAccounts {
    pub(crate) fn new(accounts: impl IntoIterator<Item = AccountId>) -> Self {
        Self(accounts.into_iter().collect())
    }

    /// Whether chat commands are off.
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The accounts, in id order.
    pub(crate) fn ids(&self) -> impl Iterator<Item = AccountId> + '_ {
        self.0.iter().copied()
    }

    /// The command in a chat line of `account`: `None` when the line holds none, and for every
    /// line of an account that may not give commands (that line is like any other).
    pub(crate) fn command(
        &self,
        account: AccountId,
        text: &str,
    ) -> Option<Result<Command, CommandError>> {
        if self.0.contains(&account) {
            parse(text)
        } else {
            None
        }
    }
}

/// A command troved carries out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Help,
    Where,
    Spawn { mob: &'static Mob, count: usize },
    Despawn,
}

impl Command {
    /// The command's name, for logs.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::Where => "where",
            Self::Spawn { .. } => "spawn",
            Self::Despawn => "despawn",
        }
    }
}

/// Why a `!` line is no command troved carries out; each is answered with a system line.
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
    /// The command's name, for logs (`unknown` for a name troved does not know, never the text).
    fn command(&self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Usage { command, .. } => command,
            Self::UnknownName(_) => "spawn",
        }
    }

    fn reply(&self) -> Reply {
        match self {
            Self::Unknown => Reply::new("unknown command", "Unknown command; !help lists them."),
            Self::Usage { usage, .. } => Reply::new("bad arguments", *usage),
            Self::UnknownName(name) => Reply::new(
                "unknown name",
                format!("Nothing is called {name}; {}", names_line()),
            ),
        }
    }
}

/// The command a chat line holds: `None` for a line that does not start with `!`.
fn parse(text: &str) -> Option<Result<Command, CommandError>> {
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
        parse_spawn(&args)
    } else if is("despawn") {
        bare(Command::Despawn, "Usage: !despawn")
    } else {
        Err(CommandError::Unknown)
    })
}

/// `!spawn <name> [count]`.
fn parse_spawn(args: &[&str]) -> Result<Command, CommandError> {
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
                .filter(|count| (1..=MAX_SPAWN_COUNT).contains(count))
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
    let mob = protocol::mob(&name).ok_or(CommandError::UnknownName(name))?;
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

fn names_line() -> String {
    let names: Vec<&str> = protocol::mobs().iter().map(|mob| mob.name).collect();
    format!("!spawn takes {}.", names.join(", "))
}

fn help_text() -> String {
    format!(
        "Commands: !help, !where, !spawn <name> [count 1-{MAX_SPAWN_COUNT}], !despawn. {}",
        names_line()
    )
}

const NOT_IN_WORLD: &str = "You are not in a world.";
const SHUTTING_DOWN: &str = "troved is shutting down.";

/// Carries out a command of `account`'s player.
async fn run(shared: &Shared, account: AccountId, command: Command) -> Reply {
    match command {
        Command::Help => Reply::new("listed", help_text()),
        Command::Where => {
            let found = shared
                .store
                .call_world(move |_, world| world.whereabouts(account))
                .await;
            match found {
                Ok(Some(at)) => Reply::new("reported", where_text(&at)),
                Ok(None) => Reply::new("not in a world", NOT_IN_WORLD),
                Err(_) => Reply::new("shutting down", SHUTTING_DOWN),
            }
        }
        Command::Spawn { mob, count } => spawn(shared, account, mob, count).await,
        Command::Despawn => {
            let removed = shared
                .store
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
pub(crate) async fn run_line(shared: &Shared, account: AccountId, line: &str) -> String {
    let reply = match parse(line) {
        None => Reply::new("no command", "Not a command; commands start with !."),
        Some(Err(error)) => error.reply(),
        Some(Ok(command)) => run(shared, account, command).await,
    };
    reply.text
}

/// `!spawn`: the mob's template, fresh ids, the births, then the activations
/// [`protocol::ACTIVATION_DELAY`] later to the same players (module docs).
async fn spawn(shared: &Shared, account: AccountId, mob: &'static Mob, count: usize) -> Reply {
    let Some(templates) = shared.spawn_templates.as_ref() else {
        return Reply::new(
            "no templates",
            "No spawn templates are loaded (world.spawn_templates).",
        );
    };
    let Some(template) = mob.templates.iter().find_map(|path| templates.get(path)) else {
        return Reply::new(
            "no template",
            format!("No spawn template for {} is loaded.", mob.name),
        );
    };
    // Ids are taken before the host knows whether the player is in a world; ids are plenty, so
    // a refusal may waste a few.
    let ids: Vec<ObjectIds> = (0..count)
        .map(|_| ObjectIds {
            entity: shared.next_entity_id(),
            abilities: (0..template.abilities())
                .map(|_| shared.next_entity_id())
                .collect(),
        })
        .collect();
    let activates = template.activation().is_some();
    let spawned = shared
        .store
        .call_world(move |_, world| world.spawn_objects(account, mob, &template, &ids))
        .await;
    let spawned = match spawned {
        Ok(Ok(spawned)) => spawned,
        Ok(Err(refusal)) => return refused(&refusal),
        Err(_) => return Reply::new("shutting down", SHUTTING_DOWN),
    };
    let placed = spawned.entities.len();
    let told = spawned.told.len();
    if activates {
        tokio::time::sleep(protocol::ACTIVATION_DELAY).await;
        let entities: Vec<u64> = spawned.entities.iter().map(|(entity, _)| *entity).collect();
        let (world, sessions) = (spawned.world, spawned.told);
        if shared
            .store
            .call_world(move |_, host| host.activate_objects(world, &entities, &sessions))
            .await
            .is_err()
        {
            return Reply::new("shutting down", SHUTTING_DOWN);
        }
    }
    Reply::new(
        "spawned",
        format!(
            "Spawned {placed} {} beside you, shown to {told} player(s) here.",
            mob.name
        ),
    )
}

fn refused(refusal: &ObjectRefusal) -> Reply {
    match refusal {
        ObjectRefusal::NotInWorld => Reply::new("not in a world", NOT_IN_WORLD),
        ObjectRefusal::Full { held } => Reply::new(
            "world full",
            format!("This world holds {held} spawned mobs, the most it keeps; !despawn first."),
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

/// Answers a `!` line of an account in `admin.chat_accounts`: carries the command out, logs its
/// name and outcome, and sends the answer as a system line on the AS connection.
pub(crate) async fn answer(
    shared: &Shared,
    conn: &mut Conn,
    session: &Session,
    parsed: Result<Command, CommandError>,
) -> Result<(), ConnError> {
    let account = session.account.id;
    let (command, reply) = match parsed {
        Ok(command) => (command.name(), run(shared, account, command).await),
        Err(error) => (error.command(), error.reply()),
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

    fn spawn(name: &str, count: usize) -> Option<Result<Command, CommandError>> {
        Some(Ok(Command::Spawn {
            mob: protocol::mob(name).unwrap(),
            count,
        }))
    }

    fn usage(command: &'static str) -> Option<Result<Command, CommandError>> {
        let usage = match command {
            "spawn" => SPAWN_USAGE,
            "help" => "Usage: !help",
            "where" => "Usage: !where",
            _ => "Usage: !despawn",
        };
        Some(Err(CommandError::Usage { command, usage }))
    }

    #[test]
    fn commands_parse_without_regard_to_case() {
        assert_eq!(parse("!help"), Some(Ok(Command::Help)));
        assert_eq!(parse("!WHERE"), Some(Ok(Command::Where)));
        assert_eq!(parse("!despawn  "), Some(Ok(Command::Despawn)));
        assert_eq!(parse("!spawn fae"), spawn("fae", 1));
        assert_eq!(
            parse("!Spawn  Tortoise_Small   5"),
            spawn("tortoise_small", 5)
        );
        assert_eq!(parse("!spawn trex 3\n"), spawn("trex", 3));
    }

    #[test]
    fn other_lines_are_no_commands() {
        for line in ["hello", "", " !help", "help!", "¡help"] {
            assert_eq!(parse(line), None, "{line:?}");
        }
    }

    #[test]
    fn unknown_commands_and_bad_arguments_are_answered() {
        for line in ["!", "! help", "!helpme", "!spawnx fae", "!\u{1b}[31m"] {
            assert_eq!(parse(line), Some(Err(CommandError::Unknown)), "{line:?}");
        }
        assert_eq!(parse("!help me"), usage("help"));
        assert_eq!(parse("!where now"), usage("where"));
        assert_eq!(parse("!despawn all"), usage("despawn"));
        for line in [
            "!spawn",
            "!spawn fae 0",
            "!spawn fae 6",
            "!spawn fae -1",
            "!spawn fae two",
            "!spawn fae 1 2",
            "!spawn np/c",
            "!spawn fäe",
        ] {
            assert_eq!(parse(line), usage("spawn"), "{line:?}");
        }
        let long = format!("!spawn {}", "a".repeat(MAX_NAME + 1));
        assert_eq!(parse(&long), usage("spawn"));
        assert_eq!(
            parse("!spawn Nobody 2"),
            Some(Err(CommandError::UnknownName("nobody".to_owned())))
        );
    }

    #[test]
    fn errors_are_logged_by_command_name_only() {
        assert_eq!(CommandError::Unknown.command(), "unknown");
        let Some(Err(error)) = parse("!spawn nobody") else {
            panic!("an unknown name");
        };
        assert_eq!(error.command(), "spawn");
        let reply = error.reply();
        assert_eq!(reply.outcome, "unknown name");
        assert!(reply.text.contains("nobody"), "{}", reply.text);
        assert!(
            reply
                .text
                .contains("fae, spider, tortoise, tortoise_small, hoppet, howlug, trex"),
            "{}",
            reply.text
        );
        let reply = CommandError::Unknown.reply();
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
            admins.command(AccountId(3), "!where"),
            Some(Ok(Command::Where))
        );
        assert_eq!(
            admins.command(AccountId(1), "!nonsense"),
            Some(Err(CommandError::Unknown))
        );
        assert_eq!(admins.command(AccountId(1), "hello"), None);
        // Anyone else's `!` lines are chat like any other, unknown commands included.
        for line in ["!where", "!spawn fae 5", "!nonsense"] {
            assert_eq!(admins.command(AccountId(2), line), None, "{line}");
        }
        // Empty: commands are off.
        let off = ChatAccounts::default();
        assert!(off.is_empty());
        assert_eq!(off.command(AccountId(1), "!help"), None);
    }

    #[test]
    fn the_help_lists_every_command_and_name() {
        let help = help_text();
        for word in ["!help", "!where", "!spawn <name> [count 1-5]", "!despawn"] {
            assert!(help.contains(word), "{help}");
        }
        for mob in protocol::mobs() {
            assert!(help.contains(mob.name), "{help}");
        }
        assert_eq!(MAX_SPAWN_COUNT, 5);
    }
}
