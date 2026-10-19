//! The game connection: world handshake, login, channel join, entry, then the player is in
//! game (docs/research/p1-message-layer.md sections 3.2 and 4.2).
//!
//! ```text
//! client                                   troved
//!   WORLD_HANDSHAKE {version, "1", account, email, 1}  ->   version checked
//!                                          <-  WORLD_HANDSHAKE_ACK {0: 1}   (no field 0: version refused, closed)
//!   WORLD_HANDSHAKE_DONE                   ->
//!                                          <-  WORLD_PRE_CHALLENGE
//!   empty frame, WORLD_LOGIN {account, resp1 token, 1, nonce, signature, ticket}  ->
//!                                               session, world, account and token checked
//!                                          <-  WORLD_LOGIN_FINISHED {1: token}   (never WORLD_XC_CHALLENGE)
//!                                              or {0: 00 00, 1: 0} refused, closed
//!   ... map-data connection, see mapdata.rs ...
//!   WORLD_CHANNEL_JOIN, WORLD_CHANNEL_JOIN2 ->
//!                                          <-  WorldEntryContent::world_data (WORLD_DATA)
//!   WORLD_READY                            ->   the player enters the world (trove-world)
//!                                          <-  WorldEntryContent::player_loaded (WORLD_LOCAL_PLAYER_LOADED)
//!                                          <-  WORLD_SPAWN_ENTITY and the class (SetClass) of each player present
//!   in game: keepalives both ways, movement and class switches through the world host
//! ```
//!
//! The order of `WORLD_DATA`, the joins and `WORLD_READY` is P1's (S7a item 7 records the real
//! one); troved sends `WORLD_DATA` at the first join, or at `WORLD_READY` if no join came, so it
//! always precedes `WORLD_LOCAL_PLAYER_LOADED`. The ticket and signature in `WORLD_LOGIN` are
//! not read: the `AUTH_RESP1` token authenticates the world login.
//!
//! The handshake answers the version only, and every question about the session (is a login of
//! this account waiting, for this world, with this token) is answered at `WORLD_LOGIN`. P1 treats
//! the world connect as its `VersionCheck` step and a handshake ack without field 0 like the AS
//! version refusal, while `WORLD_LOGIN_FINISHED` status `00 00` is the login failure it knows
//! (docs/research/p1-message-layer.md sections 3.2 and 4.10). Refusing a missing session at the
//! handshake would read as a version problem to such a client (INFERRED choice; docs/flows.md).
//!
//! In game, the connection talks to the world host ([`super::host`]) on the store thread: the
//! entry at `WORLD_READY` and class switches are requests it awaits, movement ticks are posted
//! without waiting (at most [`super::host::TICKS_IN_FLIGHT`] at a time; a movement message whose
//! fields are over [`protocol::MAX_RELAYED_MOVEMENT`] bytes is dropped and counted), and what the
//! world tells this player comes through its outbox. `WORLD_NET_EVENT` `SetClass` switches the
//! class; any other event, and one that is not in P1's form, is logged once per name at info
//! level, then at debug, and ignored without counting against the connection.

use std::collections::HashSet;
use std::sync::Arc;

use tokio::time::{Instant, MissedTickBehavior};
use tracing::{debug, info, trace};
use trove_codec::generated::p1_103_453 as wire;
use trove_codec::{Message, RawMessage};
use trove_store::{AccountId, mask_glyph_id};
use trove_world::{EntityId, SessionId};
use zeroize::Zeroize;

use super::host::{self, ClassRefusal, Join, TickGate, TickKind};
use super::{Instance, log_end, net_event};
use crate::net::{Conn, ConnError};
use crate::server::Shared;
use crate::sessions::{WorldGrant, WorldRefusal};
use crate::{printable, protocol, sleep_until_opt, type_name};

/// Event names logged at info level per connection, the first time each is seen; later ones,
/// and names beyond this many, are logged at debug.
const EVENT_NAMES_AT_INFO: usize = 32;

