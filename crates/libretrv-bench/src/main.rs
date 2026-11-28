//! trv-bench: trvd's load benchmark. `run` runs the sweep in the scope tools/bench.sh makes;
//! `check` says whether a run could start here and starts nothing; `stop` stops the units a run
//! made, by the names its run.json records; `report` writes a run's report again, and `compare`
//! compares two runs.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use libretrv_bench::folder::{self, RunFolder, SplitFrom};
use libretrv_bench::judge::Limits;
use libretrv_bench::plan::Profile;
use libretrv_bench::preflight::{self, Facts, MAX_CPU_PRESSURE};
use libretrv_bench::report::{self, Run};
use libretrv_bench::run::Options;
use libretrv_bench::units::{self, Split, cpu_list};
use libretrv_bench::walker::Walk;
use libretrv_bench::{ADDRESS, Ports, WORLD_PORTS};

/// LibreTRV load benchmark: players walking in many worlds of the bench's own trvd.
#[derive(Parser)]
#[command(name = "trv-bench", version = concat!(env!("CARGO_PKG_VERSION"), " (LibreTRV)"))]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the sweep: start it with tools/bench.sh, which makes the driver's capped scope.
    Run(RunArgs),
    /// Say whether a benchmark could start here: the run folder, memory, disk, CPUs, ports, the
    /// install, whether the game runs. Starts nothing.
    Check(CheckArgs),
    /// Stop the units a run made, by the names its run.json records: the newest run's by default.
    Stop {
        /// The run's folder, or its name under the runs' folder.
        run: Option<PathBuf>,
        /// Where runs go [default: ~/.local/share/trv/bench].
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Write a run's report.md and summary.csv again from its files and print the report: the
    /// newest run's by default.
    Report {
        /// The run's folder, or its name under the runs' folder.
        run: Option<PathBuf>,
        /// Where runs go [default: ~/.local/share/trv/bench].
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Compare run B with run A step by step, into compare.md and compare.json beside B; runs
    /// whose machine, install, split, CPUs, caps, profile, walk or seed differ only with --force.
    Compare {
        /// Each run's folder, or its name under the runs' folder.
        a: PathBuf,
        b: PathBuf,
        /// Compare runs whose setups differ, and say so at the top.
        #[arg(long)]
        force: bool,
        /// Where runs go [default: ~/.local/share/trv/bench].
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
}

#[derive(Args)]
struct CheckArgs {
    #[command(flatten)]
    setup: Setup,
    /// Also print the split as `key=value` words, for tools/bench.sh.
    #[arg(long)]
    print_split: bool,
}

#[derive(Args)]
struct RunArgs {
    /// What to run; large only with --yes as well.
    #[arg(value_enum, default_value_t = Profile::Standard)]
    profile: Profile,
    #[command(flatten)]
    setup: Setup,
    /// The bench's own release trvd.
    #[arg(
        long,
        value_name = "FILE",
        default_value = "target/agents/bench/release/trvd"
    )]
    trvd: PathBuf,
    /// The run's seed, which the walks and the sampled pairs follow.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// The walkers' disc in blocks [default: the profile's, 64 for smoke, else 256].
    #[arg(long)]
    radius: Option<f32>,
    /// Without the real client's world Ping and SetInput cadence.
    #[arg(long)]
    no_client_cadence: bool,
    /// The players walk on the ground's surface instead of 32 blocks above the spawn.
    #[arg(long)]
    ground: bool,
    /// The players walk rays into fresh land past the pre-explore grid, out to the world's edge,
    /// each on a bearing no ray took before.
    #[arg(long)]
    fresh: bool,
    /// A step's limit `NAME=VALUE`, a field of trv-bench's judge::Limits, e.g.
    /// `staleness_ms=2000`; again for each.
    #[arg(long, value_name = "NAME=VALUE")]
    limit: Vec<String>,
    /// Run the large profile.
    #[arg(long)]
    yes: bool,
}

