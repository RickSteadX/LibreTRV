//! The badges, `prefabs/meta/badges.binfab`: each group's tiers, their goals and the rewards they
//! pay, with each tier's badge prefab.
//!
//! FACT, the 103-457 file: field 0 the rewards `{0: id, 1: name key, 2: claim key}`, field 1 the
//! groups `{0: id, 1: tiers}`. A tier is `{0: rank, 2: reward ids, 3: status}`, its rank a
//! `KBadgeRank` (0 Bronze to 6 Trovium) read from field 0, not from its place in the list
//! (`FUN_14060b690`). A status names its class in field 0 and holds an empty base in field 1, then
//! its own fields from 0 again. The client matches ids without regard to case (`_strnicmp`,
//! `FUN_140609570`; the file spells `SingleGemStat_badge`), and so do these lookups.
//!
//! A badge prefab's 0x256 names its group and rank ([`ItemDef::badge`]); the mastery it pays is
//! [`super::MasteryTable::for_collectable`]'s.

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{ItemCatalog, ItemDef, int, objects, text};
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// Where the badges live.
pub const BADGES_PATH: &str = "prefabs/meta/badges.binfab";

/// `KPlayerMetric` 47 and 48, which an `UpgradeGems` status reads ([`Goal::Metric`]).
const GEM_STATS_FULLY_UPGRADED: i64 = 47;
const GEMS_FULLY_UPGRADED: i64 = 48;

/// What a tier's status asks for (FACT, the status classes of the badges exe map section 2.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Goal {
    /// `metric`: a `KPlayerMetric` ([`super::PLAYER_METRICS`]) at `target` or above. `UpgradeGems`
    /// reads as one too: its f0 picks 48 `GemsFullyUpgraded` (all of a gem's stats) over 47
    /// `GemStatsFullyUpgraded`, its f1 the target (FACT `FUN_14060eba0`, `FUN_14060abd0`).
    Metric { metric: i64, target: i64 },
    /// `dragonsouls`: the souls consumed for a dragon, 3 to 10 (0x258).
    DragonSouls { dragon: i64, souls: i64 },
    /// `STBossKilled`: kills of a Shadow Tower boss, by its quest prefab, at a `KTowerDifficulty`
    /// (0 Normal, 1 Hard, 2 Ultra).
    BossKilled {
        boss: String,
        kills: i64,
        difficulty: i64,
    },
    /// `minprestigelevelsacrossclasses`: `classes` classes at a Paragon `level` or above.
    ParagonAcross { level: i64, classes: i64 },
    /// `SubClassEquipped`: classes at `level` and `power_rank` or above, as many as its text says
    /// ("Upgrade 15 classes to Level {0} + Power Rank {1}", FACT; the count INFERRED from it).
    SubclassEquipped { level: i64, power_rank: i64 },
    /// `entitlementUnlocked`: owning the entitlement `name`.
    Entitlement { name: String },
    /// `friends`: `count` friends or more (the Friends Added badge; FACT the client's own check,
    /// its FriendsList count at or above f0, `FUN_14060e390`).
    Friends { count: i64 },
    /// `referafriend`: `count` referrals or more (the Refer-A-Friend badge; FACT the client's own
    /// check, its 0xA6 f11 at or above f0, "{0}/{1} referrals", `FUN_14060e670`).
    Referrals { count: i64 },
    /// `none`: met by no counter.
    None,
    /// A status trvd does not serve ([`BadgeTier::class`] names it).
    NotServed,
}

impl Goal {
    /// The goal of a status (module docs).
    fn read(class: &str, own: &Object<'_>) -> Self {
        let number = |field| int(own, field).unwrap_or_default();
        match class.to_ascii_lowercase().as_str() {
            "metric" => Self::Metric {
                metric: number(0),
                target: number(1),
            },
            "upgradegems" => Self::Metric {
                metric: if number(0) == 0 {
                    GEM_STATS_FULLY_UPGRADED
                } else {
                    GEMS_FULLY_UPGRADED
                },
                target: number(1),
            },
            "dragonsouls" => Self::DragonSouls {
                dragon: number(0),
                souls: number(1),
            },
            "stbosskilled" => Self::BossKilled {
                boss: text(own, 0),
                kills: number(1),
                difficulty: number(2),
            },
            "minprestigelevelsacrossclasses" => Self::ParagonAcross {
                level: number(0),
                classes: number(1),
            },
            "subclassequipped" => Self::SubclassEquipped {
                level: number(0),
                power_rank: number(1),
            },
            "entitlementunlocked" => Self::Entitlement { name: text(own, 0) },
            "friends" => Self::Friends { count: number(0) },
            "referafriend" => Self::Referrals { count: number(0) },
            "none" => Self::None,
            _ => Self::NotServed,
        }
    }
}

