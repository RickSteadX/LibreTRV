//! Shared test support: troved in-process on loopback with OS-assigned ports and arbitrary test
//! keys, and a small protocol client built from trove-frame and trove-codec (not trove-client).
//! The end-to-end tests drive troved with trove-client instead ([`e2e`]).
//!
//! Every value here is obviously fake: tickets are minted with `mint_local_ticket`, emails end
//! in `example.invalid`, and the framing keys are made-up bytes.

#![allow(dead_code)] // every test binary uses a different part

pub mod e2e;

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use ipnet::IpNet;
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio_util::codec::Framed;
use trove_admin::results::{AccountSummary, ImportStatus};
use trove_admin::{
    AccountAllowParams, AccountRef, AdminClient, DisplayName, GlyphAccountId, ImportSkipParams,
    Request,
};
use trove_codec::generated::p1_103_453 as wire;
use trove_codec::{LocalTicket, Message, RawMessage, Secret, mint_local_ticket, split_messages};
use trove_frame::{Flag, FrameCodec, FramingKeys, OutFrame, Role};
use trove_store::Store;
use troved::protocol::{self, WorldAssignment};
use troved::{Limits, RecordingNotifier, RunningServer, ServerBuilder, Timeouts};

/// Upper bound for any single wait in a test.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// The version-check string the test server expects.
pub const VERSION: &str = "STABLE-103-455";

/// Made-up framing key and IV: the frame layer works with any 16-byte pair.
pub fn keys() -> FramingKeys {
    FramingKeys::new(
        core::array::from_fn(|i| 0x30 + i as u8),
        core::array::from_fn(|i| 0x90 ^ (i as u8)),
    )
}

/// Unix socket paths are limited to 108 bytes, so keep socket directories short.
pub fn short_tempdir() -> TempDir {
    let base = std::env::temp_dir();
    let base = if base.as_os_str().len() <= 60 {
        base
    } else {
        PathBuf::from("/tmp")
    };
    tempfile::Builder::new()
        .prefix("trvd")
        .tempdir_in(base)
        .unwrap()
}

/// Test settings: short timeouts so failures show quickly. Like troved's defaults there is no
/// client-silence limit; a test that needs one sets `idle` itself.
pub fn timeouts() -> Timeouts {
    Timeouts {
        login: Duration::from_secs(5),
        idle: None,
        dead_peer: Duration::from_secs(60),
        keepalive: Duration::from_secs(20),
        world_login: Duration::from_secs(10),
        shutdown_grace: Duration::from_secs(5),
    }
}

/// Work done on the store before the server starts.
pub type Prepare = Box<dyn FnOnce(&mut Store) + Send>;

/// How a test server is set up.
pub struct Options {
    pub timeouts: Timeouts,
    pub limits: Limits,
    pub allowed_cidrs: Option<Vec<IpNet>>,
    pub prepare: Option<Prepare>,
    pub content: Option<Arc<dyn troved::WorldEntryContent>>,
    /// The class numbering; troved's INFERRED default when `None`.
    pub class_numbering: Option<troved::ClassNumbering>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeouts: timeouts(),
            limits: Limits::default(),
            allowed_cidrs: None,
            prepare: None,
            content: None,
            class_numbering: None,
        }
    }
}

/// What a restart keeps of the [`Options`].
struct Settings {
    timeouts: Timeouts,
    limits: Limits,
    allowed_cidrs: Option<Vec<IpNet>>,
    content: Option<Arc<dyn troved::WorldEntryContent>>,
    class_numbering: Option<troved::ClassNumbering>,
}

/// A running troved with a file database and an admin socket in temporary directories.
pub struct Harness {
    pub dir: TempDir,
    pub sock_dir: TempDir,
    pub db_path: PathBuf,
    pub notifier: Arc<RecordingNotifier>,
    server: Option<RunningServer>,
    settings: Settings,
}

impl Harness {
    pub async fn start() -> Self {
        Self::start_with(Options::default()).await
    }

