//! What a run does: the profiles' columns of worlds and their ladders of
//! players, the windows each step takes, where a ladder goes after a step's outcome, the points
//! pre-explore hops over, and the CPU split the smoke's calibration step recommends.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::judge::Outcome;
use crate::units::Split;

/// Login starts a second at most while players are added.
pub const LOGIN_RATE: usize = 8;
/// The smoke's step of 1 world whose CPU calibrates the split.
pub const CALIBRATION: usize = 16;
/// The most explorers a world has.
const EXPLORERS: usize = 4;
/// The fight profile's puppets, trvd's most ([`Profile::fighters`]).
pub const FIGHTERS: usize = 8;
/// The pre-explore grid's spacing in blocks, and how far past the disc its points go. Points
/// 256 apart leave no spot farther than 181 blocks from one, under the stream reach of 192 with
/// room for whole columns; within the disc's radius plus 300 they reach every column a walker
/// in the disc gets (the plan test).
const SPACING: f32 = 256.0;
const PAST_DISC: f32 = 300.0;
/// What a column takes after its last step, at most: the logout, the used baseline's margin and
/// trvd's stop.
const COLUMN_END: Duration = Duration::from_secs(60);

/// How much a run measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    /// 1 and 2 worlds, up to 16 players, in about 7 minutes; its 16-player step calibrates the
    /// split.
    Smoke,
    /// 1, 4 and 16 tier worlds and 16 flat ones, up to 256 players, in about 40 minutes.
    Standard,
    /// 1 to 16 tier worlds and 16 and 64 flat ones, up to 512 players, in up to 3 hours: only with
    /// `--yes`.
    Large,
    /// 1, 2, 4 and 8 tier worlds, each rising to 64 players, up to 512, in about an hour; for the
    /// whole machine's split.
    #[value(name = "worlds64")]
    #[serde(rename = "worlds64")]
    Worlds64,
    /// 1 tier world from 16 players up until a step fails, with one step halfway back, its players
    /// on rays to the world's edge ([`Profile::walk`]); for the whole machine's split.
    #[value(name = "world1")]
    #[serde(rename = "world1")]
    World1,
    /// 1 tier world from 16 players up until a step fails, with one step halfway back, its
    /// players walking on the disc of 64 round 8 puppets that fight mobs near the spawn
    /// ([`Profile::fighters`]): the combat path and its fan-out.
    Fight,
    /// A potato's (a Raspberry Pi 4 or a dual-core laptop, `--split 3+1` or `1+1`, with the
    /// potato's guards): 1 tier world from 2 players up until a step fails, with one step halfway
    /// back, on the disc of 128.
    Potato,
}

/// Tier worlds, with ground, mobs and streaming, or flat ones with none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Series {
    Tier,
    Flat,
}

/// One column: its worlds, served by one fresh trvd, and the players its steps rise through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnPlan {
    /// `t01`, `f16`, ...: the series' letter and the worlds.
    pub name: String,
    pub series: Series,
    pub worlds: usize,
    pub ladder: Vec<usize>,
}

impl ColumnPlan {
    fn new(series: Series, worlds: usize, ladder: Vec<usize>) -> Self {
        let letter = if series == Series::Tier { 't' } else { 'f' };
        Self {
            name: format!("{letter}{worlds:02}"),
            series,
            worlds,
            ladder,
        }
    }
}

/// How long a profile's phases take, how far its players walk, and its time cap.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Windows {
    /// The shortest and the longest warm-up after a step's last join.
    pub warmup: (Duration, Duration),
    pub steady: Duration,
    /// Each idle baseline: fresh worlds before any login, used ones after the logout.
    pub baseline: Duration,
    /// The walkers' disc, in blocks.
    pub radius: f32,
    /// Whether a failing step is followed by one at the halfway number of players.
    pub refine: bool,
    pub cap: Duration,
}

impl Windows {
    /// How long a step adding `new` players may take: their ramp, the longest warm-up and the
    /// steady window, and the column's end after it.
    fn step_time(&self, new: usize) -> Duration {
        let ramp = Duration::from_secs(new.div_ceil(LOGIN_RATE) as u64);
        ramp + self.warmup.1 + self.steady + self.baseline + COLUMN_END
    }

