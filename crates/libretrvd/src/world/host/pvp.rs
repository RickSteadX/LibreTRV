//! The PvP matches an admin opens (data/minigames.yaml's `pvp:`; docs/flows.md, "PvP match").
//!
//! `trvctl pvp open <mode>` makes a match's world ([`WorldHost::serve_pvp`]): a world of type 14
//! on its own thread, a PvP map of the dungeon archive stamped as a coin game's map is, with the
//! coin game's game and scoreboard services and the mode's teams (`crate::travel::open_pvp`).
//! While its lobby takes players the hub stands the mode's portal
//! ([`WorldHost::follow_pvp_portal`]), whose use takes a player of the data's TRV mastery in
//! (`crate::travel`'s `Destination::Pvp`); an admin's `world tp` and a puppet's world move do too.
//!
//! A match runs as a coin game does (OBSERVED there; its use here ours): the lobby takes players
//! for `lobby_s` from the first, ends at once when full and waits on while fewer than
//! `min_players` are in; then [1], "GET READY" [2] with the mode's header on the announcer
//! (`SendInfo`), the players at their side's spawns with their team and the countdown [4],
//! "BEGIN!" [5] with PvP on, a warning `warning_s` before the time is up, and the end [7] once a
//! player (each for itself) or a team reaches the match's kills, the time is up or fewer than
//! `min_players` are left: the victory, the scoreboard's end and PvP off. `exit_s` later the
//! players go back to the hub; the world goes `linger_s` after its last player left.
//!
//! A kill counts for the player whose chain dealt the killing hit (a turret's its player's), a
//! death for the dead; the rows carry them in f4 and f5 and the kills as the score, f10, the
//! teams' scores their kills (INFERRED, the fields' order; a capture of a match confirms them). A
//! knockout or a respawn takes the player to its side's spawn farthest from where it fell, and its
//! team's players do not hurt it ([`libretrv_world::minigame::Side`]). The death effects go as in
//! the captured coin game: `SetDyingVFX` off at the join and the lobby's end, on from the spawn,
//! off at the end, and `ShowDeathUI` with them to the own player. The map's ride tags allow
//! their kinds, every other kind is barred while in the match's world (0xA2 f6,
//! [`libretrv_world::minigame::barred_rides`]); its class tag (48) is not played, as no map says
//! which class it forces.
//!
//! A kill and a death count as they come while the match plays, a hit's health taken from
//! another player too (`super::tally`'s pvp feeds). At the end, each player still in is placed
//! ([`Placing`]) and paid at the next tick, when the store is at hand (`super::battle`).

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use libretrv_admin::results::{PvpPlayer, PvpReport};
use libretrv_codec::RawMessage;
use libretrv_content::dungeon::{KitLimits, load_poi};
use libretrv_entity::Val;
use libretrv_store::{AccountId, Store, WorldId, WorldKind};
use libretrv_world::dungeons::FilePieces;
use libretrv_world::minigame::{self, CLASS_RULE_TAG, SPAWN_TAG, Side};
use libretrv_world::pads::Pads;
use libretrv_world::{EntityId, ObjectSpec, SessionId, WorldError};
use tracing::{debug, error, info, warn};

use super::minigame::centre_top;
use super::tally::PvpCount;
use super::{Delivery, GameMap, HostedWorld, WorldHost};
use crate::protocol;
use crate::protocol::minigames::{self as wire, Board, Row, State, Team};
use crate::world::content::{PvpData, PvpMode};

/// The label of a match's world, its name's stem (ours).
const LABEL: &str = "pvp";

/// The first team id of a player on a team of its own (ours).
const LONE_TEAMS: i64 = 100;

/// The scoreboard row's kills, deaths and score (INFERRED, module docs).
const KILLS_FIELD: u64 = 4;
const DEATHS_FIELD: u64 = 5;
const SCORE_FIELD: u64 = 10;

/// The match whose lobby the hub's portal leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenMatch {
    /// Its world.
    pub(crate) world: WorldId,
    /// The hub's portal of its mode.
    pub(crate) portal: String,
}

/// What an admin's `pvp.open` asks for, its defaults filled in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MatchSetup {
    /// The mode's key.
    pub(crate) mode: String,
    /// The map, an archive file's stem.
    pub(crate) map: String,
    /// The kills that win.
    pub(crate) kills: u32,
    /// The longest play, in seconds.
    pub(crate) play_s: f64,
}

/// Why an admin's `pvp.open` was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PvpRefusal {
    #[error(
        "PvP matches are played on the dungeon archive's maps; world.dungeon_archive is not set"
    )]
    NoArchive,
    #[error("no PvP mode {0:?} in data/minigames.yaml")]
    NoMode(String),
    #[error("world.dungeon_archive holds no map {0:?}")]
    NoMap(String),
    #[error("the match's world cannot be served (NM_WORLD_INFO code {0}); see trvd's log")]
    Unserved(i32),
}

/// What comes next in a match's course, after its lobby (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Beat {
    Close,
    Prepare,
    Spawn,
    /// The countdown's number `n`, after the spawn's.
    Count(u32),
    Begin,
    Warn,
    End,
    Home,
    Done,
}

impl Beat {
    /// Seconds from the lobby's end to this beat by `data`, for a play of `play_s`; `None` for
    /// the way home, due `exit_s` after the end, whenever it came.
    fn after(self, data: &PvpData, play_s: f64) -> Option<f64> {
        let begins = data.spawn_s + f64::from(data.countdown_s);
        match self {
            Self::Close => Some(0.0),
            Self::Prepare => Some(data.announce_s),
            Self::Spawn => Some(data.spawn_s),
            Self::Count(n) => Some(data.spawn_s + f64::from(data.countdown_s.saturating_sub(n))),
            Self::Begin => Some(begins),
            Self::Warn => Some(begins + (play_s - data.warning_s).max(0.0)),
            Self::End => Some(begins + play_s),
            Self::Home | Self::Done => None,
        }
    }