/// Why a world login did not happen.
#[derive(Debug, thiserror::Error)]
enum Refusal {
    #[error(transparent)]
    Conn(#[from] ConnError),
    #[error("expected {expected}, got {got}")]
    Unexpected { expected: &'static str, got: String },
    #[error("{message} does not decode: {error}")]
    Malformed {
        message: &'static str,
        error: trove_codec::TypedError,
    },
    #[error("version {received:?} is not the profile's")]
    Version { received: String },
    #[error("WORLD_LOGIN names another account than the handshake")]
    AccountMismatch,
    #[error("world login of account {glyph} refused: {reason}")]
    Login { glyph: String, reason: WorldRefusal },
}

impl Refusal {
    fn log(&self) {
        match self {
            Self::Conn(error) => log_end(error),
            Self::Version { .. } | Self::Login { .. } => {
                info!("world login refused: {self}");
            }
            _ => info!("world login refused: {self}; closing"),
        }
    }
}

fn expect(message: &RawMessage, expected: u32, name: &'static str) -> Result<(), Refusal> {
    if message.type_id == expected {
        Ok(())
    } else {
        Err(Refusal::Unexpected {
            expected: name,
            got: type_name(message.type_id),
        })
    }
}

pub(super) async fn serve(
    shared: &Arc<Shared>,
    instance: &Arc<Instance>,
    mut conn: Conn,
    first: RawMessage,
    deadline: Instant,
) {
    let login = tokio::select! {
        () = shared.shutdown.cancelled() => return,
        login = tokio::time::timeout_at(deadline, login(shared, instance, &mut conn, first)) => login,
    };
    let (grant, entity) = match login {
        Err(_) => {
            conn.scrub_last_segment();
            info!("world login not finished within timeouts.login; closing");
            return;
        }
        Ok(Err(refusal)) => {
            // A refused login may still hold the ticket in the last frame's buffers.
            conn.scrub_last_segment();
            refusal.log();
            return;
        }
        Ok(Ok(entered)) => entered,
    };
    conn.logged_in();
    in_game(shared, instance, conn, grant, entity).await;
}

async fn login(
    shared: &Shared,
    instance: &Instance,
    conn: &mut Conn,
    first: RawMessage,
) -> Result<(WorldGrant, u64), Refusal> {
    let limits = conn.parse_limits();
    let glyph = {
        let handshake = wire::WorldHandshake::from_raw_owned(first, limits).map_err(|error| {
            Refusal::Malformed {
                message: "WORLD_HANDSHAKE",
                error,
            }
        })?;
        if !protocol::version_matches(&handshake.version, &shared.version_check) {
            let _ = conn.send(&protocol::world_handshake_rejected()).await;
            return Err(Refusal::Version {
                received: printable(&handshake.version),
            });
        }
        handshake.account_id
    };
    // The handshake carried the account's email.
    conn.scrub_last_segment();
    let masked = mask_glyph_id(&glyph.to_string());
    // Whether a login of this account waits for this world is WORLD_LOGIN's question (module
    // docs): a refusal here would read as a version refusal.
    conn.send(&protocol::world_handshake_accepted()).await?;

    let done = conn.recv().await?;
    expect(
        &done,
        wire::WorldHandshakeDone::TYPE_ID,
        "WORLD_HANDSHAKE_DONE",
    )?;
    conn.send(&protocol::world_pre_challenge()).await?;

    let message = conn.recv().await?;
    expect(&message, wire::WorldLogin::TYPE_ID, "WORLD_LOGIN")?;
    let (account_id, mut token, mut nonce) = {
        let login = wire::WorldLogin::from_raw_owned(message, limits).map_err(|error| {
            Refusal::Malformed {
                message: "WORLD_LOGIN",
                error,
            }
        })?;
        (login.account_id, login.resp1_token, login.session_nonce)
    };
    conn.scrub_last_segment();
    if account_id != glyph {
        token.zeroize();
        nonce.zeroize();
        let _ = conn.send(&protocol::world_login_refused()).await;
        return Err(Refusal::AccountMismatch);
    }
    let entity = shared.next_entity_id();
    let result = shared
        .registry
        .world_login(glyph, instance.world.id, token, nonce, entity);
    token.zeroize();
    nonce.zeroize();
    match result {
        Err(reason) => {
            let _ = conn.send(&protocol::world_login_refused()).await;
            Err(Refusal::Login {
                glyph: masked,
                reason,
            })
        }
        Ok(grant) => {
            conn.send(&protocol::world_login_finished(*grant.login_finished))
                .await?;
            Ok((grant, entity))
        }
    }
}

/// Where the entry stands, and what this connection counts.
#[derive(Default)]
struct Entry {
    world_data_sent: bool,
    /// The player is in its world (trove-world): leaving must be reported.
    joined: bool,
    /// Movement messages over [`protocol::MAX_RELAYED_MOVEMENT`] bytes.
    oversized_moves: u64,
    /// Movement ticks dropped because [`host::TICKS_IN_FLIGHT`] were waiting.
    throttled_moves: u64,
    /// Event names already logged at info level.
    events_seen: HashSet<String>,
}

/// What the game connection needs while in game.
struct Player<'a> {
    shared: &'a Shared,
    instance: &'a Instance,
    context: crate::world::content::EntryContext,
    session: SessionId,
    account: AccountId,
    entity: EntityId,
    gate: TickGate,
}

async fn in_game(
    shared: &Arc<Shared>,
    instance: &Arc<Instance>,
    mut conn: Conn,
    grant: WorldGrant,
    entity: u64,
) {
    let session = Arc::clone(&grant.session);
    let player = Player {
        shared,
        instance,
        context: instance.entry(session.account.id.0, entity),
        session: SessionId(session.id),
        account: session.account.id,
        entity: EntityId(entity),
        gate: TickGate::default(),
    };
    let (outbox, mut inbox) = host::outbox();
    let fell_behind = inbox.fell_behind().clone();
    let mut outbox = Some(outbox);
    let mut entry = Entry::default();
    let period = shared.timeouts.keepalive;
    let mut keepalive = tokio::time::interval_at(Instant::now() + period, period);
    keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let idle = shared.timeouts.idle.map(|idle| conn.last_rx() + idle);
        let joined = entry.joined;
        let step: Result<(), ConnError> = tokio::select! {
            () = grant.game.cancelled() => {
                debug!("session ended; closing the world connection");
                break;
            }
            () = shared.shutdown.cancelled() => break,
            () = fell_behind.cancelled() => {
                info!("the client fell too far behind on world events; closing its world connection");
                break;
            }
            _ = keepalive.tick() => conn.send(&protocol::keepalive()).await,
            () = sleep_until_opt(idle) => {
                info!("no data from the client within timeouts.idle; closing");
                break;
            }
            Some(message) = inbox.recv(), if joined => conn.send(&message).await,
            received = conn.recv() => match received {
                Ok(message) => handle(&player, &mut conn, &mut entry, &mut outbox, message).await,
                Err(error) => Err(error),
            },
        };
        if let Err(error) = step {
            log_end(&error);
            break;
        }
    }
    if entry.joined {
        let world_session = player.session;
        shared
            .store
            .post_world(move |store, world| world.leave(store, world_session));
        info!(account = %session.account.id, entity, "left the world");
    }
    if entry.oversized_moves > 0 || entry.throttled_moves > 0 {
        info!(
            oversized = entry.oversized_moves,
            throttled = entry.throttled_moves,
            limit = protocol::MAX_RELAYED_MOVEMENT,
            "movement messages were dropped on this connection"
        );
    }
    drop(inbox);
    // The map-data connection follows this one.
    grant.game.cancel();
}

