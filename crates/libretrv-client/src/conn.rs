//! One TCP connection with its frame-layer state.
//!
//! Frames are sealed synchronously, in the order the machine queued them, into an output buffer;
//! [`Connection::flush`] writes that buffer out and can be cancelled and resumed without losing
//! or tearing a frame (each `write` either takes some bytes or none, and the buffer only advances
//! past bytes the socket took). Reading goes through `FramedRead`, which keeps partial frames in
//! its buffer, so a cancelled read loses nothing either.

use std::net::SocketAddr;

use bytes::{Buf, BytesMut};
use futures::StreamExt;
use libretrv_frame::{
    ConnectionCrypto, FrameConfig, FrameDecoder, FrameError, FramingKeys, Role, Segment,
    SendDirection,
};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio_util::codec::FramedRead;

use crate::choices::SendFraming;
use crate::trace::Conn;

pub(crate) struct Connection {
    pub kind: Conn,
    pub peer: SocketAddr,
    reader: Option<FramedRead<OwnedReadHalf, FrameDecoder>>,
    writer: OwnedWriteHalf,
    send: SendDirection,
    out: BytesMut,
}

impl Connection {
    /// Fresh frame-layer state for the client's end of a new connection (frame §7: never reuse
    /// a direction's state across connections).
    pub fn new(
        kind: Conn,
        stream: TcpStream,
        peer: SocketAddr,
        keys: &FramingKeys,
        config: &FrameConfig,
    ) -> Self {
        let (send, recv) = ConnectionCrypto::with_config(keys, Role::Client, config).into_split();
        let (read_half, write_half) = stream.into_split();
        Self {
            kind,
            peer,
            reader: Some(FramedRead::new(read_half, FrameDecoder::new(recv))),
            writer: write_half,
            send,
            out: BytesMut::new(),
        }
    }

    /// Seals one outgoing message, with its empty lead frame if its framing has one, into the
    /// output buffer; returns the bytes sealed.
    pub fn seal(&mut self, framing: SendFraming, payload: &[u8]) -> Result<usize, FrameError> {
        let before = self.out.len();
        for &(flag, carries_message) in framing.frames() {
            if carries_message {
                self.send.seal_into(flag, payload, &mut self.out)?;
            } else {
                self.send.seal_empty_into(flag, &mut self.out);
            }
        }
        Ok(self.out.len() - before)
    }

    /// Whether sealed bytes wait to be written.
    pub fn has_pending(&self) -> bool {
        !self.out.is_empty()
    }

    /// Writes every sealed byte. Cancel-safe: what was not written stays queued.
    pub async fn flush(&mut self) -> std::io::Result<()> {
        while !self.out.is_empty() {
            let written = self.writer.write(&self.out).await?;
            if written == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            self.out.advance(written);
        }
        Ok(())
    }

    /// The next received frame, opened; `None` at the end of the stream. Pending forever once
    /// the read side has finished. Cancel-safe.
    pub async fn next_segment(&mut self) -> Option<Result<Segment, FrameError>> {
        match self.reader.as_mut() {
            Some(reader) => reader.next().await,
            None => std::future::pending().await,
        }
    }

    /// Stops reading (after the end of the stream or an error).
    pub fn stop_reading(&mut self) {
        self.reader = None;
    }

    /// Whether the read side is still open.
    pub fn is_reading(&self) -> bool {
        self.reader.is_some()
    }

    /// Sends FIN, then reads and discards until the server closes its side, so the socket ends
    /// without a reset. The caller bounds this with a timeout.
    pub async fn shutdown(mut self) {
        tracing::trace!(conn = %self.kind, peer = %self.peer, "shutting down");
        let _ = self.flush().await;
        let _ = self.writer.shutdown().await;
        if let Some(reader) = self.reader.take() {
            let mut read_half = reader.into_inner();
            let mut scratch = [0u8; 4096];
            loop {
                match tokio::io::AsyncReadExt::read(&mut read_half, &mut scratch).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        }
    }
}