    /// The beat after this one.
    fn next(self, data: &PvpData) -> Self {
        match self {
            Self::Close => Self::Prepare,
            Self::Prepare => Self::Spawn,
            Self::Spawn if data.countdown_s > 1 => Self::Count(data.countdown_s - 1),
            Self::Count(n) if n > 1 => Self::Count(n - 1),
            Self::Spawn | Self::Count(_) => Self::Begin,
            Self::Begin => Self::Warn,
            Self::Warn => Self::End,
            Self::End => Self::Home,
            Self::Home | Self::Done => Self::Done,
        }
    }
}

/// A match's player.
#[derive(Debug, Clone)]
struct Fighter {
    entity: u64,
    account: AccountId,
    team: i64,
    kills: u32,
    deaths: u32,
    /// Its arrival.
    since: Instant,
}

impl Fighter {
    /// Its scoreboard row's key ([`wire::row_key`]).
    fn key(&self) -> u64 {
        wire::row_key(self.account.0)
    }
}

/// Where a match's end placed a player still in it, for its pay (`super::battle`).
#[derive(Debug, Clone)]
pub(super) struct Placing {
    pub(super) session: SessionId,
    pub(super) account: AccountId,
    /// Whether the match was a team match.
    pub(super) team: bool,
    /// Whether it won: the winner, or a player of the winning team.
    pub(super) won: bool,
    /// Its place: 0 the winners, 1 a free-for-all's runner-up, 2 every other player.
    pub(super) place: u8,
    /// Whether it made the match's first kill.
    pub(super) first_blood: bool,
    /// Its seconds in the match's play.
    pub(super) seconds: i64,
}

/// One PvP match, its world's.
#[derive(Debug)]
pub(super) struct Match {
    setup: MatchSetup,
    look: PvpMode,
    teams: Vec<Team>,
    /// The free-for-all's spawns, where the lobby takes its players.
    spawns: Vec<[f32; 3]>,
    /// Each team's spawns.
    sides: BTreeMap<i64, Vec<[f32; 3]>>,
    barred: u8,
    game_service: u64,
    board: u64,
    state: State,
    opened: Instant,
    /// The lobby's end, set at the first arrival.
    starts: Option<Instant>,
    next: Beat,
    /// When the players go home, set at the end.
    home: Option<Instant>,
    next_waiting: Option<Instant>,
    next_sync: Option<Instant>,
    /// The seats promised to accounts on their way in, each until its world login is due, with
    /// the account's PvP team mates (`crate::pvp_teams`), which pick its side.
    promised: BTreeMap<AccountId, (Instant, Vec<AccountId>)>,
    players: BTreeMap<SessionId, Fighter>,
    arrivals: usize,
    /// When its play began.
    began: Option<Instant>,
    /// The player of its first kill.
    first_kill: Option<SessionId>,
    /// Its players as its end placed them, until paid.
    placings: Vec<Placing>,
}

impl Match {
    /// A match of `setup` in the mode `look` whose lobby waits for its first player: `teams`, its
    /// lobby's `spawns` and each team's `sides`; no ride barred, its services still to be named.
    fn lobby(
        setup: MatchSetup,
        look: PvpMode,
        teams: Vec<Team>,
        spawns: Vec<[f32; 3]>,
        sides: BTreeMap<i64, Vec<[f32; 3]>>,
    ) -> Self {
        Self {
            setup,
            look,
            teams,
            spawns,
            sides,
            barred: 0,
            game_service: 0,
            board: 0,
            state: State::Lobby,
            opened: Instant::now(),
            starts: None,
            next: Beat::Close,
            home: None,
            next_waiting: None,
            next_sync: None,
            promised: BTreeMap::new(),
            players: BTreeMap::new(),
            arrivals: 0,
            began: None,
            first_kill: None,
            placings: Vec::new(),
        }
    }

    /// Whether it takes another player through the portal: in its lobby with a seat left.
    fn open(&self) -> bool {
        self.state == State::Lobby && self.promised.len() + self.players.len() < self.look.capacity
    }

    /// The team of the next player, whose PvP team mates are `mates`: a mate's team while it has
    /// room (ours), else the team with fewest players, the lower id first; a team of its own in a
    /// free-for-all.
    fn team_for_next(&self, mates: &[AccountId]) -> i64 {
        let taken = |team: i64| (self.players.values()).filter(|f| f.team == team).count();
        if self.look.teams == 0 {
            return (LONE_TEAMS..)
                .find(|&team| taken(team) == 0)
                .unwrap_or(LONE_TEAMS);
        }
        let room = self.look.capacity / self.look.teams.max(1);
        let mates_team = (self.players.values())
            .filter(|fighter| mates.contains(&fighter.account))
            .map(|fighter| fighter.team)
            .find(|&team| taken(team) < room);
        if let Some(team) = mates_team {
            return team;
        }
        (self.teams.iter())
            .map(|team| team.id)
            .min_by_key(|&team| (taken(team), team))
            .unwrap_or(0)
    }

    /// The side of `team`: its spawns, the free-for-all's for a team of its own.
    fn side(&self, team: i64) -> Side {
        let spawns = self.sides.get(&team).unwrap_or(&self.spawns).clone();
        Side { team, spawns }
    }

    /// The kills of `team`.
    fn team_kills(&self, team: i64) -> u32 {
        (self.players.values())
            .filter(|fighter| fighter.team == team)
            .map(|fighter| fighter.kills)
            .sum()
    }

