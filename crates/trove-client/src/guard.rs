//! Destination guard: every TCP connection this crate opens goes to a loopback or private address.
//!
//! The runbooks promise that `trove-hc` never talks to the official servers
//! (`docs/07-test-client.md`, `docs/runbooks/S1-official-capture.md` "Never"). This module keeps
//! that promise in code. It is hard-coded on purpose: there is no flag, environment variable,
//! configuration field or feature that widens it.
//!
//! Allowed, judged on the address itself:
//!
//! - IPv4 loopback `127.0.0.0/8`;
//! - RFC 1918 private `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`;
//! - CGNAT shared address space `100.64.0.0/10` (WireGuard and Tailscale style overlays);
//! - IPv6 loopback `::1` and IPv6 unique local `fc00::/7`.
//!
//! Everything else is refused: unspecified, "this network", link-local, multicast, broadcast,
//! documentation and other reserved ranges get a rule of their own, and any remaining address is
//! refused as a public address. An IPv4-mapped IPv6 address (`::ffff:a.b.c.d`) is judged by its
//! IPv4 address and connected to as IPv4. Port 0 is refused.
//!
//! Host names are resolved once. Every address they resolve to must pass, and the connection goes
//! to one of exactly those checked addresses, so a second lookup cannot redirect it. The only way
//! to open a connection in this crate is the crate-private `connect`, which takes a [`CheckedTarget`]; nothing
//! outside this module can build one without passing the checks. A test in `tests/no_bypass.rs`
//! fails if any other source file of the crate opens sockets itself.
//!
//! Refusals name the rule that refused the address, so a user can see why. Error messages quote
//! the address (never secret) cut to a bounded length, because a world address can come from a
//! hostile server.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use ipnet::{Ipv4Net, Ipv6Net};
use tokio::net::TcpStream;

/// What the allowed set is, for error messages.
pub const ALLOWED_SUMMARY: &str = "trove-client only connects to loopback, RFC 1918 private, \
     CGNAT 100.64.0.0/10, IPv6 loopback ::1 and IPv6 unique local fc00::/7 addresses";

/// The rule that refuses a port of 0.
pub const RULE_PORT_ZERO: &str = "port 0";

/// The rule for an IPv4 address no table entry covers.
pub const RULE_PUBLIC_V4: &str = "public (globally routed) IPv4 address";

/// The rule for an IPv6 address no table entry covers.
pub const RULE_PUBLIC_V6: &str = "public (globally routed) IPv6 address";

/// Longest host name accepted (RFC 1035 limit for a dotted name).
const MAX_HOST_LEN: usize = 253;

/// Longest input quoted in an error message.
const MAX_QUOTED: usize = 96;

struct V4Rule {
    net: Ipv4Net,
    allowed: bool,
    rule: &'static str,
}

struct V6Rule {
    net: Ipv6Net,
    allowed: bool,
    rule: &'static str,
}

const fn v4(a: u8, b: u8, c: u8, d: u8, prefix: u8, allowed: bool, rule: &'static str) -> V4Rule {
    V4Rule {
        net: Ipv4Net::new_assert(Ipv4Addr::new(a, b, c, d), prefix),
        allowed,
        rule,
    }
}

const fn v6(segments: [u16; 8], prefix: u8, allowed: bool, rule: &'static str) -> V6Rule {
    let [a, b, c, d, e, f, g, h] = segments;
    V6Rule {
        net: Ipv6Net::new_assert(Ipv6Addr::new(a, b, c, d, e, f, g, h), prefix),
        allowed,
        rule,
    }
}

