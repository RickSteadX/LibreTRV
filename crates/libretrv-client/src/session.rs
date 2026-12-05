//! The async driver: owns the connections, feeds the state machine, performs its actions.
//!
//! A session only does I/O while one of its methods runs. During login the step methods drive
//! it; in game, [`Session::poll_event`] and [`Session::next_event`] read every connection, answer
//! the AS keepalives and the map-data pings and hand out events, and [`Session::send_movement`]
//! sends. Poll regularly while in game, or the server's keepalives wait for their answers.
//!
//! Cancel safety: `poll_event`, `next_event` and `send_movement` can be dropped at any await
//! point (inside `tokio::select!`, under a timeout) without losing a received message, an event
//! or part of a frame. The login methods (`advance_to`, `step`, `login`) can be cancelled too, but
//! a connect they were in the middle of is lost, so drop the session after cancelling one.

use std::net::SocketAddr;
use std::time::Duration;

use libretrv_codec::{Anomaly, FieldsError, RawMessage, split_messages_hinted_with};
use libretrv_frame::{FrameConfig, FrameError, FramingKeys, Segment, Strictness};
use tokio::time::Instant;

use crate::choices::{self, Logout, Movement, NetEvent, NetParam, Vec3, WorldAddress};
use crate::config::{ClientConfig, Limits, Timeouts};
use crate::conn::Connection;
use crate::error::ClientError;
use crate::event::Event;
use crate::guard::{self, CheckedTarget};
use crate::machine::{Connect, Machine};
use crate::trace::{Conn, Stage, StageRecord, Trace};

/// What [`Session::close`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct CloseSummary {
    /// Milliseconds since the session started.
    pub elapsed_ms: u64,
    /// The stage the session was in.
    pub stage: Stage,
    /// Events dropped because the queue was full and never handed out.
    pub events_dropped: u64,
    /// Whether every connection finished its shutdown within the close timeout.
    pub clean: bool,
}

/// Frames and their bytes on the wire, headers included, one way on one connection kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Flow {
    /// Frames, empty lead frames too.
    pub frames: u64,
    /// Their bytes.
    pub bytes: u64,
}

/// Both ways on one connection kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Flows {
    /// What the client sent.
    pub sent: Flow,
    /// What it received.
    pub received: Flow,
}

/// What a session's connections carried since it was created, by kind, a world change's
/// connections added to the first's ([`Session::traffic`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Traffic {
    /// The AS connection.
    pub auth: Flows,
    /// The world connection.
    pub world: Flows,
    /// The map-data connection.
    pub mapdata: Flows,
}

impl Traffic {
    fn of(&mut self, conn: Conn) -> &mut Flows {
        match conn {
            Conn::As => &mut self.auth,
            Conn::World => &mut self.world,
            Conn::MapData => &mut self.mapdata,
        }
    }
}

impl Flow {
    fn add(&mut self, frames: usize, bytes: usize) {
        self.frames += frames as u64;
        self.bytes += bytes as u64;
    }
}

/// One input the driver waits for.
enum Input {
    Segment(Conn, Option<Result<Segment, FrameError>>),
    Timer,
    Deadline,
}

