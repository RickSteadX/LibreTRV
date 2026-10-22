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
//! The wires and their values ([`RawValue`]; docs/research/s1-gameplay-messages.md section 8 for 5, 23 and
//! 31, OBSERVED in S1; docs/research/protocol-map/encoding.md section 2 for 4, 5 and 6, FACT from the
//! exe's readers and writers):
//!
//! - 0 and 1: no payload, the values 0 and 1; 2: a zigzag varint; 3: an unsigned varint;
//! - 4: exactly one byte, a Byte other than 0 and 1 ([`RawValue::Byte`]);
//! - 5: exactly eight bytes, a little-endian double, kept as its bits ([`F64Bits`]); a Float's four bytes
//!   under a [`Hint::Float`] ([`F32Bits`]);
//! - 6: a varint length and that many bytes (strings, opaque bytes, blobs, nested field sequences); a
//!   Result's zigzag code, varint length and text under a [`Hint::Result`] ([`ResultValue`]);
//! - 23 (extended form): an embedded typed message, a varint type id and then that type's fields, closed by
//!   their own `0x0F`, with no length prefix ([`RawValue::Struct`]);
//! - 31 (extended form): a list, a varint count and then exactly that many tagged values, each with field
//!   number 0, with no terminator ([`RawValue::List`]).
//!
//! The other extended wires (7, 39, 47, 55, 63) have no known payload: parsing stops there with
//! [`FieldsError::UnknownWire`], since a wrong guess would desynchronize the rest of the sequence.
//!
//! Wires 5 and 6 do not tell a Float from a Double, or a Result from bytes: only the schema does. The
//! `_hinted` parsers ([`split_messages_hinted`], [`parse_fields_hinted`], [`scan_fields_hinted`] and
//! [`RawMessage::parse_hinted`], each with a `_with` variant, and
//! [`crate::FieldBudget::parse_nested_hinted`] and [`crate::FieldBudget::scan_nested_hinted`]) ask a
//! [`WireHints`] about the fields of each type they read; the others parse as under [`NoHints`]. Parsed
//! under the hints of the schema it was written with, a well-formed message re-encodes byte for byte.
//!
//! The contents of structs and lists are parsed with the sequence that holds them. Every parser counts a
//! sequence's field slots (its fields, those of its structs and the items of its lists, at every level)
//! before it allocates them, and allocates exactly that many. Structs and lists nest at most
//! [`MAX_INLINE_DEPTH`] levels inside one sequence, whatever the limits, so that no walk over a parsed value
//! recurses without bound. The `_with` variants ([`split_messages_with`], [`parse_fields_with`],
//! [`scan_fields_with`], [`RawMessage::parse_with`]) also enforce [`ParseLimits`] (see `crate::limits`);
//! the others parse without limits.
//!
//! [`fmt::Debug`] of these types never prints field values (a raw message may hold a ticket or an account
//! id and has no schema to tell): it shows field numbers, wires and sizes only. Use `crate::decode` with a
//! schema to see values, with sensitive ones redacted.

use std::fmt;
use std::ops::Range;

use bytes::Bytes;
use trove_schema::ForceWire;

use crate::limits::{MAX_INLINE_DEPTH, ParseLimits, field_vec, value_vec};
use crate::wire::{self, Reader, WireError, put_varint, wires};

/// A wire-5 double, kept as its bits: equality, hashing and re-encoding are exact for every value,
/// negative zero and NaN payloads included.
///
/// [`fmt::Debug`] prints the number; [`RawValue`]'s own `Debug` never does.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct F64Bits(u64);

impl F64Bits {
    /// The double with these bits.
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    /// The bits of `value`.
    pub fn from_f64(value: f64) -> Self {
        Self(value.to_bits())
    }

    /// The bits.
    pub const fn to_bits(self) -> u64 {
        self.0
    }

    /// The number.
    pub fn to_f64(self) -> f64 {
        f64::from_bits(self.0)
    }
}

impl From<f64> for F64Bits {
    fn from(value: f64) -> Self {
        Self::from_f64(value)
    }
}

impl fmt::Debug for F64Bits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_f64())
    }
}

/// A four-byte wire-5 float, kept as its bits: equality, hashing and re-encoding are exact for every
/// value, negative zero and NaN payloads included. Only a [`Hint::Float`] makes a parse read one.
///
/// [`fmt::Debug`] prints the number; [`RawValue`]'s own `Debug` never does.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct F32Bits(u32);

impl F32Bits {
    /// The float with these bits.
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// The bits of `value`.
    pub fn from_f32(value: f32) -> Self {
        Self(value.to_bits())
    }

    /// The bits.
    pub const fn to_bits(self) -> u32 {
        self.0
    }

    /// The number.
    pub fn to_f32(self) -> f32 {
        f32::from_bits(self.0)
    }
}

impl From<f32> for F32Bits {
    fn from(value: f32) -> Self {
        Self::from_f32(value)
    }
}

impl fmt::Debug for F32Bits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_f32())
    }
}

/// A Result field's value: a code and a text. On the wire (6, under a [`Hint::Result`]): the code as a
/// zigzag varint, then the text's length as a varint and the text, with no length in front of the whole
/// (FACT, `FUN_1409fa050`, docs/research/protocol-map/encoding.md section 2).
///
/// [`fmt::Debug`] shows the code and the text's size, never the text.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct ResultValue {
    /// The code.
    pub code: i64,
    /// The text as it travelled, not checked to be UTF-8.
    pub text: Bytes,
}

impl fmt::Debug for ResultValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResultValue")
            .field("code", &self.code)
            .field("text", &format_args!("<{} bytes>", self.text.len()))
            .finish()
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
    /// Wire 4: one byte.
    Byte(u8),
    /// Wire 5 under a [`Hint::Float`]: four bytes, a little-endian IEEE-754 float.
    F32(F32Bits),
    /// Wire 5: eight bytes, a little-endian IEEE-754 double.
    F64(F64Bits),
    /// Wire 6: a varint length and the bytes (string, opaque bytes, blob or nested field sequence).
    Bytes(Bytes),
    /// Wire 6 under a [`Hint::Result`]: a zigzag code, then a varint length and the text. Boxed, so that
    /// a field slot stays the size the parse limits assume (see `crate::limits`).
    Result(Box<ResultValue>),
    /// Wire 23: an embedded typed message, its type id and fields. On the wire: the type id as a varint,
    /// the fields, then their own `0x0F`.
    Struct(RawMessage),
    /// Wire 31: a list of values. On the wire: the count as a varint, then each value tagged with field
    /// number 0, with no terminator.
    List(Vec<RawValue>),
}

impl RawValue {
    /// The wire this value travels as.
    pub fn wire(&self) -> u8 {
        match self {
            Self::Zero => wires::ZERO,
            Self::One => wires::ONE,
            Self::Zigzag(_) => wires::ZIGZAG,
            Self::Varint(_) => wires::VARINT,
            Self::Byte(_) => wires::BYTE,
            Self::F32(_) | Self::F64(_) => wires::F64,
            Self::Bytes(_) | Self::Result(_) => wires::BYTES,
            Self::Struct(_) => wires::STRUCT,
            Self::List(_) => wires::LIST,
        }
    }

    /// The integer value of wires 0 to 3 (`None` for the others, a wire-4 byte included).
    pub fn as_int(&self) -> Option<i128> {
        match self {
            Self::Zero => Some(0),
            Self::One => Some(1),
            Self::Zigzag(v) => Some(i128::from(*v)),
            Self::Varint(v) => Some(i128::from(*v)),
            Self::Byte(_)
            | Self::F32(_)
            | Self::F64(_)
            | Self::Bytes(_)
            | Self::Result(_)
            | Self::Struct(_)
            | Self::List(_) => None,
        }
    }

