//! `telemetry.report` and `telemetry.export`: a window's records and the book's unwritten
//! counts, summed and cut to the section asked for, or all of it with times to the hour for
//! handing on.

use std::collections::{BTreeMap, BTreeSet};

use trove_admin::results::{
    CallRow, ExportRun, IssueRow, TelemetryExport, TelemetryReport, TelemetrySummary, UsageRow,
};
use trove_admin::{TelemetryReportParams, TelemetrySection, TelemetryWindow};

use super::book::{Minute, Rows, Sum};
use super::catalog::{Catalog, Expects};

/// Outcomes that leave a call unanswered: no arm, no decode, an item RPC not served, an
/// interaction troved cancelled at its begin.
const UNANSWERED: [&str; 4] = ["unhandled", "undecodable", "not_served", "cancelled"];
/// Outcomes that leave a call unanswered unless it needs no answer (data/telemetry.yaml
/// `silent:`): read and dropped, in a layout troved does not read, an item RPC's payload of
/// another shape, an RPC with no interaction. `ignored:by_design` and `ignored:refused` are not
/// among them: the official server answered nothing either, or troved answered the refusal.
const DROPPED: [&str; 4] = [
    "ignored",
    "ignored:layout",
    "ignored:param_shape",
    "ignored:no_interaction",
];
/// Rows the summary lists of each kind.
const TOP: usize = 10;
/// Frames the summary lists.
const TOP_FRAMES: usize = 5;
/// Abilities the usage lists.
const TOP_ABILITIES: usize = 50;
/// The export's format, its first field.
const EXPORT_FORMAT: &str = "troveps-telemetry/1";
/// The call that is itself a desync: the client asks for the shot generator's seed again.
const RESYNC_RNG: &str = "ResyncRNG";

/// What the window covered: the runs that wrote into it, the minutes its records span and how
/// many there were.
#[derive(Debug, Default)]
pub(crate) struct Coverage {
    /// By the run's tag (in memory only; the export numbers them).
    pub(crate) runs: BTreeMap<String, RunSpan>,
    pub(crate) minutes: u64,
    pub(crate) records: u64,
    pub(crate) skipped: u64,
}

/// One run's part of a window: its first start and last end (UTC minutes), its records and
/// its build.
#[derive(Debug, Default)]
pub(crate) struct RunSpan {
    from: String,
    to: String,
    records: u64,
    troved: String,
    profile: Option<String>,
}

impl Coverage {
    /// Counts a record of `run`, by troved `troved` serving `profile`, from `from` to `to`.
    pub(crate) fn add(
        &mut self,
        run: &str,
        (from, to): (&str, &str),
        troved: &str,
        profile: Option<&str>,
    ) {
        self.records += 1;
        self.add_unwritten(run, (from, to), troved, profile);
        if let Some(span) = self.runs.get_mut(run) {
            span.records += 1;
        }
    }

    /// Counts what the book holds and has not written yet, as [`Coverage::add`] but no record.
    pub(crate) fn add_unwritten(
        &mut self,
        run: &str,
        (from, to): (&str, &str),
        troved: &str,
        profile: Option<&str>,
    ) {
        let span = self.runs.entry(run.to_owned()).or_insert_with(|| RunSpan {
            from: from.to_owned(),
            to: to.to_owned(),
            troved: troved.to_owned(),
            profile: profile.map(str::to_owned),
            ..RunSpan::default()
        });
        if from < span.from.as_str() {
            from.clone_into(&mut span.from);
        }
        if to > span.to.as_str() {
            to.clone_into(&mut span.to);
        }
        if let (Some(from), Some(to)) = (Minute::parse(from), Minute::parse(to)) {
            self.minutes += u64::try_from(to.0 - from.0).unwrap_or(0);
        }
    }

    /// The runs numbered 1 on in the order they first wrote, their tags left behind, their
    /// times to the hour.
    fn numbered(&self) -> Vec<ExportRun> {
        let mut spans: Vec<&RunSpan> = self.runs.values().collect();
        spans.sort_by(|a, b| a.from.cmp(&b.from).then(a.to.cmp(&b.to)));
        spans
            .into_iter()
            .zip(1..)
            .map(|(span, run)| ExportRun {
                run,
                from: hour(&span.from),
                to: hour(&span.to),
                records: span.records,
                troved: span.troved.clone(),
                profile: span.profile.clone(),
            })
            .collect()
    }
}

/// A UTC minute of the files (`2026-11-24T10:41Z`) cut to its hour (`2026-11-24T10:00Z`); any
/// other text is left empty.
fn hour(minute: &str) -> String {
    Minute::parse(minute).map_or_else(String::new, |minute| {
        Minute(minute.0 - minute.0.rem_euclid(60)).to_string()
    })
}

/// Whether some of `row`'s calls went unanswered ([`UNANSWERED`], [`DROPPED`]).
pub(crate) fn unanswered(row: &CallRow) -> bool {
    unanswered_n(row) > 0
}

