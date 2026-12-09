//! The coin games of the hourly challenge (data/minigames.yaml; docs/flows.md section on the
//! hourly challenge).
//!
//! While the run on in the hub is a coin game trvd plays, the hub stands the game's portal
//! (OBSERVED: absent before and after, at the hub's spawn while it runs) and takes it away after
//! ([`WorldHost::follow_minigame_portal`]). Its use takes the player to a game's world
//! (`crate::travel`'s `Destination::Minigame`): a world of kind 14 made per game on its own
//! thread, the challenge's POI map of the dungeon archive stamped unturned at data's `offset`
//! ([`WorldHost::serve_minigame`]), with its game and scoreboard services.
//!
//! A game runs on the world's own clock, from its first player's arrival (OBSERVED, the captured
//! FountainIsland game; the service's state in brackets): the lobby [0] takes players for
//! `lobby_s`, each told every `waiting_every_s` how many more it waits for and when it starts;
//! then [1], "GET READY" [2], the coins counted [3], the players at the map's spawn tags with
//! their team and the countdown [4], "BEGIN!" [5] and `play_s` of play with its timer, a warning
//! `warning_s` before the end, and the end [7]: the victory, the scoreboard's end and each
//! player's levels paid at once. The players still there `exit_s` later go back to the hub; the
//! world goes `linger_s` after its last player left ([`WorldHost::end_idle_minigames`]).
//! Left out, as no coin is lost for it: the players' deaths at the lobby's end and the game's,
//! the start's stun and spawn protection, `SendInfo`'s two lines, the distance and time fields of
//! the rows and the rules and arena services (`minigame_rules_pickup`, `minigame_arena_pickup`,
//! new in 103-473 and unread).
//!
//! A coin goes to a player whose feet come within data's `reach` of its cell between two of its
//! movement updates while the game plays ([`libretrv_world::minigame::touches`]): once per player,
//! never back (OBSERVED: 117 pickups over 94 cells, 23 taken by both players). Its cell's new
//! block entity goes to every player of the world (the coin goes for its taker alone) and stays
//! in the world, so every column sent after carries it
//! ([`libretrv_world::Registry::set_body`]): a client drops the columns past its draw distance
//! and is sent them again as its player comes back. Its points go to the taker's row and the
//! team's score.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_content::dungeon::{KitLimits, load_poi};
use libretrv_store::{AccountId, Store, WorldId, WorldKind};
use libretrv_world::dungeons::FilePieces;
use libretrv_world::minigame::{self, Coin, SPAWN_TAG};
use libretrv_world::pads::Pads;
use libretrv_world::{BlockPos, EntityId, ObjectSpec, SessionId, WorldError};
use tracing::{debug, error, info, warn};

use super::{Delivery, HostedWorld, WorldHost};
use crate::protocol;
use crate::protocol::minigames::{self as wire, Board, GAME_TEAM, Row, State};
use crate::world::build::chunk_cell;
use crate::world::content::{Minigames, MinigamesData, Run, levels_reached};

/// The label of a coin game's world, its name's stem (ours).
const LABEL: &str = "minigame";

/// The longest move of one movement update swept for coins (ours: a longer one is a teleport or a
/// fall, which takes only the coins where it ends).
const LONGEST_SWEEP: f32 = 8.0;

/// How far the hub's portal rises over or sinks under its data's cell to stand on the ground there
/// (ours).
const PORTAL_RISE: i32 = 8;

/// A coin game's player.
#[derive(Debug, Clone)]
struct Player {
    entity: u64,
    /// Its scoreboard row's key ([`wire::row_key`]).
    key: u64,
    score: i64,
    counts: BTreeMap<u32, i64>,
    /// Where its last movement update had it, `None` until one after its spawn.
    last: Option<[f32; 3]>,
    /// When the server brings it back from its death ([`WorldHost::minigame_died`]).
    respawns: Option<Instant>,
}

