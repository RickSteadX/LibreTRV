//! The session registry: who is logged in, with which tokens, in memory only.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime};

use libretrv_codec::RawMessage;
use libretrv_store::{AccountId, WorldId, mask_glyph_id};
use libretrv_world::clubs::ClubId;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::info;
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
    /// In libre mode, the SHA-256 of the login ticket's token: every world login of the session
    /// must carry the same ticket ([`Registry::world_login`]).
    pub(crate) ticket: Option<[u8; 32]>,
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
    /// The name the player chose at this login ([`Session::set_chosen_name`]).
    chosen_name: OnceLock<String>,
    /// The world its next world login goes to; a world change moves it
    /// ([`Registry::change_world`]).
    assignment: Mutex<Assignment>,
    pub(crate) started: SystemTime,
    /// A random tag for the telemetry's pairing of the session's connections
    /// (`crate::telemetry`): in memory only, never logged and never written.
    pub(crate) tag: u64,
    /// Cancelled when the session ends; every connection of the session watches it.
    pub(crate) cancel: CancellationToken,
    /// Lines from elsewhere in trvd for this session's client, which its AS connection sends
    /// ([`Session::post_line`]).
    lines: AsQueue<RawMessage>,
    /// What a world change sends on its AS connection, frame by frame ([`Session::post_travel`]),
    /// kept apart from the lines so that chat lines never crowd out a world assignment.
    travel: AsQueue<Vec<RawMessage>>,
    /// Where an admin's `world.tp` puts the player once it enters its next world.
    arrival: Mutex<Option<[f32; 3]>>,
    /// The portal key of the world its last world change left ([`Session::set_left`]).
    left: Mutex<String>,
    /// Whether its client has loaded its world ([`Session::set_loaded`]).
    loaded: AtomicBool,
    /// Whether its client logged out (`AUTH_LOGOUT`), a clean end: its next login goes where any
    /// login goes, not back to the world it left (`crate::server::Shared::left_world`).
    logged_out: AtomicBool,
    /// The global chat channels its client joined, at most data/chat_spam.yaml's `channels.most`
    /// (their names hold the player's name: never logged).
    channels: Mutex<Vec<String>>,
    /// The club chat channels its client was joined to, each with the club's name it was joined
    /// under (`crate::clubs`), kept apart from the global ones and not counted in
    /// data/chat_spam.yaml's `channels.most`.
    club_channels: Mutex<BTreeMap<ClubId, String>>,
    /// When its chat pace is whole again ([`Session::pace_chat_line`]); `None` while it is.
    chat_paced_until: Mutex<Option<Instant>>,
    /// Its last chat lines, for the repeat filter ([`Session::repeats_line`]).
    chat_recent: Mutex<crate::chat_spam::Recent>,
    /// The account whose whisper reached its client last, whom `/reply` answers
    /// (`crate::chat::whisper`).
    last_whisperer: Mutex<Option<AccountId>>,
    /// Whether its client asked for do-not-disturb (`/dnd`): whispers to it are refused.
    dnd: AtomicBool,
    /// Whether its client marked itself offline (`/hide`, `SD_SET_PRESENCE {0: 0}`): it is
    /// offline to the others' whispers and channel lists.
    hidden: AtomicBool,
    /// The language its client said it plays in (`SD_SET_LANGUAGE`), a two-letter code; the word
    /// list's at the login until it says ([`Session::set_language`]).
    language: Mutex<String>,
    /// The social state `crate::friends` keeps for the session: whom it ignores, the invites it
    /// holds, whom it reported, its invites' pace.
    pub(crate) social: Mutex<Social>,
    /// The chat mutes of its account in force (`crate::moderation`): read at the login, set by
    /// an admin's `account.mute`.
    mutes: Mutex<Vec<crate::moderation::Mute>>,
    /// The address its AS connection came from (`crate::moderation`'s deny list ends the
    /// sessions of a denied one); in memory only, never logged.
    address: Mutex<Option<std::net::IpAddr>>,
    state: Mutex<State>,
}

