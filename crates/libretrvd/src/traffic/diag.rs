//! A connection's TCP state from the kernel's socket diagnostics (`NETLINK_SOCK_DIAG`, the
//! `tcp_info` that `ss -ti` prints), read through socket2's safe API: one request names the
//! socket by its two addresses, and the answer carries `tcp_info` as an attribute. A netlink
//! socket talks to the local kernel only; it is no network connection.

use std::io::{self, Read};
use std::net::{IpAddr, SocketAddr};

use socket2::{Domain, Protocol, Socket, Type};

/// What [`Diag::query`] read of one socket's `tcp_info`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TcpSample {
    /// Smoothed round trip, in microseconds (`tcpi_rtt`).
    pub(crate) rtt_us: u32,
    /// Its mean deviation, in microseconds (`tcpi_rttvar`).
    pub(crate) rttvar_us: u32,
    /// What the socket sent ...
    pub(crate) sent: u64,
    /// ... and of it sent again: bytes (`tcpi_bytes_sent`, `tcpi_bytes_retrans`, Linux 4.19 on),
    /// or data segments on an older kernel (`tcpi_data_segs_out`, `tcpi_total_retrans`).
    pub(crate) retransmitted: u64,
    /// Bytes written and not yet acknowledged by the peer, sent or not (`idiag_wqueue`).
    pub(crate) unacknowledged: u32,
}

/// Linux ABI numbers (linux/netlink.h, linux/sock_diag.h, linux/inet_diag.h).
const AF_NETLINK: i32 = 16;
const NETLINK_SOCK_DIAG: i32 = 4;
const SOCK_DIAG_BY_FAMILY: u16 = 20;
const NLM_F_REQUEST: u16 = 1;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
const AF_INET: u8 = 2;
const AF_INET6: u8 = 10;
const IPPROTO_TCP: u8 = 6;
const INET_DIAG_INFO: u16 = 2;
const NLMSG_HEADER: usize = 16;
/// `struct inet_diag_msg`.
const DIAG_MSG: usize = 72;
/// `idiag_state` in it ...
const STATE_AT: usize = 1;
/// ... `id.idiag_dport` ...
const PEER_PORT_AT: usize = 6;
/// ... and `idiag_wqueue`.
const WQUEUE_AT: usize = 60;
/// `TCP_LISTEN`: a lookup naming a peer no socket has finds the listener of the port instead.
const TCP_LISTEN: u8 = 10;

/// An open sock-diag socket ([`Diag::query`]).
pub(crate) struct Diag {
    socket: Socket,
    sequence: u32,
    buffer: Vec<u8>,
}

impl Diag {
    /// A sock-diag socket that never blocks: the kernel answers a request before the send returns.
    pub(crate) fn open() -> io::Result<Self> {
        let socket = Socket::new(
            Domain::from(AF_NETLINK),
            Type::DGRAM,
            Some(Protocol::from(NETLINK_SOCK_DIAG)),
        )?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            sequence: 0,
            buffer: vec![0; 8192],
        })
    }

    /// The TCP state of the socket from `local` to `peer` (as the server sees them); `None` when
    /// the kernel knows no such socket (it closed) or does not answer.
    pub(crate) fn query(
        &mut self,
        local: SocketAddr,
        peer: SocketAddr,
    ) -> io::Result<Option<TcpSample>> {
        self.sequence = self.sequence.wrapping_add(1);
        self.socket.send(&request(self.sequence, local, peer))?;
        loop {
            let read = match (&self.socket).read(&mut self.buffer) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(error) => return Err(error),
            };
            match answer(&self.buffer[..read], self.sequence, peer.port()) {
                Answer::Sample(sample) => return Ok(Some(sample)),
                Answer::None => return Ok(None),
                // An answer to an earlier request that came too late.
                Answer::Stale => {}
            }
        }
    }
}

/// An `inet_diag_req_v2` for the one socket from `local` to `peer`, asking for `tcp_info`.
fn request(sequence: u32, local: SocketAddr, peer: SocketAddr) -> Vec<u8> {
    let family = match local.ip() {
        IpAddr::V4(_) => AF_INET,
        IpAddr::V6(_) => AF_INET6,
    };
    let mut message = Vec::with_capacity(NLMSG_HEADER + 56);
    message.extend_from_slice(&((NLMSG_HEADER + 56) as u32).to_ne_bytes());
    message.extend_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    message.extend_from_slice(&NLM_F_REQUEST.to_ne_bytes());
    message.extend_from_slice(&sequence.to_ne_bytes());
    message.extend_from_slice(&0u32.to_ne_bytes());
    // sdiag_family, sdiag_protocol, idiag_ext (1 << (INET_DIAG_INFO - 1)), pad, idiag_states.
    message.extend_from_slice(&[family, IPPROTO_TCP, 1 << (INET_DIAG_INFO - 1), 0]);
    message.extend_from_slice(&u32::MAX.to_ne_bytes());
    // inet_diag_sockid: the ports and addresses in network order, no interface, no cookie.
    message.extend_from_slice(&local.port().to_be_bytes());
    message.extend_from_slice(&peer.port().to_be_bytes());
    message.extend_from_slice(&address(local.ip()));
    message.extend_from_slice(&address(peer.ip()));
    message.extend_from_slice(&0u32.to_ne_bytes());
    message.extend_from_slice(&[0xFF; 8]);
    message
}

