//! trovectl: admin CLI for troved, speaking the `trove-admin` protocol over troved's admin socket.
//!
//! The binary is a thin wrapper around [`run`], which takes the arguments and the standard
//! streams ([`Io`]) so tests can drive it end to end. Results print as aligned tables, or as
//! JSON with `--json` (one document per RPC result, in the order received).

#![warn(missing_docs)]

pub mod cli;
mod render;

use std::ffi::OsString;
use std::fmt;
use std::io::{self, BufRead, IsTerminal, Write};

use clap::Parser;
use serde::de::DeserializeOwned;
use serde_json::Value;
use trove_admin::results::{
    AccountSummary, ApplyReport, AuditEntry, PendingLogin, ProtectedArea, PuppetStatus,
    WorldSummary,
};
use trove_admin::{
    Aabb, AccountAllowParams, AccountParams, AccountRef, AccountResetProfileParams, AdminClient,
    AllowPendingParams, AuditTailParams, ClientError, GearGrantParams, GemGrantParams,
    ImportApplyParams, ImportSkipParams, InventoryGrantParams, InventoryRemoveParams,
    PuppetActParams, PuppetAddParams, PuppetParams, Request, WorldAssignParams, WorldCreateParams,
    WorldKind, WorldParams, WorldProtectParams, WorldProtectionParams, WorldPvpParams,
    WorldResetParams, WorldTpParams, WorldUnprotectParams,
};

pub use cli::Cli;
use cli::{
    AccountCommand, AuditCommand, Command, GearCommand, GemCommand, ImportCommand, IncludeArg,
    ItemCommand, OnOff, PuppetCommand, WorldCommand,
};

/// Success.
pub const EXIT_OK: u8 = 0;
/// troved answered with an error, the connection failed after connecting, or an
/// `import apply` was not confirmed or its dry run did not match the request.
pub const EXIT_ERROR: u8 = 1;
/// Invalid command line, or a required confirmation flag is missing.
pub const EXIT_USAGE: u8 = 2;
/// The admin socket could not be connected.
pub const EXIT_CONNECT: u8 = 3;

/// The streams [`run`] uses; tests substitute buffers.
pub struct Io<O, E, R> {
    /// Results: tables or JSON.
    pub out: O,
    /// Errors, warnings and the confirmation prompt.
    pub err: E,
    /// Answers to the confirmation prompt.
    pub input: R,
    /// Whether a person can answer the prompt.
    pub interactive: bool,
}

impl Io<io::Stdout, io::Stderr, io::StdinLock<'static>> {
    /// The process's standard streams; interactive when stdin and stderr are terminals.
    pub fn stdio() -> Self {
        let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
        Self {
            out: io::stdout(),
            err: io::stderr(),
            input: io::stdin().lock(),
            interactive,
        }
    }
}

/// Runs one trovectl invocation; `args` includes the program name. Returns the exit code
/// ([`EXIT_OK`], [`EXIT_ERROR`], [`EXIT_USAGE`] or [`EXIT_CONNECT`]).
pub async fn run<I, T, O, E, R>(args: I, io: &mut Io<O, E, R>) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
    O: Write,
    E: Write,
    R: BufRead,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let text = error.render().to_string();
            // Help and version go to stdout and succeed; everything else is a usage error.
            return if error.use_stderr() {
                let _ = io.err.write_all(text.as_bytes());
                EXIT_USAGE
            } else {
                let _ = io.out.write_all(text.as_bytes());
                EXIT_OK
            };
        }
    };
    let outcome = execute(cli, io).await;
    let flushed = io.out.flush();
    match outcome.and(flushed.map_err(Failure::Output)) {
        Ok(()) => EXIT_OK,
        Err(failure) => {
            // Whoever closed our stdout (e.g. `| head`) is not waiting for an explanation.
            let closed_pipe = matches!(&failure, Failure::Output(error) if error.kind() == io::ErrorKind::BrokenPipe);
            if !closed_pipe {
                let _ = writeln!(io.err, "trovectl: {failure}");
            }
            failure.exit_code()
        }
    }
}

