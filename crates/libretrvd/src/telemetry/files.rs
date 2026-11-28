//! Where the telemetry's records go: one JSON line per write in one file per UTC day,
//! `telemetry-YYYY-MM-DD.jsonl` (mode 0600, in a 0700 directory), never the database; or, with
//! the store in memory, the last [`MEMORY_RECORDS`] records in memory.
//!
//! Every write prunes: files older than `keep_days` go, then the oldest until the files take at
//! most `max_bytes`, never today's. A record is at most [`RECORD_CAP`] bytes: past that its
//! least-counted calls and uses are folded into `<overflow>` rows and its samples go.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use libretrv_admin::results::{CallRow, Histogram, IssueRow, ReplyRow, UsageRow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::Date;

use super::book::{OVERFLOW, Rows};
use crate::net::lock;

/// Records kept with the store in memory.
pub(crate) const MEMORY_RECORDS: usize = 1_000;
/// The most bytes one record takes (ours).
pub(crate) const RECORD_CAP: usize = 256 << 10;
/// The record format.
const VERSION: u32 = 1;
const PREFIX: &str = "telemetry-";
const SUFFIX: &str = ".jsonl";

/// One write: what was counted from `from` to `to`, UTC minutes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) v: u32,
    /// The trvd run that wrote it: a random tag drawn once per process.
    pub(crate) run: String,
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) trvd: String,
    pub(crate) schema_set: String,
    #[serde(default)]
    pub(crate) profile: Option<String>,
    #[serde(default)]
    pub(crate) calls: Vec<CallRow>,
    #[serde(default)]
    pub(crate) replies: Vec<ReplyRow>,
    #[serde(default)]
    pub(crate) issues: Vec<IssueRow>,
    #[serde(default)]
    pub(crate) usage: Vec<UsageRow>,
    #[serde(default)]
    pub(crate) hist: BTreeMap<String, Histogram>,
    #[serde(default)]
    pub(crate) samples: BTreeMap<String, Vec<Value>>,
}

impl Record {
    pub(crate) fn new(head: Record, rows: Rows) -> Self {
        Self {
            v: VERSION,
            calls: rows.calls,
            replies: rows.replies,
            issues: rows.issues,
            usage: rows.usage,
            hist: rows.hist,
            samples: rows.samples,
            ..head
        }
    }

    pub(crate) fn rows(&self) -> Rows {
        Rows {
            calls: self.calls.clone(),
            replies: self.replies.clone(),
            issues: self.issues.clone(),
            usage: self.usage.clone(),
            hist: self.hist.clone(),
            samples: self.samples.clone(),
        }
    }

    /// The record as one line of at most [`RECORD_CAP`] bytes.
    pub(crate) fn line(mut self) -> String {
        loop {
            let line = serde_json::to_string(&self).unwrap_or_default();
            if line.len() <= RECORD_CAP || !self.cut() {
                return line;
            }
        }
    }

    /// Folds the least-counted half of the calls and uses into `<overflow>` rows and drops the
    /// samples; `false` when nothing is left to cut.
    fn cut(&mut self) -> bool {
        let samples = !self.samples.is_empty();
        self.samples.clear();
        let calls = fold(
            &mut self.calls,
            |row| row.n,
            |rows| CallRow {
                role: "-".to_owned(),
                kind: "-".to_owned(),
                name: OVERFLOW.to_owned(),
                area: "-".to_owned(),
                expects: "unknown".to_owned(),
                n: rows.iter().map(|row| row.n).sum(),
                first: rows
                    .iter()
                    .map(|row| row.first.clone())
                    .min()
                    .unwrap_or_default(),
                last: rows
                    .iter()
                    .map(|row| row.last.clone())
                    .max()
                    .unwrap_or_default(),
                ..CallRow::default()
            },
        );
        let usage = fold(
            &mut self.usage,
            |row| row.n,
            |rows| UsageRow {
                what: OVERFLOW.to_owned(),
                key: OVERFLOW.to_owned(),
                world: None,
                n: rows.iter().map(|row| row.n).sum(),
                peak: rows.iter().map(|row| row.peak).max().unwrap_or(0),
            },
        );
        let issues = self.issues.len() > 1 && {
            self.issues.sort_by_key(|row| std::cmp::Reverse(row.n));
            self.issues.truncate(self.issues.len() / 2);
            true
        };
        samples || calls || usage || issues
    }
}

/// Keeps the most-counted half of `rows` and one row `overflow` makes of the rest; `false` with
/// one row or none.
fn fold<T>(rows: &mut Vec<T>, n: impl Fn(&T) -> u64, overflow: impl Fn(&[T]) -> T) -> bool {
    if rows.len() < 2 {
        return false;
    }
    rows.sort_by_key(|row| std::cmp::Reverse(n(row)));
    let rest = rows.split_off(rows.len() / 2);
    rows.push(overflow(&rest));
    true
}