/// A test-client session against our own server.
///
/// ```no_run
/// # async fn demo(keys: libretrv_frame::FramingKeys) -> Result<(), libretrv_client::ClientError> {
/// use std::time::Duration;
/// use libretrv_client::{ClientConfig, Event, Session, TestIdentity};
///
/// let config = ClientConfig::new(TestIdentity::new(12_345_678)?, "STABLE-103-455");
/// let mut session = Session::connect("127.0.0.1:6560", keys, config).await?;
/// session.login().await?;
/// for record in &session.trace().stages {
///     println!("{} took {:?} ms", record.stage, record.duration_ms());
/// }
/// while let Some(event) = session.poll_event_for(Duration::from_secs(5)).await? {
///     if event.is_other_entity() {
///         println!("{event:?}");
///     }
/// }
/// session.close().await;
/// # Ok(()) }
/// ```
pub struct Session {
    keys: FramingKeys,
    frame_config: FrameConfig,
    timeouts: Timeouts,
    limits: Limits,
    as_target: CheckedTarget,
    machine: Machine,
    as_conn: Option<Connection>,
    world: Option<Connection>,
    mapdata: Option<Connection>,
    failed: bool,
    traffic: Traffic,
    /// The server's key exchange key ([`ClientConfig::key_exchange`]).
    key_exchange: Option<crate::KeyExchange>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("as_target", &self.as_target.display())
            .field("stage", &self.machine.current())
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// A session that will connect to `as_target` (already checked by the guard). No I/O yet;
    /// [`Session::login`] or [`Session::advance_to`] starts it.
    ///
    /// # Errors
    ///
    /// [`ClientError::Config`] for invalid settings.
    pub fn new(
        as_target: CheckedTarget,
        keys: FramingKeys,
        config: ClientConfig,
    ) -> Result<Self, ClientError> {
        config.validate()?;
        let frame_config = FrameConfig {
            strictness: Strictness::Strict,
            max_body_len: config.limits.max_body_len,
            max_inflated_len: config.limits.max_inflated_len,
            deflate_level: choices::DEFLATE_LEVEL,
        };
        Ok(Self {
            keys,
            frame_config,
            timeouts: config.timeouts,
            limits: config.limits,
            as_target,
            machine: Machine::new(&config, Instant::now()),
            as_conn: None,
            world: None,
            mapdata: None,
            failed: false,
            key_exchange: config.key_exchange.clone(),
            traffic: Traffic::default(),
        })
    }

    /// Checks `as_addr` (`ip:port`, `[ipv6]:port` or `host:port`) with the guard, resolving a
    /// host name once, and connects to the auth server.
    ///
    /// # Errors
    ///
    /// [`ClientError::Guard`] when the address is refused (the rule is named), otherwise any
    /// error of [`Session::advance_to`].
    pub async fn connect(
        as_addr: &str,
        keys: FramingKeys,
        config: ClientConfig,
    ) -> Result<Self, ClientError> {
        let target = guard::resolve(as_addr, config.timeouts.connect).await?;
        let mut session = Self::new(target, keys, config)?;
        session.advance_to(Stage::AsConnect).await?;
        Ok(session)
    }

    // state

    /// The first stage not yet reached ([`Stage::InGame`] once logged in).
    #[must_use]
    pub fn stage(&self) -> Stage {
        self.machine.current()
    }

    /// Whether the login is complete and the session still runs: false again once an error or
    /// the server ended it ([`Event::Disconnected`] with `session_ended`).
    #[must_use]
    pub fn is_in_game(&self) -> bool {
        self.machine.in_game() && !self.failed && !self.machine.ended()
    }

    /// The stage-by-stage record of the login so far.
    #[must_use]
    pub fn trace(&self) -> &Trace {
        self.machine.trace()
    }

    /// The record of one stage.
    #[must_use]
    pub fn stage_record(&self, stage: Stage) -> Option<&StageRecord> {
        self.machine.trace().stage(stage)
    }

    /// The player's own entity id, from `WORLD_LOCAL_PLAYER_LOADED`.
    #[must_use]
    pub fn own_entity_id(&self) -> Option<u64> {
        self.machine.own_entity()
    }

    /// Where the player is: the position in `WORLD_LOCAL_PLAYER_LOADED`, then the last one it
    /// sent with [`Session::send_movement`].
    #[must_use]
    pub fn own_position(&self) -> Option<Vec3> {
        self.machine.own_position()
    }

    /// Where the last portal the own player took (the server's `TeleportTo`) takes it, once:
    /// `None` until another. The player is not moved: its caller sends its movement there.
    pub fn take_teleport(&mut self) -> Option<Vec3> {
        self.machine.take_teleport()
    }

    /// The slots of the own player's container `wire` (a component of
    /// [`crate::choices::OWN_CONTAINERS`]) as `WORLD_LOCAL_PLAYER_LOADED` gave them; `None`
    /// before it came, or for a container its entity does not hold.
    #[must_use]
    pub fn own_container(&self, wire: u64) -> Option<&[crate::choices::HeldSlot]> {
        self.machine.own_container(wire)
    }

    /// The world address the auth server assigned (`NM_WORLD_INFO` field 1).
    #[must_use]
    pub fn world_address(&self) -> Option<&WorldAddress> {
        self.machine.world_address()
    }

