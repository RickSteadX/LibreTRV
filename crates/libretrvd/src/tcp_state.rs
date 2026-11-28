//! What the kernel knows of one of trvd's TCP connections: the bytes trvd wrote that the peer has
//! not acknowledged yet, and the smoothed round trip. Read through the kernel's socket
//! diagnostics (`NETLINK_SOCK_DIAG`, `inet_diag`, what `ss` reads), one exact lookup by the
//! connection's addresses, over socket2's safe API. Linux only: elsewhere, or where the kernel
//! refuses (no `inet_diag`, a sandbox without netlink sockets), [`Probe::open`] or
//! [`Probe::state`] give `None` and the callers keep their fixed timings.

use std::io::Read;
use std::net::SocketAddr;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};

/// One connection's state ([`Probe::state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TcpState {
    /// Bytes written and not acknowledged yet, those not sent included (`write_seq - snd_una`).
    pub(crate) unacked: u32,
    /// The smoothed round trip (`tcpi_rtt`).
    pub(crate) rtt: Duration,
}

/// Asks the kernel for the state of the connection between `local` and `peer` (module docs).
pub(crate) struct Probe {
    socket: Socket,
    local: SocketAddr,
    peer: SocketAddr,
    seq: u32,
}

/// Linux's `AF_NETLINK` and `NETLINK_SOCK_DIAG`.
const AF_NETLINK: i32 = 16;
const NETLINK_SOCK_DIAG: i32 = 4;
/// `SOCK_DIAG_BY_FAMILY`, the request and answer type; `NLMSG_ERROR`.
const SOCK_DIAG_BY_FAMILY: u16 = 20;
/// `NLM_F_REQUEST`, without `NLM_F_DUMP`: one socket, looked up by its addresses.
const NLM_F_REQUEST: u16 = 1;
/// `AF_INET`, `AF_INET6`, `IPPROTO_TCP`.
const AF_INET: u8 = 2;
const AF_INET6: u8 = 10;
const IPPROTO_TCP: u8 = 6;
/// `INET_DIAG_INFO`: the answer carries `struct tcp_info`.
const INET_DIAG_INFO: u16 = 2;
/// `struct nlmsghdr` and `struct inet_diag_msg`, in bytes.
const HEADER: usize = 16;
const DIAG_MSG: usize = 72;
/// Offsets in `struct inet_diag_msg` of `idiag_wqueue`, and in `struct tcp_info` of `tcpi_rtt`.
const WQUEUE_AT: usize = 60;
const RTT_AT: usize = 68;

impl Probe {
    /// A probe of the connection between `local` and `peer`, as the connection's own socket sees
    /// them; `None` where the kernel gives no netlink socket.
    pub(crate) fn open(local: SocketAddr, peer: SocketAddr) -> Option<Self> {
        let socket = Socket::new(
            Domain::from(AF_NETLINK),
            Type::DGRAM,
            Some(Protocol::from(NETLINK_SOCK_DIAG)),
        )
        .ok()?;
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .ok()?;
        Some(Self {
            socket,
            local,
            peer,
            seq: 0,
        })
    }

    /// The connection's state now; `None` when the kernel does not answer or no longer knows it.
    pub(crate) fn state(&mut self) -> Option<TcpState> {
        self.seq = self.seq.wrapping_add(1);
        self.socket
            .send(&request(self.local, self.peer, self.seq))
            .ok()?;
        let mut answer = [0u8; 1024];
        let len = (&self.socket).read(&mut answer).ok()?;
        parse(answer.get(..len)?, self.seq)
    }
}

/// The `SOCK_DIAG_BY_FAMILY` request for the TCP connection between `local` and `peer`, with
/// `tcp_info`.
fn request(local: SocketAddr, peer: SocketAddr, seq: u32) -> Vec<u8> {
    let family = if local.is_ipv4() { AF_INET } else { AF_INET6 };
    let mut out = Vec::with_capacity(HEADER + 56);
    out.extend_from_slice(&((HEADER + 56) as u32).to_ne_bytes());
    out.extend_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    out.extend_from_slice(&NLM_F_REQUEST.to_ne_bytes());
    out.extend_from_slice(&seq.to_ne_bytes());
    out.extend_from_slice(&0u32.to_ne_bytes());
    // struct inet_diag_req_v2: family, protocol, extensions, pad, states.
    out.extend_from_slice(&[family, IPPROTO_TCP, 1 << (INET_DIAG_INFO - 1), 0]);
    out.extend_from_slice(&u32::MAX.to_ne_bytes());
    // struct inet_diag_sockid: ports and addresses in network order, any interface, no cookie.
    out.extend_from_slice(&local.port().to_be_bytes());
    out.extend_from_slice(&peer.port().to_be_bytes());
    for addr in [local, peer] {
        let mut bytes = [0u8; 16];
        match addr {
            SocketAddr::V4(v4) => bytes[..4].copy_from_slice(&v4.ip().octets()),
            SocketAddr::V6(v6) => bytes = v6.ip().octets(),
        }
        out.extend_from_slice(&bytes);
    }
    out.extend_from_slice(&0u32.to_ne_bytes());
    out.extend_from_slice(&u32::MAX.to_ne_bytes());
    out.extend_from_slice(&u32::MAX.to_ne_bytes());
    out
}

