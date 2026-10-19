// Message-layer format knowledge from NepoOwen/trove-network-client (MIT, Copyright (c) 2026 NepoOwen,
// commit aa286acc11c8436e4ac7015558404b04848be644) via docs/research/p1-message-layer.md; no code copied.
// See THIRD_PARTY_NOTICES.md.

//! Schema-free message model that keeps every field in order with its exact wire.
//!
//! A segment payload holds whole messages back to back:
//!
//! ```text
//! [u32 LE total][u32 LE type_id][field][field]...[0x0F]
//! ```
//!
//! `total` counts the bytes after itself (type id, fields, end marker). [`split_messages`] walks a payload,
//! [`parse_fields`] parses a nested field sequence, and [`RawMessage::encode`] writes a message back.
//! Parsing then encoding reproduces any well-formed message byte for byte: one whose varints are minimal and
//! whose single canonical `0x0F` sits exactly at `total + 4`. Compare [`RawMessage::encode`] with the input
//! to detect anything else.
//!
//! Every parser counts a sequence's fields before it allocates them, and allocates exactly that many slots.
//! The `_with` variants ([`split_messages_with`], [`parse_fields_with`], [`scan_fields_with`],
//! [`RawMessage::parse_with`]) also enforce [`ParseLimits`] (see `crate::limits`); the others parse without
//! limits.
//!
//! [`fmt::Debug`] of these types never prints field values (a raw message may hold a ticket or an account
//! id and has no schema to tell): it shows field numbers, wires and sizes only. Use `crate::decode` with a
//! schema to see values, with sensitive ones redacted.

use std::fmt;
use std::ops::Range;

use bytes::Bytes;
use trove_schema::ForceWire;

use crate::limits::{ParseLimits, field_vec};
use crate::wire::{self, Reader, WireError, put_varint, wires};

/// An unusual wire that carries a varint payload: 4 or 5 (normal form, never seen; P1 guesses a varint) or
/// the extended-form wire 23 (P1's comment says real SessionData bodies use it; UNVERIFIED).
///
/// Only the wires [`parse_fields`] reads can be built: encoding stays infallible, and whatever this crate
/// encodes it also parses back. Other extended wires have no known payload shape; parsing stops there.
///
/// Reading 4 and 5 as varints follows P1's decoder, a guess (docs/research/p1-message-layer.md section 1.4);
/// section 1.12 of the same note would rather stop at them. Every occurrence is reported by
/// [`crate::decode()`], and S7a checks whether either wire occurs at all.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ExtWire(u8);

impl ExtWire {
    /// Wire 23, which P1's comment says real SessionData bodies use (UNVERIFIED).
    pub const EXT23: Self = Self(wires::EXT23);

    /// `Some` for 4, 5 and 23.
    pub fn new(wire: u8) -> Option<Self> {
        matches!(wire, wires::UNKNOWN4 | wires::UNKNOWN5 | wires::EXT23).then_some(Self(wire))
    }

    /// The wire number.
    pub fn get(self) -> u8 {
        self.0
    }
}

impl fmt::Debug for ExtWire {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A field value exactly as it travelled.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub enum RawValue {
    /// Wire 0: no payload, the value 0.
    #[default]
    Zero,
    /// Wire 1: no payload, the value 1.
    One,
    /// Wire 2: a zigzag varint.
    Zigzag(i64),
    /// Wire 3: an unsigned varint.
    Varint(u64),
    /// Wire 6: a varint length and the bytes (string, opaque bytes, blob or nested field sequence).
    Bytes(Bytes),
    /// Wires 4 and 5 and extended wires (23): a varint payload whose meaning is unknown.
    Extended {
        /// The wire.
        wire: ExtWire,
        /// The varint payload.
        payload: u64,
    },
}

impl RawValue {
    /// The wire this value travels as.
    pub fn wire(&self) -> u8 {
        match self {
            Self::Zero => wires::ZERO,
            Self::One => wires::ONE,
            Self::Zigzag(_) => wires::ZIGZAG,
            Self::Varint(_) => wires::VARINT,
            Self::Bytes(_) => wires::BYTES,
            Self::Extended { wire, .. } => wire.get(),
        }
    }

    /// The integer value of wires 0 to 3 (`None` for the others).
    pub fn as_int(&self) -> Option<i128> {
        match self {
            Self::Zero => Some(0),
            Self::One => Some(1),
            Self::Zigzag(v) => Some(i128::from(*v)),
            Self::Varint(v) => Some(i128::from(*v)),
            Self::Bytes(_) | Self::Extended { .. } => None,
        }
    }

