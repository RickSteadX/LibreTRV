//! A scripted fake server for the integration tests.
//!
//! It plays the server side of the login as docs/research/p1-message-layer.md describes it
//! (sections 3 and 4), built from `trove-frame` (`Role::Server`) and the generated messages of
//! `trove-codec`. It listens on 127.0.0.1 port 0 only and uses arbitrary test keys, never the
//! game's. Each step is a small async function, so a test can follow the standard script and
//! deviate wherever its failure case needs to.
//!
//! The server side checks what it receives as it goes (frames, flags, fields) and panics with a
//! description when the client deviates; the test then fails when it joins the server task.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures::{SinkExt, StreamExt};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio_util::codec::{Encoder, Framed};
use trove_client::choices::msgs;
use trove_client::{ClientConfig, FramingKeys, TestIdentity, Timeouts};
use trove_codec::{GlyphTicket, Message, RawField, RawMessage, RawValue, split_messages};
use trove_frame::{Flag, FrameCodec, FrameError, OutFrame, Role};

/// Account id used by the tests (an obviously fake value).
pub const ACCOUNT: u64 = 12_345_678;
/// Channel id the fake AS hands out.
pub const CHANNEL: u64 = 123;
/// Entity id the fake world hands out.
pub const ENTITY: u64 = 4242;
/// `AUTH_RESP1` token.
pub const RESP1_TOKEN: u64 = 777_000_111;
/// `WORLD_LOGIN_FINISHED` token.
pub const LOGIN_TOKEN: u64 = 99_000_001;
/// The 10 bytes `AUTH_RESP2` starts with after its header (two encoded fields, fake values).
pub const RESP2_LEAD: [u8; 10] = [0x06, 0x05, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x0b, 0x2a, 0x13];

/// How long one server-side wait may take before the script panics.
pub const SERVER_WAIT: Duration = Duration::from_secs(5);

/// The bytes of [`test_keys`]: arbitrary values, not the game's key or IV.
pub fn test_key_bytes() -> ([u8; 16], [u8; 16]) {
    (
        core::array::from_fn(|i| (i as u8) ^ 0x5c),
        core::array::from_fn(|i| (i as u8).wrapping_mul(13).wrapping_add(7)),
    )
}

/// Arbitrary framing keys for tests (not the game's).
pub fn test_keys() -> FramingKeys {
    let (key, iv) = test_key_bytes();
    FramingKeys::new(key, iv)
}

/// Other arbitrary keys, for "the server speaks with different keys".
pub fn other_keys() -> FramingKeys {
    FramingKeys::new([0x42; 16], [0x24; 16])
}

/// A client configuration for tests: the fake account and generous timeouts.
pub fn config() -> ClientConfig {
    let mut config = ClientConfig::new(
        TestIdentity::new(ACCOUNT).expect("identity"),
        "STABLE-103-455",
    );
    config.timeouts = Timeouts::uniform(Duration::from_secs(5));
    // Most fake connections never close their side; do not wait long for them on close.
    config.timeouts.close = Duration::from_millis(300);
    config
}

/// The same with a short stage timeout, for silence tests.
pub fn quick_config(stage: Duration) -> ClientConfig {
    let mut config = config();
    config.timeouts.stage = stage;
    config
}

/// One frame the server received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSeen {
    /// Its flag.
    pub flag: Flag,
    /// Type ids of its messages; empty for an empty (padding-only) frame.
    pub types: Vec<u32>,
}

/// The first two bytes of the first compressed chunk each connection received (the zlib header).
pub type ZlibHeader = Option<[u8; 2]>;

/// One message the server received.
#[derive(Debug, Clone)]
pub struct Got {
    /// Flag of the frame it came in.
    pub flag: Flag,
    /// The message.
    pub raw: RawMessage,
    /// Its bytes, header included.
    pub bytes: Bytes,
}

/// How a connection ended, seen from the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Clean end of stream (the client sent FIN).
    Eof,
    /// A reset or another socket error.
    Error,
    /// Nothing within the wait.
    Timeout,
}

