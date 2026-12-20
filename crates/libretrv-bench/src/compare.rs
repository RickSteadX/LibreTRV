//! `trv-bench compare A B`: compares run B with run A of the same setup, step by step. It shows
//! the change in each summary column and whether it is significant, and each column's limit in
//! both runs.

use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use serde::Serialize;

use crate::folder::{self, RunRecord};
use crate::judge::Summary;
use crate::plan::Series;
use crate::report::{self, Run, or_dash, word};
use crate::run::Phase;

/// Counts that should be 0: any change from 0 counts.
const ZERO: [&str; 6] = [
    "lossy_drops",
    "ticks_dropped",
    "disconnects",
    "closes",
    "failed_logins",
    "combat_hits",
];
/// Columns where more is better, and those neither better nor worse.
const MORE_IS_BETTER: [&str; 4] = ["matched_pct", "deliveries_s", "relays_s", "delivery_ratio"];
const NEUTRAL: [&str; 2] = ["samples", "mobs_awake"];
/// Columns that count over the window, not per second: a third counts a third of it.
const COUNTS: [&str; 7] = [
    "samples",
    "lossy_drops",
    "ticks_dropped",
    "disconnects",
    "closes",
    "failed_logins",
    "combat_hits",
];

/// What a change of a column comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Within 10 %, or within twice the larger spread of the steps' thirds.
    Same,
    Better,
    Worse,
    /// Past both, in a column that is neither better nor worse, or counted in one run only.
    Changed,
}

/// One summary column of a step both runs took.
#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub series: Series,
    pub worlds: usize,
    pub players: usize,
    pub column: &'static str,
    pub a: Option<f64>,
    pub b: Option<f64>,
    pub change_pct: Option<f64>,
    pub verdict: Verdict,
}

/// Run B against run A.
#[derive(Debug, Clone, Serialize)]
pub struct Comparison {
    /// What decides the numbers and differed, compared anyway with `--force`.
    pub forced: Vec<String>,
    /// Each column of worlds' limit, `t04: 128 players -> ≥ 256, not reached`.
    pub limits: Vec<String>,
    pub changes: Vec<Change>,
}

/// What decides a run's numbers, as JSON.
fn setup(record: &RunRecord) -> [(&'static str, String); 10] {
    fn json(value: impl Serialize) -> String {
        serde_json::to_string(&value).unwrap_or_default()
    }
    [
        ("machine", json(&record.machine)),
        ("install", json(&record.install)),
        ("split", json(record.split)),
        ("CPUs", json(&record.cpus)),
        ("caps", json(&record.caps)),
        ("workers", json(record.workers)),
        ("profile", json(&record.profile)),
        ("windows", json(record.windows)),
        ("walk (radius, cadence)", json(record.walk)),
        ("seed", json(record.seed)),
    ]
}

/// Run `b` against run `a`, refused when their setups differ unless `force`.
pub fn compare(a: &Run, b: &Run, force: bool) -> Result<Comparison> {
    let (ours, theirs) = (setup(&a.record), setup(&b.record));
    let forced: Vec<String> = (ours.iter().zip(&theirs))
        .filter(|((_, ours), (_, theirs))| ours != theirs)
        .map(|((name, ours), (_, theirs))| format!("{name}: {ours} against {theirs}"))
        .collect();
    let differences = forced.join("\n");
    ensure!(
        force || forced.is_empty(),
        "the runs differ in their setup (--force compares them anyway):\n{differences}"
    );
    let (columns_b, mut changes) = (b.columns(), Vec::new());
    let limits = a.columns().into_iter().filter_map(|(name, phases)| {
        let (_, theirs) = columns_b.iter().find(|(theirs, _)| *theirs == name)?;
        Some(format!(
            "{name}: {} -> {}",
            report::limit(&phases),
            report::limit(theirs)
        ))
    });
    let limits = limits.collect();
    let key = |step: &Phase| (step.series, step.worlds, step.players);
    for (step, window_a) in a.steps() {
        let Some((step_b, window_b)) = b.steps().find(|(other, _)| key(other) == key(step)) else {
            continue;
        };
        let (spreads_a, spreads_b) = (spreads(&step.thirds), spreads(&step_b.thirds));
        let numbers = report::numbers(window_a).into_iter();
        for ((column, was), (_, now)) in numbers.zip(report::numbers(window_b)) {
            let spread = |spreads: &BTreeMap<&str, f64>| spreads.get(column).map_or(0.0, |s| *s);
            let spread = spread(&spreads_a).max(spread(&spreads_b));
            let verdict = match (was, now) {
                (Some(was), Some(now)) => verdict(column, was, now, spread),
                (None, None) => Verdict::Same,
                _ => Verdict::Changed,
            };
            let change_pct = was.zip(now).filter(|&(was, _)| was != 0.0);
            changes.push(Change {
                series: step.series,
                worlds: step.worlds,
                players: step.players,
                column,
                a: was,
                b: now,
                change_pct: change_pct.map(|(was, now)| 100.0 * (now - was) / was.abs()),
                verdict,
            });
        }
    }
    Ok(Comparison {
        forced,
        limits,
        changes,
    })
}

/// Returns how far apart each column's values were across a step's `thirds`, with count columns
/// on the window's scale.
fn spreads(thirds: &[Summary]) -> BTreeMap<&'static str, f64> {
    let mut ranges: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    for third in thirds {
        for (column, value) in report::numbers(third) {
            let Some(value) = value else { continue };
            let (low, high) = ranges.entry(column).or_insert((value, value));
            (*low, *high) = (low.min(value), high.max(value));
        }
    }
    let thirds = thirds.len() as f64;
    let scale = |column| {
        if COUNTS.contains(&column) {
            thirds
        } else {
            1.0
        }
    };
    ranges
        .into_iter()
        .map(|(column, (low, high))| (column, scale(column) * (high - low)))
        .collect()
}

