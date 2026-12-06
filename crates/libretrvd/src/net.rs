//! Connection safety and the framed connection every role speaks over.
//!
//! - [`Acl`]: `access.allowed_cidrs`, checked on the peer address of every accepted connection
//!   before a byte is read; IPv4-mapped IPv6 peers (`::ffff:a.b.c.d`) are checked as IPv4.
//! - [`ConnLimiter`]: at most `limits.connections_per_ip` live connections per source address.
//! - [`Conn`]: one TCP connection with its frame-layer state (libretrv-frame, [`Role::Server`]),
//!   split into messages (libretrv-codec). Client-to-server frames get the lower body and inflate
//!   limit `limits.max_client_frame`; server frames keep the frame layer's 16 MiB cap. Until
//!   the connection has logged in ([`Conn::logged_in`]), a frame above `limits.max_login_frame`
//!   closes it unparsed; anomalies are counted, and past `limits.max_anomalies` close it.
//! - Parsing: messages are split and decoded within [`crate::protocol::PRE_AUTH_LIMITS`] until
//!   the connection has logged in and [`crate::protocol::IN_GAME_LIMITS`] afterwards
//!   (libretrv-codec's parse limits: fields per message, nesting depth, messages per frame, each
//!   counted before anything is allocated). A message over the field or nesting limit and the
//!   rest of a frame past the message limit count as anomalies. Before the login so does a
//!   message whose fields do not parse; after it, such a message is skipped and only counted for
//!   the log (`Conn::log_unparsed`): the real client sends messages a codec may not read (S1 showed
//!   a whole type of AS pings, docs/research/s2b-s7a-login-anatomy.md section 3.5), and nothing of
//!   them is kept. Anomalies are logged by kind and offset, never with numbers read from the
//!   payload.
//! - Bytes: every connection counts what its socket took and gave, after deflate, encryption and
//!   framing, into its [`Link`] (`crate::traffic`, `trvctl net`).
//! - Joined frames: [`Conn::queue`] holds the connection's own answers (a `Confirm`, a `Ping`
//!   answer) for its next frame, at most [`JOIN_WINDOW`] later, and [`Conn::send_packed`] joins
//!   messages in frames within the limits of the world host's lanes, as the official server joined
//!   its world messages (OBSERVED: 49 to 347 messages an entry frame, up to 431 in one).
//! - Dead peers: [`tune_socket`] sets `SO_KEEPALIVE` and `TCP_USER_TIMEOUT` on every accepted
//!   socket from `timeouts.dead_peer`. trvd writes on the AS (keepalives every 30 s) and map data
//!   (pings every 0.527 s) at its own cadence, so a peer that vanished (power loss, a dropped
//!   link) leaves that data unacknowledged and the kernel ends the connection after the dead-peer
//!   time; the probes cover a connection trvd has nothing to write on, such as a quiet world
//!   connection. A live client that says nothing acknowledges at the TCP level and stays
//!   connected.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures::{SinkExt, StreamExt};
use ipnet::IpNet;
use libretrv_codec::{Anomaly, FieldsError, ParseLimits, RawMessage, split_messages_hinted_with};
use libretrv_frame::{
    Direction, Flag, FrameConfig, FrameDecoder, FrameEncoder, FrameError, FramingKeys, HEADER_LEN,
    OutFrame, RecvDirection, Segment, SendDirection, Strictness,
};
use socket2::{SockRef, TcpKeepalive};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::Instant;
use tokio_util::codec::{Decoder, FramedRead, FramedWrite};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, trace, warn};
use zeroize::{Zeroize, Zeroizing};

use crate::telemetry::conn::{PEER_CLOSED, PEER_RESET};
use crate::telemetry::{ConnTally, Outcome};
use crate::traffic::{Link, Role, Traffic};
use crate::world::host::{FRAME_BYTES, FRAME_MESSAGES};

/// How long [`Conn::queue`] holds the connection's own answers for its next frame at most: one
/// think, the official server's frame cadence (OBSERVED: one world frame about every 40.7 ms).
pub(crate) const JOIN_WINDOW: Duration = libretrv_world::mobs::TICK;

/// Most messages [`Conn::queue`] holds: more go at once, so that a joined frame stays within the
/// official server's largest (431 messages, OBSERVED) whatever the client sends; ours.
const QUEUED_MAX: usize = 16;

/// The address a peer is checked and counted by: IPv4-mapped IPv6 addresses become IPv4.
#[must_use]
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    ip.to_canonical()
}

/// The source networks allowed to connect; a reload sets them anew (`crate::reload`).
#[derive(Debug)]
pub(crate) struct Acl {
    allowed: std::sync::RwLock<Vec<IpNet>>,
}

impl Acl {
    pub(crate) fn new(allowed: Vec<IpNet>) -> Self {
        Self {
            allowed: std::sync::RwLock::new(allowed),
        }
    }

    /// Whether `peer` (canonicalized) lies in an allowed network.
    pub(crate) fn allows(&self, peer: IpAddr) -> bool {
        let peer = canonical_ip(peer);
        let allowed = self
            .allowed
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        allowed.iter().any(|net| net.contains(&peer))
    }

    /// The networks allowed from now on.
    pub(crate) fn set(&self, allowed: Vec<IpNet>) {
        *self
            .allowed
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = allowed;
    }
}

/// Counts live connections per source address.
#[derive(Clone)]
pub(crate) struct ConnLimiter {
    inner: Arc<LimiterInner>,
}

struct LimiterInner {
    max: u32,
    counts: Mutex<HashMap<IpAddr, u32>>,
}

/// One counted connection; dropping it frees the slot.
pub(crate) struct ConnPermit {
    inner: Arc<LimiterInner>,
    ip: IpAddr,
}

impl ConnLimiter {
    pub(crate) fn new(max: u32) -> Self {
        Self {
            inner: Arc::new(LimiterInner {
                max,
                counts: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// A permit for one more connection from `ip`, or `None` when the address is at its limit.
    pub(crate) fn try_acquire(&self, ip: IpAddr) -> Option<ConnPermit> {
        let ip = canonical_ip(ip);
        let mut counts = lock(&self.inner.counts);
        let count = counts.entry(ip).or_insert(0);
        if *count >= self.inner.max {
            return None;
        }
        *count += 1;
        Some(ConnPermit {
            inner: Arc::clone(&self.inner),
            ip,
        })
    }

    /// Live connections from `ip`.
    #[cfg(test)]
    pub(crate) fn count(&self, ip: IpAddr) -> u32 {
        lock(&self.inner.counts)
            .get(&canonical_ip(ip))
            .copied()
            .unwrap_or(0)
    }
}

impl Drop for ConnPermit {
    fn drop(&mut self) {
        let mut counts = lock(&self.inner.counts);
        if let Some(count) = counts.get_mut(&self.ip) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                counts.remove(&self.ip);
            }
        }
    }
}

impl fmt::Debug for ConnPermit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnPermit").field("ip", &self.ip).finish()
    }
}