/// The server's end of one connection.
pub struct ServerConn {
    framed: Framed<TcpStream, FrameCodec>,
    queue: VecDeque<Got>,
    /// Every frame received so far.
    pub frames: Vec<FrameSeen>,
    /// The zlib header of the client's compressed stream on this connection, once seen.
    pub zlib_header: ZlibHeader,
}

impl ServerConn {
    fn new(stream: TcpStream, keys: &FramingKeys) -> Self {
        Self {
            framed: Framed::new(stream, FrameCodec::new(keys, Role::Server)),
            queue: VecDeque::new(),
            frames: Vec::new(),
            zlib_header: None,
        }
    }

    /// The next message, skipping empty frames (they are recorded in `frames`). `None` on end
    /// of stream, error or timeout.
    pub async fn next_message(&mut self, within: Duration) -> Option<Got> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            if let Some(got) = self.queue.pop_front() {
                return Some(got);
            }
            let segment = match tokio::time::timeout_at(deadline, self.framed.next()).await {
                Ok(Some(Ok(segment))) => segment,
                Ok(Some(Err(error))) => panic!("server: client frame did not open: {error}"),
                Ok(None) | Err(_) => return None,
            };
            if self.zlib_header.is_none()
                && let Some(head) = segment.compressed.get(..2)
            {
                self.zlib_header = Some([head[0], head[1]]);
            }
            let mut types = Vec::new();
            for split in split_messages(segment.payload.clone()) {
                let raw = split
                    .message
                    .expect("server: client message is well formed");
                types.push(raw.type_id);
                self.queue.push_back(Got {
                    flag: segment.flag,
                    raw,
                    bytes: split.bytes,
                });
            }
            self.frames.push(FrameSeen {
                flag: segment.flag,
                types,
            });
        }
    }

    /// The next message, which must have type `type_id`.
    pub async fn expect(&mut self, type_id: u32) -> Got {
        let got = self
            .next_message(SERVER_WAIT)
            .await
            .unwrap_or_else(|| panic!("server: no message, expected {}", name(type_id)));
        assert_eq!(
            got.raw.type_id,
            type_id,
            "server: expected {}, got {}",
            name(type_id),
            name(got.raw.type_id)
        );
        got
    }

    /// Asserts that no message arrives within `within`.
    pub async fn expect_nothing(&mut self, within: Duration) {
        if let Some(got) = self.next_message(within).await {
            panic!("server: unexpected {}", name(got.raw.type_id));
        }
    }

    /// The last `n` frames received, oldest first.
    pub fn last_frames(&self, n: usize) -> Vec<FrameSeen> {
        self.frames[self.frames.len().saturating_sub(n)..].to_vec()
    }

    /// Sends one message in one plain frame.
    pub async fn send(&mut self, raw: &RawMessage) {
        self.send_frame(Flag::Plain, std::slice::from_ref(raw))
            .await;
    }

    /// Sends several messages in one frame with `flag`.
    pub async fn send_frame(&mut self, flag: Flag, raws: &[RawMessage]) {
        let mut payload = Vec::new();
        for raw in raws {
            raw.encode_into(&mut payload).expect("server: encodes");
        }
        self.framed
            .send(OutFrame::new(flag, Bytes::from(payload)))
            .await
            .expect("server: send");
    }

    /// Writes raw bytes on the socket, bypassing the frame layer.
    pub async fn send_wire(&mut self, bytes: &[u8]) {
        let stream = self.framed.get_mut();
        stream.write_all(bytes).await.expect("server: write");
        stream.flush().await.expect("server: flush");
    }

    /// Seals frames with this connection's state without sending them (to build corrupt input).
    pub fn seal(&mut self, flag: Flag, payload: &[u8]) -> BytesMut {
        let mut out = BytesMut::new();
        self.framed
            .codec_mut()
            .encode(
                OutFrame::new(flag, Bytes::copy_from_slice(payload)),
                &mut out,
            )
            .expect("server: seals");
        out
    }

    /// Waits for the client to end the connection.
    pub async fn wait_end(&mut self, within: Duration) -> End {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            match tokio::time::timeout_at(deadline, self.framed.next()).await {
                Ok(None) => return End::Eof,
                Ok(Some(Err(FrameError::Io(_)))) => return End::Error,
                Ok(Some(Err(error))) => {
                    panic!("server: bad frame while waiting for the end: {error}")
                }
                Ok(Some(Ok(_))) => {}
                Err(_) => return End::Timeout,
            }
        }
    }

    /// Closes the server's side.
    pub async fn close(mut self) {
        let _ = self.framed.get_mut().shutdown().await;
    }

    /// Drops the connection with a reset (RST) instead of a clean close.
    pub fn reset(self) {
        let _ = self.framed.get_ref().set_zero_linger();
    }
}

