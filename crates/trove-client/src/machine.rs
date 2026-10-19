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

use std::collections::VecDeque;
use std::time::Duration;

use bytes::Bytes;
use tokio::time::Instant;
use trove_codec::{Message, RawMessage, RawValue, Secret};
use trove_frame::Flag;
use zeroize::{Zeroize, Zeroizing};

use crate::choices::{
    self, FOLLOWUP_AFTER_MESSAGES, IN_GAME_NEEDS_LOCAL_PLAYER, KeepalivePolicy, LoginFinished,
    Movement, NetEvent, Outgoing, SendFraming, WorldAddress, msgs,
};
use crate::config::{ClientConfig, Limits};
use crate::error::ClientError;
use crate::event::Event;
use crate::identity::TestIdentity;
use crate::names::type_name;
use crate::trace::{Conn, FrameKind, MessageRecord, Stage, Trace};

/// A message (or empty frame) to seal on a connection.
pub(crate) struct OutMsg {
    pub conn: Conn,
    pub framing: SendFraming,
    /// The encoded message, zeroed when dropped; empty for [`SendFraming::Empty`].
    pub payload: Zeroizing<Vec<u8>>,
}

/// A connection to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Connect {
    /// The AS connection, to the checked target the session was created with.
    As,
    /// The world connection, to the address from `NET_NM` (checked by the guard first).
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
    msgs_after_login: u32,
    resp1: Option<Secret<i64>>,
    resp2_echo: Option<Secret<Vec<u8>>>,
    /// The `AUTH_RESP1` token as it stood when the world address arrived (P1 copies it then).
    world_token: Option<Secret<i64>>,
    world_addr: Option<WorldAddress>,
    channel_id: Option<u64>,

    // World connection.
    world_requested: bool,
    world_up: bool,
    whs_sent: bool,
    whs_accepted: bool,
    done_sent: bool,
    pre_seen: u32,
    pre_answered: u32,
    wlogin_sent: bool,
    nonce: Secret<i32>,
    login_token: Option<Secret<i64>>,
    world_data_seen: bool,
    ready_at: Option<Instant>,
    ready_due: bool,
    joins_sent: bool,
    ready_sent: bool,
    entity: Option<u64>,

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
            msgs_after_login: 0,
            resp1: None,
            resp2_echo: None,
            world_token: None,
            world_addr: None,
            channel_id: None,
            world_requested: false,
            world_up: false,
            whs_sent: false,
            whs_accepted: false,
            done_sent: false,
            pre_seen: 0,
            pre_answered: 0,
            wlogin_sent: false,
            nonce: Secret::new(choices::session_nonce()),
            login_token: None,
            world_data_seen: false,
            ready_at: None,
            ready_due: false,
            joins_sent: false,
            ready_sent: false,
            entity: None,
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

    pub(crate) fn own_entity(&self) -> Option<u64> {
        self.entity
    }

    pub(crate) fn world_address(&self) -> Option<&WorldAddress> {
        self.world_addr.as_ref()
    }

    pub(crate) fn channel_id(&self) -> Option<u64> {
        self.channel_id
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
            Stage::AsLogin => self.world_addr.is_some(),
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
            Stage::AsLogin => "a world assignment (host:port in NET_NM)",
            Stage::WorldConnect => "the TCP connection to the world server",
            Stage::WorldHandshake => "WORLD_HANDSHAKE_ACK",
            Stage::WorldLogin if !self.wlogin_sent => "WORLD_PRE_CHALLENGE",
            Stage::WorldLogin => "WORLD_LOGIN_FINISHED",
            Stage::MapData if !self.mapdata_up => "the map-data TCP connection",
            Stage::MapData => "WORLD_POST_LOGIN_ACK_ACK",
            Stage::JoinWorld if self.world_data_seen && !self.ready_due => {
                "the WORLD_READY delay after WORLD_DATA"
            }
            Stage::JoinWorld => "WORLD_DATA or WORLD_MAP_DATA",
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
        // P1 counts every AS message after its login was sent, the one that triggered the login
        // excluded (msg §3.1).
        let counts_for_followup = conn == Conn::As && self.login_sent;
        match conn {
            Conn::As => self.on_as(raw, bytes, now)?,
            Conn::World => self.on_world(raw, bytes, now)?,
            Conn::MapData => self.on_mapdata(raw, bytes, now)?,
        }
        if counts_for_followup && self.msgs_after_login < FOLLOWUP_AFTER_MESSAGES {
            self.msgs_after_login += 1;
            if self.msgs_after_login == FOLLOWUP_AFTER_MESSAGES {
                self.followup(now);
            }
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
                    && self.world_addr.is_none() =>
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
        self.progress(now);
        result
    }

    /// Queues one movement step (in game only).
    pub(crate) fn queue_movement(
        &mut self,
        step: &Movement,
        now: Instant,
    ) -> Result<(), ClientError> {
        if self.ended {
            return Err(ClientError::Ended);
        }
        if !self.in_game() {
            return Err(ClientError::WrongStage {
                stage: self.current,
                what: "movement is sent in game only",
            });
        }
        let entity = self.entity.ok_or(ClientError::WrongStage {
            stage: self.current,
            what: "the player's entity id is not known",
        })?;
        self.send(
            Outgoing::PositionUpdate,
            choices::position_update(entity, step.position),
            now,
        );
        if let Some(rotation) = step.rotation {
            self.send(
                Outgoing::RotationUpdate,
                choices::rotation_update(entity, rotation, step.velocity),
                now,
            );
        }
        Ok(())
    }

    /// Queues a net event (in game only), the own entity as its actor.
    pub(crate) fn queue_net_event(
        &mut self,
        event: &NetEvent,
        now: Instant,
    ) -> Result<(), ClientError> {
        if self.ended {
            return Err(ClientError::Ended);
        }
        if !self.in_game() {
            return Err(ClientError::WrongStage {
                stage: self.current,
                what: "net events are sent in game only",
            });
        }
        let entity = self.entity.ok_or(ClientError::WrongStage {
            stage: self.current,
            what: "the player's entity id is not known",
        })?;
        self.send(Outgoing::NetEvent, choices::net_event(entity, event), now);
        Ok(())
    }

    // ----- per-connection handlers ---------------------------------------------------------------

    fn on_as(&mut self, raw: &RawMessage, bytes: &Bytes, now: Instant) -> Result<(), ClientError> {
        let id = raw.type_id;
        // P1 only sees challenges on the world and map-data connections (msg §2.1); one on the AS
        // connection is just as foreign to troved, so it ends the session too.
        if choices::is_xc_challenge(id) {
            return Err(ClientError::XcChallenge { conn: Conn::As });
        }
        if choices::is_version_rejection(id) {
            return Err(ClientError::VersionRejected {
                conn: Conn::As,
                detail: type_name(id).unwrap_or("version rejection message"),
            });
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
            match choices::resp2_echo(bytes) {
                Some(echo) => self.resp2_echo = Some(Secret::new(echo.to_vec())),
                None => self.note("AUTH_RESP2 is shorter than 18 bytes: nothing to echo"),
            }
        } else if id == msgs::NetNm::TYPE_ID {
            self.on_nm(raw, bytes.len())?;
        } else if id == msgs::NetKeepalive::TYPE_ID {
            self.on_keepalive(Conn::As, raw, now);
        } else {
            // AUTH_QUEUE and AUTH_USER_ACK_REQ only show in the trace, as P1 only logs them.
            self.other(Conn::As, raw, bytes.len());
        }
        Ok(())
    }

    fn on_nm(&mut self, raw: &RawMessage, len: usize) -> Result<(), ClientError> {
        if !self.login_sent {
            self.note("NET_NM before AUTH_LOGIN was not scanned (P1 scans after its login)");
            return Ok(());
        }
        let scan = choices::scan_nm_with(raw, self.limits.parse_limits());
        if let Some(channel) = scan.channel_id {
            self.channel_id = Some(channel);
        }
        if let Some(bad) = scan.bad_address {
            if self.world_addr.is_none() {
                return Err(ClientError::Protocol {
                    conn: Conn::As,
                    detail: format!("NET_NM names the world address {bad}, whose port is invalid"),
                });
            }
            self.note(format!(
                "a later NET_NM names {bad}, whose port is invalid; ignored"
            ));
        }
        if let Some(address) = scan.address {
            match &self.world_addr {
                None => {
                    // P1 hands the token to the world connection when it finds the address, so
                    // an AUTH_RESP1 arriving later does not count (msg §3.1).
                    self.world_token = self.resp1.clone();
                    if self.world_token.is_none() {
                        self.note(
                            "no AUTH_RESP1 before the world address: WORLD_LOGIN carries token 0, as P1",
                        );
                    }
                    self.world_addr = Some(address);
                }
                Some(current) if *current == address => {}
                Some(_) if self.in_game() => self.push_event(Event::WorldReassigned {
                    address: address.to_string(),
                }),
                Some(_) => self.note(format!(
                    "a later NET_NM names another world address ({address}); not followed"
                )),
            }
        }
        if self.in_game() {
            self.other(Conn::As, raw, len);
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
            self.pre_seen = self.pre_seen.saturating_add(1);
        } else if id == msgs::WorldLoginFinished::TYPE_ID {
            if self.login_token.is_some() {
                self.note("a second WORLD_LOGIN_FINISHED was ignored");
            } else {
                match choices::login_finished(raw) {
                    LoginFinished::Refused => {
                        return Err(ClientError::LoginRefused {
                            conn: Conn::World,
                            detail: "WORLD_LOGIN_FINISHED with status 00 00",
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
                self.ready_at = Some(crate::session::deadline_after(now, self.ready_delay));
            }
            self.other(Conn::World, raw, bytes.len());
        } else if id == msgs::WorldLocalPlayerLoaded::TYPE_ID {
            match choices::local_player_entity(raw) {
                Some(entity) => self.entity = Some(entity),
                None => self.note(
                    "WORLD_LOCAL_PLAYER_LOADED without a non-zero wire-3 field 0 was ignored, as P1 does",
                ),
            }
            self.other(Conn::World, raw, bytes.len());
        } else if id == msgs::NetKeepalive::TYPE_ID {
            self.on_keepalive(Conn::World, raw, now);
        } else {
            self.content(Conn::World, raw, bytes.len());
        }
        Ok(())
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
            self.other(Conn::MapData, raw, bytes.len());
        } else if id == msgs::NetKeepalive::TYPE_ID {
            self.on_keepalive(Conn::MapData, raw, now);
        } else {
            self.other(Conn::MapData, raw, bytes.len());
        }
        Ok(())
    }

    fn on_keepalive(&mut self, conn: Conn, raw: &RawMessage, now: Instant) {
        if !self.in_game() {
            return;
        }
        let answered = self.keepalive == KeepalivePolicy::Echo;
        if answered {
            self.send_on(
                conn,
                Outgoing::KeepaliveEcho,
                choices::keepalive_echo(raw),
                now,
            );
        }
        self.push_event(Event::Keepalive { conn, answered });
    }

    /// World content: entity events from the first `WORLD_DATA` on (P1 hands these to its API
    /// handler only then), generic events otherwise.
    fn content(&mut self, conn: Conn, raw: &RawMessage, len: usize) {
        if !self.world_data_seen && !self.in_game() {
            return;
        }
        let id = raw.type_id;
        let event = if id == msgs::WorldSpawnEntity::TYPE_ID {
            let spawn = choices::parse_spawn(raw);
            Some(Event::EntitySpawned {
                entity_id: spawn.entity_id,
                type_name: spawn.type_name,
                position: spawn.position,
                is_self: false,
            })
        } else if id == msgs::WorldPositionUpdate::TYPE_ID
            || id == msgs::WorldEntityPosition::TYPE_ID
        {
            choices::parse_entity_position_with(raw, self.limits.parse_limits()).map(
                |(entity_id, position)| Event::EntityMoved {
                    entity_id,
                    position,
                    via: type_name(id).unwrap_or("WORLD_POSITION_UPDATE"),
                    is_self: false,
                },
            )
        } else if id == msgs::WorldRotationUpdate::TYPE_ID {
            choices::parse_rotation_with(raw, self.limits.parse_limits()).map(
                |(entity_id, rotation, velocity)| Event::EntityRotated {
                    entity_id,
                    rotation,
                    velocity,
                    is_self: false,
                },
            )
        } else if id == msgs::WorldNetEvent::TYPE_ID {
            match choices::class_change(raw) {
                Some((entity_id, class)) => Some(Event::ClassChanged {
                    entity_id,
                    class,
                    is_self: false,
                }),
                None => {
                    let info = choices::parse_net_event(raw);
                    Some(Event::NetEvent {
                        entity_id: info.entity_id,
                        name: info.name,
                        params_len: info.params_len,
                    })
                }
            }
        } else {
            None
        };
        match event {
            Some(event) => self.push_event(event),
            None => self.other(conn, raw, len),
        }
    }

    /// Any other message: an event in game, a trace record (already made) during login.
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

    /// The session-data follow-up, due after the second message following the login (msg §3.1).
    fn followup(&mut self, now: Instant) {
        let echo = self.resp2_echo.as_ref().and_then(|echo| {
            <[u8; choices::RESP2_ECHO_LEN]>::try_from(echo.expose().as_slice()).ok()
        });
        match echo {
            Some(mut echo) => {
                let message = choices::login_followup(self.identity.account_id(), &echo);
                echo.zeroize();
                self.send(Outgoing::LoginFollowup, message, now);
            }
            None => self.note(
                "no AUTH_RESP2 among the first two messages after AUTH_LOGIN: no follow-up, as P1",
            ),
        }
    }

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
        if allowed >= Stage::WorldConnect
            && !self.world_requested
            && let Some(address) = self.world_addr.clone()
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
        if allowed >= Stage::WorldLogin && self.done_sent {
            while self.pre_answered < self.pre_seen {
                self.pre_answered += 1;
                self.send_empty(Outgoing::PreChallengeReply, now);
                if !self.wlogin_sent {
                    self.wlogin_sent = true;
                    let token = self.world_token.as_ref().map_or(0, |t| *t.expose());
                    let message = choices::world_login(&self.identity, token, *self.nonce.expose());
                    self.send(Outgoing::WorldLogin, message, now);
                }
            }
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
            let channel = match self.channel_id {
                Some(channel) => channel,
                None => {
                    self.note(
                        "no $Channel_World# number seen: WORLD_CHANNEL_JOIN carries 0, as P1",
                    );
                    0
                }
            };
            self.send(Outgoing::ChannelJoin, choices::channel_join(channel), now);
            self.send(Outgoing::ChannelJoin2, choices::channel_join2(), now);
        }
        if allowed >= Stage::JoinWorld
            && self.joins_sent
            && !self.ready_sent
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

    /// Queues `message` on the connection [`choices::connection`] names for it.
    fn send(&mut self, out: Outgoing, message: RawMessage, now: Instant) {
        match choices::connection(out) {
            Some(conn) => self.send_on(conn, out, message, now),
            None => self.note("an outgoing message without a connection was dropped"),
        }
    }

    /// Encodes `message` into a zeroed-on-drop buffer, scrubs the intermediate copy and queues it
    /// on `conn`.
    fn send_on(&mut self, conn: Conn, out: Outgoing, message: RawMessage, now: Instant) {
        let framing = choices::framing(out);
        let type_id = message.type_id;
        let Some(payload) = encode_scrubbed(message) else {
            self.note(format!(
                "{} could not be encoded and was not sent",
                type_name(type_id).unwrap_or("a message")
            ));
            return;
        };
        self.record_sent(conn, Some(type_id), payload.len(), framing.kind(), now);
        self.sends.push_back(OutMsg {
            conn,
            framing,
            payload,
        });
    }

    fn send_empty(&mut self, out: Outgoing, now: Instant) {
        let Some(conn) = choices::connection(out) else {
            return;
        };
        let framing = choices::framing(out);
        self.record_sent(conn, None, 0, framing.kind(), now);
        self.sends.push_back(OutMsg {
            conn,
            framing,
            payload: Zeroizing::new(Vec::new()),
        });
    }

    // ----- trace -------------------------------------------------------------------------------

    fn ms(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.started).as_millis()).unwrap_or(u64::MAX)
    }

    fn record_sent(
        &mut self,
        conn: Conn,
        type_id: Option<u32>,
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
            name: type_id.and_then(type_name),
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
            type_id: Some(type_id),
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

    /// Drains the queued sends as `(conn, framing, type id)`.
    fn sent(m: &mut Machine) -> Vec<(Conn, SendFraming, Option<u32>)> {
        std::iter::from_fn(|| m.take_send())
            .map(|out| {
                let type_id = (!out.payload.is_empty()).then(|| {
                    RawMessage::parse(out.payload.to_vec())
                        .expect("our own messages parse")
                        .type_id
                });
                (out.conn, out.framing, type_id)
            })
            .collect()
    }

    fn nm_assigning(address: &str, channel: u64) -> Vec<RawField> {
        let inner = vec![
            RawField::text(0, address),
            RawField::text(1, &format!("$Channel_World#{channel}")),
        ];
        vec![
            RawField::nested(1, &inner),
            RawField::new(2, RawValue::Varint(u64::from(msgs::NmWorldInfo::TYPE_ID))),
        ]
    }

    fn resp2_fields() -> Vec<RawField> {
        vec![RawField::bytes(0, vec![0xaa; 7]), RawField::uint(1, 5)]
    }

    /// Runs the AS part up to the world assignment.
    fn through_as(m: &mut Machine) {
        let now = Instant::now();
        m.allow(Stage::InGame, now);
        assert_eq!(m.take_action(), Some(Connect::As));
        m.connected(Conn::As, now);
        assert_eq!(
            sent(m),
            vec![(
                Conn::As,
                SendFraming::Plain,
                Some(msgs::AuthHandshake::TYPE_ID)
            )]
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
            vec![(
                Conn::As,
                SendFraming::LoginPair,
                Some(msgs::AuthLogin::TYPE_ID)
            )]
        );
        feed(
            m,
            Conn::As,
            msgs::AuthResp1::TYPE_ID,
            vec![RawField::uint(0, 777)],
        )
        .expect("resp1");
        assert!(sent(m).is_empty());
        feed(m, Conn::As, msgs::AuthResp2::TYPE_ID, resp2_fields()).expect("resp2");
        assert_eq!(
            sent(m),
            vec![(
                Conn::As,
                SendFraming::RawPair,
                Some(msgs::AuthSessionData::TYPE_ID)
            )],
            "the follow-up goes out after the second message"
        );
        feed(
            m,
            Conn::As,
            msgs::NetNm::TYPE_ID,
            nm_assigning("127.0.0.1:37001", 123),
        )
        .expect("nm");
        assert_eq!(m.current(), Stage::WorldConnect);
        assert_eq!(
            m.take_action(),
            Some(Connect::World(WorldAddress {
                host: Host::Ip("127.0.0.1".parse().expect("ip")),
                port: 37001
            }))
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
                Some(msgs::WorldHandshake::TYPE_ID)
            )]
        );
        feed(
            m,
            Conn::World,
            msgs::WorldHandshakeAck::TYPE_ID,
            vec![RawField::uint(0, 1)],
        )
        .expect("ack");
        assert_eq!(
            sent(m),
            vec![(
                Conn::World,
                SendFraming::Plain,
                Some(msgs::WorldHandshakeDone::TYPE_ID)
            )]
        );
        feed(m, Conn::World, msgs::WorldPreChallenge::TYPE_ID, vec![]).expect("pre");
        assert_eq!(
            sent(m),
            vec![
                (Conn::World, SendFraming::Empty, None),
                (
                    Conn::World,
                    SendFraming::LoginPair,
                    Some(msgs::WorldLogin::TYPE_ID)
                ),
            ]
        );
        feed(
            m,
            Conn::World,
            msgs::WorldLoginFinished::TYPE_ID,
            vec![RawField::bytes(0, vec![1u8, 0]), RawField::uint(1, 99)],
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
                Some(msgs::WorldPostLoginAck::TYPE_ID)
            )]
        );
        feed(
            m,
            Conn::MapData,
            msgs::WorldPostLoginAckAck::TYPE_ID,
            vec![],
        )
        .expect("ack ack");
        assert_eq!(
            sent(m),
            vec![
                (
                    Conn::World,
                    SendFraming::Plain,
                    Some(msgs::WorldChannelJoin::TYPE_ID)
                ),
                (
                    Conn::World,
                    SendFraming::Plain,
                    Some(msgs::WorldChannelJoin2::TYPE_ID)
                ),
            ]
        );
        feed(m, Conn::World, msgs::WorldData::TYPE_ID, vec![]).expect("world data");
        assert!(
            sent(m).is_empty(),
            "WORLD_READY waits for map data or the timer"
        );
        feed(m, Conn::MapData, msgs::WorldMapData::TYPE_ID, vec![]).expect("map data");
        assert_eq!(
            sent(m),
            vec![(
                Conn::World,
                SendFraming::Plain,
                Some(msgs::WorldReady::TYPE_ID)
            )]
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
    fn full_login_follows_p1() {
        let mut m = machine();
        into_game(&mut m);
        assert_eq!(m.channel_id(), Some(123));
        // Every stage was started and finished, in order.
        let stages: Vec<Stage> = m.trace().started().map(|r| r.stage).collect();
        assert_eq!(stages, Stage::LOGIN.to_vec());
        assert!(m.trace().stages.iter().all(|r| r.is_done()));
        let login = m.trace().stage(Stage::AsLogin).expect("record");
        assert_eq!(
            login.sent_labels(),
            vec!["AUTH_LOGIN".to_owned(), "AUTH_SESSION_DATA".to_owned()]
        );
        assert_eq!(
            login.received_labels(),
            vec![
                "AUTH_RESP1".to_owned(),
                "AUTH_RESP2".to_owned(),
                "NET_NM".to_owned()
            ]
        );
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
            vec![(
                Conn::As,
                SendFraming::LoginPair,
                Some(msgs::AuthLogin::TYPE_ID)
            )]
        );
    }

    #[test]
    fn version_rejections() {
        let mut m = machine();
        m.allow(Stage::InGame, Instant::now());
        m.connected(Conn::As, Instant::now());
        let err =
            feed(&mut m, Conn::As, msgs::AuthHandshakeAck::TYPE_ID, vec![]).expect_err("rejected");
        assert!(
            matches!(err, ClientError::VersionRejected { conn: Conn::As, .. }),
            "{err}"
        );

        let mut m = machine();
        m.allow(Stage::InGame, Instant::now());
        m.connected(Conn::As, Instant::now());
        let err =
            feed(&mut m, Conn::As, msgs::AuthVersionError::TYPE_ID, vec![]).expect_err("rejected");
        assert!(err.to_string().contains("AUTH_VERSION_ERROR"), "{err}");
    }

    #[test]
    fn followup_is_skipped_when_resp2_comes_third() {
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
        feed(&mut m, Conn::As, msgs::AuthQueue::TYPE_ID, vec![]).expect("queue");
        feed(&mut m, Conn::As, msgs::AuthResp2::TYPE_ID, resp2_fields()).expect("resp2");
        assert!(sent(&mut m).is_empty());
        assert!(m.trace().notes().any(|(_, n)| n.contains("no follow-up")));
    }

    #[test]
    fn resp1_after_the_world_address_is_not_used() {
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
        feed(
            &mut m,
            Conn::As,
            msgs::NetNm::TYPE_ID,
            nm_assigning("127.0.0.1:37001", 5),
        )
        .expect("nm");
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
        let login = std::iter::from_fn(|| m.take_send())
            .filter(|out| !out.payload.is_empty())
            .map(|out| RawMessage::parse(out.payload.to_vec()).expect("parses"))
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
        let err = feed(
            &mut m,
            Conn::World,
            msgs::WorldLoginFinished::TYPE_ID,
            vec![RawField::bytes(0, vec![0u8, 0])],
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
            vec![(
                Conn::World,
                SendFraming::Plain,
                Some(msgs::WorldReady::TYPE_ID)
            )]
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
    fn in_game_events_keepalives_and_movement() {
        let mut m = machine();
        into_game(&mut m);
        feed(&mut m, Conn::World, msgs::NetKeepalive::TYPE_ID, vec![]).expect("keepalive");
        assert_eq!(
            sent(&mut m),
            vec![(
                Conn::World,
                SendFraming::Plain,
                Some(msgs::NetKeepalive::TYPE_ID)
            )]
        );
        assert_eq!(
            m.pop_event(),
            Some(Event::Keepalive {
                conn: Conn::World,
                answered: true
            })
        );
        feed(
            &mut m,
            Conn::World,
            msgs::WorldSpawnEntity::TYPE_ID,
            vec![RawField::uint(0, 77), RawField::text(2, "player")],
        )
        .expect("spawn");
        let event = m.pop_event().expect("event");
        assert!(event.is_other_entity());
        assert_eq!(event.entity_id(), Some(77));
        feed(&mut m, Conn::World, 0x0BAD_F00D, vec![]).expect("unknown");
        assert!(matches!(
            m.pop_event(),
            Some(Event::Unknown {
                type_id: 0x0BAD_F00D,
                ..
            })
        ));
        // Own movement comes back flagged as the player's own.
        let (raw, bytes) = (
            choices::position_update(4242, choices::Vec3::new(1.0, 2.0, 3.0)),
            Bytes::new(),
        );
        m.message(Conn::World, Flag::Plain, &raw, &bytes, Instant::now())
            .expect("echo");
        assert!(matches!(
            m.pop_event(),
            Some(Event::EntityMoved { is_self: true, .. })
        ));

        m.queue_movement(
            &Movement {
                position: choices::Vec3::new(1.0, 2.0, 3.0),
                rotation: Some(choices::Vec3::default()),
                velocity: None,
            },
            Instant::now(),
        )
        .expect("queued");
        assert_eq!(
            sent(&mut m),
            vec![
                (
                    Conn::World,
                    SendFraming::Plain,
                    Some(msgs::WorldPositionUpdate::TYPE_ID)
                ),
                (
                    Conn::World,
                    SendFraming::Plain,
                    Some(msgs::WorldRotationUpdate::TYPE_ID)
                ),
            ]
        );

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