/// What `crate::friends` keeps of a session, in memory only.
#[derive(Debug, Default)]
pub(crate) struct Social {
    /// The accounts its player ignores (the store's ignores, read at the login): their whispers
    /// are refused.
    pub(crate) ignored: std::collections::BTreeSet<AccountId>,
    /// The world invites it got and may still answer with a join: the inviter and when the
    /// invite lapses.
    pub(crate) invites: Vec<(AccountId, Instant)>,
    /// The accounts it reported for spam: one report each per session.
    pub(crate) reported: std::collections::BTreeSet<AccountId>,
    /// When it may invite again.
    pub(crate) next_invite: Option<Instant>,
    /// The PvP team invites it got and may still answer: the invite, the inviter and when the
    /// invite lapses (`crate::pvp_teams`).
    pub(crate) pvp_invites: Vec<(i64, AccountId, Instant)>,
    /// Its PvP team's other players (`crate::pvp_teams`).
    pub(crate) pvp_mates: std::collections::BTreeSet<AccountId>,
    /// The PvP team invite it accepted last and its inviter, whose match its
    /// `OnJoinPVPResponse` asks for (`crate::pvp_teams`).
    pub(crate) pvp_accepted: Option<(i64, AccountId)>,
}

/// A session's random tag ([`Session::tag`]); 0 when no random bytes could be had, which only
/// makes the telemetry's pairing coarser.
fn random_tag() -> u64 {
    let mut bytes = [0u8; 8];
    match crate::token::fill_random(&mut bytes) {
        Ok(()) => u64::from_le_bytes(bytes),
        Err(_) => 0,
    }
}

/// Most lines waiting for a session's AS connection ([`Session::post_line`]).
pub(crate) const LINES_WAITING: usize = 16;

/// Most frames of world changes waiting for a session's AS connection ([`Session::post_travel`]);
/// a change sends two, a refusal one.
pub(crate) const TRAVEL_WAITING: usize = 8;

/// A session's queue for its AS connection: the sending side, and the receiving side until the
/// AS connection takes it.
struct AsQueue<T> {
    tx: mpsc::Sender<T>,
    rx: Mutex<Option<mpsc::Receiver<T>>>,
}

impl<T> AsQueue<T> {
    fn new(capacity: usize) -> Self {
        let (tx, rx) = mpsc::channel(capacity);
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
/// ([`WorldGrant::departure`]): the `WORLD_TRANSFER` to send, in the official order.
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

    /// Hands the world connection `transfer` to send.
    fn leave(&self, transfer: RawMessage) {
        *lock(&self.transfer) = Some(transfer);
        self.go.cancel();
    }

    /// Whether a world change already went to the world connection: it takes one alone.
    fn started(&self) -> bool {
        self.go.is_cancelled()
    }
}

impl Session {
    /// The display name the player goes by: the one chosen at this login, else the account's.
    pub(crate) fn label(&self) -> Option<&str> {
        let chosen = self.chosen_name.get();
        chosen.or(self.account.label.as_ref()).map(String::as_str)
    }

    /// The player chose `name` at this login's name prompt, and the store took it.
    pub(crate) fn set_chosen_name(&self, name: &str) {
        self.chosen_name.get_or_init(|| name.to_owned());
    }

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

    /// Marks that its client logged out ([`Session::logged_out`]).
    pub(crate) fn set_logged_out(&self) {
        self.logged_out.store(true, Ordering::Relaxed);
    }

    /// Whether its client logged out (`AUTH_LOGOUT`), a clean end.
    pub(crate) fn logged_out(&self) -> bool {
        self.logged_out.load(Ordering::Relaxed)
    }

    /// Notes the portal key of the world a world change left, which an adventure2 world's entry
    /// reads (a level switch's order, `crate::world::Instance::entry`).
    pub(crate) fn set_left(&self, key: String) {
        *lock(&self.left) = key;
    }

    /// The portal key of the world its last world change left; empty before one.
    pub(crate) fn left(&self) -> String {
        lock(&self.left).clone()
    }

    /// Takes the position [`Session::set_arrival`] left, once.
    pub(crate) fn take_arrival(&self) -> Option<[f32; 3]> {
        lock(&self.arrival).take()
    }

    /// Whether its client has loaded the world it is in. Set at its first `MovementUpdate` after
    /// it entered, cleared at each world login and world change. An admin's `world.tp` waits for
    /// it, as a change while the client loads made it quit.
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