/// The fake AS and world listeners.
pub struct FakeServer {
    as_listener: TcpListener,
    world_listener: TcpListener,
    keys: FramingKeys,
}

impl FakeServer {
    /// Binds both listeners on 127.0.0.1, port 0, with [`test_keys`].
    pub async fn bind() -> Self {
        Self::bind_with(test_keys()).await
    }

    /// Binds with chosen keys.
    pub async fn bind_with(keys: FramingKeys) -> Self {
        Self {
            as_listener: TcpListener::bind("127.0.0.1:0").await.expect("bind as"),
            world_listener: TcpListener::bind("127.0.0.1:0").await.expect("bind world"),
            keys,
        }
    }

    /// Binds both listeners on `addr` (`[::1]:0` for the IPv6 test), or `None` when that fails.
    pub async fn bind_on(addr: &str, keys: FramingKeys) -> Option<Self> {
        Some(Self {
            as_listener: TcpListener::bind(addr).await.ok()?,
            world_listener: TcpListener::bind(addr).await.ok()?,
            keys,
        })
    }

    /// The AS address.
    pub fn as_addr(&self) -> SocketAddr {
        self.as_listener.local_addr().expect("as addr")
    }

    /// The world address (world and map-data connections).
    pub fn world_addr(&self) -> SocketAddr {
        self.world_listener.local_addr().expect("world addr")
    }

    /// Accepts the next AS connection.
    pub async fn accept_as(&self) -> ServerConn {
        let (stream, _) = tokio::time::timeout(SERVER_WAIT, self.as_listener.accept())
            .await
            .expect("server: no AS connection")
            .expect("accept");
        ServerConn::new(stream, &self.keys)
    }

    /// Accepts the next world-listener connection (the world connection, then map data).
    pub async fn accept_world(&self) -> ServerConn {
        let (stream, _) = tokio::time::timeout(SERVER_WAIT, self.world_listener.accept())
            .await
            .expect("server: no world-listener connection")
            .expect("accept");
        ServerConn::new(stream, &self.keys)
    }

    /// Whether some connection reaches the world listener within `within`.
    pub async fn world_connection_within(&self, within: Duration) -> bool {
        tokio::time::timeout(within, self.world_listener.accept())
            .await
            .is_ok()
    }
}

/// Type name for messages.
pub fn name(type_id: u32) -> String {
    trove_client::type_name(type_id).map_or_else(|| format!("0x{type_id:08X}"), str::to_owned)
}

/// A message with these fields.
pub fn raw(type_id: u32, fields: Vec<RawField>) -> RawMessage {
    RawMessage { type_id, fields }
}

/// `NET_NM` with an inner body of text fields (an `NM_WORLD_INFO`-style envelope).
pub fn nm_with_texts(texts: &[&str]) -> RawMessage {
    let inner: Vec<RawField> = texts
        .iter()
        .enumerate()
        .map(|(i, t)| RawField::text(i as u32, t))
        .collect();
    raw(
        msgs::NetNm::TYPE_ID,
        vec![
            RawField::nested(1, &inner),
            RawField::new(2, RawValue::Varint(u64::from(msgs::NmWorldInfo::TYPE_ID))),
        ],
    )
}

/// The `NET_NM` that assigns `world` and the test channel.
pub fn nm_assign(world: &str) -> RawMessage {
    let channel = format!("$Channel_World#{CHANNEL}");
    nm_with_texts(&[world, &channel])
}

/// An accepting handshake ack.
pub fn ack(type_id: u32) -> RawMessage {
    raw(type_id, vec![RawField::uint(0, 1)])
}

