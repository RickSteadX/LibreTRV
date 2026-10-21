//! The game connection: world handshake, login, channel join, entry, then the player is in
//! game, in the official order (docs/research/s2b-s7a-login-anatomy.md section 4.1).
//!
//! ```text
//! client                                   troved
//!   WORLD_HANDSHAKE {version, "1", account, email, 1}  ->   version checked
//!                                          <-  WORLD_HANDSHAKE_ACK {0: 1}   (no field 0: version refused, closed)
//!   WORLD_HANDSHAKE_DONE                   ->
//!                                          <-  WORLD_PRE_CHALLENGE {0: 20 constant bytes}
//!   WORLD_LOGIN {account, resp1 token, 1, constant, nonce, signature, ticket}  ->
//!                                               session, world, account and token checked
//!                                          <-  WORLD_LOGIN_FINISHED {1: token}   (never WORLD_XC_CHALLENGE)
//!                                              or {0: 00 00, 1: 0} refused, closed
//!   ... map-data connection, see mapdata.rs: WORLD_POST_LOGIN_ACK_ACK ...
//!   WORLD_CHANNEL_JOIN {0: world id}, WORLD_CHANNEL_JOIN2 {0: 192}  ->
//!                                          <-  WorldEntryContent::world_data (WORLD_DATA)
//!   ... then the map data, on the map-data connection ...
//!   WORLD_READY                            ->   the player enters the world (trove-world)
//!                                          <-  WorldEntryContent::player_loaded (WORLD_LOCAL_PLAYER_LOADED)
//!                                          <-  WORLD_PLAYER_FULL_DATA of each player present
//!   in game: MovementUpdate (answered by Confirm), SetClass (answered by the class-switch reply
//!            and, with class templates, the own update with the class's abilities), the store's
//!            events of shop.rs, the game actions of actions.rs (Ping, jumps, SetInput, mounts,
//!            interactions)
//! ```
//!
//! troved sends `WORLD_DATA` at the first join, or at `WORLD_READY` if no join came, so it always
//! precedes `WORLD_LOCAL_PLAYER_LOADED`. The map-data connection sends its map data only once
//! `WORLD_DATA` and the rest of [`super::content::WorldEntryContent::world_data`] are out
//! ([`crate::sessions::WorldGrant::world_data_sent`]): in all three S1 world logins the official
//! server sent `WORLD_DATA` about a second before the first map batch, and the client's
//! `WORLD_READY` followed that batch (docs/research/s2b-s7a-login-anatomy.md section 4.1). The
//! ticket and signature in `WORLD_LOGIN` are not read:
//! the `AUTH_RESP1` token authenticates the world login, in every world login of the session.
//! The official server sends a `WORLD_XC_CHALLENGE` between `WORLD_LOGIN` and
//! `WORLD_LOGIN_FINISHED`; troved never does (docs/03 §2.5), and whether the real client goes on
//! without one is spike S4's question.
//!
//! The handshake answers the version only, and every question about the session (is a login of
//! this account waiting, for this world, with this token) is answered at `WORLD_LOGIN`. P1 treats
//! the world connect as its `VersionCheck` step and a handshake ack without field 0 like the AS
//! version refusal, while `WORLD_LOGIN_FINISHED` status `00 00` is the login failure it knows
//! (docs/research/p1-message-layer.md sections 3.2 and 4.10). Refusing a missing session at the
//! handshake would read as a version problem to such a client (INFERRED choice; docs/flows.md).
//!
//! In game, the connection talks to the world host ([`super::host`]) on the store thread: the
//! entry at `WORLD_READY` and class switches are requests it awaits, movement ticks and action
//! relays are posted without waiting (at most [`super::host::TICKS_IN_FLIGHT`] and
//! [`super::actions::RELAYS_IN_FLIGHT`] at a time), and what the world tells this player comes
//! through its outbox, one frame at a time. Of the net events, `MovementUpdate` moves the player
//! and is confirmed, `SetClass` switches the class and is answered, and the game actions
//! (pings, jumps, facing, conveyances, interactions) go to [`super::actions`], whose answers due
//! later (cooldowns, a teleport, the world clock every `timeouts.world_time_sync`) this loop sends
//! when they fall due. Any other event, and one that does not read, is logged once per name at info
//! level with its parameter kinds (never their values), then at debug, and ignored without
//! counting against the connection. No keepalive goes out here: the official server sends them on
//! the AS only, and the client's own events keep the connection busy at 5 Hz.