    /// The byte of a wire-4 value.
    pub fn as_byte(&self) -> Option<u8> {
        match self {
            Self::Byte(v) => Some(*v),
            _ => None,
        }
    }

    /// The number of a four-byte wire-5 value.
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::F32(v) => Some(v.to_f32()),
            _ => None,
        }
    }

    /// The code and text of a wire-6 Result.
    pub fn as_result(&self) -> Option<&ResultValue> {
        match self {
            Self::Result(r) => Some(r),
            _ => None,
        }
    }

    /// The bytes of a wire-6 value.
    pub fn as_bytes(&self) -> Option<&Bytes> {
        match self {
            Self::Bytes(b) => Some(b),
            _ => None,
        }
    }

    /// The number of a wire-5 value.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::F64(v) => Some(v.to_f64()),
            _ => None,
        }
    }

    /// The embedded message of a wire-23 value.
    pub fn as_struct(&self) -> Option<&RawMessage> {
        match self {
            Self::Struct(m) => Some(m),
            _ => None,
        }
    }

    /// The items of a wire-31 value.
    pub fn as_list(&self) -> Option<&[RawValue]> {
        match self {
            Self::List(items) => Some(items),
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
            Self::Byte(_) => 1,
            Self::F32(_) => 4,
            Self::F64(_) => 8,
            Self::Bytes(b) => wire::varint_len(b.len() as u64) + b.len(),
            Self::Result(r) => {
                wire::varint_len(wire::zigzag_encode(r.code))
                    + wire::varint_len(r.text.len() as u64)
                    + r.text.len()
            }
            Self::Struct(m) => {
                wire::varint_len(u64::from(m.type_id))
                    + m.fields.iter().map(RawField::encoded_len).sum::<usize>()
                    + 1
            }
            // An item's tag (field 0) is one byte for every wire.
            Self::List(items) => {
                wire::varint_len(items.len() as u64)
                    + items
                        .iter()
                        .map(|item| 1 + item.payload_len())
                        .sum::<usize>()
            }
        }
    }

    /// Field slots the value's struct or list holds: its fields or items, and theirs, at every level
    /// (0 for the other wires). A parse allocates exactly these, and they count against
    /// [`ParseLimits::max_fields`] with the sequence that holds the value.
    pub fn inner_slots(&self) -> usize {
        match self {
            Self::Struct(m) => m.slots(),
            Self::List(items) => items.iter().map(|item| 1 + item.inner_slots()).sum(),
            _ => 0,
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
            Self::Byte(_) => f.write_str("Byte(..)"),
            Self::F32(_) => f.write_str("F32(..)"),
            Self::F64(_) => f.write_str("F64(..)"),
            Self::Bytes(b) => write!(f, "Bytes(<{} bytes>)", b.len()),
            Self::Result(r) => write!(f, "Result(.., <{} bytes>)", r.text.len()),
            Self::Struct(m) => write!(f, "Struct({m:?})"),
            Self::List(items) => f.debug_tuple("List").field(items).finish(),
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

    /// A wire-5 field.
    pub fn f64(num: u32, value: f64) -> Self {
        Self::new(num, RawValue::F64(F64Bits::from_f64(value)))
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

    /// A wire-23 field: an embedded typed message.
    pub fn embedded(num: u32, message: RawMessage) -> Self {
        Self::new(num, RawValue::Struct(message))
    }

    /// A wire-31 field: a list.
    pub fn list(num: u32, items: Vec<RawValue>) -> Self {
        Self::new(num, RawValue::List(items))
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

    /// Field slots the field takes: one, plus those of its struct or list ([`RawValue::inner_slots`]).
    pub fn slots(&self) -> usize {
        1 + self.value.inner_slots()
    }
}

impl fmt::Debug for RawField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{} w{} {:?}", self.num, self.wire, self.value)
    }
}

/// A whole message: type id and fields in wire order. Also the value of a wire-23 struct, which carries a
/// type id from the same registry.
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

/// What the schema says about a field whose wire alone does not tell its payload (FACT,
/// docs/research/protocol-map/encoding.md section 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hint {
    /// A Float: its wire 5 carries four bytes, not a double's eight ([`RawValue::F32`]).
    Float,
    /// A Result: its wire 6 carries a zigzag code, then a varint length and the text, with no length in
    /// front of the whole ([`RawValue::Result`]).
    Result,
}

/// The schema's answer to a hinted parse: which fields are Floats and which are Results.
///
/// A parse asks about the fields of the sequence it reads under that sequence's type id, and about the
/// fields of an embedded struct (wire 23) under the struct's own. The items of a list (wire 31) take the
/// hint of the list's field, and so do those of a list inside it. A hint changes how a wire-5 or wire-6
/// value is read and nothing else: a Float field on wire 0 or 1 is still [`RawValue::Zero`] or
/// [`RawValue::One`].
pub trait WireHints {
    /// The hint for field `field` of messages and structs of type `type_id`, if there is one.
    fn kind(&self, type_id: u32, field: u32) -> Option<Hint>;
}

impl<T: WireHints + ?Sized> WireHints for &T {
    fn kind(&self, type_id: u32, field: u32) -> Option<Hint> {
        (**self).kind(type_id, field)
    }
}

/// No hints: every wire 5 is a double, every wire 6 a length and bytes. The parsers without `_hinted` in
/// their name parse as under these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct NoHints;

impl WireHints for NoHints {
    fn kind(&self, _type_id: u32, _field: u32) -> Option<Hint> {
        None
    }
}

/// Why a field sequence does not parse. Offsets are relative to the start of the sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FieldsError {
    /// A value is truncated or malformed.
    #[error(transparent)]
    Wire(#[from] WireError),
    /// The sequence, or a struct in it, ran out without an end marker.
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
    /// The sequence or a struct ends with a wire-15 tag other than the single byte `0x0F` (P1 would accept
    /// it).
    #[error("non-canonical end tag at offset {offset}")]
    NonCanonicalEnd {
        /// Offset of the tag.
        offset: usize,
    },
    /// A wire whose payload shape is unknown (the extended wires other than 15, 23 and 31); parsing stops
    /// because a wrong guess would desynchronize the rest.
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
    /// The type id of a struct (wire 23) does not fit 32 bits.
    #[error("struct type id at offset {offset} does not fit 32 bits")]
    StructTypeTooLarge {
        /// Offset of the type id.
        offset: usize,
    },
    /// A list (wire 31) counts more items than bytes are left; every item takes at least one.
    #[error("list count at offset {offset} exceeds the {available} byte(s) left")]
    ListOverrun {
        /// Offset of the count.
        offset: usize,
        /// The count read (input data: the message leaves it out).
        count: u64,
        /// Bytes left after the count.
        available: usize,
    },
    /// A list item tagged with a field number other than 0.
    #[error("list item at offset {offset} has field number {field}, not 0")]
    ListItemField {
        /// Offset of the item's tag.
        offset: usize,
        /// Its field number.
        field: u64,
    },
    /// An end marker (wire 15) where a list item belongs.
    #[error("end marker at offset {offset} where a list item belongs")]
    EndInList {
        /// Offset of the tag.
        offset: usize,
    },
    /// The sequence would take the message past [`ParseLimits::max_fields`]; nothing beyond the
    /// limit is allocated.
    #[error("more fields than the parse limit of {limit} per message")]
    TooManyFields {
        /// The limit: field slots per message, nested sequences, structs and lists included.
        limit: usize,
    },
    /// The sequence, or a struct or list in it, lies deeper than [`ParseLimits::max_depth`] below the
    /// message body; it is not parsed.
    #[error("nested deeper than the parse limit of {limit} level(s)")]
    TooDeep {
        /// The limit: nested levels below the message body.
        limit: usize,
    },
    /// Structs and lists nest more than [`MAX_INLINE_DEPTH`] levels inside one field sequence, a bound
    /// that holds whatever the limits.
    #[error("structs and lists nest more than {limit} level(s) deep inside one field sequence")]
    InlineTooDeep {
        /// The bound, [`MAX_INLINE_DEPTH`].
        limit: usize,
    },
}

