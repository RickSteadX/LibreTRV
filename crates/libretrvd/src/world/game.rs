//! The game connection: the world handshake, login, channel join and entry, after which the
//! player is in game, in the official order.
//!
//! ```text
//! client                                   trvd
//!   WORLD_HANDSHAKE {version, "1", account, email, 1}  ->   version checked
//!                                          <-  WORLD_HANDSHAKE_ACK {0: 1}   (no field 0: version refused, closed)
//!   WORLD_HANDSHAKE_DONE                   ->
//!                                          <-  WORLD_PRE_CHALLENGE {0: 20 constant bytes}
//!   WORLD_LOGIN {account, resp1 token, 1, constant, nonce, signature, ticket}  ->
//!                                               session, world, account and token checked
//!                                          <-  WORLD_LOGIN_FINISHED {1: token}   (never WORLD_XC_CHALLENGE)
//!                                              or {0: 00 00, 1: 0} refused, closed...
//!   Map-data connection, see mapdata.rs: WORLD_POST_LOGIN_ACK_ACK ...
//!   WORLD_CHANNEL_JOIN {0: world id}, WORLD_CHANNEL_JOIN2 {0: draw distance}  ->
//!                                          <-  HubEntry::world_data_messages (WORLD_DATA, spawns)...
//!   Then the map data, on the map-data connection ...
//!   WORLD_READY                            ->   the player enters the world (libretrv-world)
//!                                          <-  the custom items' WORLD_LOCALIZED_NOTICEs (protocol::custom_item_notices)
//!                                          <-  HubEntry::player_loaded_messages (services, WORLD_LOCAL_PLAYER_LOADED)
//!                                          <-  WORLD_PLAYER_FULL_DATA of each player present
//!   in game: MovementUpdate (answered by Confirm), SetClass (answered by the class-switch reply
//!            and the own update with the player's class rebuilt), the store's events of
//!            shop.rs, the game actions of actions.rs (Ping, jumps, SetInput, mounts,
//!            interactions), WORLD_COLUMN_REQUEST (the map column goes again, on the map data),
//!            WORLD_CHANNEL_JOIN2 on a change of the draw distance (map streaming follows it),
//!            SLASH_COMMAND_LIST_REQUEST and SLASH_COMMAND (crate::slash)
//! ```
//!
//! The handshake answers only the version. Every question about the session (whether a login of
//! this account is waiting, for this world, with this token) is answered at `WORLD_LOGIN`. P1
//! treats the world connect as its `VersionCheck` step, and a handshake ack without field 0 like
//! the AS version refusal. The login failure it knows is `WORLD_LOGIN_FINISHED` status `00 00`.
//! Refusing a missing session at the handshake would look like a version problem to such a client.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{Message, RawMessage};
use libretrv_entity::UpdateBuilder;
use libretrv_store::{AccountId, mask_glyph_id};
use libretrv_world::{EntityId, SessionId};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, trace};
use zeroize::Zeroize;

use super::actions::{self, Actions, EngineAbilities};
use super::host::{
    self, AllyLookKind, ClassBought, ClassRefusal, ClassSwitch, EquipRequest, Join, TickGate,
};
use super::inbox::Inbox;
use super::{Instance, inventory, log_end, net_event, shop};
use crate::net::{Conn, ConnError};
use crate::server::Shared;
use crate::sessions::{Session, WorldGrant, WorldRefusal};
use crate::store_actor::WorldHandle;
use crate::telemetry::{self, Outcome};
use crate::world_threads::{SeatGuard, leave_job};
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
        error: libretrv_codec::TypedError,
    },
    #[error("version {received:?} is not the profile's")]
    Version { received: String },
    #[error("WORLD_LOGIN names another account than the handshake")]
    AccountMismatch,
    #[error("world login of account {glyph} refused: {reason}")]
    Login { glyph: String, reason: WorldRefusal },
}

impl Refusal {
    /// Counts the refusal by its variant, a login's by the session's reason, never by their
    /// fields (`crate::telemetry`); a connection that broke is no refusal.
    fn count(&self, shared: &Shared) {
        match self {
            Self::Conn(_) => {}
            Self::Login { reason, .. } => shared.telemetry.refused(reason),
            other => shared.telemetry.refused(other),
        }
    }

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
    conn_id: u64,
) {
    let login = tokio::select! {
        () = shared.shutdown.cancelled() => {
            conn.end_reason("shutdown");
            return;
        }
        login = tokio::time::timeout_at(deadline, login(shared, instance, &mut conn, first)) => login,
    };
    let (grant, entity) = match login {
        Err(_) => {
            conn.scrub_last_segment();
            conn.end_reason("login_timeout");
            info!("world login not finished within timeouts.login; closing");
            return;
        }
        Ok(Err(refusal)) => {
            // A refused login may still hold the ticket in the last frame's buffers.
            conn.scrub_last_segment();
            conn.end_reason("login_refused");
            refusal.log();
            refusal.count(shared);
            return;
        }
        Ok(Ok(entered)) => entered,
    };
    if let Some(tally) = conn.tally() {
        let world = telemetry::world_label(&instance.world);
        let content = Some(shared.world_content.get());
        tally.in_world(world, Some(entity), grant.session.tag, content);
        tally.watch_session(grant.session.cancel.clone());
    }
    conn.logged_in();
    conn.count_for(grant.session.account.id);
    in_game(shared, instance, conn, grant, entity, conn_id).await;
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
        if !protocol::version_matches(&handshake.version, &shared.version_check.get()) {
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
    let (account_id, mut token, mut nonce, ticket) = {
        // The client constant is never decoded (protocol::without_client_constant).
        let login =
            wire::WorldLogin::from_raw_owned(protocol::without_client_constant(message), limits)
                .map_err(|error| Refusal::Malformed {
                    message: "WORLD_LOGIN",
                    error,
                })?;
        // In libre mode the login carries the session's ticket again: its token's digest, once
        // its signature verified; a ticket trvd did not sign is a token nobody holds.
        let ticket = shared.auth.libre_key().map(|key| {
            let (xml, signature) = (login.ticket_xml.expose(), login.signature.expose());
            crate::identity::tickets::world_ticket(xml, signature, key).unwrap_or([0; 32])
        });
        (
            login.account_id,
            login.resp1_token,
            login.session_nonce,
            ticket,
        )
    };
    conn.scrub_last_segment();
    if account_id != glyph {
        token.zeroize();
        nonce.zeroize();
        let _ = conn.send(&protocol::world_login_refused()).await;
        return Err(Refusal::AccountMismatch);
    }
    let entity = shared.next_entity_id();
    let result =
        shared
            .registry
            .world_login(glyph, instance.world.id, token, nonce, entity, ticket);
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
    /// The player is in its world (libretrv-world): leaving must be reported.
    joined: bool,
    /// Movement ticks dropped because [`host::TICKS_IN_FLIGHT`] were waiting.
    throttled_moves: u64,
    /// Event names already logged at info level.
    events_seen: HashSet<String>,
    /// The game actions' state ([`super::actions`]).
    actions: Actions,
    /// The abilities the engine runs, of the world's content ([`actions::EngineAbilities`]),
    /// shared by every connection ([`crate::server::Shared::engine_abilities`]).
    engine: Arc<EngineAbilities>,
    /// The player's ability inbox, from its entry on (`crate::world::inbox`).
    inbox: Option<Inbox>,
    /// The player's active class, as its entry gave it and its switches changed it.
    class: Option<i64>,
    /// The global inventory slot of the block the player chose with `EquipItem`.
    placeable: Option<i64>,
    /// The account's seat (`crate::world_threads`), from the join until the leave ran.
    seat: Option<SeatGuard>,
    /// The Claims window's looks waiting for their one answer ([`answer_looks`]), and when it is due.
    looks: u64,
    looks_due: Option<Instant>,
    /// A `SetSubclass` the world host took, its class and subclass, waiting for its answer
    /// ([`answer_subclass`]), and when that is due.
    subclass_due: Option<(Instant, (i64, i64))>,
    /// How the net event being handled was met ([`counted_net_event`]): set by [`note_event`]
    /// and [`note_unhandled`], `handled` otherwise.
    outcome: Outcome,
}

/// What the game connection needs while in game.
struct Player<'a> {
    shared: &'a Arc<Shared>,
    /// The login's session, for a world change (`crate::travel`).
    login: Arc<Session>,
    instance: &'a Arc<Instance>,
    context: crate::world::content::EntryContext,
    /// libretrv-world's handle for this world connection: its connection id, so that a later world
    /// login of the same session (which replaces this connection) never meets this one's leave.
    session: SessionId,
    account: AccountId,
    entity: EntityId,
    gate: TickGate,
    /// Cancelled once `WORLD_DATA` went out: the map-data connection waits for it.
    world_data_sent: CancellationToken,
    /// What the world host sends on this login's map-data connection ([`host::map_outbox`]).
    map_outbox: host::Outbox,
    /// The refusals counted for the telemetry ([`refused`]), shared with the connection's tally.
    refusals: Arc<AtomicU32>,
}

async fn in_game(
    shared: &Arc<Shared>,
    instance: &Arc<Instance>,
    mut conn: Conn,
    grant: WorldGrant,
    entity: u64,
    conn_id: u64,
) {
    let session = Arc::clone(&grant.session);
    let player = Player {
        shared,
        login: Arc::clone(&session),
        instance,
        context: instance.entry(&session, entity),
        session: SessionId(conn_id),
        account: session.account.id,
        entity: EntityId(entity),
        gate: TickGate::default(),
        world_data_sent: grant.world_data_sent.clone(),
        map_outbox: grant.map_outbox.clone(),
        refusals: conn
            .tally()
            .map_or_else(Arc::default, |tally| tally.refusals()),
    };
    let (outbox, mut inbox) = host::outbox();
    let fell_behind = inbox.fell_behind().clone();
    let mut outbox = Some(outbox);
    let mut entry = Entry {
        engine: shared.engine_abilities(),
        ..Entry::default()
    };
    // The futures every turn of the loop waits on, made once.
    let (game, departure) = (grant.game.cancelled(), grant.departure.wait());
    let (shutdown, behind) = (shared.shutdown.cancelled(), fell_behind.cancelled());
    let idle_timer = tokio::time::sleep(Duration::ZERO);
    tokio::pin!(game, departure, shutdown, behind, idle_timer);
    let mut idle_at = None;
    // When the outbox is written next at the soonest ([`WRITE_GAP`]).
    let mut outbox_after = None;
    loop {
        let idle = shared.timeouts.idle.map(|idle| conn.last_rx() + idle);
        if idle != idle_at
            && let Some(at) = idle
        {
            idle_timer.as_mut().reset(at);
        }
        idle_at = idle;
        let joined = entry.joined;
        let due = entry.actions.next_due();
        let looks_due = entry.looks_due;
        let subclass_due = entry.subclass_due.map(|(due, _)| due);
        let queued_due = conn.queued_due();
        let step: Result<(), ConnError> = tokio::select! {
            () = &mut game => {
                let ended = session.cancel.is_cancelled();
                conn.end_reason(if ended { "session_ended" } else { "replaced" });
                debug!("session ended or replaced; closing the world connection");
                break;
            }
            transfer = &mut departure => {
                // A world change: the transfer goes out, in the same write the frame that tells
                // the client everything it holds gone (`WorldHost::depart`). Then the map data and
                // this connection close, after the client has had the time to take the transfer
                // (crate::travel, [`after_transfer`]).
                if let Some(tally) = conn.tally() {
                    tally.transfer_begun();
                }
                // What the host told the player before goes first.
                if let Err(error) = send_waiting(&mut conn, &mut inbox, &mut outbox_after).await {
                    log_end(&error);
                    break;
                }
                let leaver = player.session;
                let (lead, gone) = match (&transfer, entry.joined) {
                    (Some(transfer), true) => {
                        let to = wire::WorldTransfer::from_raw(transfer).ok();
                        let to = to.and_then(|transfer| transfer.to_world_kind);
                        let time = instance.clock.time_at(std::time::Instant::now()).age;
                        let frame = instance.host.call_world(move |_, host| {
                            (host.depart_lead(leaver, to, time), host.depart(leaver))
                        });
                        frame.await.unwrap_or_default()
                    }
                    _ => Default::default(),
                };
                match transfer {
                    Some(transfer) => match send_transfer(&mut conn, (&lead, &transfer), &gone).await {
                        Ok(()) => {
                            info!("world change: the transfer went out");
                            let (waited, closed) = after_transfer(&mut conn, &grant.game).await;
                            if let Some(tally) = conn.tally() {
                                tally.transferred(waited, closed);
                            }
                        }
                        Err(error) => log_end(&error),
                    },
                    None => info!("world change: closing the world connection"),
                }
                break;
            }
            () = &mut shutdown => {
                conn.end_reason("shutdown");
                break;
            }
            () = &mut behind => {
                conn.end_reason("fell_behind");
                info!("the client stopped reading world events; closing its world connection");
                break;
            }
            () = &mut idle_timer, if idle.is_some() => {
                conn.end_reason("idle_timeout");
                info!("no data from the client within timeouts.idle; closing");
                break;
            }
            Some(frame) = next_frame(&mut inbox, outbox_after), if joined => {
                send_outbox(&mut conn, &mut inbox, frame, &mut outbox_after).await
            }
            () = sleep_until_opt(queued_due) => conn.send_queued().await,
            () = sleep_until_opt(due) => async {
                send_waiting(&mut conn, &mut inbox, &mut outbox_after).await?;
                actions_due(&player, &mut conn, &mut entry).await
            }.await,
            () = sleep_until_opt(looks_due) => {
                answer_looks(&player, &mut entry);
                Ok(())
            }
            () = sleep_until_opt(subclass_due) => async {
                send_waiting(&mut conn, &mut inbox, &mut outbox_after).await?;
                answer_subclass(&player, &mut conn, &mut entry).await
            }.await,
            received = conn.recv() => async {
                let message = received?;
                send_waiting(&mut conn, &mut inbox, &mut outbox_after).await?;
                handle(&player, &mut conn, &mut entry, &mut outbox, message).await
            }.await,
        };
        if let Err(error) = step {
            conn.end_reason(error.reason());
            log_end(&error);
            break;
        }
    }
    if entry.joined {
        shared.worlds.left(player.session);
        // Where its player stood, for its login after an unclean end (`Shared::left_world`).
        let left = player.session;
        let at = instance
            .host
            .call_world(move |_, host| host.position_of(left));
        shared.left_world(&session, &instance.world, at.await.ok().flatten());
        post_leave(
            shared,
            instance,
            player.session,
            player.account,
            entry.seat.take(),
        );
        info!(account = %session.account.id, entity, "left the world");
    }
    if entry.throttled_moves > 0 {
        info!(
            throttled = entry.throttled_moves,
            "movement updates were dropped on this connection while the world was busy"
        );
    }
    if entry.actions.dropped_relays() > 0 {
        info!(
            dropped = entry.actions.dropped_relays(),
            "action relays were dropped on this connection while the world was busy"
        );
    }
    if let Some(dropped) = entry.inbox.as_ref().map(Inbox::dropped).filter(|n| *n > 0) {
        info!(
            dropped,
            "ability inputs were dropped on this connection: its inbox was full"
        );
        if let Some(tally) = conn.tally() {
            tally.issue("pressure", "inbox_full", dropped);
        }
    }
    count_noted(&mut conn, &mut entry);
    conn.log_unparsed();
    drop(inbox);
    // The map-data connection follows this one.
    grant.game.cancel();
}

/// Takes `session`'s player out of `instance`'s world on its thread, the account's seat given
/// back as [`leave_job`] says.
fn post_leave(
    shared: &Shared,
    instance: &Instance,
    session: SessionId,
    account: AccountId,
    seat: Option<SeatGuard>,
) {
    let store_thread = WorldHandle::from(shared.store.clone());
    instance
        .host
        .post_world(leave_job(store_thread, session, account, seat));
}

/// Most outbox frames [`send_outbox`] writes at once, beside those [`WRITE_GAP`] held back.
const FRAMES_PER_WRITE: usize = 16;

/// The least time between two writes of the outbox. In a crowd movement relays come every few
/// milliseconds: those of this long share a frame, a wake and a write, where the official server
/// sent a frame about every 40.7 ms. A frame after a pause goes at once, and what waits goes before
/// anything the connection sends of its own ([`send_waiting`]).
const WRITE_GAP: Duration = Duration::from_millis(10);

/// The next frame of the world host's outbox, from `after` on ([`WRITE_GAP`]).
pub(super) async fn next_frame(
    inbox: &mut host::OutboxReader,
    after: Option<Instant>,
) -> Option<host::Frame> {
    if let Some(after) = after.filter(|after| *after > Instant::now()) {
        tokio::time::sleep_until(after).await;
    }
    inbox.recv_frame().await
}

/// Sends what [`WRITE_GAP`] holds back of the outbox now. An answer of the connection's own goes at
/// once and may say the same thing anew, as a slot's count: the client must not read what the host
/// told it earlier after that.
async fn send_waiting(
    conn: &mut Conn,
    inbox: &mut host::OutboxReader,
    after: &mut Option<Instant>,
) -> Result<(), ConnError> {
    if after.is_some()
        && let Some(frame) = inbox.try_recv_frame()
    {
        send_outbox(conn, inbox, frame, after).await?;
    }
    Ok(())
}

/// Sends `first`, a frame of the world host's outbox, with the frames queued behind it, in one
/// write (what the connection holds of its own first, [`Conn::queue`]), and tells the outbox how
/// long the socket took them ([`host::OutboxReader::wrote`]). Movement relays that follow one
/// another share a frame; any other frame stays as the host made it. `after` is when the next write
/// may go: `None`, at once, where more waits than one takes or the socket is slow.
pub(super) async fn send_outbox(
    conn: &mut Conn,
    inbox: &mut host::OutboxReader,
    first: host::Frame,
    after: &mut Option<Instant>,
) -> Result<(), ConnError> {
    // All that was held back goes, lest an answer pass the rest of it.
    let held = after.take().map_or(0, |_| inbox.len());
    let most = FRAMES_PER_WRITE + held;
    let mut waiting = vec![first];
    while waiting.len() < most
        && let Some(frame) = inbox.try_recv_frame()
    {
        waiting.push(frame);
    }
    let taken = waiting.len();
    let bytes = waiting.iter().map(host::Frame::encoded_len).sum();
    // The parts of each frame, and its messages while more relays may join them.
    let mut frames: Vec<Vec<&[RawMessage]>> = Vec::with_capacity(taken);
    let mut open = None;
    for frame in &waiting {
        let relays = frame.only_relays();
        match (open, frames.last_mut()) {
            (Some(held), Some(last)) if relays && held + frame.count() <= host::FRAME_MESSAGES => {
                last.extend(frame.parts());
                open = Some(held + frame.count());
            }
            _ => {
                frames.push(frame.parts().collect());
                open = relays.then(|| frame.count());
            }
        }
    }
    let frames: Vec<&[&[RawMessage]]> = frames.iter().map(Vec::as_slice).collect();
    let began = Instant::now();
    let sent = conn.send_parts(&frames).await;
    let took = began.elapsed();
    inbox.wrote(bytes, took);
    *after = (taken < most && took < WRITE_GAP).then(|| began + WRITE_GAP);
    sent
}

