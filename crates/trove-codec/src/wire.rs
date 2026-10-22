// Message-layer format knowledge from NepoOwen/trove-network-client (MIT, Copyright (c) 2026 NepoOwen,
// commit aa286acc11c8436e4ac7015558404b04848be644) via docs/research/p1-message-layer.md; no code copied.
// See THIRD_PARTY_NOTICES.md.

//! Wire primitives: unsigned LEB128 varints, zigzag, field tags, length-delimited payloads.
//!
//! Every reader function checks bounds and returns an error instead of panicking, whatever the input.
//!
//! Field tags (docs/research/p1-message-layer.md section 1.3):
//!
//! - normal form, `tag & 7` in `0..=6`: `wire = tag & 7`, `field = tag >> 3`;
//! - extended form, `tag & 7 == 7`: `wire = tag & 0x3F`, `field = tag >> 6`.
//!
//! The byte `0x0F` (extended form, field 0, wire 15) ends a field sequence. The payload of each wire is
//! listed in [`wires`]; `crate::raw` parses them.

use std::fmt;

/// The most bytes a varint may take (enough for 64 bits).
pub const MAX_VARINT_LEN: usize = 10;

/// The byte that ends a field sequence: extended form, field 0, wire 15.
pub const END_MARKER: u8 = 0x0F;

/// The wire number of the end marker.
pub const WIRE_END: u8 = 15;

/// Wire numbers and their payloads (docs/research/s1-gameplay-messages.md section 8 for 5, 23 and 31;
/// docs/research/protocol-map/encoding.md section 2 for the exe's own readers and writers).
///
/// Every other wire (the extended wires 7, 39, 47, 55 and 63) has no known payload; parsing stops at it,
/// since a wrong guess would desynchronize the rest of the sequence.
pub mod wires {
    /// No payload; the value is 0.
    pub const ZERO: u8 = 0;
    /// No payload; the value is 1.
    pub const ONE: u8 = 1;
    /// Zigzag-encoded varint.
    pub const ZIGZAG: u8 = 2;
    /// Unsigned varint.
    pub const VARINT: u8 = 3;
    /// Exactly one byte: a Byte other than 0 and 1, which travel as wires 0 and 1 (FACT,
    /// `FUN_1409fa110`).
    pub const BYTE: u8 = 4;
    /// Exactly eight bytes, a little-endian IEEE-754 double (OBSERVED in S1), or four, a float (FACT: the
    /// writers `FUN_1409fa130` and `FUN_1409fa160`, the readers `FUN_1409f4fb0` and `FUN_1409f5000`).
    /// The wire does not tell which; only the schema does (`crate::raw::Hint::Float`).
    pub const F64: u8 = 5;
    /// Varint length, then that many bytes. A Result field instead carries a zigzag code, a varint length
    /// and the text, with no length in front of the whole (FACT, `FUN_1409fa050`); only the schema tells
    /// it apart (`crate::raw::Hint::Result`).
    pub const BYTES: u8 = 6;
    /// Extended form: an embedded typed message, a varint type id and then that type's field sequence
    /// closed by its own `0x0F`, with no length prefix (OBSERVED in S1).
    pub const STRUCT: u8 = 23;
    /// Extended form: a list, a varint count and then exactly that many tagged values, each with field
    /// number 0, with no terminator (OBSERVED in S1).
    pub const LIST: u8 = 31;
}

/// A malformed or truncated wire encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    /// The input ended inside a value.
    #[error("input ends inside a value at offset {offset}")]
    UnexpectedEof {
        /// Offset where the value started.
        offset: usize,
    },
    /// A varint longer than ten bytes or with bits beyond 64.
    #[error("varint at offset {offset} overflows 64 bits")]
    VarintOverflow {
        /// Offset where the varint started.
        offset: usize,
    },
    /// A length prefix larger than the remaining input.
    #[error(
        "length {len} at offset {offset} runs past the end of the input ({available} bytes left)"
    )]
    LengthOverrun {
        /// Offset of the length prefix.
        offset: usize,
        /// The length read.
        len: u64,
        /// Bytes left after the length prefix.
        available: usize,
    },
}