use std::collections::HashSet;
use std::sync::Arc;

use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, trace};
use trove_codec::generated::p1_103_455 as wire;
use trove_codec::{Message, RawMessage};
use trove_store::{AccountId, mask_glyph_id};
use trove_world::{EntityId, SessionId};
use zeroize::Zeroize;

use super::actions::{self, Actions};
use super::host::{self, ClassRefusal, Join, TickGate};
use super::{Instance, log_end, net_event, shop};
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
    conn_id: u64,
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
        // The client constant is never decoded (protocol::without_client_constant).
        let login =
            wire::WorldLogin::from_raw_owned(protocol::without_client_constant(message), limits)
                .map_err(|error| Refusal::Malformed {
                    message: "WORLD_LOGIN",
                    error,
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
    /// Movement ticks dropped because [`host::TICKS_IN_FLIGHT`] were waiting.
    throttled_moves: u64,
    /// Event names already logged at info level.
    events_seen: HashSet<String>,
    /// The game actions' state ([`super::actions`]).
    actions: Actions,
    /// The player's active class, as its entry gave it and its switches changed it.
    class: Option<i64>,
    /// The global inventory slot of the block the player chose with `EquipItem`.
    placeable: Option<i64>,
}

/// What the game connection needs while in game.
struct Player<'a> {
    shared: &'a Shared,
    instance: &'a Instance,
    context: crate::world::content::EntryContext,
    /// trove-world's handle for this world connection: its connection id, so that a later world
    /// login of the same session (which replaces this connection) never meets this one's leave.
    session: SessionId,
    account: AccountId,
    entity: EntityId,
    gate: TickGate,
    /// Cancelled once `WORLD_DATA` went out: the map-data connection waits for it.
    world_data_sent: CancellationToken,
    /// What the world host sends on this login's map-data connection ([`host::map_outbox`]).
    map_outbox: host::Outbox,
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
        instance,
        context: instance.entry(&session, entity),
        session: SessionId(conn_id),
        account: session.account.id,
        entity: EntityId(entity),
        gate: TickGate::default(),
        world_data_sent: grant.world_data_sent.clone(),
        map_outbox: grant.map_outbox.clone(),
    };
    let (outbox, mut inbox) = host::outbox();
    let fell_behind = inbox.fell_behind().clone();
    let mut outbox = Some(outbox);
    let mut entry = Entry::default();
    loop {
        let idle = shared.timeouts.idle.map(|idle| conn.last_rx() + idle);
        let joined = entry.joined;
        let due = entry.actions.next_due();
        let step: Result<(), ConnError> = tokio::select! {
            () = grant.game.cancelled() => {
                debug!("session ended or replaced; closing the world connection");
                break;
            }
            () = shared.shutdown.cancelled() => break,
            () = fell_behind.cancelled() => {
                info!("the client fell too far behind on world events; closing its world connection");
                break;
            }
            () = sleep_until_opt(idle) => {
                info!("no data from the client within timeouts.idle; closing");
                break;
            }
            Some(frame) = inbox.recv(), if joined => conn.send_frame(&frame).await,
            () = sleep_until_opt(due) => actions_due(&player, &mut conn, &mut entry).await,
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
        instance.clock.left();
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
    conn.log_unparsed();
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
                Err(error) => debug!(%error, "WORLD_CHANNEL_JOIN does not decode; joining anyway"),
            }
            send_world_data(player, conn, entry).await?;
        }
        wire::WorldChannelJoin2::TYPE_ID => send_world_data(player, conn, entry).await?,
        wire::WorldReady::TYPE_ID => {
            send_world_data(player, conn, entry).await?;
            if !entry.joined
                && let Some(outbox) = outbox.take()
            {
                enter(player, conn, entry, outbox).await?;
            }
        }
        wire::WorldNetEvent::TYPE_ID => net_event(player, conn, entry, message).await?,
        wire::WorldXcResponse::TYPE_ID => {
            debug!("WORLD_XC_RESPONSE although troved never challenges; ignored");
        }
        wire::NetKeepalive::TYPE_ID => trace!("keepalive"),
        other => debug!(message = %type_name(other), "message not handled yet"),
    }
    Ok(())
}