/// What comes next in a game's course, after its lobby (module docs).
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
    /// Seconds from the lobby's end to this beat by `data`.
    fn after(self, data: &MinigamesData) -> f64 {
        let begins = data.begins_s();
        match self {
            Self::Close => 0.0,
            Self::Prepare => data.announce_s,
            Self::Spawn => data.spawn_s,
            Self::Count(n) => data.spawn_s + f64::from(data.countdown_s.saturating_sub(n)),
            Self::Begin => begins,
            Self::Warn => begins + data.play_s - data.warning_s,
            Self::End => begins + data.play_s,
            Self::Home => begins + data.play_s + data.exit_s,
            Self::Done => f64::INFINITY,
        }
    }

    /// The beat after this one.
    fn next(self, data: &MinigamesData) -> Self {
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

/// One coin game, its world's.
#[derive(Debug)]
pub(super) struct Game {
    run: Run,
    thresholds: Vec<f32>,
    coins: Vec<Coin>,
    /// Who took each coin, by its index, the takers' entities.
    takers: Vec<Vec<EntityId>>,
    spawns: Vec<[f32; 3]>,
    /// The conveyance kinds its map bars, a bit each ([`minigame::map_barred_rides`]).
    pub(super) barred: u8,
    game_service: u64,
    board: u64,
    state: State,
    /// The lobby's end, set at the first arrival.
    starts: Option<Instant>,
    next: Beat,
    next_waiting: Option<Instant>,
    next_sync: Option<Instant>,
    /// The seats promised to accounts on their way in, each until its world login is due.
    promised: BTreeMap<AccountId, Instant>,
    players: BTreeMap<SessionId, Player>,
}

impl Game {
    /// A game of `run` in its lobby, no one in it yet.
    fn new(run: Run, thresholds: Vec<f32>, coins: Vec<Coin>, spawns: Vec<[f32; 3]>) -> Self {
        Self {
            run,
            thresholds,
            takers: vec![Vec::new(); coins.len()],
            coins,
            spawns,
            barred: minigame::ALL_RIDES,
            game_service: 0,
            board: 0,
            state: State::Lobby,
            starts: None,
            next: Beat::Close,
            next_waiting: None,
            next_sync: None,
            promised: BTreeMap::new(),
            players: BTreeMap::new(),
        }
    }

    /// Whether it takes another player: in its lobby, with a seat left, and more than its
    /// countdown's length before the lobby ends (ours: a player arriving after would miss it).
    fn open(&self, data: &MinigamesData, now: Instant) -> bool {
        let soon = Duration::from_secs(u64::from(data.countdown_s));
        self.state == State::Lobby
            && self.promised.len() + self.players.len() < data.capacity
            && self.starts.is_none_or(|starts| now + soon < starts)
    }

    /// A seat for `account` on its way in until `until`, while the game takes one at `now`
    /// ([`Game::open`]); whether it holds one. A promise not kept by `now` is given back, and an
    /// account's new promise takes the place of its old one.
    fn promise(
        &mut self,
        account: AccountId,
        data: &MinigamesData,
        now: Instant,
        until: Instant,
    ) -> bool {
        self.promised
            .retain(|holder, due| *holder != account && *due > now);
        let open = self.open(data, now);
        if open {
            self.promised.insert(account, until);
        }
        open
    }

    fn team_score(&self) -> i64 {
        self.players.values().map(|player| player.score).sum()
    }
}

impl WorldHost {
    /// Plays the coin games `minigames`, `None` without the dungeon archive.
    pub(crate) fn set_minigames(&mut self, minigames: Option<Arc<Minigames>>) {
        self.minigames = minigames;
    }

    /// A world for one game of the coin game `key` for the run `run`: its map read from the archive
    /// ([`load_poi`]) and stamped at data's `offset`, lower for a map too tall to stand there
    /// ([`minigame::fitted_offset`], [`Pads::poi`]), its players appearing at its
    /// first spawn tag, else on top of its centre (ours: two maps have no spawn tag), loaded with
    /// its game and scoreboard services.
    ///
    /// # Errors
    ///
    /// [`WorldError::InvalidConfig`] for a key trvd does not play or a map that does not read;
    /// the registry's refusal to make the world.
    pub(crate) fn serve_minigame(
        &mut self,
        store: &mut Store,
        key: &str,
        run: Run,
    ) -> Result<HostedWorld, WorldError> {
        let minigames = self.minigames.clone();
        let game = minigames.as_ref().and_then(|minigames| minigames.game(key));
        let (Some(minigames), Some(game)) = (minigames.as_ref(), game) else {
            return Err(WorldError::InvalidConfig(format!("no coin game {key}")));
        };
        let data = &minigames.data;
        let limits = KitLimits::DEFAULT;
        let kit = load_poi(&game.file, &limits).map_err(|error| {
            WorldError::InvalidConfig(format!("{}: {error}", game.file.display()))
        })?;
        let source = FilePieces::new(limits);
        let offset = minigame::fitted_offset(&kit, data.offset);
        if offset != data.offset {
            info!(
                key = game.key,
                ?offset,
                "a coin game's map stands lower to fit the column"
            );
        }
        let pads = Pads::poi(Arc::new(kit), offset, &source, minigame::stand_record)?;
        let mut spawns: Vec<[f32; 3]> = (pads.rooms()[0].tagged(SPAWN_TAG).into_iter())
            .map(minigame::spawn_at)
            .collect();
        if spawns.is_empty() {
            spawns.push(centre_top(&pads, offset));
        }
        let barred = minigame::map_barred_rides(&pads);
        let pads = pads.arriving_at(spawns[0]);
        let coins = minigame::coins(&pads);
        let id = self
            .registry
            .open_pads(store, pads, LABEL, WorldKind::Minigame)?;
        let hosted = self.hosted(store, id)?;
        let (game_service, board) = (
            self.registry.next_entity_id().0,
            self.registry.next_entity_id().0,
        );
        let times = [
            data.countdown_s as f32,
            data.play_s as f32,
            data.lobby_s as f32,
            data.exit_s as f32,
        ];
        let mut services = wire::game_service(game_service, &game.map, times)
            .and_then(|service| {
                let board = wire::scoreboard_service(board, &game.key, wire::COIN_BOARD)?;
                Ok(vec![service, board])
            })
            .map_err(|error| WorldError::InvalidContent(error.to_string()))?;
        if self.entry.service_holding(wire::TEAMS_COMPONENT).is_none() {
            let teams = wire::teams_service(self.registry.next_entity_id().0, &wire::COIN_TEAMS);
            services.extend(teams.inspect_err(|e| error!(%e, "no team for a coin game")));
        }
        info!(world = %id, key = game.key, coins = coins.len(), spawns = spawns.len(), "a coin game's world is made");
        let made = Game {
            game_service,
            board,
            barred,
            ..Game::new(run, game.thresholds.clone(), coins, spawns)
        };
        self.games.insert(id, made);
        Ok(HostedWorld {
            services,
            map: Some(super::GameMap {
                path: game.map.clone(),
                pvp: None,
                teams: wire::COIN_TEAMS.to_vec(),
            }),
            ..hosted
        })
    }

    /// A seat in the game of `world` of the run `run` for `account`'s player on its way in, held
    /// for `hold`, while it takes one ([`Game::promise`]); whether it was given.
    pub(crate) fn minigame_seat(
        &mut self,
        world: WorldId,
        run: &Run,
        account: AccountId,
        hold: Duration,
    ) -> bool {
        let Some(data) = self
            .minigames
            .as_ref()
            .map(|minigames| minigames.data.clone())
        else {
            return false;
        };
        let Some(game) = self.games.get_mut(&world) else {
            return false;
        };
        let now = Instant::now();
        game.run == *run && game.promise(account, &data, now, now + hold)
    }

    /// The world's clock at `now`, 0 before a client joined it.
    pub(super) fn clock_at(&self, world: WorldId, now: Instant) -> f64 {
        self.clocks.get(&world).map_or(0.0, |clock| clock.at(now))
    }

    /// `session`'s player has loaded a coin game's world: its row on the scoreboard, the
    /// scoreboard's flags hidden, the minigame's stats, its rides barred and data's
    /// `locked_slots` locked (OBSERVED at the join), at a spawn tag, and the lobby's line; the
    /// first arrival starts the lobby. Its row's key is its social id ([`wire::row_key`]).
    pub(super) fn minigame_joined(&mut self, session: SessionId) {
        let world = self.registry.world_of(session);
        let Some(world) = world.filter(|world| self.games.contains_key(world)) else {
            return;
        };
        let Some(data) = self
            .minigames
            .as_ref()
            .map(|minigames| minigames.data.clone())
        else {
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
        let Some(game) = self.games.get_mut(&world) else {
            return;
        };
        game.promised.remove(&account);
        let starts = *game
            .starts
            .get_or_insert(now + Duration::from_secs_f64(data.lobby_s));
        game.next_waiting
            .get_or_insert(now + Duration::from_secs_f64(data.waiting_every_s));
        let spawn = game.spawns[game.players.len() % game.spawns.len()];
        let key = wire::row_key(account.0);
        let player = Player {
            entity,
            key,
            score: 0,
            counts: BTreeMap::new(),
            last: None,
            respawns: None,
        };
        game.players.insert(session, player);
        let short = data.capacity.saturating_sub(game.players.len());
        let (board, state, barred) = (game.board, game.state, game.barred);
        let starts_clock = clock + starts.saturating_duration_since(now).as_secs_f64();
        let row = Board::default().insert(key, Row::joined(entity, key, &name, clock));
        let mut own = vec![
            wire::hide_flag_scores(board),
            wire::minigame_stats(entity),
            protocol::no_ride_update(entity, barred),
        ];
        match wire::slot_locks(entity, &data.locked_slots) {
            Ok(locks) => own.push(locks),
            Err(error) => error!(%error, "a coin game's slot locks could not be built"),
        }
        own.push(protocol::teleport_to(entity, spawn));
        if state == State::Lobby {
            own.push(wire::waiting(entity, short, starts_clock));
        }
        inbox.bar_rides(barred);
        self.deliver_frame(session, own, Delivery::Reliable);
        self.registry
            .set_stat_rescaler(session, wire::MINIGAME_RANGES);
        self.send_burst(session, spawn);
        match row.update(board) {
            Ok(Some(update)) => self.tell_game(world, &[update]),
            Ok(None) => {}
            Err(error) => error!(%error, "a coin game's row could not be built"),
        }
        debug!(session = %session, world = %world, "a player is in a coin game");
    }

    /// `session`'s player leaves its coin game: its row stays, out of the game (OBSERVED f3
    /// false).
    pub(super) fn minigame_left(&mut self, session: SessionId) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let Some(game) = self.games.get_mut(&world) else {
            return;
        };
        let Some(player) = game.players.remove(&session) else {
            return;
        };
        let board = game.board;
        let row = Row::default().with(3, libretrv_entity::Val::Bool(false));
        let update = Board::default().patch(player.key, row).update(board);
        let others: Vec<SessionId> = game.players.keys().copied().collect();
        if let Ok(Some(update)) = update {
            for other in others {
                self.deliver_frame(other, vec![update.clone()], Delivery::Reliable);
            }
        }
    }

    /// Queues `frame` for every player of the coin game of `world`.
    fn tell_game(&mut self, world: WorldId, frame: &[RawMessage]) {
        let Some(game) = self.games.get(&world) else {
            return;
        };
        let sessions: Vec<SessionId> = game.players.keys().copied().collect();
        for session in sessions {
            self.deliver_frame(session, frame.to_vec(), Delivery::Reliable);
        }
    }

    /// Whether `session`'s player is in a coin game whose data locks the slot type its bar binds
    /// `path` at (data's `locked_slots`; [`wire::slot_locks`] at the join): its begin is refused
    /// as one off the bar.
    pub(super) fn slot_locked(&self, session: SessionId, path: &str) -> bool {
        let Some(minigames) = &self.minigames else {
            return false;
        };
        let world = self.registry.world_of(session);
        let playing = world.is_some_and(|world| {
            (self.games.get(&world)).is_some_and(|game| game.players.contains_key(&session))
        });
        let slot = playing.then(|| self.bar_slot_type(session, path)).flatten();
        slot.and_then(|slot| u64::try_from(slot).ok())
            .is_some_and(|slot| minigames.data.locked_slots.contains(&slot))
    }

    /// `session`'s player died in its coin game (a fall out of the map, `libretrv_world`'s
    /// `void_rescue`): its death shows no respawn screen, and the server brings it back at the
    /// world's spawn, a spawn tag, after the respawn rule's wait (data's `respawn_s`)
    /// ([`WorldHost::follow_game`]; OBSERVED, the captured game's deaths: `ShowDeathUI (false)`,
    /// then `PlayerSpawned`, `TeleportTo` a spawn tag and `OnPlayerResurrect`).
    pub(super) fn minigame_died(&mut self, session: SessionId) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let Some(minigames) = self.minigames.clone() else {
            return;
        };
        let Some(player) = (self.games.get_mut(&world)).and_then(|g| g.players.get_mut(&session))
        else {
            return;
        };
        let after = Duration::from_secs_f64(minigames.data.respawn_s);
        player.respawns = Some(Instant::now() + after);
        let entity = player.entity;
        self.deliver_frame(
            session,
            vec![wire::death_ui(entity, false)],
            Delivery::Reliable,
        );
    }

    /// `session`'s player moved to `at`: in a coin game that plays, the coins it touched on the
    /// way are its own (module docs).
    pub(super) fn minigame_moved(&mut self, session: SessionId, at: [f32; 3]) {
        if self.games.is_empty() {
            return;
        }
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let Some(minigames) = self.minigames.clone() else {
            return;
        };
        let data = &minigames.data;
        let Some(game) = self.games.get_mut(&world) else {
            return;
        };
        let Some(player) = game.players.get_mut(&session) else {
            return;
        };
        let from = player.last.replace(at).unwrap_or(at);
        if game.state != State::Playing {
            return;
        }
        let span = (0..3)
            .map(|axis| (at[axis] - from[axis]).abs())
            .fold(0.0, f32::max);
        let from = if span > LONGEST_SWEEP { at } else { from };
        let near = span.min(LONGEST_SWEEP) + data.reach.across + data.reach.below + 1.0;
        let (entity, key) = (player.entity, player.key);
        let mut taken = Vec::new();
        for (index, coin) in game.coins.iter().enumerate() {
            let far = (0..3).any(|axis| (coin.cell[axis] as f32 - from[axis]).abs() > near);
            if far || game.takers[index].contains(&EntityId(entity)) {
                continue;
            }
            if minigame::touches(&data.reach, from, at, coin.cell) {
                taken.push(index);
            }
        }
        if taken.is_empty() {
            return;
        }
        let mut bodies = Vec::new();
        for &index in &taken {
            game.takers[index].push(EntityId(entity));
            let coin = &game.coins[index];
            let points = data.points_of(coin.value);
            player.score += points;
            *player.counts.entry(coin.value).or_default() += 1;
            bodies.push((
                coin.cell,
                minigame::coin_body(&coin.prefab, &game.takers[index]),
            ));
        }
        let counts: Vec<(u32, i64)> = player.counts.iter().map(|(&v, &n)| (v, n)).collect();
        let row = Row::default().scored(player.score, &counts);
        let board = Board::default()
            .patch(key, row)
            .team_score(GAME_TEAM, game.team_score())
            .update(game.board);
        let sessions: Vec<SessionId> = game.players.keys().copied().collect();
        let changes = coin_changes(&bodies);
        // Kept in the world, so a column sent again shows it taken (module docs).
        for ([x, y, z], body) in bodies {
            self.registry
                .set_body(world, BlockPos::new(x, y, z), body.into());
        }
        for to in sessions {
            self.send_map(to, changes.clone(), Delivery::Reliable);
            if let Ok(Some(board)) = &board {
                self.deliver_frame(to, vec![board.clone()], Delivery::Reliable);
            }
        }
    }

    /// Whether the placed object shown as `subject` in `session`'s player's world is the hub's
    /// coin game portal, its run on and the player of TRV mastery
    /// [`crate::world::content::Schedule::min_mastery`] (FACT: its 0x1DE asks for `MetaLevel` 10).
    pub(super) fn minigame_portal_use(&self, session: SessionId, subject: i64) -> bool {
        let Some(minigames) = &self.minigames else {
            return false;
        };
        let Ok(subject) = u64::try_from(subject) else {
            return false;
        };
        let world = self.registry.world_of(session);
        let Some(world) = world.filter(|&world| self.registry.hub() == Some(world)) else {
            return false;
        };
        let portal = self.registry.instance(world).is_some_and(|instance| {
            (instance.objects()).any(|object| {
                object.entity.map(|entity| entity.0) == Some(subject)
                    && minigames.is_portal(&object.path)
            })
        });
        let mastery = self
            .members
            .get(&session)
            .map_or(0, |member| member.mastery.level);
        portal && mastery >= self.schedule.min_mastery()
    }

    /// The hub here stands the portal of the coin game its run is, and only that
    /// (module docs); the first call also takes away a portal a stop left standing.
    fn follow_minigame_portal(&mut self, store: &mut Store) {
        let Some(minigames) = self.minigames.clone() else {
            return;
        };
        let hub = self.registry.hub();
        let Some(hub) = hub.filter(|&hub| self.registry.instance(hub).is_some()) else {
            return;
        };
        let wall = self.registry.wall_ms(Instant::now());
        let run = self.run_in(hub, wall);
        let wanted = run
            .and_then(|run| minigames.game(&run.key))
            .map(|game| game.portal.clone());
        if self.minigame_portal.as_ref() == Some(&wanted) {
            return;
        }
        let mut events = self
            .registry
            .take_objects(store, hub, |path| minigames.is_portal(path));
        if let Some(portal) = &wanted {
            let spec = ObjectSpec {
                path: portal.clone(),
                cell: self.on_ground(hub, minigames.data.portal_at),
                rotation: 0,
            };
            events.extend(self.registry.stand_object(store, hub, &spec));
            info!(portal, "the hub stands its coin game's portal");
        }
        self.route(events, None);
        self.minigame_portal = Some(wanted);
    }

    /// Where a hub portal of the cell `cell` of `hub` stands: on the ground there, a hub whose
    /// ground stands higher lifting it, one whose ground stands lower, as the plaza blueprint's,
    /// lowering it (ours).
    pub(super) fn on_ground(&self, hub: WorldId, [x, y, z]: [i32; 3]) -> BlockPos {
        let solid = |y: i32| {
            let instance = self.registry.instance(hub);
            let cell = instance.and_then(|at| at.cell_at(BlockPos::new(x, y, z), false));
            cell.is_some_and(|cell| cell.is_solid())
        };
        let y = (y..y + PORTAL_RISE).find(|&y| !solid(y)).unwrap_or(y);
        let y = (y - PORTAL_RISE..=y)
            .rev()
            .take_while(|&y| !solid(y))
            .last()
            .filter(|&y| solid(y - 1))
            .unwrap_or(y);
        BlockPos::new(x, y, z)
    }

    /// Whether a coin game here has started its lobby's clock and has beats left.
    pub(super) fn games_running(&self) -> bool {
        (self.games.values()).any(|game| game.starts.is_some() && game.next != Beat::Done)
    }

    /// The hub's portal and each coin game here, at `now` (module docs).
    pub(super) fn follow_minigames(&mut self, store: &mut Store, now: Instant) {
        self.follow_minigame_portal(store);
        let worlds: Vec<WorldId> = self.games.keys().copied().collect();
        for world in worlds {
            self.follow_game(store, world, now);
        }
    }

    /// The game of `world` at `now`: its lobby's line, then each beat due.
    fn follow_game(&mut self, store: &mut Store, world: WorldId, now: Instant) {
        let Some(data) = self
            .minigames
            .as_ref()
            .map(|minigames| minigames.data.clone())
        else {
            return;
        };
        let clock = self.clock_at(world, now);
        let Some(game) = self.games.get_mut(&world) else {
            return;
        };
        let Some(starts) = game.starts else {
            return;
        };
        let mut lines: Vec<(SessionId, RawMessage)> = Vec::new();
        if game.state == State::Lobby && game.next_waiting.is_some_and(|at| at <= now) {
            game.next_waiting = Some(now + Duration::from_secs_f64(data.waiting_every_s));
            let short = data.capacity.saturating_sub(game.players.len());
            let starts_clock = clock + starts.saturating_duration_since(now).as_secs_f64();
            lines.extend(
                (game.players.iter())
                    .map(|(&s, player)| (s, wire::waiting(player.entity, short, starts_clock))),
            );
        }
        if game.state == State::Playing && game.next_sync.is_some_and(|at| at <= now) {
            game.next_sync = Some(now + Duration::from_secs_f64(data.sync_every_s));
            let sync = wire::sync_timer(game.board, clock);
            lines.extend(game.players.keys().map(|&s| (s, sync.clone())));
        }
        let due = (game.players.iter_mut())
            .filter(|(_, player)| player.respawns.is_some_and(|at| at <= now));
        let due: Vec<(SessionId, u64)> = due
            .map(|(&session, player)| {
                player.respawns = None;
                (session, player.entity)
            })
            .collect();
        for (session, line) in lines {
            self.deliver_frame(session, vec![line], Delivery::Reliable);
        }
        for (session, entity) in due {
            // A client that asked first is back already.
            if let Ok(events) = self.registry.respawn(session, now) {
                self.tell_game(world, &[wire::player_spawned(entity)]);
                self.route(events, None);
            }
        }
        loop {
            let Some(game) = self.games.get_mut(&world) else {
                return;
            };
            let beat = game.next;
            let due = starts + Duration::from_secs_f64(beat.after(&data).min(1e9));
            if beat == Beat::Done || now < due {
                return;
            }
            game.next = beat.next(&data);
            self.beat(store, world, beat, &data, now);
        }
    }

    /// The beat `beat` of the game of `world` (module docs).
    fn beat(
        &mut self,
        store: &mut Store,
        world: WorldId,
        beat: Beat,
        data: &MinigamesData,
        now: Instant,
    ) {
        let clock = self.clock_at(world, now);
        let Some(game) = self.games.get_mut(&world) else {
            return;
        };
        let entities: Vec<(SessionId, u64)> = (game.players.iter())
            .map(|(&session, player)| (session, player.entity))
            .collect();
        let keys: Vec<u64> = game.players.values().map(|player| player.key).collect();
        let (service, board) = (game.game_service, game.board);
        let state = |state: State| wire::game_state(service, state).ok();
        let mut all = Vec::new();
        let mut own: Vec<(SessionId, RawMessage)> = Vec::new();
        // The players sent to a spawn, whose columns follow ([`WorldHost::send_burst`]).
        let mut sent: Vec<(SessionId, [f32; 3])> = Vec::new();
        match beat {
            Beat::Close => {
                game.state = State::Closed;
                all.extend(state(State::Closed));
            }
            Beat::Prepare => {
                game.state = State::Prepare;
                all.extend(state(State::Prepare));
                own.extend(
                    entities
                        .iter()
                        .map(|&(s, e)| (s, wire::announce_prepare(e))),
                );
            }
            Beat::Spawn => {
                game.state = State::Spawned;
                all.extend(state(State::Ready));
                let coins = i64::try_from(game.coins.len()).unwrap_or(0);
                let ready = (keys.iter()).fold(Board::default(), |board, &key| {
                    board.patch(
                        key,
                        Row::default().with(19, libretrv_entity::Val::Int(coins)),
                    )
                });
                all.extend(ready.update(board).ok().flatten());
                all.extend(state(State::Spawned));
                let teamed = (keys.iter()).fold(Board::default().team(GAME_TEAM), |board, &key| {
                    board.patch(
                        key,
                        Row::default().with(1, libretrv_entity::Val::I64(GAME_TEAM)),
                    )
                });
                all.extend(teamed.update(board).ok().flatten());
                for (index, &(session, entity)) in entities.iter().enumerate() {
                    all.extend(wire::team_change(entity, GAME_TEAM).ok());
                    all.push(wire::player_spawned(entity));
                    let spawn = game.spawns[index % game.spawns.len()];
                    if let Some(player) = game.players.get_mut(&session) {
                        player.last = None;
                    }
                    own.push((session, protocol::teleport_to(entity, spawn)));
                    sent.push((session, spawn));
                    own.push((session, wire::update_countdown(entity, data.countdown_s)));
                }
            }
            Beat::Count(n) => {
                own.extend(
                    entities
                        .iter()
                        .map(|&(s, e)| (s, wire::update_countdown(e, n))),
                );
            }
            Beat::Begin => {
                game.state = State::Playing;
                game.next_sync = Some(now + Duration::from_secs_f64(data.sync_every_s));
                all.extend(state(State::Playing));
                all.extend(entities.iter().map(|&(_, e)| wire::begin_game(e)));
                let begun = (keys.iter()).fold(Board::default(), |board, &key| {
                    board.patch(
                        key,
                        Row::default().with(13, libretrv_entity::Val::F64(clock)),
                    )
                });
                let ends = clock + data.play_s;
                all.extend(begun.timer(Some(ends)).update(board).ok().flatten());
                all.push(wire::sync_timer(board, clock));
            }
            Beat::Warn => {
                own.extend(entities.iter().map(|&(s, e)| (s, wire::time_warning(e))));
            }
            Beat::End => return self.end_game(store, world, clock),
            Beat::Home => {
                for &(session, _) in &entities {
                    self.take_trip(session, crate::travel::Destination::Hub);
                }
                return;
            }
            Beat::Done => return,
        }
        if !all.is_empty() {
            self.tell_game(world, &all);
        }
        for (session, message) in own {
            self.deliver_frame(session, vec![message], Delivery::Reliable);
        }
        for (session, spawn) in sent {
            self.send_burst(session, spawn);
        }
    }

    /// The end of the game of `world` at the world's clock `clock`: [7], the victory, the
    /// scoreboard's end with each row's levels, then each player's levels paid
    /// ([`WorldHost::pay_minigame`]).
    fn end_game(&mut self, store: &mut Store, world: WorldId, clock: f64) {
        let Some(game) = self.games.get_mut(&world) else {
            return;
        };
        game.state = State::Over;
        let (service, board, run) = (game.game_service, game.board, game.run.clone());
        let mut frame: Vec<RawMessage> = wire::game_state(service, State::Over)
            .ok()
            .into_iter()
            .collect();
        let mut ended = Board::default().timer(None).over(GAME_TEAM);
        let mut paid = Vec::new();
        for (&session, player) in &game.players {
            frame.push(wire::team_victory(player.entity, GAME_TEAM));
            let reached = levels_reached(&game.thresholds, player.score);
            let level = i64::try_from(reached).unwrap_or(0) + 1;
            let row = Row::default()
                .with(14, libretrv_entity::Val::F64(clock))
                .with(17, libretrv_entity::Val::Int(1))
                .with(18, libretrv_entity::Val::Int(level))
                .with(21, libretrv_entity::Val::Bool(true));
            ended = ended.patch(player.key, row);
            paid.push((session, reached, player.score));
        }
        match ended.update(board) {
            Ok(update) => frame.extend(update),
            Err(error) => error!(%error, "a coin game's end could not be built"),
        }
        self.tell_game(world, &frame);
        for (session, reached, score) in paid {
            info!(session = %session, score, reached, key = run.key, "a coin game's player is paid");
            self.pay_minigame(store, session, &run, reached);
        }
    }

    /// The coin games' and PvP matches' worlds that have had no player for data's `linger_s` at
    /// `now`, ended (`libretrv_world::Registry::end_idle_runs`) with their games; an opened
    /// match's lobby waits for its first players longer (`pvp`).
    pub(crate) fn end_idle_minigames(&mut self, store: &mut Store, now: Instant) -> Vec<WorldId> {
        let Some(linger) = self.minigames.as_ref().map(|m| m.data.linger_s) else {
            return Vec::new();
        };
        let linger = Duration::from_secs(linger);
        self.keep_open_lobbies(now);
        let ended = self
            .registry
            .end_idle_runs(store, now, linger, WorldKind::Minigame);
        for world in &ended {
            self.games.remove(world);
            self.clocks.remove(world);
            self.forget_challenge(*world);
            self.forget_match(*world);
        }
        ended
    }

    /// A player is on its way into the coin game's world `world`: it gets a fresh linger.
    pub(crate) fn keep_minigame(&mut self, world: WorldId) {
        self.registry.keep_run(world);
    }
}

