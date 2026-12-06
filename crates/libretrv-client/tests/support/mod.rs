//! A scripted fake server for the integration tests.
//!
//! It plays the server side of the conversation as the official server did in the S1 capture
//! (docs/research/s2b-s7a-login-anatomy.md sections 1 to 5, docs/research/s1-gameplay-messages.md
//! sections 3 to 5), built from `libretrv-frame` (`Role::Server`) and the generated messages of
//! `libretrv-codec`'s `exe-103-457` set: the AS sends flag-0 frames only, the `NET_NM` sequence comes
//! after the client's follow-up, world and map data send flag-1 frames except `WORLD_MAP_DATA` and
//! `WORLD_PLAYER_FULL_DATA`, and there is no keepalive on world or map data. It never sends
//! `WORLD_XC_CHALLENGE` except where a test checks that the client refuses one. It listens on
//! 127.0.0.1 port 0 only and uses arbitrary test keys, never the game's. Every value is fake. Each
//! step is a small async function, so a test can follow the standard script and deviate wherever
//! its case needs to.
//!
//! The server side checks what it receives as it goes (frames, flags, fields) and panics with a
//! description when the client deviates; the test then fails when it joins the server task.
// Each test binary uses its own subset of this shared module.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures::{SinkExt, StreamExt};
use libretrv_client::choices::{self, msgs};
use libretrv_client::{
    ClientConfig, FramingKeys, NetEvent, NetParam, TestIdentity, Timeouts, Vec3,
};
use libretrv_codec::{GlyphTicket, Message, RawField, RawMessage, RawValue, split_messages_hinted};
use libretrv_frame::{Flag, FrameCodec, FrameError, OutFrame, Role};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio_util::codec::{Encoder, Framed};