/// How many of `row`'s calls went unanswered.
fn unanswered_n(row: &CallRow) -> u64 {
    let silent = Expects::from_name(&row.expects) == Expects::None;
    let outcomes = UNANSWERED.iter().chain(DROPPED.iter().filter(|_| !silent));
    outcomes.filter_map(|outcome| row.out.get(*outcome)).sum()
}

/// The `ResyncRNG` calls of `calls` as the desync they are, `desync`/`resync_rng`.
fn resync_rng(calls: &[CallRow]) -> Option<IssueRow> {
    let calls: Vec<&CallRow> = calls.iter().filter(|row| row.name == RESYNC_RNG).collect();
    let n = calls.iter().map(|row| row.n).sum();
    (n > 0).then(|| IssueRow {
        class: "desync".to_owned(),
        key: "resync_rng".to_owned(),
        n,
        first: calls
            .iter()
            .map(|row| row.first.clone())
            .min()
            .unwrap_or_default(),
        last: calls
            .iter()
            .map(|row| row.last.clone())
            .max()
            .unwrap_or_default(),
    })
}

/// The usage section: the feature areas by the calls troved handled in each, the rows counted,
/// and of the abilities the [`TOP_ABILITIES`] used most, the rest summed as `<rest>`.
fn usage(calls: &[CallRow], rows: Vec<UsageRow>) -> Vec<UsageRow> {
    let mut areas: BTreeMap<&str, u64> = BTreeMap::new();
    for call in calls {
        let handled = call.out.get("handled").copied().unwrap_or(0);
        if handled > 0 {
            *areas.entry(call.area.as_str()).or_default() += handled;
        }
    }
    let (mut abilities, mut usage): (Vec<UsageRow>, Vec<UsageRow>) =
        rows.into_iter().partition(|row| row.what == "ability");
    abilities.sort_by_key(|row| std::cmp::Reverse(row.n));
    if abilities.len() > TOP_ABILITIES {
        let rest = abilities.split_off(TOP_ABILITIES - 1);
        abilities.push(UsageRow {
            what: "ability".to_owned(),
            key: "<rest>".to_owned(),
            world: None,
            n: rest.iter().map(|row| row.n).sum(),
            peak: 0,
        });
    }
    let areas = areas.into_iter().map(|(area, n)| UsageRow {
        what: "area".to_owned(),
        key: area.to_owned(),
        world: None,
        n,
        peak: 0,
    });
    let mut all: Vec<UsageRow> = areas.chain(abilities).collect();
    all.append(&mut usage);
    all
}

/// The rows of `sum` with the desyncs the calls hold, each call marked if the official server
/// answered it, and their summary.
fn summarize(sum: &Sum, coverage: &Coverage, catalog: &Catalog) -> (Rows, TelemetrySummary) {
    let mut rows = sum.rows();
    if let Some(resync) = resync_rng(&rows.calls) {
        rows.issues.push(resync);
    }
    for row in &mut rows.calls {
        row.officially_answered = catalog.officially_answered(&row.name);
    }
    let desyncs = rows
        .issues
        .iter()
        .filter(|row| row.class == "desync")
        .map(|row| row.n)
        .sum();
    let sessions = rows.hist.get("session_s");
    let mut top_unanswered: Vec<CallRow> = rows
        .calls
        .iter()
        .filter(|row| unanswered(row))
        .cloned()
        .collect();
    let never: BTreeSet<&str> = rows
        .replies
        .iter()
        .filter(|row| row.never > 0)
        .map(|row| row.ask.as_str())
        .collect();
    let unanswered_kinds = {
        let mut kinds: BTreeSet<&str> =
            top_unanswered.iter().map(|row| row.name.as_str()).collect();
        kinds.extend(&never);
        kinds.len() as u64
    };
    top_unanswered.sort_by_key(|row| {
        (
            !row.officially_answered,
            Expects::from_name(&row.expects),
            std::cmp::Reverse(unanswered_n(row)),
        )
    });
    top_unanswered.truncate(TOP);
    let mut top_issues = rows.issues.clone();
    top_issues.sort_by_key(|row| std::cmp::Reverse(row.n));
    top_issues.truncate(TOP);
    let crash_risk = |key: &str| -> u64 {
        let rows = rows.issues.iter();
        let rows = rows.filter(|row| row.class == "crash_risk" && row.key == key);
        rows.map(|row| row.n).sum()
    };
    let mut largest_frames: Vec<UsageRow> = rows
        .usage
        .iter()
        .filter(|row| row.what == "frame_max")
        .cloned()
        .collect();
    largest_frames.sort_by_key(|row| std::cmp::Reverse(row.peak));
    largest_frames.truncate(TOP_FRAMES);
    let longest_lists = rows
        .usage
        .iter()
        .filter(|row| row.what == "long_list")
        .cloned()
        .collect();
    let peak_players: BTreeMap<String, u64> = rows
        .usage
        .iter()
        .filter(|row| row.what == "players")
        .map(|row| (row.key.clone(), row.peak))
        .collect();
    let summary = TelemetrySummary {
        runs: coverage.runs.len() as u64,
        minutes: coverage.minutes,
        records: coverage.records,
        sessions: sessions.map_or(0, |hist| hist.count),
        session_p50_s: sessions.and_then(|hist| hist.percentile(50.0)),
        session_p90_s: sessions.and_then(|hist| hist.percentile(90.0)),
        peak_players,
        unanswered: unanswered_kinds,
        top_unanswered,
        top_issues,
        desyncs,
        crash_suspects: crash_risk("crash_suspect"),
        stalls: crash_risk("stall"),
        largest_frames,
        longest_lists,
        think_p99_ns: rows
            .hist
            .get("think_ns")
            .and_then(|hist| hist.percentile(99.0)),
        think_p99_worst_ns: rows
            .usage
            .iter()
            .find(|row| row.what == "ticks" && row.key == "think_p99_worst_ns")
            .map(|row| row.peak),
    };
    (rows, summary)
}