    /// Where the match is, in words.
    fn phase(&self) -> &'static str {
        match (self.state, self.next) {
            (State::Lobby, _) => "lobby",
            (State::Playing, _) => "playing",
            (State::Over, Beat::Home) => "over",
            (State::Over, _) => "going home",
            _ => "starting",
        }
    }

    /// Each player's place at the end `now` ([`Placing`]; ours): the winners first; in a
    /// free-for-all the most kills of the rest second, the earlier player first on a tie.
    fn placings(&self, now: Instant) -> Vec<Placing> {
        let (team, winner) = self.winner();
        let won = |f: &Fighter| winner.map_or(f.team == team, |entity| f.entity == entity);
        let runner_up = (self.look.teams == 0)
            .then(|| {
                let rest = self.players.values().filter(|f| !won(f));
                rest.fold(None::<&Fighter>, |best, f| match best {
                    Some(best) if best.kills >= f.kills => Some(best),
                    _ => Some(f),
                })
            })
            .flatten()
            .map(|f| f.entity);
        let began = self.began.unwrap_or(now);
        let placing = |(&session, f): (&SessionId, &Fighter)| {
            let place = if won(f) {
                0
            } else if runner_up == Some(f.entity) {
                1
            } else {
                2
            };
            let from = f.since.max(began);
            Placing {
                session,
                account: f.account,
                team: self.look.teams > 0,
                won: won(f),
                place,
                first_blood: self.first_kill == Some(session),
                seconds: now.saturating_duration_since(from).as_secs() as i64,
            }
        };
        self.players.iter().map(placing).collect()
    }

    /// The winning team, and in a free-for-all its one player's entity: the most kills, the
    /// earlier player or lower team first on a tie (ours).
    fn winner(&self) -> (i64, Option<u64>) {
        if self.look.teams == 0 {
            let best = (self.players.values()).fold(None::<&Fighter>, |best, fighter| match best {
                Some(best) if best.kills >= fighter.kills => Some(best),
                _ => Some(fighter),
            });
            return best.map_or((LONE_TEAMS, None), |f| (f.team, Some(f.entity)));
        }
        let team =
            (self.teams.iter())
                .map(|team| team.id)
                .fold(None::<(i64, u32)>, |best, team| {
                    let kills = self.team_kills(team);
                    match best {
                        Some(best) if best.1 >= kills => Some(best),
                        _ => Some((team, kills)),
                    }
                });
        (team.map_or(0, |(team, _)| team), None)
    }
}

/// The teams of a match of the mode `look`: each player's own in a free-for-all, from
/// [`LONE_TEAMS`] in `data`'s lone colour, else the mode's from 0 in `data`'s colours.
fn teams_of(look: &PvpMode, data: &PvpData) -> Vec<Team> {
    if look.teams == 0 {
        (0..look.capacity)
            .map(|n| Team {
                id: LONE_TEAMS + i64::try_from(n).unwrap_or(0),
                colour: data.lone_colour,
            })
            .collect()
    } else {
        (data.colours.iter().take(look.teams).enumerate())
            .map(|(id, &colour)| Team {
                id: i64::try_from(id).unwrap_or(0),
                colour,
            })
            .collect()
    }
}

