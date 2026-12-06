//! The hourly challenges, `prefabs/challenge/challenge.binfab` (FACT, 103-457; the exe loads
//! `prefabs/challenge/challenge`).
//!
//! The root holds `{0: the challenges, 1: the default daily claim, 2: a string map from a challenge
//! key to `{0: its own daily claim}`}`. A challenge is an element of three sections: the first
//! `{0: key, 1: a map from level (1 up) to `{0: name key, 1: description key, 2: goal, 3: claim}`,
//! 2: the goal}`, the second `{3: what the world shows}`, the third empty. The goal and the show
//! are polymorphic objects, `{0: kind, 1: {}}` and then the kind's own fields numbered from 0 again,
//! as a claim's are ([`super::Claims`]): a `quest` lists biome paths in its own field 0 (and an
//! empty list in field 1), a `kill` the NPC tags in field 2, a `minigame` maps each level to `{0:
//! score type, 1: threshold}`; a `rampage` show names its scenario service and its alert's title
//! and text, a `minigameportal` its portal placeable and POI map. Kinds this module does not know
//! are kept by name ([`ChallengeGoal::Other`], [`ChallengeShow::Other`]).

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{float, int, strings, text};
use crate::binfab::{self, Field, Object, Value};
use crate::{Error, Install};

/// Where the challenges live.
pub const CHALLENGE_PATH: &str = "prefabs/challenge/challenge.binfab";

/// One tier of a challenge.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ChallengeLevel {
    /// Field 0: the name key.
    pub name: String,
    /// Field 1: the description key.
    pub description: String,
    /// Field 2: the progress the tier takes (a `minigame`'s is 1; its threshold is in the goal).
    pub goal: i64,
    /// Field 3: the claim the tier pays.
    pub claim: String,
}

/// What a challenge asks for: the first section's field 2.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum ChallengeGoal {
    /// Clear dungeons in a zone of these biome paths (`biome/highlands01`, ...); none means any.
    Quest {
        /// The biome paths.
        biomes: Vec<String>,
    },
    /// Kill NPCs of these tags.
    Kill {
        /// The tags.
        tags: Vec<String>,
    },
    /// Score in a minigame map: by level, the score type (0 points, 1 time) and the threshold.
    Minigame {
        /// The score type and threshold by level.
        levels: BTreeMap<i64, (i64, f32)>,
    },
    /// A kind not read, by name.
    Other(String),
}

/// What the world shows while a challenge runs: the second section's field 3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ChallengeShow {
    /// Nothing (`none`).
    None,
    /// A Rampage: its scenario service and its alert's title and text keys.
    Rampage {
        /// The scenario service.
        service: String,
        /// The alert's title key, empty for none.
        title: String,
        /// The alert's text key, empty for none.
        text: String,
    },
    /// A portal (`minigameportal`): the placeable and the POI map it leads to.
    Portal {
        /// The portal placeable.
        placeable: String,
        /// The POI map, empty for none.
        map: String,
    },
    /// A kind not read, by name.
    Other(String),
}

/// One challenge.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Challenge {
    /// Its key (`highlands_quest`, ...).
    pub key: String,
    /// Its tiers, level 1 first.
    pub levels: Vec<ChallengeLevel>,
    /// What it asks for.
    pub goal: ChallengeGoal,
    /// What the world shows.
    pub show: ChallengeShow,
}

/// Every challenge of the install, with the daily claims.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Challenges {
    /// The challenges, in file order.
    pub list: Vec<Challenge>,
    /// Root field 1: the claim the first tier of a game day pays besides its own.
    pub daily: String,
    /// Root field 2: the challenges with a daily claim of their own.
    pub daily_for: BTreeMap<String, String>,
}

/// The object of a vector element or map value, of one section or the first of several.
fn object<'v, 'a>(value: &'v Value<'a>) -> Option<&'v Object<'a>> {
    value
        .as_object()
        .or_else(|| value.as_sections().and_then(<[_]>::first))
}

/// A polymorphic object's kind and its own fields, those after the base object of field 1.
fn polymorphic<'a>(poly: &Object<'a>) -> (String, Object<'a>) {
    let at = poly
        .fields
        .iter()
        .position(|field| field.number == 1 && field.value.as_object().is_some());
    let fields: Vec<Field<'a>> = at.map_or_else(Vec::new, |at| poly.fields[at + 1..].to_vec());
    (text(poly, 0), Object { fields })
}

