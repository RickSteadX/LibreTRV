//! data/challenges.yaml and the hourly schedule it makes of the install's challenges.
//!
//! The rotation is every `quest` challenge of the table whose biome paths name a trvd biome
//! ([`Biome::of_official_path`]), and every coin game trvd plays (`super::Minigames`, only with
//! the dungeon archive, whose maps they are played on), in the table's order, less the file's
//! `off` keys: those trvd can score, a dungeon cleared in one of its biomes or a game's points. A run starts every `period_s`, `starts_s`
//! past the hour, and lasts `lasts_s`; each period's key is drawn from the keys that fit the
//! world's tier by the period's number alone, so every world and every restart agrees with no
//! shared state ([`Schedule::run_at`]).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_content::tables::{ChallengeGoal, Challenges, Claims};
use libretrv_world::dungeon_runs::ChestRole;
use libretrv_world::worlds::{Biome, ZoneLevel};
use serde::Deserialize;
use tracing::{info, warn};

const CHALLENGES_YAML: &str = include_str!("../../../../../data/challenges.yaml");

/// The zone levels the points table covers, 0 Novice to 15 Uber 12.
const LEVELS: usize = 16;

/// data/challenges.yaml (the file's comments say what each row does).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChallengesData {
    /// Seconds from one run's start to the next.
    pub period_s: u32,
    /// Seconds past the period's start a run starts.
    pub starts_s: u32,
    /// Seconds a run lasts.
    pub lasts_s: u32,
    /// The TRV mastery level a player takes part from.
    pub min_mastery: u32,
    /// What one dungeon cleared gives, by zone level.
    pub points: Vec<i64>,
    /// The chests that count as a dungeon cleared.
    pub roles: Vec<ChestRole>,
    /// By status level, the zone level a status of that level and up counts from.
    pub gates: BTreeMap<i64, u8>,
    /// The bonus classes each player draws a run.
    pub bonus_classes: usize,
    /// What a bonus class multiplies the points by.
    pub bonus_factor: i64,
    /// The keys taken out of the rotation.
    pub off: Vec<String>,
    /// The keys kept to worlds of these zone levels, from and to.
    pub tiers: BTreeMap<String, [u8; 2]>,
}

impl ChallengesData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the schedule's tests read it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<ChallengesData> = LazyLock::new(|| {
            ChallengesData::parse(CHALLENGES_YAML).expect("built-in challenges data")
        });
        &BUILTIN
    }

    /// The challenge data of `text`; a period of 0, a run longer than its period, a start past
    /// it, a points table not of 16 levels, a factor below 1 or a tier past Uber 12 refuses it.
    ///
    /// # Errors
    ///
    /// What is wrong, in words.
    pub fn parse(text: &str) -> Result<Self, String> {
        let data: Self = serde_norway::from_str(text).map_err(|error| error.to_string())?;
        let top = ZoneLevel::MAX.get();
        let wrong = if data.period_s == 0 || data.lasts_s == 0 || data.lasts_s > data.period_s {
            Some("a run must last from 1 s to its period".to_owned())
        } else if data.starts_s >= data.period_s {
            Some("a run must start within its period".to_owned())
        } else if data.points.len() != LEVELS {
            Some(format!(
                "points holds {} levels, not {LEVELS}",
                data.points.len()
            ))
        } else if data.bonus_factor < 1 {
            Some("the bonus factor is below 1".to_owned())
        } else if data.gates.values().any(|&level| level > top) {
            Some("a gate names a zone level past Uber 12".to_owned())
        } else {
            let bad = data
                .tiers
                .iter()
                .find(|(_, [from, to])| from > to || *to > top);
            bad.map(|(key, _)| format!("the tiers of {key} are not two zone levels in order"))
        };
        wrong.map_or(Ok(data), Err)
    }
}

/// One challenge of the rotation.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rotating {
    key: String,
    /// The biomes a dungeon cleared counts in; empty for any.
    biomes: Vec<Biome>,
    /// The zone levels of the worlds it runs in, from and to; `None` for every world.
    tiers: Option<[u8; 2]>,
    /// Whether it is a coin game, played in its own world through the hub's portal.
    minigame: bool,
}

impl Rotating {
    fn fits(&self, tier: Option<ZoneLevel>) -> bool {
        match (self.tiers, tier) {
            (None, _) => true,
            (Some([from, to]), Some(tier)) => (from..=to).contains(&tier.get()),
            (Some(_), None) => false,
        }
    }
}

/// A run of a challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// The challenge key.
    pub key: String,
    /// The start, Unix ms: the run id (0x250 f4, 0x24E f5).
    pub starts_ms: i64,
    /// The end, Unix ms.
    pub ends_ms: i64,
}

