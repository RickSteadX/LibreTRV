//! The AuthServer role (AS, port 6560, lobby stage included), as the official AS spoke it in S1:
//!
//! ```text
//! client                                        trvd
//!   AUTH_HANDSHAKE {version, "1", 1}        ->   version checked against the profile
//!                                           <-   AUTH_HANDSHAKE_ACK {0: 1}   (no field 0: refused, closed)
//!   empty lead, AUTH_LOGIN {ticket XML, signature, account id, constant, 1} (deflated)  ->
//!                                                ticket parsed for its accountId, compared with field 2,
//!                                                allow-list and import state checked in the store
//!                                           <-   AUTH_RESP1 {0: token}
//!                                           <-   AUTH_RESP2 {1: follow-up value, 2: server value}
//!   AUTH_SESSION_DATA SD_LOGIN_FOLLOWUP     ->
//!                                           <-   NET_NM groups, ending in NM_WORLD_INFO (protocol::login_notices)
//!   AUTH_SESSION_DATA (presence, language, global channel join, chat)  ->
//!                                           <-   the channel join confirmed; an admin's `!` line
//!                                                answered with a system line (crate::chat); the
//!                                                rest logged
//!                                           <-   NET_KEEPALIVE every timeouts.keepalive (2 s)
//!   AUTH_PING {0: clock}                    ->
//!                                           <-   AUTH_PING {0: clock + 0.010}
//!   AUTH_LOGOUT {0: reason}                 ->   the session ends cleanly
//! ```
//!
//! In glyph mode (`auth.mode: glyph`, for tests) the ticket is read for its account id only. A refusal
//! closes the connection without a reply (PROVISIONAL: S1 shows no refusal). In libre mode only a
//! ticket that trvd signed logs in. Its signature, its row in the store and the account are checked
//! (`crate::identity::tickets`). The row is checked as live, issued to that account and, with
//! `auth.bind_ticket_address`, requested from this address. A refusal after the login message is
//! sent to the player as throwaway `AUTH_RESP1` and `AUTH_RESP2`. After the follow-up comes
//! `NM_REQUEST_NAME {0: 2}`, which the client shows as "$LoginGenericError", "The server
//! encountered a problem while logging you in." The handler is `FUN_1400fbbb0` (seen with the real
//! client, 103-473). The connection stays open for the life of its session. The ticket and the
//! signature are never stored or logged. For a libre ticket, the session keeps the digest of its
//! token for the world logins.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::{
    GlyphTicket, Message, ParseLimits, RawMessage, SignedTicketError, TicketError, TicketIdentity,
};
use libretrv_store::{AccountId, Actor, ImportKind, ImportState, Store, StoreError, mask_glyph_id};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior};
use tracing::{Instrument, debug, info, info_span, trace, warn};

use crate::identity::tickets::{self, Admitted, TicketRefusal};
use crate::net::{Conn, ConnError, ConnPermit, peer_ip};
use crate::server::Shared;
use crate::sessions::{
    AccountInfo, AsGuard, Assignment, CompleteError, LoginClaim, Phase, Reserved, Session,
};
use crate::signup::{Held, NameBox};
use crate::telemetry::{CallKey, Outcome, Role};
use crate::token::Token;
use crate::world::log_end;
use crate::{printable, protocol, sleep_until_opt, travel, type_name};

pub(crate) async fn serve(
    shared: Arc<Shared>,
    stream: TcpStream,
    peer: SocketAddr,
    permit: ConnPermit,
) {
    let conn_id = shared.next_conn_id();
    let span = info_span!("as", conn = conn_id, peer = %peer_ip(&peer));
    run(&shared, stream, peer_ip(&peer), conn_id)
        .instrument(span)
        .await;
    drop(permit);
}

/// How long a refused libre login waits for the client's follow-up before it is told.
const REFUSAL_FOLLOWUP: Duration = Duration::from_secs(5);

/// How long a told refusal keeps the connection open, so the client shows the refusal rather
/// than a lost connection; the client's own close ends it sooner.
const REFUSAL_LINGER: Duration = Duration::from_secs(30);

async fn run(shared: &Arc<Shared>, stream: TcpStream, peer: IpAddr, conn_id: u64) {
    let tally = shared.telemetry.conn_tally(Role::As);
    let mut conn = Conn::new(stream, &shared.conn, crate::traffic::Role::As, tally);
    debug!("connected");
    let deadline = Instant::now() + shared.timeouts.login;
    let login = tokio::select! {
        () = shared.shutdown.cancelled() => {
            conn.end_reason("shutdown");
            return;
        }
        login = tokio::time::timeout_at(deadline, login(shared, &mut conn, peer, conn_id)) => login,
    };
    let accepted = match login {
        Err(_) => {
            conn.scrub_last_segment();
            conn.end_reason("login_timeout");
            info!("login not finished within timeouts.login; closing");
            return;
        }
        Ok(Err(refusal)) => {
            // A refused login may still hold the ticket in the last frame's buffers.
            conn.scrub_last_segment();
            conn.end_reason("login_refused");
            refusal.log();
            refusal.count(shared, &mut conn);
            let told = match refusal {
                Refusal::Banned(_) => Some(Told::Banned),
                Refusal::Locked(_) => Some(Told::Locked),
                _ if shared.auth.libre_key().is_some() && refusal.names_the_account() => {
                    Some(Told::Refused)
                }
                _ => None,
            };
            if let Some(told) = told {
                tell_refused(shared, &mut conn, conn_id, told).await;
            }
            return;
        }
        Ok(Ok(LoggedIn::Ready(accepted))) => accepted,
        Ok(Ok(LoggedIn::Held(held))) => match pass_gate(shared, &mut conn, held).await {
            Some(accepted) => accepted,
            None => return,
        },
        Ok(Ok(LoggedIn::Queued(queued))) => match wait_queue(shared, &mut conn, queued).await {
            Some(accepted) => accepted,
            None => return,
        },
    };
    let session = Arc::clone(&accepted.session);
    session.set_address(peer);
    if shared.moderation.denies(peer) {
        conn.end_reason("login_refused");
        shared
            .registry
            .end(&session, "an admin denied its address during the login");
        return;
    }
    crate::moderation::logged_in_from(shared, session.account.id, peer).await;
    if let Err(error) = notify(shared, &mut conn, &accepted).await {
        conn.end_reason("login_unfinished");
        info!(%error, "the login's notices were not all sent; the session ends");
        shared.registry.end(&session, "the login was not finished");
        return;
    }
    let guard = accepted.guard;
    conn.logged_in();
    conn.count_for(session.account.id);
    if let Some(tally) = conn.tally() {
        tally.set_session(session.tag, session.started);
    }
    steady(shared, &mut conn, &session).await;
    conn.log_unparsed();
    drop(guard);
    crate::clubs::logged_out(shared, &session);
    crate::friends::logged_out(shared, &session);
    crate::pvp_teams::logged_out(shared, &session);
    crate::delves::public::logged_out(shared, &session);
}

