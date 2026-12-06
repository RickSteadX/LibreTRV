//! The TRV mastery track, `prefabs/meta/meta.binfab`: the experience each mastery level takes,
//! its rewards, and the power rank they give.
//!
//! FACT, the client: the mastery component (0x1C4, index 0xE2; the geode track 0x360 has the same
//! layout over `geodemeta.binfab`) asks the track for the experience its level takes to the next,
//! the next level's entry (`FUN_1407fab50`), and for its highest level, the number of level
//! entries less one (`FUN_1407face0`). Each level's rewards are the rewards its entry names
//! (`FUN_1407fb070`) and the recurring rewards, those of the track's field 2 up to its cap
//! (field 5) and those of field 6 above it (`FUN_1407fae90`). A reward of kind 2 adds the power
//! rank of its key (`FUN_1406f6200`, `FUN_140814be0`) under the track's label, `metamods` for
//! TRV mastery; a kind 1 reward adds its stat records (`FUN_1406f68e0`). The power rank of a
//! mastery level is the sum over the levels 1 to it (`FUN_1406f63c0`).
//!
//! FACT, the 103-457 file: field 0 the experience each source grants (`{0: source, 1: points}`),
//! field 1 the levels 0 to 1,000 (`{0: the experience to reach it from the level below, 1: its
//! reward ids}`), field 2 the recurring rewards (`MetaLevel`'s power rank and three stat
//! records), field 3 the 219 rewards (`{0: id, 3: kind, 5: stat records, 6: power rank key}`),
//! field 4 display brackets, field 5 the cap, 500, field 6 the recurring rewards above it
//! (`MetaLevelAfterCap`'s power rank and a stat record). The stat records are `ModData`: to the
//! cap +0.6 % MaxHealth and +0.2 % PhysicalDamage and SpellDamage a level (MultiplySum), above it
//! +1 MagicFind (Add); 15 named levels from 8 to 99 add +1 MaxFlasks, +40 Mining or +20
//! CraftingSpeed ([`MasteryTable::stats`]).
//!
//! The Geode mastery track, `prefabs/meta/geodemeta.binfab`, reads the same (FACT, the 103-475
//! file): the levels 0 to 100, the cap 100, each level's recurring rewards power rank key 201
//! (`GeodeMetaLevel`) and +10 Light (stat 39, Add), 35 rewards of kind 0 (the
//! `geodemeta_rewardId_<id>` claims), and source points of its own. Its multipliers,
//! `geode_multipliers.binfab`, give a key in no group 0 (its root's field 1), so only the
//! collectables it lists pay Geode mastery: the companions at 1, 2 and 5 by rarity, which makes the
//! WIKI's 50, 100 and 250 a companion.
//!
//! The PvP track, Battle Level, `prefabs/meta/pvpmeta.binfab`, reads the same (FACT, the
//! 103-457 and 103-475 files): the levels 0 to 50 (700 from level 1 to 2, 27,000 from 49 to 50),
//! no cap and no recurring rewards, the sources 23 to 27 (`KMetaExperienceType` PVPWin 750,
//! PVPLoss 500, PVPAFK 250, PVPWinBase 600, PVPLossBase 500; INFERRED the numbers, as the five
//! names follow each other in the enum's strings), +2 BattleFactor (stat 23, Add) at levels 5, 10,
//! 15, 25, 35 and 45, and the claims its field 4 names at 20, 30, 40 and 50
//! (`pvpmeta_rewardId_<id>_revival`, [`MasteryReward::claim`]).
//!
//! OBSERVED, the five goldens (counts only): every own entity's `metamods` power rank
//! modifier equalled [`MasteryTable::power_rank`] at its 0x1C4 level (13 of 13 that held one), and
//! every other player's (244 of 244).
//!
//! What a grant pays: its source's points (field 0) times the collectable's multiplier
//! ([`Multipliers`]), divided by `mastery.slowdown` ([`MasteryTable::grant`], the one place points
//! are computed). A collectable pays under the source of its `KCollectionType`
//! ([`MasteryTable::for_collectable`]; the pairing INFERRED from the names), a style under
//! EquipmentAppearanceHelmet when it is a helmet (INFERRED). OBSERVED, 4 of 4 grants agree:
//! `pet/dragon_oldblue` 50, `badge/days_silver` 20, the dragon helm styles 10,
//! `badge/dragon_neon_bronze` none.

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{Modifier, int, objects, text};
use crate::binfab::{self, Object, Value};
use crate::tables::PowerRankTable;
use crate::{Error, Install};

