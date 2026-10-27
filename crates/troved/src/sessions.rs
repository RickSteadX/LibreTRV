//! The session registry: who is logged in, with which tokens, in memory only.
//!
//! A session starts when the AS accepts a login, and it holds the tokens of the next steps: the
//! `AUTH_RESP1` token the client presents in every `WORLD_LOGIN` of the session, then per world
//! login the `WORLD_LOGIN_FINISHED` token and the client's nonce that the map-data connection
//! presents in `WORLD_POST_LOGIN_ACK`. Tokens are compared in constant time ([`crate::token`]),
//! wiped when consumed or when the session ends, and never persisted or logged.
//!
//! # Lifetime
//!
//! - Phase *awaiting world*: from the AS login until the first `WORLD_LOGIN` succeeds. The AS
//!   connection owns the session in this phase: if it closes, or no world login arrives within
//!   `timeouts.world_login`, the session ends. OBSERVED: the client keeps its AS connection open
//!   for the whole session and closes it only after its logout notice
//!   (docs/research/s2b-s7a-login-anatomy.md section 3.4).
//! - Phase *in world*: the session lives while any of its connections (AS, world, map data) is
//!   open, so a client that drops the AS connection after entering keeps playing.
//! - The `AUTH_RESP1` token stays good for the whole session: S1's client presented the same token
//!   again after a world change (s2b-s7a section 7). A later world login of the session replaces
//!   its world connection, whose map data follows it.
//! - A world change ([`Registry::change_world`]) moves the session's assignment to the new world,
//!   hands its open world connection the `WORLD_TRANSFER` to send and closes it, and the session's
//!   AS connection then sends the new assignment ([`Session::post_travel`]); the session stays in
//!   world while its AS connection is open, and its next world login is for the new world.
//! - Ending a session (logout, replacement, timeout, `account deny`, shutdown) cancels its token,
//!   which every connection of the session watches, so they all close.
//! - The map-data token is tied to the world connection it was issued on: it works once, and once
//!   that connection ends, a map-data login with it is refused. The map-data connection also
//!   learns from it when that world connection has sent `WORLD_DATA`, the moment its map data
//!   may follow ([`WorldGrant::world_data_sent`]).
//!
//! # Denying an account
//!
//! `account deny` changes the store first, then [`Registry::deny`] ends the account's sessions
//! and revokes a login of the account whose store check is already done: that login's
//! [`Registry::complete_login`] fails instead of starting a session for an account the store
//! now denies.
//!
//! # One session per account
//!
//! Per Glyph account: a new AS login is refused (the connection is closed) while another login
//! of the account is being checked or its session is still awaiting the world login. Otherwise
//! the new login proceeds, and once it is accepted its session replaces the older one, whose
//! connections close. docs/05 asks for "one session per accountId, extra connects closed" for a
//! client that connects to several AS hosts at once (S1 measures whether it does).

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::info;
use trove_codec::RawMessage;
use trove_store::{AccountId, WorldId, mask_glyph_id};
use zeroize::Zeroizing;

use crate::net::lock;
use crate::notify::Notifier;
use crate::token::{Nonce, RandomError, Token};
use crate::world::host::{Outbox, OutboxReader, map_outbox};

/// Where a session stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// The world assignment went out; the world login has not happened yet.
    AwaitingWorld,
    /// A world login succeeded.
    InWorld,
    /// The session is over.
    Ended,
}

/// The account a login was accepted for.
#[derive(Debug, Clone)]
pub(crate) struct AccountInfo {
    pub(crate) id: AccountId,
    pub(crate) label: Option<String>,
}

/// The world a session was assigned to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Assignment {
    pub(crate) world: WorldId,
    pub(crate) world_name: String,
}

/// One logged-in account.
pub(crate) struct Session {
    pub(crate) id: u64,
    glyph: u64,
    pub(crate) account: AccountInfo,
    /// The world its next world login goes to; a world change moves it
    /// ([`Registry::change_world`]).
    assignment: Mutex<Assignment>,
    pub(crate) started: SystemTime,
    /// Cancelled when the session ends; every connection of the session watches it.
    pub(crate) cancel: CancellationToken,
    /// Lines from elsewhere in troved for this session's client, which its AS connection sends
    /// ([`Session::post_line`]).
    lines: Lines,
    /// What a world change sends on its AS connection, frame by frame ([`Session::post_travel`]).
    travel: Travel,
    /// Where an admin's `world.tp` puts the player once it enters its next world.
    arrival: Mutex<Option<[f32; 3]>>,
    /// Whether its client has loaded its world ([`Session::set_loaded`]).
    loaded: AtomicBool,
    /// The global chat channels its client joined, at most [`MAX_CHANNELS`] (their names hold
    /// the player's name: never logged).
    channels: Mutex<Vec<String>>,
    state: Mutex<State>,
}

/// Most lines waiting for a session's AS connection ([`Session::post_line`]); ours.
pub(crate) const LINES_WAITING: usize = 16;

/// Most frames of world changes waiting for a session's AS connection ([`Session::post_travel`]);
/// ours: a change sends two, a refusal one.
pub(crate) const TRAVEL_WAITING: usize = 8;