/// One tier of a badge group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BadgeTier {
    /// Its `KBadgeRank`.
    pub rank: i64,
    /// Its reward ids, the badge's own first.
    pub rewards: Vec<String>,
    /// Its status class, as the file spells it.
    pub class: String,
    /// What it asks for.
    pub goal: Goal,
}

/// A badge group and its tiers, in file order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BadgeGroup {
    /// Its id, `blocks_badge`.
    pub id: String,
    /// Its tiers.
    pub tiers: Vec<BadgeTier>,
}

/// The badges (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct BadgeTable {
    /// The groups, in file order.
    pub groups: Vec<BadgeGroup>,
    /// Each reward's claim key, by lower-cased id.
    rewards: BTreeMap<String, String>,
    /// Each tier's badge prefab, by lower-cased group and rank.
    prefabs: BTreeMap<(String, i64), String>,
}

impl BadgeTable {
    /// Reads [`BADGES_PATH`] and the badge prefabs of `catalog`; none when the install lacks the
    /// badges.
    ///
    /// # Errors
    ///
    /// [`Error`] when a file cannot be read.
    pub fn load(install: &Install, catalog: &ItemCatalog) -> Result<Self, Error> {
        let badges = match install.entry(BADGES_PATH) {
            Some(_) => install.read(BADGES_PATH)?,
            None => bytes::Bytes::new(),
        };
        Ok(Self::parse(&badges, catalog.under("collections/badge/")))
    }