/// What to send.
enum Plan {
    /// One request, one printed result.
    Call(Request),
    /// `import apply` without `--dry-run`: dry run, confirmation, then the real apply.
    Apply {
        params: ImportApplyParams,
        confirmed: bool,
    },
}

/// Why an invocation failed.
enum Failure {
    Usage(String),
    Connect(ClientError),
    Call {
        method: &'static str,
        error: ClientError,
    },
    /// The `import apply` preview was not a dry run of the requested apply.
    Preview(&'static str),
    Declined,
    /// The answer to the confirmation prompt could not be read.
    Input(io::Error),
    Output(io::Error),
}

impl Failure {
    fn exit_code(&self) -> u8 {
        match self {
            Self::Usage(_) => EXIT_USAGE,
            Self::Connect(_) => EXIT_CONNECT,
            Self::Call { .. }
            | Self::Preview(_)
            | Self::Declined
            | Self::Input(_)
            | Self::Output(_) => EXIT_ERROR,
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Output(error)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) => f.write_str(message),
            Self::Connect(error) => {
                write!(f, "{error}")?;
                if let ClientError::Connect { source, .. } = error {
                    match source.kind() {
                        io::ErrorKind::PermissionDenied => {
                            f.write_str(" (is this user in the troved-admin group?)")?;
                        }
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
                            f.write_str(" (is troved running? see --socket)")?;
                        }
                        _ => {}
                    }
                }
                Ok(())
            }
            Self::Call { method, error } => {
                write!(f, "{method}: {}", render::clean(&error.to_string()))
            }
            Self::Preview(message) => write!(f, "import.apply: {message}"),
            Self::Declined => f.write_str("aborted; nothing was applied"),
            Self::Input(error) => {
                write!(f, "cannot read the answer ({error}); nothing was applied")
            }
            Self::Output(error) => write!(f, "cannot write output: {error}"),
        }
    }
}

async fn execute<O, E, R>(cli: Cli, io: &mut Io<O, E, R>) -> Result<(), Failure>
where
    O: Write,
    E: Write,
    R: BufRead,
{
    let plan = plan(cli.command)?;
    let mut client = AdminClient::connect(&cli.socket)
        .await
        .map_err(Failure::Connect)?;
    match plan {
        Plan::Call(request) => {
            let value = call(&mut client, &request).await?;
            print_result(&mut io.out, &mut io.err, cli.json, &request, &value)?;
            Ok(())
        }
        Plan::Apply { params, confirmed } => {
            apply_import(&mut client, io, cli.json, params, confirmed).await
        }
    }
}

