//! End-to-end support: trove-client sessions against the [`Harness`], and a [`Tap`] that sits
//! between a client and troved.
//!
//! The tap terminates the frame layer on both sides with the test keys (it is a test of our own
//! pair, so it knows them), records every frame and message of the AS, world and map-data
//! connections, and passes them on, re-sealed for the other side. It rewrites the world
//! assignment so that the world and map-data connections come through it too, and a test may
//! rewrite any other message: an unmodified client only ever presents the tokens troved gave
//! it, so a wrong token has to be made on the way. Everything listens and connects on
//! 127.0.0.1 only.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::AbortHandle;
use tokio_util::codec::Framed;
use trove_client::{
    ClientConfig, ClientError, KeepalivePolicy, Session, Stage, TestIdentity,
    Timeouts as ClientTimeouts,
};
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_codec::{RawMessage, split_messages_hinted};
use trove_frame::{Flag, FrameCodec, OutFrame, Role};
use troved::protocol;

use super::{Harness, TIMEOUT, VERSION, keys};

// ---------------------------------------------------------------------------------------------
// trove-client sessions
// ---------------------------------------------------------------------------------------------

/// A client configuration for `glyph` with test timeouts.
pub fn client_config(glyph: u64) -> ClientConfig {
    config_for(TestIdentity::new(glyph).expect("a test identity"))
}

/// A client configuration for `identity` with test timeouts.
pub fn config_for(identity: TestIdentity) -> ClientConfig {
    let mut config = ClientConfig::new(identity, VERSION);
    config.timeouts = ClientTimeouts::uniform(Duration::from_secs(5));
    config.timeouts.close = Duration::from_secs(2);
    config
}

/// A session for `glyph` that will log in at `as_addr` (troved's AS, or a tap). No I/O yet.
pub async fn session_at(as_addr: SocketAddr, config: ClientConfig) -> Session {
    let target = trove_client::guard::resolve(&as_addr.to_string(), Duration::from_secs(5))
        .await
        .expect("127.0.0.1 passes the guard");
    Session::new(target, keys(), config).expect("a valid client configuration")
}

/// Logs `glyph` in at the harness's AS until in game.
pub async fn login(harness: &Harness, glyph: u64) -> Session {
    login_with(harness.as_addr(), client_config(glyph)).await
}

/// Logs in with `config` at `as_addr` until in game; panics with the trace on failure.
pub async fn login_with(as_addr: SocketAddr, config: ClientConfig) -> Session {
    let mut session = session_at(as_addr, config).await;
    if let Err(error) = session.login().await {
        panic!(
            "login failed: {error}\ntrace: {}",
            serde_json::to_string_pretty(session.trace()).unwrap_or_default()
        );
    }
    assert!(session.is_in_game());
    assert!(session.own_entity_id().is_some());
    session
}

/// A login of `glyph` at the harness that must fail; returns the error and the stage it
/// stopped in.
pub async fn login_error(harness: &Harness, glyph: u64) -> (ClientError, Stage) {
    login_error_with(harness.as_addr(), client_config(glyph)).await
}

/// A login with `config` at `as_addr` that must fail.
pub async fn login_error_with(as_addr: SocketAddr, config: ClientConfig) -> (ClientError, Stage) {
    let mut session = session_at(as_addr, config).await;
    match session.login().await {
        Ok(_) => panic!(
            "the login was expected to fail but reached {}",
            session.stage()
        ),
        Err(error) => (error, session.stage()),
    }
}

/// Whether `error` is the AS refusing the login (troved closes the AS connection after
/// `AUTH_LOGIN` without a world assignment).
pub fn is_as_refusal(error: &ClientError) -> bool {
    matches!(
        error,
        ClientError::LoginRefused {
            conn: trove_client::Conn::As,
            ..
        }
    )
}

/// A configuration that never answers keepalives, as P1 does.
pub fn silent_config(glyph: u64) -> ClientConfig {
    let mut config = client_config(glyph);
    config.keepalive = KeepalivePolicy::Ignore;
    config
}