/// A session's queue of world-change frames for its AS connection, like [`Lines`] but kept apart,
/// so that chat lines never crowd out a world assignment.
struct Travel {
    tx: mpsc::Sender<Vec<RawMessage>>,
    rx: Mutex<Option<mpsc::Receiver<Vec<RawMessage>>>>,
}

impl Travel {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel(TRAVEL_WAITING);
        Self {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    }
}

/// Most global chat channels a session keeps ([`Session::join_channel`]); ours (S1's client
/// joined one per login).
pub(crate) const MAX_CHANNELS: usize = 4;

/// A session's queue of lines for its AS connection: the sending side, and the receiving side
/// until the AS connection takes it.
struct Lines {
    tx: mpsc::Sender<RawMessage>,
    rx: Mutex<Option<mpsc::Receiver<RawMessage>>>,
}

impl Lines {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel(LINES_WAITING);
        Self {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("id", &self.id)
            .field("glyph", &mask_glyph_id(&self.glyph.to_string()))
            .field("account", &self.account.id)
            .field("world", &self.assignment().world)
            .field("phase", &self.phase())
            .finish_non_exhaustive()
    }
}

struct State {
    phase: Phase,
    resp1: Option<Token>,
    world: Option<WorldState>,
    as_open: bool,
    world_conns: u32,
}

struct WorldState {
    entity: u64,
    mapdata: Option<(Token, Nonce)>,
    game: CancellationToken,
    /// What the world connection sends before it closes for a world change ([`Departure`]).
    departure: Arc<Departure>,
    world_data_sent: CancellationToken,
    /// The reading side of the map-data outbox, until the map-data login takes it.
    map_inbox: Option<OutboxReader>,
}

/// A world change's word to the world connection it ends, shared between the session and that
/// connection ([`WorldGrant::departure`]): the `WORLD_TRANSFER` to send, and the signal to send
/// it. The connection then closes its map data and itself, in the official order (OBSERVED,
/// docs/research/w1-world-change-and-atlas.md section 1).
#[derive(Default)]
pub(crate) struct Departure {
    transfer: Mutex<Option<RawMessage>>,
    go: CancellationToken,
}

impl Departure {
    /// Waits for a world change, then gives its `WORLD_TRANSFER`, once.
    pub(crate) async fn wait(&self) -> Option<RawMessage> {
        self.go.cancelled().await;
        lock(&self.transfer).take()
    }

    fn leave(&self, transfer: RawMessage) {
        *lock(&self.transfer) = Some(transfer);
        self.go.cancel();
    }
}

impl Session {
    pub(crate) fn phase(&self) -> Phase {
        lock(&self.state).phase
    }

    /// The world its next world login goes to.
    pub(crate) fn assignment(&self) -> Assignment {
        lock(&self.assignment).clone()
    }

    /// Hands `frames`, built for this session, to its AS connection, which sends them in order:
    /// a world change's channels and assignment, or its refusal. `false`, and they are dropped,
    /// when the queue is full or the AS connection is gone.
    pub(crate) fn post_travel(&self, frames: Vec<Vec<RawMessage>>) -> bool {
        frames
            .into_iter()
            .all(|frame| self.travel.tx.try_send(frame).is_ok())
    }

    /// The receiving side of [`Session::post_travel`], for the AS connection, once.
    pub(crate) fn take_travel(&self) -> Option<mpsc::Receiver<Vec<RawMessage>>> {
        lock(&self.travel.rx).take()
    }

    /// Where the player goes once it enters its next world (an admin's `world.tp`).
    pub(crate) fn set_arrival(&self, at: Option<[f32; 3]>) {
        *lock(&self.arrival) = at;
    }

    /// Takes the position [`Session::set_arrival`] left, once.
    pub(crate) fn take_arrival(&self) -> Option<[f32; 3]> {
        lock(&self.arrival).take()
    }

    /// Whether its client has loaded the world it is in: set at its first `MovementUpdate` after
    /// it entered (the loading screen is over), cleared at each world login and world change. A
    /// world change while the client loads made it quit (OBSERVED on rig 2, 2026-10-27), so an
    /// admin's `world.tp` waits for it (`crate::admin`).
    pub(crate) fn set_loaded(&self, loaded: bool) {
        self.loaded.store(loaded, Ordering::Release);
    }