/// Turns the command line into requests, refusing destructive verbs without their flag.
fn plan(command: Command) -> Result<Plan, Failure> {
    let request = match command {
        Command::Status => Request::Status,
        Command::Account(AccountCommand::List) => Request::AccountList,
        Command::Account(AccountCommand::Allow {
            glyph_account_id,
            name,
        }) => Request::AccountAllow(AccountAllowParams {
            glyph_account_id,
            display_name: name,
        }),
        Command::Account(AccountCommand::Deny { account }) => {
            Request::AccountDeny(AccountParams { account })
        }
        Command::Account(AccountCommand::Pending) => Request::AccountPending,
        Command::Account(AccountCommand::AllowPending { token, name }) => {
            Request::AccountAllowPending(AllowPendingParams {
                token,
                display_name: name,
            })
        }
        Command::Account(AccountCommand::ResetProfile { account, yes }) => {
            if !yes {
                return Err(Failure::Usage(format!(
                    "account reset-profile wipes the characters, inventory, collections and owned \
                     classes of account {account} (a snapshot is kept); re-run with --yes to \
                     confirm"
                )));
            }
            Request::AccountResetProfile(AccountResetProfileParams {
                account,
                confirm: true,
            })
        }
        Command::Import(ImportCommand::Status { account }) => {
            Request::ImportStatus(AccountParams { account })
        }
        Command::Import(ImportCommand::Arm { account }) => {
            Request::ImportArm(AccountParams { account })
        }
        Command::Import(ImportCommand::Cancel { account }) => {
            Request::ImportCancel(AccountParams { account })
        }
        Command::Import(ImportCommand::Skip { account, yes }) => {
            if !yes {
                return Err(Failure::Usage(format!(
                    "import skip marks account {account} as imported with an empty profile, so its \
                     first entrance is never imported from the official servers (a real import \
                     later takes import arm and import apply); re-run with --yes to confirm"
                )));
            }
            Request::ImportSkip(ImportSkipParams {
                account,
                confirm: true,
            })
        }
        Command::Import(ImportCommand::Apply {
            account,
            mode,
            include,
            dry_run,
            yes,
        }) => {
            let params = ImportApplyParams {
                account,
                mode: mode.into(),
                include_cornerstone: include.contains(&IncludeArg::Cornerstone),
                dry_run,
            };
            if !dry_run {
                return Ok(Plan::Apply {
                    params,
                    confirmed: yes,
                });
            }
            Request::ImportApply(params)
        }
        Command::World(WorldCommand::List) => Request::WorldList,
        Command::World(WorldCommand::Create {
            name,
            kind,
            seed,
            tier,
        }) => {
            let kind = kind.map_or(WorldKind::Adventure, WorldKind::from);
            if tier.is_some() && kind != WorldKind::Adventure {
                return Err(Failure::Usage(
                    "a world of a tier is an adventure world: leave --kind out or give adventure"
                        .to_owned(),
                ));
            }
            Request::WorldCreate(WorldCreateParams {
                name,
                kind,
                seed,
                tier,
            })
        }
        Command::World(WorldCommand::Assign { account, world }) => {
            Request::WorldAssign(WorldAssignParams { account, world })
        }
        Command::World(WorldCommand::Tp {
            account,
            world,
            x,
            y,
            z,
        }) => Request::WorldTp(WorldTpParams {
            account,
            world,
            position: match (x, y, z) {
                (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                _ => None,
            },
        }),
        Command::World(WorldCommand::Reset { world, yes }) => {
            if !yes {
                return Err(Failure::Usage(format!(
                    "world reset discards every block edit in world {world}; re-run with --yes to confirm"
                )));
            }
            Request::WorldReset(WorldResetParams {
                world,
                confirm: true,
            })
        }
        Command::World(WorldCommand::Pvp { world, state }) => Request::WorldPvp(WorldPvpParams {
            world,
            enabled: state == OnOff::On,
        }),
        Command::World(WorldCommand::Protection { world, state }) => {
            Request::WorldProtection(WorldProtectionParams {
                world,
                enabled: state == OnOff::On,
            })
        }
        Command::World(WorldCommand::Protect {
            world,
            min,
            max,
            label,
        }) => {
            let aabb = Aabb::new(min, max)
                .map_err(|invalid| Failure::Usage(format!("--min/--max: {invalid}")))?;
            Request::WorldProtect(WorldProtectParams { world, aabb, label })
        }
        Command::World(WorldCommand::Unprotect { world, area_id }) => {
            Request::WorldUnprotect(WorldUnprotectParams { world, area_id })
        }
        Command::World(WorldCommand::Areas { world }) => Request::WorldAreas(WorldParams { world }),
        Command::Puppet(PuppetCommand::Add {
            account,
            world,
            name,
            visible,
        }) => Request::PuppetAdd(PuppetAddParams {
            account,
            world,
            name,
            visible,
        }),
        Command::Puppet(PuppetCommand::List) => Request::PuppetList,
        Command::Puppet(PuppetCommand::Status { puppet }) => {
            Request::PuppetStatus(PuppetParams { puppet })
        }
        Command::Puppet(PuppetCommand::Act { puppet, action }) => {
            Request::PuppetAct(PuppetActParams {
                puppet,
                action: action.into(),
            })
        }
        Command::Puppet(PuppetCommand::Remove { puppet }) => {
            Request::PuppetRemove(PuppetParams { puppet })
        }
        Command::Audit(AuditCommand::Tail { n, action }) => Request::AuditTail(AuditTailParams {
            n,
            action_prefix: action,
        }),
        Command::Item(ItemCommand::Grant {
            account,
            prefab,
            count,
        }) => Request::InventoryGrant(InventoryGrantParams {
            account,
            prefab,
            count,
        }),
        Command::Item(ItemCommand::Remove {
            account,
            container,
            slot,
            count,
        }) => Request::InventoryRemove(InventoryRemoveParams {
            account,
            container,
            slot,
            count,
        }),
        Command::Item(ItemCommand::List { account }) => {
            Request::InventoryList(AccountParams { account })
        }
        Command::Gear(GearCommand::Grant {
            account,
            prefab,
            rarity,
            level,
        }) => Request::GearGrant(GearGrantParams {
            account,
            prefab,
            rarity,
            level,
        }),
        Command::Gem(GemCommand::Grant {
            account,
            prefab,
            tier,
            level,
        }) => Request::GemGrant(GemGrantParams {
            account,
            prefab,
            tier,
            level,
        }),
    };
    request
        .validate()
        .map_err(|error| Failure::Usage(error.message))?;
    Ok(Plan::Call(request))
}

async fn call(client: &mut AdminClient, request: &Request) -> Result<Value, Failure> {
    client.call(request).await.map_err(|error| Failure::Call {
        method: request.method(),
        error,
    })
}

/// `import apply` without `--dry-run`: request and print a dry run, get confirmation (a prompt
/// on a terminal, or `--yes`), then apply.
async fn apply_import<O, E, R>(
    client: &mut AdminClient,
    io: &mut Io<O, E, R>,
    json: bool,
    params: ImportApplyParams,
    confirmed: bool,
) -> Result<(), Failure>
where
    O: Write,
    E: Write,
    R: BufRead,
{
    let preview_request = Request::ImportApply(ImportApplyParams {
        dry_run: true,
        ..params.clone()
    });
    let preview = call(client, &preview_request).await?;
    print_result(&mut io.out, &mut io.err, json, &preview_request, &preview)?;
    io.out.flush()?;
    let report = check_preview(&params, preview)?;

    if !confirmed {
        if !io.interactive {
            return Err(Failure::Usage(
                "not applied: confirming needs a terminal; review the dry run above and re-run \
                 with --yes"
                    .to_owned(),
            ));
        }
        write!(
            io.err,
            "Apply these changes to account {}? [y/N] ",
            render::clean(&report.account.to_string())
        )?;
        io.err.flush()?;
        let mut answer = String::new();
        io.input.read_line(&mut answer).map_err(Failure::Input)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(Failure::Declined);
        }
    }

    // An account named by its display name is applied by the id the dry run answered for, so
    // that what was confirmed is what changes.
    let request = Request::ImportApply(ImportApplyParams {
        account: AccountRef::Id(report.account.id),
        ..params
    });
    let applied = call(client, &request).await?;
    if !json {
        writeln!(io.out)?;
    }
    print_result(&mut io.out, &mut io.err, json, &request, &applied)?;
    Ok(())
}