/// Where the TRV mastery track lives.
pub const MASTERY_PATH: &str = "prefabs/meta/meta.binfab";

/// Where the collectables' mastery multipliers live.
pub const MULTIPLIERS_PATH: &str = "prefabs/meta/multipliers.binfab";

/// Where the Geode mastery track lives (module docs).
pub const GEODE_MASTERY_PATH: &str = "prefabs/meta/geodemeta.binfab";

/// Where the collectables' Geode mastery multipliers live (module docs).
pub const GEODE_MULTIPLIERS_PATH: &str = "prefabs/meta/geode_multipliers.binfab";

/// Where the PvP track, Battle Level, lives (module docs).
pub const PVP_MASTERY_PATH: &str = "prefabs/meta/pvpmeta.binfab";

/// The source (`KMetaExperienceType`) each `KCollectionType` pays under, by kind from 0, a style
/// that is no helmet's first (module docs).
const SOURCES: [i64; 19] = [
    0, 2, 3, 4, 5, 7, 12, 13, 14, 15, 16, 17, 18, 19, 20, 22, 29, 6, 21,
];

/// EquipmentAppearanceHelmet, a helmet style's source.
const HELMET_SOURCE: i64 = 1;

/// The collectables' mastery multipliers, [`MULTIPLIERS_PATH`] (FACT, the 103-457 file: field 0
/// the groups `{0: multiplier, 1: [{0: KCollectionType, 1: key}]}`, field 1 the multiplier of a
/// key in no group, 1). Keys are matched without regard to case.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Multipliers {
    /// Each listed key's multiplier, by kind and lower-cased key.
    rows: BTreeMap<(i64, String), f32>,
    /// A key in no group's.
    rest: f32,
}

impl Default for Multipliers {
    /// Every key at 1.
    fn default() -> Self {
        Self::from_rows([])
    }
}

impl Multipliers {
    /// The multipliers of a multipliers file (type docs).
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let Some(root) = doc.root() else {
            return Self::default();
        };
        let mut rows = BTreeMap::new();
        for group in objects(root, 0) {
            let multiplier = group.get(0).and_then(Value::as_f32).unwrap_or(1.0);
            for row in objects(group, 1) {
                let key = text(row, 1).to_ascii_lowercase();
                rows.insert((int(row, 0).unwrap_or(-1), key), multiplier);
            }
        }
        let rest = int(root, 1).map_or(1.0, |rest| rest as f32);
        Self { rows, rest }
    }

    /// Reads [`MULTIPLIERS_PATH`]; every key at 1 when the install lacks it.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Self::load_at(install, MULTIPLIERS_PATH)
    }

    /// Reads [`GEODE_MULTIPLIERS_PATH`]; every key at 1 when the install lacks it.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file cannot be read.
    pub fn load_geode(install: &Install) -> Result<Self, Error> {
        Self::load_at(install, GEODE_MULTIPLIERS_PATH)
    }

    fn load_at(install: &Install, path: &str) -> Result<Self, Error> {
        match install.entry(path) {
            Some(_) => Ok(Self::parse(&install.read(path)?)),
            None => Ok(Self::default()),
        }
    }

    /// The multipliers of `rows` (each kind, key and multiplier), every other key at 1: made up,
    /// for tests.
    #[must_use]
    pub fn from_rows<'a>(rows: impl IntoIterator<Item = (i64, &'a str, f32)>) -> Self {
        let rows = rows.into_iter();
        Self {
            rows: (rows.map(|(kind, key, by)| ((kind, key.to_ascii_lowercase()), by))).collect(),
            rest: 1.0,
        }
    }

    /// The multiplier of the collectable of `kind` keyed `key`.
    #[must_use]
    pub fn of(&self, kind: i64, key: &str) -> f32 {
        let found = self.rows.get(&(kind, key.to_ascii_lowercase()));
        found.copied().unwrap_or(self.rest)
    }
}

