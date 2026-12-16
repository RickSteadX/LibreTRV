//! The `trvd` binary: `trvd [--config PATH]` runs the server, `trvd check-config` checks
//! a configuration, `trvd content-pack --out DIR` writes a content pack of its install, `trvd
//! auth init` writes the keys of trvd's own accounts. The work is in the `trvd` library.
//!
//! Exit status: 0 after SIGTERM or SIGINT or an admin's shutdown, 1 when startup failed or trvd
//! stopped on its own (its admin endpoint failed; systemd's `Restart=on-failure` then restarts
//! it), 2 for a configuration or command-line problem, 75 after an admin's shutdown that asked
//! for a restart (`trvctl server shutdown --restart`; systemd restarts it too).

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use clap::Parser;
use libretrvd::cli::{AuthCommand, Cli, Command};
use libretrvd::notify::StartGrace;
use libretrvd::{Config, Notifier, ServerBuilder, SystemdNotifier, logging, startup};
use tracing::{error, info, warn};

/// Configuration or command-line problem.
const EXIT_CONFIG: u8 = 2;
/// Startup or runtime failure.
const EXIT_FAILURE: u8 = 1;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut stdout = std::io::stdout();
    let done = match &cli.command {
        Some(Command::CheckConfig) => startup::check_config(&cli.config, &mut stdout),
        Some(Command::ContentPack { out }) => {
            libretrvd::content_pack::write_content_pack(&cli.config, out, &mut stdout)
        }
        Some(Command::Auth(command)) => {
            let config = match Config::load(&cli.config) {
                Ok(config) => config,
                Err(error) => {
                    eprintln!("trvd: {error}");
                    return ExitCode::from(EXIT_CONFIG);
                }
            };
            match command {
                AuthCommand::Init { force } => {
                    libretrvd::identity_init(&config.auth.secrets_dir, *force, &mut stdout)
                }
                AuthCommand::Kit { out } => libretrvd::write_launch_kit(&config, out, &mut stdout),
            }
        }
        None => return run(&cli),
    };
    if done {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_FAILURE)
    }
}

fn run(cli: &Cli) -> ExitCode {
    let config = match Config::load(&cli.config) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("trvd: {error}");
            return ExitCode::from(EXIT_CONFIG);
        }
    };
    let exemptions = logging::Exemptions::from_config(&cli.config, &config);
    let telemetry = config.telemetry.enabled;
    if let Err(error) = logging::init_with(
        &config.logging.level,
        config.logging.format,
        exemptions,
        telemetry,
    ) {
        eprintln!("trvd: {error}");
        return ExitCode::from(EXIT_CONFIG);
    }
    if telemetry {
        libretrvd::telemetry::install_panic_hook();
    }
    for warning in config.warnings() {
        warn!(key = %warning.key, "{}", warning.message);
    }
    match startup::raise_open_files() {
        Ok(Some(open_files)) => info!(open_files, "open-file limit"),
        Ok(None) => info!("open-file limit: unlimited"),
        Err(error) => warn!(%error, "the open-file limit could not be raised to the hard limit"),
    }
    let notifier: Arc<dyn Notifier> = Arc::new(SystemdNotifier);
    notifier.status("starting: checking the install and the protocol profile");
    // Until every listener is bound: a cold start on a small machine is slow.
    let grace = StartGrace::start(Arc::clone(&notifier));
    // The hub entry with the players trvd builds: refused on the placeholder content, which
    // builds none.
    let loaded = startup::prepare(&config)
        .and_then(|prepared| prepared.world_entry().map(|entry| (prepared, entry)));
    let (prepared, entry) = match loaded {
        Ok(loaded) => loaded,
        Err(error) => {
            error!("{error}");
            notifier.status(&format!("failed: {error}"));
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("trvd")
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            error!(%error, "cannot start the async runtime");
            return ExitCode::from(EXIT_FAILURE);
        }
    };
    let version_check = prepared.profile.version_check.value.clone();
    let build = prepared.profile.build.clone();
    let source = libretrvd::reload::ConfigSource {
        path: cli.config.clone(),
        config: config.clone(),
        build: libretrvd::reload::Build::of(&prepared.fingerprint, &build),
    };
    let outcome = runtime.block_on(async move {
        let mut builder =
            ServerBuilder::from_config(&config, prepared.keys, version_check, Some(build))?
                .reload_from(source)
                .auth(prepared.auth)
                .world_content(prepared.content)
                .hub_entry(entry)
                .notifier(Arc::clone(&notifier));
        if let Some(mobs) = prepared.mobs {
            builder = builder.mobs(mobs);
        }
        if let Some(decorations) = prepared.decorations {
            builder = builder.decorations(decorations);
        }
        if let Some(dungeons) = prepared.dungeons {
            builder = builder.dungeons(dungeons);
        }
        if let Some(arrival) = prepared.sky_arrival {
            builder = builder.sky_arrival(arrival);
        }
        if let Some(plaza) = prepared.hub_plaza {
            builder = builder.hub_plaza(plaza);
        }
        if let Some(marker) = prepared.sky_marker {
            builder = builder.sky_marker(marker);
        }
        if let Some(pads) = prepared.spawn_shrines {
            builder = builder.spawn_shrines(pads);
        }
        if let Some(rooms) = prepared.delve_rooms {
            builder = builder.delve_rooms(rooms);
        }
        builder = builder.geode_caves(config.world.geode_caves);
        builder = builder
            .everdark(config.world.everdark)
            .drowned(config.world.drowned)
            .skylands(config.world.skylands);
        if let Some(kits) = prepared.cave_kits {
            builder = builder.cave_kits(kits);
        }
        if let Some(tower) = prepared.tower {
            builder = builder.tower(tower);
        }
        if let Some(data) = prepared.store {
            builder = builder.store_data(data);
        }
        if let Some(columns) = prepared.map_columns {
            builder = builder.map_columns(columns);
        }
        if let Some(geode) = prepared.geode_hub {
            builder = builder.geode_hub(geode);
        }
        let server = builder.start().await?;
        drop(grace);
        let restart = server.restart_flag();
        let stopped = server.run_until(shutdown_signal()).await;
        Ok::<_, libretrvd::StartError>(stopped.map(|()| restart.load(Ordering::Relaxed)))
    });
    match outcome {
        Ok(Ok(true)) => {
            info!("trvd stopped for a restart");
            ExitCode::from(libretrvd::EXIT_RESTART)
        }
        Ok(Ok(false)) => ExitCode::SUCCESS,
        Ok(Err(stopped)) => {
            error!("trvd stopped on its own: {stopped}");
            ExitCode::from(EXIT_FAILURE)
        }
        Err(error) => {
            error!("{error}");
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

/// Completes at SIGTERM or SIGINT.
async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => {
            tokio::select! {
                _ = terminate.recv() => info!("SIGTERM received"),
                result = tokio::signal::ctrl_c() => match result {
                    Ok(()) => info!("SIGINT received"),
                    Err(error) => error!(%error, "cannot wait for SIGINT"),
                },
            }
        }
        Err(error) => {
            error!(%error, "cannot listen for SIGTERM; only SIGINT stops trvd");
            if let Err(error) = tokio::signal::ctrl_c().await {
                error!(%error, "cannot wait for SIGINT either");
                std::future::pending::<()>().await;
            }
        }
    }
}