    /// The world id the auth server assigned (`NM_WORLD_INFO` field 2), which the client joins
    /// as its channel in `WORLD_CHANNEL_JOIN`. Negative on the official server.
    #[must_use]
    pub fn world_id(&self) -> Option<i64> {
        self.machine.world_id()
    }

    /// The world kind the auth server assigned (`NM_WORLD_INFO` field 4: 10 for the hub, 12 for an
    /// adventure world on the official server).
    #[must_use]
    pub fn world_kind(&self) -> Option<u32> {
        self.machine.world_kind()
    }

    /// The first `WORLD_DATA` the world sent, as it came: the world's definition in field 1
    /// (trvd's `reading::parse_world_data` reads it).
    #[must_use]
    pub fn world_data(&self) -> Option<&RawMessage> {
        self.machine.world_data()
    }

    /// The origins of the columns the first `MAPDATA_COLUMN_MANIFEST` listed, `(x, z)` in blocks
    /// in the order listed, the columns the entry's map data sends (OBSERVED, once per map-data
    /// connection before the first `WORLD_MAP_DATA`).
    #[must_use]
    pub fn column_manifest(&self) -> Option<&[(i32, i32)]> {
        self.machine.column_manifest()
    }

    /// The chat channels the auth server joined the client to, in order, without those it left.
    #[must_use]
    pub fn chat_channels(&self) -> &[String] {
        self.machine.chat_channels()
    }

    /// The peer address of a connection, while it is open.
    #[must_use]
    pub fn peer(&self, conn: Conn) -> Option<SocketAddr> {
        self.conn_ref(conn).map(|c| c.peer)
    }

    /// Milliseconds since the session was created.
    #[must_use]
    pub fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.machine.started().elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The client's clock, in seconds since the session was created: the one `AUTH_PING` and
    /// `MovementUpdate` carry, so it times [`Event::PingAnswered`]'s round trip.
    #[must_use]
    pub fn clock(&self) -> f64 {
        choices::clock_seconds(self.machine.started().elapsed())
    }

    /// The frames and bytes every connection kind carried since the session was created.
    #[must_use]
    pub fn traffic(&self) -> Traffic {
        self.traffic
    }

    // login

    /// Runs the login until `target` is reached: every stage before it, in order, each within
    /// the stage timeout. Nothing of a later stage is sent. Returns at once when `target` is
    /// already reached.
    ///
    /// # Errors
    ///
    /// The first [`ClientError`] of the login; it is also recorded in the stage's trace record,
    /// and the session cannot continue afterwards ([`ClientError::Ended`]).
    pub async fn advance_to(&mut self, target: Stage) -> Result<(), ClientError> {
        if self.failed {
            return Err(ClientError::Ended);
        }
        // Always widen the range first: that also moves the stage marker past stages whose facts
        // came in while an earlier stage ran (a player loaded before WORLD_READY went out), so
        // `stage` and `step` keep up with the facts. `drive` returns at once when `target` is
        // already reached.
        self.machine.allow(target, Instant::now());
        let result = self.drive(target).await;
        if let Err(error) = &result {
            tracing::debug!(stage = %self.machine.current(), %error, "login stage failed");
            self.machine.fail(error, Instant::now());
            self.failed = true;
        }
        result
    }

    /// Runs the next login stage and returns the stage reached.
    ///
    /// # Errors
    ///
    /// As [`Session::advance_to`]; [`ClientError::WrongStage`] when already in game.
    pub async fn step(&mut self) -> Result<Stage, ClientError> {
        let stage = self.machine.current();
        if stage == Stage::InGame {
            return Err(ClientError::WrongStage {
                stage,
                what: "the login is complete",
            });
        }
        self.advance_to(stage).await?;
        Ok(stage)
    }

    /// Runs the whole login to [`Stage::InGame`] and returns the trace.
    ///
    /// # Errors
    ///
    /// As [`Session::advance_to`].
    pub async fn login(&mut self) -> Result<&Trace, ClientError> {
        self.advance_to(Stage::InGame).await?;
        Ok(self.machine.trace())
    }

