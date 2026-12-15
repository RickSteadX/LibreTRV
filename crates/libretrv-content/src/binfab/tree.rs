// The wire types follow AallynReed/BetterTroveTools (P4), https://github.com/AallynReed/BetterTroveTools,
// commit 2f9e1a853dc3392aca22ee8a6c75b05c16f340fb, MIT License, Copyright (c) 2026-Present Aallyn Reed:
// utils/binfab_reader.py (parse_message). The container and composite grammar is not a port: it is this
// project's own analysis (docs/research/p4-content-formats.md §4.5). See THIRD_PARTY_NOTICES.md.

//! The binfab value tree and the doc §4.5 grammar (this project's analysis of build 103-455, INFERRED;
//! P4 has no general model of composites, see `P4/utils/binfab_reader.py:14-17`).
//!
//! ```text
//! object  = { field }* END                          END = 0x1E
//! field   = T value(T)
//! value   t=0: uleb   t=2: uleb, zigzag   t=4: 4 bytes   t=6: 8 bytes   t=8: uleb len + bytes
//!         t=C: fixed array: H, then count bare values of the element type
//!         t=A: uleb class id, then an object (rare; reading unconfirmed)
//!         t=E kind 2: object
//!         t=E kind 3: vector     = H X { uleb((i<<4)|4) element }*count 08
//!         t=E kind 4: map        = H X { key element }*count 08, key token = (k<<4)|2
//!         t=E kind 5: pointer    = uleb len + payload: 00 (null) | 01 01 entity
//!         t=E kind 6: int map    = H X X2 { 01 uleb key element }*count 04 00
//!         t=E kind 7: string map = H X X2 { 01 uleb len + key bytes element }*count 04 00
//! element = value(element type of H); an object element goes on with further sections until
//!           the token that starts the next element or ends the composite
//! H       = element tag: low nibble E: count = H>>7, element = composite of kind (H>>4)&7
//!                        otherwise:    count = H>>4, element type = H & 0xF
//! X, X2   = uleb, 0 in all but one header of 103-455 (meaning unknown)
//! ```
//!
//! Elements take the full value rule for their type (a C element is a nested fixed array, an A
//! element a class-tagged object); composite elements are written without a token of their own. A
//! map's integer key lives in its key token. Kinds 5 to 7 and the multi-section rule follow
//! docs/research/s1-gameplay-messages.md §12.2 (OBSERVED on S1's entities and on 103-455's
//! binfabs; doc §4.5); a pointer's entity has the framing of [`super::parse_entity`]. An object
//! written as several END-terminated sections cannot be told from its parent's next fields when it
//! is the value of a field: the reader keeps the first section as the field and the others as
//! fields of the parent, which writes back to the same bytes. A kind-4 map's key token and a
//! later section opening with a plain varint (low nibble 2) are told apart only by the element's
//! class; the reader takes the key, and the section when the key's entry does not read.
//!
//! Every varint must be in its shortest form ([`FailureKind::NonMinimalVarint`]; none occurs in
//! 103-455's binfabs or in the own entity of the s1b capture, OBSERVED). The tree then holds every
//! choice a writer makes, and [`super::encode_document`] gives a complete document back byte for
//! byte.
//!
//! # Deltas
//!
//! A delta, the body of a `WORLD_ENTITY_UPDATE` component or of a form-A spawn's override, leaves
//! out a container's reset or clear, so that the elements it does not name keep their values (FACT,
//! the client's readers in docs/research/protocol-map/encoding.md §3.1). [`parse_sections_delta`]
//! reads these forms besides the ones above:
//!
//! ```text
//! vector delta = H [uleb(k<<4)] { uleb((i<<4)|4) element }* 08     i rising, below the count
//! map delta    = H { uleb((k<<4)|op<<1) element-unless-op-3 }* 08  op 1, 2 or 3
//! keyed delta  = H { op key element-unless-op-3 }* 04 00           kinds 6 and 7; op 1, 2 or 3
//! ```
//!
//! The ops are 1, a fresh entry with the client's defaults and then the element; 2, the element
//! read into the entry the client holds; 3, remove ([`DeltaEntry`]). A kind-4 key token is the
//! zigzag of `(k << 3) | op`, so the full form's `(k<<4)|2` is op 1. `H` carries the count after
//! the change: the client resizes a vector to it (FACT); in a map it is OBSERVED as the count after
//! the change (the AI state patches), INFERRED in meaning. After the element tag, a token only a
//! delta starts with (an index token, a key token of op 1 to 3 or the terminator; for kinds 6 and
//! 7 an op 1 to 4) means a delta, anything else is the `X` of a container written whole, which
//! reads as in a full body.
//!
//! A vector delta may open with the reset token `k<<4` (op 0 at index `k`, 1 <= k <= the count),
//! which resets the elements from `k` on to their defaults before the elements that follow are
//! read; the token after it is the index token of `k` or, for `k` the count, the terminator. The
//! official server's appends to a delve's 0x3AC f0 and f1 take this form (OBSERVED, the delve
//! captures; plan D0b). A whole vector's `X` is the reset at 0 (FACT, encoding.md section 3.1).

use std::fmt;
use std::ops::Range;

use thiserror::Error;

use super::entity::{Entity, parse_entity};
use super::{COMPOSITE_TERMINATOR, END, KEYED_ENTRY, KEYED_REMOVE, KEYED_TERMINATOR, Token};
use crate::varint::{self, VarintError};

/// Deepest composite nesting the parser follows before failing. No binfab or blueprint entity in
/// 103-455 reaches it; the limit protects the stack from crafted input.
pub const MAX_DEPTH: usize = 64;

/// Elements reserved up front for a vector, map or fixed array. Declared counts are untrusted:
/// reserving one element per remaining byte at every nesting level let a 256 KiB file reserve
/// about 640 MiB. Longer sequences grow as their elements are read.
const MAX_RESERVE: usize = 1024;