/// The entries of an int-keyed map field, by key.
fn int_map<'v, 'a>(object: &'v Object<'a>, number: u64) -> Vec<(u64, &'v Value<'a>)> {
    let mut entries: Vec<_> = match object.get(number) {
        Some(Value::Map { entries, .. } | Value::IntMap { entries, .. }) => {
            entries.iter().map(|(key, value)| (*key, value)).collect()
        }
        _ => Vec::new(),
    };
    entries.sort_by_key(|(key, _)| *key);
    entries
}

fn goal(poly: Option<&Object<'_>>) -> ChallengeGoal {
    let Some(poly) = poly else {
        return ChallengeGoal::Other(String::new());
    };
    let (kind, own) = polymorphic(poly);
    match kind.as_str() {
        "quest" => ChallengeGoal::Quest {
            biomes: strings(&own, 0),
        },
        "kill" => ChallengeGoal::Kill {
            tags: strings(&own, 2),
        },
        "minigame" => ChallengeGoal::Minigame {
            levels: int_map(&own, 0)
                .into_iter()
                .filter_map(|(level, value)| {
                    let entry = object(value)?;
                    let level = i64::try_from(level).ok()?;
                    let score = (
                        int(entry, 0).unwrap_or_default(),
                        float(entry, 1).unwrap_or_default(),
                    );
                    Some((level, score))
                })
                .collect(),
        },
        _ => ChallengeGoal::Other(kind),
    }
}

fn show(poly: Option<&Object<'_>>) -> ChallengeShow {
    let Some(poly) = poly else {
        return ChallengeShow::None;
    };
    let (kind, own) = polymorphic(poly);
    match kind.as_str() {
        "none" => ChallengeShow::None,
        "rampage" => ChallengeShow::Rampage {
            service: text(&own, 0),
            title: text(&own, 1),
            text: text(&own, 2),
        },
        "minigameportal" => ChallengeShow::Portal {
            placeable: text(&own, 0),
            map: text(&own, 1),
        },
        _ => ChallengeShow::Other(kind),
    }
}

