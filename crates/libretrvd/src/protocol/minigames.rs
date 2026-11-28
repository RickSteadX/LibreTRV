//! A coin game's wire forms: its world's services (the game, 0x286; the scoreboard, 0x29E; the
//! team, 0x2EE; the respawn rule, 0x28A), their updates and the announcer's events (OBSERVED,
//! the captured FountainIsland game; the fields FACT from the schema's classes, their meanings
//! where the capture shows them).

use libretrv_codec::RawMessage;
use libretrv_content::binfab::{self, Field, Object, Value};
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val};

use super::claims::delta_update;
use super::entities::entity_update;
use super::events::net_event_message;
use crate::world::content::ServiceEntity;
use crate::world::net_event::{self, Param};

/// The game's service, `minigame_pickup` (FACT, index 323).
pub const GAME_COMPONENT: u64 = 0x286;
/// The scoreboard service (FACT, index 335).
pub const SCOREBOARD_COMPONENT: u64 = 0x29E;
/// The teams service, `pvpteams` (FACT, index 375).
pub const TEAMS_COMPONENT: u64 = 0x2EE;
/// The respawn rule of the game's `respawn_controller` (FACT, index 325).
pub const RESPAWN_COMPONENT: u64 = 0x28A;
/// A player's team (FACT, index 6, f1 the team).
const TEAM_COMPONENT: u64 = 0xC;

/// The entity kind byte of a world service (OBSERVED).
const SERVICE_KIND: u8 = 0x36;

/// The folder of a scenario service's path, its 0x0 f0 (OBSERVED:
/// `/kiwi/bin/server_data/scenario/services/minigame_pickup`).
const SERVICE_FOLDER: &str = "/kiwi/bin/server_data/scenario/services/";

/// The game's service names, as the scenario's f6 lists them and their paths end (OBSERVED).
pub const GAME_SERVICE: &str = "minigame_pickup";
/// See [`GAME_SERVICE`].
pub const SCOREBOARD_SERVICE: &str = "scoreboard";
/// The respawn service's kind in a coin game (OBSERVED).
pub const RESPAWN_KIND: &str = "respawn_minigame";

/// The team every player of a coin game plays on (OBSERVED: `pvpteams`' one team, 11, set at the
/// spawn; the lobby's rows hold the default 10).
pub const GAME_TEAM: i64 = 11;

/// The team's colour, `0xRRGGBBAA` (OBSERVED: grey).
const TEAM_COLOUR: u32 = 0x8080_80FF;

/// The scoreboard timer's label (INFERRED: 14 characters, the language's `$Minigame_Time`,
/// "Time").
const TIMER_LABEL: &str = "$Minigame_Time";

/// The game's state, 0x286 f1 (OBSERVED in this order; the names ours).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Waiting for players.
    Lobby = 0,
    /// The lobby ended.
    Closed = 1,
    /// "GET READY".
    Prepare = 2,
    /// The coins counted.
    Ready = 3,
    /// The players at their spawns, the countdown on.
    Spawned = 4,
    /// "BEGIN!": coins count.
    Playing = 5,
    /// The game ended.
    Over = 7,
}

/// The teams service's name (OBSERVED, its path empty).
const TEAMS_SERVICE: &str = "pvpteams";

/// The `[0x0, wire]` entity of a world service `id` whose path ends in `name`, its own
/// component `body`.
fn service(id: u64, name: &str, body: &Body) -> ServiceEntity {
    service_at(id, name, &format!("{SERVICE_FOLDER}{name}"), body)
}

/// [`service`] whose path is `path`.
fn service_at(id: u64, name: &str, path: &str, body: &Body) -> ServiceEntity {
    let own = Object {
        fields: vec![
            Field {
                number: 0,
                value: Value::Bytes(path.as_bytes()),
            },
            // OBSERVED 2, as every service's.
            Field {
                number: 2,
                value: Value::Varint(4),
            },
        ],
    };
    let mut entity = libretrv_entity::EntityBuilder::new(SERVICE_KIND, id.cast_signed());
    entity.push_raw(0x0, binfab::encode_sections(&[own]));
    entity.push(body);
    ServiceEntity {
        id,
        name: Some(name.to_owned()),
        entity: entity.assemble().into(),
    }
}