/// Polls `session` until `deadline`, answering keepalives; returns every event, and stops
/// early when the session ends.
pub async fn drain_until(
    session: &mut Session,
    deadline: tokio::time::Instant,
) -> Vec<trove_client::Event> {
    let mut events = Vec::new();
    loop {
        match session.poll_event(deadline).await {
            Ok(Some(event)) => events.push(event),
            Ok(None) | Err(ClientError::Ended) => return events,
            Err(error) => panic!("polling failed: {error}"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The tap
// ---------------------------------------------------------------------------------------------

/// Which connection of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Leg {
    /// The AS connection.
    As,
    /// The world (game) connection.
    World,
    /// The map-data connection.
    MapData,
    /// A world-port connection whose first message has not arrived yet.
    WorldPort,
}

/// Which way a frame went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dir {
    /// Client to troved.
    ToServer,
    /// troved to client.
    ToClient,
}

/// One frame the tap passed on, as it arrived (before any rewrite).
#[derive(Debug, Clone)]
pub struct Frame {
    /// Connection number, in accept order (AS and world-port connections share the count).
    pub conn: u32,
    pub leg: Leg,
    pub dir: Dir,
    pub flag: Flag,
    /// The messages, in order; empty for an empty frame (a lead or the pre-challenge reply).
    pub messages: Vec<RawMessage>,
}

/// Rewrites a message on its way; returns it unchanged by default.
pub type Rewrite = Arc<dyn Fn(Leg, Dir, RawMessage) -> RawMessage + Send + Sync>;

/// No rewriting.
pub fn untouched() -> Rewrite {
    Arc::new(|_, _, message| message)
}

/// A recording, rewriting relay between clients and the harness's troved.
pub struct Tap {
    as_addr: SocketAddr,
    record: Arc<Mutex<Vec<Frame>>>,
    tasks: Arc<Mutex<Vec<AbortHandle>>>,
}

impl Drop for Tap {
    fn drop(&mut self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

struct TapShared {
    keys: trove_frame::FramingKeys,
    upstream_as: SocketAddr,
    upstream_world: SocketAddr,
    world_port: u16,
    rewrite: Rewrite,
    record: Arc<Mutex<Vec<Frame>>>,
    tasks: Arc<Mutex<Vec<AbortHandle>>>,
    next_conn: Mutex<u32>,
}

impl Tap {
    /// A tap in front of the harness's AS and hub.
    pub async fn start(harness: &Harness, rewrite: Rewrite) -> Self {
        let as_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let world_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let record = Arc::new(Mutex::new(Vec::new()));
        let tasks = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::new(TapShared {
            keys: keys(),
            upstream_as: harness.as_addr(),
            upstream_world: harness.hub_addr(),
            world_port: world_listener.local_addr().unwrap().port(),
            rewrite,
            record: Arc::clone(&record),
            tasks: Arc::clone(&tasks),
            next_conn: Mutex::new(0),
        });
        let as_addr = as_listener.local_addr().unwrap();
        for (listener, leg) in [(as_listener, Leg::As), (world_listener, Leg::WorldPort)] {
            let shared = Arc::clone(&shared);
            let task = tokio::spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    let shared_conn = Arc::clone(&shared);
                    let task = tokio::spawn(relay(shared_conn, stream, leg));
                    shared.tasks.lock().unwrap().push(task.abort_handle());
                }
            });
            tasks.lock().unwrap().push(task.abort_handle());
        }
        Self {
            as_addr,
            record,
            tasks,
        }
    }

    /// Where clients connect as their AS.
    pub fn as_addr(&self) -> SocketAddr {
        self.as_addr
    }

    /// Every frame so far.
    pub fn frames(&self) -> Vec<Frame> {
        self.record.lock().unwrap().clone()
    }

    /// The messages of one leg and direction, keepalives left out, in order.
    pub fn messages(&self, leg: Leg, dir: Dir) -> Vec<RawMessage> {
        self.frames()
            .into_iter()
            .filter(|frame| frame.leg == leg && frame.dir == dir)
            .flat_map(|frame| frame.messages)
            .filter(|message| message.type_id != wire::NetKeepalive::TYPE_ID)
            .collect()
    }

    /// The first message of `type_id` on `leg` going `dir`.
    pub fn first(&self, leg: Leg, dir: Dir, type_id: u32) -> Option<RawMessage> {
        self.messages(leg, dir)
            .into_iter()
            .find(|message| message.type_id == type_id)
    }

    /// The frames of one leg and direction as `(flag, message names)`, keepalive frames left out.
    pub fn framing(&self, leg: Leg, dir: Dir) -> Vec<(Flag, Vec<String>)> {
        self.frames()
            .into_iter()
            .filter(|frame| frame.leg == leg && frame.dir == dir)
            .filter(|frame| {
                !frame
                    .messages
                    .iter()
                    .any(|message| message.type_id == wire::NetKeepalive::TYPE_ID)
            })
            .map(|frame| {
                let names = frame
                    .messages
                    .iter()
                    .map(|message| type_label(message.type_id))
                    .collect();
                (frame.flag, names)
            })
            .collect()
    }
}

/// `WORLD_READY` and so on; the hex id for a type the schema does not name.
pub fn type_label(type_id: u32) -> String {
    trove_client::type_name(type_id).map_or_else(|| format!("0x{type_id:08X}"), str::to_owned)
}

/// Relays one accepted connection until either side ends it.
async fn relay(shared: Arc<TapShared>, client: TcpStream, leg: Leg) {
    let conn = {
        let mut next = shared.next_conn.lock().unwrap();
        *next += 1;
        *next
    };
    let target = match leg {
        Leg::As => shared.upstream_as,
        _ => shared.upstream_world,
    };
    let Ok(server) = TcpStream::connect(target).await else {
        return;
    };
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);
    // Toward the client the tap is the server, toward troved the client.
    let (mut to_client, mut from_client) =
        Framed::new(client, FrameCodec::new(&shared.keys, Role::Server)).split();
    let (mut to_server, mut from_server) =
        Framed::new(server, FrameCodec::new(&shared.keys, Role::Client)).split();
    let leg = Arc::new(Mutex::new(leg));

    let upstream = {
        let shared = Arc::clone(&shared);
        let leg = Arc::clone(&leg);
        async move {
            while let Some(Ok(segment)) = from_client.next().await {
                let messages = messages_of(segment.payload.clone());
                let current = {
                    let mut leg = leg.lock().unwrap();
                    if *leg == Leg::WorldPort
                        && let Some(first) = messages.first()
                    {
                        *leg = if first.type_id == wire::WorldPostLoginAck::TYPE_ID {
                            Leg::MapData
                        } else {
                            Leg::World
                        };
                    }
                    *leg
                };
                let frame = pass(
                    &shared,
                    conn,
                    current,
                    Dir::ToServer,
                    segment.flag,
                    messages,
                );
                if to_server.send(frame).await.is_err() {
                    break;
                }
            }
            let _ = to_server.close().await;
        }
    };
    let downstream = {
        let shared = Arc::clone(&shared);
        let leg = Arc::clone(&leg);
        async move {
            while let Some(Ok(segment)) = from_server.next().await {
                let messages = messages_of(segment.payload.clone());
                let current = *leg.lock().unwrap();
                let frame = pass(
                    &shared,
                    conn,
                    current,
                    Dir::ToClient,
                    segment.flag,
                    messages,
                );
                if to_client.send(frame).await.is_err() {
                    break;
                }
            }
            let _ = to_client.close().await;
        }
    };
    tokio::join!(upstream, downstream);
}