/// Fewest seconds between TCP keepalive probes: the kernel counts them in whole seconds.
const MIN_PROBE_SECS: u64 = 1;

/// How many unanswered probes end an idle connection, before `TCP_USER_TIMEOUT` (which overrides
/// the count on Linux) does.
const KEEPALIVE_PROBES: u32 = 3;

/// The kernel's longest keepalive idle time and probe interval, in seconds (Linux
/// `MAX_TCP_KEEPIDLE` and `MAX_TCP_KEEPINTVL`); it refuses a longer one with `EINVAL`.
const MAX_PROBE_SECS: u64 = 32_767;

/// The kernel settings that find a dead peer within `dead_peer` (module docs):
///
/// - `TCP_NODELAY`: small messages (keepalives, movement) go out at once;
/// - `SO_KEEPALIVE`, first probe after half of `dead_peer` without traffic, then every sixth, three
///   probes, each at least a second and at most [`MAX_PROBE_SECS`] apart (the kernel refuses a
///   longer idle time or interval, and `timeouts.dead_peer` may be up to a day);
/// - `TCP_USER_TIMEOUT` = `dead_peer`: data trvd wrote that stays unacknowledged that long ends
///   the connection, and so do unanswered probes.
///
/// Every option is set even when the kernel refuses another, so one refusal never leaves the
/// socket without the rest.
///
/// # Errors
///
/// The first option the kernel refused.
pub(crate) fn tune_socket(stream: &TcpStream, dead_peer: Duration) -> io::Result<()> {
    let socket = SockRef::from(stream);
    let (floor, ceiling) = (
        Duration::from_secs(MIN_PROBE_SECS),
        Duration::from_secs(MAX_PROBE_SECS),
    );
    let keepalive = TcpKeepalive::new()
        .with_time((dead_peer / 2).clamp(floor, ceiling))
        .with_interval((dead_peer / 6).clamp(floor, ceiling))
        .with_retries(KEEPALIVE_PROBES);
    // `set_tcp_keepalive` turns `SO_KEEPALIVE` on before it sets the probe timings.
    [
        socket.set_tcp_nodelay(true),
        socket.set_tcp_user_timeout(Some(dead_peer)),
        socket.set_tcp_keepalive(&keepalive),
    ]
    .into_iter()
    .collect()
}

/// What an anomaly is, by kind and offset only: [`Anomaly`]'s own text quotes numbers read from
/// the payload (a message's length field, its type id), which before a login are bytes of
/// whatever the peer sent.
pub(crate) fn anomaly_kind(anomaly: &Anomaly) -> String {
    match anomaly {
        Anomaly::Overrun { offset, .. } => {
            format!("a message at offset {offset} runs past the end of the frame")
        }
        Anomaly::ZeroTotal { offset } => format!("a message at offset {offset} has length 0"),
        Anomaly::Trailing { offset, len } => {
            format!("{len} byte(s) at offset {offset} do not form a message")
        }
        Anomaly::TooShort { offset, .. } => {
            format!("a message at offset {offset} is too short for a type id")
        }
        Anomaly::Body {
            offset,
            error: FieldsError::TooManyFields { limit },
            ..
        } => format!("a message at offset {offset} holds more than {limit} fields"),
        Anomaly::Body {
            offset,
            error: FieldsError::TooDeep { limit },
            ..
        } => format!("a message at offset {offset} nests deeper than {limit} levels"),
        Anomaly::Body { offset, .. } => {
            format!("the fields of a message at offset {offset} do not parse")
        }
    }
}

/// Locks a mutex, recovering the data if a panicking thread poisoned it (every critical section
/// in trvd leaves its data consistent at each step).
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Settings of every connection's frame layer.
#[derive(Clone)]
pub(crate) struct ConnSettings {
    /// The framing key and IV, which a client patch may change (`crate::reload`).
    pub(crate) keys: crate::reload::Live<FramingKeys>,
    /// Body and inflate limit for client-to-server frames.
    pub(crate) max_client_frame: u32,
    /// Body and payload limit for client-to-server frames until the connection has logged in.
    pub(crate) max_login_frame: u32,
    pub(crate) max_anomalies: u32,
    /// How long a send may wait for the client to take data, from its last progress
    /// ([`crate::server::send_timeout`]).
    pub(crate) send_timeout: Duration,
    /// Where each connection's bytes are counted (`crate::traffic`); `None` counts them nowhere.
    pub(crate) traffic: Option<Arc<Traffic>>,
    /// Cancelled when trvd shuts down: a send waiting for its client gives up then, so that its
    /// connection ends and its player's leave runs within the shutdown's grace.
    pub(crate) shutdown: CancellationToken,
    /// A login step's answer never sent ([`crate::Timeouts::hold_answer`]).
    pub(crate) held_answer: Option<u32>,
}

/// Bytes a login-phase frame body may exceed `limits.max_login_frame` by: its padding (at most
/// 16) and, for a deflated frame of incompressible data, zlib's framing (a few bytes per 64 KiB
/// stored block plus the sync flush). The payload itself is held to the limit exactly.
const LOGIN_BODY_SLACK: u32 = 1024;

/// Why a connection stopped.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ConnError {
    /// The peer closed the connection.
    #[error("the peer closed the connection")]
    Closed,
    /// The frame layer refused a frame (strict mode: fatal) or the socket failed.
    #[error("frame layer: {0}")]
    Frame(#[from] FrameError),
    /// Too many malformed frames or messages.
    #[error("{0} frame or message anomalies, over the limit")]
    Anomalies(u32),
    /// A message could not be encoded.
    #[error("message could not be encoded: {0}")]
    Encode(#[from] libretrv_codec::EncodeError),
    /// Before login, a frame carried more than a login needs (`limits.max_login_frame`).
    #[error("a frame over the {limit}-byte payload limit before login (limits.max_login_frame)")]
    LoginFrameTooLarge {
        /// The limit in force.
        limit: usize,
    },
    /// The client took none of the data for the send timeout: it stopped reading.
    #[error(
        "the client took no data for {} s (timeouts.idle, else timeouts.dead_peer); it stopped \
         reading",
        .0.as_secs_f32()
    )]
    SendTimeout(Duration),
    /// trvd ends the connection for a reason of its own (logged where it arose).
    #[error("{0}")]
    Ended(&'static str),
}

