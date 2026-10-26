//! The login and in-game state machine, without I/O.
//!
//! The machine keeps facts ("the handshake was accepted", "`WORLD_POST_LOGIN_ACK_ACK` arrived")
//! and, after every input, sends whatever those facts make due, limited to the stages the caller
//! has asked for. Inputs come from the driver in `session.rs`: connections opened and closed,
//! messages received, the ready timer. Outputs are frames to seal (`OutMsg`), connections to
//! open (`Connect`), events and trace records. Because the rules are level-triggered, the order
//! in which messages of different connections arrive does not matter, and a caller can stop
//! between stages: nothing of a later stage is sent before it is asked for. Every protocol rule
//! comes from [`crate::choices`].

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use bytes::Bytes;
use tokio::time::Instant;
use trove_codec::{FieldsError, Message, RawMessage, RawValue, Secret, TypedError};
use trove_frame::Flag;
use zeroize::{Zeroize, Zeroizing};

use crate::choices::{
    self, ClassReply, HeldSlot, IN_GAME_NEEDS_LOCAL_PLAYER, KeepalivePolicy, LoginFinished, Logout,
    Movement, NetEvent, Outgoing, SendFraming, Vec3, WorldAddress, WorldAssignment, msgs,
};
use crate::config::{ClientConfig, Limits};
use crate::error::ClientError;
use crate::event::Event;
use crate::identity::TestIdentity;
use crate::names::type_name;
use crate::trace::{Conn, FrameKind, MessageRecord, Stage, Trace};

/// A message to seal on a connection.
pub(crate) struct OutMsg {
    pub conn: Conn,
    pub framing: SendFraming,
    /// The encoded message, zeroed when dropped.
    pub payload: Zeroizing<Vec<u8>>,
}

/// A connection to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Connect {
    /// The AS connection, to the checked target the session was created with.
    As,
    /// The world connection, to the address from `NM_WORLD_INFO` (checked by the guard first).
    World(WorldAddress),
    /// The map-data connection, to the world connection's peer address.
    MapData,
}

pub(crate) struct Machine {
    identity: TestIdentity,
    version: String,
    keepalive: KeepalivePolicy,
    ready_delay: Duration,
    limits: Limits,
    started: Instant,

    /// Highest stage the caller asked for.
    allowed: Stage,
    /// First stage not reached; [`Stage::InGame`] at the end.
    current: Stage,
    /// When `current` began (the stage deadline counts from here).
    stage_started: Instant,
    trace: Trace,

    // AS connection.
    as_requested: bool,
    as_up: bool,
    hs_sent: bool,
    hs_accepted: bool,
    login_sent: bool,
    resp1: Option<Secret<i64>>,
    /// `AUTH_RESP2` arrived, so the follow-up is due.
    resp2_seen: bool,
    /// `AUTH_RESP2` field 1, which the follow-up carries back.
    followup_token: Option<Secret<u64>>,
    followup_sent: bool,
    /// `NM_RECV_LOGIN` arrived, so the presence and the language are due.
    recv_login_seen: bool,
    presence_sent: bool,
    /// `NM_USERNAME` arrived, so the global channel join is due.
    username_seen: bool,
    channel_request_sent: bool,
    /// The `AUTH_RESP1` token as it stood when the world assignment arrived (P1 copies it then).
    world_token: Option<Secret<i64>>,
    assignment: Option<WorldAssignment>,
    /// A `WORLD_TRANSFER` came: the world change it begins is under way until the new world's
    /// login is in game, and the old world's connections closing does not end the session.
    changing: bool,
    /// The chat channels the server joined, in order, without the ones it left.
    chat_channels: Vec<String>,

    // World connection.
    world_requested: bool,
    world_up: bool,
    whs_sent: bool,
    whs_accepted: bool,
    done_sent: bool,
    pre_seen: bool,
    wlogin_sent: bool,
    nonce: Secret<i32>,
    login_token: Option<Secret<i64>>,
    world_data_seen: bool,
    /// The first `WORLD_DATA`, as it came.
    world_data: Option<RawMessage>,
    /// The origins the first `MAPDATA_COLUMN_MANIFEST` listed, in order.
    manifest: Option<Vec<(i32, i32)>>,
    ready_at: Option<Instant>,
    ready_due: bool,
    joins_sent: bool,
    ready_sent: bool,
    entity: Option<u64>,
    /// Where the player is: from `WORLD_LOCAL_PLAYER_LOADED`, then from its own movement.
    position: Option<Vec3>,
    /// The own player's containers, as `WORLD_LOCAL_PLAYER_LOADED` gave them.
    containers: BTreeMap<u64, Vec<HeldSlot>>,
    last_movement: Option<Instant>,
    /// The class of a `PlayInitSound`, with its actor, until `OnClassChangeComplete` follows.
    pending_class: Option<(u64, i64)>,

    // Map-data connection.
    mapdata_requested: bool,
    mapdata_up: bool,
    pla_sent: bool,
    ack_ack: bool,
    map_data_seen: bool,

    // Outputs.
    sends: VecDeque<OutMsg>,
    actions: VecDeque<Connect>,
    events: VecDeque<Event>,
    dropped_events: u64,
    login_messages: u64,
    ended: bool,
}

impl Machine {
    pub(crate) fn new(config: &ClientConfig, now: Instant) -> Self {
        Self {
            identity: config.identity.clone(),
            version: config.version.clone(),
            keepalive: config.keepalive,
            ready_delay: config.ready_delay,
            limits: config.limits,
            started: now,
            allowed: Stage::AsConnect,
            current: Stage::AsConnect,
            stage_started: now,
            trace: Trace::default(),
            as_requested: false,
            as_up: false,
            hs_sent: false,
            hs_accepted: false,
            login_sent: false,
            resp1: None,
            resp2_seen: false,
            followup_token: None,
            followup_sent: false,
            recv_login_seen: false,
            presence_sent: false,
            username_seen: false,
            channel_request_sent: false,
            world_token: None,
            assignment: None,
            changing: false,
            chat_channels: Vec::new(),
            world_requested: false,
            world_up: false,
            whs_sent: false,
            whs_accepted: false,
            done_sent: false,
            pre_seen: false,
            wlogin_sent: false,
            nonce: Secret::new(choices::session_nonce()),
            login_token: None,
            world_data_seen: false,
            world_data: None,
            manifest: None,
            ready_at: None,
            ready_due: false,
            joins_sent: false,
            ready_sent: false,
            entity: None,
            position: None,
            containers: BTreeMap::new(),
            last_movement: None,
            pending_class: None,
            mapdata_requested: false,
            mapdata_up: false,
            pla_sent: false,
            ack_ack: false,
            map_data_seen: false,
            sends: VecDeque::new(),
            actions: VecDeque::new(),
            events: VecDeque::new(),
            dropped_events: 0,
            login_messages: 0,
            ended: false,
        }
    }

    // ----- queries -----------------------------------------------------------------------------

    pub(crate) fn current(&self) -> Stage {
        self.current
    }

    pub(crate) fn stage_started(&self) -> Instant {
        self.stage_started
    }

    pub(crate) fn trace(&self) -> &Trace {
        &self.trace
    }

    pub(crate) fn in_game(&self) -> bool {
        self.current == Stage::InGame
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended
    }

    pub(crate) fn account_id(&self) -> u64 {
        self.identity.account_id()
    }

    pub(crate) fn own_entity(&self) -> Option<u64> {
        self.entity
    }

    pub(crate) fn own_position(&self) -> Option<Vec3> {
        self.position
    }

    pub(crate) fn own_container(&self, wire: u64) -> Option<&[HeldSlot]> {
        self.containers.get(&wire).map(Vec::as_slice)
    }

    pub(crate) fn world_address(&self) -> Option<&WorldAddress> {
        self.assignment.as_ref().map(|a| &a.address)
    }

    pub(crate) fn world_id(&self) -> Option<i64> {
        self.assignment.as_ref().and_then(|a| a.world_id)
    }

    pub(crate) fn world_kind(&self) -> Option<u32> {
        self.assignment.as_ref().and_then(|a| a.world_kind)
    }

    pub(crate) fn world_data(&self) -> Option<&RawMessage> {
        self.world_data.as_ref()
    }

    pub(crate) fn column_manifest(&self) -> Option<&[(i32, i32)]> {
        self.manifest.as_deref()
    }

    pub(crate) fn chat_channels(&self) -> &[String] {
        &self.chat_channels
    }

    pub(crate) fn started(&self) -> Instant {
        self.started
    }

    pub(crate) fn dropped_events(&self) -> u64 {
        self.dropped_events
    }

    /// Whether `WORLD_POST_LOGIN_ACK_ACK` arrived, after which the map-data connection may end.
    pub(crate) fn mapdata_acked(&self) -> bool {
        self.ack_ack
    }

    /// Whether `stage` has been reached ([`Stage::InGame`] once every login stage has).
    pub(crate) fn reached(&self, stage: Stage) -> bool {
        match stage {
            Stage::AsConnect => self.as_up || self.hs_sent,
            Stage::AsHandshake => self.hs_accepted,
            Stage::AsLogin => self.assignment.is_some(),
            Stage::WorldConnect => self.world_up || self.whs_sent,
            Stage::WorldHandshake => self.done_sent,
            Stage::WorldLogin => self.login_token.is_some(),
            Stage::MapData => self.ack_ack,
            Stage::JoinWorld => self.ready_sent,
            Stage::LoadPlayer => {
                self.ready_sent && (!IN_GAME_NEEDS_LOCAL_PLAYER || self.entity.is_some())
            }
            Stage::InGame => self.current == Stage::InGame,
        }
    }