    /// The bytes of a wire-6 value.
    pub fn as_bytes(&self) -> Option<&Bytes> {
        match self {
            Self::Bytes(b) => Some(b),
            _ => None,
        }
    }

    /// The value rule P1 and the official encoders follow: 0 as wire 0, 1 as wire 1, negatives as wire 2,
    /// anything else as wire 3. `None` outside the i64 and u64 ranges.
    pub fn from_int(value: i128) -> Option<Self> {
        match value {
            0 => Some(Self::Zero),
            1 => Some(Self::One),
            v if v < 0 => i64::try_from(v).ok().map(Self::Zigzag),
            v => u64::try_from(v).ok().map(Self::Varint),
        }
    }

    /// `value` on a forced wire: wire 3 writes negatives as their 64-bit two's complement, wire 2 zigzags.
    /// `None` when the value does not fit.
    pub fn forced(value: i128, force: ForceWire) -> Option<Self> {
        match force {
            ForceWire::Varint if value < 0 => {
                i64::try_from(value).ok().map(|v| Self::Varint(v as u64))
            }
            ForceWire::Varint => u64::try_from(value).ok().map(Self::Varint),
            ForceWire::Zigzag => i64::try_from(value).ok().map(Self::Zigzag),
        }
    }

    /// Size of the encoded payload (without the tag).
    pub fn payload_len(&self) -> usize {
        match self {
            Self::Zero | Self::One => 0,
            Self::Zigzag(v) => wire::varint_len(wire::zigzag_encode(*v)),
            Self::Varint(v) => wire::varint_len(*v),
            Self::Bytes(b) => wire::varint_len(b.len() as u64) + b.len(),
            Self::Extended { payload, .. } => wire::varint_len(*payload),
        }
    }
}

impl fmt::Debug for RawValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Zero => f.write_str("Zero"),
            Self::One => f.write_str("One"),
            Self::Zigzag(_) => f.write_str("Zigzag(..)"),
            Self::Varint(_) => f.write_str("Varint(..)"),
            Self::Bytes(b) => write!(f, "Bytes(<{} bytes>)", b.len()),
            Self::Extended { wire, .. } => write!(f, "Extended {{ wire: {wire:?}, .. }}"),
        }
    }
}

/// One field: number, wire and value, as it travelled.
///
/// `wire` always equals `value.wire()` for fields this crate builds or parses; the encoder writes
/// `value.wire()`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct RawField {
    /// Field number.
    pub num: u32,
    /// Wire number.
    pub wire: u8,
    /// The value.
    pub value: RawValue,
}

impl RawField {
    /// A field with the wire its value implies.
    pub fn new(num: u32, value: RawValue) -> Self {
        Self {
            num,
            wire: value.wire(),
            value,
        }
    }

    /// An integer field written by the value rule.
    pub fn uint(num: u32, value: u64) -> Self {
        Self::new(
            num,
            RawValue::from_int(i128::from(value)).unwrap_or(RawValue::Varint(value)),
        )
    }

    /// A signed integer field written by the value rule.
    pub fn int(num: u32, value: i64) -> Self {
        Self::new(
            num,
            RawValue::from_int(i128::from(value)).unwrap_or(RawValue::Zigzag(value)),
        )
    }

    /// A wire-6 field.
    pub fn bytes(num: u32, bytes: impl Into<Bytes>) -> Self {
        Self::new(num, RawValue::Bytes(bytes.into()))
    }

    /// A wire-6 field holding UTF-8 text.
    pub fn text(num: u32, text: &str) -> Self {
        Self::bytes(num, Bytes::copy_from_slice(text.as_bytes()))
    }

    /// A wire-6 field holding a nested field sequence (the fields followed by `0x0F`).
    pub fn nested(num: u32, fields: &[RawField]) -> Self {
        Self::bytes(num, encode_fields(fields))
    }

    /// Encoded size of the field, tag included.
    pub fn encoded_len(&self) -> usize {
        let wire = self.value.wire();
        let tag = if wire::is_extended_wire(wire) {
            (u64::from(self.num) << 6) | u64::from(wire)
        } else {
            (u64::from(self.num) << 3) | u64::from(wire)
        };
        wire::varint_len(tag) + self.value.payload_len()
    }
}

impl fmt::Debug for RawField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{} w{} {:?}", self.num, self.wire, self.value)
    }
}

/// A whole message: type id and fields in wire order.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct RawMessage {
    /// The 32-bit type id.
    pub type_id: u32,
    /// Fields in wire order (the end marker is implied).
    pub fields: Vec<RawField>,
}

impl fmt::Debug for RawMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawMessage")
            .field("type_id", &format_args!("0x{:08X}", self.type_id))
            .field("fields", &self.fields)
            .finish()
    }
}

