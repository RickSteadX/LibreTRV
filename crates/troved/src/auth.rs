//! The AuthServer role (AS, port 6560, lobby stage included), per
//! docs/research/p1-message-layer.md sections 3.1, 4.1 and 4.5:
//!
//! ```text
//! client                                        troved
//!   AUTH_HANDSHAKE {version, "1", 1}        ->   version checked against the profile
//!                                           <-   AUTH_HANDSHAKE_ACK {0: 1}   (no field 0: refused, closed)
//!   empty lead, AUTH_LOGIN {ticket XML, signature, account id, 1} (deflated)  ->
//!                                                ticket parsed for its accountId, compared with field 2,
//!                                                allow-list and import state checked in the store
//!                                           <-   AUTH_RESP1 {0: token}
//!                                           <-   AUTH_RESP2 {1: token2}
//!                                           <-   NET_NM world assignment (protocol::world_assignment)
//!   AUTH_SESSION_DATA (login follow-up, later requests)  ->   accepted, not acted on yet
//!                                           <-   NET_KEEPALIVE every timeouts.keepalive
//! ```
//!
//! Refusing a login closes the connection without a reply (PROVISIONAL: the official refusal
//! is S2b's to find). Until the world assignment went out, messages are parsed within the strict
//! pre-authentication limits ([`crate::protocol::PRE_AUTH_LIMITS`]), afterwards within
//! [`crate::protocol::IN_GAME_LIMITS`]. The connection stays open for the life of its session:
//! troved keeps writing keepalives on it and, by default, never drops it for client silence
//! (`timeouts.idle` 0), since P1 sends nothing on it after its login follow-up and ends its run
//! when it closes (docs/research/p1-message-layer.md sections 4.1 and 4.11, item 5). The ticket and the signature are read once, for the account id, and
//! never stored, compared or logged; the signature is not verified (nothing on this side can,
//! docs/research/glyph-ticket-and-handoff.md section 3). Accounts are logged by local id or
//! with their Glyph id masked.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::net::TcpStream;
use tokio::time::{Instant, MissedTickBehavior};
use tracing::{Instrument, debug, info, info_span, trace, warn};
use trove_codec::generated::p1_103_453 as wire;
use trove_codec::{GlyphTicket, Message, ParseLimits, RawMessage, TicketError};
use trove_store::{AccountId, Actor, ImportKind, ImportState, Store, StoreError, mask_glyph_id};

use crate::net::{Conn, ConnError, ConnPermit, peer_ip};
use crate::server::Shared;
use crate::sessions::{AccountInfo, AsGuard, Assignment, CompleteError, Phase, Session};
use crate::token::Token;
use crate::world::log_end;
use crate::{printable, protocol, sleep_until_opt, type_name};

/// Serves one AS connection.
pub(crate) async fn serve(
    shared: Arc<Shared>,
    stream: TcpStream,
    peer: SocketAddr,
    permit: ConnPermit,
) {
    let conn_id = shared.next_conn_id();
    let span = info_span!("as", conn = conn_id, peer = %peer_ip(&peer));
    run(&shared, stream, conn_id).instrument(span).await;
    drop(permit);
}

async fn run(shared: &Shared, stream: TcpStream, conn_id: u64) {
    let mut conn = Conn::new(stream, &shared.conn);
    debug!("connected");
    let deadline = Instant::now() + shared.timeouts.login;
    let login = tokio::select! {
        () = shared.shutdown.cancelled() => return,
        login = tokio::time::timeout_at(deadline, login(shared, &mut conn, conn_id)) => login,
    };
    let (session, guard) = match login {
        Err(_) => {
            conn.scrub_last_segment();
            info!("login not finished within timeouts.login; closing");
            return;
        }
        Ok(Err(refusal)) => {
            // A refused login may still hold the ticket in the last frame's buffers.
            conn.scrub_last_segment();
            refusal.log();
            return;
        }
        Ok(Ok(accepted)) => accepted,
    };
    conn.logged_in();
    steady(shared, &mut conn, &session).await;
    drop(guard);
}

/// What the store says about the account of a login.
enum AccountDecision {
    Unknown,
    Denied(AccountId),
    NeedsRelay(AccountId, ImportState),
    Local(AccountInfo),
}

/// Why a login was refused.
#[derive(Debug)]
enum Refusal {
    Conn(ConnError),
    Unexpected(String),
    Malformed(trove_codec::TypedError),
    Version(String),
    Ticket(TicketError),
    AccountMismatch,
    Busy(String),
    Unknown {
        glyph: String,
        token: Option<String>,
    },
    Denied(AccountId),
    ImportNeeded(AccountId, ImportState),
    NoHub,
    Store(String),
    Random,
}