impl WorldHost {
    /// The match whose lobby the hub's portal leads to, the cell every host shares.
    fn open_match(&self) -> Option<OpenMatch> {
        self.pvp_open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The lobby of `world` no longer takes players through the hub's portal.
    fn close_portal_of(&self, world: WorldId) {
        let mut open = self.pvp_open.lock().unwrap_or_else(PoisonError::into_inner);
        if open.as_ref().is_some_and(|open| open.world == world) {
            *open = None;
        }
    }

    /// The PvP data, `None` without the dungeon archive.
    pub(super) fn pvp_data(&self) -> Option<PvpData> {
        self.minigames.as_ref().map(|m| m.data.pvp.clone())
    }

    /// How often a running timer syncs, a coin game's.
    fn sync_every(&self) -> Duration {
        let every = self.minigames.as_ref().map_or(1.0, |m| m.data.sync_every_s);
        Duration::from_secs_f64(every)
    }

    /// A world for one match of `setup`: its map read from the archive and stamped as a coin
    /// game's ([`WorldHost::serve_minigame`]), the lobby at its free-for-all spawn tags (else the
    /// team spawns, else on top of its centre), each team's side at its team's spawn tags (else
    /// the free-for-all's), the rides its rule tags allow, loaded with the game and scoreboard
    /// services and the mode's teams.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidConfig`] for a mode or a map trvd lacks, or a map that does not read;
    /// the registry's refusal to make the world.
    pub(crate) fn serve_pvp(
        &mut self,
        store: &mut Store,
        setup: MatchSetup,
    ) -> Result<HostedWorld, WorldError> {
        let Some(minigames) = self.minigames.clone() else {
            return Err(WorldError::InvalidConfig("no dungeon archive".to_owned()));
        };
        let data = &minigames.data.pvp;
        let look = (data.modes.get(&setup.mode).cloned())
            .ok_or_else(|| WorldError::InvalidConfig(format!("no PvP mode {}", setup.mode)))?;
        let file = (minigames.pvp_map(&setup.map))
            .ok_or_else(|| WorldError::InvalidConfig(format!("no PvP map {}", setup.map)))?;
        let limits = KitLimits::DEFAULT;
        let kit = load_poi(&file, &limits)
            .map_err(|error| WorldError::InvalidConfig(format!("{}: {error}", file.display())))?;
        let source = FilePieces::new(limits);
        let offset = minigame::fitted_offset(&kit, minigames.data.offset);
        let pads = Pads::poi(Arc::new(kit), offset, &source, minigame::stand_record)?;
        let room = &pads.rooms()[0];
        let at = |tag: u8| -> Vec<[f32; 3]> {
            room.tagged(tag)
                .into_iter()
                .map(minigame::spawn_at)
                .collect()
        };
        let team_spawns: Vec<Vec<[f32; 3]>> = minigame::TEAM_SPAWN_TAGS.map(at).to_vec();
        let mut spawns = at(SPAWN_TAG);
        if spawns.is_empty() {
            spawns = team_spawns.concat();
        }
        if spawns.is_empty() {
            spawns.push(centre_top(&pads, offset));
        }
        let barred = minigame::map_barred_rides(&pads);
        if !room.tagged(CLASS_RULE_TAG).is_empty() {
            warn!(
                map = setup.map,
                "a PvP map forces a class trvd cannot name; not played"
            );
        }
        let teams = teams_of(&look, data);
        let sides = (teams.iter().take(look.teams))
            .zip(&team_spawns)
            .map(|(team, at)| {
                let at = if at.is_empty() { &spawns } else { at };
                (team.id, at.clone())
            })
            .collect();
        let pads = pads.arriving_at(spawns[0]);
        let id = self
            .registry
            .open_pads(store, pads, LABEL, WorldKind::Minigame)?;
        let hosted = self.hosted(store, id)?;
        let (game_service, board) = (
            self.registry.next_entity_id().0,
            self.registry.next_entity_id().0,
        );
        let path = format!("poi/{}", setup.map.to_ascii_lowercase());
        let times = [
            data.countdown_s as f32,
            setup.play_s as f32,
            data.lobby_s as f32,
            data.exit_s as f32,
        ];
        let mut services = wire::game_service(game_service, &path, times)
            .and_then(|service| {
                let board = wire::scoreboard_service(board, &look.scenario, wire::PVP_BOARD)?;
                Ok(vec![service, board])
            })
            .map_err(|error| WorldError::InvalidContent(error.to_string()))?;
        if self.entry.service_holding(wire::TEAMS_COMPONENT).is_none() {
            let held = wire::teams_service(self.registry.next_entity_id().0, &teams);
            services.extend(held.inspect_err(|e| error!(%e, "no teams for a PvP match")));
        }
        info!(world = %id, mode = setup.mode, map = setup.map, spawns = spawns.len(), barred, "a PvP match's world is made");
        let entry = GameMap {
            path,
            pvp: Some([look.scenario.clone(), look.name.clone()]),
            teams: teams.clone(),
        };
        let made = Match {
            barred,
            game_service,
            board,
            ..Match::lobby(setup, look, teams, spawns, sides)
        };
        self.matches.insert(id, made);
        Ok(HostedWorld {
            services,
            map: Some(entry),
            ..hosted
        })
    }

    /// A seat in the match of `world` for `account`'s player on its way in through the hub's
    /// portal, held for `hold`, while its lobby has one; whether it was given. A promise not kept
    /// is given back, and an account's new one takes the place of its old. `mates`, its PvP team
    /// mates, pick its side ([`Match::team_for_next`]).
    pub(crate) fn pvp_seat(
        &mut self,
        world: WorldId,
        account: AccountId,
        mates: Vec<AccountId>,
        hold: Duration,
    ) -> bool {
        let Some(game) = self.matches.get_mut(&world) else {
            return false;
        };
        let now = Instant::now();
        (game.promised).retain(|holder, (due, _)| *holder != account && *due > now);
        let open = game.open();
        if open {
            game.promised.insert(account, (now + hold, mates));
        }
        open
    }

    /// `session`'s player is in a match's world (its client loaded it, or a puppet joined): its
    /// team and row, the PvP stat ranges, the death effects off, the rides the map bars, at a
    /// lobby spawn with the lobby's line; at its side's spawn with its team when the match has
    /// begun. The first arrival starts the lobby; a full lobby ends now.
    pub(super) fn pvp_joined(&mut self, session: SessionId) {
        let world = self.registry.world_of(session);
        let Some(world) = world.filter(|world| self.matches.contains_key(world)) else {
            return;
        };
        let Some(data) = self.pvp_data() else {
            return;
        };
        let now = Instant::now();
        let clock = self.clock_at(world, now);
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, inbox) = (member.account, member.inbox.clone());
        let Some((entity, name)) = self.shown_owner(account) else {
            return;
        };
        let Some(game) = self.matches.get_mut(&world) else {
            return;
        };
        if game.players.contains_key(&session) {
            return;
        }
        // The players before it, whose rows its scoreboard lacks (its entry held none).
        let others: Vec<Fighter> = game.players.values().cloned().collect();
        let mates = (game.promised.remove(&account)).map_or_else(Vec::new, |(_, mates)| mates);
        let team = game.team_for_next(&mates);
        let starts = *game
            .starts
            .get_or_insert(now + Duration::from_secs_f64(data.lobby_s));
        game.next_waiting
            .get_or_insert(now + Duration::from_secs_f64(data.waiting_every_s));
        let fighter = Fighter {
            entity,
            account,
            team,
            kills: 0,
            deaths: 0,
            since: now,
        };
        game.players.insert(session, fighter);
        game.arrivals += 1;
        if game.state == State::Lobby && game.players.len() >= game.look.capacity {
            game.starts = Some(now.min(starts));
        }
        let began = !matches!(
            game.state,
            State::Lobby | State::Closed | State::Prepare | State::Ready
        );
        let side = game.side(team);
        let spawn = if began {
            side.spawns[game.arrivals % side.spawns.len()]
        } else {
            game.spawns[game.arrivals % game.spawns.len()]
        };
        let (board, barred, state) = (game.board, game.barred, game.state);
        let short = game.look.capacity.saturating_sub(game.players.len());
        let starts_clock = clock
            + game
                .starts
                .map_or(0.0, |at| (at - now.min(at)).as_secs_f64());
        let key = wire::row_key(account.0);
        let row = Row::joined(entity, key, &name, clock)
            .with(1, Val::I64(team))
            .with(KILLS_FIELD, Val::Int(0))
            .with(DEATHS_FIELD, Val::Int(0))
            .with(SCORE_FIELD, Val::Int(0));
        let mut all = vec![wire::dying_vfx(entity, began)];
        match Board::default().insert(key, row).update(board) {
            Ok(update) => all.extend(update),
            Err(error) => error!(%error, "a PvP match's row could not be built"),
        }
        let mut own = vec![
            wire::hide_flag_scores(board),
            wire::stat_ranges(entity, wire::PVP_RANGES),
            wire::death_ui(entity, began),
            protocol::no_ride_update(entity, barred),
            protocol::teleport_to(entity, spawn),
        ];
        own.extend(wire::in_match(entity, true).ok());
        if state == State::Lobby {
            own.push(wire::waiting(entity, short, starts_clock));
        }
        if began {
            all.extend(wire::team_change(entity, team).ok());
            if !others.iter().any(|other| other.team == team) {
                all.extend(Board::default().team(team).update(board).ok().flatten());
            }
            if let Err(error) = self.registry.set_side(session, Some(side)) {
                debug!(session = %session, %error, "no side for a late player");
            }
        }
        own.extend(self.rows_for_newcomer(&others, began, board));
        inbox.bar_rides(barred);
        self.deliver_frame(session, own, Delivery::Reliable);
        self.registry.set_stat_rescaler(session, wire::PVP_RANGES);
        self.send_burst(session, spawn);
        self.tell_match(world, &all);
        debug!(session = %session, world = %world, team, "a player is in a PvP match");
    }