    /// Whether a step adding `new` players, started `elapsed` into the run, ends inside the cap.
    pub fn fits(&self, elapsed: Duration, new: usize) -> bool {
        elapsed + self.step_time(new) <= self.cap
    }
}

impl Profile {
    /// How its players walk: world1's rays from the spawn at three times the base speed, the
    /// others' disc.
    pub fn walk(self) -> crate::walker::Walk {
        let walk = crate::walker::Walk::default();
        match self {
            Self::World1 => crate::walker::Walk {
                speed: 3.0 * walk.speed,
                rays: true,
                ..walk
            },
            _ => walk,
        }
    }

    /// Its windows.
    pub fn windows(self) -> Windows {
        let s = Duration::from_secs;
        match self {
            Self::Smoke => Windows {
                warmup: (s(10), s(30)),
                steady: s(15),
                baseline: s(5),
                radius: 64.0,
                refine: false,
                cap: s(12 * 60),
            },
            Self::Standard => Windows {
                warmup: (s(15), s(45)),
                steady: s(45),
                baseline: s(20),
                radius: 256.0,
                refine: true,
                cap: s(50 * 60),
            },
            Self::Large => Windows {
                warmup: (s(15), s(120)),
                steady: s(90),
                baseline: s(20),
                radius: 256.0,
                refine: true,
                cap: s(3 * 3600),
            },
            Self::Worlds64 => Windows {
                warmup: (s(15), s(60)),
                steady: s(45),
                baseline: s(20),
                radius: 256.0,
                refine: false,
                cap: s(90 * 60),
            },
            Self::World1 => Windows {
                warmup: (s(15), s(60)),
                steady: s(45),
                baseline: s(20),
                radius: 256.0,
                refine: true,
                cap: s(60 * 60),
            },
            Self::Fight => Windows {
                warmup: (s(15), s(60)),
                steady: s(45),
                baseline: s(20),
                radius: 64.0,
                refine: true,
                cap: s(60 * 60),
            },
            Self::Potato => Windows {
                warmup: (s(15), s(90)),
                steady: s(45),
                baseline: s(20),
                radius: 128.0,
                refine: true,
                cap: s(60 * 60),
            },
        }
    }

    /// The puppets that fight in each step of its tier world, shown to its players: 8 for fight,
    /// else none.
    pub fn fighters(self) -> usize {
        if self == Self::Fight { FIGHTERS } else { 0 }
    }

    /// Its columns in the order they run, the flat ones last so that a cap cut loses them first.
    /// Each ladder starts at 16 players, or 2 a world, so that every world has relay pairs.
    pub fn columns(self) -> Vec<ColumnPlan> {
        let (tiers, flats, top): (&[usize], &[usize], usize) = match self {
            Self::Smoke => {
                let calibration = ColumnPlan::new(Series::Tier, 1, vec![2, 4, CALIBRATION]);
                return vec![calibration, ColumnPlan::new(Series::Tier, 2, vec![4])];
            }
            Self::Standard => (&[1, 4, 16], &[16], 256),
            Self::Large => (&[1, 2, 4, 8, 16], &[16, 64], 512),
            Self::Worlds64 => {
                let column = |worlds: usize| {
                    let ladder = [16, 32, 48, 64].map(|each| each * worlds).to_vec();
                    ColumnPlan::new(Series::Tier, worlds, ladder)
                };
                return [1, 2, 4, 8].map(column).to_vec();
            }
            Self::World1 => {
                let ladder = vec![16, 32, 48, 64, 80, 96, 128, 160, 192, 256, 320, 384, 512];
                return vec![ColumnPlan::new(Series::Tier, 1, ladder)];
            }
            Self::Fight => {
                let ladder = vec![16, 24, 32, 48, 64, 96, 128];
                return vec![ColumnPlan::new(Series::Tier, 1, ladder)];
            }
            Self::Potato => {
                let ladder = vec![2, 4, 8, 12, 16, 24, 32, 48, 64];
                return vec![ColumnPlan::new(Series::Tier, 1, ladder)];
            }
        };
        let ladder = |worlds: usize| -> Vec<usize> {
            let first = (2 * worlds).max(16);
            match self {
                Self::Large => [16, 32, 64, 96, 128, 192, 256, 384, 512]
                    .into_iter()
                    .filter(|&n| n >= first)
                    .collect(),
                _ => std::iter::successors(Some(first), |n| Some(n * 2))
                    .take_while(|&n| n <= top)
                    .collect(),
            }
        };
        let tier = tiers.iter().map(|&w| (Series::Tier, w));
        let flat = flats.iter().map(|&w| (Series::Flat, w));
        tier.chain(flat)
            .map(|(series, worlds)| ColumnPlan::new(series, worlds, ladder(worlds)))
            .collect()
    }
}