impl From<ConnError> for Refusal {
    fn from(error: ConnError) -> Self {
        Self::Conn(error)
    }
}

impl Refusal {
    fn log(&self) {
        match self {
            Self::Conn(error) => log_end(error),
            Self::Unexpected(got) => {
                info!(got = %got, "login refused: unexpected message; closing")
            }
            Self::Malformed(error) => info!(%error, "login refused: message does not decode"),
            Self::Version(received) => info!(
                received = %received,
                "login refused: the client's version is not the profile's version-check string \
                 (a client patch needs a new protocol profile, protocol/README.md)"
            ),
            Self::Ticket(error) => info!(%error, "login refused: the ticket does not parse"),
            Self::AccountMismatch => {
                info!("login refused: AUTH_LOGIN names another account than its ticket")
            }
            Self::Busy(glyph) => info!(
                glyph = %glyph,
                "login refused: another login of this account is in progress"
            ),
            Self::Unknown { glyph, token } => info!(
                glyph = %glyph,
                pending = %token.as_deref().unwrap_or("-"),
                "login refused: the account is not on the allow-list; allow it with \
                 `trovectl account allow-pending <token>` (see `trovectl account pending`)"
            ),
            Self::Denied(account) => {
                info!(account = %account, "login refused: the account is denied")
            }
            Self::ImportNeeded(account, ImportState::Armed) => warn!(
                account = %account,
                "login refused: a re-import is armed for this account and needs the import \
                 relay, which this build does not have; disarm it with `trovectl import cancel {account}`"
            ),
            Self::ImportNeeded(account, state) => warn!(
                account = %account,
                %state,
                "login refused: the first-entrance import needs the import relay, which this \
                 build does not have; for a test account use `trovectl import skip {account} --yes`"
            ),
            Self::NoHub => warn!("login refused: no hub world is running"),
            Self::Store(error) => warn!(%error, "login refused: the store failed"),
            Self::Random => warn!("login refused: no session token could be generated"),
        }
    }
}

async fn login(
    shared: &Shared,
    conn: &mut Conn,
    conn_id: u64,
) -> Result<(Arc<Session>, AsGuard), Refusal> {
    let first = conn.recv().await?;
    if first.type_id != wire::AuthHandshake::TYPE_ID {
        return Err(Refusal::Unexpected(type_name(first.type_id)));
    }
    let handshake = wire::AuthHandshake::from_raw_owned(first, conn.parse_limits())
        .map_err(Refusal::Malformed)?;
    if !protocol::version_matches(&handshake.version, &shared.version_check) {
        let _ = conn.send(&protocol::auth_handshake_rejected()).await;
        return Err(Refusal::Version(printable(&handshake.version)));
    }
    debug!(version = %printable(&handshake.version), "version accepted");
    conn.send(&protocol::auth_handshake_accepted()).await?;

    let message = conn.recv().await?;
    if message.type_id != wire::AuthLogin::TYPE_ID {
        return Err(Refusal::Unexpected(type_name(message.type_id)));
    }
    let glyph = read_login(message, conn.parse_limits())?;
    conn.scrub_last_segment();
    let masked = mask_glyph_id(&glyph.to_string());
    let claim = shared
        .registry
        .begin_login(glyph, conn_id)
        .map_err(|_| Refusal::Busy(masked.clone()))?;

    let decision = shared
        .store
        .call(move |store| check_account(store, glyph))
        .await
        .map_err(|gone| Refusal::Store(gone.to_string()))?
        .map_err(|error| Refusal::Store(error.to_string()))?;
    let account = match decision {
        AccountDecision::Unknown => {
            let token = shared.pending.record(glyph).ok();
            return Err(Refusal::Unknown {
                glyph: masked,
                token,
            });
        }
        AccountDecision::Denied(id) => return Err(Refusal::Denied(id)),
        AccountDecision::NeedsRelay(id, state) => return Err(Refusal::ImportNeeded(id, state)),
        AccountDecision::Local(account) => account,
    };
    let hub = shared.worlds.hub().ok_or(Refusal::NoHub)?;
    let assignment = Assignment {
        world: hub.world.id,
        world_name: hub.world.name.clone(),
    };
    let account_id = account.id;
    let (session, guard, resp1) = shared
        .registry
        .complete_login(claim, account, assignment)
        .map_err(|error| match error {
            CompleteError::Revoked => Refusal::Denied(account_id),
            CompleteError::Random(_) => Refusal::Random,
        })?;
    let token2 = Token::in_range(protocol::RESP2_TOKEN_MIN).map_err(|_| Refusal::Random)?;
    let answer = [
        protocol::auth_resp1(*resp1),
        protocol::auth_resp2(token2.as_u64()),
        protocol::world_assignment(shared.worlds.public_address(), hub.port, hub.channel()),
    ];
    drop((resp1, token2));
    conn.send_all(&answer).await?;
    drop(answer);
    info!(
        session = session.id,
        account = %session.account.id,
        glyph = %masked,
        world = %hub.world.name,
        port = hub.port,
        "login accepted; world assigned"
    );
    Ok((session, guard))
}

