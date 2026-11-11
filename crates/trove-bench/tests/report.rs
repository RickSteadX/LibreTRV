//! The report and compare on made-up runs of one tier world with 128 and 256 players: a
//! staleness p99 40 % worse is worse and one 5 % worse the same, a store busy share 15 % higher
//! within twice its thirds' spread the same, lossy drops going from 0 to 3 count, runs of
//! different splits are compared only when forced, and a column whose top step passed reads
//! "≥ 256, not reached". Every value is made up.

use std::collections::BTreeMap;
use std::path::PathBuf;

use trove_admin::results::Histogram;
use trove_bench::compare::{self, Verdict};
use trove_bench::folder::RunRecord;
use trove_bench::judge::{Judgement, Outcome, Summary};
use trove_bench::plan::Series;
use trove_bench::report::{self, Run};
use trove_bench::run::{Kind, Phase};
use trove_bench::units::Split;

/// A passing step of `players` in 45 s, its views of each other `stale_ms` old, `dropped` of its
/// 10,000 frames dropped, the same in each third.
fn step(players: usize, stale_ms: u64, dropped: u64) -> Phase {
    let mut staleness = Histogram::default();
    for _ in 0..900 {
        staleness.record(stale_ms * 1_000_000);
    }
    let window = Summary {
        wall_ns: 45_000_000_000,
        players: players as u64,
        staleness,
        frames: 10_000,
        dropped,
        ..Summary::default()
    };
    Phase {
        schema: "troveps-bench-step/1".to_owned(),
        column: "t01".to_owned(),
        series: Series::Tier,
        kind: Kind::Step,
        worlds: 1,
        players,
        judgement: Some(Judgement {
            outcome: Outcome::Pass,
            breaches: Vec::new(),
            no_data: Vec::new(),
            tags: Vec::new(),
        }),
        tags: Vec::new(),
        times: BTreeMap::new(),
        calls: BTreeMap::new(),
        thirds: vec![window.clone(); 3],
        summary: Some(window),
        log: None,
    }
}

fn run(split: Split, phases: Vec<Phase>) -> Run {
    let record = RunRecord {
        split: Some(split),
        ..RunRecord::default()
    };
    Run {
        dir: PathBuf::from("a-run"),
        record,
        phases,
        unread: 0,
    }
}

#[test]
fn compare_counts_real_changes_and_the_report_reads_the_limit() {
    let mut a = run(
        Split::FourTwo,
        vec![step(128, 1_000, 0), step(256, 1_000, 0)],
    );
    let mut b = run(
        Split::FourTwo,
        vec![step(128, 1_400, 3), step(256, 1_050, 0)],
    );
    // The store busy 50 % at 128 in A, its thirds 40 to 50 %, and 57.5 % in B.
    let busy = |phase: &mut Phase, window: f64, thirds: [f64; 3]| {
        phase.summary.as_mut().unwrap().store_busy = Some(window);
        for (third, busy) in phase.thirds.iter_mut().zip(thirds) {
            third.store_busy = Some(busy);
        }
    };
    busy(&mut a.phases[0], 0.5, [0.4, 0.45, 0.5]);
    busy(&mut b.phases[0], 0.575, [0.575; 3]);
    let compared = compare::compare(&a, &b, false).unwrap();
    let verdict = |players, column| {
        let change = compared.changes.iter();
        let mut change = change.filter(|c| c.players == players && c.column == column);
        change.next().unwrap().verdict
    };
    assert_eq!(verdict(128, "stale_p99_ms"), Verdict::Worse);
    assert_eq!(verdict(256, "stale_p99_ms"), Verdict::Same);
    assert_eq!(verdict(128, "store_busy_wall_pct"), Verdict::Same);
    assert_eq!(verdict(128, "lossy_drops"), Verdict::Worse);
    assert_eq!(verdict(256, "lossy_drops"), Verdict::Same);
    assert_eq!(
        compared.limits,
        ["t01: ≥ 256, not reached -> ≥ 256, not reached"]
    );

    let other = run(Split::ThreeThree, vec![step(128, 1_000, 0)]);
    let refused = compare::compare(&a, &other, false).unwrap_err();
    assert!(format!("{refused:#}").contains("split"), "{refused:#}");
    let forced = compare::compare(&a, &other, true).unwrap();
    assert_eq!(forced.forced.len(), 1, "{:?}", forced.forced);

    let markdown = report::markdown(&a);
    assert!(
        markdown.contains("- t01, 1 tier world: ≥ 256, not reached."),
        "{markdown}"
    );
    assert_eq!(report::csv(&a).lines().count(), 3);
}
