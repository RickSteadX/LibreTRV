//! `trv-bench check`: whether a run could start here. [`Facts::read`] reads the machine and
//! bind-probes the bench's ports; [`judge`] decides from what it read. Neither starts anything.

use std::net::{IpAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::folder::lock_path;
use crate::units::{self, Split, cpu_list, parse_cpu_list};
use crate::{ADDRESS, Ports};

/// The least memory available for a run to start, and the least disk free under the run root;
/// on a potato's split, [`POTATO_MIN_MEMORY`] and [`POTATO_MIN_DISK`] ([`guards`]).
pub const MIN_MEMORY: u64 = 12 << 30;
pub const MIN_DISK: u64 = 20 << 30;
/// A potato's: a 2 GB board has about 1.5 GiB available, and a small card a few GiB free.
pub const POTATO_MIN_MEMORY: u64 = 1 << 30;
pub const POTATO_MIN_DISK: u64 = 2 << 30;

/// The least memory available and disk free for a run on `split` to start.
pub fn guards(split: Split) -> (u64, u64) {
    if split.potato() {
        (POTATO_MIN_MEMORY, POTATO_MIN_DISK)
    } else {
        (MIN_MEMORY, MIN_DISK)
    }
}
/// System CPU pressure, some avg60 in percent, from which a run waits: a build or dev-checks runs.
pub const MAX_CPU_PRESSURE: f64 = 20.0;
/// The live server's AS port, and the first of its world ports, which go up without a limit.
const LIVE_PORTS: (u16, u16) = (6_560, 37_001);

/// The game or a trvd running beside the bench: its name and cgroup, nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
    /// `Trove_x64.exe` or `trvd`.
    pub name: String,
    /// From `/proc/<pid>/cgroup`.
    pub cgroup: String,
}

/// What the preflight read.
#[derive(Debug, Clone)]
pub struct Facts {
    /// The run root, absolute, through any link.
    pub root: PathBuf,
    /// The type of the file system that holds it.
    pub root_fs: String,
    /// The temp folder (`TMPDIR`, else /tmp), absolute through any link; none when it is set
    /// empty.
    pub temp: Option<PathBuf>,
    /// Bytes free there.
    pub disk_free: u64,
    /// `MemAvailable`, in bytes.
    pub memory_available: u64,
    /// System CPU pressure, some avg60, in percent.
    pub cpu_pressure: f64,
    /// The bench's ports that do not bind on [`ADDRESS`]. The live server's, which [`judge`] refuses
    /// anyway, are never probed.
    pub ports_taken: Vec<u16>,
    /// The logical CPUs online.
    pub cpus_online: Vec<u32>,
    /// The `trv-bench-*` units active or failed, or why systemctl could not say.
    pub units: Result<Vec<String>, String>,
    /// Whether the bench's lock is held.
    pub lock_held: bool,
    /// The build profile trvd picks for the install, or why there is none.
    pub install: Result<String, String>,
    /// The game or a trvd running.
    pub neighbours: Vec<Neighbour>,
}

impl Facts {
    /// Reads the machine for a run under `root` on `ports`, its trvd reading `install` with the
    /// profiles of `protocol`.
    pub fn read(root: &Path, ports: Ports, install: &Path, protocol: &Path) -> Self {
        let root = resolve(root);
        let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        let online = std::fs::read_to_string("/sys/devices/system/cpu/online").unwrap_or_default();
        let keys = libretrv_hc::keys::KeyArgs {
            install: Some(install),
            protocol,
            secrets: None,
            build: None,
        };
        let temp = std::env::temp_dir();
        let (live_as, live_worlds) = LIVE_PORTS;
        let probed = ports
            .all()
            .filter(|&port| port != live_as && port < live_worlds);
        Self {
            root_fs: fs_type(&mountinfo, &root),
            temp: (!temp.as_os_str().is_empty()).then(|| resolve(&temp)),
            disk_free: disk_free(&root).unwrap_or(0),
            memory_available: memory_available().unwrap_or(0),
            cpu_pressure: cpu_pressure(),
            ports_taken: probed
                .filter(|&port| !bindable(ADDRESS.into(), port))
                .collect(),
            cpus_online: parse_cpu_list(&online).unwrap_or_default(),
            units: units::listed().map_err(|error| format!("{error:#}")),
            lock_held: lock_path(&root).exists(),
            install: libretrv_hc::keys::load(&keys)
                .map(|loaded| loaded.profile.build)
                .map_err(|error| format!("{error:#}")),
            neighbours: neighbours(),
            root,
        }
    }
}

/// What [`judge`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Why a run may not start; none when it may.
    pub refusals: Vec<String>,
    /// What a run should know that does not stop it.
    pub warnings: Vec<String>,
}