    pub async fn start_with(options: Options) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("troved.db");
        let mut store = Store::open(&db_path).unwrap();
        if let Some(prepare) = options.prepare {
            prepare(&mut store);
        }
        let mut harness = Self {
            dir,
            sock_dir: short_tempdir(),
            db_path,
            notifier: Arc::new(RecordingNotifier::default()),
            server: None,
            settings: Settings {
                timeouts: options.timeouts,
                limits: options.limits,
                allowed_cidrs: options.allowed_cidrs,
                content: options.content,
                class_numbering: options.class_numbering,
            },
        };
        let server = harness.builder().store(store).start().await.unwrap();
        harness.server = Some(server);
        harness
    }

    /// A builder with this harness's settings, admin socket and notifier; no store yet.
    fn builder(&self) -> ServerBuilder {
        let settings = &self.settings;
        let mut builder = ServerBuilder::new(keys(), VERSION)
            .build_profile("TEST-BUILD")
            .admin_socket(self.sock_dir.path().join("admin.sock"), None)
            .timeouts(settings.timeouts)
            .limits(settings.limits)
            .notifier(self.notifier.clone());
        if let Some(cidrs) = &settings.allowed_cidrs {
            builder = builder.allowed_cidrs(cidrs.clone());
        }
        if let Some(content) = &settings.content {
            builder = builder.entry_content(Arc::clone(content));
        }
        if let Some(numbering) = &settings.class_numbering {
            builder = builder.class_numbering(numbering.clone());
        }
        builder
    }

    /// Starts troved again on the same database file and admin socket, after [`Harness::stop`]
    /// (or stops it first).
    pub async fn restart(&mut self) {
        self.stop().await;
        let server = self
            .builder()
            .store_path(&self.db_path)
            .start()
            .await
            .unwrap();
        self.server = Some(server);
    }

    pub fn server(&self) -> &RunningServer {
        self.server.as_ref().unwrap()
    }

    pub fn as_addr(&self) -> SocketAddr {
        self.server().as_addrs()[0]
    }

    pub fn hub_port(&self) -> u16 {
        self.server().hub_port().unwrap()
    }

    pub fn hub_addr(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.hub_port()))
    }

    pub fn admin_path(&self) -> &Path {
        self.server().admin_socket().unwrap()
    }

    pub async fn admin(&self) -> AdminClient {
        AdminClient::connect(self.admin_path()).await.unwrap()
    }

    /// Allows `glyph` with a display name and skips its first-entrance import, so it can log
    /// in; returns its local account id.
    pub async fn allow_and_skip(&self, glyph: u64, name: &str) -> u64 {
        let mut admin = self.admin().await;
        let account: AccountSummary = admin
            .call_as(&Request::AccountAllow(AccountAllowParams {
                glyph_account_id: GlyphAccountId::new(glyph.to_string()).unwrap(),
                display_name: Some(DisplayName::new(name).unwrap()),
            }))
            .await
            .unwrap();
        let status: ImportStatus = admin
            .call_as(&Request::ImportSkip(ImportSkipParams {
                account: AccountRef(account.id),
                confirm: true,
            }))
            .await
            .unwrap();
        assert_eq!(status.state, trove_admin::ImportState::Imported);
        account.id.0
    }

    /// Waits until `trovectl status` reports `count` sessions.
    pub async fn wait_for_sessions(&self, count: usize) {
        let mut admin = self.admin().await;
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let status: trove_admin::results::ServerStatus =
                admin.call_as(&Request::Status).await.unwrap();
            if status.sessions.len() == count {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "still {} sessions, expected {count}",
                status.sessions.len()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until `world.list` reports `count` players across all worlds.
    pub async fn wait_for_players(&self, count: u32) {
        let mut admin = self.admin().await;
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let worlds: Vec<trove_admin::results::WorldSummary> =
                admin.call_as(&Request::WorldList).await.unwrap();
            let players: u32 = worlds.iter().map(|world| world.players).sum();
            if players == count {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "still {players} players, expected {count}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Graceful shutdown, bounded by [`TIMEOUT`].
    pub async fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            tokio::time::timeout(TIMEOUT, server.shutdown())
                .await
                .expect("shutdown did not finish in time");
        }
    }
}

/// A minted placeholder ticket for a fake account.
pub fn ticket(glyph: u64, email: &str) -> LocalTicket {
    mint_local_ticket(
        glyph,
        email,
        time::OffsetDateTime::now_utc() + time::Duration::hours(48),
    )
}

/// `AUTH_LOGIN` as P1 builds it.
pub fn auth_login(glyph: u64, ticket: &LocalTicket) -> RawMessage {
    auth_login_with(glyph, ticket.xml().expose(), ticket.signature().expose())
}

pub fn auth_login_with(glyph: u64, xml: &str, signature: &str) -> RawMessage {
    wire::AuthLogin {
        ticket_xml: Secret::new(xml.to_owned()),
        signature: Secret::new(signature.to_owned()),
        account_id: glyph,
        unknown_4: 1,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

pub fn auth_handshake(version: &str) -> RawMessage {
    wire::AuthHandshake {
        version: version.to_owned(),
        ..Default::default()
    }
    .to_raw()
}

pub fn world_handshake(glyph: u64, email: &str) -> RawMessage {
    wire::WorldHandshake {
        version: VERSION.to_owned(),
        account_id: glyph,
        email: Secret::new(email.to_owned()),
        ..Default::default()
    }
    .to_raw()
}

pub fn world_login(glyph: u64, token: i64, nonce: i32, ticket: &LocalTicket) -> RawMessage {
    wire::WorldLogin {
        account_id: glyph,
        resp1_token: token,
        unknown_2: 1,
        session_nonce: nonce,
        signature: ticket.signature().clone(),
        ticket_xml: ticket.xml().clone(),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

pub fn post_login_ack(glyph: u64, nonce: i32, token: i64) -> RawMessage {
    wire::WorldPostLoginAck {
        account_id: glyph,
        session_nonce: nonce,
        login_finished_token: token,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// How a read ended.
#[derive(Debug)]
pub enum Read {
    Message(RawMessage),
    Closed,
}

/// The client end of one connection.
pub struct Client {
    framed: Box<Framed<TcpStream, FrameCodec>>,
    inbox: VecDeque<RawMessage>,
}

impl Client {
    pub async fn connect(addr: SocketAddr) -> Self {
        let stream = tokio::time::timeout(TIMEOUT, TcpStream::connect(addr))
            .await
            .expect("connect timed out")
            .unwrap();
        stream.set_nodelay(true).unwrap();
        Self {
            framed: Box::new(Framed::new(stream, FrameCodec::new(&keys(), Role::Client))),
            inbox: VecDeque::new(),
        }
    }

    /// The client's end of the connection (its ephemeral port).
    pub fn local_addr(&self) -> SocketAddr {
        self.framed.get_ref().local_addr().unwrap()
    }

    async fn feed(&mut self, frame: OutFrame) -> std::io::Result<()> {
        self.framed
            .send(frame)
            .await
            .map_err(|error| std::io::Error::other(error.to_string()))
    }

    /// One message in a flag-0 frame. Errors (the server closed) are returned, not panicked on.
    pub async fn try_send(&mut self, message: &RawMessage) -> std::io::Result<()> {
        self.feed(OutFrame::plain(Bytes::from(message.encode().unwrap())))
            .await
    }

    pub async fn send(&mut self, message: &RawMessage) {
        self.try_send(message).await.unwrap();
    }

    /// P1's login pair: a 16-byte flag-0 lead, then the message deflated.
    pub async fn send_login(&mut self, message: &RawMessage) {
        self.feed(OutFrame::empty_lead(Flag::Plain)).await.unwrap();
        self.feed(OutFrame::deflated(Bytes::from(message.encode().unwrap())))
            .await
            .unwrap();
    }

    /// The empty frame P1 answers WORLD_PRE_CHALLENGE with.
    pub async fn send_empty(&mut self) {
        self.feed(OutFrame::empty_lead(Flag::Plain)).await.unwrap();
    }

    /// Raw bytes on the socket, bypassing the frame layer.
    pub async fn send_raw(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        use tokio::io::AsyncWriteExt;
        let stream = self.framed.get_mut();
        stream.write_all(bytes).await?;
        stream.flush().await
    }

    /// A flag-0 frame with an arbitrary payload (for malformed-message tests).
    pub async fn send_payload(&mut self, payload: &[u8]) -> std::io::Result<()> {
        self.feed(OutFrame::plain(Bytes::copy_from_slice(payload)))
            .await
    }

    /// A flag-1 frame whose payload is deflated on this connection's zlib stream: a payload of
    /// repeated bytes costs a few KiB on the wire whatever its inflated size.
    pub async fn send_deflated_payload(&mut self, payload: &[u8]) -> std::io::Result<()> {
        self.feed(OutFrame::deflated(Bytes::copy_from_slice(payload)))
            .await
    }

    /// The next message or the end of the connection, waiting at most `wait`.
    pub async fn read(&mut self, wait: Duration) -> Option<Read> {
        loop {
            if let Some(message) = self.inbox.pop_front() {
                return Some(Read::Message(message));
            }
            let next = tokio::time::timeout(wait, self.framed.next()).await.ok()?;
            match next {
                None | Some(Err(_)) => return Some(Read::Closed),
                Some(Ok(segment)) => {
                    assert!(segment.anomalies.is_empty(), "{:?}", segment.anomalies);
                    for split in split_messages(segment.payload) {
                        self.inbox
                            .push_back(split.message.expect("server sent a malformed message"));
                    }
                }
            }
        }
    }

    /// The next message other than NET_KEEPALIVE; panics on close or timeout.
    pub async fn next(&mut self) -> RawMessage {
        loop {
            match self.read(TIMEOUT).await {
                Some(Read::Message(message)) if message.type_id == wire::NetKeepalive::TYPE_ID => {}
                Some(Read::Message(message)) => return message,
                Some(Read::Closed) => panic!("the server closed the connection"),
                None => panic!("no message within {TIMEOUT:?}"),
            }
        }
    }

    /// The next non-keepalive message, which must have type `type_id`.
    pub async fn expect(&mut self, type_id: u32) -> RawMessage {
        let message = self.next().await;
        assert_eq!(
            message.type_id, type_id,
            "expected 0x{type_id:08X}, got 0x{:08X}",
            message.type_id
        );
        message
    }

    /// Waits for the server to close the connection; returns the non-keepalive messages that
    /// came before.
    pub async fn closed(&mut self) -> Vec<RawMessage> {
        let mut seen = Vec::new();
        loop {
            match self.read(TIMEOUT).await {
                Some(Read::Message(message)) => {
                    if message.type_id != wire::NetKeepalive::TYPE_ID {
                        seen.push(message);
                    }
                }
                Some(Read::Closed) => return seen,
                None => panic!("the connection stayed open for {TIMEOUT:?}"),
            }
        }
    }

    /// Asserts the connection is still open and quiet (apart from keepalives) for `wait`.
    pub async fn stays_open(&mut self, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                return;
            }
            match self.read(left).await {
                None => return,
                Some(Read::Message(message)) if message.type_id == wire::NetKeepalive::TYPE_ID => {}
                Some(Read::Message(message)) => {
                    panic!("unexpected message 0x{:08X}", message.type_id)
                }
                Some(Read::Closed) => panic!("the server closed the connection"),
            }
        }
    }
}

/// An accepted AS login.
pub struct AsSession {
    pub conn: Client,
    pub resp1: i64,
    pub token2: u64,
    pub assignment: WorldAssignment,
}

/// AS handshake with `version`; returns whether the server accepted it (field 0 present).
pub async fn as_handshake(conn: &mut Client, version: &str) -> bool {
    conn.send(&auth_handshake(version)).await;
    let ack = conn.expect(wire::AuthHandshakeAck::TYPE_ID).await;
    ack.field(0).is_some()
}

/// Handshake and login on a new AS connection. `Err` holds the connection when the server
/// refused the login (closed without answering).
pub async fn as_login(harness: &Harness, glyph: u64, email: &str) -> Result<AsSession, Client> {
    let ticket = ticket(glyph, email);
    let mut conn = Client::connect(harness.as_addr()).await;
    assert!(as_handshake(&mut conn, VERSION).await, "version refused");
    conn.send_login(&auth_login(glyph, &ticket)).await;
    let first = match conn.read(TIMEOUT).await {
        Some(Read::Message(message)) => message,
        Some(Read::Closed) => return Err(conn),
        None => panic!("no answer to AUTH_LOGIN"),
    };
    assert_eq!(first.type_id, wire::AuthResp1::TYPE_ID);
    let resp1 = wire::AuthResp1::from_raw(&first).unwrap().resp1_token;
    let resp2 = conn.expect(wire::AuthResp2::TYPE_ID).await;
    let token2 = match resp2.field(1).map(|field| &field.value) {
        Some(trove_codec::RawValue::Varint(value)) => *value,
        other => panic!("unexpected RESP2 field 1: {other:?}"),
    };
    let nm = conn.expect(wire::NetNm::TYPE_ID).await;
    let assignment = protocol::parse_world_assignment(&nm).expect("a world assignment");
    Ok(AsSession {
        conn,
        resp1,
        token2,
        assignment,
    })
}

/// A world login that went through.
pub struct WorldSession {
    pub conn: Client,
    pub login_finished: i64,
}

/// World handshake and login. `Err` holds the connection and the last message (a refusing
/// ack or a failed `WORLD_LOGIN_FINISHED`) when refused.
pub async fn world_login_flow(
    addr: SocketAddr,
    glyph: u64,
    email: &str,
    resp1: i64,
    nonce: i32,
) -> Result<WorldSession, (Client, RawMessage)> {
    let ticket = ticket(glyph, email);
    let mut conn = Client::connect(addr).await;
    conn.send(&world_handshake(glyph, email)).await;
    let ack = conn.expect(wire::WorldHandshakeAck::TYPE_ID).await;
    if ack.field(0).is_none() {
        return Err((conn, ack));
    }
    conn.send(&RawMessage::empty(wire::WorldHandshakeDone::TYPE_ID))
        .await;
    conn.expect(wire::WorldPreChallenge::TYPE_ID).await;
    conn.send_empty().await;
    conn.send_login(&world_login(glyph, resp1, nonce, &ticket))
        .await;
    let finished = conn.expect(wire::WorldLoginFinished::TYPE_ID).await;
    let typed = wire::WorldLoginFinished::from_raw(&finished).unwrap();
    if typed.status.is_some() {
        return Err((conn, finished));
    }
    Ok(WorldSession {
        conn,
        login_finished: typed.login_finished_token,
    })
}

/// The map-data connection; `Err` holds the connection when the server closed it at once.
pub async fn mapdata_flow(
    addr: SocketAddr,
    glyph: u64,
    nonce: i32,
    token: i64,
) -> Result<Client, Client> {
    let mut conn = Client::connect(addr).await;
    conn.send(&post_login_ack(glyph, nonce, token)).await;
    match conn.read(TIMEOUT).await {
        Some(Read::Message(message)) => {
            assert_eq!(message.type_id, wire::WorldPostLoginAckAck::TYPE_ID);
            conn.expect(wire::WorldMapData::TYPE_ID).await;
            Ok(conn)
        }
        Some(Read::Closed) => Err(conn),
        None => panic!("no answer to WORLD_POST_LOGIN_ACK"),
    }
}

/// Reads the spawn of another player and the class event that follows it: `(entity, class)`,
/// the class as its wire number.
pub async fn expect_spawn(conn: &mut Client) -> (u64, i64) {
    let spawn = conn.expect(wire::WorldSpawnEntity::TYPE_ID).await;
    let (entity, type_name) = protocol::parse_spawn(&spawn).expect("a player spawn");
    assert_eq!(type_name, protocol::PLAYER_ENTITY_TYPE);
    let (actor, class) = expect_class(conn).await;
    assert_eq!(actor, entity, "the class event names the spawned player");
    (entity, class)
}

/// Reads a `SetClass` net event: `(actor, class number)`.
pub async fn expect_class(conn: &mut Client) -> (u64, i64) {
    let message = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    let event = wire::WorldNetEvent::from_raw(&message).unwrap();
    assert_eq!(event.event_name, troved::world::net_event::SET_CLASS);
    assert_eq!(
        message.field(0).unwrap().wire,
        3,
        "the actor as a wire-3 varint"
    );
    let params = troved::world::net_event::parse_params(&event.params.bytes).unwrap();
    let class = troved::world::net_event::set_class_number(&params).unwrap();
    (event.entity_id, class)
}

/// `WORLD_NET_EVENT` `SetClass` as P1 sends it: params (int class, uint 0), field 4 = 10.
pub fn set_class(actor: u64, class: i64) -> RawMessage {
    wire::WorldNetEvent {
        entity_id: actor,
        params: trove_codec::Blob::new(
            "NetEventParams",
            troved::world::net_event::set_class_params(class),
        ),
        event_name: troved::world::net_event::SET_CLASS.to_owned(),
        event_constant: Some(troved::world::net_event::SET_CLASS_CONSTANT),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_POSITION_UPDATE` in trove-client's layout: entity id, position as a 12-byte vector.
pub fn position_tick(entity: u64, at: [f32; 3]) -> RawMessage {
    let bytes: Vec<u8> = at.iter().flat_map(|value| value.to_le_bytes()).collect();
    RawMessage {
        type_id: wire::WorldPositionUpdate::TYPE_ID,
        fields: vec![
            trove_codec::RawField::uint(0, entity),
            trove_codec::RawField::bytes(1, bytes),
        ],
    }
}

/// A player in game.
pub struct Player {
    pub glyph: u64,
    pub as_conn: Client,
    pub world: Client,
    pub mapdata: Client,
    pub entity: u64,
    pub assignment: WorldAssignment,
}

/// Logs `glyph` in and walks it into the hub, as P1 would.
pub async fn enter(harness: &Harness, glyph: u64, email: &str, nonce: i32) -> Player {
    let session = as_login(harness, glyph, email)
        .await
        .unwrap_or_else(|_| panic!("login refused"));
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let world = world_login_flow(addr, glyph, email, session.resp1, nonce)
        .await
        .unwrap_or_else(|_| panic!("world login refused"));
    let mapdata = mapdata_flow(addr, glyph, nonce, world.login_finished)
        .await
        .unwrap_or_else(|_| panic!("map-data login refused"));
    let mut conn = world.conn;
    conn.send(
        &wire::WorldChannelJoin {
            channel_id: session.assignment.channel,
            unknown_fields: Vec::new(),
        }
        .to_raw(),
    )
    .await;
    conn.send(&wire::WorldChannelJoin2::default().to_raw())
        .await;
    conn.expect(wire::WorldData::TYPE_ID).await;
    conn.send(&RawMessage::empty(wire::WorldReady::TYPE_ID))
        .await;
    let loaded = conn.expect(wire::WorldLocalPlayerLoaded::TYPE_ID).await;
    let entity = protocol::parse_local_player_loaded(&loaded).unwrap();
    assert_ne!(entity, 0);
    Player {
        glyph,
        as_conn: session.conn,
        world: conn,
        mapdata,
        entity,
        assignment: session.assignment,
    }
}