    async fn drive(&mut self, target: Stage) -> Result<(), ClientError> {
        loop {
            self.run_actions().await?;
            self.seal_outgoing()?;
            self.flush_all().await?;
            if self.machine.reached(target) {
                return Ok(());
            }
            let stage = self.machine.current();
            let deadline = deadline_after(self.machine.stage_started(), self.timeouts.stage);
            match self.next_input(deadline).await {
                Input::Deadline => {
                    return Err(ClientError::Timeout {
                        stage,
                        waiting_for: self.machine.waiting_for(),
                        after: self.timeouts.stage,
                    });
                }
                input => self.handle(input)?,
            }
        }
    }

    async fn run_actions(&mut self) -> Result<(), ClientError> {
        while let Some(action) = self.machine.take_action() {
            let (conn, target) = match action {
                Connect::As => (Conn::As, self.as_target.clone()),
                Connect::World(address) => {
                    // A world change's new world: the old world's connections, if the server has
                    // not closed them yet, go first.
                    self.drop_connection(Conn::World);
                    self.drop_connection(Conn::MapData);
                    // A world address comes from the server: it passes the guard before any
                    // connection attempt, and a host name is resolved exactly once.
                    let target =
                        guard::resolve_host(&address.host, address.port, self.timeouts.connect)
                            .await?;
                    (Conn::World, target)
                }
                Connect::MapData => {
                    let peer = self
                        .world
                        .as_ref()
                        .map(|c| c.peer)
                        .ok_or(ClientError::Closed {
                            conn: Conn::World,
                            stage: self.machine.current(),
                        })?;
                    let checked = guard::check_socket_addr(choices::mapdata_target(peer))?;
                    (Conn::MapData, CheckedTarget::from(checked))
                }
            };
            let (stream, checked) = guard::connect(&target, self.timeouts.connect)
                .await
                .map_err(|source| ClientError::Connect {
                    conn,
                    target: target.display().to_owned(),
                    source,
                })?;
            tracing::debug!(%conn, peer = %checked, rule = checked.rule(), "connected");
            let mut connection =
                Connection::new(conn, stream, checked.addr(), &self.keys, &self.frame_config);
            if let Some(exchange) = &self.key_exchange {
                connection
                    .key_exchange(&exchange.0, &self.frame_config, self.timeouts.connect)
                    .await
                    .map_err(|detail| ClientError::LoginRefused { conn, detail })?;
            }
            *self.slot(conn) = Some(connection);
            self.machine.connected(conn, Instant::now());
        }
        Ok(())
    }

    // in game