/// IPv4 rules, first match wins: more specific entries come before the ranges that contain them.
const V4_RULES: &[V4Rule] = &[
    v4(0, 0, 0, 0, 32, false, "unspecified address 0.0.0.0"),
    v4(0, 0, 0, 0, 8, false, "\"this network\" 0.0.0.0/8"),
    v4(127, 0, 0, 0, 8, true, "loopback 127.0.0.0/8"),
    v4(10, 0, 0, 0, 8, true, "RFC 1918 private 10.0.0.0/8"),
    v4(172, 16, 0, 0, 12, true, "RFC 1918 private 172.16.0.0/12"),
    v4(192, 168, 0, 0, 16, true, "RFC 1918 private 192.168.0.0/16"),
    v4(
        100,
        64,
        0,
        0,
        10,
        true,
        "CGNAT shared address space 100.64.0.0/10",
    ),
    v4(169, 254, 0, 0, 16, false, "link-local 169.254.0.0/16"),
    v4(224, 0, 0, 0, 4, false, "multicast 224.0.0.0/4"),
    v4(
        255,
        255,
        255,
        255,
        32,
        false,
        "limited broadcast 255.255.255.255",
    ),
    v4(240, 0, 0, 0, 4, false, "reserved 240.0.0.0/4"),
    v4(
        192,
        0,
        2,
        0,
        24,
        false,
        "documentation TEST-NET-1 192.0.2.0/24",
    ),
    v4(
        198,
        51,
        100,
        0,
        24,
        false,
        "documentation TEST-NET-2 198.51.100.0/24",
    ),
    v4(
        203,
        0,
        113,
        0,
        24,
        false,
        "documentation TEST-NET-3 203.0.113.0/24",
    ),
    v4(
        192,
        0,
        0,
        0,
        24,
        false,
        "IETF protocol assignments 192.0.0.0/24",
    ),
    v4(198, 18, 0, 0, 15, false, "benchmarking 198.18.0.0/15"),
    v4(
        192,
        88,
        99,
        0,
        24,
        false,
        "6to4 relay anycast 192.88.99.0/24",
    ),
];

/// IPv6 rules, first match wins. IPv4-mapped addresses never reach this table.
const V6_RULES: &[V6Rule] = &[
    v6(
        [0, 0, 0, 0, 0, 0, 0, 0],
        128,
        false,
        "unspecified address ::",
    ),
    v6([0, 0, 0, 0, 0, 0, 0, 1], 128, true, "IPv6 loopback ::1"),
    v6(
        [0, 0, 0, 0, 0, 0, 0, 0],
        96,
        false,
        "IPv4-compatible IPv6 ::/96 (deprecated)",
    ),
    v6(
        [0xfc00, 0, 0, 0, 0, 0, 0, 0],
        7,
        true,
        "IPv6 unique local fc00::/7",
    ),
    v6(
        [0xfe80, 0, 0, 0, 0, 0, 0, 0],
        10,
        false,
        "IPv6 link-local fe80::/10",
    ),
    v6(
        [0xfec0, 0, 0, 0, 0, 0, 0, 0],
        10,
        false,
        "IPv6 site-local fec0::/10 (deprecated)",
    ),
    v6(
        [0xff00, 0, 0, 0, 0, 0, 0, 0],
        8,
        false,
        "IPv6 multicast ff00::/8",
    ),
    v6(
        [0x2001, 0x0db8, 0, 0, 0, 0, 0, 0],
        32,
        false,
        "IPv6 documentation 2001:db8::/32",
    ),
    v6(
        [0x3fff, 0, 0, 0, 0, 0, 0, 0],
        20,
        false,
        "IPv6 documentation 3fff::/20",
    ),
    v6(
        [0x0064, 0xff9b, 0, 0, 0, 0, 0, 0],
        96,
        false,
        "NAT64 64:ff9b::/96 (embeds a public IPv4 address)",
    ),
    v6(
        [0x0064, 0xff9b, 1, 0, 0, 0, 0, 0],
        48,
        false,
        "local-use NAT64 64:ff9b:1::/48",
    ),
    v6(
        [0x0100, 0, 0, 0, 0, 0, 0, 0],
        64,
        false,
        "IPv6 discard-only 100::/64",
    ),
    v6([0x2001, 0, 0, 0, 0, 0, 0, 0], 32, false, "Teredo 2001::/32"),
    v6([0x2002, 0, 0, 0, 0, 0, 0, 0], 16, false, "6to4 2002::/16"),
];

/// The guard's decision about one IP address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    /// Whether a connection may go there.
    pub allowed: bool,
    /// The rule that decided.
    pub rule: &'static str,
    /// The address the rules were applied to: the IPv4 address of an IPv4-mapped IPv6 address,
    /// otherwise the address itself.
    pub judged: IpAddr,
}

