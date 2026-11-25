//! Line framing: error codes, request and response envelopes, and the capped line reader.
//!
//! Each line is one JSON object terminated by `\n`. Requests are
//! `{"id": <u64>, "method": "...", "params": {...}}` (an optional `"jsonrpc"` member is ignored);
//! responses are `{"id": <u64>, "result": ...}` or `{"id": <u64>, "error": {"code", "message"}}`,
//! with `"id": null` when the request line was unreadable.

use std::fmt;
use std::io;

use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt};

use crate::request::{Request, quote_for_message};

/// Longest request line in bytes, without the newline; a longer line closes the connection.
pub const MAX_LINE_BYTES: usize = 1 << 20;

/// Longest response line the client accepts (long audit tails can exceed [`MAX_LINE_BYTES`]).
pub(crate) const MAX_RESPONSE_BYTES: usize = 64 << 20;

/// An error result: one of the code constants below and a message for the admin.
///
/// Messages are shown as they are, so troved keeps Glyph ids, emails, tickets and tokens out of
/// them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminError {
    /// Error code ([`AdminError::NOT_FOUND`], ...).
    pub code: i32,
    /// What went wrong.
    pub message: String,
}

impl AdminError {
    /// The request line is not valid JSON.
    pub const PARSE_ERROR: i32 = -32700;
    /// The line is JSON but not a request object.
    pub const INVALID_REQUEST: i32 = -32600;
    /// No such method.
    pub const UNKNOWN_METHOD: i32 = -32601;
    /// The parameters do not fit the method.
    pub const INVALID_PARAMS: i32 = -32602;
    /// The account, world, area or pending login does not exist.
    pub const NOT_FOUND: i32 = 1;
    /// The target's state does not allow the operation (e.g. applying an import that is not
    /// staged).
    pub const INVALID_STATE: i32 = 2;
    /// The caller may not use the admin endpoint.
    pub const FORBIDDEN: i32 = 3;
    /// troved failed internally.
    pub const INTERNAL: i32 = 4;

    /// An error with an explicit code.
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// A [`Self::PARSE_ERROR`] error.
    pub fn parse_error(message: impl Into<String>) -> Self {
        Self::new(Self::PARSE_ERROR, message)
    }

    /// An [`Self::INVALID_REQUEST`] error.
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(Self::INVALID_REQUEST, message)
    }

    /// An [`Self::UNKNOWN_METHOD`] error.
    pub fn unknown_method(message: impl Into<String>) -> Self {
        Self::new(Self::UNKNOWN_METHOD, message)
    }

    /// An [`Self::INVALID_PARAMS`] error.
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(Self::INVALID_PARAMS, message)
    }

    /// A [`Self::NOT_FOUND`] error.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(Self::NOT_FOUND, message)
    }

    /// An [`Self::INVALID_STATE`] error.
    pub fn invalid_state(message: impl Into<String>) -> Self {
        Self::new(Self::INVALID_STATE, message)
    }

    /// A [`Self::FORBIDDEN`] error.
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(Self::FORBIDDEN, message)
    }

    /// An [`Self::INTERNAL`] error.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(Self::INTERNAL, message)
    }

    /// Short name of the code, such as `not found`.
    pub fn category(&self) -> &'static str {
        match self.code {
            Self::PARSE_ERROR => "parse error",
            Self::INVALID_REQUEST => "invalid request",
            Self::UNKNOWN_METHOD => "unknown method",
            Self::INVALID_PARAMS => "invalid params",
            Self::NOT_FOUND => "not found",
            Self::INVALID_STATE => "invalid state",
            Self::FORBIDDEN => "forbidden",
            Self::INTERNAL => "internal error",
            _ => "error",
        }
    }
}

impl fmt::Display for AdminError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} (code {})",
            self.category(),
            self.message,
            self.code
        )
    }
}

impl std::error::Error for AdminError {}

/// One response line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    /// Id of the request answered; `None` (`null`) when the request line could not be read far
    /// enough to find it.
    pub id: Option<u64>,
    /// The result or the error.
    #[serde(flatten)]
    pub outcome: Outcome,
}

impl Response {
    /// A successful response.
    pub fn result(id: u64, value: Value) -> Self {
        Self {
            id: Some(id),
            outcome: Outcome::Result(value),
        }
    }

    /// An error response.
    pub fn error(id: Option<u64>, error: AdminError) -> Self {
        Self {
            id,
            outcome: Outcome::Error(error),
        }
    }
}

