//! The little HTTP/1.1 that trv-admin-gui and trvd's login endpoint speak: one request per
//! connection, a head of at most [`MAX_HEAD_BYTES`], a body only by `Content-Length` and of at
//! most [`MAX_BODY_BYTES`], and an answer that closes the connection. Chunked bodies, duplicate
//! `Host`, `Content-Length`, `Cookie`, token or `X-Forwarded-For` headers and anything that is not
//! `GET` or `POST` are refused. Nothing here logs a header or a body.

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

/// Longest request head (request line and headers), in bytes.
pub const MAX_HEAD_BYTES: usize = 16 * 1024;

/// Longest request body, in bytes; an admin request is a few hundred.
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// Most headers one request may carry.
const MAX_HEADERS: usize = 64;

/// How long a client may take to send its whole request.
pub const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Headers that must not appear twice: the ones the access checks and the body read rely on
/// (trv-admin-gui's token header among them).
const SINGLE_HEADERS: [&str; 7] = [
    "host",
    "content-length",
    "cookie",
    "origin",
    "content-type",
    "x-trv-token",
    "x-forwarded-for",
];

/// The request methods this server answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
}

/// One parsed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The method.
    pub method: Method,
    /// The path, without the query.
    pub path: String,
    /// The query, without the `?`, if any.
    pub query: Option<String>,
    /// The headers, names in lower case, in their order.
    pub headers: Vec<(String, String)>,
    /// The body (empty without `Content-Length`).
    pub body: Vec<u8>,
}

impl Request {
    /// The value of header `name` (lower case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Why a request was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    /// The head or the body is longer than this server takes.
    #[error("request too large")]
    TooLarge,
    /// The request does not follow HTTP/1.1.
    #[error("malformed request: {0}")]
    Malformed(&'static str),
    /// Valid HTTP that this server does not serve.
    #[error("unsupported request: {0}")]
    Unsupported(&'static str),
    /// The client did not send the whole request in time.
    #[error("request timed out")]
    Timeout,
    /// The connection closed or failed before the request was whole.
    #[error("connection closed")]
    Closed,
}

impl ParseError {
    /// The status the answer carries.
    pub fn status(&self) -> u16 {
        match self {
            Self::TooLarge => 413,
            Self::Malformed(_) => 400,
            Self::Unsupported(_) => 405,
            Self::Timeout => 408,
            Self::Closed => 400,
        }
    }
}

/// Reads one request from `stream`, within [`READ_TIMEOUT`].
///
/// # Errors
///
/// A [`ParseError`] for a request too large, malformed, unsupported, late or cut off.
pub async fn read_request<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Request, ParseError> {
    tokio::time::timeout(READ_TIMEOUT, read_untimed(stream))
        .await
        .map_err(|_| ParseError::Timeout)?
}

async fn read_untimed<S: AsyncRead + Unpin>(stream: &mut S) -> Result<Request, ParseError> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = find_head_end(&buf) {
            break at;
        }
        if buf.len() > MAX_HEAD_BYTES {
            return Err(ParseError::TooLarge);
        }
        let read = stream
            .read(&mut chunk)
            .await
            .map_err(|_| ParseError::Closed)?;
        if read == 0 {
            return Err(ParseError::Closed);
        }
        buf.extend_from_slice(&chunk[..read]);
    };
    if head_end > MAX_HEAD_BYTES {
        return Err(ParseError::TooLarge);
    }
    let mut request = parse_head(&buf[..head_end])?;
    let length = body_length(&request)?;
    let mut body = buf.split_off(head_end + 4);
    if body.len() > length {
        return Err(ParseError::Malformed("more bytes than Content-Length"));
    }
    while body.len() < length {
        let want = (length - body.len()).min(chunk.len());
        let read = stream
            .read(&mut chunk[..want])
            .await
            .map_err(|_| ParseError::Closed)?;
        if read == 0 {
            return Err(ParseError::Closed);
        }
        body.extend_from_slice(&chunk[..read]);
    }
    request.body = body;
    Ok(request)
}

/// Where the blank line that ends the head starts.
fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

/// The body's length from `Content-Length`, 0 without it.
fn body_length(request: &Request) -> Result<usize, ParseError> {
    if request.header("transfer-encoding").is_some() {
        return Err(ParseError::Unsupported("Transfer-Encoding"));
    }
    let Some(length) = request.header("content-length") else {
        return Ok(0);
    };
    if length.is_empty() || !length.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ParseError::Malformed("Content-Length"));
    }
    let length: usize = length.parse().map_err(|_| ParseError::TooLarge)?;
    if length > MAX_BODY_BYTES {
        return Err(ParseError::TooLarge);
    }
    Ok(length)
}

/// Parses a request head: the request line and the headers, without the blank line.
///
/// # Errors
///
/// [`ParseError::Malformed`] or [`ParseError::Unsupported`].
pub fn parse_head(head: &[u8]) -> Result<Request, ParseError> {
    let head = std::str::from_utf8(head).map_err(|_| ParseError::Malformed("not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let line = lines.next().unwrap_or_default();
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ParseError::Malformed("request line"));
    };
    let method = match method {
        "GET" => Method::Get,
        "POST" => Method::Post,
        _ => return Err(ParseError::Unsupported("method")),
    };
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(ParseError::Malformed("version"));
    }
    if !target.starts_with('/') || !target.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(ParseError::Malformed("target"));
    }
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_owned(), Some(query.to_owned())),
        None => (target.to_owned(), None),
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(ParseError::Malformed("header"));
        };
        let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
        if name.is_empty() || !name.bytes().all(token) {
            return Err(ParseError::Malformed("header name"));
        }
        let value = value.trim_matches([' ', '\t']);
        if value.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
            return Err(ParseError::Malformed("header value"));
        }
        let name = name.to_ascii_lowercase();
        if SINGLE_HEADERS.contains(&name.as_str()) && headers.iter().any(|(key, _)| *key == name) {
            return Err(ParseError::Malformed("repeated header"));
        }
        headers.push((name, value.to_owned()));
        if headers.len() > MAX_HEADERS {
            return Err(ParseError::TooLarge);
        }
    }
    Ok(Request {
        method,
        path,
        query,
        headers,
        body: Vec::new(),
    })
}

