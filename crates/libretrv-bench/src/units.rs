//! The systemd user units a run makes, all named `trv-bench-...` and all in the
//! `trv_bench.slice` slice at idle CPU weight: trvd's service, bound to the driver's scope,
//! after its check-config; their caps read back from their cgroups and /proc before any login;
//! and their stop by recorded name only, never by pid or pattern.

use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::column::Column;
use crate::folder::RunFolder;

/// The start of every unit name the bench makes.
pub const PREFIX: &str = "trv-bench-";
/// The slice, directly under the user manager, so its idle weight counts against every app and
/// terminal. No dash in its name: systemd puts `a-b.slice` inside `a.slice`, which would compete
/// with them at the default weight.
pub const SLICE: &str = "trv_bench.slice";
/// trvd's nice value, absolute.
pub const NICE: i32 = 19;

/// How trvd and the players share the bench's 6 logical CPUs, cores 5, 6 and 7 with their SMT
/// siblings n + 8, the other 10 untouched; or the whole machine's 16; or on a potato, a 4-core
/// board (a Raspberry Pi 4) or a dual-core laptop, all of its CPUs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Split {
    /// trvd on cores 6 and 7, the players on core 5.
    #[serde(rename = "4+2")]
    FourTwo,
    /// trvd on cores 0 to 5, the players on cores 6 and 7, all 16 logical CPUs.
    #[serde(rename = "12+4")]
    Machine,
    /// trvd on core 6 and half of core 7, the players on core 5 and the other half of core 7.
    #[serde(rename = "3+3")]
    ThreeThree,
    /// A 4-core potato: trvd on CPUs 0 to 2, the players on CPU 3.
    #[serde(rename = "3+1")]
    PotatoFour,
    /// A dual-core potato: trvd on CPU 0, the players on CPU 1.
    #[serde(rename = "1+1")]
    PotatoTwo,
}

impl Split {
    /// trvd's logical CPUs and the players', each sorted. The players run a tokio worker on each
    /// of theirs.
    pub fn cpus(self) -> (Vec<u32>, Vec<u32>) {
        match self {
            Self::FourTwo => (vec![6, 7, 14, 15], vec![5, 13]),
            Self::ThreeThree => (vec![6, 7, 14], vec![5, 13, 15]),
            Self::Machine => ((0..6).chain(8..14).collect(), vec![6, 7, 14, 15]),
            Self::PotatoFour => (vec![0, 1, 2], vec![3]),
            Self::PotatoTwo => (vec![0], vec![1]),
        }
    }

    /// trvd's tokio workers: one of its CPUs stays for the world thread, and at least one
    /// worker; on the whole machine, a third of them, the others for its world and ground
    /// threads.
    pub fn trvd_workers(self) -> usize {
        match self {
            Self::Machine => self.cpus().0.len() / 3,
            _ => (self.cpus().0.len() - 1).max(1),
        }
    }

    /// Whether it is a potato's, with a potato's guards ([`crate::preflight::guards`]) and caps.
    pub fn potato(self) -> bool {
        matches!(self, Self::PotatoFour | Self::PotatoTwo)
    }
}

impl fmt::Display for Split {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FourTwo => "4+2",
            Self::ThreeThree => "3+3",
            Self::Machine => "12+4",
            Self::PotatoFour => "3+1",
            Self::PotatoTwo => "1+1",
        })
    }
}

/// `cpus` as systemd and the kernel write a CPU list: `6,7,14,15`.
pub fn cpu_list(cpus: &[u32]) -> String {
    let cpus: Vec<String> = cpus.iter().map(u32::to_string).collect();
    cpus.join(",")
}

/// A kernel CPU list (`0-3,8,10-11`), sorted.
pub fn parse_cpu_list(text: &str) -> Option<Vec<u32>> {
    let mut cpus = Vec::new();
    for part in text.trim().split(',').filter(|part| !part.is_empty()) {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        cpus.extend(first.parse::<u32>().ok()?..=last.parse().ok()?);
    }
    cpus.sort_unstable();
    Some(cpus)
}

/// What a unit may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caps {
    /// Its logical CPUs, sorted, with a CPU quota of 100 % of each as a backstop.
    pub cpus: Vec<u32>,
    /// `MemoryHigh` and `MemoryMax`, in GiB, with no swap.
    pub memory_gib: (u64, u64),
    /// `TasksMax`, for a service.
    pub tasks: Option<u32>,
}

impl Caps {
    /// trvd's: its CPUs of `split`, 4 GiB high, 5 GiB at most, 1024 tasks; on the whole
    /// machine 12 GiB high, 16 at most, 4096 tasks; on a potato 1 GiB high, 2 at most.
    pub fn trvd(split: Split) -> Self {
        let cpus = split.cpus().0;
        let (memory_gib, tasks) = match split {
            Split::Machine => ((12, 16), 4096),
            Split::FourTwo | Split::ThreeThree => ((4, 5), 1024),
            Split::PotatoFour | Split::PotatoTwo => ((1, 2), 1024),
        };
        Self {
            cpus,
            memory_gib,
            tasks: Some(tasks),
        }
    }