async fn handle(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    outbox: &mut Option<host::Outbox>,
    message: RawMessage,
) -> Result<(), ConnError> {
    let shared = player.shared;
    let context = &player.context;
    match message.type_id {
        wire::NetKeepalive::TYPE_ID => trace!("keepalive"),
        wire::WorldChannelJoin::TYPE_ID | wire::WorldChannelJoin2::TYPE_ID => {
            if message.type_id == wire::WorldChannelJoin::TYPE_ID {
                match wire::WorldChannelJoin::from_raw_with(&message, conn.parse_limits()) {
                    Ok(join) if join.channel_id != context.channel_id => debug!(
                        joined = join.channel_id,
                        assigned = context.channel_id,
                        "channel join names another channel; joining the assigned one"
                    ),
                    Ok(_) => {}
                    Err(error) => {
                        debug!(%error, "WORLD_CHANNEL_JOIN does not decode");
                        conn.note_anomalies(1)?;
                    }
                }
            }
            send_world_data(shared, conn, entry, context).await?;
        }
        wire::WorldReady::TYPE_ID => {
            send_world_data(shared, conn, entry, context).await?;
            if !entry.joined
                && let Some(outbox) = outbox.take()
            {
                enter(player, conn, entry, outbox).await?;
            }
        }
        wire::WorldPositionUpdate::TYPE_ID | wire::WorldRotationUpdate::TYPE_ID => {
            if entry.joined {
                movement(player, entry, message);
            }
        }
        wire::WorldNetEvent::TYPE_ID => net_event(player, conn, entry, message).await?,
        wire::WorldXcResponse::TYPE_ID => {
            debug!("anti-cheat response although troved never challenges; ignored");
        }
        other => debug!(message = %type_name(other), "message not handled yet"),
    }
    Ok(())
}

/// The player enters its world at `WORLD_READY`: trove-world takes it in, then the entry
/// content (`WORLD_LOCAL_PLAYER_LOADED`) and the players already there go out.
async fn enter(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    outbox: host::Outbox,
) -> Result<(), ConnError> {
    let join = Join {
        world: player.instance.world.id,
        session: player.session,
        account: player.account,
        entity: player.entity,
        outbox,
    };
    let joined = player
        .shared
        .store
        .call_world(move |store, world| world.join(store, join))
        .await;
    let present = match joined {
        Ok(Ok(present)) => present,
        Ok(Err(error)) => {
            info!(%error, "the world refused the player");
            return Err(ConnError::Ended("the player could not enter its world"));
        }
        Err(gone) => {
            debug!(%gone, "the world host is gone");
            return Err(ConnError::Ended("the world host is gone"));
        }
    };
    // From here on leaving must be reported, whatever happens to the sends below.
    entry.joined = true;
    let shared = player.shared;
    conn.send_all(&shared.content.player_loaded(&player.context))
        .await?;
    conn.send_all(&present).await?;
    info!(
        account = %player.account,
        entity = player.entity.0,
        "in game"
    );
    Ok(())
}