    /// The table of a badges file and the badge prefabs.
    #[must_use]
    pub fn parse<'a>(badges: &[u8], prefabs: impl IntoIterator<Item = &'a ItemDef>) -> Self {
        let doc = binfab::parse_sections(badges);
        let empty = Object::default();
        let root = doc.root().unwrap_or(&empty);
        let rewards =
            objects(root, 0).map(|reward| (text(reward, 0).to_ascii_lowercase(), text(reward, 2)));
        let groups = objects(root, 1).map(|group| BadgeGroup {
            id: text(group, 0),
            tiers: objects(group, 1).map(tier).collect(),
        });
        let prefabs = prefabs.into_iter().filter_map(|item| {
            let (group, rank) = item.badge.as_ref()?;
            Some(((group.to_ascii_lowercase(), *rank), item.path.clone()))
        });
        Self {
            groups: groups.collect(),
            rewards: rewards.collect(),
            prefabs: prefabs.collect(),
        }
    }

    /// A table of `groups`, each reward id's claim key and each tier's badge prefab by group and
    /// rank: made up, for tests.
    #[must_use]
    pub fn from_parts(
        groups: Vec<BadgeGroup>,
        rewards: impl IntoIterator<Item = (String, String)>,
        prefabs: impl IntoIterator<Item = ((String, i64), String)>,
    ) -> Self {
        let prefabs = prefabs.into_iter();
        Self {
            groups,
            rewards: (rewards.into_iter())
                .map(|(id, key)| (id.to_ascii_lowercase(), key))
                .collect(),
            prefabs: prefabs
                .map(|((g, r), p)| ((g.to_ascii_lowercase(), r), p))
                .collect(),
        }
    }

    /// The group `id`.
    #[must_use]
    pub fn group(&self, id: &str) -> Option<&BadgeGroup> {
        self.groups
            .iter()
            .find(|group| group.id.eq_ignore_ascii_case(id))
    }

    /// The claim key of reward `id`.
    #[must_use]
    pub fn claim_key(&self, id: &str) -> Option<&str> {
        self.rewards
            .get(&id.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// The reward ids tiers name that no reward defines, with their group and rank (FACT,
    /// 103-457: `rampage_badge` silver's `cubits_10`). They pay nothing.
    #[must_use]
    pub fn unknown_rewards(&self) -> Vec<(&str, i64, &str)> {
        let mut unknown = Vec::new();
        for group in &self.groups {
            for tier in &group.tiers {
                for id in &tier.rewards {
                    if self.claim_key(id).is_none() {
                        unknown.push((&group.id[..], tier.rank, &id[..]));
                    }
                }
            }
        }
        unknown
    }

    /// The badge prefab of `group`'s tier of `rank`, `collections/badge/days_silver`.
    #[must_use]
    pub fn prefab(&self, group: &str, rank: i64) -> Option<&str> {
        let prefab = self.prefabs.get(&(group.to_ascii_lowercase(), rank));
        prefab.map(String::as_str)
    }
}

/// A tier of a group's list (module docs); a `none` tier is one section, the others two.
fn tier(tier: &Object<'_>) -> BadgeTier {
    let empty = Object::default();
    let status = tier.get(3).and_then(Value::as_object).unwrap_or(&empty);
    let class = text(status, 0);
    let own = Object {
        fields: status.fields.get(2..).unwrap_or_default().to_vec(),
    };
    BadgeTier {
        rank: int(tier, 0).unwrap_or_default(),
        rewards: super::catalog::strings(tier, 2),
        goal: Goal::read(&class, &own),
        class,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::tables::{Board, BoardSource, Claims, LanguageTable, LeaderboardTable};
    use crate::tables::{PLAYER_METRICS, collection_groups};

    #[test]
    fn the_installs_badges_and_boards_when_one_is_named() {
        let Some(root) = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from) else {
            return;
        };
        let manifest = root.join("manifest.txt");
        let version = crate::fingerprint::read_manifest_version(&manifest).unwrap();
        let install = Install::open(root).unwrap();
        let catalog = ItemCatalog::load(&install).unwrap();
        let table = BadgeTable::load(&install, &catalog).unwrap();
        // FACT, 103-457: 42 groups, 214 tiers, 13 classes.
        let tiers: Vec<_> = table.groups.iter().flat_map(|g| &g.tiers).collect();
        let classes: BTreeSet<_> = tiers.iter().map(|t| t.class.to_lowercase()).collect();
        let counts = (table.groups.len(), tiers.len(), classes.len());
        assert_eq!(counts, (42, 214, 13));
        let silver = &table.group("DAYS_BADGE").unwrap().tiers[1];
        let goal = Goal::Metric {
            metric: 13,
            target: 30,
        };
        assert_eq!((silver.rank, &silver.goal), (1, &goal));
        let keys = silver.rewards.iter().flat_map(|id| table.claim_key(id));
        let keys: Vec<_> = keys.collect();
        assert_eq!(keys, ["badge_days_silver", "badge_cubits_100"]);
        // Gem Forger counts stats (47), Builder's Focus gems (48).
        let goals = |group: &str| -> Vec<Goal> {
            let tiers = table.group(group).unwrap().tiers.iter();
            tiers.map(|tier| tier.goal.clone()).collect()
        };
        let metric =
            |metric, targets: [i64; 6]| targets.map(|target| Goal::Metric { metric, target });
        assert_eq!(
            goals("singlegemstat_badge"),
            metric(47, [1, 3, 6, 9, 18, 27])
        );
        assert_eq!(goals("allgemstats_badge"), metric(48, [1, 2, 3, 5, 7, 9]));
        let referrals = [1, 3, 5, 10, 30].map(|count| Goal::Referrals { count });
        assert_eq!(goals("referral_badge"), referrals);
        assert_eq!(table.unknown_rewards(), [("rampage_badge", 1, "cubits_10")]);
        // 375 badge templates; of the claims the tiers name, one is in no file.
        let file = Claims::parse(&install.read("prefabs/claim/badge.binfab").unwrap());
        let claims = Claims::load(&install).unwrap();
        let tiers = table.groups.iter().flat_map(|g| &g.tiers);
        let keys: BTreeSet<_> = tiers
            .flat_map(|t| &t.rewards)
            .flat_map(|id| table.claim_key(id))
            .collect();
        let missing: Vec<_> = keys
            .into_iter()
            .filter(|k| claims.get(k).is_none())
            .collect();
        assert_eq!(file.len(), 375);
        assert_eq!(missing, ["badge_tinyquest_voucher_750"]);
        // The 37 badge prefabs without 0x256 are the tips.
        let bare: Vec<_> = catalog.under("collections/badge/tip_").collect();
        let unranked = catalog
            .under("collections/badge/")
            .filter(|i| i.badge.is_none());
        assert_eq!((bare.len(), unranked.count()), (37, 37));
        assert!(bare.iter().all(|item| item.badge.is_none()));
        let days = table.prefab("days_badge", 1);
        assert_eq!(days, Some("collections/badge/days_silver"));
        let soul = catalog.get("item/dragon/soul_neon").unwrap();
        assert_eq!(soul.dragon_soul, Some((4, 1)));
        // The eight Dragon Ascension tops grant stats and the `Dragon` power rank, no other badge.
        let tops = catalog
            .under("collections/badge/")
            .filter_map(|i| i.badge_bonus.as_ref());
        let keys: Vec<i64> = tops.map(|bonus| bonus.power_rank_key).collect();
        assert_eq!(keys, [crate::tables::power_rank_key::DRAGON; 8]);
        // 183 boards (1100, Club Power Rank, is of one section), 57 of one metric; 103-475 has
        // 192 and 65 (FACT). 10003 is Enemies Killed's weekly contest of the kills gained.
        let boards = LeaderboardTable::load(&install).unwrap().boards;
        let of_metric = |b: &&Board| matches!(b.source, BoardSource::PlayerMetric { .. });
        let metric_boards = boards.values().filter(of_metric).count();
        let counted = match version.split('-').nth(2) {
            Some("457") => Some((183, 57)),
            Some("475") => Some((192, 65)),
            _ => None,
        };
        if let Some(counted) = counted {
            assert_eq!((boards.len(), metric_boards), counted, "{version}");
        }
        // 1100 ranks clubs (FACT its class, `ClubPowerRank`).
        assert_eq!(boards[&1100].source, BoardSource::ClubPowerRank);
        let weekly = &boards[&10_003];
        let flags = (weekly.reset, weekly.contest_only, weekly.tracking);
        let kills = BoardSource::PlayerMetric { metric: 1 };
        assert_eq!((&weekly.source, flags), (&kills, (2, true, 1)));
        // Every metric has its `$Metrics_<name>` text but five: the exe's text of 131 is
        // `$Metrics_CommunityLuxionVote`, 138, 139 have none (FACT `FUN_1408136d0`), nor the
        // 475 exe's Luxion Lands' 147, 148.
        let english = LanguageTable::load(&install, "en").unwrap();
        let text = |name: &&&str| english.get(&format!("$Metrics_{name}")).is_some();
        let silent: Vec<_> = PLAYER_METRICS[1..].iter().filter(|n| !text(n)).collect();
        let wanted = [
            "CommunityLeaderboardVote",
            "PetBuffsActivated",
            "ConcurrentPetBuffs",
            "EventsLuxionLandsWeekly",
            "EventsLuxionLandsDaily",
        ];
        assert_eq!(silent, wanted.iter().collect::<Vec<_>>());
        // Metrics 5 and 7 are the goals of the Blocks Destroyed and Dungeon Objectives shelves.
        let shelves = install.read("prefabs/collections/collection_badge.binfab");
        let shelves = collection_groups(&shelves.unwrap());
        let shelf = |metric: i64| {
            let first = |g: &&BadgeGroup| match g.tiers[0].goal {
                Goal::Metric { metric: m, .. } => m == metric,
                _ => false,
            };
            let group = table.groups.iter().find(first)?;
            let prefab = table.prefab(&group.id, group.tiers[0].rank)?;
            let (name, _) = shelves
                .iter()
                .find(|(_, keys)| keys.iter().any(|k| k == prefab))?;
            Some(&name[..])
        };
        let names = [shelf(5), shelf(7)];
        assert_eq!(
            names,
            [Some("Blocks Destroyed"), Some("Dungeon Objectives")]
        );
    }
}