#[derive(Args)]
struct Setup {
    /// Where runs go [default: ~/.local/share/trv/bench].
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// The game install's Live folder the bench's trvd reads; the default is read from the
    /// current folder, the repo root.
    #[arg(
        long,
        value_name = "DIR",
        default_value = "target/agents/install-457/Live"
    )]
    install: PathBuf,
    /// The protocol/ folder with the build profiles and schemas.
    #[arg(long, value_name = "DIR", default_value = "protocol")]
    protocol: PathBuf,
    /// How trvd and the players share the bench's 6 CPUs, or a potato's 4 (3+1) or 2 (1+1) with
    /// the potato's guards and caps; auto takes what the newest smoke run of this commit
    /// recommends, else 4+2.
    #[arg(long, value_enum, default_value_t = SplitArg::Auto)]
    split: SplitArg,
    /// The bench trvd's AS port.
    #[arg(long, value_name = "PORT", default_value_t = Ports::default().as_port)]
    as_port: u16,
    /// Its first world port.
    #[arg(long, value_name = "PORT", default_value_t = Ports::default().port_base)]
    port_base: u16,
    /// Refuse when the game or another trvd runs, instead of warning.
    #[arg(long)]
    refuse_if_busy: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum SplitArg {
    Auto,
    #[value(name = "4+2")]
    FourTwo,
    #[value(name = "3+3")]
    ThreeThree,
    /// The whole machine.
    #[value(name = "12+4")]
    Machine,
    /// A 4-core potato.
    #[value(name = "3+1")]
    PotatoFour,
    /// A dual-core potato.
    #[value(name = "1+1")]
    PotatoTwo,
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Run(args) => run(&args),
        Command::Check(args) => check(&args),
        Command::Stop { run, out } => stop(run, out.as_deref()),
        Command::Report { run, out } => report(run, out.as_deref()),
        Command::Compare { a, b, force, out } => compare(a, b, force, out.as_deref()),
    };
    result.unwrap_or_else(|error| {
        eprintln!("trv-bench: {error:#}");
        ExitCode::FAILURE
    })
}

fn root(out: Option<&Path>) -> Result<PathBuf> {
    out.map_or_else(folder::default_root, |dir| Ok(dir.to_owned()))
}

/// The run `run` names, a folder or a run's name under the runs' folder; the newest run when it
/// names none.
fn run_dir(run: Option<PathBuf>, out: Option<&Path>) -> Result<PathBuf> {
    match run {
        Some(dir) if dir.is_dir() => Ok(dir),
        Some(name) => Ok(root(out)?.join(name)),
        None => {
            let root = root(out)?;
            let newest = RunFolder::all(&root).pop();
            newest.with_context(|| format!("no run under {}", root.display()))
        }
    }
}

impl Setup {
    fn ports(&self) -> Ports {
        Ports {
            as_port: self.as_port,
            port_base: self.port_base,
        }
    }

    /// The split asked for, or the one the newest smoke run of this commit under `root`
    /// recommends, else 4+2; and where it came from.
    fn split(&self, root: &Path) -> (Split, SplitFrom) {
        match self.split {
            SplitArg::FourTwo => (Split::FourTwo, SplitFrom::Asked),
            SplitArg::ThreeThree => (Split::ThreeThree, SplitFrom::Asked),
            SplitArg::Machine => (Split::Machine, SplitFrom::Asked),
            SplitArg::PotatoFour => (Split::PotatoFour, SplitFrom::Asked),
            SplitArg::PotatoTwo => (Split::PotatoTwo, SplitFrom::Asked),
            SplitArg::Auto => match folder::recommended_split(root, &folder::commit().0) {
                Some(split) => (split, SplitFrom::SmokeRun),
                None => (Split::FourTwo, SplitFrom::Default),
            },
        }
    }
}

fn run(args: &RunArgs) -> Result<ExitCode> {
    if args.profile == Profile::Large && !args.yes {
        for column in Profile::Large.columns() {
            let (name, worlds, ladder) = (column.name, column.worlds, column.ladder);
            println!("{name}: {worlds} worlds, players {ladder:?}");
        }
        println!("the large profile runs up to 3 hours: pass --yes as well");
        return Ok(ExitCode::FAILURE);
    }
    let setup = &args.setup;
    let root = root(setup.out.as_deref())?;
    let (split, split_from) = match setup.split(&root) {
        (_, SplitFrom::SmokeRun | SplitFrom::Default) if args.profile == Profile::Potato => {
            (Split::PotatoFour, SplitFrom::Asked)
        }
        chosen => chosen,
    };
    println!("split {split} ({})", split_from.why());
    let mut limits = Limits::of(split);
    for limit in &args.limit {
        set_limit(&mut limits, limit)?;
    }
    let options = Options {
        profile: args.profile,
        root,
        install: setup.install.clone(),
        protocol: setup.protocol.clone(),
        trvd: args.trvd.clone(),
        split,
        split_from,
        ports: setup.ports(),
        walk: Walk {
            radius: args.radius.unwrap_or(args.profile.windows().radius),
            cadence: !args.no_client_cadence,
            ground: args.ground,
            rays: args.profile.walk().rays || args.fresh,
            fresh: args.fresh,
            ..args.profile.walk()
        },
        seed: args.seed,
        limits,
        refuse_if_busy: setup.refuse_if_busy,
    };
    // The players' runtime: a worker on each of their CPUs.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(split.cpus().1.len())
        .enable_all()
        .build()?;
    runtime.block_on(libretrv_bench::run::run(options))?;
    Ok(ExitCode::SUCCESS)
}