    /// Whether its client has loaded its world ([`Session::set_loaded`]).
    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded.load(Ordering::Acquire)
    }

    /// The masked Glyph account id, for logs.
    pub(crate) fn masked_glyph(&self) -> String {
        mask_glyph_id(&self.glyph.to_string())
    }

    /// The Glyph account id, for messages to this session's own client; logs use
    /// [`Session::masked_glyph`].
    pub(crate) fn glyph(&self) -> u64 {
        self.glyph
    }

    /// Hands `message`, a `NET_NM` built for this session (a chat line,
    /// [`crate::protocol::player_line`]), to its AS connection, which sends it. `false`, and the
    /// message is dropped, when [`LINES_WAITING`] wait already or the AS connection is gone.
    pub(crate) fn post_line(&self, message: RawMessage) -> bool {
        self.lines.tx.try_send(message).is_ok()
    }

    /// The receiving side of [`Session::post_line`], for the AS connection, once.
    pub(crate) fn take_lines(&self) -> Option<mpsc::Receiver<RawMessage>> {
        lock(&self.lines.rx).take()
    }

    /// Notes that its client joined the global chat channel `name`: `false`, and nothing is
    /// noted, when it already keeps [`MAX_CHANNELS`] others.
    pub(crate) fn join_channel(&self, name: &str) -> bool {
        let mut channels = lock(&self.channels);
        if channels.iter().any(|joined| joined == name) {
            return true;
        }
        if channels.len() >= MAX_CHANNELS {
            return false;
        }
        channels.push(name.to_owned());
        true
    }

    /// Whether its client joined the global chat channel `name`.
    pub(crate) fn joined(&self, name: &str) -> bool {
        lock(&self.channels).iter().any(|joined| joined == name)
    }

    /// The global chat channel its client joined for `language`, the part of a channel's name
    /// after its last `#` ([`channel_language`]); the first one when it joined more.
    pub(crate) fn global_channel(&self, language: &str) -> Option<String> {
        lock(&self.channels)
            .iter()
            .find(|joined| channel_language(joined) == language)
            .cloned()
    }
}

/// The language of a global chat channel, the part of its name after its last `#`
/// (`Global_<name>#<language>`, OBSERVED, docs/research/s2b-s7a-login-anatomy.md section 2.6);
/// empty when it has no `#`.
pub(crate) fn channel_language(name: &str) -> &str {
    name.rsplit_once('#').map_or("", |(_, language)| language)
}

/// Why an AS login could not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("another login of this account is in progress")]
pub(crate) struct LoginBusy;

/// Why an accepted AS login did not become a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CompleteError {
    /// The account was denied while its login was being checked ([`Registry::deny`]).
    #[error("the account was denied while its login was checked")]
    Revoked,
    /// No session token could be issued.
    #[error(transparent)]
    Random(#[from] RandomError),
}

/// Why a world or map-data login was refused. The messages never contain token values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum WorldRefusal {
    #[error("no session of this account")]
    NoSession,
    #[error("the session is assigned to another world")]
    WrongWorld,
    #[error("the session is not waiting for this login")]
    WrongPhase,
    #[error("the world connection of this login has ended")]
    WorldConnectionEnded,
    #[error("the map-data token was already used")]
    TokenUsed,
    #[error("the token or nonce does not match")]
    Mismatch,
    #[error("no token could be issued: {0}")]
    Random(#[from] RandomError),
}

/// Why a world change could not start ([`Registry::change_world`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ChangeRefusal {
    #[error("the session is not in a world")]
    NotInWorld,
    #[error("the session has no world connection open")]
    NoWorldConnection,
}

/// The right to finish a login for one account; dropping it without
/// [`Registry::complete_login`] gives the account back.
pub(crate) struct LoginClaim {
    registry: Registry,
    glyph: u64,
    conn: u64,
    done: bool,
}

impl Drop for LoginClaim {
    fn drop(&mut self) {
        if !self.done {
            self.registry.release_claim(self.glyph, self.conn);
        }
    }
}

/// Held by the AS connection of a session.
pub(crate) struct AsGuard {
    registry: Registry,
    session: Arc<Session>,
}

impl Drop for AsGuard {
    fn drop(&mut self) {
        let end = {
            let mut state = lock(&self.session.state);
            state.as_open = false;
            match state.phase {
                Phase::AwaitingWorld => Some("the AS connection closed before the world login"),
                Phase::InWorld if state.world_conns == 0 => Some("every connection closed"),
                _ => None,
            }
        };
        if let Some(reason) = end {
            self.registry.end(&self.session, reason);
        }
    }
}

/// Held by each world and map-data connection of a session.
pub(crate) struct WorldGuard {
    registry: Registry,
    session: Arc<Session>,
}

impl Drop for WorldGuard {
    fn drop(&mut self) {
        let end = {
            let mut state = lock(&self.session.state);
            state.world_conns = state.world_conns.saturating_sub(1);
            state.phase == Phase::InWorld && state.world_conns == 0 && !state.as_open
        };
        if end {
            self.registry.end(&self.session, "every connection closed");
        }
    }
}

/// What a successful world login hands the world connection.
pub(crate) struct WorldGrant {
    pub(crate) session: Arc<Session>,
    /// Keeps the session's connection count until the world connection ends.
    pub(crate) _guard: WorldGuard,
    /// The token for `WORLD_LOGIN_FINISHED`.
    pub(crate) login_finished: Zeroizing<i64>,
    /// Cancelled when this world connection ends (at the latest when the grant is dropped);
    /// the map-data connection follows it, and its token dies with it.
    pub(crate) game: CancellationToken,
    /// Cancelled once this world connection has sent the entry's `WORLD_DATA`: the map-data
    /// connection holds its map data until then.
    pub(crate) world_data_sent: CancellationToken,
    /// The sending side of the map-data outbox, for the world host: what it queues goes out on the
    /// map-data connection of this world login.
    pub(crate) map_outbox: Outbox,
    /// The `WORLD_TRANSFER` to send when a world change closes this connection
    /// ([`Registry::change_world`]).
    pub(crate) departure: Arc<Departure>,
}