/// An admin's hold on the schedule, one cell shared by every host
/// so that every world, a world made later too, sees it at its next tick ([`Schedule::run_with`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Override {
    /// The schedule runs as it is.
    #[default]
    None,
    /// A run an admin started (`challenge.start`): on in every hub and adventure world until its
    /// own end, whatever the schedule says.
    Run(Run),
    /// The schedule stopped (`challenge.stop`) until `until_ms`, the end of the run it stopped.
    Stopped {
        /// Unix ms.
        until_ms: i64,
    },
}

/// The hourly schedule: the data's timing and scoring and the rotation built from the install's
/// table, once at startup.
#[derive(Debug, Clone)]
pub struct Schedule {
    data: ChallengesData,
    rotation: Vec<Rotating>,
}

/// SplitMix64's mix of `x` (Steele, Lea and Flood's constants): an even draw per period that
/// every world makes alike, and a player's bonus classes.
pub(crate) fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

impl Schedule {
    /// A schedule that runs nothing, a world host's until it is given trvd's.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            data: ChallengesData::builtin().clone(),
            rotation: Vec::new(),
        }
    }

    /// The schedule of `data` over the table `challenges`: every `quest` whose biome paths name a
    /// trvd biome and every `minigame` that `plays` takes (a coin game whose map trvd has), its
    /// levels' claims templates of `claims`, and not `off`, in the table's order. Each quest left
    /// out, and each `off` or `tiers` key the table lacks, is logged once.
    #[must_use]
    pub fn new(
        data: &ChallengesData,
        challenges: &Challenges,
        claims: &Claims,
        plays: &dyn Fn(&str) -> bool,
    ) -> Self {
        let off = |key: &str| data.off.iter().any(|off| off.eq_ignore_ascii_case(key));
        let tiers = |key: &str| {
            let row = data
                .tiers
                .iter()
                .find(|(of, _)| of.eq_ignore_ascii_case(key));
            row.map(|(_, tiers)| *tiers)
        };
        for key in data.off.iter().chain(data.tiers.keys()) {
            if challenges.get(key).is_none() {
                warn!(%key, "a challenge data key the install's table lacks, ignored");
            }
        }
        let mut rotation = Vec::new();
        let mut other_kinds = 0;
        let template = |claim: &str| claims.get(claim).is_some_and(|c| !c.object.is_empty());
        for challenge in &challenges.list {
            let key = challenge.key.as_str();
            let paid = !challenge.levels.is_empty()
                && challenge.levels.iter().all(|level| template(&level.claim));
            if matches!(challenge.goal, ChallengeGoal::Minigame { .. }) && plays(key) {
                if off(key) {
                    warn!(%key, "a challenge taken off by data/challenges.yaml, left out");
                } else if !paid {
                    warn!(%key, "a coin game whose tiers pay no template claim, left out");
                } else {
                    let tiers = tiers(key);
                    let key = key.to_owned();
                    let biomes = Vec::new();
                    let minigame = true;
                    rotation.push(Rotating {
                        key,
                        biomes,
                        tiers,
                        minigame,
                    });
                }
                continue;
            }
            let ChallengeGoal::Quest { biomes: paths } = &challenge.goal else {
                other_kinds += 1;
                continue;
            };
            let mut biomes: Vec<Biome> = paths
                .iter()
                .filter_map(|path| Biome::of_official_path(path))
                .collect();
            biomes.sort_unstable();
            biomes.dedup();
            if off(key) {
                warn!(%key, "a challenge taken off by data/challenges.yaml, left out");
            } else if biomes.is_empty() && !paths.is_empty() {
                warn!(%key, "a dungeon challenge of no trvd biome, left out");
            } else if !paid {
                warn!(%key, "a dungeon challenge whose tiers pay no template claim, left out");
            } else {
                let tiers = tiers(key);
                let key = key.to_owned();
                let minigame = false;
                rotation.push(Rotating {
                    key,
                    biomes,
                    tiers,
                    minigame,
                });
            }
        }
        info!(
            rotation = rotation.len(),
            games = rotation.iter().filter(|r| r.minigame).count(),
            other_kinds,
            "the hourly challenges trvd runs (kill challenges and the games trvd lacks not run)"
        );
        Self {
            data: data.clone(),
            rotation,
        }
    }

    /// The run on at `now_ms` in a world of zone level `tier`, `None` for the hub: the period's key
    /// among those that fit the tier (a key with a `tiers` row only in its tiers, never the hub),
    /// drawn by the period's number; `None` between runs and when no key fits.
    #[must_use]
    pub fn run_at(&self, now_ms: i64, tier: Option<ZoneLevel>) -> Option<Run> {
        let (number, starts_ms) = self.period_at(now_ms);
        if now_ms - starts_ms >= self.lasts_ms() {
            return None;
        }
        let fitting: Vec<&Rotating> = self.rotation.iter().filter(|r| r.fits(tier)).collect();
        let count = u64::try_from(fitting.len()).ok().filter(|&n| n > 0)?;
        let drawn = splitmix64(number.cast_unsigned()) % count;
        Some(Run {
            key: fitting[usize::try_from(drawn).ok()?].key.clone(),
            starts_ms,
            ends_ms: starts_ms + self.lasts_ms(),
        })
    }

    /// The run on at `now_ms` in a world of zone level `tier` under the admin's hold `held`: its
    /// run while that is on, nothing while the schedule is stopped, else [`Schedule::run_at`].
    #[must_use]
    pub fn run_with(&self, held: &Override, now_ms: i64, tier: Option<ZoneLevel>) -> Option<Run> {
        match held {
            Override::Run(run) if now_ms < run.ends_ms => Some(run.clone()),
            Override::Stopped { until_ms } if now_ms < *until_ms => None,
            _ => self.run_at(now_ms, tier),
        }
    }

    /// The number of the period `now_ms` is in, and when its run starts, Unix ms.
    fn period_at(&self, now_ms: i64) -> (i64, i64) {
        let period = i64::from(self.data.period_s) * 1000;
        let offset = i64::from(self.data.starts_s) * 1000;
        let number = (now_ms - offset).div_euclid(period);
        (number, number * period + offset)
    }

    /// How long a scheduled run lasts, ms.
    #[must_use]
    pub fn lasts_ms(&self) -> i64 {
        i64::from(self.data.lasts_s) * 1000
    }

    /// When the scheduled run on at `now_ms` ends, `None` between runs.
    #[must_use]
    pub fn window_ends(&self, now_ms: i64) -> Option<i64> {
        let ends = self.period_at(now_ms).1 + self.lasts_ms();
        (now_ms < ends).then_some(ends)
    }

    /// The next scheduled start after `now_ms`, Unix ms.
    #[must_use]
    pub fn next_start(&self, now_ms: i64) -> i64 {
        self.period_at(now_ms).1 + i64::from(self.data.period_s) * 1000
    }

    /// What one dungeon cleared gives in a world of zone level `tier`.
    #[must_use]
    pub fn points(&self, tier: ZoneLevel) -> i64 {
        self.data.points[usize::from(tier.get())]
    }

    /// Whether a chest of `role` counts as a dungeon cleared.
    #[must_use]
    pub fn counts(&self, role: ChestRole) -> bool {
        self.data.roles.contains(&role)
    }

    /// Whether a status at `level` counts in a world of zone level `tier` (FACT,
    /// `FUN_140635940`).
    #[must_use]
    pub fn gate_ok(&self, level: i64, tier: ZoneLevel) -> bool {
        (self.data.gates.iter())
            .filter(|&(&from, _)| level >= from)
            .all(|(_, &zone)| tier.get() >= zone)
    }

    /// The biomes a dungeon cleared counts in for the rotation's `key`, empty for any; `None`
    /// for a key not in the rotation, and for a coin game, where no dungeon counts.
    #[must_use]
    pub fn biomes(&self, key: &str) -> Option<&[Biome]> {
        let rotating = self
            .rotation
            .iter()
            .find(|r| r.key.eq_ignore_ascii_case(key) && !r.minigame)?;
        Some(&rotating.biomes)
    }

    /// The bonus classes each player draws a run of `key`: none for a coin game (OBSERVED: 0x250
    /// f1 empty at its start, where a dungeon run's holds 2).
    #[must_use]
    pub fn bonus_classes(&self, key: &str) -> usize {
        if self.is_minigame(key) {
            0
        } else {
            self.data.bonus_classes
        }
    }

    /// Whether the rotation's `key` is a coin game.
    #[must_use]
    pub fn is_minigame(&self, key: &str) -> bool {
        (self.rotation.iter()).any(|r| r.minigame && r.key.eq_ignore_ascii_case(key))
    }

    /// What a bonus class multiplies the points by.
    #[must_use]
    pub fn bonus_factor(&self) -> i64 {
        self.data.bonus_factor
    }

    /// The TRV mastery level a player takes part from.
    #[must_use]
    pub fn min_mastery(&self) -> u32 {
        self.data.min_mastery
    }

    /// The rotation's keys, in the table's order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.rotation.iter().map(|r| r.key.as_str())
    }

    /// The rotation's key `key` names, in any case; `None` for a key not in the rotation.
    #[must_use]
    pub fn key(&self, key: &str) -> Option<&str> {
        self.keys().find(|of| of.eq_ignore_ascii_case(key))
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::Install;
    use libretrv_content::tables::{Challenge, ChallengeLevel, ChallengeShow, Claim};

    use super::*;

    /// The install `TRV_INSTALL` names (a 103-457 one), if it is set and there.
    fn install() -> Option<Install> {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            eprintln!("TRV_INSTALL is not set: skipped");
            return None;
        };
        let root = std::path::PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return None;
        }
        Some(Install::open(root).expect("the install opens"))
    }

    fn quest(key: &str, paths: &[&str]) -> Challenge {
        let levels = (1..=3)
            .map(|level| ChallengeLevel {
                goal: [5, 40, 99][level - 1],
                claim: format!("challenge_level_{level}"),
                ..ChallengeLevel::default()
            })
            .collect();
        Challenge {
            key: key.to_owned(),
            levels,
            goal: ChallengeGoal::Quest {
                biomes: paths.iter().map(|path| (*path).to_owned()).collect(),
            },
            show: ChallengeShow::None,
        }
    }

    fn claims() -> Claims {
        Claims::from_claims((1..=3).map(|level| {
            let claim = Claim {
                object: vec![1],
                ..Claim::default()
            };
            (format!("challenge_level_{level}"), claim)
        }))
    }

    fn schedule(extra: &str, table: Vec<Challenge>) -> Schedule {
        let text = CHALLENGES_YAML.replace("off: []\ntiers: {}\n", extra);
        let data = ChallengesData::parse(&text).expect("the data reads");
        let challenges = Challenges {
            list: table,
            ..Challenges::default()
        };
        Schedule::new(&data, &challenges, &claims(), &|_| false)
    }

    /// 2025-11-24 (a Monday) at `hh:mm` UTC, Unix ms.
    fn at(hh: i64, mm: i64) -> i64 {
        1_763_942_400_000 + (hh * 60 + mm) * 60_000
    }

    #[test]
    fn a_run_starts_on_the_hour_and_lasts_twenty_minutes() {
        let tier = |level| ZoneLevel::new(level);
        let table = || {
            vec![
                quest(
                    "highlands_quest",
                    &["biome/highlands01", "biome/highlands_oxbow"],
                ),
                quest("tundra_quest", &["biome/tundra01"]),
                quest("lunar_quest", &["biome/lunar01"]),
                quest("dragon_quest", &["biome/dragon01"]),
            ]
        };
        let plain = schedule("off: []\ntiers: {}\n", table());
        let keys: Vec<_> = plain.keys().collect();
        assert_eq!(keys, ["highlands_quest", "tundra_quest", "dragon_quest"]);
        assert_eq!(
            plain.biomes("highlands_quest"),
            Some(&[Biome::Highlands][..])
        );

        let run = plain.run_at(at(14, 5), tier(3)).expect("a run at 14:05");
        assert_eq!((run.starts_ms, run.ends_ms), (at(14, 0), at(14, 20)));
        assert_eq!(plain.run_at(at(14, 5), tier(10)), Some(run.clone()));
        assert_eq!(plain.run_at(at(14, 5), None), Some(run));
        assert_eq!(plain.run_at(at(14, 25), tier(3)), None);

        // A key kept to Uber 5 and up is never drawn in a tier 3 world or the hub, and a key
        // taken off never at all.
        let kept = schedule(
            "off: [tundra_quest]\ntiers: {dragon_quest: [8, 15]}\n",
            table(),
        );
        for hour in 0..48 {
            let start = at(0, 0) + hour * 3_600_000;
            let low = kept.run_at(start, tier(3)).expect("a run on the hour");
            assert_eq!(low.key, "highlands_quest");
            let hub = kept.run_at(start, None).expect("a run in the hub");
            assert_eq!(hub.key, "highlands_quest");
            let high = kept.run_at(start, tier(12)).expect("a run in Uber 9");
            assert_ne!(high.key, "tundra_quest");
        }
    }

    #[test]
    fn the_installs_rotation_is_ten_dungeon_challenges() {
        let Some(install) = install() else { return };
        let challenges = Challenges::load(&install).expect("the table reads");
        let claims = Claims::load(&install).expect("the claims read");
        let built = Schedule::new(ChallengesData::builtin(), &challenges, &claims, &|_| false);
        let keys: Vec<_> = built.keys().collect();
        let want = [
            "highlands_quest",
            "cursed_vale_quest",
            "faewilds_quest",
            "frontier_quest",
            "tundra_quest",
            "candy_quest",
            "dragon_quest",
            "neon_quest",
            "dino_quest",
            "giantlands_quest",
        ];
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        let mut wanted = want.to_vec();
        wanted.sort_unstable();
        assert_eq!(
            sorted, wanted,
            "the rotation, in the table's order: {keys:?}"
        );
        for key in keys {
            let biomes = built.biomes(key).expect("in the rotation");
            let stands = ZoneLevel::all().any(|tier| {
                let recipe = libretrv_world::worlds::Recipe::newest(tier);
                biomes
                    .iter()
                    .any(|&biome| recipe.zones.iter().any(|zone| zone.biome == biome))
            });
            assert!(stands, "{key}'s biomes stand in no tier");
        }
    }
}