/// The player enters its world at `WORLD_READY`: trove-world takes it in, then the entry
/// content (`WORLD_LOCAL_PLAYER_LOADED`) and the players already there go out. The entry's own
/// entity gets the player as trove-world took it in (name, class, position, owned classes) and
/// fresh entity ids for what it embeds (the abilities of a generic profile).
async fn enter(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    outbox: host::Outbox,
) -> Result<(), ConnError> {
    let shared = player.shared;
    // The own entity's embedded entities (a generic profile's abilities) get their ids before the
    // join, so that the others' view of the player names the same ones.
    let embedded: Vec<u64> = (0..shared.content.embedded_entities())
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
    };
    let session = player.session;
    let joined = player
        .shared
        .store
        .call_world(move |store, world| {
            world
                .join(store, join)
                .map(|present| (present, world.player_profile(store, session)))
        })
        .await;
    let (present, profile) = match joined {
        Ok(Ok(joined)) => joined,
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
    player.instance.clock.entered();
    entry
        .actions
        .entered(Instant::now(), shared.timeouts.world_time_sync);
    let mut context = player.context.clone();
    entry.class = profile.as_ref().map(|p| p.active_class);
    context.profile = profile;
    context.embedded_ids = embedded;
    conn.send_all(&shared.content.player_loaded(&context))
        .await?;
    conn.send_all(&present).await?;
    info!(
        account = %player.account,
        entity = player.entity.0,
        "in game"
    );
    Ok(())
}

/// `WORLD_NET_EVENT` from the client: `MovementUpdate` moves the player, `SetClass` switches
/// its class, the game actions go to [`super::actions`], anything else is logged by name and
/// parameter kinds and ignored. Parameter values are never logged: they can hold player names.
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
            return Ok(());
        }
    };
    match event.event_name.as_str() {
        net_event::MOVEMENT_UPDATE => movement(player, conn, entry, &event, &name).await,
        net_event::SET_CLASS => set_class(player, conn, entry, &event, &name).await,
        net_event::EQUIP_ITEM => equip_item(player, conn, entry, &event, &name).await,
        store if shop::STORE_EVENTS.contains(&store) => {
            store_event(player, conn, entry, &event, &name).await
        }
        action if net_event::ACTION_EVENTS.contains(&action) => {
            game_action(player, conn, entry, &event, &name).await
        }
        _ => {
            note_unhandled(entry, &name, &event.params.bytes);
            Ok(())
        }
    }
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
    let objects = &player.shared.world_content.objects;
    let context = actions::Context::new(player.instance, objects, player.entity.0, Instant::now());
    let Some(answer) = entry.actions.on_event(&context, &event.event_name, &params) else {
        note_event(entry, name, "game action in another layout; ignored");
        return Ok(());
    };
    entry
        .actions
        .post(player.shared, player.session, answer.others, answer.facing);
    entry
        .actions
        .post_strikes(player.shared, player.session, answer.strikes);
    entry
        .actions
        .post_builds(player.shared, player.session, answer.builds);
    for frame in &answer.own {
        conn.send_frame(frame).await?;
    }
    // Leaving build mode puts the chosen block away for a player troved builds: no Placeable is
    // bound outside build mode, as on the official entry (OBSERVED: slot type 9 at -1).
    if event.event_name == net_event::SET_MODE
        && params.first().and_then(net_event::Param::as_i64) == Some(0)
        && entry.placeable.take().is_some()
        && let Some(class) = entry.class
        && let Some(body) = player.shared.content.equipment(class, None)
    {
        let update = protocol::entity_update(
            player.entity.0,
            &[protocol::component_bytes(
                protocol::EQUIPMENT_COMPONENT,
                &body,
            )],
        );
        conn.send_all(&[update]).await?;
    }
    Ok(())
}

/// The game actions' answers that fell due: cooldowns, a teleport, the world clock; and the
/// strikes of attacks, which go to the world host.
async fn actions_due(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
) -> Result<(), ConnError> {
    let now = Instant::now();
    let strikes = entry.actions.strikes(now);
    entry
        .actions
        .post_strikes(player.shared, player.session, strikes);
    let objects = &player.shared.world_content.objects;
    let context = actions::Context::new(player.instance, objects, player.entity.0, now);
    for frame in entry.actions.due(&context) {
        conn.send_frame(&frame).await?;
    }
    Ok(())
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
    // The client's clock is the world clock its entry gave it (super::actions, module docs).
    player.instance.clock.observe(update.time);
    match player.gate.tick(player.session, &update) {
        Some(tick) => {
            if !player.shared.store.post_tick(tick) {
                trace!("the world host is gone; movement dropped");
            }
        }
        None => entry.throttled_moves += 1,
    }
    conn.send(&protocol::confirm_event(player.entity.0, update.time))
        .await
}

