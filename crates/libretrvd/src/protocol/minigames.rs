//! A coin game's and a PvP match's wire forms: its world's services, their updates and the
//! announcer's events. The services are the game (0x286), the scoreboard (0x29E), the teams
//! (0x2EE) and the respawn rule (0x28A). The forms follow the official FountainIsland game.
//! The fields come from the schema's classes, their meanings where that game shows them. A
//! match's use of them is trvd's own.

use libretrv_codec::RawMessage;
use libretrv_content::binfab::{self, Field, Object, Value};
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val};

use super::claims::delta_update;
use super::entities::{CLASS_COMPONENT, entity_update};
use super::events::net_event_message;
use crate::world::content::ServiceEntity;
use crate::world::net_event::{self, Param};

/// The game's service, `minigame_pickup` (index 323).
pub const GAME_COMPONENT: u64 = 0x286;
/// The scoreboard service (index 335).
pub const SCOREBOARD_COMPONENT: u64 = 0x29E;
/// The teams service, `pvpteams` (index 375).
pub const TEAMS_COMPONENT: u64 = 0x2EE;
/// The respawn rule of the game's `respawn_controller` (index 325).
pub const RESPAWN_COMPONENT: u64 = 0x28A;
/// A player's team (index 6, f1 the team).
const TEAM_COMPONENT: u64 = 0xC;
/// A player's PvP state (index 292).
const PVP_STATE_COMPONENT: u64 = 0x248;

/// The entity kind byte of a world service.
const SERVICE_KIND: u8 = 0x36;

/// The folder of a scenario service's path, its 0x0 f0 (officially
/// `/kiwi/bin/server_data/scenario/services/minigame_pickup`).
const SERVICE_FOLDER: &str = "/kiwi/bin/server_data/scenario/services/";

/// The game's service names, as the scenario's f6 lists them and their paths end.
pub const GAME_SERVICE: &str = "minigame_pickup";
/// See [`GAME_SERVICE`].
pub const SCOREBOARD_SERVICE: &str = "scoreboard";
/// The respawn service's kind in a coin game.
pub const RESPAWN_KIND: &str = "respawn_minigame";

/// The team every player of a coin game plays on (`pvpteams`' one team, 11, set at the
/// spawn; the lobby's rows hold the default 10).
pub const GAME_TEAM: i64 = 11;

/// The team's colour, `0xRRGGBBAA` (grey).
pub const TEAM_COLOUR: u32 = 0x8080_80FF;

/// A team of a game's `pvpteams`: its id and colour (`0xRRGGBBAA`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Team {
    /// Its id, the players' 0x0C f1 and the scoreboard's team key.
    pub id: i64,
    pub colour: u32,
}

/// A coin game's teams: its one, [`GAME_TEAM`], grey.
pub const COIN_TEAMS: [Team; 1] = [Team {
    id: GAME_TEAM,
    colour: TEAM_COLOUR,
}];

/// The scoreboard's type, f8, of a coin game (1); a PvP match keeps the default 0.
pub const COIN_BOARD: i64 = 1;
/// See [`COIN_BOARD`].
pub const PVP_BOARD: i64 = 0;

/// The scoreboard timer's label, probably the language's `$Minigame_Time`, "Time" (14
/// characters).
const TIMER_LABEL: &str = "$Minigame_Time";

/// The game's state, 0x286 f1.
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

/// The teams service's name (its path empty).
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
            // Seen 2, as every service's.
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
/// time.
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
pub fn game_state(service: u64, state: State) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(GAME_COMPONENT)?;
    delta.set(1, Val::Int(state as i64))?;
    Ok(delta_update(service, &delta))
}

/// The scoreboard service `id` of the challenge `key`, of the type `kind` ([`COIN_BOARD`],
/// [`PVP_BOARD`]), no player in it yet (f8 1, f9 and f11 0, f10 the key; the others at
/// their defaults).
pub fn scoreboard_service(id: u64, key: &str, kind: i64) -> Result<ServiceEntity, BuildError> {
    let mut body = Body::new(SCOREBOARD_COMPONENT)?;
    body.set(8, Val::Int(kind))?
        .set(9, Val::Int(0))?
        .set(10, Val::Str(key.to_owned()))?
        .set(11, Val::Int(0))?;
    Ok(service(id, SCOREBOARD_SERVICE, &body))
}

