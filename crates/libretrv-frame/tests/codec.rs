//! The tokio-util adapters.

use bytes::{Bytes, BytesMut};
use futures::{SinkExt, StreamExt};
use libretrv_frame::{
    ConnectionCrypto, Flag, FrameCodec, FrameDecoder, FrameEncoder, FrameError, FramingKeys,
    OutFrame, Role, Segment,
};
use tokio_util::codec::{Decoder, Encoder, Framed, FramedRead, FramedWrite};

#[test]
fn public_types_cross_tasks_and_threads() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<FramingKeys>();
    send_sync::<ConnectionCrypto>();
    send_sync::<libretrv_frame::SendDirection>();
    send_sync::<libretrv_frame::RecvDirection>();
    send_sync::<FrameCodec>();
    send_sync::<FrameDecoder>();
    send_sync::<FrameEncoder>();
    send_sync::<libretrv_frame::FrameSplitter>();
    send_sync::<OutFrame>();
    send_sync::<Segment>();
    send_sync::<FrameError>();
}

fn keys() -> FramingKeys {
    FramingKeys::new(
        core::array::from_fn(|i| (i as u8) ^ 0x5c),
        core::array::from_fn(|i| (i as u8).wrapping_mul(13)),
    )
}

fn outgoing() -> Vec<OutFrame> {
    vec![
        OutFrame::plain(Bytes::from_static(b"handshake")),
        OutFrame::empty_lead(Flag::Plain),
        OutFrame::deflated(Bytes::from(b"login ".repeat(50))),
        OutFrame::empty_lead(Flag::Deflated),
        OutFrame::plain(Bytes::from_static(b"follow-up")),
        OutFrame::deflated(Bytes::from(b"login ".repeat(50))),
        OutFrame::new(Flag::Deflated, Bytes::new()),
    ]
}

fn check(segments: &[Segment], frames: &[OutFrame]) {
    assert_eq!(segments.len(), frames.len());
    for (segment, frame) in segments.iter().zip(frames) {
        assert_eq!(segment.flag, frame.flag());
        assert_eq!(&segment.payload[..], frame.payload());
        assert!(segment.anomalies.is_empty());
    }
}

#[test]
fn out_frame_accessors() {
    let lead = OutFrame::empty_lead(Flag::Deflated);
    assert!(lead.is_empty_lead());
    assert_eq!(lead.flag(), Flag::Deflated);
    assert!(lead.payload().is_empty());
    let empty = OutFrame::deflated(Bytes::new());
    assert!(!empty.is_empty_lead());
    assert_ne!(lead, empty);
    assert_eq!(
        format!("{lead:?}"),
        "OutFrame { flag: Deflated, empty_lead: true }"
    );
}

#[test]
fn a_relay_reencodes_compressed_chunks_unchanged() {
    let keys = keys();
    let mut client = FrameCodec::new(&keys, Role::Client);
    let mut wire = BytesMut::new();
    for frame in outgoing() {
        client.encode(frame, &mut wire).unwrap();
    }

    // Decode as the server would, then encode toward the server again as a client.
    let mut relay_in = FrameCodec::new(&keys, Role::Server);
    let (_, mut relay_out) = FrameCodec::new(&keys, Role::Client).into_split();
    let mut input = wire.clone();
    let mut resealed = BytesMut::new();
    while let Some(segment) = relay_in.decode_eof(&mut input).unwrap() {
        let frame = match segment.flag {
            Flag::Plain => OutFrame::plain(segment.payload),
            Flag::Deflated => OutFrame::precompressed(segment.compressed),
        };
        relay_out.encode(frame, &mut resealed).unwrap();
    }
    assert_eq!(resealed, wire);

    let frame = OutFrame::precompressed(Bytes::from_static(b"\x78\x9c"));
    assert!(frame.is_precompressed() && !frame.is_empty_lead());
    assert_eq!(frame.flag(), Flag::Deflated);
    assert_eq!(frame.payload(), b"\x78\x9c");
    assert_eq!(
        format!("{frame:?}"),
        "OutFrame { flag: Deflated, precompressed_len: 2 }"
    );
    // Mixing it with the encoder's own compressed frames is refused.
    assert!(matches!(
        client.encode(frame, &mut BytesMut::new()),
        Err(FrameError::MixedZlibSources)
    ));
}

