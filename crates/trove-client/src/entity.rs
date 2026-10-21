//! Reading entity blobs: the entity container, its components, and the scalar fields of a
//! component body.
//!
//! The layouts come from the S1 capture and the content formats, through these notes:
//!
//! - "game §N": `docs/research/s1-gameplay-messages.md` section N;
//! - "p4 §N": `docs/research/p4-content-formats.md` section N.
//!
//! An entity (`WORLD_LOCAL_PLAYER_LOADED` field 2, the blob of `WORLD_SPAWN_ENTITY`) is
//! `[kind byte][zigzag uleb id][uleb length = the rest][component*]` (game §5, §12.2). A component
//! is `[uleb type][uleb body length][body]`, and `WORLD_ENTITY_UPDATE` field 1 is a bare run of
//! components (game §3.2). A body is an object in the binfab grammar of p4 §4.5: field tokens and
//! values, ending in `0x1E`.
//!
//! This reader knows only the scalar values and the fixed arrays of that grammar, which is all
//! the transform (component 0x2E) and the active class (component 0x14, field 2) need. It stops at
//! the first vector, map, class-tagged object or unknown token, since skipping those needs the
//! whole grammar, kinds 5 to 7 included (game §12.2). It never panics, allocates nothing and reads
//! each byte at most once.
//!
//! Another player's entity comes zlib-compressed in `WORLD_PLAYER_FULL_DATA`, as a stream that is
//! sync-flushed and never finished (game §12.1); [`inflate_unfinished`] reads such a stream within
//! a bound.

use flate2::{Decompress, FlushDecompress, Status};
use trove_codec::wire::Reader;

/// The end of an object (p4 §4.5: token type `E`, kind 1, field 0).
const END: u64 = 0x1E;

/// One scalar field of a component body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Scalar<'a> {
    /// Token type 0: an unsigned uleb.
    Uint(u64),
    /// Token type 2: a zigzag uleb.
    Int(i64),
    /// Token type 4: four bytes (an `f32` or a 32-bit integer).
    Four([u8; 4]),
    /// Token type 6: eight bytes (an `f64` or a 64-bit integer).
    Eight([u8; 8]),
    /// Token type 8: a uleb length and the bytes.
    Bytes(&'a [u8]),
    /// Token type `C` with 4-byte elements: `count` elements in `bytes`.
    FourArray(&'a [u8]),
}

impl Scalar<'_> {
    /// The `f32`s of a fixed array of 4-byte elements with exactly `N` of them.
    pub(crate) fn f32s<const N: usize>(&self) -> Option<[f32; N]> {
        let Self::FourArray(bytes) = self else {
            return None;
        };
        if bytes.len() != 4 * N {
            return None;
        }
        let mut out = [0f32; N];
        for (value, chunk) in out.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *value = f32::from_le_bytes(*chunk);
        }
        Some(out)
    }
}

/// How much the output of [`inflate_unfinished`] grows at a time.
const INFLATE_STEP: usize = 64 * 1024;

/// Inflates a zlib stream that may be unfinished, as the official server writes one: header,
/// deflate blocks, a sync flush and no end (game §12.1). `None` when the stream is broken, when
/// input is left that does not inflate, or when the output would exceed `max` bytes.
pub(crate) fn inflate_unfinished(stream: &[u8], max: usize) -> Option<Vec<u8>> {
    let mut inflater = Decompress::new(true);
    let mut out = Vec::new();
    loop {
        if out.len() == out.capacity() {
            // Full: grow within the bound, or give up when the bound is reached.
            let room = max.checked_sub(out.len()).filter(|&room| room > 0)?;
            out.reserve_exact(room.min(out.len().max(INFLATE_STEP)));
        }
        let consumed = usize::try_from(inflater.total_in()).ok()?;
        let input = stream.get(consumed..)?;
        let before = (inflater.total_in(), inflater.total_out());
        let status = inflater
            .decompress_vec(input, &mut out, FlushDecompress::Sync)
            .ok()?;
        if status == Status::StreamEnd {
            return Some(out);
        }
        if (inflater.total_in(), inflater.total_out()) == before {
            // No progress with room to spare: done if every byte was read.
            let read = usize::try_from(inflater.total_in()).ok()?;
            return (read == stream.len()).then_some(out);
        }
    }
}