/// The `pvpteams` body of the teams `teams`, as a coin game's one, [`COIN_TEAMS`] (f1
/// 1, grey; its 3-letter name is not shown and left empty here).
pub fn teams_body(teams: &[Team]) -> Result<Vec<u8>, BuildError> {
    Ok(teams_of(teams)?.encode())
}

fn teams_of(teams: &[Team]) -> Result<Body, BuildError> {
    let team = |team: &Team| {
        Val::Obj(
            Obj::new()
                .with(0, Val::I64(team.id))
                .with(1, Val::Int(1))
                .with(2, Val::Color(team.colour)),
        )
    };
    let mut body = Body::new(TEAMS_COMPONENT)?;
    body.set(0, Val::List(teams.iter().map(team).collect()))?;
    Ok(body)
}

/// The `pvpteams` service `id` of [`teams_body`], for an entry that holds none (its
/// path empty).
pub fn teams_service(id: u64, teams: &[Team]) -> Result<ServiceEntity, BuildError> {
    Ok(service_at(id, TEAMS_SERVICE, "", &teams_of(teams)?))
}

/// A coin game's respawn rule: f0 0 at the origin, a respawn `after_s` seconds after a death
/// (s1 f0 3.0, data/minigames.yaml's `respawn_s`).
pub fn respawn_body(after_s: f64) -> Result<Vec<u8>, BuildError> {
    let mut body = Body::new(RESPAWN_COMPONENT)?;
    body.set_in(0, 0, Val::Int(0))?
        .set(3, Val::Floats(vec![0.0; 3]))?
        .set_in(1, 0, Val::F64(after_s))?;
    Ok(body.encode())
}

/// The key of the scoreboard row of the player of `account` (f4's key, the row's f11). It is the
/// social id its entity carries (s1 f3, the local account id, at least 1). The client finds its
/// own row by its entity's social id (103-457 `FUN_140738f60`, `[entity+0x530]` as f4's key;
/// 103-475 `0x14076b530`). The personal score under the timer shows that row's f10 only (103-475
/// `0x1402a2490`). With any other key the counter stays hidden.
#[must_use]
pub fn row_key(account: i64) -> u64 {
    account.max(1).cast_unsigned()
}

/// A scoreboard row's change: the fields set, by number.
#[derive(Debug, Clone, Default)]
pub struct Row {
    fields: Obj,
}

impl Row {
    /// A new player's row (seen at a join: f0 its entity, f2, f27 and f28 its name, f8 the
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

/// A change of the scoreboard: rows inserted or patched, the timer, the teams and their scores,
/// the end.
#[derive(Debug, Clone, Default)]
pub struct Board {
    inserted: Vec<(u64, Row)>,
    patched: Vec<(u64, Row)>,
    team_scores: Vec<(i64, i64)>,
    teams_added: Vec<i64>,
    timer: Option<Option<f64>>,
    winner: Option<i64>,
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

    /// The team `team` added to f0.
    #[must_use]
    pub fn team(mut self, team: i64) -> Self {
        self.teams_added.push(team);
        self
    }

    /// The team `team`'s score now `score` (f0's entry f1, at each pickup).
    #[must_use]
    pub fn team_score(mut self, team: i64, score: i64) -> Self {
        self.team_scores.push((team, score));
        self
    }

    /// The game's timer ending at `ends` on the world's clock, or taken away (set at
    /// "BEGIN!", removed at the end).
    #[must_use]
    pub fn timer(mut self, ends: Option<f64>) -> Self {
        self.timer = Some(ends);
        self
    }

    /// The game over and won by the team `winner` (f3, f6; seen [`GAME_TEAM`] in a coin
    /// game).
    #[must_use]
    pub fn over(mut self, winner: i64) -> Self {
        self.winner = Some(winner);
        self
    }