/// A parsed value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value<'a> {
    /// Wire type 0: an unsigned varint. Even values are often zigzag-encoded enums or booleans
    /// (doc §4.4); see [`Value::as_zigzag`].
    Varint(u64),
    /// Wire type 2: a zigzag-decoded signed varint.
    Signed(i64),
    /// Wire type 4: four bytes, little-endian (often an `f32`).
    Fixed32(u32),
    /// Wire type 6: eight bytes, little-endian.
    Fixed64(u64),
    /// Wire type 8: length-prefixed bytes, usually UTF-8 text.
    Bytes(&'a [u8]),
    /// Wire type C: a fixed array of bare values.
    FixedArray {
        /// The elements.
        items: Vec<Value<'a>>,
        /// Their type, from the element tag.
        element: Element,
    },
    /// Wire type A: a class id and an object (4 occurrences in 103-455; reading unconfirmed).
    Tagged {
        /// The class id.
        class_id: u64,
        /// The object.
        object: Object<'a>,
    },
    /// Composite kind 2.
    Object(Object<'a>),
    /// An object element of a vector or map written as several END-terminated sections, in order
    /// (INFERRED: base-class fields, then derived-class fields). An element of one section is a
    /// [`Value::Object`]; this form is read and written only as an element.
    Sections(Vec<Object<'a>>),
    /// Composite kind 3.
    Vector {
        /// The elements.
        items: Vec<Value<'a>>,
        /// Their type, from the element tag.
        element: Element,
        /// The header varint `X` (meaning unknown).
        header_extra: u64,
    },
    /// Composite kind 4, keyed by integers in the key tokens.
    Map {
        /// Key and value pairs, in file order.
        entries: Vec<(u64, Value<'a>)>,
        /// The values' type, from the element tag.
        element: Element,
        /// The header varint `X` (meaning unknown).
        header_extra: u64,
    },
    /// Composite kind 5 (INFERRED: the exe's `custom` field type).
    Pointer(Pointer<'a>),
    /// Composite kind 6, keyed by integers (INFERRED: the exe's `bigmap`).
    IntMap {
        /// Key and value pairs, in file order.
        entries: Vec<(u64, Value<'a>)>,
        /// The values' type, from the element tag.
        element: Element,
        /// The header varints `X X2` (meaning unknown).
        header_extra: [u64; 2],
    },
    /// Composite kind 7, keyed by strings (INFERRED: the exe's `stringmap`).
    StringMap {
        /// Key and value pairs, in file order.
        entries: Vec<(&'a [u8], Value<'a>)>,
        /// The values' type, from the element tag.
        element: Element,
        /// The header varints `X X2` (meaning unknown).
        header_extra: [u64; 2],
    },
    /// Composite kind 3 in delta form: the elements that change, each read into the element the
    /// client holds (module docs; read by [`parse_sections_delta`] only).
    VectorDelta {
        /// The count after the change, from the element tag: the client resizes the vector to it,
        /// so a smaller count truncates (FACT).
        count: u64,
        /// The reset before the elements, `k` of the token `k<<4` (1 <= k <= the count): the
        /// elements from `k` on go back to their defaults before those named are read (module
        /// docs); `None` for none.
        reset: Option<u64>,
        /// Index and element, in rising index order.
        entries: Vec<(u64, Value<'a>)>,
        /// The elements' type, from the element tag.
        element: Element,
    },
    /// Composite kind 4 in delta form, keyed by integers in the key tokens (module docs).
    MapDelta {
        /// The element tag's count (OBSERVED: the count after the change; INFERRED meaning).
        count: u64,
        /// Key and change, in file order.
        entries: Vec<(u64, DeltaEntry<'a>)>,
        /// The values' type, from the element tag.
        element: Element,
    },
    /// Composite kind 6 in delta form: op bytes and keys, no header varints (OBSERVED in 0x102's
    /// effect updates, docs/research/s7-net-events.md §3.3; module docs).
    IntMapDelta {
        /// The element tag's count.
        count: u64,
        /// Key as written and change, in file order.
        entries: Vec<(u64, DeltaEntry<'a>)>,
        /// The values' type, from the element tag.
        element: Element,
    },
    /// Composite kind 7 in delta form, keyed by strings (module docs).
    StringMapDelta {
        /// The element tag's count.
        count: u64,
        /// Key and change, in file order.
        entries: Vec<(&'a [u8], DeltaEntry<'a>)>,
        /// The values' type, from the element tag.
        element: Element,
    },
}

/// What a map delta does to one entry: the op of its token (FACT,
/// docs/research/protocol-map/encoding.md §3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaEntry<'a> {
    /// Op 1: a fresh entry with the client's defaults, then this value read into it.
    Replace(Value<'a>),
    /// Op 2: this value read into the entry the client holds, which is created if missing.
    Update(Value<'a>),
    /// Op 3: the entry removed; no value follows.
    Remove,
}

impl<'a> DeltaEntry<'a> {
    /// The op: 1, 2 or 3.
    pub fn op(&self) -> u8 {
        match self {
            Self::Replace(_) => 1,
            Self::Update(_) => 2,
            Self::Remove => 3,
        }
    }

    /// The value the entry takes; `None` for a removal.
    pub fn value(&self) -> Option<&Value<'a>> {
        match self {
            Self::Replace(value) | Self::Update(value) => Some(value),
            Self::Remove => None,
        }
    }
}

impl<'a> Value<'a> {
    /// The bytes of a wire-type-8 value.
    pub fn as_bytes(&self) -> Option<&'a [u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// The text of a wire-type-8 value, if it is UTF-8.
    pub fn as_str(&self) -> Option<&'a str> {
        self.as_bytes().and_then(|b| std::str::from_utf8(b).ok())
    }

    /// The raw value of a wire-type-0 varint.
    pub fn as_varint(&self) -> Option<u64> {
        match self {
            Self::Varint(v) => Some(*v),
            _ => None,
        }
    }

    /// A signed reading: wire type 2 as stored, wire type 0 zigzag-decoded.
    pub fn as_zigzag(&self) -> Option<i64> {
        match self {
            Self::Varint(v) => Some(varint::unzigzag(*v)),
            Self::Signed(v) => Some(*v),
            _ => None,
        }
    }

    /// A wire-type-4 value as `f32`.
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Fixed32(bits) => Some(f32::from_bits(*bits)),
            _ => None,
        }
    }

    /// A wire-type-6 value as `f64`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Fixed64(bits) => Some(f64::from_bits(*bits)),
            _ => None,
        }
    }

    /// The object of a kind-2 composite or a class-tagged value.
    pub fn as_object(&self) -> Option<&Object<'a>> {
        match self {
            Self::Object(object) | Self::Tagged { object, .. } => Some(object),
            _ => None,
        }
    }

    /// The sections of an object: one for a kind-2 composite or a class-tagged value, all of them
    /// for a multi-section element.
    pub fn as_sections(&self) -> Option<&[Object<'a>]> {
        match self {
            Self::Object(object) | Self::Tagged { object, .. } => {
                Some(std::slice::from_ref(object))
            }
            Self::Sections(sections) => Some(sections),
            _ => None,
        }
    }

    /// The elements of a vector or fixed array.
    pub fn as_items(&self) -> Option<&[Value<'a>]> {
        match self {
            Self::Vector { items, .. } | Self::FixedArray { items, .. } => Some(items),
            _ => None,
        }
    }

    /// The pointer of a kind-5 composite.
    pub fn as_pointer(&self) -> Option<&Pointer<'a>> {
        match self {
            Self::Pointer(pointer) => Some(pointer),
            _ => None,
        }
    }

    /// The type a token or element tag names for this value: its wire type, or its composite kind
    /// (2 for [`Value::Sections`]; a delta form's kind is its container's).
    pub fn element(&self) -> Element {
        match self {
            Self::Varint(_) => Element::Scalar(0x0),
            Self::Signed(_) => Element::Scalar(0x2),
            Self::Fixed32(_) => Element::Scalar(0x4),
            Self::Fixed64(_) => Element::Scalar(0x6),
            Self::Bytes(_) => Element::Scalar(0x8),
            Self::Tagged { .. } => Element::Scalar(0xA),
            Self::FixedArray { .. } => Element::Scalar(0xC),
            Self::Object(_) | Self::Sections(_) => Element::Composite(2),
            Self::Vector { .. } | Self::VectorDelta { .. } => Element::Composite(3),
            Self::Map { .. } | Self::MapDelta { .. } => Element::Composite(4),
            Self::Pointer(_) => Element::Composite(5),
            Self::IntMap { .. } | Self::IntMapDelta { .. } => Element::Composite(6),
            Self::StringMap { .. } | Self::StringMapDelta { .. } => Element::Composite(7),
        }
    }

    /// Whether this is a container in delta form ([`parse_sections_delta`]).
    pub fn is_delta(&self) -> bool {
        matches!(
            self,
            Self::VectorDelta { .. }
                | Self::MapDelta { .. }
                | Self::IntMapDelta { .. }
                | Self::StringMapDelta { .. }
        )
    }
}

/// The type of a fixed array's, vector's or map's elements, from its element tag `H`; also the
/// type a field token names ([`Value::element`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Element {
    /// A bare value of this wire type (0, 2, 4, 6, 8, A or C).
    Scalar(u8),
    /// A composite of this kind (2 to 7), written without a token of its own.
    Composite(u8),
}

impl Element {
    /// Splits an element tag `H` into the element count and type.
    pub fn from_tag(tag: u64) -> (u64, Self) {
        let token = Token(tag);
        let element = match token.composite_kind() {
            Some(kind) => Self::Composite(kind),
            None => Self::Scalar(token.wire()),
        };
        (token.number(), element)
    }

    /// The token with number `n` for this type: the element tag of `n` elements, or the token of
    /// field `n` holding a value of this type.
    pub fn token(self, n: u64) -> u64 {
        match self {
            Self::Scalar(wire) => (n << 4) | u64::from(wire & 0xF),
            Self::Composite(kind) => (n << 7) | (u64::from(kind & 7) << 4) | 0xE,
        }
    }
}

/// The payload of a kind-5 composite: an embedded entity, or none (OBSERVED on the own entity of
/// S1, docs/research/s1-gameplay-messages.md §12.2; every one in 103-455's binfabs is null).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pointer<'a> {
    /// The payload `00`: no entity, as in an empty inventory slot.
    Null,
    /// The payload `01 01`, then an entity in the framing of [`super::parse_entity`] that fills the
    /// rest: an item in a slot, an ability in an ability slot.
    Entity(Entity<&'a [u8]>),
    /// Any other payload, kept as it is. Mob spawn deltas write `00`, a prefab path, an id and
    /// component overrides here (docs/research/s7-spawn-and-chat.md §3.2); no full body seen does.
    Other(&'a [u8]),
}

impl<'a> Pointer<'a> {
    /// The payload of a null pointer.
    pub const NULL: [u8; 1] = [0x00];

    /// The bytes before an embedded entity.
    pub const ENTITY: [u8; 2] = [0x01, 0x01];

    /// Reads a payload: null, an entity that frames exactly (and so writes back to the same bytes),
    /// or other bytes.
    pub fn read(payload: &'a [u8]) -> Self {
        if payload == Self::NULL {
            return Self::Null;
        }
        payload
            .strip_prefix(&Self::ENTITY[..])
            .and_then(|entity| parse_entity(entity).ok())
            .map_or(Self::Other(payload), Self::Entity)
    }

    /// The embedded entity, if there is one.
    pub fn entity(&self) -> Option<&Entity<&'a [u8]>> {
        match self {
            Self::Entity(entity) => Some(entity),
            _ => None,
        }
    }

    /// Whether the pointer is null.
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

/// One field of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field<'a> {
    /// Field number.
    pub number: u64,
    /// Value.
    pub value: Value<'a>,
}

/// One END-terminated object section: its fields in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Object<'a> {
    /// The fields.
    pub fields: Vec<Field<'a>>,
}

impl<'a> Object<'a> {
    /// The first field with this number.
    pub fn get(&self, number: u64) -> Option<&Value<'a>> {
        self.fields
            .iter()
            .find(|f| f.number == number)
            .map(|f| &f.value)
    }

    /// The text of the first field with this number, if it is a UTF-8 wire-type-8 value.
    pub fn str(&self, number: u64) -> Option<&'a str> {
        self.get(number).and_then(Value::as_str)
    }

    /// The elements of the first field with this number, if it is a vector or fixed array.
    pub fn items(&self, number: u64) -> Option<&[Value<'a>]> {
        self.get(number).and_then(Value::as_items)
    }
}

/// Where and why the grammar stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("byte {offset}: {kind}")]
pub struct Failure {
    /// Byte offset in the parsed buffer of the token or value that could not be read.
    pub offset: usize,
    /// What went wrong.
    pub kind: FailureKind,
}

impl Failure {
    pub(crate) fn from_varint(offset: usize, err: VarintError) -> Self {
        let kind = match err {
            VarintError::Truncated => FailureKind::Truncated,
            VarintError::TooLong | VarintError::Overflow32(_) => FailureKind::VarintTooLong,
        };
        Self { offset, kind }
    }
}