impl ConnError {
    /// Whether this is an ordinary end of the connection rather than a fault.
    pub(crate) fn is_close(&self) -> bool {
        matches!(self, Self::Closed)
            || matches!(self, Self::Frame(FrameError::Io(error)) if matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
            ))
            || matches!(self, Self::Frame(FrameError::Truncated { .. }))
    }

    /// The end as the telemetry counts it (`disconnect`): the client closed or reset the
    /// connection, or what broke it.
    pub(crate) fn reason(&self) -> &'static str {
        use std::io::ErrorKind;
        match self {
            Self::Closed | Self::Frame(FrameError::Truncated { .. }) => PEER_CLOSED,
            Self::Frame(FrameError::Io(error)) => match error.kind() {
                ErrorKind::UnexpectedEof => PEER_CLOSED,
                ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::BrokenPipe => PEER_RESET,
                _ => "io_error",
            },
            Self::Frame(_) => "frame",
            Self::Anomalies(_) => "anomalies",
            Self::Encode(_) => "encode",
            Self::LoginFrameTooLarge { .. } => "login_frame",
            Self::SendTimeout(_) => "send_timeout",
            Self::Ended(_) => "entry_failed",
        }
    }
}

/// A [`FrameDecoder`] that moves each whole frame into an allocation of its own before
/// decrypting it.
///
/// libretrv-frame decrypts a frame in place, inside the read buffer's allocation, which the rest
/// of the stream keeps alive; the decrypted login could then not be wiped. Copying the still
/// encrypted frame out (and zeroing its old place) first makes every decrypted buffer uniquely
/// owned, so [`Conn::scrub_last_segment`] can wipe it.
pub(crate) struct OwnedFrameDecoder {
    inner: FrameDecoder,
    /// The body limit in force: at most the inner decoder's, lower before login.
    max_body_len: u32,
}

impl OwnedFrameDecoder {
    pub(crate) fn new(recv: RecvDirection) -> Self {
        let max_body_len = recv.max_body_len();
        Self {
            inner: FrameDecoder::new(recv),
            max_body_len,
        }
    }

    /// Sets the body limit; it never exceeds the receiving direction's own.
    pub(crate) fn set_max_body_len(&mut self, max_body_len: u32) {
        self.max_body_len = max_body_len.min(self.inner.recv().max_body_len());
    }

    /// Sets the most one deflated frame inflates to.
    pub(crate) fn set_max_inflated_len(&mut self, max_inflated_len: usize) {
        self.inner.recv_mut().set_max_inflated_len(max_inflated_len);
    }
}

impl Decoder for OwnedFrameDecoder {
    type Item = Segment;
    type Error = FrameError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Segment>, FrameError> {
        let Some(header) = src.first_chunk::<HEADER_LEN>() else {
            return Ok(None);
        };
        let body_len = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        if body_len > self.inner.recv().max_body_len() {
            // The inner decoder reports the oversized header.
            return self.inner.decode(src);
        }
        if body_len > self.max_body_len {
            return Err(FrameError::Oversized {
                body_len,
                max: self.max_body_len,
            });
        }
        let frame_len = HEADER_LEN + usize::try_from(body_len).unwrap_or(usize::MAX);
        if src.len() < frame_len {
            // No reservation for the announced length: the buffer grows only as bytes arrive.
            return Ok(None);
        }
        let mut shared = src.split_to(frame_len);
        let mut own = BytesMut::from(&shared[..]);
        shared.zeroize();
        self.inner.decode(&mut own)
    }

    fn decode_eof(&mut self, src: &mut BytesMut) -> Result<Option<Segment>, FrameError> {
        match self.decode(src)? {
            Some(segment) => Ok(Some(segment)),
            None => self.inner.decode_eof(src),
        }
    }
}

/// Addresses a [`PerAddress`] remembers at most; past that the oldest are forgotten.
const ADDRESSES_KEPT: usize = 4096;

/// Counts of recent events per address, over a sliding window.
pub(crate) struct PerAddress {
    window: Duration,
    max: usize,
    seen: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
}

impl PerAddress {
    pub(crate) fn new(window: Duration, max: usize) -> Self {
        Self {
            window,
            max,
            seen: Mutex::new(HashMap::new()),
        }
    }

    /// Whether `ip` reached its limit at `now`.
    pub(crate) fn full(&self, ip: IpAddr, now: Instant) -> bool {
        let mut seen = lock(&self.seen);
        let Some(times) = seen.get_mut(&ip) else {
            return false;
        };
        while times
            .front()
            .is_some_and(|at| now.duration_since(*at) >= self.window)
        {
            times.pop_front();
        }
        times.len() >= self.max
    }

    /// Notes an event of `ip` at `now`.
    pub(crate) fn note(&self, ip: IpAddr, now: Instant) {
        let mut seen = lock(&self.seen);
        if seen.len() >= ADDRESSES_KEPT && !seen.contains_key(&ip) {
            let window = self.window;
            seen.retain(|_, times| {
                times
                    .back()
                    .is_some_and(|at| now.duration_since(*at) < window)
            });
            if seen.len() >= ADDRESSES_KEPT {
                seen.clear();
            }
        }
        let times = seen.entry(ip).or_default();
        times.push_back(now);
        while times.len() > self.max {
            times.pop_front();
        }
    }
}

/// A socket half that counts the bytes it moves into its connection's [`Link`].
struct Metered<T> {
    inner: T,
    link: Arc<Link>,
}

impl<T: AsyncRead + Unpin> AsyncRead for Metered<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = polled {
            let read = (buf.filled().len() - before) as u64;
            self.link.read.fetch_add(read, Ordering::Relaxed);
        }
        polled
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Metered<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(written)) = polled {
            self.link
                .written
                .fetch_add(written as u64, Ordering::Relaxed);
        }
        polled
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        if let Poll::Ready(Ok(written)) = polled {
            self.link
                .written
                .fetch_add(written as u64, Ordering::Relaxed);
        }
        polled
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// One framed TCP connection, server side.
pub(crate) struct Conn {
    reader: FramedRead<Metered<OwnedReadHalf>, OwnedFrameDecoder>,
    writer: FramedWrite<Metered<OwnedWriteHalf>, FrameEncoder>,
    /// Its socket's bytes ([`Metered`]), and the accounting that counts them.
    link: Arc<Link>,
    traffic: Option<Arc<Traffic>>,
    /// Its own answers waiting for its next frame ([`Conn::queue`]) ...
    queued: Vec<RawMessage>,
    /// ... and when the first of them came.
    queued_at: Option<Instant>,
    inbox: VecDeque<RawMessage>,
    anomalies: u32,
    max_anomalies: u32,
    last_rx: Instant,
    /// Plaintext buffers of the most recent segment, kept so a login payload can be wiped.
    last_payloads: Vec<Bytes>,
    /// Largest payload read: `limits.max_login_frame` until [`Conn::logged_in`].
    payload_limit: usize,
    /// How messages are parsed: [`crate::protocol::PRE_AUTH_LIMITS`] until [`Conn::logged_in`].
    parse_limits: ParseLimits,
    /// Whether [`Conn::logged_in`] was called.
    logged_in: bool,
    /// Messages skipped after the login because their fields do not parse.
    unparsed: u64,
    max_client_frame: u32,
    send_timeout: Duration,
    /// [`ConnSettings::shutdown`].
    shutdown: CancellationToken,
    /// The flag of every frame sent: plain until [`Conn::deflate_sends`].
    send_flag: Flag,
    /// What the telemetry counts of this connection's calls (`crate::telemetry`); `None` when
    /// it is off.
    tally: Option<ConnTally>,
    /// The receiving direction's settings, for [`Conn::rekey`].
    recv_config: FrameConfig,
    /// [`ConnSettings::held_answer`].
    held_answer: Option<u32>,
}