impl Drop for WorldGrant {
    fn drop(&mut self) {
        self.game.cancel();
    }
}

/// What a successful map-data login hands the map-data connection.
pub(crate) struct MapDataGrant {
    pub(crate) session: Arc<Session>,
    /// Keeps the session's connection count until the map-data connection ends.
    pub(crate) _guard: WorldGuard,
    pub(crate) entity: u64,
    pub(crate) game: CancellationToken,
    /// See [`WorldGrant::world_data_sent`].
    pub(crate) world_data_sent: CancellationToken,
    /// The reading side of [`WorldGrant::map_outbox`]: handed to the first map-data login only.
    pub(crate) map_inbox: Option<OutboxReader>,
}

/// A session as `status` reports it.
#[derive(Debug, Clone)]
pub(crate) struct SessionSummary {
    pub(crate) account: AccountInfo,
    pub(crate) world_name: Option<String>,
    pub(crate) started: SystemTime,
}

#[derive(Default)]
struct Slot {
    authenticating: Option<u64>,
    session: Option<Arc<Session>>,
}

struct Inner {
    slots: Mutex<HashMap<u64, Slot>>,
    next_id: AtomicU64,
    notifier: Arc<dyn Notifier>,
}

/// The registry. Cheap to clone.
#[derive(Clone)]
pub(crate) struct Registry {
    inner: Arc<Inner>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry")
            .field("accounts", &lock(&self.inner.slots).len())
            .finish()
    }
}

impl Registry {
    pub(crate) fn new(notifier: Arc<dyn Notifier>) -> Self {
        Self {
            inner: Arc::new(Inner {
                slots: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(1),
                notifier,
            }),
        }
    }

    /// Claims the account for the login on connection `conn`, unless another login of the
    /// account is being checked or still awaits its world login.
    pub(crate) fn begin_login(&self, glyph: u64, conn: u64) -> Result<LoginClaim, LoginBusy> {
        let mut slots = lock(&self.inner.slots);
        let slot = slots.entry(glyph).or_default();
        let awaiting = slot
            .session
            .as_ref()
            .is_some_and(|session| session.phase() == Phase::AwaitingWorld);
        if slot.authenticating.is_some() || awaiting {
            return Err(LoginBusy);
        }
        slot.authenticating = Some(conn);
        Ok(LoginClaim {
            registry: self.clone(),
            glyph,
            conn,
            done: false,
        })
    }

    fn release_claim(&self, glyph: u64, conn: u64) {
        let mut slots = lock(&self.inner.slots);
        if let Some(slot) = slots.get_mut(&glyph) {
            if slot.authenticating == Some(conn) {
                slot.authenticating = None;
            }
            if slot.authenticating.is_none() && slot.session.is_none() {
                slots.remove(&glyph);
            }
        }
    }

    /// Accepts the claimed login: a new session awaiting its world login replaces (and ends)
    /// any older session of the account. Returns the session, the guard the AS connection
    /// holds, and the `AUTH_RESP1` token to send. Fails with [`CompleteError::Revoked`] when
    /// [`Registry::deny`] revoked the claim after the store check.
    pub(crate) fn complete_login(
        &self,
        mut claim: LoginClaim,
        account: AccountInfo,
        assignment: Assignment,
    ) -> Result<(Arc<Session>, AsGuard, Zeroizing<i64>), CompleteError> {
        let resp1 = Token::positive_i63()?;
        let resp1_value = Zeroizing::new(resp1.as_i64());
        let session = Arc::new(Session {
            id: self.inner.next_id.fetch_add(1, Ordering::Relaxed),
            glyph: claim.glyph,
            account,
            assignment: Mutex::new(assignment),
            started: SystemTime::now(),
            cancel: CancellationToken::new(),
            lines: Lines::new(),
            travel: Travel::new(),
            arrival: Mutex::new(None),
            loaded: AtomicBool::new(false),
            channels: Mutex::new(Vec::new()),
            state: Mutex::new(State {
                phase: Phase::AwaitingWorld,
                resp1: Some(resp1),
                world: None,
                as_open: true,
                world_conns: 0,
            }),
        });
        let replaced = {
            let mut slots = lock(&self.inner.slots);
            // Only `deny` takes a live claim away; the claim's drop then tidies the slot.
            let Some(slot) = slots
                .get_mut(&claim.glyph)
                .filter(|slot| slot.authenticating == Some(claim.conn))
            else {
                return Err(CompleteError::Revoked);
            };
            slot.authenticating = None;
            slot.session.replace(Arc::clone(&session))
        };
        claim.done = true;
        if let Some(old) = replaced {
            self.finish(&old, "replaced by a new login of the account");
        }
        info!(
            session = session.id,
            account = %session.account.id,
            glyph = %session.masked_glyph(),
            world = %session.assignment().world,
            "session started; waiting for the world login"
        );
        self.publish_status();
        let guard = AsGuard {
            registry: self.clone(),
            session: Arc::clone(&session),
        };
        Ok((session, guard, resp1_value))
    }