/// An address as `inet_diag_sockid` holds it: 16 bytes, an IPv4 address in the first four.
fn address(ip: IpAddr) -> [u8; 16] {
    let mut bytes = [0; 16];
    match ip {
        IpAddr::V4(v4) => bytes[..4].copy_from_slice(&v4.octets()),
        IpAddr::V6(v6) => bytes = v6.octets(),
    }
    bytes
}

/// What one datagram of the kernel's answers to [`request`] says.
#[derive(Debug, PartialEq)]
enum Answer {
    Sample(TcpSample),
    None,
    Stale,
}

fn answer(datagram: &[u8], sequence: u32, peer_port: u16) -> Answer {
    let u16_at = |bytes: &[u8], at: usize| {
        bytes
            .get(at..at + 2)
            .map_or(0, |b| u16::from_ne_bytes([b[0], b[1]]))
    };
    let u32_at = |bytes: &[u8], at: usize| {
        bytes
            .get(at..at + 4)
            .map_or(0, |b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
    };
    let mut rest = datagram;
    while rest.len() >= NLMSG_HEADER {
        let len = (u32_at(rest, 0) as usize).clamp(NLMSG_HEADER, rest.len());
        let (message, next) = rest.split_at(len);
        rest = next
            .get(len.next_multiple_of(4) - len..)
            .unwrap_or_default();
        if u32_at(message, 8) != sequence {
            return Answer::Stale;
        }
        match u16_at(message, 4) {
            SOCK_DIAG_BY_FAMILY => {
                let body = &message[NLMSG_HEADER..];
                let port = body.get(PEER_PORT_AT..PEER_PORT_AT + 2);
                let listener = body.get(STATE_AT) == Some(&TCP_LISTEN);
                if listener || port != Some(&peer_port.to_be_bytes()[..]) {
                    return Answer::None;
                }
                let Some(info) =
                    attribute(body.get(DIAG_MSG..).unwrap_or_default(), INET_DIAG_INFO)
                else {
                    return Answer::None;
                };
                return Answer::Sample(tcp_sample(info, u32_at(body, WQUEUE_AT)));
            }
            NLMSG_ERROR | NLMSG_DONE => return Answer::None,
            _ => {}
        }
    }
    Answer::None
}

/// The payload of the first attribute of `kind` among `attributes` (`struct rtattr`s).
fn attribute(mut attributes: &[u8], kind: u16) -> Option<&[u8]> {
    while attributes.len() >= 4 {
        let len = usize::from(u16::from_ne_bytes([attributes[0], attributes[1]]));
        let found = u16::from_ne_bytes([attributes[2], attributes[3]]);
        if len < 4 || len > attributes.len() {
            return None;
        }
        if found == kind {
            return Some(&attributes[4..len]);
        }
        attributes = attributes
            .get(len.next_multiple_of(4)..)
            .unwrap_or_default();
    }
    None
}

/// The fields of `struct tcp_info` that [`TcpSample`] keeps (linux/tcp.h offsets).
fn tcp_sample(info: &[u8], unacknowledged: u32) -> TcpSample {
    let u32_at = |at: usize| {
        info.get(at..at + 4)
            .map_or(0, |b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
    };
    let u64_at = |at: usize| {
        info.get(at..at + 8).map_or(0, |b| {
            u64::from_ne_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
        })
    };
    let (sent, retransmitted) = if info.len() >= 216 {
        (u64_at(200), u64_at(208))
    } else {
        (u64::from(u32_at(156)), u64::from(u32_at(100)))
    };
    TcpSample {
        rtt_us: u32_at(68),
        rttvar_us: u32_at(72),
        sent,
        retransmitted,
        unacknowledged,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::{Ipv4Addr, TcpListener, TcpStream};

    use super::*;

    #[test]
    fn the_kernel_tells_a_live_socket_s_round_trip_and_bytes() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, peer) = listener.accept().unwrap();
        server.write_all(&[7; 3000]).unwrap();
        client.write_all(b"ack").unwrap();
        let mut read = [0; 3000];
        client.read_exact(&mut read).unwrap();
        let mut diag = Diag::open().unwrap();
        let local = server.local_addr().unwrap();
        let sample = diag
            .query(local, peer)
            .unwrap()
            .expect("the socket is known");
        assert!(sample.rtt_us > 0, "{sample:?}");
        assert!(sample.sent >= 1, "{sample:?}");
        // A socket nobody holds is no answer.
        let gone = SocketAddr::from((Ipv4Addr::LOCALHOST, 1));
        assert_eq!(diag.query(local, gone).unwrap(), None);
    }
}