/// The kinds of [`Failure`]. The first four are the categories doc §4.5 counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum FailureKind {
    /// A composite of a kind the grammar does not know: 0, or 1 other than as END.
    #[error("composite kind {0} is not understood")]
    CompositeKind(u8),
    /// A vector element token other than `(i << 4) | 4` (in a delta: one whose index does not rise
    /// or is not below the count; `expected` is then the next index's token).
    #[error("expected element token {expected:#x}, found {found:#x}")]
    IndexToken {
        /// The token for element `i`.
        expected: u64,
        /// The token read.
        found: u64,
    },
    /// Something other than the terminator after the last element: `08` after a vector or a
    /// kind-4 map, `04 00` after a kind-6 or kind-7 map. Holds the token read.
    #[error("expected a terminator, found {0:#x}")]
    Terminator(u64),
    /// A map key token whose low nibble is not 2 (in a delta: not 2, 4 or 6).
    #[error("map key token {0:#x} is not an integer key")]
    MapKey(u64),
    /// A kind-6 or kind-7 entry token other than `01` (in a delta: other than `01`, `02` or `03`).
    #[error("map entry token {0:#x} is not 0x01 (in a delta, 0x01 to 0x03)")]
    EntryToken(u64),
    /// A field or element type nibble outside the grammar (1, 3, 5, 7, 9, B, D, F).
    #[error("wire type {0:#x} outside the grammar")]
    WireType(u8),
    /// The data ends inside a token, value or object, or before an object's END.
    #[error("data ends inside a token, value or object")]
    Truncated,
    /// A varint longer than 64 bits.
    #[error("varint longer than 64 bits")]
    VarintTooLong,
    /// A varint longer than its shortest form, which a writer would not give back.
    #[error("varint longer than its shortest form")]
    NonMinimalVarint,
    /// A length that runs past the end of the data.
    #[error("length {0} runs past the end")]
    LengthPastEnd(u64),
    /// An entity header length other than the number of bytes after it.
    #[error("entity length {0} is not the rest of the data")]
    EntityLength(u64),
    /// Composites nested deeper than [`MAX_DEPTH`].
    #[error("nesting deeper than {MAX_DEPTH}")]
    TooDeep,
}

/// The result of the grammar over a byte range: the sections read and, if it stopped early, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document<'a> {
    /// The END-terminated top-level objects, in order. After a failure the last one (and the
    /// composite that failed inside it) holds what was read up to the failure.
    pub sections: Vec<Object<'a>>,
    /// Where the grammar stopped, if it did not reach the end.
    pub failure: Option<Failure>,
}

impl<'a> Document<'a> {
    /// Whether the whole range parsed.
    pub fn is_complete(&self) -> bool {
        self.failure.is_none()
    }

    /// The first section.
    pub fn root(&self) -> Option<&Object<'a>> {
        self.sections.first()
    }
}

impl fmt::Display for Document<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.failure {
            None => write!(f, "{} sections, complete", self.sections.len()),
            Some(failure) => write!(f, "{} sections, stopped at {failure}", self.sections.len()),
        }
    }
}

/// Parses all of `data` as a sequence of END-terminated objects (a header-less binfab).
pub fn parse_sections(data: &[u8]) -> Document<'_> {
    parse_sections_in(data, 0..data.len())
}

/// Parses `data[range]` as a sequence of END-terminated objects; failure offsets count from the
/// start of `data`.
pub fn parse_sections_in(data: &[u8], range: Range<usize>) -> Document<'_> {
    parse_range(data, range, false, false)
}

/// Parses all of `data` as the END-terminated sections of a delta: a container that leaves out
/// its reset or clear reads as [`Value::VectorDelta`], [`Value::MapDelta`], [`Value::IntMapDelta`]
/// or [`Value::StringMapDelta`], one written whole as [`parse_sections`] reads it (module docs).
pub fn parse_sections_delta(data: &[u8]) -> Document<'_> {
    parse_range(data, 0..data.len(), true, false)
}

/// Parses all of `data` as [`parse_sections`] does, as a table whose vectors each hold elements
/// of one class: an object element reads at least as many sections as the one before it. A later
/// section that opens with a string field 0 (`08`, the terminator's byte) then reads as a section
/// where the general grammar takes it for the vector's end (OBSERVED, 103-457: the last row of
/// `prefabs/blocks/gardening` and of `plants`, whose second section opens with a model name).
/// Only the terminator is read so, and only when the section it opens reads to its END: an
/// element whose next index token follows is complete whatever its count, since a nested
/// polymorphic value's own sections change how many the tree reader leaves to the element
/// (OBSERVED, 103-457: `prefabs/meta/activities/npc_adventures` alternates 3 and 2).
pub fn parse_table(data: &[u8]) -> Document<'_> {
    parse_range(data, 0..data.len(), false, true)
}

/// Parses all of `data` as [`parse_table`] does, but reads each polymorphic value whole: in an
/// object that opens with a string field 0 (its class's name), the object field 1 holds that
/// object's sections, one per class of its chain from the base down, read until the container's
/// END ([`Value::Sections`] for more than one). The sections are counted by where the container
/// closes, which holds while no section after the first is empty: so in every activity definition
/// of the install, each type's count its class's (FACT 103-457: each status class's visitor writes
/// its fields and END after its parent's, from the base's `FUN_1407081c0`; libretrvd's
/// `protocol::objectives` install test checks every definition). The general reader keeps a
/// field's first section only and gives the others to the object that holds it (module docs).
pub fn parse_polymorphic_table(data: &[u8]) -> Document<'_> {
    let mut parser = Parser::new(data, 0..data.len(), false, true);
    parser.polymorphic = true;
    parser.document()
}

fn parse_range(data: &[u8], range: Range<usize>, delta: bool, table: bool) -> Document<'_> {
    Parser::new(data, range, delta, table).document()
}

impl<'a> Parser<'a> {
    fn new(data: &'a [u8], range: Range<usize>, delta: bool, table: bool) -> Self {
        let end = range.end.min(data.len());
        Parser {
            data,
            pos: range.start.min(end),
            end,
            depth: 0,
            delta,
            table,
            polymorphic: false,
            failure: None,
        }
    }

    fn document(mut self) -> Document<'a> {
        let mut sections = Vec::new();
        while self.ok() && self.pos < self.end {
            sections.push(self.object());
        }
        Document {
            sections,
            failure: self.failure,
        }
    }
}

/// The token of vector element `i`.
#[must_use]
pub fn index_token(i: u64) -> u64 {
    (i << 4) | 4
}

/// Whether `token` is a vector element token, `(i << 4) | 4`.
fn is_index(token: u64) -> bool {
    token & 0xF == 4
}

/// Whether `token` is a kind-4 map key token of op 1, 2 or 3, `(k << 4) | (op << 1)`.
fn is_delta_key(token: u64) -> bool {
    matches!(token & 0xF, 0x2 | 0x4 | 0x6)
}

/// Whether `token` is an op of a kind-6 or kind-7 map delta: 1 to 3, or 4, which ends it.
fn is_keyed_op(token: u64) -> bool {
    (KEYED_ENTRY..=KEYED_TERMINATOR[0]).contains(&token)
}

/// What follows an object element that has no further section: the token that starts the next
/// element or ends the composite.
#[derive(Debug, Clone, Copy)]
enum Next {
    /// This token.
    Token(u64),
    /// A kind-4 map key token (low nibble 2).
    Key,
    /// In a vector delta after element `i`: an index token above `i`, or the terminator.
    Index(u64),
    /// In a kind-4 map delta: a key token of op 1 to 3, or the terminator.
    DeltaKey,
    /// In a kind-6 or kind-7 map delta: an op.
    KeyedOp,
}

/// The parts of a kind-6 or kind-7 map after its element tag, keyed by `K`.
struct Keyed<'a, K> {
    entries: Vec<(K, Value<'a>)>,
    header_extra: [u64; 2],
}

/// Recursive-descent reader. After the first failure every method returns at once and the partial
/// values built so far are kept.
struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
    end: usize,
    depth: usize,
    /// Whether containers may be in delta form ([`parse_sections_delta`]).
    delta: bool,
    /// Whether a vector's elements are one class ([`parse_table`]).
    table: bool,
    /// Whether a polymorphic value's object reads all its sections
    /// ([`parse_polymorphic_table`]).
    polymorphic: bool,
    failure: Option<Failure>,
}

impl<'a> Parser<'a> {
    fn ok(&self) -> bool {
        self.failure.is_none()
    }

    fn fail(&mut self, offset: usize, kind: FailureKind) {
        if self.failure.is_none() {
            self.failure = Some(Failure { offset, kind });
        }
    }

    fn remaining(&self) -> usize {
        self.end - self.pos
    }

    /// Room to reserve for `count` elements: each takes at least one byte, and at most
    /// [`MAX_RESERVE`] are reserved before they are read.
    fn capacity(&self, count: u64) -> usize {
        usize::try_from(count)
            .unwrap_or(usize::MAX)
            .min(self.remaining())
            .min(MAX_RESERVE)
    }

    /// A uleb in its shortest form.
    fn uleb(&mut self) -> Option<u64> {
        let at = self.pos;
        let window = self.data.get(at..self.end).unwrap_or_default();
        match varint::read_uleb(window) {
            Ok((value, len)) if len == varint::uleb_len(value) => {
                self.pos += len;
                Some(value)
            }
            Ok(_) => {
                self.fail(at, FailureKind::NonMinimalVarint);
                None
            }
            Err(err) => {
                let failure = Failure::from_varint(at, err);
                self.fail(failure.offset, failure.kind);
                None
            }
        }
    }

    /// The next token, without reading it.
    fn peek(&self) -> Option<u64> {
        let window = self.data.get(self.pos..self.end).unwrap_or_default();
        varint::read_uleb(window).ok().map(|(found, _)| found)
    }