/// The Glyph account id of an `AUTH_LOGIN`: the ticket's `accountId`, which must equal the
/// message's own field 2. The ticket and signature are dropped (and wiped) on return.
fn read_login(message: RawMessage, limits: ParseLimits) -> Result<u64, Refusal> {
    let login = wire::AuthLogin::from_raw_owned(message, limits).map_err(Refusal::Malformed)?;
    let identity = GlyphTicket::parse(login.ticket_xml.expose()).map_err(Refusal::Ticket)?;
    if identity.account_id != login.account_id {
        return Err(Refusal::AccountMismatch);
    }
    Ok(identity.account_id)
}

/// The store's view of a login's account. A first import left staged by an interrupted relay
/// run is applied here, as trove-store's import docs ask; this build has no relay, so this only
/// happens with a database written by a build that has one.
fn check_account(store: &mut Store, glyph: u64) -> Result<AccountDecision, StoreError> {
    let Some(account) = store.accounts().find_by_glyph_id(&glyph.to_string())? else {
        return Ok(AccountDecision::Unknown);
    };
    if !account.allowed {
        return Ok(AccountDecision::Denied(account.id));
    }
    let account = if account.import_state == ImportState::Staged(ImportKind::First) {
        store.import().apply_first(Actor::server(), account.id)?;
        store
            .accounts()
            .get(account.id)?
            .ok_or(StoreError::AccountNotFound(account.id))?
    } else {
        account
    };
    if account.import_state.relays_next_login() {
        return Ok(AccountDecision::NeedsRelay(
            account.id,
            account.import_state,
        ));
    }
    Ok(AccountDecision::Local(AccountInfo {
        id: account.id,
        label: account.display_name,
    }))
}

/// After the world assignment: keepalives, the world-login deadline, and whatever the client
/// sends on the AS connection.
async fn steady(shared: &Shared, conn: &mut Conn, session: &Arc<Session>) {
    let period = shared.timeouts.keepalive;
    let mut keepalive = tokio::time::interval_at(Instant::now() + period, period);
    keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let world_deadline = Instant::now() + shared.timeouts.world_login;
    loop {
        let idle = shared.timeouts.idle.map(|idle| conn.last_rx() + idle);
        let awaiting = session.phase() == Phase::AwaitingWorld;
        let step = tokio::select! {
            () = session.cancel.cancelled() => {
                debug!("session ended; closing the AS connection");
                break;
            }
            () = shared.shutdown.cancelled() => break,
            _ = keepalive.tick() => conn.send(&protocol::keepalive()).await,
            () = sleep_until_opt(idle) => {
                info!("no data from the client within timeouts.idle; closing");
                break;
            }
            () = tokio::time::sleep_until(world_deadline), if awaiting => {
                if session.phase() == Phase::AwaitingWorld {
                    shared.registry.end(session, "no world login within timeouts.world_login");
                    break;
                }
                Ok(())
            }
            received = conn.recv() => match received {
                Ok(message) => on_message(conn, message),
                Err(error) => Err(error),
            },
        };
        if let Err(error) = step {
            log_end(&error);
            break;
        }
    }
}

fn on_message(conn: &mut Conn, message: RawMessage) -> Result<(), ConnError> {
    match message.type_id {
        wire::NetKeepalive::TYPE_ID => trace!("keepalive"),
        wire::AuthSessionData::TYPE_ID => {
            match wire::AuthSessionData::from_raw_owned(message, conn.parse_limits()) {
                // Inner messages carry the RESP2 echo or names: only their type is logged.
                Ok(envelope) => match envelope.inner_type {
                    Some(wire::SdLoginFollowup::TYPE_ID) => debug!("login follow-up received"),
                    Some(wire::SdJoinWorld::TYPE_ID | wire::SdAtlasJoin::TYPE_ID) => info!(
                        "world change request ignored: world changes are not implemented yet (S7c)"
                    ),
                    Some(other) => {
                        debug!(inner = %type_name(other), "session data not handled yet")
                    }
                    None => debug!("session data without an inner type"),
                },
                Err(error) => {
                    debug!(%error, "AUTH_SESSION_DATA does not decode");
                    conn.note_anomalies(1)?;
                }
            }
        }
        other => debug!(message = %type_name(other), "message not handled on the AS connection"),
    }
    Ok(())
}