/// Why a field sequence does not parse. Offsets are relative to the start of the sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FieldsError {
    /// A value is truncated or malformed.
    #[error(transparent)]
    Wire(#[from] WireError),
    /// The sequence ran out without an end marker.
    #[error("no end marker (0x0F) before the end of the field sequence")]
    MissingEndMarker,
    /// Bytes follow the end marker inside the sequence's own extent.
    #[error("{extra} byte(s) follow the end marker at offset {offset}")]
    BytesAfterEndMarker {
        /// Offset of the end marker.
        offset: usize,
        /// Bytes after it.
        extra: usize,
    },
    /// The sequence ends with a wire-15 tag other than the single byte `0x0F` (P1 would accept it).
    #[error("non-canonical end tag at offset {offset}")]
    NonCanonicalEnd {
        /// Offset of the tag.
        offset: usize,
    },
    /// A wire whose payload shape is unknown (extended wires other than 15 and 23); parsing stops because
    /// a wrong guess would desynchronize the rest.
    #[error("field {field} at offset {offset} uses wire {wire}, whose payload is unknown")]
    UnknownWire {
        /// Offset of the tag.
        offset: usize,
        /// Field number.
        field: u64,
        /// Wire number.
        wire: u8,
    },
    /// A field number beyond 32 bits.
    #[error("field number {field} at offset {offset} does not fit 32 bits")]
    FieldNumberTooLarge {
        /// Offset of the tag.
        offset: usize,
        /// Field number.
        field: u64,
    },
    /// The sequence would take the message past [`ParseLimits::max_fields`]; nothing beyond the
    /// limit is allocated.
    #[error("more fields than the parse limit of {limit} per message")]
    TooManyFields {
        /// The limit: fields per message, nested sequences included.
        limit: usize,
    },
    /// The sequence lies deeper than [`ParseLimits::max_depth`] below the message body; it is not
    /// parsed.
    #[error("nested deeper than the parse limit of {limit} level(s)")]
    TooDeep {
        /// The limit: nested levels below the message body.
        limit: usize,
    },
}

impl FieldsError {
    /// Whether a parse limit stopped the sequence ([`FieldsError::TooManyFields`],
    /// [`FieldsError::TooDeep`]): its bytes would parse, so it may hold values a parse would have
    /// found.
    pub(crate) fn is_limit(&self) -> bool {
        matches!(self, Self::TooManyFields { .. } | Self::TooDeep { .. })
    }
}

/// The outcome of scanning a field sequence: every field parsed before the end or the first error.
#[derive(Debug, Clone)]
pub struct FieldScan {
    /// Fields parsed, in order.
    pub fields: Vec<RawField>,
    /// Offset just after the last field parsed (where the end marker, the bad tag or the first field
    /// beyond a limit starts).
    pub consumed: usize,
    /// `Ok` when the sequence ended with a canonical `0x0F` as its last byte.
    pub outcome: Result<(), FieldsError>,
}

/// A field value located in its sequence. Wire-6 bytes are a range, so that counting fields needs neither
/// an allocation nor a reference count.
enum Located {
    Zero,
    One,
    Zigzag(i64),
    Varint(u64),
    Bytes(Range<usize>),
    Extended { wire: ExtWire, payload: u64 },
}

impl Located {
    fn into_value(self, sequence: &Bytes) -> RawValue {
        match self {
            Self::Zero => RawValue::Zero,
            Self::One => RawValue::One,
            Self::Zigzag(v) => RawValue::Zigzag(v),
            Self::Varint(v) => RawValue::Varint(v),
            Self::Bytes(range) => RawValue::Bytes(sequence.slice(range)),
            Self::Extended { wire, payload } => RawValue::Extended { wire, payload },
        }
    }
}

/// One step of a walk over a field sequence.
enum Step {
    /// A whole field.
    Field { num: u32, wire: u8, value: Located },
    /// The canonical end marker, as the sequence's last byte.
    End,
    /// What stops the walk.
    Error(FieldsError),
}