/// The confirmation is only worth what the preview showed, so the preview must be a dry run of
/// exactly the request about to be applied; otherwise nothing more is sent.
fn check_preview(params: &ImportApplyParams, preview: Value) -> Result<ApplyReport, Failure> {
    let report: ApplyReport = serde_json::from_value(preview).map_err(|_| {
        Failure::Preview(
            "not applied: the dry run did not return an apply report (are trovectl and troved \
             the same version?)",
        )
    })?;
    if !report.dry_run {
        return Err(Failure::Preview(
            "troved did not treat the preview as a dry run (it answered dry_run: false) and may \
             have applied it already; nothing more was sent, check `trovectl import status`",
        ));
    }
    if params
        .account
        .id()
        .is_some_and(|id| id != report.account.id)
        || report.mode != params.mode
        || report.include_cornerstone != params.include_cornerstone
    {
        return Err(Failure::Preview(
            "not applied: the dry run answered for a different account, mode or cornerstone \
             choice than the one requested",
        ));
    }
    Ok(report)
}

fn print_result(
    out: &mut dyn Write,
    err: &mut dyn Write,
    json: bool,
    request: &Request,
    value: &Value,
) -> io::Result<()> {
    if json {
        return print_json(out, value);
    }
    match request {
        Request::Status => show(out, err, value, render::status),
        Request::AccountList => show(out, err, value, |out, list: &Vec<AccountSummary>| {
            render::accounts(out, list)
        }),
        Request::AccountAllow(_) | Request::AccountDeny(_) | Request::AccountAllowPending(_) => {
            show(out, err, value, render::account_change)
        }
        Request::AccountPending => show(out, err, value, |out, list: &Vec<PendingLogin>| {
            render::pending(out, list)
        }),
        Request::AccountResetProfile(_) => show(out, err, value, render::profile_reset),
        Request::ImportStatus(_)
        | Request::ImportArm(_)
        | Request::ImportCancel(_)
        | Request::ImportSkip(_) => show(out, err, value, render::import_status),
        Request::ImportApply(_) => show(out, err, value, render::apply_report),
        Request::WorldList => show(out, err, value, |out, list: &Vec<WorldSummary>| {
            render::worlds(out, list)
        }),
        Request::WorldCreate(_) => show(out, err, value, render::world_created),
        Request::WorldReset(_) => show(out, err, value, render::world_reset),
        Request::WorldPvp(_) => show(out, err, value, render::world_pvp),
        Request::WorldProtection(_) => show(out, err, value, render::world_protection),
        Request::WorldAssign(_) => show(out, err, value, render::world_assigned),
        Request::WorldTp(_) => show(out, err, value, render::world_travel),
        Request::WorldProtect(_) => show(out, err, value, render::area_added),
        Request::WorldUnprotect(_) => show(out, err, value, render::area_removed),
        Request::WorldAreas(_) => show(out, err, value, |out, list: &Vec<ProtectedArea>| {
            render::areas(out, list)
        }),
        Request::PuppetAdd(_) | Request::PuppetStatus(_) | Request::PuppetAct(_) => {
            show(out, err, value, render::puppet)
        }
        Request::PuppetRemove(_) => show(out, err, value, render::puppet_removed),
        Request::PuppetList => show(out, err, value, |out, list: &Vec<PuppetStatus>| {
            render::puppets(out, list)
        }),
        Request::AuditTail(_) => show(out, err, value, |out, list: &Vec<AuditEntry>| {
            render::audit(out, list)
        }),
        Request::InventoryGrant(_)
        | Request::InventoryRemove(_)
        | Request::GearGrant(_)
        | Request::GemGrant(_) => show(out, err, value, render::items_changed),
        Request::InventoryList(_) => show(out, err, value, render::items_held),
    }
}