    /// What the current stage waits for, for timeout errors.
    pub(crate) fn waiting_for(&self) -> &'static str {
        match self.current {
            Stage::AsConnect => "the TCP connection to the auth server",
            Stage::AsHandshake => "AUTH_HANDSHAKE_ACK",
            Stage::AsLogin => "a world assignment (NM_WORLD_INFO in NET_NM)",
            Stage::WorldConnect => "the TCP connection to the world server",
            Stage::WorldHandshake => "WORLD_HANDSHAKE_ACK",
            Stage::WorldLogin if !self.wlogin_sent => "WORLD_PRE_CHALLENGE",
            Stage::WorldLogin => "WORLD_LOGIN_FINISHED",
            Stage::MapData if !self.mapdata_up => "the map-data TCP connection",
            Stage::MapData => "WORLD_POST_LOGIN_ACK_ACK",
            Stage::JoinWorld if !self.world_data_seen => "WORLD_DATA",
            Stage::JoinWorld => "WORLD_MAP_DATA or the WORLD_READY delay after WORLD_DATA",
            Stage::LoadPlayer => "WORLD_LOCAL_PLAYER_LOADED",
            Stage::InGame => "an event",
        }
    }

    /// When the ready timer fires, if it is armed.
    pub(crate) fn timer_deadline(&self) -> Option<Instant> {
        self.ready_at
            .filter(|_| !self.ready_due && !self.ready_sent)
    }

    // ----- outputs -----------------------------------------------------------------------------

    pub(crate) fn take_send(&mut self) -> Option<OutMsg> {
        self.sends.pop_front()
    }

    pub(crate) fn take_action(&mut self) -> Option<Connect> {
        self.actions.pop_front()
    }

    /// The next event, with `is_self` filled in; an [`Event::EventsDropped`] first when events
    /// were dropped since the last one handed out.
    pub(crate) fn pop_event(&mut self) -> Option<Event> {
        if self.dropped_events > 0 {
            let count = std::mem::take(&mut self.dropped_events);
            return Some(Event::EventsDropped { count });
        }
        let own = self.entity;
        self.events.pop_front().map(|event| event.with_self(own))
    }

    // ----- inputs ------------------------------------------------------------------------------

    /// The caller asks for every stage up to `target`.
    pub(crate) fn allow(&mut self, target: Stage, now: Instant) {
        if target > self.allowed {
            self.allowed = target;
        }
        self.start_current(now);
        self.progress(now);
    }

    pub(crate) fn connected(&mut self, conn: Conn, now: Instant) {
        match conn {
            Conn::As => self.as_up = true,
            Conn::World => self.world_up = true,
            Conn::MapData => self.mapdata_up = true,
        }
        self.progress(now);
    }

    /// A note for the current stage's record (login only).
    pub(crate) fn note(&mut self, text: impl Into<String>) {
        let max = self.limits.max_records_per_stage;
        if let Some(record) = self.trace.stage_mut(self.current) {
            if record.notes.len() < max {
                record.notes.push(text.into());
            } else {
                record.omitted += 1;
            }
        }
    }

    /// Records an error in the current stage and ends the session.
    pub(crate) fn fail(&mut self, error: &ClientError, now: Instant) {
        let at = self.ms(now);
        if let Some(record) = self.trace.stage_mut(self.current)
            && record.error.is_none()
        {
            record.error = Some(error.to_string());
            if record.started_ms.is_none() {
                record.started_ms = Some(at);
            }
            record.finished_ms = Some(at);
        }
        self.ended = true;
    }

    pub(crate) fn timer(&mut self, now: Instant) {
        if let Some(at) = self.ready_at
            && now >= at
            && !self.ready_due
        {
            self.ready_due = true;
            self.note("no WORLD_MAP_DATA before the ready delay ran out: WORLD_READY on the timer");
        }
        self.progress(now);
    }

    /// A message arrived. `bytes` is the whole message, header included.
    pub(crate) fn message(
        &mut self,
        conn: Conn,
        flag: Flag,
        raw: &RawMessage,
        bytes: &Bytes,
        now: Instant,
    ) -> Result<(), ClientError> {
        if !self.in_game() {
            self.login_messages += 1;
            if self.login_messages > self.limits.max_login_messages {
                return Err(ClientError::Limit {
                    conn,
                    what: "messages before the client is in game",
                    limit: self.limits.max_login_messages,
                });
            }
            self.record_received(conn, raw.type_id, bytes.len(), flag, now);
        }
        match conn {
            Conn::As => self.on_as(raw, bytes, now)?,
            Conn::World => self.on_world(raw, bytes, now)?,
            Conn::MapData => self.on_mapdata(raw, bytes, now)?,
        }
        self.progress(now);
        Ok(())
    }

    /// A connection's read side ended. `reason` is shown in events.
    pub(crate) fn closed(
        &mut self,
        conn: Conn,
        reason: &str,
        now: Instant,
    ) -> Result<(), ClientError> {
        let in_game = self.in_game();
        let result = match conn {
            // A world change closes the old world's connections (docs/flows.md section 7).
            Conn::World | Conn::MapData if self.changing => {
                if conn == Conn::World {
                    self.world_up = false;
                } else {
                    self.mapdata_up = false;
                }
                self.push_event(Event::Disconnected {
                    conn,
                    reason: reason.to_owned(),
                    session_ended: false,
                });
                Ok(())
            }
            Conn::MapData => {
                self.mapdata_up = false;
                if !self.ack_ack {
                    // P1 exits when map data ends before its ack (msg §3.3).
                    Err(ClientError::Closed {
                        conn,
                        stage: self.current,
                    })
                } else if in_game {
                    self.push_event(Event::Disconnected {
                        conn,
                        reason: reason.to_owned(),
                        session_ended: false,
                    });
                    Ok(())
                } else {
                    self.note(format!(
                        "the map-data connection ended after WORLD_POST_LOGIN_ACK_ACK ({reason})"
                    ));
                    Ok(())
                }
            }
            Conn::As | Conn::World if in_game => {
                if conn == Conn::As {
                    self.as_up = false;
                } else {
                    self.world_up = false;
                }
                self.push_event(Event::Disconnected {
                    conn,
                    reason: reason.to_owned(),
                    session_ended: true,
                });
                self.ended = true;
                Ok(())
            }
            Conn::As
                if choices::AS_CLOSE_BEFORE_ASSIGNMENT_IS_REFUSAL
                    && self.login_sent
                    && self.assignment.is_none() =>
            {
                Err(ClientError::LoginRefused {
                    conn,
                    detail: "the server closed the connection after AUTH_LOGIN without assigning a world",
                })
            }
            Conn::As | Conn::World => Err(ClientError::Closed {
                conn,
                stage: self.current,
            }),
        };
        if conn == Conn::As {
            self.as_up = false;
        }
        self.progress(now);
        result
    }

    /// Queues one `MovementUpdate` (in game only).
    pub(crate) fn queue_movement(
        &mut self,
        step: &Movement,
        now: Instant,
    ) -> Result<(), ClientError> {
        let entity = self.in_game_entity("movement is sent in game only")?;
        // The interval is the time since the previous MovementUpdate; the first one gets the
        // nominal interval (INFERRED: S1 does not show what the real client's first one carries).
        let interval = self
            .last_movement
            .map_or(choices::MOVEMENT_INTERVAL, |last| {
                now.saturating_duration_since(last)
            });
        self.last_movement = Some(now);
        let event = NetEvent::movement_update(step, self.clock(now), interval.as_secs_f32());
        self.send(Outgoing::NetEvent, choices::net_event(entity, &event), now);
        self.position = Some(step.position);
        Ok(())
    }

    /// Queues a net event (in game only), the own entity as its actor.
    pub(crate) fn queue_net_event(
        &mut self,
        event: &NetEvent,
        now: Instant,
    ) -> Result<(), ClientError> {
        let entity = self.in_game_entity("net events are sent in game only")?;
        self.send(Outgoing::NetEvent, choices::net_event(entity, event), now);
        Ok(())
    }

    /// Queues a request for the map column at `(x, z)` (in game only, [`choices::column_request`]).
    pub(crate) fn queue_column_request(
        &mut self,
        x: i32,
        z: i32,
        now: Instant,
    ) -> Result<(), ClientError> {
        self.in_game_entity("column requests are sent in game only")?;
        self.send(Outgoing::ColumnRequest, choices::column_request(x, z), now);
        Ok(())
    }

    /// Queues `message`, an `AUTH_SESSION_DATA` (an atlas join), on the AS connection (in game
    /// only).
    pub(crate) fn queue_session_data(
        &mut self,
        message: RawMessage,
        now: Instant,
    ) -> Result<(), ClientError> {
        self.in_game_entity("session data is sent in game only")?;
        self.send(Outgoing::SessionData, message, now);
        Ok(())
    }

    /// Queues the logout notice, when there is an AS connection whose login went out. Returns
    /// whether it was queued.
    pub(crate) fn queue_logout(&mut self, how: Logout, now: Instant) -> bool {
        if !(self.as_up && self.login_sent) {
            return false;
        }
        self.send(Outgoing::Logout, choices::logout(how), now);
        true
    }

    /// The own entity, or why nothing can be sent as it.
    fn in_game_entity(&self, what: &'static str) -> Result<u64, ClientError> {
        if self.ended {
            return Err(ClientError::Ended);
        }
        if !self.in_game() {
            return Err(ClientError::WrongStage {
                stage: self.current,
                what,
            });
        }
        self.entity.ok_or(ClientError::WrongStage {
            stage: self.current,
            what: "the player's entity id is not known",
        })
    }

    /// The client's clock, as `AUTH_PING` and `MovementUpdate` carry it.
    fn clock(&self, now: Instant) -> f64 {
        choices::clock_seconds(now.saturating_duration_since(self.started))
    }

    // ----- per-connection handlers ---------------------------------------------------------------

    fn on_as(&mut self, raw: &RawMessage, bytes: &Bytes, now: Instant) -> Result<(), ClientError> {
        let id = raw.type_id;
        // The official server challenges on world connections only (login §5); one on the AS
        // connection is just as foreign to troved, so it ends the session too.
        if choices::is_xc_challenge(id) {
            return Err(ClientError::XcChallenge { conn: Conn::As });
        }
        if id == msgs::AuthHandshakeAck::TYPE_ID {
            if self.hs_accepted {
                self.note("a second AUTH_HANDSHAKE_ACK was ignored");
            } else if !self.hs_sent {
                self.note("AUTH_HANDSHAKE_ACK before AUTH_HANDSHAKE was ignored");
            } else if choices::handshake_accepted(raw) {
                self.hs_accepted = true;
            } else {
                return Err(ClientError::VersionRejected {
                    conn: Conn::As,
                    detail: "AUTH_HANDSHAKE_ACK without field 0",
                });
            }
        } else if id == msgs::AuthResp1::TYPE_ID {
            // P1 overwrites the token with every AUTH_RESP1 (msg §3.1).
            match choices::resp1_token(raw) {
                Some(token) => self.resp1 = Some(Secret::new(token)),
                None => self.note("AUTH_RESP1 without an integer field 0 was ignored"),
            }
        } else if id == msgs::AuthResp2::TYPE_ID {
            if self.resp2_seen {
                self.note("a second AUTH_RESP2 was ignored");
            } else {
                self.resp2_seen = true;
                self.followup_token = choices::followup_token(raw).map(Secret::new);
                if self.followup_token.is_none() {
                    self.note(
                        "AUTH_RESP2 without an unsigned field 1: the follow-up leaves it out",
                    );
                }
            }
        } else if id == msgs::NetNm::TYPE_ID {
            self.on_nm(raw, bytes.len())?;
        } else if id == msgs::NetKeepalive::TYPE_ID {
            self.on_keepalive(Conn::As, now);
        } else if id == msgs::AuthPing::TYPE_ID {
            if self.in_game() {
                self.push_event(Event::PingAnswered {
                    clock: choices::ping_clock(raw),
                });
            }
        } else {
            self.other(Conn::As, raw, bytes.len());
        }
        Ok(())
    }

    fn on_nm(&mut self, raw: &RawMessage, len: usize) -> Result<(), ClientError> {
        if !self.login_sent {
            self.note("NET_NM before AUTH_LOGIN was ignored");
            return Ok(());
        }
        let limits = self.limits.parse_limits();
        let inner = msgs::NetNm::from_raw_with(raw, limits).and_then(|nm| nm.inner_with(limits));
        match inner {
            Ok(inner) => self.on_nm_inner(inner)?,
            Err(TypedError::TooManyFields { .. })
            | Err(TypedError::Nested {
                error: FieldsError::TooManyFields { .. },
                ..
            }) => {
                return Err(ClientError::Limit {
                    conn: Conn::As,
                    what: "fields in one message",
                    limit: u64::try_from(limits.max_fields).unwrap_or(u64::MAX),
                });
            }
            Err(error) => self.note(format!(
                "a NET_NM that does not decode was ignored ({error})"
            )),
        }
        if self.in_game() {
            self.other(Conn::As, raw, len);
        }
        Ok(())
    }

    fn on_nm_inner(&mut self, inner: msgs::NetNmInner) -> Result<(), ClientError> {
        match inner {
            msgs::NetNmInner::NmRecvLogin(_) => self.recv_login_seen = true,
            // The account's name is personal: it is neither kept nor shown.
            msgs::NetNmInner::NmUsername(_) => self.username_seen = true,
            msgs::NetNmInner::ChannelJoin(join) => {
                if !self.chat_channels.contains(&join.channel_name) {
                    if self.chat_channels.len() < choices::MAX_CHAT_CHANNELS {
                        self.chat_channels.push(join.channel_name);
                    } else {
                        self.note("a chat channel past the channel limit was not kept");
                    }
                }
            }
            msgs::NetNmInner::NmChannelLeft(left) => {
                self.chat_channels
                    .retain(|channel| *channel != left.channel_name);
            }
            msgs::NetNmInner::NmWorldInfo(info) => self.on_world_info(&info)?,
            _ => {}
        }
        Ok(())
    }

    fn on_world_info(&mut self, info: &msgs::NmWorldInfo) -> Result<(), ClientError> {
        // A result other than 0 refuses a world change; the client stays (FACT, the real client's
        // handler, docs/research/w1-world-change-and-atlas.md section 6).
        if let Some(code) = info.unknown_0.filter(|&code| code != 0)
            && self.assignment.is_some()
        {
            self.push_event(Event::WorldChangeRefused { code });
            return Ok(());
        }
        let assignment = match choices::world_assignment(info) {
            Ok(assignment) => assignment,
            Err(text) if self.assignment.is_none() => {
                return Err(ClientError::Protocol {
                    conn: Conn::As,
                    detail: format!(
                        "NM_WORLD_INFO names the world address {text:?}, which is not <host>:<port> with a port from 1 to 65535"
                    ),
                });
            }
            Err(text) => {
                self.note(format!(
                    "a later NM_WORLD_INFO names the world address {text:?}, which is not <host>:<port>; ignored"
                ));
                return Ok(());
            }
        };
        match &self.assignment {
            None => {
                // P1 hands the token to the world connection when it finds the address, so an
                // AUTH_RESP1 arriving later does not count (msg §3.1).
                self.world_token = self.resp1.clone();
                if self.world_token.is_none() {
                    self.note(
                        "no AUTH_RESP1 before the world assignment: WORLD_LOGIN carries token 0, as P1",
                    );
                }
                self.assignment = Some(assignment);
            }
            // After a WORLD_TRANSFER: the new world, logged in to with the session's token.
            Some(_) if self.changing => {
                self.push_event(Event::WorldChanged {
                    address: assignment.address.to_string(),
                    world_id: assignment.world_id,
                    world_kind: assignment.world_kind,
                });
                self.assignment = Some(assignment);
                self.reset_world();
            }
            Some(current) if current.address == assignment.address => {}
            Some(_) if self.in_game() => self.push_event(Event::WorldReassigned {
                address: assignment.address.to_string(),
            }),
            Some(_) => self.note(format!(
                "a later NM_WORLD_INFO names another world address ({}); not followed",
                assignment.address
            )),
        }
        Ok(())
    }

    fn on_world(
        &mut self,
        raw: &RawMessage,
        bytes: &Bytes,
        now: Instant,
    ) -> Result<(), ClientError> {
        let id = raw.type_id;
        if choices::is_xc_challenge(id) {
            return Err(ClientError::XcChallenge { conn: Conn::World });
        }
        if choices::needs_world_data_first(id) && !self.world_data_seen {
            self.note(format!(
                "{} before the first WORLD_DATA was dropped, as P1 does",
                type_name(id).unwrap_or("a message")
            ));
            return Ok(());
        }
        if id == msgs::WorldHandshakeAck::TYPE_ID {
            if self.whs_accepted {
                self.note("a second WORLD_HANDSHAKE_ACK was ignored");
            } else if choices::handshake_accepted(raw) {
                self.whs_accepted = true;
            } else {
                return Err(ClientError::VersionRejected {
                    conn: Conn::World,
                    detail: "WORLD_HANDSHAKE_ACK without field 0",
                });
            }
        } else if id == msgs::WorldPreChallenge::TYPE_ID {
            if self.pre_seen {
                self.note("a second WORLD_PRE_CHALLENGE was ignored");
            }
            self.pre_seen = true;
        } else if id == msgs::WorldLoginFinished::TYPE_ID {
            if self.login_token.is_some() {
                self.note("a second WORLD_LOGIN_FINISHED was ignored");
            } else {
                match choices::login_finished(raw) {
                    LoginFinished::Refused => {
                        return Err(ClientError::LoginRefused {
                            conn: Conn::World,
                            detail: "WORLD_LOGIN_FINISHED with a result code other than 0",
                        });
                    }
                    LoginFinished::Accepted { token } => {
                        if !self.wlogin_sent {
                            self.note("WORLD_LOGIN_FINISHED arrived before WORLD_LOGIN went out");
                        }
                        self.login_token = Some(Secret::new(token));
                    }
                }
            }
        } else if id == msgs::WorldData::TYPE_ID {
            if !self.world_data_seen {
                self.world_data_seen = true;
                self.world_data = Some(raw.clone());
                self.ready_at = Some(crate::session::deadline_after(now, self.ready_delay));
            }
            self.other(Conn::World, raw, bytes.len());
        } else if id == msgs::WorldLocalPlayerLoaded::TYPE_ID {
            match choices::local_player_entity(raw) {
                Some(entity) => {
                    self.entity = Some(entity);
                    if let Some(position) = choices::local_player_position(raw) {
                        self.position = Some(position);
                    }
                    self.containers = choices::local_player_containers(raw);
                }
                None => self.note(
                    "WORLD_LOCAL_PLAYER_LOADED without a non-zero wire-3 field 0 was ignored, as P1 does",
                ),
            }
            self.other(Conn::World, raw, bytes.len());
        } else if id == msgs::WorldTransfer::TYPE_ID {
            self.on_transfer(raw);
        } else if id == msgs::NetKeepalive::TYPE_ID {
            self.on_keepalive(Conn::World, now);
        } else {
            self.content(Conn::World, raw, bytes.len());
        }
        Ok(())
    }

    /// `WORLD_TRANSFER`: field 0 of 3 or 6 begins a world change, as the real client keeps the
    /// transfer for its loading screen then (FACT `FUN_140440ed0`); other values are reported only.
    fn on_transfer(&mut self, raw: &RawMessage) {
        let Ok(transfer) = msgs::WorldTransfer::from_raw_with(raw, self.limits.parse_limits())
        else {
            self.note("a WORLD_TRANSFER that does not decode was ignored");
            return;
        };
        if matches!(transfer.unknown_0, Some(3 | 6)) {
            self.changing = true;
            self.push_event(Event::WorldTransfer {
                from_kind: transfer.from_world_kind,
                to_kind: transfer.to_world_kind,
                portal_key: transfer.portal_key,
            });
        } else {
            self.other(Conn::World, raw, 0);
        }
    }

    /// The world change's new world: every fact of the old world's login and map data goes, so
    /// that the login stages run again from the world connection, with the session's token.
    fn reset_world(&mut self) {
        self.world_requested = false;
        self.world_up = false;
        self.whs_sent = false;
        self.whs_accepted = false;
        self.done_sent = false;
        self.pre_seen = false;
        self.wlogin_sent = false;
        self.nonce = Secret::new(choices::session_nonce());
        self.login_token = None;
        self.world_data_seen = false;
        self.world_data = None;
        self.manifest = None;
        self.ready_at = None;
        self.ready_due = false;
        self.joins_sent = false;
        self.ready_sent = false;
        self.entity = None;
        self.position = None;
        self.containers.clear();
        self.last_movement = None;
        self.pending_class = None;
        self.mapdata_requested = false;
        self.mapdata_up = false;
        self.pla_sent = false;
        self.ack_ack = false;
        self.map_data_seen = false;
        self.login_messages = 0;
        self.current = Stage::WorldConnect;
    }

    fn on_mapdata(
        &mut self,
        raw: &RawMessage,
        bytes: &Bytes,
        now: Instant,
    ) -> Result<(), ClientError> {
        let id = raw.type_id;
        if choices::is_xc_challenge(id) {
            return Err(ClientError::XcChallenge {
                conn: Conn::MapData,
            });
        }
        if id == msgs::WorldPostLoginAckAck::TYPE_ID {
            if self.ack_ack {
                self.note("a second WORLD_POST_LOGIN_ACK_ACK was ignored, as P1 does");
            }
            self.ack_ack = true;
        } else if id == msgs::WorldMapData::TYPE_ID {
            self.map_data_seen = true;
            self.map_message(raw, bytes.len());
        } else if id == msgs::MapdataColumnNotice::TYPE_ID
            || id == msgs::MapdataBlockChange::TYPE_ID
        {
            self.map_message(raw, bytes.len());
        } else if id == msgs::MapdataColumnManifest::TYPE_ID {
            if self.manifest.is_none() {
                match msgs::MapdataColumnManifest::from_raw(raw) {
                    Ok(manifest) => {
                        self.manifest = Some(
                            manifest
                                .columns
                                .iter()
                                .map(|column| (column.x.unwrap_or(0), column.z.unwrap_or(0)))
                                .collect(),
                        );
                    }
                    Err(_) => self.note("a MAPDATA_COLUMN_MANIFEST did not read as its struct"),
                }
            }
            self.other(Conn::MapData, raw, bytes.len());
        } else if id == msgs::MapdataPing::TYPE_ID {
            let answered = self.keepalive == KeepalivePolicy::Ping;
            if answered {
                self.send(
                    Outgoing::MapDataPingEcho,
                    choices::mapdata_ping_echo(raw),
                    now,
                );
            }
            if self.in_game() {
                self.push_event(Event::MapDataPing { answered });
            }
        } else if id == msgs::NetKeepalive::TYPE_ID {
            self.on_keepalive(Conn::MapData, now);
        } else {
            self.other(Conn::MapData, raw, bytes.len());
        }
        Ok(())
    }

    /// A keepalive: on the AS the clock ping answers it, from the login on, as the real client
    /// does (login §3.5); on the other connections it is only reported.
    fn on_keepalive(&mut self, conn: Conn, now: Instant) {
        let answered = conn == Conn::As && self.keepalive == KeepalivePolicy::Ping;
        if answered {
            let clock = self.clock(now);
            self.send(Outgoing::AuthPing, choices::auth_ping(clock), now);
        }
        if self.in_game() {
            self.push_event(Event::Keepalive { conn, answered });
        }
    }

    /// World content: entity events from the first `WORLD_DATA` on (P1 hands these to its API
    /// handler only then), generic events otherwise.
    fn content(&mut self, conn: Conn, raw: &RawMessage, len: usize) {
        if !self.world_data_seen && !self.in_game() {
            return;
        }
        let id = raw.type_id;
        let mut events = Vec::new();
        if id == msgs::WorldSpawnEntity::TYPE_ID {
            let spawn = choices::parse_spawn(raw);
            events.push(Event::EntitySpawned {
                entity_id: spawn.entity_id,
                asset_path: spawn.asset_path,
                position: spawn.position,
                is_self: false,
            });
        } else if id == msgs::WorldEntityPosition::TYPE_ID {
            if let Some((entity_id, cell)) = choices::entity_left(raw) {
                events.push(Event::EntityLeft {
                    entity_id,
                    cell,
                    is_self: false,
                });
            }
        } else if id == msgs::WorldPlayerFullData::TYPE_ID {
            if let Some(entity_id) = choices::player_entity(raw) {
                events.push(Event::PlayerArrived {
                    entity_id,
                    position: choices::player_position(raw, self.limits.max_inflated_len),
                    is_self: false,
                });
            }
        } else if id == msgs::WorldPlayerRemoved::TYPE_ID {
            if let Some(entity_id) = choices::player_entity(raw) {
                events.push(Event::PlayerLeft {
                    entity_id,
                    is_self: false,
                });
            }
        } else if id == msgs::WorldEntityUpdate::TYPE_ID {
            if let Some((entity_id, components)) = choices::entity_update(raw) {
                if let Some(transform) = choices::update_transform(components) {
                    events.push(Event::EntityMoved {
                        entity_id,
                        position: transform.position,
                        velocity: transform.velocity,
                        rotation: transform.rotation,
                        is_self: false,
                    });
                }
                // The player's own switch is reported once, by its reply's
                // `OnClassChangeComplete`; the update of its own entity that comes with it is not
                // a second change.
                if let Some(class) = choices::update_active_class(components)
                    && self.own_entity() != Some(entity_id)
                {
                    events.push(Event::ClassChanged {
                        entity_id,
                        class: Some(class),
                        is_self: false,
                    });
                }
            }
        } else if id == msgs::WorldNetEvent::TYPE_ID {
            events.push(self.net_event(raw));
        }
        if events.is_empty() {
            self.other(conn, raw, len);
        }
        for event in events {
            self.push_event(event);
        }
    }

    /// A net event from the server: the end of a class switch, or a generic event.
    fn net_event(&mut self, raw: &RawMessage) -> Event {
        match choices::class_reply(raw) {
            Some((actor, ClassReply::InitSound { class })) => {
                self.pending_class = Some((actor, class));
            }
            Some((actor, ClassReply::ChangeComplete)) => {
                let class = self
                    .pending_class
                    .take_if(|(pending, _)| *pending == actor)
                    .map(|(_, class)| class);
                return Event::ClassChanged {
                    entity_id: actor,
                    class,
                    is_self: false,
                };
            }
            Some((_, ClassReply::SubclassComplete)) | None => {}
        }
        let info = choices::parse_net_event(raw);
        Event::NetEvent {
            entity_id: info.entity_id,
            name: info.name,
            params_len: info.params_len,
        }
    }

    /// Any other message: an event in game, a trace record (already made) during login.
    /// A column, owner notice or block change in game as its event ([`choices::map_event`]);
    /// one that does not parse as a plain message.
    fn map_message(&mut self, raw: &RawMessage, len: usize) {
        if !self.in_game() {
            return;
        }
        match choices::map_event(raw) {
            Some(event) => self.push_event(event),
            None => self.other(Conn::MapData, raw, len),
        }
    }

    fn other(&mut self, conn: Conn, raw: &RawMessage, len: usize) {
        if !self.in_game() {
            return;
        }
        let event = match type_name(raw.type_id) {
            Some(name) => Event::Message {
                conn,
                type_id: raw.type_id,
                name,
                len,
            },
            None => Event::Unknown {
                conn,
                type_id: raw.type_id,
                len,
            },
        };
        self.push_event(event);
    }

    fn push_event(&mut self, event: Event) {
        if self.events.len() < self.limits.max_queued_events {
            self.events.push_back(event);
        } else {
            self.dropped_events += 1;
        }
    }

    // ----- sending -----------------------------------------------------------------------------

    /// Moves the stage marker past reached stages, sends whatever the facts make due (so each
    /// send is recorded in the stage it belongs to), then moves the marker again.
    fn progress(&mut self, now: Instant) {
        self.advance_stages(now);
        let allowed = self.allowed;
        if allowed >= Stage::AsConnect && !self.as_requested {
            self.as_requested = true;
            self.actions.push_back(Connect::As);
        }
        if allowed >= Stage::AsHandshake && self.as_up && !self.hs_sent {
            self.hs_sent = true;
            let message = choices::auth_handshake(&self.version);
            self.send(Outgoing::AuthHandshake, message, now);
        }
        if allowed >= Stage::AsLogin && self.hs_accepted && !self.login_sent {
            self.login_sent = true;
            let message = choices::auth_login(&self.identity);
            self.send(Outgoing::AuthLogin, message, now);
        }
        if allowed >= Stage::AsLogin && self.login_sent && self.resp2_seen && !self.followup_sent {
            self.followup_sent = true;
            let token = self.followup_token.as_ref().map(|t| *t.expose());
            let message = choices::login_followup(self.identity.account_id(), token);
            self.send(Outgoing::LoginFollowup, message, now);
        }
        if allowed >= Stage::AsLogin && self.recv_login_seen && !self.presence_sent {
            self.presence_sent = true;
            self.send(Outgoing::SessionData, choices::set_presence(), now);
            let message = choices::set_language(choices::LANGUAGE);
            self.send(Outgoing::SessionData, message, now);
        }
        if allowed >= Stage::AsLogin && self.username_seen && !self.channel_request_sent {
            self.channel_request_sent = true;
            let message = choices::global_channel_join(choices::GLOBAL_CHANNEL);
            self.send(Outgoing::SessionData, message, now);
        }
        if allowed >= Stage::WorldConnect
            && !self.world_requested
            && let Some(address) = self.world_address().cloned()
        {
            self.world_requested = true;
            self.actions.push_back(Connect::World(address));
        }
        if allowed >= Stage::WorldHandshake && self.world_up && !self.whs_sent {
            self.whs_sent = true;
            let message = choices::world_handshake(&self.version, &self.identity);
            self.send(Outgoing::WorldHandshake, message, now);
        }
        if allowed >= Stage::WorldHandshake && self.whs_accepted && !self.done_sent {
            self.done_sent = true;
            self.send(
                Outgoing::WorldHandshakeDone,
                choices::world_handshake_done(),
                now,
            );
        }
        if allowed >= Stage::WorldLogin && self.done_sent && self.pre_seen && !self.wlogin_sent {
            self.wlogin_sent = true;
            let token = self.world_token.as_ref().map_or(0, |t| *t.expose());
            let message = choices::world_login(&self.identity, token, *self.nonce.expose());
            self.send(Outgoing::WorldLogin, message, now);
        }
        if allowed >= Stage::MapData && self.login_token.is_some() && !self.mapdata_requested {
            self.mapdata_requested = true;
            self.actions.push_back(Connect::MapData);
        }
        if allowed >= Stage::MapData && self.mapdata_up && !self.pla_sent {
            self.pla_sent = true;
            let token = self.login_token.as_ref().map_or(0, |t| *t.expose());
            let message =
                choices::post_login_ack(self.identity.account_id(), *self.nonce.expose(), token);
            self.send(Outgoing::PostLoginAck, message, now);
        }
        if allowed >= Stage::JoinWorld && self.ack_ack && !self.joins_sent {
            self.joins_sent = true;
            let world_id = match self.world_id() {
                Some(world_id) => world_id,
                None => {
                    self.note("NM_WORLD_INFO named no world id: WORLD_CHANNEL_JOIN carries none");
                    0
                }
            };
            self.send(Outgoing::ChannelJoin, choices::channel_join(world_id), now);
            self.send(Outgoing::ChannelJoin2, choices::channel_join2(), now);
        }
        // WORLD_READY needs WORLD_DATA, then map data or the timer it started: in S1 it always
        // followed both (login §4.1).
        if allowed >= Stage::JoinWorld
            && self.joins_sent
            && !self.ready_sent
            && self.world_data_seen
            && (self.map_data_seen || self.ready_due)
        {
            self.ready_sent = true;
            self.send(Outgoing::WorldReady, choices::world_ready(), now);
        }
        self.advance_stages(now);
    }

    fn advance_stages(&mut self, now: Instant) {
        while self.current != Stage::InGame
            && self.current <= self.allowed
            && self.reached(self.current)
        {
            let at = self.ms(now);
            if let Some(record) = self.trace.stage_mut(self.current) {
                if record.started_ms.is_none() {
                    record.started_ms = Some(at);
                }
                record.finished_ms = Some(at);
            }
            tracing::debug!(stage = %self.current, at_ms = at, "stage reached");
            self.current = self.current.next();
            if self.current == Stage::InGame {
                self.changing = false;
            }
            self.stage_started = now;
            if self.current <= self.allowed {
                self.start_current(now);
            }
        }
    }

    fn start_current(&mut self, now: Instant) {
        let at = self.ms(now);
        if let Some(record) = self.trace.stage_mut(self.current)
            && record.started_ms.is_none()
        {
            record.started_ms = Some(at);
            self.stage_started = now;
        }
    }

    /// Encodes `message` into a zeroed-on-drop buffer, scrubs the intermediate copy and queues it
    /// on the connection [`choices::connection`] names for it.
    fn send(&mut self, out: Outgoing, message: RawMessage, now: Instant) {
        let conn = choices::connection(out);
        let framing = choices::framing(out);
        let type_id = message.type_id;
        let Some(payload) = encode_scrubbed(message) else {
            self.note(format!(
                "{} could not be encoded and was not sent",
                type_name(type_id).unwrap_or("a message")
            ));
            return;
        };
        self.record_sent(conn, type_id, payload.len(), framing.kind(), now);
        self.sends.push_back(OutMsg {
            conn,
            framing,
            payload,
        });
    }

    // ----- trace -------------------------------------------------------------------------------

    fn ms(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.started).as_millis()).unwrap_or(u64::MAX)
    }

    fn record_sent(
        &mut self,
        conn: Conn,
        type_id: u32,
        len: usize,
        frame: FrameKind,
        now: Instant,
    ) {
        if self.in_game() {
            return;
        }
        let record = MessageRecord {
            conn,
            at_ms: self.ms(now),
            type_id,
            name: type_name(type_id),
            len,
            frame,
        };
        tracing::debug!(%conn, message = %record.label(), len, "sent");
        let max = self.limits.max_records_per_stage;
        if let Some(stage) = self.trace.stage_mut(self.current) {
            if stage.sent.len() < max {
                stage.sent.push(record);
            } else {
                stage.omitted += 1;
            }
        }
    }

    fn record_received(&mut self, conn: Conn, type_id: u32, len: usize, flag: Flag, now: Instant) {
        let record = MessageRecord {
            conn,
            at_ms: self.ms(now),
            type_id,
            name: type_name(type_id),
            len,
            frame: match flag {
                Flag::Plain => FrameKind::Plain,
                Flag::Deflated => FrameKind::Deflated,
            },
        };
        tracing::debug!(%conn, message = %record.label(), len, "received");
        let max = self.limits.max_records_per_stage;
        if let Some(stage) = self.trace.stage_mut(self.current) {
            if stage.received.len() < max {
                stage.received.push(record);
            } else {
                stage.omitted += 1;
            }
        }
    }
}

