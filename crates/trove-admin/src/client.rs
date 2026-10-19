//! Client side of the admin endpoint (used by trovectl).

use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use crate::request::Request;
use crate::wire::{
    AdminError, LineRead, MAX_LINE_BYTES, MAX_RESPONSE_BYTES, Outcome, decode_response,
    encode_request, read_line_capped,
};

/// Why an admin call failed.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The socket could not be connected (missing, refused, or no permission).
    #[error("cannot connect to {}: {source}", .path.display())]
    Connect {
        /// Socket path.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: io::Error,
    },
    /// Reading or writing the connection failed.
    #[error("admin connection failed: {0}")]
    Io(#[from] io::Error),
    /// troved closed the connection without answering.
    #[error("troved closed the admin connection")]
    Closed,
    /// The encoded request exceeds [`MAX_LINE_BYTES`]; it was not sent.
    #[error("request is {size} bytes, over the {max}-byte limit", max = MAX_LINE_BYTES)]
    RequestTooLarge {
        /// Encoded size in bytes.
        size: usize,
    },
    /// The answer was not a valid response to this request.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// troved answered with an error.
    #[error(transparent)]
    Rpc(AdminError),
    /// The result does not have the expected shape.
    #[error("unexpected result: {0}")]
    Decode(#[source] serde_json::Error),
}

impl ClientError {
    /// The error troved answered with, if that is what this is.
    pub fn rpc(&self) -> Option<&AdminError> {
        match self {
            Self::Rpc(error) => Some(error),
            _ => None,
        }
    }

    /// Whether the connection is unusable after this error.
    fn breaks_connection(&self) -> bool {
        matches!(self, Self::Io(_) | Self::Closed | Self::Protocol(_))
    }
}

/// A connection to troved's admin socket. Requests are sent one at a time; each call waits for
/// its response.
#[derive(Debug)]
pub struct AdminClient {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    next_id: u64,
    broken: bool,
    line: Vec<u8>,
}

impl AdminClient {
    /// Connects to the admin socket at `path`.
    ///
    /// # Errors
    ///
    /// [`ClientError::Connect`] when the socket is missing, refuses, or is not accessible.
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self, ClientError> {
        let path = path.as_ref();
        let stream = UnixStream::connect(path)
            .await
            .map_err(|source| ClientError::Connect {
                path: path.to_owned(),
                source,
            })?;
        Ok(Self::from_stream(stream))
    }

    /// Wraps an already connected stream.
    pub fn from_stream(stream: UnixStream) -> Self {
        let (read_half, write_half) = stream.into_split();
        Self {
            reader: BufReader::new(read_half),
            writer: write_half,
            next_id: 1,
            broken: false,
            line: Vec::new(),
        }
    }

    /// Sends one request and returns its raw result.
    ///
    /// # Errors
    ///
    /// [`ClientError::Rpc`] when troved answers with an error; the other variants for transport
    /// and protocol failures, after which this client refuses further calls.
    pub async fn call(&mut self, request: &Request) -> Result<Value, ClientError> {
        if self.broken {
            return Err(ClientError::Closed);
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let line = encode_request(id, request).map_err(|error| {
            ClientError::Protocol(format!("request could not be encoded: {error}"))
        })?;
        let size = line.len() - 1;
        if size > MAX_LINE_BYTES {
            return Err(ClientError::RequestTooLarge { size });
        }
        let result = self.exchange(id, &line).await;
        if let Err(error) = &result
            && error.breaks_connection()
        {
            self.broken = true;
        }
        result
    }

    /// Sends one request and decodes its result as `T`.
    ///
    /// # Errors
    ///
    /// As [`AdminClient::call`], plus [`ClientError::Decode`] when the result is not a `T`.
    pub async fn call_as<T: DeserializeOwned>(
        &mut self,
        request: &Request,
    ) -> Result<T, ClientError> {
        serde_json::from_value(self.call(request).await?).map_err(ClientError::Decode)
    }

    async fn exchange(&mut self, id: u64, line: &[u8]) -> Result<Value, ClientError> {
        self.writer.write_all(line).await?;
        self.writer.flush().await?;
        loop {
            match read_line_capped(&mut self.reader, &mut self.line, MAX_RESPONSE_BYTES).await? {
                LineRead::Line if self.line.iter().all(u8::is_ascii_whitespace) => continue,
                LineRead::Line => break,
                LineRead::Eof => return Err(ClientError::Closed),
                LineRead::TooLong => {
                    return Err(ClientError::Protocol(format!(
                        "response exceeds {MAX_RESPONSE_BYTES} bytes"
                    )));
                }
            }
        }
        let response = decode_response(&self.line)
            .map_err(|error| ClientError::Protocol(format!("unreadable response: {error}")))?;
        match (response.id, response.outcome) {
            (Some(got), outcome) if got == id => outcome.into_result().map_err(ClientError::Rpc),
            // troved could not read the request line far enough to find its id.
            (None, Outcome::Error(error)) => Err(ClientError::Rpc(error)),
            (got, _) => Err(ClientError::Protocol(format!(
                "response id {got:?} does not match request id {id}"
            ))),
        }
    }
}