/// Where a player stands on top of a map with no spawn tag: over the highest block of the
/// column at its origin `offset`, else the origin itself (ours).
pub(super) fn centre_top(pads: &Pads, offset: [i32; 3]) -> [f32; 3] {
    let [x, oy, z] = offset;
    let top = (oy..256).rev().find(|&y| pads.cell(x, y, z).is_solid());
    let y = top.map_or(oy, |y| y + 1);
    if top.is_none() {
        warn!("a coin game's map has no spawn tag and no block at its centre");
    }
    minigame::spawn_at([x, y, z])
}

/// The `MAPDATA_BLOCK_CHANGE`s that carry the coins' new block entities `bodies`, list 4 alone.
fn coin_changes(bodies: &[([i32; 3], Vec<u8>)]) -> Vec<RawMessage> {
    let mut chunks: BTreeMap<[i32; 3], Vec<(u16, &[u8])>> = BTreeMap::new();
    for (cell, body) in bodies {
        let (corner, index) = chunk_cell(*cell);
        chunks.entry(corner).or_default().push((index, body));
    }
    (chunks.into_iter())
        .map(|(corner, bodies)| protocol::block_change_with(corner, &[], &bodies))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game's seats: ten promises fill it and a repeat takes none; promises not kept and players
    /// who left give theirs back.
    #[test]
    fn a_games_seats_come_back_from_no_shows_and_leavers() {
        let data = MinigamesData::builtin();
        let run = Run {
            key: "minigame_collect_zq".into(),
            starts_ms: 0,
            ends_ms: 1,
        };
        let mut game = Game::new(run, Vec::new(), Vec::new(), vec![[0.0; 3]]);
        let now = Instant::now();
        let hold = Duration::from_secs(30);
        let promise =
            |game: &mut Game, account, at| game.promise(AccountId(account), data, at, at + hold);
        for account in 1..=data.capacity as i64 {
            assert!(promise(&mut game, account, now), "seat {account}");
        }
        assert!(promise(&mut game, 1, now), "a repeat holds its seat");
        assert!(!promise(&mut game, 11, now), "full");
        // The first arrives and leaves; the others never come.
        game.promised.remove(&AccountId(1));
        let player = Player {
            entity: 1,
            key: 1,
            score: 0,
            counts: BTreeMap::new(),
            last: None,
            respawns: None,
        };
        game.players.insert(SessionId(1), player);
        assert!(!promise(&mut game, 11, now), "still full");
        game.players.remove(&SessionId(1));
        assert!(promise(&mut game, 11, now), "the leaver's seat");
        assert!(!promise(&mut game, 12, now));
        assert!(promise(&mut game, 12, now + hold), "the no-shows' seats");
    }

    /// A game's course from its lobby's end, by the built-in data: the countdown's numbers a
    /// second apart after the spawn, "BEGIN!" after the last, the warning and the end.
    #[test]
    fn a_games_beats_follow_the_data() {
        let data = MinigamesData::builtin();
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
        let at = |beat: Beat| beat.after(data);
        assert_eq!(at(Beat::Count(2)) - at(Beat::Spawn), 1.0);
        assert_eq!(at(Beat::Begin) - at(Beat::Count(1)), 1.0);
        assert_eq!(at(Beat::End) - at(Beat::Begin), data.play_s);
        assert_eq!(at(Beat::End) - at(Beat::Warn), data.warning_s);
    }
}
