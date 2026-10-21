//! Thin CLI over trove-client for manual and scripted runs against our own server.
//!
//! ```text
//! trove-hc login --as <addr:port> --account-id <n> [--install DIR] [--protocol DIR]
//!                [--secrets DIR] [--build BUILD] [--stay SECS] [--timeout SECS]
//!                [--logout exit|log-off] [--json]
//! trove-hc walk  --as <addr:port> --account-id <n> [same options] [--side BLOCKS]
//!                [--steps N] [--interval-ms MS] [--laps N]
//! trove-hc class --as <addr:port> --account-id <n> [same options] --class N|NAME [--stay SECS]
//! ```
//!
//! The client behaves as the real client did in the S1 capture (see `trove_client::choices`):
//! it answers the AS keepalives with its clock ping and echoes the map-data pings while it
//! waits, and every run ends with the logout notice, a game exit unless `--logout log-off`.
//!
//! `walk` starts where the server put the player (`WORLD_LOCAL_PLAYER_LOADED`) and sends one
//! `MovementUpdate` per step, at the real client's 5 Hz by default. `class` sends `SetClass` with
//! the class as the game client numbers classes on the wire (a number, or a class file stem such
//! as `knight` 0 or `solarion` 17, from the exe's class enum in `trove_client::choices`), then
//! prints the server's replies and the other players' events.
//!
//! The `--as` address passes the destination guard of `trove_client::guard` before anything
//! else happens: before the protocol catalog is read, before any key is loaded, before any
//! socket opens. Only loopback, RFC 1918, CGNAT, `::1` and `fc00::/7` addresses pass, with no
//! override; the world address the server sends later passes the same guard. trove-hc never
//! talks to the official servers (docs/07-test-client.md).
//!
//! The identity is a test account id with a placeholder email and a locally minted ticket; there
//! is no way to give it a real ticket. The framing keys come from the install (as troved loads
//! them) or from a secrets directory, checked against the build profile; they are never printed.
//!
//! Output: the stage trace (messages sent and received per connection, with timings), then
//! events while in game. `--json` prints one JSON object per line with a `kind` of `start`,
//! `stage`, `in_game`, `event`, `moved`, `class`, `error` or `closed`. Exit status 0 on success,
//! 1 on a failure (including a refused destination), 2 on a usage error.

mod keys;
mod output;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use tokio::time::Instant;
use trove_client::{
    CheckedTarget, ClientConfig, ClientError, Event, Logout, Movement, Session, TestIdentity, Vec3,
    choices, guard,
};

use crate::keys::{KeyArgs, Loaded};
use crate::output::Out;

/// How long resolving `--as` may take.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(5);

// No `Debug` on the argument types: they hold the test account id, which is never printed.

/// Headless test client for our own Trove server (troved). Never talks to official servers.
#[derive(Parser)]
#[command(name = "trove-hc", version)]
struct Cli {
    /// Log filter for stderr (tracing env-filter syntax, e.g. `debug` or `trove_client=trace`).
    #[arg(long, global = true, value_name = "FILTER", default_value = "warn")]
    log: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Log in until in game and print the stage trace; optionally stay and print events.
    Login(LoginArgs),
    /// Log in, walk a small square with MovementUpdate events and print other players' events.
    Walk(WalkArgs),
    /// Log in, switch class (SetClass) and print other players' events.
    Class(ClassArgs),
}

#[derive(Args)]
struct Common {
    /// Auth server of our troved, as an address the destination guard allows.
    #[arg(
        long = "as",
        value_name = "ADDR:PORT",
        help = "Auth server of our troved: ip:port, [ipv6]:port or host:port. Must be a loopback or private address"
    )]
    as_addr: String,
    /// Test account id (troved's allow-list must know it).
    #[arg(long, value_name = "N")]
    account_id: u64,
    /// The game install's Live folder: fingerprint it, pick its profile, read the framing keys.
    #[arg(long, value_name = "DIR")]
    install: Option<PathBuf>,
    /// The protocol/ directory with build profiles and schema sets.
    #[arg(long, value_name = "DIR", default_value = "protocol")]
    protocol: PathBuf,
    /// A directory holding framing-p1.yaml; its key and IV must match the profile's digests.
    #[arg(long, value_name = "DIR")]
    secrets: Option<PathBuf>,
    /// The build profile to use when the install does not decide it.
    #[arg(long, value_name = "BUILD")]
    build: Option<String>,
    /// How long each login stage may wait for the server, in seconds.
    #[arg(long, value_name = "SECS", default_value_t = 15)]
    timeout: u64,
    /// How the run ends: the logout notice of a game exit, or of a log off to the menu.
    #[arg(long, value_enum, value_name = "HOW", default_value_t = LogoutArg::Exit)]
    logout: LogoutArg,
    /// Print one JSON object per line.
    #[arg(long)]
    json: bool,
}