fn messages_of(payload: Bytes) -> Vec<RawMessage> {
    split_messages_hinted(payload, &wire::HINTS)
        .map(|split| {
            split
                .message
                .expect("the tap only sees well-formed messages")
        })
        .collect()
}

/// Records a frame, rewrites its messages and seals them for the other side with the same
/// flag (an empty frame stays an empty frame of the same flag).
fn pass(
    shared: &TapShared,
    conn: u32,
    leg: Leg,
    dir: Dir,
    flag: Flag,
    messages: Vec<RawMessage>,
) -> OutFrame {
    shared.record.lock().unwrap().push(Frame {
        conn,
        leg,
        dir,
        flag,
        messages: messages.clone(),
    });
    if messages.is_empty() {
        return OutFrame::empty_lead(flag);
    }
    let mut payload = Vec::new();
    for message in messages {
        let message = if leg == Leg::As
            && dir == Dir::ToClient
            && let Some(redirected) = redirect_world_info(&message, shared.world_port)
        {
            // The world and map-data connections come through the tap as well.
            redirected
        } else {
            message
        };
        let message = (shared.rewrite)(leg, dir, message);
        message.encode_into(&mut payload).expect("encodes");
    }
    OutFrame::new(flag, payload)
}

/// A `NET_NM` carrying `NM_WORLD_INFO` with its address pointed at the tap's world port, the
/// other fields kept; `None` for any other message.
fn redirect_world_info(message: &RawMessage, port: u16) -> Option<RawMessage> {
    let nm = wire::NetNm::from_raw(message).ok()?;
    let wire::NetNmInner::NmWorldInfo(mut info) = nm.inner().ok()? else {
        return None;
    };
    info.address = protocol::world_address("127.0.0.1", port);
    Some(protocol::net_nm(nm.unknown_0.unwrap_or(0), info))
}

/// Waits until `check` holds for the tap's record, or panics after [`TIMEOUT`].
pub async fn wait_for_record(tap: &Tap, what: &str, check: impl Fn(&[Frame]) -> bool) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while !check(&tap.frames()) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the tap never saw {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
