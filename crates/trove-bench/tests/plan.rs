//! The sweep's plan: the standard profile's columns and ladders, the flat column last; a ladder
//! going up while steps pass, a failing step ending it with one step at the halfway number, an
//! invalid one ending it with none; a step past the cap not started; the pre-explore grid
//! reaching every column a walker in the disc gets; and the split the calibration recommends.

use std::collections::HashSet;
use std::time::Duration;

use trove_bench::judge::Outcome;
use trove_bench::plan::{self, Ladder, Profile, Series, Step};
use trove_bench::units::Split;
use trove_world::stream::{STREAM_RADIUS, stream_offsets};
use trove_world::{COLUMN_EDGE, column_origin};

/// The steps a ladder of `steps` takes when each comes out as `outcome` says.
fn walk(steps: &[usize], refine: bool, outcome: impl Fn(usize) -> Outcome) -> Vec<Step> {
    let (mut ladder, mut taken, mut last) = (Ladder::new(steps.to_vec(), refine), Vec::new(), None);
    while let Some(step) = ladder.next(last) {
        taken.push(step);
        last = Some((step.players, outcome(step.players)));
    }
    taken
}

/// The columns within stream reach of the column at `here`.
fn reach(here: [i32; 2]) -> impl Iterator<Item = [i32; 2]> {
    let offsets = stream_offsets(STREAM_RADIUS).into_iter();
    offsets.map(move |[dx, dz]| [here[0] + dx * COLUMN_EDGE, here[1] + dz * COLUMN_EDGE])
}

#[test]
fn the_sweep_climbs_its_ladders_inside_the_cap_and_explores_the_whole_disc() {
    // Standard: 1, 4 and 16 tier worlds, then 16 flat ones, from 16 players (2 a world at 16
    // worlds) doubling to 256.
    let columns = Profile::Standard.columns();
    let names: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(names, ["t01", "t04", "t16", "f16"]);
    assert_eq!(columns[0].ladder, [16, 32, 64, 128, 256]);
    assert_eq!(columns[1].ladder, columns[0].ladder);
    assert_eq!(columns[2].ladder, [32, 64, 128, 256]);
    assert_eq!(
        (columns[3].series, &columns[3].ladder),
        (Series::Flat, &columns[2].ladder)
    );
    let smoke = Profile::Smoke.columns();
    let smoke: Vec<(usize, &[usize])> = smoke.iter().map(|c| (c.worlds, &c.ladder[..])).collect();
    assert_eq!(smoke, [(1, &[2, 4, 16][..]), (2, &[4][..])]);

    // Up while steps pass; a fail at 128 after a pass at 64 adds 96 and ends; an invalid step, a
    // fail with no pass before it, or a fail where the profile does not refine, ends at once.
    let ladder = [16, 32, 64, 128, 256];
    let players = |steps: Vec<Step>| -> Vec<(usize, bool)> {
        steps
            .iter()
            .map(|step| (step.players, step.refining))
            .collect()
    };
    let fails_at = |top: usize| {
        move |n: usize| {
            if n >= top {
                Outcome::Fail
            } else {
                Outcome::Pass
            }
        }
    };
    assert_eq!(
        players(walk(&ladder, true, fails_at(128))),
        [
            (16, false),
            (32, false),
            (64, false),
            (128, false),
            (96, true)
        ]
    );
    assert_eq!(players(walk(&ladder, true, fails_at(1_000))).len(), 5);
    assert_eq!(players(walk(&ladder, true, fails_at(16))), [(16, false)]);
    assert_eq!(
        players(walk(&ladder, false, fails_at(32))),
        [(16, false), (32, false)]
    );
    let invalid = |n: usize| {
        if n == 32 {
            Outcome::Invalid
        } else {
            Outcome::Pass
        }
    };
    assert_eq!(
        players(walk(&ladder, true, invalid)),
        [(16, false), (32, false)]
    );

    // A step starts only when its ramp, longest warm-up, steady window and the column's end fit
    // in the cap.
    let windows = Profile::Standard.windows();
    let left = windows.cap - windows.step_time(32);
    assert!(windows.fits(Duration::ZERO, 32) && windows.fits(left, 32));
    assert!(!windows.fits(left + Duration::from_secs(1), 32));
    assert!(windows.step_time(256) > windows.step_time(16));

    // 13 points at the default radius and 9 at the smoke's; wherever the spawn lies in its
    // column, every column within reach of a walker in the disc is within reach of one.
    for (radius, count) in [(256.0f32, 13), (64.0, 9)] {
        let points = plan::explore_points(radius);
        assert_eq!(points.len(), count, "{points:?}");
        assert_eq!(points[0], [0.0, 0.0]);
        for spawn in [[0.0f32, 0.0], [7.5, 3.25], [15.9, 15.9], [-100.5, 37.0]] {
            let column = |x: f32, z: f32| {
                column_origin((spawn[0] + x).floor() as i32, (spawn[1] + z).floor() as i32)
            };
            let covered: HashSet<[i32; 2]> = points
                .iter()
                .flat_map(|&[x, z]| reach(column(x, z)))
                .collect();
            let r = radius as i32;
            let disc = (-r..=r).flat_map(|x| (-r..=r).map(move |z| (x as f32, z as f32)));
            let walked: HashSet<[i32; 2]> = disc
                .filter(|(x, z)| x.hypot(*z) <= radius)
                .map(|(x, z)| column(x, z))
                .collect();
            for needed in walked.into_iter().flat_map(reach) {
                assert!(
                    covered.contains(&needed),
                    "radius {radius}, spawn {spawn:?}: {needed:?}"
                );
            }
        }
    }
    assert_eq!(plan::explorers(16, 1), 4);
    assert_eq!(plan::explorers(32, 16), 2);

    // The split: 3+3 when the players used at least troved's tokio CPU, else 4+2.
    assert_eq!(plan::recommend(1.2, 0.9), Split::ThreeThree);
    assert_eq!(plan::recommend(1.0, 1.0), Split::ThreeThree);
    assert_eq!(plan::recommend(0.7, 1.0), Split::FourTwo);
}