    /// The next event, or `None` when `deadline` passes first. Answers keepalives and map-data
    /// pings on the way.
    ///
    /// # Errors
    ///
    /// [`ClientError::WrongStage`] before the login is complete, [`ClientError::Ended`] after
    /// the session ended (the [`Event::Disconnected`] that ended it is handed out first), and
    /// fatal protocol errors (an XC challenge, a malformed message, a broken limit).
    pub async fn poll_event(&mut self, deadline: Instant) -> Result<Option<Event>, ClientError> {
        if let Some(event) = self.machine.pop_event() {
            return Ok(Some(event));
        }
        if self.failed || self.machine.ended() {
            return Err(ClientError::Ended);
        }
        if !self.machine.in_game() {
            return Err(ClientError::WrongStage {
                stage: self.machine.current(),
                what: "events are handed out in game; call login first",
            });
        }
        let result = self.poll_event_inner(deadline).await;
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    async fn poll_event_inner(&mut self, deadline: Instant) -> Result<Option<Event>, ClientError> {
        loop {
            self.seal_outgoing()?;
            self.flush_all().await?;
            if let Some(event) = self.machine.pop_event() {
                return Ok(Some(event));
            }
            if self.machine.ended() {
                return Err(ClientError::Ended);
            }
            match self.next_input(deadline).await {
                Input::Deadline => return Ok(None),
                input => self.handle(input)?,
            }
        }
    }

    /// [`Session::poll_event`] with a timeout instead of a deadline.
    ///
    /// # Errors
    ///
    /// As [`Session::poll_event`].
    pub async fn poll_event_for(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<Event>, ClientError> {
        self.poll_event(deadline_after(Instant::now(), timeout))
            .await
    }

    /// The next event within `timeout`.
    ///
    /// # Errors
    ///
    /// [`ClientError::Timeout`] when none arrives in time, otherwise as [`Session::poll_event`].
    pub async fn next_event(&mut self, timeout: Duration) -> Result<Event, ClientError> {
        self.poll_event_for(timeout)
            .await?
            .ok_or(ClientError::Timeout {
                stage: Stage::InGame,
                waiting_for: "an event",
                after: timeout,
            })
    }

    /// Waits up to `timeout` for an event matching `wanted`, answering keepalives and map-data
    /// pings and skipping other events on the way.
    ///
    /// # Errors
    ///
    /// [`ClientError::Timeout`] when no matching event arrives in time, otherwise as
    /// [`Session::poll_event`].
    pub async fn wait_for_event(
        &mut self,
        timeout: Duration,
        mut wanted: impl FnMut(&Event) -> bool,
    ) -> Result<Event, ClientError> {
        let deadline = deadline_after(Instant::now(), timeout);
        loop {
            match self.poll_event(deadline).await? {
                Some(event) if wanted(&event) => return Ok(event),
                Some(_) => {}
                None => {
                    return Err(ClientError::Timeout {
                        stage: Stage::InGame,
                        waiting_for: "a matching event",
                        after: timeout,
                    });
                }
            }
        }
    }

    /// Sends one movement step: the `MovementUpdate` net event with the position, the velocity,
    /// the client's clock and the time since the previous step
    /// ([`NetEvent::movement_update`]). The real client sends one about every 0.2 s
    /// ([`choices::MOVEMENT_INTERVAL`]); the official server answers each with a `Confirm` event.
    ///
    /// # Errors
    ///
    /// [`ClientError::WrongStage`] before the login is complete, [`ClientError::Ended`] after,
    /// or a send error.
    pub async fn send_movement(&mut self, step: &Movement) -> Result<(), ClientError> {
        if self.failed {
            return Err(ClientError::Ended);
        }
        self.machine.queue_movement(step, Instant::now())?;
        self.send_queued().await
    }

    /// Sends a net event (`WORLD_NET_EVENT`, msg §3.2) with the player's own entity as the actor.
    ///
    /// # Errors
    ///
    /// [`ClientError::WrongStage`] before the login is complete, [`ClientError::Ended`] after,
    /// or a send error.
    pub async fn send_net_event(&mut self, event: &NetEvent) -> Result<(), ClientError> {
        if self.failed {
            return Err(ClientError::Ended);
        }
        self.machine.queue_net_event(event, Instant::now())?;
        self.send_queued().await
    }

    /// Asks for the map column at `(x, z)`, its origin in blocks, as the real client asks for a
    /// column it lacks while it holds the four beside it (`WORLD_COLUMN_REQUEST`,
    /// [`choices::column_request`]); the server sends it again on the map-data connection.
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn request_column(&mut self, x: i32, z: i32) -> Result<(), ClientError> {
        if self.failed {
            return Err(ClientError::Ended);
        }
        self.machine.queue_column_request(x, z, Instant::now())?;
        self.send_queued().await
    }

    /// Tells the server the player changed its draw distance to `blocks`
    /// (`WORLD_CHANNEL_JOIN2`, [`choices::draw_distance`]), as the real client does on every change
    /// of the setting; map streaming follows it.
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn set_draw_distance(&mut self, blocks: i32) -> Result<(), ClientError> {
        if self.failed {
            return Err(ClientError::Ended);
        }
        self.machine.queue_draw_distance(blocks, Instant::now())?;
        self.send_queued().await
    }

    /// Switches the player's class: `SetClass` with `(int class, uint 0)` ([`NetEvent::set_class`]),
    /// the class as its wire number ([`choices::CLASS_NUMBERS`]). The official server answers the
    /// switcher with `PlayInitSound`, `OnClassChangeComplete` and `OnSubclassChangeComplete`, which
    /// the client hands out as [`Event::ClassChanged`] on its own entity.
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn switch_class(&mut self, class: i64) -> Result<(), ClientError> {
        self.send_net_event(&NetEvent::set_class(class)).await
    }

    /// Begins an interaction with `subject`, an item (a bar ability's entity id) or a world entity,
    /// as `counter`, the path the item's prefab path or empty for a world entity
    /// ([`NetEvent::begin_interaction`]). The real client counts interactions from 1 on each world
    /// connection; the caller keeps the count.
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn begin_interaction(
        &mut self,
        subject: i64,
        counter: i64,
        path: &str,
    ) -> Result<(), ClientError> {
        self.send_net_event(&NetEvent::begin_interaction(subject, counter, path))
            .await
    }

    /// Sends the item RPC `rpc` of `item` with the parameters `params` as its payload, on the
    /// component `component` and the interaction `counter`, field 4 the item's `container`
    /// ([`NetEvent::item_rpc`]; [`choices::ABILITY_BAR_CONTAINER`] for a bar ability).
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn item_rpc(
        &mut self,
        container: u32,
        item: i64,
        rpc: &str,
        component: i64,
        counter: i64,
        params: &[NetParam],
    ) -> Result<(), ClientError> {
        let event = NetEvent::item_rpc(container, item, rpc, component, counter, params);
        self.send_net_event(&event).await
    }

    /// Ends the held interaction `counter` begun on `path` ([`NetEvent::end_interaction`]).
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn end_interaction(&mut self, counter: i64, path: &str) -> Result<(), ClientError> {
        self.send_net_event(&NetEvent::end_interaction(counter, path))
            .await
    }

    /// Joins an atlas item, as the atlas's enter button does: `SD_ATLAS_JOIN` on the AS
    /// ([`choices::atlas_join`]), `item_id` and `level` the item's, `other_world` for an item of
    /// type 14. The server answers with a world change ([`Event::WorldTransfer`], then
    /// [`Event::WorldChanged`], after which [`Session::login`] enters the new world) or a refusal
    /// ([`Event::WorldChangeRefused`]).
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn join_atlas(
        &mut self,
        item_id: i32,
        level: i32,
        other_world: bool,
    ) -> Result<(), ClientError> {
        let account = self.machine.account_id();
        self.send_session_data(choices::atlas_join(item_id, account, level, other_world))
            .await
    }

    /// Says `text` on `channel`, as the chat box does: `SD_SEND_CHAT` on the AS
    /// ([`choices::chat_line`]).
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn send_chat(&mut self, text: &str, channel: &str) -> Result<(), ClientError> {
        self.send_session_data(choices::chat_line(text, channel))
            .await
    }

    /// Joins the atlas's hub item: `SD_JOIN_WORLD {0: 2}` on the AS ([`choices::hub_join`]).
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn join_hub(&mut self) -> Result<(), ClientError> {
        self.send_session_data(choices::hub_join()).await
    }

    /// Joins the atlas's geode hub item: `SD_JOIN_WORLD {0: 2, 5: 1}` on the AS
    /// ([`choices::geode_hub_join`]).
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn join_geode_hub(&mut self) -> Result<(), ClientError> {
        self.send_session_data(choices::geode_hub_join()).await
    }

    /// Enters the club's world `world` (its id on the wire), as the club window's ENTER CLUB does:
    /// `SD_JOIN_WORLD {0: 4, 2: world}` on the AS ([`choices::club_join`]).
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn join_club_world(&mut self, world: i64) -> Result<(), ClientError> {
        self.send_session_data(choices::club_join(world)).await
    }

    /// Asks for the hub as the game menu's hub entry does: the net event `AssignToHubWorld` on the
    /// own player, without parameters or field 4 (FACT, docs/research/w1-world-change-and-atlas.md
    /// section 3.3).
    ///
    /// # Errors
    ///
    /// As [`Session::send_net_event`].
    pub async fn request_hub(&mut self) -> Result<(), ClientError> {
        let event = NetEvent {
            name: choices::ASSIGN_TO_HUB_WORLD.to_owned(),
            params: Vec::new(),
            constant: None,
        };
        self.send_net_event(&event).await
    }

    async fn send_session_data(&mut self, message: RawMessage) -> Result<(), ClientError> {
        if self.failed {
            return Err(ClientError::Ended);
        }
        self.machine.queue_session_data(message, Instant::now())?;
        self.send_queued().await
    }

    /// Ends the session as the real client does when the game exits: the logout notice
    /// `AUTH_LOGOUT {0: 1}`, then [`Session::abandon`]. See [`Session::logout`].
    pub async fn close(self) -> CloseSummary {
        self.logout(Logout::Exit).await
    }

    /// Ends the session with the logout notice `AUTH_LOGOUT {0: reason}` on the AS, then closes
    /// every connection as [`Session::abandon`] does. The real client sends nothing on the world
    /// or map-data connection first (docs/research/s2b-s7a-login-anatomy.md section 3.4). The
    /// notice goes out only when the AS connection is open and `AUTH_LOGIN` went out on it.
    pub async fn logout(mut self, how: Logout) -> CloseSummary {
        if self.machine.queue_logout(how, Instant::now()) {
            tracing::debug!(?how, "logout notice queued");
        }
        self.abandon().await
    }

    /// Closes every connection without a logout notice: queued frames are written, then each
    /// socket is shut down (FIN) and drained until the server closes its side, all within one
    /// close timeout. A server that does not close its side after the FIN makes the summary say
    /// `clean: false`.
    pub async fn abandon(mut self) -> CloseSummary {
        let stage = self.machine.current();
        let _ = self.seal_outgoing();
        let budget = self.timeouts.close;
        let _ = tokio::time::timeout(budget, self.flush_all()).await;
        let connections: Vec<Connection> = [Conn::MapData, Conn::World, Conn::As]
            .into_iter()
            .filter_map(|conn| self.slot(conn).take())
            .collect();
        let shutdowns =
            futures::future::join_all(connections.into_iter().map(Connection::shutdown));
        let clean = tokio::time::timeout(budget, shutdowns).await.is_ok();
        let summary = CloseSummary {
            elapsed_ms: self.elapsed_ms(),
            stage,
            events_dropped: self.machine.dropped_events(),
            clean,
        };
        tracing::debug!(?summary, "session closed");
        summary
    }

    // plumbing

    fn slot(&mut self, conn: Conn) -> &mut Option<Connection> {
        match conn {
            Conn::As => &mut self.as_conn,
            Conn::World => &mut self.world,
            Conn::MapData => &mut self.mapdata,
        }
    }

    fn conn_ref(&self, conn: Conn) -> Option<&Connection> {
        match conn {
            Conn::As => self.as_conn.as_ref(),
            Conn::World => self.world.as_ref(),
            Conn::MapData => self.mapdata.as_ref(),
        }
    }

    /// Seals and writes what the machine queued; a failure ends the session.
    async fn send_queued(&mut self) -> Result<(), ClientError> {
        let result = async {
            self.seal_outgoing()?;
            self.flush_all().await
        }
        .await;
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    /// Seals every queued message into its connection's output buffer.
    fn seal_outgoing(&mut self) -> Result<(), ClientError> {
        while let Some(out) = self.machine.take_send() {
            match self.slot(out.conn).as_mut() {
                Some(connection) => {
                    let bytes = connection
                        .seal(out.framing, &out.payload)
                        .map_err(|source| ClientError::Frame {
                            conn: out.conn,
                            source,
                        })?;
                    let frames = out.framing.frames().len();
                    self.traffic.of(out.conn).sent.add(frames, bytes);
                }
                None => self.machine.note(format!(
                    "a frame for the closed {} connection was dropped",
                    out.conn
                )),
            }
        }
        Ok(())
    }

    /// Writes every connection's sealed frames, each within the send timeout.
    async fn flush_all(&mut self) -> Result<(), ClientError> {
        let timeout = self.timeouts.send;
        for conn in [Conn::As, Conn::World, Conn::MapData] {
            let Some(connection) = self.slot(conn).as_mut() else {
                continue;
            };
            if !connection.has_pending() {
                continue;
            }
            match tokio::time::timeout(timeout, connection.flush()).await {
                Ok(Ok(())) => {}
                Ok(Err(source)) => return Err(ClientError::Io { conn, source }),
                Err(_) => {
                    return Err(ClientError::SendTimeout {
                        conn,
                        after: timeout,
                    });
                }
            }
        }
        Ok(())
    }

    async fn next_input(&mut self, deadline: Instant) -> Input {
        let timer = self.machine.timer_deadline();
        tokio::select! {
            segment = next_segment(&mut self.as_conn) => Input::Segment(Conn::As, segment),
            segment = next_segment(&mut self.world) => Input::Segment(Conn::World, segment),
            segment = next_segment(&mut self.mapdata) => Input::Segment(Conn::MapData, segment),
            () = sleep_until(timer) => Input::Timer,
            () = tokio::time::sleep_until(deadline) => Input::Deadline,
        }
    }

    fn handle(&mut self, input: Input) -> Result<(), ClientError> {
        let now = Instant::now();
        match input {
            Input::Segment(conn, Some(Ok(segment))) => {
                let bytes = libretrv_frame::HEADER_LEN + segment.body_len as usize;
                self.traffic.of(conn).received.add(1, bytes);
                self.on_segment(conn, segment, now)
            }
            Input::Segment(conn, Some(Err(error))) => {
                if let Some(connection) = self.slot(conn).as_mut() {
                    connection.stop_reading();
                }
                // In game the end of any connection is an event. During the login only the
                // map-data connection may end, once WORLD_POST_LOGIN_ACK_ACK arrived: P1 then just
                // stops reading it (msg §3.3, frame §7), however it ended (close, reset or a bad
                // frame), so it is handled like a close here too.
                let survivable = self.machine.in_game()
                    || (conn == Conn::MapData && self.machine.mapdata_acked());
                if !survivable {
                    return Err(match error {
                        FrameError::Io(source) => ClientError::Io { conn, source },
                        source => ClientError::Frame { conn, source },
                    });
                }
                let reason = match error {
                    FrameError::Io(source) => format!("i/o error: {source}"),
                    source => format!("malformed frame: {source}"),
                };
                self.drop_connection(conn);
                self.machine.closed(conn, &reason, now)
            }
            Input::Segment(conn, None) => {
                self.drop_connection(conn);
                self.machine.closed(conn, "closed by the server", now)
            }
            Input::Timer => {
                self.machine.timer(now);
                Ok(())
            }
            Input::Deadline => Ok(()),
        }
    }

    fn drop_connection(&mut self, conn: Conn) {
        if let Some(connection) = self.slot(conn).take() {
            tracing::debug!(%conn, peer = %connection.peer, reading = connection.is_reading(), "connection ended");
        }
    }

    fn on_segment(
        &mut self,
        conn: Conn,
        segment: Segment,
        now: Instant,
    ) -> Result<(), ClientError> {
        for anomaly in &segment.anomalies {
            self.machine
                .note(format!("frame anomaly on the {conn} connection: {anomaly}"));
        }
        let flag = segment.flag;
        let mut count = 0usize;
        // The split counts each message's fields before it allocates them and stops after the
        // frame's message limit, so a hostile payload costs at most the configured limits. It reads
        // the Floats and Results the schema set names (`choices::msgs::HINTS`).
        let limits = self.limits.parse_limits();
        for split in split_messages_hinted_with(segment.payload, &choices::msgs::HINTS, limits) {
            count += 1;
            if count > self.limits.max_messages_per_frame {
                return Err(ClientError::Limit {
                    conn,
                    what: "messages in one frame",
                    limit: self.limits.max_messages_per_frame as u64,
                });
            }
            match split.message {
                Ok(raw) => self
                    .machine
                    .message(conn, flag, &raw, split.bytes.len(), now)?,
                Err(Anomaly::Body {
                    error: FieldsError::TooManyFields { limit },
                    ..
                }) => {
                    return Err(ClientError::Limit {
                        conn,
                        what: "fields in one message",
                        limit: u64::try_from(limit).unwrap_or(u64::MAX),
                    });
                }
                Err(anomaly) => return Err(ClientError::Malformed { conn, anomaly }),
            }
        }
        Ok(())
    }
}

/// `start + timeout`, saturating instead of panicking for absurdly long timeouts.
pub(crate) fn deadline_after(start: Instant, timeout: Duration) -> Instant {
    const FAR: Duration = Duration::from_secs(100 * 365 * 24 * 3600);
    start
        .checked_add(timeout)
        .or_else(|| start.checked_add(FAR))
        .unwrap_or(start)
}

async fn next_segment(connection: &mut Option<Connection>) -> Option<Result<Segment, FrameError>> {
    match connection {
        Some(connection) => connection.next_segment().await,
        None => std::future::pending().await,
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}