/// The game's service `id` on the map `map` (the table's path) with its times, in the lobby:
/// f1 the state, f2 the countdown, f3 the game, f5 the map, f6 the lobby, f17 the after-game
/// time (OBSERVED values; the other fields at the class's defaults, which are those observed).
///
/// # Errors
///
/// [`BuildError`] when a field does not fit its class, a bug here.
pub fn game_service(
    id: u64,
    map: &str,
    [countdown, play, lobby, after]: [f32; 4],
) -> Result<ServiceEntity, BuildError> {
    let mut body = Body::new(GAME_COMPONENT)?;
    body.set(1, Val::Int(State::Lobby as i64))?
        .set(2, Val::F32(countdown))?
        .set(3, Val::F32(play))?
        .set(5, Val::Str(map.to_owned()))?
        .set(6, Val::F32(lobby))?
        .set(17, Val::F32(after))?;
    Ok(service(id, GAME_SERVICE, &body))
}

/// The game service `service`'s state now `state`.
///
/// # Errors
///
/// [`BuildError`] as [`game_service`].
pub fn game_state(service: u64, state: State) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(GAME_COMPONENT)?;
    delta.set(1, Val::Int(state as i64))?;
    Ok(delta_update(service, &delta))
}

/// The scoreboard service `id` of the challenge `key`, no player in it yet (OBSERVED: f8 1, f9 and
/// f11 0, f10 the key; the others at their defaults).
///
/// # Errors
///
/// [`BuildError`] as [`game_service`].
pub fn scoreboard_service(id: u64, key: &str) -> Result<ServiceEntity, BuildError> {
    let mut body = Body::new(SCOREBOARD_COMPONENT)?;
    body.set(8, Val::Int(1))?
        .set(9, Val::Int(0))?
        .set(10, Val::Str(key.to_owned()))?
        .set(11, Val::Int(0))?;
    Ok(service(id, SCOREBOARD_SERVICE, &body))
}

/// The `pvpteams` body of a coin game: its one team, [`GAME_TEAM`] (OBSERVED: f1 1, grey; its
/// 3-letter name not shown, ours empty).
///
/// # Errors
///
/// [`BuildError`] as [`game_service`].
pub fn teams_body() -> Result<Vec<u8>, BuildError> {
    Ok(teams()?.encode())
}

fn teams() -> Result<Body, BuildError> {
    let team = Obj::new()
        .with(0, Val::I64(GAME_TEAM))
        .with(1, Val::Int(1))
        .with(2, Val::Color(TEAM_COLOUR));
    let mut body = Body::new(TEAMS_COMPONENT)?;
    body.set(0, Val::List(vec![Val::Obj(team)]))?;
    Ok(body)
}

/// The `pvpteams` service `id` of [`teams_body`], for an entry that holds none (OBSERVED: its
/// path empty).
///
/// # Errors
///
/// [`BuildError`] as [`game_service`].
pub fn teams_service(id: u64) -> Result<ServiceEntity, BuildError> {
    Ok(service_at(id, TEAMS_SERVICE, "", &teams()?))
}

/// A coin game's respawn rule: f0 0 at the origin, a respawn after 3 s (OBSERVED: s1 f0 3.0).
///
/// # Errors
///
/// [`BuildError`] as [`game_service`].
pub fn respawn_body() -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(RESPAWN_COMPONENT)?;
    body.set_in(0, 0, Val::Int(0))?
        .set(3, Val::Floats(vec![0.0; 3]))?
        .set_in(1, 0, Val::F64(3.0))?;
    Ok(body.encode())
}

/// A scoreboard row's change: the fields set, by number.
#[derive(Debug, Clone, Default)]
pub struct Row {
    fields: Obj,
}

impl Row {
    /// A new player's row (OBSERVED at a join: f0 its entity, f2, f27 and f28 its name, f8 the
    /// world's clock, f11 its key).
    #[must_use]
    pub fn joined(entity: u64, key: u64, name: &str, clock: f64) -> Self {
        let fields = Obj::new()
            .with(0, Val::I64(entity.cast_signed()))
            .with(2, Val::Str(name.to_owned()))
            .with(8, Val::F64(clock))
            .with(11, Val::I64(key.cast_signed()))
            .with(27, Val::Str(name.to_owned()))
            .with(28, Val::Str(name.to_owned()));
        Self { fields }
    }