/// The calls the client can send that `calls` never saw, with what each expects.
fn unseen(calls: &[CallRow], catalog: &Catalog) -> Vec<String> {
    let seen: BTreeSet<(&str, &str)> = calls
        .iter()
        .map(|row| (row.kind.as_str(), row.name.as_str()))
        .collect();
    catalog
        .client_calls()
        .filter(|(_, kind, name)| !seen.contains(&(*kind, *name)))
        .map(|(role, kind, name)| {
            let expects = catalog.expects(name).name();
            format!("{role} {kind} {name} (expects {expects})")
        })
        .collect()
}

/// The report of `sum` over the window `from` to `to`.
pub(crate) fn build(
    sum: &Sum,
    coverage: &Coverage,
    params: TelemetryReportParams,
    from: Option<Minute>,
    to: Minute,
    catalog: &Catalog,
) -> TelemetryReport {
    let (rows, summary) = summarize(sum, coverage, catalog);
    let mut report = TelemetryReport {
        section: params.section.name().to_owned(),
        window: params.window.name().to_owned(),
        from: from.map(|from| from.to_string()),
        to: to.to_string(),
        summary,
        skipped_lines: coverage.skipped,
        ..TelemetryReport::default()
    };
    match params.section {
        TelemetrySection::Summary => {}
        TelemetrySection::Calls => {
            if params.all {
                report.unseen = unseen(&rows.calls, catalog);
            }
            report.calls = rows
                .calls
                .into_iter()
                .filter(|row| !params.unanswered || unanswered(row))
                .collect();
            report.replies = rows
                .replies
                .into_iter()
                .filter(|row| !params.unanswered || row.never > 0)
                .collect();
        }
        TelemetrySection::Issues => {
            report.issues = rows.issues;
            report.samples = rows.samples;
        }
        TelemetrySection::Usage => {
            report.usage = usage(&rows.calls, rows.usage);
            report.hist = rows.hist;
        }
    }
    report
}

/// The export's header: the exporting troved's build and what it serves.
pub(crate) struct Head {
    pub(crate) troved: String,
    pub(crate) commit: Option<String>,
    pub(crate) schema_set: String,
    pub(crate) profile: Option<String>,
}

/// The export of `sum` over `window`: every section as the report gives it, every time cut to
/// the UTC hour and the runs numbered instead of tagged.
pub(crate) fn export(
    sum: &Sum,
    coverage: &Coverage,
    window: TelemetryWindow,
    (from, to): (Option<Minute>, Minute),
    catalog: &Catalog,
    head: Head,
) -> TelemetryExport {
    let (mut rows, mut summary) = summarize(sum, coverage, catalog);
    let calls = summary.top_unanswered.iter_mut().chain(&mut rows.calls);
    for row in calls {
        row.first = hour(&row.first);
        row.last = hour(&row.last);
    }
    for row in summary.top_issues.iter_mut().chain(&mut rows.issues) {
        row.first = hour(&row.first);
        row.last = hour(&row.last);
    }
    TelemetryExport {
        format: EXPORT_FORMAT.to_owned(),
        troved: head.troved,
        commit: head.commit,
        schema_set: head.schema_set,
        profile: head.profile,
        window: window.name().to_owned(),
        from: from.map(|from| hour(&from.to_string())),
        to: hour(&to.to_string()),
        runs: coverage.numbered(),
        summary,
        unseen: unseen(&rows.calls, catalog),
        usage: usage(&rows.calls, rows.usage),
        calls: rows.calls,
        replies: rows.replies,
        issues: rows.issues,
        samples: rows.samples,
        hist: rows.hist,
        skipped_lines: coverage.skipped,
    }
}