/// Judges one IP address. Pure; never touches the network.
#[must_use]
pub fn judge(ip: IpAddr) -> Verdict {
    let judged = ip.to_canonical();
    let (allowed, rule) = match judged {
        IpAddr::V4(v4) => V4_RULES
            .iter()
            .find(|r| r.net.contains(&v4))
            .map_or((false, RULE_PUBLIC_V4), |r| (r.allowed, r.rule)),
        IpAddr::V6(v6) => V6_RULES
            .iter()
            .find(|r| r.net.contains(&v6))
            .map_or((false, RULE_PUBLIC_V6), |r| (r.allowed, r.rule)),
    };
    Verdict {
        allowed,
        rule,
        judged,
    }
}

/// A destination the guard refused, or a destination that could not be judged.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GuardError {
    /// The address is outside the allowed ranges.
    #[error("{}", refusal_text(.target, *.addr, *.judged, .rule))]
    Refused {
        /// The destination as given (an address or `host:port`), cut to a bounded length.
        target: String,
        /// The refused address.
        addr: IpAddr,
        /// The address the rules were applied to (differs for IPv4-mapped IPv6).
        judged: IpAddr,
        /// The rule that refused it.
        rule: &'static str,
    },
    /// The port is 0.
    #[error("destination {target} refused by rule `{RULE_PORT_ZERO}`; {ALLOWED_SUMMARY}")]
    PortZero {
        /// The destination as given, cut to a bounded length.
        target: String,
    },
    /// The text is not `ip:port`, `[ipv6]:port` or `host:port`.
    #[error(
        "`{target}` is not a destination of the form ip:port, [ipv6]:port or host:port ({reason})"
    )]
    Malformed {
        /// The text, cut to a bounded length.
        target: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// The host name did not resolve.
    #[error("cannot resolve {target}: {source}")]
    Resolve {
        /// The destination, cut to a bounded length.
        target: String,
        /// The resolver's error.
        #[source]
        source: std::io::Error,
    },
    /// The host name resolved to no address at all.
    #[error("{target} resolves to no address")]
    NoAddresses {
        /// The destination, cut to a bounded length.
        target: String,
    },
    /// Resolving the host name took longer than allowed.
    #[error("resolving {target} took longer than {}s", .after.as_secs_f32())]
    ResolveTimeout {
        /// The destination, cut to a bounded length.
        target: String,
        /// The limit.
        after: Duration,
    },
}

impl GuardError {
    /// The rule that refused the destination, if a rule did.
    #[must_use]
    pub fn rule(&self) -> Option<&'static str> {
        match self {
            Self::Refused { rule, .. } => Some(rule),
            Self::PortZero { .. } => Some(RULE_PORT_ZERO),
            _ => None,
        }
    }
}

fn refusal_text(target: &str, addr: IpAddr, judged: IpAddr, rule: &str) -> String {
    let what = if target == addr.to_string() {
        format!("destination {target}")
    } else {
        format!("destination {target} (address {addr})")
    };
    let mapped = if judged == addr {
        String::new()
    } else {
        format!(", judged as its IPv4 address {judged}")
    };
    format!("{what} refused by rule `{rule}`{mapped}; {ALLOWED_SUMMARY}")
}

/// Cuts untrusted text for an error message.
fn quote(text: &str) -> String {
    if text.len() <= MAX_QUOTED {
        return text.to_owned();
    }
    let mut end = MAX_QUOTED;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

/// Applies the guard to one IP address.
///
/// # Errors
///
/// [`GuardError::Refused`] naming the rule.
pub fn check_ip(ip: IpAddr) -> Result<Verdict, GuardError> {
    let verdict = judge(ip);
    if verdict.allowed {
        Ok(verdict)
    } else {
        Err(GuardError::Refused {
            target: ip.to_string(),
            addr: ip,
            judged: verdict.judged,
            rule: verdict.rule,
        })
    }
}

/// A socket address the guard allowed. Only this module can build one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CheckedAddr {
    addr: SocketAddr,
    rule: &'static str,
}