/// The records' store.
#[derive(Debug)]
pub(crate) enum Files {
    Dir(Dir),
    Memory(Mutex<VecDeque<String>>),
}

/// A directory of daily files.
#[derive(Debug, Clone)]
pub(crate) struct Dir {
    pub(crate) path: PathBuf,
    pub(crate) keep_days: u32,
    pub(crate) max_bytes: u64,
}

impl Files {
    /// Appends `line` to today's file and prunes. Blocking.
    pub(crate) fn write(&self, line: &str, today: Date) -> io::Result<()> {
        match self {
            Self::Memory(lines) => {
                let mut lines = lock(lines);
                lines.push_back(line.to_owned());
                while lines.len() > MEMORY_RECORDS {
                    lines.pop_front();
                }
                Ok(())
            }
            Self::Dir(dir) => {
                dir.append(line, today)?;
                dir.prune(today)
            }
        }
    }

    /// The records whose `to` is at or after `from` (all with `None`), oldest first, and the
    /// lines that did not read. Blocking.
    pub(crate) fn read(&self, from: Option<&str>) -> (Vec<Record>, u64) {
        let mut records = Vec::new();
        let mut skipped = 0;
        let mut take = |line: io::Result<String>| {
            let Ok(line) = line else {
                skipped += 1;
                return;
            };
            if line.trim().is_empty() {
                return;
            }
            match serde_json::from_str::<Record>(&line) {
                Ok(record) if from.is_none_or(|from| record.to.as_str() >= from) => {
                    records.push(record);
                }
                Ok(_) => {}
                Err(_) => skipped += 1,
            }
        };
        match self {
            Self::Memory(lines) => lock(lines).iter().for_each(|line| take(Ok(line.clone()))),
            Self::Dir(dir) => {
                // A file holds the records written on its day: none of an earlier day can end
                // in the window.
                let first_day = from.and_then(|from| from.get(..10));
                for (day, path) in dir.files() {
                    if first_day.is_some_and(|first| day.to_string().as_str() < first) {
                        continue;
                    }
                    let Ok(file) = fs::File::open(&path) else {
                        continue;
                    };
                    // A read error repeats at the same place (a bad sector): the file's rest is
                    // skipped, once.
                    for line in io::BufReader::new(file).lines() {
                        let failed = line.is_err();
                        take(line);
                        if failed {
                            break;
                        }
                    }
                }
            }
        }
        (records, skipped)
    }
}

impl Dir {
    fn file(&self, day: Date) -> PathBuf {
        self.path.join(format!("{PREFIX}{day}{SUFFIX}"))
    }