/// `EquipItem (int global slot)`: the player chose the item in that inventory slot. For a player
/// troved builds, a block of its block inventory becomes its Placeable binding and the player gets
/// its equipment component with it (FACT: the client only asks, the authority writes 0x84;
/// `FUN_1407c13f0`, docs/research/protocol-map/player-build.md section 2.5). Anything else is
/// noted and ignored.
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
    let content = &player.shared.content;
    let (Some(slot), Some(class)) = (slot, entry.class) else {
        note_event(
            entry,
            name,
            "EquipItem without a slot, or before entry; ignored",
        );
        return Ok(());
    };
    if !content.holds_block(slot) {
        note_event(
            entry,
            name,
            "EquipItem of an item troved does not equip; ignored",
        );
        return Ok(());
    }
    let Some(body) = content.equipment(class, Some(slot)) else {
        return Ok(());
    };
    entry.placeable = Some(slot);
    debug!(slot, "block chosen");
    let update = protocol::entity_update(
        player.entity.0,
        &[protocol::component_bytes(
            protocol::EQUIPMENT_COMPONENT,
            &body,
        )],
    );
    conn.send_all(&[update]).await?;
    Ok(())
}

/// A `SetClass`: the class is switched through the world host, and the switcher gets the
/// class-switch reply ([`protocol::class_switch_reply`]).
async fn set_class(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    event: &wire::WorldNetEvent,
    name: &str,
) -> Result<(), ConnError> {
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
        note_event(entry, name, "SetClass without an integer class; ignored");
        return Ok(());
    };
    let session = player.session;
    let bar = class_bar(player, number);
    let sent = bar.clone();
    let switched = player
        .shared
        .store
        .call_world(move |store, world| {
            world.switch_class_with(store, session, number, sent.as_deref())
        })
        .await;
    match switched {
        Ok(Ok(switch)) => {
            info!(
                account = %player.account,
                class = number,
                key = %switch.key,
                changed = switch.changed,
                abilities = bar.is_some(),
                "class switched"
            );
            let mut reply = protocol::class_switch_reply(player.entity.0, number);
            if let Some(bar) = &bar {
                reply.push(protocol::own_class_update(
                    player.entity.0,
                    number,
                    Some(bar),
                ));
            }
            if let Some(update) = built_class_update(player).await {
                reply.push(update);
            }
            entry.class = Some(number);
            conn.send_all(&reply).await?;
        }
        Ok(Err(ClassRefusal::UnknownNumber(number))) => info!(
            class = number,
            "SetClass names a class number troved has no class for; ignored (the number belongs \
             in crate::world::classes::CLASS_NUMBERS once its class is known)"
        ),
        Ok(Err(error)) => info!(%error, "class switch refused"),
        Err(gone) => debug!(%gone, "class switch not done"),
    }
    Ok(())
}

/// For a player troved builds, the own-entity update a class switch makes: the class's
/// progression, body, animation set, head scale, ability bar, weapon and bindings, with fresh ids
/// for the abilities ([`crate::world::content::BuiltEntryContent`]); `None` for other content or
/// when the player is not in its world.
async fn built_class_update(player: &Player<'_>) -> Option<RawMessage> {
    let content = &player.shared.content;
    if !content.builds_players() {
        return None;
    }
    let session = player.session;
    let profile = player
        .shared
        .store
        .call_world(move |store, world| world.player_profile(store, session))
        .await
        .ok()
        .flatten()?;
    let ids = crate::world::content::OwnIds {
        entity: player.entity.0,
        embedded: (0..content.embedded_entities())
            .map(|_| player.shared.next_entity_id())
            .collect(),
    };
    let components = content.class_switch(&profile, &ids)?;
    let framed: Vec<Vec<u8>> = components
        .iter()
        .map(|(wire, body)| protocol::component_bytes(*wire, body))
        .collect();
    Some(protocol::entity_update(player.entity.0, &framed))
}