/// Account id used by the tests (an obviously fake value).
pub const ACCOUNT: u64 = 12_345_678;
/// The world id the fake AS assigns: negative, as the official ones.
pub const WORLD_ID: i64 = -123;
/// The world kind of the hub (login §3.1).
pub const HUB_KIND: u32 = 10;
/// Entity id the fake world hands out.
pub const ENTITY: u64 = 4242;
/// Where the fake world puts the player (the official hub spawn, game §3.4).
pub const SPAWN: Vec3 = Vec3::new(63.5, 85.0, 64.5);
/// `AUTH_RESP1` token.
pub const RESP1_TOKEN: u64 = 777_000_111;
/// `AUTH_RESP2` field 1, which the follow-up carries back.
pub const FOLLOWUP_TOKEN: u64 = 55_000_123;
/// `AUTH_RESP2` field 2, echoed nowhere.
pub const RESP2_OTHER: u64 = 66_000_456;
/// `WORLD_LOGIN_FINISHED` token.
pub const LOGIN_TOKEN: u64 = 99_000_001;
/// `NET_NM` field 0: one value per AS connection.
pub const NM_SESSION: u64 = 31_337;
/// The cluster name of `NM_RECV_LOGIN`.
pub const CLUSTER: &str = "cluster-test";
/// The 20 constant bytes of `WORLD_PRE_CHALLENGE` field 0, identical in all three logins of S1
/// and game-generic (login §5).
pub const PRE_CHALLENGE: [u8; 20] = [
    0x3e, 0x50, 0x00, 0x04, 0x00, 0x14, 0x02, 0x24, 0x0a, 0x34, 0x12, 0x44, 0x14, 0x08, 0xbe, 0x01,
    0x00, 0x00, 0x08, 0x1e,
];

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
    let mut config = ClientConfig::new(TestIdentity::new(ACCOUNT).expect("identity"), VERSION);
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
            for split in split_messages_hinted(segment.payload.clone(), &msgs::HINTS) {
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

    /// The next message, which must be `AUTH_SESSION_DATA` with an inner message the envelope
    /// knows; returns the inner message.
    pub async fn expect_session_data(&mut self) -> msgs::AuthSessionDataInner {
        let got = self.expect(msgs::AuthSessionData::TYPE_ID).await;
        msgs::AuthSessionData::from_raw(&got.raw)
            .expect("server: typed session data")
            .inner()
            .expect("server: the session-data inner decodes")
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

    /// Sends one message in one compressed frame, as the official world and map-data
    /// connections send nearly everything.
    pub async fn send_deflated(&mut self, raw: &RawMessage) {
        self.send_frame(Flag::Deflated, std::slice::from_ref(raw))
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

/// The version string [`config`] sends in its handshakes.
pub const VERSION: &str = "STABLE-103-455";

/// The fake AS and world listeners.
pub struct FakeServer {
    as_listener: TcpListener,
    world_listener: TcpListener,
    keys: FramingKeys,
    /// The version its AS handshake expects ([`VERSION`] unless [`FakeServer::expecting`]).
    version: String,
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
            version: VERSION.to_owned(),
        }
    }

    /// The same, its AS handshake expecting `version` (an install's profile's).
    pub fn expecting(self, version: &str) -> Self {
        Self {
            version: version.to_owned(),
            ..self
        }
    }

    /// Binds both listeners on `addr` (`[::1]:0` for the IPv6 test), or `None` when that fails.
    pub async fn bind_on(addr: &str, keys: FramingKeys) -> Option<Self> {
        Some(Self {
            as_listener: TcpListener::bind(addr).await.ok()?,
            world_listener: TcpListener::bind(addr).await.ok()?,
            keys,
            version: VERSION.to_owned(),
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
    libretrv_client::type_name(type_id).map_or_else(|| format!("0x{type_id:08X}"), str::to_owned)
}

/// A message with these fields.
pub fn raw(type_id: u32, fields: Vec<RawField>) -> RawMessage {
    RawMessage { type_id, fields }
}

// Server messages in their observed forms

/// An accepting handshake ack, `{0: 1}` as wire 1 (login §2.1, §5).
pub fn ack(type_id: u32) -> RawMessage {
    raw(type_id, vec![RawField::new(0, RawValue::One)])
}

/// `AUTH_RESP1 {0: token}`.
pub fn resp1() -> RawMessage {
    raw(
        msgs::AuthResp1::TYPE_ID,
        vec![RawField::uint(0, RESP1_TOKEN)],
    )
}

/// `AUTH_RESP2 {1: follow-up token, 2: another value}` (login §2.3).
pub fn resp2() -> RawMessage {
    msgs::AuthResp2 {
        followup_token: Some(FOLLOWUP_TOKEN),
        unknown_2: Some(RESP2_OTHER),
        ..Default::default()
    }
    .to_raw()
}

/// `NET_NM {0: the AS session's number, 1: inner body, 2: inner type}` (login §2.4).
pub fn nm(inner: impl Into<msgs::NetNmInner>) -> RawMessage {
    let mut envelope = msgs::NetNm::wrap(inner);
    envelope.unknown_0 = Some(NM_SESSION);
    envelope.to_raw()
}

/// `NM_WORLD_INFO {1: address, 2: world id, 3: "*", 4: 10, 6: -1, 7: 32}` (login §3.1).
pub fn world_info(address: &str) -> RawMessage {
    world_info_for(address, Some(WORLD_ID))
}

/// [`world_info`] with a chosen world id.
pub fn world_info_for(address: &str, world_id: Option<i64>) -> RawMessage {
    nm(msgs::NmWorldInfo {
        address: address.to_owned(),
        world_id,
        unknown_3: "*".to_owned(),
        world_kind: Some(HUB_KIND),
        unknown_6: Some(-1),
        unknown_7: Some(32),
        ..Default::default()
    })
}

/// The world assignment of `server`, its world listener as an IP literal.
pub fn assign(server: &FakeServer) -> RawMessage {
    world_info(&server.world_addr().to_string())
}

/// `NET_NM` `CHANNEL_JOIN {0: instance, 1: class key}`.
pub fn channel_joined(instance: &str, class: &str) -> RawMessage {
    nm(msgs::ChannelJoin {
        channel_name: instance.to_owned(),
        channel_class: Some(class.to_owned()),
        ..Default::default()
    })
}

/// The world's chat channel of [`WORLD_ID`].
pub fn world_channel() -> String {
    format!("$Channel_World#{WORLD_ID}")
}

/// The say channel of [`WORLD_ID`].
pub fn say_channel() -> String {
    format!("$Channel_Say#{WORLD_ID}")
}

/// A system chat line, as the one each login gets (login §2.5).
pub fn system_line() -> RawMessage {
    nm(msgs::ChatMessage {
        line_kind: Some(-65536),
        sender_name: None,
        unknown_4: None,
        text: "$LS_MarkedOnline".into(),
        channel: "#INFO".to_owned(),
        unknown_10: None,
        ..Default::default()
    })
}

/// A social list of one fake entry: a wire-31 list of wire-23 structs (game §8.2).
pub fn social_list() -> RawMessage {
    nm(msgs::NmSocialList {
        entries: vec![msgs::SocialEntry {
            name: "player2".into(),
            id: Some(5),
            unknown_7: Some(1),
            unknown_8: Some(6),
            ..Default::default()
        }],
        unknown_fields: Vec::new(),
    })
}

/// A `NET_KEEPALIVE`, empty.
pub fn keepalive() -> RawMessage {
    raw(msgs::NetKeepalive::TYPE_ID, vec![])
}

/// A map-data ping: empty first, then `{0: f64}` (capture §4.2).
pub fn mapdata_ping(seconds: Option<f64>) -> RawMessage {
    raw(
        msgs::MapdataPing::TYPE_ID,
        seconds.map(|s| RawField::f64(0, s)).into_iter().collect(),
    )
}

/// The constant `WORLD_PRE_CHALLENGE`.
pub fn pre_challenge() -> RawMessage {
    msgs::WorldPreChallenge {
        unknown_0: Bytes::from_static(&PRE_CHALLENGE),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// `WORLD_LOGIN_FINISHED {1: token}`, the official success form, without a status field.
pub fn login_finished() -> RawMessage {
    raw(
        msgs::WorldLoginFinished::TYPE_ID,
        vec![RawField::uint(1, LOGIN_TOKEN)],
    )
}

/// `WORLD_DATA {0: world id, 1: a world object}`; the object is a fake one.
pub fn world_data() -> RawMessage {
    msgs::WorldData {
        world_id: Some(WORLD_ID),
        world: Bytes::from_static(&[0x00, 0x1e]),
        ..Default::default()
    }
    .to_raw()
}

/// One `WORLD_MAP_DATA {0: x, 1: z, 2: column}` with an empty zlib stream as its column.
pub fn map_column(x: i32, z: i32) -> RawMessage {
    msgs::WorldMapData {
        x: (x != 0).then_some(x),
        z: (z != 0).then_some(z),
        column: Bytes::from_static(&[0x78, 0x01, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]),
        overrides: None,
        entry_column: None,
        unknown_5: None,
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// A transform component (0x2E): position, velocity and rotation (game §3.2).
pub fn transform_component(position: Vec3, velocity: Vec3) -> Vec<u8> {
    let mut body = vec![0x0c, 0x34];
    body.extend(position.to_le_bytes());
    body.extend([0x1c, 0x34]);
    body.extend(velocity.to_le_bytes());
    body.extend([0x6c, 0x44]);
    for value in [0.0f32, 0.0, 0.0, 1.0] {
        body.extend(value.to_le_bytes());
    }
    body.push(0x1e);
    component(0x2e, &body)
}

/// A class component (0x14) carrying only the active class in field 2 (game §12.3).
pub fn class_component(class: i64) -> Vec<u8> {
    let mut body = vec![0x22];
    libretrv_codec::wire::put_varint(&mut body, libretrv_codec::wire::zigzag_encode(class));
    body.push(0x1e);
    component(0x14, &body)
}

fn component(kind: u64, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    libretrv_codec::wire::put_varint(&mut out, kind);
    libretrv_codec::wire::put_varint(&mut out, body.len() as u64);
    out.extend(body);
    out
}

/// An entity container `[0x00][zigzag id][length][components]` with a transform at `position`
/// (game §12.2): the layout of `WORLD_LOCAL_PLAYER_LOADED` field 2.
pub fn entity_blob(entity: u64, position: Vec3) -> Vec<u8> {
    let components = transform_component(position, Vec3::default());
    let mut out = vec![0x00];
    libretrv_codec::wire::put_varint(
        &mut out,
        libretrv_codec::wire::zigzag_encode(i64::try_from(entity).expect("small id")),
    );
    libretrv_codec::wire::put_varint(&mut out, components.len() as u64);
    out.extend(components);
    out
}

/// `WORLD_LOCAL_PLAYER_LOADED {0: entity (wire 3), 2: the entity at [`SPAWN`]}`.
pub fn local_player_loaded(entity: u64) -> RawMessage {
    msgs::WorldLocalPlayerLoaded {
        entity_id: entity,
        own_entity: Some(libretrv_codec::Blob::new(
            "ReflectionBody",
            entity_blob(entity, SPAWN),
        )),
        ..Default::default()
    }
    .to_raw()
}

/// The frame that ends the world entry in S1: the permission state, two world services and the
/// local player, in that order (login §4.1 step 19).
pub fn entry_frame(entity: u64) -> Vec<RawMessage> {
    vec![
        msgs::WorldPermissionState {
            account_id: Some(ACCOUNT),
            unknown_1: Some(3),
            unknown_2: Some(3),
            unknown_3: Some(3),
            unknown_fields: Vec::new(),
        }
        .to_raw(),
        msgs::WorldServiceState {
            entity_id: Some(9),
            entity: Bytes::from_static(&[0x36, 0x12, 0x00]),
            service_name: Some("exampleservice".to_owned()),
            unknown_fields: Vec::new(),
        }
        .to_raw(),
        msgs::WorldServiceState {
            entity_id: Some(10),
            entity: Bytes::from_static(&[0x36, 0x14, 0x00]),
            service_name: Some("otherservice".to_owned()),
            unknown_fields: Vec::new(),
        }
        .to_raw(),
        local_player_loaded(entity),
    ]
}

/// `WORLD_ENTITY_UPDATE {0: entity, 1: components}`.
pub fn entity_update(entity: u64, components: Vec<u8>) -> RawMessage {
    msgs::WorldEntityUpdate {
        entity_or_container_id: i64::try_from(entity).expect("entity ids fit an i64"),
        state: Bytes::from(components),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// Another entity's transform, as the official server moves others (game §3.2).
pub fn moved(entity: u64, position: Vec3, velocity: Vec3) -> RawMessage {
    entity_update(entity, transform_component(position, velocity))
}

/// `data` as an unfinished zlib stream: header `78 01`, stored deflate blocks, the empty block of
/// a sync flush, no end. Any inflater reads it; the official server's blocks are compressed.
pub fn zlib_unfinished(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut stored = |chunk: &[u8]| {
        let len = u16::try_from(chunk.len()).expect("a stored block");
        out.push(0x00);
        out.extend(len.to_le_bytes());
        out.extend((!len).to_le_bytes());
        out.extend(chunk);
    };
    for chunk in data.chunks(usize::from(u16::MAX)) {
        stored(chunk);
    }
    stored(&[]);
    out
}

/// `WORLD_PLAYER_FULL_DATA {0: entity, 1: zlib state}`: another player at `position`, its state
/// an entity holding only its transform (game §5, §12.1).
pub fn player_full_data(entity: u64, position: Vec3) -> RawMessage {
    msgs::WorldPlayerFullData {
        entity_id: Some(entity),
        state: libretrv_codec::Blob::new(
            "ZlibReflectionBody",
            zlib_unfinished(&entity_blob(entity, position)),
        ),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// The server's three replies to a `SetClass` on `entity` (game §4.3).
pub fn class_replies(entity: u64, class: i64) -> Vec<RawMessage> {
    let reply = |name: &str, params| {
        choices::net_event(
            entity,
            &NetEvent {
                name: name.to_owned(),
                params,
                constant: Some(choices::SET_CLASS_CONSTANT),
            },
        )
    };
    vec![
        reply(choices::PLAY_INIT_SOUND, vec![NetParam::Int(class)]),
        reply(choices::ON_CLASS_CHANGE_COMPLETE, vec![]),
        reply(
            choices::ON_SUBCLASS_CHANGE_COMPLETE,
            vec![NetParam::Int(-1)],
        ),
    ]
}

// The standard script

/// What the server saw during the AS login.
pub struct AsSeen {
    /// The decoded `AUTH_LOGIN` (account id and ticket).
    pub login: msgs::AuthLogin,
    /// The frames that carried `AUTH_LOGIN` (lead and compressed frame).
    pub login_frames: Vec<FrameSeen>,
    /// The follow-up.
    pub followup: msgs::SdLoginFollowup,
    /// The frames that carried the follow-up.
    pub followup_frames: Vec<FrameSeen>,
    /// The language the client announced.
    pub language: String,
    /// The global channel the client asked for.
    pub global_channel: String,
}

/// Server side of the AS handshake: expects `AUTH_HANDSHAKE` (version [`VERSION`]) and accepts
/// it.
pub async fn as_handshake(conn: &mut ServerConn) {
    as_handshake_of(conn, VERSION).await;
}

/// [`as_handshake`] expecting `version`.
pub async fn as_handshake_of(conn: &mut ServerConn, version: &str) {
    let hs = conn.expect(msgs::AuthHandshake::TYPE_ID).await;
    let typed = msgs::AuthHandshake::from_raw(&hs.raw).expect("typed handshake");
    assert_eq!(typed.version, version);
    assert_eq!((typed.unknown_1.as_str(), typed.unknown_2), ("1", 1));
    assert_eq!(hs.flag, Flag::Plain);
    conn.send(&ack(msgs::AuthHandshakeAck::TYPE_ID)).await;
}

/// Server side of the AS login up to the world assignment, in the order of login §1.1:
/// `AUTH_LOGIN`, `AUTH_RESP1`, `AUTH_RESP2`, the follow-up, three `NET_NM`, the presence and the
/// language, `NM_USERNAME` and its ack, the global channel request, the account id, then one frame
/// with the world and say channels, `assignment` and a system chat line, then the social list and
/// the confirmation of the global channel.
pub async fn as_login(conn: &mut ServerConn, assignment: &RawMessage) -> AsSeen {
    let login = conn.expect(msgs::AuthLogin::TYPE_ID).await;
    let login_frames = conn.last_frames(2);
    let typed = msgs::AuthLogin::from_raw(&login.raw).expect("typed login");
    conn.send(&resp1()).await;
    conn.send(&resp2()).await;
    let msgs::AuthSessionDataInner::SdLoginFollowup(followup) = conn.expect_session_data().await
    else {
        panic!("server: expected SD_LOGIN_FOLLOWUP");
    };
    let followup_frames = conn.last_frames(2);
    conn.send_frame(
        Flag::Plain,
        &[
            nm(msgs::NmRequestName {
                unknown_0: Some(3),
                unknown_fields: Vec::new(),
            }),
            nm(msgs::NmLoginQueue {
                unknown_0: Some(1),
                unknown_2: Some(-1),
                ..Default::default()
            }),
            nm(msgs::NmRecvLogin {
                cluster_name: CLUSTER.to_owned(),
                ..Default::default()
            }),
        ],
    )
    .await;
    let msgs::AuthSessionDataInner::SdSetPresence(presence) = conn.expect_session_data().await
    else {
        panic!("server: expected SD_SET_PRESENCE");
    };
    assert_eq!(presence.unknown_0, Some(true));
    let msgs::AuthSessionDataInner::SdSetLanguage(language) = conn.expect_session_data().await
    else {
        panic!("server: expected SD_SET_LANGUAGE");
    };
    conn.send_frame(
        Flag::Plain,
        &[
            nm(msgs::NmUsername {
                name: "player1".into(),
                unknown_1: Some(77),
                ..Default::default()
            }),
            nm(msgs::NmAck {
                ..Default::default()
            }),
        ],
    )
    .await;
    let msgs::AuthSessionDataInner::ChannelJoin(global) = conn.expect_session_data().await else {
        panic!("server: expected the global CHANNEL_JOIN");
    };
    conn.send(&nm(msgs::NmAccountId {
        account_id: Some(ACCOUNT),
        unknown_fields: Vec::new(),
    }))
    .await;
    conn.send_frame(
        Flag::Plain,
        &[
            channel_joined(&world_channel(), "$Channel_World"),
            channel_joined(&say_channel(), "$Channel_Say"),
            assignment.clone(),
            system_line(),
        ],
    )
    .await;
    conn.send(&social_list()).await;
    conn.send(&channel_joined(&global.channel_name, "$Channel_Global"))
        .await;
    AsSeen {
        login: typed,
        login_frames,
        followup,
        followup_frames,
        language: language.language,
        global_channel: global.channel_name,
    }
}

/// Server side of the world handshake; the ack goes in a flag-1 frame, as the official one.
pub async fn world_handshake(conn: &mut ServerConn) -> msgs::WorldHandshake {
    let hs = conn.expect(msgs::WorldHandshake::TYPE_ID).await;
    let typed = msgs::WorldHandshake::from_raw(&hs.raw).expect("typed world handshake");
    conn.send_deflated(&ack(msgs::WorldHandshakeAck::TYPE_ID))
        .await;
    conn.expect(msgs::WorldHandshakeDone::TYPE_ID).await;
    typed
}

/// What the server saw during the world login.
pub struct WorldLoginSeen {
    /// The decoded `WORLD_LOGIN`.
    pub login: msgs::WorldLogin,
    /// The frames that carried it (lead and compressed frame).
    pub frames: Vec<FrameSeen>,
}

/// Server side of the world login: sends `WORLD_PRE_CHALLENGE` and expects `WORLD_LOGIN`. Does not
/// answer it.
pub async fn world_login_request(conn: &mut ServerConn) -> WorldLoginSeen {
    conn.send_deflated(&pre_challenge()).await;
    let login = conn.expect(msgs::WorldLogin::TYPE_ID).await;
    let frames = conn.last_frames(2);
    WorldLoginSeen {
        login: msgs::WorldLogin::from_raw(&login.raw).expect("typed world login"),
        frames,
    }
}

/// Server side of the map-data handshake: expects `WORLD_POST_LOGIN_ACK`, sends the ack-ack
/// `{0: 1}` in a flag-1 frame.
pub async fn mapdata_ack(conn: &mut ServerConn) -> msgs::WorldPostLoginAck {
    let ack = conn.expect(msgs::WorldPostLoginAck::TYPE_ID).await;
    let typed = msgs::WorldPostLoginAck::from_raw(&ack.raw).expect("typed post-login ack");
    conn.send_deflated(
        &msgs::WorldPostLoginAckAck {
            unknown_0: true,
            unknown_fields: Vec::new(),
        }
        .to_raw(),
    )
    .await;
    typed
}

/// Server side of the channel joins; returns the joined channel.
pub async fn joins(world: &mut ServerConn) -> msgs::WorldChannelJoin {
    let join = world.expect(msgs::WorldChannelJoin::TYPE_ID).await;
    let typed = msgs::WorldChannelJoin::from_raw(&join.raw).expect("typed join");
    let draw = world.expect(msgs::WorldChannelJoin2::TYPE_ID).await;
    assert_eq!(
        msgs::WorldChannelJoin2::from_raw(&draw.raw)
            .expect("typed draw distance")
            .draw_distance,
        192
    );
    typed
}

/// Server side of the world entry after the joins: `WORLD_DATA` (flag 1), a batch of map columns
/// (flag 0), `WORLD_READY` from the client, then the entry frame with the local player (flag 1).
pub async fn world_entry(world: &mut ServerConn, mapdata: &mut ServerConn) {
    world.send_deflated(&world_data()).await;
    mapdata
        .send_frame(
            Flag::Plain,
            &[
                map_column(0, 0),
                map_column(16, 0),
                map_column(0, -16),
                map_column(16, -16),
            ],
        )
        .await;
    world.expect(msgs::WorldReady::TYPE_ID).await;
    world.send_frame(Flag::Deflated, &entry_frame(ENTITY)).await;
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

/// Plays the whole standard login and returns the open connections.
pub async fn serve_login(server: &FakeServer) -> LoggedIn {
    serve_login_with(server, &assign(server)).await
}

/// [`serve_login`] with a chosen world assignment.
pub async fn serve_login_with(server: &FakeServer, assignment: &RawMessage) -> LoggedIn {
    let mut as_conn = server.accept_as().await;
    as_handshake_of(&mut as_conn, &server.version).await;
    let as_seen = as_login(&mut as_conn, assignment).await;
    let mut world = server.accept_world().await;
    let world_hs = world_handshake(&mut world).await;
    let world_login = world_login_request(&mut world).await;
    world.send_deflated(&login_finished()).await;
    let mut mapdata = server.accept_world().await;
    let post_login_ack = mapdata_ack(&mut mapdata).await;
    let channel_join = joins(&mut world).await;
    world_entry(&mut world, &mut mapdata).await;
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

/// Checks that the ticket in `login` is a minted one for the test account.
pub fn assert_minted_ticket(xml: &str) {
    let identity = GlyphTicket::parse(xml).expect("ticket parses");
    assert_eq!(identity.account_id, ACCOUNT);
    assert!(identity.email.expose().ends_with("@example.invalid"));
}