/// One answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// The status code.
    pub status: u16,
    /// Its `Content-Type`.
    pub content_type: &'static str,
    /// Headers besides the ones every answer carries.
    pub headers: Vec<(&'static str, String)>,
    /// The body.
    pub body: Vec<u8>,
    /// Its `Content-Security-Policy` ([`CONTENT_SECURITY_POLICY`] unless set).
    pub policy: &'static str,
}

/// The policy every page of this server runs under: nothing from elsewhere, no frames, no forms
/// sent anywhere, scripts and styles only from this server.
pub const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; \
     style-src 'self'; connect-src 'self'; img-src 'self'; base-uri 'none'; form-action 'none'; \
     frame-ancestors 'none'";

impl Response {
    /// An answer of `status` with `body` of `content_type`.
    pub fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type,
            headers: Vec::new(),
            body: body.into(),
            policy: CONTENT_SECURITY_POLICY,
        }
    }

    /// The answer under another content security policy.
    #[must_use]
    pub fn with_policy(mut self, policy: &'static str) -> Self {
        self.policy = policy;
        self
    }

    /// A JSON answer.
    pub fn json(status: u16, value: &serde_json::Value) -> Self {
        Self::new(status, "application/json", value.to_string())
    }

    /// A plain-text answer.
    pub fn text(status: u16, text: impl Into<String>) -> Self {
        Self::new(status, "text/plain; charset=utf-8", text.into())
    }

    /// Adds a header.
    #[must_use]
    pub fn with_header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    /// The answer as bytes, with the headers every answer carries: no caching, no sniffing, no
    /// referrer, no framing, the content security policy and the connection's close.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
             Referrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n\
             Content-Security-Policy: {}\r\nConnection: close\r\n",
            self.status,
            reason(self.status),
            self.content_type,
            self.body.len(),
            self.policy,
        );
        for (name, value) in &self.headers {
            head.push_str(name);
            head.push_str(": ");
            head.push_str(value);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&self.body);
        bytes
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        303 => "See Other",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(bytes: &[u8]) -> Result<Request, ParseError> {
        let mut stream = bytes;
        read_request(&mut stream).await
    }

    #[tokio::test]
    async fn a_post_is_read_with_its_body_and_headers() {
        let request = read(
            b"POST /api/call?x=1 HTTP/1.1\r\nHost: 127.0.0.1:8790\r\nContent-Length: 3\r\n\
              X-TRV-Token: abc\r\n\r\n{\"a\"",
        )
        .await;
        // Four bytes after a head that announces three: refused, not cut.
        assert_eq!(
            request,
            Err(ParseError::Malformed("more bytes than Content-Length"))
        );
        let request = read(
            b"POST /api/call?x=1 HTTP/1.1\r\nHost: 127.0.0.1:8790\r\nContent-Length: 2\r\n\
              X-TRV-Token: abc\r\n\r\n{}",
        )
        .await
        .unwrap();
        assert_eq!(request.method, Method::Post);
        assert_eq!(request.path, "/api/call");
        assert_eq!(request.query.as_deref(), Some("x=1"));
        assert_eq!(request.header("host"), Some("127.0.0.1:8790"));
        assert_eq!(request.header("x-trv-token"), Some("abc"));
        assert_eq!(request.body, b"{}");
    }

    #[tokio::test]
    async fn what_this_server_does_not_take_is_refused() {
        let cases: [(&[u8], ParseError); 8] = [
            (b"PUT / HTTP/1.1\r\n\r\n", ParseError::Unsupported("method")),
            (b"GET / HTTP/2\r\n\r\n", ParseError::Malformed("version")),
            (
                b"GET http://x/ HTTP/1.1\r\n\r\n",
                ParseError::Malformed("target"),
            ),
            (
                b"GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n",
                ParseError::Malformed("repeated header"),
            ),
            (
                b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
                ParseError::Unsupported("Transfer-Encoding"),
            ),
            (
                b"POST / HTTP/1.1\r\nContent-Length: 999999\r\n\r\n",
                ParseError::TooLarge,
            ),
            (
                b"POST / HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
                ParseError::Malformed("Content-Length"),
            ),
            (b"GET / HTTP/1.1\r\nHost", ParseError::Closed),
        ];
        for (bytes, expected) in cases {
            assert_eq!(
                read(bytes).await,
                Err(expected),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
        let mut long = b"GET / HTTP/1.1\r\nX: ".to_vec();
        long.extend(std::iter::repeat_n(b'a', MAX_HEAD_BYTES + 10));
        long.extend_from_slice(b"\r\n\r\n");
        assert_eq!(read(&long).await, Err(ParseError::TooLarge));
    }

    #[test]
    fn every_answer_carries_the_policy_and_closes() {
        let bytes = Response::text(404, "no").to_bytes();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("HTTP/1.1 404 Not Found\r\n"));
        for header in [
            "Cache-Control: no-store",
            "X-Content-Type-Options: nosniff",
            "X-Frame-Options: DENY",
            "Connection: close",
            "Content-Length: 2",
            "frame-ancestors 'none'",
        ] {
            assert!(text.contains(header), "{header}");
        }
        assert!(text.ends_with("\r\n\r\nno"));
    }
}
