//! What the sampler reads besides troved's own numbers: troved's and the bench's threads and
//! troved's process in /proc, their units' cgroups, the machine, and troved's log by message.
//! Each reading is cumulative or a gauge at the moment it was read, and none names a player.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One thread's times and switches since it started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Task {
    /// `troved-store`, `troved` (tokio's threads and the main one), ...
    pub name: String,
    /// Nanoseconds on a CPU, and waiting for one (schedstat).
    pub run: u64,
    pub wait: u64,
    /// Context switches, all and those forced.
    pub switches: u64,
    pub forced: u64,
}

/// The threads of the process folder `process` (`/proc/<pid>`), by thread id.
pub fn tasks(process: &Path) -> BTreeMap<u32, Task> {
    let threads = std::fs::read_dir(process.join("task"))
        .into_iter()
        .flatten();
    let tasks = threads.flatten().filter_map(|thread| {
        let tid = thread.file_name().to_str()?.parse().ok()?;
        let read = |file| std::fs::read_to_string(thread.path().join(file)).ok();
        let schedstat = read("schedstat")?;
        let mut times = schedstat.split_whitespace().map(|n| n.parse().unwrap_or(0));
        let status = read("status").unwrap_or_default();
        let forced = value(&status, "nonvoluntary_ctxt_switches");
        let task = Task {
            name: read("comm")?.trim().to_owned(),
            run: times.next()?,
            wait: times.next()?,
            switches: value(&status, "voluntary_ctxt_switches") + forced,
            forced,
        };
        Some((tid, task))
    });
    tasks.collect()
}

/// troved's process as /proc shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Process {
    /// Its resident memory and the anonymous part of it, in bytes, and its threads.
    pub rss: u64,
    pub rss_anon: u64,
    pub threads: u64,
    /// Bytes it had written to disk.
    pub written: u64,
}

/// The process of the folder `process`; none once it is gone.
pub fn process(process: &Path) -> Option<Process> {
    let status = std::fs::read_to_string(process.join("status")).ok()?;
    let io = std::fs::read_to_string(process.join("io")).unwrap_or_default();
    Some(Process {
        rss: value(&status, "VmRSS") << 10,
        rss_anon: value(&status, "RssAnon") << 10,
        threads: value(&status, "Threads"),
        written: value(&io, "write_bytes"),
    })
}

/// The files the process of the folder `process` holds open.
pub fn files(process: &Path) -> u64 {
    std::fs::read_dir(process.join("fd")).map_or(0, |files| files.count() as u64)
}

/// A unit's cgroup: CPU, memory and tasks.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cgroup {
    /// CPU time in microseconds, scheduler periods, those throttled and the microseconds
    /// throttled (cpu.stat).
    pub usage_us: u64,
    pub periods: u64,
    pub throttled: u64,
    pub throttled_us: u64,
    /// memory.current and memory.peak, and anon, file and sock of memory.stat, in bytes.
    pub memory: u64,
    pub peak: u64,
    pub anon: u64,
    pub file: u64,
    pub sock: u64,
    /// Of memory.events: times over MemoryHigh, and processes the OOM killer ended.
    pub high: u64,
    pub oom_kills: u64,
    /// cpu.pressure and memory.pressure, some avg10, in percent.
    pub cpu_pressure: f64,
    pub memory_pressure: f64,
    /// pids.current: its tasks.
    pub pids: u64,
}

/// The cgroup folder `dir`'s numbers; 0 for a file it lacks.
pub fn cgroup(dir: &Path) -> Cgroup {
    let read = |file: &str| std::fs::read_to_string(dir.join(file)).unwrap_or_default();
    let number = |file: &str| read(file).trim().parse().unwrap_or(0);
    let (cpu, memory, events) = (read("cpu.stat"), read("memory.stat"), read("memory.events"));
    Cgroup {
        usage_us: value(&cpu, "usage_usec"),
        periods: value(&cpu, "nr_periods"),
        throttled: value(&cpu, "nr_throttled"),
        throttled_us: value(&cpu, "throttled_usec"),
        memory: number("memory.current"),
        peak: number("memory.peak"),
        anon: value(&memory, "anon"),
        file: value(&memory, "file"),
        sock: value(&memory, "sock"),
        high: value(&events, "high"),
        oom_kills: value(&events, "oom_kill"),
        cpu_pressure: pressure(&read("cpu.pressure"), "avg10"),
        memory_pressure: pressure(&read("memory.pressure"), "avg10"),
        pids: number("pids.current"),
    }
}

/// The machine's numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Machine {
    /// MemAvailable, in bytes.
    pub memory_available: u64,
    /// /proc/pressure, some avg10 and avg60, in percent: CPU, memory and I/O.
    pub cpu_pressure: f64,
    pub memory_pressure: f64,
    pub io_pressure: f64,
    pub cpu_pressure_60: f64,
    pub memory_pressure_60: f64,
    pub io_pressure_60: f64,
    /// The load average over a minute.
    pub load: f64,
    /// Ticks of all CPUs busy and in all since boot (/proc/stat).
    pub busy: u64,
    pub total: u64,
    /// Since boot: processes the OOM killer ended, TCP segments sent again, and connections a
    /// listen queue dropped (ListenDrops, which counts its overflows too).
    pub oom_kills: u64,
    pub retransmits: u64,
    pub listen_drops: u64,
}