/// The state in the kernel's answer `bytes` to the request `seq`; `None` for an error answer
/// (the connection is gone) or anything else.
fn parse(bytes: &[u8], seq: u32) -> Option<TcpState> {
    let u16_at = |at: usize| Some(u16::from_ne_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let len = usize::try_from(u32_at(0)?).ok()?.min(bytes.len());
    if u16_at(4)? != SOCK_DIAG_BY_FAMILY || u32_at(8)? != seq || len < HEADER + DIAG_MSG {
        return None;
    }
    let unacked = u32_at(HEADER + WQUEUE_AT)?;
    // The attributes after the message: {u16 length, u16 type, data}, each 4-aligned.
    let mut at = HEADER + DIAG_MSG;
    while at + 4 <= len {
        let size = usize::from(u16_at(at)?);
        if size < 4 {
            return None;
        }
        if u16_at(at + 2)? & 0x3FFF == INET_DIAG_INFO && size >= 4 + RTT_AT + 4 {
            let rtt = u32_at(at + 4 + RTT_AT)?;
            return Some(TcpState {
                unacked,
                rtt: Duration::from_micros(u64::from(rtt)),
            });
        }
        at += size.next_multiple_of(4);
    }
    None
}

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;

    use super::*;

    #[test]
    fn the_kernel_tells_the_unacknowledged_bytes_and_the_round_trip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        // A reader with a small window, which reads nothing at first.
        let reader = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
        reader.set_recv_buffer_size(4096).unwrap();
        reader
            .connect(&listener.local_addr().unwrap().into())
            .unwrap();
        let mut reader: TcpStream = reader.into();
        let (mut writer, _) = listener.accept().unwrap();
        let Some(mut probe) =
            Probe::open(writer.local_addr().unwrap(), writer.peer_addr().unwrap())
        else {
            eprintln!("no netlink socket here; the callers keep their fixed timings");
            return;
        };
        let Some(idle) = probe.state() else {
            eprintln!("no inet_diag here; the callers keep their fixed timings");
            return;
        };
        assert_eq!(idle.unacked, 0);
        // Written past the reader's window: the rest waits, unacknowledged.
        writer.set_nonblocking(true).unwrap();
        let mut written = 0usize;
        loop {
            match writer.write(&[7u8; 65536]) {
                Ok(n) => written += n,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => panic!("{error}"),
            }
        }
        let waiting = probe.state().unwrap();
        assert!(waiting.unacked > 0 && waiting.unacked as usize <= written);
        assert!(waiting.rtt < Duration::from_secs(1));
        // Once the reader took it all, nothing is left unacknowledged.
        let mut read = 0usize;
        let mut buf = vec![0u8; 65536];
        while read < written {
            read += reader.read(&mut buf).unwrap();
        }
        let start = Instant::now();
        while probe.state().unwrap().unacked > 0 {
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "never acknowledged"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // A connection the kernel does not know gives nothing.
        let gone: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let mut stranger = Probe::open(gone, gone).unwrap();
        assert_eq!(stranger.state(), None);
    }

    #[test]
    fn a_short_or_foreign_answer_gives_nothing() {
        assert_eq!(parse(&[], 1), None);
        let mut answer = vec![0u8; HEADER + DIAG_MSG + 4 + 104];
        let len = answer.len() as u32;
        answer[..4].copy_from_slice(&len.to_ne_bytes());
        answer[4..6].copy_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
        answer[8..12].copy_from_slice(&5u32.to_ne_bytes());
        answer[HEADER + WQUEUE_AT..][..4].copy_from_slice(&300u32.to_ne_bytes());
        let attr = HEADER + DIAG_MSG;
        answer[attr..attr + 2].copy_from_slice(&108u16.to_ne_bytes());
        answer[attr + 2..attr + 4].copy_from_slice(&INET_DIAG_INFO.to_ne_bytes());
        answer[attr + 4 + RTT_AT..][..4].copy_from_slice(&1500u32.to_ne_bytes());
        let state = TcpState {
            unacked: 300,
            rtt: Duration::from_micros(1500),
        };
        assert_eq!(parse(&answer, 5), Some(state));
        assert_eq!(parse(&answer, 6), None, "another request's answer");
        assert_eq!(parse(&answer[..HEADER + DIAG_MSG], 5), None, "no tcp_info");
    }
}