/// Zigzag-encodes a signed value (the 64-bit protobuf mapping): `(v << 1) ^ (v >> 63)`.
pub fn zigzag_encode(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

/// Decodes a zigzag value: `(z >> 1) ^ -(z & 1)`.
pub fn zigzag_decode(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

/// Number of bytes the minimal varint encoding of `value` takes.
pub fn varint_len(value: u64) -> usize {
    let bits = 64 - value.leading_zeros() as usize;
    bits.div_ceil(7).max(1)
}

/// Appends the minimal varint encoding of `value`.
pub fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7F) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// A decoded field tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tag {
    /// Field number.
    pub field: u64,
    /// Wire number: 0 to 6 in the normal form; 7, 15, 23, ..., 63 in the extended form.
    pub wire: u8,
}

impl Tag {
    /// Splits a raw tag value into field and wire.
    pub fn from_raw(raw: u64) -> Self {
        if raw & 7 == 7 {
            Self {
                field: raw >> 6,
                wire: (raw & 0x3F) as u8,
            }
        } else {
            Self {
                field: raw >> 3,
                wire: (raw & 7) as u8,
            }
        }
    }

    /// The raw tag value, or `None` when the wire cannot be written (the normal form takes 0 to 6, the
    /// extended form wires below 64 whose low three bits are all set) or the field number does not fit.
    pub fn to_raw(self) -> Option<u64> {
        if is_extended_wire(self.wire) {
            (self.field <= u64::MAX >> 6).then(|| (self.field << 6) | u64::from(self.wire))
        } else if self.wire <= 6 {
            (self.field <= u64::MAX >> 3).then(|| (self.field << 3) | u64::from(self.wire))
        } else {
            None
        }
    }

    /// Whether this tag ends a field sequence (any wire-15 tag does; only `0x0F` is canonical).
    pub fn is_end(self) -> bool {
        self.wire == WIRE_END
    }
}

/// Whether `wire` is written in the extended tag form: below 64 with the low three bits set.
pub fn is_extended_wire(wire: u8) -> bool {
    wire < 64 && wire & 7 == 7
}

/// Appends the tag for `field` and `wire`. `wire` must be writable (see [`Tag::to_raw`]); callers in this
/// crate only pass wires produced by [`crate::raw::RawValue::wire`], which always are, with field numbers
/// below 2^32.
pub(crate) fn put_tag(out: &mut Vec<u8>, field: u32, wire: u8) {
    let field = u64::from(field);
    let raw = if is_extended_wire(wire) {
        (field << 6) | u64::from(wire)
    } else {
        (field << 3) | u64::from(wire & 7)
    };
    put_varint(out, raw);
}

/// A bounds-checked cursor over a byte slice.
#[derive(Clone)]
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

// The buffer may hold a ticket; Debug shows sizes only.
impl fmt::Debug for Reader<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reader")
            .field("len", &self.buf.len())
            .field("pos", &self.pos)
            .finish()
    }
}