/// The components of an entity container, or `None` when `entity` is not one: a kind byte, the
/// zigzag entity id and a length that must cover exactly the rest.
pub(crate) fn entity_components(entity: &[u8]) -> Option<&[u8]> {
    let (_kind, rest) = entity.split_first()?;
    let mut reader = Reader::new(rest);
    reader.read_varint().ok()?;
    let len = usize::try_from(reader.read_varint().ok()?).ok()?;
    let components = reader.rest();
    (components.len() == len).then_some(components)
}

/// The body of the first component of type `wanted` in a run of components, or `None` when there
/// is none or the run breaks before it.
pub(crate) fn find_component(components: &[u8], wanted: u64) -> Option<&[u8]> {
    let mut reader = Reader::new(components);
    while !reader.is_empty() {
        let kind = reader.read_varint().ok()?;
        let len = usize::try_from(reader.read_varint().ok()?).ok()?;
        let body = reader.read_slice(len).ok()?;
        if kind == wanted {
            return Some(body);
        }
    }
    None
}

/// The scalar fields of an object body, in order, up to its end or the first value this reader
/// does not know (see the module notes).
pub(crate) fn scalar_fields(body: &[u8]) -> ScalarFields<'_> {
    ScalarFields {
        reader: Reader::new(body),
        done: false,
    }
}

/// Iterator of [`scalar_fields`]: `(field number, value)`.
pub(crate) struct ScalarFields<'a> {
    reader: Reader<'a>,
    done: bool,
}

impl<'a> Iterator for ScalarFields<'a> {
    type Item = (u64, Scalar<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let item = self.read();
        if item.is_none() {
            self.done = true;
        }
        item
    }
}