/// The logout notice a run ends with.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum LogoutArg {
    /// `AUTH_LOGOUT {0: 1}`, as at the game exit.
    Exit,
    /// `AUTH_LOGOUT {0: 2}`, as at a log off to the menu.
    LogOff,
}

impl From<LogoutArg> for Logout {
    fn from(arg: LogoutArg) -> Self {
        match arg {
            LogoutArg::Exit => Self::Exit,
            LogoutArg::LogOff => Self::LogOff,
        }
    }
}

#[derive(Args)]
struct LoginArgs {
    #[command(flatten)]
    common: Common,
    /// Stay in game this many seconds, answering keepalives and printing events.
    #[arg(long, value_name = "SECS", default_value_t = 0)]
    stay: u64,
}

#[derive(Args)]
struct WalkArgs {
    #[command(flatten)]
    common: Common,
    /// Side of the square, in blocks.
    #[arg(long, value_name = "BLOCKS", default_value_t = 4.0)]
    side: f32,
    /// Steps per side.
    #[arg(long, value_name = "N", default_value_t = 8, value_parser = clap::value_parser!(u32).range(1..=1000))]
    steps: u32,
    /// Milliseconds between steps (the real client sends a MovementUpdate every 205 ms).
    #[arg(long, value_name = "MS", default_value_t = 205, value_parser = clap::value_parser!(u64).range(1..=60_000))]
    interval_ms: u64,
    /// Laps around the square.
    #[arg(long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=1000))]
    laps: u32,
}

#[derive(Args)]
struct ClassArgs {
    #[command(flatten)]
    common: Common,
    /// The class: its number as the game client sends it in SetClass, or its class file stem
    /// (knight, gunslinger, ..., solarion; the 18 classes of the game's class enum).
    #[arg(long, value_name = "N|NAME", allow_negative_numbers = true, value_parser = parse_class)]
    class: i64,
    /// Stay in game this many seconds afterwards, answering keepalives and printing events.
    #[arg(long, value_name = "SECS", default_value_t = 1)]
    stay: u64,
}