    /// The driver's, the players among it: their CPUs of `split`, 2 GiB high, 3 GiB at most; on
    /// the whole machine 4 and 6; on a potato 1 and 1.
    pub fn bench(split: Split) -> Self {
        let cpus = split.cpus().1;
        let memory_gib = match split {
            Split::Machine => (4, 6),
            Split::FourTwo | Split::ThreeThree => (2, 3),
            Split::PotatoFour | Split::PotatoTwo => (1, 1),
        };
        Self {
            cpus,
            memory_gib,
            tasks: None,
        }
    }

    /// The unit's properties: idle weight and the caps.
    pub fn properties(&self) -> Vec<String> {
        let (high, max) = self.memory_gib;
        let mut properties = vec![
            "CPUWeight=idle".to_owned(),
            format!("AllowedCPUs={}", cpu_list(&self.cpus)),
            format!("CPUQuota={}%", 100 * self.cpus.len()),
            format!("MemoryHigh={high}G"),
            format!("MemoryMax={max}G"),
            "MemorySwapMax=0".to_owned(),
        ];
        properties.extend(self.tasks.map(|tasks| format!("TasksMax={tasks}")));
        properties
    }
}

/// The scope tools/bench.sh runs the driver of the run of `stamp` in.
pub fn driver_unit(stamp: &str) -> String {
    format!("{PREFIX}{stamp}-driver.scope")
}

/// trvd's service for one column.
#[derive(Debug, Clone, Copy)]
pub struct TrvdUnit<'a> {
    /// The run's stamp, which names its units.
    pub stamp: &'a str,
    /// The column trvd serves.
    pub column: &'a Column,
    /// Which CPUs trvd gets.
    pub split: Split,
    /// The bench's own trvd binary.
    pub trvd: &'a Path,
    /// The run's time cap.
    pub cap: Duration,
}

impl TrvdUnit<'_> {
    /// `trv-bench-<stamp>-<column>.service`.
    pub fn name(&self) -> String {
        format!("{PREFIX}{}-{}.service", self.stamp, self.column.name)
    }

    /// The name of its check-config's unit.
    pub fn check_name(&self) -> String {
        format!("{PREFIX}{}-{}-check.service", self.stamp, self.column.name)
    }

    /// The `systemd-run` command line that starts trvd, bound to the driver's scope so it stops
    /// when the driver dies, with room for 65,536 files, its output in the column's log, 40 s to
    /// stop before SIGKILL, and an end of its own 10 minutes past the cap.
    pub fn command(&self) -> Vec<String> {
        let driver = driver_unit(self.stamp);
        let log = self.column.log().display().to_string();
        let properties = [
            format!("BindsTo={driver}"),
            format!("After={driver}"),
            "LimitNOFILE=65536".to_owned(),
            format!("RuntimeMaxSec={}", self.cap.as_secs() + 600),
            "TimeoutStopSec=40".to_owned(),
            format!("StandardOutput=append:{log}"),
            format!("StandardError=append:{log}"),
        ];
        self.systemd_run(&self.name(), &[], &properties, &[])
    }

    /// The command line of `trvd check-config` on the column's trvd.yaml, a unit that is
    /// waited for, its output piped back.
    pub fn check_command(&self) -> Vec<String> {
        let flags = ["--wait", "--pipe", "--quiet", "--collect"];
        let properties = ["RuntimeMaxSec=120".to_owned()];
        self.systemd_run(&self.check_name(), &flags, &properties, &["check-config"])
    }

    /// Either command line: in the slice, at nice 19 inside trvd's caps, its files (the log and
    /// the database) private to the user, in the column's folder with its temp files there.
    fn systemd_run(
        &self,
        unit: &str,
        flags: &[&str],
        properties: &[String],
        subcommand: &[&str],
    ) -> Vec<String> {
        let words = ["systemd-run", "--user"]
            .into_iter()
            .chain(flags.iter().copied());
        let words = words.chain(["--unit", unit, "--slice", SLICE]);
        let mut command: Vec<String> = words.map(str::to_owned).collect();
        let mut all = vec![format!("Nice={NICE}"), "UMask=0077".to_owned()];
        all.extend(Caps::trvd(self.split).properties());
        all.push(format!("WorkingDirectory={}", self.column.dir.display()));
        all.extend_from_slice(properties);
        command.extend(
            all.into_iter()
                .flat_map(|property| ["-p".to_owned(), property]),
        );
        let tmp = self.column.tmp().display().to_string();
        let workers = self.split.trvd_workers();
        let env = [
            format!("TMPDIR={tmp}"),
            format!("SQLITE_TMPDIR={tmp}"),
            format!("TOKIO_WORKER_THREADS={workers}"),
        ];
        command.extend(env.into_iter().flat_map(|var| ["-E".to_owned(), var]));
        command.extend(["--".to_owned(), self.trvd.display().to_string()]);
        command.extend(subcommand.iter().map(|word| (*word).to_owned()));
        command.extend([
            "--config".to_owned(),
            self.column.config().display().to_string(),
        ]);
        command
    }
}