/// Reads the next field of a sequence. Never panics.
fn step(reader: &mut Reader<'_>) -> Step {
    if reader.is_empty() {
        return Step::Error(FieldsError::MissingEndMarker);
    }
    let tag_offset = reader.position();
    let tag = match reader.read_tag() {
        Ok(tag) => tag,
        Err(err) => return Step::Error(err.into()),
    };
    if tag.is_end() {
        let tag_len = reader.position() - tag_offset;
        if tag_len != 1 || tag.field != 0 {
            return Step::Error(FieldsError::NonCanonicalEnd { offset: tag_offset });
        }
        let extra = reader.remaining();
        if extra != 0 {
            return Step::Error(FieldsError::BytesAfterEndMarker {
                offset: tag_offset,
                extra,
            });
        }
        return Step::End;
    }
    let Ok(num) = u32::try_from(tag.field) else {
        return Step::Error(FieldsError::FieldNumberTooLarge {
            offset: tag_offset,
            field: tag.field,
        });
    };
    let value = match tag.wire {
        wires::ZERO => Ok(Located::Zero),
        wires::ONE => Ok(Located::One),
        wires::ZIGZAG => reader.read_zigzag().map(Located::Zigzag),
        wires::VARINT => reader.read_varint().map(Located::Varint),
        wires::BYTES => reader.read_length_delimited().map(Located::Bytes),
        other => match ExtWire::new(other) {
            Some(ext) => reader
                .read_varint()
                .map(|payload| Located::Extended { wire: ext, payload }),
            None => {
                return Step::Error(FieldsError::UnknownWire {
                    offset: tag_offset,
                    field: tag.field,
                    wire: other,
                });
            }
        },
    };
    match value {
        Ok(value) => Step::Field {
            num,
            wire: tag.wire,
            value,
        },
        Err(err) => Step::Error(err.into()),
    }
}

/// What a counting walk found: the whole fields before the end (at most the cap), and how it ended.
struct Count {
    fields: usize,
    outcome: Result<(), FieldsError>,
}

/// Counts the fields of a sequence without allocating. A field beyond `cap` stops the count with
/// [`FieldsError::TooManyFields`] naming `limit`.
fn count_fields(bytes: &[u8], cap: usize, limit: usize) -> Count {
    let mut reader = Reader::new(bytes);
    let mut fields = 0usize;
    loop {
        match step(&mut reader) {
            Step::Field { .. } if fields >= cap => {
                return Count {
                    fields,
                    outcome: Err(FieldsError::TooManyFields { limit }),
                };
            }
            Step::Field { .. } => fields += 1,
            Step::End => {
                return Count {
                    fields,
                    outcome: Ok(()),
                };
            }
            Step::Error(error) => {
                return Count {
                    fields,
                    outcome: Err(error),
                };
            }
        }
    }
}

/// Whether `bytes` are a whole field sequence with at least one field, every field passing
/// `accept(number, wire)`; checked without allocating.
pub(crate) fn is_sequence_where(bytes: &[u8], mut accept: impl FnMut(u32, u8) -> bool) -> bool {
    let mut reader = Reader::new(bytes);
    let mut any = false;
    loop {
        match step(&mut reader) {
            Step::Field { num, wire, .. } => {
                if !accept(num, wire) {
                    return false;
                }
                any = true;
            }
            Step::End => return any,
            Step::Error(_) => return false,
        }
    }
}

/// The first `count` fields of a sequence (which a counting walk saw), in exactly `count` slots, and the
/// offset after them.
fn collect_fields(bytes: &Bytes, count: usize) -> (Vec<RawField>, usize) {
    let mut fields = field_vec(count);
    let mut reader = Reader::new(bytes);
    while fields.len() < count {
        let Step::Field { num, wire, value } = step(&mut reader) else {
            break;
        };
        fields.push(RawField {
            num,
            wire,
            value: value.into_value(bytes),
        });
    }
    (fields, reader.position())
}

/// [`scan_fields`] keeping at most `cap` fields; more is [`FieldsError::TooManyFields`] naming `limit`.
pub(crate) fn scan_fields_capped(bytes: &Bytes, cap: usize, limit: usize) -> FieldScan {
    let count = count_fields(bytes, cap, limit);
    let (fields, consumed) = collect_fields(bytes, count.fields);
    FieldScan {
        fields,
        consumed,
        outcome: count.outcome,
    }
}

/// [`parse_fields`] refusing more than `cap` fields with [`FieldsError::TooManyFields`] naming `limit`.
/// Nothing is allocated unless the whole sequence parses.
pub(crate) fn parse_fields_capped(
    bytes: &Bytes,
    cap: usize,
    limit: usize,
) -> Result<Vec<RawField>, FieldsError> {
    let count = count_fields(bytes, cap, limit);
    count.outcome?;
    Ok(collect_fields(bytes, count.fields).0)
}

/// Scans a field sequence, keeping every field parsed before an error. Never panics.
pub fn scan_fields(bytes: &Bytes) -> FieldScan {
    scan_fields_with(bytes, ParseLimits::UNLIMITED)
}

/// [`scan_fields`] keeping at most [`ParseLimits::max_fields`] fields; a field beyond them ends the scan
/// with [`FieldsError::TooManyFields`], and `consumed` is where it starts. The other limits do not apply
/// to one flat sequence (see [`crate::FieldBudget`] for nested ones).
pub fn scan_fields_with(bytes: &Bytes, limits: ParseLimits) -> FieldScan {
    scan_fields_capped(bytes, limits.max_fields, limits.max_fields)
}