/// Sets the field `NAME` of `limits` to `VALUE`, as `limit` gives them.
fn set_limit(limits: &mut Limits, limit: &str) -> Result<()> {
    let (name, value) = limit.split_once('=').context("a limit is NAME=VALUE")?;
    let mut fields = serde_json::to_value(&*limits)?;
    let field = fields.get_mut(name);
    *field.with_context(|| format!("no limit {name}"))? =
        serde_json::from_str(value).with_context(|| format!("{value} is not a number"))?;
    *limits = serde_json::from_value(fields).with_context(|| format!("{limit} does not fit"))?;
    Ok(())
}

fn check(args: &CheckArgs) -> Result<ExitCode> {
    let setup = &args.setup;
    let root = root(setup.out.as_deref())?;
    let ports = setup.ports();
    let (split, split_from) = setup.split(&root);
    let read = || Facts::read(&root, ports, &setup.install, &setup.protocol);
    let judge = |facts: &Facts| preflight::judge(facts, ports, split, setup.refuse_if_busy);
    let mut facts = read();
    let mut verdict = judge(&facts);
    // A build or dev-checks, and nothing else refused: wait up to 2 minutes for it to end, reading
    // everything again every 10 s.
    for _ in 0..12 {
        let building = facts.cpu_pressure >= MAX_CPU_PRESSURE;
        if !building || verdict.refusals.len() > 1 {
            break;
        }
        println!(
            "CPU pressure {:.1} %: checking again in 10 s",
            facts.cpu_pressure
        );
        std::thread::sleep(Duration::from_secs(10));
        facts = read();
        verdict = judge(&facts);
    }
    let (trvd, bench) = split.cpus();
    let free = facts.disk_free >> 30;
    println!(
        "run folder: {} ({}, {free} GiB free)",
        facts.root.display(),
        facts.root_fs
    );
    println!("memory available: {} GiB", facts.memory_available >> 30);
    println!("CPU pressure: {:.1} % (some avg60)", facts.cpu_pressure);
    let last = ports.port_base.saturating_add(WORLD_PORTS - 1);
    println!(
        "ports: {ADDRESS}:{} and {}-{last}",
        ports.as_port, ports.port_base
    );
    if let Ok(build) = &facts.install {
        println!("install: build {build}");
    }
    let workers = split.trvd_workers();
    let (trvd, bench) = (cpu_list(&trvd), cpu_list(&bench));
    let why = split_from.why();
    println!("split {split} ({why}): trvd on {trvd} with {workers} workers, players on {bench}");
    for warning in &verdict.warnings {
        println!("warning: {warning}");
    }
    for refusal in &verdict.refusals {
        println!("refused: {refusal}");
    }
    if args.print_split {
        let bench_workers = split.cpus().1.len();
        let (high, max) = libretrv_bench::units::Caps::bench(split).memory_gib;
        println!(
            "split={split} trvd_cpus={trvd} trvd_workers={workers} bench_cpus={bench} \
             bench_workers={bench_workers} bench_memory_high={high}G bench_memory_max={max}G"
        );
    }
    let ok = verdict.refusals.is_empty();
    println!("result: {}", if ok { "ok" } else { "refused" });
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn stop(run: Option<PathBuf>, out: Option<&Path>) -> Result<ExitCode> {
    let dir = run_dir(run, out)?;
    let mut failed = false;
    // The newest first: trvd's unit before the driver's scope it is bound to.
    for unit in RunFolder::open(&dir)?.record.units.iter().rev() {
        match units::stop(unit) {
            Ok(end) => println!("{unit}: {end}"),
            Err(error) => {
                println!("{unit}: {error:#}");
                failed = true;
            }
        }
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn report(run: Option<PathBuf>, out: Option<&Path>) -> Result<ExitCode> {
    let run = Run::open(&run_dir(run, out)?)?;
    let path = report::write(&run)?;
    print!("{}", report::markdown(&run));
    println!("written to {}", path.display());
    Ok(ExitCode::SUCCESS)
}

fn compare(a: PathBuf, b: PathBuf, force: bool, out: Option<&Path>) -> Result<ExitCode> {
    let open = |run| Run::open(&run_dir(Some(run), out)?);
    let (a, b) = (open(a)?, open(b)?);
    let comparison = libretrv_bench::compare::compare(&a, &b, force)?;
    print!("{}", libretrv_bench::compare::write(&comparison, &a, &b)?);
    println!("written beside {}", b.dir.display());
    Ok(ExitCode::SUCCESS)
}