/// `AUTH_RESP1` with the test token.
pub fn resp1() -> RawMessage {
    raw(
        msgs::AuthResp1::TYPE_ID,
        vec![RawField::uint(0, RESP1_TOKEN)],
    )
}

/// `AUTH_RESP2` whose first 10 body bytes are [`RESP2_LEAD`]: field 0 wire 6 with 5 bytes, field
/// 1 = 42, field 2 = varint, then more.
pub fn resp2() -> RawMessage {
    raw(
        msgs::AuthResp2::TYPE_ID,
        vec![
            RawField::bytes(0, vec![0xaa, 0xbb, 0xcc, 0xdd, 0xee]),
            RawField::new(1, RawValue::Varint(42)),
            RawField::new(2, RawValue::Varint(0x55)),
        ],
    )
}

/// What the server saw during the AS login.
pub struct AsSeen {
    /// The decoded `AUTH_LOGIN` (account id and ticket).
    pub login: msgs::AuthLogin,
    /// The frames that carried `AUTH_LOGIN` (lead and compressed frame).
    pub login_frames: Vec<FrameSeen>,
    /// The follow-up's envelope, if one came.
    pub followup: Option<msgs::AuthSessionData>,
    /// The frames that carried the follow-up.
    pub followup_frames: Vec<FrameSeen>,
}

/// Server side of the AS handshake: expects `AUTH_HANDSHAKE` (version STABLE-103-455) and
/// accepts it.
pub async fn as_handshake(conn: &mut ServerConn) {
    let hs = conn.expect(msgs::AuthHandshake::TYPE_ID).await;
    let typed = msgs::AuthHandshake::from_raw(&hs.raw).expect("typed handshake");
    assert_eq!(typed.version, "STABLE-103-455");
    assert_eq!((typed.unknown_1.as_str(), typed.unknown_2), ("1", 1));
    assert_eq!(hs.flag, Flag::Plain);
    conn.send(&ack(msgs::AuthHandshakeAck::TYPE_ID)).await;
}

/// Server side of the AS login up to the world assignment: expects `AUTH_LOGIN`, sends RESP1 and
/// RESP2, expects the follow-up, sends `nm`.
pub async fn as_login(conn: &mut ServerConn, nm: &RawMessage) -> AsSeen {
    let login = conn.expect(msgs::AuthLogin::TYPE_ID).await;
    let login_frames = conn.last_frames(2);
    let typed = msgs::AuthLogin::from_raw(&login.raw).expect("typed login");
    conn.send(&resp1()).await;
    conn.send(&resp2()).await;
    let followup = conn.expect(msgs::AuthSessionData::TYPE_ID).await;
    let followup_frames = conn.last_frames(2);
    let envelope = msgs::AuthSessionData::from_raw(&followup.raw).expect("typed follow-up");
    conn.send(nm).await;
    AsSeen {
        login: typed,
        login_frames,
        followup: Some(envelope),
        followup_frames,
    }
}

/// Server side of the world handshake.
pub async fn world_handshake(conn: &mut ServerConn) -> msgs::WorldHandshake {
    let hs = conn.expect(msgs::WorldHandshake::TYPE_ID).await;
    let typed = msgs::WorldHandshake::from_raw(&hs.raw).expect("typed world handshake");
    conn.send(&ack(msgs::WorldHandshakeAck::TYPE_ID)).await;
    conn.expect(msgs::WorldHandshakeDone::TYPE_ID).await;
    typed
}

/// What the server saw during the world login.
pub struct WorldLoginSeen {
    /// The decoded `WORLD_LOGIN`.
    pub login: msgs::WorldLogin,
    /// The frames from the pre-challenge reply to the login (empty reply, lead, login).
    pub frames: Vec<FrameSeen>,
}

/// Server side of the world login: sends `WORLD_PRE_CHALLENGE`, expects the empty reply and
/// `WORLD_LOGIN`. Does not answer it.
pub async fn world_login_request(conn: &mut ServerConn) -> WorldLoginSeen {
    conn.send(&raw(msgs::WorldPreChallenge::TYPE_ID, vec![]))
        .await;
    let login = conn.expect(msgs::WorldLogin::TYPE_ID).await;
    let frames = conn.last_frames(3);
    WorldLoginSeen {
        login: msgs::WorldLogin::from_raw(&login.raw).expect("typed world login"),
        frames,
    }
}