/// Parses a nested field sequence that must end with `0x0F` as its last byte.
pub fn parse_fields(bytes: &Bytes) -> Result<Vec<RawField>, FieldsError> {
    parse_fields_with(bytes, ParseLimits::UNLIMITED)
}

/// [`parse_fields`] refusing a sequence of more than [`ParseLimits::max_fields`] fields with
/// [`FieldsError::TooManyFields`], before anything is allocated. The other limits do not apply to one
/// flat sequence (see [`crate::FieldBudget`] for nested ones).
pub fn parse_fields_with(bytes: &Bytes, limits: ParseLimits) -> Result<Vec<RawField>, FieldsError> {
    parse_fields_capped(bytes, limits.max_fields, limits.max_fields)
}

/// Encodes fields followed by the end marker.
pub fn encode_fields(fields: &[RawField]) -> Vec<u8> {
    let mut out = Vec::with_capacity(fields.iter().map(RawField::encoded_len).sum::<usize>() + 1);
    put_fields(&mut out, fields);
    out.push(wire::END_MARKER);
    out
}

fn put_fields(out: &mut Vec<u8>, fields: &[RawField]) {
    for field in fields {
        let wire = field.value.wire();
        wire::put_tag(out, field.num, wire);
        match &field.value {
            RawValue::Zero | RawValue::One => {}
            RawValue::Zigzag(v) => put_varint(out, wire::zigzag_encode(*v)),
            RawValue::Varint(v) => put_varint(out, *v),
            RawValue::Bytes(b) => {
                put_varint(out, b.len() as u64);
                out.extend_from_slice(b);
            }
            RawValue::Extended { payload, .. } => put_varint(out, *payload),
        }
    }
}

/// Why a message cannot be encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    /// The message is larger than the u32 `total` can describe.
    #[error("a message of {len} bytes does not fit the u32 total")]
    TooLarge {
        /// Bytes after the total field.
        len: usize,
    },
}

impl RawMessage {
    /// A message with no fields.
    pub fn empty(type_id: u32) -> Self {
        Self {
            type_id,
            fields: Vec::new(),
        }
    }

    /// The first field with number `num`.
    pub fn field(&self, num: u32) -> Option<&RawField> {
        self.fields.iter().find(|f| f.num == num)
    }

    /// Encoded size, header included.
    pub fn encoded_len(&self) -> usize {
        8 + self.fields.iter().map(RawField::encoded_len).sum::<usize>() + 1
    }

    /// Encodes the message: `[total][type_id][fields][0x0F]`.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut out = Vec::with_capacity(self.encoded_len());
        self.encode_into(&mut out)?;
        Ok(out)
    }

    /// Appends the encoded message to `out` (several messages may share one segment payload).
    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        let start = out.len();
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&self.type_id.to_le_bytes());
        put_fields(out, &self.fields);
        out.push(wire::END_MARKER);
        let len = out.len() - start - 4;
        let Ok(total) = u32::try_from(len) else {
            out.truncate(start);
            return Err(EncodeError::TooLarge { len });
        };
        if let Some(slot) = out.get_mut(start..start + 4) {
            slot.copy_from_slice(&total.to_le_bytes());
        }
        Ok(())
    }

    /// Parses exactly one message; any byte after it is an error.
    pub fn parse(bytes: impl Into<Bytes>) -> Result<Self, Anomaly> {
        Self::parse_with(bytes, ParseLimits::UNLIMITED)
    }

    /// [`RawMessage::parse`] within [`ParseLimits::max_fields`]: a message with more fields is an
    /// [`Anomaly::Body`] holding [`FieldsError::TooManyFields`], found before anything is allocated.
    pub fn parse_with(bytes: impl Into<Bytes>, limits: ParseLimits) -> Result<Self, Anomaly> {
        let bytes = bytes.into();
        let len = bytes.len();
        let mut split = split_messages_with(
            bytes,
            ParseLimits {
                max_messages: 1,
                ..limits
            },
        );
        let first = split
            .next()
            .ok_or(Anomaly::Trailing { offset: 0, len: 0 })?;
        let message = first.message?;
        let end = first.offset + first.bytes.len();
        if end != len {
            return Err(Anomaly::Trailing {
                offset: end,
                len: len - end,
            });
        }
        Ok(message)
    }
}