impl CheckedAddr {
    /// The address, IPv4 for an IPv4-mapped input.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The rule that allowed it.
    #[must_use]
    pub fn rule(&self) -> &'static str {
        self.rule
    }
}

impl fmt::Display for CheckedAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.addr.fmt(f)
    }
}

/// Applies the guard to a socket address.
///
/// # Errors
///
/// [`GuardError::Refused`] naming the rule, or [`GuardError::PortZero`].
pub fn check_socket_addr(addr: SocketAddr) -> Result<CheckedAddr, GuardError> {
    check_one(&addr.to_string(), addr)
}

fn check_one(target: &str, addr: SocketAddr) -> Result<CheckedAddr, GuardError> {
    let verdict = judge(addr.ip());
    if !verdict.allowed {
        return Err(GuardError::Refused {
            target: quote(target),
            addr: addr.ip(),
            judged: verdict.judged,
            rule: verdict.rule,
        });
    }
    if addr.port() == 0 {
        return Err(GuardError::PortZero {
            target: quote(target),
        });
    }
    Ok(CheckedAddr {
        addr: SocketAddr::new(verdict.judged, addr.port()),
        rule: verdict.rule,
    })
}

/// A destination whose every address passed the guard: the only thing the crate's connect
/// function accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedTarget {
    display: String,
    addrs: Vec<CheckedAddr>,
}

impl CheckedTarget {
    /// The destination as given (`ip:port` or `host:port`), cut to a bounded length.
    #[must_use]
    pub fn display(&self) -> &str {
        &self.display
    }

    /// The checked addresses, in resolver order, without duplicates; never empty.
    #[must_use]
    pub fn addrs(&self) -> &[CheckedAddr] {
        &self.addrs
    }
}

impl fmt::Display for CheckedTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display)
    }
}

impl From<CheckedAddr> for CheckedTarget {
    fn from(addr: CheckedAddr) -> Self {
        Self {
            display: addr.addr.to_string(),
            addrs: vec![addr],
        }
    }
}

/// Applies the guard to the result of resolving `target`: every address must pass.
///
/// This is the pure half of [`resolve`], public so that the rule "all resolved addresses must
/// pass" can be tested without a resolver.
///
/// # Errors
///
/// [`GuardError::NoAddresses`] for an empty list, otherwise the error for the first address
/// that fails.
pub fn check_resolved(
    target: &str,
    addrs: impl IntoIterator<Item = SocketAddr>,
) -> Result<CheckedTarget, GuardError> {
    let mut checked: Vec<CheckedAddr> = Vec::new();
    for addr in addrs {
        let ok = check_one(target, addr)?;
        if !checked.contains(&ok) {
            checked.push(ok);
        }
    }
    if checked.is_empty() {
        return Err(GuardError::NoAddresses {
            target: quote(target),
        });
    }
    Ok(CheckedTarget {
        display: quote(target),
        addrs: checked,
    })
}

/// A host: an IP literal or a DNS name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(untagged)]
pub enum Host {
    /// An IP address literal.
    Ip(IpAddr),
    /// A DNS host name (letters, digits, `-` and `.`).
    Name(String),
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ip(IpAddr::V6(v6)) => write!(f, "[{v6}]"),
            Self::Ip(ip) => ip.fmt(f),
            Self::Name(name) => f.write_str(name),
        }
    }
}