impl Conn {
    /// A connection of `stream` carrying `role`, its calls counted in `tally`.
    pub(crate) fn new(
        stream: TcpStream,
        settings: &ConnSettings,
        role: Role,
        tally: Option<ConnTally>,
    ) -> Self {
        let login_frame = settings.max_login_frame.min(settings.max_client_frame);
        // Until the login, a deflated frame inflates no further than a login needs.
        let recv_config = FrameConfig {
            strictness: Strictness::Strict,
            max_body_len: settings.max_client_frame,
            max_inflated_len: usize::try_from(login_frame).unwrap_or(usize::MAX),
            ..FrameConfig::default()
        };
        let send_config = FrameConfig::default();
        let keys = settings.keys.get();
        let recv = RecvDirection::new(&keys, Direction::ClientToServer, &recv_config);
        let send = SendDirection::new(&keys, Direction::ServerToClient, &send_config);
        let addresses = stream.local_addr().ok().zip(stream.peer_addr().ok());
        let link = match &settings.traffic {
            Some(traffic) => traffic.open(addresses, role),
            None => Arc::new(Link::detached(addresses, role)),
        };
        let (read_half, write_half) = stream.into_split();
        let mut decoder = OwnedFrameDecoder::new(recv);
        decoder.set_max_body_len(login_frame.saturating_add(LOGIN_BODY_SLACK));
        let metered = |inner| Metered {
            inner,
            link: Arc::clone(&link),
        };
        Self {
            reader: FramedRead::new(
                Metered {
                    inner: read_half,
                    link: Arc::clone(&link),
                },
                decoder,
            ),
            writer: FramedWrite::new(metered(write_half), FrameEncoder::new(send)),
            link,
            traffic: settings.traffic.clone(),
            queued: Vec::new(),
            queued_at: None,
            inbox: VecDeque::new(),
            anomalies: 0,
            max_anomalies: settings.max_anomalies,
            last_rx: Instant::now(),
            last_payloads: Vec::new(),
            payload_limit: usize::try_from(login_frame).unwrap_or(usize::MAX),
            parse_limits: crate::protocol::PRE_AUTH_LIMITS,
            logged_in: false,
            unparsed: 0,
            max_client_frame: settings.max_client_frame,
            send_timeout: settings.send_timeout,
            shutdown: settings.shutdown.clone(),
            send_flag: Flag::Plain,
            tally,
            recv_config,
            held_answer: settings.held_answer,
        }
    }

    /// Re-keys both directions with `keys`, the client's key exchange (`crate::kx`): the next
    /// frame each way goes under them, each direction's register starting at their IV, as the
    /// client re-creates both its cipher contexts (FACT `FUN_1404e4b50`). Only right after the
    /// exchange's message, before any deflated frame: each direction's zlib stream starts anew.
    pub(crate) fn rekey(&mut self, keys: &FramingKeys) {
        let recv = RecvDirection::new(keys, Direction::ClientToServer, &self.recv_config);
        let limit = self.reader.decoder().max_body_len;
        let mut decoder = OwnedFrameDecoder::new(recv);
        decoder.set_max_body_len(limit);
        *self.reader.decoder_mut() = decoder;
        let send = SendDirection::new(keys, Direction::ServerToClient, &FrameConfig::default());
        *self.writer.encoder_mut() = FrameEncoder::new(send);
    }

    /// The telemetry's tally of this connection, when telemetry is on.
    pub(crate) fn tally(&mut self) -> Option<&mut ConnTally> {
        self.tally.as_mut()
    }

    /// The connection turned out to carry map data: the telemetry and the accounting count it so.
    pub(crate) fn carries_map_data(&mut self) {
        if let Some(tally) = &mut self.tally {
            tally.set_role(crate::telemetry::Role::Map);
        }
        self.link.set_role(Role::Map);
    }

    /// Its login named `account`: the accounting counts its bytes for that player.
    pub(crate) fn count_for(&self, account: libretrv_store::AccountId) {
        self.link.set_account(account);
    }

    /// The connection ends for `reason`, trvd's own word, unless a reason was given before
    /// ([`ConnTally::ended`]); a recv or send error gives its own ([`ConnError::reason`]).
    pub(crate) fn end_reason(&mut self, reason: &'static str) {
        if let Some(tally) = &mut self.tally {
            tally.ended(reason);
        }
    }

    /// `result`, its error given as the connection's end.
    fn noted<T>(&mut self, result: Result<T, ConnError>) -> Result<T, ConnError> {
        if let Err(error) = &result {
            self.end_reason(error.reason());
        }
        result
    }

    /// The dispatch met the message of `type_id` it was given with `outcome`
    /// ([`ConnTally::outcome`]).
    pub(crate) fn outcome(&mut self, type_id: u32, outcome: Outcome) {
        if let Some(tally) = &mut self.tally {
            tally.outcome(type_id, outcome);
        }
    }

    /// The connection has logged in: from now on frames up to `limits.max_client_frame` are
    /// read and inflated, messages parsed within [`crate::protocol::IN_GAME_LIMITS`], and a
    /// message whose fields do not parse is skipped rather than counted as an anomaly (module
    /// docs).
    pub(crate) fn logged_in(&mut self) {
        self.logged_in = true;
        if let Some(tally) = &mut self.tally {
            tally.logged_in();
        }
        self.payload_limit = usize::try_from(self.max_client_frame).unwrap_or(usize::MAX);
        self.parse_limits = crate::protocol::IN_GAME_LIMITS;
        let decoder = self.reader.decoder_mut();
        decoder.set_max_body_len(self.max_client_frame);
        decoder.set_max_inflated_len(self.payload_limit);
    }

    /// The parse limits in force, for decoding a received message into its typed form.
    pub(crate) fn parse_limits(&self) -> ParseLimits {
        self.parse_limits
    }

    /// When the last frame arrived (or the connection opened).
    pub(crate) fn last_rx(&self) -> Instant {
        self.last_rx
    }

    /// Logs how many messages were skipped as unparseable, when there were any; called where a
    /// logged-in connection ends.
    pub(crate) fn log_unparsed(&self) {
        if self.unparsed > 0 {
            info!(
                skipped = self.unparsed,
                "messages whose fields do not parse were skipped on this connection"
            );
        }
    }

    /// The next message. Frames that carry no message (empty leads, padding-only frames) are
    /// skipped. Cancel-safe: the only await point is the frame read, which keeps partial input
    /// buffered.
    pub(crate) async fn recv(&mut self) -> Result<RawMessage, ConnError> {
        let received = self.next_message().await;
        self.noted(received)
    }