/// Something in a segment payload that is not a well-formed message.
///
/// Display output names offsets, sizes and type ids only, never payload bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Anomaly {
    /// The message's `total + 4` runs past the end of the payload; the rest of the payload is dropped.
    #[error(
        "message at offset {offset}: total {total} runs past the end of the payload ({available} bytes after the length)"
    )]
    Overrun {
        /// Offset of the message.
        offset: usize,
        /// Its total.
        total: u32,
        /// Bytes after the total field.
        available: usize,
    },
    /// A total of 0 (P1 reads it as "to the end of the segment"); the rest of the payload is dropped.
    #[error("message at offset {offset} has total 0")]
    ZeroTotal {
        /// Offset of the message.
        offset: usize,
    },
    /// Bytes that do not form a message: fewer than 8 at the end of a payload (too few for a
    /// header), or those after the last item a walk may yield. [`RawMessage::parse`] yields one
    /// message; [`split_messages_with`] yields [`ParseLimits::max_messages`] items, and
    /// [`SplitMessages::stopped_at_limit`] tells when it stopped there.
    #[error("{len} trailing byte(s) at offset {offset} do not form a message")]
    Trailing {
        /// Offset of the bytes.
        offset: usize,
        /// How many.
        len: usize,
    },
    /// A total smaller than the 4-byte type id; the message's extent is skipped.
    #[error("message at offset {offset}: total {total} cannot hold a type id")]
    TooShort {
        /// Offset of the message.
        offset: usize,
        /// Its total.
        total: u32,
    },
    /// The message is framed correctly but its fields do not parse; its extent is skipped.
    #[error("message 0x{type_id:08X} at offset {offset}: {error} (offsets from byte {offset} + 8)")]
    Body {
        /// Offset of the message.
        offset: usize,
        /// Its type id.
        type_id: u32,
        /// What is wrong with the field sequence.
        error: FieldsError,
    },
}

impl Anomaly {
    /// Whether [`split_messages`] stops after this anomaly (the payload cannot be framed any further).
    pub fn ends_payload(&self) -> bool {
        matches!(
            self,
            Self::Overrun { .. } | Self::ZeroTotal { .. } | Self::Trailing { .. }
        )
    }
}

/// One item of [`split_messages`].
#[derive(Clone)]
pub struct Split {
    /// Offset of the item in the payload.
    pub offset: usize,
    /// The item's bytes: the whole message, header included, or the unframeable rest of the payload.
    pub bytes: Bytes,
    /// The parsed message, or what is wrong with these bytes.
    pub message: Result<RawMessage, Anomaly>,
}

impl fmt::Debug for Split {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Split")
            .field("offset", &self.offset)
            .field("len", &self.bytes.len())
            .field("message", &self.message)
            .finish()
    }
}

/// Walks a segment payload message by message.
///
/// Each message is framed by its `total`. A message whose fields do not parse yields an
/// [`Anomaly::Body`] and the walk continues after it; an overrun, a total of 0 or fewer than 8 trailing
/// bytes yield one anomaly and end the walk. Never panics, whatever the input. No limits apply beyond the
/// payload's own size; see [`split_messages_with`].
///
/// A `Vec<u8>` or [`Bytes`] payload is used without copying; wrap a borrowed slice with
/// [`Bytes::copy_from_slice`].
pub fn split_messages(payload: impl Into<Bytes>) -> SplitMessages {
    split_messages_with(payload, ParseLimits::UNLIMITED)
}

/// [`split_messages`] within `limits`:
///
/// - a message with more than [`ParseLimits::max_fields`] fields is an [`Anomaly::Body`] holding
///   [`FieldsError::TooManyFields`], found by counting before anything is allocated; the walk continues
///   after it;
/// - after [`ParseLimits::max_messages`] items (messages and anomalies alike), the rest of the payload is
///   one [`Anomaly::Trailing`] that ends the walk, without being split
///   ([`SplitMessages::stopped_at_limit`] is then true).
///
/// [`ParseLimits::max_depth`] does not apply here: splitting parses message bodies only.
pub fn split_messages_with(payload: impl Into<Bytes>, limits: ParseLimits) -> SplitMessages {
    SplitMessages {
        payload: payload.into(),
        pos: 0,
        done: false,
        limits,
        items: 0,
        stopped_at_limit: false,
    }
}

/// Iterator returned by [`split_messages`] and [`split_messages_with`].
#[derive(Clone)]
pub struct SplitMessages {
    payload: Bytes,
    pos: usize,
    done: bool,
    limits: ParseLimits,
    items: usize,
    stopped_at_limit: bool,
}

impl fmt::Debug for SplitMessages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SplitMessages")
            .field("len", &self.payload.len())
            .field("pos", &self.pos)
            .field("done", &self.done)
            .field("items", &self.items)
            .field("stopped_at_limit", &self.stopped_at_limit)
            .finish()
    }
}

