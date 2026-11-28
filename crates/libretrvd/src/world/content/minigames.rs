//! data/minigames.yaml and the coin games trvd can play: the install's `minigame` challenges of
//! the collect prefix whose map the dungeon archive holds ([`Minigames::new`]), which join the
//! hourly rotation ([`super::Schedule::new`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use libretrv_content::tables::{ChallengeGoal, ChallengeShow, Challenges};
use libretrv_world::minigame::Reach;
use serde::Deserialize;
use tracing::{info, warn};

const MINIGAMES_YAML: &str = include_str!("../../../../../data/minigames.yaml");

/// The folder of a map path's archive file: the table's maps are `poi/...` and the archive root
/// trvd is given is its `poi` folder (`world.dungeon_archive`).
const MAP_FOLDER: &str = "poi/";

/// data/minigames.yaml (the file's comments say what each row does).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MinigamesData {
    /// The coin games' key prefix.
    pub collect_prefix: String,
    /// The live event of a key ending so, by ending.
    pub events: BTreeMap<String, String>,
    /// Keys taken out of the rotation.
    pub off: Vec<String>,
    /// How long the lobby takes players, from the first arrival.
    pub lobby_s: f64,
    /// How often the lobby tells its players its line.
    pub waiting_every_s: f64,
    /// Most players a game takes.
    pub capacity: usize,
    /// "GET READY" after the lobby's end.
    pub announce_s: f64,
    /// The spawn and the countdown's first number after the lobby's end.
    pub spawn_s: f64,
    /// The countdown's first number, a second each.
    pub countdown_s: u32,
    /// How long the game plays.
    pub play_s: f64,
    /// The warning before the game's end.
    pub warning_s: f64,
    /// After the end, when the players still in go back to the hub.
    pub exit_s: f64,
    /// How long an empty game's world stays.
    pub linger_s: u64,
    /// How often the timer is synced while the game plays.
    pub sync_every_s: f64,
    /// The points of a pickup, by value.
    pub points: BTreeMap<u32, i64>,
    /// How near a player's feet come to a coin to take it.
    pub reach: Reach,
    /// Where a map's own origin stands.
    pub offset: [i32; 3],
    /// The cell of the hub's portal.
    pub portal_at: [i32; 3],
}

impl MinigamesData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the tests read it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<MinigamesData> =
            LazyLock::new(|| MinigamesData::parse(MINIGAMES_YAML).expect("built-in minigame data"));
        &BUILTIN
    }

    /// The minigame data of `text`; a lobby, game or countdown of no time, a warning past the
    /// game's length, no capacity or a spawn after the countdown's first second refuses it.
    ///
    /// # Errors
    ///
    /// What is wrong, in words.
    pub fn parse(text: &str) -> Result<Self, String> {
        let data: Self = serde_norway::from_str(text).map_err(|error| error.to_string())?;
        let wrong = if data.lobby_s <= 0.0 || data.play_s <= 0.0 || data.countdown_s == 0 {
            Some("the lobby, the game and the countdown must last")
        } else if data.warning_s <= 0.0 || data.warning_s >= data.play_s {
            Some("the warning must come within the game")
        } else if data.capacity == 0 {
            Some("a game must take a player")
        } else if data.announce_s > data.spawn_s || data.waiting_every_s <= 0.0 {
            Some("the announcement must come before the spawn, the waiting line every so often")
        } else if data.sync_every_s <= 0.0 || data.collect_prefix.is_empty() {
            Some("the timer must sync every so often, and the coin games need a prefix")
        } else {
            None
        };
        wrong.map_or(Ok(data), |wrong| Err(wrong.to_owned()))
    }

    /// The points of a pickup of `value`, 0 for a value the data does not name.
    #[must_use]
    pub fn points_of(&self, value: u32) -> i64 {
        self.points.get(&value).copied().unwrap_or_default()
    }

    /// Seconds from a game's start, its lobby's end, to its play: the spawn and the countdown.
    #[must_use]
    pub fn begins_s(&self) -> f64 {
        self.spawn_s + f64::from(self.countdown_s)
    }
}

/// A coin game trvd can play.
#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    /// The challenge key.
    pub key: String,
    /// The hub portal's placeable (the challenge's show, FACT).
    pub portal: String,
    /// The map's path in the table (`poi/E_G_minigame_collect_...`), which the game world's
    /// `WORLD_DATA` f26 and the 0x286 f5 name.
    pub map: String,
    /// The map's archive file.
    pub file: PathBuf,
    /// Its levels' thresholds, level 1 first: points to reach each.
    pub thresholds: Vec<f32>,
}

