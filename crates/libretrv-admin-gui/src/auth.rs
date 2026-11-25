//! Who may drive the GUI: whoever holds the token it printed at start.
//!
//! The admin socket already decides who may use trvd's admin methods, by the GUI process's
//! uid; this layer keeps everyone else who can reach the GUI's port, another user of the host or
//! a web page in the admin's browser, from borrowing that right.
//!
//! - The page and its files take the token as the cookie [`COOKIE_NAME`] (`HttpOnly`,
//!   `SameSite=Strict`), set once from the start link's `?token=`.
//! - Every API call takes it in the header [`TOKEN_HEADER`] too. A page of another origin cannot
//!   send that header without a CORS preflight, which this server never answers, and cannot read
//!   the token from this server's page, so it cannot make a call (CSRF).
//! - On a loopback address, the `Host` header must name the loopback address and the port the GUI
//!   listens on, so a name rebound to 127.0.0.1 (DNS rebinding) is refused; an `Origin` header,
//!   when sent, must be the same as the `Host`.
//!
//! Tokens are compared in constant time and never logged; [`Token`]'s `Debug` masks it.

use std::fmt;
use std::net::SocketAddr;

/// The cookie that carries the token for the page and its files.
pub const COOKIE_NAME: &str = "libretrv_admin_gui";

/// The header that carries the token on every API call (lower case).
pub const TOKEN_HEADER: &str = "x-trv-token";

const TOKEN_BYTES: usize = 32;

/// The secret that admits a browser: 32 random bytes in hex.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

/// The token could not be made: the system's random source failed.
#[derive(Debug, thiserror::Error)]
#[error("no randomness for the access token")]
pub struct RandomError;

impl Token {
    /// A fresh token from the system's random source.
    ///
    /// # Errors
    ///
    /// [`RandomError`] when the random source fails.
    pub fn random() -> Result<Self, RandomError> {
        let mut bytes = [0u8; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(|_| RandomError)?;
        Ok(Self(
            bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
        ))
    }

    /// The token as text, for the start link and the page.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `candidate` is this token, compared in constant time over the token's length.
    pub fn matches(&self, candidate: &str) -> bool {
        let (ours, theirs) = (self.0.as_bytes(), candidate.as_bytes());
        if ours.len() != theirs.len() {
            return false;
        }
        ours.iter()
            .zip(theirs)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

/// The token a `Cookie` header carries in [`COOKIE_NAME`], if any.
pub(crate) fn cookie_token(cookie: &str) -> Option<&str> {
    cookie.split(';').find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        (name == COOKIE_NAME).then_some(value)
    })
}

/// The `token` parameter of a query string, if any.
pub(crate) fn query_token(query: &str) -> Option<&str> {
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == "token").then_some(value)
    })
}

/// The `Set-Cookie` value that hands the token to the browser for this server's pages only.
pub(crate) fn set_cookie(token: &Token) -> String {
    format!(
        "{COOKIE_NAME}={}; Path=/; HttpOnly; SameSite=Strict",
        token.as_str()
    )
}

/// Whether the GUI may listen on `addr`: a loopback address always, any other only with
/// `--allow-remote`.
pub(crate) fn listen_allowed(addr: SocketAddr, allow_remote: bool) -> bool {
    addr.ip().is_loopback() || allow_remote
}