impl SplitMessages {
    /// The limits this walk enforces.
    pub fn limits(&self) -> ParseLimits {
        self.limits
    }

    /// Whether the walk ended because the payload holds more than [`ParseLimits::max_messages`] items:
    /// its last item, an [`Anomaly::Trailing`], then covers bytes that were never split.
    pub fn stopped_at_limit(&self) -> bool {
        self.stopped_at_limit
    }

    fn stop(&mut self, offset: usize, anomaly: Anomaly) -> Split {
        self.done = true;
        let bytes = self.payload.slice(offset.min(self.payload.len())..);
        self.pos = self.payload.len();
        Split {
            offset,
            bytes,
            message: Err(anomaly),
        }
    }
}

impl Iterator for SplitMessages {
    type Item = Split;

    fn next(&mut self) -> Option<Split> {
        if self.done || self.pos >= self.payload.len() {
            return None;
        }
        let offset = self.pos;
        let remaining = self.payload.len() - offset;
        if self.items >= self.limits.max_messages {
            self.stopped_at_limit = true;
            return Some(self.stop(
                offset,
                Anomaly::Trailing {
                    offset,
                    len: remaining,
                },
            ));
        }
        self.items += 1;
        if remaining < 8 {
            return Some(self.stop(
                offset,
                Anomaly::Trailing {
                    offset,
                    len: remaining,
                },
            ));
        }
        let mut reader = Reader::new(self.payload.get(offset..).unwrap_or_default());
        let (Ok(total), Ok(type_id)) = (reader.read_u32_le(), reader.read_u32_le()) else {
            return Some(self.stop(
                offset,
                Anomaly::Trailing {
                    offset,
                    len: remaining,
                },
            ));
        };
        if total == 0 {
            return Some(self.stop(offset, Anomaly::ZeroTotal { offset }));
        }
        let available = remaining - 4;
        let Some(len) = usize::try_from(total)
            .ok()
            .filter(|t| *t <= available)
            .map(|t| t + 4)
        else {
            return Some(self.stop(
                offset,
                Anomaly::Overrun {
                    offset,
                    total,
                    available,
                },
            ));
        };
        let bytes = self.payload.slice(offset..offset + len);
        self.pos = offset + len;
        let message = if total < 4 {
            Err(Anomaly::TooShort { offset, total })
        } else {
            let max_fields = self.limits.max_fields;
            parse_fields_capped(&bytes.slice(8..), max_fields, max_fields)
                .map(|fields| RawMessage { type_id, fields })
                .map_err(|error| Anomaly::Body {
                    offset,
                    type_id,
                    error,
                })
        };
        Some(Split {
            offset,
            bytes,
            message,
        })
    }
}