/// Runs `command` and gives its standard output.
fn execute(command: &[String]) -> Result<String> {
    let (program, args) = command.split_first().context("an empty command")?;
    let out = Command::new(program).args(args).output();
    let out = out.with_context(|| format!("running {program}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!(
            "{} failed ({}):\n{stdout}{}",
            command.join(" "),
            out.status,
            stderr.trim()
        );
    }
    Ok(stdout)
}

fn systemctl(args: &[&str]) -> Result<String> {
    let mut command = vec!["systemctl".to_owned(), "--user".to_owned()];
    command.extend(args.iter().map(|arg| (*arg).to_owned()));
    execute(&command)
}

/// The value of `unit`'s `property`, as `systemctl --user show` gives it.
pub fn property(unit: &str, property: &str) -> Result<String> {
    let value = systemctl(&["show", unit, "--property", property, "--value"])?;
    Ok(value.trim().to_owned())
}

/// The `trv-bench-*` units the user manager has active or failed. An error means there is
/// no user manager to run the caps.
pub fn listed() -> Result<Vec<String>> {
    let text = systemctl(&["list-units", "--plain", "--no-legend", "trv-bench-*"])?;
    let names = text.lines().filter_map(|line| {
        line.split_whitespace()
            .find(|word| word.starts_with(PREFIX))
    });
    Ok(names.map(str::to_owned).collect())
}

/// Puts the slice at idle CPU weight for this login (a runtime property, gone at logout) and reads
/// it back from its cgroup, which must be directly under the user manager.
pub fn idle_slice() -> Result<()> {
    systemctl(&["set-property", "--runtime", SLICE, "CPUWeight=idle"])?;
    let slice = cgroup_dir(&property(SLICE, "ControlGroup")?);
    ensure!(
        placed(&slice),
        "{SLICE} is not directly under the user manager: its cgroup is {}",
        slice.display()
    );
    let idle = read(&slice.join("cpu.idle"));
    ensure!(
        idle == "1",
        "{SLICE} is not at idle weight: its cpu.idle is {idle}"
    );
    Ok(())
}

/// Runs trvd's check-config on the column's trvd.yaml, its unit written into the run's
/// run.json before it starts. Anything but `result: ok` refuses.
pub fn check(unit: &TrvdUnit<'_>, run: &mut RunFolder) -> Result<()> {
    run.record_unit(&unit.check_name())?;
    let check = execute(&unit.check_command())?;
    let ok = check.lines().any(|line| line.trim() == "result: ok");
    ensure!(
        ok,
        "trvd check-config refused {}:\n{check}",
        unit.column.config().display()
    );
    Ok(())
}

/// Starts trvd, its unit written into the run's run.json before it starts.
pub fn start(unit: &TrvdUnit<'_>, run: &mut RunFolder) -> Result<()> {
    run.record_unit(&unit.name())?;
    execute(&unit.command())?;
    Ok(())
}

/// A started trvd, as systemd shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    /// Its main process.
    pub pid: u32,
    /// Its cgroup folder under `/sys/fs/cgroup`.
    pub cgroup: PathBuf,
}

/// Finds trvd's started unit, checking that its main process runs the bench's trvd and that
/// the unit is bound to the driver's scope.
pub fn inspect(unit: &TrvdUnit<'_>) -> Result<Running> {
    let name = unit.name();
    let pid: u32 = property(&name, "MainPID")?.parse().context("MainPID")?;
    ensure!(pid != 0, "{name} has no main process");
    let exe = std::fs::read_link(format!("/proc/{pid}/exe"))?;
    let ours = exe == unit.trvd.canonicalize()?;
    ensure!(ours, "{name} runs {}, not the bench's trvd", exe.display());
    let driver = driver_unit(unit.stamp);
    let bound = property(&name, "BindsTo")?
        .split_whitespace()
        .any(|bound| bound == driver);
    ensure!(bound, "{name} is not bound to {driver}");
    let cgroup = cgroup_dir(&property(&name, "ControlGroup")?);
    Ok(Running { pid, cgroup })
}

fn cgroup_dir(control_group: &str) -> PathBuf {
    Path::new("/sys/fs/cgroup").join(control_group.trim_start_matches('/'))
}

