//! Where a run's files go: `~/.local/share/troveps/bench/<UTC stamp>-<short commit>/`, on disk and
//! private to the user, with the run.json that names, among the rest, every unit the run made.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::judge::Limits;
use crate::plan::Windows;
use crate::units::Split;
use crate::walker::Walk;

/// `$XDG_DATA_HOME/troveps/bench`, else `~/.local/share/troveps/bench`.
pub fn default_root() -> Result<PathBuf> {
    let data = match std::env::var_os("XDG_DATA_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => {
            PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".local/share")
        }
    };
    Ok(data.join("troveps/bench"))
}

/// The bench's own lock in `root`: a folder that is there while a run lasts.
pub fn lock_path(root: &Path) -> PathBuf {
    root.join(".lock")
}

/// The short commit of the tree in the current folder, and whether it has changes. Reads only,
/// and never takes the index's lock, which another session's commit may need.
pub fn commit() -> (String, bool) {
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).output().ok();
        out.filter(|out| out.status.success())
    };
    let commit = git(&["rev-parse", "--short=7", "HEAD"])
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
    let status = git(&["--no-optional-locks", "status", "--porcelain", "-uno"]);
    let dirty = status.is_none_or(|out| !out.stdout.is_empty());
    (commit.unwrap_or_else(|| "unknown".to_owned()), dirty)
}

/// run.json, `troveps-bench-run/1`. Later parts of a run add their keys; a reader skips the ones
/// it does not know.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunRecord {
    /// `troveps-bench-run/1`.
    pub schema: String,
    /// The short commit troved and the bench were built from.
    pub commit: String,
    /// Whether that tree had changes.
    pub dirty: bool,
    /// smoke, standard or large.
    pub profile: String,
    /// The UTC stamp the run started at, `20261111T173500Z`: it names the folder and the units.
    pub started: String,
    /// Every unit the run made, written down before it started: the only ones `trove-bench stop`
    /// stops.
    pub units: Vec<String>,
    /// The split the smoke's calibration step recommends.
    pub recommended_split: Option<Split>,
    /// The split and where it came from, its logical CPUs and tokio workers: troved's, then the
    /// players'.
    pub split: Option<Split>,
    pub split_from: Option<SplitFrom>,
    pub cpus: (Vec<u32>, Vec<u32>),
    pub workers: (usize, usize),
    /// The command line's flags, the seed, the profile's windows, the walk and a step's limits.
    pub flags: Vec<String>,
    pub seed: u64,
    pub windows: Option<Windows>,
    pub walk: Option<Walk>,
    pub limits: Option<Limits>,
    /// troved's unit properties and the driver's scope's, each read back before any login.
    pub caps: (Vec<String>, Vec<String>),
    /// The sha256 of troved's binary and the bench's, by name; the install's build; the CPU and
    /// memory of the machine.
    pub binaries: BTreeMap<String, String>,
    pub install: String,
    pub machine: String,
    /// How long the run took, and why it ended: `done`, or what stopped it.
    pub took_s: Option<f64>,
    pub end: Option<String>,
    /// The game and troveds that ran beside it: their names and cgroups.
    pub neighbours: Vec<String>,
}

/// Where a run's split came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SplitFrom {
    /// `--split 4+2` or `--split 3+3`; tools/bench.sh gives the smoke 4+2.
    Asked,
    /// `--split auto`, and the newest smoke run of the commit recommended it.
    SmokeRun,
    /// `--split auto`, and no smoke run of the commit recommended one: 4+2.
    Default,
}

impl SplitFrom {
    /// Why, in a few words.
    pub fn why(self) -> &'static str {
        match self {
            Self::Asked => "asked for",
            Self::SmokeRun => "the newest smoke run of this commit recommends it",
            Self::Default => "no smoke run of this commit recommends one",
        }
    }
}

/// A run's folder and its run.json.
#[derive(Debug)]
pub struct RunFolder {
    /// `<root>/<started>-<commit>`.
    pub dir: PathBuf,
    /// What run.json holds.
    pub record: RunRecord,
}

impl RunFolder {
    /// Makes the run's folder under `root` (both 0700) and writes its run.json. A folder that
    /// exists already is refused. A relative `root` is made absolute, as troved.yaml, systemd's
    /// `WorkingDirectory=` and its log path need.
    pub fn create(root: &Path, record: RunRecord) -> Result<Self> {
        let root = &std::path::absolute(root)
            .with_context(|| format!("making {} absolute", root.display()))?;
        private_dir(root, true)?;
        let dir = root.join(format!("{}-{}", record.started, record.commit));
        private_dir(&dir, false)?;
        let run = Self { dir, record };
        run.save()?;
        Ok(run)
    }

    /// Reads the run in `dir`.
    pub fn open(dir: &Path) -> Result<Self> {
        let path = dir.join("run.json");
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let record = serde_json::from_str(&text)
            .with_context(|| format!("{} is not a run's record", path.display()))?;
        Ok(Self {
            dir: dir.to_owned(),
            record,
        })
    }

    /// The runs under `root`, oldest first: their stamps sort by time.
    pub fn all(root: &Path) -> Vec<PathBuf> {
        let entries = std::fs::read_dir(root).into_iter().flatten().flatten();
        let mut runs: Vec<PathBuf> = entries
            .map(|entry| entry.path())
            .filter(|dir| dir.join("run.json").is_file())
            .collect();
        runs.sort();
        runs
    }

    /// Writes `unit` into run.json, before it starts, so a stop finds it whatever happens next.
    pub fn record_unit(&mut self, unit: &str) -> Result<()> {
        self.record.units.push(unit.to_owned());
        self.save()
    }

    /// Writes run.json again, whole.
    pub fn save(&self) -> Result<()> {
        let (path, part) = (self.dir.join("run.json"), self.dir.join("run.json.part"));
        write_private(&part, &(serde_json::to_string_pretty(&self.record)? + "\n"))?;
        std::fs::rename(&part, &path).with_context(|| format!("writing {}", path.display()))
    }
}

/// The split the newest smoke run of `commit` under `root` recommends.
pub fn recommended_split(root: &Path, commit: &str) -> Option<Split> {
    RunFolder::all(root).iter().rev().find_map(|dir| {
        let record = RunFolder::open(dir).ok()?.record;
        let ours = record.profile == "smoke" && record.commit == commit;
        ours.then_some(record.recommended_split?)
    })
}

/// Makes `dir` with mode 0700, and with `parents` the folders above it.
pub(crate) fn private_dir(dir: &Path, parents: bool) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(parents).mode(0o700);
    builder
        .create(dir)
        .with_context(|| format!("making {}", dir.display()))
}

/// Appends `record` to `path` as a JSON line; a new file has mode 0600.
pub(crate) fn append_line(path: &Path, record: &impl Serialize) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let line = serde_json::to_string(record)? + "\n";
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true).mode(0o600);
    let file = options
        .open(path)
        .and_then(|mut file| file.write_all(line.as_bytes()));
    file.with_context(|| format!("writing {}", path.display()))
}

/// Writes `text` to `path`, made with mode 0600.
pub(crate) fn write_private(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let context = || format!("writing {}", path.display());
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    let mut file = options.open(path).with_context(context)?;
    file.write_all(text.as_bytes()).with_context(context)
}