/// A login held at a gate (`crate::signup`) until it passes ([`pass_gate`]): its claim on the
/// account's id, what its notices need and its seat (`crate::queue`).
struct HeldLogin {
    claim: LoginClaim,
    held: Held,
    glyph: u64,
    masked: String,
    admission: crate::queue::Admission,
}

/// A login that waits in the login queue (`crate::queue`) until its turn ([`wait_queue`]), then
/// goes on to its gate, if any.
struct QueuedLogin {
    claim: LoginClaim,
    account: AccountInfo,
    reserved: Reserved,
    gate: Option<crate::signup::Gate>,
    glyph: u64,
    masked: String,
    place: crate::queue::Place,
}

/// An AS login past its ticket and account checks.
enum LoggedIn {
    /// Accepted and assigned a world, its notices still to be sent.
    Ready(Accepted),
    /// Held at a gate, its RESP1 and RESP2 sent and its follow-up in.
    Held(HeldLogin),
    /// In the login queue, its RESP1 and RESP2 sent and its follow-up in.
    Queued(QueuedLogin),
}

/// Waits `login`'s turn in the login queue (`crate::queue::wait_turn`), then holds it at its
/// gate ([`pass_gate`]) or places and accepts it ([`place`]); `None` when the login ended there.
async fn wait_queue(shared: &Arc<Shared>, conn: &mut Conn, login: QueuedLogin) -> Option<Accepted> {
    let QueuedLogin {
        claim,
        account,
        reserved,
        gate,
        glyph,
        masked,
        place: at,
    } = login;
    let connection = reserved.id;
    let ticket = account.ticket.unwrap_or_default();
    let turn = tokio::select! {
        turn = crate::queue::wait_turn(shared, conn, connection, at, gate.is_none()) => turn,
        never = crate::signup::keep_waiting(shared, account.id, ticket),
            if gate == Some(crate::signup::Gate::SignUp) => match never {},
    };
    let admission = match turn {
        Ok(Some(admission)) => admission,
        Ok(None) => {
            drop(claim);
            return refuse_held(shared, conn, connection, Refusal::Locked(account.id)).await;
        }
        Err(error) => {
            conn.end_reason("login_queued");
            info!(%error, "the login ended in the login queue");
            return None;
        }
    };
    if let Some(gate) = gate {
        let held = HeldLogin {
            claim,
            held: Held {
                gate,
                account,
                reserved,
            },
            glyph,
            masked,
            admission,
        };
        return pass_gate(shared, conn, held).await;
    }
    let placed = place_held(shared, claim, account, reserved, glyph, None).await;
    drop(admission);
    match placed {
        Ok(placed) => Some(Accepted {
            first_sent: true,
            masked,
            ..placed
        }),
        Err(refusal) => refuse_held(shared, conn, connection, refusal).await,
    }
}

/// Holds `login` at its gate (`crate::signup::pass`), then places and accepts it ([`place`]);
/// `None` when the login ended there.
async fn pass_gate(shared: &Arc<Shared>, conn: &mut Conn, login: HeldLogin) -> Option<Accepted> {
    let HeldLogin {
        claim,
        held,
        glyph,
        masked,
        admission,
    } = login;
    let connection = held.reserved.id;
    let passed = match crate::signup::pass(shared, conn, &held).await {
        Ok(passed) => passed,
        Err(error) => {
            conn.end_reason("login_held");
            info!(%error, "the login ended at its gate");
            return None;
        }
    };
    let naming = match passed.name_box {
        NameBox::Open => Some(Naming::Ask { open: true }),
        NameBox::Named => Some(Naming::Chosen),
        NameBox::Closed => None,
    };
    let placed = place_held(shared, claim, passed.account, held.reserved, glyph, naming).await;
    drop(admission);
    match placed {
        Ok(placed) => Some(Accepted {
            first_sent: true,
            masked,
            ..placed
        }),
        Err(refusal) => refuse_held(shared, conn, connection, refusal).await,
    }
}

/// [`place`] for a login that was held, in the queue or at a gate: what [`login`] checked is
/// checked again first, for an admin may have locked the servers, banned the account or revoked
/// its tickets since.
async fn place_held(
    shared: &Arc<Shared>,
    claim: LoginClaim,
    account: AccountInfo,
    reserved: Reserved,
    glyph: u64,
    naming: Option<Naming>,
) -> Result<Accepted, Refusal> {
    let (id, ticket) = (account.id, account.ticket);
    let check = move |store: &mut Store| {
        // A setup code typed at the gate deleted the sign-up's own ticket.
        let row = match ticket {
            Some(ticket) => store.auth().ticket(&ticket)?,
            None => None,
        };
        let revoked = row.is_some_and(|row| row.revoked_at.is_some());
        Ok::<_, StoreError>((revoked, check_account_id(store, id)?))
    };
    let (revoked, decision) = (shared.store.call(check).await)
        .map_err(|gone| Refusal::Store(gone.to_string()))?
        .map_err(|error| Refusal::Store(error.to_string()))?;
    decision.local()?;
    if revoked {
        return Err(Refusal::Issued(TicketRefusal::Revoked));
    }
    check_lock(shared, id).await?;
    place(shared, claim, account, reserved, glyph, naming).await
}

/// Ends a held login that was refused: its `AUTH_RESP2` is long sent and its follow-up in, so
/// `NET_NM` alone tells its player.
async fn refuse_held(
    shared: &Shared,
    conn: &mut Conn,
    connection: u64,
    refusal: Refusal,
) -> Option<Accepted> {
    conn.end_reason("login_refused");
    refusal.log();
    refusal.count(shared, conn);
    let told = match refusal {
        Refusal::Locked(_) => protocol::login_locked(connection),
        _ => protocol::login_refused(connection),
    };
    if conn.send(&told).await.is_ok() {
        linger(shared, conn).await;
    }
    None
}

/// Refuses a login of `account` while the servers are locked, unless it passes the lock
/// (`crate::moderation::passes_lock`).
async fn check_lock(shared: &Arc<Shared>, account: AccountId) -> Result<(), Refusal> {
    if !shared.moderation.locked() {
        return Ok(());
    }
    let checking = Arc::clone(shared);
    let passes = shared
        .store
        .call(move |store| crate::moderation::passes_lock(&checking, store, account))
        .await
        .unwrap_or(false);
    if passes {
        Ok(())
    } else {
        Err(Refusal::Locked(account))
    }
}

/// What the store says about the account of a login.
pub(crate) enum AccountDecision {
    Unknown,
    Denied(AccountId),
    /// An admin's ban holds (`crate::moderation`).
    Banned(AccountId),
    NeedsRelay(AccountId, ImportState),
    Local(AccountInfo),
}

impl AccountDecision {
    /// The account, when it may log in.
    fn local(self) -> Result<AccountInfo, Refusal> {
        match self {
            Self::Unknown => Err(Refusal::Issued(TicketRefusal::Account)),
            Self::Denied(id) => Err(Refusal::Denied(id)),
            Self::Banned(id) => Err(Refusal::Banned(id)),
            Self::NeedsRelay(id, state) => Err(Refusal::ImportNeeded(id, state)),
            Self::Local(account) => Ok(account),
        }
    }
}