/// The body of a [`Response`]: exactly one of `result` and `error`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// `"result"`: the method's result.
    Result(Value),
    /// `"error"`: why the request failed.
    Error(AdminError),
}

impl Outcome {
    /// Converts to a `Result`.
    pub fn into_result(self) -> Result<Value, AdminError> {
        match self {
            Self::Result(value) => Ok(value),
            Self::Error(error) => Err(error),
        }
    }
}

impl From<Result<Value, AdminError>> for Outcome {
    fn from(result: Result<Value, AdminError>) -> Self {
        match result {
            Ok(value) => Self::Result(value),
            Err(error) => Self::Error(error),
        }
    }
}

/// A request line that could not be turned into a [`Request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RejectedRequest {
    /// The request id, when the line carried a valid one.
    pub id: Option<u64>,
    /// What was wrong, as sent back to the caller.
    pub error: AdminError,
}

#[derive(Serialize)]
struct RequestLine<'a> {
    id: u64,
    #[serde(flatten)]
    request: &'a Request,
}

/// Encodes a request as one line, including the trailing newline.
///
/// # Errors
///
/// Serialization errors from `serde_json` (none occur for well-formed requests).
pub(crate) fn encode_request(id: u64, request: &Request) -> Result<Vec<u8>, serde_json::Error> {
    let mut line = serde_json::to_vec(&RequestLine { id, request })?;
    line.push(b'\n');
    Ok(line)
}

/// Decodes and validates one request line (without its newline).
///
/// Errors carry the code to answer with: [`AdminError::PARSE_ERROR`] for invalid JSON,
/// [`AdminError::INVALID_REQUEST`] for a malformed envelope or an object (at any depth) that
/// repeats a member, [`AdminError::UNKNOWN_METHOD`], and
/// [`AdminError::INVALID_PARAMS`] for parameters that do not decode or fail
/// [`Request::validate`].
///
/// # Errors
///
/// A [`RejectedRequest`] with the id when one could be read.
pub(crate) fn decode_request(line: &[u8]) -> Result<(u64, Request), RejectedRequest> {
    let reject = |id: Option<u64>, error: AdminError| RejectedRequest { id, error };
    let StrictValue(value) = serde_json::from_slice(line).map_err(|error| {
        let error = if error.is_data() {
            // Well-formed JSON whose objects repeat a key (the only data error StrictValue has).
            AdminError::invalid_request(error.to_string())
        } else {
            AdminError::parse_error(format!("invalid JSON: {error}"))
        };
        reject(None, error)
    })?;
    let Value::Object(mut members) = value else {
        return Err(reject(
            None,
            AdminError::invalid_request("a request must be a JSON object"),
        ));
    };
    let id = members
        .remove("id")
        .and_then(|id| id.as_u64())
        .ok_or_else(|| {
            reject(
                None,
                AdminError::invalid_request("a request needs an unsigned integer \"id\""),
            )
        })?;
    let Some(Value::String(method)) = members.remove("method") else {
        return Err(reject(
            Some(id),
            AdminError::invalid_request("a request needs a string \"method\""),
        ));
    };
    let params = members.remove("params");
    members.remove("jsonrpc");
    if let Some(extra) = members.keys().next() {
        return Err(reject(
            Some(id),
            AdminError::invalid_request(format!(
                "unexpected member {} (allowed: id, method, params)",
                quote_for_message(extra)
            )),
        ));
    }
    let request =
        Request::from_method_params(&method, params).map_err(|error| reject(Some(id), error))?;
    request
        .validate()
        .map_err(|error| reject(Some(id), error))?;
    Ok((id, request))
}

/// A JSON value read like [`Value`], except that an object repeating a key is an error: with
/// `{"dry_run": true, ..., "dry_run": false}` the caller and troved could disagree about what was
/// asked, so such a request is refused instead of keeping whichever member came last.
struct StrictValue(Value);

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(Self)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        StrictValue::deserialize(deserializer).map(|StrictValue(value)| value)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(StrictValue(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom(format_args!(
                    "duplicate member {}",
                    quote_for_message(&key)
                )));
            }
            let StrictValue(value) = map.next_value()?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