/// A movement tick: size-checked, then posted to the world host without waiting.
fn movement(player: &Player<'_>, entry: &mut Entry, message: RawMessage) {
    let fields_len = protocol::movement_fields_len(&message.fields);
    if fields_len > protocol::MAX_RELAYED_MOVEMENT {
        entry.oversized_moves += 1;
        if entry.oversized_moves == 1 {
            info!(
                bytes = fields_len,
                limit = protocol::MAX_RELAYED_MOVEMENT,
                message = %type_name(message.type_id),
                "a movement message over the relay limit was dropped (counted from here on)"
            );
        }
        return;
    }
    let kind = if message.type_id == wire::WorldPositionUpdate::TYPE_ID {
        TickKind::Position
    } else {
        TickKind::Rotation
    };
    match player.gate.tick(player.session, kind, message.fields) {
        Some(tick) => {
            if !player.shared.store.post_tick(tick) {
                trace!("the world host is gone; movement dropped");
            }
        }
        None => entry.throttled_moves += 1,
    }
}

/// `WORLD_NET_EVENT` from the client: `SetClass` switches the class, anything else is logged by
/// name and ignored. Parameters are never logged: they can hold player names.
async fn net_event(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    message: RawMessage,
) -> Result<(), ConnError> {
    // The name is read first, so an event that is not in P1's form still shows in the log.
    let name = message
        .field(2)
        .and_then(|field| field.value.as_bytes())
        .map_or_else(
            || "<no name>".to_owned(),
            |bytes| printable(&String::from_utf8_lossy(bytes)),
        );
    let event = match wire::WorldNetEvent::from_raw_owned(message, conn.parse_limits()) {
        Ok(event) => event,
        Err(error) => {
            // The real client's events may differ from P1's (docs/flows.md, S4 item 13): they
            // are logged and ignored, and the connection stays.
            debug!(%error, "WORLD_NET_EVENT is not in P1's form");
            note_event(entry, &name, "net event not in P1's form; ignored");
            return Ok(());
        }
    };
    if event.event_name != net_event::SET_CLASS {
        note_event(entry, &name, "net event not handled; ignored");
        return Ok(());
    }
    if !entry.joined {
        debug!("SetClass before the player entered its world; ignored");
        return Ok(());
    }
    if event.entity_id != player.entity.0 {
        debug!(
            actor = event.entity_id,
            "SetClass names another actor; it applies to this connection's player"
        );
    }
    let number = match net_event::parse_params(&event.params.bytes) {
        Ok(params) => net_event::set_class_number(&params),
        Err(error) => {
            debug!(%error, "SetClass parameters do not read");
            None
        }
    };
    let Some(number) = number else {
        note_event(entry, &name, "SetClass without an integer class; ignored");
        return Ok(());
    };
    let session = player.session;
    let switched = player
        .shared
        .store
        .call_world(move |store, world| world.set_class(store, session, number))
        .await;
    match switched {
        Ok(Ok(switch)) => info!(
            account = %player.account,
            class = number,
            key = %switch.key,
            told = switch.told,
            "class switched"
        ),
        Ok(Err(ClassRefusal::UnknownNumber(number))) => info!(
            class = number,
            "SetClass names a class number outside the class table; ignored"
        ),
        Ok(Err(error)) => info!(%error, "class switch refused"),
        Err(gone) => debug!(%gone, "class switch not done"),
    }
    Ok(())
}

/// Logs an ignored net event by name: at info level the first time this connection sees the
/// name (for at most [`EVENT_NAMES_AT_INFO`] names), at debug afterwards. Parameters are never
/// logged: they can hold player names.
fn note_event(entry: &mut Entry, name: &str, what: &'static str) {
    let first =
        entry.events_seen.len() < EVENT_NAMES_AT_INFO && entry.events_seen.insert(name.to_owned());
    if first {
        info!(event = %name, "{what} (logged once per name)");
    } else {
        debug!(event = %name, "{what}");
    }
}

async fn send_world_data(
    shared: &Shared,
    conn: &mut Conn,
    entry: &mut Entry,
    context: &crate::world::content::EntryContext,
) -> Result<(), ConnError> {
    if !entry.world_data_sent {
        conn.send_all(&shared.content.world_data(context)).await?;
        entry.world_data_sent = true;
        debug!("world data sent");
    }
    Ok(())
}