/// The coin games trvd can play, by challenge key, and the data they run by.
#[derive(Debug, Clone)]
pub struct Minigames {
    /// The data they run by.
    pub data: MinigamesData,
    games: BTreeMap<String, Game>,
}

impl Minigames {
    /// The coin games of `challenges` that `data` names and the archive at `root` holds the map
    /// of, those of a live event only while `live` names it. Each game left out is logged once.
    #[must_use]
    pub fn new(
        data: &MinigamesData,
        root: &Path,
        challenges: &Challenges,
        live: &[String],
    ) -> Self {
        let mut games = BTreeMap::new();
        for challenge in &challenges.list {
            let key = &challenge.key;
            let (ChallengeGoal::Minigame { levels }, ChallengeShow::Portal { placeable, map }) =
                (&challenge.goal, &challenge.show)
            else {
                continue;
            };
            if !key.starts_with(&data.collect_prefix) {
                continue;
            }
            let event = (data.events.iter()).find(|(suffix, _)| key.ends_with(suffix.as_str()));
            if let Some((_, event)) = event
                && !live.iter().any(|on| on.eq_ignore_ascii_case(event))
            {
                info!(%key, %event, "a coin game of an event that is not live, left out");
                continue;
            }
            if data.off.iter().any(|off| off.eq_ignore_ascii_case(key)) {
                warn!(%key, "a coin game taken off by data/minigames.yaml, left out");
                continue;
            }
            let Some(file) = map_file(root, map) else {
                warn!(%key, %map, "a coin game whose map world.dungeon_archive lacks, left out");
                continue;
            };
            let thresholds = levels.values().map(|(_, threshold)| *threshold).collect();
            let game = Game {
                key: key.clone(),
                portal: placeable.clone(),
                map: map.clone(),
                file,
                thresholds,
            };
            games.insert(key.to_ascii_lowercase(), game);
        }
        info!(
            games = games.len(),
            "the coin games trvd plays, of world.dungeon_archive's maps"
        );
        Self {
            data: data.clone(),
            games,
        }
    }

    /// The game of the challenge `key`, in any case.
    #[must_use]
    pub fn game(&self, key: &str) -> Option<&Game> {
        self.games.get(&key.to_ascii_lowercase())
    }

    /// Whether trvd plays the challenge `key`.
    #[must_use]
    pub fn plays(&self, key: &str) -> bool {
        self.game(key).is_some()
    }

    /// Whether `path` is one of the games' hub portals.
    #[must_use]
    pub fn is_portal(&self, path: &str) -> bool {
        self.games
            .values()
            .any(|game| game.portal.eq_ignore_ascii_case(path))
    }
}

/// The archive file of the map path `map` under the archive's `poi` folder `root`, when it is
/// there: its name in lower case with `.blueprint` (the archive's names, OBSERVED).
fn map_file(root: &Path, map: &str) -> Option<PathBuf> {
    let name = map.strip_prefix(MAP_FOLDER).unwrap_or(map);
    if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
        return None;
    }
    let file = root.join(format!("{}.blueprint", name.to_ascii_lowercase()));
    file.is_file().then_some(file)
}

/// The number of levels a score of `score` reaches of `thresholds` (FACT: a minigame level's
/// threshold is the points to reach, type 0).
#[must_use]
pub fn levels_reached(thresholds: &[f32], score: i64) -> usize {
    thresholds
        .iter()
        .take_while(|&&threshold| score as f64 >= f64::from(threshold))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_data_reads_and_a_score_reaches_its_levels() {
        let data = MinigamesData::builtin();
        assert_eq!(data.points_of(2), 1);
        assert_eq!(data.points_of(3), 5);
        assert_eq!(data.points_of(9), 0);
        let thresholds = [30.0, 60.0, 85.0, 100.0];
        assert_eq!(levels_reached(&thresholds, 29), 0);
        assert_eq!(levels_reached(&thresholds, 85), 3);
        assert_eq!(levels_reached(&thresholds, 128), 4);
        assert!(
            MinigamesData::parse(&MINIGAMES_YAML.replace("warning_s: 30", "warning_s: 200"))
                .is_err()
        );
    }
}