    fn current(&self, glyph: u64) -> Option<Arc<Session>> {
        lock(&self.inner.slots)
            .get(&glyph)
            .and_then(|slot| slot.session.clone())
    }

    /// Whether a session of `glyph` waits for its world login in `world` (the world connection
    /// asks [`Registry::world_login`] instead, which answers this and the token in one step).
    #[cfg(test)]
    pub(crate) fn awaiting_world(&self, glyph: u64, world: WorldId) -> bool {
        self.current(glyph).is_some_and(|session| {
            session.assignment().world == world && session.phase() == Phase::AwaitingWorld
        })
    }

    /// Checks `WORLD_LOGIN`: the session of `glyph` must be assigned to `world` and `presented`
    /// must be its `AUTH_RESP1` token, which stays good for the session's later world logins. On
    /// success the session is in world, the map-data token is issued, and the session's previous
    /// world connection, if one is still open, is told to close: this login replaces it.
    pub(crate) fn world_login(
        &self,
        glyph: u64,
        world: WorldId,
        presented: i64,
        nonce: i64,
        entity: u64,
    ) -> Result<WorldGrant, WorldRefusal> {
        let session = self.current(glyph).ok_or(WorldRefusal::NoSession)?;
        if session.assignment().world != world {
            return Err(WorldRefusal::WrongWorld);
        }
        let login_finished = Token::positive_i31()?;
        let departure = Arc::new(Departure::default());
        let value = Zeroizing::new(login_finished.as_i64());
        let world_data_sent = CancellationToken::new();
        let (map_outbox, map_inbox) = map_outbox();
        let (game, replaced) = {
            let mut state = lock(&session.state);
            if state.phase == Phase::Ended {
                return Err(WorldRefusal::NoSession);
            }
            let Some(resp1) = state.resp1.as_ref() else {
                return Err(WorldRefusal::NoSession);
            };
            if !resp1.matches(presented) {
                return Err(WorldRefusal::Mismatch);
            }
            state.phase = Phase::InWorld;
            session.set_loaded(false);
            let game = session.cancel.child_token();
            let replaced = state
                .world
                .replace(WorldState {
                    entity,
                    mapdata: Some((login_finished, Nonce::new(nonce))),
                    game: game.clone(),
                    departure: Arc::clone(&departure),
                    world_data_sent: world_data_sent.clone(),
                    map_inbox: Some(map_inbox),
                })
                .map(|old| old.game);
            state.world_conns += 1;
            (game, replaced)
        };
        if let Some(old) = replaced
            && !old.is_cancelled()
        {
            info!(
                session = session.id,
                "a new world login of the session replaces its open world connection"
            );
            old.cancel();
        }
        info!(
            session = session.id,
            account = %session.account.id,
            world = %world,
            entity,
            "world login accepted"
        );
        self.publish_status();
        Ok(WorldGrant {
            _guard: WorldGuard {
                registry: self.clone(),
                session: Arc::clone(&session),
            },
            session,
            login_finished: value,
            game,
            world_data_sent,
            map_outbox,
            departure,
        })
    }

    /// Checks `WORLD_POST_LOGIN_ACK`: the session of `glyph` must be in world `world` with an
    /// unused map-data token equal to `token` and the nonce of its `WORLD_LOGIN`.
    pub(crate) fn mapdata_login(
        &self,
        glyph: u64,
        world: WorldId,
        nonce: i64,
        token: i64,
    ) -> Result<MapDataGrant, WorldRefusal> {
        let session = self.current(glyph).ok_or(WorldRefusal::NoSession)?;
        if session.assignment().world != world {
            return Err(WorldRefusal::WrongWorld);
        }
        let (entity, game, world_data_sent, map_inbox) = {
            let mut state = lock(&session.state);
            if state.phase != Phase::InWorld {
                return Err(WorldRefusal::WrongPhase);
            }
            let Some(world_state) = state.world.as_mut() else {
                return Err(WorldRefusal::WrongPhase);
            };
            if world_state.game.is_cancelled() {
                // The world connection this token was issued on has ended; so has the token.
                world_state.mapdata = None;
                return Err(WorldRefusal::WorldConnectionEnded);
            }
            let Some((expected, expected_nonce)) = world_state.mapdata.as_ref() else {
                return Err(WorldRefusal::TokenUsed);
            };
            // Both comparisons run before either result is looked at.
            let token_ok = expected.matches(token);
            let nonce_ok = expected_nonce.matches(nonce);
            if !(token_ok & nonce_ok) {
                return Err(WorldRefusal::Mismatch);
            }
            world_state.mapdata = None;
            let found = (
                world_state.entity,
                world_state.game.clone(),
                world_state.world_data_sent.clone(),
                world_state.map_inbox.take(),
            );
            state.world_conns += 1;
            found
        };
        Ok(MapDataGrant {
            _guard: WorldGuard {
                registry: self.clone(),
                session: Arc::clone(&session),
            },
            session,
            entity,
            game,
            world_data_sent,
            map_inbox,
        })
    }