/// Why a login was refused.
#[derive(Debug)]
enum Refusal {
    Conn(ConnError),
    Unexpected(String),
    Malformed(libretrv_codec::TypedError),
    Version(String),
    Ticket(TicketError),
    /// Libre mode: the signature is not this server's (a Glyph ticket, a minted or altered one).
    Signed(SignedTicketError),
    /// Libre mode: a ticket trvd signed that does not log in now.
    Issued(TicketRefusal),
    /// The key exchange (`crate::kx`) refused the connection's start.
    KeyExchange(crate::kx::KxRefusal),
    AccountMismatch,
    Busy(String),
    Unknown {
        glyph: String,
        token: Option<String>,
    },
    Denied(AccountId),
    /// An admin's ban holds: told `$LoginBanned` in either auth mode.
    Banned(AccountId),
    /// The servers are locked to staff (`server.lock`, a countdown's last minute): told
    /// `$ServersLocked` in either auth mode.
    Locked(AccountId),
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
    /// Counts the refusal by its variant, never its fields, and closes the login's request as
    /// refused (`crate::telemetry`); a connection that broke is no refusal.
    fn count(&self, shared: &Shared, conn: &mut Conn) {
        if matches!(self, Self::Conn(_)) {
            return;
        }
        shared.telemetry.refused(self);
        if let Some(tally) = conn.tally() {
            tally.close_refused(CallKey::message(wire::AuthLogin::TYPE_ID));
        }
    }

    /// Whether the refusal came after the login message, about its ticket or account: the ones a
    /// libre login tells the player ([`tell_refused`]).
    fn names_the_account(&self) -> bool {
        !matches!(
            self,
            Self::Conn(_)
                | Self::Unexpected(_)
                | Self::Malformed(_)
                | Self::Version(_)
                | Self::KeyExchange(_)
        )
    }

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
            Self::Signed(error) => info!(
                %error,
                "login refused: auth.mode is libre and the ticket is not one this server signed \
                 (a Glyph or minted ticket); the player logs in through the game's window"
            ),
            Self::Issued(refusal) => info!("login refused: {}", refusal.describe()),
            Self::KeyExchange(refusal) => info!("login refused: {}", refusal.describe()),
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
                 `trvctl account allow-pending <token>` (see `trvctl account pending`)"
            ),
            Self::Denied(account) => {
                info!(account = %account, "login refused: the account is denied")
            }
            Self::Banned(account) => info!(
                account = %account,
                "login refused: the account is banned (trvctl mod history shows why)"
            ),
            Self::Locked(account) => info!(
                account = %account,
                "login refused: the servers are locked to staff (trvctl server unlock)"
            ),
            Self::ImportNeeded(account, ImportState::Armed) => warn!(
                account = %account,
                "login refused: a re-import is armed for this account and needs the import \
                 relay, which this build does not have; disarm it with `trvctl import cancel {account}`"
            ),
            Self::ImportNeeded(account, state) => warn!(
                account = %account,
                %state,
                "login refused: the first-entrance import needs the import relay, which this \
                 build does not have; for a test account use `trvctl import skip {account} --yes`"
            ),
            Self::NoHub => warn!("login refused: no hub world is running"),
            Self::Store(error) => warn!(%error, "login refused: the store failed"),
            Self::Random => warn!("login refused: no session token could be generated"),
        }
    }
}

/// A login accepted and assigned a world, its notices still to be sent ([`notify`]).
struct Accepted {
    session: Arc<Session>,
    guard: AsGuard,
    glyph: u64,
    masked: String,
    /// The account's name, `Player<id>` while it has none.
    name: String,
    /// The name stage of the login.
    naming: Naming,
    /// Whether a gate sent the first frame of the notices (`protocol::login_queue`).
    first_sent: bool,
    world: protocol::WorldInfo,
    world_name: String,
}

/// The name stage of an accepted login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Naming {
    /// No name to choose.
    No,
    /// The player chooses its name ([`needs_name`]); `open`: a gate left the box open for it.
    Ask { open: bool },
    /// The player chose it at a gate's box.
    Chosen,
}

/// Whether `account`'s player chooses its name in game at this login (auth.md P5). It has no
/// display name, and either a sign-up made it (its client id is a libre one,
/// `libretrv_store::LIBRE_ID_BASE` on), or an admin freed its name (`libretrv_store::Account::
/// rename_due`, `crate::renames`). Or it is new, made under the new-account start or holding
/// nothing its first join would put on it (`start`: the start is configured;
/// [`libretrv_world::new_start`]). An older Glyph-era account without a name keeps `Player<id>`.
fn needs_name(store: &mut Store, account: &AccountInfo, start: bool) -> bool {
    let signed_up = |store: &mut Store| {
        let stored = store.accounts().get(account.id).ok().flatten();
        stored.is_some_and(|stored| {
            // An admin's forced rename, a reclaimed name (`crate::renames`).
            let libre = (stored.glyph_account_id().parse::<u64>().ok())
                .is_some_and(|wire| wire >= libretrv_store::LIBRE_ID_BASE);
            libre || stored.rename_due
        })
    };
    let new = |store: &mut Store| {
        libretrv_world::new_start::is_new_start(store, account.id).unwrap_or(false)
            || libretrv_world::new_start::is_fresh(store, account.id).unwrap_or(false)
    };
    account.label.is_none() && (signed_up(store) || start && new(store))
}