    async fn next_message(&mut self) -> Result<RawMessage, ConnError> {
        loop {
            if let Some(message) = self.inbox.pop_front() {
                // Counted as the dispatch gets it, one message a call.
                if let Some(tally) = &mut self.tally {
                    tally.received(&message);
                }
                return Ok(message);
            }
            let segment = match self.reader.next().await {
                None => return Err(ConnError::Closed),
                // Before the login the frame layer stops inflating at the login limit.
                Some(Err(FrameError::InflateLimit { limit })) if !self.logged_in => {
                    self.misuse("login_frame_too_large", 1);
                    return Err(ConnError::LoginFrameTooLarge { limit });
                }
                Some(Err(error)) => return Err(error.into()),
                Some(Ok(segment)) => segment,
            };
            let now = Instant::now();
            if let Some(tally) = &mut self.tally {
                tally.frame_in(now.saturating_duration_since(self.last_rx));
            }
            self.last_rx = now;
            if !segment.anomalies.is_empty() {
                for anomaly in &segment.anomalies {
                    debug!(%anomaly, "frame anomaly");
                }
                self.note_anomalies(segment.anomalies.len())?;
            }
            self.last_payloads.clear();
            if segment.payload.is_empty() {
                trace!(flag = ?segment.flag, "frame without messages");
                continue;
            }
            if segment.payload.len() > self.payload_limit {
                // Never parsed; it may still hold a ticket, so wipe it.
                wipe(segment.payload);
                wipe(segment.compressed);
                self.misuse("login_frame_too_large", 1);
                return Err(ConnError::LoginFrameTooLarge {
                    limit: self.payload_limit,
                });
            }
            let limits = self.parse_limits;
            // Under the hints of trvd's schema set, so that a Float's four bytes and a Result's
            // code and text read as the client wrote them.
            let mut walk = split_messages_hinted_with(
                segment.payload.clone(),
                &crate::protocol::messages::HINTS,
                limits,
            );
            for split in walk.by_ref() {
                match split.message {
                    Ok(message) => self.inbox.push_back(message),
                    Err(anomaly) if self.logged_in && is_unparsed_body(&anomaly) => {
                        self.unparsed = self.unparsed.saturating_add(1);
                        if let (Some(tally), Anomaly::Body { type_id, .. }) =
                            (&mut self.tally, &anomaly)
                        {
                            tally.undecodable(*type_id);
                        }
                        if self.unparsed == 1 {
                            debug!(
                                anomaly = %anomaly_kind(&anomaly),
                                "a message whose fields do not parse was skipped (counted from here on)"
                            );
                        } else {
                            trace!(anomaly = %anomaly_kind(&anomaly), "message skipped");
                        }
                    }
                    Err(anomaly) => {
                        debug!(anomaly = %anomaly_kind(&anomaly), "malformed message");
                        self.note_anomalies(1)?;
                    }
                }
            }
            if walk.stopped_at_limit() {
                self.misuse("parse_limit", 1);
                debug!(
                    limit = limits.max_messages,
                    "more messages in one frame than the parse limits allow; the rest was dropped"
                );
            }
            self.last_payloads.push(segment.payload);
            if !segment.compressed.is_empty() {
                self.last_payloads.push(segment.compressed);
            }
        }
    }

    /// Counts anomalies that are not frame-layer ones (a known message that does not decode).
    pub(crate) fn note_anomalies(&mut self, count: usize) -> Result<(), ConnError> {
        self.misuse("anomalies", u64::try_from(count).unwrap_or(u64::MAX));
        self.anomalies = self
            .anomalies
            .saturating_add(u32::try_from(count).unwrap_or(u32::MAX));
        if self.anomalies > self.max_anomalies {
            Err(ConnError::Anomalies(self.anomalies))
        } else {
            Ok(())
        }
    }

    /// Counts `n` of a cap the client met, as `misuse`/`cap` (`crate::telemetry`).
    fn misuse(&mut self, cap: &'static str, n: u64) {
        if let Some(tally) = &mut self.tally {
            tally.issue("misuse", cap, n);
        }
    }

    /// Wipes the plaintext of the most recent segment (a login): the decrypted frame body and,
    /// for a compressed frame, the inflated messages. A buffer can only be wiped when nothing
    /// else references it, so callers drop the decoded message first; one still shared is
    /// reported at trace level. Out of reach: the zlib inflater's 32 KiB history, which keeps
    /// the last inflated bytes until the connection's inflater is dropped.
    pub(crate) fn scrub_last_segment(&mut self) {
        for payload in self.last_payloads.drain(..) {
            wipe(payload);
        }
    }

    /// A probe of this connection's TCP state ([`crate::tcp_state`]); `None` where the kernel
    /// gives none.
    pub(crate) fn tcp_probe(&self) -> Option<crate::tcp_state::Probe> {
        let socket = &self.writer.get_ref().inner;
        crate::tcp_state::Probe::open(socket.local_addr().ok()?, socket.peer_addr().ok()?)
    }

    /// From now on, sends every frame compressed (flag 1), as the official world server does from
    /// its `WORLD_HANDSHAKE_ACK` on (docs/research/s2b-s7a-login-anatomy.md section 4.1, step 2).
    pub(crate) fn deflate_sends(&mut self) {
        self.send_flag = Flag::Deflated;
    }

    /// Sends one message in its own frame, within the send timeout; what [`Conn::queue`] holds
    /// goes first in it.
    pub(crate) async fn send(&mut self, message: &RawMessage) -> Result<(), ConnError> {
        let sent = self.write_frames(&[std::slice::from_ref(message)]).await;
        self.noted(sent)
    }

    /// Sends several messages in one frame, within the send timeout: how the official AS
    /// sends messages it queued together (docs/research/s2b-s7a-login-anatomy.md section 8);
    /// what [`Conn::queue`] holds goes first in it.
    pub(crate) async fn send_frame(&mut self, messages: &[RawMessage]) -> Result<(), ConnError> {
        let sent = self.write_frames(&[messages]).await;
        self.noted(sent)
    }

    /// Sends `frames`, each one frame, the first after what [`Conn::queue`] holds, with a single
    /// flush, all within the send timeout: several frames that waited go in one write.
    pub(crate) async fn send_frames(&mut self, frames: &[&[RawMessage]]) -> Result<(), ConnError> {
        let sent = self.write_frames(frames).await;
        self.noted(sent)
    }

    async fn write_frames(&mut self, frames: &[&[RawMessage]]) -> Result<(), ConnError> {
        if let Some(held) = self.held_answer
            && frames
                .iter()
                .flat_map(|frame| frame.iter())
                .any(|message| message.type_id == held)
        {
            warn!(
                type_id = held,
                "a login step's answer held, as timeouts.hold_answer asks"
            );
            let kept: Vec<Vec<RawMessage>> = frames
                .iter()
                .map(|frame| {
                    frame
                        .iter()
                        .filter(|message| message.type_id != held)
                        .cloned()
                        .collect()
                })
                .collect();
            let kept: Vec<&[RawMessage]> = kept.iter().map(Vec::as_slice).collect();
            return self.unheld_frames(&kept).await;
        }
        self.unheld_frames(frames).await
    }