/// Whether a request's `Host` header fits the GUI listening on `local`.
///
/// With `allow_remote` any host is taken (the token still guards every call). Otherwise the
/// header must be present and name a loopback host (`127.0.0.1`, any `127.x.y.z`, `[::1]` or
/// `localhost`) with the port the GUI listens on.
pub(crate) fn host_allowed(host: Option<&str>, local: SocketAddr, allow_remote: bool) -> bool {
    if allow_remote {
        return true;
    }
    let Some(host) = host else {
        return false;
    };
    let Some((name, port)) = host.rsplit_once(':') else {
        return false;
    };
    if port.parse::<u16>().ok() != Some(local.port()) {
        return false;
    }
    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let name = name
        .strip_prefix('[')
        .and_then(|name| name.strip_suffix(']'))
        .unwrap_or(name);
    name.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Whether a request's `Origin` header, if sent, is this server's own: `http://` and its `Host`.
pub(crate) fn origin_allowed(origin: Option<&str>, host: Option<&str>) -> bool {
    match (origin, host) {
        (None, _) => true,
        (Some(origin), Some(host)) => origin
            .strip_prefix("http://")
            .is_some_and(|rest| rest.eq_ignore_ascii_case(host)),
        (Some(_), None) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_64_hex_digits_masked_in_debug_and_matched_exactly() {
        let token = Token::random().unwrap();
        assert_eq!(token.as_str().len(), 64);
        assert!(token.as_str().bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(token, Token::random().unwrap());
        assert_eq!(format!("{token:?}"), "Token(***)");
        assert!(token.matches(token.as_str()));
        assert!(!token.matches(""));
        assert!(!token.matches(&token.as_str()[..63]));
        let mut other = token.as_str().to_owned();
        let last = if other.ends_with('0') { "1" } else { "0" };
        other.replace_range(63.., last);
        assert!(!token.matches(&other));
        assert!(!token.matches(&format!("{}0", token.as_str())));
    }

    #[test]
    fn the_token_is_found_in_its_cookie_and_its_query_parameter_only() {
        assert_eq!(
            cookie_token("a=1; libretrv_admin_gui=abc; b=2"),
            Some("abc")
        );
        assert_eq!(cookie_token("xtrv_admin_gui=abc"), None);
        assert_eq!(cookie_token("a=1"), None);
        assert_eq!(query_token("x=1&token=abc"), Some("abc"));
        assert_eq!(query_token("xtoken=abc"), None);
        let token = Token::random().unwrap();
        let cookie = set_cookie(&token);
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        assert_eq!(
            cookie_token(cookie.split(';').next().unwrap()),
            Some(token.as_str())
        );
    }

    #[test]
    fn only_a_loopback_listen_address_is_taken_unless_remote_is_allowed() {
        let loopback: SocketAddr = "127.0.0.1:8790".parse().unwrap();
        let v6: SocketAddr = "[::1]:8790".parse().unwrap();
        let any: SocketAddr = "0.0.0.0:8790".parse().unwrap();
        let lan: SocketAddr = "192.168.1.5:8790".parse().unwrap();
        assert!(listen_allowed(loopback, false));
        assert!(listen_allowed(v6, false));
        assert!(!listen_allowed(any, false));
        assert!(!listen_allowed(lan, false));
        assert!(listen_allowed(lan, true));
    }

    #[test]
    fn a_host_header_must_name_loopback_and_the_port() {
        let local: SocketAddr = "127.0.0.1:8790".parse().unwrap();
        for host in [
            "127.0.0.1:8790",
            "localhost:8790",
            "LOCALHOST:8790",
            "[::1]:8790",
            "127.0.0.2:8790",
        ] {
            assert!(host_allowed(Some(host), local, false), "{host}");
        }
        for host in [
            "127.0.0.1:8791",
            "127.0.0.1",
            "evil.example:8790",
            "localhost.evil.example:8790",
            "192.168.1.5:8790",
            "",
        ] {
            assert!(!host_allowed(Some(host), local, false), "{host}");
        }
        assert!(!host_allowed(None, local, false));
        assert!(host_allowed(Some("evil.example:1"), local, true));
    }

    #[test]
    fn an_origin_must_be_the_host_itself() {
        let host = Some("127.0.0.1:8790");
        assert!(origin_allowed(None, host));
        assert!(origin_allowed(Some("http://127.0.0.1:8790"), host));
        assert!(!origin_allowed(Some("http://evil.example"), host));
        assert!(!origin_allowed(Some("https://127.0.0.1:8790"), host));
        assert!(!origin_allowed(Some("null"), host));
        assert!(!origin_allowed(Some("http://127.0.0.1:8790"), None));
    }
}