impl<'a> Reader<'a> {
    /// A reader at the start of `buf`.
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    /// Current offset from the start of the buffer.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Bytes left.
    pub fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    /// Whether every byte has been read.
    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    /// The unread bytes.
    pub fn rest(&self) -> &'a [u8] {
        self.buf.get(self.pos..).unwrap_or_default()
    }

    /// Reads one byte.
    pub fn read_u8(&mut self) -> Result<u8, WireError> {
        let byte = *self
            .buf
            .get(self.pos)
            .ok_or(WireError::UnexpectedEof { offset: self.pos })?;
        self.pos += 1;
        Ok(byte)
    }

    /// Reads a little-endian u32 (the bits of a four-byte wire-5 float, too).
    pub fn read_u32_le(&mut self) -> Result<u32, WireError> {
        let bytes = self.read_slice(4)?;
        let mut array = [0u8; 4];
        array.copy_from_slice(bytes);
        Ok(u32::from_le_bytes(array))
    }

    /// Reads eight bytes as a little-endian u64 (the bits of a wire-5 double).
    pub fn read_u64_le(&mut self) -> Result<u64, WireError> {
        let bytes = self.read_slice(8)?;
        let mut array = [0u8; 8];
        array.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(array))
    }

    /// Reads an unsigned LEB128 varint of at most ten bytes. Non-minimal encodings are accepted.
    pub fn read_varint(&mut self) -> Result<u64, WireError> {
        let start = self.pos;
        let mut value: u64 = 0;
        for index in 0..MAX_VARINT_LEN {
            let byte = *self
                .buf
                .get(self.pos)
                .ok_or(WireError::UnexpectedEof { offset: start })?;
            self.pos += 1;
            let bits = u64::from(byte & 0x7F);
            if index == MAX_VARINT_LEN - 1 && bits > 1 {
                return Err(WireError::VarintOverflow { offset: start });
            }
            value |= bits << (7 * index);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(WireError::VarintOverflow { offset: start })
    }

    /// Reads a zigzag varint.
    pub fn read_zigzag(&mut self) -> Result<i64, WireError> {
        self.read_varint().map(zigzag_decode)
    }

    /// Reads a field tag.
    pub fn read_tag(&mut self) -> Result<Tag, WireError> {
        self.read_varint().map(Tag::from_raw)
    }

    /// Reads exactly `len` bytes.
    pub fn read_slice(&mut self, len: usize) -> Result<&'a [u8], WireError> {
        let end = self
            .pos
            .checked_add(len)
            .filter(|end| *end <= self.buf.len())
            .ok_or(WireError::UnexpectedEof { offset: self.pos })?;
        let slice = self
            .buf
            .get(self.pos..end)
            .ok_or(WireError::UnexpectedEof { offset: self.pos })?;
        self.pos = end;
        Ok(slice)
    }

    /// Reads a varint length and then that many bytes; returns the range of the bytes within the buffer.
    pub fn read_length_delimited(&mut self) -> Result<std::ops::Range<usize>, WireError> {
        let start = self.pos;
        let len = self.read_varint()?;
        let available = self.remaining();
        let len_usize = usize::try_from(len)
            .ok()
            .filter(|l| *l <= available)
            .ok_or(WireError::LengthOverrun {
                offset: start,
                len,
                available,
            })?;
        let begin = self.pos;
        self.pos += len_usize;
        Ok(begin..self.pos)
    }
}

/// An append-only encoder.
#[derive(Clone, Default)]
pub struct Writer {
    buf: Vec<u8>,
}

impl fmt::Debug for Writer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Writer")
            .field("len", &self.buf.len())
            .finish()
    }
}