/// The ability bar of class `class` for this player, with fresh ability ids
/// ([`crate::world::content::ClassTemplates`]); `None` without class templates or without one
/// for the class (logged once per process, without the class: the templates' classes are the
/// capture's).
fn class_bar(player: &Player<'_>, class: i64) -> Option<Vec<u8>> {
    let templates = player.shared.class_templates.as_ref()?;
    let Some(template) = templates.get(class) else {
        if templates.first_miss() {
            info!(
                "a class switch to a class the class templates hold no ability bar for: the \
                 reply alone (logged once)"
            );
        }
        return None;
    };
    let ids: Vec<u64> = (0..template.abilities())
        .map(|_| player.shared.next_entity_id())
        .collect();
    templates.render(class, player.entity.0, &ids)
}

/// A store event ([`shop`]): lists and payment methods are answered at once, a purchase goes
/// through the world host. Parameters are never logged: they name products.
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
    let books = player.shared.product_books.as_deref();
    if let shop::Request::Purchase { product, currency } = &request {
        return purchase(player, conn, entry, product, currency).await;
    }
    let answer = shop::answer(&request, books, player.entity.0);
    if answer.is_empty() {
        note_event(
            entry,
            name,
            "store event answered by nothing, as officially",
        );
        return Ok(());
    }
    debug!(event = %name, "store event answered");
    conn.send_all(&answer).await
}

/// `RequestPurchase` (module docs of [`shop`]): a class product grants and activates its class,
/// anything else gets the refusal form when the product books carry one.
async fn purchase(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
    product: &bytes::Bytes,
    currency: &bytes::Bytes,
) -> Result<(), ConnError> {
    let own = player.entity.0;
    let books = player.shared.product_books.as_deref();
    let Some(key) = books.and_then(|books| books.class_of(product)) else {
        let refused = books.and_then(|books| books.refused(product));
        note_event(
            entry,
            shop::REQUEST_PURCHASE,
            "a purchase of something troved does not sell; refused",
        );
        if let Some(refused) = refused {
            conn.send(&protocol::purchase_update(own, refused)).await?;
        }
        return Ok(());
    };
    let key = key.to_owned();
    let session = player.session;
    let entity = own;
    let templates = player.shared.class_templates.clone();
    let ids: Vec<u64> = (0..templates.as_ref().map_or(0, |t| t.max_abilities()))
        .map(|_| player.shared.next_entity_id())
        .collect();
    let bought = player
        .shared
        .store
        .call_world(move |store, world| {
            world.buy_class(store, session, &key, |wire| {
                templates.as_ref()?.render(wire, entity, &ids)
            })
        })
        .await;
    let bought = match bought {
        Ok(Ok(bought)) => bought,
        Ok(Err(error)) => {
            info!(%error, "purchase of a class refused");
            return Ok(());
        }
        Err(gone) => {
            debug!(%gone, "purchase not done");
            return Ok(());
        }
    };
    match &bought {
        shop::Bought::Granted { class, bar } => info!(
            account = %player.account,
            class,
            abilities = bar.is_some(),
            "class bought in the store: granted and active"
        ),
        shop::Bought::Owned => info!(
            account = %player.account,
            "class bought in the store, owned already: nothing granted"
        ),
    }
    for frame in shop::purchase_frames(own, product, currency, &bought) {
        conn.send_frame(&frame).await?;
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

/// Logs a net event troved does not handle as [`note_event`] does, with the kinds of its
/// parameters the first time ([`net_event::describe_kinds`]: kinds only, never a value), so that
/// the log shows the form of an event such as `ResyncRNG` (s7-net-events section 16).
fn note_unhandled(entry: &mut Entry, name: &str, params: &[u8]) {
    let first =
        entry.events_seen.len() < EVENT_NAMES_AT_INFO && entry.events_seen.insert(name.to_owned());
    if first {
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

/// The entry content's world data, once per connection; the map-data connection's map data
/// follows it (module docs).
async fn send_world_data(
    player: &Player<'_>,
    conn: &mut Conn,
    entry: &mut Entry,
) -> Result<(), ConnError> {
    if !entry.world_data_sent {
        conn.send_all(&player.shared.content.world_data(&player.context))
            .await?;
        entry.world_data_sent = true;
        player.world_data_sent.cancel();
        debug!("world data sent");
    }
    Ok(())
}