    /// Starts `session`'s change to the world `to`: its next world login is for `to`, and its open
    /// world connection is handed `transfer` to send, after which it closes its map data and
    /// itself ([`Departure`]).
    /// Returns the assignment it leaves. Refused, and nothing changes, when the session is not in
    /// a world with a world connection open.
    pub(crate) fn change_world(
        &self,
        session: &Arc<Session>,
        to: Assignment,
        transfer: RawMessage,
    ) -> Result<Assignment, ChangeRefusal> {
        let departure = {
            let state = lock(&session.state);
            if state.phase != Phase::InWorld {
                return Err(ChangeRefusal::NotInWorld);
            }
            let Some(world) = state
                .world
                .as_ref()
                .filter(|world| !world.game.is_cancelled())
            else {
                return Err(ChangeRefusal::NoWorldConnection);
            };
            Arc::clone(&world.departure)
        };
        let from = std::mem::replace(&mut *lock(&session.assignment), to);
        session.set_loaded(false);
        departure.leave(transfer);
        info!(
            session = session.id,
            account = %session.account.id,
            from = %from.world,
            to = %session.assignment().world,
            "world change: the transfer goes out on the old world"
        );
        self.publish_status();
        Ok(from)
    }

    /// Ends `session` if it is still current: removes it, wipes its tokens and closes its
    /// connections.
    pub(crate) fn end(&self, session: &Arc<Session>, reason: &str) {
        {
            let mut slots = lock(&self.inner.slots);
            if let Some(slot) = slots.get_mut(&session.glyph)
                && slot
                    .session
                    .as_ref()
                    .is_some_and(|current| current.id == session.id)
            {
                slot.session = None;
                if slot.authenticating.is_none() {
                    slots.remove(&session.glyph);
                }
            }
        }
        self.finish(session, reason);
        self.publish_status();
    }

    /// Marks a session over (already removed from its slot or replaced).
    fn finish(&self, session: &Arc<Session>, reason: &str) {
        let was_live = {
            let mut state = lock(&session.state);
            let was_live = state.phase != Phase::Ended;
            state.phase = Phase::Ended;
            state.resp1 = None;
            if let Some(world) = state.world.as_mut() {
                world.mapdata = None;
            }
            was_live
        };
        session.cancel.cancel();
        if was_live {
            info!(
                session = session.id,
                account = %session.account.id,
                reason,
                "session ended"
            );
        }
    }

    /// What `account deny` does to live state, after the store change: revokes a login of
    /// Glyph account `glyph` that is past its store check (its [`Registry::complete_login`]
    /// then fails), then ends every session of local account `account`. Returns how many
    /// sessions ended. The order matters: a login completing between the two steps is revoked
    /// already, and one completed before is ended.
    pub(crate) fn deny(&self, glyph: Option<u64>, account: AccountId, reason: &str) -> usize {
        if let Some(glyph) = glyph {
            let mut slots = lock(&self.inner.slots);
            if let Some(slot) = slots.get_mut(&glyph) {
                slot.authenticating = None;
            }
        }
        self.end_account(account, reason)
    }

    /// Ends every session of local account `account`; returns how many there were.
    pub(crate) fn end_account(&self, account: AccountId, reason: &str) -> usize {
        let sessions: Vec<Arc<Session>> = lock(&self.inner.slots)
            .values()
            .filter_map(|slot| slot.session.clone())
            .filter(|session| session.account.id == account)
            .collect();
        for session in &sessions {
            self.end(session, reason);
        }
        sessions.len()
    }

    /// The session of local account `account` once its world login succeeded; `None` when it
    /// has none.
    pub(crate) fn in_world(&self, account: AccountId) -> Option<Arc<Session>> {
        lock(&self.inner.slots)
            .values()
            .filter_map(|slot| slot.session.clone())
            .find(|session| session.account.id == account && session.phase() == Phase::InWorld)
    }

    /// Every session whose world login succeeded, oldest first.
    pub(crate) fn in_world_sessions(&self) -> Vec<Arc<Session>> {
        let mut sessions: Vec<Arc<Session>> = lock(&self.inner.slots)
            .values()
            .filter_map(|slot| slot.session.clone())
            .filter(|session| session.phase() == Phase::InWorld)
            .collect();
        sessions.sort_by_key(|session| session.id);
        sessions
    }

    /// Ends every session (shutdown).
    pub(crate) fn end_all(&self, reason: &str) {
        let sessions: Vec<Arc<Session>> = lock(&self.inner.slots)
            .values()
            .filter_map(|slot| slot.session.clone())
            .collect();
        for session in &sessions {
            self.end(session, reason);
        }
    }

    /// Every current session, oldest first.
    pub(crate) fn summaries(&self) -> Vec<SessionSummary> {
        let mut sessions: Vec<Arc<Session>> = lock(&self.inner.slots)
            .values()
            .filter_map(|slot| slot.session.clone())
            .collect();
        sessions.sort_by_key(|session| session.id);
        sessions
            .iter()
            .map(|session| SessionSummary {
                account: session.account.clone(),
                world_name: (session.phase() == Phase::InWorld)
                    .then(|| session.assignment().world_name),
                started: session.started,
            })
            .collect()
    }