impl std::iter::FusedIterator for SplitMessages {}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Bytes {
        Bytes::from(hex::decode(text.replace(' ', "")).expect("hex"))
    }

    #[test]
    fn world_ready_round_trip() {
        let bytes = hex("05 00 00 00 15 61 fd 01 0f");
        let msg = RawMessage::parse(bytes.clone()).expect("parses");
        assert_eq!(msg.type_id, 0x01FD_6115);
        assert!(msg.fields.is_empty());
        assert_eq!(msg.encode().expect("encodes"), bytes);
    }

    #[test]
    fn unusual_wires_survive_a_round_trip() {
        // field 1 wire 4 (varint 5), field 5 wire 23 (varint 300), field 2 wire 5.
        let body = [0x0c, 0x05, 0xd7, 0x02, 0xac, 0x02, 0x15, 0x00, 0x0f];
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&0x1234_5678u32.to_le_bytes());
        bytes.extend_from_slice(&body);
        let msg = RawMessage::parse(bytes.clone()).expect("parses");
        assert_eq!(msg.fields.len(), 3);
        assert_eq!(msg.fields[1].wire, 23);
        assert_eq!(
            msg.fields[1].value,
            RawValue::Extended {
                wire: ExtWire::EXT23,
                payload: 300
            }
        );
        assert_eq!(msg.encode().expect("encodes"), bytes);
    }

    #[test]
    fn unknown_extended_wire_stops_the_sequence() {
        // field 0 wire 31 (tag 0x1f)
        let err = parse_fields(&Bytes::from_static(&[0x1f, 0x00, 0x0f])).expect_err("unknown wire");
        assert_eq!(
            err,
            FieldsError::UnknownWire {
                offset: 0,
                field: 0,
                wire: 31
            }
        );
    }

    #[test]
    fn end_marker_checks() {
        assert_eq!(
            parse_fields(&Bytes::from_static(&[0x03, 0x05])),
            Err(FieldsError::MissingEndMarker)
        );
        assert_eq!(
            parse_fields(&Bytes::from_static(&[0x0f, 0x00])),
            Err(FieldsError::BytesAfterEndMarker {
                offset: 0,
                extra: 1
            })
        );
        assert_eq!(
            parse_fields(&Bytes::from_static(&[0x4f])),
            Err(FieldsError::NonCanonicalEnd { offset: 0 })
        );
        assert_eq!(parse_fields(&Bytes::from_static(&[0x0f])), Ok(vec![]));
    }

    #[test]
    fn split_reports_and_continues() {
        let mut payload = Vec::new();
        payload.extend(hex("05 00 00 00 15 61 fd 01 0f").iter()); // WORLD_READY
        payload.extend(hex("05 00 00 00 15 61 fd 01 00").iter()); // no end marker
        payload.extend(hex("05 00 00 00 1a 83 25 08 0f").iter()); // WORLD_HANDSHAKE_DONE
        payload.extend([1, 2, 3]); // trailing
        let items: Vec<Split> = split_messages(payload).collect();
        assert_eq!(items.len(), 4);
        assert!(items[0].message.is_ok());
        assert!(matches!(
            items[1].message,
            Err(Anomaly::Body {
                offset: 9,
                type_id: 0x01FD_6115,
                error: FieldsError::MissingEndMarker
            })
        ));
        assert_eq!(
            items[2].message.as_ref().map(|m| m.type_id),
            Ok(0x0825_831A)
        );
        assert_eq!(
            items[3].message,
            Err(Anomaly::Trailing { offset: 27, len: 3 })
        );
    }

    #[test]
    fn split_stops_on_overrun_and_zero_total() {
        let items: Vec<Split> = split_messages(hex("09 00 00 00 15 61 fd 01 0f")).collect();
        assert_eq!(
            items.iter().map(|i| i.message.clone()).collect::<Vec<_>>(),
            vec![Err(Anomaly::Overrun {
                offset: 0,
                total: 9,
                available: 5
            })]
        );
        let items: Vec<Split> = split_messages(hex("00 00 00 00 15 61 fd 01 0f 0f")).collect();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].message, Err(Anomaly::ZeroTotal { offset: 0 }));
        let items: Vec<Split> =
            split_messages(hex("02 00 00 00 aa bb 05 00 00 00 15 61 fd 01 0f")).collect();
        assert_eq!(
            items[0].message,
            Err(Anomaly::TooShort {
                offset: 0,
                total: 2
            })
        );
        assert!(items[1].message.is_ok());
    }

    #[test]
    fn debug_hides_values() {
        let msg = RawMessage {
            type_id: 0x06BC_3345,
            fields: vec![
                RawField::text(0, "secret ticket"),
                RawField::uint(2, 12_345_678),
            ],
        };
        let debug = format!("{msg:?}");
        assert!(!debug.contains("secret"), "{debug}");
        assert!(!debug.contains("12345678"), "{debug}");
        assert!(debug.contains("0x06BC3345"));
        // The payload walker holds the whole payload; its Debug shows sizes only.
        let mut split = split_messages(msg.encode().expect("encodes"));
        let debug = format!("{split:?}");
        assert!(
            !debug.contains("secret") && debug.contains("len"),
            "{debug}"
        );
        let item = split.next().expect("one message");
        assert!(!format!("{item:?}").contains("secret"));
    }

    #[test]
    fn value_rule() {
        assert_eq!(RawValue::from_int(0), Some(RawValue::Zero));
        assert_eq!(RawValue::from_int(1), Some(RawValue::One));
        assert_eq!(RawValue::from_int(-5), Some(RawValue::Zigzag(-5)));
        assert_eq!(RawValue::from_int(2), Some(RawValue::Varint(2)));
        assert_eq!(RawValue::from_int(i128::from(u64::MAX) + 1), None);
        assert_eq!(
            RawValue::forced(1, ForceWire::Varint),
            Some(RawValue::Varint(1))
        );
        assert_eq!(
            RawValue::forced(-1, ForceWire::Varint),
            Some(RawValue::Varint(u64::MAX))
        );
        assert_eq!(
            RawValue::forced(3, ForceWire::Zigzag),
            Some(RawValue::Zigzag(3))
        );
        assert!(ExtWire::new(15).is_none());
        assert!(ExtWire::new(6).is_none());
        assert!(ExtWire::new(4).is_some());
        assert!(ExtWire::new(23).is_some());
        // Extended wires without a known payload shape are not built, since parsing stops at them.
        assert!(ExtWire::new(7).is_none());
        assert!(ExtWire::new(63).is_none());
        assert!(ExtWire::new(71).is_none());
    }
}