    /// This row with field `num` set to `value`.
    #[must_use]
    pub fn with(self, num: u64, value: Val) -> Self {
        Self {
            fields: self.fields.with(num, value),
        }
    }

    /// This row with its score `score` and its pickups' counts `counts` by value (f10, f12).
    #[must_use]
    pub fn scored(self, score: i64, counts: &[(u32, i64)]) -> Self {
        let counts = counts
            .iter()
            .map(|&(value, count)| {
                (
                    u64::from(value),
                    Val::Obj(Obj::new().with(0, Val::Int(count))),
                )
            })
            .collect();
        self.with(10, Val::Int(score))
            .with(12, Val::Entries(counts))
    }
}

/// A change of the scoreboard: rows inserted or patched, the timer, the team's score, the end.
#[derive(Debug, Clone, Default)]
pub struct Board {
    inserted: Vec<(u64, Row)>,
    patched: Vec<(u64, Row)>,
    team_score: Option<i64>,
    team_added: bool,
    timer: Option<Option<f64>>,
    over: bool,
}

impl Board {
    /// The row of `key` inserted.
    #[must_use]
    pub fn insert(mut self, key: u64, row: Row) -> Self {
        self.inserted.push((key, row));
        self
    }

    /// The row of `key` patched.
    #[must_use]
    pub fn patch(mut self, key: u64, row: Row) -> Self {
        self.patched.push((key, row));
        self
    }

    /// The team added to f0 (OBSERVED at the spawn: `{11: {0: 11}}`).
    #[must_use]
    pub fn team(mut self) -> Self {
        self.team_added = true;
        self
    }

    /// The team's score now `score` (OBSERVED: f0's entry f1, at each pickup).
    #[must_use]
    pub fn team_score(mut self, score: i64) -> Self {
        self.team_score = Some(score);
        self
    }

    /// The game's timer ending at `ends` on the world's clock, or taken away (OBSERVED: set at
    /// "BEGIN!", removed at the end).
    #[must_use]
    pub fn timer(mut self, ends: Option<f64>) -> Self {
        self.timer = Some(ends);
        self
    }

    /// The game over and won by [`GAME_TEAM`] (f3, f6).
    #[must_use]
    pub fn over(mut self) -> Self {
        self.over = true;
        self
    }

    /// The update of the scoreboard service `service`; `None` when it changes nothing.
    ///
    /// # Errors
    ///
    /// [`BuildError`] as [`game_service`].
    pub fn update(self, service: u64) -> Result<Option<RawMessage>, BuildError> {
        let mut delta = Delta::new(SCOREBOARD_COMPONENT)?;
        if self.team_added {
            let team = Obj::new().with(0, Val::I64(GAME_TEAM));
            delta.insert_entry(0, GAME_TEAM.cast_unsigned(), Val::Obj(team))?;
        }
        if let Some(score) = self.team_score {
            let team = Obj::new().with(1, Val::I64(score));
            delta.patch_entry(0, GAME_TEAM.cast_unsigned(), Val::Obj(team))?;
        }
        match self.timer {
            Some(Some(ends)) => {
                let timer = Obj::new()
                    .with(1, Val::Str(TIMER_LABEL.to_owned()))
                    .with(2, Val::F64(ends));
                delta.insert_entry(1, 0, Val::Obj(timer))?;
            }
            Some(None) => {
                delta.remove_entry(1, 0)?;
            }
            None => {}
        }
        for (key, row) in self.inserted {
            delta.insert_entry(4, key, Val::Obj(row.fields))?;
        }
        for (key, row) in self.patched {
            delta.patch_entry(4, key, Val::Obj(row.fields))?;
        }
        if self.over {
            delta.set(3, Val::Bool(true))?.set(6, Val::I64(GAME_TEAM))?;
        }
        Ok((!delta.is_empty()).then(|| delta_update(service, &delta)))
    }
}

/// `entity`'s team now [`GAME_TEAM`] (OBSERVED: the own 0x0C f1 11 at the spawn).
///
/// # Errors
///
/// [`BuildError`] as [`game_service`].
pub fn team_change(entity: u64) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(TEAM_COMPONENT)?;
    delta.set(1, Val::I64(GAME_TEAM))?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    Ok(entity_update(entity, &[run.bytes()]))
}