    fn publish_status(&self) {
        let (sessions, in_world) = {
            let slots = lock(&self.inner.slots);
            let sessions: Vec<Arc<Session>> = slots
                .values()
                .filter_map(|slot| slot.session.clone())
                .collect();
            let in_world = sessions
                .iter()
                .filter(|session| session.phase() == Phase::InWorld)
                .count();
            (sessions.len(), in_world)
        };
        self.inner.notifier.status(&format!(
            "serving: {sessions} session(s), {in_world} in a world"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::NoopNotifier;

    const GLYPH: u64 = 918_273_645_546;

    fn registry() -> Registry {
        Registry::new(Arc::new(NoopNotifier))
    }

    fn account() -> AccountInfo {
        AccountInfo {
            id: AccountId(3),
            label: Some("Tester".to_owned()),
        }
    }

    fn hub() -> Assignment {
        Assignment {
            world: WorldId(1),
            world_name: "hub".to_owned(),
        }
    }

    #[test]
    fn a_second_login_is_refused_while_the_first_awaits_its_world_login() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        assert_eq!(registry.begin_login(GLYPH, 2).err(), Some(LoginBusy));
        let (session, _as_guard, _resp1) =
            registry.complete_login(claim, account(), hub()).unwrap();
        assert_eq!(session.phase(), Phase::AwaitingWorld);
        assert_eq!(registry.begin_login(GLYPH, 3).err(), Some(LoginBusy));
        // Another account is independent.
        assert!(registry.begin_login(GLYPH + 1, 4).is_ok());
    }

    #[test]
    fn a_dropped_claim_frees_the_account() {
        let registry = registry();
        drop(registry.begin_login(GLYPH, 1).unwrap());
        assert!(registry.begin_login(GLYPH, 2).is_ok());
    }

    #[test]
    fn the_resp1_token_serves_every_world_login_of_the_session() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, _as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        assert!(registry.awaiting_world(GLYPH, WorldId(1)));
        assert!(!registry.awaiting_world(GLYPH, WorldId(2)));
        assert_eq!(
            registry
                .world_login(GLYPH, WorldId(1), *resp1 ^ 1, 7, 100)
                .err(),
            Some(WorldRefusal::Mismatch)
        );
        assert_eq!(
            registry
                .world_login(GLYPH, WorldId(2), *resp1, 7, 100)
                .err(),
            Some(WorldRefusal::WrongWorld)
        );
        let first = registry
            .world_login(GLYPH, WorldId(1), *resp1, 7, 100)
            .unwrap();
        assert_eq!(session.phase(), Phase::InWorld);
        // After a world change the client logs in again with the same token (S1); the new world
        // connection replaces the old one, whose map-data token dies with it.
        let old_token = *first.login_finished;
        let grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 9, 101)
            .unwrap();
        assert!(first.game.is_cancelled(), "the old world connection closes");
        assert!(!grant.game.is_cancelled());
        assert_eq!(
            registry
                .world_login(GLYPH, WorldId(1), *resp1 ^ 1, 7, 100)
                .err(),
            Some(WorldRefusal::Mismatch),
            "a wrong token is still refused"
        );
        assert_eq!(
            registry
                .mapdata_login(GLYPH, WorldId(1), 7, old_token)
                .err(),
            Some(WorldRefusal::Mismatch),
            "the replaced login's map-data token is gone"
        );
        drop(first);
        assert_eq!(session.phase(), Phase::InWorld, "the new login keeps it");
        let nonce = 9;
        let token = *grant.login_finished;
        assert_eq!(
            registry.mapdata_login(GLYPH, WorldId(1), 8, token).err(),
            Some(WorldRefusal::Mismatch),
            "wrong nonce"
        );
        assert_eq!(
            registry
                .mapdata_login(GLYPH, WorldId(1), nonce, token ^ 1)
                .err(),
            Some(WorldRefusal::Mismatch),
            "wrong token"
        );
        let mut mapdata = registry
            .mapdata_login(GLYPH, WorldId(1), nonce, token)
            .unwrap();
        assert_eq!(mapdata.entity, 101);
        // The map data waits for the world connection's WORLD_DATA.
        assert!(!mapdata.world_data_sent.is_cancelled());
        grant.world_data_sent.cancel();
        assert!(mapdata.world_data_sent.is_cancelled());
        // What the world host queues on the grant's map outbox reaches this map-data login.
        let ping = crate::protocol::mapdata_ping(None);
        let pushed = grant
            .map_outbox
            .push_frame(vec![ping.clone()], crate::world::host::Delivery::Reliable);
        assert_eq!(pushed, crate::world::host::Pushed::Queued);
        let inbox = mapdata
            .map_inbox
            .as_mut()
            .expect("the first login gets the inbox");
        assert_eq!(
            futures::FutureExt::now_or_never(inbox.recv()).flatten(),
            Some(vec![ping])
        );
        assert_eq!(
            registry
                .mapdata_login(GLYPH, WorldId(1), nonce, token)
                .err(),
            Some(WorldRefusal::TokenUsed)
        );
        // The token dies with the session.
        registry.end(&session, "test");
        assert_eq!(
            registry
                .world_login(GLYPH, WorldId(1), *resp1, 7, 102)
                .err(),
            Some(WorldRefusal::NoSession)
        );
    }