/// `WORLD_LOGIN_FINISHED` with a success status and the test token.
pub fn login_finished() -> RawMessage {
    raw(
        msgs::WorldLoginFinished::TYPE_ID,
        vec![
            RawField::bytes(0, vec![1u8, 0]),
            RawField::uint(1, LOGIN_TOKEN),
        ],
    )
}

/// Server side of the map-data handshake: expects `WORLD_POST_LOGIN_ACK`, sends the ack-ack.
pub async fn mapdata_ack(conn: &mut ServerConn) -> msgs::WorldPostLoginAck {
    let ack = conn.expect(msgs::WorldPostLoginAck::TYPE_ID).await;
    let typed = msgs::WorldPostLoginAck::from_raw(&ack.raw).expect("typed post-login ack");
    conn.send(&raw(msgs::WorldPostLoginAckAck::TYPE_ID, vec![]))
        .await;
    typed
}

/// The open connections and observations of a completed login.
pub struct LoggedIn {
    /// AS connection.
    pub as_conn: ServerConn,
    /// World connection.
    pub world: ServerConn,
    /// Map-data connection.
    pub mapdata: ServerConn,
    /// AS observations.
    pub as_seen: AsSeen,
    /// The world handshake.
    pub world_hs: msgs::WorldHandshake,
    /// World-login observations.
    pub world_login: WorldLoginSeen,
    /// The post-login ack.
    pub post_login_ack: msgs::WorldPostLoginAck,
    /// The channel the client joined.
    pub channel_join: msgs::WorldChannelJoin,
}

/// Plays the whole standard login (P1 order, msg §4) and returns the open connections.
pub async fn serve_login(server: &FakeServer) -> LoggedIn {
    serve_login_with(server, &nm_assign(&server.world_addr().to_string())).await
}

/// [`serve_login`] with a chosen world assignment.
pub async fn serve_login_with(server: &FakeServer, nm: &RawMessage) -> LoggedIn {
    let mut as_conn = server.accept_as().await;
    as_handshake(&mut as_conn).await;
    let as_seen = as_login(&mut as_conn, nm).await;
    let mut world = server.accept_world().await;
    let world_hs = world_handshake(&mut world).await;
    let world_login = world_login_request(&mut world).await;
    world.send(&login_finished()).await;
    let mut mapdata = server.accept_world().await;
    let post_login_ack = mapdata_ack(&mut mapdata).await;
    let join = world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
    let channel_join = msgs::WorldChannelJoin::from_raw(&join.raw).expect("typed join");
    let join2 = world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
    assert_eq!(
        msgs::WorldChannelJoin2::from_raw(&join2.raw)
            .expect("typed join2")
            .unknown_0,
        210
    );
    world
        .send(&raw(
            msgs::WorldData::TYPE_ID,
            vec![RawField::bytes(0, vec![7u8; 64])],
        ))
        .await;
    mapdata
        .send(&raw(
            msgs::WorldMapData::TYPE_ID,
            vec![RawField::bytes(0, vec![9u8; 256])],
        ))
        .await;
    world.expect(msgs::WorldReady::TYPE_ID).await;
    world.send(&local_player_loaded(ENTITY)).await;
    LoggedIn {
        as_conn,
        world,
        mapdata,
        as_seen,
        world_hs,
        world_login,
        post_login_ack,
        channel_join,
    }
}

/// `WORLD_LOCAL_PLAYER_LOADED` naming `entity` (wire 3, as the generated type writes it).
pub fn local_player_loaded(entity: u64) -> RawMessage {
    msgs::WorldLocalPlayerLoaded {
        entity_id: entity,
        unknown_fields: vec![],
    }
    .to_raw()
}

/// Checks that the ticket in `login` is a minted one for the test account.
pub fn assert_minted_ticket(xml: &str) {
    let identity = GlyphTicket::parse(xml).expect("ticket parses");
    assert_eq!(identity.account_id, ACCOUNT);
    assert!(identity.email.expose().ends_with("@example.invalid"));
}