/// An announcer event `name` with `params` on the player `entity`.
fn announced(entity: u64, name: &str, params: &[Param]) -> RawMessage {
    net_event_message(entity, name, params, net_event::ANNOUNCER_COMPONENT_ID)
}

/// `Waiting (short, auto start, true)` on the own entity `own` (module docs, [`net_event::WAITING`]).
#[must_use]
pub fn waiting(own: u64, short: usize, starts: f64) -> RawMessage {
    let short = i64::try_from(short).unwrap_or(0);
    // A true bool travels as 2 (OBSERVED: `02 02`).
    let params = [Param::Int(short), Param::F64(starts), Param::Uint(2)];
    announced(own, net_event::WAITING, &params)
}

/// `AnnouncePrepare ()` on the own entity `own`.
#[must_use]
pub fn announce_prepare(own: u64) -> RawMessage {
    announced(own, net_event::ANNOUNCE_PREPARE, &[])
}

/// `UpdateCountdown (n)` on the own entity `own`.
#[must_use]
pub fn update_countdown(own: u64, n: u32) -> RawMessage {
    announced(
        own,
        net_event::UPDATE_COUNTDOWN,
        &[Param::Int(i64::from(n))],
    )
}

/// `PlayerSpawned ()` on the player `entity`.
#[must_use]
pub fn player_spawned(entity: u64) -> RawMessage {
    announced(entity, net_event::PLAYER_SPAWNED, &[])
}

/// `BeginGame ()` on the player `entity`.
#[must_use]
pub fn begin_game(entity: u64) -> RawMessage {
    announced(entity, net_event::BEGIN_GAME, &[])
}

/// `TimeWarning ()` on the own entity `own`.
#[must_use]
pub fn time_warning(own: u64) -> RawMessage {
    announced(own, net_event::TIME_WARNING, &[])
}

/// `TeamVictory (GAME_TEAM)` on the player `entity`.
#[must_use]
pub fn team_victory(entity: u64) -> RawMessage {
    announced(entity, net_event::TEAM_VICTORY, &[Param::Int64(GAME_TEAM)])
}

/// `SyncTimer (0, clock)` on the scoreboard service `service`.
#[must_use]
pub fn sync_timer(service: u64, clock: f64) -> RawMessage {
    let params = [Param::Int(0), Param::F64(clock)];
    let id = net_event::SCOREBOARD_COMPONENT_ID;
    net_event_message(service, net_event::SYNC_TIMER, &params, id)
}

/// `SetShowFlagScores (false)` on the scoreboard service `service`.
#[must_use]
pub fn hide_flag_scores(service: u64) -> RawMessage {
    let id = net_event::SCOREBOARD_COMPONENT_ID;
    net_event_message(
        service,
        net_event::SET_SHOW_FLAG_SCORES,
        &[Param::Uint(0)],
        id,
    )
}

/// `SetStatRescaler (2)` on the own entity `own`: the minigame's stat ranges.
#[must_use]
pub fn minigame_stats(own: u64) -> RawMessage {
    let id = net_event::STAT_RESCALER_COMPONENT_ID;
    net_event_message(own, net_event::SET_STAT_RESCALER, &[Param::Int(2)], id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The services and changes build against the schema, and the lobby line's parameters are
    /// the captured form: `00 10` (8), `0c` and a double, `02 02` (true).
    #[test]
    fn a_coin_games_forms_build() {
        game_service(43, "poi/a_map", [3.0, 105.0, 20.0, 60.0]).unwrap();
        scoreboard_service(46, "minigame_collect_a").unwrap();
        teams_body().unwrap();
        respawn_body().unwrap();
        game_state(43, State::Playing).unwrap();
        team_change(70).unwrap();
        let row = Row::joined(70, 70, "Tester", 7.5).scored(6, &[(2, 1), (3, 1)]);
        let board = Board::default()
            .insert(70, row)
            .team()
            .team_score(6)
            .timer(Some(9.0));
        assert!(board.update(46).unwrap().is_some());
        let end = Board::default().timer(None).over();
        assert!(end.update(46).unwrap().is_some());
        let params = net_event::encode_params(&[Param::Int(8), Param::F64(1.5), Param::Uint(2)]);
        assert_eq!(&params[..3], &[0x00, 0x10, 0x0c]);
        assert_eq!(&params[11..], &[0x02, 0x02]);
    }
}
