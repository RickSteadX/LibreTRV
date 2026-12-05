//! trv-dungeon-sweep: every overworld dungeon kit spawned in a trvd of its own, its boss killed
//! and its portals checked as a test-client player is sent them (`libretrv_bench::dungeons`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use libretrv_bench::dungeons::{Options, sweep};

/// LibreTRV dungeon sweep: each dungeon's exit portal, and a way into a sealed boss room; with
/// `--tower`, each Shadow Tower room played through to its Pinnacle's vault.
#[derive(Parser)]
#[command(name = "trv-dungeon-sweep", version = concat!(env!("CARGO_PKG_VERSION"), " (LibreTRV)"))]
struct Cli {
    /// The trvd binary to run (a release build is much quicker).
    #[arg(long)]
    trvd: PathBuf,
    /// The install's `Live` folder.
    #[arg(long)]
    install: PathBuf,
    /// The repo's `protocol/` folder.
    #[arg(long, default_value = "protocol")]
    protocol: PathBuf,
    /// The kits' folder trvd's `world.dungeons` names.
    #[arg(long)]
    dungeons: Option<PathBuf>,
    /// The dungeon archive's folder (`world.dungeon_archive`).
    #[arg(long)]
    archive: Option<PathBuf>,
    /// The cut lairs' folder (`world.lairs`).
    #[arg(long)]
    lairs: Option<PathBuf>,
    /// The run's folder, made new: trvd.yaml, trvd.db, trvd.log and sweep.tsv.
    #[arg(long)]
    out: PathBuf,
    /// Only these kits, by name (repeat it).
    #[arg(long = "kit")]
    kits: Vec<String>,
    /// Every event live, so that the events' kits are swept too.
    #[arg(long)]
    events: bool,
    /// The Shadow Tower's room kits instead, each at every difficulty as a run of its room then
    /// a floor's Pinnacle (`libretrv_bench::dungeons::tower`).
    #[arg(long)]
    tower: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let options = Options {
        trvd: cli.trvd,
        install: cli.install,
        protocol: cli.protocol,
        dungeons: cli.dungeons,
        archive: cli.archive,
        lairs: cli.lairs,
        out: cli.out,
        only: cli.kits,
        events: cli.events,
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("trv-dungeon-sweep: {error}");
            return ExitCode::FAILURE;
        }
    };
    if cli.tower {
        return match runtime.block_on(libretrv_bench::dungeons::tower::sweep(&options)) {
            Ok(rows)
                if rows
                    .iter()
                    .all(libretrv_bench::dungeons::tower::Row::passes) =>
            {
                ExitCode::SUCCESS
            }
            Ok(_) => ExitCode::from(1),
            Err(error) => {
                eprintln!("trv-dungeon-sweep: {error:#}");
                ExitCode::from(2)
            }
        };
    }
    match runtime.block_on(sweep(&options)) {
        Ok(rows) if rows.iter().all(libretrv_bench::dungeons::Row::passes) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(1),
        Err(error) => {
            eprintln!("trv-dungeon-sweep: {error:#}");
            ExitCode::from(2)
        }
    }
}