    #[test]
    fn closing_the_as_connection_before_the_world_login_ends_the_session() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        drop(as_guard);
        assert_eq!(session.phase(), Phase::Ended);
        assert!(session.cancel.is_cancelled());
        assert_eq!(
            registry.world_login(GLYPH, WorldId(1), *resp1, 1, 1).err(),
            Some(WorldRefusal::NoSession)
        );
        assert!(registry.begin_login(GLYPH, 2).is_ok());
    }

    #[test]
    fn in_world_the_session_outlives_the_as_connection_until_the_last_connection() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 1, 1)
            .unwrap();
        drop(as_guard);
        assert_eq!(session.phase(), Phase::InWorld);
        assert_eq!(registry.summaries()[0].world_name.as_deref(), Some("hub"));
        drop(grant);
        assert_eq!(session.phase(), Phase::Ended);
        assert!(registry.summaries().is_empty());
    }

    #[test]
    fn lines_wait_for_the_as_connection_and_in_world_finds_the_session() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, _as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let account_id = session.account.id;
        assert!(
            registry.in_world(account_id).is_none(),
            "not in a world yet"
        );
        let _grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 1, 1)
            .unwrap();
        let found = registry.in_world(account_id).unwrap();
        assert!(Arc::ptr_eq(&found, &session));
        // At most LINES_WAITING wait; the AS connection takes the queue once.
        let line = || RawMessage::empty(1);
        for _ in 0..LINES_WAITING {
            assert!(session.post_line(line()));
        }
        assert!(!session.post_line(line()), "the queue is full");
        let mut lines = session.take_lines().unwrap();
        assert!(session.take_lines().is_none());
        assert!(lines.try_recv().is_ok());
        assert!(session.post_line(line()));
        drop(lines);
        assert!(!session.post_line(line()), "the AS connection is gone");
    }

    #[test]
    fn a_completed_login_replaces_an_in_world_session() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (old, _old_as, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 1, 1)
            .unwrap();
        let claim = registry.begin_login(GLYPH, 2).unwrap();
        assert_eq!(
            old.phase(),
            Phase::InWorld,
            "not replaced before completion"
        );
        let (new, _new_as, _) = registry.complete_login(claim, account(), hub()).unwrap();
        assert_eq!(old.phase(), Phase::Ended);
        assert!(old.cancel.is_cancelled());
        assert!(
            grant.game.is_cancelled(),
            "the old world connection closes too"
        );
        assert_eq!(new.phase(), Phase::AwaitingWorld);
        drop(grant);
        assert_eq!(
            new.phase(),
            Phase::AwaitingWorld,
            "the old guard does not end the new session"
        );
        assert_eq!(registry.summaries().len(), 1);
    }

    #[test]
    fn a_deny_during_a_login_check_stops_that_login() {
        let registry = registry();
        // The AS claimed the account and the store said "allowed"...
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        // ...then an admin denies the account before the login completes.
        assert_eq!(
            registry.deny(Some(GLYPH), AccountId(3), "the account was denied"),
            0
        );
        assert_eq!(
            registry.complete_login(claim, account(), hub()).err(),
            Some(CompleteError::Revoked),
            "a login checked before the deny must not complete after it"
        );
        assert!(registry.summaries().is_empty());
        assert_eq!(
            lock(&registry.inner.slots).len(),
            0,
            "the revoked claim leaves nothing behind"
        );
        // A later login is not blocked by the revoked one (the store refuses it).
        assert!(registry.begin_login(GLYPH, 2).is_ok());

        // A session that completed before the deny is ended by it.
        let registry = self::registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, _guard, _) = registry.complete_login(claim, account(), hub()).unwrap();
        assert_eq!(registry.deny(Some(GLYPH), AccountId(3), "denied"), 1);
        assert!(session.cancel.is_cancelled());
    }

    #[test]
    fn the_map_data_token_dies_with_its_world_connection() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, _as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 7, 100)
            .unwrap();
        let token = *grant.login_finished;
        // The world login ends (a failed send of WORLD_LOGIN_FINISHED, or the connection's end)
        // before the map-data connection came.
        drop(grant);
        assert_eq!(
            session.phase(),
            Phase::InWorld,
            "the AS connection is still open"
        );
        assert_eq!(
            registry.mapdata_login(GLYPH, WorldId(1), 7, token).err(),
            Some(WorldRefusal::WorldConnectionEnded)
        );
    }

    #[test]
    fn end_account_and_debug() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, _guard, _) = registry.complete_login(claim, account(), hub()).unwrap();
        assert!(!format!("{session:?}").contains(&GLYPH.to_string()));
        assert_eq!(registry.end_account(AccountId(3), "denied"), 1);
        assert!(session.cancel.is_cancelled());
        assert_eq!(registry.end_account(AccountId(3), "denied"), 0);
    }
}