impl<'a> ScalarFields<'a> {
    fn read(&mut self) -> Option<(u64, Scalar<'a>)> {
        let token = self.reader.read_varint().ok()?;
        if token == END {
            return None;
        }
        let field = token >> 4;
        let value = match token & 0xF {
            0x0 => Scalar::Uint(self.reader.read_varint().ok()?),
            0x2 => Scalar::Int(self.reader.read_zigzag().ok()?),
            0x4 => Scalar::Four(self.reader.read_slice(4).ok()?.try_into().ok()?),
            0x6 => Scalar::Eight(self.reader.read_slice(8).ok()?.try_into().ok()?),
            0x8 => {
                let len = usize::try_from(self.reader.read_varint().ok()?).ok()?;
                Scalar::Bytes(self.reader.read_slice(len).ok()?)
            }
            0xC => {
                // A fixed array: H = (count << 4) | element type. Only 4-byte elements are read.
                let header = self.reader.read_varint().ok()?;
                if header & 0xF != 0x4 {
                    return None;
                }
                let len = usize::try_from(header >> 4).ok()?.checked_mul(4)?;
                Scalar::FourArray(self.reader.read_slice(len).ok()?)
            }
            _ => return None,
        };
        Some((field, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// Component 0x2E as game §3.2 shows it: position, velocity and rotation.
    fn transform() -> Vec<u8> {
        let mut body = vec![0x0c, 0x34];
        body.extend(f32s(&[63.5, 85.0, 64.5]));
        body.extend([0x1c, 0x34]);
        body.extend(f32s(&[1.0, 0.0, -2.0]));
        body.extend([0x6c, 0x44]);
        body.extend(f32s(&[0.0, 0.0, 0.0, 1.0]));
        body.push(0x1e);
        body
    }

    fn component(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![kind, u8::try_from(body.len()).expect("short body")];
        out.extend(body);
        out
    }

    #[test]
    fn a_transform_reads_field_by_field() {
        let body = transform();
        let fields: Vec<_> = scalar_fields(&body).collect();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0].0, 0);
        assert_eq!(fields[0].1.f32s::<3>(), Some([63.5, 85.0, 64.5]));
        assert_eq!(fields[1].1.f32s::<3>(), Some([1.0, 0.0, -2.0]));
        assert_eq!(fields[2].0, 6);
        assert_eq!(fields[2].1.f32s::<4>(), Some([0.0, 0.0, 0.0, 1.0]));
        assert_eq!(fields[2].1.f32s::<3>(), None, "the count must match");
    }

    #[test]
    fn scalars_of_every_kind_and_the_stop_at_composites() {
        let mut body = vec![0x00, 0x05, 0x12, 0x03, 0x24, 1, 2, 3, 4, 0x36];
        body.extend([0u8; 8]);
        body.extend([0x48, 0x02, b'h', b'i']);
        // A vector (token type E, kind 3) stops the reader; the field after it is not read.
        body.extend([0x3e, 0x00, 0x52, 0x02, 0x1e]);
        let fields: Vec<_> = scalar_fields(&body).collect();
        assert_eq!(
            fields,
            vec![
                (0, Scalar::Uint(5)),
                (1, Scalar::Int(-2)),
                (2, Scalar::Four([1, 2, 3, 4])),
                (3, Scalar::Eight([0; 8])),
                (4, Scalar::Bytes(b"hi")),
            ]
        );
    }

    #[test]
    fn components_and_entities_frame_exactly() {
        let mut run = component(0x14, &[0x22, 0x0e, 0x1e]);
        run.extend(component(0x2e, &transform()));
        assert_eq!(find_component(&run, 0x2e), Some(transform().as_slice()));
        assert_eq!(
            find_component(&run, 0x14),
            Some([0x22, 0x0e, 0x1e].as_slice())
        );
        assert_eq!(find_component(&run, 0x15), None);
        // A body running past the end breaks the run.
        assert_eq!(find_component(&run[..run.len() - 1], 0x2e), None);

        // [kind][zigzag id 4242][length][components]
        let mut entity = vec![0x00, 0xa4, 0x42, u8::try_from(run.len()).expect("short")];
        entity.extend(&run);
        assert_eq!(entity_components(&entity), Some(run.as_slice()));
        entity.push(0);
        assert_eq!(
            entity_components(&entity),
            None,
            "the length covers the rest"
        );
        assert_eq!(entity_components(&[]), None);
    }

    /// `data` as the official server writes a player's entity: zlib header `78 01`, deflate, a
    /// sync flush, no end.
    fn unfinished(data: &[u8]) -> Vec<u8> {
        let mut deflater = flate2::Compress::new(flate2::Compression::fast(), true);
        let mut out = Vec::with_capacity(data.len() + 64);
        deflater
            .compress_vec(data, &mut out, flate2::FlushCompress::Sync)
            .expect("compresses");
        out
    }

    #[test]
    fn unfinished_streams_inflate_within_the_bound() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let stream = unfinished(&data);
        assert_eq!(&stream[..2], [0x78, 0x01]);
        assert_eq!(inflate_unfinished(&stream, 1 << 20), Some(data.clone()));
        assert_eq!(
            inflate_unfinished(&stream, data.len()),
            None,
            "at the bound"
        );
        assert_eq!(inflate_unfinished(&stream, 1000), None);
        // A finished stream reads too; a broken one does not.
        let mut finished = flate2::Compress::new(flate2::Compression::fast(), true);
        let mut whole = Vec::with_capacity(1024);
        finished
            .compress_vec(b"abc", &mut whole, flate2::FlushCompress::Finish)
            .expect("compresses");
        assert_eq!(inflate_unfinished(&whole, 1024), Some(b"abc".to_vec()));
        assert_eq!(inflate_unfinished(&[0x78, 0x01, 0xff, 0xff], 1024), None);
        assert_eq!(inflate_unfinished(&[], 1024), Some(Vec::new()));
    }

    #[test]
    fn junk_never_panics() {
        for a in 0..=255u8 {
            for b in [0u8, 0x0f, 0x7f, 0x80, 0xff] {
                let junk = [a, b, a, 0x80, b, 0xff, 0xff, 0xff, 0xff, 0x0f];
                let _ = scalar_fields(&junk).count();
                let _ = find_component(&junk, 0x2e);
                let _ = entity_components(&junk);
                let _ = inflate_unfinished(&junk, 1024);
            }
        }
        // A fixed array whose count overflows the length is refused, not allocated.
        let body = [
            0x0c, 0xf4, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01,
        ];
        assert_eq!(scalar_fields(&body).count(), 0);
    }
}