impl FieldsError {
    /// Whether a parse limit stopped the sequence ([`FieldsError::TooManyFields`],
    /// [`FieldsError::TooDeep`], [`FieldsError::InlineTooDeep`]): its bytes would parse, so it may hold
    /// values a parse would have found.
    pub(crate) fn is_limit(&self) -> bool {
        matches!(
            self,
            Self::TooManyFields { .. } | Self::TooDeep { .. } | Self::InlineTooDeep { .. }
        )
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

/// What one parse of a field sequence may take: field slots, and levels of structs and lists below it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Caps {
    /// Field slots the parse may count, at every level.
    slots: usize,
    /// The limit [`FieldsError::TooManyFields`] names.
    slot_limit: usize,
    /// Levels of structs and lists below the sequence that [`ParseLimits::max_depth`] allows.
    depth_room: usize,
    /// The limit [`FieldsError::TooDeep`] names.
    depth_limit: usize,
}

impl Caps {
    /// No bound beyond [`MAX_INLINE_DEPTH`].
    pub(crate) const UNLIMITED: Self = Self {
        slots: usize::MAX,
        slot_limit: usize::MAX,
        depth_room: usize::MAX,
        depth_limit: usize::MAX,
    };

    /// A sequence at nesting level `level` under `limits` (the message body is level 0), with `slots`
    /// field slots left.
    pub(crate) fn at(level: usize, slots: usize, limits: ParseLimits) -> Self {
        Self {
            slots,
            slot_limit: limits.max_fields,
            depth_room: limits.max_depth.saturating_sub(level),
            depth_limit: limits.max_depth,
        }
    }
}

/// Where a walk reads: the hints it asks, and the type whose fields it reads (the sequence's own, or the
/// innermost struct's).
#[derive(Clone, Copy)]
pub(crate) struct Ctx<'h> {
    hints: &'h dyn WireHints,
    type_id: u32,
}

impl Ctx<'static> {
    /// A walk without hints, as the parsers without `_hinted` in their name walk.
    pub(crate) const UNHINTED: Self = Self {
        hints: &NoHints,
        type_id: 0,
    };
}

impl<'h> Ctx<'h> {
    /// A walk over the fields of `type_id`, asking `hints`.
    pub(crate) fn new(hints: &'h dyn WireHints, type_id: u32) -> Self {
        Self { hints, type_id }
    }

    /// The fields of a struct of `type_id`, under the same hints.
    fn within(self, type_id: u32) -> Self {
        Self { type_id, ..self }
    }

    /// The hint for field `num`, asked only for the wires a hint can change: 5, 6, and 31 (whose items
    /// take the list field's hint).
    fn hint(self, num: u32, wire: u8) -> Option<Hint> {
        match wire {
            wires::F64 | wires::BYTES | wires::LIST => self.hints.kind(self.type_id, num),
            _ => None,
        }
    }
}

/// The state of one walk over a field sequence: slots counted, and the struct or list level reached.
struct Walk {
    caps: Caps,
    /// Slots counted so far, at every level.
    used: usize,
    /// Levels of structs and lists entered: 0 for the sequence's own fields.
    level: usize,
}

impl Walk {
    fn new(caps: Caps) -> Self {
        Self {
            caps,
            used: 0,
            level: 0,
        }
    }

    /// Counts one slot (a field or a list item, read whole).
    fn count(&mut self) -> Result<(), FieldsError> {
        if self.used >= self.caps.slots {
            return Err(FieldsError::TooManyFields {
                limit: self.caps.slot_limit,
            });
        }
        self.used += 1;
        Ok(())
    }

    /// Enters the contents of a struct or list.
    fn enter(&mut self) -> Result<(), FieldsError> {
        if self.level >= self.caps.depth_room {
            return Err(FieldsError::TooDeep {
                limit: self.caps.depth_limit,
            });
        }
        if self.level >= MAX_INLINE_DEPTH {
            return Err(FieldsError::InlineTooDeep {
                limit: MAX_INLINE_DEPTH,
            });
        }
        self.level += 1;
        Ok(())
    }

    fn leave(&mut self) {
        self.level = self.level.saturating_sub(1);
    }
}

/// A field value located in its sequence. Wire-6 bytes, a Result's text and the contents of structs and
/// lists are ranges, so that counting fields needs neither an allocation nor a reference count.
enum Located {
    Zero,
    One,
    Zigzag(i64),
    Varint(u64),
    Byte(u8),
    F32(F32Bits),
    F64(F64Bits),
    Bytes(Range<usize>),
    /// The code and the range of the text.
    Result {
        code: i64,
        text: Range<usize>,
    },
    /// The type id, the range of the fields with their end marker, and how many fields there are.
    Struct {
        type_id: u32,
        contents: Range<usize>,
        fields: usize,
    },
    /// The range of the items, how many there are, and the hint they take (the list field's).
    List {
        contents: Range<usize>,
        items: usize,
        hint: Option<Hint>,
    },
}

impl Located {
    /// The value, with the contents of a struct or list in exactly as many slots as it holds, read under
    /// the hints the counting walk used.
    fn into_value(self, sequence: &Bytes, ctx: Ctx<'_>) -> RawValue {
        match self {
            Self::Zero => RawValue::Zero,
            Self::One => RawValue::One,
            Self::Zigzag(v) => RawValue::Zigzag(v),
            Self::Varint(v) => RawValue::Varint(v),
            Self::Byte(v) => RawValue::Byte(v),
            Self::F32(v) => RawValue::F32(v),
            Self::F64(v) => RawValue::F64(v),
            Self::Bytes(range) => RawValue::Bytes(sequence.slice(range)),
            Self::Result { code, text } => RawValue::Result(Box::new(ResultValue {
                code,
                text: sequence.slice(text),
            })),
            Self::Struct {
                type_id,
                contents,
                fields,
            } => RawValue::Struct(RawMessage {
                type_id,
                fields: collect_fields(&sequence.slice(contents), fields, ctx.within(type_id)).0,
            }),
            Self::List {
                contents,
                items,
                hint,
            } => RawValue::List(collect_items(&sequence.slice(contents), items, ctx, hint)),
        }
    }
}

/// One step of a walk over a field sequence.
enum Step {
    /// A whole field, the contents of its struct or list included.
    Field { num: u32, wire: u8, value: Located },
    /// The canonical end marker: the sequence's last byte, or the end of a struct.
    End,
    /// What stops the walk.
    Error(FieldsError),
}