async fn login(
    shared: &Arc<Shared>,
    conn: &mut Conn,
    peer: IpAddr,
    conn_id: u64,
) -> Result<LoggedIn, Refusal> {
    let first = conn.recv().await?;
    let first = crate::kx::exchange(shared, conn, peer, first)
        .await
        .map_err(Refusal::KeyExchange)?;
    if first.type_id != wire::AuthHandshake::TYPE_ID {
        return Err(Refusal::Unexpected(type_name(first.type_id)));
    }
    let handshake = wire::AuthHandshake::from_raw_owned(first, conn.parse_limits())
        .map_err(Refusal::Malformed)?;
    let accepted = protocol::version_matches(&handshake.version, &shared.version_check.get());
    if let Some(tally) = conn.tally() {
        tally.client_version(&handshake.version, accepted);
    }
    if !accepted {
        let _ = conn.send(&protocol::auth_handshake_rejected()).await;
        return Err(Refusal::Version(printable(&handshake.version)));
    }
    debug!(version = %printable(&handshake.version), "version accepted");
    conn.send(&protocol::auth_handshake_accepted()).await?;

    let message = conn.recv().await?;
    if message.type_id != wire::AuthLogin::TYPE_ID {
        return Err(Refusal::Unexpected(type_name(message.type_id)));
    }
    let libre = shared.auth.libre_key().is_some();
    let identity = read_login(message, conn.parse_limits(), shared.auth.libre_key())?;
    conn.scrub_last_segment();
    let glyph = identity.account_id;
    let masked = mask_glyph_id(&glyph.to_string());
    let claim = shared
        .registry
        .begin_login(glyph, conn_id)
        .map_err(|_| Refusal::Busy(masked.clone()))?;

    let bind = shared.auth.bind_address;
    let checked = shared
        .store
        .call(move |store| check_login(store, &identity, libre.then_some((peer, bind))))
        .await
        .map_err(|gone| Refusal::Store(gone.to_string()))?
        .map_err(|error| Refusal::Store(error.to_string()))?;
    let (decision, admitted) = checked.map_err(Refusal::Issued)?;
    let account = match decision {
        AccountDecision::Unknown if !libre => {
            let token = shared.pending.record(glyph).ok();
            return Err(Refusal::Unknown {
                glyph: masked,
                token,
            });
        }
        decision => AccountInfo {
            ticket: admitted.map(|admitted| admitted.digest),
            ..decision.local()?
        },
    };
    check_lock(shared, account.id).await?;
    // Past `limits.max_players` the login waits its turn after its follow-up (crate::queue).
    let admission = match shared.queue.admit_now(crate::queue::live(shared)) {
        Some(admission) => Some(admission),
        None if crate::queue::passes(shared, account.id).await => {
            Some(crate::queue::Admission::free())
        }
        None => None,
    };
    let reserved = shared.registry.reserve().map_err(|_| Refusal::Random)?;
    let resp1 = reserved.resp1();
    let gate = match admitted {
        Some(admitted) => {
            let (id, resets) = (account.id, admitted.resets);
            shared
                .store
                .call(move |store| crate::signup::gate_of(store, id, resets))
                .await
                .map_err(|gone| Refusal::Store(gone.to_string()))?
                .map_err(|error| Refusal::Store(error.to_string()))?
        }
        None => None,
    };
    let ready = match (admission, gate) {
        (None, gate) => {
            debug!(?gate, "the login waits in the login queue");
            LoggedIn::Queued(QueuedLogin {
                claim,
                account,
                reserved,
                gate,
                glyph,
                masked,
                place: shared.queue.join(),
            })
        }
        (Some(admission), Some(gate)) => {
            debug!(?gate, "the login is held at a gate");
            LoggedIn::Held(HeldLogin {
                claim,
                held: Held {
                    gate,
                    account,
                    reserved,
                },
                glyph,
                masked,
                admission,
            })
        }
        (Some(admission), None) => {
            let placed = place(shared, claim, account, reserved, glyph, None).await;
            drop(admission);
            LoggedIn::Ready(Accepted { masked, ..placed? })
        }
    };
    let followup = Token::in_range(protocol::RESP2_TOKEN_MIN).map_err(|_| Refusal::Random)?;
    let answer = [
        protocol::auth_resp1(*resp1),
        protocol::auth_resp2(followup.as_u64(), shared.resp2_constant.as_u64()),
    ];
    drop((resp1, followup));
    conn.send_all(&answer).await?;
    drop(answer);
    // The official AS sends its NET_NM only once the follow-up came.
    await_followup(conn).await?;
    Ok(ready)
}

/// Places a login of `account` and makes its session under `reserved`. It goes to the hub, the
/// world an admin sent the account to (`world.assign`), or the world it left at an unclean end
/// or a tutorial world (`Shared::assigned`). No idle stop lands before the session is assigned
/// there (`crate::travel::end_idle_worlds`). Its name stage is `naming`, or else
/// [`needs_name`]'s.
async fn place(
    shared: &Arc<Shared>,
    claim: LoginClaim,
    account: AccountInfo,
    reserved: Reserved,
    glyph: u64,
    naming: Option<Naming>,
) -> Result<Accepted, Refusal> {
    let changing = shared.worlds.idle_lock().read().await;
    let placed = shared.assigned(account.id).await.ok_or(Refusal::NoHub)?;
    let hub = placed.instance;
    let assignment = Assignment {
        world: hub.world.id,
        world_name: hub.world.name.clone(),
    };
    let account_id = account.id;
    let name = protocol::account_name(account.label.as_deref(), account.id.0);
    let naming = match naming {
        Some(naming) => naming,
        None => {
            let start = shared.hub_entry.new_start().is_some();
            let asked = account.clone();
            let ask = shared
                .store
                .call(move |store| needs_name(store, &asked, start))
                .await
                .unwrap_or(false);
            if ask {
                Naming::Ask { open: false }
            } else {
                Naming::No
            }
        }
    };
    let (session, guard) = shared
        .registry
        .complete_reserved(claim, account, assignment, reserved)
        .map_err(|error| match error {
            CompleteError::Revoked => Refusal::Denied(account_id),
            CompleteError::Random(_) => Refusal::Random,
        })?;
    drop(changing);
    // Back in the world it left, where it left it.
    session.set_arrival(placed.arrival);
    let world = protocol::WorldInfo {
        host: shared.worlds.public_address().to_owned(),
        port: hub.port,
        world_id: hub.wire_world_id(),
        kind: hub.world.kind,
        level: hub.info_level(),
    };
    Ok(Accepted {
        session,
        guard,
        glyph,
        masked: String::new(),
        name,
        naming,
        first_sent: false,
        world,
        world_name: hub.world.name.clone(),
    })
}

/// Sends an accepted login's notices (`protocol::login_notices`). The first frame goes first,
/// unless a gate sent it. Then, for a player who chooses its name ([`Naming::Ask`]), the name
/// prompt (unless a gate left the box open) and its answers until a name is taken. That is
/// [`choose_name`], each entry within `crate::signup::ENTRY_WAIT`. Then the rest with the world
/// assignment.
async fn notify(shared: &Arc<Shared>, conn: &mut Conn, login: &Accepted) -> Result<(), ConnError> {
    let session = &login.session;
    let mut name = login.name.clone();
    if !login.first_sent {
        conn.send_frame(&protocol::login_queue(session.id)).await?;
    }
    if let Naming::Ask { open } = login.naming {
        if !open {
            conn.send(&protocol::name_prompt(session.id)).await?;
        }
        name = choose_name(shared, conn, session).await?;
    }
    let named = login.naming != Naming::No;
    let clubs = crate::clubs::login_states(shared, session);
    crate::moderation::load_mutes(shared, session).await;
    let id = session.account.id;
    let account = shared.store.call(move |store| store.accounts().get(id));
    let created_ms = account.await.ok().and_then(Result::ok).flatten();
    let created_ms = created_ms.and_then(|account| {
        i64::try_from(account.created_at.unix_timestamp_nanos() / 1_000_000).ok()
    });
    let notices = protocol::login_notices(&protocol::LoginNotices {
        connection: session.id,
        glyph: login.glyph,
        name: &name,
        named,
        created_ms,
        world: &login.world,
        clubs: &clubs,
        muted: crate::moderation::muted_world_channels(session),
    });
    for frame in notices.iter().skip(1) {
        conn.send_frame(frame).await?;
    }
    // The friends list, in a frame of its own after the world's (crate::friends),
    // then the word list in one of its own and the message of the day.
    let list = crate::friends::login_list(shared, session).await;
    conn.send_frame(&[list]).await?;
    conn.send_frame(&[protocol::word_list(session.id, &session.language())])
        .await?;
    for line in crate::moderation::login_lines(shared, session.id) {
        conn.send(&line).await?;
    }
    crate::renames::logged_in(shared, session.account.id).await;
    info!(
        session = session.id,
        account = %session.account.id,
        glyph = %login.masked,
        world = %login.world_name,
        port = login.world.port,
        named,
        "login accepted; world assigned"
    );
    Ok(())
}