/// Whether a run on `ports` with `split` may start, by `facts`. The game or another trvd
/// running is a warning, or with `refuse_if_busy` a refusal.
pub fn judge(facts: &Facts, ports: Ports, split: Split, refuse_if_busy: bool) -> Verdict {
    let mut verdict = Verdict::default();
    let refuse = &mut verdict.refusals;
    let root = facts.root.display();
    let memory_folders = ["/tmp", "/dev/shm", "/run"].map(PathBuf::from);
    if let Some(folder) = memory_folders
        .iter()
        .chain(&facts.temp)
        .find(|dir| facts.root.starts_with(dir))
    {
        refuse.push(format!(
            "the run folder {root} is under {}",
            folder.display()
        ));
    }
    if ["tmpfs", "ramfs"].contains(&facts.root_fs.as_str()) {
        refuse.push(format!(
            "the run folder {root} is on a {}, in memory",
            facts.root_fs
        ));
    }
    let (min_memory, min_disk) = guards(split);
    let mib = |bytes: u64| bytes >> 20;
    if facts.disk_free < min_disk {
        refuse.push(format!(
            "{} MiB free at {root}, under {}",
            mib(facts.disk_free),
            mib(min_disk)
        ));
    }
    if facts.memory_available < min_memory {
        let available = mib(facts.memory_available);
        refuse.push(format!(
            "{available} MiB of memory available, under {}",
            mib(min_memory)
        ));
    }
    if facts.cpu_pressure >= MAX_CPU_PRESSURE {
        refuse.push(format!(
            "CPU pressure {:.1} %: something else is building",
            facts.cpu_pressure
        ));
    }
    let (live_as, live_worlds) = LIVE_PORTS;
    if let Some(port) = ports
        .all()
        .find(|port| *port == live_as || *port >= live_worlds)
    {
        refuse.push(format!(
            "port {port} is the owner's trvd's ({live_as}, {live_worlds} up)"
        ));
    }
    if !facts.ports_taken.is_empty() {
        let taken: Vec<String> = facts.ports_taken.iter().map(u16::to_string).collect();
        refuse.push(format!("ports taken on {ADDRESS}: {}", taken.join(", ")));
    }
    let (trvd, bench) = split.cpus();
    let cpus = [trvd, bench].concat();
    if !cpus.iter().all(|cpu| facts.cpus_online.contains(cpu)) {
        refuse.push(format!("CPUs {} are not all online", cpu_list(&cpus)));
    }
    match &facts.units {
        Ok(units) if units.is_empty() => {}
        Ok(units) => refuse.push(format!(
            "bench units loaded (tools/bench.sh stop): {}",
            units.join(", ")
        )),
        Err(error) => refuse.push(format!("no systemd user manager for the caps: {error}")),
    }
    if facts.lock_held {
        refuse.push(format!(
            "another run holds {}: if none runs, remove that folder",
            lock_path(&facts.root).display()
        ));
    }
    if let Err(error) = &facts.install {
        refuse.push(format!("trvd would not take the install: {error}"));
    }
    for neighbour in &facts.neighbours {
        let line = format!("{} runs, in {}", neighbour.name, neighbour.cgroup);
        if refuse_if_busy {
            refuse.push(line)
        } else {
            verdict.warnings.push(line)
        }
    }
    verdict
}

/// The type of the file system holding `path`, by a `/proc/self/mountinfo` text: that of the
/// mount with the longest mount point above it. The kernel writes a space, tab, newline and
/// backslash in a mount point as octal escapes.
pub fn fs_type(mountinfo: &str, path: &Path) -> String {
    let mounts = mountinfo.lines().filter_map(|line| {
        let (mount, fs) = line.split_once(" - ")?;
        let point = mount.split(' ').nth(4)?;
        let point = point
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\");
        Some((PathBuf::from(point), fs.split(' ').next()?.to_owned()))
    });
    let holding = mounts.filter(|(point, _)| path.starts_with(point));
    let deepest = holding.max_by_key(|(point, _)| point.components().count());
    deepest.map_or_else(|| "unknown".to_owned(), |(_, fs)| fs)
}

/// Whether `port` binds on `address`; the probe closes at once.
pub fn bindable(address: IpAddr, port: u16) -> bool {
    TcpListener::bind((address, port)).is_ok()
}

/// System CPU pressure, some avg60, in percent; 0 when unreadable.
pub fn cpu_pressure() -> f64 {
    let text = std::fs::read_to_string("/proc/pressure/cpu").unwrap_or_default();
    crate::probe::pressure(&text, "avg60")
}

/// `path` made absolute through its nearest existing folder, which may be a link.
fn resolve(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let existing = path
        .ancestors()
        .find(|dir| dir.exists())
        .unwrap_or(Path::new("/"));
    let rest = path.strip_prefix(existing).unwrap_or(Path::new(""));
    existing
        .canonicalize()
        .unwrap_or_else(|_| existing.to_owned())
        .join(rest)
}

pub(crate) fn disk_free(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|dir| dir.exists())?;
    let df = Command::new("df")
        .args(["-B1", "--output=avail", "--"])
        .arg(existing)
        .output();
    String::from_utf8_lossy(&df.ok()?.stdout)
        .lines()
        .nth(1)?
        .trim()
        .parse()
        .ok()
}

fn memory_available() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kib = text
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    Some(kib.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()? << 10)
}

/// The game and every trvd running, by process name.
pub(crate) fn neighbours() -> Vec<Neighbour> {
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let pids = processes.filter(|entry| entry.file_name().to_string_lossy().parse::<u32>().is_ok());
    pids.filter_map(|entry| {
        let name = std::fs::read_to_string(entry.path().join("comm"))
            .ok()?
            .trim()
            .to_owned();
        if name != "Trove_x64.exe" && name != "trvd" {
            return None;
        }
        let cgroup = std::fs::read_to_string(entry.path().join("cgroup")).ok()?;
        let cgroup = cgroup
            .lines()
            .find_map(|line| line.strip_prefix("0::"))?
            .to_owned();
        Some(Neighbour { name, cgroup })
    })
    .collect()
}