/// After `WORLD_TRANSFER`, how long the map-data connection stays open: the official server
/// closed it 0.29 s after the transfer (S1
/// section 1). trvd counts from the client's acknowledgement of the transfer where the kernel
/// tells it ([`after_transfer`]).
const MAP_DATA_OPEN_AFTER_TRANSFER: Duration = Duration::from_millis(290);

/// After `WORLD_TRANSFER`, how long the world connection waits at most for the client to close it,
/// before the round trip stretches it ([`after_transfer`]).
const WORLD_OPEN_AFTER_TRANSFER: Duration = Duration::from_millis(3000);

/// How often [`after_transfer`] asks the kernel whether the client acknowledged the transfer.
const ACK_POLL: Duration = Duration::from_millis(10);

/// The round trip [`after_transfer`] stretches the world wait by at most, eight times over.
const MAX_STRETCH_RTT: Duration = Duration::from_millis(1500);

/// Sends `transfer` in its frame after `lead` (`WorldHost::depart_lead`) and, in the same write,
/// the frame `gone` when it holds anything: the frame after the transfer despawns everything the
/// client held, within 2 ms (every transfer of the delve capture).
async fn send_transfer(
    conn: &mut Conn,
    (lead, transfer): (&[RawMessage], &RawMessage),
    gone: &[RawMessage],
) -> Result<(), ConnError> {
    let mut first = lead.to_vec();
    first.push(transfer.clone());
    match gone {
        [] => conn.send_frames(&[first.as_slice()]).await,
        gone => conn.send_frames(&[first.as_slice(), gone]).await,
    }
}

/// Keeps the world connection open after `WORLD_TRANSFER` while the client takes it; what the
/// client sends meanwhile is read and dropped. Gives how long it waited and whether the client
/// closed it.
async fn after_transfer(conn: &mut Conn, game: &CancellationToken) -> (Duration, bool) {
    let start = Instant::now();
    let mut probe = conn.tcp_probe();
    let first = probe.as_mut().and_then(crate::tcp_state::Probe::state);
    let stretch = first.map_or(Duration::ZERO, |state| state.rtt.min(MAX_STRETCH_RTT) * 8);
    let world = tokio::time::sleep_until(start + WORLD_OPEN_AFTER_TRANSFER + stretch);
    tokio::pin!(world);
    // Until the acknowledgement, no time is set; without the kernel's word, the fixed one.
    let mut map_data = match first {
        Some(state) if state.unacked > 0 => None,
        Some(_) | None => Some(start + MAP_DATA_OPEN_AFTER_TRANSFER),
    };
    let mut poll = tokio::time::interval(ACK_POLL);
    let mut map_data_open = true;
    let closed = loop {
        tokio::select! {
            () = sleep_until_opt(map_data), if map_data_open => {
                game.cancel();
                map_data_open = false;
            }
            _ = poll.tick(), if map_data_open && map_data.is_none() => {
                let now = Instant::now();
                match probe.as_mut().and_then(crate::tcp_state::Probe::state) {
                    Some(state) if state.unacked > 0 => {}
                    Some(_) => map_data = Some(now + MAP_DATA_OPEN_AFTER_TRANSFER),
                    None => map_data = Some((start + MAP_DATA_OPEN_AFTER_TRANSFER).max(now)),
                }
            }
            () = &mut world => {
                info!(waited_ms = start.elapsed().as_millis(), "world change: the client kept the world connection; closing it");
                break false;
            }
            received = conn.recv() => match received {
                Ok(message) => {
                    if let Some(tally) = conn.tally() {
                        tally.dropped(&message, Outcome::Dropped("after_transfer"));
                    }
                }
                Err(_) => {
                    info!(waited_ms = start.elapsed().as_millis(), "world change: the client closed the world connection");
                    break true;
                }
            },
        }
    };
    game.cancel();
    (start.elapsed(), closed)
}

async fn handle(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    outbox: &mut Option<host::Outbox>,
    message: RawMessage,
) -> Result<(), ConnError> {
    match message.type_id {
        wire::WorldChannelJoin::TYPE_ID => {
            let assigned = player.instance.wire_world_id();
            match wire::WorldChannelJoin::from_raw_with(&message, conn.parse_limits()) {
                Ok(join) if join.channel_id != Some(assigned) => debug!(
                    joined = ?join.channel_id,
                    assigned,
                    "channel join names another world; joining the assigned one"
                ),
                Ok(_) => {}
                Err(error) => {
                    conn.outcome(wire::WorldChannelJoin::TYPE_ID, Outcome::Undecodable);
                    debug!(%error, "WORLD_CHANNEL_JOIN does not decode; joining anyway");
                }
            }
            send_world_data(player, conn, entry).await?;
        }
        wire::WorldChannelJoin2::TYPE_ID => {
            draw_distance(player, conn, &message);
            send_world_data(player, conn, entry).await?;
        }
        wire::WorldReady::TYPE_ID => {
            send_world_data(player, conn, entry).await?;
            if !entry.joined
                && let Some(outbox) = outbox.take()
            {
                enter(player, conn, entry, outbox).await?;
            }
        }
        wire::WorldNetEvent::TYPE_ID => counted_net_event(player, conn, entry, message).await?,
        wire::WorldColumnRequest::TYPE_ID => column_request(player, conn, entry, &message),
        wire::WorldXcResponse::TYPE_ID => {
            let ignored = Outcome::Ignored("trvd never challenges");
            conn.outcome(wire::WorldXcResponse::TYPE_ID, ignored);
            debug!("WORLD_XC_RESPONSE although trvd never challenges; ignored");
        }
        wire::NetKeepalive::TYPE_ID => trace!("keepalive"),
        wire::WorldRename::TYPE_ID => rename_world(player, conn, entry, &message).await?,
        wire::SlashCommandListRequest::TYPE_ID => conn.send(&crate::slash::list()).await?,
        wire::SlashCommand::TYPE_ID => slash_command(player, conn, &message).await?,
        // The lair prompt's yes (builder FUN_140441880): a delve's laggard taken ahead.
        // The world connection is assumed, its handler sitting beside
        // RENAME_WORLD_RESULT's.
        wire::Exe06da29f6::TYPE_ID if entry.joined => {
            let session = player.session;
            _ = (player.instance.host).post_world(move |_, world| world.delve_ahead(session));
        }
        other => {
            conn.outcome(other, Outcome::Unhandled);
            debug!(message = %type_name(other), "message not handled yet");
        }
    }
    Ok(())
}

/// `/renameworld <name>`, `WORLD_RENAME {0: name}` (its builder `FUN_140476570` sends it on
/// this connection): the club world the player stands in named ([`crate::clubs::rename_world`]),
/// answered `RENAME_WORLD_RESULT`. The name is never logged.
async fn rename_world(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &Entry,
    message: &RawMessage,
) -> Result<(), ConnError> {
    if !entry.joined {
        conn.outcome(
            wire::WorldRename::TYPE_ID,
            Outcome::Ignored("before the entry"),
        );
        return Ok(());
    }
    let Ok(asked) = wire::WorldRename::from_raw_with(message, conn.parse_limits()) else {
        conn.outcome(wire::WorldRename::TYPE_ID, Outcome::Undecodable);
        return Ok(());
    };
    let name = asked
        .unknown_0
        .as_ref()
        .map_or("", |name| name.expose().as_str());
    let renamed = crate::clubs::rename_world(player.shared, &player.login, name).await;
    let answer = protocol::clubs::rename_world_result(renamed.as_deref().map_err(|key| *key));
    conn.send(&answer).await
}

/// A typed command the client has none of its own for (`SLASH_COMMAND`, crate::slash): run, and
/// its answer sent.
async fn slash_command(
    player: &Player<'_>,
    conn: &mut Conn,
    message: &RawMessage,
) -> Result<(), ConnError> {
    let command = match wire::SlashCommand::from_raw_with(message, conn.parse_limits()) {
        Ok(command) => command,
        Err(error) => {
            conn.outcome(wire::SlashCommand::TYPE_ID, Outcome::Undecodable);
            debug!(%error, "SLASH_COMMAND does not decode");
            return Ok(());
        }
    };
    let answer = crate::slash::run(player.shared, &player.login, player.instance, &command).await;
    for line in answer {
        conn.send(&line).await?;
    }
    Ok(())
}

/// The player enters its world at `WORLD_READY`: libretrv-world takes it in, then the hub entry's
/// messages after `WORLD_READY` and the players already there go out, the player's own entity built
/// as libretrv-world took the player in.
async fn enter(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    outbox: host::Outbox,
) -> Result<(), ConnError> {
    let shared = player.shared;
    // The own entity's bar entities (its abilities and chosen collectables) get their ids before
    // the join, so that the others' view of the player names the same ones.
    let embedded: Vec<u64> = (0..shared.hub_entry.embedded_entities())
        .map(|_| shared.next_entity_id())
        .collect();
    let join = Join {
        world: player.instance.world.id,
        session: player.session,
        account: player.account,
        entity: player.entity,
        outbox,
        map: Some(player.map_outbox.clone()),
        seat: host::Seat::Client,
        embedded: embedded.clone(),
        shown_name: None,
        clock: Some(Arc::clone(&player.instance.clock)),
        started: Some(player.login.started),
    };
    let (session, account) = (player.session, player.account);
    let Some(seat) = player
        .shared
        .worlds
        .seats
        .take(player.account, crate::world_threads::SEAT_WAIT)
        .await
    else {
        info!("the account's last world has not let its player go; it cannot enter this one");
        return Err(ConnError::Ended("the player could not enter its world"));
    };
    let joined = player
        .instance
        .host
        .call_world(move |store, world| {
            world.join_deferred(store, join).map(|(follower, present)| {
                let profile = world.own_profile(store, session);
                let now = std::time::Instant::now();
                let day = (
                    world.bonus_shown_day(),
                    world.contests_body(now),
                    world.challenge_service(session),
                    world.world_permissions(session),
                    world.live_events_body(now),
                );
                let mut services = world.club_entry_bodies(store, session);
                services.extend(world.fishing_entry_body(session));
                services.extend(world.delve_entry_bodies(session));
                world.club_member_seen(store, session);
                let throttle = (
                    world.delve_throttle(store, account),
                    world.delve_join_blob(session),
                );
                (
                    (follower, present),
                    profile,
                    world.inbox(session),
                    (day, services, throttle),
                )
            })
        })
        .await;
    let ((follower, present), profile, inbox, (day, service_bodies, (throttle, descriptor))) =
        match joined {
            Ok(Ok(joined)) => joined,
            Ok(Err(error)) => {
                refused(player, &error);
                if let Some(tally) = conn.tally() {
                    tally.close_refused(telemetry::CallKey::message(wire::WorldReady::TYPE_ID));
                }
                info!(%error, "the world refused the player");
                return Err(ConnError::Ended("the player could not enter its world"));
            }
            Err(gone) => {
                // A join job that panicked may have put the player in its world already: its leave
                // takes it out again, the seat held until it ran, as at any other leave.
                debug!(%gone, "the world host is gone");
                post_leave(shared, player.instance, session, player.account, Some(seat));
                return Err(ConnError::Ended("the world host is gone"));
            }
        };
    let (weekday, contests, challenge, permissions, live_events) = day;
    // From here on leaving must be reported, whatever happens to the sends below.
    entry.joined = true;
    if let Some(tally) = conn.tally() {
        tally.set_joined();
    }
    entry.seat = Some(seat);
    player
        .shared
        .worlds
        .entered(player.session, player.account, player.instance);
    entry.actions.follow_rides(inbox.clone());
    entry.inbox = inbox;
    // The players present are built here, off the world's thread (`host::Direct`), before the
    // connection sends anything of its outbox.
    let present = tokio::task::spawn_blocking(move || {
        let built = present.into_iter().filter_map(host::Direct::build);
        built.collect::<Vec<_>>()
    })
    .await
    .map_err(|_| ConnError::Ended("the players present could not be built"))?;
    // Time synchronizations on the world clock's whole minutes (actions::WorldClock).
    let (clock, period) = (&player.instance.clock, shared.timeouts.world_time_sync);
    let now = std::time::Instant::now();
    let first = clock.next_sync(now, period).saturating_duration_since(now);
    entry.actions.entered(Instant::now() + first, period);
    let mut context = player.context.clone();
    context.world_time = Some(clock.time_at(now));
    entry.class = profile.as_ref().map(|p| p.active_class);
    context.profile = profile;
    context.embedded_ids = embedded;
    context.weekday = Some(weekday);
    context.contests = contests;
    context.challenge = challenge;
    context.world_permissions = permissions;
    context.live_events = live_events;
    context.service_bodies = service_bodies;
    // A cave explorer's follower, in its own frame before the entry frame
    // (`WorldHost::join_deferred`); nothing in any other world.
    if !follower.is_empty() {
        conn.send_packed(&follower).await?;
    }
    // LibreTRV's own items' names, defined before the player's own entity shows them.
    conn.send_packed(&protocol::custom_item_notices(
        &player.shared.world_content.get().items,
    ))
    .await?;
    conn.send_packed(
        &player
            .instance
            .current_entry()
            .player_loaded_messages(&context),
    )
    .await?;
    // A delve's own 0x2F0, the frame after WORLD_LOCAL_PLAYER_LOADED.
    let touch = crate::delves::entry_touch(
        shared,
        player.instance,
        player.account,
        player.entity.0,
        throttle,
    );
    if let Some(touch) = touch {
        conn.send(&touch).await?;
    }
    // An adventure2 world's own 0x36 and 0x2F0, the frame after it (the Drowned World).
    let touch = (player.instance).adventure2_touch(shared, player.account, player.entity.0);
    if let Some(touch) = touch {
        conn.send(&touch).await?;
    }
    // A delve joined after its first tier: the world descriptor's level and respawn now.
    if let Some(descriptor) = descriptor {
        conn.send(&descriptor).await?;
    }
    // The local player exists now: its clubs go on the AS, its friends see where it is.
    if let Some(session) = player.shared.registry.in_world(player.account) {
        crate::clubs::entered_world(shared, &session);
        crate::friends::announce(shared, &session, true);
    }
    conn.send_packed(&present).await?;
    // An admin's world.tp to a place in this world.
    if let Some(at) = player.login.take_arrival() {
        conn.send(&protocol::teleport_to(player.entity.0, at))
            .await?;
        teleported(player, at);
    }
    conn.in_game();
    info!(
        account = %player.account,
        entity = player.entity.0,
        "in game"
    );
    Ok(())
}

/// [`net_event`], counted by the telemetry (`crate::telemetry`): the event under its name and
/// field 4, an RPC wrapper's RPC under its own, each with how its arm met it.
async fn counted_net_event(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    message: RawMessage,
) -> Result<(), ConnError> {
    let call = conn.tally().map(|tally| tally.event(&message));
    entry.outcome = Outcome::Handled;
    entry.actions.take_rpc_outcome();
    let joined = entry.joined;
    let done = net_event(player, conn, entry, message).await;
    if let (Some(call), Some(tally)) = (call, conn.tally()) {
        let (event, rpc) = if joined {
            let rpc = entry.actions.take_rpc_outcome().unwrap_or(entry.outcome);
            (entry.outcome, rpc)
        } else {
            (Outcome::BeforeEntry, Outcome::BeforeEntry)
        };
        tally.event_done(call, event, rpc);
    }
    count_noted(conn, entry);
    done
}

/// Gives the caps and desyncs the game actions met to the connection's tally.
fn count_noted(conn: &mut Conn, entry: &mut Entry) {
    let noted = entry.actions.take_noted();
    if let Some(tally) = conn.tally() {
        for (class, key, n) in noted {
            tally.issue(class, key, n);
        }
    }
}

/// Counts `refusal` of the request being handled (`crate::telemetry`): by its type and variant
/// ([`crate::telemetry::Telemetry::refused`]), and so that the request closes as refused.
fn refused<T: std::fmt::Debug>(player: &Player<'_>, refusal: &T) {
    player.shared.telemetry.refused(refusal);
    player.refusals.fetch_add(1, Ordering::Relaxed);
}