/// Encodes a message into a buffer that is zeroed on drop, then overwrites the integer and byte
/// values of the intermediate copy (it may hold the ticket or a session token). The buffer is
/// allocated at its final size, so encoding never leaves a reallocated copy behind.
fn encode_scrubbed(mut message: RawMessage) -> Option<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::with_capacity(message.encoded_len()));
    let encoded = message.encode_into(&mut out).is_ok();
    for field in &mut message.fields {
        match &mut field.value {
            RawValue::Varint(value) => value.zeroize(),
            RawValue::Zigzag(value) => value.zeroize(),
            RawValue::Bytes(bytes) => {
                if let Ok(mut owned) = std::mem::take(bytes).try_into_mut() {
                    owned[..].zeroize();
                }
            }
            _ => {}
        }
    }
    encoded.then_some(out)
}

#[cfg(test)]
mod tests {
    use trove_codec::RawField;

    use super::*;
    use crate::guard::Host;

    const ACCOUNT: u64 = 12_345_678;

    fn machine() -> Machine {
        let identity = TestIdentity::new(ACCOUNT).expect("identity");
        let mut config = ClientConfig::new(identity, "STABLE-103-455");
        config.ready_delay = Duration::from_millis(1500);
        Machine::new(&config, Instant::now())
    }