/// A change of `column` from `a` to `b` counts when it is over 10 % and over twice `spread`, the
/// larger spread of the two steps' thirds. For a count that should be 0, it counts when it
/// leaves or reaches 0.
fn verdict(column: &str, a: f64, b: f64, spread: f64) -> Verdict {
    let change = (b - a).abs();
    let from_zero = ZERO.contains(&column) && (a == 0.0) != (b == 0.0);
    if !from_zero && (change <= 0.10 * a.abs() || change <= 2.0 * spread) {
        Verdict::Same
    } else if NEUTRAL.contains(&column) {
        Verdict::Changed
    } else if (b > a) == MORE_IS_BETTER.contains(&column) {
        Verdict::Better
    } else {
        Verdict::Worse
    }
}

/// Writes compare.md and compare.json of `comparison` beside run `b`; gives compare.md's text.
pub fn write(comparison: &Comparison, a: &Run, b: &Run) -> Result<String> {
    let mut out = vec![format!("# Run {} against run {}\n", b.name(), a.name())];
    if !comparison.forced.is_empty() {
        out.push("Compared with --force, though these differ:\n".to_owned());
        out.extend(comparison.forced.iter().map(|forced| format!("- {forced}")));
    }
    out.push("\n## Limits\n".to_owned());
    out.extend(comparison.limits.iter().map(|limit| format!("- {limit}")));
    out.push("\n## Changes that count\n".to_owned());
    out.push("| series | W | N | column | A | B | change | verdict |".to_owned());
    out.push("|---|---|---|---|---|---|---|---|".to_owned());
    let changes = comparison.changes.iter();
    let counted: Vec<&Change> = changes.filter(|c| c.verdict != Verdict::Same).collect();
    for c in &counted {
        let (series, w, n, column) = (word(c.series), c.worlds, c.players, c.column);
        let (a, b, change) = (
            or_dash(c.a, ""),
            or_dash(c.b, ""),
            or_dash(c.change_pct, " %"),
        );
        let verdict = word(c.verdict);
        out.push(format!(
            "| {series} | {w} | {n} | {column} | {a} | {b} | {change} | {verdict} |"
        ));
    }
    let same = comparison.changes.len() - counted.len();
    out.push(format!("\n{same} other values are the same."));
    let text = out.join("\n") + "\n";
    folder::write_private(&b.dir.join("compare.md"), &text)?;
    let json = serde_json::to_string_pretty(comparison)? + "\n";
    folder::write_private(&b.dir.join("compare.json"), &json)?;
    Ok(text)
}