/// Whether the cgroup folder `slice` is [`SLICE`] directly under the user manager,
/// `.../user@<uid>.service/trv_bench.slice`, and not inside another slice, where its idle
/// weight would count against nothing.
fn placed(slice: &Path) -> bool {
    let manager = slice.parent().and_then(Path::file_name);
    let manager = manager.and_then(OsStr::to_str).unwrap_or_default();
    let uid = manager.strip_prefix("user@").unwrap_or_default();
    let uid = uid.strip_suffix(".service").unwrap_or_default();
    slice.file_name() == Some(OsStr::new(SLICE))
        && !uid.is_empty()
        && uid.bytes().all(|byte| byte.is_ascii_digit())
}

fn read(path: &Path) -> String {
    let text = std::fs::read_to_string(path);
    text.map_or_else(
        |error| format!("unreadable ({error})"),
        |text| text.trim().to_owned(),
    )
}

/// Each cap of `caps` that the cgroup folder `cgroup` does not show, one line each; none when all
/// hold. Its slice, the folder above, must be [`SLICE`] directly under the user manager, and at
/// idle weight too.
pub fn read_back(cgroup: &Path, caps: &Caps) -> Vec<String> {
    let mut off = Vec::new();
    if cgroup.parent().is_none_or(|slice| !placed(slice)) {
        off.push(format!(
            "{} is not in {SLICE} directly under the user manager",
            cgroup.display()
        ));
    }
    let cpus = read(&cgroup.join("cpuset.cpus.effective"));
    if parse_cpu_list(&cpus).as_ref() != Some(&caps.cpus) {
        off.push(format!(
            "cpuset.cpus.effective is {cpus}, not {}",
            cpu_list(&caps.cpus)
        ));
    }
    let gib = |n: u64| (n << 30).to_string();
    let mut wanted = vec![
        ("cpu.idle", "1".to_owned()),
        ("../cpu.idle", "1".to_owned()),
        ("cpu.max", format!("{} 100000", 100_000 * caps.cpus.len())),
        ("memory.high", gib(caps.memory_gib.0)),
        ("memory.max", gib(caps.memory_gib.1)),
        ("memory.swap.max", "0".to_owned()),
    ];
    wanted.extend(caps.tasks.map(|tasks| ("pids.max", tasks.to_string())));
    for (file, want) in wanted {
        let found = read(&cgroup.join(file));
        if found != want {
            off.push(format!("{file} is {found}, not {want}"));
        }
    }
    off
}

/// What `/proc/<pid>` (`process`) shows against `cpus` and `nice`: the CPUs it may run on, and
/// the nice value of every one of its threads. One line for each thing off.
pub fn read_back_process(process: &Path, cpus: &[u32], nice: i32) -> Vec<String> {
    let mut off = Vec::new();
    let status = read(&process.join("status"));
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))
        .map(str::trim);
    if allowed.and_then(parse_cpu_list).as_deref() != Some(cpus) {
        off.push(format!(
            "Cpus_allowed_list is {}, not {}",
            allowed.unwrap_or("missing"),
            cpu_list(cpus)
        ));
    }
    for thread in std::fs::read_dir(process.join("task"))
        .into_iter()
        .flatten()
        .flatten()
    {
        // Field 19 of stat, counted from after the name in parentheses, which may hold spaces.
        let stat = read(&thread.path().join("stat"));
        let found = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(16));
        if found.and_then(|value| value.parse().ok()) != Some(nice) {
            off.push(format!(
                "thread {} has nice {}, not {nice}",
                thread.file_name().to_string_lossy(),
                found.unwrap_or("missing")
            ));
        }
    }
    off
}

/// `unit` when it is a name the bench makes: the prefix, then only letters, digits, `-`, `_` and
/// `.`, so no pattern ever reaches systemctl, and a service or a scope, never a slice whose stop
/// would stop everything in it.
pub fn checked(unit: &str) -> Result<&str> {
    let plain = unit
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let kind = unit.ends_with(".service") || unit.ends_with(".scope");
    ensure!(
        unit.starts_with(PREFIX) && plain && kind,
        "{unit:?} is not a unit the bench makes"
    );
    Ok(unit)
}

/// Stops `unit` by its name, SIGTERM to its cgroup and SIGKILL after its stop timeout, clears it
/// when it failed, and gives what systemd says of its end.
pub fn stop(unit: &str) -> Result<String> {
    let unit = checked(unit)?;
    if property(unit, "LoadState")? == "not-found" {
        return Ok("ended already".to_owned());
    }
    systemctl(&["stop", unit])?;
    let (result, status) = (property(unit, "Result")?, property(unit, "ExecMainStatus")?);
    if property(unit, "ActiveState")? == "failed" {
        systemctl(&["reset-failed", unit])?;
    }
    Ok(format!("stopped, result {result}, exit status {status}"))
}