/// The name prompt's exchange: each entry the player types in the name box
/// (`crate::signup::next_entry`, within `crate::signup::ENTRY_WAIT`) is given to the account if
/// the store takes it (`libretrv_store::Accounts::choose_name`), answered by
/// `protocol::name_answer` either way; returns the name taken.
async fn choose_name(
    shared: &Arc<Shared>,
    conn: &mut Conn,
    session: &Session,
) -> Result<String, ConnError> {
    let mut keepalive = crate::signup::keepalive(shared);
    loop {
        let entry = tokio::time::timeout(
            crate::signup::ENTRY_WAIT,
            crate::signup::next_entry(conn, &session.cancel, &mut keepalive),
        );
        // The name is personal: it is never logged.
        let typed = entry
            .await
            .map_err(|_| ConnError::Ended("no name was chosen within the prompt's time"))??;
        let account = session.account.id;
        let wanted = typed.clone();
        let chosen = shared
            .store
            .call(move |store| match inappropriate(&wanted) {
                Some(refusal) => Ok(Err(refusal)),
                None => store
                    .accounts()
                    .choose_name(Actor::server(), account, &wanted),
            })
            .await;
        let refusal = match chosen {
            Ok(Ok(Ok(()))) => None,
            Ok(Ok(Err(refusal))) => Some(refusal),
            Ok(Err(error)) => {
                warn!(%error, "the store could not take the chosen name");
                Some(libretrv_store::NameRefusal::Named)
            }
            Err(gone) => {
                warn!(%gone, "the store is gone at the name prompt");
                return Err(ConnError::Ended("the store is gone"));
            }
        };
        match refusal {
            None => {
                session.set_chosen_name(&typed);
                conn.send(&protocol::name_answer(session.id, None)).await?;
                info!(session = session.id, account = %account, "the player chose its name");
                return Ok(typed);
            }
            Some(refusal) => {
                info!(session = session.id, %refusal, "a chosen name was refused");
                let text = name_refusal_text(refusal);
                conn.send(&protocol::name_answer(session.id, Some(text)))
                    .await?;
            }
        }
    }
}

/// [`libretrv_store::NameRefusal::Inappropriate`] for a name of the right form that the word
/// list refuses (`libretrv_world::words::WordList::refuses_name`); `None` otherwise, the store's
/// own rules still to come.
pub(crate) fn inappropriate(name: &str) -> Option<libretrv_store::NameRefusal> {
    let list = libretrv_world::words::WordList::builtin();
    (libretrv_store::NameRefusal::of_form(name).is_none() && list.refuses_name(name))
        .then_some(libretrv_store::NameRefusal::Inappropriate)
}

/// What the client shows of a refused name: the install's key of the refusal, which the client
/// shows in its language. The keys are in the language file and in no exe string, so the
/// official server sent them. The dialog that shows the text (`FUN_14034ea80`, from
/// `FUN_140363520`) also takes `NM_RECV_LOGIN`'s bare `$LoginRejected`, so it looks a key up.
pub(crate) fn name_refusal_text(refusal: libretrv_store::NameRefusal) -> &'static str {
    use libretrv_store::NameRefusal;
    match refusal {
        NameRefusal::TooShort => "$Name_TooShort",
        NameRefusal::TooLong => "$Name_TooLong",
        NameRefusal::InvalidCharacter => "$Name_InvalidCharacter",
        NameRefusal::Taken => "$PlayerName_ErrorDuplicate",
        NameRefusal::Inappropriate => "$PlayerName_ErrorInappropriate",
        NameRefusal::Named => "$PlayerName_ErrorUnknown",
    }
}

/// Waits for the client's `SD_LOGIN_FOLLOWUP`, within the login deadline. Anything else that
/// comes first is logged by type and skipped; the `AUTH_RESP2` echo is not checked.
async fn await_followup(conn: &mut Conn) -> Result<(), Refusal> {
    loop {
        let message = conn.recv().await?;
        if message.type_id != wire::AuthSessionData::TYPE_ID {
            debug!(
                message = %type_name(message.type_id),
                "skipped while waiting for the login follow-up"
            );
            continue;
        }
        let inner = wire::AuthSessionData::from_raw_owned(message, conn.parse_limits())
            .map_err(Refusal::Malformed)?
            .inner_type;
        if inner == Some(wire::SdLoginFollowup::TYPE_ID) {
            conn.scrub_last_segment();
            debug!("login follow-up received");
            return Ok(());
        }
        debug!(
            inner = %inner.map_or_else(|| "none".to_owned(), type_name),
            "session data before the login follow-up; skipped"
        );
    }
}

/// The ticket of an `AUTH_LOGIN`, whose `accountId` must equal the message's own field 2; in
/// libre mode (`key`) its signature must be this server's.
fn read_login(
    message: RawMessage,
    limits: ParseLimits,
    key: Option<&[u8]>,
) -> Result<TicketIdentity, Refusal> {
    let login = wire::AuthLogin::from_raw_owned(protocol::without_client_constant(message), limits)
        .map_err(Refusal::Malformed)?;
    let (xml, signature) = (login.ticket_xml.expose(), login.signature.expose());
    let identity = match key {
        Some(key) => {
            libretrv_codec::verify_signed_ticket(xml, signature, key).map_err(Refusal::Signed)?
        }
        None => GlyphTicket::parse(xml).map_err(Refusal::Ticket)?,
    };
    if identity.account_id != login.account_id {
        return Err(Refusal::AccountMismatch);
    }
    Ok(identity)
}

/// A login's account decision and, in libre mode, its ticket as the AS let it in; or why its
/// ticket was refused.
type Checked = Result<(AccountDecision, Option<Admitted>), TicketRefusal>;