/// A class number, or the file stem of a class in the game's class enum.
fn parse_class(text: &str) -> Result<i64, String> {
    if let Ok(number) = text.parse::<i64>() {
        return Ok(number);
    }
    choices::class_number(text).ok_or_else(|| {
        let known: Vec<&str> = choices::CLASS_NUMBERS.iter().map(|(_, n)| *n).collect();
        format!("not a number or a known class name ({})", known.join(", "))
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    init_logging(&cli.log);
    let (name, common) = match &cli.command {
        Command::Login(args) => ("login", &args.common),
        Command::Walk(args) => ("walk", &args.common),
        Command::Class(args) => ("class", &args.common),
    };
    let out = Out::new(common.json);

    // The guard comes first: nothing else happens for a refused destination.
    let target = match guard::resolve(&common.as_addr, RESOLVE_TIMEOUT).await {
        Ok(target) => target,
        Err(error) => {
            out.error(None, &error);
            return ExitCode::FAILURE;
        }
    };

    let loaded = match keys::load(&KeyArgs {
        install: common.install.as_deref(),
        protocol: &common.protocol,
        secrets: common.secrets.as_deref(),
        build: common.build.as_deref(),
    }) {
        Ok(loaded) => loaded,
        Err(error) => {
            out.error(None, &format!("{error:#}"));
            return ExitCode::FAILURE;
        }
    };

    let result = match &cli.command {
        Command::Login(args) => run_login(out, name, target, loaded, args).await,
        Command::Walk(args) => run_walk(out, name, target, loaded, args).await,
        Command::Class(args) => run_class(out, name, target, loaded, args).await,
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(()) => ExitCode::FAILURE,
    }
}

fn init_logging(filter: &str) {
    let filter = tracing_subscriber::EnvFilter::try_new(filter)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

/// Builds the session and logs in, printing the trace. `Err` after printing the failure.
async fn logged_in(
    out: Out,
    name: &str,
    target: CheckedTarget,
    loaded: Loaded,
    common: &Common,
) -> Result<Session, ()> {
    let identity = match TestIdentity::new(common.account_id) {
        Ok(identity) => identity,
        Err(error) => {
            out.error(None, &error);
            return Err(());
        }
    };
    out.start(name, &target, &loaded.profile, loaded.source);
    let mut config = ClientConfig::new(identity, loaded.profile.version_check.value.clone());
    config.timeouts.stage = Duration::from_secs(common.timeout.max(1));
    let mut session = match Session::new(target, loaded.keys, config) {
        Ok(session) => session,
        Err(error) => {
            out.error(None, &error);
            return Err(());
        }
    };
    let result = session.login().await.map(|_| ());
    out.trace(&session);
    match result {
        Ok(()) => {
            out.in_game(&session);
            Ok(session)
        }
        Err(error) => {
            out.error(Some(session.stage()), &error);
            Err(())
        }
    }
}

async fn run_login(
    out: Out,
    name: &str,
    target: CheckedTarget,
    loaded: Loaded,
    args: &LoginArgs,
) -> Result<(), ()> {
    let mut session = logged_in(out, name, target, loaded, &args.common).await?;
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(args.stay))
        .unwrap_or_else(Instant::now);
    let result = print_events_until(out, &mut session, deadline, |_| true).await;
    finish(out, session, args.common.logout, result).await
}

async fn run_walk(
    out: Out,
    name: &str,
    target: CheckedTarget,
    loaded: Loaded,
    args: &WalkArgs,
) -> Result<(), ()> {
    let mut session = logged_in(out, name, target, loaded, &args.common).await?;
    let result = walk(out, &mut session, args).await;
    finish(out, session, args.common.logout, result).await
}

async fn run_class(
    out: Out,
    name: &str,
    target: CheckedTarget,
    loaded: Loaded,
    args: &ClassArgs,
) -> Result<(), ()> {
    let mut session = logged_in(out, name, target, loaded, &args.common).await?;
    let result = async {
        session.switch_class(args.class).await?;
        out.class_sent(session.elapsed_ms(), args.class);
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(args.stay))
            .unwrap_or_else(Instant::now);
        print_events_until(out, &mut session, deadline, |_| true).await
    }
    .await;
    finish(out, session, args.common.logout, result).await
}

/// Prints the events `show` picks until `deadline`, answering the server's liveness messages on
/// the way.
async fn print_events_until(
    out: Out,
    session: &mut Session,
    deadline: Instant,
    mut show: impl FnMut(&Event) -> bool,
) -> Result<(), ClientError> {
    while let Some(event) = session.poll_event(deadline).await? {
        if show(&event) {
            out.event(session.elapsed_ms(), &event);
        }
    }
    Ok(())
}

/// Walks `laps` times around a square of `side` blocks, starting where the server placed the
/// player (or at the origin), printing other players' events between steps.
async fn walk(out: Out, session: &mut Session, args: &WalkArgs) -> Result<(), ClientError> {
    let others =
        |event: &Event| event.is_other_entity() || matches!(event, Event::Disconnected { .. });
    // Events queued during the world load come first.
    print_events_until(
        out,
        session,
        Instant::now() + Duration::from_millis(200),
        others,
    )
    .await?;
    let start = session.own_position().unwrap_or_default();
    let interval = Duration::from_millis(args.interval_ms);
    let path = square(start, args.side, args.steps);
    let mut next = Instant::now();
    let mut step = 0u32;
    for _ in 0..args.laps {
        for (position, direction) in &path {
            next += interval;
            print_events_until(out, session, next, others).await?;
            let speed = args.side / args.steps as f32 / interval.as_secs_f32();
            let movement = Movement {
                position: *position,
                velocity: Vec3::new(direction.x * speed, 0.0, direction.z * speed),
            };
            session.send_movement(&movement).await?;
            step += 1;
            out.moved(session.elapsed_ms(), step, &movement);
        }
    }
    // Let the last replies arrive.
    print_events_until(
        out,
        session,
        Instant::now() + Duration::from_millis(500),
        others,
    )
    .await
}

/// The points of a square walk: `steps` per side, each with its unit direction of travel.
fn square(start: Vec3, side: f32, steps: u32) -> Vec<(Vec3, Vec3)> {
    let corners = [
        (0.0, 0.0),
        (side, 0.0),
        (side, side),
        (0.0, side),
        (0.0, 0.0),
    ];
    let mut points = Vec::new();
    for leg in corners.windows(2) {
        let &[(x0, z0), (x1, z1)] = leg else {
            continue;
        };
        let length = ((x1 - x0) * (x1 - x0) + (z1 - z0) * (z1 - z0))
            .sqrt()
            .max(f32::EPSILON);
        let direction = Vec3::new((x1 - x0) / length, 0.0, (z1 - z0) / length);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let position = Vec3::new(
                start.x + x0 + (x1 - x0) * t,
                start.y,
                start.z + z0 + (z1 - z0) * t,
            );
            points.push((position, direction));
        }
    }
    points
}