impl Challenge {
    /// The challenge of an element's sections; `None` without a key.
    fn read(sections: &[Object<'_>]) -> Option<Self> {
        let field = |number| {
            sections
                .iter()
                .find_map(|section| section.get(number))
                .and_then(Value::as_object)
        };
        let first = sections.first()?;
        let key = first.str(0).filter(|key| !key.is_empty())?.to_owned();
        let levels = int_map(first, 1)
            .into_iter()
            .filter_map(|(_, value)| object(value))
            .map(|level| ChallengeLevel {
                name: text(level, 0),
                description: text(level, 1),
                goal: int(level, 2).unwrap_or_default(),
                claim: text(level, 3),
            })
            .collect();
        Some(Self {
            key,
            levels,
            goal: goal(field(2)),
            show: show(field(3)),
        })
    }
}

impl Challenges {
    /// The challenges of a challenge file; none when it does not read.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let Some(root) = doc.root() else {
            return Self::default();
        };
        let list = root
            .items(0)
            .unwrap_or_default()
            .iter()
            .filter_map(|value| Challenge::read(value.as_sections()?))
            .collect();
        let daily_for = match root.get(2) {
            Some(Value::StringMap { entries, .. }) => entries
                .iter()
                .filter_map(|(key, value)| {
                    let key = std::str::from_utf8(key).ok()?.to_owned();
                    Some((key, text(object(value)?, 0)))
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            list,
            daily: text(root, 1),
            daily_for,
        }
    }

    /// Reads [`CHALLENGE_PATH`]; none when the install lacks it.
    ///
    /// # Errors
    ///
    /// [`Error`] when it cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        if install.entry(CHALLENGE_PATH).is_none() {
            return Ok(Self::default());
        }
        Ok(Self::parse(&install.read(CHALLENGE_PATH)?))
    }

    /// The challenge of `key`, ASCII case ignored (as the exe's lookup, `FUN_140637b70`).
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Challenge> {
        self.list
            .iter()
            .find(|challenge| challenge.key.eq_ignore_ascii_case(key))
    }

    /// The daily claim of `key`: its own (root field 2), else the default (root field 1).
    #[must_use]
    pub fn daily_claim(&self, key: &str) -> &str {
        self.daily_for
            .iter()
            .find(|(of, _)| of.eq_ignore_ascii_case(key))
            .map_or(self.daily.as_str(), |(_, claim)| claim.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binfab::testing::{field, int, list, obj, object, string};
    use crate::binfab::{Element, encode_sections};

    fn texts(items: &[&'static str]) -> Value<'static> {
        let items = items.iter().map(|item| Value::Bytes(item.as_bytes()));
        list(items.collect(), Element::Scalar(8))
    }

    /// A polymorphic object of `kind` and its own fields.
    fn poly(kind: &'static str, own: Vec<Field<'static>>) -> Value<'static> {
        let mut fields = vec![string(0, kind), field(1, obj(vec![]))];
        fields.extend(own);
        obj(fields)
    }

    fn element(
        key: &'static str,
        goals: &[(i64, &'static str)],
        goal: Value<'static>,
        show: Value<'static>,
    ) -> Value<'static> {
        let mut levels: Vec<_> = goals
            .iter()
            .zip(1u64..)
            .map(|((goal, claim), level)| {
                let tier = obj(vec![
                    string(0, "$Zq_name"),
                    string(1, "$Zq_description"),
                    int(2, *goal),
                    string(3, claim),
                ]);
                (level, tier)
            })
            .collect();
        // Out of order, as a map may be written: the reader sorts by level.
        levels.reverse();
        let levels = Value::Map {
            entries: levels,
            element: Element::Composite(2),
            header_extra: 0,
        };
        Value::Sections(vec![
            object(vec![string(0, key), field(1, levels), field(2, goal)]),
            object(vec![field(3, show)]),
            object(vec![]),
        ])
    }

    #[test]
    fn a_challenge_file_reads_its_kinds_tiers_and_claims() {
        let quest = element(
            "zq_quest",
            &[(5, "zq_level_1"), (40, "zq_level_2"), (99, "zq_level_3")],
            poly(
                "quest",
                vec![
                    field(0, texts(&["biome/zq01", "biome/zq02"])),
                    field(1, texts(&[])),
                ],
            ),
            poly("none", vec![]),
        );
        let kill = element(
            "zq_rampage",
            &[(1, "zq_rampage_1")],
            poly(
                "kill",
                vec![
                    field(0, texts(&[])),
                    field(1, texts(&[])),
                    field(2, texts(&["rampage"])),
                ],
            ),
            poly(
                "rampage",
                vec![
                    string(0, "server_data/scenario/services/zq"),
                    string(1, "$Zq_title"),
                    string(2, ""),
                ],
            ),
        );
        let odd = element(
            "zq_odd",
            &[],
            poly("zq_kind", vec![]),
            poly("zq_show", vec![]),
        );
        let daily_for = Value::StringMap {
            entries: vec![(b"zq_rampage", obj(vec![string(0, "zq_rampage_daily")]))],
            element: Element::Composite(2),
            header_extra: [0, 0],
        };
        let file = encode_sections(&[object(vec![
            field(0, list(vec![quest, kill, odd], Element::Composite(2))),
            string(1, "zq_daily"),
            field(2, daily_for),
        ])]);
        let table = Challenges::parse(&file);
        assert_eq!(table.list.len(), 3);
        let quest = table.get("ZQ_QUEST").expect("the quest");
        let goals: Vec<_> = quest
            .levels
            .iter()
            .map(|l| (l.goal, l.claim.as_str()))
            .collect();
        assert_eq!(
            goals,
            [(5, "zq_level_1"), (40, "zq_level_2"), (99, "zq_level_3")]
        );
        assert_eq!(quest.levels[0].name, "$Zq_name");
        assert_eq!(
            quest.goal,
            ChallengeGoal::Quest {
                biomes: vec!["biome/zq01".to_owned(), "biome/zq02".to_owned()]
            }
        );
        assert_eq!(quest.show, ChallengeShow::None);
        let kill = table.get("zq_rampage").expect("the kill");
        assert_eq!(
            kill.goal,
            ChallengeGoal::Kill {
                tags: vec!["rampage".to_owned()]
            }
        );
        assert_eq!(
            kill.show,
            ChallengeShow::Rampage {
                service: "server_data/scenario/services/zq".to_owned(),
                title: "$Zq_title".to_owned(),
                text: String::new(),
            }
        );
        let odd = table.get("zq_odd").expect("the unknown kinds");
        assert_eq!(odd.goal, ChallengeGoal::Other("zq_kind".to_owned()));
        assert_eq!(odd.show, ChallengeShow::Other("zq_show".to_owned()));
        assert_eq!(table.daily_claim("zq_quest"), "zq_daily");
        assert_eq!(table.daily_claim("zq_rampage"), "zq_rampage_daily");
        // A file that does not read is no table, and no panic.
        assert_eq!(Challenges::parse(b"\x01\x02"), Challenges::default());
    }

    #[test]
    fn the_installs_challenges_and_fridays_claim_factors() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let table = Challenges::load(&install).unwrap();
        // FACT, 103-457: 41 challenges, 10 quests, 3 kills, 28 minigames.
        let count =
            |kind: fn(&ChallengeGoal) -> bool| table.list.iter().filter(|c| kind(&c.goal)).count();
        assert_eq!(table.list.len(), 41);
        assert_eq!(
            count(|goal| matches!(goal, ChallengeGoal::Quest { .. })),
            10
        );
        assert_eq!(count(|goal| matches!(goal, ChallengeGoal::Kill { .. })), 3);
        assert_eq!(
            count(|goal| matches!(goal, ChallengeGoal::Minigame { .. })),
            28
        );
        for quest in table
            .list
            .iter()
            .filter(|c| matches!(c.goal, ChallengeGoal::Quest { .. }))
        {
            let tiers: Vec<_> = quest
                .levels
                .iter()
                .map(|l| (l.goal, l.claim.as_str()))
                .collect();
            assert_eq!(
                tiers,
                [
                    (5, "challenge_level_1"),
                    (40, "challenge_level_2"),
                    (99, "challenge_level_3")
                ],
                "{}",
                quest.key
            );
        }
        assert!(matches!(
            table.get("rampage_geode").map(|c| &c.show),
            Some(ChallengeShow::Rampage { .. })
        ));
        // Every minigame scores four levels behind a portal.
        for minigame in &table.list {
            if let ChallengeGoal::Minigame { levels } = &minigame.goal {
                assert_eq!(levels.len(), 4, "{}", minigame.key);
                assert!(matches!(minigame.show, ChallengeShow::Portal { .. }));
            }
        }
        assert_eq!(table.daily_claim("highlands_quest"), "challenge_daily");
        assert_eq!(
            table.daily_claim("rampage_luminopolis"),
            "challenge_rampage_daily"
        );
        // Friday (4) doubles the eight challenge claims; Monday has no factor.
        let bonuses = crate::tables::DailyBonuses::load(&install).unwrap();
        let mut friday: Vec<_> = bonuses.claims.get(&4).cloned().unwrap_or_default();
        friday.sort_by(|a, b| a.0.cmp(&b.0));
        let doubled: Vec<String> = (1..=3)
            .map(|n| format!("challenge_level_{n}"))
            .chain(std::iter::once("challenge_daily".to_owned()))
            .chain((1..=4).map(|n| format!("test_minigame_challenge_level_{n}")))
            .collect();
        let mut expected: Vec<(String, f32)> = doubled.into_iter().map(|key| (key, 2.0)).collect();
        expected.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(friday, expected);
        assert!((bonuses.claim_factor(4, "challenge_level_2") - 2.0).abs() < f32::EPSILON);
        assert!(!bonuses.claims.contains_key(&0));
        assert!((bonuses.claim_factor(0, "challenge_level_2") - 1.0).abs() < f32::EPSILON);
        // Each day names its global loot table; Wednesday its five world tables after it.
        assert_eq!(bonuses.tables_on(0), ["LootTable_Global_Mon"]);
        assert_eq!(bonuses.tables_on(6), ["LootTable_Global_Sunday"]);
        let wednesday = bonuses.tables_on(2);
        assert_eq!(wednesday.len(), 6, "{wednesday:?}");
        assert_eq!(wednesday[0], "LootTable_Global_Weds");
        assert!(
            wednesday
                .iter()
                .any(|table| table == "LootTable_World_Prime_Gems")
        );
        // The shop's Dragon Coin Boosts double the coins of their count.
        for coins in [50, 100, 250] {
            let path = format!("effects/effect_dragoncoin_double_{coins}");
            let data = install.read(&format!("prefabs/{path}.binfab")).unwrap();
            let prefab = crate::tables::Prefab::read(&path, &data).unwrap();
            let detail = prefab.effect.map(|effect| effect.detail);
            let modifier = crate::tables::ClaimModifier {
                items: vec![("item/crafting/dragoncoin".to_owned(), 2.0)],
                coins,
            };
            assert_eq!(
                detail,
                Some(crate::tables::EffectDetail::ClaimModifier(modifier))
            );
        }
    }
}