/// One grant of TRV mastery, as `GrantExperience (points, source, detail, name)` tells it on
/// 0x1C4: a collectable's detail is its `KCollectionType` and its name its key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MasteryGrant {
    /// The points.
    pub points: u32,
    /// Its `KMetaExperienceType`.
    pub source: i64,
    /// What of the source.
    pub detail: i64,
    /// Which.
    pub name: String,
}

/// A reward's kind, field 3 (FACT, `FUN_1406f68e0`). Kind 0 is an unlock (an item, a title, a
/// slot), which trvd grants none of.
pub mod reward_kind {
    /// Stat records.
    pub const STATS: i64 = 1;
    /// A power rank, by key.
    pub const POWER_RANK: i64 = 2;
}

/// One reward: its kind and, for a power rank, its key ([`crate::tables::power_rank_key`]), for
/// stats, its records.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MasteryReward {
    /// [`reward_kind`].
    pub kind: i64,
    /// Field 4, the key of the claim that pays it, empty for none: the track's prefix and the
    /// reward's id in the TRV and Geode files (FACT), a key of its own in the PvP one's.
    pub claim: String,
    /// Field 6, the power rank key of a [`reward_kind::POWER_RANK`] reward.
    pub power_rank_key: i64,
    /// Field 5, the stat records of a [`reward_kind::STATS`] reward.
    pub stats: Vec<Modifier>,
}

/// A mastery track (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MasteryTable {
    /// The experience each level takes from the level below, by level from 0.
    pub deltas: Vec<u32>,
    /// The reward ids of each level, by level from 0.
    pub level_rewards: Vec<Vec<u64>>,
    /// Every reward, by id; an id listed twice keeps its last entry (the 103-457 file lists 219
    /// under 210 ids; the goldens' power rank agrees with this reading, OBSERVED).
    pub rewards: BTreeMap<u64, MasteryReward>,
    /// The rewards of every level up to [`MasteryTable::cap`].
    pub recurring: Vec<MasteryReward>,
    /// The rewards of every level above it.
    pub after_cap: Vec<MasteryReward>,
    /// The last level of [`MasteryTable::recurring`].
    pub cap: u32,
    /// The experience each source grants, by source (field 0).
    pub points: BTreeMap<i64, u32>,
}

/// The object of a vector element or map value, of one section or the first of several.
fn object<'a, 'b>(value: &'b Value<'a>) -> Option<&'b Object<'a>> {
    value
        .as_object()
        .or_else(|| value.as_sections().and_then(<[_]>::first))
}