/// Ends the session with the logout notice and reports the outcome of the in-game part.
async fn finish<T>(
    out: Out,
    session: Session,
    logout: LogoutArg,
    result: Result<T, ClientError>,
) -> Result<(), ()> {
    let stage = session.stage();
    let summary = session.logout(logout.into()).await;
    match result {
        Ok(_) => {
            out.closed(&summary);
            Ok(())
        }
        Err(error) => {
            out.error(Some(stage), &error);
            out.closed(&summary);
            Err(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    #[test]
    fn square_walk_closes_the_loop() {
        let path = square(Vec3::new(10.0, 64.0, -5.0), 4.0, 2);
        assert_eq!(path.len(), 8);
        assert_eq!(path[1].0, Vec3::new(14.0, 64.0, -5.0));
        assert_eq!(path[3].0, Vec3::new(14.0, 64.0, -1.0));
        assert_eq!(path[7].0, Vec3::new(10.0, 64.0, -5.0));
        assert_eq!(path[0].1, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(path[2].1, Vec3::new(0.0, 0.0, 1.0));
    }

    #[test]
    fn as_is_required_and_parsed() {
        let cli = Cli::try_parse_from([
            "trove-hc",
            "login",
            "--as",
            "127.0.0.1:6560",
            "--account-id",
            "12345678",
            "--stay",
            "3",
            "--json",
        ])
        .expect("parses");
        let Command::Login(args) = cli.command else {
            panic!("login");
        };
        assert_eq!(args.common.as_addr, "127.0.0.1:6560");
        assert_eq!(args.stay, 3);
        assert!(args.common.json);
        assert!(Cli::try_parse_from(["trove-hc", "login", "--account-id", "1"]).is_err());
        let cli = Cli::try_parse_from([
            "trove-hc",
            "class",
            "--as",
            "127.0.0.1:6560",
            "--account-id",
            "1",
            "--class",
            "-3",
        ])
        .expect("parses");
        let Command::Class(args) = cli.command else {
            panic!("class");
        };
        assert_eq!((args.class, args.stay), (-3, 1));
        assert!(args.common.logout == LogoutArg::Exit);
        let cli = Cli::try_parse_from([
            "trove-hc",
            "class",
            "--as",
            "127.0.0.1:6560",
            "--account-id",
            "1",
            "--class",
            "IceMage",
            "--logout",
            "log-off",
        ])
        .expect("parses");
        let Command::Class(args) = cli.command else {
            panic!("class");
        };
        assert_eq!(args.class, 6);
        assert!(args.common.logout == LogoutArg::LogOff);
        assert!(
            Cli::try_parse_from([
                "trove-hc",
                "class",
                "--as",
                "x:1",
                "--account-id",
                "1",
                "--class",
                "dracolyte_ultimate"
            ])
            .is_err(),
            "a class file outside the class enum"
        );
        assert!(
            Cli::try_parse_from(["trove-hc", "class", "--as", "x:1", "--account-id", "1"]).is_err(),
            "--class is required"
        );
        assert!(
            Cli::try_parse_from([
                "trove-hc",
                "walk",
                "--as",
                "x:1",
                "--account-id",
                "1",
                "--steps",
                "0"
            ])
            .is_err()
        );
    }
}