    /// The update of the scoreboard service `service`; `None` when it changes nothing.
    pub fn update(self, service: u64) -> Result<Option<RawMessage>, BuildError> {
        let mut delta = Delta::new(SCOREBOARD_COMPONENT)?;
        for id in self.teams_added {
            let team = Obj::new().with(0, Val::I64(id));
            delta.insert_entry(0, id.cast_unsigned(), Val::Obj(team))?;
        }
        for (id, score) in self.team_scores {
            let team = Obj::new().with(1, Val::I64(score));
            delta.patch_entry(0, id.cast_unsigned(), Val::Obj(team))?;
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
        if let Some(winner) = self.winner {
            delta.set(3, Val::Bool(true))?.set(6, Val::I64(winner))?;
        }
        Ok((!delta.is_empty()).then(|| delta_update(service, &delta)))
    }
}

/// The own entity `own`'s slot types `slots` locked (0x14 f7 `{slot: {0: 1}}`; seen at a coin
/// game's join, slots 1, 2 and 3). 103-457: the client disables the item its bar binds at a
/// locked slot type (`FUN_1406460a0` reads f7, `FUN_140647da0` applies it). It keeps it so until
/// the entry is gone. A new world's entity carries none.
pub fn slot_locks(own: u64, slots: &[u64]) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(CLASS_COMPONENT)?;
    for &slot in slots {
        delta.insert_entry(7, slot, Val::Obj(Obj::new().with(0, Val::Int(1))))?;
    }
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    Ok(entity_update(own, &[run.bytes()]))
}

/// `entity`'s team now `team` (the player's own 0x0C f1 11 at a coin game's spawn).
pub fn team_change(entity: u64, team: i64) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(TEAM_COMPONENT)?;
    delta.set(1, Val::I64(team))?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    Ok(entity_update(entity, &[run.bytes()]))
}

/// An announcer event `name` with `params` on the player `entity`.
fn announced(entity: u64, name: &str, params: &[Param]) -> RawMessage {
    net_event_message(entity, name, params, net_event::ANNOUNCER_COMPONENT_ID)
}

/// `Waiting (short, auto start, true)` on the player's own entity `own` ([`net_event::WAITING`]).
#[must_use]
pub fn waiting(own: u64, short: usize, starts: f64) -> RawMessage {
    let short = i64::try_from(short).unwrap_or(0);
    // A true bool travels as 2 (`02 02`).
    let params = [Param::Int(short), Param::F64(starts), Param::Uint(2)];
    announced(own, net_event::WAITING, &params)
}

/// `AnnouncePrepare ()` on the player's own entity `own`.
#[must_use]
pub fn announce_prepare(own: u64) -> RawMessage {
    announced(own, net_event::ANNOUNCE_PREPARE, &[])
}

/// `UpdateCountdown (n)` on the player's own entity `own`.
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

/// `TimeWarning ()` on the player's own entity `own`.
#[must_use]
pub fn time_warning(own: u64) -> RawMessage {
    announced(own, net_event::TIME_WARNING, &[])
}

/// `TeamVictory (team)` on the player `entity` ([`GAME_TEAM`] in a coin game).
#[must_use]
pub fn team_victory(entity: u64, team: i64) -> RawMessage {
    announced(entity, net_event::TEAM_VICTORY, &[Param::Int64(team)])
}

/// `IndividualVictory (winner)` on the player `entity`: the free-for-all's winner, its entity.
#[must_use]
pub fn individual_victory(entity: u64, winner: u64) -> RawMessage {
    let winner = Param::Int64(winner.cast_signed());
    announced(entity, net_event::INDIVIDUAL_VICTORY, &[winner])
}

/// `SendInfo (text)` on the player's own entity `own`.
#[must_use]
pub fn send_info(own: u64, text: &str) -> RawMessage {
    let text = Param::Text(text.as_bytes().to_vec().into());
    announced(own, net_event::SEND_INFO, &[text])
}

/// `ResetParticles ()` on the player `entity`'s PvP state.
#[must_use]
pub fn reset_particles(entity: u64) -> RawMessage {
    let id = net_event::PVP_STATE_COMPONENT_ID;
    net_event_message(entity, net_event::RESET_PARTICLES, &[], id)
}