#[test]
fn encoder_matches_the_sans_io_sender() {
    let keys = keys();
    let mut encoder = FrameEncoder::new(ConnectionCrypto::new(&keys, Role::Server).send);
    let mut send = ConnectionCrypto::new(&keys, Role::Server).send;
    let mut via_codec = BytesMut::new();
    let mut direct = Vec::new();
    for frame in outgoing() {
        let expected = if frame.is_empty_lead() {
            send.seal_empty(frame.flag())
        } else {
            send.seal(frame.flag(), frame.payload()).unwrap()
        };
        direct.extend_from_slice(&expected);
        encoder.encode(frame, &mut via_codec).unwrap();
    }
    assert_eq!(&via_codec[..], &direct[..]);
}

#[test]
fn decoder_handles_partial_input_and_eof() {
    let keys = keys();
    let mut encoder = FrameCodec::new(&keys, Role::Client);
    let mut wire = BytesMut::new();
    for frame in outgoing() {
        encoder.encode(frame, &mut wire).unwrap();
    }

    let mut decoder = FrameCodec::new(&keys, Role::Server);
    let mut buf = BytesMut::new();
    let mut segments = Vec::new();
    for byte in wire.iter() {
        buf.extend_from_slice(&[*byte]);
        while let Some(segment) = decoder.decode(&mut buf).unwrap() {
            segments.push(segment);
        }
    }
    assert!(decoder.decode_eof(&mut buf).unwrap().is_none());
    check(&segments, &outgoing());

    // A stream that ends inside a frame.
    let (mut decoder, _) = FrameCodec::new(&keys, Role::Server).into_split();
    let mut cut = BytesMut::from(&wire[..wire.len() - 3]);
    let mut count = 0;
    let error = loop {
        match decoder.decode_eof(&mut cut) {
            Ok(Some(_)) => count += 1,
            Ok(None) => panic!("truncation not reported"),
            Err(error) => break error,
        }
    };
    assert_eq!(count, outgoing().len() - 1);
    assert!(matches!(error, FrameError::Truncated { buffered } if buffered > 0));
    assert_eq!(
        decoder.stream_offset() as usize + cut.len(),
        wire.len() - 3,
        "offset counts whole frames"
    );
}

#[test]
fn decoder_refuses_oversized_headers() {
    let mut decoder = FrameDecoder::new(ConnectionCrypto::new(&keys(), Role::Server).recv);
    let mut buf = BytesMut::from(&[0x01, 0x00, 0x00, 0x01, 0x00][..]);
    assert!(matches!(
        decoder.decode(&mut buf),
        Err(FrameError::Oversized {
            body_len: 0x0100_0001,
            ..
        })
    ));
}

#[tokio::test]
async fn framed_read_and_write_over_a_duplex_pipe() {
    let keys = keys();
    let (client_io, server_io) = tokio::io::duplex(64);
    let (_, client_encoder) = FrameCodec::new(&keys, Role::Client).into_split();
    let (server_decoder, _) = FrameCodec::new(&keys, Role::Server).into_split();

    let writer = tokio::spawn(async move {
        let mut sink = FramedWrite::new(client_io, client_encoder);
        for frame in outgoing() {
            sink.send(frame).await.unwrap();
        }
        sink.close().await.unwrap();
    });
    let segments: Vec<Segment> = FramedRead::new(server_io, server_decoder)
        .map(Result::unwrap)
        .collect()
        .await;
    writer.await.unwrap();
    check(&segments, &outgoing());
}

#[tokio::test]
async fn framed_request_and_reply() {
    let keys = keys();
    let (client_io, server_io) = tokio::io::duplex(1024);
    let mut client = Framed::new(client_io, FrameCodec::new(&keys, Role::Client));
    let mut server = Framed::new(server_io, FrameCodec::new(&keys, Role::Server));

    for round in 0..3u8 {
        client
            .send(OutFrame::deflated(Bytes::from(vec![round; 300])))
            .await
            .unwrap();
        let request = server.next().await.unwrap().unwrap();
        assert_eq!(request.payload, vec![round; 300]);
        server
            .send(OutFrame::plain(Bytes::from(vec![round ^ 0xff; 20])))
            .await
            .unwrap();
        let reply = client.next().await.unwrap().unwrap();
        assert_eq!(reply.payload, vec![round ^ 0xff; 20]);
    }
}
