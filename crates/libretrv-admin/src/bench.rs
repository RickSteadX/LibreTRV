//! The load test of a running trvd: a crowd of players it runs itself in one world, more or fewer
//! at will, and what they cost (`bench.set`, `bench.show`, `bench.stop`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::types::{InvalidValue, WorldId, WorldRef};

/// The most players a test puts in its world.
pub const BENCH_PLAYERS_MAX: u32 = 256;
/// How long a test lasts when nobody stops it, in minutes.
pub const BENCH_MINUTES_DEFAULT: u32 = 30;
/// The longest [`BenchSetParams::minutes`].
pub const BENCH_MINUTES_MAX: u32 = 240;
/// How many of its last seconds a report covers when none are named.
pub const BENCH_SECONDS_DEFAULT: u32 = 10;
/// The most [`BenchShowParams::seconds`].
pub const BENCH_SECONDS_MAX: u32 = 60;

/// What the players of a test do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchActivity {
    /// Half of them fight, a quarter walk and a quarter roam.
    #[default]
    Mix,
    /// All walk about the spawn, in sight of one another: the most movement to relay.
    Walk,
    /// All walk about and swing at what is near.
    Fight,
    /// All ride their mounts far out, each its own way: the most ground to make and send.
    Roam,
}

impl BenchActivity {
    /// Every activity.
    pub const ALL: [Self; 4] = [Self::Mix, Self::Walk, Self::Fight, Self::Roam];

    /// Its name on the wire and the command line.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Mix => "mix",
            Self::Walk => "walk",
            Self::Fight => "fight",
            Self::Roam => "roam",
        }
    }
}

impl fmt::Display for BenchActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for BenchActivity {
    type Err = InvalidValue;

    fn from_str(name: &str) -> Result<Self, InvalidValue> {
        (Self::ALL.into_iter())
            .find(|activity| activity.name().eq_ignore_ascii_case(name))
            .ok_or_else(|| InvalidValue::new("the players mix, walk, fight or roam"))
    }
}

/// Parameters of `bench.set`. The first starts a test and names its world; later ones change how
/// many players it has.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchSetParams {
    /// How many players, at most [`BENCH_PLAYERS_MAX`]; 0 stops the test.
    pub players: u32,
    /// The world, given when a test starts and only then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<WorldRef>,
    /// What they do, chosen when a test starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<BenchActivity>,
    /// Keep them from the real players' sight, chosen when a test starts.
    #[serde(default)]
    pub hidden: bool,
    /// Minutes from now until the test stops by itself, at most [`BENCH_MINUTES_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

impl BenchSetParams {
    /// Checks its numbers.
    pub fn check(&self) -> Result<(), InvalidValue> {
        if self.players > BENCH_PLAYERS_MAX {
            return Err(InvalidValue::new(format!(
                "players must be 0 to {BENCH_PLAYERS_MAX}"
            )));
        }
        match self.minutes {
            Some(minutes) if !(1..=BENCH_MINUTES_MAX).contains(&minutes) => Err(InvalidValue::new(
                format!("minutes must be 1 to {BENCH_MINUTES_MAX}"),
            )),
            _ => Ok(()),
        }
    }
}

/// Parameters of `bench.show`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchShowParams {
    /// How many of the last seconds to measure, 1 to [`BENCH_SECONDS_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
}

impl BenchShowParams {
    /// Checks its number.
    pub fn check(&self) -> Result<(), InvalidValue> {
        match self.seconds {
            Some(seconds) if !(1..=BENCH_SECONDS_MAX).contains(&seconds) => Err(InvalidValue::new(
                format!("seconds must be 1 to {BENCH_SECONDS_MAX}"),
            )),
            _ => Ok(()),
        }
    }
}

/// How a world bore its players over a [`BenchWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchVerdict {
    /// Players notice nothing.
    Smooth,
    /// It keeps up, with little to spare or a stutter now and then.
    Strained,
    /// It falls behind: moves come late or are lost.
    Overloaded,
}

impl fmt::Display for BenchVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Smooth => "smooth",
            Self::Strained => "strained",
            Self::Overloaded => "overloaded",
        })
    }
}

/// What the test's world and trvd did over some seconds with the same players in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchWindow {
    /// The seconds measured: fewer than asked for right after the players settled.
    pub seconds: f64,
    /// What the numbers below say of it.
    pub verdict: BenchVerdict,
    /// Every player in the world, the real ones too.
    pub players: u64,
    /// Its mobs.
    pub mobs: u64,
    /// The mobs that act, near a player.
    pub mobs_awake: u64,
    /// Processor time of trvd in percent of one core, without what playing the crowd took.
    pub cpu_percent: f64,
    /// What playing the crowd took, which real players' own machines do.
    pub crowd_cpu_percent: f64,
    /// How busy the world's own thread was. A world has one: at 100 it is full.
    pub world_thread_percent: f64,
    /// How long the world took to work out a think, one each 40 ms, in 99 of 100, in milliseconds.
    pub think_p99_ms: f64,
    /// Thinks that began over 40 ms late, in percent.
    pub late_percent: f64,
    /// From one player's move to its arrival at another, in milliseconds, the median; `None` when
    /// none moved in sight of another.
    pub relay_p50_ms: Option<f64>,
    /// The same, in 99 of 100.
    pub relay_p99_ms: Option<f64>,
    /// Sent to the crowd, compressed, in kilobytes a second.
    pub sent_kb_s: f64,
    /// Map columns sent to the crowd a second.
    pub columns_s: f64,
    /// Moves and messages dropped, and connections lost.
    pub dropped: u64,
    /// trvd's resident memory, in megabytes.
    pub memory_mb: u64,
}

/// Result of the `bench` methods.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BenchStatus {
    /// The test's world; `None` when no test runs.
    pub world: Option<WorldId>,
    /// Its name.
    pub world_name: Option<String>,
    /// What the players do.
    pub activity: BenchActivity,
    /// Whether the real players do not see them.
    pub hidden: bool,
    /// The players of the test in the world now, or when it was stopped ...
    pub players: u32,
    /// ... and how many were asked for: 0 once it is stopped.
    pub wanted: u32,
    /// Seconds until it stops by itself.
    pub seconds_left: u64,
    /// Seconds until the players that came have settled and are measured; 0 once they are.
    #[serde(default)]
    pub settling: u64,
    /// Why it has fewer players than asked for, when it gave up on more.
    pub trouble: Option<String>,
    /// What it measured last; `None` until the players settled.
    pub window: Option<BenchWindow>,
}