    /// Counts one chat line against its pace, `limits.burst` lines at once and one more each
    /// `limits.refill` (a token bucket kept as the time it is whole again): `false`, and nothing
    /// is counted, for a line past it.
    pub(crate) fn pace_chat_line(&self, limits: &crate::ChatLimits) -> bool {
        let now = Instant::now();
        let mut until = lock(&self.chat_paced_until);
        let next = until.filter(|until| *until > now).unwrap_or(now) + limits.refill;
        if next > now + limits.refill.saturating_mul(limits.burst) {
            return false;
        }
        *until = Some(next);
        true
    }

    /// Whether the chat line `text` repeats one of its last relayed (`crate::chat_spam::Recent`).
    pub(crate) fn repeats_line(&self, text: &str) -> bool {
        lock(&self.chat_recent).repeats(text, Instant::now())
    }

    /// Keeps the chat line `text`, relayed now, for [`Session::repeats_line`].
    pub(crate) fn keep_line(&self, text: &str) {
        lock(&self.chat_recent).keep(text, Instant::now());
    }

    /// The account whose whisper reached its client last ([`Session::whispered_by`]).
    pub(crate) fn last_whisperer(&self) -> Option<AccountId> {
        *lock(&self.last_whisperer)
    }

    /// Notes that `account`'s whisper reached its client.
    pub(crate) fn whispered_by(&self, account: AccountId) {
        *lock(&self.last_whisperer) = Some(account);
    }

    /// Whether its client is in do-not-disturb mode ([`Session::set_dnd`]).
    pub(crate) fn dnd(&self) -> bool {
        self.dnd.load(Ordering::Relaxed)
    }

    /// Notes its client's do-not-disturb mode.
    pub(crate) fn set_dnd(&self, on: bool) {
        self.dnd.store(on, Ordering::Relaxed);
    }

    /// The language its client plays in ([`Session::set_language`]).
    pub(crate) fn language(&self) -> String {
        lock(&self.language).clone()
    }

    /// Notes the language its client plays in; whether it changed.
    pub(crate) fn set_language(&self, language: &str) -> bool {
        let mut held = lock(&self.language);
        let changed = *held != language;
        language.clone_into(&mut held);
        changed
    }

    /// Whether its client marked itself offline ([`Session::set_hidden`]).
    pub(crate) fn hidden(&self) -> bool {
        self.hidden.load(Ordering::Relaxed)
    }

    /// Notes whether its client marked itself offline.
    pub(crate) fn set_hidden(&self, hidden: bool) {
        self.hidden.store(hidden, Ordering::Relaxed);
    }

    /// Notes that its client left the global chat channel `name`: `false` when it had not joined
    /// it.
    pub(crate) fn leave_channel(&self, name: &str) -> bool {
        let mut channels = lock(&self.channels);
        let before = channels.len();
        channels.retain(|joined| joined != name);
        channels.len() != before
    }