    fn msg(type_id: u32, fields: Vec<RawField>) -> (RawMessage, Bytes) {
        let raw = RawMessage { type_id, fields };
        let bytes = Bytes::from(raw.encode().expect("encodes"));
        (raw, bytes)
    }

    fn feed(
        m: &mut Machine,
        conn: Conn,
        type_id: u32,
        fields: Vec<RawField>,
    ) -> Result<(), ClientError> {
        let (raw, bytes) = msg(type_id, fields);
        m.message(conn, Flag::Plain, &raw, &bytes, Instant::now())
    }

    fn feed_raw(m: &mut Machine, conn: Conn, raw: RawMessage) -> Result<(), ClientError> {
        let bytes = Bytes::from(raw.encode().expect("encodes"));
        m.message(conn, Flag::Plain, &raw, &bytes, Instant::now())
    }

    /// Drains the queued sends as `(conn, framing, type id)`.
    fn sent(m: &mut Machine) -> Vec<(Conn, SendFraming, u32)> {
        sent_messages(m)
            .into_iter()
            .map(|(conn, framing, raw)| (conn, framing, raw.type_id))
            .collect()
    }

    fn sent_messages(m: &mut Machine) -> Vec<(Conn, SendFraming, RawMessage)> {
        std::iter::from_fn(|| m.take_send())
            .map(|out| {
                let raw = RawMessage::parse(out.payload.to_vec()).expect("our own messages parse");
                (out.conn, out.framing, raw)
            })
            .collect()
    }