/// `WORLD_NET_EVENT` from the client: `MovementUpdate` moves the player, `SetClass` switches
/// its class, the world host's requests go there and the game actions to [`super::actions`];
/// anything else is logged by name and parameter kinds, never values, and ignored.
async fn net_event(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    message: RawMessage,
) -> Result<(), ConnError> {
    // The name is read first, so an event that does not decode still shows in the log.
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
            debug!(%error, "WORLD_NET_EVENT does not decode");
            note_event(entry, &name, "net event that does not decode; ignored");
            entry.outcome = Outcome::Undecodable;
            return Ok(());
        }
    };
    // A cave's calls and the geode owners' events go to their owners first (`host::geode`).
    if entry.joined
        && let Some(call) = geode_call(player, &event)
        && geode_event(player, call).await
    {
        return Ok(());
    }
    if let Some(consumed) = consumed_item(&event) {
        consume_event(player, entry, consumed, &name).await;
        return Ok(());
    }
    if let Some((card, club)) = club_card_name(&event) {
        if entry.joined {
            crate::clubs::create(player.shared, &player.login, Some(card), &club).await;
        } else {
            trace!("a Club Card's name before the player entered its world; ignored");
        }
        return Ok(());
    }
    if let Some((item, locked)) = deconstruct_lock(&event) {
        lock_event(player, entry, item, locked).await;
        return Ok(());
    }
    if let Some(open) = lockbox_open(&event) {
        open_event(player, entry, open).await;
        return Ok(());
    }
    if let Some(phone) = phone_use(&event) {
        phone_event(player, entry, phone).await;
        return Ok(());
    }
    if let Some((item, rename)) = rename_use(&event) {
        if entry.joined {
            crate::renames::item_used(player.shared, &player.login, item, rename).await;
        } else {
            trace!("a rename before the player entered its world; ignored");
        }
        return Ok(());
    }
    if let Some(terraform) = terraformer_rpc(&event) {
        terraform_event(player, entry, terraform).await;
        return Ok(());
    }
    if let Some(answer) = use_answer(&event) {
        use_answer_event(player, entry, answer).await;
        return Ok(());
    }
    if let Some(grant) = item_grant(&event) {
        return grant_event(player, conn, entry, grant).await;
    }
    match event.event_name.as_str() {
        net_event::MOVEMENT_UPDATE => movement(player, conn, entry, &event, &name).await,
        counter if TRADE_COUNTERS.iter().any(|(event, _)| *event == counter) => {
            trade_counter(conn, entry, &event, &name);
            Ok(())
        }
        net_event::ASSIGN_TO_HUB_WORLD => {
            to_hub(player, "the game menu's hub entry").await;
            Ok(())
        }
        net_event::SET_CLASS => {
            set_class(player, entry, &event, &name).await;
            Ok(())
        }
        net_event::SET_SUBCLASS if event.event_constant == Some(net_event::SET_CLASS_CONSTANT) => {
            set_subclass(player, conn, entry, &event, &name).await
        }
        net_event::UNLOCK_STARTER_CLASS | net_event::SET_STARTER_CLASS_SELECTED
            if event.event_constant == Some(net_event::SET_CLASS_CONSTANT) =>
        {
            starter_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::SET_CLASS_SORT_OPTION
            if event.event_constant == Some(net_event::SET_CLASS_CONSTANT) =>
        {
            class_sort_event(player, entry, &event, &name);
            Ok(())
        }
        club if event.event_constant == Some(net_event::CLUB_COMPONENT_ID)
            && (net_event::CLUB_EVENTS.contains(&club)
                || net_event::CLUB_EVENTS_UNSERVED.contains(&club)) =>
        {
            club_event(player, entry, &event, &name).await;
            Ok(())
        }
        asked
            if event.event_constant == Some(net_event::FIXTURE_COMPONENT_ID)
                && net_event::FIXTURE_EVENTS.contains(&asked) =>
        {
            fixture_event(player, entry, &event, &name).await;
            Ok(())
        }
        asked
            if event.event_constant == Some(net_event::PROGRESSION_COMPONENT_ID)
                && net_event::PROGRESSION_EVENTS.contains(&asked) =>
        {
            progression_event(player, entry, &event, &name);
            Ok(())
        }
        asked
            if event.event_constant == Some(net_event::MERCHANT_COMPONENT_ID)
                && net_event::MERCHANT_EVENTS.contains(&asked) =>
        {
            merchant_event(player, entry, &event, &name);
            Ok(())
        }
        asked
            if event.event_constant == Some(net_event::HEAD_COMPONENT_ID)
                && net_event::HEAD_EVENTS.contains(&asked) =>
        {
            head_event(player, entry, &event, &name);
            Ok(())
        }
        asked
            if event.event_constant == Some(net_event::HEAD_COMPONENT_ID)
                && net_event::HEAD_LEFTOVERS.contains(&asked) =>
        {
            // The barbershop's own marks: what it applies comes in `ApplyPreview`.
            note_event(
                entry,
                &name,
                "a barbershop mark the applied look carries; taken",
            );
            Ok(())
        }
        asked
            if event.event_constant == Some(net_event::OBJECTIVES_COMPONENT_ID)
                && net_event::OBJECTIVE_EVENTS.contains(&asked) =>
        {
            objective_event(player, entry, &event, &name);
            Ok(())
        }
        asked
            if event.event_constant == Some(net_event::MATCHMAKING_COMPONENT_ID)
                && net_event::GATEWAY_EVENTS.contains(&asked) =>
        {
            gateway_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::BANISH_NPC
            if event.event_constant == Some(net_event::FIXTURE_PLACEMENT_COMPONENT_ID) =>
        {
            banish_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::EQUIP_ITEM => equip_item(player, conn, entry, &event, &name).await,
        net_event::UNEQUIP_ITEM => {
            equip_request(player, entry, &event, &name, EquipRequest::Unequip).await;
            Ok(())
        }
        net_event::UNEQUIP_AND_REMOVE => {
            equip_request(player, entry, &event, &name, EquipRequest::Remove).await;
            Ok(())
        }
        net_event::EQUIP => equip(player, entry, &event, &name).await,
        net_event::SET_FAVORITE if event.event_constant == Some(net_event::TITLES_COMPONENT_ID) => {
            title_event(player, entry, &event, &name).await;
            Ok(())
        }
        net_event::EQUIP_TITLE | net_event::UNEQUIP_TITLE | net_event::SET_SEEN => {
            title_event(player, entry, &event, &name).await;
            Ok(())
        }
        net_event::SET_PREFERRED_NAME_COLOR_TYPE => {
            title_event(player, entry, &event, &name).await;
            Ok(())
        }
        net_event::SET_FAVORITE | net_event::SWAP_FAVORITE_POSITIONS => {
            favorite_event(player, entry, &event, &name).await;
            Ok(())
        }
        net_event::UNEQUIP => unequip(player, entry, &event, &name).await,
        net_event::EQUIP_SKIN | net_event::UNEQUIP_SKIN => {
            let on = event.event_name == net_event::EQUIP_SKIN;
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            match params.first().and_then(text_param) {
                Some(skin) => put_costume(player, entry, skin, on).await,
                None => note_event(entry, &name, "a skin event without a name; ignored"),
            }
            Ok(())
        }
        net_event::EQUIP_APPEARANCE_SERVER | net_event::UNEQUIP_APPEARANCE_SERVER => {
            let on = event.event_name == net_event::EQUIP_APPEARANCE_SERVER;
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            match params.first().and_then(text_param) {
                Some(style) => put_style(player, entry, style, on).await,
                None => note_event(entry, &name, "a style event without a name; ignored"),
            }
            Ok(())
        }
        net_event::EQUIP_PET_APPEARANCE
        | net_event::UNEQUIP_PET_APPEARANCE
        | net_event::EQUIP_GEODE_COMPANION_APPEARANCE
        | net_event::UNEQUIP_GEODE_COMPANION_APPEARANCE => {
            let pet = matches!(
                event.event_name.as_str(),
                net_event::EQUIP_PET_APPEARANCE | net_event::UNEQUIP_PET_APPEARANCE
            );
            let which = if pet {
                AllyLookKind::Pet
            } else {
                AllyLookKind::Companion
            };
            let on = event.event_name.starts_with("Equip");
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            match params.first().and_then(text_param).filter(|_| on) {
                Some(key) => put_ally_look(player, entry, which, Some(key)).await,
                None if !on => put_ally_look(player, entry, which, None).await,
                None => note_event(entry, &name, "an ally look without a key; ignored"),
            }
            Ok(())
        }
        net_event::LOOT | net_event::SET_MIN_LOOT_ALL_RARITY => {
            loot_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::OPEN_PORTAL
            if event.event_constant == Some(net_event::OPEN_PORTAL_COMPONENT) =>
        {
            station_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::INTERACT_WITH_BLOCK => {
            station_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::TOUCH_GARDENING
            if event.event_constant == Some(net_event::TOUCH_GARDENING_COMPONENT) =>
        {
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            let Some(interactive) = params.first().and_then(net_event::Param::as_i64) else {
                note_event(entry, &name, "a TouchGardening in another layout; ignored");
                return Ok(());
            };
            let session = player.session;
            _ = (player.instance.host)
                .post_world(move |_, world| world.touch_gardening(session, interactive));
            Ok(())
        }
        held if inventory::INVENTORY_EVENTS.contains(&held) => {
            inventory_event(player, entry, &event, &name).await;
            Ok(())
        }
        transfer
            if inventory::CHEST_TRANSFER_EVENTS.contains(&transfer)
                && event.event_constant == Some(inventory::CHEST_TRANSFER_INDEX) =>
        {
            chest_transfer_event(player, entry, &event, &name);
            Ok(())
        }
        store if shop::STORE_EVENTS.contains(&store) => {
            store_event(player, conn, entry, &event, &name).await
        }
        craft
            if event.event_constant == Some(net_event::CRAFTING_COMPONENT_ID)
                && net_event::CRAFTING_EVENTS.contains(&craft) =>
        {
            crafting_event(player, entry, &event, &name).await;
            Ok(())
        }
        forge if net_event::is_forge(forge, event.event_constant) => {
            forge_event(player, entry, &event, &name).await;
            Ok(())
        }
        collect
            if event.event_constant == Some(net_event::DECONSTRUCT_COMPONENT_ID)
                && net_event::DECONSTRUCT_EVENTS.contains(&collect) =>
        {
            deconstruct_event(player, entry, &event, &name).await;
            Ok(())
        }
        net_event::SET_TRIGGERED_BY_INDEX
            if event.event_constant == Some(net_event::TUTORIAL_COMPONENT_ID) =>
        {
            flag_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::SET_WEAPONS_VISIBLE
            if event.event_constant == Some(net_event::MOUNT_STATE_COMPONENT_ID) =>
        {
            flag_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::SET_FLAGGED_ACHIEVEMENT => {
            flag_event(player, entry, &event, &name);
            Ok(())
        }
        net_event::SEND_TUTORIAL_STORY_POPUP_SHOWN
        | net_event::SEND_TUTORIAL_BOMBER_ROYALE_SHOWN
            if event.event_constant == Some(net_event::OBJECTIVES_COMPONENT_ID) =>
        {
            // The authority's handlers, shared slots 30 and 29 (`FUN_140726650`, `FUN_140726560`;
            // the thunk `FUN_1402159b8` reaches slot 29), raise the `tutorialstory` and
            // `bomberroyale` objectives' events; with none held the player's own 0x23A keeps its
            // fields. Nothing else answers.
            if entry.joined {
                let story = event.event_name == net_event::SEND_TUTORIAL_STORY_POPUP_SHOWN;
                let session = player.session;
                _ = (player.instance.host)
                    .post_world(move |_, world| world.tutorial_popup_shown(session, story));
            }
            Ok(())
        }
        net_event::RESET_UPGRADE_SLOT if foreign_reset(&event, player.entity) => Ok(()),
        net_event::RESET_UPGRADE_SLOT
            if entry.joined
                && event.event_constant == Some(net_event::UPGRADE_SLOT_COMPONENT_ID) =>
        {
            // The own 0x372 at its default, no slot chosen.
            let mut slot = libretrv_entity::Delta::new(net_event::UPGRADE_SLOT_WIRE)
                .expect("0x372 is in the component schema");
            slot.set(0, libretrv_entity::Val::Int(-1))
                .expect("0x372 f0 is an int");
            let mut run = UpdateBuilder::new();
            run.push_delta(&slot);
            conn.send_packed(&[protocol::entity_update(player.entity.0, &[run.bytes()])])
                .await
        }
        net_event::DOWNGRADE_ITEM
            if event.event_constant == Some(net_event::UPGRADE_SLOT_COMPONENT_ID) =>
        {
            // No capture shows what the authority did with it.
            note_event(
                entry,
                &name,
                "an item downgrade, which trvd has no rules for; refused",
            );
            Ok(())
        }
        debug if net_event::DEBUG_EVENTS.contains(&debug) => {
            note_event(
                entry,
                &name,
                "a client debug switch, no player's to set; refused",
            );
            Ok(())
        }
        action if net_event::ACTION_EVENTS.contains(&action) => {
            game_action(player, conn, entry, &event, &name).await
        }
        net_event::CLIENT_SEEN_ALL
            if entry.joined && event.event_constant == Some(net_event::CLAIMS_COMPONENT_ID) =>
        {
            // The window sends one look per claim it lists, all in one frame: one answer for all.
            entry.looks += 1;
            let due = Instant::now() + super::EQUIP_ANSWER_DELAY;
            entry.looks_due.get_or_insert(due);
            Ok(())
        }
        net_event::NOTIFY_OPENED_UI | net_event::REFRESH_DAILY_REWARDS
            if entry.joined
                && event.event_constant == Some(net_event::LOGIN_REWARDS_COMPONENT_ID) =>
        {
            let (session, opened) = (
                player.session,
                event.event_name == net_event::NOTIFY_OPENED_UI,
            );
            let host = &player.instance.host;
            _ = host.post_world(move |store, world| world.login_rewards(store, session, opened));
            Ok(())
        }
        board
            if entry.joined
                && event.event_constant == Some(net_event::LEADERBOARDS_COMPONENT_ID)
                && net_event::BOARD_REQUESTS.contains(&board) =>
        {
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            let session = player.session;
            match net_event::board_request(&event.event_name, &params) {
                Some(ask) => {
                    _ = player.instance.host.post_world(move |store, world| {
                        world.board(store, session, ask, std::time::Instant::now());
                    })
                }
                None => note_event(
                    entry,
                    &name,
                    "a leaderboard request in another layout; ignored",
                ),
            }
            Ok(())
        }
        net_event::ADD_FAVORITE | net_event::REMOVE_FAVORITE
            if entry.joined
                && event.event_constant == Some(net_event::LEADERBOARDS_COMPONENT_ID) =>
        {
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            let (session, add) = (player.session, event.event_name == net_event::ADD_FAVORITE);
            match params.first().and_then(net_event::Param::as_i64) {
                Some(board) => {
                    _ = player.instance.host.post_world(move |store, world| {
                        world.favorite(store, session, (board, add), std::time::Instant::now());
                    })
                }
                None => note_event(entry, &name, "a favourite in another layout; ignored"),
            }
            Ok(())
        }
        net_event::CLIENT_CLAIMED | net_event::CLIENT_CLAIMED_ALL if entry.joined => {
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            let id = params.first().and_then(text_param);
            let (session, all) = (
                player.session,
                event.event_name == net_event::CLIENT_CLAIMED_ALL,
            );
            // The client keeps its own cooldowns: answered without holding it; a CLAIM
            // carries its arrival for the host's own window.
            let host = &player.instance.host;
            match id {
                Some(id) if !all => {
                    let at = std::time::Instant::now();
                    _ = host.post_world(move |store, world| world.claim(store, session, &id, at))
                }
                None if all => {
                    _ = host.post_world(move |store, world| world.claim_all(store, session))
                }
                _ => note_event(entry, &name, "a claim in another layout; ignored"),
            }
            Ok(())
        }
        net_event::SET_HAS_SEEN_CHALLENGE_ALERT
            if entry.joined && event.event_constant == Some(net_event::CHALLENGES_COMPONENT_ID) =>
        {
            let session = player.session;
            let host = &player.instance.host;
            _ = host.post_world(move |store, world| world.challenge_alert_seen(store, session));
            Ok(())
        }
        trade
            if entry.joined
                && event.event_constant == Some(net_event::ESCROW_COMPONENT_ID)
                && net_event::TRADE_EVENTS.contains(&trade) =>
        {
            trade_event(player, entry, &event, &name).await;
            Ok(())
        }
        tether
            if entry.joined
                && event.event_constant == Some(net_event::TETHER_COMPONENT_ID)
                && net_event::TETHER_EVENTS.contains(&tether) =>
        {
            // Its params name entities alone, never a player by name.
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            let (session, name) = (player.session, event.event_name.clone());
            let at = std::time::Instant::now();
            let host = &player.instance.host;
            _ = host.post_world(move |_, world| world.tether_event(session, &name, &params, at));
            Ok(())
        }
        net_event::INVITE_PLAYER | net_event::JOIN_PLAYER
            if entry.joined && event.event_constant == Some(net_event::SOCIAL_COMPONENT_ID) =>
        {
            social_event(player, conn, entry, &event, &name).await
        }
        net_event::INVITE_PLAYER_TO_PVP_TEAM
        | net_event::RESPOND_TO_PVP_INVITE
        | net_event::ON_JOIN_PVP_RESPONSE
            if entry.joined && event.event_constant == Some(net_event::SOCIAL_COMPONENT_ID) =>
        {
            pvp_team_event(player, conn, entry, &event, &name).await
        }
        net_event::REQUEST_SPECIFIC_WORLD
            if entry.joined && event.event_constant == Some(net_event::SOCIAL_COMPONENT_ID) =>
        {
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            match params.first().and_then(net_event::Param::as_i64) {
                Some(world) => {
                    crate::travel::specific_world(player.shared, &player.login, world).await
                }
                None => note_unhandled(entry, &name, &event.params.bytes),
            }
            Ok(())
        }
        net_event::ADD_TO_FAVORITES | net_event::REMOVE_FROM_FAVORITES
            if entry.joined && event.event_constant == Some(net_event::WORLD_LOG_COMPONENT_ID) =>
        {
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            let session = player.session;
            let host = &player.instance.host;
            match params.first().and_then(net_event::Param::as_i64) {
                _ if event.event_name == net_event::ADD_TO_FAVORITES => {
                    _ = host.post_world(move |store, world| world.add_to_favorites(store, session));
                }
                Some(liked) => {
                    _ = host.post_world(move |store, world| {
                        world.remove_from_favorites(store, session, liked);
                    });
                }
                None => note_unhandled(entry, &name, &event.params.bytes),
            }
            Ok(())
        }
        market
            if entry.joined
                && event.event_constant == Some(net_event::MARKET_COMPONENT_ID)
                && net_event::MARKET_EVENTS.contains(&market) =>
        {
            market_event(player, entry, &event, &name).await;
            Ok(())
        }
        // The schema gives `PendingPlayerAdded` both ways: one naming the player's own entity on
        // a post is a use of it (the client probably never sends it).
        net_event::PENDING_PLAYER_ADDED
            if entry.joined && event.event_constant == Some(net_event::TRADE_POST_COMPONENT_ID) =>
        {
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            let own = params.first().and_then(net_event::Param::as_i64);
            if own.and_then(|own| u64::try_from(own).ok()) == Some(player.entity.0) {
                let (session, post) = (player.session, event.entity_id);
                _ = (player.instance.host)
                    .post_world(move |store, world| world.post_used(store, session, post));
            } else {
                note_event(
                    entry,
                    &name,
                    "a PendingPlayerAdded not naming the player; ignored",
                );
            }
            Ok(())
        }
        slot if net_event::CORNERSTONE_EVENTS.contains(&slot) => {
            cornerstone_event(player, entry, &event, &name).await;
            Ok(())
        }
        // The client's diagnostics: the telemetry keeps LogBandwidth's and LogMemory's figures and
        // counts each report (`crate::telemetry::conn`). LogFps' blob is counted, but its layout
        // is still unread. The client waits for no answer.
        "LogBandwidth" | "LogFps" | "LogMemory" => {
            note_event(
                entry,
                &name,
                "a client's diagnostics report, kept by the telemetry; nothing answers it",
            );
            Ok(())
        }
        _ => {
            note_unhandled(entry, &name, &event.params.bytes);
            Ok(())
        }
    }
}

/// The one answer to a burst of the Claims window's looks, [`super::EQUIP_ANSWER_DELAY`] after its
/// first (92 to 166 ms), done by the world host ([`host::WorldHost::claims_seen`])
/// without holding this connection.
fn answer_looks(player: &Player<'_>, entry: &mut Entry) {
    let (session, looks) = (player.session, std::mem::take(&mut entry.looks));
    entry.looks_due = None;
    player.instance.host.post_world(move |store, world| {
        if let Err(error) = world.claims_seen(store, session, looks) {
            tracing::warn!(%error, "the claims' look was not answered");
        }
    });
}

/// A game action ([`super::actions`]): the player's answer goes out at once, the others' through
/// the world host.
async fn game_action(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    if !entry.joined {
        trace!(event = %name, "game action before the player entered its world; ignored");
        return Ok(());
    }
    let params = match net_event::parse_params(&event.params.bytes) {
        Ok(params) => params,
        Err(error) => {
            debug!(event = %name, %error, "game action parameters do not read");
            note_event(
                entry,
                name,
                "game action whose parameters do not read; ignored",
            );
            return Ok(());
        }
    };
    let content = player.shared.world_content.get();
    let mut context = actions::Context::new(
        player.instance,
        &content,
        &entry.engine,
        player.entity.0,
        Instant::now(),
    );
    context.component = event.event_constant;
    context.catalog = Some(&player.shared.catalog);
    let Some(answer) = entry.actions.on_event(&context, &event.event_name, &params) else {
        note_event(entry, name, "game action in another layout; ignored");
        return Ok(());
    };
    let (shared, session, now) = (player.shared, player.session, context.now);
    let own = entry
        .actions
        .carry_out(
            shared,
            &player.instance.host,
            session,
            entry.inbox.as_ref(),
            answer,
            now,
        )
        .await;
    let ping = event.event_name == net_event::PING;
    for frame in own {
        if ping && player.shared.relaying.lanes.per_think {
            // The answer joins the next frame, at most a think later ([`movement`]'s `Confirm`).
            for message in frame {
                conn.queue(message).await?;
            }
        } else {
            conn.send_frame(&frame).await?;
        }
    }
    // Leaving build mode puts the chosen block away: no Placeable is bound outside build mode, as
    // on the official entry (slot type 9 at -1).
    if event.event_name == net_event::SET_MODE
        && params.first().and_then(net_event::Param::as_i64) == Some(0)
        && entry.placeable.take().is_some()
        && entry.class.is_some()
    {
        let session = player.session;
        let body = player
            .instance
            .host
            .call_world(move |store, world| {
                world.choose_block(session, None);
                world.equipment(store, session, None)
            })
            .await;
        if let Ok(Some(body)) = body {
            conn.send_packed(&[equipment_update(player.entity.0, body)])
                .await?;
        }
    }
    Ok(())
}

/// `WORLD_ENTITY_UPDATE` of `entity` with the whole equipment component `body`
/// ([`HubEntry::equipment`]).
fn equipment_update(entity: u64, body: Vec<u8>) -> RawMessage {
    let mut run = UpdateBuilder::new();
    run.push_raw(protocol::EQUIPMENT_COMPONENT, body);
    protocol::entity_update(entity, &[run.bytes()])
}

/// The game actions' answers that fell due: cooldowns, a teleport, the world clock; and the
/// strikes of attacks, which go to the world host.
async fn actions_due(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
) -> Result<(), ConnError> {
    let now = Instant::now();
    for counter in entry.inbox.iter().flat_map(Inbox::take_stopped) {
        entry.actions.stop_swings(counter);
    }
    let strikes = entry.actions.attacks(now);
    entry.actions.post_strikes(
        player.shared,
        &player.instance.host,
        player.session,
        strikes,
    );
    let content = player.shared.world_content.get();
    let context = actions::Context::new(
        player.instance,
        &content,
        &entry.engine,
        player.entity.0,
        now,
    );
    for frame in entry.actions.due(&context) {
        conn.send_frame(&frame).await?;
    }
    if let Some(to) = entry.actions.take_teleported() {
        teleported(player, to);
    }
    if entry.actions.take_recall() {
        let world = &player.instance.world;
        match host::geode::exits::recall_target(world.kind, player.account, world.id) {
            host::geode::Route::Handled(destination) => {
                info!(account = %player.account, "the recall to a cave's destination");
                let _ =
                    crate::travel::change_world(player.shared, &player.login, destination).await;
            }
            host::geode::Route::NotHandled => to_hub(player, "the recall").await,
        }
    }
    if let Some(target) = entry.actions.take_revive() {
        let session = player.session;
        _ = (player.instance.host).post_world(move |_, world| world.revive(session, target));
    }
    Ok(())
}

/// The player was sent `TeleportTo (to)` on its world connection: the world host sends the map
/// columns there at once (`WorldHost::send_burst`).
fn teleported(player: &Player<'_>, to: [f32; 3]) {
    let session = player.session;
    _ = (player.instance.host).post_world(move |_, world| world.send_burst(session, to));
}

/// A world change of the player to the hub, asked for by `what` (the menu's hub entry, the
/// recall); nothing in the hub itself, where the recall teleports instead.
async fn to_hub(player: &Player<'_>, what: &'static str) {
    if player.instance.world.kind == libretrv_store::WorldKind::Hub {
        debug!(
            what,
            "a world change to the hub asked for in the hub; ignored"
        );
        return;
    }
    info!(account = %player.account, what, "world change to the hub");
    let _ = crate::travel::change_world(
        player.shared,
        &player.login,
        crate::travel::Destination::Hub,
    )
    .await;
}

/// `WORLD_COLUMN_REQUEST {0: x, 1: z}`: the client lacks the map column at that origin while it
/// holds the four beside it; the world host
/// sends it again if the player holds it ([`super::host::WorldHost::column_requested`]).
fn column_request(player: &Player<'_>, conn: &mut Conn, entry: &mut Entry, message: &RawMessage) {
    if !entry.joined {
        trace!("WORLD_COLUMN_REQUEST before the player entered its world; ignored");
        return;
    }
    match wire::WorldColumnRequest::from_raw_with(message, conn.parse_limits()) {
        Ok(request) => {
            // Fields 0 and 1: the origin's x and z (the schema keeps an extracted type's field names).
            let origin = [
                request.unknown_0.unwrap_or(0),
                request.unknown_1.unwrap_or(0),
            ];
            entry
                .actions
                .post_column_request(&player.instance.host, player.session, origin);
        }
        Err(error) => {
            conn.outcome(wire::WorldColumnRequest::TYPE_ID, Outcome::Undecodable);
            debug!(%error, "WORLD_COLUMN_REQUEST does not decode; ignored");
        }
    }
}

/// A `MovementUpdate`: confirmed to the client with its own time, and posted to the world host
/// without waiting. The actor field is not trusted: the connection knows its player.
async fn movement(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    if !entry.joined {
        trace!("MovementUpdate before the player entered its world; ignored");
        return Ok(());
    }
    let update = net_event::parse_params(&event.params.bytes)
        .ok()
        .and_then(|params| net_event::movement_update(&params));
    let Some(update) = update else {
        note_event(entry, name, "MovementUpdate in another layout; ignored");
        return Ok(());
    };
    // The client's clock is the world clock its entry gave it (super::actions::WorldClock).
    if !player.login.is_loaded() {
        player.login.set_loaded(true);
        debug!(account = %player.account, "the client loaded its world");
        let session = player.session;
        if !player
            .instance
            .host
            .post_world(move |store, world| world.client_loaded(store, session))
        {
            trace!("the world host is gone; the load not told");
        }
        // Not with the entry: the client marks the Welcome screen as shown and then closes every
        // window as it leaves its loading screen (103-475 `0x140281ed0`, `0x140466c60`). None in a
        // tutorial world, so that it first opens in the hub, nor in the Drowned World.
        if player.context.welcome {
            conn.send(&protocol::login_bonus(player.entity.0)).await?;
        }
    }
    let cave = player.instance.world.kind == libretrv_store::WorldKind::GeodeCave;
    let mut answer = entry.actions.landed(player.entity.0, update.velocity, cave);
    // A dragon flown level stands still on the vertical too: the ground under it tells.
    if update.velocity[1] == 0.0 && entry.actions.glides_off_mount() {
        let (session, at) = (player.session, update.position);
        let stands = move |_: &mut _, world: &mut crate::world::host::WorldHost| {
            world.stands_at(session, at)
        };
        if player.instance.host.call_world(stands).await == Ok(true) {
            let down = entry.actions.touched_down(player.entity.0);
            answer.get_or_insert_default().extend(down);
        }
    }
    if let Some(answer) = answer {
        let own = entry
            .actions
            .carry_out(
                player.shared,
                &player.instance.host,
                player.session,
                entry.inbox.as_ref(),
                answer,
                Instant::now(),
            )
            .await;
        for frame in own {
            conn.send_frame(&frame).await?;
        }
    }
    let excused = entry.actions.excuses(Instant::now());
    match player.gate.tick(player.session, &update) {
        Some(tick) => {
            let tick = tick.excused(excused);
            if !player.instance.host.post_tick(tick) {
                trace!("the world host is gone; movement dropped");
            }
        }
        None => {
            entry.throttled_moves += 1;
            let counted = &player.shared.counted;
            counted.ticks_dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
    let confirm = protocol::confirm_event(player.entity.0, update.time);
    if player.shared.relaying.lanes.per_think {
        // In the next frame, at most a think later, as the official server answered.
        conn.queue(confirm).await
    } else {
        conn.send(&confirm).await
    }
}

/// `EquipItem (int global slot)`: the player chose the item in that inventory slot. An item of its
/// build bag becomes its Placeable binding (the client only asks, the authority writes 0x84;
/// `FUN_1407c13f0`); any other item is an equip of gear ([`equip_request`]).
async fn equip_item(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    let slot = match net_event::parse_params(&event.params.bytes) {
        Ok(params) => params.first().and_then(net_event::Param::as_i64),
        Err(error) => {
            debug!(%error, "EquipItem parameters do not read");
            None
        }
    };
    let (Some(slot), Some(_)) = (slot, entry.class) else {
        note_event(
            entry,
            name,
            "EquipItem without a slot, or before entry; ignored",
        );
        return Ok(());
    };
    let session = player.session;
    let received = Instant::now();
    let answer = player
        .instance
        .host
        .call_world(move |store, world| {
            world.holds_block(session, slot).then(|| {
                world.choose_block(session, Some(slot));
                world.equipment(store, session, Some(slot))
            })
        })
        .await;
    let body = match answer {
        Ok(Some(Some(body))) => body,
        Ok(None) => {
            // Not before the frame of the client's tooltip is over (`EQUIP_ANSWER_DELAY`).
            tokio::time::sleep_until(received + super::EQUIP_ANSWER_DELAY).await;
            equip_request(player, entry, event, name, EquipRequest::Equip).await;
            return Ok(());
        }
        Ok(Some(None)) | Err(_) => return Ok(()),
    };
    entry.placeable = Some(slot);
    debug!(slot, "block chosen");
    conn.send_packed(&[equipment_update(player.entity.0, body)])
        .await?;
    Ok(())
}

/// An equip request of gear (`EquipItem`, `UnequipItem`, `UnequipAndRemove`, of field 4 = 66, the
/// equipment component 0x84) goes to the world host ([`host::WorldHost::equip_request`]); slots and
/// ids are never logged.
async fn equip_request(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
    request: EquipRequest,
) {
    if !entry.joined {
        trace!(event = %name, "equip request before the player entered its world; ignored");
        return;
    }
    let slot = match net_event::parse_params(&event.params.bytes) {
        Ok(params) => params.first().and_then(net_event::Param::as_i64),
        Err(error) => {
            debug!(event = %name, %error, "equip request parameters do not read");
            None
        }
    };
    let Some(slot) = slot else {
        note_event(entry, name, "equip request without a slot; ignored");
        return;
    };
    let session = player.session;
    let answer = player
        .instance
        .host
        .call_world(move |store, world| world.equip_request(store, session, slot, request))
        .await;
    match answer {
        Ok(Ok(())) => trace!(event = %name, "equip request applied"),
        Ok(Err(refusal)) => {
            refused(player, &refusal);
            debug!(event = %name, %refusal, "equip request refused; nothing changes");
            note_event(
                entry,
                name,
                "equip request the rules refuse; nothing changes",
            );
        }
        Err(_) => {}
    }
}

/// `SetClassSortOption (int)`: posted to the world host, which keeps it
/// ([`host::WorldHost::set_class_sort`]). One in another layout is noted and ignored.
fn class_sort_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!("SetClassSortOption before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(sort) = params.first().and_then(net_event::Param::as_i64) else {
        note_event(entry, name, "SetClassSortOption in another layout; ignored");
        return;
    };
    let session = player.session;
    let posted = player.instance.host.post_world(move |store, world| {
        if let Err(error) = world.set_class_sort(store, session, sort) {
            tracing::warn!(%error, "the class list's sort was not stored");
        }
    });
    if !posted {
        trace!("the world host is gone; SetClassSortOption dropped");
    }
}

/// A flag the client sets on its own entity (`SetTriggeredByIndex`, `SetFlaggedAchievement`,
/// `SetWeaponsVisible`): posted to the world host, which keeps it and tells it
/// ([`host::WorldHost::client_flag`]). One in another layout is noted and ignored.
fn flag_event(player: &Player<'_>, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    if !entry.joined {
        trace!(event = %name, "client flag before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(change) = host::FlagChange::of(&event.event_name, &params) else {
        note_event(entry, name, "a client flag in another layout; ignored");
        return;
    };
    let session = player.session;
    let posted = player.instance.host.post_world(move |store, world| {
        if let Err(error) = world.client_flag(store, session, change) {
            tracing::warn!(%error, "a client flag was not stored; it holds until the logout");
        }
    });
    if !posted {
        trace!(event = %name, "the world host is gone; the client flag dropped");
    }
}

/// `Loot (i64 cube)` or `SetMinLootAllRarity (int)` (`libretrv_world::loot`): posted to the world
/// host, which loots or keeps the rarity ([`host::WorldHost::loot`],
/// [`host::WorldHost::set_loot_all_rarity`]). One in another layout is noted and ignored.
fn loot_event(player: &Player<'_>, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    if !entry.joined {
        trace!(event = %name, "loot event before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(value) = params.first().and_then(net_event::Param::as_i64) else {
        note_event(entry, name, "loot event in another layout; ignored");
        return;
    };
    let session = player.session;
    let looting = event.event_name == net_event::LOOT;
    let posted = player.instance.host.post_world(move |store, world| {
        if looting {
            world.loot(session, value, std::time::Instant::now());
        } else if let Err(error) = world.set_loot_all_rarity(store, session, value) {
            tracing::warn!(%error, "the loot-all rarity was not stored");
        }
    });
    if !posted {
        trace!("the world host is gone; loot event dropped");
    }
}

/// A Shadow Tower station's use (`crate::tower`): the tower window's `OpenPortal (vec3i cell, int
/// floor set, int difficulty)`, or `InteractWithBlock (vec3i cell)`, a liquid source's press too
/// (`libretrv_world::flow`), goes to the world host.
fn station_event(player: &Player<'_>, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    if !entry.joined {
        trace!(event = %name, "station event before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let cell = match params.first() {
        Some(net_event::Param::Vec3(cell)) => cell.map(|at| i32::try_from(at).ok()),
        _ => [None; 3],
    };
    let int = |at: usize| params.get(at).and_then(net_event::Param::as_i64);
    let chosen = int(1).zip(int(2));
    let open = event.event_name == net_event::OPEN_PORTAL;
    let ([Some(x), Some(y), Some(z)], true) = (cell, !open || chosen.is_some()) else {
        note_event(entry, name, "station event in another layout; ignored");
        return;
    };
    let (session, cell) = (player.session, libretrv_world::BlockPos::new(x, y, z));
    let posted = player
        .instance
        .host
        .post_world(move |_, world| match chosen {
            Some((set, difficulty)) if open => world.open_station(session, cell, set, difficulty),
            _ => world.use_station(session, cell),
        });
    if !posted {
        trace!("the world host is gone; station event dropped");
    }
}

/// A chest transfer event on the player's own 0x82A ([`inventory::chest_transfer`]), the club
/// vault's donation: the world host answers it.
fn chest_transfer_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    let own = event.entity_id == player.entity.0;
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(asked) = inventory::chest_transfer(name, &params).filter(|_| own && entry.joined)
    else {
        note_event(entry, name, "chest transfer in another layout; ignored");
        return;
    };
    let session = player.session;
    let posted = (player.instance.host)
        .post_world(move |store, world| world.club_chest_transfer(store, session, asked));
    if !posted {
        trace!("the world host is gone; chest transfer dropped");
    }
}

/// An inventory request ([`inventory`]): the world host applies it, and its answer goes to the
/// player and the others; slots, counts and ids are never logged.
async fn inventory_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!(event = %name, "inventory event before the player entered its world; ignored");
        return;
    }
    let params = match net_event::parse_params(&event.params.bytes) {
        Ok(params) => params,
        Err(error) => {
            debug!(event = %name, %error, "inventory event parameters do not read");
            note_event(
                entry,
                name,
                "inventory event whose parameters do not read; ignored",
            );
            return;
        }
    };
    let request = match inventory::read(
        &event.event_name,
        event.event_constant,
        &params,
        player.entity.0,
    ) {
        Ok(inventory::Asked::Request(request)) => request,
        Ok(inventory::Asked::Nothing) => {
            trace!(event = %name, "an inventory panel shown or hidden; nothing answers it");
            return;
        }
        Ok(inventory::Asked::Chest { chest, request }) => {
            let session = player.session;
            let done = player
                .instance
                .host
                .call_world(move |store, world| {
                    world.chest_move(store, session, chest, request, std::time::Instant::now())
                })
                .await;
            match done {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    refused(player, &error);
                    debug!(event = %name, %error, "chest move refused; nothing changed");
                }
                Err(gone) => debug!(%gone, "the world host is gone"),
            }
            return;
        }
        Ok(inventory::Asked::Donate { vault, from }) => {
            let session = player.session;
            _ = (player.instance.host)
                .post_world(move |store, world| world.club_donate(store, session, vault, from));
            return;
        }
        Ok(inventory::Asked::Escrow { request }) => {
            // An offer's change empties or fills a bag slot a tooltip may show: answered
            // later, as an equip is.
            let session = player.session;
            answer_later(player, name, move |_, world| {
                world.escrow_move(session, request, std::time::Instant::now())
            })
            .await;
            return;
        }
        Ok(inventory::Asked::Expansion) => {
            note_event(
                entry,
                name,
                "bag expansion asked for; bags grow through the store's INVENTORY_EXPANSION, \
                 nothing answers it",
            );
            return;
        }
        Err(unread) => {
            debug!(event = %name, %unread, "inventory event not served");
            note_event(entry, name, "inventory event trvd does not serve; ignored");
            return;
        }
    };
    let session = player.session;
    let done = player
        .instance
        .host
        .call_world(move |_, world| {
            world.inventory_request(session, request, std::time::Instant::now())
        })
        .await;
    match done {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            refused(player, &error);
            debug!(event = %name, %error, "inventory request refused; nothing changed");
        }
        Err(gone) => debug!(%gone, "the world host is gone"),
    }
}

/// A request of the crafting window on the own crafting component: `BeginCrafting`, `Interrupt`
/// and `PurchaseFeaturedCraftable` go to the world host.
async fn crafting_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!(event = %name, "crafting event before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let (session, now) = (player.session, std::time::Instant::now());
    let world = &player.instance.host;
    let done = match event.event_name.as_str() {
        net_event::BEGIN_CRAFTING => {
            let (Some(recipe), Some(count), Some(station)) = (
                params.first().and_then(text_param),
                params.get(1).and_then(net_event::Param::as_i64),
                params.get(2).and_then(net_event::Param::as_i64),
            ) else {
                note_event(entry, name, "BeginCrafting in another layout; ignored");
                return;
            };
            world
                .call_world(move |store, world| {
                    world.begin_craft(store, session, &recipe, count, station, now)
                })
                .await
        }
        net_event::INTERRUPT => {
            // Its time is taken on the host, so that no tick has run after it.
            world
                .call_world(move |store, world| {
                    world.interrupt_craft(store, session, std::time::Instant::now())
                })
                .await
        }
        _ => {
            world
                .call_world(move |_, world| world.refuse_featured(session))
                .await
        }
    };
    if let Err(gone) = done {
        debug!(%gone, "the world host is gone");
    }
}

/// A progression window's request on the player's own 0x7E8 ([`net_event::PROGRESSION_EVENTS`]),
/// done by the world host without holding this connection (`host`'s `progression` module).
fn progression_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!(event = %name, "progression request before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let session = player.session;
    let Some((system, ask)) = net_event::progression_request(&event.event_name, &params) else {
        // Refused as any other: the window's refresh, a touch excepted (the host's rule).
        note_event(
            entry,
            name,
            "a progression request in another layout; refused",
        );
        if event.event_name != net_event::TOUCH_PROGRESSION_SYSTEM {
            _ = player.instance.host.post_world(move |_, world| {
                world.refresh_progression(session);
            });
        }
        return;
    };
    _ = player.instance.host.post_world(move |store, world| {
        world.progression(store, session, &system, &ask);
    });
}

/// An NPC store's request on the player's own 0x21C ([`net_event::MERCHANT_EVENTS`]), done by the
/// world host without holding this connection (`host`'s `merchants` module): a `Purchase` is
/// answered there, a `NotifyFinished` closes the store.
fn merchant_event(player: &Player<'_>, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    if !entry.joined {
        trace!(event = %name, "store request before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    if event.event_name == net_event::NOTIFY_FINISHED {
        _ = player.instance.host.post_world(move |_, world| {
            world.close_merchant(session);
        });
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some((catalog, offer)) = net_event::purchase_offer(&params) else {
        note_event(entry, name, "a Purchase in another layout; ignored");
        return;
    };
    _ = player.instance.host.post_world(move |store, world| {
        world.purchase(store, session, catalog, offer);
    });
}

/// A barbershop event on the player's own 0xDC ([`net_event::HEAD_EVENTS`]), done by the world
/// host in order (`host`'s `barbershop` module).
fn head_event(player: &Player<'_>, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let edit = super::host::HeadEdit::of(&event.event_name, &params);
    let (Some(edit), true) = (edit, entry.joined) else {
        note_event(
            entry,
            name,
            "a barbershop event in another layout or before the entry",
        );
        return;
    };
    let session = player.session;
    _ = (player.instance.host)
        .post_world(move |store, world| world.head_edit(store, session, edit));
}

/// The tutorial's starter class pick (`crate::world::host`'s `starter` module): posted to the
/// world in order, so that the pick's `SetClass` after it finds the class owned.
fn starter_event(player: &Player<'_>, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    if !entry.joined {
        trace!(event = %name, "starter class pick before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    let host = &player.instance.host;
    if event.event_name == net_event::SET_STARTER_CLASS_SELECTED {
        _ = host.post_world(move |store, world| world.starter_class_selected(store, session));
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(product) = net_event::objective_named(&params) else {
        note_event(
            entry,
            name,
            "an UnlockStarterClass in another layout; ignored",
        );
        return;
    };
    _ = host.post_world(move |store, world| {
        if let Err(refusal) = world.unlock_starter_class(store, session, &product) {
            world.count_refused(&refusal);
            info!(%refusal, "a starter class pick was refused");
        }
    });
}

/// A Delve Gateway's request (`UpdateDepth`, `OnReady`, `OnRush`; `world::host::delves::gateway`),
/// to the world host.
fn gateway_event(player: &Player<'_>, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    if !entry.joined {
        trace!(event = %name, "gateway request before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let asked = event.event_name.clone();
    _ = player.instance.host.post_world(move |_, world| {
        world.gateway_event(session, &asked, &params, std::time::Instant::now());
    });
}

/// An adventure request on the player's own 0x23A ([`net_event::OBJECTIVE_EVENTS`]), done by the
/// world host without holding this connection (`host`'s `adventures` module). An accept, a track,
/// a give-up and a `SetHidden` are answered there. A window's opening moves the objectives of that
/// window (`host`'s `golden_thread`).
fn objective_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!(event = %name, "adventure request before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let host = &player.instance.host;
    match event.event_name.as_str() {
        net_event::REQUEST_ADVENTURE => {
            let Some((id, giver)) = net_event::adventure_request(&params) else {
                note_event(entry, name, "a RequestAdventure in another layout; ignored");
                return;
            };
            _ = host.post_world(move |store, world| {
                world.request_adventure(store, session, &id, giver);
            });
        }
        net_event::SEND_EVENT_ACTIVE_UI => {
            let Some(window) = net_event::objective_named(&params) else {
                note_event(
                    entry,
                    name,
                    "a SendEventActiveUI in another layout; ignored",
                );
                return;
            };
            _ = host.post_world(move |_, world| world.active_ui(session, &window));
        }
        net_event::TRACK_OBJECTIVE | net_event::REMOVE_OBJECTIVE => {
            let Some(id) = net_event::objective_named(&params) else {
                note_event(
                    entry,
                    name,
                    "an objective request in another layout; ignored",
                );
                return;
            };
            let track = event.event_name == net_event::TRACK_OBJECTIVE;
            _ = host.post_world(move |store, world| {
                if track {
                    world.track_objective(store, session, &id);
                } else {
                    world.remove_objective(store, session, &id);
                }
            });
        }
        net_event::SET_HIDDEN => {
            let Some((id, hidden)) = net_event::hidden_request(&params) else {
                note_event(entry, name, "a SetHidden in another layout; ignored");
                return;
            };
            _ = host.post_world(move |store, world| {
                world.set_objective_hidden(store, session, &id, hidden);
            });
        }
        _ => note_event(entry, name, "an objective request trvd does not serve"),
    }
}

/// `InvitePlayer (string name, int)` or `JoinPlayer (string name)` on the player's own 0x2F0
/// (`crate::friends`); a refusal on the world's 0x2F0 goes out here, the rest on the AS.
async fn social_event(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    // The other player's name: never logged.
    let Some(other) = params.first().and_then(text_param) else {
        note_event(entry, name, "an invite or join without a name; ignored");
        return Ok(());
    };
    let (shared, login, entity) = (player.shared, &player.login, player.entity.0);
    let answer = if event.event_name == net_event::INVITE_PLAYER {
        crate::friends::invite(shared, login, entity, player.instance, &other).await
    } else {
        crate::friends::join(shared, login, entity, &other).await
    };
    if let crate::friends::Answer::World(messages) = answer {
        for message in &messages {
            conn.send(message).await?;
        }
    }
    Ok(())
}

/// A PvP team invite's event on the player's own 0x2F0 (`crate::pvp_teams`): the invite, its answer
/// and the join after an accept; a refusal of an invite goes on the AS.
async fn pvp_team_event(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let (shared, login, entity) = (player.shared, &player.login, player.entity.0);
    match event.event_name.as_str() {
        net_event::INVITE_PLAYER_TO_PVP_TEAM => {
            // The other player's name: never logged.
            let Some(other) = params.first().and_then(text_param) else {
                note_event(entry, name, "a PvP invite without a name; ignored");
                return Ok(());
            };
            for message in crate::pvp_teams::invite(shared, login, entity, &other).await {
                conn.send(&message).await?;
            }
        }
        net_event::RESPOND_TO_PVP_INVITE => {
            let ints: Vec<i64> = params.iter().filter_map(net_event::Param::as_i64).collect();
            match ints.as_slice() {
                &[invite, code] => crate::pvp_teams::respond(shared, login, invite, code).await,
                _ => note_event(
                    entry,
                    name,
                    "a PvP invite's answer in another layout; ignored",
                ),
            }
        }
        _ => {
            // (invite, _, _, go): the first the invite, the last a bool (`FUN_1406864a0`).
            let invite = params.first().and_then(net_event::Param::as_i64);
            let go = params.last().and_then(net_event::Param::as_i64);
            match go {
                Some(go) => {
                    crate::pvp_teams::join_response(shared, login, invite, go != 0).await;
                }
                None => note_event(entry, name, "a PvP join in another layout; ignored"),
            }
        }
    }
    Ok(())
}

/// A trade request on the player's own Escrow ([`net_event::TRADE_EVENTS`]): `AcceptOffer`, which
/// may swap the offers, is answered as [`answer_later`] answers; the others are done by the world
/// host at once, without holding this connection.
async fn trade_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    let session = player.session;
    let host = &player.instance.host;
    match event.event_name.as_str() {
        net_event::INITIATE_TRADE => {
            // (post, other); or (other), the protocol map's form, at the player's post.
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            let ids: Option<Vec<EntityId>> = (params.iter())
                .map(|param| Some(EntityId(u64::try_from(param.as_i64()?).ok()?)))
                .collect();
            let (post, other) = match ids.as_deref() {
                Some(&[post, other]) => (Some(post), other),
                Some(&[other]) => (None, other),
                _ => {
                    note_event(entry, name, "InitiateTrade in another layout; ignored");
                    return;
                }
            };
            _ = host.post_world(move |store, world| {
                world.initiate_trade(store, session, post, other, std::time::Instant::now());
            });
        }
        net_event::LOCK_INVENTORY => {
            _ = host.post_world(move |_, world| world.lock_trade(session));
        }
        net_event::CANCEL_TRADE => {
            _ = host.post_world(move |_, world| {
                world.cancel_trade(session, std::time::Instant::now());
            });
        }
        _ => {
            answer_later(player, name, move |store, world| {
                world.accept_trade(store, session, std::time::Instant::now())
            })
            .await;
        }
    }
}

/// A Marketplace request on the player's own 0x290 ([`net_event::MARKET_EVENTS`]). A listing, a
/// buy, a cancel and a claim, which empty or fill a bag slot, are answered as [`answer_later`]
/// answers. The reads and the saved filters are done by the world host at once, without holding
/// this connection. A buy's seller is told in the world it is in, if any.
async fn market_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(ask) = net_event::market_ask(&event.event_name, &params) else {
        note_event(
            entry,
            name,
            "a Marketplace request in another layout; ignored",
        );
        return;
    };
    let (session, host) = (player.session, &player.instance.host);
    let now = std::time::Instant::now;
    match ask {
        net_event::MarketAsk::AddListing(asked) => {
            answer_later(player, name, move |store, world| {
                world.add_listing(store, session, &asked, now())
            })
            .await;
        }
        net_event::MarketAsk::Purchase(asked) => {
            let sold = done_later(player, name, move |store, world| {
                world.buy_listing(store, session, &asked, now())
            });
            if let Ok(Some(Some(host::Sold { seller, id }))) = sold.await
                && let Some((_, instance)) = player.shared.worlds.of_account(seller)
            {
                _ = (instance.host).post_world(move |store, world| {
                    world.listing_sold(store, seller, &id);
                });
            }
        }
        net_event::MarketAsk::Slot {
            kind,
            request,
            slot,
        } => {
            answer_later(player, name, move |store, world| {
                world.listing_slot(store, session, (kind, request, slot), now())
            })
            .await;
        }
        net_event::MarketAsk::GetListings { request, filter } => {
            _ = host.post_world(move |store, world| {
                world.search(store, session, request, &filter, now());
            });
        }
        net_event::MarketAsk::Details {
            request,
            item,
            currency,
        } => {
            _ = host.post_world(move |store, world| {
                world.listing_details(store, session, request, (&item, &currency), now());
            });
        }
        net_event::MarketAsk::SearchFilters(filter) => {
            let field = protocol::SEARCH_FILTERS_FIELD;
            _ = host.post_world(move |_, world| world.set_market_filter(session, field, &filter));
        }
        net_event::MarketAsk::SellFilters(filter) => {
            let field = protocol::SELL_FILTERS_FIELD;
            _ = host.post_world(move |_, world| world.set_market_filter(session, field, &filter));
        }
    }
}

/// A request the world host carries out (`job`) no sooner than [`super::EQUIP_ANSWER_DELAY`] after
/// it arrived: an answer in the frame of the client's tooltip crashed the real client.
async fn answer_later<E, F>(player: &Player<'_>, name: &str, job: F) -> Option<E>
where
    E: std::fmt::Display + std::fmt::Debug + Send + 'static,
    F: FnOnce(&mut libretrv_store::Store, &mut host::WorldHost) -> Result<(), E> + Send + 'static,
{
    done_later(player, name, job).await.err()
}

/// [`answer_later`], with what the job returns when it is done: `Ok(None)` when the world host
/// is gone.
async fn done_later<T, E, F>(player: &Player<'_>, name: &str, job: F) -> Result<Option<T>, E>
where
    T: Send + 'static,
    E: std::fmt::Display + std::fmt::Debug + Send + 'static,
    F: FnOnce(&mut libretrv_store::Store, &mut host::WorldHost) -> Result<T, E> + Send + 'static,
{
    tokio::time::sleep(super::EQUIP_ANSWER_DELAY).await;
    match player.instance.host.call_world(job).await {
        Ok(Ok(done)) => Ok(Some(done)),
        Ok(Err(refusal)) => {
            refused(player, &refusal);
            debug!(%refusal, "{name} refused");
            Err(refusal)
        }
        Err(gone) => {
            debug!(%gone, "{name} not done");
            Ok(None)
        }
    }
}

/// A forge window's `UpgradeItem (slot, container, type, station, booster, arg)` on the player's
/// own 0x126, done by the world host as [`answer_later`] answers (0.103 s officially);
/// `PreviewUpgradeItem` is answered at once.
async fn forge_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!(event = %name, "forge event before the player entered its world; ignored");
        return;
    }
    let (session, store) = (player.session, &player.instance.host);
    if name == net_event::CLEAR_STORED_ITEM {
        let done = store.call_world(move |_, world| world.clear_stored_item(session));
        if let Err(gone) = done.await {
            debug!(%gone, "the world host is gone");
        }
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(request) = upgrade_item(name, &params) else {
        // A module's or a companion's upgrade at a hub station (`host::upgrades`).
        if let Some(request) = module_upgrade(name, &params) {
            let upgrade = store.call_world(move |store, world| {
                let now = std::time::Instant::now();
                host::upgrades::module_upgrade(world, store, session, &request, now)
            });
            if matches!(upgrade.await, Ok(host::geode::Route::Handled(()))) {
                return;
            }
        }
        note_event(entry, name, "a forge event in another layout; ignored");
        return;
    };
    let refusal = if name == net_event::PREVIEW_UPGRADE_ITEM {
        let preview = store.call_world(move |_, world| world.preview_upgrade(session, &request));
        match preview.await {
            Ok(Ok(())) => None,
            Ok(Err(refusal)) => {
                refused(player, &refusal);
                debug!(%refusal, "{name} refused");
                Some(refusal)
            }
            Err(gone) => {
                debug!(%gone, "a preview not done");
                None
            }
        }
    } else {
        let upgrade =
            move |_: &mut _, world: &mut host::WorldHost| world.upgrade_item(session, &request);
        answer_later(player, name, upgrade).await
    };
    if refusal == Some(libretrv_world::ForgeRefusal::Unrolled) {
        note_event(
            entry,
            name,
            "an upgrade of a piece whose stats cannot be rolled; refused",
        );
    }
}

/// A Loot Collector window's `Deconstruct (list<int> global slot, list<int> count, i64 station)` on
/// the player's own 0x214, done by the world host as [`answer_later`] answers, as a collect deletes
/// the item the tooltip may show.
async fn deconstruct_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    use net_event::Param;

    if !entry.joined || event.event_name == net_event::ON_ITEM_LOCKED {
        trace!(event = %name, "a collect before the player entered its world, or a lock; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let request = match &params[..] {
        [Param::List(slots), Param::List(counts), station] if slots.len() == counts.len() => {
            let pairs = slots.iter().zip(counts);
            let items = pairs.map(|(slot, count)| Some((slot.as_i64()?, count.as_i64()?)));
            items.collect::<Option<_>>().zip(station.as_i64())
        }
        _ => None,
    };
    let Some((items, station)) = request else {
        note_event(entry, name, "a collect in another layout; ignored");
        return;
    };
    let operation = if event.event_name == net_event::BUY_BACK {
        host::Operation::BuyBack
    } else {
        host::Operation::Collect
    };
    let request = host::Deconstruct {
        operation,
        items,
        station,
    };
    let session = player.session;
    answer_later(player, name, move |store, world| {
        world.deconstruct(store, session, &request)
    })
    .await;
}

/// The request of a forge window's `UpgradeItem` of six parameters, or of its `PreviewUpgradeItem`
/// of four, which names no station and no gem roll ([`forge_event`]).
fn upgrade_item(name: &str, params: &[net_event::Param]) -> Option<host::UpgradeItem> {
    let (none, no_roll) = (net_event::Param::Int64(0), net_event::Param::Int(-1));
    let [slot, container, upgrade, station, booster, arg] = match (name, params) {
        (net_event::UPGRADE_ITEM, [slot, container, upgrade, station, booster, arg]) => {
            [slot, container, upgrade, station, booster, arg]
        }
        (net_event::PREVIEW_UPGRADE_ITEM, [slot, container, upgrade, booster]) => {
            [slot, container, upgrade, &none, booster, &no_roll]
        }
        _ => return None,
    };
    Some(host::UpgradeItem {
        slot: slot.as_i64()?,
        container: container.as_i64()?,
        upgrade: upgrade.as_i64()?,
        station: station.as_i64()?,
        booster: text_param(booster)?,
        arg: arg.as_i64()?,
    })
}

/// The request of a station's `UpgradeItem (int slot, int container, string node, i64 station)`,
/// a module's or a companion's ([`host::upgrades`]).
fn module_upgrade(
    name: &str,
    params: &[net_event::Param],
) -> Option<host::upgrades::ModuleUpgrade> {
    let [slot, container, node, station] = params else {
        return None;
    };
    (name == net_event::UPGRADE_ITEM).then_some(())?;
    Some(host::upgrades::ModuleUpgrade {
        slot: slot.as_i64()?,
        container: container.as_i64()?,
        node: text_param(node)?,
        station: station.as_i64()?,
    })
}

/// What of `event` a geode owner may take ([`host::geode::Call`]): in a cave, an item RPC on one
/// of the cave's components; anywhere, one of the events `host::geode` routes.
fn geode_call(player: &Player<'_>, event: &wire::WorldNetEvent) -> Option<host::geode::Call> {
    let in_cave = player.instance.world.kind == libretrv_store::WorldKind::GeodeCave;
    if event.event_name == net_event::RECEIVE_ITEM_RPC_FROM_CLIENT {
        if !in_cave {
            return None;
        }
        let params = net_event::parse_params(&event.params.bytes).ok()?;
        let [item, rpc, component, _, payload, ..] = params.as_slice() else {
            return None;
        };
        let component = u32::try_from(component.as_i64()?).ok()?;
        if !host::geode::routes_rpc(component) {
            return None;
        }
        let payload = payload.as_text()?;
        let values = net_event::parse_params(payload.strip_suffix(&[0x00]).unwrap_or(payload));
        return Some(host::geode::Call {
            name: String::from_utf8_lossy(rpc.as_text()?).into_owned(),
            component: Some(component),
            item: Some(item.as_i64()?),
            params: values.ok()?,
            in_cave,
        });
    }
    if !host::geode::routes_event(&event.event_name) {
        return None;
    }
    if foreign_reset(event, player.entity) {
        return None;
    }
    Some(host::geode::Call {
        name: event.event_name.clone(),
        component: event.event_constant,
        item: None,
        params: net_event::parse_params(&event.params.bytes).ok()?,
        in_cave,
    })
}

/// Whether `event` is a `ResetUpgradeSlot` naming another entity than `own`, which a client sends
/// while it sees that player's upgrade slot set: never answered, the
/// own slot's alone being cleared (`host::upgrades`).
pub(super) fn foreign_reset(event: &wire::WorldNetEvent, own: EntityId) -> bool {
    event.event_name == net_event::RESET_UPGRADE_SLOT && event.entity_id != own.0
}

/// `call` to its geode owner, on the world host: whether one served it.
async fn geode_event(player: &Player<'_>, call: host::geode::Call) -> bool {
    let session = player.session;
    let routed = (player.instance.host)
        .call_world(move |store, world| world.geode_call(store, session, &call));
    matches!(routed.await, Ok(host::geode::Route::Handled(())))
}

/// A cornerstone slot event ([`net_event::slot_event`]), carried out by the world host.
async fn cornerstone_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!(event = %name, "cornerstone event before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(slot_event) = net_event::slot_event(&event.event_name, &params) else {
        note_event(entry, name, "cornerstone event in another layout; ignored");
        return;
    };
    let session = player.session;
    let done = player
        .instance
        .host
        .call_world(move |store, world| {
            world.slot_event(store, session, slot_event, std::time::Instant::now());
        })
        .await;
    if let Err(gone) = done {
        debug!(%gone, "the world host is gone");
    }
}

/// What a `Consume` uses up ([`net_event::CONSUME`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Consumed {
    /// A recipe item, an unlocker or a stash, on its collectable component.
    Collectable(i64),
    /// A dragon soul, on its dragon soul component.
    Soul(i64),
    /// A Chaos Coin, on its own component.
    ChaosCoin(i64),
}

/// The item a `Consume` names. Of the bare event on the collectable component, the entity that
/// sends it, the item (`FUN_140249cd0`). Of the RPC in `ReceiveItemRPCFromClient`'s wrapping
/// on the collectable or the dragon soul component, its item (seen for the dragon souls).
fn consumed_item(event: &wire::WorldNetEvent) -> Option<Consumed> {
    let collectable = net_event::COLLECTABLE_COMPONENT_ID;
    match event.event_name.as_str() {
        net_event::CONSUME if event.event_constant == Some(collectable) => {
            i64::try_from(event.entity_id)
                .ok()
                .map(Consumed::Collectable)
        }
        net_event::CONSUME if event.event_constant == Some(net_event::CHAOS_COIN_COMPONENT_ID) => {
            i64::try_from(event.entity_id).ok().map(Consumed::ChaosCoin)
        }
        net_event::RECEIVE_ITEM_RPC_FROM_CLIENT => {
            let params = net_event::parse_params(&event.params.bytes).ok()?;
            let [item, rpc, component, ..] = params.as_slice() else {
                return None;
            };
            if rpc.as_text()?[..] != *net_event::CONSUME.as_bytes() {
                return None;
            }
            let item = item.as_i64()?;
            match u32::try_from(component.as_i64()?).ok()? {
                net_event::COLLECTABLE_COMPONENT_ID => Some(Consumed::Collectable(item)),
                net_event::DRAGON_SOUL_COMPONENT_ID => Some(Consumed::Soul(item)),
                net_event::CHAOS_COIN_COMPONENT_ID => Some(Consumed::ChaosCoin(item)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The card and the name typed of a Club Card's `Consume (string name, i64, i64)` on its 0x19E
/// ([`net_event::CLUB_CARD_COMPONENT_ID`]). In `ReceiveItemRPCFromClient`'s wrapping, its item.
/// As a bare event with that field 4, the entity that sends it (the send, `FUN_1402308f0`).
/// Unknown which of the two arrives.
fn club_card_name(event: &wire::WorldNetEvent) -> Option<(i64, String)> {
    let card = net_event::CLUB_CARD_COMPONENT_ID;
    let (item, values) =
        if event.event_name == net_event::CONSUME && event.event_constant == Some(card) {
            let params = net_event::parse_params(&event.params.bytes).ok()?;
            (i64::try_from(event.entity_id).ok()?, params)
        } else {
            item_rpc(event, net_event::CONSUME, card)?
        };
    let name = std::str::from_utf8(values.first()?.as_text()?).ok()?;
    Some((item, name.trim_end_matches('\0').to_owned()))
}

/// `BanishNpc` on the player's own 0x346: its club's hero banished from the point it names, by the
/// world host (`club_heroes`).
fn banish_event(player: &Player<'_>, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    if !entry.joined {
        trace!(event = %name, "a banish before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(point) = net_event::banished_point(&params) else {
        return note_event(entry, name, "a BanishNpc in another layout; ignored");
    };
    let session = player.session;
    _ = (player.instance.host)
        .post_world(move |store, world| world.banish_hero(store, session, point));
}

/// A club window event on the player's own 0x188 ([`net_event::club_event`]), done by the club
/// service (`crate::clubs::window_event`); one trvd does not serve is noted.
async fn club_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!(event = %name, "a club event before the player entered its world; ignored");
        return;
    }
    if net_event::CLUB_EVENTS_UNSERVED.contains(&event.event_name.as_str()) {
        return note_event(
            entry,
            name,
            "a club event trvd does not serve (clubs); ignored",
        );
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    match net_event::club_event(&event.event_name, &params) {
        Some(asked) => crate::clubs::window_event(player.shared, &player.login, asked).await,
        None => note_event(entry, name, "a club event in another layout; ignored"),
    }
}

/// A club fixture event on the fixture service ([`net_event::FIXTURE_EVENTS`]): the blueprints it
/// may stamp read off the async runtime (`crate::clubs::fixture_blueprints`), then done and
/// answered by the world host (`host`'s `club_fixtures` module).
async fn fixture_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        trace!(event = %name, "a fixture event before the player entered its world; ignored");
        return;
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(asked) = net_event::fixture_event(&event.event_name, &params) else {
        return note_event(entry, name, "a fixture event in another layout; ignored");
    };
    let blueprints = crate::clubs::fixture_blueprints(player.shared, player.instance.club, &asked);
    let blueprints = blueprints.await;
    let (session, actor) = (player.session, event.entity_id);
    _ = player.instance.host.post_world(move |store, world| {
        world.club_fixture_event(store, session, actor, asked, &blueprints);
    });
}

/// The item and the lock of a Loot Collector row's `SetDeconstructLocked (bool)` in
/// `ReceiveItemRPCFromClient`'s wrapping on the identity component: locked for any value but 0.
fn deconstruct_lock(event: &wire::WorldNetEvent) -> Option<(i64, bool)> {
    let lock = net_event::SET_DECONSTRUCT_LOCKED;
    let (item, values) = item_rpc(event, lock, net_event::IDENTITY_COMPONENT_ID)?;
    let [value] = values.as_slice() else {
        return None;
    };
    Some((item, value.as_i64()? != 0))
}

/// The box, its container (field 4) and the rule kind of a LOOT BOX window's `Upgrade (int kind)`
/// ([`net_event::UPGRADE`]).
fn lockbox_open(event: &wire::WorldNetEvent) -> Option<(i64, u32, i64)> {
    let (item, values) = item_rpc(event, net_event::UPGRADE, net_event::LOCKBOX_COMPONENT_ID)?;
    let [kind] = values.as_slice() else {
        return None;
    };
    Some((item, event.event_constant?, kind.as_i64()?))
}

/// The item, its component and a coin's pick of a coin's `Grant (string product)` or an unlocker's
/// `Grant ()` ([`net_event::GRANT`]).
fn item_grant(event: &wire::WorldNetEvent) -> Option<(i64, u32, Option<String>)> {
    let grant = |component| item_rpc(event, net_event::GRANT, component);
    if let Some((item, values)) = grant(net_event::COIN_COMPONENT_ID) {
        let [pick] = values.as_slice() else {
            return None;
        };
        return Some((item, net_event::COIN_COMPONENT_ID, Some(text_param(pick)?)));
    }
    let (item, values) = grant(net_event::UNLOCKER_COMPONENT_ID)?;
    values
        .is_empty()
        .then_some((item, net_event::UNLOCKER_COMPONENT_ID, None))
}

/// A terraformer's item RPC on its 0x152 ([`net_event::TERRAFORMER_COMPONENT_ID`]): its item, its
/// container (field 4) and, for `SetZoneId (uint key)`, the zone's key; none for
/// `StartZoneChange ()` (2).
fn terraformer_rpc(event: &wire::WorldNetEvent) -> Option<(i64, u32, Option<u32>)> {
    let component = net_event::TERRAFORMER_COMPONENT_ID;
    if let Some((item, values)) = item_rpc(event, net_event::SET_ZONE_ID, component) {
        let [key] = values.as_slice() else {
            return None;
        };
        let key = u32::try_from(key.as_i64()?).ok()?;
        return Some((item, event.event_constant?, Some(key)));
    }
    let (item, values) = item_rpc(event, net_event::START_ZONE_CHANGE, component)?;
    values
        .is_empty()
        .then_some((item, event.event_constant?, None))
}

/// A consumable's answer on its 0x31C ([`net_event::CONSUMABLE_COMPONENT_ID`]): its item and
/// whether it is `SpawnEffects ()`, the Yes, rather than `Cancel ()`, the No (103-475
/// `0x140142e40`).
fn use_answer(event: &wire::WorldNetEvent) -> Option<(i64, bool)> {
    let component = net_event::CONSUMABLE_COMPONENT_ID;
    let (yes, (item, values)) = item_rpc(event, net_event::SPAWN_EFFECTS, component)
        .map(|rpc| (true, rpc))
        .or_else(|| Some((false, item_rpc(event, net_event::CANCEL, component)?)))?;
    values.is_empty().then_some((item, yes))
}

/// A consumable's answer ([`use_answer`]), done by the world host
/// ([`host::WorldHost::answer_use`]); a Yes after [`super::EQUIP_ANSWER_DELAY`], as its use takes
/// the item the client's tooltip shows (as the use itself waits).
async fn use_answer_event(player: &Player<'_>, entry: &Entry, (item, yes): (i64, bool)) {
    if !entry.joined {
        trace!("a consumable's answer before the player entered its world; ignored");
        return;
    }
    if yes {
        tokio::time::sleep(super::EQUIP_ANSWER_DELAY).await;
    }
    let session = player.session;
    let host = &player.instance.host;
    let answered = host.call_world(move |store, world| world.answer_use(store, session, item, yes));
    if let Err(gone) = answered.await {
        debug!(%gone, "the world host is gone; a consumable's answer dropped");
    }
}

/// A terraformer's pick or its countdown's end ([`terraformer_rpc`]), done by the world host
/// ([`host::WorldHost::set_zone_id`], [`host::WorldHost::start_zone_change`]) at once, as the
/// official tick came 0.17 to 0.18 s after (2). A terraform shows in the world's entry from
/// then on and goes in its club's log.
async fn terraform_event(
    player: &Player<'_>,
    entry: &Entry,
    (item, container, key): (i64, u32, Option<u32>),
) {
    if !entry.joined {
        trace!("a terraformer's event before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    let made = player
        .instance
        .host
        .call_world(move |store, world| match key {
            Some(key) => world
                .set_zone_id(session, item, container, key)
                .map(|()| None),
            None => world.start_zone_change(store, session, item, container),
        });
    match made.await {
        Ok(Ok(Some(made))) => {
            player.instance.terraformed(player.shared, made.zones);
        }
        Ok(Ok(None)) => {}
        Ok(Err(refusal)) => {
            refused(player, &refusal);
            debug!(%refusal, "a terraform refused");
        }
        Err(gone) => debug!(%gone, "a terraform not done"),
    }
}

/// The phone and its use of a phone's event on its 0x1F0 ([`host::PhoneUse`]). In
/// `ReceiveItemRPCFromClient`'s wrapping, its item. As a bare event with that field 4, the entity
/// that sends it (the senders `FUN_140632260` and `FUN_1406321b0`, through the component).
/// Unknown which of the two arrives, as for the Club Card's.
fn phone_use(event: &wire::WorldNetEvent) -> Option<(i64, host::PhoneUse)> {
    let on = net_event::BROADCAST_COMPONENT_ID;
    let names = [
        net_event::BROADCAST_MESSAGE,
        net_event::BROADCAST_FOR_FRIEND,
        net_event::BROADCAST_FOR_CLUB,
        net_event::BROADCAST_PVP_PORTAL,
    ];
    let (item, name, values) = if event.event_constant == Some(on) {
        let name = names.into_iter().find(|name| event.event_name == *name)?;
        let params = net_event::parse_params(&event.params.bytes).ok()?;
        (i64::try_from(event.entity_id).ok()?, name, params)
    } else {
        names
            .into_iter()
            .find_map(|name| item_rpc(event, name, on).map(|(item, values)| (item, name, values)))?
    };
    let phone = match name {
        net_event::BROADCAST_MESSAGE => {
            let text = String::from_utf8_lossy(values.first()?.as_text()?);
            host::PhoneUse::Message(text.into_owned())
        }
        net_event::BROADCAST_FOR_FRIEND => host::PhoneUse::Friend(values.first()?.as_i64()?),
        net_event::BROADCAST_FOR_CLUB => host::PhoneUse::Club,
        _ => host::PhoneUse::PvpPortal,
    };
    Some((item, phone))
}

/// The item and the rename of a `ResetName` on a Name Change Card's 0xFA or a Club Rename Tag's
/// 0x2EC ([`net_event::RESET_NAME`]). In `ReceiveItemRPCFromClient`'s wrapping, its item. As a bare
/// event with that field 4, the entity that sends it (the senders, through the component). Unknown
/// which of the two arrives, as for the Club Card's.
fn rename_use(event: &wire::WorldNetEvent) -> Option<(i64, crate::renames::RenameUse)> {
    let rename = net_event::RESET_NAME;
    let components = [
        net_event::NAME_CHANGER_COMPONENT_ID,
        net_event::CLUB_RENAMER_COMPONENT_ID,
    ];
    let (item, component, values) = match event.event_constant {
        Some(on) if event.event_name == rename && components.contains(&on) => {
            let params = net_event::parse_params(&event.params.bytes).ok()?;
            (i64::try_from(event.entity_id).ok()?, on, params)
        }
        _ => components
            .into_iter()
            .find_map(|on| item_rpc(event, rename, on).map(|(item, values)| (item, on, values)))?,
    };
    let text = |param: &net_event::Param| {
        let text = String::from_utf8_lossy(param.as_text()?);
        Some(text.trim_end_matches('\0').to_owned())
    };
    let rename = match (component, values.as_slice()) {
        (net_event::NAME_CHANGER_COMPONENT_ID, [name, ..]) => {
            crate::renames::RenameUse::Player(text(name)?)
        }
        (net_event::CLUB_RENAMER_COMPONENT_ID, [club, name, ..]) => {
            crate::renames::RenameUse::Club(club.as_i64()?, text(name)?)
        }
        _ => return None,
    };
    Some((item, rename))
}

/// A phone's use ([`phone_use`]), done by the world host ([`host::WorldHost::use_phone`]) as
/// [`answer_later`] answers; a use within the cooldown is answered `$Broadcast_TooSpammy`, a muted
/// player's `$ChatError_Muted`, on the AS.
async fn phone_event(player: &Player<'_>, entry: &Entry, (item, phone): (i64, host::PhoneUse)) {
    let name = "a phone's use";
    if !entry.joined {
        trace!("a phone's use before the player entered its world; ignored");
        return;
    }
    let (session, login) = (player.session, &player.login);
    let muted = login.muted(libretrv_store::MuteChannel::Global).is_some();
    let refusal = answer_later(player, name, move |store, world| {
        world.use_phone(store, session, (item, phone), muted)
    })
    .await;
    let line = match refusal {
        Some(host::PhoneRefusal::TooSoon) => {
            protocol::keyed_system_line(login.id, host::TOO_SPAMMY_KEY, &[])
        }
        Some(host::PhoneRefusal::Muted) => protocol::chat_error(login.id, protocol::CHAT_MUTED),
        _ => return,
    };
    login.post_line(line);
}

/// The item and the payload's values of the item RPC `rpc` on the component of index `component`,
/// `ReceiveItemRPCFromClient (item, rpc, component, i64, payload * 00)`.
fn item_rpc(
    event: &wire::WorldNetEvent,
    rpc: &str,
    component: u32,
) -> Option<(i64, Vec<net_event::Param>)> {
    if event.event_name != net_event::RECEIVE_ITEM_RPC_FROM_CLIENT {
        return None;
    }
    let params = net_event::parse_params(&event.params.bytes).ok()?;
    let [item, named, on, _, payload, ..] = params.as_slice() else {
        return None;
    };
    let asked = named.as_text()? == rpc.as_bytes() && on.as_i64() == Some(component.into());
    let payload = payload.as_text().filter(|_| asked)?;
    let values = net_event::parse_params(payload.strip_suffix(&[0x00]).unwrap_or(payload)).ok()?;
    Some((item.as_i64()?, values))
}

/// A Loot Collector row's lock ([`deconstruct_lock`]), kept by the world host and the item patched
/// in place ([`host::WorldHost::set_lock`]) as [`answer_later`] answers (0.155 s).
async fn lock_event(player: &Player<'_>, entry: &Entry, item: i64, locked: bool) {
    let name = net_event::SET_DECONSTRUCT_LOCKED;
    if !entry.joined {
        trace!(event = %name, "a lock before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    answer_later(player, name, move |_, world| {
        world.set_lock(session, item, locked)
    })
    .await;
}

/// A LOOT BOX window's open ([`lockbox_open`]), done by the world host
/// ([`host::WorldHost::open_box`]) as [`answer_later`] answers, as an open takes the box the
/// tooltip may show (0.074 to 0.193 s officially).
async fn open_event(player: &Player<'_>, entry: &Entry, (item, container, kind): (i64, u32, i64)) {
    let name = net_event::UPGRADE;
    if !entry.joined {
        trace!(event = %name, "a lockbox open before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    answer_later(player, name, move |store, world| {
        world.open_box(store, session, item, container, kind)
    })
    .await;
}

/// A `Consume` ([`consumed_item`]): the world host teaches the player what a recipe item teaches
/// or an unlocker unlocks ([`host::WorldHost::consume_item`]), counts a dragon soul's souls
/// ([`host::WorldHost::consume_soul_item`]) or a Chaos Coin's point
/// ([`host::WorldHost::use_chaos_coin`]).
async fn consume_event(player: &Player<'_>, entry: &Entry, consumed: Consumed, name: &str) {
    if !entry.joined {
        trace!(event = %name, "a consume before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    let done = player
        .instance
        .host
        .call_world(move |store, world| match consumed {
            Consumed::Collectable(item) => world.consume_item(store, session, item),
            Consumed::Soul(item) => world.consume_soul_item(store, session, item),
            Consumed::ChaosCoin(item) => world.use_chaos_coin(store, session, item),
        })
        .await;
    if let Err(gone) = done {
        debug!(%gone, "the world host is gone");
    }
}

/// A coin's or an unlocker's `Grant` ([`item_grant`]), given by the world host
/// ([`host::WorldHost::grant_from_item`]) after [`super::EQUIP_ANSWER_DELAY`].
async fn grant_event(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    (item, component, pick): (i64, u32, Option<String>),
) -> Result<(), ConnError> {
    if !entry.joined {
        trace!("a grant before the player entered its world; ignored");
        return Ok(());
    }
    tokio::time::sleep(super::EQUIP_ANSWER_DELAY).await;
    let session = player.session;
    let given = player.instance.host.call_world(move |store, world| {
        world.grant_from_item(store, session, item, pick.as_deref())
    });
    let given = match given.await {
        Ok(given) => given,
        Err(gone) => {
            debug!(%gone, "a grant not done");
            return Ok(());
        }
    };
    let own = player.entity.0;
    let mut frame = Vec::new();
    let switch = given.as_ref().and_then(|given| given.switch.as_ref());
    let switched = switch.is_some();
    if let Some(switch) = switch {
        entry.class = Some(switch.wire);
        frame.extend(protocol::class_grant_reply(
            own,
            switch.wire,
            switch.subclass,
        ));
    }
    let done = protocol::grant_complete(own, item, component.into(), given.is_some());
    frame.push(done);
    match given {
        Some(given) => {
            info!(account = %player.account, "an item's grant given");
            frame.extend(given.update);
            frame.extend(given.switch.as_ref().and_then(own_class_update));
        }
        None => {
            // The host counted the refusal's type; this closes the request as refused.
            player.refusals.fetch_add(1, Ordering::Relaxed);
            note_event(entry, net_event::GRANT, "an item's grant refused");
        }
    }
    if switched {
        send_after_switch(player, vec![frame]).await;
        return Ok(());
    }
    conn.send_frame(&frame).await
}

/// Sends `frames`, the answer to an event whose class switch queued frames of its own (a
/// conveyance form's end, the fuel resets), behind them in the player's world outbox, as a
/// `SetClass`'s goes ([`host::WorldHost::set_class`]).
async fn send_after_switch(player: &Player<'_>, frames: Vec<Vec<RawMessage>>) {
    let session = player.session;
    let sent = player
        .instance
        .host
        .call_world(move |_, world| world.send_own(session, frames));
    if let Err(gone) = sent.await {
        debug!(%gone, "a class switch's answer not sent");
    }
}

/// An `Equip (int kind, string key)` from the collections window: the world host keeps the choice
/// and rebuilds the player ([`host::WorldHost::equip`]).
async fn equip(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    if !entry.joined {
        debug!("Equip before the player entered its world; ignored");
        return Ok(());
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    if event.event_constant == Some(GEMS_COMPONENT) {
        let int = |n: usize| params.get(n).and_then(net_event::Param::as_i64);
        let (Some(index), Some(slot), Some(container)) = (int(0), int(1), int(2)) else {
            note_event(entry, name, "gem Equip in another layout; ignored");
            return Ok(());
        };
        gem_request(
            player,
            host::GemRequest::Socket {
                index,
                slot,
                container,
            },
        )
        .await;
        return Ok(());
    }
    if event.event_constant == Some(FLASK_USER_COMPONENT) {
        let (Some(key), Some(index)) = (
            params.first().and_then(text_param),
            params.get(1).and_then(net_event::Param::as_i64),
        ) else {
            note_event(entry, name, "flask Equip in another layout; ignored");
            return Ok(());
        };
        place_emblem(player, index, Some(key)).await;
        return Ok(());
    }
    let (Some(kind), Some(net_event::Param::Text(key))) = (
        params.first().and_then(net_event::Param::as_i64),
        params.get(1),
    ) else {
        note_event(entry, name, "Equip without a kind and a key; ignored");
        return Ok(());
    };
    let Ok(key) = std::str::from_utf8(key.expose()).map(str::to_owned) else {
        note_event(entry, name, "Equip with a key that is no text; ignored");
        return Ok(());
    };
    if kind == STYLE_KIND {
        put_style(player, entry, key, true).await;
        return Ok(());
    }
    if COSTUME_KINDS.contains(&kind) {
        put_costume(player, entry, key, true).await;
        return Ok(());
    }
    let session = player.session;
    match player
        .instance
        .host
        .call_world(move |store, world| world.equip(store, session, kind, &key))
        .await
    {
        Ok(Ok(())) => {}
        Ok(Err(refusal)) => {
            refused(player, &refusal);
            debug!(%refusal, kind, "Equip refused");
        }
        Err(gone) => debug!(%gone, "Equip not done"),
    }
    Ok(())
}

/// The handling component of the gem window's `Equip` and `Unequip`: 0x2D6's index, 363
/// (net-event field 4).
const GEMS_COMPONENT: u32 = 363;

/// A gem socketed or removed through the world host ([`super::host::WorldHost::gem_request`]),
/// which answers the player and the others as [`answer_later`] answers, as its bar and bindings
/// may change; a refusal changes nothing.
async fn gem_request(player: &Player<'_>, request: host::GemRequest) {
    let session = player.session;
    answer_later(player, "a gem request", move |store, world| {
        world.gem_request(store, session, request)
    })
    .await;
}

/// The handling component of the collections window's emblem `Equip` and `Unequip`: 0x22E's
/// index, 279 (`FUN_1406da3b0`), net-event field 4 of the official `Equip`s.
const FLASK_USER_COMPONENT: u32 = 279;

/// An emblem put into the flask's slot `index`, or taken out of it with no `key`, through the
/// world host ([`host::WorldHost::place_emblem`]). It answers the player and the others as
/// [`answer_later`] answers, as its bar and bindings change. The official reply came 100 to
/// 200 ms after the `Equip`. A refusal changes nothing.
async fn place_emblem(player: &Player<'_>, index: i64, key: Option<String>) {
    let session = player.session;
    answer_later(player, "an emblem", move |store, world| {
        world.place_emblem(store, session, index, key.as_deref())
    })
    .await;
}

/// The collection kind of the styles (`KCollectionType` 0, `EquipmentAppearance`).
const STYLE_KIND: i64 = 0;

/// The collection kinds of the costumes and the secondary skins (`KCollectionType` 4, `Skin`, and
/// 17, `SecondarySkin`).
const COSTUME_KINDS: [i64; 2] = [4, 17];

/// A text parameter, as UTF-8.
fn text_param(param: &net_event::Param) -> Option<String> {
    match param {
        net_event::Param::Text(text) => std::str::from_utf8(text.expose()).ok().map(str::to_owned),
        _ => None,
    }
}

/// A Titles window request (`super::host::titles`): `EquipTitle`, `UnequipTitle`, the titles'
/// `SetFavorite`, `SetSeen` and `SetPreferredNameColorType`, through the world host, which
/// answers the player and the others; a refusal changes nothing and is logged.
async fn title_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    enum Ask {
        Equip(i64),
        Unequip(i64),
        Favorite(bool),
        Seen,
        Colour(i64),
    }
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let int = |at: usize| params.get(at).and_then(net_event::Param::as_i64);
    let title = params.first().and_then(text_param);
    let ask = match name {
        net_event::EQUIP_TITLE => int(1).map(Ask::Equip),
        net_event::UNEQUIP_TITLE => int(1).map(Ask::Unequip),
        net_event::SET_FAVORITE => int(1).map(|on| Ask::Favorite(on != 0)),
        net_event::SET_SEEN => Some(Ask::Seen),
        _ => int(0).map(Ask::Colour),
    };
    let title = title.unwrap_or_default();
    let (Some(ask), true) = (ask, entry.joined) else {
        note_event(
            entry,
            name,
            "a title request in another layout or early; ignored",
        );
        return;
    };
    let session = player.session;
    let asked = move |store: &mut _, world: &mut super::host::WorldHost| match ask {
        Ask::Equip(location) => world.equip_title(store, session, &title, location),
        Ask::Unequip(location) => world.unequip_title(store, session, &title, location),
        Ask::Favorite(on) => world.favorite_title(store, session, &title, on),
        Ask::Seen => world.see_title(store, session, &title),
        Ask::Colour(colour) => world.prefer_name_colour(store, session, colour),
    };
    match player.instance.host.call_world(asked).await {
        Ok(Ok(())) => {}
        Ok(Err(refusal)) => {
            refused(player, &refusal);
            debug!(%refusal, event = %name, "a title request refused");
        }
        Err(gone) => debug!(%gone, "a title request not taken"),
    }
}

/// `SetFavorite (int kind, string key, bool)` and `SwapFavoritePositions (int kind, string a,
/// string b)` on the collections 0x1BC, through the world host
/// ([`super::host::WorldHost::set_favorite`], [`super::host::WorldHost::swap_favorites`]); a
/// refusal changes nothing and is logged.
async fn favorite_event(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let kind = params.first().and_then(net_event::Param::as_i64);
    let (key, last) = (params.get(1).and_then(text_param), params.get(2));
    let (Some(kind), Some(key), Some(last), true) = (kind, key, last, entry.joined) else {
        note_event(
            entry,
            name,
            "a favourite in another layout or early; ignored",
        );
        return;
    };
    let session = player.session;
    let done = if name == net_event::SET_FAVORITE {
        let Some(on) = last.as_i64() else {
            note_event(entry, name, "SetFavorite without its bool; ignored");
            return;
        };
        let favorite = move |store: &mut _, world: &mut super::host::WorldHost| {
            world.set_favorite(store, session, (kind, &key), on != 0)
        };
        player.instance.host.call_world(favorite).await
    } else {
        let Some(other) = text_param(last) else {
            note_event(
                entry,
                name,
                "SwapFavoritePositions without its second key; ignored",
            );
            return;
        };
        let swap = move |store: &mut _, world: &mut super::host::WorldHost| {
            world.swap_favorites(store, session, kind, (&key, &other))
        };
        player.instance.host.call_world(swap).await
    };
    if let Ok(Err(refusal)) = done {
        refused(player, &refusal);
        debug!(%refusal, event = %name, "a favourite refused; nothing changed");
    }
}

/// `Unequip (int kind, string key)` on the collections: a style taken off for kind 0, a costume
/// or a secondary skin for kinds 4 and 17, a chosen collectable otherwise
/// ([`host::WorldHost::unequip_collectable`]).
async fn unequip(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    if event.event_constant == Some(GEMS_COMPONENT) {
        if !entry.joined {
            debug!("gem Unequip before the player entered its world; ignored");
            return Ok(());
        }
        let int = |n: usize| params.get(n).and_then(net_event::Param::as_i64);
        let (Some(index), Some(gem), Some(keep), Some(target)) = (int(0), int(1), int(2), int(3))
        else {
            note_event(entry, name, "gem Unequip in another layout; ignored");
            return Ok(());
        };
        gem_request(
            player,
            host::GemRequest::Remove {
                index,
                gem,
                keep: keep != 0,
                target,
            },
        )
        .await;
        return Ok(());
    }
    if event.event_constant == Some(FLASK_USER_COMPONENT) {
        let index = params.first().and_then(net_event::Param::as_i64);
        match index.filter(|_| entry.joined) {
            Some(index) => place_emblem(player, index, None).await,
            None => note_event(
                entry,
                name,
                "flask Unequip in another layout or early; ignored",
            ),
        }
        return Ok(());
    }
    match (
        params.first().and_then(net_event::Param::as_i64),
        params.get(1).and_then(text_param),
    ) {
        (Some(STYLE_KIND), Some(style)) => put_style(player, entry, style, false).await,
        (Some(kind), Some(skin)) if COSTUME_KINDS.contains(&kind) => {
            put_costume(player, entry, skin, false).await;
        }
        (Some(kind), Some(key)) if entry.joined => {
            let session = player.session;
            let done = player
                .instance
                .host
                .call_world(move |store, world| {
                    world.unequip_collectable(store, session, kind, &key)
                })
                .await;
            if let Ok(Err(refusal)) = done {
                refused(player, &refusal);
                debug!(%refusal, "Unequip of a collectable refused; nothing changed");
            }
        }
        _ => note_event(entry, name, "Unequip of a kind trvd keeps; ignored"),
    }
    Ok(())
}

/// A style put on (`on`) or taken off through the world host ([`super::host::WorldHost::style`]),
/// which answers the player and the others; a refusal changes nothing and is logged.
async fn put_style(player: &Player<'_>, entry: &Entry, style: String, on: bool) {
    if !entry.joined {
        debug!("a style before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    match player
        .instance
        .host
        .call_world(move |store, world| world.style(store, session, &style, on))
        .await
    {
        Ok(Ok(())) => {}
        Ok(Err(refusal)) => {
            refused(player, &refusal);
            debug!(%refusal, on, "a style refused");
        }
        Err(gone) => debug!(%gone, "a style not put on"),
    }
}

/// An ally look put on (`key`) or taken off through the world host
/// ([`super::host::WorldHost::ally_look`]), which answers the player and the others; a refusal
/// changes nothing and is logged.
async fn put_ally_look(
    player: &Player<'_>,
    entry: &Entry,
    which: AllyLookKind,
    key: Option<String>,
) {
    if !entry.joined {
        debug!("an ally look before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    let on = key.is_some();
    match player
        .instance
        .host
        .call_world(move |store, world| world.ally_look(store, session, which, key.as_deref()))
        .await
    {
        Ok(Ok(())) => {}
        Ok(Err(refusal)) => {
            refused(player, &refusal);
            debug!(%refusal, on, ?which, "an ally look refused");
        }
        Err(gone) => debug!(%gone, "an ally look not put on"),
    }
}

/// A costume or a secondary skin put on (`on`) or taken off through the world host
/// ([`super::host::WorldHost::costume`]), which answers the player and the others; a refusal
/// changes nothing and is logged.
async fn put_costume(player: &Player<'_>, entry: &Entry, skin: String, on: bool) {
    if !entry.joined {
        debug!("a costume before the player entered its world; ignored");
        return;
    }
    let session = player.session;
    match player
        .instance
        .host
        .call_world(move |store, world| world.costume(store, session, &skin, on))
        .await
    {
        Ok(Ok(())) => {}
        Ok(Err(refusal)) => {
            refused(player, &refusal);
            debug!(%refusal, on, "a costume refused");
        }
        Err(gone) => debug!(%gone, "a costume not put on"),
    }
}

/// A `SetClass`: the class is switched through the world host, and the switcher gets the
/// class-switch reply ([`protocol::class_switch_reply`]) with the update of its own entity the
/// switch makes, its class rebuilt ([`built_class_update`]), in its world outbox
/// ([`host::WorldHost::set_class`]).
async fn set_class(
    player: &Player<'_>,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) {
    if !entry.joined {
        debug!("SetClass before the player entered its world; ignored");
        return;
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
        note_event(entry, name, "SetClass without an integer class; ignored");
        return;
    };
    let session = player.session;
    // The reply goes in the world outbox, behind the switch's own frames (`WorldHost::set_class`).
    let switched = player
        .instance
        .host
        .call_world(move |store, world| world.set_class(store, session, number))
        .await;
    match switched {
        Ok(Ok(switch)) => {
            info!(
                account = %player.account,
                class = number,
                key = %switch.key,
                changed = switch.changed,
                abilities = own_class_update(&switch).is_some(),
                "class switched"
            );
            entry.class = Some(number);
        }
        Ok(Err(refusal @ ClassRefusal::UnknownNumber(number))) => {
            refused(player, &refusal);
            info!(
                class = number,
                "SetClass names a class number trvd has no class for; ignored (the number \
                 belongs in crate::world::classes::CLASS_NUMBERS once its class is known)"
            );
        }
        Ok(Err(error)) => {
            refused(player, &error);
            info!(%error, "class switch refused");
        }
        Err(gone) => debug!(%gone, "class switch not done"),
    }
}

/// A `SetSubclass` (`crate::world::host`'s `subclass` module), checked by the world host when it
/// arrives. A refusal is answered at once with `OnSubclassChangeComplete (-1)`. An accepted one is
/// answered [`super::EQUIP_ANSWER_DELAY`] later ([`answer_subclass`]), so that no new binding meets
/// a tooltip of the client's frame.
async fn set_subclass(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    if !entry.joined {
        debug!("SetSubclass before the player entered its world; ignored");
        return Ok(());
    }
    let refuse = protocol::subclass_reply(player.entity.0, -1);
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let Some(asked) = net_event::set_subclass_classes(&params) else {
        note_event(entry, name, "SetSubclass in another layout; refused");
        return conn.send(&refuse).await;
    };
    if entry.subclass_due.is_some() {
        debug!("a SetSubclass while one waits; refused");
        return conn.send(&refuse).await;
    }
    let (session, received) = (player.session, Instant::now());
    let checked = player.instance.host.call_world(move |store, world| {
        world.check_subclass(store, session, asked, received.into_std())
    });
    match checked.await {
        Ok(Ok(())) => {
            entry.subclass_due = Some((received + super::EQUIP_ANSWER_DELAY, asked));
            Ok(())
        }
        Ok(Err(refusal)) => {
            // libretrv-world's rule by its own variant; trvd's own (a class it cannot name, a
            // store failure) by the wrapper's.
            match &refusal {
                host::SubclassRefused::Refused(rule) => refused(player, rule),
                other => refused(player, other),
            }
            debug!(%refusal, "a subclass refused");
            conn.send(&refuse).await
        }
        Err(gone) => {
            debug!(%gone, "a subclass not checked");
            conn.send(&refuse).await
        }
    }
}

/// The answer to the waiting `SetSubclass`, done by the world host ([`host::WorldHost::set_subclass`]):
/// its frame, or `OnSubclassChangeComplete (-1)` when it is refused now.
async fn answer_subclass(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
) -> Result<(), ConnError> {
    let Some((_, asked)) = entry.subclass_due.take() else {
        return Ok(());
    };
    let session = player.session;
    let set = player.instance.host.call_world(move |store, world| {
        world.set_subclass(store, session, asked, std::time::Instant::now())
    });
    let frame = match set.await {
        Ok(Ok(frame)) => frame,
        Ok(Err(refusal)) => {
            debug!(%refusal, "a subclass refused at its answer");
            vec![protocol::subclass_reply(player.entity.0, -1)]
        }
        Err(gone) => {
            debug!(%gone, "a subclass not set");
            vec![protocol::subclass_reply(player.entity.0, -1)]
        }
    };
    conn.send_frame(&frame).await
}

/// The update of the player's own entity after `switch`, a class switch or a purchase that made
/// its class active ([`ClassSwitch::own`]); `None` when the class did not change or nothing was
/// built.
fn own_class_update(switch: &ClassSwitch) -> Option<RawMessage> {
    switch.own_update()
}

/// A store event ([`shop`]): payment methods are answered at once, a list and a purchase through
/// the world host, by one clock ([`host::WorldHost::product_list`]). Parameters are never logged:
/// they name products.
async fn store_event(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
    if !entry.joined {
        trace!(event = %name, "store event before the player entered its world; ignored");
        return Ok(());
    }
    let request = net_event::parse_params(&event.params.bytes)
        .ok()
        .and_then(|params| shop::request(&event.event_name, &params));
    let Some(request) = request else {
        note_event(entry, name, "store event in another layout; ignored");
        return Ok(());
    };
    if let shop::Request::Purchase { product, currency } = &request {
        return purchase(player, conn, entry, product, currency).await;
    }
    if let shop::Request::RealMoney { refusal, .. } = &request {
        player.shared.telemetry.refused(refusal);
    }
    if let shop::Request::ProductList { category } = request {
        let asker = (player.session, player.entity.0, player.account);
        let list = player.instance.host.call_world(move |store, world| {
            world.product_list(store, asker, category, std::time::Instant::now())
        });
        return match list.await {
            Ok(Some(frame)) => {
                debug!(event = %name, "store event answered");
                conn.send_frame(&frame).await
            }
            Ok(None) => Ok(()),
            Err(gone) => {
                debug!(%gone, "a store list not answered");
                Ok(())
            }
        };
    }
    // A list went to the world host above: no answer left reads the time.
    let catalog = &player.shared.catalog;
    let answer = shop::answer(&request, catalog, player.entity.0, player.account, 0);
    if answer.is_empty() {
        note_event(
            entry,
            name,
            "store event answered by nothing, as officially",
        );
        return Ok(());
    }
    debug!(event = %name, "store event answered");
    conn.send_packed(&answer).await
}

/// `RequestPurchase` (module docs of [`shop`]): a class product of the class page is bought for
/// its price and its class activated through the world host ([`host::WorldHost::buy_class`]);
/// anything else is a store product ([`buy`]).
async fn purchase(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    product: &bytes::Bytes,
    currency: &bytes::Bytes,
) -> Result<(), ConnError> {
    let own = player.entity.0;
    if player.shared.catalog.class_of(product).is_none() {
        return buy(player, conn, entry, product, currency).await;
    }
    let session = player.session;
    let (id, code) = (product.clone(), currency.clone());
    let bought = player
        .instance
        .host
        .call_world(move |store, world| world.buy_class(store, session, (&id, &code)))
        .await;
    let bought = match bought {
        Ok(Ok(bought)) => bought,
        Ok(Err(reason)) => {
            refused(player, &reason);
            note_event(entry, shop::REQUEST_PURCHASE, "a class purchase refused");
            let refusal = shop::refusal(own, product, currency, reason);
            return conn.send(&refusal).await;
        }
        Err(gone) => {
            debug!(%gone, "purchase not done");
            return Ok(());
        }
    };
    let bought = match bought {
        Some(ClassBought {
            paid,
            told,
            update: bought,
            switch: Some(switch),
        }) => {
            let (class, subclass) = (switch.wire, switch.subclass);
            let update = own_class_update(&switch);
            let abilities = update.is_some();
            entry.class = Some(class);
            info!(
                account = %player.account,
                class,
                paid,
                abilities,
                "class bought in the store: granted and active"
            );
            shop::Bought::Granted {
                class,
                subclass,
                paid,
                told,
                bought,
                update,
            }
        }
        Some(ClassBought {
            paid,
            told,
            update,
            switch: None,
        }) => {
            info!(account = %player.account, paid, "class bought in the store, not switched to");
            // What the grant told follows the purchase's answer, as a store product's does.
            let settled = None;
            let bought = shop::Bought::Paid {
                paid,
                update,
                settled,
            };
            for frame in shop::purchase_frames(own, product, currency, &bought) {
                conn.send_frame(&frame).await?;
            }
            return if told.is_empty() {
                Ok(())
            } else {
                conn.send_frame(&told).await
            };
        }
        None => {
            info!(
                account = %player.account,
                "class bought in the store, owned already: nothing taken or granted"
            );
            shop::Bought::Owned
        }
    };
    let frames = shop::purchase_frames(own, product, currency, &bought);
    if matches!(bought, shop::Bought::Granted { .. }) {
        send_after_switch(player, frames).await;
        return Ok(());
    }
    for frame in frames {
        conn.send_frame(&frame).await?;
    }
    Ok(())
}

/// A purchase of a store product (module docs of [`shop`]): one of the player's books priced in
/// the currency named, given for its price by the world host ([`host::WorldHost::buy`]).
async fn buy(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    product: &bytes::Bytes,
    currency: &bytes::Bytes,
) -> Result<(), ConnError> {
    let (account, session) = (player.account, player.session);
    let (id, code) = (product.clone(), currency.clone());
    let granted = player.instance.host.call_world(move |store, world| {
        world.buy(store, session, (&id, &code), std::time::Instant::now())
    });
    let own = player.entity.0;
    match granted.await {
        Ok(Ok((tab, bought))) => {
            info!(account = %account, %tab, "a store product bought");
            for frame in shop::purchase_frames(own, product, currency, &bought) {
                conn.send_frame(&frame).await?;
            }
            Ok(())
        }
        Ok(Err(reason)) => {
            refused(player, &reason);
            note_event(entry, shop::REQUEST_PURCHASE, "a store purchase refused");
            let refusal = shop::refusal(own, product, currency, reason);
            conn.send(&refusal).await
        }
        Err(gone) => {
            debug!(%gone, "purchase not done");
            Ok(())
        }
    }
}

/// Whether this connection sees the event `name` for the first time, among the first
/// [`EVENT_NAMES_AT_INFO`] names, which are logged at info level.
fn first_seen(entry: &mut Entry, name: &str) -> bool {
    entry.events_seen.len() < EVENT_NAMES_AT_INFO && entry.events_seen.insert(name.to_owned())
}

/// Logs an ignored net event by name: at info level the first time this connection sees the
/// name (for at most [`EVENT_NAMES_AT_INFO`] names), at debug afterwards, and counts it ignored
/// for the telemetry, with `what`. Parameters are never logged: they can hold player names.
fn note_event(entry: &mut Entry, name: &str, what: &'static str) {
    entry.outcome = Outcome::Ignored(what);
    if first_seen(entry, name) {
        info!(event = %name, "{what} (logged once per name)");
    } else {
        debug!(event = %name, "{what}");
    }
}

/// Logs a net event trvd does not handle as [`note_event`] does. The first time it adds the
/// kinds of its parameters ([`net_event::describe_kinds`]: kinds only, never a value), so that
/// the log shows its form (`SetAimDirection`, for one). The telemetry counts it unhandled.
fn note_unhandled(entry: &mut Entry, name: &str, params: &[u8]) {
    entry.outcome = Outcome::Unhandled;
    if first_seen(entry, name) {
        let kinds = net_event::describe_kinds(params);
        info!(
            event = %name,
            %kinds,
            "net event not handled; ignored (logged once per name, parameter kinds only)"
        );
    } else {
        debug!(event = %name, "net event not handled; ignored");
    }
}

/// The counters the client's trade limits component (0x7FE) sends of itself, each with the
/// telemetry histogram its values go to: `ClientDetectionTouch (int64)` and
/// `ClientVirtualKeypress (int64)` on a timer, zeroed after each send (`FUN_140135120`), and
/// `IncrementMarketplaceTimeCount (int64)`.
const TRADE_COUNTERS: [(&str, &str); 3] = [
    ("ClientDetectionTouch", "client_touches"),
    ("ClientVirtualKeypress", "client_keypresses"),
    ("IncrementMarketplaceTimeCount", "marketplace_time"),
];

/// One of [`TRADE_COUNTERS`]: its value kept in its histogram, nothing answered and nothing
/// throttled (abuse signals are counted only; the official
/// `TradeLimitChanged` and `SendBlockedMessage` follow a policy no file holds).
fn trade_counter(conn: &mut Conn, entry: &mut Entry, event: &wire::WorldNetEvent, name: &str) {
    let histogram = TRADE_COUNTERS.iter().find(|(event, _)| *event == name);
    let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
    let count = params.first().and_then(net_event::Param::as_i64);
    let (Some((_, histogram)), Some(count)) = (histogram, count) else {
        note_event(entry, name, "a trade counter in another layout; ignored");
        return;
    };
    if let Some(tally) = conn.tally() {
        tally.record(histogram, u64::try_from(count).unwrap_or(0));
    }
}

/// The hub entry's world data, once per connection; the map-data connection's map data follows
/// it.
fn draw_distance(player: &Player<'_>, conn: &mut Conn, message: &RawMessage) {
    let draw = match wire::WorldChannelJoin2::from_raw_with(message, conn.parse_limits()) {
        Ok(report) => u32::try_from(report.draw_distance).unwrap_or(0),
        Err(error) => {
            conn.outcome(wire::WorldChannelJoin2::TYPE_ID, Outcome::Undecodable);
            debug!(%error, "WORLD_CHANNEL_JOIN2 does not decode; ignored");
            return;
        }
    };
    if let Some(tally) = conn.tally() {
        tally.record("draw_distance", u64::from(draw));
    }
    let (world, entity) = (player.instance.world.id, player.entity);
    _ = player
        .instance
        .host
        .post_world(move |_, host| host.draw_distance(world, entity, draw));
}

async fn send_world_data(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
) -> Result<(), ConnError> {
    if !entry.world_data_sent {
        let mut context = player.context.clone();
        context.world_time = Some(player.instance.clock.time_at(std::time::Instant::now()));
        if player.instance.club.is_some() {
            let world = player.instance.world.id;
            let likes = player
                .shared
                .store
                .call(move |store| store.likes().count(world));
            context.world_likes = likes.await.ok().and_then(Result::ok);
        }
        conn.send_packed(
            &player
                .instance
                .current_entry()
                .world_data_messages(&context),
        )
        .await?;
        entry.world_data_sent = true;
        player.world_data_sent.cancel();
        debug!("world data sent");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use libretrv_entity::{ComponentView, UpdateView, Val};
    use libretrv_world::ClassId;

    use super::*;
    use crate::net::tests::{frames, loopback};
    use crate::world::content::testing::{built, entry};
    use crate::world::content::{OwnIds, PlayerProfile};

    /// A switch of entity 41 to the ice mage (wire number 6), its own entity embedding `embedded`
    /// and its own update `own`.
    fn to_icemage(embedded: Vec<u64>, changed: bool, own: Vec<(u64, Vec<u8>)>) -> ClassSwitch {
        ClassSwitch {
            class: ClassId(6),
            wire: 6,
            key: "icemage".into(),
            changed,
            subclass: -1,
            ids: OwnIds {
                entity: 41,
                embedded,
            },
            own,
        }
    }

    /// The relays waiting in the outbox go as one frame, in order, any other frame as it is, and
    /// what comes next waits out [`WRITE_GAP`]; compressed before and after the player is in game.
    #[tokio::test]
    async fn waiting_relays_share_a_frame() {
        let (mut conn, mut client, mut codec) = loopback(&no_traffic()).await;
        conn.deflate_sends();
        let (outbox, mut inbox) = host::outbox();
        let other = protocol::confirm_event(7, 1.0);
        let mut after = None;
        for _ in 0..2 {
            let waiting = [relay(1), relay(2), other.clone(), other.clone(), relay(3)];
            push(&outbox, &waiting);
            let first = next_frame(&mut inbox, after).await.unwrap();
            assert!(after.is_none_or(|after| Instant::now() >= after));
            let sent = send_outbox(&mut conn, &mut inbox, first, &mut after).await;
            sent.unwrap();
            after = Some(Instant::now() + WRITE_GAP);
            conn.in_game();
        }
        // More than one write takes: the rest is not held back.
        let many: Vec<RawMessage> = (0..=FRAMES_PER_WRITE).map(relay).collect();
        push(&outbox, &many);
        let first = next_frame(&mut inbox, None).await.unwrap();
        after = None;
        let sent = send_outbox(&mut conn, &mut inbox, first, &mut after).await;
        sent.unwrap();
        assert_eq!(after, None);
        let (got, _) = frames(&mut client, &mut codec, 9).await;
        let one = vec![other];
        let round = [vec![relay(1), relay(2)], one.clone(), one, vec![relay(3)]];
        assert_eq!(got[..4], round);
        assert_eq!(got[4..8], round);
        assert_eq!(got[8], many[..FRAMES_PER_WRITE]);
    }

    /// All that [`WRITE_GAP`] holds back goes before an answer of the connection's own, however
    /// much it is, its relays in frames of at most [`host::FRAME_MESSAGES`].
    #[tokio::test]
    async fn held_frames_go_before_an_answer() {
        let (mut conn, mut client, mut codec) = loopback(&no_traffic()).await;
        let (outbox, mut inbox) = host::outbox();
        let (event, answer) = (protocol::player_removed(7), protocol::confirm_event(7, 1.0));
        let mut held: Vec<RawMessage> = (0..=host::FRAME_MESSAGES).map(relay).collect();
        held.push(event.clone());
        push(&outbox, &held);
        let mut after = Some(Instant::now() + WRITE_GAP);
        let sent = send_waiting(&mut conn, &mut inbox, &mut after).await;
        sent.unwrap();
        conn.send(&answer).await.unwrap();
        let (got, _) = frames(&mut client, &mut codec, 4).await;
        assert_eq!(got[0], held[..host::FRAME_MESSAGES]);
        assert_eq!(got[1], [relay(host::FRAME_MESSAGES)]);
        assert_eq!(got[2..], [vec![event], vec![answer]]);
    }

    fn no_traffic() -> Arc<crate::traffic::Traffic> {
        Arc::new(crate::traffic::Traffic::new(None, None))
    }

    fn relay(n: usize) -> RawMessage {
        protocol::transform_update(42, [n as f32; 3], None, None)
    }

    /// Queues each of `messages` in a frame of its own.
    fn push(outbox: &host::Outbox, messages: &[RawMessage]) {
        for message in messages {
            let pushed = outbox.push(message.clone(), host::Delivery::Lossy);
            assert_eq!(pushed, host::Pushed::Queued);
        }
    }

    /// The entity and the components of an entity update, in order.
    fn components(update: &RawMessage) -> (Option<i128>, Vec<(u64, Vec<u8>)>) {
        let entity = update.field(0).and_then(|field| field.value.as_int());
        let run = update.field(1).unwrap().value.as_bytes().unwrap();
        let view = UpdateView::parse(run).unwrap();
        let components = view
            .components()
            .iter()
            .map(|component| (component.wire(), component.body().to_vec()))
            .collect();
        (entity, components)
    }

    #[test]
    fn own_update_in_official_order() {
        // The knight to the ice mage: the builder's changes, framed with the bar first, the class
        // progression after the animation, the rig and the bindings, the head's scale last.
        let hub_entry = entry::hub(built::builder_of(&[0, 6]), Some(0));
        let knight = PlayerProfile::new("Zq", 0, [63.5, 85.0, 64.5]).with_owned(vec![0, 6]);
        let icemage = PlayerProfile::new("Zq", 6, [63.5, 85.0, 64.5]).with_owned(vec![0, 6]);
        let embedded = hub_entry.embedded_entities() as u64;
        let before = OwnIds {
            entity: 41,
            embedded: (900..900 + embedded).collect(),
        };
        let mut after = before.clone();
        for role in hub_entry.renewed_roles(&knight, &icemage) {
            after.embedded[role] += 100;
        }
        let changes = hub_entry
            .changes(&knight, &before, &icemage, &after)
            .unwrap();
        let switch = to_icemage(after.embedded.clone(), true, changes.own.clone());
        let update = own_class_update(&switch).unwrap();
        let (entity, own) = components(&update);
        assert_eq!(entity, Some(41));
        let wires: Vec<u64> = own.iter().map(|(wire, _)| *wire).collect();
        assert_eq!(wires, [0x194, 0x52, 0x50, 0x84, 0x14, 0xdc, 0x178]);
        for (wire, body) in &own {
            let built = changes.own.iter().find(|(w, _)| w == wire).unwrap();
            assert_eq!(body, &built.1, "{wire:#x}");
        }
        // The class progression is the builder's: the ice mage active, both classes owned.
        let class = ComponentView::parse(0x14, &own[4].1).unwrap();
        assert_eq!(class.field(2), Some(Val::Int(6)));
        let Some(Val::List(owned)) = class.field(4) else {
            panic!("the owned classes");
        };
        assert_eq!(
            (owned[0].clone(), owned[6].clone()),
            (Val::Int(1), Val::Int(1))
        );
        // The others' update of the same switch comes in the same order.
        let others = host::class_switch_update(41, changes.others);
        let (_, seen) = components(&others);
        let seen_wires: Vec<u64> = seen.iter().map(|(wire, _)| *wire).collect();
        assert_eq!(seen_wires, wires);
    }

    #[test]
    fn unchanged_class_sends_nothing() {
        let embedded: Vec<u64> = (900..908).collect();
        let body = vec![(0x52, vec![0x1e])];
        // The class the player had: the client holds these ids already.
        assert_eq!(
            own_class_update(&to_icemage(embedded.clone(), false, body.clone())),
            None
        );
        assert_eq!(
            own_class_update(&to_icemage(embedded.clone(), true, Vec::new())),
            None
        );
        assert!(own_class_update(&to_icemage(embedded, true, body)).is_some());
    }

    #[test]
    fn equipment_sent_whole() {
        let profile = PlayerProfile::new("Zq", 0, [0.0; 3]);
        let body = built::builder()
            .equipment_body(&profile, Some(201))
            .unwrap();
        let (entity, framed) = components(&equipment_update(41, body.clone()));
        assert_eq!(entity, Some(41));
        assert_eq!(framed, [(protocol::EQUIPMENT_COMPONENT, body)]);
    }

    #[tokio::test]
    async fn map_data_waits_for_ack() {
        use tokio::io::AsyncReadExt;
        // A client with a small window that reads nothing yet, and a world connection whose
        // kernel takes far more than that.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        client.set_recv_buffer_size(4096).unwrap();
        client
            .connect(&listener.local_addr().unwrap().into())
            .unwrap();
        client.set_nonblocking(true).unwrap();
        let mut client = tokio::net::TcpStream::from_std(client.into()).unwrap();
        let (server, _) = listener.accept().await.unwrap();
        socket2::SockRef::from(&server)
            .set_send_buffer_size(1 << 20)
            .unwrap();
        let settings = crate::net::ConnSettings {
            keys: crate::reload::Live::new(libretrv_frame::FramingKeys::new([1; 16], [2; 16])),
            max_client_frame: 1 << 20,
            max_login_frame: 4096,
            max_anomalies: 8,
            send_timeout: Duration::from_secs(5),
            traffic: None,
            shutdown: CancellationToken::new(),
            held_answer: None,
        };
        let mut conn = Conn::new(server, &settings, crate::traffic::Role::World, None);
        if conn
            .tcp_probe()
            .and_then(|mut probe| probe.state())
            .is_none()
        {
            eprintln!("no inet_diag here: the fixed timings hold");
            return;
        }
        // The transfer, behind 200 KB the client has not taken.
        let behind = wire::WorldMapData {
            column: vec![7u8; 200_000].into(),
            ..Default::default()
        };
        conn.send(&behind.to_raw()).await.unwrap();
        conn.send(&RawMessage::empty(wire::WorldTransfer::TYPE_ID))
            .await
            .unwrap();
        let game = CancellationToken::new();
        let waiting = tokio::spawn({
            let game = game.clone();
            async move { after_transfer(&mut conn, &game).await }
        });
        // Twice the official 0.29 s on, the map data is still open.
        tokio::time::sleep(MAP_DATA_OPEN_AFTER_TRANSFER * 2).await;
        assert!(!game.is_cancelled(), "closed before the acknowledgement");
        // The client takes it all; the map data closes 0.29 s after its acknowledgement.
        let mut taken = 0;
        let mut buf = vec![0u8; 65536];
        while taken < 200_000 {
            taken += client.read(&mut buf).await.unwrap();
        }
        let read = Instant::now();
        tokio::time::timeout(Duration::from_secs(2), game.cancelled())
            .await
            .expect("closed after the acknowledgement");
        let after = read.elapsed();
        assert!(
            after >= Duration::from_millis(200) && after < Duration::from_secs(1),
            "{after:?}"
        );
        // The client closes the world connection: done.
        drop(client);
        let (_, closed) = waiting.await.unwrap();
        assert!(closed);
    }
}