/// Whether `name` is a plausible DNS host name: 1 to 253 bytes of dot-separated labels of 1 to
/// 63 letters, digits and hyphens, not starting or ending with a hyphen, and not all digits (an
/// all-numeric name looks like IPv4 shorthand such as `127.1`, which resolvers expand).
#[must_use]
pub fn is_host_name(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.len() > MAX_HOST_LEN {
        return false;
    }
    let labels_ok = name.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    labels_ok && !name.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

/// Parses `ip:port`, `[ipv6]:port` or `host:port`. Never resolves anything.
///
/// # Errors
///
/// [`GuardError::Malformed`].
pub fn parse_target(text: &str) -> Result<(Host, u16), GuardError> {
    let text = text.trim();
    if let Ok(addr) = text.parse::<SocketAddr>() {
        return Ok((Host::Ip(addr.ip()), addr.port()));
    }
    let malformed = |reason| GuardError::Malformed {
        target: quote(text),
        reason,
    };
    let (host, port) = text.rsplit_once(':').ok_or_else(|| malformed("no :port"))?;
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(malformed("the port is not a number"));
    }
    let port: u16 = port
        .parse()
        .map_err(|_| malformed("the port is above 65535"))?;
    if host.parse::<IpAddr>().is_ok() {
        // A bare IPv6 address with a port must be bracketed.
        return Err(malformed(
            "an IPv6 address with a port must be written [addr]:port",
        ));
    }
    if !is_host_name(host) {
        return Err(malformed("not an IP address or host name"));
    }
    Ok((Host::Name(host.to_owned()), port))
}

/// Parses and checks a destination, resolving a host name once.
///
/// IP literals are checked without any lookup. A host name goes to the system resolver once,
/// with `timeout`; every address it returns must pass.
///
/// # Errors
///
/// Any [`GuardError`].
pub async fn resolve(text: &str, timeout: Duration) -> Result<CheckedTarget, GuardError> {
    let (host, port) = parse_target(text)?;
    resolve_host(&host, port, timeout).await
}

/// Checks `host:port`, resolving a host name once.
///
/// # Errors
///
/// Any [`GuardError`].
pub async fn resolve_host(
    host: &Host,
    port: u16,
    timeout: Duration,
) -> Result<CheckedTarget, GuardError> {
    let target = format!("{host}:{port}");
    match host {
        Host::Ip(ip) => check_resolved(&target, [SocketAddr::new(*ip, port)]),
        Host::Name(name) => {
            if !is_host_name(name) {
                return Err(GuardError::Malformed {
                    target: quote(&target),
                    reason: "not an IP address or host name",
                });
            }
            let lookup = tokio::net::lookup_host((name.as_str(), port));
            let addrs = match tokio::time::timeout(timeout, lookup).await {
                Ok(Ok(addrs)) => addrs.collect::<Vec<_>>(),
                Ok(Err(source)) => {
                    return Err(GuardError::Resolve {
                        target: quote(&target),
                        source,
                    });
                }
                Err(_) => {
                    return Err(GuardError::ResolveTimeout {
                        target: quote(&target),
                        after: timeout,
                    });
                }
            };
            let checked = check_resolved(&target, addrs)?;
            tracing::debug!(
                target = %checked.display(),
                addresses = checked.addrs().len(),
                "host name resolved and every address passed the guard"
            );
            Ok(checked)
        }
    }
}