    /// Whether the next token is `next`, without reading it.
    fn at(&self, next: Next) -> bool {
        let Some(found) = self.peek() else {
            return false;
        };
        match next {
            Next::Token(token) => found == token,
            Next::Key => found & 0xF == 2,
            Next::Index(index) => {
                found == COMPOSITE_TERMINATOR || (is_index(found) && found >> 4 > index)
            }
            Next::DeltaKey => found == COMPOSITE_TERMINATOR || is_delta_key(found),
            Next::KeyedOp => is_keyed_op(found),
        }
    }

    /// Whether a container whose element tag was just read is in delta form: the next token is
    /// one `starts` takes and the parser reads deltas.
    fn delta_follows(&self, starts: fn(u64) -> bool) -> bool {
        self.delta && self.peek().is_some_and(starts)
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let at = self.pos;
        if len > self.remaining() {
            self.fail(at, FailureKind::Truncated);
            return None;
        }
        self.pos += len;
        self.data.get(at..self.pos)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let at = self.pos;
        let len = self.uleb()?;
        match usize::try_from(len).ok().filter(|&n| n <= self.remaining()) {
            Some(n) => self.take(n),
            None => {
                self.fail(at, FailureKind::LengthPastEnd(len));
                None
            }
        }
    }

    /// Runs `f` one nesting level deeper.
    fn nested(&mut self, f: impl FnOnce(&mut Self) -> Option<Value<'a>>) -> Option<Value<'a>> {
        if self.depth >= MAX_DEPTH {
            let at = self.pos;
            self.fail(at, FailureKind::TooDeep);
            return None;
        }
        self.depth += 1;
        let value = f(self);
        self.depth -= 1;
        value
    }

    /// Fields up to and including END.
    fn object(&mut self) -> Object<'a> {
        let mut fields = Vec::new();
        while self.ok() {
            let at = self.pos;
            if at >= self.end {
                self.fail(at, FailureKind::Truncated);
                break;
            }
            let Some(raw) = self.uleb() else { break };
            if raw == END {
                break;
            }
            let token = Token(raw);
            let value = match token.composite_kind() {
                Some(2) if self.polymorphic && Self::names_a_class(&fields, token) => {
                    self.nested(|p| Some(p.class_sections()))
                }
                Some(kind) => self.composite(at, kind),
                None => self.scalar(at, token.wire()),
            };
            if let Some(value) = value {
                fields.push(Field {
                    number: token.number(),
                    value,
                });
            }
        }
        Object { fields }
    }

    /// Whether the object field `token` after `fields` is a polymorphic value's object: field 1
    /// after the class's name alone ([`parse_polymorphic_table`]).
    fn names_a_class(fields: &[Field<'a>], token: Token) -> bool {
        token.number() == 1
            && matches!(
                fields,
                [Field {
                    number: 0,
                    value: Value::Bytes(_),
                }]
            )
    }

    /// A polymorphic value's object: its sections until the container's END, which is left to
    /// the container ([`parse_polymorphic_table`]).
    fn class_sections(&mut self) -> Value<'a> {
        let mut sections = vec![self.object()];
        while self.ok() && self.pos < self.end && self.peek() != Some(END) {
            let at = self.pos;
            sections.push(self.object());
            if self.pos == at {
                break;
            }
        }
        match sections.len() {
            1 => Value::Object(sections.remove(0)),
            _ => Value::Sections(sections),
        }
    }