    fn append(&self, line: &str, today: Date) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.path)?;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(self.file(today))?;
        let mut bytes = line.as_bytes().to_vec();
        bytes.push(b'\n');
        file.write_all(&bytes)
    }

    /// The daily files, oldest first: regular files only, so that nothing else named like one
    /// (a directory) is read or pruned.
    fn files(&self) -> Vec<(Date, PathBuf)> {
        let format = time::macros::format_description!("[year]-[month]-[day]");
        let Ok(entries) = fs::read_dir(&self.path) else {
            return Vec::new();
        };
        let mut files: Vec<(Date, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let day = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
                Some((Date::parse(day, format).ok()?, entry.path()))
            })
            .collect();
        files.sort();
        files
    }

    /// Deletes the files past `keep_days`, then the oldest until the rest take at most
    /// `max_bytes`; never today's.
    fn prune(&self, today: Date) -> io::Result<()> {
        let oldest_kept = today
            .checked_sub(time::Duration::days(i64::from(self.keep_days)))
            .unwrap_or(Date::MIN);
        let mut kept = Vec::new();
        for (day, path) in self.files() {
            if day < oldest_kept {
                remove(&path)?;
            } else {
                let size = fs::metadata(&path).map_or(0, |meta| meta.len());
                kept.push((day, path, size));
            }
        }
        let mut total: u64 = kept.iter().map(|(_, _, size)| size).sum();
        for (day, path, size) in kept {
            if total <= self.max_bytes || day >= today {
                break;
            }
            remove(&path)?;
            total -= size;
        }
        Ok(())
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::telemetry::book::{Minute, Sum};

    fn record(to: &str, issue_n: u64, peak: u64) -> Record {
        Record {
            v: VERSION,
            run: "run".to_owned(),
            from: to.to_owned(),
            to: to.to_owned(),
            issues: vec![IssueRow {
                class: "pressure".to_owned(),
                key: "ticks_throttled".to_owned(),
                n: issue_n,
                first: to.to_owned(),
                last: to.to_owned(),
            }],
            usage: vec![UsageRow {
                what: "players".to_owned(),
                key: "hub".to_owned(),
                world: None,
                n: 1,
                peak,
            }],
            ..Record::default()
        }
    }

    #[test]
    fn a_directory_named_like_a_day_file_is_neither_read_nor_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let files = Dir {
            path: dir.path().join("telemetry"),
            keep_days: 3,
            max_bytes: u64::MAX,
        };
        let today = date!(2026 - 11 - 24);
        Files::Dir(files.clone())
            .write(&record("2026-11-24T10:01Z", 1, 1).line(), today)
            .unwrap();
        // Every read of it fails (EISDIR), and it is past keep_days.
        let odd = files.file(date!(2026 - 11 - 01));
        fs::create_dir(&odd).unwrap();
        let (records, skipped) = Files::Dir(files.clone()).read(None);
        assert_eq!((records.len(), skipped), (1, 0));
        files.prune(today).unwrap();
        assert!(odd.is_dir());
    }

    #[test]
    fn records_rotate_by_day_and_go_by_age_and_size_and_a_window_sums_its_records() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Dir {
            path: dir.path().join("telemetry"),
            keep_days: 3,
            max_bytes: u64::MAX,
        };
        let days = [
            date!(2026 - 11 - 20),
            date!(2026 - 11 - 22),
            date!(2026 - 11 - 24),
        ];
        let tos = [
            "2026-11-20T23:50Z",
            "2026-11-22T08:00Z",
            "2026-11-24T10:01Z",
        ];
        for (at, (day, to)) in days.iter().zip(tos).enumerate() {
            let line = record(to, 2, 10 + at as u64).line();
            Files::Dir(files.clone()).write(&line, *day).unwrap();
        }
        let today =
            Files::Dir(files.clone()).write(&record("2026-11-24T10:11Z", 3, 4).line(), days[2]);
        today.unwrap();
        // One file a day, private; the one older than three days went.
        let names: Vec<String> = files
            .files()
            .iter()
            .map(|(day, _)| day.to_string())
            .collect();
        assert_eq!(names, ["2026-11-22", "2026-11-24"]);
        let path = files.file(days[2]);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Past the size cap the oldest goes, never today's.
        files.max_bytes = 1;
        files.prune(days[2]).unwrap();
        let names: Vec<String> = files
            .files()
            .iter()
            .map(|(day, _)| day.to_string())
            .collect();
        assert_eq!(names, ["2026-11-24"]);

        // A window sums the records whose end falls in it, by the merge rules.
        let files = Files::Dir(files);
        let (records, skipped) = files.read(Some("2026-11-24T10:00Z"));
        assert_eq!((records.len(), skipped), (2, 0));
        let (none, _) = files.read(Some("2026-11-24T11:00Z"));
        assert!(none.is_empty());
        let mut sum = Sum::default();
        for record in &records {
            sum.add_rows(&record.rows());
        }
        let rows = sum.rows();
        let issue = &rows.issues[0];
        assert_eq!(issue.n, 5, "counts sum");
        assert_eq!(
            (issue.first.as_str(), issue.last.as_str()),
            ("2026-11-24T10:01Z", "2026-11-24T10:11Z")
        );
        let players = &rows.usage[0];
        assert_eq!(
            (players.n, players.peak),
            (2, 12),
            "a peak takes the larger, never the sum"
        );
        assert_eq!(
            Minute::parse("2026-11-24T10:01Z").unwrap().to_string(),
            "2026-11-24T10:01Z"
        );
        // A line that is not a record is skipped and counted.
        if let Files::Dir(dir) = &files {
            fs::OpenOptions::new()
                .append(true)
                .open(dir.file(days[2]))
                .unwrap()
                .write_all(b"not a record\n")
                .unwrap();
        }
        assert_eq!(files.read(None).1, 1);

        // A record past its cap folds its least-counted rows into `<overflow>`.
        let mut big = record("2026-11-24T10:01Z", 1, 1);
        big.calls = (0..4_000)
            .map(|at| CallRow {
                name: format!("Call{at:05}{}", "x".repeat(60)),
                n: at,
                ..CallRow::default()
            })
            .collect();
        let line = big.line();
        assert!(line.len() <= RECORD_CAP, "{}", line.len());
        let read: Record = serde_json::from_str(&line).unwrap();
        let overflow = read.calls.iter().find(|row| row.name == OVERFLOW).unwrap();
        assert!(overflow.n > 0);
        assert!(
            read.calls.iter().any(|row| row.n == 3_999),
            "the most counted stay"
        );
    }
}