/// `SetDyingVFX (on)` on the player `entity` (a bool travels as 0 or 2, seen).
#[must_use]
pub fn dying_vfx(entity: u64, on: bool) -> RawMessage {
    let id = net_event::DYING_VFX_COMPONENT_ID;
    let on = Param::Uint(if on { 2 } else { 0 });
    net_event_message(entity, net_event::SET_DYING_VFX, &[on], id)
}

/// `ShowDeathUI (on)` on the player's own entity `own`.
#[must_use]
pub fn death_ui(own: u64, on: bool) -> RawMessage {
    let id = net_event::DEATH_UI_COMPONENT_ID;
    let on = Param::Uint(if on { 2 } else { 0 });
    net_event_message(own, net_event::SHOW_DEATH_UI, &[on], id)
}

/// The own player `own`'s PvP state 0x248 f1, "in a PvP match", now `on` (the death screen
/// and the leave prompt probably read it).
pub fn in_match(own: u64, on: bool) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(PVP_STATE_COMPONENT)?;
    delta.set(1, Val::Bool(on))?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    Ok(entity_update(own, &[run.bytes()]))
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

/// `SetStatRescaler (2)` on the player's own entity `own`: the minigame's stat ranges.
#[must_use]
pub fn minigame_stats(own: u64) -> RawMessage {
    stat_ranges(own, MINIGAME_RANGES)
}

/// `SetStatRescaler (ranges)` on the player's own entity `own`: [`MINIGAME_RANGES`] or
/// [`PVP_RANGES`]; the server rescales its own sheet alike (`Registry::set_stat_rescaler`).
#[must_use]
pub fn stat_ranges(own: u64, ranges: i64) -> RawMessage {
    let id = net_event::STAT_RESCALER_COMPONENT_ID;
    let ranges = [Param::Int(ranges)];
    net_event_message(own, net_event::SET_STAT_RESCALER, &ranges, id)
}

/// The minigame's stat ranges, `SetStatRescaler`'s 2 (a coin game;
/// `FUN_14072f450`: `minigame`).
pub const MINIGAME_RANGES: i64 = 2;
/// The PvP stat ranges, 1 (`FUN_14072f450`: `pvp`).
pub const PVP_RANGES: i64 = 1;

#[cfg(test)]
mod tests {
    use super::*;

    /// The services and changes build against the schema, and the lobby line's parameters are
    /// the captured form: `00 10` (8), `0c` and a double, `02 02` (true).
    #[test]
    fn a_coin_games_forms_build() {
        game_service(43, "poi/a_map", [3.0, 105.0, 20.0, 60.0]).unwrap();
        scoreboard_service(46, "minigame_collect_a", COIN_BOARD).unwrap();
        teams_body(&COIN_TEAMS).unwrap();
        respawn_body(3.0).unwrap();
        game_state(43, State::Playing).unwrap();
        team_change(70, GAME_TEAM).unwrap();
        slot_locks(70, &[1, 2, 3]).unwrap();
        in_match(70, true).unwrap();
        let row = Row::joined(70, 70, "Tester", 7.5).scored(6, &[(2, 1), (3, 1)]);
        let board = Board::default()
            .insert(70, row)
            .team(GAME_TEAM)
            .team_score(GAME_TEAM, 6)
            .timer(Some(9.0));
        assert!(board.update(46).unwrap().is_some());
        let end = Board::default().timer(None).over(GAME_TEAM);
        assert!(end.update(46).unwrap().is_some());
        // SetDyingVFX's false and true as the official server writes them: `02
        // 00`, `02 02`.
        let vfx = |on| net_event::encode_params(&[Param::Uint(if on { 2 } else { 0 })]);
        assert_eq!(
            (vfx(false), vfx(true)),
            (vec![0x02, 0x00], vec![0x02, 0x02])
        );
        let params = net_event::encode_params(&[Param::Int(8), Param::F64(1.5), Param::Uint(2)]);
        assert_eq!(&params[..3], &[0x00, 0x10, 0x0c]);
        assert_eq!(&params[11..], &[0x02, 0x02]);
    }
}
