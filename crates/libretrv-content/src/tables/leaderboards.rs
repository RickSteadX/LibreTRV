//! The leaderboards, `prefabs/leaderboard/leaderboards.binfab`: every board with its source.
//!
//! FACT, the 103-457 file: field 2 the 183 boards `{0: id, 1: name key, 2: icon, 3: source}` (192
//! in 103-475: the Luxion Lands' nine, on an `ObjectiveDuration` source and on metrics 147 and
//! 148). A source names its class in field 0 and holds the tracker's base in field 1
//! (`LeaderboardStatus`, `FUN_14068f4c0`: 5 the `KLeaderboardResetType`, 6 contest only, 7 the
//! `KLeaderboardScoreTrackingType`), then its own fields from 0 again. Fields 0 and 1, the window's
//! defaults and categories, are the client's own and not read.

use std::collections::BTreeMap;

use serde::Serialize;

use super::catalog::{int, objects, text};
use crate::binfab::{self, Object, Value};
use crate::{Error, Install};

/// Where the leaderboards live.
pub const LEADERBOARDS_PATH: &str = "prefabs/leaderboard/leaderboards.binfab";

/// What a board scores (FACT, the sources' own fields); a class is 0 Knight to 17 Solarion.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum BoardSource {
    /// `PlayerMetric` or `playermetric`: one `KPlayerMetric`.
    PlayerMetric { metric: i64 },
    /// `classmetric`: a metric of one class.
    ClassMetric { metric: i64, class: i64 },
    /// `MetricCollection`: metrics gained as one class, each with its weight.
    MetricCollection {
        class: i64,
        weights: Vec<(i64, f64)>,
    },
    /// `PowerRankClass`: a class's power rank.
    PowerRankClass { class: i64 },
    /// `Composite`: other boards, combined by a `KLeaderboardCompositionType` (0 Sum).
    Composite { boards: Vec<i64>, how: i64 },
    /// `Tower`: the week's best clear of a Shadow Tower floor set (by the order of
    /// `tower/floor_sets`) at a difficulty (0 Normal, 1 Hard, 2 Ultra).
    Tower { set: i64, difficulty: i64 },
    /// `MetaExperience`: TRV mastery.
    MetaExperience,
    /// `GeodeMetaExperience`: Geode mastery.
    GeodeMetaExperience,
    /// `xpallclasses`: experience over every class.
    XpAllClasses,
    /// `ClubPowerRank`: clubs, by their members' power ranks (board 1100; WIKI the sum of the top
    /// 50 members').
    ClubPowerRank,
    /// `DelveDepth`: the week's best tier of a delve kind (0 public, 1 private, 2 challenge), its
    /// depth + 1 − √(seconds/10800) (OBSERVED, gap-2-2 §1.7).
    DelveDepth { kind: i64 },
    /// `DelveThreeTier`: the week's three tiers to a vault of a kind, the fastest (`deepest`
    /// false) or the deepest.
    DelveThreeTier { kind: i64, deepest: bool },
    /// `delveclassdepth`: a kind's depth by class and `KLeaderboardDelveClassRepresentation` (0
    /// the player is the class, 1 the class is present, 2 every player is the class).
    DelveClassDepth {
        kind: i64,
        class: i64,
        representation: i64,
    },
    /// Any other class.
    Other { class: String },
}