/// The store's view of a login: in libre mode (`libre`, the peer's address and whether tickets
/// are bound to it) the ticket's row first ([`tickets::check_login`]), then the account by the
/// ticket's id ([`check_account`]), which must be the row's.
fn check_login(
    store: &mut Store,
    identity: &TicketIdentity,
    libre: Option<(IpAddr, bool)>,
) -> Result<Checked, StoreError> {
    let ticket = match libre {
        Some((peer, bind)) => {
            let now = time::OffsetDateTime::now_utc();
            match tickets::check_login(store, identity, peer, bind, now)? {
                Ok(issued) => Some(issued),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        None => None,
    };
    let decision = check_account(store, identity.account_id)?;
    if let (Some(admitted), AccountDecision::Local(account)) = (ticket, &decision)
        && account.id != admitted.account
    {
        return Ok(Err(TicketRefusal::Account));
    }
    Ok(Ok((decision, ticket)))
}

/// How a refused login is told ([`tell_refused`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    /// `NM_REQUEST_NAME {0: 2}`, `$LoginGenericError`, after the follow-up (libre mode).
    Refused,
    /// `AUTH_RESP2` with the result 14, `$LoginBanned`; the client sends no follow-up.
    Banned,
    /// `NM_WORLD_INFO {0: 3}`, `$ServersLocked`, after the follow-up.
    Locked,
}

/// Tells a refused login it was refused, as far as the client can show it. It sends throwaway
/// `AUTH_RESP1` and `AUTH_RESP2` (a ban's result in it, [`Told::Banned`]) and awaits the
/// follow-up. Then it sends `NM_REQUEST_NAME {0: 2}` or `NM_WORLD_INFO {0: 3}` and [`linger`]s.
async fn tell_refused(shared: &Shared, conn: &mut Conn, conn_id: u64, told: Told) {
    let (Ok(resp1), Ok(followup)) = (
        Token::positive_i63(),
        Token::in_range(protocol::RESP2_TOKEN_MIN),
    ) else {
        return;
    };
    let (followup, constant) = (followup.as_u64(), shared.resp2_constant.as_u64());
    let answer = [
        protocol::auth_resp1(resp1.as_i64()),
        match told {
            Told::Banned => protocol::auth_resp2_banned(followup, constant),
            Told::Refused | Told::Locked => protocol::auth_resp2(followup, constant),
        },
    ];
    if conn.send_all(&answer).await.is_err() {
        return;
    }
    if told != Told::Banned {
        let followed = tokio::time::timeout(REFUSAL_FOLLOWUP, await_followup(conn)).await;
        if !matches!(followed, Ok(Ok(()))) {
            return;
        }
        let refused = match told {
            Told::Locked => protocol::login_locked(conn_id),
            Told::Refused | Told::Banned => protocol::login_refused(conn_id),
        };
        if conn.send(&refused).await.is_err() {
            return;
        }
    }
    debug!("the refusal was told; waiting for the client to close");
    linger(shared, conn).await;
}

/// Keeps a told refusal's connection until the client closes it or [`REFUSAL_LINGER`] passes.
async fn linger(shared: &Shared, conn: &mut Conn) {
    let closed = async { while conn.recv().await.is_ok() {} };
    tokio::select! {
        () = shared.shutdown.cancelled() => {}
        _ = tokio::time::timeout(REFUSAL_LINGER, closed) => {}
    }
}

/// The store's view of a login's account. A first import left staged by an interrupted relay
/// run is applied here, as libretrv-store's import docs ask; this build has no relay, so this only
/// happens with a database written by a build that has one.
pub(crate) fn check_account(store: &mut Store, glyph: u64) -> Result<AccountDecision, StoreError> {
    match store.accounts().find_by_glyph_id(&glyph.to_string())? {
        Some(account) => decide(store, account),
        None => Ok(AccountDecision::Unknown),
    }
}

/// [`check_account`] of the account with local id `id`.
pub(crate) fn check_account_id(
    store: &mut Store,
    id: AccountId,
) -> Result<AccountDecision, StoreError> {
    match store.accounts().get(id)? {
        Some(account) => decide(store, account),
        None => Ok(AccountDecision::Unknown),
    }
}

fn decide(
    store: &mut Store,
    account: libretrv_store::Account,
) -> Result<AccountDecision, StoreError> {
    if !account.allowed {
        return Ok(AccountDecision::Denied(account.id));
    }
    if crate::moderation::banned(store, account.id)? {
        return Ok(AccountDecision::Banned(account.id));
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
        ticket: None,
    }))
}

/// What a message on the AS connection means for it.
enum Next {
    /// Go on.
    Stay,
    /// The client logged out: the session ended, the connection closes.
    LoggedOut,
}

/// After the world assignment: keepalives, the world-login deadline, and whatever the client
/// sends on the AS connection.
async fn steady(shared: &Arc<Shared>, conn: &mut Conn, session: &Arc<Session>) {
    let period = shared.timeouts.keepalive;
    let mut keepalive = tokio::time::interval_at(Instant::now() + period, period);
    keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let world_deadline = Instant::now() + shared.timeouts.world_login;
    // Lines from elsewhere in trvd (a puppet's chat line), sent as they come, and a world
    // change's frames.
    let mut lines = session.take_lines();
    let mut travel = session.take_travel();
    loop {
        let idle = shared.timeouts.idle.map(|idle| conn.last_rx() + idle);
        let awaiting = session.phase() == Phase::AwaitingWorld;
        let step = tokio::select! {
            () = session.cancel.cancelled() => {
                conn.end_reason("session_ended");
                debug!("session ended; closing the AS connection");
                break;
            }
            () = shared.shutdown.cancelled() => {
                conn.end_reason("shutdown");
                break;
            }
            _ = keepalive.tick() => conn.send(&protocol::keepalive()).await.map(|()| Next::Stay),
            Some(line) = next_line(&mut lines) => conn.send(&line).await.map(|()| Next::Stay),
            Some(frame) = next_line(&mut travel) => conn.send_frame(&frame).await.map(|()| Next::Stay),
            () = sleep_until_opt(idle) => {
                conn.end_reason("idle_timeout");
                info!("no data from the client within timeouts.idle; closing");
                break;
            }
            () = tokio::time::sleep_until(world_deadline), if awaiting => {
                if session.phase() == Phase::AwaitingWorld {
                    conn.end_reason("world_login_timeout");
                    shared.registry.end(session, "no world login within timeouts.world_login");
                    break;
                }
                Ok(Next::Stay)
            }
            received = conn.recv() => match received {
                Ok(message) => on_message(shared, conn, session, message).await,
                Err(error) => Err(error),
            },
        };
        match step {
            Ok(Next::Stay) => {}
            Ok(Next::LoggedOut) => break,
            Err(error) => {
                log_end(&error);
                break;
            }
        }
    }
}

/// The next line of [`Session::post_line`] or frame of [`Session::post_travel`]; pending for ever
/// without a queue or once it closed.
async fn next_line<T>(lines: &mut Option<mpsc::Receiver<T>>) -> Option<T> {
    match lines {
        Some(rx) => match rx.recv().await {
            Some(line) => Some(line),
            None => std::future::pending().await,
        },
        None => std::future::pending().await,
    }
}