    async fn unheld_frames(&mut self, frames: &[&[RawMessage]]) -> Result<(), ConnError> {
        let queued = std::mem::take(&mut self.queued);
        self.queued_at = None;
        // What is held goes even with no frame to join.
        let frames: &[&[RawMessage]] = match frames {
            [] if !queued.is_empty() => &[&[]],
            frames => frames,
        };
        let (flag, timeout) = (self.send_flag, self.send_timeout);
        let writer = &mut self.writer;
        let tally = &mut self.tally;
        let shutdown = &self.shutdown;
        // The send timeout runs from the socket's last progress: each frame it took starts it
        // anew, so a slow link that keeps taking data never times out.
        let sent = async move {
            let mut first = Some(queued.as_slice()).filter(|queued| !queued.is_empty());
            for messages in frames {
                let parts = [first.take().unwrap_or_default(), messages];
                let (frame, len) = frame_of(&parts, flag)?;
                if let Some(tally) = tally.as_mut() {
                    tally.sent(&parts, len);
                }
                within(timeout, writer.feed(frame)).await?;
            }
            within(timeout, writer.flush()).await
        };
        tokio::select! {
            sent = sent => sent,
            () = shutdown.cancelled() => Err(ConnError::Ended("trvd is shutting down")),
        }
    }

    /// Sends several messages, one frame each, with a single flush, all within the send
    /// timeout; what [`Conn::queue`] holds goes first, in a frame of its own.
    pub(crate) async fn send_all(&mut self, messages: &[RawMessage]) -> Result<(), ConnError> {
        let mut frames: Vec<&[RawMessage]> = messages.iter().map(std::slice::from_ref).collect();
        if !self.queued.is_empty() {
            frames.insert(0, &[]);
        }
        let sent = self.write_frames(&frames).await;
        self.noted(sent)
    }

    /// Sends `messages` in order, joined in frames of at most [`FRAME_MESSAGES`] and
    /// [`FRAME_BYTES`] (a longer message alone), with a single flush, all within the send timeout:
    /// the official server joined its world messages so (module docs). What [`Conn::queue`] holds
    /// goes first.
    pub(crate) async fn send_packed(&mut self, messages: &[RawMessage]) -> Result<(), ConnError> {
        let frames = packed(messages, self.queued.len());
        let sent = self.write_frames(&frames).await;
        self.noted(sent)
    }

    /// Holds `message`, an answer of the connection's own, for its next frame (module docs): it
    /// goes first in whatever it sends next, or alone at [`Conn::queued_due`]. Past
    /// [`QUEUED_MAX`] held, what is held goes now.
    pub(crate) async fn queue(&mut self, message: RawMessage) -> Result<(), ConnError> {
        if self.queued.len() >= QUEUED_MAX {
            self.send_queued().await?;
        }
        self.queued_at.get_or_insert_with(Instant::now);
        self.queued.push(message);
        Ok(())
    }

    /// When what [`Conn::queue`] holds must go, if it holds anything.
    pub(crate) fn queued_due(&self) -> Option<Instant> {
        self.queued_at.map(|at| at + JOIN_WINDOW)
    }

    /// Sends what [`Conn::queue`] holds, in one frame.
    pub(crate) async fn send_queued(&mut self) -> Result<(), ConnError> {
        if self.queued.is_empty() {
            return Ok(());
        }
        let sent = self.write_frames(&[&[]]).await;
        self.noted(sent)
    }
}

/// `step`, a part of a send, within `timeout`: [`ConnError::SendTimeout`] when the socket took
/// nothing for that long.
async fn within<E>(
    timeout: Duration,
    step: impl Future<Output = Result<(), E>>,
) -> Result<(), ConnError>
where
    ConnError: From<E>,
{
    match tokio::time::timeout(timeout, step).await {
        Ok(done) => done.map_err(ConnError::from),
        Err(_) => Err(ConnError::SendTimeout(timeout)),
    }
}

/// `messages` in frames for [`Conn::send_packed`], the first after `queued` messages already
/// held; none for none, unless some are held.
fn packed(messages: &[RawMessage], queued: usize) -> Vec<&[RawMessage]> {
    let mut frames = Vec::new();
    if messages.is_empty() {
        if queued > 0 {
            frames.push(messages);
        }
        return frames;
    }
    let (mut start, mut count, mut bytes) = (0, queued, 0);
    for (index, message) in messages.iter().enumerate() {
        let len = message.encoded_len();
        if index > start && (count >= FRAME_MESSAGES || bytes + len > FRAME_BYTES) {
            frames.push(&messages[start..index]);
            (start, count, bytes) = (index, 0, 0);
        }
        count += 1;
        bytes += len;
    }
    frames.push(&messages[start..]);
    frames
}

impl Drop for Conn {
    /// The tally goes to the book a last time; the requests still waiting were never answered.
    /// The accounting takes the connection's last bytes.
    fn drop(&mut self) {
        if let Some(tally) = &mut self.tally {
            tally.finish();
        }
        if let Some(traffic) = &self.traffic {
            traffic.close(&self.link);
        }
    }
}

/// Zeroes a received buffer if nothing else references it; one still shared is reported at
/// trace level.
fn wipe(buffer: Bytes) {
    if buffer.is_empty() {
        return;
    }
    match buffer.try_into_mut() {
        Ok(mut buffer) => buffer.zeroize(),
        Err(_) => trace!("segment buffer still shared; not wiped"),
    }
}

/// Whether an anomaly is a well-framed message whose fields do not parse, as opposed to one over
/// the parse limits or bytes that do not frame a message.
fn is_unparsed_body(anomaly: &Anomaly) -> bool {
    matches!(
        anomaly,
        Anomaly::Body { error, .. }
            if !matches!(error, FieldsError::TooManyFields { .. } | FieldsError::TooDeep { .. })
    )
}

/// One frame with `flag` holding the messages of `parts`, in order. The encoded bytes are wiped
/// when the frame is dropped, since server messages carry session tokens. Given with its
/// payload's length.
fn frame_of(parts: &[&[RawMessage]], flag: Flag) -> Result<(OutFrame, usize), ConnError> {
    let messages = parts.iter().flat_map(|part| part.iter());
    let len = messages.clone().map(RawMessage::encoded_len).sum();
    let mut encoded = Zeroizing::new(Vec::with_capacity(len));
    for message in messages {
        message.encode_into(&mut encoded)?;
    }
    let len = encoded.len();
    Ok((
        OutFrame::new(flag, Bytes::from_owner(WipedBytes(encoded))),
        len,
    ))
}

/// A byte buffer that is zeroed when the last `Bytes` referencing it is dropped.
struct WipedBytes(Zeroizing<Vec<u8>>);