    fn nm(inner: impl Into<msgs::NetNmInner>) -> RawMessage {
        let mut envelope = msgs::NetNm::wrap(inner);
        envelope.unknown_0 = Some(7);
        envelope.to_raw()
    }

    fn world_info(address: &str) -> RawMessage {
        nm(msgs::NmWorldInfo {
            address: address.to_owned(),
            world_id: Some(-81),
            unknown_3: "*".to_owned(),
            world_kind: Some(10),
            unknown_6: Some(-1),
            unknown_7: Some(32),
            ..Default::default()
        })
    }

    fn resp2() -> RawMessage {
        msgs::AuthResp2 {
            followup_token: Some(5),
            unknown_2: Some(6),
            ..Default::default()
        }
        .to_raw()
    }

    fn session_data_inner(raw: &RawMessage) -> u32 {
        msgs::AuthSessionData::from_raw(raw)
            .expect("typed")
            .inner_type
            .expect("inner type")
    }

    /// Runs the AS part up to the world assignment, in the order of login §1.1.
    fn through_as(m: &mut Machine) {
        let now = Instant::now();
        m.allow(Stage::InGame, now);
        assert_eq!(m.take_action(), Some(Connect::As));
        m.connected(Conn::As, now);
        assert_eq!(
            sent(m),
            vec![(Conn::As, SendFraming::Plain, msgs::AuthHandshake::TYPE_ID)]
        );
        feed(
            m,
            Conn::As,
            msgs::AuthHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        assert_eq!(
            sent(m),
            vec![(Conn::As, SendFraming::LoginPair, msgs::AuthLogin::TYPE_ID)]
        );
        feed(
            m,
            Conn::As,
            msgs::AuthResp1::TYPE_ID,
            vec![RawField::uint(0, 777)],
        )
        .expect("resp1");
        assert!(sent(m).is_empty());
        feed_raw(m, Conn::As, resp2()).expect("resp2");
        let followup = sent_messages(m);
        assert_eq!(followup.len(), 1, "the follow-up goes out on AUTH_RESP2");
        assert_eq!(
            (followup[0].0, followup[0].1),
            (Conn::As, SendFraming::RawPair)
        );
        assert_eq!(
            session_data_inner(&followup[0].2),
            msgs::SdLoginFollowup::TYPE_ID
        );

        feed_raw(
            m,
            Conn::As,
            nm(msgs::NmRequestName {
                unknown_0: Some(3),
                unknown_fields: Vec::new(),
            }),
        )
        .expect("request name");
        feed_raw(
            m,
            Conn::As,
            nm(msgs::NmLoginQueue {
                unknown_0: Some(1),
                unknown_2: Some(-1),
                ..Default::default()
            }),
        )
        .expect("queue");
        assert!(sent(m).is_empty());
        feed_raw(
            m,
            Conn::As,
            nm(msgs::NmRecvLogin {
                cluster_name: "cluster-a".to_owned(),
                ..Default::default()
            }),
        )
        .expect("recv login");
        let inners: Vec<u32> = sent_messages(m)
            .iter()
            .map(|(conn, framing, raw)| {
                assert_eq!((*conn, *framing), (Conn::As, SendFraming::Plain));
                session_data_inner(raw)
            })
            .collect();
        assert_eq!(
            inners,
            [msgs::SdSetPresence::TYPE_ID, msgs::SdSetLanguage::TYPE_ID]
        );
        feed_raw(
            m,
            Conn::As,
            nm(msgs::NmUsername {
                name: "player1".into(),
                unknown_1: Some(77),
                ..Default::default()
            }),
        )
        .expect("username");
        let join = sent_messages(m);
        assert_eq!(join.len(), 1);
        assert_eq!(session_data_inner(&join[0].2), msgs::ChannelJoin::TYPE_ID);
        feed_raw(
            m,
            Conn::As,
            nm(msgs::NmAck {
                ..Default::default()
            }),
        )
        .expect("ack");
        for channel in ["$Channel_World#-81", "$Channel_Say#-81"] {
            feed_raw(
                m,
                Conn::As,
                nm(msgs::ChannelJoin {
                    channel_name: channel.to_owned(),
                    channel_class: Some(channel[..channel.len() - 4].to_owned()),
                    ..Default::default()
                }),
            )
            .expect("channel");
        }
        feed_raw(m, Conn::As, world_info("127.0.0.1:37001")).expect("world info");
        assert!(sent(m).is_empty());
        assert_eq!(m.current(), Stage::WorldConnect);
        assert_eq!(
            m.take_action(),
            Some(Connect::World(WorldAddress {
                host: Host::Ip("127.0.0.1".parse().expect("ip")),
                port: 37001
            }))
        );
        assert_eq!(m.world_id(), Some(-81));
        assert_eq!(m.world_kind(), Some(10));
        assert_eq!(
            m.chat_channels(),
            [
                "$Channel_World#-81".to_owned(),
                "$Channel_Say#-81".to_owned()
            ]
        );
    }

    fn through_world_login(m: &mut Machine) {
        through_as(m);
        m.connected(Conn::World, Instant::now());
        assert_eq!(
            sent(m),
            vec![(
                Conn::World,
                SendFraming::Plain,
                msgs::WorldHandshake::TYPE_ID
            )]
        );
        feed(
            m,
            Conn::World,
            msgs::WorldHandshakeAck::TYPE_ID,
            vec![RawField::new(0, RawValue::One)],
        )
        .expect("ack");
        assert_eq!(
            sent(m),
            vec![(
                Conn::World,
                SendFraming::Plain,
                msgs::WorldHandshakeDone::TYPE_ID
            )]
        );
        feed(
            m,
            Conn::World,
            msgs::WorldPreChallenge::TYPE_ID,
            vec![RawField::bytes(0, vec![0x1e; 20])],
        )
        .expect("pre");
        assert_eq!(
            sent(m),
            vec![(
                Conn::World,
                SendFraming::LoginPair,
                msgs::WorldLogin::TYPE_ID
            )],
            "the login pair only, no empty frame"
        );
        feed(
            m,
            Conn::World,
            msgs::WorldLoginFinished::TYPE_ID,
            vec![RawField::uint(1, 99)],
        )
        .expect("finished");
        assert_eq!(m.take_action(), Some(Connect::MapData));
    }

    fn into_game(m: &mut Machine) {
        through_world_login(m);
        m.connected(Conn::MapData, Instant::now());
        assert_eq!(
            sent(m),
            vec![(
                Conn::MapData,
                SendFraming::Plain,
                msgs::WorldPostLoginAck::TYPE_ID
            )]
        );
        feed(
            m,
            Conn::MapData,
            msgs::WorldPostLoginAckAck::TYPE_ID,
            vec![RawField::new(0, RawValue::One)],
        )
        .expect("ack ack");
        let joins = sent_messages(m);
        assert_eq!(joins.len(), 2);
        let join = msgs::WorldChannelJoin::from_raw(&joins[0].2).expect("typed join");
        assert_eq!(join.channel_id, Some(-81), "the world id");
        let join2 = msgs::WorldChannelJoin2::from_raw(&joins[1].2).expect("typed join2");
        assert_eq!(join2.unknown_0, 192);
        feed(
            m,
            Conn::World,
            msgs::WorldData::TYPE_ID,
            vec![RawField::int(0, -81), RawField::bytes(1, vec![0u8; 8])],
        )
        .expect("world data");
        assert!(
            sent(m).is_empty(),
            "WORLD_READY waits for map data or the timer"
        );
        feed(m, Conn::MapData, msgs::WorldMapData::TYPE_ID, vec![]).expect("map data");
        assert_eq!(
            sent(m),
            vec![(Conn::World, SendFraming::Plain, msgs::WorldReady::TYPE_ID)]
        );
        assert_eq!(m.current(), Stage::LoadPlayer);
        feed(
            m,
            Conn::World,
            msgs::WorldLocalPlayerLoaded::TYPE_ID,
            vec![RawField::new(0, RawValue::Varint(4242))],
        )
        .expect("loaded");
        assert!(m.in_game());
        assert_eq!(m.own_entity(), Some(4242));
    }

    #[test]
    fn full_login_follows_the_real_client() {
        let mut m = machine();
        into_game(&mut m);
        // Every stage was started and finished, in order.
        let stages: Vec<Stage> = m.trace().started().map(|r| r.stage).collect();
        assert_eq!(stages, Stage::LOGIN.to_vec());
        assert!(m.trace().stages.iter().all(|r| r.is_done()));
        let login = m.trace().stage(Stage::AsLogin).expect("record");
        assert_eq!(
            login.sent_labels(),
            [
                "AUTH_LOGIN",
                "AUTH_SESSION_DATA",
                "AUTH_SESSION_DATA",
                "AUTH_SESSION_DATA",
                "AUTH_SESSION_DATA"
            ]
        );
        assert_eq!(login.received_labels()[..2], ["AUTH_RESP1", "AUTH_RESP2"]);
        assert_eq!(login.received.len(), 10);
        assert_eq!(
            m.trace().notes().count(),
            0,
            "{:?}",
            m.trace().notes().collect::<Vec<_>>()
        );
    }

    #[test]
    fn stages_wait_for_the_caller() {
        let mut m = machine();
        let now = Instant::now();
        m.allow(Stage::AsHandshake, now);
        assert_eq!(m.take_action(), Some(Connect::As));
        m.connected(Conn::As, now);
        let _ = sent(&mut m);
        feed(
            &mut m,
            Conn::As,
            msgs::AuthHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        assert!(m.reached(Stage::AsHandshake));
        assert!(
            sent(&mut m).is_empty(),
            "AUTH_LOGIN waits until AsLogin is asked for"
        );
        m.allow(Stage::AsLogin, now);
        assert_eq!(
            sent(&mut m),
            vec![(Conn::As, SendFraming::LoginPair, msgs::AuthLogin::TYPE_ID)]
        );
    }

    #[test]
    fn version_rejection_and_a_stray_logout_notice() {
        let mut m = machine();
        m.allow(Stage::InGame, Instant::now());
        m.connected(Conn::As, Instant::now());
        let err =
            feed(&mut m, Conn::As, msgs::AuthHandshakeAck::TYPE_ID, vec![]).expect_err("rejected");
        assert!(
            matches!(err, ClientError::VersionRejected { conn: Conn::As, .. }),
            "{err}"
        );

        // P1's AUTH_VERSION_ERROR is the client's logout notice (login §3.4): no rejection.
        let mut m = machine();
        m.allow(Stage::InGame, Instant::now());
        m.connected(Conn::As, Instant::now());
        feed(&mut m, Conn::As, msgs::AuthLogout::TYPE_ID, vec![]).expect("not an error");
        assert_eq!(m.current(), Stage::AsHandshake);
    }

    #[test]
    fn the_followup_waits_for_resp2_and_omits_a_missing_token() {
        let mut m = machine();
        let now = Instant::now();
        m.allow(Stage::InGame, now);
        m.connected(Conn::As, now);
        feed(
            &mut m,
            Conn::As,
            msgs::AuthHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        let _ = sent(&mut m);
        feed(
            &mut m,
            Conn::As,
            msgs::AuthResp1::TYPE_ID,
            vec![RawField::uint(0, 7)],
        )
        .expect("resp1");
        feed_raw(&mut m, Conn::As, nm(msgs::NmLoginQueue::default())).expect("queue");
        assert!(sent(&mut m).is_empty(), "no follow-up before AUTH_RESP2");
        feed(&mut m, Conn::As, msgs::AuthResp2::TYPE_ID, vec![]).expect("resp2");
        let followup = sent_messages(&mut m);
        let envelope = msgs::AuthSessionData::from_raw(&followup[0].2).expect("typed");
        let msgs::AuthSessionDataInner::SdLoginFollowup(inner) = envelope.inner().expect("inner")
        else {
            panic!("a follow-up");
        };
        assert_eq!(inner.followup_token, None);
        assert_eq!(inner.client_constant, Some(choices::CLIENT_CONSTANT));
        assert!(
            m.trace()
                .notes()
                .any(|(_, n)| n.contains("without an unsigned field 1"))
        );
        feed(&mut m, Conn::As, msgs::AuthResp2::TYPE_ID, vec![]).expect("again");
        assert!(sent(&mut m).is_empty(), "one follow-up per login");
    }

    #[test]
    fn resp1_after_the_world_assignment_is_not_used() {
        let mut m = machine();
        let now = Instant::now();
        m.allow(Stage::InGame, now);
        m.connected(Conn::As, now);
        feed(
            &mut m,
            Conn::As,
            msgs::AuthHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        feed_raw(&mut m, Conn::As, world_info("127.0.0.1:37001")).expect("nm");
        // Too late: P1 copied the token (none yet) when it found the address.
        feed(
            &mut m,
            Conn::As,
            msgs::AuthResp1::TYPE_ID,
            vec![RawField::uint(0, 777)],
        )
        .expect("resp1");
        m.connected(Conn::World, now);
        feed(
            &mut m,
            Conn::World,
            msgs::WorldHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        feed(
            &mut m,
            Conn::World,
            msgs::WorldPreChallenge::TYPE_ID,
            vec![],
        )
        .expect("pre");
        let login = sent_messages(&mut m)
            .into_iter()
            .map(|(_, _, raw)| raw)
            .find(|raw| raw.type_id == msgs::WorldLogin::TYPE_ID)
            .expect("WORLD_LOGIN went out");
        let typed = msgs::WorldLogin::from_raw(&login).expect("typed");
        assert_eq!(typed.resp1_token, 0);
        assert!(
            m.trace()
                .notes()
                .any(|(_, n)| n.contains("no AUTH_RESP1 before"))
        );
    }

    #[test]
    fn a_world_assignment_that_is_no_address_is_a_protocol_error() {
        let mut m = machine();
        let now = Instant::now();
        m.allow(Stage::InGame, now);
        m.connected(Conn::As, now);
        feed(
            &mut m,
            Conn::As,
            msgs::AuthHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        let err = feed_raw(&mut m, Conn::As, world_info("127.0.0.1:0")).expect_err("bad port");
        assert!(
            matches!(&err, ClientError::Protocol { conn: Conn::As, detail } if detail.contains("127.0.0.1:0")),
            "{err}"
        );
    }

    #[test]
    fn as_close_after_login_is_a_refusal() {
        let mut m = machine();
        let now = Instant::now();
        m.allow(Stage::InGame, now);
        m.connected(Conn::As, now);
        feed(
            &mut m,
            Conn::As,
            msgs::AuthHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        let err = m.closed(Conn::As, "closed", now).expect_err("refused");
        assert!(matches!(
            err,
            ClientError::LoginRefused { conn: Conn::As, .. }
        ));
    }

    #[test]
    fn world_login_refusal_and_challenge() {
        let mut m = machine();
        through_as(&mut m);
        m.connected(Conn::World, Instant::now());
        feed(
            &mut m,
            Conn::World,
            msgs::WorldHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        feed(
            &mut m,
            Conn::World,
            msgs::WorldPreChallenge::TYPE_ID,
            vec![],
        )
        .expect("pre");
        let refusal = RawValue::Result(Box::new(trove_codec::ResultValue {
            code: 1,
            text: Bytes::new(),
        }));
        let err = feed(
            &mut m,
            Conn::World,
            msgs::WorldLoginFinished::TYPE_ID,
            vec![RawField::new(0, refusal), RawField::uint(1, 0)],
        )
        .expect_err("refused");
        assert!(matches!(
            err,
            ClientError::LoginRefused {
                conn: Conn::World,
                ..
            }
        ));

        let mut m = machine();
        through_as(&mut m);
        m.connected(Conn::World, Instant::now());
        let _ = sent(&mut m);
        let err = feed(
            &mut m,
            Conn::World,
            msgs::WorldXcChallenge::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect_err("challenge");
        assert!(matches!(
            err,
            ClientError::XcChallenge { conn: Conn::World }
        ));
        assert!(sent(&mut m).is_empty(), "nothing answers a challenge");
    }

    #[test]
    fn ready_on_the_timer_and_player_after_world_data() {
        let mut m = machine();
        through_world_login(&mut m);
        m.connected(Conn::MapData, Instant::now());
        feed(
            &mut m,
            Conn::MapData,
            msgs::WorldPostLoginAckAck::TYPE_ID,
            vec![],
        )
        .expect("ack ack");
        let _ = sent(&mut m);
        // Before WORLD_DATA the local player is dropped, as P1 does.
        feed(
            &mut m,
            Conn::World,
            msgs::WorldLocalPlayerLoaded::TYPE_ID,
            vec![RawField::new(0, RawValue::Varint(5))],
        )
        .expect("early");
        assert_eq!(m.own_entity(), None);
        let start = Instant::now();
        let (raw, bytes) = msg(msgs::WorldData::TYPE_ID, vec![]);
        m.message(Conn::World, Flag::Deflated, &raw, &bytes, start)
            .expect("world data");
        let due = m.timer_deadline().expect("armed");
        assert_eq!(due - start, Duration::from_millis(1500));
        m.timer(due);
        assert_eq!(
            sent(&mut m),
            vec![(Conn::World, SendFraming::Plain, msgs::WorldReady::TYPE_ID)]
        );
        assert_eq!(m.timer_deadline(), None);
        feed(
            &mut m,
            Conn::World,
            msgs::WorldLocalPlayerLoaded::TYPE_ID,
            vec![RawField::new(0, RawValue::Varint(5))],
        )
        .expect("loaded");
        assert!(m.in_game());
    }

    #[test]
    fn ready_waits_for_world_data_even_after_map_data() {
        // S1's client sent WORLD_READY only once it had WORLD_DATA and a map batch (login §4.1).
        let mut m = machine();
        through_world_login(&mut m);
        m.connected(Conn::MapData, Instant::now());
        feed(
            &mut m,
            Conn::MapData,
            msgs::WorldPostLoginAckAck::TYPE_ID,
            vec![],
        )
        .expect("ack ack");
        let _ = sent(&mut m);
        feed(&mut m, Conn::MapData, msgs::WorldMapData::TYPE_ID, vec![]).expect("map data");
        assert!(sent(&mut m).is_empty(), "no WORLD_READY before WORLD_DATA");
        assert_eq!(m.waiting_for(), "WORLD_DATA");
        feed(&mut m, Conn::World, msgs::WorldData::TYPE_ID, vec![]).expect("world data");
        assert_eq!(
            sent(&mut m),
            vec![(Conn::World, SendFraming::Plain, msgs::WorldReady::TYPE_ID)]
        );
    }

    #[test]
    fn the_world_data_and_the_column_manifest_are_kept() {
        let mut m = machine();
        through_world_login(&mut m);
        m.connected(Conn::MapData, Instant::now());
        feed(
            &mut m,
            Conn::MapData,
            msgs::WorldPostLoginAckAck::TYPE_ID,
            vec![],
        )
        .expect("ack ack");
        assert_eq!(m.column_manifest(), None);
        let column = |x: i32, z: i32| msgs::MapdataColumnRef {
            x: (x != 0).then_some(x),
            unknown_1: None,
            z: (z != 0).then_some(z),
            unknown_fields: Vec::new(),
        };
        let manifest = msgs::MapdataColumnManifest {
            columns: vec![column(0, 0), column(-16, 32)],
            unknown_fields: Vec::new(),
        }
        .to_raw();
        feed_raw(&mut m, Conn::MapData, manifest).expect("manifest");
        assert_eq!(m.column_manifest(), Some(&[(0, 0), (-16, 32)][..]));
        let data = RawMessage {
            type_id: msgs::WorldData::TYPE_ID,
            fields: vec![RawField::int(0, -80_003)],
        };
        feed_raw(&mut m, Conn::World, data.clone()).expect("world data");
        assert_eq!(m.world_data(), Some(&data));
        // A second one changes neither.
        feed(&mut m, Conn::World, msgs::WorldData::TYPE_ID, vec![]).expect("world data");
        assert_eq!(m.world_data(), Some(&data));
    }

    #[test]
    fn liveness_is_answered_on_the_as_and_map_data_only() {
        let mut m = machine();
        into_game(&mut m);
        feed(&mut m, Conn::As, msgs::NetKeepalive::TYPE_ID, vec![]).expect("keepalive");
        let ping = sent_messages(&mut m);
        assert_eq!(ping.len(), 1);
        assert_eq!((ping[0].0, ping[0].1), (Conn::As, SendFraming::Plain));
        let clock = choices::ping_clock(&ping[0].2).expect("a clock");
        assert!(clock >= 0.0);
        assert_eq!(
            m.pop_event(),
            Some(Event::Keepalive {
                conn: Conn::As,
                answered: true
            })
        );
        feed_raw(&mut m, Conn::As, choices::auth_ping(clock + 0.01)).expect("answer");
        assert_eq!(
            m.pop_event(),
            Some(Event::PingAnswered {
                clock: Some(clock + 0.01)
            })
        );
        assert!(
            sent(&mut m).is_empty(),
            "the server's answer is not answered"
        );

        // On the world connection a keepalive is only reported.
        feed(&mut m, Conn::World, msgs::NetKeepalive::TYPE_ID, vec![]).expect("keepalive");
        assert!(sent(&mut m).is_empty());
        assert_eq!(
            m.pop_event(),
            Some(Event::Keepalive {
                conn: Conn::World,
                answered: false
            })
        );

        // The map-data ping is echoed byte for byte.
        let ping = RawMessage {
            type_id: msgs::MapdataPing::TYPE_ID,
            fields: vec![RawField::f64(0, 0.25)],
        };
        feed_raw(&mut m, Conn::MapData, ping.clone()).expect("ping");
        assert_eq!(
            sent_messages(&mut m),
            vec![(Conn::MapData, SendFraming::Plain, ping)]
        );
        assert_eq!(m.pop_event(), Some(Event::MapDataPing { answered: true }));
    }

    #[test]
    fn map_data_in_game_comes_out_as_map_events() {
        let mut m = machine();
        into_game(&mut m);
        let _ = sent(&mut m);
        while m.pop_event().is_some() {}
        // A streamed column: x negative (zigzag), z left out as 0, no field 4.
        feed(
            &mut m,
            Conn::MapData,
            msgs::WorldMapData::TYPE_ID,
            vec![
                RawField::int(0, -32),
                RawField::bytes(2, vec![0x78, 0x9c, 0x03, 0x00]),
            ],
        )
        .expect("column");
        match m.pop_event() {
            Some(Event::MapColumn {
                x: -32,
                z: 0,
                column,
                overrides: false,
                entry: false,
            }) => assert_eq!(column.as_bytes(), [0x78, 0x9c, 0x03, 0x00]),
            other => panic!("{other:?}"),
        }
        // A column owned by an entity id wider than 32 bits (field 4, applied with field 5).
        feed(
            &mut m,
            Conn::MapData,
            msgs::WorldMapData::TYPE_ID,
            vec![
                RawField::uint(0, 16),
                RawField::bytes(2, vec![0x78, 0x9c, 0x03, 0x00]),
                RawField::uint(4, 1 << 40),
                RawField::uint(5, 1),
            ],
        )
        .expect("owned column");
        assert!(matches!(
            m.pop_event(),
            Some(Event::MapColumn {
                x: 16,
                entry: true,
                ..
            })
        ));
        feed(
            &mut m,
            Conn::MapData,
            msgs::MapdataColumnNotice::TYPE_ID,
            vec![RawField::uint(0, 160), RawField::int(1, -32)],
        )
        .expect("notice");
        assert_eq!(m.pop_event(), Some(Event::ColumnNotice { x: 160, z: -32 }));
        let change = msgs::MapdataBlockChange {
            chunk_x: Some(16),
            chunk_y: Some(80),
            chunk_z: None,
            overrides: msgs::MapdataChunkOverrides {
                cells: Some(vec![1878, 7]),
                kinds: Some(vec![1, 0]),
                data_high: Some(vec![1, 0]),
                light: Some(vec![0, 15]),
                unknown_4: Some(Vec::new()),
                unknown_fields: Vec::new(),
            },
            unknown_fields: Vec::new(),
        };
        feed_raw(&mut m, Conn::MapData, change.to_raw()).expect("change");
        let Some(Event::BlockChanged { chunk, cells }) = m.pop_event() else {
            panic!("a block change");
        };
        assert_eq!(chunk, [16, 80, 0]);
        assert_eq!(cells.len(), 2);
        assert_eq!((cells[1].cell, cells[1].light), (7, 15));
        // A column that does not parse is a plain message.
        feed(&mut m, Conn::MapData, msgs::WorldMapData::TYPE_ID, vec![]).expect("empty");
        assert!(matches!(m.pop_event(), Some(Event::Message { .. })));
        assert!(sent(&mut m).is_empty(), "nothing is answered");
    }

    #[test]
    fn keepalives_during_the_login_are_answered_too() {
        let mut m = machine();
        m.allow(Stage::InGame, Instant::now());
        m.connected(Conn::As, Instant::now());
        let _ = sent(&mut m);
        feed(&mut m, Conn::As, msgs::NetKeepalive::TYPE_ID, vec![]).expect("keepalive");
        assert_eq!(
            sent(&mut m),
            vec![(Conn::As, SendFraming::Plain, msgs::AuthPing::TYPE_ID)]
        );
        assert_eq!(m.pop_event(), None, "events are for in game");

        let identity = TestIdentity::new(ACCOUNT).expect("identity");
        let mut config = ClientConfig::new(identity, "STABLE-103-455");
        config.keepalive = KeepalivePolicy::Ignore;
        let mut m = Machine::new(&config, Instant::now());
        m.allow(Stage::InGame, Instant::now());
        m.connected(Conn::As, Instant::now());
        let _ = sent(&mut m);
        feed(&mut m, Conn::As, msgs::NetKeepalive::TYPE_ID, vec![]).expect("keepalive");
        assert!(sent(&mut m).is_empty());
    }

    #[test]
    fn in_game_events_and_movement() {
        let mut m = machine();
        into_game(&mut m);
        feed_raw(
            &mut m,
            Conn::World,
            msgs::WorldPlayerFullData {
                entity_id: Some(77),
                state: trove_codec::Blob::new("ZlibReflectionBody", vec![0x78, 0x01]),
                unknown_fields: vec![],
            }
            .to_raw(),
        )
        .expect("arrival");
        let event = m.pop_event().expect("event");
        assert_eq!(
            event,
            Event::PlayerArrived {
                entity_id: 77,
                position: None,
                is_self: false
            }
        );
        assert!(event.is_other_entity());
        feed(
            &mut m,
            Conn::World,
            msgs::WorldPlayerRemoved::TYPE_ID,
            vec![RawField::uint(0, 77)],
        )
        .expect("removal");
        assert_eq!(
            m.pop_event(),
            Some(Event::PlayerLeft {
                entity_id: 77,
                is_self: false
            })
        );
        feed(&mut m, Conn::World, 0x0BAD_F00D, vec![]).expect("unknown");
        assert!(matches!(
            m.pop_event(),
            Some(Event::Unknown {
                type_id: 0x0BAD_F00D,
                ..
            })
        ));

        let start = Instant::now();
        let step = Movement {
            position: choices::Vec3::new(1.0, 2.0, 3.0),
            velocity: choices::Vec3::new(4.0, 0.0, 0.0),
        };
        m.queue_movement(&step, start).expect("queued");
        m.queue_movement(&step, start + Duration::from_millis(200))
            .expect("queued");
        let moves = sent_messages(&mut m);
        assert_eq!(moves.len(), 2);
        let params: Vec<Vec<choices::NetParam>> = moves
            .iter()
            .map(|(conn, framing, raw)| {
                assert_eq!((*conn, *framing), (Conn::World, SendFraming::Plain));
                let event = msgs::WorldNetEvent::from_raw(raw).expect("typed");
                assert_eq!(event.entity_id, 4242);
                assert_eq!(event.event_name, "MovementUpdate");
                assert_eq!(event.event_constant, Some(28));
                trove_codec::netevent::parse_params(&event.params.bytes).expect("params")
            })
            .collect();
        assert_eq!(
            params[0][0],
            choices::NetParam::Vec3f(step.position.to_array())
        );
        assert_eq!(
            params[0][1],
            choices::NetParam::Vec3f(step.velocity.to_array())
        );
        let (choices::NetParam::F64(first), choices::NetParam::F64(second)) =
            (&params[0][2], &params[1][2])
        else {
            panic!("clocks");
        };
        assert!((second - first - 0.2).abs() < 1e-6, "{first} {second}");
        assert_eq!(params[1][3], choices::NetParam::F32(0.2));
        assert_eq!(m.own_position(), Some(step.position));

        m.closed(Conn::World, "closed by the server", Instant::now())
            .expect("event");
        assert!(matches!(
            m.pop_event(),
            Some(Event::Disconnected {
                conn: Conn::World,
                session_ended: true,
                ..
            })
        ));
        assert!(m.ended());
        assert!(matches!(
            m.queue_movement(&Movement::default(), Instant::now()),
            Err(ClientError::Ended)
        ));
    }

    #[test]
    fn the_class_switch_ends_with_its_replies() {
        let mut m = machine();
        into_game(&mut m);
        m.queue_net_event(&NetEvent::set_class(6), Instant::now())
            .expect("queued");
        assert_eq!(
            sent(&mut m),
            vec![(
                Conn::World,
                SendFraming::Plain,
                msgs::WorldNetEvent::TYPE_ID
            )]
        );
        let reply = |name: &str, params| {
            choices::net_event(
                4242,
                &NetEvent {
                    name: name.to_owned(),
                    params,
                    constant: Some(10),
                },
            )
        };
        feed_raw(
            &mut m,
            Conn::World,
            reply("PlayInitSound", vec![choices::NetParam::Int(6)]),
        )
        .expect("sound");
        feed_raw(&mut m, Conn::World, reply("OnClassChangeComplete", vec![])).expect("done");
        feed_raw(
            &mut m,
            Conn::World,
            reply("OnSubclassChangeComplete", vec![choices::NetParam::Int(0)]),
        )
        .expect("subclass");
        let events: Vec<Event> = std::iter::from_fn(|| m.pop_event()).collect();
        assert_eq!(events.len(), 3);
        assert!(
            matches!(&events[0], Event::NetEvent { name: Some(name), .. } if name == "PlayInitSound")
        );
        assert_eq!(
            events[1],
            Event::ClassChanged {
                entity_id: 4242,
                class: Some(6),
                is_self: true
            }
        );
        assert!(
            matches!(&events[2], Event::NetEvent { name: Some(name), .. } if name == "OnSubclassChangeComplete")
        );
    }

    #[test]
    fn a_logout_needs_an_as_login() {
        let mut m = machine();
        assert!(!m.queue_logout(Logout::Exit, Instant::now()));
        into_game(&mut m);
        assert!(m.queue_logout(Logout::LogOff, Instant::now()));
        let notice = sent_messages(&mut m);
        assert_eq!(notice.len(), 1);
        assert_eq!((notice[0].0, notice[0].1), (Conn::As, SendFraming::Plain));
        assert_eq!(notice[0].2, choices::logout(Logout::LogOff));
    }

    #[test]
    fn event_queue_is_bounded() {
        let identity = TestIdentity::new(ACCOUNT).expect("identity");
        let mut config = ClientConfig::new(identity, "STABLE-103-455");
        config.limits.max_queued_events = 2;
        let mut m = Machine::new(&config, Instant::now());
        into_game(&mut m);
        for _ in 0..5 {
            feed(&mut m, Conn::World, 0x0BAD_F00D, vec![]).expect("unknown");
        }
        assert_eq!(m.pop_event(), Some(Event::EventsDropped { count: 3 }));
        assert!(m.pop_event().is_some());
        assert!(m.pop_event().is_some());
        assert_eq!(m.pop_event(), None);
    }

    #[test]
    fn login_message_budget() {
        let identity = TestIdentity::new(ACCOUNT).expect("identity");
        let mut config = ClientConfig::new(identity, "STABLE-103-455");
        config.limits.max_login_messages = 3;
        let mut m = Machine::new(&config, Instant::now());
        m.allow(Stage::InGame, Instant::now());
        m.connected(Conn::As, Instant::now());
        for _ in 0..3 {
            feed(&mut m, Conn::As, msgs::NetKeepalive::TYPE_ID, vec![]).expect("within budget");
        }
        let err = feed(&mut m, Conn::As, msgs::NetKeepalive::TYPE_ID, vec![]).expect_err("over");
        assert!(matches!(err, ClientError::Limit { .. }));
    }

    #[test]
    fn scrubbed_encoding_matches_plain_encoding() {
        let message = choices::post_login_ack(ACCOUNT, -5, 77);
        let plain = message.encode().expect("encodes");
        let scrubbed = encode_scrubbed(message).expect("encodes");
        assert_eq!(&scrubbed[..], &plain[..]);
        assert_eq!(scrubbed.capacity(), plain.len(), "no reallocation");
    }
}
