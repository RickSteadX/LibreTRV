//! data/minigames.yaml and the coin games trvd can play: the install's `minigame` challenges of
//! the collect prefix whose map the dungeon archive holds ([`Minigames::new`]), which join the
//! hourly rotation ([`super::Schedule::new`]); and the PvP matches an admin opens on the
//! archive's PvP maps ([`PvpData`], [`Minigames::pvp_map`]).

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
    /// The respawn rule's wait: a dead player comes back this long after its death.
    pub respawn_s: f64,
    /// The points of a pickup, by value.
    pub points: BTreeMap<u32, i64>,
    /// How near a player's feet come to a coin to take it.
    pub reach: Reach,
    /// Where a map's own origin stands.
    pub offset: [i32; 3],
    /// The cell of the hub's portal.
    pub portal_at: [i32; 3],
    /// The slot types of the bar a player may not use in a game.
    pub locked_slots: Vec<u64>,
    /// The PvP matches.
    pub pvp: PvpData,
}

/// data/minigames.yaml's `pvp:`, the PvP matches an admin opens.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PvpData {
    /// The modes, by key.
    pub modes: BTreeMap<String, PvpMode>,
    /// The map a match takes when the admin names none.
    pub map: String,
    /// The players a match needs to start.
    pub min_players: usize,
    /// The TRV mastery the hub portal asks.
    pub mastery: u32,
    /// The cell of the hub's portal while a match's lobby takes players.
    pub portal_at: [i32; 3],
    /// How long an opened match's lobby waits for its first player.
    pub open_s: f64,
    /// How long the lobby takes players from its first, then until enough are in.
    pub lobby_s: f64,
    /// How often the lobby tells its players its line.
    pub waiting_every_s: f64,
    /// "GET READY" after the lobby's end.
    pub announce_s: f64,
    /// The spawn and the countdown's first number after the lobby's end.
    pub spawn_s: f64,
    /// The countdown's first number, a second each.
    pub countdown_s: u32,
    /// How long the match plays at most.
    pub play_s: f64,
    /// The warning before the time is up.
    pub warning_s: f64,
    /// After the end, when the players go back to the hub.
    pub exit_s: f64,
    /// The Battle XP sources a match's end pays.
    #[serde(default)]
    pub xp: PvpXp,
    /// The placement claims a match's end pays.
    #[serde(default)]
    pub placement: PvpPlacement,
    /// The claims of the day's first match completed and won.
    #[serde(default)]
    pub daily: PvpDaily,
    /// The teams made by invite.
    pub team: PvpTeam,
    /// The private queues: each placed matchmaker's object, with the mode its match plays, one of
    /// two players (`crate::travel`'s `Destination::Private` carries a pair).
    #[serde(default)]
    pub private: BTreeMap<String, String>,
    /// The teams' colours, team 0 first.
    pub colours: Vec<u32>,
    /// The colour of a player on a team of its own.
    pub lone_colour: u32,
}

/// The teams of [`PvpData`] made by invite (`crate::pvp_teams`).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PvpTeam {
    /// The most players a team holds.
    pub size: usize,
    /// How long an invite waits for its answer, in seconds.
    pub invite_s: f64,
}

/// The Battle XP of [`PvpData`]: the PvP track's sources (`KMetaExperienceType`) of a win and
/// a loss; none, 0, pays nothing.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PvpXp {
    /// A winner's.
    pub win: i64,
    /// Every other player's.
    pub loss: i64,
}

/// The placement claims of [`PvpData`], each a claim key; an empty one pays nothing.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PvpPlacement {
    /// The winners'.
    pub win: String,
    /// A free-for-all's runner-up's.
    pub second: String,
    /// Every other player's.
    pub rest: String,
    /// The player of the match's first kill's, beside its place's.
    pub first_blood: String,
}

/// The claims of [`PvpData`] of a player's first match of a game day completed and won.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PvpDaily {
    /// The day's first match completed.
    pub complete: String,
    /// The day's first match won.
    pub win: String,
}

/// A PvP mode of [`PvpData`].
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PvpMode {
    /// Its scenario key, the world's and the portal's.
    pub scenario: String,
    /// The hub portal while a match's lobby takes players.
    pub portal: String,
    /// Its name.
    pub name: String,
    /// The header the announcer shows at the start.
    pub info: String,
    /// Its teams; 0 when every player plays for itself.
    pub teams: usize,
    /// The most players.
    pub capacity: usize,
    /// The kills, of a player or a team, that win.
    pub kills: u32,
}

impl PvpData {
    /// What is wrong with it, in words; `None` when nothing is.
    fn wrong(&self) -> Option<&'static str> {
        if self.lobby_s <= 0.0 || self.play_s <= 0.0 || self.countdown_s == 0 {
            Some("a match's lobby, play and countdown must last")
        } else if self.warning_s <= 0.0 || self.warning_s >= self.play_s {
            Some("a match's warning must come within its play")
        } else if self.announce_s > self.spawn_s || self.waiting_every_s <= 0.0 {
            Some("a match's announcement must come before its spawn")
        } else if self.min_players < 2 || self.open_s <= 0.0 {
            Some("a match needs two players and some time to find them")
        } else if (self.private.values())
            .any(|mode| self.modes.get(mode).is_none_or(|mode| mode.capacity != 2))
            || self.team.size < 2
        {
            Some("a private queue needs a mode of two players, a team two players")
        } else if (self.modes.values()).any(|mode| {
            mode.teams > self.colours.len()
                || mode.teams == 1
                || mode.capacity < self.min_players
                || mode.kills == 0
        }) {
            Some(
                "a mode needs no team or 2 or more with colours, room for a match and kills to win",
            )
        } else {
            None
        }
    }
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
    /// game's length, no capacity, a spawn after the countdown's first second or a respawn wait
    /// below 0 refuses it.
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
        } else if data.respawn_s < 0.0 || !data.respawn_s.is_finite() {
            Some("the respawn wait must be a time of 0 or more")
        } else {
            data.pvp.wrong()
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

/// The coin games trvd can play, by challenge key, and the data they run by; and the archive's
/// folder, whose PvP maps a match is played on.
#[derive(Debug, Clone)]
pub struct Minigames {
    /// The data they run by.
    pub data: MinigamesData,
    games: BTreeMap<String, Game>,
    root: PathBuf,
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
            root: root.to_owned(),
        }
    }

    /// The archive file of the PvP map `map`, a file stem of the archive's `poi` folder in any
    /// case (`e_g_pvp_arena[teekaym]`), when it is there.
    #[must_use]
    pub fn pvp_map(&self, map: &str) -> Option<PathBuf> {
        map_file(&self.root, map)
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