fn print_json(out: &mut dyn Write, value: &Value) -> io::Result<()> {
    let text = serde_json::to_string_pretty(value)?;
    writeln!(out, "{}", render::terminal_safe_json(&text))
}

/// Renders `value` as a `T`; falls back to raw JSON (with a warning) when it has another shape,
/// e.g. after a version mismatch with troved.
fn show<T, F>(out: &mut dyn Write, err: &mut dyn Write, value: &Value, render: F) -> io::Result<()>
where
    T: DeserializeOwned,
    F: FnOnce(&mut dyn Write, &T) -> io::Result<()>,
{
    match T::deserialize(value) {
        Ok(typed) => render(out, &typed),
        Err(error) => {
            writeln!(
                err,
                "trovectl: warning: unexpected result shape ({}); showing raw JSON",
                render::clean(&error.to_string())
            )?;
            print_json(out, value)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use trove_admin::results::{
        ImportStatus, ServerStatus, WorldProtectionReport, WorldResetReport,
    };

    use super::*;

    #[test]
    fn unexpected_result_shapes_fall_back_to_json() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        print_result(
            &mut out,
            &mut err,
            false,
            &Request::Status,
            &json!({"odd": true}),
        )
        .unwrap();
        assert!(
            String::from_utf8(err)
                .unwrap()
                .contains("unexpected result shape")
        );
        let printed: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(printed, json!({"odd": true}));
    }

    #[test]
    fn typed_results_render_as_text() {
        let status = ServerStatus {
            version: "0.1.0".to_owned(),
            uptime_s: 3_725,
            build_profile: None,
            roles: vec!["as".to_owned(), "admin".to_owned()],
            sessions: vec![],
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let value = serde_json::to_value(&status).unwrap();
        print_result(&mut out, &mut err, false, &Request::Status, &value).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("up 1h 2m 5s"), "{text}");
        assert!(text.contains("roles: as, admin"), "{text}");
        assert!(text.contains("no players connected"), "{text}");
        assert!(err.is_empty());

        let report = WorldResetReport {
            world: WorldSummary {
                id: trove_admin::WorldId(2),
                name: "hub".to_owned(),
                kind: trove_admin::WorldKind::Hub,
                seed: 7,
                areas: 1,
                players: 0,
                pvp: false,
                protection: true,
                tier: None,
            },
            chunk_edits_removed: 12,
            objects_removed: 3,
        };
        let mut out = Vec::new();
        let value = serde_json::to_value(&report).unwrap();
        let request = Request::WorldReset(WorldResetParams {
            world: "hub".parse().unwrap(),
            confirm: true,
        });
        print_result(&mut out, &mut err, false, &request, &value).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "reset world #2 hub: 12 block edits and 3 placed objects discarded\n"
        );

        let mut switched = WorldProtectionReport {
            world: WorldSummary {
                protection: false,
                ..report.world.clone()
            },
            changed: true,
        };
        let request = Request::WorldProtection(WorldProtectionParams {
            world: "hub".parse().unwrap(),
            enabled: false,
        });
        let mut out = Vec::new();
        let value = serde_json::to_value(&switched).unwrap();
        print_result(&mut out, &mut err, false, &request, &value).unwrap();
        switched.changed = false;
        let value = serde_json::to_value(&switched).unwrap();
        print_result(&mut out, &mut err, false, &request, &value).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "protection off in world #2 hub: every block can be mined\n\
             protection off in world #2 hub: every block can be mined (unchanged)\n"
        );
        let mut out = Vec::new();
        let tiered = WorldSummary {
            id: trove_admin::WorldId(3),
            name: "master".to_owned(),
            kind: trove_admin::WorldKind::Adventure,
            tier: Some(3),
            ..report.world.clone()
        };
        let list = serde_json::to_value(vec![report.world.clone(), switched.world, tiered.clone()])
            .unwrap();
        print_result(&mut out, &mut err, false, &Request::WorldList, &list).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.lines().next().unwrap().ends_with("PVP  PROTECTION"),
            "{text}"
        );
        assert!(
            text.lines()
                .next()
                .unwrap()
                .contains("KIND       TIER  SEED"),
            "{text}"
        );
        assert!(text.lines().nth(1).unwrap().ends_with("off  on"), "{text}");
        assert!(text.lines().nth(2).unwrap().ends_with("off  off"), "{text}");
        assert!(
            text.lines()
                .nth(3)
                .unwrap()
                .contains("adventure     3     7"),
            "{text}"
        );
        // A world of a tier is created and an account assigned to it.
        let mut out = Vec::new();
        let value = serde_json::to_value(&tiered).unwrap();
        let create = Request::WorldCreate(WorldCreateParams {
            name: None,
            kind: trove_admin::WorldKind::Adventure,
            seed: None,
            tier: Some(3),
        });
        print_result(&mut out, &mut err, false, &create, &value).unwrap();
        let assignment = trove_admin::results::WorldAssignment {
            account: trove_admin::AccountId(4),
            world: Some(tiered),
        };
        let value = serde_json::to_value(&assignment).unwrap();
        let assign = Request::WorldAssign(WorldAssignParams {
            account: "4".parse().unwrap(),
            world: Some("master".parse().unwrap()),
        });
        print_result(&mut out, &mut err, false, &assign, &value).unwrap();
        let back = trove_admin::results::WorldAssignment {
            world: None,
            ..assignment
        };
        let value = serde_json::to_value(&back).unwrap();
        print_result(&mut out, &mut err, false, &assign, &value).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "created world #3 master (adventure of tier 3, seed 7)\n\
             account #4's next logins go to world #3 master\n\
             account #4's next logins go to the hub\n"
        );
        // A server that predates the switch leaves it out: on.
        let mut old = serde_json::to_value(&report.world).unwrap();
        old.as_object_mut().unwrap().remove("protection");
        assert!(
            serde_json::from_value::<WorldSummary>(old)
                .unwrap()
                .protection
        );
    }

    fn plan_of(args: &[&str]) -> Result<Plan, Failure> {
        let argv = std::iter::once("trovectl").chain(args.iter().copied());
        plan(Cli::try_parse_from(argv).unwrap().command)
    }

    #[test]
    fn world_create_takes_a_name_or_a_tier() {
        let Ok(Plan::Call(request)) = plan_of(&["world", "create", "--tier", "3", "--seed", "9"])
        else {
            panic!("world create --tier did not plan one call");
        };
        assert_eq!(
            request,
            Request::WorldCreate(WorldCreateParams {
                name: None,
                kind: WorldKind::Adventure,
                seed: Some(9),
                tier: Some(3),
            })
        );
        let Ok(Plan::Call(request)) = plan_of(&["world", "create", "forest", "--kind", "hub"])
        else {
            panic!("world create did not plan one call");
        };
        assert_eq!(
            request,
            Request::WorldCreate(WorldCreateParams {
                name: Some("forest".parse().unwrap()),
                kind: WorldKind::Hub,
                seed: None,
                tier: None,
            })
        );
        assert!(matches!(
            plan_of(&["world", "create", "--tier", "0", "--kind", "hub"]),
            Err(Failure::Usage(_))
        ));
        let argv = |args: &[&'static str]| {
            Cli::try_parse_from(std::iter::once("trovectl").chain(args.iter().copied()))
        };
        assert!(argv(&["world", "create", "--tier", "16"]).is_err());
        assert!(argv(&["world", "create", "forest", "--tier", "1"]).is_err());
        assert!(argv(&["world", "create"]).is_err());
        let Ok(Plan::Call(request)) = plan_of(&["world", "assign", "4", "master"]) else {
            panic!("world assign did not plan one call");
        };
        assert_eq!(
            request,
            Request::WorldAssign(WorldAssignParams {
                account: "4".parse().unwrap(),
                world: Some("master".parse().unwrap()),
            })
        );
    }

    #[test]
    fn puppet_commands_plan_one_request_each() {
        let Ok(Plan::Call(request)) = plan_of(&["puppet", "act", "2", "goto", "-1.5", "64", "3"])
        else {
            panic!("puppet act did not plan one call");
        };
        assert_eq!(
            request,
            Request::PuppetAct(PuppetActParams {
                puppet: 2,
                action: trove_admin::PuppetAction::Goto {
                    x: -1.5,
                    y: 64.0,
                    z: 3.0
                },
            })
        );
        let Ok(Plan::Call(request)) = plan_of(&["puppet", "add", "--account", "3"]) else {
            panic!("puppet add did not plan one call");
        };
        assert_eq!(
            request,
            Request::PuppetAdd(PuppetAddParams {
                account: "3".parse().unwrap(),
                world: None,
                name: None,
                visible: false,
            })
        );
        for (args, method) in [
            (&["puppet", "list"][..], "puppet.list"),
            (&["puppet", "status", "2"], "puppet.status"),
            (&["puppet", "remove", "2"], "puppet.remove"),
            (&["puppet", "act", "2", "spawn", "trex", "5"], "puppet.act"),
        ] {
            let Ok(Plan::Call(request)) = plan_of(args) else {
                panic!("{args:?} did not plan one call");
            };
            assert_eq!(request.method(), method);
        }
    }

    #[test]
    fn item_commands_plan_one_request_each() {
        let Ok(Plan::Call(request)) =
            plan_of(&["item", "grant", "3", "placeable/block/primal/yellow", "40"])
        else {
            panic!("item grant did not plan one call");
        };
        assert_eq!(
            request,
            Request::InventoryGrant(InventoryGrantParams {
                account: "3".parse().unwrap(),
                prefab: "placeable/block/primal/yellow".parse().unwrap(),
                count: 40,
            })
        );
        let Ok(Plan::Call(request)) = plan_of(&["item", "grant", "Rick", "item/zq_potion"]) else {
            panic!("item grant without a count did not plan one call");
        };
        assert!(matches!(
            request,
            Request::InventoryGrant(InventoryGrantParams { count: 1, .. })
        ));
        let Ok(Plan::Call(request)) =
            plan_of(&["item", "remove", "3", "chest2", "7", "--count", "2"])
        else {
            panic!("item remove did not plan one call");
        };
        assert_eq!(
            request,
            Request::InventoryRemove(InventoryRemoveParams {
                account: "3".parse().unwrap(),
                container: trove_admin::ContainerName::Chest2,
                slot: 7,
                count: Some(2),
            })
        );
        let Ok(Plan::Call(request)) = plan_of(&[
            "gear",
            "grant",
            "3",
            "equipment/zq_sword",
            "--rarity",
            "7",
            "--level",
            "2",
        ]) else {
            panic!("gear grant did not plan one call");
        };
        assert_eq!(
            request,
            Request::GearGrant(GearGrantParams {
                account: "3".parse().unwrap(),
                prefab: "equipment/zq_sword".parse().unwrap(),
                rarity: 7,
                level: 2,
            })
        );
        // A gem at the prefab's tier and level 1 unless told otherwise.
        let Ok(Plan::Call(request)) = plan_of(&["gem", "grant", "3", "item/gem/zq"]) else {
            panic!("gem grant did not plan one call");
        };
        assert_eq!(
            request,
            Request::GemGrant(GemGrantParams {
                account: "3".parse().unwrap(),
                prefab: "item/gem/zq".parse().unwrap(),
                tier: None,
                level: 1,
            })
        );
        for (args, method) in [
            (&["item", "list", "3"][..], "inventory.list"),
            (&["item", "remove", "3", "bag", "0"], "inventory.remove"),
            (
                &[
                    "gem",
                    "grant",
                    "3",
                    "item/gem/zq",
                    "--tier",
                    "110",
                    "--level",
                    "25",
                ],
                "gem.grant",
            ),
        ] {
            let Ok(Plan::Call(request)) = plan_of(args) else {
                panic!("{args:?} did not plan one call");
            };
            assert_eq!(request.method(), method);
        }
        // Out of range or unreadable: refused by the parser.
        for args in [
            &["item", "grant", "3", "item/zq", "0"][..],
            &["item", "grant", "3", "item/zq", "1000001"],
            &["item", "grant", "3", "../zq"],
            &["item", "remove", "3", "chest7", "0"],
            &["item", "remove", "3", "bag", "0", "--count", "0"],
            &["gear", "grant", "3", "equipment/zq", "--rarity", "32"],
            &[
                "gear",
                "grant",
                "3",
                "equipment/zq",
                "--rarity",
                "1",
                "--level",
                "6",
            ],
            &["gem", "grant", "3", "item/gem/zq", "--tier", "1000"],
            &["gem", "grant", "3", "item/gem/zq", "--level", "0"],
        ] {
            let argv = std::iter::once("trovectl").chain(args.iter().copied());
            assert!(Cli::try_parse_from(argv).is_err(), "{args:?}");
        }
    }

    #[test]
    fn puppet_values_out_of_range_are_usage_errors() {
        for (args, rule) in [
            (
                &["puppet", "act", "2", "goto", "2e6", "0", "0"][..],
                "x must be",
            ),
            (
                &["puppet", "act", "2", "teleport", "0", "inf", "0"],
                "y must be",
            ),
            (
                &["puppet", "act", "2", "teleport", "0", "0", "-1000001"],
                "z must be",
            ),
            (&["puppet", "act", "2", "face", "nan"], "finite angle"),
            (&["puppet", "act", "2", "attack", "0"], "seconds"),
            (&["puppet", "act", "2", "attack", "60.5"], "seconds"),
        ] {
            let Err(Failure::Usage(message)) = plan_of(args) else {
                panic!("{args:?} was not refused");
            };
            assert!(message.contains(rule), "{args:?}: {message}");
        }
    }

    #[test]
    fn import_status_lists_staged_rows() {
        let status = ImportStatus {
            account: trove_admin::results::AccountLabel {
                id: trove_admin::AccountId(3),
                label: Some("Rick".to_owned()),
            },
            state: trove_admin::ImportState::Staged,
            imported_at: None,
            imported_from_build: None,
            staged_rows: [("characters".to_owned(), 5), ("inventory".to_owned(), 10)]
                .into_iter()
                .collect(),
        };
        let mut out = Vec::new();
        render::import_status(&mut out, &status).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "account #3 (Rick): import staged\nstaged rows: characters 5, inventory 10\n"
        );
    }
}