/// Reads the next field of a sequence, or of a struct (`in_struct`), whose end marker need not be the last
/// byte, as `ctx`'s type lays it out. Never panics.
fn step(reader: &mut Reader<'_>, walk: &mut Walk, ctx: Ctx<'_>, in_struct: bool) -> Step {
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
        if extra != 0 && !in_struct {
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
    let hint = ctx.hint(num, tag.wire);
    match read_value(reader, walk, ctx, hint, tag.wire, tag_offset, tag.field) {
        Ok(value) => Step::Field {
            num,
            wire: tag.wire,
            value,
        },
        Err(err) => Step::Error(err),
    }
}

/// Reads the payload of a value of `wire` under `hint`, whose tag (for field `field`) starts at
/// `tag_offset`. The contents of a struct or list are read whole and their slots counted.
fn read_value(
    reader: &mut Reader<'_>,
    walk: &mut Walk,
    ctx: Ctx<'_>,
    hint: Option<Hint>,
    wire: u8,
    tag_offset: usize,
    field: u64,
) -> Result<Located, FieldsError> {
    Ok(match wire {
        wires::ZERO => Located::Zero,
        wires::ONE => Located::One,
        wires::ZIGZAG => Located::Zigzag(reader.read_zigzag()?),
        wires::VARINT => Located::Varint(reader.read_varint()?),
        wires::BYTE => Located::Byte(reader.read_u8()?),
        wires::F64 if hint == Some(Hint::Float) => {
            Located::F32(F32Bits::from_bits(reader.read_u32_le()?))
        }
        wires::F64 => Located::F64(F64Bits::from_bits(reader.read_u64_le()?)),
        wires::BYTES if hint == Some(Hint::Result) => {
            let code = reader.read_zigzag()?;
            let text = reader.read_length_delimited()?;
            Located::Result { code, text }
        }
        wires::BYTES => Located::Bytes(reader.read_length_delimited()?),
        wires::STRUCT => read_struct(reader, walk, ctx)?,
        wires::LIST => read_list(reader, walk, ctx, hint)?,
        other => {
            return Err(FieldsError::UnknownWire {
                offset: tag_offset,
                field,
                wire: other,
            });
        }
    })
}

/// A struct's type id, then its fields up to their own end marker, as that type lays them out.
fn read_struct(
    reader: &mut Reader<'_>,
    walk: &mut Walk,
    ctx: Ctx<'_>,
) -> Result<Located, FieldsError> {
    let id_offset = reader.position();
    let type_id = u32::try_from(reader.read_varint()?)
        .map_err(|_| FieldsError::StructTypeTooLarge { offset: id_offset })?;
    let inner = ctx.within(type_id);
    walk.enter()?;
    let start = reader.position();
    let mut fields = 0;
    loop {
        match step(reader, walk, inner, true) {
            Step::Field { .. } => {
                walk.count()?;
                fields += 1;
            }
            Step::End => break,
            Step::Error(err) => return Err(err),
        }
    }
    walk.leave();
    Ok(Located::Struct {
        type_id,
        contents: start..reader.position(),
        fields,
    })
}

/// A list's count, then exactly that many values tagged with field 0, each read under `hint`, the list
/// field's.
fn read_list(
    reader: &mut Reader<'_>,
    walk: &mut Walk,
    ctx: Ctx<'_>,
    hint: Option<Hint>,
) -> Result<Located, FieldsError> {
    let count_offset = reader.position();
    let count = reader.read_varint()?;
    let available = reader.remaining();
    // Every item takes at least its one-byte tag, so a larger count cannot be right.
    let items = usize::try_from(count)
        .ok()
        .filter(|items| *items <= available)
        .ok_or(FieldsError::ListOverrun {
            offset: count_offset,
            count,
            available,
        })?;
    walk.enter()?;
    let start = reader.position();
    for _ in 0..items {
        let item_offset = reader.position();
        let tag = reader.read_tag()?;
        if tag.is_end() {
            return Err(FieldsError::EndInList {
                offset: item_offset,
            });
        }
        if tag.field != 0 {
            return Err(FieldsError::ListItemField {
                offset: item_offset,
                field: tag.field,
            });
        }
        read_value(reader, walk, ctx, hint, tag.wire, item_offset, 0)?;
        walk.count()?;
    }
    walk.leave();
    Ok(Located::List {
        contents: start..reader.position(),
        items,
        hint,
    })
}

/// What a counting walk found: the whole top-level fields before the end (within the caps), the slots
/// they hold, and how it ended.
struct Count {
    fields: usize,
    slots: usize,
    outcome: Result<(), FieldsError>,
}

/// Counts the fields and slots of a sequence without allocating. A slot beyond the caps stops the count
/// with [`FieldsError::TooManyFields`], a struct or list beyond them with [`FieldsError::TooDeep`] or
/// [`FieldsError::InlineTooDeep`].
fn count_fields(bytes: &[u8], caps: Caps, ctx: Ctx<'_>) -> Count {
    let mut reader = Reader::new(bytes);
    let mut walk = Walk::new(caps);
    let mut fields = 0usize;
    loop {
        let before = walk.used;
        let outcome = match step(&mut reader, &mut walk, ctx, false) {
            Step::Field { .. } => walk.count().map(|()| true),
            Step::End => Ok(false),
            Step::Error(error) => Err(error),
        };
        match outcome {
            Ok(true) => fields += 1,
            Ok(false) => {
                return Count {
                    fields,
                    slots: walk.used,
                    outcome: Ok(()),
                };
            }
            Err(error) => {
                return Count {
                    fields,
                    slots: before,
                    outcome: Err(error),
                };
            }
        }
    }
}

/// Whether `bytes` are a whole field sequence with at least one field, every top-level field passing
/// `accept(number, wire)`; checked without allocating, and without hints.
pub(crate) fn is_sequence_where(bytes: &[u8], mut accept: impl FnMut(u32, u8) -> bool) -> bool {
    let mut reader = Reader::new(bytes);
    let mut walk = Walk::new(Caps::UNLIMITED);
    let mut any = false;
    loop {
        match step(&mut reader, &mut walk, Ctx::UNHINTED, false) {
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

/// The first `count` fields of a sequence (which a counting walk saw, with the same `ctx`), in exactly
/// `count` slots, and the offset after them.
fn collect_fields(bytes: &Bytes, count: usize, ctx: Ctx<'_>) -> (Vec<RawField>, usize) {
    let mut fields = field_vec(count);
    let mut reader = Reader::new(bytes);
    // The counting walk checked the caps on these very bytes.
    let mut walk = Walk::new(Caps::UNLIMITED);
    while fields.len() < count {
        let Step::Field { num, wire, value } = step(&mut reader, &mut walk, ctx, false) else {
            break;
        };
        fields.push(RawField {
            num,
            wire,
            value: value.into_value(bytes, ctx),
        });
    }
    (fields, reader.position())
}

/// The `count` items of a list whose contents a counting walk saw, in exactly `count` slots, each read
/// under `hint` as the counting walk read it.
fn collect_items(bytes: &Bytes, count: usize, ctx: Ctx<'_>, hint: Option<Hint>) -> Vec<RawValue> {
    let mut items = value_vec(count);
    let mut reader = Reader::new(bytes);
    let mut walk = Walk::new(Caps::UNLIMITED);
    while items.len() < count {
        let Ok(tag) = reader.read_tag() else {
            break;
        };
        let Ok(value) = read_value(&mut reader, &mut walk, ctx, hint, tag.wire, 0, 0) else {
            break;
        };
        items.push(value.into_value(bytes, ctx));
    }
    items
}

/// [`scan_fields`] within `caps`, as `ctx`'s type lays it out: the fields that parse and fit, and the slots
/// they hold.
pub(crate) fn scan_fields_capped(bytes: &Bytes, caps: Caps, ctx: Ctx<'_>) -> (FieldScan, usize) {
    let count = count_fields(bytes, caps, ctx);
    let (fields, consumed) = collect_fields(bytes, count.fields, ctx);
    (
        FieldScan {
            fields,
            consumed,
            outcome: count.outcome,
        },
        count.slots,
    )
}

/// [`parse_fields`] within `caps`, as `ctx`'s type lays it out, with the slots the fields hold. Nothing is
/// allocated unless the whole sequence parses.
pub(crate) fn parse_fields_capped(
    bytes: &Bytes,
    caps: Caps,
    ctx: Ctx<'_>,
) -> Result<(Vec<RawField>, usize), FieldsError> {
    let count = count_fields(bytes, caps, ctx);
    count.outcome?;
    Ok((collect_fields(bytes, count.fields, ctx).0, count.slots))
}

/// Scans a field sequence, keeping every field parsed before an error. Never panics.
pub fn scan_fields(bytes: &Bytes) -> FieldScan {
    scan_fields_with(bytes, ParseLimits::UNLIMITED)
}

/// [`scan_fields`] keeping at most [`ParseLimits::max_fields`] field slots, the contents of structs and
/// lists included; a field beyond them ends the scan with [`FieldsError::TooManyFields`], and `consumed` is
/// where it starts. The sequence counts as level 0: its structs and lists may nest down to
/// [`ParseLimits::max_depth`]. [`ParseLimits::max_messages`] does not apply (see [`crate::FieldBudget`] for
/// nested sequences).
pub fn scan_fields_with(bytes: &Bytes, limits: ParseLimits) -> FieldScan {
    scan_fields_capped(bytes, Caps::at(0, limits.max_fields, limits), Ctx::UNHINTED).0
}

/// [`scan_fields`] for a sequence laid out as type `type_id`, asking `hints` which of its fields, and of
/// its structs', are Floats and Results.
pub fn scan_fields_hinted(bytes: &Bytes, type_id: u32, hints: &dyn WireHints) -> FieldScan {
    scan_fields_hinted_with(bytes, type_id, hints, ParseLimits::UNLIMITED)
}

/// [`scan_fields_hinted`] within `limits`, as [`scan_fields_with`].
pub fn scan_fields_hinted_with(
    bytes: &Bytes,
    type_id: u32,
    hints: &dyn WireHints,
    limits: ParseLimits,
) -> FieldScan {
    let caps = Caps::at(0, limits.max_fields, limits);
    scan_fields_capped(bytes, caps, Ctx::new(hints, type_id)).0
}

/// Parses a nested field sequence that must end with `0x0F` as its last byte.
pub fn parse_fields(bytes: &Bytes) -> Result<Vec<RawField>, FieldsError> {
    parse_fields_with(bytes, ParseLimits::UNLIMITED)
}

/// [`parse_fields`] refusing a sequence of more than [`ParseLimits::max_fields`] field slots with
/// [`FieldsError::TooManyFields`], and structs or lists below [`ParseLimits::max_depth`] with
/// [`FieldsError::TooDeep`], before anything is allocated. The sequence counts as level 0;
/// [`ParseLimits::max_messages`] does not apply (see [`crate::FieldBudget`] for nested sequences).
pub fn parse_fields_with(bytes: &Bytes, limits: ParseLimits) -> Result<Vec<RawField>, FieldsError> {
    let caps = Caps::at(0, limits.max_fields, limits);
    parse_fields_capped(bytes, caps, Ctx::UNHINTED).map(|(fields, _)| fields)
}

/// [`parse_fields`] for a sequence laid out as type `type_id`, asking `hints` which of its fields, and of
/// its structs', are Floats and Results.
pub fn parse_fields_hinted(
    bytes: &Bytes,
    type_id: u32,
    hints: &dyn WireHints,
) -> Result<Vec<RawField>, FieldsError> {
    parse_fields_hinted_with(bytes, type_id, hints, ParseLimits::UNLIMITED)
}

/// [`parse_fields_hinted`] within `limits`, as [`parse_fields_with`].
pub fn parse_fields_hinted_with(
    bytes: &Bytes,
    type_id: u32,
    hints: &dyn WireHints,
    limits: ParseLimits,
) -> Result<Vec<RawField>, FieldsError> {
    let caps = Caps::at(0, limits.max_fields, limits);
    parse_fields_capped(bytes, caps, Ctx::new(hints, type_id)).map(|(fields, _)| fields)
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
        wire::put_tag(out, field.num, field.value.wire());
        put_value(out, &field.value);
    }
}

fn put_value(out: &mut Vec<u8>, value: &RawValue) {
    match value {
        RawValue::Zero | RawValue::One => {}
        RawValue::Zigzag(v) => put_varint(out, wire::zigzag_encode(*v)),
        RawValue::Varint(v) => put_varint(out, *v),
        RawValue::Byte(v) => out.push(*v),
        RawValue::F32(v) => out.extend_from_slice(&v.to_bits().to_le_bytes()),
        RawValue::F64(v) => out.extend_from_slice(&v.to_bits().to_le_bytes()),
        RawValue::Bytes(b) => {
            put_varint(out, b.len() as u64);
            out.extend_from_slice(b);
        }
        RawValue::Result(r) => {
            put_varint(out, wire::zigzag_encode(r.code));
            put_varint(out, r.text.len() as u64);
            out.extend_from_slice(&r.text);
        }
        RawValue::Struct(m) => {
            put_varint(out, u64::from(m.type_id));
            put_fields(out, &m.fields);
            out.push(wire::END_MARKER);
        }
        RawValue::List(items) => {
            put_varint(out, items.len() as u64);
            for item in items {
                wire::put_tag(out, 0, item.wire());
                put_value(out, item);
            }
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

    /// Field slots the message holds: its fields and the contents of their structs and lists, at every
    /// level ([`RawField::slots`]). Wire-6 nested sequences are bytes until parsed and count nothing here.
    pub fn slots(&self) -> usize {
        self.fields.iter().map(RawField::slots).sum()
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

    /// [`RawMessage::parse`] within [`ParseLimits::max_fields`] and, for its structs and lists,
    /// [`ParseLimits::max_depth`]: a message with more field slots is an [`Anomaly::Body`] holding
    /// [`FieldsError::TooManyFields`], one nested too deep [`FieldsError::TooDeep`], found before anything is
    /// allocated.
    pub fn parse_with(bytes: impl Into<Bytes>, limits: ParseLimits) -> Result<Self, Anomaly> {
        Self::parse_hinted_with(bytes, &NoHints, limits)
    }

    /// [`RawMessage::parse`] asking `hints` which fields of the message, and of its structs, are Floats
    /// and Results.
    pub fn parse_hinted(bytes: impl Into<Bytes>, hints: &dyn WireHints) -> Result<Self, Anomaly> {
        Self::parse_hinted_with(bytes, hints, ParseLimits::UNLIMITED)
    }

    /// [`RawMessage::parse_hinted`] within `limits`, as [`RawMessage::parse_with`].
    pub fn parse_hinted_with(
        bytes: impl Into<Bytes>,
        hints: &dyn WireHints,
        limits: ParseLimits,
    ) -> Result<Self, Anomaly> {
        let bytes = bytes.into();
        let len = bytes.len();
        let mut split = split_messages_hinted_with(
            bytes,
            hints,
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
/// - a message with more than [`ParseLimits::max_fields`] field slots (its fields and the contents of
///   their structs and lists) is an [`Anomaly::Body`] holding [`FieldsError::TooManyFields`], found by
///   counting before anything is allocated; the walk continues after it;
/// - a struct or list nested below [`ParseLimits::max_depth`] (the body is level 0, the contents of a
///   top-level struct level 1) makes its message an [`Anomaly::Body`] holding [`FieldsError::TooDeep`];
/// - after [`ParseLimits::max_messages`] items (messages and anomalies alike), the rest of the payload is
///   one [`Anomaly::Trailing`] that ends the walk, without being split
///   ([`SplitMessages::stopped_at_limit`] is then true).
///
/// Wire-6 nested sequences stay bytes: splitting parses message bodies only.
pub fn split_messages_with(payload: impl Into<Bytes>, limits: ParseLimits) -> SplitMessages {
    split_messages_hinted_with(payload, NoHints, limits)
}

/// [`split_messages`] asking `hints` which fields of each message, under its type id, and of its structs
/// are Floats and Results.
pub fn split_messages_hinted<H: WireHints>(
    payload: impl Into<Bytes>,
    hints: H,
) -> SplitMessages<H> {
    split_messages_hinted_with(payload, hints, ParseLimits::UNLIMITED)
}

/// [`split_messages_hinted`] within `limits`, as [`split_messages_with`].
pub fn split_messages_hinted_with<H: WireHints>(
    payload: impl Into<Bytes>,
    hints: H,
    limits: ParseLimits,
) -> SplitMessages<H> {
    SplitMessages {
        payload: payload.into(),
        pos: 0,
        done: false,
        limits,
        items: 0,
        stopped_at_limit: false,
        hints,
    }
}

/// Iterator returned by [`split_messages`] and [`split_messages_with`], and, with the hints it asks, by
/// [`split_messages_hinted`] and [`split_messages_hinted_with`].
#[derive(Clone)]
pub struct SplitMessages<H = NoHints> {
    payload: Bytes,
    pos: usize,
    done: bool,
    limits: ParseLimits,
    items: usize,
    stopped_at_limit: bool,
    hints: H,
}

impl<H> fmt::Debug for SplitMessages<H> {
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

impl<H> SplitMessages<H> {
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

impl<H: WireHints> Iterator for SplitMessages<H> {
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
            let caps = Caps::at(0, self.limits.max_fields, self.limits);
            parse_fields_capped(&bytes.slice(8..), caps, Ctx::new(&self.hints, type_id))
                .map(|(fields, _)| RawMessage { type_id, fields })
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

impl<H: WireHints> std::iter::FusedIterator for SplitMessages<H> {}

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

    /// A message of type 0x12345678 around `body` (fields and end marker).
    fn message_bytes(body: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&0x1234_5678u32.to_le_bytes());
        bytes.extend_from_slice(body);
        bytes
    }

    #[test]
    fn wire_5_is_an_eight_byte_double() {
        // field 0 wire 5 (tag 0x05): 0.5; field 2 wire 5: a NaN with a payload, kept bit for bit.
        let nan = 0x7FF8_0000_DEAD_BEEFu64;
        let mut body = vec![0x05];
        body.extend_from_slice(&0.5f64.to_le_bytes());
        body.push(0x15);
        body.extend_from_slice(&nan.to_le_bytes());
        body.push(0x0f);
        let bytes = message_bytes(&body);
        let msg = RawMessage::parse(bytes.clone()).expect("parses");
        assert_eq!(msg.fields.len(), 2);
        assert_eq!(msg.fields[0].wire, 5);
        assert_eq!(msg.fields[0].value.as_f64(), Some(0.5));
        assert_eq!(msg.fields[1].value, RawValue::F64(F64Bits::from_bits(nan)));
        assert_eq!(msg.encode().expect("encodes"), bytes);
        assert_eq!(msg.encoded_len(), bytes.len());
        // Seven bytes are not a double.
        assert_eq!(
            parse_fields(&Bytes::from_static(&[0x05, 1, 2, 3, 4, 5, 6, 7])),
            Err(FieldsError::Wire(WireError::UnexpectedEof { offset: 1 }))
        );
        assert_eq!(RawField::f64(3, -1.25).value.as_f64(), Some(-1.25));
    }

    /// Hints from a table of (type id, field, hint).
    struct Table(&'static [(u32, u32, Hint)]);

    impl WireHints for Table {
        fn kind(&self, type_id: u32, field: u32) -> Option<Hint> {
            self.0
                .iter()
                .find(|(t, f, _)| (*t, *f) == (type_id, field))
                .map(|(_, _, hint)| *hint)
        }
    }

    #[test]
    fn wire_5_is_four_bytes_under_a_float_hint() {
        // Type 0x12345678 (as `message_bytes` frames it): field 1 a Float, 10.5 in four bytes; field 2
        // unhinted, 0.5 in eight.
        let hints = Table(&[(0x1234_5678, 1, Hint::Float)]);
        let mut body = vec![0x0d];
        body.extend_from_slice(&10.5f32.to_le_bytes());
        body.push(0x15);
        body.extend_from_slice(&0.5f64.to_le_bytes());
        body.push(0x0f);
        let bytes = message_bytes(&body);
        let msg = RawMessage::parse_hinted(bytes.clone(), &hints).expect("parses");
        let float = RawField::new(1, RawValue::F32(F32Bits::from_f32(10.5)));
        assert_eq!(msg.fields, vec![float, RawField::f64(2, 0.5)]);
        assert_eq!(msg.fields[0].wire, 5);
        assert_eq!(
            (msg.fields[0].value.as_f32(), msg.fields[0].value.as_f64()),
            (Some(10.5), None)
        );
        assert_eq!(msg.encode().expect("encodes"), bytes);
        assert_eq!(msg.encoded_len(), bytes.len());
        // Without the hint the float takes eight bytes, and the rest reads as other fields.
        let unhinted = RawMessage::parse(bytes.clone()).expect("parses, wrongly");
        assert_ne!(unhinted.fields, msg.fields);
        // The hint holds in a split payload and in a bare sequence of the type, and in no other type.
        let items: Vec<Split> = split_messages_hinted(bytes, &hints).collect();
        assert_eq!(items[0].message.as_ref(), Ok(&msg));
        let body = Bytes::from(body);
        assert_eq!(
            parse_fields_hinted(&body, 0x1234_5678, &hints),
            Ok(msg.fields.clone())
        );
        assert_eq!(
            parse_fields_hinted(&body, 0x1234_5679, &hints),
            parse_fields(&body)
        );
        // A NaN payload and negative zero keep their bits; three bytes are not a float.
        let nan = RawField::new(1, RawValue::F32(F32Bits::from_bits(0x7FC0_BEEF)));
        let zero = RawField::new(1, RawValue::F32(F32Bits::from_f32(-0.0)));
        let fields = vec![nan, zero];
        let body = Bytes::from(encode_fields(&fields));
        assert_eq!(body.len(), 11);
        assert_eq!(parse_fields_hinted(&body, 0x1234_5678, &hints), Ok(fields));
        assert_eq!(
            parse_fields_hinted(&Bytes::from_static(&[0x0d, 1, 2, 3]), 0x1234_5678, &hints),
            Err(FieldsError::Wire(WireError::UnexpectedEof { offset: 1 }))
        );
    }

    #[test]
    fn wire_6_is_a_result_under_a_result_hint() {
        // Type 0x12345678: field 0 a Result, code -2 (zigzag 3) and the text "no"; field 1 bytes, "ab".
        let hints = Table(&[(0x1234_5678, 0, Hint::Result)]);
        let body = hex("06 03 02 6e 6f 0e 02 61 62 0f");
        let fields = parse_fields_hinted(&body, 0x1234_5678, &hints).expect("parses");
        let result = ResultValue {
            code: -2,
            text: Bytes::from_static(b"no"),
        };
        assert_eq!(
            fields,
            vec![
                RawField::new(0, RawValue::Result(Box::new(result.clone()))),
                RawField::text(1, "ab"),
            ]
        );
        assert_eq!(fields[0].wire, 6);
        assert_eq!(fields[0].value.as_result(), Some(&result));
        assert_eq!(fields[0].value.as_bytes(), None);
        assert_eq!(fields[0].value.payload_len(), 4);
        assert_eq!(encode_fields(&fields), body);
        let bytes = message_bytes(&body);
        let msg = RawMessage::parse_hinted(bytes.clone(), &hints).expect("parses");
        assert_eq!(msg.encode().expect("encodes"), bytes);
        // Without the hint the code reads as a length.
        assert_eq!(
            parse_fields(&body).expect("parses, wrongly")[0],
            RawField::bytes(0, &b"\x02no"[..])
        );
        // Code 0 without text; extreme codes; a text that runs past the end fails cleanly.
        assert_eq!(
            parse_fields_hinted(&hex("06 00 00 0f"), 0x1234_5678, &hints),
            Ok(vec![RawField::new(0, RawValue::Result(Box::default()))])
        );
        for code in [i64::MIN, -1, 1, i64::MAX] {
            let fields = vec![RawField::new(
                0,
                RawValue::Result(Box::new(ResultValue {
                    code,
                    text: Bytes::from_static(b"text"),
                })),
            )];
            let body = Bytes::from(encode_fields(&fields));
            assert_eq!(fields[0].encoded_len() + 1, body.len());
            assert_eq!(parse_fields_hinted(&body, 0x1234_5678, &hints), Ok(fields));
        }
        assert_eq!(
            parse_fields_hinted(&hex("06 03 05 6e 6f 0f"), 0x1234_5678, &hints),
            Err(FieldsError::Wire(WireError::LengthOverrun {
                offset: 2,
                len: 5,
                available: 3
            }))
        );
    }

    #[test]
    fn hints_follow_structs_and_lists() {
        // Type 0xA: field 1 a Float, field 3 a list of Floats. Type 0xB: field 1 a Result, field 2 a
        // Float. A field number means what its own type says, and a hint changes its own wire only.
        let hints = Table(&[
            (0xA, 1, Hint::Float),
            (0xA, 3, Hint::Float),
            (0xB, 1, Hint::Result),
            (0xB, 2, Hint::Float),
        ]);
        let float = |v: f32| RawValue::F32(F32Bits::from_f32(v));
        let b = |fields: Vec<RawField>| {
            RawValue::Struct(RawMessage {
                type_id: 0xB,
                fields,
            })
        };
        let result = RawValue::Result(Box::new(ResultValue {
            code: 7,
            text: Bytes::from_static(b"hi"),
        }));
        let fields = vec![
            RawField::new(1, float(1.5)),
            // A struct reads as its own type: 0xB's field 1 is a Result, its field 3 a double.
            RawField::new(
                2,
                b(vec![
                    RawField::new(1, result),
                    RawField::new(2, float(2.5)),
                    RawField::f64(3, 3.5),
                ]),
            ),
            // List items take the list field's hint, in a list inside the list too. A struct among them
            // reads as its own type, where field 1 on wire 5 is a double: the Result hint leaves it be.
            RawField::list(
                3,
                vec![
                    float(4.5),
                    RawValue::Zero,
                    b(vec![RawField::f64(1, 5.5), RawField::new(2, float(6.5))]),
                    RawValue::List(vec![float(7.5)]),
                ],
            ),
            RawField::f64(4, 8.5),
        ];
        let bytes = Bytes::from(encode_fields(&fields));
        assert_eq!(parse_fields_hinted(&bytes, 0xA, &hints), Ok(fields.clone()));
        assert_eq!(scan_fields_hinted(&bytes, 0xA, &hints).fields, fields);
        // Read as another type, or without hints, the same bytes go wrong.
        assert_ne!(parse_fields_hinted(&bytes, 0xB, &hints), Ok(fields.clone()));
        assert_ne!(parse_fields(&bytes), Ok(fields.clone()));
        // The limits count what the hints read.
        let slots: usize = fields.iter().map(RawField::slots).sum();
        let limits = |max_fields| ParseLimits {
            max_fields,
            ..ParseLimits::UNLIMITED
        };
        assert_eq!(
            parse_fields_hinted_with(&bytes, 0xA, &hints, limits(slots)),
            Ok(fields.clone())
        );
        assert_eq!(
            parse_fields_hinted_with(&bytes, 0xA, &hints, limits(slots - 1)),
            Err(FieldsError::TooManyFields { limit: slots - 1 })
        );
        let mut budget = crate::FieldBudget::unlimited();
        assert_eq!(
            budget.parse_nested_hinted(&bytes, 0xA, &hints),
            Ok(fields.clone())
        );
        assert_eq!(budget.used(), slots);
        let scan = budget.scan_nested_hinted(&bytes, 0xA, &hints);
        assert_eq!((scan.fields, scan.consumed), (fields, bytes.len() - 1));
        assert_eq!(NoHints.kind(0xA, 1), None);
    }

    #[test]
    fn wire_23_is_an_embedded_typed_message() {
        // field 0 wire 23 (tag 0x17): type 0x0C4FBF93, {0: "ab", 1: 300}, its own 0x0F; then field 1 = 1.
        let body = hex("17 93 ff be 62 06 02 61 62 0b ac 02 0f 09 0f");
        let fields = parse_fields(&body).expect("parses");
        assert_eq!(fields.len(), 2);
        let embedded = fields[0].value.as_struct().expect("a struct");
        assert_eq!(embedded.type_id, 0x0C4F_BF93);
        assert_eq!(
            embedded.fields,
            vec![RawField::text(0, "ab"), RawField::uint(1, 300)]
        );
        assert_eq!(fields[1], RawField::new(1, RawValue::One));
        assert_eq!(encode_fields(&fields), body);
        assert_eq!(fields[0].slots(), 3);
        assert_eq!(
            fields[0].encoded_len() + fields[1].encoded_len() + 1,
            body.len()
        );
        // An empty struct, and a struct inside a struct.
        let body = hex("17 05 57 06 0f 0f 0f");
        let fields = parse_fields(&body).expect("parses");
        let outer = fields[0].value.as_struct().expect("outer");
        assert_eq!(outer.type_id, 5);
        let inner = outer.fields[0].value.as_struct().expect("inner");
        assert_eq!((outer.fields[0].num, inner.type_id), (1, 6));
        assert!(inner.fields.is_empty());
        assert_eq!(encode_fields(&fields), body);
    }

    #[test]
    fn malformed_structs_fail_cleanly() {
        // The struct takes the message's end marker as its own; the message then has none.
        assert_eq!(
            parse_fields(&hex("17 05 03 07 0f")),
            Err(FieldsError::MissingEndMarker)
        );
        // The input ends inside the struct.
        assert_eq!(
            parse_fields(&hex("17 05 03 07")),
            Err(FieldsError::MissingEndMarker)
        );
        // The type id is cut off, or does not fit 32 bits.
        assert_eq!(
            parse_fields(&hex("17 80")),
            Err(FieldsError::Wire(WireError::UnexpectedEof { offset: 1 }))
        );
        assert_eq!(
            parse_fields(&hex("17 80 80 80 80 10 0f 0f")),
            Err(FieldsError::StructTypeTooLarge { offset: 1 })
        );
        // A struct ends with the canonical byte only.
        assert_eq!(
            parse_fields(&hex("17 05 4f 0f")),
            Err(FieldsError::NonCanonicalEnd { offset: 2 })
        );
    }

    #[test]
    fn wire_31_is_a_counted_list() {
        // field 0 wire 31 (tag 0x1f): three items, field 0 each: 7 (wire 3), "x" (wire 6), a struct of
        // type 2 holding {0: 1}; then the end marker.
        let body = hex("1f 03 03 07 06 01 78 17 02 01 0f 0f");
        let fields = parse_fields(&body).expect("parses");
        assert_eq!(fields.len(), 1);
        let items = fields[0].value.as_list().expect("a list");
        assert_eq!(items.len(), 3);
        assert_eq!(items[0], RawValue::Varint(7));
        assert_eq!(items[1], RawValue::Bytes(Bytes::from_static(b"x")));
        assert_eq!(
            items[2],
            RawValue::Struct(RawMessage {
                type_id: 2,
                fields: vec![RawField::new(0, RawValue::One)],
            })
        );
        assert_eq!(fields[0].slots(), 5);
        assert_eq!(encode_fields(&fields), body);
        // An empty list, and a list of lists.
        let body = hex("1f 00 5f 02 1f 01 00 1f 00 0f");
        let fields = parse_fields(&body).expect("parses");
        assert_eq!(fields[0].value, RawValue::List(Vec::new()));
        assert_eq!(
            fields[1].value,
            RawValue::List(vec![
                RawValue::List(vec![RawValue::Zero]),
                RawValue::List(Vec::new()),
            ])
        );
        assert_eq!(encode_fields(&fields), body);
    }

    #[test]
    fn malformed_lists_fail_cleanly() {
        // More items than bytes left: refused before any item is read.
        assert_eq!(
            parse_fields(&hex("1f 05 03 07 0f")),
            Err(FieldsError::ListOverrun {
                offset: 1,
                count: 5,
                available: 3
            })
        );
        assert!(matches!(
            parse_fields(&hex("1f ff ff ff ff ff ff ff ff ff 01 0f")),
            Err(FieldsError::ListOverrun { offset: 1, .. })
        ));
        // Items carry field 0 and are never an end marker.
        assert_eq!(
            parse_fields(&hex("1f 01 0b 07 0f")),
            Err(FieldsError::ListItemField {
                offset: 2,
                field: 1
            })
        );
        assert_eq!(
            parse_fields(&hex("1f 02 0f 0f 0f")),
            Err(FieldsError::EndInList { offset: 2 })
        );
        // The count fits, but the items run out: the list takes the end marker as an item.
        assert_eq!(
            parse_fields(&hex("1f 02 01 0f")),
            Err(FieldsError::EndInList { offset: 3 })
        );
        assert_eq!(
            parse_fields(&hex("1f 01 03")),
            Err(FieldsError::Wire(WireError::UnexpectedEof { offset: 3 }))
        );
        // A wire-4 item is one byte, and cut off it fails like any other.
        assert_eq!(
            parse_fields(&hex("1f 01 04 00 0f")),
            Ok(vec![RawField::list(0, vec![RawValue::Byte(0)])])
        );
        assert_eq!(
            parse_fields(&hex("1f 01 04")),
            Err(FieldsError::Wire(WireError::UnexpectedEof { offset: 3 }))
        );
        // An item of a wire without a known payload stops the parse there.
        assert_eq!(
            parse_fields(&hex("1f 01 07 00 0f")),
            Err(FieldsError::UnknownWire {
                offset: 2,
                field: 0,
                wire: 7
            })
        );
    }

    #[test]
    fn unknown_wires_stop_the_sequence() {
        // Wire 4 (field 1, tag 0x0c) is one byte (FACT, encoding.md section 2); cut off, it fails.
        let fields = parse_fields(&hex("0c 05 0f")).expect("parses");
        assert_eq!(fields, vec![RawField::new(1, RawValue::Byte(5))]);
        assert_eq!((fields[0].wire, fields[0].value.as_byte()), (4, Some(5)));
        assert_eq!(encode_fields(&fields), hex("0c 05 0f"));
        assert_eq!(fields[0].encoded_len(), 2);
        assert_eq!(
            parse_fields(&hex("0c")),
            Err(FieldsError::Wire(WireError::UnexpectedEof { offset: 1 }))
        );
        // The extended wires without a known payload stop the sequence.
        for wire in [7u8, 39, 47, 55, 63] {
            let bytes = Bytes::from(vec![0x40 | wire, 0x00, 0x0f]);
            assert_eq!(
                parse_fields(&bytes),
                Err(FieldsError::UnknownWire {
                    offset: 0,
                    field: 1,
                    wire
                }),
                "wire {wire}"
            );
        }
    }

    #[test]
    fn nesting_is_bounded_whatever_the_limits() {
        // `levels` structs, each the only field of the one around it.
        let nested = |levels: usize| {
            let mut bytes = [0x17u8, 0x01].repeat(levels);
            bytes.extend(std::iter::repeat_n(0x0f, levels + 1));
            Bytes::from(bytes)
        };
        let fields = parse_fields(&nested(MAX_INLINE_DEPTH)).expect("within the bound");
        assert_eq!(fields[0].slots(), MAX_INLINE_DEPTH);
        assert_eq!(
            parse_fields(&nested(MAX_INLINE_DEPTH + 1)),
            Err(FieldsError::InlineTooDeep {
                limit: MAX_INLINE_DEPTH
            })
        );
        // Hostile depth fails without exhausting the stack, and allocates nothing.
        crate::limits::slots::take();
        assert!(matches!(
            parse_fields(&nested(200_000)),
            Err(FieldsError::InlineTooDeep { .. })
        ));
        assert_eq!(crate::limits::slots::take(), 0);
        // Lists count as levels too.
        let mut bytes = [0x1fu8, 0x01].repeat(MAX_INLINE_DEPTH + 1);
        bytes.extend([0x00, 0x0f]);
        assert_eq!(
            parse_fields(&Bytes::from(bytes)),
            Err(FieldsError::InlineTooDeep {
                limit: MAX_INLINE_DEPTH
            })
        );
    }

    #[test]
    fn struct_and_list_contents_count_against_the_limits() {
        // {0: struct {0, 1, 2}, 1: list [3 items]}: 2 fields, 8 slots.
        let body = hex("17 01 01 09 11 0f 5f 03 01 01 01 0f");
        assert_eq!(parse_fields(&body).map(|f| f.len()), Ok(2));
        let limits = |max_fields, max_depth| ParseLimits {
            max_fields,
            max_depth,
            ..ParseLimits::UNLIMITED
        };
        assert_eq!(
            parse_fields_with(&body, limits(8, 1)).map(|f| f.len()),
            Ok(2)
        );
        assert_eq!(
            parse_fields_with(&body, limits(7, 1)),
            Err(FieldsError::TooManyFields { limit: 7 })
        );
        assert_eq!(
            parse_fields_with(&body, limits(8, 0)),
            Err(FieldsError::TooDeep { limit: 0 })
        );
        // A scan keeps the whole fields before the one that does not fit.
        let scan = scan_fields_with(&body, limits(5, 1));
        assert_eq!(scan.fields.len(), 1);
        assert_eq!(scan.consumed, 6);
        assert_eq!(scan.outcome, Err(FieldsError::TooManyFields { limit: 5 }));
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
                RawField::f64(3, 12_345_678.0),
                RawField::embedded(
                    4,
                    RawMessage {
                        type_id: 9,
                        fields: vec![RawField::text(0, "secret name")],
                    },
                ),
                RawField::list(5, vec![RawValue::Varint(12_345_678)]),
                RawField::new(6, RawValue::Byte(238)),
                RawField::new(7, RawValue::F32(F32Bits::from_f32(12_345_678.0))),
                RawField::new(
                    8,
                    RawValue::Result(Box::new(ResultValue {
                        code: 12_345_678,
                        text: Bytes::from_static(b"secret reason"),
                    })),
                ),
            ],
        };
        let debug = format!("{msg:?}");
        assert!(!debug.contains("secret"), "{debug}");
        assert!(!debug.contains("12345678"), "{debug}");
        assert!(!debug.contains("238"), "{debug}");
        assert!(
            debug.contains("F64(..)") && debug.contains("List(["),
            "{debug}"
        );
        assert!(
            debug.contains("Byte(..)")
                && debug.contains("F32(..)")
                && debug.contains("Result(.., <13 bytes>)"),
            "{debug}"
        );
        assert!(debug.contains("0x06BC3345"));
        // A result alone shows its code and the size of its text; a float alone, its number.
        let result = ResultValue {
            code: -3,
            text: Bytes::from_static(b"secret"),
        };
        assert_eq!(
            format!("{result:?}"),
            "ResultValue { code: -3, text: <6 bytes> }"
        );
        assert_eq!(format!("{:?}", F32Bits::from_f32(0.5)), "0.5");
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
        assert_eq!(RawValue::F64(F64Bits::default()).wire(), 5);
        assert_eq!(RawValue::Struct(RawMessage::empty(1)).wire(), 23);
        assert_eq!(RawValue::List(Vec::new()).wire(), 31);
        assert_eq!(RawValue::F64(F64Bits::from_f64(2.0)).as_int(), None);
        // A byte, a float and a result travel on wires 4, 5 and 6, and none is an integer.
        assert_eq!(RawValue::Byte(7).wire(), 4);
        assert_eq!(RawValue::F32(F32Bits::from_f32(2.0)).wire(), 5);
        assert_eq!(RawValue::Result(Box::default()).wire(), 6);
        assert_eq!(RawValue::Byte(7).as_int(), None);
        assert_eq!(RawValue::One.as_byte(), None);
        assert_eq!(RawValue::F64(F64Bits::from_f64(2.0)).as_f32(), None);
        assert_eq!(RawValue::Bytes(Bytes::new()).as_result(), None);
    }
}