    /// A value of wire type `nibble` (not E); `at` is where its token or element tag starts.
    fn scalar(&mut self, at: usize, nibble: u8) -> Option<Value<'a>> {
        match nibble {
            0x0 => self.uleb().map(Value::Varint),
            0x2 => self.uleb().map(|v| Value::Signed(varint::unzigzag(v))),
            0x4 => self
                .take(4)
                .and_then(|b| b.try_into().ok())
                .map(|b| Value::Fixed32(u32::from_le_bytes(b))),
            0x6 => self
                .take(8)
                .and_then(|b| b.try_into().ok())
                .map(|b| Value::Fixed64(u64::from_le_bytes(b))),
            0x8 => self.bytes().map(Value::Bytes),
            0xC => self.nested(Self::fixed_array),
            0xA => self.nested(Self::tagged),
            other => {
                self.fail(at, FailureKind::WireType(other));
                None
            }
        }
    }

    fn composite(&mut self, at: usize, kind: u8) -> Option<Value<'a>> {
        match kind {
            2 => self.nested(|p| Some(Value::Object(p.object()))),
            3 => self.nested(Self::vector),
            4 => self.nested(Self::map),
            5 => self
                .bytes()
                .map(|payload| Value::Pointer(Pointer::read(payload))),
            6 => self.nested(Self::int_map),
            7 => self.nested(Self::string_map),
            other => {
                self.fail(at, FailureKind::CompositeKind(other));
                None
            }
        }
    }

    fn element(&mut self, tag_at: usize, element: Element) -> Option<Value<'a>> {
        match element {
            Element::Scalar(nibble) => self.scalar(tag_at, nibble),
            Element::Composite(kind) => self.composite(tag_at, kind),
        }
    }

    /// Whether an object element ends at the next token, `next`. A further section that opens with
    /// an empty string f0, `08 00`, only looks like the terminator 0x08: a field 0 cannot follow the
    /// vector in the object that holds it, whose fields rise (OBSERVED, 103-457: 35 0x140 bodies
    /// with an inline 0x108, `aoeeffectspawner`, parse to the end by this, and no other changes).
    fn element_ends(&self, next: Next) -> bool {
        let rest = self.data.get(self.pos..self.end).unwrap_or_default();
        self.at(next)
            && !(matches!(next, Next::Token(COMPOSITE_TERMINATOR))
                && rest.starts_with(&[0x08, 0x00]))
    }

    /// An element of a vector or map; an object element goes on with further sections until the
    /// next token is `next`.
    fn element_sections(
        &mut self,
        tag_at: usize,
        element: Element,
        next: Next,
    ) -> Option<Value<'a>> {
        self.element_sections_least(tag_at, element, next, 1)
    }

    /// [`Self::element_sections`] of an object element that has at least `least` sections.
    fn element_sections_least(
        &mut self,
        tag_at: usize,
        element: Element,
        next: Next,
        least: usize,
    ) -> Option<Value<'a>> {
        let value = self.element(tag_at, element)?;
        let Value::Object(first) = value else {
            return Some(value);
        };
        if !self.ok() || (least <= 1 && self.element_ends(next)) {
            return Some(Value::Object(first));
        }
        let mut sections = vec![first];
        self.more_sections(&mut sections, next, least);
        Some(Value::Sections(sections))
    }

    /// Further sections of an element after `sections`, until the next token is `next` and there
    /// are `least`.
    fn more_sections(&mut self, sections: &mut Vec<Object<'a>>, next: Next, least: usize) {
        while self.ok() {
            if self.element_ends(next) {
                if sections.len() >= least || !self.at(Next::Token(COMPOSITE_TERMINATOR)) {
                    break;
                }
                // Only the terminator's byte is ambiguous ([`parse_table`]); a section that does
                // not read to its END was the terminator after all.
                let (at, depth) = (self.pos, self.depth);
                match self.nested(|p| Some(Value::Object(p.object()))) {
                    Some(Value::Object(section)) if self.ok() => sections.push(section),
                    _ => {
                        (self.pos, self.depth, self.failure) = (at, depth, None);
                        break;
                    }
                }
                continue;
            }
            if let Some(Value::Object(section)) = self.nested(|p| Some(Value::Object(p.object()))) {
                sections.push(section);
            }
        }
    }

    fn fixed_array(&mut self) -> Option<Value<'a>> {
        let tag_at = self.pos;
        let (count, element) = Element::from_tag(self.uleb()?);
        let mut items = Vec::with_capacity(self.capacity(count));
        let mut i = 0;
        while i < count && self.ok() {
            if let Some(value) = self.element(tag_at, element) {
                items.push(value);
            }
            i += 1;
        }
        Some(Value::FixedArray { items, element })
    }

    fn tagged(&mut self) -> Option<Value<'a>> {
        let class_id = self.uleb()?;
        let object = self.object();
        Some(Value::Tagged { class_id, object })
    }

    fn vector(&mut self) -> Option<Value<'a>> {
        let tag_at = self.pos;
        let (count, element) = Element::from_tag(self.uleb()?);
        if self.delta_follows(|token| is_index(token) || token == COMPOSITE_TERMINATOR) {
            return Some(self.vector_delta(tag_at, count, element, None));
        }
        if let Some(reset) = self.reset_follows(count) {
            self.uleb()?;
            return Some(self.vector_delta(tag_at, count, element, Some(reset)));
        }
        let header_extra = self.uleb()?;
        let mut items = Vec::with_capacity(self.capacity(count));
        let mut least = 1;
        let mut i: u64 = 0;
        while i < count && self.ok() {
            let token_at = self.pos;
            let Some(token) = self.uleb() else { break };
            let expected = index_token(i);
            if token != expected {
                self.fail(
                    token_at,
                    FailureKind::IndexToken {
                        expected,
                        found: token,
                    },
                );
                break;
            }
            i += 1;
            let next = Next::Token(if i < count {
                index_token(i)
            } else {
                COMPOSITE_TERMINATOR
            });
            if let Some(value) = self.element_sections_least(tag_at, element, next, least) {
                if self.table {
                    least = value.as_sections().map_or(1, <[_]>::len);
                }
                items.push(value);
            }
        }
        self.terminator();
        Some(Value::Vector {
            items,
            element,
            header_extra,
        })
    }

    /// In a delta, the `k` of a vector delta's reset token `k<<4` next (module docs): 1 <= k <=
    /// `count`, followed by the index token of `k` or, for `k` the count, the terminator.
    fn reset_follows(&self, count: u64) -> Option<u64> {
        if !self.delta {
            return None;
        }
        let window = self.data.get(self.pos..self.end).unwrap_or_default();
        let (token, len) = varint::read_uleb(window).ok()?;
        let reset = token >> 4;
        if token & 0xF != 0 || reset == 0 || reset > count {
            return None;
        }
        let after = window.get(len..).unwrap_or_default();
        let (next, _) = varint::read_uleb(after).ok()?;
        (next == index_token(reset) || (next == COMPOSITE_TERMINATOR && reset == count))
            .then_some(reset)
    }

    /// A vector delta after its element tag (and its reset): rising index tokens below `count`,
    /// each with its element, up to and including the terminator.
    fn vector_delta(
        &mut self,
        tag_at: usize,
        count: u64,
        element: Element,
        reset: Option<u64>,
    ) -> Value<'a> {
        let mut entries = Vec::new();
        let mut last: Option<u64> = None;
        while self.ok() {
            let token_at = self.pos;
            let Some(token) = self.uleb() else { break };
            if token == COMPOSITE_TERMINATOR {
                break;
            }
            let index = token >> 4;
            if !is_index(token) || last.is_some_and(|last| index <= last) || index >= count {
                let expected = index_token(last.map_or(0, |last| last + 1));
                self.fail(
                    token_at,
                    FailureKind::IndexToken {
                        expected,
                        found: token,
                    },
                );
                break;
            }
            last = Some(index);
            if let Some(value) = self.element_sections(tag_at, element, Next::Index(index)) {
                entries.push((index, value));
            }
        }
        Value::VectorDelta {
            count,
            reset,
            entries,
            element,
        }
    }

    fn map(&mut self) -> Option<Value<'a>> {
        let tag_at = self.pos;
        let (count, element) = Element::from_tag(self.uleb()?);
        if self.delta_follows(|token| is_delta_key(token) || token == COMPOSITE_TERMINATOR) {
            return Some(self.map_delta(tag_at, count, element));
        }
        let header_extra = self.uleb()?;
        let mut entries = Vec::with_capacity(self.capacity(count));
        let mut i: u64 = 0;
        while i < count && self.ok() {
            let key_at = self.pos;
            let Some(key) = self.uleb() else { break };
            if key & 0xF != 2 {
                self.fail(key_at, FailureKind::MapKey(key));
                break;
            }
            i += 1;
            let next = if i < count {
                Next::Key
            } else {
                Next::Token(COMPOSITE_TERMINATOR)
            };
            let value = self.element_sections(tag_at, element, next);
            // A later section is of the last entry, which a key ended.
            let last = entries.last_mut().map(|(_, value)| value);
            if !self.ok() && self.later_section(key_at, last, Next::Key) {
                i -= 1;
                continue;
            }
            if let Some(value) = value {
                entries.push((key >> 4, value));
            }
        }
        self.terminator();
        Some(Value::Map {
            entries,
            element,
            header_extra,
        })
    }

    /// After the key token at `at` of a kind-4 map, whose entry did not read: whether that token
    /// opened one more section of the last entry's object, a field whose token's low nibble is a
    /// key's (2: a uint written plain, as the official server writes one). Only the element's
    /// class tells the two apart (FACT: the client reads an element by its class's sections), so
    /// the sections are taken, up to the next `next`, when the entry fails and they read: the
    /// reader is then past them, else as it was.
    fn later_section(&mut self, at: usize, last: Option<&mut Value<'a>>, next: Next) -> bool {
        let Some(last @ (Value::Object(_) | Value::Sections(_))) = last else {
            return false;
        };
        let (pos, depth, failure) = (self.pos, self.depth, self.failure.take());
        self.pos = at;
        let mut more = Vec::new();
        if let Some(Value::Object(section)) = self.nested(|p| Some(Value::Object(p.object()))) {
            more.push(section);
            self.more_sections(&mut more, next, 1);
        }
        if !self.ok() {
            (self.pos, self.depth, self.failure) = (pos, depth, failure);
            return false;
        }
        let mut sections = match std::mem::replace(last, Value::Sections(Vec::new())) {
            Value::Object(first) => vec![first],
            Value::Sections(sections) => sections,
            _ => unreachable!("matched above"),
        };
        sections.append(&mut more);
        *last = Value::Sections(sections);
        true
    }

    /// A kind-4 map delta after its element tag: key tokens of op 1 to 3, each but a removal
    /// with its element, up to and including the terminator.
    fn map_delta(&mut self, tag_at: usize, count: u64, element: Element) -> Value<'a> {
        let mut entries = Vec::new();
        while self.ok() {
            let token_at = self.pos;
            let Some(token) = self.uleb() else { break };
            if token == COMPOSITE_TERMINATOR {
                break;
            }
            let entry = match token & 0xF {
                0x2 => self
                    .element_sections(tag_at, element, Next::DeltaKey)
                    .map(DeltaEntry::Replace),
                0x4 => self
                    .element_sections(tag_at, element, Next::DeltaKey)
                    .map(DeltaEntry::Update),
                0x6 => Some(DeltaEntry::Remove),
                _ => {
                    self.fail(token_at, FailureKind::MapKey(token));
                    break;
                }
            };
            let last = entries.last_mut().and_then(|(_, last)| match last {
                DeltaEntry::Replace(value) | DeltaEntry::Update(value) => Some(value),
                DeltaEntry::Remove => None,
            });
            if !self.ok() && self.later_section(token_at, last, Next::DeltaKey) {
                continue;
            }
            if let Some(entry) = entry {
                entries.push((token >> 4, entry));
            }
        }
        Value::MapDelta {
            count,
            entries,
            element,
        }
    }

    fn int_map(&mut self) -> Option<Value<'a>> {
        let tag_at = self.pos;
        let (count, element) = Element::from_tag(self.uleb()?);
        if self.delta_follows(is_keyed_op) {
            let entries = self.keyed_delta(tag_at, element, Self::uleb);
            return Some(Value::IntMapDelta {
                count,
                entries,
                element,
            });
        }
        let Keyed {
            entries,
            header_extra,
        } = self.keyed(tag_at, count, element, Self::uleb)?;
        Some(Value::IntMap {
            entries,
            element,
            header_extra,
        })
    }

    fn string_map(&mut self) -> Option<Value<'a>> {
        let tag_at = self.pos;
        let (count, element) = Element::from_tag(self.uleb()?);
        if self.delta_follows(is_keyed_op) {
            let entries = self.keyed_delta(tag_at, element, Self::bytes);
            return Some(Value::StringMapDelta {
                count,
                entries,
                element,
            });
        }
        let Keyed {
            entries,
            header_extra,
        } = self.keyed(tag_at, count, element, Self::bytes)?;
        Some(Value::StringMap {
            entries,
            element,
            header_extra,
        })
    }

    /// A kind-6 or kind-7 map delta after its element tag: ops 1 to 3, each with the key `key`
    /// reads and, but for a removal, the element, up to and including `04 00`.
    fn keyed_delta<K>(
        &mut self,
        tag_at: usize,
        element: Element,
        key: fn(&mut Self) -> Option<K>,
    ) -> Vec<(K, DeltaEntry<'a>)> {
        let mut entries = Vec::new();
        while self.ok() {
            let op_at = self.pos;
            let Some(op) = self.uleb() else { break };
            if op == KEYED_TERMINATOR[0] {
                let end_at = self.pos;
                if let Some(token) = self.uleb()
                    && token != KEYED_TERMINATOR[1]
                {
                    self.fail(end_at, FailureKind::Terminator(token));
                }
                break;
            }
            if !is_keyed_op(op) {
                self.fail(op_at, FailureKind::EntryToken(op));
                break;
            }
            let Some(key) = key(self) else { break };
            let entry = match op {
                KEYED_REMOVE => Some(DeltaEntry::Remove),
                KEYED_ENTRY => self
                    .element_sections(tag_at, element, Next::KeyedOp)
                    .map(DeltaEntry::Replace),
                _ => self
                    .element_sections(tag_at, element, Next::KeyedOp)
                    .map(DeltaEntry::Update),
            };
            if let Some(entry) = entry {
                entries.push((key, entry));
            }
        }
        entries
    }

    /// The body of a kind-6 or kind-7 map after its element tag, whose entry keys `key` reads.
    fn keyed<K>(
        &mut self,
        tag_at: usize,
        count: u64,
        element: Element,
        key: fn(&mut Self) -> Option<K>,
    ) -> Option<Keyed<'a, K>> {
        let header_extra = [self.uleb()?, self.uleb()?];
        let mut entries = Vec::with_capacity(self.capacity(count));
        let mut i: u64 = 0;
        while i < count && self.ok() {
            let token_at = self.pos;
            let Some(token) = self.uleb() else { break };
            if token != KEYED_ENTRY {
                self.fail(token_at, FailureKind::EntryToken(token));
                break;
            }
            let Some(key) = key(self) else { break };
            i += 1;
            let next = Next::Token(if i < count {
                KEYED_ENTRY
            } else {
                KEYED_TERMINATOR[0]
            });
            if let Some(value) = self.element_sections(tag_at, element, next) {
                entries.push((key, value));
            }
        }
        for expected in KEYED_TERMINATOR {
            if !self.ok() {
                break;
            }
            let at = self.pos;
            if let Some(token) = self.uleb()
                && token != expected
            {
                self.fail(at, FailureKind::Terminator(token));
            }
        }
        Some(Keyed {
            entries,
            header_extra,
        })
    }

    fn terminator(&mut self) {
        if !self.ok() {
            return;
        }
        let at = self.pos;
        if let Some(token) = self.uleb()
            && token != COMPOSITE_TERMINATOR
        {
            self.fail(at, FailureKind::Terminator(token));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn doc_examples() {
        // `3E 44 00 04 <f32> 14 <f32> 24 <f32> 34 <f32> 08`: field 0 = vector of 4 f32.
        let mut data = vec![0x3E, 0x44, 0x00];
        for (i, v) in [0.95f32, 0.03, 0.015, 0.005].iter().enumerate() {
            data.push(((i as u8) << 4) | 4);
            data.extend(f32s(&[*v]));
        }
        data.extend([0x08, 0x1E]);
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        let items = doc.sections[0].items(0).expect("vector");
        assert_eq!(
            items
                .iter()
                .map(|v| v.as_f32().expect("f32"))
                .collect::<Vec<_>>(),
            [0.95, 0.03, 0.015, 0.005]
        );

        // `BE 01 AE 04 00 04 {...} 1E 14 {...} 1E ... 08`: field 1 = vector of objects (count 4).
        let mut data = vec![0xBE, 0x01, 0xAE, 0x04, 0x00];
        for i in 0..4u8 {
            data.extend([(i << 4) | 4, 0x00, i * 2, 0x18, 0x01, b'a' + i, 0x1E]);
        }
        data.extend([0x08, 0x1E]);
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        let objects = doc.sections[0].items(1).expect("vector");
        assert_eq!(objects.len(), 4);
        let third = objects[2].as_object().expect("object");
        assert_eq!(
            (third.get(0).and_then(Value::as_zigzag), third.str(1)),
            (Some(2), Some("c"))
        );

        // `CE 07 AE 1E 00 12 {...} 1E 22 {...} ... 08`: field 7 = map of 30 objects keyed 1, 2, ...
        let mut data = vec![0xCE, 0x07, 0xAE, 0x1E, 0x00];
        for k in 1..=30u64 {
            crate::varint::write_uleb((k << 4) | 2, &mut data);
            data.extend([0x24]);
            data.extend(f32s(&[k as f32]));
            data.push(0x1E);
        }
        data.extend([0x08, 0x1E]);
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        match doc.sections[0].get(7) {
            Some(Value::Map {
                entries,
                element: Element::Composite(2),
                header_extra: 0,
            }) => {
                assert_eq!(entries.len(), 30);
                assert_eq!(entries[29].0, 30);
                assert_eq!(
                    entries[29]
                        .1
                        .as_object()
                        .and_then(|o| o.get(2))
                        .and_then(Value::as_f32),
                    Some(30.0)
                );
            }
            other => panic!("expected a map, got {other:?}"),
        }

        // `0C 34 <f32 x3>`: field 0 = fixed f32[3]; `be 03 08 00 08`: field 3 = empty string vector.
        let mut data = vec![0x0C, 0x34];
        data.extend(f32s(&[1.0, 2.0, 3.0]));
        data.extend([0xBE, 0x03, 0x08, 0x00, 0x08, 0x1E]);
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        assert_eq!(doc.sections[0].items(0).map(<[Value<'_>]>::len), Some(3));
        assert_eq!(doc.sections[0].items(3).map(<[Value<'_>]>::len), Some(0));
        assert_eq!(
            doc.sections[0].get(3).map(Value::element),
            Some(Element::Composite(3))
        );
        assert!(matches!(
            doc.sections[0].get(3),
            Some(Value::Vector {
                element: Element::Scalar(8),
                ..
            })
        ));
    }

    #[test]
    fn scalars_and_sections() {
        // f0 varint 4, f1 signed (zigzag 3 = -2), f2 fixed64, f3 tagged {f0 "x"}, END, then an
        // empty second section.
        let mut data = vec![0x00, 0x04, 0x12, 0x03, 0x26];
        data.extend(1.5f64.to_le_bytes());
        data.extend([0x3A, 0x07, 0x08, 0x01, b'x', 0x1E, 0x1E, 0x1E]);
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        assert_eq!(doc.sections.len(), 2);
        let root = doc.root().expect("root");
        assert_eq!(root.get(0), Some(&Value::Varint(4)));
        assert_eq!(root.get(0).and_then(Value::as_zigzag), Some(2));
        assert_eq!(root.get(1), Some(&Value::Signed(-2)));
        assert_eq!(root.get(2).and_then(Value::as_f64), Some(1.5));
        match root.get(3) {
            Some(Value::Tagged {
                class_id: 7,
                object,
            }) => assert_eq!(object.str(0), Some("x")),
            other => panic!("expected a tagged object, got {other:?}"),
        }
        assert!(doc.sections[1].fields.is_empty());
    }

    #[test]
    fn element_tags_and_tokens() {
        for (tag, count, element) in [
            (0x44, 4, Element::Scalar(4)),
            (0x08, 0, Element::Scalar(8)),
            (0x82E, 16, Element::Composite(2)),
            (0x3A2E, 116, Element::Composite(2)),
            (0x2E, 0, Element::Composite(2)),
        ] {
            assert_eq!(Element::from_tag(tag), (count, element));
            assert_eq!(element.token(count), tag);
        }
        // Field tokens: 0x38 is field 3 bytes, 0xBE 0x01 field 1 vector, 0x5E field 0 pointer.
        assert_eq!(Value::Bytes(b"").element().token(3), 0x38);
        assert_eq!(Element::Composite(3).token(1), 0xBE);
        assert_eq!(Element::Composite(5).token(0), 0x5E);
        assert_eq!(Element::Composite(7).token(0), 0x7E);
    }

    #[test]
    fn multi_section_elements() {
        // A vector of two objects whose first element has a second section `08 00 1E` before the
        // next element token 0x14, and whose last has a third before the terminator.
        let data = [
            0x3E, 0xAE, 0x02, 0x00, // field 0, vector of 2 objects
            0x04, 0x08, 0x01, b'a', 0x1E, 0x08, 0x00, 0x1E, // element 0, two sections
            0x14, 0x00, 0x02, 0x1E, 0x1E, 0x10, 0x04, 0x1E, // element 1, three sections
            0x08, 0x1E,
        ];
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        let items = doc.sections[0].items(0).expect("vector");
        let first = items[0].as_sections().expect("sections");
        assert_eq!(first.len(), 2);
        assert_eq!((first[0].str(0), first[1].str(0)), (Some("a"), Some("")));
        assert_eq!(items[0].as_object(), None);
        let last = items[1].as_sections().expect("sections");
        assert_eq!(last.len(), 3);
        assert!(last[1].fields.is_empty());
        assert_eq!(last[2].get(1), Some(&Value::Varint(4)));

        // A last element whose second section opens with an empty f0, then the terminator.
        let data = [
            0x3E, 0xAE, 0x01, 0x00, 0x04, 0x00, 0x02, 0x1E, 0x08, 0x00, 0x10, 0x04, 0x1E, 0x08,
            0x1E,
        ];
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        let items = doc.sections[0].items(0).expect("vector");
        let sections = items[0].as_sections().expect("sections");
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[1].get(1), Some(&Value::Varint(4)));

        // A map keyed 1 and 2, the first with a second section before key token 0x22.
        let data = [
            0x4E, 0xAE, 0x02, 0x00, 0x12, 0x00, 0x01, 0x1E, 0x10, 0x02, 0x1E, 0x22, 0x1E, 0x08,
            0x1E,
        ];
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        match doc.sections[0].get(0) {
            Some(Value::Map { entries, .. }) => {
                assert_eq!(entries[0].1.as_sections().map(<[_]>::len), Some(2));
                assert_eq!(entries[1].1.as_sections().map(<[_]>::len), Some(1));
            }
            other => panic!("expected a map, got {other:?}"),
        }

        // The same map whole and as a delta, the first entry's second section opening with a
        // plain varint f0 (token 0x02, a key token's nibble) of 5: the key's entry does not read,
        // so the section is the first entry's.
        let entries = [
            0x12, 0x00, 0x01, 0x1E, 0x02, 0x05, 0x1E, 0x22, 0x00, 0x02, 0x1E, 0x08, 0x1E,
        ];
        let whole = [&[0x4E, 0xAE, 0x02, 0x00][..], &entries].concat();
        let delta = [&[0x4E, 0xAE, 0x02][..], &entries].concat();
        fn second<'a>(doc: &Document<'a>) -> (usize, Option<Value<'a>>) {
            let first = match doc.sections[0].get(0) {
                Some(Value::Map { entries, .. }) => entries[0].1.clone(),
                Some(Value::MapDelta { entries, .. }) => match &entries[0].1 {
                    DeltaEntry::Replace(value) => value.clone(),
                    other => panic!("expected a replace, got {other:?}"),
                },
                other => panic!("expected a map, got {other:?}"),
            };
            let sections = first.as_sections().expect("sections").to_vec();
            (sections.len(), sections[1].get(0).cloned())
        }
        for (data, doc) in [
            (&whole, parse_sections(&whole)),
            (&delta, parse_sections_delta(&delta)),
        ] {
            assert!(doc.is_complete(), "{doc}");
            let five = Value::Signed(varint::unzigzag(5));
            assert_eq!(second(&doc), (2, Some(five)));
            assert_eq!(&crate::binfab::encode_document(&doc), data);
        }
    }

    #[test]
    fn pointers() {
        // Field 0: a null pointer; field 1: an embedded entity (kind 0x36, id 7, one component
        // 0 with body `08 01 'p' 1E`); field 2: some other payload.
        let mut data = vec![0x5E, 0x01, 0x00, 0xDE, 0x01, 0x0B, 0x01, 0x01];
        data.extend([0x36, 0x0E, 0x06, 0x00, 0x04, 0x08, 0x01, b'p', 0x1E]);
        data.extend([0xDE, 0x02, 0x03, 0x00, 0x01, b'q', 0x1E]);
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        let root = doc.root().expect("root");
        assert_eq!(root.get(0), Some(&Value::Pointer(Pointer::Null)));
        assert!(
            root.get(0)
                .and_then(Value::as_pointer)
                .is_some_and(Pointer::is_null)
        );
        let entity = root
            .get(1)
            .and_then(Value::as_pointer)
            .and_then(Pointer::entity)
            .expect("entity");
        assert_eq!((entity.kind, entity.id), (0x36, 7));
        assert_eq!(entity.component(0), Some(&[0x08, 0x01, b'p', 0x1E][..]));
        assert_eq!(
            root.get(2),
            Some(&Value::Pointer(Pointer::Other(&[0x00, 0x01, b'q'])))
        );
        // A payload that starts like an entity but does not frame stays other bytes, and so does
        // one with a non-minimal varint.
        assert_eq!(
            Pointer::read(&[0x01, 0x01, 0x36, 0x00, 0x05]),
            Pointer::Other(&[0x01, 0x01, 0x36, 0x00, 0x05])
        );
        assert!(matches!(
            Pointer::read(&[0x01, 0x01, 0x36, 0x80, 0x00, 0x00]),
            Pointer::Other(_)
        ));
        assert_eq!(Pointer::read(&[]), Pointer::Other(&[]));
        // A pointer past the end.
        assert_eq!(
            parse_sections(&[0x5E, 0x05, 0x00]).failure.map(|f| f.kind),
            Some(FailureKind::LengthPastEnd(5))
        );
    }

    #[test]
    fn keyed_maps() {
        // Field 0: int map of two objects keyed 3 and 200, the second with two sections; field 1:
        // empty int map; field 2: string map {"ab": {f0 1}}.
        let data = [
            0x6E, 0xAE, 0x02, 0x00, 0x00, // H (2 objects), X, X2
            0x01, 0x03, 0x00, 0x02, 0x1E, // key 3: {f0 2}
            0x01, 0xC8, 0x01, 0x1E, 0x10, 0x01, 0x1E, // key 200: {} {f1 1}
            0x04, 0x00, // terminator
            0xEE, 0x01, 0x2E, 0x00, 0x00, 0x04, 0x00, // field 1, empty
            0xFE, 0x02, 0xAE, 0x01, 0x00, 0x00, 0x01, 0x02, b'a', b'b', 0x00, 0x02, 0x1E, 0x04,
            0x00, 0x1E,
        ];
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        let root = doc.root().expect("root");
        match root.get(0) {
            Some(Value::IntMap {
                entries,
                element: Element::Composite(2),
                header_extra: [0, 0],
            }) => {
                assert_eq!(
                    entries.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
                    [3, 200]
                );
                assert_eq!(entries[1].1.as_sections().map(<[_]>::len), Some(2));
            }
            other => panic!("expected an int map, got {other:?}"),
        }
        assert!(matches!(
            root.get(1),
            Some(Value::IntMap { entries, .. }) if entries.is_empty()
        ));
        match root.get(2) {
            Some(Value::StringMap { entries, .. }) => {
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].0, b"ab");
                assert_eq!(
                    entries[0].1.as_object().and_then(|o| o.get(0)),
                    Some(&Value::Varint(2))
                );
            }
            other => panic!("expected a string map, got {other:?}"),
        }

        // A bad entry token, and a terminator other than `04 00`.
        assert_eq!(
            parse_sections(&[0x6E, 0xAE, 0x01, 0x00, 0x00, 0x02]).failure,
            Some(Failure {
                offset: 5,
                kind: FailureKind::EntryToken(2)
            })
        );
        assert_eq!(
            parse_sections(&[0x6E, 0x2E, 0x00, 0x00, 0x04, 0x01, 0x1E])
                .failure
                .map(|f| (f.offset, f.kind)),
            Some((5, FailureKind::Terminator(1)))
        );
        assert_eq!(
            parse_sections(&[0x7E, 0x2E, 0x00, 0x00, 0x08, 0x1E])
                .failure
                .map(|f| f.kind),
            Some(FailureKind::Terminator(8))
        );
    }

    #[test]
    fn failures_keep_the_partial_tree() {
        // A vector of two objects whose second element token is wrong: 0x24 where 0x14 belongs.
        let data = [
            0x3E, 0xAE, 0x02, 0x00, 0x04, 0x08, 0x01, b'a', 0x1E, 0x24, 0x08, 0x1E,
        ];
        let doc = parse_sections(&data);
        // 0x24 is no element token, so it starts a second section of element 0 (field 2, f32).
        assert_eq!(doc.failure.map(|f| f.kind), Some(FailureKind::Truncated));
        assert_eq!(doc.sections[0].items(0).map(<[Value<'_>]>::len), Some(1));
        // A vector of one varint, then END where its terminator belongs.
        let data = [0x3E, 0x10, 0x00, 0x04, 0x05, 0x1E, 0x1E];
        assert_eq!(
            parse_sections(&data).failure,
            Some(Failure {
                offset: 5,
                kind: FailureKind::Terminator(0x1E)
            })
        );
        let data = [0x3E, 0x2E, 0x00, 0x14, 0x1E];
        assert_eq!(
            parse_sections(&data).failure,
            Some(Failure {
                offset: 3,
                kind: FailureKind::Terminator(0x14)
            })
        );
        let data = [0x3E, 0xAE, 0x01, 0x00, 0x14, 0x1E, 0x08, 0x1E];
        assert_eq!(
            parse_sections(&data).failure,
            Some(Failure {
                offset: 4,
                kind: FailureKind::IndexToken {
                    expected: 0x04,
                    found: 0x14
                }
            })
        );

        // Composite kinds 0 and 1 (other than END) are not understood.
        for (token, kind) in [(&[0x0E][..], 0), (&[0x9E, 0x01][..], 1)] {
            let mut data = vec![0x00, 0x01];
            data.extend(token);
            data.extend([0x2E, 0x00, 0x00, 0x04, 0x00, 0x1E]);
            let doc = parse_sections(&data);
            assert_eq!(
                doc.failure,
                Some(Failure {
                    offset: 2,
                    kind: FailureKind::CompositeKind(kind)
                })
            );
            assert_eq!(doc.sections[0].get(0), Some(&Value::Varint(1)));
        }
        // Odd wire types, truncation, lengths past the end, bad map keys.
        assert_eq!(
            parse_sections(&[0x0B]).failure.map(|f| f.kind),
            Some(FailureKind::WireType(0xB))
        );
        assert_eq!(
            parse_sections(&[0x08, 0x05, b'a']).failure.map(|f| f.kind),
            Some(FailureKind::LengthPastEnd(5))
        );
        assert_eq!(
            parse_sections(&[0x04, 0x00]).failure.map(|f| f.kind),
            Some(FailureKind::Truncated)
        );
        assert_eq!(
            parse_sections(&[0x00, 0x01]).failure.map(|f| f.kind),
            Some(FailureKind::Truncated)
        );
        assert_eq!(
            parse_sections(&[0x4E, 0x42, 0x00, 0x14, 0x00, 0x08, 0x1E])
                .failure
                .map(|f| f.kind),
            Some(FailureKind::MapKey(0x14))
        );
        assert_eq!(
            parse_sections(&[0x00, 0x80, 0x80]).failure.map(|f| f.kind),
            Some(FailureKind::Truncated)
        );
        // A varint longer than its shortest form, as a value and as a token.
        assert_eq!(
            parse_sections(&[0x00, 0x81, 0x00, 0x1E]).failure,
            Some(Failure {
                offset: 1,
                kind: FailureKind::NonMinimalVarint
            })
        );
        assert_eq!(
            parse_sections(&[0x9E, 0x80, 0x00]).failure.map(|f| f.kind),
            Some(FailureKind::NonMinimalVarint)
        );
    }

    #[test]
    fn delta_forms() {
        fn delta(data: &[u8]) -> Object<'_> {
            let doc = parse_sections_delta(data);
            assert!(doc.is_complete(), "{doc}");
            assert_eq!(doc.sections.len(), 1);
            doc.sections[0].clone()
        }
        let object = |fields: Vec<Field<'static>>| Value::Object(Object { fields });
        let field = |number, value| Field { number, value };

        // Field 2, a vector of 53 varints whose element 0 changes to 2: `d0 06` is the element
        // tag, `04` index 0, `08` the end. The full reader takes `04` for X and then refuses `02`
        // as an index token.
        let hide = [0xbe, 0x02, 0xd0, 0x06, 0x04, 0x02, 0x08, 0x1e];
        assert!(matches!(
            parse_sections(&hide).failure.map(|f| f.kind),
            Some(FailureKind::IndexToken { .. })
        ));
        assert_eq!(
            delta(&hide).get(2),
            Some(&Value::VectorDelta {
                count: 53,
                reset: None,
                entries: vec![(0, Value::Varint(2))],
                element: Element::Scalar(0),
            })
        );
        assert!(delta(&hide).get(2).is_some_and(Value::is_delta));

        // Field 0, a map of three objects in delta form: key 1 replaced (`12`), key 2 updated in
        // place with a partial object (`24`), key 5 removed (`56`).
        let map = [
            0x4e, 0xae, 0x03, 0x12, 0x00, 0x02, 0x1e, 0x24, 0xae, 0x01, 0x1e, 0x1e, 0x56, 0x08,
            0x1e,
        ];
        assert!(parse_sections(&map).failure.is_some());
        assert_eq!(
            delta(&map).get(0),
            Some(&Value::MapDelta {
                count: 3,
                entries: vec![
                    (
                        1,
                        DeltaEntry::Replace(object(vec![field(0, Value::Varint(2))]))
                    ),
                    (
                        2,
                        DeltaEntry::Update(object(vec![field(1, object(Vec::new()))]))
                    ),
                    (5, DeltaEntry::Remove),
                ],
                element: Element::Composite(2),
            })
        );

        // Field 1, a kind-6 map delta: add key 10 (zigzag 5), patch key 12, remove key 16; field 2,
        // a kind-7 map delta removing "ab".
        let keyed = [
            0xee, 0x01, 0xae, 0x01, 0x01, 0x0a, 0x18, 0x01, b'x', 0x1e, 0x02, 0x0c, 0x1e, 0x03,
            0x10, 0x04, 0x00, 0xfe, 0x02, 0x2e, 0x03, 0x02, b'a', b'b', 0x04, 0x00, 0x1e,
        ];
        let root = delta(&keyed);
        assert_eq!(
            root.get(1),
            Some(&Value::IntMapDelta {
                count: 1,
                entries: vec![
                    (
                        10,
                        DeltaEntry::Replace(object(vec![field(1, Value::Bytes(b"x"))]))
                    ),
                    (12, DeltaEntry::Update(object(Vec::new()))),
                    (16, DeltaEntry::Remove),
                ],
                element: Element::Composite(2),
            })
        );
        assert_eq!(
            root.get(2),
            Some(&Value::StringMapDelta {
                count: 0,
                entries: vec![(&b"ab"[..], DeltaEntry::Remove)],
                element: Element::Composite(2),
            })
        );

        // A delta inside a delta's element, and an empty vector delta.
        let nested = [
            0x3e, 0xae, 0x02, 0x14, 0xce, 0x03, 0x2e, 0x46, 0x08, 0x1e, 0x08, 0xbe, 0x01, 0x20,
            0x08, 0x1e,
        ];
        let root = delta(&nested);
        assert_eq!(
            root.get(0),
            Some(&Value::VectorDelta {
                count: 2,
                reset: None,
                entries: vec![(
                    1,
                    object(vec![field(
                        3,
                        Value::MapDelta {
                            count: 0,
                            entries: vec![(4, DeltaEntry::Remove)],
                            element: Element::Composite(2),
                        }
                    )])
                )],
                element: Element::Composite(2),
            })
        );
        assert_eq!(
            root.get(1),
            Some(&Value::VectorDelta {
                count: 2,
                reset: None,
                entries: Vec::new(),
                element: Element::Scalar(0),
            })
        );

        // Containers written whole read as the full reader reads them.
        let whole = [
            0x3e, 0x20, 0x00, 0x04, 0x02, 0x14, 0x04, 0x08, 0xce, 0x01, 0x10, 0x00, 0x12, 0x04,
            0x08, 0xee, 0x02, 0x10, 0x00, 0x00, 0x01, 0x05, 0x02, 0x04, 0x00, 0x1e,
        ];
        assert_eq!(parse_sections_delta(&whole), parse_sections(&whole));
        assert!(parse_sections(&whole).is_complete());
    }

    #[test]
    fn broken_deltas_fail_where_they_break() {
        let failure = |data: &[u8]| parse_sections_delta(data).failure;
        // Falling indices, an index at the count, a map token of no op, a kind-6 op past 4, a
        // kind-6 end other than `04 00`.
        assert_eq!(
            failure(&[0x3e, 0x50, 0x14, 0x02, 0x04, 0x02, 0x08, 0x1e]),
            Some(Failure {
                offset: 4,
                kind: FailureKind::IndexToken {
                    expected: 0x24,
                    found: 0x04
                }
            })
        );
        assert_eq!(
            failure(&[0x3e, 0x20, 0x24, 0x02, 0x08, 0x1e]),
            Some(Failure {
                offset: 2,
                kind: FailureKind::IndexToken {
                    expected: 0x04,
                    found: 0x24
                }
            })
        );
        assert_eq!(
            failure(&[0x4e, 0x10, 0x12, 0x04, 0x1a, 0x08, 0x1e]),
            Some(Failure {
                offset: 4,
                kind: FailureKind::MapKey(0x1a)
            })
        );
        assert_eq!(
            failure(&[0x6e, 0x10, 0x01, 0x02, 0x04, 0x05, 0x1e]),
            Some(Failure {
                offset: 5,
                kind: FailureKind::EntryToken(5)
            })
        );
        assert_eq!(
            failure(&[0x6e, 0x10, 0x04, 0x01, 0x1e]),
            Some(Failure {
                offset: 3,
                kind: FailureKind::Terminator(1)
            })
        );
        // Cut anywhere, a delta stops inside the data.
        let nested = [
            0x3e, 0xae, 0x02, 0x14, 0xce, 0x03, 0x2e, 0x46, 0x08, 0x1e, 0x08, 0x1e,
        ];
        assert_eq!(failure(&nested), None);
        for end in 1..nested.len() {
            assert!(
                failure(&nested[..end]).is_some_and(|f| f.offset <= end),
                "{end}"
            );
        }
    }

    #[test]
    fn nesting_is_bounded() {
        // Objects nested 100 deep: 2E repeated, then END x 100.
        let mut data = vec![0x2E; 100];
        data.extend(vec![0x1E; 101]);
        let doc = parse_sections(&data);
        assert_eq!(doc.failure.map(|f| f.kind), Some(FailureKind::TooDeep));
        let mut ok = vec![0x2E; MAX_DEPTH];
        ok.extend(vec![0x1E; MAX_DEPTH + 1]);
        assert!(parse_sections(&ok).is_complete());
        // The same through kind-6 maps of one object each, `AE 01 00 00 01 00` and the next map's
        // token per level.
        let mut data = vec![0x6E];
        for _ in 0..100 {
            data.extend([0xAE, 0x01, 0x00, 0x00, 0x01, 0x00, 0x6E]);
        }
        let doc = parse_sections(&data);
        assert_eq!(doc.failure.map(|f| f.kind), Some(FailureKind::TooDeep));
    }

    #[test]
    fn declared_counts_do_not_drive_reservations() {
        // Fixed arrays nested to the depth limit, each declaring 2^40 nested fixed arrays, then
        // 64 KiB of padding: each level used to reserve one element per remaining byte.
        let mut data = vec![0x0C];
        for _ in 0..=MAX_DEPTH {
            crate::varint::write_uleb((1 << 44) | 0xC, &mut data);
        }
        data.resize(data.len() + (64 << 10), 0);
        let doc = parse_sections(&data);
        assert_eq!(doc.failure.map(|f| f.kind), Some(FailureKind::TooDeep));
        let (mut levels, mut reserved) = (0, 0);
        let mut value = doc.sections[0].get(0);
        while let Some(Value::FixedArray { items, .. }) = value {
            levels += 1;
            reserved += items.capacity();
            value = items.first();
        }
        assert_eq!(levels, MAX_DEPTH);
        assert!(
            reserved <= MAX_DEPTH * MAX_RESERVE,
            "{reserved} elements reserved"
        );

        // The same for vectors and maps; a long real sequence still reads in full.
        let mut data = vec![0x3E];
        crate::varint::write_uleb((5000 << 4) | 0x4, &mut data);
        data.push(0x00);
        for i in 0..5000u64 {
            crate::varint::write_uleb((i << 4) | 4, &mut data);
            data.extend(1.0f32.to_le_bytes());
        }
        data.extend([0x08, 0x1E]);
        let doc = parse_sections(&data);
        assert!(doc.is_complete(), "{doc}");
        assert_eq!(doc.sections[0].items(0).map(<[Value<'_>]>::len), Some(5000));
        // A map declaring 2^28 fixed32 entries: one entry, a bad key, then padding.
        let mut data = vec![0x4E];
        crate::varint::write_uleb((1 << 32) | 0x4, &mut data);
        data.extend([0x00, 0x12]);
        data.extend(1.0f32.to_le_bytes());
        data.push(0x13);
        data.resize(data.len() + (64 << 10), 0);
        let doc = parse_sections(&data);
        assert_eq!(doc.failure.map(|f| f.kind), Some(FailureKind::MapKey(0x13)));
        match doc.sections[0].get(0) {
            Some(Value::Map { entries, .. }) => {
                assert_eq!(entries.len(), 1);
                assert!(entries.capacity() <= MAX_RESERVE);
            }
            other => panic!("expected a partial map, got {other:?}"),
        }
        // A kind-7 map declaring 2^40 entries, then padding: the entry token fails.
        let mut data = vec![0x7E];
        crate::varint::write_uleb((1 << 47) | 0x2E, &mut data);
        data.extend([0x00, 0x00]);
        data.resize(data.len() + (64 << 10), 0);
        let doc = parse_sections(&data);
        assert_eq!(
            doc.failure.map(|f| f.kind),
            Some(FailureKind::EntryToken(0))
        );
        match doc.sections[0].get(0) {
            Some(Value::StringMap { entries, .. }) => assert!(entries.capacity() <= MAX_RESERVE),
            other => panic!("expected a partial string map, got {other:?}"),
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..20_000 {
            let len = (next() % 64) as usize;
            // Bias towards grammar bytes so the parser goes deep.
            const ALPHABET: [u8; 18] = [
                0x00, 0x01, 0x04, 0x08, 0x1E, 0x2E, 0x3E, 0x4E, 0x5E, 0x6E, 0x7E, 0x0C, 0x0A, 0x14,
                0xAE, 0x80, 0x36, 0x02,
            ];
            let data: Vec<u8> = (0..len)
                .map(|_| {
                    let r = next();
                    if r.is_multiple_of(3) {
                        r as u8
                    } else {
                        ALPHABET[(r >> 8) as usize % ALPHABET.len()]
                    }
                })
                .collect();
            for doc in [parse_sections(&data), parse_sections_delta(&data)] {
                if let Some(failure) = doc.failure {
                    assert!(failure.offset <= data.len());
                }
            }
        }
    }
}