    /// The scoreboard as it stands of the players `others`, for a newcomer's: their rows with
    /// their kills and deaths and, once the match `began`, their teams with their kills.
    fn rows_for_newcomer(&self, others: &[Fighter], began: bool, board: u64) -> Option<RawMessage> {
        let mut caught_up = Board::default();
        let mut teams: BTreeMap<i64, i64> = BTreeMap::new();
        for other in others {
            let Some((_, name)) = self.shown_owner(other.account) else {
                continue;
            };
            let row = Row::joined(other.entity, other.key(), &name, 0.0)
                .with(1, Val::I64(other.team))
                .with(KILLS_FIELD, Val::Int(other.kills.into()))
                .with(DEATHS_FIELD, Val::Int(other.deaths.into()))
                .with(SCORE_FIELD, Val::Int(other.kills.into()));
            caught_up = caught_up.insert(other.key(), row);
            *teams.entry(other.team).or_default() += i64::from(other.kills);
        }
        if began {
            for (team, kills) in teams {
                caught_up = caught_up.team(team).team_score(team, kills);
            }
        }
        caught_up.update(board).ok().flatten()
    }

    /// `session`'s player leaves its match: its row stays, out of the game (f3 false), and a
    /// match left with fewer than `min_players` ends.
    pub(super) fn pvp_left(&mut self, session: SessionId) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let Some(min_players) = self.pvp_data().map(|data| data.min_players) else {
            return;
        };
        let Some(game) = self.matches.get_mut(&world) else {
            return;
        };
        let Some(fighter) = game.players.remove(&session) else {
            return;
        };
        let (board, playing) = (game.board, game.state == State::Playing);
        let short = game.players.len() < min_players;
        let _ = self.registry.set_side(session, None);
        let row = Row::default().with(3, Val::Bool(false));
        match Board::default().patch(fighter.key(), row).update(board) {
            Ok(Some(update)) => self.tell_match(world, &[update]),
            Ok(None) => {}
            Err(error) => error!(%error, "a PvP match's leaver could not be shown"),
        }
        if playing && short {
            info!(world = %world, "a PvP match ends: too few players are left");
            self.end_match(world, Instant::now());
        }
    }

    /// The player of `session` died, `killer` dealing the hit: in a match that plays, its death
    /// and its killer's kill counted, the scoreboard told, and the match ended once the killer
    /// (each for itself) or its team reaches the kills.
    pub(super) fn pvp_died(&mut self, session: SessionId, killer: EntityId) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        if !self.matches.contains_key(&world) {
            return;
        }
        let hitter = self.registry.hitter_of(world, killer).0;
        let Some(game) = self.matches.get_mut(&world) else {
            return;
        };
        if game.state != State::Playing {
            return;
        }
        let Some(victim) = game.players.get_mut(&session) else {
            return;
        };
        victim.deaths += 1;
        let (dead, deaths) = (victim.entity, victim.deaths);
        let team_match = game.look.teams > 0;
        let mut board = Board::default().patch(
            victim.key(),
            Row::default().with(DEATHS_FIELD, Val::Int(deaths.into())),
        );
        // A fall's, a mob's or its own hit counts no kill (ours).
        let scorer =
            (game.players.iter_mut()).find(|(_, f)| f.entity == hitter && f.entity != dead);
        let mut won = false;
        let mut killer_session = None;
        if let Some((&scorer_session, scorer)) = scorer {
            killer_session = Some(scorer_session);
            game.first_kill.get_or_insert(scorer_session);
            scorer.kills += 1;
            let (entity, key, team, kills) =
                (scorer.entity, scorer.key(), scorer.team, scorer.kills);
            let row = Row::default()
                .with(KILLS_FIELD, Val::Int(kills.into()))
                .with(SCORE_FIELD, Val::Int(kills.into()));
            let team_kills = game.team_kills(team);
            board = board.patch(key, row).team_score(team, team_kills.into());
            let reached = if game.look.teams == 0 {
                kills
            } else {
                team_kills
            };
            won = reached >= game.setup.kills;
            debug!(world = %world, killer = entity, dead, kills, team_kills, "a PvP kill");
        }
        match board.update(game.board) {
            Ok(Some(update)) => self.tell_match(world, &[update]),
            Ok(None) => {}
            Err(error) => error!(%error, "a PvP match's kill could not be shown"),
        }
        self.count_pvp(session, PvpCount::Death, 1, team_match);
        if let Some(killer) = killer_session {
            self.count_pvp(killer, PvpCount::Kill, 1, team_match);
        }
        if won {
            info!(world = %world, "a PvP match is won on its kills");
            self.end_match(world, Instant::now());
        }
    }

    /// `session`'s player saw `victim` take `amount` from `attacker`: when that hit was its own on
    /// another player of its match while it plays, it counts as its PvP damage.
    pub(super) fn pvp_hurt(
        &mut self,
        session: SessionId,
        (victim, attacker): (EntityId, EntityId),
        amount: f64,
    ) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let Some(game) = self.matches.get(&world) else {
            return;
        };
        let own = game.players.get(&session).map(|f| f.entity);
        let hitter = self.registry.hitter_of(world, attacker).0;
        let hurt = (game.players.values()).any(|f| f.entity == victim.0 && Some(f.entity) != own);
        if game.state == State::Playing && own == Some(hitter) && hurt {
            let team_match = game.look.teams > 0;
            let amount = amount.round() as i64;
            self.count_pvp(session, PvpCount::Damage, amount, team_match);
        }
    }

    /// Queues `frame` for every player of the match of `world`.
    fn tell_match(&mut self, world: WorldId, frame: &[RawMessage]) {
        if frame.is_empty() {
            return;
        }
        let Some(game) = self.matches.get(&world) else {
            return;
        };
        let sessions: Vec<SessionId> = game.players.keys().copied().collect();
        for session in sessions {
            self.deliver_frame(session, frame.to_vec(), Delivery::Reliable);
        }
    }

    /// The conveyance kinds the match or coin game of `world` bars, a bit each, or its delve's
    /// (`delves::rules`); none elsewhere.
    pub(super) fn barred_rides(&self, world: WorldId) -> u8 {
        let game = self.games.get(&world).map(|game| game.barred);
        game.or_else(|| self.matches.get(&world).map(|game| game.barred))
            .unwrap_or_else(|| self.delve_barred_rides(world))
    }

    /// Whether a match here has started its lobby's clock and has beats left.
    pub(super) fn matches_running(&self) -> bool {
        (self.matches.values()).any(|game| game.starts.is_some() && game.next != Beat::Done)
    }

    /// The hub's portal and each match here, at `now` (module docs); the players of a match that
    /// ended paid.
    pub(super) fn follow_matches(&mut self, store: &mut Store, now: Instant) {
        self.follow_pvp_portal(store);
        let worlds: Vec<WorldId> = self.matches.keys().copied().collect();
        for world in worlds {
            self.follow_match(world, now);
            let placings =
                (self.matches.get_mut(&world)).map(|game| std::mem::take(&mut game.placings));
            for placing in placings.unwrap_or_default() {
                self.pay_placing(store, &placing, now);
            }
        }
    }

    /// The hub here stands the portal of the match whose lobby takes players, and only that.
    fn follow_pvp_portal(&mut self, store: &mut Store) {
        let Some(minigames) = self.minigames.clone() else {
            return;
        };
        let hub = self.registry.hub();
        let Some(hub) = hub.filter(|&hub| self.registry.instance(hub).is_some()) else {
            return;
        };
        let wanted = self.open_match().map(|open| open.portal);
        if self.pvp_portal.as_ref() == Some(&wanted) {
            return;
        }
        let data = &minigames.data.pvp;
        let is_portal =
            |path: &str| (data.modes.values()).any(|mode| mode.portal.eq_ignore_ascii_case(path));
        let mut events = self.registry.take_objects(store, hub, is_portal);
        if let Some(portal) = &wanted {
            let spec = ObjectSpec {
                path: portal.clone(),
                cell: self.on_ground(hub, data.portal_at),
                rotation: 0,
            };
            events.extend(self.registry.stand_object(store, hub, &spec));
            info!(portal, "the hub stands a PvP match's portal");
        }
        self.route(events, None);
        self.pvp_portal = Some(wanted);
    }

    /// The match the placed object shown as `subject` in `session`'s player's hub leads to: the
    /// open match's portal, for a player of the data's TRV mastery (FACT: the portals' 0x1DE
    /// asks for `MetaLevel` 10).
    pub(super) fn pvp_portal_use(&self, session: SessionId, subject: i64) -> Option<WorldId> {
        let data = self.pvp_data()?;
        let subject = u64::try_from(subject).ok()?;
        let world = self.registry.world_of(session)?;
        if self.registry.hub() != Some(world) {
            return None;
        }
        let open = self.open_match()?;
        let instance = self.registry.instance(world)?;
        let portal = (instance.objects()).any(|object| {
            object.entity.map(|entity| entity.0) == Some(subject)
                && object.path.eq_ignore_ascii_case(&open.portal)
        });
        let mastery = (self.members.get(&session)).map_or(0, |member| member.mastery.level);
        (portal && mastery >= data.mastery).then_some(open.world)
    }

    /// The match of `world` at `now`: the lobby's wait, its line and the timer's sync, then each
    /// beat due.
    fn follow_match(&mut self, world: WorldId, now: Instant) {
        let Some(data) = self.pvp_data() else {
            return;
        };
        let clock = self.clock_at(world, now);
        let sync_every = self.sync_every();
        let Some(game) = self.matches.get_mut(&world) else {
            return;
        };
        let Some(mut starts) = game.starts else {
            return;
        };
        // The lobby waits on for its players (ours).
        if game.state == State::Lobby && now >= starts && game.players.len() < data.min_players {
            starts = now + Duration::from_secs_f64(data.waiting_every_s);
            game.starts = Some(starts);
        }
        let mut lines: Vec<(SessionId, RawMessage)> = Vec::new();
        if game.state == State::Lobby && game.next_waiting.is_some_and(|at| at <= now) {
            game.next_waiting = Some(now + Duration::from_secs_f64(data.waiting_every_s));
            let short = game.look.capacity.saturating_sub(game.players.len());
            let starts_clock = clock + starts.saturating_duration_since(now).as_secs_f64();
            lines.extend(
                (game.players.iter())
                    .map(|(&s, fighter)| (s, wire::waiting(fighter.entity, short, starts_clock))),
            );
        }
        if game.state == State::Playing && game.next_sync.is_some_and(|at| at <= now) {
            game.next_sync = Some(now + sync_every);
            let sync = wire::sync_timer(game.board, clock);
            lines.extend(game.players.keys().map(|&s| (s, sync.clone())));
        }
        for (session, line) in lines {
            self.deliver_frame(session, vec![line], Delivery::Reliable);
        }
        loop {
            let Some(game) = self.matches.get_mut(&world) else {
                return;
            };
            let beat = game.next;
            let due = match beat.after(&data, game.setup.play_s) {
                Some(after) => Some(starts + Duration::from_secs_f64(after)),
                None if beat == Beat::Home => game.home,
                None => None,
            };
            let Some(due) = due.filter(|&due| now >= due) else {
                return;
            };
            game.next = beat.next(&data);
            self.match_beat(world, beat, &data, now, due);
        }
    }

    /// The beat `beat` of the match of `world`, due at `due` (module docs).
    fn match_beat(
        &mut self,
        world: WorldId,
        beat: Beat,
        data: &PvpData,
        now: Instant,
        due: Instant,
    ) {
        let clock = self.clock_at(world, now);
        let sync_every = self.sync_every();
        let Some(game) = self.matches.get_mut(&world) else {
            return;
        };
        let fighters: Vec<(SessionId, Fighter)> = (game.players.iter())
            .map(|(&session, fighter)| (session, fighter.clone()))
            .collect();
        let (service, board) = (game.game_service, game.board);
        let state = |state: State| wire::game_state(service, state).ok();
        let mut all = Vec::new();
        let mut own: Vec<(SessionId, RawMessage)> = Vec::new();
        let mut sent: Vec<(SessionId, [f32; 3])> = Vec::new();
        let mut sides: Vec<(SessionId, Side)> = Vec::new();
        match beat {
            Beat::Close => {
                game.state = State::Closed;
                all.extend(state(State::Closed));
                for (session, f) in &fighters {
                    all.push(wire::dying_vfx(f.entity, false));
                    own.push((*session, wire::death_ui(f.entity, false)));
                }
                self.close_portal_of(world);
            }
            Beat::Prepare => {
                game.state = State::Prepare;
                all.extend(state(State::Prepare));
                for (session, f) in &fighters {
                    own.push((*session, wire::reset_particles(f.entity)));
                    own.push((*session, wire::announce_prepare(f.entity)));
                    own.push((*session, wire::send_info(f.entity, &game.look.info)));
                }
            }
            Beat::Spawn => {
                game.state = State::Spawned;
                all.extend(state(State::Ready));
                all.extend(state(State::Spawned));
                let mut teamed = Board::default();
                let mut placed: BTreeMap<i64, usize> = BTreeMap::new();
                for (session, f) in &fighters {
                    if !placed.contains_key(&f.team) {
                        teamed = teamed.team(f.team);
                    }
                    let nth = placed.entry(f.team).or_default();
                    let side = game.side(f.team);
                    let spawn = side.spawns[*nth % side.spawns.len()];
                    *nth += 1;
                    teamed = teamed.patch(f.key(), Row::default().with(1, Val::I64(f.team)));
                    all.extend(wire::team_change(f.entity, f.team).ok());
                    all.push(wire::player_spawned(f.entity));
                    all.push(wire::dying_vfx(f.entity, true));
                    own.push((*session, wire::death_ui(f.entity, true)));
                    own.push((*session, protocol::teleport_to(f.entity, spawn)));
                    own.push((*session, wire::update_countdown(f.entity, data.countdown_s)));
                    sent.push((*session, spawn));
                    sides.push((*session, side));
                }
                all.extend(teamed.update(board).ok().flatten());
            }
            Beat::Count(n) => {
                own.extend(
                    (fighters.iter()).map(|(s, f)| (*s, wire::update_countdown(f.entity, n))),
                );
            }
            Beat::Begin => {
                game.state = State::Playing;
                game.next_sync = Some(now + sync_every);
                all.extend(state(State::Playing));
                all.extend(fighters.iter().map(|(_, f)| wire::begin_game(f.entity)));
                let begun = (fighters.iter()).fold(Board::default(), |board, (_, f)| {
                    board.patch(f.key(), Row::default().with(13, Val::F64(clock)))
                });
                let ends = clock + game.setup.play_s;
                all.extend(begun.timer(Some(ends)).update(board).ok().flatten());
                all.push(wire::sync_timer(board, clock));
                self.registry.hold_pvp(world, true);
                game.began = Some(now);
                info!(world = %world, players = fighters.len(), "a PvP match begins");
            }
            Beat::Warn => {
                own.extend((fighters.iter()).map(|(s, f)| (*s, wire::time_warning(f.entity))));
            }
            Beat::End => return self.end_match(world, due),
            Beat::Home => {
                for (session, _) in &fighters {
                    self.take_trip(*session, crate::travel::Destination::Hub);
                }
                return;
            }
            Beat::Done => return,
        }
        for (session, side) in sides {
            if let Err(error) = self.registry.set_side(session, Some(side)) {
                debug!(session = %session, %error, "no side for a PvP player");
            }
        }
        self.tell_match(world, &all);
        for (session, message) in own {
            self.deliver_frame(session, vec![message], Delivery::Reliable);
        }
        for (session, spawn) in sent {
            self.send_burst(session, spawn);
        }
    }

    /// The end of the match of `world` at `now`: PvP off, [7], the victory, the death effects off
    /// and the scoreboard's end; the way home `exit_s` later.
    fn end_match(&mut self, world: WorldId, now: Instant) {
        let Some(exit_s) = self.pvp_data().map(|data| data.exit_s) else {
            return;
        };
        let clock = self.clock_at(world, now);
        let Some(game) = self.matches.get_mut(&world) else {
            return;
        };
        if game.state == State::Over {
            return;
        }
        let played = game.state == State::Playing;
        game.state = State::Over;
        game.next = Beat::Home;
        game.home = Some(now + Duration::from_secs_f64(exit_s));
        // Only a match that played pays (ours: a lobby or countdown left is no match).
        if played {
            game.placings = game.placings(now);
        }
        let (team, winner) = game.winner();
        let mut frame: Vec<RawMessage> = wire::game_state(game.game_service, State::Over)
            .ok()
            .into_iter()
            .collect();
        let mut ended = Board::default().timer(None).over(team);
        for fighter in game.players.values() {
            frame.push(match winner {
                Some(winner) => wire::individual_victory(fighter.entity, winner),
                None => wire::team_victory(fighter.entity, team),
            });
            frame.push(wire::dying_vfx(fighter.entity, false));
            let row = Row::default()
                .with(14, Val::F64(clock))
                .with(21, Val::Bool(true));
            ended = ended.patch(fighter.key(), row);
        }
        match ended.update(game.board) {
            Ok(update) => frame.extend(update),
            Err(error) => error!(%error, "a PvP match's end could not be built"),
        }
        self.registry.hold_pvp(world, false);
        self.close_portal_of(world);
        info!(world = %world, team, "a PvP match ends");
        self.tell_match(world, &frame);
    }

    /// The opened matches' worlds whose lobby has had no player yet and is younger than the
    /// data's `open_s` at `now`: kept from their idle end.
    pub(super) fn keep_open_lobbies(&mut self, now: Instant) {
        let Some(open_s) = self.pvp_data().map(|data| data.open_s) else {
            return;
        };
        let open = Duration::from_secs_f64(open_s);
        let waiting: Vec<WorldId> = (self.matches.iter())
            .filter(|(_, game)| game.state == State::Lobby && game.players.is_empty())
            .filter(|(_, game)| now.saturating_duration_since(game.opened) < open)
            .map(|(&world, _)| world)
            .collect();
        for world in waiting {
            self.registry.keep_run(world);
        }
    }

    /// The match of `world`, ended with its world, is gone.
    pub(super) fn forget_match(&mut self, world: WorldId) {
        if self.matches.remove(&world).is_some() {
            self.close_portal_of(world);
        }
    }

    /// The match of `world` as `pvp.show` reports it; `None` for another world.
    pub(crate) fn pvp_report(&self, world: WorldId) -> Option<PvpReport> {
        let game = self.matches.get(&world)?;
        let players = (game.players.values())
            .map(|fighter| PvpPlayer {
                account: crate::admin::admin_account(fighter.account),
                team: fighter.team,
                kills: fighter.kills,
                deaths: fighter.deaths,
            })
            .collect();
        Some(PvpReport {
            world: crate::admin::admin_world(world),
            mode: game.setup.mode.clone(),
            map: game.setup.map.clone(),
            phase: game.phase().to_owned(),
            kills: game.setup.kills,
            seconds: game.setup.play_s as u32,
            players,
        })
    }

    /// Whether `world` holds a PvP match (a coin game's world is of the same kind).
    pub(crate) fn holds_match(&self, world: WorldId) -> bool {
        self.matches.contains_key(&world)
    }

    /// A match of the mode `mode` with room for `capacity` in `world`, its lobby waiting, every
    /// spawn at `at`: a test's, with no map read.
    #[cfg(test)]
    pub(crate) fn open_test_match(
        &mut self,
        world: WorldId,
        mode: &str,
        capacity: usize,
        at: [f32; 3],
    ) {
        let Some(data) = self.pvp_data() else {
            return;
        };
        let look = PvpMode {
            capacity,
            ..data.modes[mode].clone()
        };
        let setup = MatchSetup {
            mode: mode.to_owned(),
            map: data.map.clone(),
            kills: look.kills,
            play_s: data.play_s,
        };
        let teams = teams_of(&look, &data);
        let sides = (teams.iter().take(look.teams))
            .map(|team| (team.id, vec![at]))
            .collect();
        let made = Match::lobby(setup, look, teams, vec![at], sides);
        self.matches.insert(world, made);
    }

    /// The team of `session`'s player in the match of its world.
    #[cfg(test)]
    pub(crate) fn pvp_team(&self, session: SessionId) -> Option<i64> {
        let game = self.matches.get(&self.registry.world_of(session)?)?;
        game.players.get(&session).map(|fighter| fighter.team)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::content::MinigamesData;

    /// A match's course from its lobby's end, by the built-in data: the countdown's numbers a
    /// second apart after the spawn, "BEGIN!" after the last, the warning before the end, and the
    /// way home after the end whenever it came.
    #[test]
    fn a_matchs_beats_follow_the_data() {
        let data = &MinigamesData::builtin().pvp;
        let mut beats = vec![Beat::Close];
        while *beats.last().unwrap() != Beat::Done {
            beats.push(beats.last().unwrap().next(data));
        }
        let want = [
            Beat::Close,
            Beat::Prepare,
            Beat::Spawn,
            Beat::Count(2),
            Beat::Count(1),
            Beat::Begin,
            Beat::Warn,
            Beat::End,
            Beat::Home,
            Beat::Done,
        ];
        assert_eq!(beats, want);
        let at = |beat: Beat| beat.after(data, 120.0).unwrap();
        assert_eq!(at(Beat::Begin) - at(Beat::Count(1)), 1.0);
        assert_eq!(at(Beat::End) - at(Beat::Begin), 120.0);
        assert_eq!(at(Beat::End) - at(Beat::Warn), data.warning_s);
        assert_eq!(Beat::Home.after(data, 120.0), None);
    }
}