/// Opens a TCP connection to one of the checked addresses, trying them in order, each with
/// `timeout`. This is the only place in the crate that opens sockets.
pub(crate) async fn connect(
    target: &CheckedTarget,
    timeout: Duration,
) -> std::io::Result<(TcpStream, CheckedAddr)> {
    let mut last_error = None;
    for checked in &target.addrs {
        // The rules are applied again right before the connect: CheckedAddr can only come from
        // this module, but the check is cheap and keeps the promise local to this function.
        if !judge(checked.addr.ip()).allowed || checked.addr.port() == 0 {
            last_error = Some(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "destination refused by the guard",
            ));
            continue;
        }
        match tokio::time::timeout(timeout, TcpStream::connect(checked.addr)).await {
            Ok(Ok(stream)) => {
                // Small frames go out at once; the protocol is request and response.
                let _ = stream.set_nodelay(true);
                return Ok((stream, *checked));
            }
            Ok(Err(error)) => last_error = Some(error),
            Err(_) => {
                last_error = Some(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("connect timed out after {}s", timeout.as_secs_f32()),
                ));
            }
        }
    }
    Err(last_error
        .unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no address")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("test address")
    }

    fn allowed(text: &str) -> bool {
        judge(ip(text)).allowed
    }

    fn rule(text: &str) -> &'static str {
        judge(ip(text)).rule
    }

    #[test]
    fn official_addresses_are_refused() {
        // An official game server and the anti-cheat endpoint (docs/03 section 2.5).
        for official in ["51.77.91.76", "13.115.152.46"] {
            let verdict = judge(ip(official));
            assert!(!verdict.allowed, "{official}");
            assert_eq!(verdict.rule, RULE_PUBLIC_V4);
            let err = check_ip(ip(official)).expect_err("refused");
            let text = err.to_string();
            assert!(
                text.contains(official) && text.contains(RULE_PUBLIC_V4),
                "{text}"
            );
            assert_eq!(err.rule(), Some(RULE_PUBLIC_V4));
            let err = check_socket_addr(SocketAddr::new(ip(official), 6560)).expect_err("refused");
            assert_eq!(err.rule(), Some(RULE_PUBLIC_V4));
            // Mapped into IPv6 they are judged by the IPv4 address.
            let mapped = format!("::ffff:{official}");
            let verdict = judge(ip(&mapped));
            assert!(!verdict.allowed);
            assert_eq!(verdict.judged, ip(official));
            let text = check_ip(ip(&mapped)).expect_err("refused").to_string();
            assert!(text.contains("judged as its IPv4 address"), "{text}");
            // Behind NAT64 they are refused too.
            assert!(!allowed(&format!("64:ff9b::{official}")));
        }
    }

    #[test]
    fn allowed_ranges_and_their_edges() {
        for (inside, outside) in [
            ("127.0.0.1", "126.255.255.255"),
            ("127.255.255.255", "128.0.0.0"),
            ("10.0.0.0", "9.255.255.255"),
            ("10.255.255.255", "11.0.0.0"),
            ("172.16.0.0", "172.15.255.255"),
            ("172.31.255.255", "172.32.0.0"),
            ("192.168.0.0", "192.167.255.255"),
            ("192.168.255.255", "192.169.0.0"),
            ("100.64.0.0", "100.63.255.255"),
            ("100.127.255.255", "100.128.0.0"),
            ("::1", "::2"),
            ("fc00::", "fbff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"),
            ("fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff", "fe00::"),
        ] {
            assert!(allowed(inside), "{inside} should pass");
            assert!(!allowed(outside), "{outside} should be refused");
        }
        assert_eq!(rule("10.1.2.3"), "RFC 1918 private 10.0.0.0/8");
        assert_eq!(
            rule("100.100.1.1"),
            "CGNAT shared address space 100.64.0.0/10"
        );
        assert_eq!(rule("fd12:3456::1"), "IPv6 unique local fc00::/7");
    }

    #[test]
    fn special_ranges_name_their_rule() {
        for (addr, expected) in [
            ("0.0.0.0", "unspecified address 0.0.0.0"),
            ("0.1.2.3", "\"this network\" 0.0.0.0/8"),
            ("169.254.1.1", "link-local 169.254.0.0/16"),
            ("224.0.0.1", "multicast 224.0.0.0/4"),
            ("239.255.255.250", "multicast 224.0.0.0/4"),
            ("255.255.255.255", "limited broadcast 255.255.255.255"),
            ("240.0.0.1", "reserved 240.0.0.0/4"),
            ("192.0.2.10", "documentation TEST-NET-1 192.0.2.0/24"),
            ("198.51.100.7", "documentation TEST-NET-2 198.51.100.0/24"),
            ("203.0.113.9", "documentation TEST-NET-3 203.0.113.0/24"),
            ("192.0.0.8", "IETF protocol assignments 192.0.0.0/24"),
            ("198.18.0.1", "benchmarking 198.18.0.0/15"),
            ("8.8.8.8", RULE_PUBLIC_V4),
            ("::", "unspecified address ::"),
            ("::7f00:1", "IPv4-compatible IPv6 ::/96 (deprecated)"),
            ("fe80::1", "IPv6 link-local fe80::/10"),
            ("fec0::1", "IPv6 site-local fec0::/10 (deprecated)"),
            ("ff02::1", "IPv6 multicast ff00::/8"),
            ("2001:db8::1", "IPv6 documentation 2001:db8::/32"),
            ("3fff::1", "IPv6 documentation 3fff::/20"),
            ("2002:334d:5b4c::1", "6to4 2002::/16"),
            ("2001:0:4136:e378::1", "Teredo 2001::/32"),
            ("100::1", "IPv6 discard-only 100::/64"),
            ("2a00:1450:4001::1", RULE_PUBLIC_V6),
        ] {
            let verdict = judge(ip(addr));
            assert!(!verdict.allowed, "{addr} should be refused");
            assert_eq!(verdict.rule, expected, "{addr}");
        }
    }

    #[test]
    fn ipv4_mapped_addresses_are_judged_and_connected_as_ipv4() {
        let checked =
            check_socket_addr("[::ffff:127.0.0.1]:6560".parse().expect("addr")).expect("loopback");
        assert_eq!(
            checked.addr(),
            "127.0.0.1:6560".parse::<SocketAddr>().expect("addr")
        );
        assert_eq!(checked.rule(), "loopback 127.0.0.0/8");
        assert!(allowed("::ffff:192.168.1.20"));
        assert!(!allowed("::ffff:169.254.0.1"));
        assert_eq!(rule("::ffff:0.0.0.0"), "unspecified address 0.0.0.0");
    }

    #[test]
    fn port_zero_is_refused() {
        let err = check_socket_addr("127.0.0.1:0".parse().expect("addr")).expect_err("port 0");
        assert_eq!(err.rule(), Some(RULE_PORT_ZERO));
    }

    #[test]
    fn every_resolved_address_must_pass() {
        let good: SocketAddr = "127.0.0.1:6560".parse().expect("addr");
        let also_good: SocketAddr = "[::1]:6560".parse().expect("addr");
        let bad: SocketAddr = "51.77.91.76:6560".parse().expect("addr");
        let target = check_resolved("trove.example:6560", [good, also_good, good]).expect("ok");
        assert_eq!(target.addrs().len(), 2, "duplicates are dropped");
        let err = check_resolved("trove.example:6560", [good, bad]).expect_err("one is public");
        assert_eq!(err.rule(), Some(RULE_PUBLIC_V4));
        let text = err.to_string();
        assert!(
            text.contains("trove.example:6560") && text.contains("51.77.91.76"),
            "{text}"
        );
        let err = check_resolved("trove.example:6560", []).expect_err("empty");
        assert!(matches!(err, GuardError::NoAddresses { .. }));
    }

    #[test]
    fn target_parsing() {
        assert_eq!(
            parse_target("127.0.0.1:6560").expect("v4"),
            (Host::Ip(ip("127.0.0.1")), 6560)
        );
        assert_eq!(
            parse_target("[::1]:7").expect("v6"),
            (Host::Ip(ip("::1")), 7)
        );
        assert_eq!(
            parse_target(" troveps.lan:6560 ").expect("name"),
            (Host::Name("troveps.lan".to_owned()), 6560)
        );
        for bad in [
            "127.0.0.1",
            "::1:6560",
            "host:",
            "host:http",
            "host:65536",
            ":6560",
            "bad_name:1",
            "-bad.example:1",
            "127.1:6560",
            "",
        ] {
            assert!(
                matches!(parse_target(bad), Err(GuardError::Malformed { .. })),
                "{bad:?} should not parse"
            );
        }
        let long = format!("{}:1", "a".repeat(400));
        let text = parse_target(&long).expect_err("too long").to_string();
        assert!(text.len() < 300, "error text is bounded: {}", text.len());
    }

    #[tokio::test]
    async fn literal_destinations_never_reach_a_resolver() {
        let err = resolve("51.77.91.76:6560", Duration::from_millis(1))
            .await
            .expect_err("public");
        assert_eq!(err.rule(), Some(RULE_PUBLIC_V4));
        let err = resolve("13.115.152.46:80", Duration::from_millis(1))
            .await
            .expect_err("public");
        assert_eq!(err.rule(), Some(RULE_PUBLIC_V4));
        let ok = resolve("127.0.0.1:6560", Duration::from_millis(1))
            .await
            .expect("loopback");
        assert_eq!(ok.addrs().len(), 1);
        assert_eq!(ok.to_string(), "127.0.0.1:6560");
    }
}