/// Encodes a response as one line, including the trailing newline.
pub(crate) fn encode_response(response: &Response) -> Vec<u8> {
    let mut line = serde_json::to_vec(response).unwrap_or_else(|_| {
        // Unreachable in practice (a `Value` always serializes); still answer the request.
        let id = response
            .id
            .map_or_else(|| "null".to_owned(), |id| id.to_string());
        format!(
            "{{\"id\":{id},\"error\":{{\"code\":{},\"message\":\"response could not be encoded\"}}}}",
            AdminError::INTERNAL
        )
        .into_bytes()
    });
    line.push(b'\n');
    line
}

/// Decodes one response line (without its newline).
///
/// # Errors
///
/// When the line is not a response object.
pub(crate) fn decode_response(line: &[u8]) -> Result<Response, serde_json::Error> {
    serde_json::from_slice(line)
}

/// What [`read_line_capped`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineRead {
    /// A complete line (or an unterminated last line before end of stream) is in the buffer.
    Line,
    /// The stream ended before any byte of a new line.
    Eof,
    /// More than the limit arrived without a newline; the stream is no longer in sync.
    TooLong,
}

/// Reads one `\n`-terminated line into `buf` (cleared first, newline not included), refusing to
/// buffer more than `max` bytes.
pub(crate) async fn read_line_capped<R>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> io::Result<LineRead>
where
    R: AsyncBufRead + Unpin,
{
    buf.clear();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(if buf.is_empty() {
                LineRead::Eof
            } else {
                LineRead::Line
            });
        }
        let newline = available.iter().position(|&b| b == b'\n');
        let chunk = &available[..newline.unwrap_or(available.len())];
        if buf.len() + chunk.len() > max {
            return Ok(LineRead::TooLong);
        }
        buf.extend_from_slice(chunk);
        let used = newline.map_or(chunk.len(), |at| at + 1);
        reader.consume(used);
        if newline.is_some() {
            return Ok(LineRead::Line);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::BufReader;

    use super::*;

    fn decode(text: &str) -> Result<(u64, Request), RejectedRequest> {
        decode_request(text.as_bytes())
    }

    #[test]
    fn invalid_json_is_a_parse_error_without_id() {
        let rejected = decode("{\"id\": 1, nope").unwrap_err();
        assert_eq!(rejected.id, None);
        assert_eq!(rejected.error.code, AdminError::PARSE_ERROR);
        assert_eq!(decode("").unwrap_err().error.code, AdminError::PARSE_ERROR);
    }

    #[test]
    fn envelope_errors_are_invalid_requests() {
        for (line, id) in [
            ("[1, 2]", None),
            ("{\"method\": \"status\"}", None),
            ("{\"id\": -1, \"method\": \"status\"}", None),
            ("{\"id\": \"1\", \"method\": \"status\"}", None),
            ("{\"id\": 1.5, \"method\": \"status\"}", None),
            ("{\"id\": 7}", Some(7)),
            ("{\"id\": 7, \"method\": 5}", Some(7)),
            (
                "{\"id\": 7, \"method\": \"status\", \"param\": {}}",
                Some(7),
            ),
        ] {
            let rejected = decode(line).unwrap_err();
            assert_eq!(rejected.error.code, AdminError::INVALID_REQUEST, "{line}");
            assert_eq!(rejected.id, id, "{line}");
        }
    }

    #[test]
    fn method_and_param_errors_keep_the_id() {
        let rejected = decode("{\"id\": 2, \"method\": \"world.nuke\"}").unwrap_err();
        assert_eq!(rejected.id, Some(2));
        assert_eq!(rejected.error.code, AdminError::UNKNOWN_METHOD);

        let rejected =
            decode("{\"id\": 3, \"method\": \"account.deny\", \"params\": {\"acount\": 1}}")
                .unwrap_err();
        assert_eq!(rejected.id, Some(3));
        assert_eq!(rejected.error.code, AdminError::INVALID_PARAMS);

        let rejected = decode(
            "{\"id\": 4, \"method\": \"world.reset\", \"params\": {\"world\": 1, \"confirm\": false}}",
        )
        .unwrap_err();
        assert_eq!(rejected.id, Some(4));
        assert_eq!(rejected.error.code, AdminError::INVALID_PARAMS);
    }

    #[test]
    fn repeated_members_are_refused_at_any_depth() {
        for line in [
            r#"{"id": 1, "id": 2, "method": "status"}"#,
            r#"{"id": 1, "method": "status", "method": "world.list"}"#,
            r#"{"id": 3, "method": "import.apply", "params": {"account": 1, "mode": "merge",
                "include_cornerstone": false, "dry_run": true, "dry_run": false}}"#,
            r#"{"id": 4, "method": "world.protect", "params": {"world": 1,
                "aabb": {"min": [0, 0, 0], "max": [1, 1, 1], "max": [9, 9, 9]}}}"#,
            r#"{"id": 5, "method": "status", "params": [{"a": 1, "a": 1}]}"#,
        ] {
            let rejected = decode(line).unwrap_err();
            assert_eq!(rejected.error.code, AdminError::INVALID_REQUEST, "{line}");
            assert_eq!(rejected.id, None, "{line}");
            assert!(
                rejected.error.message.contains("duplicate member"),
                "{}",
                rejected.error.message
            );
        }
        // Equal keys in different objects are fine, and values keep their JSON types.
        let (id, request) = decode(
            r#"{"id": 6, "method": "world.protect", "params": {"world": "hub",
                "aabb": {"min": [-1, 0, -1], "max": [1, 2, 1]}, "label": "centre"}}"#,
        )
        .unwrap();
        assert_eq!(id, 6);
        let Request::WorldProtect(params) = request else {
            panic!("unexpected {request:?}");
        };
        assert_eq!(params.aabb.min(), [-1, 0, -1]);
        assert_eq!(params.label.as_deref(), Some("centre"));
        assert_eq!(
            decode(r#"{"id": 7, "method": "status", "params": null}"#).unwrap(),
            (7, Request::Status)
        );
        assert_eq!(
            decode(r#"{"id": 8, "method": "account.deny", "params": {"account": 1.0}}"#)
                .unwrap_err()
                .error
                .code,
            AdminError::INVALID_PARAMS
        );
    }

    #[test]
    fn jsonrpc_member_and_whitespace_are_tolerated() {
        let (id, request) =
            decode(" {\"jsonrpc\": \"2.0\", \"id\": 9, \"method\": \"status\", \"params\": {}}\r")
                .unwrap();
        assert_eq!((id, request), (9, Request::Status));
    }

    #[test]
    fn responses_have_exactly_one_body_member() {
        let ok = Response::result(5, json!({"a": 1}));
        let line = encode_response(&ok);
        assert!(line.ends_with(b"\n"));
        assert_eq!(
            serde_json::from_slice::<Value>(&line).unwrap(),
            json!({"id": 5, "result": {"a": 1}})
        );
        assert_eq!(decode_response(&line).unwrap(), ok);

        let null_result = Response::result(6, Value::Null);
        assert_eq!(
            decode_response(&encode_response(&null_result)).unwrap(),
            null_result
        );

        let err = Response::error(None, AdminError::parse_error("bad"));
        let line = encode_response(&err);
        assert_eq!(
            serde_json::from_slice::<Value>(&line).unwrap(),
            json!({"id": null, "error": {"code": -32700, "message": "bad"}})
        );
        assert_eq!(decode_response(&line).unwrap(), err);

        assert!(decode_response(b"{\"id\": 1}").is_err());
    }

    #[test]
    fn error_display_names_the_category_and_code() {
        let error = AdminError::not_found("account #9 does not exist");
        assert_eq!(
            error.to_string(),
            "not found: account #9 does not exist (code 1)"
        );
        assert_eq!(AdminError::new(77, "x").category(), "error");
    }

    #[tokio::test]
    async fn line_reader_splits_caps_and_handles_eof() {
        let input: &[u8] = b"one\ntwo\n\nlast";
        let mut reader = BufReader::with_capacity(3, input);
        let mut buf = Vec::new();
        let mut lines = Vec::new();
        loop {
            match read_line_capped(&mut reader, &mut buf, 16).await.unwrap() {
                LineRead::Line => lines.push(String::from_utf8(buf.clone()).unwrap()),
                LineRead::Eof => break,
                LineRead::TooLong => panic!("unexpected TooLong"),
            }
        }
        assert_eq!(lines, ["one", "two", "", "last"]);

        let exact: &[u8] = b"12345678\n";
        let mut reader = BufReader::with_capacity(4, exact);
        assert_eq!(
            read_line_capped(&mut reader, &mut buf, 8).await.unwrap(),
            LineRead::Line
        );
        assert_eq!(buf, b"12345678");

        let long: &[u8] = b"123456789\n";
        let mut reader = BufReader::with_capacity(4, long);
        assert_eq!(
            read_line_capped(&mut reader, &mut buf, 8).await.unwrap(),
            LineRead::TooLong
        );
    }
}