impl BoardSource {
    /// The source of a class and its own fields (module docs).
    fn read(class: &str, own: &Object<'_>) -> Self {
        let number = |field| int(own, field).unwrap_or_default();
        let weight = |row: &Object<'_>| {
            let weight = row.get(1).and_then(Value::as_f64);
            (int(row, 0).unwrap_or_default(), weight.unwrap_or_default())
        };
        match class.to_ascii_lowercase().as_str() {
            "playermetric" => Self::PlayerMetric { metric: number(0) },
            "classmetric" => Self::ClassMetric {
                metric: number(0),
                class: number(1),
            },
            "metriccollection" => Self::MetricCollection {
                class: number(0),
                weights: objects(own, 1).map(weight).collect(),
            },
            "powerrankclass" => Self::PowerRankClass { class: number(0) },
            "composite" => Self::Composite {
                boards: ids(own.items(1)),
                how: number(3),
            },
            "tower" => Self::Tower {
                set: number(1),
                difficulty: number(2),
            },
            "metaexperience" => Self::MetaExperience,
            "geodemetaexperience" => Self::GeodeMetaExperience,
            "xpallclasses" => Self::XpAllClasses,
            "clubpowerrank" => Self::ClubPowerRank,
            "delvedepth" => Self::DelveDepth { kind: number(0) },
            "delvethreetier" => Self::DelveThreeTier {
                kind: number(0),
                deepest: number(1) != 0,
            },
            "delveclassdepth" => Self::DelveClassDepth {
                kind: number(0),
                class: number(1),
                representation: number(2),
            },
            _ => Self::Other {
                class: class.to_owned(),
            },
        }
    }
}

/// One board (module docs).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Board {
    /// Its id; the Shadow Tower's are −1 to −18.
    pub id: i64,
    /// Its name key, `$Leaderboard_EnemiesKilled_Weekly`.
    pub name: String,
    /// When it starts again: 0 never, 1 daily, 2 weekly.
    pub reset: i64,
    /// Whether it is listed and tracked only while a contest names it (FACT `FUN_140348560`,
    /// `FUN_140689740`).
    pub contest_only: bool,
    /// What it scores: 0 AllTime, the source's value; 1 New, its gain since the period began.
    pub tracking: i64,
    /// Its source.
    pub source: BoardSource,
}

/// The leaderboards (module docs), by id.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LeaderboardTable {
    /// The boards, by id.
    pub boards: BTreeMap<i64, Board>,
}

impl LeaderboardTable {
    /// Reads [`LEADERBOARDS_PATH`]; none when the install lacks it.
    ///
    /// # Errors
    ///
    /// [`Error`] when it cannot be read.
    pub fn load(install: &Install) -> Result<Self, Error> {
        if install.entry(LEADERBOARDS_PATH).is_none() {
            return Ok(Self::default());
        }
        Ok(Self::parse(&install.read(LEADERBOARDS_PATH)?))
    }

    /// The table of a leaderboards file.
    #[must_use]
    pub fn parse(data: &[u8]) -> Self {
        let doc = binfab::parse_sections(data);
        let empty = Object::default();
        let boards = doc.root().into_iter().flat_map(|root| objects(root, 2));
        let boards = boards.map(|board| {
            let source = board.get(3).and_then(Value::as_object).unwrap_or(&empty);
            let base = source.get(1).and_then(Value::as_object).unwrap_or(&empty);
            let own = Object {
                fields: source.fields.get(2..).unwrap_or_default().to_vec(),
            };
            let id = int(board, 0).unwrap_or_default();
            let board = Board {
                id,
                name: text(board, 1),
                reset: int(base, 5).unwrap_or_default(),
                contest_only: int(base, 6).is_some_and(|only| only != 0),
                tracking: int(base, 7).unwrap_or_default(),
                source: BoardSource::read(source.str(0).unwrap_or_default(), &own),
            };
            (id, board)
        });
        Self {
            boards: boards.collect(),
        }
    }

    #[must_use]
    pub fn get(&self, id: i64) -> Option<&Board> {
        self.boards.get(&id)
    }
}

/// The board ids of a list, int64s or ints.
fn ids(list: Option<&[Value<'_>]>) -> Vec<i64> {
    let id = |value: &Value<'_>| match value {
        Value::Fixed64(id) => Some(i64::from_le_bytes(id.to_le_bytes())),
        _ => value.as_zigzag(),
    };
    list.unwrap_or_default().iter().filter_map(id).collect()
}