impl AsRef<[u8]> for WipedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// Peer address formatting for logs (not secret).
pub(crate) fn peer_ip(addr: &SocketAddr) -> IpAddr {
    canonical_ip(addr.ip())
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;

    #[test]
    fn mapped_ipv6_peers_are_checked_as_ipv4() {
        let acl = Acl::new(vec![
            "127.0.0.0/8".parse().unwrap(),
            "10.0.1.0/24".parse().unwrap(),
        ]);
        let mapped = IpAddr::V6(Ipv4Addr::new(10, 0, 1, 7).to_ipv6_mapped());
        assert!(acl.allows(mapped));
        assert!(acl.allows(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(!acl.allows(IpAddr::V4(Ipv4Addr::new(10, 0, 2, 7))));
        assert!(
            !acl.allows(IpAddr::V6(Ipv6Addr::LOCALHOST)),
            "::1 is not 127.0.0.0/8"
        );
        let outside = IpAddr::V6(Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped());
        assert!(!acl.allows(outside));
        assert_eq!(canonical_ip(mapped), IpAddr::V4(Ipv4Addr::new(10, 0, 1, 7)));

        let v6 = Acl::new(vec!["::1/128".parse().unwrap()]);
        assert!(v6.allows(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(!v6.allows(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    }

    #[test]
    fn frames_get_their_own_allocation_and_can_be_wiped() {
        use tokio_util::codec::Encoder;
        let keys = FramingKeys::new([7; 16], [9; 16]);
        let mut client = libretrv_frame::FrameCodec::new(&keys, libretrv_frame::Role::Client);
        let mut wire = BytesMut::new();
        client
            .encode(
                OutFrame::plain(Bytes::from_static(b"first plain payload")),
                &mut wire,
            )
            .unwrap();
        client
            .encode(
                OutFrame::deflated(Bytes::from(b"login ".repeat(40))),
                &mut wire,
            )
            .unwrap();
        let config = FrameConfig::default();
        let mut decoder = OwnedFrameDecoder::new(RecvDirection::new(
            &keys,
            Direction::ClientToServer,
            &config,
        ));
        // Byte by byte: partial frames wait for more input.
        let mut buffer = BytesMut::new();
        let mut segments = Vec::new();
        for byte in wire {
            buffer.extend_from_slice(&[byte]);
            while let Some(segment) = decoder.decode(&mut buffer).unwrap() {
                segments.push(segment);
            }
        }
        assert!(buffer.is_empty());
        assert_eq!(&segments[0].payload[..], b"first plain payload");
        assert_eq!(&segments[1].payload[..], &b"login ".repeat(40)[..]);
        for segment in segments {
            for bytes in [segment.payload, segment.compressed] {
                if !bytes.is_empty() {
                    assert!(bytes.try_into_mut().is_ok(), "uniquely owned");
                }
            }
        }

        // An oversized header still fails at once, before the body arrives.
        let small = FrameConfig {
            max_body_len: 32,
            ..FrameConfig::default()
        };
        let mut decoder =
            OwnedFrameDecoder::new(RecvDirection::new(&keys, Direction::ClientToServer, &small));
        let mut header = BytesMut::from(&[64u8, 0, 0, 0, 0][..]);
        assert!(matches!(
            decoder.decode(&mut header),
            Err(FrameError::Oversized { .. })
        ));
        let mut truncated = BytesMut::from(&[16u8, 0, 0, 0, 0, 1, 2][..]);
        let mut decoder = OwnedFrameDecoder::new(RecvDirection::new(
            &keys,
            Direction::ClientToServer,
            &config,
        ));
        assert!(matches!(
            decoder.decode_eof(&mut truncated),
            Err(FrameError::Truncated { .. })
        ));
    }

    #[tokio::test]
    async fn the_longest_configurable_dead_peer_time_still_tunes_the_socket() {
        // timeouts.dead_peer may be a day; half of it is more keepalive idle time than the kernel
        // takes (32767 s), and that refusal must not cost the other settings.
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, accepted) = tokio::join!(TcpStream::connect(addr), listener.accept());
        let (server_side, _) = accepted.unwrap();
        let day = Duration::from_secs(86_400);
        tune_socket(&server_side, day).unwrap();
        let socket = SockRef::from(&server_side);
        assert!(socket.keepalive().unwrap());
        assert_eq!(socket.tcp_user_timeout().unwrap(), Some(day));
        assert_eq!(
            socket.tcp_keepalive_time().unwrap(),
            Duration::from_secs(MAX_PROBE_SECS)
        );
        assert_eq!(
            socket.tcp_keepalive_interval().unwrap(),
            Duration::from_secs(86_400 / 6)
        );
        assert!(socket.tcp_nodelay().unwrap());
        assert_eq!(socket.tcp_keepalive_retries().unwrap(), KEEPALIVE_PROBES);
        // Scaled down, the probe timings never go below the kernel's one second.
        tune_socket(&server_side, Duration::from_millis(1500)).unwrap();
        let one = Duration::from_secs(1);
        assert_eq!(socket.tcp_keepalive_time().unwrap(), one);
        assert_eq!(socket.tcp_keepalive_interval().unwrap(), one);
        drop(client);
    }

    /// A server [`Conn`] on loopback with a plain client end that decodes what it sends, the
    /// server's link counted in `traffic`.
    async fn loopback(traffic: &Arc<Traffic>) -> (Conn, TcpStream, libretrv_frame::FrameCodec) {
        let keys = FramingKeys::new([7; 16], [9; 16]);
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let (client, accepted) = tokio::join!(TcpStream::connect(addr), listener.accept());
        let settings = ConnSettings {
            keys: crate::reload::Live::new(keys.clone()),
            max_client_frame: 1 << 20,
            max_login_frame: 1 << 16,
            max_anomalies: 8,
            send_timeout: Duration::from_secs(5),
            traffic: Some(Arc::clone(traffic)),
            shutdown: CancellationToken::new(),
            held_answer: None,
        };
        let conn = Conn::new(accepted.unwrap().0, &settings, Role::World, None);
        let codec = libretrv_frame::FrameCodec::new(&keys, libretrv_frame::Role::Client);
        (conn, client.unwrap(), codec)
    }

    /// The frames the client end reads until `count` came, each as its messages.
    async fn frames(
        client: &mut TcpStream,
        codec: &mut libretrv_frame::FrameCodec,
        count: usize,
    ) -> (Vec<Vec<RawMessage>>, usize) {
        use tokio::io::AsyncReadExt;
        let (mut buffer, mut frames, mut read) = (BytesMut::new(), Vec::new(), 0);
        while frames.len() < count {
            read += client.read_buf(&mut buffer).await.unwrap();
            while let Some(segment) = codec.decode(&mut buffer).unwrap() {
                let split = libretrv_codec::split_messages(segment.payload);
                frames.push(split.map(|split| split.message.unwrap()).collect());
            }
        }
        (frames, read)
    }

    /// A send waiting for a client that stopped reading gives up as trvd shuts down, long before
    /// its send timeout: its connection ends and posts its leave within the grace.
    #[tokio::test]
    async fn a_send_stuck_on_a_client_that_stopped_reading_ends_at_the_shutdown() {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        // A client with a small window that never reads.
        let client =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        client.set_recv_buffer_size(4096).unwrap();
        client
            .connect(&listener.local_addr().unwrap().into())
            .unwrap();
        let (server, _) = listener.accept().await.unwrap();
        SockRef::from(&server).set_send_buffer_size(4096).unwrap();
        let shutdown = CancellationToken::new();
        let settings = ConnSettings {
            keys: crate::reload::Live::new(FramingKeys::new([7; 16], [9; 16])),
            max_client_frame: 1 << 20,
            max_login_frame: 1 << 16,
            max_anomalies: 8,
            send_timeout: Duration::from_secs(600),
            traffic: None,
            shutdown: shutdown.clone(),
            held_answer: None,
        };
        let mut conn = Conn::new(server, &settings, Role::World, None);
        let sending = tokio::spawn(async move {
            use libretrv_codec::Message as _;
            let big = libretrv_codec::generated::exe_103_457::WorldMapData {
                column: vec![7u8; 1 << 20].into(),
                ..Default::default()
            };
            conn.send(&big.to_raw()).await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!sending.is_finished(), "the send waits for the client");
        shutdown.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(2), sending)
            .await
            .expect("the send gives up at the shutdown")
            .unwrap();
        assert!(matches!(ended, Err(ConnError::Ended(_))), "{ended:?}");
        drop(client);
    }

    #[tokio::test]
    async fn own_answers_join_the_next_frame_and_packed_messages_share_frames() {
        let traffic = Arc::new(Traffic::new(None, None));
        let (mut conn, mut client, mut codec) = loopback(&traffic).await;
        let message = |n: u64| crate::protocol::confirm_event(n, n as f64);
        // A Confirm and a Ping answer wait for the next frame, which carries them first.
        conn.queue(message(1)).await.unwrap();
        conn.queue(message(2)).await.unwrap();
        assert!(conn.queued_due().is_some());
        conn.send_frame(&[message(3)]).await.unwrap();
        assert_eq!(conn.queued_due(), None);
        // Alone, at their time.
        conn.queue(message(4)).await.unwrap();
        conn.send_queued().await.unwrap();
        // 450 messages joined: as many as a frame takes, then the rest.
        let many: Vec<RawMessage> = (10..460).map(message).collect();
        conn.send_packed(&many).await.unwrap();
        let (got, read) = frames(&mut client, &mut codec, 4).await;
        assert_eq!(got[0], [message(1), message(2), message(3)]);
        assert_eq!(got[1], [message(4)]);
        assert_eq!(got[2].len(), FRAME_MESSAGES);
        assert_eq!([&got[2][..], &got[3][..]].concat(), many);
        // Every byte on the wire is counted, after framing.
        assert_eq!(conn.link.written.load(Ordering::Relaxed), read as u64);
        drop(conn);
        assert_eq!(
            traffic.report().total.written,
            read as u64,
            "counted at the close"
        );
    }

    #[tokio::test]
    async fn before_login_a_deflated_frame_inflates_no_further_than_the_login_limit() {
        use tokio::io::AsyncWriteExt;
        use tokio_util::codec::Encoder;
        let traffic = Arc::new(Traffic::new(None, None));
        let (mut conn, mut client, mut codec) = loopback(&traffic).await;
        // A few hundred bytes on the wire that inflate to 100 KiB, over the 64 KiB login limit.
        let mut wire = BytesMut::new();
        let payload = Bytes::from(vec![0u8; 100 << 10]);
        codec
            .encode(libretrv_frame::OutFrame::deflated(payload), &mut wire)
            .unwrap();
        client.write_all(&wire).await.unwrap();
        let refused = conn.recv().await.unwrap_err();
        assert!(matches!(
            refused,
            ConnError::LoginFrameTooLarge { limit: 65_536 }
        ));
        // Refused by the frame layer while inflating, not after the whole payload was inflated.
        assert!(conn.reader.decoder().inner.recv().is_poisoned());
    }

    #[test]
    fn anomalies_are_described_without_payload_numbers() {
        // 0x41424344 would be four bytes of whatever the peer sent ("ABCD", say a ticket's).
        let total = 0x4142_4344u32;
        let described = [
            Anomaly::Overrun {
                offset: 3,
                total,
                available: 9,
            },
            Anomaly::TooShort { offset: 3, total },
            Anomaly::Body {
                offset: 3,
                type_id: total,
                error: FieldsError::MissingEndMarker,
            },
            Anomaly::Body {
                offset: 3,
                type_id: total,
                error: FieldsError::TooManyFields { limit: 64 },
            },
        ]
        .map(|anomaly| anomaly_kind(&anomaly));
        for text in &described {
            for leak in [
                total.to_string(),
                format!("{total:08X}"),
                format!("{total:x}"),
            ] {
                assert!(!text.contains(&leak), "{text}");
            }
        }
        assert!(described[3].contains("more than 64 fields"));
    }

    #[test]
    fn only_messages_whose_fields_do_not_parse_count_as_unparsed() {
        let body = |error| Anomaly::Body {
            offset: 0,
            type_id: 1,
            error,
        };
        assert!(is_unparsed_body(&body(FieldsError::MissingEndMarker)));
        assert!(is_unparsed_body(&body(FieldsError::UnknownWire {
            offset: 0,
            field: 0,
            wire: 4
        })));
        assert!(!is_unparsed_body(&body(FieldsError::TooManyFields {
            limit: 64
        })));
        assert!(!is_unparsed_body(&body(FieldsError::TooDeep { limit: 4 })));
        assert!(!is_unparsed_body(&Anomaly::ZeroTotal { offset: 0 }));
        assert!(!is_unparsed_body(&Anomaly::Trailing { offset: 0, len: 3 }));
    }

    #[test]
    fn limiter_counts_per_canonical_address() {
        let limiter = ConnLimiter::new(2);
        let ip = IpAddr::V4(Ipv4Addr::new(10, 0, 1, 7));
        let mapped = IpAddr::V6(Ipv4Addr::new(10, 0, 1, 7).to_ipv6_mapped());
        let first = limiter.try_acquire(ip).unwrap();
        let second = limiter.try_acquire(mapped).unwrap();
        assert!(
            limiter.try_acquire(ip).is_none(),
            "mapped and plain share a slot"
        );
        assert!(
            limiter
                .try_acquire(IpAddr::V4(Ipv4Addr::LOCALHOST))
                .is_some()
        );
        drop(first);
        assert_eq!(limiter.count(ip), 1);
        let third = limiter.try_acquire(ip).unwrap();
        drop((second, third));
        assert_eq!(limiter.count(ip), 0);
    }
}
