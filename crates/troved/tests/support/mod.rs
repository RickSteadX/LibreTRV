//! Shared test support: troved in-process on loopback with OS-assigned ports and arbitrary test
//! keys, and a small protocol client built from trove-frame and trove-codec (not trove-client).
//! The end-to-end tests drive troved with trove-client instead ([`e2e`]).
//!
//! Every value here is obviously fake: tickets are minted with `mint_local_ticket`, emails end
//! in `example.invalid`, and the framing keys are made-up bytes.

#![allow(dead_code)] // every test binary uses a different part

pub mod columns;
pub mod e2e;
pub mod profile;
pub mod store;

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
use trove_codec::generated::p1_103_455 as wire;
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
/// client-silence limit; a test that needs one sets `idle` itself. AS keepalives, map-data pings
/// and world time synchronizations are rare, so that tests which read every message see none; a
/// test of them shortens them.
pub fn timeouts() -> Timeouts {
    Timeouts {
        login: Duration::from_secs(5),
        idle: None,
        dead_peer: Duration::from_secs(60),
        keepalive: Duration::from_secs(20),
        mapdata_first_ping: Duration::from_secs(60),
        mapdata_ping: Duration::from_secs(60),
        world_time_sync: Duration::from_secs(600),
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
    /// The class numbering; troved's default (the exe's class enum) when `None`.
    pub class_numbering: Option<troved::ClassNumbering>,
    /// Local account ids whose `!` chat lines are commands (`admin.chat_accounts`); none by
    /// default. A fresh store gives the first account it allows id 1.
    pub chat_accounts: Vec<i64>,
    /// The mob births `!spawn` copies ([`spawn_templates`]); none by default.
    pub spawn_templates: Option<Arc<troved::SpawnTemplates>>,
    /// Map streaming (`world.map_stream`); off by default. Needs `content` with map columns.
    pub map_stream: Option<troved::MapStreamSettings>,
    /// The captured map columns past the entry's (`world.map_columns`); none by default. Needs
    /// `map_stream`.
    pub map_columns: Option<Arc<troved::CapturedColumns>>,
    /// The store's product books (`world.product_books`); none by default.
    pub product_books: Option<Arc<troved::world::content::ProductBooks>>,
    /// The class templates (`world.class_templates`); none by default.
    pub class_templates: Option<Arc<troved::world::content::ClassTemplates>>,
    /// The blueprints `!stamp` places; none by default.
    pub blueprints: Option<Arc<troved::Blueprints>>,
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
            chat_accounts: Vec::new(),
            spawn_templates: None,
            map_stream: None,
            map_columns: None,
            product_books: None,
            class_templates: None,
            blueprints: None,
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
    chat_accounts: Vec<i64>,
    spawn_templates: Option<Arc<troved::SpawnTemplates>>,
    map_stream: Option<troved::MapStreamSettings>,
    map_columns: Option<Arc<troved::CapturedColumns>>,
    product_books: Option<Arc<troved::world::content::ProductBooks>>,
    class_templates: Option<Arc<troved::world::content::ClassTemplates>>,
    blueprints: Option<Arc<troved::Blueprints>>,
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
                chat_accounts: options.chat_accounts,
                spawn_templates: options.spawn_templates,
                map_stream: options.map_stream,
                map_columns: options.map_columns,
                product_books: options.product_books,
                class_templates: options.class_templates,
                blueprints: options.blueprints,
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
            .chat_accounts(
                settings
                    .chat_accounts
                    .iter()
                    .map(|&id| trove_store::AccountId(id))
                    .collect(),
            )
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
        if let Some(templates) = &settings.spawn_templates {
            builder = builder.spawn_templates(Arc::clone(templates));
        }
        if let Some(stream) = settings.map_stream {
            builder = builder.map_stream(stream);
        }
        if let Some(columns) = &settings.map_columns {
            builder = builder.map_columns(Arc::clone(columns));
        }
        if let Some(books) = &settings.product_books {
            builder = builder.product_books(Arc::clone(books));
        }
        if let Some(templates) = &settings.class_templates {
            builder = builder.class_templates(Arc::clone(templates));
        }
        if let Some(blueprints) = &settings.blueprints {
            builder = builder.blueprints(Arc::clone(blueprints));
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

/// A made-up client constant, the value the real client sends in `AUTH_LOGIN` field 3,
/// `SD_LOGIN_FOLLOWUP` field 2 and `WORLD_LOGIN` field 4.
pub const CLIENT_CONSTANT: u64 = 6_120_472_993_517;

/// `AUTH_LOGIN` as the real client builds it (fields 0 to 4).
pub fn auth_login(glyph: u64, ticket: &LocalTicket) -> RawMessage {
    auth_login_with(glyph, ticket.xml().expose(), ticket.signature().expose())
}

pub fn auth_login_with(glyph: u64, xml: &str, signature: &str) -> RawMessage {
    wire::AuthLogin {
        ticket_xml: Secret::new(xml.to_owned()),
        signature: Secret::new(signature.to_owned()),
        account_id: glyph,
        client_constant: Some(CLIENT_CONSTANT),
        unknown_4: 1,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `AUTH_SESSION_DATA` carrying `inner`.
pub fn session_data(inner: impl Into<wire::AuthSessionDataInner>) -> RawMessage {
    wire::AuthSessionData::wrap(inner).to_raw()
}

/// A chat line as the real client sends it on the AS: `SD_SEND_CHAT` holding `CHAT_MESSAGE {7:
/// text, 9: channel, 10: 1}` (S1).
pub fn chat_line(text: &str) -> RawMessage {
    session_data(wire::SdSendChat {
        chat: wire::ChatMessage {
            text: Secret::new(text.to_owned()),
            channel: "$Channel_Say#-80001".to_owned(),
            unknown_10: Some(true),
            ..wire::ChatMessage::default()
        },
        unknown_fields: Vec::new(),
    })
}

/// Standard base64 with padding, as trovecap writes it.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut word = [0u8; 3];
        word[..chunk.len()].copy_from_slice(chunk);
        let n = u32::from(word[0]) << 16 | u32::from(word[1]) << 8 | u32::from(word[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// `[uleb type][uleb length][body]`.
pub fn component(kind: u64, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    trove_codec::wire::put_varint(&mut out, kind);
    trove_codec::wire::put_varint(&mut out, body.len() as u64);
    out.extend_from_slice(body);
    out
}

/// A made-up override list in the official framing (never captured bytes): a transform, ability
/// slots with one pointer to entity 501, a home block with a yaw, and two components troved leaves
/// alone.
pub fn template_overrides() -> Vec<u8> {
    let mut transform = vec![0x0c, 0x34];
    for value in [1.0f32, 2.0, 3.0] {
        transform.extend(value.to_le_bytes());
    }
    transform.push(0x1e);
    let mut pointer = vec![0x00];
    let path = b"abilities/npc/made_up_swipe";
    trove_codec::wire::put_varint(&mut pointer, path.len() as u64);
    pointer.extend_from_slice(path);
    trove_codec::wire::put_varint(&mut pointer, trove_codec::wire::zigzag_encode(501));
    pointer.extend_from_slice(&[0x71, 0x02, 0x1e]);
    let mut slots = vec![0x3e, 0x04, 0x5e];
    trove_codec::wire::put_varint(&mut slots, pointer.len() as u64);
    slots.extend(pointer);
    slots.extend_from_slice(&[0x08, 0x1e]);
    let mut home = vec![0xfc, 0x01, 0x30, 0x02, 0x04, 0x06, 0xa4, 0x03];
    home.extend(0.5f32.to_le_bytes());
    home.push(0x1e);
    [
        component(0x2E, &transform),
        component(0x16, &slots),
        component(0x56, &home),
        component(0xD4, b"\x13\x1e"),
        component(0x76, b"\x1e\x0bmeleeattack\x1e"),
    ]
    .concat()
}

/// A made-up activation with the four components of the official one.
pub fn template_activation() -> Vec<u8> {
    [
        component(0x58, b"\x00\x12\x1e"),
        component(0x26, b"\x10\x02\x1e"),
        component(0x0E, b"\x08\x1e"),
        component(0x76, b"\x00\x04\x1e"),
    ]
    .concat()
}

/// A made-up `troveps-spawn-templates/1` file holding one template per asset path of `paths`,
/// loaded as troved loads it.
pub fn spawn_templates(paths: &[&str]) -> Arc<troved::SpawnTemplates> {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("mobs.jsonl");
    let mut text = String::from("{\"type\":\"meta\",\"format\":\"troveps-spawn-templates/1\"}\n");
    for path in paths {
        text += &format!(
            "{{\"type\":\"template\",\"asset_path\":\"{path}\",\"world_kind\":10,\
             \"entity\":500,\"abilities\":[501],\"components\":[46,22,86,212,118],\
             \"hostile\":true,\"overrides\":\"{}\",\"activation\":\"{}\"}}\n",
            base64(&template_overrides()),
            base64(&template_activation())
        );
    }
    text += &format!("{{\"type\":\"end\",\"templates\":{}}}\n", paths.len());
    std::fs::write(&file, text).unwrap();
    Arc::new(troved::SpawnTemplates::load(&file).unwrap())
}

/// The login follow-up as the real client sends it: `{0: account, 1: AUTH_RESP2 field 1,
/// 2: the client constant, 4: 1}`.
pub fn login_followup(glyph: u64, followup: u64) -> RawMessage {
    session_data(wire::SdLoginFollowup {
        account_id: Some(glyph),
        followup_token: Some(followup),
        client_constant: Some(CLIENT_CONSTANT),
        unknown_4: Some(true),
        unknown_fields: Vec::new(),
    })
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

pub fn world_login(glyph: u64, token: i64, nonce: i64, ticket: &LocalTicket) -> RawMessage {
    wire::WorldLogin {
        account_id: glyph,
        resp1_token: token,
        unknown_2: 1,
        client_constant: Some(CLIENT_CONSTANT),
        session_nonce: nonce,
        signature: ticket.signature().clone(),
        ticket_xml: ticket.xml().clone(),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

pub fn post_login_ack(glyph: u64, nonce: i64, token: i64) -> RawMessage {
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
    /// Mobs this client was shown ([`expect_mobs`]): what they do while alive (their net events
    /// and entity updates, activations aside) is passed over, as their AI runs on its own clock.
    pub mobs: std::collections::HashSet<u64>,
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
            mobs: std::collections::HashSet::new(),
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

    /// P1's raw pair, as the real client sends its login follow-up: a 16-byte flag-1 lead, then
    /// the message in a flag-0 frame.
    pub async fn send_raw_pair(&mut self, message: &RawMessage) {
        self.feed(OutFrame::empty_lead(Flag::Deflated))
            .await
            .unwrap();
        self.send(message).await;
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

    /// The messages of the next frame that holds any, or the end of the connection, waiting at
    /// most `wait`: for tests of what shares a frame. Messages already read off a frame by
    /// [`Client::read`] come one by one.
    pub async fn read_frame_messages(&mut self, wait: Duration) -> Option<Vec<RawMessage>> {
        if let Some(message) = self.inbox.pop_front() {
            return Some(vec![message]);
        }
        loop {
            let next = tokio::time::timeout(wait, self.framed.next()).await.ok()?;
            match next {
                None | Some(Err(_)) => return None,
                Some(Ok(segment)) => {
                    assert!(segment.anomalies.is_empty(), "{:?}", segment.anomalies);
                    let messages: Vec<RawMessage> = split_messages(segment.payload)
                        .map(|split| split.message.expect("server sent a malformed message"))
                        .collect();
                    if !messages.is_empty() {
                        return Some(messages);
                    }
                }
            }
        }
    }

    /// Reads whatever has already arrived, without waiting; panics when the server closed.
    pub async fn drain(&mut self) -> Vec<RawMessage> {
        let mut seen = Vec::new();
        loop {
            match self.read(Duration::ZERO).await {
                Some(Read::Message(message)) => seen.push(message),
                Some(Read::Closed) => panic!("the server closed the connection"),
                None => return seen,
            }
        }
    }

    /// The next message other than NET_KEEPALIVE; panics on close or timeout.
    pub async fn next(&mut self) -> RawMessage {
        loop {
            match self.read(TIMEOUT).await {
                Some(Read::Message(message)) if message.type_id == wire::NetKeepalive::TYPE_ID => {}
                Some(Read::Message(message)) if self.mob_chatter(&message) => {}
                Some(Read::Message(message)) => return message,
                Some(Read::Closed) => panic!("the server closed the connection"),
                None => panic!("no message within {TIMEOUT:?}"),
            }
        }
    }

    /// Whether `message` is something a shown mob does on its own (see [`Client::mobs`]).
    fn mob_chatter(&self, message: &RawMessage) -> bool {
        let about_mob = || {
            message
                .field(0)
                .and_then(|field| field.value.as_int())
                .and_then(|entity| u64::try_from(entity).ok())
                .is_some_and(|entity| self.mobs.contains(&entity))
        };
        match message.type_id {
            wire::WorldNetEvent::TYPE_ID => about_mob(),
            wire::WorldEntityUpdate::TYPE_ID => {
                about_mob() && protocol::parse_object_activation(message).is_none()
            }
            _ => false,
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
                Some(Read::Message(message)) if self.mob_chatter(&message) => {}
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
    /// `AUTH_RESP2` field 1, which the follow-up echoes.
    pub followup: u64,
    /// `AUTH_RESP2` field 2.
    pub resp2_constant: u64,
    /// The `NET_NM` messages up to and with the world assignment, frame by frame.
    pub notices: Vec<Vec<RawMessage>>,
    pub assignment: WorldAssignment,
}

/// AS handshake with `version`; returns whether the server accepted it (field 0 present).
pub async fn as_handshake(conn: &mut Client, version: &str) -> bool {
    conn.send(&auth_handshake(version)).await;
    let ack = conn.expect(wire::AuthHandshakeAck::TYPE_ID).await;
    ack.field(0).is_some()
}

/// Handshake and login on a new AS connection, then the follow-up and the `NET_NM` messages up
/// to the world assignment. `Err` holds the connection when the server refused the login (closed
/// without answering).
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
    let resp2 = wire::AuthResp2::from_raw(&resp2).unwrap();
    let (followup, resp2_constant) = (
        resp2.followup_token.expect("AUTH_RESP2 field 1"),
        resp2.unknown_2.expect("AUTH_RESP2 field 2"),
    );
    // The official AS sends no NET_NM before the follow-up.
    conn.stays_open(Duration::from_millis(100)).await;
    conn.send_raw_pair(&login_followup(glyph, followup)).await;
    let mut notices = Vec::new();
    let assignment = loop {
        let frame = conn
            .read_frame_messages(TIMEOUT)
            .await
            .expect("the NET_NM messages of the login");
        let assignment = frame.iter().find_map(protocol::parse_world_assignment);
        for message in &frame {
            assert_eq!(message.type_id, wire::NetNm::TYPE_ID, "only NET_NM");
        }
        notices.push(frame);
        if let Some(assignment) = assignment {
            break assignment;
        }
    };
    Ok(AsSession {
        conn,
        resp1,
        followup,
        resp2_constant,
        notices,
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
    nonce: i64,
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
    let pre = conn.expect(wire::WorldPreChallenge::TYPE_ID).await;
    assert_eq!(
        wire::WorldPreChallenge::from_raw(&pre)
            .unwrap()
            .unknown_0
            .as_ref(),
        protocol::PRE_CHALLENGE_FIELD_0
    );
    // The real client answers with the login pair only (S1).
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

/// The map-data connection up to its acknowledgement; `Err` holds the connection when the server
/// closed it at once. The map data follows once the world connection has sent `WORLD_DATA`.
pub async fn mapdata_flow(
    addr: SocketAddr,
    glyph: u64,
    nonce: i64,
    token: i64,
) -> Result<Client, Client> {
    let mut conn = Client::connect(addr).await;
    conn.send(&post_login_ack(glyph, nonce, token)).await;
    match conn.read(TIMEOUT).await {
        Some(Read::Message(message)) => {
            assert_eq!(message.type_id, wire::WorldPostLoginAckAck::TYPE_ID);
            let ack = wire::WorldPostLoginAckAck::from_raw(&message).unwrap();
            assert!(ack.unknown_0, "{{0: 1}}");
            Ok(conn)
        }
        Some(Read::Closed) => Err(conn),
        None => panic!("no answer to WORLD_POST_LOGIN_ACK"),
    }
}

/// Reads another player's arrival: `(entity, position, class)`.
pub async fn expect_arrival(conn: &mut Client) -> (u64, [f32; 3], Option<i64>) {
    let message = conn.expect(wire::WorldPlayerFullData::TYPE_ID).await;
    let shown = protocol::parse_player_full_data(&message).expect("a player");
    (
        shown.entity,
        shown.position.expect("a position"),
        shown.class,
    )
}

/// Reads a system line on the AS connection: its text.
pub async fn expect_system_line(conn: &mut Client) -> String {
    let message = conn.expect(wire::NetNm::TYPE_ID).await;
    protocol::parse_system_line(&message).expect("a system line")
}

/// Reads `count` mob births: `(entity, asset path, position)` each, in order.
pub async fn expect_mobs(conn: &mut Client, count: usize) -> Vec<(u64, String, [f32; 3])> {
    let mut mobs = Vec::new();
    for _ in 0..count {
        let message = conn.expect(wire::WorldSpawnEntity::TYPE_ID).await;
        let mob = protocol::parse_object_spawn(&message).expect("a mob");
        conn.mobs.insert(mob.entity);
        mobs.push((
            mob.entity,
            mob.asset_path.expect("an asset path"),
            mob.position.expect("a position"),
        ));
    }
    mobs
}

/// Reads `count` activation updates: their entities, in order.
pub async fn expect_activations(conn: &mut Client, count: usize) -> Vec<u64> {
    let mut entities = Vec::new();
    for _ in 0..count {
        let message = conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
        entities.push(
            protocol::parse_object_activation(&message)
                .expect("an activation")
                .0,
        );
    }
    entities
}

/// Reads `count` despawned objects: their entities, in order.
pub async fn expect_despawns(conn: &mut Client, count: usize) -> Vec<u64> {
    let mut entities = Vec::new();
    for _ in 0..count {
        let message = conn.expect(wire::WorldEntityPosition::TYPE_ID).await;
        let entity = protocol::parse_object_despawn(&message).expect("an entity");
        conn.mobs.remove(&entity);
        entities.push(entity);
    }
    entities
}

/// Reads another player's class switch: `(entity, class)`.
pub async fn expect_class_update(conn: &mut Client) -> (u64, i64) {
    let message = conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    protocol::parse_class_update(&message).expect("a class update")
}

/// Reads another player's departure: its entity.
pub async fn expect_departure(conn: &mut Client) -> u64 {
    let message = conn.expect(wire::WorldPlayerRemoved::TYPE_ID).await;
    protocol::parse_player_removed(&message).expect("an entity")
}

/// Reads a transform update: `(entity, position, velocity)`.
pub async fn expect_moved(conn: &mut Client) -> (u64, [f32; 3], Option<[f32; 3]>) {
    let message = conn.expect(wire::WorldEntityUpdate::TYPE_ID).await;
    protocol::parse_transform_update(&message).expect("a transform update")
}

/// A server net event: `(actor, name, params)`, the actor checked to travel as a wire-3 varint.
pub fn server_event(message: &RawMessage) -> (u64, String, Vec<troved::world::net_event::Param>) {
    let event = wire::WorldNetEvent::from_raw(message).unwrap();
    assert_eq!(
        message.field(0).unwrap().wire,
        3,
        "the actor as a wire-3 varint"
    );
    let params = troved::world::net_event::parse_params(&event.params.bytes).unwrap();
    (event.entity_id, event.event_name, params)
}

/// Reads the class-switch reply: `PlayInitSound(class)`, `OnClassChangeComplete()`,
/// `OnSubclassChangeComplete(0)`, all on `entity`; returns the class.
pub async fn expect_class_reply(conn: &mut Client, entity: u64) -> i64 {
    use troved::world::net_event::Param;
    let sound = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    let (actor, name, params) = server_event(&sound);
    assert_eq!((actor, name.as_str()), (entity, "PlayInitSound"));
    let [Param::Int(class)] = params[..] else {
        panic!("PlayInitSound params {params:?}");
    };
    let done = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    assert_eq!(
        server_event(&done),
        (entity, "OnClassChangeComplete".to_owned(), vec![])
    );
    let sub = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    assert_eq!(
        server_event(&sub),
        (
            entity,
            "OnSubclassChangeComplete".to_owned(),
            vec![Param::Int(0)]
        )
    );
    class
}

/// `WORLD_NET_EVENT` `SetClass` as the real client sends it: params (int class, uint 0), field
/// 4 = 10.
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

/// `WORLD_NET_EVENT` `MovementUpdate` as the real client sends it: position, a fixed velocity,
/// the client's clock `time` and the interval since the last one; field 4 = 28.
pub fn movement_update(actor: u64, at: [f32; 3], time: f64) -> RawMessage {
    movement_update_with(actor, at, [0.5, 0.0, -0.5], time)
}

/// [`movement_update`] with a velocity of the caller's.
pub fn movement_update_with(actor: u64, at: [f32; 3], velocity: [f32; 3], time: f64) -> RawMessage {
    let update = troved::world::net_event::MovementUpdate {
        position: at,
        velocity,
        time,
        interval: 0.205,
    };
    wire::WorldNetEvent {
        entity_id: actor,
        params: trove_codec::Blob::new(
            "NetEventParams",
            troved::world::net_event::movement_update_params(&update),
        ),
        event_name: troved::world::net_event::MOVEMENT_UPDATE.to_owned(),
        event_constant: Some(troved::world::net_event::MOVEMENT_CONSTANT),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// Reads the `Confirm` of a `MovementUpdate`: its time.
pub async fn expect_confirm(conn: &mut Client, entity: u64) -> f64 {
    use troved::world::net_event::Param;
    let message = conn.expect(wire::WorldNetEvent::TYPE_ID).await;
    let (actor, name, params) = server_event(&message);
    assert_eq!((actor, name.as_str()), (entity, "Confirm"));
    let [Param::F64(time)] = params[..] else {
        panic!("Confirm params {params:?}");
    };
    time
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

/// Logs `glyph` in and walks it into the hub, as the real client did in S1.
pub async fn enter(harness: &Harness, glyph: u64, email: &str, nonce: i64) -> Player {
    let session = as_login(harness, glyph, email)
        .await
        .unwrap_or_else(|_| panic!("login refused"));
    let addr = SocketAddr::from(([127, 0, 0, 1], session.assignment.port));
    let world = world_login_flow(addr, glyph, email, session.resp1, nonce)
        .await
        .unwrap_or_else(|_| panic!("world login refused"));
    let mut mapdata = mapdata_flow(addr, glyph, nonce, world.login_finished)
        .await
        .unwrap_or_else(|_| panic!("map-data login refused"));
    let mut conn = world.conn;
    conn.send(
        &wire::WorldChannelJoin {
            channel_id: Some(session.assignment.world_id),
            unknown_fields: Vec::new(),
        }
        .to_raw(),
    )
    .await;
    conn.send(
        &wire::WorldChannelJoin2 {
            unknown_0: 192,
            unknown_fields: Vec::new(),
        }
        .to_raw(),
    )
    .await;
    conn.expect(wire::WorldData::TYPE_ID).await;
    // The map data follows WORLD_DATA, and WORLD_READY the map data, as in S1.
    mapdata.expect(wire::WorldMapData::TYPE_ID).await;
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