fn reward_list(list: Option<&[Value<'_>]>) -> Vec<MasteryReward> {
    list.unwrap_or_default()
        .iter()
        .filter_map(object)
        .map(reward)
        .collect()
}

fn reward(object: &Object<'_>) -> MasteryReward {
    MasteryReward {
        kind: object.get(3).and_then(Value::as_zigzag).unwrap_or_default(),
        claim: text(object, 4),
        power_rank_key: object.get(6).and_then(Value::as_zigzag).unwrap_or_default(),
        stats: Modifier::read_list(object, 5),
    }
}

impl MasteryTable {
    /// Parses a track file; `None` when its root has no level map in field 1.
    #[must_use]
    pub fn parse(data: &[u8]) -> Option<Self> {
        let doc = binfab::parse_sections(data);
        let root = doc.root()?;
        let Some(Value::Map { entries, .. }) = root.get(1) else {
            return None;
        };
        let count = entries
            .iter()
            .map(|(level, _)| usize::try_from(*level).unwrap_or(usize::MAX))
            .max()
            .map_or(0, |top| top.saturating_add(1))
            .min(1 << 16);
        let mut deltas = vec![0; count];
        let mut level_rewards = vec![Vec::new(); count];
        for (level, value) in entries {
            let (Ok(at), Some(entry)) = (usize::try_from(*level), object(value)) else {
                continue;
            };
            if at >= count {
                continue;
            }
            deltas[at] = entry
                .get(0)
                .and_then(Value::as_zigzag)
                .and_then(|delta| u32::try_from(delta).ok())
                .unwrap_or_default();
            level_rewards[at] = entry
                .items(1)
                .unwrap_or_default()
                .iter()
                .filter_map(|id| match id {
                    Value::Fixed64(id) => Some(*id),
                    _ => None,
                })
                .collect();
        }
        let rewards = root
            .items(3)
            .unwrap_or_default()
            .iter()
            .filter_map(object)
            .filter_map(|entry| match entry.get(0) {
                Some(Value::Fixed64(id)) => Some((*id, reward(entry))),
                _ => None,
            })
            .collect();
        let points = root
            .items(0)
            .unwrap_or_default()
            .iter()
            .filter_map(object)
            .filter_map(|entry| {
                let points = entry.get(1).and_then(Value::as_zigzag)?;
                Some((entry.get(0)?.as_zigzag()?, u32::try_from(points).ok()?))
            })
            .collect();
        Some(Self {
            deltas,
            level_rewards,
            rewards,
            points,
            recurring: reward_list(root.items(2)),
            after_cap: reward_list(root.items(6)),
            cap: root
                .get(5)
                .and_then(Value::as_zigzag)
                .and_then(|cap| u32::try_from(cap).ok())
                .unwrap_or_default(),
        })
    }

    /// Reads [`MASTERY_PATH`]; an empty table when the file does not parse.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file is missing or cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        Ok(Self::parse(&install.read(MASTERY_PATH)?).unwrap_or_default())
    }

    /// Reads [`GEODE_MASTERY_PATH`]; an empty table when the install lacks the file or it does
    /// not parse.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file cannot be read.
    pub fn load_geode(install: &Install) -> Result<Self, Error> {
        if install.entry(GEODE_MASTERY_PATH).is_none() {
            return Ok(Self::default());
        }
        Ok(Self::parse(&install.read(GEODE_MASTERY_PATH)?).unwrap_or_default())
    }

    /// Reads [`PVP_MASTERY_PATH`]; an empty table when the install lacks the file or it does not
    /// parse.
    ///
    /// # Errors
    ///
    /// [`Error`] when the file cannot be read.
    pub fn load_pvp(install: &Install) -> Result<Self, Error> {
        if install.entry(PVP_MASTERY_PATH).is_none() {
            return Ok(Self::default());
        }
        Ok(Self::parse(&install.read(PVP_MASTERY_PATH)?).unwrap_or_default())
    }

    /// The highest level: the number of level entries less one, 0 for an empty table.
    #[must_use]
    pub fn max_level(&self) -> u32 {
        u32::try_from(self.deltas.len().saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// The experience `level` takes to the next; `None` at [`MasteryTable::max_level`] and past it.
    #[must_use]
    pub fn needed(&self, level: u32) -> Option<u32> {
        let next = usize::try_from(level).ok()?.checked_add(1)?;
        self.deltas.get(next).copied()
    }

    /// The experience gathered in all to reach `level`.
    #[must_use]
    pub fn total_to(&self, level: u32) -> u64 {
        self.deltas
            .iter()
            .take(
                usize::try_from(level)
                    .unwrap_or(usize::MAX)
                    .saturating_add(1),
            )
            .map(|delta| u64::from(*delta))
            .sum()
    }

    /// The reward ids of every level from 1 to `level`, in order (0x1C4 field 0, OBSERVED).
    #[must_use]
    pub fn rewards_to(&self, level: u32) -> Vec<u64> {
        self.rewards_above(0, level)
    }

    /// The reward ids of the levels above `from` up to `level`, level by level.
    #[must_use]
    pub fn rewards_above(&self, from: u32, level: u32) -> Vec<u64> {
        let at = |level: u32| {
            usize::try_from(level)
                .unwrap_or(usize::MAX)
                .saturating_add(1)
        };
        let levels = self.level_rewards.iter().take(at(level)).skip(at(from));
        levels.flatten().copied().collect()
    }

    /// The claim keys ([`MasteryReward::claim`]) of the rewards the levels above `from` up to
    /// `level` name, level by level; a reward that names none is left out.
    #[must_use]
    pub fn claims_above(&self, from: u32, level: u32) -> Vec<String> {
        let ids = self.rewards_above(from, level);
        let rewards = ids.iter().filter_map(|id| self.rewards.get(id));
        let claims = rewards.filter(|reward| !reward.claim.is_empty());
        claims.map(|reward| reward.claim.clone()).collect()
    }

    /// The rewards of the levels 1 to `level` (module docs), level by level: its named ones, then
    /// the recurring ones of its side of the cap.
    fn rewards_through(&self, level: u32) -> impl Iterator<Item = &MasteryReward> {
        (1..=level.min(self.max_level())).flat_map(move |at| {
            let named = self.level_rewards[at as usize].iter();
            let recurring = if at > self.cap {
                &self.after_cap
            } else {
                &self.recurring
            };
            named.filter_map(|id| self.rewards.get(id)).chain(recurring)
        })
    }

    /// The power rank mastery `level` gives (module docs): every power rank reward of the levels
    /// 1 to it, each the power rank of its key in `ranks`.
    #[must_use]
    pub fn power_rank(&self, level: u32, ranks: &PowerRankTable) -> i64 {
        let ranked = self.rewards_through(level);
        let ranked = ranked.filter(|reward| reward.kind == reward_kind::POWER_RANK);
        ranked.map(|reward| ranks.get(reward.power_rank_key)).sum()
    }

    /// The stat records mastery `level` gives (module docs), unlabelled as the file has them:
    /// every stat reward's of the levels 1 to it, level by level.
    pub fn stats(&self, level: u32) -> impl Iterator<Item = &Modifier> {
        let stats = self.rewards_through(level);
        let stats = stats.filter(|reward| reward.kind == reward_kind::STATS);
        stats.flat_map(|reward| &reward.stats)
    }

    /// A grant of `source` (module docs): its points in the track times `multiplier`, divided by
    /// `slowdown` and rounded, at least 1 when the points times `multiplier` are above 0; `None`
    /// when they are not.
    #[must_use]
    pub fn grant(
        &self,
        source: i64,
        detail: i64,
        name: &str,
        multiplier: f32,
        slowdown: f64,
    ) -> Option<MasteryGrant> {
        let official = f64::from(*self.points.get(&source)?) * f64::from(multiplier);
        if official <= 0.0 {
            return None;
        }
        let points = (official / slowdown)
            .round()
            .clamp(1.0, f64::from(u32::MAX)) as u32;
        Some(MasteryGrant {
            points,
            source,
            detail,
            name: name.to_owned(),
        })
    }

    /// The grant a player earns with the collectable of `kind` keyed `key` (module docs), a style
    /// under the helmet's source when `helmet`; `None` for a kind no source pays and for a key of
    /// multiplier 0.
    #[must_use]
    pub fn for_collectable(
        &self,
        kind: i64,
        key: &str,
        helmet: bool,
        multipliers: &Multipliers,
        slowdown: f64,
    ) -> Option<MasteryGrant> {
        let source = match kind {
            0 if helmet => HELMET_SOURCE,
            _ => *SOURCES.get(usize::try_from(kind).ok()?)?,
        };
        self.grant(source, kind, key, multipliers.of(kind, key), slowdown)
    }

    /// Number of levels, 0 included.
    #[must_use]
    pub fn len(&self) -> usize {
        self.deltas.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.deltas.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::{int, list, obj};
    use crate::binfab::{Element, Field, encode_sections};

    fn reward_value(id: u64, kind: i64, key: i64) -> Value<'static> {
        obj(vec![
            Field {
                number: 0,
                value: Value::Fixed64(id),
            },
            int(3, kind),
            int(6, key),
        ])
    }

    /// Levels 0 to 4 taking 0, 0, 25, 25 and 50, level 3 naming rewards 7 (200's power rank) and
    /// 8 (an unlock), the cap at 2: 200's power rank to it, 202's above.
    fn track() -> Vec<u8> {
        let level = |delta: i64, ids: &[u64]| {
            obj(vec![
                int(0, delta),
                Field {
                    number: 1,
                    value: list(
                        ids.iter().map(|id| Value::Fixed64(*id)).collect(),
                        Element::Scalar(6),
                    ),
                },
            ])
        };
        let levels = [(0, &[][..]), (0, &[]), (25, &[]), (25, &[7, 8]), (50, &[])];
        encode_sections(&[Object {
            fields: vec![
                Field {
                    number: 1,
                    value: Value::Map {
                        entries: levels
                            .iter()
                            .enumerate()
                            .map(|(at, (delta, ids))| (at as u64, level(*delta, ids)))
                            .collect(),
                        element: Element::Composite(2),
                        header_extra: 0,
                    },
                },
                Field {
                    number: 2,
                    value: list(vec![reward_value(0, 2, 200)], Element::Composite(2)),
                },
                Field {
                    number: 3,
                    value: list(
                        vec![reward_value(7, 2, 200), reward_value(8, 0, 0)],
                        Element::Composite(2),
                    ),
                },
                int(5, 2),
                Field {
                    number: 6,
                    value: list(vec![reward_value(0, 2, 202)], Element::Composite(2)),
                },
            ],
        }])
    }

    #[test]
    fn a_track_gives_its_levels_rewards_and_power_rank() {
        let table = MasteryTable::parse(&track()).unwrap();
        assert_eq!(table.deltas, [0, 0, 25, 25, 50]);
        assert_eq!(table.max_level(), 4);
        assert_eq!(
            (table.needed(1), table.needed(3), table.needed(4)),
            (Some(25), Some(50), None)
        );
        assert_eq!((table.total_to(1), table.total_to(4)), (0, 100));
        assert_eq!(table.rewards_to(2), Vec::<u64>::new());
        assert_eq!(table.rewards_to(4), [7, 8]);
        let ranks = PowerRankTable {
            rows: [(200, 4), (202, 1)].into_iter().collect(),
        };
        // Levels 1 and 2: 4 each; 3: 1 above the cap and 4 for reward 7; 4: 1.
        let ranks_at: Vec<i64> = (0..=5).map(|at| table.power_rank(at, &ranks)).collect();
        assert_eq!(ranks_at, [0, 4, 8, 13, 14, 14]);
    }

    #[test]
    fn the_installs_track_when_one_is_named() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let table = MasteryTable::load(&install).unwrap();
        let ranks = PowerRankTable::load(&install).unwrap();
        // FACT, 103-457: levels 0 to 1,000, the cap at 500, 219 rewards under 210 ids.
        assert_eq!((table.max_level(), table.cap), (1_000, 500));
        assert_eq!(table.rewards.len(), 210);
        assert_eq!(table.needed(0), Some(0));
        assert!(table.needed(1).is_some_and(|need| need > 0));
        assert!(table.power_rank(1, &ranks) > 0);
        assert!(table.power_rank(1_000, &ranks) > table.power_rank(500, &ranks));
        // FACT, 103-457: each level to the cap +0.6 % MaxHealth and +0.2 % PhysicalDamage and
        // SpellDamage, each above it +1 MagicFind, and 15 named stat levels from 8 to 99.
        let record = |m: &Modifier| (m.stat, m.op, m.amount);
        let first: Vec<_> = table.stats(1).map(record).collect();
        assert_eq!(first, [(2, 0, 0.006), (0, 0, 0.002), (1, 0, 0.002)]);
        assert_eq!(table.stats(99).count(), 99 * 3 + 15);
        assert_eq!(table.stats(501).last().map(record), Some((13, 1, 1.0)));
    }

    /// The Geode track and its multipliers (module docs): +5 power rank and +10 Light a level,
    /// a companion 50, 100 or 250 by rarity, an unlisted collectable nothing.
    #[test]
    fn the_installs_geode_track_when_one_is_named() {
        use crate::tables::{collection_type as kind, power_rank_key};

        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let table = MasteryTable::load_geode(&install).unwrap();
        let by = Multipliers::load_geode(&install).unwrap();
        let ranks = PowerRankTable::load(&install).unwrap();
        assert_eq!(
            (table.max_level(), table.cap, table.rewards.len()),
            (100, 100, 35)
        );
        let rank = ranks.get(power_rank_key::GEODE_META_LEVEL);
        assert_eq!((rank, table.power_rank(100, &ranks)), (5, 500));
        let light: f32 = table.stats(100).map(|m| m.amount).sum();
        assert_eq!(table.stats(1).map(|m| (m.stat, m.op)).next(), Some((39, 1)));
        assert!((light - 1_000.0).abs() < f32::EPSILON);
        let paid = |key: &str| {
            let grant = table.for_collectable(kind::GEODE_COMPANION, key, false, &by, 1.0);
            grant.map(|grant| grant.points)
        };
        let companions =
            ["common", "uncommon", "rare"].map(|r| paid(&format!("item/companion/froleek_{r}")));
        assert_eq!(companions, [Some(50), Some(100), Some(250)]);
        assert_eq!(paid("item/companion/no_such_companion"), None);
    }

    /// Battle Level (module docs): 50 levels, 700 to level 2, the win and loss points, +2
    /// BattleFactor at six levels, and the claims of 20, 30, 40 and 50.
    #[test]
    fn the_installs_battle_track_when_one_is_named() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let table = MasteryTable::load_pvp(&install).unwrap();
        assert_eq!((table.max_level(), table.needed(1)), (50, Some(700)));
        assert_eq!(
            (table.points.get(&23), table.points.get(&24)),
            (Some(&750), Some(&500))
        );
        let factor: f32 = table.stats(50).map(|m| m.amount).sum();
        assert_eq!(table.stats(50).map(|m| m.stat).max(), Some(23));
        assert!((factor - 12.0).abs() < f32::EPSILON);
        let claims = table.claims_above(0, 50);
        let at = [20, 30, 40, 50].map(|level| format!("pvpmeta_rewardId_{level}_revival"));
        assert_eq!(claims, at);
        assert_eq!(table.claims_above(20, 39), at[1..2]);
    }

    /// The grants of every OBSERVED kind (module docs) and of a hat style and a ×0 wings, each
    /// style's source by its appearance type in the loot pools.
    #[test]
    fn the_installs_collectables_pay_as_the_official_grants_when_one_is_named() {
        use crate::tables::{AppearancePools, appearance_type, collection_type as kind};

        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let (table, by) = (
            MasteryTable::load(&install).unwrap(),
            Multipliers::load(&install),
        );
        let by = by.unwrap();
        let paid = |kind, key: &str, helmet| {
            let grant = table.for_collectable(kind, key, helmet, &by, 1.0)?;
            assert_eq!((grant.detail, &grant.name[..]), (kind, key));
            Some((grant.source, grant.points))
        };
        assert_eq!(
            paid(kind::PET, "collections/pet/dragon_oldblue", false),
            Some((4, 50))
        );
        assert_eq!(
            paid(kind::BADGE, "collections/badge/days_silver", false),
            Some((20, 20))
        );
        assert_eq!(
            paid(kind::BADGE, "collections/badge/dragon_neon_bronze", false),
            None
        );
        assert_eq!(
            paid(kind::WINGS, "collections/wings/masterynewbie", false),
            None
        );
        let hats = AppearancePools::load(&install).unwrap();
        let hats = hats.get("hat").unwrap();
        let style = |group: Option<&str>, prefix: &str| {
            let groups = hats.groups.iter();
            let groups = groups.filter(|g| group.is_none_or(|name| g.name == name));
            let mut all = groups.flat_map(|g| &g.appearances);
            let found = all.find(|a| a.blueprint.starts_with(prefix)).unwrap();
            let helmet = found.appearance_type == appearance_type::HELMET;
            (
                found.appearance_type,
                paid(kind::EQUIPMENT_APPEARANCE, &found.blueprint, helmet),
            )
        };
        assert_eq!(style(None, "equipment_helm_dragon_"), (2, Some((1, 10))));
        assert_eq!(style(Some("Uncommon"), ""), (1, Some((0, 1))));
        // A style and a recipe that their ×0 rows name pay nothing.
        let helm = "equipment_helm_mastery_dragon.blueprint";
        assert_eq!(paid(kind::EQUIPMENT_APPEARANCE, helm, true), None);
        assert_eq!(
            paid(kind::RECIPE, "recipe_fw_mastery_castlewall", false),
            None
        );
    }
}