impl Writer {
    /// An empty writer.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty writer with room for `capacity` bytes.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
        }
    }

    /// Appends a minimal varint.
    pub fn varint(&mut self, value: u64) -> &mut Self {
        put_varint(&mut self.buf, value);
        self
    }

    /// Appends a zigzag varint.
    pub fn zigzag(&mut self, value: i64) -> &mut Self {
        put_varint(&mut self.buf, zigzag_encode(value));
        self
    }

    /// Appends a field tag; returns `None` (writing nothing) when the tag cannot be encoded.
    pub fn tag(&mut self, tag: Tag) -> Option<&mut Self> {
        let raw = tag.to_raw()?;
        put_varint(&mut self.buf, raw);
        Some(self)
    }

    /// Appends a varint length and the bytes.
    pub fn length_delimited(&mut self, bytes: &[u8]) -> &mut Self {
        put_varint(&mut self.buf, bytes.len() as u64);
        self.buf.extend_from_slice(bytes);
        self
    }

    /// Appends raw bytes.
    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(bytes);
        self
    }

    /// Appends a little-endian u32.
    pub fn u32_le(&mut self, value: u32) -> &mut Self {
        self.buf.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// Appends a little-endian u64.
    pub fn u64_le(&mut self, value: u64) -> &mut Self {
        self.buf.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// Appends the end marker `0x0F`.
    pub fn end_marker(&mut self) -> &mut Self {
        self.buf.push(END_MARKER);
        self
    }

    /// The bytes written so far.
    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    /// The written bytes.
    pub fn into_vec(self) -> Vec<u8> {
        self.buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_edges() {
        for value in [0u64, 1, 127, 128, 300, 1 << 21, (1 << 28) - 1, u64::MAX] {
            let mut out = Vec::new();
            put_varint(&mut out, value);
            assert_eq!(out.len(), varint_len(value));
            let mut reader = Reader::new(&out);
            assert_eq!(reader.read_varint(), Ok(value));
            assert!(reader.is_empty());
        }
        // 12345678 from the docs' fake examples.
        let mut out = Vec::new();
        put_varint(&mut out, 12_345_678);
        assert_eq!(out, [0xce, 0xc2, 0xf1, 0x05]);
    }

    #[test]
    fn varint_errors() {
        assert_eq!(
            Reader::new(&[0x80]).read_varint(),
            Err(WireError::UnexpectedEof { offset: 0 })
        );
        let eleven = [0xFF; 11];
        assert_eq!(
            Reader::new(&eleven).read_varint(),
            Err(WireError::VarintOverflow { offset: 0 })
        );
        let mut ten = [0xFF; 10];
        ten[9] = 0x02;
        assert_eq!(
            Reader::new(&ten).read_varint(),
            Err(WireError::VarintOverflow { offset: 0 })
        );
        ten[9] = 0x01;
        assert_eq!(Reader::new(&ten).read_varint(), Ok(u64::MAX));
        // Non-minimal encodings are accepted.
        assert_eq!(Reader::new(&[0x80, 0x00]).read_varint(), Ok(0));
    }

    #[test]
    fn zigzag_mapping() {
        assert_eq!(zigzag_encode(0), 0);
        assert_eq!(zigzag_encode(-1), 1);
        assert_eq!(zigzag_encode(1), 2);
        assert_eq!(zigzag_encode(-5), 9);
        assert_eq!(zigzag_decode(9), -5);
        assert_eq!(zigzag_decode(u64::MAX), i64::MIN);
        assert_eq!(zigzag_encode(i64::MIN), u64::MAX);
    }

    #[test]
    fn tags_from_the_docs() {
        let cases: &[(&[u8], u64, u8)] = &[
            (&[0x03], 0, 3),
            (&[0x06], 0, 6),
            (&[0x0e], 1, 6),
            (&[0x11], 2, 1),
            (&[0x13], 2, 3),
            (&[0x21], 4, 1),
            (&[0x89, 0x01], 17, 1),
            (&[0xd7, 0x02], 5, 23),
            (&[0x0f], 0, 15),
        ];
        for (bytes, field, wire) in cases {
            let tag = Reader::new(bytes).read_tag().expect("tag");
            assert_eq!((tag.field, tag.wire), (*field, *wire), "{bytes:02x?}");
            let mut writer = Writer::new();
            writer.tag(tag).expect("encodable");
            assert_eq!(writer.as_slice(), *bytes);
        }
        assert!(Tag { field: 0, wire: 8 }.to_raw().is_none());
        assert!(
            Tag {
                field: 0,
                wire: 64 + 7
            }
            .to_raw()
            .is_none()
        );
        assert!(Tag::from_raw(0x4f).is_end());
    }

    #[test]
    fn fixed_width_reads() {
        let bytes = 0.5f64.to_bits().to_le_bytes();
        assert_eq!(Reader::new(&bytes).read_u64_le(), Ok(0.5f64.to_bits()));
        assert_eq!(
            Reader::new(&bytes[..7]).read_u64_le(),
            Err(WireError::UnexpectedEof { offset: 0 })
        );
        let mut writer = Writer::new();
        writer.u64_le(0.5f64.to_bits());
        assert_eq!(writer.as_slice(), bytes);
    }

    #[test]
    fn debug_shows_sizes_only() {
        let reader = Reader::new(b"hunter2");
        assert_eq!(format!("{reader:?}"), "Reader { len: 7, pos: 0 }");
        let mut writer = Writer::new();
        writer.bytes(b"hunter2");
        assert_eq!(format!("{writer:?}"), "Writer { len: 7 }");
    }

    #[test]
    fn length_delimited_bounds() {
        let mut reader = Reader::new(&[0x03, b'a', b'b']);
        assert_eq!(
            reader.read_length_delimited(),
            Err(WireError::LengthOverrun {
                offset: 0,
                len: 3,
                available: 2
            })
        );
        let mut reader = Reader::new(&[0x02, b'a', b'b', 0x0f]);
        assert_eq!(reader.read_length_delimited(), Ok(1..3));
        assert_eq!(reader.rest(), [0x0f]);
        let huge = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01];
        assert!(matches!(
            Reader::new(&huge).read_length_delimited(),
            Err(WireError::LengthOverrun { .. })
        ));
    }
}