async fn on_message(
    shared: &Arc<Shared>,
    conn: &mut Conn,
    session: &Arc<Session>,
    message: RawMessage,
) -> Result<Next, ConnError> {
    let limits = conn.parse_limits();
    match message.type_id {
        wire::AuthPing::TYPE_ID => match wire::AuthPing::from_raw_with(&message, limits) {
            Ok(ping) => {
                trace!("AS ping");
                conn.send(&protocol::auth_ping_answer(ping.clock.to_f64()))
                    .await?;
            }
            Err(error) => {
                conn.outcome(wire::AuthPing::TYPE_ID, Outcome::Undecodable);
                debug!(%error, "AUTH_PING does not decode; not answered");
            }
        },
        wire::AuthLogout::TYPE_ID => {
            let reason = wire::AuthLogout::from_raw_with(&message, limits)
                .ok()
                .and_then(|logout| logout.reason);
            info!(
                session = session.id,
                account = %session.account.id,
                reason = protocol::logout_reason(reason),
                "the client logged out"
            );
            // Before the session ends: its world connection's end, in either order, is a quit,
            // and its next login goes where any login goes.
            shared.telemetry.logged_out(session.tag);
            shared.logged_out(session);
            conn.end_reason(match reason {
                Some(1) => "logged_out_exit",
                // Reason 2, the client's "log off", which a window close sends too (seen with
                // the real client, 103-457): not the menu's alone.
                Some(2) => "logged_out_log_off",
                _ => "logged_out_other",
            });
            shared.registry.end(session, "the client logged out");
            return Ok(Next::LoggedOut);
        }
        wire::NetKeepalive::TYPE_ID => trace!("keepalive"),
        // A GM's `/lobby <command> <rest>` (crate::chat_moderation::lobby_line).
        wire::Exe0f4e5584::TYPE_ID => match wire::Exe0f4e5584::from_raw_with(&message, limits) {
            Ok(lobby) => {
                let text = |field: &Option<libretrv_codec::Secret<String>>| {
                    field
                        .as_ref()
                        .map_or_else(String::new, |text| text.expose().clone())
                };
                let (command, rest) = (text(&lobby.unknown_0), text(&lobby.unknown_1));
                let reply = crate::chat_moderation::lobby_line(shared, session, &command, &rest);
                conn.send(&protocol::system_line(session.id, &reply.await))
                    .await?;
            }
            Err(error) => {
                conn.outcome(wire::Exe0f4e5584::TYPE_ID, Outcome::Undecodable);
                debug!(%error, "a /lobby line does not decode; skipped");
            }
        },
        wire::AuthSessionData::TYPE_ID => {
            match wire::AuthSessionData::from_raw_with(&message, limits) {
                // Inner messages carry the RESP2 echo, names or chat: only their type is logged
                // and counted.
                Ok(envelope) => {
                    let key = CallKey::inner(envelope.inner_type);
                    if let Some(tally) = conn.tally() {
                        tally.arrived(key);
                    }
                    let mut outcome = Outcome::Handled;
                    let done = session_data(shared, conn, session, &envelope, &mut outcome).await;
                    if let Some(tally) = conn.tally() {
                        tally.count(key, outcome);
                    }
                    done?;
                }
                Err(error) => {
                    conn.outcome(wire::AuthSessionData::TYPE_ID, Outcome::Undecodable);
                    debug!(%error, "AUTH_SESSION_DATA does not decode; skipped");
                }
            }
        }
        other => {
            conn.outcome(other, Outcome::Unhandled);
            debug!(message = %type_name(other), "message not handled on the AS connection");
        }
    }
    Ok(Next::Stay)
}

/// A join of a chat channel past the most a session keeps (`crate::chat_spam`): refused,
/// `CHAT_ERROR` 6.
async fn too_many_channels(
    shared: &Shared,
    conn: &mut Conn,
    session: &Session,
) -> Result<(), ConnError> {
    debug!("a chat channel past the most a session keeps; refused");
    shared
        .telemetry
        .refused(&crate::chat_spam::SpamRefusal::TooManyChannels);
    conn.send(&protocol::chat_error(
        session.id,
        protocol::CHAT_TOO_MANY_CHANNELS,
    ))
    .await
}