/// The machine now.
pub fn machine() -> Machine {
    let read = |file: &str| std::fs::read_to_string(file).unwrap_or_default();
    let (meminfo, stat, netstat) = (
        read("/proc/meminfo"),
        read("/proc/stat"),
        read("/proc/net/netstat"),
    );
    // user nice system idle iowait irq softirq steal, of all CPUs.
    let cpu = stat
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .skip(1);
    let ticks: Vec<u64> = cpu.take(8).map(|n| n.parse().unwrap_or(0)).collect();
    let total = ticks.iter().sum::<u64>();
    let idle = ticks.iter().skip(3).take(2).sum::<u64>();
    let load = read("/proc/loadavg");
    let [cpu_pressure, memory_pressure, io_pressure] =
        ["cpu", "memory", "io"].map(|kind| read(&format!("/proc/pressure/{kind}")));
    Machine {
        memory_available: value(&meminfo, "MemAvailable") << 10,
        cpu_pressure: pressure(&cpu_pressure, "avg10"),
        memory_pressure: pressure(&memory_pressure, "avg10"),
        io_pressure: pressure(&io_pressure, "avg10"),
        cpu_pressure_60: pressure(&cpu_pressure, "avg60"),
        memory_pressure_60: pressure(&memory_pressure, "avg60"),
        io_pressure_60: pressure(&io_pressure, "avg60"),
        load: load
            .split_whitespace()
            .next()
            .and_then(|l| l.parse().ok())
            .unwrap_or(0.0),
        busy: total - idle,
        total,
        oom_kills: value(&read("/proc/vmstat"), "oom_kill"),
        retransmits: table(&read("/proc/net/snmp"), "Tcp:", "RetransSegs"),
        listen_drops: table(&netstat, "TcpExt:", "ListenDrops"),
    }
}

/// The number after `key` on its line of a `key value` or `key: value` file (a kB figure stays in
/// kB); 0 when missing.
pub fn value(text: &str, key: &str) -> u64 {
    let number = text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        let found = words.next()?.trim_end_matches(':') == key;
        found.then(|| words.next()?.parse().ok())?
    });
    number.unwrap_or(0)
}

/// A pressure file's `some` share over `avg` (`avg10`, `avg60`), in percent; 0 when missing.
pub fn pressure(text: &str, avg: &str) -> f64 {
    let some = text.lines().find(|line| line.starts_with("some "));
    let share = some.and_then(|line| {
        let mut words = line.split_whitespace();
        words.find_map(|word| word.strip_prefix(avg)?.strip_prefix('='))
    });
    share.and_then(|share| share.parse().ok()).unwrap_or(0.0)
}

/// `key`'s number in a /proc/net table: a line of names after `prefix`, then one of numbers.
fn table(text: &str, prefix: &str, key: &str) -> u64 {
    let mut rows = text.lines().filter(|line| line.starts_with(prefix));
    let (names, numbers) = (
        rows.next().unwrap_or_default(),
        rows.next().unwrap_or_default(),
    );
    let column = names.split_whitespace().position(|name| name == key);
    let number = column.and_then(|column| numbers.split_whitespace().nth(column)?.parse().ok());
    number.unwrap_or(0)
}

/// troved's log lines that matter, counted by their message alone: its other fields hold local
/// account ids, and are never read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogCounts {
    /// "movement updates were dropped", "action relays were dropped", "ability inputs were
    /// dropped": a connection's inbox to the world thread was full.
    pub movements_dropped: u64,
    pub relays_dropped: u64,
    pub inputs_dropped: u64,
    /// "the client stopped reading": a connection closed for it.
    pub stopped_reading: u64,
    /// "panicked", in a message or a line of its own (a panic's text goes to the same log).
    pub panics: u64,
    /// "troved ready" and "troved stopped".
    pub ready: u64,
    pub stopped: u64,
    /// The bytes read: the log's size.
    pub bytes: u64,
}

/// A JSON line of troved's log as the counts read it: its message alone, every other field
/// skipped unread.
#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    fields: Fields,
}

#[derive(Default, Deserialize)]
struct Fields {
    message: Option<String>,
}

impl LogCounts {
    fn count(&mut self, line: &str) {
        let message = match serde_json::from_str::<Line>(line) {
            Ok(json) => json.fields.message,
            Err(_) => Some(line.to_owned()),
        };
        let Some(message) = message else { return };
        let counters = [
            ("movement updates were dropped", &mut self.movements_dropped),
            ("action relays were dropped", &mut self.relays_dropped),
            ("ability inputs were dropped", &mut self.inputs_dropped),
            ("the client stopped reading", &mut self.stopped_reading),
            ("panicked", &mut self.panics),
            ("troved ready", &mut self.ready),
            ("troved stopped", &mut self.stopped),
        ];
        for (words, counter) in counters {
            *counter += u64::from(message.contains(words));
        }
    }
}

/// troved's log, read as it grows.
#[derive(Debug)]
pub struct Log {
    path: PathBuf,
    /// The start of a line not yet ended.
    partial: Vec<u8>,
    counts: LogCounts,
}

impl Log {
    /// The log at `path`, read from its start.
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            partial: Vec::new(),
            counts: LogCounts::default(),
        }
    }

    /// The counts with the lines written since the last call.
    pub fn counts(&mut self) -> LogCounts {
        let mut new = Vec::new();
        if let Ok(mut file) = std::fs::File::open(&self.path)
            && file.seek(SeekFrom::Start(self.counts.bytes)).is_ok()
        {
            let _ = file.read_to_end(&mut new);
        }
        self.counts.bytes += new.len() as u64;
        self.partial.extend_from_slice(&new);
        if let Some(end) = self.partial.iter().rposition(|&byte| byte == b'\n') {
            let lines: Vec<u8> = self.partial.drain(..=end).collect();
            for line in String::from_utf8_lossy(&lines).lines() {
                self.counts.count(line);
            }
        }
        self.counts
    }
}