/// A step a ladder asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub players: usize,
    /// At the halfway number between the last pass and the first fail, players logged out to
    /// reach it.
    pub refining: bool,
}

/// Where a column's ladder goes: up while steps pass; a failing, invalid or contended step ends
/// it, a failing one after a pass with at most one refining step at the halfway number.
#[derive(Debug, Clone)]
pub struct Ladder {
    steps: Vec<usize>,
    next: usize,
    passed: Option<usize>,
    refine: bool,
    ended: bool,
}

impl Ladder {
    pub fn new(steps: Vec<usize>, refine: bool) -> Self {
        Self {
            steps,
            next: 0,
            passed: None,
            refine,
            ended: false,
        }
    }

    /// The next step after the last one's players and outcome; none when the ladder ends.
    pub fn next(&mut self, last: Option<(usize, Outcome)>) -> Option<Step> {
        if self.ended {
            return None;
        }
        if let Some((players, outcome)) = last {
            match outcome {
                Outcome::Pass => self.passed = Some(players),
                Outcome::NoData => {}
                Outcome::Fail => {
                    self.ended = true;
                    let half = self.passed.map(|passed| (passed, (passed + players) / 2));
                    let between = half.filter(|&(passed, half)| passed < half && half < players);
                    return between.filter(|_| self.refine).map(|(_, players)| Step {
                        players,
                        refining: true,
                    });
                }
                Outcome::Invalid | Outcome::Contended => {
                    self.ended = true;
                    return None;
                }
            }
        }
        let players = self.steps.get(self.next).copied();
        self.next += 1;
        self.ended = players.is_none();
        players.map(|players| Step {
            players,
            refining: false,
        })
    }
}

/// How far from a world's spawn pre-explore makes the ground for the disc of `radius`: 300 blocks
/// past it.
pub fn explore_reach(radius: f32) -> f32 {
    radius + PAST_DISC
}

/// The points pre-explore hops over, offsets from a world's spawn: a grid around it out to
/// [`explore_reach`], the spawn first. 13 at the default 256, 9 at the smoke's 64.
pub fn explore_points(radius: f32) -> Vec<[f32; 2]> {
    let limit = explore_reach(radius);
    let n = (limit / SPACING) as i32;
    let grid = (-n..=n).flat_map(|i| (-n..=n).map(move |j| [i as f32, j as f32]));
    let mut points: Vec<[f32; 2]> = grid
        .map(|[i, j]| [i * SPACING, j * SPACING])
        .filter(|[x, z]| x.hypot(*z) <= limit)
        .collect();
    points.sort_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])));
    points
}

/// The explorers of each world: up to 4, fewer when the first step has fewer players a world.
pub fn explorers(first: usize, worlds: usize) -> usize {
    (first / worlds.max(1)).min(EXPLORERS)
}

/// The longest pre-explore of `plan` on the disc of `radius`: each explorer's hops, 30 s at
/// most each; none for flat worlds.
pub fn explore_time(plan: &ColumnPlan, radius: f32) -> Duration {
    if plan.series == Series::Flat {
        return Duration::ZERO;
    }
    let each = explorers(plan.ladder[0], plan.worlds).max(1);
    let hops = explore_points(radius).len().div_ceil(each);
    crate::swarm::HOP_WAIT * hops as u32
}

/// The split the calibration step's steady window recommends by the bench's CPU and that of
/// trvd's tokio threads, in cores: `3+3` when the bench used at least as much, else `4+2`.
/// `4+2` serves min(2/b, 3/t) frames a second for b and t the CPU per frame on each side, `3+3`
/// min(3/b, 2/t), which is more exactly when b is at least t.
pub fn recommend(bench_cpu: f64, trvd_cpu: f64) -> Split {
    if bench_cpu >= trvd_cpu {
        Split::ThreeThree
    } else {
        Split::FourTwo
    }
}