/// `AUTH_SESSION_DATA` after the login: a request to join a global chat channel is confirmed as
/// the official AS did, past the most a session keeps refused, a chat line
/// answered or relayed ([`crate::chat`]).
async fn session_data(
    shared: &Arc<Shared>,
    conn: &mut Conn,
    session: &Arc<Session>,
    envelope: &wire::AuthSessionData,
    outcome: &mut Outcome,
) -> Result<(), ConnError> {
    match envelope.inner_type {
        Some(wire::ChannelJoin::TYPE_ID) => {
            let inner = envelope.inner_with(conn.parse_limits());
            let channel = match inner {
                Ok(wire::AuthSessionDataInner::ChannelJoin(join)) => join.channel_name,
                _ => {
                    *outcome = Outcome::Undecodable;
                    debug!("channel join does not decode; skipped");
                    return Ok(());
                }
            };
            if channel.eq_ignore_ascii_case(protocol::TRADE_CHANNEL) {
                // `/join trade` and Settings' "Join Trade Chat" (crate::chat): the channel
                // named "Trade" whatever the case asked.
                if !session.join_channel(protocol::TRADE_CHANNEL) {
                    return too_many_channels(shared, conn, session).await;
                }
                let muted = session.muted(libretrv_store::MuteChannel::Global).is_some();
                conn.send(&protocol::trade_channel_joined(session.id, muted))
                    .await?;
                debug!("trade chat channel joined");
            } else if channel.starts_with(protocol::GLOBAL_CHANNEL_PREFIX)
                && channel.len() <= protocol::MAX_CHANNEL_NAME
            {
                // The name holds the player's name: it is echoed and kept for the chat relay,
                // never logged.
                if !session.join_channel(&channel) {
                    return too_many_channels(shared, conn, session).await;
                }
                let muted = session.muted(libretrv_store::MuteChannel::Global).is_some();
                conn.send(&protocol::global_channel_joined(
                    session.id, &channel, muted,
                ))
                .await?;
                debug!("global chat channel joined");
            } else {
                debug!("a channel join trvd does not confirm; ignored");
            }
        }
        Some(wire::SdSetLanguage::TYPE_ID) => {
            // The client's language: the word list again, filed under it, when it is not the
            // one the login's list went under (`protocol::word_list`).
            let language = match envelope.inner_with(conn.parse_limits()) {
                Ok(wire::AuthSessionDataInner::SdSetLanguage(asked)) => asked.language,
                _ => {
                    *outcome = Outcome::Undecodable;
                    debug!("a language does not decode; skipped");
                    return Ok(());
                }
            };
            if !protocol::language_code(&language) {
                *outcome = Outcome::Ignored("a language that is no language code; ignored");
                debug!("a language that is no language code; ignored");
            } else if session.set_language(&language) {
                debug!(%language, "the client's language; its word list follows");
                conn.send_frame(&[protocol::word_list(session.id, &language)])
                    .await?;
            }
        }
        Some(wire::SdLoginFollowup::TYPE_ID) => debug!("another login follow-up; ignored"),
        Some(
            wire::SdSetPresence::TYPE_ID
            | wire::DoNotDisturb::TYPE_ID
            | wire::ChatChannelListRequest::TYPE_ID
            | wire::NmChannelLeft::TYPE_ID,
        ) => {
            // Presence, do-not-disturb and a chat channel's list or leave (crate::chat); a
            // channel's name may hold a player's: never logged.
            let answer = match envelope.inner_with(conn.parse_limits()) {
                Ok(wire::AuthSessionDataInner::SdSetPresence(presence)) => {
                    let online = presence.unknown_0.unwrap_or(false);
                    let changed = session.hidden() == online;
                    session.set_hidden(!online);
                    // The friends see the change (crate::friends); a login's first presence
                    // comes before its world, whose entry tells them.
                    if changed && session.phase() == crate::sessions::Phase::InWorld {
                        crate::friends::announce(shared, session, true);
                    }
                    protocol::system_line(session.id, protocol::presence_line(online))
                }
                Ok(wire::AuthSessionDataInner::DoNotDisturb(asked)) => {
                    let on = asked.on.unwrap_or(false);
                    session.set_dnd(on);
                    protocol::do_not_disturb(session.id, on)
                }
                Ok(wire::AuthSessionDataInner::ChatChannelListRequest(asked)) => {
                    let channel = asked.channel_name.as_ref().map_or("", |name| name.expose());
                    crate::chat::channel_list(shared, session, channel)
                }
                Ok(wire::AuthSessionDataInner::NmChannelLeft(left)) => {
                    crate::chat::leave(session, &left.channel_name)
                }
                _ => {
                    *outcome = Outcome::Undecodable;
                    debug!("a presence or channel request does not decode; skipped");
                    return Ok(());
                }
            };
            conn.send(&answer).await?;
        }
        Some(
            wire::ClubCommand::TYPE_ID
            | wire::ClubInviteAccept::TYPE_ID
            | wire::ClubInviteDecline::TYPE_ID,
        ) => {
            // A club request (`crate::clubs`); its text holds names: never logged.
            match envelope.inner_with(conn.parse_limits()) {
                Ok(wire::AuthSessionDataInner::ClubCommand(asked)) => {
                    let rest = asked
                        .rest
                        .as_ref()
                        .map_or("", |rest| rest.expose().as_str());
                    let word = asked.word.unwrap_or_default();
                    crate::clubs::command(shared, session, word, rest).await;
                }
                Ok(wire::AuthSessionDataInner::ClubInviteAccept(answer)) => {
                    let fields = [answer.unknown_0, answer.unknown_1];
                    crate::clubs::invite_answer(shared, session, true, fields).await;
                }
                Ok(wire::AuthSessionDataInner::ClubInviteDecline(answer)) => {
                    let fields = [answer.unknown_0, answer.unknown_1];
                    crate::clubs::invite_answer(shared, session, false, fields).await;
                }
                _ => {
                    *outcome = Outcome::Undecodable;
                    debug!("a club request does not decode; skipped");
                }
            }
        }
        Some(
            wire::FriendAdd::TYPE_ID
            | wire::FriendSetState::TYPE_ID
            | wire::IgnoreByName::TYPE_ID
            | wire::ReportSpam::TYPE_ID,
        ) => {
            // The friends list's requests (crate::friends); their names are never logged.
            let name = |name: &Option<libretrv_codec::Secret<String>>| {
                name.as_ref()
                    .map_or_else(String::new, |name| name.expose().clone())
            };
            let answers = match envelope.inner_with(conn.parse_limits()) {
                Ok(wire::AuthSessionDataInner::FriendAdd(asked)) => {
                    crate::friends::add(shared, session, &name(&asked.name)).await
                }
                Ok(wire::AuthSessionDataInner::FriendSetState(asked)) => {
                    let (other, state) = (asked.account.unwrap_or_default(), asked.state);
                    let state = state.unwrap_or_default();
                    crate::friends::set_state(shared, session, other, state).await
                }
                Ok(wire::AuthSessionDataInner::IgnoreByName(asked)) => {
                    crate::friends::ignore(shared, session, &name(&asked.name)).await
                }
                Ok(wire::AuthSessionDataInner::ReportSpam(asked)) => {
                    vec![crate::friends::report_spam(shared, session, &name(&asked.name)).await]
                }
                _ => {
                    *outcome = Outcome::Undecodable;
                    debug!("a friends list request does not decode; skipped");
                    return Ok(());
                }
            };
            for answer in &answers {
                conn.send(answer).await?;
            }
        }
        Some(inner @ (wire::SdJoinWorld::TYPE_ID | wire::SdAtlasJoin::TYPE_ID)) => {
            // The atlas's join: a world change (crate::travel). Its fields are read raw, and only
            // the item's id (SD_ATLAS_JOIN) or kind (SD_JOIN_WORLD); the account and location
            // fields are not looked at.
            let fields = travel::request_fields(envelope, conn.parse_limits()).unwrap_or_default();
            let to = if inner == wire::SdAtlasJoin::TYPE_ID {
                travel::atlas_destination(&fields, &shared.adventure2)
            } else {
                travel::join_destination(&fields, travel::Served::of(shared), |world| {
                    travel::club_of_wire_world(shared, world)
                })
            };
            info!(session = session.id, to = ?to, "world change requested from the atlas");
            match to {
                Some(to) => {
                    let _ = travel::change_world(shared, session, to).await;
                }
                None => {
                    let atlas = inner == wire::SdAtlasJoin::TYPE_ID;
                    let key = travel::unserved_join(atlas, &fields);
                    shared.telemetry.issue("crash_risk", &key);
                    travel::refuse(session, protocol::WORLD_NOT_FOUND);
                }
            }
        }
        Some(wire::SdSendChat::TYPE_ID) => {
            // The text is read for a command and relayed otherwise; it is never logged.
            let line = match envelope.inner_with(conn.parse_limits()) {
                Ok(wire::AuthSessionDataInner::SdSendChat(line)) => line,
                _ => {
                    *outcome = Outcome::Undecodable;
                    debug!("chat line does not decode; not relayed");
                    return Ok(());
                }
            };
            let text = line.chat.text.expose();
            if let Some(code) = crate::chat::refusal(shared, session, text) {
                return conn.send(&protocol::chat_error(session.id, code)).await;
            }
            if line.chat.channel == protocol::WHISPER_CHANNEL {
                // Field 5, the whisper's addressee.
                let to = line.chat.unknown_5.as_ref().map_or("", |to| to.expose());
                return conn
                    .send(&crate::chat::whisper(shared, session, to, text))
                    .await;
            }
            let data = &shared.world_content.get().data;
            if let Some(reply) = crate::tower::floor_line(shared, session.account.id, text).await {
                return conn.send(&protocol::system_line(session.id, &reply)).await;
            }
            // A moderator's or an admin's moderation line (`crate::chat_moderation`).
            if let Some(reply) =
                crate::chat_moderation::answer_line(shared, session.account.id, text).await
            {
                return conn.send(&protocol::system_line(session.id, &reply)).await;
            }
            match shared.chat_accounts.command(session.account.id, text, data) {
                Some(parsed) => crate::chat::answer(shared, conn, session, parsed).await?,
                None => crate::chat::relay(shared, conn, session, text, &line.chat.channel).await?,
            }
        }
        Some(other) => {
            *outcome = Outcome::Unhandled;
            debug!(inner = %type_name(other), "session data not handled");
        }
        None => {
            *outcome = Outcome::Unhandled;
            debug!("session data without an inner type");
        }
    }
    Ok(())
}