    /// Notes that its client joined the global chat channel `name`: `false`, and nothing is
    /// noted, when it already keeps data/chat_spam.yaml's `channels.most` others.
    pub(crate) fn join_channel(&self, name: &str) -> bool {
        let mut channels = lock(&self.channels);
        if channels.iter().any(|joined| joined == name) {
            return true;
        }
        if channels.len() >= crate::chat_spam::data().channels.most {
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
            .filter(|joined| joined.starts_with(crate::protocol::GLOBAL_CHANNEL_PREFIX))
            .find(|joined| channel_language(joined) == language)
            .cloned()
    }

    /// The first global chat channel its client joined, which the server-wide lines name
    /// (`crate::broadcasts`).
    pub(crate) fn first_global_channel(&self) -> Option<String> {
        lock(&self.channels)
            .iter()
            .find(|joined| joined.starts_with(crate::protocol::GLOBAL_CHANNEL_PREFIX))
            .cloned()
    }

    /// Notes that its client was joined to `club`'s chat channel under the club's name `shown`.
    pub(crate) fn join_club_channel(&self, club: ClubId, shown: &str) {
        lock(&self.club_channels).insert(club, shown.to_owned());
    }

    /// Notes that its client is out of `club`'s chat channel.
    pub(crate) fn leave_club_channel(&self, club: ClubId) {
        lock(&self.club_channels).remove(&club);
    }

    /// The club chat channels its client was joined to, each with the name it was joined under.
    /// Replaces its account's chat mutes in force (`crate::moderation`).
    pub(crate) fn set_mutes(&self, mutes: Vec<crate::moderation::Mute>) {
        *lock(&self.mutes) = mutes;
    }

    /// The mute that keeps its player from speaking in `channel` now, the longest first; `None`
    /// when it may speak there. Mutes past their end drop out.
    pub(crate) fn muted(
        &self,
        channel: libretrv_store::MuteChannel,
    ) -> Option<crate::moderation::Mute> {
        let now = time::OffsetDateTime::now_utc();
        let mut mutes = lock(&self.mutes);
        mutes.retain(|mute| mute.ends.is_none_or(|end| end > now));
        mutes
            .iter()
            .filter(|mute| mute.channel.is_none_or(|only| only == channel))
            .max_by_key(|mute| {
                mute.ends
                    .map_or(i128::MAX, |end| end.unix_timestamp_nanos())
            })
            .cloned()
    }

    pub(crate) fn club_channels(&self) -> BTreeMap<ClubId, String> {
        lock(&self.club_channels).clone()
    }

    /// Keeps the address its AS connection came from.
    pub(crate) fn set_address(&self, address: std::net::IpAddr) {
        *lock(&self.address) = Some(address);
    }

    /// The address its AS connection came from, once it logged in.
    pub(crate) fn address(&self) -> Option<std::net::IpAddr> {
        *lock(&self.address)
    }
}

/// The language of a global chat channel, the part of its name after its last `#`
/// (`Global_<name>#<language>`, seen);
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
    #[error("a world change of the session is under way")]
    ChangeUnderWay,
}

/// The right to finish a login for one account; dropping it without
/// [`Registry::complete_reserved`] gives the account back.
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

/// A session's id and `AUTH_RESP1` token drawn before the session is made: a login held at a
/// sign-up gate (`crate::signup`) sends its RESP1 first and makes its session after the gate.
pub(crate) struct Reserved {
    pub(crate) id: u64,
    resp1: Token,
}

impl Reserved {
    /// The RESP1 token's value, as `AUTH_RESP1` carries it.
    pub(crate) fn resp1(&self) -> Zeroizing<i64> {
        Zeroizing::new(self.resp1.as_i64())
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

    /// A session id and RESP1 token for a login whose session is made later
    /// ([`Registry::complete_reserved`]).
    pub(crate) fn reserve(&self) -> Result<Reserved, RandomError> {
        Ok(Reserved {
            resp1: Token::positive_i63()?,
            id: self.inner.next_id.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Accepts the claimed login: a new session awaiting its world login replaces (and ends)
    /// any older session of the account; fails with [`CompleteError::Revoked`] after a deny.
    #[cfg(test)]
    pub(crate) fn complete_login(
        &self,
        claim: LoginClaim,
        account: AccountInfo,
        assignment: Assignment,
    ) -> Result<(Arc<Session>, AsGuard, Zeroizing<i64>), CompleteError> {
        let reserved = self.reserve()?;
        let resp1 = reserved.resp1();
        let (session, guard) = self.complete_reserved(claim, account, assignment, reserved)?;
        Ok((session, guard, resp1))
    }

    /// Accepts the claimed login under the id and RESP1 token `reserved` drew: a new session
    /// awaiting its world login replaces (and ends) any older session of the account; fails with
    /// [`CompleteError::Revoked`] after a deny.
    pub(crate) fn complete_reserved(
        &self,
        mut claim: LoginClaim,
        account: AccountInfo,
        assignment: Assignment,
        reserved: Reserved,
    ) -> Result<(Arc<Session>, AsGuard), CompleteError> {
        let Reserved { id, resp1 } = reserved;
        let session = Arc::new(Session {
            id,
            glyph: claim.glyph,
            account,
            chosen_name: OnceLock::new(),
            assignment: Mutex::new(assignment),
            started: SystemTime::now(),
            tag: random_tag(),
            cancel: CancellationToken::new(),
            lines: AsQueue::new(LINES_WAITING),
            travel: AsQueue::new(TRAVEL_WAITING),
            arrival: Mutex::new(None),
            left: Mutex::new(String::new()),
            loaded: AtomicBool::new(false),
            logged_out: AtomicBool::new(false),
            channels: Mutex::new(Vec::new()),
            club_channels: Mutex::new(BTreeMap::new()),
            chat_paced_until: Mutex::new(None),
            chat_recent: Mutex::default(),
            last_whisperer: Mutex::new(None),
            dnd: AtomicBool::new(false),
            hidden: AtomicBool::new(false),
            language: Mutex::new(libretrv_world::words::WordList::builtin().language.clone()),
            social: Mutex::new(Social::default()),
            mutes: Mutex::new(Vec::new()),
            address: Mutex::new(None),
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
            let mut replaced = Vec::from_iter(slot.session.replace(Arc::clone(&session)));
            // A sign-up that a setup code moved onto the account (`crate::signup`) plays under
            // the client id it signed up with, in another slot.
            slots.retain(|&glyph, slot| {
                let same = |old: &mut Arc<Session>| old.account.id == session.account.id;
                if glyph != claim.glyph {
                    replaced.extend(slot.session.take_if(same));
                }
                slot.session.is_some() || slot.authenticating.is_some()
            });
            replaced
        };
        claim.done = true;
        for old in &replaced {
            self.finish(old, "replaced by a new login of the account");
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
        Ok((session, guard))
    }

    fn current(&self, glyph: u64) -> Option<Arc<Session>> {
        lock(&self.inner.slots)
            .get(&glyph)
            .and_then(|slot| slot.session.clone())
    }

    /// Checks `WORLD_LOGIN`: the session of `glyph` must be assigned to `world`, and
    /// `presented` must be its `AUTH_RESP1` token. In libre mode, `ticket` must be the
    /// digest of its login ticket's token. On success the session is in world and the
    /// map-data token issued.
    pub(crate) fn world_login(
        &self,
        glyph: u64,
        world: WorldId,
        presented: i64,
        nonce: i64,
        entity: u64,
        ticket: Option<[u8; 32]>,
    ) -> Result<WorldGrant, WorldRefusal> {
        let session = self.current(glyph).ok_or(WorldRefusal::NoSession)?;
        if session.assignment().world != world {
            return Err(WorldRefusal::WrongWorld);
        }
        if ticket.is_some() && ticket != session.account.ticket {
            return Err(WorldRefusal::Mismatch);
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
    /// world connection is handed `transfer` to send ([`Departure`]). Returns the world it leaves,
    /// and what is cancelled once the client has the transfer and that world's map data is closed
    /// ([`WorldGrant::game`]).
    pub(crate) fn change_world(
        &self,
        session: &Arc<Session>,
        to: Assignment,
        transfer: RawMessage,
    ) -> Result<(Assignment, CancellationToken), ChangeRefusal> {
        let (from, left) = {
            // Under the state's lock, so that of two changes at once one alone starts.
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
            if world.departure.started() {
                return Err(ChangeRefusal::ChangeUnderWay);
            }
            let from = std::mem::replace(&mut *lock(&session.assignment), to);
            session.set_loaded(false);
            world.departure.leave(transfer);
            (from, world.game.clone())
        };
        info!(
            session = session.id,
            account = %session.account.id,
            from = %from.world,
            to = %session.assignment().world,
            "world change: the transfer goes out on the old world"
        );
        self.publish_status();
        Ok((from, left))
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

    /// What `account deny` and a ban do to live state, after the store change: revokes a login of
    /// Glyph account `glyph` that is past its store check, then ends every session of `account`.
    /// Returns how many sessions ended.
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

    /// The worlds the live sessions are assigned to, those on their way among them.
    pub(crate) fn assigned_worlds(&self) -> std::collections::BTreeSet<WorldId> {
        let slots = lock(&self.inner.slots);
        let sessions = slots.values().filter_map(|slot| slot.session.as_ref());
        let live = sessions.filter(|session| session.phase() != Phase::Ended);
        live.map(|session| session.assignment().world).collect()
    }

    /// How many live sessions are assigned to `world`, those on their way among them.
    pub(crate) fn assigned_count(&self, world: WorldId) -> usize {
        let slots = lock(&self.inner.slots);
        let sessions = slots.values().filter_map(|slot| slot.session.as_ref());
        let live = sessions.filter(|session| session.phase() != Phase::Ended);
        live.filter(|session| session.assignment().world == world)
            .count()
    }

    /// Every live session, those still on their way to a world among them, oldest first.
    pub(crate) fn live_sessions(&self) -> Vec<Arc<Session>> {
        let mut sessions: Vec<Arc<Session>> = lock(&self.inner.slots)
            .values()
            .filter_map(|slot| slot.session.clone())
            .filter(|session| session.phase() != Phase::Ended)
            .collect();
        sessions.sort_by_key(|session| session.id);
        sessions
    }

    /// The live session of local account `account`, whatever its phase.
    pub(crate) fn of_account(&self, account: AccountId) -> Option<Arc<Session>> {
        lock(&self.inner.slots)
            .values()
            .filter_map(|slot| slot.session.clone())
            .find(|session| session.account.id == account && session.phase() != Phase::Ended)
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
                account: AccountInfo {
                    label: session.label().map(str::to_owned),
                    ..session.account.clone()
                },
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
            ticket: None,
        }
    }

    fn hub() -> Assignment {
        Assignment {
            world: WorldId(1),
            world_name: "hub".to_owned(),
        }
    }

    #[test]
    fn second_login_refused_while_pending() {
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
    fn other_world_login_refused() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (_session, _as_guard, resp1) =
            registry.complete_login(claim, account(), hub()).unwrap();
        let refused = registry.world_login(GLYPH, WorldId(2), *resp1, 7, 100, None);
        assert_eq!(refused.err(), Some(WorldRefusal::WrongWorld));
        let grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 7, 100, None)
            .unwrap();
        let token = *grant.login_finished;
        let refused = registry.mapdata_login(GLYPH, WorldId(2), 7, token);
        assert_eq!(refused.err(), Some(WorldRefusal::WrongWorld));
    }

    #[test]
    fn early_as_close_ends_session() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        drop(as_guard);
        assert_eq!(session.phase(), Phase::Ended);
        assert!(session.cancel.is_cancelled());
        assert_eq!(
            registry
                .world_login(GLYPH, WorldId(1), *resp1, 1, 1, None)
                .err(),
            Some(WorldRefusal::NoSession)
        );
        assert!(registry.begin_login(GLYPH, 2).is_ok());
    }

    #[test]
    fn in_world_session_outlives_as() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 1, 1, None)
            .unwrap();
        drop(as_guard);
        assert_eq!(session.phase(), Phase::InWorld);
        assert_eq!(registry.summaries()[0].world_name.as_deref(), Some("hub"));
        drop(grant);
        assert_eq!(session.phase(), Phase::Ended);
        assert!(registry.summaries().is_empty());
    }

    #[test]
    fn lines_wait_for_as_connection() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, _as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let account_id = session.account.id;
        assert!(
            registry.in_world(account_id).is_none(),
            "not in a world yet"
        );
        let _grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 1, 1, None)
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
    fn completed_login_replaces_session() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (old, _old_as, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 1, 1, None)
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

    /// A player who came back with a setup code plays under its sign-up's client id; its next
    /// login comes under the account's own.
    #[test]
    fn login_replaces_session_under_other_client_id() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH + 1, 1).unwrap();
        let (old, _old_as, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let _grant = registry
            .world_login(GLYPH + 1, WorldId(1), *resp1, 1, 1, None)
            .unwrap();
        let claim = registry.begin_login(GLYPH, 2).unwrap();
        let (new, _new_as, _) = registry.complete_login(claim, account(), hub()).unwrap();
        assert_eq!(old.phase(), Phase::Ended);
        assert_eq!(new.phase(), Phase::AwaitingWorld);
        assert_eq!(registry.summaries().len(), 1);
    }

    #[test]
    fn deny_during_check_stops_login() {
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

    /// A second world change while the first goes out is refused, and the first's target holds.
    #[test]
    fn concurrent_world_change_refused() {
        let registry = registry();
        let claim = registry.begin_login(GLYPH, 1).unwrap();
        let (session, _as_guard, resp1) = registry.complete_login(claim, account(), hub()).unwrap();
        let _grant = registry
            .world_login(GLYPH, WorldId(1), *resp1, 1, 1, None)
            .unwrap();
        let to = |id: i64| Assignment {
            world: WorldId(id),
            world_name: format!("w{id}"),
        };
        let transfer = || RawMessage::empty(1);
        assert!(registry.change_world(&session, to(2), transfer()).is_ok());
        assert_eq!(
            registry.change_world(&session, to(3), transfer()),
            Err(ChangeRefusal::ChangeUnderWay)
        );
        assert_eq!(session.assignment().world, WorldId(2));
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
